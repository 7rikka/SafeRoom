#!/usr/bin/env python3
"""把 cdn-bench.json 渲染成 HTML 测速报告（内联 SVG，无外部依赖）。"""
import json
import statistics as st
from pathlib import Path

HERE = Path(__file__).resolve().parent
DATA = json.loads((HERE / "cdn-bench.json").read_text(encoding="utf-8"))
MIXED = DATA["mixed"]
OUT = HERE.parent / "report" / "优选IP测速-2026-11-21.html"

RED, GRAY, GREEN = "#d64545", "#8b94a3", "#2f8f5b"
INK, MUTED, LINE, GRID = "#1f2430", "#8b94a3", "#e6eaf1", "#eef1f6"
FONT = "Microsoft YaHei,PingFang SC,Hiragino Sans GB,Segoe UI,sans-serif"

rows = DATA["samples"]
by = {}
for r in rows:
    by.setdefault(r["ip"], []).append(r)
base_vals = [x["steady_bps"] for x in rows if x["ip"].startswith("184.26.127")]
BASE = st.median(base_vals)


def med(ip, key):
    v = [x[key] for x in by[ip] if x[key] is not None]
    return st.median(v) if v else 0.0


nodes = []
for ip, v in by.items():
    s = [x["steady_bps"] for x in v if x["steady_bps"]]
    o = [x["overall_bps"] for x in v if x["overall_bps"]]
    nodes.append(
        {
            "ip": ip,
            "geo": v[0]["geo"],
            "source": v[0]["source"],
            "probe": v[0]["probe_ms"],
            "tcp": med(ip, "tcp_ms"),
            "tls": med(ip, "tls_ms"),
            "ttfb": med(ip, "ttfb_ms"),
            "steady": st.median(s),
            "overall": st.median(o),
            "lo": min(s),
            "hi": max(s),
            "ratio": st.median(s) / BASE,
            "samples": s,
        }
    )
nodes.sort(key=lambda n: -n["steady"])
BASE_NODE = next(n for n in nodes if n["ip"] == "184.26.127.27")

conc = {}
for c in DATA["conc"]:
    conc.setdefault(c["ip"], []).append(c["agg_bps"])


def kb(v):
    return v / 1024


def esc(s):
    return str(s).replace("&", "&amp;").replace("<", "&lt;").replace(">", "&gt;")


def color_for(ratio):
    if ratio >= 1.3:
        return RED
    if ratio >= 0.9:
        return GRAY
    return GREEN


# ---------------------------------------------------------------- 图 1 条形
def chart_bars():
    H = 74 + len(nodes) * 38
    w, left, bar_max = 720, 168, 430
    top_v = max(n["steady"] for n in nodes) / 1024
    scale = bar_max / (top_v * 1.08)
    bx = left + BASE / 1024 * scale  # 基线位置
    out = [
        f'<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{H}" viewBox="0 0 {w} {H}" font-family="{FONT}">',
        f'<rect width="{w}" height="{H}" fill="#ffffff"/>',
        f'<text x="{left}" y="24" font-size="12.5" fill="{INK}" font-weight="600">单连接稳态吞吐（3 MB / 次，3 轮中位数）</text>',
        f'<text x="{left}" y="44" font-size="10.5" fill="{MUTED}">KB/s　·　虚线 = 系统 DNS 基线 {kb(BASE):.0f} KB/s</text>',
        f'<text x="{w - 12}" y="24" font-size="10" fill="{MUTED}" text-anchor="end"><tspan fill="{RED}">红</tspan> 更快　<tspan fill="{GRAY}">灰</tspan> 持平　<tspan fill="{GREEN}">绿</tspan> 更慢</text>',
        f'<line x1="{bx:.1f}" y1="54" x2="{bx:.1f}" y2="{H - 14}" stroke="{MUTED}" stroke-width="1" stroke-dasharray="3 3"/>',

    ]
    for x in range(0, int(top_v * 1.08) + 200, 500):
        px = left + x * scale
        out.append(f'<line x1="{px:.1f}" y1="54" x2="{px:.1f}" y2="{H - 14}" stroke="{GRID}"/>')
        out.append(
            f'<text x="{px:.1f}" y="{H - 2}" font-size="9.5" fill="{MUTED}" text-anchor="middle">{x}</text>'
        )
    for i, n in enumerate(nodes):
        y = 62 + i * 38
        bw = n["steady"] / 1024 * scale
        c = color_for(n["ratio"])
        out.append(
            f'<text x="{left - 10}" y="{y + 17}" font-size="11" fill="{INK}" text-anchor="end">{n["ip"]} · {esc(n["geo"])}</text>'
        )
        out.append(
            f'<rect x="{left}" y="{y}" width="{bw:.1f}" height="22" rx="3" fill="{c}" fill-opacity=".85"/>'
        )
        out.append(
            f'<text x="{left + bw + 7:.1f}" y="{y + 15}" font-size="10.5" fill="{INK}" font-weight="600">{kb(n["steady"]):.0f}'
            f'<tspan fill="{MUTED}" font-weight="400"> · {n["ratio"]:.2f}×</tspan></text>'
        )
    out.append("</svg>")
    return "".join(out)


# ---------------------------------------------------------------- 图 2 波动
def chart_range():
    H = 74 + len(nodes) * 30
    w, left, plot = 720, 168, 420
    top_v = max(n["hi"] for n in nodes) / 1024 * 1.05
    scale = plot / top_v
    out = [
        f'<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{H}" viewBox="0 0 {w} {H}" font-family="{FONT}">',
        f'<rect width="{w}" height="{H}" fill="#ffffff"/>',
        f'<text x="{left}" y="24" font-size="12.5" fill="{INK}" font-weight="600">三轮样本的波动范围</text>',
        f'<text x="{left}" y="44" font-size="10.5" fill="{MUTED}">横线 = 最低–最高，圆点 = 中位数</text>',
    ]
    for x in range(0, int(top_v) + 500, 500):
        px = left + x * scale
        out.append(f'<line x1="{px:.1f}" y1="54" x2="{px:.1f}" y2="{H - 14}" stroke="{GRID}"/>')
        out.append(
            f'<text x="{px:.1f}" y="{H - 2}" font-size="9.5" fill="{MUTED}" text-anchor="middle">{x}</text>'
        )
    for i, n in enumerate(nodes):
        y = 64 + i * 30
        c = color_for(n["ratio"])
        out.append(
            f'<text x="{left - 10}" y="{y + 8}" font-size="10.5" fill="{INK}" text-anchor="end">{n["ip"]}</text>'
        )
        x1, x2 = left + kb(n["lo"]) * scale, left + kb(n["hi"]) * scale
        xm = left + kb(n["steady"]) * scale
        out.append(
            f'<line x1="{x1:.1f}" y1="{y + 4}" x2="{x2:.1f}" y2="{y + 4}" stroke="{c}" stroke-opacity=".45" stroke-width="3" stroke-linecap="round"/>'
        )
        out.append(f'<circle cx="{xm:.1f}" cy="{y + 4}" r="3.6" fill="{c}"/>')
    out.append("</svg>")
    return "".join(out)


# ---------------------------------------------------------------- 图 3 散点
def chart_scatter():
    w, h = 720, 340
    left, right, top, bottom = 62, 700, 34, 282
    xs = [n["probe"] for n in nodes]
    ys = [kb(n["steady"]) for n in nodes]
    x0, x1 = 300, 1300
    y0, y1 = 0, 2800

    def px(v):
        return left + (v - x0) / (x1 - x0) * (right - left)

    def py(v):
        return bottom - (v - y0) / (y1 - y0) * (bottom - top)

    out = [
        f'<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}" viewBox="0 0 {w} {h}" font-family="{FONT}">',
        f'<rect width="{w}" height="{h}" fill="#ffffff"/>',
        f'<text x="{left}" y="22" font-size="12.5" fill="{INK}" font-weight="600">优选用的「延迟」能预测吞吐吗</text>',
        f'<text x="{left}" y="{h - 10}" font-size="10.5" fill="{MUTED}">横轴：候选测速延迟（ms，越小越靠前）　纵轴：单连接稳态吞吐（KB/s）　点旁标签为 IP 末两段</text>',
    ]
    for v in range(y0, 3000, 500):
        out.append(f'<line x1="{left}" y1="{py(v):.1f}" x2="{right}" y2="{py(v):.1f}" stroke="{GRID}"/>')
        out.append(
            f'<text x="{left - 8}" y="{py(v) + 3.5:.1f}" font-size="9.5" fill="{MUTED}" text-anchor="end">{v}</text>'
        )
    for v in range(x0, x1 + 1, 200):
        out.append(
            f'<text x="{px(v):.1f}" y="{bottom + 16}" font-size="9.5" fill="{MUTED}" text-anchor="middle">{v}</text>'
        )
    # 分界线：1.3× 基线
    out.append(
        f'<line x1="{left}" y1="{py(kb(BASE) * 1.3):.1f}" x2="{right}" y2="{py(kb(BASE) * 1.3):.1f}" stroke="{RED}" stroke-opacity=".5" stroke-dasharray="4 4"/>'
    )
    out.append(
        f'<text x="{right - 4}" y="{py(kb(BASE) * 1.3) - 6:.1f}" font-size="9.5" fill="{RED}" text-anchor="end">1.3× 基线</text>'
    )
    out.append(
        f'<line x1="{left}" y1="{py(kb(BASE)):.1f}" x2="{right}" y2="{py(kb(BASE)):.1f}" stroke="{MUTED}" stroke-dasharray="3 3"/>'
    )
    # 标签位置手工排：12 个点里有几组靠得极近（.51/.162、.152、.27/.35、.94/.80、.119/.121）
    place = {
        "88.221.83.25": (9, -6, "start"),
        "88.221.83.51": (9, 13, "start"),
        "72.247.153.162": (9, -6, "start"),
        "72.247.153.152": (-9, 13, "end"),
        "184.26.127.35": (9, -6, "start"),
        "184.26.127.27": (-9, -6, "end"),
        "23.61.251.94": (-9, -2, "end"),
        "23.61.251.80": (9, -2, "start"),
        "23.33.126.136": (-9, -2, "end"),
        "104.116.243.121": (9, 5, "start"),
        "23.214.168.119": (-9, 2, "end"),
        "23.214.168.121": (9, -8, "start"),
    }
    for n in nodes:
        c = color_for(n["ratio"])
        x, y = px(n["probe"]), py(kb(n["steady"]))
        out.append(f'<circle cx="{x:.1f}" cy="{y:.1f}" r="4.6" fill="{c}" fill-opacity=".85"/>')
        dx, dy, anchor = place[n["ip"]]
        short = ".".join(n["ip"].split(".")[-2:])
        out.append(
            f'<text x="{x + dx:.1f}" y="{y + dy:.1f}" font-size="9.5" fill="{MUTED}" text-anchor="{anchor}">{short}</text>'
        )
    out.append("</svg>")
    return "".join(out)


# ---------------------------------------------------------------- 图 4 并发
def chart_conc():
    order = ["88.221.83.25", "88.221.83.51", "72.247.153.162", "184.26.127.35"]
    labels = {
        "88.221.83.25": "88.221.83.25 · 比利时",
        "88.221.83.51": "88.221.83.51 · 比利时",
        "72.247.153.162": "72.247.153.162 · 德国",
        "184.26.127.35": "184.26.127.35 · 基线",
    }
    w, h = 720, 268
    left, right, top, bottom = 168, 690, 56, 214
    y0, y1 = 0, 3600

    def py(v):
        return bottom - (v - y0) / (y1 - y0) * (bottom - top)

    out = [
        f'<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}" viewBox="0 0 {w} {h}" font-family="{FONT}">',
        f'<rect width="{w}" height="{h}" fill="#ffffff"/>',
        f'<text x="{left}" y="24" font-size="12.5" fill="{INK}" font-weight="600">四线程并发：总吞吐（4 连接 × 2 MB，两轮）</text>',
        f'<text x="{left}" y="42" font-size="10.5" fill="{MUTED}">柱 = 两轮中位数，白色须线 = 单轮区间</text>',
    ]
    for v in range(0, 4000, 1000):
        out.append(f'<line x1="{left}" y1="{py(v):.1f}" x2="{right}" y2="{py(v):.1f}" stroke="{GRID}"/>')
        out.append(
            f'<text x="{left - 8}" y="{py(v) + 3.5:.1f}" font-size="9.5" fill="{MUTED}" text-anchor="end">{v}</text>'
        )
    slot = (right - left) / len(order)
    for i, ip in enumerate(order):
        vals = conc[ip]
        m = st.median(vals) / 1024
        c = RED if ip.startswith("88") else (GRAY if ip.startswith("72") else GREEN)
        bw = 62
        cx = left + slot * i + slot / 2
        out.append(
            f'<rect x="{cx - bw / 2:.1f}" y="{py(m):.1f}" width="{bw}" height="{bottom - py(m):.1f}" rx="3" fill="{c}" fill-opacity=".82"/>'
        )
        out.append(
            f'<text x="{cx:.1f}" y="{py(max(m, max(vals) / 1024)) - 9:.1f}" font-size="11.5" fill="{INK}" font-weight="600" text-anchor="middle">{m:.0f}</text>'
        )
        lo, hi = min(vals) / 1024, max(vals) / 1024
        out.append(
            f'<line x1="{cx:.1f}" y1="{py(lo):.1f}" x2="{cx:.1f}" y2="{py(hi):.1f}" stroke="#ffffff" stroke-opacity=".75" stroke-width="2"/>'
        )
        for v in (lo, hi):
            out.append(
                f'<line x1="{cx - 5:.1f}" y1="{py(v):.1f}" x2="{cx + 5:.1f}" y2="{py(v):.1f}" stroke="#ffffff" stroke-opacity=".85" stroke-width="2"/>'
            )
        out.append(
            f'<text x="{cx:.1f}" y="{bottom + 18}" font-size="10" fill="{INK}" text-anchor="middle">{labels[ip]}</text>'
        )
    out.append(
        f'<text x="{left}" y="{h - 8}" font-size="9.5" fill="{MUTED}">单位 KB/s　·　基线的 1.84 倍 ≈ 本机线路在这条 CDN 上的上限</text>'
    )
    out.append("</svg>")
    return "".join(out)


def ratio_txt(r):
    return f"{r:.2f}×"


def table_nodes():
    out = [
        '<table class="nodes"><thead><tr><th>#</th><th>节点</th><th>归属地</th>'
        "<th>延迟 ms</th><th>TCP ms</th><th>TLS ms</th><th>稳态 KB/s</th><th>整体 KB/s</th><th>vs 基线</th></tr></thead><tbody>"
    ]
    for i, n in enumerate(nodes, 1):
        c = color_for(n["ratio"])
        out.append(
            f"<tr><td>{i}</td><td><code>{n['ip']}</code></td><td>{esc(n['geo'])}</td>"
            f"<td>{n['probe']}</td><td>{n['tcp']:.0f}</td><td>{n['tls']:.0f}</td>"
            f"<td>{kb(n['steady']):.0f}</td><td>{kb(n['overall']):.0f}</td>"
            f'<td style="color:{c};font-weight:600">{ratio_txt(n["ratio"])}</td></tr>'
        )
    out.append("</tbody></table>")
    out.append(
        f'<p style="font-size:12px;color:{MUTED};margin:2px 0 0">'
        f'<span style="color:{RED}">红 = 比基线快 30% 以上</span>　'
        f'<span style="color:{GRAY}">灰 = 持平（±10%）</span>　'
        f'<span style="color:{GREEN}">绿 = 更慢</span>　·　单位 KB/s</p>'
    )
    return "".join(out)


def table_conc():
    out = [
        "<table><thead><tr><th>节点</th><th>第 1 轮</th><th>第 2 轮</th><th>中位数</th><th>对比基线</th><th>300 MB 预计耗时</th></tr></thead><tbody>"
    ]
    for ip in ["88.221.83.25", "88.221.83.51", "72.247.153.162", "184.26.127.35"]:
        vals = [v / 1024 for v in conc[ip]]
        m = st.median(vals)
        b = st.median([v / 1024 for v in conc["184.26.127.35"]])
        secs = 300 * 1024 / m
        name = ip + ("（基线）" if ip == "184.26.127.35" else "")
        out.append(
            f"<tr><td><code>{name}</code></td><td>{vals[0]:.0f} KB/s</td><td>{vals[1]:.0f} KB/s</td>"
            f"<td><strong>{m:.0f} KB/s</strong></td><td>{m / b:.2f}×</td><td>{secs:.0f} 秒</td></tr>"
        )
    out.append("</tbody></table>")
    return "".join(out)


def main():
    best = nodes[0]
    b = st.median([v / 1024 for v in conc["184.26.127.35"]])
    bestc = st.median([v / 1024 for v in conc[best["ip"]]])
    faster = [n for n in nodes if n["ratio"] >= 1.3]
    same = [n for n in nodes if 0.9 <= n["ratio"] < 1.3]
    slower = [n for n in nodes if n["ratio"] < 0.9]
    awful = [n for n in nodes if n["ratio"] < 0.3]
    total_mb = len(rows) * 3 + sum(c["bytes"] for c in DATA["conc"]) / 1048576 + len(MIXED) * 8
    mixed_med = st.median([m["agg_kbs"] for m in MIXED])

    html = f"""<!doctype html>
<html lang="zh-CN"><head><meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<title>优选 IP 下载测速 · 2026-11-21</title>
<style>
:root{{--ink:#1f2430;--muted:#8b94a3;--line:#e6eaf1;--bg:#f7f8fa}}
*{{box-sizing:border-box}}
body{{margin:0;background:var(--bg);color:var(--ink);
  font:15px/1.75 "Microsoft YaHei","PingFang SC","Segoe UI",sans-serif;
  -webkit-font-smoothing:antialiased}}
main{{max-width:860px;margin:0 auto;padding:44px 28px 72px;background:#fff;
  box-shadow:0 1px 2px rgba(16,24,40,.04)}}
h1{{font-size:27px;margin:0 0 6px;letter-spacing:-.3px}}
h2{{font-size:19px;margin:40px 0 12px;padding-bottom:8px;border-bottom:1px solid var(--line)}}
h3{{font-size:15.5px;margin:26px 0 8px;color:#39404f}}
p{{margin:10px 0}}
blockquote{{margin:12px 0;padding:10px 14px;background:#f4f7fb;border-left:3px solid #2f6feb;
  color:#4a5468;font-size:13.5px;border-radius:0 6px 6px 0}}
table{{width:100%;border-collapse:collapse;margin:14px 0;font-size:13.5px}}
th,td{{padding:8px 11px;border-bottom:1px solid var(--line);text-align:left}}
th{{background:#fafbfc;font-weight:600;color:#4a5468;font-size:12.5px;white-space:nowrap}}
tbody tr:hover{{background:#fafbfd}}
td{{white-space:nowrap}}
td:not(:first-child):not(:last-child){{font-variant-numeric:tabular-nums}}
table.nodes td:nth-child(2) code{{font-size:12px}}
code{{background:#f1f3f7;padding:1px 5px;border-radius:4px;font-size:12.5px;
  font-family:"Cascadia Mono",Consolas,monospace;color:#3b4a66}}
ul,ol{{margin:10px 0;padding-left:22px}}
li{{margin:5px 0}}
figure{{margin:18px 0;background:#fff;border:1px solid var(--line);border-radius:10px;
  padding:10px 12px 6px;overflow:hidden}}
figure svg{{display:block;width:100%;height:auto}}
figcaption{{font-size:11.5px;color:var(--muted);text-align:center;padding:4px 0 2px}}
strong{{font-weight:600}}
</style></head><body><main>
<h1>优选 IP 下载测速</h1>
<blockquote>2026-11-21 14:10–14:20　·　目标 <code>cdn.steamusercontent.com</code>（Akamai）　·　
12 个缓存节点 × 3 轮 + 并发对照　·　共下行约 <strong>{total_mb:.0f} MB</strong>　·　
网络：中国联通 天津</blockquote>

<h2>一、结论</h2>
<p>12 个优选节点里，<strong>只有 4 个比系统 DNS 快</strong>，全部落在比利时和德国的两个 Akamai 边缘；
其余 8 个持平或更慢，其中 3 个慢到几乎不可用。</p>
<ol>
<li><strong>真正能提速的是 4 个欧洲节点。</strong> {esc(best["ip"])}（比利时）稳态 {kb(best["steady"]):.0f} KB/s，
是系统 DNS 基线 {kb(BASE):.0f} KB/s 的 {best["ratio"]:.2f} 倍；第二名 88.221.83.51 为 1.97 倍，
两个德国节点 1.69–1.72 倍。</li>
<li><strong>四线程下的实际收益是 {bestc / b:.2f} 倍。</strong> 4 连接 × 2 MB 并发：
基线 {b:.0f} KB/s，{esc(best["ip"])} {bestc:.0f} KB/s。一个 300 MB 的 MOD 从约
{300 * 1024 / b:.0f} 秒缩到 {300 * 1024 / bestc:.0f} 秒，省 {300 * 1024 / b - 300 * 1024 / bestc:.0f} 秒。</li>
<li><strong>现在的排序恰好选对了。</strong> 按「延迟」排序的前两名（88.221.83.25 / .51）就是实测吞吐的前两名，
所以当前 <code>prefetch_best</code> 只在头两名里比，结果是对的——但这是运气，不是机制保证。</li>
<li><strong>延迟排序在尾部完全失灵。</strong> <code>104.116.243.121</code> 延迟排第 4（522 ms），吞吐只排第 10（246 KB/s，0.21×）；
日本两个节点更差，只有 78–125 KB/s。要是头两名连不上、按顺序往下退，就会退到这种坑里。</li>
</ol>

<h2>二、测试方法</h2>
<ul>
<li><strong>目标</strong>：工坊物品 <code>2927231410</code> 的真实直链（285.8 MB 的 VPK），Steam CDN 支持 Range。</li>
<li><strong>连接方式</strong>：与应用 <code>download_agent_at</code> 完全一致——TCP 直连指定 IP，
TLS 的 SNI 与证书校验仍用域名，HTTP/1.1。<strong>每次测量都新建 TCP + TLS 连接</strong>，
不会因为连接复用把握手成本摊掉；也不走系统代理。</li>
<li><strong>单节点</strong>：每次 <code>Range: bytes=0-3145727</code>（3 MB），节点随机顺序跑 3 轮，共 36 个样本，无失败。
统计量取中位数，同时记录 TCP 建连、TLS 握手、首字节（TTFB）。</li>
<li><strong>并发对照</strong>：取单连接前 3 名 + 基线，4 条连接各拉 2 MB 不同区段，同时进行，跑 2 轮，模拟应用的 4 线程 queue 策略。</li>
<li><strong>基线</strong>：系统 DNS 解析 <code>cdn.steamusercontent.com</code> 得到
{' / '.join(DATA['dns_ips'])}（首次解析 {DATA['dns_ms']:.0f} ms），这两个 IP 恰好也在优选列表里，
等于自带一组交叉验证。</li>
</ul>

<h2>三、单连接结果</h2>
<p>下表按稳态吞吐排序。「延迟」是应用缓存里那一列（TCP 握手 + 一次 HTTPS 校验），
后三列是本次实测。「整体」把建连、握手、TTFB 都算进去，适合衡量小文件；大文件看「稳态」。</p>
{table_nodes()}
<figure>{chart_bars()}<figcaption>图 1　单连接稳态吞吐；虚线为系统 DNS 基线</figcaption></figure>
<p>分界线很清楚：比利时两个 + 德国两个，这四个节点都在 1.7 倍以上，且三轮之间波动不大（下图）。</p>
<figure>{chart_range()}<figcaption>图 2　每个节点的三轮样本区间；区间越短越稳定</figcaption></figure>
<p>相比之下，「离得近」完全没有优势：美国两个、中国香港一个全部只有基线的六成，
日本两个和中国台湾一个更是跌到 0.07–0.21 倍。
这说明在这条线路上，Akamai 的<strong>回源与对等互联质量</strong>比地理距离重要得多，
归属地只能当参考，不能当排序依据。</p>

<h2>四、延迟能不能预测吞吐</h2>
<p>把「候选测速延迟」和实测吞吐放一起看：头部吻合得很好——延迟最快的 4 个正好是吞吐最高的 4 个；
但尾部有两个明显脱节：<code>104.116.243.121</code> 延迟 522 ms 却只有 246 KB/s，
日本两个节点延迟 750 ms 上下、吞吐却只有 78–125 KB/s。</p>
<figure>{chart_scatter()}<figcaption>图 3　延迟 vs 稳态吞吐，每个点是一个节点（中位数）</figcaption></figure>
<blockquote>秩相关（Spearman）ρ ≈ −0.68（延迟越小吞吐越高），说明延迟是个<strong>能用但不够用</strong>的预筛指标。
它的问题集中在尾部：一旦头部节点不可用，按它往下退，退到的可能就是 1/10 速度的节点。</blockquote>

<h2>五、四线程并发</h2>
<p>应用默认 4 线程、每块 8 MB。用 4 条并发连接各拉 2 MB 不同区段来模拟：</p>
{table_conc()}
<figure>{chart_conc()}<figcaption>图 4　四线程总吞吐；柱为两轮中位数，白色须线为单轮区间</figcaption></figure>
<p>并发只把 {esc(best["ip"])} 从 {kb(best["steady"]):.0f} 提到 {bestc:.0f} KB/s（1.25 倍），
说明<strong>瓶颈已经不在节点，而在本机这条线路到该边缘的上限</strong>（约 25 Mbps）。
顺着这个结论又测了一组「两条连接打 .25、两条打 .51」的混合分发：中位数 {mixed_med:.0f} KB/s，
和全押一个节点（{bestc:.0f} KB/s）没有区别——所以「所有线程钉同一个节点」这个设计不会浪费带宽，
不需要为了分摊而拆到多个节点。</p>

<h2>六、给优选机制的建议</h2>
<ol>
<li><strong>把系统 DNS 的结果也拉进 <code>prefetch_best</code> 一起比。</strong>
现在只在「延迟前二」里比，等于默认优选一定比基线好；本次数据里这个假设成立，
但 {esc(awful[0]["ip"])} 这种延迟排第 4、速度只有 0.21× 的节点说明它不是总能成立。
多一路候选的成本只是 256 KB。</li>
<li><strong>失败回退优先回系统 DNS，而不是顺着列表往下走。</strong>
尾部三个节点（{', '.join('<code>' + n['ip'] + '</code>' for n in awful)}）速度是基线的 0.07–0.21 倍，
把它们当兜底等于把「换节点」变成「降速 10 倍」。</li>
<li><strong>把实测吞吐写进缓存。</strong> 现在 <code>cdn-ips.json</code> 只存延迟，每次下载都要重新测 2 × 256 KB。
加一个 <code>throughputKbps</code> 字段，下次按吞吐排序，<code>prefetch_best</code> 就只在缓存过期时才跑。</li>
<li><strong>候选池可以瘦身。</strong> 12 个里只有 4 个有用，保留「4 个快 + 基线 + 2 个备胎」足够，
列表短了，界面也更好读。</li>
</ol>

<h2>七、复现</h2>
<p>脚本在 <code>tools/cdn-bench.py</code>（纯标准库，直连、不走系统代理），
原始样本在 <code>tools/cdn-bench.json</code>。换一个目标文件时改 <code>PATH</code> 与 <code>BYTES</code> 即可：</p>
<pre style="background:#f6f8fb;border:1px solid var(--line);border-radius:8px;padding:12px 14px;overflow:auto;font-size:12.5px"><code>python tools/cdn-bench.py</code></pre>
<p style="font-size:12.5px;color:var(--muted)">注：本次全部为直连测量。若应用开了「下载走代理」，优选 IP 不生效（resolver 看到的是代理主机），
这组数据也就不适用。</p>
</main></body></html>"""
    OUT.write_text(html, encoding="utf-8")
    print("写入", OUT, len(html), "字节")


if __name__ == "__main__":
    main()
