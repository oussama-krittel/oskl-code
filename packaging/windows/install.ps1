# Puts OSKL Code in your own programs (no administrator needed): the app, its entry in the Start
# menu, and the `oskl` command. With -Remove it takes them away again; your settings in
# .config\oskl stay.
param([switch]$Remove)
$ErrorActionPreference = "Stop"
$app = Join-Path $env:LOCALAPPDATA "Programs\oskl-code"
$link = Join-Path ([Environment]::GetFolderPath("Programs")) "OSKL Code.lnk"
$bin = Join-Path $app "bin"
$path = [Environment]::GetEnvironmentVariable("Path", "User")
$others = @("$path" -split ";" | Where-Object { $_ -and $_ -ne $bin })
$running = Get-Process -Name oskl-code -ErrorAction SilentlyContinue | Where-Object { $_.Path -like "$app\*" }
if ($running) { Write-Host "Close OSKL Code first, then run this again."; exit 1 }
if ($Remove) {
  if (Test-Path $link) { Remove-Item $link }
  if (Test-Path $app) { Remove-Item -Recurse -Force $app }
  [Environment]::SetEnvironmentVariable("Path", ($others -join ";"), "User")
  Write-Host "OSKL Code is removed."
  exit 0
}
if ($PSScriptRoot -ne $app) {
  if (Test-Path $app) { Remove-Item -Recurse -Force $app }
  New-Item -ItemType Directory -Force (Split-Path $app) | Out-Null
  Copy-Item -Recurse $PSScriptRoot $app
}
# What came from the internet is marked so; the app was just chosen by hand.
Get-ChildItem -Recurse $app | Unblock-File
New-Item -ItemType Directory -Force $bin | Out-Null
Set-Content -Encoding ascii (Join-Path $bin "oskl.cmd") "@start `"`" `"%~dp0..\oskl-code.exe`" %*"
$s = (New-Object -ComObject WScript.Shell).CreateShortcut($link)
$s.TargetPath = Join-Path $app "oskl-code.exe"
$s.Save()
[Environment]::SetEnvironmentVariable("Path", (($others + $bin) -join ";"), "User")
Write-Host "OSKL Code is installed: open it from the Start menu, or run: oskl <folder> (in a new terminal)"
