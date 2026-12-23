# Starts the app on a small project with settings of its own, presses some keys and takes pictures.
param([string]$Program, [string]$Out)
Add-Type -AssemblyName System.Windows.Forms, System.Drawing
$Program = Resolve-Path $Program
New-Item -ItemType Directory -Force $Out | Out-Null
$Out = Resolve-Path $Out
$home2 = Join-Path $env:RUNNER_TEMP "home"; $shelf = Join-Path $env:RUNNER_TEMP "bookshelf"
New-Item -ItemType Directory -Force $home2, "$shelf\src" | Out-Null
Set-Content "$shelf\src\orders.ts" "import { shelf } from `"./shelves`"`n`nexport function waiting(orders: Order[]) {`n  return orders.filter((o) => !o.sent)`n}"
Set-Content "$shelf\src\shelves.ts" "export const shelf = 12"
Set-Content "$shelf\README.md" "# Bookshelf`n`nA small shop.`n`n``````mermaid`nflowchart LR`n  A[Order] --> B[Paid]`n``````"
Push-Location $shelf; git init -q; git add -A; git commit -qm "First shelf"; Pop-Location
$env:HOME = $home2
$app = Start-Process $Program -ArgumentList "`"$shelf`"" -PassThru -RedirectStandardError "$Out\log.txt"
function Shot($name) {
  $b = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
  $p = New-Object System.Drawing.Bitmap $b.Width, $b.Height
  [System.Drawing.Graphics]::FromImage($p).CopyFromScreen($b.Location, [System.Drawing.Point]::Empty, $b.Size)
  $p.Save("$Out\$name.png")
}
function Press($keys, $wait = 1500) { [System.Windows.Forms.SendKeys]::SendWait($keys); Start-Sleep -Milliseconds $wait }
Start-Sleep 8
Shot "1-start"
(New-Object -ComObject WScript.Shell).AppActivate($app.Id) | Out-Null
Press "{ESC}"; Shot "2-window"
Press "^p"; Press "orders"; Press "{ENTER}" 2500; Shot "3-file"
Press "^t" 5000; Press "cd src{ENTER}" 2500; Press "dir{ENTER}" 2500; Shot "4-terminal"
Press "^+p"; Press "readme"; Press "{ENTER}" 2000; Press "^k"; Press "v" 5000; Shot "5-markdown"
Press "%+g" 2000; Shot "6-git"
Press "^," 2000; Shot "7-settings"
$app.Refresh()
if ($app.HasExited) { Write-Output "it ended: $($app.ExitCode)"; Get-Content "$Out\log.txt"; exit 1 }
"memory: {0:N0} MB private, {1:N0} MB working set" -f ($app.PrivateMemorySize64 / 1MB), ($app.WorkingSet64 / 1MB)
Stop-Process $app
Get-Content "$Out\log.txt" | Select-Object -Last 20
