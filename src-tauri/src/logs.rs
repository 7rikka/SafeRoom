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

/// 开关调试日志收集。开启时清空旧内容，避免上次会话的日志混进来。
pub fn set_enabled(on: bool) {
    if let Ok(mut h) = hub().lock() {
        h.enabled = on;
        if on {
            h.lines.clear();
            h.seq = 0;
        }
    }
}

pub fn is_enabled() -> bool {
    hub().lock().map(|h| h.enabled).unwrap_or(false)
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

/// 写一条日志。未开启调试模式时直接返回（调用方不需要自己判断）。
pub fn push(level: &str, target: &str, message: impl Into<String>) {
    let line = {
        let Ok(mut h) = hub().lock() else { return };
        if !h.enabled {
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
        line
    };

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
        line.level,
        fmt_time(line.at),
        line.target,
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
