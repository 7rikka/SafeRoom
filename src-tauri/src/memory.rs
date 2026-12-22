//! 后台内存优化：窗口最小化 / 收进托盘时把 WebView2 降到低内存档位，并回收进程树工作集。
//!
//! 为什么需要：WebView2 是多进程架构（浏览器 / 渲染 / GPU / 网络 / 存储 / 崩溃上报），
//! 窗口藏起来之后这些进程不会主动把内存还给系统，常驻几百 MB。这里做两件事：
//!
//! 1. 通过 `ICoreWebView2_19::SetMemoryUsageTargetLevel` 调到 LOW，让 Chromium 自己释放
//!    缓存（渲染器堆、GPU 纹理等）；窗口叫回来时再调回 NORMAL；
//! 2. 稍等片刻后对整棵进程树（SafeRoom + WebView2 子进程）调 `EmptyWorkingSet`，把已经
//!    闲置的物理页交还给系统。这只是换出、不减少提交内存，恢复窗口后按需重新调页。

use std::sync::atomic::{AtomicBool, Ordering};
use tauri::{Manager, Runtime};

/// 主窗口当前是否处于「隐藏 / 最小化」状态。最小化动画里 Resized 会连发几次，
/// 只认「可见 ↔ 隐藏」这一次跳变。
static HIDDEN: AtomicBool = AtomicBool::new(false);

/// 主窗口被藏起来（收进托盘）或最小化：降低 WebView2 内存档位，稍后回收工作集。
pub fn on_window_hidden<R: Runtime>(app: &tauri::AppHandle<R>) {
    if HIDDEN.swap(true, Ordering::SeqCst) {
        return;
    }
    set_target_level(app, true);

    // 给 WebView2 一点时间响应 LOW 档位（释放渲染器 / GPU 缓存），再把剩下的工作集换出；
    // 再补一次：GPU 进程放纹理有时晚半拍。
    std::thread::spawn(move || {
        for delay in [600u64, 2500] {
            std::thread::sleep(std::time::Duration::from_millis(delay));
            // 等的时候窗口可能已经被叫回来了，别再往回压
            if !HIDDEN.load(Ordering::SeqCst) {
                break;
            }
            let trimmed = crate::commands::trim_working_set();
            crate::logs::info("memory", format!("窗口隐藏，已回收 {trimmed} 个进程的工作集"));
        }
    });
}

/// 主窗口回到前台：恢复 WebView2 的正常内存档位。
pub fn on_window_shown<R: Runtime>(app: &tauri::AppHandle<R>) {
    if !HIDDEN.swap(false, Ordering::SeqCst) {
        return;
    }
    set_target_level(app, false);
}

/// 窗口尺寸变化时同步最小化状态（最小化 / 还原都会走 Resized）。
pub fn sync_minimized<R: Runtime>(window: &tauri::Window<R>) {
    if window.is_minimized().unwrap_or(false) {
        on_window_hidden(window.app_handle());
    } else {
        on_window_shown(window.app_handle());
    }
}

#[cfg(windows)]
fn set_target_level<R: Runtime>(app: &tauri::AppHandle<R>, low: bool) {
    use tauri::Manager;
    use webview2_com::Microsoft::Web::WebView2::Win32::{
        ICoreWebView2_19, COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW,
        COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL,
    };
    use windows::core::Interface;

    let Some(win) = app.get_webview_window(crate::tray::MAIN) else {
        return;
    };
    let _ = win.with_webview(move |webview| {
        let controller = webview.controller();
        let core = match unsafe { controller.CoreWebView2() } {
            Ok(core) => core,
            Err(_) => return,
        };
        let Ok(wv) = core.cast::<ICoreWebView2_19>() else {
            return;
        };
        let level = if low {
            COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW
        } else {
            COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL
        };
        unsafe {
            let _ = wv.SetMemoryUsageTargetLevel(level);
        }
    });
}

#[cfg(not(windows))]
fn set_target_level<R: Runtime>(_app: &tauri::AppHandle<R>, _low: bool) {}
