//! 工具箱「物品档案」页（对齐主线 `WeaponResourcesTool.vue` 与 `weapon_res.rs`）。
//!
//! 浏览官方全部物品脚本（枪械 / 近战 / 医疗 / 投掷物 / 可搬运物品 / 感染者攻击）的
//! 脚本参数与关联声音，并逐条试听。数据来自 `crate::weapon_res::catalog / detail / sound_url`
//! （与主线后端同一份实现）。
//!
//! Rune 版是精简版：左侧目录（分类 + 搜索 + 分组列表）+ 右侧详情（关联声音逐条试听 +
//! 脚本参数分组）。主线那套 Web Audio 连发 / 换弹 / 预设播放排程没有移植，只逐条播 wave。

use rune::{El, TextStyle, Tx, col, icon, row, text};
use rune_kit::Kit;

use crate::audition::Audition;
use crate::icons::{COPY, PAUSE, PLAY};
use crate::theme::tok;
use crate::weapon_res;
use crate::App;

/// 载入（或重试）物品目录；默认选中 M16（`weapon_rifle`），没有就第一项
pub fn load_catalog(s: &mut App) {
    s.wr_loaded = true;
    s.wr_err.clear();
    crate::vanilla::init(s.settings.game_dir().as_deref());
    let cat = weapon_res::catalog();
    if cat.game_dir.is_none() {
        s.wr_err.clear();
    }
    if s.wr_sel.is_empty() || !cat.items.iter().any(|i| i.key == s.wr_sel) {
        let prefer = cat
            .items
            .iter()
            .find(|i| i.key == "weapon_rifle")
            .or_else(|| cat.items.first())
            .map(|i| i.key.clone())
            .unwrap_or_default();
        s.wr_sel = prefer;
    }
    s.wr_catalog = Some(cat);
    load_detail(s);
}

/// 按 `wr_sel` 载入当前物品的详情（失败时清空详情并记录错误）
pub fn load_detail(s: &mut App) {
    let key = s.wr_sel.clone();
    if key.is_empty() {
        s.wr_detail = None;
        return;
    }
    match weapon_res::detail(&key) {
        Ok(d) => {
            s.wr_detail = Some(d);
            s.wr_err.clear();
        }
        Err(e) => {
            s.wr_detail = None;
            s.wr_err = e.to_string();
        }
    }
}

/// 试听一条物品音效（`id` 唯一键，`path` 是包内音效路径）
pub fn play_item_sound(s: &mut App, id: &str, label: &str, path: &str) {
    if s.audition.key == id {
        let _ = s.audition.toggle(id, label, &[]);
        return;
    }
    let url = match weapon_res::sound_url(path) {
        Ok(u) => u,
        Err(e) => {
            s.toast_err(e.to_string());
            return;
        }
    };
    let bytes = match Audition::decode_data_url(&url) {
        Ok(b) => b,
        Err(e) => {
            s.toast_err(e);
            return;
        }
    };
    if let Err(e) = s.audition.toggle(id, label, &bytes) {
        s.toast_err(e);
    }
}

fn tag_chip(label: &str, mono: bool) -> El {
    let mut t = text(label.to_owned())
        .font(TextStyle::new(9.5, 500.0))
        .color(tok::text3());
    if mono {
        t = t.font(TextStyle::new(9.5, 400.0).mono());
    }
    row()
        .h(18.0)
        .px(6.0)
        .center_y()
        .radius(999.0)
        .fill(tok::fill())
        .border(1.0, tok::border())
        .child(t)
}

fn left_card(s: &App, k: &Kit) -> El {
    let c_gap = 8.0;
    let mut card = col()
        .key("wr-side")
        .w(330.0)
        .h_full()
        .min_h(0.0)
        .gap(c_gap)
        .px(14.0)
        .py(13.0)
        .radius(12.0)
        .fill(tok::panel())
        .border(1.0, tok::border());
    let total = s.wr_catalog.as_ref().map(|c| c.total).unwrap_or(0);
    card = card.child(
        row()
            .w_full()
            .center_y()
            .justify_between()
            .child(
                text("物品档案".to_owned())
                    .font(TextStyle::new(15.0, 700.0))
                    .color(tok::text()),
            )
            .child(
                text(format!("{total} 项"))
                    .font(TextStyle::new(10.5, 400.0).mono())
                    .color(tok::text3()),
            ),
    );
    card = card.child(
        text("官方物品脚本一览：枪械、近战武器、医疗 / 辅助物品、投掷物与可搬运物品。点开右侧查看全部脚本参数、关联声音并试听。".to_owned())
            .font(TextStyle::new(11.0, 400.0).lh(15.0))
            .color(tok::text3())
            .wrap(),
    );
    let Some(cat) = s.wr_catalog.as_ref() else {
        return card.child(
            text("正在整理官方物品脚本…".to_owned())
                .font(TextStyle::new(12.0, 400.0))
                .color(tok::text3()),
        );
    };
    if cat.game_dir.is_none() && cat.total == 0 {
        return card.child(
            col()
                .w_full()
                .gap(6.0)
                .px(10.0)
                .py(12.0)
                .radius(9.0)
                .fill(tok::fill_soft())
                .child(
                    text("还没有定位到游戏目录，物品档案是空的".to_owned())
                        .font(TextStyle::new(12.0, 600.0))
                        .color(tok::text()),
                )
                .child(
                    text("在「设置」里选好 Left 4 Dead 2 的游戏目录后重启应用，这里才能读取官方脚本。".to_owned())
                        .font(TextStyle::new(11.0, 400.0))
                        .color(tok::text3())
                        .wrap(),
                ),
        );
    }
    // 分类
    let mut cats = row().w_full().flex_wrap().gap(5.0);
    let mut all = vec![("all".to_owned(), "全部".to_owned(), cat.total)];
    for c in &cat.categories {
        all.push((c.key.clone(), c.label.clone(), c.count));
    }
    for (key, label, count) in all {
        let on = s.wr_cat == key;
        let k2 = key.clone();
        cats = cats.child(
            row()
                .h(24.0)
                .px(8.0)
                .center_y()
                .gap(4.0)
                .radius(6.0)
                .fill(if on { tok::accent_soft() } else { tok::fill() })
                .border(1.0, if on { tok::accent_line() } else { tok::border() })
                .cursor(rune::Cursor::Pointer)
                .label(format!("只看{label}（{count} 项）"))
                .on_press(move |s: &mut App, _tx: &mut Tx| s.wr_cat = k2.clone())
                .child(
                    text(label)
                        .font(TextStyle::new(11.0, if on { 600.0 } else { 450.0 }))
                        .color(if on { tok::accent_text() } else { tok::text2() }),
                )
                .child(
                    text(count.to_string())
                        .font(TextStyle::new(9.5, 400.0).mono())
                        .color(tok::text3()),
                ),
        );
    }
    card = card.child(cats);
    // 搜索框
    card = card.child(
        rune_kit::TextInput::new(&s.wr_query)
            .placeholder("搜索名称 / 英文名 / 脚本")
            .width(None)
            .text_style(TextStyle::new(11.5, 400.0))
            .on_edit(|s: &mut App| &mut s.wr_query)
            .build(k)
            .key("wr-search"),
    );
    // 可见物品
    let q = s.wr_query.text.trim().to_lowercase();
    let visible: Vec<&weapon_res::ItemSummary> = cat
        .items
        .iter()
        .filter(|it| {
            if s.wr_cat != "all" && it.category != s.wr_cat {
                return false;
            }
            if q.is_empty() {
                return true;
            }
            it.name.to_lowercase().contains(&q)
                || it.print_name.to_lowercase().contains(&q)
                || it.script.to_lowercase().contains(&q)
                || it.key.to_lowercase().contains(&q)
                || it.tags.iter().any(|t| t.to_lowercase().contains(&q))
        })
        .collect();
    let mut list = col().w_full().gap(2.0);
    if visible.is_empty() {
        list = list.child(
            text("没有符合条件的物品".to_owned())
                .font(TextStyle::new(11.5, 400.0))
                .color(tok::text3()),
        );
    }
    // 按分类分组（选了单个分类就不再重复标题）
    let mut count_in_cat: Vec<(String, usize)> = Vec::new();
    for it in &visible {
        if let Some(x) = count_in_cat.iter_mut().find(|(k, _)| k == &it.category) {
            x.1 += 1;
        } else {
            count_in_cat.push((it.category.clone(), 1));
        }
    }
    let mut last_cat = "";
    for it in &visible {
        if s.wr_cat == "all" && it.category != last_cat {
            last_cat = &it.category;
            let n = count_in_cat
                .iter()
                .find(|(k, _)| k == &it.category)
                .map(|(_, n)| *n)
                .unwrap_or(0);
            list = list.child(
                row()
                    .w_full()
                    .mt(6.0)
                    .mb(2.0)
                    .gap(5.0)
                    .center_y()
                    .child(
                        text(it.category_label.clone())
                            .font(TextStyle::new(10.5, 600.0))
                            .color(tok::text3()),
                    )
                    .child(
                        text(n.to_string())
                            .font(TextStyle::new(9.5, 400.0).mono())
                            .color(tok::text3()),
                    ),
            );
        }
        let on = s.wr_sel == it.key;
        let key = it.key.clone();
        let mut item = row()
            .w_full()
            .px(8.0)
            .py(5.0)
            .radius(7.0)
            .gap(6.0)
            .items_center()
            .fill(if on { tok::accent_soft() } else { tok::fill_soft() })
            .border(1.0, if on { tok::accent_line() } else { tok::border_weak() })
            .cursor(rune::Cursor::Pointer)
            .label(format!("{} · {}", it.name, it.script))
            .on_press(move |s: &mut App, _tx: &mut Tx| {
                s.wr_sel = key.clone();
                s.audition.stop();
                load_detail(s);
            })
            .child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .gap(1.0)
                    .child(
                        text(it.name.clone())
                            .font(TextStyle::new(11.5, 600.0))
                            .color(if on { tok::accent_text() } else { tok::text() }),
                    )
                    .child(
                        row()
                            .gap(4.0)
                            .center_y()
                            .flex_wrap()
                            .children(if it.print_name.to_lowercase() != it.name.to_lowercase()
                                && !it.print_name.is_empty()
                            {
                                vec![text(it.print_name.clone())
                                    .font(TextStyle::new(9.5, 400.0).mono())
                                    .color(tok::text3())]
                            } else {
                                Vec::new()
                            })
                            .children(it.tags.iter().map(|t| tag_chip(t, true))),
                    ),
            );
        if on {
            item = item.child(icon(&PLAY, 9.0).color(tok::accent_text()));
        }
        list = list.child(item);
    }
    card.child(
        col()
            .key("wr-list")
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .scroll(rune::ScrollSpec { stick_bottom: false })
            .child(list),
    )
}

fn sound_block(s: &App, snd: &crate::weapons::WeaponSound) -> El {
    let mut head = row().gap(6.0).center_y().flex_wrap().child(
        text(snd.label.clone())
            .font(TextStyle::new(11.5, 550.0))
            .color(tok::text()),
    );
    if !snd.event.is_empty() {
        head = head.child(
            text(snd.event.clone())
                .font(TextStyle::new(9.5, 400.0).mono())
                .color(tok::text3()),
        );
    }
    if snd.missing {
        head = head.child(
            text("事件表里找不到定义".to_owned())
                .font(TextStyle::new(10.0, 500.0))
                .color(tok::warn_text()),
        );
    }
    let mut waves = row().flex_wrap().gap(5.0);
    if snd.waves.is_empty() && !snd.missing {
        waves = waves.child(
            text("没有 wave".to_owned())
                .font(TextStyle::new(10.0, 400.0))
                .color(tok::text3()),
        );
    }
    for w in &snd.waves {
        let id = format!("item:{}", w.path);
        let playing = s.audition.is_playing(&id);
        let missing = w.source == "missing";
        let name = w.path.rsplit('/').next().unwrap_or(&w.path).to_owned();
        let label = snd.label.clone();
        let path = w.path.clone();
        let id2 = id.clone();
        let btn = row()
            .h(24.0)
            .px(8.0)
            .center_y()
            .gap(5.0)
            .radius(6.0)
            .fill(if playing { tok::accent_soft() } else { tok::fill() })
            .border(1.0, if playing { tok::accent_line() } else { tok::border() })
            .cursor(if missing { rune::Cursor::Default } else { rune::Cursor::Pointer })
            .label(if missing { format!("缺失：{}", w.path) } else { format!("试听 {}", w.path) })
            .on_press(move |s: &mut App, _tx: &mut Tx| {
                if !missing {
                    play_item_sound(s, &id2, &label, &path);
                }
            })
            .child(icon(if playing { &PAUSE } else { &PLAY }, 9.0).color(if missing {
                tok::text3()
            } else if playing {
                tok::accent_text()
            } else {
                tok::text2()
            }))
            .child(
                text(name)
                    .font(TextStyle::new(10.0, 400.0).mono())
                    .color(if missing { tok::text3() } else { tok::text2() }),
            );
        waves = waves.child(btn);
    }
    col()
        .w_full()
        .gap(5.0)
        .px(9.0)
        .py(7.0)
        .radius(8.0)
        .fill(tok::fill_soft())
        .child(head)
        .child(waves)
}

fn right_card(s: &App, k: &Kit) -> El {
    let mut card = col()
        .key("wr-main")
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .min_h(0.0)
        .gap(10.0)
        .px(16.0)
        .py(13.0)
        .radius(12.0)
        .fill(tok::panel())
        .border(1.0, tok::border());
    if !s.wr_err.is_empty() {
        return card
            .child(
                text(s.wr_err.clone())
                    .font(TextStyle::new(12.0, 400.0))
                    .color(tok::danger_text()),
            )
            .child(
                row()
                    .h(26.0)
                    .px(10.0)
                    .center_y()
                    .radius(6.0)
                    .fill(tok::fill())
                    .border(1.0, tok::border_strong())
                    .cursor(rune::Cursor::Pointer)
                    .label("重试".to_owned())
                    .on_press(|s: &mut App, _tx: &mut Tx| load_detail(s))
                    .child(text("重试".to_owned()).font(TextStyle::new(11.0, 500.0)).color(tok::text())),
            );
    }
    let Some(d) = s.wr_detail.as_ref() else {
        return card.child(
            text("从左侧选一个物品".to_owned())
                .font(TextStyle::new(12.0, 400.0))
                .color(tok::text3()),
        );
    };
    // 头部
    let mut head_title = row().gap(7.0).center_y().flex_wrap().child(
        text(d.name.clone())
            .font(TextStyle::new(16.0, 700.0))
            .color(tok::text()),
    );
    if !d.print_name.is_empty() && d.print_name.to_lowercase() != d.name.to_lowercase() {
        head_title = head_title.child(
            text(d.print_name.clone())
                .font(TextStyle::new(11.0, 400.0).mono())
                .color(tok::text3()),
        );
    }
    head_title = head_title
        .child(tag_chip(&d.category_label, false))
        .children(d.tags.iter().map(|t| tag_chip(t, true)));
    let mut sub = row().w_full().gap(6.0).center_y().flex_wrap().child(
        text("官方原版数据".to_owned())
            .font(TextStyle::new(10.5, 400.0))
            .color(tok::text3()),
    );
    for f in &d.source_files {
        let path = f.path.clone();
        sub = sub.child(
            row()
                .h(20.0)
                .px(6.0)
                .center_y()
                .gap(4.0)
                .radius(5.0)
                .fill(tok::fill())
                .border(1.0, tok::border())
                .cursor(rune::Cursor::Pointer)
                .label(if f.vpk.is_some() {
                    format!("{}（官方 VPK 内）", f.path)
                } else {
                    format!("{}（散装文件，点击复制路径）", f.path)
                })
                .on_press(move |s: &mut App, tx: &mut Tx| {
                    tx.copy(path.clone());
                    s.toast(format!("已复制 {path}"));
                })
                .child(
                    text(f.path.clone())
                        .font(TextStyle::new(10.0, 400.0).mono())
                        .color(tok::text2()),
                )
                .child(icon(&COPY, 9.0).color(tok::text3())),
        );
    }
    card = card.child(head_title).child(sub);
    if !s.audition.key.is_empty() {
        card = card.child(crate::views::qc_weapon::audition_bar(s, k));
    }
    // 详情滚动区
    let mut inner = col().w_full().gap(12.0);
    if !d.sounds.is_empty() {
        let mut sec = col().w_full().gap(5.0).child(
            row()
                .gap(6.0)
                .center_y()
                .child(
                    text("关联声音".to_owned())
                        .font(TextStyle::new(12.5, 650.0))
                        .color(tok::text()),
                )
                .child(
                    text(d.sounds.len().to_string())
                        .font(TextStyle::new(10.0, 400.0).mono())
                        .color(tok::text3()),
                ),
        );
        for snd in &d.sounds {
            sec = sec.child(sound_block(s, snd));
        }
        inner = inner.child(sec);
    }
    for g in &d.groups {
        let mut sec = col()
            .w_full()
            .gap(4.0)
            .child(
                row()
                    .gap(6.0)
                    .center_y()
                    .child(
                        text(g.label.clone())
                            .font(TextStyle::new(12.5, 650.0))
                            .color(tok::text()),
                    )
                    .child(
                        text(g.fields.len().to_string())
                            .font(TextStyle::new(10.0, 400.0).mono())
                            .color(tok::text3()),
                    ),
            );
        for f in &g.fields {
            let mut line = row()
                .w_full()
                .gap(8.0)
                .items_center()
                .px(9.0)
                .py(5.0)
                .radius(7.0)
                .fill(tok::fill_soft())
                .child(
                    col()
                        .w(140.0)
                        .gap(1.0)
                        .child(
                            text(f.label.clone())
                                .font(TextStyle::new(11.0, 550.0))
                                .color(tok::text()),
                        )
                        .child(
                            text(f.key.clone())
                                .font(TextStyle::new(9.5, 400.0).mono())
                                .color(tok::text3()),
                        ),
                )
                .child(
                    text(f.value.clone())
                        .font(TextStyle::new(11.0, 500.0).mono())
                        .color(tok::text())
                        .wrap(),
                );
            if let Some(h) = &f.hint {
                line = line.child(
                    text(h.clone())
                        .font(TextStyle::new(10.0, 400.0))
                        .color(tok::text3())
                        .wrap(),
                );
            }
            sec = sec.child(line);
        }
        inner = inner.child(sec);
    }
    if !d.notes.is_empty() {
        let mut notes = col().w_full().gap(3.0);
        for n in &d.notes {
            notes = notes.child(
                text(format!("· {n}"))
                    .font(TextStyle::new(10.5, 400.0))
                    .color(tok::text3())
                    .wrap(),
            );
        }
        inner = inner.child(notes);
    }
    card.child(
        col()
            .key("wr-detail-scroll")
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .scroll(rune::ScrollSpec { stick_bottom: false })
            .child(inner),
    )
}

/// 工具箱第 10 个页签：物品档案（左目录 + 右详情）
pub fn item_archive_pane(s: &App, k: &Kit) -> El {
    row()
        .key("wr-pane")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .gap(12.0)
        .child(left_card(s, k))
        .child(right_card(s, k))
}
