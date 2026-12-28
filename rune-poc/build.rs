// 把应用图标编译成 exe 资源，确保 Windows 任务栏 / 资源管理器 / Alt+Tab
// 显示与主程序一致的图标（运行时的 set_app_icon 只设置窗口图标，Win11 任务栏仍读 exe 资源）。
use std::path::{Path, PathBuf};
use std::process::Command;

fn find_rc() -> Option<PathBuf> {
    let kits = Path::new(r"C:\Program Files (x86)\Windows Kits\10\bin");
    let entries = std::fs::read_dir(kits).ok()?;
    let mut versions: Vec<PathBuf> = entries
        .filter_map(|e| e.ok())
        .map(|e| e.path().join("x64").join("rc.exe"))
        .filter(|p| p.is_file())
        .collect();
    versions.sort();
    versions.pop()
}

fn main() {
    println!("cargo:rerun-if-changed=assets/icon.rc");
    println!("cargo:rerun-if-changed=assets/icon.ico");
    println!("cargo:rerun-if-changed=assets/icon.png");

    // 仅 Windows 上把图标嵌进 exe 资源（任务栏 / Alt+Tab 读的是 exe 资源而非窗口图标）。
    // 没装 Windows SDK（找不到 rc.exe）时降级跳过，不影响正常运行与编译。
    #[cfg(not(windows))]
    return;
    #[cfg(windows)]
    {
        let out = PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR"));
        let res = out.join("icon.res");
        let Some(rc) = find_rc() else {
            println!("cargo:warning=Windows SDK rc.exe not found; skip embedding exe icon");
            return;
        };
        let root = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));

        let status = Command::new(&rc)
            .current_dir(&root)
            .args(["/nologo", "/fo"])
            .arg(&res)
            .arg("assets\\icon.rc")
            .status()
            .expect("failed to launch rc.exe");
        assert!(status.success(), "rc.exe failed with {status}");
        println!("cargo:rustc-link-arg={}", res.display());
    }
}
