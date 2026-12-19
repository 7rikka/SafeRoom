//! 按目录重建 L4D2 的 `sound.cache`。
//!
//! 文件格式（L4D2 / Source 2007，全部小端）：
//!
//! ```text
//! header:
//!   u32 2
//!   u32 3
//!   u32 0
//!   u32 entry_count
//!
//! entry:
//!   u32 payload_len                  // 后面的字节数，不含这 4 字节本身
//!   payload_len bytes:
//!     path\0                         // 相对内容根，如 sound\ambient\alarms\alarm1.wav
//!     u32 file_size                  // 整个音频文件大小
//!     u32 format_flags               // (sample_rate << 14) | format_code
//!     u8  has_extra                  // 0 = 无附加块；1 = 后面跟语音口型数据
//!     u32 data_offset                // data chunk 数据区在文件里的偏移
//!     u32 data_size                  // data chunk 字节数
//!     i32 loop_start                 // -1 = 不循环；否则循环起始采样帧
//!     u32 sample_frames              // 采样帧数（MP3 为 0）
//!     [extra bytes]                  // 仅 has_extra = 1 时存在
//! ```
//!
//! `format_code` 是从官方缓存里核对出来的：
//! 16-bit mono = 0x14c1、16-bit stereo = 0x1941、
//! 8-bit mono = 0x12a1、8-bit stereo = 0x1521、MP3 = 0x0002。
//! 官方条目按路径 ASCII 升序排列，这里也按同样顺序写。
//!
//! 只要 WAV 里带 `VDAT` 块，`has_extra` 就是口型/音素时间轴（与路径无关，官方
//! `sound\common\bugreporter_failed.wav` 也带）：
//!
//! ```text
//! u8  version = 1
//! u16 phoneme_count
//!   [phoneme_count] u16 ipa_code, f32 start_sec, f32 end_sec
//! u16 accent_count                 // 第二段（强调点）：f32 time, u16 code；多数条目为 0
//!   [accent_count] f32 time, u16 code
//! u8  voice_duck                   // VDAT 的 OPTIONS voice_duck（0 / 1）
//! ```
//!
//! 官方缓存里的音素来自 WAV 内嵌的 `VDAT` 文本块（Valve 的 `phonemeextractor`
//! 预先算好写进 WAV 的口型数据），引擎重建缓存时只是把它编译成二进制：音素数字 ID
//! 映射成 IPA 码点、强调权重按 `* 32767` 截断成 u16。这里同样只解析 `VDAT`
//! 逐字节复刻官方结果；不读取旧 `sound.cache`，没有 `VDAT` 的 WAV 不写口型数据。
//! `VDAT` 的 `PLAINTEXT` 里常有 Windows-1252 字节（`…` = 0x85、`’` = 0x92），
//! 不是合法 UTF-8，所以按 UTF-8 有损解码后再解析（音素行本身全是 ASCII）。

use std::fs;
use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::error::{AppError, AppResult};
use crate::l4d2::vpk::VpkArchive;

const FORMAT_MP3: u32 = 0x0002;
const FORMAT_PCM16_MONO: u32 = 0x14c1;
const FORMAT_PCM16_STEREO: u32 = 0x1941;
const FORMAT_PCM8_MONO: u32 = 0x12a1;
const FORMAT_PCM8_STEREO: u32 = 0x1521;

/// 一条被跳过的音频文件及原因
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SoundCacheSkip {
    pub path: String,
    pub reason: String,
}

/// 重建结果（前端直接展示）
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SoundCacheResult {
    pub selected_dir: String,
    pub sound_dir: String,
    pub cache_path: String,
    pub wav_files: usize,
    pub mp3_files: usize,
    pub entries: usize,
    pub bytes: usize,
    pub generated_extras: usize,
    pub skipped: Vec<SoundCacheSkip>,
}

struct AudioMeta {
    file_size: u32,
    flags: u32,
    data_offset: u32,
    data_size: u32,
    loop_start: i32,
    frames: u32,
}

struct Entry {
    path: String,
    meta: AudioMeta,
    extra: Vec<u8>,
}

/// 扫描目录并写入 `<sound_dir>/sound.cache`。
///
/// 目录可以是 MOD 根目录（下面有 `sound/` 子目录），也可以直接是 `sound` 目录。
/// 口型数据只从语音 WAV 内嵌的 `VDAT` 块解析，不读取已有缓存。
pub fn rebuild(selected: &Path) -> AppResult<SoundCacheResult> {
    rebuild_with_progress(selected, |_, _, _| {})
}

/// 同 [`rebuild`]，每处理一个文件前回调 `on_progress(当前缓存键, 已处理数, 总数)`；
/// 开始前先回调一次 `("", 0, total)`，全部处理完再回调一次 `("", total, total)`。
pub fn rebuild_with_progress<F>(selected: &Path, mut on_progress: F) -> AppResult<SoundCacheResult>
where
    F: FnMut(&str, usize, usize),
{
    if !selected.is_dir() {
        return Err(AppError::InvalidPath(format!(
            "不是有效目录：{}",
            selected.display()
        )));
    }

    let (sound_dir, cache_path) = resolve_layout(selected);

    let mut files = Vec::new();
    collect_audio(&sound_dir, &mut files)?;
    if files.is_empty() {
        return Err(AppError::InvalidPath(format!(
            "{} 里没有找到 .wav 或 .mp3 文件",
            sound_dir.display()
        )));
    }
    let total = files.len();

    let mut entries = Vec::new();
    let mut skipped = Vec::new();
    let mut wav_files = 0usize;
    let mut mp3_files = 0usize;
    let mut generated_extras = 0usize;

    on_progress("", 0, total);

    for (idx, file) in files.iter().enumerate() {
        let cache_key = match cache_path_for(&sound_dir, file) {
            Ok(p) => p,
            Err(reason) => {
                on_progress(&file.display().to_string(), idx, total);
                skipped.push(SoundCacheSkip {
                    path: file.display().to_string(),
                    reason,
                });
                continue;
            }
        };
        on_progress(&cache_key, idx, total);

        let data = match fs::read(file) {
            Ok(d) => d,
            Err(err) => {
                skipped.push(SoundCacheSkip {
                    path: cache_key,
                    reason: format!("读取失败：{err}"),
                });
                continue;
            }
        };

        let is_mp3 = file
            .extension()
            .and_then(|s| s.to_str())
            .is_some_and(|s| s.eq_ignore_ascii_case("mp3"));
        let meta = if is_mp3 {
            mp3_files += 1;
            parse_mp3(&data)
        } else {
            wav_files += 1;
            parse_wav(&data)
        };
        let meta = match meta {
            Ok(m) => m,
            Err(reason) => {
                skipped.push(SoundCacheSkip {
                    path: cache_key,
                    reason,
                });
                continue;
            }
        };

        // 带 VDAT 块的 WAV：把 VDAT 文本编译成口型附加块；没有 VDAT 就留空。
        // VDAT 的 PLAINTEXT 里可能混有 cp1252 字节，按 UTF-8 有损解码即可。
        let mut extra = Vec::new();
        if !is_mp3 {
            if let Some(gen) = wav_vdat(&data)
                .map(|v| parse_vdat_extra(&String::from_utf8_lossy(&v)))
            {
                extra = gen;
                generated_extras += 1;
            }
        }

        entries.push(Entry {
            path: cache_key,
            meta,
            extra,
        });
    }

    on_progress("", total, total);

    if entries.is_empty() {
        return Err(AppError::InvalidPath(
            "目录里没有可用的音频文件（目前支持 8/16-bit PCM WAV 与 MP3）".into(),
        ));
    }

    entries.sort_by(|a, b| a.path.cmp(&b.path));
    let bytes = encode(&entries);
    write_atomic(&cache_path, &bytes)?;

    Ok(SoundCacheResult {
        selected_dir: selected.display().to_string(),
        sound_dir: sound_dir.display().to_string(),
        cache_path: cache_path.display().to_string(),
        wav_files,
        mp3_files,
        entries: entries.len(),
        bytes: bytes.len(),
        generated_extras,
        skipped,
    })
}

/// 选中的是 MOD 根目录（含 `sound/`）就用 `<根>/sound`，否则把选中目录当 `sound` 目录。
fn resolve_layout(selected: &Path) -> (PathBuf, PathBuf) {
    let sub = selected.join("sound");
    if sub.is_dir() {
        let cache = sub.join("sound.cache");
        (sub, cache)
    } else {
        let cache = selected.join("sound.cache");
        (selected.to_path_buf(), cache)
    }
}

fn collect_audio(dir: &Path, out: &mut Vec<PathBuf>) -> AppResult<()> {
    let mut stack = vec![dir.to_path_buf()];
    while let Some(cur) = stack.pop() {
        for entry in fs::read_dir(&cur)? {
            let entry = entry?;
            let ft = entry.file_type()?;
            if ft.is_dir() {
                stack.push(entry.path());
            } else if ft.is_file() {
                let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
                if name.ends_with(".wav") || name.ends_with(".mp3") {
                    out.push(entry.path());
                }
            }
        }
    }
    out.sort();
    Ok(())
}

fn cache_path_for(sound_dir: &Path, file: &Path) -> Result<String, String> {
    let rel = file
        .strip_prefix(sound_dir)
        .map_err(|_| "文件不在 sound 目录下".to_string())?;
    let mut parts = Vec::new();
    for comp in rel.components() {
        let s = comp
            .as_os_str()
            .to_str()
            .ok_or_else(|| "路径含非 UTF-8 字符".to_string())?;
        if !s.is_ascii() {
            return Err("路径含非 ASCII 字符，源引擎无法稳定识别".into());
        }
        parts.push(s.to_ascii_lowercase());
    }
    Ok(format!("sound\\{}", parts.join("\\")))
}

fn parse_wav(bytes: &[u8]) -> Result<AudioMeta, String> {
    if bytes.len() < 44 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err("不是 RIFF/WAVE 文件".into());
    }

    let mut fmt: Option<(u16, u16, u32, u16, u16)> = None;
    let mut data: Option<(usize, usize)> = None;
    let mut smpl_loop: Option<i32> = None;
    let mut cue_loop: Option<i32> = None;

    let mut pos = 12usize;
    while pos + 8 <= bytes.len() {
        let id = &bytes[pos..pos + 4];
        let size = le32(bytes, pos + 4) as usize;
        let body = pos + 8;
        let avail = bytes.len().saturating_sub(body);
        // 个别官方 WAV（commentary 目录）的 data 块声明长度是奇数、文件末尾少了 RIFF
        // 规定的 1 字节补位：引擎按块头声明值记录 data_size，这里对齐官方缓存；
        // 只有声明值超出文件超过 1 字节（真正截断）才退回实际可用长度。
        let len = if size <= avail {
            size
        } else if size == avail + 1 && size % 2 == 1 {
            size
        } else {
            avail
        };

        if id == b"fmt " && len >= 16 {
            fmt = Some((
                le16(bytes, body),
                le16(bytes, body + 2),
                le32(bytes, body + 4),
                le16(bytes, body + 12),
                le16(bytes, body + 14),
            ));
        } else if id == b"data" && data.is_none() {
            data = Some((body, len));
        } else if id == b"smpl" && len >= 48 {
            // 9 个 u32 头之后是 loop 结构：cueId / type / start / end / ...
            let loops = le32(bytes, body + 28);
            if loops > 0 {
                let start = le32(bytes, body + 44) as i32;
                smpl_loop = Some(start);
            }
        } else if id == b"cue " && len >= 28 {
            // cue 点：count(u32) 后每个 24 字节：name / position / fccChunk /
            // chunkStart / blockStart / sampleOffset。引擎取的是 sampleOffset
            // （偏移 +20），不是 position（例如 diesel_loop2.wav 的 position=877
            // 但 sampleOffset=0，官方缓存 loop_start=0）。
            let count = le32(bytes, body);
            if count > 0 {
                cue_loop = Some(le32(bytes, body + 24) as i32);
            }
        }

        let next = body
            .checked_add(size)
            .and_then(|v| v.checked_add(size & 1))
            .unwrap_or(bytes.len());
        if next <= pos {
            break;
        }
        pos = next;
    }

    let (tag, channels, sample_rate, _block_align, bits) =
        fmt.ok_or_else(|| "缺少 fmt 块".to_string())?;
    let (data_offset, data_size) = data.ok_or_else(|| "缺少 data 块".to_string())?;

    if !(tag == 1 || tag == 0xFFFE) {
        return Err(format!("不支持的 WAV 编码（wFormatTag={tag}）"));
    }
    if !(channels == 1 || channels == 2) || !(bits == 8 || bits == 16) {
        return Err(format!(
            "不支持的 WAV 格式（{channels} 声道 / {bits}-bit）"
        ));
    }
    if sample_rate == 0 || sample_rate > u16::MAX as u32 {
        return Err(format!("采样率超出范围：{sample_rate}"));
    }

    let code = match (bits, channels) {
        (16, 1) => FORMAT_PCM16_MONO,
        (16, 2) => FORMAT_PCM16_STEREO,
        (8, 1) => FORMAT_PCM8_MONO,
        (8, 2) => FORMAT_PCM8_STEREO,
        _ => unreachable!(),
    };
    let flags = (sample_rate << 14) | code;

    let block = channels as usize * (bits as usize / 8);
    if block == 0 {
        return Err("WAV 块对齐为 0".into());
    }
    let frames = (data_size / block) as u32;
    let loop_start = smpl_loop.or(cue_loop).unwrap_or(-1);

    Ok(AudioMeta {
        file_size: u32::try_from(bytes.len()).map_err(|_| "文件超过 4GB".to_string())?,
        flags,
        data_offset: u32::try_from(data_offset).map_err(|_| "data 偏移超过 4GB".to_string())?,
        data_size: u32::try_from(data_size).map_err(|_| "data 大小超过 4GB".to_string())?,
        loop_start,
        frames,
    })
}

fn parse_mp3(bytes: &[u8]) -> Result<AudioMeta, String> {
    let (rate, _channels) = mp3_header(bytes).ok_or_else(|| "无法识别 MP3 帧头".to_string())?;
    let size = u32::try_from(bytes.len()).map_err(|_| "文件超过 4GB".to_string())?;
    // 官方缓存里的 MP3：data_offset=0、data_size=文件大小、loop_start=0、frames=0
    Ok(AudioMeta {
        file_size: size,
        flags: (rate << 14) | FORMAT_MP3,
        data_offset: 0,
        data_size: size,
        loop_start: 0,
        frames: 0,
    })
}

fn mp3_header(bytes: &[u8]) -> Option<(u32, u16)> {
    let mut start = 0usize;
    if bytes.len() >= 10 && &bytes[0..3] == b"ID3" {
        let size = ((bytes[6] as usize & 0x7f) << 21)
            | ((bytes[7] as usize & 0x7f) << 14)
            | ((bytes[8] as usize & 0x7f) << 7)
            | (bytes[9] as usize & 0x7f);
        start = 10 + size;
        if bytes[5] & 0x10 != 0 {
            start += 10;
        }
    }
    if start >= bytes.len() {
        return None;
    }

    for i in start..bytes.len().saturating_sub(3) {
        if bytes[i] != 0xFF || (bytes[i + 1] & 0xE0) != 0xE0 {
            continue;
        }
        let b1 = bytes[i + 1];
        let b2 = bytes[i + 2];
        let ver = (b1 >> 3) & 0x03;
        let layer = (b1 >> 1) & 0x03;
        let br_idx = (b2 >> 4) & 0x0f;
        let sr_idx = (b2 >> 2) & 0x03;
        if ver == 1 || layer == 0 || br_idx == 0 || br_idx == 15 || sr_idx == 3 {
            continue;
        }
        let base = [44100u32, 48000, 32000][sr_idx as usize];
        let rate = match ver {
            3 => base,      // MPEG 1
            2 => base / 2,  // MPEG 2
            0 => base / 4,  // MPEG 2.5
            _ => continue,
        };
        let mode = (bytes[i + 3] >> 6) & 0x03;
        let channels = if mode == 3 { 1 } else { 2 };
        return Some((rate, channels));
    }
    None
}

/// 取 WAV 里 `VDAT` 块的内容（Valve 预计算的口型文本数据）
fn wav_vdat(bytes: &[u8]) -> Option<Vec<u8>> {
    if bytes.len() < 12 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return None;
    }
    let mut pos = 12usize;
    while pos + 8 <= bytes.len() {
        let id = &bytes[pos..pos + 4];
        let size = le32(bytes, pos + 4) as usize;
        let body = pos + 8;
        if id == b"VDAT" {
            let end = body.checked_add(size)?.min(bytes.len());
            return Some(bytes[body..end].to_vec());
        }
        let next = body
            .checked_add(size)
            .and_then(|v| v.checked_add(size & 1))
            .unwrap_or(bytes.len());
        if next <= pos {
            break;
        }
        pos = next;
    }
    None
}

/// VDAT 的 PLAINTEXT 里混着 Windows-1252 字节，按 UTF-8 有损解码会把 `…` / `’`
/// 这类标点变成 U+FFFD。这里只补 0x80–0x9F 这段和 Latin-1 不一致的字符。
fn decode_cp1252(bytes: &[u8]) -> String {
    fn high(b: u8) -> Option<char> {
        Some(match b {
            0x80 => '€',
            0x82 => '‚',
            0x83 => 'ƒ',
            0x84 => '„',
            0x85 => '…',
            0x86 => '†',
            0x87 => '‡',
            0x88 => 'ˆ',
            0x89 => '‰',
            0x8a => 'Š',
            0x8b => '‹',
            0x8c => 'Œ',
            0x8e => 'Ž',
            0x91 => '‘',
            0x92 => '’',
            0x93 => '“',
            0x94 => '”',
            0x95 => '•',
            0x96 => '–',
            0x97 => '—',
            0x98 => '˜',
            0x99 => '™',
            0x9a => 'š',
            0x9b => '›',
            0x9c => 'œ',
            0x9e => 'ž',
            0x9f => 'Ÿ',
            _ => return None,
        })
    }

    let mut out = String::with_capacity(bytes.len());
    for &b in bytes {
        out.push(if b < 0x80 {
            b as char
        } else {
            high(b).unwrap_or(b as char)
        });
    }
    out
}

/// 从 VDAT 的 `PLAINTEXT { ... }` 里取台词原文（Valve 预生成的字幕文本）。
fn vdat_plaintext(vdat: &[u8]) -> Option<String> {
    let text = decode_cp1252(vdat);
    let mut lines = text.lines();
    while let Some(line) = lines.next() {
        if line.trim() != "PLAINTEXT" {
            continue;
        }
        loop {
            match lines.next() {
                Some(l) if l.trim().is_empty() => continue,
                Some(l) if l.trim() == "{" => break,
                _ => return None,
            }
        }
        let mut body = Vec::new();
        for line in lines.by_ref() {
            if line.trim() == "}" {
                break;
            }
            body.push(line.trim_end());
        }
        let joined = body.join("\n").trim().to_string();
        return if joined.is_empty() { None } else { Some(joined) };
    }
    None
}

/// 音素对照的单一数据源：(VDAT 数字 ID, `sound.cache` 里的 IPA 码点, 可读字符)。
/// 解析用的 [`phoneme_code`] / [`ipa_for_code`] 与前端悬浮对照表都从这张表派生，
/// 免得改了一处忘了另一处（与官方缓存逐条核对过）。
const PHONEME_TABLE: &[(u16, u16, char)] = &[
    (95, 0x5f, '_'),   // <sil>
    (97, 0x61, 'a'),
    (98, 0x62, 'b'),
    (100, 0x64, 'd'),
    (101, 0x65, 'e'),
    (102, 0x66, 'f'),
    (103, 0x67, 'g'),
    (104, 0x68, 'h'),
    (105, 0x69, 'i'),
    (106, 0x6a, 'j'),
    (107, 0x6b, 'k'),
    (108, 0x6c, 'l'),
    (109, 0x6d, 'm'),
    (110, 0x6e, 'n'),
    (111, 0x6f, 'o'),
    (112, 0x70, 'p'),
    (114, 0x72, 'r'),
    (115, 0x73, 's'),
    (116, 0x74, 't'),
    (117, 0x75, 'u'),
    (118, 0x76, 'v'),
    (119, 0x77, 'w'),
    (122, 0x7a, 'z'),
    (230, 0xe6, 'æ'),
    (240, 0xf0, 'ð'),
    (331, 0x14b, 'ŋ'),
    (593, 0x251, 'ɑ'),
    (596, 0x254, 'ɔ'),
    (601, 0x259, 'ə'),
    (602, 0x25a, 'ɚ'),
    (603, 0x25b, 'ɛ'),
    (604, 0x25c, 'ɜ'),
    (605, 0x25d, 'ɝ'),
    (609, 0x261, 'ɡ'),
    (614, 0x266, 'ɦ'),
    (616, 0x268, 'ɨ'),
    (618, 0x26a, 'ɪ'),
    (619, 0x26b, 'ɫ'),
    (633, 0x279, 'ɹ'),
    (635, 0x27b, 'ɻ'),
    (638, 0x27e, 'ɾ'),
    (643, 0x283, 'ʃ'),
    (650, 0x28a, 'ʊ'),
    (652, 0x28c, 'ʌ'),
    (658, 0x292, 'ʒ'),
    (676, 0x2a4, 'ʤ'),
    (679, 0x2a7, 'ʧ'),
    (952, 0x3b8, 'θ'),
];

/// 对照表里的一行，供前端悬浮面板展示。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PhonemeId {
    /// VDAT 文本里的音素数字 ID
    pub pid: u16,
    /// `sound.cache` 里实际存的 IPA 码点
    pub code: u16,
    /// 可读的 IPA 字符
    pub ipa: String,
}

/// 完整音素 ID 对照表（按数字 ID 升序）。
pub fn phoneme_table() -> Vec<PhonemeId> {
    PHONEME_TABLE
        .iter()
        .map(|(pid, code, ipa)| PhonemeId {
            pid: *pid,
            code: *code,
            ipa: ipa.to_string(),
        })
        .collect()
}

/// VDAT 里的音素数字 ID → `sound.cache` 里存的 IPA 码点。
fn phoneme_code(pid: u16) -> Option<u16> {
    PHONEME_TABLE
        .iter()
        .find(|(p, _, _)| *p == pid)
        .map(|(_, code, _)| *code)
}

/// 把 WAV 里的 `VDAT` 文本编译成 `sound.cache` 的二进制口型附加块。
///
/// 格式：`VERSION 1.0` 下分 `WORDS` / `EMPHASIS` 段；`WORDS` 里音素行形如
/// `pid name start end weight`，按数字 ID 查表；`EMPHASIS` 里每行
/// `time weight`，权重按 `weight * 32767` 截断成 u16。
///
/// 官方的 `WORDS` 解析是「按空白切 token 流、每个音素固定读 5 个 token
/// （pid name start end weight），读到 pid 位置是 `}` 就结束当前词」，而不是按行
/// 解析：个别官方 VDAT 的音素行 name 为空只有 4 列（如 dlc2/dlc3 的
/// `grabbedbysmoker02b.wav`、`emphaticgo02.wav`、`generic49.wav`），会把下一行的
/// `}` 当成 weight 吞掉，后面整串 token 错位（`WORD`/音素名被当成 pid → 0，
/// 行尾的 end 被当成 start、weight `1` 被当成 end）。这里按同样方式解析，才能与
/// 官方缓存逐字节一致。
fn parse_vdat_extra(text: &str) -> Vec<u8> {
    enum Section {
        None,
        Words,
        Emphasis,
        Options,
        Other,
    }
    fn next_tok<'a>(toks: &[Vec<&'a str>], j: &mut usize, k: &mut usize) -> Option<&'a str> {
        while *j < toks.len() {
            if *k < toks[*j].len() {
                let t = toks[*j][*k];
                *k += 1;
                return Some(t);
            }
            *j += 1;
            *k = 0;
        }
        None
    }

    let lines: Vec<&str> = text.lines().collect();
    let toks: Vec<Vec<&str>> = lines.iter().map(|l| l.split_whitespace().collect()).collect();
    let mut section = Section::None;
    let mut phonemes: Vec<(u16, f32, f32)> = Vec::new();
    let mut emphasis: Vec<(f32, u16)> = Vec::new();
    let mut voice_duck = false;

    let mut i = 0usize;
    while i < lines.len() {
        let line = lines[i].trim();
        if line.is_empty() {
            i += 1;
            continue;
        }
        match line {
            "WORDS" => {
                section = Section::Words;
                i += 1;
                continue;
            }
            "EMPHASIS" => {
                section = Section::Emphasis;
                i += 1;
                continue;
            }
            "OPTIONS" => {
                section = Section::Options;
                i += 1;
                continue;
            }
            "PLAINTEXT" | "CLOSECAPTION" | "VERSION" => {
                section = Section::Other;
                i += 1;
                continue;
            }
            _ => {}
        }
        if line.starts_with("VERSION") {
            section = Section::Other;
            i += 1;
            continue;
        }
        if line == "{" || line == "}" {
            i += 1;
            continue;
        }
        match section {
            Section::Words => {
                if toks[i].first() != Some(&"WORD") {
                    i += 1;
                    continue;
                }
                // 跳过 WORD 头行和音素块的起始 "{"
                i += 1;
                while i < lines.len() && toks[i].is_empty() {
                    i += 1;
                }
                if i < lines.len() && lines[i].trim() == "{" {
                    i += 1;
                }
                // 音素块：token 流每 5 个一组，直到 pid 位置读到 "}"
                let mut j = i;
                let mut k = 0usize;
                loop {
                    let Some(pid_tok) = next_tok(&toks, &mut j, &mut k) else {
                        break;
                    };
                    if pid_tok == "}" {
                        break;
                    }
                    let _name = next_tok(&toks, &mut j, &mut k);
                    let Some(start_tok) = next_tok(&toks, &mut j, &mut k) else {
                        break;
                    };
                    let Some(end_tok) = next_tok(&toks, &mut j, &mut k) else {
                        break;
                    };
                    let _weight = next_tok(&toks, &mut j, &mut k);
                    let pid = pid_tok.parse::<u16>().unwrap_or(0);
                    let code = phoneme_code(pid).unwrap_or(0);
                    let start = start_tok.parse::<f32>().unwrap_or(0.0);
                    let end = end_tok.parse::<f32>().unwrap_or(0.0);
                    phonemes.push((code, start, end));
                }
                i = j + 1;
            }
            Section::Emphasis => {
                if toks[i].len() != 2 {
                    i += 1;
                    continue;
                }
                let (Ok(time), Ok(weight)) = (
                    toks[i][0].parse::<f32>(),
                    toks[i][1].parse::<f32>(),
                ) else {
                    i += 1;
                    continue;
                };
                let w = (weight * 32767.0).clamp(0.0, u16::MAX as f32) as u16;
                emphasis.push((time, w));
                i += 1;
            }
            Section::Options => {
                if toks[i].len() == 2 && toks[i][0] == "voice_duck" {
                    voice_duck = toks[i][1].parse::<i32>().map(|v| v != 0).unwrap_or(false);
                }
                i += 1;
            }
            _ => {
                i += 1;
            }
        }
    }
    // 即使 WORDS 为空（没有音素行）官方也写一个只有头尾的 6 字节空块
    encode_lip_sync(&phonemes, &emphasis, voice_duck)
}

fn encode_lip_sync(records: &[(u16, f32, f32)], emphasis: &[(f32, u16)], voice_duck: bool) -> Vec<u8> {
    let mut out = Vec::with_capacity(6 + records.len() * 10 + emphasis.len() * 6);
    out.push(1);
    out.extend_from_slice(&(records.len() as u16).to_le_bytes());
    for &(code, start, end) in records {
        out.extend_from_slice(&code.to_le_bytes());
        out.extend_from_slice(&start.to_le_bytes());
        out.extend_from_slice(&end.to_le_bytes());
    }
    out.extend_from_slice(&(emphasis.len() as u16).to_le_bytes());
    for &(time, weight) in emphasis {
        out.extend_from_slice(&time.to_le_bytes());
        out.extend_from_slice(&weight.to_le_bytes());
    }
    out.push(if voice_duck { 1 } else { 0 });
    out
}

/* ---------------- 解析已有 sound.cache（工具箱「分析」页） ---------------- */

/// 格式分布统计（按「格式 + 采样率」归并）
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SoundCacheFormatStat {
    pub label: String,
    pub count: usize,
}

/// 缓存里的一条音频记录（分析页列表用，口型明细走 [`entry_extra`] 按需取）
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SoundCacheEntry {
    pub index: usize,
    pub path: String,
    pub file_size: u32,
    pub flags: u32,
    pub format_label: String,
    pub sample_rate: u32,
    pub channels: u8,
    pub bits: u8,
    pub is_mp3: bool,
    pub has_extra: bool,
    pub data_offset: u32,
    pub data_size: u32,
    pub loop_start: i32,
    pub frames: u32,
    /// 秒；MP3（frames=0）或未知采样率时为 0
    pub duration: f32,
    pub extra_size: usize,
    pub phoneme_count: u16,
    pub emphasis_count: u16,
    pub voice_duck: bool,
    pub extra_valid: bool,
}

/// 整份 `sound.cache` 的解码结果
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SoundCacheAnalysis {
    pub cache_path: String,
    pub cache_size: u64,
    pub modified_ms: Option<u64>,
    /// 头部前 3 个 u32（正常为 2 / 3 / 0）
    pub header: Vec<u32>,
    pub entry_count: u32,
    pub wav_count: usize,
    pub mp3_count: usize,
    pub other_count: usize,
    pub extra_count: usize,
    pub total_phonemes: usize,
    pub total_emphasis: usize,
    pub total_duration: f32,
    pub extra_bytes: usize,
    pub formats: Vec<SoundCacheFormatStat>,
    pub entries: Vec<SoundCacheEntry>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SoundCachePhoneme {
    pub code: u16,
    pub ipa: String,
    pub start: f32,
    pub end: f32,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SoundCacheEmphasis {
    pub time: f32,
    pub weight: u16,
}

/// 单条记录的口型附加数据解码明细
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SoundCacheEntryExtra {
    pub index: usize,
    pub path: String,
    pub has_extra: bool,
    pub extra_size: usize,
    /// 原始 extra 字节的十六进制（空格分隔）
    pub extra_hex: String,
    pub phonemes: Vec<SoundCachePhoneme>,
    pub emphasis: Vec<SoundCacheEmphasis>,
    pub voice_duck: bool,
    pub valid: bool,
}

/// 单条音频对应的台词。`source`：`vdat` = WAV 内嵌原文，`script` = 语音脚本注释，
/// `none` = 两处都没有（纯音效 / 无人声）。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SoundCacheDialogue {
    pub text: String,
    pub source: String,
    pub script: Option<String>,
}

struct RawEntry<'a> {
    path: String,
    file_size: u32,
    flags: u32,
    has_extra: bool,
    data_offset: u32,
    data_size: u32,
    loop_start: i32,
    frames: u32,
    extra: &'a [u8],
}

fn parse_cache_header(data: &[u8]) -> Result<(Vec<u32>, u32), AppError> {
    if data.len() < 16 {
        return Err(AppError::parse("文件太小，不是有效的 sound.cache"));
    }
    let header = vec![le32(data, 0), le32(data, 4), le32(data, 8)];
    let count = le32(data, 12);
    if header[0] != 2 || header[1] != 3 {
        return Err(AppError::parse(format!(
            "无法识别的 sound.cache 头部：{} {} {}（期望 2 3 0）",
            header[0], header[1], header[2]
        )));
    }
    // 每条记录至少 path\0 + 25 字节字段 + 4 字节长度，防损坏文件把条目数读成天文数字
    if count as usize > data.len() / 16 {
        return Err(AppError::parse(format!(
            "条目数 {count} 与文件大小不符，缓存可能已损坏"
        )));
    }
    Ok((header, count))
}

fn read_raw_entry<'a>(
    data: &'a [u8],
    pos: &mut usize,
    index: usize,
) -> Result<RawEntry<'a>, AppError> {
    let start = *pos;
    let body = start + 4;
    if body > data.len() {
        return Err(AppError::parse(format!(
            "第 {} 条记录越界（文件可能被截断）",
            index + 1
        )));
    }
    let payload_len = le32(data, start) as usize;
    let end = body
        .checked_add(payload_len)
        .filter(|&e| e <= data.len())
        .ok_or_else(|| {
            AppError::parse(format!(
                "第 {} 条记录长度越界（文件可能被截断）",
                index + 1
            ))
        })?;
    let payload = &data[body..end];
    let nul = payload.iter().position(|&b| b == 0).ok_or_else(|| {
        AppError::parse(format!("第 {} 条记录路径缺少结束符", index + 1))
    })?;
    let path = String::from_utf8_lossy(&payload[..nul]).into_owned();
    let rest = &payload[nul + 1..];
    if rest.len() < 25 {
        return Err(AppError::parse(format!(
            "第 {} 条记录字段不完整（{path}）",
            index + 1
        )));
    }
    *pos = end;
    Ok(RawEntry {
        path,
        file_size: le32(rest, 0),
        flags: le32(rest, 4),
        has_extra: rest[8] != 0,
        data_offset: le32(rest, 9),
        data_size: le32(rest, 13),
        loop_start: le32(rest, 17) as i32,
        frames: le32(rest, 21),
        extra: &rest[25..],
    })
}

/// 解码 `format_flags`：返回（展示名、采样率、声道、位深、是否 MP3）
fn decode_format(flags: u32) -> (String, u32, u8, u8, bool) {
    let rate = flags >> 14;
    let code = flags & 0x3FFF;
    let (kind, channels, bits, is_mp3) = match code {
        FORMAT_PCM16_MONO => ("PCM 16-bit 单声道", 1u8, 16u8, false),
        FORMAT_PCM16_STEREO => ("PCM 16-bit 立体声", 2, 16, false),
        FORMAT_PCM8_MONO => ("PCM 8-bit 单声道", 1, 8, false),
        FORMAT_PCM8_STEREO => ("PCM 8-bit 立体声", 2, 8, false),
        FORMAT_MP3 => ("MP3", 0, 0, true),
        _ => return (format!("未知格式 (0x{code:04x})"), rate, 0, 0, false),
    };
    let rate_label = if rate == 0 {
        "未知采样率".to_string()
    } else {
        format!("{rate} Hz")
    };
    (format!("{kind} · {rate_label}"), rate, channels, bits, is_mp3)
}

struct DecodedExtra {
    phonemes: Vec<(u16, f32, f32)>,
    emphasis: Vec<(f32, u16)>,
    voice_duck: bool,
    valid: bool,
}

fn decode_extra(extra: &[u8]) -> DecodedExtra {
    let mut out = DecodedExtra {
        phonemes: Vec::new(),
        emphasis: Vec::new(),
        voice_duck: false,
        valid: false,
    };
    if extra.is_empty() {
        out.valid = true;
        return out;
    }
    if extra.len() < 6 {
        return out;
    }
    let nph = u16::from_le_bytes([extra[1], extra[2]]) as usize;
    let mut p = 3usize;
    let ph_end = match p.checked_add(nph * 10) {
        Some(v) if v + 2 <= extra.len() => v,
        _ => return out,
    };
    let mut phonemes = Vec::with_capacity(nph);
    for i in 0..nph {
        let at = p + i * 10;
        let code = u16::from_le_bytes([extra[at], extra[at + 1]]);
        let start = f32::from_le_bytes(extra[at + 2..at + 6].try_into().unwrap());
        let end = f32::from_le_bytes(extra[at + 6..at + 10].try_into().unwrap());
        phonemes.push((code, start, end));
    }
    p = ph_end;
    let nemph = u16::from_le_bytes([extra[p], extra[p + 1]]) as usize;
    p += 2;
    let em_end = match p.checked_add(nemph * 6) {
        Some(v) if v + 1 <= extra.len() => v,
        _ => return out,
    };
    let mut emphasis = Vec::with_capacity(nemph);
    for i in 0..nemph {
        let at = p + i * 6;
        let time = f32::from_le_bytes(extra[at..at + 4].try_into().unwrap());
        let weight = u16::from_le_bytes([extra[at + 4], extra[at + 5]]);
        emphasis.push((time, weight));
    }
    out.voice_duck = extra[em_end] != 0;
    out.phonemes = phonemes;
    out.emphasis = emphasis;
    out.valid = true;
    out
}

/// `sound.cache` 里的 IPA 码点 → 可读字符（与 [`phoneme_code`] 互逆）。
/// 从 [`PHONEME_TABLE`] 反查，0 是空音素，未知码点原样显示。
fn ipa_for_code(code: u16) -> String {
    if code == 0 {
        return "∅".to_string();
    }
    PHONEME_TABLE
        .iter()
        .find(|(_, c, _)| *c == code)
        .map(|(_, _, ipa)| ipa.to_string())
        .unwrap_or_else(|| format!("[0x{code:04x}]"))
}

fn cache_file_for_analysis(selected: &Path) -> AppResult<PathBuf> {
    if !selected.is_dir() {
        return Err(AppError::InvalidPath(format!(
            "不是有效目录：{}",
            selected.display()
        )));
    }
    let (_sound_dir, cache_path) = resolve_layout(selected);
    if !cache_path.is_file() {
        return Err(AppError::InvalidPath(format!(
            "找不到 sound.cache：{}",
            cache_path.display()
        )));
    }
    Ok(cache_path)
}

/// 读取并解码 `<sound_dir>/sound.cache`，返回整份缓存的详细分析。
pub fn analyze(selected: &Path) -> AppResult<SoundCacheAnalysis> {
    let cache_path = cache_file_for_analysis(selected)?;
    let data = fs::read(&cache_path)?;
    let modified_ms = fs::metadata(&cache_path)
        .ok()
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as u64);
    analyze_from_data(&data, cache_path.display().to_string(), modified_ms)
}

/// 解码 VPK 里的 `sound.cache` 条目（VPK 工具预览 `sound/sound.cache` 时跳转过来用）。
pub fn analyze_vpk(vpk_path: &Path, entry: &str) -> AppResult<SoundCacheAnalysis> {
    let archive = VpkArchive::open(vpk_path)?;
    let found = archive
        .find(entry)
        .ok_or_else(|| AppError::other(format!("包里没有这个文件：{entry}")))?;
    let data = archive.read_entry(found)?;
    let modified_ms = fs::metadata(vpk_path)
        .ok()
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as u64);
    let label = format!("{}!{}", vpk_path.display(), entry.replace('\\', "/"));
    analyze_from_data(&data, label, modified_ms)
}

fn analyze_from_data(
    data: &[u8],
    cache_path: String,
    modified_ms: Option<u64>,
) -> AppResult<SoundCacheAnalysis> {
    let (header, count) = parse_cache_header(data)?;

    let mut entries = Vec::with_capacity(count as usize);
    let mut formats: Vec<SoundCacheFormatStat> = Vec::new();
    let mut pos = 16usize;
    let mut wav_count = 0usize;
    let mut mp3_count = 0usize;
    let mut other_count = 0usize;
    let mut extra_count = 0usize;
    let mut total_phonemes = 0usize;
    let mut total_emphasis = 0usize;
    let mut total_duration = 0f32;
    let mut extra_bytes = 0usize;

    for index in 0..count as usize {
        let raw = read_raw_entry(data, &mut pos, index)?;
        let (label, rate, channels, bits, is_mp3) = decode_format(raw.flags);
        if let Some(stat) = formats.iter_mut().find(|s| s.label == label) {
            stat.count += 1;
        } else {
            formats.push(SoundCacheFormatStat {
                label: label.clone(),
                count: 1,
            });
        }
        let code = raw.flags & 0x3FFF;
        let is_pcm = matches!(
            code,
            FORMAT_PCM16_MONO | FORMAT_PCM16_STEREO | FORMAT_PCM8_MONO | FORMAT_PCM8_STEREO
        );
        if is_mp3 {
            mp3_count += 1;
        } else if is_pcm {
            wav_count += 1;
        } else {
            other_count += 1;
        }

        let duration = if rate > 0 && raw.frames > 0 {
            raw.frames as f32 / rate as f32
        } else {
            0.0
        };
        total_duration += duration;

        let decoded = decode_extra(raw.extra);
        if raw.has_extra {
            extra_count += 1;
        }
        extra_bytes += raw.extra.len();
        total_phonemes += decoded.phonemes.len();
        total_emphasis += decoded.emphasis.len();

        entries.push(SoundCacheEntry {
            index,
            path: raw.path,
            file_size: raw.file_size,
            flags: raw.flags,
            format_label: label,
            sample_rate: rate,
            channels,
            bits,
            is_mp3,
            has_extra: raw.has_extra,
            data_offset: raw.data_offset,
            data_size: raw.data_size,
            loop_start: raw.loop_start,
            frames: raw.frames,
            duration,
            extra_size: raw.extra.len(),
            phoneme_count: decoded.phonemes.len() as u16,
            emphasis_count: decoded.emphasis.len() as u16,
            voice_duck: decoded.voice_duck,
            extra_valid: decoded.valid,
        });
    }

    formats.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.label.cmp(&b.label)));

    Ok(SoundCacheAnalysis {
        cache_path,
        cache_size: data.len() as u64,
        modified_ms,
        header,
        entry_count: count,
        wav_count,
        mp3_count,
        other_count,
        extra_count,
        total_phonemes,
        total_emphasis,
        total_duration,
        extra_bytes,
        formats,
        entries,
    })
}

/// 解码 `sound.cache` 里指定序号条目的口型附加数据。
pub fn entry_extra(selected: &Path, index: usize) -> AppResult<SoundCacheEntryExtra> {
    let cache_path = cache_file_for_analysis(selected)?;
    let data = fs::read(&cache_path)?;
    entry_extra_from_data(&data, index)
}

/// 解码 VPK 里 `sound.cache` 指定序号条目的口型附加数据。
pub fn entry_extra_vpk(vpk_path: &Path, entry: &str, index: usize) -> AppResult<SoundCacheEntryExtra> {
    let archive = VpkArchive::open(vpk_path)?;
    let found = archive
        .find(entry)
        .ok_or_else(|| AppError::other(format!("包里没有这个文件：{entry}")))?;
    let data = archive.read_entry(found)?;
    entry_extra_from_data(&data, index)
}

fn entry_extra_from_data(data: &[u8], index: usize) -> AppResult<SoundCacheEntryExtra> {
    let (_header, count) = parse_cache_header(data)?;
    if index >= count as usize {
        return Err(AppError::parse(format!(
            "条目序号越界：{index}（共 {count} 条）"
        )));
    }
    let mut pos = 16usize;
    let mut found: Option<RawEntry<'_>> = None;
    for i in 0..=index {
        let raw = read_raw_entry(data, &mut pos, i)?;
        if i == index {
            found = Some(raw);
        }
    }
    let raw = found.ok_or_else(|| AppError::parse("没有找到对应条目"))?;
    let decoded = decode_extra(raw.extra);
    let phonemes = decoded
        .phonemes
        .iter()
        .map(|&(code, start, end)| SoundCachePhoneme {
            code,
            ipa: ipa_for_code(code),
            start,
            end,
        })
        .collect();
    let emphasis = decoded
        .emphasis
        .iter()
        .map(|&(time, weight)| SoundCacheEmphasis { time, weight })
        .collect();
    let extra_hex = raw
        .extra
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<Vec<_>>()
        .join(" ");
    Ok(SoundCacheEntryExtra {
        index,
        path: raw.path,
        has_extra: raw.has_extra,
        extra_size: raw.extra.len(),
        extra_hex,
        phonemes,
        emphasis,
        voice_duck: decoded.voice_duck,
        valid: decoded.valid,
    })
}

/// 一行注释是否是被 `//` 注释掉的 soundscript 配置，而不是台词。
/// 配置块的特征：结构符 `{` / `}`，或 `"key" "value"` 键值对
/// （如 `//"channel" "CHAN_STATIC"`）。这类块常被 `snippet_for` 连着 wave 行
/// 一起抓进来，必须整块排除，否则会把配置碎片当成台词显示。
fn looks_like_script_config(line: &str) -> bool {
    let t = line.trim();
    if t == "{" || t == "}" {
        return true;
    }
    if t.starts_with('"') {
        if let Some(rel) = t[1..].find('"') {
            let rest = t[rel + 2..].trim_start();
            if rest.starts_with('"') {
                return true; // "key" "value"
            }
        }
    }
    false
}

/// 取指定缓存条目的台词：先读 WAV 内嵌 VDAT 的 PLAINTEXT，缺失时退回
/// 原版 `scripts/game_sounds_*.txt` 里这条 WAV 上方的 `//` 注释。
pub fn dialogue(selected: &Path, index: usize) -> AppResult<SoundCacheDialogue> {
    let cache_path = cache_file_for_analysis(selected)?;
    let data = fs::read(&cache_path)?;
    let sound_dir = cache_path.parent().unwrap_or(selected);
    dialogue_from_data(&data, index, |rel| {
        fs::read(sound_dir.join(rel.replace('\\', "/"))).ok()
    })
}

/// 取 VPK 里 `sound.cache` 条目的台词：WAV 也从同一个 VPK 里读。
pub fn dialogue_vpk(vpk_path: &Path, entry: &str, index: usize) -> AppResult<SoundCacheDialogue> {
    let archive = VpkArchive::open(vpk_path)?;
    let found = archive
        .find(entry)
        .ok_or_else(|| AppError::other(format!("包里没有这个文件：{entry}")))?;
    let data = archive.read_entry(found)?;
    dialogue_from_data(&data, index, |rel| {
        let path = format!("sound/{}", rel.replace('\\', "/"));
        let e = archive.find(&path)?;
        archive.read_entry(e).ok()
    })
}

fn dialogue_from_data(
    data: &[u8],
    index: usize,
    read_wav: impl Fn(&str) -> Option<Vec<u8>>,
) -> AppResult<SoundCacheDialogue> {
    let empty = || SoundCacheDialogue {
        text: String::new(),
        source: "none".to_string(),
        script: None,
    };

    let (_header, count) = parse_cache_header(data)?;
    if index >= count as usize {
        return Err(AppError::parse(format!(
            "条目序号越界：{index}（共 {count} 条）"
        )));
    }

    let mut pos = 16usize;
    let mut cache_key = String::new();
    for i in 0..=index {
        let raw = read_raw_entry(data, &mut pos, i)?;
        if i == index {
            cache_key = raw.path.to_string();
        }
    }
    if cache_key.is_empty() {
        return Ok(empty());
    }

    // 1) WAV 里的 VDAT 原文最准，和游戏实际播的那句一一对应。
    if let Some(rel) = cache_key
        .strip_prefix("sound\\")
        .or_else(|| cache_key.strip_prefix("sound/"))
    {
        if let Some(bytes) = read_wav(rel) {
            if let Some(text) = wav_vdat(&bytes).and_then(|v| vdat_plaintext(&v)) {
                return Ok(SoundCacheDialogue {
                    text,
                    source: "vdat".to_string(),
                    script: None,
                });
            }
        }
    }

    // 2) 没有 VDAT（或是 MP3）时，去原版语音脚本里找引用这条 WAV 的注释。
    let key = crate::qc::normalize(&cache_key);
    let mut scripts = crate::vanilla::script_refs_all()
        .get(&key)
        .cloned()
        .unwrap_or_default();
    scripts.sort_by_key(|s| !s.to_ascii_lowercase().contains("game_sounds_"));
    for script in scripts {
        let Some(ctx) = crate::characters::ref_context(&key, &script) else {
            continue;
        };
        let Some(comment) = ctx.comment else {
            continue;
        };
        // 注释块里若混进了被注释掉的配置（条目名、{ }、"key" "value"），
        // 说明这段注释不是台词（常见于环境音效脚本），整段丢弃换下一个来源。
        if comment.lines().any(|l| {
            let s = l.trim().trim_start_matches("//").trim();
            looks_like_script_config(s)
        }) {
            continue;
        }
        let lines: Vec<String> = comment
            .lines()
            .map(|l| l.trim().trim_start_matches("//").trim().to_string())
            .filter(|l| !l.is_empty() && l.chars().any(|c| c.is_alphanumeric()))
            .collect();
        let text = lines.join("\n").trim().to_string();
        if !text.is_empty() {
            return Ok(SoundCacheDialogue {
                text,
                source: "script".to_string(),
                script: Some(ctx.script),
            });
        }
    }

    Ok(empty())
}

fn encode(entries: &[Entry]) -> Vec<u8> {
    let total: usize = entries
        .iter()
        .map(|e| 4 + e.path.len() + 1 + 25 + e.extra.len())
        .sum();
    let mut out = Vec::with_capacity(16 + total);
    out.extend_from_slice(&2u32.to_le_bytes());
    out.extend_from_slice(&3u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&(entries.len() as u32).to_le_bytes());

    for entry in entries {
        let payload_len = entry.path.len() + 1 + 25 + entry.extra.len();
        out.extend_from_slice(&(payload_len as u32).to_le_bytes());
        out.extend_from_slice(entry.path.as_bytes());
        out.push(0);
        out.extend_from_slice(&entry.meta.file_size.to_le_bytes());
        out.extend_from_slice(&entry.meta.flags.to_le_bytes());
        out.push(if entry.extra.is_empty() { 0 } else { 1 });
        out.extend_from_slice(&entry.meta.data_offset.to_le_bytes());
        out.extend_from_slice(&entry.meta.data_size.to_le_bytes());
        out.extend_from_slice(&entry.meta.loop_start.to_le_bytes());
        out.extend_from_slice(&entry.meta.frames.to_le_bytes());
        out.extend_from_slice(&entry.extra);
    }
    out
}

fn write_atomic(path: &Path, bytes: &[u8]) -> AppResult<()> {
    let tmp = path.with_extension("cache.tmp");
    fs::write(&tmp, bytes)?;
    if let Err(err) = fs::rename(&tmp, path) {
        // 极少数文件系统不允许 rename 覆盖已有文件：删旧再改名
        if path.exists() {
            let _ = fs::remove_file(path);
            fs::rename(&tmp, path)?;
        } else {
            let _ = fs::remove_file(&tmp);
            return Err(err.into());
        }
    }
    Ok(())
}

fn le16(b: &[u8], at: usize) -> u16 {
    b.get(at..at + 2)
        .map(|s| u16::from_le_bytes([s[0], s[1]]))
        .unwrap_or(0)
}

fn le32(b: &[u8], at: usize) -> u32 {
    b.get(at..at + 4)
        .map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn wav_bytes(channels: u16, rate: u32, bits: u16, frames: usize) -> Vec<u8> {
        let block = channels as usize * (bits as usize / 8);
        let data_len = frames * block;
        let mut out = Vec::new();
        out.extend_from_slice(b"RIFF");
        out.extend_from_slice(&(36 + data_len as u32).to_le_bytes());
        out.extend_from_slice(b"WAVE");
        out.extend_from_slice(b"fmt ");
        out.extend_from_slice(&16u32.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&channels.to_le_bytes());
        out.extend_from_slice(&rate.to_le_bytes());
        out.extend_from_slice(&(rate * block as u32).to_le_bytes());
        out.extend_from_slice(&(block as u16).to_le_bytes());
        out.extend_from_slice(&bits.to_le_bytes());
        out.extend_from_slice(b"data");
        out.extend_from_slice(&(data_len as u32).to_le_bytes());
        out.resize(out.len() + data_len, 0);
        out
    }

    fn temp_dir(tag: &str) -> PathBuf {
        let n = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("saferoom-soundcache-{tag}-{n}"));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn format_flags_match_official_cache() {
        let mono = parse_wav(&wav_bytes(1, 44100, 16, 100)).unwrap();
        assert_eq!(mono.flags, 0x2b11_14c1);
        assert_eq!(mono.frames, 100);

        let stereo = parse_wav(&wav_bytes(2, 44100, 16, 100)).unwrap();
        assert_eq!(stereo.flags, 0x2b11_1941);

        let mono8 = parse_wav(&wav_bytes(1, 22050, 8, 100)).unwrap();
        assert_eq!(mono8.flags, 0x1588_92a1);

        let stereo8 = parse_wav(&wav_bytes(2, 11025, 8, 100)).unwrap();
        assert_eq!(stereo8.flags, 0x0ac4_5521);
    }

    #[test]
    fn rebuild_writes_expected_header_and_entry() {
        let dir = temp_dir("basic");
        let sound = dir.join("sound");
        fs::create_dir_all(sound.join("ambient")).unwrap();
        fs::write(sound.join("ambient").join("beep.wav"), wav_bytes(1, 22050, 16, 64)).unwrap();

        let res = rebuild(&dir).unwrap();
        assert_eq!(res.entries, 1);
        assert_eq!(res.wav_files, 1);
        assert_eq!(res.cache_path, sound.join("sound.cache").display().to_string());

        let bytes = fs::read(&res.cache_path).unwrap();
        assert_eq!(le32(&bytes, 0), 2);
        assert_eq!(le32(&bytes, 4), 3);
        assert_eq!(le32(&bytes, 8), 0);
        assert_eq!(le32(&bytes, 12), 1);

        let len = le32(&bytes, 16) as usize;
        let payload = &bytes[20..20 + len];
        let nul = payload.iter().position(|&b| b == 0).unwrap();
        assert_eq!(&payload[..nul], b"sound\\ambient\\beep.wav");
        let tail = &payload[nul + 1..];
        assert_eq!(le32(tail, 4), 0x1588_94c1);
        assert_eq!(tail[8], 0);
        assert_eq!(le32(tail, 9), 44);
        assert_eq!(le32(tail, 13), 128);
        assert_eq!(le32(tail, 17), u32::MAX);
        assert_eq!(le32(tail, 21), 64);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn mp3_header_reads_rate_and_skips_id3() {
        let mut bytes = b"ID3\x03\x00\x00\x00\x00\x00\x00".to_vec();
        bytes.extend_from_slice(&[0xFF, 0xFB, 0x90, 0x00]);
        assert_eq!(mp3_header(&bytes), Some((44100, 2)));
    }

    #[test]
    fn only_wav_with_vdat_gets_extra() {
        let dir = temp_dir("novdat");
        let sound = dir.join("sound");
        let voice = sound.join("player").join("survivor").join("voice");
        fs::create_dir_all(&voice).unwrap();
        fs::write(voice.join("test01.wav"), wav_bytes(1, 22050, 16, 800)).unwrap();
        // 带 VDAT 的普通音效（非语音路径）同样会写口型数据，官方 bugreporter_failed.wav 即如此
        fs::create_dir_all(sound.join("ambient")).unwrap();
        let vdat = "VERSION 1.0\nWORDS\n{\nWORD hi 0.000 0.200\n{\n104 hh 0.000 0.064 1\n105 iy 0.064 0.200 1\n}\n}\n";
        fs::write(
            sound.join("ambient").join("beep.wav"),
            wav_with_vdat(vdat),
        )
        .unwrap();

        let res = rebuild(&dir).unwrap();
        assert_eq!(res.entries, 2);
        assert_eq!(res.generated_extras, 1);
        let bytes = fs::read(&res.cache_path).unwrap();
        let mut pos = 16usize;
        let mut seen = 0;
        while pos + 4 <= bytes.len() {
            let len = le32(&bytes, pos) as usize;
            pos += 4;
            let payload = &bytes[pos..pos + len];
            pos += len;
            let nul = payload.iter().position(|&b| b == 0).unwrap();
            let path = std::str::from_utf8(&payload[..nul]).unwrap();
            let tail = &payload[nul + 1..];
            if path.ends_with("test01.wav") {
                assert_eq!(tail[8], 0, "没有 VDAT 的语音不应写口型数据");
            } else {
                assert_eq!(tail[8], 1, "带 VDAT 的非语音 WAV 应写口型数据");
                seen += 1;
            }
        }
        assert_eq!(seen, 1);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn vdat_plaintext_keeps_dialogue_and_cp1252_punctuation() {
        let vdat = b"VERSION 1.0\r\nPLAINTEXT\r\n{\r\nTake it. Hell, I don\x92t need it\x85\r\n}\r\nWORDS\r\n{\r\n}\r\n";
        assert_eq!(
            vdat_plaintext(vdat).as_deref(),
            Some("Take it. Hell, I don’t need it…")
        );
        assert_eq!(vdat_plaintext(b"VERSION 1.0\nWORDS\n{\n}\n"), None);
    }

    #[test]
    fn script_comment_with_config_block_is_not_dialogue() {
        // 环境音效脚本里被 `//` 注释掉的整块配置，不能当成台词
        let config = "//\"train_wheels\"\n//{\n//\t\"channel\"\t\"CHAN_STATIC\"\n//\t\"volume\"\t\"1.000000\"\n//\t\"wave\"\t\t\"ambient/alarms/train_crossing_bell_loop1.wav\"\n//}";
        assert!(config
            .lines()
            .any(|l| looks_like_script_config(l.trim().trim_start_matches("//").trim())));
        // 真正的语音台词注释不含配置结构
        let dialogue_comment = "//Adrenaline shot here!\n//(Coach) Get up, get up!";
        assert!(!dialogue_comment
            .lines()
            .any(|l| looks_like_script_config(l.trim().trim_start_matches("//").trim())));
    }

    #[test]
    fn vdat_compiles_to_official_extra_bytes() {
        let vdat = "VERSION 1.0\nPLAINTEXT\n{\nHere, take this. \n}\nWORDS\n{\nWORD Here 0.144 0.448\n{\n104 hh 0.144 0.192 1\n618 ih 0.192 0.288 1\n633 r 0.288 0.556 1\n}\nWORD no 0.800 0.976\n{\n650 uh 1.228 1.551 1\n}\n}\nEMPHASIS\n{\n0.334000 0.650000\n0.932000 0.600000\n}\nOPTIONS\n{\nvoice_duck 0\n}\n";
        let extra = parse_vdat_extra(vdat);
        assert_eq!(extra[0], 1);
        assert_eq!(u16::from_le_bytes([extra[1], extra[2]]), 4);
        let rec = |i: usize| {
            let at = 3 + i * 10;
            (
                u16::from_le_bytes([extra[at], extra[at + 1]]),
                f32::from_le_bytes(extra[at + 2..at + 6].try_into().unwrap()),
                f32::from_le_bytes(extra[at + 6..at + 10].try_into().unwrap()),
            )
        };
        assert_eq!(rec(0).0, 0x68); // h
        assert_eq!(rec(1).0, 0x26a); // ɪ
        assert_eq!(rec(2).0, 0x279); // ɹ
        assert!((rec(2).1 - 0.288).abs() < 1e-5 && (rec(2).2 - 0.556).abs() < 1e-5);
        // pid=650 → ʊ
        assert_eq!(rec(3).0, 0x28a);
        assert!((rec(3).1 - 1.228).abs() < 1e-5 && (rec(3).2 - 1.551).abs() < 1e-5);

        let at = 3 + 4 * 10;
        assert_eq!(u16::from_le_bytes([extra[at], extra[at + 1]]), 2);
        let w0 = u16::from_le_bytes([extra[at + 6], extra[at + 7]]);
        assert_eq!(w0, (0.65f32 * 32767.0) as u16);
        assert_eq!(extra[extra.len() - 1], 0);
        assert_eq!(extra.len(), 6 + 4 * 10 + 2 * 6);
    }

    #[test]
    fn vdat_cp1252_text_and_empty_words_match_official() {
        // PLAINTEXT 含 cp1252 字节 0x85（…），按 UTF-8 有损解码后音素行仍应解析
        let vdat = b"VERSION 1.0\nPLAINTEXT\n{\nGet ready\x85\n}\nWORDS\n{\nWORD Get 0.000 0.160\n{\n103 g 0.000 0.080 1\n618 ih 0.080 0.144 1\n116 t 0.144 0.160 1\n}\n}\nEMPHASIS\n{\n}\nOPTIONS\n{\nvoice_duck 0\n}\n";
        let extra = parse_vdat_extra(&String::from_utf8_lossy(vdat));
        assert_eq!(u16::from_le_bytes([extra[1], extra[2]]), 3);
        assert_eq!(extra.len(), 6 + 3 * 10);

        // WORDS 为空的 VDAT：官方写 6 字节空块，末字节为 voice_duck
        let empty = "VERSION 1.0\nPLAINTEXT\n{\n(Grunts)\n}\nWORDS\n{\n}\nEMPHASIS\n{\n}\nOPTIONS\n{\nvoice_duck 0\n}\n";
        assert_eq!(parse_vdat_extra(empty), vec![1, 0, 0, 0, 0, 0]);
        let duck = "VERSION 1.0\nPLAINTEXT\n{\n\n}\nWORDS\n{\n}\nEMPHASIS\n{\n}\nCLOSECAPTION\n{\nenglish\n{\nPHRASE unicode 0  0.000 0.000\n}\n}\nOPTIONS\n{\nvoice_duck 1\n}\n";
        assert_eq!(parse_vdat_extra(duck), vec![1, 0, 0, 0, 0, 1]);
    }

    #[test]
    fn vdat_four_column_line_desyncs_like_official() {
        // dlc2/dlc3 官方 VDAT：`650  1.228 1.551 1` 只有 4 列，官方编译器按 token 流
        // 读 5 个 token 导致错位，结果与官方缓存逐字节一致
        let vdat = "VERSION 1.0\nPLAINTEXT\n{\nno, No, NO, NOOOOOOO!!!!!!!!! \n}\nWORDS\n{\nWORD no 0.800 0.976\n{\n110 n 0.050 0.277 1\n111 ow 0.277 0.520 1\n}\nWORD No 1.200 1.312\n{\n110 n 0.600 0.733 1\n111 ow 0.733 1.228 1\n650  1.228 1.551 1\n}\nWORD NO 1.856 2.320\n{\n}\nWORD NOOOOOOO 2.320 2.416\n{\n}\n}\nEMPHASIS\n{\n}\nOPTIONS\n{\nvoice_duck 0\n}\n";
        let expected: Vec<u8> = vec![
            0x01, 0x06, 0x00, 0x6e, 0x00, 0xcd, 0xcc, 0x4c, 0x3d, 0xf2, 0xd2, 0x8d, 0x3e, 0x6f, 0x00,
            0xf2, 0xd2, 0x8d, 0x3e, 0xb8, 0x1e, 0x05, 0x3f, 0x6e, 0x00, 0x9a, 0x99, 0x19, 0x3f, 0xe3,
            0xa5, 0x3b, 0x3f, 0x6f, 0x00, 0xe3, 0xa5, 0x3b, 0x3f, 0x1b, 0x2f, 0x9d, 0x3f, 0x8a, 0x02,
            0x2b, 0x87, 0xc6, 0x3f, 0x00, 0x00, 0x80, 0x3f, 0x00, 0x00, 0x68, 0x91, 0xed, 0x3f, 0xe1,
            0x7a, 0x14, 0x40, 0x00, 0x00, 0x00,
        ];
        assert_eq!(parse_vdat_extra(vdat), expected);
    }

    #[test]
    fn wav_odd_data_size_without_pad_uses_declared_size() {
        let mut bytes = wav_bytes(1, 22050, 16, 64);
        // 声明 129 字节（奇数），文件只放 128 字节且不补 pad 字节
        bytes[40..44].copy_from_slice(&129u32.to_le_bytes());
        let meta = parse_wav(&bytes).unwrap();
        assert_eq!(meta.data_size, 129);
        assert_eq!(meta.frames, 64);
        assert_eq!(meta.file_size, bytes.len() as u32);
    }

    #[test]
    fn cue_uses_sample_offset_for_loop_start() {
        let mut bytes = wav_bytes(1, 22050, 16, 64);
        // cue 块：count=1，name=877 / position=877 / 'data' / 0 / 0 / sampleOffset=0
        let mut cue = Vec::new();
        cue.extend_from_slice(&1u32.to_le_bytes());
        cue.extend_from_slice(&877u32.to_le_bytes());
        cue.extend_from_slice(&877u32.to_le_bytes());
        cue.extend_from_slice(b"data");
        cue.extend_from_slice(&0u32.to_le_bytes());
        cue.extend_from_slice(&0u32.to_le_bytes());
        cue.extend_from_slice(&0u32.to_le_bytes());
        let cue_body = bytes.len() + 8;
        bytes.extend_from_slice(b"cue ");
        bytes.extend_from_slice(&(cue.len() as u32).to_le_bytes());
        bytes.extend_from_slice(&cue);
        let riff = (bytes.len() - 8) as u32;
        bytes[4..8].copy_from_slice(&riff.to_le_bytes());
        let meta = parse_wav(&bytes).unwrap();
        assert_eq!(meta.loop_start, 0);

        // sampleOffset（cue 点偏移 +20）非 0 时取它
        let off = cue_body + 24;
        bytes[off..off + 4].copy_from_slice(&118u32.to_le_bytes());
        let meta = parse_wav(&bytes).unwrap();
        assert_eq!(meta.loop_start, 118);
    }

    fn wav_with_vdat(vdat: &str) -> Vec<u8> {
        let mut bytes = wav_bytes(1, 22050, 16, 64);
        let data = vdat.as_bytes();
        bytes.extend_from_slice(b"VDAT");
        bytes.extend_from_slice(&(data.len() as u32).to_le_bytes());
        bytes.extend_from_slice(data);
        if data.len() % 2 == 1 {
            bytes.push(0);
        }
        let riff = (bytes.len() - 8) as u32;
        bytes[4..8].copy_from_slice(&riff.to_le_bytes());
        bytes
    }

    #[test]
    fn rebuild_prefers_embedded_vdat_for_voice() {
        let dir = temp_dir("vdat");
        let sound = dir.join("sound");
        let voice = sound.join("player").join("survivor").join("voice");
        fs::create_dir_all(&voice).unwrap();
        let vdat = "VERSION 1.0\nWORDS\n{\nWORD hi 0.000 0.200\n{\n104 hh 0.000 0.064 1\n105 iy 0.064 0.200 1\n}\n}\nEMPHASIS\n{\n0.100000 0.500000\n}\nOPTIONS\n{\nvoice_duck 0\n}\n";
        fs::write(voice.join("hi01.wav"), wav_with_vdat(vdat)).unwrap();

        let res = rebuild(&dir).unwrap();
        assert_eq!(res.generated_extras, 1);
        let bytes = fs::read(&res.cache_path).unwrap();
        let len = le32(&bytes, 16) as usize;
        let payload = &bytes[20..20 + len];
        let nul = payload.iter().position(|&b| b == 0).unwrap();
        let tail = &payload[nul + 1..];
        assert_eq!(tail[8], 1);
        assert_eq!(&tail[25..], parse_vdat_extra(vdat).as_slice());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn rebuild_ignores_existing_cache_and_reads_vdat_only() {
        let dir = temp_dir("nocache");
        let sound = dir.join("sound");
        let voice = sound.join("player").join("survivor").join("voice");
        fs::create_dir_all(&voice).unwrap();
        let vdat_a = "VERSION 1.0\nWORDS\n{\nWORD hi 0.000 0.200\n{\n104 hh 0.000 0.064 1\n105 iy 0.064 0.200 1\n}\n}\n";
        let vdat_b = vdat_a.replace("104 hh", "105 iy");
        assert_eq!(vdat_a.len(), vdat_b.len());

        fs::write(voice.join("hi01.wav"), wav_with_vdat(vdat_a)).unwrap();
        let first = rebuild(&dir).unwrap();
        assert_eq!(first.generated_extras, 1);
        let bytes_a = fs::read(&first.cache_path).unwrap();

        // 原地改成另一份同长度 VDAT：重建必须重新解析 WAV，而不是沿用旧缓存里的 extra
        fs::write(voice.join("hi01.wav"), wav_with_vdat(&vdat_b)).unwrap();
        let second = rebuild(&dir).unwrap();
        assert_eq!(second.generated_extras, 1);
        let bytes_b = fs::read(&second.cache_path).unwrap();
        assert_ne!(bytes_a, bytes_b);
        let len = le32(&bytes_b, 16) as usize;
        let payload = &bytes_b[20..20 + len];
        let nul = payload.iter().position(|&b| b == 0).unwrap();
        let tail = &payload[nul + 1..];
        assert_eq!(tail[8], 1);
        assert_eq!(&tail[25..], parse_vdat_extra(&vdat_b).as_slice());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn analyze_decodes_cache_and_entry_extra() {
        let dir = temp_dir("analyze");
        let sound = dir.join("sound");
        let voice = sound.join("player").join("survivor").join("voice");
        fs::create_dir_all(&voice).unwrap();
        let vdat = "VERSION 1.0\nWORDS\n{\nWORD hi 0.000 0.200\n{\n104 hh 0.000 0.064 1\n105 iy 0.064 0.200 1\n}\n}\nEMPHASIS\n{\n0.100000 0.500000\n}\nOPTIONS\n{\nvoice_duck 0\n}\n";
        fs::write(voice.join("hi01.wav"), wav_with_vdat(vdat)).unwrap();
        fs::create_dir_all(sound.join("ambient")).unwrap();
        fs::write(
            sound.join("ambient").join("beep.wav"),
            wav_bytes(1, 22050, 16, 64),
        )
        .unwrap();
        rebuild(&dir).unwrap();

        let report = analyze(&dir).unwrap();
        assert_eq!(report.header, vec![2, 3, 0]);
        assert_eq!(report.entry_count, 2);
        assert_eq!(report.entries.len(), 2);
        assert_eq!(report.wav_count, 2);
        assert_eq!(report.mp3_count, 0);
        assert_eq!(report.extra_count, 1);
        assert_eq!(report.total_phonemes, 2);
        assert_eq!(report.total_emphasis, 1);
        assert_eq!(report.formats.iter().map(|f| f.count).sum::<usize>(), 2);
        // 路径升序：ambient 在 player 前
        assert_eq!(report.entries[0].path, "sound\\ambient\\beep.wav");
        assert_eq!(report.entries[0].phoneme_count, 0);
        assert!(!report.entries[0].has_extra);
        assert_eq!(
            report.entries[1].path,
            "sound\\player\\survivor\\voice\\hi01.wav"
        );
        assert_eq!(report.entries[1].phoneme_count, 2);
        assert_eq!(report.entries[1].emphasis_count, 1);
        assert!(report.entries[1].has_extra);
        assert_eq!(report.entries[1].frames, 64);
        assert!((report.entries[1].duration - 64.0 / 22050.0).abs() < 1e-4);

        let extra = entry_extra(&dir, 1).unwrap();
        assert!(extra.valid);
        assert_eq!(extra.phonemes.len(), 2);
        assert_eq!(extra.phonemes[0].ipa, "h");
        assert_eq!(extra.phonemes[1].ipa, "i");
        assert!((extra.phonemes[0].start - 0.0).abs() < 1e-5);
        assert_eq!(extra.emphasis.len(), 1);
        assert_eq!(extra.emphasis[0].weight, (0.5f32 * 32767.0) as u16);
        assert!(!extra.voice_duck);
        assert!(!extra.extra_hex.is_empty());
        assert!(entry_extra(&dir, 2).is_err());

        // 没有 sound.cache 的目录给出明确报错
        let empty = temp_dir("nocache-analyze");
        assert!(analyze(&empty).is_err());
        let _ = fs::remove_dir_all(&empty);
        let _ = fs::remove_dir_all(&dir);
    }
}
