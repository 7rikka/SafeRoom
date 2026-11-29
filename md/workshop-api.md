# 工坊解析用到的接口一览

本文记录 SafeRoom 解析 Steam 创意工坊（L4D2，appid `550`）时实际调用的接口：
请求方式、参数、返回里真正用到的字段，以及踩过的坑。

- 代码位置：`src-tauri/src/workshop.rs`（函数名在每节末尾标出）
- 想直接在命令行复现一遍、看真实返回 → [`workshop-curl.md`](./workshop-curl.md)（可直接粘的 curl）
- 默认全部**不需要 API key**，也不需要 SteamCMD；只读公开数据。
  首次启动要在「匿名 / 自带 Key」中选一种：匿名模式的工坊与服务器列表走内置中转、
  详情走匿名接口；自带 Key 模式所有有 Key 版的请求都带用户自己的 Key，**失败直接报错、不回退匿名**。
  见 [`workshop-official-api.md`](./workshop-official-api.md)
- 所有请求都走 `agent()`：`connect timeout 6s`、整体 `timeout 15s`、UA `SafeRoom/<版本>`（`USER_AGENT`，由 `CARGO_PKG_VERSION` 拼出）
- 代理策略：手填代理优先，没填就跟 Windows 系统代理；`cfg!(test)` 下强制直连
- 代理认证：`proxy_username` / `proxy_password` 两个字段（HTTP Basic）。真正用的时候由
  `Settings::proxy_url()` 拼成 `http://user:pass@host:port` 交给 ureq——它的 `Proxy` 字段是
  crate 内可见的，外面只能走 URL。密码里带 `@` / `:` 都安全（ureq 分别用 `rsplitn(2,'@')` 和小写
  `splitn(2,':')` 切）；界面/日志/`downloads.json` 里一律经 `mask_proxy()` 打成 `user:***@host`。

## 总览

| # | 接口 | 用途 | 域名 | 需要 key | 建议走代理 |
| - | --- | --- | --- | --- | --- |
| 1 | `ISteamRemoteStorage/GetPublishedFileDetails/v1/` | 物品详情（标题、大小、**直链**、作者）；匿名模式用，下载直链始终走它 | `api.steampowered.com` | 否 | 是（国内常不通） |
| 1.5 | `IPublishedFileService/GetDetails/v1/` | 自带 Key 模式用它取物品信息，失败直接报错 | `api.steampowered.com` | 是（用户自己申请） | 是 |
| 1.6 | `IPublishedFileService/QueryFiles/v1/` | **浏览列表**：排序 / 标签 / 搜索分页，每页固定 100 条。匿名模式经 Worker（客户端不带 key），自带 Key 模式客户端直连；参数见 [`workshop-official-api.md`](./workshop-official-api.md) 第 8 节 | `api.steampowered.com` | 自带 Key 模式为是 | 看模式的代理开关 |
| 2 | `ISteamRemoteStorage/GetCollectionDetails/v1/` | 判断是否合集、取子项 id | `api.steampowered.com` | 否 | 是 |
| 3 | `file_url` 直链 | 真正下 VPK 的 CDN | `cdn.steamusercontent.com` | 否 | 否（直连通常更快） |
| 4 | `steamcommunity.com/sharedfiles/filedetails/` | 抓中文标题/简介/作者昵称（HTML） | `steamcommunity.com` | 否 | 必须（有 DNS 污染） |
| 5 | `steamcommunity.com/profiles/<id>/?xml=1` | 作者昵称（**仅兜底**，网页抓不到时才用） | `steamcommunity.com` | 否 | 必须 |

## 1. 物品详情：`GetPublishedFileDetails`

> 匿名模式走这一节；自带 Key 模式改走 `IPublishedFileService/GetDetails`，
> 且失败不回退到这里。字段差异、归一化写在
> [`workshop-official-api.md`](./workshop-official-api.md)。**下载直链永远走本节这个匿名接口**
> （官方接口不返回 `file_url`，这是接口能力差异，不是回退）。

```http
POST https://api.steampowered.com/ISteamRemoteStorage/GetPublishedFileDetails/v1/
Content-Type: application/x-www-form-urlencoded

itemcount=1&publishedfileids[0]=2927231410
```

### 请求参数

| 参数 | 说明 |
| --- | --- |
| `itemcount` | 要查几个，必须和后面的 `publishedfileids[i]` 数量一致 |
| `publishedfileids[0..n]` | 物品 id，纯数字字符串 |
| `language` | 传了也没用（实测无效，中英文标题都一样），要中文得去抓网页，见第 4 节 |

### 批量

一次最多按 **100** 条一批（`DETAILS_PER_CALL`）。合集有 4 个子项时是**一次** `itemcount=4`
的请求，不是 4 次单查——否则 4 个物品要等 4 个 RTT。

### 返回（`/response/publishedfiledetails[]`）

```json
{
  "response": {
    "result": 1,
    "resultcount": 1,
    "publishedfiledetails": [
      {
        "publishedfileid": "2927231410",
        "result": 1,
        "title": "Silent Hill 1 (1/4)",
        "description": "This version of Silent Hill 1 by Leafo ...",
        "creator": "76561190000000000",
        "consumer_app_id": 550,
        "filename": "myl4d2addons/silenthill1.vpk",
        "file_size": "299639675",
        "file_url": "https://cdn.steamusercontent.com/ugc/36688218925599031/98BB91B0.../",
        "hcontent_file": "36688218925599031",
        "preview_url": "https://images.steamusercontent.com/ugc/2038477194888304101/C139B6.../",
        "time_created": 1675337828,
        "time_updated": 1733769858,
        "visibility": 0,
        "banned": 0,
        "tags": [{ "tag": "Campaigns" }, { "tag": "Realism" }],
        "subscriptions": 111683,
        "favorited": 9963,
        "views": 288129
      }
    ]
  }
}
```

真正用到的字段：

| 字段 | 映射到 | 备注 |
| --- | --- | --- |
| `result` | — | `1` = 正常；其它（如 `9`）= 不存在 / 私有 / 已删除 |
| `publishedfileid` | `id` | 批量查时靠它把结果对回请求 |
| `title` | `title` | 空则回退「未命名物品」 |
| `description` | `description` + `descriptionSegments` | 含 BBCode，解析成分段后截断到 4000 字（`prepare_description`） |
| `creator` | `authorSteamId` | SteamID64；昵称优先从第 4 节网页里取，抓不到才用第 5 节 XML |
| `filename` | `filename` | **合集时这里是封面 jpg**，见第 2 节 |
| `file_size` | `fileSize` | **字符串**（`"299639675"`），按数字取会永远得 0 |
| `file_url` | 下载直链 | 见第 3 节 |
| `hcontent_file` | `ugcId` | CDN 内容 id，排查用；**不再**拿它去换直链（`GetUGCFileDetails` 现在要 key） |
| `preview_url` | `previewUrl` | 封面，界面直接用 |
| `time_created` / `time_updated` | `…At` | 接口给 **Unix 秒**，代码里 ×1000 换成毫秒 |
| `tags[].tag` | `tags` | 界面显示的分类；**丢失了「Game Content / Game Modes」分组**，分组只能从网页取（第 4 节） |
| `subscriptions` / `favorited` / `views` | 同名字段 | 详情页显示热度；`views` 就是工坊页的「不重复访客数」 |
| `lifetime_favorited` | `lifetimeFavorited` | 工坊页的「不重复收藏总计」（`favorited` 是当前收藏人数） |

> 工坊页右侧那三个数字全在接口里，**不需要抓网页**：
> `views`（不重复访客数）、`favorited`（当前收藏人数）、`lifetime_favorited`（不重复收藏总计）。
> 只有**星级、评价数、标签分组、作者昵称**拿不到，要走第 4 节的 HTML。
>
> `tags[].tag` 是列表「标签」列与筛选弹窗的唯一来源：vpk 的 `addoninfo.txt` 基本不写
> `addonTags`，没有这份就永远显示「—」。下载完成时写进 MOD 的 `meta.json`，
> 旧 MOD 由启动后的 `mods_backfill_titles` 补（`workshop::item_meta`）。

### 容错

- 网络层失败会**重试一次**（间隔 600ms），因为跨境链路上「连上了但不回包」很常见
- HTTP 状态码有中文映射：`403` 提示可能需要代理、`429` 提示请求过于频繁（`status_text`）
- 响应不是 JSON 时抛 `Steam 返回格式异常`，不会把 HTML 错误页当数据

> 函数：`details_json`（批量） / `detail_json`（单条，额外校验 `result != 1`） / `item_from_detail`（纯函数映射，可离线测）

## 2. 合集：`GetCollectionDetails`

```http
POST https://api.steampowered.com/ISteamRemoteStorage/GetCollectionDetails/v1/
Content-Type: application/x-www-form-urlencoded

collectioncount=1&publishedfileids[0]=2927240371
```

### 返回

是合集：

```json
{
  "response": {
    "result": 1,
    "resultcount": 1,
    "collectiondetails": [{
      "publishedfileid": "2927240371",
      "result": 1,
      "children": [
        { "publishedfileid": "2927231410", "sortorder": 1, "filetype": 0 },
        { "publishedfileid": "2927233120", "sortorder": 2, "filetype": 0 }
      ]
    }]
  }
}
```

不是合集（普通物品）：

```json
{ "response": { "result": 1, "resultcount": 0,
  "collectiondetails": [{ "publishedfileid": "2927231410", "result": 9 }] } }
```

判定规则（`parse_collection_children`）：

| 情况 | 结论 |
| --- | --- |
| `collectiondetails[0].result == 1` 且带 `children` | 是合集，子项按 `sortorder` 升序 |
| `children: []` | 是**空合集**（作者清空了），**不是**普通物品 |
| `result == 9` / 没有 `children` | 不是合集 |

### 为什么必须先问这一步

合集在物品接口里**同样是 `result = 1`**，但它返回的 `filename` / `file_url` 指向的是
**封面 jpg**（例：`1675339332_new_preview_xxx.jpg`，62 KB）。只调第 1 节就把合集当物品下，
结果是往 MOD 库里塞一张 60 KB 的图片。

所以有两条防线：

1. 拿到 `filename` 是图片后缀 → 回头再问一次本接口（`looks_like_image`）；
2. `workshop::download` 里最后一道闸：直链文件名是图片就报错，提示改用 `saferoom://list/<id>`。

> 函数：`collection_children`（返回 `AppResult<Option<Vec<String>>>`，**区分「不是合集」和「请求失败」**） /
> `parse_collection_children`（纯函数） / `fetch_collection`（合集自身标题、封面 + 批量取子项详情） / `expand_collection`

## 3. CDN 直链（下载用）

`file_url` 就是公开的 GCS 直链，**匿名可下、不需要 cookie 或 key**：

```text
https://cdn.steamusercontent.com/ugc/<ugc_id>/<SHA1>/
```

### 探测

```http
GET <file_url>
Range: bytes=0-0
```

- 返回 `206 Partial Content` → 支持分段，`Content-Range: bytes 0-0/299639675` 的斜杠后面是总大小
- 返回 `200` → 不支持分段，用 `Content-Length` 拿大小，单线程下载
- 小于 3 MB（`MIN_PARALLEL_SIZE`）不分块，线程启动开销不值

### 分块下载

按 `Range: bytes=start-end` 切 N 段，默认线程数由设置决定（上限 `MAX_DOWNLOAD_THREADS`），
每段各自记账，续传就是各段从自己已落盘的偏移接着下。半成品写 `<id>.<ext>.part`。

半成品不会永远躺在库里：启动 30s 后清扫一次、之后每 6 小时一次
（`downloads::sweep_parts`，命令 `cleanup_parts`）。**只删下载队列里没主的**：

| 情况 | 处理 |
| --- | --- |
| 暂停任务记着的那个 `part` 路径 | 保留（那就是续传进度） |
| 队列里还活着（queued/resolving/downloading/copying/paused）的物品 id 开头的 `.part` | 保留（运行中的任务不存路径，只能靠 id 认） |
| 60 秒内刚写过的 | 保留（躲开「任务刚起来、任务表还没登记」的窗口） |
| 其余（上次崩溃/强退留下的孤儿） | 删除 + 记一条「清理未完成文件：N 个 / X MB」 |

> 函数：`probe_remote` / `chunk_ranges` / `download` / `sweep_parts`

## 4. 工坊网页 HTML（中文标题 / 作者 / 评分 / 标签分组）

```http
GET https://steamcommunity.com/sharedfiles/filedetails/?id=<id>&l=schinese
```

- 物品接口**不做**翻译，中文标题只在网页里，`l=` 取 `settings.workshop_language` 对应 token
  （`schinese` / `tchinese` / `english` …，见 `language_token`）
- 合集页和物品页共用这一个 URL：合集的 `sharedfiles` 链接会 302 到
  `workshop/filedetails`，最终 HTML 结构一致，所以两处都调同一个函数
- 从 HTML 里抠 `<div class="marker">` 之间的简介，以及页面标题；抠不到就返回 `None`，
  **不影响主流程**
- 界面上**标题和简介一律用这一份**（网页简体中文），接口给的作者原文只在
  网页抓不到时才顶上来：接口多半是英文，中文用户要看的是工坊页面上的那段
- 简介里的外链是 `<a class="bb_link" href="…/linkfilter/?u=<百分号编码>">文字</a>`
  紧跟一个 `<span class="bb_link_host">[域名]</span>`：`html_description_segments`
  解掉 linkfilter 编码、丢掉域名尾巴，产出的 `DescSeg` 与接口 BBCode 解析结果同构，
  界面统一按分段渲染（链接点开后走系统浏览器）
- 必须走代理：`steamcommunity.com` 在国内很多网络下 DNS 被污染
- 这是唯一一个「尽力而为」的接口，失败只记一条 warn 日志

顺带从同一份 HTML 里抠几样接口没有的东西：

| 数据 | HTML 位置 | 说明 |
| --- | --- | --- |
| 星级 | `div.fileRatingDetails > img` 的 `…/4-star_large.png` | 1–5 的整数（Steam 不支持半星），`parse_rating` 从文件名取 |
| 评价数 | `div.numRatings` 文本「2,402 个评价」 | 去掉非数字字符再解析 |
| 标签分组 | 每个 `div.workshopTags` 里的 `span.workshopTagsTitle` + 若干 `<a>` | 分组标题恒为英文 `Game Content` / `Game Modes`，中文在界面上做映射 |
| 作者昵称 | `div.creatorsBlock` 里**第一块** `div.friendBlockContent`（文本到第一个 `<br>`） | 第一块就是创作者本人，后面跟的是合作者；只在没有 `creatorsBlock`（结构变了）时返回 `None` |

没评分的物品没有 `fileRatingDetails`，抓不到就返回 `None`，界面不画星级 chip。
合集同样适用（右侧统计栏的评分 / 评价数 / 分组标签都来自这里）。

> 函数：`scrape_page`（返回 `PageScrape`，含中文文案 + 上述四项）；
> 纯解析部分 `parse_rating` / `parse_tag_groups` / `parse_creator_name` 可离线测

### 4.1 只看简介：`workshop_page_desc`

MOD 详情面板要多一份「作者在工坊网页上写的中文简介」，单独走一个命令：

```rust
workshop_page_desc(id) -> Option<PageDesc>   // { id, title, authorName, description, segments }
```

- 内部就是 `scrape_page(id, "schinese", proxy)`，**不看 `workshop_language`**：
  用户要的就是中文那份，把接口语言设成英文时也照样取简体中文
- 结果在内存里缓存 10 分钟（同一条反复开关面板不重复走跨境网络），超过 64 条直接清空
- 失败返回 `None`，界面退回 `addoninfo.txt` 里的文字并给一句「检查代理」的提示
- 详情面板用 `authorName` 兜底「作者」一栏：老 MOD 的 `meta.json` 里没存作者时也能显示

## 5. 作者昵称 XML（兜底）

```http
GET https://steamcommunity.com/profiles/<steamID64>/?xml=1
```

- 公开接口，不需要 key；从 `<steamID>` 里取昵称
- **限流很凶**，同一出口 IP 连续查就 `429`：退避重试 3 次再认输
- 会话内按 SteamID64 缓存（`author_cache`），同一个作者只查一次
- **只在第 4 节网页抓不到昵称时才走这里**：解析/下载/补全都已经先把网页抓下来了，
  同一个域名、同一页 HTML 里就有昵称，没必要再撞这个限流接口
- 拿不到昵称不影响解析，界面回退显示 SteamID64

> 函数：`fetch_author_name`

## 6. 链接解析（不联网）

粘贴进「工坊」页的输入框支持这些形式，都是本地正则/字符串处理，不产生请求：

| 输入 | 结果 |
| --- | --- |
| `https://steamcommunity.com/sharedfiles/filedetails/?id=2927231410` | 单个物品 |
| `https://steamcommunity.com/workshop/filedetails/?id=2927240371` | 合集（`/workshop/` 判定） |
| `steam://url/CommunityFilePage/2927231410` | 单个物品 |
| 纯数字 `2927231410` | 类型未知，交给接口判断 |

浏览器扩展走的是自定义协议，**类型写在路径里**，不需要判断：

| 深链 | 含义 |
| --- | --- |
| `saferoom://item/<物品ID>` | 单个物品（不做合集探测，直接入队） |
| `saferoom://list/<合集ID>` | 合集（整包展开后逐条入队） |

旧写法（`saferoom://<ID>`、`?id=`、`l4d2/<ID>`）**已不再支持**：类型写不出来就没法保证下对东西，
一律按格式错误拒绝。

> 函数：`parse_id` / `link_kind`（两者在 `workshop.rs`）；深链在 `deeplink::parse_link`

## 附：一个物品从链接到落盘的完整调用链

```text
用户粘贴链接
  └─ parse_id            → 物品 id
     └─ link_kind        → 是不是 /workshop/ 路径
        └─ lookup
           ├─ GetCollectionDetails   （合集就走 fetch_collection）
           │    ├─ GetPublishedFileDetails × ceil(n/100)
           │    └─ sharedfiles/ HTML   （评分 / 评价数 / 标签分组，尽力而为）
           └─ GetPublishedFileDetails
                ├─ profiles/?xml=1      （作者昵称）
                └─ sharedfiles/ HTML    （中文标题 / 评分 / 标签分组，尽力而为）

点「下载」
  └─ GetPublishedFileDetails → file_url
     └─ GET file_url + Range: bytes=0-0   （探测大小 / 是否支持分段）
        └─ Range 分块并发 → <id>.vpk.part → 校验 → <id>.vpk
```
