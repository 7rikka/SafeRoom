//! 下载出口：直连 / 代理 / IP 优选（三选一）。
//!
//! 配置里仍然是两个布尔（`download_via_proxy` + `download_cdn_optimize`），因为
//! 老版本写下的 `settings.json` 得能直接读。但界面上只暴露三档，一次只有一个成立：
//!
//! * 直连   —— 一个代理都不套；不钉节点。
//! * 代理   —— 用设置里保存的 HTTP 代理地址（仅 HTTP 代理模式生效）。
//! * IP 优选 —— 不套代理，把 `cdn.steamusercontent.com` 钉到测速最快的节点上。
//!
//! 另有 `accel` 标记：本地加速正在运行时请求实际走本机回环代理，`describe()` 报「本地加速」。
//!
//! 代理和优选互斥是硬的：走代理时 resolver 看到的是代理主机，钉 IP 没有意义。
//!
//! 这份状态是为了**正在下载的任务**：线程每次取新分块前读一眼，出口变了就重建
//! 连接，不用整轮重来（每个分块本来就是独立的 Range 请求）。配置文件里那份是
//! 持久化的意图，这里是「此刻真的在用哪条路」。

use std::sync::{Mutex, OnceLock};

use crate::settings::Settings;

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
    let accel = crate::accel::is_running();
    Egress {
        proxy: crate::workshop::download_proxy(settings),
        // 本地加速开着时所有请求都进本机代理，钉节点没意义，也不再报「IP 优选」
        cdn: settings.download_cdn_optimize && !settings.download_via_proxy && !accel,
        accel,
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
