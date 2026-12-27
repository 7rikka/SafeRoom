//! 全局右键菜单（对应原版 `ContextMenu.vue`）
//!
//! 钉在窗口坐标上，靠近右/下边缘时往回收；带子菜单的项在悬停时向右展开。

use rune::{El, Shadow, TextStyle, Tx, col, el, icon, row, text};
use rune_kit::Kit;

use crate::icons::CHEVRON_RIGHT;
use crate::{App, MenuAct, MenuItem};

const ITEM_H: f32 = 30.0;
const DIV_H: f32 = 9.0;
const PAD: f32 = 5.0;
const WIDTH: f32 = 196.0;

fn item_h(it: &MenuItem) -> f32 {
    if it.divider {
        DIV_H
    } else {
        ITEM_H
    }
}

fn render_item(k: &Kit, it: &MenuItem, idx: usize, in_sub: bool) -> El {
    let c = &k.c;
    if it.divider {
        return el()
            .w_full()
            .h(1.0)
            .my(4.0)
            .mx(6.0)
            .fill(c.border_base);
    }
    let has_sub = !it.sub.is_empty();
    let fg = if it.danger {
        crate::theme::tok::danger_text()
    } else {
        c.text_muted
    };
    let hover = if it.danger {
        crate::theme::tok::danger_soft()
    } else {
        crate::theme::tok::text().alpha(0.06)
    };
    let mut row_el = row()
        .w_full()
        .h(ITEM_H)
        .px(8.0)
        .gap(8.0)
        .center_y()
        .radius(6.0)
        .cursor(rune::Cursor::Pointer)
        .label(it.label.clone())
        .on_hover_change(move |s: &mut App, hovered: bool, _tx: &mut Tx| {
            if !hovered || in_sub {
                return;
            }
            if let Some(menu) = s.menu.as_mut() {
                if has_sub {
                    menu.sub = Some(idx);
                } else {
                    menu.sub = None;
                }
            }
        });
    if !it.disabled && !has_sub {
        let act = it.act.clone();
        row_el = row_el.on_press(move |s: &mut App, _tx: &mut Tx| s.menu_run(act.clone()));
    }
    if it.disabled {
        row_el = row_el.opacity(0.42);
    } else {
        row_el = row_el.hover_fill(hover);
    }
    if let Some(ic) = it.icon {
        row_el = row_el.child(icon(ic, 14.0).color(c.text_faint));
    }
    row_el = row_el.child(
        text(it.label.clone())
            .font(TextStyle::new(12.5, 450.0))
            .color(fg)
            .truncate()
            .grow(1.0)
            .min_w(0.0),
    );
    if !it.hint.is_empty() {
        row_el = row_el.child(
            text(it.hint.clone())
                .font(TextStyle::new(10.5, 400.0))
                .color(c.text_faint),
        );
    }
    if has_sub {
        row_el = row_el.child(icon(&CHEVRON_RIGHT, 12.0).color(c.text_faint));
    }
    row_el
}

fn panel(k: &Kit) -> El {
    col()
        .w(WIDTH)
        .px(PAD)
        .py(PAD)
        .radius(10.0)
        .fill(k.c.layer_01)
        .border(1.0, k.c.border_strong)
        .backdrop_blur(10.0) // 主线 ContextMenu.vue .ctx: backdrop-filter: blur(10px)
        .box_shadow(Shadow {
            x: 0.0,
            y: 24.0,
            blur: 60.0,
            spread: 0.0,
            color: crate::theme::tok::shadow().alpha(0.16),
            inset: false,
        })
}

/// 右键菜单浮层（挂在根节点最上层）
pub fn context_menu(s: &App, k: &Kit) -> Option<El> {
    let m = s.menu.as_ref()?;
    let h: f32 = PAD * 2.0 + m.items.iter().map(item_h).sum::<f32>();
    let mut x = m.x;
    let mut y = m.y;
    if x + WIDTH > s.win_w - 6.0 {
        x = (s.win_w - 6.0 - WIDTH).max(6.0);
    }
    if y + h > s.win_h - 6.0 {
        y = (s.win_h - 6.0 - h).max(6.0);
    }
    let mut menu = panel(k)
        .key("ctx-menu")
        .role("menu")
        .pin(Some(x), Some(y), None, None)
        .modal::<App>(true, |s: &mut App| s.menu = None);
    for (i, it) in m.items.iter().enumerate() {
        menu = menu.child(render_item(k, it, i, false));
    }
    // 展开的子菜单：贴父项右侧，按项高估算纵向位置
    if let Some(si) = m.sub {
        if let Some(parent) = m.items.get(si) {
            if !parent.sub.is_empty() {
                let top: f32 = PAD + m.items.iter().take(si).map(item_h).sum::<f32>() - 4.0;
                let sub_h: f32 = PAD * 2.0 + parent.sub.iter().map(item_h).sum::<f32>();
                let mut sub_top = y + top;
                if sub_top + sub_h > s.win_h - 6.0 {
                    sub_top = (s.win_h - 6.0 - sub_h).max(6.0);
                }
                let mut sub = panel(k)
                    .key("ctx-sub")
                    .role("menu")
                    .pin(Some(WIDTH - 2.0), Some(sub_top - y), None, None);
                for (i, it) in parent.sub.iter().enumerate() {
                    sub = sub.child(render_item(k, it, i, true));
                }
                menu = menu.child(sub);
            }
        }
    }
    Some(menu)
}
