# Packages Windows desktop installer (.exe / .msi <= 45 MB) with stripped symbols,
# Windows Firewall rules, clean uninstall, and user SQLite DB preservation (US-030).
param(
    [string]$Version = '0.4.0',
    [string]$OutputDir = 'dist/packages/windows',
    [ValidateSet('inno', 'wix', 'both')]
    [string]$Format = 'both',
    [switch]$SkipBuild
)

$ErrorActionPreference = 'Stop'

$RootDir = (Resolve-Path (Join-Path $PSScriptRoot '..\..')).Path
$ClientDir = Join-Path $RootDir 'client'
$CandidateReleaseDirs = @(
    (Join-Path $ClientDir 'build\windows\x64\runner\Release'),
    (Join-Path $ClientDir 'build\windows\x64\Release')
)
$SymbolsDir = Join-Path $RootDir 'dist\symbols\windows'
$StageDir = Join-Path $RootDir 'dist\stage\windows'
$OutPath = Join-Path $RootDir $OutputDir
$VerifyScript = Join-Path $PSScriptRoot 'verify-package-budgets.ps1'

New-Item -ItemType Directory -Force -Path $OutPath, $SymbolsDir, $StageDir | Out-Null

if (-not $SkipBuild) {
    Write-Host '==> [Windows] Building core-sdk (x86_64-pc-windows-msvc --release)...'
    Push-Location $RootDir
    try {
        cargo build -p core-sdk --release --target x86_64-pc-windows-msvc
    } finally {
        Pop-Location
    }

    Write-Host '==> [Windows] Building Flutter Windows release (obfuscated + split debug info)...'
    $ServerUrl = if ($env:CHAT_SERVER_URL) { $env:CHAT_SERVER_URL.TrimEnd('/') } else { 'https://127.0.0.1:8443' }
    if ($env:CHAT_WS_URL) {
        $WsUrl = $env:CHAT_WS_URL
    } elseif ($ServerUrl -match '^https://') {
        $WsUrl = ($ServerUrl -replace '^https://', 'wss://') + '/v1/ws'
    } elseif ($ServerUrl -match '^http://') {
        $WsUrl = ($ServerUrl -replace '^http://', 'ws://') + '/v1/ws'
    } else {
        $WsUrl = 'wss://127.0.0.1:8443/v1/ws'
    }
    Push-Location $ClientDir
    try {
        flutter pub get
        flutter build windows --release --obfuscate --split-debug-info="$SymbolsDir\dart" `
            "--dart-define=CHAT_SERVER_URL=$ServerUrl" `
            "--dart-define=CHAT_WS_URL=$WsUrl" `
            "--dart-define=CHAT_APP_VERSION=$Version"
    } finally {
        Pop-Location
    }
}

$ReleaseDir = $CandidateReleaseDirs | Where-Object {
    Test-Path -LiteralPath (Join-Path $_ 'chat_client.exe') -PathType Leaf
} | Select-Object -First 1

if (-not $ReleaseDir) {
    throw "Windows Release output directory with chat_client.exe not found in candidates: $($CandidateReleaseDirs -join ', ')"
}
Write-Host "==> [Windows] Using Release output directory: $ReleaseDir"

Write-Host '==> [Windows] Staging payload & separating PDB symbols from installer payload...'
Remove-Item -Path (Join-Path $StageDir '*') -Recurse -Force -ErrorAction SilentlyContinue
Copy-Item -Path (Join-Path $ReleaseDir '*') -Destination $StageDir -Recurse -Force

$CoreSdkDll = Join-Path $RootDir 'target\x86_64-pc-windows-msvc\release\core_sdk.dll'
if (Test-Path -LiteralPath $CoreSdkDll) {
    Copy-Item -LiteralPath $CoreSdkDll -Destination (Join-Path $StageDir 'core_sdk.dll') -Force
}

# Move PDB debug files out of installer payload so package stays <= 45 MB
Get-ChildItem -Path $StageDir -Recurse -Filter '*.pdb' | ForEach-Object {
    Move-Item -LiteralPath $_.FullName -Destination (Join-Path $SymbolsDir $_.Name) -Force
}

# Remove auxiliary MSVC linker files from installer payload
Get-ChildItem -Path $StageDir -Recurse -Include '*.exp', '*.lib', '*.ilk' | Remove-Item -Force -ErrorAction SilentlyContinue

# Optional Authenticode signing of app binaries when SIGNING_PFX_PATH is set
if ($env:SIGNING_PFX_PATH -and (Test-Path -LiteralPath $env:SIGNING_PFX_PATH)) {
    $SignTool = Get-Command signtool.exe -ErrorAction SilentlyContinue
    if (-not $SignTool) {
        throw 'SIGNING_PFX_PATH is set but signtool.exe was not found in PATH.'
    }
    $TimestampUrl = if ($env:SIGNING_TIMESTAMP_URL) { $env:SIGNING_TIMESTAMP_URL } else { 'http://timestamp.digicert.com' }
    Get-ChildItem -Path $StageDir -Filter '*.exe' | ForEach-Object {
        & $SignTool.Source sign /fd SHA256 /f $env:SIGNING_PFX_PATH /p $env:SIGNING_PFX_PASSWORD /tr $TimestampUrl /td SHA256 $_.FullName
    }
    Get-ChildItem -Path $StageDir -Filter 'core_sdk.dll' | ForEach-Object {
        & $SignTool.Source sign /fd SHA256 /f $env:SIGNING_PFX_PATH /p $env:SIGNING_PFX_PASSWORD /tr $TimestampUrl /td SHA256 $_.FullName
    }
}

$Produced = [System.Collections.Generic.List[string]]::new()

if ($Format -in @('inno', 'both')) {
    $Iscc = Get-Command iscc.exe -ErrorAction SilentlyContinue
    if ($Iscc) {
        $IssPath = Join-Path $ClientDir 'windows\installer\chat-client.iss'
        $ExeOut = Join-Path $OutPath "ChatVideoCall-$Version-win64-setup.exe"
        & $Iscc.Source "/DAppVersion=$Version" "/DStageDir=$StageDir" "/DOutputDir=$OutPath" "/DOutputBase=ChatVideoCall-$Version-win64-setup" $IssPath
        $Produced.Add($ExeOut)
    } elseif ($Format -eq 'inno') {
        throw 'iscc.exe (Inno Setup) not found in PATH.'
    } else {
        Write-Warning 'iscc.exe not found; skipping .exe Inno installer.'
    }
}

if ($Format -in @('wix', 'both')) {
    $Wix = Get-Command wix.exe -ErrorAction SilentlyContinue
    if ($Wix) {
        $WxsPath = Join-Path $ClientDir 'windows\installer\chat-client.wxs'
        $MsiOut = Join-Path $OutPath "ChatVideoCall-$Version-win64.msi"
        & $Wix.Source build $WxsPath -arch x64 -d "AppVersion=$Version" -d "StageDir=$StageDir" -o $MsiOut
        $Produced.Add($MsiOut)
    } elseif ($Format -eq 'wix') {
        throw 'wix.exe (WiX Toolset v4) not found in PATH.'
    } else {
        Write-Warning 'wix.exe not found; skipping .msi WiX installer.'
    }
}

if ($Produced.Count -eq 0) {
    throw 'Neither iscc.exe nor wix.exe produced a Windows installer.'
}

if ($env:SIGNING_PFX_PATH -and (Test-Path -LiteralPath $env:SIGNING_PFX_PATH)) {
    $SignTool = (Get-Command signtool.exe).Source
    $TimestampUrl = if ($env:SIGNING_TIMESTAMP_URL) { $env:SIGNING_TIMESTAMP_URL } else { 'http://timestamp.digicert.com' }
    foreach ($pkg in $Produced) {
        & $SignTool sign /fd SHA256 /f $env:SIGNING_PFX_PATH /p $env:SIGNING_PFX_PASSWORD /tr $TimestampUrl /td SHA256 $pkg
    }
}

foreach ($pkg in $Produced) {
    & $VerifyScript -Platform windows -Artifact $pkg
    $hash = (Get-FileHash -LiteralPath $pkg -Algorithm SHA256).Hash.ToLowerInvariant()
    "$hash  $(Split-Path -Leaf $pkg)" | Set-Content -LiteralPath "$pkg.sha256" -Encoding ascii
}

Write-Host "[PASS] Windows packaging complete ($($Produced.Count) artifact(s))." -ForegroundColor Green
