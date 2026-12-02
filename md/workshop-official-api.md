# 用 Steam Web API Key 获取工坊 MOD 信息

本文记录 SafeRoom 在「设置 → 访问模式」切到 **API 模式**并填了 Steam Web API Key 之后，
工坊详情、工坊浏览列表、服务器列表如何改走 Steam 官方接口，以及和匿名模式的差别。

- 代码位置：`src-tauri/src/workshop.rs`（`official_details_json` / `details_json` / `browse_direct` /
  `verify_key` / `direct_url`）、`src-tauri/src/servers.rs`（`browse_direct`）
- 配置位置：`src-tauri/src/settings.rs` 的 `request_mode` 与 `steam_api_key`，存 `settings.json`，
  字段名 `requestMode` / `steamApiKey`。Key 只有 32 位十六进制才生效，否则按没配处理
- 匿名接口的完整说明见 [`workshop-api.md`](./workshop-api.md)
- 权限：这是**用户自己申请的普通 Web API Key**（只读公开接口），不是发行商密钥；
  程序不会调用任何需要 publisher key 的写接口（订阅 / 改标签 / 封禁等）

## 0. Steam 官方文档在哪（2026-11-17 查证）

| 文档 | 地址 | 和本项目的关系 |
| --- | --- | --- |
| Web API 总览 | <https://partner.steamgames.com/doc/webapi_overview> | key 的分类、服务接口约定 |
| **ISteamRemoteStorage** | <https://partner.steamgames.com/doc/webapi/ISteamRemoteStorage> | `GetPublishedFileDetails`（匿名接口）的官方页 |
| **IPublishedFileService** | <https://partner.steamgames.com/doc/webapi/IPublishedFileService> | `QueryFiles` 的官方页 |

查证结论（都来自上面两页的原文）：

1. **`GetDetails` 根本没列进官方文档**。`IPublishedFileService` 页面只有 `Delete` /
   `QueryFiles` / `SetDeveloperMetadata` / `UpdateAppUGCBan` / `UpdateBanStatus` /
   `UpdateIncompatibleStatus` / `UpdateTags`，没有 `GetDetails`。页面顶部还写着
   "This is a Service interface, methods in this interface should be called with the
   `input_json` parameter."。所以本文第 2 节的 GET + query 是**社区实测可用**的调用形式，
   不是文档承诺的接口——Steam 随时可以改掉它。
2. **官方匿名接口只有两个参数**：`GetPublishedFileDetails` 是 `POST`，参数是 `itemcount`
   和 `publishedfileids[0..n]`；文档里**没有 `language` 参数**。
3. **`language` 参数只出现在 `QueryFiles`**：原文 "Language to search in and also what
   gets returned. Defaults to English."——它是**搜索接口**的参数（决定搜索范围和返回
   哪种语言的字段），不是按 id 取详情的参数；`QueryFiles` 也没有按 publishedfileid
   精确查询的入口。因此把它传给 `GetDetails` 不生效，和上一轮的实测一致。
4. `QueryFiles` 另有 `return_short_description`：原文 "Populate the `short_description`
   field instead of `file_description`"——说明 `file_description` 是作者上传的原文，
   官方没有承诺任何机器翻译。

一句话：**官方没有「按 id 直接拿本地化简介」的接口**。中文只能抓网页或自己翻译。

## 1. 密钥怎么来、怎么填

1. 打开 <https://steamcommunity.com/dev/apikey> 登录自己的 Steam 账号。
2. 域名随便填（例如 `localhost`），生成一串 **32 位十六进制**的 key。
3. 「设置 → 访问模式」点 **API 模式** → 粘贴 Key → 「保存」。保存 Key 会自动切到 API 模式；
   可以点「验证密钥」真的打一次官方接口确认可用（8 秒短超时）。
4. 「清除」Key 会自动切回匿名模式，不需要重启；直接点「匿名」也一样（切匿名会清空 Key）。
   首次启动选过的模式会记下来，之后不会自己改写。

`settings.rs::check_steam_key()` 在保存时校验长度和字符集，粘错（带引号、少一位、
粘进整条 URL）会当场报错，不会等到请求 403 才发现。匿名模式下 Key 输入框是禁用的，
要先切到 API 模式才能填。

## 2. 请求长什么样

```http
GET https://api.steampowered.com/IPublishedFileService/GetDetails/v1/?key=<32位十六进制>&publishedfileids[0]=2927231410&publishedfileids[1]=2927233120&language=7&includetags=true&includechildren=true
```

Steamworks 文档把 `IPublishedFileService` 标成「应当用 `input_json` 调用」的服务接口，
但 `GetDetails` 并未列进那张参数表（见第 0 节）；社区里唯一稳定验证过的调用就是上面这种
GET + query，所以程序按这个来。

| 参数 | 说明 |
| --- | --- |
| `key` | 用户自己的 Web API Key。GET 意味着它会进 URL，程序**不打印拼好的 URL**，错误文本也统一把 key 替换成 `***` |
| `publishedfileids[0..n]` | 物品 id，一次最多 100 条（沿用 `DETAILS_PER_CALL`） |
| `language` | 复用 `language_code(workshop_language)`，简体中文 = `7`；**实测不影响简介语言**，见第 5 节 |
| `includetags` / `includechildren` | 让返回里带上标签和子项 id；`true` |

返回结构和匿名接口一样是 `/response/publishedfiledetails[]`，但**字段不一样**。

## 3. 字段对照（官方 vs 匿名）

| 数据 | 匿名 `GetPublishedFileDetails` | 官方 `GetDetails` | 程序怎么处理 |
| --- | --- | --- | --- |
| 物品 id | `publishedfileid` | 同 | 直接读 |
| 标题 | `title` | 同 | 直接读 |
| 简介 | `description`（BBCode） | **`file_description`** | 归一化时复制到 `description`，`item_from_detail` 不用改 |
| 作者 | `creator` | 同 | SteamID64；昵称仍靠网页或缓存 |
| 大小 | `file_size`（字符串） | 同（字符串） | `num()` 兼容字符串 |
| 发布时间 | `time_created` / `time_updated`（秒） | 同 | ×1000 转毫秒 |
| 标签 | `tags[].tag` | 同，另带 `display_name` | 只读 `.tag`，保持界面一致 |
| 收藏 / 浏览 | `subscriptions` / `favorited` / `views` | 同 | 直接读 |
| 是否封禁 | `banned`（`0` / `1`） | **`banned`（bool）** | `item_from_detail` 同时兼容布尔和数字 |
| 封面 | `preview_url` | 同 | 直接读 |
| **下载直链** | `file_url` | 2026-11-17 实测**有返回**，但非文档承诺字段 | 下载链路仍强制走匿名接口：字段未被文档化，不能赌它一直有 |
| 语言 | `language` 参数实测无效 | 返回里多一个 `language` 字段 | 都不做翻译，见第 5 节 |

归一化在 `official_details_json()` 里就地完成：补 `description`、保留原始 `file_description`
（界面「全部字段」里能看到 API 原样返回）。`raw` 字段仍存归一化后的对象。

## 4. 调用链：按访问模式分流，**不回退**

访问模式是首次启动就选好的约定，不是请求级的开关。API 模式下 Key 失效、被限流或网络不通
一律**明确报错**，不会悄悄退回匿名接口——静默降级会让「我明明填了 Key」和「其实没用上」
混成一种结果，排查时看不见问题在哪。

```text
details_json(ids, settings)
  ├─ API 模式 → official_details_json(GET, key 在 query)
  │    └─ 失败（403 / 429 / result != 1 / 超时 / JSON 坏）→ 直接报错
  └─ 匿名模式 → legacy_details_json(POST, 匿名)

browse(query, settings)
  ├─ API 模式 → browse_direct(GET QueryFiles, key 在 URL，客户端直连)
  └─ 匿名模式 → browse_via_relay(Worker /query，key 只在 Worker 的 Secret 里)

servers_browse(api_key)
  ├─ API 模式 → IGameServersService/GetServerList 客户端直连
  └─ 匿名模式 → Worker /servers（Key 在 Worker 那边）

direct_url(id)                         ← 下载链路专用，两种模式都一样
  └─ legacy_detail_json(POST, 匿名)    ← 强制匿名：官方的 file_url 未进文档，不作为依赖
```

所有读取物品信息的地方都自动受益，不需要各自改：

- `fetch` / `item_meta` / `item_api` / `remote_stamp`（版本检查）
- `items_meta`（按最新标准重刷整个库，批量 100 条）
- 合集 `fetch_collection` 的头部和子项详情
- 四线程全库校验里每条 `mod_verify` 的工坊步骤

「验证密钥」按钮走 `verify_key()`：拿一个固定探针 id 打同样的官方接口（8 秒超时），
成功回「Key 可用，工坊与服务器请求都会带上它」，失败回一句压平后的原因；
这一步不保存 Key。日志里只写「key 已隐藏」，不会打印密钥。

## 5. 中文简介仍然来自网页（实测结论）

**传 `language=7` 拿不到中文简介。** 2026-11-17 用真实 key 实测物品 `2927231410`
（`Silent Hill 1 (1/4)`）：

| 请求 | 返回的 `file_description` | 响应里的 `language` |
| --- | --- | --- |
| `language=7`（简中） | `This version of Silent Hill 1 by Leafo will be continuation ...` | `0` |
| 不传 `language` | 同一份英文原文 | `0` |
| 经代理、仍传 `language=7` | 同一份英文原文 | `0` |

结论：**`language` 参数不改变简介语言**，返回始终是作者上传时的原文；响应里的
`language: 0` 是作者给物品标注的语言，不是请求语言。Steam 不做机器翻译——
作者没写中文，任何官方接口都拿不到中文。

因此中文走另一条路：

- 中文标题 / 中文简介：`scrape_page(id, "schinese", proxy)` 抓 `steamcommunity.com` 的 HTML
- 星级 / 评价数 / 标签分组 / 作者昵称：同一份 HTML 顺带抠出来
- 官方接口提供的是作者原文，写进 `description`，**不会覆盖**独立的 `cn_description`
- 网页抓不到时 `cn_description` 保持 `None`，界面回退显示接口原文，不会把英文冒充中文

同一 id 用 `workshop_resolve` 实机验证：`title` 是接口英文原文，
`cnTitle` 为 `寂静岭 (1/4)`、`cnDescription` 为完整中文段落，两条来源互不干扰。

配 key **不会**取代网页抓取，也不会取消 429 风险——网页仍是「尽力而为」的那一路。
想减少网页请求，可以关掉「启动后自动补作者名」和全库校验里的「工坊」步骤。

## 6. 错误对照

| 现象 | 含义 | 处理 |
| --- | --- | --- |
| HTTP 403 | key 无效、域名不对、或账号受限 | 去申请页重新生成，确认填的是 32 位十六进制 |
| HTTP 429 | 官方接口也限流了 | 暂停批量任务 / 换出口 IP；API 模式直接报错，**不会**回退匿名 |
| `result != 1` | 物品被删 / 转私有，或参数不被接受 | 先看是不是 id 写错；批量时跳过该条 |
| `publishedfiledetails: []` | 空结果 | 同上；不会再发一次匿名请求 |
| 「Steam API Key 无效或限流」 | API 模式的明确失败 | 修 Key / 换出口，或到「设置 → 访问模式」切回匿名 |

## 7. 隐私与日志

- key 存在配置目录的 `settings.json` 里，**明文**，和代理密码同一级别；界面已写明。
- 请求是 GET，key 会出现在 URL 里；程序只打印不含参数的固定 URL，ureq 错误文本经
  `redact_key()` 把 key 换成 `***`，调试窗口的命令追踪对 `key` / `steamApiKey` /
  `password` / `proxyPassword` 一律显示 `***`。
- `steam_key_set` 只回传「有没有配」，不回传密钥本身。
- 不要把自己真正的 key 贴进 issue / 聊天记录；泄露后去申请页撤销重建。

## 8. 工坊浏览：QueryFiles 的两种链路（2026-11-18 实测）

列表浏览只需要**一个**接口：`IPublishedFileService/QueryFiles`。和 `GetDetails` 不同，
它不是按 id 取，而是按「排序 + 标签 + 搜索词」分页吐列表，所以能撑起整个浏览页。
两种访问模式都能浏览，区别只在 Key 放在哪一侧：匿名模式由 Worker 带 Key，
API 模式由客户端自己带 Key 直连官方；**筛选参数在两条链路上一致**。

### 8.1 必须先知道：`return_*` 决定字段完整度

返回位是四个独立开关，**不传就真的不给**：

| 请求 | 字段数 | 结果 |
| --- | --- | --- |
| `query_type=12&search_text=zombie` | 3 | 只有 `result` / `publishedfileid` / `language`，一页 100 个空白卡片 |
| 同上 + `return_vote_data` `return_tags` `return_previews` `return_short_description` | 51 | `title` / `preview_url` / `tags` / `vote_data` / `short_description` / `subscriptions` 全在 |

也就是说：**「搜索结果只回 id，必须再逐条查详情」的说法不成立**——那是漏了 `return_*`。
带上之后搜索页一次就能渲染完整卡片，省掉 100 倍配额。`server-api/worker-query.js`
和客户端的 `workshop.rs::browse_direct()` 都把这四个位写死，客户端碰不到，
也就不会再退化成空白卡片。

### 8.2 标签过滤必须走 `input_json`，否则**静默失效**

这是本次踩得最深的一个坑。用普通查询参数传 `requiredtags`，Steam **不报错也不筛选**，
直接返回全库：

| 请求形式 | total |
| --- | --- |
| 不传标签（基准） | 72791 |
| `?requiredtags=Maps` | 72791 |
| `?requiredtags=Maps,Weapons` | 72791 |
| `?requiredtags%5B%5D=Maps` | 72791 |
| `?requiredtags=Maps&requiredtags=Maps` | 72791 |
| `?excludedtags=Maps` | 72791 |
| `?key=…&input_json={"requiredtags":["Co-op"]}` | **3158** ✅ |
| `?key=…&input_json={"requiredtags":["Survivors","Models"],"match_all_tags":false}` | **37482** ✅ |
| `?key=…&input_json={"excludedtags":["Sounds"]}` | **56530** ✅ |

几条硬结论：

1. **key 必须在 URL 上**，其余参数放进 `input_json`。把 key 也塞进 `input_json` 会返
   403「verify your key parameter」。
2. **只能 GET**。`POST …/QueryFiles/v1/` 一律 405「This API must be called with a
   HTTP GET request」——官方文档说 Service 接口该用 `input_json`，但没说清楚它是要
   以查询参数形式塞进去。
3. 标签是**真正的数组**，不是逗号分隔字符串。这也顺带解决了逗号被编码成 `%2C` 的
   麻烦。
4. `match_all_tags` 在 JSON 里是真布尔：`true` = 全部命中（Co-op 3158），
   `false` = 任一命中（Survivors+Models 37482）。
5. 其余参数（`query_type` / `page` / `numperpage` / `search_text` / `cursor` /
   `filetype` / `totalonly` / `return_*`）两种形式都生效，所以「query 形式能用」
   这个印象很容易建立起来，直到你试标签。

`server-api/worker-query.js` 的 `buildUpstream()` 与 `workshop.rs::browse_direct()` 因此
统一走 `?key=…&input_json=…`；两条链路共用一套参数拼法，只有 Key 的来源不同。

### 8.3 L4D2 实际在用的标签（实测 669 个样本，51 个）

**没有 `Maps`**——找地图请用 `Campaigns` / `Survival` / `Single Player`。标签名区分
大小写，必须和下面完全一致。

| 分组 | 标签 |
| --- | --- |
| 内容类型 | `Campaigns` `Survival` `Versus` `Single Player` `Co-op` `Mutations` `Realism` `Realism Versus` `Items` `Miscellaneous` `Other` |
| 资源类型 | `Models` `Textures` `Weapons` `Sounds` `UI` `Scripts` |
| 武器 | `Rifle` `Shotgun` `SMG` `Sniper` `Pistol` `Melee` `Grenade Launcher` `M60` |
| 物资 | `Medkit` `Throwable` `Pills` `Adrenaline` `Defibrillator` |
| 幸存者 | `Survivors` `Coach` `Ellis` `Nick` `Rochelle` `Bill` `Louis` `Zoey` `Francis` |
| 感染者 | `Special Infected` `Common Infected` `Tank` `Hunter` `Witch` `Charger` `Smoker` `Spitter` `Boomer` `Jockey` |

样本里 `Models`(266) / `Survivors`(247) / `Textures`(197) / `Weapons`(148) /
`Sounds`(121) / `UI`(120) 最密集；`Campaigns`(66) 和 `Co-op`(64) 才是「找地图」和
「找联机内容」的入口。

### 8.4 实测参数结论

| 项 | 结论 |
| --- | --- |
| `numperpage` | 100 可用（单页 240–310KB），再多不会给 |
| `page` | 实测上限 **501**（官方文档写 1000）；502 起返回**空数组**，连 `total` 都没有。而且 `page` 形式不回 `next_cursor`，所以深分页不能从 501 页起步，整条链都得用 `cursor` |
| `cursor` | **真的能用**。首请求 `cursor=*`，用响应里的 `next_cursor`（16 字符）翻下一页，实测两页 0 条重叠；传了 cursor 就忽略 page。注意 `page` 形式**不返回** `next_cursor` |
| `query_type=21` | 按最后更新，`time_updated` 严格降序。比 `1`（按发布日）更符合「最近有改动」的直觉 |
| `totalonly` | 只回 `{"response":{"total":N}}`，**28 字节**。分页器 / 标签计数用它，别为拿 total 拉整页 |
| `days` | 只影响 trend 的**排序权重**，不改变 `total`；文档写 `[1,7]`，实测 30 也生效、365 与 30 结果相同（疑似上限 30）。想做「最近 N 天新上传」得用 `query_type=1` 自己按 `time_created` 筛 |
| `cache_max_age_seconds` | 接受。允许 Steam 回旧数据，压 429 的实用旋钮 |
| `language` | 同第 5 节：**不翻译**，`language` 字段是作者标注的语言 |
| `strip_description_bbcode` | **不是 QueryFiles 的参数**（那是 `GetPublishedFileDetails` 的），传上去被丢弃 |

另外文档表格的 Required 列**不可信**：`requiredtags` / `filetype` / `days` / 每个
`return_*` 全标着 ✔，实际都能省略。真正必填的只有 `key`、`query_type`、`appid`、
`creator_appid`。

当前两条链路都用 `cursor` + 响应里的 `total` 做分页（第 1 页 `cursor=*`，逐页缓存游标），
不再使用 `page`——否则第 502 页起必然空白。筛选条件开放：关键词、标签（含任一/全部命中）、
排除标签、近期活跃（trend + `days=7` + `include_recent_votes_only`）、排序、物品/合集类型。
`totalonly`（只取数量）与 `cache_max_age_seconds`（Worker 已固定 120 秒）暂不开放给客户端。

### 8.5 排序名 → query_type

| 客户端写法 | query_type | 说明 |
| --- | --- | --- |
| `recent_updated` | 21 | RankedByLastUpdatedDate，两条链路的默认排序 |
| `trend` | 3 | RankedByTrend，Steam 工坊首页那个 |
| `newest` | 1 | RankedByPublicationDate |
| `top_rated` | 0 | RankedByVote |
| `most_subscribed` | 9 | RankedByTotalUniqueSubscriptions |
| （有 `search`）| 12 | RankedByTextSearch，**强制**，不看客户端要的排序 |

### 8.6 匿名走 Worker，API 模式客户端直连

| | 匿名模式 | API 模式 |
| --- | --- | --- |
| 链路 | 客户端 → Worker `/query` → Steam | 客户端 → Steam（同一套 `input_json`） |
| Key 在哪 | Worker 的 Secret，只存一份 | 用户自己的，存在本地 `settings.json` |
| 缓存 | 边缘缓存，同一组筛选 5 分钟内共用一次上游请求 | 无共享缓存，翻页算在自己的 Key 上 |
| 失败 | Worker 报错，提示检查中转 / 代理 | 直接报错，不回退匿名也不改走 Worker |
| 429 风险 | 全世界共用一个出口，更容易撞限流 | Key 与出口都是自己的，配额独立 |

匿名模式坚持走 Worker：QueryFiles 是 GET，Key 只能拼在 URL 里；下发到客户端等于把它
写进本地日志和代理记录，而且每台设备都得自己申请。Worker 还把排序名、`days` 的适用条件、
`return_*` 的必需性和 `input_json` 的拼法收在一处，客户端拼错参数的余地很小。

API 模式是用户主动选的：Key 本来就在本地，直连少一跳、配额独立；代价是每次翻页都算
在自己的 Key 上，429 要自己等或换出口。每页固定 100 是两条链路的共同约定，
缓存粒度与虚拟滚动的行高都按它算。

### 8.7 端点

```text
匿名模式：GET https://<worker>.workers.dev/query   （每页固定 100 条，无 CORS，只给 Rust 侧 ureq 调）
API 模式：GET https://api.steampowered.com/IPublishedFileService/QueryFiles/v1/
          ?key=<自己的>&input_json={…}            （同一组筛选参数，Key 在 URL）

cursor=* 或 <上一页的 next_cursor>                             第 1 页用 *；传了就忽略 page
sort=recent_updated|trend|newest|top_rated|most_subscribed   默认 recent_updated
search=<文本>                                                最长 100 字，给了就切 qt=12
tags=Co-op,Zombies                                           最多 8 个（Steam 英文精确名）
matchAll=1                                                   标签全部命中（默认任一）
excludeTags=Sounds,UI                                        排除标签，最多 8 个
recentVotes=1                                                近期活跃：强制 trend + days=7 + include_recent_votes_only
filetype=0|1                                                 0=物品 1=合集
days=1..30                                                   只对 trend 生效，其他排序忽略
totalOnly=1                                                  只回 {"response":{"total":N}}（未接入）
```

客户端到 Worker 的这层参数是「客户端写法」；Worker 再翻成 Steam 的 `input_json`，
API 模式则由 `browse_direct()` 直接翻，两边翻法相同。

### 8.8 各接口的分工

| 场景 | 接口 | 匿名模式 | API 模式 |
| --- | --- | --- | --- |
| 浏览列表 / 排序 / 标签 / 搜索 | `QueryFiles` | Worker `/query` | 客户端直连官方 |
| 搜索结果补全 | 不需要 | `return_*` 已一次拿全 | 同左 |
| 物品详情 | `GetDetails` / `GetPublishedFileDetails` | 匿名 POST | 官方 GET + Key |
| 下载直链 `file_url` | `GetPublishedFileDetails`（匿名） | 两种模式都一样 | 同左 |
| 合集里的子项 | `GetCollectionDetails`（匿名） | 点开合集时才查 | 同左 |
| 服务器列表 | `IGameServersService/GetServerList` | Worker `/servers` | 客户端直连官方 |
| Key 有效性探测 | `GetDetails`（探针 id，8 秒超时） | 不适用 | `verify_key()` |
| 某作者的全部作品 | `GetUserFiles` | 暂不需要 | 暂不需要 |
