//! 原版（官方）路径索引：判断一个 MOD 里的文件是不是「顶掉」了原版同名文件。
//!
//! 判据只有一条：**这条路径原版就有**。来源有两处，都要算：
//!
//! - **官方 VPK**：`left4dead2`、`left4dead2_dlc1..3`、`update` 各自的
//!   `pak01_dir.vpk`。只读目录树、不解包，五份加起来约 38000 条路径，几十毫秒。
//! - **散装文件**：`left4dead2/{sound,materials,models,scripts,…}` 下真实存在的文件。
//!   原版武士刀的 `sound/weapons/katana/*.wav` 就躺在散装目录里（VPK 里没有），
//!   只在 VPK 里找会漏掉「换音效」这一类最常见的覆盖。内容根直属的零散文件
//!   （`lights.rad`、`maplist.txt`、`gameinfo.txt`）与 `cfg/`、`reslists/` 也算。
//!
//! 顺带把原版音效脚本里的 `"wave"` 引用收进来：判冗余要用——MOD 换的同名音效，
//! 引用方还留在原版 `scripts/game_sounds_*.txt` 里，只看 MOD 包内会把它误判成没人用。
//!
//! 启动时读一次，结果放进程级缓存。读不到游戏目录（没装 / 路径变了）就退回空索引，
//! 行为退回「不标覆盖」，不会误报。换游戏目录要重启才生效——这里用 `OnceLock`
//! 只认第一次，和 `cdn_ip` / `netstat` 那几个缓存同一个取舍。

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use serde::Serialize;

use crate::qc_engine::vpk::VpkArchive;

static VANILLA: OnceLock<Vanilla> = OnceLock::new();

/// 官方 pak 的位置与标签。标签直接显示在界面上，写短一点。
///
/// 顺序就是加载顺序：后面的会盖住前面的，所以同一条路径以最后命中的为准
/// （`update` 是补丁包，真实文件也确实以它为准）。
pub(crate) const PAKS: &[&str] = &["left4dead2", "left4dead2_dlc1", "left4dead2_dlc2", "left4dead2_dlc3", "update"];

/// 散装资源目录：这些顶层目录游戏会去读，里面的文件等同原版内容。
///
/// 只列引擎的搜索路径，`addons/`、`bin/`、`cfg/` 之外的杂项目录不碰。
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

/// 走散装目录的最大深度：正常资源最多七八层，防符号链接成环。
const MAX_DEPTH: usize = 12;

/// 内容根下、[`LOOSE_DIRS`] 之外还有两个引擎会读的小目录。
///
/// `cfg/`（`autoexec.cfg` / `listenserver.cfg`）和 `reslists/`（`engine.lst`）都在
/// 内容根直属位置，原来一个都没索引，MOD 换同名文件时不会被标成「覆盖原版」。
const ROOT_EXTRA_DIRS: &[&str] = &["cfg", "reslists"];

/// 一条原版路径的某个来源。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VanillaSource {
    /// `vpk` = 官方 pak 目录树里的条目；`loose` = 游戏目录里真实存在的散装文件
    pub kind: &'static str,
    /// 所在内容根（`left4dead2` / `left4dead2_dlc1` / `update` …）
    pub root: &'static str,
    /// 界面标签：`pak01 · update` / `散装 · update · sound`
    pub label: String,
    /// 来源文件的实际路径：pak 是 `pak01_dir.vpk` 的完整路径，散装是文件本身的完整路径
    pub path: String,
    /// VPK 目录树里记录的 CRC32（只覆盖数据段，不含 preload）；散装来源不填，为 0。
    /// 质检用它判「MOD 里某个文件是不是原版文件的备份」，不用解包读内容。
    #[serde(default)]
    pub crc: u32,
    /// 多个来源同时命中时，只有优先级最高的这一条是正在生效的
    pub effective: bool,
    /// 排序权重（内容根序号越大越优先，同根内散装 > pak）；不序列化给前端
    #[serde(skip)]
    rank: (u8, u8),
}

/// 一条原版路径及其全部来源（按优先级从高到低排列，第一条 `effective` 为真）。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VanillaEntry {
    pub path: String,
    pub sources: Vec<VanillaSource>,
}

/// 工具箱「原版路径」页的一页结果（过滤 / 排序 / 分页都在后端做，
/// 8 万条路径不需要整包塞给前端）。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VanillaPage {
    /// 配置的游戏目录（没配 / 没定位到就是 null）
    pub game_dir: Option<String>,
    /// 索引到的路径总数
    pub total_paths: usize,
    /// 有多于一个来源的路径数（相互覆盖）
    pub multi_paths: usize,
    /// 含 VPK 来源 / 含散装来源的路径数
    pub vpk_paths: usize,
    pub loose_paths: usize,
    /// 来源条目总数：VPK 条目数 / 散装文件数
    pub vpk_sources: usize,
    pub loose_sources: usize,
    /// 当前搜索 / 筛选命中的路径数
    pub total_matched: usize,
    pub page: usize,
    pub page_size: usize,
    pub entries: Vec<VanillaEntry>,
}

#[derive(Debug, Default)]
pub struct Vanilla {
    /// 规范化路径 → 正在生效的来源标签（`pak01 · update` / `散装 · sound`）
    paths: HashMap<String, String>,
    /// 全部路径与它们的全部来源，按路径字典序排好
    entries: Vec<VanillaEntry>,
    /// 原版脚本点名的资源路径 → 写着它的脚本路径。
    ///
    /// 两类来源：音效脚本的 `"wave"`（换皮音效靠它才不会被判成没人用），
    /// 近战脚本的 `"sprite_active"`（HUD 图标，引擎按名字去 `materials/vgui/hud/` 找）。
    refs: HashMap<String, String>,
    /// 资源路径 → 引用过它的**全部**脚本（去重）。
    ///
    /// `refs` 只留第一条给质检用；工具箱「人物资源」要按引用脚本分类，所以
    /// 同一条语音被 `game_sounds_coach.txt`、`game_sounds_melee_vo.txt` 等多个
    /// 脚本引用时，这里都得记下来。
    refs_all: HashMap<String, Vec<String>>,
    /// 索引到的路径数（日志 / 调试用）
    pub count: usize,
    pub game_dir: Option<String>,
    pub multi_paths: usize,
    pub vpk_paths: usize,
    pub loose_paths: usize,
    pub vpk_sources: usize,
    pub loose_sources: usize,
}

/// 应用启动时调一次；重复调用以第一次为准。
pub fn init(game_dir: Option<&str>) {
    let _ = VANILLA.set(load(game_dir));
}

pub fn get() -> &'static Vanilla {
    VANILLA.get_or_init(Vanilla::default)
}

/// 这条路径原版有没有？有就返回正在生效的来源标签。
pub fn source_of(path: &str) -> Option<&'static str> {
    get()
        .paths
        .get(&crate::qc_engine::qc::normalize(path))
        .map(String::as_str)
}

/// 原版脚本点名过的资源路径（音效 + HUD 图标），判冗余时用。
pub fn script_refs() -> &'static HashMap<String, String> {
    &get().refs
}

static VMT_REFS: OnceLock<HashMap<String, String>> = OnceLock::new();

/// 原版 VMT 点名的材质 / 贴图（目标路径 → 原版 VMT 路径）。
///
/// 有的 MOD 只是给原版材质补一张原版包里缺失的贴图：原版
/// `materials/texturehub/destruction/destruct_stonetiles1_spi.vmt` 的 `$bumpmap`
/// 写着 `destruct_stonetiles1_norm_spi`，原版并没有这张 vtf，MOD 补上了它。
/// 引用方在原版 pak 里，只看 MOD 包内会把这张贴图误判成冗余。
///
/// 首次用到时扫一遍官方 pak 的全部 VMT，之后走进程级缓存。
pub fn vmt_refs() -> &'static HashMap<String, String> {
    VMT_REFS.get_or_init(build_vmt_refs)
}

fn build_vmt_refs() -> HashMap<String, String> {
    let mut out: HashMap<String, String> = HashMap::new();
    let Some(dir) = get().game_dir.as_deref() else {
        return out;
    };
    let root = PathBuf::from(dir);
    for name in PAKS {
        let pak = root.join(name).join("pak01_dir.vpk");
        let Ok(vpk) = VpkArchive::open(&pak) else {
            continue;
        };
        for entry in &vpk.entries {
            let key = entry.path.replace('\\', "/").to_ascii_lowercase();
            if !key.starts_with("materials/") || !key.ends_with(".vmt") {
                continue;
            }
            if entry.preload.len() + entry.length as usize > 256 * 1024 {
                continue;
            }
            let Ok(data) = vpk.read_entry(entry) else {
                continue;
            };
            for raw in crate::qc_engine::ref_graph::vmt_textures(&data) {
                let target = if raw.starts_with("materials/") {
                    raw.clone()
                } else {
                    format!("materials/{raw}")
                };
                let target = if target.ends_with(".vtf") || target.ends_with(".vmt") {
                    target
                } else {
                    format!("{target}.vtf")
                };
                let target = crate::qc_engine::qc::normalize(&target);
                if !target.is_empty() {
                    out.entry(target).or_insert_with(|| entry.path.clone());
                }
            }
        }
    }
    out
}

/// 资源路径 → 引用它的全部脚本路径（工具箱「人物资源」按引用脚本分类用）。
pub fn script_refs_all() -> &'static HashMap<String, Vec<String>> {
    &get().refs_all
}

/// 全部原版路径条目（按路径字典序，每条带全部来源与生效标记）。
///
/// 工具箱「人物资源」页按人物归档官方资源时直接复用这份索引，不再单独扫盘。
pub fn entries() -> &'static [VanillaEntry] {
    &get().entries
}

/// 按规范化路径查一条原版记录（`entries` 已按路径排序，二分即可）。
///
/// 质检的「备份」判定要用：MOD 里 `xxx_original.txt` 去掉后缀后，
/// 到这里查原版路径的 CRC32 与来源。
impl Vanilla {
    /// 同一内容根下查一条原版记录（测试里可以直接对 `load()` 的结果调用）。
    pub(crate) fn entry_of(&self, path: &str) -> Option<&VanillaEntry> {
        let key = crate::qc_engine::qc::normalize(path);
        self.entries
            .binary_search_by(|e| e.path.as_str().cmp(key.as_str()))
            .ok()
            .map(|i| &self.entries[i])
    }
}

/// 工具箱「游戏路径」页的查询入口：关键字 / 双筛选 / 排序 / 分页。
///
/// 覆盖情况和生效来源是两组独立条件，可以同时命中：
/// - `coverage`：`all`（默认）/ `multi`（多来源相互覆盖）/ `single`（只有一个来源）
/// - `source`：`all`（默认）/ `vpk`（生效来源是 VPK）/ `loose`（生效来源是散装）
/// - `sort`：`path`（默认，路径 A→Z）/ `sources`（来源数从多到少）
pub fn query(
    query: &str,
    coverage: &str,
    source: &str,
    sort: &str,
    page: usize,
    page_size: usize,
) -> VanillaPage {
    let v = get();
    let needle = query.trim().replace('\\', "/").to_ascii_lowercase();
    let coverage = coverage.trim();
    let source = source.trim();
    let sort = sort.trim();
    let page_size = page_size.clamp(10, 500);

    let mut matched: Vec<&VanillaEntry> = v
        .entries
        .iter()
        .filter(|e| {
            if !needle.is_empty() && !e.path.contains(&needle) {
                return false;
            }
            let coverage_ok = match coverage {
                "multi" => e.sources.len() > 1,
                "single" => e.sources.len() == 1,
                _ => true,
            };
            if !coverage_ok {
                return false;
            }
            match source {
                "vpk" => e.sources.first().is_some_and(|s| s.kind == "vpk"),
                "loose" => e.sources.first().is_some_and(|s| s.kind == "loose"),
                _ => true,
            }
        })
        .collect();

    if sort == "sources" {
        matched.sort_by(|a, b| {
            b.sources
                .len()
                .cmp(&a.sources.len())
                .then_with(|| a.path.cmp(&b.path))
        });
    }

    let total_matched = matched.len();
    let pages = total_matched.div_ceil(page_size).max(1);
    let page = page.clamp(1, pages);
    let start = (page - 1) * page_size;
    let entries = matched
        .into_iter()
        .skip(start)
        .take(page_size)
        .cloned()
        .collect();

    VanillaPage {
        game_dir: v.game_dir.clone(),
        total_paths: v.count,
        multi_paths: v.multi_paths,
        vpk_paths: v.vpk_paths,
        loose_paths: v.loose_paths,
        vpk_sources: v.vpk_sources,
        loose_sources: v.loose_sources,
        total_matched,
        page,
        page_size,
        entries,
    }
}

pub(crate) fn load(game_dir: Option<&str>) -> Vanilla {
    let Some(dir) = game_dir else {
        return Vanilla::default();
    };
    let root = PathBuf::from(dir);
    let mut map: HashMap<String, Vec<VanillaSource>> = HashMap::new();
    let mut refs: HashMap<String, String> = HashMap::new();
    let mut refs_all: HashMap<String, Vec<String>> = HashMap::new();

    // ① 官方 pak：只要目录树，不解包
    for (idx, name) in PAKS.iter().enumerate() {
        let root_name = *name;
        let pak = root.join(root_name).join("pak01_dir.vpk");
        let Ok(vpk) = VpkArchive::open(&pak) else {
            continue;
        };
        let label = format!("pak01 · {root_name}");
        let source_path = pak.to_string_lossy().into_owned();
        for entry in &vpk.entries {
            let key = crate::qc_engine::qc::normalize(&entry.path);
            push_source(
                &mut map,
                key,
                VanillaSource {
                    kind: "vpk",
                    root: root_name,
                    label: label.clone(),
                    path: source_path.clone(),
                    crc: entry.crc,
                    effective: false,
                    rank: (idx as u8, 0),
                },
            );
        }
        // 脚本点名过的资源：`"wave"`（音效）+ `"sprite_active"`（近战 HUD 图标）
        for entry in &vpk.entries {
            let key = entry.path.to_ascii_lowercase();
            if !key.starts_with("scripts/") || !key.ends_with(".txt") {
                continue;
            }
            // game_sounds_weapons.txt 才 56KB；设个上限避免手改坏文件把索引拖住
            if entry.preload.len() + entry.length as usize > 2 * 1024 * 1024 {
                continue;
            }
            let Ok(data) = vpk.read_entry(entry) else {
                continue;
            };
            let targets = soundscript_waves(&data)
                .into_iter()
                .chain(melee_sprites(&data));
            for target in targets {
                refs.entry(target.clone()).or_insert_with(|| entry.path.clone());
                let list = refs_all.entry(target).or_default();
                if !list.iter().any(|s| s == &entry.path) {
                    list.push(entry.path.clone());
                }
            }
        }
    }

    // ② 散装文件：同一内容根内散装优先于 pak，不同内容根之间按 PAKS 顺序后面的优先
    //
    // `left4dead2/` 是基础内容根；DLC 和 update 是另几个内容根，里面的散装资源
    // 有两种放法：`left4dead2_dlc1/left4dead2/sound/…`（整棵覆盖）和
    // `update/sound/…`。只扫 `left4dead2/` 会把它们全漏掉，判「覆盖原版」时就
    // 少一大片——update 换过的音效、DLC 补的贴图本来都算原版文件。
    for (idx, name) in PAKS.iter().enumerate() {
        let root_name = *name;
        let base = root.join(root_name);
        let mut roots = vec![base.clone()];
        // 基础目录本身就是 `left4dead2`，再拼一层就是自己
        if root_name != "left4dead2" {
            roots.push(base.join("left4dead2"));
        }
        for dir_root in roots {
            for sub in LOOSE_DIRS {
                let label = if root_name == "left4dead2" {
                    format!("散装 · {sub}")
                } else {
                    format!("散装 · {root_name} · {sub}")
                };
                walk(
                    &dir_root.join(sub),
                    &format!("{sub}/"),
                    &label,
                    root_name,
                    idx as u8,
                    &mut map,
                    0,
                );
            }
            // 内容根直属文件（`lights.rad`、`maplist.txt`、`gameinfo.txt`）——
            // 它们不在任何 LOOSE_DIRS 里，漏了「覆盖原版」就会少数。
            // 只取直属文件，不递归：同一层还有 `addons/`，把玩家装的 MOD 索引成
            // 「原版」会把覆盖判定彻底搞反。
            let root_label = if root_name == "left4dead2" {
                "散装 · 根".to_string()
            } else {
                format!("散装 · {root_name} · 根")
            };
            walk_root_files(&dir_root, &root_label, root_name, idx as u8, &mut map);
            for extra in ROOT_EXTRA_DIRS {
                let label = if root_name == "left4dead2" {
                    format!("散装 · {extra}")
                } else {
                    format!("散装 · {root_name} · {extra}")
                };
                walk(
                    &dir_root.join(extra),
                    &format!("{extra}/"),
                    &label,
                    root_name,
                    idx as u8,
                    &mut map,
                    0,
                );
            }
        }
    }

    let mut v = finalize(map, refs, game_dir);
    v.refs_all = refs_all;
    v
}

/// 同一条路径、同一种来源只记一次（DLC 内容根两种散装布局可能指向同一个文件）
fn push_source(map: &mut HashMap<String, Vec<VanillaSource>>, key: String, src: VanillaSource) {
    let list = map.entry(key).or_default();
    if list
        .iter()
        .any(|s| s.kind == src.kind && s.root == src.root && s.path == src.path)
    {
        return;
    }
    list.push(src);
}

fn finalize(
    map: HashMap<String, Vec<VanillaSource>>,
    refs: HashMap<String, String>,
    game_dir: Option<&str>,
) -> Vanilla {
    let mut entries: Vec<VanillaEntry> = Vec::with_capacity(map.len());
    let mut paths: HashMap<String, String> = HashMap::with_capacity(map.len());
    let mut multi_paths = 0usize;
    let mut vpk_paths = 0usize;
    let mut loose_paths = 0usize;
    let mut vpk_sources = 0usize;
    let mut loose_sources = 0usize;

    for (path, mut sources) in map {
        // 优先级高的排前面：内容根序号大的优先，同根内散装（1）> pak（0）
        sources.sort_by(|a, b| b.rank.cmp(&a.rank).then_with(|| a.path.cmp(&b.path)));
        let mut winner = true;
        for src in &mut sources {
            if src.kind == "vpk" {
                vpk_sources += 1;
            } else {
                loose_sources += 1;
            }
            if winner {
                src.effective = true;
                winner = false;
                paths.insert(path.clone(), src.label.clone());
            }
        }
        if sources.len() > 1 {
            multi_paths += 1;
        }
        if sources.iter().any(|s| s.kind == "vpk") {
            vpk_paths += 1;
        }
        if sources.iter().any(|s| s.kind == "loose") {
            loose_paths += 1;
        }
        entries.push(VanillaEntry { path, sources });
    }
    entries.sort_by(|a, b| a.path.cmp(&b.path));

    Vanilla {
        count: entries.len(),
        entries,
        paths,
        refs,
        refs_all: HashMap::new(),
        game_dir: game_dir.map(str::to_string),
        multi_paths,
        vpk_paths,
        loose_paths,
        vpk_sources,
        loose_sources,
    }
}

/// 只索引内容根**直属**的文件，不递归（`addons/` 就在同一层，见调用处）。
///
/// `.vpk` 要跳过：`update/pak01_002.vpk` 这类是官方的**搜索路径归档**，不是
/// 可覆盖的内容文件；不跳的话，包里带一个同名 `pak01_002.vpk` 就会被标成
/// 「覆盖原版」（其实引擎根本不把它当同名文件读）。
fn walk_root_files(
    dir: &Path,
    label: &str,
    root: &'static str,
    root_idx: u8,
    out: &mut HashMap<String, Vec<VanillaSource>>,
) {
    let Ok(read) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in read.flatten() {
        if !entry.file_type().is_ok_and(|k| k.is_file()) {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
        if name.ends_with(".vpk") {
            continue;
        }
        push_source(
            out,
            name,
            VanillaSource {
                kind: "loose",
                root,
                label: label.to_string(),
                path: entry.path().to_string_lossy().into_owned(),
                crc: 0,
                effective: false,
                rank: (root_idx, 1),
            },
        );
    }
}

fn walk(
    dir: &Path,
    prefix: &str,
    label: &str,
    root: &'static str,
    root_idx: u8,
    out: &mut HashMap<String, Vec<VanillaSource>>,
    depth: usize,
) {
    if depth > MAX_DEPTH {
        return;
    }
    let Ok(read) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in read.flatten() {
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
        if kind.is_dir() {
            walk(
                &entry.path(),
                &format!("{prefix}{name}/"),
                label,
                root,
                root_idx,
                out,
                depth + 1,
            );
        } else if kind.is_file() {
            push_source(
                out,
                format!("{prefix}{name}"),
                VanillaSource {
                    kind: "loose",
                    root,
                    label: label.to_string(),
                    path: entry.path().to_string_lossy().into_owned(),
                    crc: 0,
                    effective: false,
                    rank: (root_idx, 1),
                },
            );
        }
    }
}

/// 从 soundscript 文本里抠出 `"wave" ">weapons/foo/bar.wav"` 这样的值。
///
/// Source 的音效路径相对 `sound/` 目录，且可能带 `>`（流式）、`)`（不延迟）
/// 等前缀；这些前缀不是文件名的一部分，必须先剥掉。
pub(crate) fn soundscript_waves(data: &[u8]) -> Vec<String> {
    let text = String::from_utf8_lossy(data);
    let lower = text.to_ascii_lowercase();
    let mut out = Vec::new();
    let mut from = 0usize;

    while let Some(pos) = lower[from..].find("\"wave\"") {
        let after_key = from + pos + "\"wave\"".len();
        let Some(q1) = text[after_key..].find('"') else { break };
        let value_start = after_key + q1 + 1;
        let Some(q2) = text[value_start..].find('"') else { break };
        let raw = &text[value_start..value_start + q2];

        // SoundScript 的 `"wave"` 值可以带前缀控制符：`@#`（2D/立体声）、`^`、`(`、
        // `)`、`>`、`*` 等，而且会组合、顺序不固定（`(@#`、`@#(`、`^)`）。
        // 它们不是路径的一部分，统一剥掉开头所有非路径字符。
        let value = raw
            .trim()
            .trim_start_matches(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '/'));
        // 同脚本侧：`weapons\\katana\\x.wav`（双反斜杠）也要折成正常的相对路径
        let value = crate::qc_engine::qc::normalize(value);
        if value.ends_with(".wav") || value.ends_with(".mp3") || value.ends_with(".ogg") {
            let full = if value.starts_with("sound/") {
                value
            } else {
                format!("sound/{value}")
            };
            out.push(full);
        }

        from = value_start + q2 + 1;
    }
    out
}

/// 从近战武器脚本里抠出 HUD 图标名：`"sprite_active" "icon_katana"`。
///
/// 脚本只写名字，引擎自己去 `materials/vgui/hud/<名字>.vmt` 找——所以这里直接
/// 补成材质路径。名字里已经带目录的（少见）按原样处理。
pub(crate) fn melee_sprites(data: &[u8]) -> Vec<String> {
    const KEYS: &[&str] = &["sprite_active", "sprite_inactive", "sprite"];
    let text = String::from_utf8_lossy(data);
    let lower = text.to_ascii_lowercase();
    let mut out = Vec::new();
    for key in KEYS {
        let mut from = 0usize;
        while let Some(pos) = lower[from..].find(key) {
            let at = from + pos + key.len();
            from = at;
            // `sprite` 是 `sprite_active` 的前缀，靠这个跳过，避免同一个值记两遍
            if lower
                .as_bytes()
                .get(at)
                .is_some_and(|b| b.is_ascii_alphanumeric() || *b == b'_')
            {
                continue;
            }
            // 键自己带引号（`"sprite_active" "icon_katana"`）：先把键的右引号吃掉，
            // 否则下面找到的第一个引号就是它，取到的是一个空格
            let mut rest = at;
            if text.as_bytes().get(rest) == Some(&b'"') {
                rest += 1;
            }
            let Some(q1) = text[rest..].find('"') else { break };
            let start = rest + q1 + 1;
            let Some(q2) = text[start..].find('"') else { break };
            from = start + q2 + 1;
            let mut name = crate::qc_engine::qc::normalize(text[start..start + q2].trim());
            // TextureData 块写法：`"sprite_active" { "file" "vgui/hud/icon_x" }`。
            // 这里先碰到的是 `file` 这个键名，真正的图标值在块里下一段引号字符串；
            // 跳过键名取到值，别把 `file` 本身当成图标名拼出 `materials/vgui/hud/file.vmt`。
            if name.eq_ignore_ascii_case("file") {
                let Some(q3) = text[from..].find('"') else { continue };
                let s2 = from + q3 + 1;
                let Some(q4) = text[s2..].find('"') else { continue };
                from = s2 + q4 + 1;
                name = crate::qc_engine::qc::normalize(text[s2..s2 + q4].trim());
            }
            if name.is_empty() || name.starts_with('-') {
                continue;
            }
            let path = if name.starts_with("materials/") {
                name
            } else if name.contains('/') {
                format!("materials/{name}")
            } else {
                format!("materials/vgui/hud/{name}.vmt")
            };
            let path = if path.ends_with(".vmt") {
                path
            } else {
                format!("{path}.vmt")
            };
            out.push(path);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 优先级：内容根序号大的优先（update > dlc3），同一内容根内散装 > pak。
    /// 两个来源同时存在时要保留全部来源，只把最高的那条标成生效。
    #[test]
    fn effective_source_follows_search_path_priority() {
        let mut map: HashMap<String, Vec<VanillaSource>> = HashMap::new();
        push_source(
            &mut map,
            "sound/x.wav".into(),
            VanillaSource {
                kind: "loose",
                root: "left4dead2_dlc3",
                label: "散装 · left4dead2_dlc3 · sound".into(),
                path: "D:\\game\\left4dead2_dlc3\\sound\\x.wav".into(),
                crc: 0,
                effective: false,
                rank: (3, 1),
            },
        );
        push_source(
            &mut map,
            "sound/x.wav".into(),
            VanillaSource {
                kind: "vpk",
                root: "update",
                label: "pak01 · update".into(),
                path: "D:\\game\\update\\pak01_dir.vpk".into(),
                crc: 0x1234_5678,
                effective: false,
                rank: (4, 0),
            },
        );
        let v = finalize(map, HashMap::new(), Some("D:\\game"));
        let e = &v.entries[0];
        assert_eq!(e.sources.len(), 2);
        assert_eq!(e.sources[0].label, "pak01 · update");
        assert!(e.sources[0].effective, "update 的 pak 优先级高于 dlc3 的散装");
        assert!(!e.sources[1].effective);
        assert_eq!(
            v.paths.get("sound/x.wav").map(String::as_str),
            Some("pak01 · update")
        );
        assert_eq!(v.multi_paths, 1);
        assert_eq!(v.vpk_sources, 1);
        assert_eq!(v.loose_sources, 1);

        // 同一个内容根里散装盖过 pak
        let mut map: HashMap<String, Vec<VanillaSource>> = HashMap::new();
        for (kind, rank) in [("vpk", (1, 0)), ("loose", (1, 1))] {
            push_source(
                &mut map,
                "resource/a.txt".into(),
                VanillaSource {
                    kind,
                    root: "left4dead2",
                    label: format!("{kind} · left4dead2"),
                    path: format!("D:\\game\\left4dead2\\{kind}"),
                    crc: 0,
                    effective: false,
                    rank,
                },
            );
        }
        let v = finalize(map, HashMap::new(), None);
        assert_eq!(v.entries[0].sources[0].kind, "loose");
        assert!(v.entries[0].sources[0].effective);
        assert!(!v.entries[0].sources[1].effective);
    }

    #[test]
    fn melee_sprite_resolves_to_hud_material() {
        // 近战脚本只写图标名字（`scripts/melee/katana.txt`：sprite_active "icon_katana"），
        // 引擎按名字去 materials/vgui/hud/ 找。认不出来就会把 HUD 图标当成没人用的文件。
        let data = br#"
        MeleeWeaponData
        {
            "viewmodel"     "models/weapons/melee/v_katana.mdl"
            "sprite_active" "icon_katana"
            "sprite_inactive" "icon_katana_off"
        }
        "#;
        let got = melee_sprites(data);
        assert!(got.contains(&"materials/vgui/hud/icon_katana.vmt".to_string()), "{got:?}");
        assert!(got.contains(&"materials/vgui/hud/icon_katana_off.vmt".to_string()), "{got:?}");
    }

    #[test]
    fn melee_texture_data_file_key_is_not_a_sprite_name() {
        // TextureData 写法：`"sprite_active" { "file" "vgui/hud/icon_x" }`。
        // 旧版把块里的 `file` 键名当成图标名，拼出 materials/vgui/hud/file.vmt 假缺失。
        let data = br#"
        MeleeWeaponData
        {
            "TextureData"
            {
                "sprite_active"
                {
                    "file" "vgui/hud/icon_nanningcity_riotshield"
                }
            }
        }
        "#;
        let got = melee_sprites(data);
        assert!(!got.iter().any(|x| x.ends_with("/file.vmt")), "{got:?}");
        assert_eq!(
            got,
            vec!["materials/vgui/hud/icon_nanningcity_riotshield.vmt".to_string()]
        );
    }

    #[test]
    fn soundscript_strips_prefix_and_adds_sound_root() {
        let data = br#"
        "Katana.Miss"
        {
            "rndwave"
            {
                "wave"  ")weapons/katana/katana_swing_miss1.wav"
                "wave"  ">weapons/katana/katana_swing_miss2.wav"
                "wave"  "(@#music_new/nanningcity/car_alarm.wav"
                "wave"  "^)music_new/nanningcity/tank_move.wav"
                "wave"  "@#(music_new/nanningcity/airport.wav"
            }
        }
        "Katana.ImpactFlesh"
        {
            "wave"  "weapons\katana\melee_katana_01.wav"
        }
        "#;
        let got = soundscript_waves(data);
        assert_eq!(
            got,
            vec![
                "sound/weapons/katana/katana_swing_miss1.wav".to_string(),
                "sound/weapons/katana/katana_swing_miss2.wav".to_string(),
                "sound/music_new/nanningcity/car_alarm.wav".to_string(),
                "sound/music_new/nanningcity/tank_move.wav".to_string(),
                "sound/music_new/nanningcity/airport.wav".to_string(),
                "sound/weapons/katana/melee_katana_01.wav".to_string(),
            ]
        );
    }

    #[test]
    fn empty_index_when_game_dir_missing() {
        // 没装游戏 / 路径写错：不 panic，也不标覆盖
        assert!(load(None).paths.is_empty());
        assert!(load(Some("Z:\\nope")).paths.is_empty());
    }

    #[test]
    fn loose_files_at_content_root_are_indexed() {
        // 内容根直属的零散文件与 `cfg/`、`reslists/`：300 包复核里
        // `lights.rad`、`cfg/autoexec.cfg`、`maplist.txt`、`reslists/engine.lst`
        // 四个都没被索引，MOD 换了同名文件也不标「覆盖原版」。
        let root = std::env::temp_dir().join("l4d2_vanilla_root_test");
        let _ = std::fs::remove_dir_all(&root);
        let mk = |rel: &str| {
            let p = root.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, b"x").unwrap();
        };
        mk("left4dead2/lights.rad");
        mk("left4dead2/maplist.txt");
        mk("left4dead2/cfg/autoexec.cfg");
        mk("left4dead2/reslists/engine.lst");
        // `addons/` 在同一个目录里，但那是玩家装的 MOD，绝不能当成原版
        mk("left4dead2/addons/x/addoninfo.txt");
        // 官方搜索路径归档：不能被当成「可覆盖的内容文件」
        mk("left4dead2/pak01_002.vpk");

        let v = load(Some(root.to_str().unwrap()));
        assert_eq!(v.paths.get("lights.rad").map(String::as_str), Some("散装 · 根"));
        assert_eq!(v.paths.get("maplist.txt").map(String::as_str), Some("散装 · 根"));
        assert!(v.paths.contains_key("cfg/autoexec.cfg"), "{:?}", v.count);
        assert!(v.paths.contains_key("reslists/engine.lst"));
        assert!(!v.paths.keys().any(|k| k.starts_with("addons/")), "addons 不是原版");
        assert!(!v.paths.contains_key("pak01_002.vpk"), "vpk 归档不是内容文件");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn loose_files_of_dlc_and_update_are_indexed() {
        // DLC / update 是独立的内容根，散装资源各有两种放法：
        // `update/sound/…` 和 `left4dead2_dlc1/left4dead2/sound/…`。
        // 只扫 `left4dead2/` 时，这两个目录里的原版文件会被当成「MOD 新增」，不再标覆盖。
        let root = std::env::temp_dir().join("l4d2_vanilla_loose_dlc_test");
        let _ = std::fs::remove_dir_all(&root);
        let mk = |rel: &str| {
            let p = root.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, b"x").unwrap();
        };
        mk("left4dead2/sound/ui/click.wav");
        mk("update/sound/weapons/new_rifle.wav");
        mk("left4dead2_dlc1/left4dead2/materials/models/dlc_skin.vmt");

        let v = load(Some(root.to_str().unwrap()));
        assert!(v.paths.contains_key("sound/ui/click.wav"), "基础目录");
        assert_eq!(
            v.paths.get("sound/weapons/new_rifle.wav").map(String::as_str),
            Some("散装 · update · sound"),
            "update 下的散装音效"
        );
        assert_eq!(
            v.paths.get("materials/models/dlc_skin.vmt").map(String::as_str),
            Some("散装 · left4dead2_dlc1 · materials"),
            "DLC 整棵覆盖的布局"
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}
