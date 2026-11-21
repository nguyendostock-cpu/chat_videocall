$ErrorActionPreference = 'Stop'

# CI Dependency & Architectural Boundary Policy Guard (Windows PowerShell)
# Enforces docs/03-system-design/tech-stack-decision.md §4.1 & coding-standards.md §3.

$RootDir = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
$Failed = $false

function Add-Violation {
    param([string]$Message)
    Write-Error -Message "[POLICY VIOLATION] $Message" -ErrorAction Continue
    $script:Failed = $true
}

Write-Host '==> Checking Rust Cargo.toml & Cargo.lock for forbidden crates...'
$ForbiddenRustCrates = @(
    'r2d2',
    'r2d2_sqlite',
    'aws-sdk-s3',
    'aws-config',
    'openssl',
    'openssl-sys',
    'native-tls',
    'diesel',
    'sea-orm',
    'actix-web',
    'async-std',
    'smol',
    'surf',
    'ureq',
    'isahc'
)

$CargoTomls = Get-ChildItem -Path $RootDir -Filter 'Cargo.toml' -Recurse -File |
    Where-Object { $_.FullName -notmatch '\\target\\' }

$CargoLockPath = Join-Path $RootDir 'Cargo.lock'
$CargoLockLines = if (Test-Path $CargoLockPath) { Get-Content -Path $CargoLockPath } else { @() }

foreach ($crate in $ForbiddenRustCrates) {
    $escaped = [regex]::Escape($crate)
    $tomlPattern = "^\s*$escaped\s*="
    foreach ($toml in $CargoTomls) {
        if (Select-String -Path $toml.FullName -Pattern $tomlPattern -Quiet) {
            $rel = $toml.FullName.Substring($RootDir.Length + 1)
            Add-Violation "Forbidden Rust crate '$crate' found in $rel"
        }
    }
    $lockPattern = "^name = `"$escaped`"$"
    if ($CargoLockLines -match $lockPattern) {
        Add-Violation "Forbidden Rust crate '$crate' resolved in Cargo.lock"
    }
}

Write-Host '==> Checking Rust sources for unbounded_channel and unauthorized unsafe_code...'
$RustRoots = @('server', 'core-sdk', 'proto') |
    ForEach-Object { Join-Path $RootDir $_ } |
    Where-Object { Test-Path $_ }

foreach ($rustRoot in $RustRoots) {
    $rsFiles = Get-ChildItem -Path $rustRoot -Filter '*.rs' -Recurse -File
    foreach ($rs in $rsFiles) {
        $rel = $rs.FullName.Substring($RootDir.Length + 1).Replace('\', '/')
        if (Select-String -Path $rs.FullName -Pattern 'unbounded_channel\s*\(' -Quiet) {
            Add-Violation "Forbidden unbounded_channel() usage found in $rel"
        }
        if ($rel -ne 'core-sdk/src/storage/fts_vi.rs') {
            if (Select-String -Path $rs.FullName -Pattern '#!?\[allow\([^\]]*unsafe_code' -Quiet) {
                Add-Violation "Unauthorized #[allow(unsafe_code)] outside core-sdk/src/storage/fts_vi.rs in $rel"
            }
        }
    }
}

Write-Host '==> Checking Flutter pubspec.yaml & client/lib/ for forbidden Dart packages...'
$ForbiddenDartPackages = @(
    'sqflite',
    'drift',
    'hive',
    'isar',
    'objectbox',
    'dio',
    'http',
    'web_socket_channel',
    'get',
    'flutter_bloc',
    'bloc',
    'provider',
    'mobx',
    'signals',
    'freezed',
    'json_serializable',
    'injectable'
)

$PubspecPath = Join-Path $RootDir 'client\pubspec.yaml'
if (Test-Path $PubspecPath) {
    foreach ($pkg in $ForbiddenDartPackages) {
        $escaped = [regex]::Escape($pkg)
        if (Select-String -Path $PubspecPath -Pattern "^\s+$escaped\s*:" -Quiet) {
            Add-Violation "Forbidden Dart package '$pkg' declared in client/pubspec.yaml"
        }
    }
} else {
    Add-Violation 'Missing client/pubspec.yaml'
}

$ClientLibDir = Join-Path $RootDir 'client\lib'
if (Test-Path $ClientLibDir) {
    $dartFiles = Get-ChildItem -Path $ClientLibDir -Filter '*.dart' -Recurse -File
    foreach ($dart in $dartFiles) {
        $rel = $dart.FullName.Substring($RootDir.Length + 1).Replace('\', '/')
        foreach ($pkg in $ForbiddenDartPackages) {
            $escaped = [regex]::Escape($pkg)
            if (Select-String -Path $dart.FullName -Pattern "import\s+['""]package:$escaped/" -Quiet) {
                Add-Violation "Forbidden Dart import 'package:$pkg/' found in $rel"
            }
        }
    }
}

if ($Failed) {
    Write-Host 'Dependency policy check FAILED.' -ForegroundColor Red
    exit 1
}

Write-Host 'Dependency policy check PASSED (0 violations).' -ForegroundColor Green
exit 0
