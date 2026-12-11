param(
    [Parameter(Mandatory)][string]$Destination,
    [Parameter(Mandatory)][string]$ShenavaModel,
    [string]$PreviousTag,
    [Parameter(Mandatory)][string]$Notes
)

$ErrorActionPreference = 'Stop'
$Destination = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Destination)
$ShenavaModel = (Resolve-Path -LiteralPath $ShenavaModel).Path
if (-not $env:TAURI_SIGNING_PRIVATE_KEY) { throw 'Set the Tauri signing key for this build.' }
if ((Get-FileHash -LiteralPath $ShenavaModel).Hash -ne 'DF181FD7664592C013D0B8346F41331BE16C50DDC7DDEA8C38BBC3ABE9965FC1') {
    throw 'Shenava Rizeh 1.6 does not match the verified release model.'
}
if (Test-Path -LiteralPath $Destination) { throw 'Choose a new release output directory.' }

Push-Location (Split-Path $PSScriptRoot -Parent)
try {
    $version = (Get-Content -Raw src-tauri/tauri.conf.json | ConvertFrom-Json).version
    $package = Get-Content -Raw package.json | ConvertFrom-Json
    if ($version -notmatch '^\d+\.\d+\.\d+$' -or $package.version -ne $version) { throw 'Version files must agree on a stable version.' }
    if ((Get-Content -Raw src-tauri/Cargo.toml) -notmatch "(?m)^version = `"$([regex]::Escape($version))`"\s*$") {
        throw 'Cargo package version differs from the release version.'
    }

    $config = @{
        bundle = @{
            createUpdaterArtifacts = $true
            resources = @{
                $ShenavaModel = 'models/shenava-rizeh-v1.6.tzf'
            }
        }
    } | ConvertTo-Json -Depth 6 -Compress
    $configFile = Join-Path ([IO.Path]::GetTempPath()) "voiceclip-stable-$([guid]::NewGuid()).json"
    try {
        Set-Content -LiteralPath $configFile -Value $config -Encoding utf8
        & npm.cmd run tauri -- build --bundles nsis --config $configFile
        if ($LASTEXITCODE -ne 0) { throw 'Tauri build failed.' }
    } finally {
        if (Test-Path -LiteralPath $configFile) { Remove-Item -LiteralPath $configFile }
    }

    $installer = Get-ChildItem 'src-tauri/target/release/bundle/nsis/*.exe' |
        Where-Object Name -Like "*_${version}_x64-setup.exe" | Select-Object -First 1
    if (-not $installer) { throw 'Expected x64 installer was not generated.' }
    $signature = (Get-Content -LiteralPath ($installer.FullName + '.sig') -Raw).Trim()
    if (-not $signature) { throw 'The updater signature is empty.' }

    New-Item -ItemType Directory -Path $Destination | Out-Null
    Copy-Item -LiteralPath $installer.FullName, ($installer.FullName + '.sig') -Destination $Destination
    @{
        version = $version
        notes = $Notes
        platforms = @{
            'windows-x86_64' = @{
                url = "https://github.com/bashir-84/Voice/releases/download/v$version/$($installer.Name)"
                signature = $signature
            }
        }
    } | ConvertTo-Json -Depth 6 | Set-Content -LiteralPath (Join-Path $Destination 'latest.json') -Encoding utf8NoBOM
    $changes = if ($PreviousTag) {
        git diff --name-status $PreviousTag --
        if ($LASTEXITCODE -ne 0) { throw 'Could not compare with the previous release tag.' }
    } else {
        'Initial release baseline'
        git ls-files
    }
    @($changes; git ls-files --others --exclude-standard | ForEach-Object { "A`t$_" }) |
        Set-Content -LiteralPath (Join-Path $Destination 'SOURCE-CHANGES.txt') -Encoding utf8NoBOM
    Get-ChildItem -LiteralPath $Destination -File | Sort-Object Name | ForEach-Object {
        "$((Get-FileHash -LiteralPath $_.FullName).Hash)  $($_.Name)"
    } | Set-Content -LiteralPath (Join-Path $Destination 'SHA256SUMS.txt') -Encoding utf8NoBOM
} finally {
    Pop-Location
}
