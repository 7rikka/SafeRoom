//! 单条校验的分阶段进度：给右下角那个浮层用。
//!
//! 和 `verify_job` 的分工：那边回答「N 个 MOD 处理到第几个」，进度按条数算；
//! 这边回答「这一条内部走到哪一步了」，进度按阶段 + 阶段内比例算。两者不能合并成
//! 一个事件——全库校验跑 4900 条时每条的阶段事件都是噪声，所以只有独立点「校验」
//! 时才推（判据在 `commands::mod_verify`：全库任务在跑就静默）。
//!
//! 载荷是这一条当前状态的快照，前端按 `file` 归并、按 `run` 区分两次运行。

use serde::Serialize;
use tauri::{AppHandle, Emitter};

/// 进度事件名。载荷是单条 `OneVerifyState`。
pub const EVENT: &str = "verify-one://update";

/// 阶段表：(id, 中文说明, 权重)。
///
/// 顺序就是校验的实际执行顺序，**不能随便排**：解析包和算 sha1 必须排在「检查更新」
/// 之后，否则读的是马上要被下载器替换掉的旧文件，算出来的指纹隔一分钟就过期。
///
/// 权重按实测耗时给的，不是平均分：
/// - 查询工坊是两次跨境请求（接口 + 网页中文简介），并发发出去也要一两秒；
/// - 检查更新的本地比对是零耗时，但**发现新版要等下载**——那一步可能几十秒到几分钟，
///   所以给它第二大的权重，并把下载百分比接进阶段内进度；
/// - 算 sha1 要把整份 vpk 读一遍（66MB ≈ 2.4s，几百 MB 的整合包十几秒）。
const STAGES: &[(&str, &str, f32)] = &[
    ("workshop", "查询工坊", 0.16),
    ("version", "检查更新", 0.30),
    ("cover", "比对封面", 0.06),
    ("open", "解析包结构", 0.10),
    ("files", "整理包内路径并质检", 0.14),
    ("sha1", "计算文件指纹", 0.24),
];

/// 同一阶段内最多多久推一次事件（毫秒）。sha1 是逐块回调的，
/// 不节流一次校验能刷出几千条事件。
const SUB_INTERVAL_MS: u64 = 90;

fn stage_index(id: &str) -> Option<usize> {
    STAGES.iter().position(|(s, _, _)| *s == id)
}

/// 进入第 `index` 步时进度条应该停在哪（前面各步的权重之和）。
fn base_percent(index: usize) -> f32 {
    let sum: f32 = STAGES[..index].iter().map(|(_, _, w)| *w).sum();
    sum * 100.0
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OneVerifyState {
    /// 一次运行的标识（起跑时间 + 文件名），前端用来区分重跑
    pub run: String,
    /// 库内文件名，前端的归并键
    pub file: String,
    /// 显示名（自定义名 / 工坊标题 / addoninfo 标题，后端算出来后会更正）
    pub title: String,
    /// 当前阶段 id（`open` / `workshop` / …）
    pub stage: String,
    /// 当前阶段的中文说明
    pub label: String,
    /// 第几步（1 起，0 = 还没开始）
    pub step: usize,
    pub steps: usize,
    pub percent: f32,
    /// running / done / failed
    pub status: String,
    pub message: String,
    pub started_at: u64,
    pub finished_at: Option<u64>,
}

/// 一条校验的进度上报器。`enabled=false` 时所有方法都变成空操作，
/// 只在 `AppHandle` 上留一个真值判断，调用点不用到处写 `if`。
pub struct Tracker<'a> {
    app: &'a AppHandle,
    enabled: bool,
    last_emit: u64,
    state: OneVerifyState,
}

impl<'a> Tracker<'a> {
    pub fn new(app: &'a AppHandle, file: &str, title: &str, enabled: bool) -> Self {
        let now = crate::libraries::now_millis();
        let state = OneVerifyState {
            run: format!("{now}-{file}"),
            file: file.to_string(),
            // 空着就是「还不知道」——前端那边已经有列表里的显示名，别用文件名盖掉它
            title: title.trim().to_string(),
            stage: String::new(),
            label: "准备中".into(),
            step: 0,
            steps: STAGES.len(),
            percent: 0.0,
            status: "running".into(),
            message: String::new(),
            started_at: now,
            finished_at: None,
        };
        let mut me = Self {
            app,
            enabled,
            last_emit: 0,
            state,
        };
        me.emit();
        me
    }

    /// 更正显示名：真正的标题要等 addoninfo 解析、工坊数据回来才知道。
    ///
    /// 退化情况要挡一下：工坊下载的 vpk 大多没写 addoninfo，`load_mod` 会把标题
    /// 退回成一串数字（就是文件名），那不是标题，别拿它盖掉前端从列表里拿到的
    /// 工坊标题——浮层上闪一下 `2927231410` 比什么都不显示更让人困惑。
    pub fn rename(&mut self, title: &str) {
        let title = title.trim();
        if title.is_empty() || title == self.state.title {
            return;
        }
        let stem = std::path::Path::new(&self.state.file)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("");
        if title.eq_ignore_ascii_case(stem) {
            return;
        }
        self.state.title = title.to_string();
        self.emit();
    }

    /// 进入某个阶段。进度条一次性推到这一步的起点。
    pub fn step(&mut self, id: &str) {
        let Some(index) = stage_index(id) else {
            return;
        };
        let (_, label, _) = STAGES[index];
        self.state.stage = id.to_string();
        self.state.label = label.to_string();
        self.state.step = index + 1;
        let base = base_percent(index);
        if base > self.state.percent {
            self.state.percent = base;
        }
        self.emit();
    }

    /// 当前阶段内的完成比例（0..1），只在有真实进度时调（sha1 的字节、下载的百分比）。
    pub fn sub(&mut self, frac: f32) {
        let Some(index) = stage_index(&self.state.stage) else {
            return;
        };
        let frac = frac.clamp(0.0, 1.0);
        let (_, _, weight) = STAGES[index];
        let value = base_percent(index) + weight * 100.0 * frac;
        if value > self.state.percent {
            self.state.percent = value;
        }
        // 收尾那一次必须推，否则会停在 99% 等下一个阶段
        if frac >= 1.0 || crate::libraries::now_millis().saturating_sub(self.last_emit) >= SUB_INTERVAL_MS
        {
            self.emit();
        }
    }

    /// 阶段内的动态说明（「下载新版 62%」「已暂停」这种）。
    ///
    /// 和 `step` 的区别：阶段名不变、只是细节在动。浮层在进度条下面显示一行，
    /// 等下载那几十秒里没有这行字，界面除了条在爬就看不出发生了什么。
    pub fn note(&mut self, text: &str) {
        let text = text.trim();
        if text.is_empty() || text == self.state.message {
            return;
        }
        self.state.message = text.to_string();
        self.emit();
    }

    /// 收工。`message` 是一句话结论，浮层在关掉之前显示它。
    pub fn done(&mut self, message: &str) {
        self.state.status = "done".into();
        self.state.percent = 100.0;
        self.state.label = "完成".into();
        self.state.step = STAGES.len();
        self.state.message = message.to_string();
        self.state.finished_at = Some(crate::libraries::now_millis());
        self.emit();
    }

    fn emit(&mut self) {
        self.last_emit = crate::libraries::now_millis();
        if !self.enabled {
            return;
        }
        let _ = self.app.emit(EVENT, &self.state);
    }
}
