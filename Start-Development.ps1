$ErrorActionPreference = 'Stop'
Set-Location $PSScriptRoot
$previewExe = Join-Path $PSScriptRoot 'src-tauri\target\debug\voiceclip.exe'
$preview = Get-Process -Name voiceclip -ErrorAction SilentlyContinue |
    Where-Object Path -EQ $previewExe | Select-Object -First 1
if ($preview) {
    $windows = New-Object -ComObject WScript.Shell
    if ($windows.AppActivate($preview.Id)) { exit 0 }
    throw 'VoiceClip Preview is running in the tray. Open it from the tray icon.'
}

$created = $false
$launchLock = [System.Threading.Mutex]::new($true, 'Local\VoiceClipDevelopmentLauncher', [ref]$created)
if (-not $created) {
    $launchLock.Dispose()
    # Another launcher is starting the preview. Wait for its window.
    for ($attempt = 0; $attempt -lt 120; $attempt++) {
        $preview = Get-Process -Name voiceclip -ErrorAction SilentlyContinue |
            Where-Object Path -EQ $previewExe | Select-Object -First 1
        if ($preview -and (New-Object -ComObject WScript.Shell).AppActivate($preview.Id)) { exit 0 }
        Start-Sleep -Seconds 1
    }
    throw 'VoiceClip Preview is still starting. Check the first launcher window for errors.'
}
try {
    $proxyConfig = Get-ItemProperty 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Internet Settings'
    if ($proxyConfig.ProxyEnable -and $proxyConfig.ProxyServer) {
        $proxy = [string]$proxyConfig.ProxyServer
        if ($proxy.Contains('=')) {
            $parts = @{}
            foreach ($part in $proxy.Split(';')) {
                $pair = $part.Split('=',2)
                if ($pair.Length -eq 2) { $parts[$pair[0]] = $pair[1] }
            }
            $proxy = if ($parts['https']) { $parts['https'] } else { $parts['http'] }
        }
        if ($proxy) {
            if ($proxy -notmatch '^https?://') { $proxy = 'http://' + $proxy }
            $env:HTTPS_PROXY = $proxy
            $env:HTTP_PROXY = $proxy
            $env:CARGO_HTTP_PROXY = $proxy
        }
    }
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
    # WebView storage is origin-scoped. Keep the preview queue and preferences
    # accessible across launches. Fail before loading an unrelated server.
    $previewPort = 25172
    $portProbe = [Net.Sockets.TcpListener]::new([Net.IPAddress]::Loopback, $previewPort)
    try { $portProbe.Start() }
    catch { throw "VoiceClip Preview port $previewPort is unavailable. Close the previous preview first." }
    finally { $portProbe.Stop() }
    $previewConfig = @{
        identifier = 'com.voiceclip.preview'
        productName = 'VoiceClip Preview'
        build = @{
            beforeDevCommand = "npm run dev -- --port $previewPort"
            devUrl = "http://localhost:$previewPort"
        }
        app = @{
            windows = (Get-Content -Raw src-tauri/tauri.conf.json | ConvertFrom-Json).app.windows
        }
    }
    foreach ($previewWindow in $previewConfig.app.windows) {
        $previewWindow.title = 'VoiceClip Preview'
        $previewUrl = if ($previewWindow.label -eq 'quick-dictation') {
            'index.html?window=quick-dictation&preview=1'
        } else { 'index.html?preview=1' }
        $previewWindow | Add-Member -NotePropertyName url -NotePropertyValue $previewUrl -Force
    }
    $previewPath = Join-Path ([IO.Path]::GetTempPath()) "voiceclip-preview-$PID.json"
    try {
        [IO.File]::WriteAllText($previewPath, ($previewConfig | ConvertTo-Json -Depth 20), [Text.UTF8Encoding]::new($false))
        & npm.cmd run tauri -- dev --config $previewPath
        exit $LASTEXITCODE
    } finally {
        Remove-Item -LiteralPath $previewPath -ErrorAction SilentlyContinue
    }
} finally {
    $launchLock.ReleaseMutex()
    $launchLock.Dispose()
}
