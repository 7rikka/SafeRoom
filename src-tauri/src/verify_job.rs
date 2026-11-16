//! 全库校验：把当前库里的每个 MOD 依次跑一遍「校验」。
//!
//! 单条的活儿全复用 `commands::mod_verify`（右键「校验」就是它），这里只负责
//! 排队、报进度、能取消——两处行为必须一模一样，否则「右键校验」和「全库校验」
//! 会给出不同结论，用户没法判断哪个才准。
//!
//! 进度不落盘：这是一次性动作，重启后再留着「上次校验到 37%」没有意义，
//! 反而会让人以为还有后台任务在跑。状态通过 `verify://update` 推给前端。

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager};

use crate::error::{AppError, AppResult};
use crate::libraries;
use crate::logs;
use crate::state::AppState;

/// 进度事件名。载荷是整份 `VerifyJobState`（前端直接替换，不做增量合并）。
pub const EVENT: &str = "verify://update";

/// 失败明细最多留几条：几千个 MOD 全军覆没时，界面也只需要看前几条判断原因。
const MAX_ERRORS: usize = 20;

/// 「校验」要做的几件事，逐项可关。
///
/// 前端弹窗里勾的就是这五项（顺序即执行顺序）；不传＝全开，
/// 也就是右键「校验」那种一整套。字段故意用 `bool` + `default_true`，
/// 老前端少传字段时按「开」处理，而不是悄悄退化成只算 sha1。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VerifySteps {
    /// ① 查工坊（接口 + 网页中文简介）并重写 meta.json
    pub workshop: bool,
    /// ②/③ 基线 vs 工坊现值，有新版就入队
    pub version: bool,
    /// ④ 同步封面
    pub cover: bool,
    /// ⑤ 解析 vpk、记录包内路径、算内容标签
    pub paths: bool,
    /// ⑥ 重算 sha1
    pub sha1: bool,
}

fn default_true() -> bool {
    true
}

impl Default for VerifySteps {
    fn default() -> Self {
        Self {
            workshop: default_true(),
            version: default_true(),
            cover: default_true(),
            paths: default_true(),
            sha1: default_true(),
        }
    }
}

impl VerifySteps {
    /// 一项都没勾：没有意义（连 sha1 都不算，跑完什么也没留下）
    pub fn none(&self) -> bool {
        !(self.workshop || self.version || self.cover || self.paths || self.sha1)
    }

    /// 日志/结果里用的短清单：「工坊+版本+封面」
    pub fn label(&self) -> String {
        let mut bits: Vec<&str> = Vec::new();
        if self.workshop {
            bits.push("工坊");
        }
        if self.version {
            bits.push("版本");
        }
        if self.cover {
            bits.push("封面");
        }
        if self.paths {
            bits.push("包内路径");
        }
        if self.sha1 {
            bits.push("sha1");
        }
        bits.join("+")
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VerifyJobState {
    pub id: String,
    pub library_id: String,
    pub library_name: String,
    /// running / done / canceled
    pub status: String,
    /// 这一轮要处理多少个 MOD（清点完才有值）
    pub total: usize,
    /// 已经处理完的条数（成功 + 失败），进度条按它算
    pub done: usize,
    pub percent: f32,
    /// 当前这条的显示名（工坊标题 / 自定义名，取不到就用文件名）
    pub current: String,
    pub message: String,
    /// 校验成功（含「没工坊来源」这种只是跳过版本检查的）
    pub ok: usize,
    /// 发现工坊新版并进了下载队列
    pub newer: usize,
    /// 补下封面的条数
    pub covers: usize,
    pub failed: usize,
    /// 失败明细（`标题：原因`），最多 `MAX_ERRORS` 条
    pub errors: Vec<String>,
    pub started_at: u64,
    pub finished_at: Option<u64>,
    /// 已经点了取消，正在等手上这条跑完
    pub cancelling: bool,
    /// 这一轮勾了哪几项（下载页据此提示「只跑了 2 项」，别让人以为连版本都比过了）
    pub steps: VerifySteps,
}

impl Default for VerifyJobState {
    fn default() -> Self {
        Self {
            id: String::new(),
            library_id: String::new(),
            library_name: String::new(),
            status: "idle".into(),
            total: 0,
            done: 0,
            percent: 0.0,
            current: String::new(),
            message: String::new(),
            ok: 0,
            newer: 0,
            covers: 0,
            failed: 0,
            errors: Vec::new(),
            started_at: 0,
            finished_at: None,
            cancelling: false,
            steps: VerifySteps::default(),
        }
    }
}

/// 全库校验的状态机。放进 `AppState`，全应用只有一份（同时只跑一轮）。
#[derive(Default)]
pub struct VerifyJob {
    state: Mutex<Option<VerifyJobState>>,
    cancel: Mutex<Option<Arc<AtomicBool>>>,
    running: AtomicBool,
}

impl VerifyJob {
    /// 最近一次任务的状态（没跑过就是 None）。下载页打开时先拉一次，
    /// 免得「事件订阅晚了两帧」导致卡片一开始是空的。
    pub fn snapshot(&self) -> Option<VerifyJobState> {
        self.state.lock().ok().and_then(|s| s.clone())
    }

    pub fn is_running(&self) -> bool {
        self.running.load(Ordering::SeqCst)
    }

    /// 取消：只置标志，**手上这一条要跑完**。
    /// 校验中途在读整份 vpk、还可能在写 meta.json，硬打断会留下半个文件。
    pub fn cancel(&self) -> bool {
        if !self.is_running() {
            return false;
        }
        if let Ok(slot) = self.cancel.lock() {
            if let Some(flag) = slot.as_ref() {
                flag.store(true, Ordering::SeqCst);
            }
        }
        let mut hit = false;
        if let Ok(mut guard) = self.state.lock() {
            if let Some(st) = guard.as_mut() {
                if !st.cancelling {
                    st.cancelling = true;
                    st.message = format!(
                        "正在停止，等当前这条处理完…（已处理 {}/{}）",
                        st.done, st.total
                    );
                    hit = true;
                }
            }
        }
        hit
    }

    /// 改状态并推给前端。返回推出去的那份快照（调用方要做判断时用）。
    fn update<F>(&self, app: &AppHandle, f: F) -> Option<VerifyJobState>
    where
        F: FnOnce(&mut VerifyJobState),
    {
        let mut guard = self.state.lock().ok()?;
        let st = guard.as_mut()?;
        f(st);
        let snap = st.clone();
        drop(guard);
        let _ = app.emit(EVENT, &snap);
        Some(snap)
    }
}

/// 开始/继续等待一轮全库校验。已经有一轮在跑时直接返回它，不报错——
/// 界面上那个按钮本来就该是禁用的，走到了这里说明是连点/多窗口，让它看到同一份进度更好。
pub fn start(app: &AppHandle, library_id: Option<&str>, steps: VerifySteps) -> AppResult<VerifyJobState> {
    let state = app.state::<AppState>();
    let job = &state.verify;

    if job.is_running() {
        if let Some(snap) = job.snapshot() {
            return Ok(snap);
        }
    }

    // 一项都没勾就别起跑了：跑完既没更新记录也没算指纹，纯浪费时间
    if steps.none() {
        return Err(AppError::other("至少要勾一项要执行的操作"));
    }

    let settings = state.settings()?;
    let ctx = libraries::open(&settings, library_id)?;

    let stamp = libraries::now_millis();
    let initial = VerifyJobState {
        id: format!("verify-{stamp}"),
        library_id: ctx.entry.id.clone(),
        library_name: ctx.entry.name.clone(),
        status: "running".into(),
        message: "正在清点库里的 MOD…".into(),
        started_at: stamp,
        steps: steps.clone(),
        ..Default::default()
    };
    if let Ok(mut slot) = job.state.lock() {
        *slot = Some(initial.clone());
    }
    let flag: Arc<AtomicBool> = Arc::new(AtomicBool::new(false));
    if let Ok(mut slot) = job.cancel.lock() {
        *slot = Some(Arc::clone(&flag));
    }
    job.running.store(true, Ordering::SeqCst);
    let _ = app.emit(EVENT, &initial);

    let handle = app.clone();
    let lib_id = ctx.entry.id.clone();
    logs::info(
        "mods",
        format!(
            "开始全库校验：{}（{}）· 项目 {}",
            ctx.entry.name,
            lib_id,
            steps.label()
        ),
    );
    tauri::async_runtime::spawn(async move {
        run(handle, lib_id, flag, steps).await;
    });

    Ok(initial)
}

/// 后台主循环。每一步都重新从 `AppState` 取句柄，不长期持有 `State`。
async fn run(app: AppHandle, library_id: String, cancel: Arc<AtomicBool>, steps: VerifySteps) {
    // ① 清点：走扫描缓存，扫过的库这一步是毫秒级；没扫过就现扫一遍
    let listed = {
        let handle = app.clone();
        let lib = library_id.clone();
        tauri::async_runtime::spawn_blocking(move || -> AppResult<Vec<(String, String)>> {
            let state = handle.state::<AppState>();
            let settings = state.settings()?;
            let ctx = libraries::open(&settings, Some(&lib))?;
            let (mods, _) = crate::commands::scan_library(&ctx);
            // 只要真正能读的 vpk：坏文件/临时文件交给用户自己处理，别拿它当一条任务
            let files = mods
                .into_iter()
                .filter(|m| m.valid)
                .map(|m| {
                    let title = m
                        .custom_title
                        .clone()
                        .or_else(|| m.workshop_title.clone())
                        // 自定义名和工坊标题都没有时用 addoninfo 里的名字：
                        // 显示「No Mercy」总比显示 `1234567.vpk` 强
                        .or_else(|| Some(m.title.clone()))
                        .filter(|t| !t.trim().is_empty())
                        .unwrap_or_else(|| m.file_name.clone());
                    (m.file_name, title)
                })
                .collect();
            Ok(files)
        })
        .await
    };

    let files = match listed {
        Ok(Ok(files)) => files,
        Ok(Err(err)) => return finish_with_error(&app, err.to_string()),
        Err(err) => return finish_with_error(&app, format!("清点库时出错：{err}")),
    };

    let total = files.len();
    if total == 0 {
        job(&app).update(&app, |st| {
            st.status = "done".into();
            st.total = 0;
            st.percent = 100.0;
            st.message = "这个库里没有可校验的 MOD".into();
            st.finished_at = Some(libraries::now_millis());
        });
        job(&app).running.store(false, Ordering::SeqCst);
        return;
    }

    job(&app).update(&app, |st| {
        st.total = total;
        st.message = format!("共 {total} 个 MOD 待校验");
    });

    let mut ok = 0usize;
    let mut newer = 0usize;
    let mut covers = 0usize;
    let mut failed = 0usize;
    let mut errors: Vec<String> = Vec::new();

    for (index, (file, title)) in files.iter().enumerate() {
        if cancel.load(Ordering::SeqCst) {
            break;
        }
        job(&app).update(&app, |st| {
            st.current = title.clone();
            st.message = format!("正在校验 {}/{}：{}", index + 1, total, title);
        });

        // 单条的细节都在这里：刷 meta、比版本、新版入队、重算 sha1、补封面。
        // 勾选项按条透传 —— 用户在小窗口里关掉的那几项，这一轮一条都不做
        let result = crate::commands::mod_verify(
            app.clone(),
            app.state::<AppState>(),
            Some(library_id.clone()),
            file.clone(),
            Some(steps.clone()),
        )
        .await;

        match result {
            Ok(rep) => {
                ok += 1;
                if rep.newer {
                    newer += 1;
                }
                if rep.cover_filled {
                    covers += 1;
                }
            }
            Err(err) => {
                failed += 1;
                if errors.len() < MAX_ERRORS {
                    errors.push(format!("{title}：{err}"));
                }
            }
        }

        let done = index + 1;
        let percent = done as f32 * 100.0 / total as f32;
        job(&app).update(&app, |st| {
            st.done = done;
            st.percent = percent;
            st.ok = ok;
            st.newer = newer;
            st.covers = covers;
            st.failed = failed;
            st.errors = errors.clone();
        });
    }

    let canceled = cancel.load(Ordering::SeqCst);
    let done = ok + failed;
    job(&app).update(&app, |st| {
        st.status = if canceled { "canceled" } else { "done" }.into();
        st.done = done;
        st.percent = if total > 0 {
            done as f32 * 100.0 / total as f32
        } else {
            100.0
        };
        st.current.clear();
        st.cancelling = false;
        st.finished_at = Some(libraries::now_millis());
        let mut bits = vec![format!("校验了 {done}/{total} 个 MOD")];
        if newer > 0 {
            bits.push(format!("{newer} 个发现新版（已加入下载）"));
        }
        if covers > 0 {
            bits.push(format!("补下 {covers} 张封面"));
        }
        if failed > 0 {
            bits.push(format!("{failed} 个失败"));
        }
        st.message = if canceled {
            format!("已取消 · {}", bits.join(" · "))
        } else {
            bits.join(" · ")
        };
    });

    let job = job(&app);
    job.running.store(false, Ordering::SeqCst);
    if let Ok(mut slot) = job.cancel.lock() {
        *slot = None;
    }
    logs::info(
        "mods",
        format!(
            "全库校验{}：{done}/{total}，{newer} 个有新版，{covers} 张封面，{failed} 个失败 · 项目 {}",
            if canceled { "已取消" } else { "完成" },
            steps.label()
        ),
    );
}

/// 清点阶段就失败了：把任务标成 done + 说明原因，别再挂一条「正在清点…」转圈。
fn finish_with_error(app: &AppHandle, message: String) {
    let job = job(app);
    job.update(app, |st| {
        st.status = "done".into();
        st.message = message;
        st.finished_at = Some(libraries::now_millis());
    });
    job.running.store(false, Ordering::SeqCst);
    if let Ok(mut slot) = job.cancel.lock() {
        *slot = None;
    }
}

/// 借一下 `AppState` 里的那份状态。每次现取，避免 `State` 跨 `.await` 存活。
fn job<'a>(app: &'a AppHandle) -> &'a VerifyJob {
    &app.state::<AppState>().inner().verify
}
