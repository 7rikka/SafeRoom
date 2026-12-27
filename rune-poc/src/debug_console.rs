//! 独立后台日志/调试窗口（对齐主线 `debug_window.rs` + `DebugConsole.vue`）。
//!
//! Rune 用 `SharedWindowSpec` 开第二个原生窗口，与主窗口共享 `App` 状态；
//! 关掉主窗口不影响它，拖到副屏也能和主窗口并排对照。
//! 日志进进程级环形缓冲（最多 4000 行），可按等级/关键字筛、暂停跟随、清空、导出 `.log`，
//! 另带缓存诊断（配置目录与库内 `.saferoom` 各缓存文件大小/时间）。

use std::collections::VecDeque;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rune::{Cx, El, TextStyle, Tx, col, el, row, text};
use rune_kit::Kit;

use crate::{App, theme};

pub const MAX_LINES: usize = 4000;

#[derive(Clone, Debug)]
pub struct DebugLogLine {
    pub ts_ms: u64,
    pub level: &'static str,
    pub target: &'static str,
    pub message: String,
}

static LOG: OnceLock<Mutex<VecDeque<DebugLogLine>>> = OnceLock::new();

fn buf() -> &'static Mutex<VecDeque<DebugLogLine>> {
    LOG.get_or_init(|| Mutex::new(VecDeque::with_capacity(1024)))
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or(Duration::ZERO)
        .as_millis() as u64
}

pub fn push(level: &'static str, target: &'static str, message: impl Into<String>) {
    let Ok(mut g) = buf().lock() else { return };
    g.push_back(DebugLogLine {
        ts_ms: now_ms(),
        level,
        target,
        message: message.into(),
    });
    while g.len() > MAX_LINES {
        g.pop_front();
    }
}

pub fn info(target: &'static str, message: impl Into<String>) {
    push("info", target, message);
}
pub fn warn(target: &'static str, message: impl Into<String>) {
    push("warn", target, message);
}
pub fn error(target: &'static str, message: impl Into<String>) {
    push("error", target, message);
}
pub fn cmd(target: &'static str, message: impl Into<String>) {
    push("cmd", target, message);
}
pub fn net(target: &'static str, message: impl Into<String>) {
    push("net", target, message);
}

pub fn snapshot(max: usize) -> Vec<DebugLogLine> {
    buf()
        .lock()
        .map(|g| g.iter().rev().take(max).cloned().collect::<Vec<_>>().into_iter().rev().collect())
        .unwrap_or_default()
}

pub fn clear() {
    if let Ok(mut g) = buf().lock() {
        g.clear();
        g.shrink_to_fit();
    }
}

pub fn export_text() -> String {
    let mut out = format!(
        "# SafeRoom 后台日志 · {} · Rune PoC {}\n",
        chrono_local(),
        theme::VERSION
    );
    for line in snapshot(MAX_LINES) {
        out.push_str(&format!(
            "[{}] [{:5}] [{:10}] {}\n",
            hhmmss(line.ts_ms),
            line.level,
            line.target,
            line.message
        ));
    }
    out
}

fn chrono_local() -> String {
    let d = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or(Duration::ZERO)
        .as_secs();
    format!("{d}")
}

fn hhmmss(ms: u64) -> String {
    let secs = ms / 1000;
    let h = (secs / 3600) % 24;
    let m = (secs / 60) % 60;
    let s = secs % 60;
    let milli = ms % 1000;
    format!("{h:02}:{m:02}:{s:02}.{milli:03}")
}

fn level_zh(level: &str) -> &'static str {
    match level {
        "info" => "信息",
        "warn" => "警告",
        "error" => "错误",
        "cmd" => "操作",
        "net" => "网络",
        _ => "其他",
    }
}

fn target_zh(target: &str) -> String {
    match target {
        "ui" => "界面".to_owned(),
        "http" => "请求".to_owned(),
        "workshop" => "工坊".to_owned(),
        "download" => "下载".to_owned(),
        "scan" => "扫描".to_owned(),
        "mods" => "MOD".to_owned(),
        "lists" => "清单".to_owned(),
        "library" => "库".to_owned(),
        "vpk" => "VPK".to_owned(),
        "servers" => "服务器".to_owned(),
        "deeplink" => "深链".to_owned(),
        "notify" => "提醒".to_owned(),
        "debug" => "调试".to_owned(),
        "app" => "应用".to_owned(),
        "spray" => "喷漆".to_owned(),
        "settings" => "设置".to_owned(),
        "vtf" => "VTF".to_owned(),
        "steam" => "Steam".to_owned(),
        _ => target.to_owned(),
    }
}

const FILTERS: [(&str, &str); 7] = [
    ("all", "全部"),
    ("http", "网络请求"),
    ("error", "错误"),
    ("warn", "警告"),
    ("net", "网络"),
    ("cmd", "调用"),
    ("info", "信息"),
];

pub struct CacheItem {
    pub name: String,
    pub path: String,
    pub size: u64,
    pub mtime: Option<u64>,
}

/// 缓存诊断：配置目录与当前库 `.saferoom` 下的缓存文件 / 目录大小。
pub fn caches() -> Vec<CacheItem> {
    let mut out = Vec::new();
    let dirs: Vec<(String, std::path::PathBuf)> = {
        let mut v = vec![("配置目录".to_owned(), crate::data::config_dir())];
        if let Some(lib) = crate::data::load_settings()
            .active_library()
            .map(|l| l.path.clone())
        {
            let p = std::path::PathBuf::from(&lib);
            let sr = p.join(".saferoom");
            v.push(("库缓存".to_owned(), if sr.is_dir() { sr } else { p }));
        }
        v
    };
    for (prefix, dir) in dirs {
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        for ent in rd.flatten() {
            let name = ent.file_name().to_string_lossy().to_string();
            if !name.ends_with(".json")
                && !name.starts_with("cache")
                && !name.starts_with("webview")
                && !name.eq_ignore_ascii_case("author-cache.json")
            {
                continue;
            }
            let p = ent.path();
            let meta = match std::fs::metadata(&p) {
                Ok(m) => m,
                Err(_) => continue,
            };
            let size = dir_size(&p, meta.is_dir());
            let mtime = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_secs());
            out.push(CacheItem {
                name: format!("{prefix} / {name}"),
                path: p.display().to_string(),
                size,
                mtime,
            });
        }
    }
    out.sort_by(|a, b| b.size.cmp(&a.size));
    out
}

fn dir_size(path: &std::path::Path, is_dir: bool) -> u64 {
    if !is_dir {
        return std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    }
    let mut total = 0u64;
    if let Ok(rd) = std::fs::read_dir(path) {
        for ent in rd.flatten() {
            let p = ent.path();
            let Ok(m) = ent.metadata() else { continue };
            total += if m.is_dir() {
                dir_size(&p, true)
            } else {
                m.len()
            };
        }
    }
    total
}

fn btn(k: &Kit, label: &str, active: bool, press: impl Fn(&mut App, &mut Tx) + 'static) -> El {
    let c = &k.c;
    row()
        .h(26.0)
        .px(10.0)
        .center_y()
        .radius(6.0)
        .fill(if active {
            crate::theme::tok::accent_soft()
        } else {
            crate::theme::tok::fill()
        })
        .border(1.0, if active { crate::theme::tok::accent() } else { c.border_base })
        .cursor(rune::Cursor::Pointer)
        .label(label.to_owned())
        .on_press(press)
        .child(
            text(label.to_owned())
                .font(TextStyle::new(11.5, if active { 600.0 } else { 400.0 }))
                .color(if active {
                    crate::theme::tok::accent_text()
                } else {
                    c.text_muted
                }),
        )
}

/// 调试窗口的视图函数（注册到 `SharedWindowSpec::new`）。
pub fn debug_view(s: &App, cx: &mut Cx<App>) -> El {
    let k = &s.kit;
    let c = &k.c;
    let lines = snapshot(MAX_LINES);
    let kw = s.dbg_kw.text.trim().to_ascii_lowercase();
    let filter = FILTERS
        .get(s.dbg_filter)
        .map(|v| v.0)
        .unwrap_or("all");
    let visible: Vec<&DebugLogLine> = lines
        .iter()
        .filter(|l| {
            if filter == "http" {
                if l.target != "http" { return false; }
            } else if filter != "all" && l.level != filter {
                return false;
            }
            if kw.is_empty() {
                return true;
            }
            l.message.to_ascii_lowercase().contains(&kw)
                || l.target.to_ascii_lowercase().contains(&kw)
                || l.level.contains(&kw)
                || target_zh(l.target).contains(&kw)
                || level_zh(l.level).contains(&kw)
        })
        .collect();
    let errs = lines.iter().filter(|l| l.level == "error").count();
    let warns = lines.iter().filter(|l| l.level == "warn").count();

    let mut filters = row().gap(6.0).flex_wrap();
    for (i, (_, label)) in FILTERS.iter().enumerate() {
        let idx = i;
        filters = filters.child(btn(k, label, s.dbg_filter == idx, move |s: &mut App, _tx| {
            s.dbg_filter = idx;
        }));
    }

    let mut log_rows = col().w_full().gap(0.0);
    for l in &visible {
        let color = match l.level {
            "error" => crate::theme::tok::danger_text(),
            "warn" => crate::theme::tok::warn_text(),
            "cmd" | "net" => crate::theme::tok::accent_text(),
            _ => c.text_muted,
        };
        log_rows = log_rows.child(
            row()
                .w_full()
                .center_y()
                .gap(8.0)
                .px(10.0)
                .py(3.0)
                .border_sides([0.0, 0.0, 1.0, 0.0], crate::theme::tok::line_soft())
                .child(
                    text(hhmmss(l.ts_ms))
                        .font(TextStyle::new(10.5, 400.0).mono())
                        .color(c.text_faint),
                )
                .child(
                    text(level_zh(l.level).to_owned())
                        .font(TextStyle::new(10.5, 600.0))
                        .color(color),
                )
                .child(
                    text(target_zh(l.target).to_owned())
                        .font(TextStyle::new(10.5, 400.0))
                        .color(c.text_faint),
                )
                .child(
                    text(l.message.clone())
                        .font(TextStyle::new(11.0, 400.0).mono())
                        .color(color)
                        .wrap(),
                ),
        );
    }

    let mut body = col()
        .w_full()
        .h_full()
        .px(14.0)
        .py(12.0)
        .gap(10.0)
        .child(
            row()
                .w_full()
                .center_y()
                .justify_between()
                .gap(10.0)
                .child(
                    col().gap(2.0).child(
                        text("后台日志 · 调试模式".to_owned())
                            .font(TextStyle::new(14.0, 600.0))
                            .color(c.text_base),
                    ).child(
                        text(format!(
                            "共 {} 行 · {} 错误 · {} 警告 · 显示 {} 行",
                            lines.len(),
                            errs,
                            warns,
                            visible.len()
                        ))
                        .font(TextStyle::new(10.5, 400.0))
                        .color(c.text_faint),
                    ),
                )
                .child(
                    row().gap(6.0).child(btn(
                        k,
                        "全部缓存",
                        s.dbg_caches_open,
                        |s: &mut App, _tx| s.dbg_caches_open = !s.dbg_caches_open,
                    )),
                ),
        )
        .child(filters)
        .child(
            row()
                .w_full()
                .center_y()
                .gap(6.0)
                .child(
                    rune_kit::TextInput::new(&s.dbg_kw)
                        .placeholder("筛选关键字（支持中文标签）")
                        .width(None)
                        .height(30.0)
                        .on_edit(|s: &mut App| &mut s.dbg_kw)
                        .build(k),
                )
                .child(btn(
                    k,
                    if s.dbg_paused { "继续跟随" } else { "暂停跟随" },
                    s.dbg_paused,
                    |s: &mut App, _tx| s.dbg_paused = !s.dbg_paused,
                ))
                .child(btn(k, "清空", false, |s: &mut App, _tx| {
                    clear();
                }))
                .child(btn(k, "导出日志", false, |_s: &mut App, tx: &mut Tx| {
                    let options = rune::FileDialogOptions {
                        title: "导出后台日志".to_owned(),
                        file_name: Some(format!("saferoom-debug-{}.log", now_ms())),
                        filters: vec![("日志文件".to_owned(), vec!["log".to_owned(), "txt".to_owned()])],
                        ..Default::default()
                    };
                    tx.save_file(options, |s: &mut App, result, _tx| {
                        if let Ok(Some(path)) = result {
                            match std::fs::write(&path, export_text()) {
                                Ok(_) => {
                                    s.dbg_exported = Some(path.display().to_string());
                                    crate::debug_console::info("debug", format!("日志已导出：{}", path.display()));
                                }
                                Err(e) => crate::debug_console::error("debug", format!("导出日志失败：{e}")),
                            }
                        }
                    });
                })),
        );
    if let Some(p) = &s.dbg_exported {
        body = body.child(
            text(format!("已导出：{p}"))
                .font(TextStyle::new(10.5, 400.0))
                .color(crate::theme::tok::ok_text())
                .truncate(),
        );
    }
    if s.dbg_caches_open {
        let items = caches();
        let total: u64 = items.iter().map(|i| i.size).sum();
        let mut cb = col()
            .w_full()
            .gap(2.0)
            .px(10.0)
            .py(8.0)
            .radius(8.0)
            .fill(crate::theme::tok::panel2())
            .border(1.0, c.border_base)
            .child(
                text(format!("缓存文件 {} 项 · 合计 {} KB", items.len(), total / 1024))
                    .font(TextStyle::new(11.0, 600.0))
                    .color(c.text_base),
            );
        for it in items.iter().take(40) {
            cb = cb.child(
                row()
                    .w_full()
                    .center_y()
                    .justify_between()
                    .gap(8.0)
                    .py(2.0)
                    .child(
                        text(it.name.clone())
                            .font(TextStyle::new(10.5, 400.0))
                            .color(c.text_muted)
                            .truncate(),
                    )
                    .child(
                        text(format!("{} KB", it.size / 1024))
                            .font(TextStyle::new(10.5, 600.0).mono())
                            .color(c.text_faint),
                    ),
            );
        }
        body = body.child(cb);
    }
    body.child(
        el()
            .key("dbg-log-scroll")
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .radius(8.0)
            .fill(crate::theme::tok::panel2())
            .border(1.0, c.border_base)
            .border_layout()
            .scroll(rune::ScrollSpec { stick_bottom: !s.dbg_paused })
            .child(log_rows),
    )
}
