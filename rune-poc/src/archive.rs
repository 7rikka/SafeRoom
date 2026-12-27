//! 按文件头魔数识别压缩包（对应主线 `l4d2::addons` 的压缩包存档展示）。
//!
//! 工坊有些物品 `filename` 写着 `.vpk`，实际 CDN 下发的是 `.zip` / `.7z` 等压缩包。
//! 只认扩展名会把这种文件当坏 VPK，这里嗅魔数后按真实格式落盘，并在 MOD 列表
//! 以「仅存档、不可推送」的受限形态展示，同时提示不要运行其中的可执行文件。

use std::fs::File;
use std::io::Read;
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArchiveKind {
    Zip,
    SevenZ,
    Rar,
    Gzip,
    Bzip2,
    Xz,
    Zstd,
    Tar,
}

impl ArchiveKind {
    pub const EXTS: &'static [&'static str] = &[
        "zip", "7z", "rar", "gz", "bz2", "xz", "zst", "tar",
    ];

    pub fn ext(self) -> &'static str {
        match self {
            Self::Zip => "zip",
            Self::SevenZ => "7z",
            Self::Rar => "rar",
            Self::Gzip => "gz",
            Self::Bzip2 => "bz2",
            Self::Xz => "xz",
            Self::Zstd => "zst",
            Self::Tar => "tar",
        }
    }

    pub fn warning(self) -> String {
        format!(
            "这是 {} 压缩包，仅作为下载存档展示，不支持推送到游戏。\
             解压后请先检查内容，不要随意运行压缩包中的可执行文件。",
            self.ext().to_ascii_uppercase()
        )
    }

    pub fn from_magic(bytes: &[u8]) -> Option<Self> {
        if bytes.len() < 4 || bytes.starts_with(&[0x34, 0x12, 0xAA, 0x55]) {
            return None;
        }
        if bytes.starts_with(&[0x50, 0x4B, 0x03, 0x04])
            || bytes.starts_with(&[0x50, 0x4B, 0x05, 0x06])
            || bytes.starts_with(&[0x50, 0x4B, 0x07, 0x08])
        {
            return Some(Self::Zip);
        }
        if bytes.starts_with(&[0x37, 0x7A, 0xBC, 0xAF, 0x27, 0x1C]) {
            return Some(Self::SevenZ);
        }
        if bytes.starts_with(&[0x52, 0x61, 0x72, 0x21, 0x1A, 0x07]) {
            return Some(Self::Rar);
        }
        if bytes.starts_with(&[0x1F, 0x8B, 0x08]) {
            return Some(Self::Gzip);
        }
        if bytes.starts_with(b"BZh") {
            return Some(Self::Bzip2);
        }
        if bytes.starts_with(&[0xFD, 0x37, 0x7A, 0x58, 0x5A, 0x00]) {
            return Some(Self::Xz);
        }
        if bytes.starts_with(&[0x28, 0xB5, 0x2F, 0xFD]) {
            return Some(Self::Zstd);
        }
        if bytes.len() >= 262 && &bytes[257..262] == b"ustar" {
            return Some(Self::Tar);
        }
        None
    }

}

/// 按扩展名拼安全警告文案（列表/详情/菜单共用）。
pub fn warning_of(ext: &str) -> String {
    format!(
        "这是 {} 压缩包，仅作为下载存档展示，不支持推送到游戏。\
         解压后请先检查内容，不要随意运行压缩包中的可执行文件。",
        ext.to_ascii_uppercase()
    )
}

/// 读文件头 512 字节嗅格式，只认魔数。
pub fn sniff(path: &Path) -> Option<ArchiveKind> {
    let mut f = File::open(path).ok()?;
    let mut buf = [0u8; 512];
    let n = f.read(&mut buf).ok()?;
    ArchiveKind::from_magic(&buf[..n])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sniffs_common_archives_and_rejects_vpk() {
        assert_eq!(ArchiveKind::from_magic(b"PK\x03\x04rest"), Some(ArchiveKind::Zip));
        assert_eq!(
            ArchiveKind::from_magic(b"7z\xbc\xaf\x27\x1crest"),
            Some(ArchiveKind::SevenZ)
        );
        assert_eq!(ArchiveKind::from_magic(&[0x34, 0x12, 0xAA, 0x55, 0, 0]), None);
        assert_eq!(ArchiveKind::from_magic(b"not an archive"), None);
    }

    #[test]
    fn detects_tar_magic_at_offset_257() {
        let mut buf = vec![0u8; 300];
        buf[257..262].copy_from_slice(b"ustar");
        assert_eq!(ArchiveKind::from_magic(&buf), Some(ArchiveKind::Tar));
    }

    #[test]
    fn warning_mentions_no_executables() {
        let w = warning_of("zip");
        assert!(w.contains("不支持推送到游戏"));
        assert!(w.contains("不要随意运行压缩包中的可执行文件"));
    }
}

