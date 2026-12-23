# tools/fetch-bundled-git.ps1 - fetch the pinned MinGit zip that the NSIS
# installer's optional bundled-git step embeds (Phase 6 part 6n).
#
# Build prerequisite (5h pattern: helpers first, then `cargo tauri build`):
# the hook embeds the zip by its pinned name, so a missing or mismatched
# file fails makensis with a "file not found". Run this once per checkout
# (or after bumping the pin below); the installer build depends on it.
#
# Idempotent: skips when the zip is present and matches the pinned SHA256.
# -Force re-fetches unconditionally.

param(
    [switch]$Force
)

$ErrorActionPreference = 'Stop'

# Pin: version + archive name + SHA256 (verified on every fetch).
# Bump all three together; the hook file references the same name.
$Version = '2.56.1.windows.2'
$ZipName = 'MinGit-2.56.1.2-64-bit.zip'
$Sha256  = 'e9a9cad9be796c049d2bf709aadb728d85615011675b8e0c67548bda66f30d28'
$Url = "https://github.com/git-for-windows/git/releases/download/v$Version/$ZipName"

$RepoRoot = Split-Path $PSScriptRoot -Parent
$Dest = Join-Path $RepoRoot "app\src-tauri\bundled-git\$ZipName"

if ((Test-Path $Dest) -and -not $Force) {
    $hash = (Get-FileHash $Dest -Algorithm SHA256).Hash.ToLowerInvariant()
    if ($hash -eq $Sha256) {
        Write-Host "bundled git present and verified: $Dest"
        return
    }
    Write-Host "existing zip hash mismatch - re-fetching"
}

New-Item -ItemType Directory -Force -Path (Split-Path $Dest) | Out-Null
Write-Host "fetching $Url"
curl.exe -L --retry 3 --fail -sS -o "$Dest.tmp" $Url
if ($LASTEXITCODE -ne 0) {
    Remove-Item "$Dest.tmp" -ErrorAction SilentlyContinue
    throw "download failed (curl exit $LASTEXITCODE)"
}

$hash = (Get-FileHash "$Dest.tmp" -Algorithm SHA256).Hash.ToLowerInvariant()
if ($hash -ne $Sha256) {
    Remove-Item "$Dest.tmp" -ErrorAction SilentlyContinue
    throw "SHA256 mismatch: got $hash, expected $Sha256"
}
Move-Item -Force "$Dest.tmp" $Dest

# Layout guard: the zip must carry cmd/git.exe at its root (the executor
# resolves <bundled>\git\cmd\git.exe).
Add-Type -AssemblyName System.IO.Compression.FileSystem
$archive = [System.IO.Compression.ZipFile]::OpenRead($Dest)
try {
    $hasGit = [bool]($archive.Entries | Where-Object { $_.FullName -eq 'cmd/git.exe' })
    if (-not $hasGit) {
        throw "layout guard: $ZipName does not contain cmd/git.exe"
    }
    Write-Host "layout guard ok: cmd/git.exe present ($($archive.Entries.Count) entries)"
}
finally {
    $archive.Dispose()
}

Write-Host "bundled git ready: $Dest"