//! SafeRoom 的 Rune 原型：多页面外壳（首页 / MOD 库 / 工坊 / 下载 / 工具箱 / 设置）。
//!
//! 数据直接读取本机真实库：`D://mod//.saferoom//scan-cache.json`、`state.json`、`order.json`，
//! 设置读取 `%APPDATA%\com.saferoom.app\settings.json`，改动会同步写回。

// GUI 子系统程序：启动时不额外分配控制台窗口（Rune 引擎的 GPU 日志走 stderr）
#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use rune::{
    Anim, AppSpec, Color, Curve, Cx, Easing, El, FrameOutcome, Icon, ImageCache,
    Live, Shadow, TextStyle, Titlebar, Tx, Waker, col, el, hex, icon,
    row, text,
};
use rune_kit::Kit;

mod accel;
mod error;
mod kv;
mod qc;
mod qc_engine;
mod weapons;
mod weapon_res;
mod playback;
mod archive;
mod app_update;
mod audition;
mod audit;
mod bbcode;
mod bundle;
mod cdn;
mod characters;
mod deeplink;
mod debug_console;
mod diag;
mod dlq;
mod meta;
mod migrate;
mod netstat;
mod steam_friends;
mod steam_local;
mod steamcfg;
mod tags;
mod vanilla;
mod data;
mod favorites;
mod fonts;
mod friend_servers;
mod game;
mod groups;
mod icons;
mod import_drop;
mod lists;
mod mapinfo;
mod net;
mod notify;
mod perf;
mod scan;
mod servers;
mod share_qr;
mod soundcache;
mod spray;
mod steamid;
mod steamsubs;
mod theme;
mod tray;
mod updates;
mod views;
mod window_state;
mod vpk;
mod vtf;

use audit::{JobKind, JobOutcome};
use data::{AccentCustomCfg, CoverFitCfg, load_settings, ModItem, SettingsFile, Store};
use icons::{
    BRAND, LAYERS, MOON, NAV_ITEMS, PLUS, SLIDERS, SUN, WIN_CLOSE, WIN_MAX, WIN_MIN, WIN_RESTORE,
};
use net::WorkshopItem;
use perf::{PerfView, perf_readout};
use theme::{Accent, Appearance, MotionEase, MotionEffect, build_kit, version_tag};

const MOD_ROOT: &str = r"D://mod";

const CELL_W: f32 = 272.0;
const CELL_H: f32 = 268.0;
const COVER_H: f32 = 150.0;
const LIST_PITCH: f32 = 48.0;
const LIST_ROW_H: f32 = 48.0;

pub(crate) const TITLEBAR_H: f32 = 48.0;

/// 鼠标侧键导航（对应主线 `App.vue` 的 BrowserBack/BrowserForward）：仅在本窗口在前台时生效。
#[cfg(windows)]
mod xbutton {
    use std::ffi::c_void;

    extern "system" {
        fn GetAsyncKeyState(v_key: i32) -> i16;
        fn GetForegroundWindow() -> *mut c_void;
        fn GetWindowThreadProcessId(hwnd: *mut c_void, pid: *mut u32) -> u32;
        fn GetCurrentProcessId() -> u32;
    }

    pub fn foreground_is_self() -> bool {
        let hwnd = unsafe { GetForegroundWindow() };
        if hwnd.is_null() {
            return false;
        }
        let mut pid = 0u32;
        unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
        pid == unsafe { GetCurrentProcessId() }
    }

    pub fn down(vk: i32) -> bool {
        (unsafe { GetAsyncKeyState(vk) }) < 0
    }
}

/// 右下角提示条（对应原版 `useToast`：0 信息 / 1 成功 / 2 错误）
struct Toast {
    msg: String,
    kind: u8,
    until: Instant,
}

/// 通用确认弹窗（对应原版 `ConfirmDialog` / `useConfirm.ask`）
struct ConfirmBox {
    title: String,
    message: String,
    detail: String,
    confirm_text: String,
    cancel_text: String,
    danger: bool,
    action: ConfirmAction,
}

enum ConfirmAction {
    DeleteMods { files: Vec<String>, permanent: bool },
    RemoveLibrary(String),
    FactoryReset,
    DisbandGroup { id: String },
    ClearDownloads,
    CancelAllDownloads,
    ResetTraffic,
    UnsubscribeMod { id: String },
    WriteSteamArgs,
    StartUpdateCheck,
    RunAudit { kind: JobKind, files: Option<Vec<String>> },
    QuitApp,
}

/// 右键菜单项（对应原版 `ContextMenu.vue` / `ContextMenuItem`）
struct MenuItem {
    label: String,
    icon: Option<&'static Icon>,
    hint: String,
    danger: bool,
    disabled: bool,
    divider: bool,
    sub: Vec<MenuItem>,
    act: MenuAct,
}

fn mi(label: impl Into<String>, icon: Option<&'static Icon>, act: MenuAct) -> MenuItem {
    MenuItem {
        label: label.into(),
        icon,
        hint: String::new(),
        danger: false,
        disabled: false,
        divider: false,
        sub: Vec::new(),
        act,
    }
}

fn mi_div() -> MenuItem {
    MenuItem {
        label: String::new(),
        icon: None,
        hint: String::new(),
        danger: false,
        disabled: false,
        divider: true,
        sub: Vec::new(),
        act: MenuAct::None,
    }
}

/// 菜单项点击后执行的动作
#[derive(Clone)]
enum MenuAct {
    None,
    OpenDetail(usize),
    Toggle(usize),
    Verify,
    Qc,
    AuditFiles { kind: crate::audit::JobKind, files: Vec<String> },
    NewGroup,
    GroupAdd(String),
    ListAdd { id: String, files: Option<Vec<String>>, group: Option<(String, String)> },
    ListNew,
    ListManage,
    DeleteTrash(Vec<String>),
    DeleteForever(Vec<String>),
    GroupToggle(String),
    GroupRename(String),
    GroupDelete(String),
    SortPick(usize),
    WsSortPick(usize),
    WsTypePick(usize),
}

/// 文本输入弹窗（对应原版 `PromptDialog.vue` / `usePrompt.promptText`）
struct PromptBox {
    title: String,
    message: String,
    label: String,
    placeholder: String,
    input: rune::TextEdit,
    confirm_text: String,
    allow_empty: bool,
    action: PromptAct,
}

enum PromptAct {
    RenameMod { idx: usize },
    NewGroup { members: Vec<String> },
    NewList,
    RenameGroup { id: String },
}

struct MenuState {
    x: f32,
    y: f32,
    items: Vec<MenuItem>,
    /// 当前展开的子菜单项下标
    sub: Option<usize>,
}

/// 库页里的一块：单个 MOD 或一个合集（合集成员默认隐藏，只在合集里出现）
#[derive(Clone, Copy, PartialEq, Eq)]
enum Block {
    Mod(usize),
    Group(usize),
}

/// 校验 / 质检 / 冲突检测对话框的状态（结果由后台线程算完塞回来）
struct AuditDialog {
    kind: JobKind,
    running: bool,
    rows: Vec<audit::ModCheck>,
    conflicts: Vec<audit::ConflictGroup>,
    scanned: usize,
    failed: Vec<String>,
    total_paths: usize,
    elapsed_ms: u64,
    /// 质检：只看异常（提示 + 无效）
    only_bad: bool,
    /// 冲突：只看和某个 MOD 有关的
    focus: Option<String>,
}

/// 「MOD 清单」对话框状态（lists.json 的内存副本）
struct ListsDialog {
    lists: Vec<lists::ModList>,
    selected: usize,
    /// 新建清单的名字输入框（Some = 正在新建）
    creating: Option<rune::TextEdit>,
    /// 重命名：(清单 id, 输入框)
    renaming: Option<(String, rune::TextEdit)>,
    error: Option<String>,
}

/// 「检查更新」对话框状态
struct UpdateDialog {
    running: bool,
    scanned: usize,
    rows: Vec<updates::UpdateRow>,
    elapsed_ms: u64,
    /// 只看有新版 / 失败的
    only_newer: bool,
}

/// 配置备份对话框状态（导出 / 导入）
struct BundleDialog {
    /// 0 = 导出配置，1 = 导入配置
    mode: u8,
    error: Option<String>,
    /// 导出页签勾选的文件名
    picked_export: Vec<String>,
    /// 导入页签：选中的 zip 路径与里面认得的条目
    zip_path: Option<PathBuf>,
    zip_entries: Vec<(String, &'static str, &'static str, u64)>,
    zip_others: Vec<String>,
    picked_import: Vec<String>,
    /// 「选择 zip…」展开的已有备份列表
    show_pick: bool,
    exported: Option<(String, usize, u64)>,
    imported: Option<(usize, usize)>,
}

/// 「迁移 MOD 库」对话框状态
struct MigrateBox {
    lib_id: String,
    source: String,
    target: rune::TextEdit,
    error: Option<String>,
}

/// 目录选择对话框状态（游戏目录「浏览」）
struct BrowseBox {
    current: PathBuf,
    error: Option<String>,
    go_input: rune::TextEdit,
}

/// 工坊解析历史快照（对齐原版 `ParsedView`）：切回去走缓存，不重新请求
#[derive(Clone)]
struct WsHistEntry {
    /// 去重键，如 `item:123`
    key: String,
    title: String,
    /// 解析完成的时间（毫秒时间戳），菜单里显示「x 分钟前」
    at: u64,
    item: WorkshopItem,
    /// 切回这条时填回输入框的链接
    input: String,
}

/// 首启访问模式选择对话框状态
struct RequestModeBox {
    /// 0 = 匿名模式，1 = API 模式
    mode: usize,
    key_input: rune::TextEdit,
    show_key: bool,
    verifying: bool,
    probe: Option<diag::ProbeResult>,
    error: Option<String>,
}

struct App {
    kit: Kit,
    mods: Vec<ModItem>,
    enabled: HashSet<String>,
    shown: Vec<Block>,
    /// 库内合集（groups.json）
    groups: Vec<groups::Group>,
    /// 展开的合集 id（展开后在合集块后面列出成员）
    expanded_groups: Vec<String>,
    counts: [usize; 5],
    filter_labels: Vec<String>,
    query: rune::TextEdit,
    filter: usize,
    sort: usize,
    view: usize,
    selected: Option<usize>,
    /// 「加载顺序」编辑态（列表视图下显示位次与上下箭头）
    order_editing: bool,
    /// 多选中的 MOD（按 `key` 记，卡片 Ctrl/Shift 点击勾选）
    picked: Vec<String>,
    // ---- 库页 · 标签筛选 ----
    /// 选中的标签（原始值；命中任一即可）
    tag_sel: Vec<String>,
    tag_open: bool,
    tag_kw: rune::TextEdit,
    /// 「标签」按钮在窗口里的位置（弹层贴它下面）
    tag_rect: [f32; 4],
    /// 手动收起 / 展开的标签分类
    tag_collapsed: HashSet<String>,
    tag_expanded: HashSet<String>,
    // ---- 库页 · 校验 / 质检 / 冲突检测 ----
    audit_running: bool,
    audit_slot: Arc<Mutex<Option<JobOutcome>>>,
    audit_dialog: Option<AuditDialog>,
    audit_checked: usize,
    // ---- 库页 · 检查更新 ----
    update_dialog: Option<UpdateDialog>,
    update_running: bool,
    update_slot: Arc<Mutex<Option<(Vec<updates::UpdateRow>, u64, usize)>>>,
    /// 正在解析下载地址的工坊 id（行内「更新」按钮）
    upd_fetching: Option<String>,
    upd_slot: Arc<Mutex<Option<(String, Result<WorkshopItem, String>)>>>,
    // ---- 库页 · 清单 ----
    lists_dialog: Option<ListsDialog>,
    /// 清单分享弹窗：正在分享的清单 id + 分享码 + 二维码 PNG
    list_share_id: Option<String>,
    list_share_code: String,
    list_share_qr: Option<Vec<u8>>,
    /// 导入分享码弹窗
    list_import_open: bool,
    list_import_text: rune::TextEdit,
    list_import_error: Option<String>,
    /// 从 Steam 合集导入清单弹窗
    list_coll_open: bool,
    list_coll_input: rune::TextEdit,
    list_coll_loading: bool,
    list_coll_slot: Arc<Mutex<Option<Result<(String, Vec<(String, String)>), String>>>>,
    /// 应用清单推送进度弹窗
    apply_dialog_open: bool,
    apply_running: bool,
    apply_cancel: Arc<AtomicBool>,
    apply_progress: Arc<Mutex<game::ApplyProgress>>,
    // ---- MOD 详情抽屉 ----
    /// 封面大图灯箱是否打开
    detail_lightbox: bool,
    /// 质检明细弹窗是否打开（对应主线 QcDialog）
    detail_qc_open: bool,
    /// 质检弹窗的页签 / 图例筛选 / 目录展开与选中状态
    qc_ui: views::qc_dialog::QcUi,
    /// 质检「武器」页签：当前 MOD 的武器报告（按 qc_weapon_key 缓存，换 MOD 重新解析）
    qc_weapon_report: Option<weapons::WeaponReport>,
    qc_weapon_key: String,
    /// 多把武器时选中的那把
    qc_weapon_sel: usize,
    /// 脚本比对（None = 没打开 / 内容未加载）；独立窗口见 `views::qc_weapon::diff_window_view`
    qc_diff: Option<views::qc_weapon::DiffView>,
    /// 脚本比对独立窗口是否已打开 / 已应用的标题 / 窗口已画到哪一版内容 / 待滚到首处差异
    diff_win_open: bool,
    diff_win_title: String,
    diff_seen_rev: u64,
    diff_scroll_pending: Option<(u64, u8)>,
    /// 音效试听（质检武器页 / 物品档案共用一条播放通道）
    audition: audition::Audition,
    /// 质检武器页试听：手动挑的开火声事件 + 枪数输入
    qc_fire_pick: String,
    qc_shots: rune::TextEdit,
    /// 物品档案试听：手动挑的主声音事件 + 枪数 / 次数输入
    wr_fire_pick: String,
    wr_shots: rune::TextEdit,
    /// 工具箱「物品档案」：目录 / 详情 / 分类 / 搜索 / 选中项
    wr_catalog: Option<weapon_res::ItemCatalog>,
    wr_detail: Option<weapon_res::ItemDetail>,
    wr_sel: String,
    wr_cat: String,
    wr_query: rune::TextEdit,
    wr_err: String,
    wr_loaded: bool,
    /// 详情「附加信息」视图：0 原文 / 1 JSON / 2 表格
    detail_addon_view: usize,
    /// 详情「完整信息」视图：0 表格 / 1 JSON
    detail_field_view: usize,
    /// 拆包分析缓存：(key, size, 结果)
    detail_unpack: Option<(String, u64, Option<views::detail::Unpack>)>,
    /// 地图信息里每个战役当前选中的模式（对应主线 mapModeChoice）
    detail_map_modes: HashMap<String, String>,
    /// 正在校验的 MOD key
    detail_checking: Option<String>,
    /// 单条校验进度浮层是否被用户收起（只影响显示，不影响后台校验）
    verify_hud_dismissed: bool,
    /// 单条校验结果回传槽（线程 → UI）：仅在手动校验后用于结束「校验中」状态
    detail_check_slot: Arc<Mutex<Option<(String, audit::ModCheck)>>>,
    store: Arc<Mutex<Store>>,
    /// 标题栏当前选中的导航页（0 首页 1 MOD 库 2 工坊 3 下载 4 工具箱 5 设置）
    nav: usize,
    /// 标题栏导航滑块：Live 驱动的平滑平移与宽度过渡（对齐 master .nav-thumb）
    nav_thumb_off: Live<[f32; 2]>,
    nav_thumb_w: Live<f32>,
    /// 设置页时滑块淡出（对齐 master .nav-thumb 的 ready=false + opacity 0.18s），位置保持不动
    nav_thumb_fill: Live<Color>,
    nav_thumb_shadow: Live<Color>,
    /// on_layout 实测的滑块锚点与 5 个导航项窗口坐标 [x, y, w, h]
    nav_anchor_x: Option<f32>,
    nav_items_rect: [[f32; 4]; 5],
    nav_thumb_ready: bool,
    /// 下载页出口分段控件滑块（对齐 master .seg .slide-thumb）
    egress_thumb_off: Live<[f32; 2]>,
    egress_thumb_w: Live<f32>,
    egress_anchor_x: Option<f32>,
    egress_items_rect: [[f32; 4]; 4],
    egress_thumb_ready: bool,
    settings: SettingsFile,
    /// 原始 settings.json：写回时只改我们动过的键，未知字段原样保留
    settings_raw: serde_json::Value,
    /// 上次落盘的设置快照：`poll` 里比对出被界面改过的字段再写回 settings.json
    settings_snapshot: serde_json::Value,
    settings_check_at: Instant,
    toast: Option<Toast>,
    confirm: Option<ConfirmBox>,
    prompt: Option<PromptBox>,
    /// 右键菜单
    menu: Option<MenuState>,
    /// 当前窗口逻辑尺寸（右键菜单贴边回收用）
    win_w: f32,
    win_h: f32,
    /// 当前鼠标悬停的列表行 key（行内操作按钮悬停才显形，对齐原版）
    hover_row: Option<String>,
    /// 排序下拉按钮在窗口里的位置（点开下拉菜单时定位用）
    sort_rect: [f32; 4],
    // ---- 扫描 ----
    scanning: bool,
    /// 启动时的自动扫描（不弹「扫描完成」提示）
    auto_scan_done: bool,
    scan_quiet: bool,
    /// 最近一次扫描耗时（毫秒），对应原版 lastScan.elapsedMs
    scan_elapsed_ms: Option<u64>,
    scan_slot: Arc<Mutex<Option<Result<scan::ScanOutcome, String>>>>,
    /// 重命名库弹窗：(库 id, 输入框)
    dlg_rename: Option<(String, rune::TextEdit)>,
    /// 新建库弹窗：(库名称, 目录路径, 错误提示)
    dlg_new_lib: Option<(rune::TextEdit, rune::TextEdit, Option<String>)>,
    steam: data::SteamStatus,
    /// 正在玩 L4D2 的好友（首页 Steam 卡片下半截，后台拉取）
    steam_friends: Vec<steam_friends::PlayingFriend>,
    steam_friends_error: Option<String>,
    steam_friends_slot: Arc<Mutex<Option<steam_friends::FriendsResult>>>,
    /// 好友所在服务器的 A2S 查询缓存与悬浮窗锚点（对齐主线 SteamPanel）
    friend_servers: friend_servers::FriendServers,
    friend_pop_id: Option<String>,
    friend_pop_rect: [f32; 4],
    friends_poll_at: Instant,
    perf: PerfView,
    /// 鼠标是否停在性能读数条 / 详情卡片上
    perf_hover: bool,
    /// 离开读数条后延迟收起的截止时间（留出移到卡片上的过桥时间）
    perf_hide_at: Option<Instant>,
    /// 启动时是否已按 settings.windowState 恢复过窗口位置
    win_restored: bool,
    /// 自绘托盘菜单当前悬停的动作
    tray_menu_hover: Option<&'static str>,
    /// 自绘托盘菜单刚弹出的时刻（用于忽略弹出瞬间误报的失焦）
    tray_menu_opened_at: u64,
    /// 是否已经发起过自绘托盘菜单窗口的创建
    tray_menu_creating: bool,
    /// 启动时刻，用于把托盘菜单窗口的创建推迟到首帧稳定后
    boot_at: Instant,
    // ---- 工坊页 ----
    /// 鼠标侧键上一次状态（检测上升沿）
    xbtn_back: bool,
    xbtn_fwd: bool,
    ws_tab: usize,
    ws_input: rune::TextEdit,
    ws_busy: bool,
    ws_error: Option<String>,
    ws_item: Option<WorkshopItem>,
    ws_slot: Arc<Mutex<Option<Result<WorkshopItem, String>>>>,
    /// 「连同依赖一起下载」默认勾上（对齐主线 WorkshopView.vue）
    ws_with_deps: bool,
    favorites_count: usize,
    ws_browse_page: u32,
    ws_browse_total: u64,
    ws_browse_items: Vec<net::BrowseItem>,
    ws_browse_busy: bool,
    ws_browse_error: Option<String>,
    ws_browse_slot: Arc<Mutex<Option<Result<net::BrowsePage, String>>>>,
    ws_browse_sort: usize,
    ws_browse_type: u8,
    ws_browse_kw: rune::TextEdit,
    ws_browse_applied: String,
    ws_browse_tags: Vec<String>,
    ws_browse_excl: Vec<String>,
    ws_browse_match_all: bool,
    ws_browse_recent: bool,
    ws_dd_rect: [f32; 4],
    ws_browse_loaded: bool,
    ws_browse_previews: Arc<Mutex<HashMap<String, Vec<u8>>>>,
    ws_auto_dl: bool,
    // ---- 工坊解析历史（本次会话的解析记录栈） ----
    ws_hist: Vec<WsHistEntry>,
    ws_hist_idx: i64,
    ws_hist_open: bool,
    ws_hist_rect: [f32; 4],
    // ---- 工坊截图与灯箱（封面排第一 + 网页轮播截图） ----
    /// 图片字节缓存：`t:<原图地址>` 缩略图 / `b:<原图地址>` 灯箱大图；`Some(None)` = 取失败
    ws_shot_imgs: HashMap<String, Option<Vec<u8>>>,
    ws_shot_busy: HashSet<String>,
    ws_shot_rx: Arc<Mutex<Vec<(String, Option<Vec<u8>>)>>>,
    /// 下载页任务缩略图：后台按需抓取并落盘缓存（对齐 master 任务缩略图）
    dl_thumb_busy: HashSet<String>,
    dl_thumb_rx: Arc<Mutex<Vec<(String, Option<Vec<u8>>)>>>,
    /// 灯箱当前下标；None = 没打开
    ws_light: Option<usize>,
    /// 截图带收起状态（本次会话内记着）
    ws_shots_collapsed: bool,
    // ---- 工坊收藏 ----
    favorites: Vec<favorites::FavoriteItem>,
    fav_open: bool,
    fav_kw: rune::TextEdit,
    fav_previews: Arc<Mutex<HashMap<String, Vec<u8>>>>,
    fav_fetched: HashSet<String>,
    // ---- 下载队列 ----
    dlq: dlq::Queue,
    /// 已落历史记录的队列任务：`task.key -> 记录时的 finished_at`（重试会刷新）
    dl_recorded: HashMap<String, Option<u64>>,
    /// 队列有活动任务时按节流触发界面刷新
    /// 下载提醒状态：task.key -> 上次通知的状态码（1 排队/进行、3 完成、4 失败）
    notify_seen: HashMap<String, u8>,
    dl_last_dirty: Option<Instant>,
    /// 上一轮 poll 时队列里是否还有真正在跑的（用来在「跑→暂停」那一刻补最后一帧）
    dl_was_running: bool,
    /// 下载页里展开了子项列表的合集任务 key（对应原版 `openItems`）
    dl_items_open: Vec<String>,
    downloads: Vec<data::DownloadTask>,
    /// 合集解析页勾选要下载的子项 id
    ws_pick: Vec<String>,
    // ---- 工具箱 ----
    tool_tab: usize,
    sid_input: rune::TextEdit,
    xh: views::toolbox::Crosshair,
    xh_r: rune::TextEdit,
    xh_g: rune::TextEdit,
    xh_b: rune::TextEdit,
    xh_bg: usize,
    // ---- 设置页 ----
    set_sec: usize,
    /// 目录点击跳转目标：滚动到位前只亮它
    set_jump: Option<usize>,
    set_dark: bool,
    set_accent: usize,
    set_accent_custom: [Color; 2],
    /// 自定义配色正在挑哪一槽（0 主色 / 1 副色；None 不显示色板）
    set_accent_pick: Option<u8>,
    set_mode_unlock: bool,
    set_proxy_tab_http: bool,
    /// 代理密码是否明文显示
    set_show_proxy_pass: bool,
    /// 设置页各卡片上次布局的 y / 高（窗口坐标，scrollspy 用）
    set_sec_ys: [f32; 18],
    set_sec_hs: [f32; 18],
    /// 目录跳转落地后记下的滚动偏移：用户再滚超过阈值就交出高亮
    set_jump_off: f32,
    set_sec_stack_y: f32,
    /// 设置页滚动容器的当前滚动偏移（scrollspy 用）
    set_scroll_off: f32,
    /// 更新地址输入框是否处于编辑态（聚焦过才启用保存）
    set_url_edited: bool,
    set_zoom: f32,
    /// 字号滑块拖动中：只预览一行示例文字，松手才把整页缩放应用上去
    zoom_dragging: bool,
    /// 界面字体（对齐主线 `l4d2.font`）：0 默认 / 1 系统字体 / 2 导入的外部字体
    font_kind: u8,
    font_family: String,
    font_file: String,
    font_label: String,
    /// 等下一帧把字体应用到窗口（`poll` 里调 `tx.set_font_families`）
    font_apply_pending: bool,
    /// 已注册到 Rune 的自定义字体：文件名 → sans 字体栈
    font_faces: HashMap<String, String>,
    /// 设置页字体列表摊平后的行（搜索词 / 已导入列表变化时重建）
    font_rows: Vec<fonts::FontRow>,
    /// 字体行还没加载（首次进设置页时再枚举系统字体，不拖慢启动）
    font_rows_stale: bool,
    /// 系统字体是否已点「加载」并完成枚举（对齐主线 FontPicker.vue 按需加载）
    font_system_loaded: bool,
    font_system_loading: bool,
    font_load_error: Option<String>,
    font_system_slot: Arc<Mutex<Option<Result<(), String>>>>,
    /// 有新的已导入字体还没注册进 Rune（列表里按各自字体预览用）
    font_preview_pending: bool,
    /// 字体搜索框
    set_font_search: rune::TextEdit,
    set_motion: usize,
    set_motion_ms: u32,
    set_ease: usize,
    set_view_mode: usize,
    set_fit: [usize; 4],
    /// 上一次构建 Kit 时的外观快照（有变化就重建）
    applied: Appearance,
    /// 切页方向：+1 向右、-1 向左（视差推进用）
    page_dir: f32,
    /// 上一次所在的导航页（判断切页方向）
    last_nav: usize,
    /// 是否已越过首帧（首帧启动落点不播切页动画）
    page_anim_armed: bool,
    /// 设置页「预览切页动画」的计数器（变了就重放演示盒的过渡）
    motion_preview: u32,
    set_accel: bool,
    set_ipopt: bool,
    set_net_range: usize,
    set_page_size: u32,
    set_bulk: u32,
    set_strategy: usize,
    set_block_mb: u32,
    set_key_input: rune::TextEdit,
    set_show_key: bool,
    set_proxy_input: rune::TextEdit,
    set_proxy_user: rune::TextEdit,
    set_proxy_pass: rune::TextEdit,
    set_update_url: rune::TextEdit,
    set_gamedir_input: rune::TextEdit,
    set_args_input: rune::TextEdit,
    set_cdn_ip: rune::TextEdit,
    /// 设置页「启动后默认打开」下拉：是否展开 + 触发框窗口坐标
    set_start_open: bool,
    set_start_rect: [f32; 4],
    // ---- 设置页 · 真动作 ----
    key_verifying: bool,
    key_result: Option<diag::ProbeResult>,
    key_slot: Arc<Mutex<Option<diag::ProbeResult>>>,
    saving_proxy: bool,
    saving_proxy_auth: bool,
    saving_accel: bool,
    saving_ipopt: bool,
    saving_deeplink: bool,
    detecting_game: bool,
    saving_gamedir: bool,
    net_busy: bool,
    net_report: Option<diag::NetReport>,
    net_error: Option<String>,
    net_slot: Arc<Mutex<Option<diag::NetReport>>>,
    app_update_busy: bool,
    /// 本次检查是不是启动时的静默自动检查（不弹提示）
    app_update_silent: bool,
    app_update_result: Option<Result<diag::UpdateCheck, String>>,
    app_update_slot: Arc<Mutex<Option<Result<diag::UpdateCheck, String>>>>,
    /// 设置页「更新线路」逐条探测结果（对齐主线 `updateLines`）
    update_lines: Vec<diag::LineProbe>,
    update_lines_busy: bool,
    update_lines_slot: Arc<Mutex<Option<Vec<diag::LineProbe>>>>,
    cdn_busy: bool,
    cdn_cache: cdn::CdnCache,
    cdn_error: Option<String>,
    cdn_slot: Arc<Mutex<Option<Result<Vec<cdn::CdnNode>, String>>>>,
    cdn_cancel: Arc<AtomicBool>,
    cdn_progress: Arc<Mutex<cdn::CdnProgress>>,
    cdn_cancelling: bool,
    cdn_message: String,
    meta_busy: bool,
    meta_report: Option<Result<meta::MetaReport, String>>,
    meta_slot: Arc<Mutex<Option<Result<meta::MetaReport, String>>>>,
    /// `saferoom://` 协议状态：(已注册, 是否指向当前 exe, 命令行)
    deeplink_status: (bool, bool, Option<String>),
    /// `App::on_open_url` 收进来的链接（冷启动参数与运行中唤起共用）
    deeplink_inbox: Arc<Mutex<Vec<String>>>,
    /// 合集深链后台解析结果：(合集标题, [(id, title)])
    deeplink_collection_slot:
        Arc<Mutex<Option<Result<(String, Vec<(String, String)>), String>>>>,
    // ---- Steam 订阅管理 ----
    dlg_subs: Option<views::subs_dialog::SubsDialog>,
    subs_slot: Arc<Mutex<Option<Result<steamsubs::SubscriptionsPayload, String>>>>,
    sub_op_slot: Arc<Mutex<Option<(String, bool, Result<(), String>)>>>,
    // ---- 拖拽导入 ----
    drop_dragging: bool,
    drop_candidates: Option<Vec<import_drop::Candidate>>,
    drop_mode: usize,
    drop_busy: bool,
    drop_errors: Vec<String>,
    drop_slot: Arc<Mutex<Option<Result<(usize, usize), String>>>>,
    // ---- Steam 浏览加速运行态（Rune 原型里由开关模拟） ----
    accel_running: bool,
    accel_port: u16,
    accel_error: Option<String>,
    accel_domains_open: bool,
    accel_requests: u64,
    accel_failures: u64,
    accel_fingerprint: Option<String>,
    accel_stat_at: Instant,
    /// 当前网络的计费状态（「节流模式」说明里显示）
    net_cost: netstat::NetCost,
    // ---- 启动参数编辑 / 快捷键录制 / 库内联重命名 / 初始化 ----
    args_dirty: bool,
    args_save_at: Option<Instant>,
    args_saving: bool,
    launching: bool,
    syncing_steam: bool,
    recording_shortcut: bool,
    record_hint: String,
    lib_rename_id: Option<String>,
    lib_rename_input: rune::TextEdit,
    reset_busy: bool,
    /// 是否显示「发现新版本」弹窗
    update_info_open: bool,
    /// 右下角更新横幅（对应主线 UpdateBanner.vue）
    update_banner: Option<app_update::Banner>,
    /// 后台下载更新包的状态
    app_dl_busy: bool,
    app_dl_progress: Arc<Mutex<app_update::Progress>>,
    app_dl_cancel: Arc<AtomicBool>,
    app_dl_slot: Arc<Mutex<Option<Result<std::path::PathBuf, String>>>>,
    /// 流量快照（设置页展示用，poll 里刷新）
    net_snapshot: Option<netstat::Snapshot>,
    /// 最近一次全库校验的摘要：(检查数, 异常数, 耗时 ms)
    last_verify: Option<(usize, usize, u64)>,
    /// 上次校验是不是中途被「停止」取消的
    last_verify_canceled: bool,
    /// 校验进度（后台线程写）
    audit_progress: Arc<Mutex<audit::AuditProgress>>,
    audit_cancel: Arc<AtomicBool>,
    /// 点过「停止」、当前这条还在跑完
    verify_cancelling: bool,
    /// 「校验全部 MOD」勾选的 5 个步骤（查工坊数据/比对版本/同步封面/包内路径与质检/sha1）
    verify_steps: [bool; 5],
    /// 是否打开「校验整个库」的步骤勾选弹窗
    dlg_verify_steps: bool,
    dlg_bundle: Option<BundleDialog>,
    dlg_migrate: Option<MigrateBox>,
    dlg_browse: Option<BrowseBox>,
    dlg_request_mode: Option<RequestModeBox>,
    rm_slot: Arc<Mutex<Option<diag::ProbeResult>>>,
    migrate_busy: bool,
    migrate_slot: Arc<Mutex<Option<Result<(String, migrate::MigrateOutcome), String>>>>,
    // ---- 工具箱 · VPK ----
    vpk_input: rune::TextEdit,
    vpk_filter: rune::TextEdit,
    vpk: Option<vpk::Vpk>,
    vpk_error: Option<String>,
    vpk_preview: Option<(String, String)>,
    vpk_msg: Option<String>,
    // ---- 工具箱 · VTF ----
    vtf_input: rune::TextEdit,
    vtf: Option<vtf::VtfInfo>,
    vtf_error: Option<String>,
    // ---- 工具箱 · 人物资源 ----
    char_catalog: Option<characters::CharCatalog>,
    char_error: Option<String>,
    char_sel: Option<usize>,
    /// 人物资源：0 全部 / 1 模型 / 2 贴图 / 3 脚本 / 4 语音
    char_tab: usize,
    /// 人物资源：扩展名筛选（空 = 全部类型）
    char_ext: String,
    char_kw: rune::TextEdit,
    char_page: usize,
    /// 人物资源：选中的资源下标（cat.resources）
    char_pick: Option<usize>,
    // ---- 工具箱 · 游戏路径 ----
    vn: Option<vanilla::Index>,
    vn_error: Option<String>,
    vn_kw: rune::TextEdit,
    /// 覆盖筛选：0 全部 / 1 相互覆盖 / 2 单一来源
    vn_overlap: usize,
    /// 生效来源筛选：0 全部 / 1 VPK / 2 散装
    vn_kind: usize,
    /// 排序：0 路径 A–Z / 1 来源数优先
    vn_order: usize,
    vn_page: usize,
    // ---- 工具箱 · 音效缓存 ----
    sc_dir: rune::TextEdit,
    sc_view: u8,
    sc_error: Option<String>,
    sc_result: Option<soundcache::RebuildResult>,
    sc_overview: Option<soundcache::Analysis>,
    sc_overview_error: Option<String>,
    sc_analysis: Option<soundcache::Analysis>,
    sc_analyze_error: Option<String>,
    sc_keyword: rune::TextEdit,
    sc_filter: usize,
    sc_page: usize,
    sc_sel: Option<usize>,
    // ---- 工具箱 · 服务器 ----
    srv_region: usize,
    srv_input: rune::TextEdit,
    srv_busy: bool,
    srv_error: Option<String>,
    srv_list: Vec<servers::ServerInfo>,
    srv_slot: Arc<Mutex<Option<Result<Vec<servers::ServerInfo>, String>>>>,
    /// 服务器页签：0 全部 / 1 收藏 / 2 已屏蔽 / 3 黑名单
    srv_tab: usize,
    /// 收藏的服务器地址
    srv_favs: Vec<String>,
    /// 屏蔽规则弹窗与编辑副本（value 用 TextEdit 承接输入，保存时同步回 draft）
    srv_block_open: bool,
    srv_block_draft: Vec<servers::ServerBlock>,
    srv_block_values: Vec<rune::TextEdit>,
    /// 全局服务器详情抽屉
    srv_detail_addr: Option<String>,
    srv_detail_loading: bool,
    srv_detail_players: Option<Result<Vec<servers::PlayerInfo>, String>>,
    srv_detail_rules: Option<Result<Vec<(String, String)>, String>>,
    srv_detail_slot: Arc<Mutex<Option<(String, Result<Vec<servers::PlayerInfo>, String>, Result<Vec<(String, String)>, String>)>>>,
    /// 地图筛选：0 全部 / 1 只看官方 / 2 只看第三方 / 3+ 指定地图（`srv_map_list` 下标 + 3）
    srv_f_map: usize,
    srv_f_map_name: String,
    /// 人数 / 延迟 / VAC 筛选（对应下拉选项下标）
    srv_f_players: usize,
    srv_f_ping: usize,
    srv_f_vac: usize,
    /// 表头排序：0 名称 / 1 地图 / 2 人数 / 3 延迟；None = 默认序
    srv_sort: Option<usize>,
    srv_sort_desc: bool,
    /// 当前打开的下拉菜单：0 区域 / 1 地图 / 2 人数 / 3 延迟 / 4 VAC
    srv_menu: Option<u8>,
    srv_menu_rect: [[f32; 4]; 5],
    /// 列表已放出多少行（「再显示 200 台」）
    srv_shown: usize,
    srv_sel: Option<String>,
    srv_one_busy: bool,
    srv_one_slot:
        Arc<Mutex<Option<Result<(servers::ServerInfo, Result<Vec<servers::PlayerInfo>, String>), String>>>>,
    srv_one: Option<servers::ServerInfo>,
    srv_one_error: Option<String>,
    srv_players: Option<Result<Vec<servers::PlayerInfo>, String>>,
    // ---- 工具箱 · 喷漆制作 ----
    sp_img: rune::TextEdit,
    sp_name: rune::TextEdit,
    sp_file: rune::TextEdit,
    sp_title: rune::TextEdit,
    sp_author: rune::TextEdit,
    sp_out: rune::TextEdit,
    /// 输出方式：0 = 输出到库，1 = VPK 到文件夹，2 = VTF + VMT 散文件
    sp_mode: usize,
    sp_size: usize,
    sp_fmt: usize,
    sp_ver: usize,
    sp_fit: usize,
    sp_mips: bool,
    sp_trans: bool,
    sp_ignorez: bool,
    sp_vmt: bool,
    sp_cover: bool,
    /// 着色器：0 = UnlitGeneric，1 = DecalModulate，2 = LightmappedGeneric
    sp_shader: usize,
    /// 打包明细分段：0 = 体积，1 = VMT，2 = mip
    sp_detail: usize,
    sp_src: Option<spray::Source>,
    sp_error: Option<String>,
    sp_result: Option<spray::SprayOutput>,
    sp_vmt_text: Option<String>,
    // ---- 动图喷漆（对齐主线「这一张 · 动图喷漆」） ----
    sp_animated: bool,
    /// 抽帧方式：0 = 自动（按 512 KB 预算均分），1 = 手动
    sp_extract_mode: usize,
    sp_max_frames: rune::TextEdit,
    sp_fps: rune::TextEdit,
    sp_manual_start: rune::TextEdit,
    sp_manual_count: rune::TextEdit,
    sp_manual_step: rune::TextEdit,
    /// 抽出来的帧（已适配到当前目标尺寸），与 sp_frame_keep 等长
    sp_frames: Vec<spray::Source>,
    sp_frame_keep: Vec<bool>,
    sp_frame_picker: bool,
    sp_source_frames: usize,
    sp_source_fps: u32,
    sp_extract_busy: bool,
    sp_extract_slot: Arc<Mutex<Option<Result<spray::DecodedFrames, String>>>>,
    /// 参数签名变了就重新抽帧（对齐主线对尺寸/格式/抽帧参数的 watch）
    sp_extract_sig: String,
    sp_fps_dirty: bool,
    // ---- 独立后台日志窗口 ----
    dbg_filter: usize,
    dbg_kw: rune::TextEdit,
    dbg_paused: bool,
    dbg_follow: bool,
    dbg_caches_open: bool,
    dbg_authors_open: bool,
    dbg_authors_clear_armed: bool,
    dbg_authors_note: String,
    dbg_caches_note: String,
    dbg_hint: String,
    dbg_copied_seq: Option<u64>,
    dbg_copied_at: u64,
    dbg_exported: Option<String>,
    debug_win_open: bool,
    dbg_close_requested: bool,
    debug_mode_applied: bool,
    debug_shortcut_at: Option<Instant>,
}

impl App {
    /// 由界面上的外观状态（设置页的 set_* 字段）拼出外观快照
    pub fn appearance_now(&self) -> Appearance {
        Appearance {
            dark: self.set_dark,
            accent: if self.set_accent >= Accent::ALL.len() {
                Accent::Custom
            } else {
                Accent::ALL[self.set_accent]
            },
            accent_custom: self.set_accent_custom,
            zoom: if self.zoom_dragging {
                self.applied.zoom
            } else {
                theme::clamp_zoom(self.set_zoom)
            },
            motion: MotionEffect::ALL[self.set_motion.min(MotionEffect::ALL.len() - 1)],
            motion_ms: self.set_motion_ms.clamp(100, 600),
            ease: MotionEase::ALL[self.set_ease.min(MotionEase::ALL.len() - 1)],
            fit: self.set_fit,
            view_mode: self.set_view_mode.min(2),
        }
    }

    /// 外观有变化时：重建 Kit / 全局令牌，并把各项写回 settings 字段（由 `sync_settings` 落盘）。
    /// 返回 true 表示这一帧需要重新渲染。
    fn sync_appearance(&mut self) -> bool {
        // 切页方向：导航页变化时记一下（视差推进用）
        if self.nav != self.last_nav {
            self.page_dir = if self.nav > self.last_nav { 1.0 } else { -1.0 };
            self.last_nav = self.nav;
            // 导航切换时驱动 .nav-thumb 滑块滑向新目标
            self.sync_nav_thumb(false);
        }
        let app = self.appearance_now();
        if app == self.applied {
            return false;
        }
        let prev = self.applied;
        self.kit = build_kit(&app);
        self.applied = app;
        // 主题/皮肤变更后同步滑块基色（含设置页淡出态）
        self.sync_nav_thumb(false);
        let fit_str = |v: usize| if v == 1 { "contain" } else { "cover" }.to_owned();
        self.settings.theme = Some(if app.dark { "dark" } else { "light" }.to_owned());
        // 留白皮肤已下线：雾璃是唯一外观，skin 字段不再写入（旧配置里的 liubai 被忽略）
        self.settings.accent = Some(app.accent.key().to_owned());
        let (ca, cb) = app.accent_custom_hex();
        self.settings.accent_custom = Some(AccentCustomCfg {
            a: Some(ca),
            b: Some(cb),
        });
        self.settings.font_scale = Some(theme::zoom_str(app.zoom));
        self.settings.view_mode = Some(theme::VIEW_MODE_KEYS[app.view_mode.min(2)].to_owned());
        self.settings.page_motion = Some(app.motion.key().to_owned());
        self.settings.page_motion_ms = Some(app.motion_ms);
        self.settings.page_motion_ease = Some(app.ease.key().to_owned());
        self.settings.cover_fit = Some(CoverFitCfg {
            workshop: Some(fit_str(app.fit[0])),
            card: Some(fit_str(app.fit[1])),
            row: Some(fit_str(app.fit[2])),
            detail: Some(fit_str(app.fit[3])),
        });
        // 列表显示方式反过来驱动库页的 view（大图 0 / 表格 1 / 缩略图 2）
        if app.view_mode != prev.view_mode {
            self.view = view_for_mode(app.view_mode);
            if self.view != 1 {
                self.order_editing = false;
                self.picked.clear();
            }
        }
        true
    }

    fn recompute(&mut self) {
        let q = self.query.text.trim().to_lowercase();
        let filter = self.filter;
        let filter_ok = |m: &ModItem| match filter {
            0 => true,
            1 => m.enabled,
            2 => !m.enabled,
            3 => m.is_workshop,
            4 => !m.is_workshop,
            _ => m.qc_invalid,
        };
        // 标签筛选：按设置里的标签来源（工坊 / 内容）取标签，选中多个时命中任一即可
        let content_source = self.settings.tag_source.as_deref() == Some("content");
        fn pick_tags<'a>(m: &'a ModItem, content: bool) -> &'a [String] {
            if content {
                &m.content_tags
            } else {
                &m.tags
            }
        }
        let tag_sel = &self.tag_sel;
        let tag_ok = |m: &ModItem| {
            tag_sel.is_empty()
                || tag_sel
                    .iter()
                    .any(|t| pick_tags(m, content_source).iter().any(|x| x == t))
        };
        let visible = |m: &ModItem| filter_ok(m) && tag_ok(m);
        // 每个 MOD（按 key 小写）属于哪个合集
        let mut group_of: HashMap<String, usize> = HashMap::new();
        for (gi, g) in self.groups.iter().enumerate() {
            for m in &g.members {
                group_of
                    .entry(m.replace('\\', "/").to_ascii_lowercase())
                    .or_insert(gi);
            }
        }
        // 统计仍按整库（不受合集隐藏影响）
        let mut base: Vec<usize> = Vec::with_capacity(self.mods.len());
        for (i, m) in self.mods.iter().enumerate() {
            if m.archived {
                continue;
            }
            if !q.is_empty() && !m.matches(&q) {
                continue;
            }
            base.push(i);
        }
        let total = base.len();
        let on = base.iter().filter(|&&i| self.mods[i].enabled).count();
        let shop = base.iter().filter(|&&i| self.mods[i].is_workshop).count();
        let local = total - shop;
        let invalid = base.iter().filter(|&&i| self.mods[i].qc_invalid).count();
        self.counts = [total, on, total - on, shop, invalid];
        self.filter_labels = vec![
            format!("全部 {}", total),
            format!("已启用 {}", on),
            format!("已禁用 {}", total - on),
            format!("创意工坊 {}", shop),
            format!("本地导入 {}", local),
            format!("无效 {}", invalid),
        ];

        // 成员列表：每个合集可见的成员（按合集内顺序）
        let member_idx = |g: &groups::Group| -> Vec<usize> {
            g.members
                .iter()
                .filter_map(|mk| {
                    let k = mk.replace('\\', "/").to_ascii_lowercase();
                    self.mods
                        .iter()
                        .position(|m| !m.archived && m.key.to_lowercase() == k)
                })
                .collect()
        };
        // 合集可见性：有成员，且（无查询或名称/成员命中）且（无筛选或成员命中筛选）
        let mut visible_groups: Vec<(usize, Vec<usize>)> = Vec::new();
        for (gi, g) in self.groups.iter().enumerate() {
            let members = member_idx(g);
            if members.is_empty() {
                continue;
            }
            let name_hit = q.is_empty() || g.name.to_lowercase().contains(&q);
            let q_ok = name_hit || members.iter().any(|&i| self.mods[i].matches(&q));
            let f_ok = filter == 0 || members.iter().any(|&i| visible(&self.mods[i]));
            if q_ok && f_ok {
                visible_groups.push((gi, members));
            }
        }
        let mut shown: Vec<Block> = Vec::new();
        if self.sort == 4 {
            // 按加载顺序：合集在第一顺位成员出现的位置占一块
            let mut emitted: HashSet<usize> = HashSet::new();
            for i in 0..self.mods.len() {
                if self.mods[i].archived {
                    continue;
                }
                let k = self.mods[i].key.replace('\\', "/").to_ascii_lowercase();
                if let Some(&gi) = group_of.get(&k) {
                    if emitted.insert(gi) {
                        if let Some((_, members)) =
                            visible_groups.iter().find(|(g, _)| *g == gi)
                        {
                            shown.push(Block::Group(gi));
                            if self.expanded_groups.contains(&self.groups[gi].id) {
                                for &mi in members {
                                    if visible(&self.mods[mi])
                                        && (q.is_empty() || self.mods[mi].matches(&q))
                                    {
                                        shown.push(Block::Mod(mi));
                                    }
                                }
                            }
                        }
                    }
                    continue;
                }
                if (q.is_empty() || self.mods[i].matches(&q)) && visible(&self.mods[i]) {
                    shown.push(Block::Mod(i));
                }
            }
        } else {
            let mut mods: Vec<usize> = base
                .iter()
                .copied()
                .filter(|&i| {
                    let k = self.mods[i].key.replace('\\', "/").to_ascii_lowercase();
                    !group_of.contains_key(&k) && visible(&self.mods[i])
                })
                .collect();
            match self.sort {
                // 主线默认排序就是按显示名（zh-CN collator）重排，不是加载顺序。
                // zh-CN 把直双引号排在直单引号之后，Rust 字节序相反，统一折算一下。
                0 | 1 => mods.sort_by(|&a, &b| {
                    self.mods[a]
                        .title
                        .to_lowercase()
                        .replace('"', "'")
                        .cmp(&self.mods[b].title.to_lowercase().replace('"', "'"))
                }),
                2 => mods.sort_by(|&a, &b| self.mods[b].size.cmp(&self.mods[a].size)),
                3 => mods.sort_by(|&a, &b| {
                    self.mods[b]
                        .modified_at
                        .unwrap_or(0)
                        .cmp(&self.mods[a].modified_at.unwrap_or(0))
                }),
                _ => {}
            }
            let mut gs = visible_groups.clone();
            if self.sort == 0 || self.sort == 1 {
                gs.sort_by(|a, b| {
                    self.groups[a.0]
                        .name
                        .to_lowercase()
                        .cmp(&self.groups[b.0].name.to_lowercase())
                });
            }
            for (gi, members) in gs {
                shown.push(Block::Group(gi));
                if self.expanded_groups.contains(&self.groups[gi].id) {
                    for mi in members {
                        if visible(&self.mods[mi])
                            && (q.is_empty() || self.mods[mi].matches(&q))
                        {
                            shown.push(Block::Mod(mi));
                        }
                    }
                }
            }
            for i in mods {
                shown.push(Block::Mod(i));
            }
        }
        self.shown = shown;
    }

    // ---- 检查更新 ----
    fn start_update_check(&mut self) {
        self.start_update_check_inner(false);
    }

    fn start_update_check_inner(&mut self, skip_confirm: bool) {
        if self.update_running {
            self.toast_info("正在检查更新，请稍候");
            return;
        }
        let idxs: Vec<usize> = if !self.picked.is_empty() {
            self.picked_indices()
        } else {
            self.mods
                .iter()
                .enumerate()
                .filter(|(_, m)| !m.archived && !m.workshop_id.is_empty())
                .map(|(i, _)| i)
                .collect()
        };
        let mut items: Vec<(String, String, String, Option<u64>)> = Vec::new();
        for i in idxs {
            let Some(m) = self.mods.get(i) else { continue };
            if m.archived || m.workshop_id.is_empty() {
                continue;
            }
            items.push((
                m.key.clone(),
                m.custom_title.clone().unwrap_or_else(|| m.title.clone()),
                m.workshop_id.clone(),
                m.workshop_updated,
            ));
        }
        if items.is_empty() {
            self.toast_info("没有工坊来源的 MOD 可检查（本地导入的 MOD 不参与更新检查）");
            return;
        }
        let n = items.len();
        let threshold = self.settings.bulk_confirm_threshold.unwrap_or(20);
        if !skip_confirm && threshold > 0 && n > threshold as usize {
            self.confirm = Some(ConfirmBox {
                title: format!("要检查 {n} 个 MOD 的更新？"),
                message: format!("超过「批量操作前确认」阈值（{threshold} 个）。"),
                detail: "整库检查会连续请求工坊接口，数量多时耗时较长，也容易触发 Steam 限流。"
                    .to_owned(),
                confirm_text: "开始检查".to_owned(),
                cancel_text: "取消".to_owned(),
                danger: false,
                action: ConfirmAction::StartUpdateCheck,
            });
            return;
        }
        self.update_dialog = Some(UpdateDialog {
            running: true,
            scanned: n,
            rows: Vec::new(),
            elapsed_ms: 0,
            only_newer: false,
        });
        self.update_running = true;
        let root = self.active_lib_root();
        let settings = self.settings.clone();
        let slot = self.update_slot.clone();
        std::thread::spawn(move || {
            let t = Instant::now();
            let rows = updates::run(&root, &items, &settings);
            if let Ok(mut g) = slot.lock() {
                *g = Some((rows, t.elapsed().as_millis() as u64, n));
            }
        });
    }

    /// 行内「更新」：先把工坊条目解析出下载地址，再交给下载页的下载任务
    fn start_mod_update(&mut self, id: &str) {
        if self.upd_fetching.is_some() {
            self.toast_info("正在解析上一个更新，请稍候");
            return;
        }
        self.upd_fetching = Some(id.to_owned());
        let settings = self.settings.clone();
        let slot = self.upd_slot.clone();
        let id2 = id.to_owned();
        std::thread::spawn(move || {
            let res = net::fetch_item(&id2, &settings);
            if let Ok(mut g) = slot.lock() {
                *g = Some((id2, res));
            }
        });
    }

    // ---- MOD 详情抽屉 ----
    /// 抽屉里的「校验」：对单个 MOD 读 VPK、算条目 CRC 并给出质检结论（后台线程）
    fn detail_verify(&mut self, idx: usize) {
        let Some(m) = self.mods.get(idx) else { return };
        if let Some(ext) = m.archive.as_deref() {
            self.toast_err(crate::archive::warning_of(ext));
            return;
        }
        if self.detail_checking.as_deref() == Some(m.key.as_str()) {
            return;
        }
        let key = m.key.clone();
        let title = m
            .custom_title
            .clone()
            .unwrap_or_else(|| m.title.clone());
        let size = m.size;
        if let Ok(mut g) = self.detail_check_slot.lock() {
            *g = None;
        }
        self.detail_checking = Some(key.clone());
        self.verify_hud_dismissed = false;
        if let Ok(mut g) = audit::one_state().lock() {
            *g = audit::OneVerifyState {
                running: true,
                status: 0,
                title: title.clone(),
                label: "准备中".into(),
                step: 0,
                steps: 5,
                percent: 0,
                message: String::new(),
                ended_at: 0,
            };
        }
        let root = self.active_lib_root();
        let game_dir = self.settings.game_dir();
        let slot = self.detail_check_slot.clone();
        std::thread::spawn(move || {
            crate::qc_engine::vanilla::init(game_dir.as_deref());
            // 与主线 `mod_qc` 同源：按合集作用域生成 v43 质检报告并落盘到
            // `<MOD 目录>/meta.json`，质检弹窗「立即质检」才会刷出基础/详细/武器三页。
            if let Ok(vpk_path) = crate::qc::resolve_inside(&root, &key) {
                let plan = crate::qc_engine::qc::plan(&root, &key);
                let want = crate::qc_engine::qc::file_key(&key);
                let mut found = None;
                for (file, rep, ok) in crate::qc_engine::qc::refresh_scope(&root, &plan) {
                    if crate::qc_engine::qc::file_key(&file) == want {
                        found = Some((rep, ok));
                        break;
                    }
                }
                let (report, stored) = match found {
                    Some((rep, ok)) => (rep, ok),
                    None => (crate::qc_engine::qc::run(&vpk_path), false),
                };
                if !stored {
                    let (sz, mt) = crate::qc_engine::addons::file_stamp(&vpk_path);
                    crate::qc_engine::addons::store_qc(&vpk_path, &root, &report, sz, mt);
                }
                debug_console::info(
                    "qc",
                    format!(
                        "质检 {key}：{}（{} 个文件，{} 条结论）",
                        report.verdict,
                        report.counts.file_count,
                        report.issues.len()
                    ),
                );
            }
            let mc = audit::inspect(&root, &key, &title, size, true, false);
            let summary = mc
                .steps
                .last()
                .map(|s| s.detail.clone())
                .unwrap_or_default();
            let failed = !mc.verify_ok;
            if let Ok(mut g) = audit::one_state().lock() {
                g.running = false;
                g.status = if failed { 2 } else { 1 };
                g.title = title.clone();
                g.step = 5;
                g.percent = 100;
                g.label = if failed { "校验失败".into() } else { "校验完成".into() };
                g.message = summary;
                g.ended_at = data::now_millis();
            }
            if let Ok(mut g) = slot.lock() {
                *g = Some((key, mc));
            }
        });
    }

    /// 抽屉缓存同步（每帧开头调用，只在 key/size 变化或结果回来时做事）
    fn sync_detail(&mut self) {
        let Some(idx) = self.selected else {
            self.detail_lightbox = false;
            if self.detail_qc_open {
                self.detail_qc_open = false;
                self.qc_ui.reset();
            }
            return;
        };
        let Some((key, size)) = self.mods.get(idx).map(|m| (m.key.clone(), m.size)) else {
            self.selected = None;
            self.detail_lightbox = false;
            if self.detail_qc_open {
                self.detail_qc_open = false;
                self.qc_ui.reset();
            }
            return;
        };
        // 拆包分析：选中项或文件大小变了才重新读目录树
        let stale = !matches!(&self.detail_unpack, Some((k, sz, _)) if k == &key && *sz == size);
        if stale {
            let root = self.active_lib_root();
            let res = views::detail::unpack(&root, &key);
            self.detail_unpack = Some((key.clone(), size, res));
        }
        // 校验结果回收：只用于结束「校验中」状态（结果已由 audit::inspect 落盘）。
        // 与主线一致：打开详情不自动校验，只有点「校验」按钮才触发。
        if let Ok(mut g) = self.detail_check_slot.lock() {
            if let Some((k, _mc)) = g.take() {
                if self.detail_checking.as_deref() == Some(k.as_str()) {
                    self.detail_checking = None;
                }
            }
        }
    }

    // ---- 清单（lists.json） ----
    fn open_lists_dialog(&mut self) {
        let root = self.active_lib_root();
        let lists = lists::load(&root);
        self.lists_dialog = Some(ListsDialog {
            lists,
            selected: 0,
            creating: None,
            renaming: None,
            error: None,
        });
    }

    fn list_import_input(&mut self) -> &mut rune::TextEdit {
        &mut self.list_import_text
    }

    fn list_coll_input_mut(&mut self) -> &mut rune::TextEdit {
        &mut self.list_coll_input
    }

    fn list_new_input(&mut self) -> &mut rune::TextEdit {
        self.lists_dialog
            .as_mut()
            .unwrap()
            .creating
            .as_mut()
            .unwrap()
    }

    fn list_rename_input(&mut self) -> &mut rune::TextEdit {
        &mut self
            .lists_dialog
            .as_mut()
            .unwrap()
            .renaming
            .as_mut()
            .unwrap()
            .1
    }

    /// 把对话框里的清单写回 lists.json
    fn lists_persist(&mut self) {
        let root = self.active_lib_root();
        let Some(d) = self.lists_dialog.as_ref() else { return };
        match lists::save(&root, &d.lists) {
            Ok(()) => {
                if let Some(d) = self.lists_dialog.as_mut() {
                    d.error = None;
                }
            }
            Err(e) => {
                if let Some(d) = self.lists_dialog.as_mut() {
                    d.error = Some(e.clone());
                }
                self.toast_err(format!("保存清单失败：{e}"));
            }
        }
    }

    fn lists_create(&mut self, name: &str) {
        let now = data::now_millis();
        let items: Vec<lists::ListItem> = self
            .picked_indices()
            .into_iter()
            .filter_map(|i| self.mods.get(i))
            .filter(|m| !m.archived)
            .map(lists::item_of_mod)
            .collect();
        let n_items = items.len();
        let Some(d) = self.lists_dialog.as_mut() else { return };
        match lists::create(&mut d.lists, name, items, now) {
            Ok(id) => {
                d.selected = d.lists.iter().position(|l| l.id == id).unwrap_or(0);
                d.creating = None;
                d.error = None;
                if n_items > 0 {
                    self.picked.clear();
                    self.recompute();
                }
                self.lists_persist();
                self.toast(format!(
                    "已新建清单「{}」{}",
                    name.trim(),
                    if n_items > 0 {
                        format!(" · 加入 {n_items} 个选中的 MOD")
                    } else {
                        String::new()
                    }
                ));
            }
            Err(e) => {
                if let Some(d) = self.lists_dialog.as_mut() {
                    d.error = Some(e);
                }
            }
        }
    }

    fn lists_add_picked(&mut self, id: &str) {
        let items: Vec<lists::ListItem> = self
            .picked_indices()
            .into_iter()
            .filter_map(|i| self.mods.get(i))
            .filter(|m| !m.archived)
            .map(lists::item_of_mod)
            .collect();
        if items.is_empty() {
            self.toast_info("先在库页勾选要加入清单的 MOD");
            return;
        }
        let now = data::now_millis();
        let Some(d) = self.lists_dialog.as_mut() else { return };
        let Some(list) = d.lists.iter_mut().find(|l| l.id == id) else { return };
        let added = lists::add_items(list, items, now);
        let total = list.mods.len();
        let name = list.name.clone();
        d.error = None;
        if added > 0 {
            self.lists_persist();
            self.toast(format!("已向清单「{name}」加入 {added} 个 MOD（共 {total} 个）"));
        } else {
            self.toast_info(format!("选中的 MOD 已经都在清单「{name}」里了"));
        }
    }

    fn lists_remove_item(&mut self, id: &str, file: &str) {
        let now = data::now_millis();
        let Some(d) = self.lists_dialog.as_mut() else { return };
        if let Some(list) = d.lists.iter_mut().find(|l| l.id == id) {
            if lists::remove_item(list, file, now) {
                self.lists_persist();
            }
        }
    }

    fn lists_rename(&mut self, id: &str, name: &str) {
        let name = name.trim();
        if name.is_empty() {
            if let Some(d) = self.lists_dialog.as_mut() {
                d.error = Some("清单名称不能为空".to_owned());
            }
            return;
        }
        let Some(d) = self.lists_dialog.as_mut() else { return };
        if d.lists.iter().any(|l| l.id != id && l.name == name) {
            d.error = Some(format!("已经有叫「{name}」的清单了"));
            return;
        }
        let now = data::now_millis();
        if let Some(list) = d.lists.iter_mut().find(|l| l.id == id) {
            list.name = name.to_owned();
            list.updated_at = now;
        }
        d.renaming = None;
        self.lists_persist();
        self.toast(format!("已重命名为「{name}」"));
    }

    fn lists_delete(&mut self, id: &str) {
        let Some(d) = self.lists_dialog.as_mut() else { return };
        let Some(pos) = d.lists.iter().position(|l| l.id == id) else { return };
        let removed = d.lists.remove(pos);
        if d.selected >= d.lists.len() {
            d.selected = d.lists.len().saturating_sub(1);
        }
        d.renaming = None;
        self.lists_persist();
        self.toast(format!("已删除清单「{}」（库里的 VPK 文件未改动）", removed.name));
    }

    /// 应用清单：启用清单内的 MOD、关闭清单外的 MOD，并写回 state.json 与游戏目录
    /// 应用清单：先更新库内启用状态，再在后台逐条推送到游戏 addons 并显示进度
    fn lists_apply(&mut self, id: &str) {
        if self.apply_running {
            self.toast("正在应用上一份清单，请稍候");
            return;
        }
        let Some(list) = self
            .lists_dialog
            .as_ref()
            .and_then(|d| d.lists.iter().find(|l| l.id == id).cloned())
        else {
            return;
        };
        let set: HashSet<String> = list
            .mods
            .iter()
            .map(|i| i.file.replace('\\', "/").to_ascii_lowercase())
            .collect();
        let mut updates: Vec<(String, bool)> = Vec::new();
        let mut on = 0usize;
        let mut off = 0usize;
        for m in self.mods.iter_mut().filter(|m| !m.archived) {
            let want = set.contains(&m.key.replace('\\', "/").to_ascii_lowercase());
            if m.enabled != want {
                m.enabled = want;
                updates.push((m.key.clone(), want));
                if want {
                    on += 1;
                } else {
                    off += 1;
                }
            }
        }
        let missing = list
            .mods
            .iter()
            .filter(|it| {
                let t = it.file.replace('\\', "/").to_ascii_lowercase();
                !self
                    .mods
                    .iter()
                    .any(|m| !m.archived && m.key.replace('\\', "/").to_ascii_lowercase() == t)
            })
            .count();
        for (k, en) in &updates {
            if *en {
                self.enabled.insert(k.clone());
            } else {
                self.enabled.remove(k);
            }
        }
        let root = self.active_lib_root();
        if !updates.is_empty() {
            if let Err(e) = data::update_enabled_state(&root, &updates) {
                self.toast_err(format!("保存启用状态失败：{e}"));
            }
        }
        self.recompute();

        let Some(game_dir) = self.settings.game_dir() else {
            self.toast_err("还没有设置游戏目录，无法推送到游戏");
            return;
        };
        let game_dir = PathBuf::from(game_dir);
        let list_name = list.name.clone();
        let snapshot: Vec<(String, u64, bool)> = self
            .mods
            .iter()
            .filter(|m| !m.archived)
            .map(|m| (m.key.clone(), m.size, m.enabled))
            .collect();
        self.apply_cancel.store(false, Ordering::Relaxed);
        self.apply_running = true;
        self.apply_dialog_open = true;
        if let Ok(mut g) = self.apply_progress.lock() {
            *g = game::ApplyProgress {
                phase: "start",
                list_name: list_name.clone(),
                total: snapshot.iter().filter(|m| m.2).count(),
                enabled: on,
                disabled: off,
                missing,
                ..game::ApplyProgress::default()
            };
        }
        let prog = self.apply_progress.clone();
        let cancel = self.apply_cancel.clone();
        std::thread::spawn(move || {
            if let Err(e) = game::sync_game_with_progress(
                &game_dir,
                &root,
                &snapshot,
                &list_name,
                &prog,
                &cancel,
            ) {
                if e != "已停止" {
                    if let Ok(mut g) = prog.lock() {
                        g.phase = "error";
                        g.message = e.clone();
                        g.finished_at = data::now_millis();
                    }
                }
            }
        });
    }

    /// 打开「分享清单」弹窗：生成分享码与二维码
    fn lists_open_share(&mut self, id: &str) {
        let Some(list) = self
            .lists_dialog
            .as_ref()
            .and_then(|d| d.lists.iter().find(|l| l.id == id).cloned())
        else {
            return;
        };
        match lists::encode_share(&list.name, &list.mods) {
            Ok(code) => {
                let qr = share_qr::render_png(&code).ok();
                self.list_share_id = Some(id.to_owned());
                self.list_share_code = code;
                self.list_share_qr = qr;
            }
            Err(e) => self.toast_err(e),
        }
    }

    /// 导入分享码，建成新清单并选中
    fn lists_import_share(&mut self) {
        let raw = self.list_import_text.text.clone();
        match lists::decode_share(&raw) {
            Ok((name, items)) => {
                let now = data::now_millis();
                let root = self.active_lib_root();
                let mut all = lists::load(&root);
                match lists::create(&mut all, &name, items, now) {
                    Ok(new_id) => {
                        if let Err(e) = lists::save(&root, &all) {
                            self.toast_err(format!("保存清单失败：{e}"));
                            return;
                        }
                        self.list_import_open = false;
                        self.list_import_text = rune::TextEdit::new("");
                        self.list_import_error = None;
                        if let Some(d) = self.lists_dialog.as_mut() {
                            d.lists = all;
                            d.selected = d.lists.iter().position(|l| l.id == new_id).unwrap_or(0);
                        }
                        self.toast(format!("已导入清单《{name}》"));
                    }
                    Err(e) => self.list_import_error = Some(e),
                }
            }
            Err(e) => self.list_import_error = Some(e),
        }
    }

    /// 从 Steam 工坊合集导入清单（只记引用，不下载本体）
    fn lists_import_collection(&mut self) {
        let raw = self.list_coll_input.text.trim();
        let id: String = if let Some(pos) = raw.find("id=") {
            raw[pos + 3..].chars().take_while(|c| c.is_ascii_digit()).collect()
        } else if !raw.is_empty() && raw.bytes().all(|b| b.is_ascii_digit()) {
            raw.to_owned()
        } else {
            String::new()
        };
        if id.len() < 4 {
            self.toast_err("看不懂这个地址。可以直接粘贴合集 id（一串数字）或它的创意工坊链接");
            return;
        }
        let cfg = self.settings.clone();
        let slot = self.list_coll_slot.clone();
        if let Ok(mut g) = slot.lock() {
            *g = None;
        }
        self.list_coll_loading = true;
        std::thread::spawn(move || {
            let res = match net::fetch_item(&id, &cfg) {
                Ok(item) if item.is_collection => {
                    let children: Vec<(String, String)> = item
                        .children
                        .iter()
                        .filter(|c| !c.id.is_empty())
                        .map(|c| (c.id.clone(), c.title.clone()))
                        .collect();
                    Ok((item.title, children))
                }
                Ok(_) => Err("这个链接是单个物品，不是合集。单个物品可以直接下载，不用走清单".into()),
                Err(e) => Err(e),
            };
            if let Ok(mut g) = slot.lock() {
                *g = Some(res);
            }
        });
    }

    /// 消费合集导入后台结果
    fn sync_list_collection(&mut self) {
        if !self.list_coll_loading {
            return;
        }
        let taken = self.list_coll_slot.lock().ok().and_then(|mut g| g.take());
        let Some(res) = taken else { return };
        self.list_coll_loading = false;
        match res {
            Ok((title, children)) => {
                if children.is_empty() {
                    self.toast_err("这个合集里没有物品");
                    return;
                }
                let name: String = title.trim().chars().take(40).collect::<String>();
                let name = if name.is_empty() { "未命名合集".to_owned() } else { name };
                let items: Vec<lists::ListItem> = children
                    .into_iter()
                    .map(|(id, title)| lists::ListItem {
                        file: format!("{id}/{id}.vpk"),
                        title: Some(title),
                        workshop_id: Some(id),
                        group_id: None,
                        group_name: None,
                    })
                    .collect();
                let n = items.len();
                let now = data::now_millis();
                let root = self.active_lib_root();
                let mut all = lists::load(&root);
                match lists::create(&mut all, &name, items, now) {
                    Ok(new_id) => {
                        if let Err(e) = lists::save(&root, &all) {
                            self.toast_err(format!("保存清单失败：{e}"));
                            return;
                        }
                        self.list_coll_open = false;
                        self.list_coll_input = rune::TextEdit::new("");
                        if let Some(d) = self.lists_dialog.as_mut() {
                            d.lists = all;
                            d.selected = d.lists.iter().position(|l| l.id == new_id).unwrap_or(0);
                        }
                        self.toast(format!("已导入合集《{name}》，{n} 个条目（只记引用，没有下载 MOD 本体）"));
                    }
                    Err(e) => self.toast_err(e),
                }
            }
            Err(e) => self.toast_err(e),
        }
    }

    // ---- 标签筛选 ----
    fn tag_source_content(&self) -> bool {
        self.settings.tag_source.as_deref() == Some("content")
    }

    /// 勾选 / 取消一个标签并重算列表
    fn toggle_tag(&mut self, raw: &str) {
        if let Some(pos) = self.tag_sel.iter().position(|t| t == raw) {
            self.tag_sel.remove(pos);
        } else {
            self.tag_sel.push(raw.to_owned());
        }
        self.recompute();
    }

    /// 整组全选 / 全不选
    fn toggle_tag_group(&mut self, raws: &[String], all_on: bool) {
        if all_on {
            for r in raws {
                if !self.tag_sel.iter().any(|t| t == r) {
                    self.tag_sel.push(r.clone());
                }
            }
        } else {
            self.tag_sel.retain(|t| !raws.iter().any(|r| r == t));
        }
        self.recompute();
    }

    fn clear_tags(&mut self) {
        if self.tag_sel.is_empty() {
            return;
        }
        self.tag_sel.clear();
        self.recompute();
    }

    // ---- 校验 / 质检 / 冲突检测 ----
    fn start_audit(&mut self, kind: JobKind) {
        self.start_audit_inner(kind, false, None);
    }

    fn start_audit_inner(
        &mut self,
        kind: JobKind,
        skip_confirm: bool,
        override_files: Option<Vec<String>>,
    ) {
        if self.audit_running {
            self.toast_info("已有检查正在进行，请等它跑完");
            return;
        }
        let mut items: Vec<(String, String, u64)> = Vec::new();
        if let Some(files) = override_files.as_ref() {
            for key in files {
                if let Some(m) = self
                    .mods
                    .iter()
                    .find(|m| &m.key == key && m.archive.is_none())
                {
                    items.push((
                        m.key.clone(),
                        m.custom_title.clone().unwrap_or_else(|| m.title.clone()),
                        m.size,
                    ));
                }
            }
        } else if self.picked.is_empty() {
            for m in self.mods.iter().filter(|m| !m.archived && m.archive.is_none()) {
                items.push((
                    m.key.clone(),
                    m.custom_title.clone().unwrap_or_else(|| m.title.clone()),
                    m.size,
                ));
            }
        } else {
            for i in self.picked_indices() {
                if self.mods[i].archive.is_some() {
                    continue;
                }
                let m = &self.mods[i];
                items.push((
                    m.key.clone(),
                    m.custom_title.clone().unwrap_or_else(|| m.title.clone()),
                    m.size,
                ));
            }
        }
        if items.is_empty() {
            self.toast_info("没有可检查的 MOD");
            return;
        }
        let n = items.len();
        let threshold = self.settings.bulk_confirm_threshold.unwrap_or(20);
        if !skip_confirm
            && matches!(kind, JobKind::Qc | JobKind::Conflict)
            && threshold > 0
            && n > threshold as usize
        {
            self.confirm = Some(ConfirmBox {
                title: format!("要对 {n} 个 MOD 执行批量检查？"),
                message: format!("超过「批量操作前确认」阈值（{threshold} 个）。"),
                detail: "质检与冲突检测都要逐个读 VPK 目录树，数量多时耗时较长。".to_owned(),
                confirm_text: "开始".to_owned(),
                cancel_text: "取消".to_owned(),
                danger: false,
                action: ConfirmAction::RunAudit { kind, files: override_files },
            });
            return;
        }
        self.audit_dialog = Some(AuditDialog {
            kind,
            running: true,
            rows: Vec::new(),
            conflicts: Vec::new(),
            scanned: n,
            failed: Vec::new(),
            total_paths: 0,
            elapsed_ms: 0,
            only_bad: false,
            focus: None,
        });
        self.audit_running = true;
        self.verify_cancelling = false;
        self.audit_cancel.store(false, Ordering::Relaxed);
        if let Ok(mut g) = self.audit_progress.lock() {
            *g = audit::AuditProgress {
                total: n,
                running: true,
                ..audit::AuditProgress::default()
            };
        }
        let root = self.active_lib_root();
        let slot = self.audit_slot.clone();
        let cancel = self.audit_cancel.clone();
        let progress = self.audit_progress.clone();
        std::thread::spawn(move || {
            let out = audit::run_with(&root, kind, &items, &cancel, &progress);
            if let Ok(mut g) = slot.lock() {
                *g = Some(out);
            }
        });
    }

    /// 发起一次工坊解析（后台线程请求 Steam 接口，`poll` 里取回结果）
    fn resolve_workshop(&mut self, _tx: &mut Tx) {
        if self.ws_busy {
            return;
        }
        let raw = self.ws_input.text.trim().to_owned();
        let Some(id) = net::parse_id(&raw) else {
            self.ws_error = Some(
                "没有识别到工坊物品 id：请粘贴 steamcommunity.com 的工坊链接，或直接输入数字 id"
                    .to_owned(),
            );
            self.ws_item = None;
            return;
        };
        self.resolve_workshop_id(&id);
    }

    fn resolve_workshop_id(&mut self, id: &str) {
        if self.ws_busy {
            return;
        }
        let id = id.to_owned();
        self.ws_input = rune::TextEdit::new(&id);
        self.ws_busy = true;
        self.ws_error = None;
        self.ws_item = None;
        self.ws_reset_shots();
        if let Ok(mut g) = self.ws_slot.lock() {
            *g = None;
        }
        let settings = self.settings.clone();
        let slot = self.ws_slot.clone();
        std::thread::spawn(move || {
            let r = net::fetch_item(&id, &settings);
            if let Ok(mut g) = slot.lock() {
                *g = Some(r);
            }
        });
    }

    /// 解析成功记一笔（对齐原版 rememberView）：从当前位置往前截断，同一条只刷新快照
    fn ws_remember(&mut self, item: WorkshopItem) {
        let snap = WsHistEntry {
            key: format!("item:{}", item.id),
            title: item.title.clone(),
            at: data::now_millis(),
            input: format!(
                "https://steamcommunity.com/sharedfiles/filedetails/?id={}",
                item.id
            ),
            item,
        };
        let keep = (self.ws_hist_idx + 1).clamp(0, self.ws_hist.len() as i64) as usize;
        self.ws_hist.truncate(keep);
        if self.ws_hist.last().map(|e| e.key == snap.key).unwrap_or(false) {
            if let Some(last) = self.ws_hist.last_mut() {
                *last = snap;
            }
        } else {
            self.ws_hist.push(snap);
        }
        while self.ws_hist.len() > 50 {
            self.ws_hist.remove(0);
        }
        self.ws_hist_idx = self.ws_hist.len() as i64 - 1;
    }

    fn ws_hist_can_back(&self) -> bool {
        self.ws_hist_idx > 0
    }

    fn ws_hist_can_forward(&self) -> bool {
        self.ws_hist_idx >= 0 && (self.ws_hist_idx as usize) + 1 < self.ws_hist.len()
    }

    /// 切到历史第 `idx` 条：只换快照、填回输入框，不重新解析
    fn ws_show_hist(&mut self, idx: usize) {
        let Some(e) = self.ws_hist.get(idx) else {
            return;
        };
        let item = e.item.clone();
        let input = e.input.clone();
        self.ws_hist_idx = idx as i64;
        self.ws_hist_open = false;
        self.ws_error = None;
        self.ws_input = rune::TextEdit::new(&input);
        self.ws_reset_shots();
        self.ws_item = Some(item);
        self.ws_sync_pick();
    }

    /// 合集解析完成后默认勾选「还没在库里」的子项（对齐主线 `picked` 初始值）
    fn ws_sync_pick(&mut self) {
        let picks: Vec<String> = self
            .ws_item
            .as_ref()
            .filter(|it| it.is_collection)
            .map(|it| {
                it.children
                    .iter()
                    .filter(|c| !views::workshop::has_local(&self.settings, &c.id))
                    .map(|c| c.id.clone())
                    .collect()
            })
            .unwrap_or_default();
        self.ws_pick = picks;
    }

    fn ws_toggle_pick(&mut self, id: &str) {
        if let Some(pos) = self.ws_pick.iter().position(|x| x == id) {
            self.ws_pick.remove(pos);
        } else {
            self.ws_pick.push(id.to_owned());
        }
    }

    fn ws_toggle_pick_all(&mut self) {
        let all: Vec<String> = self
            .ws_item
            .as_ref()
            .filter(|it| it.is_collection)
            .map(|it| it.children.iter().map(|c| c.id.clone()).collect())
            .unwrap_or_default();
        if !all.is_empty() && self.ws_pick.len() >= all.len() {
            self.ws_pick.clear();
        } else {
            self.ws_pick = all;
        }
    }

    fn ws_back(&mut self) {
        if self.ws_hist_can_back() {
            self.ws_show_hist((self.ws_hist_idx - 1) as usize);
        }
    }

    fn ws_forward(&mut self) {
        if self.ws_hist_can_forward() {
            self.ws_show_hist((self.ws_hist_idx + 1) as usize);
        }
    }

    fn ws_toggle_hist(&mut self) {
        self.ws_hist_open = !self.ws_hist_open;
    }

    /// 当前解析结果的图片列表：`(原图地址, 是否封面)`。封面排第一，后接网页轮播截图（去重）
    fn ws_shot_list(&self) -> Vec<(String, bool)> {
        let Some(item) = &self.ws_item else {
            return Vec::new();
        };
        let mut out: Vec<(String, bool)> = Vec::new();
        let cover = item.preview_url.trim();
        if !cover.is_empty() {
            out.push((cover.to_owned(), true));
        }
        for s in &item.screenshots {
            let s = s.trim();
            if !s.is_empty() && !out.iter().any(|(u, _)| u == s) {
                out.push((s.to_owned(), false));
            }
        }
        out
    }

    /// 切到新的解析结果 / 历史快照时关掉灯箱（图片字节按 URL 缓存，可跨条目复用）
    fn ws_reset_shots(&mut self) {
        self.ws_light = None;
    }

    fn ws_shot_request(&mut self, key: String, url: String) {
        if !self.ws_shot_busy.insert(key.clone()) {
            return;
        }
        let settings = self.settings.clone();
        let rx = self.ws_shot_rx.clone();
        std::thread::spawn(move || {
            let res = net::fetch_image_bytes(&url, &settings, 12 * 1024 * 1024).ok();
            if let Ok(mut g) = rx.lock() {
                g.push((key, res));
            }
        });
    }

    /// 下载页任务缩略图：后台抓取并写入本地缓存，下一帧直接命中 Store
    fn sync_dl_thumbs(&mut self) -> bool {
        let mut dirty = false;
        let arrived: Vec<(String, Option<Vec<u8>>)> = self
            .dl_thumb_rx
            .lock()
            .ok()
            .map(|mut g| g.drain(..).collect())
            .unwrap_or_default();
        for (url, res) in arrived {
            self.dl_thumb_busy.remove(&url);
            if let Some(bytes) = res {
                let dir = views::downloads::dl_thumb_cache_dir();
                let _ = std::fs::create_dir_all(&dir);
                let _ = std::fs::write(
                    dir.join(format!("{}.jpg", views::downloads::dl_thumb_key(&url))),
                    &bytes,
                );
                if let Ok(mut st) = self.store.lock() {
                    let _ = st.thumb_bytes(&format!("dl-{url}"), Some(&bytes), 64.0);
                }
                dirty = true;
            }
        }
        if self.nav == 3 {
            let urls: Vec<String> = self
                .downloads
                .iter()
                .filter_map(|t| t.thumb.clone())
                .collect();
            for url in urls {
                if self.dl_thumb_busy.contains(&url) {
                    continue;
                }
                let key = format!("dl-{url}");
                let cached = self
                    .store
                    .lock()
                    .ok()
                    .and_then(|mut st| st.thumb_bytes(&key, None, 64.0))
                    .is_some()
                    || views::downloads::dl_thumb_cache_dir()
                        .join(format!("{}.jpg", views::downloads::dl_thumb_key(&url)))
                        .exists();
                if cached {
                    continue;
                }
                self.dl_thumb_busy.insert(url.clone());
                let req_url = if url.contains("steamusercontent.com/ugc/") {
                    let sep = if url.contains('?') { "&" } else { "?" };
                    format!("{url}{sep}imw=192&imh=192&ima=fit&impolicy=Letterbox")
                } else {
                    url.clone()
                };
                let settings = self.settings.clone();
                let rx = self.dl_thumb_rx.clone();
                std::thread::spawn(move || {
                    let res = net::fetch_image_bytes(&req_url, &settings, 4 * 1024 * 1024).ok();
                    if let Ok(mut g) = rx.lock() {
                        g.push((url, res));
                    }
                });
            }
        }
        dirty
    }

    /// 按需取图：缩略图每张都取，大图只在灯箱打开当前这张时取
    fn ws_ensure_shots(&mut self) {
        let urls = self.ws_shot_list();
        let light = self.ws_light;
        for (i, (u, _)) in urls.iter().enumerate() {
            let tk = format!("t:{u}");
            if !self.ws_shot_imgs.contains_key(&tk) && !self.ws_shot_busy.contains(&tk) {
                self.ws_shot_request(tk, net::shot_url(u, 320, 320));
            }
            if light == Some(i) {
                let bk = format!("b:{u}");
                if !self.ws_shot_imgs.contains_key(&bk) && !self.ws_shot_busy.contains(&bk) {
                    self.ws_shot_request(bk, net::shot_url(u, 1920, 1920));
                }
            }
        }
        // 图缓存只留当前条目用得到的，别让会话里无限涨
        if self.ws_shot_imgs.len() > 48 {
            let mut keep: HashSet<String> = HashSet::new();
            for (u, _) in &urls {
                keep.insert(format!("t:{u}"));
                keep.insert(format!("b:{u}"));
            }
            self.ws_shot_imgs.retain(|k, _| keep.contains(k));
        }
    }

    /// 灯箱上一张 / 下一张（到头就停，不循环）
    fn ws_light_step(&mut self, d: i32) {
        let Some(cur) = self.ws_light else {
            return;
        };
        let n = self.ws_shot_list().len();
        if n == 0 {
            self.ws_light = None;
            return;
        }
        let next = ((cur as i32) + d).clamp(0, n as i32 - 1) as usize;
        self.ws_light = Some(next);
    }

    /// 拉一页工坊浏览列表（后台线程请求，poll 里取回）
    fn ws_browse(&mut self, page: u32) {
        if self.ws_browse_busy {
            return;
        }
        const SORTS: [&str; 5] = [
            "recent_updated",
            "trend",
            "newest",
            "top_rated",
            "most_subscribed",
        ];
        let sort = SORTS.get(self.ws_browse_sort).copied().unwrap_or("recent_updated");
        let q = net::BrowseQuery {
            page,
            sort: sort.to_owned(),
            search: self.ws_browse_applied.clone(),
            tags: self.ws_browse_tags.clone(),
            match_all: self.ws_browse_match_all,
            excluded_tags: self.ws_browse_excl.clone(),
            recent_votes: self.ws_browse_recent,
            filetype: self.ws_browse_type,
            cursor: None,
        };
        self.ws_browse_busy = true;
        self.ws_browse_error = None;
        if let Ok(mut g) = self.ws_browse_slot.lock() {
            *g = None;
        }
        let settings = self.settings.clone();
        let slot = self.ws_browse_slot.clone();
        std::thread::spawn(move || {
            let r = net::browse(&q, &settings);
            if let Ok(mut g) = slot.lock() {
                *g = Some(r);
            }
        });
    }

    /// 从浏览卡片打开：切到解析页，可顺带自动加入下载
    fn ws_open_item(&mut self, id: &str, dl: bool, tx: &mut Tx) {
        self.ws_tab = 1;
        self.ws_input = rune::TextEdit::new(id);
        self.ws_auto_dl = dl;
        self.resolve_workshop(tx);
    }

    /// 收藏 / 取消收藏：写回 favorites.json，并同步角标数量
    fn fav_toggle(&mut self, item: favorites::FavoriteItem) {
        let id = item.id.clone();
        if self.favorites.iter().any(|f| f.id == id) {
            self.favorites = favorites::remove(&id);
        } else {
            self.favorites = favorites::add(item);
            self.fav_ensure_previews();
        }
        self.favorites_count = self.favorites.len();
    }

    fn fav_remove(&mut self, id: &str) {
        self.favorites = favorites::remove(id);
        self.favorites_count = self.favorites.len();
    }

    /// 给收藏里还没抓过封面的条目后台拉图（字节写进 fav_previews，poll 里进图片缓存）
    fn fav_ensure_previews(&mut self) {
        let mut jobs: Vec<(String, String)> = Vec::new();
        for f in &self.favorites {
            if self.fav_fetched.contains(&f.id) {
                continue;
            }
            if let Some(url) = f.preview_url.as_deref() {
                if url.trim().is_empty() {
                    continue;
                }
                self.fav_fetched.insert(f.id.clone());
                jobs.push((f.id.clone(), url.to_owned()));
            }
        }
        for (id, url) in jobs {
            let map = self.fav_previews.clone();
            let settings = self.settings.clone();
            std::thread::spawn(move || {
                if let Ok(bytes) = net::fetch_url_bytes(&url, &settings, 3 * 1024 * 1024) {
                    if let Ok(mut g) = map.lock() {
                        g.insert(id, bytes);
                    }
                }
            });
        }
    }

    /// 把解析结果加入下载队列：
    /// - 单个物品：带完整元数据的任务（跳过解析阶段，直接用详情给的直链）
    /// - 合集（深链自动下载）：把全部子项逐个入队
    fn start_download(&mut self, item: WorkshopItem) {
        if item.is_collection {
            let Some(lib) = self.settings.active_library().cloned() else {
                self.toast_err("下载需要一个 MOD 库：请先在「库」页新建一个库");
                return;
            };
            let settings = Arc::new(self.settings.clone());
            for ch in &item.children {
                if self.dlq.has_active_for(&ch.id) {
                    continue;
                }
                self.dlq.enqueue(dlq::NewTask::brief(
                    ch.id.clone(),
                    ch.title.clone(),
                    ch.preview_url.clone(),
                    ch.size,
                    ch.file_url.clone(),
                    &lib,
                    settings.clone(),
                ));
            }
            return;
        }
        if item.file_url.is_empty() {
            return;
        }
        if self.dlq.has_active_for(&item.id) {
            self.toast_info("这个物品已在下载队列中");
            return;
        }
        let Some(lib) = self.settings.active_library().cloned() else {
            self.toast_err("下载需要一个 MOD 库：请先在「库」页新建一个库");
            return;
        };
        let settings = Arc::new(self.settings.clone());
        let deps = if self.ws_with_deps {
            item.required_items.clone()
        } else {
            Vec::new()
        };
        self.dlq
            .enqueue(dlq::NewTask::from_item(item, &lib, settings));
        self.enqueue_required_items(&deps);
    }

    /// 把必需物品依赖一起塞进下载队列（已在队列里的跳过）
    fn enqueue_required_items(&mut self, deps: &[net::RequiredItem]) {
        if !self.ws_with_deps || deps.is_empty() {
            return;
        }
        let Some(lib) = self.settings.active_library().cloned() else {
            return;
        };
        let settings = Arc::new(self.settings.clone());
        let mut added = 0usize;
        for d in deps {
            if self.dlq.has_active_for(&d.id) {
                continue;
            }
            self.dlq.enqueue(dlq::NewTask::brief(
                d.id.clone(),
                d.title.clone(),
                d.preview_url.clone().unwrap_or_default(),
                0,
                String::new(),
                &lib,
                settings.clone(),
            ));
            added += 1;
        }
        if added > 0 {
            self.toast(format!("连同依赖一起下载：已加入 {added} 个必需物品"));
        }
    }

    /// 合集页「作为合集下载」：勾选的子项归为一组，全部下完后自动建库内合集
    fn enqueue_as_group(&mut self) {
        let Some(item) = self.ws_item.clone() else {
            return;
        };
        if !item.is_collection || self.ws_pick.is_empty() {
            return;
        }
        let Some(lib) = self.settings.active_library().cloned() else {
            self.toast_err("下载需要一个 MOD 库：请先在「库」页新建一个库");
            return;
        };
        let gid = format!("col-{}", item.id);
        if self
            .dlq
            .snapshot()
            .iter()
            .any(|t| t.group.as_deref() == Some(gid.as_str()))
        {
            self.toast_info("这个合集已经在下载队列里了");
            return;
        }
        let name = if item.cn_title.as_deref().unwrap_or("").trim().is_empty() {
            if item.title.trim().is_empty() {
                "工坊合集".to_owned()
            } else {
                item.title.clone()
            }
        } else {
            item.cn_title.clone().unwrap()
        };
        let settings = Arc::new(self.settings.clone());
        let mut ok = 0usize;
        let mut dup = 0usize;
        for ch in &item.children {
            if !self.ws_pick.iter().any(|id| id == &ch.id) {
                continue;
            }
            if self.dlq.has_active_for(&ch.id) {
                dup += 1;
                continue;
            }
            let mut req = dlq::NewTask::brief(
                ch.id.clone(),
                ch.title.clone(),
                ch.preview_url.clone(),
                ch.size,
                ch.file_url.clone(),
                &lib,
                settings.clone(),
            );
            req.group = Some((gid.clone(), name.clone()));
            self.dlq.enqueue(req);
            ok += 1;
        }
        if ok > 0 {
            self.toast(format!("已把「{name}」作为合集加入下载队列（{ok} 个文件）"));
        } else if dup > 0 {
            self.toast_info(format!("{dup} 个物品都已在队列中"));
        }
    }

    /// 打开首页「订阅管理」弹窗并拉一次列表。
    fn open_subs_dialog(&mut self) {
        self.dlg_subs = Some(views::subs_dialog::SubsDialog {
            items: Vec::new(),
            kw: rune::TextEdit::new(""),
            sub_id: rune::TextEdit::new(""),
            loading: true,
            error: None,
            busy_id: None,
            subscribing: false,
        });
        self.start_subs_load();
    }

    /// 后台拉取当前账号的订阅列表。
    fn start_subs_load(&mut self) {
        if let Some(d) = self.dlg_subs.as_mut() {
            d.loading = true;
            d.error = None;
        } else {
            return;
        }
        let cfg = self.settings.clone();
        let slot = self.subs_slot.clone();
        if let Ok(mut g) = slot.lock() {
            *g = None;
        }
        std::thread::spawn(move || {
            let res = steamsubs::subscriptions(&cfg);
            if let Ok(mut g) = slot.lock() {
                *g = Some(res);
            }
        });
    }

    /// 从输入框的纯数字或工坊链接里抠出工坊 ID。
    fn parse_workshop_id(raw: &str) -> Option<String> {
        let digits: String = raw
            .chars()
            .skip_while(|c| !c.is_ascii_digit())
            .take_while(|c| c.is_ascii_digit())
            .collect();
        (digits.len() >= 4 && digits.len() <= 20).then_some(digits)
    }

    /// 按工坊 ID 或链接订阅。
    fn subs_subscribe(&mut self, raw: &str) {
        let Some(id) = Self::parse_workshop_id(raw) else {
            self.toast_err("没认出工坊 ID：填纯数字，或直接粘贴创意工坊物品链接");
            return;
        };
        if self
            .dlg_subs
            .as_ref()
            .is_some_and(|d| d.items.iter().any(|it| it.id == id))
        {
            self.toast_info("这个 MOD 已经在订阅列表里了");
            return;
        }
        if let Some(d) = self.dlg_subs.as_mut() {
            d.subscribing = true;
        }
        self.subs_set(&id, true);
    }

    /// 取消订阅前先确认（与主线一致，写操作会改 Steam 账号）。
    fn confirm_unsubscribe(&mut self, id: &str) {
        let Some(d) = self.dlg_subs.as_ref() else {
            return;
        };
        if d.busy_id.is_some() {
            return;
        }
        let Some(it) = d.items.iter().find(|it| it.id == id) else {
            return;
        };
        let title = it.title.clone();
        let id = id.to_owned();
        self.confirm = Some(ConfirmBox {
            title: "取消订阅这个 MOD？".to_owned(),
            message: title.clone(),
            detail: format!(
                "工坊 ID {id}。取消后会从当前 Steam 账号的 L4D2 订阅列表里移除，游戏下次启动时不再自动下载。"
            ),
            confirm_text: "取消订阅".to_owned(),
            cancel_text: "保留".to_owned(),
            danger: true,
            action: ConfirmAction::UnsubscribeMod { id },
        });
    }

    /// 后台执行订阅 / 取消订阅。
    fn subs_set(&mut self, id: &str, subscribe: bool) {
        let cfg = self.settings.clone();
        let id = id.to_owned();
        let slot = self.sub_op_slot.clone();
        if let Some(d) = self.dlg_subs.as_mut() {
            if subscribe {
                d.subscribing = true;
            } else {
                d.busy_id = Some(id.clone());
            }
        }
        std::thread::spawn(move || {
            let res = steamsubs::set_subscription(&cfg, &id, subscribe);
            if let Ok(mut g) = slot.lock() {
                *g = Some((id, subscribe, res));
            }
        });
    }

    /// 后台拉取正在玩 L4D2 的好友（避免 Web API / steamclient64.dll 阻塞 UI 帧）。
    fn start_steam_friends_load(&mut self) {
        self.friends_poll_at = Instant::now();
        let cfg = self.settings.clone();
        let slot = self.steam_friends_slot.clone();
        if let Ok(mut g) = slot.lock() {
            *g = None;
        }
        std::thread::spawn(move || {
            let res = steam_friends::fetch(&cfg);
            if let Ok(mut g) = slot.lock() {
                *g = Some(res);
            }
        });
    }

    /// `poll` 回收好友动态的后台结果。
    fn sync_steam_friends(&mut self) -> bool {
        let res = self
            .steam_friends_slot
            .lock()
            .ok()
            .and_then(|mut g| g.take());
        if let Some(res) = res {
            self.friend_servers.queue_friends(&res.friends);
            // 好友下线就收掉悬浮窗，别留指向不存在行的浮层
            if let Some(id) = self.friend_pop_id.as_deref() {
                if !res.friends.iter().any(|f| f.steamid == id) {
                    self.friend_pop_id = None;
                }
            }
            self.steam_friends = res.friends;
            self.steam_friends_error = res.error;
            return true;
        }
        false
    }

    /// `poll` 回收订阅列表与订阅操作的后台结果。
    fn sync_subs(&mut self) -> bool {
        let mut dirty = false;
        let list_res = self.subs_slot.lock().ok().and_then(|mut g| g.take());
        if let Some(res) = list_res {
            if let Some(d) = self.dlg_subs.as_mut() {
                d.loading = false;
                match res {
                    Ok(payload) => {
                        d.items = payload.items;
                        d.error = None;
                    }
                    Err(e) => d.error = Some(e),
                }
            }
            dirty = true;
        }
        let op = self.sub_op_slot.lock().ok().and_then(|mut g| g.take());
        if let Some((id, subscribe, res)) = op {
            if let Some(d) = self.dlg_subs.as_mut() {
                if subscribe {
                    d.subscribing = false;
                } else if d.busy_id.as_deref() == Some(&id) {
                    d.busy_id = None;
                }
            }
            match res {
                Ok(()) => {
                    if subscribe {
                        if let Some(d) = self.dlg_subs.as_mut() {
                            d.sub_id = rune::TextEdit::new("");
                        }
                        self.toast("订阅成功，正在刷新列表…");
                        self.start_subs_load();
                    } else {
                        if let Some(d) = self.dlg_subs.as_mut() {
                            d.items.retain(|it| it.id != id);
                        }
                        self.toast("已取消订阅");
                    }
                }
                Err(e) => self.toast_err(e),
            }
            dirty = true;
        }
        dirty
    }

    /// 文件拖入窗口：探测 VPK 候选（含文件夹与压缩包），弹确认框。
    fn on_files_dropped(&mut self, files: &[std::path::PathBuf]) {
        self.drop_dragging = false;
        if self.nav == 4 || self.nav == 5 {
            return;
        }
        let Some(lib) = self.settings.active_library().map(|l| l.path.clone()) else {
            self.toast_err("还没有可用的 MOD 库，请先新建一个库");
            return;
        };
        let (cands, errors) = import_drop::probe(files, std::path::Path::new(&lib));
        if cands.is_empty() {
            self.toast_err(if errors.is_empty() {
                "没有找到 .vpk 文件。可以拖单个 vpk、文件夹，或者 zip / 7z / rar 压缩包".to_owned()
            } else {
                errors.join("；")
            });
            return;
        }
        self.drop_candidates = Some(cands);
        self.drop_errors = errors;
        self.drop_busy = false;
    }

    fn drop_toggle(&mut self, idx: usize) {
        if let Some(cands) = self.drop_candidates.as_mut() {
            if let Some(c) = cands.get_mut(idx) {
                c.picked = !c.picked;
            }
        }
    }

    fn drop_toggle_all(&mut self) {
        if let Some(cands) = self.drop_candidates.as_mut() {
            let all = cands.iter().all(|c| c.picked);
            for c in cands.iter_mut() {
                c.picked = !all;
            }
        }
    }

    /// 后台执行复制 / 移动，完成后重扫库。
    fn drop_commit(&mut self) {
        let Some(cands) = self.drop_candidates.clone() else {
            return;
        };
        let Some(lib) = self.settings.active_library().map(|l| l.path.clone()) else {
            return;
        };
        let archives = cands
            .iter()
            .filter(|c| c.picked && c.source.is_some())
            .count();
        let move_files = self.drop_mode == 1 && archives == 0;
        self.drop_busy = true;
        let slot = self.drop_slot.clone();
        if let Ok(mut g) = slot.lock() {
            *g = None;
        }
        std::thread::spawn(move || {
            let res = import_drop::execute(&cands, std::path::Path::new(&lib), move_files);
            if let Ok(mut g) = slot.lock() {
                *g = Some(res);
            }
        });
    }

    fn sync_drop(&mut self) -> bool {
        let res = self.drop_slot.lock().ok().and_then(|mut g| g.take());
        let Some(res) = res else {
            return false;
        };
        self.drop_busy = false;
        match res {
            Ok((ok, renamed)) => {
                self.drop_candidates = None;
                self.drop_errors.clear();
                let hint = if renamed > 0 {
                    format!("（{renamed} 个重名已自动改名）")
                } else {
                    String::new()
                };
                self.toast(format!("已导入 {ok} 个 VPK{hint}"));
                self.start_scan_auto();
            }
            Err(e) => self.toast_err(e),
        }
        true
    }

    /// 开始后台下载安装包，右下角横幅显示进度。
    fn start_app_update_download(&mut self) {
        let Some(Ok(uc)) = &self.app_update_result else {
            return;
        };
        if uc.url.is_empty() || self.app_dl_busy {
            return;
        }
        let url = uc.url.clone();
        let sha = uc.sha256.clone();
        self.app_dl_busy = true;
        self.app_dl_cancel.store(false, Ordering::Relaxed);
        self.update_banner = Some(app_update::Banner {
            phase: 0,
            done: 0,
            total: uc.size.unwrap_or(0),
            path: None,
            error: None,
        });
        let cfg = self.settings.clone();
        let prog = self.app_dl_progress.clone();
        let cancel = self.app_dl_cancel.clone();
        let slot = self.app_dl_slot.clone();
        if let Ok(mut g) = slot.lock() {
            *g = None;
        }
        std::thread::spawn(move || {
            let res = app_update::download(&url, sha.as_deref(), &cfg, &prog, &cancel);
            if let Ok(mut g) = slot.lock() {
                *g = Some(res);
            }
        });
    }

    /// 启动安装程序并退出自己（让安装器接管后续重启）。
    fn install_app_update(&mut self) {
        let Some(path) = self.update_banner.as_ref().and_then(|b| b.path.clone()) else {
            return;
        };
        if let Err(e) = app_update::install(&path) {
            self.update_banner = Some(app_update::Banner {
                phase: 2,
                done: 0,
                total: 0,
                path: None,
                error: Some(e.clone()),
            });
            self.toast_err(e);
            return;
        }
        self.update_banner = Some(app_update::Banner {
            phase: 3,
            done: 0,
            total: 0,
            path: None,
            error: None,
        });
        // 给安装程序一点时间起来，再退出自己，让安装器接管后续重启
        std::thread::sleep(Duration::from_millis(800));
        std::process::exit(0);
    }

    fn dismiss_update_banner(&mut self) {
        if self.update_banner.as_ref().is_some_and(|b| b.phase == 0) {
            return;
        }
        self.update_banner = None;
    }

    /// `poll` 回收更新包下载结果与进度。
    fn sync_app_update(&mut self) -> bool {
        let mut dirty = false;
        if self.app_dl_busy {
            if let Ok(p) = self.app_dl_progress.lock() {
                if let Some(b) = self.update_banner.as_mut() {
                    if b.phase == 0 && (b.done != p.done || b.total != p.total) {
                        b.done = p.done;
                        if p.total > 0 {
                            b.total = p.total;
                        }
                        dirty = true;
                    }
                }
            }
            let res = self.app_dl_slot.lock().ok().and_then(|mut g| g.take());
            if let Some(res) = res {
                self.app_dl_busy = false;
                match res {
                    Ok(path) => {
                        self.update_banner = Some(app_update::Banner {
                            phase: 1,
                            done: 0,
                            total: 0,
                            path: Some(path),
                            error: None,
                        });
                        self.toast("更新包已下载完成，点右下角的「安装」即可");
                    }
                    Err(e) => {
                        self.update_banner = Some(app_update::Banner {
                            phase: 2,
                            done: 0,
                            total: 0,
                            path: None,
                            error: Some(e.clone()),
                        });
                        self.toast_err(e);
                    }
                }
                dirty = true;
            }
        }
        dirty
    }

    /// 下载任务状态变化 → 桌面右下角提醒小窗（与主线 `notify::on_task` 对齐）。
    fn sync_download_notifications(&mut self) {
        let enabled = self.settings.notifications != Some(false);
        if !enabled {
            notify::clear();
            self.notify_seen.clear();
            return;
        }
        for t in self.dlq.snapshot() {
            let code = match t.status {
                dlq::Status::Done => 3u8,
                dlq::Status::Failed => 4u8,
                _ => 1u8,
            };
            match self.notify_seen.insert(t.key.clone(), code) {
                None => {
                    if code == 1 {
                        notify::push(notify::notice("已加入下载", t.title.clone(), 0));
                    }
                }
                Some(prev) if prev != code && (code == 3 || code == 4) => {
                    if code == 3 {
                        notify::push(notify::notice("下载完成", t.title.clone(), 1));
                    } else {
                        let body = t
                            .error
                            .as_deref()
                            .filter(|e| !e.is_empty())
                            .map(|e| format!("{}：{e}", t.title))
                            .unwrap_or_else(|| t.title.clone());
                        notify::push(notify::notice("下载失败", body, 2));
                    }
                }
                _ => {}
            }
        }
    }

    /// 浏览器扩展 `saferoom://` 唤起：静默入队，结果用 toast 反馈。
    fn handle_deeplink(&mut self, url: &str) {
        let Some(n) = deeplink::accept(
            url,
            &self.dlq,
            &self.settings,
            &self.deeplink_collection_slot,
        ) else {
            self.toast_err(format!(
                "链接格式不对：{url}。应该是 saferoom://item/<物品ID> 或 saferoom://list/<合集ID>"
            ));
            return;
        };
        if !n.ok {
            self.toast_err(n.error.unwrap_or_else(|| "加入下载队列失败".to_owned()));
            return;
        }
        if n.duplicate {
            self.toast_info(format!("已经在下载队列里了：工坊 {}", n.id));
            return;
        }
        if n.kind == deeplink::LinkKind::Collection {
            self.toast_info(format!("正在解析合集 {}…", n.id));
            return;
        }
        self.toast(format!("已加入下载队列：工坊 {}", n.id));
    }

    /// 合集深链后台解析回来：把子项批量入队。
    fn finish_deeplink_collection(&mut self) {
        let Some(res) = self
            .deeplink_collection_slot
            .lock()
            .ok()
            .and_then(|mut g| g.take())
        else {
            return;
        };
        match res {
            Ok((title, children)) if !children.is_empty() => {
                let Some(lib) = self.settings.active_library().cloned() else {
                    self.toast_err("下载需要一个 MOD 库：请先在「库」页新建一个库");
                    return;
                };
                let settings = Arc::new(self.settings.clone());
                let mut ok = 0usize;
                let mut dup = 0usize;
                for (id, ctitle) in children {
                    if self.dlq.has_active_for(&id) {
                        dup += 1;
                        continue;
                    }
                    let name = if ctitle.trim().is_empty() {
                        format!("工坊物品 {id}")
                    } else {
                        ctitle
                    };
                    self.dlq.enqueue(dlq::NewTask::brief(
                        id,
                        name,
                        String::new(),
                        0,
                        String::new(),
                        &lib,
                        settings.clone(),
                    ));
                    ok += 1;
                }
                let label = if title.trim().is_empty() {
                    "合集".to_owned()
                } else {
                    title
                };
                if ok > 0 {
                    self.toast(format!("{label}：已加入 {ok} 个下载任务"));
                } else {
                    self.toast_info(format!("{label}：{dup} 个物品都已在队列中"));
                }
            }
            Ok((title, _)) => {
                self.toast_info(format!("{} 里没有可直接下载的物品", title));
            }
            Err(e) => self.toast_err(format!("解析合集失败：{e}")),
        }
    }

    /// 合集页：把勾选的子项批量加入下载队列（逐条入队，最后汇总一条 toast）
    fn enqueue_collection_selected(&mut self) {
        let Some(item) = self.ws_item.clone() else {
            return;
        };
        if !item.is_collection || self.ws_pick.is_empty() {
            return;
        }
        let Some(lib) = self.settings.active_library().cloned() else {
            self.toast_err("下载需要一个 MOD 库：请先在「库」页新建一个库");
            return;
        };
        let settings = Arc::new(self.settings.clone());
        let mut ok = 0usize;
        let mut dup = 0usize;
        for ch in item.children.iter() {
            if !self.ws_pick.iter().any(|id| id == &ch.id) {
                continue;
            }
            if self.dlq.has_active_for(&ch.id) {
                dup += 1;
                continue;
            }
            self.dlq.enqueue(dlq::NewTask::brief(
                ch.id.clone(),
                ch.title.clone(),
                ch.preview_url.clone(),
                ch.size,
                ch.file_url.clone(),
                &lib,
                settings.clone(),
            ));
            ok += 1;
        }
        let mut notes: Vec<String> = Vec::new();
        if ok > 0 {
            notes.push(format!("已加入 {ok} 个下载任务"));
        }
        if dup > 0 {
            notes.push(format!("{dup} 个已在队列中"));
        }
        if ok > 0 || dup > 0 {
            self.toast(notes.join("，"));
        } else {
            self.toast_err("一个都没加入，具体原因见「下载」页的失败记录");
        }
    }

    /// 取消队列里的一条任务
    fn cancel_download(&mut self, key: &str) {
        self.dlq.cancel(key);
    }

    /// 取消所有进行中 / 排队中的任务
    fn cancel_all_downloads(&mut self) {
        self.dlq.cancel_all();
    }

    /// 重试一条失败 / 取消的任务（保持队列里的同一条记录）
    fn retry_download(&mut self, key: &str) {
        if self.dlq.retry(key) {
            self.toast("已重新加入下载队列");
        }
    }

    /// 暂停一条任务（进行中 / 排队中）
    fn pause_download(&mut self, key: &str) {
        if self.dlq.pause(key) {
            self.toast_info("已暂停，进度已保留");
        }
    }

    /// 恢复一条已暂停的任务
    fn resume_download(&mut self, key: &str) {
        if !self.dlq.resume(key) {
            self.toast_err("这条任务已经不在暂停状态了");
        }
    }

    /// 全部开始：恢复所有暂停中的任务（对应原版 `onResumeAll`）
    fn resume_all_downloads(&mut self) {
        let n = self.dlq.resume_all();
        if n > 0 {
            self.toast(format!("已恢复 {n} 个任务"));
        }
    }

    /// 全部暂停：暂停所有排队 / 进行中的任务（对应原版 `onPauseAll`）
    fn pause_all_downloads(&mut self) {
        let n = self.dlq.pause_all();
        if n > 0 {
            self.toast(format!("已暂停 {n} 个任务"));
        }
    }

    /// 静默批量重试若干 key，返回成功重新入队的条数
    fn retry_download_keys(&mut self, keys: &[String]) -> usize {
        let mut n = 0usize;
        for k in keys {
            if self.dlq.retry(k) {
                n += 1;
            }
        }
        n
    }

    /// 全部重试：把历史里失败 / 已取消的任务重新放回队列（对应原版 `onRetryAll` → `retryAll`）
    fn retry_all_downloads(&mut self) {
        let history: Vec<data::DownloadTask> = self
            .downloads
            .iter()
            .filter(|t| {
                t.parent.is_none() && matches!(t.status.as_str(), "error" | "canceled")
            })
            .cloned()
            .collect();
        if history.is_empty() {
            return;
        }
        let mut keys: Vec<String> = Vec::new();
        for t in &history {
            if !t.items.is_empty() {
                let retryable: Vec<String> = t
                    .items
                    .iter()
                    .filter(|it| it.task_key.is_some() && matches!(it.status.as_str(), "error" | "canceled"))
                    .filter_map(|it| it.task_key.clone())
                    .collect();
                let targets: Vec<String> = if retryable.is_empty() {
                    t.items.iter().filter_map(|it| it.task_key.clone()).collect()
                } else {
                    retryable
                };
                keys.extend(targets);
            } else {
                keys.push(t.key.clone());
            }
        }
        let n = self.retry_download_keys(&keys);
        if n > 0 {
            self.toast(format!("已重新加入队列：{n} 个任务"));
        }
    }

    /// 全部取消前的确认框（对应原版 `onCancelAll`：整队丢弃，先问一次）
    fn open_cancel_all_confirm(&mut self) {
        let snap = self.dlq.snapshot();
        let active = snap.iter().filter(|t| t.status.active()).count();
        if active == 0 {
            return;
        }
        let paused = snap
            .iter()
            .filter(|t| t.status == dlq::Status::Paused)
            .count();
        let paused_tip = if paused > 0 {
            format!("其中 {paused} 个是暂停中的（半成品会被删掉）。")
        } else {
            String::new()
        };
        self.confirm = Some(ConfirmBox {
            title: "取消全部下载？".to_owned(),
            message: format!("队列里还有 {active} 个任务，取消后正在下载的部分会被丢弃。"),
            detail: format!("{paused_tip}已完成的记录不受影响，之后还能在历史里「重试」。"),
            confirm_text: "全部取消".to_owned(),
            cancel_text: "继续下载".to_owned(),
            danger: true,
            action: ConfirmAction::CancelAllDownloads,
        });
    }

    /// 展开 / 收起下载页里某个合集任务的子项列表
    fn dl_toggle_items(&mut self, key: &str) {
        if let Some(pos) = self.dl_items_open.iter().position(|k| k == key) {
            self.dl_items_open.remove(pos);
        } else {
            self.dl_items_open.push(key.to_owned());
        }
    }

    /// 打开指定路径的 VPK（文件对话框选中的文件也走这里）
    fn open_vpk_path(&mut self, raw: &str) {
        self.vpk_error = None;
        self.vpk_preview = None;
        self.vpk_msg = None;
        let raw = raw.trim().to_owned();
        if raw.is_empty() {
            return;
        }
        match vpk::parse(Path::new(&raw)) {
            Ok(v) => {
                self.vpk_input = rune::TextEdit::new(raw);
                self.vpk_filter = rune::TextEdit::new("");
                self.vpk = Some(v);
            }
            Err(e) => {
                self.vpk = None;
                self.vpk_error = Some(e);
            }
        }
    }

    /// 扫描游戏目录的官方 VPK，按人物归档资源
    fn scan_characters(&mut self) {
        self.char_error = None;
        let Some(dir) = self.settings.game_dir() else {
            self.char_catalog = None;
            self.char_error =
                Some("还没有定位到游戏目录，请先在「设置 → 游戏目录」里指定".to_owned());
            return;
        };
        match characters::scan(&dir) {
            Ok(c) => {
                self.char_catalog = Some(c);
                self.char_sel = Some(0);
                self.char_tab = 0;
                self.char_ext.clear();
                self.char_kw = rune::TextEdit::new("");
                self.char_page = 0;
                self.char_pick = None;
            }
            Err(e) => {
                self.char_catalog = None;
                self.char_error = Some(e);
            }
        }
    }

    /// 切换工具箱页签；进入「人物资源 / 游戏路径」时首次自动加载
    pub(crate) fn enter_tool_tab(&mut self, i: usize) {
        if self.settings.experimental_features == Some(false) && matches!(i, 6 | 7) {
            return;
        }
        self.tool_tab = i;
        if i == 7 && self.char_catalog.is_none() && self.char_error.is_none() {
            self.scan_characters();
        }
        if i == 6 && self.vn.is_none() && self.vn_error.is_none() {
            self.vn_load();
        }
        if i == 9 && !self.wr_loaded {
            views::weapon_res::load_catalog(self);
        }
    }

    fn vn_load(&mut self) {
        self.vn_error = None;
        let dir = self.settings.game_dir();
        if dir.is_none() {
            self.vn = None;
            self.vn_error = Some("还没有定位到游戏目录，请先在「设置 → 游戏目录」里指定".to_owned());
            return;
        }
        self.vn = Some(vanilla::load(dir.as_deref()));
        self.vn_page = 0;
    }

    /// 解析一个 VTF 文件
    fn open_vtf(&mut self) {
        self.vtf_error = None;
        let raw = self.vtf_input.text.trim().to_owned();
        if raw.is_empty() {
            self.vtf = None;
            self.vtf_error = Some("请先填入 .vtf 文件路径".to_owned());
            return;
        }
        match vtf::parse(Path::new(&raw)) {
            Ok(info) => self.vtf = Some(info),
            Err(e) => {
                self.vtf = None;
                self.vtf_error = Some(e);
            }
        }
    }

    fn sp_cfg(&self) -> (u32, spray::PixelFormat, spray::VtfVersion, spray::Fit, bool) {
        const SIZES: [u32; 4] = [128, 256, 512, 1020];
        const FMTS: [&str; 4] = ["dxt5", "dxt1", "bgra8888", "bgr888"];
        const VERS: [&str; 4] = ["7.1", "7.2", "7.3", "7.4"];
        const FITS: [&str; 3] = ["cover", "contain", "stretch"];
        let size = SIZES.get(self.sp_size).copied().unwrap_or(256);
        let hd = !size.is_power_of_two();
        let format = if hd {
            spray::PixelFormat::Dxt1
        } else {
            spray::PixelFormat::from_key(FMTS.get(self.sp_fmt).copied().unwrap_or("dxt5"))
                .unwrap_or(spray::PixelFormat::Dxt5)
        };
        let version = spray::VtfVersion::from_key(VERS.get(self.sp_ver).copied().unwrap_or("7.2"))
            .unwrap_or(spray::VtfVersion::V72);
        let fit = spray::Fit::from_key(FITS.get(self.sp_fit).copied().unwrap_or("cover"));
        (size, format, version, fit, if hd { false } else { self.sp_mips })
    }

    fn sp_budget(&self) -> usize {
        let (size, format, version, _, mipmaps) = self.sp_cfg();
        spray::budget_frames(size, size, format, mipmaps, version)
    }

    fn sp_extract_mode(&self, budget: usize) -> spray::ExtractMode {
        if self.sp_extract_mode == 1 {
            spray::ExtractMode::Manual {
                start: self.sp_manual_start.text.trim().parse::<usize>().unwrap_or(0),
                count: self.sp_manual_count.text.trim().parse::<usize>().unwrap_or(1).max(1),
                step: self.sp_manual_step.text.trim().parse::<usize>().unwrap_or(1).max(1),
            }
        } else {
            spray::ExtractMode::Auto {
                max_frames: self.sp_max_frames.text.trim().parse::<usize>().unwrap_or(16).max(1),
            }
        }
        .into_budget(budget)
    }

    /// 喷漆：读取图片并自动填好贴图名 / 输出路径
    fn sp_load(&mut self) {
        self.sp_error = None;
        self.sp_result = None;
        self.sp_vmt_text = None;
        self.sp_frames.clear();
        self.sp_frame_keep.clear();
        self.sp_source_frames = 0;
        self.sp_source_fps = 0;
        self.sp_frame_picker = false;
        let raw = self.sp_img.text.trim().to_owned();
        if raw.is_empty() {
            self.sp_src = None;
            self.sp_error = Some("请先填入图片路径（支持 PNG / JPG / BMP / GIF / WebP / APNG）".to_owned());
            return;
        }
        match spray::load_image(Path::new(&raw)) {
            Ok(src) => {
                let stem = Path::new(&raw)
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("spray");
                if let Ok(name) = spray::sanitize_name(stem) {
                    let cur = self.sp_name.text.trim();
                    if cur.is_empty() || cur == "my_spray" {
                        self.sp_name = rune::TextEdit::new(&name);
                    }
                }
                // GIF / WebP / APNG 单帧解码往往会失败，只留动图抽帧路径
                if !spray::is_animated_file(&raw) {
                    self.sp_src = Some(src);
                } else {
                    self.sp_src = None;
                }
                self.sp_extract_sig.clear();
                self.sp_extract();
            }
            Err(e) => {
                self.sp_src = None;
                self.sp_error = Some(e);
            }
        }
    }

    /// 后台抽帧（对齐主线 extractAnimatedFrames）；参数签名变了自动重新抽
    fn sp_extract(&mut self) {
        let (size, format, version, fit, mipmaps) = self.sp_cfg();
        let budget = spray::budget_frames(size, size, format, mipmaps, version);
        let mode = self.sp_extract_mode(budget);
        let sig = format!(
            "{}|{size}|{}|{}|{}|{mipmaps}|{:?}",
            self.sp_img.text.trim(),
            format.key(),
            version.key(),
            fit.key(),
            mode,
        );
        let raw = self.sp_img.text.trim().to_owned();
        let hd = !size.is_power_of_two();
        if !self.sp_animated || hd || raw.is_empty() || !spray::is_animated_file(&raw) {
            self.sp_frames.clear();
            self.sp_frame_keep.clear();
            self.sp_source_frames = 0;
            self.sp_source_fps = 0;
            self.sp_frame_picker = false;
            self.sp_extract_sig = sig;
            return;
        }
        if self.sp_extract_busy || self.sp_extract_sig == sig {
            return;
        }
        self.sp_extract_sig = sig;
        self.sp_extract_busy = true;
        let slot = Arc::clone(&self.sp_extract_slot);
        if let Ok(mut g) = slot.lock() {
            *g = None;
        }
        let path = PathBuf::from(&raw);
        std::thread::spawn(move || {
            let res = spray::extract_animated(&path, mode, size, size, fit, budget);
            if let Ok(mut g) = slot.lock() {
                *g = Some(res);
            }
        });
    }

    fn sp_kept_frames(&self) -> Vec<Vec<u8>> {
        self.sp_frames
            .iter()
            .zip(self.sp_frame_keep.iter())
            .filter(|(_, keep)| **keep)
            .map(|(src, _)| src.rgba.clone())
            .collect()
    }

    fn sp_opts(&self) -> Result<spray::SprayOpts, String> {
        const SHADERS: [&str; 3] = ["UnlitGeneric", "DecalModulate", "LightmappedGeneric"];
        let name = spray::sanitize_name(&self.sp_name.text)?;
        // VPK 文件名：留空用贴图名；填了就清洗成合法文件名
        let file_raw = self.sp_file.text.trim();
        let file_name = if file_raw.is_empty() {
            name.clone()
        } else {
            spray::sanitize_name(file_raw)?
        };
        let (size, format, version, fit, mipmaps) = self.sp_cfg();
        let hd = !size.is_power_of_two();
        let mut out_raw = self.sp_out.text.trim().to_owned();
        let lib = self
            .settings
            .active_library()
            .map(|l| l.path.clone())
            .unwrap_or_else(|| MOD_ROOT.to_owned());
        let out_path = match self.sp_mode {
            // 输出到库：留空写到 <库>\spray_<贴图名>\spray_<贴图名>.vpk
            0 => {
                if out_raw.is_empty() {
                    out_raw = format!("{lib}\\spray_{name}\\spray_{file_name}.vpk");
                }
                PathBuf::from(&out_raw)
            }
            // VPK 到文件夹：留空写到库根目录；给了目录就写 <目录>\<贴图名>.vpk
            1 => {
                if out_raw.is_empty() {
                    out_raw = format!("{lib}\\{file_name}.vpk");
                } else if !out_raw.to_lowercase().ends_with(".vpk") {
                    out_raw = format!("{}\\{file_name}.vpk", out_raw.trim_end_matches(['\\', '/']));
                }
                PathBuf::from(&out_raw)
            }
            // VTF + VMT：只写散文件到目录
            _ => PathBuf::from(if out_raw.is_empty() { lib } else { out_raw }),
        };
        Ok(spray::SprayOpts {
            name,
            title: self.sp_title.text.trim().to_owned(),
            author: self.sp_author.text.trim().to_owned(),
            width: size,
            height: size,
            format,
            version,
            mipmaps,
            shader: SHADERS
                .get(self.sp_shader)
                .copied()
                .unwrap_or("UnlitGeneric")
                .to_owned(),
            translucent: self.sp_trans,
            ignore_z: self.sp_ignorez,
            fit,
            write_vmt: self.sp_vmt,
            cover: self.sp_cover,
            animated: self.sp_animated && !hd,
            frame_rate: self.sp_fps.text.trim().parse::<u32>().unwrap_or(10).max(1),
            frames: if self.sp_animated && !hd {
                self.sp_kept_frames()
            } else {
                Vec::new()
            },
            out_path,
        })
    }

    fn sp_build(&mut self) {
        self.sp_error = None;
        self.sp_result = None;
        self.sp_vmt_text = None;
        let src = match self.sp_src.clone() {
            Some(src) => src,
            None => {
                let frames = self.sp_kept_frames();
                if frames.is_empty() {
                    self.sp_error = Some("请先读取一张图片".to_owned());
                    return;
                }
                // 动图走多帧路径：首帧当封面/尺寸来源
                spray::Source {
                    path: self.sp_img.text.trim().to_owned(),
                    w: self.sp_cfg().0,
                    h: self.sp_cfg().0,
                    rgba: frames[0].clone(),
                }
            }
        };
        let opts = match self.sp_opts() {
            Ok(o) => o,
            Err(e) => {
                self.sp_error = Some(e);
                return;
            }
        };
        match spray::build(&src, &opts).and_then(|b| {
            let r = spray::write_vpk(&b, &opts)?;
            Ok((r, b.vmt.clone()))
        }) {
            Ok((r, vmt)) => {
                self.sp_result = Some(r);
                self.sp_vmt_text = Some(vmt);
            }
            Err(e) => self.sp_error = Some(e),
        }
    }

    fn sp_export(&mut self) {
        self.sp_error = None;
        self.sp_result = None;
        self.sp_vmt_text = None;
        let src = match self.sp_src.clone() {
            Some(src) => src,
            None => {
                let frames = self.sp_kept_frames();
                if frames.is_empty() {
                    self.sp_error = Some("请先读取一张图片".to_owned());
                    return;
                }
                // 动图走多帧路径：首帧当封面/尺寸来源
                spray::Source {
                    path: self.sp_img.text.trim().to_owned(),
                    w: self.sp_cfg().0,
                    h: self.sp_cfg().0,
                    rgba: frames[0].clone(),
                }
            }
        };
        let opts = match self.sp_opts() {
            Ok(o) => o,
            Err(e) => {
                self.sp_error = Some(e);
                return;
            }
        };
        let dir = if self.sp_mode == 2 {
            opts.out_path.clone()
        } else {
            opts.out_path
                .parent()
                .map(|p| p.to_path_buf())
                .unwrap_or_else(|| PathBuf::from(MOD_ROOT))
        };
        match spray::build(&src, &opts).and_then(|b| {
            let r = spray::write_files(&b, &opts, &dir)?;
            Ok((r, b.vmt.clone()))
        }) {
            Ok((r, vmt)) => {
                self.sp_result = Some(r);
                self.sp_vmt_text = Some(vmt);
            }
            Err(e) => self.sp_error = Some(e),
        }
    }

    /// 服务器：后台线程搜索当前区域的服务器列表
    fn srv_search(&mut self) {
        if self.srv_busy {
            return;
        }
        const REGIONS: [&str; 9] = [
            "asia", "eu", "us-east", "us-west", "sa", "au", "me", "af", "all",
        ];
        let region = REGIONS.get(self.srv_region).copied().unwrap_or("asia").to_owned();
        self.srv_busy = true;
        self.srv_error = None;
        self.srv_sel = None;
        self.srv_one = None;
        self.srv_one_error = None;
        self.srv_players = None;
        if let Ok(mut g) = self.srv_slot.lock() {
            *g = None;
        }
        let settings = self.settings.clone();
        let slot = self.srv_slot.clone();
        std::thread::spawn(move || {
            let r = servers::browse(&region, &settings);
            if let Ok(mut g) = slot.lock() {
                *g = Some(r);
            }
        });
    }

    /// 服务器：后台 A2S 查询单台服务器（信息 + 玩家列表）
    fn srv_query_one(&mut self, addr: &str) {
        let addr = addr.trim().to_owned();
        if addr.is_empty() {
            self.srv_one_error = Some("请先填入服务器地址，例如 1.2.3.4:27015".to_owned());
            return;
        }
        if servers::parse_addr(&addr).is_err() {
            self.srv_one_error = Some(format!(
                "服务器地址格式应为 ip:端口，例如 1.2.3.4:27015（收到 {addr}）"
            ));
            return;
        }
        if self.srv_one_busy {
            return;
        }
        self.srv_one_busy = true;
        self.srv_one_error = None;
        self.srv_players = None;
        if let Ok(mut g) = self.srv_one_slot.lock() {
            *g = None;
        }
        let slot = self.srv_one_slot.clone();
        std::thread::spawn(move || {
            let r = servers::query(&addr, std::time::Duration::from_millis(2000)).map(|info| {
                let players =
                    servers::query_players(&addr, std::time::Duration::from_millis(1500));
                (info, players)
            });
            if let Ok(mut g) = slot.lock() {
                *g = Some(r);
            }
        });
    }

    /// 音效缓存：目录变化后刷新右侧「当前目录缓存」概览
    fn sc_refresh_overview(&mut self) {
        self.sc_overview = None;
        self.sc_overview_error = None;
        self.sc_analysis = None;
        self.sc_analyze_error = None;
        self.sc_sel = None;
        let raw = self.sc_dir.text.trim().to_owned();
        if raw.is_empty() {
            return;
        }
        match soundcache::analyze(Path::new(&raw)) {
            Ok(mut a) => {
                a.entries.clear();
                self.sc_overview = Some(a);
            }
            Err(e) => self.sc_overview_error = Some(e),
        }
    }

    /// 音效缓存：按目录重建 sound.cache
    fn sc_rebuild(&mut self) {
        self.sc_error = None;
        self.sc_result = None;
        let raw = self.sc_dir.text.trim().to_owned();
        if raw.is_empty() {
            self.sc_error = Some("请先选择或填入要重建的目录".to_owned());
            return;
        }
        match soundcache::rebuild(Path::new(&raw)) {
            Ok(r) => {
                self.sc_result = Some(r);
                self.sc_refresh_overview();
            }
            Err(e) => self.sc_error = Some(e),
        }
    }

    /// 音效缓存：分析当前目录里的 sound.cache
    fn sc_analyze(&mut self) {
        self.sc_analyze_error = None;
        self.sc_sel = None;
        self.sc_page = 0;
        let raw = self.sc_dir.text.trim().to_owned();
        if raw.is_empty() {
            self.sc_analysis = None;
            self.sc_analyze_error = Some("请先在上方选择目录".to_owned());
            return;
        }
        match soundcache::analyze(Path::new(&raw)) {
            Ok(a) => self.sc_analysis = Some(a),
            Err(e) => {
                self.sc_analysis = None;
                self.sc_analyze_error = Some(e);
            }
        }
    }

    /// 解包当前 VPK 到同目录的 `<名字>_unpacked`
    fn extract_vpk(&mut self) {
        let Some(v) = &self.vpk else { return };
        let dir = v.path.parent().unwrap_or_else(|| Path::new("."));
        let stem = v
            .file_name
            .trim_end_matches("_dir.vpk")
            .trim_end_matches(".vpk")
            .trim_end_matches("_DIR.VPK")
            .to_owned();
        let dest = dir.join(format!("{stem}_unpacked"));
        match v.extract_all(&dest) {
            Ok(n) => {
                self.vpk_msg = Some(format!("已解包 {n} 个文件到 {}", dest.display()));
                self.vpk_error = None;
            }
            Err(e) => {
                self.vpk_error = Some(format!("解包失败：{e}"));
                self.vpk_msg = None;
            }
        }
    }

    /// 右下角提示：成功（绿色）
    fn toast(&mut self, msg: impl Into<String>) {
        let msg = msg.into();
        debug_console::info("app", msg.clone());
        self.toast = Some(Toast {
            msg,
            kind: 1,
            until: Instant::now() + Duration::from_millis(3200),
        });
    }

    /// 右下角提示：信息（蓝色）
    fn toast_info(&mut self, msg: impl Into<String>) {
        self.toast = Some(Toast {
            msg: msg.into(),
            kind: 0,
            until: Instant::now() + Duration::from_millis(3200),
        });
    }

    /// 右下角提示：错误（红色，停留久一点）
    fn toast_err(&mut self, msg: impl Into<String>) {
        let msg = msg.into();
        debug_console::error("app", msg.clone());
        self.toast = Some(Toast {
            msg,
            kind: 2,
            until: Instant::now() + Duration::from_millis(4200),
        });
    }

    /// 把界面改过的设置字段写回 settings.json（与上次落盘的快照比对，只写变化的键）
    fn sync_settings(&mut self) -> bool {
        let Ok(now) = serde_json::to_value(&self.settings) else {
            return false;
        };
        let (Some(cur), Some(prev)) = (
            now.as_object(),
            self.settings_snapshot.as_object(),
        ) else {
            return false;
        };
        let mut changed: Vec<(String, serde_json::Value)> = Vec::new();
        for (k, v) in cur {
            if prev.get(k) != Some(v) {
                changed.push((k.clone(), v.clone()));
            }
        }
        if changed.is_empty() {
            return false;
        }
        if !self.settings_raw.is_object() {
            self.settings_raw = serde_json::json!({});
        }
        if let Some(obj) = self.settings_raw.as_object_mut() {
            for (k, v) in &changed {
                if v.is_null() {
                    obj.remove(k);
                } else {
                    obj.insert(k.clone(), v.clone());
                }
            }
        }
        if let Err(e) = data::save_settings_raw(&self.settings_raw) {
            self.toast_err(format!("保存设置失败：{e}"));
        }
        self.settings_snapshot = now;
        true
    }

    /// 改一个设置键并写回 settings.json（失败只提示，不影响内存里的状态）
    fn persist(&mut self, key: &str, value: serde_json::Value) {
        if let Some(obj) = self.settings_raw.as_object_mut() {
            obj.insert(key.to_owned(), value);
        }
        if let Err(e) = data::save_settings_raw(&self.settings_raw) {
            self.toast_err(format!("保存设置失败：{e}"));
        }
    }

    /// 服务器收藏与筛选条件落盘（对齐主线 settings.favoriteServers / serverFilters）
    fn sync_srv_prefs(&mut self) {
        if self.settings.favorite_servers != self.srv_favs {
            self.settings.favorite_servers = self.srv_favs.clone();
            self.persist("favoriteServers", serde_json::json!(self.srv_favs));
        }
        let f = servers::ServerFilters {
            map: String::new(),
            players: match self.srv_f_players {
                1 => "empty", 2 => "has", 3 => "busy", 4 => "vacant", 5 => "full", _ => "any",
            }
            .to_owned(),
            ping: match self.srv_f_ping {
                1 => "50", 2 => "100", 3 => "200", _ => "any",
            }
            .to_owned(),
            vac: match self.srv_f_vac {
                1 => "on", 2 => "off", _ => "any",
            }
            .to_owned(),
        }
        .cleaned();
        let mut f = f;
        f.map = if self.srv_f_map >= 3 {
            self.srv_f_map_name.clone()
        } else {
            String::new()
        };
        if self.settings.server_filters.as_ref() != Some(&f) {
            self.settings.server_filters = Some(f.clone());
            self.persist("serverFilters", serde_json::to_value(&f).unwrap_or_default());
        }
    }

    fn open_srv_block_dialog(&mut self) {
        self.srv_block_draft = self.settings.server_blocks.clone();
        self.srv_block_values = self
            .srv_block_draft
            .iter()
            .map(|r| rune::TextEdit::new(&r.value))
            .collect();
        self.srv_block_open = true;
    }

    fn save_srv_block_dialog(&mut self) {
        for (r, e) in self.srv_block_draft.iter_mut().zip(self.srv_block_values.iter()) {
            r.value = e.text.clone();
        }
        let mut out: Vec<servers::ServerBlock> = Vec::new();
        for mut r in self.srv_block_draft.drain(..) {
            let kind = r.kind().to_owned();
            let value = r.value.trim().to_owned();
            if value.is_empty() || kind == "black" {
                continue;
            }
            if out.iter().any(|x| x.kind() == kind && x.value.eq_ignore_ascii_case(&value)) {
                continue;
            }
            if out.len() >= 200 {
                break;
            }
            r.kind = kind;
            r.value = value;
            if r.id.trim().is_empty() {
                r.id = format!("blk-{}", out.len() + 1);
            }
            out.push(r);
        }
        self.srv_block_draft = out.clone();
        self.settings.server_blocks = out.clone();
        self.persist("serverBlocks", serde_json::to_value(&out).unwrap_or_default());
        self.srv_block_open = false;
        let on = out.iter().filter(|r| r.enabled).count();
        self.toast(format!("屏蔽规则已保存（{on} 条生效）"));
    }

    /// 打开全局服务器详情抽屉：后台并发查玩家列表与服务器 cvars
    fn open_srv_detail(&mut self, addr: &str) {
        let addr = addr.trim().to_owned();
        if addr.is_empty() {
            return;
        }
        self.srv_detail_addr = Some(addr.clone());
        self.srv_detail_loading = true;
        self.srv_detail_players = None;
        self.srv_detail_rules = None;
        if let Ok(mut g) = self.srv_detail_slot.lock() {
            *g = None;
        }
        let slot = self.srv_detail_slot.clone();
        std::thread::spawn(move || {
            let timeout = Duration::from_secs(3);
            let players = servers::query_players(&addr, timeout);
            let rules = servers::query_rules(&addr, timeout);
            if let Ok(mut g) = slot.lock() {
                *g = Some((addr, players, rules));
            }
        });
    }

    fn sync_srv_detail(&mut self) {
        if !self.srv_detail_loading {
            return;
        }
        let taken = self.srv_detail_slot.lock().ok().and_then(|mut g| g.take());
        let Some((addr, players, rules)) = taken else { return };
        if self.srv_detail_addr.as_deref() != Some(addr.as_str()) {
            return;
        }
        self.srv_detail_loading = false;
        self.srv_detail_players = Some(players);
        self.srv_detail_rules = Some(rules);
    }

    /// 把内存里的库列表整份同步进 settings_raw（并写盘）
    fn sync_libraries_raw(&mut self) {
        let arr: Vec<serde_json::Value> = self
            .settings
            .libraries
            .iter()
            .map(|l| {
                serde_json::json!({
                    "id": l.id,
                    "name": l.name,
                    "path": l.path,
                    "kind": l.kind,
                    "gameDir": l.game_dir,
                    "createdAt": l.created_at,
                })
            })
            .collect();
        if let Some(obj) = self.settings_raw.as_object_mut() {
            obj.insert("libraries".to_owned(), serde_json::Value::Array(arr));
        }
        if let Err(e) = data::save_settings_raw(&self.settings_raw) {
            self.toast_err(format!("保存设置失败：{e}"));
        }
    }

    /// 按当前库重新读一遍 MOD 列表
    fn reload_library(&mut self) {
        let root = self
            .settings
            .active_library()
            .map(|l| PathBuf::from(&l.path))
            .unwrap_or_else(|| PathBuf::from(MOD_ROOT));
        let (mut mods, mut enabled) = data::load_data(&root);
        if let Some(dir) = self.settings.game_dir() {
            let pairs: Vec<(String, u64)> = mods.iter().map(|m| (m.key.clone(), m.size)).collect();
            if let Some(inst) = game::installed_keys(&root, &dir, &pairs) {
                for m in mods.iter_mut() {
                    m.enabled = inst.contains(&m.key);
                }
                enabled = inst;
            }
        }
        self.mods = mods;
        self.enabled = enabled;
        self.groups = groups::load(&root);
        self.expanded_groups.clear();
        self.selected = None;
        self.picked.clear();
        self.filter = 0;
        if let Ok(mut st) = self.store.lock() {
            st.thumbs.clear();
        }
        self.recompute();
    }

    /// 切到某个自建库（游戏库不能当工作库）
    fn activate_library(&mut self, id: &str) {
        let Some(lib) = self.settings.libraries.iter().find(|l| l.id == id).cloned() else {
            return;
        };
        if lib.kind != "folder" {
            self.toast_err("游戏目录不能当 MOD 库用：请先新建一个自建库");
            return;
        }
        self.settings.active_library_id = Some(id.to_owned());
        self.persist("activeLibraryId", serde_json::json!(id));
        self.reload_library();
        self.toast(format!("已切换到库「{}」", lib.name));
    }

    fn open_rename_dialog(&mut self, id: &str) {
        let name = self
            .settings
            .libraries
            .iter()
            .find(|l| l.id == id)
            .map(|l| l.name.clone())
            .unwrap_or_default();
        self.dlg_new_lib = None;
        self.dlg_rename = Some((id.to_owned(), rune::TextEdit::new(&name)));
    }

    fn submit_rename_dialog(&mut self) {
        let Some((id, input)) = self.dlg_rename.take() else {
            return;
        };
        let name = input.text.trim().to_owned();
        if name.is_empty() {
            self.toast_err("库名称不能为空");
            self.dlg_rename = Some((id, input));
            return;
        }
        let Some(lib) = self.settings.libraries.iter_mut().find(|l| l.id == id) else {
            return;
        };
        lib.name = name.clone();
        self.sync_libraries_raw();
        self.toast(format!("已重命名为「{name}」"));
    }

    fn open_new_library_dialog(&mut self) {
        if let Some(existing) = self.settings.mod_libraries().first() {
            self.toast_err(format!(
                "目前只支持一个自建库，已经有「{}」了。请先移除它再新建。",
                existing.name
            ));
            return;
        }
        self.dlg_rename = None;
        self.dlg_new_lib = Some((
            rune::TextEdit::new(""),
            rune::TextEdit::new(""),
            None,
        ));
    }

    fn submit_new_library_dialog(&mut self) {
        let Some((name_in, path_in, _)) = &self.dlg_new_lib else {
            return;
        };
        let name = name_in.text.trim().to_owned();
        let path = path_in.text.trim().to_owned();
        match self.create_library(&name, &path) {
            Ok(created) => {
                self.dlg_new_lib = None;
                self.toast(format!("已创建并切换到库「{created}」"));
                // 对齐原版 onLibraryCreated：建完库直接落到库页
                self.nav = 1;
                // 建完库补一次扫描（空目录也会写 scan 元数据，与手动「重新扫描」一致）
                self.start_scan_auto();
            }
            Err(e) => {
                if let Some((_, _, err)) = self.dlg_new_lib.as_mut() {
                    *err = Some(e);
                }
            }
        }
    }

    /// 创建自建库（对应原版 `libraries::create`）：成功时设为当前库并重载列表
    fn create_library(&mut self, name: &str, path: &str) -> Result<String, String> {
        if let Some(existing) = self.settings.mod_libraries().first() {
            return Err(format!(
                "目前只支持一个自建库，已经有「{}」了。请先移除它再新建。",
                existing.name
            ));
        }
        let trimmed = path.trim().trim_matches('"');
        if trimmed.is_empty() {
            return Err("路径为空".to_owned());
        }
        let dir = PathBuf::from(trimmed);
        if !dir.exists() {
            std::fs::create_dir_all(&dir).map_err(|e| format!("无法创建目录 {trimmed}: {e}"))?;
        }
        if !dir.is_dir() {
            return Err(format!("不是目录: {trimmed}"));
        }
        let abs = dir
            .canonicalize()
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_else(|_| trimmed.to_owned());
        let abs = abs.strip_prefix(r"\\?\").unwrap_or(&abs).to_owned();
        let norm = |s: &str| s.replace('/', "\\").to_ascii_lowercase();
        if self
            .settings
            .libraries
            .iter()
            .any(|l| norm(&l.path) == norm(&abs))
        {
            return Err(format!("该目录已经是库了: {abs}"));
        }
        let fallback = dir
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("新建库")
            .to_owned();
        let final_name = if name.trim().is_empty() {
            fallback
        } else {
            name.trim().to_owned()
        };
        let now = data::now_millis();
        let id = format!("lib_{now}");
        let entry = data::LibraryEntry {
            id: id.clone(),
            name: final_name.clone(),
            path: abs,
            kind: "folder".to_owned(),
            game_dir: None,
            created_at: Some(now),
        };
        self.settings.libraries.push(entry);
        self.settings.active_library_id = Some(id.clone());
        self.sync_libraries_raw();
        self.persist("activeLibraryId", serde_json::json!(id));
        self.reload_library();
        Ok(final_name)
    }

    /// 重新扫描当前库（后台线程；结果在 poll 里取回后刷新列表）
    fn start_scan(&mut self) {
        if self.scanning {
            return;
        }
        let Some(lib) = self.settings.active_library().cloned() else {
            self.toast_err("还没有任何 MOD 库，请先在首页创建一个");
            return;
        };
        let root = PathBuf::from(&lib.path);
        if !root.is_dir() {
            self.toast_err(format!("库目录不存在：{}", lib.path));
            return;
        }
        self.scanning = true;
        self.scan_quiet = false;
        if let Ok(mut g) = self.scan_slot.lock() {
            *g = None;
        }
        let slot = self.scan_slot.clone();
        std::thread::spawn(move || {
            let r = scan::scan(&root);
            if let Ok(mut g) = slot.lock() {
                *g = Some(r);
            }
        });
    }

    /// 启动时自动扫一遍库（原版每次启动都会重新扫描，用来刷新「扫描耗时」与列表）
    fn start_scan_auto(&mut self) {
        if self.scanning {
            return;
        }
        let Some(lib) = self.settings.active_library().cloned() else {
            return;
        };
        let root = PathBuf::from(&lib.path);
        if !root.is_dir() {
            return;
        }
        self.scanning = true;
        self.scan_quiet = true;
        if let Ok(mut g) = self.scan_slot.lock() {
            *g = None;
        }
        let slot = self.scan_slot.clone();
        std::thread::spawn(move || {
            let r = scan::scan(&root);
            if let Ok(mut g) = slot.lock() {
                *g = Some(r);
            }
        });
    }

    /// 自动探测游戏目录：找到后写回 settings.json 并注册/更新游戏库
    fn detect_game_dir(&mut self) {
        let Some(loc) = data::detect_game_dir() else {
            self.toast_err("没有找到 Left 4 Dead 2 的安装目录，请在设置里手动指定");
            return;
        };
        self.settings.game_dir = Some(loc.game_dir.clone());
        self.settings.game_dir_source = Some(loc.source.clone());
        if let Some(existing) = self.settings.libraries.iter_mut().find(|l| l.kind == "game") {
            existing.path = loc.addons_dir.clone();
            existing.game_dir = Some(loc.game_dir.clone());
            existing.name = "Left 4 Dead 2".to_owned();
        } else {
            self.settings.libraries.push(data::LibraryEntry {
                id: "game".to_owned(),
                name: "Left 4 Dead 2".to_owned(),
                path: loc.addons_dir.clone(),
                kind: "game".to_owned(),
                game_dir: Some(loc.game_dir.clone()),
                created_at: Some(data::now_millis()),
            });
        }
        self.persist("gameDir", serde_json::json!(loc.game_dir));
        self.persist("gameDirSource", serde_json::json!(loc.source));
        self.sync_libraries_raw();
        self.toast(format!("已找到游戏目录：{}", loc.game_dir));
    }

    // ---- 设置页 · 真动作 ----

    /// 「验证密钥」：用官方接口打一次，不保存；草稿框里有字就验草稿，否则验已存的。
    fn start_key_verify(&mut self) {
        if self.key_verifying {
            return;
        }
        let typed = self.set_key_input.text.trim().to_owned();
        let key = if !typed.is_empty() {
            if diag::check_key_format(&typed).is_none() {
                self.toast_err("Steam Web API Key 应该是 32 位十六进制字符串（可在 steamcommunity.com/dev/apikey 申请）");
                return;
            }
            typed
        } else {
            match self.settings.steam_api_key.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                Some(k) => k.to_owned(),
                None => {
                    self.toast_err("还没填写 Steam Web API Key");
                    return;
                }
            }
        };
        self.key_verifying = true;
        self.key_result = None;
        let slot = self.key_slot.clone();
        let settings = self.settings.clone();
        std::thread::spawn(move || {
            let r = diag::verify_key(&key, &settings);
            if let Ok(mut g) = slot.lock() {
                *g = Some(r);
            }
        });
    }

    /// 「开始测试」：七条链路并行探测。
    fn start_netcheck(&mut self) {
        if self.net_busy {
            return;
        }
        self.net_busy = true;
        self.net_error = None;
        let slot = self.net_slot.clone();
        let settings = self.settings.clone();
        std::thread::spawn(move || {
            let r = diag::netcheck(&settings);
            if let Ok(mut g) = slot.lock() {
                *g = Some(r);
            }
        });
    }

    /// 在线更新：检查 latest.json（程序自身版本，不是 MOD 更新）。
    fn start_app_update_check(&mut self) {
        self.start_app_update_check_opts(false);
    }

    /// `silent` = 启动时的自动检查：成功与否都不弹 toast（对齐主线 useUpdate.check(true)），
    /// 失败原因留在 `app_update_result` 里给首页版本卡显示。
    fn start_app_update_check_opts(&mut self, silent: bool) {
        if self.app_update_busy {
            return;
        }
        self.app_update_busy = true;
        self.app_update_silent = silent;
        self.app_update_result = None;
        let slot = self.app_update_slot.clone();
        let settings = self.settings.clone();
        std::thread::spawn(move || {
            let r = diag::check_update(&settings, theme::VERSION);
            if let Ok(mut g) = slot.lock() {
                *g = Some(r);
            }
        });
    }

    /// 并行探测每条更新线路能不能拿到 latest.json（进入设置页 / 改了更新地址 / 点重新测试）。
    fn start_update_lines_probe(&mut self) {
        if self.update_lines_busy {
            return;
        }
        self.update_lines_busy = true;
        let slot = self.update_lines_slot.clone();
        let settings = self.settings.clone();
        std::thread::spawn(move || {
            let r = diag::probe(&settings);
            if let Ok(mut g) = slot.lock() {
                *g = Some(r);
            }
        });
    }

    /// 手工指定某条更新线路；传空串 = 自动选择。
    fn pick_update_line(&mut self, id: String) {
        let clean: String = id
            .trim()
            .to_ascii_lowercase()
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
            .take(64)
            .collect();
        self.settings.update_line = if clean.is_empty() {
            None
        } else {
            Some(clean.clone())
        };
        self.persist(
            "updateLine",
            if clean.is_empty() {
                serde_json::Value::Null
            } else {
                serde_json::json!(clean)
            },
        );
        if clean.is_empty() {
            self.toast_info("已切回自动选择线路");
        } else {
            let label = self
                .update_lines
                .iter()
                .find(|l| l.id == clean)
                .map(|l| l.label.clone())
                .unwrap_or(clean);
            self.toast_info(format!("已指定更新线路：{label}"));
        }
        self.start_app_update_check_opts(true);
    }

    /// 「重新测速」：DoH 取候选 + TCP 握手测速。
    fn start_cdn_measure(&mut self) {
        if self.cdn_busy {
            return;
        }
        self.cdn_busy = true;
        self.cdn_cancelling = false;
        self.cdn_error = None;
        self.cdn_message = "正在通过 DoH 查询候选节点…".to_owned();
        self.cdn_cancel.store(false, Ordering::Relaxed);
        if let Ok(mut g) = self.cdn_progress.lock() {
            *g = cdn::CdnProgress {
                phase: "正在通过 DoH 查询候选节点…".to_owned(),
                percent: 2.0,
                done: 0,
                total: 0,
            };
        }
        let slot = self.cdn_slot.clone();
        let settings = self.settings.clone();
        let cancel = self.cdn_cancel.clone();
        let progress = self.cdn_progress.clone();
        std::thread::spawn(move || {
            let r = cdn::measure_with(&settings, &cancel, &progress);
            if let Ok(mut g) = slot.lock() {
                *g = Some(r);
            }
        });
    }


    /// 停止校验：置取消标志，后台线程当前这条跑完就停。
    fn cancel_audit(&mut self) {
        if !self.audit_running || self.verify_cancelling {
            return;
        }
        self.verify_cancelling = true;
        self.audit_cancel.store(true, Ordering::Relaxed);
    }

    /// 停止 CDN 测速：置取消标志，正在跑的 TCP 握手超时后结束。
    fn cancel_cdn_measure(&mut self) {
        if !self.cdn_busy || self.cdn_cancelling {
            return;
        }
        self.cdn_cancelling = true;
        self.cdn_cancel.store(true, Ordering::Relaxed);
    }

    fn open_verify_steps_dialog(&mut self) {
        if self.audit_running {
            return;
        }
        self.dlg_verify_steps = true;
    }

    fn close_verify_steps_dialog(&mut self) {
        self.dlg_verify_steps = false;
    }

    fn toggle_verify_step(&mut self, i: usize) {
        if i >= 5 {
            return;
        }
        // 依赖项：比对版本需要先勾「查工坊数据」
        if i == 1 && !self.verify_steps[0] {
            return;
        }
        self.verify_steps[i] = !self.verify_steps[i];
        if !self.verify_steps[0] {
            self.verify_steps[1] = false;
        }
        let keys = ["workshop", "version", "cover", "paths", "sha1"];
        let picked: Vec<String> = keys
            .iter()
            .enumerate()
            .filter(|(idx, _)| self.verify_steps[*idx])
            .map(|(_, k)| (*k).to_owned())
            .collect();
        self.settings.verify_steps = Some(picked);
    }

    fn select_all_verify_steps(&mut self) {
        self.verify_steps = [true; 5];
        self.settings.verify_steps = Some(
            ["workshop", "version", "cover", "paths", "sha1"]
                .iter()
                .map(|s| (*s).to_owned())
                .collect(),
        );
    }

    /// 「开始校验」：关掉步骤弹窗并按当前勾选跑校验（只勾本地步骤时也走同一条校验路径）。
    fn start_verify_from_dialog(&mut self) {
        if self.verify_steps.iter().all(|v| !*v) {
            self.toast_err("至少勾选一项要做的校验步骤");
            return;
        }
        self.dlg_verify_steps = false;
        self.start_audit(JobKind::Verify);
    }

    /// 从应用里移除库记录：只删列表项，磁盘文件原样保留。
    fn ask_remove_library(&mut self, id: &str) {
        let Some(lib) = self.settings.libraries.iter().find(|l| l.id == id) else {
            return;
        };
        if lib.kind == "game" {
            return;
        }
        self.confirm = Some(ConfirmBox {
            title: "从应用里移除这个库？".to_owned(),
            message: format!("{}\n{}", lib.name, lib.path),
            detail: "只删掉应用内的库记录，磁盘上已下载的 MOD 一个都不会删。之后把这个目录重新添加回来，就能继续用。".to_owned(),
            confirm_text: "移除".to_owned(),
            cancel_text: "取消".to_owned(),
            danger: true,
            action: ConfirmAction::RemoveLibrary(id.to_owned()),
        });
    }

    fn remove_library(&mut self, id: &str) {
        let Some(pos) = self.settings.libraries.iter().position(|l| l.id == id) else {
            return;
        };
        if self.settings.libraries[pos].kind == "game" {
            return;
        }
        let name = self.settings.libraries[pos].name.clone();
        self.settings.libraries.remove(pos);
        if self.settings.active_library_id.as_deref() == Some(id) {
            let next = self
                .settings
                .mod_libraries()
                .first()
                .map(|l| l.id.clone());
            self.settings.active_library_id = next.clone();
            if let Some(obj) = self.settings_raw.as_object_mut() {
                match next {
                    Some(v) => {
                        obj.insert("activeLibraryId".to_owned(), serde_json::json!(v));
                    }
                    None => {
                        obj.remove("activeLibraryId");
                    }
                }
            }
            self.reload_library();
        }
        self.sync_libraries_raw();
        self.toast(format!("已从应用里移除库「{name}」，磁盘上的 MOD 原样保留"));
    }

    fn start_lib_rename(&mut self, id: &str) {
        let name = self
            .settings
            .libraries
            .iter()
            .find(|l| l.id == id)
            .map(|l| l.name.clone())
            .unwrap_or_default();
        self.lib_rename_id = Some(id.to_owned());
        self.lib_rename_input = rune::TextEdit::new(&name);
    }

    fn cancel_lib_rename(&mut self) {
        self.lib_rename_id = None;
        self.lib_rename_input = rune::TextEdit::new("");
    }

    /// 回车 / 失焦提交：名字为空或没变都当取消。
    fn commit_lib_rename(&mut self) {
        let Some(id) = self.lib_rename_id.take() else {
            return;
        };
        let next = self.lib_rename_input.text.trim().to_owned();
        self.lib_rename_input = rune::TextEdit::new("");
        let Some(lib) = self.settings.libraries.iter_mut().find(|l| l.id == id) else {
            return;
        };
        if next.is_empty() || next == lib.name {
            return;
        }
        lib.name = next.clone();
        self.sync_libraries_raw();
        self.toast(format!("已重命名为「{next}」"));
    }

    /// 初始化：删掉配置目录里本程序的几份 JSON 并把内存恢复默认（原型不重启进程）。
    fn factory_reset(&mut self) {
        if self.reset_busy {
            return;
        }
        self.reset_busy = true;
        let dir = data::config_dir();
        let mut failed: Vec<String> = Vec::new();
        for (name, _, _) in bundle::ENTRIES {
            let path = dir.join(name);
            if path.exists() {
                if let Err(e) = std::fs::remove_file(&path) {
                    failed.push(format!("{name}：{e}"));
                }
            }
        }
        if !failed.is_empty() {
            self.reset_busy = false;
            self.toast_err(format!("初始化失败：{}", failed.join("；")));
            return;
        }
        self.dlq = dlq::Queue::new();
        self.settings = SettingsFile::default();
        self.settings_raw = serde_json::json!({});
        self.settings_snapshot = serde_json::to_value(&self.settings)
            .unwrap_or_else(|_| serde_json::json!({}));
        self.mods.clear();
        self.enabled.clear();
        self.groups.clear();
        self.picked.clear();
        self.recompute();
        self.set_dark = false;
        self.set_accent = 1;
        self.set_accent_custom = Accent::default_custom();
        self.set_accent_pick = None;
        self.set_show_proxy_pass = false;
        self.set_zoom = 1.0;
        self.zoom_dragging = false;
        self.font_kind = 0;
        self.font_family.clear();
        self.font_file.clear();
        self.font_label.clear();
        self.font_apply_pending = true;
        self.set_font_search = rune::TextEdit::new("");
        self.refresh_font_rows();
        self.set_motion = 2;
        self.set_motion_ms = 260;
        self.set_ease = 0;
        self.set_view_mode = 0;
        self.set_fit = [0, 1, 0, 0];
        self.set_accel = false;
        self.set_ipopt = false;
        self.set_key_input = rune::TextEdit::new("");
        self.set_proxy_input = rune::TextEdit::new("");
        self.set_proxy_user = rune::TextEdit::new("");
        self.set_proxy_pass = rune::TextEdit::new("");
        self.set_update_url = rune::TextEdit::new("");
        self.set_gamedir_input = rune::TextEdit::new("");
        self.set_args_input = rune::TextEdit::new("");
        self.set_cdn_ip = rune::TextEdit::new("");
        self.set_proxy_tab_http = false;
        self.set_mode_unlock = false;
        let fresh = self.appearance_now();
        self.applied = fresh;
        self.kit = build_kit(&fresh);
        self.reset_busy = false;
        self.toast("已初始化：配置已清空（Rune 原型未重启进程，重新打开即第一次打开的样子）");
    }

    /// 折叠启动参数里的空白（不纠正拼写；引号里的空格保留），对齐主线 normalize_launch_options。
    fn normalize_args(raw: &str) -> String {
        let mut out = String::with_capacity(raw.len());
        let mut last_space = false;
        let mut quote: Option<char> = None;
        for ch in raw.chars() {
            match quote {
                Some(q) => {
                    out.push(ch);
                    if ch == q {
                        quote = None;
                    }
                }
                None => {
                    if ch == '"' || ch == '\'' {
                        quote = Some(ch);
                        out.push(ch);
                        last_space = false;
                    } else if ch.is_whitespace() {
                        if !last_space && !out.is_empty() {
                            out.push(' ');
                            last_space = true;
                        }
                    } else {
                        out.push(ch);
                        last_space = false;
                    }
                }
            }
        }
        out.trim_end().to_owned()
    }

    /// 防抖落盘：把启动参数折叠空白后写进 settings.launch_options。
    fn save_args_now(&mut self) {
        if !self.args_dirty {
            return;
        }
        self.args_dirty = false;
        self.args_save_at = None;
        self.args_saving = true;
        let raw = self.set_args_input.text.clone();
        let cleaned = Self::normalize_args(&raw);
        self.settings.launch_options = Some(cleaned.clone());
        if cleaned != raw {
            self.set_args_input = rune::TextEdit::new(&cleaned);
        }
        self.args_saving = false;
        if !self.sync_settings() {
            // 即使与快照相同也算保存完成
        }
    }

    /// 带参数直接启动 left4dead2.exe；没有参数且走不通时回退 Steam 协议。
    /// 返回 `(via, args_count)`，via = "exe" | "steam"。
    fn launch_game_with(&mut self, raw: &str) -> Result<(&'static str, usize), String> {
        let args = crate::views::settings::split_args(raw);
        let with_args = !args.is_empty();
        let dir = self.settings.game_dir();
        let Some(dir) = dir else {
            if with_args {
                return Err("还没设置游戏目录，没法带参数启动".to_owned());
            }
            self.open_steam_game_url()?;
            return Ok(("steam", 0));
        };
        let exe = Path::new(&dir).join("left4dead2.exe");
        if !exe.is_file() {
            if with_args {
                return Err(format!(
                    "{} 下没找到 left4dead2.exe，请先在「游戏目录」里重新检测",
                    dir
                ));
            }
            self.open_steam_game_url()?;
            return Ok(("steam", 0));
        }
        let mut cmd = std::process::Command::new(&exe);
        cmd.args(&args)
            .current_dir(&dir)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        cmd.spawn()
            .map_err(|e| format!("启动 left4dead2.exe 失败：{e}"))?;
        Ok(("exe", args.len()))
    }

    fn open_steam_game_url(&self) -> Result<(), String> {
        #[cfg(windows)]
        {
            std::process::Command::new("cmd")
                .args(["/C", "start", "", "steam://rungameid/550"])
                .spawn()
                .map(|_| ())
                .map_err(|e| format!("打开 Steam 启动协议失败：{e}"))
        }
        #[cfg(not(windows))]
        {
            Err("只有 Windows 支持 Steam 启动协议".to_owned())
        }
    }

    /// 跳到 Windows「设置 → 系统 → 开发者选项」。
    fn open_dev_mode(&mut self) {
        #[cfg(windows)]
        {
            if let Err(e) = std::process::Command::new("cmd")
                .args(["/C", "start", "", "ms-settings:developers"])
                .spawn()
            {
                self.toast_err(format!("打开开发者模式设置失败：{e}"));
            }
        }
        #[cfg(not(windows))]
        {
            self.toast_err("只有 Windows 需要「开发者模式」");
        }
    }

    /// 保存手动指定的 CDN 节点：非法 / 内网 / 回环地址自动清空并回到自动选优。
    /// 空串 = 取消手动指定（不弹提示，与主线 onCustomIpCommit 一致）。
    fn save_cdn_ip(&mut self) {
        let v = self.set_cdn_ip.text.trim().to_owned();
        if v.is_empty() {
            if self.settings.download_cdn_ip.is_some() {
                self.settings.download_cdn_ip = None;
            }
            return;
        }
        if let Some(addr) = Self::normalize_cdn_ip(&v) {
            self.settings.download_cdn_ip = Some(addr.clone());
            self.set_cdn_ip = rune::TextEdit::new(&addr);
            self.toast(format!("已固定使用节点 {addr}"));
        } else {
            self.set_cdn_ip = rune::TextEdit::new("");
            self.settings.download_cdn_ip = None;
            self.toast_err("节点地址无效（或为内网 / 回环地址），已清空并回到自动选优");
        }
    }

    /// 快捷键录制：把一次按键事件转成 `Ctrl+Alt+F12` 这样的组合串。
    fn record_shortcut_event(&mut self, ev: &rune::KeyEvent) -> bool {
        use rune::Key;
        if !self.recording_shortcut {
            return false;
        }
        if matches!(ev.key, Key::Escape) {
            self.recording_shortcut = false;
            self.record_hint.clear();
            return true;
        }
        let mut mods: Vec<&'static str> = Vec::new();
        if ev.mods.ctrl || ev.mods.cmd {
            mods.push("Ctrl");
        }
        if ev.mods.alt {
            mods.push("Alt");
        }
        if ev.mods.shift {
            mods.push("Shift");
        }
        if ev.mods.logo && !(ev.mods.ctrl || ev.mods.cmd) {
            mods.push("Win");
        }
        if matches!(ev.key, Key::Modifier { .. }) {
            if mods.is_empty() {
                self.record_hint = "至少要带 Ctrl / Alt / Shift 里的一个".to_owned();
            } else {
                self.record_hint = format!("{}…", mods.join("+"));
            }
            return true;
        }
        if mods.is_empty() {
            self.record_hint = "至少要带 Ctrl / Alt / Shift 里的一个".to_owned();
            return true;
        }
        let key = match &ev.key {
            Key::Function(n) => format!("F{}", n),
            Key::Text(t) => {
                let mut cs = t.chars();
                let first = cs.next();
                if let Some(c) = first {
                    if cs.next().is_none() && c.is_ascii_alphabetic() {
                        c.to_ascii_uppercase().to_string()
                    } else {
                        t.clone()
                    }
                } else {
                    String::new()
                }
            }
            Key::Enter => "Enter".to_owned(),
            Key::Tab => "Tab".to_owned(),
            Key::Backspace => "Backspace".to_owned(),
            Key::Delete => "Delete".to_owned(),
            Key::Insert => "Insert".to_owned(),
            Key::Home => "Home".to_owned(),
            Key::End => "End".to_owned(),
            Key::PageUp => "PageUp".to_owned(),
            Key::PageDown => "PageDown".to_owned(),
            Key::Up => "Up".to_owned(),
            Key::Down => "Down".to_owned(),
            Key::Left => "Left".to_owned(),
            Key::Right => "Right".to_owned(),
            other => format!("{other:?}"),
        };
        if key.is_empty() {
            return true;
        }
        let combo = format!("{}+{}", mods.join("+"), key);
        self.settings.debug_shortcut = Some(combo.clone());
        self.recording_shortcut = false;
        self.record_hint.clear();
        self.toast(format!("快捷键已改为 {combo}"));
        true
    }

    /// 「按最新标准重刷 meta.json」。
    fn start_meta_normalize(&mut self) {
        if self.meta_busy {
            return;
        }
        let Some(lib) = self.settings.active_library().cloned() else {
            self.toast_err("还没有可用的自建库，先建一个库再刷");
            return;
        };
        if lib.kind == "game" {
            self.toast_err("游戏库的 addons 归 Steam 管，不能往里写状态文件；换成自建库再刷");
            return;
        }
        let root = PathBuf::from(&lib.path);
        if !root.is_dir() {
            self.toast_err(format!("库目录不存在：{}", lib.path));
            return;
        }
        self.meta_busy = true;
        self.meta_report = None;
        let slot = self.meta_slot.clone();
        let settings = self.settings.clone();
        std::thread::spawn(move || {
            let r = meta::normalize(&root, &settings);
            if let Ok(mut g) = slot.lock() {
                *g = Some(r);
            }
        });
    }

    /// 初始化确认框：说明会删哪些配置、哪些东西不动。
    fn open_factory_reset_confirm(&mut self) {
        if self.reset_busy {
            return;
        }
        self.confirm = Some(ConfirmBox {
            title: "初始化：删除全部配置并重启".to_owned(),
            message: "会删掉这台机器上这个程序的全部配置：设置、MOD 库列表、下载队列与历史、工坊收藏、作者昵称缓存、优选节点、流量统计，以及界面记住的主题、皮肤、字号与强调色。\n\nMOD 文件、库目录、游戏目录都不动，但正在下载和排队的任务会中断并清空。".to_owned(),
            detail: "删完立即重启，回到第一次打开的样子，且无法撤销。想留底请先点「导出配置」。".to_owned(),
            confirm_text: "删除并重启".to_owned(),
            cancel_text: "取消".to_owned(),
            danger: true,
            action: ConfirmAction::FactoryReset,
        });
    }

    /// 校验代理地址：只支持 http / https，且必须带端口。
    fn validate_proxy_target(raw: &str) -> Result<String, String> {
        let t = raw.trim();
        if t.is_empty() {
            return Err("请填写 HTTP 代理地址".to_owned());
        }
        let rest = if let Some(r) = t.strip_prefix("http://") {
            r
        } else if let Some(r) = t.strip_prefix("https://") {
            r
        } else if t.contains("://") {
            return Err("只支持 http / https 代理（如 127.0.0.1:7890）".to_owned());
        } else {
            t
        };
        let (host, port) = if let Some(after) = rest.strip_prefix('[') {
            let Some(end) = after.find(']') else {
                return Err("代理地址格式不对：IPv6 地址缺少右括号".to_owned());
            };
            let host = &after[..end];
            let Some(port) = after[end + 1..].strip_prefix(':') else {
                return Err("代理地址必须带端口（如 127.0.0.1:7890）".to_owned());
            };
            (host, port)
        } else {
            let Some((h, p)) = rest.rsplit_once(':') else {
                return Err("代理地址必须带端口（如 127.0.0.1:7890）".to_owned());
            };
            if h.contains(':') {
                return Err("IPv6 地址请用方括号包起来，如 [::1]:7890".to_owned());
            }
            (h, p)
        };
        if host.trim().is_empty() {
            return Err("代理地址缺少主机名（如 127.0.0.1:7890）".to_owned());
        }
        let port_num: u32 = port
            .parse()
            .map_err(|_| "代理端口必须是 1~65535 的数字（如 127.0.0.1:7890）".to_owned())?;
        if port_num == 0 || port_num > 65535 {
            return Err("代理端口必须是 1~65535 的数字（如 127.0.0.1:7890）".to_owned());
        }
        Ok(t.to_owned())
    }

    /// 合法 CDN 节点地址（公网 IPv4）规整。
    fn normalize_cdn_ip(raw: &str) -> Option<String> {
        let v = raw.trim();
        if v.is_empty() {
            return None;
        }
        let parsed = v.parse::<std::net::Ipv4Addr>().ok()?;
        cdn::usable(parsed).then(|| parsed.to_string())
    }

    /// 全局代理两档：无代理 / HTTP 代理（HTTP 需要已有地址才切模式）。
    fn pick_proxy_mode(&mut self, http: bool) {
        if http {
            self.set_proxy_tab_http = true;
            let has_proxy = self
                .settings
                .proxy
                .as_deref()
                .map(|s| !s.trim().is_empty())
                .unwrap_or(false);
            if has_proxy && self.settings.proxy_mode.as_deref() != Some("http") {
                self.settings.proxy_mode = Some("http".to_owned());
                self.net_report = None;
                self.start_netcheck();
            }
        } else {
            self.set_proxy_tab_http = false;
            if self.settings.proxy_mode.as_deref() == Some("http") {
                self.settings.proxy_mode = Some("none".to_owned());
                self.net_report = None;
                self.start_netcheck();
            }
        }
    }

    /// 保存并启用 HTTP 代理；`target` 传空串 = 清除代理。
    fn save_proxy(&mut self, target: Option<&str>) {
        if self.saving_proxy {
            return;
        }
        let raw = match target {
            Some(v) => v.trim().to_owned(),
            None => self.set_proxy_input.text.trim().to_owned(),
        };
        if raw.is_empty() && target.is_none() {
            return;
        }
        self.saving_proxy = true;
        self.net_report = None;
        if raw.is_empty() {
            self.settings.proxy = None;
            self.settings.proxy_mode = Some("none".to_owned());
            self.set_proxy_input = rune::TextEdit::new("");
            self.set_proxy_tab_http = false;
            self.saving_proxy = false;
            self.toast("已清除 HTTP 代理");
            self.start_netcheck();
            return;
        }
        match Self::validate_proxy_target(&raw) {
            Ok(addr) => {
                self.settings.proxy = Some(addr);
                self.settings.proxy_mode = Some("http".to_owned());
                self.set_proxy_input = rune::TextEdit::new("");
                self.set_proxy_tab_http = true;
                self.saving_proxy = false;
                self.toast("已保存并启用 HTTP 代理");
                self.start_netcheck();
            }
            Err(e) => {
                self.saving_proxy = false;
                self.toast_err(e);
            }
        }
    }

    /// 保存代理认证：用户名留空 = 不需要认证。
    fn save_proxy_auth(&mut self) {
        if self.saving_proxy_auth {
            return;
        }
        self.saving_proxy_auth = true;
        let u = self.set_proxy_user.text.trim().to_owned();
        let p = self.set_proxy_pass.text.clone();
        self.settings.proxy_username = if u.is_empty() { None } else { Some(u) };
        self.settings.proxy_password = if p.is_empty() { None } else { Some(p) };
        self.set_proxy_pass = rune::TextEdit::new("");
        self.set_show_proxy_pass = false;
        self.saving_proxy_auth = false;
        self.net_report = None;
        self.toast("已保存代理认证");
    }

    /// 取消代理认证：清用户名与密码，代理地址不动。
    fn clear_proxy_auth(&mut self) {
        if self.saving_proxy_auth {
            return;
        }
        self.settings.proxy_username = None;
        self.settings.proxy_password = None;
        self.set_proxy_user = rune::TextEdit::new("");
        self.set_proxy_pass = rune::TextEdit::new("");
        self.set_show_proxy_pass = false;
        self.net_report = None;
        self.toast("已取消代理认证");
    }

    /// Steam 浏览加速开关（启用时自动打开 IP 优选并拉一轮节点）。
    fn pick_steam_accel(&mut self, enabled: bool) {
        if self.saving_accel || self.set_accel == enabled {
            return;
        }
        self.saving_accel = true;
        self.set_accel = enabled;
        self.settings.steam_accel = Some(enabled);
        self.net_report = None;
        if enabled {
            self.set_ipopt = true;
            self.settings.ip_optimize = Some(true);
            match accel::start() {
                Ok(st) => {
                    self.accel_running = st.running;
                    self.accel_port = st.port;
                    self.accel_requests = st.requests;
                    self.accel_failures = st.failures;
                    self.accel_error = None;
                    self.accel_fingerprint = None;
                }
                Err(e) => {
                    self.accel_running = false;
                    self.accel_error = Some(e.clone());
                    self.toast_err(e);
                }
            }
            let custom = self
                .settings
                .download_cdn_ip
                .as_deref()
                .map(|s| !s.trim().is_empty())
                .unwrap_or(false);
            if !self.cdn_busy && !custom && self.cdn_cache.nodes.is_empty() {
                self.start_cdn_measure();
            }
        } else {
            accel::stop();
            self.accel_running = false;
            self.accel_port = 0;
            self.accel_error = None;
        }
        self.start_netcheck();
        self.saving_accel = false;
    }

    /// IP 优选独立开关：关闭时级联关掉 Steam 浏览加速、下载出口「IP 优选」回「跟随网络设置」。
    fn toggle_ip_optimize(&mut self, enabled: bool) {
        if self.saving_ipopt || self.set_ipopt == enabled {
            return;
        }
        self.saving_ipopt = true;
        self.set_ipopt = enabled;
        self.settings.ip_optimize = Some(enabled);
        self.net_report = None;
        if !enabled {
            if self.set_accel {
                self.set_accel = false;
                self.settings.steam_accel = Some(false);
                self.accel_running = false;
            }
            if self.settings.download_egress.as_deref() == Some("cdn") {
                self.settings.download_egress = Some("follow".to_owned());
                self.settings.download_via_proxy = Some(false);
            }
        } else if !self.cdn_busy {
            self.start_cdn_measure();
        }
        self.start_netcheck();
        self.saving_ipopt = false;
    }

    /// 行尾「指定 / 取消」：固定用这颗节点，或取消后回到自动选优。
    fn specify_cdn_ip(&mut self, ip: &str) {
        let cur = self
            .settings
            .download_cdn_ip
            .as_deref()
            .map(str::trim)
            .filter(|v| !v.is_empty());
        if cur == Some(ip) {
            self.settings.download_cdn_ip = None;
            self.set_cdn_ip = rune::TextEdit::new("");
            self.toast("已取消指定，回到自动选优");
            return;
        }
        let Some(addr) = Self::normalize_cdn_ip(ip) else {
            self.toast_err("节点地址无效（或为内网 / 回环地址），无法指定");
            return;
        };
        self.settings.download_cdn_ip = Some(addr.clone());
        self.set_cdn_ip = rune::TextEdit::new(&addr);
        self.toast(format!("已指定使用节点 {addr}"));
    }

    /// 下载出口四档；选「IP 优选」时顺带打开独立开关。
    fn set_download_egress(&mut self, mode: &str) {
        if self.settings.download_egress.as_deref().unwrap_or("follow") == mode {
            return;
        }
        self.settings.download_egress = Some(mode.to_owned());
        self.settings.download_via_proxy = Some(mode == "proxy");
        if mode == "cdn" {
            self.set_ipopt = true;
            self.settings.ip_optimize = Some(true);
            if !self.cdn_busy && self.cdn_cache.nodes.is_empty() {
                self.start_cdn_measure();
            }
        }
    }

    /// 更新频道：稳定版 / 测试版。
    fn pick_update_channel(&mut self, key: &str) {
        let cur = self
            .settings
            .update_channel
            .as_deref()
            .filter(|s| !s.is_empty())
            .unwrap_or("stable");
        if cur == key {
            return;
        }
        self.settings.update_channel = Some(key.to_owned());
        self.toast(if key == "beta" {
            "已切到测试版频道（版本号会带 -beta）"
        } else {
            "已切回稳定版频道"
        });
    }

    /* ---------- 界面字体（对齐主线 useFont / FontPicker） ---------- */

    fn persist_font(&mut self) {
        self.settings.font = Some(data::FontCfg {
            kind: Some(
                match self.font_kind {
                    1 => "system",
                    2 => "custom",
                    _ => "default",
                }
                .to_owned(),
            ),
            family: (self.font_kind == 1).then(|| self.font_family.clone()),
            file: (self.font_kind == 2).then(|| self.font_file.clone()),
            label: (self.font_kind == 2).then(|| self.font_label.clone()),
        });
        self.font_apply_pending = true;
    }

    fn pick_default_font(&mut self) {
        self.font_kind = 0;
        self.persist_font();
    }

    fn pick_system_font(&mut self, family: &str) {
        self.font_kind = 1;
        self.font_family = family.to_owned();
        self.persist_font();
    }

    fn pick_custom_font(&mut self, file: &str, label: &str) {
        self.font_kind = 2;
        self.font_file = file.to_owned();
        self.font_label = label.to_owned();
        self.persist_font();
    }

    fn remove_custom_font(&mut self, file: &str) {
        match fonts::remove(file) {
            Ok(()) => {
                self.font_faces.remove(file);
                if self.font_kind == 2 && self.font_file == file {
                    self.font_kind = 0;
                    self.persist_font();
                }
                self.refresh_font_rows();
                self.toast(format!("已移除导入的字体 {file}"));
            }
            Err(e) => self.toast_err(e),
        }
    }

    fn import_font_file(&mut self, path: &str) {
        match fonts::import(path) {
            Ok(cf) => {
                self.toast(format!("已导入字体 {}", cf.label));
                self.pick_custom_font(&cf.file, &cf.label);
                self.font_preview_pending = true;
                self.refresh_font_rows();
            }
            Err(e) => self.toast_err(e),
        }
    }

    /// 重建设置页字体列表的行（搜索词变了、导入 / 移除了字体时调用；每帧不重复扫盘）
    fn refresh_font_rows(&mut self) {
        let system: &[String] = if self.font_system_loaded {
            fonts::system_families()
        } else {
            &[]
        };
        self.font_rows = fonts::rows(
            &self.set_font_search.text,
            &fonts::list_custom(),
            system,
            self.font_system_loaded,
            self.font_system_loading,
            self.font_load_error.as_deref(),
        );
        self.font_rows_stale = false;
    }

    /// 点「加载」才枚举系统字体（DirectWrite 一次要走完整字体集合，默认不付这个开销）。
    /// 后台线程执行，成功后再刷新列表；失败时保留错误文案，按钮变「重试」。
    fn load_system_fonts(&mut self) {
        if self.font_system_loading || self.font_system_loaded {
            return;
        }
        self.font_system_loading = true;
        self.font_load_error = None;
        self.refresh_font_rows();
        let slot = self.font_system_slot.clone();
        std::thread::spawn(move || {
            let r = std::panic::catch_unwind(|| fonts::system_families().len())
                .map(|_| ())
                .map_err(|_| "系统字体枚举异常".to_owned());
            if let Ok(mut g) = slot.lock() {
                *g = Some(r);
            }
        });
    }

    /// 把已导入的字体都注册进 Rune，让字体列表里每一项能按自己的字体预览。
    /// 与当前生效字体共用 `font_faces` 缓存（文件名 → sans 字体栈）。
    fn register_font_previews(&mut self, tx: &mut Tx) {
        for cf in fonts::list_custom() {
            if self.font_faces.contains_key(&cf.file) {
                continue;
            }
            let Ok(bytes) = fonts::read_custom(&cf.file) else {
                continue;
            };
            if let Some(first) = tx.add_font(bytes).into_iter().next() {
                self.font_faces
                    .insert(cf.file, fonts::family_stack(&first));
            }
        }
    }

    /// 当前字体对应的 Rune sans 字体栈。自定义字体首次用到时读文件字节注册进 Rune
    /// （`tx.add_font` 返回字体自带的族名），按文件名缓存，不用每次读盘。
    fn font_sans(&mut self, tx: &mut Tx) -> String {
        match self.font_kind {
            1 => fonts::family_stack(&self.font_family),
            2 => {
                let file = self.font_file.clone();
                if file.is_empty() {
                    return fonts::DEFAULT_SANS.to_owned();
                }
                if let Some(stack) = self.font_faces.get(&file) {
                    return stack.clone();
                }
                match fonts::read_custom(&file) {
                    Ok(bytes) => {
                        let families = tx.add_font(bytes);
                        let stack = families
                            .first()
                            .map(|f| fonts::family_stack(f))
                            .unwrap_or_else(|| fonts::DEFAULT_SANS.to_owned());
                        self.font_faces.insert(file, stack.clone());
                        stack
                    }
                    Err(_) => fonts::DEFAULT_SANS.to_owned(),
                }
            }
            _ => fonts::DEFAULT_SANS.to_owned(),
        }
    }

    fn toggle_auto_check_update(&mut self, on: bool) {
        self.settings.auto_check_update = Some(on);
        self.toast(if on {
            "启动时会自动检查更新"
        } else {
            "已关闭自动检查，只能手动查"
        });
    }

    fn save_update_url(&mut self) {
        if !self.set_url_edited {
            return;
        }
        let v = self.set_update_url.text.trim().to_owned();
        self.settings.update_url = if v.is_empty() { None } else { Some(v.clone()) };
        self.set_url_edited = false;
        self.set_update_url = rune::TextEdit::new(&v);
        self.toast(if v.is_empty() {
            "已恢复默认更新地址"
        } else {
            "更新地址已保存"
        });
        // 地址变了，能用的线路也跟着变（自定义地址只有一条），重新测一遍
        self.start_update_lines_probe();
    }

    /// 手动指定游戏目录：校验是否包含 left4dead2，写回并登记游戏库。
    fn save_game_dir(&mut self) {
        if self.saving_gamedir {
            return;
        }
        let raw = self
            .set_gamedir_input
            .text
            .trim()
            .trim_matches('"')
            .to_owned();
        if raw.is_empty() {
            return;
        }
        self.saving_gamedir = true;
        let Some(loc) = data::validate_game_dir(Path::new(&raw)) else {
            self.saving_gamedir = false;
            self.toast_err("这个目录不是 Left 4 Dead 2 的安装位置（需要包含 left4dead2 文件夹）");
            return;
        };
        self.settings.game_dir = Some(loc.game_dir.clone());
        self.settings.game_dir_source = Some(loc.source.clone());
        if let Some(existing) = self.settings.libraries.iter_mut().find(|l| l.kind == "game") {
            existing.path = loc.addons_dir.clone();
            existing.game_dir = Some(loc.game_dir.clone());
            existing.name = "Left 4 Dead 2".to_owned();
        } else {
            self.settings.libraries.push(data::LibraryEntry {
                id: "game".to_owned(),
                name: "Left 4 Dead 2".to_owned(),
                path: loc.addons_dir.clone(),
                kind: "game".to_owned(),
                game_dir: Some(loc.game_dir.clone()),
                created_at: Some(data::now_millis()),
            });
        }
        self.sync_libraries_raw();
        self.set_gamedir_input = rune::TextEdit::new("");
        self.saving_gamedir = false;
        self.toast(format!("已保存游戏目录：{}", loc.game_dir));
    }

    /// 注册 `saferoom://` 到当前用户注册表（指向当前 exe）。
    fn register_deeplink(&mut self) {
        match diag::register_protocol() {
            Ok(_) => {
                self.deeplink_status = diag::protocol_status();
                self.toast("已把 saferoom:// 指向当前程序");
            }
            Err(e) => self.toast_err(e),
        }
    }

    fn open_traffic_reset_confirm(&mut self) {
        self.confirm = Some(ConfirmBox {
            title: "清零流量统计？".to_owned(),
            message: String::new(),
            detail: "「本次运行」「今天」「累计」三档会一起归零，已经记下的数据没法恢复。".to_owned(),
            confirm_text: "清零".to_owned(),
            cancel_text: "取消".to_owned(),
            danger: true,
            action: ConfirmAction::ResetTraffic,
        });
    }

    // ---- 配置备份（导出 / 导入） ----

    fn open_bundle_dialog(&mut self, mode: u8) {
        let picked_export = crate::bundle::list()
            .into_iter()
            .filter(|f| f.exists)
            .map(|f| f.name)
            .collect();
        self.dlg_bundle = Some(BundleDialog {
            mode,
            error: None,
            picked_export,
            zip_path: None,
            zip_entries: Vec::new(),
            zip_others: Vec::new(),
            picked_import: Vec::new(),
            show_pick: false,
            exported: None,
            imported: None,
        });
    }

    /// 导出配置到 `<配置目录>/backups/saferoom-config-<时间>.json`（按弹窗勾选的文件名）。
    fn bundle_export_now(&mut self) {
        let picked: Vec<String> = self
            .dlg_bundle
            .as_ref()
            .map(|d| d.picked_export.clone())
            .unwrap_or_default();
        if picked.is_empty() {
            return;
        }
        match bundle::export_selected(None, &picked) {
            Ok((path, count, bytes, missing)) => {
                let miss = if missing.is_empty() {
                    String::new()
                } else {
                    format!("；本地没有：{}", missing.join("、"))
                };
                if let Some(d) = self.dlg_bundle.as_mut() {
                    d.error = None;
                    d.exported = Some((path.to_string_lossy().to_string(), count, bytes));
                }
                self.toast(format!(
                    "已导出 {count} 项配置（{}）{miss}",
                    human_size(bytes)
                ));
            }
            Err(e) => {
                if let Some(d) = self.dlg_bundle.as_mut() {
                    d.error = Some(e.clone());
                }
                self.toast_err(e);
            }
        }
    }

    /// 导入页签选中一份已有备份：读出里面认得的条目与不认识的条目。
    fn bundle_pick_zip(&mut self, path: PathBuf) {
        match bundle::inspect(&path) {
            Ok((entries, others)) => {
                if let Some(d) = self.dlg_bundle.as_mut() {
                    d.error = if entries.is_empty() {
                        Some("这个备份包里没有认识的配置文件".to_owned())
                    } else {
                        None
                    };
                    d.picked_import = entries.iter().map(|e| e.name.clone()).collect();
                    d.zip_entries = entries
                        .into_iter()
                        .map(|e| (e.name, e.title, e.note, e.size))
                        .collect();
                    d.zip_others = others;
                    d.zip_path = Some(path);
                    d.show_pick = false;
                    d.imported = None;
                }
            }
            Err(e) => {
                if let Some(d) = self.dlg_bundle.as_mut() {
                    d.error = Some(e);
                }
            }
        }
    }

    /// 导入页签「导入选中项」。
    fn bundle_import_now(&mut self) {
        let Some(d) = self.dlg_bundle.as_ref() else { return };
        let Some(path) = d.zip_path.clone() else { return };
        let picked = d.picked_import.clone();
        if picked.is_empty() {
            return;
        }
        match bundle::import_selected(&path, &picked) {
            Ok((names, backup)) => {
                self.settings_raw = data::load_settings_raw();
                self.settings_snapshot = serde_json::to_value(&self.settings)
                    .unwrap_or_else(|_| serde_json::json!({}));
                self.netstat_reload();
                let n = names.len();
                if let Some(d) = self.dlg_bundle.as_mut() {
                    d.error = None;
                    d.imported = Some((n, backup));
                }
                self.toast(format!("已恢复 {n} 项配置"));
            }
            Err(e) => {
                if let Some(d) = self.dlg_bundle.as_mut() {
                    d.error = Some(e);
                }
            }
        }
    }

    /// 重置后重读流量账（导入 netstat.json 之后用）。
    fn netstat_reload(&mut self) {
        netstat::init(&data::config_dir());
        self.net_snapshot = Some(netstat::snapshot());
    }

    // ---- 库迁移 ----

    fn open_migrate_dialog(&mut self, lib_id: &str) {
        let Some(lib) = self.settings.libraries.iter().find(|l| l.id == lib_id) else {
            return;
        };
        if lib.kind != "folder" {
            self.toast_err("游戏库路径由 Steam 管理，不能迁移");
            return;
        }
        self.dlg_migrate = Some(MigrateBox {
            lib_id: lib.id.clone(),
            source: lib.path.clone(),
            target: rune::TextEdit::new(""),
            error: None,
        });
    }

    fn migrate_input(&mut self) -> &mut rune::TextEdit {
        &mut self.dlg_migrate.as_mut().unwrap().target
    }

    fn submit_migrate_dialog(&mut self) {
        if self.migrate_busy {
            return;
        }
        let Some(d) = self.dlg_migrate.as_ref() else { return };
        let target = d.target.text.trim().to_owned();
        if target.is_empty() {
            if let Some(d) = self.dlg_migrate.as_mut() {
                d.error = Some("请填写新的库目录路径".to_owned());
            }
            return;
        }
        let lib_id = d.lib_id.clone();
        let source = d.source.clone();
        if let Some(d) = self.dlg_migrate.as_mut() {
            d.error = None;
        }
        self.migrate_busy = true;
        let slot = self.migrate_slot.clone();
        std::thread::spawn(move || {
            let r = migrate::move_library(&source, &target).map(|o| (lib_id, o));
            if let Ok(mut g) = slot.lock() {
                *g = Some(r);
            }
        });
    }

    // ---- 目录选择（游戏目录「浏览」） ----

    fn open_browse_dialog(&mut self) {
        let typed = self.set_gamedir_input.text.trim().trim_matches('"').to_owned();
        let mut current = PathBuf::from(&typed);
        if !current.is_dir() {
            current = self
                .settings
                .game_dir()
                .map(PathBuf::from)
                .filter(|p| p.is_dir())
                .unwrap_or_else(|| {
                    let drives = ["C:\\", "D:\\", "E:\\", "F:\\"];
                    drives
                        .iter()
                        .map(PathBuf::from)
                        .find(|p| p.is_dir())
                        .unwrap_or_else(|| PathBuf::from("C:\\"))
                });
        }
        let go = rune::TextEdit::new(&current.to_string_lossy().to_string());
        self.dlg_browse = Some(BrowseBox {
            current,
            error: None,
            go_input: go,
        });
    }

    fn browse_go_input(&mut self) -> &mut rune::TextEdit {
        &mut self.dlg_browse.as_mut().unwrap().go_input
    }

    fn browse_goto(&mut self, dir: &str) {
        let p = PathBuf::from(dir.trim().trim_matches('"'));
        if p.is_dir() {
            if let Some(d) = self.dlg_browse.as_mut() {
                d.current = p;
                d.error = None;
            }
        } else if let Some(d) = self.dlg_browse.as_mut() {
            d.error = Some(format!("目录不存在：{}", p.display()));
        }
    }

    fn browse_choose(&mut self, dir: PathBuf) {
        let text = dir.to_string_lossy().to_string();
        self.set_gamedir_input = rune::TextEdit::new(&text);
        self.dlg_browse = None;
    }

    // ---- 首启访问模式（RequestModeDialog）与无库引导 ----

    fn open_request_mode_dialog(&mut self) {
        let existing = self
            .settings
            .steam_api_key
            .as_deref()
            .map(str::trim)
            .filter(|k| !k.is_empty())
            .unwrap_or("");
        self.dlg_request_mode = Some(RequestModeBox {
            mode: if existing.is_empty() { 0 } else { 1 },
            key_input: rune::TextEdit::new(existing),
            show_key: false,
            verifying: false,
            probe: None,
            error: None,
        });
    }

    fn rm_choose(&mut self, idx: usize) {
        let existing = self
            .settings
            .steam_api_key
            .as_deref()
            .map(str::trim)
            .filter(|k| !k.is_empty())
            .unwrap_or("")
            .to_owned();
        let Some(d) = self.dlg_request_mode.as_mut() else {
            return;
        };
        if d.mode != idx {
            d.mode = idx;
            d.error = None;
            d.probe = None;
            if idx == 1 && d.key_input.text.trim().is_empty() && !existing.is_empty() {
                d.key_input = rune::TextEdit::new(&existing);
            }
        }
    }

    fn rm_input(&mut self) -> &mut rune::TextEdit {
        let d = self.dlg_request_mode.as_mut().unwrap();
        d.probe = None;
        d.error = None;
        &mut d.key_input
    }

    fn rm_toggle_show_key(&mut self) {
        if let Some(d) = self.dlg_request_mode.as_mut() {
            d.show_key = !d.show_key;
        }
    }

    fn rm_key_valid(&self) -> bool {
        self.dlg_request_mode
            .as_ref()
            .map(|d| diag::check_key_format(&d.key_input.text).is_some())
            .unwrap_or(false)
    }

    fn rm_can_submit(&self) -> bool {
        let Some(d) = self.dlg_request_mode.as_ref() else {
            return false;
        };
        d.mode == 0 || diag::check_key_format(&d.key_input.text).is_some()
    }

    fn start_rm_verify(&mut self) {
        let Some(d) = self.dlg_request_mode.as_mut() else {
            return;
        };
        if d.verifying {
            return;
        }
        let Some(key) = diag::check_key_format(&d.key_input.text) else {
            d.error = Some(
                "Steam Web API Key 应该是 32 位十六进制字符串（可在 steamcommunity.com/dev/apikey 申请）"
                    .to_owned(),
            );
            return;
        };
        d.verifying = true;
        d.probe = None;
        d.error = None;
        if let Ok(mut g) = self.rm_slot.lock() {
            *g = None;
        }
        let slot = self.rm_slot.clone();
        let settings = self.settings.clone();
        std::thread::spawn(move || {
            let r = diag::verify_key(&key, &settings);
            if let Ok(mut g) = slot.lock() {
                *g = Some(r);
            }
        });
    }

    /// 「进入应用」：保存访问模式，标记首启完成；若还没有 MOD 库接着弹建库引导
    fn submit_request_mode(&mut self) {
        if self.submit_request_mode_inner() {
            self.maybe_guide_library();
        }
    }

    /// 返回 true 表示已保存并关闭对话框
    fn submit_request_mode_inner(&mut self) -> bool {
        let Some(d) = self.dlg_request_mode.as_ref() else {
            return false;
        };
        let mode = d.mode;
        let typed = d.key_input.text.trim().to_owned();
        if mode == 1 {
            let Some(key) = diag::check_key_format(&typed) else {
                if let Some(d) = self.dlg_request_mode.as_mut() {
                    d.error = Some(
                        "请填写 32 位十六进制的 Steam Web API Key（可在 steamcommunity.com/dev/apikey 申请）"
                            .to_owned(),
                    );
                }
                return false;
            };
            self.settings.steam_api_key = Some(key.clone());
            self.set_key_input = rune::TextEdit::new(&key);
            self.settings.request_mode = Some("own_key".to_owned());
            self.persist("steamApiKey", serde_json::json!(key));
            self.persist("requestMode", serde_json::json!("own_key"));
        } else {
            self.settings.request_mode = Some("anonymous".to_owned());
            self.persist("requestMode", serde_json::json!("anonymous"));
        }
        self.settings.first_run_done = Some(true);
        self.persist("firstRunDone", serde_json::json!(true));
        self.dlg_request_mode = None;
        self.toast(if mode == 1 {
            "已选择 API 模式，可随时在「设置 → 访问模式」里修改"
        } else {
            "已选择匿名模式，可随时在「设置 → 访问模式」里修改"
        });
        true
    }

    /// 一个自建 MOD 库都没有时自动弹建库引导（对齐原版 `showCreateLibrary`）
    fn maybe_guide_library(&mut self) {
        if self.settings.mod_libraries().is_empty() && self.dlg_new_lib.is_none() {
            self.open_new_library_dialog();
        }
    }

    // ---- 关闭行为（closeBehavior）与退出确认 ----

    /// 队列里还在跑 / 排队的任务数
    fn running_download_count(&self) -> usize {
        self.dlq.active_count()
    }

    /// 用户点了关闭按钮 / Alt+F4：按 closeBehavior 决定收进托盘还是退出；
    /// 退出前若还有下载在跑，先弹确认（与主线 tray::on_main_close 一致）。
    fn handle_close_request(&mut self, tx: &mut Tx) -> rune::CloseResponse {
        if self.dlg_request_mode.is_some() {
            // 首启的必答题，不许绕过
            return rune::CloseResponse::Defer;
        }
        let quit = self.settings.close_behavior.as_deref() == Some("quit");
        if quit {
            let running = self.running_download_count();
            if running > 0 {
                self.open_quit_confirm(running);
                return rune::CloseResponse::Defer;
            }
            self.flush_window_state();
            rune::CloseResponse::Close
        } else {
            // 收进托盘：隐藏窗口但程序继续在后台跑；托盘没建出来才退回最小化
            if !tray::hide() {
                tx.minimize();
            }
            rune::CloseResponse::Defer
        }
    }

    /// 托盘右键菜单动作（对应主线 tray::tray_menu_action）。
    fn tray_action(&mut self, action: &str, tx: &mut Tx) {
        match action {
            "show" => {
                tray::reveal();
            }
            "game" => {
                // 与设置页「启动游戏」走同一条逻辑，用持久化的启动参数
                let raw = self.settings.launch_options.clone().unwrap_or_default();
                if let Err(e) = self.launch_game_with(&raw) {
                    // 菜单已经收起，叫回主窗口用 toast 兜住错误，别静默失败
                    tray::reveal();
                    self.toast_err(e);
                }
            }
            "library" => {
                tray::reveal();
                self.nav = 1;
            }
            "restart" => {
                // 与主线托盘「重启程序」一致：不碰下载队列，新进程启动后自动恢复未完成任务。
                // Rune 的 tx.relaunch() 会等本进程放开单实例锁后再拉起，避免二次启动被转发掉。
                debug_console::info("tray", "托盘菜单：重启程序");
                self.flush_window_state();
                tx.relaunch();
            }
            "quit" => self.request_quit(tx),
            _ => {}
        }
    }

    /// 托盘「退出」与关闭按钮走同一条退出关卡：有下载在跑先确认，否则直接退。
    /// 打开独立后台日志窗口（对齐主线 debug_window::open）；已开就聚焦不重复建。
    fn open_debug_window(&mut self, tx: &mut Tx) {
        if self.debug_win_open {
            tx.focus_window("debug-log");
            return;
        }
        self.debug_win_open = true;
        debug_console::info("debug", "打开后台日志窗口");
        tx.open_shared_window(
            rune::SharedWindowSpec::new(
                "debug-log",
                "后台日志 · 调试模式",
                (880.0, 560.0),
                debug_console::debug_view,
            )
            .min_size((520.0, 320.0))
            .poll(debug_poll)
            .on_close(|s: &mut App, _tx| {
                s.debug_win_open = false;
                // 主线：关掉后台日志窗口即等于关闭调试模式，下次启动不再自动弹
                if s.settings.debug_mode.unwrap_or(false) {
                    s.settings.debug_mode = Some(false);
                    s.debug_mode_applied = false;
                    s.persist("debugMode", serde_json::json!(false));
                }
                debug_console::info("debug", "后台日志窗口已关闭");
            }),
        );
    }

    /// 建自绘托盘菜单小窗（对齐主线 tray.rs 的 menu_window）：一直藏着复用，
    /// 首次右键由 `tray_menu_open_at` 摆位显示。创建失败退回系统原生菜单。
    fn ensure_tray_menu(&mut self, tx: &mut Tx) {
        #[cfg(windows)]
        if tray::menu_handle().is_none() {
            tx.open_shared_window(
                rune::SharedWindowSpec::new(
                    "tray-menu",
                    "SafeRoom 菜单",
                    (
                        views::tray_menu::WIN_W,
                        views::tray_menu::WIN_H,
                    ),
                    views::tray_menu::tray_menu_view,
                )
                .options(
                    rune::WindowOptions::default()
                        .visible(false)
                        .borderless(true)
                        .resizable(false)
                        .min_size((0.0, 0.0))
                        .always_on_top(true),
                )
                .open_inactive()
                .on_created(|h| crate::tray::register_menu_handle(h))
                .on_open_failed(|_s: &mut App, _reason, _tx| {
                    crate::tray::fallback_to_native_menu();
                })
                .on_focus(|s: &mut App, focused, _tx| {
                    // 主线：窗口失焦即收起；弹出瞬间 Windows 可能先报一次 false，忽略 200ms
                    if !focused && now_ms().saturating_sub(s.tray_menu_opened_at) > 200 {
                        crate::tray::hide_menu();
                        s.tray_menu_hover = None;
                    }
                })
                .on_key_capture(|s: &mut App, key, _tx| {
                    if matches!(key.key, rune::Key::Escape) {
                        crate::tray::hide_menu();
                        s.tray_menu_hover = None;
                        true
                    } else {
                        false
                    }
                }),
            );
        }
        #[cfg(not(windows))]
        let _ = tx;
    }

    /// 托盘右键：把自绘菜单摆到指针旁并弹出（物理像素坐标来自托盘线程）。
    fn tray_menu_open_at(&mut self, px: i32, py: i32) {
        self.tray_menu_opened_at = now_ms();
        self.tray_menu_hover = None;
        tray::show_menu_at(px, py);
    }

    /// 关窗 / 退出前把内存里记住的窗口位置写进 settings.json（对齐主线 window_state::save）
    fn flush_window_state(&mut self) {
        if let Some(state) = window_state::flush() {
            if self.settings.window_state != Some(state) {
                self.settings.window_state = Some(state);
                self.persist("windowState", serde_json::json!(state));
            }
        }
    }

    fn request_quit(&mut self, tx: &mut Tx) {
        let running = self.running_download_count();
        if running > 0 {
            tray::reveal();
            self.open_quit_confirm(running);
        } else {
            self.flush_window_state();
            tx.quit();
        }
    }

    fn open_quit_confirm(&mut self, running: usize) {
        self.confirm = Some(ConfirmBox {
            title: "还有下载没跑完".to_owned(),
            message: format!("队列里还有 {running} 个任务在跑或排队，现在退出会中断它们。"),
            detail: "未完成的分块不会保留：下次启动时这些记录会标为「已中断」，需要重新添加。"
                .to_owned(),
            confirm_text: "仍然退出".to_owned(),
            cancel_text: "继续下载".to_owned(),
            danger: true,
            action: ConfirmAction::QuitApp,
        });
    }

    // ---- 写入 Steam 启动选项 ----

    fn sync_steam_args_confirm(&mut self) {
        self.confirm = Some(ConfirmBox {
            title: "写入 Steam 启动选项？".to_owned(),
            message: "会把当前启动选项写进 Steam 的 localconfig.vdf（L4D2 / app 550）。".to_owned(),
            detail: "需要先完全退出 Steam，否则它退出时会把旧值写回去。写入前会自动备份 localconfig.vdf。"
                .to_owned(),
            confirm_text: "写入 Steam".to_owned(),
            cancel_text: "取消".to_owned(),
            danger: false,
            action: ConfirmAction::WriteSteamArgs,
        });
    }

    fn sync_steam_args(&mut self) {
        let args = self.set_args_input.text.trim().to_owned();
        match steamcfg::sync_launch_options(&args) {
            Ok(r) => {
                if r.changed {
                    let prev = r.previous.unwrap_or_else(|| "（空）".to_owned());
                    self.toast(format!(
                        "已写入 Steam 启动选项，下次从 Steam 启动就生效（原值：{prev}）"
                    ));
                } else {
                    self.toast("Steam 里的启动选项已经和这里一致，无需修改");
                }
            }
            Err(e) => self.toast_err(e),
        }
    }

    /// 用 on_layout 实测的导航项矩形同步滑块目标；首帧直接到位，之后沿曲线平滑滑过去。
    /// 设置页（nav=5）对齐 master measureThumb：没有 .nav-item.active 时只把滑块淡出，位置不动。
    fn sync_nav_thumb(&mut self, initial: bool) {
        let vis = self.nav < 5;
        let t = theme::cur();
        let target_fill = if vis { t.seg_active } else { t.seg_active.alpha(0.0) };
        let base_shadow = t.shadow.alpha(0.10);
        let target_shadow = if vis { base_shadow } else { base_shadow.alpha(0.0) };
        if initial || !self.nav_thumb_ready {
            self.nav_thumb_fill.snap(target_fill);
            self.nav_thumb_shadow.snap(target_shadow);
        } else {
            self.nav_thumb_fill.set(target_fill);
            self.nav_thumb_shadow.set(target_shadow);
        }
        if !vis {
            return;
        }
        let idx = self.nav.min(4);
        let (Some(anchor_x), w) = (self.nav_anchor_x, self.nav_items_rect[idx][2]) else {
            return;
        };
        if w <= 0.0 {
            return;
        }
        let off = [self.nav_items_rect[idx][0] - anchor_x, 0.0];
        if initial || !self.nav_thumb_ready {
            self.nav_thumb_off.snap(off);
            self.nav_thumb_w.snap(w);
            self.nav_thumb_ready = true;
        } else {
            self.nav_thumb_off.set(off);
            self.nav_thumb_w.set(w);
        }
    }

    /// 下载出口滑块：用 on_layout 实测的按钮矩形对齐（对齐 master SlideThumb）
    fn sync_egress_thumb(&mut self, initial: bool) {
        let idx = match self.settings.download_egress.as_deref() {
            Some("direct") => 1,
            Some("proxy") => 2,
            Some("cdn") => 3,
            _ => 0,
        };
        let (Some(anchor_x), w) = (self.egress_anchor_x, self.egress_items_rect[idx][2]) else {
            return;
        };
        if w <= 0.0 {
            return;
        }
        let off = [self.egress_items_rect[idx][0] - anchor_x, 0.0];
        if initial || !self.egress_thumb_ready {
            self.egress_thumb_off.snap(off);
            self.egress_thumb_w.snap(w);
            self.egress_thumb_ready = true;
        } else {
            self.egress_thumb_off.set(off);
            self.egress_thumb_w.set(w);
        }
    }

    fn active_lib_root(&self) -> PathBuf {
        self.settings
            .active_library()
            .map(|l| PathBuf::from(&l.path))
            .unwrap_or_else(|| PathBuf::from(MOD_ROOT))
    }

    /// 把当前库的启停状态同步到游戏 addons 与 addonlist.txt（没配游戏目录时什么都不做）
    fn sync_game_addons(&mut self) {
        let Some(dir) = self.settings.game_dir() else { return };
        let root = self.active_lib_root();
        let list: Vec<(String, u64, bool)> = self
            .mods
            .iter()
            .map(|m| (m.key.clone(), m.size, m.enabled))
            .collect();
        if let Err(e) = game::sync_game(Path::new(&dir), &root, &list) {
            self.toast_err(e);
        }
    }

    /// 单个 MOD 启停：更新内存并写回库内 state.json
    fn set_mod_enabled(&mut self, idx: usize, on: bool) {
        if on {
            if let Some(ext) = self.mods.get(idx).and_then(|m| m.archive.as_deref()) {
                self.toast_err(crate::archive::warning_of(ext));
                return;
            }
        }
        let Some(m) = self.mods.get_mut(idx) else {
            return;
        };
        if m.archive.is_some() {
            return;
        }
        if m.enabled == on {
            return;
        }
        m.enabled = on;
        let key = m.key.clone();
        if on {
            self.enabled.insert(key.clone());
        } else {
            self.enabled.remove(&key);
        }
        let root = self.active_lib_root();
        if let Err(e) = data::update_enabled_state(&root, &[(key, on)]) {
            self.toast_err(format!("保存启用状态失败：{e}"));
        }
        self.sync_game_addons();
        self.recompute();
    }

    fn toggle(&mut self, idx: usize) {
        let Some(m) = self.mods.get(idx) else { return };
        let next = !m.enabled;
        self.set_mod_enabled(idx, next);
    }

    /// 加载顺序：把某条上移 / 下移一位并写回 order.json
    fn move_mod(&mut self, idx: usize, delta: i32) {
        if !self.order_editing {
            return;
        }
        if !self.query.text.trim().is_empty() || self.filter != 0 {
            self.toast_info("搜索或筛选时不能调整顺序，清掉筛选再试");
            return;
        }
        let target = idx as i32 + delta;
        if target < 0 || target as usize >= self.mods.len() {
            return;
        }
        let other = target as usize;
        self.mods.swap(idx, other);
        if self.selected == Some(idx) {
            self.selected = Some(other);
        } else if self.selected == Some(other) {
            self.selected = Some(idx);
        }
        self.recompute();
        let root = self.active_lib_root();
        let keys: Vec<String> = self.mods.iter().map(|m| m.key.clone()).collect();
        if let Err(e) = data::save_order(&root, &keys) {
            self.toast_err(format!("保存加载顺序失败：{e}"));
        }
    }

    /// 整库启用 / 禁用（一次写回 state.json）
    fn set_all_enabled(&mut self, on: bool) {
        let mut updates: Vec<(String, bool)> = Vec::new();
        for m in self.mods.iter_mut() {
            if m.archive.is_some() {
                continue;
            }
            if m.enabled != on {
                m.enabled = on;
                updates.push((m.key.clone(), on));
            }
        }
        for m in &self.mods {
            if m.enabled {
                self.enabled.insert(m.key.clone());
            } else {
                self.enabled.remove(&m.key);
            }
        }
        if updates.is_empty() {
            self.toast_info(if on {
                "库内 MOD 已经全部启用"
            } else {
                "库内 MOD 已经全部禁用"
            });
            return;
        }
        let root = self.active_lib_root();
        match data::update_enabled_state(&root, &updates) {
            Ok(()) => {
                self.toast(format!(
                    "已{} {} 个 MOD",
                    if on { "启用" } else { "禁用" },
                    updates.len()
                ));
                self.sync_game_addons();
            }
            Err(e) => self.toast_err(format!("保存启用状态失败：{e}")),
        }
        self.recompute();
    }

    fn is_picked(&self, idx: usize) -> bool {
        self.mods
            .get(idx)
            .map(|m| self.picked.contains(&m.key))
            .unwrap_or(false)
    }

    /// 卡片 / 列表行 Ctrl / Shift 点击：切换这一条的多选状态（卡片模式不支持勾选）
    fn pick_toggle(&mut self, idx: usize) {
        if self.view != 1 {
            return;
        }
        let Some(m) = self.mods.get(idx) else { return };
        let key = m.key.clone();
        if let Some(pos) = self.picked.iter().position(|k| *k == key) {
            self.picked.remove(pos);
        } else {
            self.picked.push(key);
        }
    }

    fn picked_indices(&self) -> Vec<usize> {
        self.mods
            .iter()
            .enumerate()
            .filter(|(_, m)| self.picked.contains(&m.key))
            .map(|(i, _)| i)
            .collect()
    }

    /// 启用 / 禁用勾中的 MOD（一次写回 state.json）
    fn set_picked_enabled(&mut self, on: bool) {
        let idxs = self.picked_indices();
        if idxs.is_empty() {
            return;
        }
        let mut updates: Vec<(String, bool)> = Vec::new();
        for &i in &idxs {
            let Some(m) = self.mods.get_mut(i) else {
                continue;
            };
            let key = m.key.clone();
            if m.enabled != on {
                m.enabled = on;
                updates.push((key.clone(), on));
            }
            if on {
                self.enabled.insert(key);
            } else {
                self.enabled.remove(&key);
            }
        }
        if updates.is_empty() {
            self.toast_info(if on {
                format!("勾中的 {} 个 MOD 已经全部启用", idxs.len())
            } else {
                format!("勾中的 {} 个 MOD 已经全部禁用", idxs.len())
            });
            return;
        }
        let root = self.active_lib_root();
        match data::update_enabled_state(&root, &updates) {
            Ok(()) => {
                self.toast(format!(
                    "已{} {} 个 MOD",
                    if on { "启用" } else { "禁用" },
                    updates.len()
                ));
                self.sync_game_addons();
            }
            Err(e) => self.toast_err(format!("保存启用状态失败：{e}")),
        }
        self.recompute();
    }

    /// 弹出删除确认框（对应原版 `deleteFiles` 的两档文案）
    fn open_delete_confirm(&mut self, files: Vec<String>, permanent: bool) {
        let n = files.len();
        if n == 0 {
            return;
        }
        self.confirm = Some(if permanent {
            ConfirmBox {
                title: format!("彻底删除选中的 {n} 个 MOD？"),
                message: "文件会被直接删除，不进系统回收站。".to_owned(),
                detail: "删掉就找不回来了。只是想清理列表的话，改用「移入回收站」。".to_owned(),
                confirm_text: format!("彻底删除 {n} 个"),
                cancel_text: "取消".to_owned(),
                danger: true,
                action: ConfirmAction::DeleteMods { files, permanent: true },
            }
        } else {
            ConfirmBox {
                title: format!("删除选中的 {n} 个 MOD？"),
                message: "文件移入系统回收站（可找回），同时取消启用；清单不动、合集只摘成员。"
                    .to_owned(),
                detail: "库里的 MOD 文件可能有好几个 GB，删完记得清空回收站才真正腾出空间。"
                    .to_owned(),
                confirm_text: "移入回收站".to_owned(),
                cancel_text: "取消".to_owned(),
                danger: true,
                action: ConfirmAction::DeleteMods { files, permanent: false },
            }
        });
    }

    fn confirm_ok(&mut self, tx: &mut Tx) {
        let Some(box_) = self.confirm.take() else {
            return;
        };
        match box_.action {
            ConfirmAction::DeleteMods { files, permanent } => self.delete_mods(files, permanent),
            ConfirmAction::DisbandGroup { id } => self.delete_group(&id),
            ConfirmAction::ClearDownloads => self.clear_downloads(),
            ConfirmAction::CancelAllDownloads => self.cancel_all_downloads(),
            ConfirmAction::ResetTraffic => {
                netstat::reset();
                self.net_snapshot = Some(netstat::snapshot());
                self.toast("流量统计已清零");
            }
            ConfirmAction::UnsubscribeMod { id, .. } => self.subs_set(&id, false),
            ConfirmAction::RemoveLibrary(id) => self.remove_library(&id),
            ConfirmAction::FactoryReset => self.factory_reset(),
            ConfirmAction::WriteSteamArgs => self.sync_steam_args(),
            ConfirmAction::StartUpdateCheck => self.start_update_check_inner(true),
            ConfirmAction::RunAudit { kind, files } => self.start_audit_inner(kind, true, files),
            ConfirmAction::QuitApp => {
                self.flush_window_state();
                tx.quit();
            }
        }
    }

    fn confirm_cancel(&mut self) {
        self.confirm = None;
    }

    /// 库内相对路径解析（拒绝绝对路径与 `..` 之类的越界段）
    fn resolve_inside(root: &Path, rel: &str) -> Option<PathBuf> {
        data::resolve_inside(root, rel)
    }

    /// 删除若干 MOD（`permanent` 为真直接删文件，否则移入回收站），完成后重新扫描库
    fn delete_mods(&mut self, files: Vec<String>, permanent: bool) {
        let root = self.active_lib_root();
        let mut deleted: Vec<String> = Vec::new();
        let mut failed: Vec<String> = Vec::new();
        for file in &files {
            let Some(path) = Self::resolve_inside(&root, file) else {
                failed.push(format!("{file}：路径不合法"));
                continue;
            };
            if !path.exists() {
                failed.push(format!("{file}：文件不存在"));
                continue;
            }
            let outcome = if permanent {
                std::fs::remove_file(&path).map_err(|e| e.to_string())
            } else {
                data::move_to_trash(&path)
            };
            match outcome {
                Ok(()) => deleted.push(file.clone()),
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
            if let Some(dir) = self.settings.game_dir() {
                let removed: Vec<(String, u64)> = deleted
                    .iter()
                    .map(|k| {
                        let sz = self
                            .mods
                            .iter()
                            .find(|m| m.key == *k)
                            .map(|m| m.size)
                            .unwrap_or(0);
                        (k.clone(), sz)
                    })
                    .collect();
                game::detach(Path::new(&dir), &root, &removed);
            }
            if let Err(e) = data::forget_enabled_state(&root, &deleted) {
                eprintln!("清理启停状态失败：{e}");
            }
            // 重新扫一遍库：清掉已删文件的缓存、顺序表与启停记录
            let _ = scan::scan(&root);
            let mut gs = groups::load(&root);
            for g in gs.iter_mut() {
                g.members.retain(|m| !deleted.contains(m));
            }
            gs.retain(|g| !g.members.is_empty());
            let _ = groups::save(&root, &gs);
            let keep: Vec<String> = self
                .picked
                .iter()
                .filter(|k| !deleted.contains(*k))
                .cloned()
                .collect();
            self.selected = None;
            self.reload_library();
            self.picked = keep;
            self.sync_game_addons();
        }
        if failed.is_empty() {
            if permanent {
                self.toast(format!("已彻底删除 {} 个 MOD", deleted.len()));
            } else {
                self.toast(format!("已把 {} 个 MOD 移入回收站", deleted.len()));
            }
        } else {
            let first = &failed[0];
            let more = if failed.len() > 1 { " …" } else { "" };
            self.toast_err(format!(
                "{} 个没删掉（{}{}）{}",
                failed.len(),
                first,
                more,
                if permanent {
                    ""
                } else {
                    "，可在文件被占用时改用「彻底删除」"
                }
            ));
        }
    }

    /// targets 正好凑齐某个合集的全员时，返回 (id, name)（对应原版 `coveringGroup`）
    fn covering_group(&self, files: &[String]) -> Option<(String, String)> {
        if files.is_empty() {
            return None;
        }
        let set: std::collections::HashSet<&str> =
            files.iter().map(|f| f.as_str()).collect();
        self.groups
            .iter()
            .find(|g| {
                !g.members.is_empty()
                    && g.members.len() == set.len()
                    && g.members.iter().all(|m| set.contains(m.as_str()))
            })
            .map(|g| (g.id.clone(), g.name.clone()))
    }

    /// 「加入合集」子菜单（对应原版 `groupItems`）
    fn group_submenu(&self, files: &[String]) -> Vec<MenuItem> {
        let mut items = Vec::new();
        for g in &self.groups {
            let all_here = !files.is_empty()
                && files.iter().all(|f| g.members.iter().any(|m| m == f));
            items.push(MenuItem {
                hint: g.members.len().to_string(),
                disabled: all_here,
                ..mi(&g.name, Some(&crate::icons::PACKAGE), MenuAct::GroupAdd(g.id.clone()))
            });
        }
        if items.is_empty() {
            items.push(MenuItem {
                disabled: true,
                ..mi("还没有合集", None, MenuAct::None)
            });
        }
        items.push(mi_div());
        let grouped = files.iter().filter(|f| self.group_of_key(f).is_some()).count();
        items.push(MenuItem {
            disabled: grouped > 0,
            ..mi("新建合集…", Some(&crate::icons::PLUS), MenuAct::NewGroup)
        });
        items
    }

    /// 「添加到清单」子菜单（对应原版 `listItems`）
    fn list_submenu(&self, files: &[String], group: Option<(String, String)>) -> Vec<MenuItem> {
        let lists = lists::load(&self.active_lib_root());
        let mut items: Vec<MenuItem> = lists
            .iter()
            .map(|l| {
                MenuItem {
                    hint: l.mods.len().to_string(),
                    ..mi(
                        &l.name,
                        Some(&crate::icons::LIST),
                        MenuAct::ListAdd {
                            id: l.id.clone(),
                            files: Some(files.to_vec()),
                            group: group.clone(),
                        },
                    )
                }
            })
            .collect();
        if items.is_empty() {
            items.push(MenuItem {
                disabled: true,
                ..mi("还没有清单", None, MenuAct::None)
            });
        }
        items.push(mi_div());
        items.push(mi("创建清单…", Some(&crate::icons::PLUS), MenuAct::ListNew));
        items.push(mi("管理清单…", Some(&crate::icons::SLIDERS), MenuAct::ListManage));
        items
    }

    /// 把一批 MOD 加入指定清单（对应原版 `addToList`）
    fn list_add_files(
        &mut self,
        id: &str,
        files: &[String],
        group: Option<(String, String)>,
    ) {
        let group = group.or_else(|| self.covering_group(files));
        let items: Vec<lists::ListItem> = files
            .iter()
            .filter_map(|f| {
                self.mods.iter().find(|m| &m.key == f).map(|m| lists::ListItem {
                    file: m.key.clone(),
                    title: Some(m.custom_title.clone().unwrap_or_else(|| m.title.clone())),
                    workshop_id: Some(m.workshop_id.clone()),
                    group_id: group.as_ref().map(|(id, _)| id.clone()),
                    group_name: group.as_ref().map(|(_, n)| n.clone()),
                })
            })
            .collect();
        if items.is_empty() {
            return;
        }
        let root = self.active_lib_root();
        let mut lists = lists::load(&root);
        let Some(list) = lists.iter_mut().find(|l| l.id == id) else {
            return;
        };
        let added = lists::add_items(list, items, data::now_millis());
        let (total, name, group_name) = (list.mods.len(), list.name.clone(), group.map(|(_, n)| n));
        if let Err(e) = lists::save(&root, &lists) {
            self.toast_err(format!("保存清单失败：{e}"));
            return;
        }
        if let Some(d) = self.lists_dialog.as_mut() {
            d.lists = lists.clone();
        }
        if added > 0 {
            self.toast(if let Some(g) = group_name {
                format!("已把合集「{g}」（{added} 个）加入清单「{name}」（共 {total} 个）")
            } else {
                format!("已把 {added} 个 MOD 加入清单「{name}」（共 {total} 个）")
            });
        } else {
            self.toast_info(format!("这些 MOD 已经在清单「{name}」里了"));
        }
    }

    /// 卡片 / 列表行右键菜单（对应原版 `openRowMenu`）：
    /// 卡片模式只对当前这一条弹菜单，不写入勾选状态（左上角不出现对勾）。
    fn open_row_menu(&mut self, idx: usize, x: f32, y: f32) {
        if idx >= self.mods.len() {
            return;
        }
        let targets = if self.view == 1 && self.is_picked(idx) {
            self.picked_indices()
        } else {
            vec![idx]
        };
        let n = targets.len();
        let files: Vec<String> = targets.iter().map(|&i| self.mods[i].key.clone()).collect();
        let with_count = |text: &str| -> String {
            if n > 1 {
                format!("{text}（{n} 个）")
            } else {
                text.to_owned()
            }
        };
        let is_on = self.mods[idx].enabled;
        // 压缩包仅存档展示：启停 / 校验 / 质检 / 合集 / 清单都不可用，避免误推送
        let archive_ext = targets
            .iter()
            .find_map(|&i| self.mods[i].archive.as_deref());
        let blocked = archive_ext.is_some();
        let group_sub = self.group_submenu(&files);
        let list_sub = self.list_submenu(&files, self.covering_group(&files));
        let mut toggle_item = mi(
            if is_on { "禁用" } else { "启用" },
            Some(&crate::icons::CHECK),
            MenuAct::Toggle(idx),
        );
        toggle_item.disabled = n != 1 || blocked;
        if let Some(ext) = archive_ext {
            toggle_item.hint = crate::archive::warning_of(ext);
        }
        let items = vec![
            MenuItem {
                disabled: n != 1,
                ..mi("查看详情", Some(&crate::icons::INFO), MenuAct::OpenDetail(idx))
            },
            toggle_item,
            MenuItem {
                disabled: blocked,
                ..mi(with_count("校验"), Some(&crate::icons::SHIELD), MenuAct::Verify)
            },
            MenuItem {
                disabled: blocked,
                ..mi(with_count("质检"), Some(&crate::icons::SHIELD), MenuAct::Qc)
            },
            mi_div(),
            MenuItem {
                disabled: blocked,
                sub: group_sub,
                ..mi(
                    with_count("加入合集"),
                    Some(&crate::icons::PACKAGE),
                    MenuAct::None,
                )
            },
            MenuItem {
                disabled: blocked,
                sub: list_sub,
                ..mi(
                    with_count("添加到清单"),
                    Some(&crate::icons::LIST),
                    MenuAct::None,
                )
            },
            mi_div(),
            MenuItem {
                danger: true,
                sub: vec![
                    MenuItem {
                        hint: "可找回".to_owned(),
                        ..mi("移入回收站", None, MenuAct::DeleteTrash(files.clone()))
                    },
                    MenuItem {
                        hint: "不可恢复".to_owned(),
                        danger: true,
                        ..mi("彻底删除", None, MenuAct::DeleteForever(files))
                    },
                ],
                ..mi(with_count("删除"), Some(&crate::icons::TRASH), MenuAct::None)
            },
        ];
        self.menu = Some(MenuState {
            x,
            y,
            items,
            sub: None,
        });
    }

    /// 执行右键菜单项
    fn menu_run(&mut self, act: MenuAct) {
        self.menu = None;
        match act {
            MenuAct::None => {}
            MenuAct::OpenDetail(idx) => self.selected = Some(idx),
            MenuAct::Toggle(idx) => self.toggle(idx),
            MenuAct::Verify => self.start_audit(crate::audit::JobKind::Verify),
            MenuAct::Qc => self.start_audit(crate::audit::JobKind::Qc),
            MenuAct::AuditFiles { kind, files } => {
                self.start_audit_inner(kind, false, Some(files));
            }
            MenuAct::NewGroup => self.open_new_group_prompt(),
            MenuAct::GroupAdd(id) => {
                let files: Vec<String> = self
                    .picked_indices()
                    .into_iter()
                    .map(|i| self.mods[i].key.clone())
                    .collect();
                let root = self.active_lib_root();
                match groups::add_members(&root, &id, &files) {
                    Ok(added) => {
                        self.groups = groups::load(&root);
                        self.recompute();
                        let name = self.groups.iter().find(|g| g.id == id)
                            .map(|g| g.name.clone()).unwrap_or_default();
                        self.toast(format!("已把 {added} 个 MOD 加入合集「{name}」"));
                    }
                    Err(e) => self.toast_err(format!("加入合集失败：{e}")),
                }
            }
            MenuAct::ListAdd { id, files, group } => {
                let files = files.unwrap_or_else(|| {
                    self.picked_indices()
                        .into_iter()
                        .map(|i| self.mods[i].key.clone())
                        .collect()
                });
                self.list_add_files(&id, &files, group);
            }
            MenuAct::ListNew => {
                self.prompt = Some(PromptBox {
                    title: "创建清单".to_owned(),
                    message: String::new(),
                    label: "清单名称".to_owned(),
                    placeholder: "比如「周末联机」".to_owned(),
                    input: rune::TextEdit::new(""),
                    confirm_text: "创建".to_owned(),
                    allow_empty: false,
                    action: PromptAct::NewList,
                });
            }
            MenuAct::ListManage => self.open_lists_dialog(),
            MenuAct::DeleteTrash(files) => self.open_delete_confirm(files, false),
            MenuAct::DeleteForever(files) => self.open_delete_confirm(files, true),
            MenuAct::GroupToggle(id) => self.toggle_group_expand(&id),
            MenuAct::GroupRename(id) => self.open_rename_group_prompt(&id),
            MenuAct::GroupDelete(id) => self.open_disband_confirm(&id),
            MenuAct::SortPick(i) => {
                self.sort = i;
                if i != 4 {
                    self.order_editing = false;
                }
                self.recompute();
            }
            MenuAct::WsSortPick(i) => {
                if self.ws_browse_sort != i {
                    self.ws_browse_sort = i;
                    if !self.ws_browse_busy {
                        self.ws_browse(1);
                    }
                }
            }
            MenuAct::WsTypePick(i) => {
                let t = i as u8;
                if self.ws_browse_type != t {
                    self.ws_browse_type = t;
                    if !self.ws_browse_busy {
                        self.ws_browse(1);
                    }
                }
            }
        }
    }

    /// 队列任务到达终态后落一条历史记录：完成的顺便补进内存 MOD 列表
    fn record_dl_task(&mut self, t: &dlq::Task) {
        let id = t.workshop_id.clone();
        let lib = self
            .settings
            .libraries
            .iter()
            .find(|l| l.id == t.library_id)
            .cloned();
        let lib_name = lib
            .as_ref()
            .map(|l| l.name.clone())
            .unwrap_or_else(|| t.library_name.clone());
        let lib_id = lib
            .as_ref()
            .map(|l| l.id.clone())
            .unwrap_or_else(|| t.library_id.clone());
        let lib_path = lib.as_ref().map(|l| l.path.clone()).unwrap_or_default();
        if t.status == dlq::Status::Done && !id.is_empty() {
            let key_str = format!("{id}/{id}.vpk");
            if !self.mods.iter().any(|m| m.key == key_str) {
                let dir = Path::new(&lib_path).join(&id);
                let cover = ["jpg", "png", "img"]
                    .iter()
                    .map(|ext| dir.join(format!("{id}.{ext}")))
                    .find(|p| p.exists());
                let size = t.bytes_total.max(t.bytes_done);
                self.mods.insert(
                    0,
                    ModItem {
                        key: key_str,
                        title: t.title.clone(),
                        custom_title: None,
                        orig_title: String::new(),
                        author: String::new(),
                        size,
                        enabled: false,
                        workshop_id: id.clone(),
                        is_workshop: true,
                        content_tags: Vec::new(),
                        tags: Vec::new(),
                        desc: String::new(),
                        desc_segs: Vec::new(),
                        desc_source: "addoninfo.txt",
                        cover,
                        published_at: None,
                        workshop_updated: None,
                        filename: None,
                        subscriptions: None,
                        favorited: None,
                        views: None,
                        lifetime_subscriptions: None,
                        lifetime_favorited: None,
                        modified_at: Some(data::now_millis()),
                        deps: Vec::new(),
                        file_url: None,
                        preview_url: None,
                        archive: None,
                        valid: true,
                        qc_invalid: false,
                        versions: 1,
                        group_id: None,
                        sha1: None,
                        archived: false,
                    },
                );
                self.recompute();
            }
        }
        let status_key = t.status.key();
        let total = t.bytes_total.max(t.bytes_done);
        let percent = if t.status == dlq::Status::Done {
            100.0
        } else if t.bytes_total > 0 {
            (t.bytes_done as f64 * 100.0 / t.bytes_total as f64).clamp(0.0, 100.0)
        } else {
            0.0
        };
        let (msg, err, files_present) = match t.status {
            dlq::Status::Done => ("已完成 · 校验通过".to_owned(), None, Some(true)),
            dlq::Status::Canceled => ("已取消".to_owned(), None, None),
            _ => ("下载失败".to_owned(), t.error.clone(), None),
        };
        let inmem = data::DownloadTask {
            key: t.key.clone(),
            workshop_id: Some(id.clone()),
            title: t.title.clone(),
            library_name: Some(lib_name.clone()),
            library_id: Some(lib_id.clone()),
            status: status_key.to_owned(),
            percent: Some(percent),
            message: Some(msg.clone()),
            bytes_done: t.bytes_done,
            bytes_total: total,
            speed: Some(0.0),
            created_at: Some(t.created_at),
            started_at: t.started_at,
            finished_at: t.finished_at,
            error: err.clone(),
            group_name: None,
            collection_id: None,
            parent: None,
            thumb: (!t.thumb.is_empty()).then(|| t.thumb.clone()),
            threads: None,
            cdn_ip: None,
            cdn_geo: None,
            cdn: None,
            proxy: None,
            source: Some("cdn".to_owned()),
            files_present,
            direct_url: None,
            files: if t.status == dlq::Status::Done { t.files.clone() } else { Vec::new() },
            chunks: Vec::new(),
            items: Vec::new(),
        };
        self.downloads.retain(|x| x.key != t.key);
        self.downloads.insert(0, inmem);
        let record = serde_json::json!({
            "key": t.key.clone(),
            "workshopId": id,
            "title": t.title.clone(),
            "libraryId": lib_id,
            "libraryName": lib_name,
            "status": status_key,
            "percent": percent,
            "message": msg,
            "bytesDone": t.bytes_done,
            "bytesTotal": total,
            "speed": 0,
            "source": "cdn",
            "files": if t.status == dlq::Status::Done { t.files.clone() } else { Vec::<String>::new() },
            "filesPresent": files_present,
            "error": err,
            "createdAt": t.created_at,
            "startedAt": t.started_at,
            "finishedAt": t.finished_at,
            "thumb": t.thumb.clone(),
            "items": [],
            "parent": null,
        });
        let key = t.key.clone();
        let _ = data::edit_downloads(move |tasks| {
            tasks.retain(|x| x.get("key").and_then(|k| k.as_str()) != Some(key.as_str()));
            tasks.insert(0, record);
        });
    }

    /// 从历史记录里移除一条下载任务（只删记录，不动库里的文件）
    fn remove_download(&mut self, key: &str) {
        self.downloads.retain(|t| t.key != key);
        let key = key.to_owned();
        let _ = data::edit_downloads(move |tasks| {
            tasks.retain(|t| t.get("key").and_then(|k| k.as_str()) != Some(key.as_str()));
        });
    }

    /// 清空下载历史（保留未结束的任务）
    fn clear_downloads(&mut self) {
        self.downloads.retain(|t| data::download_active(&t.status));
        let _ = data::edit_downloads(|tasks| {
            tasks.retain(|t| {
                t.get("status")
                    .and_then(|s| s.as_str())
                    .map(data::download_active)
                    .unwrap_or(false)
            });
        });
        self.toast("已清空下载历史");
    }

    /// 清空已完成 / 历史任务前的确认框（对应原版 `onClear`）
    fn open_clear_downloads_confirm(&mut self) {
        let history: Vec<&data::DownloadTask> = self
            .downloads
            .iter()
            .filter(|t| !data::download_active(&t.status))
            .collect();
        let n = history.len();
        if n == 0 {
            return;
        }
        let failed = history
            .iter()
            .filter(|t| matches!(t.status.as_str(), "error" | "failed"))
            .count();
        let detail = if failed > 0 {
            format!("其中 {failed} 条是失败的，清掉之后不能重试。只删下载记录，已经下到库里的 MOD 文件不受影响。")
        } else {
            "只删下载记录，已经下到库里的 MOD 文件不受影响。".to_owned()
        };
        self.confirm = Some(ConfirmBox {
            title: "清空已完成的任务？".to_owned(),
            message: format!("历史里还有 {n} 条记录，清空后列表会变空。"),
            detail,
            confirm_text: "清空".to_owned(),
            cancel_text: "取消".to_owned(),
            danger: true,
            action: ConfirmAction::ClearDownloads,
        });
    }

    /// 解散合集前的确认框（对应原版 `onDeleteGroup` 的 ask 文案）
    fn open_disband_confirm(&mut self, id: &str) {
        let Some(g) = self.groups.iter().find(|g| g.id == id) else {
            return;
        };
        let name = g.name.clone();
        let count = g.members.len();
        self.confirm = Some(ConfirmBox {
            title: format!("解散合集「{name}」？"),
            message: format!("{count} 个文件会恢复成独立的 MOD。"),
            detail: "只是取消「它们是一套」的记录，库里的 vpk 文件一个都不会动。".to_owned(),
            confirm_text: "解散".to_owned(),
            cancel_text: "取消".to_owned(),
            danger: true,
            action: ConfirmAction::DisbandGroup { id: id.to_owned() },
        });
    }

    /// 表头全选框：全选 / 取消全选当前列表里的 MOD
    fn toggle_all_picked(&mut self) {
        let all_keys: Vec<String> = self
            .shown
            .iter()
            .filter_map(|b| match b {
                Block::Mod(i) => Some(self.mods[*i].key.clone()),
                Block::Group(_) => None,
            })
            .collect();
        let all_picked = !all_keys.is_empty() && all_keys.iter().all(|k| self.picked.contains(k));
        if all_picked {
            self.picked.clear();
        } else {
            for k in all_keys {
                if !self.picked.contains(&k) {
                    self.picked.push(k);
                }
            }
        }
    }

    /// 合集右键菜单（对应原版 `openGroupMenu`）
    fn open_group_menu(&mut self, gi: usize, x: f32, y: f32) {
        let Some(g) = self.groups.get(gi) else { return };
        let id = g.id.clone();
        let name = g.name.clone();
        let expanded = self.expanded_groups.contains(&id);
        let n = g.members.len();
        let members = g.members.clone();
        let del_files = if self.picked.is_empty() {
            members.clone()
        } else {
            self.picked.clone()
        };
        let del_n = del_files.len();
        let with_count = |text: &str| {
            if n > 0 {
                format!("{text}（{n} 个）")
            } else {
                text.to_owned()
            }
        };
        let del_sub = vec![
            MenuItem {
                hint: "可找回".to_owned(),
                ..mi(
                    format!("移入回收站（{del_n} 个）"),
                    Some(&crate::icons::TRASH),
                    MenuAct::DeleteTrash(del_files.clone()),
                )
            },
            MenuItem {
                hint: "不可恢复".to_owned(),
                danger: true,
                ..mi(
                    format!("彻底删除（{del_n} 个）"),
                    Some(&crate::icons::TRASH),
                    MenuAct::DeleteForever(del_files),
                )
            },
        ];
        let items = vec![
            mi(
                if expanded { "收起成员" } else { "展开成员" },
                Some(&crate::icons::LAYERS),
                MenuAct::GroupToggle(id.clone()),
            ),
            MenuItem {
                disabled: n == 0,
                ..mi(
                    with_count("校验合集"),
                    Some(&crate::icons::SHIELD),
                    MenuAct::AuditFiles {
                        kind: crate::audit::JobKind::Verify,
                        files: members.clone(),
                    },
                )
            },
            MenuItem {
                disabled: n == 0,
                ..mi(
                    with_count("质检合集"),
                    Some(&crate::icons::SHIELD),
                    MenuAct::AuditFiles {
                        kind: crate::audit::JobKind::Qc,
                        files: members.clone(),
                    },
                )
            },
            MenuItem {
                disabled: n == 0,
                sub: self.list_submenu(&members, Some((id.clone(), name))),
                ..mi("整体加入清单", Some(&crate::icons::LIST), MenuAct::None)
            },
            mi_div(),
            mi("重命名", Some(&crate::icons::PENCIL), MenuAct::GroupRename(id.clone())),
            // 解散只取消「它们是一套」的记录，不删文件，因此不标红
            mi("解散合集", Some(&crate::icons::X), MenuAct::GroupDelete(id)),
            MenuItem {
                danger: true,
                disabled: del_n == 0,
                sub: del_sub,
                ..mi(
                    if del_n > 0 {
                        format!("删除选中（{del_n} 个）")
                    } else {
                        "删除选中".to_owned()
                    },
                    Some(&crate::icons::TRASH),
                    MenuAct::None,
                )
            },
        ];
        self.menu = Some(MenuState {
            x,
            y,
            items,
            sub: None,
        });
    }

    /// 打开重命名 MOD 输入框（对应原版详情抽屉里点标题改名）
    fn open_rename_mod(&mut self, idx: usize) {
        let Some(m) = self.mods.get(idx) else { return };
        if let Some(ext) = m.archive.as_deref() {
            self.toast_err(crate::archive::warning_of(ext));
            return;
        }
        let cur = m
            .custom_title
            .clone()
            .unwrap_or_else(|| m.title.clone());
        self.prompt = Some(PromptBox {
            title: "重命名 MOD".to_owned(),
            message: String::new(),
            label: "显示名称".to_owned(),
            placeholder: "留空恢复原始名称".to_owned(),
            input: rune::TextEdit::new(&cur),
            confirm_text: "保存".to_owned(),
            allow_empty: true,
            action: PromptAct::RenameMod { idx },
        });
    }

    fn prompt_cancel(&mut self) {
        self.prompt = None;
    }

    fn prompt_submit(&mut self) {
        let Some(p) = self.prompt.take() else {
            return;
        };
        let text = p.input.text.trim().to_owned();
        if text.is_empty() && !p.allow_empty {
            self.prompt = Some(p);
            return;
        }
        match p.action {
            PromptAct::RenameMod { idx } => {
                let Some(m) = self.mods.get(idx) else {
                    return;
                };
                let key = m.key.clone();
                let same = match m.custom_title.as_deref() {
                    Some(c) => c == text,
                    None => text == m.title,
                };
                if same {
                    return;
                }
                let root = self.active_lib_root();
                let value = if text.is_empty() {
                    None
                } else {
                    Some(text.as_str())
                };
                match data::set_custom_title(&root, &key, value) {
                    Ok((saved, display)) => {
                        if let Some(m) = self.mods.get_mut(idx) {
                            m.custom_title = saved.clone();
                            m.title = display;
                        }
                        self.recompute();
                        match saved {
                            Some(v) => self.toast(format!("已重命名为「{v}」")),
                            None => self.toast("已恢复原始名称"),
                        }
                    }
                    Err(e) => self.toast_err(e),
                }
            }
            PromptAct::NewGroup { members } => {
                if text.is_empty() {
                    return;
                }
                let root = self.active_lib_root();
                match groups::create(&root, &text, &members) {
                    Ok(g) => {
                        let n = g.members.len();
                        self.groups.push(g.clone());
                        self.expanded_groups.push(g.id.clone());
                        self.picked.clear();
                        self.recompute();
                        self.toast(format!("已建合集「{}」· {n} 个文件", g.name));
                    }
                    Err(e) => self.toast_err(format!("创建合集失败：{e}")),
                }
            }
            PromptAct::NewList => {
                if text.is_empty() {
                    return;
                }
                let files: Vec<String> = self
                    .picked_indices()
                    .into_iter()
                    .map(|i| self.mods[i].key.clone())
                    .collect();
                let group = self.covering_group(&files);
                let items: Vec<lists::ListItem> = files
                    .iter()
                    .filter_map(|f| {
                        self.mods.iter().find(|m| &m.key == f).map(|m| lists::ListItem {
                            file: m.key.clone(),
                            title: Some(m.custom_title.clone().unwrap_or_else(|| m.title.clone())),
                            workshop_id: Some(m.workshop_id.clone()),
                            group_id: group.as_ref().map(|(id, _)| id.clone()),
                            group_name: group.as_ref().map(|(_, n)| n.clone()),
                        })
                    })
                    .collect();
                let root = self.active_lib_root();
                let mut lists = lists::load(&root);
                match lists::create(&mut lists, &text, items, data::now_millis()) {
                    Ok(id) => match lists::save(&root, &lists) {
                        Ok(()) => {
                            if let Some(d) = self.lists_dialog.as_mut() {
                                d.lists = lists.clone();
                            }
                            let n = lists.iter().find(|l| l.id == id).map(|l| l.mods.len()).unwrap_or(0);
                            self.toast(format!("已创建清单「{text}」· {n} 个 MOD"));
                        }
                        Err(e) => self.toast_err(format!("保存清单失败：{e}")),
                    },
                    Err(e) => self.toast_err(e),
                }
            }
            PromptAct::RenameGroup { id } => {
                let root = self.active_lib_root();
                match groups::rename(&root, &id, &text) {
                    Ok(()) => {
                        if let Some(g) = self.groups.iter_mut().find(|g| g.id == id) {
                            g.name = text.clone();
                        }
                        self.recompute();
                        self.toast(format!("已重命名合集为「{text}」"));
                    }
                    Err(e) => self.toast_err(format!("重命名合集失败：{e}")),
                }
            }
        }
    }

    /// 某个 MOD 属于哪个合集（下标）
    fn group_of_key(&self, key: &str) -> Option<usize> {
        let k = key.replace('\\', "/").to_ascii_lowercase();
        self.groups.iter().position(|g| {
            g.members
                .iter()
                .any(|m| m.replace('\\', "/").to_ascii_lowercase() == k)
        })
    }

    /// 工具栏「新建合集」：用勾选的 MOD 建合集（对应原版 `onNewGroup`）
    fn open_new_group_prompt(&mut self) {
        let idxs = self.picked_indices();
        if idxs.is_empty() {
            self.toast_info("先选中要放进合集的 MOD（Ctrl 多选），再建合集");
            return;
        }
        let members: Vec<String> = idxs.iter().map(|&i| self.mods[i].key.clone()).collect();
        if members.iter().any(|m| self.group_of_key(m).is_some()) {
            self.toast_info("选中的里有已在合集中的文件：合集不能再套合集，先从原来的合集里移出来");
            return;
        }
        self.prompt = Some(PromptBox {
            title: format!("新建合集 · {} 个文件", members.len()),
            message: String::new(),
            label: "合集名".to_owned(),
            placeholder: "例如：死亡中心（3 部分）".to_owned(),
            input: rune::TextEdit::new(""),
            confirm_text: "创建".to_owned(),
            allow_empty: false,
            action: PromptAct::NewGroup { members },
        });
    }

    fn open_rename_group_prompt(&mut self, id: &str) {
        let Some(g) = self.groups.iter().find(|g| g.id == id) else {
            return;
        };
        self.prompt = Some(PromptBox {
            title: "重命名合集".to_owned(),
            message: String::new(),
            label: String::new(),
            placeholder: String::new(),
            input: rune::TextEdit::new(&g.name),
            confirm_text: "保存".to_owned(),
            allow_empty: false,
            action: PromptAct::RenameGroup { id: id.to_owned() },
        });
    }

    /// 解散合集：只删记录，不动文件（对应原版 `deleteGroup`）
    fn delete_group(&mut self, id: &str) {
        let Some(pos) = self.groups.iter().position(|g| g.id == id) else {
            return;
        };
        let name = self.groups[pos].name.clone();
        let n = self.groups[pos].members.len();
        let root = self.active_lib_root();
        match groups::remove(&root, id) {
            Ok(()) => {
                self.groups.remove(pos);
                self.expanded_groups.retain(|x| x != id);
                self.recompute();
                self.toast(format!("已解散合集「{name}」，{n} 个文件恢复为独立 MOD"));
            }
            Err(e) => self.toast_err(format!("解散合集失败：{e}")),
        }
    }

    fn toggle_group_expand(&mut self, id: &str) {
        if let Some(pos) = self.expanded_groups.iter().position(|x| x == id) {
            self.expanded_groups.remove(pos);
        } else {
            self.expanded_groups.push(id.to_owned());
        }
        self.recompute();
    }

    /// 勾选 / 取消勾选合集里的全部成员
    fn toggle_group_picked(&mut self, gi: usize) {
        let Some(g) = self.groups.get(gi) else { return };
        let keys: Vec<String> = g
            .members
            .iter()
            .filter_map(|mk| {
                let k = mk.replace('\\', "/").to_ascii_lowercase();
                self.mods
                    .iter()
                    .find(|m| m.key.replace('\\', "/").to_ascii_lowercase() == k)
                    .map(|m| m.key.clone())
            })
            .collect();
        if keys.is_empty() {
            return;
        }
        let all = keys.iter().all(|k| self.picked.contains(k));
        if all {
            self.picked.retain(|p| !keys.contains(p));
        } else {
            for k in keys {
                if !self.picked.contains(&k) {
                    self.picked.push(k);
                }
            }
        }
    }

    /// 加载顺序编辑：把整个合集（连同成员）上移 / 下移一块
    fn move_group(&mut self, gi: usize, delta: i32) {
        if !self.order_editing {
            return;
        }
        if !self.query.text.trim().is_empty() || self.filter != 0 {
            self.toast_info("搜索或筛选时不能调整顺序，清掉筛选再试");
            return;
        }
        if gi >= self.groups.len() {
            return;
        }
        fn norm(s: &str) -> String {
            s.replace('\\', "/").to_ascii_lowercase()
        }
        let member_keys: Vec<String> = self.groups[gi].members.iter().map(|m| norm(m)).collect();
        let positions: Vec<usize> = self
            .mods
            .iter()
            .enumerate()
            .filter(|(_, m)| member_keys.contains(&norm(&m.key)))
            .map(|(i, _)| i)
            .collect();
        if positions.is_empty() {
            return;
        }
        let first = positions[0];
        let last = *positions.last().unwrap();
        let group_of_mod = |s: &Self, key: &str| -> Option<usize> {
            let k = norm(key);
            s.groups
                .iter()
                .position(|gg| gg.members.iter().any(|mk| norm(mk) == k))
        };
        let insert_at: usize;
        if delta < 0 {
            if first == 0 {
                return;
            }
            let mut start = first - 1;
            if let Some(other) = group_of_mod(self, &self.mods[start].key) {
                while start > 0 && group_of_mod(self, &self.mods[start - 1].key) == Some(other) {
                    start -= 1;
                }
            }
            insert_at = start;
        } else {
            if last + 1 >= self.mods.len() {
                return;
            }
            let mut end = last + 1;
            if let Some(other) = group_of_mod(self, &self.mods[end].key) {
                while end + 1 < self.mods.len()
                    && group_of_mod(self, &self.mods[end + 1].key) == Some(other)
                {
                    end += 1;
                }
            }
            insert_at = end + 1 - positions.len();
        }
        let mut extracted: Vec<ModItem> = Vec::with_capacity(positions.len());
        let mut rest: Vec<ModItem> = Vec::with_capacity(self.mods.len());
        let mut pos_iter = positions.iter().peekable();
        for (i, m) in self.mods.drain(..).enumerate() {
            if pos_iter.peek() == Some(&&i) {
                pos_iter.next();
                extracted.push(m);
            } else {
                rest.push(m);
            }
        }
        let at = insert_at.min(rest.len());
        rest.splice(at..at, extracted);
        self.mods = rest;
        self.selected = None;
        self.recompute();
        let root = self.active_lib_root();
        let keys: Vec<String> = self.mods.iter().map(|m| m.key.clone()).collect();
        if let Err(e) = data::save_order(&root, &keys) {
            self.toast_err(format!("保存加载顺序失败：{e}"));
        }
    }

    /// 合集整体启用 / 禁用（写回 state.json）
    fn set_group_enabled(&mut self, gi: usize, on: bool) {
        let Some(g) = self.groups.get(gi) else { return };
        let keys: Vec<String> = g
            .members
            .iter()
            .map(|m| m.replace('\\', "/").to_ascii_lowercase())
            .collect();
        let idxs: Vec<usize> = self
            .mods
            .iter()
            .enumerate()
            .filter(|(_, m)| keys.contains(&m.key.to_ascii_lowercase()))
            .map(|(i, _)| i)
            .collect();
        if idxs.is_empty() {
            return;
        }
        let mut updates: Vec<(String, bool)> = Vec::new();
        for &i in &idxs {
            let Some(m) = self.mods.get_mut(i) else {
                continue;
            };
            let key = m.key.clone();
            if m.enabled != on {
                m.enabled = on;
                updates.push((key.clone(), on));
            }
            if on {
                self.enabled.insert(key);
            } else {
                self.enabled.remove(&key);
            }
        }
        if !updates.is_empty() {
            let root = self.active_lib_root();
            if let Err(e) = data::update_enabled_state(&root, &updates) {
                self.toast_err(format!("保存启用状态失败：{e}"));
            } else {
                self.toast(format!(
                    "已{}合集里的 {} 个 MOD",
                    if on { "启用" } else { "禁用" },
                    updates.len()
                ));
                self.sync_game_addons();
            }
        }
        self.recompute();
    }
}

/// 人类可读的字节数（设置页导出提示、迁移完成提示用）
fn human_size(n: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = 1024.0 * 1024.0;
    const GB: f64 = 1024.0 * 1024.0 * 1024.0;
    if n as f64 >= GB {
        format!("{:.2} GB", n as f64 / GB)
    } else if n as f64 >= MB {
        format!("{:.1} MB", n as f64 / MB)
    } else if n as f64 >= KB {
        format!("{:.1} KB", n as f64 / KB)
    } else {
        format!("{n} B")
    }
}

fn init() -> App {
    netstat::init(&data::config_dir());
    let mut settings = load_settings();
    // 设置里存的路径可能是旧版写入的小写盘符/目录名：按磁盘真实大小写还原，
    // 与主线后端返回的 location 保持一致（主界面各处的「当前路径 / addons 目录」都一样）
    if let Some(dir) = settings.game_dir.clone() {
        if let Some(loc) = data::validate_game_dir(Path::new(&dir)) {
            if loc.game_dir != dir {
                settings.game_dir = Some(loc.game_dir.clone());
            }
            for lib in settings.libraries.iter_mut() {
                if lib.kind == "game" {
                    lib.path = loc.addons_dir.clone();
                    lib.game_dir = Some(loc.game_dir.clone());
                }
            }
        }
    }
    let settings_raw = data::load_settings_raw();
    // 启动落点（settings.startView）：不播过渡直接停在配置的那一页
    let start_target = settings.start_view.as_deref().and_then(start_view_target);
    let init_nav = start_target.map(|(n, _)| n).unwrap_or(0);
    let init_tool_tab = start_target.and_then(|(_, t)| t).unwrap_or(3);
    let lib_root = settings
        .active_library()
        .map(|l| PathBuf::from(&l.path))
        .unwrap_or_else(|| PathBuf::from(MOD_ROOT));
    // 没有任何自建库时不读 MOD_ROOT（那是早先的默认目录，会把旧数据当成当前库显示）
    let has_lib = settings.active_library().is_some();
    let (mut mods, mut enabled) = if has_lib {
        data::load_data(&lib_root)
    } else {
        (Vec::new(), std::collections::HashSet::new())
    };
    if let Some(dir) = settings.game_dir() {
        let pairs: Vec<(String, u64)> = mods.iter().map(|m| (m.key.clone(), m.size)).collect();
        if let Some(inst) = game::installed_keys(&lib_root, &dir, &pairs) {
            for m in mods.iter_mut() {
                m.enabled = inst.contains(&m.key);
            }
            enabled = inst;
        }
    }
    let groups = if has_lib { groups::load(&lib_root) } else { Vec::new() };
    let set_key_input = rune::TextEdit::new(settings.steam_api_key.as_deref().unwrap_or(""));
    let set_proxy_input = rune::TextEdit::new(settings.proxy.as_deref().unwrap_or(""));
    let proxy_tab_http = settings.proxy_mode.as_deref() == Some("http");
    let set_update_url =
        rune::TextEdit::new(&crate::diag::editable_update_url(&settings));
    let set_gamedir_input = rune::TextEdit::new("");
    let set_args_input = rune::TextEdit::new(settings.launch_options.as_deref().unwrap_or(""));
    let set_ipopt = settings
        .ip_optimize
        .unwrap_or_else(|| settings.download_cdn_optimize.unwrap_or(false));
    let set_bulk = settings.bulk_confirm_threshold.unwrap_or(20);
    let set_page_size = settings.server_page_size.unwrap_or(200);
    let set_accel = settings.steam_accel.unwrap_or(false);
    let set_strategy = if settings.download_strategy.as_deref() == Some("segmented") {
        1
    } else {
        0
    };
    let set_block_mb = settings.download_block_mb.unwrap_or(8) as u32;
    let set_proxy_user = rune::TextEdit::new(settings.proxy_username.as_deref().unwrap_or(""));
    let set_proxy_pass = rune::TextEdit::new(settings.proxy_password.as_deref().unwrap_or(""));
    let set_cdn_ip = rune::TextEdit::new(settings.download_cdn_ip.as_deref().unwrap_or(""));
    let settings_snapshot =
        serde_json::to_value(&settings).unwrap_or_else(|_| serde_json::json!({}));
    let srv_region = [
        "asia", "eu", "us-east", "us-west", "sa", "au", "me", "af", "all",
    ]
    .iter()
    .position(|k| Some(*k) == settings.server_region.as_deref())
    .unwrap_or(0);
    let fav_list = favorites::list();
    let verify_steps_init = {
        let mut st = [true; 5];
        if let Some(saved) = &settings.verify_steps {
            let keys = ["workshop", "version", "cover", "paths", "sha1"];
            for (i, k) in keys.iter().enumerate() {
                st[i] = saved.iter().any(|x| x == k);
            }
        }
        st
    };
    // ---- 外观：从 settings.json 还原到界面状态 ----
    let set_dark = settings.theme.as_deref() == Some("dark");
    let mut set_accent_custom = Accent::default_custom();
    if let Some(cc) = &settings.accent_custom {
        if let Some(a) = cc.a.as_deref().and_then(hex) {
            set_accent_custom[0] = a;
        }
        if let Some(b) = cc.b.as_deref().and_then(hex) {
            set_accent_custom[1] = b;
        }
    }
    let set_accent = if settings.accent.as_deref() == Some("custom") {
        Accent::ALL.len()
    } else {
        settings
            .accent
            .as_deref()
            .and_then(Accent::from_key)
            .map(|a| Accent::ALL.iter().position(|x| *x == a).unwrap_or(1))
            .unwrap_or(1)
    };
    let set_zoom = theme::parse_zoom(settings.font_scale.as_deref());
    let font_cfg = settings.font.clone().unwrap_or_default();
    let font_kind = match font_cfg.kind.as_deref() {
        Some("system") if font_cfg.family.as_deref().is_some_and(|s| !s.trim().is_empty()) => 1,
        Some("custom") if font_cfg.file.as_deref().is_some_and(|s| !s.trim().is_empty()) => 2,
        _ => 0,
    };
    let font_family = font_cfg.family.unwrap_or_default();
    let font_file = font_cfg.file.unwrap_or_default();
    let font_label = font_cfg.label.unwrap_or_default();
    let set_view_mode = match settings.view_mode.as_deref() {
        Some("grid") => 1,
        Some("thumb") => 2,
        _ => 0,
    };
    let set_motion = settings
        .page_motion
        .as_deref()
        .and_then(MotionEffect::from_key)
        .map(|m| MotionEffect::ALL.iter().position(|x| *x == m).unwrap_or(2))
        .unwrap_or(2);
    let set_motion_ms = settings.page_motion_ms.unwrap_or(260).clamp(100, 600);
    let set_ease = settings
        .page_motion_ease
        .as_deref()
        .and_then(MotionEase::from_key)
        .map(|e| MotionEase::ALL.iter().position(|x| *x == e).unwrap_or(0))
        .unwrap_or(0);
    let fit_cfg = settings.cover_fit.clone().unwrap_or_default();
    let fit_bit = |v: Option<&str>, default: usize| match v {
        Some("cover") => 0,
        Some("contain") => 1,
        _ => default,
    };
    let set_fit = [
        fit_bit(fit_cfg.workshop.as_deref(), 0),
        fit_bit(fit_cfg.card.as_deref(), 1),
        fit_bit(fit_cfg.row.as_deref(), 0),
        fit_bit(fit_cfg.detail.as_deref(), 0),
    ];
    let appearance = Appearance {
        dark: set_dark,
        accent: if set_accent >= Accent::ALL.len() {
            Accent::Custom
        } else {
            Accent::ALL[set_accent]
        },
        accent_custom: set_accent_custom,
        zoom: set_zoom,
        motion: MotionEffect::ALL[set_motion.min(MotionEffect::ALL.len() - 1)],
        motion_ms: set_motion_ms,
        ease: MotionEase::ALL[set_ease.min(MotionEase::ALL.len() - 1)],
        fit: set_fit,
        view_mode: set_view_mode,
    };
    let init_favs = settings.favorite_servers.clone();
    let init_filters = settings.server_filters.clone().unwrap_or_default();
    let mut app = App {
        kit: build_kit(&appearance),
        mods,
        enabled,
        shown: Vec::new(),
        groups,
        expanded_groups: Vec::new(),
        counts: [0; 5],
        filter_labels: Vec::new(),
        query: rune::TextEdit::new(""),
        filter: 0,
        sort: 0,
        view: view_for_mode(set_view_mode),
        selected: None,
        order_editing: false,
        picked: Vec::new(),
        tag_sel: Vec::new(),
        tag_open: false,
        tag_kw: rune::TextEdit::new(""),
        tag_rect: [0.0; 4],
        tag_collapsed: HashSet::new(),
        tag_expanded: HashSet::new(),
        audit_running: false,
        audit_slot: Arc::new(Mutex::new(None)),
        audit_dialog: None,
        audit_checked: 0,
        update_dialog: None,
        update_running: false,
        update_slot: Arc::new(Mutex::new(None)),
        upd_fetching: None,
        upd_slot: Arc::new(Mutex::new(None)),
        lists_dialog: None,
        list_share_id: None,
        list_share_code: String::new(),
        list_share_qr: None,
        list_import_open: false,
        list_import_text: rune::TextEdit::new(""),
        list_import_error: None,
        list_coll_open: false,
        list_coll_input: rune::TextEdit::new(""),
        list_coll_loading: false,
        list_coll_slot: Arc::new(Mutex::new(None)),
        apply_dialog_open: false,
        apply_running: false,
        apply_cancel: Arc::new(AtomicBool::new(false)),
        apply_progress: Arc::new(Mutex::new(game::ApplyProgress::default())),
        detail_lightbox: false,
        detail_qc_open: false,
        qc_ui: views::qc_dialog::QcUi::default(),
        qc_weapon_report: None,
        qc_weapon_key: String::new(),
        qc_weapon_sel: 0,
        qc_diff: None,
        diff_win_open: false,
        diff_win_title: String::new(),
        diff_seen_rev: 0,
        diff_scroll_pending: None,
        audition: audition::Audition::new(),
        qc_fire_pick: String::new(),
        qc_shots: rune::TextEdit::new("5"),
        wr_fire_pick: String::new(),
        wr_shots: rune::TextEdit::new("5"),
        wr_catalog: None,
        wr_detail: None,
        wr_sel: String::new(),
        wr_cat: "all".to_owned(),
        wr_query: rune::TextEdit::new(""),
        wr_err: String::new(),
        wr_loaded: false,
        detail_addon_view: 2,
        detail_field_view: 0,
        detail_unpack: None,
        detail_map_modes: HashMap::new(),
        detail_checking: None,
        verify_hud_dismissed: false,
        detail_check_slot: Arc::new(Mutex::new(None)),
        store: Arc::new(Mutex::new(Store {
            cache: None,
            thumbs: HashMap::new(),
        })),
        nav: init_nav,
        nav_thumb_off: Live::new([0.0, 0.0]),
        nav_thumb_w: Live::new(0.0),
        nav_thumb_fill: Live::new(Color::TRANSPARENT),
        nav_thumb_shadow: Live::new(Color::TRANSPARENT),
        nav_anchor_x: None,
        nav_items_rect: [[0.0; 4]; 5],
        nav_thumb_ready: false,
        egress_thumb_off: Live::new([0.0, 0.0]),
        egress_thumb_w: Live::new(0.0),
        egress_anchor_x: None,
        egress_items_rect: [[0.0; 4]; 4],
        egress_thumb_ready: false,
        settings,
        settings_raw,
        settings_snapshot,
        settings_check_at: Instant::now(),
        toast: None,
        confirm: None,
        prompt: None,
        menu: None,
        win_w: 1320.0,
        win_h: 860.0,
        hover_row: None,
        sort_rect: [0.0; 4],
        scanning: false,
        auto_scan_done: false,
        scan_quiet: false,
        scan_elapsed_ms: None,
        scan_slot: Arc::new(Mutex::new(None)),
        dlg_rename: None,
        dlg_new_lib: None,
        steam: data::steam_status(),
        steam_friends: Vec::new(),
        steam_friends_error: None,
        steam_friends_slot: Arc::new(Mutex::new(None)),
        friend_servers: friend_servers::FriendServers::default(),
        friend_pop_id: None,
        friend_pop_rect: [0.0; 4],
        friends_poll_at: Instant::now(),
        perf: PerfView::default(),
        perf_hover: false,
        perf_hide_at: None,
        win_restored: false,
        tray_menu_hover: None,
        tray_menu_opened_at: 0,
        tray_menu_creating: false,
        boot_at: Instant::now(),
        xbtn_back: false,
        xbtn_fwd: false,
        ws_tab: 1,
        ws_input: rune::TextEdit::new(""),
        ws_busy: false,
        ws_error: None,
        ws_item: None,
        ws_slot: Arc::new(Mutex::new(None)),
        ws_with_deps: true,
        favorites: fav_list,
        favorites_count: 0,
        ws_browse_page: 1,
        ws_browse_total: 0,
        ws_browse_items: Vec::new(),
        ws_browse_busy: false,
        ws_browse_error: None,
        ws_browse_slot: Arc::new(Mutex::new(None)),
        ws_browse_sort: 0,
        ws_browse_type: 0,
        ws_browse_kw: rune::TextEdit::new(""),
        ws_browse_applied: String::new(),
        ws_browse_tags: Vec::new(),
        ws_browse_excl: Vec::new(),
        ws_browse_match_all: false,
        ws_browse_recent: false,
        ws_dd_rect: [0.0; 4],
        ws_browse_loaded: false,
        ws_browse_previews: Arc::new(Mutex::new(HashMap::new())),
        ws_auto_dl: false,
        ws_hist: Vec::new(),
        ws_hist_idx: -1,
        ws_hist_open: false,
        ws_hist_rect: [0.0; 4],
        ws_shot_imgs: HashMap::new(),
        ws_shot_busy: HashSet::new(),
        ws_shot_rx: Arc::new(Mutex::new(Vec::new())),
        dl_thumb_busy: HashSet::new(),
        dl_thumb_rx: Arc::new(Mutex::new(Vec::new())),
        ws_light: None,
        ws_shots_collapsed: false,
        fav_open: false,
        fav_kw: rune::TextEdit::new(""),
        fav_previews: Arc::new(Mutex::new(HashMap::new())),
        fav_fetched: HashSet::new(),
        dlq: dlq::Queue::new(),
        dl_recorded: HashMap::new(),
        notify_seen: HashMap::new(),
        dl_last_dirty: None,
        dl_was_running: false,
        dl_items_open: Vec::new(),
        downloads: data::load_downloads(),
        ws_pick: Vec::new(),
        tool_tab: init_tool_tab,
        sid_input: rune::TextEdit::new(""),
        xh: views::toolbox::Crosshair::default(),
        xh_r: rune::TextEdit::new("138"),
        xh_g: rune::TextEdit::new("182"),
        xh_b: rune::TextEdit::new("220"),
        xh_bg: 0,
        set_sec: 0,
        set_jump: None,
        set_dark,
        set_accent,
        set_accent_custom,
        set_accent_pick: None,
        set_mode_unlock: false,
        set_proxy_tab_http: proxy_tab_http,
        set_show_proxy_pass: false,
        set_sec_ys: [-1.0; 18],
        set_sec_hs: [0.0; 18],
        set_jump_off: -1.0,
        set_sec_stack_y: 0.0,
        set_scroll_off: 0.0,
        set_url_edited: false,
        set_zoom,
        zoom_dragging: false,
        font_kind,
        font_family,
        font_file,
        font_label,
        font_apply_pending: font_kind != 0,
        font_faces: HashMap::new(),
        font_rows: Vec::new(),
        font_rows_stale: true,
        font_system_loaded: false,
        font_system_loading: false,
        font_load_error: None,
        font_system_slot: Arc::new(Mutex::new(None)),
        font_preview_pending: true,
        set_font_search: rune::TextEdit::new(""),
        set_motion,
        set_motion_ms,
        set_ease,
        set_view_mode,
        set_fit,
        applied: appearance,
        page_dir: 1.0,
        last_nav: 0,
        page_anim_armed: false,
        motion_preview: 0,
        set_accel,
        set_ipopt,
        set_net_range: 0,
        set_page_size,
        set_bulk,
        set_strategy,
        set_block_mb,
        set_key_input,
        set_show_key: false,
        set_proxy_input,
        set_proxy_user,
        set_proxy_pass,
        set_update_url,
        set_gamedir_input,
        set_args_input,
        set_cdn_ip,
        set_start_open: false,
        set_start_rect: [0.0; 4],
        key_verifying: false,
        key_result: None,
        key_slot: Arc::new(Mutex::new(None)),
        saving_proxy: false,
        saving_proxy_auth: false,
        saving_accel: false,
        saving_ipopt: false,
        saving_deeplink: false,
        detecting_game: false,
        saving_gamedir: false,
        net_busy: false,
        net_report: None,
        net_error: None,
        net_slot: Arc::new(Mutex::new(None)),
        app_update_busy: false,
        app_update_silent: false,
        app_update_result: None,
        app_update_slot: Arc::new(Mutex::new(None)),
        update_lines: Vec::new(),
        update_lines_busy: false,
        update_lines_slot: Arc::new(Mutex::new(None)),
        cdn_busy: false,
        cdn_cache: cdn::load_cache(),
        cdn_error: None,
        cdn_slot: Arc::new(Mutex::new(None)),
        cdn_cancel: Arc::new(AtomicBool::new(false)),
        cdn_progress: Arc::new(Mutex::new(cdn::CdnProgress::default())),
        cdn_cancelling: false,
        cdn_message: String::new(),
        meta_busy: false,
        meta_report: None,
        meta_slot: Arc::new(Mutex::new(None)),
        deeplink_status: diag::protocol_status(),
        deeplink_inbox: Arc::new(Mutex::new(Vec::new())),
        deeplink_collection_slot: Arc::new(Mutex::new(None)),
        dlg_subs: None,
        subs_slot: Arc::new(Mutex::new(None)),
        sub_op_slot: Arc::new(Mutex::new(None)),
        drop_dragging: false,
        drop_candidates: None,
        drop_mode: 0,
        drop_busy: false,
        drop_errors: Vec::new(),
        drop_slot: Arc::new(Mutex::new(None)),
        accel_running: false,
        accel_port: 0,
        accel_error: None,
        accel_domains_open: false,
        accel_requests: 0,
        accel_failures: 0,
        accel_fingerprint: None,
        accel_stat_at: Instant::now(),
        net_cost: netstat::net_cost(),
        net_snapshot: Some(netstat::snapshot()),
        last_verify: None,
        last_verify_canceled: false,
        audit_progress: Arc::new(Mutex::new(audit::AuditProgress::default())),
        audit_cancel: Arc::new(AtomicBool::new(false)),
        verify_cancelling: false,
        verify_steps: verify_steps_init,
        dlg_verify_steps: false,
        dlg_bundle: None,
        dlg_migrate: None,
        dlg_browse: None,
        dlg_request_mode: None,
        rm_slot: Arc::new(Mutex::new(None)),
        migrate_busy: false,
        migrate_slot: Arc::new(Mutex::new(None)),
        args_dirty: false,
        args_save_at: None,
        args_saving: false,
        launching: false,
        syncing_steam: false,
        recording_shortcut: false,
        record_hint: String::new(),
        lib_rename_id: None,
        lib_rename_input: rune::TextEdit::new(""),
        reset_busy: false,
        update_info_open: false,
        update_banner: None,
        app_dl_busy: false,
        app_dl_progress: Arc::new(Mutex::new(app_update::Progress::default())),
        app_dl_cancel: Arc::new(AtomicBool::new(false)),
        app_dl_slot: Arc::new(Mutex::new(None)),
        vpk_input: rune::TextEdit::new(""),
        vpk_filter: rune::TextEdit::new(""),
        vpk: None,
        vpk_error: None,
        vpk_preview: None,
        vpk_msg: None,
        vtf_input: rune::TextEdit::new(""),
        vtf: None,
        vtf_error: None,
        char_catalog: None,
        char_error: None,
        char_sel: None,
        char_tab: 0,
        char_ext: String::new(),
        char_kw: rune::TextEdit::new(""),
        char_page: 0,
        char_pick: None,
        vn: None,
        vn_error: None,
        vn_kw: rune::TextEdit::new(""),
        vn_overlap: 0,
        vn_kind: 0,
        vn_order: 0,
        vn_page: 0,
        sc_dir: rune::TextEdit::new(""),
        sc_view: 0,
        sc_error: None,
        sc_result: None,
        sc_overview: None,
        sc_overview_error: None,
        sc_analysis: None,
        sc_analyze_error: None,
        sc_keyword: rune::TextEdit::new(""),
        sc_filter: 0,
        sc_page: 0,
        sc_sel: None,
        srv_region,
        srv_input: rune::TextEdit::new(""),
        srv_busy: false,
        srv_error: None,
        srv_list: Vec::new(),
        srv_slot: Arc::new(Mutex::new(None)),
        srv_tab: 0,
        srv_favs: init_favs,
        srv_block_open: false,
        srv_block_draft: Vec::new(),
        srv_block_values: Vec::new(),
        srv_detail_addr: None,
        srv_detail_loading: false,
        srv_detail_players: None,
        srv_detail_rules: None,
        srv_detail_slot: Arc::new(Mutex::new(None)),
        srv_f_map: 0,
        srv_f_map_name: init_filters.map,
        srv_f_players: match init_filters.players.as_str() {
            "empty" => 1, "has" => 2, "busy" => 3, "full" => 5, _ => 0,
        },
        srv_f_ping: match init_filters.ping.as_str() {
            "50" => 1, "100" => 2, "200" => 3, _ => 0,
        },
        srv_f_vac: match init_filters.vac.as_str() {
            "on" => 1, "off" => 2, _ => 0,
        },
        srv_sort: None,
        srv_sort_desc: false,
        srv_menu: None,
        srv_menu_rect: [[0.0; 4]; 5],
        srv_shown: 200,
        srv_sel: None,
        srv_one_busy: false,
        srv_one_slot: Arc::new(Mutex::new(None)),
        srv_one: None,
        srv_one_error: None,
        srv_players: None,
        sp_img: rune::TextEdit::new(""),
        sp_name: rune::TextEdit::new("my_spray"),
        sp_file: rune::TextEdit::new(""),
        sp_title: rune::TextEdit::new("我的喷漆"),
        sp_author: rune::TextEdit::new(""),
        sp_out: rune::TextEdit::new(""),
        sp_mode: 0,
        sp_size: 1,
        sp_fmt: 0,
        sp_ver: 1,
        sp_fit: 0,
        sp_mips: true,
        sp_trans: true,
        sp_ignorez: false,
        sp_vmt: true,
        sp_cover: true,
        sp_shader: 0,
        sp_detail: 0,
        sp_src: None,
        sp_error: None,
        sp_result: None,
        sp_vmt_text: None,
        sp_animated: false,
        sp_extract_mode: 0,
        sp_max_frames: rune::TextEdit::new("16"),
        sp_fps: rune::TextEdit::new("10"),
        sp_manual_start: rune::TextEdit::new("0"),
        sp_manual_count: rune::TextEdit::new("16"),
        sp_manual_step: rune::TextEdit::new("1"),
        sp_frames: Vec::new(),
        sp_frame_keep: Vec::new(),
        sp_frame_picker: false,
        sp_source_frames: 0,
        sp_source_fps: 0,
        sp_extract_busy: false,
        sp_extract_slot: Arc::new(Mutex::new(None)),
        sp_extract_sig: String::new(),
        sp_fps_dirty: false,
        dbg_filter: 0,
        dbg_kw: rune::TextEdit::new(""),
        dbg_paused: false,
        dbg_follow: true,
        dbg_caches_open: false,
        dbg_authors_open: false,
        dbg_authors_clear_armed: false,
        dbg_authors_note: String::new(),
        dbg_caches_note: String::new(),
        dbg_hint: String::new(),
        dbg_copied_seq: None,
        dbg_copied_at: 0,
        dbg_exported: None,
        debug_win_open: false,
        dbg_close_requested: false,
        debug_mode_applied: false,
        debug_shortcut_at: None,
    };
    app.favorites_count = app.favorites.len();
    // 首页 Steam 卡片：启动即后台拉取好友动态，之后每分钟刷新一次（对齐主线 SteamPanel）
    app.start_steam_friends_load();
    // 启动落点落在工具箱子页签时：进页签并触发该页签的首次加载
    if std::env::var("SR_TOOL_TAB").is_err() {
        if let Some((_, Some(tab))) = start_target {
            app.enter_tool_tab(tab);
        }
    }
    // ==== TEMP DEBUG HOOK (remove) ====
    if let Ok(v) = std::env::var("SR_VIEW") {
        app.nav = match v.as_str() { "home"=>0,"library"=>1,"workshop"=>2,"downloads"=>3,"toolbox"=>4,"settings"=>5,_=>0 };
    }
    if let Ok(v) = std::env::var("SR_LIBVIEW") { app.view = v.parse().unwrap_or(0); }
    if let Ok(v) = std::env::var("SR_SORT") { app.sort = v.parse().unwrap_or(0); }
    if let Ok(v) = std::env::var("SR_FILTER") { app.filter = v.parse().unwrap_or(0); }
    if let Ok(v) = std::env::var("SR_WS_TAB") { app.ws_tab = v.parse().unwrap_or(0); }
    if let Ok(v) = std::env::var("SR_TOOL_TAB") { app.enter_tool_tab(v.parse().unwrap_or(0)); }
    if let Ok(v) = std::env::var("SR_SC_VIEW") { app.sc_view = v.parse().unwrap_or(0); }
    if let Ok(v) = std::env::var("SR_SC_DIR") { app.sc_dir = rune::TextEdit::new(&v); app.sc_view = 1; app.sc_analyze(); }
    if let Ok(v) = std::env::var("SR_QUERY") { app.query = rune::TextEdit::new(&v); }
    if let Ok(v) = std::env::var("SR_ORDER") { if v == "1" { app.order_editing = true; app.view = 1; app.sort = 4; } }
    if let Ok(v) = std::env::var("SR_VPK") { app.open_vpk_path(&v); if let Ok(e) = std::env::var("SR_VPK_ENTRY") { crate::views::toolbox::preview_vpk_entry(&mut app, &e); } }
    if let Ok(v) = std::env::var("SR_DETAIL") { app.selected = v.parse().ok(); }
    if std::env::var("SR_LIGHTBOX").is_ok() { app.detail_lightbox = true; }
    if let Ok(v) = std::env::var("SR_PICK") { for i in v.split(',').filter_map(|x| x.parse::<usize>().ok()) { if let Some(m) = app.mods.get(i) { app.picked.push(m.key.clone()); } } }
    if let Ok(v) = std::env::var("SR_TEST_GAME") {
        let base = PathBuf::from(&v);
        let _ = std::fs::remove_dir_all(&base);
        let _ = std::fs::create_dir_all(base.join("lib/a"));
        let _ = std::fs::create_dir_all(base.join("game/left4dead2/addons"));
        let _ = std::fs::write(base.join("lib/a/a.vpk"), b"hello");
        let _ = std::fs::write(base.join("game/left4dead2/addonlist.txt"), "\"AddonList\"\n{\n\t\"old.vpk\"\t\t\"1\"\n}\n");
        let mods = vec![("a/a.vpk".to_string(), 5u64, true)];
        let r1 = game::sync_game(&base.join("game"), &base.join("lib"), &mods);
        let gs = base.join("game").to_string_lossy().to_string();
        let inst = game::installed_keys(&base.join("lib"), &gs, &[("a/a.vpk".to_string(), 5)]);
        let al = std::fs::read_to_string(base.join("game/left4dead2/addonlist.txt")).unwrap_or_default();
        let mods2 = vec![("a/a.vpk".to_string(), 5u64, false)];
        let r2 = game::sync_game(&base.join("game"), &base.join("lib"), &mods2);
        let exists = base.join("game/left4dead2/addons/a.vpk").exists();
        let al2 = std::fs::read_to_string(base.join("game/left4dead2/addonlist.txt")).unwrap_or_default();
        let _ = std::fs::write(base.join("result.txt"), format!("r1={r1:?} inst={inst:?} al={al:?} r2={r2:?} exists_after={exists} al2={al2:?}"));
    }
    if let Ok(v) = std::env::var("SR_SCROLL") {
        if let Ok(mut g) = DBG_SCROLL.get_or_init(|| Mutex::new(None)).lock() { *g = Some(v); }
        DBG_FRAMES.store(70, Ordering::Relaxed);
    }
    // 临时验收钩子：SR_APPEARANCE=dark,wuli,ocean,lg,grid（不写回设置）
    if let Ok(v) = std::env::var("SR_APPEARANCE") {
        for part in v.split(',').map(str::trim).filter(|x| !x.is_empty()) {
            match part {
                "dark" => app.set_dark = true,
                "light" => app.set_dark = false,
                "wuli" => {}
                // 留白皮肤已下线，这里把 liubai 当配色选（等价于「留白」配色）
                "liubai" => app.set_accent = 0,
                "sm" => app.set_zoom = 0.9,
                "md" => app.set_zoom = 1.0,
                "lg" => app.set_zoom = 1.12,
                "xl" => app.set_zoom = 1.25,
                "grid" => app.set_view_mode = 1,
                "list" => app.set_view_mode = 0,
                "thumb" => app.set_view_mode = 2,
                _ => {
                    if let Some(a) = Accent::from_key(part) {
                        app.set_accent = Accent::ALL.iter().position(|x| *x == a).unwrap_or(0);
                    } else if let Some(m) = MotionEffect::from_key(part) {
                        app.set_motion = MotionEffect::ALL.iter().position(|x| *x == m).unwrap_or(2);
                    } else if let Some(e) = MotionEase::from_key(part) {
                        app.set_ease = MotionEase::ALL.iter().position(|x| *x == e).unwrap_or(0);
                    }
                }
            }
        }
        app.view = view_for_mode(app.set_view_mode);
        let a = app.appearance_now();
        app.kit = build_kit(&a);
        app.applied = a;
    }
    if let Ok(v) = std::env::var("SR_TAGS") {
        for part in v.split(',').map(str::trim).filter(|x| !x.is_empty()) {
            app.tag_sel.push(part.to_owned());
        }
        app.tag_open = true;
    }
    if std::env::var("SR_LISTS").is_ok() {
        app.open_lists_dialog();
    }
    if let Ok(v) = std::env::var("SR_AUDIT") {
        let kind = match v.as_str() {
            "qc" => Some(JobKind::Qc),
            "conflict" => Some(JobKind::Conflict),
            "verify" => Some(JobKind::Verify),
            _ => None,
        };
        if let Some(kind) = kind {
            app.start_audit(kind);
        }
    }
    if std::env::var("SR_UPDATE").is_ok() {
        app.start_update_check();
    }
    if let Ok(v) = std::env::var("SR_SETDLG") {
        match v.as_str() {
            "bundle" => app.open_bundle_dialog(0),
            "bundle-import" => app.open_bundle_dialog(1),
            "migrate" => {
                let mid = app
                    .settings
                    .libraries
                    .iter()
                    .find(|l| l.kind == "folder")
                    .or_else(|| app.settings.libraries.first())
                    .map(|l| l.id.clone())
                    .unwrap_or_default();
                app.open_migrate_dialog(&mid);
            }
            "browse" => app.open_browse_dialog(),
            _ => {}
        }
    }
    if let Ok(v) = std::env::var("SR_NETRANGE") {
        if let Ok(n) = v.parse::<usize>() {
            app.set_net_range = n;
        }
    }
    if std::env::var("SR_CLOSE").is_ok() {
        DBG_FRAMES.store(45, Ordering::Relaxed);
    }
    // ---- 首启引导：访问模式（RequestModeDialog）→ 无库时弹建库 ----
    if let Ok(v) = std::env::var("SR_REQUESTMODE") {
        app.open_request_mode_dialog();
        if v == "api" {
            app.rm_choose(1);
        } else if v == "submit" {
            app.submit_request_mode();
        }
    } else if std::env::var("SR_NO_GUIDE").is_err() {
        let need_mode = first_run_needed(&app.settings);
        if need_mode {
            app.open_request_mode_dialog();
        } else {
            app.maybe_guide_library();
        }
    }
    app.last_nav = app.nav;
    app.recompute();
    app
}

/// `settings.startView` → (导航下标, 工具箱子页签)。`settings` 与未知值忽略（落回首页）。
pub fn start_view_target(want: &str) -> Option<(usize, Option<usize>)> {
    const TOOL_TABS: [&str; 9] = [
        "spray", "vpk", "vtf", "crosshair", "steamid", "servers", "vanilla", "characters",
        "soundcache",
    ];
    match want {
        "home" => Some((0, None)),
        "library" => Some((1, None)),
        "workshop" => Some((2, None)),
        "downloads" => Some((3, None)),
        _ => {
            let sub = want.strip_prefix("toolbox:")?;
            let tab = TOOL_TABS.iter().position(|t| *t == sub)?;
            Some((4, Some(tab)))
        }
    }
}

/// 是否需要弹首启访问模式选择：`firstRunDone` 明确为 false 或缺失且没有任何历史数据。
/// 老配置（已有库 / Key / 扫描记录 / 游戏目录）缺 `firstRunDone` 时视为已迁移，不打断老用户。
fn first_run_needed(settings: &data::SettingsFile) -> bool {
    match settings.first_run_done {
        Some(true) => false,
        Some(false) => true,
        None => {
            let has_history = !settings.libraries.is_empty()
                || settings
                    .steam_api_key
                    .as_deref()
                    .map(|k| !k.trim().is_empty())
                    .unwrap_or(false)
                || settings.last_scan_at.is_some()
                || settings.game_dir.is_some();
            !has_history
        }
    }
}

/// MOD 库的 `view`（0 大图 / 1 表格 / 2 缩略图）↔ 设置里的 `viewMode`（0 表格 / 1 大图 / 2 缩略图）
pub fn view_for_mode(mode: usize) -> usize {
    match mode {
        0 => 1,
        1 => 0,
        2 => 2,
        _ => 1,
    }
}

/// 设置里的 `viewMode` ← 库页当前 `view`
pub fn mode_for_view(view: usize) -> usize {
    match view {
        1 => 0,
        0 => 1,
        2 => 2,
        _ => 0,
    }
}

/// 调试窗口自己的 poll：处理设置页「关闭后台日志窗口」的请求。
fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn debug_poll(s: &mut App, _t: f64, tx: &mut Tx) -> bool {
    if s.dbg_close_requested {
        s.dbg_close_requested = false;
        tx.close_window();
    }
    let mut dirty = false;
    if let Some(_seq) = s.dbg_copied_seq {
        if debug_console::now_ms().saturating_sub(s.dbg_copied_at) >= 1200 {
            s.dbg_copied_seq = None;
            dirty = true;
        } else {
            tx.wake_after(std::time::Duration::from_millis(200));
        }
    }
    dirty
}

/// 调试窗口全局快捷键（默认 Ctrl+F12，可在设置页录制成别的组合）。
fn debug_shortcut_hit(combo: &str, ev: &rune::RawKeyEvent) -> bool {
    if !ev.pressed || ev.repeat {
        return false;
    }
    let parts: Vec<&str> = combo.split('+').map(str::trim).collect();
    let Some(want_key) = parts.last() else { return false };
    let has = |name: &str| {
        parts[..parts.len() - 1]
            .iter()
            .any(|p| p.eq_ignore_ascii_case(name))
    };
    let want_ctrl = has("Ctrl") || has("Cmd");
    let want_alt = has("Alt");
    let want_shift = has("Shift");
    let want_logo = has("Win");
    if (ev.mods.ctrl || ev.mods.cmd) != want_ctrl
        || ev.mods.alt != want_alt
        || ev.mods.shift != want_shift
        || ev.mods.logo != want_logo
    {
        return false;
    }
    let got = match &ev.logical_key {
        rune::LogicalKey::Named(n) => n.as_str(),
        rune::LogicalKey::Character(c) => c.as_str(),
        _ => return false,
    };
    got.eq_ignore_ascii_case(want_key) || got.eq_ignore_ascii_case(&want_key.to_uppercase())
}

static DBG_FRAMES: AtomicU32 = AtomicU32::new(0);
static DBG_SCROLL: OnceLock<Mutex<Option<String>>> = OnceLock::new();

fn setup(s: &mut App, waker: Waker) {
    app_update::set_waker(waker.clone());
    let cache = Arc::new(ImageCache::new(waker));
    if let Ok(mut st) = s.store.lock() {
        st.cache = Some(cache);
    }
    s.perf.gpu = perf::win_perf::GpuQuery::open();
}

/// 每帧开头调用：每 250ms 结算一次帧率窗口并采样 CPU / 内存 / GPU。
/// 通过 `tx.wake_after(Duration::ZERO)` 让窗口按显示器刷新节奏持续出帧（对应原版 rAF 计数），
/// 但只有读数真正更新时才返回 `true`，避免每帧重建整棵视图树造成掉帧。
fn poll(s: &mut App, _t: f64, tx: &mut Tx) -> bool {
    tx.wake_after(Duration::ZERO);
    let mut dirty = false;
    // 音效试听：刷新进度 / 播完自动归位
    if !s.audition.key.is_empty() {
        s.audition.tick();
    }
    if s.font_apply_pending {
        s.font_apply_pending = false;
        let sans = s.font_sans(tx);
        tx.set_font_families(sans, fonts::MONO_STACK);
    }
    if s.font_preview_pending && s.nav == 5 {
        s.font_preview_pending = false;
        s.register_font_previews(tx);
    }
    // 系统字体按需加载的结果回来后刷新列表（对齐主线 FontPicker.vue）
    if s.font_system_loading {
        if let Some(res) = s.font_system_slot.lock().ok().and_then(|mut g| g.take()) {
            s.font_system_loading = false;
            match res {
                Ok(()) => {
                    s.font_system_loaded = true;
                    s.font_load_error = None;
                }
                Err(e) => s.font_load_error = Some(e),
            }
            s.refresh_font_rows();
            dirty = true;
        } else {
            tx.wake_after(Duration::from_millis(80));
        }
    }
    // 系统字体枚举和已导入字体扫描都留到第一次真正看设置页时再做，别拖慢启动
    if s.font_rows_stale && s.nav == 5 {
        s.refresh_font_rows();
    }
    // 进入设置页时逐条探测一次更新线路（对齐主线 SettingsView.onMounted）
    if s.nav == 5 && s.update_lines.is_empty() && !s.update_lines_busy {
        s.start_update_lines_probe();
    }
    if !s.win_restored {
        s.win_restored = true;
        window_state::restore(tx, s.settings.window_state);
        debug_console::info(
            "app",
            format!("SafeRoom Rune PoC {} 启动", theme::VERSION),
        );
        if s.settings.debug_mode.unwrap_or(false) {
            s.debug_mode_applied = true;
            s.open_debug_window(tx);
        }
        // 启动后空闲时回收一次工作集（对齐主线 `memory::trim_after_startup`）
        #[cfg(windows)]
        std::thread::spawn(|| {
            for delay in [8u64, 35] {
                std::thread::sleep(Duration::from_secs(delay));
                let _ = perf::win_perf::trim_working_set();
            }
        });
    }
    // 首帧（含 GPU / 字体 / 库扫描初始化）彻底稳定后再建自绘托盘菜单小窗
    if !s.tray_menu_creating && s.boot_at.elapsed() >= Duration::from_secs(2) {
        s.tray_menu_creating = true;
        s.ensure_tray_menu(tx);
    }
    let df = DBG_FRAMES.load(Ordering::Relaxed);
    if df > 0 {
        DBG_FRAMES.store(df - 1, Ordering::Relaxed);
        // 等布局把卡片的绝对 y 填好再跳：只在某一帧试一次会和首屏布局竞态，
        // 偶发滚回顶部。成功后清掉标记，避免每帧重复跳。
        let gate = DBG_SCROLL.get_or_init(|| Mutex::new(None));
        let pending = gate.lock().ok().and_then(|g| g.clone());
        if let Some(k) = pending {
            let mut done = false;
            if let Some(n) = k.strip_prefix("set-sec-").and_then(|x| x.parse::<usize>().ok()) {
                if n < 18 && (n == 0 || s.set_sec_ys[n] >= 0.0) {
                    s.set_sec = n;
                    s.set_jump = Some(n);
                    let target = if n == 0 { 0.0 } else { (s.set_sec_ys[n] - 18.0).max(0.0) };
                    s.set_jump_off = target;
                    tx.scroll_to_y("settings-scroll", target);
                    done = true;
                }
            } else {
                tx.scroll_into_view(k);
                done = true;
            }
            if done {
                if let Ok(mut g) = gate.lock() {
                    *g = None;
                }
            }
        }
    }

    let now = Instant::now();
    if now >= s.accel_stat_at {
        s.accel_stat_at = now + Duration::from_millis(500);
        // Rune 的加速代理只是白名单转发，没有主线那套优选 IP 出口；
        // 开启加速时把用户已配的本机代理作为上游，否则 Steam Web API 直连会超时。
        let upstream = if s.settings.steam_accel == Some(true) {
            s.settings.proxy.clone()
        } else if s.settings.proxy_mode.as_deref() == Some("none") {
            None
        } else {
            s.settings.proxy.clone()
        };
        accel::set_upstream(upstream);
        if s.settings.steam_accel == Some(true) && !s.accel_running {
            if let Ok(st) = accel::start() {
                s.accel_running = st.running;
                s.accel_port = st.port;
                s.accel_error = st.error;
            }
        }
        if s.accel_running {
            let st = accel::status();
            if st.running {
                s.accel_requests = st.requests;
                s.accel_failures = st.failures;
                s.accel_port = st.port;
            } else {
                s.accel_running = false;
                s.accel_error = st.error;
            }
            dirty = true;
        }
    }
    if !s.auto_scan_done {
        s.auto_scan_done = true;
        if s.settings.active_library().is_some() {
            s.start_scan_auto();
            dirty = true;
        }
        // 主线 App.vue：autoCheckUpdate 默认开，启动时静默查一次程序更新
        if s.settings.auto_check_update != Some(false) {
            s.start_app_update_check_opts(true);
            dirty = true;
        }
    } else if !s.page_anim_armed {
        // 首帧之后才武装切页动画：启动落点那一页不播过渡（对齐原版）
        s.page_anim_armed = true;
    }
    // 浏览器扩展深链：`on_open_url` 收到的链接按到达顺序处理
    let urls = s
        .deeplink_inbox
        .lock()
        .ok()
        .map(|mut g| std::mem::take(&mut *g))
        .unwrap_or_default();
    if !urls.is_empty() {
        for u in urls {
            s.handle_deeplink(&u);
        }
        dirty = true;
    }
    if s.deeplink_collection_slot.lock().ok().is_some_and(|g| g.is_some()) {
        s.finish_deeplink_collection();
        dirty = true;
    }
    if s.friends_poll_at.elapsed() >= Duration::from_secs(60) {
        s.start_steam_friends_load();
    }
    if s.sync_steam_friends() {
        dirty = true;
    }
    if s.friend_servers.sync() {
        dirty = true;
    }
    if s.sync_subs() {
        dirty = true;
    }
    if s.sync_drop() {
        dirty = true;
    }
    if s.sync_app_update() {
        dirty = true;
    }
    s.sync_download_notifications();
    s.sync_list_collection();
    s.sync_srv_detail();
    s.sync_srv_prefs();
    // 清单推送进度：结束后自动收尾并提示结果
    if s.apply_running {
        let done = s.apply_progress.lock().ok().is_some_and(|g| {
            g.phase == "done" || g.phase == "error" || g.phase == "blocked"
        });
        if done {
            s.apply_running = false;
            let outcome = s.apply_progress.lock().ok().map(|g| {
                (g.phase, g.list_name.clone(), g.enabled, g.disabled, g.pushed, g.reused, g.message.clone())
            });
            if let Some((phase, name, enabled, disabled, pushed, reused, message)) = outcome {
                match phase {
                    "done" => s.toast(format!(
                        "已应用清单《{name}》：启用 {enabled} 个，关闭 {disabled} 个 · 推送 {pushed} 个 / 复用 {reused} 个"
                    )),
                    "blocked" => s.toast("已停止应用清单"),
                    "error" => s.toast_err(message),
                    _ => {}
                }
            }
        }
        tx.wake_after(Duration::from_millis(120));
    }
    // 单条校验浮层：运行中持续唤醒刷新百分比；结束后到点自动消失
    if s.detail_checking.is_some() || !s.verify_hud_dismissed {
        if let Ok(g) = audit::one_state().lock() {
            if g.running {
                tx.wake_after(Duration::from_millis(120));
            } else if g.status != 0 && g.ended_at > 0 {
                let ttl = if g.status == 2 { 7000 } else { 2600 };
                if data::now_millis().saturating_sub(g.ended_at) < ttl + 100 {
                    tx.wake_after(Duration::from_millis(200));
                }
            }
        }
    }
    #[cfg(windows)]
    if s.nav == 2 && xbutton::foreground_is_self() {
        let back = xbutton::down(0x05);
        let fwd = xbutton::down(0x06);
        if back && !s.xbtn_back {
            s.ws_back();
            dirty = true;
        }
        if fwd && !s.xbtn_fwd {
            s.ws_forward();
            dirty = true;
        }
        s.xbtn_back = back;
        s.xbtn_fwd = fwd;
    } else {
        s.xbtn_back = false;
        s.xbtn_fwd = false;
    }
    // 详情抽屉：拆包分析缓存 / 单条校验结果回收
    s.sync_detail();
    if s.sync_dl_thumbs() {
        dirty = true;
    }

    // 首启对话框：密钥验证结果回收
    if let Some(d) = s.dlg_request_mode.as_mut() {
        if d.verifying {
            if let Some(r) = s.rm_slot.lock().ok().and_then(|mut g| g.take()) {
                if let Some(d) = s.dlg_request_mode.as_mut() {
                    d.verifying = false;
                    d.probe = Some(r);
                    dirty = true;
                }
            } else {
                tx.wake_after(Duration::from_millis(80));
            }
        }
    }
    // 临时验收钩子：SR_CLOSE=1 时模拟用户点关闭（走 on_close_request）
    if std::env::var("SR_CLOSE").is_ok() {
        let df = DBG_FRAMES.load(Ordering::Relaxed);
        if df == 20 {
            tx.request_user_close();
        }
    }

    // ---- 设置页真动作：后台结果回收 ----
    if s.key_verifying {
        if let Some(r) = s.key_slot.lock().ok().and_then(|mut g| g.take()) {
            s.key_verifying = false;
            if r.ok {
                s.toast(format!("密钥验证通过（{} ms）：{}", r.latency_ms, r.message));
            } else {
                s.toast_err(r.message.clone());
            }
            s.key_result = Some(r);
            dirty = true;
        } else {
            tx.wake_after(Duration::from_millis(80));
        }
    }
    if s.net_busy {
        if let Some(r) = s.net_slot.lock().ok().and_then(|mut g| g.take()) {
            s.net_busy = false;
            s.toast(format!(
                "网络测试完成：通过 {} 条，失败 {} 条（{} ms）",
                r.passed, r.failed, r.elapsed_ms
            ));
            s.net_report = Some(r);
            dirty = true;
        } else {
            tx.wake_after(Duration::from_millis(80));
        }
    }
    if s.app_update_busy {
        if let Some(res) = s.app_update_slot.lock().ok().and_then(|mut g| g.take()) {
            s.app_update_busy = false;
            let silent = s.app_update_silent;
            s.app_update_silent = false;
            if let Ok(uc) = &res {
                s.settings.update_last_check = Some(data::now_millis());
                s.persist("updateLastCheck", serde_json::json!(s.settings.update_last_check));
                if uc.newer {
                    s.update_info_open = true;
                    if !silent {
                        s.toast(format!("发现新版本 v{}（当前 v{}）", uc.latest, uc.current));
                    }
                } else if !silent {
                    s.toast(format!("已是最新版本 v{}", uc.current));
                }
            } else if let Err(e) = &res {
                if !silent {
                    s.toast_err(format!("检查更新失败：{e}"));
                }
            }
            s.app_update_result = Some(res);
            dirty = true;
        } else {
            tx.wake_after(Duration::from_millis(80));
        }
    }
    if s.update_lines_busy {
        if let Some(lines) = s.update_lines_slot.lock().ok().and_then(|mut g| g.take()) {
            s.update_lines_busy = false;
            // 当前地址下已经没有手动指定的那条线路了（例如换成了自定义静态站）：
            // 自动退回「自动选择」，否则界面上没有任何一行是选中的
            if let Some(line) = diag::update_line(&s.settings) {
                if !lines.is_empty() && !lines.iter().any(|l| l.id == line) {
                    s.settings.update_line = None;
                    s.persist("updateLine", serde_json::Value::Null);
                }
            }
            s.update_lines = lines;
            dirty = true;
        } else {
            tx.wake_after(Duration::from_millis(80));
        }
    }
    if s.cdn_busy {
        // 进度：后台线程写进 cdn_progress，界面每帧读
        if let Ok(g) = s.cdn_progress.lock() {
            if s.cdn_message != g.phase {
                s.cdn_message = g.phase.clone();
                dirty = true;
            }
        }
        if let Some(res) = s.cdn_slot.lock().ok().and_then(|mut g| g.take()) {
            s.cdn_busy = false;
            s.cdn_cancelling = false;
            match res {
                Ok(nodes) => {
                    s.cdn_cache = cdn::CdnCache {
                        version: 1,
                        host: "cdn.steamusercontent.com".to_owned(),
                        measured_at: data::now_millis(),
                        best: nodes.first().map(|n| n.ip.clone()),
                        nodes: nodes.clone(),
                    };
                    match nodes.first() {
                        Some(best) => s.toast(format!(
                            "测速完成：{} 个可用节点，最快 {}（{} ms）",
                            nodes.len(),
                            best.ip,
                            best.latency_ms
                        )),
                        None => s.toast_err("测速完成，但没有可用节点"),
                    }
                    s.cdn_error = None;
                }
                Err(e) if e == "已取消测速" => {
                    s.cdn_error = None;
                    s.toast_info("已停止测速");
                }
                Err(e) => {
                    s.cdn_error = Some(e.clone());
                    s.toast_err(format!("测速失败：{e}"));
                }
            }
            dirty = true;
        } else {
            tx.wake_after(Duration::from_millis(80));
        }
    }
    if s.meta_busy {
        if let Some(res) = s.meta_slot.lock().ok().and_then(|mut g| g.take()) {
            s.meta_busy = false;
            match &res {
                Ok(rep) => {
                    let mut parts = vec![format!("共 {} 个", rep.total)];
                    if rep.created > 0 {
                        parts.push(format!("新建 {}", rep.created));
                    }
                    if rep.updated > 0 {
                        parts.push(format!("重写 {}", rep.updated));
                    }
                    if rep.authors_migrated > 0 {
                        parts.push(format!("作者改存 ID {}", rep.authors_migrated));
                    }
                    parts.push(format!("未变 {}", rep.unchanged));
                    if rep.remote_missing > 0 {
                        parts.push(format!("工坊查不到 {}", rep.remote_missing));
                    }
                    if !rep.failed.is_empty() {
                        parts.push(format!("失败 {}", rep.failed.len()));
                    }
                    s.toast(format!("meta.json 已按最新标准刷完：{}", parts.join(" · ")));
                }
                Err(e) => s.toast_err(format!("重刷 meta.json 失败：{e}")),
            }
            s.meta_report = Some(res);
            dirty = true;
        } else {
            tx.wake_after(Duration::from_millis(80));
        }
    }
    if s.migrate_busy {
        if let Some(res) = s.migrate_slot.lock().ok().and_then(|mut g| g.take()) {
            s.migrate_busy = false;
            match res {
                Ok((lib_id, o)) => {
                    if let Some(lib) = s.settings.libraries.iter_mut().find(|l| l.id == lib_id) {
                        lib.path = o.new_path.clone();
                    }
                    s.sync_libraries_raw();
                    if s.settings.active_library_id.as_deref() == Some(lib_id.as_str()) {
                        s.reload_library();
                    }
                    s.dlg_migrate = None;
                    s.toast(format!(
                        "迁移完成：{} 个文件（{}）→ {}",
                        o.files,
                        human_size(o.bytes),
                        o.new_path
                    ));
                }
                Err(e) => {
                    if let Some(d) = s.dlg_migrate.as_mut() {
                        d.error = Some(e.clone());
                    }
                    s.toast_err(format!("迁移失败：{e}"));
                }
            }
            dirty = true;
        } else {
            tx.wake_after(Duration::from_millis(80));
        }
    }
    // 设置页显示流量实时统计：在设置页时定期刷新快照
    if s.nav == 5 {
        let snap = netstat::snapshot();
        let sum = |b: &[netstat::Bucket; 7]| -> (u64, u64) {
            b.iter().fold((0u64, 0u64), |a, x| (a.0 + x.bytes, a.1 + x.requests))
        };
        let changed = match &s.net_snapshot {
            Some(prev) => {
                sum(&prev.session) != sum(&snap.session)
                    || sum(&prev.today) != sum(&snap.today)
                    || sum(&prev.total) != sum(&snap.total)
            }
            None => true,
        };
        if changed {
            s.net_snapshot = Some(snap);
            dirty = true;
        }
    }
    // 外观（明暗 / 皮肤 / 主色 / 字号 / 切页动画 / 显示方式 / 封面填充）有变化：重建 Kit 并写回设置
    if s.sync_appearance() {
        dirty = true;
    }
    // 设置页改了字段后自动写回 settings.json（每 120ms 比对一次，避免每帧序列化）
    if now >= s.settings_check_at {
        s.settings_check_at = now + Duration::from_millis(120);
        if s.sync_settings() {
            dirty = true;
        }
        let dbg_on = s.settings.debug_mode.unwrap_or(false);
        if dbg_on != s.debug_mode_applied {
            s.debug_mode_applied = dbg_on;
            if dbg_on {
                s.open_debug_window(tx);
            } else {
                s.dbg_close_requested = true;
            }
        }
        // 动图抽帧：参数变化后自动重抽，后台完成后消费结果
        s.sp_extract();
        let taken = s
            .sp_extract_slot
            .lock()
            .ok()
            .and_then(|mut g| g.take());
        if let Some(res) = taken {
            s.sp_extract_busy = false;
            match res {
                Ok(d) => {
                    s.sp_source_frames = d.source_frames;
                    s.sp_source_fps = d.source_fps;
                    s.sp_frames = d.frames;
                    s.sp_frame_keep = vec![true; s.sp_frames.len()];
                    s.sp_frame_picker = false;
                    if d.source_fps > 0 && !s.sp_fps_dirty {
                        s.sp_fps = rune::TextEdit::new(&d.source_fps.to_string());
                    }
                    if d.skipped > 0 {
                        s.sp_error = Some(format!("有 {} 帧解码失败，已跳过", d.skipped));
                    }
                }
                Err(e) => {
                    s.sp_source_frames = 0;
                    s.sp_source_fps = 0;
                    s.sp_frames.clear();
                    s.sp_frame_keep.clear();
                    s.sp_error = Some(e);
                }
            }
            dirty = true;
        }
    }
    if let Some(t) = &s.toast {
        if Instant::now() >= t.until {
            s.toast = None;
            dirty = true;
        } else {
            tx.wake_after(Duration::from_millis(250));
        }
    }

    // 启动参数：600ms 防抖落盘（对齐主线 onArgsInput）
    if let Some(at) = s.args_save_at {
        if now >= at {
            s.save_args_now();
            dirty = true;
        } else {
            tx.wake_after(Duration::from_millis(40));
        }
    }
    // 校验进度变化时刷新界面
    if s.audit_running {
        if let Ok(g) = s.audit_progress.lock() {
            if s.audit_checked != g.done {
                s.audit_checked = g.done;
                dirty = true;
            }
        }
        tx.wake_after(Duration::from_millis(80));
    }

    // 扫描结果回来
    if s.scanning {
        let taken = s.scan_slot.lock().ok().and_then(|mut g| g.take());
        if let Some(res) = taken {
            s.scanning = false;
            match res {
                Ok(out) => {
                    let at = data::now_millis();
                    s.settings.last_scan_at = Some(at);
                    s.settings.last_scan_count = Some(out.total as u64);
                    s.scan_elapsed_ms = Some(out.elapsed_ms as u64);
                    s.persist("lastScanAt", serde_json::json!(at));
                    s.persist("lastScanCount", serde_json::json!(out.total as u64));
                    s.reload_library();
                    if !s.scan_quiet {
                        let warn = if out.warnings.is_empty() {
                            String::new()
                        } else {
                            format!("，{} 条警告", out.warnings.len())
                        };
                        s.toast(format!(
                            "扫描完成：{} 个 MOD，{} 个启用{}（{} ms，缓存命中 {}）",
                            out.total, out.enabled, warn, out.elapsed_ms, out.from_cache
                        ));
                    }
                    s.scan_quiet = false;
                }
                Err(e) => s.toast_err(format!("扫描失败：{e}")),
            }
            dirty = true;
        }
    }

    // 检查更新结果回来
    if s.update_running {
        let taken = s.update_slot.lock().ok().and_then(|mut g| g.take());
        if let Some((rows, ms, n)) = taken {
            s.update_running = false;
            let newer = rows.iter().filter(|r| r.newer).count();
            let failed = rows.iter().filter(|r| r.is_ok() == false).count();
            if let Some(d) = s.update_dialog.as_mut() {
                d.running = false;
                d.rows = rows;
                d.elapsed_ms = ms;
                d.scanned = n;
            }
            if newer > 0 {
                s.toast(format!("检查更新完成：{newer} 个有新版（共 {n} 个）"));
            } else if failed == n && n > 0 {
                s.toast_err(format!("检查更新：{n} 个全部查询失败"));
            } else if failed > 0 {
                s.toast(format!("检查更新完成：都已是最新（{failed} 个查询失败）"));
            } else {
                s.toast(format!("检查更新完成：{n} 个都已是最新"));
            }
            dirty = true;
        } else {
            tx.wake_after(Duration::from_millis(80));
        }
    }
    // 行内「更新」解析结果回来：拿到下载地址就开下载
    if s.upd_fetching.is_some() {
        let taken = s.upd_slot.lock().ok().and_then(|mut g| g.take());
        if let Some((_id, res)) = taken {
            s.upd_fetching = None;
            match res {
                Ok(item) => {
                    if item.file_url.is_empty() {
                        s.toast_err("工坊没有返回下载地址，可能这个物品已被删除或设为私有");
                    } else {
                        let title = if item.title.trim().is_empty() {
                            item.id.clone()
                        } else {
                            item.title.clone()
                        };
                        s.start_download(item);
                        s.toast(format!("已开始下载更新：{title}"));
                    }
                }
                Err(e) => s.toast_err(format!("获取更新地址失败：{e}")),
            }
            dirty = true;
        } else {
            tx.wake_after(Duration::from_millis(80));
        }
    }

    // 校验 / 质检 / 冲突检测结果回来
    if s.audit_running {
        let taken = s.audit_slot.lock().ok().and_then(|mut g| g.take());
        if let Some(out) = taken {
            s.audit_running = false;
            s.verify_cancelling = false;
            s.audit_checked = out.scanned;
            let secs = out.elapsed_ms as f32 / 1000.0;
            let (msg, is_err) = match out.kind {
                JobKind::Verify => {
                    let bad = out.rows.iter().filter(|r| !r.verify_ok).count();
                    s.last_verify = Some((out.scanned, bad, out.elapsed_ms));
                    s.last_verify_canceled = out.canceled;
                    if out.canceled {
                        (
                            format!(
                                "校验已停止：已检查 {} 个，{} 个异常（{:.1} 秒）",
                                out.scanned, bad, secs
                            ),
                            false,
                        )
                    } else if bad == 0 {
                        (
                            format!("校验完成：{} 个全部通过（{:.1} 秒）", out.scanned, secs),
                            false,
                        )
                    } else {
                        (
                            format!(
                                "校验完成：{} 个通过，{} 个异常（{:.1} 秒）",
                                out.scanned - bad,
                                bad,
                                secs
                            ),
                            true,
                        )
                    }
                }
                JobKind::Qc => {
                    let good = out
                        .rows
                        .iter()
                        .filter(|r| r.verdict == audit::Verdict::Good)
                        .count();
                    let warn = out
                        .rows
                        .iter()
                        .filter(|r| r.verdict == audit::Verdict::Warn)
                        .count();
                    let invalid = out.rows.len() - good - warn;
                    (
                        format!(
                            "质检完成：正常 {good} · 提示 {warn} · 无效 {invalid}（{:.1} 秒）",
                            secs
                        ),
                        false,
                    )
                }
                JobKind::Conflict => {
                    let k = out.conflicts.len();
                    if k == 0 {
                        (
                            format!(
                                "冲突检测完成：没有发现文件冲突（扫描 {} 个 MOD，{:.1} 秒）",
                                out.scanned, secs
                            ),
                            false,
                        )
                    } else {
                        (
                            format!(
                                "冲突检测完成：{k} 处包内路径冲突（扫描 {} 个 MOD，{:.1} 秒）",
                                out.scanned, secs
                            ),
                            false,
                        )
                    }
                }
            };
            if let Some(d) = s.audit_dialog.as_mut().filter(|d| d.kind == out.kind) {
                d.running = false;
                d.rows = out.rows;
                d.conflicts = out.conflicts;
                d.failed = out.failed;
                d.total_paths = out.total_paths;
                d.elapsed_ms = out.elapsed_ms;
            }
            if is_err {
                s.toast_err(msg);
            } else {
                s.toast(msg);
            }
            dirty = true;
        } else {
            tx.wake_after(Duration::from_millis(80));
        }
    }

    // 悬停详情卡片的延迟收起（性能检测关闭时立即清掉悬停态）
    if !s.settings.show_fps.unwrap_or(false) {
        if s.perf_hover || s.perf_hide_at.is_some() {
            s.perf_hover = false;
            s.perf_hide_at = None;
            dirty = true;
        }
    } else if let Some(at) = s.perf_hide_at {
        if now >= at {
            s.perf_hide_at = None;
            if s.perf_hover {
                s.perf_hover = false;
                dirty = true;
            }
        }
    }

    // 工坊解析结果回来
    if s.ws_busy {
        let taken = s.ws_slot.lock().ok().and_then(|mut g| g.take());
        if let Some(res) = taken {
            s.ws_busy = false;
            match res {
                Ok(item) => {
                    // 预先加载封面到图片缓存（视图里直接命中）
                    if let Some(bytes) = item.preview.as_deref() {
                        if let Ok(mut st) = s.store.lock() {
                            let _ = st.thumb_bytes("ws-preview", Some(bytes), 520.0);
                        }
                    }
                    s.ws_remember(item.clone());
                    s.ws_reset_shots();
                    s.ws_item = Some(item);
                    s.ws_sync_pick();
                    s.ws_error = None;
                    if s.ws_auto_dl {
                        s.ws_auto_dl = false;
                        if let Some(it) = s.ws_item.clone() {
                            if !it.file_url.is_empty() || it.is_collection {
                                s.start_download(it);
                            }
                        }
                    }
                }
                Err(e) => {
                    s.ws_item = None;
                    s.ws_reset_shots();
                    s.ws_error = Some(e);
                    s.ws_auto_dl = false;
                }
            }
            dirty = true;
        }
    }

    // 工坊截图 / 灯箱大图字节到达（只收当前条目还在等的 key）
    {
        let arrived: Vec<(String, Option<Vec<u8>>)> = s
            .ws_shot_rx
            .lock()
            .ok()
            .map(|mut g| g.drain(..).collect())
            .unwrap_or_default();
        if !arrived.is_empty() {
            for (key, bytes) in arrived {
                let pending = s.ws_shot_busy.remove(&key);
                if pending {
                    s.ws_shot_imgs.insert(key, bytes);
                }
            }
            dirty = true;
        }
    }
    // 按需拉取：缩略图每张都取，灯箱大图只取当前这张
    if s.ws_item.is_some() && (s.nav == 2 || s.ws_light.is_some()) {
        s.ws_ensure_shots();
    }

    // 浏览封面图片字节到达：放进图片缓存
    {
        let arrived: Vec<(String, Vec<u8>)> = s
            .ws_browse_previews
            .lock()
            .ok()
            .map(|mut g| g.drain().collect())
            .unwrap_or_default();
        if !arrived.is_empty() {
            if let Ok(mut st) = s.store.lock() {
                for (id, bytes) in &arrived {
                    let _ = st.thumb_bytes(&format!("wsb-{id}"), Some(bytes), 360.0);
                }
            }
            dirty = true;
        }
    }

    // 收藏封面字节到达：放进图片缓存
    {
        let arrived: Vec<(String, Vec<u8>)> = s
            .fav_previews
            .lock()
            .ok()
            .map(|mut g| g.drain().collect())
            .unwrap_or_default();
        if !arrived.is_empty() {
            if let Ok(mut st) = s.store.lock() {
                for (id, bytes) in &arrived {
                    let _ = st.thumb_bytes(&format!("fav-{id}"), Some(bytes), 240.0);
                }
            }
            dirty = true;
        }
    }

    // 工坊浏览结果回来
    if s.ws_browse_busy {
        let taken = s.ws_browse_slot.lock().ok().and_then(|mut g| g.take());
        if let Some(res) = taken {
            s.ws_browse_busy = false;
            match res {
                Ok(page) => {
                    s.ws_browse_page = page.page;
                    s.ws_browse_total = page.total;
                    s.ws_browse_items = page.items;
                    s.ws_browse_error = None;
                    s.ws_browse_loaded = true;
                    // 后台预取封面（前 16 张）
                    for it in s.ws_browse_items.iter().take(16) {
                        if let Some(url) = it.preview_url.clone() {
                            let id = it.id.clone();
                            let map = s.ws_browse_previews.clone();
                            let settings = s.settings.clone();
                            std::thread::spawn(move || {
                                if let Ok(bytes) = net::fetch_url_bytes(&url, &settings, 3 * 1024 * 1024) {
                                    if let Ok(mut g) = map.lock() {
                                        g.insert(id, bytes);
                                    }
                                }
                            });
                        }
                    }
                }
                Err(e) => {
                    s.ws_browse_error = Some(e);
                }
            }
            dirty = true;
        }
    }

    // 服务器列表结果回来
    if s.srv_busy {
        let taken = s.srv_slot.lock().ok().and_then(|mut g| g.take());
        if let Some(res) = taken {
            s.srv_busy = false;
            match res {
                Ok(list) => {
                    s.srv_list = list;
                    s.srv_error = None;
                    s.srv_shown = 200;
                    s.srv_f_map = 0;
                }
                Err(e) => {
                    s.srv_error = Some(e);
                    s.srv_list.clear();
                }
            }
            dirty = true;
        }
    }

    // 单台服务器查询结果回来
    if s.srv_one_busy {
        let taken = s.srv_one_slot.lock().ok().and_then(|mut g| g.take());
        if let Some(res) = taken {
            s.srv_one_busy = false;
            match res {
                Ok((info, players)) => {
                    if let Some(row) = s.srv_list.iter_mut().find(|x| x.addr == info.addr) {
                        *row = info.clone();
                    }
                    s.srv_sel = Some(info.addr.clone());
                    s.srv_one = Some(info);
                    s.srv_players = Some(players);
                    s.srv_one_error = None;
                }
                Err(e) => {
                    s.srv_one_error = Some(e);
                }
            }
            dirty = true;
        }
    }

    // 下载队列：终态（完成 / 失败 / 取消）发现 finished_at 变化就落历史记录；
    // 有任务在跑时按 120ms 节流触发重绘
    {
        let snap = s.dlq.snapshot();
        let mut dirty_now = false;
        for t in &snap {
            if let Some(fin) = t.finished_at {
                let seen = s.dl_recorded.get(&t.key).copied().flatten();
                if seen != Some(fin) {
                    s.dl_recorded.insert(t.key.clone(), Some(fin));
                    s.record_dl_task(t);
                    dirty_now = true;
                }
            }
        }
        let running_now = snap.iter().any(|t| t.status.running());
        let was_running = s.dl_was_running;
        s.dl_was_running = running_now;
        if running_now || was_running {
            let due = s
                .dl_last_dirty
                .map(|x| now.duration_since(x).as_millis() >= 120)
                .unwrap_or(true);
            // 刚停下来（暂停）的那一下必须补最后一遍重绘，把「下载中」换成「已暂停」
            if due || (was_running && !running_now) {
                s.dl_last_dirty = Some(now);
                dirty_now = true;
            }
        }
        if dirty_now {
            dirty = true;
        }
    }

    if let Some(last) = s.perf.last_poll {
        // 最小化 / 被遮挡后回来的第一帧间隔很长：丢掉这个窗口，避免出现假的「掉帧」
        if now.duration_since(last).as_millis() > 400 {
            if let Ok(mut v) = perf::frame_times().lock() {
                v.clear();
            }
            s.perf.last_frame = None;
            s.perf.window_start = Some(now);
            s.perf.last_poll = Some(now);
            return dirty;
        }
    }

    let times: Vec<Instant> = match perf::frame_times().lock() {
        Ok(mut v) => std::mem::take(&mut *v),
        Err(_) => Vec::new(),
    };
    let p = &mut s.perf;
    p.last_poll = Some(now);
    if p.window_start.is_none() {
        p.window_start = Some(now);
        p.last_frame = times.last().copied();
        return dirty;
    }

    let span = now.duration_since(p.window_start.unwrap()).as_secs_f64();
    if span < perf::PERF_SAMPLE_SECS {
        // 未到结算点：先把时间戳攒回缓冲，下一轮一起算（避免丢帧/重复）
        if !times.is_empty() {
            if let Ok(mut v) = perf::frame_times().lock() {
                let mut merged = times;
                merged.append(&mut v);
                *v = merged;
            }
        }
        return dirty;
    }

    // 用帧间隔算速率：prev 是上一窗口最后一帧，times 是本窗口所有帧。
    // 满帧恒定间隔时 rate = n / (t_n - prev) 精确等于刷新率，与窗口边界无关。
    let sample = match (p.last_frame, times.last().copied()) {
        (Some(prev), Some(last)) if times.len() >= 1 => {
            let dt = last.duration_since(prev).as_secs_f64();
            (dt > 0.0).then(|| times.len() as f64 / dt)
        }
        (None, Some(last)) if times.len() >= 2 => {
            let first = times[0];
            let dt = last.duration_since(first).as_secs_f64();
            (dt > 0.0).then(|| (times.len() - 1) as f64 / dt)
        }
        _ => None,
    };
    if let Some(last) = times.last().copied() {
        p.last_frame = Some(last);
    }
    p.window_start = Some(now);
    let Some(fps) = sample else {
        if times.is_empty() {
            p.last_frame = None;
        }
        return dirty;
    };
    let hz = perf::REFRESH_CENTIHZ.load(Ordering::Relaxed);
    let fps = if hz > 0 {
        fps.min(hz as f64 / 100.0)
    } else {
        fps
    };
    p.samples.push(fps);
    if p.samples.len() > perf::PERF_KEEP {
        p.samples.remove(0);
    }
    let tail = &p.samples[p.samples.len().saturating_sub(perf::PERF_SMOOTH)..];
    p.headline = (tail.iter().sum::<f64>() / tail.len() as f64).round();
    p.min_fps = Some(p.samples.iter().cloned().fold(f64::INFINITY, f64::min).round());

    if let Some(cur) = perf::win_perf::sample() {
        p.mem_mb = Some(cur.mem_bytes as f64 / 1_048_576.0);
        if let Some(prev) = &p.prev {
            let ds = cur.sys_total.saturating_sub(prev.sys_total) as f64;
            let dp = cur.proc_time.saturating_sub(prev.proc_time) as f64;
            if ds > 0.0 {
                p.cpu_pct = Some(((dp / ds) * 100.0).clamp(0.0, 100.0));
            }
        }
        p.prev = Some(cur);
    }
    if let Some(g) = &p.gpu {
        if let Some(v) = g.sample(std::process::id()) {
            p.gpu_pct = Some(v);
        }
    }
    true
}

fn nav_item(label: &'static str, ic: &'static Icon, idx: usize, s: &App, k: &Kit) -> El {
    let c = &k.c;
    let active = s.nav == idx;
    let t = theme::cur();
    let fg = if active { c.text_accent } else { c.text_muted };
    // 主线 TitleBar.vue 的 @container titlebar (max-width: 1000px)：容器查询按主线 1.25×
    // 界面缩放折算到 Rune 的布局坐标即 1250，半屏（~1022）收成纯图标、全窗（~1320）保持文字
    let compact = s.win_w <= 1250.0;
    let mut item = row()
        .h(30.0)
        .px(if compact { 8.0 } else { 10.0 })
        .gap(if compact { 0.0 } else { 5.0 })
        .center_y()
        .radius(if t.wuli { 11.0 } else { 9.0 })
        .cursor(rune::Cursor::Pointer)
        .label(label)
        .on_press(move |s: &mut App| s.nav = idx)
        .on_layout_tx(move |s: &mut App, r, tx| {
            s.nav_items_rect[idx] = r;
            s.sync_nav_thumb(false);
            tx.live_only();
        })
        .child(icon(ic, 15.0).color(fg));
    if !compact {
        item = item.child(
            text(label)
                .font(TextStyle::new(12.5, 500.0).lh(12.5))
                .color(fg),
        );
    }
    // 选中底色由独立的 .nav-thumb 滑块承载，切页时平滑滑过来；active 项只改文字/图标颜色
    if !active {
        item = item.hover_fill(t.hover);
    }
    item
}

fn tb_icon_btn(
    ic: &'static Icon,
    active: bool,
    label: impl Into<String>,
    k: &Kit,
    press: impl Fn(&mut App, &mut Tx) + 'static,
) -> El {
    let c = &k.c;
    let t = theme::cur();
    let mut b = row()
        .size(30.0, 30.0)
        .radius(8.0)
        .center()
        .fill(if active { t.accent_soft } else { Color::TRANSPARENT })
        .hover_fill(t.hover_strong)
        .cursor(rune::Cursor::Pointer)
        .label(label.into())
        .on_press(press)
        .child(icon(ic, 16.0).color(if active { c.text_accent } else { c.text_muted }));
    if active {
        // 原版选中态不是 border，而是 inset 0 0 0 1px 的主色细描边
        b = b.box_shadow(Shadow {
            x: 0.0,
            y: 0.0,
            blur: 0.0,
            spread: 1.0,
            color: t.accent_line,
            inset: true,
        });
    }
    b
}

fn tb_win_btn(
    ic: &'static Icon,
    label: &'static str,
    k: &Kit,
    press: impl Fn(&mut App, &mut Tx) + 'static,
) -> El {
    let c = &k.c;
    row()
        .size(30.0, 30.0)
        .radius(8.0)
        .center()
        .hover_fill(theme::cur().hover_strong)
        .cursor(rune::Cursor::Pointer)
        .label(label)
        .on_press(press)
        .child(icon(ic, 10.0).color(c.text_muted))
}

fn tb_close_btn(k: &Kit) -> El {
    let c = &k.c;
    row()
        .size(30.0, 30.0)
        .radius(8.0)
        .center()
        .hover_group()
        .hover_fill(theme::cur().danger)
        .cursor(rune::Cursor::Pointer)
        .label("关闭")
        .on_press(|_s: &mut App, tx: &mut Tx| tx.request_user_close())
        .child(
            icon(&WIN_CLOSE, 10.0)
                .color(c.text_muted)
                .group_color(Color::WHITE),
        )
}

fn titlebar(s: &App, cx: &mut Cx<App>) -> El {
    let k = &s.kit;
    let c = &k.c;
    let maximized = cx.is_maximized();

    let left = row()
        .w(380.0)
        .min_w(0.0)
        .center_y()
        .gap(10.0)
        .child(
            row()
                .center_y()
                .gap(8.0)
                .child(
                    icon(&BRAND, 22.0)
                        .clip_rounded(6.0)
                        .box_shadow(Shadow {
                            x: 0.0,
                            y: 1.0,
                            blur: 4.0,
                            spread: 0.0,
                            color: rune::hex("#0a0e1429").unwrap_or(Color::TRANSPARENT),
                            inset: false,
                        }),
                )
                .child(
                    row()
                        .center_y()
                        .gap(7.0)
                        .child(
                            text("安全屋Rune")
                                .font(TextStyle::new(13.5, 600.0).tracking(1.2).lh(13.5))
                                .color(c.text_base),
                        )
                        .child(version_tag(k)),
                ),
        );
    // 对齐主线 FpsMeter.vue 的 v-if="fpsShown"：未开启「性能检测」时标题栏不显示帧率读数
    let left = if s.settings.show_fps.unwrap_or(false) {
        left.child(perf_readout(s, k))
    } else {
        left
    };

    // 导航滑块：位置与宽度走 Live 平滑过渡，曲线对齐 master .nav-thumb 的 0.26s 回弹；
    // 填充与阴影走 0.18s ease 淡入淡出（对齐 master .nav-thumb 的 opacity 过渡）
    let thumb_anim = Anim::new(Curve::tween(0.26, Easing::cubic(0.34, 1.12, 0.44, 1.0)));
    let thumb_fade = Anim::new(Curve::tween(0.18, Easing::EASE));
    let thumb_off = s.nav_thumb_off.smooth_with(thumb_anim);
    let thumb_w = s.nav_thumb_w.smooth_with(thumb_anim);
    let thumb_fill = s.nav_thumb_fill.smooth_with(thumb_fade);
    let thumb_shadow = s.nav_thumb_shadow.smooth_with(thumb_fade);
    let t_nav = theme::cur();

    let center = row()
        .key("tb-nav")
        .h(36.0)
        .px(3.0)
        .gap(2.0)
        .center_y()
        .radius(13.0)
        .fill(t_nav.fill)
        // 原版用 inset box-shadow 画 1px 轨线（不占位，滑块才能和导航项严丝合缝）
        .box_shadow(Shadow {
            x: 0.0,
            y: 0.0,
            blur: 0.0,
            spread: 1.0,
            color: c.border_base,
            inset: true,
        })
        // 0 宽锚点不占 flex 空间，由 live_offset 把滑块平移到当前导航项
        .child(
            el()
                .key("nav-thumb-anchor")
                .size(0.0, 30.0)
                .on_layout_tx(|s: &mut App, r, tx| {
                    s.nav_anchor_x = Some(r[0]);
                    s.sync_nav_thumb(false);
                    tx.live_only();
                })
                .child(
                    el()
                        .key("nav-thumb")
                        .h(30.0)
                        .live_width(thumb_w)
                        .live_offset(thumb_off)
                        .radius(if t_nav.wuli { 11.0 } else { 9.0 })
                        .fill(t_nav.seg_active)
                        .live_fill(thumb_fill)
                        .box_shadow(Shadow {
                            x: 0.0,
                            y: 1.0,
                            blur: 3.0,
                            spread: 0.0,
                            color: t_nav.shadow.alpha(0.10),
                            inset: false,
                        })
                        .live_shadow(thumb_shadow)
                        .box_shadow(Shadow {
                            x: 0.0,
                            y: 0.0,
                            blur: 0.0,
                            spread: 1.0,
                            color: if s.nav < 5 { t_nav.accent_line } else { Color::TRANSPARENT },
                            inset: true,
                        }),
                ),
        )
        .children(
            NAV_ITEMS
                .iter()
                .enumerate()
                .map(|(i, (label, ic))| nav_item(label, ic, i, s, k)),
        );

    // 库入口与原版一致：有当前库就打开其目录，没有库就是新建入口（不是切页签）
    let lib_path = s.settings.active_library().map(|l| l.path.clone());
    let lib_icon = if lib_path.is_some() { &LAYERS } else { &PLUS };
    let lib_hint = match &lib_path {
        Some(p) => format!("MOD 库 · {p}"),
        None => "点这里新建一个 MOD 库".to_owned(),
    };

    let right = row()
        .w(380.0)
        .min_w(0.0)
        .center_y()
        .justify_end()
        .gap(2.0)
        .child(tb_icon_btn(&SLIDERS, s.nav == 5, "设置", k, |s, _tx| s.nav = 5))
        .child(tb_icon_btn(
            lib_icon,
            false,
            lib_hint,
            k,
            move |s, tx| {
                if let Some(p) = &lib_path {
                    let _ = tx.open_path(p.clone());
                } else {
                    s.open_new_library_dialog();
                }
            },
        ))
        .child(tb_icon_btn(
            if s.set_dark { &MOON } else { &SUN },
            false,
            if s.set_dark { "切换到浅色" } else { "切换到深色" },
            k,
            |s, _tx| s.set_dark = !s.set_dark,
        ))
        .child(el().w(2.0).h(1.0))
        .child(tb_win_btn(&WIN_MIN, "最小化", k, |_s, tx| tx.minimize()))
        .child(tb_win_btn(
            if maximized { &WIN_RESTORE } else { &WIN_MAX },
            if maximized { "向下还原" } else { "最大化" },
            k,
            |_s, tx| tx.toggle_maximized(),
        ))
        .child(tb_close_btn(k));

    let tb_bg = theme::cur();
    row()
        .key("titlebar")
        .w_full()
        .h(TITLEBAR_H)
        .px(12.0)
        .fill(tb_bg.sidebar_top)
        .gradient(tb_bg.sidebar_top, tb_bg.sidebar_bottom)
        .border_sides([0.0, 0.0, 1.0, 0.0], c.border_base)
        .center_y()
        .gap(10.0)
        // 交回 Windows 原生 HTCAPTION 拖动：拖到屏幕边缘自动贴靠半屏/四分之一屏，
        // 双击标题栏最大化/还原、右键窗口菜单也一并按系统行为；内部按钮自带 on_press 不受影响
        .window_drag()
        .child(left)
        .child(row().w(0.0).grow(1.0).min_w(0.0).justify_center().child(center))
        .child(right)
}

fn view(s: &App, cx: &mut Cx<App>) -> El {
    let k = &s.kit;
    let t = theme::cur();
    // 字号四档：整页缩放（对应主线 html[data-font] 的 zoom）
    cx.zoom(s.applied.zoom());
    let raw_page = match s.nav {
        0 => views::home::home_view(s, k),
        1 => views::library::library_view(s, k),
        2 => views::workshop::workshop_view(s, k),
        3 => views::downloads::downloads_view(s, k),
        4 => views::toolbox::toolbox_view(s, k),
        5 => views::settings::settings_view(s, k),
        _ => views::placeholder::placeholder_view(s, k),
    };
    // 切页动画：每页根节点带各自的 key，切页等于挂载新节点，由 Transition 播进入效果
    let page = if s.page_anim_armed {
        let (pt, pa) = theme::page_motion(&s.applied, s.page_dir);
        col()
            .key(format!("page-{}", s.nav))
            .w_full()
            .h_full()
            .grow(1.0)
            .min_h(0.0)
            .transition(pt)
            .transition_motion(pa, rune::Anim::INSTANT)
            .child(raw_page)
    } else {
        raw_page
    };
    // 页面背景：底色 + 竖向线性渐变作为最底层，之上依次叠四团径向光斑
    // （对齐主线 body::before 的 --bg-layer：radial×4 在上、linear 在下）。
    // `gradient` 与 `radial_gradient` 共用同一个视觉槽，直接挂在 root 会互相覆盖；
    // 各视图也不能再铺不透明渐变，否则会把外层光斑全挡住（此前渐变不一致的根因）。
    let radials = theme::bg_radials(&s.applied);
    let root = col()
        .key("app")
        .w_full()
        .h_full()
        .fill(t.bg)
        .gradient(t.bg_top, t.bg_bottom)
        .on_layout_tx(|s: &mut App, rect: [f32; 4], _tx: &mut Tx| {
            let (w, h) = (rect[2], rect[3]);
            if (s.win_w - w).abs() > 0.5 || (s.win_h - h).abs() > 0.5 {
                s.win_w = w;
                s.win_h = h;
            }
        })
        .on_drop_hover::<App>(|s: &mut App, over: bool, _tx: &mut Tx| {
            s.drop_dragging = over && s.settings.active_library().is_some();
        })
        .on_drop_files::<App>(|s: &mut App, files: &[std::path::PathBuf], _tx: &mut Tx| {
            s.on_files_dropped(files);
        });
    let body: El = row().key("body").w_full().grow(1.0).min_h(0.0).child(page);
    let mut content = col()
        .key("shell")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .child(titlebar(s, cx))
        .child(body);
    // 从最后一团往第一团套：第一团在最内层（最先被看到），与 CSS 背景层顺序一致
    for (i, r) in radials.iter().enumerate().rev() {
        content = col()
            .key(format!("bg-radial-{i}"))
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .radial_gradient(
                r.center,
                r.radius,
                [(0.0, r.color), (r.end, r.color.alpha(0.0))],
            )
            .child(content);
    }
    let mut root = root.child(content);
    if s.perf_hover && s.settings.show_fps.unwrap_or(false) {
        root = root.child(perf::perf_card(s, k));
    }
    if let Some(tp) = views::library::tag_popover(s, k) {
        root = root.child(tp);
    }
    if let Some(fp) = views::home::friend_server_popover(s, k) {
        root = root.child(fp);
    }
    if let Some(dd) = views::detail::detail_drawer(s, k) {
        root = root.child(dd);
    }
    if let Some(lb) = views::detail::detail_lightbox(s, k) {
        root = root.child(lb);
    }
    if let Some(qd) = views::qc_dialog::qc_dialog(s, k) {
        root = root.child(qd);
    }
    if s.fav_open {
        root = root.child(views::workshop::favorites_dialog(s, k));
    }
    if let Some(hm) = views::workshop::ws_hist_popover(s, k) {
        root = root.child(hm);
    }
    if let Some(sm) = views::toolbox::srv_menu_popover(s, k) {
        root = root.child(sm);
    }
    if let Some(sm) = views::settings::start_view_popover(s, k) {
        root = root.child(sm);
    }
    if let Some(wl) = views::workshop::ws_lightbox(s, k) {
        root = root.child(wl);
    }
    if let Some(ov) = views::dialogs::overlay(s, k) {
        root = root.child(ov);
    }
    if let Some(sd) = views::subs_dialog::subs_dialog(s, k) {
        root = root.child(sd);
    }
    if let Some(df) = views::drop_import::drop_overlay(s, k) {
        root = root.child(df);
    }
    if let Some(dc) = views::drop_import::drop_confirm_dialog(s, k) {
        root = root.child(dc);
    }
    if let Some(bd) = views::settings_dialogs::bundle_dialog(s, k) {
        root = root.child(bd);
    }
    if let Some(vd) = views::settings_dialogs::verify_steps_dialog(s, k) {
        root = root.child(vd);
    }
    if let Some(ud) = views::settings_dialogs::update_info_dialog(s, k) {
        root = root.child(ud);
    }
    if let Some(md) = views::settings_dialogs::migrate_dialog(s, k) {
        root = root.child(md);
    }
    if let Some(br) = views::settings_dialogs::browse_dialog(s, k) {
        root = root.child(br);
    }
    if let Some(cf) = views::dialogs::confirm_dialog(s, k) {
        root = root.child(cf);
    }
    if let Some(pm) = views::dialogs::prompt_dialog(s, k) {
        root = root.child(pm);
    }
    if let Some(ld) = views::lists_dialog::lists_dialog(s, k) {
        root = root.child(ld);
    }
    if let Some(sd) = views::lists_extra::share_dialog(s, k) {
        root = root.child(sd);
    }
    if let Some(im) = views::lists_extra::import_dialog(s, k) {
        root = root.child(im);
    }
    if let Some(cd) = views::lists_extra::collection_dialog(s, k) {
        root = root.child(cd);
    }
    if let Some(ap) = views::lists_extra::apply_dialog(s, k) {
        root = root.child(ap);
    }
    if let Some(bd) = views::server_rules::block_dialog(s, k) {
        root = root.child(bd);
    }
    if let Some(sd) = views::server_rules::server_detail_drawer(s, k) {
        root = root.child(sd);
    }
    if let Some(ud) = views::audit_dialogs::update_dialog(s, k) {
        root = root.child(ud);
    }
    if let Some(ad) = views::audit_dialogs::audit_dialog(s, k) {
        root = root.child(ad);
    }
    if let Some(menu) = views::menu::context_menu(s, k) {
        root = root.child(menu);
    }
    if let Some(rm) = views::request_mode::request_mode_dialog(s, k) {
        root = root.child(rm);
    }
    if let Some(ub) = views::update_banner::update_banner(s, k) {
        root = root.child(ub);
    }
    if let Some(vh) = views::verify_hud::verify_hud(s) {
        root = root.child(vh);
    }
    if let Some(host) = views::dialogs::toast_host(s, k) {
        root = root.child(host);
    }
    root
}

fn main() {
    // 浏览器扩展联动：`saferoom://` 的冷启动参数与运行中唤起都由 Rune 的单实例管道
    // 转发到 `on_open_url`，避免重复开进程、抢同一个下载队列。
    rune::url_schemes(["saferoom"]);
    if !rune::single_instance("com.saferoom.app") {
        return;
    }
    // 输入框右键菜单、系统标题栏按钮等 Rune 自绘文案统一为中文
    // （对齐主线 8a7909a：输入框右键菜单是应用自己的「全选 / 复制 / 粘贴」，不是系统原生菜单）
    rune::labels::set_locale("zh-CN");
    rune::set_labels(|label| match label {
        rune::Label::Cut => Some("剪切".into()),
        rune::Label::Copy => Some("复制".into()),
        rune::Label::Paste => Some("粘贴".into()),
        rune::Label::SelectAll => Some("全选".into()),
        rune::Label::Minimize => Some("最小化".into()),
        rune::Label::Maximize => Some("最大化".into()),
        rune::Label::Restore => Some("还原".into()),
        rune::Label::Close => Some("关闭".into()),
        _ => None,
    });
    // 任务栏 / 标题栏 / Alt+Tab 图标：与主线共用同一枚应用图标（必须在 run 之前设置，之后开的窗口才带上）
    // 直接使用链接进 exe 的图标资源（与主线一致），避免任务栏读取默认空图标
    rune::set_app_icon_resource(1);
    let spec = AppSpec {
        // 与主线 tauri.conf.json 的 minWidth 1100 / minHeight 700 一致：
        // Tauri 的 minWidth/minHeight 与 winit 的 LogicalSize 同为 DIP 口径，不需要再折算；
        // 否则引擎默认只有 420×400，窗口能缩到把界面挤坏。
        min_size: Some((1100.0, 700.0)),
        fonts: &[],
        families: (
            // 主线 --font 在 Chromium 下西文 Segoe UI Variable Display、中文 Microsoft YaHei。
            // Rune 在 Windows 上必须让 Microsoft YaHei 紧贴西文主字体：它走 Windows 直读
            // msyh.ttc 的同步快路径；若中间夹 -apple-system / PingFang SC 等未安装别名，
            // CJK 选面会提前停在 Noto Sans SC 或系统回退，渲染出与主线不同的字形。
            "Segoe UI Variable Display, Segoe UI, Microsoft YaHei, sans-serif",
            // 与主线 --mono 保持一致
            "Cascadia Mono, JetBrains Mono, Consolas, Courier New, monospace",
        ),
        setup: Some(setup),
        poll: Some(poll),
        ..AppSpec::new("安全屋Rune", (1320.0, 860.0), init, view)
    };
    let app = rune::App::new(spec)
        // 主线 WebView2(Chromium) 在 Windows 上用 DirectWrite 灰度光栅化；
        // Rune 默认 WindfoilChromium 自绘轮廓，边缘灰度与主线有可见差异。
        // 显式切到 DirectWrite，让字形走同一套 DirectWrite + Skia gamma。
        .font_smoothing(rune::FontSmoothing::DirectWrite)
        .modifier_keys()
        .on_open_url(|s: &mut App, url: &str, tx: &mut Tx| {
            if let Ok(mut g) = s.deeplink_inbox.lock() {
                g.push(url.to_owned());
            }
            tx.wake_after(Duration::ZERO);
        })
        .titlebar(Titlebar::new(TITLEBAR_H).controls(false))
        .on_close_request(|s: &mut App, tx: &mut Tx| s.handle_close_request(tx))
        .centered()
        .on_window_event(|s, event, tx| {
            window_state::observe(event, tx.window_maximized(), tx.window_visible());
            if let rune::WindowEvent::Key(ev) = event {
                let combo = s.settings.debug_shortcut.as_deref().unwrap_or("Ctrl+F12");
                let recent = s
                    .debug_shortcut_at
                    .map(|at| at.elapsed() < Duration::from_millis(300))
                    .unwrap_or(false);
                if !recent && debug_shortcut_hit(combo, ev) {
                    s.debug_shortcut_at = Some(Instant::now());
                    s.open_debug_window(tx);
                    return true;
                }
            }
            false
        })
        .on_frame_encoded(|f| {
            if matches!(f.outcome(), FrameOutcome::Drawn | FrameOutcome::Unchanged) {
                if let Some(hz) = f.refresh_hz() {
                    if hz.is_finite() && hz > 0.0 {
                        perf::REFRESH_CENTIHZ.store((hz * 100.0).round() as u32, Ordering::Relaxed);
                    }
                }
                if let Ok(mut v) = perf::frame_times().lock() {
                    v.push(Instant::now());
                }
            }
        });
    // 托盘图标在 run() 期间必须保持存活（Tray 一 drop 图标就从通知区移除）
    if let Err(e) = tray::setup(&app.handle()) {
        eprintln!("托盘图标创建失败：{e}");
    }
    app.run();
}
