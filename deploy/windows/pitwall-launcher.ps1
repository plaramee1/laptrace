# Pit wall auto-open on Windows (#71 on Linux, #263): the same watcher as
# deploy/pitwall-launcher/pitwall-launcher.sh. Polls the laptrace server; when
# the game connects, opens the pit wall (/#/pitwall) in an Edge or Chrome app
# window with its own profile; when the game has been gone over a minute,
# closes it again unless the setting says leave it (GET/PUT /api/pitwall-launcher).
# A window closed by hand stays closed until the game next connects after a break.
#
#   pitwall-launcher.ps1                  watch (what the logon task runs)
#   pitwall-launcher.ps1 -Install [-Position 1920,0]   start it at logon (task laptrace-pitwall)
#   pitwall-launcher.ps1 -Uninstall
#   pitwall-launcher.ps1 -Test            run the decision table checks
# -Position: top-left of the monitor for the pit wall (its window opens full
# screen there); default: the browser's own choice, maximised.
param(
    [switch] $Install,
    [switch] $Uninstall,
    [switch] $Test,
    [string] $Position = '',
    [string] $Server = $(if ($env:LAPTRACE_URL) { $env:LAPTRACE_URL } else { 'http://localhost:8420' }),
    [int] $PollS = 3,
    [int] $GraceS = 60
)
$ErrorActionPreference = 'Stop'
$Task = 'laptrace-pitwall'
$ProfileDir = Join-Path $env:LOCALAPPDATA 'laptrace\pitwall-browser'

# What to do now: open, close or none (same table as the Linux watcher).
function Decide([bool] $enabled, [string] $onDisconnect, [bool] $connected, [bool] $running, [bool] $opened, [int] $goneS) {
    if ($connected) {
        if ($enabled -and -not $running -and -not $opened) { return 'open' }
    } elseif ($running -and $onDisconnect -eq 'close' -and $goneS -gt $GraceS) {
        return 'close'
    }
    return 'none'
}

function SelfTest {
    $fails = 0
    $cases = @(
        @('open', $true, 'close', $true, $false, $false, 0),    # game connects: open
        @('none', $false, 'close', $true, $false, $false, 0),   # turned off: do nothing
        @('none', $true, 'close', $true, $true, $true, 0),      # already open
        @('none', $true, 'close', $true, $false, $true, 0),     # closed by hand this visit
        @('none', $true, 'close', $false, $true, $true, 30),    # short drop: keep it
        @('close', $true, 'close', $false, $true, $true, 61),   # gone over a minute: close
        @('none', $true, 'leave', $false, $true, $true, 600),   # setting says leave it
        @('close', $false, 'close', $false, $true, $true, 61),  # turned off later: still tidy up
        @('none', $true, 'close', $false, $false, $true, 600)   # nothing open
    )
    foreach ($c in $cases) {
        $got = Decide $c[1] $c[2] $c[3] $c[4] $c[5] $c[6]
        if ($got -ne $c[0]) { Write-Host "FAIL decide $($c[1..6] -join ' '): got $got, want $($c[0])"; $fails++ }
    }
    if ($fails -eq 0) { Write-Host 'pitwall-launcher: decide ok' }
    exit $fails
}

function Browser {
    foreach ($exe in 'msedge.exe', 'chrome.exe') {
        foreach ($root in 'HKCU:', 'HKLM:') {
            $p = (Get-ItemProperty "$root\SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths\$exe" -ErrorAction SilentlyContinue).'(default)'
            if ($p -and (Test-Path $p)) { return $p }
        }
    }
    return $null
}

function OurProcesses {
    Get-CimInstance Win32_Process -Filter "Name='msedge.exe' OR Name='chrome.exe'" -ErrorAction SilentlyContinue |
        Where-Object { $_.CommandLine -and $_.CommandLine.Contains("--user-data-dir=`"$ProfileDir`"") }
}

function OpenPitwall {
    $b = Browser
    if (-not $b) { Write-Host 'pitwall-launcher: no Edge or Chrome found'; return $false }
    New-Item -ItemType Directory -Force $ProfileDir | Out-Null
    Write-Host 'pitwall-launcher: game connected, opening the pit wall'
    $a = @("--user-data-dir=`"$ProfileDir`"", "--app=$Server/#/pitwall", '--no-first-run', '--no-default-browser-check',
        '--hide-crash-restore-bubble', '--autoplay-policy=no-user-gesture-required')
    if ($Position) { $a += @("--window-position=$Position", '--start-fullscreen') } else { $a += '--start-maximized' }
    Start-Process -FilePath $b -ArgumentList $a | Out-Null
    return $true
}

function ClosePitwall {
    Write-Host "pitwall-launcher: game gone for over ${GraceS}s, closing the pit wall"
    foreach ($p in OurProcesses) { Stop-Process -Id $p.ProcessId -Force -ErrorAction SilentlyContinue }
}

function Watch {
    $enabled = $true; $onDisconnect = 'close'; $opened = $false; $lastSeen = [DateTimeOffset]::MinValue
    Write-Host "pitwall-launcher: watching $Server (profile $ProfileDir)"
    while ($true) {
        $now = [DateTimeOffset]::Now
        try {
            $s = Invoke-RestMethod -TimeoutSec 2 "$Server/api/pitwall-launcher"
            $enabled = $s.enabled -ne $false
            $onDisconnect = if ($s.on_disconnect) { $s.on_disconnect } else { 'close' }
        } catch { }  # keep the last known settings while the server is away
        $connected = $false
        try { $connected = (Invoke-RestMethod -TimeoutSec 2 "$Server/api/live").connected -eq $true } catch { }
        if ($connected) { $lastSeen = $now }
        $gone = if ($lastSeen -eq [DateTimeOffset]::MinValue) { [int]::MaxValue } else { [int]($now - $lastSeen).TotalSeconds }
        if (-not $connected -and $gone -gt $GraceS) { $opened = $false }
        $running = [bool](OurProcesses)
        switch (Decide $enabled $onDisconnect $connected $running $opened $gone) {
            'open' { if (OpenPitwall) { $opened = $true } }
            'close' { ClosePitwall }
        }
        if ($connected -and $running) { $opened = $true }
        Start-Sleep -Seconds $PollS
    }
}

if ($Test) { SelfTest }
if ($Uninstall) {
    Unregister-ScheduledTask -TaskName $Task -Confirm:$false -ErrorAction SilentlyContinue
    Write-Host "removed task $Task"
    return
}
if ($Install) {
    $argsLine = "-NoProfile -ExecutionPolicy Bypass -WindowStyle Hidden -File `"$PSCommandPath`" -Server $Server"
    if ($Position) { $argsLine += " -Position $Position" }
    $action = New-ScheduledTaskAction -Execute 'powershell.exe' -Argument $argsLine
    $trigger = New-ScheduledTaskTrigger -AtLogOn -User $env:USERNAME
    $settings = New-ScheduledTaskSettingsSet -ExecutionTimeLimit ([TimeSpan]::Zero) -RestartCount 99 -RestartInterval (New-TimeSpan -Minutes 1) -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries
    Register-ScheduledTask -TaskName $Task -Action $action -Trigger $trigger -Settings $settings -Description 'laptrace: opens the pit wall when a game connects' -Force | Out-Null
    Start-ScheduledTask -TaskName $Task
    Write-Host "installed: task $Task starts at logon and is running now (laptrace health shows it)"
    return
}
Watch
