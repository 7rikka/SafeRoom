//! Steam 浏览加速（原「本地加速」）：只接本程序自己的 HTTP 请求，不改系统网络配置。
//!
//! 组成：
//! - [`ca`]：本地根证书与按域名签发的叶子证书（只注入本程序 ureq 客户端的信任库）；
//! - [`proxy`]：本机回环上的正向代理（自动分配空闲端口），白名单 Steam 域名终止 TLS
//!   后转发（上游优先走优选 IP 池，失败再走 DoH / 系统解析与全局 HTTP 代理），
//!   其余域名只做透明隧道（配置了全局 HTTP 代理就经它出去，否则直连）；
//! - [`rules`]：域名白名单。
//!
//! 开启后，本程序的 `ureq` 客户端会把代理设为 `http://127.0.0.1:<端口>` 并信任本地根证书；
//! 不写 hosts、不占 443、不装系统根证书、不需要管理员权限，对浏览器 / Steam 客户端 /
//! 其他应用零影响。

mod ca;
mod proxy;
mod rules;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, RwLock};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::Serialize;
use tokio::sync::oneshot;

use crate::error::{AppError, AppResult};
use crate::state::AppState;

struct Runtime {
    port: u16,
    dir: PathBuf,
    started_at: u64,
    stats: Arc<proxy::Stats>,
    stop: Option<oneshot::Sender<()>>,
    join: Option<tokio::task::JoinHandle<()>>,
}

static RUNTIME: Mutex<Option<Runtime>> = Mutex::new(None);
static LAST_ERROR: Mutex<Option<String>> = Mutex::new(None);
/// 串行化开启 / 关闭操作，避免连点开关时出现两套代理。
static OPERATION: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// 全局 HTTP 代理地址（可带账号密码），加速代理用它来兜底转发 Steam 上游失败
/// 的请求、以及白名单外域名的透明隧道。改设置时由 `egress::sync` 动态更新，
/// 不需要重启加速代理。
static UPSTREAM_PROXY: OnceLock<Arc<RwLock<Option<String>>>> = OnceLock::new();

fn upstream_slot() -> &'static Arc<RwLock<Option<String>>> {
    UPSTREAM_PROXY.get_or_init(|| Arc::new(RwLock::new(None)))
}

/// 更新全局 HTTP 代理（`None` = 全局代理未开启，非 Steam 请求直连）。
pub fn set_upstream_proxy(url: Option<String>) {
    if let Ok(mut guard) = upstream_slot().write() {
        *guard = url;
    }
}

/// 返回给前端的 Steam 浏览加速状态。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AccelStatus {
    pub running: bool,
    pub port: u16,
    pub domains: Vec<String>,
    /// 本地证书 SHA-256 指纹（大写、冒号分隔）；还没生成过证书时为 null
    pub ca_fingerprint: Option<String>,
    /// 开启时间（毫秒时间戳）
    pub started_at: Option<u64>,
    pub requests: u64,
    pub failures: u64,
    /// 上一次开启 / 关闭失败的原因；成功后清空
    pub error: Option<String>,
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn accel_dir(state: &AppState) -> PathBuf {
    state
        .config_path()
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."))
        .join("accel")
}

fn set_error(err: Option<String>) {
    if let Ok(mut slot) = LAST_ERROR.lock() {
        *slot = err;
    }
}

fn domain_list() -> Vec<String> {
    rules::DOMAINS.iter().map(|d| (*d).to_string()).collect()
}

/// 当前状态快照（不触发任何系统操作）。
pub fn status(state: &AppState) -> AccelStatus {
    let dir = accel_dir(state);
    let ca_fingerprint = ca::Authority::load(&dir).ok().map(|a| a.sha256_display().to_string());
    let (running, port, started_at, requests, failures) = match RUNTIME.lock() {
        Ok(guard) => match guard.as_ref() {
            Some(rt) => (
                true,
                rt.port,
                Some(rt.started_at),
                rt.stats.requests.load(std::sync::atomic::Ordering::Relaxed),
                rt.stats.failures.load(std::sync::atomic::Ordering::Relaxed),
            ),
            None => (false, 0, None, 0, 0),
        },
        Err(_) => (false, 0, None, 0, 0),
    };
    let error = if running {
        None
    } else {
        LAST_ERROR.lock().ok().and_then(|slot| slot.clone())
    };
    AccelStatus {
        running,
        port,
        domains: domain_list(),
        ca_fingerprint,
        started_at,
        requests,
        failures,
        error,
    }
}

/// Steam 浏览加速当前是否真的在运行。
pub fn is_running() -> bool {
    RUNTIME.lock().map(|guard| guard.is_some()).unwrap_or(false)
}

/// 给本程序 `ureq` 客户端的一份加速配置：本地代理地址 + 信任本地证书的 TLS 设置。
///
/// 每次构造 agent 时现取：开启期间创建的客户端自动走本地代理，关闭后新客户端恢复原路由。
/// 这里不判断设置里的 `steam_accel` 开关——运行中的加速代理只会在开启时存在，
/// 关闭 / 启动失败时 `RUNTIME` 为空，调用方自然回退到全局代理或直连。
pub struct UreqAccel {
    pub proxy_url: String,
    pub tls: ureq::tls::TlsConfig,
}

/// Steam 浏览加速未运行时返回 `None`。
pub fn ureq_accel() -> Option<UreqAccel> {
    let (dir, port) = {
        let guard = RUNTIME.lock().ok()?;
        let rt = guard.as_ref()?;
        (rt.dir.clone(), rt.port)
    };
    let der = std::fs::read(ca::Authority::cert_file(&dir)).ok()?;
    let mut certs: Vec<ureq::tls::Certificate<'static>> = webpki_root_certs::TLS_SERVER_ROOT_CERTS
        .iter()
        .map(|c| ureq::tls::Certificate::from_der(c.as_ref()).to_owned())
        .collect();
    certs.push(ureq::tls::Certificate::from_der(&der).to_owned());
    let tls = ureq::tls::TlsConfig::builder()
        .root_certs(ureq::tls::RootCerts::Specific(Arc::new(certs)))
        .build();
    Some(UreqAccel { proxy_url: format!("http://127.0.0.1:{port}"), tls })
}

/// 开启 Steam 浏览加速：启动本机回环上的正向代理（自动分配空闲端口），无需管理员权限。
pub async fn start(state: &AppState) -> AppResult<AccelStatus> {
    let _op = OPERATION.lock().await;
    if is_running() {
        return Ok(status(state));
    }
    set_error(None);
    let dir = accel_dir(state);
    if let Err(err) = std::fs::create_dir_all(&dir) {
        let msg = format!("创建加速配置目录失败：{err}");
        set_error(Some(msg.clone()));
        return Err(AppError::other(msg));
    }

    // 上游出口：白名单 Steam 域名优先走优选 IP 池，其余域名与兜底走全局 HTTP 代理
    // （未开启全局代理就是 None，直接连接）。这里先按当前设置同步一次，之后改设置
    // 会由 `egress::sync` 动态更新同一个槽位。
    if let Ok(settings) = state.settings() {
        set_upstream_proxy(settings.proxy_url());
    }
    let authority = Arc::new(ca::Authority::load_or_create(&dir)?);
    let cfg = proxy::ProxyConfig { upstream_proxy: upstream_slot().clone() };
    let running = proxy::start_proxy(0, authority, cfg).await.map_err(|e| {
        set_error(Some(e.to_string()));
        e
    })?;
    let port = running.port;
    let stats = running.stats.clone();
    if let Ok(mut guard) = RUNTIME.lock() {
        *guard = Some(Runtime {
            port,
            dir,
            started_at: now_ms(),
            stats,
            stop: Some(running.stop),
            join: Some(running.join),
        });
    }
    crate::logs::info(
        "accel",
        format!(
            "Steam 浏览加速已开启：本程序代理 127.0.0.1:{port}，覆盖 {} 个 Steam 域名",
            rules::DOMAINS.len()
        ),
    );
    // 下载出口跟随网络设置时，运行中的下载线程要靠这份快照才知道该经 Steam 浏览加速
    if let Ok(settings) = state.settings() {
        crate::egress::sync(&settings);
    }
    Ok(status(state))
}

/// 关闭 Steam 浏览加速：停掉本机代理，后续新建的客户端恢复原来的代理 / 直连。
pub async fn stop(state: &AppState) -> AppResult<AccelStatus> {
    let _op = OPERATION.lock().await;
    let taken = RUNTIME.lock().ok().and_then(|mut guard| guard.take());
    if let Some(rt) = taken {
        if let Some(sender) = rt.stop {
            let _ = sender.send(());
        }
        if let Some(join) = rt.join {
            join.abort();
        }
        crate::logs::info("accel", "Steam 浏览加速已关闭");
    }
    if let Ok(settings) = state.settings() {
        crate::egress::sync(&settings);
    }
    set_error(None);
    Ok(status(state))
}

/// 应用退出时调用：停掉代理任务，不触碰任何系统设置。
pub fn shutdown() {
    let taken = RUNTIME.lock().ok().and_then(|mut guard| guard.take());
    if let Some(rt) = taken {
        if let Some(sender) = rt.stop {
            let _ = sender.send(());
        }
        if let Some(join) = rt.join {
            join.abort();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whitelist_domains_are_dedup_and_lowercase() {
        let list = domain_list();
        let mut sorted = list.clone();
        sorted.sort();
        sorted.dedup();
        assert_eq!(sorted.len(), list.len());
        assert!(list.iter().all(|d| rules::is_allowed(d)));
    }

    #[test]
    fn status_when_never_started_is_off() {
        assert!(!is_running());
        assert!(rules::DOMAINS.contains(&"steamcommunity.com"));
    }
}
