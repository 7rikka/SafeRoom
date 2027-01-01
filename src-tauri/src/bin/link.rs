//! 软链接子程序（SafeRoomLink）。
//!
//! 为什么单独开一个可执行文件：Windows 建符号链接要「创建符号链接」权限，
//! 普通账号默认没有（`os error 1314`）；把这件小事隔离出来，主程序就不必整体提权。
//!
//! 授权不够时它**自己再以管理员身份拉起一份自己**（`ShellExecuteExW` + `runas`，
//! 系统弹 UAC），提权的那份把活干完、把结果写回来，原进程照旧往 stdout 报进度。
//! 主程序因此完全无感：请求格式、进度行、退出码一个都没变。
//!
//! 注意：Windows 没有「让运行中的进程就地提权」这种 API。进程的令牌在它被创建
//! 那一刻就定死了，唯一的路是**新建一个高权限进程**；`CreateProcess` 也做不到
//! （子进程只继承父进程的令牌，父进程普通、子进程就普通），只有 shell 的 `runas`
//! 动词会去过 UAC。
//!
//! ## 安全边界（提权之后更要紧）
//!
//! 提权实例只认一种输入：`--job <临时文件>`，而且这个文件必须
//!   * 落在系统临时目录里，
//!   * 名字是 `saferoom-link-<32 位十六进制>.job`（随机名，猜不到），
//!   * 刚写出来不超过 5 分钟，
//!   * 读完立刻删除（一次性，重放不了）。
//!
//! 文件内容仍按老规矩逐条校验：`op` 只认 `symlink`；目标目录（`addons`）由请求给出，
//! 每个 `dst` 规范化后必须**正好**落在它的下一层，文件名不准带分隔符，`..`、绝对路径、
//! 子目录一律拒绝；条目数量封顶；任何一条不合法就一个都不建。
//!
//! 所以它能干的事只有一件：在**某一个目录的第一层**建符号链接。同一用户下的别的程序
//! 也能自己写一个 job 来喊它，但那依然要用户亲手在 UAC 上点「是」——这道门由系统把着。
//!
//! 输出：每建好一个就往 stdout 打一行 JSON（`{"type":"ok","done":1,"total":N}`），
//! 主程序据此把进度显示到界面上。某一条建失败不影响其余 —— 失败的那条打
//! `{"type":"item-error","index":i,"message":...}`，最后再打一行汇总
//! `{"type":"done","done":S,"total":N,"failed":F}`。
//! 退出码：0 全部成功，2 请求非法，3 有条目失败（其余已建好）。

// 提权那一跳是 ShellExecute 起的，拿不到主程序给的 CREATE_NO_WINDOW；
// 声明成 Windows 子系统，才不会先闪一个黑框再干活。stdout 是管道，println! 照旧能写。
#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

use std::io::{Read, Write};
use std::path::{Path, PathBuf};

const MAX_ITEMS: usize = 4000;
const VERSION: u32 = 1;

/// job 文件的有效期：提权那一瞬间才存在，过了这个岁数就不认了
const JOB_TTL_SECS: u64 = 300;

/// 等提权实例收工的上限。UAC 框自己大约两分钟就会超时关闭，这里比它宽一点
#[cfg(windows)]
const ELEVATED_TIMEOUT_MS: u32 = 150_000;

/// `ERROR_PRIVILEGE_NOT_HELD`：没有「创建符号链接」权限，提权能解
const PRIVILEGE_NOT_HELD: i32 = 1314;

const JOB_PREFIX: &str = "saferoom-link-";
const JOB_SUFFIX: &str = ".job";
const OUT_SUFFIX: &str = ".out";

/// 用户拒绝了 UAC（或授权框被关掉）时给主程序看的原因：主程序会照它回退复制
const NO_AUTH: &str =
    "没有管理员授权，建不了符号链接（可在 Windows 设置里开启「开发者模式」，那样就不用每次授权）";

#[derive(serde::Deserialize)]
struct Request {
    version: u32,
    op: String,
    /// 允许落地的目录（主程序里的 addons 目录，已规范化）
    addons: String,
    items: Vec<Item>,
}

#[derive(serde::Deserialize)]
struct Item {
    src: String,
    dst: String,
}

fn main() {
    // `--version`：只报版本号就退出。放最前面，不去读 stdin、不会把空请求当错；
    // 版本号跟主程序同源（同一个包的 CARGO_PKG_VERSION），用来核对两个 exe 是不是同一版。
    if version_requested() {
        print_version();
        return;
    }
    // 被自己用管理员身份拉起时只认 --job：这一支不打 stdout（那边没有读者）
    if let Some(path) = job_argument() {
        std::process::exit(run_job(&path));
    }

    let mut raw = String::new();
    if std::io::stdin().read_to_string(&mut raw).is_err() {
        fail(2, "读不到请求内容");
    }
    let request: Request = match serde_json::from_str(&raw) {
        Ok(value) => value,
        Err(err) => fail(2, &format!("请求不是合法的 JSON：{err}")),
    };

    // 唯一的白名单入口：认不出的一律拒绝
    if request.version != VERSION {
        fail(2, &format!("不支持的协议版本 {}", request.version));
    }
    if request.op != "symlink" {
        fail(2, &format!("拒绝执行：只允许 symlink，收到 {}", request.op));
    }
    if request.items.is_empty() {
        fail(2, "没有要创建的条目");
    }
    if request.items.len() > MAX_ITEMS {
        fail(2, &format!("一次最多 {} 条", MAX_ITEMS));
    }

    let addons = canonical_dir(&request.addons).unwrap_or_else(|err| fail(2, &err));

    // 先整体校验，任何一条不合法就一个都不建
    let mut pairs: Vec<(PathBuf, PathBuf)> = Vec::with_capacity(request.items.len());
    for item in &request.items {
        match check(&addons, item) {
            Ok(pair) => pairs.push(pair),
            Err(err) => fail(2, &err),
        }
    }

    // 权限不够别一条条撞墙：先试建一条，建不出来就把整批交给提权实例。
    // 试建放在校验之后、动手之前，所以提权那一刻一个链接都还没落地，不存在建一半。
    let grades = if needs_elevation(&addons, &pairs[0].0) {
        match run_elevated(&addons, &pairs) {
            Ok(grades) => grades,
            // 提权被拒 / 没回音：整批都算失败，主程序会逐条回退复制
            Err(reason) => vec![Err(reason); pairs.len()],
        }
    } else {
        pairs
            .iter()
            .map(|(src, dst)| link(src, dst).map_err(|err| reason(&err)))
            .collect()
    };

    report(&grades);
}

/// 把逐条结果打成主程序认识的进度行，然后按成败定退出码。
fn report(grades: &[Result<(), String>]) -> ! {
    let total = grades.len();
    let mut done = 0usize;
    let mut failed = 0usize;
    for (index, grade) in grades.iter().enumerate() {
        match grade {
            Ok(()) => {
                done += 1;
                let line = serde_json::json!({ "type": "ok", "done": done, "total": total });
                println!("{line}");
                let _ = std::io::stdout().flush();
            }
            Err(message) => {
                failed += 1;
                // 只说**为什么**失败，不带两个完整路径：这句话会被主程序原样摆到
                // 推送结果的提示里，一屏五条「D:\… → C:\Program Files\…」没人看得下去，
                // 是哪个文件主程序自己知道（它按文件名逐条记日志）。
                let line = serde_json::json!({
                    "type": "item-error",
                    "index": index,
                    "message": message,
                });
                println!("{line}");
                let _ = std::io::stdout().flush();
            }
        }
    }

    // 汇总：主程序据此知道哪些成功了、哪些要自己回退复制
    let summary = serde_json::json!({
        "type": "done",
        "done": done,
        "total": total,
        "failed": failed,
    });
    println!("{summary}");
    let _ = std::io::stdout().flush();

    if failed > 0 {
        let _ = std::io::stderr().write_all(format!("{failed} 条链接失败").as_bytes());
        std::process::exit(3);
    }
    std::process::exit(0);
}

/* ---------------- 自提权 ---------------- */

/// 这条链接建不出来是因为权限不够吗？（一次试建就能问清）
///
/// 只认 1314：目标已存在、文件系统不支持（FAT32/exFAT）这类错误提权也救不了，
/// 照样逐条报错让主程序回退复制 —— 无脑弹 UAC 只会让人白按一次「是」。
fn needs_elevation(addons: &Path, src: &Path) -> bool {
    let probe = addons.join(format!(".saferoom_link_probe_{}", std::process::id()));
    // 上次崩在这个 PID 上留下的残留：不先清掉，试建会撞「已存在」，
    // 于是被当成「不是权限问题」，整批又白跑一遍才回退复制
    let _ = std::fs::remove_file(&probe);
    match link(src, &probe) {
        Ok(()) => {
            let _ = std::fs::remove_file(&probe);
            false
        }
        Err(err) => err.raw_os_error() == Some(PRIVILEGE_NOT_HELD),
    }
}

/// 提权跑一整批，拿回和 `pairs` 一一对应的结果。
///
/// 两头靠临时目录里的一对文件说话：job 送进去，out 拿出来 —— 提权实例的 stdout
/// 没有对端（ShellExecute 不给重定向句柄），结果只能落盘。
#[cfg(windows)]
fn run_elevated(
    addons: &Path,
    pairs: &[(PathBuf, PathBuf)],
) -> Result<Vec<Result<(), String>>, String> {
    use std::os::windows::ffi::OsStrExt;
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{CloseHandle, WAIT_OBJECT_0};
    use windows::Win32::System::Threading::WaitForSingleObject;
    use windows::Win32::UI::Shell::{
        ShellExecuteExW, SEE_MASK_FLAG_NO_UI, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW,
    };
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    let exe = std::env::current_exe().map_err(|err| format!("找不到自己的路径：{err}"))?;
    let token = random_token();
    let temp = std::env::temp_dir();
    let job_path = temp.join(format!("{JOB_PREFIX}{token}{JOB_SUFFIX}"));
    let out_path = temp.join(format!("{JOB_PREFIX}{token}{OUT_SUFFIX}"));

    let items: Vec<serde_json::Value> = pairs
        .iter()
        .map(|(src, dst)| {
            serde_json::json!({
                "src": src.to_string_lossy(),
                "dst": dst.to_string_lossy(),
            })
        })
        .collect();
    let job = serde_json::json!({
        "version": VERSION,
        "op": "symlink",
        "addons": addons.to_string_lossy(),
        "items": items,
        "out": out_path.to_string_lossy(),
    });
    std::fs::write(&job_path, job.to_string()).map_err(|err| format!("写不了 job 文件：{err}"))?;

    // 参数只有一项：job 在哪。别的什么都不给，「只能建符号链接」这条约束才不破
    let params = format!("--job \"{}\"", job_path.display());
    let mut file: Vec<u16> = exe.as_os_str().encode_wide().collect();
    file.push(0);
    let verb: Vec<u16> = "runas\0".encode_utf16().collect();
    let mut params_wide: Vec<u16> = params.encode_utf16().collect();
    params_wide.push(0);

    let mut info = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        // NO_UI：用户点了「否」时别让 shell 自己弹一个「ShellExecute 失败」的框
        fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_FLAG_NO_UI,
        lpVerb: PCWSTR(verb.as_ptr()),
        lpFile: PCWSTR(file.as_ptr()),
        lpParameters: PCWSTR(params_wide.as_ptr()),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };

    if let Err(err) = unsafe { ShellExecuteExW(&mut info) } {
        let _ = std::fs::remove_file(&job_path);
        // HRESULT_FROM_WIN32(1223) = ERROR_CANCELLED：UAC 上点了「否」
        if err.code().0 as u32 & 0xFFFF == 1223 {
            return Err(NO_AUTH.to_string());
        }
        return Err(format!("拉起提权实例失败：{err}"));
    }

    // 用户可能盯着 UAC 框看很久，这里就等着：等价于等那一声「是」或「否」
    let process = info.hProcess;
    let waited = unsafe { WaitForSingleObject(process, ELEVATED_TIMEOUT_MS) };
    unsafe {
        let _ = CloseHandle(process);
    }

    let result = read_job_result(&out_path, pairs.len());
    let _ = std::fs::remove_file(&job_path);
    let _ = std::fs::remove_file(&out_path);

    if waited != WAIT_OBJECT_0 && result.is_err() {
        return Err("等不到提权实例收工（多半是授权框被关掉了），这条改用复制".to_string());
    }
    result
}

#[cfg(not(windows))]
fn run_elevated(
    _addons: &Path,
    pairs: &[(PathBuf, PathBuf)],
) -> Result<Vec<Result<(), String>>, String> {
    // 非 Windows 上 1314 不会出现，这条分支实际走不到
    Ok(vec![Err("这个系统不需要提权".to_string()); pairs.len()])
}

/// 提权实例这一侧：读 job、建链接、把结果写回 out。
fn run_job(path: &Path) -> i32 {
    let job = match read_job(path) {
        Ok(job) => job,
        // 路径或内容不合规：什么都不做，只留个退出码
        Err(_) => return 2,
    };
    // 一次性：读完就删，同一个 job 不能被重放
    let _ = std::fs::remove_file(path);

    if job.version != VERSION || job.op != "symlink" {
        return 2;
    }
    if job.items.is_empty() || job.items.len() > MAX_ITEMS {
        return 2;
    }
    let out = PathBuf::from(&job.out);
    if check_temp_path(&out, OUT_SUFFIX).is_err() {
        return 2;
    }
    let addons = match canonical_dir(&job.addons) {
        Ok(dir) => dir,
        Err(_) => return 2,
    };

    // 和普通模式同一套校验：不合法就一个都不建
    let mut pairs: Vec<(PathBuf, PathBuf)> = Vec::with_capacity(job.items.len());
    for item in &job.items {
        match check(&addons, item) {
            Ok(pair) => pairs.push(pair),
            Err(_) => return 2,
        }
    }

    let mut grades: Vec<serde_json::Value> = Vec::with_capacity(pairs.len());
    let mut failed = 0usize;
    for (src, dst) in &pairs {
        match link(src, dst) {
            Ok(()) => grades.push(serde_json::json!({ "ok": true })),
            Err(err) => {
                failed += 1;
                grades.push(serde_json::json!({ "ok": false, "message": reason(&err) }));
            }
        }
    }

    let doc = serde_json::json!({ "version": VERSION, "items": grades });
    if std::fs::write(&out, doc.to_string()).is_err() {
        return 2;
    }
    if failed > 0 {
        3
    } else {
        0
    }
}

/// 命令行里带了 `--version`（或 `-V`）。
fn version_requested() -> bool {
    use std::ffi::OsStr;
    std::env::args_os()
        .skip(1)
        .any(|a| a.as_os_str() == OsStr::new("--version") || a.as_os_str() == OsStr::new("-V"))
}

/// 报版本号。`windows_subsystem = "windows"` 的进程从 cmd / PowerShell 直接敲时
/// 还没挂上父控制台，标准输出是空的，先挂控制台再写；被管道接走时（主程序、脚本）
/// 标准输出本来就有效，原样写即可。
fn print_version() {
    use std::io::Write;
    let line = format!("SafeRoomLink {}", env!("CARGO_PKG_VERSION"));

    #[cfg(windows)]
    {
        use windows::Win32::Storage::FileSystem::{GetFileType, FILE_TYPE_UNKNOWN};
        use windows::Win32::System::Console::{
            AttachConsole, GetStdHandle, ATTACH_PARENT_PROCESS, STD_OUTPUT_HANDLE,
        };
        // 标准输出没被重定向（句柄无效 / 不是文件或管道）才需要挂控制台
        let usable = unsafe {
            GetStdHandle(STD_OUTPUT_HANDLE)
                .map(|handle| !handle.is_invalid() && GetFileType(handle) != FILE_TYPE_UNKNOWN)
                .unwrap_or(false)
        };
        if !usable {
            let _ = unsafe { AttachConsole(ATTACH_PARENT_PROCESS) };
        }
    }

    if writeln!(std::io::stdout(), "{line}").is_ok() && std::io::stdout().flush().is_ok() {
        return;
    }
    // 挂上控制台后标准输出句柄仍可能是旧的无效值，退一步直接写控制台设备
    #[cfg(windows)]
    if let Ok(mut console) = std::fs::OpenOptions::new().write(true).open("CONOUT$") {
        let _ = writeln!(console, "{line}");
    }
}

/// 取出 `--job <path>`；认不出返回 None（按普通模式等 stdin）。
///
/// 用 `args_os`：临时目录里可能带非 UTF-8 的用户名，`args()` 遇到那种会 panic。
fn job_argument() -> Option<PathBuf> {
    let mut args = std::env::args_os().skip(1);
    if args.next()? != std::ffi::OsStr::new("--job") {
        return None;
    }
    // 少了路径就当成空路径，交给 check_temp_path 拒掉
    Some(PathBuf::from(args.next().unwrap_or_default()))
}

#[derive(serde::Deserialize)]
struct Job {
    version: u32,
    op: String,
    addons: String,
    items: Vec<Item>,
    /// 结果写到哪（提权实例的 stdout 没有对端）
    out: String,
}

fn read_job(path: &Path) -> Result<Job, String> {
    check_temp_path(path, JOB_SUFFIX)?;
    let meta = std::fs::metadata(path).map_err(|err| format!("读不到 job：{err}"))?;
    if !meta.is_file() {
        return Err("job 不是普通文件".to_string());
    }
    // 年纪太大的 job 不认：它只该在提权那一瞬间存在
    if let Ok(modified) = meta.modified() {
        if let Ok(age) = modified.elapsed() {
            if age.as_secs() > JOB_TTL_SECS {
                return Err("job 已经过期".to_string());
            }
        }
    }
    let raw = std::fs::read_to_string(path).map_err(|err| format!("读不到 job：{err}"))?;
    serde_json::from_str(&raw).map_err(|err| format!("job 不是合法 JSON：{err}"))
}

/// job / out 这类中间文件只准出现在系统临时目录里，名字只能是随机串。
fn check_temp_path(path: &Path, suffix: &str) -> Result<(), String> {
    if !path.is_absolute() {
        return Err("路径必须是绝对路径".to_string());
    }
    let name = path
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or_else(|| "没有文件名".to_string())?;
    let token = name
        .strip_prefix(JOB_PREFIX)
        .and_then(|rest| rest.strip_suffix(suffix))
        .ok_or_else(|| "文件名不合规".to_string())?;
    if token.len() != 32 || !token.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err("文件名里的随机串不对".to_string());
    }
    let temp = std::env::temp_dir()
        .canonicalize()
        .map_err(|err| format!("临时目录不可用：{err}"))?;
    let parent = path
        .parent()
        .ok_or_else(|| "没有父目录".to_string())?
        .canonicalize()
        .map_err(|err| format!("父目录不可用：{err}"))?;
    if parent != temp {
        return Err("不在系统临时目录里".to_string());
    }
    Ok(())
}

fn read_job_result(path: &Path, want: usize) -> Result<Vec<Result<(), String>>, String> {
    #[derive(serde::Deserialize)]
    struct Grade {
        ok: bool,
        #[serde(default)]
        message: String,
    }
    #[derive(serde::Deserialize)]
    struct Doc {
        items: Vec<Grade>,
    }

    let raw = std::fs::read_to_string(path).map_err(|_| "提权实例没有回音".to_string())?;
    let doc: Doc = serde_json::from_str(&raw).map_err(|err| format!("结果读不懂：{err}"))?;
    if doc.items.len() != want {
        return Err(format!(
            "结果条数对不上（要 {} 条，回来 {} 条）",
            want,
            doc.items.len()
        ));
    }
    Ok(doc
        .items
        .into_iter()
        .map(|grade| {
            if grade.ok {
                Ok(())
            } else if grade.message.is_empty() {
                Err("建不出符号链接".to_string())
            } else {
                Err(grade.message)
            }
        })
        .collect())
}

/// 128 位随机串（32 个十六进制字符）。
///
/// 不引 rand：`RandomState` 每次实例化都由系统给种子，取四次就够了。
fn random_token() -> String {
    use std::collections::hash_map::RandomState;
    use std::hash::BuildHasher;

    let mut text = String::with_capacity(32);
    for round in 0..4u64 {
        
        
        text.push_str(&format!("{:08x}", (RandomState::new().hash_one((round, std::process::id(), now_nanos())) & 0xFFFF_FFFF) as u32));
    }
    text
}

fn now_nanos() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0)
}

/* ---------------- 校验与建链 ---------------- */

/// 校验一条请求，返回（源文件, 目标路径）的绝对路径。
fn check(addons: &Path, item: &Item) -> Result<(PathBuf, PathBuf), String> {
    let src = PathBuf::from(&item.src);
    if !src.is_absolute() {
        return Err(format!("源路径必须是绝对路径：{}", item.src));
    }
    let src = src
        .canonicalize()
        .map_err(|err| format!("源文件不可用（{}）：{err}", item.src))?;
    if !src.is_file() {
        return Err(format!("源不是文件：{}", plain(&src)));
    }

    let dst = PathBuf::from(&item.dst);
    if !dst.is_absolute() {
        return Err(format!("目标路径必须是绝对路径：{}", item.dst));
    }
    // 文件名单独取出来校验：任何分隔符 / `..` 都不许出现在这里
    let name = dst
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or_else(|| format!("目标没有合法文件名：{}", item.dst))?;
    if name.contains('\\') || name.contains('/') || name == "." || name == ".." {
        return Err(format!("目标文件名不合法：{name}"));
    }

    let parent = dst
        .parent()
        .ok_or_else(|| format!("目标没有父目录：{}", item.dst))?
        .canonicalize()
        .map_err(|err| format!("目标目录不可用：{err}"))?;
    if parent != addons {
        return Err(format!(
            "拒绝越界写入：{} 不在允许的目录 {} 里",
            plain(&dst),
            plain(addons)
        ));
    }

    let dst = parent.join(name);
    if dst.symlink_metadata().is_ok() {
        return Err(format!("目标已存在，不覆盖：{}", plain(&dst)));
    }
    Ok((src, dst))
}

fn link(src: &Path, dst: &Path) -> std::io::Result<()> {
    #[cfg(windows)]
    {
        std::os::windows::fs::symlink_file(src, dst)
    }
    #[cfg(not(windows))]
    {
        std::os::unix::fs::symlink(src, dst)
    }
}

/// 把建链接失败翻成人话。
///
/// `ERROR_PRIVILEGE_NOT_HELD (1314)` 是这里唯一的常客：Windows 建符号链接要
/// 「创建符号链接」权限，普通账号默认没有，得管理员运行或打开「开发者模式」。
/// 系统原文「客户端没有所需的特权」既没说是什么特权，也没说怎么办。
fn reason(err: &std::io::Error) -> String {
    if err.raw_os_error() == Some(PRIVILEGE_NOT_HELD) {
        return "当前账号没有创建符号链接的权限（要用管理员身份运行，或在 Windows 设置里开启「开发者模式」）"
            .to_string();
    }
    format!("建不出符号链接（{err}）")
}

/// 去掉 canonicalize 加的 `\\?\` 前缀：它是 Win32 的长路径标记，不该出现在给人看的字里。
fn plain(path: &Path) -> String {
    let text = path.display().to_string();
    let text = text.strip_prefix(r"\\?\").unwrap_or(&text).to_string();
    text.strip_prefix(r"\??\").unwrap_or(&text).to_string()
}

fn canonical_dir(raw: &str) -> Result<PathBuf, String> {
    let path = PathBuf::from(raw);
    if !path.is_absolute() {
        return Err(format!("目录必须是绝对路径：{raw}"));
    }
    let path = path
        .canonicalize()
        .map_err(|err| format!("目录不可用（{raw}）：{err}"))?;
    if !path.is_dir() {
        return Err(format!("不是目录：{}", path.display()));
    }
    Ok(path)
}

fn fail(code: i32, message: &str) -> ! {
    let line = serde_json::json!({ "type": "error", "message": message });
    println!("{line}");
    let _ = std::io::stderr().write_all(message.as_bytes());
    std::process::exit(code);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(src: &str, dst: &str) -> Item {
        Item {
            src: src.to_string(),
            dst: dst.to_string(),
        }
    }

    #[test]
    fn token_is_32_hex_and_unique() {
        let a = random_token();
        let b = random_token();
        assert_eq!(a.len(), 32);
        assert!(a.chars().all(|c| c.is_ascii_hexdigit()));
        assert_ne!(a, b, "两次生成的随机串不该一样");
    }

    #[test]
    fn temp_path_accepts_only_random_names_in_temp() {
        let temp = std::env::temp_dir();
        let good = temp.join(format!("{JOB_PREFIX}{}{JOB_SUFFIX}", random_token()));
        assert!(check_temp_path(&good, JOB_SUFFIX).is_ok());

        // 名字里没有随机串（比如一个可预测的固定名）一律不认
        let fixed = temp.join(format!("{JOB_PREFIX}fixed{JOB_SUFFIX}"));
        assert!(check_temp_path(&fixed, JOB_SUFFIX).is_err());

        // 不在临时目录里的同样不认
        let outside = std::env::current_dir()
            .unwrap()
            .join(format!("{JOB_PREFIX}{}{JOB_SUFFIX}", random_token()));
        assert!(check_temp_path(&outside, JOB_SUFFIX).is_err());

        // 空路径（`--job` 后面没跟东西）必须被拒
        assert!(check_temp_path(Path::new(""), JOB_SUFFIX).is_err());
    }

    #[test]
    fn check_rejects_relative_and_nested_targets() {
        let addons = std::env::temp_dir();
        assert!(check(&addons, &item("C:\\nope.vpk", "relative.vpk")).is_err());
        assert!(check(&addons, &item("C:\\nope.vpk", "sub\\nested.vpk")).is_err());
        assert!(check(&addons, &item("C:\\nope.vpk", "..\\up.vpk")).is_err());
    }
}
