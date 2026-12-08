//! 「初始化」：把本机的使用状态整个抹掉，再重启成第一次打开的样子。
//!
//! 要删的东西有两类，都不适合「点一下当场删」：
//!
//! - 配置目录里那几份 JSON（白名单见 [`crate::config_bundle::ENTRIES`]）。正在退出的旧进程
//!   会在退出前再写一遍（窗口位置、队列状态都在这时落盘），当场删掉等于白删。
//! - WebView2 的 profile 目录（主题、皮肤、字号、强调色、侧栏折叠这些前端记在
//!   localStorage 里，根本不在 JSON 里）。进程活着的时候这个目录删不动。
//!
//! 所以命令只做两件事：留一个标记文件（[`MARKER`]），然后重启。真正动手的是**下一个进程
//! 启动时、WebView 起来之前**——那时旧进程已经退出、profile 还没被占住，一次能删干净。
//! 标记留到最后才删：中途崩了下次启动会再来一遍，不会只删掉一半就留下一个四不像的状态。

use std::path::Path;

use crate::config_bundle;
use crate::error::AppResult;
use crate::logs;

/// 重启时带给新进程的暗号。单实例闸口看到它就知道该「等旧进程退出」而不是
/// 「把参数转发过去然后自己退出」（定义在 [`crate::single_instance`]，两边共用一份）。
use crate::single_instance::RELAUNCH_ENV;

/// 待清理标记（放在配置目录里）。
pub const MARKER: &str = "reset.pending";

/// WebView2 的用户数据目录名，和 `portable::prepare` 里保持一致。
const WEBVIEW_DIR: &str = "webview";

/// 删 profile 的重试节奏：每步等这么久，最多等这么多步（合计约 4 秒）。
///
/// 旧进程的 `msedgewebview2.exe` 是**独立进程**，比主进程晚几百毫秒才把目录句柄放开，
/// 而新进程这时已经在清场了。硬删会在「文件还开着」上失败，随后 WebView2 起来就报
/// `0x80080005 服务器运行失败`（实测过：一个残留句柄就能把重启后的程序直接打死）。
/// 删干净本身就是「没人再用这个目录」的证据，所以这里以「能删掉」为准，不按固定时间等。
const PROFILE_RETRY: std::time::Duration = std::time::Duration::from_millis(250);
const PROFILE_TRIES: usize = 16;

/// 有没有排着队的初始化。
pub fn pending(dir: &Path) -> bool {
    dir.join(MARKER).is_file()
}

/// 排队一次初始化：只写标记，删东西留给下一个进程。
pub fn request(dir: &Path) -> AppResult<()> {
    std::fs::create_dir_all(dir)?;
    std::fs::write(dir.join(MARKER), b"1")?;
    logs::info(
        "reset",
        format!("已排队初始化：下次启动时清理 {}", dir.display()),
    );
    Ok(())
}

/// 上面有标记就清理一次，返回删掉了什么；没标记返回 `None`。
///
/// 调用方必须在 WebView2 起来**之前**调用（`run_with` 一进来就是），
/// 否则 profile 目录还被上一个 WebView 占着，删不掉。
pub fn apply_if_pending(dir: &Path) -> Option<Report> {
    if !pending(dir) {
        return None;
    }
    Some(apply(dir))
}

/// 删掉配置目录里的使用状态。调用方保证此刻没有别的进程在用这个目录。
pub fn apply(dir: &Path) -> Report {
    let mut report = Report::default();

    // profile 先删：它是「初次使用」里最要紧的一块（界面偏好全在里面），
    // 也是唯一可能删不动的（旧 WebView 的独立进程还没放开句柄），失败要让它排在前面被看见
    remove_profile(dir, WEBVIEW_DIR, &mut report);

    // 配置 JSON：白名单直接用配置备份那一份，导出/导入/初始化永远同一套口径
    for (name, _, _) in config_bundle::ENTRIES {
        remove_file(dir, name, &mut report);
        // 导入备份时留下的 `.bak`：初始化之后留着它，只会变成「上次的配置」被下次导入误读
        remove_file(dir, &format!("{name}.bak"), &mut report);
    }

    // 标记最后删：前面有一步失败（多半是文件被占用），下次启动还能再来一遍
    remove_file(dir, MARKER, &mut report);

    if report.failed.is_empty() {
        logs::info("reset", format!("初始化完成：删掉 {}", report.summary()));
    } else {
        logs::warn(
            "reset",
            format!("初始化有 {} 项没删掉：{}", report.failed.len(), report.failed.join("；")),
        );
    }
    report
}

#[derive(Debug, Default)]
pub struct Report {
    pub removed: Vec<String>,
    pub failed: Vec<String>,
}

impl Report {
    /// 一句能放进日志的话：「6 个文件、1 个目录」
    fn summary(&self) -> String {
        let files = self.removed.iter().filter(|n| !n.ends_with('/')).count();
        let dirs = self.removed.len() - files;
        match (files, dirs) {
            (f, 0) => format!("{f} 个文件"),
            (0, d) => format!("{d} 个目录"),
            (f, d) => format!("{f} 个文件、{d} 个目录"),
        }
    }
}

fn remove_file(dir: &Path, name: &str, report: &mut Report) {
    let path = dir.join(name);
    if !path.is_file() {
        return;
    }
    match std::fs::remove_file(&path) {
        Ok(()) => report.removed.push(name.to_string()),
        Err(err) => report.failed.push(format!("{name}：{err}")),
    }
}

/// 删 profile 目录，删不掉就等一会儿重来（原因见 [`PROFILE_RETRY`] 的说明）。
///
/// 每次 `remove_dir_all` 可能只删掉一部分就撞上还开着的文件，下一轮会把剩下的删完——
/// 反正整个目录都要扔，中途的半残状态不用管。
fn remove_profile(dir: &Path, name: &str, report: &mut Report) {
    let path = dir.join(name);
    if !path.is_dir() {
        return;
    }
    let mut last = String::new();
    for attempt in 0..PROFILE_TRIES {
        match std::fs::remove_dir_all(&path) {
            Ok(()) => {
                report.removed.push(format!("{name}/"));
                return;
            }
            Err(err) => last = err.to_string(),
        }
        if attempt + 1 < PROFILE_TRIES {
            std::thread::sleep(PROFILE_RETRY);
        }
    }
    report.failed.push(format!("{name}/：{last}"));
}

/// 重启到刚刚清干净的那个状态。
///
/// 不用 `AppHandle::restart`，因为这件事有两处它管不了：
///
/// 1. **新进程要脱离本进程**：用 `DETACHED_PROCESS` 起，别继承这边的控制台和进程组。
/// 2. **旧进程不能立刻消失**：实测「spawn 返回成功、父进程随即 exit」时，新进程连 `main`
///    都进不去（spawn 报的 pid 存在过，但没留下任何日志，退出码也拿不到）。所以这里
///    要等它活过最初几百毫秒，站稳了再退。
///
/// 顺序是「先起新的，再退旧的」：新进程会在单实例闸口上等这把互斥量被放开，
/// 先起它不会抢跑；反过来先退就没人拉起了。
pub fn relaunch() -> ! {
    // 必须在 spawn 之前设：新进程继承的是这一刻的环境
    std::env::set_var(RELAUNCH_ENV, "1");
    let spawned = std::env::current_exe()
        .map_err(|err| format!("取不到当前 exe：{err}"))
        .and_then(|exe| {
            let mut cmd = std::process::Command::new(exe);
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                const DETACHED_PROCESS: u32 = 0x0000_0008;
                cmd.creation_flags(DETACHED_PROCESS);
            }
            cmd.spawn().map_err(|err| format!("启动新进程失败：{err}"))
        });

    match spawned {
        Ok(mut child) => {
            // 看着它活过最初这几百毫秒：这段时间它要把运行库、配置目录都过一遍，
            // 过了这一关，我们在不在都不影响它
            let mut settled = true;
            for _ in 0..12 {
                match child.try_wait() {
                    Ok(Some(status)) => {
                        logs::warn(
                            "reset",
                            format!("新进程刚起来就退出了（{status}），程序将直接退出"),
                        );
                        settled = false;
                        break;
                    }
                    Ok(None) => std::thread::sleep(std::time::Duration::from_millis(50)),
                    Err(_) => break,
                }
            }
            if settled {
                logs::info("reset", "已拉起新进程，本进程退出");
            }
        }
        Err(err) => logs::warn("reset", format!("{err}，程序将直接退出")),
    }

    // 直接退：命令线程不能挂着等事件循环收尾，否则互斥量要等它超时才放开，新进程白等。
    // 托盘图标由系统回收，窗口状态本来也是这次要扔掉的东西。
    std::process::exit(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "saferoom-reset-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn apply_removes_config_and_profile_but_keeps_other_files() {
        let dir = scratch("apply");
        for (name, _, _) in config_bundle::ENTRIES {
            std::fs::write(dir.join(name), "{}").unwrap();
        }
        std::fs::write(dir.join("settings.json.bak"), "{}").unwrap();
        std::fs::create_dir_all(dir.join("webview").join("EBWebView")).unwrap();
        std::fs::write(dir.join("webview").join("EBWebView").join("Local State"), "x").unwrap();
        // 不是配置的东西一律不动：更新包、崩溃日志、导出的备份都在这个目录里
        std::fs::create_dir_all(dir.join("updates")).unwrap();
        std::fs::write(dir.join("updates").join("setup.exe"), "bin").unwrap();
        std::fs::create_dir_all(dir.join("logs")).unwrap();
        std::fs::write(dir.join("logs").join("crash-1.txt"), "boom").unwrap();

        request(&dir).unwrap();
        assert!(pending(&dir));

        let report = apply_if_pending(&dir).unwrap();
        assert!(report.failed.is_empty(), "{:?}", report.failed);
        assert!(!pending(&dir), "标记必须一起删掉，否则每次启动都会再清一遍");
        for (name, _, _) in config_bundle::ENTRIES {
            assert!(!dir.join(name).exists(), "{name} 应该被删掉");
        }
        assert!(!dir.join("settings.json.bak").exists());
        assert!(!dir.join("webview").exists());
        assert!(dir.join("updates").join("setup.exe").is_file());
        assert!(dir.join("logs").join("crash-1.txt").is_file());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn nothing_happens_without_the_marker() {
        let dir = scratch("noop");
        std::fs::write(dir.join("settings.json"), "{}").unwrap();
        assert!(apply_if_pending(&dir).is_none());
        assert!(dir.join("settings.json").is_file());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_items_are_not_reported_as_failures() {
        let dir = scratch("empty");
        request(&dir).unwrap();
        let report = apply_if_pending(&dir).unwrap();
        // 一份配置都还没有的机器上点初始化：只删掉标记本身，不算失败
        assert!(report.failed.is_empty());
        assert_eq!(report.removed, vec![MARKER.to_string()]);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
