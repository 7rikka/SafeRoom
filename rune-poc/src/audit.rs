//! 库页的「校验 / 质检 / 冲突检测」：在后台线程里离线检查 VPK（对应主线
//! `one_verify.rs` / `verify_job.rs` / `qc.rs` / `conflict_job.rs` 的精简版）。
//!
//! 这里只做本地能确定的事：
//! - 校验：文件存在、大小与列出一致、目录树可解析、条目数据 CRC 一致、包内容质检结论；
//! - 质检：把包内文件按「游戏会不会读」分类，判断这个包装进去有没有效果；
//! - 冲突：列出多个选中 MOD 里指向同一包内路径的文件。

use std::collections::BTreeMap;
use std::path::Path;

use crate::data::resolve_inside;
use crate::vpk;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Verdict {
    Good,
    Warn,
    Invalid,
}

#[derive(Clone)]
pub struct Step {
    pub label: String,
    pub ok: bool,
    pub detail: String,
}

#[derive(Clone)]
pub struct ModCheck {
    pub key: String,
    pub title: String,
    pub parse_ok: bool,
    pub verdict: Verdict,
    /// 校验是否全部通过（有步骤失败即 false）
    pub verify_ok: bool,
    pub steps: Vec<Step>,
    pub size: u64,
    pub entries: usize,
    pub live: usize,
    pub meta: usize,
    pub aux: usize,
    pub source: usize,
    pub typo: usize,
    pub foreign: usize,
    pub typo_samples: Vec<String>,
    /// 包内路径（冲突检测用）
    pub paths: Vec<String>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum JobKind {
    Verify,
    Qc,
    Conflict,
}

pub struct ConflictGroup {
    pub path: String,
    /// `(key, 标题)`，按传入顺序
    pub owners: Vec<(String, String)>,
}

pub struct JobOutcome {
    pub kind: JobKind,
    pub rows: Vec<ModCheck>,
    pub conflicts: Vec<ConflictGroup>,
    pub scanned: usize,
    pub failed: Vec<String>,
    pub total_paths: usize,
    pub elapsed_ms: u64,
    /// 中途被用户停止（已扫完的条目仍保留在结果里）
    pub canceled: bool,
}

/// 校验进度：后台线程写，界面 `poll` / 渲染时读。
#[derive(Clone, Default)]
pub struct AuditProgress {
    pub done: usize,
    pub total: usize,
    pub current: String,
    pub percent: f32,
    pub running: bool,
    pub canceled: bool,
}

/// 单条校验浮层状态（对应主线 `useVerifyOne.ts` / `VerifyHud.vue`）。
/// `inspect` 在关键阶段写入，`detail_verify` 的后台线程在收尾时标记完成/失败。
#[derive(Clone, Default)]
pub struct OneVerifyState {
    pub running: bool,
    /// 0 运行中 / 1 完成 / 2 失败
    pub status: u8,
    pub title: String,
    pub label: String,
    pub step: u8,
    pub steps: u8,
    pub percent: u8,
    pub message: String,
    pub ended_at: u64,
}

pub static ONE_VERIFY: std::sync::OnceLock<std::sync::Mutex<OneVerifyState>> =
    std::sync::OnceLock::new();

pub fn one_state() -> &'static std::sync::Mutex<OneVerifyState> {
    ONE_VERIFY.get_or_init(|| std::sync::Mutex::new(OneVerifyState::default()))
}

fn one_progress(step: u8, label: &str, percent: u8, message: impl Into<String>) {
    if let Ok(mut g) = one_state().lock() {
        g.running = true;
        g.status = 0;
        g.step = step;
        g.steps = 5;
        g.label = label.to_owned();
        g.percent = percent;
        g.message = message.into();
    }
}

const ROOTS: &[&str] = &[
    "materials/",
    "models/",
    "sound/",
    "scripts/",
    "particles/",
    "maps/",
    "missions/",
    "modes/",
    "resource/",
    "media/",
    "scenes/",
    "expressions/",
    "cfg/",
    "platform/",
    "bin/",
];

const PROJECT_DIRS: &[&str] = &[
    "source files/",
    "source flies/",
    "sourcefiles/",
    "modelsrc/",
    "mapsrc/",
    "materialsrc/",
    "decompiled/",
    "decompile/",
    "_backup/",
    "backup/",
    "raw files/",
    "tutorial/",
];

const DOC_EXTS: &[&str] = &[
    "txt", "doc", "docx", "pdf", "rtf", "md", "html", "htm", "url", "lnk", "xls", "xlsx", "ppt",
    "pptx", "odt", "epub",
];

const IMAGE_EXTS: &[&str] = &["png", "jpg", "jpeg", "webp", "bmp", "gif"];

const ARCHIVE_EXTS: &[&str] = &["7z", "zip", "rar", "vpk", "tar", "gz", "bz2", "xz"];

const PROJECT_EXTS: &[&str] = &[
    "smd", "qc", "qci", "vta", "dmx", "psd", "blend", "max", "ma", "mb", "vmf", "vmx", "fbx",
    "obj", "3ds", "vcc",
];

/// 目录名写错：命中就说明这批文件引擎根本看不见（长度优先）
const TYPO_ROOTS: &[&str] = &[
    "materials/vgui/vgui/",
    "materials/materials/",
    "materials/model/",
    "vgui/vgui/",
    "sounds/",
    "material/",
    "textures/",
    "texture/",
    "vgui/",
    "model/",
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Live,
    Meta,
    Aux,
    Source,
    Typo,
    Foreign,
}

fn ext_of(p: &str) -> &str {
    let name = p.rsplit('/').next().unwrap_or(p);
    match name.rfind('.') {
        Some(i) => &name[i + 1..],
        None => "",
    }
}

fn file_name_of(p: &str) -> &str {
    p.rsplit('/').next().unwrap_or(p)
}

fn classify(path: &str) -> Kind {
    let p = path.to_ascii_lowercase();
    let name = file_name_of(&p);
    // 元数据：附加内容列表显示用，不进游戏世界
    if name == "addoninfo.txt"
        || name.starts_with("addonimage.")
        || name == "thumbs.db"
        || name == "desktop.ini"
    {
        return Kind::Meta;
    }
    if TYPO_ROOTS.iter().any(|r| p.starts_with(r)) {
        return Kind::Typo;
    }
    if PROJECT_DIRS.iter().any(|d| p.starts_with(d)) {
        return Kind::Source;
    }
    let ext = ext_of(&p);
    if ROOTS.iter().any(|r| p.starts_with(r)) {
        return Kind::Live;
    }
    if PROJECT_EXTS.contains(&ext) {
        return Kind::Source;
    }
    if DOC_EXTS.contains(&ext) || IMAGE_EXTS.contains(&ext) || ARCHIVE_EXTS.contains(&ext) {
        return Kind::Aux;
    }
    Kind::Foreign
}

/// 检查单个 MOD。`expected_size` 为库列表里记录的大小（0 表示不比）。
pub fn inspect(
    root: &Path,
    key: &str,
    title: &str,
    expected_size: u64,
    do_crc: bool,
    keep_paths: bool,
) -> ModCheck {
    let mut mc = ModCheck {
        key: key.to_owned(),
        title: title.to_owned(),
        parse_ok: false,
        verdict: Verdict::Invalid,
        verify_ok: true,
        steps: Vec::new(),
        size: 0,
        entries: 0,
        live: 0,
        meta: 0,
        aux: 0,
        source: 0,
        typo: 0,
        foreign: 0,
        typo_samples: Vec::new(),
        paths: Vec::new(),
    };
    one_progress(1, "检查文件", 5, "");
    let Some(path) = resolve_inside(root, key) else {
        mc.verify_ok = false;
        mc.steps.push(Step {
            label: "文件存在".into(),
            ok: false,
            detail: "路径不合法".into(),
        });
        return mc;
    };
    let meta = std::fs::metadata(&path);
    let exists = meta.as_ref().map(|m| m.is_file()).unwrap_or(false);
    mc.size = meta.as_ref().map(|m| m.len()).unwrap_or(0);
    mc.steps.push(Step {
        label: "文件存在".into(),
        ok: exists,
        detail: if exists {
            format!("{} · {}", key, crate::theme::fmt_size(mc.size))
        } else {
            "库目录里找不到这个文件".into()
        },
    });
    if !exists {
        mc.verify_ok = false;
        return mc;
    }
    one_progress(2, "读取文件大小", 15, crate::theme::fmt_size(mc.size));
    let size_ok = expected_size == 0 || mc.size == expected_size;
    mc.verify_ok &= size_ok;
    mc.steps.push(Step {
        label: "文件大小".into(),
        ok: size_ok,
        detail: if size_ok {
            "与库列表记录一致".into()
        } else {
            format!(
                "列表记录 {}，实际 {}",
                crate::theme::fmt_size(expected_size),
                crate::theme::fmt_size(mc.size)
            )
        },
    });

    let vpk = match vpk::parse(&path) {
        Ok(v) => v,
        Err(e) => {
            mc.verify_ok = false;
            mc.steps.push(Step {
                label: "解析包结构".into(),
                ok: false,
                detail: e,
            });
            return mc;
        }
    };
    mc.parse_ok = true;
    mc.entries = vpk.entries.len();
    mc.steps.push(Step {
        label: "解析包结构".into(),
        ok: mc.entries > 0,
        detail: if mc.entries == 0 {
            "包是空的，没有任何条目".to_owned()
        } else {
            format!(
                "VPK v{} · {} 个条目 · {} 个分卷",
                vpk.version, mc.entries, vpk.archives
            )
        },
    });
    if mc.entries == 0 {
        mc.verify_ok = false;
    }

    // 包内文件分类（质检）
    one_progress(3, "解析 VPK 目录树", 35, format!("{} 个条目", mc.entries));
    let classify_n = vpk.entries.len().max(1);
    for (ci, e) in vpk.entries.iter().enumerate() {
        if ci % 256 == 0 {
            one_progress(
                3,
                "分类包内文件",
                35 + (ci * 20 / classify_n) as u8,
                format!("{ci} / {}", vpk.entries.len()),
            );
        }
        if keep_paths {
            mc.paths.push(e.path.clone());
        }
        match classify(&e.path) {
            Kind::Live => mc.live += 1,
            Kind::Meta => mc.meta += 1,
            Kind::Aux => mc.aux += 1,
            Kind::Source => mc.source += 1,
            Kind::Typo => {
                mc.typo += 1;
                if mc.typo_samples.len() < 3 {
                    mc.typo_samples.push(e.path.clone());
                }
            }
            Kind::Foreign => mc.foreign += 1,
        }
    }
    mc.verdict = if mc.live == 0 {
        Verdict::Invalid
    } else if mc.typo > 0 || mc.foreign > 0 {
        Verdict::Warn
    } else {
        Verdict::Good
    };

    // 条目数据 CRC（大包跳过，避免校验一条卡很久）
    if do_crc && mc.entries > 0 {
        const CRC_CAP: u64 = 96 * 1024 * 1024;
        let total: u64 = vpk.entries.iter().map(|e| e.total_len()).sum();
        if total > CRC_CAP {
            mc.steps.push(Step {
                label: "校验条目数据".into(),
                ok: true,
                detail: format!(
                    "包较大（{}），跳过逐条数据校验",
                    crate::theme::fmt_size(total)
                ),
            });
        } else {
            let mut ok_cnt = 0usize;
            let mut bad: Vec<String> = Vec::new();
            let crc_n = vpk.entries.len().max(1);
            for (ci, e) in vpk.entries.iter().enumerate() {
                if ci % 32 == 0 {
                    one_progress(
                        4,
                        "校验条目数据",
                        60 + (ci * 30 / crc_n) as u8,
                        format!("{ci} / {}", vpk.entries.len()),
                    );
                }
                match vpk.read_entry(e) {
                    Ok(data) => {
                        if vpk::crc32(&data) == e.crc {
                            ok_cnt += 1;
                        } else if bad.len() < 3 {
                            bad.push(e.path.clone());
                        }
                    }
                    Err(err) => {
                        if bad.len() < 3 {
                            bad.push(format!("{}（{err}）", e.path));
                        }
                    }
                }
            }
            let all_ok = bad.is_empty() && ok_cnt == mc.entries;
            mc.verify_ok &= all_ok;
            mc.steps.push(Step {
                label: "校验条目数据".into(),
                ok: all_ok,
                detail: if all_ok {
                    format!("{ok_cnt} 个条目 CRC 一致")
                } else {
                    format!("{} 个条目异常：{}", mc.entries - ok_cnt, bad.join("；"))
                },
            });
        }
    }

    // 质检结论并进校验步骤
    let qc_ok = mc.verdict != Verdict::Invalid;
    mc.verify_ok &= qc_ok;
    mc.steps.push(Step {
        label: "质检".into(),
        ok: qc_ok,
        detail: qc_summary(&mc),
    });
    one_progress(5, "质检", 100, qc_summary(&mc));
    mc
}

fn qc_summary(mc: &ModCheck) -> String {
    match mc.verdict {
        Verdict::Invalid => {
            if mc.live == 0 {
                format!(
                    "没有游戏会读取的文件（共 {} 条：说明/工程 {} 条）",
                    mc.entries,
                    mc.aux + mc.source
                )
            } else {
                "包结构异常".to_owned()
            }
        }
        Verdict::Warn => {
            let mut parts = vec![format!("会生效 {} / {} 条", mc.live, mc.entries)];
            if mc.typo > 0 {
                parts.push(format!("{} 个文件目录写错", mc.typo));
            }
            if mc.foreign > 0 {
                parts.push(format!("{} 个文件不在游戏目录里", mc.foreign));
            }
            parts.join(" · ")
        }
        Verdict::Good => format!("会生效 {} / {} 条", mc.live, mc.entries),
    }
}

/// 后台线程入口：对一批 MOD 做指定检查（不可取消、无进度回调；保留给旧调用方）。
pub fn run(
    root: &Path,
    kind: JobKind,
    items: &[(String, String, u64)],
) -> JobOutcome {
    let cancel = std::sync::atomic::AtomicBool::new(false);
    run_with(root, kind, items, &cancel, &std::sync::Mutex::new(AuditProgress::default()))
}

/// 带进度与取消检查的后台线程入口：每扫完一条写一次进度，`cancel` 置位时
/// 等当前这条跑完就停（和主线「当前这条跑完就停」一致）。
pub fn run_with(
    root: &Path,
    kind: JobKind,
    items: &[(String, String, u64)],
    cancel: &std::sync::atomic::AtomicBool,
    progress: &std::sync::Mutex<AuditProgress>,
) -> JobOutcome {
    use std::sync::atomic::Ordering;
    let start = std::time::Instant::now();
    let mut rows = Vec::new();
    let mut failed = Vec::new();
    let mut path_owners: BTreeMap<String, Vec<(String, String)>> = BTreeMap::new();
    let mut total_paths = 0usize;
    let total = items.len();
    if let Ok(mut g) = progress.lock() {
        g.running = true;
        g.total = total;
        g.done = 0;
        g.current.clear();
        g.percent = 0.0;
        g.canceled = false;
    }
    let mut canceled = false;
    let mut done = 0usize;
    for (key, title, size) in items {
        if cancel.load(Ordering::Relaxed) {
            canceled = true;
            break;
        }
        if let Ok(mut g) = progress.lock() {
            g.current = title.clone();
            g.done = done;
            g.percent = if total > 0 { done as f32 / total as f32 * 100.0 } else { 0.0 };
        }
        let mc = inspect(root, key, title, *size, kind == JobKind::Verify, kind == JobKind::Conflict);
        if !mc.parse_ok && kind != JobKind::Verify {
            failed.push(title.clone());
        }
        done += 1;
        if kind == JobKind::Conflict {
            for p in &mc.paths {
                let owners = path_owners.entry(p.clone()).or_insert_with(Vec::new);
                owners.push((key.clone(), title.clone()));
            }
            total_paths += mc.paths.len();
        } else {
            rows.push(mc);
        }
        if let Ok(mut g) = progress.lock() {
            g.done = done;
            g.percent = if total > 0 { done as f32 / total as f32 * 100.0 } else { 100.0 };
        }
    }
    if let Ok(mut g) = progress.lock() {
        g.running = false;
        g.done = done;
        g.current.clear();
        g.percent = if total > 0 { done as f32 / total as f32 * 100.0 } else { 100.0 };
        g.canceled = canceled;
    }
    let conflicts: Vec<ConflictGroup> = path_owners
        .into_iter()
        .filter(|(_, owners)| owners.len() > 1)
        .map(|(path, owners)| ConflictGroup { path, owners })
        .collect();
    JobOutcome {
        kind,
        rows,
        conflicts,
        scanned: done,
        failed,
        total_paths,
        elapsed_ms: start.elapsed().as_millis() as u64,
        canceled,
    }
}
