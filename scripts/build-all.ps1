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
# cargo's warnings arrive on stderr, which Windows PowerShell 5.1 turns into error records; with
# $ErrorActionPreference = 'Stop' the first warning aborted the build (see build-plugins.ps1)
$eap = $ErrorActionPreference
$ErrorActionPreference = 'Continue'
try { cargo build --release -p plugin-launcher 2>&1 | Out-String | Write-Host; $code = $LASTEXITCODE } finally { Pop-Location; $ErrorActionPreference = $eap }
if ($code) { throw 'launcher build failed' }
Write-Host "done: $root\target\release\plugin-launcher.exe"
