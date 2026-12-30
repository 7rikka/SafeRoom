//! addon 扫描与元数据提取。

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::error::{AppError, AppResult};
use crate::l4d2::addonlist::EnabledSource;
use crate::l4d2::keyvalues;
use crate::l4d2::mapinfo;
use crate::l4d2::vpk::{decode_text, VpkArchive, VpkEntry};

/// 封面图在 vpk 里的候选路径。
///
/// 带 `gif` 是因为工坊预览图有的就是动图：`save_cover` 按魔数写出来的名字
/// 可能是 `addonimage.gif`，读的时候不认这份就等于白存。
const IMAGE_CANDIDATES: [&str; 4] = [
    "addonimage.jpg",
    "addonimage.jpeg",
    "addonimage.png",
    "addonimage.gif",
];
/// 早期版本把 addoninfo 的路径写死成这一处，结果真库里几乎一步都没命中——见
/// [`addoninfo_entry`]。
const ADDONINFO_PATH: &str = "addoninfo.txt";
const MAX_DESCRIPTION_CHARS: usize = 320;

/// 每个 MOD 自己文件夹里的元数据文件名。
///
/// 它跟着 MOD 走：整个文件夹搬走、或者库目录换位置，都不会丢工坊 id / 标题 /
/// 封面。库级那边只剩加载顺序（`order.json`）。
const FOLDER_META: &str = "meta.json";

/// `<MOD 文件夹>/meta.json` 的结构。
///
/// 分两类：**跟着 MOD 走的事实**（工坊 id、标题、作者、发布时间）和**工坊接口
/// 当时返回的原样字段**（`filename` / `file_size` / 订阅数 …）。后者不在界面上
/// 全用，但排查「这个 vpk 对应哪次发布」「下载的大小对不对」时只有它还在——
/// 库里 1000 多个 MOD，回头再逐个请求接口既慢又会被限流。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct FolderMeta {
    /// 用户自定义名称，「重命名」写的就是它。空表示仍用 `addoninfo` / 工坊标题。
    ///
    /// 跟着 MOD 走：文件夹搬走、换库、换机器都还在。平铺的 vpk（游戏库、
    /// `workshop/`）没有自己的 `meta.json`，所以那边不支持改名。
    pub custom_title: Option<String>,
    /// 工坊物品 id（本地 MOD 为 `None`）
    pub workshop_id: Option<String>,
    /// 工坊上的原始标题（vpk 里不一定有 addoninfo，光看文件名认不出来）
    ///
    /// **原文标题**：接口给什么语言就是什么语言（多数作者写英文）。中文标题
    /// 在 `cn_title` 里，两份都存下来，界面按设置挑一套显示。
    pub title: Option<String>,
    /// 工坊网页上的中文标题（`workshopItemTitle`，按语言抓的）。
    ///
    /// 接口不带本地化标题，中文只存在于 HTML 里；抓不到就保持 `None`，
    /// 界面回退到 `title`。
    pub cn_title: Option<String>,
    /// 作者 **SteamID64**（纯数字），不是昵称。
    ///
    /// 存 id 的理由：昵称会改、会重名，id 不会；昵称在库内
    /// `.saferoom/author-cache.json` 里按 id 反查。老数据里如果放的是昵称，
    /// 读取时按「不是纯数字就当昵称用」兼容。
    pub author: Option<String>,
    /// 作者昵称（接口当时返回的那一份）。缓存丢了也能显示，但**界面以缓存为准**，
    /// 因为昵称可能已经改了。
    pub author_name: Option<String>,
    /// 工坊发布时间（毫秒）
    pub published_at: Option<u64>,
    /// 工坊页简介（接口返回的**原文**，作者写什么语言就是什么语言）
    pub description: Option<String>,
    /// 工坊标签（接口里的英文原始值，界面按 `src/tags.ts` 翻译）。
    /// vpk 里的 addoninfo 常常没有 addonTags，列表的「标签」列只能靠它。
    pub tags: Vec<String>,
    /// 文件夹内的封面文件名（默认 `addonimage.jpg`）
    pub cover: Option<String>,
    /// 下载 / 入库时间（毫秒）
    pub added_at: Option<u64>,
    /// 来源页面，方便回去核对
    pub source_url: Option<String>,
    /// 工坊接口给的 VPK 文件名（`xxx.vpk`，可能是子目录里的名字）
    pub filename: Option<String>,
    /// 工坊接口给的文件大小（字节，未压缩的 vpk 大小）
    pub file_size: Option<u64>,
    /// 内容直链（`https://cdn.steamusercontent.com/ugc/...`）
    pub file_url: Option<String>,
    /// 工坊封面图地址
    pub preview_url: Option<String>,
    /// 当前订阅者数（工坊页「当前订阅者」）
    pub subscriptions: Option<u64>,
    /// 当前收藏人数（工坊页「当前收藏人数」）
    pub favorited: Option<u64>,
    /// 被订阅总次数（含已退订）
    pub lifetime_subscriptions: Option<u64>,
    /// 被收藏总次数（工坊页「不重复收藏总计」）
    pub lifetime_favorited: Option<u64>,
    /// 不重复访客数（接口字段就叫 `views`）
    pub views: Option<u64>,
    /// 工坊星级 1–5（来自工坊网页评分图；没抓到或没评分是 `None`）
    pub rating: Option<u8>,
    /// 工坊评价条数（来自工坊网页 `numRatings`）
    pub rating_count: Option<u64>,
    /// VPK 的 sha1（内容身份）。
    ///
    /// 文件名会变（`_v1` 后缀、重命名），addoninfo 里的 version 作者也常常不写，
    /// 只有内容哈希能确定「这两个文件是不是同一个东西」。懒算 + 缓存：下面
    /// `sha1Size` / `sha1Mtime` 记的是算这份哈希时的文件状态，对不上就作废重算。
    pub sha1: Option<String>,
    pub sha1_size: Option<u64>,
    pub sha1_mtime: Option<u64>,
    /// 工坊侧的最后更新时间（毫秒）。检查更新拿它和接口的 `time_updated` 比。
    /// 注意它是**本地这份对应工坊哪一版**的基线，所以校验发现新版时不能推进它。
    pub workshop_updated: Option<u64>,
    /// 包内文件路径清单（校验时解包写入，正斜杠相对路径，已排序）。
    ///
    /// 不打开 vpk 也能回答「这个包到底装了什么」：查同一个模型被几个 MOD 各带一份、
    /// 某个 MOD 有没有自己的 `maps/`、两版之间多了哪些文件。只在「校验」时写——
    /// 扫一遍目录树要把整个 vpk 头读完，不该混进日常扫描。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<String>,
    /// 包内文件数。校验时按 `files` 条数写，只做过拆包分析时按分析结果写。
    ///
    /// 详情面板的「文件」格直接读它：一个数字而已，没必要为了它再开一遍 vpk。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_count: Option<usize>,
    /// 这件物品的前置 MOD（工坊页右栏「必需物品」），下载时存下来。
    ///
    /// 前置不装的话当前 MOD 不会生效，是这个包自己的事实，跟着 meta 走；
    /// 详情面板据此显示「依赖」和每件的下载状态。老数据没这个字段，默认空。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub required_items: Vec<crate::workshop::RequiredItem>,
    /// 工坊网页（简体中文）上的简介，纯文本版。
    ///
    /// 和上面的 `description` 不是一回事：那个是接口返回的（常常是英文、带 BBCode），
    /// 这个是从网页抓的中文那份，用户点「重新获取」时才更新。抓一次存下来，
    /// 之后打开详情纯读本地——跨国网络不该卡在每次开面板上。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub desc: Option<String>,
    /// `desc` 的带链接分段版（网页里那些 `<a>`），空表示按 `desc` 平铺
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub desc_segs: Vec<crate::workshop::DescSeg>,
    /// 抓这份简介的时间（毫秒），界面用它显示「更新于 …」
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub desc_at: Option<u64>,
    /// 拆包分析结果（点开详情时算一次，之后直接复用）。
    ///
    /// 跟着 MOD 走：整个文件夹搬走、换库、换机器，分析结果都还在。平铺的 vpk 没有
    /// 自己的 `meta.json`，那边每次打开详情重算一次。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub analysis: Option<ModAnalysis>,
    /// 算这份分析时 vpk 有多大（字节）。和 `analysisMtime` 一对，任一不符就重算——
    /// 只看 `analyzedAt` 判断不了文件有没有被换过。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub analysis_size: Option<u64>,
    /// 算这份分析时 vpk 的修改时间（毫秒）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub analysis_mtime: Option<u64>,
    /// 质检报告（点「质检」时算一次，之后直接复用）。
    ///
    /// 和 `analysis` 一样跟着 MOD 走：能不能用、哪里写错了，是这个包自己的事实，
    /// 不该每次开面板都重算。`qcSize` / `qcMtime` 是它的失效基线。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub qc: Option<crate::qc::QcReport>,
    /// 算这份质检时 vpk 有多大（字节）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub qc_size: Option<u64>,
    /// 算这份质检时 vpk 的修改时间（毫秒）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub qc_mtime: Option<u64>,
    /// 按包内目录结构算出来的内容标签（`materials/` → 材质贴图 …）。
    ///
    /// 原来只活在库级 `scan-cache.json` 里：那是**扫描缓存**，换个结构版本就整体
    /// 作废，标签跟着一起没了。可「这个包到底装了什么」是这个 MOD 自己的事实，
    /// 跟工坊 id、作者一样该跟着文件夹走，所以搬进 `meta.json`。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub content_tags: Vec<String>,
    /// 算法版本：`content_tags.rs` 的规则变了就加一，老值作废重算
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_tags_v: Option<u32>,
    /// 算这份标签时 vpk 有多大（字节），与 `contentTagsMtime` 成对使用
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_tags_size: Option<u64>,
    /// 算这份标签时 vpk 的修改时间（毫秒）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_tags_mtime: Option<u64>,
    /// 详情面板的完整缓存：addoninfo 原文 / 解析结果 / 地图信息。
    ///
    /// 这几项原本每次打开详情都要开一遍 vpk 重读，但它们全是包内容推出来的事实，
    /// 跟着文件走。基线用 `detail_size` / `detail_mtime`，和 analysis / qc 一样按
    /// size + mtime 失效。缺任一项（老数据）就当没缓存，回落到打开 vpk 重算并补写。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<DetailCache>,
    /// 算这份详情缓存时 vpk 有多大（字节）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail_size: Option<u64>,
    /// 算这份详情缓存时 vpk 的修改时间（毫秒）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail_mtime: Option<u64>,
    /// 旧版（`<id>_v1.vpk` 这种）自己的那份事实，键是小写文件名。
    ///
    /// 上面那些按文件的字段（`sha1` / `analysis` / `fileCount` / `files` /
    /// `contentTags`）都只有**一个槽**，而一个 MOD 的几个版本住在同一个文件夹里，
    /// 共用这一份 `meta.json`。原来谁最后被算过一次，槽里就是谁的：切到旧版看到
    /// 的是新版的拆包结果，切回来又要重算一遍。
    ///
    /// 所以顶层的那些槽从此**只描述当前版本**（文件名没有 `_vN` 后缀的那份），
    /// 旧版各存一条在这里。整组共享的字段（标题、作者、简介、工坊数字）不进这张表。
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub old_versions: BTreeMap<String, FileFacts>,
}

/// 一份 vpk **自己的**、从它字节里算出来的事实。
///
/// 全是从包内容推出来的东西：文件换过内容，整条都得作废重算，所以只带一对
/// `size` + `mtime` 当基线（顶层之所以分成三对，是因为那几项在不同时刻算）。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct FileFacts {
    /// 算这些事实时 vpk 多大（字节）
    pub size: Option<u64>,
    /// 算这些事实时 vpk 的修改时间（毫秒）
    pub mtime: Option<u64>,
    pub sha1: Option<String>,
    pub file_count: Option<usize>,
    /// 包内路径清单（校验时写，正斜杠相对路径）
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<String>,
    pub analysis: Option<ModAnalysis>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub qc: Option<crate::qc::QcReport>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub content_tags: Vec<String>,
    pub content_tags_v: Option<u32>,
    /// 旧版自己的详情缓存（addoninfo / 地图信息），基线共用这条 FileFacts 的 size + mtime
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<DetailCache>,
}

/// 详情面板里除 analysis / qc 之外、原本要开 vpk 才能拿到的那几项。
///
/// 全部是纯数据，落进 meta.json 后打开详情就能一次 vpk 都不开：
/// - `addon_info_raw`：addoninfo.txt 原文（详情「原文」页签）
/// - `description`：从 addoninfo 解析出的简介
/// - `title` / `author` / `version`：addoninfo 里的同名条目
/// - `map_info`：地图 / 战役信息
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct DetailCache {
    pub addon_info_raw: String,
    pub description: String,
    pub title: Option<String>,
    pub author: Option<String>,
    pub version: Option<String>,
    pub map_info: Option<crate::l4d2::mapinfo::MapInfo>,
}

/// 打开详情时从同一个 `meta.json` 一次取出的全部可复用数据。
///
/// 之前分析 / 质检 / 详情缓存各读一次 `meta.json`；这份文件里存了校验用的
/// 整包路径清单，大 MOD 能到好几 MB，读四遍光解析就要几百毫秒。现在只读一遍，
/// 同时把缺哪份都记下来，给回退路径继续用，不重复读盘。
#[derive(Debug, Clone)]
pub struct DetailCaches {
    pub analysis: Option<ModAnalysis>,
    pub qc: Option<crate::qc::QcReport>,
    pub detail: Option<DetailCache>,
    pub meta: FolderMeta,
}

impl FileFacts {
    /// 这份记录还对得上现在这个文件吗
    fn matches(&self, size: u64, mtime: u64) -> bool {
        self.size == Some(size) && self.mtime == Some(mtime)
    }
}

impl FolderMeta {
    /// 取旧版那份事实；对不上当前文件状态就整条作废（返回 `None`）。
    ///
    /// 当前版本（无 `_vN` 后缀）不走这里——它的字段还在顶层，那里有三对基线各管一项。
    pub fn old_version(&self, file_name: &str, size: u64, mtime: u64) -> Option<&FileFacts> {
        if is_current_version(file_name) {
            return None;
        }
        self.old_versions
            .get(&file_key(file_name))
            .filter(|facts| facts.matches(size, mtime))
    }

    /// 往旧版那张表里写一条；当前版本不该调它（那是顶层字段的地盘）。
    fn old_version_mut(&mut self, file_name: &str) -> Option<&mut FileFacts> {
        if is_current_version(file_name) {
            return None;
        }
        Some(self.old_versions.entry(file_key(file_name)).or_default())
    }

    /// 某个文件记着的 sha1，**不看基线**。
    ///
    /// 校验要拿它和刚算出来的比「内容是不是换了」，这里刻意不校验文件状态：
    /// 状态要是对得上就不用比了，正是对不上的时候才需要知道上次记的是什么。
    pub fn recorded_sha1(&self, file_name: &str) -> Option<&str> {
        let raw = if is_current_version(file_name) {
            self.sha1.as_deref()
        } else {
            self.old_versions
                .get(&file_key(file_name))
                .and_then(|f| f.sha1.as_deref())
        };
        raw.filter(|s| !s.is_empty())
    }

    /// 某个文件可复用的 sha1（基线必须对得上）。
    pub fn cached_sha1(&self, file_name: &str, size: u64, mtime: u64) -> Option<String> {
        if !is_current_version(file_name) {
            return self
                .old_version(file_name, size, mtime)
                .and_then(|f| f.sha1.clone())
                .filter(|s| !s.is_empty());
        }
        match (&self.sha1, self.sha1_size, self.sha1_mtime) {
            (Some(hash), Some(cached), Some(cached_mtime))
                if !hash.is_empty() && cached == size && cached_mtime == mtime =>
            {
                Some(hash.clone())
            }
            _ => None,
        }
    }

    /// 记下某个文件的 sha1（按文件路由：当前版本走顶层，旧版走自己那条）。
    pub fn store_sha1(&mut self, file_name: &str, sha1: &str, size: u64, mtime: u64) {
        if let Some(facts) = self.old_version_mut(file_name) {
            facts.size = Some(size);
            facts.mtime = Some(mtime);
            facts.sha1 = Some(sha1.to_string());
            return;
        }
        self.sha1 = Some(sha1.to_string());
        self.sha1_size = Some(size);
        self.sha1_mtime = Some(mtime);
    }

    /// 记下某个文件的包内路径清单与文件数。
    pub fn store_files(&mut self, file_name: &str, files: Vec<String>, size: u64, mtime: u64) {
        let count = files.len();
        if let Some(facts) = self.old_version_mut(file_name) {
            facts.size = Some(size);
            facts.mtime = Some(mtime);
            facts.files = files;
            facts.file_count = Some(count);
            return;
        }
        self.files = files;
        self.file_count = Some(count);
    }

    /// 内容变了就把拆包分析作废（只作废这一项，sha1 刚算出来的还要留着）。
    pub fn forget_analysis(&mut self, file_name: &str) {
        if let Some(facts) = self.old_version_mut(file_name) {
            facts.analysis = None;
            return;
        }
        self.analysis = None;
        self.analysis_size = None;
        self.analysis_mtime = None;
    }

    /// 记下某个文件的内容标签。
    pub fn store_content_tags(&mut self, file_name: &str, tags: &[String], size: u64, mtime: u64) {
        if let Some(facts) = self.old_version_mut(file_name) {
            facts.size = Some(size);
            facts.mtime = Some(mtime);
            facts.content_tags = tags.to_vec();
            facts.content_tags_v = Some(crate::content_tags::VERSION);
            return;
        }
        self.content_tags = tags.to_vec();
        self.content_tags_v = Some(crate::content_tags::VERSION);
        self.content_tags_size = Some(size);
        self.content_tags_mtime = Some(mtime);
    }

    /// 记下某个文件的质检结论（同样按文件路由：当前版写顶层，旧版写它那条）。
    ///
    /// 校验那趟本来就开着 vpk，质检只多走一遍内存里的条目表，索性一起算掉，
    /// 省得用户回头再点一次「质检」把同一个包重读一遍。
    pub fn store_qc(
        &mut self,
        file_name: &str,
        report: &crate::qc::QcReport,
        size: u64,
        mtime: u64,
    ) {
        if let Some(facts) = self.old_version_mut(file_name) {
            facts.size = Some(size);
            facts.mtime = Some(mtime);
            facts.qc = Some(report.clone());
            return;
        }
        self.qc = Some(report.clone());
        self.qc_size = Some(size);
        self.qc_mtime = Some(mtime);
    }

    /// 把顶层这套「当前版本的事实」抄一份给刚改名出来的旧版。
    ///
    /// 更新 MOD 时旧文件只是改名（`<id>.vpk` → `<id>_v1.vpk`），内容一字未动，
    /// 已经算过的 sha1 / 拆包分析对这份旧版照样成立。不抄的话，用户下次打开旧版
    /// 详情就得把整包重读一遍，几 GB 的整合包要等好几秒。
    pub fn hand_off_current_to(&mut self, old_name: &str, size: u64, mtime: u64) {
        // 每项都要过一遍基线：顶层那几项是在不同时刻算的，可能有一项已经是更早
        // 那份内容的结果。抄的时候按项核对，对不上的宁可空着让它重算，也不要
        // 把旧数字当成新文件的事实贴上去。
        let stamp_ok = |cached_size: Option<u64>, cached_mtime: Option<u64>| {
            cached_size == Some(size) && cached_mtime == Some(mtime)
        };
        let sha1 = stamp_ok(self.sha1_size, self.sha1_mtime)
            .then(|| self.sha1.clone())
            .flatten()
            .filter(|h| !h.is_empty());
        let analysis = stamp_ok(self.analysis_size, self.analysis_mtime)
            .then(|| self.analysis.clone())
            .flatten();
        let tags = stamp_ok(self.content_tags_size, self.content_tags_mtime)
            .then(|| self.content_tags.clone())
            .filter(|t: &Vec<String>| !t.is_empty());
        let qc = stamp_ok(self.qc_size, self.qc_mtime)
            .then(|| self.qc.clone())
            .flatten()
            .filter(|report| report.is_current());
        // 包内清单和文件数是校验那趟跟 sha1 一起写的，同样按 sha1 的基线判断
        let verified = stamp_ok(self.sha1_size, self.sha1_mtime);
        let detail = stamp_ok(self.detail_size, self.detail_mtime)
            .then(|| self.detail.clone())
            .flatten();
        let facts = FileFacts {
            size: Some(size),
            mtime: Some(mtime),
            sha1,
            file_count: verified.then_some(self.file_count).flatten(),
            files: if verified {
                self.files.clone()
            } else {
                Vec::new()
            },
            analysis,
            qc,
            content_tags: tags.unwrap_or_default(),
            content_tags_v: if stamp_ok(self.content_tags_size, self.content_tags_mtime) {
                self.content_tags_v
            } else {
                None
            },
            detail,
        };
        // 除了「有没有算过」以外什么都没带：那就别留一条空壳
        if facts.sha1.is_none()
            && facts.file_count.is_none()
            && facts.files.is_empty()
            && facts.analysis.is_none()
            && facts.qc.is_none()
            && facts.content_tags.is_empty()
        {
            return;
        }
        self.old_versions.insert(file_key(old_name), facts);
    }

    /// 删掉一个旧版文件之后，把它这条记录也去掉。
    pub fn forget_file(&mut self, file_name: &str) -> bool {
        if is_current_version(file_name) {
            return false;
        }
        self.old_versions.remove(&file_key(file_name)).is_some()
    }
}

/// 拆出标题末尾的版本号：返回 `(版本号之前的部分, 版本号本身)`。
///
/// 只认 `v` / `V` 开头、后接点分数字并且贴着标题末尾的写法：
/// `Dead Man v1.5` → `("Dead Man ", "v1.5")`，`某模组 V2.0.1` → `("某模组 ", "V2.0.1")`。
/// `Left 4 Dead 2` 这种结尾光秃秃的数字不算（没有 `v` 前缀）；
/// `Lv5` 也不算（`v` 前面是字母，不是一个独立词）。
fn split_version_suffix(title: &str) -> Option<(&str, &str)> {
    let text = title.trim_end();
    let bytes = text.as_bytes();
    if bytes.is_empty() || !bytes[bytes.len() - 1].is_ascii_digit() {
        return None;
    }
    // 往回吃数字和小数点
    let mut i = bytes.len();
    while i > 0 && (bytes[i - 1].is_ascii_digit() || bytes[i - 1] == b'.') {
        i -= 1;
    }
    if i == bytes.len() {
        return None;
    }
    // 数字段不能以点开头（`v.5`）——虽然不太可能，别把奇怪的后缀当版本
    if bytes[i] == b'.' {
        return None;
    }
    // `v` 和数字之间允许一个空格（`v 1.5`）
    let mut j = i;
    while j > 0 && bytes[j - 1] == b' ' {
        j -= 1;
    }
    if j == 0 || !matches!(bytes[j - 1], b'v' | b'V') {
        return None;
    }
    let vpos = j - 1;
    // `v` 前不能紧挨着英文字母/数字（`Lv5` / `v2v3` 都不算）
    if vpos > 0 && bytes[vpos - 1].is_ascii_alphanumeric() {
        return None;
    }
    Some((&text[..vpos], &text[vpos..]))
}

/// 让中文标题末尾的版本号跟原文标题同步。
///
/// Steam 工坊页的中文标题是翻译过来的，作者把原文标题改成 `Dead Man v1.5` 后，
/// 简体中文页往往还停在 `“僵”死之人 v1.3`（抓到的 `cnTitle` 就是这个旧值）。
/// 原文标题是作者亲手维护的，版本号以它为准：两边都带末尾版本号且不一致时，
/// 只把中文标题末尾那一截换成原文的，翻译名本身不动。
///
/// 任一边没有可识别的版本号就原样返回，不猜、不追加。
pub fn sync_cn_title_version(title: &str, cn_title: &str) -> String {
    let cn = cn_title.trim();
    if cn.is_empty() {
        return String::new();
    }
    let Some((_, version)) = split_version_suffix(title) else {
        return cn.to_string();
    };
    let Some((cn_head, cn_version)) = split_version_suffix(cn) else {
        return cn.to_string();
    };
    if cn_version.eq_ignore_ascii_case(version) {
        return cn.to_string();
    }
    format!("{cn_head}{version}")
}

impl FolderMeta {
    /// 用工坊解析结果补齐缺的字段（已有值不覆盖）。
    ///
    /// 走「补」而不是「盖」：`meta.json` 里可能已经有人工修正或更可信的值
    /// （比如封面实际落盘的文件名），解析结果只填空。
    pub fn fill_workshop(&mut self, item: &crate::workshop::WorkshopItem) {
        if self.workshop_id.as_deref().unwrap_or("").trim().is_empty() {
            self.workshop_id = Some(item.id.clone());
        }
        if self.title.as_deref().unwrap_or("").trim().is_empty() && !item.title.trim().is_empty() {
            self.title = Some(item.title.clone());
        }
        // 中文标题单独存一份：原文和译文都要留着，界面按设置挑
        if self.cn_title.as_deref().unwrap_or("").trim().is_empty() {
            if let Some(title) = item.cn_title.as_deref().map(str::trim) {
                if !title.is_empty() {
                    self.cn_title = Some(title.to_string());
                }
            }
        }
        // 工坊中文页的标题比原文标题慢一拍（版本号还停在旧版）：以原文为准同步末尾版本号
        if let Some(cn) = self.cn_title.as_deref() {
            let synced = sync_cn_title_version(self.title.as_deref().unwrap_or(""), cn);
            if synced != cn {
                self.cn_title = Some(synced);
            }
        }
        // 作者存 id；昵称单独一份，别把昵称写进 author
        if self.author.as_deref().unwrap_or("").trim().is_empty()
            && !item.author_steam_id.is_empty()
        {
            self.author = Some(item.author_steam_id.clone());
        }
        if self.author_name.as_deref().unwrap_or("").trim().is_empty() {
            if let Some(name) = item.author_name.as_deref().map(str::trim) {
                if !name.is_empty() {
                    self.author_name = Some(name.to_string());
                }
            }
        }
        if self.published_at.is_none() && item.time_created > 0 {
            self.published_at = Some(item.time_created);
        }
        if self.description.as_deref().unwrap_or("").trim().is_empty()
            && !item.description.trim().is_empty()
        {
            self.description = Some(item.description.clone());
        }
        // 中文简介（网页那份）也一起落盘：`description` 是接口原文，作者常常
        // 直接写英文；两份并存，界面按设置挑。抓不到网页就跳过，不留空字段。
        if self.desc.as_deref().unwrap_or("").trim().is_empty() {
            if let Some(cn) = item
                .cn_description
                .as_deref()
                .map(str::trim)
                .filter(|d| !d.is_empty())
            {
                self.desc = Some(cn.to_string());
                self.desc_segs = item.cn_description_segments.clone();
                self.desc_at = Some(now_millis());
            }
        }
        for tag in &item.tags {
            let tag = tag.trim();
            if !tag.is_empty() && !self.tags.iter().any(|t| t.eq_ignore_ascii_case(tag)) {
                self.tags.push(tag.to_string());
            }
        }
        if self.filename.is_none() {
            self.filename = item.filename.clone();
        }
        if self.file_size.is_none() {
            self.file_size = Some(item.file_size).filter(|v| *v > 0);
        }
        if self.file_url.is_none() {
            self.file_url = item.file_url.clone();
        }
        if self.preview_url.is_none() {
            self.preview_url = item.preview_url.clone();
        }
        if self.subscriptions.is_none() {
            self.subscriptions = Some(item.subscriptions);
        }
        if self.favorited.is_none() {
            self.favorited = Some(item.favorited);
        }
        if self.lifetime_subscriptions.is_none() {
            self.lifetime_subscriptions = Some(item.lifetime_subscriptions);
        }
        if self.lifetime_favorited.is_none() {
            self.lifetime_favorited = Some(item.lifetime_favorited);
        }
        if self.views.is_none() {
            self.views = Some(item.views);
        }
        if self.rating.is_none() {
            self.rating = item.rating;
        }
        if self.rating_count.is_none() {
            self.rating_count = item.rating_count;
        }
        if self.workshop_updated.is_none() {
            self.workshop_updated = Some(item.time_updated).filter(|v| *v > 0);
        }
        // 前置关系：抓到了就存下来（可能比上次多/少，直接覆盖）。
        // 空数组不写，避免这次没抓到网页就把已有的依赖抹掉。
        if !item.required_items.is_empty() {
            self.required_items = item.required_items.clone();
        }
    }

    /// 用工坊最新解析结果**刷新**这份 meta（「校验」用）。
    ///
    /// 和 [`fill_workshop`] 的「只填空」不同，这里会把工坊那边说了算的东西盖掉：
    /// 标题（作者可能改过）、作者、发布时间、简介、内容直链、体积、订阅/收藏/浏览数。
    /// 标签取并集——作者删掉的标签留着不算错，比误删用户看得见的分类安全。
    ///
    /// 本地的东西一概不动：`cover`（真正落盘的文件名）、`addedAt`、`sha1*`（调用方算完
    /// 再写）、`workshopUpdated`（基线由调用方按「发现新版就不推进基线」的规矩处理）。
    pub fn refresh_workshop(&mut self, item: &crate::workshop::WorkshopItem) {
        if self.workshop_id.as_deref().unwrap_or("").trim().is_empty() {
            self.workshop_id = Some(item.id.clone());
        }
        if !item.title.trim().is_empty() {
            self.title = Some(item.title.trim().to_string());
        }
        // 接口/网页这次带了中文标题就一并刷新（只有空值时不覆盖，保留上次抓到的）
        if let Some(cn) = item
            .cn_title
            .as_deref()
            .map(str::trim)
            .filter(|cn| !cn.is_empty())
        {
            self.cn_title = Some(cn.to_string());
        }
        // 标题改了（多半是作者升了版本），中文标题末尾的版本号跟着原文走
        if let Some(cn) = self.cn_title.as_deref() {
            let synced = sync_cn_title_version(self.title.as_deref().unwrap_or(""), cn);
            if synced != cn {
                self.cn_title = Some(synced);
            }
        }
        if !item.author_steam_id.trim().is_empty() {
            self.author = Some(item.author_steam_id.trim().to_string());
        }
        if let Some(name) = item.author_name.as_deref().map(str::trim) {
            if !name.is_empty() {
                self.author_name = Some(name.to_string());
            }
        }
        if item.time_created > 0 {
            self.published_at = Some(item.time_created);
        }
        if !item.description.trim().is_empty() {
            self.description = Some(item.description.clone());
        }
        for tag in &item.tags {
            let tag = tag.trim();
            if !tag.is_empty() && !self.tags.iter().any(|t| t.eq_ignore_ascii_case(tag)) {
                self.tags.push(tag.to_string());
            }
        }
        // 下面这几项跟着「内容」走：换版本时 CDN 直链里的 sha 会变，体积也会变，
        // 只补空会让它们永远停在第一次下载时的值。
        if item.filename.is_some() {
            self.filename = item.filename.clone();
        }
        if item.file_size > 0 {
            self.file_size = Some(item.file_size);
        }
        if item.file_url.is_some() {
            self.file_url = item.file_url.clone();
        }
        if item.preview_url.is_some() {
            self.preview_url = item.preview_url.clone();
        }
        // 统计数字本身就是「某一刻的快照」，校验的意义就是刷新它们；
        // 接口这次没给（0）才不动，免得把真实数据洗成 0。
        for (slot, value) in [
            (&mut self.subscriptions, item.subscriptions),
            (&mut self.favorited, item.favorited),
            (
                &mut self.lifetime_subscriptions,
                item.lifetime_subscriptions,
            ),
            (&mut self.lifetime_favorited, item.lifetime_favorited),
            (&mut self.views, item.views),
        ] {
            if value > 0 {
                *slot = Some(value);
            }
        }
        // 评分来自工坊网页，抓不到就是 `None`：这次没抓到（网络差 / 页面变了）
        // 保持原值，别把上次抓到的评分洗掉。
        if item.rating.is_some() {
            self.rating = item.rating;
        }
        if item.rating_count.is_some() {
            self.rating_count = item.rating_count;
        }
        // 前置也会被作者改（加了新依赖 / 去掉旧的），刷新时以工坊为准；
        // 这次没抓到网页就保持原值，别把已有依赖洗空。
        if !item.required_items.is_empty() {
            self.required_items = item.required_items.clone();
        }
    }
}

/// 把 `meta.json` 里的作者信息翻成**界面上能显示的那一行**。
///
/// 工坊入库时 `author` 存的是 SteamID64（昵称会改、id 不会），昵称在库内
/// `.saferoom/author-cache.json` 里按作者 id 反查。三级顺序：
/// 缓存里的昵称（最新）→ `meta.json` 里的昵称快照 → **SteamID 本身**。
/// 最后那级是「昵称从来没抓到过」的情形：显示 `SteamID 7656119…`，
/// 点进 community 就能找到人，比留空写「未知」有用。
///
/// 早期版本往 `author` 里写的就是昵称：不是纯数字就当昵称直接用，老库不用迁移。
fn author_from_meta(meta: &FolderMeta) -> Option<String> {
    let raw = meta.author.as_deref().map(str::trim).unwrap_or("");
    let snapshot = meta
        .author_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string());
    if raw.is_empty() {
        return snapshot;
    }
    if raw.chars().all(|c| c.is_ascii_digit()) {
        return crate::authors::name(raw)
            .or(snapshot)
            .or_else(|| Some(raw.to_string()));
    }
    Some(raw.to_string())
}

/// 读 `<vpk 所在目录>/meta.json`；没有或格式不对都当没有。
pub fn read_folder_meta(vpk_path: &Path) -> Option<FolderMeta> {
    let dir = vpk_path.parent()?;
    let text = std::fs::read_to_string(dir.join(FOLDER_META)).ok()?;
    let text = text.trim_start_matches('\u{feff}');
    match serde_json::from_str::<FolderMeta>(text) {
        Ok(meta) => Some(meta),
        Err(err) => {
            // 解析不出来时调用方会拿 `default()` 继续，随后那次写盘就把原文件整个盖掉
            // ——工坊 id、标题、简介全没了（「怎么变成本地导入了」就是这么来的）。
            // 至少先留一份原始副本，出问题还能捞回来。
            let stamp = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis())
                .unwrap_or(0);
            let backup = dir.join(format!("{FOLDER_META}.bad-{stamp}"));
            let _ = std::fs::copy(dir.join(FOLDER_META), &backup);
            crate::logs::warn(
                "meta",
                format!(
                    "{} 解析失败（{err}），已备份为 {}",
                    dir.join(FOLDER_META).display(),
                    backup.display()
                ),
            );
            None
        }
    }
}

/// vpk 所在的目录是不是「大家共用」的：库根本身，以及游戏库的 `workshop/`。
///
/// 只有**独占文件夹**的 MOD（自建库 `<id>/<id>.vpk`）才该写自己的 `meta.json`。
/// 游戏库的 `workshop/` 是 Steam 所有工坊物品共用的，往里写等于全库一份；
/// 库根更不用说。
pub fn is_shared_addons_dir(dir: &Path, mods_dir: &Path) -> bool {
    dir == mods_dir || dir == mods_dir.join("workshop")
}

/// 写 `<vpk 所在目录>/meta.json`（先写临时文件再改名，避免写一半断电留下半个 JSON）。
pub fn write_folder_meta(vpk_path: &Path, meta: &FolderMeta) -> AppResult<()> {
    let dir = vpk_path
        .parent()
        .ok_or_else(|| AppError::other("找不到 MOD 所在目录"))?;
    let text = serde_json::to_string_pretty(meta)
        .map_err(|e| AppError::other(format!("序列化 meta.json 失败: {e}")))?;
    let target = dir.join(FOLDER_META);
    let tmp = dir.join(format!("{FOLDER_META}.tmp"));
    std::fs::write(&tmp, text).map_err(|e| AppError::other(format!("写 meta.json 失败: {e}")))?;
    if target.exists() {
        let _ = std::fs::remove_file(&target);
    }
    std::fs::rename(&tmp, &target).map_err(|e| AppError::other(format!("替换 meta.json 失败: {e}")))
}

/// **批量迁移专用**的写法：直接覆盖，不建临时文件、不先删原文件。
///
/// [`write_folder_meta`] 走的是「写 tmp → 删旧 → 改名」，一次迁移要重写上千个
/// `meta.json`，三个文件操作在三方杀软（360 / Defender 实时防护）眼皮底下会被
/// 放大成秒级 —— 实测 1378 个文件跑了半小时还没完，还留下 `.tmp` 残骸
/// （删旧失败 → 改名失败）。这份数据坏了顶多重新解析一次，不值得为它付原子性的代价。
pub fn write_folder_meta_in_place(vpk_path: &Path, meta: &FolderMeta) -> AppResult<()> {
    let dir = vpk_path
        .parent()
        .ok_or_else(|| AppError::other("找不到 MOD 所在目录"))?;
    let text = serde_json::to_string_pretty(meta)
        .map_err(|e| AppError::other(format!("序列化 meta.json 失败: {e}")))?;
    let target = dir.join(FOLDER_META);
    // 这台机器上（360 实时防护 + 机械盘）**直接覆盖已有文件会被拦**：
    // `fs::write(目标)` 必报 `os error 5 拒绝访问`，但「建新文件」和「改名覆盖」都放行。
    // 所以写 `.new` 再改名——注意不要先删旧文件：删完改名失败就真把 meta 弄丢了。
    let tmp = dir.join(format!("{FOLDER_META}.new"));
    let mut last: Option<std::io::Error> = None;
    for attempt in 0..4 {
        if let Err(err) = std::fs::write(&tmp, &text) {
            last = Some(err);
        } else {
            match std::fs::rename(&tmp, &target) {
                Ok(()) => return Ok(()),
                Err(err) => last = Some(err),
            }
        }
        if attempt < 3 {
            std::thread::sleep(std::time::Duration::from_millis(80));
        }
    }
    let _ = std::fs::remove_file(&tmp);
    Err(AppError::other(format!(
        "写 meta.json 失败: {}",
        last.map(|e| e.to_string()).unwrap_or_default()
    )))
}

/// 从 `<vpk 所在目录>/meta.json` 取拆包分析；文件状态对不上就返回 `None`。
///
/// 详情接口已经改成一次读完所有缓存；这里只留给单元测试单独验证分析缓存的基线判断。
#[cfg(test)]
pub fn analysis_fresh_from(vpk_path: &Path, size: u64, mtime: u64) -> Option<ModAnalysis> {
    let meta = read_folder_meta(vpk_path)?;
    if let Some(name) = vpk_path.file_name().and_then(|n| n.to_str()) {
        if let Some(facts) = meta.old_version(name, size, mtime) {
            return facts.analysis.clone();
        }
        if !is_current_version(name) {
            return None;
        }
    }
    if meta.analysis_size == Some(size) && meta.analysis_mtime == Some(mtime) {
        meta.analysis
    } else {
        None
    }
}

/// 一次读完 `meta.json`，挑出详情接口能复用的分析 / 质检 / 详情字段。
///
/// 三份缓存各自带自己的 size + mtime 基线；只复用对得上的那些。缺哪份就让
/// `read_detail_cached` 打开 VPK 补算，但这里读到的 `meta` 会一路传下去，
/// 不再为了同一份文件重复解析几 MB 的 JSON。
pub fn detail_caches_fresh_from(vpk_path: &Path, size: u64, mtime: u64) -> Option<DetailCaches> {
    let meta = read_folder_meta(vpk_path)?;

    if let Some(name) = vpk_path.file_name().and_then(|n| n.to_str()) {
        if !is_current_version(name) {
            let facts = meta.old_version(name, size, mtime)?;
            return Some(DetailCaches {
                analysis: facts.analysis.clone(),
                qc: facts.qc.clone().filter(|r| r.is_current()),
                detail: facts.detail.clone(),
                meta,
            });
        }
    }

    let analysis = if meta.analysis_size == Some(size) && meta.analysis_mtime == Some(mtime) {
        meta.analysis.clone()
    } else {
        None
    };
    let qc = if meta.qc_size == Some(size) && meta.qc_mtime == Some(mtime) {
        meta.qc.clone().filter(|r| r.is_current())
    } else {
        None
    };
    let detail = if meta.detail_size == Some(size) && meta.detail_mtime == Some(mtime) {
        meta.detail.clone()
    } else {
        None
    };

    Some(DetailCaches {
        analysis,
        qc,
        detail,
        meta,
    })
}

/// 把详情缓存（addoninfo / 地图信息）写进 `<vpk 所在目录>/meta.json`。
///
/// 返回是否真的写了（平铺在库根的 vpk 没有自己的 meta.json，直接跳过）。
pub fn store_detail_cache(
    vpk_path: &Path,
    mods_dir: &Path,
    cache: &DetailCache,
    size: u64,
    mtime: u64,
) -> bool {
    let Some(dir) = vpk_path.parent() else {
        return false;
    };
    if is_shared_addons_dir(dir, mods_dir) {
        return false;
    }
    let mut meta = read_folder_meta(vpk_path).unwrap_or_default();
    let name = vpk_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default();
    if let Some(facts) = meta.old_version_mut(name) {
        facts.size = Some(size);
        facts.mtime = Some(mtime);
        facts.detail = Some(cache.clone());
    } else {
        meta.detail = Some(cache.clone());
        meta.detail_size = Some(size);
        meta.detail_mtime = Some(mtime);
    }
    write_folder_meta(vpk_path, &meta).is_ok()
}

/// 把拆包分析写进 `<vpk 所在目录>/meta.json`，同时记下当时的文件状态作为缓存基线。
///
/// **只对「有自己的文件夹」的 MOD 调用**：平铺在库根的 vpk（游戏库）父目录就是
/// 整个库，写进去等于全库共用一份 `meta.json`，那种情况直接跳过。
pub fn write_folder_analysis(
    vpk_path: &Path,
    analysis: &ModAnalysis,
    size: u64,
    mtime: u64,
) -> AppResult<()> {
    let mut meta = read_folder_meta(vpk_path).unwrap_or_default();
    let name = vpk_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default()
        .to_string();
    if let Some(facts) = meta.old_version_mut(&name) {
        // 旧版：整条事实共用一对基线，顺便把文件数一起写上
        facts.size = Some(size);
        facts.mtime = Some(mtime);
        facts.analysis = Some(analysis.clone());
        facts.file_count = Some(analysis.file_count);
        return write_folder_meta(vpk_path, &meta);
    }
    meta.analysis = Some(analysis.clone());
    meta.analysis_size = Some(size);
    meta.analysis_mtime = Some(mtime);
    // 顺手把文件数补上：分析刚数过，面板「文件」格就不用再开一次 vpk
    meta.file_count = Some(analysis.file_count);
    write_folder_meta(vpk_path, &meta)
}

/// 从 `<vpk 所在目录>/meta.json` 取内容标签；版本或文件状态对不上就返回 `None`。
///
/// 和拆包分析同一个规矩：算它时看到的 size + mtime 必须和现在完全一致。内容标签
/// 是按包内结构推出来的，「vpk 被换成另一个版本、标签还留在 meta.json 里」比空着
/// 更容易误导人（比如把枪械包标成地图）。
pub fn content_tags_fresh_from(
    meta: &FolderMeta,
    file_name: &str,
    size: u64,
    mtime: u64,
) -> Option<Vec<String>> {
    if !is_current_version(file_name) {
        // 旧版：用自己的那份，版本号对得上才算
        let facts = meta.old_version(file_name, size, mtime)?;
        if facts.content_tags_v != Some(crate::content_tags::VERSION) {
            return None;
        }
        return (!facts.content_tags.is_empty()).then(|| facts.content_tags.clone());
    }
    if meta.content_tags_v != Some(crate::content_tags::VERSION) {
        return None;
    }
    if meta.content_tags_size != Some(size) || meta.content_tags_mtime != Some(mtime) {
        return None;
    }
    if meta.content_tags.is_empty() {
        return None;
    }
    Some(meta.content_tags.clone())
}

/// 把内容标签写进 `<vpk 所在目录>/meta.json`，同时记下文件状态作为缓存基线。
///
/// **只对「有自己的文件夹」的 MOD 调用**（游戏库平铺的 vpk 走库级 `scan-cache.json`）。
/// 内容没变就一个字节也不写：`meta.json` 的 mtime 一动，扫描缓存里那条记录就作废，
/// 下次扫描要为它重新开一遍 vpk。
pub fn write_folder_content_tags(
    vpk_path: &Path,
    tags: &[String],
    size: u64,
    mtime: u64,
) -> AppResult<()> {
    let mut meta = read_folder_meta(vpk_path).unwrap_or_default();
    let name = vpk_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default()
        .to_string();
    if let Some(facts) = meta.old_version_mut(&name) {
        facts.size = Some(size);
        facts.mtime = Some(mtime);
        facts.content_tags = tags.to_vec();
        facts.content_tags_v = Some(crate::content_tags::VERSION);
        return write_folder_meta(vpk_path, &meta);
    }
    meta.content_tags = tags.to_vec();
    meta.content_tags_v = Some(crate::content_tags::VERSION);
    meta.content_tags_size = Some(size);
    meta.content_tags_mtime = Some(mtime);
    write_folder_meta(vpk_path, &meta)
}

/// MOD 自己的封面文件（和 vpk 并列）。
///
/// 封面口径统一成「**从创意工坊下载存下来的那张**」，候选顺序：
/// ① `meta.json` 的 `cover` 记录的文件名（下载 / 校验时真正落盘的那个）
/// ② 工坊 id → `<id>.<ext>`（Steam 自己下工坊物品就是这个命名）
/// ③ `<vpk 同名>.<ext>` / `<文件夹同名>.<ext>`
///
/// 老式的 `addonimage.*`（我们自己早期从 vpk 抽出来的）**只对本地 MOD 生效**：
/// 工坊 MOD 一律用下载图，免得同一个库里两种画风混着。
fn cover_candidates(vpk_path: &Path, meta: Option<&FolderMeta>) -> Vec<String> {
    let workshop_id = meta
        .and_then(|m| m.workshop_id.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let mut names: Vec<String> = Vec::new();

    if let Some(name) = meta.and_then(|m| m.cover.as_deref()) {
        let name = name.trim();
        // `addonimage.*` 是早期从 vpk 抽出来的那张图：工坊 MOD 不再认它，
        // 否则库里会一半工坊原图、一半包内图，画质和构图都不一样。
        let legacy = name.to_ascii_lowercase().starts_with("addonimage.");
        let usable = !legacy || workshop_id.is_none();
        // 只认同目录下的文件名：`cover` 是历史字段，别让它变成路径穿越的入口
        if usable
            && !name.is_empty()
            && !name.contains('/')
            && !name.contains('\\')
            && !name.contains("..")
        {
            names.push(name.to_string());
        }
    }

    let mut stems: Vec<&str> = Vec::new();
    if let Some(id) = workshop_id {
        stems.push(id);
    }
    if let Some(stem) = vpk_path.file_stem().and_then(|s| s.to_str()) {
        stems.push(stem);
    }
    if let Some(dir) = vpk_path
        .parent()
        .and_then(|d| d.file_name())
        .and_then(|s| s.to_str())
    {
        stems.push(dir);
    }
    for stem in stems {
        for ext in crate::workshop::COVER_EXTS {
            let name = format!("{stem}.{ext}");
            if !names.contains(&name) {
                names.push(name);
            }
        }
    }

    // 工坊 MOD 到此为止：不再拿包内 addonimage 顶替
    if workshop_id.is_none() {
        names.extend(IMAGE_CANDIDATES.iter().map(|n| n.to_string()));
    }
    names
}

/// 三种命名都认：`addonimage.*`（我们下载时写的）、`<vpk 同名>.jpg`
/// （L4D2 自己下载工坊物品就是这样存的）、`<文件夹同名>.*`（按 MOD id 命名），
/// 都不存在才回落到 vpk 内部。
pub fn cover_path(vpk_path: &Path) -> Option<PathBuf> {
    cover_path_with(vpk_path, None)
}

/// 已有 `meta.json` 时走这条：省掉一次重复读盘，也能按工坊 id 排出正确优先级。
pub fn cover_path_with(vpk_path: &Path, meta: Option<&FolderMeta>) -> Option<PathBuf> {
    let dir = vpk_path.parent()?;
    cover_candidates(vpk_path, meta)
        .into_iter()
        .map(|name| dir.join(name))
        .find(|path| path.is_file())
}

/// 也要 `Deserialize`：扫描缓存（`.saferoom/scan-cache.json`）把整个条目存下来，
/// 下次文件没变就直接复用，不再重新打开 VPK 解析 addoninfo。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ModEntry {
    /// 相对 addons 目录的路径（正斜杠），同时是 addonlist.txt 里的键
    pub file_name: String,
    pub abs_path: String,
    pub title: String,
    /// 用户自定义名称（存在 `<MOD>/meta.json`），空表示用 `title`
    pub custom_title: Option<String>,
    /// 从创意工坊下载时记录的物品 id
    pub workshop_id: Option<String>,
    /// 工坊上的物品标题（原文，下载时记下来，vpk 里没有这个信息）
    pub workshop_title: Option<String>,
    /// 这件物品的前置 MOD（工坊页「必需物品」），下载时存进 meta.json。
    /// 详情面板用它显示「依赖」，并按 id 在库里查每一件是否已下载。
    #[serde(default)]
    pub required_items: Vec<crate::workshop::RequiredItem>,
    /// 工坊网页的中文标题（抓不到为 None）。界面按设置挑 `workshopTitle` / 这一份
    pub cn_title: Option<String>,
    /// 工坊发布时间（毫秒），只有工坊来源的 MOD 才有
    pub published_at: Option<u64>,
    /// 工坊页上的简介（作者主要维护的那份，可能比 addoninfo 里的新）
    pub workshop_description: Option<String>,
    /// 加载优先级序号（0 最高），未登记为 None
    pub priority_rank: Option<usize>,
    /// 拆包分析结果（点开详情时才生成并缓存）
    pub analysis: Option<ModAnalysis>,
    /// 包内文件数的轻量缓存：直接从自己的 meta.json 读，不为它开 vpk。
    ///
    /// 列表扫描时就带上，详情面板「文件」格打开第一帧即可显示，不必等
    /// `mod_detail` 回来（那怕走缓存也有几十毫秒，会闪一下「读取中」骨架屏）。
    /// 完整的 analysis 仍然是点开详情才算——这里只要这一个数字。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_count: Option<usize>,
    /// 工坊接口给的包文件名（可能带作者自己的子目录）。
    /// 和 `file_name`（库内相对路径）不是一回事；详情面板「工坊文件」格第一帧就要它。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filename: Option<String>,
    /// 工坊内容直链 / 预览图地址：同样在扫描时从 meta.json 带出来，
    /// 面板打开即可显示「内容直链 / 预览图」两格，不必等 `loadMeta` 那两次 IPC。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preview_url: Option<String>,
    /// 工坊简介：网页中文原文 + 它的带链接分段。
    ///
    /// 面板「简介」第一帧就要显示工坊那份，不能先闪一下 addoninfo、等
    /// `loadMeta` 两次 IPC 回来再跳成工坊简介。扫描时 `read_folder_meta`
    /// 已经把整份 meta.json 读进内存，这里顺手带出，不多读一次盘。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub desc: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub desc_segs: Vec<crate::workshop::DescSeg>,
    /// 质检结论的精简版（列表打「无效」标、按有效性筛选都只看它）。
    /// 完整报告在 MOD 自己的 `meta.json` 里，详情页再取。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub qc: Option<crate::qc::QcSummary>,
    pub author: Option<String>,
    pub version: Option<String>,
    pub tags: Vec<String>,
    /// 按包内文件结构算出来的内容标签（地图 / 音效 / 幸存者贴图 …）。
    /// 和 `tags`（作者填的工坊标签）是两套，界面上按设置里选的来源显示。
    #[serde(default)]
    pub content_tags: Vec<String>,
    /// 列表用的简介（已截断）
    pub description: Option<String>,
    pub enabled: bool,
    pub size_bytes: u64,
    pub modified_at: u64,
    pub has_image: bool,
    pub is_workshop: bool,
    /// vpk 头能否正常解析；损坏文件也不隐藏，只是禁用操作
    pub valid: bool,
    pub parse_error: Option<String>,
    /// VPK 内容的 sha1（身份标识）。只在有缓存时才有值，缺的由 `mods_sha1` 命令补算
    pub sha1: Option<String>,
    /// 工坊最后更新时间（毫秒），检查更新用
    pub workshop_updated: Option<u64>,
    /// 所属合集的 id（一个 VPK 最多一个合集，见 `groups.rs`）
    pub group_id: Option<String>,
    /// 同一组「基名」的 VPK 个数（含自己）。>1 表示库里有多份，界面打「多」标识
    pub versions: u32,
    /// 多版本里**选中的那一份**（文件名小写、只留文件名；同组的几条拿到的是同一个值）。
    ///
    /// 选中的这份就是「启用时推给游戏的那一份」——同一份 MOD 新旧版并存时，游戏里
    /// 只该有一份。没选过就是 `None`，界面按「当前版本 > 最新那版」回退。单份的
    /// MOD 上没意义，恒为 `None`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_version: Option<String>,
    /// 非 VPK 但识别为压缩包时的格式（`zip` / `7z` / `rar` …）。
    /// 这种条目只在 MOD 列表里做下载存档展示，不能启用、不能推送进游戏。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub archive: Option<String>,
}

/// 拆包分析：不真正解压，只读目录树统计。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ModAnalysis {
    pub file_count: usize,
    /// 解包后的总字节数
    pub total_bytes: u64,
    /// vpk 里实际占用的字节数
    pub stored_bytes: u64,
    pub vpk_version: u32,
    pub top_dirs: Vec<DirCount>,
    pub analyzed_at: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DirCount {
    pub dir: String,
    pub files: usize,
    pub bytes: u64,
}

#[derive(Debug, Clone, Default)]
pub struct AddonMeta {
    pub title: Option<String>,
    pub author: Option<String>,
    pub version: Option<String>,
    pub tags: Vec<String>,
    pub description: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanResult {
    /// 这次扫描的是哪个库
    pub library_id: String,
    pub library_name: String,
    /// `game` / `folder`
    pub library_kind: String,
    pub mods_dir: String,
    pub mods: Vec<ModEntry>,
    pub warnings: Vec<String>,
    pub scanned_at: u64,
    pub elapsed_ms: u64,
    pub enabled_count: usize,
    pub total_size: u64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModDetail {
    pub entry: ModEntry,
    pub description: String,
    pub addon_info_raw: String,
    pub vpk_version: Option<u32>,
    pub file_count: usize,
    /// 拆包分析（点开详情时顺带算一次，之后用库内缓存）
    pub analysis: Option<ModAnalysis>,
    /// 地图信息（战役标题 / 关卡表 / 支持的模式）；不是地图包时为 None
    pub map_info: Option<crate::l4d2::mapinfo::MapInfo>,
    /// 质检报告。详情本来就要打开 vpk 目录树，判定只是把这棵树再遍历一遍，
    /// 不多读一次盘——所以「打开详情」就等于顺手做了一次质检。
    pub qc: Option<crate::qc::QcReport>,
}

/// 收集库目录下的 vpk：顶层 + 一层子目录。
///
/// 一层子目录是两种布局共用的：游戏库的 `workshop/<id>.vpk`，自建库按 MOD 分文件夹的
/// `<id>/<id>.vpk`。再深就不扫了——游戏本身也不认更深的结构。
pub fn list_vpks(addons_dir: &Path) -> Vec<(String, PathBuf)> {
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir(addons_dir) else {
        return out;
    };
    let mut subdirs: Vec<(String, PathBuf)> = Vec::new();
    for entry in entries.flatten() {
        let Some(name) = entry.file_name().to_str().map(str::to_string) else {
            continue;
        };
        // `.saferoom` 之类的隐藏项直接跳过（目录里不会有 vpk，文件也不是 MOD）
        if name.starts_with('.') {
            continue;
        }
        match entry_kind(&entry) {
            Some(true) => {
                if name.to_ascii_lowercase().ends_with(".vpk") {
                    out.push((name, entry.path()));
                }
            }
            Some(false) => subdirs.push((name, entry.path())),
            None => {}
        }
    }
    // 一层子目录：游戏库的 `workshop/<id>.vpk`、自建库按 MOD 分的 `<id>/<id>.vpk`。
    // 各目录互不相干，分给几个线程并发枚举——几千个文件夹在机械盘 / 实时扫描下
    // 逐个 read_dir 要好几秒，并发能让这段时间塌下来。
    let workers = std::thread::available_parallelism()
        .map(|n| n.get().min(8))
        .unwrap_or(1)
        .min(subdirs.len().max(1));
    if workers <= 1 {
        for (dir_name, path) in &subdirs {
            collect_vpks(path, &format!("{dir_name}/"), &mut out);
        }
    } else {
        let chunk = subdirs.len().div_ceil(workers);
        let mut parts: Vec<Vec<(String, PathBuf)>> = Vec::new();
        std::thread::scope(|scope| {
            let handles: Vec<_> = subdirs
                .chunks(chunk)
                .map(|slice| {
                    scope.spawn(move || {
                        let mut local = Vec::new();
                        for (dir_name, path) in slice {
                            collect_vpks(path, &format!("{dir_name}/"), &mut local);
                        }
                        local
                    })
                })
                .collect();
            for handle in handles {
                if let Ok(local) = handle.join() {
                    parts.push(local);
                }
            }
        });
        for part in parts {
            out.extend(part);
        }
    }

    out.sort_by_key(|a| a.0.to_lowercase());
    out
}

/// 判断一个目录项是文件还是目录：`DirEntry::file_type` 直接读 `read_dir` 已经拿到的
/// 属性（Windows 上是 `WIN32_FIND_DATA`），不再为每一项多一次 `metadata` 系统调用。
/// 软链接这类特殊项才回退到跟随目标的 `metadata`。
fn entry_kind(entry: &std::fs::DirEntry) -> Option<bool> {
    let ft = entry.file_type().ok()?;
    if ft.is_symlink() {
        let meta = std::fs::metadata(entry.path()).ok()?;
        return Some(meta.is_file());
    }
    if ft.is_dir() {
        Some(false)
    } else if ft.is_file() {
        Some(true)
    } else {
        None
    }
}

fn collect_vpks(dir: &Path, prefix: &str, out: &mut Vec<(String, PathBuf)>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let Some(name) = entry.file_name().to_str().map(str::to_string) else {
            continue;
        };
        if name.starts_with('.') {
            continue;
        }
        if !name.to_ascii_lowercase().ends_with(".vpk") {
            continue;
        }
        if entry_kind(&entry) != Some(true) {
            continue;
        }
        out.push((format!("{prefix}{name}"), entry.path()));
    }
}

/// 一个扫描候选：vpk 路径 + 同目录文件清单。
///
/// 清单用来判断「文件有没有变」：Windows 上 `read_dir` 返回的 `DirEntry` 自带
/// 大小和时间戳，枚举目录时顺手就拿到了。机械盘上 1300 个 MOD 如果逐个
/// `metadata()`，光寻道就要一秒多；有了这份清单，命中缓存时一次额外 IO 都不用做。
struct Candidate {
    rel: String,
    abs: PathBuf,
    /// `None` 表示文件直接躺在库根（游戏库平铺）：那层目录里是整个库，
    /// 收集下来既没用又占内存
    siblings: Option<Vec<(String, u64, u64)>>,
}

/// 扫描时判断一个文件是不是该收进 MOD 列表：VPK 或魔数确认为压缩包。
/// 只看扩展名不够——工坊有些「.vpk」实际是 zip，而且不能把随便一个 .txt 收进来。
fn is_candidate(path: &Path, name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    if lower.ends_with(".vpk") {
        // 名字写 .vpk 但内容是压缩包时，也按压缩包收（下载时已按魔数改名，这里兜住手工放的）
        return true;
    }
    crate::archive::ArchiveKind::EXTS
        .iter()
        .any(|ext| lower.ends_with(&format!(".{ext}")))
        && crate::archive::sniff(path).is_some()
}

fn scan_candidates(addons_dir: &Path) -> Vec<Candidate> {
    let mut out = Vec::new();

    // 根层文件：游戏库平铺的 `addons/123.vpk`（或手工放进去的压缩包）
    if let Ok(entries) = std::fs::read_dir(addons_dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let Some(name) = entry.file_name().to_str().map(str::to_string) else {
                continue;
            };
            if name.starts_with('.') {
                continue;
            }
            if !is_candidate(&path, &name) {
                continue;
            }
            out.push(Candidate {
                rel: name,
                abs: path,
                siblings: None,
            });
        }
    }

    // 一层子目录：`workshop/<id>.vpk` 与自建库的 `<id>/<id>.vpk`
    if let Ok(entries) = std::fs::read_dir(addons_dir) {
        for entry in entries.flatten() {
            if !entry.file_type().map(|t| t.is_dir()).unwrap_or(false) {
                continue;
            }
            let Some(dir_name) = entry.file_name().to_str().map(str::to_string) else {
                continue;
            };
            // `.saferoom` 之类的隐藏目录里没有 vpk
            if dir_name.starts_with('.') {
                continue;
            }
            let dir = entry.path();
            let Ok(files) = std::fs::read_dir(&dir) else {
                continue;
            };
            let mut siblings: Vec<(String, u64, u64)> = Vec::new();
            let mut vpks: Vec<(String, PathBuf)> = Vec::new();
            for file in files.flatten() {
                let is_file = file.file_type().map(|t| t.is_file()).unwrap_or(false);
                if !is_file {
                    continue;
                }
                let Some(name) = file.file_name().to_str().map(str::to_string) else {
                    continue;
                };
                if name.starts_with('.') {
                    continue;
                }
                // 这里不 `?`：单个文件元数据读不到不该让整个目录消失
                let Ok(meta) = file.metadata() else {
                    continue;
                };
                if is_candidate(&file.path(), &name) {
                    vpks.push((name.clone(), file.path()));
                }
                siblings.push((name, meta.len(), mtime_ms(&meta)));
            }
            for (name, abs) in vpks {
                out.push(Candidate {
                    rel: format!("{dir_name}/{name}"),
                    abs,
                    siblings: Some(siblings.clone()),
                });
            }
        }
    }

    out.sort_by_key(|a| a.rel.to_lowercase());
    out
}

/// 找包里的 `addoninfo.txt` 条目。
///
/// L4D2 认的位置是**包根目录**（`addoninfo.txt`），这也是工坊下载回来的包里
/// 实际的样子；早年的打包工具和一部分教程会把它塞进 `scripts/`。老代码只查
/// `scripts/addoninfo.txt`，于是真库里几乎每个包都判成「没有 addoninfo」——
/// 列表里的标题、作者、版本一直是空的，简介也永远退不回本地文案。
///
/// 顺序：根目录 → `scripts/` → 任意同名文件（`addoninfo.txt` 能在别的目录里
/// 出现，通常是被误打包的副本，聊胜于无）。
fn addoninfo_entry(vpk: &VpkArchive) -> Option<&VpkEntry> {
    let mut nested: Option<&VpkEntry> = None;
    for entry in &vpk.entries {
        if entry.path.eq_ignore_ascii_case(ADDONINFO_PATH) {
            return Some(entry);
        }
        if nested.is_none() && entry.path.eq_ignore_ascii_case("scripts/addoninfo.txt") {
            nested = Some(entry);
        }
    }
    nested.or_else(|| {
        vpk.entries
            .iter()
            .find(|e| e.path.to_ascii_lowercase().ends_with("/addoninfo.txt"))
    })
}

/// 读出 addoninfo 原文。包里没有就返回 `None`（和「有但读不出来」区分开：
/// 后者只写日志，界面照旧当没有）。
fn read_addoninfo(vpk: &VpkArchive) -> Option<String> {
    let entry = addoninfo_entry(vpk)?;
    match vpk.read_entry(entry) {
        Ok(bytes) => Some(decode_text(&bytes)),
        Err(e) => {
            crate::logs::warn("addoninfo", format!("读 {} 失败：{e}", entry.path));
            None
        }
    }
}

/// 解析 addoninfo.txt 文本。
pub fn parse_addoninfo(text: &str) -> AddonMeta {
    let mut meta = AddonMeta::default();
    let Ok(root) = keyvalues::parse(text) else {
        return meta;
    };

    let obj = match keyvalues::get(&root, "AddonInfo") {
        Some(keyvalues::KvValue::Obj(obj)) => obj,
        _ => &root,
    };

    meta.title = keyvalues::get_first_str(obj, &["addonTitle", "title"]).map(str::to_string);
    meta.author = keyvalues::get_first_str(obj, &["addonAuthor", "author"]).map(str::to_string);
    meta.version = keyvalues::get_first_str(obj, &["addonVersion", "version"]).map(str::to_string);
    meta.description = keyvalues::get_first_str(
        obj,
        &["addonDesc", "addonDescription", "description", "desc"],
    )
    .map(normalize_whitespace);

    if let Some(tags) = keyvalues::get_first_str(obj, &["addonTag", "addonTags", "tags"]) {
        meta.tags = tags
            .split([',', ';', '|'])
            .map(|t| t.trim())
            .filter(|t| !t.is_empty())
            .map(str::to_string)
            .collect();
    }

    meta
}

fn normalize_whitespace(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// 本地导入专用：一次性从 VPK 读出「建文件夹要用的标题」和「包内封面」。
///
/// 标题取 addoninfo 的 `addonTitle`（没有就 None，调用方退回 VPK 文件名）；
/// 封面只认包内 `addonimage.*`（根目录优先，其次任意子目录的同名文件），
/// 读不到就 None——详情面板据此留空，不拿别的图凑数。
pub fn local_import_info(path: &Path) -> (Option<String>, Option<(Vec<u8>, String)>) {
    let Ok(vpk) = VpkArchive::open(path) else {
        return (None, None);
    };

    let title = read_addoninfo(&vpk)
        .and_then(|text| parse_addoninfo(&text).title)
        .map(|t| normalize_whitespace(&t))
        .filter(|t| !t.is_empty());

    let cover = IMAGE_CANDIDATES.iter().find_map(|wanted| {
        let entry = vpk
            .entries
            .iter()
            .find(|e| e.path.eq_ignore_ascii_case(wanted))
            .or_else(|| {
                vpk.entries
                    .iter()
                    .find(|e| e.path.to_ascii_lowercase().ends_with(&format!("/{wanted}")))
            })?;
        let bytes = vpk.read_entry(entry).ok()?;
        if bytes.is_empty() {
            return None;
        }
        let ext = wanted.rsplit('.').next().unwrap_or("jpg").to_string();
        Some((bytes, ext))
    });

    (title, cover)
}

fn truncate_chars(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    let cut: String = s.chars().take(max).collect();
    format!("{cut}…")
}

/// 读取单个 addon 的完整信息（含封面图存在性判断）。
pub fn load_mod(rel_name: &str, abs_path: &Path, list: &dyn EnabledSource) -> ModEntry {
    let meta = read_folder_meta(abs_path);
    let mut entry = entry_skeleton(rel_name, abs_path, list);
    // 压缩包不是 VPK：照样进列表（带安全警告），但永不启用、不参与版本组/推送。
    // 元数据（工坊标题、封面、简介等）仍从同目录 meta.json 带出，显示和解压出的内容一致。
    if let Some(kind) = crate::archive::detect(abs_path) {
        entry.archive = Some(kind.ext().to_string());
        entry.enabled = false;
        entry.valid = true;
        entry.has_image = cover_path_with(abs_path, meta.as_ref()).is_some();
        return finish_entry(entry, meta.as_ref());
    }
    match VpkArchive::open(abs_path) {
        Ok(vpk) => fill_from_vpk(&mut entry, abs_path, meta.as_ref(), &vpk),
        Err(err) => {
            entry.parse_error = Some(err.to_string());
            // 包解析失败也照样认封面：磁盘上那张图和包能不能解析没关系，
            // 漏掉这一步的结果是「坏包补了封面」要等包修好才看得见。
            entry.has_image = cover_path_with(abs_path, meta.as_ref()).is_some();
        }
    }
    finish_entry(entry, meta.as_ref())
}

/// 目录树已经在手时走这条：省掉一次重复打开。
///
/// 详情面板本来就要读 addoninfo.txt / 算拆包分析，那次读数已经把整棵树拉进内存了，
/// 再让 `load_mod` 自己开一遍纯属浪费——机械盘上这一下就是几十到上百毫秒。
pub fn load_mod_with_vpk(
    rel_name: &str,
    abs_path: &Path,
    list: &dyn EnabledSource,
    vpk: &VpkArchive,
) -> ModEntry {
    let meta = read_folder_meta(abs_path);
    load_mod_with_vpk_and_meta(rel_name, abs_path, list, vpk, meta.as_ref())
}

/// 调用方已经读过 `meta.json` 时走这里，避免同一份大文件再解析一遍。
fn load_mod_with_vpk_and_meta(
    rel_name: &str,
    abs_path: &Path,
    list: &dyn EnabledSource,
    vpk: &VpkArchive,
    meta: Option<&FolderMeta>,
) -> ModEntry {
    let mut entry = entry_skeleton(rel_name, abs_path, list);
    fill_from_vpk(&mut entry, abs_path, meta, vpk);
    finish_entry(entry, meta)
}

/// 把内容标签落进 `meta.json`（`meta.json` 已经有一份一样的就不写）。
///
/// **不要在扫描里调它**：这台机器上是机械盘 + 三方杀软，写一个 `meta.json` 实测
/// ~110ms，4928 个 MOD 就是十分钟。扫描走的是 `scan-cache.json`（整库一个文件），
/// 这里只给「本来就要写这个文件」的场合用——打开详情、校验、改标题。
///
/// 平铺目录（库根 / 游戏库的 `workshop/`）直接跳过：那里一份 `meta.json` 是全库共用的。
/// 返回是否真的写了。
pub fn persist_content_tags(
    vpk_path: &Path,
    mods_dir: &Path,
    tags: &[String],
    size: u64,
    mtime: u64,
) -> bool {
    if tags.is_empty() {
        return false;
    }
    let Some(dir) = vpk_path.parent() else {
        return false;
    };
    if is_shared_addons_dir(dir, mods_dir) {
        return false;
    }
    if let Some(meta) = read_folder_meta(vpk_path) {
        let name = vpk_path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default();
        let same = if is_current_version(name) {
            meta.content_tags == tags
                && meta.content_tags_v == Some(crate::content_tags::VERSION)
                && meta.content_tags_size == Some(size)
                && meta.content_tags_mtime == Some(mtime)
        } else {
            match meta.old_version(name, size, mtime) {
                Some(facts) => {
                    facts.content_tags == tags
                        && facts.content_tags_v == Some(crate::content_tags::VERSION)
                }
                None => false,
            }
        };
        if same {
            return false;
        }
    }
    match write_folder_content_tags(vpk_path, tags, size, mtime) {
        Ok(()) => true,
        Err(err) => {
            crate::logs::warn(
                "scan",
                format!("写 {} 的内容标签失败：{err}", vpk_path.display()),
            );
            false
        }
    }
}

/// 把质检报告写进 MOD 自己的 `meta.json`，返回是否真的写了。
///
/// 平铺在库根 / `workshop/` 的 vpk 没有自己的 `meta.json`（写下去等于全库共用一份），
/// 那边不存：下次点质检重算一次即可。
pub fn store_qc(
    vpk_path: &Path,
    mods_dir: &Path,
    report: &crate::qc::QcReport,
    size: u64,
    mtime: u64,
) -> bool {
    let Some(dir) = vpk_path.parent() else {
        return false;
    };
    if is_shared_addons_dir(dir, mods_dir) {
        return false;
    }
    let name = vpk_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default()
        .to_string();
    let mut meta = read_folder_meta(vpk_path).unwrap_or_default();
    meta.store_qc(&name, report, size, mtime);
    match write_folder_meta(vpk_path, &meta) {
        Ok(()) => true,
        Err(err) => {
            crate::logs::warn(
                "qc",
                format!("写 {} 的质检结果失败：{err}", vpk_path.display()),
            );
            false
        }
    }
}

/// 把包内文件数补进 `meta.json`，返回是否真的写了。
///
/// 详情面板「文件」格直接读这个数，所以打开一次详情就该把它补齐——老 `meta.json`
/// 只有 `files` 清单（几千条路径），不能为了一个数字每次开面板都去数一遍 vpk。
/// 已有且一样就不写：`meta.json` 的 mtime 一动，扫描缓存里那条记录就作废。
pub fn persist_file_count(
    vpk_path: &Path,
    mods_dir: &Path,
    count: usize,
    size: u64,
    mtime: u64,
) -> bool {
    let Some(dir) = vpk_path.parent() else {
        return false;
    };
    if is_shared_addons_dir(dir, mods_dir) {
        return false;
    }
    let name = vpk_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default()
        .to_string();
    let mut meta = read_folder_meta(vpk_path).unwrap_or_default();
    if let Some(facts) = meta.old_version_mut(&name) {
        // 旧版：整条共用一个基线，写数字的同时把基线补上（否则这条记录永远对不上）
        if facts.file_count == Some(count) && facts.matches(size, mtime) {
            return false;
        }
        facts.size = Some(size);
        facts.mtime = Some(mtime);
        facts.file_count = Some(count);
        return match write_folder_meta(vpk_path, &meta) {
            Ok(()) => true,
            Err(err) => {
                crate::logs::warn(
                    "scan",
                    format!("写 {} 的文件数失败：{err}", vpk_path.display()),
                );
                false
            }
        };
    }
    if meta.file_count == Some(count) {
        return false;
    }
    meta.file_count = Some(count);
    match write_folder_meta(vpk_path, &meta) {
        Ok(()) => true,
        Err(err) => {
            crate::logs::warn(
                "scan",
                format!("写 {} 的文件数失败：{err}", vpk_path.display()),
            );
            false
        }
    }
}

/// 只有 stat 和 addonlist 的字段，还没碰 VPK。
fn entry_skeleton(rel_name: &str, abs_path: &Path, list: &dyn EnabledSource) -> ModEntry {
    let (size_bytes, modified_at) = file_stamp(abs_path);
    let stem = abs_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(rel_name)
        .to_string();

    let entry = ModEntry {
        file_name: rel_name.to_string(),
        abs_path: abs_path.to_string_lossy().to_string(),
        title: stem,
        custom_title: None,
        workshop_id: None,
        workshop_title: None,
        required_items: Vec::new(),
        cn_title: None,
        published_at: None,
        workshop_description: None,
        priority_rank: None,
        analysis: None,
        file_count: None,
        filename: None,
        file_url: None,
        preview_url: None,
        desc: None,
        desc_segs: Vec::new(),
        qc: None,
        author: None,
        version: None,
        tags: Vec::new(),
        content_tags: Vec::new(),
        description: None,
        // 未记录在 addonlist.txt 中的 vpk 默认启用（与游戏行为一致）
        enabled: list.is_enabled(rel_name, true),
        size_bytes,
        modified_at,
        has_image: false,
        is_workshop: rel_name.starts_with("workshop/"),
        valid: false,
        parse_error: None,
        sha1: None,
        workshop_updated: None,
        group_id: None,
        versions: 1,
        active_version: None,
        archive: None,
    };

    entry
}

/// 用已经解析好的目录树补齐内容（内容标签、addoninfo、封面存在性）。
fn fill_from_vpk(
    entry: &mut ModEntry,
    abs_path: &Path,
    folder: Option<&FolderMeta>,
    vpk: &VpkArchive,
) {
    entry.valid = true;
    // 封面口径统一：只认磁盘上那张图。工坊 MOD 就是下载时存下来的 `<id>.<ext>`，
    // 本地 MOD 没有工坊图才回退 `addonimage.*`。包内那张不再参与判断——它既读得慢，
    // 又会和工坊封面在同一列表里混出两种画风。
    entry.has_image = cover_path_with(abs_path, folder).is_some();

    // 内容标签：只看包内目录结构，vpk 已经在手里，等于顺手算出来，不额外读盘
    entry.content_tags = crate::content_tags::classify(
        vpk.entries
            .iter()
            .map(|e| (e.path.as_str(), e.preload.len() as u64 + e.length as u64)),
    );

    if let Some(text) = read_addoninfo(vpk) {
        let meta = parse_addoninfo(&text);
        if let Some(title) = meta.title {
            entry.title = title;
        }
        entry.author = meta.author;
        entry.version = meta.version;
        // 工坊标签只认 Steam 官方那套（`meta.json` 里由接口写下的），
        // addoninfo 的 `addonTags` 是作者随手填的自由文本，不并进 `entry.tags`。
        entry.description = meta
            .description
            .map(|d| truncate_chars(&d, MAX_DESCRIPTION_CHARS));
    }
}

/// 收尾：合并 MOD 自己的 `meta.json` 与全局作者缓存（和 vpk 能否解析无关）。
///
/// 借引用而不是拿走所有权：调用方写回 `meta.json`（内容标签）还要用它。
fn finish_entry(mut entry: ModEntry, meta: Option<&FolderMeta>) -> ModEntry {
    // 所有元数据都跟着 MOD 走，就在它自己的这个 meta.json 里
    if let Some(meta) = meta {
        // 自定义名（「重命名」写的）
        if let Some(title) = meta
            .custom_title
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            entry.custom_title = Some(title.to_string());
        }
        if let Some(id) = meta
            .workshop_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            entry.workshop_id = Some(id.to_string());
            // 自建库按 `<id>/` 存放时，光看路径判断不出来源
            entry.is_workshop = true;
        }
        if let Some(title) = meta
            .title
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            entry.workshop_title = Some(title.to_string());
        }
        // 前置关系来自 MOD 自己的 meta.json（下载/校验时抓工坊页存的）
        entry.required_items = meta.required_items.clone();
        // 中文标题单独挂一份：列表/详情选中「中文」时优先用它，选「原文」时不用。
        // 老的 meta.json 里可能还存着原文升级前的旧版本号（工坊中文页没跟着改），
        // 读出来时按原文标题同步一次，免得列表已经显示 v1.5、切到中文又退回 v1.3
        if let Some(title) = meta
            .cn_title
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let synced =
                sync_cn_title_version(entry.workshop_title.as_deref().unwrap_or(""), title);
            entry.cn_title = Some(synced);
        }
        if entry.author.is_none() {
            entry.author = author_from_meta(meta);
        }
        // 工坊标签：只取 `meta.json` 里由工坊接口写下的官方标签
        // （addoninfo 的 addonTags 不参与，`entry.tags` 保持为纯官方标签）。
        for tag in &meta.tags {
            let tag = tag.trim();
            if !tag.is_empty() && !entry.tags.iter().any(|t| t.eq_ignore_ascii_case(tag)) {
                entry.tags.push(tag.to_string());
            }
        }
        if meta.published_at.unwrap_or(0) > 0 {
            entry.published_at = meta.published_at;
        }
        if entry.description.is_none() {
            entry.description = meta
                .description
                .as_deref()
                .map(|d| truncate_chars(d, MAX_DESCRIPTION_CHARS));
        }
        // 内容标签优先用 `meta.json` 里那份：vpk 打不开（文件损坏、被占用）时列表
        // 仍能按内容筛，不至于整列空白。基线对不上就当没有，后面会重算并写回。
        if entry.content_tags.is_empty() {
            if let Some(tags) =
                content_tags_fresh_from(meta, &entry.file_name, entry.size_bytes, entry.modified_at)
            {
                entry.content_tags = tags;
            }
        }
        // 旧版（`_vN`）的事实各存一条，绝不能借顶层那套当前版本的
        let current = is_current_version(&entry.file_name);
        let old = if current {
            None
        } else {
            meta.old_version(&entry.file_name, entry.size_bytes, entry.modified_at)
        };
        // sha1 缓存：只有在「当时算哈希的文件」和现在这个文件大小、修改时间都一样时
        // 才敢复用——文件名不变但内容被换掉（重新下载、手动覆盖）是常事。
        entry.sha1 = if current {
            match (&meta.sha1, meta.sha1_size, meta.sha1_mtime) {
                (Some(hash), Some(size), Some(mtime))
                    if !hash.is_empty()
                        && size == entry.size_bytes
                        && mtime == entry.modified_at =>
                {
                    Some(hash.clone())
                }
                _ => None,
            }
        } else {
            old.and_then(|facts| facts.sha1.clone().filter(|h| !h.is_empty()))
        };
        entry.workshop_updated = meta.workshop_updated.filter(|v| *v > 0);
        // 文件数：详情面板的「文件」格打开第一帧就要显示，等 `mod_detail` 回来会闪
        // 骨架屏。这里直接从 meta.json 取那个数字（和 `mod_meta_raw` 给面板的口径
        // 一致），不为它开 vpk。当前版本读顶层，旧版读自己那条，不借用别人的。
        entry.file_count = if current {
            meta.file_count
        } else {
            old.and_then(|facts| facts.file_count)
        };
        // 工坊文件名 / 直链 / 预览图：整个版本组共用 meta.json 顶层那几份，不按版本分。
        // 详情面板这几格第一帧就要显示，所以扫描时一并带出来（和 mod_meta_raw 同口径）。
        entry.filename = meta.filename.clone().filter(|s| !s.is_empty());
        entry.file_url = meta.file_url.clone().filter(|s| !s.is_empty());
        entry.preview_url = meta.preview_url.clone().filter(|s| !s.is_empty());
        // 工坊简介三件套：接口原文（workshop_description）/ 网页中文（desc）/ 分段（desc_segs）。
        // 都是 meta.json 里现成的，扫描时顺手带出，详情第一帧就能显示工坊简介。
        entry.workshop_description = meta.description.clone().filter(|s| !s.is_empty());
        entry.desc = meta.desc.clone().filter(|s| !s.is_empty());
        entry.desc_segs = meta.desc_segs.clone();
        // 拆包分析也跟 MOD 走（存在它自己的 meta.json 里）。同样要核对文件状态：
        // 换了新版本、手动覆盖过，旧那份统计就不该再显示。
        entry.analysis = if current {
            match (&meta.analysis, meta.analysis_size, meta.analysis_mtime) {
                (Some(analysis), Some(size), Some(mtime))
                    if size == entry.size_bytes && mtime == entry.modified_at =>
                {
                    Some(analysis.clone())
                }
                _ => None,
            }
        } else {
            old.and_then(|facts| facts.analysis.clone())
        };
        // 质检结论同理：基线对得上、规则版本也是当前的才敢用，否则等用户点「质检」重算。
        // 界面上没有「上次质检时间」以外的信息，所以这条不会显示成假结论。
        entry.qc = if current {
            match (&meta.qc, meta.qc_size, meta.qc_mtime) {
                (Some(report), Some(size), Some(mtime))
                    if size == entry.size_bytes
                        && mtime == entry.modified_at
                        && report.is_current() =>
                {
                    Some(report.summary())
                }
                _ => None,
            }
        } else {
            old.and_then(|facts| facts.qc.as_ref())
                .filter(|report| report.is_current())
                .map(crate::qc::QcReport::summary)
        };
    }

    // 自建库按 `<工坊 id>/<id>.vpk` 存放，来源完全靠 `meta.json` 里那个 `workshopId`。
    // 那份文件一旦丢字段（写盘被打断、旧版本重建），这个 MOD 就会顶成「本地导入」，
    // 检查更新、分享码、来源筛选跟着全废。目录名和文件名本来就是同一个纯数字 id
    // 时，按工坊物品认回来——这只认下载器的存放形状，手动导入的 vpk 不会碰巧长这样。
    if entry.workshop_id.is_none() {
        if let Some(id) = workshop_id_from_path(&entry.file_name) {
            entry.workshop_id = Some(id);
            entry.is_workshop = true;
        }
    }

    entry
}

/// 从 `<id>/<id>.vpk`（或 `<id>/<id>_v1.vpk`）里认回工坊 id。
///
/// 只认「目录名纯数字、且和文件名主干一致」这一种形状，其余一律返回 `None`。
pub(crate) fn workshop_id_from_path(file_name: &str) -> Option<String> {
    let mut parts = file_name.split('/');
    let dir = parts.next()?;
    let file = parts.next()?;
    if parts.next().is_some() || dir.is_empty() {
        return None;
    }
    if !dir.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let stem = file.split('.').next()?;
    // `<id>_v2` 这种旧版也归到同一个 id 上
    let base = match stem.split_once("_v") {
        Some((head, tail)) if tail.chars().all(|c| c.is_ascii_digit()) => head,
        _ => stem,
    };
    (base == dir).then(|| dir.to_string())
}

/// `meta.json` 里记的工坊 id；缺字段时按 `<id>/<id>.vpk` 的存放形状认回来。
///
/// 扫描收尾（[`finish_entry`]）本来就做这层回认，所以列表会把它标成「创意工坊」；
/// 但校验 / 补全详情这些单独读 `meta.json` 的地方要是没跟上，就会出现
/// 「列表显示创意工坊、校验却说不算工坊来源」的自相矛盾。统一从这里取。
pub(crate) fn workshop_id_or_path(folder: &FolderMeta, file_name: &str) -> Option<String> {
    folder
        .workshop_id
        .clone()
        .filter(|s| !s.trim().is_empty())
        .or_else(|| workshop_id_from_path(file_name))
}

/* ---------------- 扫描缓存 ---------------- */

/// 扫描缓存文件（放库内状态目录 `.saferoom/`）。
///
/// 打开一个 VPK 要读头部、把整棵目录树读进内存、再找 `addoninfo.txt`，机械盘上
/// 平均 3~4ms 一个；1300 个就是四五秒，界面只有一句「扫描中…」，看着像卡死。
/// 但绝大多数扫描（启动、下载完刷新、点一下刷新）文件根本没变，所以把解析结果
/// 存下来，命中时只做几次 `stat`。
const SCAN_CACHE_FILE: &str = "scan-cache.json";
/// 结构版本：字段语义变了就加一，旧缓存整体作废（比兼容老结构省事得多）。
///
/// 4：`hasImage` 的口径从「包内 addonimage 也算」改成「只认磁盘上那张工坊封面」，
/// 老缓存里的 `true` 会让详情/列表对着一个读不出来的图请求半天。
/// 7：`contentTags` 前面多了精细主体（`人物 · 教练` / `武器 · AK-47`），老缓存只有大类。
/// 8：`addoninfo.txt` 的查找位置从写死的 `scripts/` 改成根目录优先。老缓存里
///    `title` / `author` / `version` 全是「没读到 addoninfo」的结果，不重扫就永远补不上。
/// 9：多了 `cnTitle`（工坊中文标题）。老缓存没有这个字段，不重扫的话「标题语言」
///    切到中文也只会看到原文，像是设置没生效。
/// 10：多了 `qc`（质检结论）。老缓存里全是空的，「无效」筛选会一个都筛不出来。
/// 11：多了 `fileCount`（包内文件数的轻量缓存）。老缓存里全是空的，详情面板
///     「文件」格打开第一帧又要等 `mod_detail`，重新闪「读取中」骨架屏。
/// 12：多了 `filename` / `fileUrl` / `previewUrl`（工坊文件名、直链、预览图）。
///     老缓存里没有，详情面板那几格要等 `loadMeta` 两次 IPC 才蹦出来。
/// 13：多了简介三件套（`workshopDescription` / `desc` / `descSegs`）。老缓存里
///     没有，详情面板第一帧会先显示 addoninfo，等 `loadMeta` 再跳成工坊简介。
/// 14：内容标签的精细主体改为单人标签（多人物包各出一条「人物 · 教练」「人物 · 尼克」）。
///     老缓存里还是「人物 · 教练、尼克」这种并列整串，筛选按整串匹配会漏，必须重扫。
/// 15：新增「SourceMod插件」一级标签（`addons/sourcemod/` + `.smx`），老缓存里没有。
/// 16：新增「SourceMod插件源码」一级标签（`addons/sourcemod/scripting/` + `.sp`）。
/// 17：`tonfa` 的显示名「旋棍」改为「警棍」。
/// 18：工坊标签只保留 Steam 官方那套，不再把 addoninfo 的 `addonTags` 并进 `entry.tags`。
/// 19：内容标签取消数量上限（原最多 3 个），老缓存要重算才能补回被挤掉的地图/音效等标签。
/// 20：内容标签补齐多武器包的武器主体、`maps/*_level_sounds.txt` 的玩法脚本标签与武器文件名别名。
const SCAN_CACHE_VERSION: u32 = 20;

/// 一条缓存：先记「当时文件长什么样」，再记解析结果。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct CachedMod {
    size: u64,
    mtime: u64,
    /// 同目录 `meta.json` 的大小与 mtime，都 0 表示当时没有这个文件
    ///
    /// 大小也要比：同一毫秒里连改两次 `meta.json` 时 mtime 可能一样，
    /// 但内容（长度）不一样，光看 mtime 会把旧的标题留在列表里。
    meta_size: u64,
    meta_mtime: u64,
    /// 封面文件的文件名与大小 / mtime（`None` 表示封面在 vpk 内或没有）
    cover_name: Option<String>,
    cover_size: u64,
    cover_mtime: u64,
    entry: ModEntry,
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ScanCache {
    version: u32,
    entries: std::collections::BTreeMap<String, CachedMod>,
    /// 文件位置只在内存里用，不写进 JSON（否则搬库后路径写死）
    #[serde(skip)]
    path: Option<PathBuf>,
    #[serde(skip)]
    dirty: bool,
    /// 命中 / 未命中次数：只给测试断言「确实跳过了重新解析」用
    #[serde(skip)]
    hits: usize,
    #[serde(skip)]
    misses: usize,
}

impl ScanCache {
    /// 读库里的缓存；没有、坏掉、版本不符都当空缓存处理（只是慢一次，不影响正确性）。
    pub fn load(mods_dir: &Path) -> Self {
        let path = crate::mods_meta::state_dir(mods_dir).join(SCAN_CACHE_FILE);
        let mut cache: ScanCache = std::fs::read_to_string(&path)
            .ok()
            .and_then(|text| serde_json::from_str(text.trim_start_matches('\u{feff}')).ok())
            .unwrap_or_default();
        if cache.version != SCAN_CACHE_VERSION {
            cache.entries.clear();
            cache.dirty = true;
        }
        cache.version = SCAN_CACHE_VERSION;
        cache.path = Some(path);
        cache
    }

    /// 只在有变化时落盘。写的是紧凑 JSON（没有 pretty）：这文件给人看的价值近乎零，
    /// 1300 条 pretty 出来要 3 MB。
    pub fn save(&self) -> AppResult<()> {
        if !self.dirty {
            return Ok(());
        }
        let Some(path) = &self.path else {
            return Ok(());
        };
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let text = serde_json::to_string(self)
            .map_err(|e| AppError::other(format!("扫描缓存序列化失败: {e}")))?;
        // 扫描经常紧跟着下载收尾触发，写一半被杀会留下半个 JSON：先写 tmp 再换名
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, text).map_err(|e| AppError::other(format!("写扫描缓存失败: {e}")))?;
        if path.exists() {
            let _ = std::fs::remove_file(path);
        }
        std::fs::rename(&tmp, path).map_err(|e| AppError::other(format!("替换扫描缓存失败: {e}")))
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// vpk（大小 + mtime）、meta.json（大小 + mtime）、封面文件三项全对得上才复用。
    fn hit(&mut self, name: &str, stamp: &Stamp) -> Option<&ModEntry> {
        let matched = self.entries.get(name).is_some_and(|cached| {
            cached.size == stamp.size
                && cached.mtime == stamp.mtime
                && cached.meta_size == stamp.meta_size
                && cached.meta_mtime == stamp.meta_mtime
                && cached.cover_name == stamp.cover_name
                && cached.cover_size == stamp.cover_size
                && cached.cover_mtime == stamp.cover_mtime
        });
        if matched {
            self.hits += 1;
            return self.entries.get(name).map(|c| &c.entry);
        }
        self.misses += 1;
        None
    }

    fn put(&mut self, name: &str, stamp: &Stamp, entry: &ModEntry) {
        let mut copy = entry.clone();
        // 拆包分析不进扫描缓存：那是一次性的详情数据，存进来等于把旧结果固化，
        // 还白白占几 MB（每次详情都从 `meta.json` 现读）
        copy.analysis = None;
        copy.enabled = false;
        self.entries.insert(
            name.to_string(),
            CachedMod {
                size: stamp.size,
                mtime: stamp.mtime,
                meta_size: stamp.meta_size,
                meta_mtime: stamp.meta_mtime,
                cover_name: stamp.cover_name.clone(),
                cover_size: stamp.cover_size,
                cover_mtime: stamp.cover_mtime,
                entry: copy,
            },
        );
        self.dirty = true;
    }

    /// 只留下这轮扫描还存在的文件（删掉的 MOD 不必继续占位）
    fn retain_files<'a>(&mut self, keep: impl Iterator<Item = &'a str>) {
        let keep: std::collections::HashSet<&str> = keep.collect();
        let before = self.entries.len();
        self.entries.retain(|name, _| keep.contains(name.as_str()));
        if self.entries.len() != before {
            self.dirty = true;
        }
    }
}

/// 一次 `stat` 或一次 `read_dir` 得到的东西：命中判断全靠它们。
#[derive(Debug, Clone, Default)]
struct Stamp {
    size: u64,
    mtime: u64,
    meta_size: u64,
    meta_mtime: u64,
    cover_name: Option<String>,
    cover_size: u64,
    cover_mtime: u64,
}

fn mtime_ms(meta: &std::fs::Metadata) -> u64 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// 文件的大小与修改时间（毫秒）——判断「缓存还能不能用」的基线全靠这两个数。
pub fn file_stamp(path: &Path) -> (u64, u64) {
    match std::fs::metadata(path) {
        Ok(meta) => (meta.len(), mtime_ms(&meta)),
        Err(_) => (0, 0),
    }
}

/// 从同目录文件清单里取某个文件的（大小, mtime）。
///
/// 清单来自 `read_dir`，文件名大小写按文件系统原样给；这里不区分大小写地比，
/// 免得 `Meta.Json` 这种写法漏掉。取不到返回 `None`，调用方据此退回 `stat`。
fn sibling(siblings: Option<&[(String, u64, u64)]>, name: &str) -> Option<(u64, u64)> {
    siblings?
        .iter()
        .find(|(file, _, _)| file.eq_ignore_ascii_case(name))
        .map(|(_, size, mtime)| (*size, *mtime))
}

/// 清单里按候选顺序找封面文件（`addonimage.*` 优先，其次按 vpk / 文件夹同名的）。
fn cover_in_siblings(
    siblings: Option<&[(String, u64, u64)]>,
    abs_path: &Path,
) -> Option<(String, u64, u64)> {
    let list = siblings?;
    cover_candidates(abs_path, None)
        .into_iter()
        .find_map(|name| sibling(Some(list), &name).map(|(size, mtime)| (name, size, mtime)))
}

/// 算封面文件的当前指纹。
///
/// 有同目录清单时（自建库的 `<id>/` 结构）一次额外 IO 都不用做；只有平铺库或
/// 「上次没有封面、这次要重新找」时才回到 `cover_path` 逐个 `is_file`。
fn cover_stamp(
    abs_path: &Path,
    known: Option<&str>,
    in_pack: bool,
    siblings: Option<&[(String, u64, u64)]>,
) -> (Option<String>, u64, u64) {
    if let Some(name) = known {
        if let Some((size, mtime)) = sibling(siblings, name) {
            return (Some(name.to_string()), size, mtime);
        }
        // 有清单却找不到 = 被删/改名了；没有清单则 stat 一次确认
        if siblings.is_none() {
            if let Some(dir) = abs_path.parent() {
                let (size, mtime) = file_stamp(&dir.join(name));
                if size > 0 {
                    return (Some(name.to_string()), size, mtime);
                }
            }
        }
        // 往下走重新探测
    } else if in_pack {
        // 封面在 vpk 里面，vpk 的指纹已经校验过，不用碰文件系统
        return (None, 0, 0);
    }

    if let Some((name, size, mtime)) = cover_in_siblings(siblings, abs_path) {
        return (Some(name), size, mtime);
    }
    if siblings.is_some() {
        // 清单里就没有封面文件，不必再一个个 is_file
        return (None, 0, 0);
    }
    match cover_path(abs_path) {
        Some(path) => {
            let (size, mtime) = file_stamp(&path);
            let name = path.file_name().map(|n| n.to_string_lossy().into_owned());
            (name, size, mtime)
        }
        None => (None, 0, 0),
    }
}

/// 有缓存时走这条路：先算「指纹」，命中就直接复用上次的解析结果。
///
/// `siblings` 是 `scan_candidates` 枚举目录时顺手收下的文件清单；有它就不必再
/// 为每个 MOD 做三四次 `stat`——那在机械盘上正是扫描慢的主因。
fn load_mod_cached(
    rel_name: &str,
    abs_path: &Path,
    lib_root: &Path,
    list: &dyn EnabledSource,
    cache: &mut ScanCache,
    lib_siblings: Option<&[(String, u64, u64)]>,
) -> ModEntry {
    let base_name = abs_path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(rel_name);
    let from_list = |name: &str| sibling(lib_siblings, name);

    let (size, mtime) = from_list(base_name).unwrap_or_else(|| file_stamp(abs_path));
    // meta.json：清单里没有就是没有（先生成 0，避免再 stat 一次）
    let (meta_size, meta_mtime) = match lib_siblings {
        Some(_) => sibling(lib_siblings, FOLDER_META).unwrap_or((0, 0)),
        None => {
            let parent = abs_path.parent().unwrap_or(lib_root);
            file_stamp(&parent.join(FOLDER_META))
        }
    };

    let known_cover = cache
        .entries
        .get(rel_name)
        .and_then(|c| c.cover_name.clone());
    let in_pack = cache
        .entries
        .get(rel_name)
        .is_some_and(|c| c.cover_name.is_none() && c.entry.has_image);
    let (cover_name, cover_size, cover_mtime) =
        cover_stamp(abs_path, known_cover.as_deref(), in_pack, lib_siblings);

    let stamp = Stamp {
        size,
        mtime,
        meta_size,
        meta_mtime,
        cover_name,
        cover_size,
        cover_mtime,
    };

    if let Some(hit) = cache.hit(rel_name, &stamp) {
        let mut entry = hit.clone();
        // 路径与启用状态不属于文件内容，每次按当前情况重算——改 `addonlist.txt`
        // 不碰 vpk 的 mtime，缓存里存着会一直是旧状态
        entry.file_name = rel_name.to_string();
        entry.abs_path = abs_path.to_string_lossy().to_string();
        entry.enabled = if entry.archive.is_some() {
            false
        } else {
            list.is_enabled(rel_name, true)
        };
        // 缓存命中也得对齐一次中文标题的版本号：老缓存里存的可能是原文升版前的旧值
        if let Some(cn) = entry.cn_title.as_deref() {
            let synced = sync_cn_title_version(entry.workshop_title.as_deref().unwrap_or(""), cn);
            if synced != cn {
                entry.cn_title = Some(synced);
            }
        }
        return entry;
    }

    let entry = load_mod(rel_name, abs_path, list);
    cache.put(rel_name, &stamp, &entry);
    entry
}

/// 扫描库目录（不读缓存、不报进度）。
///
/// 返回值第二项只放**单个文件**的解析失败（`文件名：原因`），界面上是按
/// 「N 个文件无法解析」展示的。目录空不空不算警告——空库有专门的空状态卡片，
/// 而且这里的目录既可能是游戏 addons，也可能是自建库，文案里别写死「addons」。
///
/// 应用里跑的扫描都带缓存（`scan_with`），这个版本留给测试和「怀疑缓存有问题时
/// 强制全量解析」的场合。
#[cfg_attr(not(test), allow(dead_code))]
pub fn scan(addons_dir: &Path, list: &dyn EnabledSource) -> (Vec<ModEntry>, Vec<String>) {
    scan_with(addons_dir, list, None, |_, _| {})
}

/// 带缓存与进度回调的扫描（`scan` 是它的薄封装）。
///
/// 进度回调**只报「已处理 / 总数」**，不做时间估算：每个文件的解析开销差别很大
/// （有的要读几 MB 目录树），按条数估时间会越算越离谱。
pub fn scan_with(
    addons_dir: &Path,
    list: &dyn EnabledSource,
    mut cache: Option<&mut ScanCache>,
    mut on_progress: impl FnMut(usize, usize),
) -> (Vec<ModEntry>, Vec<String>) {
    let mut warnings = Vec::new();
    let files = scan_candidates(addons_dir);
    let total = files.len();
    on_progress(0, total);

    // 每 1% 报一次：1314 个文件时是每 13 个一次，足够跟手又不至于把事件通道灌满
    let step = (total / 100).max(1);

    let mut mods = Vec::with_capacity(total);
    for (idx, candidate) in files.iter().enumerate() {
        let entry = match cache.as_deref_mut() {
            Some(store) => load_mod_cached(
                &candidate.rel,
                &candidate.abs,
                addons_dir,
                list,
                store,
                candidate.siblings.as_deref(),
            ),
            None => load_mod(&candidate.rel, &candidate.abs, list),
        };
        if !entry.valid {
            if let Some(err) = &entry.parse_error {
                warnings.push(format!("{}：{}", entry.file_name, err));
            }
        }
        mods.push(entry);
        if (idx + 1) % step == 0 || idx + 1 == total {
            on_progress(idx + 1, total);
        }
    }

    // 已经在库里删掉的 MOD 没必要继续占缓存（5000 条的库攒一年能有几 MB）
    if let Some(store) = cache {
        store.retain_files(files.iter().map(|c| c.rel.as_str()));
    }

    finalize_versions(addons_dir, &mut mods);

    (mods, warnings)
}

/// 版本组的收尾：谁和谁算同一份、组内几份、启用并集、选中哪一份，最后排序。
///
/// 整库扫描和「只刷一个包」共用这一份逻辑：传进来的切片只要是**完整的组**，
/// 算出来就和整库一致 —— 组内只引用同组的兄弟，跨组互不影响。
fn finalize_versions(addons_dir: &Path, mods: &mut [ModEntry]) {
    // 同一基名下有几个**不同文件名** → 标成「多版本」。只比文件名不比哈希：算哈希
    // 要读整份文件，扫描阶段（几百毫秒）承担不起。
    //
    // 数的是文件名而不是文件：库里可能同时存在 `123.vpk` 和 `123/123.vpk`
    // （安装到游戏留下的硬链接、或早期导入的残留），那是同一份 MOD 的两份拷贝，
    // 不是两个版本，数成两个会让「多版本」标签凭空出现、详情里还列不出来。
    let mut names: std::collections::HashMap<String, std::collections::HashSet<String>> =
        std::collections::HashMap::new();
    for entry in mods.iter() {
        if entry.archive.is_some() {
            continue;
        }
        let file = entry
            .file_name
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or(&entry.file_name)
            .to_ascii_lowercase();
        names
            .entry(version_base(&entry.file_name))
            .or_default()
            .insert(file);
    }
    for entry in mods.iter_mut() {
        entry.versions = names
            .get(&version_base(&entry.file_name))
            .map(|set| set.len() as u32)
            .unwrap_or(1);
    }

    // 多版本：把「这一组到底算不算在游戏里」和「选中的是哪一份」定下来。
    //
    // `enabled` 是逐文件算出来的（文件在 addons 里、addonlist 里是 "1"），可同一份
    // MOD 的几个版本是**一个整体**：旧版还在 addons 里跑着时，列表上那条（当前版本）
    // 若照旧显示「已禁用」，用户看到的就是「界面说关着，游戏里还在加载旧版」。
    // 所以整组取并集——任一份在跑，这组就算启用。
    //
    // 选中的那一份按这个顺序定：磁盘上真在跑的那份 > 用户上次记下的（`versions.json`）
    // > 当前版本（没有 `_vN`）> 最新的一份。磁盘优先是因为它才是事实，两者不一致时
    // 照事实显示，免得用户以为自己点错了。
    let picks = crate::mods_meta::read_picks(addons_dir);
    let mut groups: std::collections::HashMap<String, Vec<usize>> =
        std::collections::HashMap::new();
    for (idx, entry) in mods.iter().enumerate() {
        if entry.archive.is_some() {
            continue;
        }
        groups
            .entry(version_base(&entry.file_name))
            .or_default()
            .push(idx);
    }
    for (base, idxs) in groups {
        // 只有「一个基名下确实有不同文件名」才算多版本：同一版本的拷贝（硬链接、
        // 导入残留）不算，它们本来就是一回事
        let distinct = names.get(&base).map(|set| set.len()).unwrap_or(1);
        if idxs.len() < 2 || distinct < 2 {
            continue;
        }
        let file_key = |idx: usize| -> String {
            mods[idx]
                .file_name
                .rsplit(['/', '\\'])
                .next()
                .unwrap_or(&mods[idx].file_name)
                .to_ascii_lowercase()
        };
        let any_enabled = idxs.iter().any(|idx| mods[*idx].enabled);
        // 正在跑的那份。正常情况下只有一份；老状态里可能有两份同时启用（那条 bug 的
        // 残留），取最新的那份当选中——它就是用户最近一次装进游戏的
        let live = idxs
            .iter()
            .copied()
            .filter(|idx| mods[*idx].enabled)
            .max_by_key(|idx| mods[*idx].modified_at);
        let remembered = picks
            .get(&base)
            .and_then(|want| idxs.iter().copied().find(|idx| &file_key(*idx) == want));
        let current = idxs
            .iter()
            .copied()
            .find(|idx| is_current_version(&mods[*idx].file_name));
        let newest = idxs
            .iter()
            .copied()
            .max_by_key(|idx| mods[*idx].modified_at);
        let Some(picked) = live.or(remembered).or(current).or(newest) else {
            continue;
        };
        let picked_name = file_key(picked);
        for idx in idxs {
            mods[idx].enabled = any_enabled;
            mods[idx].active_version = Some(picked_name.clone());
        }
    }

    // 已启用的排在前面，其次按标题排序
    mods.sort_by(|a, b| {
        b.enabled
            .cmp(&a.enabled)
            .then_with(|| a.title.to_lowercase().cmp(&b.title.to_lowercase()))
    });
}

/// 只重算这些文件所在的版本组，别的行不动。
///
/// 「校验 / 更新一个包」之后用它代替整库重扫：校验只会改动这一两个文件（更新时
/// 还会多出 `_vN`），把整组重算一遍就够了。组是闭包的 —— 同基名的兄弟一起算，
/// 所以「多版本份数」「启用并集」「选中哪一份」与整库扫描的结果一致。
pub fn refresh_groups(
    addons_dir: &Path,
    list: &dyn EnabledSource,
    cache: &mut ScanCache,
    files: &[String],
) -> Vec<ModEntry> {
    if files.is_empty() {
        return Vec::new();
    }
    let bases: std::collections::HashSet<String> =
        files.iter().map(|f| version_base(f)).collect();
    let mut mods: Vec<ModEntry> = scan_candidates(addons_dir)
        .into_iter()
        .filter(|c| bases.contains(&version_base(&c.rel)))
        .map(|c| {
            load_mod_cached(
                &c.rel,
                &c.abs,
                addons_dir,
                list,
                cache,
                c.siblings.as_deref(),
            )
        })
        .collect();
    finalize_versions(addons_dir, &mut mods);
    mods
}

/// 全库文件名清单（只 `read_dir`，不 stat）—— 给「加载顺序对账」用。
pub fn file_names(addons_dir: &Path) -> Vec<String> {
    scan_candidates(addons_dir)
        .into_iter()
        .map(|c| c.rel)
        .collect()
}

/// 读封面图，返回 data URI。
///
/// 为什么不去解包：取一张图要把整个 VPK 索引拉一遍，几百 MB 的包在机械盘上
/// 一次 400~600ms，滚一下列表就是几十次——这就是「缩略图加载很慢」的全部原因。
/// 现在口径统一成「磁盘上那张工坊封面（`<id>.<ext>`，由 `cover_path` 定位）」，
/// 一次读几十 KB，实测 2~6ms；找不到就返回 `None`，界面显示占位图。
pub fn read_cover_from_meta(abs_path: &Path) -> AppResult<Option<String>> {
    let meta = read_folder_meta(abs_path);
    let Some(path) = cover_path_with(abs_path, meta.as_ref()) else {
        return Ok(None);
    };
    let Ok(bytes) = std::fs::read(&path) else {
        return Ok(None);
    };
    if bytes.is_empty() {
        return Ok(None);
    }
    Ok(Some(data_uri(&bytes)))
}

fn data_uri(bytes: &[u8]) -> String {
    use base64::Engine;

    let mime = if bytes.starts_with(&[0x89, b'P', b'N', b'G']) {
        "image/png"
    } else if bytes.starts_with(&[0xFF, 0xD8]) {
        "image/jpeg"
    } else if bytes.starts_with(b"GIF8") {
        "image/gif"
    } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        "image/webp"
    } else {
        "image/jpeg"
    };
    let encoded = base64::engine::general_purpose::STANDARD.encode(bytes);
    format!("data:{mime};base64,{encoded}")
}

/// 读详情：缓存齐全时一次 vpk 都不开，直接拼出来；否则打开重算并交调用方落盘。
///
/// 调用方通过 [`detail_caches_fresh_from`] 从同一个 `meta.json` 取出三份缓存：
/// 拆包分析 / 质检 / 详情字段。全都命中才走快路径——缺一样就说明是老数据或
/// 文件刚换过，那部分重算；已经读到的 `meta` 继续复用，不重复解析大 JSON。
///
/// 返回 `ModDetail` 和「这趟新算出来、需要写回 meta.json 的详情字段」；命中缓存
/// 时后者为 `None`，不会触发任何写盘。
pub fn read_detail_cached(
    abs_path: &Path,
    list: &dyn EnabledSource,
    rel_name: &str,
    caches: Option<DetailCaches>,
) -> AppResult<(ModDetail, Option<DetailCache>)> {
    match caches {
        Some(caches) => read_detail_impl(
            abs_path,
            list,
            rel_name,
            caches.analysis,
            caches.qc,
            caches.detail,
            Some(caches.meta),
        ),
        None => read_detail_impl(abs_path, list, rel_name, None, None, None, None),
    }
}

fn read_detail_impl(
    abs_path: &Path,
    list: &dyn EnabledSource,
    rel_name: &str,
    cached: Option<ModAnalysis>,
    cached_qc: Option<crate::qc::QcReport>,
    cached_detail: Option<DetailCache>,
    meta: Option<FolderMeta>,
) -> AppResult<(ModDetail, Option<DetailCache>)> {
    if cached.is_some() && cached_qc.is_some() && cached_detail.is_some() {
        let analysis = cached.unwrap();
        let qc = cached_qc.unwrap();
        let detail = cached_detail.unwrap();
        let mut entry = entry_skeleton(rel_name, abs_path, list);
        // addoninfo 那份字段从详情缓存填回 entry，和 fill_from_vpk 的口径一致
        entry.valid = true;
        entry.has_image = cover_path_with(abs_path, meta.as_ref()).is_some();
        entry.title = detail.title.clone().unwrap_or_else(|| entry.title);
        entry.author = detail.author.clone();
        entry.version = detail.version.clone();
        // 标签不在详情缓存里：统一由 `finish_entry` 从 `meta.json` 的工坊官方标签填
        entry.description = detail
            .description
            .chars()
            .take(MAX_DESCRIPTION_CHARS)
            .collect::<String>()
            .into();
        entry = finish_entry(entry, meta.as_ref());
        let detail_out = ModDetail {
            entry,
            description: detail.description,
            addon_info_raw: detail.addon_info_raw,
            vpk_version: Some(analysis.vpk_version),
            file_count: analysis.file_count,
            analysis: Some(analysis),
            map_info: detail.map_info,
            qc: Some(qc),
        };
        return Ok((detail_out, None));
    }

    // 缓存不全：开一次 vpk，把 addoninfo / 地图 / 质检 / 拆包全算出来。
    // 目录树这一次读进内存后一路复用，不重复开。
    let vpk = VpkArchive::open(abs_path)?;
    let entry = load_mod_with_vpk_and_meta(rel_name, abs_path, list, &vpk, meta.as_ref());
    let addon_info_raw = read_addoninfo(&vpk).unwrap_or_default();
    let addon = parse_addoninfo(&addon_info_raw);
    let description = addon.description.clone().unwrap_or_default();
    let map_info = mapinfo::read_map_info(&vpk);
    let analysis = cached.unwrap_or_else(|| analyze_archive(&vpk));
    let qc = cached_qc.unwrap_or_else(|| crate::qc::inspect_vpk(&vpk, now_millis()));
    let cache = DetailCache {
        addon_info_raw: addon_info_raw.clone(),
        description: description.clone(),
        title: addon.title,
        author: addon.author,
        version: addon.version,
        map_info: map_info.clone(),
    };
    let detail_out = ModDetail {
        entry,
        description,
        addon_info_raw,
        vpk_version: Some(vpk.version),
        file_count: vpk.entries.len(),
        analysis: Some(analysis),
        map_info,
        qc: Some(qc),
    };
    Ok((detail_out, Some(cache)))
}

/// 拆包分析：读目录树，统计文件数、解包体积、内容类型分布。
///
/// 不做真正的全量解包（一个几百 MB 的 mod 没必要为了看统计解一遍），
/// `preload + length` 就是解包后的真实大小。
pub fn analyze_vpk(abs_path: &Path) -> AppResult<ModAnalysis> {
    let vpk = VpkArchive::open(abs_path)?;
    Ok(analyze_archive(&vpk))
}

/// 目录树已经在手时的统计（不再读盘），详情页和「重新分析」共用同一份口径。
pub fn analyze_archive(vpk: &VpkArchive) -> ModAnalysis {
    let mut dirs: std::collections::BTreeMap<String, DirCount> = std::collections::BTreeMap::new();
    let mut total_bytes = 0u64;
    let mut stored_bytes = 0u64;

    for entry in &vpk.entries {
        let size = entry.preload.len() as u64 + entry.length as u64;
        total_bytes += size;
        stored_bytes += entry.length as u64;

        let top = entry.path.split('/').next().unwrap_or("").to_string();
        let bucket = dirs.entry(top.clone()).or_insert_with(|| DirCount {
            dir: top.clone(),
            ..Default::default()
        });
        bucket.files += 1;
        bucket.bytes += size;
    }

    let mut top_dirs: Vec<DirCount> = dirs.into_values().collect();
    top_dirs.sort_by_key(|dir| std::cmp::Reverse(dir.bytes));
    top_dirs.truncate(8);

    ModAnalysis {
        file_count: vpk.entries.len(),
        total_bytes,
        stored_bytes,
        vpk_version: vpk.version,
        top_dirs,
        analyzed_at: now_millis(),
    }
}

/// 把 addonlist 里的相对名解析成真实路径，并保证不会越出 addons 目录。
pub fn resolve_inside(addons_dir: &Path, rel_name: &str) -> AppResult<PathBuf> {
    if rel_name.contains("..") || rel_name.starts_with('/') || rel_name.starts_with('\\') {
        return Err(AppError::InvalidPath(rel_name.to_string()));
    }
    let joined = addons_dir.join(rel_name.replace('/', std::path::MAIN_SEPARATOR_STR));
    let canonical_root = addons_dir
        .canonicalize()
        .map_err(|e| AppError::InvalidPath(format!("{e}")))?;
    let canonical = joined
        .canonicalize()
        .map_err(|_| AppError::InvalidPath(format!("文件不存在: {rel_name}")))?;

    if !canonical.starts_with(&canonical_root) {
        return Err(AppError::InvalidPath(rel_name.to_string()));
    }
    Ok(canonical)
}

pub fn now_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// 算文件的 sha1（流式读，不把整个 VPK 读进内存）。
///
/// 这是 MOD 的**内容身份**：文件名会变（`_v1` 后缀、手动改名），addoninfo 里的
/// version 作者常常不写或写得随意，只有哈希能回答「这两个文件是不是同一份东西」。
pub fn file_sha1(path: &Path) -> AppResult<String> {
    file_sha1_with_progress(path, |_, _| {})
}

/// 同 `file_sha1`，额外按块回报 `(已读字节, 总字节)`。
///
/// 校验单条时这是**唯一**一段能给出真实比例的耗时（其余步骤都是「开个文件、
/// 解析个头」级别），所以进度浮层靠它把 47% 那一段撑住，不然几 GB 的整合包
/// 会在最后卡住十几秒。
pub fn file_sha1_with_progress<F>(path: &Path, mut on_progress: F) -> AppResult<String>
where
    F: FnMut(u64, u64),
{
    use std::io::Read;

    let total = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    let mut done: u64 = 0;
    let mut file = std::fs::File::open(path)
        .map_err(|e| AppError::other(format!("打不开文件，没法算 sha1：{e}")))?;
    let mut hasher = crate::sha1::Sha1::new();
    let mut buffer = vec![0u8; 256 * 1024];
    loop {
        let read = file
            .read(&mut buffer)
            .map_err(|e| AppError::other(format!("读文件失败（算 sha1）：{e}")))?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
        done += read as u64;
        if total > 0 {
            on_progress(done, total);
        }
    }
    Ok(hasher.finish_hex())
}

/// 去掉版本后缀后的「基名」，用来认出同一 MOD 的多个版本。
///
/// 保旧版时我们写的是 `<id>_v1.vpk`，所以 `workshop/123.vpk` 和
/// `workshop/123_v1.vpk` 必须归成同一个基名 `123`，否则界面上两份各算各的，
/// 既标不出「多」也认不出版本关系。只认我们自己产生的 `_v<数字>` 后缀，
/// 不碰作者本来就叫 `xxx_v2` 的文件（那种没有 `_v1` 兄弟时也就只有一份）。
pub fn version_base(file_name: &str) -> String {
    let name = file_name.rsplit(['/', '\\']).next().unwrap_or(file_name);
    let stem = match name.rfind('.') {
        Some(dot) if dot > 0 => &name[..dot],
        _ => name,
    };
    let lower = stem.to_ascii_lowercase();
    // 循环剥：`_v1_v2` 这种理论上不会出现，但剥干净更稳
    let mut base = lower.as_str();
    while let Some(pos) = base.rfind("_v") {
        let tail = &base[pos + 2..];
        if !tail.is_empty() && tail.chars().all(|c| c.is_ascii_digit()) {
            base = &base[..pos];
        } else {
            break;
        }
    }
    base.to_string()
}

/// 当前版本（文件名没有 `_vN` 后缀）。多版本里它就是「最新」的那份。
///
/// 检查更新也要用它：同一个工坊物品在库里可能留着几份（`<id>.vpk` + `<id>_v1.vpk`），
/// 得挑出当前这份当代表，其余算「同组的旧版」。
pub fn is_current_version(file_name: &str) -> bool {
    let name = file_name.rsplit(['/', '\\']).next().unwrap_or(file_name);
    let stem = match name.rfind('.') {
        Some(dot) if dot > 0 => &name[..dot],
        _ => name,
    };
    version_base(file_name) == stem.to_ascii_lowercase()
}

/// `oldVersions` 的键：只看文件名、统一小写。
///
/// 同一文件夹里的文件名本来就唯一，版本又都住在这个文件夹里，所以不带目录也不
/// 会撞。小写是因为 Windows 上 `384_ V1.VPK` 和 `384_v1.vpk` 是同一个文件。
fn file_key(file_name: &str) -> String {
    file_name
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(file_name)
        .to_ascii_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::l4d2::addonlist::EnabledSource;

    struct AllEnabled;

    impl EnabledSource for AllEnabled {
        fn is_enabled(&self, _rel_name: &str, default: bool) -> bool {
            default
        }
    }

    /// 来源自愈：`meta.json` 丢了 `workshopId` 也得认出这是工坊下的那份
    #[test]
    fn workshop_id_from_layout() {
        assert_eq!(
            workshop_id_from_path("3847237298/3847237298.vpk").as_deref(),
            Some("3847237298")
        );
        assert_eq!(
            workshop_id_from_path("3847237298/3847237298_v1.vpk").as_deref(),
            Some("3847237298")
        );
        // 对不上的一律不认：手动导入、游戏库的平铺文件、名字和目录不一致
        assert!(workshop_id_from_path("3847237298/other.vpk").is_none());
        assert!(workshop_id_from_path("workshop/3847237298.vpk").is_none());
        assert!(workshop_id_from_path("my_mod/my_mod.vpk").is_none());
        assert!(workshop_id_from_path("3847237298.vpk").is_none());
    }

    /// `workshop_id_or_path`：meta 里的 id 优先；缺字段时按存放形状回认
    #[test]
    fn workshop_id_prefers_meta_then_layout() {
        let mut meta = FolderMeta::default();
        let rel = "3825417222/3825417222.vpk";
        // meta.json 丢了 workshopId（老数据 / 写盘被打断）：靠 `<id>/<id>.vpk` 认回来
        assert_eq!(workshop_id_or_path(&meta, rel).as_deref(), Some("3825417222"));
        // 空串和纯空白也算「没记」
        meta.workshop_id = Some("   ".into());
        assert_eq!(workshop_id_or_path(&meta, rel).as_deref(), Some("3825417222"));
        // meta 自己记着就用它（哪怕和文件名对不上，那是用户改过名的情况）
        meta.workshop_id = Some("1234567890".into());
        assert_eq!(workshop_id_or_path(&meta, rel).as_deref(), Some("1234567890"));
        // 本地导入（文件夹名来自标题）两个来源都没有
        let local = "use_pill/use_pill.vpk";
        assert!(workshop_id_or_path(&FolderMeta::default(), local).is_none());
    }

    /// 多版本那组的口径：只有旧版在游戏里跑着时，这份 MOD **就是**启用状态
    /// （以前逐文件算，列表那条显示「已禁用」而旧版还在加载，等于说谎）；
    /// 选中的那份按「在跑的 > 上次记下的 > 当前版本」定。
    #[test]
    fn scan_multi_version_marks_group_live_and_pick() {
        /// 只有 `_v1`（旧版）这一份启用 —— 就是「列表显示禁用、旧版却在跑」那个状态
        struct OnlyOld;
        impl EnabledSource for OnlyOld {
            fn is_enabled(&self, rel_name: &str, _default: bool) -> bool {
                rel_name.ends_with("_v1.vpk")
            }
        }
        struct NoneEnabled;
        impl EnabledSource for NoneEnabled {
            fn is_enabled(&self, _rel_name: &str, _default: bool) -> bool {
                false
            }
        }

        let dir = std::env::temp_dir().join(format!("l4d2_multiver_{}", now_millis()));
        let mod_dir = dir.join("123");
        std::fs::create_dir_all(&mod_dir).unwrap();
        std::fs::write(mod_dir.join("123.vpk"), b"current").unwrap();
        std::fs::write(mod_dir.join("123_v1.vpk"), b"old").unwrap();

        let (mods, _) = scan(&dir, &OnlyOld);
        assert_eq!(mods.len(), 2, "多版本两个文件各占一条");
        assert!(
            mods.iter().all(|m| m.enabled),
            "旧版还在游戏里跑着，整组都算启用"
        );
        assert!(mods
            .iter()
            .all(|m| m.active_version.as_deref() == Some("123_v1.vpk")));
        assert!(mods.iter().all(|m| m.versions == 2));

        // 全部关掉：没有在跑的那份，回落到当前版本
        let (mods, _) = scan(&dir, &NoneEnabled);
        assert!(mods.iter().all(|m| !m.enabled));
        assert!(mods
            .iter()
            .all(|m| m.active_version.as_deref() == Some("123.vpk")));

        // 用户选中了旧版 → 即使这份 MOD 关着也照它算，下次启用推的就是它
        crate::mods_meta::write_pick(&dir, "123", "123_v1.vpk").unwrap();
        let (mods, _) = scan(&dir, &NoneEnabled);
        assert!(mods
            .iter()
            .all(|m| m.active_version.as_deref() == Some("123_v1.vpk")));

        std::fs::remove_dir_all(&dir).ok();
    }

    /// `refresh_groups` 只碰点名的那个组：校验一个包之后用它替代整库重扫，
    /// 同一基名的兄弟（含更新时多出来的 `_vN`）要一起回来，别的组一个都不能带。
    #[test]
    fn refresh_groups_returns_whole_group_only() {
        struct NoneEnabled;
        impl EnabledSource for NoneEnabled {
            fn is_enabled(&self, _rel_name: &str, _default: bool) -> bool {
                false
            }
        }

        let dir = std::env::temp_dir().join(format!("l4d2_refresh_{}", now_millis()));
        for (sub, name) in [
            ("123", "123.vpk"),
            ("123", "123_v1.vpk"),
            ("456", "456.vpk"),
        ] {
            let mod_dir = dir.join(sub);
            std::fs::create_dir_all(&mod_dir).unwrap();
            std::fs::write(mod_dir.join(name), b"stub").unwrap();
        }

        let mut cache = ScanCache::load(&dir);
        let mods = refresh_groups(&dir, &NoneEnabled, &mut cache, &["123/123.vpk".to_string()]);

        let mut names: Vec<&str> = mods.iter().map(|m| m.file_name.as_str()).collect();
        names.sort();
        assert_eq!(names, ["123/123.vpk", "123/123_v1.vpk"]);
        assert!(mods.iter().all(|m| m.versions == 2), "组内份数要按整组算");
        assert!(
            !mods.iter().any(|m| m.file_name.starts_with("456/")),
            "别的组不能被顺带刷进来"
        );

        // 点名一个不存在的文件：什么都不返回，别凭空造行
        assert!(refresh_groups(&dir, &NoneEnabled, &mut cache, &["999.vpk".to_string()]).is_empty());
        assert!(refresh_groups(&dir, &NoneEnabled, &mut cache, &[]).is_empty());

        std::fs::remove_dir_all(&dir).ok();
    }

    /// `meta.json` 的 `author` 现在存 SteamID64：缓存里有昵称就用昵称，
    /// 没有就把 id 原样交给界面（显示成 `SteamID …`，而不是「未知」）。
    #[test]
    fn folder_meta_author_is_id_or_snapshot() {
        let named = FolderMeta {
            author: Some("张三".into()),
            ..Default::default()
        };
        assert_eq!(author_from_meta(&named).as_deref(), Some("张三"));

        // 纯数字 = SteamID64；作者缓存里没有就原样返回，界面标成 SteamID
        let id_only = FolderMeta {
            author: Some("76561198000000000".into()),
            ..Default::default()
        };
        assert_eq!(
            author_from_meta(&id_only).as_deref(),
            Some("76561198000000000")
        );

        let with_snapshot = FolderMeta {
            author: Some("76561198000000000".into()),
            author_name: Some("张三".into()),
            ..Default::default()
        };
        assert_eq!(author_from_meta(&with_snapshot).as_deref(), Some("张三"));

        // author 为空时退回快照（缓存里没这个人，只能信 meta 里那份）
        let snapshot_only = FolderMeta {
            author_name: Some("张三".into()),
            ..Default::default()
        };
        assert_eq!(author_from_meta(&snapshot_only).as_deref(), Some("张三"));
    }

    /// 拆包分析跟着 MOD 走：写进它自己的 `meta.json`，文件一变就当过期，
    /// 而且不能把同一份 meta 里的工坊字段冲掉。
    #[test]
    fn folder_analysis_roundtrip_and_invalidation() {
        let dir = std::env::temp_dir().join(format!("l4d2_analysis_{}", now_millis()));
        std::fs::create_dir_all(&dir).unwrap();
        let vpk = dir.join("123.vpk");
        std::fs::write(&vpk, b"fake").unwrap();
        let (size, mtime) = file_stamp(&vpk);

        // 先放一份带工坊信息的 meta.json，写分析时它必须原样保留
        let seeded = FolderMeta {
            workshop_id: Some("123".into()),
            title: Some("原作标题".into()),
            ..Default::default()
        };
        write_folder_meta(&vpk, &seeded).unwrap();

        let analysis = ModAnalysis {
            file_count: 7,
            total_bytes: 1234,
            ..Default::default()
        };
        write_folder_analysis(&vpk, &analysis, size, mtime).unwrap();

        let meta = read_folder_meta(&vpk).unwrap();
        assert_eq!(
            meta.title.as_deref(),
            Some("原作标题"),
            "别的字段不能被冲掉"
        );
        assert_eq!(meta.analysis.as_ref().map(|a| a.file_count), Some(7));
        assert_eq!(meta.analysis_size, Some(size));
        assert_eq!(meta.analysis_mtime, Some(mtime));

        let fresh = analysis_fresh_from(&vpk, size, mtime).expect("文件没变应命中缓存");
        assert_eq!(fresh.file_count, 7);
        assert_eq!(fresh.total_bytes, 1234);

        // 文件被换过（这里换大小）→ 旧分析作废，宁可重算也不显示上一版的数字
        std::fs::write(&vpk, b"fake but longer").unwrap();
        let (size2, mtime2) = file_stamp(&vpk);
        assert!(analysis_fresh_from(&vpk, size2, mtime2).is_none());

        std::fs::remove_dir_all(&dir).ok();
    }

    /// 内容标签也存在 MOD 自己的 `meta.json`：版本或文件状态变了就作废。
    #[test]
    fn folder_content_tags_roundtrip_and_invalidation() {
        let dir = std::env::temp_dir().join(format!("l4d2_tags_{}", now_millis()));
        std::fs::create_dir_all(&dir).unwrap();
        let vpk = dir.join("123.vpk");
        std::fs::write(&vpk, b"fake").unwrap();
        let (size, mtime) = file_stamp(&vpk);

        write_folder_content_tags(&vpk, &["地图".into(), "材质贴图".into()], size, mtime).unwrap();

        let meta = read_folder_meta(&vpk).unwrap();
        assert_eq!(meta.content_tags, vec!["地图", "材质贴图"]);
        assert_eq!(meta.content_tags_v, Some(crate::content_tags::VERSION));
        let fresh = content_tags_fresh_from(&meta, "123.vpk", size, mtime).expect("文件没变应命中");
        assert_eq!(fresh.len(), 2);

        // 文件被换过（这里换大小）→ 旧标签作废，不能让新版本顶着旧标签
        std::fs::write(&vpk, b"fake but longer").unwrap();
        let (size2, mtime2) = file_stamp(&vpk);
        assert!(content_tags_fresh_from(&meta, "123.vpk", size2, mtime2).is_none());

        // 算法版本变了 → 同样作废，下次扫描重算
        let mut stale = meta.clone();
        stale.content_tags_v = Some(crate::content_tags::VERSION - 1);
        assert!(content_tags_fresh_from(&stale, "123.vpk", size, mtime).is_none());

        std::fs::remove_dir_all(&dir).ok();
    }

    /// 多版本各自的事实互不干扰：给旧版写一套，当前版本一个字节都不该动。
    ///
    /// 改之前这些字段都是单槽，谁最后被算一次槽里就是谁的——切到旧版看到新版的
    /// 拆包结果，切回来又得重算一遍。
    #[test]
    fn old_version_facts_stay_separate() {
        let dir = std::env::temp_dir().join(format!("l4d2_oldfacts_{}", now_millis()));
        std::fs::create_dir_all(&dir).unwrap();
        let current = dir.join("123.vpk");
        let old = dir.join("123_v1.vpk");
        std::fs::write(&current, b"new version").unwrap();
        std::fs::write(&old, b"old").unwrap();
        let (new_size, new_mtime) = file_stamp(&current);
        let (old_size, old_mtime) = file_stamp(&old);

        write_folder_analysis(
            &current,
            &ModAnalysis {
                file_count: 400,
                ..Default::default()
            },
            new_size,
            new_mtime,
        )
        .unwrap();
        write_folder_content_tags(&current, &["角色".into()], new_size, new_mtime).unwrap();

        write_folder_analysis(
            &old,
            &ModAnalysis {
                file_count: 388,
                ..Default::default()
            },
            old_size,
            old_mtime,
        )
        .unwrap();
        write_folder_content_tags(&old, &["地图".into()], old_size, old_mtime).unwrap();

        let meta = read_folder_meta(&current).unwrap();
        // 顶层仍是当前版本那份
        assert_eq!(meta.analysis.as_ref().map(|a| a.file_count), Some(400));
        assert_eq!(meta.content_tags, vec!["角色".to_string()]);
        // 旧版在自己的条目里
        let entry = meta.old_version("123_v1.vpk", old_size, old_mtime).unwrap();
        assert_eq!(entry.analysis.as_ref().map(|a| a.file_count), Some(388));
        assert_eq!(entry.content_tags, vec!["地图".to_string()]);
        // 两份文件各自命中自己的缓存，不会串
        assert_eq!(
            analysis_fresh_from(&current, new_size, new_mtime)
                .map(|a| a.file_count)
                .unwrap(),
            400
        );
        assert_eq!(
            analysis_fresh_from(&old, old_size, old_mtime)
                .map(|a| a.file_count)
                .unwrap(),
            388
        );
        // 旧版基线对不上时，不许借顶层那套
        assert!(analysis_fresh_from(&old, new_size, new_mtime).is_none());
        assert!(meta
            .old_version("123_v1.vpk", new_size, new_mtime)
            .is_none());

        std::fs::remove_dir_all(&dir).ok();
    }

    /// 更新留档：旧文件只是改了名，已经算过的东西该跟着过去，别让人等重算。
    #[test]
    fn hand_off_copies_current_facts_to_old_version() {
        let mut meta = FolderMeta {
            sha1: Some("abc123".into()),
            sha1_size: Some(10),
            sha1_mtime: Some(20),
            file_count: Some(7),
            files: vec!["materials/a.vtf".into()],
            content_tags: vec!["角色".into()],
            content_tags_v: Some(crate::content_tags::VERSION),
            content_tags_size: Some(10),
            content_tags_mtime: Some(20),
            ..Default::default()
        };
        meta.analysis = Some(ModAnalysis {
            file_count: 7,
            ..Default::default()
        });
        meta.analysis_size = Some(10);
        meta.analysis_mtime = Some(20);

        meta.hand_off_current_to("123_v1.vpk", 10, 20);
        let entry = meta.old_version("123_v1.vpk", 10, 20).expect("应抄过去");
        assert_eq!(entry.sha1.as_deref(), Some("abc123"));
        assert_eq!(entry.file_count, Some(7));
        assert_eq!(entry.files, vec!["materials/a.vtf".to_string()]);
        assert_eq!(entry.content_tags, vec!["角色".to_string()]);
        assert_eq!(
            entry.analysis.as_ref().map(|a| a.file_count),
            Some(7),
            "拆包结果也要跟过去"
        );

        // 基线对不上（文件在算完之后被换过）：一个字都不抄，宁可重算
        let mut dirty = FolderMeta {
            sha1: Some("stale".into()),
            sha1_size: Some(1),
            sha1_mtime: Some(2),
            ..Default::default()
        };
        dirty.analysis = Some(ModAnalysis {
            file_count: 9,
            ..Default::default()
        });
        dirty.analysis_size = Some(1);
        dirty.analysis_mtime = Some(2);
        dirty.hand_off_current_to("123_v2.vpk", 99, 88);
        assert!(dirty.old_version("123_v2.vpk", 99, 88).is_none());
    }
    #[test]
    fn empty_dir_produces_no_warnings() {
        let dir = std::env::temp_dir().join(format!("l4d2_scan_empty_{}", now_millis()));
        std::fs::create_dir_all(&dir).unwrap();

        let (mods, warnings) = scan(&dir, &AllEnabled);
        assert!(mods.is_empty());
        assert!(warnings.is_empty(), "空目录不该有警告: {warnings:?}");

        std::fs::remove_dir_all(&dir).ok();
    }

    /// 动图封面：`save_cover` 按魔数会写出 `addonimage.gif`，扫描时必须认得，
    /// 否则工坊那 51 个动图预览等于白下（列表还是空图标）。
    #[test]
    fn gif_cover_counts_as_image() {
        let dir = std::env::temp_dir().join(format!("l4d2_cover_gif_{}", now_millis()));
        std::fs::create_dir_all(&dir).unwrap();
        let vpk = dir.join("123.vpk");
        std::fs::write(&vpk, b"not a real vpk").unwrap();
        std::fs::write(dir.join("addonimage.gif"), b"GIF89a....").unwrap();

        assert_eq!(
            cover_path(&vpk).and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned())),
            Some("addonimage.gif".to_string())
        );

        std::fs::remove_dir_all(&dir).ok();
    }

    /// 扫描缓存的核心承诺：文件没动就别再解析；vpk 或 meta.json 一动就必须重扫。
    ///
    /// 这里不检查「解析得更快」，只看命中/未命中次数——时间断言在 CI 上必然是
    /// flaky，而次数能精确说明走了哪条路。
    #[test]
    fn scan_cache_reuses_unchanged_files() {
        let dir = std::env::temp_dir().join(format!("l4d2_scan_cache_{}", now_millis()));
        let mod_dir = dir.join("123");
        std::fs::create_dir_all(&mod_dir).unwrap();
        let vpk = mod_dir.join("123.vpk");
        std::fs::write(&vpk, b"not a real vpk").unwrap();
        std::fs::write(
            mod_dir.join("meta.json"),
            r#"{"workshopId":"123","title":"原始标题"}"#,
        )
        .unwrap();

        // 第一次：没有缓存，全部未命中
        let mut cache = ScanCache::load(&dir);
        let (mods, _) = scan_with(&dir, &AllEnabled, Some(&mut cache), |_, _| {});
        assert_eq!(mods.len(), 1);
        assert_eq!(mods[0].workshop_title.as_deref(), Some("原始标题"));
        assert_eq!((cache.hits, cache.misses), (0, 1));
        cache.save().unwrap();
        assert!(
            dir.join(".saferoom/scan-cache.json").is_file(),
            "缓存要落盘"
        );

        // 第二次：文件一个字节都没动 → 必须命中
        let mut cache = ScanCache::load(&dir);
        let (mods, _) = scan_with(&dir, &AllEnabled, Some(&mut cache), |_, _| {});
        assert_eq!((cache.hits, cache.misses), (1, 0), "文件没变应命中缓存");
        assert_eq!(mods[0].workshop_title.as_deref(), Some("原始标题"));

        // 只改 meta.json（补工坊信息就是这样）→ 必须重扫，否则列表标题一直是旧的
        std::fs::write(
            mod_dir.join("meta.json"),
            r#"{"workshopId":"123","title":"补完信息之后的标题"}"#,
        )
        .unwrap();
        let mut cache = ScanCache::load(&dir);
        let (mods, _) = scan_with(&dir, &AllEnabled, Some(&mut cache), |_, _| {});
        assert_eq!((cache.hits, cache.misses), (0, 1), "meta.json 变了要重扫");
        assert_eq!(
            mods[0].workshop_title.as_deref(),
            Some("补完信息之后的标题")
        );

        // vpk 换了内容 → 重扫
        std::fs::write(&vpk, b"not a real vpk, but this one is longer").unwrap();
        let mut cache = ScanCache::load(&dir);
        let (mods, _) = scan_with(&dir, &AllEnabled, Some(&mut cache), |_, _| {});
        assert_eq!((cache.hits, cache.misses), (0, 1), "vpk 变了要重扫");
        assert_eq!(mods.len(), 1);

        std::fs::remove_dir_all(&dir).ok();
    }

    /// 目录里多出封面文件（补封面时就是往 MOD 文件夹里丢 `addonimage.jpg`），
    /// vpk 和 meta.json 都没动，但 `hasImage` 必须跟着变。
    #[test]
    fn scan_cache_notices_new_cover_file() {
        let dir = std::env::temp_dir().join(format!("l4d2_cache_cover_{}", now_millis()));
        let mod_dir = dir.join("9");
        std::fs::create_dir_all(&mod_dir).unwrap();
        std::fs::write(mod_dir.join("9.vpk"), b"not a real vpk").unwrap();

        let mut cache = ScanCache::load(&dir);
        let (mods, _) = scan_with(&dir, &AllEnabled, Some(&mut cache), |_, _| {});
        assert!(!mods[0].has_image);
        cache.save().unwrap();

        // 往目录里写封面：vpk 与 meta.json 的 size/mtime 都不变，只有目录 mtime 变
        std::fs::write(mod_dir.join("addonimage.jpg"), b"\xFF\xD8\xFF\xD9").unwrap();

        let mut cache = ScanCache::load(&dir);
        let (mods, _) = scan_with(&dir, &AllEnabled, Some(&mut cache), |_, _| {});
        assert!(mods[0].has_image, "新加的封面要让缓存失效");

        std::fs::remove_dir_all(&dir).ok();
    }

    /// 前置依赖跟着 meta.json 存取：下载时写进去，扫描时读出来。
    /// 这里验证序列化往返（含老数据没有这个字段的情况）不丢依赖。
    #[test]
    fn required_items_survive_meta_roundtrip() {
        let mut meta = FolderMeta::default();
        meta.required_items = vec![crate::workshop::RequiredItem {
            id: "3367039820".to_string(),
            title: "Singleplayer Mode".to_string(),
            preview_url: None,
        }];
        let json = serde_json::to_string(&meta).unwrap();
        assert!(json.contains("requiredItems"), "{json}");
        let back: FolderMeta = serde_json::from_str(&json).unwrap();
        assert_eq!(back.required_items.len(), 1);
        assert_eq!(back.required_items[0].id, "3367039820");

        // 老 meta.json（没有这个字段）要能读成空依赖，不能报错
        let old: FolderMeta = serde_json::from_str(r#"{"title":"老数据"}"#).unwrap();
        assert!(old.required_items.is_empty());
    }

    /// 作者把原文标题升了版本、工坊中文页还停在旧版（实测 3838201491：
    /// 原文 `Dead Man v1.5`、中文 `“僵”死之人 v1.3`）时，中文标题的版本号要跟着原文走。
    #[test]
    fn cn_title_version_follows_original_title() {
        assert_eq!(
            sync_cn_title_version("Dead Man v1.5", "“僵”死之人 v1.3"),
            "“僵”死之人 v1.5"
        );
        // 大小写不同的同一版本不重写
        assert_eq!(
            sync_cn_title_version("Dead Man v1.5", "死人 V1.5"),
            "死人 V1.5"
        );
        // 多段版本号、带空格的写法
        assert_eq!(
            sync_cn_title_version("Foo v2.0.1", "福 v1.0"),
            "福 v2.0.1"
        );
        assert_eq!(
            sync_cn_title_version("Foo V 3", "福 v1"),
            "福 V 3"
        );
        // 中文标题没有版本号：不猜、不追加
        assert_eq!(
            sync_cn_title_version("Dead Man v1.5", "“僵”死之人"),
            "“僵”死之人"
        );
        // 原文标题没有版本号：中文那份原样保留
        assert_eq!(
            sync_cn_title_version("Dead Man", "“僵”死之人 v1.3"),
            "“僵”死之人 v1.3"
        );
        // 光秃秃的数字不算版本号（`Left 4 Dead 2`），`Lv5` 这种也不碰
        assert_eq!(
            sync_cn_title_version("Left 4 Dead 2", "求生之路 3"),
            "求生之路 3"
        );
        assert_eq!(
            sync_cn_title_version("Hero Lv5", "英雄 Lv1"),
            "英雄 Lv1"
        );
        // 空中文标题保持空串（`finish_entry` 不认空串当标题）
        assert_eq!(sync_cn_title_version("Dead Man v1.5", "  "), "");
    }

    /// `fill_workshop` 写入 meta 时就把版本号对齐，新下载的 MOD 不会先存下旧版本号。
    #[test]
    fn fill_workshop_syncs_cn_title_version() {
        let item = crate::workshop::WorkshopItem {
            id: "3838201491".to_string(),
            title: "Dead Man v1.5".to_string(),
            cn_title: Some("“僵”死之人 v1.3".to_string()),
            ..Default::default()
        };
        let mut meta = FolderMeta::default();
        meta.fill_workshop(&item);
        assert_eq!(meta.title.as_deref(), Some("Dead Man v1.5"));
        assert_eq!(meta.cn_title.as_deref(), Some("“僵”死之人 v1.5"));

        // 老 meta.json（cnTitle 还是 v1.3）+ 刷新到 v1.5：两次写入路径都要对齐
        let mut old = FolderMeta {
            title: Some("Dead Man v1.4".to_string()),
            cn_title: Some("“僵”死之人 v1.3".to_string()),
            ..Default::default()
        };
        old.refresh_workshop(&item);
        assert_eq!(old.title.as_deref(), Some("Dead Man v1.5"));
        assert_eq!(old.cn_title.as_deref(), Some("“僵”死之人 v1.5"));
    }

    /// 老的 `meta.json` + 扫描缓存命中时，列表拿到的中文标题也要是同步后的版本号。
    #[test]
    fn scan_syncs_stale_cn_title_even_on_cache_hit() {
        let dir = std::env::temp_dir().join(format!("l4d2_cn_sync_{}", now_millis()));
        let mod_dir = dir.join("3838201491");
        std::fs::create_dir_all(&mod_dir).unwrap();
        std::fs::write(mod_dir.join("3838201491.vpk"), b"not a real vpk").unwrap();
        std::fs::write(
            mod_dir.join("meta.json"),
            r#"{"workshopId":"3838201491","title":"Dead Man v1.5","cnTitle":"“僵”死之人 v1.3"}"#,
        )
        .unwrap();

        // 第一次：未命中缓存，走 finish_entry
        let mut cache = ScanCache::load(&dir);
        let (mods, _) = scan_with(&dir, &AllEnabled, Some(&mut cache), |_, _| {});
        assert_eq!(mods[0].workshop_title.as_deref(), Some("Dead Man v1.5"));
        assert_eq!(mods[0].cn_title.as_deref(), Some("“僵”死之人 v1.5"));
        cache.save().unwrap();

        // 第二次：文件没动、命中缓存（缓存里存的还是旧中文标题）→ 仍要同步
        let mut cached = ScanCache::load(&dir);
        let stale = cached.entries.get_mut("3838201491/3838201491.vpk").unwrap();
        stale.entry.cn_title = Some("“僵”死之人 v1.3".to_string());
        let (mods, _) = scan_with(&dir, &AllEnabled, Some(&mut cached), |_, _| {});
        assert_eq!(cached.hits, 1, "这次应该命中缓存");
        assert_eq!(mods[0].cn_title.as_deref(), Some("“僵”死之人 v1.5"));

        std::fs::remove_dir_all(&dir).ok();
    }
}
