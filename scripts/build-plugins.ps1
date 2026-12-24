# Builds every plugin and copies the exes listed in payload.txt into payload\. No admin needed.
#   powershell -ExecutionPolicy Bypass -File scripts\build-plugins.ps1
# cargo only rebuilds what changed, so this is also the fast path after editing one plugin.
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot
function Build([string]$dir, [string[]]$a) {
    Push-Location $dir
    # Windows PowerShell 5.1 turns every line cargo writes to stderr into an error record, and with
    # $ErrorActionPreference = 'Stop' the first of them (a warning, not a failure) ends the build here. The preference is
    # lowered for the call only, and the exit code decides.
    $eap = $ErrorActionPreference
    $ErrorActionPreference = 'Continue'
    try { cargo build --release @a 2>&1 | Out-String | Write-Host; $code = $LASTEXITCODE } finally { Pop-Location; $ErrorActionPreference = $eap }
    if ($code) { throw "cargo build failed in $dir" }
}
Build $root '--workspace', '--exclude', 'plugin-launcher' # the launcher embeds payload\, so it is built after the copy
Build "$root\plugins\rust-search" @()                     # outside the workspace (needs panic = unwind, see Cargo.toml)
New-Item -ItemType Directory -Force "$root\payload" | Out-Null
foreach ($l in Get-Content "$root\payload.txt") {
    if ($l -match '^\s*(#|$)') { continue }
    $name, $src = $l -split '=', 2
    Copy-Item (Join-Path $root $src.Trim()) (Join-Path "$root\payload" $name.Trim()) -Force
}
Write-Host "payload\ refreshed"
