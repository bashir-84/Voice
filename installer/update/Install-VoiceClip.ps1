param([string]$Target)

$ErrorActionPreference = 'Stop'
$productName = 'VoiceClip'
$exeName = 'voiceclip.exe'

function Find-ExistingInstall {
    $uninstallRoots = @(
        'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall',
        'HKLM:\Software\Microsoft\Windows\CurrentVersion\Uninstall',
        'HKLM:\Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall'
    )

    foreach ($root in $uninstallRoots) {
        foreach ($entry in Get-ChildItem -LiteralPath $root -ErrorAction SilentlyContinue) {
            $item = Get-ItemProperty -LiteralPath $entry.PSPath -ErrorAction SilentlyContinue
            if ($item.DisplayName -like 'VoiceClip*' -and $item.InstallLocation) {
                $candidate = Join-Path $item.InstallLocation $exeName
                if (Test-Path -LiteralPath $candidate -PathType Leaf) {
                    return $item.InstallLocation
                }
            }
        }
    }

    $candidates = @(
        (Join-Path ([Environment]::GetFolderPath('LocalApplicationData')) 'VoiceClip'),
        (Join-Path ([Environment]::GetFolderPath('LocalApplicationData')) 'Programs\VoiceClip')
    )
    foreach ($candidate in $candidates) {
        if (Test-Path -LiteralPath (Join-Path $candidate $exeName) -PathType Leaf) {
            return $candidate
        }
    }
    return $null
}

Add-Type -AssemblyName System.Windows.Forms

if (Get-Process -Name 'voiceclip' -ErrorAction SilentlyContinue) {
    [System.Windows.Forms.MessageBox]::Show(
        'VoiceClip is running. Exit it from the tray icon, then run this installer again.',
        'VoiceClip update',
        'OK',
        'Warning'
    ) | Out-Null
    exit 2
}

if ([string]::IsNullOrWhiteSpace($Target)) {
    $Target = Find-ExistingInstall
}

if ([string]::IsNullOrWhiteSpace($Target)) {
    $dialog = New-Object System.Windows.Forms.FolderBrowserDialog
    $dialog.Description = 'Select the folder containing the existing VoiceClip installation.'
    $dialog.ShowNewFolderButton = $false
    if ($dialog.ShowDialog() -ne [System.Windows.Forms.DialogResult]::OK) {
        exit 1
    }
    $Target = $dialog.SelectedPath
}

$Target = [IO.Path]::GetFullPath($Target)
$program = Join-Path $Target $exeName
if (!(Test-Path -LiteralPath $program -PathType Leaf)) {
    [System.Windows.Forms.MessageBox]::Show(
        "The selected folder does not contain $exeName.",
        'VoiceClip update',
        'OK',
        'Error'
    ) | Out-Null
    exit 3
}

$newProgram = Join-Path $PSScriptRoot $exeName
if (!(Test-Path -LiteralPath $newProgram -PathType Leaf)) {
    throw 'Installer payload is incomplete.'
}

$backup = Join-Path $Target ('voiceclip-backup-' + (Get-Date -Format 'yyyyMMdd-HHmmss') + '.exe')
Copy-Item -LiteralPath $program -Destination $backup -Force

$models = Join-Path $Target 'models'
New-Item -ItemType Directory -Path $models -Force | Out-Null
Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'en-fa.tzf.gz') -Destination (Join-Path $models 'en-fa.tzf.gz') -Force
Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'silero_vad.onnx.gz') -Destination (Join-Path $models 'silero_vad.onnx.gz') -Force
Copy-Item -LiteralPath $newProgram -Destination $program -Force

[System.Windows.Forms.MessageBox]::Show(
    "VoiceClip 0.2.1 was installed successfully.`n`nLocation: $Target`nA backup of the previous executable was kept.",
    'VoiceClip update complete',
    'OK',
    'Information'
) | Out-Null

Start-Process -FilePath $program -WorkingDirectory $Target

