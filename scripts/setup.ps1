$ErrorActionPreference = "Stop"

$repoRoot = Split-Path -Parent $PSScriptRoot
$manifest = Join-Path $repoRoot "server\Cargo.toml"

Push-Location $repoRoot
try {
    $cargo = Get-Command cargo -ErrorAction SilentlyContinue
    if (-not $cargo) {
        throw "Rust/Cargo (edition 2024 / Rust 1.85+) is required. Install via https://rustup.rs and retry."
    }

    Write-Host "Found cargo: $($cargo.Source)"
    New-Item -ItemType Directory -Force -Path (Join-Path $repoRoot "journals\.trash") | Out-Null

    $whisperServer = Get-Command whisper-server -ErrorAction SilentlyContinue
    if ($whisperServer) {
        Write-Host "Found whisper-server: $($whisperServer.Source)"
    }
    else {
        Write-Warning "whisper-server was not found on PATH. Transcription will be unavailable until WHISPER_SERVER_BIN or WHISPER_SERVER_URL is configured."
    }

    $llamaServer = Get-Command llama-server -ErrorAction SilentlyContinue
    if ($llamaServer) {
        Write-Host "Found llama-server: $($llamaServer.Source)"
    }
    else {
        Write-Warning "llama-server was not found on PATH. Processing will be unavailable until LLAMA_SERVER_BIN or LLAMA_SERVER_URL is configured."
    }

    Write-Host "Building Nightly Journal Rust server..."
    & $cargo.Source build --manifest-path $manifest
    if ($LASTEXITCODE -ne 0) {
        throw "Cargo build failed. Check the output above and retry."
    }

    Write-Host "Setup complete. Copy .env.example to .env, then run: .\scripts\dev.ps1 start"
}
finally {
    Pop-Location
}
