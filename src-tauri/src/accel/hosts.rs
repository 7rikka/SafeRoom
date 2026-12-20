//! hosts 文件的接管与还原。
//!
//! 只维护一段带起止标记的独立区块：原有条目一个字节都不动，
//! 开启时先清掉旧区块再追加，关闭时整段移除。重复开启、重复关闭都是幂等的，
//! 即便上一次进程异常退出留下了残块，下一次开启/还原也能把它认出来。

use std::io;
use std::path::Path;

/// 区块起始标记（只含 ASCII，hosts 按 ANSI/UTF-8 写都安全）。
pub const BEGIN: &str = "# SafeRoom Local Accel BEGIN";
/// 区块结束标记。
pub const END: &str = "# SafeRoom Local Accel END";

/// 去掉文本里已有的加速区块（可有多段，全部清掉），其余行原样保留。
pub fn strip_block(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut inside = false;
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed == BEGIN {
            inside = true;
            continue;
        }
        if trimmed == END {
            inside = false;
            continue;
        }
        if inside {
            continue;
        }
        out.push_str(line);
        out.push('\n');
    }
    out
}

/// 生成要追加到 hosts 末尾的区块文本（每行 `127.0.0.1 <domain>`）。
pub fn render_block(domains: &[String]) -> String {
    let mut block = String::new();
    block.push_str(BEGIN);
    block.push('\n');
    for domain in domains {
        block.push_str("127.0.0.1 ");
        block.push_str(domain);
        block.push('\n');
    }
    block.push_str(END);
    block.push('\n');
    block
}

/// 文本里是否已经包含加速区块。
pub fn has_block(text: &str) -> bool {
    text.lines().any(|line| line.trim() == BEGIN)
}

/// 把区块写进 hosts 文本：先清旧区块，再在原内容后追加。
pub fn merge_hosts_text(original: &str, domains: &[String]) -> String {
    let mut base = strip_block(original);
    if !base.is_empty() && !base.ends_with('\n') {
        base.push('\n');
    }
    base.push_str(&render_block(domains));
    base
}

/// 从 hosts 文本里移除加速区块（没有区块时返回原文本）。
pub fn remove_hosts_text(original: &str) -> String {
    if !has_block(original) {
        return original.to_string();
    }
    strip_block(original)
}

/// 读取并重写 hosts 文件。
pub fn apply_to(path: &Path, domains: &[String]) -> io::Result<()> {
    let original = read_hosts(path)?;
    let merged = merge_hosts_text(&original, domains);
    std::fs::write(path, merged)
}

/// 从 hosts 文件里移除加速区块；返回是否真的改动了文件。
pub fn remove_from(path: &Path) -> io::Result<bool> {
    let original = read_hosts(path)?;
    if !has_block(&original) {
        return Ok(false);
    }
    std::fs::write(path, remove_hosts_text(&original))?;
    Ok(true)
}

/// 读 hosts 文件；文件不存在按空文件处理（测试目录里常见）。
fn read_hosts(path: &Path) -> io::Result<String> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(String::from_utf8_lossy(&bytes).into_owned()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(String::new()),
        Err(e) => Err(e),
    }
}

/// 系统 hosts 文件的默认位置。
#[cfg(windows)]
pub fn system_hosts_path() -> std::path::PathBuf {
    let root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".to_string());
    std::path::PathBuf::from(root)
        .join("System32")
        .join("drivers")
        .join("etc")
        .join("hosts")
}

#[cfg(not(windows))]
pub fn system_hosts_path() -> std::path::PathBuf {
    std::path::PathBuf::from("/etc/hosts")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_domains() -> Vec<String> {
        vec!["steamcommunity.com".to_string(), "api.steampowered.com".to_string()]
    }

    #[test]
    fn merge_keeps_original_entries() {
        let original = "127.0.0.1 localhost\n# custom line\n";
        let merged = merge_hosts_text(original, &sample_domains());
        assert!(merged.starts_with(original));
        assert!(merged.contains("127.0.0.1 steamcommunity.com"));
        assert!(merged.contains("127.0.0.1 api.steampowered.com"));
        assert!(merged.contains(END));
    }

    #[test]
    fn apply_is_idempotent_and_removal_restores() {
        let dir = std::env::temp_dir().join(format!("saferoom-accel-hosts-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("hosts");
        let original = "127.0.0.1 localhost\n";
        std::fs::write(&path, original).unwrap();

        apply_to(&path, &sample_domains()).unwrap();
        apply_to(&path, &sample_domains()).unwrap();
        let once = std::fs::read_to_string(&path).unwrap();
        assert_eq!(once.matches(BEGIN).count(), 1);
        assert_eq!(once.matches("127.0.0.1 steamcommunity.com").count(), 1);

        assert!(remove_from(&path).unwrap());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
        assert!(!remove_from(&path).unwrap());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn merge_replaces_stale_block_in_the_middle() {
        let stale = format!(
            "127.0.0.1 localhost\n{BEGIN}\n127.0.0.1 old.example\n{END}\n198.51.100.7 keep.example\n"
        );
        let merged = merge_hosts_text(&stale, &sample_domains());
        assert!(!merged.contains("old.example"));
        assert!(merged.contains("198.51.100.7 keep.example"));
        assert_eq!(merged.matches(BEGIN).count(), 1);
    }
}
