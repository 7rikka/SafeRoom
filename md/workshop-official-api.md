# 用 Steam Web API Key 获取工坊 MOD 信息

本文记录 SafeRoom 在「设置 → 网络代理（工坊解析） → Steam Web API Key」填了密钥之后，
如何改用 Steam 官方接口读取工坊物品信息，以及和原来的匿名接口有哪些差别。

- 代码位置：`src-tauri/src/workshop.rs`（`official_details_json` / `details_json` / `direct_url`）
- 配置位置：`src-tauri/src/settings.rs` 的 `steam_api_key`，存 `settings.json`，字段名 `steamApiKey`
- 匿名接口的完整说明见 [`workshop-api.md`](./workshop-api.md)
- 权限：这是**用户自己申请的普通 Web API Key**（只读公开物品信息），不是发行商密钥；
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
3. 设置页粘贴 → 「保存」；可以点「验证密钥」真的打一次官方接口确认可用。
4. 「清除」后立刻退回匿名接口，不需要重启。

`settings.rs::check_steam_key()` 在保存时校验长度和字符集，粘错（带引号、少一位、
粘进整条 URL）会当场报错，不会等到请求 403 才发现。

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

## 4. 调用链与降级策略

```text
details_json(ids, settings)
  ├─ 配了 key → official_details_json(GET, key 在 query)
  │    ├─ 成功 → 归一化字段 → 返回
  │    └─ 失败（403 / 429 / result != 1 / 超时 / JSON 坏）→ 记一条 warn，继续往下
  └─ legacy_details_json(POST, 匿名)   ← 没配 key 或官方失败时

direct_url(id)                         ← 下载链路专用
  └─ legacy_detail_json(POST, 匿名)    ← 强制匿名：官方的 file_url 未进文档，不作为依赖
```

所有读取物品信息的地方都自动受益，不需要各自改：

- `fetch` / `item_meta` / `item_api` / `remote_stamp`（版本检查）
- `items_meta`（按最新标准重刷整个库，批量 100 条）
- 合集 `fetch_collection` 的头部和子项详情
- 四线程全库校验里每条 `mod_verify` 的工坊步骤

**降级是静默的**：key 过期、代理连不上官方域名、被限流，都只记一条 warn 日志并继续用匿名接口，
解析和下载不会因为 key 出问题而整体失败。日志里只写「key 已隐藏」，不会打印密钥。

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
| HTTP 429 | 官方接口也限流了 | 暂停批量任务 / 换出口 IP；程序会自动回退匿名接口 |
| `result != 1` | 物品被删 / 转私有，或参数不被接受 | 先看是不是 id 写错；批量时跳过该条 |
| `publishedfiledetails: []` | 空结果 | 同上；回退匿名接口后再判断「物品不存在」 |
| 「官方接口不可用，这一轮改走匿名接口」 | 上述任一失败后的正常降级 | 不用管，文案会短暂出现在进度里 |

## 7. 隐私与日志

- key 存在配置目录的 `settings.json` 里，**明文**，和代理密码同一级别；界面已写明。
- 请求是 GET，key 会出现在 URL 里；程序只打印不含参数的固定 URL，ureq 错误文本经
  `redact_key()` 把 key 换成 `***`，调试窗口的命令追踪对 `key` / `steamApiKey` /
  `password` / `proxyPassword` 一律显示 `***`。
- `steam_key_set` 只回传「有没有配」，不回传密钥本身。
- 不要把自己真正的 key 贴进 issue / 聊天记录；泄露后去申请页撤销重建。
