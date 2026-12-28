//! 人物资源扫描：解析游戏目录里官方 `pak01_dir.vpk` 的目录树（不解包），
//! 按人物归档模型 / 贴图 / 脚本 / 语音四类资源。
//!
//! 搜索顺序与原版「游戏路径」一致：update → dlc3 → dlc2 → dlc1 → left4dead2，
//! 同一路径以先命中的来源为准。

use std::collections::HashMap;
use std::path::Path;

pub const CAT_MODEL: u8 = 0;
pub const CAT_TEXTURE: u8 = 1;
pub const CAT_SCRIPT: u8 = 2;
pub const CAT_VOICE: u8 = 3;

pub const CAT_LABELS: [&str; 4] = ["模型", "贴图", "脚本", "语音"];

pub struct CharacterDef {
    pub name: &'static str,
    /// 中文定位（模型/语音目录用的内部代号，界面当副标题显示）
    pub role: &'static str,
    pub faction: &'static str,
    /// 包内路径里可能出现的目录名 / 文件名片段
    pub keys: &'static [&'static str],
}

pub const CHARACTERS: &[CharacterDef] = &[
    CharacterDef { name: "Coach", role: "教练", faction: "幸存者", keys: &["coach"] },
    CharacterDef { name: "Ellis", role: "机械师", faction: "幸存者", keys: &["mechanic", "ellis"] },
    CharacterDef { name: "Nick", role: "赌徒", faction: "幸存者", keys: &["gambler", "nick"] },
    CharacterDef { name: "Rochelle", role: "制作人", faction: "幸存者", keys: &["producer", "rochelle"] },
    CharacterDef { name: "Bill", role: "老兵", faction: "幸存者", keys: &["namvet", "bill"] },
    CharacterDef { name: "Louis", role: "经理", faction: "幸存者", keys: &["manager", "louis"] },
    CharacterDef { name: "Francis", role: "飞车党", faction: "幸存者", keys: &["biker", "francis"] },
    CharacterDef { name: "Zoey", role: "少女", faction: "幸存者", keys: &["teenangst", "teengirl", "zoey"] },
    CharacterDef { name: "Boomer", role: "呕吐者", faction: "感染者", keys: &["boomer", "boomette"] },
    CharacterDef { name: "Hunter", role: "猎人", faction: "感染者", keys: &["hunter"] },
    CharacterDef { name: "Smoker", role: "烟鬼", faction: "感染者", keys: &["smoker"] },
    CharacterDef { name: "Spitter", role: "吐酸者", faction: "感染者", keys: &["spitter"] },
    CharacterDef { name: "Jockey", role: "骑师", faction: "感染者", keys: &["jockey"] },
    CharacterDef { name: "Charger", role: "冲锋者", faction: "感染者", keys: &["charger"] },
    CharacterDef { name: "Tank", role: "坦克", faction: "感染者", keys: &["hulk", "tank"] },
    CharacterDef { name: "Witch", role: "女巫", faction: "感染者", keys: &["witch"] },
    CharacterDef { name: "Common", role: "普通感染者", faction: "感染者", keys: &["common", "infected"] },
];

pub struct CharRes {
    pub ch: usize,
    pub category: u8,
    pub path: String,
    /// 生效来源标签（`pak01 · update` / `散装 · sound`）
    pub vpk: String,
    /// 是否散装文件（不是来自 VPK）
    pub loose: bool,
    pub size: u64,
}

#[allow(dead_code)]  // 数据模型字段，保留以兼容外部数据/解析结果
pub struct CharCatalog {
    pub game_dir: String,
    pub scanned_vpks: usize,
    pub total_entries: usize,
    pub resources: Vec<CharRes>,
}

fn category_of(path: &str) -> u8 {
    let ext = path.rsplit('.').next().unwrap_or("").to_lowercase();
    if path.starts_with("sound/") || matches!(ext.as_str(), "wav" | "mp3" | "ogg") {
        return CAT_VOICE;
    }
    if path.starts_with("expressions/") {
        return CAT_SCRIPT;
    }
    if matches!(ext.as_str(), "mdl" | "vvd" | "vtx" | "phy" | "ani" | "vcd") {
        return CAT_MODEL;
    }
    if matches!(ext.as_str(), "vtf" | "vmt" | "png" | "jpg") {
        return CAT_TEXTURE;
    }
    CAT_SCRIPT
}

fn seg_matches(seg: &str, key: &str) -> bool {
    if seg == key {
        return true;
    }
    let stem = match seg.find('.') {
        Some(i) => &seg[..i],
        None => seg,
    };
    if stem == key {
        return true;
    }
    // 文件名里按 `_` 分词：`v_arms_coach_new.dx90.vtx` 里的 coach 也算命中
    stem.split('_').any(|t| t == key)
}

fn char_of(path: &str) -> Option<usize> {
    for (i, c) in CHARACTERS.iter().enumerate() {
        for key in c.keys {
            if path.split('/').any(|seg| seg_matches(seg, key)) {
                return Some(i);
            }
        }
    }
    None
}

fn walk_loose(dir: &Path, rel: &str, out: &mut Vec<String>, depth: usize) {
    if depth > 12 {
        return;
    }
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for ent in rd.flatten() {
        let Ok(ft) = ent.file_type() else { continue };
        let name = ent.file_name().to_string_lossy().to_string();
        let child_rel = format!("{rel}/{name}");
        if ft.is_dir() {
            walk_loose(&ent.path(), &child_rel, out, depth + 1);
        } else if ft.is_file() {
            out.push(child_rel.to_lowercase());
        }
    }
}

pub fn scan(game_dir: &str) -> Result<CharCatalog, String> {
    let root = Path::new(game_dir);
    if !root.exists() {
        return Err("游戏目录不存在".to_owned());
    }
    // 与主线一致：内容根优先级 update → dlc3 → dlc2 → dlc1 → base；
    // 同一内容根里散装文件优先于 pak，路径以先命中的为准。
    let roots: [(&str, &str); 5] = [
        ("update", "update"),
        ("dlc3", "left4dead2_dlc3"),
        ("dlc2", "left4dead2_dlc2"),
        ("dlc1", "left4dead2_dlc1"),
        ("base", "left4dead2"),
    ];
    let mut seen: HashMap<String, ()> = HashMap::new();
    let mut resources: Vec<CharRes> = Vec::new();
    let mut scanned_vpks = 0usize;
    let mut total_entries = 0usize;
    let mut found_any = false;

    let mut push = |path: &str, label: &str, loose: bool, size: u64| {
        if !(path.starts_with("models/")
            || path.starts_with("materials/models/")
            || path.starts_with("sound/")
            || path.starts_with("scripts/")
            || path.starts_with("expressions/"))
        {
            return;
        }
        let Some(ch) = char_of(path) else { return };
        if seen.contains_key(path) {
            return;
        }
        seen.insert(path.to_owned(), ());
        resources.push(CharRes {
            ch,
            category: category_of(path),
            path: path.to_owned(),
            vpk: label.to_owned(),
            loose,
            size,
        });
    };

    for (label, dir_name) in roots {
        // 散装文件优先（同一内容根）
        let mut bases: Vec<std::path::PathBuf> = vec![root.join(dir_name)];
        if dir_name != "left4dead2" {
            let nested = root.join(dir_name).join("left4dead2");
            if nested.is_dir() {
                bases.push(nested);
            }
        }
        for base in bases {
            for sub in ["sound", "materials", "models", "scripts", "expressions"] {
                let d = base.join(sub);
                if !d.is_dir() {
                    continue;
                }
                let mut files = Vec::new();
                walk_loose(&d, sub, &mut files, 0);
                for rel in files {
                    let p = base.join(rel.replace('/', std::path::MAIN_SEPARATOR_STR));
                    let size = std::fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
                    push(&rel, &format!("散装 · {sub}"), true, size);
                }
            }
        }
        // 官方 VPK
        let rel_vpk = format!("{dir_name}/pak01_dir.vpk");
        let p = root.join(&rel_vpk);
        if !p.is_file() {
            continue;
        }
        let v = crate::vpk::parse(&p).map_err(|e| format!("解析 {rel_vpk} 失败：{e}"))?;
        found_any = true;
        scanned_vpks += 1;
        total_entries += v.entries.len();
        for e in &v.entries {
            push(&e.path, &format!("pak01 · {label}"), false, e.total_len());
        }
    }
    if !found_any && resources.is_empty() {
        return Err("游戏目录里没有找到 pak01_dir.vpk（请确认游戏目录指向包含 left4dead2 的那一层）".to_owned());
    }
    resources.sort_by(|a, b| {
        // 先按人物分类（模型 / 贴图 / 脚本 / 语音），再按扩展名与路径
        a.ch.cmp(&b.ch)
            .then_with(|| a.category.cmp(&b.category))
            .then_with(|| {
                let ea = a.path.rsplit('.').next().unwrap_or("").to_owned();
                let eb = b.path.rsplit('.').next().unwrap_or("").to_owned();
                ea.cmp(&eb)
            })
            .then_with(|| a.path.cmp(&b.path))
    });
    Ok(CharCatalog {
        game_dir: game_dir.to_owned(),
        scanned_vpks,
        total_entries,
        resources,
    })
}
