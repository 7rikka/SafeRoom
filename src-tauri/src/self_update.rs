//! 单文件 exe 的自更新替换。
//!
//! 正在运行的 exe 在 Windows 上既不能覆盖、也不能改名（改名同样报 32「另一个程序
//! 正在使用此文件」），所以替换只能由**另一个进程**来做：旧版本把下载并校验过的
//! 新 exe 以「替身模式」拉起来（`--apply-update <原 exe 路径>`），自己 1.2 秒后退出；
//! 新 exe 以替身模式启动时不建窗口、不碰单实例闸口，只做三件事：
//!
//!   1. 把自己复制成原 exe 旁边的 `SafeRoom.exe.new`；
//!   2. 等旧进程退出后把它改名顶上去（`fs::rename` 会替换已存在的目标文件）；
//!   3. 带上 `RELAUNCH_ENV` 拉起原位置的新 exe，然后自己退出——从这一刻起，桌面
//!      快捷方式、协议注册表、下一次自更新面对的都是原位置上的新版本。
//!
//! 替换不成（原目录没写权限、盘满、文件一直被占用）就不拉起原位置，照常以新版本
//! 往下启动（跑在 `updates/` 目录里），不让一次更新把用户困在打不开的状态。

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::error::{AppError, AppResult};
use crate::logs;

/// 替身模式参数：`SafeRoom.exe --apply-update <原来的 SafeRoom.exe 路径>`。
pub const APPLY_UPDATE_ARG: &str = "--apply-update";
/// 等旧进程松开原 exe 的轮询间隔。
const REPLACE_WAIT: Duration = Duration::from_millis(200);
/// 最多等多久：旧进程 1.2 秒就退，留宽一点给杀软扫描/系统回收句柄。
const REPLACE_TRIES: u32 = 100;

/// 从命令行参数（不含 argv[0]）里认出替身模式并取出目标 exe 路径。
fn parse_apply_target<I: IntoIterator<Item = OsString>>(args: I) -> Option<PathBuf> {
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        if arg.to_string_lossy() == APPLY_UPDATE_ARG {
            return args.next().map(PathBuf::from);
        }
    }
    None
}

/// 本进程是不是替身模式；是就返回要替换的原 exe 路径。
pub fn apply_update_target() -> Option<PathBuf> {
    parse_apply_target(std::env::args_os().skip(1))
}

/// 只允许替换「同名、绝对路径、.exe」的目标：参数来自命令行，别让它变成
/// 「用 SafeRoom.exe 覆盖任意文件」的口子。
fn is_valid_target(me: &Path, target: &Path) -> bool {
    let Some(me_name) = me.file_name() else {
        return false;
    };
    let Some(target_name) = target.file_name() else {
        return false;
    };
    if !me_name
        .to_string_lossy()
        .eq_ignore_ascii_case(&target_name.to_string_lossy())
    {
        return false;
    }
    let is_exe = target
        .extension()
        .map(|e| e.to_string_lossy().eq_ignore_ascii_case("exe"))
        .unwrap_or(false);
    is_exe && target.is_absolute()
}

/// 旧进程调用：把刚下载并校验过的新 exe 以替身模式拉起来。
pub fn spawn_replacer(new_exe: &Path, current_exe: &Path) -> AppResult<()> {
    std::process::Command::new(new_exe)
        .arg(APPLY_UPDATE_ARG)
        .arg(current_exe)
        .env_remove("WEBVIEW2_USER_DATA_FOLDER")
        .spawn()
        .map_err(|e| AppError::other(format!("启动更新替身失败：{e}")))?;
    Ok(())
}

/// 替身模式主体。返回 `true` 表示已经拉起原位置的新版本（调用方直接退出），
/// `false` 表示替换失败——调用方应当照常往下启动（跑在 updates 目录里的新版本）。
pub fn apply_update_and_relaunch(target: &Path) -> bool {
    let Ok(me) = std::env::current_exe() else {
        return false;
    };
    if !is_valid_target(&me, target) {
        logs::warn("update", format!("忽略非法替换目标：{}", target.display()));
        return false;
    }
    match replace_and_launch(&me, target) {
        Ok(()) => {
            logs::info(
                "update",
                format!("已用新版本替换 {}，并从该位置重新启动", target.display()),
            );
            true
        }
        Err(e) => {
            logs::warn(
                "update",
                format!("自替换未完成，改为从下载目录运行新版本：{e}"),
            );
            false
        }
    }
}

fn replace_and_launch(me: &Path, target: &Path) -> AppResult<()> {
    let dir = target
        .parent()
        .ok_or_else(|| AppError::InvalidPath(target.display().to_string()))?;
    let mut tmp_name = target.file_name().unwrap_or_default().to_os_string();
    tmp_name.push(".new");
    let tmp = dir.join(tmp_name);

    // 1. 先把新版本放进目标目录：旧进程还占着目标文件，但往旁边写一个新文件不受影响
    std::fs::copy(me, &tmp)
        .map_err(|e| AppError::other(format!("写入新版本失败（{}）：{e}", tmp.display())))?;

    // 2. 等旧进程退出后改名顶上；`fs::rename` 在 Windows 上会替换已存在的目标文件
    let mut last: Option<std::io::Error> = None;
    let mut placed = false;
    for _ in 0..REPLACE_TRIES {
        match std::fs::rename(&tmp, target) {
            Ok(()) => {
                placed = true;
                break;
            }
            Err(e) => {
                last = Some(e);
                std::thread::sleep(REPLACE_WAIT);
            }
        }
    }
    if !placed {
        let _ = std::fs::remove_file(&tmp);
        return Err(AppError::other(format!(
            "替换原程序失败（{}）：{}",
            target.display(),
            last.map(|e| e.to_string()).unwrap_or_default()
        )));
    }

    // 3. 从原位置拉起新版本：带重启暗号去等单实例释放（旧进程正在退出），
    //    并去掉从旧进程继承的 WebView2 数据目录，免得抢旧实例还没关掉的 profile
    std::process::Command::new(target)
        .env(crate::single_instance::RELAUNCH_ENV, "1")
        .env_remove("WEBVIEW2_USER_DATA_FOLDER")
        .spawn()
        .map_err(|e| AppError::other(format!("拉起新版本失败：{e}")))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn os(args: &[&str]) -> Vec<OsString> {
        args.iter().map(OsString::from).collect()
    }

    #[test]
    fn parses_apply_target_from_args() {
        assert_eq!(
            parse_apply_target(os(&["--apply-update", r"C:\A\SafeRoom.exe"])),
            Some(PathBuf::from(r"C:\A\SafeRoom.exe"))
        );
        // 夹在别的参数中间也认
        assert_eq!(
            parse_apply_target(os(&["saferoom://item/1", "--apply-update", r"D:\SafeRoom.exe"])),
            Some(PathBuf::from(r"D:\SafeRoom.exe"))
        );
        // 光有参数没路径 / 压根没有参数：都不算替身模式
        assert_eq!(parse_apply_target(os(&["--apply-update"])), None);
        assert_eq!(parse_apply_target(os(&["saferoom://item/1"])), None);
        assert_eq!(parse_apply_target(Vec::new()), None);
    }

    #[test]
    fn only_same_named_absolute_exe_is_accepted() {
        let me = Path::new(r"C:\cfg\updates\SafeRoom.exe");
        assert!(is_valid_target(me, Path::new(r"D:\Tools\SafeRoom.exe")));
        // 大小写不敏感
        assert!(is_valid_target(me, Path::new(r"D:\Tools\saferoom.EXE")));
        // 别的文件名 / 不是 exe / 相对路径一律拒绝
        assert!(!is_valid_target(me, Path::new(r"D:\Tools\Other.exe")));
        assert!(!is_valid_target(me, Path::new(r"D:\Tools\SafeRoom.txt")));
        assert!(!is_valid_target(me, Path::new(r"SafeRoom.exe")));
    }
}
