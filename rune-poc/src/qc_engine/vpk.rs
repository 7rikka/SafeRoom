//! VPK 归档只读解析。
//!
//! 结构（Valve Pak format）：
//!
//! ```text
//! [签名 u32 = 0x55AA1234]
//! [版本 u32 = 1 | 2]
//! [目录树大小 u32]            <- v1 头部 12 字节
//! [文件数据段大小 u32]         \
//! [归档 MD5 段大小 u32]        \  <- v2 额外 16 字节，头部共 28 字节
//! [其它 MD5 段大小 u32]        /
//! [签名段大小 u32]            /
//! [目录树：扩展名/路径/文件名 三级 C 字符串 + 每条目元数据]
//! [文件数据]
//! ```
//!
//! 这里只做读取，足够拿到 `addoninfo.txt`（包根目录，老工具也可能放 `scripts/`）与 `addonimage.jpg`。

use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use crate::error::{AppError, AppResult};
const VPK_SIGNATURE: u32 = 0x55AA_1234;
/// 条目数据与目录树在同一个 vpk 文件里时的特殊 archive 索引
const DIR_INDEX: u16 = 0x7FFF;
/// 目录树上限，防止损坏文件把内存吃光
const MAX_TREE_SIZE: u32 = 64 * 1024 * 1024;
/// 单个条目读取上限（只用于读文本/图片）
pub const MAX_ENTRY_READ: usize = 8 * 1024 * 1024;

/// 标准 CRC32（IEEE 802.3），写包时和校验时共用同一份实现。
pub(crate) fn crc32(bytes: &[u8]) -> u32 {
    crc32_update(0xFFFF_FFFF, bytes) ^ 0xFFFF_FFFF
}

/// 官方 `vpk.exe` 把文件名按系统 ANSI 代码页写进目录树（中文 Windows 即 GBK）。
/// 这里同样走 CP_ACP，避免自己拼一份 GBK 表还跟系统区域设置对不上。
pub(crate) fn encode_name_bytes(text: &str) -> Vec<u8> {
    #[cfg(windows)]
    {
        extern "system" {
            fn WideCharToMultiByte(
                code_page: u32,
                flags: u32,
                wide_str: *const u16,
                wide_len: i32,
                multi_byte_str: *mut u8,
                multi_byte_len: i32,
                default_char: *const u8,
                used_default_char: *mut i32,
            ) -> i32;
        }
        const CP_ACP: u32 = 0;
        let wide: Vec<u16> = text.encode_utf16().collect();
        unsafe {
            let len = WideCharToMultiByte(
                CP_ACP,
                0,
                wide.as_ptr(),
                wide.len() as i32,
                std::ptr::null_mut(),
                0,
                std::ptr::null(),
                std::ptr::null_mut(),
            );
            if len > 0 {
                let mut out = vec![0u8; len as usize];
                let written = WideCharToMultiByte(
                    CP_ACP,
                    0,
                    wide.as_ptr(),
                    wide.len() as i32,
                    out.as_mut_ptr(),
                    len,
                    std::ptr::null(),
                    std::ptr::null_mut(),
                );
                if written > 0 {
                    out.truncate(written as usize);
                    return out;
                }
            }
        }
    }
    text.as_bytes().to_vec()
}

/// 解包时先按 UTF-8 读（工坊包常见），再退回系统 ANSI 代码页读官方中文名。
pub(crate) fn decode_name_bytes(raw: &[u8]) -> String {
    if let Ok(text) = std::str::from_utf8(raw) {
        return text.to_string();
    }
    #[cfg(windows)]
    {
        extern "system" {
            fn MultiByteToWideChar(
                code_page: u32,
                flags: u32,
                multi_byte_str: *const u8,
                multi_byte_len: i32,
                wide_str: *mut u16,
                wide_len: i32,
            ) -> i32;
        }
        const CP_ACP: u32 = 0;
        unsafe {
            let len = MultiByteToWideChar(
                CP_ACP,
                0,
                raw.as_ptr(),
                raw.len() as i32,
                std::ptr::null_mut(),
                0,
            );
            if len > 0 {
                let mut wide = vec![0u16; len as usize];
                let written = MultiByteToWideChar(
                    CP_ACP,
                    0,
                    raw.as_ptr(),
                    raw.len() as i32,
                    wide.as_mut_ptr(),
                    len,
                );
                if written > 0 {
                    return String::from_utf16_lossy(&wide[..written as usize]);
                }
            }
        }
    }
    String::from_utf8_lossy(raw).into_owned()
}

/// 官方对编码后的名字做逐字节小写（含 GBK 字节流里的 ASCII 区间）。
pub(crate) fn lower_name_bytes(text: &str) -> Vec<u8> {
    let mut bytes = encode_name_bytes(text);
    for b in &mut bytes {
        b.make_ascii_lowercase();
    }
    bytes
}

#[derive(Debug, Clone)]
pub struct VpkEntry {
    /// 归档内相对路径，统一使用 `/`，例如 `scripts/addoninfo.txt`
    pub path: String,
    /// 目录树里记录的 CRC32（覆盖 `length` 那段数据，不含 preload）。
    /// 0 表示上传时没填，没法校验。
    pub crc: u32,
    pub archive_index: u16,
    pub offset: u32,
    pub length: u32,
    pub preload: Vec<u8>,
}

#[derive(Debug)]
pub struct VpkArchive {
    pub file: PathBuf,
    pub version: u32,
    header_size: u64,
    tree_size: u64,
    pub entries: Vec<VpkEntry>,
}

/// 校验结果摘要，用来在界面上说清「校验了什么、有多少内容」。
#[derive(Debug, Clone, Default)]
pub struct VpkVerify {
    /// 目录树里的条目总数
    pub entries: usize,
    /// 条目覆盖的数据量（不含目录树）
    pub data_bytes: u64,
    /// 实际比对过 CRC32 的条目数
    pub crc_checked: usize,
}

impl VpkArchive {
    /// 打开并解析 VPK 的目录树。
    pub fn open(path: impl AsRef<Path>) -> AppResult<Self> {
        let file = path.as_ref().to_path_buf();
        let mut f = File::open(&file)?;

        let mut head = [0u8; 28];
        let n = read_up_to(&mut f, &mut head)?;
        if n < 12 {
            return Err(AppError::parse("文件太小，不是有效的 VPK"));
        }

        let signature = u32::from_le_bytes([head[0], head[1], head[2], head[3]]);
        if signature != VPK_SIGNATURE {
            return Err(AppError::parse("VPK 签名不匹配（不是 VPK 文件）"));
        }

        let version = u32::from_le_bytes([head[4], head[5], head[6], head[7]]);
        let tree_size = u32::from_le_bytes([head[8], head[9], head[10], head[11]]);

        let header_size: u64 = match version {
            1 => 12,
            2 => 28,
            other => return Err(AppError::parse(format!("不支持的 VPK 版本: {other}"))),
        };

        if (n as u64) < header_size {
            return Err(AppError::parse("VPK 头部不完整"));
        }
        if tree_size == 0 || tree_size > MAX_TREE_SIZE {
            return Err(AppError::parse(format!("VPK 目录树大小异常: {tree_size}")));
        }

        let mut tree = vec![0u8; tree_size as usize];
        f.seek(SeekFrom::Start(header_size))?;
        f.read_exact(&mut tree)?;

        let entries = parse_tree(&tree)?;

        Ok(VpkArchive {
            file,
            version,
            header_size,
            tree_size: tree_size as u64,
            entries,
        })
    }

    /// 找到第一个路径后缀匹配的条目（大小写不敏感）。
    pub fn find(&self, suffix: &str) -> Option<&VpkEntry> {
        let needle = suffix.trim_start_matches('/').to_ascii_lowercase();
        self.entries.iter().find(|e| {
            let p = e.path.to_ascii_lowercase();
            p == needle || p.ends_with(&format!("/{needle}"))
        })
    }

    /// 按路径后缀读一份内容。**只给测试用**：生产代码要找某个文件得自己判断
    /// 落点（比如 `addoninfo.txt` 在包根目录还是 `scripts/`），后缀匹配会把两者
    /// 混成「谁先出现算谁」。
    #[cfg(test)]
    pub fn read_path(&self, suffix: &str) -> AppResult<Option<Vec<u8>>> {
        match self.find(suffix) {
            Some(entry) => Ok(Some(self.read_entry(entry)?)),
            None => Ok(None),
        }
    }

    /// 读取条目内容（preload 段 + 数据段拼接）。
    ///
    /// 有 [`MAX_ENTRY_READ`] 上限——这是「预览」用的读法，调用方会拿去做
    /// 文本解析或 base64，太大会把界面拖死。要整份落盘请用
    /// [`copy_entry_to`](Self::copy_entry_to)。
    ///
    /// 音频预览要放松这个上限（一首 15 MB 的 wav 是常态），用
    /// [`read_entry_max`](Self::read_entry_max)。
    pub fn read_entry(&self, entry: &VpkEntry) -> AppResult<Vec<u8>> {
        self.read_entry_max(entry, MAX_ENTRY_READ)
    }

    /// 同 [`read_entry`](Self::read_entry)，但上限由调用方给。
    ///
    /// 只有音频预览这么用：它本来就是要整段塞进 `<audio>` 的，8 MB 的通用上限
    /// 会把一首几十秒的 wav 挡在外面（用户看到的是「音频太大，没生成预览」）。
    pub fn read_entry_max(&self, entry: &VpkEntry, cap: usize) -> AppResult<Vec<u8>> {
        let mut out = entry.preload.clone();

        if entry.length > 0 {
            if entry.length as usize > cap {
                return Err(AppError::parse(format!(
                    "条目 {} 太大（{} 字节），超过 {} MB 的一次性读取上限",
                    entry.path,
                    entry.length,
                    cap / 1024 / 1024
                )));
            }

            let (pak_path, base) = if entry.archive_index == DIR_INDEX {
                (self.file.clone(), self.header_size + self.tree_size)
            } else {
                (self.pak_path(entry.archive_index)?, 0)
            };

            let mut f = File::open(&pak_path)?;
            f.seek(SeekFrom::Start(base + entry.offset as u64))?;
            let mut buf = vec![0u8; entry.length as usize];
            f.read_exact(&mut buf)?;
            out.extend_from_slice(&buf);
        }

        Ok(out)
    }

    /// 只读条目的一个字节区间。给 BSP 这种几十 MB 的大文件用：材质名只在
    /// 头部的 lump 表里，没必要把整张地图读进内存。
    ///
    /// `start + len` 越过条目末尾时按实际长度截断；`start` 越过末尾返回空。
    pub fn read_entry_range(&self, entry: &VpkEntry, start: u64, len: usize) -> AppResult<Vec<u8>> {
        let pre_len = entry.preload.len() as u64;
        let total = pre_len + entry.length as u64;
        if start >= total || len == 0 {
            return Ok(Vec::new());
        }
        let want = (len as u64).min(total - start);
        let mut out = Vec::with_capacity(want as usize);

        if start < pre_len {
            let from = start as usize;
            let to = (pre_len.min(start + want)) as usize;
            out.extend_from_slice(&entry.preload[from..to]);
        }
        if start + want > pre_len {
            let data_from = start.max(pre_len) - pre_len;
            let data_len = want - (start.max(pre_len) - start);
            if data_len > 0 {
                let (pak_path, base) = if entry.archive_index == DIR_INDEX {
                    (self.file.clone(), self.header_size + self.tree_size)
                } else {
                    (self.pak_path(entry.archive_index)?, 0)
                };
                let mut f = File::open(&pak_path)?;
                f.seek(SeekFrom::Start(base + entry.offset as u64 + data_from))?;
                let mut buf = vec![0u8; data_len as usize];
                f.read_exact(&mut buf)?;
                out.extend_from_slice(&buf);
            }
        }
        Ok(out)
    }

    /// 解包用：把条目内容**流式**写到 `out`，全程 256 KB 缓冲，不把文件读进内存。
    ///
    /// 这里不设体积上限——`length` 是 `u32`，本身封顶 4 GiB − 1。
    /// 「声明的长度超出了包内实际数据」由 [`verify_layout`](Self::verify_layout)
    /// 提前拦住，调用方应该先过一遍；真到读的时候才发现，说明文件在解包过程中被改了。
    pub fn copy_entry_to(&self, entry: &VpkEntry, out: &mut dyn Write) -> AppResult<u64> {
        let mut written = 0u64;

        if !entry.preload.is_empty() {
            out.write_all(&entry.preload)?;
            written += entry.preload.len() as u64;
        }
        if entry.length == 0 {
            return Ok(written);
        }

        let (pak_path, base) = if entry.archive_index == DIR_INDEX {
            (self.file.clone(), self.header_size + self.tree_size)
        } else {
            (self.pak_path(entry.archive_index)?, 0)
        };
        let mut f = File::open(&pak_path)?;
        f.seek(SeekFrom::Start(base + entry.offset as u64))?;
        written += std::io::copy(&mut f.take(entry.length as u64), out)?;
        Ok(written)
    }

    /// 把条目整份读进内存（VTF 解析这类非它不可的场合用）。
    ///
    /// 上限 1 GB：一次向系统要几十 GB 会直接把进程打死，还不如报错。
    /// 消息里不再写「跳过」——调用方拿到的是 `Err`，任务就是停了，没在继续。
    pub fn read_entry_unbounded(&self, entry: &VpkEntry) -> AppResult<Vec<u8>> {
        const HARD_LIMIT: u64 = 1024 * 1024 * 1024;
        if entry.length as u64 > HARD_LIMIT {
            return Err(AppError::parse(format!(
                "条目 {} 太大（{} 字节），超过 {} MB 的一次性读取上限",
                entry.path,
                entry.length,
                HARD_LIMIT / 1024 / 1024
            )));
        }
        let mut out = Vec::with_capacity(entry.preload.len() + entry.length as usize);
        out.extend_from_slice(&entry.preload);

        if entry.length > 0 {
            let (pak_path, base) = if entry.archive_index == DIR_INDEX {
                (self.file.clone(), self.header_size + self.tree_size)
            } else {
                (self.pak_path(entry.archive_index)?, 0)
            };
            let mut f = File::open(&pak_path)?;
            f.seek(SeekFrom::Start(base + entry.offset as u64))?;
            let mut buf = vec![0u8; entry.length as usize];
            f.read_exact(&mut buf)?;
            out.extend_from_slice(&buf);
        }
        Ok(out)
    }

    /// 结构校验：文件长度必须容得下头部 + 目录树，且每个条目都落在包内。
    ///
    /// 这一步能抓出「体积对但内容被截断」的下载——`open()` 只证明目录树能解析，
    /// 条目偏移越界是解析时看不出来的。
    pub fn verify_layout(&self) -> AppResult<VpkVerify> {
        let file_len = std::fs::metadata(&self.file)?.len();
        let base = self.header_size + self.tree_size;
        if file_len < base {
            return Err(AppError::parse(format!(
                "VPK 文件被截断：只有 {} 字节，头部+目录树就需要 {} 字节",
                file_len, base
            )));
        }
        let data_len = file_len - base;

        let mut data_bytes = 0u64;
        for entry in &self.entries {
            let own = entry.length as u64 + entry.preload.len() as u64;
            data_bytes += own;
            if entry.archive_index != DIR_INDEX || entry.length == 0 {
                continue;
            }
            let end = entry.offset as u64 + entry.length as u64;
            if end > data_len {
                return Err(AppError::parse(format!(
                    "VPK 内容不完整：条目 {} 需要读到第 {} 字节，文件只有 {} 字节的数据段",
                    entry.path, end, data_len
                )));
            }
        }

        Ok(VpkVerify {
            entries: self.entries.len(),
            data_bytes,
            crc_checked: 0,
        })
    }

    /// 内容校验：按目录树记录的 CRC32 逐个比对文件数据。
    ///
    /// 比 `verify_layout` 强得多——能发现内容被写坏（换页、磁盘错误、
    /// CDN 返回了错误的字节）但长度恰好对得上的情况。代价是把文件读一遍。
    /// 目录树里 `crc == 0` 的条目是上传者没填，跳过。
    pub fn verify_crc(&self) -> AppResult<VpkVerify> {
        self.verify_crc_with(&mut |_, _| {})
    }

    /// 同 [`verify_crc`](Self::verify_crc)，但边读边回报进度。
    ///
    /// 回调参数是（已校验字节，待校验总字节），分母只算真正要比 CRC 的那部分
    /// ——列进进度条得能走到 100%，而整个文件里还有目录树、preload、
    /// 上传者没填 CRC 的条目，拿文件长度当分母永远差一截。
    pub fn verify_crc_with(&self, on_progress: &mut dyn FnMut(u64, u64)) -> AppResult<VpkVerify> {
        let layout = self.verify_layout()?;

        let mut order: Vec<&VpkEntry> = self
            .entries
            .iter()
            .filter(|e| e.archive_index == DIR_INDEX && e.length > 0 && e.crc != 0)
            .collect();
        order.sort_by_key(|e| e.offset);

        let total: u64 = order.iter().map(|e| e.length as u64).sum();
        let mut done = 0u64;

        let base = self.header_size + self.tree_size;
        let mut file = File::open(&self.file)?;
        let mut buf = vec![0u8; 256 * 1024];
        let mut checked = 0usize;

        for entry in order {
            file.seek(SeekFrom::Start(base + entry.offset as u64))?;
            let mut crc = 0xFFFF_FFFFu32;
            let mut remain = entry.length as u64;
            while remain > 0 {
                let want = remain.min(buf.len() as u64) as usize;
                file.read_exact(&mut buf[..want])?;
                crc = crc32_update(crc, &buf[..want]);
                remain -= want as u64;
                done += want as u64;
                on_progress(done, total);
            }
            if crc ^ 0xFFFF_FFFF != entry.crc {
                return Err(AppError::parse(format!(
                    "VPK 内容校验失败：{} 的数据与目录树记录的 CRC32 不符，下载已损坏",
                    entry.path
                )));
            }
            checked += 1;
        }

        Ok(VpkVerify {
            crc_checked: checked,
            ..layout
        })
    }

    /// 分卷场景：`pak01_dir.vpk` -> `pak01_001.vpk`
    fn pak_path(&self, index: u16) -> AppResult<PathBuf> {        let name = self
            .file
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or_else(|| AppError::parse("VPK 文件名非法"))?;

        const SUFFIX: &str = "_dir.vpk";
        // 后缀是纯 ASCII，按字节切片是安全的
        if name.len() > SUFFIX.len() && name[name.len() - SUFFIX.len()..].eq_ignore_ascii_case(SUFFIX)
        {
            let stem = &name[..name.len() - SUFFIX.len()];
            Ok(self.file.with_file_name(format!("{stem}_{index:03}.vpk")))
        } else {
            Err(AppError::parse(format!(
                "找不到分卷 {index} 对应的 vpk 文件: {name}"
            )))
        }
    }
}

pub fn decode_text(bytes: &[u8]) -> String {
    const UTF8_BOM: [u8; 3] = [0xEF, 0xBB, 0xBF];
    let trimmed = bytes.strip_prefix(&UTF8_BOM).unwrap_or(bytes);
    if let Ok(text) = std::str::from_utf8(trimmed) {
        return text.replace('\u{feff}', "");
    }
    // 不是 UTF-8：工坊里的俄文改件/说明文件一多半是 CP1251（Windows 俄文），
    // 按 lossy 读整篇会变成一串 U+FFFD，看着就是「乱码」。先按 CP1251 试一遍，
    // 解出来以可读的西里尔字母为主就用它，否则老老实实退回 lossy（别猜错编码）。
    let cp = decode_cp1251(trimmed);
    if is_mostly_cyrillic(&cp) {
        return cp;
    }
    String::from_utf8_lossy(trimmed).replace('\u{feff}', "")
}

/// CP1251（Windows 俄文）高位字节的映射。0xC0~0xDF 是 А~Я，0xE0~0xFF 是 а~я，
/// 其余是俄文常用的标点/特殊字母；这两段用算的，省得抄错表。
fn cp1251_high(b: u8) -> char {
    match b {
        0x80 => 'Ђ',
        0x81 => 'Ѓ',
        0x82 => '‚',
        0x83 => 'ѓ',
        0x84 => '„',
        0x85 => '…',
        0x86 => '†',
        0x87 => '‡',
        0x88 => '€',
        0x89 => '‰',
        0x8A => 'Љ',
        0x8B => '‹',
        0x8C => 'Њ',
        0x8D => 'Ќ',
        0x8E => 'Ћ',
        0x8F => 'Џ',
        0x90 => 'ђ',
        0x91 => '‘',
        0x92 => '’',
        0x93 => '“',
        0x94 => '”',
        0x95 => '•',
        0x96 => '–',
        0x97 => '—',
        0x98 => ' ',
        0x99 => '™',
        0x9A => 'љ',
        0x9B => '›',
        0x9C => 'њ',
        0x9D => 'ќ',
        0x9E => 'ћ',
        0x9F => 'џ',
        0xA0 => ' ',
        0xA1 => 'Ў',
        0xA2 => 'ў',
        0xA3 => 'Ј',
        0xA4 => '¤',
        0xA5 => 'Ґ',
        0xA6 => '¦',
        0xA7 => '§',
        0xA8 => 'Ё',
        0xA9 => '©',
        0xAA => 'Є',
        0xAB => '«',
        0xAC => '¬',
        0xAD => '-',
        0xAE => '®',
        0xAF => 'Ї',
        0xB0 => '°',
        0xB1 => '±',
        0xB2 => 'І',
        0xB3 => 'і',
        0xB4 => 'ґ',
        0xB5 => 'µ',
        0xB6 => '¶',
        0xB7 => '·',
        0xB8 => 'ё',
        0xB9 => '№',
        0xBA => 'є',
        0xBB => '»',
        0xBC => 'ј',
        0xBD => 'Ѕ',
        0xBE => 'ѕ',
        0xBF => 'ї',
        0xC0..=0xDF => char::from_u32(0x410 + u32::from(b - 0xC0)).unwrap_or('?'),
        _ => char::from_u32(0x430 + u32::from(b - 0xE0)).unwrap_or('?'),
    }
}

fn decode_cp1251(bytes: &[u8]) -> String {
    bytes
        .iter()
        .map(|&b| if b < 0x80 { b as char } else { cp1251_high(b) })
        .collect()
}

/// 解出来是不是「一篇俄文」：非空白字符里至少四成是西里尔字母。
///
/// 只拿 ASCII 当分母的另一半——CP1251 里的 «» – — № 这些标点既不是 ASCII 也不是
/// 西里尔，算进去只会把一篇正常俄文压到阈值以下；中文/日文被硬按 CP1251 解出来
/// 是一串西里尔字母，这条规则分不出来，但比整篇 U+FFFD 强。
fn is_mostly_cyrillic(text: &str) -> bool {
    let mut cyr = 0usize;
    let mut ascii = 0usize;
    for c in text.chars() {
        if c.is_whitespace() || c.is_control() {
            continue;
        }
        if ('\u{400}'..='\u{4FF}').contains(&c) {
            cyr += 1;
        } else if c.is_ascii() {
            ascii += 1;
        }
    }
    cyr > 0 && cyr * 10 >= (cyr + ascii) * 4
}

/// 目录树解析。所有字符串都是 NUL 结尾，末级以空串结束。
fn parse_tree(tree: &[u8]) -> AppResult<Vec<VpkEntry>> {
    let mut entries = Vec::new();
    let mut pos = 0usize;

    while let Some(ext_raw) = read_cstr_bytes(tree, &mut pos)? {
        if ext_raw.is_empty() {
            break;
        }
        // 扩展名 `_dir` 表示这是分卷目录文件本身，不含真实文件
        let skip_ext = bytes_eq_ignore_ascii_case(&ext_raw, b"_dir");
        let ext = decode_name_bytes(&ext_raw);
        // 官方把无扩展名写成单个空格，不能当成真的后缀拼回去。
        //
        // 早先这里还排除了 `vpk`（`!ext.eq_ignore_ascii_case("vpk")`），理由大概是
        // 「`_dir.vpk` 是分卷」，可分卷已经在上面按 `_dir` 跳过了；目录树里的扩展名
        // 就是真的扩展名，包中包（作者把整个 `.vpk` 塞进包里）完全合法。排除它的
        // 后果是列表里显示成 `teddy`、`pak01_002`，还被当成「普通文件」分类。
        let has_ext = !ext.trim().is_empty();

        while let Some(dir_raw) = read_cstr_bytes(tree, &mut pos)? {
            if dir_raw.is_empty() {
                break;
            }
            // 根目录既可能是空串，也可能是单个空格
            let dir = decode_name_bytes(&dir_raw);
            let dir = if dir.trim().is_empty() {
                String::new()
            } else {
                dir.trim_end_matches('/').to_string()
            };

            while let Some(name_raw) = read_cstr_bytes(tree, &mut pos)? {
                if name_raw.is_empty() {
                    break;
                }
                let name = decode_name_bytes(&name_raw);

                let crc = read_u32(tree, &mut pos)?;
                let preload_bytes = read_u16(tree, &mut pos)?;
                let archive_index = read_u16(tree, &mut pos)?;
                let offset = read_u32(tree, &mut pos)?;
                let length = read_u32(tree, &mut pos)?;
                let terminator = read_u16(tree, &mut pos)?;
                if terminator != 0xFFFF {
                    return Err(AppError::parse("VPK 条目终止符无效，文件可能已损坏"));
                }

                let preload_len = preload_bytes as usize;
                let preload = tree
                    .get(pos..pos + preload_len)
                    .ok_or_else(|| AppError::parse("VPK preload 数据越界"))?
                    .to_vec();
                pos += preload_len;

                if skip_ext {
                    continue;
                }

                let mut path = if dir.is_empty() {
                    name
                } else {
                    format!("{dir}/{name}")
                };
                if has_ext {
                    path.push('.');
                    path.push_str(&ext);
                }

                entries.push(VpkEntry {
                    path,
                    crc,
                    archive_index,
                    offset,
                    length,
                    preload,
                });
            }
        }
    }

    Ok(entries)
}

fn bytes_eq_ignore_ascii_case(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len()
        && a.iter()
            .zip(b)
            .all(|(x, y)| x.eq_ignore_ascii_case(y))
}

fn read_cstr_bytes(buf: &[u8], pos: &mut usize) -> AppResult<Option<Vec<u8>>> {
    if *pos >= buf.len() {
        return Ok(None);
    }
    let start = *pos;
    while *pos < buf.len() && buf[*pos] != 0 {
        *pos += 1;
    }
    let raw = buf[start..*pos].to_vec();
    if *pos >= buf.len() {
        // 没有结尾 NUL，按到末尾处理
        *pos = buf.len();
        return Ok(Some(raw));
    }
    *pos += 1;
    Ok(Some(raw))
}

fn read_u16(buf: &[u8], pos: &mut usize) -> AppResult<u16> {
    let slice = buf
        .get(*pos..*pos + 2)
        .ok_or_else(|| AppError::parse("VPK 目录树数据被截断"))?;
    *pos += 2;
    Ok(u16::from_le_bytes([slice[0], slice[1]]))
}

fn read_u32(buf: &[u8], pos: &mut usize) -> AppResult<u32> {
    let slice = buf
        .get(*pos..*pos + 4)
        .ok_or_else(|| AppError::parse("VPK 目录树数据被截断"))?;
    *pos += 4;
    Ok(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

fn read_up_to(f: &mut File, buf: &mut [u8]) -> AppResult<usize> {
    let mut filled = 0usize;
    while filled < buf.len() {
        let n = f.read(&mut buf[filled..])?;
        if n == 0 {
            break;
        }
        filled += n;
    }
    Ok(filled)
}

/// CRC32（IEEE 802.3，和 VPK 目录树里存的是同一个算法）。
const CRC_TABLE: [u32; 256] = {
    let mut table = [0u32; 256];
    let mut i = 0;
    while i < 256 {
        let mut crc = i as u32;
        let mut bit = 0;
        while bit < 8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
            bit += 1;
        }
        table[i] = crc;
        i += 1;
    }
    table
};

fn crc32_update(crc: u32, data: &[u8]) -> u32 {
    let mut value = crc;
    for &byte in data {
        value = (value >> 8) ^ CRC_TABLE[((value ^ byte as u32) & 0xFF) as usize];
    }
    value
}

/// 测试用的最小 VPK 构造器。
///
/// 放在 `mod tests` 外面是为了让 `workshop` 的校验测试也能用同一份夹具——
/// 校验逻辑要么有一个真 VPK 才测得动，要么就只剩「函数能编译」这种假测试。
#[cfg(test)]
pub(crate) mod fixtures {
    use super::*;

    /// 构造一个最小可用的 VPK（v1，单归档、无 preload 数据）。
    ///
    /// 条目为 `(扩展名, 目录, 文件名, 内容)`，目录传 `""` 表示根目录。
    /// 目录树严格按 Valve 的三层结构写：扩展名 → 目录 → 文件名，
    /// 每一层都用空串结束（所以每个分组的末尾是两个连续 NUL）。
    pub(crate) fn build_vpk(entries: &[(&str, &str, &str, &[u8])]) -> Vec<u8> {
        type Names<'a> = Vec<(&'a str, &'a [u8])>;
        type Dirs<'a> = Vec<(&'a str, Names<'a>)>;
        type Exts<'a> = Vec<(&'a str, Dirs<'a>)>;

        let mut exts: Exts = Vec::new();
        for &(ext, dir, name, bytes) in entries {
            let gi = match exts.iter().position(|(e, _)| *e == ext) {
                Some(i) => i,
                None => {
                    exts.push((ext, Vec::new()));
                    exts.len() - 1
                }
            };
            let dirs = &mut exts[gi].1;
            let di = match dirs.iter().position(|(d, _)| *d == dir) {
                Some(i) => i,
                None => {
                    dirs.push((dir, Vec::new()));
                    dirs.len() - 1
                }
            };
            dirs[di].1.push((name, bytes));
        }

        let mut tree = Vec::new();
        let mut data: Vec<u8> = Vec::new();

        for (ext, dirs) in exts {
            tree.extend_from_slice(ext.as_bytes());
            tree.push(0);
            for (dir, names) in dirs {
                // 根目录按 Valve 的写法用单个空格；空串是目录列表的终止符
                let dir_token = if dir.is_empty() { " " } else { dir };
                tree.extend_from_slice(dir_token.as_bytes());
                tree.push(0);
                for (name, bytes) in names {
                    tree.extend_from_slice(name.as_bytes());
                    tree.push(0);
                    // 写真实的 CRC32：校验功能就是靠它发现内容被写坏的
                    let crc = crc32_update(0xFFFF_FFFF, bytes) ^ 0xFFFF_FFFF;
                    tree.extend_from_slice(&crc.to_le_bytes());
                    tree.extend_from_slice(&0u16.to_le_bytes()); // preload 字节数
                    tree.extend_from_slice(&0x7FFFu16.to_le_bytes()); // archive index
                    tree.extend_from_slice(&(data.len() as u32).to_le_bytes());
                    tree.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
                    tree.extend_from_slice(&0xFFFFu16.to_le_bytes());
                    data.extend_from_slice(bytes);
                }
                tree.push(0); // 文件名列表结束
            }
            tree.push(0); // 目录列表结束
        }
        tree.push(0); // 扩展名列表结束

        let mut out = Vec::new();
        out.extend_from_slice(&VPK_SIGNATURE.to_le_bytes());
        out.extend_from_slice(&1u32.to_le_bytes());
        out.extend_from_slice(&(tree.len() as u32).to_le_bytes());
        out.extend_from_slice(&tree);
        out.extend_from_slice(&data);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::fixtures::build_vpk;
    use super::*;

    #[test]
    fn parses_tree_and_reads_entry() {
        let dir = std::env::temp_dir().join("l4d2_vpk_test");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("test.vpk");
        let bytes = build_vpk(&[
            ("txt", "scripts/", "addoninfo", b"\"AddonInfo\" { \"addonTitle\" \"Hi\" }"),
            ("jpg", "", "addonimage", &[0xFF, 0xD8, 0xFF]),
        ]);
        std::fs::write(&path, bytes).unwrap();

        let archive = VpkArchive::open(&path).unwrap();
        assert_eq!(archive.version, 1);
        assert_eq!(archive.entries.len(), 2);

        let ai = archive
            .entries
            .iter()
            .find(|e| e.path == "scripts/addoninfo.txt")
            .unwrap();
        assert!(decode_text(&archive.read_entry(ai).unwrap()).contains("addonTitle"));
        let img = archive
            .entries
            .iter()
            .find(|e| e.path == "addonimage.jpg")
            .unwrap();
        assert_eq!(archive.read_entry(img).unwrap(), vec![0xFF, 0xD8, 0xFF]);

        std::fs::remove_file(&path).ok();
    }

    #[test]
    fn keeps_vpk_extension_for_wrapped_archives() {
        // 包中包：作者把整个 `.vpk` 塞进包里。旧版把 `vpk` 当「没有扩展名」剥掉，
        // 列表里显示成 `teddy`、`pak01_002`，分类也跟着错。
        let dir = std::env::temp_dir().join("l4d2_vpk_wrapped_test");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("wrapped.vpk");
        std::fs::write(
            &path,
            build_vpk(&[
                ("vpk", "", "teddy", b"not really a vpk"),
                (" ", "", "noext", b"x"),
            ]),
        )
        .unwrap();
        let archive = VpkArchive::open(&path).unwrap();
        let paths: Vec<&str> = archive.entries.iter().map(|e| e.path.as_str()).collect();
        assert!(paths.contains(&"teddy.vpk"), "{paths:?}");
        // 真正的「无扩展名」官方仍写成单个空格，不能拼出 `noext. `
        assert!(paths.contains(&"noext"), "{paths:?}");
        std::fs::remove_file(&path).ok();
    }

    #[test]
    fn verifies_layout_and_crc() {
        let dir = std::env::temp_dir().join("l4d2_vpk_verify");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("ok.vpk");
        std::fs::write(
            &path,
            build_vpk(&[
                ("txt", "scripts/", "addoninfo", b"\"AddonInfo\" { \"addonTitle\" \"Hi\" }"),
                ("jpg", "", "addonimage", &[0xFF, 0xD8, 0xFF]),
            ]),
        )
        .unwrap();

        let archive = VpkArchive::open(&path).unwrap();
        let layout = archive.verify_layout().unwrap();
        assert_eq!(layout.entries, 2);
        assert!(layout.data_bytes > 0);

        let crc = archive.verify_crc().unwrap();
        assert_eq!(crc.crc_checked, 2);

        // 数据段改一个字节，长度没变但 CRC 必须对不上
        let mut bytes = std::fs::read(&path).unwrap();
        let header = 12 + u32::from_le_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]) as usize;
        bytes[header + 3] ^= 0xFF;
        std::fs::write(&path, &bytes).unwrap();

        let broken = VpkArchive::open(&path).unwrap();
        broken.verify_layout().expect("长度没变，结构校验仍应通过");
        assert!(broken.verify_crc().is_err(), "内容被改必须被 CRC 抓出来");

        // 截掉尾部：目录树里的偏移会越过文件末尾
        let short = &bytes[..header + 2];
        std::fs::write(&path, short).unwrap();
        let truncated = VpkArchive::open(&path).unwrap();
        assert!(truncated.verify_layout().is_err(), "截断的文件必须被结构校验拒绝");

        std::fs::remove_file(&path).ok();
    }

    #[test]
    fn verify_crc_reports_progress_until_done() {
        let dir = std::env::temp_dir().join("l4d2_vpk_verify_progress");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("progress.vpk");
        // 300 KB × 3 条：比 256 KB 的读取缓冲大，必然多次回调
        let blob = vec![0x5Au8; 300 * 1024];
        std::fs::write(
            &path,
            build_vpk(&[
                ("bin", "data/", "a", &blob),
                ("bin", "data/", "b", &blob),
                ("bin", "data/", "c", &blob),
            ]),
        )
        .unwrap();

        let archive = VpkArchive::open(&path).unwrap();
        let expected = 3 * blob.len() as u64;
        let mut points: Vec<(u64, u64)> = Vec::new();
        let info = archive
            .verify_crc_with(&mut |done, total| points.push((done, total)))
            .unwrap();

        assert_eq!(info.crc_checked, 3);
        assert!(points.len() >= 3, "大条目应该分多次回报，实际 {points:?}");
        assert!(
            points.iter().all(|(_, total)| *total == expected),
            "分母是待校验的数据量，不是文件长度"
        );
        assert!(
            points.windows(2).all(|w| w[0].0 <= w[1].0),
            "进度只能往前走，不能回退"
        );
        assert_eq!(points.last().unwrap().0, expected, "最后一个点必须走满");

        std::fs::remove_file(&path).ok();
    }
}
