# Windows engineer voice, after its venv exists (#263): downloads the models
# (Kokoro-82M speech, Whisper small.en for push-to-talk, ~0.9 GB) so the first
# start is not a long wait, then starts the voice on a scratch port and checks
# that it speaks and hears. The venv itself comes from the setup page or
# `setup-venv.ps1 -Kind voice`, which calls this when it is done.
#   setup-voice.ps1 [-Venv <dir>] [-Cpu] [-SkipCheck]
# -Cpu checks it on the CPU (what a PC without an NVIDIA GPU gets anyway:
# the voice falls back to the CPU by itself).
param(
    [string] $Venv = (Join-Path $env:LOCALAPPDATA 'laptrace\venv-voice'),
    [switch] $Cpu,
    [switch] $SkipCheck,
    [int] $Port = 8429
)
$ErrorActionPreference = 'Stop'
$here = $PSScriptRoot
$py = Join-Path $Venv 'Scripts\python.exe'
if (-not (Test-Path $py)) { throw "No voice venv at ${Venv}: install it on the setup page or with setup-venv.ps1 -Kind voice." }
# The packaged zip has voice\server.py beside this script; a checkout has deploy\laptrace-voice.
$server = @((Join-Path $here 'voice\server.py'), (Join-Path $here '..\..\deploy\laptrace-voice\server.py')) | Where-Object { Test-Path $_ } | Select-Object -First 1
if (-not $server) { throw 'voice server.py not found beside this script' }

Write-Host '== GPU'
$cuda = & $py -c "import torch; print(torch.cuda.get_device_name(0) if torch.cuda.is_available() else '')"
if ($LASTEXITCODE) { throw 'torch does not load in the voice venv' }
if ($cuda -and -not $Cpu) { Write-Host "   CUDA: $cuda" } else { Write-Host '   CPU (speech takes about a second a phrase; Whisper is slower)'; $Cpu = $true }

Write-Host '== Models (first time ~0.9 GB, into your Hugging Face cache)'
& $py -c "from huggingface_hub import snapshot_download; snapshot_download('hexgrad/Kokoro-82M'); from faster_whisper.utils import download_model; download_model('small.en'); print('   ok')"
if ($LASTEXITCODE) { throw 'downloading the models failed' }

if ($SkipCheck) { return }
Write-Host "== Check: starting the voice on port $Port"
$log = Join-Path $env:TEMP 'laptrace-voice-check.log'
$vargs = @("`"$server`"", '--port', $Port, '--cache', "`"$(Join-Path $env:TEMP 'laptrace-voice-check-cache')`"")
if ($Cpu) { $vargs += '--cpu' }
$p = Start-Process -FilePath $py -ArgumentList $vargs -WindowStyle Hidden -PassThru -RedirectStandardError $log -RedirectStandardOutput "$log.out"
try {
    $health = $null
    for ($i = 0; $i -lt 180 -and -not $p.HasExited; $i++) {
        try { $health = Invoke-RestMethod -TimeoutSec 2 "http://127.0.0.1:$Port/health"; break } catch { Start-Sleep -Seconds 1 }
    }
    if (-not $health) { Get-Content $log -Tail 20 | Write-Host; throw "the voice did not start (log: $log)" }
    Write-Host "   running on $($health.device), Whisper: $(if ($health.whisper) { $health.whisper } else { 'OFF (push-to-talk cannot hear; see the log)' })"
    $wav = Join-Path $env:TEMP 'laptrace-voice-check.wav'
    Invoke-WebRequest -UseBasicParsing -Method Post -ContentType 'application/json' -Body '{"text":"Box this lap."}' -OutFile $wav "http://127.0.0.1:$Port/speak"
    Write-Host "   speaks: $((Get-Item $wav).Length) bytes of audio"
    if ($health.whisper) {
        $heard = Invoke-RestMethod -Method Post -ContentType 'audio/wav' -InFile $wav "http://127.0.0.1:$Port/transcribe"
        Write-Host "   hears: `"$($heard.text)`" in $($heard.ms) ms"
    }
    Remove-Item $wav -ErrorAction SilentlyContinue
    Write-Host 'Voice ready. Restart laptrace (Start menu > laptrace) to use it.'
} finally {
    if (-not $p.HasExited) { Stop-Process -Id $p.Id -Force }
}
