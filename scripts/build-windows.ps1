$ErrorActionPreference = 'Stop'
Set-Location (Split-Path $PSScriptRoot -Parent)
foreach ($tool in @('node', 'npm', 'cargo', 'rustc', 'python', 'cmake')) {
    if (-not (Get-Command $tool -ErrorAction SilentlyContinue)) {
        throw "Missing prerequisite: $tool. See README.md."
    }
}
python scripts/prepare_models.py --check
if ($LASTEXITCODE -ne 0) { throw 'Bundled model verification failed. Run python scripts/prepare_models.py on a connected build computer.' }
npm ci
if ($LASTEXITCODE -ne 0) { throw 'npm ci failed.' }
npm run build
if ($LASTEXITCODE -ne 0) { throw 'Frontend build failed.' }
cargo test --locked --manifest-path src-tauri/Cargo.toml
if ($LASTEXITCODE -ne 0) { throw 'Rust tests failed.' }
npm run tauri -- build --bundles nsis
if ($LASTEXITCODE -ne 0) { throw 'Windows packaging failed.' }
Get-ChildItem -LiteralPath 'src-tauri/target/release/bundle/nsis' -Filter '*.exe' | Select-Object Name, Length, FullName
