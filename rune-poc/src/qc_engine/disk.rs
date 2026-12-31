//! 目标盘剩余空间。
//!
//! 下载前先看一眼够不够：L4D2 的整合包动辄十几 GB，下到 90% 才发现盘满，用户得到的是
//! 一个「下载失败」加满盘半成品（`.part` 占着空间、还得手动清）。提前拦一次，错误信息
//! 就能直接说「需要多少、还剩多少」。
//!
//! 拿不到就返回 `None`：这只是个附加检查，不能因为查不到空间把正常下载挡死。

use std::path::Path;

/// `path` 所在卷的可用字节数。Windows 走 `GetDiskFreeSpaceExW`；
/// 其它平台暂不支持（返回 `None`，检查自动跳过）。
#[cfg(windows)]
pub fn free_space(path: &Path) -> Option<u64> {
    use std::os::windows::ffi::OsStrExt;
    extern "system" {
        fn GetDiskFreeSpaceExW(
            lp_directory_name: *const u16,
            lp_free_bytes_available_to_caller: *mut u64,
            lp_total_number_of_bytes: *mut u64,
            lp_total_number_of_free_bytes: *mut u64,
        ) -> i32;
    }

    // GetDiskFreeSpaceExW 只认目录；传文件时退到它的父目录
    let mut probe = path.to_path_buf();
    if probe.is_file() {
        probe.pop();
    }
    // 目录还不存在（库刚建）时逐级往上找，直到有个真实存在的目录
    while !probe.exists() {
        if !probe.pop() {
            return None;
        }
    }

    let mut wide: Vec<u16> = probe.as_os_str().encode_wide().collect();
    wide.push(0);
    let mut available = 0u64;
    let ok = unsafe {
        GetDiskFreeSpaceExW(
            wide.as_ptr(),
            &mut available,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    (ok != 0).then_some(available)
}

#[cfg(not(windows))]
pub fn free_space(_path: &Path) -> Option<u64> {
    None
}

/// 人读的字节数（1024 进制）。下载模块自己有一份 `human_bytes`，
/// 这里单独留一个是为了报错文案不和那边的展示格式耦合。
pub fn human(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn human_bytes_reads_naturally() {
        assert_eq!(human(0), "0 B");
        assert_eq!(human(1536), "1.5 KB");
        assert_eq!(human(5 * 1024 * 1024 * 1024), "5.0 GB");
    }
}
