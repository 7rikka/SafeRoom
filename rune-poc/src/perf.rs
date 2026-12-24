//! 性能采集（CPU / 内存 / GPU）、帧率统计与标题栏性能读数、自绘标题栏拖动。

use std::sync::atomic::AtomicU32;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use rune::{
    Align, Color, Drag, El, Phase, Shadow, Shape, Side, TextStyle, Tx, canvas, col, el, row,
    text,
};
use rune_kit::Kit;

use crate::App;

#[cfg(windows)]
pub mod win_perf {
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
pub mod win_perf {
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
pub static FRAME_TIMES: OnceLock<Mutex<Vec<Instant>>> = OnceLock::new();

pub fn frame_times() -> &'static Mutex<Vec<Instant>> {
    FRAME_TIMES.get_or_init(|| Mutex::new(Vec::with_capacity(64)))
}

/// 显示器刷新率 ×100（`FrameEncoded::refresh_hz`）。事件触发的即时重绘可能让一秒内的
/// 帧数略超刷新率，读数按刷新率封顶，和原版 rAF 永远不超过刷新率一致。
pub static REFRESH_CENTIHZ: AtomicU32 = AtomicU32::new(0);

// ---------------------------------------------------------------------------
// 窗口位置（自绘标题栏拖动用）
// ---------------------------------------------------------------------------

#[cfg(windows)]
pub mod win_pos {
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
pub mod win_pos {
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

pub const PERF_SAMPLE_SECS: f64 = 0.25;
pub const PERF_KEEP: usize = 24;
pub const PERF_SMOOTH: usize = 4;

/// 帧率与资源读数的运行状态，全部在 UI 线程读写，不需要锁。
#[derive(Default)]
pub struct PerfView {
    /// 上一个结算窗口里最后一帧的时间，用来和本窗口第一帧连成间隔
    pub last_frame: Option<Instant>,
    pub window_start: Option<Instant>,
    pub last_poll: Option<Instant>,
    pub samples: Vec<f64>,
    pub headline: f64,
    pub min_fps: Option<f64>,
    pub cpu_pct: Option<f64>,
    pub mem_mb: Option<f64>,
    pub gpu_pct: Option<f64>,
    pub gpu: Option<win_perf::GpuQuery>,
    pub prev: Option<win_perf::Counters>,
}

// ---------------------------------------------------------------------------
fn metric(label: &str, value: String, k: &Kit) -> El {
    let c = &k.c;
    row()
        .center_y()
        .gap(2.0)
        .child(
            text(label.to_owned())
                .font(TextStyle::new(10.5, 400.0).lh(13.78).features("'tnum' 1"))
                .color(c.text_faint)
                .opacity(0.85),
        )
        .child(
            text(value)
                .font(TextStyle::new(10.5, 600.0).lh(13.78).features("'tnum' 1"))
                .color(c.text_muted),
        )
}

/// 帧率读数条：迷你柱状折线 + 粗体 fps 数字 + CPU / MEM / GPU。
pub fn perf_readout(s: &App, k: &Kit) -> El {
    let c = &k.c;
    let p = &s.perf;
    // 色调对齐原版 FpsMeter 的 tone：idle / good（默认 text-2）、slow（warn）、bad（danger）
    let (num_color, spark_color, spark_alpha) = if p.samples.is_empty() || p.headline >= 50.0 {
        (c.text_muted, c.text_muted, 0.7)
    } else if p.headline >= 30.0 {
        (crate::theme::tok::warn_text(), crate::theme::tok::warn(), 0.8)
    } else {
        (
            crate::theme::tok::danger_text(),
            crate::theme::tok::danger(),
            0.9,
        )
    };

    let spark = if p.samples.len() < 2 {
        el().w(22.0).h(12.0)
    } else {
        // 折线：viewBox 100×13 拉伸铺满 22×12（preserveAspectRatio=none 的效果，线宽按视口缩放）；
        // 满帧贴顶，下限按 60 算；峰值留 5% 余量、上下各留 1.5（与原版 sparkPoints 一致）
        const SPARK_W: f64 = 100.0;
        const SPARK_H: f64 = 13.0;
        let list = &p.samples;
        let scale = list.iter().cloned().fold(60.0_f64, f64::max) * 1.05;
        let pad = 1.5_f64;
        let usable = SPARK_H - pad * 2.0;
        let step = SPARK_W / (list.len() - 1) as f64;
        let pts: Vec<[f32; 2]> = list
            .iter()
            .enumerate()
            .map(|(i, v)| {
                let x = i as f64 * step;
                let y = SPARK_H - pad - (v.min(scale) / scale) * usable;
                [x as f32, y as f32]
            })
            .collect();
        let shape = Shape::new()
            .stroke(pts, 1.2, spark_color.alpha(spark_alpha))
            .view_box(SPARK_W as f32, SPARK_H as f32);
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
                        .font(TextStyle::new(12.0, 650.0).lh(15.82).features("'tnum' 1"))
                        .color(num_color),
                )
                .child(
                    text("fps")
                        .font(TextStyle::new(10.5, 400.0).tracking(0.3).lh(13.78))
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
                .font(TextStyle::new(12.0, 650.0).lh(16.0).features("'tnum' 1"))
                .color(c.text_base),
        );
    if let Some(sub) = sub {
        val = val.child(
            text(sub)
                .font(TextStyle::new(10.0, 400.0).lh(13.0).features("'tnum' 1"))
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
                .font(TextStyle::new(11.5, 400.0).lh(16.0))
                .color(c.text_faint),
        )
        .child(val)
}

/// 悬停读数条时弹出的性能详情卡片（对应原版 FpsMeter.vue 的 `.perf-card`）。
pub fn perf_card(s: &App, k: &Kit) -> El {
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
        Some(v) => format!("{:.0}%", v),
        None => "—".to_owned(),
    };
    // 有采样快照时（对齐原版 snap != null）才显示进程 / CPU / 内存 / GPU 明细行
    let has_snap = p.prev.is_some();
    let proc_val = if has_snap {
        "共 1 个".to_owned()
    } else {
        "—".to_owned()
    };
    let proc_sub = if has_snap {
        "仅主进程".to_owned()
    } else {
        "正在采集…".to_owned()
    };
    let cpu_sub = if has_snap {
        Some(format!("主进程 {}", fmt_pct(p.cpu_pct)))
    } else {
        None
    };
    let mem_sub = if has_snap {
        Some(format!("主进程 {}", fmt_mem(p.mem_mb)))
    } else {
        None
    };
    let gpu_sub = if has_snap {
        Some(if p.gpu_pct.is_some() {
            "本进程 GPU 引擎占用".to_owned()
        } else {
            "未取到 GPU 计数器".to_owned()
        })
    } else {
        None
    };

    el()
        .key("perf-card-anchor")
        .anchored("perf", Side::Bottom, Align::Start, 10.07)
        .w(252.76)
        .child(
            col()
                .key("perf-card")
                .ml(16.76)
                .w(236.0)
        .px(11.51)
        .pt(9.5)
        .pb(10.5)
        .radius(11.0)
        .fill(c.layer_01)
        .border(1.0, c.border_strong)
        .box_shadow(Shadow {
            x: 0.0,
            y: 24.0,
            blur: 60.0,
            spread: 0.0,
            color: crate::theme::tok::shadow().alpha(0.16),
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
                .pb(6.5)
                .mb(6.0)
                .border_sides([0.0, 0.0, 1.0, 0.0], c.border_base)
                .child(
                    text("性能统计")
                        .font(TextStyle::new(10.5, 400.0).tracking(0.4).lh(13.78))
                        .color(c.text_faint),
                )
                .child(
                    el()
                        .size(6.0, 6.0)
                        .radius(3.0)
                        .fill(crate::theme::tok::ok())
                        .box_shadow(Shadow {
                            x: 0.0,
                            y: 0.0,
                            blur: 0.0,
                            spread: 3.0,
                            color: crate::theme::tok::ok().alpha(0.18),
                            inset: false,
                        }),
                ),
        )
        .child(card_row("帧率", fps_val, low, k))
        .child(card_row("进程", proc_val, Some(proc_sub), k))
        .child(card_row("CPU", cpu_val, cpu_sub, k))
        .child(card_row("内存", mem_val, mem_sub, k))
        .child(card_row("GPU", gpu_val, gpu_sub, k))
        )
}
pub fn titlebar_drag(s: &mut App, d: &mut Drag, tx: &mut Tx) {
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
