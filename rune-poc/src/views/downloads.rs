//! 下载页（对应原版 `src/views/DownloadsView.vue`）：出口切换、批量操作、概况、任务列表。

use rune::{El, Icon, ScrollSpec, TextStyle, Tx, col, hex, icon, row, text};
use rune_kit::{Kit, SegmentedControl};

use crate::data::{format_relative, DownloadTask};
use crate::icons::{CHECK, CLOCK, FOLDER, PAUSE, PLAY, REFRESH, TRASH, X};
use crate::net::{DlProgress, DlStatus};
use crate::theme::{BtnKind, button, fmt_size};
use crate::App;

fn status_of(task: &DownloadTask) -> (&'static str, u8) {
    // 0 进行中 1 完成 2 失败 3 取消/其他
    match task.status.as_str() {
        "done" => ("已完成", 1),
        "error" | "failed" => ("失败", 2),
        "canceled" | "cancelled" => ("已取消", 3),
        "paused" => ("已暂停", 0),
        "queued" => ("排队中", 0),
        "resolving" => ("解析中", 0),
        "verifying" => ("校验中", 0),
        "copying" => ("写入中", 0),
        _ => ("下载中", 0),
    }
}

fn head(s: &App, k: &Kit) -> El {
    let c = &k.c;
    let lib_name = s
        .settings
        .active_library()
        .map(|l| l.name.clone())
        .unwrap_or_default();
    let sub = if lib_name.is_empty() {
        "队列里的任务会按顺序下载到当前库".to_owned()
    } else {
        format!("队列里的任务会按顺序下载到当前库（{lib_name}）")
    };
    let egress = s.settings.download_egress.clone().unwrap_or_else(|| "follow".to_owned());
    let egress_idx = match egress.as_str() {
        "direct" => 1,
        "proxy" => 2,
        "cdn" => 3,
        _ => 0,
    };
    row()
        .w_full()
        .items_start()
        .justify_between()
        .gap(16.0)
        .mb(14.0)
        .child(
            col()
                .gap(3.0)
                .min_w(0.0)
                .child(
                    text("下载")
                        .font(TextStyle::new(21.0, 650.0).tracking(0.4))
                        .color(c.text_base),
                )
                .child(
                    text(sub)
                        .font(TextStyle::new(12.0, 400.0))
                        .color(c.text_faint),
                ),
        )
        .child(
            row()
                .gap(6.0)
                .center_y()
                .flex_wrap()
                .child(
                    SegmentedControl::new(&["跟随", "直连", "代理", "IP 优选"], Some(egress_idx))
                        .on_pick(|s: &mut App, i, _| {
                            s.settings.download_egress = Some(
                                match i {
                                    1 => "direct",
                                    2 => "proxy",
                                    3 => "cdn",
                                    _ => "follow",
                                }
                                .to_owned(),
                            );
                        })
                        .fit()
                        .build(k)
                        .key("egress"),
                )
                .child(
                    button(k, "全部开始", Some(&PLAY), BtnKind::Ghost, true, |_s, _tx| {}),
                )
                .child(
                    button(k, "全部暂停", Some(&PAUSE), BtnKind::Ghost, true, |_s, _tx| {}),
                )
                .child(button(k, "全部取消", Some(&X), BtnKind::Ghost, true, |_s, _tx| {}))
                .child(
                    button(k, "全部重试", Some(&REFRESH), BtnKind::Ghost, true, |_s, _tx| {}),
                )
                .child(
                    button(
                        k,
                        "清空已完成",
                        Some(&TRASH),
                        BtnKind::Ghost,
                        true,
                        |s: &mut App, _tx: &mut Tx| {
                            s.downloads.retain(|t| t.status != "done");
                        },
                    ),
                ),
        )
}

fn summary(s: &App, k: &Kit) -> El {
    let c = &k.c;
    let done = s.downloads.iter().filter(|t| t.status == "done").count();
    let failed = s
        .downloads
        .iter()
        .filter(|t| matches!(t.status.as_str(), "error" | "failed"))
        .count();
    let active = s.downloads.len() - done - failed;
    let total_bytes: u64 = s
        .downloads
        .iter()
        .filter(|t| t.status == "done")
        .map(|t| t.bytes_total.max(t.bytes_done))
        .sum();
    let sum_item = |label: &str, value: String, danger: bool| -> El {
        col()
            .gap(3.0)
            .px(4.0)
            .child(
                text(label.to_owned())
                    .font(TextStyle::new(11.0, 400.0))
                    .color(c.text_faint),
            )
            .child(
                text(value)
                    .font(TextStyle::new(17.0, 700.0))
                    .color(if danger { hex("#ac261c").unwrap() } else { c.text_base }),
            )
    };
    let mut live = row().center_y().gap(7.0);
    if let Some(dl) = &s.dl {
        if let Ok(st) = dl.lock() {
            if st.status == DlStatus::Running {
                live = live
                    .child(
                        row()
                            .size(7.0, 7.0)
                            .radius(999.0)
                            .fill(hex("#2f9e57").unwrap()),
                    )
                    .child(
                        text(format!("{} · {}/s", st.title, fmt_size(st.speed as u64)))
                            .font(TextStyle::new(11.5, 500.0))
                            .color(c.text_muted)
                            .truncate(),
                    );
            }
        }
    }
    if live.children.is_empty() {
        live = live.child(
            text("空闲")
                .font(TextStyle::new(11.5, 400.0))
                .color(c.text_faint),
        );
    }
    row()
        .key("dl-summary")
        .w_full()
        .center_y()
        .gap(26.0)
        .px(18.0)
        .py(12.0)
        .radius(12.0)
        .fill(c.layer_01)
        .border(1.0, c.border_base)
        .mb(12.0)
        .child(sum_item("进行中", active.to_string(), false))
        .child(sum_item("已完成", done.to_string(), false))
        .child(sum_item("失败", failed.to_string(), failed > 0))
        .child(sum_item("累计下载", fmt_size(total_bytes), false))
        .child(row().w(0.0).grow(1.0))
        .child(live)
}

fn mark(kind: u8, k: &Kit) -> El {
    let c = &k.c;
    let (bg, ic) = match kind {
        1 => (hex("#2f9e57").unwrap(), Some(&CHECK)),
        2 => (hex("#c4392c").unwrap(), Some(&X)),
        _ => (hex("#6d7583").unwrap(), Some(&CLOCK)),
    };
    row()
        .size(24.0, 24.0)
        .radius(7.0)
        .center()
        .fill(bg.alpha(0.12))
        .child(icon(ic.unwrap(), 13.0).color(bg))
        .children(if kind == 3 {
            Some(
                text("")
                    .font(TextStyle::new(1.0, 400.0))
                    .color(c.text_faint),
            )
        } else {
            None
        })
}

fn task_card(task: &DownloadTask, k: &Kit) -> El {
    let c = &k.c;
    let (label, kind) = status_of(task);
    let total = task.bytes_total.max(task.bytes_done);
    let pct = task
        .percent
        .map(|p| (p / 100.0).clamp(0.0, 1.0) as f32)
        .unwrap_or(if total > 0 {
            task.bytes_done as f32 / total as f32
        } else {
            0.0
        });
    let mut head_row = row()
        .center_y()
        .gap(7.0)
        .flex_wrap()
        .child(
            text(task.title.clone())
                .font(TextStyle::new(13.5, 600.0))
                .color(c.text_base)
                .truncate(),
        );
    if let Some(wid) = &task.workshop_id {
        head_row = head_row.child(
            row()
                .px(6.0)
                .py(1.0)
                .radius(5.0)
                .fill(hex("#3478ba").unwrap().alpha(0.1))
                .border(1.0, hex("#3478ba").unwrap().alpha(0.28))
                .child(
                    text(format!("工坊 #{wid}"))
                        .font(TextStyle::new(9.5, 500.0).tracking(0.6))
                        .color(hex("#2b6ca6").unwrap()),
                ),
        );
    }
    if let Some(g) = &task.group_name {
        head_row = head_row.child(
            row()
                .px(6.0)
                .py(1.0)
                .radius(5.0)
                .fill(hex("#c62f24").unwrap().alpha(0.08))
                .border(1.0, hex("#c62f24").unwrap().alpha(0.3))
                .child(
                    text(format!("合集 · {g}"))
                        .font(TextStyle::new(9.5, 500.0))
                        .color(hex("#ac261c").unwrap()),
                ),
        );
    }
    let mut meta_parts = vec![label.to_owned()];
    if total > 0 {
        meta_parts.push(format!("{} / {}", fmt_size(task.bytes_done), fmt_size(total)));
    }
    if let Some(lib) = &task.library_name {
        if !lib.is_empty() {
            meta_parts.push(format!("→ {lib}"));
        }
    }
    if let Some(at) = task.finished_at.or(task.created_at) {
        meta_parts.push(format_relative(Some(at)));
    }
    let mut body = col()
        .w(0.0)
        .grow(1.0)
        .min_w(0.0)
        .gap(5.0)
        .child(head_row)
        .child(
            text(meta_parts.join(" · "))
                .font(TextStyle::new(11.0, 400.0))
                .color(c.text_faint)
                .truncate(),
        );
    if let Some(err) = &task.error {
        body = body.child(
            text(err.clone())
                .font(TextStyle::new(11.0, 400.0))
                .color(hex("#ac261c").unwrap())
                .wrap(),
        );
    }
    let tone = match kind {
        1 => hex("#2f9e57").unwrap(),
        2 => hex("#c4392c").unwrap(),
        _ => hex("#c62f24").unwrap(),
    };
    let bar = row()
        .w_full()
        .h(4.0)
        .radius(999.0)
        .fill(hex("#16191f").unwrap().alpha(0.06))
        .child(
            row()
                .h(4.0)
                .radius(999.0)
                .fill(tone)
                .w(0.0)
                .grow(pct.max(0.0001)),
        );
    col()
        .key(format!("dl-task-{}", task.key))
        .w_full()
        .gap(8.0)
        .px(14.0)
        .py(12.0)
        .radius(12.0)
        .fill(c.layer_01)
        .border(1.0, c.border_base)
        .child(row().w_full().gap(10.0).center_y().child(mark(kind, k)).child(body))
        .child(bar)
}

fn live_card(st: &DlProgress, k: &Kit) -> El {
    let c = &k.c;
    let pct = if st.total > 0 {
        (st.done as f64 / st.total as f64).clamp(0.0, 1.0) as f32
    } else {
        0.0
    };
    let (label, tone) = match st.status {
        DlStatus::Running => (format!("下载中 {:.0}% · {}/s", pct * 100.0, fmt_size(st.speed as u64)), hex("#c62f24").unwrap()),
        DlStatus::Done => (format!("已完成 · {}", fmt_size(st.done)), hex("#2f9e57").unwrap()),
        DlStatus::Failed => (
            format!("失败：{}", st.error.clone().unwrap_or_default()),
            hex("#c4392c").unwrap(),
        ),
        DlStatus::Canceled => ("已取消".to_owned(), hex("#6d7583").unwrap()),
    };
    col()
        .key("dl-live")
        .w_full()
        .gap(8.0)
        .px(14.0)
        .py(12.0)
        .radius(12.0)
        .fill(c.layer_01)
        .border(1.0, hex("#c62f24").unwrap().alpha(0.3))
        .child(
            row()
                .w_full()
                .center_y()
                .gap(8.0)
                .child(
                    text(st.title.clone())
                        .font(TextStyle::new(13.5, 600.0))
                        .color(c.text_base)
                        .truncate(),
                )
                .child(
                    text(format!("工坊 #{}", st.id))
                        .font(TextStyle::new(10.0, 500.0))
                        .color(hex("#2b6ca6").unwrap()),
                )
                .child(row().w(0.0).grow(1.0))
                .child(
                    text(label)
                        .font(TextStyle::new(11.5, 500.0))
                        .color(tone),
                ),
        )
        .child(
            row()
                .w_full()
                .h(4.0)
                .radius(999.0)
                .fill(hex("#16191f").unwrap().alpha(0.06))
                .child(
                    row()
                        .h(4.0)
                        .radius(999.0)
                        .fill(tone)
                        .w(0.0)
                        .grow(pct.max(0.0001)),
                ),
        )
        .child(
            text(format!(
                "{} / {}",
                fmt_size(st.done),
                if st.total > 0 { fmt_size(st.total) } else { "未知大小".to_owned() }
            ))
            .font(TextStyle::new(11.0, 400.0))
            .color(c.text_faint),
        )
}

pub fn downloads_view(s: &App, k: &Kit) -> El {
    let c = &k.c;
    let mut list = col().w_full().gap(8.0);
    if let Some(dl) = &s.dl {
        if let Ok(st) = dl.lock() {
            list = list.child(live_card(&st, k));
        }
    }
    for task in s.downloads.iter().rev() {
        list = list.child(task_card(task, k));
    }
    if s.dl.is_none() && s.downloads.is_empty() {
        list = list.child(
            col()
                .w_full()
                .h(220.0)
                .center()
                .gap(6.0)
                .child(
                    text("还没有下载任务")
                        .font(TextStyle::new(13.5, 600.0))
                        .color(c.text_muted),
                )
                .child(
                    text("去「工坊」解析链接，或点开首页的「从工坊下载」")
                        .font(TextStyle::new(11.5, 400.0))
                        .color(c.text_faint),
                ),
        );
    }
    let _ = &FOLDER;
    col()
        .key("downloads-view")
        .w_full()
        .h_full()
        .grow(1.0)
        .min_h(0.0)
        .gradient(hex("#fcfdfe").unwrap(), hex("#f5f7fa").unwrap())
        .px(26.0)
        .pt(22.0)
        .pb(26.0)
        .child(head(s, k))
        .child(summary(s, k))
        .child(
            col()
                .key("dl-scroll")
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .scroll(ScrollSpec {
                    stick_bottom: false,
                })
                .pb(8.0)
                .child(list),
        )
}
