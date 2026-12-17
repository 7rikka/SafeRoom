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

use std::collections::HashMap;
use std::fs::File;
use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::error::{AppError, AppResult};
use crate::l4d2::vpk::{crc32, lower_name_bytes, VpkArchive, MAX_ENTRY_READ};
use crate::l4d2::wav_info::{self, WavInfo};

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
    /// 目录树里记录的 CRC32（只对文件有意义；目录为 0）。
    /// 0 表示打包时没填——这种条目没法做内容校验，界面显示成 `—`。
    pub crc: u32,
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
    /// 目录树里记录的 CRC32；0 表示打包时没填，没法校验
    pub crc: u32,
    /// `kv`（addoninfo 这类键值文件） / `text` / `image` / `audio` / `binary`
    pub kind: String,
    pub text: Option<String>,
    /// 超过预览上限被截断
    pub truncated: bool,
    /// 键值文件扁平化后的结果（分组用 `组.键` 表示）。
    ///
    /// 只在**扁平化不丢信息**时才给（addoninfo 这种一层分组 + 不重名）；
    /// 嵌套块、同名重复键的（soundscapes 之类）留空，改看 [`json`](Self::json)。
    pub kv: Vec<KvPair>,
    /// 键值文件按原文结构转成的 JSON 文本（保留嵌套与同名重复键）。
    ///
    /// 前端直接显示这段字符串：`soundscapes` 这类文件里同名块成对出现，
    /// 扁平成 `组.键` 之后分不清哪个值属于哪个块，只有嵌套结构才是对的。
    pub json: Option<String>,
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
    /// 只有 wav 有：格式、时长、电平。mp3 / ogg / flac 为 `None`
    pub audio: Option<WavInfo>,
}

/// 文本预览上限：超过这个长度才截断。
///
/// 原来只给 64 KB，结果官方 `scripts/game_sounds_*.txt` 这种音效脚本普遍
/// 七八十 KB，用户一打开就看到「只显示了前 64 KB」，后面的 wave 条目和注释
/// 全被砍掉。2 MB 足够放下任何官方音效脚本 / 材质脚本，仍远低于
/// [`PREVIEW_READ_MAX`] 的 8 MB 读取门，不會把界面拖死。
const TEXT_PREVIEW_MAX: usize = 2 * 1024 * 1024;
/// 预览读取上限，直接复用 [`MAX_ENTRY_READ`]。
///
/// 以前图片、音频各留了一个「太大就只报尺寸」的上限（8 MB / 16 MB），
/// 但它们都写在读取成功之后，而读取本身 8 MB 就失败了——永远走不到。
/// 现在只有一道门：先看目录树里的长度，超了就返回一句「太大，解包后看原文件」，
/// 不再用错误把整个预览打断。
const PREVIEW_READ_MAX: usize = MAX_ENTRY_READ;

/// 音频单独放一道门。
///
/// 8 MB 对 wav 来说只是几十秒——原版一整套菜单音乐会撞上去，自制战役的
/// 环境音更是一撞一个准，用户看到的就是「音频太大，没生成预览」。音频本来
/// 就要整段塞进 `<audio>`，多读几 MB 不影响什么；真正会拖死界面的是几百 MB
/// 的音频，所以上限放到 96 MB（一首 5 分钟的 320k mp3 约 11 MB，未压缩的
/// 48kHz 立体声 wav 约 55 MB，都还在门内）。
const AUDIO_PREVIEW_MAX: usize = 96 * 1024 * 1024;

/// 音频扩展名：只有它们走 [`AUDIO_PREVIEW_MAX`]。
fn is_audio_ext(ext: &str) -> bool {
    matches!(ext, "wav" | "mp3" | "ogg" | "flac")
}

/// 读包里某个文件的内容并按类型整理：键值文件解析成表，文本原样给，
/// 图片 / 音频给 `data:` URL，其余二进制只报大小。
pub fn read_entry_view(vpk_path: &Path, entry_path: &str) -> AppResult<VpkEntryView> {
    let archive = VpkArchive::open(vpk_path)?;
    let entry = archive
        .find(entry_path)
        .ok_or_else(|| AppError::other(format!("包里没有这个文件：{entry_path}")))?;
    let declared = entry.preload.len() as u64 + entry.length as u64;
    let ext = entry_path
        .rsplit('.')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    // 音频放宽到 AUDIO_PREVIEW_MAX：8 MB 只是几十秒的 wav，撞上去就没法听
    let cap = if is_audio_ext(&ext) { AUDIO_PREVIEW_MAX } else { PREVIEW_READ_MAX };
    if entry.length as usize > cap {
        return Ok(oversize_view(&entry.path, declared, cap, entry.crc));
    }

    let bytes = archive.read_entry_max(entry, cap)?;
    Ok(build_view(&entry.path, &bytes, entry.crc))
}

/// 读游戏目录里真实存在的散装文件，整理成和 VPK 条目一样的预览结构。
///
/// 给工具箱「人物资源」页用：原版语音、模型这些很多都是散装文件，不在 VPK 里。
pub fn read_loose_view(file_path: &Path, display: &str) -> AppResult<VpkEntryView> {
    let meta = std::fs::metadata(file_path)
        .map_err(|e| AppError::other(format!("读不到文件：{e}")))?;
    if !meta.is_file() {
        return Err(AppError::other("这不是一个文件"));
    }
    let declared = meta.len();
    let ext = display
        .rsplit('.')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    let cap = if is_audio_ext(&ext) { AUDIO_PREVIEW_MAX } else { PREVIEW_READ_MAX };
    if declared as usize > cap {
        return Ok(oversize_view(display, declared, cap, 0));
    }
    let bytes = std::fs::read(file_path)
        .map_err(|e| AppError::other(format!("读取文件失败：{e}")))?;
    Ok(build_view(display, &bytes, 0))
}

/// 按字节内容整理成可显示的预览：音频 / 图片给 data URL，文本解析键值，其余只报大小。
fn build_view(path: &str, bytes: &[u8], crc: u32) -> VpkEntryView {
    let ext = path
        .rsplit('.')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    let size = bytes.len();

    // 图片 / 音频先走一遍魔数探测：这类文件按文本读只会得到一堆乱码
    if let Some(mime) = sniff_audio(bytes) {
        // 顺手把 wav 的格式、时长、电平捎上：这些是「该不该留这个文件」的依据，
        // 比体积那个数字有用得多
        let audio = if mime == "audio/wav" {
            wav_info::probe(bytes)
        } else {
            None
        };
        return media_view(path, size, "audio", mime, bytes, None, audio, crc);
    }
    if let Some((mime, dims)) = sniff_image(bytes) {
        return media_view(path, size, "image", mime, bytes, dims, None, crc);
    }

    let truncated = size > TEXT_PREVIEW_MAX;
    let slice = &bytes[..size.min(TEXT_PREVIEW_MAX)];

    // 文本判定：先看扩展名，再看内容里有没有明显的二进制字节
    let text_ext = ["txt", "vmt", "vdf", "cfg", "res", "inf", "nut", "kv", "lua", "md"];
    let looks_text = text_ext.contains(&ext.as_str())
        || (!bytes.is_empty() && !bytes.iter().take(512).any(|b| *b == 0));

    if !looks_text {
        return VpkEntryView {
            path: path.to_string(),
            bytes: size as u64,
            crc,
            kind: "binary".to_string(),
            text: None,
            truncated: false,
            kv: Vec::new(),
            json: None,
            media: None,
            note: None,
        };
    }

    let text = crate::l4d2::vpk::decode_text(slice);
    // 扩展名只是「有可能是 KeyValues」，还得看内容长得像不像：
    // release_notes.txt 这种自由文本喂给宽松的解析器也能“成功”解出一堆
    // 不成话的键值，表格和 JSON 全是废的（看起来就是乱码）。
    let is_kv = (ext == "txt" || ext == "vdf" || ext == "kv") && looks_like_kv(&text);
    let (kv, json) = if is_kv {
        match crate::l4d2::keyvalues::parse(&text) {
            Ok(obj) => {
                // 扁平表只在信息不丢的时候给；嵌套/重名的文件交给 JSON
                let mut flat = Vec::new();
                if !kv_is_lossy(&obj, 0) {
                    flatten_kv(&obj, "", &mut flat);
                }
                (flat, Some(kv_json(&obj, 0)))
            }
            Err(_) => (Vec::new(), None),
        }
    } else {
        (Vec::new(), None)
    };

    VpkEntryView {
        path: path.to_string(),
        bytes: size as u64,
        crc,
        kind: if json.is_some() { "kv" } else { "text" }.to_string(),
        text: Some(text),
        truncated,
        kv,
        json,
        media: None,
        note: None,
    }
}

/// 拼一个图片 / 音频条目的返回结构。
fn media_view(
    path: &str,
    size: usize,
    kind: &str,
    mime: &str,
    bytes: &[u8],
    dims: Option<(u32, u32)>,
    audio: Option<WavInfo>,
    crc: u32,
) -> VpkEntryView {
    VpkEntryView {
        path: path.to_string(),
        bytes: size as u64,
        crc,
        kind: kind.to_string(),
        text: None,
        truncated: false,
        kv: Vec::new(),
        json: None,
        media: Some(EntryMedia {
            mime: mime.to_string(),
            data_url: data_url(mime, bytes),
            width: dims.map(|d| d.0),
            height: dims.map(|d| d.1),
            audio,
        }),
        note: None,
    }
}

/// 超过预览上限的条目：只给路径、体积和一句说明，数据本体不读、不传。
///
/// 按扩展名猜一个 `kind`，界面上仍能显示成「图片 / 音频 / 文本」而不是「二进制」。
fn oversize_view(path: &str, size: u64, cap: usize, crc: u32) -> VpkEntryView {
    let ext = path
        .rsplit('.')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    let kind = if ["png", "jpg", "jpeg", "gif", "bmp", "webp", "vtf"].contains(&ext.as_str()) {
        "image"
    } else if ["wav", "mp3", "ogg", "flac"].contains(&ext.as_str()) {
        "audio"
    } else if ["txt", "vmt", "vdf", "cfg", "res", "inf", "nut", "kv", "lua", "md"]
        .contains(&ext.as_str())
    {
        "text"
    } else {
        "binary"
    };
    VpkEntryView {
        path: path.to_string(),
        bytes: size,
        crc,
        kind: kind.to_string(),
        text: None,
        truncated: false,
        kv: Vec::new(),
        json: None,
        media: None,
        note: Some(format!(
            "文件 {} MB，超过 {} MB 预览上限（解包之后可以看原文件）",
            mb(size as usize),
            cap / 1024 / 1024
        )),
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
            if bytes.len() < 30 || bytes[23..26] != [0x9D, 0x01, 0x2A] {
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

/// 内容像不像 KeyValues：第一个非空、非注释的字符必须是引号，而且那个键后面紧跟 `{`。
/// `addoninfo.txt` / `.vmt` / `.vdf` 都长这样；说明文件（release_notes 之类）不是。
fn looks_like_kv(text: &str) -> bool {
    let mut rest = text.trim_start_matches(|c: char| c.is_whitespace() || c == '\u{feff}');
    while rest.starts_with("//") {
        rest = match rest.find('\n') {
            Some(i) => rest[i + 1..].trim_start_matches(|c: char| c.is_whitespace()),
            None => return false,
        };
    }
    if !rest.starts_with('"') {
        return false;
    }
    let Some(close) = rest[1..].find('"') else {
        return false;
    };
    rest[close + 2..].trim_start().starts_with('{')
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

/// 扁平化会不会丢信息。
///
/// 两种情况会丢：同一层出现重名键（`soundscapes` 里成对的 `playlooping` 块，
/// 平铺后分不清哪个值属于哪个块），或者块里还套块（第二层起的层级前缀没有
/// 语义，`a.b.c` 读不出结构）。一层分组是安全的，addoninfo 就是这种。
fn kv_is_lossy(obj: &crate::l4d2::keyvalues::KvObject, depth: usize) -> bool {
    use crate::l4d2::keyvalues::KvValue;
    let mut seen: Vec<&str> = Vec::with_capacity(obj.len());
    for (key, value) in obj {
        if seen.iter().any(|k| k.eq_ignore_ascii_case(key)) {
            return true;
        }
        seen.push(key);
        if let KvValue::Obj(child) = value {
            if depth >= 1 || kv_is_lossy(child, depth + 1) {
                return true;
            }
        }
    }
    false
}

/// 按原文结构转成 JSON 文本。
///
/// - 顺序按键第一次出现的位置，不排字典序（文件里的顺序本身有含义）；
/// - 同一层重名的键在 JSON 对象里没法重复，合并成数组，仍按原顺序排。
fn kv_json(obj: &crate::l4d2::keyvalues::KvObject, indent: usize) -> String {
    use crate::l4d2::keyvalues::KvValue;
    let pad = "  ".repeat(indent);
    if obj.is_empty() {
        return "{}".to_string();
    }

    // 分组：同名（大小写不敏感，Source 引擎不区分）的键收在一起
    let mut groups: Vec<(&str, Vec<&KvValue>)> = Vec::with_capacity(obj.len());
    for (key, value) in obj {
        match groups.iter_mut().find(|(k, _)| k.eq_ignore_ascii_case(key)) {
            Some((_, vals)) => vals.push(value),
            None => groups.push((key.as_str(), vec![value])),
        }
    }

    let inner = "  ".repeat(indent + 1);
    let mut out = String::from("{\n");
    for (index, (key, vals)) in groups.iter().enumerate() {
        out.push_str(&inner);
        out.push_str(&json_quote(key));
        out.push_str(": ");
        if let [only] = vals.as_slice() {
            out.push_str(&kv_json_value(only, indent + 1));
        } else {
            out.push_str("[\n");
            for (i, val) in vals.iter().enumerate() {
                out.push_str(&"  ".repeat(indent + 2));
                out.push_str(&kv_json_value(val, indent + 2));
                if i + 1 < vals.len() {
                    out.push(',');
                }
                out.push('\n');
            }
            out.push_str(&inner);
            out.push(']');
        }
        if index + 1 < groups.len() {
            out.push(',');
        }
        out.push('\n');
    }
    out.push_str(&pad);
    out.push('}');
    out
}

fn kv_json_value(value: &crate::l4d2::keyvalues::KvValue, indent: usize) -> String {
    match value {
        crate::l4d2::keyvalues::KvValue::Str(s) => json_quote(s),
        crate::l4d2::keyvalues::KvValue::Obj(child) => kv_json(child, indent),
    }
}

/// JSON 字符串字面量：转义交给 serde，别自己拼引号。
fn json_quote(text: &str) -> String {
    serde_json::to_string(text).unwrap_or_else(|_| "\"\"".to_string())
}

/// 一个待打包的条目。
pub struct PackEntry {
    /// 包内路径，正斜杠，例如 `materials/spray/logo.vtf`
    pub path: String,
    pub data: Vec<u8>,
}

/// 目录树分组。官方按「首次遇到」建组，写出时再倒序，所以这里用 Vec 保序。
#[derive(Default)]
struct ExtGroup {
    name: Vec<u8>,
    dirs: Vec<DirGroup>,
}

#[derive(Default)]
struct DirGroup {
    name: Vec<u8>,
    files: Vec<(Vec<u8>, usize)>,
}

fn group_index(groups: &[impl HasName], name: &[u8]) -> Option<usize> {
    groups.iter().position(|g| g.name() == name)
}

trait HasName {
    fn name(&self) -> &[u8];
}

impl HasName for ExtGroup {
    fn name(&self) -> &[u8] {
        &self.name
    }
}

impl HasName for DirGroup {
    fn name(&self) -> &[u8] {
        &self.name
    }
}

/// 打包成 VPK 字节流（v1，数据内嵌）。
///
/// 与官方 `vpk.exe` 字节一致的四条规则：
/// 1. 分组按目录扫描时首次遇到的顺序建立，目录树三层都倒序，数据段仍按扫描顺序；
/// 2. 每条写真实 CRC32；
/// 3. 扩展名、目录、文件名主干都按系统 ANSI 代码页编码后逐字节小写；
/// 4. 无扩展名（含结尾的点）写成单个空格。
pub fn build_vpk(entries: &[PackEntry]) -> AppResult<Vec<u8>> {
    if entries.is_empty() {
        return Err(AppError::other("没有要打包的文件"));
    }

    let mut groups: Vec<ExtGroup> = Vec::new();
    // 官方的数据段按扫描顺序追加，目录树才是倒序写，两者不能混在一起。
    let mut data_order: Vec<usize> = Vec::new();
    // 目录树里存的是「编码后小写」的三段名字，键相同的两个文件在包里就是同一条，
    // 只能留下一份——与其产出一个自己都说不清读到谁的有歧义的包，不如直接报错。
    let mut tree_keys: HashMap<Vec<u8>, usize> = HashMap::new();

    for (index, entry) in entries.iter().enumerate() {
        let path = entry.path.replace('\\', "/");
        let path = path.trim_start_matches('/');
        if path.is_empty() {
            continue;
        }
        let (dir, file_name) = match path.rsplit_once('/') {
            Some((dir, name)) => (dir, name),
            None => ("", path),
        };
        if file_name.is_empty() {
            continue;
        }
        let (stem, ext) = match file_name.rsplit_once('.') {
            Some((stem, ext)) if !ext.is_empty() => (stem, ext),
            Some((stem, _)) => (stem, " "),
            None => (file_name, " "),
        };
        let ext = lower_name_bytes(ext);
        let dir = lower_name_bytes(dir);
        let name = lower_name_bytes(stem);
        if name.is_empty() {
            continue;
        }

        let mut key = Vec::with_capacity(dir.len() + name.len() + ext.len() + 2);
        key.extend_from_slice(&dir);
        key.push(0);
        key.extend_from_slice(&name);
        key.push(0);
        key.extend_from_slice(&ext);
        if let Some(&first) = tree_keys.get(&key) {
            return Err(AppError::other(format!(
                "有两个文件在 VPK 里会重名：{} 与 {}。\
                 文件名只差大小写，或者编码成系统 ANSI 之后变成了同一串，改个名再打包",
                entries[first].path, entry.path
            )));
        }
        tree_keys.insert(key, index);

        let gi = match group_index(&groups, &ext) {
            Some(i) => i,
            None => {
                groups.push(ExtGroup {
                    name: ext.clone(),
                    dirs: Vec::new(),
                });
                groups.len() - 1
            }
        };
        let dirs = &mut groups[gi].dirs;
        let di = match group_index(dirs, &dir) {
            Some(i) => i,
            None => {
                dirs.push(DirGroup {
                    name: dir.clone(),
                    files: Vec::new(),
                });
                dirs.len() - 1
            }
        };
        dirs[di].files.push((name, index));
        data_order.push(index);
    }

    if groups.is_empty() {
        return Err(AppError::other("没有要打包的文件"));
    }

    let mut offsets = vec![0u32; entries.len()];
    let mut data: Vec<u8> = Vec::new();
    for &index in &data_order {
        offsets[index] = data.len() as u32;
        data.extend_from_slice(&entries[index].data);
    }

    let mut tree: Vec<u8> = Vec::new();

    for ext in groups.iter().rev() {
        tree.extend_from_slice(&ext.name);
        tree.push(0);
        for dir in ext.dirs.iter().rev() {
            // 根目录不能写空串（那是目录列表结束标记），官方写单个空格
            let token: &[u8] = if dir.name.is_empty() { b" " } else { &dir.name };
            tree.extend_from_slice(token);
            tree.push(0);
            for (name, index) in dir.files.iter().rev() {
                let bytes = &entries[*index].data;
                tree.extend_from_slice(name);
                tree.push(0);
                tree.extend_from_slice(&crc32(bytes).to_le_bytes());
                tree.extend_from_slice(&0u16.to_le_bytes()); // preload 字节数
                tree.extend_from_slice(&0x7FFFu16.to_le_bytes()); // archive index = 内嵌
                tree.extend_from_slice(&offsets[*index].to_le_bytes());
                tree.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
                tree.extend_from_slice(&0xFFFFu16.to_le_bytes());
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

/// 解包结果。`files` 是**真正写到盘上的文件数**，不是目录树里的条目数——
/// 只差大小写的两个条目在 Windows 上会落到同一个文件，只能留一份。
#[derive(Debug, Clone, Default)]
pub struct ExtractOutcome {
    pub files: usize,
    pub bytes: u64,
    /// 与前面某条只差大小写、因而被合并掉的条目，形如 `scripts/dup.txt ／ scripts/DUP.txt`
    pub conflicts: Vec<String>,
}

/// 把 vpk 解包到目录。
///
/// 三条硬规矩：
/// 1. 先 `verify_layout`：条目的 `offset + length` 必须落在数据段内，越界/截断的包
///    在写第一个文件之前就报错，不留下半成品；
/// 2. 内容走 [`VpkArchive::copy_entry_to`](crate::l4d2::vpk::VpkArchive::copy_entry_to)
///    流式落盘，>1 GB 的条目也不会把内存顶爆；
/// 3. 目录树里只差大小写的重名条目按先出现的那条落盘，其余记进 `conflicts`，
///    不再静默覆盖（覆盖会让 `files` 和磁盘对不上）。
pub fn extract(vpk_path: &Path, out_dir: &Path) -> AppResult<ExtractOutcome> {
    let archive = VpkArchive::open(vpk_path)?;
    archive.verify_layout()?;

    std::fs::create_dir_all(out_dir)?;
    let root = out_dir
        .canonicalize()
        .map_err(|e| AppError::InvalidPath(format!("{}: {e}", out_dir.display())))?;

    let mut seen: HashMap<String, String> = HashMap::new();
    let mut conflicts = Vec::new();
    let mut count = 0usize;
    let mut bytes = 0u64;

    for entry in &archive.entries {
        let rel = safe_rel_path(&entry.path)?;
        // Windows 文件名大小写不敏感：`scripts/dup.txt` 与 `scripts/DUP.txt`
        // 是同一个磁盘文件，必须先折叠再判重。
        let key = rel.to_string_lossy().replace('\\', "/").to_ascii_lowercase();
        if let Some(first) = seen.get(&key) {
            conflicts.push(format!("{} ／ {}", first, entry.path));
            continue;
        }
        seen.insert(key, entry.path.clone());

        let target = root.join(&rel);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let mut file = File::create(&target)?;
        bytes += archive.copy_entry_to(entry, &mut file)?;
        count += 1;
    }

    Ok(ExtractOutcome {
        files: count,
        bytes,
        conflicts,
    })
}

/// 解出包里指定的单个文件到 `out_file`（用户在保存对话框里定的完整路径）。
///
/// 跟「整包解包」共用一套路径安全校验和流式写入：
/// - 条目路径过 `safe_rel_path`，挡住 `..`、绝对路径、Windows 非法字符；
/// - 用 `copy_entry_to` 边读边写，不走预览的 8MB 上限，多大的文件都能导出；
/// - 目标由调用方给定（保存对话框），这里只保证父目录存在。
///
/// 返回实际写入的字节数。
pub fn extract_entry(vpk_path: &Path, entry_path: &str, out_file: &Path) -> AppResult<u64> {
    let archive = VpkArchive::open(vpk_path)?;
    let entry = archive
        .find(entry_path)
        .ok_or_else(|| AppError::other(format!("包里没有这个文件：{entry_path}")))?;
    // 只校验安全性，真正的文件名用调用方给的 out_file —— 导出时用户可以改名
    let _ = safe_rel_path(&entry.path)?;

    if let Some(parent) = out_file.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut file = File::create(out_file)?;
    let bytes = archive.copy_entry_to(entry, &mut file)?;
    Ok(bytes)
}

/// 解出包里某个「目录」下的全部文件到 `out_dir`（用户在文件夹选择对话框里定的位置）。
///
/// 与整包解包共用路径安全校验和流式写入，只多一步前缀过滤：
/// - `prefix` 是结构树里的目录路径（如 `materials/vgui`），只导出以它开头的条目；
/// - 保留包内完整相对路径（`out_dir/materials/vgui/...`），便于和整包解包对照；
/// - 前缀做规范化（去首尾斜杠、统一反斜杠），避免 `materials/` 与 `materials` 不一致；
/// - 目录不存在（前缀没匹配到任何条目）时报错，让用户知道选错了。
pub fn extract_tree(
    vpk_path: &Path,
    prefix: &str,
    out_dir: &Path,
) -> AppResult<ExtractOutcome> {
    let archive = VpkArchive::open(vpk_path)?;
    archive.verify_layout()?;

    let prefix = prefix.trim_matches('/').replace('\\', "/");
    let needle = format!("{prefix}/");

    std::fs::create_dir_all(out_dir)?;
    let root = out_dir
        .canonicalize()
        .map_err(|e| AppError::InvalidPath(format!("{}: {e}", out_dir.display())))?;

    let mut seen: HashMap<String, String> = HashMap::new();
    let mut conflicts = Vec::new();
    let mut count = 0usize;
    let mut bytes = 0u64;

    for entry in &archive.entries {
        let norm = entry.path.replace('\\', "/");
        if !norm.starts_with(&needle) {
            continue;
        }
        let rel = safe_rel_path(&entry.path)?;
        let key = rel.to_string_lossy().replace('\\', "/").to_ascii_lowercase();
        if let Some(first) = seen.get(&key) {
            conflicts.push(format!("{} ／ {}", first, entry.path));
            continue;
        }
        seen.insert(key, entry.path.clone());

        let target = root.join(&rel);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let mut file = File::create(&target)?;
        bytes += archive.copy_entry_to(entry, &mut file)?;
        count += 1;
    }

    if count == 0 {
        return Err(AppError::other(format!("包里没有这个目录：{prefix}")));
    }

    Ok(ExtractOutcome {
        files: count,
        bytes,
        conflicts,
    })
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
    collect_files(&root, &root, &mut files)?;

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

fn collect_files(root: &Path, dir: &Path, out: &mut Vec<PathBuf>) -> AppResult<()> {
    // 官方 vpk.exe 没有单独的目录层级上限，只受 Windows MAX_PATH 限制。
    // 这里不再写死深度阈值，避免 17 层目录就被拒绝、与官方行为不一致。
    let entries = std::fs::read_dir(dir)?;
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.starts_with('.') {
            continue;
        }
        // 用 symlink_metadata 看链接本身，不能先用 is_dir()/is_file()：
        // 那两个会跟随链接，junction 指到父目录时会无限递归。
        let meta = std::fs::symlink_metadata(&path)?;
        let shown = path.strip_prefix(root).unwrap_or(&path);
        if is_link_like(&meta) {
            return Err(AppError::other(format!(
                "待打包目录里不能有符号链接或目录联接：{}",
                shown.display()
            )));
        }
        if meta.is_dir() {
            collect_files(root, &path, out)?;
        } else if meta.is_file() {
            // 官方 vpk.exe 走 ANSI 路径 API，完整路径超过 MAX_PATH 的文件会被静默漏掉，
            // 产出看起来「打包成功」但少了文件。这里直接报错，把问题摆到用户面前。
            if path_units(&path) >= MAX_PATH_UNITS {
                return Err(AppError::other(format!(
                    "路径太长，超过 Windows 的 {} 个字符上限（含完整路径）：{}\n\
                     把待打包目录挪到更靠前的层级，或缩短文件名后再试",
                    MAX_PATH_UNITS - 1,
                    shown.display()
                )));
            }
            if link_count(&path)? > 1 {
                return Err(AppError::other(format!(
                    "待打包目录里不能有硬链接（文件有多个名字）：{}",
                    shown.display()
                )));
            }
            out.push(path);
        }
    }
    Ok(())
}

/// Windows 完整路径上限，含结尾的 NUL 一共 260，能写的字符是 259。
const MAX_PATH_UNITS: usize = 260;

/// 路径按 Windows 眼里的长度算（UTF-16 码元个数）。
///
/// `canonicalize()` 会给绝对路径套一层 `\\?\`（UNC 是 `\\?\UNC\`），那是 Rust 为了让
/// 长路径能用自己加的前缀，用户和官方 vpk.exe 都看不到它，量长度时必须减掉，
/// 否则阈值会比官方严 4 个字符。
#[cfg(windows)]
fn path_units(path: &Path) -> usize {
    use std::os::windows::ffi::OsStrExt;
    let wide: Vec<u16> = path.as_os_str().encode_wide().collect();
    let sep = b'\\' as u16;
    let unc = [sep, sep, b'?' as u16, sep, b'U' as u16, b'N' as u16, b'C' as u16, sep];
    let verbatim = [sep, sep, b'?' as u16, sep];
    // `\\?\UNC\` 换成 `\\` 少 6 个字符，`\\?\` 直接去掉少 4 个
    let prefix_len = if wide.starts_with(&unc) {
        6
    } else if wide.starts_with(&verbatim) {
        4
    } else {
        0
    };
    wide.len().saturating_sub(prefix_len)
}

#[cfg(not(windows))]
fn path_units(path: &Path) -> usize {
    path.to_string_lossy().chars().count()
}

/// 符号链接、目录联接（junction）以及其它重解析点都算链接。
#[cfg(windows)]
fn is_link_like(meta: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
    meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
}

#[cfg(not(windows))]
fn is_link_like(meta: &std::fs::Metadata) -> bool {
    meta.file_type().is_symlink()
}

/// 文件的硬链接数。普通文件是 1，存在另一个名字时大于 1。
#[cfg(windows)]
fn link_count(path: &Path) -> AppResult<u32> {
    use std::os::windows::io::AsRawHandle;
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::Storage::FileSystem::{
        GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION,
    };

    let file = std::fs::File::open(path)?;
    let handle = HANDLE(file.as_raw_handle() as *mut _);
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    unsafe { GetFileInformationByHandle(handle, &mut info) }
        .map_err(|e| AppError::other(format!("读取文件链接数失败：{}: {e}", path.display())))?;
    Ok(info.nNumberOfLinks)
}

#[cfg(unix)]
fn link_count(path: &Path) -> AppResult<u32> {
    use std::os::unix::fs::MetadataExt;
    Ok(std::fs::metadata(path)?.nlink() as u32)
}

#[cfg(not(any(windows, unix)))]
fn link_count(_path: &Path) -> AppResult<u32> {
    Ok(1)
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
        crc: 0,
        children: Vec::new(),
        path: String::new(),
    };

    let mut total_bytes = 0u64;
    for entry in &archive.entries {
        let size = entry.preload.len() as u64 + entry.length as u64;
        total_bytes += size;
        insert(&mut root, &entry.path, size, entry.crc);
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

fn insert(root: &mut TreeNode, path: &str, size: u64, crc: u32) {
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
                    crc: if last { crc } else { 0 },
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
    use crate::l4d2::vpk::{crc32, decode_name_bytes, decode_text};

    #[test]
    fn kv_gate_rejects_free_text() {
        // 真 KV：引号键 + 紧跟大括号
        assert!(looks_like_kv("\"AddonInfo\"\n{\n\taddontitle \"x\"\n}"));
        // 前面允许空行和注释
        assert!(looks_like_kv("\n// 说明\n\"AddonInfo\" { }"));
        // 自由文本：说明文件、纯文本，一律不算
        assert!(!looks_like_kv("Back To School, мод для L4D2\n1) ..."));
        assert!(!looks_like_kv("note.txt\n{ braces but no quoted key }"));
        assert!(!looks_like_kv("\"only a quoted string\"\n不是块"));
    }

    #[test]
    fn cp1251_text_is_readable() {
        // "Привет" 的 CP1251 字节
        let bytes = [0xCF, 0xF0, 0xE8, 0xE2, 0xE5, 0xF2];
        assert_eq!(decode_text(&bytes), "Привет");
        // UTF-8 里正常的俄文不能被 CP1251 抢走
        assert_eq!(decode_text("Привет".as_bytes()), "Привет");
    }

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
    fn extract_entry_writes_exact_bytes() {
        let dir = std::env::temp_dir().join("l4d2_vpk_extract_entry_test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let vpk = dir.join("spray.vpk");
        let entries = sample();
        write_vpk(&vpk, &entries).unwrap();

        let archive = VpkArchive::open(&vpk).unwrap();
        let origin = archive.read_path("materials/spray/logo.vtf").unwrap().unwrap();
        let out = dir.join("exported").join("logo.vtf");
        let written = extract_entry(&vpk, "materials/spray/logo.vtf", &out).unwrap();
        assert_eq!(written, origin.len() as u64);
        assert_eq!(std::fs::read(&out).unwrap(), origin);

        // 目标可以是任意改过的名字（保存对话框允许），但仍写出原字节
        let renamed = dir.join("renamed.txt");
        let n = extract_entry(&vpk, "scripts/addoninfo.txt", &renamed).unwrap();
        assert_eq!(n, entries[0].data.len() as u64);
        assert_eq!(std::fs::read(&renamed).unwrap(), entries[0].data);

        // 包里没有的条目要报错，不能静默写出空文件
        assert!(extract_entry(&vpk, "no/such/file.txt", &dir.join("x.txt")).is_err());
    }

    #[test]
    fn extract_tree_writes_only_matching_prefix() {
        let dir = std::env::temp_dir().join("l4d2_vpk_extract_tree_test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let vpk = dir.join("test.vpk");
        let entries = sample();
        write_vpk(&vpk, &entries).unwrap();

        // 只导出 materials/spray/ 下的两个文件，保留包内完整相对路径
        let out = dir.join("tree_out");
        let outcome = extract_tree(&vpk, "materials/spray", &out).unwrap();
        assert_eq!(outcome.files, 2);
        assert_eq!(outcome.bytes, entries[1].data.len() as u64 + entries[2].data.len() as u64);
        assert!(
            std::fs::read(out.join("materials/spray/logo.vmt")).unwrap()
                == entries[1].data
        );
        assert!(
            std::fs::read(out.join("materials/spray/logo.vtf")).unwrap()
                == entries[2].data
        );
        // 前缀之外的 scripts/addoninfo.txt 不能被带出来
        assert!(!out.join("scripts/addoninfo.txt").exists());

        // 带尾斜杠的前缀等价；不存在的目录要报错而不是空成功
        let out2 = dir.join("tree_out2");
        assert_eq!(extract_tree(&vpk, "materials/spray/", &out2).unwrap().files, 2);
        assert!(extract_tree(&vpk, "no/such/dir", &dir.join("nope")).is_err());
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
        let outcome = extract(&vpk, &out).unwrap();
        assert_eq!(outcome.files, 3);
        assert!(outcome.bytes > 0);
        assert!(outcome.conflicts.is_empty());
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
    fn packs_deep_directories_like_official() {
        // 官方 vpk.exe 没有写死的层级上限（只受 Windows MAX_PATH 限制），
        // 17 层必须能封包，曾因 depth > 16 被误拒绝。
        let dir = std::env::temp_dir().join("l4d2_vpk_deep_test");
        let _ = std::fs::remove_dir_all(&dir);
        let mut deep = dir.join("src");
        for i in 1..=17 {
            deep.push(format!("d{i:02}"));
        }
        std::fs::create_dir_all(&deep).unwrap();
        std::fs::write(deep.join("deep.txt"), b"deep").unwrap();

        let vpk = dir.join("deep.vpk");
        let (count, _) = pack_dir(&dir.join("src"), &vpk).unwrap();
        assert_eq!(count, 1);

        let archive = VpkArchive::open(&vpk).unwrap();
        assert_eq!(archive.entries.len(), 1);
        assert!(archive.entries[0].path.ends_with("/d17/deep.txt"));
        assert_eq!(
            archive
                .read_path(&archive.entries[0].path)
                .unwrap()
                .unwrap(),
            b"deep"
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

        // 目录不带 CRC；文件必须带上目录树里那条，且和真实内容对得上
        let scripts = summary
            .root
            .children
            .iter()
            .find(|c| c.name == "scripts")
            .unwrap();
        assert_eq!(scripts.crc, 0, "目录不该有 CRC");
        let info = scripts.children.iter().find(|c| c.name == "addoninfo.txt").unwrap();
        assert_eq!(
            info.crc,
            crc32(b"\"AddonInfo\" { \"addonTitle\" \"Test\" }"),
            "文件节点要带目录树里记录的 CRC32"
        );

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

    #[test]
    fn rejects_hardlinked_files() {
        let dir = std::env::temp_dir().join("l4d2_vpk_hardlink_test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.txt"), b"x").unwrap();
        std::fs::hard_link(dir.join("a.txt"), dir.join("hard.txt")).unwrap();

        let err = pack_dir(&dir, &dir.join("out.vpk")).unwrap_err().to_string();
        assert!(err.contains("硬链接"), "{err}");

        std::fs::remove_dir_all(&dir).ok();
    }

    #[cfg(windows)]
    #[test]
    fn rejects_symlinked_files() {
        use std::os::windows::fs::symlink_file;

        let dir = std::env::temp_dir().join("l4d2_vpk_symlink_test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.txt"), b"x").unwrap();
        // 创建符号链接需要开发者模式或管理员权限；跑不了就跳过。
        if symlink_file(dir.join("a.txt"), dir.join("sym.txt")).is_err() {
            eprintln!("跳过：当前环境不能创建符号链接");
            std::fs::remove_dir_all(&dir).ok();
            return;
        }

        let err = pack_dir(&dir, &dir.join("out.vpk")).unwrap_err().to_string();
        assert!(err.contains("符号链接") || err.contains("目录联接"), "{err}");

        std::fs::remove_dir_all(&dir).ok();
    }

    /// 官方按首次遇到建组、写出时倒序；这里锁住这个顺序，避免回退到字典序。
    #[test]
    fn writes_groups_in_official_reverse_order() {
        let dir = std::env::temp_dir().join("l4d2_vpk_order_test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let vpk = dir.join("order.vpk");
        write_vpk(
            &vpk,
            &[
                PackEntry {
                    path: "nested/deep.txt".into(),
                    data: b"deep".to_vec(),
                },
                PackEntry {
                    path: "root.vtf".into(),
                    data: b"root".to_vec(),
                },
                PackEntry {
                    path: "flat.txt".into(),
                    data: b"flat".to_vec(),
                },
            ],
        )
        .unwrap();

        let archive = VpkArchive::open(&vpk).unwrap();
        let paths: Vec<&str> = archive.entries.iter().map(|e| e.path.as_str()).collect();
        // 扩展名首次顺序 txt→vtf，目录首次顺序 nested→root；两层都倒过来写
        assert_eq!(paths, vec!["root.vtf", "flat.txt", "nested/deep.txt"]);
        let offsets: std::collections::HashMap<&str, u32> = archive
            .entries
            .iter()
            .map(|e| (e.path.as_str(), e.offset))
            .collect();
        // 数据段仍按扫描顺序：deep → root → flat，而不是目录树的顺序
        assert_eq!(offsets["nested/deep.txt"], 0);
        assert_eq!(offsets["root.vtf"], 4);
        assert_eq!(offsets["flat.txt"], 8);
        for entry in &archive.entries {
            assert_eq!(entry.crc, crc32(&archive.read_entry(entry).unwrap()));
        }
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn packs_no_extension_like_official() {
        let dir = std::env::temp_dir().join("l4d2_vpk_noext_test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let vpk = dir.join("noext.vpk");
        write_vpk(
            &vpk,
            &[
                PackEntry {
                    path: "noext".into(),
                    data: b"no extension\n".to_vec(),
                },
                PackEntry {
                    path: "visible.txt".into(),
                    data: b"visible\n".to_vec(),
                },
            ],
        )
        .unwrap();

        let bytes = std::fs::read(&vpk).unwrap();
        let tree_size = u32::from_le_bytes(bytes[8..12].try_into().unwrap()) as usize;
        let tree = &bytes[12..12 + tree_size];
        // 无扩展名写成一个空格，不是空串（空串是目录分组的结束标记）
        assert!(tree.windows(10).any(|w| w == b" \0 \0noext\0"));

        let archive = VpkArchive::open(&vpk).unwrap();
        let paths: Vec<&str> = archive.entries.iter().map(|e| e.path.as_str()).collect();
        assert_eq!(paths, vec!["visible.txt", "noext"]);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[cfg(windows)]
    #[test]
    fn lowercases_and_encodes_chinese_names_like_official() {
        let dir = std::env::temp_dir().join("l4d2_vpk_gbk_test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let vpk = dir.join("gbk.vpk");
        write_vpk(
            &vpk,
            &[PackEntry {
                path: "中文名.TXT".into(),
                data: b"gbk".to_vec(),
            }],
        )
        .unwrap();

        let bytes = std::fs::read(&vpk).unwrap();
        // 官方按 CP_ACP 把名字写进目录树，ASCII 后缀逐字节小写。
        // 系统代码页不是 GBK 时（CI runner 通常是英文/UTF-8），写死的 GBK 字节
        // 不成立，所以期望值按当前系统的 ACP 算，而不是把中文区域设置写进测试。
        let stem = lower_name_bytes("中文名");
        assert!(bytes.windows(stem.len()).any(|w| w == stem));
        assert!(bytes.windows(4).any(|w| w == b"txt\0"), "扩展名要小写");
        let archive = VpkArchive::open(&vpk).unwrap();
        assert_eq!(
            archive.entries[0].path,
            format!("{}.txt", decode_name_bytes(&stem)),
        );
        std::fs::remove_dir_all(&dir).ok();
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
        let audio = media.audio.expect("wav 要带上格式信息");
        assert_eq!(audio.sample_rate, 8_000);
        assert_eq!(audio.channels, 1);
        assert_eq!(audio.bits_per_sample, 8, "wav_head 是 8 位无符号");

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn audio_media_carries_level_and_silence() {
        // 100 帧静音 + 100 帧满幅：峰值 0 dBFS、有削顶、首静音 2 ms
        let mut samples: Vec<i16> = vec![0; 100 * 2];
        for _ in 0..100 {
            samples.push(32767);
            samples.push(-32768);
        }
        let data: Vec<u8> = samples.iter().flat_map(|s| s.to_le_bytes()).collect();
        let mut wav = wav_head();
        wav[4..8].copy_from_slice(&(36 + data.len() as u32).to_le_bytes());
        wav[22..24].copy_from_slice(&2u16.to_le_bytes()); // 双声道
        wav[24..28].copy_from_slice(&44_100u32.to_le_bytes());
        wav[28..32].copy_from_slice(&(44_100u32 * 4).to_le_bytes());
        wav[32..34].copy_from_slice(&4u16.to_le_bytes());
        wav[34..36].copy_from_slice(&16u16.to_le_bytes()); // 位深：wav_head 默认 8 位
        wav[40..44].copy_from_slice(&(data.len() as u32).to_le_bytes());
        wav.extend_from_slice(&data);

        let dir = std::env::temp_dir().join("l4d2_vpk_audio_info_test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let vpk = dir.join("audio-info.vpk");
        write_vpk(
            &vpk,
            &[PackEntry {
                path: "sound/weapons/gun.wav".into(),
                data: wav,
            }],
        )
        .unwrap();

        let view = read_entry_view(&vpk, "sound/weapons/gun.wav").unwrap();
        let audio = view.media.and_then(|m| m.audio).expect("要带音频信息");
        assert_eq!(audio.channels, 2);
        assert_eq!(audio.sample_rate, 44_100);
        assert_eq!(audio.duration_ms, 4, "200 帧 @ 44.1 kHz");
        assert_eq!(audio.peak_dbfs.map(|d| d.round()), Some(0.0));
        assert_eq!(audio.clipped, 200);
        assert_eq!(audio.leading_silence_ms, 2);

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn big_audio_still_gets_a_preview() {
        // 15 MB 的 wav（超过 8 MB 的通用预览上限）：以前直接给一句「音频太大」，
        // 现在要照常内联。用户要的是能听，不是看体积。
        let dir = std::env::temp_dir().join("l4d2_vpk_big_audio_test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let mut wav = wav_head();
        wav.resize(9 * 1024 * 1024, 0);
        assert!(wav.len() > PREVIEW_READ_MAX, "得真的超过 8 MB 才有意义");
        let vpk = dir.join("big-audio.vpk");
        write_vpk(
            &vpk,
            &[PackEntry {
                path: "sound/music/long_track.wav".into(),
                data: wav,
            }],
        )
        .unwrap();

        let view = read_entry_view(&vpk, "sound/music/long_track.wav").unwrap();
        assert_eq!(view.kind, "audio");
        assert!(view.note.is_none(), "九兆的 wav 不该再报「太大」：{:?}", view.note);
        let media = view.media.expect("要给 data URL");
        assert_eq!(media.mime, "audio/wav");
        assert!(media.data_url.starts_with("data:audio/wav;base64,"));

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn flags_oversized_media_instead_of_inlining_it() {
        // 8 MB + 1 的封面：以前 read_entry 直接报错，界面上只看到「太大」两个字；
        // 现在要给出一条能照着做的说明，而不是中断预览。
        let dir = std::env::temp_dir().join("l4d2_vpk_oversize_test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let mut big = png_head(4096, 4096);
        big.resize(PREVIEW_READ_MAX + 1, 0);
        let vpk = dir.join("big.vpk");
        write_vpk(
            &vpk,
            &[PackEntry {
                path: "addonimage.png".into(),
                data: big.clone(),
            }],
        )
        .unwrap();

        let view = read_entry_view(&vpk, "addonimage.png").unwrap();
        assert_eq!(view.kind, "image", "按扩展名猜类型，别退回 binary");
        assert!(view.media.is_none(), "超上限不要内联数据");
        assert_eq!(view.bytes, big.len() as u64);
        assert!(view
            .note
            .unwrap_or_default()
            .contains("预览上限"));

        std::fs::remove_dir_all(&dir).ok();
    }

    /// 手工拼 v1 包：目录树原样写，不走 `build_vpk` 的小写化。
    /// 用来复现工坊里真出现过的两种怪包——名字只差大小写、声明长度超过实际数据。
    fn craft_raw_vpk(path: &Path, dir_name: &str, files: &[(&str, u32, u32)], data: &[u8]) {
        let mut tree = Vec::new();
        tree.extend_from_slice(b"txt\0");
        tree.extend_from_slice(dir_name.as_bytes());
        tree.push(0);
        for (name, offset, length) in files {
            tree.extend_from_slice(name.as_bytes());
            tree.push(0);
            let slice = data
                .get(*offset as usize..(*offset + *length) as usize)
                .unwrap_or(&[]);
            tree.extend_from_slice(&crc32(slice).to_le_bytes());
            tree.extend_from_slice(&0u16.to_le_bytes());
            tree.extend_from_slice(&0x7FFFu16.to_le_bytes());
            tree.extend_from_slice(&offset.to_le_bytes());
            tree.extend_from_slice(&length.to_le_bytes());
            tree.extend_from_slice(&0xFFFFu16.to_le_bytes());
        }
        tree.extend_from_slice(&[0, 0, 0]);

        let mut out = Vec::new();
        out.extend_from_slice(&VPK_SIGNATURE.to_le_bytes());
        out.extend_from_slice(&1u32.to_le_bytes());
        out.extend_from_slice(&(tree.len() as u32).to_le_bytes());
        out.extend_from_slice(&tree);
        out.extend_from_slice(data);
        std::fs::write(path, out).unwrap();
    }

    #[test]
    fn extract_merges_case_conflicts_and_reports_them() {
        let dir = std::env::temp_dir().join("l4d2_vpk_case_conflict_test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let vpk = dir.join("case_conflict.vpk");
        craft_raw_vpk(
            &vpk,
            "scripts",
            &[("dup", 0, 5), ("DUP", 5, 5)],
            b"LOWERUPPER",
        );

        let out = dir.join("out");
        let outcome = extract(&vpk, &out).unwrap();
        assert_eq!(outcome.files, 1, "落到同一个磁盘文件，只能算一个");
        assert_eq!(outcome.bytes, 5);
        assert_eq!(outcome.conflicts.len(), 1);
        assert!(outcome.conflicts[0].contains("DUP"));
        assert_eq!(
            std::fs::read_to_string(out.join("scripts/dup.txt")).unwrap(),
            "LOWER",
            "先出现的那条留下，不许被后一条静默覆盖"
        );

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn refuses_truncated_archive_before_writing_anything() {
        // 目录树声明 1 GB，文件里根本没有这段数据：必须在建输出目录之前就报错，
        // 而不是先写掉几十个文件再半路停下。
        let dir = std::env::temp_dir().join("l4d2_vpk_truncated_test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let vpk = dir.join("truncated.vpk");
        craft_raw_vpk(
            &vpk,
            "big",
            &[("huge.bin.txt", 0, 1024 * 1024 * 1024)],
            b"only a few bytes",
        );

        let out = dir.join("out");
        let err = extract(&vpk, &out).unwrap_err();
        assert!(
            err.to_string().contains("不完整"),
            "要说得清是包被截断：{err}"
        );
        assert!(!out.exists(), "校验失败时不该建出输出目录");

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn rejects_paths_that_only_differ_in_case() {
        let entries = vec![
            PackEntry {
                path: "scripts/dup.txt".into(),
                data: b"lower".to_vec(),
            },
            PackEntry {
                path: "scripts/DUP.txt".into(),
                data: b"UPPER".to_vec(),
            },
        ];
        let err = build_vpk(&entries).unwrap_err().to_string();
        assert!(err.contains("重名"), "{err}");
        assert!(err.contains("scripts/DUP.txt"), "要点名是哪个文件：{err}");
    }

    /// 嵌套 / 重名块必须走 JSON：扁平表看不出哪个值属于哪个块。
    #[test]
    fn nested_kv_goes_to_json_and_keeps_repeated_blocks() {
        let src = r#"
"sc_test"
{
    "dsp" "1"
    "playlooping"
    {
        "volume" "1.0"
        "wave" "sh1/cliff2.wav"
    }
    "playlooping"
    {
        "volume" "0.5"
        "wave" "sh1/buildup0.wav"
    }
}
"#;
        let obj = crate::l4d2::keyvalues::parse(src).unwrap();
        assert!(kv_is_lossy(&obj, 0), "重名块要判成会丢信息");

        let json = kv_json(&obj, 0);
        assert!(json.contains("\"playlooping\": ["), "{json}");
        assert!(json.contains("sh1/cliff2.wav"), "{json}");
        assert!(json.contains("sh1/buildup0.wav"), "{json}");
        // 键顺序按原文，不排字典序：dsp 在 playlooping 前面
        let dsp = json.find("\"dsp\"").unwrap();
        let loop_at = json.find("\"playlooping\"").unwrap();
        assert!(dsp < loop_at, "{json}");
    }

    /// addoninfo 这种一层分组不丢信息，仍然走表格。
    #[test]
    fn flat_kv_keeps_the_table_view() {
        let src = "\"AddonInfo\"\n{\n\t\"title\" \"Test\"\n\t\"addonversion\" \"3\"\n}\n";
        let obj = crate::l4d2::keyvalues::parse(src).unwrap();
        assert!(!kv_is_lossy(&obj, 0));
        let json = kv_json(&obj, 0);
        assert!(json.contains("\"AddonInfo\": {"), "{json}");
        assert!(json.contains("\"title\": \"Test\""), "{json}");
    }

    /// 长度要按「用户看到的路径」算：`canonicalize()` 加的 `\\?\` 前缀不算。
    #[test]
    #[cfg(windows)]
    fn counts_path_length_without_verbatim_prefix() {
        assert_eq!(path_units(Path::new(r"\\?\C:\a\b")), r"C:\a\b".len());
        assert_eq!(
            path_units(Path::new(r"\\?\UNC\srv\share\x")),
            r"\\srv\share\x".len()
        );
        // 259 是官方还能处理的极限，260 就该被拦下来
        let ok = format!(r"C:\{}", "a".repeat(256));
        assert_eq!(path_units(Path::new(&ok)), 259);
        let bad = format!(r"C:\{}", "a".repeat(257));
        assert_eq!(path_units(Path::new(&bad)), 260);
        assert!(path_units(Path::new(&bad)) >= MAX_PATH_UNITS);
    }
}
