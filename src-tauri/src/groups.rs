//! 库内「合集」：`<库>/.saferoom/groups.json`。
//!
//! **合集和「分类标签」不是一回事**，虽然两边都只是记了个归属：
//!
//! - 分类标签纯粹是给人看的，一个 MOD 归哪儿不影响它怎么用；
//! - 合集是「几个 VPK 合起来才算一个 MOD」。分包地图最典型：`map_p1.vpk` +
//!   `map_p2.vpk` 拆开单独加载就是缺关卡，必须一起启用、一起装、一起进清单。
//!
//! 所以合集是有语义的整体：合集本身在 MOD 库里和单个 MOD 同级（能整体加入清单、
//! 整体启停、整体推送到游戏），合集成员带「合集」标签。
//!
//! 一个 VPK **最多属于一个合集**：两个合集共用一份文件时，「整体启用」到底该听谁的
//! 就说不清了，界面上也会出现同一个文件挂两个合集标签的怪相。重复加入会自动从
//! 原来的合集里摘掉。
//!
//! ```json
//! {
//!   "version": 1,
//!   "groups": [{
//!     "id": "g1793800000000",
//!     "name": "死亡中心（3 部分）",
//!     "createdAt": 1793800000000,
//!     "source": "workshop",
//!     "collectionId": "2380405611",
//!     "members": ["workshop/111.vpk", "workshop/112.vpk"],
//!     "note": null
//!   }]
//! }
//! ```

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use crate::error::{AppError, AppResult};
use crate::mods_meta::state_dir;

/// 合集的「读-改-写」串行闸口，理由同 `lists::write_guard`：
/// 两个命令各自 load→改→save，后落盘的会把前一个的改动整份覆盖掉
/// （最典型的是删 MOD 时清合集归属，正好撞上「加入合集」）。
static WRITE_LOCK: Mutex<()> = Mutex::new(());

pub fn write_guard() -> std::sync::MutexGuard<'static, ()> {
    WRITE_LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

pub const GROUPS_FILE: &str = "groups.json";
/// 一个库最多多少个合集（和文件夹同量级：再多侧栏放不下，该用清单了）
pub const MAX_GROUPS: usize = 200;

fn now_millis() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// 统一比对键：正斜杠 + 小写（与 `ModEntry.fileName` 的规范一致）
fn key(name: &str) -> String {
    name.replace('\\', "/").to_ascii_lowercase()
}

/// 合集的来源：工坊合集下载出来的，还是用户在库里手动画出来的。
fn norm_source(source: Option<&str>) -> String {
    match source.map(str::trim) {
        Some("workshop") => "workshop".to_string(),
        _ => "manual".to_string(),
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Group {
    pub id: String,
    pub name: String,
    pub created_at: u64,
    /// workshop = 工坊合集导下来的；manual = 库里选中几个 MOD 建的
    pub source: String,
    /// 工坊合集 id（`source=workshop` 时才有），用于「回工坊看看有没有更新」
    pub collection_id: Option<String>,
    /// 合集成员：相对库根的 fileName 原样保存，顺序即加载顺序
    pub members: Vec<String>,
    /// 合集封面（工坊合集预览图 URL）。手动建的合集没有，界面上退回默认图标
    pub cover: Option<String>,
    pub note: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct GroupsFile {
    pub version: u32,
    pub groups: Vec<Group>,
}

impl GroupsFile {
    /// 某个文件属于哪个合集（返回合集 id）。
    pub fn group_of(&self, file: &str) -> Option<&str> {
        let k = key(file);
        self.groups
            .iter()
            .find(|g| g.members.iter().any(|m| key(m) == k))
            .map(|g| g.id.as_str())
    }

    /// 按 id 取一份合集（测试里断言用的读口；正式路径都是拿 id 直接改 store）。
    #[cfg(test)]
    pub fn get(&self, id: &str) -> Option<&Group> {
        self.groups.iter().find(|g| g.id == id)
    }
}

pub struct GroupStore {
    path: PathBuf,
    data: GroupsFile,
}

impl GroupStore {
    pub fn load(mods_dir: &Path) -> Self {
        let path = state_dir(mods_dir).join(GROUPS_FILE);
        let mut data = crate::fsx::read_json_or_recover::<GroupsFile, _>(&path, "groups", || {
            GroupsFile {
                version: 1,
                groups: Vec::new(),
            }
        });
        if data.version == 0 {
            data.version = 1;
        }
        // 老版本可能留下重复归属（同一文件在两个合集里）：只保留第一个，别让界面
        // 显示两个「合集」标签、也别让「整体启用」同时指两个合集。
        let mut seen = std::collections::BTreeSet::new();
        for group in data.groups.iter_mut() {
            group.members.retain(|m| {
                let k = key(m);
                !k.is_empty() && seen.insert(k)
            });
        }
        data.groups.retain(|g| !g.id.is_empty());
        Self { path, data }
    }

    /// 落盘：备份上一份 → 原子替换。
    pub fn save(&self) -> AppResult<()> {
        let text = serde_json::to_string_pretty(&self.data)
            .map_err(|e| AppError::other(format!("合集序列化失败: {e}")))?;
        if let Ok(current) = std::fs::read_to_string(&self.path) {
            if serde_json::from_str::<GroupsFile>(&current).is_ok() {
                let _ = crate::fsx::write_atomic(
                    &crate::fsx::backup_path(&self.path),
                    current.as_bytes(),
                );
            }
        }
        crate::fsx::write_atomic(&self.path, text.as_bytes())?;
        Ok(())
    }

    pub fn snapshot(&self) -> GroupsFile {
        self.data.clone()
    }

    /// 建合集。`files` 会先剔掉已在别的合集里的（一个文件只属于一个合集）。
    pub fn create(
        &mut self,
        name: &str,
        files: &[String],
        source: Option<&str>,
        collection_id: Option<&str>,
    ) -> AppResult<Group> {
        if self.data.groups.len() >= MAX_GROUPS {
            return Err(AppError::other(format!("最多只能建 {MAX_GROUPS} 个合集")));
        }
        let at = now_millis();
        // 毫秒会撞：同一毫秒连建两个会拿到同一个 id
        let mut id = format!("g{at}");
        let mut suffix = 0u32;
        while self.data.groups.iter().any(|g| g.id == id) {
            suffix += 1;
            id = format!("g{at}_{suffix}");
        }
        self.detach(files);
        let group = Group {
            id,
            name: clean_name(name)?,
            created_at: at,
            source: norm_source(source),
            collection_id: collection_id.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()),
            members: dedup_files(files),
            cover: None,
            note: None,
        };
        self.data.groups.push(group.clone());
        Ok(group)
    }

    /// 给合集挂一张封面（合集预览图）。传空字符串等于清掉。
    ///
    /// 封面只用来在列表里认人，不参与任何下载/启停逻辑，所以存的是工坊给的 URL，
    /// 不落盘成图片——合集封面变了几次也无所谓，下次打开重新拉。
    pub fn set_cover(&mut self, id: &str, cover: Option<&str>) -> AppResult<()> {
        let group = self
            .data
            .groups
            .iter_mut()
            .find(|g| g.id == id)
            .ok_or_else(|| AppError::other("合集不存在，可能已被删除"))?;
        group.cover = cover
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        Ok(())
    }

    pub fn rename(&mut self, id: &str, name: &str) -> AppResult<()> {
        let next = clean_name(name)?;
        let group = self
            .data
            .groups
            .iter_mut()
            .find(|g| g.id == id)
            .ok_or_else(|| AppError::other("合集不存在，可能已被删除"))?;
        group.name = next;
        Ok(())
    }

    /// 解散合集：只删记录，库里的 vpk 一个都不动。返回被放出来的成员数。
    pub fn remove(&mut self, id: &str) -> AppResult<usize> {
        let index = self
            .data
            .groups
            .iter()
            .position(|g| g.id == id)
            .ok_or_else(|| AppError::other("合集不存在，可能已被删除"))?;
        let removed = self.data.groups.remove(index);
        Ok(removed.members.len())
    }

    /// 整体替换成员（顺序即加载顺序）。会把这些文件从别的合集里摘掉。
    pub fn set_members(&mut self, id: &str, files: &[String]) -> AppResult<()> {
        if !self.data.groups.iter().any(|g| g.id == id) {
            return Err(AppError::other("合集不存在，可能已被删除"));
        }
        let members = dedup_files(files);
        // 只从**别的**合集里摘：本合集的成员本来就是这一批
        self.detach_except(&members, Some(id));
        let group = self
            .data
            .groups
            .iter_mut()
            .find(|g| g.id == id)
            .ok_or_else(|| AppError::other("合集不存在，可能已被删除"))?;
        group.members = members;
        Ok(())
    }

    /// 往合集里追加成员（已在合集里的跳过），返回真正加进去的个数。
    pub fn add_members(&mut self, id: &str, files: &[String]) -> AppResult<usize> {
        let current = self
            .data
            .groups
            .iter()
            .find(|g| g.id == id)
            .map(|g| g.members.clone())
            .ok_or_else(|| AppError::other("合集不存在，可能已被删除"))?;

        // 一个 MOD 只能属于一个合集，所以「加进来」不能顺手把别人的成员抽走：
        // 只要这批文件里有一个已经在别的合集里，就整批拒绝，让用户先明确地
        // 从原合集里移出来。只挡「成员凑齐」是不够的——拖 3/5 个成员进来，
        // 照样会把原合集拆残，界面上还看不出是谁干的。
        let incoming: std::collections::BTreeSet<String> =
            dedup_files(files).iter().map(|f| key(f)).collect();
        let already: std::collections::BTreeSet<String> = current.iter().map(|m| key(m)).collect();
        let mut clashes: Vec<(String, usize)> = Vec::new();
        for g in &self.data.groups {
            if g.id == id || g.members.is_empty() {
                continue;
            }
            // 已经在本合集里的成员是重复添加，前面会跳过，不算冲突
            let hit = g
                .members
                .iter()
                .filter(|m| {
                    let k = key(m);
                    incoming.contains(&k) && !already.contains(&k)
                })
                .count();
            if hit > 0 {
                clashes.push((g.name.clone(), hit));
            }
        }
        if !clashes.is_empty() {
            let total: usize = clashes.iter().map(|(_, n)| n).sum();
            let hint = "一个 MOD 只能属于一个合集；先从原合集里移出来，再单独加进来";
            let message = if clashes.len() == 1 {
                let (name, _) = &clashes[0];
                if total == 1 {
                    format!("这个 MOD 已经在合集「{name}」里了；{hint}")
                } else {
                    format!("这批 MOD 里有 {total} 个属于合集「{name}」；{hint}")
                }
            } else {
                let names = clashes
                    .iter()
                    .map(|(name, _)| format!("「{name}」"))
                    .collect::<Vec<_>>()
                    .join("、");
                format!("这批 MOD 里有 {total} 个分别属于 {names}；{hint}")
            };
            return Err(AppError::other(message));
        }

        let have: std::collections::BTreeSet<String> = current.iter().map(|m| key(m)).collect();
        let fresh: Vec<String> = dedup_files(files)
            .into_iter()
            .filter(|f| !have.contains(&key(f)))
            .collect();
        if fresh.is_empty() {
            return Ok(0);
        }
        self.detach(&fresh);
        let group = self
            .data
            .groups
            .iter_mut()
            .find(|g| g.id == id)
            .ok_or_else(|| AppError::other("合集不存在，可能已被删除"))?;
        let added = fresh.len();
        group.members.extend(fresh);
        Ok(added)
    }

    /// 把文件从合集里移出。合集因此空了就一并解散（空合集没有任何意义）。
    pub fn remove_members(&mut self, id: &str, files: &[String]) -> AppResult<()> {
        let drop: std::collections::BTreeSet<String> = files.iter().map(|f| key(f)).collect();
        let group = self
            .data
            .groups
            .iter_mut()
            .find(|g| g.id == id)
            .ok_or_else(|| AppError::other("合集不存在，可能已被删除"))?;
        group.members.retain(|m| !drop.contains(&key(m)));
        if group.members.is_empty() {
            self.data.groups.retain(|g| g.id != id);
        }
        Ok(())
    }

    /// MOD 被删除时把它从所有合集里摘掉，合集空了就解散。
    pub fn forget(&mut self, file: &str) {
        let k = key(file);
        for group in self.data.groups.iter_mut() {
            group.members.retain(|m| key(m) != k);
        }
        self.data.groups.retain(|g| !g.members.is_empty());
    }

    /// 把给定文件从**其它**合集里摘掉（一个文件只属于一个合集）。
    ///
    /// `except` 是「别动这个合集」——整体重排成员时列表里就是本合集的成员，
    /// 不排除自己的话会被摘空、进而被下面那句 retain 解散，紧接着
    /// 「合集不存在」报错（调一次合集内顺序就把合集弄没了）。
    fn detach_except(&mut self, files: &[String], except: Option<&str>) {
        let drop: std::collections::BTreeSet<String> = files.iter().map(|f| key(f)).collect();
        if drop.is_empty() {
            return;
        }
        for group in self.data.groups.iter_mut() {
            if Some(group.id.as_str()) == except {
                continue;
            }
            group.members.retain(|m| !drop.contains(&key(m)));
        }
        self.data.groups.retain(|g| {
            Some(g.id.as_str()) == except || !g.members.is_empty()
        });
    }

    fn detach(&mut self, files: &[String]) {
        self.detach_except(files, None);
    }
}

/// 去空、去重（按归一化键），保留原始写法与先后顺序。
fn dedup_files(files: &[String]) -> Vec<String> {
    let mut seen = std::collections::BTreeSet::new();
    let mut out = Vec::with_capacity(files.len());
    for file in files {
        let trimmed = file.trim();
        if trimmed.is_empty() {
            continue;
        }
        if seen.insert(key(trimmed)) {
            out.push(trimmed.replace('\\', "/"));
        }
    }
    out
}

/// 合集名不设长度上限，只要求非空。
///
/// 早先卡过 40 个字符，结果 Steam 上标题长一点的合集（`Silent Hill 1 for L4D2
/// [Fixed and Actively Supported]` 就有 42 个字符）自动建合集时被打回，文件都下好
/// 了合集却不出现。合集名只存在 `groups.json` 里、不参与路径，没有必须截短的理由；
/// 界面上合集行本来就是单行省略号，长名字撑不破布局。
fn clean_name(name: &str) -> AppResult<String> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err(AppError::other("合集名称不能为空"));
    }
    Ok(trimmed.to_string())
}

/// 自动建合集（下载完成时）用的名字：原样保留，只在没名字时逐级回退。
///
/// 和 `clean_name` 的区别是不报错——下载完成这条路径没人盯着看警告，
/// 名字有问题也该用回退值把合集结出来，而不是让整批文件散在库里。
pub fn clip_name(name: &str, fallback: &str) -> String {
    let raw = name.trim();
    let raw = if raw.is_empty() { fallback.trim() } else { raw };
    if raw.is_empty() {
        "未命名合集".to_string()
    } else {
        raw.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("l4d2_groups_{tag}_{}", now_millis()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn clip_name_keeps_long_collection_titles_whole() {
        // 这条就是踩到的真实标题：42 个字，早先被 40 字上限打回来过
        let long = "Silent Hill 1 for L4D2 [Fixed and Actively Supported]";
        assert_eq!(clip_name(long, "回退"), long);

        // 长中文名同样原样保留（不截断就不可能切出半个字符）
        let zh: String = "战".repeat(120);
        assert_eq!(clip_name(&zh, ""), zh);

        // 只去首尾空格
        assert_eq!(clip_name("  短名字 ", "回退"), "短名字");
        // 名字为空时回退到标题
        assert_eq!(clip_name("   ", "回退标题"), "回退标题");
        // 两个都空也不能建出空名合集
        assert_eq!(clip_name("", ""), "未命名合集");
    }

    #[test]
    fn clean_name_accepts_long_names() {
        let long = "Silent Hill 1 for L4D2 [Fixed and Actively Supported]";
        assert_eq!(clean_name(long).unwrap(), long);
        assert!(clean_name("   ").is_err());
    }

    #[test]
    fn creates_renames_and_disbands_groups() {
        let dir = temp_dir("crud");
        let mut store = GroupStore::load(&dir);

        let group = store
            .create(
                "  死亡中心  ",
                &["workshop/1.vpk".into(), "workshop/2.vpk".into()],
                Some("workshop"),
                Some("2380405611"),
            )
            .unwrap();
        assert_eq!(group.name, "死亡中心");
        assert_eq!(group.source, "workshop");
        assert_eq!(group.collection_id.as_deref(), Some("2380405611"));
        assert_eq!(group.members.len(), 2);

        assert!(store.create("   ", &[], None, None).is_err());

        // 同一毫秒连建两个不能撞 id
        let second = store.create("第二合集", &["a.vpk".into()], None, None).unwrap();
        assert_ne!(second.id, group.id);

        store.rename(&group.id, "改了名").unwrap();
        assert_eq!(store.snapshot().get(&group.id).unwrap().name, "改了名");

        store.save().unwrap();
        let reloaded = GroupStore::load(&dir);
        assert_eq!(reloaded.snapshot().groups.len(), 2);

        let released = store.remove(&group.id).unwrap();
        assert_eq!(released, 2);
        assert_eq!(store.snapshot().groups.len(), 1);

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_file_belongs_to_at_most_one_group() {
        let dir = temp_dir("unique");
        let mut store = GroupStore::load(&dir);
        let a = store.create("A", &["x.vpk".into(), "y.vpk".into()], None, None).unwrap();
        let b = store.create("B", &["y.vpk".into()], None, None).unwrap();

        let snap = store.snapshot();
        // y.vpk 被后建的 B 抢走，A 只剩 x.vpk
        assert_eq!(snap.get(&a.id).unwrap().members, vec!["x.vpk".to_string()]);
        assert_eq!(snap.get(&b.id).unwrap().members, vec!["y.vpk".to_string()]);
        assert_eq!(snap.group_of("y.vpk"), Some(b.id.as_str()));

        // 大小写 / 反斜杠归一之后仍算同一个文件
        store.add_members(&b.id, &["Y.VPK".into()]).unwrap();
        assert_eq!(store.snapshot().get(&b.id).unwrap().members.len(), 1);
        store.add_members(&b.id, &["z\\w.vpk".into()]).unwrap();
        assert_eq!(store.snapshot().group_of("z/w.vpk"), Some(b.id.as_str()));

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn refuses_to_nest_a_whole_group_into_another() {
        let dir = temp_dir("nested");
        let mut store = GroupStore::load(&dir);
        let a = store
            .create("分包地图", &["p1.vpk".into(), "p2.vpk".into()], None, None)
            .unwrap();
        let b = store.create("另一个合集", &["x.vpk".into()], None, None).unwrap();

        // 把 A 的全部成员塞进 B：等于让 A 整个并进 B，必须拒掉
        let err = store
            .add_members(&b.id, &["p1.vpk".into(), "p2.vpk".into()])
            .unwrap_err();
        assert!(err.to_string().contains("分包地图"), "错误里要带上合集名: {err}");

        // 只搬其中一部分也不行：原合集会被拆残，而且不容易发现
        let err = store.add_members(&b.id, &["p1.vpk".into()]).unwrap_err();
        assert!(err.to_string().contains("分包地图"), "部分成员也要报合集名: {err}");

        // 拒绝时不能有副作用：两个合集原样还在
        let snap = store.snapshot();
        assert_eq!(snap.get(&a.id).unwrap().members.len(), 2);
        assert_eq!(snap.get(&b.id).unwrap().members, vec!["x.vpk".to_string()]);

        // 先从原合集里明确移出来，再加进 B：这才是允许的路径
        store.remove_members(&a.id, &["p1.vpk".into()]).unwrap();
        store.add_members(&b.id, &["p1.vpk".into()]).unwrap();
        assert_eq!(store.snapshot().get(&b.id).unwrap().members.len(), 2);

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn nested_check_reports_every_clashing_group() {
        let dir = temp_dir("nested-many");
        let mut store = GroupStore::load(&dir);
        let a = store.create("甲合集", &["a1.vpk".into()], None, None).unwrap();
        let b = store.create("乙合集", &["b1.vpk".into()], None, None).unwrap();
        let c = store.create("目标", &["c1.vpk".into()], None, None).unwrap();

        let err = store
            .add_members(&c.id, &["a1.vpk".into(), "b1.vpk".into()])
            .unwrap_err()
            .to_string();
        assert!(err.contains("甲合集") && err.contains("乙合集"), "两个都要点名: {err}");
        assert!(err.contains("2"), "要说明冲突条数: {err}");

        // 重复添加本合集已有成员不算冲突（这里 c1 已在目标合集里）
        store.add_members(&c.id, &["c1.vpk".into()]).unwrap();
        assert_eq!(store.snapshot().get(&c.id).unwrap().members, vec!["c1.vpk".to_string()]);

        let _ = (&a, &b);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn reordering_members_keeps_the_group() {
        let dir = temp_dir("set-members");
        let mut store = GroupStore::load(&dir);
        let g = store
            .create("G", &["a.vpk".into(), "b.vpk".into()], None, None)
            .unwrap();

        // 合集内换位：列表里全是本合集成员，不能把自己摘空 / 解散
        store.set_members(&g.id, &["b.vpk".into(), "a.vpk".into()]).unwrap();
        assert_eq!(
            store.snapshot().get(&g.id).unwrap().members,
            vec!["b.vpk".to_string(), "a.vpk".to_string()]
        );

        // 换成另一批文件：原成员留在库里、只是不在合集里了
        store.set_members(&g.id, &["c.vpk".into()]).unwrap();
        assert_eq!(store.snapshot().get(&g.id).unwrap().members, vec!["c.vpk".to_string()]);

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn empty_group_is_disbanded_and_forget_cleans_up() {
        let dir = temp_dir("forget");
        let mut store = GroupStore::load(&dir);
        let g = store.create("G", &["a.vpk".into(), "b.vpk".into()], None, None).unwrap();

        store.remove_members(&g.id, &["a.vpk".into()]).unwrap();
        assert_eq!(store.snapshot().groups.len(), 1);
        // 移走最后一个成员 → 空合集自动解散
        store.remove_members(&g.id, &["b.vpk".into()]).unwrap();
        assert!(store.snapshot().groups.is_empty());

        let g2 = store.create("G2", &["c.vpk".into()], None, None).unwrap();
        store.forget("c.vpk");
        assert!(store.snapshot().get(&g2.id).is_none());

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn duplicate_membership_on_disk_is_collapsed_on_load() {
        let dir = temp_dir("dirty");
        std::fs::create_dir_all(dir.join(crate::mods_meta::STATE_DIR)).unwrap();
        let raw = serde_json::json!({
            "version": 1,
            "groups": [
                { "id": "g1", "name": "一", "members": ["a.vpk", "b.vpk"] },
                { "id": "g2", "name": "二", "members": ["A.vpk", "c.vpk"] }
            ]
        });
        std::fs::write(
            dir.join(crate::mods_meta::STATE_DIR).join(GROUPS_FILE),
            raw.to_string(),
        )
        .unwrap();

        let store = GroupStore::load(&dir);
        let snap = store.snapshot();
        assert_eq!(snap.groups[1].members, vec!["c.vpk".to_string()]);
        assert_eq!(snap.group_of("a.vpk"), Some("g1"));

        std::fs::remove_dir_all(&dir).ok();
    }
}
