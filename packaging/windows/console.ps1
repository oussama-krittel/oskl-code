# Puts Microsoft's own console (conpty.dll and OpenConsole.exe, from Windows Terminal, MIT) in $Out.
# With it beside the app, programs in its terminals have the mouse, full screen and pictures on every
# Windows; without it they get the console Windows came with, which older ones hold these back in.
param([Parameter(Mandatory)][string]$Out)
$ErrorActionPreference = "Stop"
$version = "1.25.261109001"
$sha512 = "wA6Fbai2mUlsF2J+pmtWEoRTHiAisIGobFxJ9u4r9XFEug9JnOn0zucPLIb/ez93Jm4JUXr8pj+XAswWZpzLXg=="
$work = Join-Path ([IO.Path]::GetTempPath()) ([Guid]::NewGuid())
New-Item -ItemType Directory -Force $work, $Out | Out-Null
$zip = Join-Path $work "console.zip"
Invoke-WebRequest -UseBasicParsing "https://api.nuget.org/v3-flatcontainer/microsoft.windows.console.conpty/$version/microsoft.windows.console.conpty.$version.nupkg" -OutFile $zip
$got = [Convert]::ToBase64String([Security.Cryptography.SHA512]::Create().ComputeHash([IO.File]::ReadAllBytes($zip)))
if ($got -ne $sha512) { throw "the console's download isn't the one expected" }
Expand-Archive $zip "$work\all"
$files = "$work\all\runtimes\win-x64\native\conpty.dll", "$work\all\build\native\runtimes\x64\OpenConsole.exe"
foreach ($f in $files) {
  $s = Get-AuthenticodeSignature $f
  if ($s.Status -ne "Valid" -or $s.SignerCertificate.Subject -notlike "*O=Microsoft Corporation*") { throw "$f isn't signed by Microsoft" }
  Copy-Item $f $Out
}
Remove-Item -Recurse $work
