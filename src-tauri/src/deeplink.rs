//! 浏览器扩展联动：`saferoom://<工坊ID>` 深链。
//!
//! 干三件事：
//! 1. **注册协议**：启动时把 `saferoom://` 写进 `HKCU\Software\Classes`（用户级，不要管理员），
//!    浏览器里的按钮才拉得起本程序；
//! 2. **单实例转发**：已经有一个实例在跑时，新进程把链接通过本机回环 TCP 转给老实例再退出。
//!    不这么做的话会开第二个窗口，两个进程抢同一个下载队列和同一批 VPK；
//! 3. **待取提示**：冷启动时链接比前端挂载更早到，事件发出去没人收，所以留一个单槽位，
//!    前端挂载后调 `deeplink_take` 取走。
//!
//! 转发通道只用本机回环 + 一次性 token：浏览器拿不到 token（它没法建裸 TCP），
//! 同机其他进程没有 token 也只能被拒。

use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager};

use crate::error::{AppError, AppResult};

/// 协议名（`saferoom://2927231410`）
pub const SCHEME: &str = "saferoom";
/// 链接被接住之后推给前端的事件名
pub const EVENT: &str = "deeplink://workshop";

/// 一次深链的处理结果，连同事件一起交给前端做提示。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeeplinkNotice {
    pub workshop_id: String,
    /// 是否已成功入队
    pub ok: bool,
    /// 入队后的任务标题（解析到中文名时会在后台补上）
    pub title: Option<String>,
    /// 失败原因（没有库、库目录不可用等）
    pub error: Option<String>,
}

/// 还没被前端取走的提示。冷启动时用得上。
static PENDING: Mutex<Option<DeeplinkNotice>> = Mutex::new(None);

/* ---------------- 链接解析 ---------------- */

/// 命令行里带的深链（首次启动时由注册表 `"%1"` 传进来）。
pub fn current_link() -> Option<String> {
    for arg in std::env::args_os().skip(1) {
        let raw = arg.to_string_lossy();
        let text = raw.trim().trim_matches('"');
        if text.to_ascii_lowercase().starts_with(&format!("{SCHEME}:")) {
            return Some(text.to_string());
        }
    }
    None
}

/// 从 `saferoom://` 链接里挖出工坊 id。
///
/// 兼容这几种写法，扩展以后怎么改都不用动后端：
/// - `saferoom://2927231410`
/// - `saferoom://download?id=2927231410`
/// - `saferoom://l4d2/2927231410`
pub fn parse_link(url: &str) -> Option<String> {
    let raw = url.trim().trim_matches('"');
    let lower = raw.to_ascii_lowercase();
    let rest = if let Some(pos) = lower.find(&format!("{SCHEME}:")) {
        &raw[pos + SCHEME.len() + 1..]
    } else {
        raw
    };
    let body = rest.trim_start_matches('/');

    // 先交给工坊模块那套解析（认得纯数字和 ?id=）；它认不出的自定义路径再兜底扫数字
    if let Some(id) = crate::workshop::parse_id(body) {
        return Some(id);
    }
    let digits: String = body
        .chars()
        .skip_while(|c| !c.is_ascii_digit())
        .take_while(|c| c.is_ascii_digit())
        .collect();
    (digits.len() >= 4).then_some(digits)
}

/* ---------------- 协议注册 ---------------- */

fn exe_path() -> AppResult<PathBuf> {
    std::env::current_exe()
        .map_err(|e| AppError::other(format!("拿不到程序路径，无法注册 saferoom:// 协议: {e}")))
}

/// 把 `saferoom://` 写到当前用户注册表（幂等，每次启动都刷成当前 exe）。
#[cfg(windows)]
pub fn register_protocol() -> AppResult<String> {
    use winreg::enums::HKEY_CURRENT_USER;
    use winreg::RegKey;

    let exe = exe_path()?;
    let exe = exe.to_string_lossy().to_string();
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);

    let map = |e: std::io::Error| AppError::other(format!("写注册表失败: {e}"));

    let (root, _) = hkcu
        .create_subkey(format!("Software\\Classes\\{SCHEME}"))
        .map_err(map)?;
    root.set_value("", &format!("URL:{SCHEME} Protocol"))
        .map_err(map)?;
    // 有这个空值项，系统才会把它当协议而不是普通文件类型
    root.set_value("URL Protocol", &"")
        .map_err(map)?;

    let (cmd, _) = hkcu
        .create_subkey(format!("Software\\Classes\\{SCHEME}\\shell\\open\\command"))
        .map_err(map)?;
    let command = format!("\"{exe}\" \"%1\"");
    cmd.set_value("", &command).map_err(map)?;

    // 「打开 SafeRoom?」对话框里显示的是这个图标，不写就是一张白纸
    let (icon, _) = hkcu
        .create_subkey(format!("Software\\Classes\\{SCHEME}\\DefaultIcon"))
        .map_err(map)?;
    icon.set_value("", &format!("{exe},0")).map_err(map)?;

    Ok(command)
}

#[cfg(not(windows))]
pub fn register_protocol() -> AppResult<String> {
    Err(AppError::other("只有 Windows 需要注册 saferoom:// 协议"))
}

/// 当前注册状态：命令行为空表示没注册（或注册在别的账号下）。
#[cfg(windows)]
pub fn protocol_command() -> Option<String> {
    use winreg::enums::HKEY_CURRENT_USER;
    use winreg::RegKey;

    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let key = hkcu
        .open_subkey(format!("Software\\Classes\\{SCHEME}\\shell\\open\\command"))
        .ok()?;
    let value: String = key.get_value("").ok()?;
    (!value.trim().is_empty()).then_some(value)
}

#[cfg(not(windows))]
pub fn protocol_command() -> Option<String> {
    None
}

/* ---------------- 单实例转发 ---------------- */

#[derive(Debug, Serialize, Deserialize)]
struct IpcInfo {
    port: u16,
    token: String,
}

/// 进程间握手文件。放在 `%LOCALAPPDATA%\SafeRoom\` 下，
/// 不放配置目录：配置目录跟着 bundle identifier 走，这里要的是「同一台机器只有一个本程序」。
fn ipc_file() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    base.join("SafeRoom").join("deeplink.json")
}

fn new_token() -> String {
    use std::collections::hash_map::RandomState;
    use std::hash::{BuildHasher, Hasher};

    let mut hasher = RandomState::new().build_hasher();
    hasher.write_u32(std::process::id());
    hasher.write_u128(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0),
    );
    // 再混一个堆地址进去，ASLR 保证每次启动都不一样
    hasher.write_usize(&hasher as *const _ as usize);
    format!("{:016x}{:016x}", hasher.finish(), std::process::id())
}

fn read_ipc() -> Option<IpcInfo> {
    let text = std::fs::read_to_string(ipc_file()).ok()?;
    serde_json::from_str(&text).ok()
}

fn write_ipc(info: &IpcInfo) -> std::io::Result<()> {
    let path = ipc_file();
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(path, serde_json::to_string(info).unwrap_or_default())
}

/// 把链接交给已在运行的实例；没有实例或握手失败返回 false（那就自己启动）。
pub fn forward(link: &str) -> bool {
    let Some(info) = read_ipc() else {
        return false;
    };
    let addr = format!("127.0.0.1:{}", info.port);
    let Ok(target) = addr.parse() else {
        return false;
    };
    let Ok(mut stream) = TcpStream::connect_timeout(&target, Duration::from_millis(400)) else {
        // 上次是崩的，文件还在端口已死：当作没有实例
        let _ = std::fs::remove_file(ipc_file());
        return false;
    };
    let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(1)));
    if writeln!(stream, "{}", info.token).is_err() || writeln!(stream, "{link}").is_err() {
        return false;
    }

    let mut reply = String::new();
    let mut reader = BufReader::new(stream);
    match reader.read_line(&mut reply) {
        Ok(n) if n > 0 && reply.trim() == "ok" => true,
        _ => false,
    }
}

/// 起本机回环服务，后续链接都由这个实例处理。端口随机，写进握手文件。
pub fn start(app: AppHandle) {
    let listener = match TcpListener::bind(("127.0.0.1", 0)) {
        Ok(l) => l,
        Err(e) => {
            crate::logs::warn("deeplink", format!("深链监听启动失败，多开时会开新窗口: {e}"));
            return;
        }
    };
    let port = match listener.local_addr() {
        Ok(addr) => addr.port(),
        Err(e) => {
            crate::logs::warn("deeplink", format!("拿不到监听端口: {e}"));
            return;
        }
    };
    let token = new_token();
    if let Err(e) = write_ipc(&IpcInfo {
        port,
        token: token.clone(),
    }) {
        crate::logs::warn("deeplink", format!("写握手文件失败，多开时会开新窗口: {e}"));
    }

    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(stream) = stream else { continue };
            let app = app.clone();
            let token = token.clone();
            // 每条连接单独一条线程：解析标题会阻塞几秒，别把 accept 卡住
            std::thread::spawn(move || {
                let _ = serve_one(app, stream, &token);
            });
        }
    });
}

fn serve_one(app: AppHandle, mut stream: TcpStream, token: &str) -> std::io::Result<()> {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
    let mut reader = BufReader::new(stream.try_clone()?);

    let mut got_token = String::new();
    reader.read_line(&mut got_token)?;
    let mut link = String::new();
    reader.read_line(&mut link)?;

    if got_token.trim() != token {
        let _ = writeln!(stream, "denied");
        return Ok(());
    }
    let Some(id) = parse_link(link.trim()) else {
        let _ = writeln!(stream, "bad");
        return Ok(());
    };

    // 先入队再回 ok：转发方拿到 ok 时任务已经在队列里，不会出现「点完没反应」
    match accept(&app, &id) {
        Ok(_) => {
            let _ = writeln!(stream, "ok");
        }
        Err(e) => {
            let _ = writeln!(stream, "err");
            crate::logs::warn("deeplink", format!("链接 {id} 入队失败: {e}"));
        }
    }
    Ok(())
}

/* ---------------- 接住链接 ---------------- */

/// 处理一条深链：把窗口拉到前台 → 入队 → 通知前端 → 后台补标题。
pub fn handle(app: &AppHandle, url: &str) -> AppResult<DeeplinkNotice> {
    let id = parse_link(url).ok_or_else(|| {
        AppError::InvalidPath(format!("链接里没有工坊 id: {url}"))
    })?;
    accept(app, &id)
}

fn accept(app: &AppHandle, workshop_id: &str) -> AppResult<DeeplinkNotice> {
    crate::logs::info(
        "deeplink",
        format!("收到浏览器深链，准备下载工坊物品 {workshop_id}"),
    );

    // 故意不碰主窗口：用户在浏览器里排队下一堆 MOD 时，窗口被反复拎到前台会打断操作。
    // 静默入队，反馈交给桌面右下角的提醒（可在设置里关掉）。

    // 深链里只有 id、没有网址，看不出是合集还是单个物品，只能问一次接口。
    // 不问的后果很具体：合集会把它自己的封面 jpg 当成 vpk 存进库里。
    let state = app.state::<crate::state::AppState>();
    if let Ok(settings) = state.settings() {
        if let Ok(Some(collection)) = crate::workshop::expand_collection(workshop_id, &settings) {
            return accept_collection(app, &collection);
        }
    }

    let result = crate::downloads::quick_add(app, workshop_id, None, None, None);
    let notice = match result {
        Ok(task) => {
            // 队列里立刻有一条（标题先占位），真实标题和封面后台补
            spawn_meta_fill(app.clone(), task.key.clone(), workshop_id.to_string());
            DeeplinkNotice {
                workshop_id: workshop_id.to_string(),
                ok: true,
                title: Some(task.title),
                error: None,
            }
        }
        Err(e) => DeeplinkNotice {
            workshop_id: workshop_id.to_string(),
            ok: false,
            title: None,
            error: Some(e.to_string()),
        },
    };

    finish(app, notice)
}

/// 合集深链：每个子项各入一条队，详情（标题/封面）已经拿到了，不用再补。
fn accept_collection(
    app: &AppHandle,
    collection: &crate::workshop::WorkshopCollection,
) -> AppResult<DeeplinkNotice> {
    if collection.items.is_empty() {
        return finish(
            app,
            DeeplinkNotice {
                workshop_id: collection.id.clone(),
                ok: false,
                title: Some(collection.title.clone()),
                error: Some("这个合集里没有物品".to_string()),
            },
        );
    }

    let mut added = 0usize;
    let mut last_error: Option<String> = None;
    for item in &collection.items {
        match crate::downloads::quick_add(
            app,
            &item.id,
            None,
            Some(item.title.clone()),
            item.preview_url.clone(),
        ) {
            Ok(_) => added += 1,
            Err(e) => last_error = Some(e.to_string()),
        }
    }

    let notice = DeeplinkNotice {
        workshop_id: collection.id.clone(),
        ok: added > 0,
        title: Some(format!(
            "合集「{}」：{}/{} 个物品",
            collection.title,
            added,
            collection.items.len()
        )),
        error: if added > 0 { None } else { last_error },
    };
    finish(app, notice)
}

/// 存进待取槽位 + 广播给前端（冷启动时前端还没挂载，事件会丢，所以要槽位）。
fn finish(app: &AppHandle, notice: DeeplinkNotice) -> AppResult<DeeplinkNotice> {
    if let Ok(mut slot) = PENDING.lock() {
        *slot = Some(notice.clone());
    }
    let _ = app.emit(EVENT, &notice);
    Ok(notice)
}

/// 前端挂载后取走还热着的提示（冷启动时事件比监听先到，只能靠这个）。
pub fn take_pending() -> Option<DeeplinkNotice> {
    PENDING.lock().ok().and_then(|mut slot| slot.take())
}

/// 后台解析工坊详情，把占位标题换成真名、补上封面。
///
/// 这一步要走网络（可能还要过代理），不能让点击的人等，所以永远异步。
fn spawn_meta_fill(app: AppHandle, key: String, workshop_id: String) {
    std::thread::spawn(move || {
        let state = app.state::<crate::state::AppState>();
        let Ok(settings) = state.settings() else {
            return;
        };
        let Ok(item) = crate::workshop::fetch(&workshop_id, &settings) else {
            // 解析失败就保持占位名，任务本身照旧下
            return;
        };
        let title = item
            .cn_title
            .clone()
            .filter(|t| !t.trim().is_empty())
            .unwrap_or(item.title.clone());
        let thumb = item.preview_url.clone();

        let updated = state.downloads.update(&key, |task| {
            if !title.trim().is_empty() {
                task.title = title.clone();
            }
            if thumb.is_some() {
                task.thumb = thumb.clone();
            }
        });
        if let Some(task) = updated {
            let _ = app.emit(crate::downloads::EVENT, &task);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::parse_link;

    #[test]
    fn 认得纯数字形式() {
        assert_eq!(parse_link("saferoom://2927231410").as_deref(), Some("2927231410"));
        assert_eq!(parse_link("SAFEROOM://2927231410").as_deref(), Some("2927231410"));
        assert_eq!(parse_link("\"saferoom://2927231410\"").as_deref(), Some("2927231410"));
    }

    #[test]
    fn 认得带查询参数的形式() {
        assert_eq!(
            parse_link("saferoom://download?id=2927231410").as_deref(),
            Some("2927231410")
        );
        assert_eq!(
            parse_link("saferoom://download/?id=2927231410&x=1").as_deref(),
            Some("2927231410")
        );
    }

    #[test]
    fn 认得自定义路径并兜底扫数字() {
        assert_eq!(parse_link("saferoom://l4d2/2927231410").as_deref(), Some("2927231410"));
        assert_eq!(
            parse_link("saferoom://open/mod/2927231410/").as_deref(),
            Some("2927231410")
        );
    }

    #[test]
    fn 垃圾输入不瞎猜() {
        assert_eq!(parse_link("saferoom://"), None);
        assert_eq!(parse_link("saferoom://download"), None);
        assert_eq!(parse_link("https://example.com/abc"), None);
        assert_eq!(parse_link("saferoom://l4d2/abc"), None);
    }
}
