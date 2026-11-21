param(
    [string[]]$Targets = @('x86_64-pc-windows-msvc')
)

$ErrorActionPreference = 'Stop'

# Cross-compile gate for core-sdk on Windows host / Windows CI runner (coding-standards.md §8.2).
# Default runs the Windows host target; pass -Targets with all 5 triples when cross-toolchains are installed.

$RootDir = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
Push-Location $RootDir
try {
    foreach ($target in $Targets) {
        Write-Host "==> [5-OS Gate] Checking core-sdk for target: $target"
        cargo check -p core-sdk --target $target
        if ($LASTEXITCODE -ne 0) {
            exit $LASTEXITCODE
        }
    }
    Write-Host "Cross-compile check PASSED for targets: $($Targets -join ', ')" -ForegroundColor Green
} finally {
    Pop-Location
}
