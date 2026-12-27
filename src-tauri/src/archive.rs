//! 压缩包识别（按文件头魔数，不轻信文件名）。
//!
//! 工坊上有些物品 `filename` 写着 `.vpk`，实际 CDN 给下来的却是 `.zip` / `.7z`
//! （例如工具包、整合包，甚至整份模组改造包）。只按扩展名判断会把这种文件当成
//! 损坏的 VPK 直接删掉；这里在读盘落库之前先嗅一遍魔数，认出压缩包后就按真实
//! 格式改名落盘，再在 MOD 列表里以「仅存档、不可推送」的受限形态展示。
//!
//! 只认魔数不认名字：拿一个 `.zip` 后缀的 VPK 也不会被误判成压缩包。

use std::fs::File;
use std::io::Read;
use std::path::Path;

/// 支持的压缩/归档格式。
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
    /// 允许出现在 MOD 库里的压缩包扩展名（扫描时先用它筛一遍，再核魔数）。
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

    /// 界面上显示的格式名。
    pub fn label(self) -> &'static str {
        match self {
            Self::Zip => "ZIP",
            Self::SevenZ => "7Z",
            Self::Rar => "RAR",
            Self::Gzip => "GZIP",
            Self::Bzip2 => "BZIP2",
            Self::Xz => "XZ",
            Self::Zstd => "ZSTD",
            Self::Tar => "TAR",
        }
    }

    /// 列表 / 详情 / 下载完成时的警告文案。
    pub fn warning(self) -> String {
        format!(
            "这是 {} 压缩包，仅作为下载存档展示，不支持推送到游戏。\
             解压后请先检查内容，不要随意运行压缩包中的可执行文件。",
            self.label()
        )
    }

    /// 从魔数识别；`.vpk` 头返回 `None`。
    pub fn from_magic(bytes: &[u8]) -> Option<Self> {
        if bytes.len() < 4 {
            return None;
        }
        // VPK: 34 12 AA 55 —— 明确排除，绝不当压缩包
        if bytes.starts_with(&[0x34, 0x12, 0xAA, 0x55]) {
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
        // POSIX tar 的 "ustar" 魔数固定在 offset 257
        if bytes.len() >= 262 && &bytes[257..262] == b"ustar" {
            return Some(Self::Tar);
        }
        None
    }

    /// 按扩展名认（供扫描先筛候选；真正的判定仍走 `sniff`）。
    pub fn of_ext(path: &Path) -> Option<Self> {
        let ext = path.extension()?.to_str()?.to_ascii_lowercase();
        match ext.as_str() {
            "zip" => Some(Self::Zip),
            "7z" => Some(Self::SevenZ),
            "rar" => Some(Self::Rar),
            "gz" => Some(Self::Gzip),
            "bz2" => Some(Self::Bzip2),
            "xz" => Some(Self::Xz),
            "zst" => Some(Self::Zstd),
            "tar" => Some(Self::Tar),
            _ => None,
        }
    }
}

/// 读文件头 512 字节嗅格式：只认魔数，扩展名不参与。
pub fn sniff(path: &Path) -> Option<ArchiveKind> {
    let mut f = File::open(path).ok()?;
    let mut buf = [0u8; 512];
    let n = f.read(&mut buf).ok()?;
    ArchiveKind::from_magic(&buf[..n])
}

/// 按扩展名或魔数（文件名没写对时）认出格式；扫描库条目用这个。
pub fn detect(path: &Path) -> Option<ArchiveKind> {
    // 扩展名对得上就直接信魔数：万一扩展名写错（`.vpk` 实为 zip），也靠嗅探兜住
    if ArchiveKind::of_ext(path).is_some() || is_vpk_ext(path) {
        return sniff(path);
    }
    None
}

fn is_vpk_ext(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("vpk"))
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
        assert_eq!(
            ArchiveKind::from_magic(b"Rar!\x1a\x07\x01\x00rest"),
            Some(ArchiveKind::Rar)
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
}
