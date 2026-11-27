<#
.SYNOPSIS
    Starts local Docker dependencies (PG18 + MinIO) and launches `chat-gateway.exe` for emulator testing.
.DESCRIPTION
    Configures local HTTP/WS endpoints (`0.0.0.0:<Port>`, `ALLOW_PUBLIC_SIGNUP=true`, `SFU_ENABLED=true`,
    ephemeral Ed25519 JWT seed, and `RUN_MIGRATIONS=true`) without requiring TLS certificates on emulators.
#>
[CmdletBinding()]
param(
    [int]$Port = 8080,
    [string]$BindHost = '0.0.0.0',
    [string]$PublicHost = '',
    [int]$MetricsPort = 9091,
    [int]$AdminPort = 9092,
    [string]$GatewayBin = ''
)

$ErrorActionPreference = 'Stop'
$RepoRoot = (Resolve-Path (Join-Path $PSScriptRoot '..\..')).Path
$ComposeFile = Join-Path $RepoRoot 'deploy\docker-compose.yml'

if (-not $GatewayBin) {
    $GatewayBin = Join-Path $RepoRoot 'dist\packages\server\windows-x64\chat-gateway.exe'
}
if (-not (Test-Path -LiteralPath $GatewayBin)) {
    throw "chat-gateway.exe not found at '$GatewayBin'. Build the server binaries or pass -GatewayBin."
}

function New-RandomHex32 {
    $bytes = [byte[]]::new(32)
    $rng = [System.Security.Cryptography.RandomNumberGenerator]::Create()
    try { $rng.GetBytes($bytes) } finally { $rng.Dispose() }
    return ([System.BitConverter]::ToString($bytes) -replace '-', '').ToLowerInvariant()
}

function Get-DockerHostPort {
    param([string]$ContainerName, [string]$ContainerPort, [int]$FallbackPort)
    $raw = (& docker port $ContainerName $ContainerPort 2>$null | Select-Object -First 1)
    if ($LASTEXITCODE -eq 0 -and $raw -match ':(\d+)\s*$') {
        return [int]$Matches[1]
    }
    return $FallbackPort
}

function Wait-DockerContainerHealthy {
    param([string]$ContainerName, [int]$TimeoutSeconds = 60)
    $deadline = (Get-Date).AddSeconds($TimeoutSeconds)
    while ($true) {
        $status = (& docker inspect --format '{{if .State.Health}}{{.State.Health.Status}}{{else}}{{.State.Status}}{{end}}' $ContainerName 2>$null | Select-Object -First 1)
        if ($LASTEXITCODE -eq 0 -and ($status -eq 'healthy' -or $status -eq 'running')) {
            return
        }
        if ($status -eq 'unhealthy' -or $status -eq 'exited' -or $status -eq 'dead') {
            throw "Container '$ContainerName' entered unhealthy state '$status'."
        }
        if ((Get-Date) -ge $deadline) {
            throw "Timed out waiting for container '$ContainerName' to become healthy (last status: '$status')."
        }
        Start-Sleep -Milliseconds 500
    }
}

if (-not $env:CLUSTER_SHARED_SECRET) { $env:CLUSTER_SHARED_SECRET = New-RandomHex32 }
$env:MINIO_HOST_BIND = $BindHost

$pgRunning = (& docker ps --filter 'name=^/chat-videocall-postgres-1$' --format '{{.Names}}' 2>$null)
$minioRunning = (& docker ps --filter 'name=^/chat-videocall-minio-1$' --format '{{.Names}}' 2>$null)
$minioPortBindings = @(& docker port chat-videocall-minio-1 9000/tcp 2>$null)
$minioPortExit = $LASTEXITCODE
$minioLoopbackMismatch = ($BindHost -ne '127.0.0.1') -and (($minioPortBindings | Where-Object { $_ -match '^127\.0\.0\.1:' }).Count -gt 0)
$minioBindMismatch = ($minioPortBindings | Where-Object { $_ -match "^$([regex]::Escape($BindHost)):\d+" }).Count -eq 0
$minioNeedsRecreate = (-not $minioRunning) -or ($minioPortExit -ne 0) -or ($minioPortBindings.Count -eq 0) -or $minioLoopbackMismatch -or $minioBindMismatch

if (-not $pgRunning -and $minioNeedsRecreate) {
    if (-not $env:POSTGRES_HOST_PORT) { $env:POSTGRES_HOST_PORT = '15432' }
    Write-Host 'Starting PostgreSQL 18 and MinIO via deploy/docker-compose.yml...' -ForegroundColor Cyan
    & docker compose -f $ComposeFile up -d --wait postgres minio
    if ($LASTEXITCODE -ne 0) {
        throw "Failed to start postgres/minio from '$ComposeFile'."
    }
    & docker compose -f $ComposeFile up --no-deps --exit-code-from minio-init minio-init
    if ($LASTEXITCODE -ne 0) {
        throw "Failed to initialize MinIO bucket via '$ComposeFile'."
    }
} elseif (-not $pgRunning) {
    if (-not $env:POSTGRES_HOST_PORT) { $env:POSTGRES_HOST_PORT = '15432' }
    Write-Host 'Starting PostgreSQL 18 via deploy/docker-compose.yml...' -ForegroundColor Cyan
    & docker compose -f $ComposeFile up -d --wait postgres
    if ($LASTEXITCODE -ne 0) {
        throw "Failed to start postgres from '$ComposeFile'."
    }
} elseif ($minioNeedsRecreate) {
    Write-Host ("Starting/recreating MinIO (MINIO_HOST_BIND={0}) via deploy/docker-compose.yml..." -f $BindHost) -ForegroundColor Cyan
    & docker compose -f $ComposeFile up -d --wait minio
    if ($LASTEXITCODE -ne 0) {
        throw "Failed to start/recreate minio from '$ComposeFile'."
    }
    & docker compose -f $ComposeFile up --no-deps --exit-code-from minio-init minio-init
    if ($LASTEXITCODE -ne 0) {
        throw "Failed to initialize MinIO bucket via '$ComposeFile'."
    }
}

if (-not $pgRunning -or $minioNeedsRecreate) {
    Wait-DockerContainerHealthy -ContainerName 'chat-videocall-postgres-1'
    Wait-DockerContainerHealthy -ContainerName 'chat-videocall-minio-1'
}

$PgPort = Get-DockerHostPort -ContainerName 'chat-videocall-postgres-1' -ContainerPort '5432/tcp' -FallbackPort 15432
$MinioPort = Get-DockerHostPort -ContainerName 'chat-videocall-minio-1' -ContainerPort '9000/tcp' -FallbackPort 9000

$PgUser = if ($env:POSTGRES_USER) { $env:POSTGRES_USER } else { 'chat_app' }
$PgPass = if ($env:POSTGRES_PASSWORD) { $env:POSTGRES_PASSWORD } else { 'CHANGE_ME_LOCAL_DEV_PASSWORD' }
$PgDb = if ($env:POSTGRES_DB) { $env:POSTGRES_DB } else { 'chat_videocall' }
$MinioUser = if ($env:MINIO_ROOT_USER) { $env:MINIO_ROOT_USER } else { 'minioadmin' }
$MinioPass = if ($env:MINIO_ROOT_PASSWORD) { $env:MINIO_ROOT_PASSWORD } else { 'CHANGE_ME_MINIO_SECRET' }

if (-not $env:JWT_ED25519_SEED_HEX) { $env:JWT_ED25519_SEED_HEX = New-RandomHex32 }
if (-not $env:AUDIT_LOG_SALT_HEX) { $env:AUDIT_LOG_SALT_HEX = New-RandomHex32 }

$LanIps = @(Get-NetIPAddress -AddressFamily IPv4 -ErrorAction SilentlyContinue |
    Where-Object {
        $_.IPAddress -notlike '127.*' -and
        $_.IPAddress -notlike '169.254.*' -and
        $_.InterfaceAlias -notlike '*vEthernet*' -and
        $_.PrefixOrigin -ne 'WellKnown'
    } | Select-Object -ExpandProperty IPAddress -Unique)

$EffectivePublicHost = if ($PublicHost) { $PublicHost } elseif ($LanIps.Count -gt 0) { $LanIps[0] } else { '10.0.2.2' }

$env:GATEWAY_LISTEN_ADDR = "${BindHost}:${Port}"
$env:METRICS_LISTEN_ADDR = "127.0.0.1:${MetricsPort}"
$env:ADMIN_BIND_ADDR = "127.0.0.1:${AdminPort}"
$env:DATABASE_URL = "postgres://${PgUser}:${PgPass}@127.0.0.1:${PgPort}/${PgDb}"
$env:PUBLIC_BASE_URL = "http://${EffectivePublicHost}:${Port}"
$env:STORAGE_BACKEND = 's3'
$env:S3_ENDPOINT = "http://127.0.0.1:${MinioPort}"
$env:S3_PUBLIC_ENDPOINT = "http://${EffectivePublicHost}:${MinioPort}"
$env:S3_REGION = 'us-east-1'
$env:S3_BUCKET = if ($env:MINIO_BUCKET) { $env:MINIO_BUCKET } else { 'chat-media' }
$env:S3_ACCESS_KEY_ID = $MinioUser
$env:S3_SECRET_ACCESS_KEY = $MinioPass
$env:S3_PATH_STYLE = 'true'
$env:ALLOW_PUBLIC_SIGNUP = 'true'
$env:SFU_ENABLED = 'true'
$env:SFU_ANNOUNCED_IP = if ($env:SFU_ANNOUNCED_IP) { $env:SFU_ANNOUNCED_IP } else { '127.0.0.1' }
$env:SFU_SIGNALING_ENDPOINT = "ws://127.0.0.1:${Port}/v1/ws"
$env:TURN_SHARED_SECRET = if ($env:TURN_SHARED_SECRET) { $env:TURN_SHARED_SECRET } else { 'CHANGE_ME_TURN_HMAC_SECRET' }
$env:TURN_DOMAIN = if ($env:TURN_DOMAIN) { $env:TURN_DOMAIN } else { 'turn.localhost' }
$env:TURN_REALM = if ($env:TURN_REALM) { $env:TURN_REALM } else { 'turn.localhost' }
$env:TURN_IP_BINDING_ENABLED = 'false'
$env:QUIC_ENABLED = 'false'
$env:TELEMETRY_ENABLED = 'true'
$env:RUN_MIGRATIONS = 'true'
if (-not $env:RUST_LOG) { $env:RUST_LOG = 'info,chat_gateway=info,sqlx=warn' }

Write-Host ''
Write-Host '=== ChatVideoCall Emulator Test Backend Ready ===' -ForegroundColor Green
Write-Host ("Gateway Listen  : http://{0}:{1} (metrics 127.0.0.1:{2})" -f $BindHost, $Port, $MetricsPort)
Write-Host ("Database / S3   : 127.0.0.1:{0} (pg) | http://127.0.0.1:{1} (minio)" -f $PgPort, $MinioPort)
Write-Host ("Public Media/S3 : http://{0}:{1} (api) | http://{0}:{2} (s3)" -f $EffectivePublicHost, $Port, $MinioPort)
Write-Host ("Android AVD     : HTTP http://10.0.2.2:{0} | WS ws://10.0.2.2:{0}/v1/ws" -f $Port)
Write-Host ("Linux WSLg / VM : HTTP http://127.0.0.1:{0} | WS ws://127.0.0.1:{0}/v1/ws" -f $Port)
foreach ($ip in $LanIps) {
    Write-Host ("LAN / External  : HTTP http://{0}:{1} | WS ws://{0}:{1}/v1/ws" -f $ip, $Port)
}
Write-Host ("Health Probe    : http://127.0.0.1:{0}/healthz" -f $Port)
Write-Host 'Press Ctrl+C to stop chat-gateway.' -ForegroundColor Yellow

Set-Location $RepoRoot
& $GatewayBin
exit $LASTEXITCODE
