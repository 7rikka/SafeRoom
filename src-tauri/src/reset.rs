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
//!
//! 但「删干净」本身也有讲究，两条都是实测撞出来的：
//!
//! - **profile 不原地删，先改名**。改名成功等价于「没有进程还开着里面的文件」
//!   （Windows 上目录里有打开的文件时改名会直接拒绝），所以改名才是那个可靠的探测；
//!   而递归删除几百 MB 的 profile 要好几秒，必须扔到后台——它曾经是整个重启最慢的一段。
//! - **删不掉的项要留证据**。以前不管成功失败都把标记删了，于是「初始化好像没生效」：
//!   磁盘上留着旧配置，跑着的进程却是默认值，关掉再打开旧配置又回来了，还查不到原因。

use std::path::Path;

use crate::config_bundle;
use crate::error::AppResult;
use crate::logs;

/// 重启时带给新进程的暗号。单实例闸口看到它就知道该「等旧进程退出」而不是
/// 「把参数转发过去然后自己退出」（定义在 [`crate::single_instance`]，两边共用一份）。
use crate::single_instance::RELAUNCH_ENV;

/// 待清理标记（放在配置目录里）。文件内容是「已经试到第几次」，空/坏内容当第一次。
pub const MARKER: &str = "reset.pending";

/// 只重置 WebView2 profile 的标记：界面白屏自救用，不动配置 JSON。
const PROFILE_MARKER: &str = "webview.pending";

/// 上一轮没删掉的清单。留着让下次启动提示用户，别让失败只活在日志里。
pub const FAILED: &str = "reset.failed";

/// 同一份标记最多试几轮。杀软的实时扫描能锁住文件十几秒，但连试三轮还删不掉，
/// 再试下去只会让每次启动都卡一下，不如停下来把问题摆到用户面前。
const MAX_ATTEMPTS: u32 = 3;

/// WebView2 的用户数据目录名，和 `portable::prepare` 里保持一致。
const WEBVIEW_DIR: &str = "webview";

/// 要扔掉的 profile 改名成这个前缀（后面接时间戳）。
///
/// 用「改名」而不是「删除」的理由见文件开头；加时间戳是为了不和上一轮留下的同名。
const TRASH_PREFIX: &str = "webview.old";

/// 删 profile 的重试节奏：每步等这么久，最多等这么多步。
///
/// 旧进程的 `msedgewebview2.exe` 是**独立进程**，比主进程晚几百毫秒才把目录句柄放开，
/// 而新进程这时已经在清场了。改名会在「文件还开着」上失败，随后 WebView2 起来就报
/// `0x80080005 服务器运行失败`（实测过：一个残留句柄就能把重启后的程序直接打死）。
/// 所以这里以「能改名」为准，不按固定时间等——能改就立刻走，不能改就再等一步。
///
/// 初始化重启给的时间窗更长：那条路径上确定有一个正在退出的旧进程，
/// 而普通启动（比如白屏自救后的重启）通常早就放开了，多等没有意义。
const PROFILE_RETRY: std::time::Duration = std::time::Duration::from_millis(250);
const PROFILE_TRIES: usize = 16;
const PROFILE_TRIES_RELAUNCH: usize = 40;

/// 单个配置文件的重试节奏：杀软扫描那种锁通常几十毫秒就放开了，等 3 次足够，
/// 再长就变成「启动被一堆删不掉的文件拖住」。
const FILE_RETRY: std::time::Duration = std::time::Duration::from_millis(100);
const FILE_TRIES: usize = 3;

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

/// 排队「只扔掉 WebView2 profile」：界面白屏自救用。
pub fn request_profile_reset(dir: &Path) -> AppResult<()> {
    std::fs::create_dir_all(dir)?;
    std::fs::write(dir.join(PROFILE_MARKER), b"1")?;
    Ok(())
}

pub fn profile_reset_pending(dir: &Path) -> bool {
    dir.join(PROFILE_MARKER).is_file()
}

/// 扔掉 profile，其余一律不动。窗口还没起来时调（见 [`apply_if_pending`] 的说明）。
pub fn apply_profile_reset(dir: &Path) {
    let mut report = Report::default();
    remove_profile(dir, WEBVIEW_DIR, &mut report);
    let _ = std::fs::remove_file(dir.join(PROFILE_MARKER));
    if report.failed.is_empty() {
        logs::warn(
            "reset",
            "界面白屏自救：WebView2 profile 已扔掉，本次会用一份全新的",
        );
    } else {
        logs::warn(
            "reset",
            format!(
                "界面白屏自救：profile 没扔掉（{}），这次可能还会白屏",
                report.failed.join("；")
            ),
        );
    }
}

/// 上一轮初始化没删掉的清单；没有就返回 `None`。
///
/// 前端在启动握手时取走它并提示用户——存在这个文件就说明「磁盘上还留着旧配置」，
/// 而这次进程跑的是默认值，两边不一致正是最难自查的状态。
pub fn failure(dir: &Path) -> Option<String> {
    let text = std::fs::read_to_string(dir.join(FAILED)).ok()?;
    let text = text.trim().to_string();
    (!text.is_empty()).then_some(text)
}

/// 读一次就抹掉：提示只欠一句，不该每次开机都念一遍。
///
/// 真没解决的话，下一轮 [`apply`] 会把清单重新写出来（标记还在的话），
/// 于是「还是一开机就提示」——那正是它该有的表现。到上限放弃之后，
/// 标记没了、清单也不会再写，这条提示就只说一次。
pub fn take_failure(dir: &Path) -> Option<String> {
    let text = failure(dir)?;
    let _ = std::fs::remove_file(dir.join(FAILED));
    Some(text)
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
    let attempts = read_attempts(dir);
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

    if report.failed.is_empty() {
        // 标记最后删：前面有一步失败（多半是文件被占用），下次启动还能再来一遍
        remove_file(dir, MARKER, &mut report);
        // 有没有上一轮遗留的失败清单，到这一步都不作数了
        let _ = std::fs::remove_file(dir.join(FAILED));
        logs::info("reset", format!("初始化完成：删掉 {}", report.summary()));
    } else if attempts >= MAX_ATTEMPTS {
        // 连试到上限还是删不掉：停下来，把清单留给用户看，别再每次启动都卡一遍
        remove_file(dir, MARKER, &mut report);
        write_failure(dir, &report, attempts);
        logs::warn(
            "reset",
            format!(
                "初始化失败：试了 {attempts} 轮仍有 {} 项没删掉（{}），不再重试",
                report.failed.len(),
                report.failed.join("；")
            ),
        );
    } else {
        // 留着标记让下次启动接着清。这里不写 `removed`：标记还在，就不算删掉
        let _ = std::fs::write(dir.join(MARKER), (attempts + 1).to_string());
        write_failure(dir, &report, attempts);
        logs::warn(
            "reset",
            format!(
                "初始化没删干净：{} 项失败（{}），下次启动会重试（第 {}/{MAX_ATTEMPTS} 轮）",
                report.failed.len(),
                report.failed.join("；"),
                attempts
            ),
        );
    }
    report
}

/// 标记里记着「这是第几轮」。读不懂（空文件、被别的东西写过）就当第一轮。
fn read_attempts(dir: &Path) -> u32 {
    std::fs::read_to_string(dir.join(MARKER))
        .ok()
        .and_then(|s| s.trim().parse::<u32>().ok())
        .filter(|n| (1..=MAX_ATTEMPTS).contains(n))
        .unwrap_or(1)
}

/// 把「没删掉的项」写成给人看的清单，第一行是摘要。
fn write_failure(dir: &Path, report: &Report, attempts: u32) {
    let mut text = format!(
        "{} 项没删掉（第 {attempts}/{MAX_ATTEMPTS} 轮）\n",
        report.failed.len()
    );
    for line in &report.failed {
        text.push_str(line);
        text.push('\n');
    }
    let _ = std::fs::write(dir.join(FAILED), text);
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

/// 删单个文件。失败重试几次再记失败。
///
/// 这里的失败几乎只有一个原因：杀软正在扫这个文件、或者另一个进程刚打开它。
/// 那种锁通常几十毫秒就放开了，所以重试比直接报失败有用得多——而报上去的失败会
/// 让整个初始化「不算数」（标记留着、下次启动再来一遍），代价比多等 300ms 大。
fn remove_file(dir: &Path, name: &str, report: &mut Report) {
    let path = dir.join(name);
    if !path.is_file() {
        return;
    }
    let mut last = String::new();
    for attempt in 0..FILE_TRIES {
        match std::fs::remove_file(&path) {
            Ok(()) => {
                report.removed.push(name.to_string());
                return;
            }
            // 第一次就撞上「文件不存在」：上一轮已经删掉了，按成功算
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                report.removed.push(name.to_string());
                return;
            }
            Err(err) => last = err.to_string(),
        }
        if attempt + 1 < FILE_TRIES {
            std::thread::sleep(FILE_RETRY);
        }
    }
    report.failed.push(format!("{name}：{last}"));
}

/// 删 profile 目录：**先改名，再后台删**（原因见 [`TRASH_PREFIX`] 的说明）。
///
/// 改名是整个流程里唯一可靠的「没人在用」探测：目录里只要有任何一个文件被打开，
/// Windows 就会拒绝改名。所以这里以「能改成功」为准，改成就立刻往下走，一毫秒不等。
///
/// 改完名就把它扔到后台线程去递归删除：几百 MB 的 profile 删起来要好几秒，
/// 而用户此刻正盯着「程序还没出来」的空白桌面——这段时间一秒都不该占。
/// 后台删失败也不要紧，下一次启动 [`sweep_trash`] 会接着删。
fn remove_profile(dir: &Path, name: &str, report: &mut Report) {
    let path = dir.join(name);
    if !path.is_dir() {
        // 没有 profile（第一次打开、或者上一轮已经扔掉了）：不是失败
        sweep_trash(dir);
        return;
    }
    // 上一轮后台删除没跑完的，先顺手接着删
    sweep_trash(dir);

    let trash = dir.join(trash_name());
    let tries = if crate::single_instance::is_relaunch() {
        PROFILE_TRIES_RELAUNCH
    } else {
        PROFILE_TRIES
    };
    let mut last = String::new();
    for attempt in 0..tries {
        match std::fs::rename(&path, &trash) {
            Ok(()) => {
                report.removed.push(format!("{name}/"));
                let trash = trash.clone();
                std::thread::spawn(move || {
                    let _ = std::fs::remove_dir_all(&trash);
                });
                return;
            }
            Err(err) => last = err.to_string(),
        }
        if attempt + 1 < tries {
            std::thread::sleep(PROFILE_RETRY);
        }
    }
    report.failed.push(format!("{name}/：{last}"));
}

/// 这一轮扔 profile 时用的暂存目录名：`webview.old<毫秒>`。
///
/// 带时间戳是为了不和上一轮留下的同名目录撞车（目标已存在时 `rename` 也会失败，
/// 那就成了「因为上一轮没删完，这一轮反而永远改不了名」）。
fn trash_name() -> String {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    format!("{TRASH_PREFIX}{stamp}")
}

/// 把之前扔掉的 profile 目录接着删掉（后台，不阻塞）。
fn sweep_trash(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        if !entry.file_name().to_string_lossy().starts_with(TRASH_PREFIX) {
            continue;
        }
        std::thread::spawn(move || {
            let _ = std::fs::remove_dir_all(&path);
        });
    }
}

/// 起一个新进程。
///
/// 教训：**别加 `DETACHED_PROCESS` 之类的创建标志**。这个程序是 GUI 子系统，
/// 本来就没有控制台，那些标志是多余的；而带标志起出来的进程在实测里 50 毫秒内
/// 就以 5（ACCESS_DENIED）退掉，连 `main` 都进不去——点一次「初始化」程序就此消失。
/// 什么都不带，交给系统默认行为，反而稳。
fn spawn_detached(exe: &std::path::Path) -> Result<std::process::Child, String> {
    std::process::Command::new(exe)
        .spawn()
        .map_err(|err| format!("启动新进程失败：{err}"))
}
/// 重启到刚刚清干净的那个状态。
///
/// 不用 `AppHandle::restart`，因为这件事有两处它管不了：
///
/// 1. **别给新进程加创建标志**：曾经按「要脱离本进程」的思路用 `DETACHED_PROCESS`
///    起，结果它在 50 毫秒内就以 5（ACCESS_DENIED）退掉，连 `main` 都进不去。
///    这个程序是 GUI 子系统，本来没有控制台，带标志纯属多余，去掉反而稳。
/// 2. **旧进程不能立刻消失**：实测「spawn 返回成功、父进程随即 exit」时，新进程连 `main`
///    都进不去（spawn 报的 pid 存在过，但没留下任何日志，退出码也拿不到）。所以这里
///    要等它活过最初几百毫秒，站稳了再退。
///
/// 顺序是「先起新的，再退旧的」：新进程会在单实例闸口上等这把互斥量被放开，
/// 先起它不会抢跑；反过来先退就没人拉起了。
///
/// 自己怎么退很关键：**走正常退出，不能用 `process::exit`**。
/// 硬退会把 WebView2 的独立进程丢成孤儿，它们攥着 profile 目录不放，于是新进程
/// 那边会连删十几次都删不掉（实测卡 9 秒），删完 WebView2 又起不来，报
/// `0x80080005 服务器运行失败`，点一次初始化程序就再也不出来了。
/// 正常退出会让 webview 先销毁、子进程跟着消失，新进程再动手就是空目录。
pub fn relaunch<R: tauri::Runtime>(app: &tauri::AppHandle<R>, dir: &Path) -> Result<(), String> {
    // 必须在 spawn 之前设：新进程继承的是这一刻的环境
    std::env::set_var(RELAUNCH_ENV, "1");
    crate::trace(&format!(
        "relaunch 开始：env={:?} exe={:?}",
        std::env::var(RELAUNCH_ENV),
        std::env::current_exe().map(|p| p.display().to_string())
    ));

    let mut child = match std::env::current_exe()
        .map_err(|err| format!("取不到当前 exe：{err}"))
        .and_then(|exe| spawn_detached(&exe))
    {
        Ok(child) => child,
        Err(err) => {
            std::env::remove_var(RELAUNCH_ENV);
            return Err(format!("{err}，已取消本次初始化"));
        }
    };
    crate::trace(&format!("spawn 结果：pid={}", child.id()));

    // 看着它活过最初这几百毫秒：这段时间它要把运行库、配置目录都过一遍，
    // 过了这一关，我们在不在都不影响它。
    //
    // 这一步不能省，更不能「起完就退」：新进程起不来时，它是唯一还在场的人。
    // 真起不来就把标记撤掉、把错报给界面——最坏的结果是初始化没做成，
    // 绝不能是「点了初始化，程序从此消失，配置还留着一个待清理标记」。
    let mut died = None;
    for _ in 0..12 {
        match child.try_wait() {
            Ok(Some(status)) => {
                died = Some(status);
                break;
            }
            Ok(None) => std::thread::sleep(std::time::Duration::from_millis(50)),
            Err(_) => break,
        }
    }

    if let Some(status) = died {
        crate::trace(&format!("子进程立刻退出：{status:?}"));
        std::env::remove_var(RELAUNCH_ENV);
        let _ = std::fs::remove_file(dir.join(MARKER));
        return Err(format!(
            "新进程没能起来（退出码 {}）。配置没有被改动，可以稍后再试。",
            status.code().map(|c| c.to_string()).unwrap_or_else(|| "未知".into())
        ));
    }

    crate::trace("子进程站稳了");
    logs::info("reset", "已拉起新进程，本进程退出");
    // 正常退出：让 run loop 把窗口和 webview 都收掉，WebView2 的独立进程随之结束，
    // 互斥量也才真正放开——新进程正是在那一刻之后才开始删 profile。
    // 放在另一个线程里退：命令线程得先返回，否则前端会一直停在「重启中」。
    let handle = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(120));
        handle.exit(0);
    });
    Ok(())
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

    /// 独占打开一个文件（拒绝任何共享）：Windows 上这会让 `DeleteFileW` 报共享冲突，
    /// 正好拿来模拟「初始化时文件删不掉」。返回的句柄活着期间那把锁一直在。
    ///
    /// 只用文件属性「只读」是**不够**的：新版 std 走的是 POSIX 删除语义，只读照样删得掉，
    /// 测试会变成一条永远通过的假断言（第一版就是这么写错的）。
    #[cfg(windows)]
    fn hold_exclusive(path: &std::path::Path) -> std::fs::File {
        use std::os::windows::fs::OpenOptionsExt;
        std::fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(path)
            .unwrap()
    }

    #[test]
    #[cfg(windows)]
    fn failed_items_keep_the_marker_and_get_recorded() {
        let dir = scratch("locked");
        let path = dir.join("settings.json");
        std::fs::write(&path, "{}").unwrap();
        let hold = hold_exclusive(&path);
        request(&dir).unwrap();

        let report = apply_if_pending(&dir).unwrap();
        assert_eq!(report.failed.len(), 1, "{:?}", report.failed);
        // 标记留着：下次启动接着清，而不是「假装清过了」
        assert!(pending(&dir), "删不掉时不能把标记一起删掉");
        let marker = std::fs::read_to_string(dir.join(MARKER)).unwrap();
        assert_eq!(marker.trim(), "2", "标记要记成下一轮");
        // 失败清单要落盘，前端启动时会读到它
        let failure = failure(&dir).expect("失败清单必须留下");
        assert!(failure.contains("settings.json"), "{failure}");
        // 配置本体确实还在（这正是用户看到「初始化好像没生效」的原因）
        assert!(path.is_file());

        drop(hold);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    #[cfg(windows)]
    fn success_after_a_failed_round_clears_everything() {
        let dir = scratch("retry");
        let path = dir.join("settings.json");
        std::fs::write(&path, "{}").unwrap();
        let hold = hold_exclusive(&path);
        request(&dir).unwrap();
        assert_eq!(apply_if_pending(&dir).unwrap().failed.len(), 1);
        assert!(failure(&dir).is_some());

        // 锁放开了，下一次开机应该收拾干净
        drop(hold);
        let report = apply_if_pending(&dir).unwrap();
        assert!(report.failed.is_empty(), "{:?}", report.failed);
        assert!(!pending(&dir));
        assert!(failure(&dir).is_none(), "成功之后失败清单要一起清掉");
        assert!(!path.exists());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    #[cfg(windows)]
    fn gives_up_after_the_attempt_cap() {
        let dir = scratch("cap");
        let path = dir.join("settings.json");
        std::fs::write(&path, "{}").unwrap();
        let hold = hold_exclusive(&path);
        // 已经从第一轮一路失败到现在：这一轮是最后一轮
        std::fs::write(dir.join(MARKER), MAX_ATTEMPTS.to_string()).unwrap();

        let report = apply_if_pending(&dir).unwrap();
        assert_eq!(report.failed.len(), 1);
        // 到顶了就放弃重试（否则每次开机都要卡半分钟去撞一个永远撞不开的锁），
        // 但清单要留着，让用户知道问题还在
        assert!(!pending(&dir), "到上限后不能再挂标记");
        assert!(failure(&dir).is_some());

        drop(hold);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn profile_is_quarantined_instead_of_deleted_in_place() {
        let dir = scratch("trash");
        let profile = dir.join("webview");
        std::fs::create_dir_all(profile.join("EBWebView")).unwrap();
        std::fs::write(profile.join("EBWebView").join("Local State"), "x").unwrap();

        let mut report = Report::default();
        remove_profile(&dir, WEBVIEW_DIR, &mut report);
        assert!(report.failed.is_empty(), "{:?}", report.failed);
        // 「webview」这个名字必须当场腾出来：WebView2 会去建一份全新的
        assert!(!profile.exists(), "profile 必须立刻从原路径消失");
        // 递归删除在后台跑，这里只确认它被改名晾到一边（可能已经删完，两种都算对）
        let _ = &report;
    }
}
