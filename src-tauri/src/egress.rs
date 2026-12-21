//! 下载出口：跟随网络出口 / 直连 / IP 优选，三选一。
//!
//! 配置里存一份 `download_egress`（三档规范化值，老版本的两个布尔保留作迁移与镜像），
//! 界面一次只有一档成立：
//!
//! * 跟随——按全局网络出口走：HTTP 代理模式经同一代理，本地加速模式经本机加速代理，
//!   无代理则直连。
//! * 直连——不走代理也不走本地加速；不钉节点。
//! * IP 优选——直连并把 `cdn.steamusercontent.com` 钉到测速最快的节点上。
//!
//! 另有 `accel` 标记：跟随全局且本地加速正在运行时请求实际走本机回环代理，
//! `describe()` 报「本地加速」。
//!
//! 这三个状态严格互斥：关掉本地加速时，下载要能真正绕开它（`direct` / `cdn` 两档
//! 由 `download_agent_for` 明确不套 `accel::ureq_accel()`），否则选 IP 优选也会被
//! 本机代理截走、钉 IP 不生效。
//!
//! 这份状态是为了**正在下载的任务**：线程每次取新分块前读一眼，出口变了就重建
//! 连接，不用整轮重来（每个分块本来就是独立的 Range 请求）。配置文件里那份是
//! 持久化的意图，这里是「此刻真的在用哪条路」。

use std::sync::{Mutex, OnceLock};

use crate::settings::{Settings, DOWNLOAD_EGRESS_CDN, DOWNLOAD_EGRESS_DIRECT};

/// 一次下载实际要用的出口。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Egress {
    /// 已解析好的 HTTP 代理地址；`None` = 没走 HTTP 代理。
    pub proxy: Option<String>,
    /// 是否钉 CDN 节点（和 `proxy`、`accel` 互斥）。
    pub cdn: bool,
    /// 本地加速正在运行：请求实际走本机回环加速代理（不是普通直连）。
    pub accel: bool,
}

impl Egress {
    /// 日志里的一行说明：「直连」「代理 127.0.0.1:7890」「IP 优选」。
    ///
    /// 代理地址要先打码：调试窗口的日志会被截图发出去，带着密码不合适。
    pub fn describe(&self) -> String {
        match (&self.proxy, self.cdn, self.accel) {
            (Some(proxy), _, _) => format!("代理 {}", crate::workshop::mask_proxy(proxy)),
            (None, _, true) => "本地加速".to_string(),
            (None, true, false) => "IP 优选".to_string(),
            (None, false, false) => "直连".to_string(),
        }
    }
}

static ACTIVE: OnceLock<Mutex<Option<Egress>>> = OnceLock::new();

fn cell() -> &'static Mutex<Option<Egress>> {
    ACTIVE.get_or_init(|| Mutex::new(None))
}

/// 按配置算出「应该用哪条路」。解析失败 / 没填地址都按直连处理：
/// 真正的错误会在解析直链那一步以更清楚的文案报出来。
pub fn of(settings: &Settings) -> Egress {
    match settings.effective_download_egress() {
        DOWNLOAD_EGRESS_CDN => Egress {
            proxy: None,
            cdn: true,
            accel: false,
        },
        DOWNLOAD_EGRESS_DIRECT => Egress {
            proxy: None,
            cdn: false,
            accel: false,
        },
        // follow：跟随全局网络出口
        _ => {
            let proxy = crate::workshop::download_proxy(settings);
            let accel = proxy.is_none() && crate::accel::is_running();
            Egress {
                proxy,
                cdn: false,
                accel,
            }
        }
    }
}

/// 配置变了之后同步一次。每次改设置都调（`mutate_settings` 里统一做），
/// 正在跑的下载线程下一块就会看到。
pub fn sync(settings: &Settings) {
    let next = of(settings);
    if let Ok(mut guard) = cell().lock() {
        *guard = Some(next);
    }
}

/// 线程取块前读的那份快照。`None` = 还没同步过（单测里直接调下载函数）。
pub fn get() -> Option<Egress> {
    cell().lock().ok().and_then(|guard| guard.clone())
}

/// 有全局快照就用全局的，没有才退回调用方手里那份配置。
pub fn get_or(settings: &Settings) -> Egress {
    get().unwrap_or_else(|| of(settings))
}
