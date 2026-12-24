# Build the release helpers required by Tauri, then the debug workspace.
# Pass -Run to launch the app after a successful build.
param(
    [switch]$Run
)

$ErrorActionPreference = 'Stop'
$RepoRoot = Split-Path $PSScriptRoot -Parent
# Tauri's resource paths point to this directory, regardless of Cargo config.
$TargetDir = Join-Path $RepoRoot 'target'

Push-Location $RepoRoot
try {
    if (-not (Test-Path (Join-Path $RepoRoot 'node_modules'))) {
        & npm ci
        if ($LASTEXITCODE -ne 0) { throw "Frontend dependency install failed (npm exit $LASTEXITCODE)" }
    }
    & npm run build:frontend
    if ($LASTEXITCODE -ne 0) { throw "Frontend build failed (npm exit $LASTEXITCODE)" }

    & cargo build --target-dir $TargetDir --release -p gud-askpass -p gud-seqeditor -p gud-editor -p gud-unzip
    if ($LASTEXITCODE -ne 0) {
        throw "Helper build failed (cargo exit $LASTEXITCODE)"
    }

    # The two interfaces are built apart: together, each would get what only the
    # other asks of the crates they share.
    & cargo build --target-dir $TargetDir --workspace --exclude gitgud-native
    if ($LASTEXITCODE -ne 0) {
        throw "Workspace build failed (cargo exit $LASTEXITCODE)"
    }
    & cargo build --target-dir $TargetDir -p gitgud-native
    if ($LASTEXITCODE -ne 0) {
        throw "Native interface build failed (cargo exit $LASTEXITCODE)"
    }

    if ($Run) {
        Start-Process -FilePath (Join-Path $TargetDir 'debug\gitgud.exe') -WorkingDirectory $RepoRoot
    }
}
finally {
    Pop-Location
}
