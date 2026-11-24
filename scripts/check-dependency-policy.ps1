# CI Dependency, Sizing & Architectural Boundary Policy Guard (Windows PowerShell)
# Enforces docs/03-system-design/tech-stack-decision.md §4.1 & coding-standards.md §1–§3.
param(
    [switch]$SkipArchitecture
)

$ErrorActionPreference = 'Stop'

$RootDir = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
$Failed = $false

function Add-Violation {
    param([string]$Message)
    Write-Error -Message "[POLICY VIOLATION] $Message" -ErrorAction Continue
    $script:Failed = $true
}

function Get-FilesPruned {
    param(
        [string]$BasePath,
        [string]$Filter,
        [int]$MaxDepth = [int]::MaxValue
    )
    $results = [System.Collections.Generic.List[System.IO.FileInfo]]::new()
    if (-not (Test-Path -LiteralPath $BasePath)) { return $results }

    $skipDirs = [System.Collections.Generic.HashSet[string]]::new(
        [string[]]@('target', '.git', '.dart_tool', 'build', 'node_modules'),
        [System.StringComparer]::OrdinalIgnoreCase
    )
    $queue = [System.Collections.Generic.Queue[object]]::new()
    $queue.Enqueue(@($BasePath, 0))

    while ($queue.Count -gt 0) {
        $item = $queue.Dequeue()
        $dir = [string]$item[0]
        $depth = [int]$item[1]
        foreach ($filePath in [System.IO.Directory]::EnumerateFiles($dir, $Filter)) {
            $results.Add([System.IO.FileInfo]::new($filePath))
        }
        if ($depth -lt $MaxDepth) {
            foreach ($subDir in [System.IO.Directory]::EnumerateDirectories($dir)) {
                $dirName = [System.IO.Path]::GetFileName($subDir)
                if (-not $skipDirs.Contains($dirName)) {
                    $queue.Enqueue(@($subDir, ($depth + 1)))
                }
            }
        }
    }
    return $results
}

function Test-IsExcludedProductionFile {
    param([string]$RelPath)
    if ($RelPath -match '^proto/src/generated/') { return $true }
    if ($RelPath -match '^core-sdk/src/frb_generated(\..+)?\.rs$') { return $true }
    if ($RelPath -match '^client/lib/src/rust/') { return $true }
    if ($RelPath -match '^client/test/') { return $true }
    if ($RelPath -match '(^|/)target/') { return $true }
    if ($RelPath -match '(^|/)tests/') { return $true }
    if ($RelPath -match '(^|/)tests\.rs$') { return $true }
    if ($RelPath -match '_tests\.rs$') { return $true }
    if ($RelPath -match '_test\.dart$') { return $true }
    return $false
}

function Test-HasInlineRustTestModule {
    param([string]$FilePath)
    $lines = [System.IO.File]::ReadAllLines($FilePath)
    $pendingCfg = $false
    $pendingBrace = $false

    foreach ($rawLine in $lines) {
        $line = $rawLine.Trim()

        if ($line -match '^#\[cfg\(\s*test\s*\)\](\s*|.*[^A-Za-z0-9_])mod\s+[A-Za-z0-9_]+\s*\{') {
            return $true
        }

        if ($pendingBrace) {
            if ($line -eq '' -or $line.StartsWith('//')) {
                continue
            }
            if ($line.StartsWith('{')) {
                return $true
            }
            $pendingBrace = $false
        }

        if ($line -match '^#\[cfg\(\s*test\s*\)\]') {
            $pendingCfg = $true
            continue
        }

        if ($pendingCfg) {
            if ($line -eq '' -or $line.StartsWith('//') -or $line.StartsWith('#[')) {
                continue
            }
            if ($line -match '^(pub(\([^)]*\))?\s+)?mod\s+[A-Za-z0-9_]+\s*\{') {
                return $true
            }
            if ($line -match '^(pub(\([^)]*\))?\s+)?mod\s+[A-Za-z0-9_]+$') {
                $pendingCfg = $false
                $pendingBrace = $true
                continue
            }
            $pendingCfg = $false
        }
    }
    return $false
}

function Get-CrossModuleInternalImports {
    param(
        [string]$FilePath,
        [string]$CurrentMod
    )
    $violations = [System.Collections.Generic.List[string]]::new()
    $lines = [System.IO.File]::ReadAllLines($FilePath)
    $inGroup = $false
    $buf = ''

    $inspectStmt = {
        param([string]$Stmt)
        $matches = [regex]::Matches($Stmt, 'crate::modules::([A-Za-z0-9_]+)::')
        foreach ($m in $matches) {
            $modB = $m.Groups[1].Value
            if ($modB -eq $CurrentMod) { continue }
            $after = $Stmt.Substring($m.Index + $m.Length)
            if ($after -match '^(repo|handlers)($|[^A-Za-z0-9_])' -or
                $after -match '^\{([^}]*[^A-Za-z0-9_])?(repo|handlers)($|[^A-Za-z0-9_])') {
                $violations.Add($modB)
            }
        }
    }

    foreach ($rawLine in $lines) {
        $line = $rawLine -replace '//.*$', ''
        if ($inGroup) {
            $buf = "$buf $line"
            if ($line.Contains('}') -or $line.Contains(';')) {
                & $inspectStmt $buf
                $buf = ''
                $inGroup = $false
            }
            continue
        }
        if ($line -match 'crate::modules::[A-Za-z0-9_]+::') {
            if ($line.Contains('{') -and -not $line.Contains('}')) {
                $buf = $line
                $inGroup = $true
            } else {
                & $inspectStmt $line
            }
        }
    }

    if ($inGroup -and $buf -ne '') {
        & $inspectStmt $buf
    }
    return $violations
}

function Resolve-RelativePosixPath {
    param(
        [string]$BaseDir,
        [string]$RelTarget
    )
    $combined = if ($BaseDir -and $BaseDir -ne '.') { "$BaseDir/$RelTarget" } else { $RelTarget }
    $stack = [System.Collections.Generic.List[string]]::new()
    foreach ($seg in ($combined -split '/')) {
        if ($seg -eq '' -or $seg -eq '.') { continue }
        if ($seg -eq '..') {
            if ($stack.Count -gt 0) {
                $stack.RemoveAt($stack.Count - 1)
            }
        } else {
            $stack.Add($seg)
        }
    }
    return ($stack -join '/')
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

$CargoTomls = Get-FilesPruned -BasePath $RootDir -Filter 'Cargo.toml' -MaxDepth 3

$CargoLockPath = Join-Path $RootDir 'Cargo.lock'
$CargoLockLines = if (Test-Path $CargoLockPath) { Get-Content -Path $CargoLockPath } else { @() }

foreach ($crate in $ForbiddenRustCrates) {
    $escaped = [regex]::Escape($crate)
    $tomlPattern = "^\s*$escaped\s*="
    foreach ($toml in $CargoTomls) {
        if (Select-String -Path $toml.FullName -Pattern $tomlPattern -Quiet) {
            $rel = $toml.FullName.Substring($RootDir.Length + 1).Replace('\', '/')
            Add-Violation "Forbidden Rust crate '$crate' found in $rel"
        }
    }
    $lockPattern = "^name = `"$escaped`"$"
    if ($CargoLockLines -match $lockPattern) {
        Add-Violation "Forbidden Rust crate '$crate' resolved in Cargo.lock"
    }
}

foreach ($toml in $CargoTomls) {
    if (Select-String -Path $toml.FullName -Pattern 'bundled-sqlcipher-vendored-openssl' -Quiet) {
        $rel = $toml.FullName.Substring($RootDir.Length + 1).Replace('\', '/')
        Add-Violation "Forbidden OpenSSL SQLCipher feature 'bundled-sqlcipher-vendored-openssl' found in $rel (ADR-010)"
    }
}

Write-Host '==> Checking Rust sources for unbounded_channel and unauthorized unsafe_code...'
$RustRoots = @('server', 'core-sdk', 'proto') |
    ForEach-Object { Join-Path $RootDir $_ } |
    Where-Object { Test-Path $_ }

$AllRustFiles = @()
foreach ($rustRoot in $RustRoots) {
    $rsFiles = Get-FilesPruned -BasePath $rustRoot -Filter '*.rs'
    $AllRustFiles += $rsFiles
    foreach ($rs in $rsFiles) {
        $rel = $rs.FullName.Substring($RootDir.Length + 1).Replace('\', '/')
        if (Select-String -Path $rs.FullName -Pattern 'unbounded_channel\s*\(' -Quiet) {
            Add-Violation "Forbidden unbounded_channel() usage found in $rel"
        }
        if ($rel -match '^core-sdk/src/frb_generated(\..+)?\.rs$' -or $rel -eq 'core-sdk/src/storage/fts_vi.rs' -or $rel -eq 'core-sdk/src/storage/encrypted_vfs.rs') {
            continue
        }
        if ($rel -eq 'core-sdk/src/lib.rs') {
            $rawContent = [System.IO.File]::ReadAllText($rs.FullName)
            $allAllows = [regex]::Matches($rawContent, '#!?\[allow\([^\]]*unsafe_code')
            $wrappedMod = [regex]::Matches($rawContent, '#\[allow\([^\]]*unsafe_code[^\]]*\]\s*mod\s+frb_generated\s*;')
            $hasUnsafeItem = [regex]::IsMatch($rawContent, '(?m)(?:^|[^A-Za-z0-9_])unsafe\s*(?:\{|fn\b|impl\b|trait\b|extern\b)')
            if ($allAllows.Count -gt 1 -or $allAllows.Count -ne $wrappedMod.Count -or $hasUnsafeItem) {
                Add-Violation "core-sdk/src/lib.rs may only contain a single #[allow(..., unsafe_code, ...)] wrapping mod frb_generated; and 0 unsafe blocks/items"
            }
            continue
        }
        if (Select-String -Path $rs.FullName -Pattern '#!?\[allow\([^\]]*unsafe_code' -Quiet) {
            Add-Violation "Unauthorized #[allow(unsafe_code)] outside core-sdk/src/storage/{fts_vi,encrypted_vfs}.rs in $rel"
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
$ClientLibDartFiles = @()
if (Test-Path $ClientLibDir) {
    $ClientLibDartFiles = Get-FilesPruned -BasePath $ClientLibDir -Filter '*.dart'
    foreach ($dart in $ClientLibDartFiles) {
        $rel = $dart.FullName.Substring($RootDir.Length + 1).Replace('\', '/')
        foreach ($pkg in $ForbiddenDartPackages) {
            $escaped = [regex]::Escape($pkg)
            if (Select-String -Path $dart.FullName -Pattern "import\s+['""]package:$escaped/" -Quiet) {
                Add-Violation "Forbidden Dart import 'package:$pkg/' found in $rel"
            }
        }
    }
}

if ($SkipArchitecture) {
    Write-Host '==> Skipping architecture & sizing checks (-SkipArchitecture).'
} else {
    Write-Host '==> [Arch 1/5] Checking <= 400-line ceiling on production Rust & Dart files...'
    foreach ($rs in $AllRustFiles) {
        $rel = $rs.FullName.Substring($RootDir.Length + 1).Replace('\', '/')
        if (Test-IsExcludedProductionFile $rel) { continue }
        $lineCount = [System.IO.File]::ReadAllLines($rs.FullName).Length
        if ($lineCount -gt 400) {
            Add-Violation "Production file exceeds 400-line limit ($lineCount > 400): $rel"
        }
    }
    foreach ($dart in $ClientLibDartFiles) {
        $rel = $dart.FullName.Substring($RootDir.Length + 1).Replace('\', '/')
        if (Test-IsExcludedProductionFile $rel) { continue }
        $lineCount = [System.IO.File]::ReadAllLines($dart.FullName).Length
        if ($lineCount -gt 400) {
            Add-Violation "Production file exceeds 400-line limit ($lineCount > 400): $rel"
        }
    }

    Write-Host '==> [Arch 2/5] Checking Rust production files for inline #[cfg(test)] mod tests { ... }...'
    foreach ($rs in $AllRustFiles) {
        $rel = $rs.FullName.Substring($RootDir.Length + 1).Replace('\', '/')
        if (Test-IsExcludedProductionFile $rel) { continue }
        if (Test-HasInlineRustTestModule $rs.FullName) {
            Add-Violation "Inline #[cfg(test)] mod { ... } block forbidden in production file (split into tests.rs or *_tests.rs): $rel"
        }
    }

    Write-Host '==> [Arch 3/5] Checking Anti-Junk-Drawer filenames (utils/helpers/util/helper)...'
    $ForbiddenBasenames = @(
        'utils.rs',
        'helpers.rs',
        'util.rs',
        'helper.rs',
        'utils.dart',
        'helpers.dart',
        'util.dart',
        'helper.dart'
    )
    $ClientTestDir = Join-Path $RootDir 'client\test'
    $ClientTestDartFiles = if (Test-Path $ClientTestDir) {
        Get-FilesPruned -BasePath $ClientTestDir -Filter '*.dart'
    } else {
        @()
    }
    foreach ($f in ($AllRustFiles + $ClientLibDartFiles + $ClientTestDartFiles)) {
        $rel = $f.FullName.Substring($RootDir.Length + 1).Replace('\', '/')
        if ($rel -match '^proto/src/generated/' -or $rel -match '^core-sdk/src/frb_generated(\..+)?\.rs$' -or $rel -match '^client/lib/src/rust/') { continue }
        $baseLower = $f.Name.ToLowerInvariant()
        if ($ForbiddenBasenames -contains $baseLower) {
            Add-Violation "Forbidden junk-drawer filename '$($f.Name)' found at $rel"
        }
    }

    Write-Host '==> [Arch 4/5] Checking Backend module encapsulation & SQL isolation (server/)...'
    $GatewayModulesDir = Join-Path $RootDir 'server\gateway\src\modules'
    if (Test-Path $GatewayModulesDir) {
        $moduleFiles = Get-FilesPruned -BasePath $GatewayModulesDir -Filter '*.rs'
        foreach ($mf in $moduleFiles) {
            $rel = $mf.FullName.Substring($RootDir.Length + 1).Replace('\', '/')
            if ($rel -match '^server/gateway/src/modules/([^/]+)/') {
                $modA = $Matches[1]
                $badMods = Get-CrossModuleInternalImports -FilePath $mf.FullName -CurrentMod $modA
                foreach ($modB in $badMods) {
                    Add-Violation "Cross-module internal import of 'crate::modules::$modB::(repo|handlers)' inside '$rel'; use crate::modules::$modB public facade"
                }
            }
        }
    }

    $ServerDir = Join-Path $RootDir 'server'
    if (Test-Path $ServerDir) {
        $serverRsFiles = Get-FilesPruned -BasePath $ServerDir -Filter '*.rs'
        foreach ($sf in $serverRsFiles) {
            $rel = $sf.FullName.Substring($RootDir.Length + 1).Replace('\', '/')
            if ($rel -match '(^|/)(handlers|domain)(\.rs|/.*\.rs)$') {
                $lines = [System.IO.File]::ReadAllLines($sf.FullName)
                foreach ($rawLine in $lines) {
                    $code = $rawLine -replace '//.*$', ''
                    if ($code -match '(^|[^A-Za-z0-9_])sqlx::query') {
                        Add-Violation "Forbidden sqlx::query usage outside repo.rs/repo/ in $rel"
                        break
                    }
                }
            }
        }
    }

    Write-Host '==> [Arch 5/5] Checking Flutter FSD 6-layer unidirectional boundaries (client/lib/)...'
    $FsdRanks = @{
        'shared'   = 1
        'entities' = 2
        'features' = 3
        'widgets'  = 4
        'pages'    = 5
        'app'      = 6
    }

    foreach ($dart in $ClientLibDartFiles) {
        $rel = $dart.FullName.Substring($RootDir.Length + 1).Replace('\', '/')
        $sub = $rel.Substring('client/lib/'.Length)

        if ($sub -match '^src/rust/') { continue }

        $srcLayer = ''
        $srcRank = 0
        $srcSlice = ''

        if ($sub -ne 'main.dart') {
            $segments = $sub -split '/'
            if ($segments.Count -lt 2 -or -not $FsdRanks.ContainsKey($segments[0])) {
                Add-Violation "Dart file outside 6 FSD layers (app/pages/widgets/features/entities/shared): $rel"
            } else {
                $srcLayer = $segments[0]
                $srcRank = $FsdRanks[$srcLayer]
                if ($srcLayer -eq 'features' -and $segments.Count -ge 3) {
                    $srcSlice = $segments[1]
                }
            }
        }

        $subDir = if ($sub.Contains('/')) { $sub.Substring(0, $sub.LastIndexOf('/')) } else { '.' }
        $lines = [System.IO.File]::ReadAllLines($dart.FullName)
        foreach ($rawLine in $lines) {
            $code = $rawLine -replace '//.*$', ''
            if ($code -match '^\s*(import|export)\s+[''"]([^''"]+)[''"]') {
                $uri = $Matches[2]
                $targetSub = ''
                if ($uri.StartsWith('package:chat_client/')) {
                    $targetSub = $uri.Substring('package:chat_client/'.Length)
                } elseif (-not $uri.Contains(':')) {
                    $targetSub = Resolve-RelativePosixPath -BaseDir $subDir -RelTarget $uri
                } else {
                    continue
                }

                if ($targetSub -match '^src/rust/' -and $sub -notmatch '^shared/sdk/') {
                    Add-Violation "Forbidden direct import of FRB bindings ('$uri') outside client/lib/shared/sdk/** in $rel"
                }

                if ($srcRank -gt 0) {
                    $targetSegments = $targetSub -split '/'
                    if ($targetSegments.Count -ge 2 -and $FsdRanks.ContainsKey($targetSegments[0])) {
                        $targetLayer = $targetSegments[0]
                        $targetRank = $FsdRanks[$targetLayer]
                        if ($srcRank -lt $targetRank) {
                            Add-Violation "FSD upward layer import violation: '$srcLayer' ($srcRank) cannot import '$targetLayer' ($targetRank) via '$uri' in $rel"
                        }
                        if ($srcLayer -eq 'features' -and $targetLayer -eq 'features' -and $srcSlice -ne '' -and $targetSegments.Count -ge 3) {
                            $targetSlice = $targetSegments[1]
                            if ($targetSlice -ne $srcSlice) {
                                Add-Violation "FSD cross-slice import violation: 'features/$srcSlice' cannot import 'features/$targetSlice' via '$uri' in $rel"
                            }
                        }
                    }
                }
            }
        }
    }
}

if ($Failed) {
    Write-Host 'Dependency & architecture policy check FAILED.' -ForegroundColor Red
    exit 1
}

Write-Host 'Dependency & architecture policy check PASSED (0 violations).' -ForegroundColor Green
exit 0
