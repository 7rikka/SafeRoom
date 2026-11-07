// Release 构建时不弹出终端窗口
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    // 带参数启动（`SafeRoom.exe "saferoom://123"`，由注册表里的浏览器协议触发）时
    // 走深链分支：已有实例就把链接转过去再退出，没有再开窗。
    l4d2_mod_manager_lib::launch()
}
