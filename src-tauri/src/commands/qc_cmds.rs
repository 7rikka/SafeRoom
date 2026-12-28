//! 质检：判一个 VPK 装进 addons 之后到底会不会改变游戏。

use super::prelude::*;
use super::*;

/// 批量质检里的一条。
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QcItem {
    pub file: String,
    /// 界面上该显示的名字（自定义名 > 工坊标题 > addoninfo 标题）
    pub title: String,
    pub summary: crate::qc::QcSummary,
    /// 写 `meta.json` 失败之类（不影响这一次的结论）
    pub note: Option<String>,
}

/// 质检进度（`mods://qc-progress`）。和检查更新共用一条细进度条。
fn emit_progress(app: &AppHandle, done: usize, total: usize) {
    let _ = app.emit(
        "mods://qc-progress",
        serde_json::json!({ "done": done, "total": total }),
    );
}

/// 对一个 MOD 跑质检，返回完整报告（详情面板用）。
///
/// **每次都重读 vpk 目录树**：质检的全部依据就是包内路径清单，拿旧清单去判等于
/// 自欺欺人（文件可能已经被换过）。读一次目录树只要几毫秒，不需要加缓存判断。
#[tauri::command]
pub async fn mod_qc(
    state: State<'_, AppState>,
    library_id: Option<String>,
    file_name: String,
) -> AppResult<crate::qc::QcReport> {
    let settings = state.settings()?;
    let key = file_name.clone();

    let (report, mods_dir, path, size, mtime, stored) = tauri::async_runtime::spawn_blocking(
        move || -> AppResult<(crate::qc::QcReport, PathBuf, PathBuf, u64, u64, bool)> {
            let ctx = libraries::open(&settings, library_id.as_deref())?;
            let path = addons::resolve_inside(&ctx.mods_dir, &key)?;
            let (size, mtime) = addons::file_stamp(&path);
            // 质检按「合集作用域」算：同合集的分包并成一张引用图再投影回每个包，
            // 跨包引用不再算缺失、只被兄弟包引用的文件不再算冗余。每个成员的报告
            // 都写回各自的 meta.json；不在合集里时就是原来的单包质检。
            let plan = crate::qc::plan(&ctx.mods_dir, &key);
            let want = crate::qc::file_key(&key);
            let mut found: Option<crate::qc::QcReport> = None;
            let mut stored = false;
            for (file, rep, ok) in crate::qc::refresh_scope(&ctx.mods_dir, &plan) {
                if crate::qc::file_key(&file) == want {
                    found = Some(rep);
                    stored = ok;
                }
            }
            // 兜底：目标没进作用域（解析不到 / 命名对不上）时仍按单包出结论
            let report = match found {
                Some(rep) => rep,
                None => crate::qc::run(&path),
            };
            Ok((report, ctx.mods_dir.clone(), path, size, mtime, stored))
        },
    )
    .await
    .map_err(|e| AppError::other(format!("质检任务异常: {e}")))??;

    // 还没落盘（单包兜底 / 不在作用域里）才补这一步；合集路径在 refresh_scope 里已写回
    if !stored {
        addons::store_qc(&path, &mods_dir, &report, size, mtime);
    }
    if report.invalid() {
        // 判「无效」是用户最需要知道的一条，单独留痕，方便事后查「为什么红标」
        logs::warn(
            "qc",
            format!(
                "{file_name} 判定为无效：{}",
                report
                    .issues
                    .first()
                    .map(|i| i.title.as_str())
                    .unwrap_or("没有给出原因")
            ),
        );
    }
    logs::cmd(
        "qc",
        format!(
            "质检 {file_name}：{}（{} 个文件，{} 条结论）",
            report.verdict,
            report.counts.file_count,
            report.issues.len()
        ),
    );
    Ok(report)
}

/// 批量质检。传 `files` 只跑这几个（列表里勾中的），不传跑整库。
///
/// 串行跑：每一步都是读目录树 + 写一份小 json，开多线程只会让几千个随机读
/// 在机械盘上互相打架。进度走 `mods://qc-progress`，前端按「已完成 / 总数」画条。
#[tauri::command]
pub async fn mods_qc(
    app: AppHandle,
    state: State<'_, AppState>,
    library_id: Option<String>,
    files: Option<Vec<String>>,
) -> AppResult<Vec<QcItem>> {
    let settings = state.settings()?;
    let ctx = libraries::open(&settings, library_id.as_deref())?;

    let picked: Option<std::collections::HashSet<String>> =
        files.map(|v| v.into_iter().collect());

    // 只跑真正的 vpk：游戏库里的平铺条目也在 `scan_library` 里，路径解析统一交给
    // `resolve_inside`，别在这里自己拼
    let targets: Vec<(String, String)> = {
        let (mods, _) = scan_library(&ctx);
        mods.into_iter()
            .filter(|m| m.file_name.to_ascii_lowercase().ends_with(".vpk"))
            .filter(|m| match &picked {
                Some(set) => set.contains(&m.file_name),
                None => true,
            })
            .map(|m| {
                let title = m
                    .custom_title
                    .or(m.workshop_title)
                    .unwrap_or_else(|| m.title.clone());
                (m.file_name, title)
            })
            .collect()
    };

    let total = targets.len();
    if total == 0 {
        return Ok(Vec::new());
    }
    emit_progress(&app, 0, total);

    let mods_dir = ctx.mods_dir.clone();
    let app_handle = app.clone();

    let items = tauri::async_runtime::spawn_blocking(move || {
        let mut out: Vec<Option<QcItem>> = (0..total).map(|_| None).collect();
        let mut done = 0usize;
        // 合集表整批读一次就够（几千条逐条读 groups.json 纯属浪费）
        let groups = crate::groups::GroupStore::load(&mods_dir).snapshot();
        for i in 0..total {
            if out[i].is_some() {
                continue;
            }
            let (file, title) = targets[i].clone();
            // 目标自己先解析：失败就是「找不到文件」，不进合集逻辑
            let path = match addons::resolve_inside(&mods_dir, &file) {
                Ok(p) => p,
                Err(err) => {
                    out[i] = Some(QcItem {
                        file,
                        title,
                        summary: crate::qc::QcReport::broken("路径解析失败", 0).summary(),
                        note: Some(format!("找不到文件：{err}")),
                    });
                    done += 1;
                    emit_progress(&app_handle, done, total);
                    continue;
                }
            };
            // 作用域质检：合集成员一起建图、一起写回各自 meta.json
            // （不在合集里 / 合集只剩自己 → refresh_scope 内部就是原单包质检）
            let plan = crate::qc::plan_with(&mods_dir, &file, &groups);
            let reports = crate::qc::refresh_scope(&mods_dir, &plan);
            let mut by_key: std::collections::HashMap<String, (crate::qc::QcReport, bool)> = reports
                .into_iter()
                .map(|(f, r, ok)| (crate::qc::file_key(&f), (r, ok)))
                .collect();
            // 这一轮作用域可能顺手覆盖了请求里排在后面的同合集成员（如勾了 5 个分包）：
            // 直接记账，后面轮到它们时不再重算
            for j in i..total {
                if out[j].is_some() {
                    continue;
                }
                let key = crate::qc::file_key(&targets[j].0);
                let Some((rep, ok)) = by_key.remove(&key) else {
                    continue;
                };
                out[j] = Some(QcItem {
                    file: targets[j].0.clone(),
                    title: targets[j].1.clone(),
                    summary: rep.summary(),
                    note: (!ok).then(|| "结果没能写进 meta.json（平铺或只读）".to_string()),
                });
                done += 1;
                emit_progress(&app_handle, done, total);
            }
            // 兜底：作用域里没找到目标（命名对不上等）→ 单包按原逻辑跑
            if out[i].is_none() {
                let (size, mtime) = addons::file_stamp(&path);
                let report = crate::qc::run(&path);
                let ok = addons::store_qc(&path, &mods_dir, &report, size, mtime);
                out[i] = Some(QcItem {
                    file,
                    title,
                    summary: report.summary(),
                    note: (!ok).then(|| "结果没能写进 meta.json（平铺或只读）".to_string()),
                });
                done += 1;
                emit_progress(&app_handle, done, total);
            }
        }
        out.into_iter().map(|x| x.expect("每个目标都有结果")).collect::<Vec<QcItem>>()
    })
    .await
    .map_err(|e| AppError::other(format!("批量质检异常: {e}")))?;

    // 无效的排前面：用户点「质检」最想知道的就是哪几个是白装的
    let mut items = items;
    items.sort_by(|a, b| {
        let rank = |v: &str| match v {
            "invalid" => 0,
            "warn" => 1,
            _ => 2,
        };
        rank(&a.summary.verdict)
            .cmp(&rank(&b.summary.verdict))
            .then(a.title.cmp(&b.title))
    });

    let invalid = items.iter().filter(|i| i.summary.verdict == "invalid").count();
    logs::cmd(
        "qc",
        format!("批量质检 {total} 个：{invalid} 个无效"),
    );
    Ok(items)
}
