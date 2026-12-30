//! VPK 读写（只做目录树解析 / 读取条目 / 解包 / 单文件封包）。
//!
//! 支持 VPK v1 与 v2 的目录树；条目数据可以在 `_dir.vpk` 内嵌（archive == 0x7fff），
//! 也可以分布在 `_000.vpk`、`_001.vpk` … 分卷里。解包按路径原样落盘，并拒绝越界路径。

use std::fs::{self, File};
use std::io::{BufReader, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

pub const EMBEDDED: u16 = 0x7fff;
const SIG: u32 = 0x55aa_1234;

#[derive(Clone)]
pub struct VpkEntry {
    /// 包内完整路径（小写，正斜杠），例如 `materials/vgui/hud/foo.vmt`
    pub path: String,
    pub crc: u32,
    pub preload: Vec<u8>,
    /// 0x7fff = 数据就在 `_dir.vpk` 里；其余为分卷编号
    pub archive: u16,
    /// 内嵌时相对数据段起点；分卷时相对分卷文件开头
    pub offset: u32,
    pub length: u32,
}

impl VpkEntry {
    pub fn total_len(&self) -> u64 {
        self.preload.len() as u64 + self.length as u64
    }

}

pub struct Vpk {
    pub path: PathBuf,
    pub file_name: String,
    pub version: u32,
    pub header_size: u64,
    pub tree_size: u64,
    pub entries: Vec<VpkEntry>,
    pub total_bytes: u64,
    /// 分卷数量（不含 `_dir`）
    pub archives: usize,
}

fn read_u32(b: &[u8], at: &mut usize) -> Option<u32> {
    let v = b.get(*at..*at + 4)?;
    *at += 4;
    Some(u32::from_le_bytes([v[0], v[1], v[2], v[3]]))
}

fn read_u16(b: &[u8], at: &mut usize) -> Option<u16> {
    let v = b.get(*at..*at + 2)?;
    *at += 2;
    Some(u16::from_le_bytes([v[0], v[1]]))
}

fn read_cstr(b: &[u8], at: &mut usize) -> Option<String> {
    let start = *at;
    let end = b.get(start..)?.iter().position(|&c| c == 0)? + start;
    let s = String::from_utf8_lossy(&b[start..end]).into_owned();
    *at = end + 1;
    Some(s)
}

/// 解析一个 VPK 的目录树（只读头部与目录树，不读数据）
pub fn parse(path: &Path) -> Result<Vpk, String> {
    let file = File::open(path).map_err(|e| format!("打不开文件：{e}"))?;
    let mut r = BufReader::new(file);
    let mut head = [0u8; 28];
    r.read_exact(&mut head[..12])
        .map_err(|_| "文件太短，不是有效的 VPK".to_owned())?;
    let sig = u32::from_le_bytes([head[0], head[1], head[2], head[3]]);
    if sig != SIG {
        return Err("不是 VPK 文件（魔数不是 0x55AA1234）".to_owned());
    }
    let version = u32::from_le_bytes([head[4], head[5], head[6], head[7]]);
    if version != 1 && version != 2 {
        return Err(format!("不支持的 VPK 版本：v{version}"));
    }
    let tree_size = u32::from_le_bytes([head[8], head[9], head[10], head[11]]) as u64;
    let header_size: u64 = if version == 2 {
        r.read_exact(&mut head[12..28])
            .map_err(|_| "VPK v2 头部不完整".to_owned())?;
        28
    } else {
        12
    };
    if tree_size > 256 * 1024 * 1024 {
        return Err(format!("目录树大小异常（{tree_size} 字节）"));
    }
    let mut tree = vec![0u8; tree_size as usize];
    r.read_exact(&mut tree)
        .map_err(|_| "目录树被截断，文件可能不完整".to_owned())?;

    let mut at = 0usize;
    let mut entries: Vec<VpkEntry> = Vec::new();
    let mut total_bytes = 0u64;
    let mut max_archive: i64 = -1;
    let mut guard = 0usize;
    loop {
        guard += 1;
        if guard > 2_000_000 {
            return Err("目录树过大，已中止解析".to_owned());
        }
        let Some(ext) = read_cstr(&tree, &mut at) else {
            break;
        };
        if ext.is_empty() {
            break;
        }
        loop {
            let Some(dir) = read_cstr(&tree, &mut at) else {
                return Err("目录树在路径处被截断".to_owned());
            };
            if dir.is_empty() {
                break;
            }
            let dir = if dir == " " { String::new() } else { dir };
            loop {
                let Some(name) = read_cstr(&tree, &mut at) else {
                    return Err("目录树在文件名处被截断".to_owned());
                };
                if name.is_empty() {
                    break;
                }
                let crc = read_u32(&tree, &mut at).ok_or("目录树条目被截断")?;
                let preload_len = read_u16(&tree, &mut at).ok_or("目录树条目被截断")? as usize;
                let archive = read_u16(&tree, &mut at).ok_or("目录树条目被截断")?;
                let offset = read_u32(&tree, &mut at).ok_or("目录树条目被截断")?;
                let length = read_u32(&tree, &mut at).ok_or("目录树条目被截断")?;
                let _term = read_u16(&tree, &mut at).ok_or("目录树条目被截断")?;
                if at + preload_len > tree.len() {
                    return Err("目录树预载数据被截断".to_owned());
                }
                let preload = tree[at..at + preload_len].to_vec();
                at += preload_len;
                let full = if dir.is_empty() {
                    format!("{name}.{ext}")
                } else {
                    format!("{dir}/{name}.{ext}")
                };
                let e = VpkEntry {
                    path: full.to_lowercase(),
                    crc,
                    preload,
                    archive,
                    offset,
                    length,
                };
                total_bytes += e.total_len();
                if e.archive != EMBEDDED && (e.archive as i64) > max_archive {
                    max_archive = e.archive as i64;
                }
                entries.push(e);
            }
        }
    }
    entries.sort_by(|a, b| a.path.cmp(&b.path));
    let file_name = path
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default();
    Ok(Vpk {
        path: path.to_path_buf(),
        file_name,
        version,
        header_size,
        tree_size,
        entries,
        total_bytes,
        archives: if max_archive >= 0 {
            (max_archive + 1) as usize
        } else {
            0
        },
    })
}

impl Vpk {
    /// 分卷前缀：`pak01_dir.vpk` → `pak01`，`foo.vpk` → `foo`
    fn stem(&self) -> String {
        let n = &self.file_name;
        let lower = n.to_lowercase();
        if let Some(s) = lower.strip_suffix("_dir.vpk") {
            return n[..s.len()].to_owned();
        }
        if let Some(s) = lower.strip_suffix(".vpk") {
            return n[..s.len()].to_owned();
        }
        n.clone()
    }

    fn base_dir(&self) -> &Path {
        self.path.parent().unwrap_or_else(|| Path::new("."))
    }

    /// 读取一个条目的完整数据
    pub fn read_entry(&self, e: &VpkEntry) -> Result<Vec<u8>, String> {
        let mut out = Vec::with_capacity(e.total_len() as usize);
        out.extend_from_slice(&e.preload);
        if e.length == 0 {
            return Ok(out);
        }
        if e.archive == EMBEDDED {
            let mut f = File::open(&self.path).map_err(|err| format!("打不开 VPK：{err}"))?;
            let data_start = self.header_size + self.tree_size + e.offset as u64;
            f.seek(SeekFrom::Start(data_start))
                .map_err(|err| format!("定位失败：{err}"))?;
            let mut buf = vec![0u8; e.length as usize];
            f.read_exact(&mut buf)
                .map_err(|err| format!("读取条目失败：{err}"))?;
            out.extend_from_slice(&buf);
        } else {
            let p = self
                .base_dir()
                .join(format!("{}_{:03}.vpk", self.stem(), e.archive));
            let mut f = File::open(&p)
                .map_err(|err| format!("打不开分卷 {}：{err}", p.display()))?;
            f.seek(SeekFrom::Start(e.offset as u64))
                .map_err(|err| format!("定位失败：{err}"))?;
            let mut buf = vec![0u8; e.length as usize];
            f.read_exact(&mut buf)
                .map_err(|err| format!("读取条目失败：{err}"))?;
            out.extend_from_slice(&buf);
        }
        Ok(out)
    }

    /// 把整包解到 `dest` 目录（按包内路径建子目录）
    pub fn extract_all(&self, dest: &Path) -> Result<usize, String> {
        let dir_file = File::open(&self.path).map_err(|err| format!("打不开 VPK：{err}"))?;
        let mut dir_reader = BufReader::new(dir_file);
        let data_start = self.header_size + self.tree_size;
        let mut archive_readers: std::collections::HashMap<u16, BufReader<File>> =
            std::collections::HashMap::new();
        let mut count = 0usize;
        for e in &self.entries {
            let rel = safe_rel(&e.path)?;
            let out_path = dest.join(rel);
            if let Some(parent) = out_path.parent() {
                fs::create_dir_all(parent).map_err(|err| format!("建目录失败：{err}"))?;
            }
            let mut out = File::create(&out_path).map_err(|err| format!("写文件失败：{err}"))?;
            out.write_all(&e.preload)
                .map_err(|err| format!("写文件失败：{err}"))?;
            if e.length > 0 {
                if e.archive == EMBEDDED {
                    dir_reader
                        .seek(SeekFrom::Start(data_start + e.offset as u64))
                        .map_err(|err| format!("定位失败：{err}"))?;
                    copy_n(&mut dir_reader, &mut out, e.length as u64)?;
                } else {
                    if !archive_readers.contains_key(&e.archive) {
                        let p = self
                            .base_dir()
                            .join(format!("{}_{:03}.vpk", self.stem(), e.archive));
                        let f = File::open(&p)
                            .map_err(|err| format!("打不开分卷 {}：{err}", p.display()))?;
                        archive_readers.insert(e.archive, BufReader::new(f));
                    }
                    let rd = archive_readers.get_mut(&e.archive).unwrap();
                    rd.seek(SeekFrom::Start(e.offset as u64))
                        .map_err(|err| format!("定位失败：{err}"))?;
                    copy_n(rd, &mut out, e.length as u64)?;
                }
            }
            count += 1;
        }
        Ok(count)
    }
}

fn safe_rel(p: &str) -> Result<PathBuf, String> {
    let mut out = PathBuf::new();
    for seg in p.split('/') {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." || seg.contains(':') || seg.contains('\\') {
            return Err(format!("拒绝不安全的包内路径：{p}"));
        }
        out.push(seg);
    }
    if out.as_os_str().is_empty() {
        return Err("包内路径为空".to_owned());
    }
    Ok(out)
}

fn copy_n<R: Read>(r: &mut R, w: &mut File, mut n: u64) -> Result<(), String> {
    let mut buf = vec![0u8; 64 * 1024];
    while n > 0 {
        let want = n.min(buf.len() as u64) as usize;
        let got = r.read(&mut buf[..want]).map_err(|err| format!("读取失败：{err}"))?;
        if got == 0 {
            return Err("文件被截断".to_owned());
        }
        w.write_all(&buf[..got])
            .map_err(|err| format!("写文件失败：{err}"))?;
        n -= got as u64;
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// 封包（单文件 VPK v1，数据全部内嵌）
// ---------------------------------------------------------------------------

pub fn crc32(data: &[u8]) -> u32 {
    let mut crc: u32 = 0xffff_ffff;
    for &b in data {
        crc ^= b as u32;
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xedb8_8320 & mask);
        }
    }
    !crc
}

/// 把若干 `(包内路径, 内容)` 封成单文件 VPK v1（写入 `out`）
pub fn pack(out: &Path, files: &[(String, Vec<u8>)]) -> Result<(), String> {
    // 分组：目录 → 扩展名 → 文件名
    use std::collections::BTreeMap;
    let mut tree: BTreeMap<String, BTreeMap<String, Vec<(String, Vec<u8>)>>> = BTreeMap::new();
    for (path, data) in files {
        let p = path.replace('\\', "/").to_lowercase();
        let (dir, name) = match p.rfind('/') {
            Some(i) => (p[..i].to_owned(), p[i + 1..].to_owned()),
            None => (String::new(), p.clone()),
        };
        let (stem, ext) = match name.rfind('.') {
            Some(i) => (name[..i].to_owned(), name[i + 1..].to_owned()),
            None => (name.clone(), String::new()),
        };
        tree.entry(dir)
            .or_default()
            .entry(ext)
            .or_default()
            .push((stem, data.clone()));
    }
    // 扩展名在外层、目录在内层，跟 Valve 的写法一致
    let mut by_ext: BTreeMap<String, BTreeMap<String, Vec<(String, Vec<u8>)>>> = BTreeMap::new();
    for (dir, exts) in tree {
        for (ext, names) in exts {
            by_ext.entry(ext).or_default().entry(dir.clone()).or_insert(names);
        }
    }

    let mut tree_bytes: Vec<u8> = Vec::new();
    let mut data_bytes: Vec<u8> = Vec::new();
    for (ext, dirs) in &by_ext {
        tree_bytes.extend_from_slice(ext.as_bytes());
        tree_bytes.push(0);
        for (dir, names) in dirs {
            let d = if dir.is_empty() { " " } else { dir.as_str() };
            tree_bytes.extend_from_slice(d.as_bytes());
            tree_bytes.push(0);
            for (stem, data) in names {
                tree_bytes.extend_from_slice(stem.as_bytes());
                tree_bytes.push(0);
                tree_bytes.extend_from_slice(&crc32(data).to_le_bytes());
                tree_bytes.extend_from_slice(&0u16.to_le_bytes()); // preload
                tree_bytes.extend_from_slice(&EMBEDDED.to_le_bytes());
                tree_bytes.extend_from_slice(&(data_bytes.len() as u32).to_le_bytes());
                tree_bytes.extend_from_slice(&(data.len() as u32).to_le_bytes());
                tree_bytes.extend_from_slice(&0xffffu16.to_le_bytes());
                data_bytes.extend_from_slice(data);
            }
            // 结束当前目录的文件名列表
            tree_bytes.push(0);
        }
        // 结束当前扩展名的目录列表
        tree_bytes.push(0);
    }
    // 结束扩展名列表
    tree_bytes.push(0);

    let mut out_buf: Vec<u8> = Vec::with_capacity(12 + tree_bytes.len() + data_bytes.len());
    out_buf.extend_from_slice(&SIG.to_le_bytes());
    out_buf.extend_from_slice(&1u32.to_le_bytes());
    out_buf.extend_from_slice(&(tree_bytes.len() as u32).to_le_bytes());
    out_buf.extend_from_slice(&tree_bytes);
    out_buf.extend_from_slice(&data_bytes);
    if let Some(parent) = out.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("建目录失败：{e}"))?;
    }
    fs::write(out, &out_buf).map_err(|e| format!("写 VPK 失败：{e}"))?;
    Ok(())
}

impl Vpk {
    /// 打开并解析 VPK 的目录树（与主线 `VpkArchive::open` 同名，供武器解析代码直接调用）。
    pub fn open(path: impl AsRef<Path>) -> Result<Vpk, String> {
        parse(path.as_ref())
    }

    /// 读取条目，超过 `cap` 字节直接拒绝（防止损坏的 MOD 把内存吃光）。
    pub fn read_entry_max(&self, entry: &VpkEntry, cap: usize) -> Result<Vec<u8>, String> {
        if entry.length as usize > cap {
            return Err(format!(
                "条目 {} 太大（{} 字节），超过 {} MB 的一次性读取上限",
                entry.path,
                entry.length,
                cap / 1024 / 1024
            ));
        }
        self.read_entry(entry)
    }
}

/// 按文本解码脚本 / 说明文件：UTF-8 优先，不是 UTF-8 时试 CP1251（俄文改件常见），
/// 最后退回 lossy 替换。与主线 `l4d2/vpk.rs` 的 `decode_text` 一致。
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

