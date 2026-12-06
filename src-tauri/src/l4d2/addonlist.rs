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

// 上面代码块里的 tab 是 addonlist.txt 的真实分隔符，改成空格就失真了，
// 所以这里放行 clippy 的「文档里别用 tab」。
#![allow(clippy::tabs_in_doc_comments)]

use std::path::{Path, PathBuf};

use crate::error::{AppError, AppResult};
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

    /// 文件里**明确**写着 `"0"` 的那些名字（归一化后的小写键）。
    ///
    /// 「文件在 addons 里」不等于「游戏会加载它」：条目写 0 一样不加载。自建库按
    /// addons 的实际内容推算启用状态时，要用这份名单把这些文件排除掉。
    pub fn disabled_names(&self) -> std::collections::HashSet<String> {
        self.entries
            .iter()
            .filter(|entry| !entry.enabled)
            .map(|entry| entry.key.clone())
            .collect()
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

    /// 把整库顺序同步进 addonlist：缺的条目补上（按游戏默认「启用」），再按 `order` 排序。
    ///
    /// 和 `reorder` 的区别：`reorder` 只改已有条目的先后，新下下来还没进 addonlist 的
    /// vpk 不会出现；「保存加载顺序」要的是文件里就是库里这一套完整顺序，所以得补条目。
    /// 返回文件里现在的条目数。
    pub fn sync_order(&mut self, order: &[String]) -> usize {
        for name in order {
            let key = normalize_key(name);
            if self.entries.iter().any(|entry| entry.key == key) {
                continue;
            }
            self.entries.push(AddonListEntry {
                name: display_name(name),
                key,
                // 文件里没有记录的 vpk 游戏本来就当启用，补条目时保持这个语义
                enabled: true,
            });
        }
        self.reorder(order);
        self.entries.len()
    }

    /// 清掉「文件已经不在了」的条目，返回被删掉的名字。
    ///
    /// 游戏只认 `addons/` 里真实存在的 vpk，这些条目不生效，但会在文件里越堆越多：
    /// 装过又删掉的 MOD、Steam 云同步回来的别人家的 addonlist，都会留下来。
    /// 于是出现「只启用 6 个 vpk、文件里却有 93 条全写着 1」这种看不懂的场面，
    /// 回读校验也会因为「启用条数够多」而误判成功。
    pub fn prune_missing(&mut self, existing: &[String]) -> Vec<String> {
        let alive: std::collections::HashSet<String> =
            existing.iter().map(|name| normalize_key(name)).collect();
        let mut removed = Vec::new();
        self.entries.retain(|entry| {
            if alive.contains(&entry.key) {
                true
            } else {
                removed.push(entry.name.clone());
                false
            }
        });
        removed
    }

    /// 删掉某条目（删除 MOD 时调用），返回是否真的删了。
    pub fn remove(&mut self, name: &str) -> bool {
        let key = normalize_key(name);
        let before = self.entries.len();
        self.entries.retain(|entry| entry.key != key);
        self.entries.len() != before
    }

    /// 写完回读：把文件重新解析一遍，返回（条目总数, 启用条目数）。
    ///
    /// `fs::write` 返回 Ok 只说明「这次调用没报错」，内容仍可能没落地：文件被游戏
    /// 独占、被安全软件拦写、磁盘满都可能让磁盘上还是旧的那一份。用户问的
    /// 「到底写进去了没有」只有回读一遍才答得上，所以保存后一律来这里对一次。
    pub fn verify(&self) -> AppResult<(usize, usize)> {
        let dir = self
            .path
            .parent()
            .ok_or_else(|| AppError::other("addonlist.txt 路径不正常，没法回读"))?;
        let fresh = AddonList::load(dir)?;
        Ok((
            fresh.entries.len(),
            fresh.entries.iter().filter(|entry| entry.enabled).count(),
        ))
    }

    /// 文件现在是不是只读（用来在界面上显示「已锁定」）。
    pub fn is_locked(&self) -> bool {
        std::fs::metadata(&self.path)
            .map(|m| m.permissions().readonly())
            .unwrap_or(false)
    }

    /// 打开 / 关掉只读属性。
    ///
    /// 只读是给游戏看的：它退出时会重写整个 addonlist.txt，顺序一关游戏就被冲掉。
    /// 本应用自己写之前会先解除，写完再恢复（见 `save()`）。
    pub fn lock(&self, on: bool) -> AppResult<()> {
        if !self.path.exists() {
            if !on {
                return Ok(());
            }
            return Err(AppError::other(
                "还没有 addonlist.txt：先在游戏库里调一次加载顺序，或启动一次游戏让它生成",
            ));
        }
        set_readonly(&self.path, on)
    }

    /// 写回磁盘。写入前会把原文件备份为 `addonlist.txt.bak`。
    ///
    /// 原文件是只读的时候（用户开了锁定）会先解除、写完再恢复，
    /// 否则本应用自己也写不进去。
    pub fn save(&self) -> AppResult<()> {
        let locked = self.path.exists() && self.is_locked();
        if locked {
            set_readonly(&self.path, false)?;
        }
        let result = self.save_unlocked();
        if locked {
            // 写失败也要把只读恢复回去，别留下一个「本以为锁着的」文件
            let _ = set_readonly(&self.path, true);
        }
        result
    }

    fn save_unlocked(&self) -> AppResult<()> {
        if self.existed && self.path.exists() {
            let bak = self.path.with_extension("txt.bak");
            // 上一轮的备份可能也是只读的（copy 会连权限一起复制），先清掉再写
            if bak.exists() {
                let _ = set_readonly(&bak, false);
            }
            std::fs::copy(&self.path, &bak)?;
            let _ = set_readonly(&bak, false);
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

/// 设置 / 清除文件的只读属性（Windows 上是 readonly 属性，Unix 上是去掉写位）。
fn set_readonly(path: &Path, on: bool) -> AppResult<()> {
    let meta = std::fs::metadata(path)?;
    if meta.permissions().readonly() == on {
        return Ok(());
    }
    let mut perms = meta.permissions();
    perms.set_readonly(on);
    std::fs::set_permissions(path, perms)?;
    Ok(())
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
        assert!(list.is_enabled("missing.vpk", true));

        assert!(list.set("a.vpk", false));
        assert!(list.set("b.vpk", true));
        assert!(!list.set("b.vpk", true));
        list.save().unwrap();

        let reloaded = AddonList::load(&dir).unwrap();
        assert_eq!(reloaded.get("a.vpk"), Some(false));
        assert_eq!(reloaded.get("b.vpk"), Some(true));

        std::fs::remove_dir_all(&dir).ok();
    }

    /// 文件里堆着装过又删掉的条目：按磁盘上真实存在的 vpk 清一遍。
    ///
    /// 现实里用户的 addonlist 有 93 条、addons 里只有 6 个 vpk，
    /// 界面上「启用 6 个」和文件里 93 条全写 `1` 对不上，就是这么来的。
    #[test]
    fn prune_missing_keeps_only_existing_files() {
        let dir = std::env::temp_dir().join("l4d2_addonlist_prune_test");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(ADDONLIST_FILE);
        std::fs::write(
            &path,
            "\"AddonList\"\n{\n\t\"a.vpk\"\t\"1\"\n\t\"gone.vpk\"\t\"1\"\n\t\"workshop\\b.vpk\"\t\"1\"\n}\n",
        )
        .unwrap();

        let mut list = AddonList::load(&dir).unwrap();
        let removed = list.prune_missing(&["a.vpk".to_string(), "workshop/b.vpk".to_string()]);
        assert_eq!(removed, vec!["gone.vpk".to_string()]);
        assert_eq!(list.entries().len(), 2);

        list.save().unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(!text.contains("gone.vpk"), "失效条目没清掉: {text}");
        assert!(text.contains("workshop\\b.vpk"), "正常条目被误删: {text}");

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

    /// 锁定（只读）之后本应用还得能写：写前解除、写后恢复。
    #[test]
    fn save_through_readonly_lock() {
        let dir = std::env::temp_dir().join("l4d2_addonlist_lock_test");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(ADDONLIST_FILE);
        std::fs::write(&path, "\"AddonList\"\n{\n\t\"a.vpk\"\t\"1\"\n}\n").unwrap();

        let mut list = AddonList::load(&dir).unwrap();
        assert!(!list.is_locked());
        list.set("b.vpk", true);
        list.save().unwrap();
        list.lock(true).unwrap();
        assert!(list.is_locked(), "lock(true) 之后应该是只读");

        // 重新读一遍：文件确实被锁住了
        let mut again = AddonList::load(&dir).unwrap();
        assert!(again.is_locked());
        again.set("b.vpk", false);
        again.save().expect("锁着也要能写进去（写前临时解锁）");

        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("\"b.vpk\"\t\t\"0\""), "没写进去: {text}");
        assert!(again.is_locked(), "写完没有恢复只读");

        again.lock(false).unwrap();
        assert!(!again.is_locked());
        std::fs::remove_dir_all(&dir).ok();
    }
}
