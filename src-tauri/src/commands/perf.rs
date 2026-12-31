//! 性能监测：采集本程序占用的 CPU / 内存 / GPU，供标题栏常驻读数用。
//!
//! 「本程序」按**进程树**算：SafeRoom.exe 自己 + 它派生的 WebView2 子进程
//! （msedgewebview2.exe 的浏览器 / 渲染 / GPU 进程）。界面渲染和动画都在 WebView2 里，
//! 只看主进程会严重偏低（GPU 基本恒为 0）。
//!
//! 只在用户打开「性能检测」后由前端定时轮询，属于诊断功能，不应该影响正常使用。
//! 采样窗口取 200ms：太短容易抖动，太长读数迟钝。

use super::prelude::*;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PerfSnapshot {
    /// 进程树 CPU 占用百分比（归一 0..100）
    pub cpu_pct: f64,
    /// 进程树工作集内存之和，MB
    pub mem_mb: f64,
    /// GPU 引擎利用率百分比（进程树内所有引擎之和，拿不到时为 None）
    pub gpu_pct: Option<f64>,
    /// 进程树里的进程总数（含主进程）
    pub process_count: u32,
    /// 进程树里 msedgewebview2.exe 的数量
    pub webview2_count: u32,
    /// 主进程（SafeRoom.exe）CPU 占用百分比
    pub main_cpu_pct: f64,
    /// 主进程工作集内存，MB
    pub main_mem_mb: f64,
    /// WebView2 子进程 CPU 占用百分比
    pub webview2_cpu_pct: f64,
    /// WebView2 子进程工作集内存，MB
    pub webview2_mem_mb: f64,
}

#[cfg(windows)]
mod win {
    use std::collections::HashSet;
    use std::time::{Duration, Instant};
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{CloseHandle, FILETIME, HANDLE};
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };
    use windows::Win32::System::Performance::{
        PdhAddEnglishCounterW, PdhCloseQuery, PdhCollectQueryData, PdhGetFormattedCounterArrayW,
        PdhOpenQueryW, PDH_FMT_COUNTERVALUE_ITEM_W, PDH_FMT_DOUBLE, PDH_HCOUNTER, PDH_HQUERY,
        PDH_MORE_DATA,
    };
    use windows::Win32::System::ProcessStatus::{
        EmptyWorkingSet, GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS,
    };
    use windows::Win32::System::Threading::{
        GetProcessTimes, OpenProcess, PROCESS_QUERY_INFORMATION, PROCESS_SET_QUOTA, PROCESS_VM_READ,
    };

    const SAMPLE_MS: u64 = 200;
    const WEBVIEW2_EXE: &str = "msedgewebview2.exe";

    /// 拥有并负责关闭一个进程句柄
    struct ProcHandle(HANDLE);
    impl Drop for ProcHandle {
        fn drop(&mut self) {
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }

    struct TreeProc {
        pid: u32,
        is_webview2: bool,
        handle: ProcHandle,
    }

    fn filetime_to_u64(ft: &FILETIME) -> u64 {
        ((ft.dwHighDateTime as u64) << 32) | ft.dwLowDateTime as u64
    }

    fn exe_name(entry: &PROCESSENTRY32W) -> String {
        let end = entry
            .szExeFile
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(entry.szExeFile.len());
        String::from_utf16_lossy(&entry.szExeFile[..end])
    }

    fn creation_ticks(pid: u32) -> Option<u64> {
        unsafe {
            let handle = ProcHandle(OpenProcess(PROCESS_QUERY_INFORMATION, false, pid).ok()?);
            let mut creation = FILETIME::default();
            let mut exit = FILETIME::default();
            let mut kernel = FILETIME::default();
            let mut user = FILETIME::default();
            GetProcessTimes(handle.0, &mut creation, &mut exit, &mut kernel, &mut user)
                .ok()
                .map(|_| filetime_to_u64(&creation))
        }
    }

    /// 枚举当前进程及其全部子孙进程（SafeRoom + WebView2 子进程），返回 (pid, 是否 WebView2)。
    ///
    /// 必须结合创建时间判断父子关系：Windows 只记 ParentProcessId 数字，父进程退出后
    /// 这个 PID 会被系统复用，孤儿进程的 ParentProcessId 就会「指到」恰好拿到同一 PID
    /// 的无关新进程上。只按 PID 做 BFS 会把别家的整棵进程树算成自己的，内存 / CPU / GPU
    /// 读数瞬间虚高（之前出现过别的应用进程被算进来，MEM 显示到 2.5G）。
    /// 真正的子进程一定晚于父进程创建，早于父进程创建的一律不是它的孩子。
    fn process_tree() -> Vec<(u32, bool)> {
        let me = std::process::id();
        let my_created = creation_ticks(me).unwrap_or(0);
        let mut pairs: Vec<(u32, u32, bool)> = Vec::new(); // (pid, ppid, is_webview2)

        unsafe {
            let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
                return vec![(me, false)];
            };
            let mut entry = PROCESSENTRY32W::default();
            entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
            if Process32FirstW(snap, &mut entry).is_ok() {
                loop {
                    let name = exe_name(&entry);
                    let is_wv = name.eq_ignore_ascii_case(WEBVIEW2_EXE);
                    pairs.push((entry.th32ProcessID, entry.th32ParentProcessID, is_wv));
                    if Process32NextW(snap, &mut entry).is_err() {
                        break;
                    }
                }
            }
            let _ = CloseHandle(snap);
        }

        // 从自己开始按父子关系做 BFS，每一项带上创建时间用于下一代校验
        let mut tree: Vec<(u32, u64, bool)> = vec![(me, my_created, false)];
        let mut seen: HashSet<u32> = HashSet::from([me]);
        let mut cursor = 0;
        while cursor < tree.len() {
            let (parent, parent_created, _) = tree[cursor];
            for &(pid, ppid, is_wv) in &pairs {
                if ppid != parent || pid == 0 || seen.contains(&pid) {
                    continue;
                }
                let Some(created) = creation_ticks(pid) else {
                    continue;
                };
                if parent_created > 0 && created < parent_created {
                    continue;
                }
                if seen.insert(pid) {
                    tree.push((pid, created, is_wv));
                }
            }
            cursor += 1;
        }
        tree.into_iter().map(|(pid, _, is_wv)| (pid, is_wv)).collect()
    }

    /// 回收进程树内所有进程的工作集：把闲置的物理页交还给系统。
    ///
    /// 只换出、不改变提交内存；恢复窗口时用到的页会按需重新调进来。
    /// 窗口最小化 / 收进托盘后由 `crate::memory` 调用，返回成功回收的进程数。
    pub fn trim_working_set() -> u32 {
        let mut trimmed = 0u32;
        for (pid, _) in process_tree() {
            unsafe {
                if let Ok(handle) =
                    OpenProcess(PROCESS_QUERY_INFORMATION | PROCESS_SET_QUOTA, false, pid)
                {
                    if EmptyWorkingSet(handle).is_ok() {
                        trimmed += 1;
                    }
                    let _ = CloseHandle(handle);
                }
            }
        }
        trimmed
    }

    /// 打开进程树内所有可访问的进程句柄；失败（无权限 / 已退出）的跳过。
    fn open_tree() -> Vec<TreeProc> {
        process_tree()
            .into_iter()
            .filter_map(|(pid, is_webview2)| {
                let access = PROCESS_QUERY_INFORMATION | PROCESS_VM_READ;
                unsafe { OpenProcess(access, false, pid) }
                    .ok()
                    .map(|h| TreeProc { pid, is_webview2, handle: ProcHandle(h) })
            })
            .collect()
    }

    /// 单个进程累计 CPU 时间（kernel + user，单位 100ns）
    fn cpu_ticks(handle: HANDLE) -> Option<u64> {
        let mut creation = FILETIME::default();
        let mut exit = FILETIME::default();
        let mut kernel = FILETIME::default();
        let mut user = FILETIME::default();
        unsafe { GetProcessTimes(handle, &mut creation, &mut exit, &mut kernel, &mut user) }.ok()?;
        Some(filetime_to_u64(&kernel) + filetime_to_u64(&user))
    }

    fn ticks_sum(procs: &[TreeProc], filter: impl Fn(&TreeProc) -> bool) -> u64 {
        procs
            .iter()
            .filter(|p| filter(p))
            .filter_map(|p| cpu_ticks(p.handle.0))
            .sum()
    }

    fn mem_sum_mb(procs: &[TreeProc], filter: impl Fn(&TreeProc) -> bool) -> f64 {
        let mut total = 0usize;
        for p in procs.iter().filter(|p| filter(p)) {
            let mut counters = PROCESS_MEMORY_COUNTERS::default();
            counters.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
            if unsafe {
                GetProcessMemoryInfo(
                    p.handle.0,
                    &mut counters,
                    std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
                )
            }
            .is_ok()
            {
                total += counters.WorkingSetSize;
            }
        }
        total as f64 / (1024.0 * 1024.0)
    }

    pub fn snapshot() -> super::PerfSnapshot {
        let procs = open_tree();
        let me = std::process::id();
        let is_main = |p: &TreeProc| p.pid == me;
        let is_wv = |p: &TreeProc| p.is_webview2;

        // --- GPU：PDH 查询建基线 ---
        let gpu_query = GpuQuery::open();

        let t0 = ticks_sum(&procs, |_| true);
        let t0_main = ticks_sum(&procs, is_main);
        let t0_wv = ticks_sum(&procs, is_wv);

        let start = Instant::now();
        std::thread::sleep(Duration::from_millis(SAMPLE_MS));

        let t1 = ticks_sum(&procs, |_| true);
        let t1_main = ticks_sum(&procs, is_main);
        let t1_wv = ticks_sum(&procs, is_wv);
        let wall = start.elapsed().as_secs_f64();

        let cores = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1) as f64;
        let pct = |a: u64, b: u64| -> f64 {
            if wall <= 0.0 {
                return 0.0;
            }
            ((b.saturating_sub(a) as f64 / 1e7) / wall / cores * 100.0).clamp(0.0, 100.0)
        };

        let cpu_pct = pct(t0, t1);
        let main_cpu_pct = pct(t0_main, t1_main);
        let webview2_cpu_pct = pct(t0_wv, t1_wv);

        let mem_mb = mem_sum_mb(&procs, |_| true);
        let main_mem_mb = mem_sum_mb(&procs, is_main);
        let webview2_mem_mb = mem_sum_mb(&procs, is_wv);

        let webview2_count = procs.iter().filter(|p| p.is_webview2).count() as u32;
        let gpu_pct = gpu_query.and_then(|q| q.sample(&procs));

        super::PerfSnapshot {
            cpu_pct,
            mem_mb,
            gpu_pct,
            process_count: procs.len() as u32,
            webview2_count,
            main_cpu_pct,
            main_mem_mb,
            webview2_cpu_pct,
            webview2_mem_mb,
        }
    }

    /// PDH `\GPU Engine(*)\Utilization Percentage` 查询的封装
    struct GpuQuery {
        query: PDH_HQUERY,
        counter: PDH_HCOUNTER,
    }
    impl Drop for GpuQuery {
        fn drop(&mut self) {
            unsafe { PdhCloseQuery(self.query) };
        }
    }
    impl GpuQuery {
        fn open() -> Option<Self> {
            let mut query = PDH_HQUERY::default();
            if unsafe { PdhOpenQueryW(PCWSTR::null(), 0, &mut query) } != 0 {
                return None;
            }
            let counter_path: Vec<u16> = r"\GPU Engine(*)\Utilization Percentage"
                .encode_utf16()
                .chain(std::iter::once(0))
                .collect();
            let mut counter = PDH_HCOUNTER::default();
            if unsafe {
                PdhAddEnglishCounterW(query, PCWSTR(counter_path.as_ptr()), 0, &mut counter)
            } != 0
            {
                unsafe { PdhCloseQuery(query) };
                return None;
            }
            // 第一次 collect 建基线（此时读不出差值）
            unsafe { PdhCollectQueryData(query) };
            Some(Self { query, counter })
        }

        /// 再 collect 一次并取所有 GPU 引擎实例，按进程树内的 PID 求和
        fn sample(self, procs: &[TreeProc]) -> Option<f64> {
            let pids: HashSet<u32> = procs.iter().map(|p| p.pid).collect();

            if unsafe { PdhCollectQueryData(self.query) } != 0 {
                return None;
            }
            let mut size = 0u32;
            let mut count = 0u32;
            let rc = unsafe {
                PdhGetFormattedCounterArrayW(
                    self.counter,
                    PDH_FMT_DOUBLE,
                    &mut size,
                    &mut count,
                    None,
                )
            };
            if rc != PDH_MORE_DATA || size == 0 {
                return None;
            }
            let capacity =
                (size as usize / std::mem::size_of::<PDH_FMT_COUNTERVALUE_ITEM_W>()) + 2;
            let mut items = vec![PDH_FMT_COUNTERVALUE_ITEM_W::default(); capacity];
            let rc = unsafe {
                PdhGetFormattedCounterArrayW(
                    self.counter,
                    PDH_FMT_DOUBLE,
                    &mut size,
                    &mut count,
                    Some(items.as_mut_ptr()),
                )
            };
            if rc != 0 {
                return None;
            }

            let mut total = 0.0f64;
            for item in items.iter().take(count as usize) {
                if item.szName.is_null() || item.FmtValue.CStatus != 0 {
                    continue;
                }
                // PWSTR(pub *mut u16)：读到空终止符再解成 UTF-16
                let mut ptr = item.szName.0;
                let mut units = Vec::new();
                while unsafe { *ptr } != 0 {
                    units.push(unsafe { *ptr });
                    ptr = unsafe { ptr.add(1) };
                }
                let name = String::from_utf16_lossy(&units);
                // 实例名形如 pid_12345_luid_0x..._eng_0_engtype_3D
                if let Some(pid) = parse_gpu_engine_pid(&name) {
                    if pids.contains(&pid) {
                        total += unsafe { item.FmtValue.Anonymous.doubleValue };
                    }
                }
            }
            Some(total.max(0.0))
        }
    }

    fn parse_gpu_engine_pid(name: &str) -> Option<u32> {
        name.strip_prefix("pid_")?
            .split('_')
            .next()?
            .parse::<u32>()
            .ok()
    }
}

#[cfg(not(windows))]
mod win {
    pub fn trim_working_set() -> u32 {
        0
    }

    pub fn snapshot() -> super::PerfSnapshot {
        super::PerfSnapshot {
            cpu_pct: 0.0,
            mem_mb: 0.0,
            gpu_pct: None,
            process_count: 1,
            webview2_count: 0,
            main_cpu_pct: 0.0,
            main_mem_mb: 0.0,
            webview2_cpu_pct: 0.0,
            webview2_mem_mb: 0.0,
        }
    }
}

/// 前端「性能检测」开启后定时调用：返回本程序进程树（含 WebView2 子进程）的 CPU / 内存 / GPU 占用。
/// 同步命令跑在 Tauri 的命令线程池上，内部 200ms 采样窗口不会卡住 UI。
#[tauri::command]
pub fn perf_snapshot() -> AppResult<PerfSnapshot> {
    Ok(win::snapshot())
}

/// 回收本程序进程树（SafeRoom + WebView2 子进程）的工作集，供 `crate::memory` 在
/// 窗口最小化 / 收进托盘后调用。
pub(crate) fn trim_working_set() -> u32 {
    win::trim_working_set()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshot_returns_sane_numbers() {
        let snap = win::snapshot();
        println!("perf snapshot: {:?}", snap);
        assert!((0.0..=100.0).contains(&snap.cpu_pct), "cpu={}", snap.cpu_pct);
        assert!(snap.mem_mb > 0.0, "mem={}", snap.mem_mb);
        assert!(snap.process_count >= 1, "process_count={}", snap.process_count);
        assert!(snap.main_mem_mb > 0.0, "main_mem={}", snap.main_mem_mb);
        if let Some(gpu) = snap.gpu_pct {
            assert!(gpu >= 0.0, "gpu={gpu}");
        }
    }
}
