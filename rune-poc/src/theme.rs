//! 主题（留白皮肤）与通用小部件。

use rune::{Color, El, TextStyle, hex, row, text};
use rune_kit::{Kit, PaletteSeed, Radius};

pub fn build_kit() -> Kit {
    let mut k = Kit::from_palette(PaletteSeed {
        bg: hex("#f7f8fa").unwrap(),
        fg: hex("#16191f").unwrap(),
        accent: hex("#c62f24").unwrap(),
    });
    let c = &mut k.c;
    c.page = hex("#f7f8fa").unwrap();
    c.bg_base = hex("#f7f8fa").unwrap();
    c.bg_deep = hex("#f7f8fa").unwrap();
    c.layer_01 = hex("#ffffff").unwrap();
    c.layer_02 = hex("#f2f4f7").unwrap();
    c.layer_03 = hex("#ebedf2").unwrap();
    c.layer_04 = hex("#e2e5eb").unwrap();
    c.surface_base = hex("#ffffff").unwrap();
    c.surface_weak = hex("#f7f8fa").unwrap();
    c.surface_raised = hex("#ffffff").unwrap();
    c.surface_raised_base = hex("#ffffff").unwrap();
    c.surface_raised_hover = hex("#f2f4f7").unwrap();
    c.bg_button_neutral = hex("#ffffff").unwrap();
    c.text_base = hex("#16191f").unwrap();
    c.text_strong = hex("#16191f").unwrap();
    c.text_muted = hex("#4f5765").unwrap();
    c.text_weak = hex("#4f5765").unwrap();
    c.text_faint = hex("#6d7583").unwrap();
    c.border_base = hex("#e2e5eb").unwrap();
    c.border_weak = hex("#e8eaef").unwrap();
    c.border_strong = hex("#ccd2dc").unwrap();
    c.border_focus = hex("#c62f24").unwrap();
    c.hover = hex("#16191f").unwrap().alpha(0.05);
    c.pressed = hex("#16191f").unwrap().alpha(0.08);
    c.bg_accent = hex("#c62f24").unwrap();
    c.text_accent = hex("#c62f24").unwrap();
    c.icon_accent = hex("#c62f24").unwrap();
    k.radius = Radius {
        xs: 4.0,
        sm: 6.0,
        md: 8.0,
        lg: 12.0,
        xl: 16.0,
    };
    // 分段控件对齐原版 .seg：浅灰轨道 + 白底浮起选中块 + 主色文字
    k.metrics.segmented = Some(rune_kit::SegmentedMetrics {
        height: 32.0,
        padding_x: 10.0,
        radius: 8.0,
        inset: 3.0,
        gap: 3.0,
    });
    k.metrics.segmented_look = Some(rune_kit::SegmentedLook {
        track_fill: hex("#eff0f3").unwrap(),
        track_border_width: 1.0,
        track_border_color: hex("#e2e5eb").unwrap(),
        indicator_fill: hex("#ffffff").unwrap(),
        indicator_border_width: 0.0,
        indicator_border_color: hex("#e2e5eb").unwrap(),
        indicator_elevated: true,
        hover_fill: hex("#161b25").unwrap().alpha(0.05),
        active_ink: hex("#ac261c").unwrap(),
        inactive_ink: hex("#6d7583").unwrap(),
        flat: false,
    });
    k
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
        .fill(hex("#c62f24").unwrap().alpha(0.09))
        .child(
            text(label.to_owned())
                .font(k.ty.caption())
                .color(k.c.text_accent)
                .truncate(),
        )
}

pub fn neutral_chip(label: &str, k: &Kit) -> El {
    row()
        .px(7.0)
        .py(2.0)
        .radius(5.0)
        .fill(k.c.layer_03)
        .child(
            text(label.to_owned())
                .font(k.ty.caption())
                .color(k.c.text_muted)
                .truncate(),
        )
}
pub fn version_tag(k: &Kit) -> El {
    let c = &k.c;
    row()
        .h(16.0)
        .px(4.0)
        .radius(4.0)
        .border(1.0, c.border_base)
        .fill(hex("#16191f").unwrap().alpha(0.028))
        .center()
        .child(
            text("v0.0.1")
                .font(TextStyle::new(9.5, 500.0))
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
    let c = &k.c;
    let h = if small { 28.0 } else { 34.0 };
    let (fill, border, fg, hover) = match kind {
        BtnKind::Primary => (
            hex("#c62f24").unwrap(),
            hex("#a5251c").unwrap(),
            Color::WHITE,
            hex("#a5251c").unwrap(),
        ),
        BtnKind::Ghost => (
            Color::TRANSPARENT,
            Color::TRANSPARENT,
            c.text_muted,
            hex("#16191f").unwrap().alpha(0.05),
        ),
        BtnKind::Normal => (
            hex("#f7f8fa").unwrap(),
            c.border_base,
            c.text_base,
            hex("#ebedf2").unwrap(),
        ),
    };
    let mut b = row()
        .h(h)
        .px(if small { 10.0 } else { 14.0 })
        .gap(7.0)
        .center_y()
        .radius(8.0)
        .border(1.0, border)
        .hover_fill(hover)
        .cursor(rune::Cursor::Pointer)
        .label(label.to_owned())
        .on_press(press);
    if kind == BtnKind::Primary {
        // 原版 .btn-primary：上亮下暗的砖红渐变 + 主色投影
        b = b
            .gradient(hex("#db4433").unwrap(), hex("#c62f24").unwrap())
            .box_shadow(rune::Shadow {
                x: 0.0,
                y: 6.0,
                blur: 16.0,
                spread: 0.0,
                color: hex("#c62f24").unwrap().alpha(0.22),
                inset: false,
            });
    } else {
        b = b.fill(fill);
    }
    if let Some(ic) = ic {
        b = b.child(icon(ic, 14.0).color(if kind == BtnKind::Primary {
            Color::WHITE
        } else {
            fg
        }));
    }
    b.child(
        text(label.to_owned())
            .font(TextStyle::new(if small { 12.5 } else { 13.0 }, 500.0))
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
        .hover_fill(hex("#16191f").unwrap().alpha(0.06))
        .cursor(rune::Cursor::Pointer)
        .label(label.to_owned())
        .on_press(press)
        .child(icon(ic, 14.0).color(c.text_faint))
}
