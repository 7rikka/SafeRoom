//! 右下角在线更新横幅（对应主线 `UpdateBanner.vue`）：下载进度、安装并重启、错误提示。

use rune::{El, Shadow, TextStyle, Tx, col, el, icon, row, text};
use rune_kit::Kit;

use crate::icons::{ALERT, CHECK, DOWNLOAD, PLAY, X};
use crate::theme::{BtnKind, button, fmt_size, tok};
use crate::App;

pub fn update_banner(s: &App, k: &Kit) -> Option<El> {
    let b = s.update_banner.as_ref()?;
    let c = &k.c;
    let mut body = col().w(292.0).gap(8.0).px(14.0).py(12.0).radius(12.0)
        .fill(tok::panel())
        .border(1.0, tok::border_strong())
        .box_shadow(Shadow {
            x: 0.0,
            y: 12.0,
            blur: 36.0,
            spread: 0.0,
            color: tok::shadow().alpha(0.24),
            inset: false,
        });
    let (ic, title) = match b.phase {
        1 => (&CHECK, "更新包已下载完成"),
        2 => (&ALERT, "更新失败"),
        3 => (&PLAY, "正在安装…"),
        _ => (&DOWNLOAD, "SafeRoom 更新"),
    };
    body = body.child(
        row()
            .w_full()
            .center_y()
            .justify_between()
            .gap(8.0)
            .child(
                row()
                    .center_y()
                    .gap(7.0)
                    .child(icon(ic, 15.0).color(tok::accent_text()))
                    .child(
                        text(title.to_owned())
                            .font(TextStyle::new(12.5, 650.0))
                            .color(c.text_base),
                    ),
            )
            .child(
                row()
                    .size(22.0, 22.0)
                    .center()
                    .radius(5.0)
                    .hover_fill(c.hover)
                    .cursor(rune::Cursor::Pointer)
                    .label("收起".to_owned())
                    .on_press(|s: &mut App, _tx: &mut Tx| s.dismiss_update_banner())
                    .child(icon(&X, 13.0).color(c.text_faint)),
            ),
    );
    match b.phase {
        0 => {
            let pct = if b.total > 0 {
                ((b.done as f64 / b.total as f64) * 100.0).round().min(100.0) as u32
            } else {
                0
            };
            body = body.child(
                el()
                    .w_full()
                    .h(5.0)
                    .radius(3.0)
                    .fill(tok::accent_soft())
                    .child(
                        el()
                            .w((pct as f32 / 100.0) * 264.0)
                            .h(5.0)
                            .radius(3.0)
                            .fill(tok::accent()),
                    ),
            );
            let mut line = format!("{pct}%");
            if b.total > 0 {
                line.push_str(&format!(" · {} / {}", fmt_size(b.done), fmt_size(b.total)));
            }
            body = body.child(
                text(line)
                    .font(TextStyle::new(10.5, 400.0))
                    .color(c.text_muted),
            );
        }
        1 => {
            body = body.child(
                text("下载完成，安装程序会关掉当前窗口再开始。".to_owned())
                    .font(TextStyle::new(10.5, 400.0))
                    .color(c.text_muted),
            ).child(
                row()
                    .w_full()
                    .justify_end()
                    .gap(8.0)
                    .child(
                        button(k, "稍后", None, BtnKind::Ghost, true, |s: &mut App, _tx: &mut Tx| {
                            s.dismiss_update_banner()
                        }),
                    )
                    .child(
                        button(
                            k,
                            "安装并重启",
                            Some(&PLAY),
                            BtnKind::Primary,
                            true,
                            |s: &mut App, _tx: &mut Tx| s.install_app_update(),
                        ),
                    ),
            );
        }
        2 => {
            body = body.child(
                text(b.error.clone().unwrap_or_default())
                    .font(TextStyle::new(10.5, 400.0))
                    .color(tok::danger_text()),
            ).child(
                row()
                    .w_full()
                    .justify_end()
                    .child(
                        button(k, "知道了", None, BtnKind::Normal, true, |s: &mut App, _tx: &mut Tx| {
                            s.dismiss_update_banner()
                        }),
                    ),
            );
        }
        _ => {}
    }
    Some(
        el()
            .key("update-banner")
            .pin(None, None, Some(18.0), Some(18.0))
            .child(body),
    )
}
