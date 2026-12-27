//! 下载页（对应主线 `src/views/DownloadsView.vue`）：出口切换、批量操作、概况、任务列表。
//!
//! 所有视觉参数（字号 / 行高 / 字距 / 间距 / 圆角 / 配色 / 文案）逐项对齐主线
//! `DownloadsView.vue` 的模板与样式；进行中 / 历史两类卡片、合集子项列表、
//! 分段进度条（`chunks` → `lanes`）与出口徽标语义均按主线脚本复刻。

use std::collections::HashMap;
use std::f32::consts::FRAC_PI_2;

use rune::{
    Color, Cycle, El, Icon, ScrollSpec, Shadow, TextStyle, Tx, col, el, hex, icon, row, text,
};
use rune_kit::Kit;

use crate::App;
use crate::data::{ChunkProgress, DownloadItem, DownloadTask, download_active, format_relative};
use crate::dlq;
use crate::icons::{
    ALERT, CHECK, CHEVRON_LEFT, CHEVRON_RIGHT, CLOCK, COPY, DOWNLOAD, PAUSE, PLAY, REFRESH, TRASH,
    VERIFY, VPK, WORKSHOP, X,
};
use crate::theme::tok;
use crate::theme::{BtnKind, button, fmt_size};

fn faint_c() -> Color {
    tok::text3()
}
fn text2_c() -> Color {
    tok::text2()
}
fn border_c() -> Color {
    tok::border()
}

/// 统一色板的「样式上下文」：
/// - `egress`：当前下载出口（follow / direct / proxy / cdn），出口徽标给排队 / 暂停任务做预告；
/// - `strategy`：下载策略（segmented / queue），分段进度条的合并方式与 tooltip 用；
/// - `children`：历史记录里带 `parent` 的子任务（合集子项的实时状态从它们身上取）。
struct Ctx<'a> {
    egress: &'a str,
    strategy: &'a str,
    children: HashMap<String, DownloadTask>,
}

fn ctx_of(s: &App) -> Ctx<'_> {
    let mut children = HashMap::new();
    for t in &s.downloads {
        if t.parent.is_some() {
            children.insert(t.key.clone(), t.clone());
        }
    }
    Ctx {
        egress: s.settings.download_egress.as_deref().unwrap_or("follow"),
        strategy: s.settings.download_strategy.as_deref().unwrap_or("queue"),
        children,
    }
}

fn child_of<'c>(cx: &'c Ctx, item: &DownloadItem) -> Option<&'c DownloadTask> {
    item.task_key.as_deref().and_then(|k| cx.children.get(k))
}

// ---------------------------------------------------------------------------
// 小工具：数字 / 时间 / 颜色
// ---------------------------------------------------------------------------

/// 主线 `formatBytes`（浮点输入按 `Math.round` 后走整数版）
fn fmt_size_f(v: f64) -> String {
    if !v.is_finite() || v <= 0.0 {
        return "0 B".to_owned();
    }
    fmt_size(v.round() as u64)
}

/// 秒数 → 人话（对应主线 `humanEta`）
fn human_eta(seconds: u64) -> String {
    if seconds == 0 {
        return "即将完成".to_owned();
    }
    if seconds < 60 {
        return format!("{seconds} 秒");
    }
    let m = seconds / 60;
    if m < 60 {
        return format!("{} 分 {} 秒", m, seconds % 60);
    }
    format!("{} 小时 {} 分", m / 60, m % 60)
}

fn hsl_hex(h: f32, s: f32, l: f32) -> String {
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let hp = ((h % 360.0) + 360.0) % 360.0 / 60.0;
    let x = c * (1.0 - (hp % 2.0 - 1.0).abs());
    let (r1, g1, b1) = match hp as i32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = l - c / 2.0;
    let to = |v: f32| ((v + m).clamp(0.0, 1.0) * 255.0).round() as u8;
    format!("#{:02x}{:02x}{:02x}", to(r1), to(g1), to(b1))
}

/// `--accent-grad`：主线是 `linear-gradient(90deg, accent, accent-bright)`（从左到右）
fn accent_grad_el() -> El {
    let (g1, g2) = crate::theme::accent_grad(&crate::theme::cur());
    el().linear_gradient(FRAC_PI_2, [(0.0, g1), (1.0, g2)])
}

// ---------------------------------------------------------------------------
// 状态 / 进度 / 子项的纯函数（对齐主线脚本）
// ---------------------------------------------------------------------------

const MOVING_TEXT: [(&str, &str); 4] = [
    ("resolving", "解析直链…"),
    ("downloading", "下载中…"),
    ("copying", "本地复制…"),
    ("verifying", "校验文件…"),
];

const RUNNING_STATUS: [&str; 6] = [
    "queued",
    "resolving",
    "downloading",
    "copying",
    "verifying",
    "grouping",
];

fn item_status(cx: &Ctx, item: &DownloadItem) -> String {
    child_of(cx, item)
        .map(|c| c.status.clone())
        .unwrap_or_else(|| item.status.clone())
}

fn item_done_bytes(cx: &Ctx, item: &DownloadItem) -> u64 {
    if item_status(cx, item) == "done" {
        item.bytes_total
    } else {
        child_of(cx, item).map(|c| c.bytes_done).unwrap_or(0)
    }
}

/// 子项进度百分比；排队 / 解析 / 取消 / 失败时没有意义，返回 None 显示「—」
fn item_percent(cx: &Ctx, item: &DownloadItem) -> Option<f64> {
    let status = item_status(cx, item);
    if status == "done" {
        return Some(100.0);
    }
    if matches!(status.as_str(), "queued" | "canceled" | "error") {
        return None;
    }
    let child = child_of(cx, item);
    if let Some(c) = child.filter(|c| c.status == "verifying") {
        return Some(c.percent.unwrap_or(0.0).clamp(0.0, 100.0));
    }
    let total = if item.bytes_total > 0 {
        item.bytes_total
    } else {
        child.map(|c| c.bytes_total).unwrap_or(0)
    };
    if total == 0 {
        return None;
    }
    Some(((item_done_bytes(cx, item) as f64 / total as f64) * 100.0).clamp(0.0, 99.5))
}

/// 子项那一格的大小：没下完是「已下 / 总」，下完了只留一个数
fn item_size_text(cx: &Ctx, item: &DownloadItem) -> String {
    if item_status(cx, item) == "done" || item.bytes_total == 0 {
        return fmt_size(item.bytes_total);
    }
    format!(
        "{} / {}",
        fmt_size(item_done_bytes(cx, item)),
        fmt_size(item.bytes_total)
    )
}

fn item_state_text(status: &str) -> &'static str {
    match status {
        "queued" => "排队",
        "resolving" => "解析",
        "downloading" => "下载中",
        "copying" => "复制中",
        "verifying" => "校验",
        "grouping" => "准备中",
        "done" => "完成",
        "paused" => "暂停",
        "error" => "失败",
        "canceled" => "已取消",
        _ => "",
    }
}

fn item_icon(status: &str) -> &'static Icon {
    match status {
        "done" => &CHECK,
        "error" => &ALERT,
        "canceled" => &X,
        "paused" => &PAUSE,
        "queued" => &CLOCK,
        "verifying" => &VERIFY,
        "copying" => &COPY,
        _ => &DOWNLOAD,
    }
}

fn item_can_retry(cx: &Ctx, item: &DownloadItem) -> bool {
    let status = item_status(cx, item);
    item.task_key.is_some() && (status == "error" || status == "canceled")
}

fn done_item_count(cx: &Ctx, task: &DownloadTask) -> usize {
    task.items
        .iter()
        .filter(|it| item_status(cx, it) == "done")
        .count()
}

/// 「部分失败」：合集里有下成的、也有没下成的
fn is_partial(cx: &Ctx, task: &DownloadTask) -> bool {
    !task.items.is_empty() && task.status == "error" && done_item_count(cx, task) > 0
}

fn fail_item_count(cx: &Ctx, task: &DownloadTask) -> usize {
    task.items
        .iter()
        .filter(|it| matches!(item_status(cx, it).as_str(), "error" | "canceled"))
        .count()
}

/// 原版 `statusText`
fn status_text(cx: &Ctx, task: &DownloadTask) -> &'static str {
    if is_partial(cx, task) {
        return "部分失败";
    }
    match task.status.as_str() {
        "queued" => "排队中",
        "resolving" => "解析直链",
        "downloading" => "下载中",
        "copying" => "本地复制",
        "verifying" => "校验文件",
        "grouping" => "整个合集下载",
        "paused" => "已暂停",
        "done" => "已完成",
        "canceled" => {
            if task.message.as_deref().unwrap_or("").contains("中断") {
                "已中断"
            } else {
                "已取消"
            }
        }
        _ => "失败",
    }
}

fn status_class<'c>(cx: &Ctx, task: &'c DownloadTask) -> &'c str {
    if is_partial(cx, task) {
        "partial"
    } else {
        task.status.as_str()
    }
}

fn total_bytes_of(_cx: &Ctx, task: &DownloadTask) -> u64 {
    if task.items.is_empty() {
        return task.bytes_total;
    }
    if task.bytes_total > 0 {
        task.bytes_total
    } else {
        task.items.iter().map(|it| it.bytes_total).sum()
    }
}

fn done_bytes_of(cx: &Ctx, task: &DownloadTask) -> u64 {
    if task.items.is_empty() {
        return task.bytes_done;
    }
    task.items
        .iter()
        .map(|it| item_done_bytes(cx, it))
        .sum()
}

fn message_of(cx: &Ctx, task: &DownloadTask) -> String {
    let msg = || task.message.clone().unwrap_or_default();
    if task.items.is_empty() {
        return msg();
    }
    for it in &task.items {
        let st = item_status(cx, it);
        if let Some((_, text)) = MOVING_TEXT.iter().find(|(k, _)| *k == st) {
            return (*text).to_owned();
        }
    }
    msg()
}

/// 进度行左边那句话：暂停时补回「已暂停 · 已下 / 总量」
fn progress_of(cx: &Ctx, task: &DownloadTask) -> String {
    if task.status != "paused" {
        return message_of(cx, task);
    }
    let total = total_bytes_of(cx, task);
    if total == 0 {
        return message_of(cx, task);
    }
    let chunked: u64 = task.chunks.iter().map(|c| c.done).sum();
    let done = total.min(done_bytes_of(cx, task).max(chunked));
    format!("已暂停 · {} / {}", fmt_size(done), fmt_size(total))
}

/// 这条任务此刻的下载速度（合集靠子任务累加）
fn speed_of(cx: &Ctx, task: &DownloadTask) -> f64 {
    if let Some(v) = task.speed.filter(|v| *v > 0.0) {
        return v;
    }
    if task.items.is_empty() {
        return 0.0;
    }
    let mut sum = 0.0f64;
    for item in &task.items {
        let status = item_status(cx, item);
        if !matches!(status.as_str(), "done" | "error" | "canceled") {
            sum += child_of(cx, item).and_then(|c| c.speed).unwrap_or(0.0);
        }
    }
    sum
}

fn eta(cx: &Ctx, task: &DownloadTask) -> String {
    let speed = speed_of(cx, task);
    let total = total_bytes_of(cx, task);
    if speed <= 0.0 || total == 0 {
        return "—".to_owned();
    }
    let left = total.saturating_sub(done_bytes_of(cx, task));
    human_eta((left as f64 / speed).round() as u64)
}

fn percent_of(cx: &Ctx, task: &DownloadTask) -> f64 {
    if task.status == "done" {
        return 100.0;
    }
    if task.status == "verifying" {
        return task.percent.unwrap_or(0.0).clamp(0.0, 100.0);
    }
    if !task.items.is_empty() {
        let total = total_bytes_of(cx, task);
        if total == 0 {
            return 0.0;
        }
        return ((done_bytes_of(cx, task) as f64 / total as f64) * 100.0).clamp(0.0, 99.5);
    }
    if task.bytes_total == 0 {
        return 0.0;
    }
    task.percent.unwrap_or(0.0).clamp(0.0, 99.5)
}

/// 合集任务的概况：「1.1 GB / 1.1 GB · 4/4 完成」
fn group_summary(cx: &Ctx, task: &DownloadTask) -> String {
    let done = task
        .items
        .iter()
        .filter(|i| item_status(cx, i) == "done")
        .count();
    let total = total_bytes_of(cx, task);
    let mut parts: Vec<String> = Vec::new();
    if total > 0 {
        parts.push(format!(
            "{} / {}",
            fmt_size(done_bytes_of(cx, task)),
            fmt_size(total)
        ));
    }
    parts.push(format!("{}/{} 完成", done, task.items.len()));
    parts.join(" · ")
}

fn start_ms(cx: &Ctx, task: &DownloadTask) -> Option<u64> {
    if let Some(s) = task.started_at {
        return Some(s);
    }
    if task.items.is_empty() {
        return None;
    }
    task.items
        .iter()
        .filter_map(|it| child_of(cx, it).and_then(|c| c.started_at))
        .filter(|v| *v > 0)
        .min()
}

/// 完成任务的耗时（秒）；算不出来时返回 None
fn elapsed_seconds(cx: &Ctx, task: &DownloadTask) -> Option<f64> {
    let start = start_ms(cx, task)?;
    let end = task.finished_at?;
    if end <= start {
        return None;
    }
    let ms = end - start;
    (ms > 500).then(|| ms as f64 / 1000.0)
}

/// 完成文案：剥掉老记录里写进 message 的「用时 413.2s」
fn done_message(task: &DownloadTask) -> String {
    let raw = task.message.clone().unwrap_or_default();
    let trimmed = raw.trim();
    let stripped: Option<&str> = (|| {
        let t = trimmed.trim_end();
        let t = t.strip_suffix('s')?;
        let t = t.trim_end();
        let digits = t.len() - t.trim_end_matches(|c: char| c.is_ascii_digit() || c == '.').len();
        if digits == 0 {
            return None;
        }
        let t = t[..t.len() - digits].trim_end();
        let t = t.strip_suffix("用时")?;
        let t = t.trim_end();
        let t = t.strip_suffix('，').or_else(|| t.strip_suffix(',')).unwrap_or(t);
        Some(t.trim_end())
    })();
    match stripped {
        Some(s) => s.to_owned(),
        None => trimmed.to_owned(),
    }
}

/// 完成后收尾统计：平均速度与总耗时
fn done_stat(cx: &Ctx, task: &DownloadTask) -> String {
    let Some(secs) = elapsed_seconds(cx, task) else {
        return String::new();
    };
    if secs <= 0.0 {
        return String::new();
    }
    let d = done_bytes_of(cx, task);
    let bytes = if d > 0 { d } else { task.bytes_total };
    if bytes == 0 {
        return String::new();
    }
    format!(
        "平均 {}/s · 用时 {}",
        fmt_size_f(bytes as f64 / secs),
        human_eta(secs.round() as u64)
    )
}

fn has_chunks(task: &DownloadTask) -> bool {
    if task.status == "verifying" {
        return false;
    }
    task.chunks.len() >= 2
}

fn chunk_len(c: &ChunkProgress) -> u64 {
    c.end.saturating_sub(c.start).saturating_add(1).max(1)
}

fn chunk_pct(c: &ChunkProgress, task: &DownloadTask) -> f32 {
    if task.status == "done" || c.status == "done" {
        return 100.0;
    }
    ((c.done as f64 / chunk_len(c) as f64) * 100.0).clamp(0.0, 100.0) as f32
}

struct Lane {
    pct: f32,
    status: String,
}

/// 分块 → 进度条上的格子（对齐主线 `lanesOf`）
fn lanes_of(cx: &Ctx, task: &DownloadTask, limit: usize) -> Vec<Lane> {
    let chunks = &task.chunks;
    if chunks.is_empty() {
        return Vec::new();
    }
    if cx.strategy == "segmented" {
        return chunks
            .iter()
            .map(|c| Lane {
                pct: chunk_pct(c, task),
                status: c.status.clone(),
            })
            .collect();
    }
    let per = ((chunks.len() + limit - 1) / limit.max(1)).max(1);
    let mut lanes = Vec::new();
    let mut i = 0usize;
    while i < chunks.len() {
        let end = (i + per).min(chunks.len());
        let group = &chunks[i..end];
        let done: u64 = group.iter().map(|c| c.done).sum();
        let len: u64 = group.iter().map(chunk_len).sum();
        let finished =
            task.status == "done" || group.iter().all(|c| c.done >= chunk_len(c));
        let running = !finished && done > 0;
        let pct = if finished {
            100.0
        } else {
            ((done as f64 / len.max(1) as f64) * 100.0).min(100.0) as f32
        };
        lanes.push(Lane {
            pct,
            status: if finished {
                "done".to_owned()
            } else if running {
                "running".to_owned()
            } else {
                "waiting".to_owned()
            },
        });
        i += per;
    }
    lanes
}

/// 子项那条 84px 窄进度条里的分块（最多 10 格）
fn item_lanes(cx: &Ctx, item: &DownloadItem) -> Vec<Lane> {
    match child_of(cx, item) {
        Some(child) if has_chunks(child) => lanes_of(cx, child, 10),
        _ => Vec::new(),
    }
}

// ---------------------------------------------------------------------------
// 出口徽标
// ---------------------------------------------------------------------------

struct EgressChip {
    cls: &'static str,
    text: String,
}

/// 任务卡上的出口徽标（对齐主线 `egressChip`）
fn egress_info(cx: &Ctx, task: &DownloadTask) -> EgressChip {
    let has_node = |c: &DownloadTask| {
        c.cdn == Some(true)
            || c.cdn_ip
                .as_deref()
                .map(|s| !s.is_empty())
                .unwrap_or(false)
    };
    let is_group = task.parent.is_none() && !task.items.is_empty();
    let on_cdn = if is_group {
        let kids: Vec<&DownloadTask> = task
            .items
            .iter()
            .filter_map(|i| child_of(cx, i))
            .collect();
        if kids.is_empty() {
            has_node(task)
        } else {
            let live: Vec<&&DownloadTask> = kids
                .iter()
                .filter(|c| !matches!(c.status.as_str(), "done" | "error" | "canceled"))
                .collect();
            if live.is_empty() {
                kids.iter().any(|c| has_node(c))
            } else {
                live.iter().any(|c| has_node(c))
            }
        }
    } else {
        has_node(task)
    };
    if is_group && on_cdn {
        return EgressChip {
            cls: "cdn",
            text: "IP 优选".to_owned(),
        };
    }
    if let Some(ip) = task.cdn_ip.as_deref().filter(|s| !s.is_empty()) {
        let text = match task.cdn_geo.as_deref().filter(|s| !s.is_empty()) {
            Some(geo) => format!("节点 {geo} · {ip}"),
            None => format!("节点 {ip}"),
        };
        return EgressChip { cls: "cdn", text };
    }
    let pending = matches!(task.status.as_str(), "queued" | "paused");
    if task.proxy.as_deref().map(|s| !s.is_empty()).unwrap_or(false) {
        return EgressChip {
            cls: "proxy",
            text: "代理".to_owned(),
        };
    }
    if on_cdn || (pending && cx.egress == "cdn") {
        return EgressChip {
            cls: "cdn",
            text: "IP 优选".to_owned(),
        };
    }
    EgressChip {
        cls: "direct",
        text: "直连".to_owned(),
    }
}

/// 子项这一行的出口徽标（对齐主线 `itemEgress`；没有子任务的跳过项不显示）
fn item_egress_info(cx: &Ctx, item: &DownloadItem) -> Option<EgressChip> {
    let child = child_of(cx, item)?;
    if let Some(ip) = child.cdn_ip.as_deref().filter(|s| !s.is_empty()) {
        let text = match child.cdn_geo.as_deref().filter(|s| !s.is_empty()) {
            Some(geo) => format!("节点 {geo} · {ip}"),
            None => format!("节点 {ip}"),
        };
        return Some(EgressChip { cls: "cdn", text });
    }
    if child.proxy.as_deref().map(|s| !s.is_empty()).unwrap_or(false) {
        return Some(EgressChip {
            cls: "proxy",
            text: "代理".to_owned(),
        });
    }
    let pending = matches!(child.status.as_str(), "queued" | "paused");
    if child.cdn == Some(true) || (pending && cx.egress == "cdn") {
        return Some(EgressChip {
            cls: "cdn",
            text: "IP 优选".to_owned(),
        });
    }
    Some(EgressChip {
        cls: "direct",
        text: "直连".to_owned(),
    })
}

// ---------------------------------------------------------------------------
// 徽章样式（`.chip` 家族）
// ---------------------------------------------------------------------------

#[derive(Clone, Copy)]
struct Tone {
    fg: Color,
    bg: Color,
    border: Color,
    dashed: bool,
}

fn tone(fg: Color, bg: Color, border: Color) -> Tone {
    Tone {
        fg,
        bg,
        border,
        dashed: false,
    }
}

/// 状态徽章配色（`.chip.done / .error / .partial / .paused / .gone / .verifying / .canceled`）
fn status_tone(cls: &str) -> Tone {
    match cls {
        "done" => tone(tok::ok_text(), tok::ok_soft(), tok::ok_line()),
        "error" => tone(tok::danger_text(), tok::danger_soft(), tok::danger_line()),
        "partial" | "paused" | "gone" => tone(tok::warn_text(), tok::warn_soft(), tok::warn_line()),
        "verifying" => tone(tok::info_text(), tok::info_soft(), tok::info_line()),
        "canceled" => tone(tok::text3(), tok::fill(), tok::border()),
        _ => tone(tok::text2(), tok::fill(), tok::border()),
    }
}

/// 出口徽标配色（`.chip.cdn / .proxy / .direct`）
fn egress_tone(cls: &str) -> Tone {
    match cls {
        "cdn" => tone(tok::ok_text(), tok::ok_soft(), tok::ok_line()),
        "proxy" => Tone {
            fg: tok::accent_text(),
            bg: tok::accent_soft(),
            border: tok::accent_line(),
            dashed: true,
        },
        _ => Tone {
            fg: tok::text3(),
            bg: tok::fill_soft(),
            border: tok::border_strong(),
            dashed: true,
        },
    }
}

/// 原版 `.chip`（高 22，px 8，字号 11.5，字重 400，字距 0.2）
fn chip_base(label: &str, t: Tone) -> El {
    let mut e = row()
        .h(22.0)
        .px(8.0)
        .center_y()
        .radius(999.0)
        .fill(t.bg)
        .border(1.0, t.border)
        .border_layout()
        .child(
            text(label.to_owned())
                .font(TextStyle::new(11.5, 400.0).lh(13.75).tracking(0.2))
                .color(t.fg),
        );
    if t.dashed {
        e = e.border_dash(3.0, 3.0);
    }
    e
}

/// 原版 `.chip.cdn / .chip.proxy / .chip.direct / .chip.group / .chip.ws`
/// （高 22，px 6，字号 9.5，字重 400）
fn chip_sm(label: &str, t: Tone, tracking: f32) -> El {
    let mut e = row()
        .h(22.0)
        .px(6.0)
        .center_y()
        .radius(999.0)
        .fill(t.bg)
        .border(1.0, t.border)
        .border_layout()
        .child(
            text(label.to_owned())
                .font(TextStyle::new(9.5, 400.0).lh(11.88).tracking(tracking))
                .color(t.fg),
        );
    if t.dashed {
        e = e.border_dash(3.0, 3.0);
    }
    e
}

/// 原版 `.chip.gi-chip`（高 15，px 5，字号 9，字距 0.3）
fn chip_gi(label: &str, t: Tone) -> El {
    let mut e = row()
        .h(15.0)
        .px(5.0)
        .center_y()
        .radius(999.0)
        .fill(t.bg)
        .border(1.0, t.border)
        .border_layout()
        .child(
            text(label.to_owned())
                .font(TextStyle::new(9.0, 400.0).lh(11.25).tracking(0.3))
                .color(t.fg),
        );
    if t.dashed {
        e = e.border_dash(3.0, 3.0);
    }
    e
}

fn chip_normal(label: &str) -> El {
    chip_base(label, status_tone(""))
}

fn ws_chip() -> El {
    chip_sm(
        "创意工坊",
        tone(tok::info_text(), tok::info_soft(), tok::info_line()),
        0.6,
    )
}

fn group_chip(n: usize) -> El {
    chip_sm(
        &format!("合集 · {n} 个文件"),
        tone(tok::accent(), tok::accent_soft(), tok::accent_line()),
        0.2,
    )
}

fn gone_chip() -> El {
    chip_base("文件已不在", status_tone("gone"))
}

fn egress_chip_el(cx: &Ctx, task: &DownloadTask) -> El {
    let ec = egress_info(cx, task);
    chip_sm(&ec.text, egress_tone(ec.cls), 0.4)
}

fn status_chip(cx: &Ctx, task: &DownloadTask) -> El {
    let cls = status_class(cx, task);
    chip_base(status_text(cx, task), status_tone(cls))
}

fn mono_text(s: &str, size: f32) -> El {
    text(s.to_owned())
        .font(TextStyle::new(size, 400.0).lh(size * 1.3).mono().tracking(-0.2))
        .color(tok::text3())
}

// ---------------------------------------------------------------------------
// 按钮 / 链接 / 分隔
// ---------------------------------------------------------------------------

/// 原版 `.btn.btn-ghost.btn-sm`（高 28，px 10.5≈10+1px 边框，字号 12.5，字重 500）
fn ghost_btn(
    label: &str,
    ic: &'static Icon,
    disabled: bool,
    danger: bool,
    press: impl Fn(&mut App, &mut Tx) + 'static,
) -> El {
    let fg = if danger && !disabled {
        tok::accent_text()
    } else {
        tok::text2()
    };
    let mut b = row()
        .h(28.0)
        .px(10.0)
        .gap(7.0)
        .center_y()
        .radius(8.0)
        .border(1.0, Color::TRANSPARENT)
        .border_layout()
        .label(label.to_owned())
        .child(icon(ic, 14.0).color(fg))
        .child(
            text(label.to_owned())
                .font(TextStyle::new(12.5, 500.0).lh(15.63))
                .color(fg),
        );
    if disabled {
        b = b.opacity(0.45);
    } else {
        let hover_bg = if danger {
            tok::danger_soft()
        } else {
            tok::hover()
        };
        b = b
            .cursor(rune::Cursor::Pointer)
            .hover_fill(hover_bg)
            .on_press(press);
    }
    b
}

fn sep_line() -> El {
    el().w(1.0).h(16.0).mx(5.0).fill(border_c())
}

/// 文字链接按钮（`.done-line .link`：accent-text，11.5px）
fn link_text(label: &str, press: impl Fn(&mut App, &mut Tx) + 'static) -> El {
    row()
        .cursor(rune::Cursor::Pointer)
        .label(label.to_owned())
        .on_press(press)
        .child(
            text(label.to_owned())
                .font(TextStyle::new(11.5, 400.0).lh(15.3))
                .color(tok::accent_text()),
        )
}

fn dot() -> El {
    text("·".to_owned())
        .font(TextStyle::new(11.0, 400.0).lh(15.3))
        .color(tok::text3().alpha(0.5))
}

/// 工坊 id 小药丸（可点，去工坊解析）
fn id_link(task: &DownloadTask) -> Option<El> {
    let id = task
        .collection_id
        .as_deref()
        .or(task.workshop_id.as_deref())
        .filter(|s| !s.is_empty())?
        .to_owned();
    let id2 = id.clone();
    Some(
        row()
            .px(7.0)
            .py(1.0)
            .radius(6.0)
            .fill(tok::accent_soft())
            .border(1.0, tok::accent_line())
            .border_layout()
            .cursor(rune::Cursor::Pointer)
            .hover_border(tok::accent_text())
            .label(format!("在工坊里解析 #{id}"))
            .on_press(move |s: &mut App, tx: &mut Tx| {
                s.ws_open_item(&id2, false, tx);
                s.nav = 2;
            })
            .child(
                text(format!("#{id}"))
                    .font(TextStyle::new(11.0, 400.0).lh(15.3).mono().tracking(-0.2))
                    .color(tok::accent_text()),
            ),
    )
}

/// 「看每个文件 / 收起文件」小按钮（原版 `.items-toggle`）
fn items_toggle(key: String, open: bool, hist: bool) -> El {
    let (label, ic): (&str, &'static Icon) = if open {
        ("收起文件", &CHEVRON_LEFT)
    } else {
        ("看每个文件", &CHEVRON_RIGHT)
    };
    let mut b = row()
        .center_y()
        .gap(2.0)
        .px(5.0)
        .py(1.0)
        .radius(5.0)
        .border(1.0, border_c())
        .border_layout()
        .fill(Color::TRANSPARENT)
        .cursor(rune::Cursor::Pointer)
        .label(label.to_owned())
        .hover_fill(tok::hover())
        .hover_border(tok::border_strong())
        .on_press(move |s: &mut App, _tx: &mut Tx| s.dl_toggle_items(&key))
        .child(
            text(label.to_owned())
                .font(TextStyle::new(10.5, 400.0).lh(13.1))
                .color(faint_c()),
        )
        .child(icon(ic, 10.0).color(faint_c()));
    if hist {
        // `.task.hist .items-toggle { margin-left: 8px }`
        b = b.ml(8.0);
    }
    b
}

// ---------------------------------------------------------------------------
// 缩略图
// ---------------------------------------------------------------------------

/// 任务缩略图本地缓存目录（与 master 共用 AppData，独立子目录避免干扰）
pub fn dl_thumb_cache_dir() -> std::path::PathBuf {
    std::env::var_os("LOCALAPPDATA")
        .map(std::path::PathBuf::from)
        .unwrap_or_default()
        .join("com.saferoom.app")
        .join("rune-thumbs")
}

/// URL → 稳定缓存文件名（FNV-1a 64 位）
pub fn dl_thumb_key(url: &str) -> String {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in url.as_bytes() {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    format!("{h:016x}")
}

/// 64×64 任务缩略图：优先用任务自带的工坊封面字节，再找库里对应 MOD 的封面，最后色相兜底
fn task_thumb(
    task: &DownloadTask,
    s: &App,
    mark: Option<(u8, Color)>,
    queue_no: Option<usize>,
) -> El {
    let wid = task
        .collection_id
        .as_deref()
        .or(task.workshop_id.as_deref())
        .unwrap_or("");
    let img = task
        .thumb
        .as_deref()
        .filter(|u| !u.is_empty())
        .and_then(|url| {
            let key = format!("dl-{url}");
            let mut st = s.store.lock().ok()?;
            if let Some(hit) = st.thumb_bytes(&key, None, 64.0) {
                return Some(hit);
            }
            let path = dl_thumb_cache_dir().join(format!("{}.jpg", dl_thumb_key(url)));
            let bytes = std::fs::read(path).ok()?;
            st.thumb_bytes(&key, Some(&bytes), 64.0)
        })
        .or_else(|| {
            s.mods
                .iter()
                .find(|m| !m.archived && m.workshop_id == wid)
                .and_then(|m| {
                    s.store
                        .lock()
                        .ok()
                        .and_then(|mut st| st.thumb(&m.key, m.cover.as_deref(), 128.0))
                })
        });
    let hue = {
        let mut h: u32 = 0;
        for u in task.title.encode_utf16() {
            h = (h.wrapping_mul(31).wrapping_add(u as u32)) % 360;
        }
        h as f32
    };
    let c1 = hex(&hsl_hex(hue, 0.42, 0.62)).unwrap().alpha(0.28);
    let c2 = hex(&hsl_hex(hue + 40.0, 0.38, 0.52)).unwrap().alpha(0.16);
    let mut thumb = el()
        .w(64.0)
        .h(64.0)
        .radius(9.0)
        .clip_rounded(9.0)
        .border(1.0, border_c())
        .border_layout()
        .gradient(c1, c2);
    if let Some(im) = img {
        thumb = thumb.pixels_fit(im.pixels(), rune::SurfaceFit::Fill);
    } else {
        thumb = thumb.center().child(icon(&VPK, 20.0).color(faint_c().alpha(0.75)));
    }
    if let Some((kind, color)) = mark {
        let ic = match kind {
            1 => &CHECK,
            2 => &ALERT,
            _ => &X,
        };
        thumb = thumb.child(
            row()
                .pin(None, None, Some(4.0), Some(4.0))
                .size(18.0, 18.0)
                .radius(999.0)
                .fill(color)
                .center()
                .child(icon(ic, 12.0).color(Color::WHITE)),
        );
    }
    if let Some(no) = queue_no {
        thumb = thumb.child(
            row()
                .pin(Some(4.0), None, None, Some(4.0))
                .px(5.0)
                .py(1.0)
                .radius(4.0)
                .fill(Color::srgb_u8(18, 22, 30).alpha(0.6))
                .child(
                    text(format!("#{no}"))
                        .font(TextStyle::new(9.5, 700.0).lh(11.88))
                        .color(Color::WHITE),
                ),
        );
    }
    thumb
}

// ---------------------------------------------------------------------------
// 下载出口切换（对齐原版 `.seg` + `SlideThumb`，带滑动效果）
// ---------------------------------------------------------------------------

fn egress_seg(s: &App, k: &Kit) -> El {
    let eg = s
        .settings
        .download_egress
        .clone()
        .unwrap_or_else(|| "follow".to_owned());
    let idx = match eg.as_str() {
        "direct" => 1,
        "proxy" => 2,
        "cdn" => 3,
        _ => 0,
    };
    let labels = ["跟随", "直连", "代理", "IP 优选"];
    let anim = rune::Anim::new(rune::Curve::tween(
        0.24,
        rune::Easing::cubic(0.32, 0.72, 0.28, 1.0),
    ));
    let thumb_off = s.egress_thumb_off.smooth_with(anim);
    let thumb_w = s.egress_thumb_w.smooth_with(anim);
    let t = crate::theme::cur();
    let mut seg = row()
        .key("egress")
        .h(33.0)
        .gap(3.0)
        .px(3.0)
        .py(3.0)
        .radius(8.0)
        .fill(tok::fill())
        .border(1.0, border_c())
        .child(
            el()
                .key("egress-thumb-anchor")
                .pin(Some(0.0), Some(3.0), None, None)
                .size(0.0, 26.0)
                .on_layout_tx(|s: &mut App, r, tx| {
                    s.egress_anchor_x = Some(r[0]);
                    s.sync_egress_thumb(false);
                    tx.live_only();
                })
                .child(
                    el()
                        .key("egress-thumb")
                        .h(26.0)
                        .live_width(thumb_w)
                        .live_offset(thumb_off)
                        .radius(6.0)
                        .fill(t.seg_active)
                        .box_shadow(Shadow {
                            x: 0.0,
                            y: 1.0,
                            blur: 3.0,
                            spread: 0.0,
                            color: t.shadow.alpha(0.10),
                            inset: false,
                        })
                        .box_shadow(Shadow {
                            x: 0.0,
                            y: 0.0,
                            blur: 0.0,
                            spread: 1.0,
                            color: t.accent_line,
                            inset: true,
                        }),
                ),
        );
    for (i, label) in labels.iter().enumerate() {
        let active = i == idx;
        let fg = if active { t.accent_text } else { faint_c() };
        let mut b = row()
            .h(26.0)
            .px(10.0)
            .center_y()
            .radius(6.0)
            .cursor(rune::Cursor::Pointer)
            .label(format!("下载出口 · {label}"))
            .on_layout_tx(move |s: &mut App, r, tx| {
                s.egress_items_rect[i] = r;
                s.sync_egress_thumb(false);
                tx.live_only();
            })
            .on_press(move |s: &mut App, _tx: &mut Tx| {
                s.settings.download_egress = Some(
                    match i {
                        1 => "direct",
                        2 => "proxy",
                        3 => "cdn",
                        _ => "follow",
                    }
                    .to_owned(),
                );
                s.sync_egress_thumb(false);
            })
            .child(
                text((*label).to_owned())
                    .font(TextStyle::new(11.5, if active { 500.0 } else { 400.0 }).lh(13.75))
                    .color(fg),
            );
        if !active {
            b = b.hover_fill(tok::text().alpha(0.05));
        }
        seg = seg.child(b);
    }
    let _ = k;
    seg
}

// ---------------------------------------------------------------------------
// 页头
// ---------------------------------------------------------------------------

fn head(s: &App, active: &[DownloadTask], history: &[DownloadTask], k: &Kit) -> El {
    let lib_name = s
        .settings
        .active_library()
        .map(|l| l.name.clone())
        .unwrap_or_default();
    let sub = if lib_name.is_empty() {
        "队列里的任务会按顺序下载到当前库".to_owned()
    } else {
        format!("队列里的任务会按顺序下载到当前库（{lib_name}）")
    };
    let active_n = active.len();
    let paused = active.iter().filter(|t| t.status == "paused").count();
    let moving = active_n - paused;
    let retryable = history
        .iter()
        .filter(|t| matches!(t.status.as_str(), "error" | "canceled"))
        .count();
    let history_n = history.len();
    row()
        .w_full()
        .items_start()
        .justify_between()
        .gap(16.0)
        .flex_wrap()
        .mb(16.0)
        .child(
            col()
                .gap(4.0)
                .min_w(0.0)
                .child(
                    text("下载")
                        .font(TextStyle::new(21.0, 700.0).lh(28.06).tracking(0.4))
                        .color(tok::text()),
                )
                .child(
                    text(sub)
                        .font(TextStyle::new(12.0, 400.0).lh(15.81))
                        .color(tok::text3()),
                ),
        )
        .child(
            row()
                .gap(4.0)
                .center_y()
                .child(egress_seg(s, k))
                .child(sep_line())
                .child(ghost_btn(
                    "全部开始",
                    &PLAY,
                    paused == 0,
                    false,
                    |s: &mut App, _tx: &mut Tx| s.resume_all_downloads(),
                ))
                .child(ghost_btn(
                    "全部暂停",
                    &PAUSE,
                    moving == 0,
                    false,
                    |s: &mut App, _tx: &mut Tx| s.pause_all_downloads(),
                ))
                .child(ghost_btn(
                    "全部取消",
                    &X,
                    active_n == 0,
                    true,
                    |s: &mut App, _tx: &mut Tx| s.open_cancel_all_confirm(),
                ))
                .child(sep_line())
                .child(ghost_btn(
                    "全部重试",
                    &REFRESH,
                    retryable == 0,
                    false,
                    |s: &mut App, _tx: &mut Tx| s.retry_all_downloads(),
                ))
                .child(ghost_btn(
                    "清空已完成",
                    &TRASH,
                    history_n == 0,
                    false,
                    |s: &mut App, _tx: &mut Tx| s.open_clear_downloads_confirm(),
                )),
        )
}

// ---------------------------------------------------------------------------
// 概况卡
// ---------------------------------------------------------------------------

fn summary_live(cx: &Ctx, running: &[&DownloadTask], paused: usize) -> El {
    let mut live = row().min_w(0.0).center_y().gap(7.0);
    let base = TextStyle::new(11.5, 400.0).lh(15.3);
    if running.is_empty() {
        let msg = if paused > 0 {
            format!("已暂停 {paused} 个任务")
        } else {
            "空闲".to_owned()
        };
        return live.child(text(msg).font(base).color(tok::text3()));
    }
    let total_speed: f64 = running.iter().map(|t| speed_of(cx, t)).sum();
    let total_left: u64 = running
        .iter()
        .map(|t| {
            if t.bytes_total > 0 {
                t.bytes_total.saturating_sub(t.bytes_done)
            } else {
                0
            }
        })
        .sum();
    let total_eta = if total_speed > 0.0 && total_left > 0 {
        human_eta((total_left as f64 / total_speed).round() as u64)
    } else {
        String::new()
    };
    // 呼吸绿点（breathe 1.5s：1 → 0.35 → 1）
    live = live.child(
        row()
            .size(7.0, 7.0)
            .radius(999.0)
            .fill(tok::ok())
            .box_shadow(Shadow {
                x: 0.0,
                y: 0.0,
                blur: 0.0,
                spread: 3.0,
                color: tok::ok_soft(),
                inset: false,
            })
            .cycle(Cycle {
                period: 1.5,
                phase: 0.0,
                stops: &[(0.0, 1.0), (0.5, 0.35), (1.0, 1.0)],
                still: 1.0,
                fps: 0.0,
            }),
    );
    let lead = if running.len() > 1 {
        format!("{} 个任务下载中", running.len())
    } else {
        format!("{} · {}", running[0].title, status_text(cx, running[0]))
    };
    let mut txt = row().min_w(0.0).max_w(380.0).center_y();
    if total_speed > 0.0 {
        txt = txt
            .child(
                text(format!("{lead} · "))
                    .font(base)
                    .color(text2_c())
                    .truncate(),
            )
            .child(
                text(format!("{}/s", fmt_size_f(total_speed)))
                    .font(TextStyle::new(11.5, 600.0).lh(15.3))
                    .color(tok::text()),
            );
    } else {
        txt = txt.child(text(lead).font(base).color(text2_c()).truncate());
    }
    if !total_eta.is_empty() {
        txt = txt.child(
            text(format!(" · 剩余约 {total_eta}"))
                .font(base)
                .color(text2_c()),
        );
    }
    live.child(txt)
}

fn summary(cx: &Ctx, active: &[DownloadTask], history: &[DownloadTask]) -> El {
    let done = history.iter().filter(|t| t.status == "done").count();
    let failed = history.iter().filter(|t| t.status == "error").count();
    let total_bytes: u64 = history
        .iter()
        .filter(|t| t.status == "done")
        .map(|t| t.bytes_total)
        .sum();
    let active_n = active.len();
    let paused_n = active.iter().filter(|t| t.status == "paused").count();
    let running: Vec<&DownloadTask> = active
        .iter()
        .filter(|t| RUNNING_STATUS.contains(&t.status.as_str()))
        .collect();
    let sum_item = |label: &str, value: String, danger: bool| -> El {
        col()
            .gap(2.0)
            .min_w(62.0)
            .child(
                text(label.to_owned())
                    .font(TextStyle::new(10.5, 400.0).lh(13.78).tracking(0.4))
                    .color(tok::text3()),
            )
            .child(
                text(value)
                    .font(TextStyle::new(17.0, 700.0).lh(22.45))
                    .color(if danger {
                        tok::danger_text()
                    } else {
                        tok::text()
                    }),
            )
    };
    row()
        .key("dl-summary")
        .w_full()
        .center_y()
        .gap(26.0)
        .px(16.0)
        .py(12.0)
        .radius(12.0)
        .fill(tok::panel())
        .border(1.0, border_c())
        .border_layout()
        .mb(18.0)
        .child(sum_item("进行中", active_n.to_string(), false))
        .child(sum_item("已完成", done.to_string(), false))
        .child(sum_item("失败", failed.to_string(), failed > 0))
        .child(sum_item("累计下载", fmt_size(total_bytes), false))
        .child(row().w(0.0).grow(1.0))
        .child(summary_live(cx, &running, paused_n))
}

// ---------------------------------------------------------------------------
// 分组标题
// ---------------------------------------------------------------------------

fn group_title_active(active: usize, paused: usize) -> El {
    let style = TextStyle::new(12.5, 600.0).lh(16.33).tracking(0.3);
    let mut r = row()
        .center_y()
        .mb(9.0)
        .child(text("进行中".to_owned()).font(style).color(text2_c()))
        .child(
            text(format!(" · {active}"))
                .font(style)
                .color(faint_c()),
        );
    if paused > 0 {
        r = r.child(
            text(format!(" · {paused} 个已暂停"))
                .font(style)
                .color(faint_c()),
        );
    }
    r
}

fn group_title_history(count: usize) -> El {
    let style = TextStyle::new(12.5, 600.0).lh(16.33).tracking(0.3);
    row()
        .center_y()
        .mb(9.0)
        .child(text("历史记录".to_owned()).font(style).color(text2_c()))
        .child(
            text(format!(" · {count}"))
                .font(style)
                .color(faint_c()),
        )
}

// ---------------------------------------------------------------------------
// 合集子项列表（`.group-items` / `.gi`）
// ---------------------------------------------------------------------------

fn group_items(cx: &Ctx, task: &DownloadTask, s: &App, k: &Kit) -> El {
    let _ = (s, k);
    let mut list = col()
        .w_full()
        .mt(7.0)
        .px(4.0)
        .py(4.0)
        .gap(1.0)
        .radius(8.0)
        .fill(tok::fill_soft())
        .border(1.0, border_c())
        .border_layout()
        .max_h(210.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        });
    for item in &task.items {
        let st = item_status(cx, item);
        let mut gi = row()
            .center_y()
            .gap(8.0)
            .min_h(24.0)
            .px(6.0)
            .radius(5.0);
        // 正在跑 / 失败的行自带底色；其余悬停时给一层极淡的 hover 底
        match st.as_str() {
            "downloading" | "copying" | "verifying" => gi = gi.fill(tok::accent_soft()),
            "error" => gi = gi.fill(tok::danger_soft()),
            _ => gi = gi.hover_fill(tok::hover()),
        }

        // 状态列：图标 + 两个字
        let state_color = match st.as_str() {
            "done" => tok::ok_text(),
            "error" => tok::danger_text(),
            "downloading" | "copying" | "resolving" | "verifying" => tok::accent_text(),
            _ => tok::text3(),
        };
        gi = gi.child(
            row()
                .w(58.0)
                .center_y()
                .gap(4.0)
                .child(icon(item_icon(&st), 11.0).color(state_color))
                .child(
                    text(item_state_text(&st).to_owned())
                        .font(TextStyle::new(10.0, 400.0).lh(12.5))
                        .color(state_color),
                ),
        );

        // 标题
        let title_color = if st == "error" {
            tok::danger_text()
        } else {
            text2_c()
        };
        gi = gi.child(
            text(item.title.clone())
                .font(TextStyle::new(11.0, 400.0).lh(15.3))
                .color(title_color)
                .grow(1.0)
                .min_w(0.0)
                .truncate(),
        );

        // 出口徽标
        if let Some(ec) = item_egress_info(cx, item) {
            gi = gi.child(chip_gi(&ec.text, egress_tone(ec.cls)));
        }

        // 窄进度条：84×4，有分块就分段画
        let lanes = item_lanes(cx, item);
        let mut track = row()
            .w(84.0)
            .h(4.0)
            .radius(999.0)
            .fill(tok::fill())
            .gap(0.0)
            .clip_rounded(999.0);
        if !lanes.is_empty() {
            for lane in lanes {
                let fill_el = match lane.status.as_str() {
                    "done" => el().h_full().w_frac(lane.pct / 100.0).fill(tok::ok()).opacity(0.5),
                    "running" => accent_grad_el().h_full().w_frac(lane.pct / 100.0),
                    "waiting" => el()
                        .h_full()
                        .w_frac(lane.pct / 100.0)
                        .fill(tok::text3())
                        .opacity(0.28),
                    "retrying" => el().h_full().w_frac(lane.pct / 100.0).fill(tok::warn()),
                    _ => el().h_full().w_frac(lane.pct / 100.0).fill(tok::text3()),
                };
                track = track
                    .child(el().grow(1.0).h_full().min_w(2.0).child(fill_el));
            }
        } else {
            let pct = item_percent(cx, item).unwrap_or(0.0) as f32;
            let mut fill_el = el().h_full().radius(999.0).w_frac(pct / 100.0);
            fill_el = match st.as_str() {
                "done" => fill_el.fill(tok::ok()).opacity(0.5),
                "downloading" | "copying" | "verifying" => fill_el.fill(tok::accent()),
                _ => fill_el.fill(tok::text3()),
            };
            track = track.child(fill_el);
        }
        gi = gi.child(track);

        // 百分比（右对齐）
        let pct_text = match item_percent(cx, item) {
            Some(p) => format!("{p:.0}%"),
            None => "—".to_owned(),
        };
        gi = gi.child(
            row().w(30.0).justify_end().child(mono_text(&pct_text, 10.0)),
        );

        // 大小（右对齐，min-width 96）
        gi = gi.child(
            row()
                .min_w(96.0)
                .justify_end()
                .child(mono_text(&item_size_text(cx, item), 10.0)),
        );

        // 行尾重试 / 等宽占位
        if item_can_retry(cx, item) {
            let tk = item.task_key.clone().unwrap_or_default();
            let ti = item.title.clone();
            gi = gi.child(
                row()
                    .w(48.0)
                    .h(18.0)
                    .center()
                    .gap(3.0)
                    .radius(4.0)
                    .border(1.0, tok::danger_line())
                    .border_layout()
                    .fill(Color::TRANSPARENT)
                    .cursor(rune::Cursor::Pointer)
                    .hover_fill(tok::danger_soft())
                    .label(format!("只重下这一个文件：{ti}"))
                    .on_press(move |s: &mut App, _tx: &mut Tx| {
                        if s.dlq.retry(&tk) {
                            s.toast("已重新加入下载队列");
                        }
                    })
                    .child(icon(&REFRESH, 10.0).color(tok::danger_text()))
                    .child(
                        text("重试".to_owned())
                            .font(TextStyle::new(10.0, 400.0).lh(12.5))
                            .color(tok::danger_text()),
                    ),
            );
        } else {
            gi = gi.child(el().w(48.0));
        }
        list = list.child(gi);
    }
    list
}

// ---------------------------------------------------------------------------
// 进行中任务卡（`.task.card.is-active`）
// ---------------------------------------------------------------------------

fn task_card(t: &DownloadTask, cx: &Ctx, s: &App, k: &Kit, queue_no: usize, open: bool) -> El {
    let _ = k;
    let paused = t.status == "paused";
    let key_pause = t.key.clone();
    let key_cancel = t.key.clone();

    // 头部：标题 + 出口徽标 + 合集 / 创意工坊 + 状态 + 文件已不在
    let mut head_row = row()
        .center_y()
        .gaps(4.0, 7.0)
        .flex_wrap()
        .min_w(0.0)
        .child(
            text(t.title.clone())
                .font(TextStyle::new(13.5, 600.0).lh(18.37))
                .color(tok::text())
                .max_w_frac(0.46)
                .truncate(),
        )
        .child(egress_chip_el(cx, t));
    if !t.items.is_empty() {
        head_row = head_row.child(group_chip(t.items.len()));
    } else {
        head_row = head_row.child(ws_chip());
    }
    head_row = head_row.child(status_chip(cx, t));
    if t.status == "done" && t.files_present == Some(false) {
        head_row = head_row.child(gone_chip());
    }

    // 元信息行：#id · 合集概况 · N 线程 · [看每个文件]
    let mut meta = row().center_y().gap(6.0).mt(3.0).min_w(0.0);
    if let Some(link) = id_link(t) {
        meta = meta.child(link);
    }
    if !t.items.is_empty() {
        meta = meta
            .child(dot())
            .child(mono_text(&group_summary(cx, t), 12.0));
    }
    if let Some(th) = t.threads.filter(|n| *n > 0) {
        meta = meta.child(dot()).child(
            text(format!("{th} 线程"))
                .font(TextStyle::new(11.0, 400.0).lh(15.3))
                .color(tok::accent_text()),
        );
    }
    if !t.items.is_empty() {
        meta = meta
            .child(row().w(0.0).grow(1.0))
            .child(items_toggle(t.key.clone(), open, false));
    }

    // 进度条：分段（≥2 块）或整条
    let track = if has_chunks(t) {
        let lanes = lanes_of(cx, t, 48);
        let mut bar = row()
            .w_full()
            .h(6.0)
            .mt(9.0)
            .mb(5.0)
            .radius(999.0)
            .fill(tok::fill())
            .gap(0.0)
            .clip_rounded(999.0);
        for lane in lanes {
            let fill_el = match lane.status.as_str() {
                "done" => el().h_full().w_frac(lane.pct / 100.0).fill(tok::ok()),
                "retrying" => el().h_full().w_frac(lane.pct / 100.0).fill(tok::warn()),
                "waiting" => el()
                    .h_full()
                    .w_frac(lane.pct / 100.0)
                    .fill(tok::text3())
                    .opacity(0.28),
                _ => {
                    if t.status == "verifying" {
                        el().h_full().w_frac(lane.pct / 100.0).fill(tok::info_text())
                    } else {
                        accent_grad_el().h_full().w_frac(lane.pct / 100.0)
                    }
                }
            };
            bar = bar.child(el().grow(1.0).h_full().min_w(3.0).child(fill_el));
        }
        bar
    } else {
        let pct = percent_of(cx, t).clamp(0.0, 100.0) as f32;
        let resolving = t.status == "resolving";
        let verifying = t.status == "verifying";
        let width = if resolving { 34.0 } else { pct };
        let fill_el = if verifying {
            el().h_full()
                .radius(999.0)
                .w_frac(width / 100.0)
                .fill(tok::info_text())
        } else {
            accent_grad_el().h_full().radius(999.0).w_frac(width / 100.0)
        };
        el().w_full()
            .h(6.0)
            .mt(9.0)
            .mb(5.0)
            .radius(999.0)
            .fill(tok::fill())
            .clip_rounded(999.0)
            .child(fill_el)
    };

    // 进度行：说明 + 速度 / 剩余 + 暂停提示 + 失败子项数 + 百分比
    let mut pl = row()
        .w_full()
        .center_y()
        .gap(10.0)
        .child(
            text(progress_of(cx, t))
                .font(TextStyle::new(11.0, 400.0).lh(15.3))
                .color(text2_c())
                .grow(1.0)
                .min_w(0.0)
                .truncate(),
        );
    if speed_of(cx, t) > 0.0 {
        pl = pl.child(
            text(format!(
                "{}/s · 剩余 {}",
                fmt_size_f(speed_of(cx, t)),
                eta(cx, t)
            ))
            .font(TextStyle::new(11.0, 400.0).lh(15.3).features("'tnum' 1"))
            .color(tok::text3()),
        );
    }
    if paused {
        pl = pl.child(
            text("进度已保留，点「开始」继续")
                .font(TextStyle::new(11.0, 400.0).lh(15.3))
                .color(tok::warn_text()),
        );
    }
    let fails = fail_item_count(cx, t);
    if fails > 0 {
        pl = pl.child(
            text(format!("{fails} 个文件下载失败"))
                .font(TextStyle::new(11.0, 400.0).lh(15.3))
                .color(tok::danger_text()),
        );
    }
    pl = pl.child(
        text(format!("{:.0}%", percent_of(cx, t)))
            .font(TextStyle::new(11.0, 600.0).lh(15.3).features("'tnum' 1"))
            .color(tok::accent_text()),
    );

    let mut body = col()
        .w(0.0)
        .grow(1.0)
        .min_w(0.0)
        .child(head_row)
        .child(meta)
        .child(track)
        .child(pl);
    if open && !t.items.is_empty() {
        body = body.child(group_items(cx, t, s, k));
    }

    // 右侧操作：暂停 / 开始 + 取消（竖排贴右上角）
    let mut actions = col().gap(6.0).self_start();
    if paused {
        actions = actions.child(ghost_btn(
            "开始",
            &PLAY,
            false,
            false,
            move |s: &mut App, _tx: &mut Tx| s.resume_download(&key_pause),
        ));
    } else {
        actions = actions.child(ghost_btn(
            "暂停",
            &PAUSE,
            false,
            false,
            move |s: &mut App, _tx: &mut Tx| s.pause_download(&key_pause),
        ));
    }
    actions = actions.child(ghost_btn(
        "取消",
        &X,
        false,
        false,
        move |s: &mut App, _tx: &mut Tx| s.cancel_download(&key_cancel),
    ));

    let mut card = row()
        .key(format!("dl-task-{}", t.key))
        .w_full()
        .gap(14.0)
        .px(15.0)
        .py(13.0)
        .radius(12.0)
        .fill(tok::panel())
        .center_y()
        .mb(9.0);
    if paused {
        card = card
            .border(1.0, tok::warn_line())
            .border_dash(3.0, 3.0);
    } else {
        card = card
            .border(1.0, tok::accent_line())
            .box_shadow(Shadow {
                x: 0.0,
                y: 0.0,
                blur: 0.0,
                spread: 3.0,
                color: tok::accent_ring(),
                inset: false,
            });
    }
    card = card.border_layout();
    card.child(task_thumb(t, s, None, Some(queue_no)))
        .child(body)
        .child(actions)
}

// ---------------------------------------------------------------------------
// 历史任务卡（`.task.card.hist`）
// ---------------------------------------------------------------------------

fn history_card(task: &DownloadTask, cx: &Ctx, s: &App, k: &Kit, open: bool) -> El {
    let _ = k;
    let status = task.status.as_str();
    let (mark_kind, mark_color) = match status {
        "done" => (1u8, tok::ok()),
        "error" => (2u8, tok::danger()),
        _ => (3u8, tok::text3()),
    };

    let mut head_row = row()
        .center_y()
        .gaps(4.0, 7.0)
        .flex_wrap()
        .min_w(0.0)
        .child(
            text(task.title.clone())
                .font(TextStyle::new(13.5, 600.0).lh(18.37))
                .color(tok::text())
                .max_w_frac(0.46)
                .truncate(),
        )
        .child(egress_chip_el(cx, task));
    if !task.items.is_empty() {
        head_row = head_row.child(group_chip(task.items.len()));
    } else {
        head_row = head_row.child(ws_chip());
    }
    head_row = head_row.child(status_chip(cx, task));
    if status == "done" && task.files_present == Some(false) {
        head_row = head_row.child(gone_chip());
    }
    if task.source.as_deref() == Some("game-cache") {
        head_row = head_row.child(chip_normal("游戏缓存"));
    }

    let mut meta = row().center_y().gap(6.0).mt(3.0).min_w(0.0);
    if let Some(link) = id_link(task) {
        meta = meta.child(link);
    }
    if !task.items.is_empty() {
        meta = meta
            .child(dot())
            .child(mono_text(&group_summary(cx, task), 12.0));
    }
    if let Some(at) = task.finished_at {
        meta = meta.child(dot()).child(
            text(format_relative(Some(at)))
                .font(TextStyle::new(11.0, 400.0).lh(15.3))
                .color(faint_c()),
        );
    }
    if !task.items.is_empty() {
        meta = meta.child(items_toggle(task.key.clone(), open, true));
    }

    let mut body = col()
        .w(0.0)
        .grow(1.0)
        .min_w(0.0)
        .child(head_row)
        .child(meta);

    // 失败原因条
    if status == "error" {
        if let Some(err) = task.error.as_deref().filter(|s| !s.is_empty()) {
            body = body.child(
                row()
                    .w_full()
                    .mt(7.0)
                    .px(9.0)
                    .py(7.0)
                    .gap(5.0)
                    .center_y()
                    .radius(8.0)
                    .fill(tok::danger_soft())
                    .border(1.0, tok::danger_line())
                    .border_layout()
                    .child(icon(&ALERT, 13.0).color(tok::danger_text()))
                    .child(
                        text(err.to_owned())
                            .font(TextStyle::new(11.5, 400.0).lh(17.25))
                            .color(tok::danger_text())
                            .wrap(),
                    ),
            );
        }
    }

    // 完成行（含「部分失败」）
    if status == "done" || is_partial(cx, task) {
        let mut line = row().center_y().gap(7.0).mt(6.0);
        if is_partial(cx, task) {
            line = line.child(
                text(format!(
                    "已下成的 {} 个文件已经入库",
                    done_item_count(cx, task)
                ))
                .font(TextStyle::new(11.5, 400.0).lh(15.3))
                .color(tok::ok_text()),
            );
        } else {
            line = line.child(
                text(done_message(task))
                    .font(TextStyle::new(11.5, 400.0).lh(15.3))
                    .color(tok::ok_text()),
            );
            let stat = done_stat(cx, task);
            if !stat.is_empty() {
                line = line.child(
                    text(stat)
                        .font(TextStyle::new(10.5, 400.0).lh(13.13).features("'tnum' 1"))
                        .color(faint_c()),
                );
            }
        }
        line = line
            .child(link_text("在 MOD 库查看", |s: &mut App, _tx: &mut Tx| {
                s.nav = 1;
            }))
            .child(link_text("打开库目录", |s: &mut App, tx: &mut Tx| {
                if let Some(lib) = s.settings.active_library() {
                    let _ = tx.open_path(lib.path.clone());
                }
            }));
        body = body.child(line);
    }

    if open && !task.items.is_empty() {
        body = body.child(group_items(cx, task, s, k));
    }

    // 操作按钮：在工坊打开 / 重试 / 移除
    let wid = task
        .collection_id
        .clone()
        .filter(|s| !s.is_empty())
        .or_else(|| task.workshop_id.clone())
        .unwrap_or_default();
    let wid_open = wid.clone();
    let key_remove = task.key.clone();
    let mut actions = col().gap(4.0).self_start();
    actions = actions.child(ghost_btn(
        "在工坊打开",
        &WORKSHOP,
        wid.is_empty(),
        false,
        move |s: &mut App, tx: &mut Tx| {
            s.ws_open_item(&wid_open, false, tx);
            s.nav = 2;
        },
    ));
    if status != "done" {
        let key = task.key.clone();
        let item_keys: Vec<String> = task
            .items
            .iter()
            .filter_map(|it| it.task_key.clone())
            .collect();
        let retry_item_keys: Vec<String> = task
            .items
            .iter()
            .filter(|it| item_can_retry(cx, it))
            .filter_map(|it| it.task_key.clone())
            .collect();
        actions = actions.child(ghost_btn(
            "重试",
            &REFRESH,
            false,
            false,
            move |s: &mut App, _tx: &mut Tx| {
                if !item_keys.is_empty() {
                    let targets: Vec<String> = if !retry_item_keys.is_empty() {
                        retry_item_keys.clone()
                    } else {
                        item_keys.clone()
                    };
                    let n = s.retry_download_keys(&targets);
                    if n > 0 {
                        s.toast(format!("已重新加入队列：{n} 个任务"));
                    }
                } else {
                    s.retry_download(&key);
                }
            },
        ));
    }
    actions = actions.child(ghost_btn(
        "移除",
        &TRASH,
        false,
        false,
        move |s: &mut App, _tx: &mut Tx| s.remove_download(&key_remove),
    ));

    row()
        .key(format!("dl-task-{}", task.key))
        .w_full()
        .gap(14.0)
        .px(15.0)
        .py(13.0)
        .radius(12.0)
        .fill(tok::panel())
        .border(1.0, border_c())
        .border_layout()
        .items_start()
        .mb(9.0)
        .child(task_thumb(
            task,
            s,
            Some((mark_kind, mark_color)),
            None,
        ))
        .child(body)
        .child(actions)
}

// ---------------------------------------------------------------------------
// 队列任务快照 → 展示用 DownloadTask
// ---------------------------------------------------------------------------

fn dlq_view(t: &dlq::Task) -> DownloadTask {
    let status = t.status.key().to_owned();
    let pct = if t.bytes_total > 0 {
        (t.bytes_done as f64 * 100.0 / t.bytes_total as f64).clamp(0.0, 100.0)
    } else {
        0.0
    };
    let message = if !t.message.is_empty() {
        t.message.clone()
    } else {
        match t.status {
            dlq::Status::Queued => "排队中…".to_owned(),
            dlq::Status::Resolving => "解析直链…".to_owned(),
            dlq::Status::Downloading => format!(
                "下载中 {} / {}",
                fmt_size(t.bytes_done),
                fmt_size(t.bytes_total.max(t.bytes_done))
            ),
            dlq::Status::Copying => "正在写入库目录…".to_owned(),
            dlq::Status::Paused => "已暂停，进度已保留".to_owned(),
            dlq::Status::Done => "已完成".to_owned(),
            dlq::Status::Failed => "下载失败".to_owned(),
            dlq::Status::Canceled => "已取消".to_owned(),
        }
    };
    DownloadTask {
        key: t.key.clone(),
        workshop_id: Some(t.workshop_id.clone()),
        title: if t.title.trim().is_empty() {
            t.workshop_id.clone()
        } else {
            t.title.clone()
        },
        library_name: Some(t.library_name.clone()),
        library_id: Some(t.library_id.clone()),
        status,
        percent: Some(pct),
        message: Some(message),
        bytes_done: t.bytes_done,
        bytes_total: t.bytes_total,
        speed: Some(t.speed),
        created_at: Some(t.created_at),
        started_at: t.started_at,
        finished_at: t.finished_at,
        error: t.error.clone(),
        group_name: None,
        collection_id: None,
        parent: None,
        thumb: (!t.thumb.is_empty()).then(|| t.thumb.clone()),
        threads: None,
        cdn_ip: None,
        cdn_geo: None,
        cdn: None,
        proxy: None,
        source: None,
        files_present: None,
        direct_url: None,
        files: t.files.clone(),
        chunks: Vec::new(),
        items: Vec::new(),
    }
}

// ---------------------------------------------------------------------------
// 空状态
// ---------------------------------------------------------------------------

fn empty_state(k: &Kit) -> El {
    col()
        .w_full()
        .min_h(300.0)
        .center()
        .gap(8.0)
        .px(30.0)
        .py(30.0)
        .radius(12.0)
        .fill(tok::panel())
        .border(1.0, border_c())
        .border_layout()
        .child(
            el()
                .size(46.0, 46.0)
                .radius(13.0)
                .fill(tok::accent_soft())
                .border(1.0, tok::accent_line())
                .border_layout()
                .center()
                .child(icon(&DOWNLOAD, 24.0).color(tok::accent_text()))
                .mb(4.0),
        )
        .child(
            text("还没有下载任务")
                .font(TextStyle::new(14.0, 600.0).lh(18.37))
                .color(tok::text()),
        )
        .child(
            text("在「工坊」里解析物品后点「下载到库」，任务会出现在这里")
                .font(TextStyle::new(11.5, 400.0).lh(15.3))
                .color(faint_c()),
        )
        .child(
            button(
                k,
                "去工坊",
                Some(&WORKSHOP),
                BtnKind::Primary,
                true,
                |s: &mut App, _tx: &mut Tx| {
                    s.nav = 2;
                },
            )
            .mt(8.0),
        )
}

// ---------------------------------------------------------------------------
// 页面
// ---------------------------------------------------------------------------

pub fn downloads_view(s: &App, k: &Kit) -> El {
    let cx = ctx_of(s);
    let snap = s.dlq.snapshot();
    let active: Vec<DownloadTask> = snap
        .iter()
        .filter(|t| t.status.active())
        .map(dlq_view)
        .collect();
    let history: Vec<DownloadTask> = s
        .downloads
        .iter()
        .filter(|t| t.parent.is_none() && !download_active(&t.status))
        .cloned()
        .collect();

    // 「进行中」按状态分三档：在跑的最前，暂停其次，排队的最后；同档保持原序（原版 `activeSorted`）
    let rank = |status: &str| -> u8 {
        match status {
            "downloading" | "resolving" | "copying" | "verifying" => 0,
            "paused" => 1,
            _ => 2,
        }
    };
    let mut active_sorted: Vec<&DownloadTask> = active.iter().collect();
    active_sorted.sort_by_key(|t| rank(&t.status));

    let mut list = col().w_full().gap(0.0);
    if !active.is_empty() {
        let paused_n = active.iter().filter(|t| t.status == "paused").count();
        let mut section = col()
            .w_full()
            .child(group_title_active(active.len(), paused_n));
        for t in &active_sorted {
            let pos = active_sorted
                .iter()
                .position(|x| x.key == t.key)
                .unwrap_or(0)
                + 1;
            let open = s.dl_items_open.iter().any(|key| key == &t.key);
            section = section.child(task_card(t, &cx, s, k, pos, open));
        }
        list = list.child(section);
    }
    if !history.is_empty() {
        let mut section = col().w_full();
        if !active.is_empty() {
            // `.group + .group { margin-top: 22px }`
            section = section.mt(22.0);
        }
        section = section.child(group_title_history(history.len()));
        for t in &history {
            let open = s.dl_items_open.iter().any(|key| key == &t.key);
            section = section.child(history_card(t, &cx, s, k, open));
        }
        list = list.child(section);
    }
    if active.is_empty() && history.is_empty() {
        list = list.child(empty_state(k));
    }

    // 留白皮肤右边预留系统滚动槽宽度，使内容右缘与 master 的 scrollbar-gutter 对齐；
    // 雾璃皮肤四边统一 25px（以右侧为准）
    let wuli = tok::wuli();
    col()
        .key("downloads-view")
        .w_full()
        .h_full()
        .grow(1.0)
        .min_h(0.0)
        .gradient(tok::bg_top(), tok::bg_bottom())
        .pl(if wuli { 25.0 } else { 26.0 })
        .pt(if wuli { 25.0 } else { 22.0 })
        .pb(if wuli { 25.0 } else { 26.0 })
        .pr(if wuli { 25.0 } else { 35.3 })
        .child(head(s, &active, &history, k))
        .child(summary(&cx, &active, &history))
        .child(
            col()
                .key("dl-scroll")
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .scroll(ScrollSpec {
                    stick_bottom: false,
                })
                .pb(if wuli { 25.0 } else { 30.0 })
                .child(list),
        )
}
