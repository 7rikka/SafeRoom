//! 音效试听：单条播放通道（质检武器页「试听」、物品档案音效播放共用）。
//!
//! 主线在 WebView 里用 `<audio>` + Web Audio 精确排程连发；Rune 版用框架自带的
//! `AudioClip` / `AudioClipPlayer`：音频字节来自 `weapons::sound_data_url` 返回的
//! `data:audio/...;base64,…`，这里解出原始字节后按 WAV 解码播放。

/// 正在播放的那一条（key 用来让界面对应到当前高亮的按钮）。
#[derive(Default)]
pub struct Audition {
    player: Option<rune::AudioClipPlayer>,
    /// 当前播放的音频 id（事件名或音效 id）
    pub key: String,
    /// 当前播放的显示名（「开火 × 5」这类状态文字）
    pub label: String,
    /// 0.0 ~ 1.0
    pub volume: f32,
    pub muted: bool,
    /// 最近一次读到的播放位置（秒）与总时长（秒）
    pub pos: f32,
    pub duration: f32,
    was_playing: bool,
}

impl Audition {
    pub fn new() -> Self {
        Self {
            player: None,
            key: String::new(),
            label: String::new(),
            volume: 0.8,
            muted: false,
            pos: 0.0,
            duration: 0.0,
            was_playing: false,
        }
    }

    /// 把 `data:audio/...;base64,…` 解成原始音频字节
    pub fn decode_data_url(url: &str) -> Result<Vec<u8>, String> {
        use base64::Engine;
        let Some((head, body)) = url.split_once(',') else {
            return Err("音频数据格式不对".to_owned());
        };
        if !head.starts_with("data:audio/") || !head.ends_with(";base64") {
            return Err("音频数据格式不对".to_owned());
        }
        base64::engine::general_purpose::STANDARD
            .decode(body.trim())
            .map_err(|e| format!("解码音频失败：{e}"))
    }

    /// 用原始字节开一个播放器（WAV 直读；其它格式退回 `decode`）
    pub fn open(bytes: &[u8]) -> Result<rune::AudioClipPlayer, String> {
        let clip = if bytes.len() >= 4 && &bytes[..4] == b"RIFF" {
            rune::AudioClip::from_wav_bytes(bytes).map_err(|e| format!("解码音效失败：{e:?}"))?
        } else {
            rune::AudioClip::decode(bytes.to_vec()).map_err(|e| format!("解码音效失败：{e:?}"))?
        };
        rune::AudioClipPlayer::open(clip).map_err(|e| format!("打开音频输出失败：{e:?}"))
    }

    fn playing_now(&self) -> bool {
        let Some(p) = &self.player else { return false };
        p.is_playing() && p.frame_position() + 2 < p.total_frames()
    }

    /// 这一条当前是否正在播放（且没播完）
    pub fn is_playing(&self, key: &str) -> bool {
        self.key == key && self.playing_now()
    }

    /// 播放（或切换）一条音频：同一条正在播就暂停，播完了再点从头播
    pub fn toggle(&mut self, key: &str, label: &str, bytes: &[u8]) -> Result<(), String> {
        if self.key == key {
            if let Some(p) = &self.player {
                if p.is_playing() && p.frame_position() + 2 < p.total_frames() {
                    p.pause();
                    return Ok(());
                }
                if p.frame_position() + 2 >= p.total_frames() {
                    p.seek_frame(p.effective_playable_range().start);
                }
                p.set_volume(self.volume);
                p.set_muted(self.muted);
                p.play();
                return Ok(());
            }
        }
        self.stop();
        let player = Self::open(bytes)?;
        player.set_volume(self.volume);
        player.set_muted(self.muted);
        player.play();
        self.duration = player.duration().as_secs_f32();
        self.pos = 0.0;
        self.key = key.to_owned();
        self.label = label.to_owned();
        self.player = Some(player);
        Ok(())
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
        self.was_playing = false;
    }

    /// 每帧刷新播放位置；返回 true 表示界面需要重绘（进度变化 / 刚播完）
    pub fn tick(&mut self) -> bool {
        let Some(p) = &self.player else { return false };
        let total = p.total_frames().max(1) as f32;
        let frame = p.frame_position().min(p.total_frames()) as f32;
        let playing = p.is_playing() && frame + 2.0 < total;
        let pos = if playing { frame / total * self.duration } else { 0.0 };
        let changed = (pos - self.pos).abs() > 0.02 || playing != self.was_playing;
        self.pos = pos;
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
        let range = p.effective_playable_range();
        let span = range.end.saturating_sub(range.start);
        let target = range.start + (span as f32 * ratio.clamp(0.0, 1.0)) as u64;
        p.seek_frame(target.min(range.end));
        self.pos = ratio.clamp(0.0, 1.0) * self.duration;
    }
}
