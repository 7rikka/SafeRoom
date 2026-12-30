//! 记住主窗口的位置和大小：下次启动回到用户上次放的地方（对齐主线 `window_state.rs`）。
//!
//! 坐标口径与主线一致，都是**物理像素**（`Moved` 的 outer position + `Resized` 的 content size），
//! 恢复时再按当前显示缩放换算成 Rune `Tx::set_window_frame` 需要的逻辑点。
//! 观察只写内存，关窗 / 退出时才由 `flush()` 交给 `settings.json`，避免拖动一秒写几十次盘。

use std::sync::{Mutex, OnceLock};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct WindowState {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    /// 上次是不是最大化；为 true 时上面的 x/y/width/height 记的是最大化**之前**那一份
    pub maximized: bool,
}

#[derive(Clone, Copy)]
struct Memory {
    normal: Option<WindowState>,
    maximized: bool,
    scale: f64,
}

impl Default for Memory {
    fn default() -> Self {
        Self {
            normal: None,
            maximized: false,
            scale: system_scale(),
        }
    }
}

static MEMORY: OnceLock<Mutex<Memory>> = OnceLock::new();

fn memory() -> &'static Mutex<Memory> {
    MEMORY.get_or_init(|| Mutex::new(Memory::default()))
}

/// `on_window_event` 钩子调用：只记内存，不碰磁盘。
///
/// `visible` 是 `tx.window_visible()`：最小化 / 隐藏时为 false。最小化时 Windows 会把窗口
/// 挪到 (-32000, -32000)、尺寸换成任务栏图标大小，这不是用户放窗口的位置——记下来会让
/// 下次启动判成「不在任何显示器上」（对齐主线 b6803c6 的修复）。
pub fn observe(event: &rune::WindowEvent, maximized: bool, visible: bool) {
    if !visible {
        return;
    }
    let Ok(mut m) = memory().lock() else { return };
    m.maximized = maximized;
    match event {
        rune::WindowEvent::ScaleFactorChanged { scale_factor } => {
            if scale_factor.is_finite() && *scale_factor > 0.0 {
                m.scale = *scale_factor;
            }
        }
        rune::WindowEvent::Resized { width, height } => {
            // 最大化时 inner_size 是整屏，记下来会让用户下次取消最大化得到一整屏
            if !maximized && *width > 0 && *height > 0 {
                let mut s = m.normal.unwrap_or_default();
                s.width = *width;
                s.height = *height;
                m.normal = Some(s);
            }
        }
        rune::WindowEvent::Moved { x, y } => {
            if !maximized {
                let mut s = m.normal.unwrap_or_default();
                s.x = *x;
                s.y = *y;
                m.normal = Some(s);
            }
        }
        _ => {}
    }
}

/// 关窗 / 退出时取出要写进 `settings.json` 的状态。
/// 从没动过窗口就返回 `None`，与主线一样保持默认位置。
pub fn flush() -> Option<WindowState> {
    let m = memory().lock().ok()?;
    let mut s = m.normal?;
    s.maximized = m.maximized;
    Some(s)
}

/// 启动时恢复上次的位置与最大化状态。
/// 只在 `poll` 首帧调用一次；`.centered()` 给的初始位置会被这次 `set_window_frame` 覆盖。
pub fn restore(tx: &mut rune::Tx, saved: Option<WindowState>) {
    let Some(saved) = saved else { return };
    let scale = memory().lock().map(|m| m.scale).unwrap_or_else(|_| 1.0).max(0.5);
    if !visible_on_some_monitor(saved.x, saved.y) {
        return;
    }
    // 配置被手改坏时别把窗口缩成一条线，那样连拖都没法拖
    let w = (saved.width.max(720) as f64 / scale) as f32;
    let h = (saved.height.max(480) as f64 / scale) as f32;
    let x = saved.x as f64 / scale;
    let y = saved.y as f64 / scale;
    tx.set_window_frame([x as f32, y as f32, w, h]);
    if saved.maximized {
        tx.toggle_maximized();
    }
}

#[cfg(windows)]
fn system_scale() -> f64 {
    unsafe {
        extern "system" {
            fn GetDpiForSystem() -> u32;
        }
        GetDpiForSystem() as f64 / 96.0
    }
    .max(0.5)
}

#[cfg(not(windows))]
fn system_scale() -> f64 {
    1.0
}

/// 窗口左上角至少有一部分落在某个显示器里，才算「看得见」。
/// 拔掉外接屏之后，旧坐标（比如 x=2500）可能完全在唯一的笔记本屏幕上，直接恢复就找不到了。
#[cfg(windows)]
fn visible_on_some_monitor(x: i32, y: i32) -> bool {
    use std::ffi::c_void;

    #[repr(C)]
    struct Rect {
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
    }
    type EnumProc = extern "system" fn(*mut c_void, *mut c_void, *const Rect, isize) -> i32;

    static SAW_MONITOR: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    static FOUND: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

    extern "system" fn cb(
        _monitor: *mut c_void,
        _dc: *mut c_void,
        rect: *const Rect,
        lparam: isize,
    ) -> i32 {
        SAW_MONITOR.store(true, std::sync::atomic::Ordering::Relaxed);
        let r = unsafe { &*rect };
        let (x, y) = ((lparam >> 32) as i32, lparam as i32);
        // 至少要有 120×80 的可见区域：标题栏完全在屏幕外就再也拖不回来了
        let ok = x + 120 > r.left && x < r.right - 40 && y + 80 > r.top && y < r.bottom - 40;
        if ok {
            FOUND.store(true, std::sync::atomic::Ordering::Relaxed);
            0
        } else {
            1
        }
    }

    SAW_MONITOR.store(false, std::sync::atomic::Ordering::Relaxed);
    FOUND.store(false, std::sync::atomic::Ordering::Relaxed);
    unsafe {
        extern "system" {
            fn EnumDisplayMonitors(
                dc: *mut c_void,
                clip: *const Rect,
                callback: EnumProc,
                data: isize,
            ) -> i32;
        }
        let lparam = ((x as i64) << 32) | (y as u32 as i64);
        EnumDisplayMonitors(std::ptr::null_mut(), std::ptr::null(), cb, lparam as isize);
    }
    // 拿不到显示器列表就别拦，按记录恢复
    !SAW_MONITOR.load(std::sync::atomic::Ordering::Relaxed)
        || FOUND.load(std::sync::atomic::Ordering::Relaxed)
}

#[cfg(not(windows))]
fn visible_on_some_monitor(_x: i32, _y: i32) -> bool {
    true
}

/// 把自绘托盘菜单摆在右键位置附近（贴屏幕下沿就往上长），并夹进工作区。
/// 返回窗口左上角的物理像素坐标，口径与 `WindowHandle::set_position` 一致。
pub fn tray_menu_position(px: i32, py: i32) -> (i32, i32) {
    // 与主线 tray.rs 的 CARD_W / CARD_H 一致（逻辑点）
    const MENU_W: f32 = 156.0;
    const MENU_H: f32 = 194.0;
    let scale = system_scale();
    let w = (MENU_W * scale as f32).round() as i32;
    let h = (MENU_H * scale as f32).round() as i32;
    let (ax, ay, aw, ah) = work_area();
    let up = py > ay + ah / 2 || py - h < ay;
    let x = px - w / 2;
    let y = if up { py - h } else { py + 16 };
    (x.clamp(ax, (ax + aw - w).max(ax)), y.clamp(ay, (ay + ah - h).max(ay)))
}

#[cfg(windows)]
fn work_area() -> (i32, i32, i32, i32) {
    #[repr(C)]
    struct Rect {
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
    }
    unsafe extern "system" {
        fn SystemParametersInfoW(
            action: u32,
            param: u32,
            pv_param: *mut std::ffi::c_void,
            win_ini: u32,
        ) -> i32;
    }
    let mut r = Rect { left: 0, top: 0, right: 1920, bottom: 1080 };
    // SPI_GETWORKAREA：物理像素，多屏下取主屏工作区
    if unsafe { SystemParametersInfoW(0x0030, 0, &mut r as *mut _ as *mut std::ffi::c_void, 0) } == 0 {
        return (0, 0, 1920, 1080);
    }
    (r.left, r.top, (r.right - r.left).max(1), (r.bottom - r.top).max(1))
}

#[cfg(not(windows))]
fn work_area() -> (i32, i32, i32, i32) {
    (0, 0, 1920, 1080)
}
