//! 崩溃兜底：panic 时留下证据，而不是窗口一闪就没了。
//!
//! release 包用的是 `panic = "abort"`（见 Cargo.toml）：一旦有 `unwrap()` 命中，
//! 进程立刻终止，**不会**走 `catch_unwind`，也没有机会让界面弹提示。用户看到的
//! 是「程序自己关了」，开发者拿到的是「它闪退了」——双方都没有线索。
//!
//! 所以这里只做三件在 abort 之前还来得及的事：
//! 1. 调默认 hook（终端里照常打印，开发和调试时能直接看到）；
//! 2. 把 panic 内容、位置、backtrace 写进 `logs/crash-<毫秒>.txt`；
//! 3. 写一份摘要到 `logs/crash-latest.txt`，**下次启动**由前端读出来提示用户。
//!
//! 第 3 条是关键：崩溃瞬间界面往往已经没了，把提示留到下次启动才可靠。

use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use tauri::Emitter;

/// 崩溃报告保留份数：够看最近几次，又不会把配置目录撑大
const KEEP: usize = 10;
/// 摘要文件：下次启动读完就删，避免每次启动都提示
const PENDING: &str = "crash-latest.txt";
/// 前端查询「上次崩溃」用的命令名和事件名
pub const EVENT: &str = "app://crash";

static CONFIG_DIR: OnceLock<PathBuf> = OnceLock::new();
static APP: OnceLock<tauri::AppHandle> = OnceLock::new();
/// 启动时读到的「上次崩溃」摘要，等前端来取
static LAST: Mutex<Option<String>> = Mutex::new(None);

/// 在 setup 里调用：装上 panic hook，并把上次未读的崩溃报告取出来。
pub fn install(app: tauri::AppHandle, config_dir: PathBuf) {
    let _ = APP.set(app);
    let _ = CONFIG_DIR.set(config_dir.clone());
    // 上次的崩溃摘要：读出来之后把文件删掉，同一次崩溃只提示一次
    let pending = config_dir.join("logs").join(PENDING);
    if let Ok(text) = std::fs::read_to_string(&pending) {
        if let Ok(mut slot) = LAST.lock() {
            *slot = Some(text);
        }
        let _ = std::fs::remove_file(&pending);
    }

    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        // 先让默认 hook 输出到 stderr（有控制台时开发同学直接能看到）
        default_hook(info);
        // hook 里再 panic 就是直接 abort，所以每一步都不能 unwrap
        record(info);
    }));
}

/// 取走「上次崩溃」的摘要（前端启动后调用一次）。
pub fn take_last() -> Option<String> {
    LAST.lock().ok().and_then(|mut slot| slot.take())
}

/// 把 panic 现场写成文件。**这个函数里不能有任何会 panic 的操作。**
fn record(info: &std::panic::PanicHookInfo<'_>) {
    let payload = info.payload();
    let message = if let Some(text) = payload.downcast_ref::<&str>() {
        (*text).to_string()
    } else if let Some(text) = payload.downcast_ref::<String>() {
        text.clone()
    } else {
        "（panic 内容不是字符串）".to_string()
    };
    let location = info
        .location()
        .map(|loc| format!("{}:{}:{}", loc.file(), loc.line(), loc.column()))
        .unwrap_or_else(|| "（没有位置信息）".to_string());
    let thread = std::thread::current()
        .name()
        .unwrap_or("<未命名线程>")
        .to_string();
    let at = stamp();
    // 摘要给「下次启动」用：短，能一眼看懂是哪里崩的
    let summary = format!("{at} · {location}\n{message}");

    // 完整报告（含 backtrace）：`RUST_BACKTRACE=1` 时符号才展开，否则只有地址，
    // 但地址配合 exe 也能查，比什么都没有强。
    let backtrace = std::backtrace::Backtrace::force_capture().to_string();
    let body = format!(
        "时间：{at}\n线程：{thread}\n位置：{location}\n内容：{message}\n\n--- backtrace ---\n{backtrace}\n"
    );

    if let Some(dir) = CONFIG_DIR.get() {
        let logs = dir.join("logs");
        if std::fs::create_dir_all(&logs).is_ok() {
            let _ = std::fs::write(logs.join(format!("crash-{}.txt", now_ms())), &body);
            // 摘要单独一份：它是「下次启动要读的那张便条」
            let _ = std::fs::write(logs.join(PENDING), &summary);
            prune(&logs);
        }
    }

    // 记一条 error（`logs` 内部对 warn/error 是常开的）。锁中毒时 push 会自己返回，
    // 不会再 panic，可以放心调用。
    crate::logs::error("app", format!("程序崩溃：{message}（{location}）"));

    // 界面如果还活着，顺手推一条；abort 路径上多半收不到，靠下次启动兜底。
    if let Some(app) = APP.get() {
        let _ = app.emit(
            EVENT,
            serde_json::json!({ "message": message, "location": location }),
        );
    }
}

/// 只留最近 [`KEEP`] 份报告：文件名里的毫秒数就是排序依据。
fn prune(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut reports: Vec<(u128, PathBuf)> = entries
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            let name = path.file_name()?.to_str()?;
            let stamp = name.strip_prefix("crash-")?.strip_suffix(".txt")?;
            // `crash-latest.txt` 的中间段不是数字，会被 parse 挡掉
            Some((stamp.parse::<u128>().ok()?, path))
        })
        .collect();
    if reports.len() <= KEEP {
        return;
    }
    reports.sort_by_key(|(stamp, _)| *stamp);
    for (_, path) in reports.drain(..reports.len() - KEEP) {
        let _ = std::fs::remove_file(path);
    }
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// 本地时间 `2026-12-05 00:20:31`。用 Win32 而不是自己算时区偏移。
#[cfg(windows)]
fn stamp() -> String {
    use windows::Win32::System::SystemInformation::GetLocalTime;

    // SAFETY: 只读系统时间，无参数、无所有权
    let st = unsafe { GetLocalTime() };
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
        st.wYear, st.wMonth, st.wDay, st.wHour, st.wMinute, st.wSecond
    )
}

#[cfg(not(windows))]
fn stamp() -> String {
    format!("{} ms since epoch", now_ms())
}
