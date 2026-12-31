//! 质检结果弹窗（逐项对齐主线 `src/components/QcDialog.vue`）。
//!
//! 只读 `meta.json` 里由主线 `qc::VERSION = 43` 写下的完整 `QcReport`：
//! 基础页签给结论、分类统计和带路径样例的问题卡片；详细页签给目录树、
//! 多选图例筛选、选中文件的引用关系与「同一套文件」分组。
//! 旧报告没有 `graph` 时详细页签提示重新质检；Rune 自己算出的精简 `ModCheck`
//! 仍由详情抽屉那侧的入口展示。

use std::collections::HashMap;
use std::path::Path;

use rune::{Color, El, ScrollSpec, Shadow, TextStyle, Tx, col, el, hex, icon, row, text};
use rune_kit::Kit;
use serde::Deserialize;

use crate::data::{resolve_inside, ModItem};
use crate::icons::X;
use crate::theme::{fmt_size, tok};
use crate::App;

const QC_VERSION: u64 = 43;

#[derive(Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct QcCounts {
    pub file_count: u64,
    pub live: u64,
    pub meta: u64,
    pub aux: u64,
    pub unread: u64,
    pub backup: u64,
    pub source: u64,
    pub wrapped: u64,
    pub nested: u64,
    pub typo: u64,
    pub model_refs: u64,
    pub foreign: u64,
    pub redundant: u64,
    pub overrides: u64,
    pub bytes: u64,
    pub source_bytes: u64,
    pub aux_bytes: u64,
    pub unread_bytes: u64,
    pub backup_bytes: u64,
    pub foreign_bytes: u64,
    pub redundant_bytes: u64,
}

#[derive(Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct QcIssue {
    pub code: String,
    pub level: String,
    pub title: String,
    pub detail: String,
    pub count: u64,
    pub samples: Vec<String>,
}

#[derive(Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct BackupOf {
    pub path: String,
    pub source: String,
    pub crc: u32,
}

#[derive(Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct QcRefFile {
    pub path: String,
    pub key: String,
    pub bytes: u64,
    pub category: String,
    pub companion: bool,
    pub redundant: bool,
    pub overrides: bool,
    pub overrides_in: Option<String>,
    pub backup_of: Option<BackupOf>,
    pub entry: bool,
    pub script: bool,
    pub map: bool,
    pub color_correction: bool,
    pub referenced: u64,
    /// 属于哪个分包（合集联合质检时才有）
    pub part: Option<String>,
}

#[derive(Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct QcRefEdge {
    pub from: String,
    pub to: String,
    pub kind: String,
    pub resolved: bool,
    pub vanilla_in: Option<String>,
    pub embedded_in: Option<String>,
    /// 这条边是从哪个分包解析出来的（合集联合质检时才有）
    pub from_part: Option<String>,
}

/// 合集联合质检的范围：这次是和哪些分包一起算的（对应主线 `QcScope`）
#[derive(Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct QcScope {
    pub group_id: String,
    /// 合集名（界面显示「已联合合集『xxx』」）
    pub name: String,
    /// 参与联合建图的成员（库内文件名，合集成员顺序）
    pub members: Vec<String>,
    /// 指纹：成员 + 各自 size/mtime；任一变化旧报告即作废
    pub fp: String,
}

#[derive(Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct QcGraph {
    pub files: Vec<QcRefFile>,
    pub edges: Vec<QcRefEdge>,
    pub redundant: Vec<String>,
    pub overrides: u64,
    pub scanned: u64,
    pub skipped: u64,
    pub truncated: bool,
}

#[derive(Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct QcReport {
    pub version: u64,
    pub verdict: String,
    pub checked_at: u64,
    pub counts: QcCounts,
    pub issues: Vec<QcIssue>,
    pub graph: Option<QcGraph>,
    /// 联合了合集里其他分包一起质检时才有；单包质检为 None
    pub scope: Option<QcScope>,
}

/// 弹窗的交互状态（挂 App 上，随窗口重建保留页签与筛选）
#[derive(Default)]
pub struct QcUi {
    pub tab: u8,
    /// 12 个图例筛选位的按位或；0 = 全部
    pub filters: u16,
    pub expanded: Vec<String>,
    pub selected: Option<String>,
    pub expanded_once: bool,
}

impl QcUi {
    pub fn reset(&mut self) {
        *self = Self::default();
    }
    fn has(&self, bit: u16) -> bool {
        self.filters & (1u16 << bit) != 0
    }
    fn toggle(&mut self, bit: u16) {
        self.filters ^= 1u16 << bit;
    }
    fn toggle_dir(&mut self, p: String) {
        if let Some(i) = self.expanded.iter().position(|x| x == &p) {
            self.expanded.remove(i);
        } else {
            self.expanded.push(p);
        }
    }
}

const LEGEND: [(&str, &str, u16); 12] = [
    ("覆盖", "会顶掉官方同名文件的", 0),
    ("引用", "被包内其他活着的文件引用的", 1),
    ("主件", "模型主件（MDL）", 2),
    ("配套", "模型配套文件（VVD / VTX / PHY / ANI）", 3),
    ("冗余", "没有任何活着的文件引用", 4),
    ("目标缺失", "它引用的文件不在包里，原版也没有", 5),
    ("不读", "路径不对、格式不认，或作者留的备份副本", 6),
    ("备份", "CRC32 确认与原版 VPK 文件相同的备份副本", 7),
    ("入口", "引擎按固定名自动加载的 VScript 入口", 8),
    ("脚本", "普通 VScript 或 missions 战役脚本", 9),
    ("地图", "地图本体与同名导航网格", 10),
    ("颜色校正", "颜色校正表（.vcc）及其色阶源数据", 11),
];

const REF_KIND_TEXT: [(&str, &str); 15] = [
    ("vmtTexture", "材质贴图"),
    ("mdlTexture", "模型贴图"),
    ("scriptPath", "脚本引用"),
    ("resImage", "界面图片"),
    ("companion", "配套文件"),
    ("bspTexture", "地图贴图"),
    ("colorCorrection", "颜色校正引用"),
    ("bspSkybox", "天空盒"),
    ("bspSound", "地图音效引用"),
    ("bspModel", "地图模型引用"),
    ("bspScript", "地图脚本引用"),
    ("bspScene", "地图场景引用"),
    ("pcfMaterial", "粒子材质引用"),
    ("mdlModel", "模型引用"),
    ("unknown", "引用"),
];

fn ref_kind_text(k: &str) -> &'static str {
    REF_KIND_TEXT
        .iter()
        .find(|(key, _)| *key == k)
        .map(|(_, v)| *v)
        .unwrap_or("引用")
}

fn category_text(c: &str) -> String {
    match c {
        "live" => "会生效",
        "meta" => "元数据",
        "aux" => "说明/截图",
        "unread" => "不读",
        "backup" => "备份",
        "source" => "工程文件",
        "wrapped" => "压缩包",
        "nested" => "多套一层",
        "typo" => "路径不规范",
        "foreign" => "游戏不读",
        _ => c,
    }
    .to_owned()
}

fn hx(s: &str) -> Color {
    hex(s).unwrap_or(Color::BLACK)
}

fn fmt_relative(at: u64) -> String {
    if at == 0 {
        return String::new();
    }
    let now = crate::data::now_millis();
    let d = now.saturating_sub(at) / 1000;
    if d < 60 {
        "刚刚".to_owned()
    } else if d < 3600 {
        format!("{} 分钟前", d / 60)
    } else if d < 86400 {
        format!("{} 小时前", d / 3600)
    } else if d < 86400 * 30 {
        format!("{} 天前", d / 86400)
    } else {
        format!("{} 个月前", d / (86400 * 30))
    }
}

fn share(total: u64, n: u64) -> String {
    if total == 0 || n == 0 {
        return String::new();
    }
    let pct = (n as f64 / total as f64) * 100.0;
    if pct < 0.1 {
        "<0.1%".to_owned()
    } else if pct >= 10.0 {
        format!("{}%", pct.round() as u64)
    } else {
        format!("{pct:.1}%")
    }
}

fn size_label(total: u64, n: u64) -> String {
    if n == 0 {
        return String::new();
    }
    let pct = share(total, n);
    if pct.is_empty() {
        fmt_size(n)
    } else {
        format!("{}（{pct}）", fmt_size(n))
    }
}

/// 按要求读 `meta.json` 的完整质检报告；版本 / 大小 / 修改时间任一不匹配视为未质检。
pub fn load_report(root: &Path, m: &ModItem) -> Option<QcReport> {
    let vpk = resolve_inside(root, &m.key)?;
    let meta = std::fs::metadata(&vpk).ok()?;
    let size = meta.len();
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    let stem = Path::new(&m.key)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("");
    let mut dirs: Vec<&str> = Vec::new();
    if !m.workshop_id.is_empty() {
        dirs.push(m.workshop_id.as_str());
    }
    if !stem.is_empty() && !dirs.contains(&stem) {
        dirs.push(stem);
    }
    for d in dirs {
        let Ok(txt) = std::fs::read_to_string(root.join(d).join("meta.json")) else {
            continue;
        };
        let Ok(v) = serde_json::from_str::<serde_json::Value>(txt.trim_start_matches('\u{feff}'))
        else {
            continue;
        };
        let Some(q) = v.get("qc") else { continue };
        if q.get("version").and_then(|x| x.as_u64()) != Some(QC_VERSION)
            || v.get("qcSize").and_then(|x| x.as_u64()) != Some(size)
            || v.get("qcMtime").and_then(|x| x.as_u64()) != Some(mtime)
        {
            continue;
        }
        if let Ok(r) = serde_json::from_value::<QcReport>(q.clone()) {
            if r.verdict == "ok" || r.verdict == "warn" || r.verdict == "invalid" {
                return Some(r);
            }
        }
    }
    None
}

fn verdict_text(v: &str) -> &'static str {
    match v {
        "invalid" => "装了不生效",
        "warn" => "能用，但有毛病",
        "ok" => "正常生效",
        _ => "未质检",
    }
}

fn verdict_note(v: &str) -> &'static str {
    match v {
        "invalid" => "游戏一个文件都不会读，装进去等于没装。",
        "warn" => "主体能被读到，但下面这些问题值得看一眼。",
        "ok" => "包内路径都对得上，游戏会正常读取。",
        _ => "",
    }
}

/// 分包文件名只留主体（`3839417167/3839417167.vpk` → `3839417167`）
fn part_label(part: &str) -> String {
    let base = part.rsplit('/').next().unwrap_or(part);
    let b = base.as_bytes();
    if b.len() >= 4 && b[b.len() - 4..].eq_ignore_ascii_case(b".vpk") {
        base[..base.len() - 4].to_owned()
    } else {
        base.to_owned()
    }
}

fn pill(label: String, fg: Color, bg: Color, border: Color, size: f32) -> El {
    row()
        .h(size + 8.0)
        .px(6.0)
        .center_y()
        .radius(4.0)
        .fill(bg)
        .border(1.0, border)
        .child(text(label).font(TextStyle::new(size, 500.0)).color(fg))
}

fn badge(label: &str, tone: &str) -> El {
    let (fg, bg, bd) = match tone {
        "ok" => (tok::ok_text(), tok::ok().alpha(0.13), tok::ok().alpha(0.3)),
        "warn" => (tok::warn_text(), tok::warn().alpha(0.13), tok::warn().alpha(0.3)),
        "bad" => (tok::danger_text(), tok::danger().alpha(0.13), tok::danger().alpha(0.3)),
        "info" => (hx("#60a5fa"), hx("#60a5fa").alpha(0.12), hx("#60a5fa").alpha(0.3)),
        _ => (tok::text2(), tok::fill(), tok::border()),
    };
    pill(label.to_owned(), fg, bg, bd, 9.5)
}

fn stat_cell(label: &str, value: String, size: String, tone: &str) -> El {
    let fg = match tone {
        "warn" => tok::warn_text(),
        "bad" => tok::danger_text(),
        _ => tok::text(),
    };
    col()
        .w(152.0)
        .gap(2.0)
        .px(9.0)
        .py(7.0)
        .radius(7.0)
        .fill(tok::fill())
        .border(1.0, tok::border())
        .child(
            text(label.to_owned())
                .font(TextStyle::new(10.0, 400.0))
                .color(tok::text3()),
        )
        .child(
            row()
                .w_full()
                .center_y()
                .gap(5.0)
                .child(text(value).font(TextStyle::new(12.5, 600.0).mono()).color(fg))
                .child(
                    text(size)
                        .font(TextStyle::new(9.5, 400.0).mono())
                        .color(tok::text3())
                        .grow(1.0)
                        .truncate(),
                ),
        )
}

fn basic_page(report: &QcReport, m: &ModItem, k: &Kit) -> El {
    let c = &report.counts;
    let mut body = col().w_full().gap(8.0).px(22.0).py(14.0);
    let redundant_live = report
        .graph
        .as_ref()
        .map(|g| {
            g.files
                .iter()
                .filter(|f| f.redundant && f.category == "live")
                .count() as u64
        })
        .unwrap_or(0);
    let content_files = c.file_count.saturating_sub(c.meta);
    let live_files = c.live.saturating_sub(redundant_live);
    let v = report.verdict.as_str();
    let (vfg, vbg, vbd) = match v {
        "invalid" => (
            tok::danger_text(),
            tok::danger().alpha(0.13),
            tok::danger().alpha(0.3),
        ),
        "warn" => (tok::warn_text(), tok::warn().alpha(0.13), tok::warn().alpha(0.3)),
        _ => (tok::ok_text(), tok::ok().alpha(0.13), tok::ok().alpha(0.3)),
    };
    body = body.child(
        row()
            .w_full()
            .gap(8.0)
            .center_y()
            .child(pill(verdict_text(v).to_owned(), vfg, vbg, vbd, 12.0))
            .child(
                text(format!(
                    "{} / {} 个文件会被游戏读取 · {}",
                    live_files,
                    content_files,
                    fmt_relative(report.checked_at)
                ))
                .font(TextStyle::new(11.5, 400.0))
                .color(tok::text2()),
            ),
    );
    body = body.child(
        text(verdict_note(v).to_owned())
            .font(TextStyle::new(12.0, 400.0))
            .color(tok::text2())
            .wrap(),
    );
    if let Some(sc) = &report.scope {
        body = body.child(
            col()
                .w_full()
                .label(format!("联合质检的分包：{}", sc.members.join("、")))
                .child(
                    text(format!(
                        "已联合合集「{}」的 {} 个分包一起质检（跨包引用按整个合集算）",
                        sc.name,
                        sc.members.len()
                    ))
                    .font(TextStyle::new(11.5, 400.0))
                    .color(tok::text2())
                    .wrap(),
                ),
        );
    }

    let mut stats: Vec<(&str, String, String, &str)> = vec![
        ("会生效", format!("{live_files} / {content_files}"), String::new(), ""),
        ("解包体积", fmt_size(c.bytes), String::new(), ""),
    ];
    if c.aux > 0 {
        stats.push(("说明/截图", c.aux.to_string(), size_label(c.bytes, c.aux_bytes), ""));
    }
    if c.unread > 0 {
        stats.push(("不读", c.unread.to_string(), size_label(c.bytes, c.unread_bytes), ""));
    }
    if c.backup > 0 {
        stats.push(("备份", c.backup.to_string(), size_label(c.bytes, c.backup_bytes), ""));
    }
    if c.source > 0 {
        stats.push(("工程文件", c.source.to_string(), size_label(c.bytes, c.source_bytes), "warn"));
    }
    if c.wrapped > 0 {
        stats.push(("压缩包", c.wrapped.to_string(), String::new(), "bad"));
    }
    if c.nested > 0 {
        stats.push(("多套一层", c.nested.to_string(), String::new(), "bad"));
    }
    if c.typo > 0 {
        stats.push(("路径不规范", c.typo.to_string(), String::new(), "warn"));
    }
    if c.model_refs > 0 {
        stats.push((
            "其中在用 / 没用",
            format!("{} / {}", c.model_refs, c.typo.saturating_sub(c.model_refs)),
            String::new(),
            "",
        ));
    }
    if c.foreign > 0 {
        stats.push(("游戏不读", c.foreign.to_string(), size_label(c.bytes, c.foreign_bytes), ""));
    }
    if c.redundant > 0 {
        stats.push((
            "冗余文件",
            c.redundant.to_string(),
            size_label(c.bytes, c.redundant_bytes),
            "warn",
        ));
    }
    // Rune 的 El 不支持 flex-wrap，按每行 4 格手动折行
    for chunk in stats.chunks(4) {
        let mut r = row().w_full().gap(8.0);
        for (label, value, size, tone) in chunk {
            r = r.child(stat_cell(label, value.clone(), size.clone(), tone));
        }
        body = body.child(r);
    }

    let mut issues: Vec<QcIssue> = report.issues.clone();
    if let Some(g) = &report.graph {
        if !g.redundant.is_empty() {
            issues.push(QcIssue {
                code: "redundant-files".into(),
                level: "info".into(),
                title: "冗余文件".into(),
                detail: format!(
                    "这些文件没有任何活着的文件引用，装进去也不会被游戏读取（共 {} 个，占 {}）。引用它的文件如果自己也没人要，一样算。地图、战役清单、脚本入口和模型配套文件已排除；只是占空间，不影响生效。",
                    g.redundant.len(),
                    fmt_size(c.redundant_bytes)
                ),
                count: g.redundant.len() as u64,
                samples: g.redundant.clone(),
            });
        }
    }
    if !issues.is_empty() {
        body = body.child(
            text(format!("发现 {} 项", issues.len()))
                .font(TextStyle::new(12.0, 600.0))
                .color(tok::text2()),
        );
        for issue in issues {
            let dot = match issue.level.as_str() {
                "error" => tok::danger(),
                "warn" => tok::warn(),
                _ => hx("#60a5fa"),
            };
            let card = col()
                .w_full()
                .gap(4.0)
                .px(11.0)
                .py(9.0)
                .radius(8.0)
                .fill(tok::fill())
                .border(1.0, tok::border())
                .child(
                    row()
                        .w_full()
                        .gap(7.0)
                        .center_y()
                        .child(
                            el()
                                .size(7.0, 7.0)
                                .radius(999.0)
                                .fill(dot),
                        )
                        .child(
                            text(issue.title.clone())
                                .font(TextStyle::new(12.0, 600.0))
                                .color(tok::text()),
                        )
                        .child(
                            text(if issue.count > 0 { issue.count.to_string() } else { String::new() })
                                .font(TextStyle::new(11.0, 500.0).mono())
                                .color(tok::text3()),
                        ),
                )
                .child(
                    text(issue.detail.clone())
                        .font(TextStyle::new(11.0, 400.0))
                        .color(tok::text2())
                        .wrap(),
                );
            let mut card = card;
            for s in issue.samples.iter().take(60) {
                card = card.child(
                    text(s.clone())
                        .font(TextStyle::new(10.0, 400.0).mono())
                        .color(tok::text3())
                        .truncate(),
                );
            }
            if issue.samples.len() > 60 {
                card = card.child(
                    text(format!("…… 还有 {} 条", issue.samples.len() - 60))
                        .font(TextStyle::new(10.0, 400.0))
                        .color(tok::text3()),
                );
            }
            body = body.child(card);
        }
    } else {
        body = body.child(
            text("没有发现问题。".to_owned())
                .font(TextStyle::new(12.0, 400.0))
                .color(tok::text3()),
        );
    }
    let _ = (m, k);
    body
}

struct TreeNode<'a> {
    name: String,
    path: String,
    folder: bool,
    file: Option<&'a QcRefFile>,
    children: Vec<TreeNode<'a>>,
}

fn build_tree(files: &[QcRefFile]) -> Vec<TreeNode<'_>> {
    let mut root: Vec<TreeNode<'_>> = Vec::new();
    for f in files {
        let parts: Vec<&str> = f.path.split('/').collect();
        let mut level = &mut root;
        let mut prefix = String::new();
        for (i, part) in parts.iter().enumerate() {
            let is_file = i + 1 == parts.len();
            let node_path = if is_file {
                f.path.clone()
            } else {
                format!("{prefix}{part}/")
            };
            let pos = level.iter().position(|n| n.name == *part && n.folder == !is_file);
            let idx = if let Some(p) = pos {
                p
            } else {
                level.push(TreeNode {
                    name: (*part).to_owned(),
                    path: node_path.clone(),
                    folder: !is_file,
                    file: if is_file { Some(f) } else { None },
                    children: Vec::new(),
                });
                level.len() - 1
            };
            if !is_file {
                prefix = node_path;
                level = &mut level[idx].children;
            }
        }
    }
    fn sort(nodes: &mut [TreeNode<'_>]) {
        nodes.sort_by(|a, b| {
            if a.folder == b.folder {
                a.name.cmp(&b.name)
            } else if a.folder {
                std::cmp::Ordering::Less
            } else {
                std::cmp::Ordering::Greater
            }
        });
        for n in nodes.iter_mut() {
            sort(&mut n.children);
        }
    }
    sort(&mut root);
    root
}

fn is_mission_script(p: &str) -> bool {
    let p = p.to_ascii_lowercase();
    p.starts_with("missions/") && p.ends_with(".txt")
}

fn is_sound_cache(p: &str) -> bool {
    let p = p.to_ascii_lowercase();
    p.ends_with("/sound.cache") || p == "sound.cache"
}

fn file_kind_tag(p: &str) -> Option<&'static str> {
    let p = p.to_ascii_lowercase();
    if is_mission_script(&p) { return Some("战役脚本"); }
    if is_sound_cache(&p) { return Some("音频缓存"); }
    if p.ends_with(".dx90.vtx") { return Some("DX9 顶点索引"); }
    if p.ends_with(".dx80.vtx") { return Some("DX8 顶点索引"); }
    if p.ends_with(".sw.vtx") { return Some("软件顶点索引"); }
    if p.ends_with(".vtx") { return Some("顶点索引"); }
    if p.ends_with(".vvd") { return Some("顶点数据"); }
    if p.ends_with(".phy") { return Some("物理碰撞"); }
    if p.ends_with(".ani") { return Some("动画数据"); }
    if p.ends_with(".mdl") { return Some("模型"); }
    if p.ends_with(".bsp") { return Some("地图本体"); }
    if p.ends_with(".nav") { return Some("导航网格"); }
    if p.ends_with(".ain") { return Some("AI 导航"); }
    if p.ends_with(".lmp") { return Some("地图附加数据"); }
    None
}

fn companion_sets(g: &QcGraph) -> (HashMap<String, Vec<String>>, HashMap<String, String>) {
    let mut by_model: HashMap<String, Vec<String>> = HashMap::new();
    let mut by_member: HashMap<String, String> = HashMap::new();
    for e in &g.edges {
        if e.kind != "companion" || !e.resolved {
            continue;
        }
        let m = by_model.entry(e.from.clone()).or_insert_with(|| vec![e.from.clone()]);
        if !m.contains(&e.to) {
            m.push(e.to.clone());
        }
    }
    for (model, members) in &mut by_model {
        members.sort();
        members.retain(|x| x != model);
        members.insert(0, model.clone());
        for m in members.iter() {
            by_member.insert(m.clone(), model.clone());
        }
    }
    (by_model, by_member)
}

fn match_filter(g: &QcGraph, bit: u16, f: &QcRefFile) -> bool {
    match bit {
        0 => f.overrides,
        1 => f.referenced > 0 && !f.companion,
        2 => companion_sets(g).1.get(&f.key).is_some_and(|m| m == &f.key && !f.map),
        3 => f.companion,
        4 => f.redundant,
        5 => g.edges.iter().any(|e| e.from == f.key && !e.resolved && e.vanilla_in.is_none()),
        6 => f.category == "foreign" || f.category == "unread",
        7 => f.category == "backup",
        8 => f.entry,
        9 => f.script,
        10 => f.map,
        11 => f.color_correction,
        _ => true,
    }
}

fn hit_filter(ui: &QcUi, g: &QcGraph, f: &QcRefFile) -> bool {
    if ui.filters == 0 {
        return true;
    }
    (0..12u16).any(|b| ui.has(b) && match_filter(g, b, f))
}

fn detail_page(g: &QcGraph, scope: Option<&QcScope>, ui: &QcUi, k: &Kit) -> El {
    let mut body = col().w_full().gap(8.0).px(22.0).py(12.0);
    let bar = row()
        .w_full()
        .gap(10.0)
        .center_y()
        .child(
            text(format!(
                "共 {} 个文件 · {} 条引用 · {} 个覆盖原版 · {} 个冗余{}",
                g.files.len(),
                g.edges.len(),
                g.overrides,
                g.redundant.len(),
                if g.truncated { "（不完整）" } else { "" }
            ))
            .font(TextStyle::new(11.5, 400.0))
            .color(tok::text2()),
        )
        .child(if let Some(sc) = scope {
            pill(
                format!("合集「{}」{} 个分包联合质检", sc.name, sc.members.len()),
                tok::text2(),
                tok::fill(),
                tok::border(),
                10.5,
            )
            .label(format!("联合质检的分包：{}", sc.members.join("、")))
        } else {
            el()
        });
    body = body.child(bar);
    // 图例兼多选筛选器（6 个一行）
    for chunk in LEGEND.chunks(6) {
        let mut r = row().w_full().gap(4.0).center_y();
        for (label, tip, bit) in chunk {
            let on = ui.has(*bit);
            let l = label.to_string();
            let t = tip.to_string();
            let b = *bit;
            r = r.child(
                row()
                    .h(22.0)
                    .px(6.0)
                    .gap(4.0)
                    .center_y()
                    .radius(5.0)
                    .fill(if on { tok::hover_strong() } else { tok::fill() })
                    .border(1.0, if on { tok::border_strong() } else { tok::border() })
                    .cursor(rune::Cursor::Pointer)
                    .label(t)
                    .on_press(move |s: &mut App, _tx: &mut Tx| {
                        s.qc_ui.toggle(b);
                    })
                    .child(
                        el()
                            .size(6.0, 6.0)
                            .radius(2.0)
                            .fill(if on { tok::accent() } else { tok::text3() }),
                    )
                    .child(
                        text(l)
                            .font(TextStyle::new(10.0, 400.0))
                            .color(if on { tok::text() } else { tok::text3() }),
                    ),
            );
        }
        body = body.child(r);
    }
    if ui.filters != 0 {
        body = body.child(
            row()
                .cursor(rune::Cursor::Pointer)
                .label("清除图例筛选".to_owned())
                .on_press(|s: &mut App, _tx: &mut Tx| s.qc_ui.filters = 0)
                .child(
                    text("清除筛选".to_owned())
                        .font(TextStyle::new(10.5, 500.0))
                        .color(tok::accent_text()),
                ),
        );
    }

    let tree = build_tree(&g.files);
    // 首次打开默认展开第一层目录（渲染期只读，点击时由回调改写 s.qc_ui）
    let mut expanded = ui.expanded.clone();
    if !ui.expanded_once {
        for n in &tree {
            if n.folder && !expanded.iter().any(|x| x == &n.path) {
                expanded.push(n.path.clone());
            }
        }
    }
    let is_expanded = |p: &str| expanded.iter().any(|x| x == p);
    let filtering = ui.filters != 0;
    let mut rows: Vec<(usize, &TreeNode<'_>)> = Vec::new();
    fn walk<'a>(
        nodes: &'a [TreeNode<'a>],
        depth: usize,
        filtering: bool,
        ui: &QcUi,
        g: &QcGraph,
        expanded: &[String],
        out: &mut Vec<(usize, &'a TreeNode<'a>)>,
    ) {
        for n in nodes {
            if n.folder {
                let before = out.len();
                out.push((depth, n));
                let show_children = filtering || expanded.iter().any(|x| x == &n.path);
                if show_children {
                    walk(&n.children, depth + 1, filtering, ui, g, expanded, out);
                }
                if filtering && out.len() == before + 1 {
                    out.pop();
                }
            } else if n.file.is_some_and(|f| hit_filter(ui, g, f)) {
                out.push((depth, n));
            }
            if out.len() >= 3000 {
                return;
            }
        }
    }
    walk(&tree, 0, filtering, ui, g, &expanded, &mut rows);

    let expand_all = {
        let mut v: Vec<String> = Vec::new();
        fn collect(nodes: &[TreeNode<'_>], out: &mut Vec<String>) {
            for n in nodes {
                if n.folder && !n.children.is_empty() {
                    out.push(n.path.clone());
                    collect(&n.children, out);
                }
            }
        }
        collect(&tree, &mut v);
        v
    };
    let has_dirs = !expand_all.is_empty();
    let all_expanded = has_dirs && expand_all.iter().all(|p| is_expanded(p));

    let mut tree_col = col().w_full().gap(0.0).px(4.0).py(3.0);
    for (depth, n) in rows {
        let mut r = row()
            .w_full()
            .h(23.0)
            .center_y()
            .gap(4.0)
            .px(6.0)
            .radius(4.0)
            .cursor(rune::Cursor::Pointer)
            .label(n.path.clone());
        if n.folder {
            let p = n.path.clone();
            r = r.on_press(move |s: &mut App, _tx: &mut Tx| s.qc_ui.toggle_dir(p.clone()));
        } else if let Some(f) = n.file {
            let p = f.path.clone();
            r = r.on_press(move |s: &mut App, _tx: &mut Tx| s.qc_ui.selected = Some(p.clone()));
        }
        let selected = n
            .file
            .is_some_and(|f| ui.selected.as_deref() == Some(f.path.as_str()));
        if selected {
            r = r.fill(tok::hover_strong());
        } else {
            r = r.hover_fill(tok::hover());
        }
        r = r.child(
            text(if n.folder {
                if is_expanded(&n.path) { "▾" } else { "▸" }
            } else {
                ""
            }
            .to_owned())
            .font(TextStyle::new(10.0, 400.0))
            .color(tok::text3())
            .w(11.0),
        );
        r = r.child(
            text(n.name.clone())
                .font(TextStyle::new(11.0, if n.folder { 600.0 } else { 400.0 }))
                .color(if n.folder { tok::text() } else { tok::text2() })
                .w((200.0 - depth.min(8) as f32 * 12.0).max(60.0))
                .truncate(),
        );
        if let Some(f) = n.file {
            if f.overrides {
                r = r.child(badge("覆盖", "ok"));
            }
            if f.entry {
                r = r.child(badge("入口", "info"));
            }
            if f.script {
                r = r.child(badge(if is_mission_script(&f.path) { "战役脚本" } else { "脚本" }, "info"));
            }
            if f.map {
                r = r.child(badge("地图", "info"));
            }
            if f.color_correction {
                r = r.child(badge("颜色校正", "info"));
            }
            if f.referenced > 0 && !f.companion {
                r = r.child(badge("引用", ""));
            }
            let (by_model, by_member) = companion_sets(g);
            let is_host = by_member.get(&f.key).is_some_and(|m| m == &f.key);
            if is_host && !f.map {
                let cnt = by_model.get(&f.key).map(|v| v.len()).unwrap_or(0);
                r = r.child(badge(&format!("主件 · {cnt}"), "info"));
            } else if f.companion {
                r = r.child(badge("配套", "info"));
            } else if f.path.to_ascii_lowercase().ends_with(".mdl") && !f.map {
                r = r.child(badge("模型", "info"));
            }
            if is_sound_cache(&f.path) {
                r = r.child(badge("音频缓存", "info"));
            }
            if f.redundant {
                r = r.child(badge("冗余", "warn"));
            }
            match f.category.as_str() {
                "meta" => r = r.child(badge("元数据", "")),
                "foreign" | "unread" => r = r.child(badge("不读", "info")),
                "backup" => r = r.child(badge("备份", "info")),
                "source" => r = r.child(badge("工程文件", "")),
                _ => {}
            }
            if let Some(tag) = file_kind_tag(&f.path) {
                r = r.child(badge(tag, ""));
            }
        }
        tree_col = tree_col.child(r);
    }

    let mut left = col().w(460.0).min_w(0.0).gap(5.0);
    left = left.child(
        row()
            .w_full()
            .center_y()
            .gap(12.0)
            .child(
                row()
                    .label("展开所有目录".to_owned())
                    .cursor(rune::Cursor::Pointer)
                    .on_press(|s: &mut App, _tx: &mut Tx| {
                        if s.qc_ui.filters == 0 {
                            s.qc_ui.expanded.clear();
                            s.qc_ui.expanded_once = true;
                        }
                    })
                    .child(text("全部展开".to_owned()).font(TextStyle::new(10.5, 400.0)).color(tok::accent_text())),
            )
            .child(
                row()
                    .label("只留第一层目录".to_owned())
                    .cursor(rune::Cursor::Pointer)
                    .on_press(|s: &mut App, _tx: &mut Tx| {
                        if s.qc_ui.filters == 0 {
                            s.qc_ui.expanded.clear();
                            s.qc_ui.expanded_once = false;
                        }
                    })
                    .child(text("全部收起".to_owned()).font(TextStyle::new(10.5, 400.0)).color(tok::accent_text())),
            ),
    );
    let _ = (all_expanded, filtering);
    left = left.child(
        col()
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .radius(8.0)
            .fill(tok::fill())
            .border(1.0, tok::border())
            .scroll(ScrollSpec { stick_bottom: false })
            .child(tree_col),
    );

    // 右侧：选中文件的引用关系
    let by_path: HashMap<&str, &QcRefFile> = g.files.iter().map(|f| (f.path.as_str(), f)).collect();
    let by_key: HashMap<&str, &QcRefFile> = g.files.iter().map(|f| (f.key.as_str(), f)).collect();
    let mut right = col()
        .grow(1.0)
        .min_w(0.0)
        .gap(10.0)
        .px(12.0)
        .py(12.0)
        .radius(8.0)
        .fill(tok::fill())
        .border(1.0, tok::border())
        .scroll(ScrollSpec { stick_bottom: false });
    if let Some(f) = ui.selected.as_deref().and_then(|p| by_path.get(p).copied()) {
        right = right.child(
            col()
                .w_full()
                .gap(6.0)
                .child(text(f.path.clone()).font(TextStyle::new(11.5, 600.0).mono()).color(tok::text()).wrap())
                .child(
                    row()
                        .w_full()
                        .gap(5.0)
                        .child(badge(&category_text(&f.category), ""))
                        .child(badge(&fmt_size(f.bytes), ""))
                        .child(if f.overrides { badge("覆盖原版", "ok") } else { el() })
                        .child(if f.entry { badge("脚本入口", "info") } else { el() })
                        .child(if f.redundant { badge("冗余", "warn") } else { el() })
                        .child(if f.referenced > 0 {
                            badge(&format!("被引用 {}", f.referenced), "")
                        } else {
                            el()
                        }),
                ),
        );
        // 解释性提示（对齐主线右侧 qc-ref-note）
        if f.overrides {
            right = right.child(
                text(format!(
                    "覆盖原版：官方游戏里本来就有 {}（{}）。装进 addons 后这一份会顶掉官方文件。",
                    f.path,
                    f.overrides_in.as_deref().unwrap_or("原版")
                ))
                .font(TextStyle::new(10.5, 400.0))
                .color(tok::ok_text())
                .wrap(),
            );
        }
        if let Some(b) = &f.backup_of {
            right = right.child(
                text(format!(
                    "原版备份：这个文件是官方 {}（{}）的备份，CRC32 0x{:x} 一致；引擎不会读这份带后缀的副本。",
                    b.path, b.source, b.crc
                ))
                .font(TextStyle::new(10.5, 400.0))
                .color(tok::ok_text())
                .wrap(),
            );
        }
        if f.entry {
            right = right.child(
                text("脚本入口：引擎在地图/模式启动时按固定文件名直接执行，同名全局函数会互相覆盖，是脚本冲突最该留意的一类文件。".to_owned())
                    .font(TextStyle::new(10.5, 400.0))
                    .color(tok::ok_text())
                    .wrap(),
            );
        }
        if f.script {
            right = right.child(
                text(if is_mission_script(&f.path) {
                    "战役脚本：定义战役名称、地图顺序、模式与结局配置；引擎扫描 missions/ 自动加载，不需要别处引用。"
                } else {
                    "脚本：由入口或其它脚本用 IncludeScript 加载后才生效，本身不算入口。"
                }
                .to_owned())
                .font(TextStyle::new(10.5, 400.0))
                .color(tok::ok_text())
                .wrap(),
            );
        }
        if f.map {
            right = right.child(
                text("地图：引擎按地图名从 maps/ 直接加载；同名的 .nav / .ain / .lmp 按文件名配对。".to_owned())
                    .font(TextStyle::new(10.5, 400.0))
                    .color(tok::ok_text())
                    .wrap(),
            );
        }
        if f.color_correction {
            right = right.child(
                text("颜色校正：.vcc 是调色工程文件（游戏不读）；实际加载的是 materials/correction/ 下的 .raw / .pwl.raw 查找表。".to_owned())
                    .font(TextStyle::new(10.5, 400.0))
                    .color(tok::text3())
                    .wrap(),
            );
        }
        let (by_model, by_member) = companion_sets(g);
        if let Some(model) = by_member.get(&f.key) {
            if let Some(members) = by_model.get(model) {
                right = right.child(
                    text(format!("同一套文件（{}）", members.len()))
                        .font(TextStyle::new(11.0, 600.0))
                        .color(tok::text3()),
                );
                for m in members {
                    let label = by_key.get(m.as_str()).map(|x| x.path.clone()).unwrap_or_else(|| m.clone());
                    let target = by_key.get(m.as_str()).map(|x| x.path.clone());
                    let mut item = row()
                        .w_full()
                        .gap(6.0)
                        .px(7.0)
                        .py(5.0)
                        .radius(5.0)
                        .fill(tok::panel())
                        .border(1.0, tok::border());
                    if let Some(t) = target {
                        item = item
                            .cursor(rune::Cursor::Pointer)
                            .on_press(move |s: &mut App, _tx: &mut Tx| s.qc_ui.selected = Some(t.clone()));
                    }
                    item = item
                        .child(badge(if m == model { "主件" } else { "配套" }, "info"))
                        .child(text(label.clone()).font(TextStyle::new(10.5, 400.0).mono()).color(tok::text()).truncate());
                    if let Some(tag) = file_kind_tag(&label) {
                        item = item.child(badge(tag, ""));
                    }
                    right = right.child(item);
                }
            }
        }
        for (title, edges, outgoing) in [
            ("引用了", g.edges.iter().filter(|e| e.from == f.key).collect::<Vec<_>>(), true),
            ("被引用", g.edges.iter().filter(|e| e.to == f.key).collect::<Vec<_>>(), false),
        ] {
            right = right.child(
                text(format!("{title} {}", edges.len()))
                    .font(TextStyle::new(11.0, 600.0))
                    .color(tok::text3()),
            );
            if edges.is_empty() {
                right = right.child(
                    text(if outgoing { "没有引用其他文件。" } else { "没有被任何文件引用。" }.to_owned())
                        .font(TextStyle::new(10.5, 400.0))
                        .color(tok::text3()),
                );
            }
            for e in edges.iter().take(80) {
                let other = if outgoing { &e.to } else { &e.from };
                let label = by_key.get(other.as_str()).map(|x| x.path.clone()).unwrap_or_else(|| other.clone());
                let jump = by_key.get(other.as_str()).map(|x| x.path.clone());
                let mut item = row()
                    .w_full()
                    .gap(6.0)
                    .px(7.0)
                    .py(5.0)
                    .radius(5.0)
                    .fill(tok::panel())
                    .border(1.0, tok::border());
                if let Some(t) = jump {
                    item = item
                        .cursor(rune::Cursor::Pointer)
                        .on_press(move |s: &mut App, _tx: &mut Tx| s.qc_ui.selected = Some(t.clone()));
                }
                item = item
                    .child(badge(ref_kind_text(&e.kind), ""))
                    .child(text(label).font(TextStyle::new(10.5, 400.0).mono()).color(tok::text()).truncate());
                if let Some(emb) = &e.embedded_in {
                    item = item.child(badge(&format!("内嵌于 {}", emb), "info"));
                } else if !e.resolved && e.vanilla_in.is_some() {
                    item = item.child(badge("原版", "info"));
                } else if !e.resolved {
                    item = item.child(badge("缺失", "bad"));
                } else if outgoing && scope.is_some() && !by_key.contains_key(e.to.as_str()) {
                    item = item
                        .child(badge("合集内", "info"))
                        .label(format!("目标在合集的其他分包里，已一起质检：{}", e.to));
                }
                if !outgoing {
                    if let Some(fp) = &e.from_part {
                        if !by_key.contains_key(e.from.as_str()) {
                            item = item
                                .child(badge(&format!("分包 {}", part_label(fp)), "info"))
                                .label(format!("引用方在合集的其他分包里：{fp}"));
                        }
                    }
                }
                if !outgoing && by_key.get(other.as_str()).is_some_and(|x| x.redundant) {
                    item = item.child(badge("引用方已死", "warn"));
                }
                right = right.child(item);
            }
        }
    } else {
        right = right.child(
            text("点击左侧目录树里的文件，查看它引用了谁、又被谁引用；成套的 MDL 与配套文件会一起列出来。".to_owned())
                .font(TextStyle::new(11.5, 400.0))
                .color(tok::text3())
                .wrap(),
        );
    }

    body = body.child(row().w_full().grow(1.0).min_h(0.0).gap(10.0).child(left).child(right));
    let _ = k;
    body
}

/// 质检明细弹窗（压在详情抽屉之上，对应主线 QcDialog.vue）
pub fn qc_dialog(s: &App, k: &Kit) -> Option<El> {
    if !s.detail_qc_open {
        return None;
    }
    let idx = s.selected?;
    let m = s.mods.get(idx)?;
    let root = s.active_lib_root();
    let report = load_report(&root, m);
    let busy = s.detail_checking.as_deref() == Some(m.key.as_str());
    let redundant_cnt = report
        .as_ref()
        .and_then(|r| r.graph.as_ref())
        .map(|g| g.redundant.len())
        .unwrap_or(0);

    let header = row()
        .w_full()
        .px(22.0)
        .py(13.0)
        .center_y()
        .justify_between()
        .child(
            col()
                .gap(3.0)
                .min_w(0.0)
                .grow(1.0)
                .child(
                    text("质检结果".to_owned())
                        .font(TextStyle::new(14.0, 650.0))
                        .color(tok::text()),
                )
                .child(
                    text(format!(
                        "{} · {}",
                        m.custom_title.as_deref().filter(|t| !t.trim().is_empty()).unwrap_or(&m.title),
                        m.key
                    ))
                        .font(TextStyle::new(11.0, 400.0))
                        .color(tok::text3())
                        .truncate(),
                ),
        )
        .child(
            row()
                .size(28.0, 28.0)
                .center()
                .radius(7.0)
                .hover_fill(tok::hover_strong())
                .cursor(rune::Cursor::Pointer)
                .label("关闭质检结果".to_owned())
                .on_press(|s: &mut App, _tx: &mut Tx| s.detail_qc_open = false)
                .child(icon(&X, 15.0).color(tok::text2())),
        );

    let mut dialog = col()
        .key("qc-dialog")
        .w(1100.0)
        .max_w((s.win_w as f32 - 48.0).max(420.0))
        .h(660.0)
        .max_h((s.win_h as f32 - 48.0).max(360.0))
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
        .modal::<App>(true, |s: &mut App| s.detail_qc_open = false)
        .on_escape(|s: &mut App, _tx: &mut Tx| s.detail_qc_open = false)
        .child(header);

    // 基础 / 详细 页签
    let mut tabs = row().w_full().gap(4.0).px(22.0).border_sides([0.0, 0.0, 1.0, 0.0], tok::border());
    let has_weapon = s
        .qc_weapon_report
        .as_ref()
        .map(|r| r.is_weapon && !r.weapons.is_empty())
        .unwrap_or(false);
    let weapon_count = s.qc_weapon_report.as_ref().map(|r| r.weapons.len()).unwrap_or(0);
    let mut tab_list: Vec<(u8, &str)> = vec![(0u8, "基础"), (1u8, "详细")];
    if has_weapon {
        tab_list.push((2u8, "武器"));
    }
    for (i, name) in tab_list {
        let active = s.qc_ui.tab == i;
        let mut t = row()
            .h(36.0)
            .px(12.0)
            .gap(5.0)
            .center_y()
            .cursor(rune::Cursor::Pointer)
            .label(name.to_owned())
            .on_press(move |s: &mut App, _tx: &mut Tx| {
                s.qc_ui.tab = i;
                if i == 2 {
                    crate::views::qc_weapon::ensure_report(s);
                }
            })
            .child(
                text(name.to_owned())
                    .font(TextStyle::new(12.0, if active { 650.0 } else { 400.0 }))
                    .color(if active { tok::text() } else { tok::text2() }),
            );
        if i == 1 && redundant_cnt > 0 {
            t = t.child(badge(&redundant_cnt.to_string(), "warn"));
        }
        if i == 2 && weapon_count > 0 {
            t = t.child(badge(&weapon_count.to_string(), "accent"));
        }
        if active {
            t = t.border_sides([0.0, 0.0, 2.0, 0.0], tok::accent());
        }
        tabs = tabs.child(t);
    }
    dialog = dialog.child(tabs);

    let mut content: El;
    match &report {
        Some(_) if s.qc_ui.tab == 2 => {
            content = crate::views::qc_weapon::weapon_page(s, k);
        }
        Some(r) => {
            if s.qc_ui.tab == 1 {
                if let Some(g) = r.graph.as_ref() {
                    content = detail_page(g, r.scope.as_ref(), &s.qc_ui, k);
                } else {
                    content = col().w_full().grow(1.0).center().child(
                        text("这份质检记录还没有引用图，点右下角「重新质检」生成。".to_owned())
                            .font(TextStyle::new(12.0, 400.0))
                            .color(tok::text3()),
                    );
                }
            } else {
                content = basic_page(r, m, k);
            }
        }
        None => {
            content = col().w_full().grow(1.0).center().child(
                text("这个包还没有质检记录，点右下角「立即质检」检查这个包。".to_owned())
                    .font(TextStyle::new(12.0, 400.0))
                    .color(tok::text3()),
            );
        }
    }
    content = content.grow(1.0).min_h(0.0).scroll(ScrollSpec { stick_bottom: false });
    dialog = dialog.child(content);

    let ridx = idx;
    dialog = dialog.child(
        row()
            .w_full()
            .center_y()
            .justify_between()
            .px(22.0)
            .py(11.0)
            .border_sides([1.0, 0.0, 0.0, 0.0], tok::border())
            .child(
                text(
                    if s.qc_ui.tab == 2 {
                        "武器改动 · 射速 / 伤害没改时取原版游戏数据，改了取 MOD 的 · 试听按实际射击循环连发（含拉栓 / 装填）"
                    } else {
                        "目录树 + 引用关系 · 配套文件按「主件 / 配套」成套标记"
                    }
                    .to_owned(),
                )
                .font(TextStyle::new(10.5, 400.0))
                .color(tok::text3())
                .truncate(),
            )
            .child(
                row()
                    .gap(8.0)
                    .child(
                        row()
                            .h(28.0)
                            .px(12.0)
                            .center_y()
                            .radius(7.0)
                            .fill(tok::fill())
                            .border(1.0, tok::border_strong())
                            .cursor(rune::Cursor::Pointer)
                            .label(if busy { "质检中" } else { "重新质检" }.to_owned())
                            .on_press(move |s: &mut App, _tx: &mut Tx| s.detail_verify(ridx))
                            .child(
                                text(if busy { "质检中…" } else if report.is_some() { "重新质检" } else { "立即质检" }.to_owned())
                                    .font(TextStyle::new(11.5, 500.0))
                                    .color(tok::text()),
                            ),
                    )
                    .child(
                        row()
                            .h(28.0)
                            .px(12.0)
                            .center_y()
                            .radius(7.0)
                            .fill(tok::fill())
                            .border(1.0, tok::border_strong())
                            .cursor(rune::Cursor::Pointer)
                            .label("关闭".to_owned())
                            .on_press(|s: &mut App, _tx: &mut Tx| s.detail_qc_open = false)
                            .child(
                                text("关闭".to_owned())
                                    .font(TextStyle::new(11.5, 500.0))
                                    .color(tok::text()),
                            ),
                    ),
            ),
    );
    Some(
        el()
            .key("qc-overlay")
            .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
            .fill(crate::theme::tok::overlay())
            .backdrop_blur(3.0) // 主线 QcDialog .overlay: blur(3px)
            .center()
            .child(dialog),
    )
}
