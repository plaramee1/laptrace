# Removes laptrace's shortcuts and stops it. Keeps your laps and settings in
# %LOCALAPPDATA%\laptrace (delete that folder yourself to remove them too).
$ErrorActionPreference = 'Continue'
Remove-Item -Recurse (Join-Path ([Environment]::GetFolderPath('Programs')) 'laptrace') -ErrorAction SilentlyContinue
Remove-Item (Join-Path ([Environment]::GetFolderPath('Startup')) 'laptrace.lnk') -ErrorAction SilentlyContinue
Get-Process laptrace-server, laptrace-bridge -ErrorAction SilentlyContinue | Stop-Process -Force
Write-Host "Removed the shortcuts and stopped laptrace. Your data is still in $env:LOCALAPPDATA\laptrace."
