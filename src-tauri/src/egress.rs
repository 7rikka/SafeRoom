//! 下载出口：直连 / 代理 / IP 优选（三选一）。
//!
//! 配置里仍然是两个布尔（`download_via_proxy` + `download_cdn_optimize`），因为
//! 老版本写下的 `settings.json` 得能直接读。但界面上只暴露三档，一次只有一个成立：
//!
//! * 直连   —— 一个代理都不套，连 Windows 系统代理也不看；不钉节点。
//! * 代理   —— 用「网络代理」里那份地址，没填就跟系统代理走。
//! * IP 优选 —— 不套代理，把 `cdn.steamusercontent.com` 钉到测速最快的节点上。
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
    /// 已解析好的代理地址；`None` = 直连。
    pub proxy: Option<String>,
    /// 是否钉 CDN 节点（和 `proxy` 互斥）。
    pub cdn: bool,
}

impl Egress {
    /// 日志里的一行说明：「直连」「代理 127.0.0.1:7890」「IP 优选」。
    ///
    /// 代理地址要先打码：调试窗口的日志会被截图发出去，带着密码不合适。
    pub fn describe(&self) -> String {
        match (&self.proxy, self.cdn) {
            (Some(proxy), _) => format!("代理 {}", crate::workshop::mask_proxy(proxy)),
            (None, true) => "IP 优选".to_string(),
            (None, false) => "直连".to_string(),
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
    Egress {
        proxy: crate::workshop::download_proxy(settings),
        cdn: settings.download_cdn_optimize && !settings.download_via_proxy,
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
