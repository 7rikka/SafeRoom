//! 音效缓存工具：按目录里的 wav / mp3 重建 L4D2 的 `sound.cache`，或解码查看已有缓存。
//!
//! 文件格式（L4D2 / Source 2007，全部小端）：
//!
//! ```text
//! header:
//!   u32 2 / u32 3 / u32 0 / u32 entry_count
//! entry:
//!   u32 payload_len
//!   payload:
//!     path\0
//!     u32 file_size
//!     u32 format_flags            // (sample_rate << 14) | format_code
//!     u8  has_extra               // 0 = 无；1 = 后面跟口型附加块
//!     u32 data_offset
//!     u32 data_size
//!     i32 loop_start              // -1 = 不循环
//!     u32 sample_frames
//!     [extra bytes]
//! ```
//!
//! `format_code`：16-bit mono = 0x14c1、16-bit stereo = 0x1941、8-bit mono = 0x12a1、
//! 8-bit stereo = 0x1521、MP3 = 0x0002。

use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

const FORMAT_MP3: u32 = 0x0002;
const FORMAT_PCM16_MONO: u32 = 0x14c1;
const FORMAT_PCM16_STEREO: u32 = 0x1941;
const FORMAT_PCM8_MONO: u32 = 0x12a1;
const FORMAT_PCM8_STEREO: u32 = 0x1521;

pub struct Skip {
    pub path: String,
    pub reason: String,
}

#[allow(dead_code)]  // 数据模型字段，保留以兼容外部数据/解析结果
pub struct RebuildResult {
    pub selected_dir: String,
    pub sound_dir: String,
    pub cache_path: String,
    pub wav_files: usize,
    pub mp3_files: usize,
    pub entries: usize,
    pub bytes: usize,
    pub generated_extras: usize,
    pub skipped: Vec<Skip>,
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

pub struct FormatStat {
    pub label: String,
    pub count: usize,
}

#[allow(dead_code)]  // 数据模型字段，保留以兼容外部数据/解析结果
pub struct CacheEntry {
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
    pub duration: f32,
    pub extra_size: usize,
    pub phoneme_count: u16,
    pub emphasis_count: u16,
    pub voice_duck: bool,
    pub extra_valid: bool,
    pub extra: Vec<u8>,
}

#[allow(dead_code)]  // 数据模型字段，保留以兼容外部数据/解析结果
pub struct Analysis {
    pub cache_path: String,
    pub cache_size: u64,
    pub modified_ms: Option<u64>,
    pub header: [u32; 3],
    pub entry_count: u32,
    pub wav_count: usize,
    pub mp3_count: usize,
    pub other_count: usize,
    pub extra_count: usize,
    pub total_phonemes: usize,
    pub total_emphasis: usize,
    pub total_duration: f32,
    pub extra_bytes: usize,
    pub formats: Vec<FormatStat>,
    pub entries: Vec<CacheEntry>,
}

pub struct Phoneme {
    pub code: u16,
    pub ipa: String,
    pub start: f32,
    pub end: f32,
}

pub struct Emphasis {
    pub time: f32,
    pub weight: u16,
}

#[allow(dead_code)]  // 数据模型字段，保留以兼容外部数据/解析结果
pub struct EntryExtra {
    pub has_extra: bool,
    pub extra_size: usize,
    pub extra_hex: String,
    pub phonemes: Vec<Phoneme>,
    pub emphasis: Vec<Emphasis>,
    pub voice_duck: bool,
    pub valid: bool,
}

/// 扫描目录并写入 `<sound_dir>/sound.cache`。
pub fn rebuild(selected: &Path) -> Result<RebuildResult, String> {
    if !selected.is_dir() {
        return Err(format!("不是有效目录：{}", selected.display()));
    }
    let (sound_dir, cache_path) = resolve_layout(selected);

    let mut files = Vec::new();
    collect_audio(&sound_dir, &mut files)?;
    if files.is_empty() {
        return Err(format!(
            "{} 里没有找到 .wav 或 .mp3 文件",
            sound_dir.display()
        ));
    }

    let mut entries = Vec::new();
    let mut skipped = Vec::new();
    let mut wav_files = 0usize;
    let mut mp3_files = 0usize;
    let mut generated_extras = 0usize;

    for file in &files {
        let cache_key = match cache_path_for(&sound_dir, file) {
            Ok(p) => p,
            Err(reason) => {
                skipped.push(Skip {
                    path: file.display().to_string(),
                    reason,
                });
                continue;
            }
        };
        let data = match fs::read(file) {
            Ok(d) => d,
            Err(err) => {
                skipped.push(Skip {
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
                skipped.push(Skip {
                    path: cache_key,
                    reason,
                });
                continue;
            }
        };
        let mut extra = Vec::new();
        if !is_mp3 {
            if let Some(gen) = wav_vdat(&data).map(|v| parse_vdat_extra(&String::from_utf8_lossy(&v))) {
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

    if entries.is_empty() {
        return Err("目录里没有可用的音频文件（目前支持 8/16-bit PCM WAV 与 MP3）".into());
    }

    entries.sort_by(|a, b| a.path.cmp(&b.path));
    let bytes = encode(&entries);
    write_atomic(&cache_path, &bytes)?;

    Ok(RebuildResult {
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

fn collect_audio(dir: &Path, out: &mut Vec<PathBuf>) -> Result<(), String> {
    let mut stack = vec![dir.to_path_buf()];
    while let Some(cur) = stack.pop() {
        let rd = fs::read_dir(&cur).map_err(|e| format!("读不了目录 {}：{e}", cur.display()))?;
        for entry in rd.flatten() {
            let Ok(ft) = entry.file_type() else { continue };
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
            let loops = le32(bytes, body + 28);
            if loops > 0 {
                smpl_loop = Some(le32(bytes, body + 44) as i32);
            }
        } else if id == b"cue " && len >= 28 {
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
        return Err(format!("不支持的 WAV 格式（{channels} 声道 / {bits}-bit）"));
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
            3 => base,
            2 => base / 2,
            0 => base / 4,
            _ => continue,
        };
        let mode = (bytes[i + 3] >> 6) & 0x03;
        let channels = if mode == 3 { 1 } else { 2 };
        return Some((rate, channels));
    }
    None
}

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

/// (VDAT 数字 ID, sound.cache 里的 IPA 码点, 可读字符)
const PHONEME_TABLE: &[(u16, u16, char)] = &[
    (95, 0x5f, '_'),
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

fn phoneme_code(pid: u16) -> Option<u16> {
    PHONEME_TABLE
        .iter()
        .find(|(p, _, _)| *p == pid)
        .map(|(_, code, _)| *code)
}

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

/// 把 WAV 里的 `VDAT` 文本编译成 `sound.cache` 的二进制口型附加块。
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
                i += 1;
                while i < lines.len() && toks[i].is_empty() {
                    i += 1;
                }
                if i < lines.len() && lines[i].trim() == "{" {
                    i += 1;
                }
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
                let (Ok(time), Ok(weight)) = (toks[i][0].parse::<f32>(), toks[i][1].parse::<f32>())
                else {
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

fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let tmp = path.with_extension("cache.tmp");
    fs::write(&tmp, bytes).map_err(|e| format!("写不了临时文件 {}：{e}", tmp.display()))?;
    if let Err(err) = fs::rename(&tmp, path) {
        if path.exists() {
            let _ = fs::remove_file(path);
            fs::rename(&tmp, path).map_err(|e| format!("写入失败：{e}"))?;
        } else {
            let _ = fs::remove_file(&tmp);
            return Err(format!("写入失败：{err}"));
        }
    }
    Ok(())
}

/* ---------------- 解析已有 sound.cache ---------------- */

pub fn cache_file_for(selected: &Path) -> Result<PathBuf, String> {
    if !selected.is_dir() {
        return Err(format!("不是有效目录：{}", selected.display()));
    }
    let sub = selected.join("sound");
    let p = if sub.is_dir() {
        sub.join("sound.cache")
    } else {
        selected.join("sound.cache")
    };
    if p.is_file() {
        Ok(p)
    } else {
        Err(format!("找不到 sound.cache：{}", p.display()))
    }
}

pub fn analyze(selected: &Path) -> Result<Analysis, String> {
    let path = cache_file_for(selected)?;
    let data = fs::read(&path).map_err(|e| format!("读不了 sound.cache：{e}"))?;
    let modified_ms = fs::metadata(&path)
        .ok()
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as u64);
    analyze_from_data(&data, path.display().to_string(), modified_ms)
}

pub fn analyze_from_data(
    data: &[u8],
    cache_path: String,
    modified_ms: Option<u64>,
) -> Result<Analysis, String> {
    if data.len() < 16 {
        return Err("文件太小，不是有效的 sound.cache".into());
    }
    let header = [le32(data, 0), le32(data, 4), le32(data, 8)];
    let count = le32(data, 12);
    if header[0] != 2 || header[1] != 3 {
        return Err(format!(
            "无法识别的 sound.cache 头部：{} {} {}（期望 2 3 0）",
            header[0], header[1], header[2]
        ));
    }
    if count as usize > data.len() / 16 {
        return Err(format!("条目数 {count} 与文件大小不符，缓存可能已损坏"));
    }

    let mut entries = Vec::with_capacity(count as usize);
    let mut formats: Vec<FormatStat> = Vec::new();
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
            formats.push(FormatStat {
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

        entries.push(CacheEntry {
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
            extra: raw.extra.to_vec(),
        });
    }
    formats.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.label.cmp(&b.label)));

    Ok(Analysis {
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

fn read_raw_entry<'a>(data: &'a [u8], pos: &mut usize, index: usize) -> Result<RawEntry<'a>, String> {
    let start = *pos;
    let body = start + 4;
    if body > data.len() {
        return Err(format!("第 {} 条记录越界（文件可能被截断）", index + 1));
    }
    let payload_len = le32(data, start) as usize;
    let end = body
        .checked_add(payload_len)
        .filter(|&e| e <= data.len())
        .ok_or_else(|| format!("第 {} 条记录长度越界（文件可能被截断）", index + 1))?;
    let payload = &data[body..end];
    let nul = payload
        .iter()
        .position(|&b| b == 0)
        .ok_or_else(|| format!("第 {} 条记录路径缺少结束符", index + 1))?;
    let path = String::from_utf8_lossy(&payload[..nul]).into_owned();
    let rest = &payload[nul + 1..];
    if rest.len() < 25 {
        return Err(format!("第 {} 条记录字段不完整（{path}）", index + 1));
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

pub fn entry_extra(e: &CacheEntry) -> EntryExtra {
    let decoded = decode_extra(&e.extra);
    let mut hex = String::new();
    for (i, b) in e.extra.iter().enumerate() {
        if i > 0 {
            hex.push(' ');
        }
        hex.push_str(&format!("{b:02x}"));
    }
    EntryExtra {
        has_extra: e.has_extra,
        extra_size: e.extra.len(),
        extra_hex: hex,
        phonemes: decoded
            .phonemes
            .into_iter()
            .map(|(code, start, end)| Phoneme {
                code,
                ipa: ipa_for_code(code),
                start,
                end,
            })
            .collect(),
        emphasis: decoded
            .emphasis
            .into_iter()
            .map(|(time, weight)| Emphasis { time, weight })
            .collect(),
        voice_duck: decoded.voice_duck,
        valid: decoded.valid,
    }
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
