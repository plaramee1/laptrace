# Build the Windows zip from a release build (#256). Run from the repo root
# after `cargo build --release -p laptrace-server -p laptrace-bridge` and
# `npm run build` in web/:
#   packaging/windows/package.ps1 -Version v0.2.0 -Out dist
param(
    [Parameter(Mandatory)] [string] $Version,
    [string] $Out = 'dist'
)
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path (Join-Path $PSScriptRoot '..\..')).Path
$name = "laptrace-$Version-windows-x64"
$stage = Join-Path $root "target\package\$name"
if (Test-Path $stage) { Remove-Item -Recurse -Force $stage }
New-Item -ItemType Directory -Force $stage | Out-Null

function Need($path) { if (-not (Test-Path $path)) { throw "missing $path (build it first)" }; $path }

Copy-Item (Need "$root\target\release\laptrace-server.exe") $stage
Copy-Item (Need "$root\target\release\laptrace-bridge.exe") $stage
Copy-Item -Recurse (Need "$root\web\dist") "$stage\web"
# ML driver (training; driving the car is Linux-only for now, #255).
New-Item -ItemType Directory "$stage\ml" | Out-Null
Copy-Item -Recurse "$root\ml\laptrace_ml" "$stage\ml\laptrace_ml"
Copy-Item "$root\ml\requirements.txt", "$root\ml\README.md" "$stage\ml"
Get-ChildItem -Recurse -Directory -Filter __pycache__ "$stage\ml" | Remove-Item -Recurse -Force
# Engineer voice sidecar (Kokoro + Whisper).
New-Item -ItemType Directory "$stage\voice" | Out-Null
Copy-Item "$root\deploy\laptrace-voice\server.py", "$root\deploy\laptrace-voice\requirements.txt" "$stage\voice"
# The CSP app for Assetto Corsa (copied into the game by the user).
Copy-Item -Recurse "$root\csp-app\laptrace" "$stage\csp-app-laptrace"
foreach ($f in 'start-laptrace.ps1', 'start-laptrace.cmd', 'install.ps1', 'uninstall.ps1', 'setup-venv.ps1', 'README.txt') {
    Copy-Item "$PSScriptRoot\$f" $stage
}
# setup-voice.ps1 comes with the Windows audio work (#263); shipped when present.
foreach ($f in Get-ChildItem "$PSScriptRoot\setup-*.ps1") { Copy-Item $f.FullName $stage -Force }
# Pit-wall auto-open as a logon task (#263): pitwall-launcher.ps1 -Install.
Copy-Item "$root\deploy\windows\pitwall-launcher.ps1" $stage
Set-Content -Path "$stage\VERSION" -Value $Version -NoNewline

New-Item -ItemType Directory -Force (Join-Path $root $Out) | Out-Null
$zip = Join-Path (Resolve-Path (Join-Path $root $Out)).Path "$name.zip"
if (Test-Path $zip) { Remove-Item $zip }
Compress-Archive -Path $stage -DestinationPath $zip
Write-Host "wrote $zip"
