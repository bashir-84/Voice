$ErrorActionPreference = 'Stop'
Set-Location $PSScriptRoot
$created = $false
$launchLock = [System.Threading.Mutex]::new($true, 'Local\VoiceClipDevelopmentLauncher', [ref]$created)
if (-not $created) {
    $launchLock.Dispose()
    throw 'VoiceClip development is already starting or running.'
}
try {
    if (Get-Process -Name voiceclip -ErrorAction SilentlyContinue) {
        throw 'VoiceClip is already running. Quit it from the Windows tray after finishing any active recording.'
    }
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
    $env:CARGO_HTTP_PROXY = $proxy
    $env:CARGO_REGISTRIES_CRATES_IO_PROTOCOL = 'sparse'
    $tools = Join-Path (Split-Path $PSScriptRoot -Parent) 'work\dev-tools'
    $env:CARGO_HOME = Join-Path $tools 'cargo'
    $env:RUSTUP_HOME = Join-Path $tools 'rustup'
    $env:PATH = "$env:CARGO_HOME\bin;$env:PATH"
    if (-not (Test-Path "$env:CARGO_HOME\bin\cargo.exe")) {
        throw 'Rust is not ready. Run Setup-Rust.cmd first. See DEVELOPMENT.md.'
    }
    & cargo --version
    if ($LASTEXITCODE -ne 0) { throw 'Rust toolchain download must finish first. See DEVELOPMENT.md.' }
    if (-not (Test-Path node_modules)) {
        & npm.cmd ci
        if ($LASTEXITCODE -ne 0) { throw 'npm ci failed.' }
    }
    # Use the tested mirror for dependencies while preserving Cargo.lock checksums.
    & cargo fetch --locked --manifest-path src-tauri/Cargo.toml
    if ($LASTEXITCODE -ne 0) { throw 'Cargo dependency download failed.' }
    & npm.cmd run tauri -- dev
    exit $LASTEXITCODE
} finally {
    $launchLock.ReleaseMutex()
    $launchLock.Dispose()
}
