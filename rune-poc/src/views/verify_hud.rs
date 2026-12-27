//! 单条校验进度浮层（对应主线 `src/components/VerifyHud.vue`）。
//!
//! 右下角 322px 卡片：阶段名 + 真实百分比 + 进度条；完成后显示结论并停留 2.6 秒，
//! 失败停留 7 秒；点右上角收起只影响显示，后台校验继续跑。

use rune::{Color, El, TextStyle, Tx, col, el, icon, row, text};

use crate::audit::{self, OneVerifyState};
use crate::icons::{ALERT, CHECK, X};
use crate::theme::tok;
use crate::App;

/// 浮层是否还该显示：由 `main.rs::poll` 在完成后按 TTL 收拾
pub fn active(st: &OneVerifyState, now_ms: u64) -> bool {
    if st.status == 0 {
        return st.running || st.step > 0;
    }
    let ttl = if st.status == 2 { 7000 } else { 2600 };
    st.ended_at == 0 || now_ms.saturating_sub(st.ended_at) < ttl
}

pub fn verify_hud(s: &App) -> Option<El> {
    if s.verify_hud_dismissed {
        return None;
    }
    let st = audit::one_state().lock().ok()?.clone();
    if !active(&st, crate::data::now_millis()) {
        return None;
    }
    let status = st.status;
    let (border, mark_bg, mark_fg, fill) = match status {
        1 => (tok::ok(), tok::ok().alpha(0.14), tok::ok_text(), tok::ok()),
        2 => (tok::danger(), tok::danger().alpha(0.14), tok::danger_text(), tok::danger()),
        _ => (tok::border_strong(), tok::accent_soft(), tok::accent_text(), tok::accent()),
    };
    let title = if st.title.trim().is_empty() {
        "校验 MOD".to_owned()
    } else if status == 2 {
        "校验失败".to_owned()
    } else {
        "校验 MOD".to_owned()
    };

    let mut mark = row().size(18.0, 18.0).center().radius(6.0).fill(mark_bg);
    if status == 0 {
        mark = mark.child(
            el().size(6.0, 6.0).radius(999.0).fill(tok::accent()),
        );
    } else {
        let ic = if status == 2 { &ALERT } else { &CHECK };
        mark = mark.child(icon(ic, 12.0).color(mark_fg));
    }

    let stage = if status == 0 {
        let mut t = String::new();
        if st.step > 0 {
            t.push_str(&format!("{}/{} · ", st.step, st.steps.max(1)));
        }
        t.push_str(&st.label);
        if !st.message.is_empty() {
            t.push_str(&format!(" · {}", st.message));
        }
        t
    } else if !st.message.is_empty() {
        st.message.clone()
    } else {
        st.label.clone()
    };

    let card = col()
        .key("verify-hud")
        .w(322.0)
        .pin(None, None, Some(18.0), Some(18.0))
        .px(12.0)
        .py(11.0)
        .gap(0.0)
        .radius(12.0)
        .fill(crate::theme::cur().toast_bg)
        .border(1.0, border)
        .box_shadow(rune::Shadow {
            x: 0.0,
            y: 10.0,
            blur: 28.0,
            spread: 0.0,
            color: tok::shadow().alpha(0.2),
            inset: false,
        })
        .child(
            row()
                .w_full()
                .center_y()
                .gap(7.0)
                .child(mark)
                .child(
                    text(title)
                        .font(TextStyle::new(12.5, 600.0))
                        .color(tok::text()),
                )
                .child(
                    row()
                        .size(20.0, 20.0)
                        .center()
                        .radius(6.0)
                        .hover_fill(tok::hover())
                        .cursor(rune::Cursor::Pointer)
                        .label("收起校验进度（校验继续跑）".to_owned())
                        .on_press(|s: &mut App, _tx: &mut Tx| s.verify_hud_dismissed = true)
                        .child(icon(&X, 12.0).color(tok::text3())),
                ),
        )
        .child(
            text(st.title.clone())
                .font(TextStyle::new(12.0, 400.0))
                .color(tok::text())
                .mt(7.0)
                .truncate(),
        )
        .child(
            el()
                .w_full()
                .h(5.0)
                .mt(8.0)
                .radius(999.0)
                .fill(tok::panel3())
                .child(
                    el()
                        .w(((st.percent as f32) / 100.0 * 298.0).max(1.0))
                        .h(5.0)
                        .radius(999.0)
                        .fill(fill),
                ),
        )
        .child(
            row()
                .w_full()
                .mt(7.0)
                .center_y()
                .gap(8.0)
                .child(
                    text(stage)
                        .font(TextStyle::new(11.0, 400.0))
                        .color(tok::text3())
                        .grow(1.0)
                        .min_w(0.0)
                        .truncate(),
                )
                .child(
                    text(if status == 0 {
                        format!("{}%", st.percent)
                    } else {
                        String::new()
                    })
                    .font(TextStyle::new(10.5, 400.0).mono())
                    .color(tok::text2()),
                ),
        );
    Some(card)
}

#[allow(dead_code)]
fn _color(_: Color) {}
