# The first-run page's one-click Python install, from a console (#256):
# makes %LOCALAPPDATA%\laptrace\venv-<kind> and installs its packages
# (PyTorch with CUDA from download.pytorch.org). Needs Python 3.12 (python.org).
#   setup-venv.ps1 -Kind voice    # engineer voice: Kokoro + Whisper
#   setup-venv.ps1 -Kind ml       # ML driver: PyTorch
param([Parameter(Mandatory)] [ValidateSet('voice', 'ml')] [string] $Kind)
$ErrorActionPreference = 'Stop'
$here = $PSScriptRoot
$data = Join-Path $env:LOCALAPPDATA 'laptrace'
$venv = Join-Path $data "venv-$Kind"
$reqs = if ($Kind -eq 'ml') { Join-Path $here 'ml\requirements.txt' } else { Join-Path $here 'voice\requirements.txt' }

$py = $null
foreach ($t in @(@('py', '-3.12'), @('py', '-3'), @('python'))) {
    $rest = @($t | Select-Object -Skip 1)
    try { $v = & $t[0] @rest --version 2>&1; if ("$v" -match '^Python 3') { $py = $t; break } } catch { }
}
if (-not $py) { throw 'Python 3 not found. Install Python 3.12 from python.org (tick "Add to PATH") and run this again.' }

New-Item -ItemType Directory -Force $data | Out-Null
$rest = @($py | Select-Object -Skip 1)
& $py[0] @rest -m venv $venv; if ($LASTEXITCODE) { throw 'could not make the venv' }
$vpy = Join-Path $venv 'Scripts\python.exe'
& $vpy -m pip install --upgrade pip; if ($LASTEXITCODE) { throw 'pip upgrade failed' }
& $vpy -m pip install --disable-pip-version-check -r $reqs --index-url https://download.pytorch.org/whl/cu128 --extra-index-url https://pypi.org/simple
if ($LASTEXITCODE) { throw 'installing the packages failed' }
New-Item -ItemType File -Force (Join-Path $venv '.laptrace-ready') | Out-Null

if ($Kind -eq 'ml') {
    # Tell the server which python runs the ML driver (read at its next start).
    $file = Join-Path $data 'setup.json'
    $saved = if (Test-Path $file) { Get-Content -Raw $file | ConvertFrom-Json } else { [pscustomobject]@{ done = $false; env = [pscustomobject]@{} } }
    if (-not $saved.env) { $saved | Add-Member -Force env ([pscustomobject]@{}) }
    $saved.env | Add-Member -Force LAPTRACE_ML_PYTHON $vpy
    $saved | ConvertTo-Json -Depth 4 | Set-Content -Encoding utf8 $file
}
if ($Kind -eq 'voice') { & (Join-Path $here 'setup-voice.ps1') -Venv $venv }  # models + speak/hear check (#263)
Write-Host "Installed $Kind in $venv. Restart laptrace to use it."
