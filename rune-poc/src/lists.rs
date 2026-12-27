//! 库内 MOD 清单：`<库>/.saferoom/lists.json`（格式与主线 `src-tauri/src/lists.rs` 一致）。
//!
//! 每个清单只记录文件名引用，不复制、不移动 VPK 本体；应用清单 = 启用清单内的 MOD、
//! 关闭清单外的 MOD（对应主线 `apply_preset`）。

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::data::ModItem;

pub const MAX_MODS_PER_LIST: usize = 200;
pub const MAX_LISTS: usize = 100;

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct ListItem {
    /// 相对库目录的文件名（正斜杠），与 `ModItem.key` 一致
    pub file: String,
    /// 加入清单时的显示名（自定义名 / 工坊标题 / 原始标题）
    pub title: Option<String>,
    pub workshop_id: Option<String>,
    pub group_id: Option<String>,
    pub group_name: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ModList {
    pub id: String,
    pub name: String,
    pub mods: Vec<ListItem>,
    pub created_at: u64,
    pub updated_at: u64,
    pub note: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct ListsFile {
    version: u32,
    lists: Vec<ModList>,
}

fn file_path(root: &Path) -> PathBuf {
    root.join(".saferoom").join("lists.json")
}

fn norm(k: &str) -> String {
    k.replace('\\', "/").to_ascii_lowercase()
}

pub fn load(root: &Path) -> Vec<ModList> {
    std::fs::read_to_string(file_path(root))
        .ok()
        .and_then(|t| serde_json::from_str::<ListsFile>(&t).ok())
        .map(|f| f.lists)
        .unwrap_or_default()
}

pub fn save(root: &Path, lists: &[ModList]) -> Result<(), String> {
    let p = file_path(root);
    if let Some(dir) = p.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("创建目录失败：{e}"))?;
    }
    let data = ListsFile {
        version: 1,
        lists: lists.to_vec(),
    };
    let text = serde_json::to_string_pretty(&data).map_err(|e| e.to_string())?;
    let tmp = p.with_extension("json.tmp");
    std::fs::write(&tmp, text).map_err(|e| format!("写入清单失败：{e}"))?;
    std::fs::rename(&tmp, &p).map_err(|e| format!("替换 lists.json 失败：{e}"))
}

pub fn new_id(now: u64) -> String {
    format!("l{now}")
}

/// 把库里的一个 MOD 转成清单条目
pub fn item_of_mod(m: &ModItem) -> ListItem {
    ListItem {
        file: m.key.replace('\\', "/"),
        title: Some(m.custom_title.clone().unwrap_or_else(|| m.title.clone())),
        workshop_id: if m.workshop_id.is_empty() {
            None
        } else {
            Some(m.workshop_id.clone())
        },
        group_id: None,
        group_name: None,
    }
}

/// 新建清单（`items` 可空：先建一个空清单再往里加）
pub fn create(lists: &mut Vec<ModList>, name: &str, items: Vec<ListItem>, now: u64) -> Result<String, String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("清单名称不能为空".to_owned());
    }
    if lists.len() >= MAX_LISTS {
        return Err(format!("一个库最多 {MAX_LISTS} 个清单"));
    }
    if lists.iter().any(|l| l.name == name) {
        return Err(format!("已经有叫「{name}」的清单了"));
    }
    let mut uniq: Vec<ListItem> = Vec::new();
    for it in items {
        if uniq.len() >= MAX_MODS_PER_LIST {
            break;
        }
        if !uniq.iter().any(|x| norm(&x.file) == norm(&it.file)) {
            uniq.push(it);
        }
    }
    let id = new_id(now);
    lists.push(ModList {
        id: id.clone(),
        name: name.to_owned(),
        mods: uniq,
        created_at: now,
        updated_at: now,
        note: None,
    });
    Ok(id)
}

/// 往清单里追加条目（已存在的跳过），返回实际加入的数量
pub fn add_items(list: &mut ModList, items: Vec<ListItem>, now: u64) -> usize {
    let mut added = 0usize;
    for it in items {
        if list.mods.len() >= MAX_MODS_PER_LIST {
            break;
        }
        if list.mods.iter().any(|x| norm(&x.file) == norm(&it.file)) {
            continue;
        }
        list.mods.push(it);
        added += 1;
    }
    if added > 0 {
        list.updated_at = now;
    }
    added
}

/// 移出清单中的一个条目
pub fn remove_item(list: &mut ModList, file: &str, now: u64) -> bool {
    let before = list.mods.len();
    let target = norm(file);
    list.mods.retain(|x| norm(&x.file) != target);
    if list.mods.len() != before {
        list.updated_at = now;
        true
    } else {
        false
    }
}

// ============================================================================
// 清单分享码（与主线 src/modlist.ts 完全同格式）
// SR1:<base64url(deflate-raw({"n":"清单名","g":["合集名"],"m":[[工坊id,"标题",0]]}))>
// ============================================================================

const SHARE_PREFIX: &str = "SR1:";
const MAX_CODE_LENGTH: usize = 12000;

fn b64_encode(bytes: &[u8]) -> String {
    use base64::Engine;
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes)
}

fn b64_decode(s: &str) -> Result<Vec<u8>, String> {
    use base64::Engine;
    base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(s)
        .map_err(|e| format!("分享码解不开，可能复制时少了几个字符（{e}）"))
}

/// 清单 → 分享码；只收带工坊 id 的条目，合集名抽到 `g` 表降低体积
pub fn encode_share(name: &str, mods: &[ListItem]) -> Result<String, String> {
    let mut rows: Vec<serde_json::Value> = Vec::new();
    let mut groups: Vec<String> = Vec::new();
    let mut gidx: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    for it in mods {
        let wid = it.workshop_id.as_deref().map(str::trim).unwrap_or("");
        if wid.is_empty() {
            continue;
        }
        let id: serde_json::Value = if wid.len() <= 15 && wid.bytes().all(|b| b.is_ascii_digit()) {
            wid.parse::<u64>()
                .map(|n| serde_json::json!(n))
                .unwrap_or_else(|_| serde_json::json!(wid))
        } else {
            serde_json::json!(wid)
        };
        let mut row = vec![id, serde_json::json!(it.title.clone().unwrap_or_default())];
        if let Some(g) = it.group_id.as_deref().map(str::trim).filter(|x| !x.is_empty()) {
            let idx = if let Some(&i) = gidx.get(g) {
                i
            } else {
                let i = groups.len();
                gidx.insert(g.to_owned(), i);
                groups.push(it.group_name.as_deref().map(str::trim).filter(|x| !x.is_empty()).unwrap_or("合集").to_owned());
                i
            };
            row.push(serde_json::json!(idx));
        }
        rows.push(serde_json::Value::Array(row));
    }
    if rows.is_empty() {
        return Err("清单里的 MOD 全是本地导入的（没有工坊 id），分享不出去".into());
    }
    let mut payload = serde_json::json!({ "n": name, "m": rows });
    if !groups.is_empty() {
        payload["g"] = serde_json::json!(groups);
    }
    let json = serde_json::to_vec(&payload).map_err(|e| e.to_string())?;
    let mut enc = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
    use std::io::Write;
    enc.write_all(&json).map_err(|e| e.to_string())?;
    let packed = enc.finish().map_err(|e| e.to_string())?;
    let code = format!("{SHARE_PREFIX}{}", b64_encode(&packed));
    if code.len() > MAX_CODE_LENGTH {
        return Err(format!(
            "清单太大（{} 个 MOD），分享码 {} 字符。可以先拆成两个清单再分享。",
            rows.len(),
            code.len()
        ));
    }
    Ok(code)
}

/// 分享码 → `(清单名, 条目列表)`；格式不对抛出能直接展示的中文错误
pub fn decode_share(raw: &str) -> Result<(String, Vec<ListItem>), String> {
    let text = raw.trim();
    if text.is_empty() {
        return Err("分享码是空的".into());
    }
    if !text.starts_with(SHARE_PREFIX) {
        return Err("这串内容不是安全屋的清单分享码（应以 SR1: 开头）".into());
    }
    if text.len() > MAX_CODE_LENGTH {
        return Err(format!(
            "分享码有 {} 字符，长度不对（单份清单的码不会超过 {}）；请让对方重新分享",
            text.len(),
            MAX_CODE_LENGTH
        ));
    }
    let body: String = text[SHARE_PREFIX.len()..].chars().filter(|c| !c.is_whitespace()).collect();
    if body.starts_with('{') || body.starts_with("%7B") {
        return Err("这是旧版明文分享码，已经不支持了；请让对方用新版本重新分享一次".into());
    }
    let packed = b64_decode(&body)?;
    let mut dec = flate2::write::DeflateDecoder::new(Vec::new());
    use std::io::Write;
    dec.write_all(&packed).map_err(|e| format!("分享码解不开，可能复制时少了几个字符（{e}）"))?;
    let json = dec.finish().map_err(|e| format!("分享码解不开，可能复制时少了几个字符（{e}）"))?;
    let v: serde_json::Value =
        serde_json::from_slice(&json).map_err(|_| "分享码已损坏，可能复制时少了几个字符".to_owned())?;
    let rows = v
        .get("m")
        .and_then(|x| x.as_array())
        .ok_or_else(|| "分享码里的内容不是清单".to_owned())?;
    let names: Vec<String> = v
        .get("g")
        .and_then(|x| x.as_array())
        .map(|arr| {
            arr.iter()
                .map(|x| {
                    x.as_str()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .unwrap_or("合集")
                        .to_owned()
                })
                .collect()
        })
        .unwrap_or_default();
    let mut mods = Vec::new();
    for raw in rows {
        let Some(arr) = raw.as_array() else { continue };
        let id = match arr.first() {
            Some(serde_json::Value::Number(n)) if n.as_u64().is_some_and(|x| x > 0) => {
                n.as_u64().unwrap().to_string()
            }
            Some(serde_json::Value::String(s)) if !s.trim().is_empty() => s.trim().to_owned(),
            _ => continue,
        };
        let title = arr.get(1).and_then(|x| x.as_str()).filter(|s| !s.is_empty()).map(str::to_owned);
        let gi = arr.get(2).and_then(|x| x.as_u64()).filter(|&x| (x as usize) < names.len());
        mods.push(ListItem {
            file: format!("{id}/{id}.vpk"),
            title,
            workshop_id: Some(id),
            group_id: gi.map(|g| format!("g{g}")),
            group_name: gi.map(|g| names[g as usize].clone()),
        });
    }
    if mods.is_empty() {
        return Err("分享码里没有 MOD 条目".into());
    }
    if mods.len() > MAX_MODS_PER_LIST {
        return Err(format!(
            "这份清单有 {} 个 MOD，超过单份清单上限 {} 个；请让对方拆成两份再分享",
            mods.len(),
            MAX_MODS_PER_LIST
        ));
    }
    let name = v
        .get("n")
        .and_then(|x| x.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("朋友分享的清单")
        .to_owned();
    Ok((name, mods))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn share_roundtrip_with_groups() {
        let items = vec![
            ListItem {
                file: "123/123.vpk".into(),
                title: Some("地图 A".into()),
                workshop_id: Some("123".into()),
                group_id: Some("g1".into()),
                group_name: Some("合集一".into()),
            },
            ListItem {
                file: "456/456.vpk".into(),
                title: Some("皮肤 B".into()),
                workshop_id: Some("456".into()),
                group_id: Some("g1".into()),
                group_name: Some("合集一".into()),
            },
            ListItem {
                file: "local.vpk".into(),
                title: Some("本地".into()),
                workshop_id: None,
                group_id: None,
                group_name: None,
            },
        ];
        let code = encode_share("测试清单", &items).unwrap();
        assert!(code.starts_with("SR1:"));
        let (name, decoded) = decode_share(&code).unwrap();
        assert_eq!(name, "测试清单");
        assert_eq!(decoded.len(), 2);
        assert_eq!(decoded[0].workshop_id.as_deref(), Some("123"));
        assert_eq!(decoded[0].group_name.as_deref(), Some("合集一"));
        assert_eq!(decoded[1].title.as_deref(), Some("皮肤 B"));
    }
}
