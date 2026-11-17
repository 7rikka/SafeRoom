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

/// 把 WebView2 的用户数据目录指到 `data\webview`。
///
/// 必须在 Tauri 建窗口**之前**调：WebView2 一旦起来，profile 已经建在
/// `%LOCALAPPDATA%` 下了，之后改环境变量不生效。所以放在 `main()` 第一行。
/// （顺带解决了一个老毛病：强制结束进程后 localStorage 会整份丢——那是
/// 共享 profile 的锁没干净地放掉，便携版自己一份目录，互不干扰。）
pub fn prepare() {
    let Some(root) = root() else { return };
    let dir = root.join("data").join("webview");
    if std::fs::create_dir_all(&dir).is_ok() {
        std::env::set_var("WEBVIEW2_USER_DATA_FOLDER", &dir);
    }
}
