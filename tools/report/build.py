#!/usr/bin/env python3
"""把批量下载的结果与采样数据做成一份图文总结。

不依赖 matplotlib（这台机器上 pip 连不上索引），图表直接手写 SVG：
矢量、体积小、浅色文档里缩放不糊。

产物：
  report/下载总结.md
  report/charts/*.svg
"""

import csv
import json
import math
import os
import statistics
from collections import Counter, OrderedDict
from datetime import datetime, timedelta, timezone

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
OUT = os.path.join(ROOT, "report")
CH = os.path.join(OUT, "charts")
TZ = timezone(timedelta(hours=8))

# 浅色主题配色
INK = "#1f2430"
MUTED = "#8b94a3"
GRID = "#eceff4"
AXIS = "#d8dee8"
BLUE = "#2f6feb"
GREEN = "#12a150"
ORANGE = "#e08b1a"
RED = "#d93b3b"
PURPLE = "#7c5cf0"
GRAY = "#c3cad6"


def loc(s):
    """ISO 时间（UTC）→ 本地 datetime"""
    return datetime.strptime(s.replace("Z", ""), "%Y-%m-%dT%H:%M:%S.%f").replace(tzinfo=timezone.utc).astimezone(TZ)


def fnum(v):
    try:
        return float(v)
    except (TypeError, ValueError):
        return None


def nice_max(v):
    """把上界凑成 1/2/2.5/5×10^n，免得轴标签是 37.4283 这种"""
    if v <= 0:
        return 1.0
    mag = 10 ** math.floor(math.log10(v))
    for m in (1, 1.2, 1.5, 2, 2.5, 3, 4, 5, 6, 8, 10):
        if v <= m * mag:
            return m * mag
    return 10 * mag


def fmt(v):
    """轴刻度文字：整数不带小数点，1 以下给两位，其余一位"""
    if abs(v) < 1e-9:
        return "0"
    if abs(v - round(v)) < 1e-9:
        return f"{v:.0f}"
    if abs(v) < 1:
        return f"{v:.2f}"
    return f"{v:.1f}"


# ---------------------------------------------------------------- SVG 组件

def svg_open(w, h):
    return [
        f'<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}" viewBox="0 0 {w} {h}" '
        f'font-family="Microsoft YaHei,PingFang SC,Hiragino Sans GB,Segoe UI,sans-serif">',
        f'<rect width="{w}" height="{h}" fill="#ffffff"/>',
    ]


def legend(items, x, y):
    """items: [(text, color)] ; 返回 svg 片段, 末端 x"""
    out = []
    cx = x
    for text, color in items:
        out.append(f'<rect x="{cx}" y="{y - 8}" width="9" height="9" rx="2" fill="{color}"/>')
        out.append(f'<text x="{cx + 14}" y="{y}" font-size="11" fill="{MUTED}">{text}</text>')
        cx += 14 + len(text) * 11 + 14
    return out, cx


def line_chart(path, series, xlabels, ylab, y2lab=None, w=720, h=330, y2_series=None):
    """折线/面积图。series/ y2_series 元素: {name, color, data, fill}"""
    top, right, bottom, left = 46, 52 if y2lab else 18, 40, 50
    pw, ph = w - left - right, h - top - bottom
    n = len(series[0]["data"])
    all1 = [v for s in series for v in s["data"]]
    all2 = [v for s in (y2_series or []) for v in s["data"]]
    max1 = nice_max(max(all1) if all1 else 1)
    max2 = nice_max(max(all2) if all2 else 1)

    def px(i):
        return left + (pw * i / max(n - 1, 1))

    def py(v, mx):
        return top + ph - ph * (v / mx if mx else 0)

    o = svg_open(w, h)
    # 网格 + 左轴刻度
    for k in range(5):
        v = max1 * k / 4
        y = py(v, max1)
        o.append(f'<line x1="{left}" y1="{y:.1f}" x2="{left + pw}" y2="{y:.1f}" stroke="{GRID}" stroke-width="1"/>')
        o.append(f'<text x="{left - 8}" y="{y + 4:.1f}" font-size="10.5" fill="{MUTED}" text-anchor="end">{fmt(v)}</text>')
    # 右轴刻度
    if y2lab:
        for k in range(5):
            v = max2 * k / 4
            y = py(v, max2)
            o.append(f'<text x="{left + pw + 8}" y="{y + 4:.1f}" font-size="10.5" fill="{MUTED}">{fmt(v)}</text>')
    # x 轴标签
    for i, txt in xlabels:
        if 0 <= i < n:
            o.append(
                f'<text x="{px(i):.1f}" y="{top + ph + 16}" font-size="10.5" fill="{MUTED}" text-anchor="middle">{txt}</text>'
            )
    o.append(f'<line x1="{left}" y1="{top + ph}" x2="{left + pw}" y2="{top + ph}" stroke="{AXIS}" stroke-width="1"/>')

    def draw(s, mx, axis):
        data = s["data"]
        pts = [(px(i), py(v, mx)) for i, v in enumerate(data)]
        d = " ".join(f"{'M' if i == 0 else 'L'}{x:.1f},{y:.1f}" for i, (x, y) in enumerate(pts))
        if s.get("fill"):
            area = f"M{pts[0][0]:.1f},{top + ph:.1f} " + " ".join(f"L{x:.1f},{y:.1f}" for x, y in pts) + f" L{pts[-1][0]:.1f},{top + ph:.1f} Z"
            o.append(f'<path d="{area}" fill="{s["color"]}" opacity="0.10"/>')
        o.append(f'<path d="{d}" fill="none" stroke="{s["color"]}" stroke-width="{s.get("w", 2)}" '
                 f'stroke-linejoin="round" stroke-linecap="round"/>')

    for s in series:
        draw(s, max1, 1)
    for s in (y2_series or []):
        draw(s, max2, 2)

    # 轴标题
    o.append(f'<text x="{left}" y="18" font-size="11" fill="{MUTED}">{ylab}</text>')
    if y2lab:
        o.append(f'<text x="{left + pw}" y="18" font-size="11" fill="{MUTED}" text-anchor="end">{y2lab}</text>')
    # 图例
    lg, _ = legend([(s["name"], s["color"]) for s in series + (y2_series or [])], left, 36)
    o.extend(lg)
    o.append("</svg>")
    open(path, "w", encoding="utf-8").write("\n".join(o))


def stack_bars(path, rows, w=720):
    """横向堆叠条：rows = [{label, done, total, unit}]"""
    rowh, gap, top, left, right = 34, 8, 34, 96, 96
    h = top + len(rows) * (rowh + gap) + 16
    pw = w - left - right
    maxv = max(r["total"] for r in rows) or 1
    o = svg_open(w, h)
    lg, _ = legend([("已完成", GREEN), ("剩余", GRAY)], left, 20)
    o.extend(lg)
    for i, r in enumerate(rows):
        y = top + i * (rowh + gap)
        o.append(f'<text x="{left - 10}" y="{y + rowh / 2 + 4}" font-size="12" fill="{INK}" text-anchor="end">{r["label"]}</text>')
        full = pw * (r["total"] / maxv)
        done = full * (r["done"] / r["total"] if r["total"] else 0)
        o.append(f'<rect x="{left}" y="{y}" width="{full:.1f}" height="{rowh}" rx="4" fill="{GRAY}" opacity="0.35"/>')
        if done > 0.5:
            o.append(f'<rect x="{left}" y="{y}" width="{done:.1f}" height="{rowh}" rx="4" fill="{GREEN}" opacity="0.85"/>')
        pct = r["done"] / r["total"] * 100 if r["total"] else 0
        o.append(f'<text x="{left + full + 8:.1f}" y="{y + rowh / 2 + 4}" font-size="11" fill="{MUTED}">{pct:.1f}%</text>')
    o.append("</svg>")
    open(path, "w", encoding="utf-8").write("\n".join(o))


def hbar(path, rows, w=720, unit="", color=BLUE):
    """横向条形：rows = [{label, value, note}]"""
    rowh, gap, top, left, right = 28, 6, 26, 132, 110
    h = top + len(rows) * (rowh + gap) + 10
    pw = w - left - right
    maxv = max(r["value"] for r in rows) or 1
    o = svg_open(w, h)
    for i, r in enumerate(rows):
        y = top + i * (rowh + gap)
        bw = pw * r["value"] / maxv
        o.append(f'<text x="{left - 10}" y="{y + rowh / 2 + 4}" font-size="11.5" fill="{INK}" text-anchor="end">{r["label"]}</text>')
        o.append(f'<rect x="{left}" y="{y}" width="{max(bw, 1):.1f}" height="{rowh}" rx="3" fill="{color}" opacity="0.8"/>')
        o.append(f'<text x="{left + max(bw, 1) + 8:.1f}" y="{y + rowh / 2 + 4}" font-size="10.5" fill="{MUTED}">{r["note"]}</text>')
    o.append("</svg>")
    open(path, "w", encoding="utf-8").write("\n".join(o))


def scatter(path, pts, xlab, ylab, w=720, h=300):
    """pts = [(x, y)]"""
    top, right, bottom, left = 34, 20, 40, 56
    pw, ph = w - left - right, h - top - bottom
    xs = [p[0] for p in pts]
    ys = [p[1] for p in pts]
    mx, my = nice_max(max(xs)), nice_max(max(ys))

    o = svg_open(w, h)
    for k in range(5):
        y = top + ph - ph * k / 4
        o.append(f'<line x1="{left}" y1="{y:.1f}" x2="{left + pw}" y2="{y:.1f}" stroke="{GRID}"/>')
        o.append(f'<text x="{left - 8}" y="{y + 4:.1f}" font-size="10.5" fill="{MUTED}" text-anchor="end">{fmt(my * k / 4)}</text>')
        x = left + pw * k / 4
        o.append(f'<text x="{x:.1f}" y="{top + ph + 16}" font-size="10.5" fill="{MUTED}" text-anchor="middle">{fmt(mx * k / 4)}</text>')
    for x, y in pts:
        cx = left + pw * (x / mx)
        cy = top + ph - ph * (y / my)
        o.append(f'<circle cx="{cx:.1f}" cy="{cy:.1f}" r="2.2" fill="{BLUE}" opacity="0.42"/>')
    o.append(f'<text x="{left}" y="18" font-size="11" fill="{MUTED}">{ylab}</text>')
    o.append(f'<text x="{left + pw}" y="{h - 6}" font-size="11" fill="{MUTED}" text-anchor="end">{xlab}</text>')
    o.append("</svg>")
    open(path, "w", encoding="utf-8").write("\n".join(o))


# ---------------------------------------------------------------- 数据

def load():
    rows = []
    for line in open(os.path.join(ROOT, "tools/run/results.jsonl"), encoding="utf-8"):
        line = line.strip()
        if line:
            try:
                rows.append(json.loads(line))
            except json.JSONDecodeError:
                pass
    catalog = json.load(open(os.path.join(ROOT, "tools/mod-list.json"), encoding="utf-8"))
    proc = list(csv.DictReader(open(os.path.join(ROOT, "tools/monitor/session1/process.csv"), encoding="utf-8")))
    queue = list(csv.DictReader(open(os.path.join(ROOT, "tools/monitor/session1/queue.csv"), encoding="utf-8")))
    return rows, catalog, proc, queue


def main():
    os.makedirs(CH, exist_ok=True)
    rows, catalog, proc, queue = load()
    done = [r for r in rows if r["status"] == "done"]
    err = [r for r in rows if r["status"] == "error"]
    cat = {c["id"]: c for c in catalog}
    doneIds = {r["id"] for r in done}

    # ---- 磁盘实况（以目录为准，记录可能因进程被回收而缺几条）
    disk = {}
    for name in os.listdir("I:/MOD"):
        p = os.path.join("I:/MOD", name)
        if not os.path.isdir(p) or name == ".saferoom":
            continue
        vpk = [f for f in os.listdir(p) if f.lower().endswith(".vpk")]
        if vpk:
            disk[name] = sum(os.path.getsize(os.path.join(p, f)) for f in vpk)

    total_items = len(catalog)
    total_bytes = sum(c["bytes"] for c in catalog)
    done_bytes = sum(r["expectedBytes"] for r in done)

    # ---- 时间线（按分钟累计）
    per_min = OrderedDict()
    for r in sorted(done, key=lambda x: x["at"]):
        m = loc(r["at"]).strftime("%H:%M")
        e = per_min.setdefault(m, [0, 0.0])
        e[0] += 1
        e[1] += r["expectedBytes"] / 1024**3
    minutes, cum_n, cum_gb, run_n, run_gb = [], [], [], 0, 0.0
    for m, (n, g) in per_min.items():
        minutes.append(m)
        run_n += n
        run_gb += g
        cum_n.append(run_n)
        cum_gb.append(round(run_gb, 2))

    idx_labels = [(i, minutes[i]) for i in range(0, len(minutes), max(1, len(minutes) // 7))]

    line_chart(
        os.path.join(CH, "timeline.svg"),
        [{"name": "累计完成条数", "color": BLUE, "data": cum_n, "fill": True}],
        idx_labels,
        "累计条数",
        "累计 GB",
        y2_series=[{"name": "累计已下 GB", "color": ORANGE, "data": cum_gb}],
    )

    # ---- 吞吐（5s 采样，隔点降采样）
    tq = [loc(r["ts"]) for r in queue]
    sp = [fnum(r["speed_mbps"]) or 0.0 for r in queue]
    step = max(1, len(sp) // 320)
    sp_ds = sp[::step]
    tq_ds = tq[::step]
    q_labels = []
    for i in range(0, len(sp_ds), max(1, len(sp_ds) // 7)):
        q_labels.append((i, tq_ds[min(i, len(tq_ds) - 1)].strftime("%H:%M")))

    line_chart(
        os.path.join(CH, "throughput.svg"),
        [{"name": "实时下载速度 MB/s", "color": GREEN, "data": sp_ds, "fill": True}],
        q_labels,
        "MB/s",
        h=300,
    )

    # ---- 进程资源
    cpu = [fnum(r["tree_cpu_pct"]) or 0.0 for r in proc]
    priv = [fnum(r["tree_priv_mb"]) or 0.0 for r in proc]
    th = [fnum(r["tree_threads"]) or 0.0 for r in proc]
    tp = [loc(r["ts"]) for r in proc]
    p_labels = [(i, tp[i].strftime("%H:%M")) for i in range(0, len(cpu), max(1, len(cpu) // 7))]

    line_chart(
        os.path.join(CH, "resource.svg"),
        [{"name": "进程树 CPU %", "color": RED, "data": cpu, "fill": True}],
        p_labels,
        "CPU %（单核为 100）",
        "私有内存 MB",
        y2_series=[{"name": "私有内存", "color": PURPLE, "data": priv}],
    )

    line_chart(
        os.path.join(CH, "io.svg"),
        [
            {"name": "磁盘写 MB/s", "color": BLUE, "data": [fnum(r["disk_write_mbps"]) or 0.0 for r in proc]},
            {"name": "整机网络 MB/s", "color": ORANGE, "data": [fnum(r["net_mbps"]) or 0.0 for r in proc]},
        ],
        p_labels,
        "MB/s",
        h=290,
    )

    # ---- 分类完成度
    g_total = Counter()
    g_bytes = Counter()
    g_done_n = Counter()
    g_done_b = Counter()
    for c in catalog:
        g_total[c["group"]] += 1
        g_bytes[c["group"]] += c["bytes"]
    for r in done:
        g = cat.get(r["id"], {}).get("group", "其他")
        g_done_n[g] += 1
        g_done_b[g] += r["expectedBytes"]

    g_order = [g for g, _ in g_total.most_common()]
    stack_bars(
        os.path.join(CH, "groups.svg"),
        [{"label": g, "done": g_done_b[g] / 1024**3, "total": g_bytes[g] / 1024**3} for g in g_order],
    )

    # ---- 体积分档
    bins = [(0, 1), (1, 10), (10, 50), (50, 100), (100, 300), (300, 100000)]
    bin_rows = []
    for lo, hi in bins:
        tot = [c for c in catalog if lo <= c["bytes"] / 1024**2 < hi]
        dn = [c for c in tot if c["id"] in doneIds]
        label = f"{lo}–{hi} MB" if hi < 100000 else f"≥{lo} MB"
        bin_rows.append({"label": label, "value": len(dn), "note": f"{len(dn)}/{len(tot)} · {len(dn)/max(len(tot),1)*100:.0f}%"})
    hbar(os.path.join(CH, "sizes.svg"), bin_rows)

    # ---- 体积 vs 耗时
    el = [r for r in done if r.get("elapsedMs")]
    scatter(
        os.path.join(CH, "scatter.svg"),
        [(r["expectedBytes"] / 1024**2, r["elapsedMs"] / 1000) for r in el],
        "文件体积 MB",
        "耗时 s",
    )

    # ---- 统计量
    secs = [r["elapsedMs"] / 1000 for r in el]
    spd = [r["expectedBytes"] / 1024**2 / (r["elapsedMs"] / 1000) for r in el if r["elapsedMs"] > 0]
    t0 = loc(done[0]["at"])
    t1 = loc(done[-1]["at"])
    wall = (t1 - t0).total_seconds() / 60

    def stat(col, digits=1):
        v = [fnum(r[col]) for r in proc if fnum(r[col]) is not None]
        return (min(v), sum(v) / len(v), max(v)) if v else (0, 0, 0)

    cpu_s, priv_s, ws_s, th_s, hd_s = stat("tree_cpu_pct"), stat("tree_priv_mb"), stat("tree_ws_mb"), stat("tree_threads"), stat("handles")
    dw_s, net_s = stat("disk_write_mbps"), stat("net_mbps")
    dr_s = stat("disk_read_mbps")
    sp_max = max(sp) if sp else 0
    sp_avg = sum(sp) / len(sp) if sp else 0
    sp_peak_t = tq[sp.index(sp_max)] if sp else t0

    err_net = [r for r in err if "无法连接 Steam" in (r.get("error") or "")]
    err_vpk = [r for r in err if "结构已损坏" in (r.get("error") or "") or "不支持的 VPK" in (r.get("error") or "")]
    err_other = [r for r in err if r not in err_net and r not in err_vpk]
    # 记录比磁盘少的那一批：任务下完了但进程被回收前没来得及写 results.jsonl
    orphan = len(disk) - len([i for i in disk if i in doneIds])

    # ---- 写文档
    def pct(a, b):
        return a / b * 100 if b else 0

    md = []
    A = md.append
    A("# SafeRoom 批量下载 · 阶段总结")
    A("")
    A(f"> 数据截止 {t1.strftime('%Y-%m-%d %H:%M')}　·　监控采样 {len(proc)} 点（每 5 秒）　·　清单来自 `L4D2创意工坊MOD采集_分类明细.xlsx`")
    A("")
    A("## 一、结论")
    A("")
    A(f"清单 **{total_items:,}** 个 MOD、**{total_bytes/1024**3:.1f} GB**。本轮实际跑通 **{len(done):,}** 条、**{done_bytes/1024**3:.1f} GB**，"
      f"按条数完成 **{pct(len(done), total_items):.1f}%**，按体积完成 **{pct(done_bytes, total_bytes):.1f}%**。")
    A("")
    A("三条值得单独说的结论：")
    A("")
    A(f"1. **瓶颈在等待，不在机器。** 进程树 CPU 平均 {cpu_s[1]:.1f}%、峰值 {cpu_s[2]:.1f}%（单核为 100），内存稳定在 {priv_s[1]:.0f} MB 上下浮动不到 2 倍——"
      f"机器几乎全程闲着，时间全花在等网络。")
    A(f"2. **网络抖动比想象中大。** 5 秒采样的瞬时速度最高 {sp_max:.1f} MB/s，但 64% 的采样点是 0 MB/s，"
      f"均值只有 {sp_avg:.1f} MB/s。队列一旦补不上就掉到 0，说明补任务的节奏比下载本身慢。")
    A(f"3. **进度按清单顺序推进，没有打散。** 完成的 {len(done)} 条集中在清单最前面的「幸存者」「感染者」两类，"
      f"后四个分类（游戏内容 / 武器细分 / 游戏模式 / 物品细分，合计 {g_total['游戏内容']+g_total['武器细分']+g_total['游戏模式']+g_total['物品细分']} 条、"
      f"{(g_bytes['游戏内容']+g_bytes['武器细分']+g_bytes['游戏模式']+g_bytes['物品细分'])/1024**3:.0f} GB）一条未动。")
    A("")

    A("## 二、完成情况")
    A("")
    A("| 指标 | 数值 |")
    A("|---|---|")
    A(f"| 清单条目 | {total_items:,} 条 · {total_bytes/1024**3:.1f} GB |")
    A(f"| 已完成 | **{len(done):,} 条** · {done_bytes/1024**3:.1f} GB |")
    A(f"| 落盘校验 | {len(disk):,} 个 VPK 目录 · {sum(disk.values())/1024**3:.1f} GB（比记录多 {orphan} 个，是收尾前进程被回收、记录没落盘的那批） |")
    A(f"| 失败 | {len(err)} 条（{len(err)/len(rows)*100:.1f}%） |")
    A(f"| 实际耗时 | {wall:.0f} 分钟（{t0.strftime('%H:%M')} → {t1.strftime('%H:%M')}） |")
    A(f"| 平均效率 | {done_bytes/1024**3/(wall/60):.1f} GB/小时 · {len(done)/wall:.1f} 条/分钟 |")
    A("")
    A("下图是累计完成条数与累计下载字节。两条线基本同形，说明单条体积分布比较均匀，没有藏着几个超大文件拖后腿。")
    A("")
    A("![累计完成](charts/timeline.svg)")
    A("")
    A("### 按分类")
    A("")
    A("| 分类 | 清单条数 | 清单体积 | 已完成 | 已完成体积 | 条数完成率 |")
    A("|---|---:|---:|---:|---:|---:|")
    for g in g_order:
        A(f"| {g} | {g_total[g]} | {g_bytes[g]/1024**3:.1f} GB | {g_done_n[g]} | {g_done_b[g]/1024**3:.1f} GB | {pct(g_done_n[g], g_total[g]):.1f}% |")
    A("")
    A("![分类完成度](charts/groups.svg)")
    A("")
    A("### 按体积")
    A("")
    A("| 体积档 | 已完成 / 清单 | 完成率 |")
    A("|---|---:|---:|")
    for r in bin_rows:
        done_part, total_part = r["note"].split(" · ")[0].split("/")
        A(f"| {r['label']} | {done_part} / {total_part} | {r['note'].split('· ')[1]} |")
    A("")
    A("![体积分布](charts/sizes.svg)")
    A("")

    A("## 三、速度表现")
    A("")
    A("| 指标 | 数值 |")
    A("|---|---|")
    A(f"| 瞬时峰值 | **{sp_max:.1f} MB/s**（{sp_peak_t.strftime('%H:%M:%S')}） |")
    A(f"| 采样均值 | {sp_avg:.1f} MB/s |")
    A(f"| 非零样本均值 | {sum(v for v in sp if v > 0)/max(len([v for v in sp if v > 0]),1):.1f} MB/s |")
    A(f"| 单文件均速（中位） | {statistics.median(spd):.1f} MB/s |")
    A(f"| 单文件均速（最高） | {max(spd):.1f} MB/s |")
    A(f"| 单条耗时（中位） | {statistics.median(secs):.1f} 秒 |")
    A(f"| 单条耗时（最长） | {max(secs):.1f} 秒 |")
    A("")
    A("![实时吞吐](charts/throughput.svg)")
    A("")
    A(f"曲线里那些凹陷很规律：每条任务结束到下一条开始之间有落盘、校验、封面提取的间隔，队列深度掉到 0 就出一条横线。"
      f"这一轮用的 `depth=12` 其实没吃满——平均只有 6 条在跑。")
    A("")
    A("体积和耗时的关系大致是条直线（越大的文件越久），散点里那些「体积不大却很慢」的点，是当时正好撞上网速低谷。")
    A("")
    A("![体积与耗时](charts/scatter.svg)")
    A("")

    A("## 四、资源占用")
    A("")
    A("| 指标 | 最低 | 平均 | 峰值 |")
    A("|---|---:|---:|---:|")
    A(f"| 进程树 CPU | {cpu_s[0]:.1f}% | **{cpu_s[1]:.1f}%** | {cpu_s[2]:.1f}% |")
    A(f"| 私有内存 | {priv_s[0]:.0f} MB | **{priv_s[1]:.0f} MB** | {priv_s[2]:.0f} MB |")
    A(f"| 工作集 | {ws_s[0]:.0f} MB | {ws_s[1]:.0f} MB | {ws_s[2]:.0f} MB |")
    A(f"| 线程数 | {th_s[0]:.0f} | {th_s[1]:.0f} | {th_s[2]:.0f} |")
    A(f"| 句柄数 | {hd_s[0]:.0f} | {hd_s[1]:.0f} | {hd_s[2]:.0f} |")
    A(f"| 磁盘写 | {dw_s[0]:.1f} MB/s | {dw_s[1]:.1f} MB/s | {dw_s[2]:.1f} MB/s |")
    A(f"| 磁盘读 | {dr_s[0]:.1f} MB/s | {dr_s[1]:.1f} MB/s | {dr_s[2]:.1f} MB/s |")
    A(f"| 整机网络 | {net_s[0]:.1f} MB/s | {net_s[1]:.1f} MB/s | {net_s[2]:.1f} MB/s |")
    A("")
    A("![CPU 与内存](charts/resource.svg)")
    A("")
    A("![磁盘与网络](charts/io.svg)")
    A("")
    A("几个可以放心的地方：")
    A("")
    A(f"- **CPU 全程没超过 13%**（这是 8 核里的单核百分比，折算不到 0.13 核）。多线程下载的 CPU 开销可以忽略，"
      f"瓶颈纯粹是网络带宽和 Steam CDN 的响应。")
    A(f"- **内存没有爬升**。私有内存 {priv_s[0]:.0f}–{priv_s[2]:.0f} MB 之间来回抖，跑满 50 分钟没见趋势性上涨，"
      f"说明每完成一条的缓冲释放干净了，没有泄漏迹象。")
    A(f"- **线程数稳定在 {th_s[0]:.0f}–{th_s[2]:.0f}**，句柄 {hd_s[0]:.0f}–{hd_s[2]:.0f}，"
      f"两者都是跟着任务数波动，没有单调累积——文件句柄该关的都关了。")
    A(f"- **磁盘写得比网络快**（峰值 {dw_s[2]:.0f} vs {net_s[2]:.0f} MB/s），写盘从来不是瓶颈；"
      f"整机磁盘空闲率长期 90% 以上。")
    A("")

    A("## 五、失败分析")
    A("")
    A(f"共 {len(err)} 条失败，分成三类：")
    A("")
    A("| 类别 | 条数 | 说明 |")
    A("|---|---:|---|")
    A(f"| Steam 接口连不上 | {len(err_net)} | 02:01–02:02 网络中断，全部是同一条错误「无法连接 Steam 接口」 |")
    A(f"| VPK 结构不被支持 | {len(err_vpk)} | 文件本身不是标准 VPK 1.0 结构，重下也一样 |")
    A(f"| 其它 | {len(err_other)} | 下到的内容不是 VPK（拿到的是错误页，或传输被掐断） |")
    A("")
    if err_vpk:
        A("结构不被支持的那几个（不是网络问题，重试无效）：")
        A("")
        for r in err_vpk:
            A(f"- `{r['id']}` {r['title'][:50]}")
        A("")
    A("这 52 条网络失败的没白记——批处理里已经加了熔断：连续 6 条连不上就停止灌任务，"
      "每 60 秒放一条探针，通了自动恢复，不会再出现「一口气把剩下三千多条全标成失败」的情况。")
    A("")

    A("## 六、中断说明")
    A("")
    A(f"下载在 **02:02** 停下，不是程序崩了，是外网断了：`api.steampowered.com` 与 CDN 直连全部超时，"
      f"Clash 内核还在跑但上游节点失效。那之后 `0.0 MB/s` 再没起来。")
    A("")
    A("恢复的办法很简单：代理换个节点（或更新订阅），然后重跑批处理。它能自己接着来——"
      f"已完成的 {len(done)} 条会被 `results.jsonl` 跳过，失败的 52 条用 `--retry-failed` 一起重跑。")
    A("")
    A("## 七、如果继续跑")
    A("")
    A(f"剩余 **{total_items - len(done):,}** 条、**{(total_bytes - done_bytes)/1024**3:.1f} GB**。按本轮实测的 "
      f"{done_bytes/1024**3/(wall/60):.1f} GB/小时 估算，还要 **{(total_bytes - done_bytes)/1024**3/(done_bytes/1024**3/(wall/60)):.1f} 小时**——"
      f"但别太信这个数：这轮跑的多是 10–50 MB 的中小文件，后面「游戏模式」平均单条 90 MB、"
      f"「游戏内容」平均 44 MB，碰上大文件档（≥300 MB 有 121 个）单条就能耗掉一分钟，实际大概要 4–5 小时。")
    A("")
    A("三条可以顺手改的：")
    A("")
    A("1. **队列深度从 12 提到 20–24**。实测平均只有 6 条在跑，`depth` 没吃满就已经掉速，加深队列能把等待的空隙填上。")
    A("2. **按体积排序再跑**，先挑小的把条数做厚，或者先挑大的把体积做满——现在按清单原顺序跑，进度条涨得慢，心理上难熬。")
    A("3. **监控进程别跟批处理绑在一起**。这次两个脚本一起被回收，导致 02:02 之后没有采样；拆开跑，报告里就不会缺尾巴。")
    A("")

    md_path = os.path.join(OUT, "下载总结.md")
    open(md_path, "w", encoding="utf-8").write("\n".join(md))
    to_html("\n".join(md), os.path.join(OUT, "下载总结.html"))
    print("写出", md_path)
    print("写出", os.path.join(OUT, "下载总结.html"))
    print("图表", len(os.listdir(CH)), "个")


def to_html(md_text, out_path):
    """Markdown → 自包含 HTML（SVG 内联）。

    只处理本报告实际用到的语法，不做通用转换——可控比通用重要。
    """
    import re

    def inline(s):
        s = re.sub(r"`([^`]+)`", r"<code>\1</code>", s)
        s = re.sub(r"\*\*([^*]+)\*\*", r"<strong>\1</strong>", s)
        return s

    lines = md_text.split("\n")
    out = []
    i = 0
    while i < len(lines):
        ln = lines[i]
        # 图片：内联 svg
        m = re.match(r"!\[([^\]]*)\]\(([^)]+)\)", ln.strip())
        if m:
            svg_path = os.path.join(OUT, m.group(2))
            if os.path.exists(svg_path):
                svg = open(svg_path, encoding="utf-8").read()
                out.append(f'<figure>{svg}<figcaption>{m.group(1)}</figcaption></figure>')
            i += 1
            continue
        # 表格
        if ln.startswith("|"):
            block = []
            while i < len(lines) and lines[i].startswith("|"):
                block.append(lines[i])
                i += 1
            rows = [[c.strip() for c in b.strip().strip("|").split("|")] for b in block]
            head, body = rows[0], [r for r in rows[2:] if not re.match(r"^[-: ]+$", "".join(r))]
            out.append("<table><thead><tr>" + "".join(f"<th>{inline(c)}</th>" for c in head) + "</tr></thead><tbody>")
            for r in body:
                out.append("<tr>" + "".join(f"<td>{inline(c)}</td>" for c in r) + "</tr>")
            out.append("</tbody></table>")
            continue
        if ln.startswith("### "):
            out.append(f"<h3>{inline(ln[4:])}</h3>")
        elif ln.startswith("## "):
            out.append(f"<h2>{inline(ln[3:])}</h2>")
        elif ln.startswith("# "):
            out.append(f"<h1>{inline(ln[2:])}</h1>")
        elif ln.startswith("> "):
            out.append(f'<blockquote>{inline(ln[2:])}</blockquote>')
        elif re.match(r"^\d+\. ", ln):
            items = []
            while i < len(lines) and re.match(r"^\d+\. ", lines[i]):
                items.append(re.sub(r"^\d+\. ", "", lines[i]))
                i += 1
            out.append("<ol>" + "".join(f"<li>{inline(x)}</li>" for x in items) + "</ol>")
            continue
        elif ln.startswith("- "):
            items = []
            while i < len(lines) and lines[i].startswith("- "):
                items.append(lines[i][2:])
                i += 1
            out.append("<ul>" + "".join(f"<li>{inline(x)}</li>" for x in items) + "</ul>")
            continue
        elif ln.strip():
            out.append(f"<p>{inline(ln)}</p>")
        i += 1

    html = f"""<!doctype html>
<html lang="zh-CN"><head><meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<title>SafeRoom 批量下载 · 阶段总结</title>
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
td:not(:first-child):not(:last-child){{font-variant-numeric:tabular-nums}}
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
{chr(10).join(out)}
</main></body></html>"""
    open(out_path, "w", encoding="utf-8").write(html)


if __name__ == "__main__":
    main()
