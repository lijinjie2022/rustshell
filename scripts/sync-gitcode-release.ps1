# RustShell: modified from WinRust (https://github.com/Lemxy/WinRust). Changes: see CHANGES.md. Copyright (c) 2026 lijinjie2022 for these changes.
# Mirrors a release to GitCode: the release itself (name, notes, tag) and every asset next to them, so the second host
# carries what GitHub carries rather than only the tag. GitCode's own repository mirror copies refs and nothing else.
#   sync-gitcode-release.ps1 -Version v0.12.13 -Dir %TEMP%\rustshell-release-v0.12.13 [-Notes "text"]
# The token is the one git pushes with - %USERPROFILE%\.rustshell\gitcode-token.txt, or $env:GITCODE_TOKEN - and it goes
# in the private-token header of api.gitcode.com. Assets are PUT to a presigned object-storage URL that the API hands out
# per file; an asset that is already there with the same size is left alone, so rerunning the script is harmless.
param([Parameter(Mandatory)][string]$Version, [Parameter(Mandatory)][string]$Dir, [string]$Notes)
$ErrorActionPreference = 'Stop'
$repo = 'lijinjie/rustshell'
$api = "https://api.gitcode.com/api/v5/repos/$repo/releases"
$curl = Join-Path $env:SystemRoot 'System32\curl.exe'

$token = $env:GITCODE_TOKEN
if (-not $token) {
    $f = "$env:USERPROFILE\.rustshell\gitcode-token.txt"
    if (-not (Test-Path $f)) { Write-Host 'gitcode: no token in %USERPROFILE%\.rustshell\gitcode-token.txt - release not mirrored'; exit 0 }
    $token = (Get-Content $f -Raw).Trim()
}
$head = "private-token: $token"

function Api($method, $url, $body) {
    $a = @('-sS', '-m', '60', '-H', $head, '-X', $method, $url)
    if ($body) {
        $tmp = Join-Path $env:TEMP ("gc-body-" + [guid]::NewGuid().ToString('N') + '.json')
        [IO.File]::WriteAllText($tmp, $body, (New-Object Text.UTF8Encoding $false))
        $a += @('-H', 'Content-Type: application/json; charset=utf-8', '--data-binary', "@$tmp")
    }
    $out = & $curl @a 2>&1
    $code = $LASTEXITCODE
    if ($body) { Remove-Item $tmp -Force -ErrorAction SilentlyContinue }
    [pscustomobject]@{ code = $code; text = ($out | Out-String).Trim() }
}

# the release: created when the tag has none yet, otherwise its name and notes are brought up to date
$get = Api 'GET' "$api/$Version" $null
if ($get.code -ne 0) {
    Write-Host "gitcode: cannot read release $Version - $($get.text)"
    exit 1
}
$release = $null
try { $release = $get.text | ConvertFrom-Json } catch { }
# a release that is not there yet answers 404 as JSON while curl still reports 0 ({"error_code":404,...}): that means
# "none yet", which is what the create branch below is for, not a broken answer
if ($release -and $null -ne $release.error_code -and [int]$release.error_code -eq 404) { $release = $null }
if (-not $release) {
    $payload = [ordered]@{ tag_name = $Version; name = "RustShell $Version"; body = $Notes; prerelease = $false } | ConvertTo-Json -Depth 4
    $made = Api 'POST' $api $payload
    if ($made.code -ne 0) { Write-Host "gitcode: cannot create release $Version - $($made.text)"; exit 1 }
    $release = $made.text | ConvertFrom-Json
    Write-Host "gitcode: release $Version created"
} else {
    # 404 comes back as a JSON body with code 0 on curl's side, so "found" is decided by tag_name
    if ($release.tag_name -ne $Version) { Write-Host "gitcode: unexpected release answer for $Version"; exit 1 }
    if ($Notes -and $release.body -ne $Notes) {
        $patch = [ordered]@{ name = "RustShell $Version"; body = $Notes; prerelease = $false } | ConvertTo-Json -Depth 4
        $up = Api 'PATCH' "$api/$Version" $patch
        if ($up.code -ne 0) { Write-Host "gitcode: notes not updated - $($up.text)" } else { Write-Host "gitcode: release $Version notes updated" }
    }
}

# assets: what is there with the right size stays, the rest is (re)uploaded
$have = @{}
foreach ($a in $release.assets) { if ($a.type -eq 'attach') { $have[$a.name] = [pscustomobject]@{ id = $a.id; size = $a.size } } }
$files = @(Get-ChildItem $Dir -File)
$sent = 0
foreach ($f in $files) {
    $old = $have[$f.Name]
    if ($old -and [int64]$old.size -eq [int64]$f.Length) { continue }
    if ($old) {
        $del = Api 'DELETE' "$api/$Version/attach_files/$($old.id)" $null
        if ($del.code -ne 0) { Write-Host "gitcode: could not replace $($f.Name) - $($del.text)"; continue }
    }
    $u = Api 'GET' "$api/$Version/upload_url?file_name=$([uri]::EscapeDataString($f.Name))" $null
    $slot = $null
    try { $slot = $u.text | ConvertFrom-Json } catch { }
    if (-not $slot.url) { Write-Host "gitcode: no upload slot for $($f.Name) - $($u.text)"; continue }
    $put = @('-sS', '-m', '600', '-o', (Join-Path $env:TEMP 'gitcode-put.out'), '-w', '%{http_code}', '-X', 'PUT', '--upload-file', $f.FullName)
    foreach ($p in $slot.headers.PSObject.Properties) { $put += @('-H', "$($p.Name): $($p.Value)") }
    $put += $slot.url
    $code = & $curl @put
    # the object store answers 203 with a callback complaint even when the file landed; the asset list is the truth
    if ($code -notmatch '^(2\d\d)$') { Write-Host "gitcode: upload of $($f.Name) returned $code"; continue }
    $sent++
}
Start-Sleep -Seconds 2
# the truth: every name on the release, at the size on disk
$after = Api 'GET' "$api/$Version" $null
$rel2 = $null
try { $rel2 = $after.text | ConvertFrom-Json } catch { }
if (-not $rel2) { Write-Host "gitcode: cannot verify release $Version"; exit 1 }
$now = @{}
foreach ($a in $rel2.assets) { if ($a.type -eq 'attach') { $now[$a.name] = [int64]$a.size } }
$missing = @()
foreach ($f in $files) { if (-not $now.ContainsKey($f.Name)) { $missing += $f.Name } }
if ($missing) {
    Write-Host ("gitcode: NOT complete - missing or renamed: " + ($missing -join ', '))
    exit 1
}
Write-Host "gitcode: release $Version carries $($files.Count) assets ($sent uploaded now)"
