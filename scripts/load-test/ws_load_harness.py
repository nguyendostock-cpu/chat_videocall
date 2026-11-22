#!/usr/bin/env python3
"""Zero-dependency asyncio WebSocket (RFC 6455 binary) & HTTP probe load harness.

Targets VPS 2 GB baseline: 2,000 concurrent WS connections, 100-150 msg/s.
"""

from __future__ import annotations

import argparse
import asyncio
import base64
import hashlib
import os
import ssl
import struct
import time
import urllib.parse
import urllib.request
from dataclasses import dataclass

WS_GUID = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11"


@dataclass
class Stats:
    connected: int = 0
    connect_failures: int = 0
    frames_sent: int = 0
    send_failures: int = 0


def build_ws_binary_frame(payload: bytes) -> bytes:
    """Builds a masked client-to-server RFC 6455 binary frame (opcode 0x2)."""
    length = len(payload)
    mask_key = os.urandom(4)
    header = bytearray([0x82])  # FIN + binary
    if length < 126:
        header.append(0x80 | length)
    elif length < 65536:
        header.append(0x80 | 126)
        header.extend(struct.pack("!H", length))
    else:
        header.append(0x80 | 127)
        header.extend(struct.pack("!Q", length))
    header.extend(mask_key)
    masked = bytes(b ^ mask_key[i % 4] for i, b in enumerate(payload))
    return bytes(header) + masked


def check_http_health(http_url: str, insecure: bool) -> float:
    ctx = ssl._create_unverified_context() if insecure else None
    t0 = time.perf_counter()
    req = urllib.request.Request(f"{http_url.rstrip('/')}/healthz", method="GET")
    with urllib.request.urlopen(req, timeout=5, context=ctx) as resp:
        if resp.status != 200:
            raise RuntimeError(f"/healthz returned HTTP {resp.status}")
    return (time.perf_counter() - t0) * 1000.0


async def open_ws(
    parsed: urllib.parse.ParseResult,
    ssl_ctx: ssl.SSLContext | None,
    timeout: float,
) -> tuple[asyncio.StreamReader, asyncio.StreamWriter]:
    host = parsed.hostname or "127.0.0.1"
    port = parsed.port or (443 if parsed.scheme == "wss" else 80)
    path = parsed.path or "/v1/ws"
    if parsed.query:
        path = f"{path}?{parsed.query}"

    reader, writer = await asyncio.wait_for(
        asyncio.open_connection(host, port, ssl=ssl_ctx),
        timeout=timeout,
    )
    key = base64.b64encode(os.urandom(16)).decode("ascii")
    req = (
        f"GET {path} HTTP/1.1\r\n"
        f"Host: {host}:{port}\r\n"
        f"Upgrade: websocket\r\n"
        f"Connection: Upgrade\r\n"
        f"Sec-WebSocket-Key: {key}\r\n"
        f"Sec-WebSocket-Version: 13\r\n\r\n"
    ).encode("ascii")
    writer.write(req)
    await asyncio.wait_for(writer.drain(), timeout=timeout)

    raw_headers = await asyncio.wait_for(reader.readuntil(b"\r\n\r\n"), timeout=timeout)
    status_line = raw_headers.split(b"\r\n", 1)[0].decode("latin1")
    if "101" not in status_line:
        writer.close()
        raise RuntimeError(f"WS handshake failed: {status_line}")

    expected_accept = base64.b64encode(
        hashlib.sha1(f"{key}{WS_GUID}".encode("ascii")).digest()
    ).decode("ascii")
    if expected_accept.encode("ascii") not in raw_headers:
        writer.close()
        raise RuntimeError("Invalid Sec-WebSocket-Accept header")
    return reader, writer


async def worker_client(
    idx: int,
    parsed: urllib.parse.ParseResult,
    ssl_ctx: ssl.SSLContext | None,
    duration_secs: float,
    interval_secs: float,
    payload: bytes,
    stats: Stats,
    stop_at: float,
) -> None:
    try:
        reader, writer = await open_ws(parsed, ssl_ctx, timeout=8.0)
        stats.connected += 1
    except Exception:
        stats.connect_failures += 1
        return

    try:
        # Stagger initial send across connections
        await asyncio.sleep((idx % 50) * 0.01)
        frame = build_ws_binary_frame(payload)
        while time.monotonic() < stop_at:
            try:
                writer.write(frame)
                await writer.drain()
                stats.frames_sent += 1
            except Exception:
                stats.send_failures += 1
                break
            if interval_secs > 0:
                await asyncio.sleep(interval_secs)
            else:
                await asyncio.sleep(duration_secs)
    finally:
        writer.close()
        try:
            await asyncio.wait_for(writer.wait_closed(), timeout=1.0)
        except Exception:
            pass
        _ = reader


async def run_load(args: argparse.Namespace) -> int:
    health_ms = check_http_health(args.http_url, args.insecure)
    print(f"[healthz] OK in {health_ms:.2f} ms")

    parsed = urllib.parse.urlparse(args.ws_url)
    ssl_ctx = None
    if parsed.scheme == "wss":
        ssl_ctx = ssl.create_default_context()
        if args.insecure:
            ssl_ctx.check_hostname = False
            ssl_ctx.verify_mode = ssl.CERT_NONE

    stats = Stats()
    stop_at = time.monotonic() + args.duration
    # Interval per connection to approximate target aggregate msg/s
    interval = (args.connections / args.rate) if args.rate > 0 else args.duration
    payload = b"\x08\x01"  # Minimal binary protobuf ping/envelope probe

    tasks = []
    batch_size = 100
    for i in range(args.connections):
        tasks.append(
            asyncio.create_task(
                worker_client(i, parsed, ssl_ctx, args.duration, interval, payload, stats, stop_at)
            )
        )
        if (i + 1) % batch_size == 0:
            await asyncio.sleep(0.05)

    await asyncio.gather(*tasks)
    print(
        f"[summary] target={args.connections} connected={stats.connected} "
        f"connect_failures={stats.connect_failures} frames_sent={stats.frames_sent} "
        f"send_failures={stats.send_failures}"
    )
    return 0 if stats.connect_failures == 0 else 1


def main() -> int:
    parser = argparse.ArgumentParser(description="VPS 2 GB WS & HTTP load harness")
    parser.add_argument("--http-url", default="http://127.0.0.1:8080")
    parser.add_argument("--ws-url", default="ws://127.0.0.1:8080/v1/ws")
    parser.add_argument("--connections", type=int, default=2000)
    parser.add_argument("--rate", type=float, default=150.0, help="Aggregate frames/sec")
    parser.add_argument("--duration", type=float, default=30.0, help="Test duration in seconds")
    parser.add_argument("--insecure", action="store_true", help="Allow self-signed TLS certs")
    args = parser.parse_args()
    return asyncio.run(run_load(args))


if __name__ == "__main__":
    raise SystemExit(main())
