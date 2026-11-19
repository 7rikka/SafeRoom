//! VPK 写入 / 解包 / 结构树。
//!
//! 只写 v1 单文件格式（`pak.vpk` 内含全部数据），好处是不用管 `_dir.vpk` 分卷：
//! L4D2 对单文件 vpk 完全兼容，喷漆、小 mod 用这一个就够。
//!
//! 目录树结构（与 `vpk.rs` 的解析器对应）：
//!
//! ```text
//! [扩展名 \0] [目录 \0] [文件名 \0 + 18 字节元数据] ... \0 ... \0 ... \0
//! ```
//!
//! 每层用空串结束；根目录写成单空格（空串是「目录列表结束」的标记）。

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::error::{AppError, AppResult};
use crate::l4d2::vpk::VpkArchive;

const VPK_SIGNATURE: u32 = 0x55AA_1234;
/// 文件名里不允许出现的字符（Windows 上会写不出来）
const BAD_CHARS: [char; 9] = ['<', '>', ':', '"', '|', '?', '*', '\0', '\r'];

/// 结构树节点（给「预览 VPK 文件结构」用）。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TreeNode {
    pub name: String,
    /// `dir` / `file`
    pub kind: String,
    pub size: u64,
    pub children: Vec<TreeNode>,
    /// 文件在包里的完整路径
    pub path: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VpkSummary {
    pub path: String,
    pub file_name: String,
    pub version: u32,
    pub file_count: usize,
    pub total_bytes: u64,
    pub stored_bytes: u64,
    pub root: TreeNode,
}

/// 点开包里某个文件时返回的内容。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VpkEntryView {
    pub path: String,
    pub bytes: u64,
    /// `kv`（addoninfo 这类键值文件） / `text` / `image` / `audio` / `binary`
    pub kind: String,
    pub text: Option<String>,
    /// 超过预览上限被截断
    pub truncated: bool,
    /// 键值文件扁平化后的结果（分组用 `组.键` 表示）
    pub kv: Vec<KvPair>,
    /// 图片 / 音频的预览数据（`data:` URL）；太大或不认识这个格式时为 `None`
    pub media: Option<EntryMedia>,
    /// 有一句话要额外告诉用户（比如「超过预览上限」）
    pub note: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct KvPair {
    pub key: String,
    pub value: String,
}

/// 图片 / 音频预览：直接给 `data:` URL，前端塞进 `<img>` / `<audio>` 就能用。
///
/// 为什么不返回路径让前端自己读：这些文件在 VPK 包里，磁盘上没有对应文件；
/// 解包到临时目录再给路径又得多管一份垃圾，几十 KB 的封面直接塞进响应最简单。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EntryMedia {
    /// 按字节魔数判定，不看扩展名（见过 `.jpg` 里其实装着 PNG 的包）
    pub mime: String,
    pub data_url: String,
    /// 只有图片有：像素尺寸，解析不出来就 `None`
    pub width: Option<u32>,
    pub height: Option<u32>,
}

/// 预览上限：文本超过这个长度就截断（游戏里的 txt/vmt 都远小于它）。
const TEXT_PREVIEW_MAX: usize = 64 * 1024;
/// 图片预览上限。base64 会再涨 1/3，8 MB 原图 ≈ 11 MB 字符串；
/// 工坊封面通常几十 KB，真要大图（几千像素的贴图）解包出来看更合适。
const IMAGE_PREVIEW_MAX: usize = 8 * 1024 * 1024;
/// 音频预览上限。L4D2 的音效多在几百 KB，整段语音 wav 也就几 MB；
/// 再大的一律进不了浏览器解码器，塞进界面只会卡。
const AUDIO_PREVIEW_MAX: usize = 16 * 1024 * 1024;

/// 读包里某个文件的内容并按类型整理：键值文件解析成表，文本原样给，
/// 图片 / 音频给 `data:` URL，其余二进制只报大小。
pub fn read_entry_view(vpk_path: &Path, entry_path: &str) -> AppResult<VpkEntryView> {
    let archive = VpkArchive::open(vpk_path)?;
    let entry = archive
        .find(entry_path)
        .ok_or_else(|| AppError::other(format!("包里没有这个文件：{entry_path}")))?;
    let bytes = archive.read_entry(entry)?;
    let size = bytes.len();

    // 图片 / 音频先走一遍魔数探测：这类文件按文本读只会得到一堆乱码
    if let Some(mime) = sniff_audio(&bytes) {
        let too_big = size > AUDIO_PREVIEW_MAX;
        return Ok(media_view(
            &entry.path,
            size,
            "audio",
            mime,
            &bytes,
            None,
            too_big,
            AUDIO_PREVIEW_MAX,
        ));
    }
    if let Some((mime, dims)) = sniff_image(&bytes) {
        let too_big = size > IMAGE_PREVIEW_MAX;
        return Ok(media_view(
            &entry.path,
            size,
            "image",
            mime,
            &bytes,
            dims,
            too_big,
            IMAGE_PREVIEW_MAX,
        ));
    }

    let truncated = size > TEXT_PREVIEW_MAX;
    let slice = &bytes[..size.min(TEXT_PREVIEW_MAX)];

    // 文本判定：先看扩展名，再看内容里有没有明显的二进制字节
    let ext = entry_path
        .rsplit('.')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    let text_ext = ["txt", "vmt", "vdf", "cfg", "res", "inf", "nut", "kv", "lua", "md"];
    let looks_text = text_ext.contains(&ext.as_str())
        || (!bytes.is_empty() && !bytes.iter().take(512).any(|b| *b == 0));

    if !looks_text {
        return Ok(VpkEntryView {
            path: entry.path.clone(),
            bytes: size as u64,
            kind: "binary".to_string(),
            text: None,
            truncated: false,
            kv: Vec::new(),
            media: None,
            note: None,
        });
    }

    let text = crate::l4d2::vpk::decode_text(slice);
    let is_kv = ext == "txt" || ext == "vdf" || ext == "kv";
    let kv = if is_kv {
        match crate::l4d2::keyvalues::parse(&text) {
            Ok(obj) => {
                let mut out = Vec::new();
                flatten_kv(&obj, "", &mut out);
                out
            }
            Err(_) => Vec::new(),
        }
    } else {
        Vec::new()
    };

    Ok(VpkEntryView {
        path: entry.path.clone(),
        bytes: size as u64,
        kind: if kv.is_empty() { "text" } else { "kv" }.to_string(),
        text: Some(text),
        truncated,
        kv,
        media: None,
        note: None,
    })
}

/// 拼一个图片 / 音频条目的返回结构；超上限时只带尺寸和一句说明，不带数据本体。
#[allow(clippy::too_many_arguments)]
fn media_view(
    path: &str,
    size: usize,
    kind: &str,
    mime: &str,
    bytes: &[u8],
    dims: Option<(u32, u32)>,
    too_big: bool,
    limit: usize,
) -> VpkEntryView {
    let media = (!too_big).then(|| EntryMedia {
        mime: mime.to_string(),
        data_url: data_url(mime, bytes),
        width: dims.map(|d| d.0),
        height: dims.map(|d| d.1),
    });
    let note = too_big.then(|| {
        format!(
            "文件 {} MB，超过 {} MB 预览上限（解包之后可以看原文件）",
            mb(size),
            limit / 1024 / 1024
        )
    });
    VpkEntryView {
        path: path.to_string(),
        bytes: size as u64,
        kind: kind.to_string(),
        text: None,
        truncated: false,
        kv: Vec::new(),
        media,
        note,
    }
}

fn mb(bytes: usize) -> String {
    format!("{:.1}", bytes as f64 / 1024.0 / 1024.0)
}

fn data_url(mime: &str, bytes: &[u8]) -> String {
    use base64::Engine;
    format!(
        "data:{mime};base64,{}",
        base64::engine::general_purpose::STANDARD.encode(bytes)
    )
}

/// 按魔数认出音频。扩展名不可靠（工坊包里 `.wav` 装 WAVE、`.mp3` 装 ID3 是常态）。
fn sniff_audio(bytes: &[u8]) -> Option<&'static str> {
    if bytes.len() < 4 {
        return None;
    }
    if bytes.starts_with(b"RIFF") && bytes.len() >= 12 && &bytes[8..12] == b"WAVE" {
        return Some("audio/wav");
    }
    if bytes.starts_with(b"OggS") {
        return Some("audio/ogg");
    }
    if bytes.starts_with(b"MThd") {
        return Some("audio/midi");
    }
    if bytes.starts_with(b"ID3") {
        return Some("audio/mpeg");
    }
    // 没写 ID3 头的裸 MP3：帧同步字 11 位全 1（同时覆盖 ADTS/AAC）
    if bytes[0] == 0xFF && (bytes[1] & 0xE0) == 0xE0 {
        return Some("audio/mpeg");
    }
    if bytes.starts_with(b"fLaC") {
        return Some("audio/flac");
    }
    None
}

/// 按魔数认出图片，顺带把像素尺寸抠出来（只有头部，不解码像素）。
fn sniff_image(bytes: &[u8]) -> Option<(&'static str, Option<(u32, u32)>)> {
    const PNG_SIG: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    if bytes.starts_with(&PNG_SIG) {
        // 8 字节签名 + 4 字节长度 + "IHDR" + 4 字节宽 + 4 字节高
        let dims = (bytes.len() >= 24 && &bytes[12..16] == b"IHDR")
            .then(|| (be32(bytes, 16), be32(bytes, 20)));
        return Some(("image/png", dims));
    }
    if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        return Some(("image/jpeg", jpeg_size(bytes)));
    }
    if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        let dims = (bytes.len() >= 10).then(|| (le16(bytes, 6) as u32, le16(bytes, 8) as u32));
        return Some(("image/gif", dims));
    }
    if bytes.starts_with(b"BM") && bytes.len() >= 26 {
        // BITMAPINFOHEADER：宽高都是 32 位小端，高为负表示自上而下
        let w = le32(bytes, 18) as i32;
        let h = le32(bytes, 22) as i32;
        return Some(("image/bmp", Some((w.unsigned_abs(), h.unsigned_abs()))));
    }
    if bytes.len() >= 30 && bytes.starts_with(b"RIFF") && &bytes[8..12] == b"WEBP" {
        return Some(("image/webp", webp_size(bytes)));
    }
    None
}

/// 在 JPEG 里找 SOF 段取宽高：逐段跳过 marker + 长度，见到 SOFn 就读。
fn jpeg_size(bytes: &[u8]) -> Option<(u32, u32)> {
    let mut i = 2usize;
    while i + 9 < bytes.len() {
        if bytes[i] != 0xFF {
            i += 1;
            continue;
        }
        let marker = bytes[i + 1];
        // 填充字节和「无长度」的标记
        if marker == 0xFF {
            i += 1;
            continue;
        }
        if marker == 0xD8 || marker == 0x01 || (0xD0..=0xD7).contains(&marker) {
            i += 2;
            continue;
        }
        // 扫描数据开始，后面不会再有 SOF 了
        if marker == 0xDA {
            return None;
        }
        let seg_len = be16(bytes, i + 2) as usize;
        if seg_len < 2 {
            return None;
        }
        let is_sof = (0xC0..=0xCF).contains(&marker)
            && marker != 0xC4
            && marker != 0xC8
            && marker != 0xCC;
        if is_sof {
            // SOFn: 长度(2) 精度(1) 高(2) 宽(2)
            return Some((be16(bytes, i + 7) as u32, be16(bytes, i + 5) as u32));
        }
        i += 2 + seg_len;
    }
    None
}

fn webp_size(bytes: &[u8]) -> Option<(u32, u32)> {
    match &bytes[12..16] {
        // 扩展格式：画布尺寸 24 位小端，比实际图像大 1
        b"VP8X" => {
            if bytes.len() < 30 {
                return None;
            }
            let w = 1 + (bytes[24] as u32 | (bytes[25] as u32) << 8 | (bytes[26] as u32) << 16);
            let h = 1 + (bytes[27] as u32 | (bytes[28] as u32) << 8 | (bytes[29] as u32) << 16);
            Some((w, h))
        }
        // 有损：3 字节起始码 + 14 位宽 + 14 位高
        b"VP8 " => {
            if bytes.len() < 30 || &bytes[23..26] != [0x9D, 0x01, 0x2A] {
                return None;
            }
            let w = (le16(bytes, 26) & 0x3FFF) as u32;
            let h = (le16(bytes, 28) & 0x3FFF) as u32;
            Some((w, h))
        }
        // 无损：14 位宽 + 14 位高，跨字节打包
        b"VP8L" => {
            if bytes.len() < 25 || bytes[20] != 0x2F {
                return None;
            }
            let b = |i: usize| bytes[i] as u32;
            let w = 1 + (((b(22) & 0x3F) << 8) | b(21));
            let h = 1 + (((b(24) & 0x0F) << 10) | (b(23) << 2) | ((b(22) & 0xC0) >> 6));
            Some((w, h))
        }
        _ => None,
    }
}

fn be16(b: &[u8], at: usize) -> u16 {
    u16::from_be_bytes([b[at], b[at + 1]])
}

fn le16(b: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([b[at], b[at + 1]])
}

fn be32(b: &[u8], at: usize) -> u32 {
    u32::from_be_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}

fn le32(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}

fn flatten_kv(obj: &crate::l4d2::keyvalues::KvObject, prefix: &str, out: &mut Vec<KvPair>) {
    use crate::l4d2::keyvalues::KvValue;
    for (key, value) in obj {
        let full = if prefix.is_empty() {
            key.clone()
        } else {
            format!("{prefix}.{key}")
        };
        match value {
            KvValue::Str(s) => out.push(KvPair {
                key: full,
                value: s.clone(),
            }),
            KvValue::Obj(child) => flatten_kv(child, &full, out),
        }
    }
}

/// 一个待打包的条目。
pub struct PackEntry {
    /// 包内路径，正斜杠，例如 `materials/spray/logo.vtf`
    pub path: String,
    pub data: Vec<u8>,
}

/// 打包成 VPK 字节流（v1，数据内嵌）。
pub fn build_vpk(entries: &[PackEntry]) -> AppResult<Vec<u8>> {
    if entries.is_empty() {
        return Err(AppError::other("没有要打包的文件"));
    }

    // ext -> dir -> [(文件名主干, 在 entries 里的下标)]
    type Files = Vec<(String, usize)>;
    type Dirs = BTreeMap<String, Files>;
    let mut exts: BTreeMap<String, Dirs> = BTreeMap::new();

    for (index, entry) in entries.iter().enumerate() {
        let path = entry.path.replace('\\', "/");
        let path = path.trim_start_matches('/');
        if path.is_empty() {
            continue;
        }
        let (dir, file_name) = match path.rsplit_once('/') {
            Some((dir, name)) => (dir.to_string(), name.to_string()),
            None => (String::new(), path.to_string()),
        };
        if file_name.is_empty() {
            continue;
        }
        let (stem, ext) = match file_name.rsplit_once('.') {
            Some((stem, ext)) if !ext.is_empty() => (stem.to_string(), ext.to_ascii_lowercase()),
            _ => {
                return Err(AppError::other(format!(
                    "包内文件必须有扩展名（VPK 用扩展名分组）：{path}"
                )))
            }
        };
        exts.entry(ext)
            .or_default()
            .entry(dir)
            .or_default()
            .push((stem, index));
    }

    let mut tree: Vec<u8> = Vec::new();
    let mut data: Vec<u8> = Vec::new();

    for (ext, dirs) in &exts {
        tree.extend_from_slice(ext.as_bytes());
        tree.push(0);
        for (dir, files) in dirs {
            let token = if dir.is_empty() { " " } else { dir.as_str() };
            tree.extend_from_slice(token.as_bytes());
            tree.push(0);
            for (name, index) in files {
                let bytes = &entries[*index].data;
                tree.extend_from_slice(name.as_bytes());
                tree.push(0);
                tree.extend_from_slice(&0u32.to_le_bytes()); // crc（游戏不校验）
                tree.extend_from_slice(&0u16.to_le_bytes()); // preload 字节数
                tree.extend_from_slice(&0x7FFFu16.to_le_bytes()); // archive index = 内嵌
                tree.extend_from_slice(&(data.len() as u32).to_le_bytes());
                tree.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
                tree.extend_from_slice(&0xFFFFu16.to_le_bytes());
                data.extend_from_slice(bytes);
            }
            tree.push(0);
        }
        tree.push(0);
    }
    tree.push(0);

    let mut out = Vec::with_capacity(12 + tree.len() + data.len());
    out.extend_from_slice(&VPK_SIGNATURE.to_le_bytes());
    out.extend_from_slice(&1u32.to_le_bytes());
    out.extend_from_slice(&(tree.len() as u32).to_le_bytes());
    out.extend_from_slice(&tree);
    out.extend_from_slice(&data);
    Ok(out)
}

pub fn write_vpk(path: &Path, entries: &[PackEntry]) -> AppResult<u64> {
    let bytes = build_vpk(entries)?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, &bytes)?;
    Ok(bytes.len() as u64)
}

/// 把 vpk 解包到目录，返回写出的文件数与字节数。
pub fn extract(vpk_path: &Path, out_dir: &Path) -> AppResult<(usize, u64)> {
    let archive = VpkArchive::open(vpk_path)?;
    std::fs::create_dir_all(out_dir)?;
    let root = out_dir
        .canonicalize()
        .map_err(|e| AppError::InvalidPath(format!("{}: {e}", out_dir.display())))?;

    let mut count = 0usize;
    let mut bytes = 0u64;
    for entry in &archive.entries {
        let rel = safe_rel_path(&entry.path)?;
        let target = root.join(&rel);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let content = archive.read_entry_unbounded(entry)?;
        bytes += content.len() as u64;
        std::fs::write(&target, &content)?;
        count += 1;
    }
    Ok((count, bytes))
}

/// 把目录里的文件打进一个 vpk（递归，跳过隐藏文件与本 vpk 自身）。
pub fn pack_dir(dir: &Path, out_vpk: &Path) -> AppResult<(usize, u64)> {
    if !dir.is_dir() {
        return Err(AppError::InvalidPath(format!("不是目录: {}", dir.display())));
    }
    let root = dir
        .canonicalize()
        .map_err(|e| AppError::InvalidPath(format!("{}: {e}", dir.display())))?;
    let out_abs = out_vpk
        .canonicalize()
        .unwrap_or_else(|_| out_vpk.to_path_buf());

    let mut files = Vec::new();
    collect_files(&root, &root, &mut files, 0)?;

    let mut entries = Vec::new();
    for path in files {
        if path == out_abs {
            continue;
        }
        let rel = path
            .strip_prefix(&root)
            .map_err(|_| AppError::InvalidPath(path.display().to_string()))?;
        let inner = rel.to_string_lossy().replace('\\', "/");
        let data = std::fs::read(&path)?;
        entries.push(PackEntry {
            path: inner,
            data,
        });
    }
    if entries.is_empty() {
        return Err(AppError::other("目录里没有可打包的文件"));
    }
    let count = entries.len();
    let size = write_vpk(out_vpk, &entries)?;
    Ok((count, size))
}

fn collect_files(
    root: &Path,
    dir: &Path,
    out: &mut Vec<PathBuf>,
    depth: usize,
) -> AppResult<()> {
    if depth > 16 {
        return Err(AppError::other("目录层级过深，已停止扫描"));
    }
    let entries = std::fs::read_dir(dir)?;
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.starts_with('.') {
            continue;
        }
        if path.is_dir() {
            collect_files(root, &path, out, depth + 1)?;
        } else if path.is_file() {
            out.push(path);
        }
    }
    Ok(())
}

/// 读目录树，构造结构预览。
pub fn summary(vpk_path: &Path) -> AppResult<VpkSummary> {
    let archive = VpkArchive::open(vpk_path)?;
    let stored_bytes = std::fs::metadata(vpk_path).map(|m| m.len()).unwrap_or(0);

    let mut root = TreeNode {
        name: vpk_path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("pak.vpk")
            .to_string(),
        kind: "dir".to_string(),
        size: 0,
        children: Vec::new(),
        path: String::new(),
    };

    let mut total_bytes = 0u64;
    for entry in &archive.entries {
        let size = entry.preload.len() as u64 + entry.length as u64;
        total_bytes += size;
        insert(&mut root, &entry.path, size);
    }
    fold_sizes(&mut root);

    Ok(VpkSummary {
        path: vpk_path.to_string_lossy().to_string(),
        file_name: root.name.clone(),
        version: archive.version,
        file_count: archive.entries.len(),
        total_bytes,
        stored_bytes,
        root,
    })
}

fn insert(root: &mut TreeNode, path: &str, size: u64) {
    let mut node = root;
    let parts: Vec<&str> = path.split('/').filter(|p| !p.is_empty()).collect();
    for (index, part) in parts.iter().enumerate() {
        let last = index + 1 == parts.len();
        let pos = match node.children.iter().position(|c| c.name == *part) {
            Some(pos) => pos,
            None => {
                node.children.push(TreeNode {
                    name: (*part).to_string(),
                    kind: if last { "file".to_string() } else { "dir".to_string() },
                    size: if last { size } else { 0 },
                    children: Vec::new(),
                    path: parts[..=index].join("/"),
                });
                node.children.len() - 1
            }
        };
        node = &mut node.children[pos];
    }
}

fn fold_sizes(node: &mut TreeNode) -> u64 {
    if node.kind == "file" {
        return node.size;
    }
    let mut sum = 0;
    for child in node.children.iter_mut() {
        sum += fold_sizes(child);
    }
    node.size = sum;
    node.children.sort_by(|a, b| {
        // 文件夹在前、文件在后；同类按名字排，扫目录时更符合直觉
        let rank = |n: &TreeNode| if n.kind == "dir" { 0 } else { 1 };
        rank(a)
            .cmp(&rank(b))
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then_with(|| a.name.cmp(&b.name))
    });
    sum
}

fn safe_rel_path(raw: &str) -> AppResult<PathBuf> {
    let cleaned = raw.replace('\\', "/");
    let mut out = PathBuf::new();
    for part in cleaned.split('/') {
        if part.is_empty() || part == "." {
            continue;
        }
        if part == ".." || part.contains(':') || part.chars().any(|c| BAD_CHARS.contains(&c)) {
            return Err(AppError::InvalidPath(format!(
                "包内路径不安全，已拒绝解包: {raw}"
            )));
        }
        out.push(part);
    }
    if out.as_os_str().is_empty() {
        return Err(AppError::InvalidPath(format!("包内空路径: {raw}")));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::l4d2::vpk::decode_text;

    fn sample() -> Vec<PackEntry> {
        vec![
            PackEntry {
                path: "scripts/addoninfo.txt".into(),
                data: b"\"AddonInfo\" { \"addonTitle\" \"Test\" }".to_vec(),
            },
            PackEntry {
                path: "materials/spray/logo.vmt".into(),
                data: b"\"UnlitGeneric\" { \"$basetexture\" \"spray/logo\" }".to_vec(),
            },
            PackEntry {
                path: "materials/spray/logo.vtf".into(),
                data: vec![0x56, 0x54, 0x46, 0x00, 1, 2, 3],
            },
        ]
    }

    #[test]
    fn roundtrip_pack_and_extract() {
        let dir = std::env::temp_dir().join("l4d2_vpk_write_test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let vpk = dir.join("spray.vpk");
        let entries = sample();
        write_vpk(&vpk, &entries).unwrap();

        let archive = VpkArchive::open(&vpk).unwrap();
        assert_eq!(archive.version, 1);
        assert_eq!(archive.entries.len(), 3);
        let text = archive.read_path("scripts/addoninfo.txt").unwrap().unwrap();
        assert!(decode_text(&text).contains("addonTitle"));

        let out = dir.join("unpacked");
        let (count, bytes) = extract(&vpk, &out).unwrap();
        assert_eq!(count, 3);
        assert!(bytes > 0);
        assert!(out.join("materials/spray/logo.vmt").is_file());

        // 再打回包，内容应一致
        let repacked = dir.join("repacked.vpk");
        pack_dir(&out, &repacked).unwrap();
        let again = VpkArchive::open(&repacked).unwrap();
        assert_eq!(again.entries.len(), 3);
        assert_eq!(
            again.read_path("materials/spray/logo.vtf").unwrap().unwrap(),
            vec![0x56, 0x54, 0x46, 0x00, 1, 2, 3]
        );

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn builds_tree_summary() {
        let dir = std::env::temp_dir().join("l4d2_vpk_tree_test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let vpk = dir.join("t.vpk");
        write_vpk(&vpk, &sample()).unwrap();

        let summary = summary(&vpk).unwrap();
        assert_eq!(summary.file_count, 3);
        assert!(summary.total_bytes > 0);
        assert_eq!(summary.root.kind, "dir");
        // 顶层应有 materials 与 scripts 两个目录，且目录在前
        let names: Vec<&str> = summary.root.children.iter().map(|c| c.name.as_str()).collect();
        assert!(names.contains(&"materials"));
        assert!(names.contains(&"scripts"));
        assert_eq!(summary.root.children[0].kind, "dir");

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn reads_addoninfo_as_key_values() {
        let dir = std::env::temp_dir().join("l4d2_vpk_entry_view_test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let vpk = dir.join("info.vpk");
        write_vpk(
            &vpk,
            &[PackEntry {
                path: "scripts/addoninfo.txt".into(),
                data: b"\"AddonInfo\"\n{\n\t\"addonSteamAppID\" \"550\"\n\t\"title\" \"Test Mod\"\n}"
                    .to_vec(),
            }],
        )
        .unwrap();

        let view = read_entry_view(&vpk, "scripts/addoninfo.txt").unwrap();
        assert_eq!(view.kind, "kv");
        assert_eq!(view.path, "scripts/addoninfo.txt");
        // 分组前缀要保留，前端据此显示「AddonInfo 合集里的键」
        let keys: Vec<&str> = view.kv.iter().map(|p| p.key.as_str()).collect();
        assert!(keys.contains(&"AddonInfo.addonSteamAppID"));
        assert!(keys.contains(&"AddonInfo.title"));
        assert!(view.text.unwrap().contains("Test Mod"));

        // 二进制条目只报大小，不做文本预览
        let vtf = read_entry_view(&vpk, "nope.vtf");
        assert!(vtf.is_err());

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn rejects_unsafe_paths() {
        assert!(safe_rel_path("../evil.exe").is_err());
        assert!(safe_rel_path("a/../../b").is_err());
        assert!(safe_rel_path("C:/Windows/x.dll").is_err());
        assert!(safe_rel_path("materials/ok.vtf").is_ok());
    }

    /* ---------------- 图片 / 音频预览 ---------------- */

    /// 只造到 IHDR 为止的 PNG 头（够 `sniff_image` 取宽高）
    fn png_head(w: u32, h: u32) -> Vec<u8> {
        let mut v = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
        v.extend_from_slice(&13u32.to_be_bytes());
        v.extend_from_slice(b"IHDR");
        v.extend_from_slice(&w.to_be_bytes());
        v.extend_from_slice(&h.to_be_bytes());
        v.extend_from_slice(&[8, 6, 0, 0, 0]);
        v
    }

    /// APP0 + SOF0 两段，够验证「逐段跳过找 SOFn」
    fn jpeg_head(w: u16, h: u16) -> Vec<u8> {
        let mut v = vec![0xFF, 0xD8];
        v.extend_from_slice(&[0xFF, 0xE0, 0x00, 0x10]);
        v.extend_from_slice(&[0u8; 14]);
        v.extend_from_slice(&[0xFF, 0xC0, 0x00, 0x11, 0x08]);
        v.extend_from_slice(&h.to_be_bytes());
        v.extend_from_slice(&w.to_be_bytes());
        v.extend_from_slice(&[0u8; 10]);
        v
    }

    /// 44 字节的空 PCM wav 头
    fn wav_head() -> Vec<u8> {
        let mut v = Vec::new();
        v.extend_from_slice(b"RIFF");
        v.extend_from_slice(&36u32.to_le_bytes());
        v.extend_from_slice(b"WAVEfmt ");
        v.extend_from_slice(&16u32.to_le_bytes());
        v.extend_from_slice(&1u16.to_le_bytes()); // PCM
        v.extend_from_slice(&1u16.to_le_bytes()); // 单声道
        v.extend_from_slice(&8000u32.to_le_bytes());
        v.extend_from_slice(&8000u32.to_le_bytes());
        v.extend_from_slice(&1u16.to_le_bytes());
        v.extend_from_slice(&8u16.to_le_bytes());
        v.extend_from_slice(b"data");
        v.extend_from_slice(&0u32.to_le_bytes());
        v
    }

    #[test]
    fn previews_image_and_audio_entries() {
        let dir = std::env::temp_dir().join("l4d2_vpk_media_view_test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let vpk = dir.join("media.vpk");
        write_vpk(
            &vpk,
            &[
                PackEntry {
                    path: "addonimage.png".into(),
                    data: png_head(64, 32),
                },
                // 扩展名写 jpg、内容其实是 PNG：按魔数走，别信扩展名
                PackEntry {
                    path: "materials/spray/logo.jpg".into(),
                    data: png_head(128, 96),
                },
                PackEntry {
                    path: "addonimage2.jpg".into(),
                    data: jpeg_head(256, 128),
                },
                PackEntry {
                    path: "sound/click.wav".into(),
                    data: wav_head(),
                },
            ],
        )
        .unwrap();

        let png = read_entry_view(&vpk, "addonimage.png").unwrap();
        assert_eq!(png.kind, "image");
        assert!(png.text.is_none());
        let media = png.media.expect("图片要给 data URL");
        assert_eq!(media.mime, "image/png");
        assert_eq!((media.width, media.height), (Some(64), Some(32)));
        assert!(media.data_url.starts_with("data:image/png;base64,"));

        let fake_jpg = read_entry_view(&vpk, "materials/spray/logo.jpg").unwrap();
        let media = fake_jpg.media.expect("按魔数也要认出来");
        assert_eq!(media.mime, "image/png", "扩展名不可信，魔数说了算");
        assert_eq!((media.width, media.height), (Some(128), Some(96)));

        let jpg = read_entry_view(&vpk, "addonimage2.jpg").unwrap();
        let media = jpg.media.expect("JPEG 要能读出宽高");
        assert_eq!(media.mime, "image/jpeg");
        assert_eq!((media.width, media.height), (Some(256), Some(128)));

        let wav = read_entry_view(&vpk, "sound/click.wav").unwrap();
        assert_eq!(wav.kind, "audio");
        let media = wav.media.expect("音频要给 data URL");
        assert_eq!(media.mime, "audio/wav");
        assert!(media.data_url.starts_with("data:audio/wav;base64,"));
        assert_eq!((media.width, media.height), (None, None), "音频没有像素尺寸");

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn flags_oversized_media_instead_of_inlining_it() {
        // 用假文件头把体积撑过上限：能认出格式，但不该把 8 MB 之后的数据塞进响应
        let mut big = png_head(4096, 4096);
        big.resize(IMAGE_PREVIEW_MAX + 1, 0);
        let view = media_view(
            "addonimage.png",
            big.len(),
            "image",
            "image/png",
            &big,
            Some((4096, 4096)),
            true,
            IMAGE_PREVIEW_MAX,
        );
        assert_eq!(view.kind, "image");
        assert!(view.media.is_none(), "超上限不要内联数据");
        assert!(view.note.unwrap_or_default().contains("预览上限"));
    }
}
