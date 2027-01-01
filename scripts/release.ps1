# RustShell: modified from WinRust (https://github.com/Lemxy/WinRust). Changes: see CHANGES.md. Copyright (c) 2026 lijinjie2022 for these changes.
# Publishes a GitHub release with a fresh RustShell.exe and the same build unpacked as a zip.
#   release.ps1 v0.2.0 [-Notes "text"]
# Rebuilds everything (build-all.ps1), pushes pending changes, tags, uploads the exe and the zip.
# For the auto-updater (src/update) it also uploads manifest.txt and manifest.sig, signed with the
# private key in %USERPROFILE%\.rustshell\update-signing.key (tools/rustshell-sign). A key left at the old .winrust path is used too. Without one the release stops.
param([Parameter(Mandatory)][string]$Version, [string]$Notes)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot
Set-Location $root
if ($Version -notmatch '^v\d+\.\d+\.\d+$') { throw 'version must look like v0.2.0' }
# the installer shows its own version (CARGO_PKG_VERSION) and compares it with the latest release
# cargo refuses a leading zero ("0.12.00"), so the tag may be more spelled out than the crate version; both compare
# numerically in the updater, which is what matters
$num = ((($Version.TrimStart('v').Split('.')) | ForEach-Object { [string][int]$_ }) -join '.')
$toml = Get-Content "$root\Cargo.toml" -Raw
$toml = [regex]::Replace($toml, '(?m)^version = "[^"]*"', "version = `"$num`"", 1)
[IO.File]::WriteAllText("$root\Cargo.toml", $toml)
& "$PSScriptRoot\build-all.ps1"
# Self-signed Authenticode pass, when this machine holds the private key: the plugins are signed first, the launcher is
# then rebuilt so it embeds the signed bytes, and the launcher is signed last. Signing after the fact would break the
# updater: it compares the embedded bytes with the installed files and would put the unsigned copies back.
$cerPath = "$root\certs\RustShell-selfsigned.cer"
$signer = $null
if (Test-Path $cerPath) {
    $cerObj = [System.Security.Cryptography.X509Certificates.X509Certificate2]::new($cerPath)
    $signer = Get-ChildItem Cert:\CurrentUser\My | Where-Object Thumbprint -eq $cerObj.Thumbprint
}
if ($signer) {
    # no single RFC 3161 server is reachable from everywhere: digicert answers 0x80072f76 on some networks, so try a
    # short list in turn and keep the first that validates
    $stamps = @('http://timestamp.sectigo.com', 'http://timestamp.digicert.com', 'http://rfc3161timestamp.globalsign.com/advanced')
    $sign = {
        param($f)
        foreach ($stamp in $stamps) {
            $r = Set-AuthenticodeSignature -FilePath $f -Certificate $signer -HashAlgorithm SHA256 -TimestampServer $stamp
            if ($r.Status -eq 'Valid') { return }
        }
        throw "signing failed for $f : $($r.StatusMessage)"
    }
    Get-ChildItem "$root\payload" -Filter *.exe -File | ForEach-Object { & $sign $_.FullName }
    # see build-plugins.ps1: cargo's warnings arrive on stderr, which Windows PowerShell 5.1 turns into errors that stop
    # the script under $ErrorActionPreference = 'Stop'; the exit code decides instead
    $eap = $ErrorActionPreference
    $ErrorActionPreference = 'Continue'
    cargo build --release -p plugin-launcher 2>&1 | Out-String | Write-Host
    $code = $LASTEXITCODE
    $ErrorActionPreference = $eap
    if ($code) { throw 'launcher rebuild after signing failed' }
    & $sign "$root\target\release\plugin-launcher.exe"
    Copy-Item $cerPath "$root\target\release\RustShell-selfsigned.cer" -Force
    Write-Host 'release: plugins and RustShell.exe signed with the self-signed certificate'
} elseif (Test-Path $cerPath) {
    Write-Host 'release: no private key for certs\RustShell-selfsigned.cer in this account - the release stays UNSIGNED'
}
$eap = $ErrorActionPreference
$ErrorActionPreference = 'Continue'
cargo build --release -p rustshell-sign 2>&1 | Out-String | Write-Host
$code = $LASTEXITCODE
$ErrorActionPreference = $eap
if ($code) { throw 'rustshell-sign build failed' }
# signed before anything is pushed or tagged: a missing key must not leave a half-made release
$dir = Join-Path $env:TEMP "rustshell-release-$Version"
if (Test-Path $dir) { Remove-Item $dir -Recurse -Force }
New-Item -ItemType Directory $dir | Out-Null
$exe = Join-Path $dir 'RustShell.exe'
Copy-Item "$root\target\release\plugin-launcher.exe" $exe -Force
# Apache-2.0 section 4(a): a copy of the licence goes with every distribution, not just in the repository
foreach ($doc in 'LICENSE-MIT', 'LICENSE-APACHE', 'NOTICE.md') { Copy-Item "$root\$doc" (Join-Path $dir $doc) -Force }
$sha = { param($p) (Get-FileHash $p -Algorithm SHA256).Hash.ToLower() }
# manifest names are the payload.txt names; the asset gets dots for spaces (GitHub would rename it that way anyway)
$lines = @('rustshell-manifest 1', "version $Version", "$(& $sha $exe) RustShell.exe")
# the updater wants RustShell.exe alone (the plugins ride inside it); the zip is for people who want the parts
$manifest = Join-Path $dir 'manifest.txt'
[IO.File]::WriteAllText($manifest, ($lines -join "`n") + "`n", (New-Object Text.UTF8Encoding $false))
& "$root\target\release\rustshell-sign.exe" sign $manifest (Join-Path $dir 'manifest.sig')
if ($LASTEXITCODE) { throw 'signing failed: is the key in %USERPROFILE%\.rustshell\update-signing.key?' }
# the unpacked build: the same exe, the payload it would otherwise unpack itself (a copy with a payload\ folder next to
# it uses that one instead of the embedded blocks), the licence files and the docs
$dist = Join-Path $dir 'RustShell'
New-Item -ItemType Directory $dist | Out-Null
Copy-Item "$root\target\release\plugin-launcher.exe" (Join-Path $dist 'RustShell.exe') -Force
Copy-Item "$root\payload" (Join-Path $dist 'payload') -Recurse -Force
foreach ($doc in 'LICENSE-MIT', 'LICENSE-APACHE', 'NOTICE.md', 'README.md', 'README.zh.md', 'CHANGES.md') { Copy-Item "$root\$doc" $dist -Force }
# when the build was signed with the local self-signed key, ship its public half next to the exe: without it the
# signature reads "unknown publisher" everywhere, with it (imported to Trusted Root + Trusted Publisher) it names us
$cer = "$root\target\release\RustShell-selfsigned.cer"
if (Test-Path $cer) {
    Copy-Item $cer (Join-Path $dist 'RustShell-selfsigned.cer') -Force
    Copy-Item $cer (Join-Path $dir 'RustShell-selfsigned.cer') -Force
}
$zip = Join-Path $dir "RustShell-$Version-win64.zip"
Compress-Archive -Path "$dist\*" -DestinationPath $zip -CompressionLevel Optimal -Force
# the desk's own pictures ride along as release assets: screenshots\ in the repository is the only place they are kept,
# and a release that shows what changed reads better than one that only describes it
$shots = Join-Path $root 'screenshots'
if (Test-Path $shots) {
    $tagged = Get-ChildItem $shots -Filter '*.png' -File | Where-Object { $_.BaseName -like '????-??-??-*' }
    foreach ($s in $tagged) { Copy-Item $s.FullName (Join-Path $dir $s.Name) -Force }
}
$assets = @(Get-ChildItem $dir -File | ForEach-Object FullName)
& "$PSScriptRoot\publish.ps1" -Message "Release $Version"
git tag $Version
git push origin $Version
# the release is opened empty and every asset is uploaded on its own with retries: one dropped connection used to leave a
# draft with half the files and a "name already exists" error on the retry
$repo = 'lijinjie2022/rustshell'
if ($Notes) {
    # through a file: Windows PowerShell mangles double quotes inside a multi-line argument to a native exe
    $nf = Join-Path $env:TEMP "rustshell-notes-$Version.md"
    [IO.File]::WriteAllText($nf, $Notes, (New-Object Text.UTF8Encoding $false))
    gh release create $Version --repo $repo --title "RustShell $Version" --notes-file $nf --draft
    Remove-Item $nf
}
else { gh release create $Version --repo $repo --title "RustShell $Version" --generate-notes --draft }
if ($LASTEXITCODE) { throw "gh release create failed (the tag $Version is already pushed: rerun only this step)" }
foreach ($a in $assets) {
    for ($try = 1; $try -le 4; $try++) {
        gh release upload $Version $a --repo $repo --clobber
        if (-not $LASTEXITCODE) { break }
        if ($try -eq 4) { throw "gh release upload failed for $a (the draft $Version is online: upload it by hand, then gh release edit $Version --draft=false)" }
        Start-Sleep -Seconds 3
    }
}
gh release edit $Version --repo $repo --draft=false
if ($LASTEXITCODE) { throw "gh release edit failed: the draft $Version has its assets, publish it by hand" }

# The GitCode mirror gets the release and its assets, not just the tag: its repository mirror copies refs only, and a
# source that answers in mainland China is pointless if the version it reports is a release without files. GitHub is done
# at this point, so a mirror that does not answer is reported rather than turned into a failed release.
$eap = $ErrorActionPreference
$ErrorActionPreference = 'Continue'
try {
    & "$PSScriptRoot\sync-gitcode-release.ps1" -Version $Version -Dir $dir -Notes $Notes
    if ($LASTEXITCODE) { Write-Host 'release: GitCode mirror is NOT complete - rerun scripts\sync-gitcode-release.ps1 by hand' -ForegroundColor Yellow }
} catch {
    Write-Host "release: GitCode mirror failed - $($_.Exception.Message)" -ForegroundColor Yellow
}
$ErrorActionPreference = $eap
