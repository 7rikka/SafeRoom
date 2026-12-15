//! 把库根平铺的本地导入 MOD 整理成「每个 MOD 一个文件夹」。
//!
//! 导入新 MOD 时（`import::import_into`）已经按这个布局落盘，这里处理的是
//! 更早的版本留下来的平铺文件。搬文件只是第一步：启用状态、加载顺序、
//! 合集成员、清单条目、版本选择全都按 `fileName` 索引，必须一起换；
//! 游戏 addons 里那几个符号链接也指向旧的平铺路径，得撤掉再按新路径重建。

use super::prelude::*;
use crate::l4d2::addonlist::EnabledSource;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MigratedLocalMod {
    /// 迁移前的相对路径（`spray_pack.vpk`）
    pub old: String,
    /// 迁移后的相对路径（` spray_pack/spray_pack.vpk`）
    pub new: String,
    /// 文件夹名用的标题（addoninfo 或文件名主干）
    pub title: String,
    /// 是否从包里抽到了封面
    pub cover: bool,
}

#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OrganizeLocalReport {
    pub migrated: Vec<MigratedLocalMod>,
    /// 本来就在文件夹里、或不是本地 VPK 的，原样跳过
    pub skipped: Vec<String>,
    pub errors: Vec<String>,
}

/// 整理当前库里平铺的本地 MOD。游戏库是平铺布局（游戏只认 addons 根目录
/// 的 vpk），直接拒绝，免得把游戏目录搅乱。
#[tauri::command]
pub async fn organize_local_mods(
    app: AppHandle,
    state: State<'_, AppState>,
    library_id: Option<String>,
) -> AppResult<OrganizeLocalReport> {
    let settings = state.settings()?;
    let ctx = libraries::open(&settings, library_id.as_deref())?;
    if ctx.is_game() {
        return Err(AppError::other(
            "游戏库不能整理：游戏只认 addons 根目录下的 VPK，不能给它们建子文件夹",
        ));
    }
    // 搬大文件 + 更新一堆状态文件 + 重建游戏链接，全程离开主线程。
    tauri::async_runtime::spawn_blocking(move || {
        organize_local_mods_blocking(&app, &settings, ctx)
    })
    .await
    .map_err(|e| AppError::other(format!("整理任务异常: {e}")))?
}

fn organize_local_mods_blocking(
    app: &AppHandle,
    settings: &Settings,
    mut ctx: libraries::LibraryContext,
) -> AppResult<OrganizeLocalReport> {
    use crate::l4d2::addons;

    let mut report = OrganizeLocalReport::default();
    let mods_dir = ctx.mods_dir.clone();

    // 1) 收集库根平铺的候选 VPK。addons::list_vpks 是递归的，这里只认根目录。
    let mut candidates: Vec<(String, PathBuf)> = Vec::new();
    if let Ok(entries) = std::fs::read_dir(&mods_dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            if !crate::import::is_vpk(&path) {
                continue;
            }
            candidates.push((name, path));
        }
    }
    candidates.sort_by(|a, b| a.0.to_ascii_lowercase().cmp(&b.0.to_ascii_lowercase()));
    // 游戏库 id 命名的平铺文件本来也该在文件夹里，但那属于工坊布局，不碰。
    candidates.retain(|(name, _)| crate::import::workshop_id_of(name).is_none());

    if candidates.is_empty() {
        return Ok(report);
    }

    // 2) 先把要搬走的这些从游戏目录撤掉（旧路径的符号链接会断）。
    let old_names: Vec<String> = candidates.iter().map(|(n, _)| n.clone()).collect();
    crate::library_toggle::detach(settings, &ctx, &old_names);

    // 3) 逐个搬文件：建文件夹、提取封面、写 meta.json，记下 old → new。
    //    文件夹名避让要考虑磁盘现状和本批已经用掉的名字。
    let mut used_folders: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
    let mut mapping: Vec<(String, String, bool)> = Vec::new(); // old, new, cover
    for (old_name, src) in &candidates {
        let (title, cover) = addons::local_import_info(src);
        let stem = std::path::Path::new(old_name)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("mod");
        let folder_base = crate::import::clean_folder_name(title.as_deref().unwrap_or(stem));
        let folder_name = crate::import::unique_folder_name(&mods_dir, &folder_base, &used_folders);
        used_folders.insert(folder_name.clone());
        let dir = mods_dir.join(&folder_name);
        if let Err(err) = std::fs::create_dir_all(&dir) {
            report.errors.push(format!("{old_name}: 建文件夹失败 {err}"));
            continue;
        }
        let target = dir.join(old_name);
        if let Err(err) = move_across_device(src, &target) {
            let _ = std::fs::remove_dir(&dir);
            report.errors.push(format!("{old_name}: 移动失败 {err}"));
            continue;
        }

        let cover_name = cover.as_ref().map(|(_, ext)| format!("addonimage.{ext}"));
        if let (Some((bytes, _)), Some(name)) = (cover.as_ref(), cover_name.as_deref()) {
            if let Err(err) = std::fs::write(dir.join(name), bytes) {
                crate::logs::warn("organize", format!("写封面失败（{old_name}）：{err}"));
            }
        }
        let mut meta = addons::FolderMeta {
            title: title.clone().filter(|t| !t.is_empty()),
            cover: cover_name,
            added_at: Some(addons::now_millis()),
            ..Default::default()
        };
        let (size, mtime) = addons::file_stamp(&target);
        meta.sha1_size = Some(size);
        meta.sha1_mtime = Some(mtime);
        if let Err(err) = addons::write_folder_meta(&target, &meta) {
            crate::logs::warn("organize", format!("写 meta.json 失败（{old_name}）：{err}"));
        }

        let new_rel = format!("{folder_name}/{old_name}");
        report.migrated.push(MigratedLocalMod {
            old: old_name.clone(),
            new: new_rel.clone(),
            title: title.unwrap_or_else(|| stem.to_string()),
            cover: cover.is_some(),
        });
        mapping.push((old_name.clone(), new_rel, cover.is_some()));
    }

    if mapping.is_empty() {
        return Ok(report);
    }

    // 4) 同步所有按 fileName 索引的状态。拿写锁，避免和扫描/编辑互相覆盖。
    {
        let _g = groups::write_guard();
        let mut groups = groups::GroupStore::load(&mods_dir);
        for group in groups.snapshot().groups {
            let old_members = group.members.clone();
            let new_members: Vec<String> = old_members
                .iter()
                .map(|m| replace_name(m, &mapping).unwrap_or_else(|| m.clone()))
                .collect();
            if new_members != old_members {
                if let Err(err) = groups.set_members(&group.id, &new_members) {
                    report.errors.push(format!("更新合集「{}」失败：{err}", group.name));
                }
            }
        }
        if let Err(err) = groups.save() {
            report.errors.push(format!("保存 groups.json 失败：{err}"));
        }
    }
    {
        let _g = lists::write_guard();
        let mut lists = lists::ListStore::load(&mods_dir);
        for list in lists.all().to_vec() {
            let new_items: Vec<lists::ListItem> = list
                .mods
                .iter()
                .map(|item| {
                    let mut next = item.clone();
                    if let Some(new) = replace_name(&item.file, &mapping) {
                        next.file = new;
                    }
                    next
                })
                .collect();
            if new_items.iter().map(|i| &i.file).ne(list.mods.iter().map(|i| &i.file)) {
                if let Err(err) = lists.set_mods(&list.id, new_items) {
                    report.errors.push(format!("更新清单「{}」失败：{err}", list.name));
                }
            }
        }
        if let Err(err) = lists.save() {
            report.errors.push(format!("保存 lists.json 失败：{err}"));
        }
    }

    // 启停状态：老条目删掉、新条目按原值写回；顺序表原位替换。
    let mut ops: Vec<(String, bool)> = Vec::new();
    for (old, new, _) in &mapping {
        let was_enabled = ctx.enabled.is_enabled(old, true);
        ctx.enabled.remove(old);
        ctx.enabled.set(new, was_enabled);
        ops.push((new.clone(), was_enabled));
    }
    if let Err(err) = ctx.enabled.save() {
        report.errors.push(format!("保存 state.json 失败：{err}"));
    }
    {
        let mut order = ctx.order_store();
        for (old, new, _) in &mapping {
            order.replace(old, new);
        }
        if let Err(err) = order.save() {
            report.errors.push(format!("保存 order.json 失败：{err}"));
        }
    }

    // 版本选择（versions.json）：按 base 名记的是 picked 文件名，平铺本地 MOD 一般没有，
    // 但万一有就一起换。
    let picks = crate::mods_meta::read_picks(&mods_dir);
    for (old, new, _) in &mapping {
        for (base, picked) in picks.iter() {
            if picked.eq_ignore_ascii_case(old) {
                let stem = std::path::Path::new(new)
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or(new);
                if let Err(err) = crate::mods_meta::write_pick(&mods_dir, base, stem) {
                    report.errors.push(format!("更新版本选择失败：{err}"));
                }
            }
        }
    }

    // 5) 按新路径重建游戏目录里的符号链接（启用的才装回去）。
    let enabled_ops: Vec<(String, bool)> = ops.into_iter().filter(|(_, on)| *on).collect();
    if !enabled_ops.is_empty() {
        let mut progress = |_: &crate::library_toggle::ToggleProgress| {};
        if let Err(err) = crate::library_toggle::apply(settings, &mut ctx, &enabled_ops, &mut progress) {
            report.errors.push(format!("恢复游戏链接失败：{err}"));
        }
    }

    // 界面调用方在拿到报告后会 refresh 重扫，这里不必再扫一遍。
    let _ = app;

    logs::cmd(
        "organize",
        format!(
            "整理本地 MOD：迁移 {} 个，失败 {} 个",
            report.migrated.len(),
            report.errors.len()
        ),
    );
    Ok(report)
}

/// 把老文件名换成新文件名（统一大小写比对）。没有映射就返回 None。
fn replace_name(name: &str, mapping: &[(String, String, bool)]) -> Option<String> {
    mapping
        .iter()
        .find(|(old, _, _)| old.eq_ignore_ascii_case(name))
        .map(|(_, new, _)| new.clone())
}

/// 同盘用 rename（原子、瞬间）；跨盘退回复制 + 删除。
fn move_across_device(src: &std::path::Path, dst: &std::path::Path) -> std::io::Result<()> {
    match std::fs::rename(src, dst) {
        Ok(()) => return Ok(()),
        Err(_) => {
            std::fs::copy(src, dst)?;
            std::fs::remove_file(src)?;
            Ok(())
        }
    }
}
