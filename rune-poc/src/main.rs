//! SafeRoom 的 Rune 原型：MOD 列表页（网格 / 列表 + 搜索 / 筛选 / 排序 + 详情面板）
//!
//! 数据直接读取本机真实库：`D:\mod\.saferoom\scan-cache.json`、`state.json`、`order.json`，
//! 封面读取 `D:\mod\<workshopId>\<coverName>`。启用开关只改内存，不写回 state.json。

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use rune::{
    Align, AppSpec, Color, Cx, Drag, El, FrameOutcome, GrowthSpec, Icon, Image, ImageCache, Phase,
    ScrollSpec, Shadow, Shape, Side, SurfaceFit, TextEdit, TextStyle, Titlebar, Tx, Waker, canvas,
    col, el, hex, icon, row, text,
};
use rune_kit::{
    Button, ButtonVariant, ControlSize, Kit, PaletteSeed, Radius, SegmentedControl, Switch,
    TextInput,
};
use serde::Deserialize;

const DATA_DIR: &str = r"D:\mod\.saferoom";
const MOD_ROOT: &str = r"D:\mod";

const CELL_W: f32 = 272.0;
const CELL_H: f32 = 268.0;
const COVER_H: f32 = 150.0;
const LIST_PITCH: f32 = 62.0;
const LIST_ROW_H: f32 = 56.0;

static SEARCH: Icon = Icon {
    name: "sr-search",
    view: 16.0,
    body: r#"<circle cx="7" cy="7" r="3.75" stroke="currentColor" stroke-width="1.3" fill="none"/><path d="M10 10L13 13" stroke="currentColor" stroke-width="1.3" stroke-linecap="round"/>"#,
};

const TITLEBAR_H: f32 = 48.0;

/// 应用标记（对应原版 `BrandMark.vue`：深色圆角底 + 包裹箱 + 血红勾）。
static BRAND: Icon = Icon {
    name: "sr-brand",
    view: 128.0,
    body: r##"<rect x="1" y="1" width="126" height="126" rx="27" fill="#1b2029" stroke="#2b323d"/><path d="M64 22 100 42v44L64 106 28 86V42z" fill="none" stroke="#e9edf3" stroke-width="6" stroke-linejoin="round"/><path d="M28 42 64 62l36-20M64 62v44" fill="none" stroke="#7d8794" stroke-width="5" stroke-linejoin="round"/><path d="M50 70l10 10 20-22" fill="none" stroke="#e8564a" stroke-width="7" stroke-linecap="round" stroke-linejoin="round"/>"##,
};

// 标题栏导航与工具图标：24×24 描边，路径取自原版 `src/components/icon-paths.ts`
static HOME: Icon = Icon {
    name: "sr-home",
    view: 24.0,
    body: r#"<path d="M4 10.5 12 3l8 7.5" stroke="currentColor" stroke-width="1.6" fill="none" stroke-linecap="round" stroke-linejoin="round"/><path d="M6.2 9.6V20h11.6V9.6" stroke="currentColor" stroke-width="1.6" fill="none" stroke-linecap="round" stroke-linejoin="round"/><path d="M10 20v-5.2h4V20" stroke="currentColor" stroke-width="1.6" fill="none" stroke-linecap="round" stroke-linejoin="round"/>"#,
};
static LIBRARY: Icon = Icon {
    name: "sr-library",
    view: 24.0,
    body: r#"<rect x="3.4" y="4.4" width="7.6" height="15.2" rx="1.7" stroke="currentColor" stroke-width="1.6" fill="none"/><rect x="13" y="4.4" width="7.6" height="15.2" rx="1.7" stroke="currentColor" stroke-width="1.6" fill="none"/><path d="M5.8 8h2.8M15.4 8h2.8" stroke="currentColor" stroke-width="1.6" fill="none" stroke-linecap="round"/>"#,
};
static WORKSHOP: Icon = Icon {
    name: "sr-workshop",
    view: 24.0,
    body: r#"<circle cx="12" cy="12" r="8.4" stroke="currentColor" stroke-width="1.6" fill="none"/><path d="M3.6 12h16.8" stroke="currentColor" stroke-width="1.6" fill="none"/><path d="M12 3.6c2.6 2.5 2.6 14.4 0 16.8" stroke="currentColor" stroke-width="1.6" fill="none"/><path d="M12 3.6c-2.6 2.5-2.6 14.4 0 16.8" stroke="currentColor" stroke-width="1.6" fill="none"/>"#,
};
static DOWNLOAD: Icon = Icon {
    name: "sr-download",
    view: 24.0,
    body: r#"<path d="M12 3.6v10.8" stroke="currentColor" stroke-width="1.6" fill="none" stroke-linecap="round"/><path d="M7.6 10.4 12 14.8l4.4-4.4" stroke="currentColor" stroke-width="1.6" fill="none" stroke-linecap="round" stroke-linejoin="round"/><path d="M4.6 19.4h14.8" stroke="currentColor" stroke-width="1.6" fill="none" stroke-linecap="round"/>"#,
};
static WRENCH: Icon = Icon {
    name: "sr-wrench",
    view: 24.0,
    body: r#"<path d="M14.7 6.3a3.9 3.9 0 0 0 5 5L21 12l-3 3-8.5 8.5-2.5-2.5L15 13l-2-2-8 8 2.5 2.5" stroke="currentColor" stroke-width="1.6" fill="none" stroke-linecap="round" stroke-linejoin="round"/><path d="M14.7 6.3 18 3l3 3-3.3 3.3" stroke="currentColor" stroke-width="1.6" fill="none" stroke-linecap="round" stroke-linejoin="round"/>"#,
};
static SLIDERS: Icon = Icon {
    name: "sr-sliders",
    view: 24.0,
    body: r#"<path d="M4 7h9M17 7h3M4 12h3M11 12h9M4 17h10M18 17h2" stroke="currentColor" stroke-width="1.6" fill="none" stroke-linecap="round"/><circle cx="15" cy="7" r="2" stroke="currentColor" stroke-width="1.6" fill="none"/><circle cx="9" cy="12" r="2" stroke="currentColor" stroke-width="1.6" fill="none"/><circle cx="16" cy="17" r="2" stroke="currentColor" stroke-width="1.6" fill="none"/>"#,
};
static LAYERS: Icon = Icon {
    name: "sr-layers",
    view: 24.0,
    body: r#"<path d="M12 3.2 3.2 8l8.8 4.8L20.8 8z" stroke="currentColor" stroke-width="1.6" fill="none" stroke-linejoin="round"/><path d="M3.2 12.6 12 17.4l8.8-4.8" stroke="currentColor" stroke-width="1.6" fill="none" stroke-linecap="round" stroke-linejoin="round"/><path d="M3.2 17 12 21.8 20.8 17" stroke="currentColor" stroke-width="1.6" fill="none" stroke-linecap="round" stroke-linejoin="round"/>"#,
};
static SUN: Icon = Icon {
    name: "sr-sun",
    view: 24.0,
    body: r#"<circle cx="12" cy="12" r="4" stroke="currentColor" stroke-width="1.6" fill="none"/><path d="M12 2.6v2.2M12 19.2v2.2M4.2 4.2l1.6 1.6M18.2 18.2l1.6 1.6M2.6 12h2.2M19.2 12h2.2M4.2 19.8l1.6-1.6M18.2 5.8l1.6-1.6" stroke="currentColor" stroke-width="1.6" fill="none" stroke-linecap="round"/>"#,
};
static WIN_MIN: Icon = Icon {
    name: "sr-win-min",
    view: 10.0,
    body: r#"<path d="M0 5h10" stroke="currentColor" stroke-width="1" fill="none"/>"#,
};
static WIN_MAX: Icon = Icon {
    name: "sr-win-max",
    view: 10.0,
    body: r#"<rect x="0.5" y="0.5" width="9" height="9" rx="1.2" stroke="currentColor" stroke-width="1" fill="none"/>"#,
};
static WIN_RESTORE: Icon = Icon {
    name: "sr-win-restore",
    view: 10.0,
    body: r#"<path d="M3.5 3.5V2.5h6v6h-1" stroke="currentColor" stroke-width="1" fill="none"/><rect x="0.5" y="3.5" width="6" height="6" rx="0.8" stroke="currentColor" stroke-width="1" fill="none"/>"#,
};
static WIN_CLOSE: Icon = Icon {
    name: "sr-win-close",
    view: 10.0,
    body: r#"<path d="M0.5 0.5l9 9M9.5 0.5l-9 9" stroke="currentColor" stroke-width="1" fill="none"/>"#,
};

static NAV_ITEMS: [(&str, &Icon); 5] = [
    ("首页", &HOME),
    ("MOD 库", &LIBRARY),
    ("工坊", &WORKSHOP),
    ("下载", &DOWNLOAD),
    ("工具箱", &WRENCH),
];

// ---------------------------------------------------------------------------
// 性能采集：本进程 CPU / 内存（Win32 FFI，无额外依赖）
// ---------------------------------------------------------------------------

#[cfg(windows)]
mod win_perf {
    use std::ffi::c_void;

    #[repr(C)]
    struct FileTime {
        lo: u32,
        hi: u32,
    }

    #[repr(C)]
    struct ProcessMemoryCounters {
        cb: u32,
        page_fault_count: u32,
        peak_working_set_size: usize,
        working_set_size: usize,
        quota_peak_paged_pool_usage: usize,
        quota_paged_pool_usage: usize,
        quota_peak_non_paged_pool_usage: usize,
        quota_non_paged_pool_usage: usize,
        pagefile_usage: usize,
        peak_pagefile_usage: usize,
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn GetCurrentProcess() -> *mut c_void;
        fn GetProcessTimes(
            h: *mut c_void,
            creation: *mut FileTime,
            exit: *mut FileTime,
            kernel: *mut FileTime,
            user: *mut FileTime,
        ) -> i32;
        fn GetSystemTimes(idle: *mut FileTime, kernel: *mut FileTime, user: *mut FileTime) -> i32;
        fn K32GetProcessMemoryInfo(
            h: *mut c_void,
            counters: *mut ProcessMemoryCounters,
            cb: u32,
        ) -> i32;
    }

    fn ft_u64(f: &FileTime) -> u64 {
        ((f.hi as u64) << 32) | f.lo as u64
    }

    pub struct Counters {
        /// 本进程累计 CPU 时间（内核 + 用户，100ns）
        pub proc_time: u64,
        /// 全系统累计 CPU 时间（内核 + 用户，100ns，已含各核心）
        pub sys_total: u64,
        /// 本进程工作集（字节）
        pub mem_bytes: u64,
    }

    pub fn sample() -> Option<Counters> {
        unsafe {
            let h = GetCurrentProcess();
            let mut c = FileTime { lo: 0, hi: 0 };
            let mut e = FileTime { lo: 0, hi: 0 };
            let mut k = FileTime { lo: 0, hi: 0 };
            let mut u = FileTime { lo: 0, hi: 0 };
            if GetProcessTimes(h, &mut c, &mut e, &mut k, &mut u) == 0 {
                return None;
            }
            let proc_time = ft_u64(&k) + ft_u64(&u);

            let mut idle = FileTime { lo: 0, hi: 0 };
            let mut sk = FileTime { lo: 0, hi: 0 };
            let mut su = FileTime { lo: 0, hi: 0 };
            if GetSystemTimes(&mut idle, &mut sk, &mut su) == 0 {
                return None;
            }
            let sys_total = ft_u64(&sk) + ft_u64(&su);

            let mut mc = ProcessMemoryCounters {
                cb: std::mem::size_of::<ProcessMemoryCounters>() as u32,
                page_fault_count: 0,
                peak_working_set_size: 0,
                working_set_size: 0,
                quota_peak_paged_pool_usage: 0,
                quota_paged_pool_usage: 0,
                quota_peak_non_paged_pool_usage: 0,
                quota_non_paged_pool_usage: 0,
                pagefile_usage: 0,
                peak_pagefile_usage: 0,
            };
            let ok = K32GetProcessMemoryInfo(h, &mut mc, mc.cb) != 0;
            Some(Counters {
                proc_time,
                sys_total,
                mem_bytes: if ok { mc.working_set_size as u64 } else { 0 },
            })
        }
    }

    // ---- GPU：PDH `\GPU Engine(*)\Utilization Percentage` ----

    const PDH_FMT_DOUBLE: u32 = 0x0000_0200;
    const PDH_MORE_DATA: i32 = 0x8000_07D2u32 as i32;

    #[link(name = "pdh")]
    extern "system" {
        fn PdhOpenQueryW(data_source: *const u16, user_data: usize, query: *mut isize) -> i32;
        fn PdhAddEnglishCounterW(
            query: isize,
            path: *const u16,
            user_data: usize,
            counter: *mut isize,
        ) -> i32;
        fn PdhCollectQueryData(query: isize) -> i32;
        fn PdhGetFormattedCounterArrayW(
            counter: isize,
            format: u32,
            buffer_size: *mut u32,
            item_count: *mut u32,
            item_buffer: *mut c_void,
        ) -> i32;
        fn PdhCloseQuery(query: isize) -> i32;
    }

    /// `PDH_FMT_COUNTERVALUE`：CStatus 在前，后面才是 8 字节 union（按 double 读）。
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct PdhFmtCountervalue {
        status: u32,
        value: f64,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct PdhFmtCountervalueItemW {
        sz_name: *mut u16,
        fmt_value: PdhFmtCountervalue,
    }

    impl Default for PdhFmtCountervalueItemW {
        fn default() -> Self {
            Self {
                sz_name: std::ptr::null_mut(),
                fmt_value: PdhFmtCountervalue {
                    status: 0,
                    value: 0.0,
                },
            }
        }
    }

    /// PDH GPU 引擎利用率查询。打开时先 collect 一次建基线，之后每次 `sample` 读增量。
    pub struct GpuQuery {
        query: isize,
        counter: isize,
    }

    impl Drop for GpuQuery {
        fn drop(&mut self) {
            unsafe {
                PdhCloseQuery(self.query);
            }
        }
    }

    fn parse_gpu_engine_pid(name: &str) -> Option<u32> {
        name.strip_prefix("pid_")?.split('_').next()?.parse::<u32>().ok()
    }

    impl GpuQuery {
        pub fn open() -> Option<Self> {
            unsafe {
                let mut query: isize = 0;
                if PdhOpenQueryW(std::ptr::null(), 0, &mut query) != 0 {
                    return None;
                }
                let path: Vec<u16> = r"\GPU Engine(*)\Utilization Percentage"
                    .encode_utf16()
                    .chain(std::iter::once(0))
                    .collect();
                let mut counter: isize = 0;
                if PdhAddEnglishCounterW(query, path.as_ptr(), 0, &mut counter) != 0 {
                    PdhCloseQuery(query);
                    return None;
                }
                // 第一次 collect 建基线（此时还读不出差值）
                PdhCollectQueryData(query);
                Some(Self { query, counter })
            }
        }

        /// 再 collect 一次，取所有 GPU 引擎实例，按本进程 PID 求和。
        pub fn sample(&self, pid: u32) -> Option<f64> {
            unsafe {
                if PdhCollectQueryData(self.query) != 0 {
                    return None;
                }
                let mut size = 0u32;
                let mut count = 0u32;
                let rc = PdhGetFormattedCounterArrayW(
                    self.counter,
                    PDH_FMT_DOUBLE,
                    &mut size,
                    &mut count,
                    std::ptr::null_mut(),
                );
                if rc != PDH_MORE_DATA || size == 0 {
                    return None;
                }
                let capacity =
                    (size as usize / std::mem::size_of::<PdhFmtCountervalueItemW>()) + 2;
                let mut items = vec![PdhFmtCountervalueItemW::default(); capacity];
                let rc = PdhGetFormattedCounterArrayW(
                    self.counter,
                    PDH_FMT_DOUBLE,
                    &mut size,
                    &mut count,
                    items.as_mut_ptr() as *mut c_void,
                );
                if rc != 0 {
                    return None;
                }
                let mut total = 0.0f64;
                for item in items.iter().take(count as usize) {
                    if item.sz_name.is_null() || item.fmt_value.status != 0 {
                        continue;
                    }
                    let mut ptr = item.sz_name;
                    let mut units = Vec::new();
                    while *ptr != 0 {
                        units.push(*ptr);
                        ptr = ptr.add(1);
                    }
                    let name = String::from_utf16_lossy(&units);
                    if parse_gpu_engine_pid(&name) == Some(pid) {
                        total += item.fmt_value.value;
                    }
                }
                Some(total.max(0.0))
            }
        }
    }
}

#[cfg(not(windows))]
mod win_perf {
    pub struct Counters {
        pub proc_time: u64,
        pub sys_total: u64,
        pub mem_bytes: u64,
    }
    pub fn sample() -> Option<Counters> {
        None
    }
    pub struct GpuQuery;
    impl GpuQuery {
        pub fn open() -> Option<Self> {
            None
        }
        pub fn sample(&self, _pid: u32) -> Option<f64> {
            None
        }
    }
}

/// `on_frame_encoded` 在 UI 线程上记下每一帧的时间戳（Drawn + Unchanged，跳过 Skipped），
/// `poll` 每 250ms 取走，用相邻帧间隔算帧率——按帧间隔而不是固定窗口数帧，
/// 不会因为帧落在窗口边界上出现 ±1 帧的量化抖动（满帧时恒为刷新率）。
static FRAME_TIMES: OnceLock<Mutex<Vec<Instant>>> = OnceLock::new();

fn frame_times() -> &'static Mutex<Vec<Instant>> {
    FRAME_TIMES.get_or_init(|| Mutex::new(Vec::with_capacity(64)))
}

/// 显示器刷新率 ×100（`FrameEncoded::refresh_hz`）。事件触发的即时重绘可能让一秒内的
/// 帧数略超刷新率，读数按刷新率封顶，和原版 rAF 永远不超过刷新率一致。
static REFRESH_CENTIHZ: AtomicU32 = AtomicU32::new(0);

// ---------------------------------------------------------------------------
// 窗口位置（自绘标题栏拖动用）
// ---------------------------------------------------------------------------

#[cfg(windows)]
mod win_pos {
    use std::ffi::c_void;

    #[repr(C)]
    struct Rect {
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
    }

    #[repr(C)]
    struct Point {
        x: i32,
        y: i32,
    }

    #[link(name = "user32")]
    extern "system" {
        fn GetActiveWindow() -> *mut c_void;
        fn GetWindowRect(hwnd: *mut c_void, rect: *mut Rect) -> i32;
        fn SetWindowPos(
            hwnd: *mut c_void,
            after: *mut c_void,
            x: i32,
            y: i32,
            cx: i32,
            cy: i32,
            flags: u32,
        ) -> i32;
        fn GetCursorPos(point: *mut Point) -> i32;
        fn IsZoomed(hwnd: *mut c_void) -> i32;
    }

    const SWP_NOSIZE: u32 = 0x0001;
    const SWP_NOZORDER: u32 = 0x0004;
    const SWP_NOACTIVATE: u32 = 0x0010;

    /// 拖动起点：窗口句柄（isize）与外层矩形的左上角（物理像素）。
    pub fn drag_anchor() -> Option<(isize, i32, i32)> {
        unsafe {
            let h = GetActiveWindow();
            if h.is_null() {
                return None;
            }
            let mut r = Rect {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            };
            if GetWindowRect(h, &mut r) == 0 {
                return None;
            }
            Some((h as isize, r.left, r.top))
        }
    }

    pub fn is_maximized() -> bool {
        unsafe {
            let h = GetActiveWindow();
            !h.is_null() && IsZoomed(h) != 0
        }
    }

    /// 屏幕坐标系下的鼠标位置（物理像素）。
    pub fn cursor_pos() -> Option<(i32, i32)> {
        unsafe {
            let mut p = Point { x: 0, y: 0 };
            if GetCursorPos(&mut p) == 0 {
                return None;
            }
            Some((p.x, p.y))
        }
    }

    /// 直接移动窗口外层位置（不改尺寸、不改 Z 序、不激活）。
    /// 不用 `Tx::set_window_frame`：Rune 会把位置夹在显示器可用工作区内，
    /// 导致窗口碰到屏幕边缘就停住、无法像原生窗口那样拖出屏幕或跨显示器。
    pub fn move_outer(hwnd: isize, x: i32, y: i32) {
        unsafe {
            let _ = SetWindowPos(
                hwnd as *mut c_void,
                std::ptr::null_mut(),
                x,
                y,
                0,
                0,
                SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
    }
}

#[cfg(not(windows))]
mod win_pos {
    pub fn drag_anchor() -> Option<(isize, i32, i32)> {
        None
    }
    pub fn is_maximized() -> bool {
        false
    }
    pub fn cursor_pos() -> Option<(i32, i32)> {
        None
    }
    pub fn move_outer(_hwnd: isize, _x: i32, _y: i32) {}
}

const PERF_SAMPLE_SECS: f64 = 0.25;
const PERF_KEEP: usize = 24;
const PERF_SMOOTH: usize = 4;

/// 帧率与资源读数的运行状态，全部在 UI 线程读写，不需要锁。
#[derive(Default)]
struct PerfView {
    /// 上一个结算窗口里最后一帧的时间，用来和本窗口第一帧连成间隔
    last_frame: Option<Instant>,
    window_start: Option<Instant>,
    last_poll: Option<Instant>,
    samples: Vec<f64>,
    headline: f64,
    min_fps: Option<f64>,
    cpu_pct: Option<f64>,
    mem_mb: Option<f64>,
    gpu_pct: Option<f64>,
    gpu: Option<win_perf::GpuQuery>,
    prev: Option<win_perf::Counters>,
}

// ---------------------------------------------------------------------------
// 数据
// ---------------------------------------------------------------------------

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct ModEntry {
    title: String,
    custom_title: Option<String>,
    cn_title: Option<String>,
    workshop_title: Option<String>,
    workshop_id: Option<String>,
    author: Option<String>,
    is_workshop: bool,
    size_bytes: u64,
    content_tags: Vec<String>,
    tags: Vec<String>,
    description: Option<String>,
    workshop_description: Option<String>,
    has_image: bool,
    enabled: bool,
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct CacheRecord {
    cover_name: Option<String>,
    entry: ModEntry,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct ScanCache {
    entries: HashMap<String, CacheRecord>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct StateFile {
    enabled: HashMap<String, bool>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct OrderFile {
    order: Vec<String>,
}

struct ModItem {
    key: String,
    title: String,
    author: String,
    size: u64,
    enabled: bool,
    workshop_id: String,
    is_workshop: bool,
    content_tags: Vec<String>,
    tags: Vec<String>,
    desc: String,
    cover: Option<PathBuf>,
}

impl ModItem {
    fn matches(&self, q: &str) -> bool {
        self.title.to_lowercase().contains(q)
            || self.author.to_lowercase().contains(q)
            || self.workshop_id.contains(q)
            || self.key.to_lowercase().contains(q)
            || self.content_tags.iter().any(|t| t.to_lowercase().contains(q))
            || self.tags.iter().any(|t| t.to_lowercase().contains(q))
    }
}

fn read_json<T: serde::de::DeserializeOwned + Default>(path: PathBuf) -> T {
    std::fs::read_to_string(&path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn non_empty(s: Option<&str>) -> Option<&str> {
    s.map(str::trim).filter(|s| !s.is_empty())
}

/// 去掉精细标签的类别前缀（`武器 · 手枪` → `手枪`），与前端 `labeledTags` 一致。
fn bare_subject(label: &str) -> String {
    let Some((prefix, rest)) = label.split_once(" · ") else {
        return label.to_owned();
    };
    if matches!(prefix.trim(), "武器" | "人物" | "特感" | "物品") {
        rest.to_owned()
    } else {
        label.to_owned()
    }
}

fn load_data() -> (Vec<ModItem>, HashSet<String>) {
    let dir = Path::new(DATA_DIR);
    let mut cache: ScanCache = read_json(dir.join("scan-cache.json"));
    let state: StateFile = read_json(dir.join("state.json"));
    let order: OrderFile = read_json(dir.join("order.json"));

    let mut keys: Vec<String> = Vec::with_capacity(cache.entries.len());
    let mut seen: HashSet<String> = HashSet::with_capacity(cache.entries.len());
    for k in order.order {
        if cache.entries.contains_key(&k) && seen.insert(k.clone()) {
            keys.push(k);
        }
    }
    let mut rest: Vec<String> = cache
        .entries
        .keys()
        .filter(|k| !seen.contains(*k))
        .cloned()
        .collect();
    rest.sort();
    keys.extend(rest);

    let mut mods = Vec::with_capacity(keys.len());
    let mut enabled: HashSet<String> = HashSet::new();
    for key in keys {
        let Some(rec) = cache.entries.remove(&key) else {
            continue;
        };
        let e = rec.entry;
        let wid = e.workshop_id.clone().unwrap_or_default();
        let title = non_empty(e.custom_title.as_deref())
            .or_else(|| non_empty(e.cn_title.as_deref()))
            .or_else(|| non_empty(e.workshop_title.as_deref()))
            .or_else(|| non_empty(Some(e.title.as_str())))
            .unwrap_or(&key)
            .to_owned();
        let cover = if e.has_image && !wid.is_empty() {
            let file = non_empty(rec.cover_name.as_deref())
                .map(str::to_owned)
                .unwrap_or_else(|| format!("{wid}.jpg"));
            let p = Path::new(MOD_ROOT).join(&wid).join(file);
            p.exists().then_some(p)
        } else {
            None
        };
        let mut content_tags: Vec<String> = Vec::new();
        for t in &e.content_tags {
            let b = bare_subject(t);
            if !b.is_empty() && !content_tags.contains(&b) {
                content_tags.push(b);
            }
        }
        let desc = non_empty(e.description.as_deref())
            .or_else(|| non_empty(e.workshop_description.as_deref()))
            .unwrap_or("")
            .to_owned();
        let is_enabled = state.enabled.get(&key).copied().unwrap_or(false) || e.enabled;
        if is_enabled {
            enabled.insert(key.clone());
        }
        mods.push(ModItem {
            key,
            title,
            author: non_empty(e.author.as_deref()).unwrap_or("").to_owned(),
            size: e.size_bytes,
            enabled: is_enabled,
            workshop_id: wid,
            is_workshop: e.is_workshop,
            content_tags,
            tags: e.tags,
            desc,
            cover,
        });
    }
    (mods, enabled)
}

// ---------------------------------------------------------------------------
// 封面缓存
// ---------------------------------------------------------------------------

struct Store {
    cache: Option<Arc<ImageCache>>,
    thumbs: HashMap<String, Option<Image>>,
}

impl Store {
    fn thumb(&mut self, key: &str, cover: Option<&Path>, size_pt: f32) -> Option<Image> {
        let cache_key = format!("{key}@{}", size_pt as u32);
        if let Some(hit) = self.thumbs.get(&cache_key) {
            return hit.clone();
        }
        let img = match (self.cache.as_ref(), cover) {
            (Some(cache), Some(path)) => std::fs::read(path)
                .ok()
                .map(|bytes| cache.load_scaled(bytes, size_pt, 2.0)),
            _ => None,
        };
        self.thumbs.insert(cache_key, img.clone());
        img
    }
}

// ---------------------------------------------------------------------------
// 主题（留白皮肤）
// ---------------------------------------------------------------------------

fn build_kit() -> Kit {
    let mut k = Kit::from_palette(PaletteSeed {
        bg: hex("#f7f8fa").unwrap(),
        fg: hex("#16191f").unwrap(),
        accent: hex("#c62f24").unwrap(),
    });
    let c = &mut k.c;
    c.page = hex("#f7f8fa").unwrap();
    c.bg_base = hex("#f7f8fa").unwrap();
    c.bg_deep = hex("#f7f8fa").unwrap();
    c.layer_01 = hex("#ffffff").unwrap();
    c.layer_02 = hex("#f2f4f7").unwrap();
    c.layer_03 = hex("#ebedf2").unwrap();
    c.layer_04 = hex("#e2e5eb").unwrap();
    c.surface_base = hex("#ffffff").unwrap();
    c.surface_weak = hex("#f7f8fa").unwrap();
    c.surface_raised = hex("#ffffff").unwrap();
    c.surface_raised_base = hex("#ffffff").unwrap();
    c.surface_raised_hover = hex("#f2f4f7").unwrap();
    c.bg_button_neutral = hex("#ffffff").unwrap();
    c.text_base = hex("#16191f").unwrap();
    c.text_strong = hex("#16191f").unwrap();
    c.text_muted = hex("#4f5765").unwrap();
    c.text_weak = hex("#4f5765").unwrap();
    c.text_faint = hex("#6d7583").unwrap();
    c.border_base = hex("#e2e5eb").unwrap();
    c.border_weak = hex("#e8eaef").unwrap();
    c.border_strong = hex("#ccd2dc").unwrap();
    c.border_focus = hex("#c62f24").unwrap();
    c.hover = hex("#16191f").unwrap().alpha(0.05);
    c.pressed = hex("#16191f").unwrap().alpha(0.08);
    c.bg_accent = hex("#c62f24").unwrap();
    c.text_accent = hex("#c62f24").unwrap();
    c.icon_accent = hex("#c62f24").unwrap();
    k.radius = Radius {
        xs: 4.0,
        sm: 6.0,
        md: 8.0,
        lg: 12.0,
        xl: 16.0,
    };
    k
}

// ---------------------------------------------------------------------------
// 状态
// ---------------------------------------------------------------------------

struct App {
    kit: Kit,
    mods: Vec<ModItem>,
    enabled: HashSet<String>,
    shown: Vec<usize>,
    counts: [usize; 4],
    filter_labels: Vec<String>,
    query: TextEdit,
    filter: usize,
    sort: usize,
    view: usize,
    selected: Option<usize>,
    store: Arc<Mutex<Store>>,
    /// 标题栏当前选中的导航页（0 首页 1 MOD 库 2 工坊 3 下载 4 工具箱 5 设置）
    nav: usize,
    perf: PerfView,
    /// 鼠标是否停在性能读数条 / 详情卡片上
    perf_hover: bool,
    /// 离开读数条后延迟收起的截止时间（留出移到卡片上的过桥时间）
    perf_hide_at: Option<Instant>,
    /// 自绘标题栏拖动开始时的窗口句柄、外层左上角（物理像素）与鼠标屏幕位置
    drag_origin: Option<(isize, i32, i32, (i32, i32))>,
}

impl App {
    fn recompute(&mut self) {
        let q = self.query.text.trim().to_lowercase();
        let mut base: Vec<usize> = Vec::with_capacity(self.mods.len());
        for (i, m) in self.mods.iter().enumerate() {
            if !q.is_empty() && !m.matches(&q) {
                continue;
            }
            base.push(i);
        }
        let total = base.len();
        let on = base.iter().filter(|&&i| self.mods[i].enabled).count();
        let shop = base.iter().filter(|&&i| self.mods[i].is_workshop).count();
        self.counts = [total, on, total - on, shop];
        self.filter_labels = vec![
            format!("全部 {}", self.counts[0]),
            format!("已启用 {}", self.counts[1]),
            format!("未启用 {}", self.counts[2]),
            format!("工坊 {}", self.counts[3]),
        ];
        let filter = self.filter;
        let mut shown: Vec<usize> = base
            .into_iter()
            .filter(|&i| {
                let m = &self.mods[i];
                match filter {
                    0 => true,
                    1 => m.enabled,
                    2 => !m.enabled,
                    _ => m.is_workshop,
                }
            })
            .collect();
        match self.sort {
            1 => shown.sort_by(|&a, &b| {
                self.mods[a]
                    .title
                    .to_lowercase()
                    .cmp(&self.mods[b].title.to_lowercase())
            }),
            2 => shown.sort_by(|&a, &b| self.mods[b].size.cmp(&self.mods[a].size)),
            3 => shown.sort_by(|&a, &b| self.mods[b].enabled.cmp(&self.mods[a].enabled)),
            _ => {}
        }
        self.shown = shown;
    }

    fn toggle(&mut self, idx: usize) {
        if let Some(m) = self.mods.get_mut(idx) {
            m.enabled = !m.enabled;
            let key = m.key.clone();
            if m.enabled {
                self.enabled.insert(key);
            } else {
                self.enabled.remove(&key);
            }
        }
        self.recompute();
    }
}

fn init() -> App {
    let (mods, enabled) = load_data();
    let mut app = App {
        kit: build_kit(),
        mods,
        enabled,
        shown: Vec::new(),
        counts: [0; 4],
        filter_labels: Vec::new(),
        query: TextEdit::new(""),
        filter: 0,
        sort: 0,
        view: 0,
        selected: None,
        store: Arc::new(Mutex::new(Store {
            cache: None,
            thumbs: HashMap::new(),
        })),
        nav: 1,
        perf: PerfView::default(),
        perf_hover: false,
        perf_hide_at: None,
        drag_origin: None,
    };
    app.recompute();
    app
}

fn setup(s: &mut App, waker: Waker) {
    let cache = Arc::new(ImageCache::new(waker));
    if let Ok(mut st) = s.store.lock() {
        st.cache = Some(cache);
    }
    s.perf.gpu = win_perf::GpuQuery::open();
}

/// 每帧开头调用：每 250ms 结算一次帧率窗口并采样 CPU / 内存 / GPU。
/// 通过 `tx.wake_after(Duration::ZERO)` 让窗口按显示器刷新节奏持续出帧（对应原版 rAF 计数），
/// 但只有读数真正更新时才返回 `true`，避免每帧重建整棵视图树造成掉帧。
fn poll(s: &mut App, _t: f64, tx: &mut Tx) -> bool {
    tx.wake_after(Duration::ZERO);

    let now = Instant::now();
    let mut dirty = false;

    // 悬停详情卡片的延迟收起
    if let Some(at) = s.perf_hide_at {
        if now >= at {
            s.perf_hide_at = None;
            if s.perf_hover {
                s.perf_hover = false;
                dirty = true;
            }
        }
    }

    if let Some(last) = s.perf.last_poll {
        // 最小化 / 被遮挡后回来的第一帧间隔很长：丢掉这个窗口，避免出现假的「掉帧」
        if now.duration_since(last).as_millis() > 400 {
            if let Ok(mut v) = frame_times().lock() {
                v.clear();
            }
            s.perf.last_frame = None;
            s.perf.window_start = Some(now);
            s.perf.last_poll = Some(now);
            return dirty;
        }
    }

    let times: Vec<Instant> = match frame_times().lock() {
        Ok(mut v) => std::mem::take(&mut *v),
        Err(_) => Vec::new(),
    };
    let p = &mut s.perf;
    p.last_poll = Some(now);
    if p.window_start.is_none() {
        p.window_start = Some(now);
        p.last_frame = times.last().copied();
        return dirty;
    }

    let span = now.duration_since(p.window_start.unwrap()).as_secs_f64();
    if span < PERF_SAMPLE_SECS {
        // 未到结算点：先把时间戳攒回缓冲，下一轮一起算（避免丢帧/重复）
        if !times.is_empty() {
            if let Ok(mut v) = frame_times().lock() {
                let mut merged = times;
                merged.append(&mut v);
                *v = merged;
            }
        }
        return dirty;
    }

    // 用帧间隔算速率：prev 是上一窗口最后一帧，times 是本窗口所有帧。
    // 满帧恒定间隔时 rate = n / (t_n - prev) 精确等于刷新率，与窗口边界无关。
    let sample = match (p.last_frame, times.last().copied()) {
        (Some(prev), Some(last)) if times.len() >= 1 => {
            let dt = last.duration_since(prev).as_secs_f64();
            (dt > 0.0).then(|| times.len() as f64 / dt)
        }
        (None, Some(last)) if times.len() >= 2 => {
            let first = times[0];
            let dt = last.duration_since(first).as_secs_f64();
            (dt > 0.0).then(|| (times.len() - 1) as f64 / dt)
        }
        _ => None,
    };
    if let Some(last) = times.last().copied() {
        p.last_frame = Some(last);
    }
    p.window_start = Some(now);
    let Some(fps) = sample else {
        if times.is_empty() {
            p.last_frame = None;
        }
        return dirty;
    };
    let hz = REFRESH_CENTIHZ.load(Ordering::Relaxed);
    let fps = if hz > 0 {
        fps.min(hz as f64 / 100.0)
    } else {
        fps
    };
    p.samples.push(fps);
    if p.samples.len() > PERF_KEEP {
        p.samples.remove(0);
    }
    let tail = &p.samples[p.samples.len().saturating_sub(PERF_SMOOTH)..];
    p.headline = (tail.iter().sum::<f64>() / tail.len() as f64).round();
    p.min_fps = Some(p.samples.iter().cloned().fold(f64::INFINITY, f64::min).round());

    if let Some(cur) = win_perf::sample() {
        p.mem_mb = Some(cur.mem_bytes as f64 / 1_048_576.0);
        if let Some(prev) = &p.prev {
            let ds = cur.sys_total.saturating_sub(prev.sys_total) as f64;
            let dp = cur.proc_time.saturating_sub(prev.proc_time) as f64;
            if ds > 0.0 {
                p.cpu_pct = Some(((dp / ds) * 100.0).clamp(0.0, 100.0));
            }
        }
        p.prev = Some(cur);
    }
    if let Some(g) = &p.gpu {
        if let Some(v) = g.sample(std::process::id()) {
            p.gpu_pct = Some(v);
        }
    }
    true
}

// ---------------------------------------------------------------------------
// 视图
// ---------------------------------------------------------------------------

fn fmt_size(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    let b = bytes as f64;
    if b < KB {
        format!("{bytes} B")
    } else if b < KB * KB {
        format!("{:.1} KB", b / KB)
    } else if b < KB * KB * KB {
        format!("{:.1} MB", b / KB / KB)
    } else {
        format!("{:.2} GB", b / KB / KB / KB)
    }
}

fn initial_of(title: &str) -> String {
    title
        .chars()
        .find(|c| !c.is_whitespace())
        .map(|c| c.to_uppercase().collect::<String>())
        .unwrap_or_else(|| "?".to_owned())
}

fn chip(label: &str, k: &Kit) -> El {
    row()
        .px(7.0)
        .py(2.0)
        .radius(5.0)
        .fill(hex("#c62f24").unwrap().alpha(0.09))
        .child(
            text(label.to_owned())
                .font(k.ty.caption())
                .color(k.c.text_accent)
                .truncate(),
        )
}

fn neutral_chip(label: &str, k: &Kit) -> El {
    row()
        .px(7.0)
        .py(2.0)
        .radius(5.0)
        .fill(k.c.layer_03)
        .child(
            text(label.to_owned())
                .font(k.ty.caption())
                .color(k.c.text_muted)
                .truncate(),
        )
}

// ---------------------------------------------------------------------------
// 标题栏（对应原版 TitleBar.vue + FpsMeter.vue）
// ---------------------------------------------------------------------------

fn version_tag(k: &Kit) -> El {
    let c = &k.c;
    row()
        .h(16.0)
        .px(4.0)
        .radius(4.0)
        .border(1.0, c.border_base)
        .fill(hex("#16191f").unwrap().alpha(0.028))
        .center()
        .child(
            text("v0.0.1")
                .font(TextStyle::new(9.5, 500.0))
                .color(c.text_faint),
        )
}

fn metric(label: &str, value: String, k: &Kit) -> El {
    let c = &k.c;
    row()
        .center_y()
        .gap(2.0)
        .child(
            text(label.to_owned())
                .font(TextStyle::new(10.5, 400.0))
                .color(c.text_faint)
                .opacity(0.85),
        )
        .child(
            text(value)
                .font(TextStyle::new(10.5, 600.0))
                .color(c.text_muted),
        )
}

/// 帧率读数条：迷你柱状折线 + 粗体 fps 数字 + CPU / MEM / GPU。
fn perf_readout(s: &App, k: &Kit) -> El {
    let c = &k.c;
    let p = &s.perf;
    let (num_color, spark_color) = if p.samples.is_empty() || p.headline >= 50.0 {
        (c.text_muted, c.text_muted)
    } else if p.headline >= 30.0 {
        (hex("#96631a").unwrap(), hex("#c08a24").unwrap())
    } else {
        (hex("#ac261c").unwrap(), hex("#c4392c").unwrap())
    };

    let spark = if p.samples.len() < 2 {
        el().w(22.0).h(12.0)
    } else {
        // 折线：满帧贴顶，下限按 60 算；峰值留 5% 余量、上下各留 1.5px（与原版 FpsMeter 一致）
        let list = &p.samples;
        let scale = list.iter().cloned().fold(60.0_f64, f64::max) * 1.05;
        let pad = 1.5_f64;
        let usable = 12.0 - pad * 2.0;
        let step = 22.0 / (list.len() - 1) as f64;
        let pts: Vec<[f32; 2]> = list
            .iter()
            .enumerate()
            .map(|(i, v)| {
                let x = i as f64 * step;
                let y = 12.0 - pad - (v.min(scale) / scale) * usable;
                [x as f32, y as f32]
            })
            .collect();
        let shape = Shape::new()
            .stroke(pts, 1.2, spark_color.alpha(0.7))
            .view_box(22.0, 12.0);
        canvas(shape).w(22.0).h(12.0)
    };

    let fps_label = if p.headline > 0.0 {
        format!("{:.0}", p.headline)
    } else {
        "—".to_owned()
    };
    let cpu_text = p
        .cpu_pct
        .map(|v| format!("{:.0}%", v))
        .unwrap_or_else(|| "—".to_owned());
    let mem_text = match p.mem_mb {
        Some(v) if v >= 1024.0 => format!("{:.1}G", v / 1024.0),
        Some(v) => format!("{:.0}M", v),
        None => "—".to_owned(),
    };
    let gpu_text = match p.gpu_pct {
        // GPU 空闲时往往不到 1%，保留一位小数才能看出读数在动
        Some(v) if v < 10.0 => format!("{:.1}%", v),
        Some(v) => format!("{:.0}%", v),
        None => "—".to_owned(),
    };

    row()
        .key("perf")
        .center_y()
        .gap(5.0)
        .px(5.0)
        .py(2.0)
        .radius(8.0)
        .on_hover_change(|s: &mut App, inside: bool, _tx: &mut Tx| {
            if inside {
                s.perf_hover = true;
                s.perf_hide_at = None;
            } else if s.perf_hover {
                s.perf_hide_at = Some(Instant::now() + Duration::from_millis(140));
            }
        })
        .child(
            row()
                .center_y()
                .gap(4.0)
                .child(spark)
                .child(
                    text(fps_label)
                        .font(TextStyle::new(12.0, 650.0))
                        .color(num_color),
                )
                .child(
                    text("fps")
                        .font(TextStyle::new(10.5, 400.0).tracking(0.3))
                        .color(c.text_faint),
                ),
        )
        .child(metric("CPU", cpu_text, k))
        .child(metric("MEM", mem_text, k))
        .child(metric("GPU", gpu_text, k))
}

fn fmt_pct(v: Option<f64>) -> String {
    match v {
        Some(v) => format!("{:.0}%", v),
        None => "—".to_owned(),
    }
}

fn fmt_mem(mb: Option<f64>) -> String {
    match mb {
        Some(v) if v >= 1024.0 => format!("{:.2} GB", v / 1024.0),
        Some(v) => format!("{:.0} MB", v),
        None => "—".to_owned(),
    }
}

fn card_row(label: &str, value: String, sub: Option<String>, k: &Kit) -> El {
    let c = &k.c;
    let mut val = col()
        .items_end()
        .gap(1.0)
        .min_w(0.0)
        .child(
            text(value)
                .font(TextStyle::new(12.0, 650.0))
                .color(c.text_base),
        );
    if let Some(sub) = sub {
        val = val.child(
            text(sub)
                .font(TextStyle::new(10.0, 400.0))
                .color(c.text_faint)
                .single_line(),
        );
    }
    row()
        .w_full()
        .items_start()
        .justify_between()
        .gap(10.0)
        .py(3.5)
        .child(
            text(label.to_owned())
                .font(TextStyle::new(11.5, 400.0))
                .color(c.text_faint),
        )
        .child(val)
}

/// 悬停读数条时弹出的性能详情卡片（对应原版 FpsMeter.vue 的 `.perf-card`）。
fn perf_card(s: &App, k: &Kit) -> El {
    let c = &k.c;
    let p = &s.perf;
    let fps_val = if p.headline > 0.0 {
        format!("{:.0} fps", p.headline)
    } else {
        "—".to_owned()
    };
    let low = p
        .min_fps
        .map(|v| format!("6 秒内最低 {:.0} fps", v));
    let cpu_val = fmt_pct(p.cpu_pct);
    let mem_val = fmt_mem(p.mem_mb);
    let gpu_val = match p.gpu_pct {
        Some(v) if v < 10.0 => format!("{:.1}%", v),
        Some(v) => format!("{:.0}%", v),
        None => "—".to_owned(),
    };
    let gpu_sub = if p.gpu_pct.is_some() {
        "本进程 GPU 引擎".to_owned()
    } else {
        "未取到 GPU 计数器".to_owned()
    };

    col()
        .key("perf-card")
        .anchored("perf", Side::Bottom, Align::Start, 6.0)
        .w(236.0)
        .px(11.0)
        .pt(9.0)
        .pb(10.0)
        .radius(11.0)
        .fill(Color::WHITE)
        .border(1.0, c.border_strong)
        .box_shadow(Shadow {
            x: 0.0,
            y: 24.0,
            blur: 60.0,
            spread: 0.0,
            color: hex("#161d2b").unwrap().alpha(0.16),
            inset: false,
        })
        .on_hover_change(|s: &mut App, inside: bool, _tx: &mut Tx| {
            if inside {
                s.perf_hover = true;
                s.perf_hide_at = None;
            } else {
                s.perf_hide_at = Some(Instant::now() + Duration::from_millis(140));
            }
        })
        .child(
            row()
                .w_full()
                .center_y()
                .justify_between()
                .pb(6.0)
                .border_sides([0.0, 0.0, 1.0, 0.0], c.border_base)
                .child(
                    text("性能统计")
                        .font(TextStyle::new(10.5, 400.0).tracking(0.4))
                        .color(c.text_faint),
                )
                .child(el().size(6.0, 6.0).radius(3.0).fill(hex("#3ba55d").unwrap())),
        )
        .child(card_row("帧率", fps_val, low, k))
        .child(card_row(
            "进程",
            "共 1 个".to_owned(),
            Some("主进程 1 · 子进程 0".to_owned()),
            k,
        ))
        .child(card_row(
            "CPU",
            cpu_val.clone(),
            Some(format!("主进程 {}", cpu_val)),
            k,
        ))
        .child(card_row(
            "内存",
            mem_val.clone(),
            Some(format!("主进程 {}", mem_val)),
            k,
        ))
        .child(card_row("GPU", gpu_val, Some(gpu_sub), k))
}

fn nav_item(label: &'static str, ic: &'static Icon, idx: usize, s: &App, k: &Kit) -> El {
    let c = &k.c;
    let active = s.nav == idx;
    let fg = if active { c.text_accent } else { c.text_muted };
    row()
        .h(30.0)
        .px(10.0)
        .gap(5.0)
        .center_y()
        .radius(9.0)
        .border(
            1.0,
            if active {
                hex("#c62f24").unwrap().alpha(0.3)
            } else {
                Color::TRANSPARENT
            },
        )
        .fill(if active { Color::WHITE } else { Color::TRANSPARENT })
        .cursor(rune::Cursor::Pointer)
        .label(label)
        .on_press(move |s: &mut App| s.nav = idx)
        .child(icon(ic, 15.0).color(fg))
        .child(
            text(label)
                .font(TextStyle::new(12.5, 500.0))
                .color(fg),
        )
}

fn tb_icon_btn(
    ic: &'static Icon,
    active: bool,
    label: &'static str,
    k: &Kit,
    press: impl Fn(&mut App) + 'static,
) -> El {
    let c = &k.c;
    row()
        .size(30.0, 30.0)
        .radius(8.0)
        .center()
        .border(
            1.0,
            if active {
                hex("#c62f24").unwrap().alpha(0.3)
            } else {
                Color::TRANSPARENT
            },
        )
        .fill(if active {
            hex("#c62f24").unwrap().alpha(0.08)
        } else {
            Color::TRANSPARENT
        })
        .hover_fill(hex("#16191f").unwrap().alpha(0.08))
        .cursor(rune::Cursor::Pointer)
        .label(label)
        .on_press(press)
        .child(icon(ic, 16.0).color(if active { c.text_accent } else { c.text_muted }))
}

fn tb_win_btn(
    ic: &'static Icon,
    label: &'static str,
    k: &Kit,
    press: impl Fn(&mut App, &mut Tx) + 'static,
) -> El {
    let c = &k.c;
    row()
        .size(30.0, 30.0)
        .radius(8.0)
        .center()
        .hover_fill(hex("#16191f").unwrap().alpha(0.08))
        .cursor(rune::Cursor::Pointer)
        .label(label)
        .on_press(press)
        .child(icon(ic, 10.0).color(c.text_muted))
}

fn tb_close_btn(k: &Kit) -> El {
    let c = &k.c;
    row()
        .size(30.0, 30.0)
        .radius(8.0)
        .center()
        .hover_group()
        .hover_fill(hex("#c4392c").unwrap())
        .cursor(rune::Cursor::Pointer)
        .label("关闭")
        .on_press(|_s: &mut App, tx: &mut Tx| tx.close_window())
        .child(
            icon(&WIN_CLOSE, 10.0)
                .color(c.text_muted)
                .group_color(Color::WHITE),
        )
}

/// 自绘标题栏拖动：不走系统模态移动循环（那会阻塞 Rune 帧循环导致掉帧），
/// 而是按指针位移逐帧 `set_window_frame`；双击切换最大化。
fn titlebar_drag(s: &mut App, d: &mut Drag, tx: &mut Tx) {
    match d.phase {
        Phase::Down => {
            if d.clicks >= 2 {
                s.drag_origin = None;
                tx.toggle_maximized();
            } else if win_pos::is_maximized() {
                s.drag_origin = None;
            } else {
                s.drag_origin = match (win_pos::drag_anchor(), win_pos::cursor_pos()) {
                    (Some((h, x, y)), Some(c)) => Some((h, x, y, c)),
                    _ => None,
                };
            }
        }
        Phase::Move => {
            if let Some((h, x, y, c0)) = s.drag_origin {
                if let Some(c) = win_pos::cursor_pos() {
                    win_pos::move_outer(h, x + (c.0 - c0.0), y + (c.1 - c0.1));
                }
            }
        }
        Phase::Up => {
            s.drag_origin = None;
        }
    }
}

fn titlebar(s: &App, cx: &mut Cx<App>) -> El {
    let k = &s.kit;
    let c = &k.c;
    let maximized = cx.is_maximized();

    let left = row()
        .w(380.0)
        .min_w(0.0)
        .center_y()
        .gap(10.0)
        .child(
            row()
                .center_y()
                .gap(8.0)
                .child(icon(&BRAND, 22.0))
                .child(
                    row()
                        .center_y()
                        .gap(7.0)
                        .child(
                            text("安全屋Rune")
                                .font(TextStyle::new(13.5, 600.0).tracking(1.2))
                                .color(c.text_base),
                        )
                        .child(version_tag(k)),
                ),
        )
        .child(perf_readout(s, k));

    let center = row()
        .key("tb-nav")
        .h(36.0)
        .px(3.0)
        .gap(2.0)
        .center_y()
        .radius(13.0)
        .fill(hex("#16191f").unwrap().alpha(0.045))
        .border(1.0, c.border_base)
        .children(
            NAV_ITEMS
                .iter()
                .enumerate()
                .map(|(i, (label, ic))| nav_item(label, ic, i, s, k)),
        );

    let right = row()
        .w(380.0)
        .min_w(0.0)
        .center_y()
        .justify_end()
        .gap(2.0)
        .child(tb_icon_btn(&SLIDERS, s.nav == 5, "设置", k, |s| s.nav = 5))
        .child(tb_icon_btn(&LAYERS, false, "MOD 库", k, |s| s.nav = 1))
        .child(tb_icon_btn(&SUN, false, "切换到深色", k, |_s| {}))
        .child(el().w(2.0).h(1.0))
        .child(tb_win_btn(&WIN_MIN, "最小化", k, |_s, tx| tx.minimize()))
        .child(tb_win_btn(
            if maximized { &WIN_RESTORE } else { &WIN_MAX },
            if maximized { "向下还原" } else { "最大化" },
            k,
            |_s, tx| tx.toggle_maximized(),
        ))
        .child(tb_close_btn(k));

    row()
        .key("titlebar")
        .w_full()
        .h(TITLEBAR_H)
        .px(12.0)
        .fill(hex("#fcfcfd").unwrap())
        .border_sides([0.0, 0.0, 1.0, 0.0], c.border_base)
        .center_y()
        .gap(10.0)
        .on_drag(titlebar_drag)
        .child(left)
        .child(row().w(0.0).grow(1.0).min_w(0.0).justify_center().child(center))
        .child(right)
}

fn header(s: &App, k: &Kit) -> El {
    let c = &k.c;
    col()
        .key("header")
        .w_full()
        .fill(c.layer_01)
        .px(20.0)
        .pt(14.0)
        .pb(12.0)
        .gap(12.0)
        .border_sides([0.0, 0.0, 1.0, 0.0], c.border_base)
        .child(
            row()
                .w_full()
                .center_y()
                .justify_between()
                .gap(16.0)
                .child(
                    row()
                        .center_y()
                        .gap(10.0)
                        .child(
                            row()
                                .size(28.0, 28.0)
                                .radius(8.0)
                                .fill(c.bg_accent)
                                .center()
                                .child(
                                    text("S")
                                        .font(TextStyle::new(15.0, 700.0))
                                        .color(Color::WHITE),
                                ),
                        )
                        .child(
                            text("SafeRoom")
                                .font(TextStyle::new(19.0, 650.0))
                                .color(c.text_base),
                        )
                        .child(
                            text(format!("{} 个 MOD", s.mods.len()))
                                .font(k.ty.caption())
                                .color(c.text_faint),
                        ),
                )
                .child(
                    row()
                        .center_y()
                        .gap(10.0)
                        .child(
                            TextInput::new(&s.query)
                                .placeholder("搜索标题、作者、标签…")
                                .leading_icon(&SEARCH)
                                .width(Some(360.0))
                                .large()
                                .clear_button()
                                .on_edit(|s: &mut App| &mut s.query)
                                .on_change(|s: &mut App, _| s.recompute())
                                .on_action(|s: &mut App, _| {
                                    s.query = TextEdit::new("");
                                    s.recompute();
                                })
                                .build(k)
                                .key("search"),
                        )
                        .child(
                            SegmentedControl::new(&["网格", "列表"], Some(s.view))
                                .on_pick(|s: &mut App, i, _| s.view = i)
                                .width(Some(140.0))
                                .build(k)
                                .key("view-mode"),
                        ),
                ),
        )
        .child(
            row()
                .w_full()
                .center_y()
                .justify_between()
                .gap(12.0)
                .child(
                    row()
                        .center_y()
                        .gap(10.0)
                        .child(
                            SegmentedControl::new(&s.filter_labels, Some(s.filter))
                                .on_pick(|s: &mut App, i, _| {
                                    s.filter = i;
                                    s.recompute();
                                })
                                .fit()
                                .build(k)
                                .key("filter"),
                        )
                        .child(
                            SegmentedControl::new(&["默认", "名称", "体积", "启用优先"], Some(s.sort))
                                .on_pick(|s: &mut App, i, _| {
                                    s.sort = i;
                                    s.recompute();
                                })
                                .fit()
                                .build(k)
                                .key("sort"),
                        ),
                )
                .child(
                    text(format!("显示 {} / {}", s.shown.len(), s.mods.len()))
                        .font(k.ty.caption())
                        .color(c.text_faint),
                ),
        )
}

fn card(s: &App, idx: usize) -> El {
    let k = &s.kit;
    let c = &k.c;
    let m = &s.mods[idx];
    let selected = s.selected == Some(idx);
    let img = s
        .store
        .lock()
        .ok()
        .and_then(|mut st| st.thumb(&m.key, m.cover.as_deref(), 300.0));
    let mut cover = el().w_full().h(COVER_H).fill(c.layer_02);
    if let Some(im) = img {
        cover = cover.pixels_fit(im.pixels(), SurfaceFit::Fill);
    } else {
        cover = cover.center().child(
            text(initial_of(&m.title))
                .font(TextStyle::new(30.0, 650.0))
                .color(c.text_faint),
        );
    }
    let author = if m.author.is_empty() {
        format!("工坊 #{}", m.workshop_id)
    } else {
        m.author.clone()
    };
    let body = col()
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .px(12.0)
        .pt(10.0)
        .pb(10.0)
        .gap(4.0)
        .child(
            text(m.title.clone())
                .font(k.ty.ui_medium)
                .color(c.text_base)
                .truncate(),
        )
        .child(text(author).font(k.ty.caption()).color(c.text_muted).truncate())
        .child(
            row()
                .h(20.0)
                .gap(5.0)
                .children(m.content_tags.iter().take(3).map(|t| chip(t, k))),
        )
        .child(
            row()
                .w_full()
                .center_y()
                .justify_between()
                .child(text(fmt_size(m.size)).font(k.ty.mono).color(c.text_faint))
                .child(
                    Switch::new(m.enabled)
                        .label(m.title.clone())
                        .hide_label()
                        .on_toggle(move |s: &mut App| s.toggle(idx))
                        .build(k),
                ),
        );
    col()
        .key(format!("card-{}", m.key))
        .w_full()
        .h_full()
        .fill(c.layer_01)
        .radius(12.0)
        .border(1.0, if selected { c.bg_accent } else { c.border_base })
        .clip_rounded(12.0)
        .hover_border(c.border_strong)
        .cursor(rune::Cursor::Pointer)
        .on_press(move |s: &mut App| s.selected = Some(idx))
        .child(cover)
        .child(body)
}

fn list_row(s: &App, idx: usize) -> El {
    let k = &s.kit;
    let c = &k.c;
    let m = &s.mods[idx];
    let selected = s.selected == Some(idx);
    let img = s
        .store
        .lock()
        .ok()
        .and_then(|mut st| st.thumb(&m.key, m.cover.as_deref(), 96.0));
    let mut thumb = el()
        .w(72.0)
        .h(40.0)
        .radius(6.0)
        .clip_rounded(6.0)
        .fill(c.layer_02);
    if let Some(im) = img {
        thumb = thumb.pixels_fit(im.pixels(), SurfaceFit::Fill);
    } else {
        thumb = thumb.center().child(
            text(initial_of(&m.title))
                .font(TextStyle::new(16.0, 650.0))
                .color(c.text_faint),
        );
    }
    let author = if m.author.is_empty() {
        format!("#{}", m.workshop_id)
    } else {
        m.author.clone()
    };
    row()
        .key(format!("row-{}", m.key))
        .w_full()
        .h(LIST_ROW_H)
        .fill(c.layer_01)
        .radius(10.0)
        .border(1.0, if selected { c.bg_accent } else { c.border_base })
        .hover_border(c.border_strong)
        .px(10.0)
        .gap(12.0)
        .center_y()
        .cursor(rune::Cursor::Pointer)
        .on_press(move |s: &mut App| s.selected = Some(idx))
        .child(thumb)
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .child(
                    text(m.title.clone())
                        .font(k.ty.ui_medium)
                        .color(c.text_base)
                        .truncate(),
                )
                .child(
                    row()
                        .gap(8.0)
                        .center_y()
                        .child(
                            text(author)
                                .font(k.ty.caption())
                                .color(c.text_muted)
                                .truncate(),
                        )
                        .children(m.content_tags.iter().take(3).map(|t| chip(t, k))),
                ),
        )
        .child(text(fmt_size(m.size)).font(k.ty.mono).color(c.text_faint))
        .child(
            Switch::new(m.enabled)
                .label(m.title.clone())
                .hide_label()
                .on_toggle(move |s: &mut App| s.toggle(idx))
                .build(k),
        )
}

fn content(s: &App, k: &Kit) -> El {
    let c = &k.c;
    let scroll = col()
        .key("scroll")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .px(20.0)
        .py(16.0);
    if s.shown.is_empty() {
        return scroll.child(
            col()
                .w_full()
                .h(320.0)
                .center()
                .gap(8.0)
                .child(
                    text("没有匹配的 MOD")
                        .font(k.ty.ui_medium)
                        .color(c.text_muted),
                )
                .child(
                    text("试试换个关键词或筛选条件")
                        .font(k.ty.caption())
                        .color(c.text_faint),
                ),
        );
    }
    if s.view == 0 {
        scroll.child(
            col()
                .key("grid")
                .w_full()
                .gap(14.0)
                .virtual_grid(
                    s.shown.len(),
                    (CELL_W, CELL_H),
                    |s: &App, i| Cow::Borrowed(s.mods[s.shown[i]].key.as_str()),
                    |s: &App, i| card(s, s.shown[i]),
                ),
        )
    } else {
        scroll.child(
            col()
                .key("rows")
                .w_full()
                .growth(GrowthSpec::default())
                .virtual_rows(
                    s.shown.len(),
                    LIST_PITCH,
                    |s: &App, i| Cow::Borrowed(s.mods[s.shown[i]].key.as_str()),
                    |s: &App, i| list_row(s, s.shown[i]),
                ),
        )
    }
}

fn detail(s: &App, idx: usize, k: &Kit) -> El {
    let c = &k.c;
    let m = &s.mods[idx];
    let img = s
        .store
        .lock()
        .ok()
        .and_then(|mut st| st.thumb(&m.key, m.cover.as_deref(), 700.0));
    let mut cover = el()
        .w_full()
        .h(196.0)
        .radius(10.0)
        .clip_rounded(10.0)
        .fill(c.layer_02);
    if let Some(im) = img {
        cover = cover.pixels_fit(im.pixels(), SurfaceFit::Fill);
    }
    let author = if m.author.is_empty() {
        "未知作者".to_owned()
    } else {
        m.author.clone()
    };
    let meta = format!("{} · {}", author, fmt_size(m.size));
    let wid = if m.workshop_id.is_empty() {
        String::new()
    } else {
        format!("工坊 #{}", m.workshop_id)
    };
    let content_tags: Vec<El> = m.content_tags.iter().map(|t| chip(t, k)).collect();
    let official: Vec<El> = m.tags.iter().take(10).map(|t| neutral_chip(t, k)).collect();
    let desc = if m.desc.trim().is_empty() {
        "暂无简介".to_owned()
    } else {
        m.desc.trim().to_owned()
    };
    col()
        .key("detail")
        .w(380.0)
        .h_full()
        .fill(c.layer_01)
        .border_sides([0.0, 0.0, 0.0, 1.0], c.border_base)
        .px(16.0)
        .py(14.0)
        .gap(12.0)
        .child(
            row()
                .w_full()
                .center_y()
                .justify_between()
                .child(
                    text("MOD 详情")
                        .font(k.ty.ui_medium)
                        .color(c.text_base),
                )
                .child(
                    Button::new("关闭")
                        .variant(ButtonVariant::Ghost)
                        .control_size(ControlSize::Small)
                        .on_press(|s: &mut App| s.selected = None)
                        .build(k)
                        .key("detail-close"),
                ),
        )
        .child(
            col()
                .key("detail-scroll")
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .scroll(ScrollSpec {
                    stick_bottom: false,
                })
                .gap(10.0)
                .pb(8.0)
                .child(cover)
                .child(
                    text(m.title.clone())
                        .font(TextStyle::new(16.0, 650.0))
                        .color(c.text_base)
                        .wrap(),
                )
                .child(
                    row()
                        .gap(8.0)
                        .center_y()
                        .child(text(meta).font(k.ty.caption()).color(c.text_muted))
                        .child(text(wid).font(k.ty.caption()).color(c.text_faint)),
                )
                .child(if content_tags.is_empty() {
                    row()
                } else {
                    row().flex_wrap().gap(6.0).children(content_tags)
                })
                .child(text(desc).font(k.ty.small).color(c.text_muted).wrap())
                .child(if official.is_empty() {
                    row()
                } else {
                    row().flex_wrap().gap(6.0).children(official)
                }),
        )
}

fn view(s: &App, cx: &mut Cx<App>) -> El {
    let k = &s.kit;
    let c = &k.c;
    let root = col()
        .key("app")
        .w_full()
        .h_full()
        .fill(c.page)
        .child(titlebar(s, cx))
        .child(header(s, k))
        .child(
            row()
                .key("body")
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .child(content(s, k))
                .children(s.selected.map(|idx| detail(s, idx, k))),
        );
    if s.perf_hover {
        root.child(perf_card(s, k))
    } else {
        root
    }
}

fn main() {
    let spec = AppSpec {
        fonts: &[],
        families: (
            "Inter, Microsoft YaHei UI, Microsoft YaHei, PingFang SC, Noto Sans SC",
            "ui-monospace",
        ),
        setup: Some(setup),
        poll: Some(poll),
        ..AppSpec::new("SafeRoom · Rune PoC", (1280.0, 820.0), init, view)
    };
    rune::App::new(spec)
        .titlebar(Titlebar::new(TITLEBAR_H).controls(false))
        .centered()
        .on_frame_encoded(|f| {
            if matches!(f.outcome(), FrameOutcome::Drawn | FrameOutcome::Unchanged) {
                if let Some(hz) = f.refresh_hz() {
                    if hz.is_finite() && hz > 0.0 {
                        REFRESH_CENTIHZ.store((hz * 100.0).round() as u32, Ordering::Relaxed);
                    }
                }
                if let Ok(mut v) = frame_times().lock() {
                    v.push(Instant::now());
                }
            }
        })
        .run();
}
