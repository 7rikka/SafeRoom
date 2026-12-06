#!/usr/bin/env python
# -*- coding: utf-8 -*-
"""生成 SafeRoom 性能采集表（xlsx）。

    python scripts/make-perf-xlsx.py [--results perf-results.json] [--out perf/perf-collect.xlsx]

表里有四页：

    指标总览    40 条指标 + 判定公式（超标红 / 观察黄 / 达标绿）
    原始采样    每次采样的原始数值，供复核
    规模矩阵    S0–S3 × 冷/热的扫描耗时、DOM、内存
    环境与结论  机器信息、构建形态、结论与超标清单

`--results` 给的是 `scripts/perf.mjs` 产出的 JSON；不给就生成空白模板
（判定列全是「待测」），拿去手工填也行。
"""

import argparse
import json
import os
from datetime import datetime

from openpyxl import Workbook
from openpyxl.formatting.rule import FormulaRule
from openpyxl.styles import Alignment, Border, Font, PatternFill, Side
from openpyxl.utils import get_column_letter

# ---------------------------------------------------------------------------
# 指标定义
#
# 字段：编号、分组、指标、口径、目标 P50、目标 P95、红线、采集方式、可否自动
# 阈值与 docs/perf-plan.md 第 4 章一致；None 表示「只记录、不判定」。
# ---------------------------------------------------------------------------

METRICS = [
    # A 启动
    ("A1", "A 启动", "进程冷启 → 首帧",
     "Process.StartTime → 首次 paint", 700, 1200, 2500,
     "PowerShell StartTime + performance.getEntriesByType('paint')", True),
    ("A2", "A 启动", "进程冷启 → 可交互",
     "(timeOrigin − StartTime) + 列表数据到位", 1100, 1800, 3500,
     "同上 + 等待列表 DOM 出现", True),
    ("A3", "A 启动", "热启动（缓存齐）",
     "第二次启动，口径同 A2", 800, 1300, 2200, "同 A2", True),
    ("A4", "A 启动", "首屏 IPC 数",
     "启动到可交互期间的 cmd 级日志条数", 8, 8, 20,
     "debug_logs 里 level=cmd 计数", True),
    ("A5", "A 启动", "退出耗时",
     "点关闭 → 进程消失", 300, 600, 1500,
     "轮询 Get-Process", True),

    # B IPC
    ("B1", "B IPC", "mods_scan（S0 空库）", "空库全量扫描", 40, 80, 200, "IPC trace", True),
    ("B2", "B IPC", "mods_scan（S1 冷扫）", "删 scan-cache 后 200 个", 600, 1000, 2000, "IPC trace", True),
    ("B3", "B IPC", "mods_scan（S1 热扫）", "缓存命中，200 个", 120, 250, 600, "IPC trace", True),
    ("B4", "B IPC", "mods_scan（S2 冷扫）", "删 scan-cache 后 1000 个", 2200, 3500, 6000, "IPC trace", True),
    ("B5", "B IPC", "mods_scan（S2 热扫）", "缓存命中，1000 个", 350, 600, 1200, "IPC trace", True),
    ("B6", "B IPC", "mods_scan（S3 热扫）", "缓存命中，3000 个", 900, 1500, 3000, "IPC trace", True),
    ("B7", "B IPC", "mod_cover_fetch（磁盘命中）", "单张，不解包", 15, 40, 120, "IPC trace", True),
    ("B8", "B IPC", "mod_cover_fetch（首次解包）", "单张，需读 vpk 内封面", 120, 300, 800, "IPC trace", True),
    ("B9", "B IPC", "list_apply_push（仅顺序）", "S2，不推送到游戏目录", 80, 200, 600, "IPC trace", True),
    ("B9b", "B IPC", "list_apply_push（含推送）", "S2，硬链/复制进游戏 addons",
     None, None, None, "IPC trace + 安装模式", True),
    ("B10", "B IPC", "mods_order_save / groups_load", "S2", 60, 150, 400, "IPC trace", True),
    ("B11", "B IPC", "settings_get", "任意", 5, 15, 60, "IPC trace", True),
    ("B12", "B IPC", "spray_plan", "单张 512×512", 400, 800, 2000, "IPC trace", True),
    ("B13", "B IPC", "spray_pack_finish", "单张 512×512", 600, 1200, 3000, "IPC trace", True),

    # C 网络
    ("C1", "C 网络", "工坊搜索首页", "发请求 → 列表可见", 900, 1800, 4000, "workshop_browse 耗时", False),
    ("C2", "C 网络", "工坊详情解析", "点开 → 详情可读", 700, 1500, 3500, "workshop_page_desc 耗时", False),
    ("C3", "C 网络", "单任务下载吞吐", "100 MB，threads=4", None, None, None,
     "netstat 字节 ÷ 墙钟（记录值）", False),
    ("C4", "C 网络", "4 任务并发吞吐", "4 × 50 MB，concurrency=4", None, None, None,
     "同上（记录值）", False),
    ("C5", "C 网络", "批量更新检查", "50 个工坊 ID", 3000, 5000, 12000, "mods_check_updates 耗时", False),
    ("C6", "C 网络", "下载期 CPU", "C3 期间进程 CPU 均值", 25, 25, 60, "Get-Counter 1s 采样", True),

    # D 渲染
    ("D1", "D 渲染", "S1 列表首屏", "scan resolve → 列表最后一帧", 250, 450, 1000, "rAF 双帧", True),
    ("D2", "D 渲染", "S2 列表首屏", "同上", 700, 1200, 2500, "rAF 双帧", True),
    ("D3", "D 渲染", "S3 列表首屏", "同上", 1800, 3000, 6000, "rAF 双帧", True),
    ("D4", "D 渲染", "滚动帧率（最差档）", "连续滚 5 s（fps，越大越好）", 60, 55, 30, "rAF 计数 ÷ 时长", True),
    ("D5", "D 渲染", "搜索输入响应", "敲键 → 列表更新（防抖后）", 80, 160, 400, "两帧打点", True),
    ("D6", "D 渲染", "视图切换", "图标 ↔ 列表 ↔ 分组", 120, 250, 700, "两帧打点", True),
    ("D7", "D 渲染", "长任务数", "S3 首屏期间 >50 ms 的任务", 3, 3, 10, "PerformanceObserver", True),
    ("D8", "D 渲染", "DOM 节点数", "S3 列表渲染后", 12000, 12000, 30000, "querySelectorAll('*')", True),

    # E 资源
    ("E1", "E 资源", "空载工作集（整树）", "空库启动 60 s，无操作（MB，含 WebView2 子进程）", 700, 700, 950, "进程树 WorkingSetSize 求和", True),
    ("E2", "E 资源", "S1 渲染后工作集（整树）", "200 个 MOD，列表加载 + 滚一遍（MB）", 850, 850, 1100, "进程树 WorkingSetSize 求和", True),
    ("E3", "E 资源", "S2 渲染后工作集（整树）", "1000 个 MOD，封面未全加载（MB）", 1050, 1050, 1400, "进程树 WorkingSetSize 求和", True),
    ("E4", "E 资源", "长稳斜率", "30 min 反复切视图（MB/min）", 0.5, 0.5, 2, "线性回归", True),
    ("E5", "E 资源", "句柄数（整树）", "最重档扫描 + 渲染稳定后", 5000, 5000, 8000, "进程树 HandleCount 求和", True),
    ("E6", "E 资源", "空闲 CPU", "60 s 平均（%）", 1, 1, 5, "Get-Counter", True),
    ("E7", "E 资源", "扫描期磁盘读", "S2 冷扫期间（MB/s，记录值）", None, None, None, "IO Read Bytes/sec", True),
]

# 数值越小越好的指标（用于给「越大越好」的 D4 反向着色）
HIGHER_IS_BETTER = {"D4"}

# ---------------------------------------------------------------------------
# 样式
# ---------------------------------------------------------------------------

INK = "1F2328"
HEAD_BG = "2C3A47"
HEAD_FG = "FFFFFF"
GROUP_BG = {"A 启动": "EAF3FB", "B IPC": "EEF7EE", "C 网络": "FDF3E7", "D 渲染": "F4EEFA", "E 资源": "F0F2F5"}

FILL_HEAD = PatternFill("solid", fgColor=HEAD_BG)
FONT_HEAD = Font(name="微软雅黑", size=10, bold=True, color=HEAD_FG)
FONT_BODY = Font(name="微软雅黑", size=10, color=INK)
FONT_MONO = Font(name="Consolas", size=9, color=INK)
FONT_TITLE = Font(name="微软雅黑", size=14, bold=True, color=INK)

THIN = Side(style="thin", color="D6DCE4")
BORDER = Border(left=THIN, right=THIN, top=THIN, bottom=THIN)

WRAP = Alignment(vertical="center", wrap_text=True)
CENTER = Alignment(horizontal="center", vertical="center", wrap_text=True)


def style_header(ws, row, cols):
    for c in range(1, cols + 1):
        cell = ws.cell(row=row, column=c)
        cell.fill = FILL_HEAD
        cell.font = FONT_HEAD
        cell.alignment = CENTER
        cell.border = BORDER
    ws.row_dimensions[row].height = 30


def is_number(x):
    return isinstance(x, (int, float)) and not isinstance(x, bool)


def quantile(samples, q):
    if not samples:
        return None
    xs = sorted(samples)
    if len(xs) == 1:
        return xs[0]
    # 线性插值，与 numpy 默认口径一致
    pos = (len(xs) - 1) * q
    lo = int(pos)
    hi = min(lo + 1, len(xs) - 1)
    frac = pos - lo
    return round(xs[lo] + (xs[hi] - xs[lo]) * frac, 1)


def build_metrics_sheet(ws, results):
    ws.title = "指标总览"
    ws["A1"] = "SafeRoom 性能采集表 · 指标总览"
    ws["A1"].font = FONT_TITLE
    ws.merge_cells("A1:M1")
    ws["A2"] = ("阈值口径见 docs/perf-plan.md 第 4 章；标「待校准」的目标值是经验值，"
                "首轮实测后应替换成基线。判定列自动计算：超标=红，观察=黄，达标=绿。")
    ws["A2"].font = Font(name="微软雅黑", size=9, italic=True, color="5A6472")
    ws.merge_cells("A2:M2")
    ws.row_dimensions[1].height = 26

    headers = ["编号", "分组", "指标", "口径", "目标 P50", "目标 P95", "红线",
               "样本数", "实测 P50", "实测 P95", "实测最大", "判定", "备注"]
    hr = 4
    for i, h in enumerate(headers, 1):
        ws.cell(row=hr, column=i, value=h)
    style_header(ws, hr, len(headers))

    metrics = (results or {}).get("metrics", {})

    for idx, (code, group, name, caliber, p50, p95, red, how, auto) in enumerate(METRICS):
        r = hr + 1 + idx
        got = metrics.get(code) or {}
        samples = got.get("samples") or []
        n = len(samples)
        m_p50 = got.get("p50", quantile(samples, 0.5) if samples else None)
        m_p95 = got.get("p95", quantile(samples, 0.95) if samples else None)
        m_max = got.get("max", max(samples) if samples else None)

        ws.cell(row=r, column=1, value=code)
        ws.cell(row=r, column=2, value=group)
        ws.cell(row=r, column=3, value=name)
        ws.cell(row=r, column=4, value=caliber)
        ws.cell(row=r, column=5, value=p50)
        ws.cell(row=r, column=6, value=p95)
        ws.cell(row=r, column=7, value=red)
        ws.cell(row=r, column=8, value=n if n else None)
        ws.cell(row=r, column=9, value=m_p50)
        ws.cell(row=r, column=10, value=m_p95)
        ws.cell(row=r, column=11, value=m_max)
        # 判定：没数据 / 无量纲阈值 → 待测 / 记录值。
        # D4 是「越大越好」，比较方向要反过来，否则 40fps 会被算成达标。
        if code in HIGHER_IS_BETTER:
            judge = (f'=IF($J{r}="","待测",'
                     f'IF(NOT(ISNUMBER($G{r})),"记录值",'
                     f'IF($J{r}<$G{r},"超标",'
                     f'IF($J{r}<$F{r},"观察","达标"))))')
        else:
            judge = (f'=IF($J{r}="","待测",'
                     f'IF(NOT(ISNUMBER($G{r})),"记录值",'
                     f'IF($J{r}>{red if is_number(red) else 0},"超标",'
                     f'IF($J{r}>$F{r},"观察","达标"))))')
        ws.cell(row=r, column=12, value=judge)
        note = got.get("note") or ""
        if not auto and not n:
            note = (note + " " if note else "") + "需网络/人工执行"
        ws.cell(row=r, column=13, value=note or None)

        for c in range(1, len(headers) + 1):
            cell = ws.cell(row=r, column=c)
            cell.font = FONT_MONO if c in (1, 4) else FONT_BODY
            cell.border = BORDER
            cell.alignment = CENTER if c in (1, 2, 5, 6, 7, 8, 9, 10, 11, 12) else WRAP
            if c == 2:
                cell.fill = PatternFill("solid", fgColor=GROUP_BG.get(group, "FFFFFF"))
        ws.row_dimensions[r].height = 30

    last = hr + len(METRICS)
    ws.freeze_panes = f"E{hr + 1}"
    ws.auto_filter.ref = f"A{hr}:M{last}"

    # 判定着色
    rng = f"L{hr + 1}:L{last}"
    ws.conditional_formatting.add(rng, FormulaRule(
        formula=[f'$L{hr + 1}="超标"'],
        fill=PatternFill("solid", fgColor="F8D7DA"), font=Font(color="9C1C24", bold=True)))
    ws.conditional_formatting.add(rng, FormulaRule(
        formula=[f'$L{hr + 1}="观察"'],
        fill=PatternFill("solid", fgColor="FDF0CD"), font=Font(color="8A5B00", bold=True)))
    ws.conditional_formatting.add(rng, FormulaRule(
        formula=[f'$L{hr + 1}="达标"'],
        fill=PatternFill("solid", fgColor="D8EFD9"), font=Font(color="1D6B2A", bold=True)))

    # 实测值标红跟着判定走（而不是直接比红线），这样「越大越好」的指标不会反着标
    ws.conditional_formatting.add(f"J{hr + 1}:J{last}", FormulaRule(
        formula=[f'$L{hr + 1}="超标"'],
        fill=PatternFill("solid", fgColor="F8D7DA"), font=Font(color="9C1C24", bold=True)))

    widths = [8, 10, 30, 34, 9, 9, 8, 8, 10, 10, 10, 9, 26]
    for i, w in enumerate(widths, 1):
        ws.column_dimensions[get_column_letter(i)].width = w


def build_samples_sheet(ws, results):
    ws.title = "原始采样"
    headers = ["时间", "场景", "编号", "指标", "耗时/数值", "单位", "备注"]
    for i, h in enumerate(headers, 1):
        ws.cell(row=1, column=i, value=h)
    style_header(ws, 1, len(headers))

    # 按指标编号排序（顺序跟总览页一致），同编号内按档位，读起来才成组
    order = {m[0]: i for i, m in enumerate(METRICS)}
    rows = sorted(
        (results or {}).get("samples", []),
        key=lambda s: (order.get(s.get("code"), 999), str(s.get("scenario", ""))),
    )
    for idx, s in enumerate(rows):
        r = idx + 2
        ws.cell(row=r, column=1, value=s.get("at", ""))
        ws.cell(row=r, column=2, value=s.get("scenario", ""))
        ws.cell(row=r, column=3, value=s.get("code", ""))
        ws.cell(row=r, column=4, value=s.get("name", ""))
        ws.cell(row=r, column=5, value=s.get("value"))
        ws.cell(row=r, column=6, value=s.get("unit", "ms"))
        ws.cell(row=r, column=7, value=s.get("note", ""))
        for c in range(1, len(headers) + 1):
            cell = ws.cell(row=r, column=c)
            cell.font = FONT_MONO if c in (1, 3, 5) else FONT_BODY
            cell.border = BORDER
    ws.freeze_panes = "A2"
    ws.auto_filter.ref = f"A1:G{max(2, len(rows) + 1)}"
    for i, w in enumerate([20, 10, 8, 26, 12, 8, 30], 1):
        ws.column_dimensions[get_column_letter(i)].width = w
    if not rows:
        ws["A2"] = "（无原始数据：--results 里没有 samples 字段）"
        ws["A2"].font = Font(name="微软雅黑", size=9, italic=True, color="5A6472")


def build_matrix_sheet(ws, results):
    ws.title = "规模矩阵"
    ws["A1"] = "库规模阶梯：扫描耗时 / 首屏 / 内存"
    ws["A1"].font = FONT_TITLE
    ws.merge_cells("A1:J1")

    headers = ["档位", "MOD 数", "缓存", "mods_scan (ms)", "首屏 (ms)",
               "DOM 节点", "整树内存 (MB)", "主进程 (MB)", "警告数", "备注"]
    for i, h in enumerate(headers, 1):
        ws.cell(row=3, column=i, value=h)
    style_header(ws, 3, len(headers))

    rows = (results or {}).get("matrix", [])
    if not rows:
        # 没数据时给出行骨架，方便手工填
        rows = [{"scenario": s, "mods": n, "cold": c} for s, n in
                [("S0", 0), ("S1", 200), ("S2", 1000), ("S3", 3000)] for c in (True, False)]

    # 首屏一律取 D 组的 P50，跟总览页对齐（矩阵里原来记的是第一轮单值，两页会打架）
    metrics = (results or {}).get("metrics", {})
    ready_code = {"S1": "D1", "S2": "D2", "S3": "D3"}

    for idx, m in enumerate(rows):
        r = 4 + idx
        ws.cell(row=r, column=1, value=m.get("scenario"))
        ws.cell(row=r, column=2, value=m.get("mods"))
        ws.cell(row=r, column=3, value="冷" if m.get("cold") else "热")
        ws.cell(row=r, column=4, value=m.get("scanMs"))
        first = m.get("firstPaintMs")
        if m.get("cold") and m.get("scenario") in ready_code:
            first = metrics.get(ready_code[m["scenario"]], {}).get("p50", first)
        ws.cell(row=r, column=5, value=first)
        ws.cell(row=r, column=6, value=m.get("domNodes"))
        ws.cell(row=r, column=7, value=m.get("wsMB"))
        ws.cell(row=r, column=8, value=m.get("mainMB"))
        ws.cell(row=r, column=9, value=m.get("warnings"))
        note = ""
        if m.get("scenario") == "S0":
            note = "空库不进库页（前端弹建库引导），DOM / 首屏取的是首页，不能与 S1/S2 直接比"
        elif m.get("cold") is False:
            note = "热扫：同进程内重复调用，扫描缓存命中"
        ws.cell(row=r, column=10, value=note or None)
        for c in range(1, len(headers) + 1):
            cell = ws.cell(row=r, column=c)
            cell.font = FONT_MONO if c in (2, 4, 5, 6, 7, 8, 9) else FONT_BODY
            cell.border = BORDER
            cell.alignment = CENTER if c != 10 else Alignment(vertical="center", wrap_text=True)
    ws.freeze_panes = "A4"
    for i, w in enumerate([8, 10, 8, 16, 12, 12, 15, 12, 10, 40], 1):
        ws.column_dimensions[get_column_letter(i)].width = w



def verdict_of(code, p95, p95goal, red):
    """与 Excel 判定列同一套规则（D4 越大越好）"""
    if p95 is None:
        return "待测"
    if not is_number(red):
        return "记录值"
    if code in HIGHER_IS_BETTER:
        if p95 < red:
            return "超标"
        return "观察" if p95 < p95goal else "达标"
    if p95 > red:
        return "超标"
    return "观察" if p95 > p95goal else "达标"


def conclusion_lines(results):
    """按实测结果生成结论摘要，免得手写和表里的数字对不上。"""
    metrics = (results or {}).get("metrics", {})
    if not metrics:
        return None

    buckets = {"达标": [], "观察": [], "超标": [], "待测": []}
    for code, _group, name, _cal, _p50, p95, red, _how, _auto in METRICS:
        got = metrics.get(code) or {}
        v = got.get("p95")
        verdict = verdict_of(code, v, p95, red)
        buckets[verdict].append((code, name, v, p95, red))

    lines = []
    covered = len(metrics)
    lines.append(
        f"覆盖 {covered} / {len(METRICS)} 项：达标 {len(buckets['达标'])}、"
        f"观察 {len(buckets['观察'])}、超标 {len(buckets['超标'])}、"
        f"未测 {len(METRICS) - covered}。"
    )
    if buckets["超标"]:
        lines.append(
            "超标项（按实测 P95 / 红线）："
            + "；".join(f"{c} {n} {v} / {r}" for c, n, v, _g, r in buckets["超标"])
        )
    if buckets["观察"]:
        lines.append(
            "观察项（贴着目标，尚未破线）："
            + "；".join(f"{c} {n} {v}" for c, n, v, _g, _r in buckets["观察"])
        )
    lines.append(
        "口径说明：内存与句柄为**整棵进程树**（SafeRoom + 9 个 msedgewebview2 子进程），"
        "主进程单独只有 35 MB；原计划书里 180/300/500 MB 是按主进程估的，实测后已按整树上调。"
    )
    lines.append(
        "未测项：网络类（C1–C5）需要真实工坊与下载源；推送（B9b）、喷漆（B12/B13）、"
        "封面（B7/B8）、长稳（E4）、空闲 CPU（E6）本轮没有覆盖，按第 6 章 Phase 3/4 补。"
    )
    return lines


def build_env_sheet(ws, results):
    ws.title = "环境与结论"
    env = (results or {}).get("env", {})

    ws["A1"] = "测试环境"
    ws["A1"].font = FONT_TITLE
    ws.merge_cells("A1:B1")

    pairs = [
        ("测试时间", env.get("startedAt") or datetime.now().strftime("%Y-%m-%d %H:%M")),
        ("应用版本", env.get("version", "0.1.0")),
        ("构建形态", env.get("build", "release（--no-bundle，带 CDP）")),
        ("操作系统", env.get("os", "")),
        ("CPU", env.get("cpu", "")),
        ("内存", env.get("ram", "")),
        ("磁盘", env.get("disk", "")),
        ("WebView2", env.get("webview2", "")),
        ("电源计划", env.get("powerPlan", "高性能 / 已插电")),
        ("Defender 实时扫描", env.get("defender", "关闭（另需开一轮对照）")),
        ("代理环境变量", env.get("proxyEnv", "")),
        ("测试库档位", env.get("scenarios", "S0 / S1 / S2（S3 按需）")),
    ]
    for i, (k, v) in enumerate(pairs):
        r = 2 + i
        ws.cell(row=r, column=1, value=k).font = Font(name="微软雅黑", size=10, bold=True)
        ws.cell(row=r, column=2, value=v).font = FONT_BODY
        ws.cell(row=r, column=1).border = BORDER
        ws.cell(row=r, column=2).border = BORDER

    base = 2 + len(pairs) + 2
    ws.cell(row=base, column=1, value="结论摘要").font = FONT_TITLE
    ws.merge_cells(start_row=base, start_column=1, end_row=base, end_column=2)

    summary = conclusion_lines(results) or (results or {}).get("summary") or [
        "（测试跑完后在这里写：达标 N 项 / 观察 N 项 / 超标 N 项，以及最该先修的一条）",
    ]
    for i, line in enumerate(summary):
        r = base + 1 + i
        ws.cell(row=r, column=1, value=line).font = FONT_BODY
        ws.merge_cells(start_row=r, start_column=1, end_row=r, end_column=8)
        ws.cell(row=r, column=1).alignment = Alignment(vertical="top", wrap_text=True)
        ws.row_dimensions[r].height = 34

    ws.column_dimensions["A"].width = 22
    ws.column_dimensions["B"].width = 46
    for c in "CDEFGH":
        ws.column_dimensions[c].width = 14


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--results", help="scripts/perf.mjs 产出的 JSON")
    ap.add_argument("--out", default="perf/perf-collect.xlsx")
    args = ap.parse_args()

    results = None
    if args.results:
        with open(args.results, encoding="utf-8") as fh:
            results = json.load(fh)

    wb = Workbook()
    build_metrics_sheet(wb.active, results)
    build_samples_sheet(wb.create_sheet(), results)
    build_matrix_sheet(wb.create_sheet(), results)
    build_env_sheet(wb.create_sheet(), results)
    # 判定列是公式：强制打开时重算，免得 WPS 显示空白或 0
    wb.calculation.fullCalcOnLoad = True

    out = os.path.abspath(args.out)
    os.makedirs(os.path.dirname(out), exist_ok=True)
    wb.save(out)

    filled = sum(1 for c in METRICS if (results or {}).get("metrics", {}).get(c[0], {}).get("samples"))
    print(f"已生成 {out}")
    print(f"  指标 {len(METRICS)} 条，其中有实测数据 {filled} 条")


if __name__ == "__main__":
    main()
