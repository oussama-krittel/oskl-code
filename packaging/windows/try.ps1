# Runs OSKL Code's tests, and starts the app, on this Windows, from programs built on another
# computer (over-ssh.sh sends them, and the project's files). Installs nothing, and leaves this
# person's Git settings and OSKL Code alone.
param([Parameter(Mandatory)][string]$Here)
$ErrorActionPreference = "Stop"
Set-Location $Here
$git = @("$env:ProgramFiles\Git", "${env:ProgramFiles(x86)}\Git", "$env:LOCALAPPDATA\Programs\Git") | Where-Object { Test-Path "$_\bin\sh.exe" } | Select-Object -First 1
if (-not $git) { Write-Output "Git for Windows isn't here, and the tests need it: winget install --id Git.Git -e"; exit 4 }
$env:Path = "$git\cmd;$git\bin;$git\usr\bin;$env:Path"
$env:CARGO_MANIFEST_DIR = $Here
# A Git identity for the tests alone. (They compare text as it's in the repository: no other line ends.)
$env:GIT_CONFIG_GLOBAL = "$Here\gitconfig"
Set-Content -Encoding ascii -Path $env:GIT_CONFIG_GLOBAL -Value "[user]`n`tname = Sam Lee`n`temail = sam@example.com`n[init]`n`tdefaultBranch = main`n[core]`n`tautocrlf = false"
if (-not (Test-Path "$Here\run\conpty.dll")) { & "$Here\packaging\windows\console.ps1" "$Here\run" }

$bad = 0
$ErrorActionPreference = "Continue"
cmd /c "run\tests.exe -q > tests.txt 2>&1"; if ($LASTEXITCODE) { $bad = 1 }
Get-Content tests.txt | Select-String '^test result' | ForEach-Object { $_.Line }
if ($bad) { $all = Get-Content tests.txt; $at = ($all | Select-String '^failures:' | Select-Object -First 1).LineNumber; if ($at) { $all[($at - 1)..([Math]::Min($at + 90, $all.Count - 1))] } else { $all | Select-Object -Last 30 } }

# What needs a person's own desktop (a window; Windows' store of passwords): ssh has none, so it's
# run where somebody is signed in.
if (-not (Get-Process explorer -ErrorAction SilentlyContinue)) { Write-Output "nobody is signed in: the app wasn't started, nor the password store tried"; exit $(if ($bad) { 1 } else { 5 }) }
New-Item -ItemType Directory -Force "$Here\home\.config\oskl" | Out-Null
Set-Content -Encoding ascii "$Here\home\.config\oskl\settings" "updates = off"
Remove-Item -ErrorAction SilentlyContinue "$Here\desk.txt"
@"
`$env:HOME = "$Here\home"; `$env:Path = "$env:Path"
Set-Location "$Here"
# (Built on another computer, it reads its shaders at that one's path: on a drive of its own here.)
`$drive = "TUVWXYZ".ToCharArray() | Where-Object { -not (Test-Path "`${_}:\") } | Select-Object -First 1
subst "`${drive}:" "$Here\run\drive"
`$app = Start-Process "$Here\run\oskl-code.exe" -ArgumentList '"$Here\packaging"' -WorkingDirectory "`${drive}:\" -RedirectStandardError "$Here\app.txt" -PassThru
Start-Sleep 12; `$app.Refresh()
if (`$app.HasExited) { "app: ended"; Get-Content "$Here\app.txt" -TotalCount 8 } else { "app: open, {0:N0} MB" -f (`$app.PrivateMemorySize64 / 1MB); Stop-Process `$app }
subst "`${drive}:" /d
`$env:OSKL_DB_LIVE = "1"
cmd /c "run\tests.exe -q keychain > keychain.txt 2>&1"; if (`$LASTEXITCODE) { "passwords: failed" } else { "passwords: kept and read back" }
"done"
"@ | Set-Content -Encoding utf8 "$Here\desk.ps1"
$me = [System.Security.Principal.WindowsIdentity]::GetCurrent().Name
$do = New-ScheduledTaskAction -Execute powershell.exe -Argument "-NoProfile -WindowStyle Hidden -ExecutionPolicy Bypass -Command `"& '$Here\desk.ps1' *> '$Here\desk.txt'`""
Register-ScheduledTask -Force -TaskName "OSKL Code tests" -Action $do -Principal (New-ScheduledTaskPrincipal -UserId $me -LogonType Interactive) | Out-Null
Start-ScheduledTask -TaskName "OSKL Code tests"
for ($i = 0; $i -lt 60 -and -not ((Get-Content "$Here\desk.txt" -ErrorAction SilentlyContinue) -contains "done"); $i++) { Start-Sleep 1 }
Unregister-ScheduledTask -TaskName "OSKL Code tests" -Confirm:$false
$desk = Get-Content "$Here\desk.txt" -ErrorAction SilentlyContinue
$desk | Where-Object { $_ -ne "done" }
if (-not ($desk -match "^app: open") -or -not ($desk -match "^passwords: kept")) { $bad = 1 }
exit $bad
