//! 本地加速：把 Steam 网页 / 工坊 / 图片域名的流量接管到本机反向代理。
//!
//! 组成：
//! - [`ca`]：本地根证书与按域名即时签发的叶子证书；
//! - [`hosts`]：带起止标记的 hosts 区块，可幂等写入与还原；
//! - [`proxy`]：本机 443 的 TLS 终止与上游转发（上游 ClientHello 不带真实域名 SNI）；
//! - [`helper`]：管理员辅助进程（改 hosts、装证书、刷 DNS，主进程退出后自动还原）；
//! - [`rules`]：域名白名单。
//!
//! 主进程本身不提权：启动代理（本机端口）在本进程完成，涉及系统目录的操作交给辅助进程。

mod ca;
mod helper;
mod hosts;
mod proxy;
mod rules;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::Serialize;
use tokio::sync::oneshot;

use crate::error::{AppError, AppResult};
use crate::state::AppState;

pub use helper::helper_main;

/// 本地反向代理监听的端口。hosts 只能改地址不能改端口，所以固定 443。
pub const DEFAULT_PORT: u16 = 443;

struct Runtime {
    port: u16,
    token: String,
    dir: PathBuf,
    started_at: u64,
    stats: Arc<proxy::Stats>,
    stop: Option<oneshot::Sender<()>>,
    join: Option<tokio::task::JoinHandle<()>>,
}

static RUNTIME: Mutex<Option<Runtime>> = Mutex::new(None);
/// 本地根证书所在目录。hosts 一旦被辅助进程改写，本程序发出的请求就必须立刻信任本地根证书，
/// 所以它在辅助进程拉起前就写入，而不是等 `RUNTIME` 就绪。
static TRUST_DIR: Mutex<Option<PathBuf>> = Mutex::new(None);
static LAST_ERROR: Mutex<Option<String>> = Mutex::new(None);
/// 串行化开启 / 关闭操作，避免连点开关时两套辅助进程互相覆盖 hosts。
static OPERATION: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// 返回给前端的本地加速状态。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AccelStatus {
    pub running: bool,
    pub port: u16,
    pub domains: Vec<String>,
    /// 根证书 SHA-256 指纹（大写、冒号分隔）；还没生成过证书时为 null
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

fn set_trust(dir: Option<PathBuf>) {
    if let Ok(mut slot) = TRUST_DIR.lock() {
        *slot = dir;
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
            None => (false, DEFAULT_PORT, None, 0, 0),
        },
        Err(_) => (false, DEFAULT_PORT, None, 0, 0),
    };
    let error = if running {
        None
    } else {
        let recorded = LAST_ERROR.lock().ok().and_then(|slot| slot.clone());
        match recorded {
            Some(err) => Some(err),
            None => {
                // 没在运行但 hosts 里还留着加速区块：多半是上次异常退出、辅助进程没来得及还原
                let residue = std::fs::read_to_string(hosts::system_hosts_path())
                    .ok()
                    .map(|text| hosts::has_block(&text))
                    .unwrap_or(false);
                residue.then(|| {
                    "检测到 hosts 中还残留上次的加速记录（可能是异常退出导致），重新开启再关闭即可还原"
                        .to_string()
                })
            }
        }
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

/// 本地加速当前是否真的在运行（本程序 HTTP 客户端据此决定是否信任本地根证书）。
pub fn is_running() -> bool {
    RUNTIME.lock().map(|guard| guard.is_some()).unwrap_or(false)
}

/// 开启本地加速：先生成本地根证书并启动本机代理，再请管理员辅助进程改 hosts、装证书。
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
    helper::clean_stale_files(&dir);

    let authority = Arc::new(ca::Authority::load_or_create(&dir)?);
    let upstream_proxy = state.settings()?.proxy_url();
    let cfg = proxy::ProxyConfig { upstream_proxy };
    let running = proxy::start_proxy(DEFAULT_PORT, authority.clone(), cfg)
        .await
        .map_err(|e| {
            set_error(Some(e.to_string()));
            e
        })?;

    let domains = domain_list();
    let (token, job_path) = match helper::write_job(&dir, std::process::id(), &domains, authority.sha1()) {
        Ok(pair) => pair,
        Err(err) => {
            let _ = running.stop.send(());
            set_error(Some(err.to_string()));
            return Err(err);
        }
    };
    if let Err(err) = helper::spawn_elevated_helper(&job_path) {
        let _ = running.stop.send(());
        let _ = std::fs::remove_file(&job_path);
        set_error(Some(err.clone()));
        return Err(AppError::other(err));
    }
    // 从这里起辅助进程随时可能改写 hosts：本程序 HTTP 客户端提前信任本地根证书
    set_trust(Some(dir.clone()));

    let result_path = helper::result_file(&dir, &token);
    let deadline = std::time::Instant::now() + Duration::from_secs(120);
    let mut result: Option<helper::HelperResult> = None;
    loop {
        if let Ok(bytes) = std::fs::read(&result_path) {
            if let Ok(parsed) = serde_json::from_slice::<helper::HelperResult>(&bytes) {
                result = Some(parsed);
                break;
            }
        }
        if std::time::Instant::now() >= deadline {
            break;
        }
        tokio::time::sleep(Duration::from_millis(150)).await;
    }

    match result {
        Some(parsed) if parsed.ok => {
            let stats = running.stats.clone();
            let port = running.port;
            if let Ok(mut guard) = RUNTIME.lock() {
                *guard = Some(Runtime {
                    port,
                    token,
                    dir: dir.clone(),
                    started_at: now_ms(),
                    stats,
                    stop: Some(running.stop),
                    join: Some(running.join),
                });
            }
            let _ = std::fs::remove_file(&result_path);
            crate::logs::info(
                "accel",
                format!("本地加速已开启：本机 {port} 端口，{} 个 Steam 域名", rules::DOMAINS.len()),
            );
            Ok(status(state))
        }
        other => {
            // 辅助进程可能还在等 UAC：留停止标记和删除 job 双保险，迟到的实例会自己回滚
            let _ = std::fs::write(helper::stop_file(&dir, &token), b"stop");
            let _ = std::fs::remove_file(&job_path);
            let _ = running.stop.send(());
            let _ = std::fs::remove_file(&result_path);
            set_trust(None);
            let msg = match other {
                Some(parsed) => parsed.error.unwrap_or_else(|| "管理员辅助进程执行失败".to_string()),
                None => "等待管理员授权超时（或授权框被关闭），本地加速没有开启".to_string(),
            };
            set_error(Some(msg.clone()));
            crate::logs::warn("accel", format!("本地加速开启失败：{msg}"));
            Err(AppError::other(msg))
        }
    }
}

/// 关闭本地加速：先让辅助进程还原 hosts 与证书，再停本机代理。
pub async fn stop(state: &AppState) -> AppResult<AccelStatus> {
    let _op = OPERATION.lock().await;
    let taken = RUNTIME.lock().ok().and_then(|mut guard| guard.take());
    let Some(rt) = taken else {
        set_trust(None);
        return Ok(status(state));
    };

    let _ = std::fs::write(helper::stop_file(&rt.dir, &rt.token), b"stop");
    let done_path = helper::done_file(&rt.dir, &rt.token);
    let deadline = std::time::Instant::now() + Duration::from_secs(8);
    let mut outcome: Option<helper::HelperResult> = None;
    while std::time::Instant::now() < deadline {
        if let Ok(bytes) = std::fs::read(&done_path) {
            if let Ok(parsed) = serde_json::from_slice::<helper::HelperResult>(&bytes) {
                outcome = Some(parsed);
                break;
            }
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    if let Some(sender) = rt.stop {
        let _ = sender.send(());
    }
    if let Some(join) = rt.join {
        join.abort();
    }
    let _ = std::fs::remove_file(helper::stop_file(&rt.dir, &rt.token));
    let _ = std::fs::remove_file(helper::done_file(&rt.dir, &rt.token));
    for name in [
        format!("helper-result-{}.json", rt.token),
        format!("accel-job-{}.json", rt.token),
    ] {
        let _ = std::fs::remove_file(rt.dir.join(name));
    }
    set_trust(None);

    match outcome {
        Some(parsed) if parsed.ok => {
            set_error(None);
            crate::logs::info("accel", "本地加速已关闭，hosts 与根证书已还原");
            Ok(status(state))
        }
        other => {
            let msg = match other {
                Some(parsed) => parsed.error.unwrap_or_else(|| "还原 hosts 或根证书失败".to_string()),
                None => "已停止本地代理，但没等到管理员进程的还原确认；请检查 hosts 与受信任根证书".to_string(),
            };
            set_error(Some(msg.clone()));
            crate::logs::warn("accel", format!("本地加速关闭异常：{msg}"));
            Err(AppError::other(msg))
        }
    }
}

/// 应用退出时调用：尽量等辅助进程还原完，但最多只等 2 秒。
///
/// 即使这里来不及，辅助进程也会在主进程消失后的一个轮询周期内发现并自行还原。
pub fn shutdown() {
    let taken = RUNTIME.lock().ok().and_then(|mut guard| guard.take());
    let Some(rt) = taken else {
        return;
    };
    let _ = std::fs::write(helper::stop_file(&rt.dir, &rt.token), b"stop");
    let done_path = helper::done_file(&rt.dir, &rt.token);
    let deadline = std::time::Instant::now() + Duration::from_secs(2);
    while std::time::Instant::now() < deadline && !done_path.exists() {
        std::thread::sleep(Duration::from_millis(50));
    }
    if let Some(sender) = rt.stop {
        let _ = sender.send(());
    }
    if let Some(join) = rt.join {
        join.abort();
    }
    let _ = std::fs::remove_file(helper::stop_file(&rt.dir, &rt.token));
    let _ = std::fs::remove_file(helper::done_file(&rt.dir, &rt.token));
    set_trust(None);
}

/// 本地加速运行时，给本程序自带的 ureq 客户端一份信任配置：
/// 公共根证书 + 本地根证书。这样 hosts 接管了 Steam 域名之后，
/// 工坊解析、订阅管理、封面抓取等本程序发起的请求才会信任本地代理出示的证书。
pub fn ureq_tls_config() -> Option<ureq::tls::TlsConfig> {
    let dir = TRUST_DIR.lock().ok()?.clone()?;
    let der = std::fs::read(ca::Authority::cert_file(&dir)).ok()?;
    let mut certs: Vec<ureq::tls::Certificate<'static>> = webpki_root_certs::TLS_SERVER_ROOT_CERTS
        .iter()
        .map(|c| ureq::tls::Certificate::from_der(c.as_ref()).to_owned())
        .collect();
    certs.push(ureq::tls::Certificate::from_der(&der).to_owned());
    Some(
        ureq::tls::TlsConfig::builder()
            .root_certs(ureq::tls::RootCerts::Specific(Arc::new(certs)))
            .build(),
    )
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
        // 不依赖 AppState：直接检查没有运行实例时的基本不变量
        assert!(!is_running());
        assert!(rules::DOMAINS.contains(&"steamcommunity.com"));
    }
}
