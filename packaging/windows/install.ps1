# Sets laptrace up for this Windows user (#256): Start menu shortcuts, start at
# logon (a Startup-folder shortcut; no admin needed), then starts it and opens
# the first-run page. Run it from the unzipped folder; keep the folder where it is.
#   powershell -ExecutionPolicy Bypass -File install.ps1 [-NoAutostart]
param([switch] $NoAutostart)
$ErrorActionPreference = 'Stop'
$here = $PSScriptRoot
$shell = New-Object -ComObject WScript.Shell

function Shortcut($path, $arguments, $desc) {
    $s = $shell.CreateShortcut($path)
    $s.TargetPath = Join-Path $here 'start-laptrace.cmd'
    $s.Arguments = $arguments
    $s.WorkingDirectory = $here
    $s.IconLocation = (Join-Path $here 'laptrace-server.exe') + ',0'
    $s.Description = $desc
    $s.WindowStyle = 7
    $s.Save()
}

$menu = Join-Path ([Environment]::GetFolderPath('Programs')) 'laptrace'
New-Item -ItemType Directory -Force $menu | Out-Null
Shortcut (Join-Path $menu 'laptrace.lnk') '' 'Start laptrace and open it'
$startup = Join-Path ([Environment]::GetFolderPath('Startup')) 'laptrace.lnk'
if ($NoAutostart) {
    Remove-Item $startup -ErrorAction SilentlyContinue
} else {
    Shortcut $startup '-NoBrowser' 'Start laptrace at logon'
}
Write-Host "Installed: Start menu > laptrace$(if (-not $NoAutostart) { ', and it starts at logon' })."
Write-Host "Data (laps, settings, Python venvs): $env:LOCALAPPDATA\laptrace"
& (Join-Path $here 'start-laptrace.cmd')
