$ErrorActionPreference = 'Stop'
Set-Location $PSScriptRoot
$proxyConfig = Get-ItemProperty 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Internet Settings'
if (-not $proxyConfig.ProxyEnable -or -not $proxyConfig.ProxyServer) {
    throw 'Connect your VPN and enable its System Proxy option, then retry.'
}
$proxy = [string]$proxyConfig.ProxyServer
if ($proxy.Contains('=')) {
    $parts = @{}
    foreach ($part in $proxy.Split(';')) {
        $pair = $part.Split('=',2)
        if ($pair.Length -eq 2) { $parts[$pair[0]] = $pair[1] }
    }
    if ($parts['https']) { $proxy = $parts['https'] }
    elseif ($parts['http']) { $proxy = $parts['http'] }
    else { throw 'No HTTP/HTTPS proxy found in Windows settings.' }
}
if ($proxy -notmatch '^https?://') { $proxy = 'http://' + $proxy }
$env:HTTPS_PROXY = $proxy
$env:HTTP_PROXY = $proxy
$tools = Join-Path (Split-Path $PSScriptRoot -Parent) 'work\dev-tools'
$env:CARGO_HOME = Join-Path $tools 'cargo'
$env:RUSTUP_HOME = Join-Path $tools 'rustup'
$env:RUSTUP_DIST_SERVER = 'https://static.rust-lang.org'
$env:RUSTUP_UPDATE_ROOT = 'https://static.rust-lang.org/rustup'
$rustup = Join-Path $env:CARGO_HOME 'bin\rustup.exe'
if (-not (Test-Path $rustup)) { throw 'Workspace rustup.exe missing.' }
Write-Host 'Downloading official Rust using the Windows system proxy...'
& $rustup toolchain install stable --profile minimal --no-self-update
if ($LASTEXITCODE -ne 0) { throw 'Download failed. Copy the last error message.' }
& $rustup default stable
if ($LASTEXITCODE -ne 0) { throw 'Could not set the default toolchain.' }
foreach ($tool in @('cargo','rustc','rustdoc')) {
    Copy-Item $rustup (Join-Path $env:CARGO_HOME "bin\$tool.exe") -Force
}
Write-Host 'Rust ready. Run Start-Development.cmd.'
