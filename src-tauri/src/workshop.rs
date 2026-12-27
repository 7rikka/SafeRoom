//! Steam 创意工坊：链接解析、物品详情、下载到库。
//!
//! 下载路径只有「快 → 慢」两级，不再依赖 SteamCMD：
//! 1. 玩家已经在浏览器订阅过，游戏缓存里就有这份内容，直接复制；
//! 2. **CDN 直链 + 分块并发**：`GetPublishedFileDetails` 返回的 `file_url`
//!    就是 `https://cdn.steamusercontent.com/ugc/...` 直链（匿名、无需登录）。
//!    CDN 是 GCS 后端，支持 `Range`，实测 4 并发比单线程快 2~3 倍。
//!
//! 元数据按「请求模式」分流：匿名模式走 `ISteamRemoteStorage/GetPublishedFileDetails`；
//! 自带 Key 模式走 `IPublishedFileService/GetDetails`，失败直接报错、**不回退匿名**
//! （回退会把用户选的模式偷偷改掉，403/限流也就看不出来了）。
//! 下载直链始终从匿名接口取：官方接口不保证返回 `file_url`，这是接口能力差异，不是回退。

use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::error::{AppError, AppResult};
use crate::l4d2::locator;
use crate::l4d2::vpk::VpkArchive;
use crate::settings::{Settings, MAX_DOWNLOAD_THREADS};
use crate::ua::USER_AGENT;

/// L4D2 的 app id
pub const APP_ID: &str = "550";
pub(crate) const API_URL: &str =
    "https://api.steampowered.com/ISteamRemoteStorage/GetPublishedFileDetails/v1/";
/// 带 key 的官方接口。返回字段和上面那个匿名接口不一样（`file_description` /
/// `banned` 是布尔值 / 不给 `file_url`），由 [`official_details_json`] 归一化。
const OFFICIAL_API_URL: &str = "https://api.steampowered.com/IPublishedFileService/GetDetails/v1/";
/// 合集（collection）走另一个接口：物品接口对合集只会返回它自己的封面图。
const COLLECTION_URL: &str =
    "https://api.steampowered.com/ISteamRemoteStorage/GetCollectionDetails/v1/";
/// 一次 `GetPublishedFileDetails` 最多问多少个：接口没写死上限，按经验 100 一批最稳
const DETAILS_PER_CALL: usize = 100;
/// 简介最多保留多少字。原来 1200 太短：长战役的安装说明、外链（GameMaps 版本之类）
/// 都排在文末，直接被截掉——界面上明明有滚动条，没必要在数据层先砍一刀。
const MAX_DESC_CHARS: usize = 4000;
/// 探测连通性用的真实物品（L4D2 工坊，公开可见）。设置页的「网络测试」共用这一条。
pub(crate) const PROBE_ITEM_ID: &str = "3727233094";
/// 小于这个体积不值得分块（线程启动开销比省下的时间还大）
const MIN_PARALLEL_SIZE: u64 = 3 * 1024 * 1024;

/// 工坊页面上的 tag 分组，例如「Game Content: Campaigns」「Game Modes: Single Player, Co-op」。
///
/// 接口只给一个扁平的 tag 列表，分组（内容 / 模式）只存在于网页 HTML 里，
/// 所以这个结构只能由 [`scrape_page`] 填充；抓不到就是空数组。
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TagGroup {
    /// 分组标题，已去掉结尾的冒号（`Game Content` / `Game Modes`）
    pub label: String,
    pub tags: Vec<String>,
}

/// 简介里的一段：普通文字，或一段带链接的文字。
///
/// 工坊简介里的链接有两种写法——接口给的是 BBCode `[url=地址]文字[/url]`，
/// 网页给的是 `<a href=…>文字</a>`——两边都在后端解析成同一份分段，
/// 前端不必再猜字符串格式，也不会把 `[www.gamemaps.com]` 这种尾巴当正文展示。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DescSeg {
    pub text: String,
    /// 有值就是可点链接（只可能是 http/https），`None` 为普通文字
    pub url: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkshopItem {
    pub id: String,
    pub title: String,
    pub description: String,
    /// `description` 的分段版（带链接），前端按段渲染
    pub description_segments: Vec<DescSeg>,
    pub author_steam_id: String,
    pub author_name: Option<String>,
    pub preview_url: Option<String>,
    pub file_size: u64,
    pub time_created: u64,
    pub time_updated: u64,
    pub tags: Vec<String>,
    pub subscriptions: u64,
    pub favorited: u64,
    /// 历史订阅总数（含已退订），接口字段就叫 `lifetime_subscriptions`
    pub lifetime_subscriptions: u64,
    /// 历史收藏总数（工坊页上的「不重复收藏总计」）
    pub lifetime_favorited: u64,
    /// 工坊页上的「不重复访客数」，接口字段就叫 `views`
    pub views: u64,
    /// 星级（1–5），来自网页评分图；没评分或没抓到为 `None`
    pub rating: Option<u8>,
    /// 评价条数，来自网页 `numRatings`
    pub rating_count: Option<u64>,
    /// 网页上的 tag 分组；抓不到为空数组
    pub tag_groups: Vec<TagGroup>,
    pub filename: Option<String>,
    /// UGC 内容 id（`hcontent_file`）。`file_url` 里也带着它，这里留着方便排查
    /// 「同一个内容换了 CDN 地址」这类问题
    pub ugc_id: Option<String>,
    /// CDN 直链，通常形如 `https://cdn.steamusercontent.com/ugc/<ugc>/<sha>/`
    pub file_url: Option<String>,
    pub banned: bool,
    /// 本地已有这份内容时的说明（游戏缓存 / 目标库）
    pub local_state: Option<String>,
    /// 接口返回的**完整字段**（未截断），用于在界面「全部字段」里展示 API 返回的一切。
    pub raw: serde_json::Value,
    /// 工坊网页（steamcommunity.com）里抓到的中文标题；取不到则 `None`，界面回退到 `title`。
    pub cn_title: Option<String>,
    /// 工坊网页里抓到的中文简介（已转纯文本）。
    pub cn_description: Option<String>,
    /// 中文简介的分段版（带链接），和 `cn_description` 一一对应
    pub cn_description_segments: Vec<DescSeg>,
    /// 工坊页顶部轮播里的预览图（不带查询串的原始地址，前端按需拼尺寸）。
    pub screenshots: Vec<String>,
    /// 这件物品被收进了哪些合集（网页底部「在 X 的 N 个合集中」）。
    pub parent_collections: Vec<ParentCollection>,
    /// 「必需物品」区块（网页右栏 Required items）。抓不到为空数组。
    pub required_items: Vec<RequiredItem>,
    /// 这次是否真的抓到了工坊网页（`cn_title` / `cn_description` 的来源）。
    ///
    /// 不传给前端，只给「补全工坊信息」用：页面里**没有**中文标题和**页面压根没
    /// 抓下来**是两件事，前者该记成「已补过」，后者要留到下次再试。
    #[serde(skip)]
    pub page_ok: bool,
}

/// 物品所属的合集（网页里能直接点进去的那种）。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ParentCollection {
    pub id: String,
    pub title: String,
    /// 合集里有多少件物品，取不到为 `None`
    pub item_count: Option<u64>,
    /// 合集星级（1–5），网页没给评分时为 `None`
    pub rating: Option<u8>,
}

/// 「必需物品」：这件东西要先用上它们（工坊页那个 Required items 区块）。
///
/// 有些物品本体是 VPK，但依赖的是工具包（比如 NekoShaders 的 `.zip`），
/// 所以这一块要单独抓出来给用户看，而不是等下载完发现 MOD 列表里没有。
// 要 Deserialize：下载时把「必需物品」存进 MOD 自己的 meta.json，
// 下次扫描再读出来给详情面板显示。没有它，依赖关系在入库那一步就丢了。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RequiredItem {
    pub id: String,
    pub title: String,
    /// 区块里那张小封面（取不到就是 `None`）
    pub preview_url: Option<String>,
}

/// 工坊合集（collection）：一堆物品的收藏夹，本身不是可下载的东西。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkshopCollection {
    pub id: String,
    pub title: String,
    pub description: String,
    /// `description` 的分段版（带链接）
    pub description_segments: Vec<DescSeg>,
    pub preview_url: Option<String>,
    pub author_steam_id: String,
    pub time_created: u64,
    pub time_updated: u64,
    /// 合集自身的浏览 / 收藏数据（和物品同源，接口直接给）
    pub views: u64,
    pub favorited: u64,
    pub lifetime_favorited: u64,
    /// 星级与评价数（网页抓取，抓不到为 `None`）
    pub rating: Option<u8>,
    pub rating_count: Option<u64>,
    /// 网页上的 tag 分组（`Game Content` / `Game Modes`）
    pub tag_groups: Vec<TagGroup>,
    /// 平铺的 tag，接口原样（网页抓不到分组时前端可回退到它）
    pub tags: Vec<String>,
    /// 工坊网页抓到的中文标题 / 简介（取不到为 `None`）
    pub cn_title: Option<String>,
    pub cn_description: Option<String>,
    /// 中文简介的分段版（带链接）
    pub cn_description_segments: Vec<DescSeg>,
    /// 工坊页顶部轮播的预览图（合集页通常只有封面，可能为空）
    pub screenshots: Vec<String>,
    /// 已链接的合集（`children[].filetype = 2`）：指向另一个合集，单独一块列出来
    pub linked_collections: Vec<LinkedCollection>,
    /// 按作者排的顺序（`sortorder`）
    pub items: Vec<WorkshopItem>,
}

/// 合集里「已链接的合集」的卡片信息。
///
/// 只存卡片要用的几个字段：标题、封面、件数。要真看内容就点开它，
/// 走一次完整解析——那样才拿得到星级、标签、子项清单。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LinkedCollection {
    pub id: String,
    pub title: String,
    pub preview_url: Option<String>,
    /// 那个合集直接包含多少件东西（再往里嵌套的链接合集只算一件）。
    /// `None` = 没问到（网络失败，或对方已经不是合集），卡片照留，只是件数未知。
    pub item_count: Option<u32>,
    pub views: u64,
    pub favorited: u64,
}

/// `workshop_resolve` 的返回：要么单个物品，要么合集。
///
/// 用内部标记的枚举（`kind`）而不是两个命令：前端拿到一个结果就得知道该怎么画，
/// 分两次请求既慢又容易在两次之间状态不一致。
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum WorkshopLookup {
    Item(WorkshopItem),
    Collection(WorkshopCollection),
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadReport {
    pub id: String,
    /// game-cache / cdn
    pub source: String,
    /// 实际使用的并发连接数（game-cache 恒为 0）
    pub threads: u32,
    pub library_id: String,
    pub library_path: String,
    pub files: Vec<String>,
    pub elapsed_ms: u64,
    /// 校验时算出的 sha1，键和 `files` 里的相对路径一致。
    ///
    /// 收尾写 `meta.json` 时直接用它，别为一个哈希把整个 vpk 再读一遍——
    /// 几百 MB 到几 GB 的整合包，这一遍就是好几秒。
    pub sha1: HashMap<String, String>,
    /// 是否做过 VPK 完整性校验（sha1 比对直链，或退回结构 + CRC）。
    /// 前端据此显示「已校验」
    pub verified: bool,
}

/// 单个下载线程（一个 Range 分块）的实时进度。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChunkProgress {
    /// 线程编号，0 基
    pub index: u32,
    /// 负责区间的起止字节（含两端）
    pub start: u64,
    pub end: u64,
    /// 该线程已写入的字节数
    pub done: u64,
    /// 该线程瞬时速度（字节/秒），采样间隔太短时为 0
    pub speed: u64,
    /// waiting / running / retrying / done
    pub status: String,
}

impl ChunkProgress {
    pub fn len(&self) -> u64 {
        self.end.saturating_sub(self.start) + 1
    }
}

/// 按 `fetch_parallel` 的分块规则生成各线程的初始槽位（都已下 0 字节）。
/// 抽成纯函数是为了让「分段进度条的段宽」和「实际 Range 区间」共用同一套计算。
pub fn chunk_ranges(total: u64, threads: u32) -> Vec<ChunkProgress> {
    let count = threads.max(1) as u64;
    let size = total.max(1);
    let len = size.div_ceil(count);
    (0..count)
        .filter_map(|i| {
            let start = i * len;
            if start >= size {
                return None;
            }
            let end = (start + len).min(size) - 1;
            Some(ChunkProgress {
                index: i as u32,
                start,
                end,
                done: 0,
                speed: 0,
                status: "waiting".to_string(),
            })
        })
        .collect()
}

/// 把各线程的原子计数快照转成可序列化的分块进度。
/// `prev` 是上次采样的槽位值，`elapsed` 是间隔秒数；`sample=false` 时不算速度。
fn chunk_snapshot(
    total: u64,
    threads: u32,
    slots: &[u64],
    prev: &[u64],
    elapsed: f64,
    sample: bool,
) -> Vec<ChunkProgress> {
    let ranges = chunk_ranges(total, threads);
    slots
        .iter()
        .enumerate()
        .filter_map(|(i, cur)| {
            let seg = ranges.get(i)?;
            let size = seg.len();
            let before = prev.get(i).copied().unwrap_or(0);
            let status = if *cur >= size {
                "done"
            } else if *cur < before {
                // 分块重连会把槽位清零，界面上要能看出这条线程在重试
                "retrying"
            } else if *cur > 0 {
                "running"
            } else {
                "waiting"
            };
            let speed = if sample && *cur >= before {
                ((*cur - before) as f64 / elapsed) as u64
            } else {
                0
            };
            Some(ChunkProgress {
                index: seg.index,
                start: seg.start,
                end: seg.end,
                done: *cur,
                speed,
                status: status.to_string(),
            })
        })
        .collect()
}

/// 一次进度推送携带的分线程快照。非下载阶段传 `default()`。
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProgressSnapshot {
    /// 实际并发连接数（0 表示还没开始分块）
    pub threads: u32,
    pub chunks: Vec<ChunkProgress>,
    /// 结构化字节数：优先于从文案里解析
    pub bytes_done: u64,
    pub bytes_total: u64,
    /// 这条任务走 CDN 时实际用的代理（`None` = 直连）。
    /// 只在开始分块下载那一刻填一次，界面据此在任务名后面挂「代理」标签。
    pub proxy: Option<String>,
    /// 这一轮下载钉住的 CDN 节点 IP（`None` = 还没钉上，按系统 DNS 解析）。
    /// 和 `proxy` 互斥：走代理时不可能钉节点。每块边界重读一次池子，所以中途
    /// 切到优选、节点测速完成之后，这里会补上新节点。
    pub cdn_ip: Option<String>,
    /// 这一块是不是走「IP 优选」出去的。
    ///
    /// 和 `cdn_ip` 分开：出口切到优选后、池子还没测出节点（或者这一块刚好在
    /// 建新连接）时，`cdn_ip` 是空的但**确实在走优选**。只看 `cdn_ip` 的界面
    /// 会把这时的卡片写成「直连」，用户以为开关没生效。
    pub cdn: bool,
}

/// 下载阶段回调：`(阶段, 百分比, 文案, 分线程快照)`。
///
/// 抽成回调而不是直接收 `AppHandle`：下载逻辑既可以被「下载队列」用，
/// 也可以在测试里跑，不必依赖 Tauri 运行时。
pub type PhaseReporter = Arc<dyn Fn(&str, Option<f32>, &str, &ProgressSnapshot) + Send + Sync>;

/// 取消标记。
pub type CancelFlag = Arc<AtomicBool>;

/// 暂停标记。和取消分开：取消要删半成品，暂停必须留着，恢复时按偏移接着下。
pub type PauseFlag = Arc<AtomicBool>;

/// 下载的正常结局。暂停不是错误 —— 它得把「每块已经下了多少」带回队列，
/// 下次从这里续上，所以用返回值而不是 `Err` 表达。
#[derive(Debug)]
pub enum DownloadOutcome {
    Done(DownloadReport),
    Paused { offsets: Vec<u64>, part: PathBuf },
}

/// 单次抓取（分块或流式）的中间结局。
enum FetchState {
    Complete,
    /// 暂停时各块的已下载字节数
    Paused(Vec<u64>),
}

pub fn check_cancel(cancel: &CancelFlag) -> AppResult<()> {
    if cancel.load(Ordering::Relaxed) {
        return Err(AppError::Canceled);
    }
    Ok(())
}

fn is_paused(pause: Option<&PauseFlag>) -> bool {
    pause.map(|p| p.load(Ordering::Relaxed)).unwrap_or(false)
}

/// 从各种工坊链接里抠出物品 id：
/// - `https://steamcommunity.com/sharedfiles/filedetails/?id=123`
/// - `https://steamcommunity.com/workshop/filedetails/?id=123&searchtext=xxx`
/// - `steam://url/CommunityFilePage/123`
/// - 纯数字 `123`
pub fn parse_id(input: &str) -> Option<String> {
    let raw = input.trim();
    if raw.is_empty() {
        return None;
    }

    if raw.chars().all(|c| c.is_ascii_digit()) {
        return Some(raw.to_string());
    }

    // ?id= 或 &id=
    for key in ["?id=", "&id="] {
        if let Some(pos) = raw.find(key) {
            let rest = &raw[pos + key.len()..];
            let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
            if !digits.is_empty() {
                return Some(digits);
            }
        }
    }

    // steam://url/CommunityFilePage/123
    if let Some(pos) = raw.find("CommunityFilePage/") {
        let rest = &raw[pos + "CommunityFilePage/".len()..];
        let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
        if !digits.is_empty() {
            return Some(digits);
        }
    }

    // 末尾一段纯数字（兼容某些分享链接）
    let tail: String = raw
        .rsplit('/')
        .next()
        .unwrap_or("")
        .chars()
        .take_while(|c| c.is_ascii_digit())
        .collect();
    (!tail.is_empty()).then_some(tail)
}

fn agent(proxy: Option<&str>) -> AppResult<ureq::Agent> {
    // 连接超时必须短：Steam 接口在部分网络下会被丢包/被墙，
    // 不设 connect 超时会让界面一直转圈（总 timeout 覆盖不到连接建立阶段）。
    // 整体给 15s：实测这条链路会突然「连上了但不回包」，10s 容易被误判成不可达。
    agent_timed(proxy, Duration::from_secs(15))
}

/// 同 [`agent`]，但整体超时可指定。
///
/// 只有「重试」那一次会传更短的值：第一轮已经等满 15 秒了，第二轮再等同样久，
/// 用户看到的就是半分钟没反应——这段时间足够他以为程序卡死。
fn agent_timed(proxy: Option<&str>, total: Duration) -> AppResult<ureq::Agent> {
    agent_timed_inner(proxy, total, true)
}

/// 不经 Steam 浏览加速的直通 agent：给 Steam 浏览加速代理自己解析上游（DoH）用，避免绕回本机代理。
pub(crate) fn direct_http_agent(proxy: Option<&str>) -> AppResult<ureq::Agent> {
    agent_timed_inner(proxy, Duration::from_secs(15), false)
}

fn agent_timed_inner(proxy: Option<&str>, total: Duration, use_accel: bool) -> AppResult<ureq::Agent> {
    let mut builder = ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(6)))
        .timeout_global(Some(total))
        .user_agent(USER_AGENT);

    // Steam 浏览加速开启：本程序的 Steam 相关请求优先交给本机加速代理，并信任它出示的
    // 本地证书；全局 HTTP 代理由加速代理自己作为兜底上游处理（白名单外域名也经它隧道）。
    // 加速没在运行（没开 / 启动失败）时继续往下走：全局代理 → 直连。
    if use_accel {
        if let Some(a) = crate::accel::ureq_accel() {
            let parsed = ureq::Proxy::new(&a.proxy_url)
                .map_err(|e| AppError::Proxy(format!("Steam 浏览加速代理地址无效（{}）：{e}", a.proxy_url)))?;
            builder = builder.tls_config(a.tls).proxy(Some(parsed));
            return Ok(ureq::Agent::new_with_config(builder.build()));
        }
    }

    match resolve_proxy(proxy)? {
        Some(url) => {
            let parsed = ureq::Proxy::new(&url)
                .map_err(|e| AppError::Proxy(format!("地址无效（{url}）：{e}")))?;
            builder = builder.proxy(Some(parsed));
        }
        // 必须显式关掉：ureq 默认会读 `HTTP(S)_PROXY` 环境变量，于是「设置里选直连」
        // 在装了 Clash 之类还顺手写了环境变量的机器上照样走代理，用户完全看不出来。
        None => builder = builder.proxy(None),
    }

    Ok(ureq::Agent::new_with_config(builder.build()))
}

/// 给别的模块复用的一次性 HTTPS 请求（图片大小探测 / 保存 / 代抓外链图）。
///
/// `proxy` 传「设置 → 网络设置」里全局 HTTP 代理保存的地址；`None` 就是直连（Steam 浏览加速在 agent 内部优先接管）。
/// 图片链路和 Steam 接口保持一致，用户在设置里填的代理要真的生效。
pub fn http_agent(proxy: Option<&str>) -> AppResult<ureq::Agent> {
    agent(proxy)
}

/// 解析一个手填代理地址：空 = 直连（`None`），填了就得是合法的 HTTP 代理地址。
///
/// 不再回退 Windows 系统代理：设置页的「网络设置」里全局代理是明确的两档（无代理 /
/// HTTP 代理），另有独立的 Steam 浏览加速开关；选了「无代理」就真的直连，系统里残留的代理开关不参与。
/// 需要代理的用户在设置里自己填，或开启 Steam 浏览加速。
pub fn resolve_proxy(explicit: Option<&str>) -> AppResult<Option<String>> {
    let Some(raw) = explicit.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    validate_proxy(raw).map(Some)
}

/// Windows 系统代理（「Internet 选项 → 连接 → 局域网设置」里那一份）。
///
/// Clash / v2rayN 打开「系统代理」时写的就是这里，所以能免费蹭上用户已经在用的代理。
#[cfg(windows)]
pub fn system_proxy() -> Option<String> {
    use winreg::enums::HKEY_CURRENT_USER;
    use winreg::RegKey;

    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let key = hkcu
        .open_subkey(r"Software\Microsoft\Windows\CurrentVersion\Internet Settings")
        .ok()?;
    let enabled = key.get_value::<u32, _>("ProxyEnable").unwrap_or(0);
    if enabled == 0 {
        return None;
    }
    // ProxyServer 可能是 `127.0.0.1:7897`，也可能是 `http=...;https=...;socks=...`
    let raw: String = key.get_value("ProxyServer").ok()?;
    pick_http_proxy(&raw)
}

#[cfg(not(windows))]
pub fn system_proxy() -> Option<String> {
    None
}

/// 从 `ProxyServer` 里挑出能用的 HTTP 代理；挑不出来就返回 None（当直连）。
fn pick_http_proxy(raw: &str) -> Option<String> {
    let raw = raw.trim();
    if raw.is_empty() {
        return None;
    }

    let chosen = if raw.contains('=') {
        let mut http: Option<String> = None;
        let mut https: Option<String> = None;
        for part in raw.split(';') {
            let Some((scheme, value)) = part.split_once('=') else {
                continue;
            };
            let value = value.trim();
            if value.is_empty() {
                continue;
            }
            match scheme.trim().to_ascii_lowercase().as_str() {
                "http" => http = Some(value.to_string()),
                "https" => https = Some(value.to_string()),
                _ => {}
            }
        }
        https.or(http)?
    } else {
        raw.to_string()
    };

    // ureq 只支持 HTTP 代理，`socks5://...` 这种直接放弃
    if chosen.to_ascii_lowercase().starts_with("socks") {
        return None;
    }
    validate_proxy(&chosen).ok()
}

/// 允许用户只填 `127.0.0.1:7890`
fn normalize_proxy(raw: &str, default_scheme: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.contains("://") {
        trimmed.to_string()
    } else {
        format!("{default_scheme}://{trimmed}")
    }
}

/// 校验并归一化代理地址。
///
/// `ureq::Proxy::new` 对 `abc` 这种字符串也会放行（它会当成主机名、端口默认 80），
/// 光靠它校验等于没校验。这里额外要求「显式端口」——代理几乎不可能是 80 端口，
/// 少了端口基本就是漏打或粘贴错了。
fn validate_proxy(raw: &str) -> AppResult<String> {
    validate_addr(raw, &["http://", "https://"], "http", "http")
}

fn validate_addr(
    raw: &str,
    schemes: &[&str],
    scheme_name: &str,
    default_scheme: &str,
) -> AppResult<String> {
    let trimmed = raw.trim().trim_matches('"').trim();
    if trimmed.is_empty() {
        return Err(AppError::Proxy("地址为空".to_string()));
    }
    if trimmed.chars().any(char::is_whitespace) {
        return Err(AppError::Proxy(format!("地址里不能有空格：{trimmed}")));
    }

    let url = normalize_proxy(trimmed, default_scheme);
    let lower = url.to_ascii_lowercase();
    if !schemes.iter().any(|s| lower.starts_with(s)) {
        return Err(AppError::Proxy(format!(
            "只支持 {scheme_name}，例如 127.0.0.1:7890（收到的是 {trimmed}）"
        )));
    }

    let hostport = url
        .split_once("://")
        .map(|x| x.1)
        .unwrap_or_default()
        .trim_end_matches('/');
    // 带账号密码时先切掉 `user:pass@`，否则主机名里会混进密码
    let hostport = hostport.rsplit_once('@').map_or(hostport, |(_, rest)| rest);
    // IPv6 是 [::1]:7890，从右边切冒号刚好能避开地址里的冒号
    let (host, port) = match hostport.rsplit_once(':') {
        Some((h, p)) => (h, Some(p)),
        None => (hostport, None),
    };
    if host.is_empty() {
        return Err(AppError::Proxy(format!("缺少主机名：{url}")));
    }
    let Some(port) = port else {
        return Err(AppError::Proxy(format!(
            "要写端口，例如 127.0.0.1:7890（收到的是 {trimmed}）"
        )));
    };
    match port.parse::<u16>() {
        Ok(0) | Err(_) => {
            return Err(AppError::Proxy(format!("端口不合法：{port}")));
        }
        Ok(_) => {}
    }

    // 最后再让 ureq 自己解析一遍，避免放过它不支持的写法
    ureq::Proxy::new(&url).map_err(|e| AppError::Proxy(format!("地址无效（{url}）：{e}")))?;
    Ok(url)
}

/// 保存前先校验代理地址格式。
pub fn check_proxy(raw: &str) -> AppResult<()> {
    validate_proxy(raw).map(|_| ())
}

/// 校验「地址 + 账号 + 密码」能不能拼成 ureq 认得的代理。
///
/// 密码里出现 `@` / `:` 是允许的（ureq 分别用 `rsplitn(2,'@')` 和小写
/// `splitn(2,':')` 切），但结尾的 `/`、空格、以及用户名里带 `@` 会把地址切坏，
/// 这里提前让 ureq 解析一遍，把错误落在保存按钮上而不是等到下载时才报。
pub fn check_proxy_auth(
    url: &str,
    username: Option<&str>,
    password: Option<&str>,
) -> AppResult<()> {
    let url = validate_proxy(url)?;
    let Some(user) = username.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(());
    };
    if user.contains('@') || user.contains('/') {
        return Err(AppError::Proxy(format!(
            "代理用户名里不能有 @ 或 /（收到的是 {user}）"
        )));
    }
    if user.chars().any(char::is_whitespace) {
        return Err(AppError::Proxy("代理用户名里不能有空格".to_string()));
    }
    if password.unwrap_or("").chars().any(char::is_whitespace) {
        return Err(AppError::Proxy("代理密码里不能有空格".to_string()));
    }
    let (scheme, rest) = match url.split_once("://") {
        Some((scheme, rest)) => (scheme, rest.trim_end_matches('/')),
        None => ("http", url.trim_end_matches('/')),
    };
    let joined = format!("{scheme}://{user}:{}@{rest}", password.unwrap_or(""));
    ureq::Proxy::new(&joined)
        .map_err(|e| AppError::Proxy(format!("地址 + 账号拼不成合法代理：{e}")))?;
    Ok(())
}

/// 把 `http://user:pass@host:port` 拆成（地址, 账号密码）。
///
/// 粘整条带账号的代理地址是最常见的用法（浏览器/系统设置里就是那么写的），
/// 存的时候把 userinfo 摘出来单独放，界面才不会一路显示着密码。
/// 分隔符取**最后一个** `@`：密码里带 `@` 也不会切错。
pub fn split_proxy_credentials(raw: &str) -> (String, Option<(String, String)>) {
    let trimmed = raw.trim();
    let (scheme, rest) = match trimmed.split_once("://") {
        Some((scheme, rest)) => (Some(scheme), rest),
        None => (None, trimmed),
    };
    let Some((userinfo, host)) = rest.rsplit_once('@') else {
        return (trimmed.to_string(), None);
    };
    let (user, pass) = match userinfo.split_once(':') {
        Some((u, p)) => (u.to_string(), p.to_string()),
        None => (userinfo.to_string(), String::new()),
    };
    let clean = match scheme {
        Some(scheme) => format!("{scheme}://{host}"),
        None => host.to_string(),
    };
    (clean, Some((user, pass)))
}

/// 把代理地址里的密码打码，只留 `user:***@host:port`。
///
/// 下载任务卡片、日志都会显示「这条走了哪个代理」，原样带出密码就等于把它
/// 写进了 `downloads.json` 和界面的 tooltip 里。
pub fn mask_proxy(raw: &str) -> String {
    let (scheme, rest) = match raw.split_once("://") {
        Some((scheme, rest)) => (format!("{scheme}://"), rest),
        None => (String::new(), raw),
    };
    match rest.rsplit_once('@') {
        Some((userinfo, host)) => {
            let user = userinfo.split_once(':').map_or(userinfo, |(u, _)| u);
            format!("{scheme}{user}:***@{host}")
        }
        None => raw.to_string(),
    }
}

/// 把网络错误收敛成一句能读的话：折叠 ureq 的重复前缀，并截断过长的系统错误。
fn clean_detail(e: impl std::fmt::Display) -> String {
    // ureq 会把 Transport 错误套两层，Display 出来就是
    // "<url>: Network Error: Network Error: <真实原因>"，
    // 前缀清不掉（不在开头），直接把重复段折叠掉。
    let mut detail = e.to_string();
    while detail.contains("Network Error: Network Error:") {
        detail = detail.replace("Network Error: Network Error:", "Network Error:");
    }
    let raw = detail.trim();
    // 技术细节留给排查用，但别让它把对话框撑成一屏
    let mut out: String = raw.chars().take(180).collect();
    if raw.chars().count() > 180 {
        out.push('…');
    }
    out
}

/// 官方接口用 GET，key 会出现在 URL 里；ureq 的错误文本会带上整条 URL，
/// 直接记进日志就等于把密钥写出来了。所有对外错误一律先过这里。
pub(crate) fn redact_key(text: String, key: &str) -> String {
    if key.is_empty() {
        text
    } else {
        text.replace(key, "***")
    }
}

/// 自带 Key 模式所有直连请求的统一错误映射（工坊、服务器共用）。
///
/// 403/429 是用户能在设置里处理的问题，必须说清楚；5xx 是 Steam 那边挂了；
/// 其余按「网络不通」处理并指向代理设置。ureq 的错误文本会带整条 URL 和底层原因，
/// 那一整段只进调试日志（key 先脱敏），界面上只留一句「为什么 + 怎么办」——
/// 之前把原始错误拼进红色提示里，卡片被 URL 撑成一屏，用户反而看不到结论。
pub(crate) fn steam_http_error(err: ureq::Error, key: &str, op: &str) -> AppError {
    crate::logs::net(
        "http",
        format!("  ✗ {op}：{}", redact_key(err.to_string(), key)),
    );
    match err {
        ureq::Error::StatusCode(403) => AppError::other(format!(
            "{op}：Steam API Key 无效或没有权限，请重新申请或检查是否被吊销"
        )),
        ureq::Error::StatusCode(429) => {
            AppError::rate_limited(format!("{op}：Steam 接口限流或额度用尽，稍后再试"))
        }
        ureq::Error::StatusCode(code) if code >= 500 => AppError::other(format!(
            "{op}：Steam 服务暂时不可用（HTTP {code}），稍后再试"
        )),
        ureq::Error::StatusCode(code) => {
            AppError::other(format!("{op}：Steam 返回 HTTP {code}，稍后再试"))
        }
        other => AppError::other(format!(
            "{op}：{}，若本机直连不通请到「设置 → 网络设置」配置代理",
            transport_hint(&other)
        )),
    }
}

/// 把 ureq 的底层传输错误翻成一句人话；原始错误留给调试日志。
///
/// ureq 3 没有 `ErrorKind` 了，传输类失败直接是 `Error` 的各个变体，
/// 所以这里对着变体给说法（`StatusCode` 在上面已经单独处理过）。
fn transport_hint(err: &ureq::Error) -> &'static str {
    match err {
        ureq::Error::HostNotFound => "Steam 域名解析失败",
        ureq::Error::ConnectionFailed => "连不上 Steam 接口",
        ureq::Error::Timeout(_) => "连接被中断或超时",
        ureq::Error::Io(_) => "连接被中断或超时",
        ureq::Error::TooManyRedirects => "请求被重定向太多次",
        ureq::Error::BadUri(_) => "接口地址不合法",
        ureq::Error::Tls(_) => "TLS 握手失败（证书不对或网络被中间人拦截）",
        ureq::Error::Protocol(_) => "Steam 返回的数据格式不对",
        _ => "请求没有成功",
    }
}

/// 把 Steam 的 EResult 码翻成一句能行动的话。
///
/// 用户只需要知道「等一等」「换 Key」还是「没权限」；具体是几号错误交给调试日志，
/// 不要出现在界面上（`result=0` 这种没人看得懂，还容易把锅甩给 Key）。
fn eresult_hint(code: i64) -> String {
    match code {
        0 | 8 => "Steam 不接受这次请求（Key 或参数有问题），确认 Key 有效后重试".to_string(),
        2 | 3 => "Steam 暂时处理不了这次请求，稍后再试".to_string(),
        9 => "Steam 上找不到对应的物品".to_string(),
        15 | 21 | 53 => "这个 Key 没有该接口的权限，确认账号没被限制".to_string(),
        16 | 27 => "请求被 Steam 拒绝（超时或 IP 受限），换个网络或代理再试".to_string(),
        25 | 84 | 85 => "调用太频繁或额度用尽，过一会再试".to_string(),
        _ => format!("Steam 返回了一个错误（{code}），稍后再试"),
    }
}

fn net_hint(e: impl std::fmt::Display) -> String {
    // 结论和该做什么放前面，原始错误放括号里
    format!(
        "无法连接 Steam 接口。如果本机需要代理才能访问 Steam，\
         请到「设置 → 网络设置」里填写代理地址后重试。（{}）",
        clean_detail(e)
    )
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProbeResult {
    pub ok: bool,
    pub latency_ms: u64,
    pub message: String,
}

/// 日志里不铺整页响应：压成一行、截到 `max` 字符，够看清关键字段又不刷屏。
fn preview(text: &str, max: usize) -> String {
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() <= max {
        flat
    } else {
        format!("{}…", flat.chars().take(max).collect::<String>())
    }
}

/// 完整响应体（给调试窗口用）：JSON 先美化，换行保留；只有超大响应才截断，
/// 否则一条几 KB 的响应能把整个窗口刷没。
const MAX_BODY_CHARS: usize = 20_000;

fn body_for_log(text: &str) -> String {
    let pretty = serde_json::from_str::<serde_json::Value>(text)
        .ok()
        .and_then(|v| serde_json::to_string_pretty(&v).ok())
        .unwrap_or_else(|| text.to_string());
    let len = pretty.chars().count();
    if len > MAX_BODY_CHARS {
        format!(
            "{}…\n（响应共 {len} 字符，超出 {MAX_BODY_CHARS} 的部分已省略）",
            pretty.chars().take(MAX_BODY_CHARS).collect::<String>()
        )
    } else {
        pretty
    }
}

/// 工坊接口语言，固定简体中文。
///
/// 以前设置页能选十一种，但能选到的只是「作者做过多语言版本」的标题、标签这类字段；
/// 简介正文由作者手写，Steam 不做机器翻译，选项摆在那儿反而让人以为能翻简介。
/// 现在选项去掉，全部请求一律按简体中文走，这里留一个常量方便日后统一改。
pub const WORKSHOP_LANG: &str = "schinese";

/// 工坊语言名 → Steam 的 ELanguage 枚举值。
///
/// 接口按这个值返回**作者做过多语言版本**的字段；正文简介是作者手写的，
/// Steam 不会机器翻译，所以中文条目用英文写简介时它仍然是英文。
pub fn language_code(lang: &str) -> u32 {
    match lang.trim().to_ascii_lowercase().as_str() {
        "english" | "en" => 1,
        "german" | "de" => 2,
        "french" | "fr" => 3,
        "italian" | "it" => 4,
        "koreana" | "ko" => 5,
        "spanish" | "es" => 6,
        "schinese" | "zh-cn" | "zh" => 7,
        "tchinese" | "zh-tw" => 8,
        "russian" | "ru" => 9,
        "thai" | "th" => 10,
        "japanese" | "ja" => 11,
        "portuguese" | "pt" => 12,
        "polish" | "pl" => 13,
        "brazilian" | "pt-br" => 23,
        "vietnamese" | "vi" => 28,
        // 未知语言回落到简体中文
        _ => 7,
    }
}

/// 批量拉详情：模式决定走哪条接口，**自带 Key 模式失败直接上抛，不回退匿名**。
///
/// 以前「官方失败就静默降级」看着友好，实际上把 403/限流/直连不通全藏起来了：
/// 用户以为 Key 能用，解析也「成功」了，只是数据来自另一条链路。现在两种模式
/// 是首启时明确选的，Key 失效就该明确报错，让用户自己去修 Key 或换回匿名。
fn details_json(ids: &[String], settings: &Settings) -> AppResult<Vec<serde_json::Value>> {
    if settings.is_own_key() {
        let key = settings.steam_api_key().ok_or_else(|| {
            AppError::other("API 模式下没有可用的 Steam Web API Key，请到「设置 → 访问模式」填写")
        })?;
        return official_details_json(ids, settings, &key, Duration::from_secs(15), "工坊详情");
    }
    legacy_details_json(ids, settings)
}

/// 带 key 的官方接口。返回结构和匿名接口有三处不同，这里就地抹平：
/// 1. 简介字段叫 `file_description`；
/// 2. `banned` 是布尔值而不是 0/1（`item_from_detail` 里一并兼容）；
/// 3. 不保证给 `file_url` —— 所以下载直链绝不走这条路。
fn official_details_json(
    ids: &[String],
    settings: &Settings,
    key: &str,
    timeout: Duration,
    op: &str,
) -> AppResult<Vec<serde_json::Value>> {
    let language = language_code(WORKSHOP_LANG).to_string();
    let mut form: Vec<(String, String)> = Vec::with_capacity(ids.len() + 4);
    form.push(("key".to_string(), key.to_string()));
    for (index, id) in ids.iter().enumerate() {
        form.push((format!("publishedfileids[{index}]"), id.clone()));
    }
    form.push(("language".to_string(), language));
    form.push(("includetags".to_string(), "true".to_string()));
    form.push(("includechildren".to_string(), "true".to_string()));
    let form: Vec<(&str, &str)> = form
        .iter()
        .map(|(key, value)| (key.as_str(), value.as_str()))
        .collect();

    // 官方接口文档未列出 GetDetails，社区唯一稳定验证过的调用是 GET + query。
    // key 会进 URL，所以：这里绝不打印拼好的 URL，错误文本也统一把 key 换成 ***。
    crate::logs::net(
        "http",
        format!(
            "→ 请求官方物品接口 GET {OFFICIAL_API_URL}（{} 条，key 已隐藏）",
            ids.len()
        ),
    );
    let started = Instant::now();
    let mut request = agent_timed(settings.proxy_url().as_deref(), timeout)?.get(OFFICIAL_API_URL);
    for (name, value) in &form {
        request = request.query(name, value);
    }
    let resp = request
        .call()
        .map_err(|err| steam_http_error(err, key, op))?;
    let status = crate::netstat::status_code(&resp);
    let text = crate::netstat::read_text(resp, crate::netstat::NetKind::Workshop);
    crate::logs::net(
        "http",
        format!(
            "← 官方接口 {status} · {}ms · {} 字节",
            started.elapsed().as_millis(),
            text.len()
        ),
    );

    let json: serde_json::Value = serde_json::from_str(&text)
        .map_err(|e| AppError::other(format!("官方接口返回格式异常：{e}")))?;
    // 注意：`IPublishedFileService/GetDetails` 的响应里**没有**顶层 `result`
    // （只有每个 item 自己带一个）。原先按「读不到就当 0」处理，把「字段不存在」
    // 误判成「Steam 拒绝请求」，结果 Key 明明有效、验证却一路报 result=0。
    // 这里改成：只有真的返回了非 1 的 code 才算失败。
    if let Some(code) = json.pointer("/response/result").and_then(|v| v.as_i64()) {
        if code != 1 {
            crate::logs::warn(
                "http",
                format!("官方接口返回 result={code}（{op}，请求 {})", ids.len()),
            );
            return Err(AppError::other(format!("{op}：{}", eresult_hint(code))));
        }
    }
    let mut details = json
        .pointer("/response/publishedfiledetails")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    if details.is_empty() {
        return Err(AppError::other(format!(
            "{op}：Steam 没返回这个物品的信息，可能已被删除或设为私密"
        )));
    }
    // 单个物品也可能带 result != 1（物品不可见 / 需要登录），
    // 全部拿不到才算失败，部分失败交给调用方按 id 跳过。
    let usable: Vec<serde_json::Value> = details
        .iter()
        .filter(|d| d.get("result").and_then(|v| v.as_i64()).unwrap_or(1) == 1)
        .cloned()
        .collect();
    if usable.is_empty() {
        return Err(AppError::other(format!(
            "{op}：Steam 没返回这个物品的信息，可能已被删除或设为私密"
        )));
    }
    details = usable;
    for detail in &mut details {
        if detail
            .get("description")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .is_empty()
        {
            if let Some(desc) = detail.get("file_description").and_then(|v| v.as_str()) {
                detail["description"] = serde_json::Value::String(desc.to_string());
            }
        }
    }
    crate::logs::net(
        "http",
        format!("  官方接口返回 {} 条详情（key 已隐藏）", details.len()),
    );
    Ok(details)
}

/// 设置页的「验证密钥」用：拿探测物品真打一次官方接口，成功才算配好。
pub fn verify_key(key: &str, settings: &Settings) -> AppResult<ProbeResult> {
    let started = Instant::now();
    let probe = [PROBE_ITEM_ID.to_string()];
    // 验证按钮是同步等待的，超时给短一点：网络不通时别让用户对着转圈等半分钟
    match official_details_json(&probe, settings, key, Duration::from_secs(8), "验证未通过") {
        Ok(_) => Ok(ProbeResult {
            ok: true,
            latency_ms: started.elapsed().as_millis() as u64,
            message: "Key 可用，工坊与服务器请求都会带上它".to_string(),
        }),
        // 失败原因已经在 `steam_http_error` 里压成一句人话（含该去改哪里），
        // 这里不再套一层「官方接口不可用」，免得同一句话读起来重复又占行。
        Err(err) => Ok(ProbeResult {
            ok: false,
            latency_ms: started.elapsed().as_millis() as u64,
            message: err.to_string(),
        }),
    }
}

/// 匿名接口批量拉详情：一次请求带 `itemcount=N`。合集必须走批量——逐个问会慢 N 倍。
fn legacy_details_json(ids: &[String], settings: &Settings) -> AppResult<Vec<serde_json::Value>> {
    let language = language_code(WORKSHOP_LANG).to_string();
    let mut form: Vec<(String, String)> = Vec::with_capacity(ids.len() + 2);
    form.push(("itemcount".to_string(), ids.len().to_string()));
    for (index, id) in ids.iter().enumerate() {
        form.push((format!("publishedfileids[{index}]"), id.clone()));
    }
    form.push(("language".to_string(), language));
    let form: Vec<(&str, &str)> = form
        .iter()
        .map(|(key, value)| (key.as_str(), value.as_str()))
        .collect();
    // Steam 接口在跨境网络上会偶发「连上了但不回包」，重试一次能救掉大部分情况，
    // 比让用户看到一句「无法连接」再手动点一次要好。**限流除外**：429 之后立刻再打
    // 一次，等于把自己的限流时间往后推，这种时候应该让调用方去退避。
    let mut last: Option<String> = None;
    let mut json: Option<serde_json::Value> = None;
    let mut limited = false;
    for attempt in 0..2 {
        // 调试窗口里要能看到「到底发了什么、回来什么」，所以把请求/响应都记下来
        crate::logs::net("http", format!("→ 请求物品接口 POST {API_URL}"));
        crate::logs::net(
            "http",
            format!(
                "  入参 · itemcount={} · {}（表单编码）",
                ids.len(),
                ids.join(",")
            ),
        );
        let started = Instant::now();
        // 重试那次只给 8 秒：上一轮已经耗掉 15 秒，再等满就是半分钟没反应
        let attempt_timeout = if attempt == 0 { 15 } else { 8 };
        let request = agent_timed(
            settings.proxy_url().as_deref(),
            Duration::from_secs(attempt_timeout),
        )?
        .post(API_URL)
        // 两次重试都要用到同一份表单；元素是 (&str, &str)，复制出来就行
        .send_form(form.iter().copied());
        match request {
            Ok(resp) => {
                let status = crate::netstat::status_code(&resp);
                let text = crate::netstat::read_text(resp, crate::netstat::NetKind::Workshop);
                let elapsed = started.elapsed().as_millis();
                crate::logs::net(
                    "http",
                    format!(
                        "← {} {} · {}ms · {} 字节",
                        status,
                        status_text(status),
                        elapsed,
                        text.len()
                    ),
                );
                crate::logs::net("http", format!("  返回（完整）：\n{}", body_for_log(&text)));
                if status == 429 {
                    crate::logs::warn("http", "被限流（429）：不再重试，交给调用方退避");
                    limited = true;
                    last = Some(rate_limited_message());
                    break;
                }
                match serde_json::from_str::<serde_json::Value>(&text) {
                    Ok(value) => {
                        let detail = value
                            .pointer("/response/publishedfiledetails/0")
                            .cloned()
                            .unwrap_or(serde_json::Value::Null);
                        crate::logs::net(
                            "http",
                            format!(
                                "  关键字段 · title={} · creator={} · file_size={} · result={}",
                                detail.get("title").and_then(|v| v.as_str()).unwrap_or("-"),
                                detail
                                    .get("creator")
                                    .and_then(|v| v.as_str())
                                    .unwrap_or("-"),
                                detail
                                    .get("file_size")
                                    .and_then(|v| v.as_str())
                                    .unwrap_or("-"),
                                detail
                                    .get("result")
                                    .map(|v| v.to_string())
                                    .unwrap_or_default(),
                            ),
                        );
                        json = Some(value);
                        break;
                    }
                    Err(e) => {
                        crate::logs::warn("http", format!("响应不是合法 JSON：{e}"));
                        last = Some(format!("Steam 返回格式异常: {e}"));
                    }
                }
            }
            Err(err) => {
                let elapsed = started.elapsed().as_millis();
                crate::logs::warn("http", format!("✗ 请求失败 · {elapsed}ms · {err}"));
                // ureq 默认把非 2xx 当错误抛，所以 429 多半是从这里进来的：
                // 别再套一句「无法连接 Steam 接口」，那会把限流说成网络不通
                if matches!(err, ureq::Error::StatusCode(429)) {
                    crate::logs::warn("http", "被限流（429）：不再重试，交给调用方退避");
                    limited = true;
                    last = Some(rate_limited_message());
                    break;
                }
                last = Some(net_hint(err));
            }
        }
        if attempt == 0 {
            crate::logs::warn("http", "600ms 后重试一次");
            std::thread::sleep(Duration::from_millis(600));
        }
    }
    let json = match json {
        Some(value) => value,
        None if limited => {
            return Err(AppError::rate_limited(
                last.unwrap_or_else(rate_limited_message),
            ))
        }
        None => {
            return Err(AppError::other(
                last.unwrap_or_else(|| "请求 Steam 接口失败".to_string()),
            ))
        }
    };

    json.pointer("/response/publishedfiledetails")
        .and_then(|v| v.as_array())
        .cloned()
        .ok_or_else(|| AppError::other("Steam 没有返回物品信息"))
}

/// 单个物品：取第一条并检查 `result`（`!= 1` 表示不存在 / 已删除 / 私有）。
fn detail_json(id: &str, settings: &Settings) -> AppResult<serde_json::Value> {
    let details = details_json(&[id.to_string()], settings)?;
    detail_from_details(id, details)
}

/// 只走匿名接口的单条查询：下载直链专用（官方接口不返回 `file_url`）。
fn legacy_detail_json(id: &str, settings: &Settings) -> AppResult<serde_json::Value> {
    let details = legacy_details_json(&[id.to_string()], settings)?;
    detail_from_details(id, details)
}

fn detail_from_details(
    id: &str,
    mut details: Vec<serde_json::Value>,
) -> AppResult<serde_json::Value> {
    let detail = details
        .pop()
        .ok_or_else(|| AppError::other("Steam 没有返回这个物品的信息"))?;
    let result = detail.get("result").and_then(|v| v.as_i64()).unwrap_or(0);
    if result != 1 {
        return Err(AppError::other(format!(
            "找不到这个工坊物品（id={id}），可能已被删除或设为私有"
        )));
    }
    Ok(detail)
}

/// HTTP 状态码的中文含义，只覆盖会遇到的几个。
fn status_text(code: u16) -> &'static str {
    match code {
        200 => "OK",
        400 => "请求参数有误",
        401 => "未授权",
        403 => "被拒绝（可能需要代理）",
        404 => "不存在",
        429 => "请求过于频繁",
        500..=599 => "服务端错误",
        _ => "",
    }
}

/// 限流的统一说法：界面上够用，同时让批量任务能一眼认出该退避。
fn rate_limited_message() -> String {
    "Steam 接口请求过于频繁（HTTP 429），稍等一会儿再试".to_string()
}

/// 拉取工坊物品详情。
pub fn fetch(id: &str, settings: &Settings, target: Option<&str>) -> AppResult<WorkshopItem> {
    // 路由优先级：Steam 浏览加速开启且运行中 → 全局 HTTP 代理（兜底）→ 直连
    let proxy_desc = match (settings.steam_accel, crate::accel::is_running()) {
        (true, true) => match settings.proxy_url() {
            Some(url) => format!(
                "Steam 浏览加速（不可用时回退 HTTP 代理 {}）",
                crate::workshop::mask_proxy(&url)
            ),
            None => "Steam 浏览加速".to_string(),
        },
        (true, false) => match settings.proxy_url() {
            Some(url) => format!(
                "Steam 浏览加速未运行（回退 HTTP 代理 {}）",
                crate::workshop::mask_proxy(&url)
            ),
            None => "Steam 浏览加速未运行（回退直连）".to_string(),
        },
        (false, _) => match settings.proxy_url() {
            Some(url) => format!("HTTP 代理 {}", crate::workshop::mask_proxy(&url)),
            None => "直连".to_string(),
        },
    };
    crate::logs::net("workshop", format!("代理：{proxy_desc}"));
    crate::logs::net("workshop", format!("解析物品 id={id}"));
    crate::logs::progress("正在请求工坊接口（物品详情）…");
    let detail = detail_json(id, settings)?;
    let title = detail.get("title").and_then(|v| v.as_str()).unwrap_or("?");
    crate::logs::net("workshop", format!("接口返回：{title}"));

    let author_steam_id = detail
        .get("creator")
        .and_then(|v| v.as_str())
        .unwrap_or_default()
        .to_string();
    // 工坊接口返回的中文简介永远是作者手写的英文（Steam 不机器翻译），
    // 真·中文只在 steamcommunity.com 的 HTML 里。这里走代理抓网页、尽力而为，
    // 抓不到就保持 None，界面回退到接口标题/简介。
    // 顺带把接口没有的东西也抠出来：星级、评价数、tag 分组、作者昵称。
    let page = language_token(WORKSHOP_LANG).and_then(|token| {
        crate::logs::progress("正在抓取工坊网页（中文标题 / 评分 / 分类 / 截图 / 作者）…");
        scrape_page(id, token, settings.proxy_url().as_deref())
    });

    // 昵称只有一个来源：上面那个已经下载好的物品页。
    //
    // 曾经还有一条 `profiles/<id>/?xml=1` 的兜底，去掉了：那个接口 429 得很勤
    // （同一出口连着查就限流），失败时还多一次跨境往返；而昵称本来就跟标题、
    // 简介躺在同一页里，网页都抓不到的话它大概率也抓不到。现在拿不到就留空，
    // 界面直接显示作者 SteamID —— 一样能定位到人，比写「未知」有用。
    let author_name = page.as_ref().and_then(|p| p.author_name.clone());
    match &author_name {
        Some(name) => {
            // 抓到了就存进全局缓存：工坊下载的 vpk 大多没有 addoninfo，
            // 列表里那个 `<id>.vpk` 就是靠这份缓存换成作者名的。
            // 键用**作者 SteamID64**（`creator`），不是物品 id——同一个作者的十个 MOD
            // 只有一条昵称，`meta.json` 里记的也是 SteamID64
            crate::authors::remember(&author_steam_id, name);
            crate::logs::info("workshop", format!("作者：{name}（{author_steam_id}）"));
        }
        None => crate::logs::warn(
            "workshop",
            format!(
                "没抓到作者昵称（{author_steam_id}），界面显示 SteamID。\
                 常见原因：steamcommunity.com 被墙，或页面结构变了——可在「设置 → 网络设置」检查全局代理 / Steam 浏览加速"
            ),
        ),
    }
    let state = local_state(id, settings, target);

    let mut item = item_from_detail(id, &detail, author_name, state);

    if let Some(page) = page {
        item.page_ok = true;
        item.cn_title = page.cn_title;
        item.cn_description = page.cn_description;
        item.cn_description_segments = page.cn_description_segments;
        item.rating = page.rating;
        item.rating_count = page.rating_count;
        item.tag_groups = page.tag_groups;
        // 接口没给封面时，用网页上那张大图兜底（否则封面空着、直链也没法复制）
        if item.preview_url.is_none() {
            item.preview_url = page.preview_url;
        }
        item.screenshots = page.screenshots;
        item.parent_collections = page.parent_collections;
        item.required_items = page.required_items;
        crate::logs::info(
            "workshop",
            format!(
                "抓到工坊中文标题：{}",
                item.cn_title.as_deref().unwrap_or("-")
            ),
        );
    }

    Ok(item)
}

/* ---------------- 合集（collection） ---------------- */

/// 合集 `children[]` 的拆解结果。
///
/// `filetype` 为 2 的是「已链接的合集」（`EWorkshopFileType::Collection`）：
/// 它指向另一个合集，自己没有可下载的文件。以前把它当普通子项塞进物品清单，
/// 物品接口会回一张合集封面 jpg，解析页上就多出一条「文件大小 600 KB、
/// 下下来是图片」的假物品。这里按 Steam 网页的做法拆成两拨。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CollectionChildren {
    /// 真正可下载的物品，按 `sortorder`
    pub items: Vec<String>,
    /// 已链接的合集：单独列出来，点开才去解析那个合集
    pub collections: Vec<String>,
}

/// 从 `GetCollectionDetails` 的响应里抠出子项 id（纯函数，方便离线测）。
///
/// 合集：`collectiondetails[0].result = 1` + `children[]`；
/// 普通物品：`result = 9`，返回 `None` 表示「这不是合集」。
fn parse_collection_children(json: &serde_json::Value) -> Option<CollectionChildren> {
    let entry = json.pointer("/response/collectiondetails/0")?;
    if entry.get("result").and_then(|v| v.as_i64()) != Some(1) {
        return None;
    }
    let mut out = CollectionChildren::default();
    for child in entry
        .get("children")
        .and_then(|v| v.as_array())
        .into_iter()
        .flatten()
    {
        let Some(id) = child.get("publishedfileid").and_then(|v| v.as_str()) else {
            continue;
        };
        // 接口按 sortorder 排好返回，这里保持原顺序，只按类型分桶
        if child.get("filetype").and_then(|v| v.as_i64()) == Some(2) {
            out.collections.push(id.to_string());
        } else {
            out.items.push(id.to_string());
        }
    }
    Some(out)
}

/// 问一次「这个 id 是不是合集」。
///
/// - `Ok(Some(children))`：是合集；
/// - `Ok(None)`：接口明确说不是合集；
/// - `Err(..)`：探测本身失败（断网、代理挂了）。
///
/// 最后一种必须和「不是合集」区分开：链接明说了是 list 的时候，
/// 把网络故障当成「不是合集」会退化成去下合集封面那张 jpg。
fn collection_children(id: &str, settings: &Settings) -> AppResult<Option<CollectionChildren>> {
    let form = [("collectioncount", "1"), ("publishedfileids[0]", id)];
    let agent = agent(settings.proxy_url().as_deref())
        .map_err(|e| AppError::other(format!("连接 Steam 失败：{e}")))?;
    crate::logs::net("http", format!("→ POST {COLLECTION_URL}（探测是否合集）"));
    let resp = agent
        .post(COLLECTION_URL)
        .send_form(form)
        .map_err(|e| AppError::other(format!("查询合集信息失败：{e}")))?;
    let text = crate::netstat::read_text(resp, crate::netstat::NetKind::Workshop);
    crate::logs::net("http", format!("← {} 字节", text.len()));
    let json = serde_json::from_str::<serde_json::Value>(&text)
        .map_err(|e| AppError::other(format!("合集信息解析失败：{e}")))?;
    let children = parse_collection_children(&json);
    match &children {
        Some(c) => crate::logs::info(
            "workshop",
            format!(
                "{id} 是合集：{} 个物品，{} 个链接合集",
                c.items.len(),
                c.collections.len()
            ),
        ),
        None => crate::logs::net("http", format!("  {id} 不是合集")),
    }
    Ok(children)
}

/// 拉「已链接的合集」的卡片信息：标题 / 封面 / 件数。
///
/// 标题和封面走详情接口，一次能问 100 个，所以不管有几个链接合集都只多一条请求；
/// 件数只能问合集接口，一个链接合集一条 POST。这两个通常只有一两个，代价可以接受。
///
/// 三类卡片不列：
/// - 已确认是空的（0 件物品）——点进去也只有一片空白；
/// - 接口明确说查不到（`result = 9`）——作者删了或转私密，点了只会报错；
///
/// 但**探测本身失败**（断网、代理挂了）要留占位卡片，件数写成未知，
/// 别因为一次超时就把整块「已链接的合集」静默吞掉。
fn fetch_linked_collections(ids: &[String], settings: &Settings) -> Vec<LinkedCollection> {
    if ids.is_empty() {
        return Vec::new();
    }
    let details = match details_json(ids, settings) {
        Ok(rows) => rows,
        Err(e) => {
            crate::logs::warn(
                "workshop",
                format!("链接合集的详情获取失败（只列编号）：{e}"),
            );
            Vec::new()
        }
    };
    ids.iter()
        .filter_map(|id| {
            let detail = details
                .iter()
                .find(|d| d.get("publishedfileid").and_then(|v| v.as_str()) == Some(id.as_str()));
            let item_count = match collection_children(id, settings) {
                // 嵌套的链接合集只算一件：这一块显示的是「直接包含几件东西」
                Ok(Some(c)) => Some((c.items.len() + c.collections.len()) as u32),
                Ok(None) => {
                    crate::logs::net("http", format!("  链接合集 {id} 已不存在，不列"));
                    return None;
                }
                Err(e) => {
                    crate::logs::warn("workshop", format!("链接合集 {id} 的件数取不到：{e}"));
                    None
                }
            };
            // 空合集不列：0 件物品的卡片点开也没东西，只会在这一排里占位置
            if item_count == Some(0) {
                crate::logs::net("http", format!("  链接合集 {id} 是空的，不列"));
                return None;
            }
            Some(LinkedCollection {
                id: id.clone(),
                title: detail
                    .and_then(|d| d.get("title"))
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.is_empty())
                    .unwrap_or("未命名合集")
                    .to_string(),
                preview_url: detail
                    .and_then(|d| d.get("preview_url"))
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.is_empty())
                    .map(str::to_string),
                item_count,
                views: detail.map(|d| num(d, "views")).unwrap_or(0),
                favorited: detail.map(|d| num(d, "favorited")).unwrap_or(0),
            })
        })
        .collect()
}

/// 拉合集：先拿合集自身（标题/简介/封面），再批量拿所有子项。
///
/// 合集在物品接口里也 `result = 1`，`file_url` 指向的是**封面 jpg**，
/// 所以绝不能把合集当成普通物品丢进下载队列——那会往库里塞一张 60 KB 的图片。
fn fetch_collection(
    id: &str,
    children: &CollectionChildren,
    settings: &Settings,
    target: Option<&str>,
) -> AppResult<WorkshopCollection> {
    crate::logs::progress("正在请求工坊接口（合集信息）…");
    let head = detail_json(id, settings)?;
    let title = head
        .get("title")
        .and_then(|v| v.as_str())
        .unwrap_or("未命名合集")
        .to_string();
    crate::logs::info(
        "workshop",
        format!(
            "合集「{title}」共 {} 个物品，{} 个链接合集",
            children.items.len(),
            children.collections.len()
        ),
    );

    let mut items = Vec::with_capacity(children.items.len());
    let mut loaded = 0;
    for batch in children.items.chunks(DETAILS_PER_CALL) {
        crate::logs::progress(format!(
            "正在获取合集子项详情 {loaded}/{}…",
            children.items.len()
        ));
        let details = details_json(batch, settings)?;
        for child in batch {
            loaded += 1;
            let matched = details.iter().find(|d| {
                d.get("publishedfileid").and_then(|v| v.as_str()) == Some(child.as_str())
            });
            let Some(detail) = matched else {
                crate::logs::warn("workshop", format!("合集里的 {child} 没返回，跳过"));
                continue;
            };
            let result = detail.get("result").and_then(|v| v.as_i64()).unwrap_or(0);
            if result != 1 {
                crate::logs::warn(
                    "workshop",
                    format!("合集里的 {child} 取不到（result={result}），跳过"),
                );
                continue;
            }
            // 子项的作者昵称不逐个去抓：一个合集往往同一作者，白多 N 次跨境请求
            items.push(item_from_detail(
                child,
                detail,
                None,
                local_state(child, settings, target),
            ));
        }
    }

    // 已链接的合集不进物品清单：它们自己就是合集，得单独列一块
    let linked_collections = fetch_linked_collections(&children.collections, settings);

    let description = head
        .get("description")
        .and_then(|v| v.as_str())
        .unwrap_or_default()
        .trim()
        .to_string();
    let (description, description_segments) = prepare_description(&description);

    // 合集页和物品页同源：网页里除了中文文案，还有接口不给的星级 / 评价数 / 标签分组。
    // 抓不到（没代理、被墙、结构变了）就保持空，界面自动隐藏这些块。
    let mut page = PageScrape::default();
    if let Some(token) = language_token(WORKSHOP_LANG) {
        crate::logs::progress("正在抓取工坊网页（中文标题 / 评分 / 分类 / 截图）…");
        if let Some(found) = scrape_page(id, token, settings.proxy_url().as_deref()) {
            page = found;
        }
    }

    let tags = head
        .get("tags")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|t| t.get("tag").and_then(|v| v.as_str()))
                .map(str::to_string)
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();

    Ok(WorkshopCollection {
        id: id.to_string(),
        title,
        description,
        description_segments,
        preview_url: head
            .get("preview_url")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .or(page.preview_url),
        author_steam_id: head
            .get("creator")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string(),
        // 接口给 Unix 秒，与物品一致换算成毫秒
        time_created: num(&head, "time_created") * 1000,
        time_updated: num(&head, "time_updated") * 1000,
        views: num(&head, "views"),
        favorited: num(&head, "favorited"),
        lifetime_favorited: num(&head, "lifetime_favorited"),
        rating: page.rating,
        rating_count: page.rating_count,
        tag_groups: page.tag_groups,
        tags,
        cn_title: page.cn_title,
        cn_description: page.cn_description,
        cn_description_segments: page.cn_description_segments,
        screenshots: page.screenshots,
        linked_collections,
        items,
    })
}

/// 链接形状给出的提示：`/workshop/filedetails` 是合集页，`/sharedfiles/filedetails` 是单个物品页。
///
/// 只当提示用，最终仍以 Steam 接口返回为准——有人会用另一种路径打开同一件东西。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkKind {
    Collection,
    Item,
}

/// 按网址判断类型：合集是 `workshop/`，单个文件是 `sharedfiles/`。
pub fn link_kind(input: &str) -> Option<LinkKind> {
    let lower = input.trim().to_ascii_lowercase();
    if lower.contains("/workshop/") {
        return Some(LinkKind::Collection);
    }
    if lower.contains("/sharedfiles/") {
        return Some(LinkKind::Item);
    }
    None
}

/// 名字像图片 → 多半是合集（合集在物品接口里返回的就是它的封面 jpg）。
fn looks_like_image(filename: Option<&str>) -> bool {
    let Some(name) = filename else {
        return false;
    };
    let lower = name.to_ascii_lowercase();
    [".jpg", ".jpeg", ".png", ".gif", ".webp", ".bmp"]
        .iter()
        .any(|ext| lower.ends_with(ext))
}

/// 解析入口：同一个 ID 两种网址都能打开（`/sharedfiles/` 和 `/workshop/`），
/// 所以不再拿网址形状当判定依据，一律先问接口「是不是合集」。
/// 网址提示只在探测**失败**时才用：明写 `/workshop/` 却探测不了时不能悄悄
/// 退化成单件，否则会把合集封面那张 jpg 当 vpk 下进库。
pub fn lookup(
    id: &str,
    hint: Option<LinkKind>,
    settings: &Settings,
    target: Option<&str>,
) -> AppResult<WorkshopLookup> {
    let mut probe_failed = false;
    match collection_children(id, settings) {
        Ok(Some(children)) => {
            return fetch_collection(id, &children, settings, target)
                .map(WorkshopLookup::Collection);
        }
        Ok(None) => {
            // 接口明确说不是合集，后面直接按单件走，不必再探一次
            crate::logs::net("http", format!("  {id} 不是合集"));
        }
        Err(e) => {
            if hint == Some(LinkKind::Collection) {
                return Err(e);
            }
            crate::logs::warn("workshop", format!("{id} 合集探测失败，先按单件解析：{e}"));
            probe_failed = true;
        }
    }

    let item = fetch(id, settings, target)?;

    // 探测失败时仍可能从物品接口拿到 file_type=2；filename 像图片也是合集的老特征。
    // 这两种情况再确认一次，避免把合集封面 jpg 当普通物品下进库。
    let api_says_collection = num(&item.raw, "file_type") == 2;
    if probe_failed && (api_says_collection || looks_like_image(item.filename.as_deref())) {
        match collection_children(id, settings) {
            Ok(Some(children)) => {
                crate::logs::info(
                    "workshop",
                    format!(
                        "{id} 补探测是合集（{} 个物品 + {} 个链接合集），改按合集展开",
                        children.items.len(),
                        children.collections.len()
                    ),
                );
                return fetch_collection(id, &children, settings, target)
                    .map(WorkshopLookup::Collection);
            }
            Ok(None) => {}
            Err(e) => crate::logs::warn("workshop", format!("{id} 补探测合集失败：{e}")),
        }
    }

    Ok(WorkshopLookup::Item(item))
}

/// 「把整个合集塞进下载队列」只需要的那点信息：有哪些子项、各自叫什么、多大。
///
/// 和工坊详情页那份完整解析（[`fetch_collection`]）的差别只在**不做什么**：
/// 不抓工坊网页（中文标题 / 评分 / 截图）、也不逐个探测链接合集。那两样只有
/// 工坊详情页用得上，却占了整包解析的一大半时间（实测 8.1 秒里约 4.5 秒）；
/// 而浏览器里点「使用 SafeRoom 下载合集」时，用户要的就一件事——赶紧进队列。
#[derive(Debug, Clone)]
pub struct QueueCollection {
    pub id: String,
    /// 接口里的原名（多半是英文）；中文标题由后台补
    pub title: String,
    pub preview_url: Option<String>,
    /// 这个合集挂了几个链接合集。子项为空时用来给一句像样的提示，不用再发请求
    pub linked_count: usize,
    pub items: Vec<QueueItem>,
}

/// 入队用的子项：只留建任务要用的四样东西。
#[derive(Debug, Clone)]
pub struct QueueItem {
    pub id: String,
    pub title: String,
    pub preview_url: Option<String>,
    pub bytes_total: u64,
}

/// 两条请求就够建任务：合集子项列表 + 一份详情。
///
/// 合集自己的详情和子项的详情是同一个接口、同一个批量，把合集 id 一起塞进这
/// 一批里问，就省掉单独一次「合集头」请求（那一次约 1.5 秒）。顺带还能拿到
/// 合集封面和英文名，队列里立刻就有像样的标题，不用等网页抓取。
///
/// 不推 `workshop://progress`：这条跑在深链的后台线程里，工坊页那句提示只在
/// **用户自己点解析**时才该出现。之前这里报了「正在获取合集子项详情 0/N…」，
/// 而解析结束后没人清（清除只发生在界面的 `resolve()` 结束处），于是从网页点
/// 「下载合集」之后，工坊页就永久挂着这行字，看着像卡死了。
pub fn collection_for_queue(id: &str, settings: &Settings) -> AppResult<Option<QueueCollection>> {
    let Some(children) = collection_children(id, settings)? else {
        return Ok(None);
    };
    crate::logs::net(
        "http",
        format!(
            "  合集 {id}：{} 个物品，{} 个链接合集（入队不等网页抓取）",
            children.items.len(),
            children.collections.len()
        ),
    );

    let mut ids = Vec::with_capacity(children.items.len() + 1);
    ids.push(id.to_string());
    ids.extend(children.items.iter().cloned());

    let mut title = String::new();
    let mut preview_url: Option<String> = None;
    let mut items = Vec::with_capacity(children.items.len());
    let mut loaded = 0usize;
    for batch in ids.chunks(DETAILS_PER_CALL) {
        crate::logs::net(
            "http",
            format!(
                "  合集 {id}：取 {}/{} 条详情（含合集头）",
                loaded,
                children.items.len()
            ),
        );
        let details = details_json(batch, settings)?;
        for want in batch {
            let matched = details
                .iter()
                .find(|d| d.get("publishedfileid").and_then(|v| v.as_str()) == Some(want.as_str()));
            let Some(detail) = matched else {
                if want != id {
                    crate::logs::warn("workshop", format!("合集里的 {want} 没返回，跳过"));
                }
                continue;
            };
            if detail.get("result").and_then(|v| v.as_i64()).unwrap_or(0) != 1 {
                // 合集头取不到不是致命：标题先空着，后台补网页那份
                if want != id {
                    crate::logs::warn("workshop", format!("合集里的 {want} 取不到，跳过"));
                }
                continue;
            }
            if want == id {
                title = detail
                    .get("title")
                    .and_then(|v| v.as_str())
                    .unwrap_or_default()
                    .trim()
                    .to_string();
                preview_url = detail
                    .get("preview_url")
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.is_empty())
                    .map(str::to_string);
                continue;
            }
            loaded += 1;
            items.push(QueueItem {
                id: want.clone(),
                title: detail
                    .get("title")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or("未命名物品")
                    .to_string(),
                preview_url: detail
                    .get("preview_url")
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.is_empty())
                    .map(str::to_string),
                bytes_total: num(detail, "file_size"),
            });
        }
    }

    Ok(Some(QueueCollection {
        id: id.to_string(),
        title,
        preview_url,
        linked_count: children.collections.len(),
        items,
    }))
}

/// 后台补合集的中文标题（顺便拿网页上的封面兜底）。
///
/// 就一条 GET，是整包解析里最慢也最不着急的一步：入队不等它，回来了再把队列里
/// 那条任务的名字换成中文。抓不到（没代理 / 页面结构变了）就保持英文名。
///
/// 不推 `workshop://progress`：这条跑在后台，任务早进队列了，这时候在工坊页
/// 顶部闪一句「正在抓取…」只会让人以为解析还没完。
pub fn collection_cn_meta(id: &str, settings: &Settings) -> Option<(String, Option<String>)> {
    let token = language_token(WORKSHOP_LANG)?;
    let page = scrape_page(id, token, settings.proxy_url().as_deref())?;
    let title = page.cn_title.filter(|t| !t.trim().is_empty())?;
    Some((title, page.preview_url))
}

/* ---------------- 工坊浏览（QueryFiles） ---------------- */

/// 浏览列表一页多少条。
///
/// 和 `server-api/worker-query.js` 里的 `NUM_PER_PAGE` 是同一个契约：两边都写死 100，
/// 谁也不该单独改。100 条一次约 240–310KB，正好落在「首屏够多」和「边缘缓存命中率
/// 够高」之间。
pub const BROWSE_PER_PAGE: u32 = 100;

/// `page` 形式的**实测**上限。官方文档写 1000，但 502 页起 Steam 就返回空数组
/// （连 `total` 都不给），L4D2 全库 72938 条却有 730 页。
/// 第 502 页起必须改走 `cursor`；前端按响应的 `next_cursor` 逐页推进。
const BROWSE_PAGE_LIMIT: u32 = 501;

/// 直连时用的官方接口。只有用户显式选了「直连 Steam」
/// （`workshop_relay = "direct"`）才会走到这里，其余（含空串）都走中转。
const QUERY_API_URL: &str = "https://api.steampowered.com/IPublishedFileService/QueryFiles/v1/";

/// 一次最多带几个标签。再多上游只是拼更长的 IN 条件，收益递减。
const BROWSE_MAX_TAGS: usize = 8;

/// 浏览列表里的一条。只保留卡片要显示的字段。
///
/// `QueryFiles` 原始返回有 51 个字段，全塞给前端会让 100 条的响应凭空多出几十 KB
/// （`revision_change_number`、`maybe_inappropriate_*`、`consumer_shortcutid` 之类
/// 全都用不上）。砍字段的代价是这里要跟着上游加字段，但那比每次渲染 5000 个属性便宜。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BrowseItem {
    pub id: String,
    pub title: String,
    pub preview_url: Option<String>,
    pub file_size: u64,
    pub time_created: u64,
    pub time_updated: u64,
    pub subscriptions: u64,
    pub favorited: u64,
    pub views: u64,
    pub tags: Vec<String>,
    pub votes_up: u64,
    pub votes_down: u64,
    pub banned: bool,
    pub is_collection: bool,
    pub short_description: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BrowsePage {
    pub total: u64,
    pub page: u32,
    pub per_page: u32,
    pub items: Vec<BrowseItem>,
    /// Steam 在 `cursor` 深分页时给的下一页游标。`page` 形式没有这个字段。
    /// 前端拿它翻过 501 页上限，普通翻页可以忽略。
    pub next_cursor: Option<String>,
}

/// 前端传来的浏览条件。越界值在 [`browse`] 里夹住，不在这里做校验。
#[derive(Debug, Clone, Default)]
pub struct BrowseQuery {
    pub page: u32,
    /// `recent_updated` / `trend` / `newest` / `top_rated` / `most_subscribed`
    pub sort: String,
    pub search: String,
    pub tags: Vec<String>,
    pub match_all: bool,
    /// 明确排除的标签，Steam 的 `excludedtags`（实测有效）
    pub excluded_tags: Vec<String>,
    /// `include_recent_votes_only`：只看近期有投票的条目，实测 7.3 万 → 1.5 万
    pub recent_votes: bool,
    /// 深分页游标。给了就代替 `page`（第 502 页起只能这样翻）
    pub cursor: Option<String>,
    /// 0 = 物品，1 = 合集（对齐 Steam 的 `EPublishedFileInfoMatchingFileType`）
    pub filetype: u8,
}

/// 规范化之后的浏览条件，两条路径（中转 / 直连）共用一份。
struct BrowsePlan {
    page: u32,
    sort: &'static str,
    query_type: u32,
    search: String,
    tags: Vec<String>,
    match_all: bool,
    excluded_tags: Vec<String>,
    recent_votes: bool,
    /// `include_recent_votes_only` 只在 trend(query_type=3) 下生效，配 days 才有实用数量
    days: u32,
    cursor: Option<String>,
    filetype: u8,
}

impl BrowsePlan {
    fn new(query: &BrowseQuery) -> Self {
        let search: String = query
            .search
            .trim()
            .chars()
            .filter(|c| !c.is_control())
            .take(100)
            .collect();
        let clean_tags = |raw: &[String]| -> Vec<String> {
            raw.iter()
                .map(|t| t.trim().to_string())
                .filter(|t| !t.is_empty() && t.chars().count() <= 40)
                .take(BROWSE_MAX_TAGS)
                .collect()
        };
        let tags = clean_tags(&query.tags);
        // 同一标签既要求又排除只会回空列表；排除侧主动去重。
        let excluded_tags: Vec<String> = clean_tags(&query.excluded_tags)
            .into_iter()
            .filter(|t| !tags.contains(t))
            .collect();
        // 游标是 Steam 生成的不透明串，只做长度/空白清洗，不猜它的内容。
        let cursor = query
            .cursor
            .as_ref()
            .map(|c| c.trim().to_string())
            .filter(|c| !c.is_empty() && c.len() <= 64);
        // `include_recent_votes_only` 实测只在 trend(query_type=3) 下生效；
        // 配 days=7 得到 1.5 万条，不配 days 只有 1936 条（窗口太窄）。
        // 有搜索词时必须让位给 12，否则列表只剩空白卡片，所以搜索时直接忽略这个开关。
        let recent_votes = query.recent_votes && search.is_empty();
        let days = if recent_votes { 7 } else { 0 };
        let sort = if recent_votes {
            "trend"
        } else {
            browse_sort_key(&query.sort)
        };
        Self {
            // 有游标时页码只用于界面回显，不再受 501 的 page 上限约束。
            page: if cursor.is_some() {
                query.page.clamp(1, 1000)
            } else {
                query.page.clamp(1, BROWSE_PAGE_LIMIT)
            },
            // 有搜索词就必须用 12（RankedByTextSearch）：别的排序配 `search_text`
            // 时 Steam 只会回 {result, publishedfileid, language}，列表变一排空白卡片。
            query_type: if recent_votes {
                3
            } else if search.is_empty() {
                browse_query_type(sort)
            } else {
                12
            },
            sort,
            search,
            match_all: query.match_all && !tags.is_empty(),
            tags,
            excluded_tags,
            recent_votes,
            days,
            cursor,
            // 只认 0/1：L4D2 的浏览页就这两类，别的 filetype（美术/视频/指南）没有意义
            filetype: if query.filetype == 0 { 0 } else { 1 },
        }
    }
}

/// 排序名白名单。认不出来一律回「最近更新」——拼错一个 sort 不该让整页空白。
fn browse_sort_key(sort: &str) -> &'static str {
    match sort.trim().to_ascii_lowercase().as_str() {
        "trend" => "trend",
        "newest" => "newest",
        "top_rated" => "top_rated",
        "most_subscribed" => "most_subscribed",
        _ => "recent_updated",
    }
}

/// 排序名 → `EPublishedFileQueryType`。
///
/// 21 是按最后更新：MOD 的价值在「最近还在改」，而 1（按发布日）会把刚上传就没人管
/// 的东西顶在前面，3（trend）又长期被几个老牌热门占着。所以默认 21。
fn browse_query_type(sort: &str) -> u32 {
    match sort {
        "trend" => 3,
        "newest" => 1,
        "top_rated" => 0,
        "most_subscribed" => 9,
        _ => 21,
    }
}

/// 拉一页工坊列表。模式决定链路：匿名走内置中转（Key 在 Worker），
/// 自带 Key 走官方 `QueryFiles` 直连；不再由中转地址字段决定。
pub fn browse(query: &BrowseQuery, settings: &Settings) -> AppResult<BrowsePage> {
    let plan = BrowsePlan::new(query);
    if settings.is_own_key() {
        let key = settings.steam_api_key().ok_or_else(|| {
            AppError::other("API 模式下没有可用的 Steam Web API Key，请到「设置 → 访问模式」填写")
        })?;
        browse_direct(&plan, settings, &key)
    } else {
        browse_via_relay(&settings.effective_relay(), &plan, settings)
    }
}

fn browse_via_relay(relay: &str, plan: &BrowsePlan, settings: &Settings) -> AppResult<BrowsePage> {
    let url = format!("{relay}/query");
    let started = Instant::now();
    crate::logs::net(
        "http",
        format!(
            "→ 工坊浏览（中转）{url} · page={} · 排序 {} · 标签 {} 个{}{}{}{}",
            plan.page,
            plan.sort,
            plan.tags.len(),
            if plan.excluded_tags.is_empty() {
                String::new()
            } else {
                format!(" · 排除 {} 个", plan.excluded_tags.len())
            },
            if plan.recent_votes {
                " · 近期有投票"
            } else {
                ""
            },
            if plan.tags.is_empty() {
                String::new()
            } else {
                format!("（{}）", plan.tags.join(","))
            },
            if plan.search.is_empty() {
                String::new()
            } else {
                format!(" · 搜索「{}」", preview(&plan.search, 30))
            },
        ),
    );

    let agent = agent(settings.proxy_url().as_deref())?;
    let mut request = agent
        .get(&url)
        .query("page", plan.page.to_string())
        .query("sort", plan.sort)
        .query("filetype", plan.filetype.to_string());
    if !plan.search.is_empty() {
        request = request.query("search", &plan.search);
    }
    if !plan.tags.is_empty() {
        request = request.query("tags", plan.tags.join(","));
        request = request.query("matchAll", if plan.match_all { "1" } else { "0" });
    }
    if !plan.excluded_tags.is_empty() {
        request = request.query("excludeTags", plan.excluded_tags.join(","));
    }
    if plan.recent_votes {
        request = request.query("recentVotes", "1");
    }
    if let Some(cursor) = &plan.cursor {
        request = request.query("cursor", cursor);
    }

    // 非 2xx 时要用响应体说明「为什么」，所以不让 ureq 把它变成不带 body 的错误
    let resp = request
        .config()
        .http_status_as_error(false)
        .build()
        .call()
        .map_err(|err| AppError::other(net_hint(err)))?;

    let status = crate::netstat::status_code(&resp);
    if !(200..300).contains(&status) {
        let body = crate::netstat::read_text(resp, crate::netstat::NetKind::Workshop);
        return Err(if status == 429 {
            AppError::rate_limited(
                "工坊列表请求过于频繁（HTTP 429）。等十几秒再翻页，别连着点下一页。",
            )
        } else {
            AppError::other(format!("中转返回 HTTP {status}：{}", preview(&body, 200)))
        });
    }

    // 命中边缘缓存时 Worker 会标 hit：排查「怎么这么慢」时这是第一个要看的值
    let cached = crate::netstat::header_str(&resp, "x-saferoom-cache")
        .unwrap_or("-")
        .to_string();
    let status = crate::netstat::status_code(&resp);
    let text = crate::netstat::read_text(resp, crate::netstat::NetKind::Workshop);
    crate::logs::net(
        "http",
        format!(
            "← 中转 {status} · 缓存 {cached} · {}ms · {} 字节",
            started.elapsed().as_millis(),
            text.len()
        ),
    );

    let json: serde_json::Value = serde_json::from_str(&text)
        .map_err(|e| AppError::other(format!("中转返回格式异常：{e}")))?;
    parse_browse_page(&json, plan.page)
}

/// 自带 Key 模式的工坊浏览；Key 由调用方按模式取好并校验过，失败不回退中转。
fn browse_direct(plan: &BrowsePlan, settings: &Settings, key: &str) -> AppResult<BrowsePage> {
    let app_id: u32 = APP_ID.parse().unwrap_or(550);
    let mut input = serde_json::json!({
        "appid": app_id,
        "creator_appid": app_id,
        "query_type": plan.query_type,
        "numperpage": BROWSE_PER_PAGE,
        "filetype": plan.filetype,
        "cache_max_age_seconds": 120,
        // 这四个返回位是必需的：不带的话搜索只回 id 和 language，列表变空白卡片
        "return_vote_data": true,
        "return_tags": true,
        "return_previews": true,
        "return_short_description": true,
    });
    // page 到 501 就截断，之后只能拿响应里的 next_cursor 继续翻。
    if let Some(cursor) = &plan.cursor {
        input["cursor"] = serde_json::Value::String(cursor.clone());
    } else {
        input["page"] = serde_json::json!(plan.page);
    }
    if !plan.search.is_empty() {
        input["search_text"] = serde_json::Value::String(plan.search.clone());
    }
    if !plan.tags.is_empty() {
        // 标签必须走 `input_json`，而且必须是真数组。
        //
        // 实测：用普通查询参数传 `requiredtags`（逗号分隔 / 重复参数 / `[]` / 数字 id）
        // Steam 全都静默忽略——不报错，直接返回全库 7.2 万条。只有 JSON 形式才筛选。
        // 所以这个函数里所有参数都塞进 input_json，URL 上只留 key。
        input["requiredtags"] = serde_json::json!(plan.tags);
        input["match_all_tags"] = serde_json::Value::Bool(plan.match_all);
    }
    if !plan.excluded_tags.is_empty() {
        // 同样必须是真数组；用查询参数传 Steam 会静默忽略
        input["excludedtags"] = serde_json::json!(plan.excluded_tags);
    }
    if plan.recent_votes {
        input["include_recent_votes_only"] = serde_json::Value::Bool(true);
        // 没有 days 时窗口只有 1936 条，太窄；7 天约 1.5 万条
        input["days"] = serde_json::json!(plan.days);
    }

    let started = Instant::now();
    // key 在 URL 里，所以绝不打拼好的完整地址，错误文本也要过 redact_key
    crate::logs::net(
        "http",
        format!(
            "→ 工坊浏览（直连 {QUERY_API_URL}）· page={} · 排序 {} · key 已隐藏",
            plan.page, plan.sort
        ),
    );
    let agent = agent(settings.proxy_url().as_deref())?;
    let resp = agent
        .get(QUERY_API_URL)
        .query("key", key)
        .query("input_json", input.to_string())
        .call()
        .map_err(|err| steam_http_error(err, key, "工坊浏览失败"))?;

    let status = crate::netstat::status_code(&resp);
    let text = crate::netstat::read_text(resp, crate::netstat::NetKind::Workshop);
    crate::logs::net(
        "http",
        format!(
            "← 直连 {status} · {}ms · {} 字节（key 已隐藏）",
            started.elapsed().as_millis(),
            text.len()
        ),
    );

    let json: serde_json::Value = serde_json::from_str(&text)
        .map_err(|e| AppError::other(format!("Steam 返回格式异常：{e}")))?;
    parse_browse_page(&json, plan.page)
}

fn parse_browse_page(json: &serde_json::Value, page: u32) -> AppResult<BrowsePage> {
    let response = json
        .get("response")
        .ok_or_else(|| AppError::other("浏览结果里没有 response 字段"))?;
    let total = response.get("total").and_then(|v| v.as_u64()).unwrap_or(0);
    let items = response
        .get("publishedfiledetails")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .map(browse_item_from)
                .collect::<Vec<BrowseItem>>()
        })
        .unwrap_or_default();
    // 只有 cursor 请求会回 next_cursor；page 形式没有这个字段。
    let next_cursor = response
        .get("next_cursor")
        .and_then(|v| v.as_str())
        .filter(|c| !c.is_empty())
        .map(str::to_string);
    crate::logs::net(
        "http",
        format!(
            "  浏览结果：total={total}，本页 {} 条{}",
            items.len(),
            if next_cursor.is_some() {
                " · 带 next_cursor"
            } else {
                ""
            }
        ),
    );
    Ok(BrowsePage {
        total,
        page,
        per_page: BROWSE_PER_PAGE,
        items,
        next_cursor,
    })
}

fn browse_item_from(value: &serde_json::Value) -> BrowseItem {
    let text = |key: &str| {
        value
            .get(key)
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string()
    };
    let num = |key: &str| value.get(key).and_then(|v| v.as_u64()).unwrap_or(0);
    BrowseItem {
        id: text("publishedfileid"),
        title: text("title"),
        preview_url: Some(text("preview_url")).filter(|s| !s.is_empty()),
        file_size: num("file_size"),
        time_created: num("time_created"),
        time_updated: num("time_updated"),
        subscriptions: num("subscriptions"),
        favorited: num("favorited"),
        views: num("views"),
        tags: value
            .get("tags")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|t| t.get("tag").and_then(|v| v.as_str()))
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default(),
        votes_up: value
            .pointer("/vote_data/votes_up")
            .and_then(|v| v.as_u64())
            .unwrap_or(0),
        votes_down: value
            .pointer("/vote_data/votes_down")
            .and_then(|v| v.as_u64())
            .unwrap_or(0),
        // 官方接口给布尔，匿名/QueryFiles 给 0/1，两种都认
        banned: value
            .get("banned")
            .map(|v| v.as_bool().unwrap_or_else(|| v.as_u64().unwrap_or(0) != 0))
            .unwrap_or(false),
        // EWorkshopFileType::Collection = 2（注意别和查询参数 filetype=1 混）
        is_collection: num("file_type") == 2,
        short_description: text("short_description"),
    }
}

/// 把 `WORKSHOP_LANG` 这类语言名（`schinese` / `english` …）转成工坊网页能用的 `l=` 参数。
/// API 那条 `language` 参数用数字 code，但网页用 token，两套不一样。
fn language_token(lang: &str) -> Option<&'static str> {
    Some(match lang.trim().to_ascii_lowercase().as_str() {
        "english" | "en" => "english",
        "german" | "de" => "german",
        "french" | "fr" => "french",
        "italian" | "it" => "italian",
        "koreana" | "ko" => "koreana",
        "spanish" | "es" => "spanish",
        "schinese" | "zh-cn" | "zh" => "schinese",
        "tchinese" | "zh-tw" => "tchinese",
        "russian" | "ru" => "russian",
        "thai" | "th" => "thai",
        "japanese" | "ja" => "japanese",
        "portuguese" | "pt" => "portuguese",
        "polish" | "pl" => "polish",
        "brazilian" | "pt-br" => "brazilian",
        "vietnamese" | "vi" => "vietnamese",
        _ => return None,
    })
}

/// 从工坊网页 HTML 里抓到的东西：中文文案 + 接口没有的统计字段。
///
/// 所有字段都是「能抓就抓，抓不到为空」，调用方不需要关心网页结构是否变了。
#[derive(Debug, Clone, Default)]
pub struct PageScrape {
    pub cn_title: Option<String>,
    pub cn_description: Option<String>,
    pub cn_description_segments: Vec<DescSeg>,
    /// 右栏「创建者」第一个人的昵称（网页里的，不用再打 profiles 接口）
    pub author_name: Option<String>,
    /// 同一个人的 SteamID64（网页链接里的 `profiles/<id64>`）。
    /// 自定义主页（`/id/xxx`）拿不到，这时为 `None`——那份只能靠 `creator` 字段补。
    pub author_id: Option<String>,
    pub rating: Option<u8>,
    pub rating_count: Option<u64>,
    pub tag_groups: Vec<TagGroup>,
    /// 封面大图。接口偶尔不给 `preview_url`，这里从网页里兜底抓一份
    pub preview_url: Option<String>,
    pub screenshots: Vec<String>,
    pub parent_collections: Vec<ParentCollection>,
    pub required_items: Vec<RequiredItem>,
}

impl PageScrape {
    /// 一条都没抓到就没必要往返回里塞，也让「没抓到」和「抓到了空」可区分。
    fn is_empty(&self) -> bool {
        self.cn_title.is_none()
            && self.cn_description.is_none()
            && self.author_name.is_none()
            && self.author_id.is_none()
            && self.rating.is_none()
            && self.rating_count.is_none()
            && self.tag_groups.is_empty()
            && self.preview_url.is_none()
            && self.screenshots.is_empty()
            && self.parent_collections.is_empty()
            && self.required_items.is_empty()
    }
}

/// 封面大图：页面上是 `<img id="workshopItemPreviewImageMain" src="...">`。
/// 老版页面把这个 id 挂在 `<div>` 上，背景图写在 `style="background-image:url(...)"`，
/// 所以两种写法都认。去掉查询串——直链带 `?imw=...` 只是缩略尺寸参数。
fn parse_preview_image(html: &str) -> Option<String> {
    const MARKS: [&str; 2] = [
        "id=\"workshopItemPreviewImageMain\"",
        "class=\"workshopItemPreviewImage",
    ];
    for mark in MARKS {
        let Some(at) = html.find(mark) else { continue };
        // 标签可能很长，只在标记后面一小段里找，别抓到别处的图。
        // 上限按字节算，必须回退到字符边界——页面是中文时 `at + 1200` 很容易
        // 落在全角标点中间，硬切会让整个解析任务 panic（实测合集页踩过）。
        let seg = window_from(html, at, 1200);
        for attr in ["src=\"", "url(", "url('"] {
            let Some(p) = seg.find(attr) else { continue };
            let rest = &seg[p + attr.len()..];
            let end = rest
                .find(if attr == "src=\"" { '"' } else { ')' })
                .unwrap_or(rest.len());
            let raw = rest[..end].trim().trim_matches('\'');
            let base = raw.split('?').next().unwrap_or(raw);
            if base.starts_with("http") {
                return Some(base.to_string());
            }
        }
    }
    None
}

/// 轮播图地址：网页把真图藏在 `rgFullScreenshotURLs` 数组里（顺序就是轮播顺序），
/// 缩略图目录里的 `<img src>` 全是 `trans.gif` 占位，不能直接用。
///
/// 返回**去掉查询串**的地址：同一张图有 5000px / 637×358 / 116×65 三种写法，
/// 只差 `?imw=&imh=&ima=&impolicy=...`，前端按显示尺寸自己拼，省得存三份。
fn parse_screenshots(html: &str) -> Vec<String> {
    /// 工坊一页最多挂十几张，留个上限防止结构变化时吃满内存
    const MAX: usize = 24;

    let block = if let Some(i) = html.find("rgFullScreenshotURLs") {
        let end = html[i..].find("];").map(|e| i + e).unwrap_or(html.len());
        &html[i..end]
    } else if let Some(i) = html.find("rgScreenshotURLs") {
        let end = html[i..].find("};").map(|e| i + e).unwrap_or(html.len());
        &html[i..end]
    } else {
        return Vec::new();
    };

    let mut out: Vec<String> = Vec::new();
    let mut pos = 0;
    while let Some(rel) = block[pos..].find("https://images.steamusercontent.com/ugc/") {
        let start = pos + rel;
        // 地址后面紧跟 JS 字符串的收尾单引号
        let end = block[start..]
            .find('\'')
            .map(|e| start + e)
            .unwrap_or(block.len());
        let raw = &block[start..end];
        let base = raw.split('?').next().unwrap_or(raw).trim_end_matches('\\');
        if base.len() > 40 && !out.iter().any(|u| u == base) {
            out.push(base.to_string());
            if out.len() >= MAX {
                break;
            }
        }
        pos = end.max(start + 1);
    }
    out
}

/// 「在 X 的 N 个合集中」里那份清单。
///
/// 每项形如 `<div class="parentCollection" onClick="top.location.href='.../?id=123'">`，
/// 内部再套标题 / 星级 / 件数三个 div。注意不能用 `parentCollection` 做前缀匹配，
/// 否则会把 `parentCollectionTitle` 之类也当成一项。
fn parse_parent_collections(html: &str) -> Vec<ParentCollection> {
    const MARK: &str = "class=\"parentCollection\"";
    let mut out: Vec<ParentCollection> = Vec::new();
    let mut pos = 0;
    while let Some(rel) = html[pos..].find(MARK) {
        let at = pos + rel;
        let end = html[at + MARK.len()..]
            .find(MARK)
            .map(|e| at + MARK.len() + e)
            .unwrap_or(html.len());
        let block = &html[at..end];
        pos = end.max(at + MARK.len());

        let Some(id) = block
            .find("filedetails/?id=")
            .map(|i| {
                block[i + "filedetails/?id=".len()..]
                    .chars()
                    .take_while(|c| c.is_ascii_digit())
                    .collect::<String>()
            })
            .filter(|s| !s.is_empty())
        else {
            continue;
        };

        let title = extract_div_text(block, "parentCollectionTitle")
            .unwrap_or_default()
            .trim()
            .to_string();
        let item_count = extract_div_text(block, "parentCollectionNumChildren")
            .map(|t| t.chars().filter(|c| c.is_ascii_digit()).collect::<String>())
            .and_then(|d| d.parse::<u64>().ok());
        // 星级图 `.../5-star.png`，和列表页同一套素材
        let rating = block
            .find("class=\"fileRating\"")
            .map(|i| &block[i..])
            .and_then(|seg| {
                let src = seg.find("src=\"")? + 5;
                let rest = &seg[src..];
                let end = rest.find('"').unwrap_or(rest.len());
                let name = rest[..end].split('?').next()?.rsplit('/').next()?;
                name.trim_end_matches("-star.png").parse::<u8>().ok()
            })
            .filter(|r| (1..=5).contains(r));

        if title.is_empty() && item_count.is_none() {
            continue;
        }
        if out.iter().any(|c| c.id == id) {
            continue;
        }
        out.push(ParentCollection {
            id,
            title,
            item_count,
            rating,
        });
    }
    out
}

/// 「必需物品」区块（Required items）。
///
/// 真实页面有两种写法，都要认：
/// ```html
/// <!-- 现在这份（2026-11）：名字直接写在 requiredItem 里，链接包在外层 -->
/// <div class="requiredItemsContainer" id="RequiredItems">
///   <a href=".../filedetails/?id=3558049615">
///     <div class="requiredItem">NekoShaders &amp; L4N</div>
///   </a>
/// </div>
///
/// <!-- 旧写法：链接和图都在 requiredItem 内部 -->
/// <div class="requiredItem">
///   <a href=".../filedetails/?id=3558049615">
///     <img src="..."> <div class="requiredItemTitle">NekoShaders &amp; L4N</div>
///   </a>
/// </div>
/// ```
/// 只在容器里找：页面别处（相关物品 / 合集）也有 `filedetails/?id=`，
/// 全文扫会把整页的推荐都算成依赖。
fn parse_required_items(html: &str) -> Vec<RequiredItem> {
    let Some(start) = html
        .find("class=\"requiredItemsContainer\"")
        .or_else(|| html.find("id=\"RequiredItems\""))
        .or_else(|| html.find("id=\"requiredItems\""))
    else {
        return Vec::new();
    };
    // 容器后面跟着别的区块，没必要扫完整页；给个上限，结构变了也不至于太慢。
    // 上限必须回退到字符边界，否则中文页面里按字节切会 panic。
    let mut end = html.len().min(start + 40_000);
    while end > start && !html.is_char_boundary(end) {
        end -= 1;
    }
    let region = &html[start..end];
    const MARK: &str = "class=\"requiredItem\"";
    let mut out: Vec<RequiredItem> = Vec::new();
    let mut pos = 0;
    while let Some(rel) = region[pos..].find(MARK) {
        let at = pos + rel;
        let end = region[at + MARK.len()..]
            .find(MARK)
            .map(|e| at + MARK.len() + e)
            .unwrap_or(region.len());
        let block = &region[at..end];
        pos = end.max(at + MARK.len());

        // 只在这一项自己的范围里找 id / 封面。
        //
        // block 一直切到下一项（或者容器末尾 40KB），里面还塞着「创建者」等区块：
        // 往里找 `filedetails/?id=` 会抓到后面某个无关链接（真实踩过：依赖 id 变成
        // 作者主页的 id、封面变成作者头像）。所以先按 `</a>`（新页面把链接包在外面）
        // 或第一个 `</div>`（旧页面）把这一项裁出来。
        let item_end = block
            .find("</a>")
            .map(|i| i + 4)
            .or_else(|| block.find("</div>").map(|i| i + 6))
            // 600 字节只是兜底上限，落到汉字中间会 panic，交给 window_from 回退
            .unwrap_or_else(|| window_from(block, 0, 600).len());
        let item = &block[..item_end];

        // id 有两种位置：新页面把 <a> 包在 requiredItem 外面（在前文），
        // 旧页面把 <a> 放在 requiredItem 里面。先在项内找，找不到再往前回看。
        // 往前回看只取最近的一个 —— 每一项的 <a> 就紧贴着自己的 requiredItem。
        let take_id = |text: &str, at: usize| -> Option<String> {
            let digits: String = text[at + "filedetails/?id=".len()..]
                .chars()
                .take_while(|c| c.is_ascii_digit())
                .collect();
            if digits.is_empty() {
                None
            } else {
                Some(digits)
            }
        };
        let id = item
            .find("filedetails/?id=")
            .and_then(|i| take_id(item, i))
            .or_else(|| {
                region[..at]
                    .rfind("filedetails/?id=")
                    .and_then(|i| take_id(&region[..at], i))
            });
        let Some(id) = id else {
            continue;
        };
        // 标题：新页面直接写在 requiredItem 里（`<div class="requiredItem">名字</div>`），
        // 旧页面才有 `requiredItemTitle` 这层。两种都试，文本统一过一遍实体解码。
        let title = extract_div_text(block, "requiredItemTitle")
            .map(|t| t.trim().to_string())
            .filter(|t| !t.is_empty())
            .or_else(|| {
                let body = &block[MARK.len()..];
                let from = body.find('>')? + 1;
                let to = body[from..].find("</div>")? + from;
                let text = html_to_text(&body[from..to]);
                let text = text.trim();
                if text.is_empty() {
                    None
                } else {
                    Some(text.to_string())
                }
            })
            .unwrap_or_default();
        if title.is_empty() {
            continue;
        }
        // 项内第一张图就是这一项的封面（`requiredItemImage` 的 img）；新版页面没有图
        let preview_url = item.find("<img").and_then(|i| {
            let seg = &item[i..];
            let src = seg.find("src=\"")? + 5;
            let rest = &seg[src..];
            let e = rest.find('"')?;
            Some(rest[..e].to_string())
        });
        if out.iter().any(|r| r.id == id) {
            continue;
        }
        out.push(RequiredItem {
            id,
            title,
            preview_url,
        });
    }
    out
}

// ---------------------------------------------------------------------------
// 工坊网页的节流 + 限流熔断
//
// `steamcommunity.com` 是按出口 IP 限流的，而且**不是**「一旦开始就全挡」：实测
// 200 和 429 交错出现，一半一半。所以光有「连续几次」的熔断兜不住——永远凑不齐
// 连续。这里两条一起用：
//
// 1. 节流：两次网页请求之间至少隔 [`PAGE_MIN_GAP`]，把整体速率压到能过的水平；
// 2. 熔断：最近 [`PAGE_WINDOW`] 次里被挡到 [`PAGE_WINDOW_BLOCK_LIMIT`] 次（或连着
//    三次被挡），就整体停 [`PAGE_COOLDOWN`]，冷却期内一个包都不发。
//
// 为什么值得：批量补全一次几千条，每条的网页抓取都是一个来回。原来看见 429 也照发
// 不误（实测 152 次请求里 151 次 429），既拖几个小时，又让限流一直续期。网页拿不到
// 不影响主流程——标题/简介/标签本来就从接口来，只有「真·中文标题」和评分截图是网页
// 独有的，晚一点补没有损失。
// ---------------------------------------------------------------------------

/// 两次网页请求之间的最小间隔。steamcommunity 对匿名抓取卡得很紧，实测 2~4 秒
/// 一条的节奏还能过一半，再快基本全是 429。
const PAGE_MIN_GAP: Duration = Duration::from_secs(2);
/// 连着这么多次被挡就直接停（不用等窗口填满）。
const PAGE_BLOCK_LIMIT: u32 = 3;
/// 滑动窗口长度，以及窗口内被挡几次就熔断。
const PAGE_WINDOW: usize = 8;
const PAGE_WINDOW_BLOCK_LIMIT: usize = 5;
/// 冷却时长：留够让 Steam 那边把计数清零。
const PAGE_COOLDOWN: Duration = Duration::from_secs(10 * 60);

struct PageGate {
    /// 下一个「可以开始请求」的时刻。节流靠它排队，并发调用也不会挤在一起。
    next_slot: Option<Instant>,
    /// 最近几次的结果（true = 被挡），用来判断是不是在被整体限流。
    window: std::collections::VecDeque<bool>,
    /// 连续被挡次数。
    streak: u32,
    /// 冷却到期时刻。
    cooldown_until: Option<Instant>,
}

impl PageGate {
    const fn new() -> Self {
        Self {
            next_slot: None,
            window: std::collections::VecDeque::new(),
            streak: 0,
            cooldown_until: None,
        }
    }

    fn cooling(&self) -> bool {
        self.cooldown_until
            .is_some_and(|until| until > Instant::now())
    }

    /// 测试用：这些是进程级静态量，测完不能留给别人。
    #[cfg(test)]
    fn reset(&mut self) {
        self.window.clear();
        self.streak = 0;
        self.cooldown_until = None;
        self.next_slot = None;
    }
}

static PAGE_GATE: Mutex<PageGate> = Mutex::new(PageGate::new());

fn page_lock() -> std::sync::MutexGuard<'static, PageGate> {
    // 这把锁里没有可能在 panic 的同时留下半截状态的逻辑，毒掉了直接用内层值
    PAGE_GATE.lock().unwrap_or_else(|e| e.into_inner())
}

/// 网页是否正在限流冷却期。批量任务据此跳过「只差中文标题」的条目。
pub(crate) fn page_cooling_down() -> bool {
    page_lock().cooling()
}

/// 排队拿一个发送槽位：冷却期返回 `false`（一个包都不发），否则等到轮到自己。
///
/// 槽位在**睡眠之前**就写进 `next_slot`，所以多个线程同时来也是严格串行的。
fn page_take_slot() -> bool {
    let wait = {
        let mut gate = page_lock();
        if gate.cooling() {
            return false;
        }
        let now = Instant::now();
        let start = gate.next_slot.map_or(now, |slot| slot.max(now));
        gate.next_slot = Some(start + PAGE_MIN_GAP);
        start.saturating_duration_since(now)
    };
    if !wait.is_zero() {
        std::thread::sleep(wait);
    }
    true
}

/// 记一次结果。返回 `Some((连续被挡次数, 窗口内被挡次数))` 表示**这一次刚进入冷却**，
/// 调用方据此只打一行日志——冷却期里的几千条不该再各打一行。
fn page_record(blocked: bool) -> Option<(u32, usize)> {
    let mut gate = page_lock();
    if blocked {
        gate.streak += 1;
    } else {
        gate.streak = 0;
    }
    gate.window.push_back(blocked);
    while gate.window.len() > PAGE_WINDOW {
        gate.window.pop_front();
    }
    let hits = gate.window.iter().filter(|b| **b).count();
    let trip = gate.streak >= PAGE_BLOCK_LIMIT
        || (gate.window.len() >= PAGE_WINDOW && hits >= PAGE_WINDOW_BLOCK_LIMIT);
    if !trip {
        return None;
    }
    let already = gate.cooling();
    gate.cooldown_until = Some(Instant::now() + PAGE_COOLDOWN);
    (!already).then_some((gate.streak, hits))
}

/// 测试用：把门状态清干净（这些是进程级静态量，测完不能留给别人）。
#[cfg(test)]
fn page_reset_for_test() {
    page_lock().reset();
}

/// 从工坊网页 HTML 里抠中文标题/简介、星级、评价数和 tag 分组。
///
/// 必须走代理：国内直连 steamcommunity.com 不通。失败一律返回 `None`，不影响主流程。
/// 合集页和物品页共用同一个 URL 形状（`sharedfiles` 对合集会被 302 到 `workshop` 页），
/// 所以两处都调这一个函数。
fn scrape_page(id: &str, token: &str, proxy: Option<&str>) -> Option<PageScrape> {
    // 排队拿发送槽位：冷却期直接不发，正常时也保证两次请求之间隔开
    if !page_take_slot() {
        return None;
    }
    let url = format!("https://steamcommunity.com/sharedfiles/filedetails/?id={id}&l={token}");
    let client = match agent(proxy) {
        Ok(c) => c,
        Err(e) => {
            crate::logs::warn("workshop", format!("中文抓取建连失败：{e}"));
            return None;
        }
    };
    crate::logs::net("http", format!("→ GET {url}（抓中文标题/简介/评分/标签）"));
    let resp = match client
        .get(&url)
        .header("Accept-Language", "zh-CN,zh;q=0.9")
        .config()
        .timeout_global(Some(Duration::from_secs(12)))
        .build()
        .call()
    {
        Ok(r) => r,
        // ureq 默认把非 2xx 当错误抛，所以 403/429 是从这里进来的——**必须先认出来**，
        // 否则「记账」永远走不到，熔断形同虚设（实测漏了这一步：72 次请求 63 次 429，
        // 一次都没熔断）。
        Err(ureq::Error::StatusCode(code)) if matches!(code, 403 | 429) => {
            if let Some((streak, hits)) = page_record(true) {
                crate::logs::warn(
                    "workshop",
                    format!(
                        "工坊网页被限流（HTTP {code}；连挡 {streak} 次，最近 {PAGE_WINDOW} 次里\
                         挡了 {hits} 次）：先停 {} 分钟不再抓网页，这期间的条目只用接口数据，\
                         标题/简介照常补",
                        PAGE_COOLDOWN.as_secs() / 60
                    ),
                );
                return None;
            }
            crate::logs::warn(
                "workshop",
                format!("工坊页面请求失败：http status: {code}（可在「设置 → 网络设置」检查代理）"),
            );
            return None;
        }
        Err(e) => {
            crate::logs::warn(
                "workshop",
                format!("工坊页面请求失败：{e}（可在「设置 → 网络设置」检查代理）"),
            );
            return None;
        }
    };
    let status = crate::netstat::status_code(&resp);
    if status != 200 {
        // 403/429 都是「同一个出口被挡住了」，继续逐条重试只会更糟：冷却一段时间。
        // 其余状态（404 之类）是个别页面的问题，不该连坐整体。
        if matches!(status, 403 | 429) {
            if let Some((streak, hits)) = page_record(true) {
                crate::logs::warn(
                    "workshop",
                    format!(
                        "工坊网页被限流（HTTP {status}；连挡 {streak} 次，最近 {PAGE_WINDOW} 次里\
                         挡了 {hits} 次）：先停 {} 分钟不再抓网页，这期间的条目只用接口数据，\
                         标题/简介照常补",
                        PAGE_COOLDOWN.as_secs() / 60
                    ),
                );
                return None;
            }
        }
        crate::logs::warn("workshop", format!("工坊页面返回 {status}"));
        return None;
    }
    // 这一条通了：连续计数归零，窗口里记一笔成功
    page_record(false);
    // 读取失败（连接中断 / 超限）当作没采集到，外层退回接口数据
    let html = crate::netstat::read_text(resp, crate::netstat::NetKind::Workshop);
    if html.is_empty() {
        crate::logs::warn("workshop", "工坊页面读取不到内容，跳过采集");
        return None;
    }

    let title = extract_div_text(&html, "workshopItemTitle")
        .unwrap_or_default()
        .trim()
        .to_string();
    // 简介要留 HTML：正文里的 `<a>` 是唯一能拿到外链地址的地方（裸地址由 `linkify_segments` 补）
    let desc_segments = description_inner(&html, "workshopItemDescription")
        .map(html_description_segments)
        .map(linkify_segments)
        .map(trim_segments_edges)
        .unwrap_or_default();
    let desc = segments_text(&desc_segments);
    let (rating, rating_count) = parse_rating(&html);
    let tag_groups = parse_tag_groups(&html);
    let preview_url = parse_preview_image(&html);
    let screenshots = parse_screenshots(&html);
    let parent_collections = parse_parent_collections(&html);
    let required_items = parse_required_items(&html);
    let author_name = parse_creator_name(&html);
    let author_id = parse_creator_id(&html);
    let page = PageScrape {
        cn_title: (!title.is_empty()).then_some(title),
        cn_description: (!desc.is_empty()).then_some(desc),
        cn_description_segments: desc_segments,
        author_name,
        author_id,
        rating,
        rating_count,
        tag_groups,
        preview_url,
        screenshots,
        parent_collections,
        required_items,
    };
    if page.is_empty() {
        crate::logs::warn(
            "workshop",
            format!("工坊页面没抠到任何可用字段（HTML {} 字节）", html.len()),
        );
        return None;
    }
    crate::logs::info(
        "workshop",
        format!(
            "网页抓取：标题={} · 作者={} · 星级={} · 评价={} · 标签组={} · 封面={} · 轮播图={} · 所属合集={}",
            page.cn_title.as_deref().unwrap_or("-"),
            page.author_name.as_deref().unwrap_or("-"),
            page.rating.map(|r| r.to_string()).unwrap_or_else(|| "-".into()),
            page.rating_count
                .map(|c| c.to_string())
                .unwrap_or_else(|| "-".into()),
            page.tag_groups.len(),
            page.preview_url.as_deref().unwrap_or("-"),
            page.screenshots.len(),
            page.parent_collections.len()
        ),
    );
    Some(page)
}

/// 作者昵称（网页里的那份）。
///
/// 右栏「创建者」是 `<div class="creatorsBlock">`，里面每个合作者一块
/// `<div class="friendBlockContent">昵称<br><span class="friendSmallText">…</span></div>`，
/// **第一块就是创作者本人**，后面跟的是合作者，所以只取第一块。
///
/// 这是昵称的**唯一来源**。以前还打过 `profiles/<steamID64>/?xml=1` 当兜底，
/// 那个接口限流极凶（同一个出口连着查就 429），已经去掉；这条信息本来就在
/// 已经下载下来的简介页面里，抓不到就由界面显示 SteamID。
fn parse_creator_name(html: &str) -> Option<String> {
    const BLOCK: &str = "class=\"creatorsBlock\"";
    const MARK: &str = "class=\"friendBlockContent\"";
    /// 昵称再长也就几十个字符，截断点只是防止结构变了把整页文本吸进来
    const MAX_CHARS: usize = 80;

    let at = html.find(BLOCK)?;
    let block = &html[at..];
    let start = block.find(MARK)? + MARK.len();
    let rest = &block[start..];
    let end = rest
        .find("<br")
        // 200 字节只是兜底上限；昵称带中文时硬切会 panic，按字符边界回退
        .unwrap_or_else(|| window_from(rest, 0, 200).len());
    let name = html_to_text(&rest[..end]);
    let name = name.trim();
    if name.is_empty() || name.chars().count() > MAX_CHARS {
        return None;
    }
    Some(name.to_string())
}

/// 从 `at` 往后切最多 `max` 字节，**不切开多字节字符**。
///
/// `at` 都来自 `find`（找的是纯 ASCII 标记），本身就是字符边界；但 `at + max`
/// 会落在一个汉字或 emoji 中间——`&html[at..at + 4000]` 在带中文简介的页面上
/// 会直接 panic（`end byte index … is not a char boundary`），整个解析任务跟着挂。
/// 工坊页的中文简介一大把，所以不能赌页面是纯 ASCII。
fn window_from(s: &str, at: usize, max: usize) -> &str {
    let mut end = (at + max).min(s.len());
    while end > at && !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[at..end]
}

/// 右栏「创建者」第一个人的 SteamID64。
///
/// 昵称旁边那个头像链接是 `steamcommunity.com/profiles/<id64>/`——一个数字就是
/// 作者的身份，昵称改了它也不变，正好当 `author-cache.json` 的键。作者用了自定义
/// 主页（`/id/customname`）时这里没有 id，返回 None，调用方改用接口的 `creator`。
fn parse_creator_id(html: &str) -> Option<String> {
    const BLOCK: &str = "class=\"creatorsBlock\"";
    const MARK: &str = "profiles/";
    /// 只在创造者区块里找，别扫到页面别处（截图/合集的链接也可能是 profiles/）
    const WINDOW: usize = 4000;

    let at = html.find(BLOCK)?;
    let block = window_from(html, at, WINDOW);
    let mut rest = block;
    while let Some(idx) = rest.find(MARK) {
        let tail = &rest[idx + MARK.len()..];
        let digits: String = tail.chars().take_while(|c| c.is_ascii_digit()).collect();
        if crate::authors::is_steam_id64(&digits) {
            return Some(digits);
        }
        rest = tail;
    }
    None
}

/// 工坊网页上的简介（MOD 详情页用）。
///
/// 这里有意的只抓两样东西：标题和简介。详情面板已经知道了 MOD 是谁，
/// 不需要评分、截图、所属合集那一整套，抓完直接用。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PageDesc {
    pub id: String,
    /// 网页标题（同一条物品的 `cn_title`，拿不到就是 `None`）
    pub title: Option<String>,
    /// 网页上的作者昵称：详情面板里本地 meta 没有作者时用它兜底
    pub author_name: Option<String>,
    /// 作者 SteamID64（网页「创建者」链接里的；自定义主页时为 None）。
    /// 作者缓存的键，`authors_fill` 用它把昵称写到正确的人名下。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub author_id: Option<String>,
    /// 纯文本版简介，`segments` 为空时界面直接显示这段
    pub description: String,
    /// 带链接的分段版简介
    pub segments: Vec<DescSeg>,
    /// 工坊页「必需物品」区块（前置 MOD）。校验 / 详情抓同一页时顺手带回来，
    /// 存进 meta.json 的 `requiredItems`，详情面板的「前置依赖」读的就是它。
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub required_items: Vec<RequiredItem>,
}

/// 简介缓存有效期：同一条 MOD 反复开关详情面板不该反复走跨境网络
const DESC_TTL: Duration = Duration::from_secs(600);

static DESC_CACHE: OnceLock<Mutex<HashMap<String, (Instant, PageDesc)>>> = OnceLock::new();

fn desc_cache() -> &'static Mutex<HashMap<String, (Instant, PageDesc)>> {
    DESC_CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// 简介缓存里现在有几条（调试面板显示用）。
pub fn desc_cache_len() -> usize {
    desc_cache().lock().map(|c| c.len()).unwrap_or(0)
}

/// 只取工坊接口的物品信息（标题 / 作者 / 发布时间 / 简介 / 标签）。
///
/// 下载完成和「补全信息」都用它把工坊元数据落到 `meta.json`。
/// 标签只能来自这里：绝大多数 MOD 的 addoninfo 没有 `addonTags`，
/// 不存这一份，列表的「标签」列永远是空的。
/// 工坊侧「这一件现在是什么版本」：最后更新时间 + 文件大小（都是毫秒 / 字节）。
///
/// 检查更新只需要这两个数，所以**不抓网页**（`item_meta` 会去 scrape_page，
/// 一个物品一次要几百毫秒到几秒，几十个 MOD 排队检查根本受不了）。
pub fn remote_stamp(id: &str, settings: &Settings) -> AppResult<(u64, u64)> {
    let detail = detail_json(id, settings)?;
    // 接口给的是秒，库内一律用毫秒
    let updated = num(&detail, "time_updated").saturating_mul(1000);
    // `file_size` 是**字符串**（"9052331"），直接 as_u64 会永远拿到 0
    let size = num(&detail, "file_size");
    Ok((updated, size))
}

pub fn item_meta(id: &str, settings: &Settings) -> AppResult<WorkshopItem> {
    let detail = detail_json(id, settings)?;
    let creator = detail
        .get("creator")
        .and_then(|v| v.as_str())
        .unwrap_or_default()
        .to_string();
    // 昵称来自网页那份（下载/补全时本来就要抓这一页，顺带就有）。
    // 网页没抓到就查库内缓存，缓存也没有才留空——界面按 id 显示 SteamID。
    // 不再请求 `profiles/<id>/?xml=1`：它 429 得很勤，代价大于收益。
    let page = language_token(WORKSHOP_LANG)
        .and_then(|token| scrape_page(id, token, settings.proxy_url().as_deref()));
    let author = page
        .as_ref()
        .and_then(|p| p.author_name.clone())
        .or_else(|| crate::authors::name(&creator));
    if let Some(name) = &author {
        crate::authors::remember(&creator, name);
    }
    let mut item = item_from_detail(id, &detail, author, None);
    // 网页那份标题/简介是同一页带回来的，不额外请求：接口的 `title` 是作者的
    // 默认语言（常常是英文），中文标题只在 HTML 里（`workshopItemTitle`）。
    // 下载收尾写 `meta.json` 时要的正是这一份，见 `downloads::run_task`。
    if let Some(page) = page {
        item.page_ok = true;
        item.cn_title = page.cn_title;
        item.cn_description = page.cn_description;
        item.cn_description_segments = page.cn_description_segments;
        // 下载收尾写 meta.json 要存依赖关系，和 fetch_item 那条路径保持一致。
        item.required_items = page.required_items;
    }
    Ok(item)
}

/// 只打接口、**不抓网页**的物品详情。
///
/// 给「调用方已经另外并发抓了网页那份」的场景用（校验单条就是：中文简介必须来
/// 自网页，接口那份是作者原文）。[`item_meta`] 会顺手抓一次页面拿昵称，这里不抓——
/// 同样的页面抓两遍纯属浪费一个跨境往返，昵称交给调用方用网页那份补。
pub fn item_api(id: &str, settings: &Settings) -> AppResult<WorkshopItem> {
    let detail = detail_json(id, settings)?;
    // 昵称先用库里缓存的（列表上早就存过），缓存没有就留空。
    // 查缓存要用作者 SteamID64，不是物品 id
    let author = crate::authors::name(creator_of(&detail));
    Ok(item_from_detail(id, &detail, author, None))
}

/// 接口详情里的 `creator`：作者 SteamID64（物品没作者时是空串）。
fn creator_of(detail: &serde_json::Value) -> &str {
    detail
        .get("creator")
        .and_then(|v| v.as_str())
        .unwrap_or_default()
}

/// 批量取工坊物品详情（接口一次最多 100 个）。
///
/// 给「按最新标准重刷整个库」用：1300 多个 MOD 逐个请求既慢又会被限流，
/// 分批走一次接口把 `creator` / 统计数 / 直链全拿回来。
///
/// **昵称不在这里抓**：网页一页一个请求，批量场景必然 429。这里只查库内
/// `author-cache.json`，查不到就留空——界面退回显示作者 SteamID。
///
/// 已删除 / 转私有的物品（`result != 1`）直接跳过，不返回占位项。
pub fn items_meta(ids: &[String], settings: &Settings) -> AppResult<Vec<WorkshopItem>> {
    const BATCH: usize = 100;
    let mut out = Vec::with_capacity(ids.len());
    for batch in ids.chunks(BATCH) {
        let details = details_json(batch, settings)?;
        for detail in &details {
            let result = detail.get("result").and_then(|v| v.as_i64()).unwrap_or(0);
            if result != 1 {
                continue;
            }
            // 返回顺序不保证和入参一致，按 `publishedfileid` 认领
            let id = detail
                .get("publishedfileid")
                .and_then(|v| v.as_str())
                .map(str::to_string)
                .or_else(|| {
                    // 极少数情况下没有这个字段，退回按位置对
                    let index = details.iter().position(|d| std::ptr::eq(d, detail))?;
                    batch.get(index).cloned()
                });
            let Some(id) = id else { continue };
            let name = crate::authors::name(creator_of(detail));
            out.push(item_from_detail(&id, detail, name, None));
        }
    }
    Ok(out)
}

/// 只取「工坊网页简体中文页」上的标题和简介。
///
/// 不管别处用的是哪个 `l=` 参数，这里一律要 `schinese`：
/// 用户要的就是中文那份文案，接口返回的作者原文对中文界面没意义。
pub fn page_desc(id: &str, settings: &Settings) -> Option<PageDesc> {
    if let Ok(cache) = desc_cache().lock() {
        if let Some((at, hit)) = cache.get(id) {
            if at.elapsed() < DESC_TTL {
                crate::logs::info("workshop", format!("简介命中缓存：{id}"));
                return Some(hit.clone());
            }
        }
    }

    let page = scrape_page(id, "schinese", settings.proxy_url().as_deref())?;
    let author_id = page.author_id.clone();
    let description = page.cn_description.unwrap_or_default();
    // 简介为空也可能还有作者/标题/前置：面板里那几样都要用，别一起丢掉
    if description.is_empty()
        && page.cn_title.is_none()
        && page.author_name.is_none()
        && page.required_items.is_empty()
    {
        return None;
    }
    let out = PageDesc {
        id: id.to_string(),
        title: page.cn_title,
        author_name: page.author_name,
        author_id: author_id.clone(),
        description,
        segments: page.cn_description_segments,
        required_items: page.required_items,
    };
    // 打开详情面板是最常见的「顺手拿到昵称」的时机，存下来给列表用。
    // 键是作者 SteamID64；作者用自定义主页时网页里没有 id，那就等接口的 `creator` 那份
    if let (Some(name), Some(author_id)) = (&out.author_name, author_id.as_deref()) {
        crate::authors::remember(author_id, name);
    }
    if let Ok(mut cache) = desc_cache().lock() {
        // 简单封顶：缓存只是省网络，条目多了直接清掉重来，不做 LRU
        if cache.len() > 64 {
            cache.clear();
        }
        cache.insert(id.to_string(), (Instant::now(), out.clone()));
    }
    crate::logs::info(
        "workshop",
        format!("网页简介 {} 字（{id}）", out.description.chars().count()),
    );
    Some(out)
}

/// 同 [`page_desc`]，但**无视 10 分钟缓存**先抓一次。
///
/// 详情面板的「重新获取」按钮就用它：用户点这个按钮的意思就是「我不信你手上
/// 那份，去网上再看一眼」，还回缓存等于骗人。抓失败时缓存里那份也一并作废，
/// 免得界面继续显示过期内容。
pub fn page_desc_fresh(id: &str, settings: &Settings) -> Option<PageDesc> {
    if let Ok(mut cache) = desc_cache().lock() {
        cache.remove(id);
    }
    page_desc(id, settings)
}

/// 网页评分：`<div class="fileRatingDetails"><img src="…/5-star_large.png">`。
/// 星级只可能是 1–5 的整数（Steam 不支持半星），从图片文件名里取。
fn parse_rating(html: &str) -> (Option<u8>, Option<u64>) {
    let rating = html.find("fileRatingDetails").and_then(|at| {
        // 只看这一段，避免误伤页面别处的 `-star_` 图片
        let seg = window_from(html, at, 400);
        let star = seg.find("-star")?;
        let head = &seg[..star];
        let digits: String = head
            .chars()
            .rev()
            .take_while(|c| c.is_ascii_digit())
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();
        digits.parse::<u8>().ok().filter(|v| (1..=5).contains(v))
    });

    let rating_count = extract_div_text(html, "numRatings").and_then(|text| {
        let digits: String = text.chars().filter(|c| c.is_ascii_digit()).collect();
        digits.parse::<u64>().ok()
    });

    (rating, rating_count)
}

/// 网页 tag 分组：每个 `<div class="workshopTags">` 里有一个
/// `<span class="workshopTagsTitle">Game Content:&nbsp;</span>` 加若干 `<a>标签</a>`。
///
/// 接口给的 tag 是扁平的，丢失了「内容 / 模式」这层归类，只能从这里补。
fn parse_tag_groups(html: &str) -> Vec<TagGroup> {
    let mut groups = Vec::new();
    let mut pos = 0;
    while let Some(rel) = html[pos..].find("class=\"workshopTags\"") {
        let at = pos + rel;
        // 整块到下一个 `</div>` 就够：这块本身不嵌套，标签都在 `<a>` 里
        let end = html[at..]
            .find("</div>")
            .map(|e| at + e)
            .unwrap_or(html.len());
        let block = &html[at..end];
        pos = end;

        let label = block
            .find("workshopTagsTitle")
            .and_then(|t| {
                let after = &block[t..];
                let open = after.find('>')? + t + 1;
                let close = block[open..].find("</span>")? + open;
                Some(html_to_text(&block[open..close]))
            })
            .map(|t| t.trim().trim_end_matches([':', '：']).trim().to_string())
            .unwrap_or_default();
        if label.is_empty() {
            continue;
        }

        let mut tags = Vec::new();
        let mut cursor = 0;
        while let Some(open) = block[cursor..].find("<a ") {
            let start = cursor + open;
            let Some(gt) = block[start..].find('>') else {
                break;
            };
            let content_at = start + gt + 1;
            let Some(close) = block[content_at..].find("</a>") else {
                break;
            };
            let text = html_to_text(&block[content_at..content_at + close])
                .trim()
                .to_string();
            if !text.is_empty() {
                tags.push(text);
            }
            cursor = content_at + close + 4;
        }
        if !tags.is_empty() {
            groups.push(TagGroup { label, tags });
        }
    }
    groups
}

/// 在 HTML 里找 `<div class="<marker>">…</div>`，按 div 深度配平取出内部文本。
/// `highlightContent` 内部还有嵌套 div，直接截到第一个 `</div>` 会丢一大半内容。
fn extract_div_text(html: &str, marker: &str) -> Option<String> {
    description_inner(html, marker).map(html_to_text)
}

/// 极简 HTML → 纯文本：`<br>` 换行、去标签、解常见实体。
fn html_to_text(html: &str) -> String {
    html_to_text_raw(html).trim().to_string()
}

/// 同上但**保留首尾空白**：分段渲染时链接前后的空格是正文的一部分，
/// 每段都 trim 会把「查看更多GameMaps版本」粘成一坨。
fn html_to_text_raw(html: &str) -> String {
    let br = html
        .replace("<br>", "\n")
        .replace("<br/>", "\n")
        .replace("<br />", "\n");
    let p = br.replace("</p>", "\n").replace("<p>", "");
    // 去掉所有剩余标签
    let mut out = String::with_capacity(p.len());
    let mut in_tag = false;
    for c in p.chars() {
        match c {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => out.push(c),
            _ => {}
        }
    }
    let decoded = out
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&nbsp;", " ");
    // 折叠多余空白行（首尾空白留给调用方：分段拼接时它是正文的一部分）
    let mut cleaned = String::new();
    let mut last_nl = false;
    for c in decoded.chars() {
        if c == '\n' {
            if !last_nl {
                cleaned.push('\n');
            }
            last_nl = true;
        } else {
            cleaned.push(c);
            last_nl = false;
        }
    }
    cleaned
}

/// 详情 JSON → WorkshopItem（纯函数，不发网络请求）。
pub fn item_from_detail(
    id: &str,
    detail: &serde_json::Value,
    author_name: Option<String>,
    local_state: Option<String>,
) -> WorkshopItem {
    let tags = detail
        .get("tags")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|t| t.get("tag").and_then(|v| v.as_str()))
                .map(str::to_string)
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();

    let author_steam_id = detail
        .get("creator")
        .and_then(|v| v.as_str())
        .unwrap_or_default()
        .to_string();

    let preview_url = detail
        .get("preview_url")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    let title = detail
        .get("title")
        .and_then(|v| v.as_str())
        .unwrap_or("未命名物品")
        .to_string();

    let description = detail
        .get("description")
        .and_then(|v| v.as_str())
        .unwrap_or_default()
        .trim()
        .to_string();
    let (description, description_segments) = prepare_description(&description);

    WorkshopItem {
        id: id.to_string(),
        title,
        description,
        description_segments,
        author_name,
        author_steam_id,
        preview_url,
        // Steam 把 file_size 当**字符串**返回（"9052331"），按数字取会永远拿到 0
        file_size: num(detail, "file_size"),
        // 接口给的是 **Unix 秒**，前端统一按毫秒格式化，这里就换算掉
        time_created: num(detail, "time_created") * 1000,
        time_updated: num(detail, "time_updated") * 1000,
        tags,
        subscriptions: num(detail, "subscriptions"),
        favorited: num(detail, "favorited"),
        lifetime_subscriptions: num(detail, "lifetime_subscriptions"),
        lifetime_favorited: num(detail, "lifetime_favorited"),
        views: num(detail, "views"),
        // 星级 / 评价数 / 标签分组只能从网页抓，先给空，由 fetch 填
        rating: None,
        rating_count: None,
        tag_groups: Vec::new(),
        filename: detail
            .get("filename")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .map(str::to_string),
        ugc_id: non_empty(detail, "hcontent_file"),
        file_url: non_empty(detail, "file_url"),
        // 匿名接口给 0/1，官方接口给 true/false，两种都要认
        banned: detail
            .get("banned")
            .and_then(|v| v.as_bool())
            .unwrap_or_else(|| num(detail, "banned") == 1),
        local_state,
        raw: detail.clone(),
        cn_title: None,
        cn_description: None,
        cn_description_segments: Vec::new(),
        screenshots: Vec::new(),
        parent_collections: Vec::new(),
        required_items: Vec::new(),
        page_ok: false,
    }
}

/// 取数字字段：Steam 有时给数字、有时给字符串（`file_size` 就是字符串）。
fn num(value: &serde_json::Value, key: &str) -> u64 {
    match value.get(key) {
        Some(serde_json::Value::Number(n)) => n.as_u64().unwrap_or(0),
        Some(serde_json::Value::String(s)) => s.trim().parse().unwrap_or(0),
        _ => 0,
    }
}

fn non_empty(value: &serde_json::Value, key: &str) -> Option<String> {
    value
        .get(key)
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

// ---------------------------------------------------------------------------
// CDN 直链 + 分块并发下载
//
// Steam 没有给工坊文件做鉴权下载，`file_url` 就是 GCS 上的公开对象
// （`https://cdn.steamusercontent.com/ugc/<ugc>/<sha>/`），支持 Range。
// 所以不需要 SteamCMD、不需要登录，也没有订阅校验。
// ---------------------------------------------------------------------------

/// 下载专用 agent。
///
/// 解析接口用的是 10s 整体超时（为了「点一下别等太久」），
/// 但一个下载分块可能持续几十秒，套用同一个 agent 会被中途掐断。
/// `proxy` 传**已经解析好**的地址（见 [`download_proxy`]）：传 `None` 就是纯直连，
/// 不会再退回系统代理。
fn download_agent(proxy: Option<&str>) -> AppResult<ureq::Agent> {
    download_agent_at(proxy, None)
}

/// 当前出口是否允许下载数据面套 Steam 浏览加速代理：只看全局快照（`egress`），
/// 出口被选成「直连」或「IP 优选」时必须返回 `false`，否则钉 IP / 直连会失效。
fn data_accel_allowed() -> bool {
    crate::egress::get().map(|e| e.accel).unwrap_or(true)
}

/// 旧入口：允许 Steam 浏览加速接管（给封面抓取、测试等不需要区分下载出口的调用用）。
fn download_agent_at(
    proxy: Option<&str>,
    target: Option<&crate::cdn_ip::CdnTarget>,
) -> AppResult<ureq::Agent> {
    download_agent_for(proxy, target, true)
}

/// 同 [`download_agent`]，但可以把 `cdn.steamusercontent.com` 钉到某个 IP。
///
/// 只钉「连哪个地址」，TLS 的 SNI 仍然取 URL 里的域名（ureq 从 URL 拿 ServerName），
/// 所以证书校验照旧。`target` 只在没有代理时才生效：配了代理时 resolver 收到的
/// netloc 是代理主机，钉 CDN 的 IP 根本轮不到。
///
/// `allow_accel` 由调用方按当前下载出口决定：`direct` / `cdn` 两档要能真正绕开
/// Steam 浏览加速代理（否则 `cdn` 的钉 IP 会被代理截走）；`follow` 且加速在运行时才套。
pub(crate) fn download_agent_for(
    proxy: Option<&str>,
    target: Option<&crate::cdn_ip::CdnTarget>,
    allow_accel: bool,
) -> AppResult<ureq::Agent> {
    let accel = if allow_accel { crate::accel::ureq_accel() } else { None };
    // 加速接管时请求统一进本机加速代理，钉 IP 不再单独生效（代理自己决定上游出口）
    let pinned = target.filter(|_| proxy.is_none() && accel.is_none());
    // 钉了 IP 就不需要 DNS 那 12s 的容错窗口：连接失败会立刻换下一个节点，
    // 慢吞吞地等只会把「这个节点不行」的结论拖后。
    let connect = if pinned.is_some() {
        Duration::from_secs(6)
    } else {
        Duration::from_secs(12)
    };
    let mut builder = ureq::Agent::config_builder()
        .timeout_connect(Some(connect))
        // 读/写各自打底：下载大文件时整体超时不能给死，
        // 卡住不动才是该掐的信号，所以给的是「单次读写」的时长
        .timeout_per_read(Some(Duration::from_secs(45)))
        .timeout_per_write(Some(Duration::from_secs(30)))
        .user_agent(USER_AGENT);
    if let Some(a) = accel {
        let parsed = ureq::Proxy::new(&a.proxy_url)
            .map_err(|e| AppError::Proxy(format!("Steam 浏览加速代理地址无效（{}）：{e}", a.proxy_url)))?;
        builder = builder.tls_config(a.tls).proxy(Some(parsed));
    } else if let Some(url) = proxy {
        let parsed = ureq::Proxy::new(url)
            .map_err(|e| AppError::Proxy(format!("地址无效（{url}）：{e}")))?;
        builder = builder.proxy(Some(parsed));
    } else {
        // 显式关掉环境变量里的代理。钉 IP 尤其不能被顶掉：走代理时 resolver 收到的
        // 是代理主机名，钉不钉都一样，`IpPool` 就成了摆设。
        builder = builder.proxy(None);
    }
    let config = builder.build();
    match pinned {
        None => Ok(ureq::Agent::new_with_config(config)),
        // ureq 3 起 resolver 不在 Config 里，只能连 connector 一起交给 with_parts；
        // DefaultConnector 就是默认那条（socks → tcp → tls），换的只有域名解析这一步。
        Some(target) => Ok(ureq::Agent::with_parts(
            config,
            ureq::unversioned::transport::DefaultConnector::new(),
            crate::cdn_ip::PinnedResolver::new(target.clone()),
        )),
    }
}

/// 当前生效的全局 HTTP 代理（仅当全局代理选了「HTTP 代理」且地址有效）。
pub fn global_proxy(settings: &Settings) -> Option<String> {
    // 解析失败当作直连：真正的错误会在解析直链那一步以更清楚的文案报出来
    resolve_proxy(settings.proxy_url().as_deref())
        .ok()
        .flatten()
}

/// 已保存的 HTTP 代理地址（不看全局代理当前是无代理还是 HTTP 代理）。
pub fn saved_proxy(settings: &Settings) -> Option<String> {
    resolve_proxy(settings.saved_proxy_url().as_deref())
        .ok()
        .flatten()
}

/// CDN 下载实际使用的代理地址；`None` 表示不走 HTTP 代理。
///
/// - 下载出口「跟随网络设置」：只有全局代理是 HTTP 代理时才返回地址；
/// - 下载出口「代理」：固定使用已保存的 HTTP 代理地址（即使全局代理选了无代理）；
/// - 「直连」「IP 优选」两档明确不套代理。
///
/// Steam 浏览加速优先于全局代理，由 [`egress`] 与 [`download_agent_for`] 的
/// `allow_accel` 决定（加速在运行时不会用到这里返回的地址）。
pub fn download_proxy(settings: &Settings) -> Option<String> {
    match settings.effective_download_egress() {
        crate::settings::DOWNLOAD_EGRESS_FOLLOW => global_proxy(settings),
        crate::settings::DOWNLOAD_EGRESS_PROXY => saved_proxy(settings),
        _ => None,
    }
}

/// 进度快照里的出口：按「此刻」读，而不是下载开始时定死。
///
/// 用户可能在下到一半时把出口从代理切成直连，线程下一块就换路；卡片上的徽标
/// 也得跟着换，否则明明已经直连了，任务卡还挂着「代理」。
///
/// 全局快照还没建起来时（单测直接调下载函数）退回调用方手里的初始值。
///
/// 注意「优选」这一档以全局快照为准，**不**和开跑时有没有钉到节点做与运算：
/// 出口是中途可切的，那个 `cdn_fallback` 只在这一轮根本没建过快照时才算数。
/// 早先这里写成 `e.cdn && cdn_seeded`，于是下到一半切「IP 优选」时，本轮
/// 开跑时没有节点（seeded = false）就一直报「没走优选」，卡片只好写「直连」。
fn live_egress(proxy_fallback: &Option<String>, cdn_fallback: bool) -> (Option<String>, bool) {
    match crate::egress::get() {
        Some(e) => (e.proxy, e.cdn),
        None => (proxy_fallback.clone(), cdn_fallback),
    }
}

/// 报给界面的「此刻钉着的节点」。
///
/// `pool` 是这一轮开跑那会儿抓到的池子，可能已经是空的：优选打开得晚
/// （测速还没跑完、缓存是空的）时 `cdn_ip::pool()` 返回 `None`，而几条下载线程
/// 之后会自己从全局取到新池子、真的钉上节点。此时还只认手里这个旧池子，
/// 卡片就只剩「IP 优选」四个字，说不出到底连的哪台——正是用户看到的那个样子。
///
/// 所以本地池子没给出节点时补一次全局取池；再不成就用探测阶段记下的 IP。
/// `or_else` 是惰性的：本地池子有节点时不会去抢那把全局锁。
fn node_in_use(pool: Option<&crate::cdn_ip::IpPool>, probed: Option<&String>) -> Option<String> {
    pool.and_then(|p| p.current())
        .map(|(_, target)| target.ip.to_string())
        .or_else(|| {
            crate::cdn_ip::current_pool()
                .as_ref()
                .and_then(|p| p.current())
                .map(|(_, target)| target.ip.to_string())
        })
        .or_else(|| probed.cloned())
}

/// 直链信息：地址 + 总长度 + 是否支持分块。
struct Remote {
    url: String,
    size: u64,
    ranges: bool,
}

/// 用 `Range: bytes=0-0` 探一次：既确认能下，也顺手拿到总长和 Range 支持情况。
fn probe_remote(agent: &ureq::Agent, url: &str) -> AppResult<Remote> {
    let resp = agent
        .get(url)
        .header("Range", "bytes=0-0")
        .call()
        .map_err(|e| AppError::other(net_hint(e)))?;

    let ranges = crate::netstat::status_code(&resp) == 206;
    let size = if ranges {
        crate::netstat::header_str(&resp, "Content-Range")
            .and_then(|v| v.rsplit('/').next())
            .and_then(|v| v.trim().parse::<u64>().ok())
            .unwrap_or(0)
    } else {
        crate::netstat::header_str(&resp, "Content-Length")
            .and_then(|v| v.trim().parse::<u64>().ok())
            .unwrap_or(0)
    };

    Ok(Remote {
        url: url.to_string(),
        size,
        ranges,
    })
}

/// 探测直链，节点不通就换下一个。
///
/// 返回 `(agent, 直链信息, 用的是哪个 IP)`。第三步是 `None` 表示没钉 IP
/// （池空 / 全死 / 关了优选），完全按系统 DNS 走。
///
/// 这里最多试 3 个节点：探测本身每轮都是一次完整握手，试太多会让「点下载」
/// 的等待变得明显；剩下的节点留给分块阶段继续轮换。
fn probe_with_failover(
    proxy: Option<&str>,
    pool: Option<&crate::cdn_ip::IpPool>,
    url: &str,
) -> AppResult<(ureq::Agent, Remote, Option<String>)> {
    if let Some(pool) = pool {
        for _ in 0..3 {
            let Some((idx, target)) = pool.current() else {
                break;
            };
            let ip = target.ip.to_string();
            let agent = match download_agent_for(proxy, Some(&target), data_accel_allowed()) {
                Ok(agent) => agent,
                Err(err) => {
                    crate::logs::warn("download", format!("CDN 节点 {ip} 建连失败：{err}"));
                    pool.mark_bad(idx);
                    continue;
                }
            };
            match probe_remote(&agent, url) {
                Ok(remote) => {
                    pool.mark_good(idx);
                    return Ok((agent, remote, Some(ip)));
                }
                Err(err) => {
                    crate::logs::net(
                        "download",
                        format!("CDN 节点 {ip} 探测失败，换下一个（{err}）"),
                    );
                    pool.mark_bad(idx);
                }
            }
        }
        crate::logs::warn("download", "优选节点全部探测失败，本轮退回系统 DNS");
    }
    let agent = download_agent_for(proxy, None, data_accel_allowed())?;
    let remote = probe_remote(&agent, url)?;
    Ok((agent, remote, None))
}

/// 实测吞吐时每个节点读多少字节。
///
/// 只在「下载真正开始前」用一次，而且赢家这段字节会直接写进半成品当文件开头，
/// 所以真实浪费只有落选节点那一份。256 KB 足够看出「是不是被限速」，
/// 又不至于让开始下载多等一秒以上。
const PREFETCH_BYTES: u64 = 256 * 1024;

/// 在最快的两个节点上各拉一小段**真实文件**，挑吞吐最高的那个。
///
/// 为什么不能只看握手：RTT 只反映往返延迟，一个 20ms 但被限速到 200 KB/s 的节点，
/// 握手比 60ms 能跑满的节点还快。真拉一段数据是唯一靠谱的办法。
///
/// 赢家的字节会写进 `dest`（半成品）当文件开头，调用方再把这 `len` 当成第一格的
/// 已下载量传下去，于是这段流量不算白花；只有落选那个节点的 `len` 是成本。
///
/// 返回 `(池内下标, IP, 字节/秒)`；一个都跑不通返回 `None`（调用方按原逻辑走）。
fn prefetch_best(
    pool: &crate::cdn_ip::IpPool,
    proxy: Option<&str>,
    remote: &Remote,
    dest: &Path,
    len: u64,
) -> Option<(usize, String, u64)> {
    if len == 0 {
        return None;
    }
    let mut best: Option<(usize, String, u64, Vec<u8>)> = None;
    for (idx, target) in pool.candidates(2) {
        let Ok(agent) = download_agent_for(proxy, Some(&target), data_accel_allowed()) else {
            continue;
        };
        let started = Instant::now();
        let Ok(resp) = agent
            .get(&remote.url)
            .header("Range", &format!("bytes=0-{}", len - 1))
            // 4s 还拉不满这 256 KB（< 64 KB/s）就说明这个节点没救，不值得等
            .config()
            .timeout_global(Some(Duration::from_secs(4)))
            .build()
            .call()
        else {
            continue;
        };
        if crate::netstat::status_code(&resp) != 206 {
            continue;
        }
        let mut bytes = vec![0u8; len as usize];
        if resp
            .into_body()
            .into_reader()
            .read_exact(&mut bytes)
            .is_err()
        {
            continue;
        }
        let elapsed = started.elapsed().as_secs_f64().max(0.001);
        let speed = (len as f64 / elapsed) as u64;
        if best
            .as_ref()
            .map_or(true, |(_, _, fastest, _)| speed > *fastest)
        {
            best = Some((idx, target.ip.to_string(), speed, bytes));
        }
    }

    let (idx, ip, speed, bytes) = best?;
    // 先把半成品按最终体积占好位，再把赢家这段写进去：后面各线程都是 seek 写，
    // 这段等于「第一块已经下了 len 字节」，不会被重下。
    let prepared = File::create(dest)
        .and_then(|file| file.set_len(remote.size))
        .and_then(|_| {
            let mut file = OpenOptions::new().write(true).open(dest)?;
            file.write_all(&bytes)
        });
    if prepared.is_err() {
        let _ = std::fs::remove_file(dest);
        return None;
    }
    Some((idx, ip, speed))
}

pub(crate) fn human_bytes(n: u64) -> String {
    const UNITS: [&str; 4] = ["B", "KB", "MB", "GB"];
    let mut value = n as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{n} B")
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

/// 进度回调（已下字节, 总字节, 每个线程已下字节的快照）。
///
/// 抽成回调而不是直接传 `AppHandle`：下载逻辑可以在不启动 Tauri 的情况下
/// 用本地 HTTP 服务器跑集成测试。
type Reporter = Arc<dyn Fn(u64, u64, &[u64]) + Send + Sync>;

/// 进度推送节流用的单调时钟（进程内全局起点，避免依赖系统时间回拨）。
static TICK_EPOCH: OnceLock<Instant> = OnceLock::new();
fn tick_millis() -> u64 {
    TICK_EPOCH.get_or_init(Instant::now).elapsed().as_millis() as u64
}

/// 整数百分比每变 1 推一次；另外至少每 180ms 推一次，
/// 这样哪怕总进度没动，各线程你追我赶也能在分段进度条上看到。
/// 64KB 一次全推会把 IPC 打满，所以必须节流。
///
/// `slots` 是**按小块**记的已下载量。`queue` 为真时把每块的偏移原样交给界面
/// （一块一格，队列往前推的观感），否则折算成 `view` 段（均分策略：一段一线程）。
// 这就是下载循环的热路径，参数都是循环里的局部状态；收进结构体后每次 tick 都要
// 多绕一层解引用，收益为零。
#[allow(clippy::too_many_arguments)]
fn tick(
    report: &Reporter,
    slots: &[Arc<AtomicU64>],
    total: u64,
    block: u64,
    view: u64,
    queue: bool,
    last: &AtomicU32,
    last_ms: &AtomicU64,
) {
    if total == 0 {
        return;
    }
    let block = block.max(1);
    let view = (view.max(1)) as usize;
    let seg = total.div_ceil(view as u64);
    let mut folded = vec![0u64; view];
    let mut raw = Vec::with_capacity(slots.len());
    for (i, s) in slots.iter().enumerate() {
        let start = i as u64 * block;
        if start >= total {
            break;
        }
        let len = block.min(total - start);
        let done = s.load(Ordering::Relaxed).min(len);
        raw.push(done);
        // 块按区间中点归到某个展示段：块宽和段宽不成整数倍时，取中点最不容易串位
        let slot = ((start + len / 2) / seg).min(view as u64 - 1) as usize;
        folded[slot] += done;
    }
    for (i, v) in folded.iter_mut().enumerate() {
        let cap = seg.min(total.saturating_sub(i as u64 * seg));
        *v = (*v).min(cap);
    }
    // 上报的字节数要和界面上那些格子加起来一致：队列模式是块之和，
    // 均分模式是折算后的段之和。否则会出现「已下载 941 MB」而进度条只填了 900 MB。
    let bytes: u64 = if queue {
        raw.iter().sum()
    } else {
        folded.iter().sum()
    };
    let pct = ((bytes as f64 / total as f64) * 100.0).floor().min(99.0) as u32;
    let previous = last.load(Ordering::Relaxed);
    let now = tick_millis();
    let prev_ms = last_ms.load(Ordering::Relaxed);
    let due = now.saturating_sub(prev_ms) >= 180;
    if (pct > previous || due)
        && last_ms
            .compare_exchange(prev_ms, now, Ordering::Relaxed, Ordering::Relaxed)
            .is_ok()
    {
        if pct > previous {
            last.store(pct, Ordering::Relaxed);
        }
        report(bytes, total, if queue { &raw } else { &folded });
    }
}

/// 单线程下载失败的两类结局。
enum StreamFail {
    /// 传输层断了：换个节点还能从断点接着下
    Node { message: String, written: u64 },
    /// 本地写盘之类的：换哪个节点都一样
    Fatal(AppError),
}

/// 单线程整文件下载（服务器不支持 Range，或文件太小不值得分块）。
///
/// `proxy` / `pool` 只在换节点时用：连接断了就标死当前节点、重建 agent、
/// 从已经落盘的字节接着下（服务器本来就认 `Range: bytes=N-`）。
#[allow(clippy::too_many_arguments)]
fn fetch_stream(
    seed: &ureq::Agent,
    remote: &Remote,
    dest: &Path,
    report: &Reporter,
    cancel: &CancelFlag,
    pause: Option<&PauseFlag>,
    done0: u64,
    proxy: Option<&str>,
    pool: Option<&crate::cdn_ip::IpPool>,
) -> AppResult<FetchState> {
    let attempts = pool.map_or(3, |p| (p.len() + 1).clamp(3, 5));
    let mut resume = done0;
    let mut node = pool.and_then(|p| p.current());
    let mut rebuilt: Option<ureq::Agent> = None;

    for attempt in 0..attempts {
        let agent = rebuilt.as_ref().unwrap_or(seed);
        match stream_once(agent, remote, dest, report, cancel, pause, resume) {
            Ok(state) => return Ok(state),
            Err(StreamFail::Fatal(err)) => return Err(err),
            Err(StreamFail::Node { message, written }) => {
                resume = written;
                let Some(pool) = pool else {
                    // 没开优选就没有「换下一个」可言，按原来的重试语义再试
                    if attempt + 1 == attempts {
                        return Err(AppError::other(format!("下载中断：{message}")));
                    }
                    continue;
                };
                if let Some((idx, _)) = node {
                    pool.mark_bad(idx);
                }
                node = pool.current();
                match node.as_ref() {
                    Some((_, target)) => match download_agent_for(proxy, Some(target), data_accel_allowed()) {
                        Ok(agent) => {
                            crate::logs::net(
                                "download",
                                format!(
                                    "下载中断，换节点 {} 继续（已下 {}）",
                                    target.ip,
                                    human_bytes(resume)
                                ),
                            );
                            rebuilt = Some(agent);
                        }
                        Err(err) => {
                            if attempt + 1 == attempts {
                                return Err(err);
                            }
                        }
                    },
                    None => {
                        // 池子空了：退回系统 DNS，至少让这一轮下载有始有终
                        crate::logs::warn("download", "优选节点全部失效，改用系统 DNS 继续");
                        rebuilt = Some(download_agent_for(proxy, None, data_accel_allowed())?);
                    }
                }
            }
        }
    }
    Err(AppError::other("下载中断：重试次数已用完".to_string()))
}

#[allow(clippy::too_many_arguments)]
fn stream_once(
    agent: &ureq::Agent,
    remote: &Remote,
    dest: &Path,
    report: &Reporter,
    cancel: &CancelFlag,
    pause: Option<&PauseFlag>,
    done0: u64,
) -> Result<FetchState, StreamFail> {
    // 续传要服务器认 Range；回了 200 全量说明不支持，那这个响应就是从头开始的数据
    let mut offset = 0u64;
    let resp = if done0 > 0 && remote.ranges {
        let ranged = agent
            .get(&remote.url)
            .header("Range", &format!("bytes={done0}-"))
            .call()
            .map_err(|e| StreamFail::Node {
                message: clean_detail(e),
                written: done0,
            })?;
        if crate::netstat::status_code(&ranged) == 206 {
            offset = done0;
        }
        ranged
    } else {
        agent
            .get(&remote.url)
            .call()
            .map_err(|e| StreamFail::Node {
                message: clean_detail(e),
                written: 0,
            })?
    };
    let total = if remote.size > 0 {
        remote.size
    } else {
        crate::netstat::header_str(&resp, "Content-Length")
            .and_then(|v| v.trim().parse::<u64>().ok())
            .unwrap_or(0)
    };

    let mut file = if offset > 0 {
        OpenOptions::new()
            .append(true)
            .open(dest)
            .map_err(|e| StreamFail::Fatal(e.into()))?
    } else {
        File::create(dest).map_err(|e| StreamFail::Fatal(e.into()))?
    };
    // 走一层计数：下载是唯一的大流量，每一字节都要入账
    crate::netstat::count(crate::netstat::NetKind::Download);
    let mut reader = crate::netstat::Counting::new(
        resp.into_body().into_reader(),
        crate::netstat::NetKind::Download,
    );
    let slot = vec![Arc::new(AtomicU64::new(offset))];
    let last = AtomicU32::new(0);
    let last_ms = AtomicU64::new(0);
    let mut buf = vec![0u8; 128 * 1024];
    let mut written = 0u64;

    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(StreamFail::Fatal(AppError::Canceled));
        }
        if is_paused(pause) {
            file.flush().map_err(|e| StreamFail::Fatal(e.into()))?;
            return Ok(FetchState::Paused(vec![offset + written]));
        }
        let n = reader.read(&mut buf).map_err(|e| StreamFail::Node {
            message: format!("下载中断：{}", clean_detail(e)),
            written: offset + written,
        })?;
        if n == 0 {
            break;
        }
        file.write_all(&buf[..n])
            .map_err(|e| StreamFail::Fatal(e.into()))?;
        written += n as u64;
        slot[0].fetch_add(n as u64, Ordering::Relaxed);
        tick(report, &slot, total, total, 1, false, &last, &last_ms);
    }
    file.flush().map_err(|e| StreamFail::Fatal(e.into()))?;
    Ok(FetchState::Complete)
}

/// 并发下载的入口：按设置里选的策略分派。
///
/// - `queue`（默认）：小块队列，谁空谁取下一块，抗慢连接
/// - `segmented`：开始时就按线程数均分，一人一段下到底
///
/// 两种策略共用 `fetch_chunk` 和同一套进度上报，区别只在「块怎么分给线程」。
#[allow(clippy::too_many_arguments)]
fn fetch_parallel(
    settings: &Settings,
    remote: &Remote,
    dest: &Path,
    threads: u32,
    report: &Reporter,
    cancel: &CancelFlag,
    pause: Option<&PauseFlag>,
    resume: &[u64],
    pool: Option<Arc<crate::cdn_ip::IpPool>>,
) -> AppResult<FetchState> {
    match settings.download_strategy.as_str() {
        "segmented" => fetch_segmented(
            settings, remote, dest, threads, report, cancel, pause, resume, pool,
        ),
        _ => fetch_queue(
            settings, remote, dest, threads, report, cancel, pause, resume, pool,
        ),
    }
}

/// 每块多少字节：用户在设置里选的值（1/2/4/8/16 MB，默认 8）。
///
/// 块就是界面上进度条的格子。小一点，慢连接只拖住它手上那一小块，队列推进得更均匀；
/// 但每块一次 HTTP 握手，1 MB 在高速链路上会明显被请求开销吃掉，所以给了范围让用户选。
///
/// 白名单已经在 `Settings::load` 里收口（手改配置写成 7 会回落 8），这里的 clamp
/// 只是兜底，防止别处直接把越界的 MB 值塞进来。
fn block_size(mb: u64) -> u64 {
    mb.clamp(1, 16) << 20
}

/// 把按小块记的进度转成界面上的「一块一格」。
///
/// 队列策略下块就是进度条上的格子：前几条线程各占一块往前跑，谁下完谁点亮，
/// 游标往后挪一格接着下——不是把整个文件均分成线程数那么多段。
/// 块的状态只看已落盘字节：满了算完成、有字节算正在下、零就是还没轮到。
fn block_chunks(total: u64, block: u64, slots: &[u64]) -> Vec<ChunkProgress> {
    let block = block.max(1);
    slots
        .iter()
        .enumerate()
        .filter_map(|(i, s)| {
            let start = i as u64 * block;
            if start >= total {
                return None;
            }
            let end = (start + block).min(total) - 1;
            let len = end - start + 1;
            let done = (*s).min(len);
            let status = if done >= len {
                "done"
            } else if done > 0 {
                "running"
            } else {
                "waiting"
            };
            Some(ChunkProgress {
                index: i as u32,
                start,
                end,
                done,
                speed: 0,
                status: status.to_string(),
            })
        })
        .collect()
}

/// 续传偏移还能不能用：两种策略记进度的手册不一样。
///
/// 均分策略一段一格（长度 = 线程数），队列策略一块一格（长度 = 块数）。
/// 长度对不上说明分块布局变了（改了线程数、文件大小变了），只能从头下。
fn resume_layout_matches(
    total: u64,
    threads: u32,
    strategy: &str,
    block: u64,
    resume: &[u64],
) -> bool {
    if resume.is_empty() || total == 0 {
        return false;
    }
    if threads <= 1 {
        return resume.len() == 1;
    }
    if strategy == "segmented" {
        return resume.len() == threads as usize;
    }
    let block = block.max(1);
    let blocks = total.div_ceil(block) as usize;
    resume.len() == blocks
}

/// 把「按块记的续传进度」折算成界面上的 `threads` 段（段宽同 `chunk_ranges`）。
///
/// 队列策略的续传偏移是每个小块一格，长度和线程数对不上：直接按序号取会让
/// 第 2 段的进度显示成第 2 块的进度。均分策略的偏移正好一段一个，直接对齐。
pub fn fold_progress(total: u64, threads: u32, block: u64, done: &[u64]) -> Vec<u64> {
    let view = threads.max(1) as usize;
    let seg = total.div_ceil(view as u64);
    let mut out = vec![0u64; view];
    if done.is_empty() || total == 0 {
        return out;
    }
    if done.len() == view {
        for (i, d) in done.iter().enumerate() {
            let cap = seg.min(total.saturating_sub(i as u64 * seg));
            out[i] = (*d).min(cap);
        }
        return out;
    }
    let block = block.max(1);
    for (i, d) in done.iter().enumerate() {
        let start = i as u64 * block;
        if start >= total {
            break;
        }
        let len = block.min(total - start);
        let d = (*d).min(len);
        let slot = ((start + len / 2) / seg).min(view as u64 - 1) as usize;
        out[slot] += d;
    }
    for (i, v) in out.iter_mut().enumerate() {
        let cap = seg.min(total.saturating_sub(i as u64 * seg));
        *v = (*v).min(cap);
    }
    out
}

/// 队列策略：把文件切成固定大小的小块排成一条队列，几条线程谁空谁取下一块，
/// 各自 `seek` 写同一文件的不同偏移。
///
/// 为什么不用「先按线程数均分区间」：Steam CDN 各条连接的快慢能差好几倍，均分之后
/// 先跑完的线程只能干等最慢的那一条，一条慢连接就能把整轮拖到几倍时长。改成小块
/// 队列后，慢连接只拖住它手上那一块（十几 MB），其余线程一直在往后推进。
///
/// 块从文件头部开始按顺序取，取满一块再取下一块；暂停时按块记进度，恢复能接着下。
#[allow(clippy::too_many_arguments)]
fn fetch_queue(
    settings: &Settings,
    remote: &Remote,
    dest: &Path,
    threads: u32,
    report: &Reporter,
    cancel: &CancelFlag,
    pause: Option<&PauseFlag>,
    resume: &[u64],
    pool: Option<Arc<crate::cdn_ip::IpPool>>,
) -> AppResult<FetchState> {
    let total = remote.size;
    let count = threads.clamp(1, MAX_DOWNLOAD_THREADS).max(1);
    let block = block_size(settings.download_block_mb);
    let blocks = if total == 0 {
        0
    } else {
        total.div_ceil(block) as usize
    };

    // 续传：文件已经按最终体积占过位，里面是上一轮写进去的字节，绝不能截断重建
    let reuse = !resume.is_empty()
        && resume.len() == blocks
        && resume.iter().any(|&d| d > 0)
        && std::fs::metadata(dest)
            .map(|m| m.len() == total)
            .unwrap_or(false);
    let resume: Vec<u64> = if reuse {
        resume.to_vec()
    } else {
        // 先按最终体积占位，避免每个线程写之前还要判断文件长度
        File::create(dest)?.set_len(total)?;
        vec![0; blocks]
    };
    // 刚点开就被暂停：文件已经是占好位的空壳，原样报回去
    if is_paused(pause) {
        return Ok(FetchState::Paused(resume));
    }
    if blocks == 0 {
        return Ok(FetchState::Complete);
    }

    let slots: Vec<Arc<AtomicU64>> = resume
        .iter()
        .map(|&done| Arc::new(AtomicU64::new(done)))
        .collect();
    // 取块游标：只增不减，谁先拿到序号谁下这块
    let queue = Arc::new(AtomicU64::new(0));
    let last = Arc::new(AtomicU32::new(0));
    let last_ms = Arc::new(AtomicU64::new(0));
    let failure: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
    let canceled = Arc::new(AtomicBool::new(false));

    let mut handles = Vec::new();
    // 开跑这一刻的出口：之后线程每取一块都会再看一眼全局的，跟着变
    let initial = crate::egress::get_or(settings);
    // 出口中途被换掉时只留一行日志：几条线程都会在同一块边界上撞见这件事，
    // 报四遍没意义，但一行也不能没有——用户点了切换，得能看见「连接真的重开了」
    let swapped = Arc::new(AtomicU32::new(0));
    // 换节点是有上限的：池子里每个节点都给一次机会，但别让一轮下载无限重试
    let attempts = pool.as_ref().map_or(3, |p| (p.len() + 1).clamp(3, 5));
    // 界面上的进度条仍然按并发数画几段（块太多画出来是碎渣）
    let view = count as u64;
    for _ in 0..count {
        let url = remote.url.clone();
        let dest = dest.to_path_buf();
        let report = Arc::clone(report);
        let all_slots = Arc::new(slots.clone());
        let queue = Arc::clone(&queue);
        let last = Arc::clone(&last);
        let last_ms = Arc::clone(&last_ms);
        let failure = Arc::clone(&failure);
        let outer_cancel = Arc::clone(cancel);
        let outer_pause = pause.cloned();
        let canceled_ref = Arc::clone(&canceled);
        let pool = pool.clone();
        let initial = initial.clone();
        let swapped = Arc::clone(&swapped);

        handles.push(std::thread::spawn(move || {
            // 出口是活的：用户可以在下载页随时切「直连 / 代理 / IP 优选」，
            // 正在跑的这条不必整轮重来——每个分块都是独立的 Range 请求，
            // 下一块用新出口连就行（见循环顶部那段）。
            let mut egress = initial;
            let mut proxy_ref = egress.proxy.clone();
            let mut pool = pool;
            if !egress.cdn {
                pool = None;
            } else if pool.is_none() {
                pool = crate::cdn_ip::current_pool();
            }
            // 每条线程自己钉一个节点：同一个 IP 上的多条连接共享同一段线路质量，
            // 谁断了只标死它手上那个，别的线程继续跑
            let mut node = pool.as_ref().and_then(|p| p.current());
            let mut agent = match download_agent_for(
                proxy_ref.as_deref(),
                node.as_ref().map(|(_, target)| target),
                egress.accel,
            ) {
                Ok(agent) => agent,
                Err(err) => {
                    note_failure(&failure, err.to_string());
                    return;
                }
            };
            loop {
                if failure.lock().map(|f| f.is_some()).unwrap_or(false) {
                    return;
                }
                if outer_cancel.load(Ordering::Relaxed) {
                    canceled_ref.store(true, Ordering::Relaxed);
                    return;
                }
                if is_paused(outer_pause.as_ref()) {
                    return;
                }
                // 出口被改了（直连 ↔ 代理 ↔ 优选）：手里还没开始的这一块用新路连。
                // 建连失败就先留着旧 agent 继续下，下一块再试——总比整轮停下来强。
                if let Some(now) = crate::egress::get() {
                    if now != egress {
                        let next_pool = if now.cdn {
                            crate::cdn_ip::current_pool().or_else(|| pool.clone())
                        } else {
                            None
                        };
                        let next_node = next_pool.as_ref().and_then(|p| p.current());
                        if let Ok(next_agent) = download_agent_for(
                            now.proxy.as_deref(),
                            next_node.as_ref().map(|(_, target)| target),
                            now.accel,
                        ) {
                            if swapped.fetch_add(1, Ordering::Relaxed) == 0 {
                                // 这一行就是「真的重连了」的证据：agent 是新的，
                                // 连接池是空的，下一块必然重新握手（新代理 / 新节点）。
                                crate::logs::net(
                                    "download",
                                    format!(
                                        "{} 换出口：{} → {}（后续分块重新建连）",
                                        dest.file_name()
                                            .map(|n| n.to_string_lossy().into_owned())
                                            .unwrap_or_else(|| url.clone()),
                                        egress.describe(),
                                        now.describe(),
                                    ),
                                );
                            }
                            pool = next_pool;
                            node = next_node;
                            proxy_ref = now.proxy.clone();
                            agent = next_agent;
                            egress = now;
                        }
                    }
                }
                // 优选模式下池子可能还在测速：建好之前按系统 DNS 走，建好就换上
                if egress.cdn && pool.is_none() {
                    if let Some(fresh) = crate::cdn_ip::current_pool() {
                        let fresh_node = fresh.current();
                        if let Ok(next_agent) = download_agent_for(
                            proxy_ref.as_deref(),
                            fresh_node.as_ref().map(|(_, target)| target),
                            egress.accel,
                        ) {
                            pool = Some(fresh);
                            node = fresh_node;
                            agent = next_agent;
                        }
                    }
                }
                // 取下一块：取块游标只增不减，取完就没了
                let idx = queue.fetch_add(1, Ordering::Relaxed);
                if idx >= all_slots.len() as u64 {
                    return;
                }
                let start = idx * block;
                let end = (start + block).min(total) - 1;
                let len = end - start + 1;
                let slot = Arc::clone(&all_slots[idx as usize]);
                // 上一轮已经下完的块直接跳过（续传）
                let done0 = slot.load(Ordering::Relaxed).min(len);
                if done0 == len {
                    continue;
                }

                // 偶发掐连接很常见，重下这一小块比整轮重来便宜得多
                for attempt in 0..attempts {
                    if failure.lock().map(|f| f.is_some()).unwrap_or(false) {
                        return;
                    }
                    if outer_cancel.load(Ordering::Relaxed) {
                        canceled_ref.store(true, Ordering::Relaxed);
                        return;
                    }
                    if is_paused(outer_pause.as_ref()) {
                        return;
                    }
                    match fetch_chunk(
                        &agent,
                        &url,
                        start,
                        end,
                        total,
                        block,
                        view,
                        true,
                        &dest,
                        &slot,
                        &all_slots,
                        &last,
                        &last_ms,
                        &report,
                        &outer_cancel,
                        outer_pause.as_ref(),
                        done0,
                    ) {
                        Ok(()) => break,
                        Err(err) => {
                            // 暂停：已经写进文件的字节是有效的，槽位保持不动，
                            // 下次从 `start + 已写入` 接着下（不能回滚，否则这块白下）
                            if err == PAUSED {
                                return;
                            }
                            // 真要重试这一块了，回滚到这块的起点重新写
                            slot.store(done0, Ordering::Relaxed);
                            if err == CANCELED {
                                canceled_ref.store(true, Ordering::Relaxed);
                                return;
                            }
                            // 只有传输层错误才归罪于节点：HTTP 206 / 分块长度不对
                            // 说明是这一个文件的问题，换节点也一样，别连坐整池
                            if is_node_err(&err) {
                                if let (Some(p), Some((idx, _))) = (pool.as_ref(), node.as_ref()) {
                                    p.mark_bad(*idx);
                                }
                                node = pool.as_ref().and_then(|p| p.current());
                                let next = match node.as_ref() {
                                    Some((_, target)) => {
                                        download_agent_for(
                                            proxy_ref.as_deref(),
                                            Some(target),
                                            egress.accel,
                                        )
                                        .ok()
                                    }
                                    // 池子空了：退回系统 DNS，别让这一轮卡死
                                    None => download_agent_for(
                                        proxy_ref.as_deref(),
                                        None,
                                        egress.accel,
                                    )
                                    .ok(),
                                };
                                if let Some(next_agent) = next {
                                    agent = next_agent;
                                }
                            }
                            if attempt + 1 >= attempts {
                                note_failure(
                                    &failure,
                                    format!("{}（已尝试 {attempts} 次）", err_text(&err)),
                                );
                                return;
                            }
                        }
                    }
                }
            }
        }));
    }

    for handle in handles {
        let _ = handle.join();
    }

    if canceled.load(Ordering::Relaxed) {
        let _ = std::fs::remove_file(dest);
        return Err(AppError::Canceled);
    }
    // 暂停的优先级高于「失败」：暂停时线程会提前退出，别把它当成下载错误
    if is_paused(pause) {
        let offsets = slots.iter().map(|s| s.load(Ordering::Relaxed)).collect();
        return Ok(FetchState::Paused(offsets));
    }
    if let Some(err) = failure.lock().ok().and_then(|mut f| f.take()) {
        let _ = std::fs::remove_file(dest);
        return Err(AppError::other(format!(
            "CDN 分块下载失败：{err}。可以到「设置 → 下载」把并发数调成 1 再试。"
        )));
    }
    Ok(FetchState::Complete)
}

/// 分段策略：开始时按线程数把文件均分，一条线程一段下到底。
///
/// 好处是直观（界面每段正好一条线程）、续传偏移一一对应；代价是各连接快慢不一时，
/// 先下完的线程只能干等最慢那条——所以默认给了队列策略。
#[allow(clippy::too_many_arguments)]
fn fetch_segmented(
    settings: &Settings,
    remote: &Remote,
    dest: &Path,
    threads: u32,
    report: &Reporter,
    cancel: &CancelFlag,
    pause: Option<&PauseFlag>,
    resume: &[u64],
    pool: Option<Arc<crate::cdn_ip::IpPool>>,
) -> AppResult<FetchState> {
    let total = remote.size;
    let count = threads.clamp(1, MAX_DOWNLOAD_THREADS).max(1) as u64;
    let seg = total.div_ceil(count);

    // 续传：文件已经按最终体积占过位，里面是上一轮写进去的字节，绝不能截断重建
    let reuse = !resume.is_empty()
        && resume.len() as u64 == count
        && resume.iter().any(|&d| d > 0)
        && std::fs::metadata(dest)
            .map(|m| m.len() == total)
            .unwrap_or(false);
    let resume: Vec<u64> = if reuse {
        resume.to_vec()
    } else {
        File::create(dest)?.set_len(total)?;
        vec![0; count as usize]
    };
    if is_paused(pause) {
        return Ok(FetchState::Paused(resume));
    }

    let slots: Vec<Arc<AtomicU64>> = resume
        .iter()
        .map(|&done| Arc::new(AtomicU64::new(done)))
        .collect();
    let last = Arc::new(AtomicU32::new(0));
    let last_ms = Arc::new(AtomicU64::new(0));
    let failure: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
    let canceled = Arc::new(AtomicBool::new(false));

    let mut handles = Vec::new();
    // 分段策略一条线程一段下到底：出口在这一段开始那一刻定，中途不换
    // （队列策略才会在每块之间重新看出口）
    let initial = crate::egress::get_or(settings);
    let attempts = pool.as_ref().map_or(3, |p| (p.len() + 1).clamp(3, 5));
    for index in 0..count {
        let start = index * seg;
        if start >= total {
            break;
        }
        let end = (start + seg).min(total) - 1;
        // 这一段上一轮已经下完了：跳过，别拿空区间去请求（会被回 416）
        let len = end - start + 1;
        let done0 = resume[index as usize].min(len);
        if done0 == len {
            continue;
        }

        let url = remote.url.clone();
        let dest = dest.to_path_buf();
        let report = Arc::clone(report);
        let slot = Arc::clone(&slots[index as usize]);
        let all_slots = Arc::new(slots.clone());
        let last = Arc::clone(&last);
        let last_ms = Arc::clone(&last_ms);
        let failure = Arc::clone(&failure);
        let outer_cancel = Arc::clone(cancel);
        let outer_pause = pause.cloned();
        let canceled_ref = Arc::clone(&canceled);
        let pool = pool.clone();
        let proxy_ref = initial.proxy.clone();
        let pin = initial.cdn;
        let allow_accel = initial.accel;

        handles.push(std::thread::spawn(move || {
            let pool = if pin {
                pool.or_else(crate::cdn_ip::current_pool)
            } else {
                None
            };
            let mut node = pool.as_ref().and_then(|p| p.current());
            let mut agent = match download_agent_for(
                proxy_ref.as_deref(),
                node.as_ref().map(|(_, target)| target),
                allow_accel,
            ) {
                Ok(agent) => agent,
                Err(err) => {
                    note_failure(&failure, err.to_string());
                    return;
                }
            };
            // 偶发掐连接很常见，重下这一段比整轮重来便宜得多
            for attempt in 0..attempts {
                if failure.lock().map(|f| f.is_some()).unwrap_or(false) {
                    return;
                }
                if outer_cancel.load(Ordering::Relaxed) {
                    canceled_ref.store(true, Ordering::Relaxed);
                    return;
                }
                if is_paused(outer_pause.as_ref()) {
                    return;
                }
                match fetch_chunk(
                    &agent,
                    &url,
                    start,
                    end,
                    total,
                    seg,
                    count,
                    false,
                    &dest,
                    &slot,
                    &all_slots,
                    &last,
                    &last_ms,
                    &report,
                    &outer_cancel,
                    outer_pause.as_ref(),
                    done0,
                ) {
                    Ok(()) => return,
                    Err(err) => {
                        // 暂停：已经写进文件的字节是有效的，槽位保持不动，
                        // 下次从 `start + 已写入` 接着下（不能回滚，否则这段白下）
                        if err == PAUSED {
                            return;
                        }
                        // 真要重试这一段了，回滚到续传起点重新写
                        slot.store(done0, Ordering::Relaxed);
                        if err == CANCELED {
                            canceled_ref.store(true, Ordering::Relaxed);
                            return;
                        }
                        // 传输层错误才换节点；HTTP 层的问题换谁都一样
                        if is_node_err(&err) {
                            if let (Some(p), Some((idx, _))) = (pool.as_ref(), node.as_ref()) {
                                p.mark_bad(*idx);
                            }
                            node = pool.as_ref().and_then(|p| p.current());
                            let next = match node.as_ref() {
                                Some((_, target)) => {
                                    download_agent_for(proxy_ref.as_deref(), Some(target), allow_accel)
                                        .ok()
                                }
                                None => download_agent_for(proxy_ref.as_deref(), None, allow_accel)
                                    .ok(),
                            };
                            if let Some(next_agent) = next {
                                agent = next_agent;
                            }
                        }
                        if attempt + 1 >= attempts {
                            note_failure(
                                &failure,
                                format!("{}（已尝试 {attempts} 次）", err_text(&err)),
                            );
                            return;
                        }
                    }
                }
            }
        }));
    }

    for handle in handles {
        let _ = handle.join();
    }

    if canceled.load(Ordering::Relaxed) {
        let _ = std::fs::remove_file(dest);
        return Err(AppError::Canceled);
    }
    // 暂停的优先级高于「失败」：暂停时线程会提前退出，别把它当成下载错误
    if is_paused(pause) {
        let offsets = slots.iter().map(|s| s.load(Ordering::Relaxed)).collect();
        return Ok(FetchState::Paused(offsets));
    }
    if let Some(err) = failure.lock().ok().and_then(|mut f| f.take()) {
        let _ = std::fs::remove_file(dest);
        return Err(AppError::other(format!(
            "CDN 分块下载失败：{err}。可以到「设置 → 下载」把并发数调成 1 再试。"
        )));
    }
    Ok(FetchState::Complete)
}

/// `fetch_chunk` 用字符串错误（它跑在裸线程里），取消/暂停用这两个哨兵值区分。
const CANCELED: &str = "__canceled__";
const PAUSED: &str = "__paused__";

/// 「这个节点不行」的前缀。
///
/// 只有传输层错误（连不上、握手失败、读到一半断了）才该归罪于节点；
/// 「HTTP 不是 206」「分块长度不符」是这一个文件 / 这一次请求的问题，
/// 换节点照样会失败，标死节点只会把整池浪费掉。
const NODE_ERR: &str = "__node__";

fn node_err(e: impl std::fmt::Display) -> String {
    format!("{NODE_ERR}{}", clean_detail(e))
}

fn is_node_err(msg: &str) -> bool {
    msg.starts_with(NODE_ERR)
}

/// 给用户看的文案：去掉内部哨兵前缀。
fn err_text(msg: &str) -> &str {
    msg.strip_prefix(NODE_ERR).unwrap_or(msg)
}

/// 记一次失败（只保留第一条：多线程同时失败时，先到的那个最有代表性）。
fn note_failure(slot: &Mutex<Option<String>>, msg: String) {
    if let Ok(mut guard) = slot.lock() {
        if guard.is_none() {
            *guard = Some(msg);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn fetch_chunk(
    agent: &ureq::Agent,
    url: &str,
    start: u64,
    end: u64,
    total: u64,
    block: u64,
    view: u64,
    queue: bool,
    dest: &Path,
    slot: &AtomicU64,
    slots: &[Arc<AtomicU64>],
    last: &AtomicU32,
    last_ms: &AtomicU64,
    report: &Reporter,
    cancel: &CancelFlag,
    pause: Option<&PauseFlag>,
    done0: u64,
) -> Result<(), String> {
    // 续传：从这一块里已经下到的位置继续要
    let from = start + done0;
    if from > end {
        return Ok(());
    }
    let resp = agent
        .get(url)
        .header("Range", &format!("bytes={from}-{end}"))
        .call()
        .map_err(node_err)?;

    // 服务器不认 Range 会直接回 200 全量，这种响应绝不能往偏移位置写
    if crate::netstat::status_code(&resp) != 206 {
        return Err(format!(
            "CDN 没有按 Range 返回（HTTP {}）",
            crate::netstat::status_code(&resp)
        ));
    }

    let mut file = OpenOptions::new()
        .write(true)
        .open(dest)
        .map_err(|e| e.to_string())?;
    file.seek(SeekFrom::Start(from))
        .map_err(|e| e.to_string())?;

    // 走一层计数：下载是唯一的大流量，每一字节都要入账
    crate::netstat::count(crate::netstat::NetKind::Download);
    let mut reader = crate::netstat::Counting::new(
        resp.into_body().into_reader(),
        crate::netstat::NetKind::Download,
    );
    let mut buf = vec![0u8; 64 * 1024];
    let mut written = 0u64;

    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(CANCELED.to_string());
        }
        if is_paused(pause) {
            return Err(PAUSED.to_string());
        }
        match reader.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                file.write_all(&buf[..n]).map_err(|e| e.to_string())?;
                written += n as u64;
                slot.store(done0 + written, Ordering::Relaxed);
                // 注意：这里传的是**文件总大小**，不是已下载量。
                // 曾经误传了槽位求和（等于当前进度），导致百分比恒为 100 被夹到 99%，
                // 界面就永远显示「下载中 1.3 KB / 1.3 KB · 99%」。
                tick(report, slots, total, block, view, queue, last, last_ms);
            }
            Err(err) => return Err(node_err(err)),
        }
    }

    if written != end - from + 1 {
        return Err(format!(
            "分块长度不符（{from}-{end} 只收到 {written} 字节）"
        ));
    }
    Ok(())
}

/// 下载完做两道体检：长度对不对、是不是真的 VPK。
/// 拦截页面（HTML 错误页）常被救成 200 返回一坨文本，不校验就会当成 mod 存进库里。
fn verify_download(path: &Path, expected: u64, wants_vpk: bool, id: &str) -> AppResult<()> {
    let actual = std::fs::metadata(path)?.len();
    if expected > 0 && actual != expected {
        let _ = std::fs::remove_file(path);
        return Err(AppError::other(format!(
            "下载不完整：期望 {}，实际 {}。请重试。",
            human_bytes(expected),
            human_bytes(actual)
        )));
    }
    if wants_vpk {
        let mut magic = [0u8; 4];
        let ok = File::open(path)
            .and_then(|mut f| f.read_exact(&mut magic).map(|_| magic))
            .map(|m| m == [0x34, 0x12, 0xAA, 0x55])
            .unwrap_or(false);
        if !ok {
            let _ = std::fs::remove_file(path);
            return Err(AppError::other(format!(
                "物品 {id} 下载到的既不是 VPK 也不是已知压缩包（可能是错误页或被网络中断），已删除。"
            )));
        }
    } else if crate::archive::sniff(path).is_none() {
        let _ = std::fs::remove_file(path);
        return Err(AppError::other(format!(
            "物品 {id} 下载到的既不是 VPK 也不是已知压缩包（可能是错误页或被网络中断），已删除。"
        )));
    }
    Ok(())
}

/// 校验产物：这一趟算出来的 sha1（没算就是 `None`），调用方留着写 meta.json。
type VpkCheck = Option<String>;

/// 从 CDN 直链里取文件指纹。
///
/// Steam 的内容直链形如 `https://cdn.steamusercontent.com/ugc/<ugc>/<sha1>/`，
/// 末尾那串 40 位十六进制**就是这份文件的 SHA1**，跟下载完自己算出来的一模一样。
/// 这是唯一一个「官方给出的、能逐字节验证整份文件」的值，比 VPK 目录树里的
/// CRC32 更强：CRC 只能说明「和打包时记的一致」，sha1 说明「和 CDN 上那份一致」。
///
/// 取不到就返回 `None`（退回老的 CRC 校验），不报错：Steam 哪天换了 URL 形态，
/// 下载不该因此失败。
pub fn url_sha1(url: &str) -> Option<String> {
    let path = url.split(['?', '#']).next().unwrap_or(url);
    let tail = path.trim_end_matches('/').rsplit('/').next()?;
    (tail.len() == 40 && tail.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| tail.to_ascii_lowercase())
}

/// 下载完成后的 VPK 完整性校验。
///
/// - 结构：目录树能解析、每个条目都落在文件范围内（能发现截断）
/// - 内容：有直链指纹就比 sha1（顺带留下这个值写 meta.json）；没有就退回目录树里
///   记录的 CRC32 逐条比对。`deep` 关掉时两者都跳过，省一次全量读盘。
///
/// `progress` 会在读盘过程中被频繁调用（每 256 KB 一次），调用方要自己节流。
fn verify_vpk_content(
    path: &Path,
    id: &str,
    deep: bool,
    expected_sha1: Option<&str>,
    mut progress: Option<&mut dyn FnMut(u64, u64)>,
) -> AppResult<VpkCheck> {
    let archive = VpkArchive::open(path)
        .map_err(|err| AppError::other(format!("物品 {id} 的 VPK 结构已损坏：{err}")))?;
    // 偏移和长度先过一遍：截断的文件在这里就能拦住，不用把几个 G 读完才发现
    let layout = archive
        .verify_layout()
        .map_err(|err| AppError::other(format!("物品 {id} 校验失败：{err}")))?;

    if !deep {
        return Ok(None);
    }

    // 有直链指纹就比 sha1：一遍顺序读，比 CRC 逐条跳读更友好，且校验的是
    // 「和 CDN 上那份完全一致」。取不到指纹（比如从游戏缓存复制的）才退回 CRC。
    if let Some(want) = expected_sha1 {
        let got = match progress.take() {
            Some(cb) => {
                crate::l4d2::addons::file_sha1_with_progress(path, |done, total| cb(done, total))?
            }
            None => crate::l4d2::addons::file_sha1(path)?,
        };
        if !got.eq_ignore_ascii_case(want) {
            return Err(AppError::other(format!(
                "物品 {id} 内容与直链指纹不一致：本地 {got}，直链 {want}。\
                 文件已删除，请重试下载（多线程并发时偶发，重下一次通常就好）。"
            )));
        }
        crate::logs::info(
            "download",
            format!(
                "校验通过 #{}：sha1 与直链一致（{} 个条目 / {}）· {}…",
                id,
                layout.entries,
                human_bytes(layout.data_bytes),
                &got[..got.len().min(12)]
            ),
        );
        return Ok(Some(got));
    }

    let info = match progress.take() {
        Some(cb) => archive.verify_crc_with(cb),
        None => archive.verify_crc(),
    }
    .map_err(|err| AppError::other(format!("物品 {id} 校验失败：{err}")))?;

    crate::logs::info(
        "download",
        format!(
            "校验通过 #{}：{} 个条目 / {}，CRC 比对 {} 条（直链没带指纹）",
            id,
            info.entries,
            human_bytes(info.data_bytes),
            info.crc_checked
        ),
    );
    Ok(None)
}

/// 校验进度要不要往界面上报。
///
/// 读本地盘一秒能过好几个 GB，256 KB 一次回调等于一秒几千条事件，会把 IPC 打满。
/// 双闸门：整数百分比变了就报（保证进度条每格都有），没变时至少隔 150ms
/// 才补一次（不然长时间停在同一个整数上会被当成卡死）。
fn should_report_verify(step: i32, last: i32, since: Duration) -> bool {
    step != last || since >= Duration::from_millis(150)
}

/// 校验并把读盘进度报给界面。
///
/// 大 MOD 要全量读一遍盘（算 sha1 或 CRC），几秒里页面一动不动，看着像卡死；把这趟
/// 进度报上去，「已完成」之前那一格才有内容可看。本地盘一秒能过好几个 GB，
/// 每 256 KB 回调一次太密，所以用「整数百分比变化 + 150ms」双闸门节流。
///
/// `expected_sha1` 一般来自直链（见 [`url_sha1`]）：给了就比 sha1，不给退回 CRC。
fn verify_with_progress(
    report: &PhaseReporter,
    path: &Path,
    id: &str,
    deep: bool,
    expected_sha1: Option<&str>,
) -> AppResult<VpkCheck> {
    report(
        "verifying",
        Some(0.0),
        "校验文件…",
        &ProgressSnapshot::default(),
    );

    let mut last_pct = -1i32;
    let mut last_at = Instant::now();
    let mut on = |done: u64, total: u64| {
        let pct = if total == 0 {
            100.0
        } else {
            (done as f64 / total as f64 * 100.0) as f32
        };
        let step = pct as i32;
        if !should_report_verify(step, last_pct, last_at.elapsed()) {
            return;
        }
        last_pct = step;
        last_at = Instant::now();
        report(
            "verifying",
            Some(pct.min(99.5)),
            &format!(
                "校验中 {} / {}",
                human_bytes(done.min(total)),
                human_bytes(total)
            ),
            &ProgressSnapshot::default(),
        );
    };
    verify_vpk_content(path, id, deep, expected_sha1, Some(&mut on))
}

/// 拿直链：**强制走匿名接口**。
///
/// 官方 `GetDetails` 的返回里没有 `file_url`（只有 `hcontent_file` 和空 `filename`），
/// 而 CDN 直链中间那段 SHA 没法从 ugc id 推出来——所以下载必须问匿名接口。
/// 这是「官方优先」唯一的例外，和付费/鉴权无关，纯粹是字段缺失。
fn direct_url(id: &str, settings: &Settings) -> AppResult<Option<(String, Option<String>)>> {
    let detail = legacy_detail_json(id, settings)?;
    let filename = non_empty(&detail, "filename");
    Ok(non_empty(&detail, "file_url").map(|url| (url, filename)))
}

/// 作者昵称**不再有独立的抓取入口**。
///
/// 这里原本有一条 `GET /profiles/<steamID64>/?xml=1` 的兜底（还配了一个进程内
/// 缓存 + 429 退避重试）。它被删掉了，原因有两条：
/// 1. 那个接口限流很凶，连着查就 429，重试只会把等待时间拖长；
/// 2. 昵称和标题、简介本来就在同一个物品页里，网页都抓不到的话，它大概率也抓不到。
///
/// 现在只有一个来源：`scrape_page` 下载的那份 HTML（`parse_creator_name`）。
/// 抓不到就留空，界面显示作者 SteamID —— 17 位数字点进 community 就能找到人。
fn decode_entities(input: &str) -> String {
    input
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
}

impl DescSeg {
    fn plain(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            url: None,
        }
    }
}

/// 往分段数组里追加纯文字：并进上一段（省得一个字一段），
/// 顺手把跨段的连续换行折成一个——和老的 `html_to_text` 整段处理保持一致。
fn push_plain(segs: &mut Vec<DescSeg>, text: &str) {
    if text.is_empty() {
        return;
    }
    match segs.last_mut() {
        Some(last) if last.url.is_none() => {
            if last.text.ends_with('\n') {
                last.text.push_str(text.trim_start_matches('\n'));
            } else {
                last.text.push_str(text);
            }
        }
        _ => segs.push(DescSeg::plain(text)),
    }
}

/// 分段拼回纯文本：`description` 字段仍要能给人看、给搜索用。
fn segments_text(segs: &[DescSeg]) -> String {
    let mut out = String::new();
    for seg in segs {
        out.push_str(&seg.text);
    }
    out.trim().to_string()
}

/// 按字符数截断分段，和纯文本用同一套规则（否则「看原文」和中文版长度对不上）。
fn truncate_segments(segs: Vec<DescSeg>, max: usize) -> Vec<DescSeg> {
    let mut out: Vec<DescSeg> = Vec::with_capacity(segs.len());
    let mut left = max;
    let mut cut = false;
    for mut seg in segs {
        let n = seg.text.chars().count();
        if n <= left {
            left -= n;
            out.push(seg);
            continue;
        }
        seg.text = seg.text.chars().take(left).collect();
        seg.text.push('…');
        out.push(seg);
        cut = true;
        break;
    }
    if cut {
        // 截断后末尾的空行没意义
        if let Some(last) = out.last_mut() {
            let trimmed = last.text.trim_end().to_string();
            last.text = trimmed;
        }
    }
    out
}

/// 简介统一出口：BBCode → 分段 → 截断，纯文本由分段拼回。
///
/// 两件事必须一起做：只截纯文本会让界面上的链接跑到文字之外，
/// 只截分段又会让 `description` 和界面对不上。
fn prepare_description(raw: &str) -> (String, Vec<DescSeg>) {
    let segs = trim_segments_edges(truncate_segments(
        linkify_segments(bbcode_segments(raw.trim())),
        MAX_DESC_CHARS,
    ));
    (segments_text(&segs), segs)
}

/// 裸链接变可点分段。
///
/// 作者经常直接把地址贴进简介（`Where to post: https://...`），既不加 `[url]`，网页那边
/// 也没有 `<a>`（Steam 是前端脚本识别成链接的）。我们按纯文本渲染，界面上就是一串点不动的字
/// —— `3705096470` 那条的整段简介全栽在这儿。所以这里把 `http(s)://` 开头的片段切出来单独成段，
/// 前后的文字各留一段；已经有 `url` 的分段（`[url]` / `<a>`）原样跳过。
///
/// 只在空白、引号、尖括号和中日文标点处断开，再去掉结尾的英文标点（`see https://x.com/a.` 里的句号）。
fn linkify_segments(segs: Vec<DescSeg>) -> Vec<DescSeg> {
    let mut out: Vec<DescSeg> = Vec::with_capacity(segs.len());
    for seg in segs {
        if seg.url.is_some() {
            out.push(seg);
            continue;
        }
        let mut rest = seg.text.as_str();
        while let Some(pos) = find_url_start(rest) {
            let (head, tail) = rest.split_at(pos);
            if !head.is_empty() {
                out.push(DescSeg {
                    text: head.to_string(),
                    url: None,
                });
            }
            let end = url_end(tail);
            if end == 0 {
                // 认出来又不成立（比如只剩 `http://` 没了下文），按原文收着别丢字
                out.push(DescSeg {
                    text: tail.to_string(),
                    url: None,
                });
                rest = "";
                break;
            }
            let url = &tail[..end];
            out.push(DescSeg {
                text: url.to_string(),
                url: Some(url.to_string()),
            });
            rest = &tail[end..];
        }
        if !rest.is_empty() {
            out.push(DescSeg {
                text: rest.to_string(),
                url: None,
            });
        }
    }
    out
}

/// 找下一个 `http://` / `https://` 的起始字节位。
///
/// 前面挨着字母数字的不算（`xhttps://` 之类是作者笔误或别的协议尾巴），免得把半截词当链接。
fn find_url_start(s: &str) -> Option<usize> {
    // 只折 ASCII 大小写：它不改字节长度，下面的下标还能直接用在原文上
    let lower = s.to_ascii_lowercase();
    let mut from = 0;
    while let Some(rel) = lower[from..].find("http") {
        let pos = from + rel;
        let tail = &lower[pos..];
        if tail.starts_with("http://") || tail.starts_with("https://") {
            let boundary = pos == 0
                || !s[..pos]
                    .chars()
                    .next_back()
                    .is_some_and(|c| c.is_alphanumeric());
            if boundary {
                return Some(pos);
            }
        }
        from = pos + 4;
    }
    None
}

/// 从 `http...` 起算地址到哪儿结束（字节位）。
fn url_end(s: &str) -> usize {
    let mut end = s.len();
    for (i, c) in s.char_indices() {
        if c.is_whitespace()
            || matches!(
                c,
                '<' | '>'
                    | '"'
                    | '\''
                    | '，'
                    | '。'
                    | '、'
                    | '；'
                    | '：'
                    | '！'
                    | '？'
                    | '（'
                    | '）'
                    | '《'
                    | '》'
                    | '「'
                    | '」'
                    | '『'
                    | '』'
                    | '【'
                    | '】'
            )
        {
            end = i;
            break;
        }
    }
    while end > 0 {
        let c = s[..end].chars().next_back().expect("end 落在字符边界上");
        if matches!(
            c,
            '.' | ',' | ';' | ':' | '!' | '?' | ')' | ']' | '}' | '\'' | '"'
        ) {
            end -= c.len_utf8();
        } else {
            break;
        }
    }
    end
}

/// 掐掉首段的前导空白和末段的尾部空白。
///
/// 纯文本那边 `trim()` 一眼就干净了，但界面渲染的是分段：作者习惯在简介开头敲几个空行，
/// 不掐掉的话描述框顶部就凭空多出一段空白。
fn trim_segments_edges(mut segs: Vec<DescSeg>) -> Vec<DescSeg> {
    if let Some(first) = segs.first_mut() {
        first.text = first.text.trim_start().to_string();
    }
    if let Some(last) = segs.last_mut() {
        last.text = last.text.trim_end().to_string();
    }
    segs.retain(|s| !s.text.is_empty());
    segs
}

/// BBCode → 分段：`[h1]`/`[h2]` 换行、`[*]` 项目符号（老 `strip_bbcode` 的规则），
/// 另外把 `[url=地址]文字[/url]` 变成带链接的分段。
fn bbcode_segments(input: &str) -> Vec<DescSeg> {
    let mut segs: Vec<DescSeg> = Vec::new();
    let mut text = String::new();
    // 正在 `[url]` 里：(href, 链接文字)；`[url]` 不带参数时 href 为空，收尾时用文字补齐
    let mut link: Option<(String, String)> = None;
    let mut chars = input.chars().peekable();

    while let Some(c) = chars.next() {
        if c != '[' {
            match link.as_mut() {
                Some((_, label)) => label.push(c),
                None => text.push(c),
            }
            continue;
        }
        // 吃到 `]` 为止；到末尾都没闭合就当普通方括号
        let mut tag = String::new();
        let mut closed = false;
        while let Some(&next) = chars.peek() {
            chars.next();
            if next == ']' {
                closed = true;
                break;
            }
            tag.push(next);
        }
        if !closed {
            text.push('[');
            text.push_str(&tag);
            continue;
        }

        let lower = tag.to_ascii_lowercase();
        if lower.starts_with("url=") {
            // 用原始 tag 取地址（地址大小写敏感），`url=` 是 4 个 ASCII 字节
            let href = tag["url=".len()..].trim().trim_matches('"').to_string();
            push_plain(&mut segs, &text);
            text.clear();
            link = Some((href, String::new()));
        } else if lower == "url" {
            push_plain(&mut segs, &text);
            text.clear();
            link = Some((String::new(), String::new()));
        } else if lower == "/url" {
            if let Some((href, label)) = link.take() {
                let href = if href.is_empty() {
                    label.trim().to_string()
                } else {
                    href
                };
                match normalize_url(&href) {
                    Some(url) if !label.trim().is_empty() => {
                        segs.push(DescSeg {
                            text: label,
                            url: Some(url),
                        });
                    }
                    // 不是 http(s)（`steam://` / 相对路径解析失败）就降级成文字，不给前端添坑
                    _ => push_plain(&mut segs, &label),
                }
            }
        } else if tag.starts_with("h1") || tag.starts_with("h2") || tag == "/h1" || tag == "/h2" {
            text.push('\n');
        } else if tag == "*" {
            text.push_str("\n· ");
        }
    }

    push_plain(&mut segs, &text);
    if let Some((_, label)) = link {
        push_plain(&mut segs, &label);
    }
    segs
}

/// 只放行 http/https：`javascript:` / `steam://` 之类一律不进前端（点一下就是执行 shell）。
///
/// 工坊网页把外链包了一层 `.../linkfilter/?u=<百分号编码的真地址>`，这里顺手解掉；
/// 站内相对路径补成 `steamcommunity.com` 的绝对地址。
fn normalize_url(raw: &str) -> Option<String> {
    const FILTER: &str = "linkfilter/?u=";
    let url = raw.trim();
    let url = match url.find(FILTER) {
        Some(i) => {
            let rest = &url[i + FILTER.len()..];
            let encoded = rest.split('&').next().unwrap_or(rest);
            percent_decode(encoded)
        }
        None => url.to_string(),
    };
    let url = url.trim();
    if url.is_empty() {
        return None;
    }
    if url.starts_with('/') {
        return Some(format!("https://steamcommunity.com{url}"));
    }
    let lower = url.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") {
        Some(url.to_string())
    } else {
        None
    }
}

/// `%E4%B8%AD` → `中`。只处理 `%XX`，解不出来就原样保留（不吞字符）。
fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).ok();
            if let Some(byte) = hex.and_then(|h| u8::from_str_radix(h, 16).ok()) {
                out.push(byte);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// 从 `href="…"` / `class="…"` 里取值（只用于标签片段，不解析完整文档）。
fn attr(tag: &str, name: &str) -> Option<String> {
    let needle = format!("{name}=\"");
    let start = tag.find(&needle)? + needle.len();
    let rest = &tag[start..];
    let end = rest.find('"')?;
    Some(decode_entities(&rest[..end]))
}

/// 取简介 div 的**内部 HTML**（正文里的 `<a>` 还得再解析成链接，不能直接转纯文本）。
fn description_inner<'a>(html: &'a str, marker: &str) -> Option<&'a str> {
    // 必须匹配完整的 class 属性：页面里同时存在 `workshopItemDescription`
    // 和 `workshopItemDescriptionTitle`，用前缀匹配会先命中后者、抓到「简介」标签文字。
    let needle = format!("class=\"{marker}\"");
    let class_at = html.find(&needle)?;
    // 回退到这个 class 所属 div 的开标签，内容从开标签的 `>` 之后开始
    let start = html[..class_at].rfind("<div")?;
    let after_tag = html[start..].find('>')? + start + 1;
    let mut depth: i32 = 1;
    let mut pos = after_tag;
    let bytes = html.as_bytes();
    let mut end = None;
    while pos + 1 < bytes.len() {
        // 注意：`</div>` 以 `</` 开头，不能只判断 `<d`，否则闭合标签永远匹配不上，
        // depth 不会回落，解析结果必然是 None。
        if bytes[pos] == b'<' {
            if bytes[pos..].starts_with(b"<div") {
                depth += 1;
                pos += 4;
                continue;
            }
            if bytes[pos..].starts_with(b"</div") {
                depth -= 1;
                if depth == 0 {
                    end = Some(pos);
                    break;
                }
                pos += 5;
                continue;
            }
        }
        pos += 1;
    }
    Some(&html[after_tag..end?])
}

/// 简介 HTML → 分段：`<a>` 变链接，Steam 插在链接后面的
/// `<span class="bb_link_host">[域名]</span>` 整段丢掉（它只是给人看的域名提示）。
fn html_description_segments(inner: &str) -> Vec<DescSeg> {
    let mut segs: Vec<DescSeg> = Vec::new();
    let mut rest = inner;
    while !rest.is_empty() {
        let next_anchor = rest.find("<a ");
        let next_host = rest.find("class=\"bb_link_host\"");
        let cut = match (next_anchor, next_host) {
            (Some(a), Some(h)) if h < a => h,
            (Some(a), _) => a,
            (None, Some(h)) => h,
            (None, None) => break,
        };
        if cut > 0 {
            push_plain(&mut segs, &html_to_text_raw(&rest[..cut]));
            rest = &rest[cut..];
            continue;
        }
        if rest.starts_with("<a ") {
            let Some(gt) = rest.find('>') else { break };
            let open = &rest[..gt];
            let Some(close) = rest.find("</a>") else {
                break;
            };
            let label = html_to_text_raw(&rest[gt + 1..close]);
            match attr(open, "href").as_deref().and_then(normalize_url) {
                Some(url) if !label.trim().is_empty() => segs.push(DescSeg {
                    text: label,
                    url: Some(url),
                }),
                _ => push_plain(&mut segs, &label),
            }
            rest = &rest[close + 4..];
        } else {
            // 走到 bb_link_host：跳到它的 `</span>` 之后
            let Some(close) = rest.find("</span>") else {
                break;
            };
            rest = &rest[close + 7..];
            // span 前面常跟一个空格/换行，别让它在正文里留个孤零零的空白
            if segs.last().map(|s| s.text.ends_with(' ')).unwrap_or(false) {
                if let Some(last) = segs.last_mut() {
                    last.text = last.text.trim_end().to_string();
                }
            }
        }
    }
    push_plain(&mut segs, &html_to_text_raw(rest));
    segs
}

/// 本地已存在该物品时的说明（游戏缓存 / 目标库）。
///
/// 只认**目标库**（界面上「下载到」选的那本），三种布局都认：自建库是
/// 「一个 MOD 一个文件夹」`<库>/<id>/<id>.vpk`（旁边还有封面和 meta.json），
/// 游戏库是平铺的 `<库>/<id>.vpk` 或 `<库>/workshop/<id>.vpk`。
///
/// 不跨库查：别的库里有这份文件，不代表「目标库」里已经有了。以前遍历全部库，
/// 结果游戏 addons 里装过的合集，在「下到自建库」时也全标成「已在库中」，
/// 用户点开自己的库发现一个都没有。
fn local_state(id: &str, settings: &Settings, target: Option<&str>) -> Option<String> {
    if let Some(dir) = game_cache_dir(id) {
        return Some(format!("游戏缓存里已有：{}", dir.to_string_lossy()));
    }
    // 优先用界面上的「下载到」那本库；没传（或已经不存在）才退回当前库
    let lib = target
        .and_then(|id| settings.libraries.iter().find(|lib| lib.id == id))
        .or_else(|| settings.active_library())?;
    let name = local_vpk(&PathBuf::from(&lib.path), id)?;
    Some(format!("库「{}」里已有 {name}", lib.name))
}

/// 库根目录下这件物品的 vpk 相对路径（含子目录），没有就 `None`。
///
/// 只认 `.vpk`：删除 MOD 后 `<id>/` 这个文件夹还在（封面、meta.json 留在原处），
/// 按「目录里有东西」判断会把删掉的物品又算成「已在库中」。
fn local_vpk(root: &Path, id: &str) -> Option<String> {
    let is_vpk = |name: &str| name.to_ascii_lowercase().ends_with(".vpk");

    // 自建库：`<id>/` 里任何一个 vpk（文件名不一定等于 id）
    if let Ok(entries) = std::fs::read_dir(root.join(id)) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if is_vpk(&name) && entry.path().is_file() {
                return Some(format!("{id}/{name}"));
            }
        }
    }
    // 平铺：游戏库的 `<id>.vpk`，以及 addons/workshop 下那一层
    let flat = format!("{id}.vpk");
    for (dir, prefix) in [
        (root.to_path_buf(), ""),
        (root.join("workshop"), "workshop/"),
    ] {
        if dir.join(&flat).is_file() {
            return Some(format!("{prefix}{flat}"));
        }
    }
    None
}

/// `steamapps/workshop/content/550/<id>`（任意 Steam 库）
fn game_cache_dir(id: &str) -> Option<PathBuf> {
    for root in locator::library_roots() {
        let dir = root
            .join("steamapps")
            .join("workshop")
            .join("content")
            .join(APP_ID)
            .join(id);
        if dir.is_dir() {
            return Some(dir);
        }
    }
    None
}

/// 给临时文件、封面、meta.json 预留的余量，随本次下载量浮动（4~64 MB）。
///
/// 以前固定留 256 MB：目标盘只剩 97 MB 时，哪怕这次只要下 150 KB 也会被
/// 误判成「空间不足」，明明放得下却下不了。现在按 5% 浮动，大文件仍留足缓冲，
/// 小文件只留 4 MB 底噪；真写不下时写盘会报 ENOSPC，自动暂停兜底。
fn space_reserve(remaining: u64) -> u64 {
    (remaining / 20).clamp(4 * 1024 * 1024, 64 * 1024 * 1024)
}

/// 开跑前看一眼目标盘：这次还要写多少、盘上还剩多少。
///
/// 查不到（非 Windows / 目录异常）就直接放行——这只是个提前提示，不能变成新的
/// 「下载不了」的理由。续传时扣掉已经落盘的部分，别拿整份体积去要求剩余空间。
fn ensure_disk_space(part: &Path, total: u64) -> AppResult<()> {
    let Some(free) = crate::disk::free_space(part) else {
        return Ok(());
    };
    let already = std::fs::metadata(part).map(|m| m.len()).unwrap_or(0);
    let remaining = total.saturating_sub(already);
    let need = remaining.saturating_add(space_reserve(remaining));
    if free < need {
        return Err(AppError::other(format!(
            "磁盘空间不足：这次还要下载 {}，目标盘只剩 {}。先清理一些空间（或把库换到别的盘）再试。",
            crate::disk::human(remaining),
            crate::disk::human(free)
        )));
    }
    Ok(())
}

/// 下载工坊物品到指定库。
///
/// 不做 SteamCMD、不做登录：CDN 直链本身就是匿名公开对象，
/// 多线程只是多开几条到 CDN 的连接。
///
/// `report` 上报阶段与进度，`cancel` 为真时尽快中止（分块下载会在每块后检查）。
/// 删掉某个物品遗留的半成品（`<id>.<ext>.part`）。
///
/// 只有在「不续传」时调用：上一轮的临时文件布局对不上，留着只会串数据。
fn clear_stale_parts(dir: &Path, id: &str) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let prefix = format!("{id}.");
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with(&prefix) && name.ends_with(".part") {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub fn download(
    settings: &Settings,
    id: &str,
    library_id: Option<&str>,
    target_dir: &Path,
    report: &PhaseReporter,
    cancel: &CancelFlag,
    pause: Option<&PauseFlag>,
    resume: &[u64],
    sub_dir: Option<&str>,
    // 调用方手里已有的 CDN 直链（工坊详情页解析过的 `file_url`）。
    // 有它就不必再打一次详情接口——那份接口返回的正是同一个 `file_url`。
    // 链接过期时下面探测失败会重新解析一次，所以这里可以放心直接用。
    known_url: Option<&str>,
) -> AppResult<DownloadOutcome> {
    let started = Instant::now();
    let library_id = library_id.unwrap_or("").to_string();
    std::fs::create_dir_all(target_dir)?;
    // 自建库按 MOD 建文件夹：`<库>/<id>/<id>.vpk` + 封面 + meta.json。
    // 游戏库不能这么放——L4D2 只认 addons 根目录和 addons/workshop/ 两层。
    let work_dir = match sub_dir {
        Some(name) => {
            let dir = target_dir.join(name);
            std::fs::create_dir_all(&dir)?;
            dir
        }
        None => target_dir.to_path_buf(),
    };
    // 返回给调用方的文件名要带上级目录，因为库里的键就是相对库根的路径
    let rel_prefix = sub_dir.map(|s| format!("{s}/")).unwrap_or_default();
    check_cancel(cancel)?;

    // 1) 游戏缓存里已有：本地复制最快，也顺手省掉一次下载
    if let Some(cache) = game_cache_dir(id) {
        report(
            "copying",
            None,
            "从游戏缓存复制…",
            &ProgressSnapshot::default(),
        );
        let copied = copy_vpks(&cache, &work_dir, id)?;
        if !copied.is_empty() {
            let mut verified = false;
            for name in &copied {
                let path = work_dir.join(name);
                let is_vpk = path
                    .extension()
                    .and_then(|e| e.to_str())
                    .map(|e| e.eq_ignore_ascii_case("vpk"))
                    .unwrap_or(false);
                if !is_vpk {
                    continue;
                }
                // 从游戏缓存复制：手上没有直链，取不到指纹，退回结构 + CRC 校验
                if let Err(err) =
                    verify_with_progress(report, &path, id, settings.verify_downloads, None)
                {
                    // 复制出来的这一套不完整，全删掉，别在库里留半个 MOD
                    for name in &copied {
                        let _ = std::fs::remove_file(work_dir.join(name));
                    }
                    return Err(err);
                }
                verified = true;
            }
            report("done", Some(100.0), "已完成", &ProgressSnapshot::default());
            return Ok(DownloadOutcome::Done(DownloadReport {
                id: id.to_string(),
                source: "game-cache".to_string(),
                threads: 0,
                library_id,
                library_path: target_dir.to_string_lossy().to_string(),
                files: copied.iter().map(|n| format!("{rel_prefix}{n}")).collect(),
                elapsed_ms: started.elapsed().as_millis() as u64,
                sha1: HashMap::new(),
                verified,
            }));
        }
    }

    // 2) CDN 直链 + 分块并发
    //
    // 详情页已经把 `file_url` 一起给我们了（`known_url`）：同一个接口的同一个字段，
    // 再问一遍只是让用户多等一次往返。没带（深链 / 合集展开 / 更新下载）才去解析。
    let known = known_url.filter(|u| u.starts_with("https://"));
    report(
        "resolving",
        None,
        if known.is_some() {
            "准备下载…"
        } else {
            "正在获取直链…"
        },
        &ProgressSnapshot::default(),
    );
    let (mut url, filename) = match known {
        Some(url) => (url.to_string(), None),
        None => direct_url(id, settings)?.ok_or_else(|| {
            AppError::other(format!(
                "物品 {id} 没有可用的下载直链。可能是作者设了私有、物品已删除，\
                 或者 Steam 调整了接口。可以稍后重试，或先在浏览器里订阅它。"
            ))
        })?,
    };
    check_cancel(cancel)?;

    // 合集在物品接口里同样是 result=1，但 `file_url` 指向的是它的封面图。
    // 正常链接会标成 list 走展开，可万一被当成单个物品放进来，绝不能把一张 jpg 存进库里。
    if looks_like_image(filename.as_deref()) {
        return Err(AppError::other(format!(
            "物品 {id} 返回的是图片（{}），说明它其实是合集。请用合集链接 saferoom://list/{id} 重试。",
            filename.as_deref().unwrap_or("-")
        )));
    }

    // 只有这条路径会真的碰 CDN；游戏缓存复制那条分支上面已经返回了
    let proxy_url = download_proxy(settings);
    // 开关开着、没走代理才拿得到池；否则这里就是 None，和加功能前完全一样
    let pool = crate::cdn_ip::pool(settings);
    let egress_now = crate::egress::get_or(settings);
    crate::logs::net(
        "download",
        format!(
            "下载链路：{}{}",
            match egress_now.proxy.as_deref() {
                Some(p) => format!("经代理 {}", mask_proxy(p)),
                None if egress_now.accel => "Steam 浏览加速（跟随网络设置）".to_string(),
                None if egress_now.cdn => "IP 优选（直连并钉最快节点）".to_string(),
                None => "直连（不走代理）".to_string(),
            },
            pool.as_ref()
                .map(|p| format!("，CDN 节点池 {} 个（第 {} 轮）", p.len(), p.generation()))
                .unwrap_or_default()
        ),
    );
    let (agent, remote, cdn_ip) =
        match probe_with_failover(proxy_url.as_deref(), pool.as_deref(), &url) {
            Ok(v) => v,
            // 详情页带下来的直链可能已经过期（同一件内容换过 CDN 地址）。这时别直接把
            // 「下载失败」甩给用户——重新解析一次，换成新地址再探测，多半就好了。
            Err(err) if known.is_some() => {
                report(
                    "resolving",
                    None,
                    "直链已失效，重新解析…",
                    &ProgressSnapshot::default(),
                );
                crate::logs::warn("download", format!("直链探测失败，重新解析：{err}"));
                let Some((fresh, _)) = direct_url(id, settings)? else {
                    return Err(err);
                };
                url = fresh;
                probe_with_failover(proxy_url.as_deref(), pool.as_deref(), &url)?
            }
            Err(err) => return Err(err),
        };
    if let Some(ip) = &cdn_ip {
        crate::logs::net("download", format!("CDN 节点：{ip}（优选）"));
    }

    let ext = filename
        .as_deref()
        .and_then(|f| Path::new(f).extension().and_then(|e| e.to_str()))
        .unwrap_or("vpk")
        .to_ascii_lowercase();
    // 最终文件名在下载完嗅过魔数后再定（接口给的 ext 可能和实际内容不符）；
    // 半成品写 `.part`：暂停时它会留在库里，用最终文件名会被 MOD 列表当成一个坏 mod
    let part = work_dir.join(format!("{id}.{ext}.part"));

    // 空间不够就别开跑：整合包十几 GB，下到 90% 才发现盘满，留下的是一个满盘半成品
    // 加一句「下载失败」。这里按「这次还要写多少」判断（续传时扣掉已落盘的部分）。
    ensure_disk_space(&part, remote.size)?;

    let wanted = settings.download_threads();
    let parallel = remote.ranges && remote.size >= MIN_PARALLEL_SIZE && wanted > 1;
    // 两种策略记进度的手册不同：均分是「一段一格」，小块队列是「一块一格」。
    let queue_mode = settings.download_strategy != "segmented";
    let block = if queue_mode {
        block_size(settings.download_block_mb)
    } else {
        (remote.size + wanted.max(1) as u64 - 1) / wanted.max(1) as u64
    };
    // 文件还装不满一块：切出来只有一块，多开线程也没东西可抢，退回单线程
    let threads = if parallel && !(queue_mode && remote.size <= block) {
        wanted.clamp(1, MAX_DOWNLOAD_THREADS)
    } else {
        1
    };

    // 续传偏移必须和这一次的分块布局一一对应，对不上就当作从头下。
    // 队列模式按「块数」比长度（不是线程数）——否则暂停恢复会被判成布局不符，
    // 半成品清掉、从 0 重下。
    let mut usable_resume: Vec<u64> = if resume_layout_matches(
        remote.size,
        threads,
        &settings.download_strategy,
        block,
        resume,
    ) {
        resume.to_vec()
    } else {
        Vec::new()
    };
    let continuing = !usable_resume.is_empty();
    if !continuing {
        clear_stale_parts(&work_dir, id);
    }

    // 握手只量得出延迟，量不出带宽。真开始下载前，在最快的两个候选节点上各拉
    // 256 KB 真实数据比一比；赢家那段字节直接写进半成品当文件开头，
    // 所以只有落选节点那一份是白花的（256 KB）。
    let mut cdn_ip = cdn_ip;
    if !continuing && threads > 1 {
        if let Some(pool_ref) = pool.as_deref() {
            let layout_block = if queue_mode {
                block
            } else {
                remote.size.div_ceil(threads as u64)
            };
            let probe_len = PREFETCH_BYTES.min(layout_block);
            if probe_len > 0 && remote.size > probe_len * 2 && pool_ref.candidates(2).len() > 1 {
                if let Some((idx, ip, speed)) =
                    prefetch_best(pool_ref, proxy_url.as_deref(), &remote, &part, probe_len)
                {
                    pool_ref.mark_good(idx);
                    cdn_ip = Some(ip.clone());
                    // 续传偏移的布局必须和 fetch_* 里算的完全一致，
                    // 否则第一格的对不上，这段字节会被判成脏数据重下
                    let count = if queue_mode {
                        remote.size.div_ceil(block) as usize
                    } else {
                        threads as usize
                    };
                    usable_resume = vec![0u64; count];
                    usable_resume[0] = probe_len;
                    crate::logs::net(
                        "download",
                        format!(
                            "节点 {ip} 实测吞吐最快（{}/s），前 {} 已写入半成品",
                            human_bytes(speed),
                            human_bytes(probe_len)
                        ),
                    );
                }
            }
        }
    }

    let label = if threads > 1 {
        format!("开始下载（{threads} 线程）…")
    } else {
        "开始下载…".to_string()
    };
    let resumed_bytes: u64 = usable_resume.iter().sum();
    let label = if continuing && resumed_bytes > 0 {
        format!("继续下载（已有 {}）…", human_bytes(resumed_bytes))
    } else {
        label
    };

    // 一开始就把进度推下去（续传时带上已有进度），界面能在暂停后原样画出来。
    // 队列模式一块一格；均分模式一段一线程。
    let block = if queue_mode {
        block
    } else {
        remote.size.max(1)
    };
    let block_count = remote.size.div_ceil(block) as usize;
    let initial_chunks = if queue_mode {
        let offsets = if usable_resume.is_empty() {
            vec![0u64; block_count]
        } else {
            usable_resume.clone()
        };
        block_chunks(remote.size, block, &offsets)
    } else {
        let folded = fold_progress(remote.size, threads, block, &usable_resume);
        chunk_ranges(remote.size, threads)
            .into_iter()
            .enumerate()
            .map(|(i, mut c)| {
                c.done = folded.get(i).copied().unwrap_or(0).min(c.end - c.start + 1);
                c
            })
            .collect()
    };
    let (proxy_first, cdn_first) = live_egress(&proxy_url, cdn_ip.is_some());
    report(
        "downloading",
        Some(0.0),
        &label,
        &ProgressSnapshot {
            threads,
            chunks: initial_chunks,
            bytes_done: resumed_bytes,
            bytes_total: remote.size,
            proxy: proxy_first,
            cdn_ip: if cdn_first { cdn_ip.clone() } else { None },
            cdn: cdn_first,
        },
    );

    // 逐线程速度：记录上次各槽位字节数与采样时刻（只有均分策略用得上）
    let speed_mark = Arc::new(Mutex::new((vec![0u64; threads as usize], Instant::now())));
    let phase = Arc::clone(report);
    let threads_n = threads;
    let proxy_tag = proxy_url.clone();
    let cdn_tag = cdn_ip.clone();
    let cdn_seeded = cdn_ip.is_some();
    // 中途切到优选时，节点是各线程在块边界上新钉的，本地那个 `cdn_tag` 早就过时了。
    // 池子里「此刻的当前节点」就是线程刚拿到的那个，问它比问一轮前的快照准。
    let pool_tag = pool.clone();
    let queue_n = queue_mode;
    let block_n = block;
    let ticker: Reporter = Arc::new(move |done: u64, total: u64, slots: &[u64]| {
        let chunks = if queue_n {
            // 小块队列：slots 就是每块的已下字节，界面上直接一格一块
            block_chunks(total, block_n, slots)
        } else {
            let mut mark = match speed_mark.lock() {
                Ok(g) => g,
                Err(_) => return,
            };
            let now = Instant::now();
            let elapsed = now.duration_since(mark.1).as_secs_f64();
            let sample = elapsed >= 0.15;
            let out = chunk_snapshot(total, threads_n, slots, &mark.0, elapsed, sample);
            if sample {
                *mark = (slots.to_vec(), now);
            }
            out
        };
        let pct = ((done as f64 / total.max(1) as f64) * 100.0)
            .floor()
            .min(99.0) as f32;
        let (proxy_now, cdn_now) = live_egress(&proxy_tag, cdn_seeded);
        // 走优选时把「此刻钉着的节点」报上去：池子里没有节点（还在测速 / 全死了）
        // 就先空着，界面按 cdn 这个标记写「IP 优选」，不会退回「直连」。
        // 本地池子是开跑时抓的，中途才切到优选的话它是空的，得回头看一眼全局池。
        let node_now = if cdn_now {
            node_in_use(pool_tag.as_deref(), cdn_tag.as_ref())
        } else {
            None
        };
        phase(
            "downloading",
            Some(pct),
            &format!("下载中 {} / {}", human_bytes(done), human_bytes(total)),
            &ProgressSnapshot {
                threads: threads_n,
                chunks,
                bytes_done: done,
                bytes_total: total,
                proxy: proxy_now,
                cdn_ip: node_now,
                cdn: cdn_now,
            },
        );
    });

    let result = if threads > 1 {
        fetch_parallel(
            settings,
            &remote,
            &part,
            threads,
            &ticker,
            cancel,
            pause,
            &usable_resume,
            pool.clone(),
        )
    } else {
        fetch_stream(
            &agent,
            &remote,
            &part,
            &ticker,
            cancel,
            pause,
            usable_resume.first().copied().unwrap_or(0),
            proxy_url.as_deref(),
            pool.as_deref(),
        )
    };
    let state = match result {
        Ok(state) => state,
        Err(err) => {
            // 取消 / 失败：半成品一律清掉，别在库里留个坏文件
            let _ = std::fs::remove_file(&part);
            return Err(err);
        }
    };

    if let FetchState::Paused(offsets) = state {
        // 暂停：文件原样留着，等「开始」时按 offsets 接着下
        return Ok(DownloadOutcome::Paused { offsets, part });
    }

    // 工坊接口给的 `filename` 不一定和直链内容一致（有些物品写 `.vpk`，
    // 实际 CDN 下发的是 `.zip` 工具包/整合包）。以文件头魔数为准决定最终落盘扩展名，
    // 这样压缩包不会被当成坏 VPK 删掉，而是按真实格式入库、以受限形态展示。
    let detected = crate::archive::sniff(&part);
    let final_ext = detected
        .map(|kind| kind.ext().to_string())
        .unwrap_or_else(|| ext.clone());
    let dest = work_dir.join(format!("{id}.{final_ext}"));
    verify_download(&part, remote.size, final_ext == "vpk", id)?;

    // 字节已全部落盘（长度 / 魔数也过了），但进校验前强制补一拍满进度。
    //
    // 为什么需要：`tick()` 有 180ms 节流、百分比又夹在 99%，最后一块常常在
    // 下一次 tick 到来之前就读到 EOF 了，那一拍再也推不出去。紧接着进校验时，
    // 校验阶段上报不带字节数（见 downloads.rs 里 `numbers = None`），这个缺口
    // 就一直留在任务记录里——界面上正是「还差 2MB 就开始校验了」。
    //
    // 出口必须带本轮实况：`apply_egress()` 只认 downloading 阶段，这里若带空值
    // 会把刚钉好的节点 / 代理清掉，卡片又闪回「直连」。
    if remote.size > 0 {
        let (proxy_now, cdn_now) = live_egress(&proxy_url, cdn_ip.is_some());
        let node_now = if cdn_now {
            node_in_use(pool.as_deref(), cdn_ip.as_ref())
        } else {
            None
        };
        report(
            "downloading",
            Some(100.0),
            &format!(
                "下载中 {} / {}",
                human_bytes(remote.size),
                human_bytes(remote.size)
            ),
            &ProgressSnapshot {
                threads,
                chunks: chunk_ranges(remote.size, threads)
                    .into_iter()
                    .map(|mut c| {
                        c.done = c.len();
                        c.status = "done".to_string();
                        c
                    })
                    .collect(),
                bytes_done: remote.size,
                bytes_total: remote.size,
                proxy: proxy_now,
                cdn_ip: node_now,
                cdn: cdn_now,
            },
        );
    }

    // 长度和魔数都过了不代表内容对：sha1 跟直链里那串指纹比一遍（取不到才退回 CRC）
    let mut verified = false;
    let mut sha1_by_file: HashMap<String, String> = HashMap::new();
    let expected = url_sha1(&url);
    if final_ext == "vpk" {
        match verify_with_progress(
            report,
            &part,
            id,
            settings.verify_downloads,
            expected.as_deref(),
        ) {
            Ok(sha1) => {
                if let Some(hash) = sha1 {
                    sha1_by_file.insert(format!("{rel_prefix}{id}.{final_ext}"), hash);
                }
            }
            Err(err) => {
                let _ = std::fs::remove_file(&part);
                return Err(err);
            }
        }
        verified = true;
    } else if settings.verify_downloads {
        // 压缩包没有 VPK 目录树/CRC 可校，有直链指纹时仍逐字节比一次 sha1
        if let Some(want) = expected.as_deref() {
            report("verifying", None, "校验指纹…", &ProgressSnapshot::default());
            let got = crate::l4d2::addons::file_sha1(&part)?;
            if !got.eq_ignore_ascii_case(want) {
                let _ = std::fs::remove_file(&part);
                return Err(AppError::other(format!(
                    "物品 {id} 压缩包内容与直链指纹不一致，已删除，请重试下载。"
                )));
            }
            sha1_by_file.insert(format!("{rel_prefix}{id}.{final_ext}"), got);
        }
        verified = true;
    }
    // Windows 上 rename 不覆盖已存在的目标，先删
    if dest.exists() {
        let _ = std::fs::remove_file(&dest);
    }
    std::fs::rename(&part, &dest)?;
    // 压缩包照样落盘，但要直说清楚：仅存档展示、不能推送，且警惕里面的可执行文件
    let done_msg = match detected {
        Some(kind) => format!(
            "已完成（{} 压缩包，仅存档展示；不要随意运行压缩包中的可执行文件）",
            kind.label()
        ),
        None => "已完成".to_string(),
    };
    report("done", Some(100.0), &done_msg, &ProgressSnapshot::default());

    Ok(DownloadOutcome::Done(DownloadReport {
        id: id.to_string(),
        source: "cdn".to_string(),
        threads,
        library_id,
        library_path: target_dir.to_string_lossy().to_string(),
        files: vec![format!("{rel_prefix}{id}.{final_ext}")],
        elapsed_ms: started.elapsed().as_millis() as u64,
        sha1: sha1_by_file,
        verified,
    }))
}

/// 封面文件认的扩展名。`save_cover` 按魔数写出来的可能是任意一种，读的时候得全认。
pub const COVER_EXTS: [&str; 5] = ["jpg", "jpeg", "png", "gif", "webp"];

/// 早期版本固定的封面名（那时还没有按 MOD id 命名的规矩）。
const LEGACY_COVERS: [&str; 4] = [
    "addonimage.jpg",
    "addonimage.jpeg",
    "addonimage.png",
    "addonimage.gif",
];

/// 图片二进制 → 扩展名。
///
/// Steam 的预览图地址带着 `?imw=...` 之类的查询串，看 URL 猜不出格式；同一件物品
/// 的图可能是 jpg，也可能是 png，动图甚至会是 gif，所以只能看开头的魔数。
/// 认不出来返回 `None`——宁可这张不存，也别把一个看不懂的文件硬当图片写下去。
pub fn image_ext(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) {
        Some("png")
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some("gif")
    } else if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some("webp")
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("jpg")
    } else {
        None
    }
}

/// 目录里已有的封面：`<stem>.*` 优先，其次历史命名 `addonimage.*`。
///
/// 两种都认是因为老库里的封面全叫 `addonimage.*`，改名会牵动 meta.json 里记的名字；
/// 认出来直接复用，等价于一次迁移，还省一次跨境请求。
/// 只给测试用的「老口径」封装：`<stem>.*` 优先，其次 `addonimage.*`。
#[cfg(test)]
pub fn existing_cover(dir: &Path, stem: &str) -> Option<String> {
    existing_cover_with(dir, stem, true)
}

/// `allow_legacy=false` 时只认 `<stem>.<ext>`（工坊原图），不认 `addonimage.*`。
///
/// 详情面板补封面走这条：那个 MOD 明明是从工坊下的，却顶着一张早年从 vpk 里
/// 抠出来的图，画质和构图都跟工坊页面不一样——宁可多下一次，也要换成原图。
pub fn existing_cover_with(dir: &Path, stem: &str, allow_legacy: bool) -> Option<String> {
    let mut candidates: Vec<String> = COVER_EXTS
        .iter()
        .map(|ext| format!("{stem}.{ext}"))
        .collect();
    if allow_legacy && !stem.eq_ignore_ascii_case("addonimage") {
        candidates.extend(LEGACY_COVERS.iter().map(|name| name.to_string()));
    }
    candidates.into_iter().find(|name| {
        std::fs::metadata(dir.join(name))
            .map(|meta| meta.len() > 0)
            .unwrap_or(false)
    })
}

/// 新封面落盘后清掉早年那张 `addonimage.*`。
///
/// 那张是从 vpk 里抠出来的包内图，工坊 MOD 早就不认它了；但老版本的补图逻辑把它
/// 写在了 MOD 目录里，于是同一个文件夹会并排放着 `1086464333.jpg` 和
/// `addonimage.jpg` 两张一模一样的图——看着像「有两份封面」，实际只有前一张在用。
/// 只在已经写成功新封面之后调，删掉的必然是可再生的副本。
fn drop_legacy_cover(dir: &Path, stem: &str) {
    if stem.eq_ignore_ascii_case("addonimage") {
        return;
    }
    for name in LEGACY_COVERS {
        let old = dir.join(name);
        if old.is_file() {
            let _ = std::fs::remove_file(old);
        }
    }
}

/// 封面文件名只用 id 那串数字/字母，别让奇怪的值带出路径。
fn safe_stem(stem: &str) -> String {
    let stem: String = stem
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
        .collect();
    if stem.is_empty() {
        "addonimage".to_string()
    } else {
        stem
    }
}

/// 抓一张封面图，返回 `(字节, 扩展名)`。
///
/// 连不上、非 200、读失败、认不出格式都返回 `None`：封面不在关键路径上，
/// 失败了让调用方保留本地那张就好，不值得往上报错。
fn fetch_image(url: &str, settings: &Settings) -> Option<(Vec<u8>, &'static str)> {
    use std::io::Read;

    if url.trim().is_empty() {
        return None;
    }
    let proxy = download_proxy(settings);
    let agent = match download_agent(proxy.as_deref()) {
        Ok(agent) => agent,
        Err(e) => {
            crate::logs::warn("download", format!("封面下载器建不起来：{e}"));
            return None;
        }
    };
    crate::logs::net("download", format!("→ GET {url}（封面）"));
    // 封面是几十 KB 的小图，10 秒还没下来基本就是线路不通了。
    // 这里不能用下载 vpk 那种二十多秒的超时：校验是交互动作，卡在封面上等不起
    let resp = match agent
        .get(url)
        .config()
        .timeout_global(Some(Duration::from_secs(10)))
        .build()
        .call()
    {
        Ok(r) => r,
        Err(e) => {
            crate::logs::warn("download", format!("封面下载失败：{e}"));
            return None;
        }
    };
    if crate::netstat::status_code(&resp) != 200 {
        crate::logs::warn(
            "download",
            format!("封面返回 {}", crate::netstat::status_code(&resp)),
        );
        return None;
    }
    let mut bytes = Vec::new();
    if let Err(e) = resp.into_body().into_reader().read_to_end(&mut bytes) {
        crate::logs::warn("download", format!("封面读取失败：{e}"));
        return None;
    }
    if bytes.is_empty() {
        return None;
    }
    // 扩展名按图片二进制定：Steam 的预览图地址带 `?imw=...` 查询串，光看 URL 猜不出来
    match image_ext(&bytes) {
        Some(ext) => Some((bytes, ext)),
        None => {
            crate::logs::warn(
                "download",
                format!("封面不是认得出的图片，跳过（{} 字节）", bytes.len()),
            );
            None
        }
    }
}

/// 把工坊封面图存进 MOD 目录，文件名用 `<stem>.<由二进制判断的扩展名>`。
///
/// 很多老 MOD 的 vpk 只打包了 `addoninfo.txt`，封面只存在于工坊页面上，所以库里
/// 一直是字母占位。存一份到 MOD 旁边既有图，断网也能看。
/// `stem` 传 MOD 的工坊 id：Steam 自己下的工坊物品就是 `<id>.jpg`，命名对齐就不会
/// 在同一个目录里出现两份图。
/// 已存在就不再下载——重复下载只会浪费一次跨境请求。
pub fn save_cover(
    settings: &Settings,
    url: &str,
    dir: &Path,
    stem: &str,
    allow_legacy: bool,
) -> AppResult<Option<String>> {
    let stem = safe_stem(stem);

    // 已有封面就别重复下载（工坊 MOD 传 `allow_legacy=false`：旧 addonimage 不算数）
    if let Some(name) = existing_cover_with(dir, &stem, allow_legacy) {
        // 手里已经有正经那张了，早年那张 `addonimage.*` 就是纯冗余，顺手清掉
        drop_legacy_cover(dir, &stem);
        return Ok(Some(name));
    }
    let Some((bytes, ext)) = fetch_image(url, settings) else {
        return Ok(None);
    };
    let name = format!("{stem}.{ext}");
    let path = dir.join(&name);
    std::fs::write(&path, &bytes)
        .map_err(|e| AppError::other(format!("写封面失败（{}）：{e}", path.display())))?;
    // 顺手清掉早年的 `addonimage.*`，别让目录里并排放两张同图
    drop_legacy_cover(dir, &stem);
    crate::logs::info(
        "download",
        format!("封面已保存：{name}（{} KB）", bytes.len() / 1024),
    );
    Ok(Some(name))
}

/// 「校验」时封面同步的四种结论。
#[derive(Debug, Clone)]
pub enum CoverSync {
    /// 本地那张就是工坊现在这张（文件名）
    Kept(String),
    /// 字节不一样，已重下覆盖（文件名）
    Updated(String),
    /// 本地没有、这次也没下到
    Missing,
    /// 没有可用的预览图地址，什么都没做
    Unavailable,
}

/// 比对工坊封面和本地那张，**不一样才重下覆盖**（校验第 3 步）。
///
/// 和 [`save_cover`] 的分工：那个是「本地没有就补一张」，只在文件缺失时联网；
/// 这里每次都要确认本地那张是不是工坊现在这张——作者换了封面、或者本地那张还是
/// 早年的 `addonimage.*`，光看「文件在不在」是看不出来的。
///
/// 省请求的办法是比**地址**：预览图 URL 里带着图在 CDN 上的内容哈希，地址没变就
/// 说明图没变（`known_url` 传上次记下的那个）。地址变了才真去下一遍比字节——
/// 这一趟是跨境请求，慢起来十几秒，不能每次校验都走。
///
/// 工坊 MOD 只认 `<id>.<ext>`：`addonimage.*` 是早年从 vpk 里抠出来的图，
/// 拿它当「本地已有」会让每张封面都停在老版本上。
pub fn sync_cover(
    settings: &Settings,
    url: &str,
    known_url: Option<&str>,
    dir: &Path,
    stem: &str,
) -> CoverSync {
    let stem = safe_stem(stem);
    let local = existing_cover_with(dir, &stem, false);
    // 本地已经有 `<id>.<ext>` 了：早年的 `addonimage.*` 留着只会让人以为有两个封面
    if local.is_some() {
        drop_legacy_cover(dir, &stem);
    }
    // 没有预览图地址：什么都不做，本地有就用本地那张
    if url.trim().is_empty() {
        return match local {
            Some(name) => CoverSync::Kept(name),
            None => CoverSync::Unavailable,
        };
    }
    // 地址没变且本地有图：就是同一张，连请求都不用发
    if known_url.map(|k| k.trim() == url.trim()).unwrap_or(false) {
        if let Some(name) = local.clone() {
            return CoverSync::Kept(name);
        }
    }
    let Some((bytes, ext)) = fetch_image(url, settings) else {
        return match local {
            Some(name) => CoverSync::Kept(name),
            None => CoverSync::Missing,
        };
    };
    // 同扩展名且字节完全一样：什么都不用做（本地读不出来也算不一样，重写一次更稳）
    if let Some(name) = &local {
        if name.eq_ignore_ascii_case(&format!("{stem}.{ext}"))
            && std::fs::read(dir.join(name))
                .map(|old| old == bytes)
                .unwrap_or(false)
        {
            return CoverSync::Kept(name.clone());
        }
    }

    let name = format!("{stem}.{ext}");
    if let Err(err) = std::fs::write(dir.join(&name), &bytes) {
        crate::logs::warn("download", format!("写封面失败（{name}）：{err}"));
        return match local {
            Some(name) => CoverSync::Kept(name),
            None => CoverSync::Missing,
        };
    }
    // 换了格式（jpg → png）时同名其它扩展的旧图要删掉：`cover_candidates` 按扩展名
    // 固定顺序找文件，老那张要是排在前面，界面还是显示旧封面。只动 `<stem>.<ext>` 这一族
    for other in COVER_EXTS {
        if other != ext {
            let old = dir.join(format!("{stem}.{other}"));
            if old.is_file() {
                let _ = std::fs::remove_file(old);
            }
        }
    }
    drop_legacy_cover(dir, &stem);
    crate::logs::info(
        "download",
        format!("封面已更新：{name}（{} KB）", bytes.len() / 1024),
    );
    CoverSync::Updated(name)
}

/// 把源目录里的 vpk 复制进库。单个文件时统一命名成 `<id>.vpk`，便于识别来源。
fn copy_vpks(src: &Path, target: &Path, id: &str) -> AppResult<Vec<String>> {
    let mut vpks: Vec<PathBuf> = Vec::new();
    collect_vpks(src, &mut vpks, 0);

    let mut copied = Vec::new();
    let single = vpks.len() == 1;
    for path in vpks {
        let name = if single {
            format!("{id}.vpk")
        } else {
            path.file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("mod.vpk")
                .to_string()
        };
        let dest = target.join(&name);
        std::fs::copy(&path, &dest)
            .map_err(|e| AppError::other(format!("复制 {} 失败: {e}", path.to_string_lossy())))?;
        copied.push(name);
    }
    Ok(copied)
}

fn collect_vpks(dir: &Path, out: &mut Vec<PathBuf>, depth: usize) {
    if depth > 3 {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_vpks(&path, out, depth + 1);
        } else if path
            .extension()
            .and_then(|s| s.to_str())
            .map(|e| e.eq_ignore_ascii_case("vpk"))
            .unwrap_or(false)
        {
            out.push(path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader};
    use std::net::TcpListener;

    #[test]
    fn live_egress_reports_switch_to_optimized_mid_download() {
        // 复现「已经切到 IP 优选、卡片还写直连」：这份文件开跑时是直连（seeded = false），
        // 中途用户把出口拨到优选，快照必须跟着说「优选」——早先这里与 seeded 做了与运算，
        // 于是整轮都报 false，界面只能写「直连」。
        let mut settings = crate::settings::Settings {
            download_egress: crate::settings::DOWNLOAD_EGRESS_CDN.to_string(),
            ip_optimize: true,
            ..Default::default()
        };
        crate::egress::sync(&settings);
        assert_eq!(live_egress(&None, false), (None, true));

        // 反向同理：切回直连后不能还挂着优选
        settings.set_download_egress(crate::settings::DOWNLOAD_EGRESS_DIRECT);
        crate::egress::sync(&settings);
        assert_eq!(live_egress(&None, true), (None, false));
    }

    #[test]
    fn window_slice_never_splits_a_char() {
        // 复现 3829535289 的 panic：简介里全是中文时，定长窗口会正好落在汉字中间
        let html = format!("{}修", "x".repeat(3999));
        // at=0 时 0+4000 落在「修」的第一个字节之后 → 必须退回到 3999
        assert_eq!(window_from(&html, 0, 4000), "x".repeat(3999));
        // 窗口越过字符串末尾也不会越界
        assert_eq!(window_from(&html, 0, 99_999), html.as_str());
        // 正常边界不受影响
        assert_eq!(window_from("abcdef", 2, 3), "cde");
        // 直接切这个位置确实会 panic，留一句当证据
        assert!(!html.is_char_boundary(4000));
    }

    #[test]
    fn parse_creator_id_survives_chinese_page() {
        // 区块起点后面跟着中文，窗口末尾会踩进汉字
        let html = format!(
            "class=\"creatorsBlock\"><a href=\"https://steamcommunity.com/profiles/76561198048089766/\">作者</a>{}",
            "修".repeat(3000)
        );
        assert_eq!(
            parse_creator_id(&html).as_deref(),
            Some("76561198048089766")
        );
    }

    #[test]
    fn preview_image_from_page_html() {
        let html = r#"<img id="workshopItemPreviewImageMain" src="https://images.steamusercontent.com/ugc/123/abc.jpg?imw=637&#38;imh=358">"#;
        assert_eq!(
            parse_preview_image(html).as_deref(),
            Some("https://images.steamusercontent.com/ugc/123/abc.jpg")
        );
        // 老版把 id 挂在 div 上，背景图用 url('...')
        let old = r#"<div class="workshopItemPreviewImage" style="background-image: url('https://images.steamusercontent.com/ugc/456/def.jpg?imw=500')"></div>"#;
        assert_eq!(
            parse_preview_image(old).as_deref(),
            Some("https://images.steamusercontent.com/ugc/456/def.jpg")
        );
        assert_eq!(parse_preview_image("<html></html>"), None);
    }

    #[test]
    fn preview_image_window_never_splits_a_char() {
        // 复现合集 3321162501 的 panic：`at + 1200` 正好落在中文全角标点中间
        // （`end byte index 48732 is not a char boundary`），整个解析任务跟着挂。
        // 窗口里没有 src，本来该返回 None，但绝不能先 panic。
        let mut html = String::from("<img id=\"workshopItemPreviewImageMain\">");
        html.push('x'); // 1 字节，让后面每 3 字节一个边界的节奏错开 1200
        html.push_str(&"（".repeat(1000));
        let at = html
            .find("id=\"workshopItemPreviewImageMain\"")
            .expect("标记在页面上");
        // 前提：这个位置确实会切开一个全角括号，否则这条测试就没在测东西
        assert!(!html.is_char_boundary(at + 1200));
        assert_eq!(parse_preview_image(&html), None);
    }

    #[test]
    fn required_items_fallback_window_never_splits_a_char() {
        // item_end 的 600 字节兜底同样按字节切：没有 `</a>` / `</div>` 时
        // 正好会落在汉字中间。这里既不该 panic，也不该凭空造出一条依赖。
        let mut html = String::from("class=\"requiredItemsContainer\"<div class=\"requiredItem\">");
        html.push('x');
        html.push_str(&"（".repeat(400));
        assert!(parse_required_items(&html).is_empty());
    }

    #[test]
    fn link_kind_follows_url_path() {
        // workshop/ 是合集页，sharedfiles/ 是单个物品页
        assert_eq!(
            link_kind("https://steamcommunity.com/workshop/filedetails/?id=2927240371"),
            Some(LinkKind::Collection)
        );
        assert_eq!(
            link_kind("https://steamcommunity.com/sharedfiles/filedetails/?id=2927231410"),
            Some(LinkKind::Item)
        );
        // 大小写 / 带 searchtext / 尾随空格
        assert_eq!(
            link_kind("  HTTPS://SteamCommunity.com/Workshop/FileDetails/?id=1&searchtext=x  "),
            Some(LinkKind::Collection)
        );
        // 纯 id 和 steam:// 链接看不出类型，交给接口判断
        assert_eq!(link_kind("2927231410"), None);
        assert_eq!(link_kind("steam://url/CommunityFilePage/2927231410"), None);
    }

    #[test]
    fn image_filename_marks_collection() {
        // 合集在物品接口里返回的是封面图，靠这个兜底
        assert!(looks_like_image(Some("1675339332_new_preview.jpg")));
        assert!(looks_like_image(Some("COVER.PNG")));
        assert!(!looks_like_image(Some("addon.vpk")));
        assert!(!looks_like_image(None));
    }

    #[test]
    fn cover_ext_comes_from_bytes() {
        // Steam 预览图地址带 `?imw=...`，只能看魔数
        assert_eq!(
            image_ext(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]),
            Some("png")
        );
        assert_eq!(image_ext(b"GIF89a...."), Some("gif"));
        assert_eq!(image_ext(b"RIFF\0\0\0\0WEBPVP8 "), Some("webp"));
        assert_eq!(image_ext(&[0xFF, 0xD8, 0xFF, 0xE0]), Some("jpg"));
        // 认不出来就别写文件，免得把一段 HTML 错误页当图片存进库里
        assert_eq!(image_ext(b"<html>429 Too Many Requests</html>"), None);
    }

    #[test]
    fn existing_cover_prefers_id_then_legacy() {
        let dir = std::env::temp_dir().join(format!("sr_cover_{}", crate::libraries::now_millis()));
        std::fs::create_dir_all(&dir).unwrap();
        // 老的 `addonimage.jpg` 还算数
        std::fs::write(dir.join("addonimage.jpg"), b"\xFF\xD8\xFF\xD9").unwrap();
        assert_eq!(
            existing_cover(&dir, "1101344033").as_deref(),
            Some("addonimage.jpg")
        );
        // 有了 `<id>.png` 就优先用它
        std::fs::write(dir.join("1101344033.png"), b"\x89PNG\r\n\x1a\n").unwrap();
        assert_eq!(
            existing_cover(&dir, "1101344033").as_deref(),
            Some("1101344033.png")
        );
        // 0 字节的半成品不算。这一条必须另开目录：同一个目录里已经躺着
        // `addonimage.jpg`，兜底链会接着去找它，测不出「半成品被忽略」这件事。
        let empty_dir = dir.join("empty");
        std::fs::create_dir_all(&empty_dir).unwrap();
        std::fs::write(empty_dir.join("999.jpg"), b"").unwrap();
        assert_eq!(existing_cover(&empty_dir, "999"), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn collection_children_parsed_in_sortorder() {
        // 真实响应的片段（GetCollectionDetails）
        let json: serde_json::Value = serde_json::from_str(
            r#"{"response":{"result":1,"resultcount":1,"collectiondetails":[{"publishedfileid":"2927240371","result":1,"children":[
                {"publishedfileid":"2927231410","sortorder":1,"filetype":0},
                {"publishedfileid":"2927233120","sortorder":2,"filetype":0},
                {"publishedfileid":"2927234358","sortorder":3,"filetype":0},
                {"publishedfileid":"2927237718","sortorder":4,"filetype":0}]}]}}"#,
        )
        .unwrap();
        let children = parse_collection_children(&json).expect("这是合集");
        assert_eq!(
            children.items,
            vec!["2927231410", "2927233120", "2927234358", "2927237718"]
        );
        assert!(children.collections.is_empty());
    }

    #[test]
    fn collection_children_split_linked_collections() {
        // 真实响应的片段：121115793 的最后一个子项 filetype = 2，指向合集 122690674
        let json: serde_json::Value = serde_json::from_str(
            r#"{"response":{"result":1,"resultcount":1,"collectiondetails":[{"publishedfileid":"121115793","result":1,"children":[
                {"publishedfileid":"122444796","sortorder":11,"filetype":0},
                {"publishedfileid":"122451125","sortorder":15,"filetype":0},
                {"publishedfileid":"122690674","sortorder":18,"filetype":2},
                {"publishedfileid":"122453134","sortorder":19,"filetype":0}]}]}}"#,
        )
        .unwrap();
        let children = parse_collection_children(&json).expect("这是合集");
        // 链接的合集不能混进物品清单：否则会被当成一个 600 KB 的 jpg 去下
        assert_eq!(children.items, vec!["122444796", "122451125", "122453134"]);
        assert_eq!(children.collections, vec!["122690674"]);
    }

    #[test]
    fn single_item_is_not_collection() {
        // 普通物品：result = 9，没有 children
        let json: serde_json::Value = serde_json::from_str(
            r#"{"response":{"result":1,"resultcount":0,"collectiondetails":[{"publishedfileid":"2927231410","result":9}]}}"#,
        )
        .unwrap();
        assert!(parse_collection_children(&json).is_none());
    }

    #[test]
    fn collection_without_children_is_empty_not_none() {
        // 空合集（作者清空了）：仍然是合集，只是没有子项，不能被当成普通物品去下封面
        let json: serde_json::Value = serde_json::from_str(
            r#"{"response":{"result":1,"resultcount":1,"collectiondetails":[{"publishedfileid":"1","result":1,"children":[]}]}}"#,
        )
        .unwrap();
        assert_eq!(
            parse_collection_children(&json),
            Some(CollectionChildren::default())
        );
    }

    #[test]
    fn chunk_ranges_cover_every_byte_once() {
        for (total, threads) in [(100, 4u32), (101, 4), (9_000_001, 7), (10, 1), (5, 16)] {
            let ranges = chunk_ranges(total, threads);
            assert!(!ranges.is_empty());
            assert!(ranges.len() <= threads.max(1) as usize);
            // 区间连续、不重叠、不越界，段宽之和正好等于文件总长
            let mut cursor = 0u64;
            for seg in &ranges {
                assert_eq!(seg.start, cursor, "第 {} 段必须紧接上一段", seg.index);
                assert!(seg.end < total || total == 0);
                assert_eq!(seg.status, "waiting");
                cursor = seg.end + 1;
            }
            assert_eq!(cursor, total, "{total} 字节 / {threads} 线程应被完整覆盖");
            assert_eq!(ranges.iter().map(|s| s.len()).sum::<u64>(), total);
        }
    }

    #[test]
    fn chunk_snapshot_reflects_per_thread_state_and_speed() {
        let total = 1000u64;
        // 4 段各 250 字节：T1 跑完、T2 重连归零、T3 还没开始、T4 正在跑
        let chunks = chunk_snapshot(total, 4, &[250, 130, 0, 90], &[200, 140, 0, 0], 0.5, true);
        assert_eq!(chunks.len(), 4);
        assert_eq!(chunks[0].status, "done");
        assert_eq!(chunks[0].speed, 100, "(250-200)/0.5");
        assert_eq!(chunks[1].status, "retrying");
        assert_eq!(chunks[1].speed, 0, "归零重连不该算出负速度");
        assert_eq!(chunks[2].status, "waiting");
        assert_eq!(chunks[3].status, "running");
        assert_eq!(chunks[3].speed, 180, "(90-0)/0.5");

        let ranges = chunk_ranges(total, 4);
        for (a, b) in chunks.iter().zip(ranges.iter()) {
            assert_eq!(
                (a.start, a.end),
                (b.start, b.end),
                "段边界要和实际 Range 一致"
            );
        }
        // 采样间隔不够时只推状态、不算速度
        let quiet = chunk_snapshot(total, 4, &[250, 130, 0, 90], &[0, 0, 0, 0], 0.01, false);
        assert!(quiet.iter().all(|c| c.speed == 0));
        assert_eq!(quiet[3].status, "running");
    }

    /// 造一份「像 VPK 的」数据：4 字节魔数 + 可逐字节比对的内容。
    fn synthetic_vpk(len: usize) -> Vec<u8> {
        let mut data: Vec<u8> = (0..len).map(|i| (i * 31 % 251) as u8).collect();
        data[0..4].copy_from_slice(&[0x34, 0x12, 0xAA, 0x55]);
        data
    }

    /// 最小可用的 Range 服务器，只为在没网的时候验证分块下载。
    ///
    /// 真正的 Steam CDN 在部分网络下连不上，下载逻辑又恰恰是最需要测的部分，
    /// 所以在本地起一个只认 `Range: bytes=a-b` 的 HTTP 服务，把这段逻辑跑真。
    fn serve(data: Vec<u8>) -> String {
        serve_cfg(data, None, Arc::new(AtomicU64::new(0)))
    }

    /// 同 `serve`，但可以指定「从某偏移开始的请求故意变慢」，并统计请求条数。
    /// 用来验证慢段会不会被空闲线程抢着下（抢了就会多出几条 Range 请求）。
    fn serve_cfg(data: Vec<u8>, slow_from: Option<u64>, hits: Arc<AtomicU64>) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").expect("绑定本地端口");
        let addr = listener.local_addr().expect("取本地地址");
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { continue };
                let data = data.clone();
                let hits = Arc::clone(&hits);
                std::thread::spawn(move || {
                    let _ = stream.set_nodelay(true);
                    hits.fetch_add(1, Ordering::Relaxed);
                    let mut reader = BufReader::new(stream.try_clone().expect("clone stream"));
                    let mut line = String::new();
                    let mut range: Option<(u64, u64)> = None;
                    while reader.read_line(&mut line).unwrap_or(0) > 0 {
                        let trimmed = line.trim_end().to_string();
                        line.clear();
                        if trimmed.is_empty() {
                            break;
                        }
                        let lower = trimmed.to_ascii_lowercase();
                        if let Some(rest) = lower.strip_prefix("range: bytes=") {
                            let mut parts = rest.split('-');
                            let start = parts.next().and_then(|v| v.trim().parse().ok());
                            let end = parts.next().and_then(|v| v.trim().parse().ok());
                            if let (Some(start), Some(end)) = (start, end) {
                                range = Some((start, end));
                            }
                        }
                    }

                    let total = data.len() as u64;
                    let (status, slice) = match range {
                        Some((start, end)) if start < total => {
                            let end = end.min(total - 1);
                            ("206 Partial Content", &data[start as usize..=end as usize])
                        }
                        _ => ("200 OK", &data[..]),
                    };
                    let mut head = format!(
                        "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n",
                        slice.len()
                    );
                    if let Some((start, end)) = range {
                        let end = end.min(total - 1);
                        head.push_str(&format!("Content-Range: bytes {start}-{end}/{total}\r\n"));
                    }
                    head.push_str("\r\n");
                    let _ = stream.write_all(head.as_bytes());
                    let slow = slow_from
                        .map(|from| range.map(|(s, _)| s >= from).unwrap_or(false))
                        .unwrap_or(false);
                    if slow {
                        // 一小块一小块地吐，模拟「这条连接被限速」
                        for piece in slice.chunks(32 * 1024) {
                            if stream.write_all(piece).is_err() {
                                return;
                            }
                            let _ = stream.flush();
                            std::thread::sleep(std::time::Duration::from_millis(8));
                        }
                        return;
                    }
                    let _ = stream.write_all(slice);
                    let _ = stream.flush();
                });
            }
        });
        format!("http://{addr}/ugc/test/")
    }

    fn temp_path(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("saferoom-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("建临时目录");
        dir.join(name)
    }

    /// 钉 IP 的 agent 必须真的连到那个 IP，而不是走系统 DNS。
    ///
    /// 这是「CDN 优选」的地基：`Agent::with_parts` 的 resolver 一旦没生效，
    /// 换节点、标坏、重试全是在演戏——请求还是走 DNS，`IpPool` 等于摆设。
    /// 用 `.invalid` 这个保留下缀当 host：DNS 一定解析不出来，能通就只能是钉定起了作用。
    #[test]
    fn pinned_agent_connects_to_the_pinned_ip() {
        let url = serve(b"pinned-ok".to_vec());
        // url = http://127.0.0.1:PORT/ugc/test/
        let rest = url.trim_start_matches("http://");
        let (addr, path) = rest.split_once('/').expect("url 里应该有路径");
        let port = addr.rsplit(':').next().expect("url 里应该有端口");

        let host = "pinned.invalid";
        let request = format!("http://{host}:{port}/{path}");
        let target = crate::cdn_ip::CdnTarget {
            host: host.to_string(),
            ip: "127.0.0.1".parse().unwrap(),
        };
        let agent = download_agent_at(None, Some(&target)).expect("建 agent");
        let resp = agent
            .get(&request)
            .call()
            .map_err(|e| format!("钉定没生效，请求打不到 127.0.0.1：{e}"))
            .expect("钉定生效时应该连上本地服务");
        let mut reader = resp.into_body().into_reader();
        let mut body = String::new();
        std::io::Read::read_to_string(&mut reader, &mut body).expect("读响应");
        assert_eq!(body, "pinned-ok");
    }

    #[test]
    fn downloads_parallel_chunks_byte_for_byte() {
        let data = synthetic_vpk(1024 * 1024 + 777);
        let total = data.len() as u64;
        let url = serve(data.clone());
        let dest = temp_path("parallel.vpk");

        // 这条测的是「按线程均分、每线程一格」的老路径，queue 下块数由文件大小决定，
        // 快照里的槽位数不一定是线程数，所以这里必须显式指定 segmented。
        let settings = Settings {
            download_strategy: "segmented".to_string(),
            ..Default::default()
        };
        let agent = download_agent(None).expect("建 agent");
        let remote = probe_remote(&agent, &url).expect("探测直链");
        assert!(remote.ranges, "本地服务应该回 206");
        assert_eq!(remote.size, total, "Content-Range 里的总长要对");

        let peak = Arc::new(AtomicU64::new(0));
        let calls = Arc::new(AtomicU64::new(0));
        let bad_slots = Arc::new(AtomicU64::new(0));
        let peak_ref = Arc::clone(&peak);
        let calls_ref = Arc::clone(&calls);
        let bad_slots_ref = Arc::clone(&bad_slots);
        let report: Reporter = Arc::new(move |done, _, slots| {
            calls_ref.fetch_add(1, Ordering::Relaxed);
            peak_ref.fetch_max(done, Ordering::Relaxed);
            // 分段进度条依赖：快照必须正好每个线程一格，且求和等于上报的总量
            if slots.len() != 4 || slots.iter().sum::<u64>() != done {
                bad_slots_ref.fetch_add(1, Ordering::Relaxed);
            }
        });

        let cancel = Arc::new(AtomicBool::new(false));
        let state = fetch_parallel(
            &settings,
            &remote,
            &dest,
            4,
            &report,
            &cancel,
            None,
            &[],
            None,
        )
        .expect("四线程下载");
        assert!(matches!(state, FetchState::Complete));
        let got = std::fs::read(&dest).expect("读回下载结果");
        assert_eq!(got.len() as u64, total);
        assert!(got == data, "四段拼接后应与原文件逐字节一致");
        assert!(calls.load(Ordering::Relaxed) > 0, "至少上报过一次进度");
        assert!(peak.load(Ordering::Relaxed) <= total, "进度不能超过总长");
        assert_eq!(
            bad_slots.load(Ordering::Relaxed),
            0,
            "每次快照都应是 4 个线程槽且求和等于总量"
        );
        verify_download(&dest, total, true, "123").expect("体积与魔数校验");
        let _ = std::fs::remove_file(&dest);
    }

    /// 队列策略：文件切成小块排队，谁空谁取下一块。
    #[test]
    fn queue_strategy_downloads_byte_for_byte() {
        // 块大小下限 4 MB，所以文件要够大才切得出多于线程数的块
        let data = synthetic_vpk(20 * 1024 * 1024 + 333);
        let total = data.len() as u64;
        let hits = Arc::new(AtomicU64::new(0));
        // 最后四分之一的第一条连接被限速：均分策略下这条会拖住整轮
        let url = serve_cfg(data.clone(), Some(total * 3 / 4), Arc::clone(&hits));
        let dest = temp_path("queue.vpk");
        let _ = std::fs::remove_file(&dest);

        // Settings::default() 就是 queue；块大小显式给 4 MB——20 MB 要切出 5 块以上，
        // 才能验证「空闲线程会抢下一块」（默认 8 MB 只切得出 3 块，凑不出五条请求）
        let settings = Settings {
            download_block_mb: 4,
            ..Default::default()
        };
        let agent = download_agent(None).expect("建 agent");
        let remote = probe_remote(&agent, &url).expect("探测直链");
        let cancel: CancelFlag = Arc::new(AtomicBool::new(false));
        let report: Reporter = Arc::new(|_, _, _| {});
        let state = fetch_parallel(
            &settings,
            &remote,
            &dest,
            4,
            &report,
            &cancel,
            None,
            &[],
            None,
        )
        .expect("队列下载");
        assert!(matches!(state, FetchState::Complete));
        assert!(
            std::fs::read(&dest).expect("读回") == data,
            "块队列拼出来要逐字节一致"
        );
        assert!(
            hits.load(Ordering::Relaxed) > 4,
            "五块以上应产生多于四条线程的请求（实际 {} 条）",
            hits.load(Ordering::Relaxed)
        );
        let _ = std::fs::remove_file(&dest);
    }

    /// 均分策略：开始时就一人一段，续传偏移一段一个。
    #[test]
    fn segmented_strategy_downloads_byte_for_byte() {
        let data = synthetic_vpk(1024 * 1024 + 7);
        let url = serve(data.clone());
        let dest = temp_path("segmented.vpk");
        let _ = std::fs::remove_file(&dest);

        let settings = Settings {
            download_strategy: "segmented".to_string(),
            ..Default::default()
        };
        let agent = download_agent(None).expect("建 agent");
        let remote = probe_remote(&agent, &url).expect("探测直链");
        let cancel: CancelFlag = Arc::new(AtomicBool::new(false));
        let report: Reporter = Arc::new(|_, _, _| {});
        // 续传偏移长度 = 线程数，说明确实是按段记的
        let resume = vec![1000u64, 0, 0, 0];
        let state = fetch_parallel(
            &settings, &remote, &dest, 4, &report, &cancel, None, &resume, None,
        )
        .expect("均分下载");
        assert!(matches!(state, FetchState::Complete));
        assert!(std::fs::read(&dest).expect("读回") == data);
        let _ = std::fs::remove_file(&dest);
    }

    #[test]
    fn fold_progress_maps_blocks_onto_thread_slots() {
        let total = 40_000_000u64;
        let threads = 4u32;
        let block = block_size(8);
        let blocks = total.div_ceil(block) as usize;
        let mut done = vec![0u64; blocks];
        done[0] = block;
        let folded = fold_progress(total, threads, block, &done);
        assert_eq!(folded.len(), 4);
        assert!(folded[0] > 0, "第一块应落在第一段");
        assert_eq!(
            folded[1..].iter().sum::<u64>(),
            0,
            "其它段不该被算进第一块的进度"
        );
        // 长度正好等于线程数（均分策略）时按序号直接对齐
        assert_eq!(
            fold_progress(1000, 4, block, &[250, 100, 0, 0]),
            vec![250, 100, 0, 0]
        );
    }

    /// 暂停 → 恢复：半成品文件要留着，续传后必须逐字节等于原文件（不是重新下一遍）。
    ///
    /// 这里显式走均分策略：1 MB 的文件按队列策略只会切出一块，暂停时机不好控。
    #[test]
    fn pause_then_resume_continues_from_offset() {
        let data = synthetic_vpk(1024 * 1024);
        let total = data.len() as u64;
        let url = serve(data.clone());
        let dest = temp_path("resume.vpk");
        let _ = std::fs::remove_file(&dest);

        let settings = Settings {
            download_strategy: "segmented".to_string(),
            ..Default::default()
        };
        let agent = download_agent(None).expect("建 agent");
        let remote = probe_remote(&agent, &url).expect("探测直链");

        // 下到 1/4 就按暂停
        let pause: PauseFlag = Arc::new(AtomicBool::new(false));
        let cancel: CancelFlag = Arc::new(AtomicBool::new(false));
        let pause_trigger = Arc::clone(&pause);
        let report: Reporter = Arc::new(move |done, _, _| {
            if done > total / 4 {
                pause_trigger.store(true, Ordering::Relaxed);
            }
        });

        let state = fetch_parallel(
            &settings,
            &remote,
            &dest,
            4,
            &report,
            &cancel,
            Some(&pause),
            &[],
            None,
        )
        .expect("第一轮");
        let FetchState::Paused(offsets) = state else {
            panic!("应该以暂停收场");
        };
        let saved: u64 = offsets.iter().sum();
        assert!(
            saved > 0 && saved < total,
            "暂停时应停在中间，实际 {saved}/{total}"
        );
        assert_eq!(
            std::fs::metadata(&dest).expect("半成品还在").len(),
            total,
            "半成品要按最终体积占好位，续传才能按偏移写"
        );

        // 续传：换个干净的暂停旗子，偏移沿用上一轮
        let pause2: PauseFlag = Arc::new(AtomicBool::new(false));
        let idle: Reporter = Arc::new(|_, _, _| {});
        let state = fetch_parallel(
            &settings,
            &remote,
            &dest,
            4,
            &idle,
            &cancel,
            Some(&pause2),
            &offsets,
            None,
        )
        .expect("续传");
        assert!(matches!(state, FetchState::Complete));
        let got = std::fs::read(&dest).expect("读回");
        assert_eq!(got.len() as u64, total);
        assert!(got == data, "续传拼接后仍要与原文件逐字节一致");
        let _ = std::fs::remove_file(&dest);
    }

    #[test]
    fn single_thread_download_matches() {
        let data = synthetic_vpk(64 * 1024);
        let total = data.len() as u64;
        let url = serve(data.clone());
        let dest = temp_path("stream.vpk");

        let agent = download_agent(None).expect("建 agent");
        let remote = probe_remote(&agent, &url).expect("探测直链");
        let report: Reporter = Arc::new(|_, _, _| {});
        let cancel = Arc::new(AtomicBool::new(false));
        let state = fetch_stream(
            &agent, &remote, &dest, &report, &cancel, None, 0, None, None,
        )
        .expect("单线程下载");
        assert!(matches!(state, FetchState::Complete));
        assert!(std::fs::read(&dest).expect("读回") == data);
        verify_download(&dest, total, true, "456").expect("体积与魔数校验");
        let _ = std::fs::remove_file(&dest);
    }

    /// 真实接口的坑：`file_size` 是**字符串**，时间是 **Unix 秒**。
    /// 两个都曾经原样透传到界面，一个显示 0 B，一个显示成 1970 年。
    #[test]
    fn maps_detail_fields_with_correct_units() {
        let detail = serde_json::json!({
            "result": 1,
            "title": "2019 (Anniversary Edition)",
            "description": "[b]Bold[/b] campaign",
            "creator": "76561198000000001",
            "preview_url": "https://images.steamusercontent.com/x.jpg",
            "file_size": "309250000",
            "time_created": 1363336260u64,
            "time_updated": 1588000000u64,
            "tags": [{ "tag": "Campaigns" }, { "tag": "Versus" }],
            "subscriptions": 123837,
            "favorited": "42",
            "views": 998211,
            "filename": "myl4d2addons/2019final.vpk",
            "hcontent_file": "1234567",
            "banned": 0
        });

        let item = item_from_detail("132381280", &detail, Some("DasMaddi".into()), None);
        assert_eq!(
            item.file_size, 309_250_000,
            "file_size 是字符串，也要能解析"
        );
        assert_eq!(item.time_created, 1_363_336_260_000, "秒要换算成毫秒");
        assert_eq!(item.time_updated, 1_588_000_000_000);
        assert_eq!(item.favorited, 42, "数字字段给字符串也要认");
        assert_eq!(item.tags, vec!["Campaigns", "Versus"]);
        assert_eq!(item.author_name.as_deref(), Some("DasMaddi"));
        assert!(!item.banned);
        assert_eq!(item.ugc_id.as_deref(), Some("1234567"));
        // BBCode 剥掉，只留纯文本
        assert!(item.description.contains("Bold campaign"));
        assert!(!item.description.contains("[b]"));
    }

    /// 简介里的链接：接口给 BBCode、网页给 `<a>` + `bb_link_host` 尾巴，
    /// 两边都要变成同一种分段，否则界面只能显示成「GameMaps版本[www.gamemaps.com]」。
    #[test]
    fn bbcode_description_becomes_clickable_segments() {
        let raw = "看这里 [url=https://www.gamemaps.com/details/29064]GameMaps version[/url]。\
                   [b]粗体[/b] 和 [url]https://example.com/a?b=1[/url]";
        let (text, segs) = prepare_description(raw);

        let link = segs
            .iter()
            .find(|s| s.url.as_deref() == Some("https://www.gamemaps.com/details/29064"))
            .expect("必须解析出 gamemaps 链接");
        assert_eq!(link.text, "GameMaps version");

        // `[url]地址[/url]` 这种没写文字的写法，链接文字就是地址本身
        assert!(
            segs.iter()
                .any(|s| s.url.as_deref() == Some("https://example.com/a?b=1")),
            "裸 [url] 也要认：{segs:?}"
        );
        // 纯文本里不能再有 BBCode 标签，也不能把地址丢掉
        assert!(!text.contains("[url"), "纯文本残留 BBCode：{text}");
        assert!(text.contains("GameMaps version"));

        // 非 http(s) 一律降级成文字，别把 `steam://` 之类塞进前端
        let (_, segs) = prepare_description("[url=steam://run/550]启动[/url]");
        assert!(
            segs.iter().all(|s| s.url.is_none()),
            "非 http(s) 不许当链接"
        );
        assert!(segs.iter().any(|s| s.text.contains("启动")));

        // 开头几个空行要掐掉，否则描述框顶部凭空多一段空白
        let (text, segs) = prepare_description("\n\n  第一行\n第二行  \n");
        assert_eq!(segs[0].text, "第一行\n第二行", "首尾空白没掐干净：{segs:?}");
        assert_eq!(text, "第一行\n第二行");
    }

    #[test]
    fn bare_urls_become_clickable_segments() {
        // 3705096470 那条就是整段只有裸地址，界面上一个字都点不动
        let raw = "Where to post: https://www.patreon.com/posts/free-multi-aim-155404151?utm_source=x\r\n\
                   例子：https://steamcommunity.com/sharedfiles/filedetails/?id=3704516730。\r\n\
                   看 https://example.com/a. 结尾的句号不算链接";
        let (text, segs) = prepare_description(raw);

        let urls: Vec<&str> = segs.iter().filter_map(|s| s.url.as_deref()).collect();
        assert_eq!(urls.len(), 3, "三条裸链接都要认出来：{segs:?}");
        assert!(
            urls.contains(&"https://www.patreon.com/posts/free-multi-aim-155404151?utm_source=x")
        );
        assert!(
            urls.contains(&"https://steamcommunity.com/sharedfiles/filedetails/?id=3704516730"),
            "中文句号不能并进链接：{segs:?}"
        );
        assert!(
            urls.contains(&"https://example.com/a"),
            "结尾英文句号不能并进链接：{segs:?}"
        );
        // 链接前后的文字一个字都不能丢（标点也要留在正文里）
        assert!(
            text.contains("看 https://example.com/a. 结尾的句号不算链接"),
            "{text}"
        );

        // 没写协议的（邮箱 / 裸域名）一律当文字
        let (_, segs) = prepare_description("联系 builder@example.com 或 www.example.com");
        assert!(
            segs.iter().all(|s| s.url.is_none()),
            "没有 http(s) 的不算链接：{segs:?}"
        );

        // 已经带 url 的分段（`[url]`）不能被二次切碎
        let (_, segs) =
            prepare_description("[url=https://example.com/x]看 https://example.com/x[/url]");
        assert_eq!(
            segs.iter().filter(|s| s.url.is_some()).count(),
            1,
            "{segs:?}"
        );
    }

    #[test]
    fn html_description_links_drop_host_hint() {
        let inner = "<a class=\"bb_link\" href=\"https://steamcommunity.com/linkfilter/?u=https%3A%2F%2Fwww.gamemaps.com%2Fdetails%2F29064\" target=\"_blank\" rel=\" noopener\" >GameMaps版本</a><span class=\"bb_link_host\">[www.gamemaps.com]</span>。 两个版本互相兼容。";
        let segs = html_description_segments(inner);
        let text = segments_text(&segs);

        assert_eq!(segs[0].text, "GameMaps版本");
        assert_eq!(
            segs[0].url.as_deref(),
            Some("https://www.gamemaps.com/details/29064"),
            "linkfilter 的百分号编码要解开"
        );
        assert!(
            !text.contains("[www.gamemaps.com]"),
            "域名提示是 Steam 加的，不该留在正文里：{text}"
        );
        assert!(
            text.contains("两个版本互相兼容"),
            "链接后面的正文不能丢：{text}"
        );
        // 链接文字和后面的标点之间不能多塞空格
        assert!(text.starts_with("GameMaps版本。"), "拼接错位：{text}");

        // 链接前面的 `<br>` 不能被 eat 掉，否则正文会和链接粘成一行
        let segs =
            html_description_segments("上一行<br><br><a href=\"https://x.test/a\">下一行</a>");
        assert!(segs[0].text.ends_with('\n'), "换行丢了：{segs:?}");
        assert_eq!(segs[1].url.as_deref(), Some("https://x.test/a"));
    }

    #[test]
    fn percent_decode_keeps_broken_sequences() {
        assert_eq!(percent_decode("%E4%B8%AD%E6%96%87"), "中文");
        assert_eq!(percent_decode("100%"), "100%", "不完整的 % 原样保留");
        assert_eq!(percent_decode("%zz"), "%zz");
    }

    #[test]
    fn rejects_payload_that_is_not_vpk() {
        let dest = temp_path("bogus.vpk");
        let payload = b"<html>403 Forbidden</html>";
        std::fs::write(&dest, payload).expect("写假文件");
        // 体积对得上，但内容不是 VPK：这类「错误页伪装成文件」必须拦住
        let err =
            verify_download(&dest, payload.len() as u64, true, "789").expect_err("非 VPK 必须被拒");
        assert!(err.to_string().contains("不是 VPK"), "错误信息要说清原因");
        assert!(!dest.exists(), "检出不通过要删掉坏文件");
    }

    #[test]
    fn parses_workshop_links() {
        assert_eq!(
            parse_id("https://steamcommunity.com/sharedfiles/filedetails/?id=123456"),
            Some("123456".to_string())
        );
        assert_eq!(
            parse_id("https://steamcommunity.com/workshop/filedetails/?id=987&searchtext=x"),
            Some("987".to_string())
        );
        assert_eq!(
            parse_id("steam://url/CommunityFilePage/555"),
            Some("555".to_string())
        );
        assert_eq!(parse_id("  777  "), Some("777".to_string()));
        assert_eq!(parse_id("https://example.com/nothing"), None);
        assert_eq!(parse_id(""), None);
    }

    /// 工坊页面右栏「创建者」：第一个 friendBlockContent 是作者本人，
    /// 后面的合作者不能顶上来；昵称里的实体要解开。
    #[test]
    fn parses_creator_name_from_page_html() {
        let html = r#"<div class="panel"><div class="rightSectionTopTitle">创建者</div>
<div class="creatorsBlock">
    <div class="friendBlock persona offline" data-miniprofile="37722657">
        <a class="friendBlockLinkOverlay" href="https://steamcommunity.com/id/popthesefools"></a>
        <div class="playerAvatar offline"><img src="a.jpg"></div>
        <div class="friendBlockContent">
            ṕöpĭȼħ<br>
            <span class="friendSmallText">离线</span>
        </div>
    </div>
    <div class="friendBlock persona in-game">
        <div class="friendBlockContent">
            Unknown<br><span class="friendSmallText">游戏中</span>
        </div>
    </div>
</div></div>"#;
        assert_eq!(parse_creator_name(html).as_deref(), Some("ṕöpĭȼħ"));

        let entity = r#"<div class="creatorsBlock"><div class="friendBlockContent">Bob &amp; Alice<br></div></div>"#;
        assert_eq!(parse_creator_name(entity).as_deref(), Some("Bob & Alice"));

        // 没这一块（例如页面结构变了）就当没抓到，别拿整页文字当昵称
        assert_eq!(parse_creator_name("<div>无</div>"), None);
        assert_eq!(
            parse_creator_name(
                r#"<div class="creatorsBlock"><div class="friendBlockContent"><br></div></div>"#
            ),
            None
        );
    }

    /// 系统代理的两种写法 + 不该认的（socks、无端口）。
    #[test]
    fn picks_http_proxy_from_system_settings() {
        assert_eq!(
            pick_http_proxy("127.0.0.1:7897").as_deref(),
            Some("http://127.0.0.1:7897")
        );
        assert_eq!(
            pick_http_proxy("http=127.0.0.1:7890;https=127.0.0.1:7891;socks=127.0.0.1:7892")
                .as_deref(),
            Some("http://127.0.0.1:7891"),
            "有 https 段就优先用它"
        );
        assert_eq!(
            pick_http_proxy("http=127.0.0.1:7890").as_deref(),
            Some("http://127.0.0.1:7890")
        );
        assert_eq!(
            pick_http_proxy("socks=127.0.0.1:7890"),
            None,
            "只有 socks 就直连"
        );
        assert_eq!(pick_http_proxy("127.0.0.1"), None, "没端口等于没配");
        assert_eq!(pick_http_proxy("   "), None);
    }

    /// 中文抓取的两个坑：闭合 `</div>` 以 `</` 开头（配平必须认得），
    /// 以及 `workshopItemDescription` 不能被 `workshopItemDescriptionTitle` 前缀截胡。
    #[test]
    fn extract_div_text_balances_nested_divs_and_matches_exact_class() {
        let html = r#"<div class="workshopItemDescriptionTitle">简介</div>
<div class="workshopItemTitle">巨人城废墟 (Part 1/2)</div>
<div class="workshopItemDescription" id="highlightContent">
  <div class="bb_tag">第一行</div>
  <div class="bb_tag">第二行<br>换行</div>
</div>"#;
        assert_eq!(
            extract_div_text(html, "workshopItemTitle").as_deref(),
            Some("巨人城废墟 (Part 1/2)")
        );
        let desc = extract_div_text(html, "workshopItemDescription").unwrap();
        assert!(desc.contains("第一行"), "嵌套内容丢了：{desc}");
        assert!(desc.contains("第二行"), "嵌套内容丢了：{desc}");
        assert!(!desc.contains("简介"), "误命中 DescriptionTitle：{desc}");
    }

    #[test]
    fn html_to_text_strips_tags_and_entities() {
        assert_eq!(html_to_text("A &amp; B<br/>C <div>x</div>"), "A & B\nC x");
    }

    /// 「必需物品」：只认 requiredItems 容器里的项，别把页面别处（相关物品 / 合集）
    /// 的 `filedetails/?id=` 一并算成依赖；标题里的实体要解码。
    #[test]
    fn parses_required_items_inside_its_container() {
        let html = r#"
<div class="someRecommendation">
  <a href="https://steamcommunity.com/sharedfiles/filedetails/?id=9999999999">推荐物品</a>
</div>
<div class="requiredItemsContainer" id="requiredItems">
  <div class="requiredItem">
    <a href="https://steamcommunity.com/sharedfiles/filedetails/?id=3558049615">
      <div class="requiredItemImage"><img src="https://images.steamusercontent.com/ugc/1/thumb.jpg"></div>
      <div class="requiredItemTitle">NekoShaders &amp; L4N</div>
    </a>
  </div>
  <div class="requiredItem">
    <a href="https://steamcommunity.com/sharedfiles/filedetails/?id=2927231410">
      <div class="requiredItemTitle">Silent Hill 1</div>
    </a>
  </div>
</div>
<div class="workshopItemDescription">正文里的 <a href=".../?id=123">链接</a></div>
"#;
        let items = parse_required_items(html);
        assert_eq!(items.len(), 2, "只该有容器里的两条：{items:?}");
        assert_eq!(items[0].id, "3558049615");
        assert_eq!(items[0].title, "NekoShaders & L4N");
        assert!(items[0]
            .preview_url
            .as_deref()
            .unwrap_or_default()
            .ends_with("thumb.jpg"));
        assert_eq!(items[1].id, "2927231410");
        assert_eq!(items[1].title, "Silent Hill 1");
        assert!(items[1].preview_url.is_none(), "没有图时不该编一个");
    }

    /// 页面没有「必需物品」区块时返回空数组，不能把整页的 id 都当依赖。
    #[test]
    fn required_items_empty_without_container() {
        let html = r#"<div class="workshopItemDescription">没有依赖</div>"#;
        assert!(parse_required_items(html).is_empty());
    }

    /// 2026-11 抓下来的真实结构：名字直接写在 `requiredItem` 里、`<a>` 包在外面，
    /// 容器 id 是大写的 `RequiredItems`。
    ///
    /// 之前按小写 `id="requiredItems"` + `requiredItemTitle` 去找：容器靠 class 兜住了，
    /// 标题却永远取不到 → 详情页的「必需物品」一直是空的（用户：没有解析出必需物品）。
    #[test]
    fn parses_required_items_in_current_markup() {
        let html = r#"
<div id="rightContents">
  <div class="panel">
    <div class="rightSectionTopTitle condensed">必需物品</div>
    <div class="requiredItemsContainer" id="RequiredItems">
      <a href="https://steamcommunity.com/workshop/filedetails/?id=3558049615" target="_blank" data-subscribed="0">
        <div class="requiredItem">
         NekoShaders &amp; L4N                 </div>
      </a>
    </div>
  </div>
  <!-- 紧跟其后的「创建者」区块：这里也有 filedetails 链接和头像 -->
  <div class="panel">
    <div class="creatorsBlock">
      <a class="friendBlockLinkOverlay" href="https://steamcommunity.com/id/Starfelll"></a>
      <div class="playerAvatar"><img src="https://avatars.akamai.steamstatic.com/a37d5afad109ece01391e71700dc8f1b04033c31_medium.jpg"></div>
      <a href="https://steamcommunity.com/sharedfiles/filedetails/?id=3598554549">别的物品</a>
    </div>
  </div>
</div>
"#;
        let items = parse_required_items(html);
        assert_eq!(items.len(), 1, "没解析出依赖：{items:?}");
        assert_eq!(items[0].id, "3558049615", "抓到了后面区块的 id");
        assert_eq!(items[0].title, "NekoShaders & L4N");
        assert!(
            items[0].preview_url.is_none(),
            "把作者头像当成了依赖封面：{:?}",
            items[0].preview_url
        );
    }

    /// 工坊页右栏：星级图 + 评价条数。数字要从图片名与「2,402 个评价」里取干净。
    #[test]
    fn parses_rating_star_image_and_count() {
        let html = r#"<div class="ratingSection">
  <div class="fileRatingDetails"><img src="https://x/public/images/sharedfiles/4-star_large.png?v=2" /></div>
  <div class="numRatings">2,402 个评价</div>
</div>"#;
        assert_eq!(parse_rating(html), (Some(4), Some(2402)));

        // 没有评分区（新物品）时不能瞎猜
        assert_eq!(parse_rating("<div>nothing here</div>"), (None, None));
    }

    /// 右栏的「Game Content / Game Modes」两组标签，接口只给扁平 tag，分组只能从网页拿。
    #[test]
    fn parses_workshop_tag_groups() {
        let html = r#"<div data-panel="{}" class="workshopTags"><span class="workshopTagsTitle">Game Content:&nbsp;</span><a href="/x">Campaigns</a></div><div data-panel="{}" class="workshopTags"><span class="workshopTagsTitle">Game Modes:&nbsp;</span><a href="/y">Single Player</a>, <a href="/z">Co-op</a>, <a href="/w">Realism</a></div>"#;
        let groups = parse_tag_groups(html);
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].label, "Game Content");
        assert_eq!(groups[0].tags, vec!["Campaigns"]);
        assert_eq!(groups[1].label, "Game Modes");
        assert_eq!(groups[1].tags, vec!["Single Player", "Co-op", "Realism"]);

        // 页面上没有 tag 块时是空数组，不是爆炸
        assert!(parse_tag_groups("<div>无</div>").is_empty());
    }

    /// 校验进度的节流：百分比一变就报；不变时靠时间兜底。
    #[test]
    fn verify_progress_throttles_repeated_percent() {
        let fast = Duration::from_millis(10);
        let slow = Duration::from_millis(400);
        assert!(should_report_verify(5, 4, fast), "百分比变了必须报");
        assert!(!should_report_verify(5, 5, fast), "同一格又太快，先省掉");
        assert!(
            should_report_verify(5, 5, slow),
            "卡在同一格久了也要报，否则像死了"
        );
        assert!(should_report_verify(0, -1, fast), "第一个点（0%）不能省");
    }

    /// CDN 直链末尾那串 40 位十六进制就是文件 sha1，大小写都要认。
    #[test]
    fn extracts_sha1_from_cdn_url() {
        let hash = "98BB91B055DAE2BB04F92C627E3DB1A625B0E780";
        let url = format!("https://cdn.steamusercontent.com/ugc/36688218925599031/{hash}/");
        let lower = hash.to_ascii_lowercase();
        assert_eq!(url_sha1(&url).as_deref(), Some(lower.as_str()));
        // 带查询串 / 没尾斜杠 / 小写也都认
        assert_eq!(
            url_sha1(&format!("{url}?imw=256")).as_deref(),
            Some(lower.as_str())
        );
        assert_eq!(
            url_sha1(&format!("https://cdn.steamusercontent.com/ugc/1/{lower}")).as_deref(),
            Some(lower.as_str())
        );
    }

    #[test]
    fn url_without_sha1_falls_back_to_crc() {
        assert_eq!(url_sha1("https://cdn.steamusercontent.com/ugc/1/"), None);
        assert_eq!(url_sha1("https://example.com/file.vpk"), None);
        // 长度不对、含非十六进制字符都不能当指纹，否则会平白判成校验失败
        assert_eq!(url_sha1("https://x.dev/98BB91B0"), None);
        assert_eq!(url_sha1(&format!("{}Z", "0".repeat(39))), None);
    }

    /// 下载后校验：有直链指纹就比 sha1（大写也认），不符报错；没指纹退回 CRC。
    #[test]
    fn download_verify_compares_url_sha1() {
        use crate::l4d2::addons::file_sha1;
        use crate::l4d2::vpk::fixtures::build_vpk;

        let dir = std::env::temp_dir().join("saferoom_verify_sha1");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("t.vpk");
        std::fs::write(
            &path,
            build_vpk(&[("txt", "scripts/", "addoninfo", b"\"AddonInfo\" { }")]),
        )
        .unwrap();
        let good = file_sha1(&path).unwrap();

        // 直链里那串指纹是**大写**的，比对不能区分大小写
        let upper = good.to_ascii_uppercase();
        assert_eq!(
            verify_vpk_content(&path, "1", true, Some(&upper), None)
                .unwrap()
                .as_deref(),
            Some(good.as_str())
        );

        // 指纹不符：报错，文件由调用方删（这里只验错误文本说清了原因）
        let wrong = "0".repeat(40);
        let err = verify_vpk_content(&path, "1", true, Some(&wrong), None).unwrap_err();
        assert!(err.to_string().contains("不一致"), "{err}");

        // 算 sha1 这一趟要把读盘进度报出去，否则几 GB 的包看着像卡死
        let mut ticks = 0usize;
        verify_vpk_content(
            &path,
            "1",
            true,
            Some(&good),
            Some(&mut |_done: u64, _total: u64| ticks += 1),
        )
        .unwrap();
        assert!(ticks > 0, "进度回调一次都没触发");

        // 没有指纹（游戏缓存复制）：退回 CRC，不产出 sha1
        assert!(verify_vpk_content(&path, "1", true, None, None)
            .unwrap()
            .is_none());

        // 关掉「下载后校验」：只查结构，不读整份文件
        assert!(verify_vpk_content(&path, "1", false, Some(&good), None)
            .unwrap()
            .is_none());

        std::fs::remove_file(&path).ok();
    }

    /// 池里第一个节点连不上：分块下载要标死它、换下一个节点把文件下完。
    #[test]
    fn parallel_download_fails_over_to_next_node() {
        let data = synthetic_vpk(256 * 1024);
        let total = data.len() as u64;
        let url = serve(data.clone());
        // url 的端口是活的，但池里第一项故意指到一个没人监听的 IP
        let dead: std::net::Ipv4Addr = "127.0.0.2".parse().unwrap();
        let live: std::net::Ipv4Addr = "127.0.0.1".parse().unwrap();
        let pool = Arc::new(crate::cdn_ip::IpPool::new("127.0.0.1", vec![dead, live], 1));

        let dest = temp_path("failover-parallel.vpk");
        let _ = std::fs::remove_file(&dest);
        // 分块下载只在「IP 优选」出口下才认调用方传进来的池子：
        // 直连 / 代理出口会把 pool 置空（那两档压根不该钉节点）。
        // 所以这里必须显式把出口配成优选，否则根本没机会换节点。
        let settings = Settings {
            download_egress: crate::settings::DOWNLOAD_EGRESS_CDN.to_string(),
            ip_optimize: true,
            ..Default::default()
        };
        crate::egress::sync(&settings);
        let agent = download_agent(None).expect("建 agent");
        let remote = probe_remote(&agent, &url).expect("探测直链");
        let report: Reporter = Arc::new(|_, _, _| {});
        let cancel: CancelFlag = Arc::new(AtomicBool::new(false));

        let state = fetch_parallel(
            &settings,
            &remote,
            &dest,
            2,
            &report,
            &cancel,
            None,
            &[],
            Some(Arc::clone(&pool)),
        )
        .expect("换节点后应该能下完");
        assert!(matches!(state, FetchState::Complete));
        assert!(
            std::fs::read(&dest).expect("读回") == data,
            "换节点拼出来要逐字节一致"
        );
        // 死节点被标掉，游标落在活节点上
        let (idx, target) = pool.current().expect("还剩一个活节点");
        assert_eq!(idx, 1);
        assert_eq!(target.ip.to_string(), "127.0.0.1");
        assert_eq!(total, data.len() as u64);
        let _ = std::fs::remove_file(&dest);
    }

    /// 单线程也一样：seed agent 钉在死节点上，第一个传输错误就该换到活节点。
    #[test]
    fn stream_download_fails_over_to_next_node() {
        let data = synthetic_vpk(128 * 1024);
        let url = serve(data.clone());
        let dead = crate::cdn_ip::CdnTarget {
            host: "127.0.0.1".to_string(),
            ip: "127.0.0.2".parse().unwrap(),
        };
        let seed = download_agent_at(None, Some(&dead)).expect("建 agent");
        let pool = crate::cdn_ip::IpPool::new(
            "127.0.0.1",
            vec!["127.0.0.2".parse().unwrap(), "127.0.0.1".parse().unwrap()],
            1,
        );

        let dest = temp_path("failover-stream.vpk");
        let _ = std::fs::remove_file(&dest);
        let report: Reporter = Arc::new(|_, _, _| {});
        let cancel: CancelFlag = Arc::new(AtomicBool::new(false));
        let remote = Remote {
            url: url.clone(),
            size: data.len() as u64,
            ranges: true,
        };
        let state = fetch_stream(
            &seed,
            &remote,
            &dest,
            &report,
            &cancel,
            None,
            0,
            None,
            Some(&pool),
        )
        .expect("换节点后应该能下完");
        assert!(matches!(state, FetchState::Complete));
        assert!(std::fs::read(&dest).expect("读回") == data);
        assert_eq!(pool.current().map(|(i, _)| i), Some(1));
        let _ = std::fs::remove_file(&dest);
    }

    /// 下载前的吞吐探测：死节点跳过，赢家那段字节要原样落在半成品开头。
    #[test]
    fn prefetch_picks_live_node_and_keeps_bytes() {
        let data = synthetic_vpk(1024 * 1024);
        let url = serve(data.clone());
        let remote = Remote {
            url,
            size: data.len() as u64,
            ranges: true,
        };
        let pool = crate::cdn_ip::IpPool::new(
            "127.0.0.1",
            vec!["127.0.0.2".parse().unwrap(), "127.0.0.1".parse().unwrap()],
            1,
        );
        let dest = temp_path("prefetch.vpk");
        let _ = std::fs::remove_file(&dest);

        let probe = 256 * 1024u64;
        let (idx, ip, speed) =
            prefetch_best(&pool, None, &remote, &dest, probe).expect("应该挑到那个活节点");
        assert_eq!(idx, 1, "死节点不能入选");
        assert_eq!(ip, "127.0.0.1");
        assert!(speed > 0, "吞吐要算出来");

        let bytes = std::fs::read(&dest).expect("读回半成品");
        assert_eq!(
            bytes.len() as u64,
            remote.size,
            "半成品要按最终体积占位，续传才能按偏移写"
        );
        assert!(
            bytes[..probe as usize] == data[..probe as usize],
            "开头这段必须是真的文件内容，不能是占位的零"
        );
        let _ = std::fs::remove_file(&dest);

        // 全死的池：返回 None，调用方退回系统 DNS
        let dead_only =
            crate::cdn_ip::IpPool::new("127.0.0.1", vec!["127.0.0.2".parse().unwrap()], 1);
        assert!(prefetch_best(&dead_only, None, &remote, &dest, probe).is_none());
    }

    #[test]
    fn page_breaker_cools_down_on_consecutive_blocks() {
        // 一两次 429 可能只是偶发，不该立刻收手；连着撞到阈值才停，
        // 停的这段时间里包一个都不发——这才是「批量补全不再刷 429」的关键。
        page_reset_for_test();
        assert!(!page_cooling_down(), "一开始不该在冷却");
        assert!(page_record(true).is_none(), "第 1 次只是计数");
        assert!(!page_cooling_down(), "没到阈值不该冷却");
        assert!(page_record(true).is_none(), "第 2 次只是计数");
        assert!(page_record(true).is_some(), "第 3 次进冷却");
        assert!(page_cooling_down(), "阈值到了要真的停");
        // 冷却期里继续撞：不再重复报（返回 None = 已经提示过）
        assert!(page_record(true).is_none());
        assert!(page_cooling_down(), "重复撞不该把冷却撤掉");
        page_reset_for_test();
    }

    #[test]
    fn page_breaker_catches_alternating_blocks() {
        // 实测的样子：200 / 429 一半一半地交错，连续计数永远到不了 3。
        // 只靠「连续」这条规则的话，一整轮几千条 429 一条都不会少。
        page_reset_for_test();
        for i in 0..PAGE_WINDOW {
            let blocked = i % 2 == 1;
            assert!(
                page_record(blocked).is_none(),
                "半半交错不该在前 {PAGE_WINDOW} 次里熔断"
            );
        }
        // 窗口里已经 4 次被挡；再来一次被挡就满 5 次 → 熔断
        assert!(!page_cooling_down(), "还没到窗口阈值");
        assert!(page_record(true).is_some(), "窗口内被挡满额要熔断");
        assert!(page_cooling_down());
        page_reset_for_test();
        assert!(!page_cooling_down(), "清了就该能继续抓");
    }

    #[test]
    fn disk_space_reserve_does_not_block_small_downloads() {
        const MB: u64 = 1024 * 1024;
        // 150.7 KB 的文件在只剩 97.3 MB 的盘上必须放行（以前固定留 256 MB 会误拦）
        let small = 150 * 1024;
        assert_eq!(super::space_reserve(small), 4 * MB);
        assert!(small + super::space_reserve(small) < 97 * MB);
        // 100 MB 级的文件在同样 97 MB 剩余空间里仍应被拦住
        let big = 100 * MB;
        assert_eq!(super::space_reserve(big), 5 * MB);
        assert!(big + super::space_reserve(big) > 97 * MB);
        // 大文件预留封顶 64 MB，不会无限膨胀
        assert_eq!(super::space_reserve(4 * 1024 * MB), 64 * MB);
    }

    #[test]
    fn rate_limited_errors_are_marked_for_backoff() {
        // 批量补全靠这个标记决定「退避」还是「接着打下一条」
        assert!(AppError::rate_limited("429").is_rate_limited());
        assert!(!AppError::other("429 不是限流").is_rate_limited());
        assert!(!crate::error::AppError::Canceled.is_rate_limited());
    }
}
