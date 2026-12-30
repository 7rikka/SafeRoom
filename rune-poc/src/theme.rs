//! 主题：留白 / 雾璃 × 浅色 / 深色 × 主色，以及通用小部件。
//!
//! 颜色来源对齐主线 `src/styles/skin-liubai.css` 与 `skin-wuli.css`：
//! - 留白：实色面板、紧圆角、砖红主色；
//! - 雾璃：主色光斑底色、半透玻璃面板（这里用与底色混合后的实色近似）、大圆角、六套配色。
//!
//! `install(&Appearance)` 会把当前外观解析成 `Tokens`：一份写进全局（供没有 `&Kit` 参数的
//! 旧视图函数通过 [`tok`] 取值），一份由 [`build_kit`] 写进 `Kit`。

use std::sync::{OnceLock, RwLock};

use rune::{Color, El, TextStyle, hex, row, text};
use rune_kit::{Kit, PaletteSeed, Radius};

/// 真实版本号（来自 Cargo.toml，对应主线标题栏的版本标签）。
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

pub(crate) fn c(s: &str) -> Color {
    hex(s).expect("静态色值必须合法")
}

// ---------------------------------------------------------------------------
// 外观选项（与主线设置页 / settings.json 的取值一一对应）
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Accent {
    Liubai,
    Violet,
    Ocean,
    Mint,
    Amber,
    Rose,
    Graphite,
    Custom,
}

impl Accent {
    pub const ALL: [Accent; 7] = [
        Accent::Liubai,
        Accent::Violet,
        Accent::Ocean,
        Accent::Mint,
        Accent::Amber,
        Accent::Rose,
        Accent::Graphite,
    ];
    pub fn key(self) -> &'static str {
        match self {
            Accent::Liubai => "liubai",
            Accent::Violet => "violet",
            Accent::Ocean => "ocean",
            Accent::Mint => "mint",
            Accent::Amber => "amber",
            Accent::Rose => "rose",
            Accent::Graphite => "graphite",
            Accent::Custom => "custom",
        }
    }
    pub fn from_key(s: &str) -> Option<Accent> {
        Accent::ALL.into_iter().find(|a| a.key() == s)
    }
    pub fn label(self) -> &'static str {
        match self {
            Accent::Liubai => "留白",
            Accent::Violet => "紫粉",
            Accent::Ocean => "海蓝",
            Accent::Mint => "薄荷",
            Accent::Amber => "琥珀",
            Accent::Rose => "玫瑰",
            Accent::Graphite => "石墨",
            Accent::Custom => "自定义",
        }
    }
    pub fn hint(self) -> &'static str {
        match self {
            Accent::Liubai => "素白 · 砖红点缀",
            Accent::Violet => "默认，玻璃紫",
            Accent::Ocean => "冷色，安静",
            Accent::Mint => "青绿，清爽",
            Accent::Amber => "暖色，复古",
            Accent::Rose => "红粉，热烈",
            Accent::Graphite => "低饱和，克制",
            Accent::Custom => "自己挑两个颜色",
        }
    }
    /// 自定义配色的默认色对（主色 / 副色）
    pub fn default_custom() -> [Color; 2] {
        [c("#8b5cf6"), c("#06b6d4")]
    }
    /// 带自定义色对的配色解析：`Custom` 时主色=用户主色、副色=用户副色，
    /// 亮档 / 深档由主色提亮 / 压暗派生（深色下亮档自动提亮，暗底上也看得清）。
    pub fn cols_with(self, dark: bool, custom: [Color; 2]) -> (Color, Color, Color, Color) {
        if self == Accent::Custom {
            let (a1, a2) = (custom[0], custom[1]);
            return if dark {
                (
                    a1.mix(Color::WHITE, 0.22),
                    a2.mix(Color::WHITE, 0.18),
                    a1.mix(Color::WHITE, 0.42),
                    a1.mix(Color::BLACK, 0.18),
                )
            } else {
                (
                    a1,
                    a2,
                    a1.mix(Color::WHITE, 0.16),
                    a1.mix(Color::BLACK, 0.24),
                )
            };
        }
        match (self, dark) {
            (Accent::Liubai, false) => (c("#c62f24"), c("#df5840"), c("#db4433"), c("#a5251c")),
            (Accent::Liubai, true) => (c("#d13a2c"), c("#e2574a"), c("#e94f3d"), c("#a82a1f")),
            (Accent::Violet, false) => (c("#7c3aed"), c("#ec4899"), c("#8b5cf6"), c("#6d28d9")),
            (Accent::Violet, true) => (c("#a78bfa"), c("#f472b6"), c("#b9a3ff"), c("#7c3aed")),
            (Accent::Ocean, false) => (c("#2563eb"), c("#06b6d4"), c("#3b82f6"), c("#1d4ed8")),
            (Accent::Ocean, true) => (c("#60a5fa"), c("#22d3ee"), c("#93c5fd"), c("#3b82f6")),
            (Accent::Mint, false) => (c("#0f766e"), c("#10b981"), c("#14b8a6"), c("#115e59")),
            (Accent::Mint, true) => (c("#2dd4bf"), c("#6ee7b7"), c("#5eead4"), c("#0d9488")),
            (Accent::Amber, false) => (c("#b45309"), c("#dc2626"), c("#d97706"), c("#92400e")),
            (Accent::Amber, true) => (c("#fbbf24"), c("#fb923c"), c("#fcd34d"), c("#b45309")),
            (Accent::Rose, false) => (c("#e11d48"), c("#fb7185"), c("#f43f5e"), c("#be123c")),
            (Accent::Rose, true) => (c("#fb7185"), c("#fda4af"), c("#fecdd3"), c("#e11d48")),
            (Accent::Graphite, false) => (c("#475569"), c("#94a3b8"), c("#64748b"), c("#334155")),
            (Accent::Graphite, true) => (c("#94a3b8"), c("#cbd5e1"), c("#e2e8f0"), c("#64748b")),
            (Accent::Custom, _) => Self::default_custom().into_pair(dark),
        }
    }
}

trait CustomPairExt {
    fn into_pair(self, dark: bool) -> (Color, Color, Color, Color);
}
impl CustomPairExt for [Color; 2] {
    fn into_pair(self, dark: bool) -> (Color, Color, Color, Color) {
        if dark {
            (
                self[0].mix(Color::WHITE, 0.22),
                self[1].mix(Color::WHITE, 0.18),
                self[0].mix(Color::WHITE, 0.42),
                self[0].mix(Color::BLACK, 0.18),
            )
        } else {
            (
                self[0],
                self[1],
                self[0].mix(Color::WHITE, 0.16),
                self[0].mix(Color::BLACK, 0.24),
            )
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MotionEffect {
    Parallax,
    Rise,
    Scale,
    Blur,
    Wipe,
}

impl MotionEffect {
    pub const ALL: [MotionEffect; 5] = [
        MotionEffect::Parallax,
        MotionEffect::Rise,
        MotionEffect::Scale,
        MotionEffect::Blur,
        MotionEffect::Wipe,
    ];
    pub fn key(self) -> &'static str {
        match self {
            MotionEffect::Parallax => "parallax",
            MotionEffect::Rise => "rise",
            MotionEffect::Scale => "scale",
            MotionEffect::Blur => "blur",
            MotionEffect::Wipe => "wipe",
        }
    }
    pub fn from_key(s: &str) -> Option<MotionEffect> {
        MotionEffect::ALL.into_iter().find(|m| m.key() == s)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MotionEase {
    Standard,
    Soft,
    Decel,
    Spring,
}

impl MotionEase {
    pub const ALL: [MotionEase; 4] = [
        MotionEase::Standard,
        MotionEase::Soft,
        MotionEase::Decel,
        MotionEase::Spring,
    ];
    pub fn key(self) -> &'static str {
        match self {
            MotionEase::Standard => "standard",
            MotionEase::Soft => "soft",
            MotionEase::Decel => "decel",
            MotionEase::Spring => "spring",
        }
    }
    pub fn from_key(s: &str) -> Option<MotionEase> {
        MotionEase::ALL.into_iter().find(|e| e.key() == s)
    }
    /// 对应主线 `usePageMotion.ts` 的 `EASE_CURVES`
    pub fn cubic(self) -> (f32, f32, f32, f32) {
        match self {
            MotionEase::Standard => (0.22, 0.61, 0.36, 1.0),
            MotionEase::Soft => (0.4, 0.0, 0.2, 1.0),
            MotionEase::Decel => (0.16, 1.0, 0.3, 1.0),
            MotionEase::Spring => (0.34, 1.4, 0.64, 1.0),
        }
    }
}

/// 字号滑块范围（对应主线 `FONT_ZOOM_MIN_PCT` / `FONT_ZOOM_MAX_PCT`：80% ~ 150%，1% 步进）
pub const ZOOM_MIN: f32 = 0.8;
pub const ZOOM_MAX: f32 = 1.5;

/// 把任意倍率收进 80%~150% 并按 1% 对齐（对应主线 `clampZoom`）
pub fn clamp_zoom(value: f32) -> f32 {
    if !value.is_finite() {
        return 1.0;
    }
    let pct = (value * 100.0).round().clamp(ZOOM_MIN * 100.0, ZOOM_MAX * 100.0);
    pct / 100.0
}

/// 读取持久化的字号：新版本存倍率字符串（`"1.12"`），旧版本存的档位 key
/// （`sm` / `md` / `lg` / `xl`）仍然认。
pub fn parse_zoom(raw: Option<&str>) -> f32 {
    let Some(raw) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return 1.0;
    };
    match raw {
        "sm" => return 0.9,
        "md" => return 1.0,
        "lg" => return 1.12,
        "xl" => return 1.25,
        _ => {}
    }
    match raw.parse::<f32>() {
        Ok(z) if z.is_finite() && z > 0.0 => clamp_zoom(z),
        _ => 1.0,
    }
}

/// 落盘用的倍率字符串（`1` / `1.12`），和主线存进 localStorage 的格式一致。
pub fn zoom_str(zoom: f32) -> String {
    let z = clamp_zoom(zoom);
    format!("{}", ((z * 100.0).round() / 100.0))
}

/// 列表显示方式（对应主线 `VIEW_MODES`：表格 / 大图 / 缩略图）
pub const VIEW_MODE_KEYS: [&str; 3] = ["list", "grid", "thumb"];

/// 整仓外观状态（`App` 的 `set_*` 字段解析后的结果）。
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Appearance {
    pub dark: bool,
    pub accent: Accent,
    /// 自定义配色的两色（`accent == Accent::Custom` 时生效）
    pub accent_custom: [Color; 2],
    /// 界面缩放倍率：预设档 0.9 / 1.0 / 1.12 / 1.25，滑块 0.8 ~ 1.5 按 1% 连续调
    pub zoom: f32,
    pub motion: MotionEffect,
    pub motion_ms: u32,
    pub ease: MotionEase,
    /// 封面填充 4 处（工坊 / 卡片 / 列表行 / 详情）：0 裁切填满，1 完整显示
    pub fit: [usize; 4],
    /// MOD 列表显示方式：0 表格 / 1 大图 / 2 缩略图（对应主线 `VIEW_MODES`）
    pub view_mode: usize,
}

impl Default for Appearance {
    fn default() -> Self {
        Self {
            dark: false,
            accent: Accent::Violet,
            accent_custom: Accent::default_custom(),
            zoom: 1.0,
            motion: MotionEffect::Scale,
            motion_ms: 260,
            ease: MotionEase::Standard,
            fit: [0, 1, 0, 0],
            view_mode: 0,
        }
    }
}

impl Appearance {
    /// 整体缩放倍率（对应主线 `html { zoom }`，走 `Cx::zoom`）
    pub fn zoom(&self) -> f32 {
        clamp_zoom(self.zoom)
    }
    pub fn motion_ms(&self) -> u32 {
        self.motion_ms.clamp(100, 600)
    }
    /// 雾璃配色的 `(主色, 第二色, 亮档, 深档)`
    pub fn accent_cols(&self, dark: bool) -> (Color, Color, Color, Color) {
        self.accent.cols_with(dark, self.accent_custom)
    }
    /// 序列化用的自定义配色 hex 对
    pub fn accent_custom_hex(&self) -> (String, String) {
        (
            self.accent_custom[0].hex(),
            self.accent_custom[1].hex(),
        )
    }
}

// ---------------------------------------------------------------------------
// 解析后的颜色令牌
// ---------------------------------------------------------------------------

#[allow(dead_code)]  // 数据模型字段，保留以兼容外部数据/解析结果
/// 一套外观解析出来的颜色。字段覆盖主线两张皮肤表里用到的全部变量，外加 Rune 需要的基础色。
#[derive(Clone, Copy, Debug)]
pub struct Tokens {
    pub dark: bool,
    pub wuli: bool,
    /// 底色（页面背景）
    pub bg: Color,
    /// 背景渐变的两端（对应 `--bg-layer` 的 linear-gradient）
    pub bg_top: Color,
    pub bg_bottom: Color,
    /// 标题栏底色（对应 `--sidebar-bg`，留白浅色是竖向渐变，深色 / 雾璃是半透明纯色）
    pub sidebar_top: Color,
    pub sidebar_bottom: Color,
    /// 面板（卡片 / 抽屉 / 输入框）
    pub panel: Color,
    pub panel2: Color,
    pub panel3: Color,
    pub input_bg: Color,
    pub drawer: Color,
    pub toast_bg: Color,
    pub overlay: Color,
    /// 边框
    pub border: Color,
    pub border_strong: Color,
    pub border_weak: Color,
    pub line_soft: Color,
    /// 文字
    pub text: Color,
    pub text2: Color,
    pub text3: Color,
    /// 主色
    pub accent: Color,
    pub accent2: Color,
    pub accent_bright: Color,
    pub accent_deep: Color,
    pub accent_text: Color,
    pub accent_soft: Color,
    pub accent_line: Color,
    pub accent_ring: Color,
    /// 语义色
    pub ok: Color,
    pub ok_text: Color,
    pub ok_soft: Color,
    pub ok_line: Color,
    pub warn: Color,
    pub warn_text: Color,
    pub warn_soft: Color,
    pub warn_line: Color,
    pub danger: Color,
    pub danger_text: Color,
    pub danger_soft: Color,
    pub danger_line: Color,
    pub info: Color,
    pub info_text: Color,
    pub info_soft: Color,
    pub info_line: Color,
    /// 交互填充
    pub hover: Color,
    pub hover_strong: Color,
    pub fill: Color,
    pub fill_soft: Color,
    pub seg_active: Color,
    /// 悬浮提示气泡
    pub tip_bg: Color,
    pub tip_text: Color,
    pub tip_border: Color,
    /// 开关
    pub switch_track: Color,
    pub switch_border: Color,
    pub switch_on: Color,
    pub switch_knob: Color,
    /// 封面占位 / 品牌角标
    pub thumb_bg: Color,
    pub mark_fg: Color,
    /// 滚动条 / 骨架屏
    pub scroll: Color,
    pub skeleton_a: Color,
    pub skeleton_b: Color,
    /// 分段控件轨道
    pub track: Color,
    /// 阴影用的墨色（浅色近黑，深色纯黑）
    pub shadow: Color,
    /// 遮罩底色（弹窗 / 抽屉背后的压暗层，再叠 alpha）
    pub scrim: Color,
}

fn over(fg: Color, alpha: f32, bg: Color) -> Color {
    fg.alpha(1.0).mix(bg, 1.0 - alpha)
}

/// 雾璃 + 「留白」配色：把留白皮肤那套「中性灰底 + 砖红强调」搬进玻璃。
/// 对应主线 `skin-wuli.css` 的 `[data-skin="wuli"][data-accent="liubai"]` /
/// `[data-theme="dark"][data-skin="wuli"][data-accent="liubai"]` 两块令牌覆盖：
/// 只换四个源色不够（底色光斑、悬停填充、投影、滚动条、封面占位都会泛粉），
/// 所以把原本属于留白的中性灰令牌一并写死，玻璃的透明度与大圆角保留。
fn wuli_liubai(dark: bool) -> Tokens {
    if !dark {
        let bg = c("#f7f8fa");
        let ink = c("#161b25");
        Tokens {
            dark: false,
            wuli: true,
            bg,
            bg_top: c("#fcfdfe"),
            bg_bottom: c("#f5f7fa"),
            sidebar_top: Color::WHITE.alpha(0.66),
            sidebar_bottom: Color::WHITE.alpha(0.66),
            panel: over(Color::WHITE, 0.72, bg),
            panel2: over(Color::WHITE, 0.58, bg),
            panel3: over(Color::WHITE, 0.92, bg),
            input_bg: over(Color::WHITE, 0.72, bg),
            drawer: over(Color::WHITE, 0.95, bg),
            toast_bg: over(Color::WHITE, 0.94, bg),
            overlay: c("#1a1f28").alpha(0.10),
            border: c("#1f2430").alpha(0.08),
            border_strong: c("#1f2430").alpha(0.15),
            border_weak: c("#1f2430").alpha(0.05),
            line_soft: c("#1f2430").alpha(0.05),
            text: c("#1f2430"),
            text2: c("#4a5163"),
            text3: c("#7b8291"),
            accent: c("#c62f24"),
            accent2: c("#df5840"),
            accent_bright: c("#db4433"),
            accent_deep: c("#a5251c"),
            accent_text: c("#ac261c"),
            accent_soft: c("#c62f24").alpha(0.08),
            accent_line: c("#c62f24").alpha(0.30),
            accent_ring: c("#c62f24").alpha(0.14),
            ok: c("#2f9e57"),
            ok_text: c("#1d7a41"),
            ok_soft: c("#2f9e57").alpha(0.10),
            ok_line: c("#2f9e57").alpha(0.30),
            warn: c("#c08a24"),
            warn_text: c("#96631a"),
            warn_soft: c("#d69e2e").alpha(0.14),
            warn_line: c("#c48d26").alpha(0.32),
            danger: c("#c4392c"),
            danger_text: c("#ac261c"),
            danger_soft: c("#c4392c").alpha(0.09),
            danger_line: c("#c4392c").alpha(0.28),
            info: c("#c62f24"),
            info_text: c("#2b6ca6"),
            info_soft: c("#3478ba").alpha(0.10),
            info_line: c("#3478ba").alpha(0.28),
            hover: ink.alpha(0.05),
            hover_strong: ink.alpha(0.08),
            fill: ink.alpha(0.045),
            fill_soft: ink.alpha(0.028),
            seg_active: c("#ffffff"),
            tip_bg: c("#1c2129").alpha(0.96),
            tip_text: c("#f5f7fa"),
            tip_border: Color::WHITE.alpha(0.08),
            switch_track: c("#d7dbe3"),
            switch_border: c("#c5cad4"),
            switch_on: c("#38a860"),
            switch_knob: c("#ffffff"),
            thumb_bg: c("#e7eaf0"),
            mark_fg: ink.alpha(0.32),
            scroll: c("#ccd2db"),
            skeleton_a: c("#eceef2"),
            skeleton_b: c("#f7f8fa"),
            track: ink.alpha(0.045),
            shadow: c("#161d2b"),
            scrim: c("#161d2b"),
        }
    } else {
        let bg = c("#0a0b0e");
        Tokens {
            dark: true,
            wuli: true,
            bg,
            bg_top: c("#0c0d11"),
            bg_bottom: c("#08090c"),
            sidebar_top: c("#14171d").alpha(0.66),
            sidebar_bottom: c("#14171d").alpha(0.66),
            panel: over(c("#13161b"), 0.72, bg),
            panel2: over(c("#191d24"), 0.60, bg),
            panel3: over(c("#21262f"), 0.80, bg),
            input_bg: over(c("#0e1116"), 0.70, bg),
            drawer: over(c("#101318"), 0.90, bg),
            toast_bg: over(c("#181c23"), 0.94, bg),
            overlay: c("#050608").alpha(0.62),
            border: Color::WHITE.alpha(0.10),
            border_strong: Color::WHITE.alpha(0.18),
            border_weak: Color::WHITE.alpha(0.06),
            line_soft: Color::WHITE.alpha(0.075),
            text: c("#ece9f4"),
            text2: c("#a9a3bd"),
            text3: c("#7a748e"),
            accent: c("#d13a2c"),
            accent2: c("#e2574a"),
            accent_bright: c("#e94f3d"),
            accent_deep: c("#a82a1f"),
            accent_text: c("#e9897c"),
            accent_soft: c("#d13a2c").alpha(0.14),
            accent_line: c("#d13a2c").alpha(0.42),
            accent_ring: c("#d13a2c").alpha(0.14),
            ok: c("#46b16b"),
            ok_text: c("#8fe0a9"),
            ok_soft: c("#46b16b").alpha(0.14),
            ok_line: c("#46b16b").alpha(0.32),
            warn: c("#d8a13a"),
            warn_text: c("#e0bd7c"),
            warn_soft: c("#926e2c").alpha(0.12),
            warn_line: c("#b48a3c").alpha(0.32),
            danger: c("#e05c4a"),
            danger_text: c("#ffb3a8"),
            danger_soft: c("#782820").alpha(0.24),
            danger_line: c("#e05c4a").alpha(0.32),
            info: c("#d13a2c"),
            info_text: c("#a8cdff"),
            info_soft: c("#1c3458").alpha(0.72),
            info_line: c("#61a0dc").alpha(0.45),
            hover: Color::WHITE.alpha(0.05),
            hover_strong: Color::WHITE.alpha(0.08),
            fill: Color::WHITE.alpha(0.06),
            fill_soft: Color::WHITE.alpha(0.028),
            seg_active: c("#232935"),
            tip_bg: c("#3a4250").alpha(0.98),
            tip_text: c("#f0f3f7"),
            tip_border: Color::WHITE.alpha(0.10),
            switch_track: c("#2a3039"),
            switch_border: c("#363d48"),
            switch_on: c("#37995a"),
            switch_knob: c("#eef1f5"),
            thumb_bg: c("#0d1014"),
            mark_fg: Color::WHITE.alpha(0.28),
            scroll: c("#2c323c"),
            skeleton_a: c("#161a20"),
            skeleton_b: c("#1e242c"),
            track: Color::WHITE.alpha(0.05),
            shadow: c("#000000"),
            scrim: c("#050608"),
        }
    }
}

fn wuli(dark: bool, accent: Accent, custom: [Color; 2]) -> Tokens {
    if accent == Accent::Liubai {
        return wuli_liubai(dark);
    }
    let (a1, a2, bright, deep) = accent.cols_with(dark, custom);
    let _ = a2;
    if !dark {
        let bg = c("#f5f5f8").mix(a1, 0.08);
        let panel = over(Color::WHITE, 0.72, bg);
        let mut t = Tokens {
            dark: false,
            wuli: true,
            bg,
            bg_top: c("#fbfafc").mix(a1, 0.06),
            bg_bottom: c("#f3f2f7").mix(a1, 0.10),
            sidebar_top: Color::WHITE.alpha(0.66),
            sidebar_bottom: Color::WHITE.alpha(0.66),
            panel,
            panel2: over(Color::WHITE, 0.58, bg),
            panel3: over(Color::WHITE, 0.92, bg),
            input_bg: over(Color::WHITE, 0.72, bg),
            drawer: over(Color::WHITE, 0.95, bg),
            toast_bg: over(Color::WHITE, 0.94, bg),
            // 主线 skin-wuli.css 浅色 --overlay 是主色 8%，这里同步
            overlay: deep.alpha(0.08),
            border: c("#1f2430").alpha(0.08),
            border_strong: c("#1f2430").alpha(0.15),
            border_weak: c("#1f2430").alpha(0.05),
            line_soft: c("#1f2430").alpha(0.05),
            text: c("#1f2430"),
            text2: c("#4a5163"),
            text3: c("#7b8291"),
            accent: a1,
            accent2: a2,
            accent_bright: bright,
            accent_deep: deep,
            accent_text: deep,
            accent_soft: a1.alpha(0.09),
            accent_line: a1.alpha(0.28),
            accent_ring: a1.alpha(0.14),
            ok: c("#2f9e6b"),
            ok_text: c("#1f7a52"),
            ok_soft: c("#2f9e6b").alpha(0.12),
            ok_line: c("#2f9e6b").alpha(0.30),
            warn: c("#c08a24"),
            warn_text: c("#96631a"),
            warn_soft: c("#d69e2e").alpha(0.14),
            warn_line: c("#c48d26").alpha(0.30),
            danger: c("#d2405b"),
            danger_text: c("#b32744"),
            danger_soft: c("#d2405b").alpha(0.10),
            danger_line: c("#d2405b").alpha(0.26),
            info: a1,
            info_text: deep,
            info_soft: a1.alpha(0.10),
            info_line: a1.alpha(0.26),
            hover: a1.alpha(0.06),
            hover_strong: a1.alpha(0.10),
            fill: a1.alpha(0.06),
            fill_soft: a1.alpha(0.04),
            seg_active: c("#ffffff"),
            tip_bg: c("#1c1922").mix(deep, 0.26),
            tip_text: c("#f6f3fd"),
            tip_border: Color::WHITE.alpha(0.10),
            switch_track: c("#1f2430").alpha(0.14),
            switch_border: c("#1f2430").alpha(0.06),
            switch_on: a1,
            switch_knob: c("#ffffff"),
            thumb_bg: c("#f3f2f7").mix(a1, 0.10),
            mark_fg: deep,
            scroll: a1.alpha(0.24),
            skeleton_a: panel.mix(a1, 0.07),
            skeleton_b: panel.mix(a1, 0.03),
            track: a1.alpha(0.06),
            shadow: deep,
            scrim: deep.mix(c("#0b0e14"), 0.6),
        };
        // 面板色已经是与底色混合后的结果，分段选中块保持纯白
        t.panel = panel;
        t
    } else {
        let bg = c("#0a0a0d").mix(a1, 0.06);
        let panel = over(c("#1c1728"), 0.72, bg);
        Tokens {
            dark: true,
            wuli: true,
            bg,
            bg_top: c("#0d0d11").mix(a1, 0.07),
            bg_bottom: c("#070709").mix(a1, 0.04),
            sidebar_top: c("#181323").alpha(0.66),
            sidebar_bottom: c("#181323").alpha(0.66),
            panel,
            panel2: over(c("#262036"), 0.60, bg),
            panel3: over(c("#302844"), 0.80, bg),
            input_bg: over(c("#14101e"), 0.70, bg),
            drawer: over(c("#14101e"), 0.90, bg),
            toast_bg: over(c("#1c1728"), 0.94, bg),
            overlay: c("#06040a").alpha(0.60),
            border: Color::WHITE.alpha(0.10),
            border_strong: Color::WHITE.alpha(0.18),
            border_weak: Color::WHITE.alpha(0.06),
            line_soft: Color::WHITE.alpha(0.075),
            text: c("#ece9f4"),
            text2: c("#a9a3bd"),
            text3: c("#7a748e"),
            accent: a1,
            accent2: a2,
            accent_bright: bright,
            accent_deep: deep,
            accent_text: bright,
            accent_soft: a1.alpha(0.14),
            accent_line: a1.alpha(0.36),
            accent_ring: a1.alpha(0.20),
            ok: c("#3fbc84"),
            ok_text: c("#8fe3b8"),
            ok_soft: c("#3fbc84").alpha(0.14),
            ok_line: c("#3fbc84").alpha(0.30),
            warn: c("#d8a13a"),
            warn_text: c("#e6c383"),
            warn_soft: c("#926e2c").alpha(0.14),
            warn_line: c("#b48a3c").alpha(0.30),
            danger: c("#f0617a"),
            danger_text: c("#ffb6c2"),
            danger_soft: c("#962d42").alpha(0.28),
            danger_line: c("#f0617a").alpha(0.32),
            info: a1,
            info_text: bright,
            info_soft: deep.alpha(0.45),
            info_line: a1.alpha(0.36),
            hover: Color::WHITE.alpha(0.06),
            hover_strong: Color::WHITE.alpha(0.10),
            fill: Color::WHITE.alpha(0.065),
            fill_soft: Color::WHITE.alpha(0.04),
            seg_active: c("#232330").mix(a1, 0.18),
            tip_bg: c("#212128").mix(a1, 0.14),
            tip_text: c("#f3effc"),
            tip_border: Color::WHITE.alpha(0.12),
            switch_track: Color::WHITE.alpha(0.14),
            switch_border: Color::WHITE.alpha(0.08),
            switch_on: a1,
            switch_knob: c("#f2eefb"),
            thumb_bg: c("#0c0c11").mix(a1, 0.10),
            mark_fg: bright,
            scroll: Color::WHITE.alpha(0.14),
            skeleton_a: Color::WHITE.alpha(0.06),
            skeleton_b: Color::WHITE.alpha(0.02),
            track: Color::WHITE.alpha(0.05),
            shadow: c("#000000"),
            scrim: c("#06040a"),
        }
    }
}

/// 按外观解析整份颜色令牌。
pub fn tokens(app: &Appearance) -> Tokens {
    // 留白皮肤已下线，雾璃是唯一外观（主线 a03f96a）
    wuli(app.dark, app.accent, app.accent_custom)
}

/// 页面背景的一层径向光斑（对应 `--bg-layer` 里的 `radial-gradient(rx ry at cx cy, color, transparent end)`）。
/// `center` 是相对整个窗口的归一化坐标，`radius` 是逻辑点。
#[derive(Clone, Copy)]
pub struct BgRadial {
    pub center: [f32; 2],
    pub radius: [f32; 2],
    pub color: Color,
    pub end: f32,
}

/// 当前外观的径向光斑（按从上到下的叠放顺序）。
pub fn bg_radials(app: &Appearance) -> Vec<BgRadial> {
    if app.accent == Accent::Liubai {
        // 留白配色：中性底 + 极淡的砖红 / 蓝灰光斑（主线 `[data-accent="liubai"]` 的 --bg-layer）
        return if !app.dark {
            vec![
                BgRadial {
                    center: [0.10, -0.12],
                    radius: [900.0, 520.0],
                    color: c("#c62f24").alpha(0.035),
                    end: 0.68,
                },
                BgRadial {
                    center: [1.0, -0.06],
                    radius: [820.0, 520.0],
                    color: c("#4266a0").alpha(0.04),
                    end: 0.64,
                },
            ]
        } else {
            vec![
                BgRadial {
                    center: [0.12, -0.10],
                    radius: [900.0, 500.0],
                    color: c("#be2820").alpha(0.12),
                    end: 0.70,
                },
                BgRadial {
                    center: [1.0, 0.0],
                    radius: [800.0, 500.0],
                    color: c("#3c5a8c").alpha(0.10),
                    end: 0.65,
                },
            ]
        };
    }
    let (a1, a2, _, _) = app.accent_cols(app.dark);
    if !app.dark {
        vec![
            BgRadial {
                center: [0.08, 0.02],
                radius: [680.0, 560.0],
                color: a1.alpha(0.18),
                end: 0.62,
            },
            BgRadial {
                center: [0.96, 0.0],
                radius: [600.0, 520.0],
                color: a2.alpha(0.14),
                end: 0.64,
            },
            BgRadial {
                center: [0.88, 0.94],
                radius: [720.0, 640.0],
                color: a1.alpha(0.12),
                end: 0.68,
            },
            BgRadial {
                center: [0.02, 0.96],
                radius: [560.0, 520.0],
                color: a2.alpha(0.10),
                end: 0.68,
            },
        ]
    } else {
        vec![
            BgRadial {
                center: [0.10, -0.06],
                radius: [700.0, 560.0],
                color: a1.alpha(0.26),
                end: 0.64,
            },
            BgRadial {
                center: [0.98, 0.0],
                radius: [620.0, 520.0],
                color: a2.alpha(0.16),
                end: 0.66,
            },
            BgRadial {
                center: [0.86, 0.96],
                radius: [760.0, 640.0],
                color: a1.alpha(0.18),
                end: 0.68,
            },
            BgRadial {
                center: [0.02, 0.98],
                radius: [560.0, 520.0],
                color: a2.alpha(0.10),
                end: 0.68,
            },
        ]
    }
}

// ---------------------------------------------------------------------------
// 全局当前令牌（给没有 `&Kit` 参数的旧视图函数用）
// ---------------------------------------------------------------------------

static ACTIVE: OnceLock<RwLock<Tokens>> = OnceLock::new();

fn cell() -> &'static RwLock<Tokens> {
    ACTIVE.get_or_init(|| RwLock::new(tokens(&Appearance::default())))
}

/// 应用一套外观：写全局令牌并返回 Kit（供 `App.kit`）。
pub fn build_kit(app: &Appearance) -> Kit {
    let t = tokens(app);
    if let Ok(mut g) = cell().write() {
        *g = t;
    }
    kit_from_tokens(&t)
}

fn kit_from_tokens(t: &Tokens) -> Kit {
    let mut k = Kit::from_palette(PaletteSeed {
        bg: t.bg,
        fg: t.text,
        accent: t.accent,
    });
    k.dark = t.dark;
    let c = &mut k.c;
    c.page = t.bg;
    // 输入框 /  segmented 选中块等「基础控件面」用主线的 --input-bg（雾璃是白玻璃），
    // 不是页面底色（雾璃页面底带主色），否则所有输入框都会泛一层淡紫。
    c.bg_base = t.input_bg;
    c.bg_deep = t.bg_bottom;
    c.layer_01 = t.panel;
    c.layer_02 = t.panel2;
    c.layer_03 = t.panel3;
    c.layer_04 = t.panel3.mix(t.border_strong, 0.5);
    c.surface_base = t.panel;
    c.surface_weak = t.panel2;
    c.surface_raised = t.panel;
    c.surface_raised_base = t.panel;
    c.surface_raised_hover = t.panel2;
    c.surface_disabled = t.panel2;
    c.bg_button_neutral = t.panel2;
    c.text_base = t.text;
    c.text_strong = t.text;
    c.text_muted = t.text2;
    c.text_weak = t.text2;
    c.text_faint = t.text3;
    c.icon_base = t.text;
    c.icon_muted = t.text2;
    c.icon_faint = t.text3;
    c.border_base = t.border;
    c.border_weak = t.border_weak;
    c.border_strong = t.border_strong;
    c.border_focus = t.accent;
    c.hover = t.hover;
    c.pressed = t.hover_strong;
    c.bg_accent = t.accent;
    c.text_accent = t.accent_text;
    c.icon_accent = t.accent_text;
    c.submit_fg = t.panel;
    c.submit_icon = t.panel;
    c.text_inverse = t.panel;
    c.text_contrast = t.panel;
    c.icon_inverse = t.panel;
    c.icon_contrast = t.panel;
    c.bg_inverse = t.text;
    c.bg_contrast = t.text;
    c.submit_hover = t.bg.alpha(0.12);
    c.submit_highlight = Color::WHITE.alpha(0.20);
    c.contrast_hover = t.bg.alpha(0.10);
    c.contrast_pressed = t.bg.alpha(0.20);
    c.scrim = t.scrim.alpha(0.42);
    c.surface_hover = t.hover;
    c.std_border = t.border_strong;
    c.std_icon = t.text2;
    c.std_icon_invert = t.panel;
    c.std_icon_strong = t.text;
    c.std_text = t.text;
    c.border_muted = t.line_soft;
    c.border_hover = t.border_strong;
    c.border_active = t.accent;
    c.border_disabled = t.border;
    let state = |fg: Color, bg_a: f32, border: Color, icon: Color| rune_kit::StateColors {
        bg: fg.alpha(bg_a),
        fg,
        border,
        icon,
    };
    c.success = state(t.ok_text, 0.12, t.ok_line, t.ok);
    c.warning = state(t.warn_text, 0.14, t.warn_line, t.warn);
    c.danger = state(t.danger_text, 0.10, t.danger_line, t.danger);
    c.info = state(t.info_text, 0.10, t.info_line, t.info);
    c.knob = t.switch_knob;
    c.knob_on = t.switch_knob;
    k.radius = if t.wuli {
        Radius {
            xs: 6.0,
            sm: 11.0,
            md: 14.0,
            lg: 16.0,
            xl: 22.0,
        }
    } else {
        Radius {
            xs: 4.0,
            sm: 6.0,
            md: 8.0,
            lg: 12.0,
            xl: 16.0,
        }
    };
    // 输入框对齐主线 .input：34 高、左右 12、圆角 --radius-sm、白玻璃底。
    // 不设的话 rune-kit 默认 28 高 / 8 内边距 / radius.md（雾璃 14）会成胶囊状灰紫框。
    k.metrics.field = Some(rune_kit::FieldMetrics {
        height: 34.0,
        large_height: 34.0,
        padding_x: 12.0,
        radius: if t.wuli { 11.0 } else { 8.0 },
        focus_width: 1.0,
        focus_offset: -1.0,
    });
    // 多行输入框对齐主线 .args-input：等宽字体 12.5px / line-height 1.7 (21.25) / 最小高 58。
    // Kit 默认是普通 UI 字体 13px / 17.5 行高 / 8 内边距 / 80 最小高，字形和行距都偏。
    k.metrics.text_area = Some(rune_kit::TextAreaMetrics {
        style: TextStyle::new(12.5, 400.0).mono().lh(21.25),
        padding: 9.0,
    });
    k.metrics.text_area_min_height = Some(58.0);
    // 分段控件对齐原版 .seg：浅灰轨道 + 白底浮起选中块 + 主色文字
    k.metrics.segmented = Some(rune_kit::SegmentedMetrics {
        height: 32.0,
        padding_x: 10.0,
        radius: if t.wuli { 11.0 } else { 8.0 },
        inset: 3.0,
        gap: 3.0,
    });
    k.metrics.segmented_look = Some(rune_kit::SegmentedLook {
        track_fill: t.track,
        track_border_width: 1.0,
        track_border_color: t.border,
        indicator_fill: t.seg_active,
        indicator_border_width: 0.0,
        indicator_border_color: t.border,
        indicator_elevated: true,
        hover_fill: t.hover,
        active_ink: t.accent_text,
        inactive_ink: t.text3,
        flat: false,
    });
    k
}

/// 旧视图函数取色用的薄封装：每个函数读一次全局当前令牌。
#[allow(dead_code)]
pub mod tok {
    pub fn dark() -> bool {
        cur().dark
    }
    pub fn wuli() -> bool {
        cur().wuli
    }
    use super::{cur, over, Color};
    pub fn accent() -> Color {
        cur().accent
    }
    pub fn accent_text() -> Color {
        cur().accent_text
    }
    pub fn accent_deep() -> Color {
        cur().accent_deep
    }
    pub fn accent_bright() -> Color {
        cur().accent_bright
    }
    pub fn accent_soft() -> Color {
        cur().accent_soft
    }
    pub fn accent_line() -> Color {
        cur().accent_line
    }
    pub fn accent_ring() -> Color {
        cur().accent_ring
    }
    pub fn ok_soft() -> Color {
        cur().ok_soft
    }
    pub fn ok_line() -> Color {
        cur().ok_line
    }
    pub fn warn_soft() -> Color {
        cur().warn_soft
    }
    pub fn warn_line() -> Color {
        cur().warn_line
    }
    pub fn danger_soft() -> Color {
        cur().danger_soft
    }
    pub fn danger_line() -> Color {
        cur().danger_line
    }
    pub fn info_soft() -> Color {
        cur().info_soft
    }
    pub fn info_line() -> Color {
        cur().info_line
    }
    pub fn text() -> Color {
        cur().text
    }
    pub fn text2() -> Color {
        cur().text2
    }
    pub fn text3() -> Color {
        cur().text3
    }
    pub fn bg() -> Color {
        cur().bg
    }
    pub fn bg_top() -> Color {
        cur().bg_top
    }
    pub fn bg_bottom() -> Color {
        cur().bg_bottom
    }
    pub fn panel() -> Color {
        cur().panel
    }
    pub fn panel2() -> Color {
        cur().panel2
    }
    pub fn panel3() -> Color {
        cur().panel3
    }
    /// 雾璃皮肤列表区底色（主线 `--glass-panel-strong` = 84% 白）
    pub fn glass_strong() -> Color {
        over(Color::WHITE, 0.84, cur().bg)
    }
    /// 工具栏按钮底（主线 `--glass-btn`；雾璃浅 66% 白 / 深 7% 白，留白用 `--panel-2`）
    pub fn glass_btn() -> Color {
        let t = cur();
        if !t.wuli {
            t.panel2
        } else if t.dark {
            Color::WHITE.alpha(0.07)
        } else {
            Color::WHITE.alpha(0.66)
        }
    }
    /// 工具栏按钮悬停底（主线 `--glass-btn-hover`）
    pub fn glass_btn_hover() -> Color {
        let t = cur();
        if !t.wuli {
            t.panel3
        } else if t.dark {
            Color::WHITE.alpha(0.13)
        } else {
            Color::WHITE.alpha(0.90)
        }
    }
    /// 工具栏玻璃描边（主线 `--glass-line`）
    pub fn glass_line() -> Color {
        let t = cur();
        if !t.wuli {
            t.border
        } else if t.dark {
            Color::WHITE.alpha(0.09)
        } else {
            super::c("#1f2430").alpha(0.075)
        }
    }
    /// 分段控件 / 视图切换选中底（主线 `--seg-active-bg`）
    pub fn seg_active_bg() -> Color {
        let t = cur();
        if !t.wuli {
            if t.dark { super::c("#232935") } else { Color::WHITE }
        } else if t.dark {
            over(t.accent, 0.18, super::c("#232330"))
        } else {
            Color::WHITE
        }
    }
    pub fn input_bg() -> Color {
        cur().input_bg
    }
    pub fn border() -> Color {
        cur().border
    }
    pub fn border_strong() -> Color {
        cur().border_strong
    }
    pub fn border_weak() -> Color {
        cur().border_weak
    }
    pub fn line_soft() -> Color {
        cur().line_soft
    }
    pub fn ok() -> Color {
        cur().ok
    }
    pub fn ok_text() -> Color {
        cur().ok_text
    }
    pub fn warn() -> Color {
        cur().warn
    }
    pub fn warn_text() -> Color {
        cur().warn_text
    }
    pub fn info() -> Color {
        cur().info
    }
    pub fn info_text() -> Color {
        cur().info_text
    }
    pub fn danger() -> Color {
        cur().danger
    }
    pub fn danger_text() -> Color {
        cur().danger_text
    }
    pub fn shadow() -> Color {
        cur().shadow
    }
    pub fn scrim() -> Color {
        cur().scrim
    }
    /// 弹窗 / 抽屉遮罩：对齐主线各皮肤的 `--overlay`
    pub fn overlay() -> Color {
        cur().overlay
    }
    pub fn track() -> Color {
        cur().track
    }
    pub fn hover() -> Color {
        cur().hover
    }
    pub fn hover_strong() -> Color {
        cur().hover_strong
    }
    pub fn fill() -> Color {
        cur().fill
    }
    pub fn fill_soft() -> Color {
        cur().fill_soft
    }
    pub fn seg_active() -> Color {
        cur().seg_active
    }
    pub fn tip_bg() -> Color {
        cur().tip_bg
    }
    pub fn tip_text() -> Color {
        cur().tip_text
    }
    pub fn white() -> Color {
        Color::WHITE
    }
}

/// 封面填充：0 裁切填满（`cover`），1 完整显示（`Fit`）
pub fn cover_fit(mode: usize) -> rune::SurfaceFit {
    if mode == 1 {
        rune::SurfaceFit::Fit
    } else {
        rune::SurfaceFit::Fill
    }
}

/// 当前令牌快照。
pub fn cur() -> Tokens {
    cell().read().map(|g| *g).unwrap_or_else(|_| tokens(&Appearance::default()))
}

// ---------------------------------------------------------------------------
// 切页动效（对应 `page-motion.css` 的五套起点 + 时长 / 缓动）
// ---------------------------------------------------------------------------

/// 返回 `(插入效果, 进入曲线)`；方向 `dir`：+1 向右（导航往右切），-1 向左。
pub fn page_motion(app: &Appearance, dir: f32) -> (rune::Transition, rune::Anim) {
    use rune::{Anim, Curve, Easing, Edge, Effect, Reveal, SpringPair, Transition, Vec2};
    if app.motion_ms == 0 {
        return (Transition::identity(), Anim::INSTANT);
    }
    let secs = app.motion_ms() as f32 / 1000.0;
    let (x1, y1, x2, y2) = app.ease.cubic();
    let anim = Anim::new(Curve::tween(secs, Easing::cubic(x1, y1, x2, y2)));
    let insertion = match app.motion {
        MotionEffect::Parallax => Effect {
            opacity: 0.35,
            offset: Vec2::new(dir * 44.0, 0.0),
            ..Effect::IDENTITY
        },
        MotionEffect::Rise => Effect {
            opacity: 0.0,
            offset: Vec2::new(0.0, 12.0),
            ..Effect::IDENTITY
        },
        MotionEffect::Scale => Effect {
            opacity: 0.0,
            scale: 0.982,
            ..Effect::IDENTITY
        },
        MotionEffect::Blur => Effect {
            opacity: 0.0,
            blur: 4.0,
            ..Effect::IDENTITY
        },
        MotionEffect::Wipe => Effect {
            reveal: Some(Reveal {
                edge: Edge::Leading,
                feather: 4.0,
            }),
            ..Effect::IDENTITY
        },
    };
    let t = Transition {
        insertion,
        removal: Effect::IDENTITY,
        pop_layout: true,
        springs: SpringPair::NONE,
    };
    (t, anim)
}

/// 对齐原版 `formatBytes`：>=100 取整，否则一位小数（单位 B/KB/MB/GB/TB）
pub fn fmt_size(bytes: u64) -> String {
    if bytes == 0 {
        return "0 B".to_owned();
    }
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let b = bytes as f64;
    let exp = ((b.ln() / 1024f64.ln()).floor() as usize).min(UNITS.len() - 1);
    let value = b / 1024f64.powi(exp as i32);
    if value >= 100.0 || exp == 0 {
        format!("{:.0} {}", value, UNITS[exp])
    } else {
        format!("{:.1} {}", value, UNITS[exp])
    }
}

pub fn initial_of(title: &str) -> String {
    title
        .chars()
        .find(|c| !c.is_whitespace())
        .map(|c| c.to_uppercase().collect::<String>())
        .unwrap_or_else(|| "?".to_owned())
}

pub fn chip(label: &str, k: &Kit) -> El {
    row()
        .px(7.0)
        .py(2.0)
        .radius(5.0)
        .fill(tok::accent_soft())
        .child(
            text(label.to_owned())
                .font(k.ty.caption())
                .color(k.c.text_accent)
                .truncate(),
        )
}

pub fn neutral_chip(label: &str, k: &Kit) -> El {
    row()
        .h(22.0)
        .px(8.0)
        .gap(4.0)
        .center_y()
        .radius(999.0)
        .fill(tok::fill())
        .border(1.0, k.c.border_base)
        .border_layout()
        .child(
            text(label.to_owned())
                .font(TextStyle::new(11.5, 400.0).tracking(0.2))
                .color(k.c.text_muted)
                .truncate(),
        )
}
/// `--accent-grad`：进度条填充用的横向主色渐变（90deg，两端）
pub fn accent_grad(t: &Tokens) -> (Color, Color) {
    match (t.wuli, t.dark) {
        (false, false) => (c("#c02c21"), c("#df5840")),
        (false, true) => (c("#b8342a"), c("#e2574a")),
        (true, _) => (t.accent, t.accent2),
    }
}

pub fn version_tag(k: &Kit) -> El {
    let c = &k.c;
    row()
        .h(16.0)
        .px(5.25)
        .mt(2.0)
        .radius(4.0)
        .border(1.0, c.border_base)
        .fill(tok::fill_soft())
        .center()
        .child(
            text(format!("v{VERSION}"))
                .font(TextStyle::new(9.5, 400.0).tracking(0.2).features("'tnum' 1"))
                .color(c.text_faint),
        )
}

// ---------------------------------------------------------------------------
// 通用按钮（对齐原版 global.css 的 .btn / .btn-primary / .btn-ghost / .btn-sm）
// ---------------------------------------------------------------------------

use rune::{Icon, Tx, icon};
use crate::App;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum BtnKind {
    Normal,
    Primary,
    Ghost,
}

pub fn button(
    k: &Kit,
    label: &str,
    ic: Option<&'static Icon>,
    kind: BtnKind,
    small: bool,
    press: impl Fn(&mut App, &mut Tx) + 'static,
) -> El {
    button_ic(k, label, ic, 14.0, kind, small, press)
}

/// 同 [`button`]，但可指定图标尺寸（原版各处的 `<Icon :size>` 不完全一致：多数 14，版本卡按钮 13）
pub fn button_ic(
    k: &Kit,
    label: &str,
    ic: Option<&'static Icon>,
    icon_size: f32,
    kind: BtnKind,
    small: bool,
    press: impl Fn(&mut App, &mut Tx) + 'static,
) -> El {
    let t = cur();
    let c = &k.c;
    let h = if small { 28.0 } else { 34.0 };
    let (fill, border, fg, hover) = match kind {
        BtnKind::Primary => (t.accent, t.accent_deep, Color::WHITE, t.accent_deep),
        BtnKind::Ghost => (Color::TRANSPARENT, Color::TRANSPARENT, c.text_muted, t.hover),
        BtnKind::Normal => (t.panel2, c.border_base, c.text_base, t.panel3),
    };
    let mut b = row()
        .h(h)
        // 主线 .btn 的 1px 边框参与布局（这里边框不占位，补半像素让文字起点 / 总宽对齐）
        .px(if small { 10.5 } else { 14.5 })
        .gap(7.0)
        .center_y()
        .radius(8.0)
        .border(1.0, border)
        .hover_fill(hover)
        .cursor(rune::Cursor::Pointer)
        .label(label.to_owned())
        .on_press(press);
    if kind == BtnKind::Primary {
        // 原版 .btn-primary：上亮下暗的主色渐变 + 主色投影。
        // 雾璃有专属覆盖：--accent-grad（90deg 主色→辅色）铺满边框盒，边框透明、不投影。
        if t.wuli {
            b = b
                .border(1.0, Color::TRANSPARENT)
                .linear_gradient(
                    std::f32::consts::FRAC_PI_2,
                    [(0.0, t.accent), (1.0, t.accent2)],
                );
        } else {
            b = b.gradient(t.accent_bright, t.accent);
        }
        if !t.wuli {
            b = b.box_shadow(rune::Shadow {
                x: 0.0,
                y: 6.0,
                blur: 16.0,
                spread: 0.0,
                color: t.accent.alpha(0.22),
                inset: false,
            });
        }
    } else {
        b = b.fill(fill);
        if kind == BtnKind::Normal {
            b = b.hover_border(t.border_strong);
        }
    }
    if let Some(ic) = ic {
        b = b.child(icon(ic, icon_size).color(if kind == BtnKind::Primary {
            Color::WHITE
        } else {
            fg
        }));
    }
    b.child(
        text(label.to_owned())
            .font(TextStyle::new(if small { 12.5 } else { 14.0 }, 500.0))
            .color(fg),
    )
}

/// 26×26 的方形图标按钮（库卡片的改名 / 打开目录）
pub fn icon_button(
    k: &Kit,
    ic: &'static Icon,
    label: &str,
    press: impl Fn(&mut App, &mut Tx) + 'static,
) -> El {
    let c = &k.c;
    row()
        .size(26.0, 26.0)
        .radius(6.0)
        .center()
        .hover_fill(tok::hover())
        .cursor(rune::Cursor::Pointer)
        .label(label.to_owned())
        .on_press(press)
        .child(icon(ic, 14.0).color(c.text_faint))
}
