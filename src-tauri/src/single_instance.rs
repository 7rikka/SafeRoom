//! 单实例闸口：同一用户会话里只允许一个 SafeRoom 主窗口。
//!
//! `deeplink.rs` 的回环转发只挡住了「从浏览器带链接进来」这一种启动方式；
//! 从资源管理器双击 exe、从终端启动、重复点快捷方式都不会带参数，
//! 于是照样能开出好几个窗口、几套下载队列。这里用 Windows 命名互斥量
//! 在进程最早期就把它们挡住，然后走回环让老实例把窗口叫到前台。

/// 拿到单实例资格返回 `true`；已有实例在跑返回 `false`。
///
/// 互斥量用 `Local\` 前缀：每个登录会话各算一份，不需要管理员权限，
/// 也不会把别的用户的实例误判成自己。句柄故意不关，随进程一起退出。
pub fn acquire() -> bool {
    // 调试期偶尔需要并排开两个实例对照，留个显式开关；正常启动不会设它。
    if std::env::var_os("SAFEROOM_ALLOW_MULTI").is_some() {
        return true;
    }
    #[cfg(windows)]
    {
        use windows::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS};
        use windows::Win32::System::Threading::CreateMutexW;
        use windows::core::PCWSTR;

        let name: Vec<u16> = "Local\\SafeRoom_SingleInstance_9c2e1f7a\0"
            .encode_utf16()
            .collect();
        // SAFETY: name 是带结尾 0 的 UTF-16 常量，属性指针为 None 合法。
        let result = unsafe { CreateMutexW(None, false, PCWSTR(name.as_ptr())) };
        match result {
            Ok(handle) => {
                // SAFETY: CreateMutexW 刚返回，last-error 对应的就是这一次调用。
                if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
                    false
                } else {
                    // HANDLE 只是裸句柄的 Copy 包装，没有 Drop：不调 CloseHandle，
                    // 它就一直开着直到进程退出，互斥量也就一直有效。
                    let _ = handle;
                    true
                }
            }
            // 拿不到互斥量时别把自己也挡在门外：宁可多开，也不能开不起来。
            Err(_) => true,
        }
    }
    #[cfg(not(windows))]
    {
        true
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
