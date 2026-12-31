use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::error::AppResult;

/// 库的类型。
/// - `game`：游戏自己的 `left4dead2/addons` 目录，启用状态写 `addonlist.txt`，会真正影响游戏
/// - `folder`：用户自建/指定的普通目录，启用状态只存在库内的 `.saferoom/state.json`，不影响游戏
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[derive(Default)]
pub enum LibraryKind {
    Game,
    #[default]
    Folder,
}


#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LibraryEntry {
    pub id: String,
    pub name: String,
    /// mods 所在目录（游戏库是 `.../left4dead2/addons`）
    pub path: String,
    pub kind: LibraryKind,
    /// 游戏库才有，用于定位 `addonlist.txt`
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub game_dir: Option<String>,
    #[serde(default)]
    pub created_at: u64,
}

/// 一条服务器屏蔽规则。
///
/// 用「类型 + 值」而不是写死成地址列表，是因为要挡的东西不止一种：
/// 有人只想屏蔽某台服（`addr`），有人想屏蔽所有名字带「满级」的服（`name`），
/// 也有人专挑某个地图的服不看（`map`）。匹配不区分大小写，`name`/`map` 按「包含」算。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerBlock {
    /// 前端生成的稳定 id（重新排序/删除时用它定位，不靠下标）
    pub id: String,
    /// `addr` / `name` / `map` / `black`
    pub kind: String,
    /// 匹配值：地址、服务器名片段、地图名片段
    pub value: String,
    /// 关掉的规则留着不删，方便临时放行
    #[serde(default = "default_true")]
    pub enabled: bool,
}

impl ServerBlock {
    /// 认不出来的 kind 一律按地址处理（老配置 / 手改坏的值）
    ///
    /// `black` 是「明确拉黑某台」——匹配方式和 `addr` 一样，但语义不同：
    /// 界面上「已屏蔽」只看规则命中，「黑名单」只放人工拉黑的那些。
    pub fn kind(&self) -> &str {
        match self.kind.trim().to_ascii_lowercase().as_str() {
            "name" => "name",
            "map" => "map",
            "black" => "black",
            _ => "addr",
        }
    }
}

fn default_true() -> bool {
    true
}

/// 服务器列表一页多少台（0 = 不分页）
pub const DEFAULT_SERVER_PAGE_SIZE: u32 = 200;

/// 手改配置时给个上限，免得塞个天文数字把界面拖死
pub const MAX_SERVER_PAGE_SIZE: u32 = 5000;

fn default_server_page_size() -> u32 {
    DEFAULT_SERVER_PAGE_SIZE
}

/// 批量操作（检查更新 / 质检 / 冲突检测）一次要处理多少个 MOD 以上，先弹窗问一句。
///
/// 20 是拿实感定的：勾十几二十个查更新是日常操作，每次都拦一下只会烦；
/// 而整库那几千个点错一下就是几分钟（还会打几千次跨境请求、可能撞限流）。
pub const DEFAULT_BULK_CONFIRM_THRESHOLD: u32 = 20;

/// 手改配置时的上限：再大就等于「基本不问了」，没必要留个天文数字。
pub const MAX_BULK_CONFIRM_THRESHOLD: u32 = 5000;

fn default_bulk_confirm_threshold() -> u32 {
    DEFAULT_BULK_CONFIRM_THRESHOLD
}

/// 内置的工坊浏览中转（Cloudflare Worker，源码在 `server-api/worker-query.js`）。
///
/// 新装默认用它。直连 Steam 的 `IPublishedFileService/QueryFiles` 必须自备
/// Web API Key，而绝大多数人没有；中转把 key 放在 Worker 的 Secret 里，
/// 装上就能翻工坊，列表还会在边缘缓存 5 分钟，多人共用时不容易撞 429。
pub const DEFAULT_WORKSHOP_RELAY: &str = "https://queryfile.l4d2game.workers.dev";

fn default_workshop_relay() -> String {
    DEFAULT_WORKSHOP_RELAY.to_string()
}

/// 「直连 Steam」的显式取值。
///
/// 空串已经表示「用内置中转」（见 [`Settings::workshop_relay`]），直连不能
/// 再靠清空输入框来表达——那正是「配置里漏了一项」的样子，两者混在一起，
/// 用户清一下地址就会掉进「必须自备 Web API Key」的状态。
pub const WORKSHOP_RELAY_DIRECT: &str = "direct";

/// 请求模式：匿名（内置中转 + 匿名官方接口）与自带 Key（所有有 Key 版的请求都带它）。
///
/// 存 String 不存 enum：手改坏值时若整份 Settings 反序列化失败，会连带清空
/// libraries——那个后果比「模式认不出来，按匿名处理」严重得多。
pub const REQUEST_MODE_ANONYMOUS: &str = "anonymous";
pub const REQUEST_MODE_OWN_KEY: &str = "own_key";
/// 旧配置还没迁移；也是手改坏值的收口结果
const REQUEST_MODE_UNSET: &str = "";
const REQUEST_MODES: [&str; 2] = [REQUEST_MODE_ANONYMOUS, REQUEST_MODE_OWN_KEY];

/// 默认的调试窗口快捷键
pub const DEFAULT_DEBUG_SHORTCUT: &str = "Ctrl+F12";

fn default_debug_shortcut() -> String {
    DEFAULT_DEBUG_SHORTCUT.to_string()
}

fn default_update_channel() -> String {
    "stable".to_string()
}

fn default_update_url() -> String {
    crate::update::DEFAULT_UPDATE_URL.to_string()
}

fn default_page_motion() -> String {
    DEFAULT_PAGE_MOTION.to_string()
}

fn default_page_motion_ms() -> u32 {
    DEFAULT_PAGE_MOTION_MS
}

fn default_page_motion_ease() -> String {
    DEFAULT_PAGE_MOTION_EASE.to_string()
}

/// 把用户输入的快捷键收敛成统一写法（`Ctrl+Shift+F12`）。
///
/// 为什么存字符串而不是枚举：前端录制出来的组合太杂（F1..F12 加几个修饰键，
/// 还得留出以后支持字母的余地），枚举会让「不认识的值」把整份配置打回默认。
/// 这里只做规范化：认得出来就用规范写法存，认不出来返回 None 让调用方报错。
pub fn normalize_shortcut(raw: &str) -> Option<String> {
    let parts: Vec<&str> = raw
        .split('+')
        .map(|part| part.trim())
        .filter(|part| !part.is_empty())
        .collect();
    if parts.len() < 2 {
        return None;
    }

    let mut ctrl = false;
    let mut alt = false;
    let mut shift = false;
    let mut key: Option<String> = None;

    for part in parts {
        match part.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => ctrl = true,
            "alt" | "option" => alt = true,
            "shift" => shift = true,
            "meta" | "win" | "cmd" | "super" => return None,
            _ => {
                // 主键只允许一个，且必须是功能键或单个字符
                if key.is_some() {
                    return None;
                }
                let upper = part.to_ascii_uppercase();
                let is_fn = upper
                    .strip_prefix('F')
                    .and_then(|n| n.parse::<u8>().ok())
                    .map(|n| (1..=24).contains(&n))
                    .unwrap_or(false);
                let is_single = part.chars().count() == 1;
                if !is_fn && !is_single {
                    return None;
                }
                key = Some(upper);
            }
        }
    }

    // 至少一个修饰键：裸 F12 之类的按键要留给游戏 / 系统，不能霸占
    if !ctrl && !alt && !shift {
        return None;
    }
    let mut out = String::new();
    if ctrl {
        out.push_str("Ctrl+");
    }
    if alt {
        out.push_str("Alt+");
    }
    if shift {
        out.push_str("Shift+");
    }
    out.push_str(&key?);
    Some(out)
}

/// 默认启动页。选首页而不是 MOD 库：新用户第一次打开还没有库，落在空列表上
/// 不如落在「选游戏目录 / 建库」的引导页。
pub const DEFAULT_START_VIEW: &str = "home";

/// 启动页的可选值，同时也是命令层的白名单（认不出来的值一律回退首页）。
///
/// 工具箱拆成各子页签：落点是「工具箱 · 服务器」时直接进去看服务器，
/// 而不是先打开工具箱再让人自己点一下。设成「设置」没意义，所以不列。
/// 留着裸 `toolbox` 是为了兼容已经存过这个值的老配置。
/// 必须和前端 `src/nav.ts` 的 `START_VIEW_OPTIONS` 一一对应。
pub const START_VIEWS: [&str; 16] = [
    "home",
    "library",
    "workshop",
    "downloads",
    "toolbox",
    "toolbox:spray",
    "toolbox:vpk",
    "toolbox:vtf",
    "toolbox:crosshair",
    "toolbox:steamid",
    "toolbox:servers",
    "toolbox:vanilla",
    "toolbox:characters",
    "toolbox:soundcache",
    "toolbox:weaponres",
    "toolbox:smx",
];

/// 服务器页的筛选条件。
///
/// 单独抽一个结构体而不是四个顶层字段，是为了让「一套筛选」整体存整体取：
/// 以后再加维度（模式 / 密码）只往这里加字段，命令签名不用改。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ServerFilters {
    /// 地图名，空串表示全部（官方与第三方同名共存时按名字精确比）
    pub map: String,
    /// 人数：`any` / `empty` 无人游玩 / `has` 有人在玩 / `busy` 8 人以上 / `vacant` 有空位 / `full` 满员
    pub players: String,
    /// 延迟上限（毫秒）：`any` / `50` / `100` / `200`
    pub ping: String,
    /// VAC：`any` / `on` 仅 VAC / `off` 仅免 VAC
    pub vac: String,
}

impl Default for ServerFilters {
    fn default() -> Self {
        Self {
            map: String::new(),
            players: "any".to_string(),
            ping: "any".to_string(),
            vac: "any".to_string(),
        }
    }
}

impl ServerFilters {
    /// 把外部传进来的值洗成白名单里的那一套。
    ///
    /// 前端的选择项未必和后端同步（用户可能手改了 settings.json，或者降级回旧版本），
    /// 认不出来的一律落回「不限」——错的值会让前端把整个列表筛空，比丢一个筛选更烦人。
    pub fn cleaned(mut self) -> Self {
        self.map = self.map.trim().to_string();
        self.players = match self.players.trim() {
            "empty" | "has" | "busy" | "vacant" | "full" => self.players.trim().to_string(),
            _ => "any".to_string(),
        };
        self.ping = match self.ping.trim() {
            "50" | "100" | "200" => self.ping.trim().to_string(),
            _ => "any".to_string(),
        };
        self.vac = match self.vac.trim() {
            "on" | "off" => self.vac.trim().to_string(),
            _ => "any".to_string(),
        };
        self
    }
}

/// 封面填充方式：工坊 / MOD 卡片 / 表格行 / 详情抽屉各一份。
///
/// 四个位置用同一套取值（`cover` / `contain`），但默认值不一样 —— 各自沿用原本的手感：
/// - 工坊：`cover`（裁切填满）
/// - MOD 卡片：`contain`（16:9 格子里整张露出）
/// - 表格行：`cover`（34×34 的小方框里裁切）
/// - 详情抽屉：`cover`（16:9 大图裁切填满）
///
/// 旧配置里的 `auto` 没有白名单里了，读出来按各位置的默认值迁移。
///
/// 抽成结构体而不是四个顶层字段，理由和 [`ServerFilters`] 一样：一套设置整体存整体取。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct CoverFit {
    /// 创意工坊物品封面
    pub workshop: String,
    /// MOD 库卡片模式（大卡片 / 缩略图都算）
    pub card: String,
    /// MOD 库表格 / 列表模式的行内封面
    pub row: String,
    /// MOD 详情抽屉顶部的封面
    pub detail: String,
}

impl Default for CoverFit {
    fn default() -> Self {
        Self {
            workshop: COVER_FIT_COVER.to_string(),
            card: COVER_FIT_CONTAIN.to_string(),
            row: COVER_FIT_COVER.to_string(),
            detail: COVER_FIT_COVER.to_string(),
        }
    }
}

impl CoverFit {
    /// 白名单洗涤：手改错的、旧版本没有的值（包括旧版的 `auto`）一律回到该位置的默认值，
    /// 绝不会因为一个拼错的字符串让封面变成拉变形。
    pub fn cleaned(self) -> Self {
        fn pick(value: &str, fallback: &str) -> String {
            let value = value.trim().to_ascii_lowercase();
            if COVER_FITS.contains(&value.as_str()) {
                value
            } else {
                fallback.to_string()
            }
        }
        Self {
            workshop: pick(&self.workshop, COVER_FIT_COVER),
            card: pick(&self.card, COVER_FIT_CONTAIN),
            row: pick(&self.row, COVER_FIT_COVER),
            detail: pick(&self.detail, COVER_FIT_COVER),
        }
    }
}

/// 持久化到 `app_config_dir/settings.json`。
/// 全局代理模式：`none` 无代理直连 / `http` 手填 HTTP 代理。
///
/// 全局代理是兜底出口：非 Steam 请求走它；Steam 相关请求在 Steam 浏览加速开启且
/// 可用时优先走 Steam 浏览加速，不可用时回退到它。由 `Settings::proxy_mode` 持久化；
/// 老配置里没有这一项，读取时按 `proxy` 是否填写推断（见
/// `Settings::effective_proxy_mode`）。
///
/// `accel` 是旧版本「网络出口三选一」里的第三档，只用于读旧配置：
/// `sanitize` 会把它迁移成「全局代理无代理 + Steam 浏览加速开启」。
pub const PROXY_MODE_NONE: &str = "none";
pub const PROXY_MODE_HTTP: &str = "http";
pub const PROXY_MODE_ACCEL: &str = "accel";

/// 下载出口（只作用于拉取 MOD 文件的 `cdn.steamusercontent.com` 链路）：
/// - `follow`：跟随网络设置（Steam 浏览加速运行中 → 加速，否则全局 HTTP 代理，否则直连）
/// - `direct`：直连，既不套代理也不走 Steam 浏览加速
/// - `proxy`：固定走「网络设置」里保存的 HTTP 代理地址（不经过 Steam 浏览加速）
/// - `cdn`：IP 优选，直连并钉住测速最快的 CDN 节点（需要开启 IP 优选）
///
/// 接口 / 工坊页 / 列表 / 更新这些控制面链路始终只看全局网络设置，不受这里影响。
/// 存 String 不存枚举：坏值反序列化失败会拖垮整份 Settings。
pub const DOWNLOAD_EGRESS_FOLLOW: &str = "follow";
pub const DOWNLOAD_EGRESS_DIRECT: &str = "direct";
pub const DOWNLOAD_EGRESS_PROXY: &str = "proxy";
pub const DOWNLOAD_EGRESS_CDN: &str = "cdn";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    /// 游戏根目录（用户指定或自动探测后写回）
    pub game_dir: Option<String>,
    /// 目录来源：auto / manual / env
    pub game_dir_source: Option<String>,
    /// 游戏启动参数（Steam「启动选项」里那一串），例如 `-novid -console -windowed`。
    /// 存的是用户原文，空格已折叠成单个；空串表示不加参数。
    pub launch_options: String,
    /// 所有已注册的 MOD 库
    pub libraries: Vec<LibraryEntry>,
    /// 当前使用的库 id
    pub active_library_id: Option<String>,
    /// 访问 Steam 接口用的代理，例如 `http://127.0.0.1:7890`，为空表示直连
    pub proxy: Option<String>,
    /// 代理的 HTTP Basic 认证用户名（可空）。企业代理普遍要账号，
    /// 只填地址的话会在 CONNECT 上收到 407。
    pub proxy_username: Option<String>,
    /// 代理密码。这份配置和 `settings.json` 里的其它内容一样是**明文**存的，
    /// 界面上也直说了——本机配置没有可用的密钥环，不假装加密。
    pub proxy_password: Option<String>,
    /// 全局代理模式：`none` / `http`（见 [`PROXY_MODE_NONE`]）。
    ///
    /// 空串表示老配置（还没写过这一项），由 `effective_proxy_mode` 按 `proxy`
    /// 是否填写推断；旧版本存下的 `accel` 会在 `sanitize` 里迁移为
    /// `steam_accel = true` + `proxy_mode = none`。存 String 不存枚举：
    /// 枚举反序列化失败会让整份 Settings 落回 default。
    #[serde(default)]
    pub proxy_mode: String,
    /// 是否开启 Steam 浏览加速（原「本地加速」及旧界面名，仅作用于本程序内的网络请求）。
    ///
    /// 开启后，程序内与 Steam 相关的请求优先经本机回环加速代理转发（上游自动
    /// 使用 IP 优选的节点），不可用时回退到全局代理，全局代理未开启则直连；其他请求
    /// 始终走全局代理，未开启则直连。与全局代理相互独立，可同时开启。
    /// 开启时会自动打开 IP 优选（`ip_optimize`）并拉取节点。
    #[serde(default)]
    pub steam_accel: bool,
    /// 是否启用 IP 优选（独立开关）：开启后自动测速并维护 CDN 节点池。
    ///
    /// Steam 浏览加速与下载出口「IP 优选」都从这里获取 IP；开启 Steam 浏览加速
    /// 或把下载出口选成 IP 优选时会自动打开。关闭时依赖它的 Steam 浏览加速会
    /// 一并关闭，下载出口若为 IP 优选则切回「跟随网络设置」。
    #[serde(default)]
    pub ip_optimize: bool,
    /// Steam Web API Key（32 位十六进制），在 https://steamcommunity.com/dev/apikey 申请。
    /// **只在「自带 Key」模式下使用**：该模式下所有有 Key 版的请求都带它，
    /// 失败直接报错、不回退匿名；匿名模式下这一项会清空，不留残留。
    /// 和代理密码一样明文存在 settings.json 里，界面会照实说明。
    #[serde(default)]
    pub steam_api_key: Option<String>,
    /// 请求模式（[`REQUEST_MODE_ANONYMOUS`] / [`REQUEST_MODE_OWN_KEY`]）。
    /// 空串表示老配置还没迁移，由 `Settings::load` 按 Key 有无定模式。
    #[serde(default)]
    pub request_mode: String,
    /// 是否已经完成首次启动的模式选择。全新安装为 false，迁移的老配置一律 true。
    #[serde(default)]
    pub first_run_done: bool,
    /// 工坊浏览中转地址（Cloudflare Worker，代码在 `server-api/worker-query.js`）。
    ///
    /// 空串 = 用内置中转 [`DEFAULT_WORKSHOP_RELAY`]：漏写这一项、旧版本存成 `""`、
    /// 或者把输入框清空保存，都按「用内置中转」处理。直连 Steam 必须显式写
    /// [`WORKSHOP_RELAY_DIRECT`]（`"direct"`）——直连要自备 Web API Key，
    /// 不该是「地址忘了填」的默认结果。
    ///
    /// 存 String 不存 Option：空串和缺失走同一条语义，省掉一层 null 分支，
    /// 手改配置也只有一种写法。默认值在 `Settings::default()` 与这里的
    /// `#[serde(default = …)]` 两处都指向同一个常量。
    #[serde(default = "default_workshop_relay")]
    pub workshop_relay: String,
    /// 工坊下载的并发连接数（分块下载），1 表示单线程
    pub download_threads: u32,
    /// 分片策略：
    /// - `queue`：把文件切成小块排成队列，谁下完一块谁取下一块（抗慢连接）
    /// - `segmented`：开始时就按线程数把文件均分，一人一段下到底
    ///
    /// 存 String 不存 enum：枚举反序列化失败会让整份 Settings 落回 default。
    pub download_strategy: String,
    /// 小块队列的块大小（MB）。只对 `queue` 策略有效：块越小，慢连接拖住的
    /// 时间越短、进度条越细；但每块一次 HTTP 握手，太小反而会被请求开销吃掉。
    pub download_block_mb: u64,
    /// 同时下载的任务数（队列里并行跑几条）。和 `download_threads` 是两个维度：
    /// 前者是「一条任务开几路连接」，后者是「同时跑几条任务」。
    pub max_concurrent_downloads: u32,
    /// 下载完成后校验 VPK：目录树结构 + 逐文件 CRC32
    pub verify_downloads: bool,
    /// 老版本的「下载时使用代理」开关：只用于读旧配置，运行时一律看
    /// [`Settings::download_egress`]（由 `effective_download_egress` 推导）。
    /// `sanitize` 会把它同步成 `download_egress == "follow"`。
    pub download_via_proxy: bool,
    /// 老版本的「CDN 节点优选」开关：只用于读旧配置，同步为 `download_egress == "cdn"`。
    pub download_cdn_optimize: bool,
    /// 下载出口四档：`follow` / `direct` / `proxy` / `cdn`（见 [`DOWNLOAD_EGRESS_FOLLOW`]）。
    ///
    /// 空串表示老配置（字段缺失），由 [`Settings::effective_download_egress`] 按上面
    /// 两个老布尔推断；`sanitize` 会把规范值写回。
    pub download_egress: String,
    /// 手动指定 CDN 节点（`None` = 自动测速选优）。
    ///
    /// 填了它就只用它，不再测速——这是「优选结果也不好使」时的逃生口。
    /// 非法值 / 私网地址一律当作没填（见 `cdn_ip::normalize_ip`）。
    pub download_cdn_ip: Option<String>,
    /// 节流模式：当前网络是计费网络时，开始下载前弹窗让用户确认。
    ///
    /// 只拦「新任务进队」这一个动作，不会打断正在下载的任务。
    /// 判定见 [`crate::net_cost`]：Windows 的「按流量计费」标记 + 蜂窝网络。
    pub metered_guard: bool,
    /// 下载任务开始 / 完成 / 失败时，在桌面右下角弹一条提醒。
    /// 提醒是独立的小窗口，主窗口最小化或被浏览器挡住时也看得见。
    pub notifications: bool,
    /// 下载完成、MOD 写进库之后，自动把它**启用**（装进游戏 addons 并写
    /// `addonlist.txt`），省掉下完再回列表里一个个勾。
    ///
    /// 只作用于**这一条任务刚落盘的文件**，不会顺手把库里其它禁用的 MOD 也打开。
    /// 走的是和手动启用同一条路（`library_toggle`）：自建库按设置的落盘方式放进
    /// addons，游戏库只改 `addonlist.txt`。没设游戏目录时启用会失败，日志与桌面
    /// 提醒各留一条，下载本身不受影响。
    #[serde(default)]
    pub auto_enable_after_download: bool,
    /// 更新 MOD 时是否保留旧版本。
    ///
    /// 开启时，检查更新或手动下载同一 MOD 前会把已有的 `<id>.vpk` 改名成
    /// `<id>_v1.vpk` 留在库里，旧版默认禁用，方便回退；关闭时新版直接覆盖旧版，
    /// 不再保留副本。只影响之后加入队列的任务。
    #[serde(default = "default_true")]
    pub keep_old_version_on_update: bool,
    /// 安装到游戏 addons 的方式：`copy` / `hardlink` / `symlink`
    pub install_mode: String,
    /// 把游戏库的 `addonlist.txt` 设成只读。
    ///
    /// 游戏退出时会把内存里的 addon 列表整个重写一遍，用户在这里调好的加载顺序
    /// （谁先谁后）一关游戏就被冲掉；文件设成只读后游戏写不进去，顺序才能留住。
    /// 本应用自己写之前会临时解除只读，写完再恢复。
    pub addonlist_lock: bool,
    /// 标签显示语言：`zh`（中文） / `en`（原文）
    pub tag_lang: String,
    /// 标签来源：`workshop`（作者填的工坊标签） / `content`（按 vpk 内容分析）
    ///
    /// 两套标签都一直算、一直留着（内容标签在扫描时顺手算出来），这里只决定
    /// 列表里显示和筛选用哪一套——换回来不需要重新扫描。
    pub tag_source: String,
    /// MOD 标题与简介用哪一套文字：`zh`（中文） / `original`（原文）
    ///
    /// 两份都存在 `meta.json` 里（`title`/`description` 是原文，`cnTitle`/`desc`
    /// 是网页中文那份），这里只决定界面显示哪一套——切回来不需要重新扫描。
    /// 中文那份缺失时一律回落原文，不会显示空白。
    pub mod_text_lang: String,
    /// 服务器搜索默认区域：all / asia / eu / us-east / us-west / sa / au / me / af
    pub server_region: String,
    /// 服务器列表一页铺多少台；`0` 表示不分页（一次全挂进 DOM）。
    ///
    /// 中转固定给满一万条，全塞进 DOM 时滚动和筛选都会明显掉帧，所以默认 200、
    /// 点「再显示」续着来。想一眼看全的人可以设成 0，代价是这类大数据量机型
    /// 上滚动会变钝。
    #[serde(default = "default_server_page_size")]
    pub server_page_size: u32,
    /// 服务器页的筛选条件（地图 / 人数 / 延迟 / VAC），静默存盘，下次启动照旧
    pub server_filters: ServerFilters,
    /// 启动后默认打开哪个页面：home / library / workshop / downloads / toolbox / settings
    pub start_view: String,
    /// 点主窗口关闭按钮时的行为：`tray`（默认，收进托盘）/ `quit`（退出程序）。
    ///
    /// 存 String 不存 enum，和 `download_strategy` 同理：枚举反序列化失败会让整份
    /// Settings 落回 default，一个手改错的值不该带走其它配置。
    /// `quit` 也不是无条件的——真有下载在跑时，退出前会弹一次确认。
    pub close_behavior: String,
    /// 封面填充方式：工坊 / 卡片 / 表格 / 详情抽屉各一份，默认全 `auto`。
    pub cover_fit: CoverFit,
    /// 搜服务器时是否经上面那份 HTTP 代理出去。
    ///
    /// 列表统一从中转接口（HTTPS）取，中转那边自己出网，多数网络直连就够；
    /// 中转打不开（本地被墙 / DNS 污染）时把这个打开，请求改走本地代理。
    pub server_via_proxy: bool,
    /// 服务器屏蔽规则：命中的服务器不会出现在搜索结果里
    pub server_blocks: Vec<ServerBlock>,
    /// 手动拉黑的服务器地址（`ip:port`，也可以只写 IP 挡住该 IP 的所有端口）。
    ///
    /// 和「屏蔽规则」分两份存：规则管「这一类不要」（地址段 / 名字 / 地图），
    /// 拉黑管「这一台不要」。混在一张表里会让规则弹窗塞满单台条目，用户也分不清
    /// 「被规则连累的」和「我亲手禁的」。旧版本存在 `server_blocks` 里的
    /// `kind = "black"` 条目会在 `sanitize` 时搬过来。
    #[serde(default)]
    pub server_blacklist: Vec<String>,
    /// 收藏的服务器地址（`ip:port`），顺序即加入顺序
    pub favorite_servers: Vec<String>,
    /// 调试模式：额外开一个窗口实时显示后台日志
    pub debug_mode: bool,
    /// 侧栏底部是否常驻一枚帧率读数（排查掉帧 / 大列表滚动时用）。
    ///
    /// 纯诊断开关：它自己每 250ms 才结算一次，开销可以忽略；但会跟着截图、
    /// 录屏一起被拍进去，平时没必要一直挂着，所以默认关。
    pub show_fps: bool,
    /// 实验性功能：控制工具箱里「游戏路径」「人物资源」两页是否显示。
    ///
    /// 这两页要扫描整个官方游戏目录建索引，结果体量大、还在迭代，收在一个总开关
    /// 后面：关掉后页签直接不出现，游戏路径 / 人物资源的索引也不会被触发。默认开，
    /// 老配置缺这个字段时也按开处理，升级后页面不会突然消失。
    #[serde(default = "default_true")]
    pub experimental_features: bool,
    /// 切页动画效果：`parallax` / `rise` / `scale` / `blur` / `wipe`
    ///
    /// 存 String 不存 enum：枚举反序列化失败会让整份配置落回默认，
    /// 手改坏一个字段不该把库列表一起清掉。非法值在 `sanitize` 里回落默认。
    #[serde(default = "default_page_motion")]
    pub page_motion: String,
    /// 切页动画时长（毫秒）。只影响新页那一段，旧页一直是当场隐藏。
    #[serde(default = "default_page_motion_ms")]
    pub page_motion_ms: u32,
    /// 切页动画缓动：`standard` / `soft` / `decel` / `spring`
    #[serde(default = "default_page_motion_ease")]
    pub page_motion_ease: String,
    /// 启动后是否自动给「缺标题/标签」的工坊 MOD 补一遍工坊数据。
    ///
    /// 补一条要打两三次网络（物品接口 + 工坊网页 + 可能的作者 XML），
    /// 库里新下载几千个 MOD 时这一趟能跑几小时，日志里全是请求，
    /// 还容易撞上 Steam 的 429。关掉后只在右键「校验」时按单个 MOD 去拉。
    #[serde(default = "default_true")]
    pub auto_backfill_titles: bool,
    /// 批量操作前确认的阈值：检查更新 / 质检 / 冲突检测一次要处理的 MOD **超过**
    /// 这个数时，先弹窗问一句再开始；`0` 表示一律不问。
    ///
    /// 只在前端拦，后端照旧干活——这是个「手滑保护」，不是权限或配额，
    /// 不值得让每条命令都跟着它判断一次。改完立刻生效，不用重启。
    #[serde(default = "default_bulk_confirm_threshold")]
    pub bulk_confirm_threshold: u32,
    /// 接收哪个频道的更新：`stable` / `beta`
    #[serde(default = "default_update_channel")]
    pub update_channel: String,
    /// 启动后自动查一次更新
    #[serde(default = "default_true")]
    pub auto_check_update: bool,
    /// `latest.json` 的地址；留空时用内置默认（GitHub 原始线路，失败自动回退中转）
    #[serde(default = "default_update_url")]
    pub update_url: String,
    /// 更新线路：空 = 自动（原始线路优先，失败依次回退中转）；否则是某条线路的
    /// id（`direct` / 中转域名如 `gh-proxy.com` / `jsdelivr` / `custom`），只用那一条
    #[serde(default)]
    pub update_line: String,
    /// 打开 / 关闭调试窗口的快捷键（默认 `Ctrl+F12`）
    ///
    /// 只在程序窗口有焦点时生效——不注册成系统级全局热键，免得在别的游戏／
    /// 编辑器里误触。
    #[serde(default = "default_debug_shortcut")]
    pub debug_shortcut: String,
    pub last_scan_at: Option<u64>,
    pub last_scan_count: Option<usize>,
    /// 主窗口上次的位置和大小（物理像素）。
    ///
    /// 只为了少拖一次：多显示器用户每次启动都回到 `center: true` 的那个屏幕中间，
    /// 是有成本的。恢复前会校验坐标是否还落在某个显示器上——拔掉外接屏之后旧坐标
    /// 可能完全在屏幕外，那种情况回落到配置里的默认居中。
    pub window_state: Option<WindowState>,
}

/// 主窗口的位置与尺寸，单位是物理像素（`outer_position` / `inner_size` 的口径）。
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WindowState {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    /// 上次是不是最大化。最大化时上面的 `x/y/width/height` 记的是最大化**之前**那一份，
    /// 这样用户下次取消最大化还能回到原来的大小，而不是被撑成整屏。
    #[serde(default)]
    pub maximized: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            game_dir: None,
            game_dir_source: None,
            launch_options: String::new(),
            libraries: Vec::new(),
            active_library_id: None,
            proxy: None,
            proxy_username: None,
            proxy_password: None,
            proxy_mode: PROXY_MODE_NONE.to_string(),
            steam_accel: false,
            ip_optimize: false,
            steam_api_key: None,
            request_mode: REQUEST_MODE_UNSET.to_string(),
            first_run_done: false,
            workshop_relay: DEFAULT_WORKSHOP_RELAY.to_string(),
            download_threads: DEFAULT_DOWNLOAD_THREADS,
            download_strategy: DEFAULT_DOWNLOAD_STRATEGY.to_string(),
            download_block_mb: DEFAULT_DOWNLOAD_BLOCK_MB,
            max_concurrent_downloads: DEFAULT_CONCURRENT_DOWNLOADS,
            verify_downloads: true,
            download_via_proxy: true,
            // 需要用户主动打开：默认走系统 DNS，行为和不加这个功能时完全一致
            download_cdn_optimize: false,
            download_egress: DOWNLOAD_EGRESS_FOLLOW.to_string(),
            metered_guard: false,
            download_cdn_ip: None,
            notifications: true,
            // 自动启用会往游戏 addons 里搬文件（复制模式下占空间），默认不替用户做决定
            auto_enable_after_download: false,
            // 保留旧版是原来的行为：更新失败或新版不兼容时还能切回去
            keep_old_version_on_update: true,
            install_mode: DEFAULT_INSTALL_MODE.to_string(),
            // 保存过加载顺序的用户基本都是冲着「别被游戏改回去」来的，默认就锁
            addonlist_lock: true,
            tag_lang: "zh".to_string(),
            tag_source: "workshop".to_string(),
            // 库里绝大多数是中文玩家，默认看中文那份；没有中文时各处都会回落原文
            mod_text_lang: "zh".to_string(),
            server_region: "asia".to_string(),
            server_page_size: DEFAULT_SERVER_PAGE_SIZE,
            server_filters: ServerFilters::default(),
            start_view: DEFAULT_START_VIEW.to_string(),
            close_behavior: CLOSE_BEHAVIOR_TRAY.to_string(),
            cover_fit: CoverFit::default(),
            server_via_proxy: true,
            server_blocks: Vec::new(),
            server_blacklist: Vec::new(),
            favorite_servers: Vec::new(),
            debug_mode: false,
            show_fps: false,
            experimental_features: true,
            page_motion: DEFAULT_PAGE_MOTION.to_string(),
            page_motion_ms: DEFAULT_PAGE_MOTION_MS,
            page_motion_ease: DEFAULT_PAGE_MOTION_EASE.to_string(),
            auto_backfill_titles: true,
            bulk_confirm_threshold: DEFAULT_BULK_CONFIRM_THRESHOLD,
            debug_shortcut: default_debug_shortcut(),
            update_channel: default_update_channel(),
            auto_check_update: true,
            update_url: default_update_url(),
            update_line: String::new(),
            last_scan_at: None,
            last_scan_count: None,
            window_state: None,
        }
    }
}

/// 实测 4 并发在 Steam CDN 上比 1 路快 2~3 倍，继续加到 8 路反而因为
/// 单连接限速和握手开销略微变慢，所以默认 4。
pub const DEFAULT_DOWNLOAD_THREADS: u32 = 4;
pub const MAX_DOWNLOAD_THREADS: u32 = 16;

/// 切页动画的可选效果。取值同时也是前端 `data-page-motion` 的属性值，
/// 所以两边拼错一个字母就是「动画不播」，改动时记得一起改。
///
/// - `parallax` 视差推进：新页从侧面推进，纵向不动
/// - `rise` 上浮淡入：12px 往上浮，最轻
/// - `scale` 缩放落定：0.982 → 1，像一张纸落到桌上（默认）
/// - `blur` 模糊消散：从 10px 模糊里对出来，质感强但每帧重绘
/// - `wipe` 遮罩擦入：clip-path 从左往右摆出来
pub const PAGE_MOTION_EFFECTS: [&str; 5] = ["parallax", "rise", "scale", "blur", "wipe"];
pub const DEFAULT_PAGE_MOTION: &str = "scale";
pub const DEFAULT_PAGE_MOTION_MS: u32 = 260;
/// 时长是连续量，手改配置时夹到边界就行（不像块大小那样有固定档位）
pub const PAGE_MOTION_MS_MIN: u32 = 100;
pub const PAGE_MOTION_MS_MAX: u32 = 600;
pub const PAGE_MOTION_EASES: [&str; 4] = ["standard", "soft", "decel", "spring"];
pub const DEFAULT_PAGE_MOTION_EASE: &str = "standard";

/// 分片策略默认值：小块队列。
///
/// 均分区间看起来更整齐（界面上每段正好一条线程），但 Steam CDN 各连接的快慢
/// 能差几倍，一条慢连接会把整轮拖成两三倍时长；队列策略下慢连接只拖住手里那一块。
pub const DEFAULT_DOWNLOAD_STRATEGY: &str = "queue";

/// 分片策略的白名单（认不出来的值一律当队列）。
pub const DOWNLOAD_STRATEGIES: [&str; 2] = ["queue", "segmented"];

/// 小块队列可选的块大小（MB）。
pub const DOWNLOAD_BLOCK_CHOICES: [u64; 5] = [1, 2, 4, 8, 16];
/// 默认 8 MB：4 线程时前 4 块正好 32 MB，进度条上一眼能看出几条连接在跑。
pub const DEFAULT_DOWNLOAD_BLOCK_MB: u64 = 8;

/// 同时下载的任务数。单条任务已经用多线程把带宽吃满，任务级并发主要是
/// 让一堆小 MOD 不用一个个排队；开太多会互相抢带宽，所以上限给 5。
pub const DEFAULT_CONCURRENT_DOWNLOADS: u32 = 2;
pub const MAX_CONCURRENT_DOWNLOADS: u32 = 5;

/// 点主窗口关闭按钮时的行为：收进托盘（默认）。
///
/// 托盘那套「关了还在跑」是下载队列、深链监听这些后台活的基础，所以默认不动。
/// 但只留一个出口也有代价：用户想退的时候得先想起来「右键托盘」，
/// 找不到就一直挂着进程。给它一个选项，默认仍是收进托盘。
pub const CLOSE_BEHAVIOR_TRAY: &str = "tray";
/// 点主窗口关闭按钮时的行为：直接退出程序。
pub const CLOSE_BEHAVIOR_QUIT: &str = "quit";
/// 关闭行为的白名单，认不出来的值一律当「收进托盘」。
pub const CLOSE_BEHAVIORS: [&str; 2] = [CLOSE_BEHAVIOR_TRAY, CLOSE_BEHAVIOR_QUIT];

/// 封面填充方式：裁切填满格子，可能切掉图片边缘。
/// （旧版本还有一个 `auto`，现在已不在白名单里，读到时按各位置默认值迁移。）
pub const COVER_FIT_COVER: &str = "cover";
/// 封面填充方式：整张显示；工坊封面垫同图模糊底图，其它位置留底色。
pub const COVER_FIT_CONTAIN: &str = "contain";
/// 封面填充方式的白名单，认不出来一律回落该位置的默认值。
pub const COVER_FITS: [&str; 2] = [COVER_FIT_COVER, COVER_FIT_CONTAIN];
/// 封面填充方式作用的四个位置，和 [`CoverFit`] 的字段一一对应。
pub const COVER_FIT_SLOTS: [&str; 4] = ["workshop", "card", "row", "detail"];

/// 安装到游戏 addons 的默认方式。
///
/// 默认硬链接：不额外占空间，库里删掉文件游戏里那份还在（同一份数据两个名字），
/// 比复制省一次全量拷贝。跨盘/文件系统不支持时自动回退复制。
pub const DEFAULT_INSTALL_MODE: &str = "hardlink";

/// 「安装到游戏」的方式。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum InstallMode {
    /// 真复制：两份独立文件，最稳，但要占双份空间
    Copy,
    /// 硬链接：同一份数据两个名字，同卷才成立，不占额外空间
    Hardlink,
    /// 符号链接：指向库里的文件，Windows 需要管理员/开发者模式，游戏能直接读
    Symlink,
}

impl InstallMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Copy => "copy",
            Self::Hardlink => "hardlink",
            Self::Symlink => "symlink",
        }
    }

    /// 从配置里的字符串还原，认不出来的一律回退默认（老配置/手改坏的值）
    pub fn parse(value: &str) -> Self {
        match value.trim().to_ascii_lowercase().as_str() {
            "copy" => Self::Copy,
            "symlink" => Self::Symlink,
            _ => Self::Hardlink,
        }
    }
}

impl Settings {
    pub fn load(path: &Path) -> Self {
        let Ok(text) = std::fs::read_to_string(path) else {
            // 全新安装：模式还没选，首启弹窗要弹
            return Self::default();
        };
        let mut settings: Self = match serde_json::from_str(&text) {
            Ok(parsed) => parsed,
            Err(err) => {
                // 这份文件里装着库列表、游戏目录、代理账号、用户自己的 API Key——
                // 解析失败直接回落默认，用户看到的就是「库全没了」且毫无提示。
                // 所以先把坏文件改名留档（事后能捞数据），再试上一份好数据的备份。
                crate::logs::warn(
                    "settings",
                    format!("配置解析失败（{err}），尝试用备份恢复：{}", path.display()),
                );
                let broken = crate::fsx::quarantine(path);
                if let Some(broken) = &broken {
                    crate::logs::warn("settings", format!("坏配置已留档：{}", broken.display()));
                }
                let backup = crate::fsx::backup_path(path);
                match std::fs::read_to_string(&backup)
                    .ok()
                    .and_then(|text| serde_json::from_str::<Self>(&text).ok())
                {
                    Some(recovered) => {
                        crate::logs::info(
                            "settings",
                            format!("已从备份恢复配置：{}", backup.display()),
                        );
                        recovered
                    }
                    None => Self::default(),
                }
            }
        };
        // 手改配置文件是支持的路子（设置页崩了、批量改路径），所以读进来先收口一次：
        // 前端的高亮、后端的切块都按内存里这份走，只在一个地方修正就够了。
        settings.sanitize();
        // 迁移只在这里做，不能放进 sanitize()：只有 read_to_string 成功才说明是
        // 老配置升级，全新安装得保留 first_run_done = false 让首启弹窗出来。
        if !REQUEST_MODES.contains(&settings.request_mode.as_str()) {
            settings.request_mode = if settings.steam_api_key().is_some() {
                REQUEST_MODE_OWN_KEY
            } else {
                REQUEST_MODE_ANONYMOUS
            }
            .to_string();
            settings.first_run_done = true;
        }
        settings
    }

    /// 手改配置留下的非法值在这里收口。
    ///
    /// 只处理有明确白名单的项：值不合法时**回落默认**，
    /// 而不是夹到边界——1 MB 和 16 MB 都是用户选不到的档位，夹过去只是把
    /// 「配置写错了」变成一个看不出哪错了的怪状态。
    fn sanitize(&mut self) {
        if !DOWNLOAD_BLOCK_CHOICES.contains(&self.download_block_mb) {
            self.download_block_mb = DEFAULT_DOWNLOAD_BLOCK_MB;
        }
        // 手填的节点：私网 / 回环 / fake-ip 一律清掉，回到自动测速
        self.download_cdn_ip = self
            .download_cdn_ip
            .as_deref()
            .and_then(crate::cdn_ip::normalize_ip);

        // 请求模式：坏值收敛成「未迁移」，交给 load 按 Key 有无定模式；
        // 这里不能置 first_run_done，否则老配置升级也会弹首启框
        if !REQUEST_MODES.contains(&self.request_mode.as_str()) {
            self.request_mode = REQUEST_MODE_UNSET.to_string();
        }

        // 关闭按钮行为：白名单，认不出来（手改错 / 老版本没这一项）一律收进托盘
        if !CLOSE_BEHAVIORS.contains(&self.close_behavior.as_str()) {
            self.close_behavior = CLOSE_BEHAVIOR_TRAY.to_string();
        }

        // 网络设置：老配置没有这一项，按有没有手填代理推断后写回规范值。
        // 旧版本第三档 `accel`（原「本地加速」）迁移成「Steam 浏览加速开启 + 全局代理无代理」，
        // 之前存着的代理地址保留，之后切回 HTTP 代理时还能直接用。
        if self.proxy_mode.trim() == PROXY_MODE_ACCEL {
            self.steam_accel = true;
            self.proxy_mode = PROXY_MODE_NONE.to_string();
        }
        let mode = self.effective_proxy_mode();
        self.proxy_mode = mode.to_string();

        // 下载出口：老配置只有两个布尔，迁移成四档并回写老布尔保持同步
        let download_egress = self.effective_download_egress();
        self.set_download_egress(download_egress);
        // IP 优选是 Steam 浏览加速与下载出口「IP 优选」的共同来源：
        // 旧配置里只要开过加速或选了 IP 优选，就把独立开关补成开启。
        if self.steam_accel {
            self.ip_optimize = true;
        }

        // 封面填充方式：四份都是白名单，认不出来回落 auto
        self.cover_fit = self.cover_fit.clone().cleaned();

        // 切页动画：效果和缓动是白名单（认不出来回落默认），时长是连续量（夹到边界）
        if !PAGE_MOTION_EFFECTS.contains(&self.page_motion.as_str()) {
            self.page_motion = DEFAULT_PAGE_MOTION.to_string();
        }
        if !PAGE_MOTION_EASES.contains(&self.page_motion_ease.as_str()) {
            self.page_motion_ease = DEFAULT_PAGE_MOTION_EASE.to_string();
        }
        self.page_motion_ms = self
            .page_motion_ms
            .clamp(PAGE_MOTION_MS_MIN, PAGE_MOTION_MS_MAX);

        // 黑名单：去空白、按小写去重、最多 2000 台（比规则上限宽松，拉黑是逐台加的）
        let mut seen = std::collections::HashSet::new();
        self.server_blacklist = self
            .server_blacklist
            .iter()
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty() && seen.insert(value.to_ascii_lowercase()))
            .take(2000)
            .collect();

        // 旧版本把「手动拉黑」也存在规则表里（kind = "black"）。现在黑名单单独一份，
        // 读盘时搬过去并从规则里移走，升级后「规则」弹窗里不会再冒出一堆单台条目。
        if self.server_blocks.iter().any(|block| block.kind() == "black") {
            let mut moved = Vec::new();
            self.server_blocks.retain(|block| {
                if block.kind() == "black" {
                    moved.push(block.value.clone());
                    false
                } else {
                    true
                }
            });
            for value in moved {
                let value = value.trim().to_string();
                if value.is_empty() {
                    continue;
                }
                if self
                    .server_blacklist
                    .iter()
                    .any(|saved| saved.eq_ignore_ascii_case(&value))
                {
                    continue;
                }
                self.server_blacklist.push(value);
            }
        }
    }

    /// 落盘：先把上一份好配置留成 `.bak`，再原子替换当前文件。
    ///
    /// 顺序不能反——先替换后备份的话，替换成功、备份失败就永远没有可恢复的上一份了。
    /// 备份只在旧文件**确实能解析**时才写：否则读到一个坏文件会把好不容易攒下的
    /// 好备份也盖成坏的。
    pub fn save(&self, path: &Path) -> AppResult<()> {
        let text = serde_json::to_string_pretty(self)
            .map_err(|e| crate::error::AppError::other(format!("配置序列化失败: {e}")))?;
        if let Ok(current) = std::fs::read_to_string(path) {
            if serde_json::from_str::<Self>(&current).is_ok() {
                let _ = crate::fsx::write_atomic(
                    &crate::fsx::backup_path(path),
                    current.as_bytes(),
                );
            }
        }
        crate::fsx::write_atomic(path, text.as_bytes())?;
        Ok(())
    }

    pub fn library(&self, id: &str) -> Option<&LibraryEntry> {
        self.libraries.iter().find(|l| l.id == id)
    }

    /// 实际生效的全局代理模式：`none` / `http`。
    ///
    /// `proxy_mode` 为空或认不出来的值（老配置、手改配置文件）按有没有填
    /// 代理地址推断；旧值 `accel` 按无代理处理（`sanitize` 会把它迁移成
    /// `steam_accel = true`）。`sanitize` 会把结果写回字段。
    pub fn effective_proxy_mode(&self) -> &'static str {
        match self.proxy_mode.trim() {
            PROXY_MODE_HTTP => PROXY_MODE_HTTP,
            PROXY_MODE_NONE | PROXY_MODE_ACCEL => PROXY_MODE_NONE,
            _ if self
                .proxy
                .as_deref()
                .map(|s| !s.trim().is_empty())
                .unwrap_or(false) =>
            {
                PROXY_MODE_HTTP
            }
            _ => PROXY_MODE_NONE,
        }
    }

    /// 实际生效的下载出口：`follow` / `direct` / `proxy` / `cdn`。
    ///
    /// `download_egress` 为空或认不出来的值（老配置、手改文件）按两个老布尔推断：
    /// 旧版同时打开「下载用代理」和「节点优选」时，走代理时钉 IP 本来就不生效，
    /// 实际行为是经代理（follow），迁移保持同一行为。
    pub fn effective_download_egress(&self) -> &'static str {
        match self.download_egress.as_str() {
            DOWNLOAD_EGRESS_FOLLOW => DOWNLOAD_EGRESS_FOLLOW,
            DOWNLOAD_EGRESS_DIRECT => DOWNLOAD_EGRESS_DIRECT,
            DOWNLOAD_EGRESS_PROXY => DOWNLOAD_EGRESS_PROXY,
            DOWNLOAD_EGRESS_CDN => DOWNLOAD_EGRESS_CDN,
            _ if self.download_cdn_optimize && !self.download_via_proxy => DOWNLOAD_EGRESS_CDN,
            _ if !self.download_via_proxy => DOWNLOAD_EGRESS_DIRECT,
            _ => DOWNLOAD_EGRESS_FOLLOW,
        }
    }

    /// 把下载出口写成规范值，并同步两个老布尔（兼容旧版本读到的配置）。
    /// 选成 `cdn`（IP 优选）时顺带打开独立开关 `ip_optimize`，保证有节点池可用。
    /// 传入未知值返回 `false`，不改动任何字段。
    pub fn set_download_egress(&mut self, mode: &str) -> bool {
        let canonical = match mode {
            DOWNLOAD_EGRESS_FOLLOW => DOWNLOAD_EGRESS_FOLLOW,
            DOWNLOAD_EGRESS_DIRECT => DOWNLOAD_EGRESS_DIRECT,
            DOWNLOAD_EGRESS_PROXY => DOWNLOAD_EGRESS_PROXY,
            DOWNLOAD_EGRESS_CDN => DOWNLOAD_EGRESS_CDN,
            _ => return false,
        };
        self.download_egress = canonical.to_string();
        self.download_via_proxy = matches!(canonical, DOWNLOAD_EGRESS_FOLLOW | DOWNLOAD_EGRESS_PROXY);
        self.download_cdn_optimize = canonical == DOWNLOAD_EGRESS_CDN;
        if canonical == DOWNLOAD_EGRESS_CDN {
            self.ip_optimize = true;
        }
        true
    }

    /// 真正交给 ureq 的代理地址：把账号密码塞进 URL 的 userinfo 段。
    ///
    /// ureq 2.x 的 `Proxy` 字段是 crate 内可见的，外面没法设账号，只能拼成
    /// `http://user:pass@host:port` 再让它自己拆。几个必须踩准的点：
    /// - 地址里没写协议时补 `http://`，否则 `127.0.0.1:7897` 拼出来会变成
    ///   `user:pass@"127.0.0.1:7897"` 这种没有 host 的东西；
    /// - 密码里带 `@` 是安全的（ureq 用 `rsplitn(2, '@')` 取最后一个），
    ///   带 `:` 也安全（它用小写 `splitn(2, ':')`，密码里剩下的冒号原样保留）；
    /// - 用户自己在地址里填了 `user:pass@` 时**不再叠加**，以他填的为准。
    pub fn proxy_url(&self) -> Option<String> {
        // 只有全局代理选了 HTTP 代理才把地址交给客户端；无代理一律不经过这里。
        // Steam 浏览加速是否优先于它由调用方（egress / 代理选择）决定。
        if self.effective_proxy_mode() != PROXY_MODE_HTTP {
            return None;
        }
        self.saved_proxy_url()
    }

    /// 已保存的 HTTP 代理地址（带账号密码），不看全局代理当前选的是无代理还是 HTTP。
    ///
    /// 下载出口选「代理」时用这一份：用户显式要求下载走代理，即使全局代理选了
    /// 「无代理」，之前填好的地址仍然可以单独给下载用。
    pub fn saved_proxy_url(&self) -> Option<String> {
        let raw = self.proxy.as_deref().map(str::trim).filter(|s| !s.is_empty())?;
        let user = self
            .proxy_username
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let Some(user) = user else {
            return Some(raw.to_string());
        };
        let (scheme, rest) = match raw.split_once("://") {
            Some((scheme, rest)) => (scheme, rest.trim_end_matches('/')),
            None => ("http", raw),
        };
        // 地址里已经有账号了，别覆盖用户的写法
        if rest.contains('@') {
            return Some(format!("{scheme}://{rest}"));
        }
        let password = self.proxy_password.as_deref().unwrap_or("");
        Some(format!("{scheme}://{user}:{password}@{rest}"))
    }

    /// 自建库。**所有「MOD 库列表 / 当前库 / 回退」都只看这个集合**。
    ///
    /// 游戏库（addons）虽然也挂在 `libraries` 里，但它不是工作库：只用来读
    /// addons、写 addonlist.txt、给自建库的 MOD 建链接。把它算进 MOD 库列表，
    /// 用户就会以为「点一下就选好了」，结果 MOD 直接落进游戏目录。
    pub fn folder_libraries(&self) -> impl Iterator<Item = &LibraryEntry> {
        self.libraries
            .iter()
            .filter(|l| l.kind == LibraryKind::Folder)
    }

    /// 当前 MOD 库。**只可能是自建库**。
    ///
    /// 游戏目录（addons）不是工作库：它只用来读 addons、写 addonlist.txt、给自建库
    /// 里的 MOD 建链接。把 MOD 直接丢进 addons 会让「哪个是原版、哪个是下载的」彻底
    /// 混在一起，也没法整库迁移。老配置里 active 指向游戏库时，这里按「没有库」
    /// 处理（`active_library_id` 会在 bootstrap 里一并纠正），逼出新建引导。
    pub fn active_library(&self) -> Option<&LibraryEntry> {
        self.active_library_id
            .as_deref()
            .and_then(|id| self.folder_libraries().find(|l| l.id == id))
            .or_else(|| self.folder_libraries().next())
    }

    /// 校验 Steam Web API Key 的格式。Steam 发的就是 32 位十六进制，
    /// 粘错（少一位、带引号、粘进整条 URL）在保存时挡住，别等请求 403 才发现。
    pub fn check_steam_key(raw: &str) -> Option<String> {
        let key = raw.trim().trim_matches('"').trim();
        if key.is_empty() {
            return None;
        }
        if key.len() != 32 || !key.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        Some(key.to_ascii_lowercase())
    }

    /// 自填的 Key，格式不对或空串一律按没配处理。
    ///
    /// **仅自带 Key 模式使用**：调用方必须按模式处理 `None`/失败并明确报错，
    /// 不能静默退回匿名接口（那是首启时就选好的另一种模式）。
    pub fn steam_api_key(&self) -> Option<String> {
        self.steam_api_key
            .as_deref()
            .and_then(Self::check_steam_key)
    }

    /// 生效的请求模式；老配置/手改坏值按「有没有有效 Key」推导。
    pub fn request_mode(&self) -> &'static str {
        match self.request_mode.trim() {
            REQUEST_MODE_OWN_KEY => REQUEST_MODE_OWN_KEY,
            REQUEST_MODE_ANONYMOUS => REQUEST_MODE_ANONYMOUS,
            _ => {
                if self.steam_api_key().is_some() {
                    REQUEST_MODE_OWN_KEY
                } else {
                    REQUEST_MODE_ANONYMOUS
                }
            }
        }
    }

    pub fn is_own_key(&self) -> bool {
        self.request_mode() == REQUEST_MODE_OWN_KEY
    }

    /// 匿名模式实际用的中转地址。
    ///
    /// `workshop_relay()` 用 `None` 表示老配置的 `direct` 哨兵；匿名模式下
    /// 那个值没有意义（没有 Key 就直连不了），统一回落到内置中转。
    pub fn effective_relay(&self) -> String {
        self.workshop_relay()
            .unwrap_or_else(|| DEFAULT_WORKSHOP_RELAY.to_string())
    }

    /// 工坊浏览中转地址（已规范化）：`None` = 直连 Steam。
    ///
    /// 空串一律回落到内置中转 [`DEFAULT_WORKSHOP_RELAY`]——配置里漏写、旧版本存成
    /// `""`、用户把地址清空保存，都不该把浏览页丢进「必须自备 API Key」的状态。
    /// 直连只能显式写 [`WORKSHOP_RELAY_DIRECT`]。
    ///
    /// 只认 http(s)，并去掉末尾斜杠——客户端拼的是 `{relay}/query?...`，
    /// 用户从浏览器地址栏复制时常常会带一个尾巴，带着就会拼出 `//query`。
    /// 写了别的一律也回落到内置中转，不报错：这里不是致命配置，
    /// 让浏览页因为一个多余的空格打不开才更糟。
    pub fn workshop_relay(&self) -> Option<String> {
        let raw = self.workshop_relay.trim().trim_end_matches('/');
        if raw.eq_ignore_ascii_case(WORKSHOP_RELAY_DIRECT) {
            return None;
        }
        let lower = raw.to_ascii_lowercase();
        if lower.starts_with("http://") || lower.starts_with("https://") {
            Some(raw.to_string())
        } else {
            Some(DEFAULT_WORKSHOP_RELAY.to_string())
        }
    }

    /// 并发下载数，越界的旧配置一律夹回安全范围。
    pub fn download_threads(&self) -> u32 {
        self.download_threads.clamp(1, MAX_DOWNLOAD_THREADS)
    }

    /// 同时下载的任务数，同样做一次夹取。
    pub fn max_concurrent_downloads(&self) -> u32 {
        self.max_concurrent_downloads
            .clamp(1, MAX_CONCURRENT_DOWNLOADS)
    }

    /// 更新频道；认不出来的一律当稳定版
    pub fn update_channel(&self) -> &'static str {
        match self.update_channel.trim().to_ascii_lowercase().as_str() {
            "beta" => "beta",
            _ => "stable",
        }
    }

    /// 更新地址；没填（或还留着旧版内置 Worker 地址）就用默认的 GitHub 原始线路
    pub fn update_url(&self) -> String {
        let raw = self.update_url.trim();
        if raw.is_empty() || raw == crate::update::LEGACY_UPDATE_URL {
            crate::update::DEFAULT_UPDATE_URL.to_string()
        } else {
            raw.to_string()
        }
    }

    /// 手工指定的更新线路 id；没指定或值不合法（非法字符 / 过长）时返回 None → 自动
    pub fn update_line(&self) -> Option<String> {
        let raw = self.update_line.trim().to_ascii_lowercase();
        if raw.is_empty()
            || raw.len() > 64
            || !raw
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-' || b == b'_')
        {
            return None;
        }
        Some(raw)
    }

    /// 「安装到游戏」的方式；值不合法时按默认处理，不会让整个配置反序列化失败。
    pub fn install_mode(&self) -> InstallMode {
        InstallMode::parse(&self.install_mode)
    }
}

#[cfg(test)]
mod settings_tests {
    use super::{ServerBlock, Settings, DEFAULT_DOWNLOAD_BLOCK_MB};

    /// 老配置只有两个布尔：迁移成四档时必须保持原来的实际行为
    /// （旧版两个都开时走代理，优选被抑制 → follow），并同步回两个老布尔。
    #[test]
    fn migrates_legacy_download_switches_to_egress() {
        let cases = [
            (true, false, super::DOWNLOAD_EGRESS_FOLLOW),
            (false, false, super::DOWNLOAD_EGRESS_DIRECT),
            (false, true, super::DOWNLOAD_EGRESS_CDN),
            (true, true, super::DOWNLOAD_EGRESS_FOLLOW),
        ];
        for (via_proxy, optimize, want) in cases {
            let mut s = Settings {
                download_egress: String::new(),
                download_via_proxy: via_proxy,
                download_cdn_optimize: optimize,
                ..Default::default()
            };
            assert_eq!(s.effective_download_egress(), want, "via={via_proxy} opt={optimize}");
            s.sanitize();
            assert_eq!(s.download_egress, want);
            assert_eq!(
                s.download_via_proxy,
                want == super::DOWNLOAD_EGRESS_FOLLOW || want == super::DOWNLOAD_EGRESS_PROXY
            );
            assert_eq!(s.download_cdn_optimize, want == super::DOWNLOAD_EGRESS_CDN);
            assert_eq!(s.ip_optimize, want == super::DOWNLOAD_EGRESS_CDN, "IP 优选出口要补开开关");
        }
    }

    /// 旧版只开了 Steam 浏览加速 / IP 优选出口：读盘时独立开关自动补成开启。
    #[test]
    fn migrates_ip_optimize_for_legacy_accel_and_cdn_egress() {
        let mut accel = Settings {
            steam_accel: true,
            ip_optimize: false,
            ..Default::default()
        };
        accel.sanitize();
        assert!(accel.ip_optimize, "开着 Steam 浏览加速的老配置要自动打开 IP 优选");

        let mut cdn = Settings {
            download_egress: super::DOWNLOAD_EGRESS_CDN.to_string(),
            ip_optimize: false,
            ..Default::default()
        };
        cdn.sanitize();
        assert!(cdn.ip_optimize, "下载出口是 IP 优选时开关必须开启");
    }

    /// 旧版「网络出口三选一」里的 `accel`：读盘迁移成「Steam 浏览加速开启 + 全局代理无代理」，
    /// 已保存的代理地址保留但不再生效；同时 `proxy_mode == "http"` 的老配置保持 HTTP 代理、
    /// Steam 浏览加速关闭。
    #[test]
    fn migrates_legacy_proxy_modes() {
        let mut legacy_accel = Settings {
            proxy_mode: super::PROXY_MODE_ACCEL.to_string(),
            proxy: Some("http://127.0.0.1:7890".to_string()),
            ..Default::default()
        };
        legacy_accel.sanitize();
        assert!(legacy_accel.steam_accel, "旧 accel 模式应迁移为开启 Steam 浏览加速");
        assert_eq!(legacy_accel.proxy_mode, super::PROXY_MODE_NONE);
        assert_eq!(legacy_accel.effective_proxy_mode(), super::PROXY_MODE_NONE);
        assert_eq!(
            legacy_accel.proxy.as_deref(),
            Some("http://127.0.0.1:7890"),
            "代理地址保留，切回 HTTP 代理时不用重填"
        );

        let mut http = Settings {
            proxy_mode: super::PROXY_MODE_HTTP.to_string(),
            proxy: Some("http://127.0.0.1:7890".to_string()),
            ..Default::default()
        };
        http.sanitize();
        assert_eq!(http.proxy_mode, super::PROXY_MODE_HTTP);
        assert!(!http.steam_accel);
        assert_eq!(
            http.proxy_url().as_deref(),
            Some("http://127.0.0.1:7890"),
            "HTTP 代理照常交给客户端"
        );

        let mut both = Settings {
            proxy_mode: super::PROXY_MODE_HTTP.to_string(),
            proxy: Some("127.0.0.1:7890".to_string()),
            steam_accel: true,
            ..Default::default()
        };
        both.sanitize();
        assert_eq!(both.proxy_mode, super::PROXY_MODE_HTTP);
        assert!(both.steam_accel, "全局代理与 Steam 浏览加速相互独立，可同时开启");
    }

    #[test]
    fn download_egress_setter_rejects_unknown() {
        let mut s = Settings::default();
        assert!(s.set_download_egress(super::DOWNLOAD_EGRESS_CDN));
        assert_eq!(s.effective_download_egress(), super::DOWNLOAD_EGRESS_CDN);
        assert!(s.download_cdn_optimize);
        assert!(s.ip_optimize, "选 IP 优选会自动打开开关");
        assert!(!s.download_via_proxy);
        assert!(s.set_download_egress(super::DOWNLOAD_EGRESS_PROXY));
        assert_eq!(s.effective_download_egress(), super::DOWNLOAD_EGRESS_PROXY);
        assert!(s.download_via_proxy, "旧字段把代理档也记成走代理");
        assert!(!s.download_cdn_optimize);
        assert!(!s.set_download_egress("bogus"));
        assert_eq!(
            s.download_egress,
            super::DOWNLOAD_EGRESS_PROXY,
            "非法值不覆盖原值"
        );
    }

    #[test]
    fn saved_proxy_url_ignores_global_proxy_mode() {
        let mut s = Settings {
            proxy: Some("127.0.0.1:7890".to_string()),
            proxy_mode: super::PROXY_MODE_NONE.to_string(),
            ..Default::default()
        };
        assert_eq!(s.proxy_url(), None, "全局代理选无代理时不交给普通请求");
        assert_eq!(
            s.saved_proxy_url().as_deref(),
            Some("127.0.0.1:7890"),
            "下载出口选代理时仍可使用已保存地址"
        );
        s.proxy_mode = super::PROXY_MODE_HTTP.to_string();
        assert_eq!(s.proxy_url().as_deref(), Some("127.0.0.1:7890"));
    }

    /// 老配置把黑名单存在规则表里（kind = "black"）：读盘时搬到 serverBlacklist，
    /// 并从规则里移走——升级后「规则」弹窗里不能再冒出单台条目。
    #[test]
    fn migrates_legacy_black_rules_to_blacklist() {
        let mut settings = Settings {
            server_blocks: vec![
                ServerBlock {
                    id: "a".into(),
                    kind: "addr".into(),
                    value: "127.0.0.1".into(),
                    enabled: true,
                },
                ServerBlock {
                    id: "b".into(),
                    kind: "black".into(),
                    value: "1.2.3.4:27015".into(),
                    enabled: true,
                },
            ],
            server_blacklist: vec![" 5.6.7.8 ".into(), "1.2.3.4:27015".into()],
            ..Default::default()
        };
        settings.sanitize();
        assert_eq!(settings.server_blocks.len(), 1, "black 条目应搬走");
        assert_eq!(settings.server_blocks[0].kind, "addr", "普通规则原样保留");
        // 已有同值的不重复加
        assert_eq!(
            settings.server_blacklist,
            vec!["5.6.7.8", "1.2.3.4:27015"],
            "黑名单去空白后与搬来的条目合并"
        );
    }

    /// 黑名单去空白、忽略大小写去重、丢掉空串。
    #[test]
    fn normalizes_blacklist_entries() {
        let mut settings = Settings {
            server_blacklist: vec![
                " 1.2.3.4:27015 ".into(),
                "1.2.3.4:27015".into(),
                "   ".into(),
                "5.6.7.8".into(),
            ],
            ..Default::default()
        };
        settings.sanitize();
        assert_eq!(settings.server_blacklist, vec!["1.2.3.4:27015", "5.6.7.8"]);
    }

    /// 手改配置写成 7：读进来要回到默认 8，不能真的按 7 切块。
    #[test]
    fn invalid_block_size_falls_back_to_default() {
        let mut settings = Settings {
            download_block_mb: 7,
            ..Default::default()
        };
        settings.sanitize();
        assert_eq!(settings.download_block_mb, DEFAULT_DOWNLOAD_BLOCK_MB);
    }

    /// 白名单里的值原样保留；0 和 32 这种越界值也不是夹到 1/16，同样回落默认。
    #[test]
    fn whitelisted_block_size_is_kept() {
        for mb in [1, 2, 4, 8, 16] {
            let mut settings = Settings {
                download_block_mb: mb,
                ..Default::default()
            };
            settings.sanitize();
            assert_eq!(settings.download_block_mb, mb);
        }
        for mb in [0, 3, 32] {
            let mut settings = Settings {
                download_block_mb: mb,
                ..Default::default()
            };
            settings.sanitize();
            assert_eq!(settings.download_block_mb, DEFAULT_DOWNLOAD_BLOCK_MB);
        }
    }

    /// 走真实的读盘路径：手改出来的 7 在 `load` 里就该变成 8。
    #[test]
    fn load_sanitizes_hand_edited_file() {
        let dir = std::env::temp_dir().join(format!("saferoom-settings-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.json");
        std::fs::write(&path, r#"{"downloadBlockMb": 7}"#).unwrap();

        let settings = Settings::load(&path);
        assert_eq!(settings.download_block_mb, DEFAULT_DOWNLOAD_BLOCK_MB);

        std::fs::remove_dir_all(&dir).ok();
    }

    /// 「下载完成后自动启用」默认关；老配置里没这一项读出来也是关。
    ///
    /// 这个字段是 `#[serde(default)]` 的：老版本写的 settings.json 里根本没有它，
    /// 读盘不能因为缺一项就整份回落默认；写成 true 的必须原样读回来，
    /// 否则设置页的开关点了不生效。
    #[test]
    fn auto_enable_defaults_off_and_round_trips() {
        let dir = std::env::temp_dir().join(format!(
            "saferoom-auto-enable-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();

        let legacy = dir.join("legacy.json");
        std::fs::write(&legacy, r#"{"notifications": false}"#).unwrap();
        assert!(!Settings::load(&legacy).auto_enable_after_download);

        let on = dir.join("on.json");
        std::fs::write(&on, r#"{"autoEnableAfterDownload": true}"#).unwrap();
        assert!(Settings::load(&on).auto_enable_after_download);

        std::fs::remove_dir_all(&dir).ok();
    }

    /// 「下载 / 更新 MOD 时保留旧版」默认开；老配置没这一项读出来是开，显式关掉要能读回。
    #[test]
    fn keep_old_version_defaults_on_and_round_trips() {
        let dir = std::env::temp_dir().join(format!(
            "saferoom-keep-old-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();

        let legacy = dir.join("legacy.json");
        std::fs::write(&legacy, r#"{"notifications": false}"#).unwrap();
        assert!(Settings::load(&legacy).keep_old_version_on_update);

        let off = dir.join("off.json");
        std::fs::write(&off, r#"{"keepOldVersionOnUpdate": false}"#).unwrap();
        assert!(!Settings::load(&off).keep_old_version_on_update);

        std::fs::remove_dir_all(&dir).ok();
    }

    /// 手填的 CDN 节点：私网 / 写错的直接清空（回到自动），合法的顺手去空白。
    #[test]
    fn custom_cdn_ip_is_sanitized() {
        // 回环 / fake-ip 段 / 残缺写法都算非法；这里不写私网字面量，
        // 免得隐私扫描把测试里的示例地址当成真的内网信息
        for bad in ["127.0.0.1", "198.18.0.9", "1.2.3", "::1"] {
            let mut settings = Settings {
                download_cdn_ip: Some(bad.to_string()),
                ..Default::default()
            };
            settings.sanitize();
            assert!(settings.download_cdn_ip.is_none(), "{bad} 应该被清空");
        }
        let mut good = Settings {
            download_cdn_ip: Some("  1.2.3.4 ".to_string()),
            ..Default::default()
        };
        good.sanitize();
        assert_eq!(good.download_cdn_ip.as_deref(), Some("1.2.3.4"));
    }

    /// 全新安装（配置文件不存在）要弹首启模式框；老配置升级按 Key 有无定模式，
    /// 并且绝不再弹——用户已经用过一阵子了，不该被打断。
    #[test]
    fn migrates_request_mode_without_prompting_existing_users() {
        use super::{REQUEST_MODE_ANONYMOUS, REQUEST_MODE_OWN_KEY};

        let base = std::env::temp_dir().join(format!(
            "saferoom-mode-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&base).unwrap();

        let fresh = Settings::load(&base.join("missing.json"));
        assert!(!fresh.first_run_done, "全新安装还没选模式");
        assert_eq!(fresh.request_mode().to_string(), REQUEST_MODE_ANONYMOUS);

        let with_key = base.join("with-key.json");
        std::fs::write(
            &with_key,
            r#"{"steamApiKey":"0123456789abcdef0123456789ABCDEF"}"#,
        )
        .unwrap();
        let with_key = Settings::load(&with_key);
        assert_eq!(with_key.request_mode, REQUEST_MODE_OWN_KEY);
        assert!(with_key.first_run_done);

        let no_key = base.join("no-key.json");
        std::fs::write(&no_key, r#"{"workshopRelay":"direct"}"#).unwrap();
        let no_key = Settings::load(&no_key);
        assert_eq!(no_key.request_mode, REQUEST_MODE_ANONYMOUS);
        assert!(no_key.first_run_done);
        // 匿名模式下 `direct` 哨兵没有意义（没 Key 直连不了），兜回内置中转
        assert_eq!(no_key.effective_relay(), super::DEFAULT_WORKSHOP_RELAY);

        std::fs::remove_dir_all(&base).ok();
    }

    /// 封面填充方式：白名单外的值（手改错、拼错的枚举、旧版的 auto）一律回落该位置的默认值，
    /// 合法的值去掉大小写和空白后保留。
    #[test]
    fn cover_fit_is_whitelisted() {
        let mut settings = Settings {
            cover_fit: super::CoverFit {
                workshop: " CONTAIN ".into(),
                card: "cover".into(),
                row: "stretch".into(),
                detail: "auto".into(),
            },
            ..Default::default()
        };
        settings.sanitize();
        assert_eq!(settings.cover_fit.workshop, "contain");
        assert_eq!(settings.cover_fit.card, "cover");
        assert_eq!(settings.cover_fit.row, "cover", "认不出来的值不该留在配置里");
        assert_eq!(settings.cover_fit.detail, "cover", "旧版的 auto 按位置默认值迁移");
    }

    /// 老配置里没有 coverFit（或还是旧版的 auto）：读出来必须是各位置的新默认值
    /// （工坊 cover、卡片 contain、表格行 cover、详情抽屉 cover），只改了一项时其余三项也得保持默认。
    #[test]
    fn legacy_config_without_cover_fit_uses_defaults() {
        let legacy: Settings = serde_json::from_str(r#"{"closeBehavior":"quit"}"#).unwrap();
        assert_eq!(legacy.cover_fit.workshop, "cover");
        assert_eq!(legacy.cover_fit.card, "contain");
        assert_eq!(legacy.cover_fit.row, "cover");
        assert_eq!(legacy.cover_fit.detail, "cover");

        let old_auto: Settings =
            serde_json::from_str(r#"{"coverFit":{"workshop":"auto","card":"auto","row":"auto","detail":"auto"}}"#)
                .unwrap();
        let cleaned = old_auto.cover_fit.cleaned();
        assert_eq!(cleaned.workshop, "cover");
        assert_eq!(cleaned.card, "contain");
        assert_eq!(cleaned.row, "cover");
        assert_eq!(cleaned.detail, "cover");

        let partial: Settings = serde_json::from_str(r#"{"coverFit":{"card":"cover"}}"#).unwrap();
        assert_eq!(partial.cover_fit.card, "cover");
        assert_eq!(partial.cover_fit.detail, "cover");
    }
}

#[cfg(test)]
mod shortcut_tests {
    use super::normalize_shortcut;

    #[test]
    fn normalizes_case_and_order() {
        assert_eq!(normalize_shortcut("ctrl+f12").as_deref(), Some("Ctrl+F12"));
        assert_eq!(
            normalize_shortcut(" shift + alt + m ").as_deref(),
            Some("Alt+Shift+M")
        );
        assert_eq!(normalize_shortcut("Control+F1").as_deref(), Some("Ctrl+F1"));
        assert_eq!(normalize_shortcut("ctrl+k").as_deref(), Some("Ctrl+K"));
    }

    #[test]
    fn rejects_bare_or_impossible_combos() {
        // 裸键会被游戏 / 系统抢走，不收
        assert!(normalize_shortcut("F12").is_none());
        // 只有修饰键，没有主键
        assert!(normalize_shortcut("Ctrl+Shift").is_none());
        // Win 键在 WebView 里收不到，直接拒绝，免得存了却按不出来
        assert!(normalize_shortcut("Ctrl+Meta").is_none());
        // 两个主键
        assert!(normalize_shortcut("Ctrl+A+B").is_none());
        assert!(normalize_shortcut("").is_none());
    }
}

#[cfg(test)]
mod relay_tests {
    use super::{Settings, DEFAULT_WORKSHOP_RELAY, WORKSHOP_RELAY_DIRECT};

    fn with_relay(raw: &str) -> Option<String> {
        Settings {
            workshop_relay: raw.to_string(),
            ..Settings::default()
        }
        .workshop_relay()
    }

    #[test]
    fn default_settings_use_builtin_relay() {
        assert_eq!(
            Settings::default().workshop_relay.as_str(),
            DEFAULT_WORKSHOP_RELAY
        );
        assert_eq!(
            Settings::default().workshop_relay().as_deref(),
            Some(DEFAULT_WORKSHOP_RELAY)
        );
    }

    #[test]
    fn empty_or_broken_falls_back_to_builtin() {
        // 空串 = 用内置中转，不再等于「直连」
        for raw in ["", "   ", "/", "   /  ", "relay.example.com", "ftp://x.dev"] {
            assert_eq!(
                with_relay(raw).as_deref(),
                Some(DEFAULT_WORKSHOP_RELAY),
                "`{raw}` 应该回落到内置中转"
            );
        }
    }

    #[test]
    fn direct_must_be_explicit() {
        assert_eq!(with_relay("direct"), None);
        assert_eq!(with_relay(" Direct "), None);
        assert_eq!(with_relay(WORKSHOP_RELAY_DIRECT), None);
    }

    #[test]
    fn custom_relay_is_normalized() {
        assert_eq!(
            with_relay(" https://relay.example.dev/ ").as_deref(),
            Some("https://relay.example.dev")
        );
        assert_eq!(
            with_relay("http://127.0.0.1:8787//").as_deref(),
            Some("http://127.0.0.1:8787")
        );
    }
}

#[cfg(test)]
mod store_recovery_tests {
    use super::Settings;

    fn temp_dir(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "saferoom_settings_{tag}_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// 配置文件被写成半截（断电 / 并发写 / 磁盘满）时，必须能靠 `.bak` 把
    /// 库列表、游戏目录这些东西捞回来，而不是静默回到默认。
    #[test]
    fn corrupt_file_is_quarantined_and_backup_restores() {
        let dir = temp_dir("recover");
        let path = dir.join("settings.json");
        let good = Settings {
            game_dir: Some("D:/Steam/left4dead2".to_string()),
            ..Default::default()
        };
        // 存两次：第二次会把第一份（好数据）留成 .bak
        good.save(&path).unwrap();
        good.save(&path).unwrap();

        std::fs::write(&path, "{ \"gameDir\": \"D:/Steam/left4d").unwrap();
        let loaded = Settings::load(&path);
        assert_eq!(loaded.game_dir.as_deref(), Some("D:/Steam/left4dead2"));

        // 坏文件要留档（事后能捞数据），不能就这么没了
        let quarantined = std::fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().contains(".bad-"))
            .count();
        assert_eq!(quarantined, 1, "坏配置应该被改名留档");
        std::fs::remove_dir_all(&dir).ok();
    }

    /// 全新安装：文件不存在时不能因为「恢复流程」把 first_run_done 置成 true，
    /// 否则首启弹窗再也不弹。
    #[test]
    fn missing_file_keeps_first_run_state() {
        let dir = temp_dir("fresh");
        let loaded = Settings::load(&dir.join("settings.json"));
        assert!(!loaded.first_run_done);
        std::fs::remove_dir_all(&dir).ok();
    }

    /// 落盘之后文件必须是完整可解析的 JSON（原子写的直接结果）
    #[test]
    fn save_leaves_a_parseable_file() {
        let dir = temp_dir("atomic");
        let path = dir.join("settings.json");
        Settings::default().save(&path).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        let _: Settings = serde_json::from_str(&text).expect("写出来的必须能解析");
        std::fs::remove_dir_all(&dir).ok();
    }

    /// 实验性功能默认开；老配置缺这个字段时也要按开处理，升级后两页不会突然消失。
    #[test]
    fn experimental_features_default_on_even_when_missing() {
        assert!(Settings::default().experimental_features);
        // 一份没有 experimentalFeatures 字段的老配置，反序列化后仍然是开
        let old: Settings = serde_json::from_str("{}").expect("空对象应能填默认值");
        assert!(old.experimental_features);
        // 显式关掉则必须尊重用户的选择
        let off: Settings =
            serde_json::from_str(r#"{"experimentalFeatures":false}"#).expect("可解析");
        assert!(!off.experimental_features);
    }

}
