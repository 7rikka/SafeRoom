//! 分组与清单（列表）维护。

use super::prelude::*;

/* ---------------- MOD 库「合集」（几个 VPK 合起来才算一个 MOD） ---------------- */

/// 合集是**连续加载**的：成员在库内顺序里必须挨着。
///
/// 建合集 / 加成员时成员是按各自老位置散在库里的（一个排第 3、一个排第 40），
/// 不并拢的话写进 `addonlist.txt` 就是「这张地图的 part1 和 part2 之间隔着十几个
/// 武器 MOD」。这里把成员收拢到合集里第一个成员的位置，块内顺序以 `groups.json`
/// 为准（那才是用户调的合集内顺序）。
pub(super) fn coalesce_group_order(ctx: &libraries::LibraryContext) {
    // 游戏库不存库级顺序：合集在那边靠 `addonlist.txt` 的条目顺序生效，
    // 这里只处理自建库的顺序表。
    if ctx.is_game() {
        return;
    }
    let blocks = group_blocks(&ctx.mods_dir);
    if blocks.is_empty() {
        return;
    }
    let mut order = ctx.order_store();
    if order.coalesce_blocks(&blocks) {
        // 顺序只是「摆法」，写盘失败不该让建合集失败
        let _ = order.save();
    }
}

/// 每个合集的成员列表（`groups.json` 里的顺序，也就是合集内加载顺序）。
pub(super) fn group_blocks(mods_dir: &std::path::Path) -> Vec<Vec<String>> {
    groups::GroupStore::load(mods_dir)
        .snapshot()
        .groups
        .into_iter()
        .map(|g| g.members)
        .collect()
}

/// 读取库里的合集。
#[tauri::command]
pub fn groups_load(
    state: State<'_, AppState>,
    library_id: Option<String>,
) -> AppResult<groups::GroupsFile> {
    let settings = state.settings()?;
    let ctx = libraries::open(&settings, library_id.as_deref())?;
    Ok(groups::GroupStore::load(&ctx.mods_dir).snapshot())
}

/// 建合集。`files` 里已在别的合集的会自动被摘走（一个 VPK 只属于一个合集）。
#[tauri::command]
pub fn group_create(
    state: State<'_, AppState>,
    library_id: Option<String>,
    name: String,
    files: Vec<String>,
    source: Option<String>,
    collection_id: Option<String>,
) -> AppResult<groups::GroupsFile> {
    let settings = state.settings()?;
    let ctx = libraries::open(&settings, library_id.as_deref())?;
    // 整个「读-改-写」都在闸口内（见 groups::write_guard）
    let _write = groups::write_guard();
    let mut store = groups::GroupStore::load(&ctx.mods_dir);
    let created = store.create(&name, &files, source.as_deref(), collection_id.as_deref())?;
    store.save()?;
    coalesce_group_order(&ctx);
    logs::cmd(
        "groups",
        format!("新建合集《{}》· {} 个文件", created.name, created.members.len()),
    );
    Ok(store.snapshot())
}

#[tauri::command]
pub fn group_rename(
    state: State<'_, AppState>,
    library_id: Option<String>,
    id: String,
    name: String,
) -> AppResult<groups::GroupsFile> {
    let settings = state.settings()?;
    let ctx = libraries::open(&settings, library_id.as_deref())?;
    // 整个「读-改-写」都在闸口内（见 groups::write_guard）
    let _write = groups::write_guard();
    let mut store = groups::GroupStore::load(&ctx.mods_dir);
    store.rename(&id, &name)?;
    store.save()?;
    Ok(store.snapshot())
}

/// 解散合集：只删记录，库里的 vpk 一个都不动。
#[tauri::command]
pub fn group_delete(
    state: State<'_, AppState>,
    library_id: Option<String>,
    id: String,
) -> AppResult<groups::GroupsFile> {
    let settings = state.settings()?;
    let ctx = libraries::open(&settings, library_id.as_deref())?;
    // 整个「读-改-写」都在闸口内（见 groups::write_guard）
    let _write = groups::write_guard();
    let mut store = groups::GroupStore::load(&ctx.mods_dir);
    let released = store.remove(&id)?;
    store.save()?;
    logs::cmd(
        "groups",
        format!("解散合集 {id}，{released} 个文件恢复独立（文件未删除）"),
    );
    Ok(store.snapshot())
}

/// 往合集里加成员（已在合集里的跳过）。
#[tauri::command]
pub fn group_add_members(
    state: State<'_, AppState>,
    library_id: Option<String>,
    id: String,
    files: Vec<String>,
) -> AppResult<groups::GroupsFile> {
    let settings = state.settings()?;
    let ctx = libraries::open(&settings, library_id.as_deref())?;
    // 整个「读-改-写」都在闸口内（见 groups::write_guard）
    let _write = groups::write_guard();
    let mut store = groups::GroupStore::load(&ctx.mods_dir);
    let added = store.add_members(&id, &files)?;
    if added > 0 {
        store.save()?;
        coalesce_group_order(&ctx);
        logs::cmd("groups", format!("合集 {id} 加入 {added} 个文件"));
    }
    Ok(store.snapshot())
}

/// 把成员移出合集（合集空了会自动解散）。
#[tauri::command]
pub fn group_remove_members(
    state: State<'_, AppState>,
    library_id: Option<String>,
    id: String,
    files: Vec<String>,
) -> AppResult<groups::GroupsFile> {
    let settings = state.settings()?;
    let ctx = libraries::open(&settings, library_id.as_deref())?;
    // 整个「读-改-写」都在闸口内（见 groups::write_guard）
    let _write = groups::write_guard();
    let mut store = groups::GroupStore::load(&ctx.mods_dir);
    store.remove_members(&id, &files)?;
    store.save()?;
    Ok(store.snapshot())
}

/// 整体替换成员（顺序即加载顺序，界面拖拽排序用）。
#[tauri::command]
pub fn group_set_members(
    state: State<'_, AppState>,
    library_id: Option<String>,
    id: String,
    files: Vec<String>,
) -> AppResult<groups::GroupsFile> {
    let settings = state.settings()?;
    let ctx = libraries::open(&settings, library_id.as_deref())?;
    // 整个「读-改-写」都在闸口内（见 groups::write_guard）
    let _write = groups::write_guard();
    let mut store = groups::GroupStore::load(&ctx.mods_dir);
    store.set_members(&id, &files)?;
    store.save()?;
    coalesce_group_order(&ctx);
    Ok(store.snapshot())
}

/* ---------------- MOD 清单 ---------------- */

/// 读取某个库的全部清单。
#[tauri::command]
pub fn lists_load(
    state: State<'_, AppState>,
    library_id: Option<String>,
) -> AppResult<Vec<lists::ModList>> {
    let settings = state.settings()?;
    let ctx = libraries::open(&settings, library_id.as_deref())?;
    Ok(lists::ListStore::load(&ctx.mods_dir).all().to_vec())
}

/// 新建清单，返回建好的那一个（前端据此直接进入编辑态）。
#[tauri::command]
pub fn list_create(
    state: State<'_, AppState>,
    library_id: Option<String>,
    name: String,
) -> AppResult<lists::ModList> {
    let settings = state.settings()?;
    let ctx = libraries::open(&settings, library_id.as_deref())?;
    // 整个「读-改-写」都在闸口内：两个清单命令同时跑会互相覆盖（见 lists::write_guard）
    let _write = lists::write_guard();
    let mut store = lists::ListStore::load(&ctx.mods_dir);
    let created = store.create(&name)?;
    store.save()?;
    logs::cmd("lists", format!("新建清单《{}》", created.name));
    Ok(created)
}

#[tauri::command]
pub fn list_rename(
    state: State<'_, AppState>,
    library_id: Option<String>,
    id: String,
    name: String,
) -> AppResult<Vec<lists::ModList>> {
    let settings = state.settings()?;
    let ctx = libraries::open(&settings, library_id.as_deref())?;
    // 整个「读-改-写」都在闸口内：两个清单命令同时跑会互相覆盖（见 lists::write_guard）
    let _write = lists::write_guard();
    let mut store = lists::ListStore::load(&ctx.mods_dir);
    store.rename(&id, &name)?;
    store.save()?;
    Ok(store.all().to_vec())
}

#[tauri::command]
pub fn list_delete(
    state: State<'_, AppState>,
    library_id: Option<String>,
    id: String,
) -> AppResult<Vec<lists::ModList>> {
    let settings = state.settings()?;
    let ctx = libraries::open(&settings, library_id.as_deref())?;
    // 整个「读-改-写」都在闸口内：两个清单命令同时跑会互相覆盖（见 lists::write_guard）
    let _write = lists::write_guard();
    let mut store = lists::ListStore::load(&ctx.mods_dir);
    store.remove(&id)?;
    store.save()?;
    // 只是删掉「引用」，库里的 vpk 不动，日志里说清楚免得用户担心
    logs::cmd("lists", format!("删除清单 {id}（库内文件未删除）"));
    Ok(store.all().to_vec())
}

/// 往清单里加 MOD（`mods` 是库内文件名）。
#[tauri::command]
pub fn list_add_mods(
    state: State<'_, AppState>,
    library_id: Option<String>,
    id: String,
    mods: Vec<lists::ListItem>,
) -> AppResult<Vec<lists::ModList>> {
    let settings = state.settings()?;
    let ctx = libraries::open(&settings, library_id.as_deref())?;
    // 整个「读-改-写」都在闸口内：两个清单命令同时跑会互相覆盖（见 lists::write_guard）
    let _write = lists::write_guard();
    let mut store = lists::ListStore::load(&ctx.mods_dir);
    let added = store.add_mods(&id, mods)?;
    store.save()?;
    logs::cmd("lists", format!("清单 {id} 新增 {added} 个 MOD"));
    Ok(store.all().to_vec())
}

#[tauri::command]
pub fn list_remove_mod(
    state: State<'_, AppState>,
    library_id: Option<String>,
    id: String,
    file: String,
) -> AppResult<Vec<lists::ModList>> {
    let settings = state.settings()?;
    let ctx = libraries::open(&settings, library_id.as_deref())?;
    // 整个「读-改-写」都在闸口内：两个清单命令同时跑会互相覆盖（见 lists::write_guard）
    let _write = lists::write_guard();
    let mut store = lists::ListStore::load(&ctx.mods_dir);
    store.remove_mod(&id, &file)?;
    store.save()?;
    Ok(store.all().to_vec())
}

/// 一次从清单里摘掉多个文件（整块移除一个合集）。
#[tauri::command]
pub fn list_remove_mods(
    state: State<'_, AppState>,
    library_id: Option<String>,
    id: String,
    files: Vec<String>,
) -> AppResult<Vec<lists::ModList>> {
    let settings = state.settings()?;
    let ctx = libraries::open(&settings, library_id.as_deref())?;
    // 整个「读-改-写」都在闸口内：两个清单命令同时跑会互相覆盖（见 lists::write_guard）
    let _write = lists::write_guard();
    let mut store = lists::ListStore::load(&ctx.mods_dir);
    let removed = store.remove_mods(&id, &files)?;
    store.save()?;
    logs::cmd("lists", format!("清单 {id} 移除 {removed} 个 MOD"));
    Ok(store.all().to_vec())
}

/// 用分享码导入清单：前端解码出名字和条目，这里只负责落盘。
#[tauri::command]
pub fn list_import(
    state: State<'_, AppState>,
    library_id: Option<String>,
    name: String,
    mods: Vec<lists::ListItem>,
) -> AppResult<lists::ModList> {
    // 前端解码时已经挡过一道，这里再校验：命令可以被直接调用，
    // 而且导入失败不该留下半份清单。
    if mods.is_empty() {
        return Err(AppError::other("分享码里没有 MOD 条目"));
    }
    if mods.len() > lists::MAX_MODS_PER_LIST {
        return Err(AppError::other(format!(
            "这份清单有 {} 个 MOD，超过单份清单上限 {} 个；请让对方拆成两份再分享",
            mods.len(),
            lists::MAX_MODS_PER_LIST
        )));
    }
    let settings = state.settings()?;
    let ctx = libraries::open(&settings, library_id.as_deref())?;
    // 整个「读-改-写」都在闸口内：两个清单命令同时跑会互相覆盖（见 lists::write_guard）
    let _write = lists::write_guard();
    let mut store = lists::ListStore::load(&ctx.mods_dir);
    let mut created = store.create(&name)?;
    store.add_mods(&created.id, mods)?;
    store.save()?;
    created = store.get(&created.id).cloned().unwrap_or(created);
    logs::cmd(
        "lists",
        format!("从分享码导入清单《{}》，{} 个 MOD", created.name, created.mods.len()),
    );
    Ok(created)
}

/// 把清单里的文件引用换成库内真实存在的文件名（防止改了名字后对不上）。
#[tauri::command]
pub fn list_prune(
    state: State<'_, AppState>,
    library_id: Option<String>,
    id: String,
) -> AppResult<Vec<lists::ModList>> {
    let settings = state.settings()?;
    let ctx = libraries::open(&settings, library_id.as_deref())?;
    // 整个「读-改-写」都在闸口内：两个清单命令同时跑会互相覆盖（见 lists::write_guard）
    let _write = lists::write_guard();
    let mut store = lists::ListStore::load(&ctx.mods_dir);
    let existing: std::collections::BTreeSet<String> = addons::list_vpks(&ctx.mods_dir)
        .into_iter()
        .map(|(name, _)| name.to_ascii_lowercase())
        .collect();
    if let Some(target) = store.get(&id).cloned() {
        let kept: Vec<lists::ListItem> = target
            .mods
            .into_iter()
            .filter(|m| existing.contains(&m.file.replace('\\', "/").to_ascii_lowercase()))
            .collect();
        store.set_mods(&id, kept)?;
        store.save()?;
    }
    Ok(store.all().to_vec())
}

/// 调整清单内条目的顺序（分享时会按这个顺序恢复）。
#[tauri::command]
pub fn list_reorder(
    state: State<'_, AppState>,
    library_id: Option<String>,
    id: String,
    files: Vec<String>,
) -> AppResult<Vec<lists::ModList>> {
    let settings = state.settings()?;
    let ctx = libraries::open(&settings, library_id.as_deref())?;
    // 整个「读-改-写」都在闸口内：两个清单命令同时跑会互相覆盖（见 lists::write_guard）
    let _write = lists::write_guard();
    let mut store = lists::ListStore::load(&ctx.mods_dir);
    store.reorder(&id, &files)?;
    store.save()?;
    Ok(store.all().to_vec())
}
