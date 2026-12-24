//! 下载页（对应原版 `src/views/DownloadsView.vue`）：出口切换、批量操作、概况、任务列表。

use rune::{
    Anim, Color, Curve, Easing, El, Icon, Live, ScrollSpec, Shadow, TextStyle, Tx, col, el, hex,
    icon, row, text,
};
use rune_kit::Kit;

use crate::data::{format_relative, DownloadTask};
use crate::icons::{
    ALERT, CHECK, DOWNLOAD, FOLDER, PAUSE, PLAY, REFRESH, TRASH, VPK, WORKSHOP, X,
};
use crate::dlq;
use crate::theme::{BtnKind, button, fmt_size};
use crate::App;

fn faint_c() -> Color {
    crate::theme::tok::text3()
}
fn text2_c() -> Color {
    crate::theme::tok::text2()
}
fn border_c() -> Color {
    crate::theme::tok::border()
}

/// 原版 `statusText`
fn status_text(task: &DownloadTask) -> &'static str {
    match task.status.as_str() {
        "queued" => "排队中",
        "resolving" => "解析直链",
        "downloading" => "下载中",
        "copying" => "本地复制",
        "verifying" => "校验文件",
        "grouping" => "整个合集下载",
        "paused" => "已暂停",
        "done" => "已完成",
        "canceled" | "cancelled" => {
            if task.message.as_deref().unwrap_or("").contains("中断") {
                "已中断"
            } else {
                "已取消"
            }
        }
        _ => "失败",
    }
}

/// 状态徽章配色（返回 文字色 / 底色 / 边框色）
fn status_colors(status: &str) -> (Color, Color, Color) {
    match status {
        "done" => (
            crate::theme::tok::ok_text(),
            crate::theme::tok::ok().alpha(0.12),
            crate::theme::tok::ok().alpha(0.32),
        ),
        "error" | "failed" => (
            crate::theme::tok::accent_text(),
            crate::theme::tok::danger().alpha(0.09),
            crate::theme::tok::danger().alpha(0.28),
        ),
        "paused" => (
            crate::theme::tok::warn_text(),
            crate::theme::tok::warn().alpha(0.14),
            crate::theme::tok::warn().alpha(0.32),
        ),
        "verifying" | "resolving" => (
            crate::theme::tok::info_text(),
            crate::theme::tok::info().alpha(0.10),
            crate::theme::tok::info().alpha(0.28),
        ),
        _ => (text2_c(), crate::theme::tok::text().alpha(0.045), border_c()),
    }
}

/// 原版全局 `.chip`（高 22，px 8，字号 11.5，字距 0.2）
fn chip(label: &str, fg: Color, bg: Color, border: Color) -> El {
    row()
        .h(22.0)
        .px(8.0)
        .center_y()
        .radius(999.0)
        .fill(bg)
        .border(1.0, border)
        .child(
            text(label.to_owned())
                .font(TextStyle::new(11.5, 500.0).lh(13.75).tracking(0.2))
                .color(fg),
        )
}

/// 原版 `.chip.ws / .chip.cdn / .chip.proxy / .chip.direct`（字 9.5，px 6）
fn chip_sm(label: &str, fg: Color, bg: Color, border: Color, tracking: f32) -> El {
    row()
        .h(22.0)
        .px(6.0)
        .center_y()
        .radius(999.0)
        .fill(bg)
        .border(1.0, border)
        .child(
            text(label.to_owned())
                .font(TextStyle::new(9.5, 500.0).lh(11.88).tracking(tracking))
                .color(fg),
        )
}

fn ws_chip() -> El {
    chip_sm(
        "创意工坊",
        crate::theme::tok::info_text(),
        crate::theme::tok::info().alpha(0.10),
        crate::theme::tok::info().alpha(0.28),
        0.6,
    )
}

fn egress_chip(task: &DownloadTask) -> El {
    if let Some(ip) = task.cdn_ip.as_deref().filter(|s| !s.is_empty()) {
        let label = match task.cdn_geo.as_deref().filter(|s| !s.is_empty()) {
            Some(geo) => format!("节点 {geo} · {ip}"),
            None => format!("节点 {ip}"),
        };
        return chip_sm(
            &label,
            crate::theme::tok::ok_text(),
            crate::theme::tok::ok().alpha(0.12),
            crate::theme::tok::ok().alpha(0.32),
            0.4,
        );
    }
    if task.proxy.as_deref().map(|s| !s.is_empty()).unwrap_or(false) {
        return chip_sm(
            "代理",
            crate::theme::tok::accent_text(),
            crate::theme::tok::accent().alpha(0.08),
            crate::theme::tok::accent().alpha(0.3),
            0.4,
        );
    }
    if task.cdn == Some(true) {
        return chip_sm(
            "IP 优选",
            crate::theme::tok::ok_text(),
            crate::theme::tok::ok().alpha(0.12),
            crate::theme::tok::ok().alpha(0.32),
            0.4,
        );
    }
    chip_sm(
        "直连",
        faint_c(),
        crate::theme::tok::text().alpha(0.028),
        crate::theme::tok::border_strong(),
        0.4,
    )
}

/// 原版 `.btn.btn-ghost.btn-sm`（带禁用态）
fn ghost_btn(
    label: &str,
    ic: &'static Icon,
    disabled: bool,
    danger: bool,
    press: impl Fn(&mut App, &mut Tx) + 'static,
) -> El {
    let fg = if disabled {
        faint_c()
    } else if danger {
        crate::theme::tok::accent_text()
    } else {
        text2_c()
    };
    let mut b = row()
        .h(28.0)
        .px(10.5)
        .gap(7.0)
        .center_y()
        .radius(8.0)
        .label(label.to_owned())
        .child(icon(ic, 14.0).color(fg))
        .child(
            text(label.to_owned())
                .font(TextStyle::new(12.5, 500.0).lh(15.63))
                .color(fg),
        );
    if disabled {
        b = b.opacity(0.45);
    } else {
        b = b
            .cursor(rune::Cursor::Pointer)
            .hover_fill(crate::theme::tok::text().alpha(0.05))
            .on_press(press);
    }
    b
}

fn sep_line() -> El {
    el().w(1.0).h(16.0).mx(5.0).fill(border_c())
}

/// 秒数 → 人话（对应原版 `humanEta`）
fn human_eta(seconds: u64) -> String {
    if seconds == 0 {
        return "即将完成".to_owned();
    }
    if seconds < 60 {
        return format!("{seconds} 秒");
    }
    let m = seconds / 60;
    if m < 60 {
        return format!("{} 分 {} 秒", m, seconds % 60);
    }
    format!("{} 小时 {} 分", m / 60, m % 60)
}

/// 完成任务的平均速度与耗时（对应原版 `doneStat`）
fn done_stat(task: &DownloadTask) -> String {
    let (Some(start), Some(end)) = (task.started_at, task.finished_at) else {
        return String::new();
    };
    if end <= start {
        return String::new();
    }
    let secs = (end - start) / 1000;
    if secs == 0 {
        return String::new();
    }
    let bytes = task.bytes_done.max(task.bytes_total);
    if bytes == 0 {
        return String::new();
    }
    format!(
        "平均 {}/s · 用时 {}",
        fmt_size(bytes / secs),
        human_eta(secs)
    )
}

/// 下载出口分段控件（对齐 master `.seg` + `SlideThumb`，带滑动效果）
fn egress_seg(s: &App, k: &Kit) -> El {
    let eg = s
        .settings
        .download_egress
        .clone()
        .unwrap_or_else(|| "follow".to_owned());
    let idx = match eg.as_str() {
        "direct" => 1,
        "proxy" => 2,
        "cdn" => 3,
        _ => 0,
    };
    let labels = ["跟随", "直连", "代理", "IP 优选"];
    let anim = Anim::new(Curve::tween(0.24, Easing::cubic(0.32, 0.72, 0.28, 1.0)));
    let thumb_off = s.egress_thumb_off.smooth_with(anim);
    let thumb_w = s.egress_thumb_w.smooth_with(anim);
    let t = crate::theme::cur();
    let seg = row()
        .key("egress")
        .h(33.0)
        .gap(3.0)
        .px(3.0)
        .py(3.0)
        .radius(8.0)
        .fill(crate::theme::tok::fill())
        .border(1.0, border_c())
        .child(
            el()
                .key("egress-thumb-anchor")
                .pin(Some(0.0), Some(3.0), None, None)
                .size(0.0, 26.0)
                .on_layout_tx(|s: &mut App, r, tx| {
                    s.egress_anchor_x = Some(r[0]);
                    s.sync_egress_thumb(false);
                    tx.live_only();
                })
                .child(
                    el()
                        .key("egress-thumb")
                        .h(26.0)
                        .live_width(thumb_w)
                        .live_offset(thumb_off)
                        .radius(6.0)
                        .fill(t.seg_active)
                        .box_shadow(Shadow {
                            x: 0.0,
                            y: 1.0,
                            blur: 3.0,
                            spread: 0.0,
                            color: t.shadow.alpha(0.10),
                            inset: false,
                        })
                        .box_shadow(Shadow {
                            x: 0.0,
                            y: 0.0,
                            blur: 0.0,
                            spread: 1.0,
                            color: t.accent_line,
                            inset: true,
                        }),
                ),
        );
    let mut seg = seg;
    for (i, label) in labels.iter().enumerate() {
        let active = i == idx;
        let fg = if active {
            t.accent_text
        } else {
            faint_c()
        };
        let mut b = row()
            .h(26.0)
            .px(10.0)
            .center_y()
            .radius(6.0)
            .cursor(rune::Cursor::Pointer)
            .label(format!("下载出口 · {label}"))
            .on_layout_tx(move |s: &mut App, r, tx| {
                s.egress_items_rect[i] = r;
                s.sync_egress_thumb(false);
                tx.live_only();
            })
            .on_press(move |s: &mut App, _tx: &mut Tx| {
                s.settings.download_egress = Some(
                    match i {
                        1 => "direct",
                        2 => "proxy",
                        3 => "cdn",
                        _ => "follow",
                    }
                    .to_owned(),
                );
                s.sync_egress_thumb(false);
            })
            .child(
                text((*label).to_owned())
                    .font(TextStyle::new(11.5, if active { 500.0 } else { 400.0 }).lh(13.75))
                    .color(fg),
            );
        if !active {
            b = b.hover_fill(crate::theme::tok::text().alpha(0.05));
        }
        seg = seg.child(b);
    }
    let _ = k;
    seg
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
    let paused = 0usize;
    let active = s.dlq.active_count();
    let retryable = s
        .downloads
        .iter()
        .filter(|t| matches!(t.status.as_str(), "error" | "failed" | "canceled" | "cancelled"))
        .count();
    let history = s
        .downloads
        .iter()
        .filter(|t| !crate::data::download_active(&t.status))
        .count();
    row()
        .w_full()
        .items_start()
        .justify_between()
        .gap(16.0)
        .mb(16.0)
        .child(
            col()
                .gap(4.0)
                .min_w(0.0)
                .child(
                    text("下载")
                        .font(TextStyle::new(21.0, 700.0).lh(28.06).tracking(0.4))
                        .color(c.text_base),
                )
                .child(
                    text(sub)
                        .font(TextStyle::new(12.0, 400.0).lh(15.81))
                        .color(c.text_faint),
                ),
        )
        .child(
            row()
                .gap(4.0)
                .center_y()
                .flex_wrap()
                .child(egress_seg(s, k))
                .child(sep_line())
                .child(ghost_btn(
                    "全部开始",
                    &PLAY,
                    paused == 0,
                    false,
                    |s: &mut App, _tx: &mut Tx| {
                        s.toast_info("队列里没有暂停中的任务");
                    },
                ))
                .child(ghost_btn(
                    "全部暂停",
                    &PAUSE,
                    active == 0 && paused == 0,
                    false,
                    |s: &mut App, _tx: &mut Tx| {
                        s.toast_info("队列会自动依次下载，暂不支持暂停；可用「全部取消」取消全部任务");
                    },
                ))
                .child(ghost_btn(
                    "全部取消",
                    &X,
                    active == 0 && paused == 0,
                    true,
                    |s: &mut App, _tx: &mut Tx| {
                        s.cancel_all_downloads();
                    },
                ))
                .child(sep_line())
                .child(ghost_btn(
                    "全部重试",
                    &REFRESH,
                    retryable == 0,
                    false,
                    |s: &mut App, _tx: &mut Tx| {
                        s.toast_info("请点失败任务右侧的「重试」重新下载");
                    },
                ))
                .child(ghost_btn(
                    "清空已完成",
                    &TRASH,
                    history == 0,
                    false,
                    |s: &mut App, _tx: &mut Tx| {
                        s.open_clear_downloads_confirm();
                    },
                )),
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
    let active = s.dlq.active_count();
    let total_bytes: u64 = s
        .downloads
        .iter()
        .filter(|t| t.status == "done")
        .map(|t| t.bytes_total.max(t.bytes_done))
        .sum();
    let sum_item = |label: &str, value: String, danger: bool| -> El {
        col()
            .gap(2.0)
            .min_w(62.0)
            .child(
                text(label.to_owned())
                    .font(TextStyle::new(10.5, 400.0).lh(13.78).tracking(0.4))
                    .color(c.text_faint),
            )
            .child(
                text(value)
                    .font(TextStyle::new(17.0, 700.0).lh(22.45))
                    .color(if danger {
                        crate::theme::tok::accent_text()
                    } else {
                        c.text_base
                    }),
            )
    };
    let snap = s.dlq.snapshot();
    let mut live = row().center_y().gap(7.0);
    let live_text: Option<(String, Color)> = if let Some(t) =
        snap.iter().find(|t| t.status == dlq::Status::Downloading)
    {
        Some((
            format!("{} · {}/s", t.title, fmt_size(t.speed as u64)),
            crate::theme::tok::ok(),
        ))
    } else if let Some(t) = snap.iter().find(|t| t.status == dlq::Status::Resolving) {
        Some((
            format!("{} · 解析直链…", t.title),
            crate::theme::tok::info(),
        ))
    } else if let Some(t) = snap.iter().find(|t| t.status == dlq::Status::Copying) {
        Some((
            format!("{} · 写入库目录…", t.title),
            crate::theme::tok::info(),
        ))
    } else if active > 0 {
        let head_title = snap
            .iter()
            .find(|t| t.status == dlq::Status::Queued)
            .map(|t| t.title.clone());
        let msg = match head_title {
            Some(ti) => format!("{active} 个任务排队中 · 队首：{ti}"),
            None => format!("{active} 个任务进行中"),
        };
        Some((msg, crate::theme::tok::text3()))
    } else {
        None
    };
    match live_text {
        Some((msg, col)) => {
            live = live
                .child(
                    row()
                        .size(7.0, 7.0)
                        .radius(999.0)
                        .fill(col)
                        .box_shadow(Shadow {
                            x: 0.0,
                            y: 0.0,
                            blur: 0.0,
                            spread: 3.0,
                            color: col.alpha(0.12),
                            inset: false,
                        }),
                )
                .child(
                    text(msg)
                        .font(TextStyle::new(11.5, 500.0).lh(15.3))
                        .color(c.text_muted)
                        .truncate(),
                );
        }
        None => {
            live = live.child(
                text("空闲")
                    .font(TextStyle::new(11.5, 400.0).lh(15.3))
                    .color(c.text_faint),
            );
        }
    }
    row()
        .key("dl-summary")
        .w_full()
        .center_y()
        .gap(26.0)
        .px(16.0)
        .py(12.5)
        .radius(12.0)
        .fill(c.layer_01)
        .border(1.0, border_c())
        .mb(18.0)
        .child(sum_item("进行中", active.to_string(), false))
        .child(sum_item("已完成", done.to_string(), false))
        .child(sum_item("失败", failed.to_string(), failed > 0))
        .child(sum_item("累计下载", fmt_size(total_bytes), false))
        .child(row().w(0.0).grow(1.0))
        .child(live)
}

fn hsl_hex(h: f32, s: f32, l: f32) -> String {
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let hp = ((h % 360.0) + 360.0) % 360.0 / 60.0;
    let x = c * (1.0 - (hp % 2.0 - 1.0).abs());
    let (r1, g1, b1) = match hp as i32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = l - c / 2.0;
    let to = |v: f32| ((v + m).clamp(0.0, 1.0) * 255.0).round() as u8;
    format!("#{:02x}{:02x}{:02x}", to(r1), to(g1), to(b1))
}

/// 任务缩略图本地缓存目录（与 master 共用 AppData，独立子目录避免干扰）
pub fn dl_thumb_cache_dir() -> std::path::PathBuf {
    std::env::var_os("LOCALAPPDATA")
        .map(std::path::PathBuf::from)
        .unwrap_or_default()
        .join("com.saferoom.app")
        .join("rune-thumbs")
}

/// URL → 稳定缓存文件名（FNV-1a 64 位）
pub fn dl_thumb_key(url: &str) -> String {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in url.as_bytes() {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    format!("{h:016x}")
}

/// 64×64 任务缩略图：优先用任务自带的工坊封面字节，再找库里对应 MOD 的封面，最后色相兜底
fn task_thumb(task: &DownloadTask, s: &App, mark: Option<(u8, Color)>, queue_no: Option<usize>) -> El {
    let wid = task
        .collection_id
        .as_deref()
        .or(task.workshop_id.as_deref())
        .unwrap_or("");
    let img = task
        .thumb
        .as_deref()
        .and_then(|url| {
            let key = format!("dl-{url}");
            let mut st = s.store.lock().ok()?;
            if let Some(hit) = st.thumb_bytes(&key, None, 64.0) {
                return Some(hit);
            }
            let path = dl_thumb_cache_dir().join(format!("{}.jpg", dl_thumb_key(url)));
            let bytes = std::fs::read(path).ok()?;
            st.thumb_bytes(&key, Some(&bytes), 64.0)
        })
        .or_else(|| {
            s.mods
                .iter()
                .find(|m| !m.archived && m.workshop_id == wid)
                .and_then(|m| {
                    s.store
                        .lock()
                        .ok()
                        .and_then(|mut st| st.thumb(&m.key, m.cover.as_deref(), 128.0))
                })
        });
    let hue = {
        let mut h: u32 = 0;
        for u in task.title.encode_utf16() {
            h = (h.wrapping_mul(31).wrapping_add(u as u32)) % 360;
        }
        h as f32
    };
    let c1 = hex(&hsl_hex(hue, 0.42, 0.62)).unwrap().alpha(0.28);
    let c2 = hex(&hsl_hex(hue + 40.0, 0.38, 0.52)).unwrap().alpha(0.16);
    let mut thumb = el()
        .w(64.0)
        .h(64.0)
        .radius(9.0)
        .clip_rounded(9.0)
        .border(1.0, border_c())
        .gradient(c1, c2);
    if let Some(im) = img {
        thumb = thumb.pixels_fit(im.pixels(), rune::SurfaceFit::Fill);
    } else {
        thumb = thumb.center().child(icon(&VPK, 20.0).color(faint_c().alpha(0.75)));
    }
    if let Some((kind, color)) = mark {
        let ic = match kind {
            1 => &CHECK,
            2 => &ALERT,
            _ => &X,
        };
        thumb = thumb.child(
            row()
                .pin(None, None, Some(4.0), Some(4.0))
                .size(18.0, 18.0)
                .radius(999.0)
                .fill(color)
                .center()
                .child(icon(ic, 12.0).color(Color::WHITE)),
        );
    }
    if let Some(no) = queue_no {
        thumb = thumb.child(
            row()
                .pin(Some(4.0), None, None, Some(4.0))
                .px(5.0)
                .py(1.0)
                .radius(4.0)
                .fill(Color::srgb_u8(18, 22, 30).alpha(0.6))
                .child(
                    text(format!("#{no}"))
                        .font(TextStyle::new(9.5, 700.0).lh(11.88))
                        .color(Color::WHITE),
                ),
        );
    }
    thumb
}

/// 工坊 id 小药丸（可点，去工坊解析）
fn id_link(task: &DownloadTask) -> Option<El> {
    let id = task
        .collection_id
        .as_deref()
        .or(task.workshop_id.as_deref())
        .filter(|s| !s.is_empty())?
        .to_owned();
    let id2 = id.clone();
    Some(
        row()
            .px(7.0)
            .py(1.0)
            .radius(6.0)
            .fill(crate::theme::tok::accent().alpha(0.08))
            .border(1.0, crate::theme::tok::accent().alpha(0.3))
            .cursor(rune::Cursor::Pointer)
            .hover_border(crate::theme::tok::accent_text())
            .label(format!("在工坊里解析 #{id}"))
            .on_press(move |s: &mut App, tx: &mut Tx| {
                s.ws_open_item(&id2, false, tx);
                s.nav = 2;
            })
            .child(
                text(format!("#{id}"))
                    .font(TextStyle::new(11.0, 400.0).lh(15.3))
                    .color(crate::theme::tok::accent_text()),
            ),
    )
}

fn dot() -> El {
    text("·".to_owned())
        .font(TextStyle::new(11.0, 400.0).lh(15.3))
        .color(crate::theme::tok::text3().alpha(0.5))
}

/// 历史任务卡（已完成 / 失败 / 已取消），对齐原版 `.task.card.hist`
fn history_card(task: &DownloadTask, s: &App, k: &Kit) -> El {
    let _ = k;
    let status = task.status.as_str();
    let (mark_kind, mark_color) = match status {
        "done" => (1u8, crate::theme::tok::ok()),
        "error" | "failed" => (2u8, crate::theme::tok::danger()),
        _ => (3u8, crate::theme::tok::text3()),
    };
    let mut head_row = row()
        .center_y()
        .gap(7.0)
        .flex_wrap()
        .child(
            text(task.title.clone())
                .font(TextStyle::new(13.5, 600.0).lh(18.37))
                .color(crate::theme::tok::text())
                .truncate(),
        )
        .child(egress_chip(task));
    if let Some(g) = task.group_name.as_deref().filter(|s| !s.is_empty()) {
        head_row = head_row.child(chip_sm(
            "合集",
            crate::theme::tok::accent(),
            crate::theme::tok::accent().alpha(0.08),
            crate::theme::tok::accent().alpha(0.3),
            0.2,
        ));
    } else {
        head_row = head_row.child(ws_chip());
    }
    let (sfg, sbg, sborder) = status_colors(status);
    head_row = head_row.child(chip(status_text(task), sfg, sbg, sborder));
    if status == "done" && task.files_present == Some(false) {
        head_row = head_row.child(chip(
            "文件已不在",
            crate::theme::tok::warn_text(),
            crate::theme::tok::warn().alpha(0.14),
            crate::theme::tok::warn().alpha(0.32),
        ));
    }
    if task.source.as_deref() == Some("game-cache") {
        head_row = head_row.child(chip(
            "游戏缓存",
            text2_c(),
            crate::theme::tok::text().alpha(0.045),
            border_c(),
        ));
    }

    let mut meta = row().gap(6.0).center_y().mt(3.0).min_w(0.0);
    if let Some(link) = id_link(task) {
        meta = meta.child(link);
    }
    if let Some(g) = task.group_name.as_deref().filter(|s| !s.is_empty()) {
        meta = meta.child(dot()).child(
            text(g.to_owned())
                .font(TextStyle::new(11.0, 400.0).lh(15.3))
                .color(faint_c())
                .truncate(),
        );
    }
    if let Some(at) = task.finished_at {
        meta = meta.child(dot()).child(
            text(format_relative(Some(at)))
                .font(TextStyle::new(11.0, 400.0).lh(15.3))
                .color(faint_c()),
        );
    }

    let mut body = col().w(0.0).grow(1.0).min_w(0.0).child(head_row).child(meta);
    if let Some(err) = task.error.as_deref().filter(|s| !s.is_empty()) {
        body = body.child(
            row()
                .w_full()
                .mt(7.0)
                .px(9.0)
                .py(7.0)
                .gap(5.0)
                .radius(8.0)
                .fill(crate::theme::tok::danger().alpha(0.09))
                .border(1.0, crate::theme::tok::danger().alpha(0.28))
                .child(icon(&ALERT, 13.0).color(crate::theme::tok::accent_text()))
                .child(
                    text(err.to_owned())
                        .font(TextStyle::new(11.5, 400.0).lh(17.25))
                        .color(crate::theme::tok::accent_text())
                        .wrap(),
                ),
        );
    }
    if status == "done" {
        let msg = task.message.clone().unwrap_or_default().trim().to_owned();
        let stat = done_stat(task);
        let mut done_line = row().gap(7.0).center_y().mt(6.0).flex_wrap().child(
            text(msg)
                .font(TextStyle::new(11.5, 400.0).lh(15.3))
                .color(crate::theme::tok::ok_text()),
        );
        if !stat.is_empty() {
            done_line = done_line.child(
                text(stat)
                    .font(TextStyle::new(10.5, 400.0).lh(13.13))
                    .color(faint_c()),
            );
        }
        done_line = done_line
            .child(
                row()
                    .cursor(rune::Cursor::Pointer)
                    .label("在 MOD 库查看")
                    .on_press(|s: &mut App, _tx: &mut Tx| {
                        s.nav = 1;
                    })
                    .child(
                        text("在 MOD 库查看")
                            .font(TextStyle::new(11.5, 400.0).lh(15.3))
                            .color(crate::theme::tok::accent_text()),
                    ),
            )
            .child(
                row()
                    .cursor(rune::Cursor::Pointer)
                    .label("打开库目录")
                    .on_press(|s: &mut App, tx: &mut Tx| {
                        if let Some(lib) = s.settings.active_library() {
                            let _ = tx.open_path(lib.path.clone());
                        }
                    })
                    .child(
                        text("打开库目录")
                            .font(TextStyle::new(11.5, 400.0).lh(15.3))
                            .color(crate::theme::tok::accent_text()),
                    ),
            );
        body = body.child(done_line);
    }

    let key_remove = task.key.clone();
    let wid = task
        .collection_id
        .clone()
        .or_else(|| task.workshop_id.clone())
        .unwrap_or_default();
    let wid_open = wid.clone();
    let wid_retry = wid.clone();
    let mut actions = col().gap(4.0).child(ghost_btn(
        "在工坊打开",
        &WORKSHOP,
        wid.is_empty(),
        false,
        move |s: &mut App, tx: &mut Tx| {
            s.ws_open_item(&wid_open, false, tx);
            s.nav = 2;
        },
    ));
    if status != "done" {
        actions = actions.child(ghost_btn(
            "重试",
            &REFRESH,
            wid_retry.is_empty(),
            false,
            move |s: &mut App, tx: &mut Tx| {
                s.ws_open_item(&wid_retry, true, tx);
                s.nav = 2;
            },
        ));
    }
    actions = actions.child(ghost_btn(
        "移除",
        &TRASH,
        false,
        false,
        move |s: &mut App, _tx: &mut Tx| {
            s.remove_download(&key_remove);
        },
    ));

    row()
        .key(format!("dl-task-{}", task.key))
        .w_full()
        .gap(14.0)
        .px(15.0)
        .py(13.5)
        .radius(12.0)
        .fill(crate::theme::tok::panel())
        .border(1.0, border_c())
        .items_start()
        .mb(9.0)
        .child(task_thumb(task, s, Some((mark_kind, mark_color)), None))
        .child(body)
        .child(actions)
}

/// 队列里正在进行 / 排队中的任务卡（对应原版 `.task.card.is-active`）
fn task_card(t: &dlq::Task, s: &App, k: &Kit) -> El {
    let _ = k;
    let pct = if t.bytes_total > 0 {
        (t.bytes_done as f64 / t.bytes_total as f64).clamp(0.0, 1.0) as f32
    } else {
        0.0
    };
    let fake = DownloadTask {
        key: t.key.clone(),
        workshop_id: Some(t.workshop_id.clone()),
        title: t.title.clone(),
        library_name: Some(t.library_name.clone()),
        status: t.status.key().to_owned(),
        percent: Some(pct as f64 * 100.0),
        message: Some(t.status.label().to_owned()),
        bytes_done: t.bytes_done,
        bytes_total: t.bytes_total,
        speed: Some(t.speed),
        created_at: Some(t.created_at),
        started_at: t.started_at,
        finished_at: t.finished_at,
        error: t.error.clone(),
        group_name: None,
        collection_id: None,
        parent: None,
        thumb: (!t.thumb.is_empty()).then(|| t.thumb.clone()),
        threads: None,
        cdn_ip: None,
        cdn_geo: None,
        cdn: None,
        proxy: None,
        source: None,
        files_present: None,
    };
    let (detail_text, tone, chip_label) = match t.status {
        dlq::Status::Queued => (
            format!("排队第 {} 位", t.queued_pos.max(1)),
            crate::theme::tok::text3(),
            "排队中",
        ),
        dlq::Status::Resolving => (
            "正在解析直链…".to_owned(),
            crate::theme::tok::info(),
            "解析直链",
        ),
        dlq::Status::Downloading => (
            format!("{}/s", fmt_size(t.speed as u64)),
            crate::theme::tok::accent(),
            "下载中",
        ),
        dlq::Status::Copying => (
            "正在写入库目录…".to_owned(),
            crate::theme::tok::info(),
            "写入库目录",
        ),
        dlq::Status::Done => (
            format!("已完成 · {}", fmt_size(t.bytes_done)),
            crate::theme::tok::ok(),
            "已完成",
        ),
        dlq::Status::Failed => (
            format!("失败：{}", t.error.clone().unwrap_or_default()),
            crate::theme::tok::danger(),
            "失败",
        ),
        dlq::Status::Canceled => ("已取消".to_owned(), crate::theme::tok::text3(), "已取消"),
    };
    let (chip_fg, chip_bg, chip_border) = if t.status.active() {
        (
            crate::theme::tok::accent_text(),
            crate::theme::tok::accent().alpha(0.08),
            crate::theme::tok::accent().alpha(0.3),
        )
    } else {
        (text2_c(), crate::theme::tok::text().alpha(0.045), border_c())
    };
    let head_row = row()
        .center_y()
        .gap(7.0)
        .flex_wrap()
        .child(
            text(t.title.clone())
                .font(TextStyle::new(13.5, 600.0).lh(18.37))
                .color(crate::theme::tok::text())
                .truncate(),
        )
        .child(ws_chip())
        .child(chip(chip_label, chip_fg, chip_bg, chip_border));
    let mut meta = row().gap(6.0).center_y().mt(3.0);
    if let Some(link) = id_link(&fake) {
        meta = meta.child(link);
    }
    if !t.library_name.is_empty() {
        meta = meta.child(dot()).child(
            text(format!("库「{}」", t.library_name))
                .font(TextStyle::new(11.0, 400.0).lh(15.3))
                .color(faint_c())
                .truncate(),
        );
    }
    let bar = row()
        .w_full()
        .h(6.0)
        .radius(999.0)
        .fill(crate::theme::tok::text().alpha(0.045))
        .child(
            row()
                .h(6.0)
                .radius(999.0)
                .fill(tone)
                .w(0.0)
                .grow(pct.max(0.0001)),
        );
    let progress = row()
        .w_full()
        .gap(10.0)
        .center_y()
        .child(
            text(detail_text)
                .font(TextStyle::new(11.0, 400.0).lh(15.3))
                .color(text2_c())
                .truncate(),
        )
        .child(
            text(format!("{:.0}%", pct * 100.0))
                .font(TextStyle::new(11.0, 600.0).lh(15.3))
                .color(crate::theme::tok::accent_text()),
        );
    let body = col()
        .w(0.0)
        .grow(1.0)
        .min_w(0.0)
        .gap(6.0)
        .child(head_row)
        .child(meta)
        .child(bar)
        .child(progress);
    let key = t.key.clone();
    row()
        .key(format!("dl-task-{}", t.key))
        .w_full()
        .gap(14.0)
        .px(15.0)
        .py(13.5)
        .radius(12.0)
        .fill(crate::theme::tok::panel())
        .border(1.0, crate::theme::tok::accent().alpha(0.3))
        .items_start()
        .mb(9.0)
        .child(task_thumb(&fake, s, None, Some(t.queued_pos.max(1))))
        .child(body)
        .child(col().gap(6.0).child(ghost_btn(
            "取消",
            &X,
            !t.status.active(),
            true,
            move |s: &mut App, _tx: &mut Tx| s.cancel_download(&key),
        )))
}

fn group_title(label: &str, count: usize) -> El {
    row()
        .gap(0.0)
        .center_y()
        .mb(9.0)
        .child(
            text(label.to_owned())
                .font(TextStyle::new(12.5, 600.0).lh(16.33).tracking(0.3))
                .color(text2_c()),
        )
        .child(
            text(format!(" · {count}"))
                .font(TextStyle::new(12.5, 400.0).lh(16.33))
                .color(faint_c()),
        )
}

pub fn downloads_view(s: &App, k: &Kit) -> El {
    let history: Vec<&DownloadTask> = s
        .downloads
        .iter()
        .filter(|t| !crate::data::download_active(&t.status))
        .collect();
    let snap = s.dlq.snapshot();
    let active_tasks: Vec<&dlq::Task> = snap.iter().filter(|t| t.status.active()).collect();
    let mut list = col().w_full().gap(0.0);
    if !active_tasks.is_empty() {
        list = list.child(group_title("进行中", active_tasks.len()));
        for t in &active_tasks {
            list = list.child(task_card(t, s, k));
        }
    }
    if !history.is_empty() {
        list = list.child(group_title("历史记录", history.len()));
        for task in history {
            list = list.child(history_card(task, s, k));
        }
    }
    if active_tasks.is_empty() && s.downloads.is_empty() {
        list = list.child(
            col()
                .w_full()
                .min_h(300.0)
                .center()
                .gap(8.0)
                .px(30.0)
                .py(30.0)
                .child(
                    el()
                        .size(46.0, 46.0)
                        .radius(13.0)
                        .fill(crate::theme::tok::accent().alpha(0.08))
                        .border(1.0, crate::theme::tok::accent().alpha(0.3))
                        .center()
                        .child(icon(&DOWNLOAD, 24.0).color(crate::theme::tok::accent_text()))
                        .mb(4.0),
                )
                .child(
                    text("还没有下载任务")
                        .font(TextStyle::new(14.0, 600.0).lh(18.37))
                        .color(text2_c()),
                )
                .child(
                    text("在「工坊」里解析物品后点「下载到库」，任务会出现在这里")
                        .font(TextStyle::new(11.5, 400.0).lh(15.3))
                        .color(faint_c()),
                )
                .child(
                    button(
                        k,
                        "去工坊",
                        Some(&WORKSHOP),
                        BtnKind::Primary,
                        true,
                        |s: &mut App, _tx: &mut Tx| {
                            s.nav = 2;
                        },
                    )
                    .mt(8.0),
                ),
        );
    }
    let _ = FOLDER;
    // 右边预留系统滚动槽宽度，使内容右缘与 master 的 scrollbar-gutter 对齐
    col()
        .key("downloads-view")
        .w_full()
        .h_full()
        .grow(1.0)
        .min_h(0.0)
        .gradient(crate::theme::tok::bg_top(), crate::theme::tok::bg_bottom())
        .px(26.0)
        .pt(22.0)
        .pb(26.0)
        .pr(35.3)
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
                .pb(30.0)
                .child(list),
        )
}
