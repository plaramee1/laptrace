# Runs laptrace on Windows (#256): the server, a bridge for whichever game is
# running, and the engineer's voice when its venv is installed. Stops them all
# when the server exits. Logs: %LOCALAPPDATA%\laptrace\*.log
#   start-laptrace.ps1 [-NoBrowser] [-Port 8420]
param([switch] $NoBrowser, [int] $Port = 8420)
$ErrorActionPreference = 'Stop'
$here = $PSScriptRoot
$data = Join-Path $env:LOCALAPPDATA 'laptrace'
New-Item -ItemType Directory -Force $data | Out-Null

if (Get-NetTCPConnection -LocalPort $Port -State Listen -ErrorAction SilentlyContinue) {
    # Already running: just open it.
    if (-not $NoBrowser) { Start-Process "http://localhost:$Port/" }
    return
}

$env:LAPTRACE_ML_DIR = Join-Path $here 'ml'
$server = Start-Process -FilePath (Join-Path $here 'laptrace-server.exe') `
    -ArgumentList @('--http-port', $Port, '--web-dir', "`"$(Join-Path $here 'web')`"") `
    -WorkingDirectory $data -WindowStyle Hidden -PassThru `
    -RedirectStandardError (Join-Path $data 'server.log') -RedirectStandardOutput (Join-Path $data 'server.out.log')

$children = @()
$voicePy = Join-Path $data 'venv-voice\Scripts\python.exe'
if ((Test-Path $voicePy) -and (Test-Path (Join-Path $data 'venv-voice\.laptrace-ready'))) {
    $children += Start-Process -FilePath $voicePy -ArgumentList @("`"$(Join-Path $here 'voice\server.py')`"", '--port', '8422') `
        -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $data 'voice.log') -RedirectStandardOutput (Join-Path $data 'voice.out.log')
}

if (-not $NoBrowser) {
    for ($i = 0; $i -lt 40 -and -not (Get-NetTCPConnection -LocalPort $Port -State Listen -ErrorAction SilentlyContinue); $i++) { Start-Sleep -Milliseconds 250 }
    Start-Process "http://localhost:$Port/"
}

# One bridge per running game; each exits 10 s after its game closes.
$games = @(
    @{ game = 'ac'; exes = @('acs.exe') },
    @{ game = 'acc'; exes = @('AC2-Win64-Shipping.exe') },
    @{ game = 'evo'; exes = @('AssettoCorsaEVO.exe') },
    @{ game = 'rally'; exes = @('acr.exe', 'acr-Win64-Shipping.exe') }
)
$bridges = @{}
$bridge = Join-Path $here 'laptrace-bridge.exe'
try {
    while (-not $server.HasExited) {
        foreach ($g in $games) {
            $b = $bridges[$g.game]
            if ($b -and -not $b.HasExited) { continue }
            $names = $g.exes | ForEach-Object { [IO.Path]::GetFileNameWithoutExtension($_) }
            if (Get-Process -Name $names -ErrorAction SilentlyContinue) {
                $bridges[$g.game] = Start-Process -FilePath $bridge -WindowStyle Hidden -PassThru `
                    -ArgumentList @('--game', $g.game, '--target', '127.0.0.1:8421', '--wait-for', ($g.exes -join ','), '--wait-secs', '30') `
                    -RedirectStandardError (Join-Path $data "bridge-$($g.game).log") -RedirectStandardOutput (Join-Path $data "bridge-$($g.game).out.log")
            }
        }
        Start-Sleep -Seconds 2
    }
} finally {
    foreach ($p in @($children) + @($bridges.Values)) { if ($p -and -not $p.HasExited) { Stop-Process -Id $p.Id -Force -ErrorAction SilentlyContinue } }
}
