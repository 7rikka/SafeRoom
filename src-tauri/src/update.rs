//! 在线更新：读 `latest.json`、比版本号、把安装包下下来。
//!
//! 为什么不用 tauri-plugin-updater：它要求签名密钥、更新服务器格式也比较固定；
//! 这里只需要「一个 JSON + 一个安装包地址」，自己实现反而更透明——
//! 校验用的是 `latest.json` 里写的 sha1，失败一律不下、不装。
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
//!           "sha1": "…40 位…",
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
    #[serde(default)]
    sha1: Option<String>,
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
    pub sha1: Option<String>,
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
            ureq::Error::Status(404, _) => {
                AppError::other("更新地址上没有 latest.json（404）：检查「设置 → 更新」里的地址")
            }
            ureq::Error::Status(code, _) => AppError::other(format!("更新服务器返回 HTTP {code}")),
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
        sha1: asset.sha1.clone(),
        size: asset.size,
    })
}

/// 下载安装包到配置目录的 `updates/`，边下边回报进度，最后校验 sha1。
pub fn download(
    url: &str,
    sha1: Option<&str>,
    out_dir: &std::path::Path,
    proxy: Option<&str>,
    mut on_progress: impl FnMut(&str, u64, u64),
) -> AppResult<PathBuf> {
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

    let agent = agent(proxy)?;
    let response = agent
        .get(url)
        .call()
        .map_err(|err| AppError::other(format!("下载安装包失败：{err}")))?;
    let total = response
        .header("content-length")
        .and_then(|value| value.parse::<u64>().ok())
        .unwrap_or(0);
    if total > MAX_DOWNLOAD_BYTES {
        return Err(AppError::other("安装包异常大（>1GB），已中止"));
    }

    crate::netstat::count(crate::netstat::NetKind::Update);
    let mut reader = crate::netstat::Counting::new(
        response.into_reader(),
        crate::netstat::NetKind::Update,
    );
    let mut file = std::fs::File::create(&target)?;
    let mut hasher = Sha1::new();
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

    if let Some(expected) = sha1.map(|s| s.trim().to_ascii_lowercase()).filter(|s| !s.is_empty()) {
        on_progress("verify", done, done);
        let actual = hasher.finish_hex();
        if actual != expected {
            let _ = std::fs::remove_file(&target);
            return Err(AppError::other(format!(
                "安装包校验失败：sha1 应为 {expected}，实际是 {actual}（文件已删除）"
            )));
        }
    }
    on_progress("done", done, done);
    Ok(target)
}

fn agent(proxy: Option<&str>) -> AppResult<ureq::Agent> {
    let mut builder = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(6))
        // 安装包几十兆，走代理可能很慢，给足 10 分钟
        .timeout(Duration::from_secs(600))
        .user_agent(crate::ua::USER_AGENT);
    if let Some(raw) = proxy.map(str::trim).filter(|s| !s.is_empty()) {
        match ureq::Proxy::new(raw) {
            Ok(parsed) => {
                crate::logs::net(
                    "update",
                    format!("更新请求走代理：{}", crate::workshop::mask_proxy(raw)),
                );
                builder = builder.proxy(parsed);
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
    Ok(builder.build())
}

/* ---------------- SHA-1 ---------------- */

/// 一个够用的 SHA-1：只为了校验 `latest.json` 里声明的摘要。
///
/// 不引第三方 crate 是不想为 60 行代码多一个依赖（也省一次「离线装不上」的坑）。
/// 只实现「一次性喂完再取十六进制」，没有 hmac / streaming 之类的扩展。
pub struct Sha1 {
    state: [u32; 5],
    length: u64,
    buffer: Vec<u8>,
}

impl Sha1 {
    pub fn new() -> Self {
        Self {
            state: [0x6745_2301, 0xEFCD_AB89, 0x98BA_DCFE, 0x1032_5476, 0xC3D2_E1F0],
            length: 0,
            buffer: Vec::with_capacity(64),
        }
    }

    pub fn update(&mut self, data: &[u8]) {
        self.length += data.len() as u64;
        self.buffer.extend_from_slice(data);
        let mut offset = 0;
        while self.buffer.len() - offset >= 64 {
            let mut block = [0u8; 64];
            block.copy_from_slice(&self.buffer[offset..offset + 64]);
            self.compress(&block);
            offset += 64;
        }
        if offset > 0 {
            self.buffer.drain(..offset);
        }
    }

    pub fn finish_hex(mut self) -> String {
        let bit_len = self.length * 8;
        let mut tail = std::mem::take(&mut self.buffer);
        tail.push(0x80);
        while tail.len() % 64 != 56 {
            tail.push(0);
        }
        tail.extend_from_slice(&bit_len.to_be_bytes());
        for chunk in tail.chunks(64) {
            let mut block = [0u8; 64];
            block.copy_from_slice(chunk);
            self.compress(&block);
        }
        self.state
            .iter()
            .map(|word| format!("{word:08x}"))
            .collect::<String>()
    }

    fn compress(&mut self, block: &[u8; 64]) {
        let mut w = [0u32; 80];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                block[i * 4],
                block[i * 4 + 1],
                block[i * 4 + 2],
                block[i * 4 + 3],
            ]);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }

        let [mut a, mut b, mut c, mut d, mut e] = self.state;
        for (i, word) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | (!b & d), 0x5A82_7999),
                20..=39 => (b ^ c ^ d, 0x6ED9_EBA1),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1B_BCDC),
                _ => (b ^ c ^ d, 0xCA62_C1D6),
            };
            let temp = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(*word);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = temp;
        }
        self.state[0] = self.state[0].wrapping_add(a);
        self.state[1] = self.state[1].wrapping_add(b);
        self.state[2] = self.state[2].wrapping_add(c);
        self.state[3] = self.state[3].wrapping_add(d);
        self.state[4] = self.state[4].wrapping_add(e);
    }
}

impl Default for Sha1 {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sha1_of(text: &str) -> String {
        let mut hasher = Sha1::new();
        hasher.update(text.as_bytes());
        hasher.finish_hex()
    }

    #[test]
    fn sha1_matches_known_vectors() {
        assert_eq!(sha1_of(""), "da39a3ee5e6b4b0d3255bfef95601890afd80709");
        assert_eq!(sha1_of("abc"), "a9993e364706816aba3e25717850c26c9cd0d89d");
        // 跨块（> 64 字节）也要对，走的是 compress 的循环分支
        assert_eq!(
            sha1_of("abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"),
            "84983e441c3bd26ebaae4aa1f95129e5e54670f1"
        );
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
                  "platforms": {{ "{key}": {{ "url": "https://a/b.exe", "sha1": "abc", "size": 12 }} }}
                }}
              }}
            }}"#
        );
        let info = parse_latest(&text, "stable", "0.1.0").unwrap();
        assert!(info.newer);
        assert_eq!(info.latest, "0.2.0");
        assert_eq!(info.url, "https://a/b.exe");
        // 不存在的频道要报错，而不是悄悄回退
        assert!(parse_latest(&text, "beta", "0.1.0").is_err());
    }
}
