//! 独立后台日志/调试窗口（对齐主线 `DebugConsole.vue` + `debug_window.rs`）。
//!
//! Rune 用 `SharedWindowSpec` 开第二个原生窗口，与主窗口共享 `App` 状态；
//! 关掉主窗口不影响它，拖到副屏也能和主窗口并排对照。
//! 日志进进程级环形缓冲（最多 4000 行），可按等级/关键字筛、实时/暂停、自动滚动、
//! 清空、导出、复制全部/单行，另有作者缓存与全部缓存诊断面板。

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rune::{Anim, Curve, Cx, Easing, El, ScrollSpec, TextStyle, Transition, Tx, col, el, icon, row, text};
use rune_kit::Kit;

use crate::icons::CHECK;
use crate::{App, theme};

pub const MAX_LINES: usize = 4000;

#[derive(Clone, Debug)]
pub struct DebugLogLine {
    pub seq: u64,
    pub ts_ms: u64,
    pub level: &'static str,
    pub target: &'static str,
    pub message: String,
}

static LOG: OnceLock<Mutex<VecDeque<DebugLogLine>>> = OnceLock::new();
static SEQ: AtomicU64 = AtomicU64::new(1);

fn buf() -> &'static Mutex<VecDeque<DebugLogLine>> {
    LOG.get_or_init(|| Mutex::new(VecDeque::with_capacity(1024)))
}

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or(Duration::ZERO)
        .as_millis() as u64
}

pub fn push(level: &'static str, target: &'static str, message: impl Into<String>) {
    let Ok(mut g) = buf().lock() else { return };
    g.push_back(DebugLogLine {
        seq: SEQ.fetch_add(1, Ordering::Relaxed),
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
pub fn error(target: &'static str, message: impl Into<String>) {
    push("error", target, message);
}
pub fn count() -> usize {
    buf().lock().map(|g| g.len()).unwrap_or(0)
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

/// 本地时区偏移秒数（Windows GetTimeZoneInformation，与主线 Date 显示本地时间一致）。
fn local_offset() -> i64 {
    #[cfg(windows)]
    {
        use std::mem::MaybeUninit;
        #[repr(C)]
        #[allow(non_snake_case)]
        struct SYSTEMTIME {
            wYear: u16,
            wMonth: u16,
            wDayOfWeek: u16,
            wDay: u16,
            wHour: u16,
            wMinute: u16,
            wSecond: u16,
            wMilliseconds: u16,
        }
        #[repr(C)]
        #[allow(non_snake_case)]
        struct TIME_ZONE_INFORMATION {
            Bias: i32,
            StandardName: [u16; 32],
            StandardDate: SYSTEMTIME,
            StandardBias: i32,
            DaylightName: [u16; 32],
            DaylightDate: SYSTEMTIME,
            DaylightBias: i32,
        }
        extern "system" {
            fn GetTimeZoneInformation(lpTimeZoneInformation: *mut TIME_ZONE_INFORMATION) -> u32;
        }
        let mut tzi = MaybeUninit::<TIME_ZONE_INFORMATION>::zeroed();
        let kind = unsafe { GetTimeZoneInformation(tzi.as_mut_ptr()) };
        let tzi = unsafe { tzi.assume_init() };
        let bias = tzi.Bias + if kind == 2 { tzi.DaylightBias } else { 0 };
        return -(bias as i64) * 60;
    }
    #[cfg(not(windows))]
    {
        0
    }
}

fn time_of(ms: u64) -> String {
    let secs = (ms / 1000) as i64 + local_offset();
    let h = secs.div_euclid(3600).rem_euclid(24);
    let m = secs.div_euclid(60).rem_euclid(60);
    let s = secs.rem_euclid(60);
    format!("{h:02}:{m:02}:{s:02}.{:03}", ms % 1000)
}

/// civil-from-days（1970-01-01 = 0），返回 (年, 月, 日)。
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719468;
    let era = z.div_euclid(146097);
    let doe = z.rem_euclid(146097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (if m <= 2 { y + 1 } else { y }, m as u32, d as u32)
}

fn format_date(ms: u64) -> String {
    let secs = (ms / 1000) as i64 + local_offset();
    let (y, mo, d) = civil_from_days(secs.div_euclid(86400));
    let rem = secs.rem_euclid(86400);
    format!("{y:04}-{mo:02}-{d:02} {:02}:{:02}", rem / 3600, (rem % 3600) / 60)
}

fn line_text(l: &DebugLogLine) -> String {
    format!(
        "{} [{}] {} · {}",
        time_of(l.ts_ms),
        level_zh(l.level),
        target_zh(l.target),
        l.message
    )
}

pub fn export_text() -> String {
    let lines = snapshot(MAX_LINES);
    let mut out = format!(
        "# 安全屋 SafeRoom 后台日志\n# 导出时间：{}\n# 共 {} 条（筛选：all）\n\n",
        format_date(now_ms()),
        lines.len()
    );
    for line in &lines {
        out.push_str(&line_text(line));
        out.push('\n');
    }
    out
}

pub fn visible_text(lines: &[&DebugLogLine]) -> String {
    lines.iter().map(|l| line_text(l)).collect::<Vec<_>>().join("\n")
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

fn target_zh(target: &str) -> &'static str {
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
        "tray" => "托盘",
        _ => "其他",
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

// ============================================================================
// 作者缓存 / 全部缓存（对齐主线 commands/debug.rs）
// ============================================================================

#[derive(Clone, Debug)]
pub struct AuthorEntry {
    pub id: String,
    pub name: String,
    pub at: u64,
}

fn authors_path() -> Option<PathBuf> {
    let lib = crate::data::load_settings()
        .active_library()
        .map(|l| l.path.clone())?;
    Some(PathBuf::from(lib).join(".saferoom").join("author-cache.json"))
}

pub fn authors_list() -> Vec<AuthorEntry> {
    let Some(p) = authors_path() else { return Vec::new() };
    let Ok(txt) = std::fs::read_to_string(&p) else { return Vec::new() };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(txt.trim_start_matches('\u{feff}')) else {
        return Vec::new();
    };
    let Some(map) = v.get("authors").and_then(|x| x.as_object()) else {
        return Vec::new();
    };
    let mut out: Vec<AuthorEntry> = map
        .iter()
        .filter_map(|(id, e)| {
            Some(AuthorEntry {
                id: id.clone(),
                name: e.get("name")?.as_str()?.to_owned(),
                at: e.get("at").and_then(|x| x.as_u64()).unwrap_or(0),
            })
        })
        .collect();
    out.sort_by(|a, b| b.at.cmp(&a.at));
    out
}

pub fn authors_clear() -> usize {
    let Some(p) = authors_path() else { return 0 };
    let removed = authors_list().len();
    let mut v = std::fs::read_to_string(&p)
        .ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(t.trim_start_matches('\u{feff}')).ok())
        .unwrap_or_else(|| serde_json::json!({}));
    if let Some(obj) = v.as_object_mut() {
        obj.insert("authors".to_owned(), serde_json::json!({}));
    }
    if let Ok(s) = serde_json::to_string_pretty(&v) {
        let _ = std::fs::write(&p, s);
    }
    removed
}

pub struct CacheItem {
    pub label: String,
    pub note: String,
    pub path: String,
    pub exists: bool,
    pub size: u64,
    pub mtime: u64,
    pub entries: Option<u64>,
    pub extra: String,
}

pub struct CacheReport {
    pub library: String,
    pub library_dir: String,
    pub total_size: u64,
    pub items: Vec<CacheItem>,
    pub memory: Vec<(String, String)>,
}

fn json_len(v: &serde_json::Value, keys: &[&str]) -> Option<u64> {
    for key in keys {
        match v.get(*key) {
            Some(serde_json::Value::Object(map)) => return Some(map.len() as u64),
            Some(serde_json::Value::Array(list)) => return Some(list.len() as u64),
            _ => {}
        }
    }
    v.as_object().map(|m| m.len() as u64)
}

fn probe(
    out: &mut Vec<CacheItem>,
    label: &str,
    note: &str,
    path: Option<PathBuf>,
    keys: &[&str],
) {
    let Some(path) = path else { return };
    let meta = std::fs::metadata(&path).ok();
    let exists = meta.is_some();
    let size = meta.as_ref().map(|m| m.len()).unwrap_or(0);
    let mtime = meta
        .as_ref()
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    let parsed = if exists && !keys.is_empty() {
        std::fs::read_to_string(&path)
            .ok()
            .and_then(|t| serde_json::from_str::<serde_json::Value>(t.trim_start_matches('\u{feff}')).ok())
    } else {
        None
    };
    let entries = parsed.as_ref().and_then(|v| json_len(v, keys));
    let extra = parsed
        .as_ref()
        .and_then(|v| v.get("version"))
        .and_then(|v| v.as_u64())
        .map(|v| format!("v{v}"))
        .unwrap_or_default();
    out.push(CacheItem {
        label: label.to_owned(),
        note: note.to_owned(),
        path: path.display().to_string(),
        exists,
        size,
        mtime,
        entries,
        extra,
    });
}

pub fn cache_report(s: &App) -> CacheReport {
    let cfg = crate::data::config_dir();
    let settings = crate::data::load_settings();
    let lib = settings.active_library();
    let state = lib
        .as_ref()
        .map(|l| PathBuf::from(&l.path).join(".saferoom"));

    let mut items = Vec::new();
    probe(&mut items, "设置", "外观、安装方式、代理、库列表——这个丢了才是真的丢", Some(cfg.join("settings.json")), &[]);
    probe(&mut items, "下载记录", "任务列表与历史（进度不写盘，重启未完成的标记为已取消）", Some(cfg.join("downloads.json")), &["tasks"]);
    probe(&mut items, "作者昵称", "作者 SteamID64 → 昵称，工坊网页抓到后存这里", state.as_ref().map(|d| d.join("author-cache.json")), &["authors"]);
    probe(&mut items, "启用状态", "自建库的「哪个 MOD 勾上了」，游戏库看 addonlist.txt", state.as_ref().map(|d| d.join("state.json")), &["enabled"]);
    probe(&mut items, "加载顺序", "每个 MOD 排第几位（越靠前越优先）；其余元数据都在各 MOD 自己的 meta.json 里", state.as_ref().map(|d| d.join("order.json")), &["order"]);
    probe(&mut items, "扫描缓存", "每个 vpk 的解析结果（文件数、addoninfo、内容标签），文件没变就直接复用", state.as_ref().map(|d| d.join("scan-cache.json")), &["entries"]);
    probe(&mut items, "路径冲突索引", "包内路径 → 占用它的 MOD，用来算覆盖关系", state.as_ref().map(|d| d.join("path-index.json")), &["mods"]);
    probe(&mut items, "应用清单", "清单本身和清单里的条目", state.as_ref().map(|d| d.join("lists.json")), &["lists"]);
    probe(&mut items, "多版本合集", "同一个 MOD 的不同版本之间的从属关系", state.as_ref().map(|d| d.join("groups.json")), &["groups"]);

    let thumbs = s.store.lock().map(|st| st.thumbs.len()).unwrap_or(0);
    let memory = vec![
        ("作者昵称表".to_owned(), format!("{} 条", authors_list().len())),
        ("封面缩略图".to_owned(), format!("{} 张（内存缓存）", thumbs)),
        ("后台日志".to_owned(), format!("{} / {} 条（环形缓冲）", count(), MAX_LINES)),
    ];
    let total_size = items.iter().filter(|i| i.exists).map(|i| i.size).sum();
    CacheReport {
        library: lib.map(|l| l.name.clone()).unwrap_or_else(|| "（还没有库）".to_owned()),
        library_dir: lib.map(|l| l.path.clone()).unwrap_or_default(),
        total_size,
        items,
        memory,
    }
}

fn fmt_size(n: u64) -> String {
    crate::theme::fmt_size(n)
}

// ============================================================================
// 视图
// ============================================================================

/// 缓存面板展开 / 收起过渡：「作者缓存」与「全部缓存」共用同一套对称动效——
/// 同一时长、同一缓动（EASE_IN_OUT）与镜像的 6pt 垂直位移 + 淡入淡出；
/// 退出时保留布局槽位平滑收拢，让下方内容跟着一起滑动，而不是瞬间跳位。
fn cache_panel_motion(s: &App) -> (Transition, Anim, Anim) {
    let ms = s.applied.motion_ms.min(220);
    if ms == 0 {
        return (Transition::none(), Anim::INSTANT, Anim::INSTANT);
    }
    let motion = Anim::new(Curve::tween(ms as f32 / 1000.0, Easing::EASE_IN_OUT));
    (
        Transition::opacity()
            .combined(Transition::offset(0.0, -6.0))
            .hold_layout(),
        motion,
        motion,
    )
}

fn btn(k: &Kit, label: &str, active: bool, press: impl Fn(&mut App, &mut Tx) + 'static) -> El {
    let c = &k.c;
    row()
        .h(26.0)
        .px(10.0)
        .center_y()
        .radius(6.0)
        .fill(if active { theme::tok::ok_soft() } else { theme::tok::panel() })
        .border(1.0, if active { theme::tok::ok_line() } else { c.border_base })
        .cursor(rune::Cursor::Pointer)
        .label(label.to_owned())
        .on_press(press)
        .child(
            text(label.to_owned())
                .font(TextStyle::new(11.5, if active { 600.0 } else { 400.0 }))
                .color(if active { theme::tok::ok_text() } else { c.text_base }),
        )
}

fn link_btn(label: &str, danger: bool, press: impl Fn(&mut App, &mut Tx) + 'static) -> El {
    row()
        .h(22.0)
        .px(4.0)
        .center_y()
        .cursor(rune::Cursor::Pointer)
        .label(label.to_owned())
        .on_press(press)
        .child(
            text(label.to_owned())
                .font(TextStyle::new(11.0, 500.0))
                .color(if danger { theme::tok::danger_text() } else { theme::tok::accent_text() }),
        )
}

fn filter_chip(s: &App, idx: usize, label: &str) -> El {
    let on = s.dbg_filter == idx;
    row()
        .h(22.0)
        .px(9.0)
        .center_y()
        .radius(999.0)
        .fill(if on { theme::tok::accent_soft() } else { theme::tok::panel() })
        .border(1.0, if on { theme::tok::accent() } else { theme::tok::border() })
        .cursor(rune::Cursor::Pointer)
        .label(label.to_owned())
        .on_press(move |s: &mut App, _tx: &mut Tx| s.dbg_filter = idx)
        .child(
            text(label.to_owned())
                .font(TextStyle::new(11.0, if on { 600.0 } else { 400.0 }))
                .color(if on { theme::tok::accent_text() } else { theme::tok::text2() }),
        )
}

/// 调试窗口的视图函数（注册到 `SharedWindowSpec::new`）。
pub fn debug_view(s: &App, _cx: &mut Cx<App>) -> El {
    let k = &s.kit;
    let c = &k.c;
    let t = theme::cur();
    let lines = snapshot(MAX_LINES);
    let errs = lines.iter().filter(|l| l.level == "error").count();
    let warns = lines.iter().filter(|l| l.level == "warn").count();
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
    let vis_copy = visible_text(&visible);
    let (panel_t, panel_in, panel_out) = cache_panel_motion(s);

    // ---- 顶栏：标题 + 统计 + 工具按钮（主线 .bar） ----
    let bar = row()
        .w_full()
        .px(12.0)
        .py(10.0)
        .gap(12.0)
        .center_y()
        .justify_between()
        .flex_wrap()
        .fill(theme::tok::panel())
        .border_sides([0.0, 0.0, 1.0, 0.0], theme::tok::border())
        .child(
            row()
                .gap(8.0)
                .center_y()
                .child(el().size(8.0, 8.0).radius(999.0).fill(theme::tok::ok_text()))
                .child(text("后台日志".to_owned()).font(TextStyle::new(13.0, 650.0)).color(c.text_base))
                .child(
                    row()
                        .gap(6.0)
                        .center_y()
                        .child(text(format!("{} 条", lines.len())).font(TextStyle::new(11.0, 400.0)).color(c.text_muted))
                        .children(if errs > 0 {
                            Some(text(format!("{errs} 错误")).font(TextStyle::new(11.0, 500.0)).color(theme::tok::danger_text()))
                        } else {
                            None
                        })
                        .children(if warns > 0 {
                            Some(text(format!("{warns} 警告")).font(TextStyle::new(11.0, 500.0)).color(theme::tok::warn_text()))
                        } else {
                            None
                        }),
                ),
        )
        .child(
            row()
                .gap(6.0)
                .center_y()
                .child(
                    rune_kit::TextInput::new(&s.dbg_kw)
                        .placeholder("过滤关键字…")
                        .width(Some(170.0))
                        .height(26.0)
                        .on_edit(|s: &mut App| &mut s.dbg_kw)
                        .build(k),
                )
                .child(btn(k, if s.dbg_paused { "已暂停" } else { "实时" }, !s.dbg_paused, |s: &mut App, _tx| {
                    s.dbg_paused = !s.dbg_paused;
                }))
                .child(btn(k, "清空", false, |_s: &mut App, _tx| {
                    clear();
                }))
                .child(btn(k, "导出", false, |_s: &mut App, tx: &mut Tx| {
                    let options = rune::FileDialogOptions {
                        title: "导出后台日志".to_owned(),
                        file_name: Some(format!("debug-{}.log", now_ms())),
                        filters: vec![("日志文件".to_owned(), vec!["log".to_owned(), "txt".to_owned()])],
                        ..Default::default()
                    };
                    tx.save_file(options, |s: &mut App, result, _tx| {
                        if let Ok(Some(path)) = result {
                            match std::fs::write(&path, export_text()) {
                                Ok(_) => {
                                    s.dbg_exported = Some(path.display().to_string());
                                    s.dbg_hint.clear();
                                    info("debug", format!("日志已导出：{}", path.display()));
                                }
                                Err(e) => s.dbg_hint = format!("导出失败：{e}"),
                            }
                        }
                    });
                }))
                .child(btn(k, "复制", false, move |_s: &mut App, tx: &mut Tx| {
                    tx.copy(vis_copy.clone());
                }))
                .child(btn(k, "作者缓存", s.dbg_authors_open, |s: &mut App, _tx| {
                    s.dbg_authors_open = !s.dbg_authors_open;
                    if s.dbg_authors_open {
                        s.dbg_authors_note.clear();
                    }
                }))
                .child(btn(k, "全部缓存", s.dbg_caches_open, |s: &mut App, _tx| {
                    s.dbg_caches_open = !s.dbg_caches_open;
                    if s.dbg_caches_open {
                        s.dbg_caches_note.clear();
                    }
                })),
        );

    // ---- 筛选行（主线 .filters） ----
    let mut filters = row()
        .w_full()
        .px(12.0)
        .py(8.0)
        .gap(6.0)
        .center_y()
        .flex_wrap()
        .fill(theme::tok::panel())
        .border_sides([0.0, 0.0, 1.0, 0.0], theme::tok::border());
    for (i, (_, label)) in FILTERS.iter().enumerate() {
        filters = filters.child(filter_chip(s, i, label));
    }
    filters = filters.child(
        row()
            .gap(5.0)
            .center_y()
            .cursor(rune::Cursor::Pointer)
            .label("自动滚动")
            .on_press(|s: &mut App, _tx: &mut Tx| s.dbg_follow = !s.dbg_follow)
            .child(
                row()
                    .size(14.0, 14.0)
                    .center()
                    .radius(4.0)
                    .fill(if s.dbg_follow { theme::tok::accent() } else { theme::tok::panel() })
                    .border(1.0, if s.dbg_follow { theme::tok::accent() } else { theme::tok::border_strong() })
                    .child(if s.dbg_follow {
                        icon(&CHECK, 10.0).color(rune::Color::WHITE)
                    } else {
                        el()
                    }),
            )
            .child(text("自动滚动".to_owned()).font(TextStyle::new(11.0, 400.0)).color(c.text_muted)),
    );

    let mut root = col()
        .key("debug-console")
        .w_full()
        .h_full()
        .fill(t.bg)
        .gradient(t.bg_top, t.bg_bottom)
        .child(bar)
        .child(filters);

    if !s.dbg_hint.is_empty() {
        root = root.child(
            row()
                .w_full()
                .px(12.0)
                .py(6.0)
                .fill(theme::tok::warn_soft())
                .child(text(s.dbg_hint.clone()).font(TextStyle::new(11.0, 400.0)).color(theme::tok::warn_text())),
        );
    }
    if let Some(path) = &s.dbg_exported {
        let p = path.clone();
        root = root.child(
            row()
                .w_full()
                .px(12.0)
                .py(5.0)
                .gap(10.0)
                .center_y()
                .fill(theme::tok::ok_soft())
                .border_sides([0.0, 0.0, 1.0, 0.0], theme::tok::border())
                .child(text(path.clone()).font(TextStyle::new(11.0, 400.0).mono()).color(c.text_muted).grow(1.0).min_w(0.0).truncate())
                .child(link_btn("打开", false, move |_s: &mut App, tx: &mut Tx| {
                    let _ = tx.reveal_path(std::path::Path::new(&p));
                }))
                .child(link_btn("收起", false, |s: &mut App, _tx: &mut Tx| {
                    s.dbg_exported = None;
                })),
        );
    }

    // ---- 作者缓存面板 ----
    if s.dbg_authors_open {
        let list = authors_list();
        let panel = col()
            .key("dbg-authors-panel")
            .w_full()
            .fill(theme::tok::panel())
            .transition(panel_t)
            .transition_motion(panel_in, panel_out)
            .border_sides([0.0, 0.0, 1.0, 0.0], theme::tok::border())
            .child(
                row()
                    .w_full()
                    .px(12.0)
                    .py(7.0)
                    .gap(8.0)
                    .center_y()
                    .flex_wrap()
                    .border_sides([0.0, 0.0, 1.0, 0.0], theme::tok::border())
                    .child(text("作者缓存".to_owned()).font(TextStyle::new(12.0, 650.0)).color(c.text_base))
                    .child(text(format!("{} 条", list.len())).font(TextStyle::new(11.0, 400.0)).color(c.text_muted))
                    .child(text(s.dbg_authors_note.clone()).font(TextStyle::new(11.0, 400.0)).color(c.text_faint).truncate().grow(1.0).min_w(0.0))
                    .child(link_btn("刷新", false, |s: &mut App, _tx| s.dbg_authors_note.clear()))
                    .child(link_btn(
                        if s.dbg_authors_clear_armed { "确认清空" } else { "清空" },
                        true,
                        |s: &mut App, _tx| {
                            if !s.dbg_authors_clear_armed {
                                s.dbg_authors_clear_armed = true;
                            } else {
                                let n = authors_clear();
                                s.dbg_authors_clear_armed = false;
                                s.dbg_authors_note = format!("已清空 {n} 条；下次解析工坊物品时会重新写入。");
                            }
                        },
                    ))
                    .child(link_btn("收起", false, |s: &mut App, _tx| {
                        s.dbg_authors_open = false;
                        s.dbg_authors_clear_armed = false;
                    })),
            );
        let mut body = col()
            .w_full()
            .px(12.0)
            .py(6.0)
            .min_h(0.0)
            .max_h(190.0)
            .scroll(ScrollSpec { stick_bottom: false });
        if list.is_empty() {
            body = body.child(
                text("还没有缓存。打开任意工坊 MOD 的详情面板、或解析一个工坊物品，就会写入这里。".to_owned())
                    .font(TextStyle::new(11.5, 400.0))
                    .color(c.text_muted),
            );
        }
        for a in list.iter().take(200) {
            body = body.child(
                row()
                    .w_full()
                    .gap(10.0)
                    .center_y()
                    .py(3.0)
                    .border_sides([0.0, 0.0, 1.0, 0.0], theme::tok::line_soft())
                    .child(text(a.id.clone()).font(TextStyle::new(11.0, 400.0).mono()).color(c.text_muted).w(132.0).truncate())
                    .child(text(a.name.clone()).font(TextStyle::new(11.5, 400.0)).color(c.text_base).grow(1.0).min_w(0.0).truncate())
                    .child(text(format_date(a.at)).font(TextStyle::new(10.5, 400.0).mono()).color(c.text_faint)),
            );
        }
        root = root.child(panel.child(body));
    }

    // ---- 全部缓存面板 ----
    if s.dbg_caches_open {
        let rep = cache_report(s);
        let panel = col()
            .key("dbg-caches-panel")
            .w_full()
            .fill(theme::tok::panel())
            .transition(panel_t)
            .transition_motion(panel_in, panel_out)
            .border_sides([0.0, 0.0, 1.0, 0.0], theme::tok::border())
            .child(
                row()
                    .w_full()
                    .px(12.0)
                    .py(7.0)
                    .gap(8.0)
                    .center_y()
                    .flex_wrap()
                    .border_sides([0.0, 0.0, 1.0, 0.0], theme::tok::border())
                    .child(text("全部缓存".to_owned()).font(TextStyle::new(12.0, 650.0)).color(c.text_base))
                    .child(text(format!("{} 个文件 · {}", rep.items.len(), fmt_size(rep.total_size))).font(TextStyle::new(11.0, 400.0)).color(c.text_muted))
                    .child(text(s.dbg_caches_note.clone()).font(TextStyle::new(11.0, 400.0)).color(c.text_faint).truncate().grow(1.0).min_w(0.0))
                    .child(link_btn("收起", false, |s: &mut App, _tx| s.dbg_caches_open = false)),
            );
        let mut body = col()
            .w_full()
            .px(12.0)
            .py(6.0)
            .gap(2.0)
            .min_h(0.0)
            .max_h(230.0)
            .scroll(ScrollSpec { stick_bottom: false })
            .child(
                row()
                    .w_full()
                    .gap(6.0)
                    .child(text(format!("库：{}", rep.library)).font(TextStyle::new(11.0, 400.0)).color(c.text_muted))
                    .child(text(rep.library_dir).font(TextStyle::new(10.5, 400.0).mono()).color(c.text_faint).truncate()),
            );
        for it in &rep.items {
            let note = it.note.clone();
            let path = it.path.clone();
            body = body.child(
                row()
                    .w_full()
                    .gap(10.0)
                    .center_y()
                    .py(3.0)
                    .border_sides([0.0, 0.0, 1.0, 0.0], theme::tok::line_soft())
                    .label(note)
                    .child(
                        row()
                            .w(148.0)
                            .gap(4.0)
                            .center_y()
                            .child(text(it.label.clone()).font(TextStyle::new(11.5, 400.0)).color(c.text_base).truncate())
                            .children(if it.extra.is_empty() {
                                None
                            } else {
                                Some(text(it.extra.clone()).font(TextStyle::new(9.5, 500.0)).color(c.text_muted))
                            })
                            .children(if it.exists {
                                None
                            } else {
                                Some(text("无".to_owned()).font(TextStyle::new(9.5, 500.0)).color(c.text_faint))
                            }),
                    )
                    .child(
                        text(it.entries.map(|n| format!("{n} 条")).unwrap_or_else(|| "—".to_owned()))
                            .font(TextStyle::new(11.0, 400.0))
                            .color(c.text_muted)
                            .w(82.0),
                    )
                    .child(
                        text(if it.exists { fmt_size(it.size) } else { "—".to_owned() })
                            .font(TextStyle::new(11.0, 400.0))
                            .color(c.text_muted)
                            .w(66.0),
                    )
                    .child(
                        text(if it.mtime > 0 { format_date(it.mtime) } else { "—".to_owned() })
                            .font(TextStyle::new(10.5, 400.0).mono())
                            .color(c.text_muted)
                            .w(118.0),
                    )
                    .child(
                        row()
                            .grow(1.0)
                            .min_w(0.0)
                            .cursor(rune::Cursor::Pointer)
                            .label("定位此缓存文件")
                            .on_press(move |_s: &mut App, tx: &mut Tx| {
                                let _ = tx.reveal_path(std::path::Path::new(&path));
                            })
                            .child(text(it.path.clone()).font(TextStyle::new(11.0, 400.0).mono()).color(theme::tok::accent_text()).truncate()),
                    ),
            );
        }
        if !rep.memory.is_empty() {
            let mut chips = row().w_full().gap(6.0).flex_wrap().mt(8.0);
            for (label, val) in rep.memory {
                chips = chips.child(
                    row()
                        .h(20.0)
                        .px(7.0)
                        .gap(5.0)
                        .center_y()
                        .radius(5.0)
                        .fill(theme::tok::fill())
                        .border(1.0, theme::tok::border())
                        .child(text(label).font(TextStyle::new(10.5, 650.0)).color(c.text_muted))
                        .child(text(val).font(TextStyle::new(10.5, 400.0)).color(c.text_muted)),
                );
            }
            body = body.child(chips);
        }
        root = root.child(panel.child(body));
    }

    // ---- 日志列表（主线 .list / .row） ----
    let mut list = col().w_full().px(12.0).py(6.0).gap(0.0);
    if visible.is_empty() {
        list = list.child(
            text("还没有日志。在主窗口里操作一下试试。".to_owned())
                .font(TextStyle::new(11.5, 400.0))
                .color(c.text_muted),
        );
    }
    for l in &visible {
        let msg = l.message.clone();
        let lv = level_zh(l.level);
        let tg = target_zh(l.target);
        let color = match l.level {
            "error" => theme::tok::danger_text(),
            "warn" => theme::tok::warn_text(),
            "net" => theme::tok::accent_text(),
            _ => c.text_base,
        };
        let lv_color = if matches!(l.level, "error" | "warn" | "net") { color } else { c.text_muted };
        let seq = l.seq;
        let copied = s.dbg_copied_seq == Some(seq);
        let copy_txt = line_text(l);
        list = list.child(
            row()
                .w_full()
                .gap(8.0)
                .items_start()
                .py(1.0)
                .px(4.0)
                .radius(4.0)
                .hover_fill(theme::tok::accent_soft())
                .child(text(time_of(l.ts_ms)).font(TextStyle::new(11.0, 400.0).mono()).color(c.text_faint).w(82.0).truncate())
                .child(text(lv.to_owned()).font(TextStyle::new(10.0, 400.0)).color(lv_color).w(46.0).truncate())
                .child(text(tg.to_owned()).font(TextStyle::new(11.0, 400.0)).color(c.text_muted).w(66.0).truncate())
                .child(text(msg).font(TextStyle::new(11.5, 400.0).mono()).color(color).grow(1.0).min_w(0.0).wrap())
                .child(
                    row()
                        .size(20.0, 16.0)
                        .center()
                        .radius(3.0)
                        .hover_fill(theme::tok::accent_soft())
                        .cursor(rune::Cursor::Pointer)
                        .label("复制这一行")
                        .on_press(move |s: &mut App, tx: &mut Tx| {
                            tx.copy(copy_txt.clone());
                            s.dbg_copied_seq = Some(seq);
                            s.dbg_copied_at = now_ms();
                        })
                        .child(
                            text(if copied { "✓".to_owned() } else { "⧉".to_owned() })
                                .font(TextStyle::new(11.0, 500.0))
                                .color(if copied { theme::tok::ok_text() } else { c.text_faint }),
                        ),
                ),
        );
    }
    root.child(
        el()
            .key("dbg-log-scroll")
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .scroll(ScrollSpec { stick_bottom: s.dbg_follow && !s.dbg_paused })
            .child(list),
    )
}
