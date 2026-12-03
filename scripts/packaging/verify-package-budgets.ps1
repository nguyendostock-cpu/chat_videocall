# Enforces Phase 4 5-OS package size budgets (US-030, US-031, ADR-010).
param(
    [ValidateSet('windows', 'macos', 'linux-deb', 'linux-appimage', 'android', 'android-aab', 'ios', 'all')]
    [string]$Platform = 'all',
    [string]$Artifact = '',
    [string]$DistDir = 'dist/packages'
)

$ErrorActionPreference = 'Stop'

$BudgetDesktopBytes    = [long]47185920  # 45 MiB
$BudgetAppImageBytes   = [long]78643200  # 75 MiB
$BudgetMobileBytes     = [long]36700160  # 35 MiB
$BudgetAndroidAabBytes = [long]68157440  # 65 MiB (multi-ABI Android App Bundle)

function Test-PackageBudget {
    param(
        [string]$Label,
        [string]$Path,
        [long]$LimitBytes,
        [int]$LimitMiB
    )
    if (-not (Test-Path -LiteralPath $Path -PathType Leaf)) {
        throw "[FAIL] Missing package artifact for ${Label}: ${Path}"
    }
    $item = Get-Item -LiteralPath $Path
    $sizeBytes = [long]$item.Length
    $sizeMiB = [Math]::Round($sizeBytes / 1048576.0, 2)
    if ($sizeBytes -gt $LimitBytes) {
        throw "[FAIL] ${Label}: ${Path} is ${sizeMiB} MiB (${sizeBytes} B) > ${LimitMiB} MiB (${LimitBytes} B)"
    }
    Write-Host "[PASS] ${Label}: ${Path} = ${sizeMiB} MiB (${sizeBytes} B) <= ${LimitMiB} MiB" -ForegroundColor Green
}

if ($Artifact -ne '') {
    switch ($Platform) {
        'windows'        { Test-PackageBudget -Label 'Windows' -Path $Artifact -LimitBytes $BudgetDesktopBytes -LimitMiB 45 }
        'macos'          { Test-PackageBudget -Label 'macOS' -Path $Artifact -LimitBytes $BudgetDesktopBytes -LimitMiB 45 }
        'linux-deb'      { Test-PackageBudget -Label 'Linux .deb' -Path $Artifact -LimitBytes $BudgetDesktopBytes -LimitMiB 45 }
        'linux-appimage' { Test-PackageBudget -Label 'Linux AppImage' -Path $Artifact -LimitBytes $BudgetAppImageBytes -LimitMiB 75 }
        'android'        {
            if ($Artifact -match 'universal.*\.apk$') {
                throw "[FAIL] Universal APK forbidden (must use --split-per-abi): $Artifact"
            } elseif ($Artifact -match '\.aab$') {
                Test-PackageBudget -Label 'Android multi-ABI AAB' -Path $Artifact -LimitBytes $BudgetAndroidAabBytes -LimitMiB 65
            } else {
                Test-PackageBudget -Label 'Android per-ABI' -Path $Artifact -LimitBytes $BudgetMobileBytes -LimitMiB 35
            }
        }
        'android-aab'    { Test-PackageBudget -Label 'Android multi-ABI AAB' -Path $Artifact -LimitBytes $BudgetAndroidAabBytes -LimitMiB 65 }
        'ios'            { Test-PackageBudget -Label 'iOS .ipa' -Path $Artifact -LimitBytes $BudgetMobileBytes -LimitMiB 35 }
        default          { throw "Specify concrete -Platform when using -Artifact (got: $Platform)" }
    }
    exit 0
}

if (-not (Test-Path -LiteralPath $DistDir -PathType Container)) {
    throw "[FAIL] Dist directory does not exist: $DistDir"
}

$artifacts = Get-ChildItem -Path $DistDir -Recurse -File | Where-Object {
    $_.Extension -in @('.msi', '.exe', '.dmg', '.deb', '.AppImage', '.apk', '.aab', '.ipa')
}

if ($artifacts.Count -eq 0) {
    throw "[FAIL] No package artifacts found under $DistDir"
}

foreach ($f in $artifacts) {
    switch ($f.Extension.ToLowerInvariant()) {
        '.msi' { Test-PackageBudget -Label 'Windows' -Path $f.FullName -LimitBytes $BudgetDesktopBytes -LimitMiB 45 }
        '.exe' { Test-PackageBudget -Label 'Windows' -Path $f.FullName -LimitBytes $BudgetDesktopBytes -LimitMiB 45 }
        '.dmg' { Test-PackageBudget -Label 'macOS' -Path $f.FullName -LimitBytes $BudgetDesktopBytes -LimitMiB 45 }
        '.deb' { Test-PackageBudget -Label 'Linux .deb' -Path $f.FullName -LimitBytes $BudgetDesktopBytes -LimitMiB 45 }
        '.appimage' { Test-PackageBudget -Label 'Linux AppImage' -Path $f.FullName -LimitBytes $BudgetAppImageBytes -LimitMiB 75 }
        '.apk' {
            if ($f.Name -match 'universal') {
                throw "[FAIL] Universal APK forbidden (must use --split-per-abi): $($f.FullName)"
            }
            Test-PackageBudget -Label 'Android per-ABI' -Path $f.FullName -LimitBytes $BudgetMobileBytes -LimitMiB 35
        }
        '.aab' { Test-PackageBudget -Label 'Android multi-ABI AAB' -Path $f.FullName -LimitBytes $BudgetAndroidAabBytes -LimitMiB 65 }
        '.ipa' { Test-PackageBudget -Label 'iOS .ipa' -Path $f.FullName -LimitBytes $BudgetMobileBytes -LimitMiB 35 }
    }
}

Write-Host "[PASS] Verified $($artifacts.Count) package artifact(s) within 5-OS size budgets." -ForegroundColor Green
