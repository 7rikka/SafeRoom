//! 本地根证书与按域名即时签发的叶子证书。
//!
//! 根证书只在第一次开启加速时生成，私钥留在配置目录里，不上传、不外传；
//! 客户端信任它之后，才愿意接受本地反向代理出示的站点证书。
//! 叶子证书只对白名单域名签发，缓存到进程退出为止。

use std::path::{Path, PathBuf};

use rcgen::{
    BasicConstraints, Certificate, CertificateParams, DnType, ExtendedKeyUsagePurpose, IsCa,
    KeyPair, KeyUsagePurpose,
};
use rustls_pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};

use crate::error::{AppError, AppResult};

const CA_CERT_FILE: &str = "ca.cer";
const CA_PEM_FILE: &str = "ca.pem";
const CA_KEY_FILE: &str = "ca.key.pem";

/// 进程内持有的根证书材料。
pub struct Authority {
    ca_cert: Certificate,
    ca_key: KeyPair,
    /// 用于信任库与证书库安装的原始根证书 DER。
    ca_der: Vec<u8>,
    /// PEM 形式（给 curl 等外部排查用）。
    ca_pem: String,
    /// SHA-1 指纹（大写十六进制），证书库按它查找/删除。
    sha1: String,
    /// SHA-256 指纹（大写、冒号分隔），界面展示用。
    sha256_display: String,
}

impl std::fmt::Debug for Authority {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Authority")
            .field("sha1", &self.sha1)
            .field("sha256", &self.sha256_display)
            .finish()
    }
}

impl Authority {
    /// 从配置目录加载根证书；不存在或损坏就重新生成一套并落盘。
    pub fn load_or_create(dir: &Path) -> AppResult<Self> {
        std::fs::create_dir_all(dir)
            .map_err(|e| AppError::other(format!("创建加速配置目录失败：{e}")))?;
        let cert_path = dir.join(CA_CERT_FILE);
        let key_path = dir.join(CA_KEY_FILE);
        let pem_path = dir.join(CA_PEM_FILE);

        if let (Ok(der), Ok(key_pem)) = (std::fs::read(&cert_path), std::fs::read_to_string(&key_path))
        {
            if let Ok(authority) = Self::from_parts(dir, der, &key_pem) {
                return Ok(authority);
            }
        }

        let authority = Self::generate(dir)?;
        std::fs::write(&cert_path, &authority.ca_der)
            .map_err(|e| AppError::other(format!("写入根证书失败：{e}")))?;
        std::fs::write(&pem_path, &authority.ca_pem)
            .map_err(|e| AppError::other(format!("写入根证书 PEM 失败：{e}")))?;
        std::fs::write(&key_path, authority.ca_key.serialize_pem())
            .map_err(|e| AppError::other(format!("写入根证书私钥失败：{e}")))?;
        Ok(authority)
    }

    /// 只读加载：用于查询指纹、给本程序 HTTP 客户端拼接信任根。
    pub fn load(dir: &Path) -> AppResult<Self> {
        let der = std::fs::read(dir.join(CA_CERT_FILE))
            .map_err(|e| AppError::other(format!("读取根证书失败：{e}")))?;
        let key_pem = std::fs::read_to_string(dir.join(CA_KEY_FILE))
            .map_err(|e| AppError::other(format!("读取根证书私钥失败：{e}")))?;
        Self::from_parts(dir, der, &key_pem)
    }

    fn generate(dir: &Path) -> AppResult<Self> {
        let ca_key = KeyPair::generate().map_err(|e| AppError::other(format!("生成根证书密钥失败：{e}")))?;
        let mut params = CertificateParams::default();
        params.is_ca = IsCa::Ca(BasicConstraints::Constrained(0));
        params.key_usages = vec![KeyUsagePurpose::KeyCertSign, KeyUsagePurpose::CrlSign];
        params.distinguished_name.push(DnType::OrganizationName, "SafeRoom");
        params.distinguished_name.push(DnType::CommonName, "SafeRoom Local Accel Root CA");
        params.use_authority_key_identifier_extension = true;
        // 根证书固定 20 年有效期：重装/更新应用不用反复让用户确认信任
        let now = time::OffsetDateTime::now_utc();
        params.not_before = now - time::Duration::days(1);
        params.not_after = now + time::Duration::days(365 * 20);
        let ca_cert = params
            .self_signed(&ca_key)
            .map_err(|e| AppError::other(format!("签发根证书失败：{e}")))?;
        let ca_der = ca_cert.der().to_vec();
        let ca_pem = ca_cert.pem();
        let sha1 = sha1_hex(&ca_der);
        let sha256_display = sha256_display(&ca_der);
        let _ = dir;
        Ok(Self { ca_cert, ca_key, ca_der, ca_pem, sha1, sha256_display })
    }

    fn from_parts(_dir: &Path, der: Vec<u8>, key_pem: &str) -> AppResult<Self> {
        let ca_key = KeyPair::from_pem(key_pem)
            .map_err(|e| AppError::other(format!("根证书私钥解析失败：{e}")))?;
        let der_owned = CertificateDer::from(der.clone());
        let params = CertificateParams::from_ca_cert_der(&der_owned)
            .map_err(|e| AppError::other(format!("根证书解析失败：{e}")))?;
        let ca_cert = params
            .self_signed(&ca_key)
            .map_err(|e| AppError::other(format!("重建根证书签发器失败：{e}")))?;
        let ca_pem = pem_encode("CERTIFICATE", &der);
        let sha1 = sha1_hex(&der);
        let sha256_display = sha256_display(&der);
        Ok(Self { ca_cert, ca_key, ca_der: der, ca_pem, sha1, sha256_display })
    }

    /// 为白名单域名签发一张叶子证书，返回证书链（叶子 + 根）和 PKCS#8 私钥。
    pub fn issue_leaf(
        &self,
        host: &str,
    ) -> AppResult<(Vec<CertificateDer<'static>>, PrivateKeyDer<'static>)> {
        let leaf_key = KeyPair::generate()
            .map_err(|e| AppError::other(format!("生成叶子证书密钥失败：{e}")))?;
        let mut params = CertificateParams::new(vec![host.to_string()])
            .map_err(|e| AppError::other(format!("构造叶子证书参数失败：{e}")))?;
        params.distinguished_name.push(DnType::OrganizationName, "SafeRoom");
        params.distinguished_name.push(DnType::CommonName, host);
        params.is_ca = IsCa::NoCa;
        params.key_usages = vec![KeyUsagePurpose::DigitalSignature];
        params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
        params.use_authority_key_identifier_extension = true;
        let now = time::OffsetDateTime::now_utc();
        params.not_before = now - time::Duration::days(1);
        // 主流浏览器对叶子证书有效期的上限是 398 天，取 397 留一天余量
        params.not_after = now + time::Duration::days(397);
        let cert = params
            .signed_by(&leaf_key, &self.ca_cert, &self.ca_key)
            .map_err(|e| AppError::other(format!("签发叶子证书失败：{e}")))?;
        let leaf_der: CertificateDer<'static> = cert.der().clone();
        let ca_der: CertificateDer<'static> = CertificateDer::from(self.ca_der.clone());
        let key_der = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(leaf_key.serialize_der()));
        Ok((vec![leaf_der, ca_der], key_der))
    }

    pub fn sha1(&self) -> &str {
        &self.sha1
    }

    pub fn sha256_display(&self) -> &str {
        &self.sha256_display
    }

    #[cfg(test)]
    pub fn der(&self) -> &[u8] {
        &self.ca_der
    }

    #[cfg(test)]
    pub fn pem(&self) -> &str {
        &self.ca_pem
    }

    /// 根证书落盘文件名（证书库安装用）。
    pub fn cert_file(dir: &Path) -> PathBuf {
        dir.join(CA_CERT_FILE)
    }
}

fn pem_encode(label: &str, der: &[u8]) -> String {
    let mut b64 = String::new();
    let table = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    for chunk in der.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        b64.push(table[(b[0] >> 2) as usize] as char);
        b64.push(table[(((b[0] & 0x03) << 4) | (b[1] >> 4)) as usize] as char);
        b64.push(if chunk.len() > 1 { table[(((b[1] & 0x0f) << 2) | (b[2] >> 6)) as usize] as char } else { '=' });
        b64.push(if chunk.len() > 2 { table[(b[2] & 0x3f) as usize] as char } else { '=' });
    }
    let mut out = format!("-----BEGIN {label}-----\n");
    for line in b64.as_bytes().chunks(64) {
        out.push_str(std::str::from_utf8(line).unwrap_or(""));
        out.push('\n');
    }
    out.push_str(&format!("-----END {label}-----\n"));
    out
}

fn hex_upper(bytes: &[u8], sep: &str) -> String {
    let mut out = String::with_capacity(bytes.len() * 3);
    for (i, b) in bytes.iter().enumerate() {
        if i > 0 && !sep.is_empty() {
            out.push_str(sep);
        }
        out.push_str(&format!("{b:02X}"));
    }
    out
}

fn sha1_hex(der: &[u8]) -> String {
    use sha1_crate::{Digest, Sha1};
    let mut h = Sha1::new();
    h.update(der);
    hex_upper(&h.finalize(), "")
}

fn sha256_display(der: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    h.update(der);
    hex_upper(&h.finalize(), ":")
}

// -------- Windows 证书库 / DNS 缓存 --------

/// 把根证书安装进本机受信任根证书存储（需要管理员权限，由提权辅助进程调用）。
pub fn install_root(cert_file: &Path) -> Result<(), String> {
    let out = run_certutil(&["-addstore", "-f", "Root", &cert_file.to_string_lossy()])?;
    if out.status {
        Ok(())
    } else {
        Err(format!("导入受信任根证书失败：{}", out.text))
    }
}

/// 按 SHA-1 指纹从受信任根证书存储中移除根证书；已不存在也算成功。
pub fn remove_root(sha1: &str) -> Result<(), String> {
    let out = run_certutil(&["-delstore", "Root", sha1])?;
    if out.status || out.text.contains("0x80092012") || out.text.contains("not found") {
        Ok(())
    } else {
        Err(format!("移除受信任根证书失败：{}", out.text))
    }
}

struct CertutilOut {
    status: bool,
    text: String,
}

fn certutil_exe() -> PathBuf {
    let root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".to_string());
    let candidate = PathBuf::from(root).join("System32").join("certutil.exe");
    if candidate.exists() {
        candidate
    } else {
        PathBuf::from("certutil.exe")
    }
}

fn run_certutil(args: &[&str]) -> Result<CertutilOut, String> {
    #[cfg(not(windows))]
    {
        let _ = args;
        return Err("本地加速目前只支持 Windows".to_string());
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        use std::process::Command;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let output = Command::new(certutil_exe())
            .args(args)
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .map_err(|e| format!("无法调用 certutil：{e}"))?;
        let text = String::from_utf8_lossy(&output.stdout).into_owned()
            + &String::from_utf8_lossy(&output.stderr);
        Ok(CertutilOut { status: output.status.success(), text })
    }
}

/// 刷新系统 DNS 缓存（改完 hosts 后调用；失败不影响主流程）。
pub fn flush_dns() {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        use std::process::Command;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let _ = Command::new("ipconfig")
            .arg("/flushdns")
            .creation_flags(CREATE_NO_WINDOW)
            .output();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};

    fn temp_dir() -> PathBuf {
        static N: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!(
            "saferoom-accel-ca-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::SeqCst)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn generates_reuses_and_reloads() {
        let dir = temp_dir();
        let first = Authority::load_or_create(&dir).unwrap();
        let first_der = first.der().to_vec();
        let first_sha1 = first.sha1().to_string();
        assert_eq!(first_sha1.len(), 40);
        assert!(first.pem().starts_with("-----BEGIN CERTIFICATE-----"));
        assert_eq!(first.sha256_display().split(':').count(), 32);

        let second = Authority::load_or_create(&dir).unwrap();
        assert_eq!(second.der(), first_der.as_slice());
        assert_eq!(second.sha1(), first_sha1);

        let loaded = Authority::load(&dir).unwrap();
        assert_eq!(loaded.sha1(), first_sha1);
        assert!(std::fs::read_to_string(dir.join(CA_KEY_FILE)).unwrap().contains("PRIVATE KEY"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn issues_leaf_for_host() {
        let dir = temp_dir();
        let ca = Authority::load_or_create(&dir).unwrap();
        let (chain, key) = ca.issue_leaf("steamcommunity.com").unwrap();
        assert_eq!(chain.len(), 2);
        assert!(!chain[0].is_empty());
        assert_eq!(chain[1].as_ref(), ca.der());
        assert!(matches!(key, PrivateKeyDer::Pkcs8(_)));
        // 不同域名的叶子证书不同，但共用同一张根证书
        let (other, _) = ca.issue_leaf("store.steampowered.com").unwrap();
        assert_ne!(other[0], chain[0]);
        assert_eq!(other[1], chain[1]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
