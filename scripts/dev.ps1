param(
    [ValidateSet("start", "headless", "build", "test", "test-pwa", "check", "clean")]
    [string] $Task = "start"
)

$ErrorActionPreference = "Stop"
$repoRoot = Split-Path -Parent $PSScriptRoot
$manifest = Join-Path $repoRoot "server\Cargo.toml"

Push-Location $repoRoot
try {
    $cargo = Get-Command cargo -ErrorAction SilentlyContinue
    if (-not $cargo) {
        throw "Rust/Cargo was not found on PATH. Install rustup from https://rustup.rs and retry."
    }

    switch ($Task) {
        "start" {
            Write-Host "Starting Nightly Journal Rust server (with system tray)..."
            & $cargo.Source run --manifest-path $manifest
        }
        "headless" {
            Write-Host "Starting Nightly Journal Rust server in headless mode (--no-tray)..."
            & $cargo.Source run --manifest-path $manifest -- --no-tray
        }
        "build" {
            & $cargo.Source build --manifest-path $manifest
        }
        "test" {
            & $cargo.Source test --manifest-path $manifest
        }
        "test-pwa" {
            & $cargo.Source build --manifest-path $manifest
            if ($LASTEXITCODE -ne 0) {
                throw "Cargo build failed."
            }
            $node = Get-Command node -ErrorAction SilentlyContinue
            if (-not $node) {
                throw "Node.js (20+) is required to run the mobile PWA browser acceptance suite."
            }
            & $node.Source --test (Join-Path $repoRoot "server\tests\pwa_acceptance.mjs")
        }
        "check" {
            & $cargo.Source clippy --manifest-path $manifest --all-targets
        }
        "clean" {
            & $cargo.Source clean --manifest-path $manifest
        }
    }

    if ($LASTEXITCODE -ne 0) {
        throw "Task '$Task' failed with exit code $LASTEXITCODE."
    }
}
finally {
    Pop-Location
}
