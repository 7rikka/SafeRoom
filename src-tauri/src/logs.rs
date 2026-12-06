//! 调试模式的后台日志：环形缓冲 + 事件推送。
//!
//! 目的很直接：用户打开「调试模式」时，另一个窗口能实时看到后端在做什么
//! （解析工坊、读写 addonlist、下载分块、失败原因），出问题时不用回去翻终端。
//!
//! 设计取舍：
//! - **只在调试模式开启时收集**。关了就是零开销、零事件，正常使用不受影响。
//! - 保留最近 [`CAPACITY`] 条，窗口后开也能看到之前发生的事。
//! - 推送走 Tauri 事件，窗口不存在时 emit 失败直接忽略，不 panic。

use std::collections::VecDeque;
use std::io::Write;
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::Serialize;
use tauri::{AppHandle, Emitter};

/// 日志窗口订阅的事件名
pub const EVENT: &str = "debug://log";

/// 解析进度事件名：界面拿它在输入框下方显示「正在请求什么」。
///
/// 和日志分开是刻意的——日志只在调试模式收集，而进度提示任何时候都要显示。
pub const PROGRESS_EVENT: &str = "workshop://progress";

/// 缓冲上限：够回溯最近一串操作，又不至于吃内存
const CAPACITY: usize = 2000;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LogLine {
    /// 单调递增，前端用它去重
    pub seq: u64,
    /// info / net / cmd / warn / error
    pub level: String,
    /// 来源模块，例如 workshop / addonlist / cmd
    pub target: String,
    pub message: String,
    /// 毫秒时间戳
    pub at: u64,
}

struct Hub {
    lines: VecDeque<LogLine>,
    seq: u64,
    app: Option<AppHandle>,
    enabled: bool,
}

static HUB: OnceLock<Mutex<Hub>> = OnceLock::new();

fn hub() -> &'static Mutex<Hub> {
    HUB.get_or_init(|| {
        Mutex::new(Hub {
            lines: VecDeque::with_capacity(CAPACITY),
            seq: 0,
            app: None,
            enabled: false,
        })
    })
}

/// 在 setup 里挂上 AppHandle，之后才能往窗口推事件。
pub fn attach(app: AppHandle) {
    if let Ok(mut h) = hub().lock() {
        h.app = Some(app);
    }
}

/// 开关调试日志收集。
///
/// 开启时只清掉「普通日志」，`warn` / `error` 保留：用户切到调试模式往往正是
/// 因为刚出了问题，把现场清掉等于白开。`seq` 不回退，前端靠它去重。
pub fn set_enabled(on: bool) {
    if let Ok(mut h) = hub().lock() {
        h.enabled = on;
        if on {
            h.lines.retain(|line| important(&line.level));
        }
    }
}

/// `warn` / `error` 两级即使没开调试模式也要留下。
///
/// 依据很直接：用户报「下载失败」「打不开」的时候，开发者手上如果一条日志都没有，
/// 只能靠猜。这两级的量本来就小（正常使用一天也就几条），常开的成本可以忽略。
fn important(level: &str) -> bool {
    level == "warn" || level == "error"
}

pub fn is_enabled() -> bool {
    hub().lock().map(|h| h.enabled).unwrap_or(false)
}

/// 推一条「正在做什么」给界面。
///
/// 解析工坊要走四五次网络，慢的时候十几秒，界面只显示一个转圈很容易被当成卡死。
/// 传空字符串表示这一步结束、清掉提示。窗口不在时 emit 失败忽略即可。
pub fn progress(text: impl Into<String>) {
    let app = hub().lock().ok().and_then(|h| h.app.clone());
    if let Some(app) = app {
        let _ = app.emit(PROGRESS_EVENT, text.into());
    }
}

/// 最近 `limit` 条（按时间正序），窗口首次打开时用来回填。
pub fn snapshot(limit: usize) -> Vec<LogLine> {
    let Ok(h) = hub().lock() else {
        return Vec::new();
    };
    let skip = h.lines.len().saturating_sub(limit);
    h.lines.iter().skip(skip).cloned().collect()
}

pub fn clear() {
    if let Ok(mut h) = hub().lock() {
        h.lines.clear();
    }
}

/// 当前缓冲里有多少条（调试面板「全部缓存」显示用）。
pub fn count() -> usize {
    hub().lock().map(|h| h.lines.len()).unwrap_or(0)
}

/// 缓冲上限（和 [`count`] 一起显示成 `123 / 2000`）。
pub fn capacity() -> usize {
    CAPACITY
}

/// 写一条日志。`warn` / `error` 不受调试开关影响（原因见 [`important`]）。
pub fn push(level: &str, target: &str, message: impl Into<String>) {
    let (line, enabled) = {
        let Ok(mut h) = hub().lock() else { return };
        if !h.enabled && !important(level) {
            return;
        }
        h.seq += 1;
        let line = LogLine {
            seq: h.seq,
            level: level.to_string(),
            target: target.to_string(),
            message: message.into(),
            at: now_ms(),
        };
        if h.lines.len() >= CAPACITY {
            h.lines.pop_front();
        }
        h.lines.push_back(line.clone());
        (line, h.enabled)
    };

    // 没开调试模式时不推事件、不写 stderr：没有窗口在听，写了也是浪费。
    // 内容已经进缓冲了，用户点「导出日志」照样拿得到。
    if !enabled {
        return;
    }

    // 窗口可能还没开（或者已被关掉），推送失败不算错误
    if let Ok(h) = hub().lock() {
        if let Some(app) = &h.app {
            let _ = app.emit(EVENT, &line);
        }
    }
    // 终端里也留一份，方便直接在命令行调试。
    // 浏览器/资源管理器拉起时进程没有控制台，stderr 句柄无效——写失败就算了，
    // 这里绝不能用 `eprintln!`：它在写不进去时会 panic，把整个程序带崩。
    let _ = writeln!(
        std::io::stderr(),
        "[{}] {} {} · {}",
        level_zh(&line.level),
        fmt_time(line.at),
        target_zh(&line.target),
        line.message
    );
}

pub fn info(target: &str, message: impl Into<String>) {
    push("info", target, message);
}

pub fn net(target: &str, message: impl Into<String>) {
    push("net", target, message);
}

pub fn cmd(target: &str, message: impl Into<String>) {
    push("cmd", target, message);
}

pub fn warn(target: &str, message: impl Into<String>) {
    push("warn", target, message);
}

pub fn error(target: &str, message: impl Into<String>) {
    push("error", target, message);
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn fmt_time(ms: u64) -> String {
    let secs = ms / 1000 % 86_400;
    format!("{:02}:{:02}:{:02}", secs / 3600, secs / 60 % 60, secs % 60)
}

/// 终端输出的等级标签用中文：`level` 字段本身仍是英文枚举（前端拿来当 CSS 类名）。
fn level_zh(level: &str) -> &str {
    match level {
        "info" => "信息",
        "net" => "网络",
        "cmd" => "操作",
        "warn" => "警告",
        "error" => "错误",
        other => other,
    }
}

/// 来源模块也翻一下，`工坊` 比 `workshop` 直观；没收录的原样输出。
fn target_zh(target: &str) -> &str {
    match target {
        "ui" => "界面",
        "http" => "请求",
        "workshop" => "工坊",
        "download" => "下载",
        "scan" => "扫描",
        "mods" => "MOD",
        "lists" => "清单",
        "library" => "库",
        "vpk" => "VPK",
        "servers" => "服务器",
        "deeplink" => "深链",
        "notify" => "提醒",
        "debug" => "调试",
        "app" => "应用",
        "spray" => "喷漆",
        "settings" => "设置",
        "vtf" => "VTF",
        "steam" => "Steam",
        "authors" => "作者缓存",
        other => other,
    }
}
