#!/usr/bin/env python3
"""Phase 3 VPS 4 GB mixed load harness (stdlib only, <= 320 lines, WP-28f).

Target: 5,000 WS + 150-300 msg/s + 30-50 P2P + 5-10 SFU rooms (3-16 peers) with UDP RTP/SRTP.
Budgets: Cluster Peak RSS <= 3,000 MB, SFU JOIN P95 <= 2.0 s, CPU/core <= 70%, 0% PII in logs.
"""
from __future__ import annotations

import argparse, asyncio, json, os, socket, ssl, struct, time, urllib.parse, uuid
from dataclasses import dataclass, field

from harness_common import (
    TokenTarget, build_ssl_context, build_ws_frame, decode_envelope,
    encode_client_hello, encode_envelope, encode_field_bytes, encode_field_varint,
    encode_send_message_request, http_json, iter_fields, load_tokens_jsonl,
    open_ws, read_ws_frame, sample_pid_rss_mb, scan_logs_for_pii, send_ws_frame,
)


def dec_sfu_resp(raw: bytes) -> dict:
    for fno, wt, val in iter_fields(raw):
        if fno == 3 and wt == 2 and val:
            return json.loads(bytes(val).decode("utf-8"))
    return {}


def build_srtp_packet(ssrc: int, seq: int, payload: bytes) -> bytes:
    hdr = struct.pack(">BBHII", 0x91, 0xE0, seq & 0xFFFF, (seq * 960) & 0xFFFFFFFF, ssrc & 0xFFFFFFFF)
    csrc_ext = struct.pack(">IHH", 0x10203040, 0xBEDE, 2) + bytes([0x10, 0x90, 0x20, 0x22, 0, 0, 0, 0])
    return hdr + csrc_ext + payload


class WsClient:
    def __init__(self, rec: TokenTarget):
        self.user_id, self.device_id = rec.user_id, rec.device_id
        self.conv_id, self.token = rec.conversation_id, rec.jwt
        self.reader: asyncio.StreamReader | None = None
        self.writer: asyncio.StreamWriter | None = None
        self.pending: dict[int, asyncio.Future] = {}
        self.corr, self._rx_task, self._lock = 1, None, asyncio.Lock()

    async def connect(self, parsed: urllib.parse.ParseResult, ssl_ctx: ssl.SSLContext | None) -> None:
        self.reader, self.writer = await open_ws(parsed, ssl_ctx)
        hello = encode_client_hello(self.token, self.device_id, app_version="0.3.0")
        await self.send_raw(encode_envelope(1, 1, hello))
        while True:
            fr = await read_ws_frame(self.reader)
            if fr is None:
                raise RuntimeError("WS closed during ServerHello handshake")
            _, op, data = fr
            if op == 2 and decode_envelope(data)[1] == 2:
                break
        self._rx_task = asyncio.create_task(self._pump())

    async def _pump(self) -> None:
        try:
            assert self.reader is not None
            while (fr := await read_ws_frame(self.reader)) is not None:
                _, op, data = fr
                if op == 8:
                    break
                if op == 9:
                    await self.send_frame(10, data)
                elif op == 2:
                    corr, bfno, body = decode_envelope(data)
                    fut = self.pending.pop(corr, None)
                    if fut and not fut.done():
                        fut.set_result((bfno, body))
        except Exception:
            pass

    async def send_frame(self, opcode: int, payload: bytes) -> None:
        if self.writer:
            await send_ws_frame(self.writer, self._lock, build_ws_frame(opcode, payload))

    async def send_raw(self, payload: bytes) -> None:
        await self.send_frame(2, payload)

    async def rpc(self, body_fno: int, body: bytes, timeout: float = 5.0) -> tuple[int | None, bytes]:
        self.corr += 1
        c, fut = self.corr, asyncio.get_running_loop().create_future()
        self.pending[c] = fut
        await self.send_raw(encode_envelope(c, body_fno, body))
        return await asyncio.wait_for(fut, timeout=timeout)

    async def sfu_ctrl(self, room_id: str, action: str, join_tok: str = "", params: dict | None = None) -> dict:
        body_json = {"call_join_token": join_tok} if action == "JOIN" and params is None else (params or {})
        jp = json.dumps(body_json).encode("utf-8")
        msg = b"".join([encode_field_bytes(1, room_id), encode_field_bytes(2, action), encode_field_bytes(3, join_tok), encode_field_bytes(4, jp)])
        bfno, bbytes = await self.rpc(64, msg)
        if bfno == 5:
            raise RuntimeError(f"SFU ErrorFrame on {action}")
        return dec_sfu_resp(bbytes)

    async def close(self) -> None:
        if self._rx_task:
            self._rx_task.cancel()
        if self.writer:
            try:
                self.writer.close()
            except Exception:
                pass


@dataclass
class Metrics:
    ws_connected: int = 0
    msgs_sent: int = 0
    p2p_started: int = 0
    sfu_join_ms: list[float] = field(default_factory=list)
    udp_sent: int = 0
    udp_recv: int = 0
    errors: int = 0
    peak_rss_mb: float = 0.0
    peak_cpu_pct: float = 0.0


def post_sfu_token(http_url: str, token: str, call_id: str, conv_id: str, insecure: bool) -> tuple[str, str]:
    url = f"{http_url.rstrip('/')}/api/v1/calls/{call_id}/sfu-token"
    payload = {"conversation_id": conv_id, "can_publish": True, "can_screen_share": False, "ttl_secs": 300}
    st, data = http_json("POST", url, token, payload, insecure, timeout=10.0)
    if st != 200:
        raise RuntimeError(f"sfu-token {st}: {data}")
    return data["room_id"], data["call_join_token"]


def bind_udp() -> socket.socket:
    s = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    s.setblocking(False)
    s.bind(("127.0.0.1", 0))
    return s


async def run_sfu_room(room_idx: int, peers: list[WsClient], args: argparse.Namespace, m: Metrics) -> None:
    call_id, conv_id, pub = f"load-sfu-{room_idx}-{uuid.uuid4().hex[:8]}", peers[0].conv_id, peers[0]
    try:
        room_id, pub_tok = await asyncio.to_thread(post_sfu_token, args.http_url, pub.token, call_id, conv_id, args.insecure)
        t0 = time.perf_counter()
        await pub.sfu_ctrl(room_id, "JOIN", pub_tok)
        m.sfu_join_ms.append((time.perf_counter() - t0) * 1000.0)
        pub_sock = bind_udp()
        tr_p = await pub.sfu_ctrl(room_id, "CREATE_TRANSPORT", "", {"direction": "send"})
        sfu_addr = (tr_p["local_ip"], int(tr_p["local_port"]))
        await pub.sfu_ctrl(room_id, "CONNECT_TRANSPORT", "", {"transport_id": tr_p["transport_id"], "remote_ip": "127.0.0.1", "remote_port": pub_sock.getsockname()[1]})
        prod_id = (await pub.sfu_ctrl(room_id, "PRODUCE", "", {"transport_id": tr_p["transport_id"], "kind": "video", "ssrc": 0x5000 + room_idx}))["producer_id"]
        sub_socks = []
        for sub in peers[1:]:
            _, sub_tok = await asyncio.to_thread(post_sfu_token, args.http_url, sub.token, call_id, conv_id, args.insecure)
            ts = time.perf_counter()
            await sub.sfu_ctrl(room_id, "JOIN", sub_tok)
            m.sfu_join_ms.append((time.perf_counter() - ts) * 1000.0)
            ss = bind_udp()
            tr_s = await sub.sfu_ctrl(room_id, "CREATE_TRANSPORT", "", {"direction": "recv"})
            await sub.sfu_ctrl(room_id, "CONNECT_TRANSPORT", "", {"transport_id": tr_s["transport_id"], "remote_ip": "127.0.0.1", "remote_port": ss.getsockname()[1]})
            await sub.sfu_ctrl(room_id, "CONSUME", "", {"transport_id": tr_s["transport_id"], "producer_id": prod_id})
            sub_socks.append(ss)
        deadline, seq = time.monotonic() + min(args.duration, 15.0), 1
        while time.monotonic() < deadline:
            pub_sock.sendto(build_srtp_packet(0x5000 + room_idx, seq, b"LOAD_SRTP_FRAME"), sfu_addr)
            m.udp_sent += 1
            seq += 1
            await asyncio.sleep(0.05)
            for ss in sub_socks:
                while True:
                    try:
                        ss.recvfrom(2048)
                        m.udp_recv += 1
                    except BlockingIOError:
                        break
        pub_sock.close()
        for ss in sub_socks:
            ss.close()
    except Exception:
        m.errors += 1


async def run_load(args: argparse.Namespace) -> int:
    records = load_tokens_jsonl(args.tokens_file, require_user_id=True)
    clients = [WsClient(records[i % len(records)]) for i in range(args.connections)]
    parsed = urllib.parse.urlparse(args.ws_url)
    ssl_ctx = build_ssl_context(parsed.scheme, args.insecure)
    sem, m = asyncio.Semaphore(128), Metrics()

    async def connect_one(c: WsClient) -> None:
        async with sem:
            try:
                await c.connect(parsed, ssl_ctx)
                m.ws_connected += 1
            except Exception:
                m.errors += 1

    await asyncio.gather(*(connect_one(c) for c in clients))
    live = [c for c in clients if c.writer is not None]

    async def msg_pump() -> None:
        interval, end, i = 1.0 / max(args.rate, 1.0), time.monotonic() + args.duration, 0
        while time.monotonic() < end and live:
            c = live[i % len(live)]
            i += 1
            msg = encode_send_message_request(c.conv_id, str(uuid.uuid4()), "load ping")
            asyncio.create_task(c.send_raw(encode_envelope(9000 + i, 24, msg)))
            m.msgs_sent += 1
            await asyncio.sleep(interval)

    async def p2p_pump() -> None:
        for i in range(min(args.p2p_calls, len(live) // 2)):
            c, cid = live[i * 2], f"p2p-{i}-{uuid.uuid4().hex[:6]}"
            inv = b"".join([encode_field_bytes(1, cid), encode_field_bytes(2, c.conv_id), encode_field_varint(5, 2), encode_field_bytes(6, "v=0")])
            await c.send_raw(encode_envelope(500 + i, 50, inv))
            m.p2p_started += 1

    by_conv: dict[str, list[WsClient]] = {}
    for c in live:
        by_conv.setdefault(c.conv_id, []).append(c)
    groups = [g for g in by_conv.values() if len(g) >= args.sfu_peers_min]
    sfu_tasks = [asyncio.create_task(run_sfu_room(r, groups[r][: args.sfu_peers_max], args, m)) for r in range(min(args.sfu_rooms, len(groups)))]

    async def resource_sampler() -> None:
        t0, c0, end = time.monotonic(), os.times(), time.monotonic() + args.duration
        while time.monotonic() < end:
            m.peak_rss_mb = max(m.peak_rss_mb, sum(sample_pid_rss_mb(p) for p in args.pids))
            t1, c1 = time.monotonic(), os.times()
            cpu = ((c1.user - c0.user + c1.system - c0.system) / (max(t1 - t0, 0.1) * max(os.cpu_count() or 1, 1))) * 100.0
            m.peak_cpu_pct, t0, c0 = max(m.peak_cpu_pct, cpu), t1, c1
            await asyncio.sleep(1.0)

    await asyncio.gather(msg_pump(), p2p_pump(), resource_sampler(), *sfu_tasks)
    await asyncio.gather(*(c.close() for c in live))

    s_lat = sorted(m.sfu_join_ms)
    join_p95 = s_lat[int(0.95 * (len(s_lat) - 1))] if s_lat else 0.0
    pii_hits = scan_logs_for_pii(args.log_files)
    report = {
        "ws_connected": m.ws_connected, "msgs_sent": m.msgs_sent, "p2p_started": m.p2p_started,
        "sfu_joins": len(s_lat), "sfu_join_p95_ms": round(join_p95, 2), "udp_packets_sent": m.udp_sent,
        "udp_packets_received": m.udp_recv, "cluster_peak_rss_mb": round(m.peak_rss_mb, 2),
        "cpu_core_pct": round(m.peak_cpu_pct, 2), "pii_leak_count": len(pii_hits), "errors": m.errors,
    }
    print(json.dumps(report, indent=2))
    budget_ok = m.peak_rss_mb <= args.max_rss_mb and join_p95 <= args.max_join_p95_ms and m.peak_cpu_pct <= args.max_cpu_pct and not pii_hits
    return 1 if (args.require_budgets and not budget_ok) else 0


def parse_args() -> argparse.Namespace:
    p = argparse.ArgumentParser(description="Phase 3 VPS 4 GB SFU+WS+P2P mixed load harness")
    for flg, df, kw in [
        ("--http-url", "http://127.0.0.1:8080", {}), ("--ws-url", "ws://127.0.0.1:8080/v1/ws", {}),
        ("--connections", 5000, {"type": int}), ("--rate", 200.0, {"type": float}),
        ("--p2p-calls", 40, {"type": int}), ("--sfu-rooms", 8, {"type": int}),
        ("--sfu-peers-min", 3, {"type": int}), ("--sfu-peers-max", 16, {"type": int}),
        ("--duration", 30.0, {"type": float}), ("--max-rss-mb", 3000.0, {"type": float}),
        ("--max-join-p95-ms", 2000.0, {"type": float}), ("--max-cpu-pct", 70.0, {"type": float}),
    ]:
        p.add_argument(flg, default=df, **kw)
    p.add_argument("--tokens-file", required=True)
    p.add_argument("--pids", type=int, nargs="*", default=[])
    p.add_argument("--log-files", nargs="*", default=[])
    p.add_argument("--require-budgets", action="store_true")
    p.add_argument("--insecure", action="store_true")
    return p.parse_args()


if __name__ == "__main__":
    raise SystemExit(asyncio.run(run_load(parse_args())))
