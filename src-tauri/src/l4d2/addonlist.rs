//! `addonlist.txt` 读写。
//!
//! L4D2 通过 `left4dead2/addonlist.txt` 决定哪些 addon 生效：
//!
//! ```text
//! "AddonList"
//! {
//! 	"my_addon.vpk"		"1"
//! 	"workshop/123456.vpk"		"0"
//! }
//! ```
//!
//! 文件里没有记录的 vpk 默认视为启用（游戏首次加载新 addon 时的行为）。

use std::path::{Path, PathBuf};

use crate::error::AppResult;
use crate::l4d2::keyvalues::{self, KvValue};
use crate::l4d2::vpk::decode_text;

pub const ADDONLIST_FILE: &str = "addonlist.txt";

/// 扫描时需要的「启用状态来源」抽象：
/// 游戏库读 `addonlist.txt`，用户自建的库读库内 `.saferoom/state.json`。
pub trait EnabledSource {
    fn is_enabled(&self, rel_name: &str, default: bool) -> bool;
}

impl EnabledSource for AddonList {
    fn is_enabled(&self, rel_name: &str, default: bool) -> bool {
        AddonList::is_enabled(self, rel_name, default)
    }
}

#[derive(Debug, Clone)]
pub struct AddonListEntry {
    /// 保持文件里的原始写法（游戏在 Windows 上用反斜杠）
    pub name: String,
    /// 归一化后的比对键：全小写、反斜杠统一成正斜杠
    key: String,
    pub enabled: bool,
}

/// 游戏写的是 `"workshop\123.vpk"`，扫描结果是 `workshop/123.vpk`，
/// 所以比对前必须把分隔符和大小写都抹平，否则会误判成"文件里没有这一条"，
/// 进而追加重复键而不是修改原键。
fn normalize_key(name: &str) -> String {
    name.replace('\\', "/").to_ascii_lowercase()
}

/// 新增条目时按游戏的习惯写反斜杠
fn display_name(name: &str) -> String {
    if cfg!(windows) {
        name.replace('/', "\\")
    } else {
        name.to_string()
    }
}

#[derive(Debug, Clone)]
pub struct AddonList {
    path: PathBuf,
    entries: Vec<AddonListEntry>,
    /// 文件原先是否存在
    existed: bool,
    /// 原文件的换行风格：游戏的 `addonlist.txt` 是 LF，
    /// 但不能假设所有人都一样，保存时沿用它避免无谓改动。
    crlf: bool,
}

fn is_truthy(raw: &str) -> bool {
    let v = raw.trim();
    !(v.is_empty() || v == "0" || v.eq_ignore_ascii_case("false"))
}

impl AddonList {
    /// 从 `left4dead2` 目录加载（文件不存在时返回空表，不报错）。
    pub fn load(left4dead2_dir: &Path) -> AppResult<Self> {
        let path = left4dead2_dir.join(ADDONLIST_FILE);
        if !path.exists() {
            return Ok(AddonList {
                path,
                entries: Vec::new(),
                existed: false,
                crlf: true,
            });
        }

        let bytes = std::fs::read(&path)?;
        let text = decode_text(&bytes);
        let crlf = text.contains("\r\n");
        let mut entries = Vec::new();

        if !text.trim().is_empty() {
            let root = keyvalues::parse(&text)?;
            let list = match keyvalues::get(&root, "AddonList") {
                Some(KvValue::Obj(obj)) => obj.clone(),
                // 兼容没有外层包裹的情况
                _ => root,
            };
            for (name, value) in list.iter() {
                if let KvValue::Obj(_) = value {
                    continue;
                }
                let raw = value.as_str().unwrap_or("");
                entries.push(AddonListEntry {
                    key: normalize_key(name),
                    name: name.clone(),
                    enabled: is_truthy(raw),
                });
            }
        }

        Ok(AddonList {
            path,
            entries,
            existed: true,
            crlf,
        })
    }

    /// 保留给调试输出 / 后续功能使用
    #[allow(dead_code)]
    pub fn path(&self) -> &Path {
        &self.path
    }

    #[allow(dead_code)]
    pub fn entries(&self) -> &[AddonListEntry] {
        &self.entries
    }

    pub fn get(&self, name: &str) -> Option<bool> {
        let key = normalize_key(name);
        self.entries
            .iter()
            .find(|e| e.key == key)
            .map(|e| e.enabled)
    }

    /// 未记录时使用 `default`。
    pub fn is_enabled(&self, name: &str, default: bool) -> bool {
        self.get(name).unwrap_or(default)
    }

    /// 设置启用状态，返回是否有实际变化。
    pub fn set(&mut self, name: &str, enabled: bool) -> bool {
        let key = normalize_key(name);
        if let Some(entry) = self.entries.iter_mut().find(|e| e.key == key) {
            if entry.enabled == enabled {
                return false;
            }
            entry.enabled = enabled;
            // 保留文件里的原始写法，避免每次切换都改动其它条目的格式
            true
        } else {
            self.entries.push(AddonListEntry {
                name: display_name(name),
                key,
                enabled,
            });
            true
        }
    }

    /// 按给定顺序重排条目（用于「加载优先级」）。
    ///
    /// 没出现在 `order` 里的条目保持相对顺序排在后面——`sort_by_key` 是稳定排序，
    /// 所以不会把用户原有的排版打乱。
    pub fn reorder(&mut self, order: &[String]) {
        let rank: std::collections::HashMap<String, usize> = order
            .iter()
            .enumerate()
            .map(|(index, name)| (normalize_key(name), index))
            .collect();
        self.entries
            .sort_by_key(|entry| rank.get(&entry.key).copied().unwrap_or(usize::MAX));
    }

    /// 删掉某条目（删除 MOD 时调用），返回是否真的删了。
    pub fn remove(&mut self, name: &str) -> bool {
        let key = normalize_key(name);
        let before = self.entries.len();
        self.entries.retain(|entry| entry.key != key);
        self.entries.len() != before
    }

    /// 写回磁盘。写入前会把原文件备份为 `addonlist.txt.bak`。
    pub fn save(&self) -> AppResult<()> {
        if self.existed && self.path.exists() {
            let bak = self.path.with_extension("txt.bak");
            std::fs::copy(&self.path, &bak)?;
        }

        let mut out = String::from("\"AddonList\"\n{\n");
        for entry in &self.entries {
            out.push('\t');
            out.push_str(&keyvalues::quote(&entry.name));
            out.push_str("\t\t");
            out.push_str(if entry.enabled { "\"1\"" } else { "\"0\"" });
            out.push('\n');
        }
        out.push_str("}\n");

        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let text = if self.crlf {
            out.replace('\n', "\r\n")
        } else {
            out
        };
        std::fs::write(&self.path, text)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip() {
        let dir = std::env::temp_dir().join("l4d2_addonlist_test");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(ADDONLIST_FILE);
        std::fs::write(&path, "\"AddonList\"\n{\n\t\"a.vpk\"\t\"1\"\n}\n").unwrap();

        let mut list = AddonList::load(&dir).unwrap();
        assert_eq!(list.get("a.vpk"), Some(true));
        assert_eq!(list.is_enabled("missing.vpk", true), true);

        assert!(list.set("a.vpk", false));
        assert!(list.set("b.vpk", true));
        assert!(!list.set("b.vpk", true));
        list.save().unwrap();

        let reloaded = AddonList::load(&dir).unwrap();
        assert_eq!(reloaded.get("a.vpk"), Some(false));
        assert_eq!(reloaded.get("b.vpk"), Some(true));

        std::fs::remove_dir_all(&dir).ok();
    }

    /// 游戏在 Windows 上写的是反斜杠键，扫描拿到的却是正斜杠；
    /// 这里验证两种情况都能命中同一项，且不会写出重复键。
    #[test]
    fn backslash_key_matches_forward_slash_name() {
        let dir = std::env::temp_dir().join("l4d2_addonlist_backslash_test");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(ADDONLIST_FILE);
        std::fs::write(
            &path,
            "\"AddonList\"\n{\n\t\"workshop\\3482847628.vpk\"\t\t\"1\"\n}\n",
        )
        .unwrap();

        let mut list = AddonList::load(&dir).unwrap();
        // 正斜杠、大小写不一致都要能读到
        assert_eq!(list.get("workshop/3482847628.vpk"), Some(true));
        assert_eq!(list.get("WORKSHOP/3482847628.VPK"), Some(true));

        // 关闭：命中已有条目，不应新增
        assert!(list.set("workshop/3482847628.vpk", false));
        assert!(!list.set("workshop/3482847628.vpk", false));
        assert_eq!(list.entries().len(), 1);
        list.save().unwrap();

        let text = std::fs::read_to_string(&path).unwrap();
        assert_eq!(text.matches("3482847628.vpk").count(), 1, "出现了重复键: {text}");
        assert!(text.contains("\"workshop\\3482847628.vpk\""), "原始写法被改写: {text}");
        // 原文件是 LF，保存后不应被改成 CRLF
        assert!(!text.contains('\r'), "换行风格被改动: {text:?}");

        let reloaded = AddonList::load(&dir).unwrap();
        assert_eq!(reloaded.get("workshop/3482847628.vpk"), Some(false));

        std::fs::remove_dir_all(&dir).ok();
    }
}
