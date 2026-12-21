//! 在线更新：读 `latest.json`、比版本号、把安装包下下来。
//!
//! 为什么不用 tauri-plugin-updater：它要求签名密钥、更新服务器格式也比较固定；
//! 这里只需要「一个 JSON + 一个安装包地址」，自己实现反而更透明——
//! 校验用的是 `latest.json` 里写的 **SHA-256**，缺了摘要或者对不上，一律不下、不装。
//!
//! 为什么不是 sha1：sha1 已经有可行的碰撞构造（两份内容不同、摘要相同），用来防
//! 「有人把安装包换掉」不够看；sha1 只能挡住传输损坏，而传输损坏本来就是 HTTPS
//! 在管的事。sha256 至少要求攻击者构造真正的原像。
//!
//! `latest.json` 约定（放在项目根，随便挂静态站或同一个 Worker 都行）：
//!
//! ```json
//! {
//!   "version": 1,
//!   "channels": {
//!     "stable": {
//!       "version": "0.2.0",
//!       "pubDate": "2026-01-01T00:00:00Z",
//!       "notes": "改了什么",
//!       "platforms": {
//!         "windows-x86_64": {
//!           "url": "https://example.com/SafeRoom_0.2.0_x64-setup.exe",
//!           "sha256": "…64 位小写十六进制…",
//!           "size": 12345678
//!         }
//!       }
//!     },
//!     "beta": { … 同结构 … }
//!   }
//! }
//! ```

use std::io::{Read, Write};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::error::{AppError, AppResult};

/// 没在设置里填地址时用的默认位置（和服务器中转同一个 Worker）
pub const DEFAULT_UPDATE_URL: &str = "https://server.l4d2game.workers.dev/latest.json";
/// 支持的两个频道
pub const CHANNELS: [&str; 2] = ["stable", "beta"];
const MAX_DOWNLOAD_BYTES: u64 = 1024 * 1024 * 1024;

#[derive(Debug, Deserialize)]
struct LatestFile {
    #[serde(default)]
    version: u32,
    channels: std::collections::BTreeMap<String, LatestChannel>,
}

#[derive(Debug, Deserialize)]
struct LatestChannel {
    version: String,
    #[serde(default, rename = "pubDate")]
    pub_date: Option<String>,
    #[serde(default)]
    notes: Option<String>,
    #[serde(default)]
    platforms: std::collections::BTreeMap<String, LatestAsset>,
}

#[derive(Debug, Deserialize)]
struct LatestAsset {
    url: String,
    /// SHA-256（64 位小写十六进制）。缺了就当不可信，下载时直接拒绝。
    #[serde(default)]
    sha256: Option<String>,
    #[serde(default)]
    size: Option<u64>,
}

/// 检查结果：前端拿它决定「弹不弹窗」
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateCheck {
    /// 当前程序版本
    pub current: String,
    /// 这次查的频道
    pub channel: String,
    /// 频道里最新的版本
    pub latest: String,
    /// 有没有新版本（latest > current）
    pub newer: bool,
    pub notes: Option<String>,
    pub published_at: Option<String>,
    pub url: String,
    pub sha256: Option<String>,
    pub size: Option<u64>,
}

/// 下载进度（事件 `update://progress` 的负载）
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateProgress {
    /// download / verify / done
    pub phase: String,
    pub done: u64,
    pub total: u64,
    /// 落盘路径（done 时才有值）
    pub path: Option<String>,
}

/// 这个平台在 `platforms` 里的键名
fn platform_key() -> String {
    let arch = if cfg!(target_arch = "aarch64") {
        "aarch64"
    } else {
        "x86_64"
    };
    let os = if cfg!(target_os = "windows") {
        "windows"
    } else if cfg!(target_os = "macos") {
        "darwin"
    } else {
        "linux"
    };
    format!("{os}-{arch}")
}

/// 版本号比较：按 `.` 拆成数字比，段数不齐的补 0。
///
/// 只认数字段（`0.2.1`），`-beta` 这类后缀先忽略——频道本身已经区分了稳定 / beta，
/// 再做一次预发布比较只会让「beta 频道装了 0.2.0-beta.2，稳定频道是 0.1.9」这类
/// 情况变得难解释。
pub fn is_newer(latest: &str, current: &str) -> bool {
    let parse = |raw: &str| -> Vec<u64> {
        raw.trim()
            .trim_start_matches('v')
            .split('-')
            .next()
            .unwrap_or("")
            .split('.')
            .map(|part| part.trim().parse::<u64>().unwrap_or(0))
            .collect()
    };
    let a = parse(latest);
    let b = parse(current);
    let len = a.len().max(b.len());
    for index in 0..len {
        let x = *a.get(index).unwrap_or(&0);
        let y = *b.get(index).unwrap_or(&0);
        if x != y {
            return x > y;
        }
    }
    false
}

/// 查一次更新。`current` 是当前程序版本（来自 tauri 的 package 版本）。
pub fn check(url: &str, channel: &str, proxy: Option<&str>, current: &str) -> AppResult<UpdateCheck> {
    let channel = if CHANNELS.contains(&channel) {
        channel.to_string()
    } else {
        "stable".to_string()
    };
    let agent = agent(proxy)?;
    let response = agent
        .get(url)
        .call()
        .map_err(|err| match err {
            ureq::Error::StatusCode(404) => {
                AppError::other("更新地址上没有 latest.json（404）：检查「设置 → 更新」里的地址")
            }
            ureq::Error::StatusCode(code) => {
                AppError::other(format!("更新服务器返回 HTTP {code}"))
            }
            other => AppError::other(format!("连不上更新服务器：{other}")),
        })?;
    let text = crate::netstat::try_read_text(response, crate::netstat::NetKind::Update)
        .map_err(|err| AppError::other(format!("读更新信息失败：{err}")))?;
    parse_latest(&text, &channel, current)
}

/// 解析 `latest.json`（单独拆出来，好写单测）。
pub fn parse_latest(text: &str, channel: &str, current: &str) -> AppResult<UpdateCheck> {
    let file: LatestFile = serde_json::from_str(text)
        .map_err(|err| AppError::other(format!("latest.json 格式不对：{err}")))?;
    if file.version != 0 && file.version != 1 {
        return Err(AppError::other(format!(
            "latest.json 协议版本 {} 不认识（本程序只认 1）",
            file.version
        )));
    }
    let entry = file
        .channels
        .get(channel)
        .ok_or_else(|| AppError::other(format!("latest.json 里没有「{channel}」频道")))?;
    let key = platform_key();
    let asset = entry.platforms.get(&key).ok_or_else(|| {
        AppError::other(format!(
            "「{}」频道里没有当前平台的安装包（{key}）",
            channel
        ))
    })?;

    Ok(UpdateCheck {
        current: current.to_string(),
        channel: channel.to_string(),
        latest: entry.version.clone(),
        newer: is_newer(&entry.version, current),
        notes: entry.notes.clone(),
        published_at: entry.pub_date.clone(),
        url: asset.url.clone(),
        sha256: asset.sha256.clone(),
        size: asset.size,
    })
}

/// 下载安装包到配置目录的 `updates/`，边下边回报进度，最后校验 sha256。
///
/// `sha256` 为空一律拒绝：没有摘要就没法确认「下到的确实是发布者那份」，装了等于
/// 盲目信任中间链路。宁可让用户看到一句明确的错误，也不要静默装一个来路不明的东西。
pub fn download(
    url: &str,
    sha256: Option<&str>,
    out_dir: &std::path::Path,
    proxy: Option<&str>,
    mut on_progress: impl FnMut(&str, u64, u64),
) -> AppResult<PathBuf> {
    let expected = sha256
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            AppError::other(
                "更新信息里没有 sha256 摘要，无法确认安装包来源，已拒绝下载。\
                 请发布者用新版本重新生成 latest.json（sha1 已不再接受）",
            )
        })?;
    std::fs::create_dir_all(out_dir)?;
    let file_name = url
        .rsplit('/')
        .next()
        .filter(|name| !name.is_empty() && !name.contains('?'))
        .unwrap_or("SafeRoom-update.exe")
        .to_string();
    // 只保留安全字符：URL 里带 `..` 或分隔符时不能跳出目标目录
    let file_name: String = file_name
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || "._-".contains(c) { c } else { '_' })
        .collect();
    let target = out_dir.join(if file_name.is_empty() {
        "SafeRoom-update.exe".to_string()
    } else {
        file_name
    });
    // 上一次更新留下的安装包没人会回来删：一次几十兆，用户装完就忘了。
    // 每次下载前把同目录里其它安装包清掉，只保留这次要写的这一份。
    prune_old_installers(out_dir, &target);

    let agent = agent(proxy)?;
    let response = agent
        .get(url)
        .call()
        .map_err(|err| AppError::other(format!("下载安装包失败：{err}")))?;
    let total = crate::netstat::header_str(&response, "content-length")
        .and_then(|value| value.parse::<u64>().ok())
        .unwrap_or(0);
    if total > MAX_DOWNLOAD_BYTES {
        return Err(AppError::other("安装包异常大（>1GB），已中止"));
    }

    crate::netstat::count(crate::netstat::NetKind::Update);
    let mut reader = crate::netstat::Counting::new(
        response.into_body().into_reader(),
        crate::netstat::NetKind::Update,
    );
    let mut file = std::fs::File::create(&target)?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 64 * 1024];
    let mut done = 0u64;
    let mut last = Instant::now();
    on_progress("download", 0, total);
    loop {
        let read = reader
            .read(&mut buffer)
            .map_err(|err| AppError::other(format!("下载中断：{err}")))?;
        if read == 0 {
            break;
        }
        file.write_all(&buffer[..read])?;
        hasher.update(&buffer[..read]);
        done += read as u64;
        if done > MAX_DOWNLOAD_BYTES {
            let _ = std::fs::remove_file(&target);
            return Err(AppError::other("安装包超过 1GB，已中止并删除"));
        }
        // 150ms 一报：几十毫秒一条事件会把界面刷爆，人眼也看不清
        if last.elapsed() >= Duration::from_millis(150) {
            last = Instant::now();
            on_progress("download", done, total.max(done));
        }
    }
    file.flush()?;
    drop(file);

    on_progress("verify", done, done);
    let actual = hex(&hasher.finalize());
    if actual != expected {
        let _ = std::fs::remove_file(&target);
        return Err(AppError::other(format!(
            "安装包校验失败：sha256 应为 {expected}，实际是 {actual}（文件已删除）"
        )));
    }
    on_progress("done", done, done);
    Ok(target)
}

/// 清掉更新目录里除 `keep` 之外的安装包。
///
/// 只认 exe/msi：配置目录的 `updates/` 里理论上只有安装包，但用户可能自己往里
/// 放东西（比如把安装包复制出来一份再改名），不能一把梭全删。
/// 失败一律忽略——清不掉只是多占几十兆，没理由因此阻断这次下载。
fn prune_old_installers(dir: &std::path::Path, keep: &std::path::Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path == keep || !path.is_file() {
            continue;
        }
        let is_installer = path
            .extension()
            .and_then(|ext| ext.to_str())
            .map(|ext| {
                let ext = ext.to_ascii_lowercase();
                ext == "exe" || ext == "msi"
            })
            .unwrap_or(false);
        if is_installer {
            let _ = std::fs::remove_file(&path);
        }
    }
}

/// 字节 → 小写十六进制。
fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

fn agent(proxy: Option<&str>) -> AppResult<ureq::Agent> {
    let mut builder = ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(6)))
        // 安装包几十兆，走代理可能很慢，给足 10 分钟（含读响应体）
        .timeout_global(Some(Duration::from_secs(600)))
        .user_agent(crate::ua::USER_AGENT);
    // 本地加速开启：请求交给本机加速代理（非白名单域名会透明隧道转发）
    if let Some(a) = crate::accel::ureq_accel() {
        let parsed = ureq::Proxy::new(&a.proxy_url)
            .map_err(|e| AppError::Proxy(format!("本地加速代理地址无效（{}）：{e}", a.proxy_url)))?;
        let config = builder.tls_config(a.tls).proxy(Some(parsed)).build();
        return Ok(ureq::Agent::new_with_config(config));
    }
    if let Some(raw) = proxy.map(str::trim).filter(|s| !s.is_empty()) {
        match ureq::Proxy::new(raw) {
            Ok(parsed) => {
                crate::logs::net(
                    "update",
                    format!("更新请求走代理：{}", crate::workshop::mask_proxy(raw)),
                );
                builder = builder.proxy(Some(parsed));
            }
            Err(err) => crate::logs::warn(
                "update",
                format!(
                    "代理地址用不了（{}）：{err}，这次按直连发",
                    crate::workshop::mask_proxy(raw)
                ),
            ),
        }
    }
    Ok(ureq::Agent::new_with_config(builder.build()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sha256_of(text: &str) -> String {
        let mut hasher = Sha256::new();
        hasher.update(text.as_bytes());
        hex(&hasher.finalize())
    }

    #[test]
    fn sha256_matches_known_vectors() {
        assert_eq!(
            sha256_of(""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_of("abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        // 跨块（> 64 字节）也要对，证明流式喂数据的分块没有丢字节
        assert_eq!(
            sha256_of("abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"),
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
        );
    }

    #[test]
    fn download_refuses_without_a_digest() {
        let dir = std::env::temp_dir().join(format!("saferoom-update-{}", std::process::id()));
        // 没有 sha256 就直接拒绝，连网络都不碰（url 是假的也不会走到请求）
        let err = download("https://example.invalid/x.exe", None, &dir, None, |_, _, _| {})
            .unwrap_err();
        assert!(err.to_string().contains("sha256"), "{err}");
        let err = download("https://example.invalid/x.exe", Some("   "), &dir, None, |_, _, _| {})
            .unwrap_err();
        assert!(err.to_string().contains("sha256"), "{err}");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn version_compare() {
        assert!(is_newer("0.2.0", "0.0.1"));
        assert!(is_newer("1.0.0", "0.99.99"));
        assert!(is_newer("0.1.10", "0.1.9"));
        assert!(!is_newer("0.1.0", "0.1.0"));
        assert!(!is_newer("0.0.9", "0.1.0"));
        assert!(is_newer("v1.2", "1.1.9"));
    }

    #[test]
    fn parses_latest_and_picks_platform() {
        let key = platform_key();
        let text = format!(
            r#"{{
              "version": 1,
              "channels": {{
                "stable": {{
                  "version": "0.2.0",
                  "pubDate": "2026-01-01T00:00:00Z",
                  "notes": "修了几个坑",
                  "platforms": {{ "{key}": {{ "url": "https://a/b.exe", "sha256": "abc", "size": 12 }} }}
                }}
              }}
            }}"#
        );
        let info = parse_latest(&text, "stable", "0.1.0").unwrap();
        assert!(info.newer);
        assert_eq!(info.latest, "0.2.0");
        assert_eq!(info.url, "https://a/b.exe");
        assert_eq!(info.sha256.as_deref(), Some("abc"));
        // 不存在的频道要报错，而不是悄悄回退
        assert!(parse_latest(&text, "beta", "0.1.0").is_err());
    }

    #[test]
    fn prune_keeps_only_the_current_installer() {
        let dir = std::env::temp_dir().join(format!(
            "saferoom-prune-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let keep = dir.join("SafeRoom_0.2.0_x64-setup.exe");
        std::fs::write(&keep, b"new").unwrap();
        std::fs::write(dir.join("SafeRoom_0.1.0_x64-setup.exe"), b"old").unwrap();
        std::fs::write(dir.join("SafeRoom_0.1.0_x64_en-US.msi"), b"old").unwrap();
        // 非安装包（用户自己放进来的东西）不该被清掉
        std::fs::write(dir.join("readme.txt"), b"keep me").unwrap();

        prune_old_installers(&dir, &keep);

        assert!(keep.exists(), "正在下载的这一份要保留");
        assert!(!dir.join("SafeRoom_0.1.0_x64-setup.exe").exists());
        assert!(!dir.join("SafeRoom_0.1.0_x64_en-US.msi").exists());
        assert!(dir.join("readme.txt").exists(), "非安装包不该被删");
        std::fs::remove_dir_all(&dir).ok();
    }
}
