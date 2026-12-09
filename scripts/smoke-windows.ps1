# Run only on an isolated Windows build/test machine.
$ErrorActionPreference = 'Stop'
Set-Location (Split-Path $PSScriptRoot -Parent)
$installer = Get-ChildItem 'src-tauri/target/release/bundle/nsis/*.exe' | Select-Object -First 1
if (-not $installer) { throw 'No installer was built.' }
$install = Join-Path $env:RUNNER_TEMP 'VoiceClip-Install-Smoke'
$result = Start-Process -FilePath $installer.FullName -ArgumentList @('/S', "/D=$install") -WindowStyle Hidden -Wait -PassThru
if ($result.ExitCode -ne 0) { throw "Installer failed with exit code $($result.ExitCode)." }
$exe = Join-Path $install 'voiceclip.exe'
if (-not (Test-Path -LiteralPath $exe)) { throw "Installed executable not found: $exe" }
$process = Start-Process -FilePath $exe -WindowStyle Hidden -PassThru
try {
    $data = Join-Path $env:LOCALAPPDATA 'com.voiceclip.desktop/models'
    $deadline = (Get-Date).AddSeconds(45)
    do {
        Start-Sleep -Seconds 1
        $process.Refresh()
        if ($process.HasExited) { throw "Installed app exited during startup: $($process.ExitCode)" }
        $ready = (Test-Path -LiteralPath (Join-Path $data 'en-fa.tzf')) -and (Test-Path -LiteralPath (Join-Path $data 'silero_vad.onnx'))
    } until ($ready -or (Get-Date) -ge $deadline)
    if (-not $ready) { throw 'Installed app did not unpack its bundled models.' }
    Start-Sleep -Seconds 3
    $process.Refresh()
    if ($process.HasExited) { throw 'Installed app exited after loading its bundled models.' }
    $asr = Get-Item -LiteralPath (Join-Path $data 'en-fa.tzf')
    $vad = Get-Item -LiteralPath (Join-Path $data 'silero_vad.onnx')
    if ($asr.Length -lt 1000000 -or $vad.Length -lt 100000) { throw 'Installed model files are incomplete.' }
    $report = "Silent installer: passed`nInstalled application startup: passed`nBundled models unpacked: $($asr.Length) / $($vad.Length) bytes`nMicrophone, target-app Paste, and clean-machine disconnected-network acceptance still require interactive Windows testing."
    $report | Set-Content 'src-tauri/target/release/bundle/nsis/SMOKE_TEST.txt'
    Write-Host $report
} finally {
    $process.Refresh()
    if (-not $process.HasExited) { Stop-Process -Id $process.Id }
}
