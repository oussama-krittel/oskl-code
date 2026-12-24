# Builds the Windows download, on Windows: OSKL-Code-Windows-x64.zip in $Out.
# OSKL_BINARY=path packages a binary that is already built.
param([string]$Out = "target\windows")
$ErrorActionPreference = "Stop"
Set-Location (Join-Path $PSScriptRoot "..\..")
$version = (Select-String -Path Cargo.toml -Pattern '^version = "(.*)"').Matches[0].Groups[1].Value
$binary = $env:OSKL_BINARY
if (-not $binary) {
  cargo build --release --locked --bin oskl
  if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
  $target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { "target" }
  $binary = Join-Path $target "release\oskl.exe"
}
$work = Join-Path ([IO.Path]::GetTempPath()) ([Guid]::NewGuid())
$app = Join-Path $work "oskl-code"
New-Item -ItemType Directory -Force "$app\licenses", $Out | Out-Null
Copy-Item $binary "$app\oskl-code.exe"
Copy-Item packaging\windows\icon.ico, packaging\windows\install.cmd, packaging\windows\install.ps1 $app
& "$PSScriptRoot\console.ps1" $app
Copy-Item packaging\windows\ConPTY-LICENSE.txt "$app\licenses"
Copy-Item LICENSE "$app\licenses\OSKL-Code.txt"
Copy-Item assets\fonts\SymbolsNerdFont-LICENSE.txt, assets\fonts\linux\DejaVu-LICENSE.txt "$app\licenses"
# (The names are needed: without them -NoNewline writes nothing, and says nothing.)
Set-Content -NoNewline -Path "$app\VERSION" -Value $version
$zip = Join-Path $Out "OSKL-Code-Windows-x64.zip"
if (Test-Path $zip) { Remove-Item $zip }
Compress-Archive -Path $app -DestinationPath $zip
Remove-Item -Recurse $work
Get-Item $zip
