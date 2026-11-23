#!/usr/bin/env python3
"""Zero-dependency asyncio WebSocket (RFC 6455) & Protobuf v3 load harness.

Performs real ClientHello -> ServerHello authentication and measures
SendMessageRequest -> SendMessageAck RTT percentiles (p50/p95/p99/max).
"""
from __future__ import annotations

import argparse, asyncio, ssl, struct, sys, time, urllib.parse, uuid
from dataclasses import dataclass, field

from harness_common import (
    LoadBarrier, TokenTarget, build_ssl_context, build_ws_frame, check_http_health,
    decode_error_frame, decode_jwt_claims, decode_server_hello, decode_wire_envelope,
    encode_client_hello, encode_send_message_request, encode_wire_envelope,
    latency_summary, load_tokens_jsonl, open_ws, read_ws_frame, send_ws_frame,
    sleep_until_closed,
)


@dataclass
class Stats:
    connected: int = 0
    authenticated: int = 0
    connect_failures: int = 0
    auth_failures: int = 0
    frames_sent: int = 0
    acks_received: int = 0
    send_failures: int = 0
    error_frames: int = 0
    close_1008: int = 0
    early_closes: int = 0
    rtt_ms_samples: list[float] = field(default_factory=list)
    errors: list[str] = field(default_factory=list)

    def record_error(self, msg: str) -> None:
        if len(self.errors) < 10:
            self.errors.append(msg)


async def ws_reader_loop(
    reader: asyncio.StreamReader, writer: asyncio.StreamWriter, write_lock: asyncio.Lock,
    stats: Stats, pending_acks: dict[int, float], hello_event: asyncio.Event,
    closed_event: asyncio.Event, closing_local: list[bool], unauth_probe: bool,
) -> None:
    frag_buf = bytearray()
    while (frame := await read_ws_frame(reader)) is not None:
        fin, opcode, payload = frame
        if opcode == 0x9:
            await send_ws_frame(writer, write_lock, build_ws_frame(0xA, payload))
        elif opcode == 0x8:
            code = struct.unpack("!H", payload[:2])[0] if len(payload) >= 2 else 1005
            if not closing_local[0]:
                stats.early_closes += 1
                stats.close_1008 += int(code == 1008)
                if not unauth_probe:
                    stats.record_error(f"WS close code={code} reason={payload[2:].decode('utf-8', 'replace')}")
            closed_event.set()
            return
        elif opcode in (0x0, 0x2):
            frag_buf.extend(payload)
            if not fin:
                continue
            env = decode_wire_envelope(bytes(frag_buf))
            frag_buf.clear()
            bf = env["body_field"]
            if bf == 2 and decode_server_hello(env["body_bytes"])["negotiated_version"] >= 1:
                hello_event.set()
            elif bf == 25:
                t0 = pending_acks.pop(env["correlation_id"], None)
                stats.acks_received += 1
                if t0 is not None:
                    stats.rtt_ms_samples.append((time.perf_counter() - t0) * 1000.0)
            elif bf == 5:
                err = decode_error_frame(env["body_bytes"])
                stats.error_frames += 1
                stats.record_error(f"ErrorFrame {err['code_name']}: {err['message']}")
    if not closing_local[0]:
        stats.early_closes += 1
    closed_event.set()


async def _run_unauth_probe(
    idx: int, writer: asyncio.StreamWriter, write_lock: asyncio.Lock,
    closed_event: asyncio.Event, barrier: LoadBarrier, interval_secs: float, stats: Stats,
) -> None:
    barrier.mark()
    await barrier.ready_event.wait()
    stop_at = barrier.deadline[0]
    await sleep_until_closed(closed_event, min((idx % 50) * 0.01, max(0.0, stop_at - time.monotonic())))
    probe_frame, step = build_ws_frame(0x2, b"\x08\x01"), (interval_secs if interval_secs > 0 else barrier.duration)
    while time.monotonic() < stop_at and not closed_event.is_set():
        await send_ws_frame(writer, write_lock, probe_frame)
        stats.frames_sent += 1
        await sleep_until_closed(closed_event, min(step, max(0.0, stop_at - time.monotonic())))


async def worker_client(
    idx: int, parsed: urllib.parse.ParseResult, ssl_ctx: ssl.SSLContext | None,
    target: TokenTarget | None, interval_secs: float, stats: Stats,
    barrier: LoadBarrier, unauth_probe: bool,
) -> None:
    handshake_marked = False
    try:
        reader, writer = await open_ws(parsed, ssl_ctx, timeout=8.0)
        stats.connected += 1
    except Exception as exc:
        stats.connect_failures += 1
        stats.record_error(f"connect failed: {exc}")
        barrier.mark()
        return
    write_lock, pending_acks = asyncio.Lock(), {}
    hello_event, closed_event, closing_local = asyncio.Event(), asyncio.Event(), [False]
    reader_task = asyncio.create_task(
        ws_reader_loop(reader, writer, write_lock, stats, pending_acks, hello_event, closed_event, closing_local, unauth_probe)
    )
    try:
        if unauth_probe:
            handshake_marked = True
            await _run_unauth_probe(idx, writer, write_lock, closed_event, barrier, interval_secs, stats)
            return
        assert target is not None
        corr_id = 1
        hello = encode_client_hello(target.jwt, target.device_id, supports_zstd=False)
        await send_ws_frame(writer, write_lock, build_ws_frame(0x2, encode_wire_envelope(corr_id, int(time.time() * 1000), 1, hello)))
        _, pending = await asyncio.wait(
            {asyncio.create_task(hello_event.wait()), asyncio.create_task(closed_event.wait())},
            timeout=5.0, return_when=asyncio.FIRST_COMPLETED,
        )
        for p in pending:
            p.cancel()
        if not hello_event.is_set():
            stats.auth_failures += 1
            return
        stats.authenticated += 1
        handshake_marked = True
        barrier.mark()
        await barrier.ready_event.wait()
        stop_at = barrier.deadline[0]
        if target.conversation_id and interval_secs > 0:
            initial_delay = (idx / max(1, barrier.total)) * interval_secs
            next_send = time.monotonic() + initial_delay
            await sleep_until_closed(closed_event, min(initial_delay, max(0.0, stop_at - time.monotonic())))
            while time.monotonic() < stop_at and not closed_event.is_set():
                now = time.monotonic()
                if now + 1e-4 < next_send:
                    await sleep_until_closed(closed_event, min(next_send - now, max(0.0, stop_at - now)))
                    continue
                corr_id += 1
                msg_req = encode_send_message_request(target.conversation_id, str(uuid.uuid4()), f"load-test-{idx}-{corr_id}")
                pending_acks[corr_id] = time.perf_counter()
                await send_ws_frame(writer, write_lock, build_ws_frame(0x2, encode_wire_envelope(corr_id, int(time.time() * 1000), 24, msg_req)))
                stats.frames_sent += 1
                next_send += interval_secs
                now = time.monotonic()
                await sleep_until_closed(closed_event, min(max(0.0, next_send - now), max(0.0, stop_at - now)))
        else:
            await sleep_until_closed(closed_event, max(0.0, stop_at - time.monotonic()))
        drain_deadline = time.monotonic() + 1.0
        while pending_acks and time.monotonic() < drain_deadline and not closed_event.is_set():
            await asyncio.sleep(0.02)
    except Exception as exc:
        stats.send_failures += 1
        stats.record_error(f"worker error: {exc}")
    finally:
        if not handshake_marked:
            barrier.mark()
        closing_local[0] = True
        reader_task.cancel()
        try:
            await asyncio.wait_for(send_ws_frame(writer, write_lock, build_ws_frame(0x8, struct.pack("!H", 1000))), timeout=0.5)
        except Exception:
            pass
        writer.close()
        try:
            await asyncio.wait_for(writer.wait_closed(), timeout=0.5)
        except Exception:
            pass


def load_targets(args: argparse.Namespace) -> list[TokenTarget]:
    if args.tokens_file:
        return load_tokens_jsonl(args.tokens_file, default_conv_id=args.conversation_id or "", require_user_id=False)
    if args.jwt:
        dev = args.device_id or str(decode_jwt_claims(args.jwt).get("did", ""))
        if not dev:
            raise ValueError("--device-id is required when JWT has no 'did' claim")
        return [TokenTarget(jwt=args.jwt, device_id=dev, conversation_id=args.conversation_id or "")]
    return []


async def run_load(args: argparse.Namespace) -> int:
    targets = load_targets(args)
    if not targets and not args.unauth_probe:
        print("[error] --tokens-file or --jwt is required (pass --unauth-probe explicitly for legacy probe)", file=sys.stderr)
        return 1
    if targets and args.rate > 0 and any(not t.conversation_id for t in targets):
        print("[error] conversation_id is required when --rate > 0 in authenticated mode", file=sys.stderr)
        return 1
    print(f"[healthz] OK in {check_http_health(args.http_url, args.insecure):.2f} ms")
    parsed = urllib.parse.urlparse(args.ws_url)
    ssl_ctx = build_ssl_context(parsed.scheme, args.insecure)
    stats, interval, tasks = Stats(), ((args.connections / args.rate) if args.rate > 0 else 0.0), []
    barrier = LoadBarrier(args.connections, args.duration, deadline=[time.monotonic() + args.duration + 12.0])
    for i in range(args.connections):
        target = None if args.unauth_probe else targets[i % len(targets)]
        tasks.append(asyncio.create_task(worker_client(i, parsed, ssl_ctx, target, interval, stats, barrier, args.unauth_probe)))
        if (i + 1) % 100 == 0:
            await asyncio.sleep(0.05)
    try:
        await asyncio.wait_for(barrier.ready_event.wait(), timeout=0.0 if args.connections <= 0 else 12.0)
    except asyncio.TimeoutError:
        barrier.force_release()
    await asyncio.gather(*tasks)
    p50, p95, p99, rmax = latency_summary(stats.rtt_ms_samples)
    print(
        f"[summary] target={args.connections} connected={stats.connected} authenticated={stats.authenticated} "
        f"connect_failures={stats.connect_failures} auth_failures={stats.auth_failures} frames_sent={stats.frames_sent} "
        f"acks_received={stats.acks_received} send_failures={stats.send_failures} error_frames={stats.error_frames} "
        f"close_1008={stats.close_1008} early_closes={stats.early_closes} rtt_ms(p50={p50:.2f}, p95={p95:.2f}, p99={p99:.2f}, max={rmax:.2f})"
    )
    for err in stats.errors:
        print(f"[error-sample] {err}", file=sys.stderr)
    if args.unauth_probe:
        return 0 if stats.connect_failures == 0 else 1
    ok = (
        stats.connect_failures == 0 and stats.auth_failures == 0 and stats.send_failures == 0
        and stats.error_frames == 0 and stats.close_1008 == 0 and stats.early_closes == 0
        and stats.authenticated == args.connections
    )
    return 0 if ok else 1


def main() -> int:
    p = argparse.ArgumentParser(description="VPS 2 GB authenticated WS & HTTP load harness")
    p.add_argument("--http-url", default="http://127.0.0.1:8080")
    p.add_argument("--ws-url", default="ws://127.0.0.1:8080/v1/ws")
    p.add_argument("--tokens-file", help="JSONL file with {jwt, device_id, conversation_id}")
    p.add_argument("--jwt", help="Single Ed25519 access token for authenticated load")
    p.add_argument("--device-id", help="Device UUID (optional if JWT contains 'did' claim)")
    p.add_argument("--conversation-id", help="Default conversation UUID for SendMessageRequest")
    p.add_argument("--connections", type=int, default=2000)
    p.add_argument("--rate", type=float, default=150.0, help="Aggregate SendMessageRequest/sec")
    p.add_argument("--duration", type=float, default=30.0, help="Test duration in seconds")
    p.add_argument("--insecure", action="store_true", help="Allow self-signed TLS certs")
    p.add_argument("--unauth-probe", action="store_true", help="Explicit unauthenticated probe fallback")
    return asyncio.run(run_load(p.parse_args()))


if __name__ == "__main__":
    raise SystemExit(main())
