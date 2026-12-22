//! 下载出口：跟随网络设置 / 直连 / 代理 / IP 优选，四选一。
//!
//! 配置里存一份 `download_egress`（四档规范化值，老版本的两个布尔保留作迁移与镜像），
//! 界面一次只有一档成立：
//!
//! * 跟随——按「网络设置」的路由走：Steam 浏览加速开启且运行中 → 经本机加速代理；
//!   加速不可用 → 回退全局 HTTP 代理（开启时）→ 否则直连。
//! * 直连——不走代理也不用 Steam 浏览加速；不钉节点。
//! * 代理——固定走「网络设置」里保存的 HTTP 代理地址，不经过 Steam 浏览加速。
//! * IP 优选——直连并把 `cdn.steamusercontent.com` 钉到测速最快的节点上（需开启 IP 优选）。
//!
//! 另有 `accel` 标记：跟随网络设置且 Steam 浏览加速正在运行时请求实际走本机回环代理，
//! `describe()` 报「Steam 浏览加速」。
//!
//! 这几个状态严格互斥：关掉 Steam 浏览加速时，下载要能真正绕开它（`direct` / `proxy` / `cdn`
//! 由 `download_agent_for` 明确不套 `accel::ureq_accel()`），否则选 IP 优选也会被
//! 本机代理截走、钉 IP 不生效。
//!
//! 这份状态是为了**正在下载的任务**：线程每次取新分块前读一眼，出口变了就重建
//! 连接，不用整轮重来（每个分块本来就是独立的 Range 请求）。配置文件里那份是
//! 持久化的意图，这里是「此刻真的在用哪条路」。

use std::sync::{Mutex, OnceLock};

use crate::settings::{
    Settings, DOWNLOAD_EGRESS_CDN, DOWNLOAD_EGRESS_DIRECT, DOWNLOAD_EGRESS_PROXY,
};

/// 一次下载实际要用的出口。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Egress {
    /// 已解析好的 HTTP 代理地址；`None` = 没走 HTTP 代理。
    pub proxy: Option<String>,
    /// 是否钉 CDN 节点（和 `proxy`、`accel` 互斥）。
    pub cdn: bool,
    /// Steam 浏览加速正在运行：请求实际走本机回环加速代理（不是普通直连）。
    pub accel: bool,
}

impl Egress {
    /// 日志里的一行说明：「直连」「代理 127.0.0.1:7890」「Steam 浏览加速」「IP 优选」。
    ///
    /// 代理地址要先打码：调试窗口的日志会被截图发出去，带着密码不合适。
    pub fn describe(&self) -> String {
        match (&self.proxy, self.cdn, self.accel) {
            (Some(proxy), _, _) => format!("代理 {}", crate::workshop::mask_proxy(proxy)),
            (None, _, true) => "Steam 浏览加速".to_string(),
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
            // 独立开关关掉时没有节点池，退化为直连
            cdn: settings.ip_optimize,
            accel: false,
        },
        DOWNLOAD_EGRESS_DIRECT => Egress {
            proxy: None,
            cdn: false,
            accel: false,
        },
        // 代理：固定走已保存的 HTTP 代理地址，不经过 Steam 浏览加速
        DOWNLOAD_EGRESS_PROXY => Egress {
            proxy: crate::workshop::download_proxy(settings),
            cdn: false,
            accel: false,
        },
        // follow：跟随网络设置。Steam 相关下载优先走 Steam 浏览加速；
        // 加速没开或没跑起来就回退到全局 HTTP 代理，全局代理也没开则直连。
        _ => {
            let accel = settings.steam_accel && crate::accel::is_running();
            let proxy = if accel {
                None
            } else {
                crate::workshop::download_proxy(settings)
            };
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
///
/// 顺手把全局 HTTP 代理同步给正在运行的 Steam 浏览加速代理（作为非 Steam 隧道与
/// Steam 转发失败时的上游兜底），并按需维护优选 IP 池。
pub fn sync(settings: &Settings) {
    crate::accel::set_upstream_proxy(settings.proxy_url());
    if crate::cdn_ip::pool_needed(settings) {
        crate::cdn_ip::ensure_pool(settings);
    }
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
