//! 主程序这一侧的「软链接子程序」通道。
//!
//! 子程序（`SafeRoomLink`，源码见 `src/bin/link.rs`）只会建符号链接，输入输出
//! 都是一行行 JSON：我们把请求写到它的 stdin，它每建好一个就往 stdout 打一行进度。
//! 这样主程序既能显示进度，又不必为了建链接整体提权。

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::error::{AppError, AppResult};

#[cfg(windows)]
const HELPER_NAME: &str = "SafeRoomLink.exe";
#[cfg(not(windows))]
const HELPER_NAME: &str = "SafeRoomLink";

/// Windows 下别让子程序弹控制台黑框
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// 子程序应该和主程序放在同一个目录（cargo 编译出来就是并排的，打包时也放一起）
pub fn helper_path() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let candidate = exe.parent()?.join(HELPER_NAME);
    candidate.exists().then_some(candidate)
}

/// 批量建符号链接的结果。
///
/// 子程序里某一条失败不影响其余，所以这里要能区分「整体请求非法」（Err）和
/// 「部分条目失败」（Ok 里带 failed 列表）—— 后者由主程序逐条回退复制。
#[derive(Debug, Clone, Default)]
pub struct SymlinkOutcome {
    /// 建成的条数
    pub done: usize,
    /// 失败条目的下标（对应传入 pairs 的顺序）与原因
    pub failed: Vec<(usize, String)>,
}

/// 批量建符号链接；每完成一条回调一次（done, total)。
///
/// 只传一个元素也能用，但批量才是它的意义所在：一次进程启动比逐条拉起便宜得多，
/// 进度也更有意义。
pub fn symlink_batch(
    addons: &Path,
    pairs: &[(PathBuf, PathBuf)],
    on_progress: &mut dyn FnMut(usize, usize),
) -> AppResult<SymlinkOutcome> {
    if pairs.is_empty() {
        return Ok(SymlinkOutcome::default());
    }
    let helper = helper_path().ok_or_else(|| {
        AppError::other("软链接子程序缺失：程序目录里找不到 SafeRoomLink，请重新安装或改用复制")
    })?;

    let items: Vec<serde_json::Value> = pairs
        .iter()
        .map(|(src, dst)| {
            serde_json::json!({
                "src": src.to_string_lossy(),
                "dst": dst.to_string_lossy(),
            })
        })
        .collect();
    // 协议版本 / op 都写死在这里：主程序没有「让子程序干别的」的能力
    let request = serde_json::json!({
        "version": 1,
        "op": "symlink",
        "addons": addons.to_string_lossy(),
        "items": items,
    })
    .to_string();

    let mut command = Command::new(&helper);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|err| AppError::other(format!("启动软链接子程序失败：{err}")))?;

    if let Some(mut stdin) = child.stdin.take() {
        stdin
            .write_all(request.as_bytes())
            .and_then(|_| stdin.flush())
            .map_err(|err| AppError::other(format!("把请求交给子程序失败：{err}")))?;
        // 关掉 stdin：子程序读到 EOF 才开始干活
    }

    let mut outcome = SymlinkOutcome::default();
    let mut failure: Option<String> = None;
    if let Some(stdout) = child.stdout.take() {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            let Ok(value) = serde_json::from_str::<serde_json::Value>(&line) else {
                continue;
            };
            match value.get("type").and_then(|v| v.as_str()) {
                Some("ok") => {
                    let done = value.get("done").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
                    let total = value.get("total").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
                    on_progress(done, total);
                }
                // 单条失败：记下下标，主程序回头自己回退复制
                Some("item-error") => {
                    let index = value.get("index").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
                    let message = value
                        .get("message")
                        .and_then(|v| v.as_str())
                        .unwrap_or("链接失败")
                        .to_string();
                    outcome.failed.push((index, message));
                }
                // 汇总：整体完成
                Some("done") => {
                    outcome.done = value.get("done").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
                    let failed = value.get("failed").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
                    if failed > 0 && outcome.failed.is_empty() {
                        // 汇总说有失败却没拿到明细：当成整体失败处理
                        failure = Some(format!("{failed} 条链接失败"));
                    }
                }
                Some("error") => {
                    failure = value
                        .get("message")
                        .and_then(|v| v.as_str())
                        .map(|s| s.to_string());
                }
                _ => {}
            }
        }
    }

    let status = child.wait().map_err(|err| AppError::other(format!("等待子程序失败：{err}")))?;
    if status.success() {
        return Ok(outcome);
    }
    // 退出码非 0：有条目失败（明细已经在 item-error 里收好了），
    // 或者请求整体非法（那时才看 stderr）
    if failure.is_none() && !outcome.failed.is_empty() {
        return Ok(outcome);
    }
    if failure.is_none() {
        let mut detail = String::new();
        if let Some(mut stderr) = child.stderr.take() {
            use std::io::Read;
            let _ = stderr.read_to_string(&mut detail);
        }
        failure = Some(if detail.trim().is_empty() {
            format!("子程序退出码 {}", status.code().unwrap_or(-1))
        } else {
            detail.trim().to_string()
        });
    }
    Err(AppError::other(
        failure.unwrap_or_else(|| "软链接子程序失败".to_string()),
    ))
}
