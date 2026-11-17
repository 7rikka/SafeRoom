// 一律用 Windows 子系统：浏览器通过 `saferoom://` 拉起时不能弹控制台黑框。
//
// 以前只在 release 里这么设，debug 版是控制台程序，于是每次点浏览器扩展按钮，
// Windows 都会给进程新开一个终端窗口（Win11 上是 Windows Terminal），
// 而且 ShowWindow 藏不掉——那个窗口属于 Terminal 进程，不是我们的 console。
//
// 从终端启动（`npm run app`）时 stdout/stderr 是继承来的管道，日志照常可见；
// 从资源管理器 / 浏览器启动时没有控制台，日志落在设置的「调试模式」窗口里。
#![windows_subsystem = "windows"]

fn main() {
    // 便携模式（exe 旁边有 `portable` 标记）要把 WebView2 的 profile 也留在本地。
    // 这一步必须在建窗口之前：WebView2 进程一起来，目录就定死了。
    saferoom_lib::portable::prepare();
    // 带参数启动（`SafeRoom.exe "saferoom://item/123"`，由注册表里的浏览器协议触发）时
    // 走深链分支：已有实例就把链接转过去再退出，没有再开窗。
    saferoom_lib::launch()
}
