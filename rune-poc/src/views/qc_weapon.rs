//! 质检弹窗「武器」页签 + 脚本比对独立窗口。
//!
//! 对齐主线：
//! - `c8a397e` 质检新增「武器」页签，展示武器改动、数值来源与音效试听
//! - `330f1e4` / `7e54f32` 武器改动表样式（项目 / 参数两列 + 数值列，数值常规色，只有增减箭头红绿）
//! - `c95fa57` / `367fdc6` / `53327a2` / `37e7733` 连发试听按射击循环精确排程：
//!   每发开火声 + 模型动画里的拉栓 / 装填动作声，开火声在下一发起点掐断（[`crate::playback`]）
//! - `c9f69e0` 试听进度条与音量 / 静音控制
//! - `b5d91a0` / `3819de4` / `script_diff.rs`：脚本比对是独立窗口（拖到副屏并排看），
//!   差异高亮、差异块跳转（连续差异行合并成一块）、全文搜索（命中高亮 + 计数 +
//!   Enter / Shift+Enter 切换 + 清空）、复制原版 / MOD；两栏脚本正文用
//!   [`El::selectable`] 鼠标拉选 / Ctrl+C / Ctrl+A，右键「全选 / 复制」
//!
//! 数据来自 `crate::weapons`（与主线同一个 `weapons.rs` 原样移植）。

use std::time::{Duration, Instant};

use rune::{Color, Cx, El, ScrollSpec, Span, TextStyle, Tx, col, el, icon, row, text};
use rune_kit::Kit;

use crate::icons::{CHEVRON_LEFT, CHEVRON_RIGHT, COPY, PAUSE, PLAY, X};
use crate::playback;
use crate::theme::{self, tok};
use crate::weapons::{self, StatVal, WeaponInfo, WeaponReport, WeaponSound};
use crate::App;

/// 脚本比对窗口的键（与 `App.diff_win_open` 一起保证同窗口只开一个）
pub const DIFF_WIN_KEY: &str = "script-diff";
const DIFF_WIN_W: f32 = 1180.0;
const DIFF_WIN_H: f32 = 760.0;
const DIFF_WIN_MIN: (f32, f32) = (760.0, 440.0);
/// 提示语（已复制…）停留时长
const HINT_MS: u64 = 1600;

/* ------------------------------------------------------------------ */
/* 状态                                                                */
/* ------------------------------------------------------------------ */

/// 搜索命中的一段（按字节偏移）；`idx` 是全局第几个命中（当前命中加深）
#[derive(Clone)]
pub struct HitRange {
    pub start: usize,
    pub end: usize,
    pub idx: usize,
}

/// 脚本比对窗口的数据：两边原文 + 逐行差异标记 + 差异块 + 搜索命中
pub struct DiffView {
    pub script: String,
    pub name: String,
    pub print_name: String,
    pub custom: bool,
    pub error: Option<String>,
    /// 每载入一份新比对内容就递增：窗口按它判断要不要清旧选区 / 回到第一处差异
    pub rev: u64,
    /// 窗口里的操作提示（已复制…），超时自动消失
    pub hint: String,
    pub hint_at: Option<Instant>,
    /// 左侧（原版）与右侧（MOD）逐行文本
    pub left: Vec<String>,
    pub right: Vec<String>,
    /// 逐行是否差异（与 left / right 等长）
    pub left_chg: Vec<bool>,
    pub right_chg: Vec<bool>,
    /// 右侧差异行下标（逐行着色 / 兼容旧跳转）
    pub changes: Vec<usize>,
    /// 差异块：连续的有差异行算一块（`(左栏起始行, 右栏起始行)`，没有改动的一侧为 None）
    pub hunks: Vec<(Option<usize>, Option<usize>)>,
    /// 当前停在第几块差异
    pub cur: usize,
    /// 搜索关键字
    pub query: rune::TextEdit,
    /// 每行的命中片段（左右栏分别存，渲染时直接取）
    pub left_spans: Vec<Vec<HitRange>>,
    pub right_spans: Vec<Vec<HitRange>>,
    /// 全局命中位置：`(是否右栏, 行下标)`，与 `idx` 对应
    pub hit_pos: Vec<(bool, usize)>,
    /// 当前第几个命中
    pub hit_cur: usize,
    synced_query: String,
}

impl Default for DiffView {
    fn default() -> Self {
        Self {
            script: String::new(),
            name: String::new(),
            print_name: String::new(),
            custom: false,
            error: None,
            rev: 0,
            hint: String::new(),
            hint_at: None,
            left: Vec::new(),
            right: Vec::new(),
            left_chg: Vec::new(),
            right_chg: Vec::new(),
            changes: Vec::new(),
            hunks: Vec::new(),
            cur: 0,
            query: rune::TextEdit::new(""),
            left_spans: Vec::new(),
            right_spans: Vec::new(),
            hit_pos: Vec::new(),
            hit_cur: 0,
            synced_query: String::new(),
        }
    }
}

impl DiffView {
    /// 在窗口里闪一条操作提示（复制成功等），超时由 [`diff_window_poll`] 清掉
    pub fn flash_hint(&mut self, text: &str) {
        self.hint = text.to_owned();
        self.hint_at = Some(Instant::now());
    }

    /// 搜索框内容变了就重算命中（每帧在窗口 poll 里调用；没变返回 false）
    pub fn sync_search(&mut self) -> bool {
        if self.query.text == self.synced_query {
            return false;
        }
        self.synced_query = self.query.text.clone();
        self.left_spans = vec![Vec::new(); self.left.len()];
        self.right_spans = vec![Vec::new(); self.right.len()];
        self.hit_pos.clear();
        let q = self.query.text.trim().to_ascii_lowercase();
        if q.is_empty() {
            self.hit_cur = 0;
            return true;
        }
        let mut next = 0usize;
        for side_right in [false, true] {
            let lines = if side_right { &self.right } else { &self.left };
            for (i, line) in lines.iter().enumerate() {
                let low = line.to_ascii_lowercase();
                if low.len() < q.len() {
                    continue;
                }
                let mut from = 0usize;
                while from + q.len() <= low.len() {
                    let Some(rel) = low[from..].find(&q) else { break };
                    let s = from + rel;
                    let e = s + q.len();
                    let hr = HitRange { start: s, end: e, idx: next };
                    if side_right {
                        self.right_spans[i].push(hr);
                    } else {
                        self.left_spans[i].push(hr);
                    }
                    self.hit_pos.push((side_right, i));
                    next += 1;
                    from = e.max(s + 1);
                }
            }
        }
        if self.hit_cur >= next {
            self.hit_cur = 0;
        }
        true
    }

    pub fn hit_total(&self) -> usize {
        self.hit_pos.len()
    }

    /// 在当前命中之间前后切换（循环），返回需要滚到的行的键
    pub fn step_hit(&mut self, delta: i32) -> Option<String> {
        let n = self.hit_pos.len();
        if n == 0 {
            return None;
        }
        let cur = (self.hit_cur.min(n - 1)) as i32;
        let next = ((cur + delta) % n as i32 + n as i32) % n as i32;
        self.hit_cur = next as usize;
        Some(hit_key(&self.hit_pos[self.hit_cur]))
    }

    pub fn clear_search(&mut self) {
        self.query = rune::TextEdit::new("");
        let _ = self.sync_search();
    }
}

fn hit_key(pos: &(bool, usize)) -> String {
    if pos.0 {
        format!("diff-line-{}", pos.1)
    } else {
        format!("diff-left-{}", pos.1)
    }
}

/// 跳到下一处 / 上一处差异块，返回要滚到的行键（左右两栏各一个，可能只有一栏）
pub fn step_hunk(v: &mut DiffView, delta: i32) -> Vec<String> {
    let n = v.hunks.len();
    if n == 0 {
        return Vec::new();
    }
    let cur = (v.cur.min(n - 1)) as i32;
    let next = ((cur + delta) % n as i32 + n as i32) % n as i32;
    v.cur = next as usize;
    hunk_keys(&v.hunks[v.cur])
}

fn hunk_keys(h: &(Option<usize>, Option<usize>)) -> Vec<String> {
    let mut keys = Vec::new();
    if let Some(l) = h.0 {
        keys.push(format!("diff-left-{l}"));
    }
    if let Some(r) = h.1 {
        keys.push(format!("diff-line-{r}"));
    }
    keys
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
            // 主线 watch(hasWeaponTab)：武器页签消失时退回基础页签
            if !r.is_weapon && s.qc_ui.tab == 2 {
                s.qc_ui.tab = 0;
            }
            s.qc_weapon_report = Some(r);
            s.qc_weapon_sel = 0;
        }
        Err(e) => {
            if s.qc_ui.tab == 2 {
                s.qc_ui.tab = 0;
            }
            s.qc_weapon_report = Some(WeaponReport::default());
            s.toast_err(e.to_string());
        }
    }
    s.qc_weapon_key = key;
    s.qc_fire_pick.clear();
    s.qc_shots = rune::TextEdit::new("5");
    s.audition.stop();
}

static DIFF_REV: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

fn next_rev() -> u64 {
    DIFF_REV.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

fn diff_window_title(v: &DiffView) -> String {
    let name = v.name.trim();
    if name.is_empty() {
        "脚本比对".to_owned()
    } else {
        format!("脚本比对 · {name}")
    }
}

/// 用一对脚本文本构建比对视图（LCS 差异 + 差异块 + 初始状态）
fn build_view(
    script: &str,
    name: &str,
    print_name: &str,
    vanilla: Option<&str>,
    current: Option<&str>,
    custom: bool,
) -> DiffView {
    let mut view = DiffView {
        rev: next_rev(),
        script: script.to_owned(),
        name: name.to_owned(),
        print_name: print_name.to_owned(),
        custom,
        ..DiffView::default()
    };
    let left: Vec<String> = vanilla
        .map(|t| t.lines().map(str::to_owned).collect())
        .unwrap_or_default();
    let right: Vec<String> = current
        .map(|t| t.lines().map(str::to_owned).collect())
        .unwrap_or_default();
    let (lchg, rchg, changes, hunks) = line_diff(&left, &right);
    view.left = left;
    view.right = right;
    view.left_chg = lchg;
    view.right_chg = rchg;
    view.changes = changes;
    view.hunks = hunks;
    view.cur = 0;
    view
}

/// 打开脚本比对窗口：读原版 + MOD 两边脚本原文。
/// 窗口已开时复用同一个窗口（换内容 + 标题 + 置前），与主线 `script_diff::open` 一致。
pub fn open_diff(s: &mut App, tx: &mut Tx, script: &str, name: &str) {
    let Some(idx) = s.selected else { return };
    let Some(m) = s.mods.get(idx) else { return };
    let key = m.key.clone();
    let root = s.active_lib_root();
    let view = match weapons::script_pair(&root, &key, script) {
        Ok(pair) => build_view(
            &pair.script,
            &pair.name,
            &pair.print_name,
            pair.vanilla.as_deref(),
            pair.current.as_deref(),
            pair.custom,
        ),
        Err(e) => DiffView {
            rev: next_rev(),
            script: script.to_owned(),
            name: name.to_owned(),
            error: Some(e.to_string()),
            ..DiffView::default()
        },
    };
    present_diff(s, tx, view);
}

/// 把比对内容送进独立窗口：首次创建，之后复用并聚焦。
pub fn present_diff(s: &mut App, tx: &mut Tx, view: DiffView) {
    let title = diff_window_title(&view);
    let rev = view.rev;
    s.qc_diff = Some(view);
    // 新内容：清掉窗口里的旧选区，等新布局出来后滚到第一处差异
    s.diff_seen_rev = 0;
    s.diff_scroll_pending = Some((rev, 3));
    if s.diff_win_open {
        // 已开：窗口自己的 poll 会把标题换掉，这里先聚焦
        tx.focus_window(DIFF_WIN_KEY);
        return;
    }
    s.diff_win_open = true;
    s.diff_win_title = title.clone();
    tx.open_shared_window(
        rune::SharedWindowSpec::new(DIFF_WIN_KEY, title, (DIFF_WIN_W, DIFF_WIN_H), diff_window_view)
            .min_size(DIFF_WIN_MIN)
            .poll(diff_window_poll)
            .on_close(|s: &mut App, _tx| {
                s.diff_win_open = false;
                s.qc_diff = None;
                s.diff_win_title.clear();
                s.diff_scroll_pending = None;
                s.diff_seen_rev = 0;
            })
            .on_open_failed(|s: &mut App, reason: &str, _tx| {
                s.diff_win_open = false;
                s.qc_diff = None;
                s.diff_win_title.clear();
                s.diff_scroll_pending = None;
                s.toast_err(format!("无法打开脚本比对窗口：{reason}"));
            }),
    );
}

/// 逐行 LCS 差异：返回（左侧逐行差异、右侧逐行差异、右侧差异行下标、差异块列表）。
/// 差异块 = 连续的有差异行合并成一块（与主线 ScriptDiff.vue 的 hunk 一致）。
fn line_diff(
    left: &[String],
    right: &[String],
) -> (
    Vec<bool>,
    Vec<bool>,
    Vec<usize>,
    Vec<(Option<usize>, Option<usize>)>,
) {
    let n = left.len();
    let m = right.len();
    // 超长脚本（几千行）退回「按行号配对」的粗比对，避免 LCS 表占内存
    if n.saturating_mul(m) > 4_000_000 {
        let l: Vec<bool> = (0..n).map(|i| left.get(i) != right.get(i)).collect();
        let r: Vec<bool> = (0..m).map(|i| left.get(i) != right.get(i)).collect();
        let changes: Vec<usize> = (0..m).filter(|i| r[*i]).collect();
        let mut hunks: Vec<(Option<usize>, Option<usize>)> = Vec::new();
        let mut in_hunk = false;
        for i in 0..n.max(m) {
            let lc = l.get(i).copied().unwrap_or(false);
            let rc = r.get(i).copied().unwrap_or(false);
            if lc || rc {
                if in_hunk {
                    if let Some(last) = hunks.last_mut() {
                        if lc && last.0.is_none() {
                            last.0 = Some(i);
                        }
                        if rc && last.1.is_none() {
                            last.1 = Some(i);
                        }
                    }
                } else {
                    hunks.push((
                        if lc { Some(i) } else { None },
                        if rc { Some(i) } else { None },
                    ));
                    in_hunk = true;
                }
            } else {
                in_hunk = false;
            }
        }
        return (l, r, changes, hunks);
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
    let mut lchg = vec![false; n];
    let mut rchg = vec![false; m];
    let mut hunks: Vec<(Option<usize>, Option<usize>)> = Vec::new();
    let (mut i, mut j) = (0usize, 0usize);
    let mut open = false;
    let mark = |li: Option<usize>, ri: Option<usize>, hunks: &mut Vec<(Option<usize>, Option<usize>)>, open: &mut bool| {
        if !*open {
            hunks.push((None, None));
            *open = true;
        }
        if let Some(last) = hunks.last_mut() {
            if li.is_some() && last.0.is_none() {
                last.0 = li;
            }
            if ri.is_some() && last.1.is_none() {
                last.1 = ri;
            }
        }
    };
    while i < n && j < m {
        if left[i] == right[j] {
            open = false;
            i += 1;
            j += 1;
        } else if dp[i + 1][j] >= dp[i][j + 1] {
            lchg[i] = true;
            mark(Some(i), None, &mut hunks, &mut open);
            i += 1;
        } else {
            rchg[j] = true;
            mark(None, Some(j), &mut hunks, &mut open);
            j += 1;
        }
    }
    while i < n {
        lchg[i] = true;
        mark(Some(i), None, &mut hunks, &mut open);
        i += 1;
    }
    while j < m {
        rchg[j] = true;
        mark(None, Some(j), &mut hunks, &mut open);
        j += 1;
    }
    let changes = (0..m).filter(|k| rchg[*k]).collect();
    (lchg, rchg, changes, hunks)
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

/// 动作按钮：主按钮 = 强调色底，次按钮 = 浅底描边
pub fn action_btn(label: String, primary: bool) -> El {
    let b = row()
        .h(28.0)
        .px(11.0)
        .center_y()
        .gap(4.0)
        .radius(7.0)
        .cursor(rune::Cursor::Pointer)
        .label(label.clone());
    if primary {
        b.fill(tok::accent())
            .border(1.0, tok::accent_deep())
            .child(text(label).font(TextStyle::new(11.0, 600.0)).color(Color::WHITE))
    } else {
        b.fill(tok::fill())
            .border(1.0, tok::border_strong())
            .child(text(label).font(TextStyle::new(11.0, 550.0)).color(tok::text()))
    }
}

/// 可切换的小胶囊（开火声、枪数预设等）
pub fn pill(label: String, on: bool, tip: String) -> El {
    row()
        .h(24.0)
        .px(8.0)
        .center_y()
        .radius(6.0)
        .fill(if on { tok::accent_soft() } else { tok::fill() })
        .border(1.0, if on { tok::accent_line() } else { tok::border() })
        .cursor(rune::Cursor::Pointer)
        .label(tip)
        .child(
            text(label)
                .font(TextStyle::new(10.5, if on { 600.0 } else { 450.0 }))
                .color(if on { tok::accent_text() } else { tok::text2() }),
        )
}

/// 枪数输入框（只收数字；非法内容按 5 发算）
pub fn shots_input(
    edit: &rune::TextEdit,
    key: &str,
    label: &str,
    k: &Kit,
    on_edit: impl Fn(&mut App) -> &mut rune::TextEdit + 'static,
) -> El {
    rune_kit::TextInput::new(edit)
        .label(label.to_owned())
        .width(Some(58.0))
        .height(26.0)
        .text_style(TextStyle::new(11.0, 500.0).mono())
        .on_edit(move |s: &mut App| on_edit(s))
        .on_key_preview(|_s: &mut App, ev: &rune::KeyEvent, _tx: &mut Tx| match &ev.key {
            rune::Key::Text(t) => t.chars().any(|c| !c.is_ascii_digit()),
            _ => false,
        })
        .build(k)
        .key(key)
}

/// 试听进度条 + 音量 / 静音 + 停止（质检武器页与物品档案共用）
pub fn audition_bar(s: &App, _k: &Kit) -> El {
    let a = &s.audition;
    let active = a.has_key();
    let playing = active && a.playing;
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
        .cursor(if active { rune::Cursor::Pointer } else { rune::Cursor::Default })
        .label("试听进度")
        .on_drag(|s: &mut App, d: &mut rune::Drag, _tx: &mut Tx| {
            if d.w <= 0.0 || !s.audition.has_key() {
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
    let shown_label = if playing {
        if a.label.is_empty() {
            "正在试听".to_owned()
        } else {
            format!("{}…", a.label)
        }
    } else if active {
        a.label.clone()
    } else {
        "未播放".to_owned()
    };
    let vol_pct = if a.muted { 0 } else { (a.volume * 100.0).round() as i32 };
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
            text(shown_label)
                .font(TextStyle::new(11.0, 500.0))
                .color(if playing { tok::accent_text() } else { tok::text() })
                .truncate(),
        );
    r = r
        .child(bar)
        .child(
            text(format!("{:.1} / {:.1} 秒", a.pos, a.duration))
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
            text(format!("{vol_pct}%"))
                .font(TextStyle::new(10.0, 400.0).mono())
                .color(tok::text3()),
        )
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

fn num_of(v: Option<&str>) -> Option<f64> {
    v?.trim().parse::<f64>().ok()
}

/// 对齐主线 dirOf：当前值比原版大 → up（红 ↑），小 → down（绿 ↓）
fn dir_of(current: Option<&str>, base: Option<&str>) -> Option<&'static str> {
    let a = num_of(base)?;
    let b = num_of(current)?;
    if a == b {
        None
    } else if b > a {
        Some("up")
    } else {
        Some("down")
    }
}

fn arrow_el(dir: Option<&'static str>) -> El {
    match dir {
        Some("up") => text("↑".to_owned())
            .font(TextStyle::new(11.0, 700.0))
            .color(tok::danger_text())
            .label("比原版增加".to_owned()),
        Some("down") => text("↓".to_owned())
            .font(TextStyle::new(11.0, 700.0))
            .color(tok::ok_text())
            .label("比原版减少".to_owned()),
        _ => text(String::new()).font(TextStyle::new(11.0, 700.0)),
    }
}

/// 关键数值格，对齐主线 `.qc-wstat`
fn stat_chip(label: &str, st: &Option<StatVal>, unit: &str, extra: &str) -> Option<El> {
    let st = st.as_ref()?;
    let src_mod = st.source == "mod";
    let dir = if src_mod {
        dir_of(Some(&st.value), st.vanilla.as_deref())
    } else {
        None
    };
    let title = if src_mod {
        if let Some(v) = &st.vanilla {
            format!("MOD 改成 {}（原版 {}）", st.value, v)
        } else {
            format!("MOD 值 {}", st.value)
        }
    } else {
        format!("原版值 {}（MOD 没改）", st.value)
    };
    let main = row()
        .w_full()
        .center_y()
        .gap(5.0)
        .child(text(label.to_owned()).font(TextStyle::new(10.5, 400.0)).color(tok::text3()))
        .child(
            row()
                .gap(1.0)
                .center_y()
                .child(
                    text(format!("{}{}", st.value, unit))
                        .font(TextStyle::new(12.0, 600.0).mono())
                        .color(tok::text()),
                )
                .child(arrow_el(dir)),
        )
        .child(
            text(if src_mod { "MOD" } else { "原版" }.to_owned())
                .font(TextStyle::new(9.5, 500.0))
                .color(if src_mod { tok::accent_text() } else { tok::text3() }),
        );
    let mut cell = col()
        .w(152.0)
        .gap(2.0)
        .px(9.0)
        .py(7.0)
        .radius(7.0)
        .fill(tok::panel())
        .border(1.0, tok::border())
        .label(title)
        .child(main);
    if !extra.is_empty() {
        cell = cell.child(
            text(extra.to_owned())
                .font(TextStyle::new(9.5, 400.0))
                .color(tok::text3())
                .truncate(),
        );
    }
    Some(cell)
}

/// 改动内容四列表格的一行：项目 / 参数 / 原版 / MOD 当前
fn change_row(label: &str, key: &str, vanilla: Option<&str>, current: Option<&str>) -> El {
    let cur = current.unwrap_or("（已删除）");
    let van = vanilla.unwrap_or("（无）");
    let dir = dir_of(current, vanilla);
    row()
        .w_full()
        .gap(10.0)
        .items_center()
        .py(3.0)
        .border_sides([0.0, 0.0, 1.0, 0.0], tok::border())
        .child(text(label.to_owned()).font(TextStyle::new(11.0, 400.0)).color(tok::text()).w(130.0).truncate())
        .child(
            text(key.to_owned())
                .font(TextStyle::new(10.5, 400.0).mono())
                .color(tok::text2())
                .w(170.0)
                .truncate()
                .label(key.to_owned()),
        )
        .child(
            text(van.to_owned())
                .font(TextStyle::new(10.5, 400.0).mono())
                .color(tok::text2())
                .w(0.0)
                .grow(1.0)
                .min_w(0.0)
                .truncate()
                .label(van.to_owned()),
        )
        .child(
            row()
                .w(0.0)
                .grow(1.0)
                .min_w(0.0)
                .gap(3.0)
                .center_y()
                .child(
                    text(cur.to_owned())
                        .font(TextStyle::new(10.5, 400.0).mono())
                        .color(if current.is_none() { tok::text3() } else { tok::text2() })
                        .truncate()
                        .label(cur.to_owned()),
                )
                .child(arrow_el(dir)),
        )
}

/// 试听台：开火声选择 + 枪数输入 / 预设 + 动作按钮 + 进度条 / 音量
fn audition_console(s: &App, info: &WeaponInfo, wi: usize, k: &Kit) -> Option<El> {
    let has_any = info.sounds.iter().any(playback::playable);
    if !has_any {
        return None;
    }
    let fire_opts = playback::qc_fire_options(info);
    let fire_ev = playback::qc_fire_event(info, &s.qc_fire_pick);
    let auto_reload = info.fire_cycle.as_ref().map(|c| c.auto_reload).unwrap_or(false);
    let has_reload = !playback::reload_sounds(&info.sounds).is_empty();
    let has_deploy = !playback::deploy_sounds(&info.sounds).is_empty();
    let has_zoom = !playback::zoom_sounds(&info.sounds).is_empty();

    let mut body = col().w_full().gap(9.0);
    body = body.child(
        row()
            .w_full()
            .center_y()
            .justify_between()
            .child(
                text("试听".to_owned())
                    .font(TextStyle::new(12.0, 650.0))
                    .color(tok::text()),
            )
            .child(
                text("按实际射击循环连发（含拉栓 / 装填动作声）".to_owned())
                    .font(TextStyle::new(10.0, 400.0))
                    .color(tok::text3()),
            ),
    );

    // 开火声候选（有多个可播开火事件时让用户挑一个当主声音）
    if fire_opts.len() > 1 {
        let cur_event = fire_ev.map(|e| e.event.clone()).unwrap_or_default();
        let mut chips = row().gap(5.0).center_y().flex_wrap();
        for f in &fire_opts {
            let on = f.event == cur_event;
            let label = f.label.clone();
            let ev = f.event.clone();
            let tip = format!("用 {} 作为连发试听的开火声", f.event);
            chips = chips
                .child(pill(label, on, tip))
                .on_press(move |s: &mut App, _tx: &mut Tx| s.qc_fire_pick = ev.clone());
        }
        body = body.child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .items_start()
                .child(
                    text("开火声".to_owned())
                        .font(TextStyle::new(10.5, 500.0))
                        .color(tok::text3()),
                )
                .child(chips),
        );
    }

    // 枪数 + 预设 + 射速
    if fire_ev.is_some() {
        let count = playback::parse_shots(&s.qc_shots);
        let mut row_parts = row().gap(5.0).center_y().flex_wrap();
        for (n, label) in playback::qc_shot_presets(info) {
            let on = count == n;
            row_parts = row_parts.child(pill(label, on, format!("连发 {n} 发"))).on_press(move |s: &mut App, _tx: &mut Tx| {
                s.qc_shots = rune::TextEdit::new(&n.to_string());
            });
        }
        let rate = playback::qc_cycle_rate(info);
        body = body.child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .flex_wrap()
                .child(
                    text("枪数".to_owned())
                        .font(TextStyle::new(10.5, 500.0))
                        .color(tok::text3()),
                )
                .child(shots_input(&s.qc_shots, "qc-shots", "开火试听的枪数", k, |s| &mut s.qc_shots))
                .child(row_parts)
                .child(
                    text(format!("射速 {rate}"))
                        .font(TextStyle::new(10.5, 400.0))
                        .color(tok::text3()),
                ),
        );
    }

    // 动作按钮
    let label = if s.audition.playing && !s.audition.label.is_empty() {
        format!("{}…", s.audition.label)
    } else {
        String::new()
    };
    let mut actions = row().w_full().gap(6.0).center_y().flex_wrap();
    if fire_ev.is_some() {
        let count = playback::parse_shots(&s.qc_shots);
        actions = actions.child(
            action_btn(format!("开火 {count} 发"), true)
                .on_press(move |s: &mut App, _tx: &mut Tx| playback::play_qc_fire(s, wi)),
        );
        if !auto_reload {
            actions = actions.child(
                action_btn("开火 + 换弹".to_owned(), false)
                    .on_press(move |s: &mut App, _tx: &mut Tx| playback::play_qc_fire_reload(s, wi)),
            );
        }
    }
    if has_reload {
        actions = actions.child(
            action_btn("换弹".to_owned(), false)
                .on_press(move |s: &mut App, _tx: &mut Tx| playback::play_qc_reload(s, wi)),
        );
    }
    if has_deploy {
        actions = actions.child(
            action_btn("切枪".to_owned(), false)
                .on_press(move |s: &mut App, _tx: &mut Tx| playback::play_qc_role(s, wi, "deploy")),
        );
    }
    if has_zoom {
        actions = actions.child(
            action_btn("开镜".to_owned(), false)
                .on_press(move |s: &mut App, _tx: &mut Tx| playback::play_qc_role(s, wi, "zoom")),
        );
    }
    if s.audition.playing {
        actions = actions.child(
            action_btn("■ 停止".to_owned(), false).on_press(|s: &mut App, _tx: &mut Tx| s.audition.stop()),
        );
    }
    if !label.is_empty() {
        actions = actions.child(
            text(label)
                .font(TextStyle::new(11.0, 550.0))
                .color(tok::accent_text()),
        );
    }
    body = body.child(actions).child(audition_bar(s, k));

    Some(
        col()
            .w_full()
            .gap(9.0)
            .px(12.0)
            .py(10.0)
            .radius(10.0)
            .fill(tok::fill_soft())
            .border(1.0, tok::border())
            .child(body),
    )
}

/// 单条声音事件：▶ 试听按钮 + 标签 + 来源 + 事件名 + wave 列表（只读）
fn sound_row(s: &App, info_key: &str, wi: usize, snd: &WeaponSound, si: usize) -> El {
    let still = !playback::playable(snd);
    let mut head = row().gap(6.0).center_y().flex_wrap();
    let playing = s.audition.key == format!("qc:single:{info_key}:{}", snd.event) && s.audition.playing;
    let btn = row()
        .size(24.0, 24.0)
        .center()
        .radius(6.0)
        .fill(if playing { tok::accent_soft() } else { tok::fill() })
        .border(1.0, if playing { tok::accent_line() } else { tok::border() })
        .cursor(if still { rune::Cursor::Default } else { rune::Cursor::Pointer })
        .label(if still {
            format!("{} 没有可播放的音频", snd.event)
        } else {
            format!("试听 {}", snd.event)
        })
        .on_press(move |s: &mut App, _tx: &mut Tx| {
            if !still {
                playback::play_qc_single(s, wi, si);
            }
        })
        .child(icon(if playing { &PAUSE } else { &PLAY }, 9.0).color(if still {
            tok::text3()
        } else if playing {
            tok::accent_text()
        } else {
            tok::text2()
        }));
    head = head.child(btn).child(
        text(snd.label.clone())
            .font(TextStyle::new(11.5, 550.0))
            .color(if still { tok::text3() } else { tok::text() }),
    );
    if snd.missing {
        head = head.child(chip("事件表里找不到定义", tok::warn_text(), tok::warn_soft(), tok::warn_line()));
    } else if snd.source == "mod" {
        head = head.child(chip("MOD", tok::accent_text(), tok::accent_soft(), tok::accent_line()));
    } else {
        head = head.child(chip("原版", tok::text3(), tok::fill(), tok::border()));
    }
    if !snd.event.is_empty() {
        head = head.child(
            text(snd.event.clone())
                .font(TextStyle::new(9.5, 400.0).mono())
                .color(tok::text3()),
        );
    }
    let mut waves = row().w_full().gap(5.0).flex_wrap();
    if snd.waves.is_empty() && !snd.missing {
        waves = waves.child(text("事件表里没写 wave".to_owned()).font(TextStyle::new(10.5, 400.0)).color(tok::text3()));
    }
    for w in &snd.waves {
        let missing = w.source == "missing";
        let name = w.path.rsplit('/').next().unwrap_or(&w.path).to_owned();
        waves = waves.child(
            row()
                .h(20.0)
                .px(6.0)
                .center_y()
                .gap(4.0)
                .radius(5.0)
                .fill(if missing { tok::warn_soft() } else { tok::fill() })
                .border(1.0, if missing { tok::warn_line() } else { tok::border() })
                .label(if missing { format!("缺失：{}", w.path) } else { w.path.clone() })
                .child(
                    text(name)
                        .font(TextStyle::new(9.5, 400.0).mono())
                        .color(if missing { tok::warn_text() } else if w.source == "mod" { tok::accent_text() } else { tok::text3() }),
                ),
        );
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

/// 武器页签主体（对齐主线 `.qc-weapon` / `.qc-wtabs` / `.qc-wcard`）。
pub fn weapon_page(s: &App, k: &Kit) -> El {
    let Some(report) = s.qc_weapon_report.as_ref() else {
        return col().w_full().gap(10.0).px(26.0).py(16.0).child(
            text("正在解析武器改动…".to_owned())
                .font(TextStyle::new(12.5, 400.0))
                .color(tok::text3()),
        );
    };
    let mut body = col().w_full().gap(10.0).px(26.0).pt(14.0).pb(18.0);
    if let Some(note) = &report.note {
        body = body.child(
            text(note.clone())
                .font(TextStyle::new(11.5, 400.0))
                .color(tok::warn_text())
                .wrap(),
        );
    }
    if report.weapons.is_empty() {
        body = body.child(
            text("没有解析到改了哪些武器。".to_owned())
                .font(TextStyle::new(12.5, 400.0))
                .color(tok::text3()),
        );
        return body;
    }
    let sel = s.qc_weapon_sel.min(report.weapons.len() - 1);
    // 多把武器：二级页签 .qc-wtabs，底部分隔线，数字圆角计数
    if report.weapons.len() > 1 {
        let mut tabs = row()
            .w_full()
            .flex_wrap()
            .gap(5.0)
            .pb(8.0)
            .border_sides([0.0, 0.0, 1.0, 0.0], tok::border());
        for (i, w) in report.weapons.iter().enumerate() {
            let on = i == sel;
            let n = w.changes.len();
            let tip = if n > 0 {
                format!("{} · 改了 {} 项", w.script, n)
            } else {
                w.script.clone()
            };
            tabs = tabs.child(
                row()
                    .h(26.0)
                    .px(10.0)
                    .center_y()
                    .gap(5.0)
                    .radius(7.0)
                    .fill(if on { tok::accent_soft() } else { tok::fill() })
                    .border(1.0, if on { tok::accent_line() } else { tok::border() })
                    .cursor(rune::Cursor::Pointer)
                    .label(tip)
                    .on_press(move |s: &mut App, _tx: &mut Tx| {
                        s.qc_weapon_sel = i;
                        s.qc_fire_pick.clear();
                        s.audition.stop();
                    })
                    .child(
                        text(w.name.clone())
                            .font(TextStyle::new(11.5, if on { 600.0 } else { 400.0 }))
                            .color(if on { tok::accent_text() } else { tok::text2() }),
                    )
                    .children(if n > 0 {
                        vec![row()
                            .h(15.0)
                            .min_w(16.0)
                            .px(4.0)
                            .center()
                            .radius(999.0)
                            .fill(if on { tok::panel() } else { tok::hover_strong() })
                            .child(
                                text(n.to_string())
                                    .font(TextStyle::new(9.5, 500.0).mono())
                                    .color(if on { tok::accent_text() } else { tok::text3() }),
                            )]
                    } else {
                        Vec::new()
                    }),
            );
        }
        body = body.child(tabs);
    }
    let info = &report.weapons[sel];
    // .qc-wcard：当前选中武器的一张独立卡片
    let mut card = col()
        .w_full()
        .gap(10.0)
        .px(14.0)
        .pt(12.0)
        .pb(14.0)
        .radius(10.0)
        .fill(tok::fill())
        .border(1.0, tok::border());

    // 卡片头：名称 / printname / 脚本路径 + 右侧标签与「脚本比对」动作按钮
    let mut wtags = row().gap(5.0).center_y().flex_wrap();
    if info.custom {
        wtags = wtags.child(chip(
            "自定义脚本",
            tok::text2(),
            tok::hover_strong(),
            tok::border(),
        ));
    } else if info.script_changed {
        let script = info.script.clone();
        let name = info.name.clone();
        wtags = wtags.child(
            row()
                .h(24.0)
                .px(8.0)
                .center_y()
                .gap(4.0)
                .radius(7.0)
                .fill(tok::panel())
                .border(1.0, tok::warn_line())
                .cursor(rune::Cursor::Pointer)
                .label(format!(
                    "打开独立窗口，比对原版脚本与当前 MOD 脚本的差异（差异行淡黄色高亮）：{}",
                    script
                ))
                .on_press(move |s: &mut App, tx: &mut Tx| open_diff(s, tx, &script, &name))
                .child(icon(&COPY, 12.0).color(tok::warn_text()))
                .child(
                    text("脚本比对".to_owned())
                        .font(TextStyle::new(11.0, 500.0))
                        .color(tok::warn_text()),
                ),
        );
    }
    if info.sound_only {
        wtags = wtags.child(chip(
            "仅替换声音",
            tok::info_text(),
            tok::info_soft(),
            tok::info_line(),
        ));
    }
    card = card.child(
        row()
            .w_full()
            .gap(10.0)
            .items_center()
            .flex_wrap()
            .child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .gap(3.0)
                    .child(
                        row()
                            .gap(8.0)
                            .center_y()
                            .flex_wrap()
                            .child(
                                text(info.name.clone())
                                    .font(TextStyle::new(13.5, 600.0))
                                    .color(tok::text()),
                            )
                            .children(if info.print_name.is_empty() || info.print_name == info.name {
                                Vec::new()
                            } else {
                                vec![text(info.print_name.clone())
                                    .font(TextStyle::new(11.0, 400.0))
                                    .color(tok::text3())]
                            })
                            .child(
                                text(info.script.clone())
                                    .font(TextStyle::new(10.5, 400.0).mono())
                                    .color(tok::text3())
                                    .label(info.script.clone()),
                            ),
                    ),
            )
            .child(wtags),
    );

    // 关键数值（对齐主线 statCells：单位、↑↓、MOD / 原版来源、射速附加说明）
    let ct = num_of(info.stats.cycle_time.as_ref().map(|v| v.value.as_str()));
    let auto_reload = info.fire_cycle.as_ref().map(|c| c.auto_reload).unwrap_or(false);
    let fire_sec = (ct.unwrap_or(0.1).max(info.fire_cycle.as_ref().and_then(|c| c.interval).unwrap_or(0.0) as f64))
        .clamp(0.03, 30.0);
    let cycle_extra = ct.filter(|v| *v > 0.0).map(|v| {
        if auto_reload {
            format!("单发装填，实际约 {} 发/分（{} 秒/发）", (60.0 / fire_sec).round(), fire_sec)
        } else {
            format!("约 {} 发/分", (60.0 / v).round())
        }
    }).unwrap_or_default();
    let mut stats = row().w_full().flex_wrap().gap(8.0);
    for (label, st, unit, extra) in [
        ("伤害", &info.stats.damage, "", String::new()),
        ("射击间隔", &info.stats.cycle_time, "秒", cycle_extra),
        ("弹匣容量", &info.stats.clip_size, "发", String::new()),
        ("单发装填", &info.stats.reload_duration, "秒", String::new()),
        ("弹丸数", &info.stats.bullets, "颗", String::new()),
    ] {
        let valid = label != "弹匣容量"
            && label != "单发装填"
            || st.as_ref().is_some_and(|v| num_of(Some(&v.value)).is_some_and(|n| n > 0.0));
        if valid {
            if let Some(c) = stat_chip(label, st, unit, &extra) {
                stats = stats.child(c);
            }
        }
    }
    card = card.child(stats);

    // 试听台
    if let Some(console) = audition_console(s, info, sel, k) {
        card = card.child(
            col()
                .w_full()
                .gap(8.0)
                .mt(2.0)
                .px(10.0)
                .pt(9.0)
                .pb(10.0)
                .radius(8.0)
                .fill(tok::panel())
                .border(1.0, tok::accent_line())
                .child(console),
        );
    }

    // 改动内容：项目 / 参数 / 原版 / MOD 当前 四列表格
    let mut changes = col().w_full().gap(8.0).mt(2.0);
    changes = changes.child(
        text("改动内容".to_owned())
            .font(TextStyle::new(11.0, 600.0))
            .color(tok::text2()),
    );
    if info.custom {
        changes = changes.child(
            text("MOD 新增的武器脚本，原版没有同名脚本，无法逐项对比。".to_owned())
                .font(TextStyle::new(11.0, 400.0))
                .color(tok::text3()),
        );
    } else if info.changes.is_empty() {
        changes = changes.child(
            text("脚本字段和原版完全一致（数值、特效等都没改）。".to_owned())
                .font(TextStyle::new(11.0, 400.0))
                .color(tok::text3()),
        );
    } else {
        changes = changes.child(
            row()
                .w_full()
                .gap(10.0)
                .items_center()
                .pb(4.0)
                .border_sides([0.0, 0.0, 1.0, 0.0], tok::border())
                .child(text("项目".to_owned()).font(TextStyle::new(11.0, 500.0)).color(tok::text3()).w(130.0))
                .child(text("参数".to_owned()).font(TextStyle::new(11.0, 500.0)).color(tok::text3()).w(170.0))
                .child(text("原版".to_owned()).font(TextStyle::new(11.0, 500.0)).color(tok::text3()).w(0.0).grow(1.0))
                .child(text("MOD 当前".to_owned()).font(TextStyle::new(11.0, 500.0)).color(tok::text3()).w(0.0).grow(1.0)),
        );
        for c in &info.changes {
            changes = changes.child(change_row(
                &c.label,
                &c.key,
                c.vanilla.as_deref(),
                c.current.as_deref(),
            ));
        }
    }
    card = card.child(changes);

    // 声音事件：按角色分组，每条一个 ▶ 试听按钮
    let mut sounds_col = col().w_full().gap(8.0).mt(2.0);
    sounds_col = sounds_col.child(
        text(format!("声音（{}）", info.sounds.len()))
            .font(TextStyle::new(11.0, 600.0))
            .color(tok::text2()),
    );
    if info.sounds.is_empty() {
        sounds_col = sounds_col.child(
            text("没找到这把武器的声音事件。".to_owned())
                .font(TextStyle::new(11.0, 400.0))
                .color(tok::text3()),
        );
    } else {
        let mut list = col().w_full().gap(5.0);
        for (gname, idxs) in playback::qc_sound_groups(info) {
            list = list.child(
                row()
                    .w_full()
                    .gap(6.0)
                    .center_y()
                    .mt(4.0)
                    .child(
                        text(gname)
                            .font(TextStyle::new(11.0, 600.0))
                            .color(tok::text3()),
                    ),
            );
            for si in idxs {
                if let Some(snd) = info.sounds.get(si) {
                    list = list.child(sound_row(s, &info.key, sel, snd, si));
                }
            }
        }
        sounds_col = sounds_col.child(list);
    }
    card = card.child(sounds_col);
    body = body.child(card);
    body
}
/* ------------------------------------------------------------------ */
/* 脚本比对独立窗口                                                    */
/* ------------------------------------------------------------------ */

/// 窗口 poll：同步搜索命中、标题、提示语超时、换内容后清选区并滚到第一处差异。
/// 返回 true 让共享同一 App 的窗口重建界面。
fn diff_window_poll(s: &mut App, _t: f64, tx: &mut Tx) -> bool {
    let mut dirty = false;
    if let Some(v) = s.qc_diff.as_ref() {
        let want = diff_window_title(v);
        if s.diff_win_title != want {
            s.diff_win_title = want.clone();
            tx.set_title(want);
        }
    }
    if let Some(v) = s.qc_diff.as_mut() {
        if v.sync_search() {
            dirty = true;
        }
        if let Some(at) = v.hint_at {
            if at.elapsed() >= Duration::from_millis(HINT_MS) {
                v.hint_at = None;
                v.hint.clear();
                dirty = true;
            } else {
                tx.wake_after(Duration::from_millis(240));
            }
        }
        if s.diff_seen_rev != v.rev {
            s.diff_seen_rev = v.rev;
            tx.clear_text_selection();
            s.diff_scroll_pending = Some((v.rev, 3));
            dirty = true;
        }
    }
    if let Some((rev, left)) = s.diff_scroll_pending {
        let keys = s
            .qc_diff
            .as_ref()
            .filter(|v| v.rev == rev)
            .and_then(|v| v.hunks.first())
            .map(hunk_keys)
            .unwrap_or_default();
        if !keys.is_empty() {
            for key in &keys {
                tx.scroll_into_view(key);
            }
        }
        s.diff_scroll_pending = if !keys.is_empty() && left > 1 {
            Some((rev, left - 1))
        } else {
            None
        };
        if s.diff_scroll_pending.is_some() {
            tx.wake_after(Duration::from_millis(60));
        }
    }
    dirty
}

/// 脚本正文的右键菜单：对齐主线（全选 Ctrl+A / 复制 Ctrl+C，没有选区时复制置灰）。
/// 「复制」沿用 Rune 内置的 `"copy"` 项（剪贴板由运行时写入）。
fn diff_menu_build(
    _s: &App,
    ctx: &rune::SelectionMenuContext,
    _builtin: rune::PopupMenu,
) -> rune::PopupMenu {
    rune::PopupMenu::new()
        .item(rune::PopupItem::new("sd-select-all", "全选").shortcut_hint("Ctrl+A"))
        .item(
            rune::PopupItem::new("copy", "复制")
                .enabled(!ctx.text().is_empty())
                .shortcut_hint("Ctrl+C"),
        )
}

/// 右键点了「全选」：只选右键所在那一栏（左栏 / 右栏各是一个 selection_group）
fn diff_menu_pick(_s: &mut App, id: &str, ctx: &rune::SelectionMenuContext, tx: &mut Tx) {
    if id == "sd-select-all" {
        let left = ctx
            .target_key()
            .map(|k| k.starts_with("diff-left"))
            .unwrap_or(false);
        tx.select_all_text(if left { "diff-left-group" } else { "diff-right-group" });
    }
}

#[allow(clippy::too_many_arguments)]
fn diff_column_line(
    line: &str,
    idx: usize,
    changed: bool,
    side_right: bool,
    in_cur_hunk: bool,
    hits: &[HitRange],
    hit_cur: usize,
    rev: u64,
    sel_color: Color,
) -> El {
    let bg = if changed {
        if side_right {
            tok::ok_soft()
        } else {
            tok::danger_soft()
        }
    } else {
        Color::TRANSPARENT
    };
    let mut r = row()
        .w_full()
        .min_h(18.0)
        .px(6.0)
        .items_start()
        .gap(8.0)
        .key(if side_right {
            format!("diff-line-{idx}")
        } else {
            format!("diff-left-{idx}")
        });
    if bg != Color::TRANSPARENT {
        r = r.fill(bg);
    }
    if in_cur_hunk {
        r = r.child(el().w(2.0).h(14.0).radius(1.0).fill(tok::accent()));
    }
    r = r.child(
        text(format!("{:>4}", idx + 1))
            .font(TextStyle::new(10.0, 400.0).mono())
            .color(tok::text3()),
    );
    let comment = line.trim_start().starts_with("//");
    let color = if comment { tok::text3() } else { tok::text() };
    // 正文是可选中文本：占满行内剩余宽度（空白处也能起拖 / 右键），
    // 行号不可选所以复制不会带上行号；左栏与右栏各是一个 selection_group，
    // 拖到另一栏不会串选（对应主线 ScriptDiff.vue 的 dragLock 锁栏）。
    let code_key = if side_right {
        format!("diff-right-code-{rev}-{idx}")
    } else {
        format!("diff-left-code-{rev}-{idx}")
    };
    let mut t = text(line.to_owned())
        .key(code_key)
        .font(TextStyle::new(11.0, 400.0).mono().lh(18.0))
        .color(color)
        .grow(1.0)
        .min_w(0.0)
        .min_h(18.0)
        .wrap()
        .selectable(true)
        // 在已有选区里按下并拖动时，重新开始拉选（浏览器行为），而不是拖走选中的文字
        .drag_selection(false)
        .selection_color(sel_color);
    if !hits.is_empty() {
        let mut spans = Vec::with_capacity(hits.len());
        for h in hits {
            let mut sp = Span::new(h.start, h.end);
            sp.bg = Some(if h.idx == hit_cur {
                tok::warn_text().alpha(0.6)
            } else {
                tok::warn_soft()
            });
            sp.bg_pad = 1.0;
            if h.idx == hit_cur {
                sp.color = Some(tok::text());
            }
            spans.push(sp);
        }
        t = t.spans(spans);
    }
    r.child(t)
}

#[allow(clippy::too_many_arguments)]
fn diff_column(
    lines: &[String],
    chg: &[bool],
    spans: &[Vec<HitRange>],
    hunk_range: Option<(usize, usize)>,
    right: bool,
    hit_cur: usize,
    rev: u64,
    sel_color: Color,
) -> El {
    let mut column = col()
        .key(if right { "diff-right-group" } else { "diff-left-group" })
        .w_full()
        .gap(0.0)
        .selection_group(true)
        .trailing_space_on_double_click(false)
        .selection_menu::<App>(diff_menu_build, diff_menu_pick);
    for (i, line) in lines.iter().enumerate() {
        let changed = *chg.get(i).unwrap_or(&false);
        let in_hunk = hunk_range
            .map(|(s, e)| i >= s && i <= e)
            .unwrap_or(false);
        let hits: &[HitRange] = spans.get(i).map(|v| v.as_slice()).unwrap_or(&[]);
        column = column.child(diff_column_line(
            line, i, changed, right, in_hunk, hits, hit_cur, rev, sel_color,
        ));
    }
    column
}

fn step_hit_ui(s: &mut App, delta: i32, tx: &mut Tx) {
    let key = s.qc_diff.as_mut().and_then(|v| v.step_hit(delta));
    if let Some(key) = key {
        tx.scroll_into_view(&key);
    }
}

/// 脚本比对窗口视图：左原版、右 MOD，差异行底色高亮；独立原生窗口（可拖到副屏并排看），
/// 支持上一处 / 下一处差异块跳转、全文搜索（命中高亮 + 计数 + Enter / Shift+Enter + 清空）、
/// 复制原版 / MOD 整栏，以及正文鼠标拉选 + Ctrl+C / Ctrl+A / 右键全选复制。
pub fn diff_window_view(s: &App, _cx: &mut Cx<App>) -> El {
    let k = &s.kit;
    let t = theme::cur();
    let sel_color = tok::accent().alpha(0.32);
    let root = col()
        .key("script-diff-win")
        .w_full()
        .h_full()
        .fill(t.bg)
        .gradient(t.bg_top, t.bg_bottom)
        .gap(0.0);
    let Some(view) = s.qc_diff.as_ref() else {
        return root.child(
            col().w_full().grow(1.0).center().child(
                text("没有指定的比对目标。".to_owned())
                    .font(TextStyle::new(12.0, 400.0))
                    .color(tok::text3()),
            ),
        );
    };
    let hunk_total = view.hunks.len();
    let cur_hunk = view
        .hunks
        .get(view.cur.min(hunk_total.saturating_sub(1)))
        .copied();
    let hit_total = view.hit_total();
    let cur_hit = view.hit_cur;
    let added = view.right_chg.iter().filter(|c| **c).count();
    let removed = view.left_chg.iter().filter(|c| **c).count();

    /* ---- 标题行 ---- */
    let mut title_left = row()
        .gap(8.0)
        .center_y()
        .flex_wrap()
        .child(
            text(format!("脚本比对 · {}", view.name))
                .font(TextStyle::new(14.5, 650.0))
                .color(tok::text()),
        );
    if !view.print_name.is_empty() && view.print_name != view.name {
        title_left = title_left.child(
            text(view.print_name.clone())
                .font(TextStyle::new(11.0, 500.0).mono())
                .color(tok::text3()),
        );
    }
    title_left = title_left.child(
        text(view.script.clone())
            .font(TextStyle::new(10.5, 400.0).mono())
            .color(tok::text3()),
    );
    let mut title_right = row().gap(8.0).center_y();
    if !view.custom && view.error.is_none() && !view.changes.is_empty() {
        title_right = title_right
            .child(
                text("差异".to_owned())
                    .font(TextStyle::new(10.5, 400.0))
                    .color(tok::text3()),
            )
            .child(
                text(view.changes.len().to_string())
                    .font(TextStyle::new(12.0, 650.0).mono())
                    .color(tok::text()),
            )
            .child(
                text(format!("+{added}"))
                    .font(TextStyle::new(10.5, 600.0).mono())
                    .color(tok::ok_text()),
            )
            .child(
                text(format!("-{removed}"))
                    .font(TextStyle::new(10.5, 600.0).mono())
                    .color(tok::danger_text()),
            );
    }
    if !view.hint.is_empty() {
        title_right = title_right.child(
            text(view.hint.clone())
                .font(TextStyle::new(11.0, 550.0))
                .color(tok::ok_text()),
        );
    }
    let summary = if view.custom {
        "MOD 新增的脚本，原版没有同名文件".to_owned()
    } else if view.error.is_some() {
        "读取脚本失败".to_owned()
    } else if view.changes.is_empty() {
        "两边内容一致，没有差异".to_owned()
    } else {
        format!(
            "共 {} 行差异 · {} 处差异块（左侧原版 · 右侧 MOD，差异行淡红 / 淡绿底）",
            view.changes.len(),
            hunk_total
        )
    };
    let title_row = row()
        .w_full()
        .px(20.0)
        .py(11.0)
        .gap(12.0)
        .center_y()
        .justify_between()
        .border_sides([0.0, 0.0, 1.0, 0.0], tok::border())
        .child(
            col()
                .gap(3.0)
                .min_w(0.0)
                .grow(1.0)
                .child(title_left)
                .child(
                    text(summary)
                        .font(TextStyle::new(11.0, 400.0))
                        .color(tok::text3()),
                ),
        )
        .child(title_right);

    /* ---- 工具栏（第二行）：上一处 / 位置 / 下一处 + 搜索 + 复制整栏 ---- */
    let mut tools = row()
        .gap(7.0)
        .center_y()
        .flex_wrap()
        .child(
            row()
                .h(26.0)
                .px(9.0)
                .center_y()
                .radius(6.0)
                .fill(tok::fill())
                .border(1.0, tok::border_strong())
                .cursor(if hunk_total == 0 {
                    rune::Cursor::Default
                } else {
                    rune::Cursor::Pointer
                })
                .label("上一处差异".to_owned())
                .on_press(|s: &mut App, tx: &mut Tx| {
                    if let Some(v) = s.qc_diff.as_mut() {
                        let keys = step_hunk(v, -1);
                        for key in &keys {
                            tx.scroll_into_view(key);
                        }
                    }
                })
                .child(icon(&CHEVRON_LEFT, 11.0).color(tok::text2()))
                .child(
                    text("上一处差异".to_owned())
                        .font(TextStyle::new(11.0, 500.0))
                        .color(tok::text()),
                ),
        )
        .child(
            text(if hunk_total == 0 {
                "无差异".to_owned()
            } else {
                format!("第 {} / {} 处", view.cur.min(hunk_total - 1) + 1, hunk_total)
            })
            .font(TextStyle::new(10.5, 500.0).mono())
            .color(tok::text3()),
        )
        .child(
            row()
                .h(26.0)
                .px(9.0)
                .center_y()
                .radius(6.0)
                .fill(tok::fill())
                .border(1.0, tok::border_strong())
                .cursor(if hunk_total == 0 {
                    rune::Cursor::Default
                } else {
                    rune::Cursor::Pointer
                })
                .label("下一处差异".to_owned())
                .on_press(|s: &mut App, tx: &mut Tx| {
                    if let Some(v) = s.qc_diff.as_mut() {
                        let keys = step_hunk(v, 1);
                        for key in &keys {
                            tx.scroll_into_view(key);
                        }
                    }
                })
                .child(
                    text("下一处差异".to_owned())
                        .font(TextStyle::new(11.0, 500.0))
                        .color(tok::text()),
                )
                .child(icon(&CHEVRON_RIGHT, 11.0).color(tok::text2())),
        )
        .child(row().grow(1.0));

    // 搜索框：Enter 下一命中 / Shift+Enter 上一命中 / Esc 清空
    let search = rune_kit::TextInput::new(&view.query)
        .placeholder("搜索脚本内容…")
        .width(Some(180.0))
        .text_style(TextStyle::new(11.5, 400.0))
        .on_edit(|s: &mut App| &mut s.qc_diff.as_mut().unwrap().query)
        .on_key_preview(|s: &mut App, ev: &rune::KeyEvent, tx: &mut Tx| match ev.key {
            rune::Key::Enter => {
                let delta = if ev.mods.shift { -1 } else { 1 };
                step_hit_ui(s, delta, tx);
                true
            }
            rune::Key::Escape => {
                if let Some(v) = s.qc_diff.as_mut() {
                    v.clear_search();
                }
                true
            }
            _ => false,
        })
        .build(k)
        .key("diff-search");
    tools = tools.child(search);
    if view.query.text.trim().is_empty() {
        // 不占位
    } else if hit_total == 0 {
        tools = tools.child(
            text("无结果".to_owned())
                .font(TextStyle::new(10.5, 400.0).mono())
                .color(tok::warn_text()),
        );
    } else {
        tools = tools.child(
            text(format!(
                "命中 {} / {}",
                cur_hit.min(hit_total - 1) + 1,
                hit_total
            ))
            .font(TextStyle::new(10.5, 500.0).mono())
            .color(tok::text2()),
        );
    }
    tools = tools
        .child(
            row()
                .h(24.0)
                .px(8.0)
                .center_y()
                .radius(6.0)
                .fill(tok::fill())
                .border(1.0, tok::border_strong())
                .cursor(if hit_total == 0 {
                    rune::Cursor::Default
                } else {
                    rune::Cursor::Pointer
                })
                .label("上一个匹配（Shift+Enter）".to_owned())
                .on_press(|s: &mut App, tx: &mut Tx| step_hit_ui(s, -1, tx))
                .child(icon(&CHEVRON_LEFT, 11.0).color(tok::text2())),
        )
        .child(
            row()
                .h(24.0)
                .px(8.0)
                .center_y()
                .radius(6.0)
                .fill(tok::fill())
                .border(1.0, tok::border_strong())
                .cursor(if hit_total == 0 {
                    rune::Cursor::Default
                } else {
                    rune::Cursor::Pointer
                })
                .label("下一个匹配（Enter）".to_owned())
                .on_press(|s: &mut App, tx: &mut Tx| step_hit_ui(s, 1, tx))
                .child(icon(&CHEVRON_RIGHT, 11.0).color(tok::text2())),
        );
    if !view.query.text.is_empty() {
        tools = tools.child(
            row()
                .h(24.0)
                .px(8.0)
                .center_y()
                .radius(6.0)
                .hover_fill(tok::hover_strong())
                .cursor(rune::Cursor::Pointer)
                .label("清空搜索".to_owned())
                .on_press(|s: &mut App, _tx: &mut Tx| {
                    if let Some(v) = s.qc_diff.as_mut() {
                        v.clear_search();
                    }
                })
                .child(icon(&X, 10.0).color(tok::text2())),
        );
    }
    tools = tools
        .child(
            row()
                .h(26.0)
                .px(9.0)
                .center_y()
                .radius(6.0)
                .fill(tok::fill())
                .border(1.0, tok::border_strong())
                .cursor(rune::Cursor::Pointer)
                .label("复制原版脚本")
                .on_press(|s: &mut App, tx: &mut Tx| {
                    let Some(v) = s.qc_diff.as_ref() else { return };
                    if v.left.is_empty() {
                        s.toast_err("原版没有同名脚本".to_owned());
                        return;
                    }
                    tx.copy(v.left.join("\n"));
                    if let Some(v) = s.qc_diff.as_mut() {
                        v.flash_hint("已复制原版脚本原文");
                    }
                })
                .child(icon(&COPY, 11.0).color(tok::text2()))
                .child(
                    text("复制原版".to_owned())
                        .font(TextStyle::new(11.0, 500.0))
                        .color(tok::text()),
                ),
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
                    if v.right.is_empty() {
                        s.toast_err("MOD 包里没有这个脚本".to_owned());
                        return;
                    }
                    tx.copy(v.right.join("\n"));
                    if let Some(v) = s.qc_diff.as_mut() {
                        v.flash_hint("已复制 MOD 脚本原文");
                    }
                })
                .child(icon(&COPY, 11.0).color(tok::text2()))
                .child(
                    text("复制 MOD".to_owned())
                        .font(TextStyle::new(11.0, 500.0))
                        .color(tok::text()),
                ),
        );
    let tools_row = row()
        .w_full()
        .px(20.0)
        .py(8.0)
        .gap(0.0)
        .center_y()
        .border_sides([0.0, 0.0, 1.0, 0.0], tok::border())
        .child(tools);
    let header = col().w_full().child(title_row).child(tools_row);

    /* ---- 正文：左右两栏 ---- */
    let content = if let Some(err) = &view.error {
        col().w_full().grow(1.0).center().child(
            text(err.clone())
                .font(TextStyle::new(12.0, 400.0))
                .color(tok::danger_text()),
        )
    } else {
        // 当前差异块在左右两栏各自的行范围
        let left_range = cur_hunk.and_then(|h| {
            let s = h.0?;
            let e = view
                .left_chg
                .iter()
                .enumerate()
                .skip(s)
                .take_while(|(_, c)| **c)
                .last()
                .map(|(i, _)| i)
                .unwrap_or(s);
            Some((s, e))
        });
        let right_range = cur_hunk.and_then(|h| {
            let s = h.1?;
            let e = view
                .right_chg
                .iter()
                .enumerate()
                .skip(s)
                .take_while(|(_, c)| **c)
                .last()
                .map(|(i, _)| i)
                .unwrap_or(s);
            Some((s, e))
        });
        let left = diff_column(
            &view.left,
            &view.left_chg,
            &view.left_spans,
            left_range,
            false,
            cur_hit,
            view.rev,
            sel_color,
        );
        let right = diff_column(
            &view.right,
            &view.right_chg,
            &view.right_spans,
            right_range,
            true,
            cur_hit,
            view.rev,
            sel_color,
        );
        row()
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .gap(0.0)
            .child(
                col()
                    .w_frac(0.5)
                    .min_w(0.0)
                    .gap(4.0)
                    .px(10.0)
                    .pt(8.0)
                    .child(
                        text(if view.left.is_empty() {
                            "原版：没有同名脚本".to_owned()
                        } else {
                            "原版脚本".to_owned()
                        })
                        .font(TextStyle::new(11.0, 600.0))
                        .color(tok::text2()),
                    )
                    .child(
                        col()
                            .key("diff-left-scroll")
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
                    .pt(8.0)
                    .border_sides([0.0, 0.0, 0.0, 1.0], tok::border())
                    .child(
                        text("MOD 脚本".to_owned())
                            .font(TextStyle::new(11.0, 600.0))
                            .color(tok::text2()),
                    )
                    .child(
                        col()
                            .key("diff-right-scroll")
                            .w_full()
                            .grow(1.0)
                            .min_h(0.0)
                            .scroll(ScrollSpec { stick_bottom: false })
                            .child(right),
                    ),
            )
    };

    root.child(header).child(content)
}
