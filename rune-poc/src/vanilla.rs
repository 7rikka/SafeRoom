//! 原版（官方）路径索引：对应原版 `src-tauri/src/vanilla.rs` 的精简版。
//!
//! - 官方 VPK：left4dead2 / left4dead2_dlc1..3 / update 各自的 pak01_dir.vpk 目录树
//! - 散装文件：各内容根下引擎会读的目录（sound / materials / models / scripts ...）
//!   以及内容根直属文件（lights.rad / maplist.txt / gameinfo.txt）与 cfg / reslists

use std::collections::HashMap;
use std::path::Path;

pub const PAKS: &[&str] = &[
    "left4dead2",
    "left4dead2_dlc1",
    "left4dead2_dlc2",
    "left4dead2_dlc3",
    "update",
];

const LOOSE_DIRS: &[&str] = &[
    "sound",
    "materials",
    "models",
    "scripts",
    "resource",
    "particles",
    "maps",
    "missions",
    "modes",
    "media",
    "scenes",
    "expressions",
];

const ROOT_EXTRA_DIRS: &[&str] = &["cfg", "reslists"];
const MAX_DEPTH: usize = 12;

#[derive(Clone)]
pub struct Src {
    pub kind: &'static str,
    pub label: String,
    pub path: String,
    pub effective: bool,
}

pub struct Entry {
    pub path: String,
    pub sources: Vec<Src>,
}

pub struct Index {
    pub entries: Vec<Entry>,
    pub count: usize,
    pub multi_paths: usize,
    pub vpk_paths: usize,
    pub loose_paths: usize,
    pub vpk_sources: usize,
    pub loose_sources: usize,
    pub game_dir: String,
}

fn push_source(map: &mut HashMap<String, Vec<(u16, Src)>>, key: String, rank: u16, src: Src) {
    let list = map.entry(key).or_default();
    if list.iter().any(|(_, s)| s.kind == src.kind && s.path == src.path) {
        return;
    }
    list.push((rank, src));
}

fn walk(
    dir: &Path,
    prefix: &str,
    label: &str,
    rank: u16,
    map: &mut HashMap<String, Vec<(u16, Src)>>,
    depth: usize,
) {
    if depth > MAX_DEPTH {
        return;
    }
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        let p = e.path();
        let Ok(ft) = e.file_type() else { continue };
        if ft.is_dir() {
            walk(
                &p,
                &format!("{prefix}{name}/"),
                label,
                rank,
                map,
                depth + 1,
            );
        } else if ft.is_file() {
            let key = format!("{prefix}{}", name.to_lowercase());
            push_source(
                map,
                key,
                rank,
                Src {
                    kind: "loose",
                    label: label.to_owned(),
                    path: p.to_string_lossy().into_owned(),
                    effective: false,
                },
            );
        }
    }
}

fn walk_root_files(dir: &Path, label: &str, rank: u16, map: &mut HashMap<String, Vec<(u16, Src)>>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for e in rd.flatten() {
        let Ok(ft) = e.file_type() else { continue };
        if !ft.is_file() {
            continue;
        }
        let name = e.file_name().to_string_lossy().to_string();
        if name.to_lowercase().ends_with(".vpk") {
            continue;
        }
        push_source(
            map,
            name.to_lowercase(),
            rank,
            Src {
                kind: "loose",
                label: label.to_owned(),
                path: e.path().to_string_lossy().into_owned(),
                effective: false,
            },
        );
    }
}

pub fn load(game_dir: Option<&str>) -> Index {
    let empty = Index {
        entries: Vec::new(),
        count: 0,
        multi_paths: 0,
        vpk_paths: 0,
        loose_paths: 0,
        vpk_sources: 0,
        loose_sources: 0,
        game_dir: game_dir.unwrap_or("").to_owned(),
    };
    let Some(dir) = game_dir else {
        return empty;
    };
    let root = Path::new(dir);
    if !root.exists() {
        return empty;
    }
    let mut map: HashMap<String, Vec<(u16, Src)>> = HashMap::new();

    // ① 官方 pak 目录树
    for (idx, name) in PAKS.iter().enumerate() {
        let pak = root.join(name).join("pak01_dir.vpk");
        let Ok(vpk) = crate::vpk::parse(&pak) else {
            continue;
        };
        let label = format!("pak01 · {name}");
        let sp = pak.to_string_lossy().into_owned();
        let rank = (idx as u16) * 2;
        for entry in &vpk.entries {
            push_source(
                &mut map,
                entry.path.to_lowercase(),
                rank,
                Src {
                    kind: "vpk",
                    label: label.clone(),
                    path: sp.clone(),
                    effective: false,
                },
            );
        }
    }

    // ② 散装文件：同根内散装 > pak；不同根之间序号大的优先
    for (idx, name) in PAKS.iter().enumerate() {
        let base = root.join(name);
        let mut roots = vec![base.clone()];
        if *name != "left4dead2" {
            roots.push(base.join("left4dead2"));
        }
        for dir_root in roots {
            let rank = (idx as u16) * 2 + 1;
            for sub in LOOSE_DIRS {
                let label = if *name == "left4dead2" {
                    format!("散装 · {sub}")
                } else {
                    format!("散装 · {name} · {sub}")
                };
                walk(&dir_root.join(sub), &format!("{sub}/"), &label, rank, &mut map, 0);
            }
            let root_label = if *name == "left4dead2" {
                "散装 · 根".to_owned()
            } else {
                format!("散装 · {name} · 根")
            };
            walk_root_files(&dir_root, &root_label, rank, &mut map);
            for extra in ROOT_EXTRA_DIRS {
                let label = if *name == "left4dead2" {
                    format!("散装 · {extra}")
                } else {
                    format!("散装 · {name} · {extra}")
                };
                walk(
                    &dir_root.join(extra),
                    &format!("{extra}/"),
                    &label,
                    rank,
                    &mut map,
                    0,
                );
            }
        }
    }

    let mut entries = Vec::with_capacity(map.len());
    let mut multi_paths = 0usize;
    let mut vpk_paths = 0usize;
    let mut loose_paths = 0usize;
    let mut vpk_sources = 0usize;
    let mut loose_sources = 0usize;
    for (path, mut sources) in map {
        // 优先级高的排前面：rank 大的优先，同 rank 按路径字典序
        sources.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.path.cmp(&b.1.path)));
        let mut winner = true;
        let mut srcs = Vec::with_capacity(sources.len());
        for (_, mut s) in sources {
            if s.kind == "vpk" {
                vpk_sources += 1;
            } else {
                loose_sources += 1;
            }
            if winner {
                s.effective = true;
                winner = false;
            }
            srcs.push(s);
        }
        if srcs.len() > 1 {
            multi_paths += 1;
        }
        if srcs.iter().any(|s| s.kind == "vpk") {
            vpk_paths += 1;
        }
        if srcs.iter().any(|s| s.kind == "loose") {
            loose_paths += 1;
        }
        entries.push(Entry { path, sources: srcs });
    }
    entries.sort_by(|a, b| a.path.cmp(&b.path));
    Index {
        count: entries.len(),
        entries,
        multi_paths,
        vpk_paths,
        loose_paths,
        vpk_sources,
        loose_sources,
        game_dir: dir.to_owned(),
    }
}

// ---------------------------------------------------------------------------
// 全局原版索引（武器 / 物品档案解析官方脚本与音效时用）
// ---------------------------------------------------------------------------

static GAME_DIR: std::sync::OnceLock<std::sync::RwLock<Option<String>>> = std::sync::OnceLock::new();
static ACTIVE: std::sync::OnceLock<Index> = std::sync::OnceLock::new();

fn dir_cell() -> &'static std::sync::RwLock<Option<String>> {
    GAME_DIR.get_or_init(|| std::sync::RwLock::new(None))
}

/// 记录游戏目录（很轻，只存字符串）；真正的原版索引在首次 [`get`] 时按需构建。
pub fn init(game_dir: Option<&str>) {
    if let Ok(mut g) = dir_cell().write() {
        *g = game_dir.map(str::to_owned);
    }
}

/// 全局原版索引（按需加载一次，之后进程内复用）。
pub fn get() -> &'static Index {
    ACTIVE.get_or_init(|| {
        let dir = dir_cell().read().ok().and_then(|g| g.clone());
        load(dir.as_deref())
    })
}

impl Index {
    /// 查一条路径（归一化后）在原版里有哪些来源。
    pub fn entry_of(&self, path: &str) -> Option<&Entry> {
        let key = crate::qc::normalize(path);
        self.entries
            .binary_search_by(|e| e.path.as_str().cmp(key.as_str()))
            .ok()
            .map(|i| &self.entries[i])
    }
}
