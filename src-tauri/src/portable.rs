//! 便携模式：exe 旁边放一个名字就叫 `portable` 的空文件（`portable.txt` 也认），
//! 所有本来写进 `%APPDATA%\com.saferoom.app` 的东西就都留在 exe 旁边的 `data\` 里，
//! WebView2 的 profile（localStorage、缓存）也一起搬过来。
//!
//! 于是整个程序就是「一个文件夹」，拷到 U 盘或另一台机器上双击就能跑。
//!
//! 判定故意用**标记文件**而不是「目录是否可写」：程序装在 Program Files 时目录
//! 本来就不可写，靠猜会把安装版误判成便携版，配置被写到一堆莫名其妙的地方。

use std::path::PathBuf;

use tauri::{AppHandle, Manager};

/// 标记文件名。两个都认：有人习惯手写成 `portable.txt`，而 Windows 默认
/// 隐藏已知扩展名，写 `portable` 的人反而更多。
const MARKERS: [&str; 2] = ["portable", "portable.txt"];

/// 便携根目录（exe 所在目录）；不是便携模式返回 `None`。
pub fn root() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?.to_path_buf();
    MARKERS.iter().any(|m| dir.join(m).is_file()).then_some(dir)
}

/// 配置目录：便携模式 `<exe 目录>\data`，安装版 `%APPDATA%\<标识>`。
///
/// 全程序的落盘位置都从这里分叉（settings.json / downloads.json / authors 缓存 /
/// 更新包 / 导出的日志），别再单独去取 `app_config_dir()`。
pub fn config_dir(app: &AppHandle) -> PathBuf {
    if let Some(root) = root() {
        let dir = root.join("data");
        let _ = std::fs::create_dir_all(&dir);
        return dir;
    }
    app.path()
        .app_config_dir()
        .unwrap_or_else(|_| PathBuf::from("."))
}

/// 同上，但只靠标识符推算，不需要 `AppHandle`。
///
/// 有两处必须在拿到 `AppHandle` 之前就知道配置目录在哪：`prepare()`（定 WebView2 的
/// profile 位置）和「初始化」（要在窗口出现之前把 profile 删掉）。两边都走这一个函数，
/// 免得哪天 `app_config_dir()` 的口径变了，这里却还在按旧路径删东西。
pub fn dir_for(identifier: &str) -> Option<PathBuf> {
    if let Some(root) = root() {
        let dir = root.join("data");
        let _ = std::fs::create_dir_all(&dir);
        return Some(dir);
    }
    std::env::var_os("APPDATA").map(|base| PathBuf::from(base).join(identifier))
}

/// 把 WebView2 的用户数据目录指到 `webview` 子目录，必须在建窗口**之前**调。
///
/// WebView2 一旦起来 profile 就定死了，之后改环境变量不生效，所以从 `run_with()`
/// 一进来就调用。两个位置：
///   - 便携模式：`<exe 目录>\data\webview`，跟着文件夹走；
///   - 安装版：`%APPDATA%\<标识>\webview`，和 settings.json 同一层。
///
/// 安装版不用 WebView2 默认的 `%LOCALAPPDATA%\<标识>\EBWebView`：那台机器上这个
/// 默认目录会把启动拖到一两分钟甚至直接白屏（窗口建出来了，渲染进程 CPU 为 0、
/// 页面永远是空的），换到 `%APPDATA%` 下同一份二进制 1 秒内就能开。表现上和程序
/// 写坏了没区别，实际是 profile 目录被外部（杀软实时扫描）拖死。
///
/// 顺带解决一个老毛病：强制结束进程后 localStorage 会整份丢——那时是共享 profile
/// 的锁没干净地放掉；现在每个模式各有一份独立目录，互不干扰。
pub fn prepare(identifier: &str) {
    // 外部显式指定时优先（调试、CI 用临时目录都靠这个）
    if std::env::var_os("WEBVIEW2_USER_DATA_FOLDER").is_some() {
        return;
    }

    let dir = match dir_for(identifier) {
        Some(dir) => dir.join("webview"),
        None => return,
    };

    if std::fs::create_dir_all(&dir).is_ok() {
        std::env::set_var("WEBVIEW2_USER_DATA_FOLDER", &dir);
    }
}
