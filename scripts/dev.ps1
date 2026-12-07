param(
    [ValidateSet("start", "backend", "frontend", "clean")]
    [string] $Task = "start"
)

$ErrorActionPreference = "Stop"
$repoRoot = Split-Path -Parent $PSScriptRoot
$venvPython = Join-Path $repoRoot ".venv\Scripts\python.exe"
Push-Location $repoRoot
try {
    if ($Task -eq "clean") {
        if (Test-Path $venvPython) {
            & $venvPython (Join-Path $PSScriptRoot "clean.py")
        }
        else {
            $pythonCommand = Get-Command python -ErrorAction SilentlyContinue
            if (-not $pythonCommand) {
                throw "Python was not found. Run .\scripts\setup.ps1 first."
            }
            & $pythonCommand.Source (Join-Path $PSScriptRoot "clean.py")
        }
        if ($LASTEXITCODE -ne 0) {
            throw "Cleanup failed."
        }
        return
    }

    if (-not (Test-Path $venvPython)) {
        throw "The virtual environment is missing. Run .\scripts\setup.ps1 first."
    }

    if ($Task -eq "frontend") {
        Write-Host "Serving the frontend and API together via backend.server"
    }
    elseif ($Task -eq "backend") {
        Write-Host "Running the backend with reload via backend.server"
    }
    else {
        Write-Host "Starting Nightly Journal via backend.server"
    }

    $arguments = @("-m", "backend.server")
    if ($Task -ne "start") {
        $arguments += "--reload"
    }
    & $venvPython @arguments
    if ($LASTEXITCODE -ne 0) {
        throw "The local app stopped with an error."
    }
}
finally {
    Pop-Location
}
