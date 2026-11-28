//! 浏览器扩展联动：`saferoom://item/<工坊ID>`、`saferoom://list/<合集ID>` 深链。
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
use crate::workshop::LinkKind;

/// 协议名（`saferoom://item/2927231410`）
pub const SCHEME: &str = "saferoom";
/// 链接被接住之后推给前端的事件名
pub const EVENT: &str = "deeplink://workshop";

/// 一条深链：id + 路径里的类型。
///
/// 扩展按页面类型生成两种链接：`saferoom://item/<id>` / `saferoom://list/<id>`，
/// 类型是链接自己说清楚的，不再靠接口去猜。
#[derive(Debug, Clone)]
pub struct DeepLink {
    pub id: String,
    pub kind: LinkKind,
}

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
    /// 队列里本来就有这条（同一个库、同一个物品），没有新建任务
    #[serde(default)]
    pub duplicate: bool,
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

/// 从 `saferoom://` 链接里挖出工坊 id 和类型。
///
/// 只认这两种（类型写在路径第一段，缺了就是格式不对，不再瞎猜）：
/// - `saferoom://item/2927231410` → 单个物品（扩展对物品页生成的链接）
/// - `saferoom://list/2927240371` → 合集（扩展对合集页生成的链接）
pub fn parse_link(url: &str) -> Option<DeepLink> {
    let raw = url.trim().trim_matches('"');
    let lower = raw.to_ascii_lowercase();
    let rest = if let Some(pos) = lower.find(&format!("{SCHEME}:")) {
        &raw[pos + SCHEME.len() + 1..]
    } else {
        raw
    };
    let body = rest.trim_start_matches('/');

    // 第一段路径决定类型；段后面（`<id>`、`<id>?x=1`）才是 id
    let (head, tail) = match body.split_once('/') {
        Some((head, tail)) => (head, tail),
        None => (body, ""),
    };
    let kind = match head.to_ascii_lowercase().as_str() {
        "item" | "mod" | "file" => LinkKind::Item,
        "list" | "collection" | "collections" => LinkKind::Collection,
        _ => return None,
    };

    let id = crate::workshop::parse_id(tail).or_else(|| first_digits(tail))?;
    // 工坊 id 至少 4 位；`saferoom://item/12` 这种明显是拼错的，别拿去请求
    if id.len() < 4 {
        return None;
    }
    Some(DeepLink { id, kind })
}

/// 兜底：从任意文本里抠出第一段至少 4 位的数字。
fn first_digits(text: &str) -> Option<String> {
    let digits: String = text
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

/// 转发结果。`Rejected` 表示对面接过链接但没接住（格式不对 / 入队失败），
/// 这种情况本进程不该再开一个空窗口去重复失败。
pub enum Forwarded {
    /// 已在运行的实例接住并处理完了
    Taken,
    /// 对面明确回绝（链接格式不对、入队失败）
    Rejected,
    /// 没有实例在跑，或握手失败：自己启动
    NoPeer,
}

/// 把链接交给已在运行的实例；没有实例或握手失败返回 [`Forwarded::NoPeer`]（那就自己启动）。
pub fn forward(link: &str) -> Forwarded {
    send_command(link)
}

/// 普通启动（不带链接）时，让已在跑的实例把窗口叫到前台。
///
/// 和深链共用同一条回环通道，只是命令换成保留字 `@activate`，不走链接解析。
pub fn activate_existing() -> bool {
    matches!(send_command("@activate"), Forwarded::Taken)
}

fn send_command(command: &str) -> Forwarded {
    let Some(info) = read_ipc() else {
        return Forwarded::NoPeer;
    };
    let addr = format!("127.0.0.1:{}", info.port);
    let Ok(target) = addr.parse() else {
        return Forwarded::NoPeer;
    };
    let Ok(mut stream) = TcpStream::connect_timeout(&target, Duration::from_millis(400)) else {
        // 上次是崩的，文件还在端口已死：当作没有实例
        let _ = std::fs::remove_file(ipc_file());
        return Forwarded::NoPeer;
    };
    let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(1)));
    if writeln!(stream, "{}", info.token).is_err() || writeln!(stream, "{command}").is_err() {
        return Forwarded::NoPeer;
    }

    let mut reply = String::new();
    let mut reader = BufReader::new(stream);
    match reader.read_line(&mut reply) {
        Ok(n) if n > 0 => match reply.trim() {
            "ok" => Forwarded::Taken,
            "bad" | "err" => Forwarded::Rejected,
            // "denied"（token 对不上）说明握手文件过期了，按没有实例处理
            _ => Forwarded::NoPeer,
        },
        _ => Forwarded::NoPeer,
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
    if link.trim() == "@activate" {
        // 第二次双击 exe：不在老实例里新建任何东西，只把它已有的窗口找回来。
        crate::tray::reveal(&app);
        let _ = writeln!(stream, "ok");
        return Ok(());
    }
    let Some(link) = parse_link(link.trim()) else {
        let _ = writeln!(stream, "bad");
        return Ok(());
    };

    // 先入队再回 ok：转发方拿到 ok 时任务已经在队列里，不会出现「点完没反应」
    match accept(&app, &link) {
        Ok(_) => {
            // 窗口可能收在托盘里：浏览器里点「用 SafeRoom 下载」应该把它叫出来，
            // 否则用户在托盘图标里找半天，不知道任务其实已经入队了
            crate::tray::reveal(&app);
            let _ = writeln!(stream, "ok");
        }
        Err(e) => {
            let _ = writeln!(stream, "err");
            crate::logs::warn("deeplink", format!("链接 {} 入队失败: {e}", link.id));
        }
    }
    Ok(())
}

/* ---------------- 接住链接 ---------------- */

/// 处理一条深链：入队 → 通知前端 → 后台补标题。
pub fn handle(app: &AppHandle, url: &str) -> AppResult<DeeplinkNotice> {
    let link = parse_link(url).ok_or_else(|| {
        AppError::InvalidPath(format!(
            "链接格式不对：{url}。应该是 saferoom://item/<物品ID> 或 saferoom://list/<合集ID>"
        ))
    })?;
    accept(app, &link)
}

fn accept(app: &AppHandle, link: &DeepLink) -> AppResult<DeeplinkNotice> {
    let workshop_id = link.id.as_str();
    crate::logs::info(
        "deeplink",
        format!(
            "收到浏览器深链：{workshop_id}（{}）",
            match link.kind {
                LinkKind::Collection => "合集",
                LinkKind::Item => "单个物品",
            }
        ),
    );

    // 故意不碰主窗口：用户在浏览器里排队下一堆 MOD 时，窗口被反复拎到前台会打断操作。
    // 静默入队，反馈交给桌面右下角的提醒（可在设置里关掉）。

    let settings = app.state::<crate::state::AppState>().settings().ok();

    match link.kind {
        // 链接说是合集：先占位入队，再解析子项；中文标题更晚一步后台补
        LinkKind::Collection => {
            let Some(settings) = settings else {
                return finish(
                    app,
                    DeeplinkNotice {
                        workshop_id: workshop_id.to_string(),
                        ok: false,
                        title: None,
                        error: Some("读不到设置（检查一下代理配置），无法展开合集".to_string()),
                        duplicate: false,
                    },
                );
            };
            accept_collection(app, workshop_id, &settings)
        }
        // 链接说是单个物品：直接入队，不做任何探测
        LinkKind::Item => accept_item(app, workshop_id),
    }
}

/// 单个物品：进队列，标题和封面后台补。
fn accept_item(app: &AppHandle, workshop_id: &str) -> AppResult<DeeplinkNotice> {
    let result = crate::downloads::quick_add(app, workshop_id, None, None, None, None);
    let notice = match result {
        Ok(outcome) => {
            let task = outcome.task;
            if outcome.created {
                // 队列里立刻有一条（标题先占位），真实标题和封面后台补
                spawn_meta_fill(app.clone(), task.key.clone(), workshop_id.to_string());
            } else {
                crate::logs::info(
                    "deeplink",
                    format!("{workshop_id} 已经在队列里了（{}），复用那条任务", task.key),
                );
            }
            DeeplinkNotice {
                workshop_id: workshop_id.to_string(),
                ok: true,
                title: Some(task.title),
                error: None,
                duplicate: !outcome.created,
            }
        }
        Err(e) => DeeplinkNotice {
            workshop_id: workshop_id.to_string(),
            ok: false,
            title: None,
            error: Some(e.to_string()),
            duplicate: false,
        },
    };

    finish(app, notice)
}

/// 合集深链：**先占位，后解析**，队列里只多一条合集任务。
///
/// 顺序很重要。解析要发两条跨境请求（合集子项 + 一份详情），以前是先解析完再
/// 入队，这 1–2 秒里队列里什么都不长，用户以为没点上，接着又点一次。所以现在
/// 第一步就把壳放进去（`工坊合集 <id>` + 「正在解析合集子项…」），解析回来再
/// 用 `fill_group` 把名字、封面、子项补上，然后照常派子任务。
///
/// 解析失败 / 不是合集 / 空合集：那条壳标成出错（`fail_group`），不留在队列里
/// 假装修行，也不静默消失——不然用户不知道刚才那一下去哪了。
fn accept_collection(
    app: &AppHandle,
    workshop_id: &str,
    settings: &crate::settings::Settings,
) -> AppResult<DeeplinkNotice> {
    // 第一步：占位。失败（读不到库 / 建不了目录）就没得谈，直接报错
    let placeholder = match crate::downloads::enqueue_group_placeholder(app, workshop_id, None) {
        Ok(outcome) => outcome,
        Err(e) => {
            return finish(
                app,
                DeeplinkNotice {
                    workshop_id: workshop_id.to_string(),
                    ok: false,
                    title: None,
                    error: Some(format!("加入下载队列失败：{e}")),
                    duplicate: false,
                },
            );
        }
    };
    let key = placeholder.task.key.clone();
    if !placeholder.created {
        // 上一次点的那条还在解析 / 还在下：不重复入队，也不重复解析
        crate::logs::info(
            "deeplink",
            format!("合集 {workshop_id} 已经在队列里了（{key}），复用那条任务"),
        );
        return finish(
            app,
            DeeplinkNotice {
                workshop_id: workshop_id.to_string(),
                ok: true,
                title: Some(placeholder.task.title),
                error: None,
                duplicate: true,
            },
        );
    }

    // 第二步：解析子项（两条请求），回来把壳补成真的
    match crate::workshop::collection_for_queue(workshop_id, settings) {
        Ok(Some(collection)) => {
            let name = if collection.title.trim().is_empty() {
                // 接口没给名字：保持占位名，中文名后台补
                placeholder.task.title.clone()
            } else {
                collection.title.trim().to_string()
            };
            if collection.items.is_empty() {
                // 只有链接合集的壳：里面确实没东西可下，得先点进那个合集
                let error = if collection.linked_count == 0 {
                    "这个合集里没有物品".to_string()
                } else {
                    format!(
                        "这个合集里只有 {} 个链接合集，没有可直接下载的物品，请在应用里逐个解析",
                        collection.linked_count
                    )
                };
                crate::downloads::fail_group(app, &key, &error);
                return finish(
                    app,
                    DeeplinkNotice {
                        workshop_id: collection.id.clone(),
                        ok: false,
                        title: Some(name),
                        error: Some(error),
                        duplicate: false,
                    },
                );
            }

            let count = collection.items.len();
            let items: Vec<crate::downloads::GroupItem> = collection
                .items
                .iter()
                .map(|item| crate::downloads::GroupItem {
                    workshop_id: item.id.clone(),
                    title: item.title.clone(),
                    thumb: item.preview_url.clone(),
                    bytes_total: item.bytes_total,
                })
                .collect();
            let filled = match crate::downloads::fill_group(
                app,
                &key,
                &name,
                collection.preview_url.as_deref(),
                items,
            ) {
                Ok(filled) => filled,
                Err(e) => {
                    crate::downloads::fail_group(app, &key, &format!("补全合集失败：{e}"));
                    return finish(
                        app,
                        DeeplinkNotice {
                            workshop_id: collection.id.clone(),
                            ok: false,
                            title: Some(name),
                            error: Some(format!("补全合集失败：{e}")),
                            duplicate: false,
                        },
                    );
                }
            };

            if filled {
                // 第三步（后台）：抓工坊网页换中文名，顺带补个更正式的封面
                spawn_collection_title_fill(
                    app.clone(),
                    key,
                    collection.id.clone(),
                    name.clone(),
                );
            }
            finish(
                app,
                DeeplinkNotice {
                    workshop_id: collection.id.clone(),
                    ok: true,
                    title: Some(if filled {
                        format!("合集「{name}」已加入下载队列（{count} 个文件）")
                    } else {
                        // 解析跑回来时占位那条已经被取消 / 移除了：子项不再派下去
                        format!("合集「{name}」的占位已不在队列里，未继续下载")
                    }),
                    error: None,
                    duplicate: !filled,
                },
            )
        }
        // 链接写着 list、接口说不是合集：别把人挡在门外，把占位的壳撤掉、按单件下
        Ok(None) => {
            crate::logs::warn(
                "deeplink",
                format!("{workshop_id} 用了 list 链接，但接口说不是合集，按单个物品处理"),
            );
            app.state::<crate::state::AppState>()
                .downloads
                .remove(&key);
            accept_item(app, workshop_id)
        }
        Err(e) => {
            crate::downloads::fail_group(app, &key, &format!("解析合集失败：{e}"));
            finish(
                app,
                DeeplinkNotice {
                    workshop_id: workshop_id.to_string(),
                    ok: false,
                    title: None,
                    error: Some(format!("解析合集失败：{e}")),
                    duplicate: false,
                },
            )
        }
    }
}

/// 后台把合集任务的名字换成中文（再顺手补个网页上的封面）。
///
/// 入队只等「有哪些子项」，中文标题要抓工坊网页（一条 GET，跨境还可能要过代理），
/// 是最慢也最不着急的一步。这里异步补：抓到了就改掉队列里那条任务的名字，
/// 抓不到（没代理 / 页面改版）就保持接口给的英文名。只为 UI 好看，失败了不吭声。
fn spawn_collection_title_fill(app: AppHandle, key: String, workshop_id: String, current: String) {
    std::thread::spawn(move || {
        let state = app.state::<crate::state::AppState>();
        let Ok(settings) = state.settings() else {
            return;
        };
        let Some((cn_title, preview)) = crate::workshop::collection_cn_meta(&workshop_id, &settings)
        else {
            return;
        };
        if cn_title == current {
            return;
        }
        let changed = state.downloads.update(&key, |task| {
            if !cn_title.trim().is_empty() {
                task.title = cn_title.clone();
                // 合集名两边都写：`group_name` 是没有 collection_id 时判重 / 显示用的
                task.group_name = Some(cn_title.clone());
            }
            if task.thumb.is_none() {
                task.thumb = preview.clone();
            }
        });
        if let Some(task) = changed {
            crate::logs::info(
                "deeplink",
                format!("合集 {workshop_id} 的中文名补上了：{cn_title}"),
            );
            let _ = app.emit(crate::downloads::EVENT, &task);
        }
    });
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
        let Ok(item) = crate::workshop::fetch(&workshop_id, &settings, None) else {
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
    use crate::workshop::LinkKind;

    #[test]
    fn 认得扩展的两种链接() {
        let item = parse_link("saferoom://item/2927231410").unwrap();
        assert_eq!(item.id, "2927231410");
        assert_eq!(item.kind, LinkKind::Item);

        let list = parse_link("saferoom://list/2927240371").unwrap();
        assert_eq!(list.id, "2927240371");
        assert_eq!(list.kind, LinkKind::Collection);
    }

    #[test]
    fn 大小写与尾巴容错() {
        assert_eq!(
            parse_link("SAFEROOM://Item/2927231410").unwrap().kind,
            LinkKind::Item
        );
        let quoted = parse_link("\"saferoom://list/2927240371?x=1\"").unwrap();
        assert_eq!(quoted.id, "2927240371");
        assert_eq!(quoted.kind, LinkKind::Collection);
        let trailing = parse_link("saferoom://item/2927231410/").unwrap();
        assert_eq!(trailing.id, "2927231410");
        // 同义路径也认
        assert_eq!(
            parse_link("saferoom://collection/2927240371").unwrap().kind,
            LinkKind::Collection
        );
        assert_eq!(
            parse_link("saferoom://mod/2927231410").unwrap().kind,
            LinkKind::Item
        );
    }

    #[test]
    fn 旧写法不再接受() {
        // 旧版扩展发的是这几类链接，已经不再兼容：类型写不出来就没法保证下对东西
        for raw in [
            "saferoom://2927231410",
            "saferoom://download?id=2927231410",
            "saferoom://download/?id=2927231410&x=1",
            "saferoom://l4d2/2927231410",
            "saferoom://open/mod/2927231410/",
        ] {
            assert!(parse_link(raw).is_none(), "{raw} 不该再被接受");
        }
    }

    #[test]
    fn 垃圾输入不瞎猜() {
        assert!(parse_link("saferoom://").is_none());
        assert!(parse_link("saferoom://item").is_none());
        assert!(parse_link("saferoom://item/").is_none());
        assert!(parse_link("saferoom://list/abc").is_none());
        assert!(parse_link("saferoom://item/12").is_none());
        assert!(parse_link("https://example.com/abc").is_none());
        assert!(parse_link("saferoom://l4d2/abc").is_none());
    }
}
