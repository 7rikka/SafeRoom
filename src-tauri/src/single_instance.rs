//! 单实例闸口：同一用户会话里只允许一个 SafeRoom 主窗口。
//!
//! `deeplink.rs` 的回环转发只挡住了「从浏览器带链接进来」这一种启动方式；
//! 从资源管理器双击 exe、从终端启动、重复点快捷方式都不会带参数，
//! 于是照样能开出好几个窗口、几套下载队列。这里用 Windows 命名互斥量
//! 在进程最早期就把它们挡住，然后走回环让老实例把窗口叫到前台。

/// 命名互斥量的名字。`Local\` 前缀：每个登录会话各算一份，不需要管理员权限，
/// 也不会把别的用户的实例误判成自己。
#[cfg(windows)]
const MUTEX_NAME: &str = "Local\\SafeRoom_SingleInstance_9c2e1f7a";

/// 「初始化」重启带来的暗号（见 `reset` 模块）。
pub(crate) const RELAUNCH_ENV: &str = "SAFEROOM_RESET_RELAUNCH";

/// 本进程是不是「初始化重启」拉起来的那一个。
///
/// 暗号在 [`acquire`] 成功之后就删掉了（见那里的说明），后面再想问就只能靠这个。
/// 问它的是 `reset`：那条路径上确定有一个正在退出的旧进程，profile 的重试窗口要给得更宽。
static RELAUNCH: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub(crate) fn is_relaunch() -> bool {
    RELAUNCH.load(std::sync::atomic::Ordering::Relaxed)
}

/// 等旧进程退出的上限。正常退出是毫秒级，十几秒还没走说明它卡住了；
/// 这时候宁可多开一个实例，也不能把程序卡在启动前一动不动。
#[cfg(windows)]
const WAIT_LIMIT: std::time::Duration = std::time::Duration::from_secs(15);
#[cfg(windows)]
const WAIT_STEP: std::time::Duration = std::time::Duration::from_millis(100);

/// 拿到单实例资格返回 `true`；已有实例在跑返回 `false`。
///
/// 例外是「初始化」之后的重启：那一份进程是**替换**旧进程的，此刻旧进程正在退出，
/// 拿不到锁只是还没退干净。这种情况下等它退出，而不是像普通第二次启动那样
/// 转发完参数就自杀——不然点一次初始化，程序会直接消失。
pub fn acquire() -> bool {
    // 调试期偶尔需要并排开两个实例对照，留个显式开关；正常启动不会设它。
    if std::env::var_os("SAFEROOM_ALLOW_MULTI").is_some() {
        return true;
    }
    let waiting = std::env::var_os(RELAUNCH_ENV).is_some();
    #[cfg(windows)]
    let ok = wait_or_take(waiting);
    #[cfg(not(windows))]
    let ok = {
        let _ = waiting;
        true
    };
    // 暗号只用一次：留着它，下次用户手动双击 exe 也会走「等」的分支，
    // 本该立刻转发的二次启动会白等十几秒
    if ok && waiting {
        RELAUNCH.store(true, std::sync::atomic::Ordering::Relaxed);
        std::env::remove_var(RELAUNCH_ENV);
    }
    ok
}

#[cfg(windows)]
fn wait_or_take(waiting: bool) -> bool {
    let started = std::time::Instant::now();
    loop {
        match create_mutex() {
            // 拿到手：互斥量归本进程
            Ok(true) => return true,
            Ok(false) => {
                if !waiting {
                    return false;
                }
                if started.elapsed() >= WAIT_LIMIT {
                    crate::logs::warn(
                        "app",
                        "初始化重启：旧进程 15 秒还没退出，直接起了新实例".to_string(),
                    );
                    return true;
                }
                std::thread::sleep(WAIT_STEP);
            }
            // 拿不到互斥量时别把自己也挡在门外：宁可多开，也不能开不起来。
            Err(()) => return true,
        }
    }
}

/// 建一次命名互斥量。`Ok(true)` 表示这次新建成（本进程有资格），
/// `Ok(false)` 表示已经有主，`Err(())` 表示连调用都失败了。
#[cfg(windows)]
fn create_mutex() -> Result<bool, ()> {
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS};
    use windows::Win32::System::Threading::CreateMutexW;

    let name: Vec<u16> = MUTEX_NAME.encode_utf16().chain(std::iter::once(0)).collect();
    // SAFETY: name 是带结尾 0 的 UTF-16 缓冲区，属性指针为 None 合法。
    let result = unsafe { CreateMutexW(None, false, PCWSTR(name.as_ptr())) };
    match result {
        Ok(handle) => {
            // SAFETY: CreateMutexW 刚返回，last-error 对应的就是这一次调用。
            let existed = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
            if existed {
                // 没抢到的这个句柄必须关掉：留着的话它会把互斥量续命到本进程退出，
                // 「等旧进程退出」就变成了「等自己退出」，等到超时为止。
                // SAFETY: handle 是刚刚成功创建的有效句柄。
                let _ = unsafe { CloseHandle(handle) };
            }
            // 抢到的那个故意不关（见文件开头的说明）：HANDLE 只是裸句柄的 Copy 包装，
            // 没有 Drop，不调 CloseHandle 就会一直开着直到进程退出，互斥量也就一直有效。
            Ok(!existed)
        }
        Err(_) => Err(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn acquire_is_idempotent_within_one_process() {
        // 同一个进程里互斥量已经有主，第二次必须被拒。
        // 若测试进程恰好设了手动多开开关，跳过这条断言。
        if std::env::var_os("SAFEROOM_ALLOW_MULTI").is_some() {
            return;
        }
        assert!(acquire());
        assert!(!acquire());
    }
}
