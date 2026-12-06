//! 主窗口的原生 chrome 修正（Windows）。
//!
//! 主窗口是 `decorations: false` 自绘标题栏，但设了 `shadow: true`，Tauri 在
//! Windows 上靠 DWM 给窗口留那圈投影。代价是 DWM 会沿窗口四周画一条 1px 边框
//! （深色主题下几乎是纯黑），它落在客户区之外：页面里怎么加背景、加 outline
//! 都盖不住，只有把 DWM 的边框颜色设成「不绘制」。
//!
//! 关掉的是**边框**，不是阴影：`DWMWA_BORDER_COLOR = NONE` 之后投影还在，
//! 窗口边缘也不会再出现那条黑描边。

use tauri::WebviewWindow;

/// `DWMWA_BORDER_COLOR`。Win11 22000 起支持；旧系统上调用会返回错误，忽略即可。
const DWMWA_BORDER_COLOR: u32 = 34;
/// 「不绘制边框」（`DWMWA_COLOR_NONE`）。
const DWMWA_COLOR_NONE: u32 = 0xFFFF_FFFE;

pub fn strip_border(win: &WebviewWindow) {
    let Ok(raw) = win.hwnd() else {
        return;
    };
    // Tauri 自带的 HWND 来自它自己的 windows 版本，不能直接传给我们这份，
    // 取裸指针重新包一层（`raw.0` 就是那个 `*mut c_void`，不用再 cast 一遍）。
    let hwnd = windows::Win32::Foundation::HWND(raw.0);
    let attr = windows::Win32::Graphics::Dwm::DWMWINDOWATTRIBUTE(DWMWA_BORDER_COLOR as i32);
    let result = unsafe {
        windows::Win32::Graphics::Dwm::DwmSetWindowAttribute(
            hwnd,
            attr,
            &DWMWA_COLOR_NONE as *const u32 as *const core::ffi::c_void,
            std::mem::size_of::<u32>() as u32,
        )
    };
    if let Err(e) = result {
        // 不致命：最坏结果就是那条 1px 边框留着
        crate::logs::warn("window", format!("去掉窗口边框失败（DWM）: {e}"));
    }
}
