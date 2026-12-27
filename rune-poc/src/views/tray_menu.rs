//! 自绘托盘菜单（对齐主线 `src/TrayMenu.vue` + `src-tauri/src/tray.rs`）。
//!
//! 主线不用系统原生菜单，而是「透明无边框小窗 + 同一套主题变量」画五项菜单。
//! Rune 的托盘 API 只提供原生菜单，但 Windows 下 `TrayEvent::MenuOpened` 会在
//! 弹出原生菜单之前触发；把原生菜单留空，改在回调里打开这个 156×194 的
//! 无边框共享窗口，就能拿到同一套主题色、图标、行高和分隔线。
//!
//! 卡片尺寸严格对齐主线：5 行 × 33px + 3 处 2px 间距 + 分隔线 9px +
//! 内边距 12 + 边框 2 = 194，宽 156。
//!
//! 注意：当前 Rune 的 Windows 共享窗口开启 `transparent(true)` 会触发主线程栈溢出
//! （DirectComposition 切换 PreMultiplied alpha），所以这里用不透明主题面板，
//! 不追求圆角外的透明投影余量。

use rune::{Cx, El, TextStyle, col, el, icon, row, text};

use crate::icons::{EYE, LIBRARY, PLAY, POWER, REFRESH};
use crate::theme;
use crate::App;

/// 与主线 `tray.rs` 的 CARD_W / CARD_H 一致（逻辑点）。
pub const CARD_W: f32 = 156.0;
pub const CARD_H: f32 = 194.0;
pub const WIN_W: f32 = CARD_W;
pub const WIN_H: f32 = CARD_H;

const ITEMS: [(&str, &str, &rune::Icon, bool); 5] = [
    ("show", "显示窗口", &EYE, false),
    ("game", "打开游戏", &PLAY, false),
    ("library", "打开 MOD 库", &LIBRARY, false),
    ("restart", "重启程序", &REFRESH, false),
    ("quit", "退出", &POWER, true),
];

/// 托盘小窗的视图函数。
pub fn tray_menu_view(s: &App, _cx: &mut Cx<App>) -> El {
    let t = theme::cur();
    let mut card = col()
        .w(WIN_W)
        .h(WIN_H)
        .padding(6.0)
        .fill(t.panel)
        .border(1.0, if t.wuli { t.border_strong } else { t.border });

    for (i, (action, label, ico, danger)) in ITEMS.iter().enumerate() {
        if *danger {
            // 分隔线：主线 `.sep { height:1px; margin:4px 9px; }`
            card = card.child(
                el()
                    .h(1.0)
                    .mx(9.0)
                    .my(4.0)
                    .fill(t.line_soft),
            );
        }
        let hovered = s.tray_menu_hover == Some(*action);
        let mut it = row()
            .h(33.0)
            .px(9.0)
            .gap(9.0)
            .center_y()
            .radius(if t.wuli { 10.0 } else { 6.0 })
            .cursor(rune::Cursor::Pointer)
            .label(*label)
            .on_press({
                let action = *action;
                move |s: &mut App, tx: &mut rune::Tx| {
                    crate::tray::hide_menu();
                    s.tray_action(action, tx);
                }
            })
            .on_hover_change({
                let action = *action;
                move |s: &mut App, hovering, _tx| {
                    s.tray_menu_hover = if hovering { Some(action) } else { None };
                }
            })
            .child(
                icon(*ico, 14.0).color(if hovered && !*danger {
                    t.accent
                } else if hovered && *danger {
                    t.danger
                } else {
                    t.text3
                }),
            )
            .child(
                text(label.to_string())
                    .font(TextStyle::new(13.0, 400.0))
                    .color(if hovered && !*danger {
                        t.text
                    } else if *danger {
                        t.danger_text
                    } else {
                        t.text2
                    }),
            );
        if hovered {
            it = it.fill(if *danger { t.danger_soft } else { t.hover });
        }
        card = card.child(if (1..ITEMS.len() - 1).contains(&i) {
            it.mb(2.0)
        } else {
            it
        });
    }

    card
}
