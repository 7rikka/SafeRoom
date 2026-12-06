//! 把清单推给游戏、把 MOD 装进 addons。

use super::prelude::*;

/// 「应用清单」的结果。
#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ApplyListResult {
    pub name: String,
    /// 这条清单里启用上的 MOD 数
    pub enabled: usize,
    /// 为了让它成为「独立的一份列表」而被关掉的库内 MOD 数
    pub disabled: usize,
    /// 清单里有几个文件当前库里没有（被跳过了）
    pub missing: usize,
    pub path: Option<String>,
    pub locked: bool,
    /// 这次推送进游戏的个数（只有自建库 + 要求推送时才有）
    pub pushed: usize,
    /// 推送失败的个数
    pub push_failed: usize,
    /// 清单里的、addons 里本来就有的文件（这次跳过、没有重复搬）。
    ///
    /// 和 `pushed` 分开记：跳过多少要能说清楚，不然用户看到「推送 0 个」会以为
    /// 什么都没干，实际上 addonlist 已经按清单重排过了。
    pub reused: Vec<String>,
    /// **实际**用的安装方式统计：方式 → 个数。
    ///
    /// 不能只报「设置里选的方式」—— 硬链接跨卷建不起来时会自动回退复制，
    /// 界面上还写着「硬链接」就成了误导。
    pub push_modes: Vec<(String, usize)>,
    /// 回退成别的方式的说明（最多几条，够用户看懂就行）
    ///
    /// 只放**文件名**，原因在 `push_fallback_reason`：同一批文件往往是同一个原因
    /// （没权限建符号链接），逐条重复一遍既啰嗦又占满弹窗。
    pub push_fallbacks: Vec<String>,
    /// 回退过方式的文件数（可能比 `push_fallbacks` 长，那边封顶几个）
    pub push_fallback_count: usize,
    /// 回退原因（去重，多条用「；」连）；没回退是 None
    pub push_fallback_reason: Option<String>,
    /// addonlist.txt 写完回读到的启用条数（自建库没有这个文件 → None）
    pub addonlist_entries: Option<usize>,
    /// 回读结果是否与预期一致（自建库 → None）
    pub addonlist_ok: Option<bool>,
    /// 回读失败 / 条数不符时的说明，成功时是 None
    pub addonlist_note: Option<String>,
    /// 这次顺手清掉的失效条目数（文件已经不在 addons 里的那些）。
    ///
    /// 老 addonlist 里会堆着装过又删掉的 MOD：条目还在、文件早没了。它们对游戏没影响，
    /// 但会让「只启用 6 个」和文件里 93 条全写 1 自相矛盾，所以应用清单时一并清掉。
    pub addonlist_pruned: usize,
    /// 推送前对游戏 addons 的体检结果（没推送 / 没配游戏目录时是 None）。
    ///
    /// `foreign` 非空代表这次**没有推送**：addons 里有不属于本库的文件，
    /// 进去会被清单挤掉、删掉又是在动别人的东西，只能停下来问。
    pub sweep: Option<libraries::AddonsSweep>,
}

/// 推送进度事件的负载（前端画进度条用）。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ListPushProgress {
    /// start / push / apply / done
    pub phase: String,
    pub total: usize,
    pub done: usize,
    /// 当前正在处理的文件名
    pub current: Option<String>,
    /// 这次实际用的安装方式：copy / hardlink / symlink
    pub mode: String,
    /// 本次是否真的要搬文件（游戏库 / 没配游戏目录 / 不安装时 false，只是改 addonlist）
    pub push: bool,
    /// 复制模式下的累计字节与总字节（链接模式两者都是 0）
    pub bytes_done: u64,
    pub bytes_total: u64,
}

/// 应用清单，并把清单里的 MOD 推送进游戏（自建库才真的搬文件）。
///
/// 进度走 `list://push` 事件。为什么不写成普通同步命令：推送要复制上百 MB，
/// 同步命令会把界面卡死，也就没地方画进度条了。
#[tauri::command]
pub async fn list_apply_push(
    app: AppHandle,
    library_id: Option<String>,
    id: String,
    install: bool,
    // 推送前预检后用户确认改用的方式；不传则用设置里的方式。
    // 只作用于本次推送，不写回设置文件。
    mode: Option<String>,
) -> AppResult<ApplyListResult> {
    let handle = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let state = handle.state::<AppState>();
        let mut settings = state.settings()?;
        // 用户确认改用推荐方式时覆盖本次推送；无效值忽略，仍用设置里的
        if let Some(wanted) = mode.as_deref() {
            let parsed = InstallMode::parse(wanted);
            if parsed.as_str() == wanted.trim().to_ascii_lowercase() {
                settings.install_mode = parsed.as_str().to_string();
            }
        }
        let lock = settings.addonlist_lock;
        let mut ctx = libraries::open(&settings, library_id.as_deref())?;

        let store = lists::ListStore::load(&ctx.mods_dir);
        let list = store
            .get(&id)
            .cloned()
            .ok_or_else(|| AppError::other("这个清单已经不存在了"))?;

        let all: Vec<String> = addons::list_vpks(&ctx.mods_dir)
            .into_iter()
            .map(|(name, _)| name)
            .collect();
        let present: std::collections::HashSet<String> =
            all.iter().map(|name| name.to_ascii_lowercase()).collect();

        let mut order: Vec<String> = Vec::new();
        for item in &list.mods {
            let file = item.file.replace('\\', "/");
            if present.contains(&file.to_ascii_lowercase()) && !order.contains(&file) {
                order.push(file);
            }
        }
        let missing = list.mods.len().saturating_sub(order.len());
        if order.is_empty() {
            return Err(AppError::other(format!(
                "《{}》里的 MOD 都还没下载到当前库，无法应用。请先打开清单点「校验并下载」，下载完成后再应用。",
                list.name
            )));
        }

        // 只有自建库需要「推送」：游戏库本来就是 addons 目录，写 addonlist 就够了
        let push = install && !ctx.is_game() && settings.game_dir.is_some();
        let mode = settings.install_mode().as_str().to_string();

        // 推送前先体检游戏 addons：把以前推送留下的旧副本清进回收站；
        // 碰上库里没有的文件就整单中止 —— 那既不是我们能删的，也不能让它被清单挤掉
        let mut sweep: Option<libraries::AddonsSweep> = None;
        if push {
            // 「这次要留的」按清单原文算，而不是 order：清单里引用了、但库里已经
            // 找不到的条目，addons 里那份也别顺手删掉（那可能是唯一一份）
            let keep: Vec<String> = list
                .mods
                .iter()
                .map(|item| item.file.replace('\\', "/"))
                .collect();
            let outcome = libraries::sweep_game_addons(&settings, &ctx, &all, Some(&keep))?;
            if outcome.blocked() {
                let preview = outcome
                    .foreign
                    .iter()
                    .take(3)
                    .cloned()
                    .collect::<Vec<_>>()
                    .join("、");
                logs::warn(
                    "library",
                    format!(
                        "《{}》推送中止：游戏 addons 里有 {} 个文件不属于本库（{}）",
                        list.name,
                        outcome.foreign.len(),
                        preview
                    ),
                );
                return Ok(ApplyListResult {
                    name: list.name.clone(),
                    missing,
                    locked: ctx.enabled.addonlist_locked(),
                    sweep: Some(outcome),
                    ..Default::default()
                });
            }
            if !outcome.removed.is_empty() {
                logs::cmd(
                    "library",
                    format!(
                        "推送前清理游戏 addons：{} 个旧副本已移入回收站",
                        outcome.removed.len()
                    ),
                );
            }
            sweep = Some(outcome);
        }

        // 清单里已经在 addons 里就位的那批：这次不重复搬，但 addonlist 仍要写它们。
        //
        // 判定来自刚才那次体检（同一个文件 / 体积一致），不是又比一遍。真去复制
        // 一遍 300 MB 的包、或者重建一条本来就对的链接，都是白干活；而跳过之后
        // addonlist 少写它们，才会真的把「本来就在的 MOD」从游戏里关掉。
        let reused_lower: std::collections::HashSet<String> = sweep
            .as_ref()
            .map(|s| {
                s.reused
                    .iter()
                    .map(|name| name.to_ascii_lowercase())
                    .collect()
            })
            .unwrap_or_default();
        let base_of = |file: &str| -> String {
            file.rsplit('/').next().unwrap_or(file).to_ascii_lowercase()
        };
        // 这次要真的落地的（清单顺序不变）
        let pending: Vec<String> = order
            .iter()
            .filter(|file| !reused_lower.contains(&base_of(file)))
            .cloned()
            .collect();
        let skipped = order.len().saturating_sub(pending.len());

        let bytes_total: u64 = if push && mode == "copy" {
            pending
                .iter()
                .filter_map(|file| addons::resolve_inside(&ctx.mods_dir, file).ok())
                .filter_map(|path| std::fs::metadata(path).ok())
                .map(|meta| meta.len())
                .sum()
        } else {
            0
        };

        let emit = |phase: &str, done: usize, current: Option<String>, bytes: u64| {
            let _ = handle.emit(
                "list://push",
                ListPushProgress {
                    phase: phase.to_string(),
                    total: order.len(),
                    done,
                    current,
                    mode: mode.clone(),
                    push,
                    bytes_done: bytes,
                    bytes_total,
                },
            );
        };

        let mut pushed = 0usize;
        let mut push_failed = 0usize;
        // 清单里的文件 → addons 里的实际文件名（含这次跳过的）。
        //
        // addonlist 必须写全：跳过一个「本来就在」的文件却没写进 addonlist，
        // 等于在游戏里把它关掉了，正好和「只跳过复制」的意图相反。
        let mut landed: std::collections::HashMap<String, String> =
            std::collections::HashMap::new();
        // 实际用了什么方式 + 回退原因：跨卷硬链接会自动退成复制，
        // 只报「设置里选的方式」会让用户以为跨卷硬链接成功了。
        //
        // 回退说明拆成「哪几个文件」+「一个原因」：同一个原因（比如没权限建符号
        // 链接）会命中整批文件，以前每条都拼一段「文件名：完整报错」，五条就能把
        // 结果弹窗糊成一屏路径，用户只想知道「为什么不是链接、要不要改设置」。
        let mut mode_counts: std::collections::BTreeMap<String, usize> =
            std::collections::BTreeMap::new();
        let mut fallback_files: Vec<String> = Vec::new();
        let mut fallback_reasons: Vec<String> = Vec::new();
        let mut fallback_total = 0usize;
        let mut note_install = |install: &libraries::InstallResult| {
            *mode_counts.entry(install.mode.clone()).or_insert(0) += 1;
            if let Some(reason) = &install.fallback {
                fallback_total += 1;
                if fallback_files.len() < 6 {
                    fallback_files.push(install.file_name.clone());
                }
                if !fallback_reasons.iter().any(|seen| seen == reason) {
                    fallback_reasons.push(reason.clone());
                }
            }
        };

        // start 无条件发一次：前端要拿 mode / total / push 才能先把对话框画出来，
        // 等到第一次 on_bytes 才发的话，「链接模式」和「不推送」这两种情况会一直空着。
        emit("start", 0, None, 0);

        if push {
            // 已就位的先记进 landed，后面的进度从它们之后开始算
            for file in &order {
                let base = base_of(file);
                if reused_lower.contains(&base) {
                    landed.insert(
                        base,
                        file.rsplit('/').next().unwrap_or(file).to_string(),
                    );
                }
            }

            if mode == "symlink" {
                // 符号链接：整批交给子程序，只启动一次进程
                // （以前每个文件都拉起一次 SafeRoomLink，装几十个就是几十次启动）
                emit("push", skipped, pending.first().cloned(), 0);
                let results =
                    libraries::install_many_to_game_with(&settings, &ctx, &pending, &mut |_| {});
                for (index, (file, outcome)) in results.iter().enumerate() {
                    match outcome {
                        Ok(install) => {
                            pushed += 1;
                            landed.insert(base_of(file), install.file_name.clone());
                            note_install(install);
                        }
                        Err(err) => {
                            push_failed += 1;
                            logs::warn("library", format!("推送 {file} 失败：{err}"));
                        }
                    }
                    emit("push", skipped + index + 1, Some(file.clone()), 0);
                }
            } else {
                let mut carried = 0u64;
                for (index, file) in pending.iter().enumerate() {
                    emit("push", skipped + index, Some(file.clone()), carried);
                    let mut block_total = 0u64;
                    let mut last_emit = std::time::Instant::now();
                    let mut failed: Option<AppError> = None;
                    let mut installed: Option<libraries::InstallResult> = None;
                    {
                        // 每 1MB 回调一次；节流到 120ms 一发，免得几百次事件把界面刷爆
                        let mut on_bytes = |chunk: u64| {
                            block_total = chunk;
                            if last_emit.elapsed() >= std::time::Duration::from_millis(120) {
                                last_emit = std::time::Instant::now();
                                emit(
                                    "push",
                                    skipped + index,
                                    Some(file.clone()),
                                    carried + chunk,
                                );
                            }
                        };
                        match libraries::install_to_game_with(&settings, &ctx, file, &mut on_bytes)
                        {
                            Ok(result) => installed = Some(result),
                            Err(err) => failed = Some(err),
                        }
                    }
                    match (&installed, failed) {
                        (Some(result), None) => {
                            pushed += 1;
                            landed.insert(base_of(file), result.file_name.clone());
                            note_install(result);
                        }
                        (_, Some(err)) => {
                            push_failed += 1;
                            logs::warn("library", format!("推送 {file} 失败：{err}"));
                        }
                        (None, None) => {}
                    }
                    carried += block_total;
                    emit("push", skipped + index + 1, Some(file.clone()), carried);
                }
            }
        }

        // 按清单顺序排出这次 addons 里确实可用的文件（跳过的 + 刚装上的）
        let ready_names: Vec<String> = order
            .iter()
            .filter_map(|file| landed.get(&base_of(file)).cloned())
            .collect();
        // 其中「本来就在、这次没重复搬」的那批（前端要报给用户，别让 0 个推送看着像没干活）
        let reused_names: Vec<String> = order
            .iter()
            .filter(|file| reused_lower.contains(&base_of(file)))
            .map(|file| file.rsplit('/').next().unwrap_or(file).to_string())
            .collect();

        emit("apply", order.len(), None, bytes_total);

        let outcome = ctx.enabled.apply_preset(&order, &all)?;
        let mut store = ctx.order_store();
        store.reorder(&order);
        store.save()?;

        // 推送进游戏的那批文件（含这次跳过的、本来就在的）：把清单顺序写进
        // **游戏**的 addonlist.txt。
        // 以前只有 `enable_in_game()` 逐条 append —— 条目第一次出现就钉在文件末尾，
        // 之后再调清单顺序都不写盘（值没变 → 不 save），清单里排 #2 的游戏里排最后。
        let mut pruned = outcome.pruned;
        let mut game_written: Option<usize> = None;
        if push && !ready_names.is_empty() {
            if let Some(game_dir) = settings.game_dir.as_deref() {
                match libraries::sync_game_addonlist(std::path::Path::new(game_dir), &ready_names) {
                    Ok((entries, removed)) => {
                        pruned += removed;
                        game_written = Some(entries);
                        // 写完之后按设置上锁：游戏退出时会整份重写 addonlist，
                        // 不锁的话刚写进去的顺序下次进游戏就散了。
                        if lock {
                            if let Err(err) =
                                libraries::set_game_addonlist_lock(std::path::Path::new(game_dir), true)
                            {
                                logs::warn("library", format!("锁定 addonlist.txt 失败：{err}"));
                            }
                        }
                    }
                    Err(err) => {
                        logs::warn("library", format!("写游戏 addonlist.txt 失败：{err}"));
                    }
                }
            }
        }

        // 写完立刻回读一次：`save()` 返回 Ok 不代表内容落地了（游戏独占、只读、
        // 安全软件拦写都可能让它悄悄失败）。用户要的「最后写入成功没有」就是这一步。
        let (addonlist_entries, addonlist_ok, addonlist_note) =
            if let Some(entries) = game_written {
                // 自建库推送到游戏：刚才是我们自己写的游戏文件，条目数就是回读结果
                (Some(entries), Some(true), None)
            } else {
                match ctx.enabled.verify_addonlist() {
                    Ok(Some(receipt)) => {
                        if receipt.enabled >= outcome.enabled {
                            (Some(receipt.enabled), Some(true), None)
                        } else {
                            let note = format!(
                            "addonlist.txt 里只有 {} 条启用（文件共 {} 条），预期 {} 条——文件可能被游戏或安全软件占用，没能写进去",
                            receipt.enabled, receipt.entries, outcome.enabled
                        );
                            logs::warn("library", note.clone());
                            (Some(receipt.enabled), Some(false), Some(note))
                        }
                    }
                    // 自建库：本来就没有 addonlist.txt，不算失败
                    Ok(None) => (None, None, None),
                    Err(err) => {
                        let note = format!("addonlist.txt 回读失败：{err}");
                        logs::warn("library", note.clone());
                        (None, Some(false), Some(note))
                    }
                }
            };

        if ctx.is_game() && lock {
            ctx.enabled.lock_addonlist(true)?;
        }

        let push_modes: Vec<(String, usize)> = mode_counts.into_iter().collect();
        let mode_text = if push_modes.is_empty() {
            "—".to_string()
        } else {
            push_modes
                .iter()
                .map(|(m, n)| format!("{m} {n}"))
                .collect::<Vec<_>>()
                .join("、")
        };

        let result = ApplyListResult {
            name: list.name.clone(),
            enabled: outcome.enabled,
            disabled: outcome.disabled,
            missing,
            path: ctx
                .addonlist_path()
                .map(|path| path.to_string_lossy().to_string()),
            locked: settings
                .game_dir
                .as_deref()
                .map(|dir| libraries::game_addonlist_locked(std::path::Path::new(dir)))
                .unwrap_or_else(|| ctx.enabled.addonlist_locked()),
            pushed,
            push_failed,
            reused: reused_names.clone(),
            push_modes: push_modes.clone(),
            push_fallback_count: fallback_total,
            push_fallbacks: fallback_files.clone(),
            push_fallback_reason: if fallback_reasons.is_empty() {
                None
            } else {
                Some(fallback_reasons.join("；"))
            },
            addonlist_entries,
            addonlist_ok,
            addonlist_note,
            addonlist_pruned: pruned,
            sweep,
        };

        emit("done", order.len(), None, bytes_total);
        // 日志多带一句回退原因：弹窗里只留摘要，事后翻日志能知道到底为什么没建成链接
        let fallback_note = match &result.push_fallback_reason {
            Some(reason) => format!(" · 回退 {} 个（{reason}）", result.push_fallback_count),
            None => String::new(),
        };
        logs::cmd(
            "library",
            format!(
                "应用清单《{}》· 启用 {} · 关闭 {} · 缺失 {} · 推送 {}（跳过 {} 个已在 addons·失败 {}·实际方式 {}{fallback_note}）· addonlist {}",
                result.name,
                outcome.enabled,
                outcome.disabled,
                missing,
                pushed,
                skipped,
                push_failed,
                mode_text,
                match addonlist_entries {
                    Some(n) if addonlist_ok == Some(true) => {
                        if pruned > 0 {
                            format!("写入 {n} 条（回读校验通过，清掉 {pruned} 条失效记录）")
                        } else {
                            format!("写入 {n} 条（回读校验通过）")
                        }
                    }
                    Some(n) => format!("只回读到 {n} 条（校验未通过）"),
                    None => "不涉及（自建库）".to_string(),
                }
            ),
        );
        Ok(result)
    })
    .await
    .map_err(|e| AppError::other(format!("应用清单任务异常: {e}")))?
}

/// 把自建库里的 mod 安装到游戏 addons（并启用）。
#[tauri::command]
pub async fn mod_install_to_game(
    state: State<'_, AppState>,
    library_id: Option<String>,
    file_name: String,
) -> AppResult<libraries::InstallResult> {
    let settings = state.settings()?;

    let installed = tauri::async_runtime::spawn_blocking(move || -> AppResult<libraries::InstallResult> {
        let ctx = libraries::open(&settings, library_id.as_deref())?;
        let installed = libraries::install_to_game(&settings, &ctx, &file_name)?;
        // 装完把 addonlist 对齐成「库内已装的那些，按加载顺序」：只 `enable_in_game`
        // 追加一条的话，它会永远钉在文件末尾，和列表里的顺序对不上
        library_toggle::align_addonlist(&settings, &ctx);
        Ok(installed)
    })
    .await
    .map_err(|e| AppError::other(format!("安装任务异常: {e}")))??;

    Ok(installed)
}

/// 设置「安装到游戏」的方式：copy / hardlink / symlink。
#[tauri::command]
pub fn install_mode_set(state: State<'_, AppState>, mode: String) -> AppResult<String> {
    let value = InstallMode::parse(&mode).as_str().to_string();
    state.mutate_settings(|s| s.install_mode = value.clone())?;
    Ok(value)
}

/// 推送前预检：探测当前库到游戏 addons 之间，硬链接/符号链接到底能不能用。
///
/// 前端据此在真正推送前弹确认框（指定方式不可用时推荐复制），而不是等几百个
/// 文件逐个回退完再甩一屏警告。探测不改任何设置，**不建链接也不写文件**：
/// 硬链接只比卷号，软链接只看「开发者模式」这个注册表开关。所以正常情况下是
/// 毫秒级，也不会触发安全软件对「创建链接」的拦截。
///
/// 结果缓存一分钟：同一次运行里连点几次「应用」不必每次重探，也避开杀软在
/// 受保护目录上的一次扫描把一次点击拖成好几秒。
#[tauri::command]
pub async fn install_probe(
    state: State<'_, AppState>,
    library_id: Option<String>,
) -> AppResult<libraries::InstallProbe> {
    let settings = state.settings()?;
    let key = libraries::probe_key(&settings, library_id.as_deref());
    if let Some(hit) = state.probe_cached(&key) {
        return Ok(hit);
    }
    // 预检是同步的文件系统操作，扔到阻塞线程去：慢的时候也别占着主线程
    let probe = tauri::async_runtime::spawn_blocking(move || {
        let ctx = libraries::open(&settings, library_id.as_deref())?;
        Ok::<_, AppError>(libraries::probe_install_modes(&settings, &ctx))
    })
    .await
    .map_err(|e| AppError::other(format!("预检未能完成：{e}")))??;
    state.probe_store(key, probe.clone());
    Ok(probe)
}
