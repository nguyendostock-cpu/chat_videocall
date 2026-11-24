#!/usr/bin/env python3
"""Phase 4 Multi-Node Cluster, Singleflight 500->1, E2EE, Geo-Region & Zero-PII Telemetry Load Harness.

Stdlib-only harness reusing `harness_common.py` (`US-043`, `US-044`, `US-045`, `WP-37`).
"""
from __future__ import annotations

import argparse
import asyncio
import json
import sys
import time
import urllib.parse
import uuid
from concurrent.futures import ThreadPoolExecutor
from dataclasses import dataclass, field
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import harness_common as hc


@dataclass
class Phase4Report:
    nodes: list[str]
    dry_run: bool
    health_ms: dict[str, float] = field(default_factory=dict)
    singleflight_requests: int = 0
    singleflight_ok: int = 0
    singleflight_p95_ms: float = 0.0
    singleflight_p99_ms: float = 0.0
    telemetry_batches_sent: int = 0
    telemetry_accepted: int = 0
    telemetry_dropped: int = 0
    telemetry_rejected_pii: bool = False
    regions_discovered: int = 0
    turn_ip_bound: bool = False
    ws_fanout_ms: float = 0.0
    errors: list[str] = field(default_factory=list)

    def passed(self) -> bool:
        if self.dry_run:
            return True
        return (
            not self.errors
            and self.singleflight_ok == self.singleflight_requests
            and self.telemetry_rejected_pii
        )


def parse_args(argv: list[str]) -> argparse.Namespace:
    p = argparse.ArgumentParser(
        description="Phase 4 multi-node cluster, singleflight, E2EE & Zero-PII telemetry load harness"
    )
    p.add_argument(
        "--nodes",
        default="http://127.0.0.1:8080",
        help="Comma-separated gateway HTTP base URLs (e.g. http://127.0.0.1:8080,http://127.0.0.1:8081)",
    )
    p.add_argument("--tokens-file", default="", help="Optional JSONL of pre-registered TokenTarget rows")
    p.add_argument("--conversation-id", default="", help="Optional hot-room conversation UUID")
    p.add_argument("--singleflight-burst", type=int, default=500, help="Concurrent GET /conversations/{id} burst")
    p.add_argument("--telemetry-batches", type=int, default=5, help="Zero-PII telemetry batches to submit")
    p.add_argument("--concurrency", type=int, default=64, help="Worker thread pool concurrency for HTTP bursts")
    p.add_argument("--insecure", action="store_true", help="Skip TLS verification for self-signed dev certs")
    p.add_argument("--dry-run", action="store_true", help="Validate arguments and print plan without network I/O")
    p.add_argument("--report-out", default="", help="Optional path to write JSON report")
    return p.parse_args(argv)


def check_cluster_health(nodes: list[str], insecure: bool, report: Phase4Report) -> None:
    for base in nodes:
        try:
            ms = hc.check_http_health(base, insecure)
            st, body = hc.http_json("GET", f"{base.rstrip('/')}/readyz", None, None, insecure, timeout=5.0)
            if st != 200:
                report.errors.append(f"{base}/readyz returned HTTP {st}: {body}")
            report.health_ms[base] = round(ms, 2)
        except Exception as exc:
            report.errors.append(f"{base} healthcheck failed: {exc}")


def bootstrap_targets(args: argparse.Namespace, primary_node: str) -> list[hc.TokenTarget]:
    if args.tokens_file:
        return hc.load_tokens_jsonl(args.tokens_file, default_conv_id=args.conversation_id)
    targets: list[hc.TokenTarget] = []
    for idx in range(5):
        suffix = uuid.uuid4().hex[:10]
        username = f"p4load_{idx}_{suffix}"
        st, body = hc.http_json(
            "POST",
            f"{primary_node.rstrip('/')}/api/v1/auth/register",
            None,
            {
                "username": username,
                "email": f"{username}@load.test",
                "password": f"Str0ng!Pass_{suffix}",
                "display_name": f"Load {idx}",
                "device_name": "Phase4 Load Harness",
                "platform": "LINUX",
                "app_version": "0.4.0-load",
                "invite_code": None,
            },
            args.insecure,
        )
        if st != 201 or "access_token" not in body:
            raise RuntimeError(f"bootstrap register failed HTTP {st}: {body}")
        targets.append(
            hc.TokenTarget(
                jwt=str(body["access_token"]),
                device_id=str(body["device_id"]),
                user_id=str(body["user"]["id"]),
            )
        )
    return targets


def ensure_hot_room(primary_node: str, targets: list[hc.TokenTarget], conv_id: str, insecure: bool) -> str:
    if conv_id:
        return conv_id
    others = [t.user_id for t in targets[1:] if t.user_id]
    st, body = hc.http_json(
        "POST",
        f"{primary_node.rstrip('/')}/api/v1/conversations",
        targets[0].jwt,
        {"conv_type": "GROUP", "title": "Phase4 Singleflight Hot Room", "member_user_ids": others},
        insecure,
    )
    if st not in (200, 201) or "id" not in body:
        raise RuntimeError(f"create hot room failed HTTP {st}: {body}")
    return str(body["id"])


def run_singleflight_burst(
    nodes: list[str],
    targets: list[hc.TokenTarget],
    conv_id: str,
    burst_count: int,
    concurrency: int,
    insecure: bool,
    report: Phase4Report,
) -> None:
    report.singleflight_requests = burst_count
    samples: list[float] = []

    def _one_get(idx: int) -> tuple[int, float]:
        node = nodes[idx % len(nodes)].rstrip("/")
        actor = targets[idx % len(targets)]
        t0 = time.perf_counter()
        st, _ = hc.http_json("GET", f"{node}/api/v1/conversations/{conv_id}", actor.jwt, None, insecure)
        return st, (time.perf_counter() - t0) * 1000.0

    with ThreadPoolExecutor(max_workers=max(1, min(concurrency, burst_count))) as pool:
        for st, ms in pool.map(_one_get, range(burst_count)):
            samples.append(ms)
            if st == 200:
                report.singleflight_ok += 1

    _, p95, p99, _ = hc.latency_summary(samples)
    report.singleflight_p95_ms = round(p95, 2)
    report.singleflight_p99_ms = round(p99, 2)
    if report.singleflight_ok < burst_count:
        report.errors.append(f"singleflight burst had {burst_count - report.singleflight_ok} non-200 responses")


def run_telemetry_and_regions_probe(
    primary_node: str,
    actor: hc.TokenTarget,
    batches: int,
    insecure: bool,
    report: Phase4Report,
) -> None:
    base = primary_node.rstrip("/")
    now_ms = int(time.time() * 1000)

    # 1. Verify unknown PII field is strictly rejected with 400
    st_pii, _ = hc.http_json(
        "POST",
        f"{base}/api/v1/telemetry/client-events",
        actor.jwt,
        {
            "schema_version": 1,
            "sample_rate_bps": 1000,
            "platform": "LINUX",
            "app_version": "0.4.0-load",
            "region_hint": "auto",
            "transport_mode": "QUIC",
            "user_id": actor.user_id,
            "events": [{"event_kind": "COLD_START", "recorded_at_ms": now_ms, "cold_start_ms": 250}],
        },
        insecure,
    )
    report.telemetry_rejected_pii = st_pii in (400, 403)
    if not report.telemetry_rejected_pii:
        report.errors.append(f"telemetry PII rejection expected 400/403, got HTTP {st_pii}")

    # 2. Submit valid Zero-PII batches
    for _ in range(batches):
        st, body = hc.http_json(
            "POST",
            f"{base}/api/v1/telemetry/client-events",
            actor.jwt,
            {
                "schema_version": 1,
                "sample_rate_bps": 1000,
                "platform": "LINUX",
                "app_version": "0.4.0-load",
                "region_hint": "ap-southeast",
                "transport_mode": "WSS_FALLBACK",
                "events": [
                    {"event_kind": "COLD_START", "recorded_at_ms": now_ms, "cold_start_ms": 280},
                    {"event_kind": "TRANSPORT_FALLBACK", "recorded_at_ms": now_ms, "quic_fallback_ms": 950},
                ],
            },
            insecure,
        )
        if st == 202:
            report.telemetry_batches_sent += 1
            report.telemetry_accepted += int(body.get("accepted_count", 0))
            report.telemetry_dropped += int(body.get("dropped_count", 0))
        elif st == 403:
            break
        else:
            report.errors.append(f"telemetry ingest failed HTTP {st}: {body}")

    # 3. Probe Geo-Regions & TURN IP-binding metadata
    st_reg, body_reg = hc.http_json("GET", f"{base}/api/v1/calls/regions", actor.jwt, None, insecure)
    if st_reg == 200:
        report.regions_discovered = len(body_reg.get("regions", []))
    st_ice, body_ice = hc.http_json("GET", f"{base}/api/v1/calls/ice-servers", actor.jwt, None, insecure)
    if st_ice == 200:
        report.turn_ip_bound = bool(body_ice.get("turn_client_ip_bound", False))


async def probe_cross_node_ws_fanout(
    nodes: list[str], targets: list[hc.TokenTarget], conv_id: str, insecure: bool
) -> float:
    if len(targets) < 2:
        return 0.0
    ws_urls = [
        urllib.parse.urlparse(n.replace("https://", "wss://").replace("http://", "ws://").rstrip("/") + "/v1/ws")
        for n in (nodes[0], nodes[-1])
    ]
    r_a, w_a = await hc.open_ws(ws_urls[0], hc.build_ssl_context(ws_urls[0].scheme, insecure))
    r_b, w_b = await hc.open_ws(ws_urls[1], hc.build_ssl_context(ws_urls[1].scheme, insecure))
    lock_a, lock_b = asyncio.Lock(), asyncio.Lock()
    try:
        for idx, (writer, lock, reader, actor) in enumerate(
            [(w_a, lock_a, r_a, targets[0]), (w_b, lock_b, r_b, targets[1])]
        ):
            hello = hc.encode_client_hello(actor.jwt, actor.device_id, app_version="0.4.0-load")
            await hc.send_ws_frame(writer, lock, hc.build_ws_frame(2, hc.encode_envelope(idx + 1, 1, hello)))
            frame = await asyncio.wait_for(hc.read_ws_frame(reader), timeout=5.0)
            if not frame or frame[1] != 2:
                raise RuntimeError("WS ClientHello failed during cross-node probe")

        t0 = time.perf_counter()
        msg_body = hc.encode_send_message_request(conv_id, str(uuid.uuid4()), "phase4-cluster-ping")
        await hc.send_ws_frame(w_a, lock_a, hc.build_ws_frame(2, hc.encode_envelope(10, 24, msg_body)))
        deadline = time.monotonic() + 5.0
        while time.monotonic() < deadline:
            frame = await asyncio.wait_for(hc.read_ws_frame(r_b), timeout=max(0.1, deadline - time.monotonic()))
            if not frame:
                break
            if frame[1] == 2:
                _, body_field, _ = hc.decode_envelope(frame[2])
                if body_field == 26:  # MessageDeliver
                    return round((time.perf_counter() - t0) * 1000.0, 2)
        raise RuntimeError("timed out waiting for cross-node MessageDelivered")
    finally:
        w_a.close()
        w_b.close()


def main(argv: list[str]) -> int:
    args = parse_args(argv)
    nodes = [n.strip() for n in args.nodes.split(",") if n.strip()]
    if not nodes:
        print("error: --nodes must specify at least one gateway URL", file=sys.stderr)
        return 2

    report = Phase4Report(nodes=nodes, dry_run=args.dry_run)
    if args.dry_run:
        summary = {"plan": report.__dict__, "passed": True}
        print(json.dumps(summary, indent=2))
        return 0

    check_cluster_health(nodes, args.insecure, report)
    if not report.errors:
        try:
            targets = bootstrap_targets(args, nodes[0])
            conv_id = ensure_hot_room(nodes[0], targets, args.conversation_id, args.insecure)
            run_singleflight_burst(
                nodes, targets, conv_id, args.singleflight_burst, args.concurrency, args.insecure, report
            )
            run_telemetry_and_regions_probe(nodes[0], targets[0], args.telemetry_batches, args.insecure, report)
            report.ws_fanout_ms = asyncio.run(probe_cross_node_ws_fanout(nodes, targets, conv_id, args.insecure))
        except Exception as exc:
            report.errors.append(str(exc) or type(exc).__name__)

    payload = {**report.__dict__, "passed": report.passed()}
    rendered = json.dumps(payload, indent=2)
    print(rendered)
    if args.report_out:
        Path(args.report_out).write_text(rendered + "\n", encoding="utf-8", newline="\n")
    return 0 if report.passed() else 1


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
