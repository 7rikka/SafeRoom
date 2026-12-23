//! SafeRoom 的 Rune 原型：多页面外壳（首页 / MOD 库 / 工坊 / 下载 / 工具箱 / 设置）。
//!
//! 数据直接读取本机真实库：`D://mod//.saferoom//scan-cache.json`、`state.json`、`order.json`，
//! 设置读取 `%APPDATA%\com.saferoom.app\settings.json`。启用开关只改内存，不写回 state.json。

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use rune::{
    Align, AppSpec, Color, Cx, Drag, El, FrameOutcome, Icon, Image, ImageCache, Phase, Shadow, Shape,
    Side, TextStyle, Titlebar, Tx, Waker, canvas, col, el, hex, icon, row, text,
};
use rune_kit::Kit;
use serde::Deserialize;

mod data;
mod icons;
mod perf;
mod theme;
mod views;

use data::{load_settings, ModItem, SettingsFile, Store};
use icons::{BRAND, LAYERS, NAV_ITEMS, SLIDERS, SUN, WIN_CLOSE, WIN_MAX, WIN_MIN, WIN_RESTORE};
use perf::{PerfView, perf_readout, titlebar_drag};
use theme::{build_kit, version_tag};

const DATA_DIR: &str = r"D://mod//.saferoom";
const MOD_ROOT: &str = r"D://mod";

const CELL_W: f32 = 272.0;
const CELL_H: f32 = 268.0;
const COVER_H: f32 = 150.0;
const LIST_PITCH: f32 = 62.0;
const LIST_ROW_H: f32 = 56.0;

const TITLEBAR_H: f32 = 48.0;

struct App {
    kit: Kit,
    mods: Vec<ModItem>,
    enabled: HashSet<String>,
    shown: Vec<usize>,
    counts: [usize; 4],
    filter_labels: Vec<String>,
    query: rune::TextEdit,
    filter: usize,
    sort: usize,
    view: usize,
    selected: Option<usize>,
    store: Arc<Mutex<Store>>,
    /// 标题栏当前选中的导航页（0 首页 1 MOD 库 2 工坊 3 下载 4 工具箱 5 设置）
    nav: usize,
    settings: SettingsFile,
    steam: data::SteamStatus,
    perf: PerfView,
    /// 鼠标是否停在性能读数条 / 详情卡片上
    perf_hover: bool,
    /// 离开读数条后延迟收起的截止时间（留出移到卡片上的过桥时间）
    perf_hide_at: Option<Instant>,
    /// 自绘标题栏拖动开始时的窗口句柄、外层左上角（物理像素）与鼠标屏幕位置
    drag_origin: Option<(isize, i32, i32, (i32, i32))>,
}

impl App {
    fn recompute(&mut self) {
        let q = self.query.text.trim().to_lowercase();
        let mut base: Vec<usize> = Vec::with_capacity(self.mods.len());
        for (i, m) in self.mods.iter().enumerate() {
            if !q.is_empty() && !m.matches(&q) {
                continue;
            }
            base.push(i);
        }
        let total = base.len();
        let on = base.iter().filter(|&&i| self.mods[i].enabled).count();
        let shop = base.iter().filter(|&&i| self.mods[i].is_workshop).count();
        let local = total - shop;
        self.counts = [total, on, total - on, shop];
        self.filter_labels = vec![
            format!("全部 {}", total),
            format!("已启用 {}", on),
            format!("已禁用 {}", total - on),
            format!("创意工坊 {}", shop),
            format!("本地导入 {}", local),
        ];
        let filter = self.filter;
        let mut shown: Vec<usize> = base
            .into_iter()
            .filter(|&i| {
                let m = &self.mods[i];
                match filter {
                    0 => true,
                    1 => m.enabled,
                    2 => !m.enabled,
                    3 => m.is_workshop,
                    _ => !m.is_workshop,
                }
            })
            .collect();
        match self.sort {
            1 => shown.sort_by(|&a, &b| {
                self.mods[a]
                    .title
                    .to_lowercase()
                    .cmp(&self.mods[b].title.to_lowercase())
            }),
            2 => shown.sort_by(|&a, &b| self.mods[b].size.cmp(&self.mods[a].size)),
            3 => shown.sort_by(|&a, &b| self.mods[b].enabled.cmp(&self.mods[a].enabled)),
            _ => {}
        }
        self.shown = shown;
    }

    fn toggle(&mut self, idx: usize) {
        if let Some(m) = self.mods.get_mut(idx) {
            m.enabled = !m.enabled;
            let key = m.key.clone();
            if m.enabled {
                self.enabled.insert(key);
            } else {
                self.enabled.remove(&key);
            }
        }
        self.recompute();
    }
}

fn init() -> App {
    let (mods, enabled) = data::load_data();
    let settings = load_settings();
    let mut app = App {
        kit: build_kit(),
        mods,
        enabled,
        shown: Vec::new(),
        counts: [0; 4],
        filter_labels: Vec::new(),
        query: rune::TextEdit::new(""),
        filter: 0,
        sort: 0,
        view: 0,
        selected: None,
        store: Arc::new(Mutex::new(Store {
            cache: None,
            thumbs: HashMap::new(),
        })),
        nav: 0,
        settings,
        steam: data::steam_status(),
        perf: PerfView::default(),
        perf_hover: false,
        perf_hide_at: None,
        drag_origin: None,
    };
    app.recompute();
    app
}

fn setup(s: &mut App, waker: Waker) {
    let cache = Arc::new(ImageCache::new(waker));
    if let Ok(mut st) = s.store.lock() {
        st.cache = Some(cache);
    }
    s.perf.gpu = perf::win_perf::GpuQuery::open();
}

/// 每帧开头调用：每 250ms 结算一次帧率窗口并采样 CPU / 内存 / GPU。
/// 通过 `tx.wake_after(Duration::ZERO)` 让窗口按显示器刷新节奏持续出帧（对应原版 rAF 计数），
/// 但只有读数真正更新时才返回 `true`，避免每帧重建整棵视图树造成掉帧。
fn poll(s: &mut App, _t: f64, tx: &mut Tx) -> bool {
    tx.wake_after(Duration::ZERO);

    let now = Instant::now();
    let mut dirty = false;

    // 悬停详情卡片的延迟收起
    if let Some(at) = s.perf_hide_at {
        if now >= at {
            s.perf_hide_at = None;
            if s.perf_hover {
                s.perf_hover = false;
                dirty = true;
            }
        }
    }

    if let Some(last) = s.perf.last_poll {
        // 最小化 / 被遮挡后回来的第一帧间隔很长：丢掉这个窗口，避免出现假的「掉帧」
        if now.duration_since(last).as_millis() > 400 {
            if let Ok(mut v) = perf::frame_times().lock() {
                v.clear();
            }
            s.perf.last_frame = None;
            s.perf.window_start = Some(now);
            s.perf.last_poll = Some(now);
            return dirty;
        }
    }

    let times: Vec<Instant> = match perf::frame_times().lock() {
        Ok(mut v) => std::mem::take(&mut *v),
        Err(_) => Vec::new(),
    };
    let p = &mut s.perf;
    p.last_poll = Some(now);
    if p.window_start.is_none() {
        p.window_start = Some(now);
        p.last_frame = times.last().copied();
        return dirty;
    }

    let span = now.duration_since(p.window_start.unwrap()).as_secs_f64();
    if span < perf::PERF_SAMPLE_SECS {
        // 未到结算点：先把时间戳攒回缓冲，下一轮一起算（避免丢帧/重复）
        if !times.is_empty() {
            if let Ok(mut v) = perf::frame_times().lock() {
                let mut merged = times;
                merged.append(&mut v);
                *v = merged;
            }
        }
        return dirty;
    }

    // 用帧间隔算速率：prev 是上一窗口最后一帧，times 是本窗口所有帧。
    // 满帧恒定间隔时 rate = n / (t_n - prev) 精确等于刷新率，与窗口边界无关。
    let sample = match (p.last_frame, times.last().copied()) {
        (Some(prev), Some(last)) if times.len() >= 1 => {
            let dt = last.duration_since(prev).as_secs_f64();
            (dt > 0.0).then(|| times.len() as f64 / dt)
        }
        (None, Some(last)) if times.len() >= 2 => {
            let first = times[0];
            let dt = last.duration_since(first).as_secs_f64();
            (dt > 0.0).then(|| (times.len() - 1) as f64 / dt)
        }
        _ => None,
    };
    if let Some(last) = times.last().copied() {
        p.last_frame = Some(last);
    }
    p.window_start = Some(now);
    let Some(fps) = sample else {
        if times.is_empty() {
            p.last_frame = None;
        }
        return dirty;
    };
    let hz = perf::REFRESH_CENTIHZ.load(Ordering::Relaxed);
    let fps = if hz > 0 {
        fps.min(hz as f64 / 100.0)
    } else {
        fps
    };
    p.samples.push(fps);
    if p.samples.len() > perf::PERF_KEEP {
        p.samples.remove(0);
    }
    let tail = &p.samples[p.samples.len().saturating_sub(perf::PERF_SMOOTH)..];
    p.headline = (tail.iter().sum::<f64>() / tail.len() as f64).round();
    p.min_fps = Some(p.samples.iter().cloned().fold(f64::INFINITY, f64::min).round());

    if let Some(cur) = perf::win_perf::sample() {
        p.mem_mb = Some(cur.mem_bytes as f64 / 1_048_576.0);
        if let Some(prev) = &p.prev {
            let ds = cur.sys_total.saturating_sub(prev.sys_total) as f64;
            let dp = cur.proc_time.saturating_sub(prev.proc_time) as f64;
            if ds > 0.0 {
                p.cpu_pct = Some(((dp / ds) * 100.0).clamp(0.0, 100.0));
            }
        }
        p.prev = Some(cur);
    }
    if let Some(g) = &p.gpu {
        if let Some(v) = g.sample(std::process::id()) {
            p.gpu_pct = Some(v);
        }
    }
    true
}

fn nav_item(label: &'static str, ic: &'static Icon, idx: usize, s: &App, k: &Kit) -> El {
    let c = &k.c;
    let active = s.nav == idx;
    let fg = if active { c.text_accent } else { c.text_muted };
    row()
        .h(30.0)
        .px(10.0)
        .gap(5.0)
        .center_y()
        .radius(9.0)
        .border(
            1.0,
            if active {
                hex("#c62f24").unwrap().alpha(0.3)
            } else {
                Color::TRANSPARENT
            },
        )
        .fill(if active { Color::WHITE } else { Color::TRANSPARENT })
        .cursor(rune::Cursor::Pointer)
        .label(label)
        .on_press(move |s: &mut App| s.nav = idx)
        .child(icon(ic, 15.0).color(fg))
        .child(
            text(label)
                .font(TextStyle::new(12.5, 500.0))
                .color(fg),
        )
}

fn tb_icon_btn(
    ic: &'static Icon,
    active: bool,
    label: &'static str,
    k: &Kit,
    press: impl Fn(&mut App) + 'static,
) -> El {
    let c = &k.c;
    row()
        .size(30.0, 30.0)
        .radius(8.0)
        .center()
        .border(
            1.0,
            if active {
                hex("#c62f24").unwrap().alpha(0.3)
            } else {
                Color::TRANSPARENT
            },
        )
        .fill(if active {
            hex("#c62f24").unwrap().alpha(0.08)
        } else {
            Color::TRANSPARENT
        })
        .hover_fill(hex("#16191f").unwrap().alpha(0.08))
        .cursor(rune::Cursor::Pointer)
        .label(label)
        .on_press(press)
        .child(icon(ic, 16.0).color(if active { c.text_accent } else { c.text_muted }))
}

fn tb_win_btn(
    ic: &'static Icon,
    label: &'static str,
    k: &Kit,
    press: impl Fn(&mut App, &mut Tx) + 'static,
) -> El {
    let c = &k.c;
    row()
        .size(30.0, 30.0)
        .radius(8.0)
        .center()
        .hover_fill(hex("#16191f").unwrap().alpha(0.08))
        .cursor(rune::Cursor::Pointer)
        .label(label)
        .on_press(press)
        .child(icon(ic, 10.0).color(c.text_muted))
}

fn tb_close_btn(k: &Kit) -> El {
    let c = &k.c;
    row()
        .size(30.0, 30.0)
        .radius(8.0)
        .center()
        .hover_group()
        .hover_fill(hex("#c4392c").unwrap())
        .cursor(rune::Cursor::Pointer)
        .label("关闭")
        .on_press(|_s: &mut App, tx: &mut Tx| tx.close_window())
        .child(
            icon(&WIN_CLOSE, 10.0)
                .color(c.text_muted)
                .group_color(Color::WHITE),
        )
}

fn titlebar(s: &App, cx: &mut Cx<App>) -> El {
    let k = &s.kit;
    let c = &k.c;
    let maximized = cx.is_maximized();

    let left = row()
        .w(380.0)
        .min_w(0.0)
        .center_y()
        .gap(10.0)
        .child(
            row()
                .center_y()
                .gap(8.0)
                .child(icon(&BRAND, 22.0))
                .child(
                    row()
                        .center_y()
                        .gap(7.0)
                        .child(
                            text("安全屋Rune")
                                .font(TextStyle::new(13.5, 600.0).tracking(1.2))
                                .color(c.text_base),
                        )
                        .child(version_tag(k)),
                ),
        )
        .child(perf_readout(s, k));

    let center = row()
        .key("tb-nav")
        .h(36.0)
        .px(3.0)
        .gap(2.0)
        .center_y()
        .radius(13.0)
        .fill(hex("#16191f").unwrap().alpha(0.045))
        .border(1.0, c.border_base)
        .children(
            NAV_ITEMS
                .iter()
                .enumerate()
                .map(|(i, (label, ic))| nav_item(label, ic, i, s, k)),
        );

    let right = row()
        .w(380.0)
        .min_w(0.0)
        .center_y()
        .justify_end()
        .gap(2.0)
        .child(tb_icon_btn(&SLIDERS, s.nav == 5, "设置", k, |s| s.nav = 5))
        .child(tb_icon_btn(&LAYERS, false, "MOD 库", k, |s| s.nav = 1))
        .child(tb_icon_btn(&SUN, false, "切换到深色", k, |_s| {}))
        .child(el().w(2.0).h(1.0))
        .child(tb_win_btn(&WIN_MIN, "最小化", k, |_s, tx| tx.minimize()))
        .child(tb_win_btn(
            if maximized { &WIN_RESTORE } else { &WIN_MAX },
            if maximized { "向下还原" } else { "最大化" },
            k,
            |_s, tx| tx.toggle_maximized(),
        ))
        .child(tb_close_btn(k));

    row()
        .key("titlebar")
        .w_full()
        .h(TITLEBAR_H)
        .px(12.0)
        .fill(hex("#fcfcfd").unwrap())
        .border_sides([0.0, 0.0, 1.0, 0.0], c.border_base)
        .center_y()
        .gap(10.0)
        .on_drag(titlebar_drag)
        .child(left)
        .child(row().w(0.0).grow(1.0).min_w(0.0).justify_center().child(center))
        .child(right)
}

fn view(s: &App, cx: &mut Cx<App>) -> El {
    let k = &s.kit;
    let c = &k.c;
    let page = match s.nav {
        0 => views::home::home_view(s, k),
        1 => views::library::library_view(s, k),
        _ => views::placeholder::placeholder_view(s, k),
    };
    let root = col()
        .key("app")
        .w_full()
        .h_full()
        .fill(c.page)
        .child(titlebar(s, cx))
        .child(
            row()
                .key("body")
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .child(page),
        );
    if s.perf_hover {
        root.child(perf::perf_card(s, k))
    } else {
        root
    }
}

fn main() {
    let spec = AppSpec {
        fonts: &[],
        families: (
            "Inter, Microsoft YaHei UI, Microsoft YaHei, PingFang SC, Noto Sans SC",
            "ui-monospace",
        ),
        setup: Some(setup),
        poll: Some(poll),
        ..AppSpec::new("SafeRoom · Rune PoC", (1280.0, 820.0), init, view)
    };
    rune::App::new(spec)
        .titlebar(Titlebar::new(TITLEBAR_H).controls(false))
        .centered()
        .on_frame_encoded(|f| {
            if matches!(f.outcome(), FrameOutcome::Drawn | FrameOutcome::Unchanged) {
                if let Some(hz) = f.refresh_hz() {
                    if hz.is_finite() && hz > 0.0 {
                        perf::REFRESH_CENTIHZ.store((hz * 100.0).round() as u32, Ordering::Relaxed);
                    }
                }
                if let Ok(mut v) = perf::frame_times().lock() {
                    v.push(Instant::now());
                }
            }
        })
        .run();
}
