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
    pub faction: &'static str,
    /// 包内路径里可能出现的目录名 / 文件名片段
    pub keys: &'static [&'static str],
}

pub const CHARACTERS: &[CharacterDef] = &[
    CharacterDef { name: "Coach", faction: "幸存者", keys: &["coach"] },
    CharacterDef { name: "Ellis", faction: "幸存者", keys: &["mechanic", "ellis"] },
    CharacterDef { name: "Nick", faction: "幸存者", keys: &["gambler", "nick"] },
    CharacterDef { name: "Rochelle", faction: "幸存者", keys: &["producer", "rochelle"] },
    CharacterDef { name: "Bill", faction: "幸存者", keys: &["biker", "bill"] },
    CharacterDef { name: "Louis", faction: "幸存者", keys: &["manager", "louis"] },
    CharacterDef { name: "Francis", faction: "幸存者", keys: &["francis"] },
    CharacterDef { name: "Zoey", faction: "幸存者", keys: &["zoey", "teenangst"] },
    CharacterDef { name: "Boomer", faction: "感染者", keys: &["boomer"] },
    CharacterDef { name: "Hunter", faction: "感染者", keys: &["hunter"] },
    CharacterDef { name: "Smoker", faction: "感染者", keys: &["smoker"] },
    CharacterDef { name: "Spitter", faction: "感染者", keys: &["spitter"] },
    CharacterDef { name: "Jockey", faction: "感染者", keys: &["jockey"] },
    CharacterDef { name: "Charger", faction: "感染者", keys: &["charger"] },
    CharacterDef { name: "Tank", faction: "感染者", keys: &["tank"] },
    CharacterDef { name: "Witch", faction: "感染者", keys: &["witch"] },
    CharacterDef { name: "Common", faction: "感染者", keys: &["common"] },
];

pub struct CharRes {
    pub ch: usize,
    pub category: u8,
    pub path: String,
    pub vpk: String,
    pub size: u64,
}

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
    let sb = stem.as_bytes();
    let kb = key.as_bytes();
    if sb.len() > kb.len() {
        if sb.starts_with(kb) && sb[kb.len()] == b'_' {
            return true;
        }
        if sb.ends_with(kb) && sb[sb.len() - kb.len() - 1] == b'_' {
            return true;
        }
    }
    false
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

pub fn scan(game_dir: &str) -> Result<CharCatalog, String> {
    let root = Path::new(game_dir);
    if !root.exists() {
        return Err("游戏目录不存在".to_owned());
    }
    // 先命中的来源优先：update → dlc3 → dlc2 → dlc1 → left4dead2
    let sources: [(&str, &str); 5] = [
        ("update", "update/pak01_dir.vpk"),
        ("dlc3", "left4dead2_dlc3/pak01_dir.vpk"),
        ("dlc2", "left4dead2_dlc2/pak01_dir.vpk"),
        ("dlc1", "left4dead2_dlc1/pak01_dir.vpk"),
        ("base", "left4dead2/pak01_dir.vpk"),
    ];
    let mut seen: HashMap<String, ()> = HashMap::new();
    let mut resources: Vec<CharRes> = Vec::new();
    let mut scanned_vpks = 0usize;
    let mut total_entries = 0usize;
    let mut found_any = false;
    for (label, rel) in sources {
        let p = root.join(rel);
        if !p.is_file() {
            continue;
        }
        let v = crate::vpk::parse(&p).map_err(|e| format!("解析 {rel} 失败：{e}"))?;
        found_any = true;
        scanned_vpks += 1;
        total_entries += v.entries.len();
        for e in &v.entries {
            // 只关心可能属于人物的路径，避免给 2 万条全建索引
            if !(e.path.starts_with("models/")
                || e.path.starts_with("materials/models/")
                || e.path.starts_with("sound/")
                || e.path.starts_with("scripts/"))
            {
                continue;
            }
            let Some(ch) = char_of(&e.path) else { continue };
            if seen.contains_key(&e.path) {
                continue;
            }
            seen.insert(e.path.clone(), ());
            resources.push(CharRes {
                ch,
                category: category_of(&e.path),
                path: e.path.clone(),
                vpk: label.to_owned(),
                size: e.total_len(),
            });
        }
    }
    if !found_any {
        return Err("游戏目录里没有找到 pak01_dir.vpk（请确认游戏目录指向包含 left4dead2 的那一层）".to_owned());
    }
    resources.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(CharCatalog {
        game_dir: game_dir.to_owned(),
        scanned_vpks,
        total_entries,
        resources,
    })
}
