//! WAV 探测：从文件字节里读出「这段音频是什么、有多响」。
//!
//! 只服务预览面板，不是完整解码器：读 `fmt ` / `data` 两块拿格式与时长，
//! 再按位深把 PCM 扫一遍，算峰值、RMS、满幅样本数和首尾静音。
//!
//! 为什么值得看这些：包里的 wav 常常是作者从素材库整段拖进来的，3.5 秒里
//! 只有 0.3 秒有声、峰值顶在 0 dBFS、还是立体声（源引擎按 2D 播，不做定位）。
//! 光看「604 KB」看不出这些问题，看波形数字一眼就明白。

use serde::Serialize;

/// -50 dBFS：低于这个电平当作静音。人耳在这个电平以下基本听不出内容，
/// 用来划「有效声音」的边界足够。
const SILENCE: f64 = 0.003_162_277_660_168_379_5;
/// 满幅判定：i16 的 32767 归一化是 0.99997，取 0.9999 能同时抓住 +32767 和 -32768。
const CLIP: f64 = 0.9999;

/// 音频条目在预览面板里多出来的那几句。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WavInfo {
    /// `fmt ` 的 `wFormatTag`：1 = PCM，3 = IEEE 浮点，0xFFFE = 扩展（子格式看位数）
    pub format_tag: u16,
    pub channels: u16,
    pub sample_rate: u32,
    pub bits_per_sample: u16,
    /// 每秒字节数，乘 8 就是码率
    pub byte_rate: u32,
    pub duration_ms: u32,
    /// 满幅归一化后的峰值电平；整段数字静音时为 `None`
    pub peak_dbfs: Option<f32>,
    /// 平均响度（RMS）；整段数字静音时为 `None`
    pub rms_dbfs: Option<f32>,
    /// 顶到满幅的样本个数（削顶是压限留下的，放进游戏只会更炸）
    pub clipped: u32,
    /// 开头连续静音；整段都没声时等于时长
    pub leading_silence_ms: u32,
    /// 结尾连续静音；整段都没声时为 0
    pub tail_silence_ms: u32,
}

/// 认出 RIFF/WAVE 就读一遍，其余格式（mp3 / ogg / flac）返回 `None`。
pub fn probe(bytes: &[u8]) -> Option<WavInfo> {
    if bytes.len() < 44 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return None;
    }

    let mut fmt: Option<Fmt> = None;
    let mut data: Option<(usize, usize)> = None;
    let mut pos = 12;
    while pos + 8 <= bytes.len() {
        let id = &bytes[pos..pos + 4];
        let size = le32(bytes, pos + 4) as usize;
        let body = pos + 8;
        // 流式写出的 wav 会把 data 长度写成 0 或 0xFFFFFFFF，一律按实际剩余字节算
        let avail = bytes.len().saturating_sub(body);
        let len = size.min(avail);
        if id == b"fmt " && len >= 16 {
            fmt = Some(Fmt {
                tag: le16(bytes, body),
                channels: le16(bytes, body + 2),
                sample_rate: le32(bytes, body + 4),
                byte_rate: le32(bytes, body + 8),
                block_align: le16(bytes, body + 12),
                bits: le16(bytes, body + 14),
            });
        } else if id == b"data" && data.is_none() {
            data = Some((body, len));
        }
        pos = body + size + (size & 1);
    }

    let fmt = fmt?;
    let (start, len) = data?;
    if fmt.channels == 0 || fmt.sample_rate == 0 || fmt.block_align == 0 {
        return None;
    }

    let bps = (fmt.bits / 8) as usize;
    let block = fmt.block_align as usize;
    if bps == 0 || block < bps * fmt.channels as usize {
        return None;
    }
    let frames = (len / block) as u32;
    let duration_ms = frames as u64 * 1000 / fmt.sample_rate as u64;

    let scanned = scan_pcm(&bytes[start..start + len], block, bps, fmt.tag, fmt.bits);

    Some(WavInfo {
        format_tag: fmt.tag,
        channels: fmt.channels,
        sample_rate: fmt.sample_rate,
        bits_per_sample: fmt.bits,
        byte_rate: fmt.byte_rate,
        duration_ms: duration_ms as u32,
        peak_dbfs: scanned.as_ref().and_then(|s| db(s.peak)),
        rms_dbfs: scanned.as_ref().and_then(|s| {
            let n = s.n.max(1) as f64;
            db((s.sumsq / n).sqrt())
        }),
        clipped: scanned.as_ref().map(|s| s.clipped).unwrap_or(0),
        leading_silence_ms: match &scanned {
            Some(s) => ms(s.lead.unwrap_or(frames), fmt.sample_rate),
            None => 0,
        },
        tail_silence_ms: match &scanned {
            // 整段没有声音：开头静音已经包含全长，尾部不再重复报
            Some(s) => match s.lead {
                Some(_) => ms(frames.saturating_sub(1 + s.last), fmt.sample_rate),
                None => 0,
            },
            None => 0,
        },
    })
}

struct Fmt {
    tag: u16,
    channels: u16,
    sample_rate: u32,
    byte_rate: u32,
    block_align: u16,
    bits: u16,
}

struct Scanned {
    peak: f64,
    sumsq: f64,
    n: u64,
    clipped: u32,
    /// 第一个有声的帧号；整段没声是 `None`
    lead: Option<u32>,
    /// 最后一个有声的帧号（没有声音时无意义）
    last: u32,
}

/// 扫一遍 PCM。认不出的位深 / 编码（ADPCM、wav 里封的 mp3）返回 `None`：
/// 那时候只有头部信息可信，硬算出来的电平是噪声。
fn scan_pcm(data: &[u8], block: usize, bps: usize, tag: u16, bits: u16) -> Option<Scanned> {
    // 0xFFFE 是 WAVE_FORMAT_EXTENSIBLE，子格式实际写在扩展块里；
    // 按位数当整数 PCM 处理，L4D2 的音效都是这个情况
    let int_pcm = tag == 1 || tag == 0xFFFE;
    match (int_pcm, tag == 3, bits) {
        (true, _, 8) => Some(scan(data, block, bps, |b| (b[0] as f64 - 128.0) / 128.0)),
        (true, _, 16) => Some(scan(data, block, bps, |b| {
            i16::from_le_bytes([b[0], b[1]]) as f64 / 32768.0
        })),
        (true, _, 24) => Some(scan(data, block, bps, |b| {
            let mut v = (b[2] as i32) << 16 | (b[1] as i32) << 8 | b[0] as i32;
            if v & 0x80_0000 != 0 {
                v -= 0x100_0000;
            }
            v as f64 / 8_388_608.0
        })),
        (true, _, 32) => Some(scan(data, block, bps, |b| {
            i32::from_le_bytes([b[0], b[1], b[2], b[3]]) as f64 / 2_147_483_648.0
        })),
        (_, true, 32) => Some(scan(data, block, bps, |b| {
            f32::from_le_bytes([b[0], b[1], b[2], b[3]]) as f64
        })),
        _ => None,
    }
}

fn scan<F>(data: &[u8], block: usize, bps: usize, conv: F) -> Scanned
where
    F: Fn(&[u8]) -> f64,
{
    let mut s = Scanned {
        peak: 0.0,
        sumsq: 0.0,
        n: 0,
        clipped: 0,
        lead: None,
        last: 0,
    };
    for (i, frame) in data.chunks_exact(block).enumerate() {
        let mut fmax = 0.0f64;
        for smp in frame.chunks_exact(bps) {
            let v = conv(smp);
            let a = v.abs();
            if a > fmax {
                fmax = a;
            }
            s.sumsq += v * v;
            s.n += 1;
            if a >= CLIP {
                s.clipped += 1;
            }
        }
        if fmax > s.peak {
            s.peak = fmax;
        }
        if fmax >= SILENCE {
            if s.lead.is_none() {
                s.lead = Some(i as u32);
            }
            s.last = i as u32;
        }
    }
    s
}

fn ms(frames: u32, sample_rate: u32) -> u32 {
    (frames as u64 * 1000 / sample_rate as u64) as u32
}

fn db(v: f64) -> Option<f32> {
    if v <= 0.0 {
        None
    } else {
        Some((20.0 * v.log10()) as f32)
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

#[cfg(test)]
mod tests {
    use super::*;

    /// 拼一个 16 位 PCM wav：`samples` 是交错的声道样本
    fn wav(channels: u16, rate: u32, samples: &[i16]) -> Vec<u8> {
        let data: Vec<u8> = samples.iter().flat_map(|s| s.to_le_bytes()).collect();
        let block = channels * 2;
        let mut v = Vec::new();
        v.extend_from_slice(b"RIFF");
        v.extend_from_slice(&(36 + data.len() as u32).to_le_bytes());
        v.extend_from_slice(b"WAVEfmt ");
        v.extend_from_slice(&16u32.to_le_bytes());
        v.extend_from_slice(&1u16.to_le_bytes());
        v.extend_from_slice(&channels.to_le_bytes());
        v.extend_from_slice(&rate.to_le_bytes());
        v.extend_from_slice(&(rate * block as u32).to_le_bytes());
        v.extend_from_slice(&block.to_le_bytes());
        v.extend_from_slice(&16u16.to_le_bytes());
        v.extend_from_slice(b"data");
        v.extend_from_slice(&(data.len() as u32).to_le_bytes());
        v.extend_from_slice(&data);
        v
    }

    #[test]
    fn reads_format_and_duration() {
        // 44.1k 立体声，882 帧 = 20 ms
        let samples: Vec<i16> = (0..882).flat_map(|_| [100, -100]).collect();
        let info = probe(&wav(2, 44_100, &samples)).expect("要认出 wav");
        assert_eq!(info.channels, 2);
        assert_eq!(info.sample_rate, 44_100);
        assert_eq!(info.bits_per_sample, 16);
        assert_eq!(info.format_tag, 1);
        assert_eq!(info.duration_ms, 20);
        assert_eq!(info.byte_rate, 44_100 * 4);
    }

    #[test]
    fn measures_peak_rms_and_clipping() {
        // 前半段静音、后半段满幅：峰值 0 dBFS，且每个满幅样本都算削顶
        let mut samples = vec![0i16; 100 * 2];
        samples.extend((0..100).flat_map(|_| [32767i16, -32768]));
        let info = probe(&wav(2, 44_100, &samples)).expect("要认出 wav");
        assert_eq!(info.peak_dbfs.map(|d| d.round()), Some(0.0));
        assert_eq!(info.clipped, 200, "100 帧 × 2 声道");
        assert_eq!(info.leading_silence_ms, 2, "5 ms 的一半");
        assert_eq!(info.tail_silence_ms, 0);
        let rms = info.rms_dbfs.expect("要有 RMS");
        assert!(rms < -2.0 && rms > -4.0, "RMS 应该在 -3 dB 附近：{rms}");
    }

    #[test]
    fn measures_tail_silence() {
        // 10 帧有声 + 90 帧静音 = 100 帧
        let mut samples: Vec<i16> = (0..10).flat_map(|_| [8000i16, 8000]).collect();
        samples.extend(std::iter::repeat(0i16).take(90 * 2));
        let info = probe(&wav(2, 44_100, &samples)).expect("要认出 wav");
        assert_eq!(info.leading_silence_ms, 0);
        let dur = info.duration_ms;
        assert!(info.tail_silence_ms >= dur - 1, "尾静音要覆盖后面 90%：{info:?}");
    }

    #[test]
    fn silent_file_reports_full_leading_silence() {
        let info = probe(&wav(1, 8_000, &[0i16; 800])).expect("要认出 wav");
        assert_eq!(info.peak_dbfs, None, "数字静音没有峰值");
        assert_eq!(info.leading_silence_ms, 100);
        assert_eq!(info.tail_silence_ms, 0, "全长静音不重复报尾部");
    }

    #[test]
    fn rejects_non_wav_and_unknown_codec() {
        assert!(probe(b"ID3\x03\x00\x00\x00not a riff file at all, really").is_none());
        assert!(probe(&[]).is_none());

        // ADPCM 只给头部信息，不硬算电平
        let mut v = wav(1, 8_000, &[0i16; 100]);
        let at = 20; // fmt 块里 wFormatTag 的位置
        v[at..at + 2].copy_from_slice(&2u16.to_le_bytes());
        let info = probe(&v).expect("头还在，得认出来");
        assert_eq!(info.format_tag, 2);
        assert_eq!(info.peak_dbfs, None, "ADPCM 不算电平");
        assert_eq!(info.duration_ms, 12, "100 帧 @ 8 kHz");
    }

    #[test]
    fn eight_bit_is_unsigned() {
        // 8 位 PCM：128 是零点，255 是正满幅
        let mut v = Vec::new();
        let data = vec![128u8, 255, 128, 0];
        v.extend_from_slice(b"RIFF");
        v.extend_from_slice(&(36 + data.len() as u32).to_le_bytes());
        v.extend_from_slice(b"WAVEfmt ");
        v.extend_from_slice(&16u32.to_le_bytes());
        v.extend_from_slice(&1u16.to_le_bytes());
        v.extend_from_slice(&1u16.to_le_bytes());
        v.extend_from_slice(&8_000u32.to_le_bytes());
        v.extend_from_slice(&8_000u32.to_le_bytes());
        v.extend_from_slice(&1u16.to_le_bytes());
        v.extend_from_slice(&8u16.to_le_bytes());
        v.extend_from_slice(b"data");
        v.extend_from_slice(&(data.len() as u32).to_le_bytes());
        v.extend_from_slice(&data);
        let info = probe(&v).expect("要认出 8 位 wav");
        assert_eq!(info.peak_dbfs.map(|d| d.round()), Some(0.0));
        // 8 位是无符号：0 是负满幅（算削顶），255 只是 +127，够不到满幅线
        assert_eq!(info.clipped, 1);
        assert_eq!(info.duration_ms, 0, "4 帧在 8 kHz 下不到 1 ms");
    }
}
