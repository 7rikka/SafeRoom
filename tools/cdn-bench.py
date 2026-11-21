#!/usr/bin/env python3
"""按 IP 实测 cdn.steamusercontent.com 的下载吞吐。

和 App 里 `download_agent_at` 一样的连接方式：TCP 直连指定 IP，
TLS 的 SNI / 证书校验仍用域名，HTTP/1.1 + Range。
每次测量都是新连接，避免连接复用把握手成本摊掉。
"""
import json
import os
import random
import socket
import ssl
import statistics as st
import time
from concurrent.futures import ThreadPoolExecutor

HOST = "cdn.steamusercontent.com"
PATH = "/ugc/36688218925599031/98BB91B055DAE2BB04F92C627E3DB1A625B0E780/"
UA = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) SafeRoom/1.0.1"

BYTES = 3 * 1024 * 1024
ROUNDS = 3
TIMEOUT = 12.0

NODES = [
    ("88.221.83.25", "alidns", "比利时", 437),
    ("88.221.83.51", "alidns", "比利时", 458),
    ("72.247.153.152", "360", "德国", 488),
    ("104.116.243.121", "alidns·北京", "中国台湾", 522),
    ("72.247.153.162", "360", "德国", 542),
    ("184.26.127.27", "系统 DNS", "中国台湾", 628),
    ("184.26.127.35", "系统 DNS", "中国台湾", 656),
    ("23.214.168.119", "alidns·成都", "日本", 753),
    ("23.214.168.121", "alidns·成都", "日本", 785),
    ("23.61.251.94", "alidns·广州", "美国", 831),
    ("23.61.251.80", "alidns·广州", "美国", 869),
    ("23.33.126.136", "doh.pub", "中国香港", 1201),
]

ctx = ssl.create_default_context()
ctx.check_hostname = True
ctx.verify_mode = ssl.CERT_REQUIRED


def measure(ip, nbytes=BYTES, offset=0, timeout=TIMEOUT):
    """返回一次测量的分项耗时与吞吐；失败抛异常（带阶段名）。"""
    out = {
        "ip": ip,
        "offset": offset,
        "bytes": nbytes,
        "tcp_ms": None,
        "tls_ms": None,
        "ttfb_ms": None,
        "total_ms": None,
        "steady_bps": None,
        "overall_bps": None,
        "status": None,
        "error": None,
    }
    t0 = time.perf_counter()
    try:
        sock = socket.create_connection((ip, 443), timeout=timeout)
    except Exception as e:  # noqa: BLE001
        out["error"] = f"tcp: {e}"
        return out
    t1 = time.perf_counter()
    out["tcp_ms"] = (t1 - t0) * 1000
    try:
        sock = ctx.wrap_socket(sock, server_hostname=HOST)
    except Exception as e:  # noqa: BLE001
        out["error"] = f"tls: {e}"
        sock.close()
        return out
    t2 = time.perf_counter()
    out["tls_ms"] = (t2 - t1) * 1000
    req = (
        f"GET {PATH} HTTP/1.1\r\nHost: {HOST}\r\nUser-Agent: {UA}\r\n"
        f"Range: bytes={offset}-{offset + nbytes - 1}\r\n"
        "Accept: */*\r\nConnection: close\r\n\r\n"
    )
    try:
        sock.settimeout(timeout)
        sock.sendall(req.encode())
        buf = b""
        while b"\r\n\r\n" not in buf:
            chunk = sock.recv(65536)
            if not chunk:
                raise RuntimeError("连接在响应头之前关闭")
            buf += chunk
        head, rest = buf.split(b"\r\n\r\n", 1)
        t3 = time.perf_counter()
        out["ttfb_ms"] = (t3 - t2) * 1000
        text = head.decode("latin-1")
        out["status"] = int(text.split(" ")[1])
        body = len(rest)
        need = nbytes - body
        while body < nbytes:
            chunk = sock.recv(min(262144, max(need, 1)))
            if not chunk:
                break
            body += len(chunk)
            need = nbytes - body
        t4 = time.perf_counter()
        out["total_ms"] = (t4 - t0) * 1000
        out["recv_bytes"] = body
        out["steady_bps"] = body / max(t4 - t3, 1e-6)
        out["overall_bps"] = body / max(t4 - t0, 1e-6)
        if body < nbytes * 0.95:
            out["error"] = f"短读 {body}/{nbytes}"
    except Exception as e:  # noqa: BLE001
        out["error"] = f"io: {e}"
    finally:
        try:
            sock.close()
        except Exception:  # noqa: BLE001
            pass
    return out


def dns_baseline():
    t = time.perf_counter()
    infos = socket.getaddrinfo(HOST, 443, socket.AF_INET, socket.SOCK_STREAM)
    ms = (time.perf_counter() - t) * 1000
    ips = []
    for info in infos:
        ip = info[4][0]
        if ip not in ips:
            ips.append(ip)
    return ips, ms


def main():
    ips, dns_ms = dns_baseline()
    print(f"系统 DNS {HOST} -> {ips}  用时 {dns_ms:.0f} ms", flush=True)
    targets = [(ip, src, geo, lat) for ip, src, geo, lat in NODES]
    # 系统 DNS 给的那个 IP 也单独当「基线」测：它恰好也在优选列表里，
    # 正好可以交叉验证「钉 IP 本身开不开销」。
    base_ip = ips[0]
    rows = []
    plan = []
    for r in range(1, ROUNDS + 1):
        order = targets[:]
        random.shuffle(order)
        for ip, src, geo, lat in order:
            plan.append((r, ip, src, geo, lat))

    for r, ip, src, geo, lat in plan:
        res = measure(ip)
        res.update({"round": r, "source": src, "geo": geo, "probe_ms": lat})
        rows.append(res)
        speed = (res["steady_bps"] or 0) / 1024
        print(
            f"R{r} {ip:<15} {geo:<6} tcp={fmt(res['tcp_ms'])} "
            f"tls={fmt(res['tls_ms'])} ttfb={fmt(res['ttfb_ms'])} "
            f"steady={speed:7.0f} KB/s {res['error'] or ''}",
            flush=True,
        )
        time.sleep(0.4)

    # 并发相：4 条连接同时拉不同区段，模拟 App 的四线程分块
    top = sorted(
        {r["ip"] for r in rows},
        key=lambda ip: st.median(
            [x["steady_bps"] or 0 for x in rows if x["ip"] == ip]
        ),
        reverse=True,
    )[:3]
    conc_targets = top + [base_ip]
    conc = []
    seg = 2 * 1024 * 1024
    for r in range(1, 3):
        for ip in conc_targets:
            t = time.perf_counter()
            with ThreadPoolExecutor(max_workers=4) as ex:
                futs = [
                    ex.submit(measure, ip, seg, i * seg, 25.0) for i in range(4)
                ]
                results = [f.result() for f in futs]
            wall = time.perf_counter() - t
            got = sum(x.get("recv_bytes") or 0 for x in results)
            rec = {
                "round": r,
                "ip": ip,
                "wall_s": wall,
                "bytes": got,
                "agg_bps": got / max(wall, 1e-6),
                "per_conn": [x.get("steady_bps") for x in results],
                "errors": [x["error"] for x in results if x["error"]],
            }
            conc.append(rec)
            print(
                f"C{r} {ip:<15} wall={wall:5.1f}s agg={got / max(wall, 1e-6) / 1024:7.0f} KB/s "
                f"errs={len(rec['errors'])}",
                flush=True,
            )

    payload = {
        "host": HOST,
        "path": PATH,
        "measured_at": int(time.time() * 1000),
        "bytes_per_sample": BYTES,
        "rounds": ROUNDS,
        "dns_ips": ips,
        "dns_ms": dns_ms,
        "samples": rows,
        "conc": conc,
    }
    out = os.path.join(os.path.dirname(os.path.abspath(__file__)), "cdn-bench.json")
    with open(out, "w", encoding="utf-8") as f:
        json.dump(payload, f, ensure_ascii=False, indent=1)
    print("写入", out, flush=True)


def fmt(v):
    return "-" if v is None else f"{v:6.0f}"


if __name__ == "__main__":
    main()
