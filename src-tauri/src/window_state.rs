//! 记住主窗口的位置和大小：下次启动回到用户上次放的地方。
//!
//! 存的是**物理像素**（`outer_position` / `inner_size` 的口径），不做逻辑像素换算。
//! 换一台缩放比例不同的显示器时，物理像素记录会让窗口在逻辑尺寸上偏小/偏大，
//! 但至少不会像逻辑像素那样整体错位到屏幕外。
//!
//! 落盘时机是「窗口关闭或真正退出」，不是每次 Moved：拖动窗口一秒能触发几十次
//! `Moved`，每次都走 `mutate_settings` 写一遍 `settings.json` 太浪费。

use std::sync::Mutex;

use tauri::{AppHandle, Manager, PhysicalPosition, PhysicalSize, Runtime, Window};

use crate::settings::WindowState;
use crate::state::AppState;

/// 内存里的最新一份，等关窗时再落盘
static MEMORY: Mutex<Memory> = Mutex::new(Memory::new());

#[derive(Clone, Copy)]
struct Memory {
    /// 非最大化时的位置尺寸；最大化期间保持不动
    normal: Option<WindowState>,
    maximized: bool,
}

impl Memory {
    const fn new() -> Self {
        Self {
            normal: None,
            maximized: false,
        }
    }
}

/// 窗口建好之后调用：把上次的位置恢复上去。
pub fn restore<R: Runtime>(app: &AppHandle<R>) {
    let Some(window) = app.get_webview_window("main") else {
        return;
    };
    let Some(state) = app.try_state::<AppState>() else {
        return;
    };
    let Ok(settings) = state.settings() else {
        return;
    };
    let Some(saved) = settings.window_state else {
        return;
    };
    if !visible_on_some_monitor(app, &saved) {
        crate::logs::info(
            "app",
            "上次的窗口位置已经不在任何显示器上（换过屏？），这次回到默认位置",
        );
        return;
    }
    // 下限兜底：配置被手改坏时别把窗口缩成一条线，那样连拖都没法拖
    let width = saved.width.max(720);
    let height = saved.height.max(480);
    let _ = window.set_size(PhysicalSize::new(width, height));
    let _ = window.set_position(PhysicalPosition::new(saved.x, saved.y));
    if saved.maximized {
        let _ = window.maximize();
    }
}

/// `Moved` / `Resized` 时调用：只更新内存，不碰磁盘。
pub fn observe<R: Runtime>(window: &Window<R>) {
    // 最小化时 Windows 会把窗口挪到 (-32000, -32000)、尺寸换成任务栏图标大小，
    // 这不是用户放窗口的位置；记下来会让下次启动判成「不在任何显示器上」。
    if matches!(window.is_minimized(), Ok(true)) {
        return;
    }
    let Ok(maximized) = window.is_maximized() else {
        return;
    };
    let Ok(mut memory) = MEMORY.lock() else {
        return;
    };
    memory.maximized = maximized;
    // 最大化时 `inner_size` 是整屏，记下来会让用户下次取消最大化后得到一整屏，
    // 所以只在普通状态下更新坐标
    if maximized {
        return;
    }
    let (Ok(size), Ok(pos)) = (window.inner_size(), window.outer_position()) else {
        return;
    };
    memory.normal = Some(WindowState {
        x: pos.x,
        y: pos.y,
        width: size.width,
        height: size.height,
        maximized: false,
    });
}

/// 关窗口 / 退出前调用：把内存里那份写进配置。
pub fn save<R: Runtime>(app: &AppHandle<R>) {
    let snapshot = {
        let Ok(memory) = MEMORY.lock() else {
            return;
        };
        let Some(mut snapshot) = memory.normal else {
            // 从没移动过窗口：保持配置里的 None，下次照旧用默认位置
            return;
        };
        snapshot.maximized = memory.maximized;
        snapshot
    };
    let Some(state) = app.try_state::<AppState>() else {
        return;
    };
    // 写盘失败只是少记一个位置，不值得打扰用户
    let _ = state.mutate_settings(|settings| settings.window_state = Some(snapshot));
}

/// 窗口左上角至少有一部分落在某个显示器里，才算「看得见」。
///
/// 拔掉外接屏之后，旧坐标（比如 x=2500）可能完全在唯一的笔记本屏幕上，
/// 直接恢复就是「窗口打开了但找不到」。这里留一块可见面积作为判断标准。
fn visible_on_some_monitor<R: Runtime>(app: &AppHandle<R>, saved: &WindowState) -> bool {
    let Ok(monitors) = app.available_monitors() else {
        // 拿不到显示器列表（平台不支持 / 启动过早）就别拦，按记录恢复
        return true;
    };
    if monitors.is_empty() {
        return true;
    }
    monitors.iter().any(|monitor| {
        let pos = monitor.position();
        let size = monitor.size();
        let right = pos.x + size.width as i32;
        let bottom = pos.y + size.height as i32;
        // 至少要有 120×80 的可见区域：标题栏完全在屏幕外就再也拖不回来了
        saved.x + 120 > pos.x
            && saved.x < right - 40
            && saved.y + 80 > pos.y
            && saved.y < bottom - 40
    })
}
