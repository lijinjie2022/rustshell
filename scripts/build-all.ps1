# Full build: every plugin into payload\, then the launcher with all of them embedded (one self-contained exe).
#   powershell -ExecutionPolicy Bypass -File scripts\build-all.ps1
# Close a running plugin-launcher.exe first.
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot

# No local path inside the binaries: panic messages would otherwise carry the build folder's path, which both leaks it
# and spells out the pre-rename folder name. Stripping the prefix turns them into ".\common\src\style.rs".
if (-not $env:RUSTFLAGS -or $env:RUSTFLAGS -notmatch 'remap-path-prefix') {
    $env:RUSTFLAGS = ("$env:RUSTFLAGS --remap-path-prefix=$root=.").Trim()
}

& "$PSScriptRoot\build-plugins.ps1"
Push-Location $root
try { cargo build --release -p plugin-launcher; if ($LASTEXITCODE) { throw 'launcher build failed' } } finally { Pop-Location }
Write-Host "done: $root\target\release\plugin-launcher.exe"
