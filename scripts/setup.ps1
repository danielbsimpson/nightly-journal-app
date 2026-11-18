$ErrorActionPreference = "Stop"

$repoRoot = Split-Path -Parent $PSScriptRoot
Push-Location $repoRoot
try {
    $pythonCommand = Get-Command python -ErrorAction SilentlyContinue
    if (-not $pythonCommand) {
        throw "Python 3.10 or newer is required. Install Python and retry."
    }

    & $pythonCommand.Source -c "import sys; raise SystemExit(sys.version_info < (3, 10))"
    if ($LASTEXITCODE -ne 0) {
        throw "Python 3.10 or newer is required."
    }

    $venvPython = Join-Path $repoRoot ".venv\Scripts\python.exe"
    if (-not (Test-Path $venvPython)) {
        & $pythonCommand.Source -m venv (Join-Path $repoRoot ".venv")
        if ($LASTEXITCODE -ne 0) {
            throw "Could not create the virtual environment."
        }
    }

    & $venvPython -m pip install -r (Join-Path $repoRoot "requirements.txt")
    if ($LASTEXITCODE -ne 0) {
        throw "Dependency installation failed. Check the pip output and retry."
    }

    New-Item -ItemType Directory -Force -Path (Join-Path $repoRoot "journals\.trash") | Out-Null
    $llamaServer = Get-Command llama-server -ErrorAction SilentlyContinue
    if ($llamaServer) {
        Write-Host "Found llama-server: $($llamaServer.Source)"
    }
    else {
        Write-Warning "llama-server was not found on PATH. Processing will be unavailable until it is installed and running."
    }

    Write-Host "Setup complete. Configure .env, then run: .\scripts\dev.ps1 start"
}
finally {
    Pop-Location
}
