//! 音效试听引擎：解码缓存 + 时间轴混音 + 单播放器输出。
//!
//! 主线在 WebView 里用 Web Audio 的 `AudioBufferSourceNode` 精确排程（连发按 CycleTime
//! 掐断上一发、动作声在其它声道跟播、换弹按顺序逐条播）；Rune 版框架只提供单个
//! `AudioClipPlayer`（一条 PCM 片段）。这里把主线的「时间轴」原样搬过来：
//!
//! 1. 每个 wave 解码成 `AudioClip` 后按路径缓存（含裁掉尾部静音后的「有声终点」）；
//! 2. 一次试听先排成 [`Timeline`]（每条音源：起点 / 终点 / 是否被下一发掐断），
//!    再在 Rust 侧按采样率 / 声道混成一条 PCM 片段；
//! 3. 混好的片段交给 `AudioClipPlayer` 播放 —— 进度、拖动跳转、音量、静音都只操作这一条。

use std::collections::HashMap;

use rune::AudioClip;

/// 一次试听里的一条音源（相对试听开始时间，单位秒）。
#[derive(Clone)]
pub struct Step {
    pub clip: Clip,
    /// 起点（秒）
    pub at: f32,
    /// 终点（秒）：到点就掐断（自然播完的有声终点，或被下一发掐断的下一发起点）
    pub end: f32,
    /// true = 被下一发声抢先掐断（开火被下一发顶掉）；false = 自然播完有声内容
    pub cut: bool,
}

/// 一次试听的完整时间轴
#[derive(Default)]
pub struct Timeline {
    pub steps: Vec<Step>,
    /// 总时长（秒）
    pub total: f32,
}

impl Timeline {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_empty(&self) -> bool {
        self.steps.is_empty()
    }

    pub fn push(&mut self, clip: Clip, at: f32, end: f32, cut: bool) {
        if end > self.total {
            self.total = end;
        }
        self.steps.push(Step { clip, at, end, cut });
    }

    pub fn append(&mut self, other: Timeline) {
        if other.total > self.total {
            self.total = other.total;
        }
        self.steps.extend(other.steps);
    }

    /// 把整条时间轴混成一条 PCM 片段。
    ///
    /// 输出采样率取时间轴里最高的源采样率、声道数取最多的源声道数；线性插值重采样，
    /// 被掐断的音源末尾 6ms 线性淡出（与主线 Web Audio 排程的 6ms 淡出一致）。
    pub fn mix(&self) -> Result<AudioClip, String> {
        if self.steps.is_empty() || self.total <= 0.0 {
            return Err("没读到可播放的音频文件".to_owned());
        }
        let out_sr = self.steps.iter().map(|s| s.clip.sr).max().unwrap_or(44100).max(8000);
        let out_ch = self.steps.iter().map(|s| s.clip.ch).max().unwrap_or(1).clamp(1, 8);
        let out_ch_usize = out_ch as usize;
        let frames = ((self.total as f64 * out_sr as f64).ceil() as usize).max(1);
        let mut out = vec![0.0f32; frames * out_ch_usize];
        let out_srf = out_sr as f64;
        let fade = ((0.006 * out_srf).round() as usize).max(1);

        for st in &self.steps {
            if st.end <= st.at {
                continue;
            }
            let clip = &st.clip;
            let src = clip.audio.samples();
            let ch = clip.ch as usize;
            if ch == 0 || src.is_empty() {
                continue;
            }
            let src_frames = clip.audio.total_frames() as usize;
            if src_frames == 0 {
                continue;
            }
            let ratio = clip.sr as f64 / out_srf;
            let start_out = (st.at.max(0.0) as f64 * out_srf).round() as usize;
            let end_out = ((st.end as f64 * out_srf).round() as usize).min(frames);
            if end_out <= start_out {
                continue;
            }
            let len_out = end_out - start_out;
            for oi in start_out..end_out {
                let src_pos = (oi - start_out) as f64 * ratio;
                let si = src_pos.floor() as usize;
                if si >= src_frames {
                    break;
                }
                let frac = (src_pos - si as f64) as f32;
                let si1 = if si + 1 < src_frames { si + 1 } else { si };
                // 被下一发掐断：最后 6ms 从 1 线性收到 0
                let mut g = 1.0f32;
                if st.cut && len_out > fade * 2 {
                    let remain = end_out - oi;
                    if remain <= fade {
                        g = remain as f32 / fade as f32;
                    }
                }
                let base = oi * out_ch_usize;
                let s0 = si * ch;
                let s1 = si1 * ch;
                for c in 0..out_ch_usize {
                    let sc = if c < ch { c } else { ch - 1 };
                    let a = src[s0 + sc];
                    let b = src[s1 + sc];
                    let v = a + (b - a) * frac;
                    out[base + c] += v * g;
                }
            }
        }
        for v in out.iter_mut() {
            if *v > 1.0 {
                *v = 1.0;
            } else if *v < -1.0 {
                *v = -1.0;
            } else if !v.is_finite() {
                *v = 0.0;
            }
        }
        AudioClip::from_pcm_f32(out_sr, out_ch, out).map_err(|e| format!("混音失败：{e}"))
    }
}

/// 解码后的单个音效片段（`AudioClip` 内部是 Arc，克隆很便宜）。
#[derive(Clone)]
pub struct Clip {
    pub audio: AudioClip,
    pub sr: u32,
    pub ch: u16,
    audible: f32,
}

impl Clip {
    pub fn from_audio(audio: AudioClip) -> Clip {
        let sr = audio.sample_rate();
        let ch = audio.channels();
        let len = audio.duration().as_secs_f32();
        let audible = audible_end(&audio, len);
        Clip { audio, sr, ch, audible }
    }

    /// 原始音频字节 → 片段（WAV 直读；其它格式退回 `decode`）
    pub fn from_bytes(bytes: &[u8]) -> Result<Clip, String> {
        let audio = if bytes.len() >= 4 && &bytes[..4] == b"RIFF" {
            AudioClip::from_wav_bytes(bytes).map_err(|e| format!("解码音效失败：{e}"))?
        } else {
            AudioClip::decode(bytes.to_vec()).map_err(|e| format!("解码音效失败：{e}"))?
        };
        Ok(Clip::from_audio(audio))
    }

    /// 有声终点（秒）：裁掉 wav 尾部纯静音后的终点，按它排收尾按钮能早几秒复位
    pub fn audible(&self) -> f32 {
        self.audible
    }
}

/// 缓冲区里真正有声的终点（秒）。wav 尾部常带一截纯静音（例：MOD 的 awp1.wav 长 5.03 秒，
/// 2 秒后就是静音；拉栓 / 装填音长 2.0 秒，实际只响 0.3~1 秒）。
/// 阈值取峰值 0.1% 与 -60 dBFS 的较大者，末尾多留 20ms。
fn audible_end(audio: &AudioClip, len: f32) -> f32 {
    let samples = audio.samples();
    let ch = audio.channels() as usize;
    let sr = audio.sample_rate() as f32;
    let frames = audio.total_frames() as usize;
    if ch == 0 || frames == 0 || sr <= 0.0 || samples.len() < frames * ch {
        return len;
    }
    let mut peak = 0.0f32;
    for &v in samples {
        let a = v.abs();
        if a > peak {
            peak = a;
        }
    }
    if peak <= 0.001 {
        return len;
    }
    let th = (peak * 0.001).max(0.0009);
    for i in (0..frames).rev() {
        let row = &samples[i * ch..(i + 1) * ch];
        if row.iter().any(|v| v.abs() > th) {
            return (((i + 1) as f32 / sr) + 0.02).min(len);
        }
    }
    len
}

/// 试听通道：任意时刻只有一条在播（单条 wave 或混好的时间轴）。
pub struct Audition {
    player: Option<rune::AudioClipPlayer>,
    /// 当前播放的键（用来让界面高亮对应按钮 / 判断是否同一条）
    pub key: String,
    /// 当前播放的显示名（「开火 × 5」这类状态文字）
    pub label: String,
    /// 0.0 ~ 1.0
    pub volume: f32,
    pub muted: bool,
    /// 是否真的在播（暂停 / 播完为 false）
    pub playing: bool,
    /// 最近一次读到的播放位置（秒）与总时长（秒）
    pub pos: f32,
    pub duration: f32,
    was_playing: bool,
    /// 已解码的 wave 缓存（按包内路径）
    clips: HashMap<String, Clip>,
}

/// 缓存上限：物品档案来回翻看时避免把整库音效都留在内存里
const MAX_CACHED_CLIPS: usize = 256;

impl Audition {
    pub fn new() -> Self {
        Self {
            player: None,
            key: String::new(),
            label: String::new(),
            volume: 0.8,
            muted: false,
            playing: false,
            pos: 0.0,
            duration: 0.0,
            was_playing: false,
            clips: HashMap::new(),
        }
    }

    /// 从缓存取已解码的片段
    pub fn clip(&self, path: &str) -> Option<&Clip> {
        self.clips.get(path)
    }

    /// 放入缓存（超过上限先清空，正在播的那条不受影响 —— 播放器自己持有 AudioClip）
    pub fn cache(&mut self, path: &str, clip: Clip) {
        if self.clips.len() >= MAX_CACHED_CLIPS && !self.clips.contains_key(path) {
            self.clips.clear();
        }
        self.clips.insert(path.to_owned(), clip);
    }

    /// 解码原始音频字节并放入缓存，返回是否成功
    pub fn cache_bytes(&mut self, path: &str, bytes: &[u8]) -> bool {
        match Clip::from_bytes(bytes) {
            Ok(c) => {
                self.cache(path, c);
                true
            }
            Err(_) => false,
        }
    }

    pub fn has_key(&self) -> bool {
        !self.key.is_empty()
    }

    /// 这一条当前是否正在播放（且没播完 / 没暂停）
    pub fn is_playing(&self, key: &str) -> bool {
        self.key == key && self.playing
    }

    fn open_player(audio: AudioClip, volume: f32, muted: bool) -> Result<rune::AudioClipPlayer, String> {
        let player = rune::AudioClipPlayer::open(audio).map_err(|e| format!("打开音频输出失败：{e:?}"))?;
        player.set_volume(volume);
        player.set_muted(muted);
        Ok(player)
    }

    fn start_new(&mut self, key: &str, label: &str, audio: AudioClip) -> Result<(), String> {
        self.stop();
        let player = Self::open_player(audio, self.volume, self.muted)?;
        player.play();
        self.duration = player.duration().as_secs_f32();
        self.pos = 0.0;
        self.playing = true;
        self.key = key.to_owned();
        self.label = label.to_owned();
        self.player = Some(player);
        Ok(())
    }

    /// 开始播一条已经混好的时间轴（先停掉上一条）
    pub fn play_mixed(&mut self, key: &str, label: &str, audio: AudioClip) -> Result<(), String> {
        self.start_new(key, label, audio)
    }

    /// 单条试听：同一条正在播就暂停，暂停再点续播，播完了再点从头播
    pub fn toggle(&mut self, key: &str, label: &str, clip: &Clip) -> Result<(), String> {
        if self.key == key {
            if let Some(p) = &self.player {
                if p.is_playing() && p.frame_position() + 2 < p.total_frames() {
                    p.pause();
                    self.playing = false;
                    return Ok(());
                }
                if p.frame_position() + 2 >= p.total_frames() {
                    p.seek_frame(p.effective_playable_range().start);
                }
                p.set_volume(self.volume);
                p.set_muted(self.muted);
                p.play();
                self.playing = true;
                return Ok(());
            }
        }
        self.start_new(key, label, clip.audio.clone())
    }

    pub fn stop(&mut self) {
        if let Some(p) = &self.player {
            p.stop();
        }
        self.player = None;
        self.key.clear();
        self.label.clear();
        self.pos = 0.0;
        self.duration = 0.0;
        self.playing = false;
        self.was_playing = false;
    }

    /// 每帧刷新播放位置；返回 true 表示界面需要重绘（进度变化 / 刚播完）
    pub fn tick(&mut self) -> bool {
        let Some(p) = &self.player else {
            let changed = self.playing;
            self.playing = false;
            return changed;
        };
        let total = p.total_frames().max(1) as f32;
        let frame = p.frame_position().min(p.total_frames()) as f32;
        let at_end = frame + 2.0 >= total;
        let playing = p.is_playing() && !at_end;
        let pos = if at_end {
            self.duration
        } else {
            frame / total * self.duration
        };
        let changed = (pos - self.pos).abs() > 0.02 || playing != self.playing || playing != self.was_playing;
        self.pos = pos;
        self.playing = playing;
        self.was_playing = playing;
        changed
    }

    pub fn set_volume(&mut self, v: f32) {
        self.volume = v.clamp(0.0, 1.0);
        if let Some(p) = &self.player {
            p.set_volume(self.volume);
        }
    }

    pub fn set_muted(&mut self, m: bool) {
        self.muted = m;
        if let Some(p) = &self.player {
            p.set_muted(m);
        }
    }

    /// 跳到播放位置比例（0~1），用于进度条拖动
    pub fn seek_ratio(&mut self, ratio: f32) {
        let Some(p) = &self.player else { return };
        let total = p.total_frames();
        if total == 0 {
            return;
        }
        let r = ratio.clamp(0.0, 1.0);
        let target = ((total - 1) as f64 * r as f64).round() as u64;
        p.seek_frame(target.min(total - 1));
        self.pos = r * self.duration;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 构造一段 16-bit PCM 单声道 WAV：先 tone 再静音
    fn wav(sr: u32, tone_frames: usize, silence_frames: usize, amp: f32) -> Vec<u8> {
        let n = tone_frames + silence_frames;
        let data_len = (n * 2) as u32;
        let mut b = Vec::with_capacity(44 + n * 2);
        b.extend_from_slice(b"RIFF");
        b.extend_from_slice(&(36 + data_len).to_le_bytes());
        b.extend_from_slice(b"WAVEfmt ");
        b.extend_from_slice(&16u32.to_le_bytes());
        b.extend_from_slice(&1u16.to_le_bytes());
        b.extend_from_slice(&1u16.to_le_bytes());
        b.extend_from_slice(&sr.to_le_bytes());
        b.extend_from_slice(&(sr * 2).to_le_bytes());
        b.extend_from_slice(&2u16.to_le_bytes());
        b.extend_from_slice(&16u16.to_le_bytes());
        b.extend_from_slice(b"data");
        b.extend_from_slice(&data_len.to_le_bytes());
        for i in 0..n {
            let v: i16 = if i < tone_frames {
                (amp * 32767.0 * if i % 2 == 0 { 1.0 } else { -1.0 }) as i16
            } else {
                0
            };
            b.extend_from_slice(&v.to_le_bytes());
        }
        b
    }

    #[test]
    fn audible_trims_silence_tail() {
        // 8000 Hz：0.1 秒 tone + 0.9 秒静音
        let c = Clip::from_bytes(&wav(8000, 800, 7200, 0.5)).unwrap();
        assert!((c.audible() - 0.12).abs() < 0.03, "audible={}", c.audible());
        assert!((c.audio.duration().as_secs_f32() - 1.0).abs() < 0.01);
    }

    #[test]
    fn timeline_mixes_and_cuts() {
        let a = Clip::from_bytes(&wav(8000, 800, 0, 0.5)).unwrap(); // 0.1s
        let mut t = Timeline::new();
        t.push(a.clone(), 0.2, 0.3, true);
        t.push(a.clone(), 0.5, 0.6, false);
        let out = t.mix().unwrap();
        assert_eq!(out.sample_rate(), 8000);
        assert_eq!(out.channels(), 1);
        assert!((out.duration().as_secs_f32() - 0.6).abs() < 0.01);
        let s = out.samples();
        // 第一段开始前静音
        assert!(s[..1600].iter().all(|v| v.abs() < 0.001));
        // 第一段中间有声
        assert!(s[1760..2240].iter().any(|v| v.abs() > 0.2));
        // 掐断后到第二段前静音（含 6ms 淡出尾巴之外）
        assert!(s[2500..4000].iter().all(|v| v.abs() < 0.001));
        // 第二段有声
        assert!(s[4160..4640].iter().any(|v| v.abs() > 0.2));
    }

    #[test]
    fn mix_resamples_mixed_rates() {
        let a = Clip::from_bytes(&wav(8000, 800, 0, 0.5)).unwrap();
        let b = Clip::from_bytes(&wav(16000, 1600, 0, 0.5)).unwrap();
        let mut t = Timeline::new();
        t.push(a, 0.0, 0.1, false);
        t.push(b, 0.0, 0.1, false);
        let out = t.mix().unwrap();
        assert_eq!(out.sample_rate(), 16000);
        assert_eq!(out.channels(), 1);
        assert!((out.duration().as_secs_f32() - 0.1).abs() < 0.01);
    }

    #[test]
    fn player_advances_on_mixed_clip() {
        let a = Clip::from_bytes(&wav(8000, 800, 0, 0.5)).unwrap();
        let mut t = Timeline::new();
        t.push(a, 0.0, 0.1, false);
        let audio = t.mix().unwrap();
        let p = rune::AudioClipPlayer::open(audio).unwrap();
        p.set_volume(0.0);
        p.play();
        std::thread::sleep(std::time::Duration::from_millis(80));
        let pos = p.frame_position();
        let playing = p.is_playing();
        eprintln!("player pos={pos} playing={playing} total={}", p.total_frames());
        p.stop();
        assert!(pos > 0, "playback did not advance: pos={pos}");
    }
}
