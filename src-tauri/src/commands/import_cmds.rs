//! 本地 VPK 导入与 MOD 删除。

use super::prelude::*;
use super::*;

/* ---------------- 从系统拖入 VPK 导入 ---------------- */

/// 拖进来之后先「看一眼」：展开文件夹、过滤非 vpk，返回候选清单（不落盘）。
#[tauri::command]
pub async fn import_probe(
    state: State<'_, AppState>,
    library_id: Option<String>,
    paths: Vec<String>,
) -> AppResult<Vec<import::DroppedFile>> {
    let settings = state.settings()?;
    let ctx = libraries::open(&settings, library_id.as_deref())?;
    let mods_dir = ctx.mods_dir.clone();
    // 拖进来的可能是一整个文件夹：展开 + 逐个 stat 也是磁盘活，别占主线程。
    tauri::async_runtime::spawn_blocking(move || import::probe(&paths, &mods_dir))
        .await
        .map_err(|e| AppError::other(format!("导入探测异常: {e}")))?
}

/// 取消 / 完成导入后清掉压缩包解出来的临时 vpk（原压缩包不受影响）。
#[tauri::command]
pub fn import_discard() -> AppResult<()> {
    crate::import_archive::discard_sessions();
    Ok(())
}

/// 弹窗一露头就开始核对拖进来的那批 vpk：文件名主干是不是工坊 id、内容对不对得上。
///
/// 不在这里等结果：一个 190 MB 的包要问接口 + 读盘算 sha1，跑完才返回的话
/// 界面就卡在「调用中」。改成起线程，结论按文件通过 `import://verify` 推给界面，
/// 顺带把结论缓存下来给真正的入库用 —— 用户点「复制入库」时不必再核一遍。
#[tauri::command]
pub fn import_verify(
    app: AppHandle,
    state: State<'_, AppState>,
    library_id: Option<String>,
    paths: Vec<String>,
) -> AppResult<()> {
    let settings = state.settings()?;
    let ctx = libraries::open(&settings, library_id.as_deref())?;
    if ctx.is_game() {
        // 游戏库是平铺的：所有 vpk 都在 addons 根目录，建 `<id>/` 子目录游戏不扫，
        // 那边不做工坊识别，直接回「普通文件」让界面收尾。
        import::verify_none(&app, &paths);
        return Ok(());
    }
    import::verify_in_background(app, paths, settings, ctx.mods_dir.clone());
    Ok(())
}

/// 真正把选中的文件搬进库根目录，并打上「本地导入」标签。
#[tauri::command]
pub async fn import_vpks(
    app: AppHandle,
    state: State<'_, AppState>,
    library_id: Option<String>,
    paths: Vec<String>,
    mode: String,
) -> AppResult<import::ImportReport> {
    let settings = state.settings()?;
    let ctx = libraries::open(&settings, library_id.as_deref())?;
    let picking = import::ImportMode::parse(&mode);

    if state.downloads.has_active_in(&ctx.entry.id) {
        // 下载会往里写 `*.part`，这时批量搬文件容易和清扫撞上
        logs::warn("import", "库里有下载任务在进行，导入仍继续（目标文件名带后缀避让）");
    }

    // 复制 / 移动几百 MB、还要算 sha1、问接口认工坊物品，全在主线程上会把窗口钉死。
    tauri::async_runtime::spawn_blocking(move || {
        import_vpks_blocking(app, settings, ctx, paths, picking)
    })
    .await
    .map_err(|e| AppError::other(format!("导入任务异常: {e}")))?
}

fn import_vpks_blocking(
    app: AppHandle,
    settings: Settings,
    ctx: libraries::LibraryContext,
    paths: Vec<String>,
    picking: import::ImportMode,
) -> AppResult<import::ImportReport> {
    // 复制/移动一个几百 MB 的包要十几秒，中途界面得看得见进展：总体积按选中的
    // 文件先算好，进度条从 0 走到 100%（认成工坊物品的和平铺导入共用这一个 meter）。
    let total_bytes: u64 = paths
        .iter()
        .take(import::MAX_FILES)
        .filter_map(|p| std::fs::metadata(p).ok())
        .map(|m| m.len())
        .sum();
    let files = paths.len().min(import::MAX_FILES);
    let mut meter = import::ImportMeter::new(Some(&app), picking, total_bytes, files);

    // 文件名就是工坊 id 的（`3606059466.vpk`）先按工坊物品认一遍：
    // 拿 id 去问接口、算本地 sha1 和直链指纹比，对上了就以工坊 MOD 的身份入库
    // （文件夹 + 封面 + meta.json 一次补齐，不用重下）。没对上的照旧平铺导入。
    let mut report = import::ImportReport {
        mode: picking.as_str().to_string(),
        ..import::ImportReport::default()
    };
    let rest = if ctx.is_game() {
        // 游戏库是平铺的：所有 vpk 都在 addons 根目录，建 `<id>/` 子目录游戏根本不扫。
        // 那边不做工坊识别，照旧平铺导入。
        paths.clone()
    } else {
        import::adopt_workshop_items(
            &paths,
            picking,
            &settings,
            &ctx.mods_dir,
            &mut report,
            &mut meter,
        )
    };
    let flat = import::import_into(&rest, picking, &ctx.mods_dir, &mut meter);
    report.imported.extend(flat.imported);
    report.skipped.extend(flat.skipped);
    report.errors.extend(flat.errors);

    // 库级只存加载顺序了：导入的标记不再落盘。列表靠「有没有工坊 id /
    // addoninfo 来源」区分是不是本地文件，`IMPORT_TAG` 只留给老数据。

    logs::cmd(
        "import",
        format!(
            "导入 {} 个 VPK（{}，认成工坊物品 {} 个，跳过 {}，失败 {}）",
            report.imported.len(),
            report.mode,
            report.recognized.len(),
            report.skipped.len(),
            report.errors.len()
        ),
    );
    Ok(report)
}

/// 删除某个 MOD。
///
/// 文件丢进**系统回收站**（可恢复），同时清掉：启停状态（`addonlist.txt` / `.saferoom/state.json`）、
/// 加载顺序（`.saferoom/order.json`）、合集归属。**清单不动** —— 清单是用户自己
/// 排的「这一套一起进游戏」的配置，删个文件不代表想改它。返回删除后的最新 MOD 列表。
#[tauri::command]
pub async fn mod_delete(
    state: State<'_, AppState>,
    library_id: Option<String>,
    file_name: String,
) -> AppResult<Vec<ModEntry>> {
    let settings = state.settings()?;
    let ctx = libraries::open(&settings, library_id.as_deref())?;

    // 别在下载进行中删文件：并发删除容易误伤正在写入的临时文件
    if state.downloads.has_active_in(&ctx.entry.id) {
        return Err(AppError::other(format!(
            "「{}」里还有 MOD 正在下载，请等下载完成后再删除",
            ctx.entry.name
        )));
    }

    // 丢回收站（大包要真搬一份）和删完后的整库重扫都在这儿，必须离开主线程。
    tauri::async_runtime::spawn_blocking(move || delete_mod(settings, ctx, file_name))
        .await
        .map_err(|e| AppError::other(format!("删除任务异常: {e}")))?
}

fn delete_mod(
    settings: Settings,
    mut ctx: libraries::LibraryContext,
    file_name: String,
) -> AppResult<Vec<ModEntry>> {
    let path = addons::resolve_inside(&ctx.mods_dir, &file_name)?;
    if !path.exists() {
        return Err(AppError::InvalidPath(format!("文件不存在: {file_name}")));
    }

    // 第一步：把文件丢进回收站。这一步成功才算数，失败就整体失败、不动其它元数据。
    trash::delete(&path).map_err(|e| {
        AppError::other(format!(
            "无法删除文件（已尝试移入回收站）：{e}。可手动删除：{}",
            path.display()
        ))
    })?;

    // 第二步：清启停状态（游戏库改写 addonlist.txt，自建库改写 .saferoom/state.json）
    ctx.enabled.remove(&file_name);
    if let Err(e) = ctx.enabled.save() {
        // 文件已经进回收站了，这里失败只告警，不再回滚（用户能在回收站找回）
        logs::error("mods", format!("删除 MOD 后清理启停状态失败：{e}"));
    }

    // 第三步：清掉它在顺序表里的位置（标题等信息跟着文件一起没了）
    let mut order = ctx.order_store();
    order.remove(&file_name);
    order.save()?;

    // 第三点五步：addons 里那份副本也撤掉。不撤的话文件从列表里消失了、游戏却还在
    // 加载它，用户再也看不到、也关不掉，只能去 addons 目录里手动找。
    library_toggle::detach(&settings, &ctx, std::slice::from_ref(&file_name));

    // 第四步：清单**不动**。删 MOD 只动库，不替用户改清单——清单是「这一套要
    // 一起进游戏」的配置，少一个文件由用户在清单页自己看着办。真正应用清单时
    // 找不到的文件会自动跳过（`list_apply_push` 里的 missing），不会报错。
    // 合集归属照旧要摘：合集是库内结构，成员没了还挂着只会变成多余的占位。
    // 这一段拿闸口，避免和「加入合集」互相覆盖；作用域内没有 await，不会卡住异步任务。
    {
        let _write = groups::write_guard();
        let mut groups = groups::GroupStore::load(&ctx.mods_dir);
        groups.forget(&file_name);
        if let Err(e) = groups.save() {
            logs::warn("groups", format!("删除 MOD 后清理合集归属失败：{e}"));
        }
    }

    logs::cmd(
        "mods",
        format!("删除 MOD {file_name}（已移入回收站，清单未改动）"),
    );

    let (mut mods, _) = scan_library(&ctx);
    ctx.order_store().apply(&mut mods);
    Ok(mods)
}

/// 批量删除的结果：删完的库列表 + 哪些没删掉（以及原因）。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeleteManyResult {
    /// 删除后重新扫出来的库列表，前端直接拿去替换
    pub mods: Vec<ModEntry>,
    pub deleted: usize,
    /// 没删掉的，一条一句「文件名：原因」
    pub failed: Vec<String>,
    /// 这轮是彻底删除（`false` = 移入回收站）
    pub permanent: bool,
}

/// 批量删除 MOD。
///
/// `permanent` 为真时**不进回收站**，直接删文件，删掉就找不回来了（界面上必须
/// 二次确认）；为假时和单个删除一样丢进系统回收站。
///
/// 删不掉的（文件被别的程序占着、路径不合法）收集进 `failed` 里，**不回滚整批**：
/// 勾了 20 个，删掉 19 个也比一个都不动强。元数据（启停状态 / order.json /
/// 合集归属）最后统一收尾一次，不用每个文件都落一遍盘。清单不动。
#[tauri::command]
pub async fn mod_delete_many(
    state: State<'_, AppState>,
    library_id: Option<String>,
    files: Vec<String>,
    permanent: bool,
) -> AppResult<DeleteManyResult> {
    let settings = state.settings()?;
    let ctx = libraries::open(&settings, library_id.as_deref())?;

    if state.downloads.has_active_in(&ctx.entry.id) {
        return Err(AppError::other(format!(
            "「{}」里还有 MOD 正在下载，请等下载完成后再删除",
            ctx.entry.name
        )));
    }

    // 一条一条丢回收站 + 收尾整库重扫，几十个大包能动几十秒，别占主线程。
    tauri::async_runtime::spawn_blocking(move || delete_mods(settings, ctx, files, permanent))
        .await
        .map_err(|e| AppError::other(format!("批量删除任务异常: {e}")))?
}

fn delete_mods(
    settings: Settings,
    mut ctx: libraries::LibraryContext,
    files: Vec<String>,
    permanent: bool,
) -> AppResult<DeleteManyResult> {
    let mut deleted: Vec<String> = Vec::new();
    let mut failed: Vec<String> = Vec::new();
    for file in &files {
        let path = match addons::resolve_inside(&ctx.mods_dir, file) {
            Ok(path) => path,
            Err(err) => {
                failed.push(format!("{file}：{err}"));
                continue;
            }
        };
        if !path.exists() {
            failed.push(format!("{file}：文件不存在"));
            continue;
        }
        let outcome = if permanent {
            std::fs::remove_file(&path).map_err(|e| e.to_string())
        } else {
            trash::delete(&path).map_err(|e| e.to_string())
        };
        match outcome {
            Ok(()) => {
                forget_file_facts(&ctx.mods_dir, &path, file);
                if permanent {
                    // 彻底删除才顺带清空那个 MOD 自己的文件夹（封面、meta.json）：
                    // 回收站模式下这些东西用户可能还想找回，不动
                    tidy_mod_dir(&ctx.mods_dir, &path);
                }
                deleted.push(file.clone());
            }
            Err(err) => failed.push(format!(
                "{file}：{err}{}",
                if permanent {
                    ""
                } else {
                    "（可以改用「彻底删除」再试）"
                }
            )),
        }
    }

    if !deleted.is_empty() {
        for file in &deleted {
            ctx.enabled.remove(file);
        }
        if let Err(e) = ctx.enabled.save() {
            logs::warn("mods", format!("批量删除后清理启停状态失败：{e}"));
        }

        let mut order = ctx.order_store();
        {
            let _write = groups::write_guard();
            let mut groups = groups::GroupStore::load(&ctx.mods_dir);
            for file in &deleted {
                order.remove(file);
                groups.forget(file);
            }
            order.save()?;
            // 清单不动：批量删除也只清库内结构，清单里的引用留给用户自己处理
            // （应用清单时找不到的文件会自动跳过，见 `list_apply_push`）
            if let Err(e) = groups.save() {
                logs::warn("groups", format!("批量删除后清理合集归属失败：{e}"));
            }
        }

        // addons 里那些副本一起撤掉（和单个删除同一套）
        library_toggle::detach(&settings, &ctx, &deleted);

        logs::cmd(
            "mods",
            format!(
                "批量删除 {} 个 MOD（{}，{} 个失败，清单未改动）",
                deleted.len(),
                if permanent { "彻底删除" } else { "已移入回收站" },
                failed.len()
            ),
        );
    }

    let (mut mods, _) = scan_library(&ctx);
    ctx.order_store().apply(&mut mods);
    Ok(DeleteManyResult {
        mods,
        deleted: deleted.len(),
        failed,
        permanent,
    })
}

/// 删掉一个 vpk 之后，把它在 `meta.json` 里那条旧版记录也去掉。
///
/// 只清 `oldVersions` 里跟这个文件名对应的那条：顶层那套是当前版本的事实，文件夹
/// 里可能还有别的版本，不能一起抹。平铺目录（游戏库 / 库根）没有自己的 meta.json。
fn forget_file_facts(mods_dir: &Path, path: &Path, file: &str) {
    let Some(dir) = path.parent() else {
        return;
    };
    if addons::is_shared_addons_dir(dir, mods_dir) {
        return;
    }
    let Some(mut meta) = addons::read_folder_meta(path) else {
        return;
    };
    if meta.forget_file(file) {
        if let Err(err) = addons::write_folder_meta(path, &meta) {
            logs::warn("mods", format!("清 {file} 的旧版记录失败：{err}"));
        }
    }
}

/// 彻底删除后，把该 MOD 独占的文件夹里剩下的封面 / meta.json 一并清掉。
///
/// 只在「目录里剩下的都是它自己的东西」时才动手：用户往 MOD 文件夹里放了
/// 别的东西（截图、补丁）就整目录保留，绝不连带删除。
fn tidy_mod_dir(mods_dir: &Path, vpk: &Path) {
    let Some(dir) = vpk.parent() else { return };
    if dir == mods_dir {
        // 平铺布局（游戏库 / 早期自建库）：目录就是库根，绝不动
        return;
    }
    let Some(name) = dir.file_name() else { return };
    let id = name.to_string_lossy().to_string();
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    let entries: Vec<_> = entries.flatten().collect();
    let owned = |name: &str| {
        name.eq_ignore_ascii_case("meta.json")
            || name.to_ascii_lowercase().starts_with(&format!("{}.", id.to_ascii_lowercase()))
            || name.to_ascii_lowercase().starts_with("addonimage.")
    };
    if !entries
        .iter()
        .all(|e| owned(&e.file_name().to_string_lossy()))
    {
        return;
    }
    for entry in entries {
        let _ = std::fs::remove_file(entry.path());
    }
    let _ = std::fs::remove_dir(dir);
}
