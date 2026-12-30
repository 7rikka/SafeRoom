//! MOD 列表的启用 / 禁用 —— 真的装进游戏、真的从游戏里撤掉。
//!
//! 自建库的 MOD 列表是**唯一真值**：列表里写着「启用」，addons 里就得有这份文件、
//! `addonlist.txt` 里就得有它的一条 `"1"`；写着「禁用」，两者都不该存在。
//! 所以一次开关不是改一个标记，而是：
//!
//! * 启用：走清单推送那条路 —— 按设置的方式（复制 / 硬链接 / 软连接，失败回退复制）
//!   把文件放进 `addons`，再按库内加载顺序写进 `addonlist.txt`；
//! * 禁用：把 `addons` 里那份移进回收站（软连接只摘链接本身），并把它的
//!   `addonlist.txt` 条目一起删掉 —— 那个文件只剩「加载顺序」这一个作用，
//!   禁用的家伙不该在里面留一条 `"0"`。
//!
//! 批量就是把上面这套对一批文件跑一遍：文件只搬一次、`addonlist.txt` 只重写一次。
//!
//! 和清单推送共用同一套底层（`sweep_game_addons` / `install_*` /
//! `sync_game_addonlist`），差别只在「哪些该留」这份名单是从列表状态推出来的，
//! 而不是从某份清单读出来的。

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::error::{AppError, AppResult};
use crate::l4d2::addonlist::{AddonList, EnabledSource};
use crate::l4d2::{addons, locator};
use crate::libraries::{self, LibraryContext};
use crate::settings::Settings;

/// 一个开关没做成。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ToggleFailure {
    /// 库内相对名
    pub file_name: String,
    pub message: String,
}

/// 一次启用 / 禁用的结果。
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ToggleReport {
    /// 要求启用、且现在真的在 addons 里的（库内相对名）
    pub enabled: Vec<String>,
    /// 要求禁用、且现在真的从 addons 里撤掉了的
    pub disabled: Vec<String>,
    /// 没达到要求的
    pub failed: Vec<ToggleFailure>,
    /// 这次真正搬进 addons 的个数
    pub installed: usize,
    /// 已经就位、没重复搬的个数（复制模式下这是省下的那份空间）
    pub reused: usize,
    /// 这次从 addons 撤掉的文件名
    pub removed: Vec<String>,
    /// addons 里不属于本库的文件（没动它们，只在结果里提一句）
    pub foreign: Vec<String>,
    /// 写进 `addonlist.txt` 的条目数
    pub addonlist_entries: Option<usize>,
    /// 回读校验：每个该启用的条目都在、且是 `"1"`
    pub addonlist_ok: Option<bool>,
    pub addonlist_note: Option<String>,
    /// 实际用到的落盘方式，例如 `["copy 3"]`
    pub modes: Vec<(String, usize)>,
    /// 回退成复制的个数（跨卷硬链接、没权限的软连接……）
    pub fallback_count: usize,
    /// 回退的文件名（最多几个，够说明问题就行）
    pub fallbacks: Vec<String>,
    /// 回退原因（同一批文件共用一个原因，去重后只留一句）
    pub fallback_reason: Option<String>,
}

/// 进度（事件 `mods://toggle` 的负载）。
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ToggleProgress {
    pub done: usize,
    pub total: usize,
    /// 正在处理的文件名
    pub current: Option<String>,
    /// 复制模式的累计字节 / 总字节（链接模式都是 0）
    pub bytes_done: u64,
    pub bytes_total: u64,
}

/// 库内相对名的最后一段（addons 里是平铺的）。
fn base_name(rel: &str) -> String {
    rel.rsplit(['/', '\\']).next().unwrap_or(rel).to_string()
}

fn same_size(a: &Path, b: &Path) -> bool {
    match (std::fs::metadata(a), std::fs::metadata(b)) {
        (Ok(x), Ok(y)) => x.len() == y.len(),
        _ => false,
    }
}

fn same_file(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(x), Ok(y)) => x == y,
        _ => false,
    }
}

/// `xxx_1.vpk` / `xxx_2.vpk` 这种重名副本是不是 `stem` 的（`stem` 不含 `.vpk`）。
fn is_suffixed_copy(lower: &str, stem: &str) -> bool {
    let Some(rest) = lower.strip_prefix(stem) else {
        return false;
    };
    let Some(rest) = rest.strip_prefix('_') else {
        return false;
    };
    let Some(digits) = rest.strip_suffix(".vpk") else {
        return false;
    };
    !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit())
}

/// addons 顶层里属于这个 MOD 的文件：原名 + `_1`、`_2` 副本。
fn owned_files(addons_dir: &Path, rel: &str) -> Vec<PathBuf> {
    let base = base_name(rel).to_ascii_lowercase();
    let stem = base.strip_suffix(".vpk").unwrap_or(&base).to_string();
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir(addons_dir) else {
        return out;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        let lower = name.to_ascii_lowercase();
        if lower == base || is_suffixed_copy(&lower, &stem) {
            out.push(path);
        }
    }
    out
}

/// 删掉 addons 里的一个文件。
///
/// 软连接只摘链接本身：回收站对它的处理各版本不一致，而且链接背后是库里的原件，
/// 绝不能跟着走。硬链接 / 复制出来的那份进回收站，误点了还能捞回来。
fn remove_entry(path: &Path) -> Result<(), String> {
    let is_link = std::fs::symlink_metadata(path)
        .map(|meta| meta.file_type().is_symlink())
        .unwrap_or(false);
    
    if is_link {
        std::fs::remove_file(path).map_err(|err| err.to_string())
    } else {
        trash::delete(path).map_err(|err| err.to_string())
    }
}

/// 把某个 MOD 在 addons 里的那份（连同重名副本）撤掉，返回撤掉的文件名。
fn remove_owned(addons_dir: &Path, rel: &str) -> (Vec<String>, Vec<String>) {
    let mut removed = Vec::new();
    let mut failed = Vec::new();
    for path in owned_files(addons_dir, rel) {
        let name = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or_default()
            .to_string();
        match remove_entry(&path) {
            Ok(()) => removed.push(name),
            Err(err) => failed.push(format!("{name}：{err}")),
        }
    }
    (removed, failed)
}

/// 把 addons 里「属于本库、但这次不该留着」的文件撤掉。
///
/// `known` 是库里所有 MOD 的文件名（小写），`keep` 是这次要留的。只动 `known` 里
/// 认得出来的文件 —— addons 里别人的东西（手动丢进去的、Steam 自己下的）一律不碰。
/// 返回（撤掉的文件名, [(文件名, 失败原因)]）。
fn prune_owned(
    addons_dir: &Path,
    known: &HashSet<String>,
    keep: &HashSet<String>,
) -> (Vec<String>, Vec<(String, String)>) {
    let mut removed = Vec::new();
    let mut failed = Vec::new();
    let Ok(entries) = std::fs::read_dir(addons_dir) else {
        return (removed, failed);
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if !path
            .extension()
            .and_then(|s| s.to_str())
            .map(|ext| ext.eq_ignore_ascii_case("vpk"))
            .unwrap_or(false)
        {
            continue;
        }
        let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        let lower = name.to_ascii_lowercase();
        // 认得出是本库的吗？认不出就是外来文件，不碰
        let (owned, is_copy) = match known.contains(&lower) {
            true => (true, false),
            false => {
                let stem = lower.strip_suffix(".vpk").unwrap_or(&lower);
                match stem.rfind('_') {
                    Some(cut)
                        if stem[cut + 1..].bytes().all(|b| b.is_ascii_digit())
                            && !stem[cut + 1..].is_empty()
                            && known.contains(&format!("{}.vpk", &stem[..cut])) =>
                    {
                        (true, true)
                    }
                    _ => (false, false),
                }
            }
        };
        if !owned {
            continue;
        }
        // 要留的只留正本；`_1` 这种重名副本一律清掉（游戏会把两份都加载）
        if !is_copy && keep.contains(&lower) {
            continue;
        }
        match remove_entry(&path) {
            Ok(()) => removed.push(name.to_string()),
            Err(err) => failed.push((name.to_string(), err)),
        }
    }
    (removed, failed)
}

/// 装之前先把「同名但对不上」的旧副本清掉。
///
/// 不清的话 `prepare_install` 会把新的装成 `xxx_1.vpk` —— 游戏把两份都加载，
/// 材质和脚本互相打架。体检（`sweep_game_addons`）正常会做这件事，但它在
/// addons 里有外来文件时整单停手，那时就靠这里兜一下。
fn clear_conflicts(addons_dir: &Path, mods_dir: &Path, rel: &str) {
    let src = mods_dir.join(rel);
    for path in owned_files(addons_dir, rel) {
        if same_file(&src, &path) || same_size(&src, &path) {
            continue;
        }
        if let Err(err) = remove_entry(&path) {
            crate::logs::warn("library", format!("清理旧副本失败：{err}"));
        }
    }
}

/// addons 里此刻「真的装着」的库内文件，按库内加载顺序排好（给 addonlist 用）。
fn installed_in_order(
    ctx: &LibraryContext,
    all: &[String],
    installed: &libraries::InstalledAddons,
) -> Vec<String> {
    let names: Vec<String> = all
        .iter()
        // 只看文件在不在：addonlist 马上就要被整份重写，旧条目里的 0/1 不作数
        .filter(|rel| installed.has_file(rel))
        .map(|rel| base_name(rel))
        .collect();
    // 顺序表里记的是库内相对名，平铺的库（绝大多数）与 addons 里的文件名一致
    ctx.order_store().sort_names(&names)
}

/// 按 ops 里要求的最终状态，把游戏 addons 和 `addonlist.txt` 调成一致。
///
/// `ops` 是 `(库内相对名, 想不想要)`，只放**状态要变**的那几条；其余文件的状态
/// 从磁盘现状推出来（`InstalledAddons`），不需要前端逐条告诉后端。
pub fn apply(
    settings: &Settings,
    ctx: &mut LibraryContext,
    ops: &[(String, bool)],
    on_progress: &mut dyn FnMut(&ToggleProgress),
) -> AppResult<ToggleReport> {
    let game_dir = settings.game_dir.clone().ok_or_else(|| {
        AppError::other(
            "还没有设置游戏目录：列表里的「启用」要真的把文件放进游戏 addons，\
             先到设置里选一次 Left 4 Dead 2 的安装目录",
        )
    })?;
    let loc = locator::validate(Path::new(&game_dir))
        .ok_or_else(|| AppError::InvalidPath("游戏目录已失效，请重新设置".to_string()))?;
    let addons_dir = PathBuf::from(&loc.addons_dir);

    let mut report = ToggleReport::default();
    let all: Vec<String> = addons::list_vpks(&ctx.mods_dir)
        .into_iter()
        .map(|(name, _)| name)
        .collect();
    // 前端传来的名字可能带反斜杠、大小写也可能不一样：先对齐成库里的写法
    let index: std::collections::HashMap<String, String> = all
        .iter()
        .map(|rel| (rel.replace('\\', "/").to_ascii_lowercase(), rel.clone()))
        .collect();

    let mut wanted: Vec<(String, bool)> = Vec::new();
    for (file, want) in ops {
        match index.get(&file.replace('\\', "/").to_ascii_lowercase()) {
            Some(rel) => {
                if !wanted.iter().any(|(seen, _)| seen == rel) {
                    wanted.push((rel.clone(), *want));
                }
            }
            None => report.failed.push(ToggleFailure {
                file_name: file.clone(),
                message: "库里找不到这个文件（可能刚被删掉或改名）".to_string(),
            }),
        }
    }
    if wanted.is_empty() {
        return Ok(report);
    }

    // 同一份 MOD 的多版本只能有**一份**在游戏里：要求启用哪一份，就把同组的其余
    // 撤掉；要求禁用，就整组撤掉。少了这一步就会留下「列表里写着禁用、游戏里还在
    // 加载旧版」的状态——界面说关着、旧版却在跑，用户只能进游戏才发现。
    //
    // 只补「同组其余 = 不要」，前端明确点名的几条原样保留（点名优先）：批量启用
    // 时两边都会点名，不能让补出来的那条把用户要的那条盖掉。
    let mut seen: HashSet<String> = wanted.iter().map(|(rel, _)| rel.clone()).collect();
    let mut implied: Vec<(String, bool)> = Vec::new();
    for (rel, _) in &wanted {
        let base = addons::version_base(rel);
        for other in &all {
            if other != rel && addons::version_base(other) == base && seen.insert(other.clone()) {
                implied.push((other.clone(), false));
            }
        }
    }
    wanted.extend(implied);

    let before = libraries::installed_addons(settings, &ctx.mods_dir)
        .ok_or_else(|| AppError::other("读不到游戏 addons 目录"))?;

    // 想要的状态 = 现在装着的 - 要禁用的 + 要启用的
    let mut desired: Vec<String> = all
        .iter()
        .filter(|rel| before.is_enabled(rel, false))
        .cloned()
        .collect();
    for (rel, want) in &wanted {
        let at = desired.iter().position(|name| name == rel);
        match (want, at) {
            (true, None) => desired.push(rel.clone()),
            (false, Some(position)) => {
                desired.remove(position);
            }
            _ => {}
        }
    }

    // 1) 先把「不该在 addons 里」的撤掉：这次要禁用的，加上早就该走却没走的残留。
    //
    //    这一步单独做、不指望体检：`sweep_game_addons` 在 addons 里有外来文件时会
    //    整单停手（那是别人的东西，不能动），而「点了禁用文件却还在」是用户一眼就
    //    能看出来的失败。扫一遍 addons 按文件名归到库里的条目上，只动自己的。
    let known: HashSet<String> = all
        .iter()
        .map(|rel| base_name(rel).to_ascii_lowercase())
        .collect();
    let keep: HashSet<String> = desired
        .iter()
        .map(|rel| base_name(rel).to_ascii_lowercase())
        .collect();
    let (removed, failed) = prune_owned(&addons_dir, &known, &keep);
    report.removed.extend(removed);
    for (name, message) in failed {
        report.failed.push(ToggleFailure {
            file_name: name,
            message,
        });
    }

    // 2) 体检：清掉和库里那份对不上的旧副本，顺便找出「已经就位」的那批。
    //    有外来文件时它不会动手（那是别人的东西），这里照常往下走。
    let sweep = libraries::sweep_game_addons(settings, ctx, &all, Some(&desired))?;
    report.removed.extend(sweep.removed.clone());
    report.foreign = sweep.foreign.clone();
    for name in &sweep.failed {
        report.failed.push(ToggleFailure {
            file_name: name.clone(),
            message: "清理旧副本失败（文件可能被游戏占着）".to_string(),
        });
    }

    let reused_lower: HashSet<String> = sweep
        .reused
        .iter()
        .map(|name| name.to_ascii_lowercase())
        .collect();
    let pending: Vec<String> = desired
        .iter()
        .filter(|rel| !reused_lower.contains(&base_name(rel).to_ascii_lowercase()))
        .cloned()
        .collect();
    report.reused = desired.len().saturating_sub(pending.len());

    // 3) 该装的装上（和清单推送同一套：链接批量、复制带进度）
    let mode = settings.install_mode().as_str().to_string();
    let bytes_total: u64 = if mode == "copy" {
        pending
            .iter()
            .filter_map(|rel| std::fs::metadata(ctx.mods_dir.join(rel)).ok())
            .map(|meta| meta.len())
            .sum()
    } else {
        0
    };
    let total = pending.len();
    let mut carried = 0u64;

    if mode == "symlink" && !pending.is_empty() {
        on_progress(&ToggleProgress {
            done: 0,
            total,
            current: pending.first().cloned(),
            bytes_done: 0,
            bytes_total,
        });
        for (index, (rel, outcome)) in
            libraries::install_many_to_game_with(settings, ctx, &pending, &mut |_| {})
                .iter()
                .enumerate()
        {
            match outcome {
                Ok(install) => {
                    report.installed += 1;
                    note_install(&mut report, install);
                }
                Err(err) => {
                    report.failed.push(ToggleFailure {
                        file_name: rel.clone(),
                        message: err.to_string(),
                    });
                    crate::logs::warn("library", format!("启用 {rel} 失败：{err}"));
                }
            }
            on_progress(&ToggleProgress {
                done: index + 1,
                total,
                current: Some(rel.clone()),
                bytes_done: 0,
                bytes_total,
            });
        }
    } else {
        for (index, rel) in pending.iter().enumerate() {
            clear_conflicts(&addons_dir, &ctx.mods_dir, rel);
            on_progress(&ToggleProgress {
                done: index,
                total,
                current: Some(rel.clone()),
                bytes_done: carried,
                bytes_total,
            });
            let mut block = 0u64;
            let mut last = std::time::Instant::now();
            let mut hook = |bytes: u64| {
                block = bytes;
                // 每 1MB 一次回调，节流到 120ms 一发，别把事件通道灌满
                if last.elapsed() >= std::time::Duration::from_millis(120) {
                    last = std::time::Instant::now();
                    on_progress(&ToggleProgress {
                        done: index,
                        total,
                        current: Some(rel.clone()),
                        bytes_done: carried + bytes,
                        bytes_total,
                    });
                }
            };
            match libraries::install_to_game_with(settings, ctx, rel, &mut hook) {
                Ok(install) => {
                    report.installed += 1;
                    note_install(&mut report, &install);
                }
                Err(err) => {
                    report.failed.push(ToggleFailure {
                        file_name: rel.clone(),
                        message: err.to_string(),
                    });
                    crate::logs::warn("library", format!("启用 {rel} 失败：{err}"));
                }
            }
            carried += block;
            on_progress(&ToggleProgress {
                done: index + 1,
                total,
                current: Some(rel.clone()),
                bytes_done: carried,
                bytes_total,
            });
        }
    }

    // 4) 回读真实状态，把 addonlist.txt 重写成「正好是启用的这些」
    let after = libraries::installed_addons(settings, &ctx.mods_dir)
        .ok_or_else(|| AppError::other("读不到游戏 addons 目录"))?;
    let in_order = installed_in_order(ctx, &all, &after);
    match libraries::sync_game_addonlist(Path::new(&game_dir), &in_order) {
        Ok((entries, _)) => {
            report.addonlist_entries = Some(entries);
            // 回读校验：`save()` 返回 Ok 不代表内容落地了（游戏独占、只读、杀软拦写）
            let l4d2_dir = addons_dir
                .parent()
                .map(|p| p.to_path_buf())
                .ok_or_else(|| AppError::other("addons 目录结构异常"))?;
            match AddonList::load(&l4d2_dir) {
                Ok(list) => {
                    let missing: Vec<&String> = in_order
                        .iter()
                        .filter(|name| list.get(name) != Some(true))
                        .collect();
                    if missing.is_empty() {
                        report.addonlist_ok = Some(true);
                    } else {
                        report.addonlist_ok = Some(false);
                        let note = format!(
                            "addonlist.txt 里这 {} 条没写成启用：{}",
                            missing.len(),
                            missing
                                .iter()
                                .take(3)
                                .map(|name| name.as_str())
                                .collect::<Vec<_>>()
                                .join("、")
                        );
                        crate::logs::warn("library", note.clone());
                        report.addonlist_note = Some(note);
                    }
                }
                Err(err) => {
                    report.addonlist_ok = Some(false);
                    report.addonlist_note = Some(format!("addonlist.txt 回读失败：{err}"));
                }
            }
        }
        Err(err) => {
            crate::logs::warn("library", format!("写 addonlist.txt 失败：{err}"));
            report.addonlist_ok = Some(false);
            report.addonlist_note = Some(format!("写 addonlist.txt 失败：{err}"));
        }
    }

    // 5) 逐个交代：要求的状态到底成没成。
    //
    // 以「刚写进 addonlist 的那份名单」为准：文件在 addons 里 + 条目是 "1" 才算启用。
    // addonlist 没写成时才退回看 addons 里的文件（这种情况下条目可能残留着 "0"）。
    let written: Option<HashSet<String>> = if report.addonlist_ok == Some(true) {
        Some(
            in_order
                .iter()
                .map(|name| name.to_ascii_lowercase())
                .collect(),
        )
    } else {
        None
    };
    for (rel, want) in &wanted {
        let now = match &written {
            Some(set) => set.contains(&base_name(rel).to_ascii_lowercase()),
            None => after.is_enabled(rel, false),
        };
        if now == *want {
            if *want {
                report.enabled.push(rel.clone());
            } else {
                report.disabled.push(rel.clone());
            }
        } else if !report.failed.iter().any(|item| &item.file_name == rel) {
            report.failed.push(ToggleFailure {
                file_name: rel.clone(),
                message: if *want {
                    "没能装进 addons".to_string()
                } else {
                    "没能从 addons 撤掉（文件可能被游戏占着）".to_string()
                },
            });
        }
    }

    // 6) 库内那份启停记录跟着走：留着的是「没配游戏目录」时的回落，不是真值
    for (rel, want) in &wanted {
        ctx.enabled.set(rel, *want);
    }
    if let Err(err) = ctx.enabled.save() {
        crate::logs::warn("library", format!("写库内启停记录失败：{err}"));
    }

    crate::logs::cmd(
        "library",
        format!(
            "列表启停：启用 {}、禁用 {}、装 {}、复用 {}、撤掉 {}",
            report.enabled.len(),
            report.disabled.len(),
            report.installed,
            report.reused,
            report.removed.len()
        ),
    );

    Ok(report)
}

/// 记一次安装实际用了什么方式、有没有回退。
fn note_install(report: &mut ToggleReport, install: &libraries::InstallResult) {
    let mut found = false;
    for (mode, count) in report.modes.iter_mut() {
        if mode == &install.mode {
            *count += 1;
            found = true;
            break;
        }
    }
    if !found {
        report.modes.push((install.mode.clone(), 1));
    }
    if let Some(reason) = &install.fallback {
        report.fallback_count += 1;
        if report.fallbacks.len() < 6 {
            report.fallbacks.push(install.file_name.clone());
        }
        if report.fallback_reason.is_none() {
            report.fallback_reason = Some(reason.clone());
        }
    }
}

/// 游戏库（库目录本身就是 addons）的启停：只改 `addonlist.txt`。
///
/// 这一支没有物理搬运可言（库目录就是 addons），禁用一个 MOD 不能把文件删掉，
/// 否则等于从库里删掉它。所以这里写 `0`，文件留着。
///
/// 放在这里而不是留在 `commands::mods`：下载完自动启用也要用同一套判定，
/// 两处各写一份迟早会出现「手点一下是启用、自动跑完却没启用」这种对不上的结果。
pub fn toggle_in_game(
    ctx: &mut LibraryContext,
    files: &[String],
    enabled: bool,
) -> AppResult<ToggleReport> {
    let mut report = ToggleReport::default();

    // 同一份 MOD 的几个版本只能有一份是 `"1"`：这里把同组的其余一律写 0。
    // 游戏库没有「搬文件」这一步可做，互斥只能落在 addonlist 上，否则两份同时是 1，
    // 游戏会把新旧两版各加载一次，冲突文件谁覆盖谁全看加载顺序。
    let mut targets: Vec<(String, bool)> = files.iter().map(|f| (f.clone(), enabled)).collect();
    let mut seen: HashSet<String> = files.iter().cloned().collect();
    let all: Vec<String> = addons::list_vpks(&ctx.mods_dir)
        .into_iter()
        .map(|(name, _)| name)
        .collect();
    for file in files {
        let base = addons::version_base(file);
        for other in &all {
            if addons::version_base(other) == base && seen.insert(other.clone()) {
                targets.push((other.clone(), false));
            }
        }
    }

    for (file, want) in &targets {
        addons::resolve_inside(&ctx.mods_dir, file)?;
        if !ctx.enabled.set(file, *want) {
            // 已经是这个值：不写盘，但结果里照样算它到位了
            continue;
        }
    }
    ctx.enabled.save()?;

    for (file, want) in &targets {
        if ctx.enabled.is_enabled(file, true) == *want {
            if *want {
                report.enabled.push(file.clone());
            } else {
                report.disabled.push(file.clone());
            }
        } else {
            report.failed.push(ToggleFailure {
                file_name: file.clone(),
                message: "addonlist.txt 没写进去（文件可能被游戏或安全软件占着）".to_string(),
            });
        }
    }

    // 回读校验：save() 返回 Ok 不代表内容落地了
    match ctx.enabled.verify_addonlist() {
        Ok(Some(receipt)) => {
            report.addonlist_entries = Some(receipt.entries);
            report.addonlist_ok = Some(true);
        }
        Ok(None) => {}
        Err(err) => {
            report.addonlist_ok = Some(false);
            report.addonlist_note = Some(format!("addonlist.txt 回读失败：{err}"));
        }
    }

    crate::logs::cmd(
        "library",
        format!(
            "游戏库启停：{} {} 个文件",
            if enabled { "启用" } else { "禁用" },
            files.len()
        ),
    );
    Ok(report)
}

/// 把 `addonlist.txt` 对齐成「库内此刻真的装着的那些，按加载顺序」。
///
/// 「安装到游戏」这种单条动作也要走一遍，否则它写的条目会一直钉在文件末尾，
/// 和列表里的加载顺序对不上。
///
/// 返回写进去的条目数（没写 / 写失败都是 `None`）——「保存加载顺序」那个命令要用它
/// 告诉用户到底写了几条。
pub fn align_addonlist(settings: &Settings, ctx: &LibraryContext) -> Option<usize> {
    if ctx.is_game() {
        return None;
    }
    let game_dir = settings.game_dir.as_deref()?;
    let all: Vec<String> = addons::list_vpks(&ctx.mods_dir)
        .into_iter()
        .map(|(name, _)| name)
        .collect();
    let installed = libraries::installed_addons(settings, &ctx.mods_dir)?;
    let in_order = installed_in_order(ctx, &all, &installed);
    match libraries::sync_game_addonlist(Path::new(game_dir), &in_order) {
        Ok((entries, _)) => Some(entries),
        Err(err) => {
            crate::logs::warn("library", format!("重写 addonlist.txt 失败：{err}"));
            None
        }
    }
}

/// 游戏目录里那份 `addonlist.txt` 的路径（没配游戏目录就是 `None`）。
///
/// 自建库自己是没有 addonlist 的，真正决定加载顺序的是游戏目录那一份，
/// 界面要显示「写到哪儿了」就得拿这个。
pub fn game_addonlist_path(settings: &Settings) -> Option<PathBuf> {
    let game_dir = settings.game_dir.as_deref()?;
    let path = Path::new(game_dir)
        .join("left4dead2")
        .join("addonlist.txt");
    path.exists().then_some(path)
}

/// MOD 从库里删掉之后，把它在 addons 里的那份也撤掉，并把 addonlist 对齐。
///
/// 不撤的话，文件从列表里消失了、游戏却还在加载它 —— 用户再也看不到、也关不掉，
/// 只能去 addons 目录里手动找。失败只记日志：库里的文件已经进回收站了，
/// 这里报错也没法回滚，不该把删除本身判失败。
pub fn detach(settings: &Settings, ctx: &LibraryContext, files: &[String]) {
    // 游戏库本身就是 addons：文件已经跟着删除动作一起没了，这里再「重写 addonlist
    // 只留启用的」会把用户在游戏内菜单里关掉的条目全翻成启用，什么都不动才对
    if ctx.is_game() {
        return;
    }
    let Some(game_dir) = settings.game_dir.as_deref() else {
        return;
    };
    let Some(loc) = locator::validate(Path::new(game_dir)) else {
        return;
    };
    let addons_dir = PathBuf::from(&loc.addons_dir);

    for file in files {
        let (removed, failed) = remove_owned(&addons_dir, file);
        if !removed.is_empty() {
            crate::logs::info(
                "library",
                format!("删除 MOD 时一并撤掉 addons 里的副本：{}", removed.join("、")),
            );
        }
        for message in failed {
            crate::logs::warn("library", format!("撤掉 addons 副本失败：{message}"));
        }
    }

    align_addonlist(settings, ctx);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::{LibraryEntry, LibraryKind};

    fn setup(tag: &str) -> (PathBuf, PathBuf, Settings, LibraryContext) {
        let dir = std::env::temp_dir().join(format!(
            "l4d2_toggle_{tag}_{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let addons = dir.join("game").join("left4dead2").join("addons");
        std::fs::create_dir_all(&addons).unwrap();
        let lib = dir.join("lib");
        std::fs::create_dir_all(&lib).unwrap();

        let settings = Settings {
            game_dir: Some(dir.join("game").to_string_lossy().to_string()),
            install_mode: "copy".to_string(),
            libraries: vec![LibraryEntry {
                id: "test".to_string(),
                name: "测试库".to_string(),
                path: lib.to_string_lossy().to_string(),
                kind: LibraryKind::Folder,
                game_dir: None,
                created_at: 0,
            }],
            active_library_id: Some("test".to_string()),
            ..Default::default()
        };

        let ctx = libraries::open(&settings, None).unwrap();
        (dir, addons, settings, ctx)
    }

    fn write_mod(lib: &Path, name: &str, body: &[u8]) {
        std::fs::write(lib.join(name), body).unwrap();
    }

    /// 启用：文件进 addons，addonlist 里有一条 "1"。
    #[test]
    fn enable_installs_file_and_writes_addonlist() {
        let (dir, addons, settings, mut ctx) = setup("enable");
        write_mod(&ctx.mods_dir, "a.vpk", b"aaa");

        let report = apply(
            &settings,
            &mut ctx,
            &[("a.vpk".to_string(), true)],
            &mut |_| {},
        )
        .unwrap();

        assert_eq!(report.installed, 1);
        assert_eq!(report.enabled, vec!["a.vpk".to_string()]);
        assert!(addons.join("a.vpk").is_file());

        let text = std::fs::read_to_string(dir.join("game/left4dead2/addonlist.txt")).unwrap();
        assert!(text.contains("\"a.vpk\""), "addonlist 里没有这条: {text}");
        assert!(text.contains("\"1\""), "没写成启用: {text}");
        assert_eq!(report.addonlist_ok, Some(true));

        std::fs::remove_dir_all(&dir).ok();
    }

    /// 禁用：文件从 addons 撤掉，addonlist 里那条也一起没了（只留启用的记录）。
    #[test]
    fn disable_removes_file_and_entry() {
        let (dir, addons, settings, mut ctx) = setup("disable");
        write_mod(&ctx.mods_dir, "a.vpk", b"aaa");
        write_mod(&ctx.mods_dir, "b.vpk", b"bbb");

        apply(
            &settings,
            &mut ctx,
            &[
                ("a.vpk".to_string(), true),
                ("b.vpk".to_string(), true),
            ],
            &mut |_| {},
        )
        .unwrap();
        assert!(addons.join("a.vpk").is_file());

        let report = apply(
            &settings,
            &mut ctx,
            &[("a.vpk".to_string(), false)],
            &mut |_| {},
        )
        .unwrap();

        assert_eq!(report.disabled, vec!["a.vpk".to_string()]);
        assert!(!addons.join("a.vpk").exists(), "文件没撤掉");
        // b 还在，不该被连带撤掉
        assert!(addons.join("b.vpk").is_file(), "b 被误删了");

        let text = std::fs::read_to_string(dir.join("game/left4dead2/addonlist.txt")).unwrap();
        assert!(!text.contains("\"a.vpk\""), "禁用后还留着条目: {text}");
        assert!(text.contains("\"b.vpk\""), "b 的条目被误删: {text}");

        // 再扫一遍：a 是禁用、b 是启用 —— 界面读的就是这个
        let after = libraries::installed_addons(&settings, &ctx.mods_dir).unwrap();
        assert!(!after.is_enabled("a.vpk", false));
        assert!(after.is_enabled("b.vpk", false));

        std::fs::remove_dir_all(&dir).ok();
    }

    /// addonlist 里残留的 "0" 会被纠正成 "1"：列表说启用，游戏就得加载。
    #[test]
    fn enabling_overrides_stale_zero() {
        let (dir, addons, settings, mut ctx) = setup("stale");
        write_mod(&ctx.mods_dir, "a.vpk", b"aaa");
        let l4d2 = dir.join("game/left4dead2");
        std::fs::write(
            l4d2.join("addonlist.txt"),
            "\"AddonList\"\n{\n\t\"a.vpk\"\t\t\"0\"\n}\n",
        )
        .unwrap();
        // 文件已经躺在 addons 里（复制出来的旧副本，体积一致 → 认作已就位）
        std::fs::copy(ctx.mods_dir.join("a.vpk"), addons.join("a.vpk")).unwrap();

        let report = apply(
            &settings,
            &mut ctx,
            &[("a.vpk".to_string(), true)],
            &mut |_| {},
        )
        .unwrap();
        assert_eq!(report.reused, 1, "已经就位的不该重复搬");
        assert!(report.failed.is_empty(), "{:?}", report.failed);

        let text = std::fs::read_to_string(l4d2.join("addonlist.txt")).unwrap();
        assert!(text.contains("\"1\""), "残留的 0 没纠正: {text}");

        std::fs::remove_dir_all(&dir).ok();
    }

    /// 批量：一次装多个、一次重写 addonlist，顺序按库内加载顺序。
    #[test]
    fn batch_enable_keeps_library_order() {
        let (dir, addons, settings, mut ctx) = setup("batch");
        for name in ["a.vpk", "b.vpk", "c.vpk"] {
            write_mod(&ctx.mods_dir, name, name.as_bytes());
        }

        let report = apply(
            &settings,
            &mut ctx,
            &[
                ("a.vpk".to_string(), true),
                ("b.vpk".to_string(), true),
                ("c.vpk".to_string(), true),
            ],
            &mut |_| {},
        )
        .unwrap();

        assert_eq!(report.installed, 3);
        assert_eq!(report.enabled.len(), 3);
        for name in ["a.vpk", "b.vpk", "c.vpk"] {
            assert!(addons.join(name).is_file(), "{name} 没装上");
        }

        // 库内顺序先排 a、c、b，addonlist 就该按这个来
        let mut order = ctx.order_store();
        order.reorder(&["a.vpk".to_string(), "c.vpk".to_string(), "b.vpk".to_string()]);
        order.save().unwrap();

        apply(&settings, &mut ctx, &[("a.vpk".to_string(), false)], &mut |_| {}).unwrap();

        let text = std::fs::read_to_string(dir.join("game/left4dead2/addonlist.txt")).unwrap();
        let c = text.find("\"c.vpk\"").unwrap();
        let b = text.find("\"b.vpk\"").unwrap();
        assert!(c < b, "没按加载顺序排: {text}");

        std::fs::remove_dir_all(&dir).ok();
    }

    /// addons 里不属于库的文件不能被这次开关连累。
    #[test]
    fn foreign_files_survive_toggle() {
        let (dir, addons, settings, mut ctx) = setup("foreign");
        write_mod(&ctx.mods_dir, "a.vpk", b"aaa");
        std::fs::write(addons.join("someone-else.vpk"), b"zzz").unwrap();

        let report = apply(
            &settings,
            &mut ctx,
            &[("a.vpk".to_string(), true)],
            &mut |_| {},
        )
        .unwrap();

        assert_eq!(report.foreign, vec!["someone-else.vpk".to_string()]);
        assert!(addons.join("someone-else.vpk").is_file(), "外来文件被删了");
        assert!(addons.join("a.vpk").is_file());

        std::fs::remove_dir_all(&dir).ok();
    }

    /// 删除 MOD 之后，addons 里那份也跟着撤掉，免得游戏继续加载一个列表里没有的东西。
    #[test]
    fn detach_removes_addons_copy() {
        let (dir, addons, settings, mut ctx) = setup("detach");
        write_mod(&ctx.mods_dir, "a.vpk", b"aaa");
        apply(
            &settings,
            &mut ctx,
            &[("a.vpk".to_string(), true)],
            &mut |_| {},
        )
        .unwrap();
        assert!(addons.join("a.vpk").is_file());

        // 模拟删除：库里的文件先进回收站（测试里直接删），再调 detach
        std::fs::remove_file(ctx.mods_dir.join("a.vpk")).unwrap();
        detach(&settings, &ctx, &["a.vpk".to_string()]);

        assert!(!addons.join("a.vpk").exists(), "addons 里的副本没撤掉");
        let text = std::fs::read_to_string(dir.join("game/left4dead2/addonlist.txt")).unwrap();
        assert!(!text.contains("\"a.vpk\""), "addonlist 里还留着: {text}");

        std::fs::remove_dir_all(&dir).ok();
    }
}
