//! 库内「合集」：`<库>/.saferoom/groups.json`。
//!
//! 合集是「几个 VPK 合起来才算一个 MOD」：成员在库里从顶层列表隐藏，只在合集里
//! 出现；一个文件最多属于一个合集。结构对齐原版 `src-tauri/src/groups.rs`。

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

pub const FILE: &str = "groups.json";
pub const MAX_GROUPS: usize = 200;

#[derive(Deserialize, Serialize, Default, Clone)]
#[serde(rename_all = "camelCase", default)]
pub struct Group {
    pub id: String,
    pub name: String,
    pub created_at: u64,
    /// `workshop` = 工坊合集导下来的；`manual` = 库里选中几个 MOD 建的
    pub source: String,
    pub collection_id: Option<String>,
    /// 成员：相对库根的文件名，顺序即加载顺序
    pub members: Vec<String>,
    pub cover: Option<String>,
    pub note: Option<String>,
}

#[derive(Deserialize, Serialize, Default, Clone)]
#[serde(default)]
struct GroupsFile {
    version: u32,
    groups: Vec<Group>,
}

fn path(lib_root: &Path) -> PathBuf {
    lib_root.join(".saferoom").join(FILE)
}

pub(crate) fn key(name: &str) -> String {
    name.replace('\\', "/").to_ascii_lowercase()
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

pub fn new_id() -> String {
    format!("g{}", now_ms())
}

/// 读整份合集表；顺手清掉重复归属（一个文件只保留在第一个合集里）
pub fn load(lib_root: &Path) -> Vec<Group> {
    let mut f: GroupsFile = std::fs::read_to_string(path(lib_root))
        .ok()
        .and_then(|t| serde_json::from_str(t.trim_start_matches('\u{feff}')).ok())
        .unwrap_or_default();
    let mut seen: HashSet<String> = HashSet::new();
    for g in f.groups.iter_mut() {
        if g.source.is_empty() {
            g.source = "manual".to_owned();
        }
        g.members.retain(|m| {
            let k = key(m);
            !k.is_empty() && seen.insert(k)
        });
    }
    f.groups.retain(|g| !g.id.is_empty());
    f.groups
}

/// 原子写回 `<库>/.saferoom/groups.json`
pub fn save(lib_root: &Path, groups: &[Group]) -> Result<(), String> {
    let dir = lib_root.join(".saferoom");
    std::fs::create_dir_all(&dir).map_err(|e| format!("无法创建状态目录：{e}"))?;
    let file = GroupsFile {
        version: 1,
        groups: groups.to_vec(),
    };
    let text = serde_json::to_string_pretty(&file).map_err(|e| e.to_string())?;
    let p = path(lib_root);
    let tmp = p.with_extension("json.tmp");
    std::fs::write(&tmp, &text).map_err(|e| format!("写入 groups.json 失败：{e}"))?;
    std::fs::rename(&tmp, &p).map_err(|e| format!("替换 groups.json 失败：{e}"))
}

/// 新建一个手动合集（成员自动从其它合集摘走）
pub fn create(lib_root: &Path, name: &str, members: &[String]) -> Result<Group, String> {
    let mut groups = load(lib_root);
    if groups.len() >= MAX_GROUPS {
        return Err(format!("合集数量已达上限（{MAX_GROUPS} 个）"));
    }
    let name = name.trim();
    if name.is_empty() {
        return Err("合集名不能为空".to_owned());
    }
    let member_keys: HashSet<String> = members.iter().map(|m| key(m)).collect();
    for g in groups.iter_mut() {
        g.members.retain(|m| !member_keys.contains(&key(m)));
    }
    let g = Group {
        id: new_id(),
        name: name.to_owned(),
        created_at: now_ms(),
        source: "manual".to_owned(),
        collection_id: None,
        members: members.to_vec(),
        cover: None,
        note: None,
    };
    groups.push(g.clone());
    save(lib_root, &groups)?;
    Ok(g)
}

/// 把若干 MOD 加入已有合集（成员自动从其它合集摘走，返回实际新增数量）
pub fn add_members(lib_root: &Path, group_id: &str, members: &[String]) -> Result<usize, String> {
    let mut groups = load(lib_root);
    let Some(pos) = groups.iter().position(|g| g.id == group_id) else {
        return Err("合集不存在".to_owned());
    };
    let member_keys: HashSet<String> = members.iter().map(|m| key(m)).collect();
    for (i, g) in groups.iter_mut().enumerate() {
        if i != pos {
            g.members.retain(|m| !member_keys.contains(&key(m)));
        }
    }
    let mut added = 0;
    for m in members {
        if !groups[pos].members.iter().any(|x| key(x) == key(m)) {
            groups[pos].members.push(m.clone());
            added += 1;
        }
    }
    save(lib_root, &groups)?;
    Ok(added)
}

pub fn rename(lib_root: &Path, id: &str, name: &str) -> Result<(), String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("合集名不能为空".to_owned());
    }
    let mut groups = load(lib_root);
    let Some(g) = groups.iter_mut().find(|g| g.id == id) else {
        return Err("合集不存在".to_owned());
    };
    g.name = name.to_owned();
    save(lib_root, &groups)
}

/// 解散合集：只删记录，不动文件
pub fn remove(lib_root: &Path, id: &str) -> Result<(), String> {
    let mut groups = load(lib_root);
    groups.retain(|g| g.id != id);
    save(lib_root, &groups)
}
