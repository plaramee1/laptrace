@echo off
rem Starts laptrace (server, game bridges, voice if installed) with no window.
start "" /min powershell -NoProfile -ExecutionPolicy Bypass -WindowStyle Hidden -File "%~dp0start-laptrace.ps1" %*
