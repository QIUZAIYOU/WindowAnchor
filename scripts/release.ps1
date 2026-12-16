[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)][ValidatePattern("^\d+\.\d+\.\d+$")][string]$Version,
    [switch]$BuildOnly
)

$ErrorActionPreference = "Stop"
$Root = Split-Path -Parent $PSScriptRoot
$Repo = "QIUZAIYOU/WindowAnchor"
Set-Location -LiteralPath $Root

# Version must be bumped in both Rust manifests, Tauri configs and lockfiles before tagging.
$manifest = Get-Content -LiteralPath "src-tauri/Cargo.toml" -Raw
$manifestVersion = [regex]::Match($manifest, '(?ms)^\[package\]\s*\r?\n.*?^version\s*=\s*"([^"]+)"').Groups[1].Value
$tauriVersion = (Get-Content -LiteralPath "src-tauri/tauri.conf.json" -Raw | ConvertFrom-Json).version
$lock = Get-Content -LiteralPath "src-tauri/Cargo.lock" -Raw
$lockVersion = [regex]::Match($lock, '(?ms)\[\[package\]\]\r?\nname = "window_anchor"\r?\nversion = "([^"]+)"').Groups[1].Value
if (@($manifestVersion, $tauriVersion, $lockVersion) | Where-Object { $_ -ne $Version }) { throw "Version mismatch: want $Version; Cargo.toml=$manifestVersion tauri.conf.json=$tauriVersion Cargo.lock=$lockVersion" }
$setupManifest = Get-Content -LiteralPath "installer-ui/Cargo.toml" -Raw
$setupManifestVersion = [regex]::Match($setupManifest, '(?ms)^\[package\]\s*\r?\n.*?^version\s*=\s*"([^"]+)"').Groups[1].Value
$setupTauriVersion = (Get-Content -LiteralPath "installer-ui/tauri.conf.json" -Raw | ConvertFrom-Json).version
$setupLock = Get-Content -LiteralPath "installer-ui/Cargo.lock" -Raw
$setupLockVersion = [regex]::Match($setupLock, '(?ms)\[\[package\]\]\r?\nname = "window_anchor_setup"\r?\nversion = "([^"]+)"').Groups[1].Value
if (@($setupManifestVersion, $setupTauriVersion, $setupLockVersion) | Where-Object { $_ -ne $Version }) { throw "Setup version mismatch: want $Version; Cargo.toml=$setupManifestVersion tauri.conf.json=$setupTauriVersion Cargo.lock=$setupLockVersion" }
Write-Host "Version $Version matches the app and setup manifests, Tauri configs and lockfiles."

$notesPath = Join-Path $Root "docs/releases/v$Version.md"
if (-not (Test-Path -LiteralPath $notesPath -PathType Leaf)) { throw "Write release notes first: $notesPath" }
# The updater dialog renders notes as plain text, so remove Markdown heading and list markers.
$plainLines = [System.Collections.Generic.List[string]]::new()
foreach ($noteLine in ((Get-Content -LiteralPath $notesPath -Raw).Trim() -split '\r?\n')) {
    $cleanLine = $noteLine
    if ($cleanLine -match '^#{1,6}\s+') { $cleanLine = $cleanLine -replace '^#{1,6}\s+', '' }
    elseif ($cleanLine -match '^-\s+') { $cleanLine = [string][char]0x2022 + ' ' + ($cleanLine -replace '^-\s+', '') }
    $cleanLine = $cleanLine -replace '\*\*([^*]+)\*\*', '$1'
    $plainLines.Add($cleanLine)
}
$notes = $plainLines -join "`n"
if (-not $notes.Trim()) { throw 'Release notes are empty.' }

& node --check ui/app.js
if ($LASTEXITCODE -ne 0) { throw "Frontend syntax check failed." }
& node --check installer-ui/ui/app.js
if ($LASTEXITCODE -ne 0) { throw "Setup frontend syntax check failed." }
& node --test tests/geometry.test.mjs scripts/tests/preview-geometry.test.mjs
if ($LASTEXITCODE -ne 0) { throw "Preview geometry tests failed." }
& cargo test --manifest-path src-tauri/Cargo.toml --lib -- --test-threads=1
if ($LASTEXITCODE -ne 0) { throw "Rust tests failed." }

$keyDir = Join-Path $env:USERPROFILE ".config\window-anchor"
$keyPath = Join-Path $keyDir "updater.key"
$passwordPath = Join-Path $keyDir "updater.password"
if (-not (Test-Path -LiteralPath $keyPath) -or -not (Test-Path -LiteralPath $passwordPath)) { throw "Local updater signing key is missing from $keyDir. It must never be copied into the repository." }
$env:TAURI_SIGNING_PRIVATE_KEY = $keyPath
$env:TAURI_SIGNING_PRIVATE_KEY_PASSWORD = (Get-Content -LiteralPath $passwordPath -Raw).Trim()
& cargo tauri build
if ($LASTEXITCODE -ne 0) { throw "Tauri release build failed." }

$bundleDir = Join-Path $Root "src-tauri/target/release/bundle/nsis"
$fileName = "WindowAnchor_${Version}_x64-setup.exe"
$engine = Join-Path $bundleDir $fileName
if (-not (Test-Path -LiteralPath $engine -PathType Leaf)) { throw "Missing silent install engine: $engine" }

# The signed Tauri bundle above is only the hidden install engine. Embed it in the
# self-drawn setup host so the public installer opens the designed HTML interface.
$payload = Join-Path $Root "installer-ui/assets/payload.exe"
Copy-Item -LiteralPath $engine -Destination $payload -Force
if ((Get-FileHash -Algorithm SHA256 -LiteralPath $engine).Hash -ne (Get-FileHash -Algorithm SHA256 -LiteralPath $payload).Hash) { throw "Embedded engine copy does not match the build output." }
& cargo build --release --manifest-path installer-ui/Cargo.toml
if ($LASTEXITCODE -ne 0) { throw "Visual setup host build failed." }
$setupBuilt = Join-Path $Root "installer-ui/target/release/window-anchor-setup.exe"
if (-not (Test-Path -LiteralPath $setupBuilt -PathType Leaf)) { throw "Missing visual setup host: $setupBuilt" }

$dist = Join-Path $Root "dist"
New-Item -ItemType Directory -Force -Path $dist | Out-Null
$installer = Join-Path $dist $fileName
Copy-Item -LiteralPath $setupBuilt -Destination $installer -Force
$signatureFile = "$installer.sig"
if (Test-Path -LiteralPath $signatureFile) { Remove-Item -LiteralPath $signatureFile -Force }
# cargo-tauri's build command accepts a key path in TAURI_SIGNING_PRIVATE_KEY; the standalone signer reads that variable as key material, so clear it before using --private-key-path.
Remove-Item Env:TAURI_SIGNING_PRIVATE_KEY -ErrorAction SilentlyContinue
& cargo tauri signer sign --private-key-path $keyPath --password $env:TAURI_SIGNING_PRIVATE_KEY_PASSWORD --app-version $Version $installer
if ($LASTEXITCODE -ne 0) { throw "Updater signing of the visual installer failed." }
Remove-Item Env:TAURI_SIGNING_PRIVATE_KEY_PASSWORD -ErrorAction SilentlyContinue
Remove-Item Env:TAURI_SIGNING_PRIVATE_KEY -ErrorAction SilentlyContinue
if (-not (Test-Path -LiteralPath $signatureFile -PathType Leaf)) { throw "Missing updater signature: $signatureFile" }
$signature = (Get-Content -LiteralPath $signatureFile -Raw).Trim()
if (-not $signature) { throw "Updater signature is empty." }

$downloadUrl = "https://github.com/$Repo/releases/download/v$Version/$fileName"
$manifestObj = [ordered]@{
    version = $Version
    notes = $notes
    pub_date = [DateTime]::UtcNow.ToString("yyyy-MM-ddTHH:mm:ssZ")
    platforms = [ordered]@{ "windows-x86_64" = [ordered]@{ signature = $signature; url = $downloadUrl } }
}
$latestPath = Join-Path $dist "latest.json"
$manifestObj | ConvertTo-Json -Depth 6 | Set-Content -LiteralPath $latestPath -Encoding utf8NoBOM
$check = Get-Content -LiteralPath $latestPath -Raw | ConvertFrom-Json
if ($check.version -ne $Version -or $check.platforms.'windows-x86_64'.url -ne $downloadUrl -or -not $check.platforms.'windows-x86_64'.signature) { throw "latest.json failed validation." }
$hash = (Get-FileHash -LiteralPath $installer -Algorithm SHA256).Hash.ToLowerInvariant()
$length = (Get-Item -LiteralPath $installer).Length
Write-Host "Installer: $fileName ($length bytes)"
Write-Host "SHA-256: $hash"
Write-Host "Update endpoint: $downloadUrl"

if ($BuildOnly) { Write-Host "Build only; nothing was tagged or uploaded."; exit 0 }

$dirty = & git status --porcelain
if ($LASTEXITCODE -ne 0 -or $dirty) { throw "Commit version, notes and source changes before publishing. The working tree must be clean (ignored build outputs do not count)." }
& git fetch origin main
if ($LASTEXITCODE -ne 0) { throw "git fetch failed." }
if ((& git rev-parse HEAD) -ne (& git rev-parse origin/main)) { throw "HEAD must match origin/main before tagging a release." }
$tag = "v$Version"
$tagCommit = & git rev-list -n 1 $tag 2>$null
if ($LASTEXITCODE -eq 0) { if ($tagCommit -ne (& git rev-parse HEAD)) { throw "Tag $tag already points to another commit." } }
else { & git tag -a $tag -m "WindowAnchor $tag"; if ($LASTEXITCODE -ne 0) { throw "Could not create git tag." } }
& git push origin $tag
if ($LASTEXITCODE -ne 0) { throw "Could not push tag $tag." }

& gh release view $tag --repo $Repo *> $null
$releaseExists = $LASTEXITCODE -eq 0
if ($releaseExists) {
    & gh release upload $tag (Join-Path $dist $fileName) $latestPath --repo $Repo --clobber
    if ($LASTEXITCODE -ne 0) { throw "Release asset upload failed." }
    & gh release edit $tag --repo $Repo --title "WindowAnchor v$Version" --notes-file $notesPath --latest
} else {
    & gh release create $tag (Join-Path $dist $fileName) $latestPath --repo $Repo --title "WindowAnchor v$Version" --notes-file $notesPath --latest
}
if ($LASTEXITCODE -ne 0) { throw "GitHub release publish failed." }
Write-Host "Published https://github.com/$Repo/releases/tag/$tag (visibility left unchanged)."
