//! 质检弹窗「武器」页签 + 脚本比对浮层。
//!
//! 对齐主线：
//! - `c8a397e` 质检新增「武器」页签，展示武器改动、数值来源与音效试听
//! - `330f1e4` / `7e54f32` 武器改动表样式（项目 / 参数两列 + 数值列，数值常规色，只有增减箭头红绿）
//! - `b5d91a0` / `3819de4` 脚本比对窗口（差异高亮、差异跳转、搜索、复制）
//! - `c9f69e0` 试听进度条与音量 / 静音控制（Rune 版为单条试听，不做 Web Audio 连发排程；
//!   连发 / 跟播动作音的完整时间轴仍是主线独有）
//!
//! 数据来自 `crate::weapons`（与主线同一个 `weapons.rs` 原样移植）。

use rune::{Color, El, ScrollSpec, Shadow, TextStyle, Tx, col, el, hex, icon, row, text};
use rune_kit::Kit;

use crate::audition::Audition;
use crate::icons::{COPY, PAUSE, PLAY, X};
use crate::theme::tok;
use crate::weapons::{self, StatVal, WeaponInfo, WeaponReport, WeaponSound};
use crate::App;

/* ------------------------------------------------------------------ */
/* 状态                                                                */
/* ------------------------------------------------------------------ */

/// 脚本比对浮层的数据：两边原文 + 逐行差异标记
pub struct DiffView {
    pub script: String,
    pub name: String,
    pub custom: bool,
    pub error: Option<String>,
    /// 左侧（原版）与右侧（MOD）逐行文本
    pub left: Vec<String>,
    pub right: Vec<String>,
    /// 逐行是否差异（与 left / right 等长）
    pub left_chg: Vec<bool>,
    pub right_chg: Vec<bool>,
    /// 右侧差异行下标（上一处 / 下一处跳转用）
    pub changes: Vec<usize>,
    /// 当前停在第几处差异
    pub cur: usize,
    /// 搜索关键字
    pub query: rune::TextEdit,
}

impl Default for DiffView {
    fn default() -> Self {
        Self {
            script: String::new(),
            name: String::new(),
            custom: false,
            error: None,
            left: Vec::new(),
            right: Vec::new(),
            left_chg: Vec::new(),
            right_chg: Vec::new(),
            changes: Vec::new(),
            cur: 0,
            query: rune::TextEdit::new(""),
        }
    }
}

/// 为当前选中的 MOD 载入武器报告（打开质检弹窗 / 切到武器页签时调用）。
pub fn ensure_report(s: &mut App) {
    let Some(idx) = s.selected else { return };
    let Some(m) = s.mods.get(idx) else { return };
    let key = m.key.clone();
    if s.qc_weapon_key == key && s.qc_weapon_report.is_some() {
        return;
    }
    let root = s.active_lib_root();
    match weapons::report(&root, &key) {
        Ok(r) => {
            s.qc_weapon_report = Some(r);
            s.qc_weapon_sel = 0;
        }
        Err(e) => {
            s.qc_weapon_report = Some(WeaponReport::default());
            s.toast_err(e.to_string());
        }
    }
    s.qc_weapon_key = key;
}

/// 打开脚本比对浮层：读原版 + MOD 两边脚本原文
pub fn open_diff(s: &mut App, script: &str, name: &str) {
    let Some(idx) = s.selected else { return };
    let Some(m) = s.mods.get(idx) else { return };
    let key = m.key.clone();
    let root = s.active_lib_root();
    let mut view = DiffView::default();
    view.script = script.to_owned();
    view.name = name.to_owned();
    match weapons::script_pair(&root, &key, script) {
        Ok(pair) => {
            view.name = pair.name;
            view.custom = pair.custom;
            let left: Vec<String> = pair
                .vanilla
                .as_deref()
                .map(|t| t.lines().map(str::to_owned).collect())
                .unwrap_or_default();
            let right: Vec<String> = pair
                .current
                .as_deref()
                .map(|t| t.lines().map(str::to_owned).collect())
                .unwrap_or_default();
            let (lchg, rchg, changes) = line_diff(&left, &right);
            view.left = left;
            view.right = right;
            view.left_chg = lchg;
            view.right_chg = rchg;
            view.changes = changes;
        }
        Err(e) => view.error = Some(e.to_string()),
    }
    s.qc_diff = Some(view);
}

/// 逐行 LCS 差异：返回（左侧逐行差异、右侧逐行差异、右侧差异行下标）。
fn line_diff(left: &[String], right: &[String]) -> (Vec<bool>, Vec<bool>, Vec<usize>) {
    let n = left.len();
    let m = right.len();
    // 超长脚本（几千行）退回「按行号配对」的粗比对，避免 LCS 表占内存
    if n.saturating_mul(m) > 4_000_000 {
        let l = (0..n).map(|i| left.get(i) != right.get(i)).collect::<Vec<_>>();
        let r = (0..m).map(|i| left.get(i) != right.get(i)).collect::<Vec<_>>();
        let changes = (0..m).filter(|i| r[*i]).collect();
        return (l, r, changes);
    }
    // dp[i][j] = left[i..] 与 right[j..] 的最长公共子序列长度
    let mut dp = vec![vec![0u32; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            dp[i][j] = if left[i] == right[j] {
                dp[i + 1][j + 1] + 1
            } else {
                dp[i + 1][j].max(dp[i][j + 1])
            };
        }
    }
    let mut lchg = vec![true; n];
    let mut rchg = vec![true; m];
    let (mut i, mut j) = (0usize, 0usize);
    while i < n && j < m {
        if left[i] == right[j] {
            lchg[i] = false;
            rchg[j] = false;
            i += 1;
            j += 1;
        } else if dp[i + 1][j] >= dp[i][j + 1] {
            i += 1;
        } else {
            j += 1;
        }
    }
    let changes = (0..m).filter(|k| rchg[*k]).collect();
    (lchg, rchg, changes)
}

/// 正在播放 / 暂停某条音效。`id` 是唯一键，`path` 是包内音效路径。
pub fn play_qc_sound(s: &mut App, id: &str, label: &str, path: &str) {
    if s.audition.key == id {
        let _ = s.audition.toggle(id, label, &[]);
        return;
    }
    let Some(idx) = s.selected else { return };
    let Some(m) = s.mods.get(idx) else { return };
    let file = m.key.clone();
    let root = s.active_lib_root();
    let url = match weapons::sound_data_url(&root, &file, path) {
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

/* ------------------------------------------------------------------ */
/* 通用小件                                                            */
/* ------------------------------------------------------------------ */

fn chip(label: &str, fg: Color, bg: Color, border: Color) -> El {
    row()
        .h(18.0)
        .px(6.0)
        .center_y()
        .radius(999.0)
        .fill(bg)
        .border(1.0, border)
        .child(
            text(label.to_owned())
                .font(TextStyle::new(10.0, 600.0))
                .color(fg),
        )
}

/// 试听进度条 + 音量 / 静音 + 停止（质检武器页与物品档案共用）
pub fn audition_bar(s: &App, _k: &Kit) -> El {
    let a = &s.audition;
    let playing = a.key.as_str() != "" && a.pos > 0.0 || !a.key.is_empty();
    let ratio = if a.duration > 0.0 {
        (a.pos / a.duration).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let bar = el()
        .w(0.0)
        .grow(1.0)
        .min_w(60.0)
        .h(14.0)
        .cursor(rune::Cursor::Pointer)
        .label("试听进度")
        .on_drag(|s: &mut App, d: &mut rune::Drag, _tx: &mut Tx| {
            if d.w <= 0.0 || s.audition.key.is_empty() {
                return;
            }
            let r = (d.x / d.w).clamp(0.0, 1.0);
            s.audition.seek_ratio(r);
        })
        .child(el().pin(Some(0.0), Some(5.0), None, None).w_full().h(4.0).radius(2.0).fill(tok::border()))
        .child(
            el()
                .pin(Some(0.0), Some(5.0), None, None)
                .w_frac(ratio)
                .h(4.0)
                .radius(2.0)
                .fill(tok::accent()),
        );
    let vol = el()
        .w(66.0)
        .h(14.0)
        .cursor(rune::Cursor::Pointer)
        .label("试听音量")
        .on_drag(|s: &mut App, d: &mut rune::Drag, _tx: &mut Tx| {
            if d.w <= 0.0 {
                return;
            }
            s.audition.set_volume((d.x / d.w).clamp(0.0, 1.0));
        })
        .child(el().pin(Some(0.0), Some(5.0), None, None).w_full().h(4.0).radius(2.0).fill(tok::border()))
        .child(
            el()
                .pin(Some(0.0), Some(5.0), None, None)
                .w_frac(a.volume)
                .h(4.0)
                .radius(2.0)
                .fill(tok::accent()),
        );
    let mut r = row()
        .key("audition-bar")
        .w_full()
        .gap(9.0)
        .center_y()
        .px(10.0)
        .py(7.0)
        .radius(9.0)
        .fill(tok::panel2())
        .border(1.0, tok::border())
        .child(
            text(if playing {
                if a.label.is_empty() { "正在试听".to_owned() } else { format!("{}…", a.label) }
            } else {
                a.label.clone()
            })
            .font(TextStyle::new(11.0, 500.0))
            .color(tok::text())
            .truncate(),
        );
    r = r
        .child(bar)
        .child(
            text(format!("{:.1}/{:.1}s", a.pos, a.duration))
                .font(TextStyle::new(10.0, 400.0).mono())
                .color(tok::text3()),
        )
        .child(
            row()
                .h(22.0)
                .px(7.0)
                .center_y()
                .radius(6.0)
                .border(1.0, if a.muted { tok::accent_line() } else { tok::border() })
                .cursor(rune::Cursor::Pointer)
                .label(if a.muted { "取消静音" } else { "静音" }.to_owned())
                .on_press(|s: &mut App, _tx: &mut Tx| s.audition.set_muted(!s.audition.muted))
                .child(
                    text(if a.muted { "已静音" } else { "静音" }.to_owned())
                        .font(TextStyle::new(10.0, 500.0))
                        .color(if a.muted { tok::accent_text() } else { tok::text2() }),
                ),
        )
        .child(vol)
        .child(
            row()
                .h(22.0)
                .px(8.0)
                .center_y()
                .gap(4.0)
                .radius(6.0)
                .fill(tok::fill())
                .border(1.0, tok::border())
                .cursor(rune::Cursor::Pointer)
                .label("停止试听".to_owned())
                .on_press(|s: &mut App, _tx: &mut Tx| s.audition.stop())
                .child(icon(&PAUSE, 10.0).color(tok::text2()))
                .child(text("停止".to_owned()).font(TextStyle::new(10.0, 500.0)).color(tok::text2())),
        );
    r
}

/* ------------------------------------------------------------------ */
/* 武器页签                                                            */
/* ------------------------------------------------------------------ */

fn stat_chip(label: &str, st: &Option<StatVal>) -> Option<El> {
    let st = st.as_ref()?;
    let src_mod = st.source == "mod";
    let mut r = row()
        .h(24.0)
        .px(8.0)
        .center_y()
        .gap(5.0)
        .radius(7.0)
        .fill(if src_mod { tok::accent_soft() } else { tok::fill() })
        .border(1.0, if src_mod { tok::accent_line() } else { tok::border() })
        .child(
            text(label.to_owned())
                .font(TextStyle::new(10.5, 400.0))
                .color(tok::text3()),
        )
        .child(
            text(st.value.clone())
                .font(TextStyle::new(11.0, 650.0).mono())
                .color(tok::text()),
        );
    if src_mod {
        r = r.child(chip("MOD", tok::accent_text(), tok::accent_soft(), tok::accent_line()));
    } else if st.vanilla.as_deref().map(|v| v != st.value).unwrap_or(false) {
        r = r.child(chip("原版", tok::text3(), tok::fill(), tok::border()));
    }
    Some(r)
}

fn change_row(label: &str, key: &str, vanilla: Option<&str>, current: Option<&str>) -> El {
    let cur = current.unwrap_or("—");
    let van = vanilla.unwrap_or("—");
    // 数值列常规色，只有数值增减才用红 / 绿箭头（对齐 7e54f32）
    let mut tone = tok::text();
    let mut arrow = String::new();
    if let (Some(a), Some(b)) = (
        current.and_then(|v| v.parse::<f64>().ok()),
        vanilla.and_then(|v| v.parse::<f64>().ok()),
    ) {
        if b > a {
            tone = tok::ok_text();
            arrow = format!(" ↓ {:.4}", b - a);
        } else if b < a {
            tone = tok::danger_text();
            arrow = format!(" ↑ {:.4}", a - b);
        }
    }
    let arrow = arrow.trim_end_matches('0').trim_end_matches('.').to_owned();
    row()
        .w_full()
        .gap(10.0)
        .items_center()
        .px(9.0)
        .py(6.0)
        .radius(7.0)
        .fill(tok::fill_soft())
        .child(
            col()
                .w(150.0)
                .gap(1.0)
                .child(text(label.to_owned()).font(TextStyle::new(11.5, 550.0)).color(tok::text()))
                .child(text(key.to_owned()).font(TextStyle::new(9.5, 400.0).mono()).color(tok::text3())),
        )
        .child(
            col()
                .w(100.0)
                .gap(1.0)
                .child(text("原版".to_owned()).font(TextStyle::new(9.0, 400.0)).color(tok::text3()))
                .child(text(van.to_owned()).font(TextStyle::new(11.0, 400.0).mono()).color(tok::text2())),
        )
        .child(
            col()
                .w(0.0)
                .grow(1.0)
                .gap(1.0)
                .child(text("MOD".to_owned()).font(TextStyle::new(9.0, 400.0)).color(tok::text3()))
                .child(
                    row()
                        .gap(6.0)
                        .center_y()
                        .child(text(cur.to_owned()).font(TextStyle::new(11.0, 600.0).mono()).color(tok::text()))
                        .child(text(arrow).font(TextStyle::new(10.5, 600.0).mono()).color(tone)),
                ),
        )
}

fn sound_row(s: &App, info: &WeaponInfo, snd: &WeaponSound) -> El {
    let mut head = row().gap(6.0).center_y().child(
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
        head = head.child(chip("事件表里找不到定义", tok::warn_text(), tok::warn_soft(), tok::warn_line()));
    } else if snd.source == "mod" {
        head = head.child(chip("MOD", tok::accent_text(), tok::accent_soft(), tok::accent_line()));
    }
    let mut waves = row().flex_wrap().gap(5.0);
    if snd.waves.is_empty() && !snd.missing {
        waves = waves.child(text("没有 wave".to_owned()).font(TextStyle::new(10.0, 400.0)).color(tok::text3()));
    }
    for w in &snd.waves {
        let id = format!("qc:{}:{}", info.key, w.path);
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
                    play_qc_sound(s, &id2, &label, &path);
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

/// 武器页签主体（在质检弹窗 1100 宽的滚动内容区里）。
pub fn weapon_page(s: &App, k: &Kit) -> El {
    let Some(report) = s.qc_weapon_report.as_ref() else {
        return col().w_full().gap(10.0).px(22.0).py(16.0).child(
            text("正在解析武器改动…".to_owned())
                .font(TextStyle::new(12.0, 400.0))
                .color(tok::text3()),
        );
    };
    let mut body = col().w_full().gap(12.0).px(22.0).py(14.0);
    if let Some(note) = &report.note {
        body = body.child(
            text(note.clone())
                .font(TextStyle::new(11.0, 400.0))
                .color(tok::warn_text())
                .wrap(),
        );
    }
    if report.weapons.is_empty() {
        body = body.child(
            text("没有解析到改了哪些武器。".to_owned())
                .font(TextStyle::new(12.0, 400.0))
                .color(tok::text3()),
        );
        return body;
    }
    let sel = s.qc_weapon_sel.min(report.weapons.len() - 1);
    // 多把武器：二级页签切换
    if report.weapons.len() > 1 {
        let mut tabs = row().w_full().flex_wrap().gap(5.0);
        for (i, w) in report.weapons.iter().enumerate() {
            let on = i == sel;
            tabs = tabs.child(
                row()
                    .h(28.0)
                    .px(10.0)
                    .center_y()
                    .radius(7.0)
                    .fill(if on { tok::accent_soft() } else { tok::fill() })
                    .border(1.0, if on { tok::accent_line() } else { tok::border() })
                    .cursor(rune::Cursor::Pointer)
                    .label(w.name.clone())
                    .on_press(move |s: &mut App, _tx: &mut Tx| {
                        s.qc_weapon_sel = i;
                        s.audition.stop();
                    })
                    .child(
                        text(w.name.clone())
                            .font(TextStyle::new(11.5, if on { 650.0 } else { 450.0 }))
                            .color(if on { tok::accent_text() } else { tok::text2() }),
                    ),
            );
        }
        body = body.child(tabs);
    }
    let info = &report.weapons[sel];
    // 头部：武器名 + 脚本 + 标记 + 脚本比对按钮
    let mut badges = row().gap(5.0).center_y();
    if info.custom {
        badges = badges.child(chip("MOD 新增脚本", tok::accent_text(), tok::accent_soft(), tok::accent_line()));
    }
    if info.sound_only {
        badges = badges.child(chip("只替换了声音", tok::info_text(), tok::info_soft(), tok::info_line()));
    }
    if info.script_changed {
        badges = badges.child(chip("脚本有改动", tok::warn_text(), tok::warn_soft(), tok::warn_line()));
    }
    let script = info.script.clone();
    let name = info.name.clone();
    body = body.child(
        row()
            .w_full()
            .gap(10.0)
            .items_center()
            .child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .gap(3.0)
                    .child(
                        row()
                            .gap(7.0)
                            .center_y()
                            .flex_wrap()
                            .child(
                                text(info.name.clone())
                                    .font(TextStyle::new(15.0, 700.0))
                                    .color(tok::text()),
                            )
                            .child(badges),
                    )
                    .child(
                        row()
                            .gap(8.0)
                            .center_y()
                            .child(
                                text(info.script.clone())
                                    .font(TextStyle::new(10.0, 400.0).mono())
                                    .color(tok::text3()),
                            )
                            .child(
                                text(info.print_name.clone())
                                    .font(TextStyle::new(10.5, 400.0))
                                    .color(tok::text3()),
                            ),
                    ),
            )
            .child(
                row()
                    .h(28.0)
                    .px(10.0)
                    .center_y()
                    .gap(5.0)
                    .radius(7.0)
                    .fill(tok::fill())
                    .border(1.0, tok::border_strong())
                    .cursor(rune::Cursor::Pointer)
                    .label(format!("脚本比对 · {script}"))
                    .on_press(move |s: &mut App, _tx: &mut Tx| open_diff(s, &script, &name))
                    .child(icon(&COPY, 11.0).color(tok::text2()))
                    .child(text("脚本比对".to_owned()).font(TextStyle::new(11.0, 550.0)).color(tok::text())),
            ),
    );

    // 试听控制条（有播放记录或正在播时才出现）
    if !s.audition.key.is_empty() {
        body = body.child(audition_bar(s, k));
    }

    // 关键数值
    let mut stats = row().w_full().flex_wrap().gap(6.0);
    for (label, st) in [
        ("伤害", &info.stats.damage),
        ("射击间隔", &info.stats.cycle_time),
        ("弹匣", &info.stats.clip_size),
        ("装填", &info.stats.reload_duration),
        ("弹丸", &info.stats.bullets),
    ] {
        if let Some(c) = stat_chip(label, st) {
            stats = stats.child(c);
        }
    }
    if info.custom {
        body = body.child(
            text("MOD 新增的武器脚本，原版没有同名脚本，无法逐项对比。".to_owned())
                .font(TextStyle::new(11.0, 400.0))
                .color(tok::text3()),
        );
    } else if info.changes.is_empty() {
        body = body.child(
            text("脚本没有字段差异（只替换了声音或模型）。".to_owned())
                .font(TextStyle::new(11.0, 400.0))
                .color(tok::text3()),
        );
    } else {
        let mut table = col().w_full().gap(4.0);
        for c in &info.changes {
            table = table.child(change_row(
                &c.label,
                &c.key,
                c.vanilla.as_deref(),
                c.current.as_deref(),
            ));
        }
        body = body
            .child(
                text(format!("脚本改动 · {}", info.changes.len()))
                    .font(TextStyle::new(12.0, 650.0))
                    .color(tok::text()),
            )
            .child(table);
    }
    if !info.sounds.is_empty() {
        let mut list = col().w_full().gap(5.0);
        for snd in &info.sounds {
            list = list.child(sound_row(s, info, snd));
        }
        body = body
            .child(
                row()
                    .gap(6.0)
                    .center_y()
                    .child(
                        text("关联声音".to_owned())
                            .font(TextStyle::new(12.0, 650.0))
                            .color(tok::text()),
                    )
                    .child(
                        text(info.sounds.len().to_string())
                            .font(TextStyle::new(10.0, 400.0).mono())
                            .color(tok::text3()),
                    ),
            )
            .child(list);
    }
    body
}

/* ------------------------------------------------------------------ */
/* 脚本比对浮层                                                        */
/* ------------------------------------------------------------------ */

fn diff_column(
    lines: &[String],
    chg: &[bool],
    query: &str,
    side: &str,
    width: f32,
) -> El {
    let q = query.trim().to_lowercase();
    let mut col_el = col().w(width).gap(0.0);
    for (i, line) in lines.iter().enumerate() {
        let hit = !q.is_empty() && line.to_lowercase().contains(&q);
        let changed = *chg.get(i).unwrap_or(&false);
        let bg = if hit {
            tok::warn_soft()
        } else if changed {
            if side == "left" {
                tok::danger_soft()
            } else {
                tok::ok_soft()
            }
        } else {
            Color::TRANSPARENT
        };
        let mut r = row()
            .w_full()
            .min_h(18.0)
            .px(6.0)
            .items_start()
            .gap(8.0);
        if bg != Color::TRANSPARENT {
            r = r.fill(bg);
        }
        if side == "right" && changed {
            r = r.key(format!("diff-line-{i}"));
        }
        r = r
            .child(
                text(format!("{:>4}", i + 1))
                    .font(TextStyle::new(10.0, 400.0).mono())
                    .color(tok::text3()),
            )
            .child(
                text(line.clone())
                    .font(TextStyle::new(11.0, 400.0).mono())
                    .color(if line.trim_start().starts_with("//") {
                        tok::text3()
                    } else {
                        tok::text()
                    })
                    .wrap(),
            );
        col_el = col_el.child(r);
    }
    col_el
}

/// 脚本比对浮层：左原版、右 MOD，差异行底色高亮，支持上一处 / 下一处跳转、搜索、复制整栏
pub fn script_diff_overlay(s: &App, k: &Kit) -> Option<El> {
    let view = s.qc_diff.as_ref()?;
    let header = row()
        .w_full()
        .px(20.0)
        .py(12.0)
        .center_y()
        .justify_between()
        .border_sides([0.0, 0.0, 1.0, 0.0], tok::border())
        .child(
            col()
                .gap(2.0)
                .min_w(0.0)
                .grow(1.0)
                .child(
                    row()
                        .gap(8.0)
                        .center_y()
                        .child(
                            text(format!("脚本比对 · {}", view.name))
                                .font(TextStyle::new(14.0, 650.0))
                                .color(tok::text()),
                        )
                        .child(
                            text(view.script.clone())
                                .font(TextStyle::new(10.5, 400.0).mono())
                                .color(tok::text3()),
                        ),
                )
                .child(
                    text(if view.custom {
                        "MOD 新增的脚本，原版没有同名文件".to_owned()
                    } else if view.changes.is_empty() {
                        "两边内容一致，没有差异".to_owned()
                    } else {
                        format!("共 {} 处差异（左侧原版 · 右侧 MOD）", view.changes.len())
                    })
                    .font(TextStyle::new(11.0, 400.0))
                    .color(tok::text3()),
                ),
        )
        .child(
            row()
                .gap(8.0)
                .center_y()
                .child(
                    rune_kit::TextInput::new(&view.query)
                        .placeholder("搜索…")
                        .width(Some(150.0))
                        .text_style(TextStyle::new(11.5, 400.0))
                        .on_edit(|s: &mut App| &mut s.qc_diff.as_mut().unwrap().query)
                        .build(k)
                        .key("diff-search"),
                )
                .child(
                    row()
                        .h(26.0)
                        .px(9.0)
                        .center_y()
                        .radius(6.0)
                        .fill(tok::fill())
                        .border(1.0, tok::border_strong())
                        .cursor(rune::Cursor::Pointer)
                        .label("上一处差异".to_owned())
                        .on_press(|s: &mut App, tx: &mut Tx| {
                            if let Some(v) = s.qc_diff.as_mut() {
                                if v.changes.is_empty() {
                                    return;
                                }
                                v.cur = if v.cur == 0 { v.changes.len() - 1 } else { v.cur - 1 };
                                let line = v.changes[v.cur];
                                tx.scroll_into_view(&format!("diff-line-{line}"));
                            }
                        })
                        .child(text("上一处".to_owned()).font(TextStyle::new(11.0, 500.0)).color(tok::text())),
                )
                .child(
                    row()
                        .h(26.0)
                        .px(9.0)
                        .center_y()
                        .radius(6.0)
                        .fill(tok::fill())
                        .border(1.0, tok::border_strong())
                        .cursor(rune::Cursor::Pointer)
                        .label("下一处差异".to_owned())
                        .on_press(|s: &mut App, tx: &mut Tx| {
                            if let Some(v) = s.qc_diff.as_mut() {
                                if v.changes.is_empty() {
                                    return;
                                }
                                v.cur = (v.cur + 1) % v.changes.len();
                                let line = v.changes[v.cur];
                                tx.scroll_into_view(&format!("diff-line-{line}"));
                            }
                        })
                        .child(text("下一处".to_owned()).font(TextStyle::new(11.0, 500.0)).color(tok::text())),
                )
                .child(
                    row()
                        .h(26.0)
                        .px(9.0)
                        .center_y()
                        .radius(6.0)
                        .fill(tok::fill())
                        .border(1.0, tok::border_strong())
                        .cursor(rune::Cursor::Pointer)
                        .label("复制 MOD 脚本")
                        .on_press(|s: &mut App, tx: &mut Tx| {
                            let Some(v) = s.qc_diff.as_ref() else { return };
                            let text_all = v.right.join("\n");
                            tx.copy(text_all);
                            s.toast("已复制 MOD 脚本原文".to_owned());
                        })
                        .child(icon(&COPY, 11.0).color(tok::text2()))
                        .child(text("复制 MOD".to_owned()).font(TextStyle::new(11.0, 500.0)).color(tok::text())),
                )
                .child(
                    row()
                        .size(26.0, 26.0)
                        .center()
                        .radius(6.0)
                        .hover_fill(tok::hover_strong())
                        .cursor(rune::Cursor::Pointer)
                        .label("关闭脚本比对".to_owned())
                        .on_press(|s: &mut App, _tx: &mut Tx| s.qc_diff = None)
                        .child(icon(&X, 14.0).color(tok::text2())),
                ),
        );
    let content = if let Some(err) = &view.error {
        col().w_full().grow(1.0).center().child(
            text(err.clone())
                .font(TextStyle::new(12.0, 400.0))
                .color(tok::danger_text()),
        )
    } else {
        // 两边各占一半宽度；行号 + 等宽 11 号
        let col_w = ((s.win_w as f32 - 100.0) / 2.0).max(200.0);
        let q = view.query.text.clone();
        let left = diff_column(&view.left, &view.left_chg, &q, "left", col_w);
        let right = diff_column(&view.right, &view.right_chg, &q, "right", col_w);
        row()
            .w_full()
            .gap(0.0)
            .child(
                col()
                    .w_frac(0.5)
                    .min_w(0.0)
                    .gap(4.0)
                    .px(10.0)
                    .child(
                        text(if view.left.is_empty() { "原版：没有同名脚本".to_owned() } else { "原版脚本".to_owned() })
                            .font(TextStyle::new(11.0, 600.0))
                            .color(tok::text2()),
                    )
                    .child(
                        col()
                            .w_full()
                            .grow(1.0)
                            .min_h(0.0)
                            .scroll(ScrollSpec { stick_bottom: false })
                            .child(left),
                    ),
            )
            .child(
                col()
                    .w_frac(0.5)
                    .min_w(0.0)
                    .gap(4.0)
                    .px(10.0)
                    .border_sides([0.0, 0.0, 0.0, 1.0], tok::border())
                    .child(
                        text("MOD 脚本".to_owned())
                            .font(TextStyle::new(11.0, 600.0))
                            .color(tok::text2()),
                    )
                    .child(
                        col()
                            .w_full()
                            .grow(1.0)
                            .min_h(0.0)
                            .scroll(ScrollSpec { stick_bottom: false })
                            .child(right),
                    ),
            )
    };
    let dialog = col()
        .key("script-diff")
        .w(1120.0)
        .max_w((s.win_w as f32 - 40.0).max(420.0))
        .h(680.0)
        .max_h((s.win_h as f32 - 40.0).max(360.0))
        .radius(14.0)
        .fill(tok::panel())
        .border(1.0, tok::border_strong())
        .box_shadow(Shadow {
            x: 0.0,
            y: 24.0,
            blur: 64.0,
            spread: 0.0,
            color: tok::shadow().alpha(0.3),
            inset: false,
        })
        .modal::<App>(true, |s: &mut App| s.qc_diff = None)
        .on_escape(|s: &mut App, _tx: &mut Tx| s.qc_diff = None)
        .child(header)
        .child(content.grow(1.0).min_h(0.0));
    Some(
        el()
            .key("diff-overlay")
            .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
            .fill(tok::overlay())
            .backdrop_blur(3.0)
            .center()
            .child(dialog),
    )
}

#[allow(dead_code)]
fn _keep_hex() -> Color {
    hex("#000000").unwrap_or(Color::TRANSPARENT)
}
