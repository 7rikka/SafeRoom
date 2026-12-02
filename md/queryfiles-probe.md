# QueryFiles 接口完整探测报告（2026-12-02 实测）

对 Steam `IPublishedFileService/QueryFiles/v1/` 做了一次**全参数实测**，目的是回答：  
「这个接口到底能支撑哪些浏览筛选功能，哪些不能，代价多大」。

- 探测脚本：`scripts/queryfiles-probe.mjs`（从本机 `settings.json` 读 Key/代理，**不回显 Key**）
- 用法：`node scripts/queryfiles-probe.mjs <group>`，group 见脚本顶部
- 环境：L4D2（appid 550），API 模式，用户自己的普通 Web API Key，经本机代理直连官方
- 结果只看 `total` / 行数字段数 / 标题样本；**数量会随 Steam 库变动**，本文数字是 2026-12-02 的快照
- 官方参数表：<https://partner.steamgames.com/doc/webapi/IPublishedFileService#QueryFiles>

> **2026-12-02 接入更新**：排除标签、近期活跃、cursor 深分页已落地到程序。
> 浏览器端从「排除标签」按钮进入；`page` 链路整条改成 cursor（`cursor=*` 起手），
> 因为 `page` 形式不返回 `next_cursor`，无法从第 501 页起步。
> 同日又把实测有效的 50 个标签全部放进工坊页：默认显示 12 个常用标签，
> 点「全部标签」展开分组面板，「要求 / 排除」两种模式共用同一批标签。
> 匿名模式还要把 `server-api/worker-query.js` 重新部署到 Cloudflare 才会生效；
> API 模式无需部署。下面的实测数据保持原样。

## 0. 结论速览

| 能力                | 支持         | 备注                                                              |
| ----------------- | ---------- | --------------------------------------------------------------- |
| 关键词 + 标签同时筛       | ✅          | AND 关系，实测 `zombie + Co-op` 从 1703 → 227                         |
| 包含标签 / 排除标签       | ✅          | `requiredtags` / `excludedtags`，可叠加                             |
| 标签任一 / 全部命中       | ✅          | `match_all_tags`，实测 `any=25948` / `all=785`                     |
| 中文关键词搜索           | ✅          | `search_text` 支持 UTF-8，`寂静岭` → 346 条                            |
| 22 种排序            | ✅ 部分       | 官方列 0–21，L4D2 有 14 种返回数据，8 种恒为 0                                |
| 时间范围（趋势权重）        | ⚠️ 半支持     | `days` 只改 trend 排序，不改 `total`                                   |
| 「近期有投票」活跃筛选       | ✅ 强        | 只在 `trend(qt=3)` 下生效；配 `days=7` 把 7.3 万压到约 1.5 万                |
| 深分页               | ✅ 用 cursor | `page` 形式**只到 501 页**且不回 `next_cursor`，整条链都得用 `cursor`             |
| 只取数量 / 只取 id      | ✅          | `totalonly` / `ids_only`，可做标签计数、批量拉取                            |
| 按作者筛              | ❌          | QueryFiles 无 `steamid` 参数，需要另走 `GetUserFiles`                   |
| 按数值区间筛（订阅/评分）     | ❌          | 无参数，只能全量拉回本地筛                                                   |
| 反查合集引用            | ❌ L4D2 无数据 | `child_publishedfileid` 在 L4D2 实测恒为 0                           |
| 按语言筛 / 拿中文简介      | ❌          | `language=7` 实测无变化，标题仍英文；中文只能抓网页                                |
| flags / kv tag 过滤 | ❌ 无效       | `required_flags` / `omitted_flags` 无影响；`required_kv_tags` 传了直接空 |

## 1. 必填参数：`appid` / `creator_appid`

| 传参                               | 匹配总数       | 说明                   |
| -------------------------------- | ---------- | -------------------- |
| 两者都传 550（当前程序做法）                 | **72,938** | L4D2 工坊物品            |
| 只传 `creator_appid=550`，省 `appid` | 72,938     | 一样                   |
| 只传 `appid=550`，省 `creator_appid` | 227,204    | 放宽到 22 万，混入其它游戏创建的内容 |
| 两者都省                             | 28,189,073 | 整个 Steam 工坊          |

**`creator_appid` 是把结果锁在 L4D2 的关键**：它是「创建文件的 App」（上传用的工具），  
`appid` 是「消费文件的 App」。两者都传是最严格交集，程序现在就是这么做的。

## 2. 排序：`query_type` 全枚举（0–21）

总数基线 72,938；`qt=3` 是 72,933（trend 会排除几条无*投票*数据）。

| qt | 官方枚举名                                         | L4D2 实测 | 能否用                        |
| -- | --------------------------------------------- | ------- | -------------------------- |
| 0  | RankedByVote                                  | 72,938  | ✅ 好评排序（现有 top_rated）       |
| 1  | RankedByPublicationDate                       | 72,938  | ✅ 最新发布（现有 newest）          |
| 2  | AcceptedForGameRankedByAcceptanceDate         | 0       | ❌                          |
| 3  | RankedByTrend                                 | 72,933  | ✅ 热门（现有 trend）             |
| 4  | FavoritedByFriendsRankedByPublicationDate     | 93 → 45 | ⚠️ 需好友关系，数量漂移              |
| 5  | CreatedByFriendsRankedByPublicationDate       | 14      | ⚠️ 同上                      |
| 6  | RankedByNumTimesReported                      | 116     | ✅ 被举报最多（审核向）               |
| 7  | CreatedByFollowedUsersRankedByPublicationDate | 0       | ❌                          |
| 8  | NotYetRated                                   | 0       | ❌                          |
| 9  | RankedByTotalUniqueSubscriptions              | 72,938  | ✅ 订阅最多（现有 most_subscribed） |
| 10 | RankedByTotalVotesAsc                         | 72,938  | ✅ 总票数升序                    |
| 11 | RankedByVotesUp                               | 72,938  | ✅ 好评票最多                    |
| 12 | RankedByTextSearch                            | 72,938  | ✅ 搜索时**强制**用它（无搜索词时等同默认）   |
| 13 | RankedByPlaytimeTrend                         | 72,938  | ✅ 游玩时长趋势                   |
| 14 | RankedByTotalPlaytime                         | 72,938  | ✅ 总游玩时长                    |
| 15 | RankedByAveragePlaytimeTrend                  | 0       | ❌                          |
| 16 | RankedByLifetimeAveragePlaytime               | 0       | ❌                          |
| 17 | RankedByPlaytimeSessionsTrend                 | 72,938  | ✅ 游玩次数趋势                   |
| 18 | RankedByLifetimePlaytimeSessions              | 72,938  | ✅ 历史游玩次数                   |
| 19 | RankedByInappropriateContentRating            | 846     | ✅ 不当内容评级（审核向）              |
| 20 | RankedByBanContentCheck                       | 0       | ❌                          |
| 21 | RankedByLastUpdatedDate                       | 72,938  | ✅ 最近更新（默认）                 |

程序现在只开放 5 种（0/1/3/9/21）；上表标 ✅ 的另外 6 种（10/11/13/14/17/18）  
都能直接加进排序下拉框，只是 L4D2 的游玩时长数据未必对每个 mod 都有值。

## 3. 分页：`page` vs `cursor`

| 请求                            | 结果                                     |
| ----------------------------- | -------------------------------------- |
| `page=1/2/10/369/501`         | 正常，每页 100 条，但**不返回 `next_cursor`**    |
| `page=502` 起（含 728/1000/1001） | **空数组，`total` 字段也没有**                  |
| `cursor=*`                    | 100 条 + `next_cursor=AoJY8JHDNXPo2c9y` |

**新发现：`page` 形式实际只到 501 页**（约 5 万条），不是以前文档写的 1000。  
虽然库里总共有 72,938 条（730 页），但 `page≥502` 直接返回空。  
想翻遍全库**必须**用 `cursor` 深分页（首请求 `cursor=*`，之后用响应里的 `next_cursor`）。  
当前程序两条链路都用 `page`，且浏览页只显示到 `totalPages=730`——第 502 页起点了会空白，  
这是个潜在 bug，需要修：要么限制总页数为 501，要么把深分页改成 cursor。

## 4. 筛选：标签 / 排除 / 搜索

### 4.1 包含标签 `requiredtags`

| 请求                                                   | total  |
| ---------------------------------------------------- | ------ |
| 无标签                                                  | 72,938 |
| `["Co-op"]`                                          | 3,244  |
| `["Co-op","Survivors"]` + `match_all_tags:false`（任一） | 25,948 |
| `["Co-op","Survivors"]` + `match_all_tags:true`（全部）  | 785    |
| `["Maps"]`（L4D2 不存在的标签）                              | 0      |

标签必须是 **`input_json` 里的真数组**；用普通 query 参数（逗号分隔 / 重复参数 / `[]`）  
Steam 会静默忽略、返回全库。程序两条链路都已正确处理。

### 4.2 排除标签 `excludedtags`

| 请求                                               | total  |
| ------------------------------------------------ | ------ |
| `excludedtags:["Sounds"]`                        | 56,481 |
| `excludedtags:["Sounds","UI"]`                   | 45,387 |
| `requiredtags:["Co-op"]` + `excluded:["Sounds"]` | 2,102  |

**实测有效**。这是当前程序**没接**的能力，UI 加一组「不想要」标签即可，改造成本低。

### 4.3 `match_all_tags` 无标签时

单独传 `match_all_tags:true` 而不给 `requiredtags` → total 72,938，无害。  
但 Worker 里仍只在有标签时才传，避免组合出空结果。

### 4.4 搜索 `search_text`

| 请求                                   | total         |
| ------------------------------------ | ------------- |
| `zombie`                             | 1,703         |
| `寂静岭`（中文）                            | 346           |
| `zombie` + `requiredtags:["Co-op"]`  | 227           |
| `zombie` + `excludedtags:["Sounds"]` | 1,201         |
| `zombie` + 强制 `query_type:21`        | 1,703（仍按文本搜索） |
| 100 字长词                              | 1,687         |

**搜索和标签/排除标签是 AND 关系**，实测同时生效。  
有搜索词时 `query_type` 强制切 12，客户端传的排序被忽略，但标签过滤不受影响。

## 5. 内容类型 `filetype`

| filetype     | 官方枚举                 | 实测 total | 建议                |
| ------------ | -------------------- | -------- | ----------------- |
| 0            | Items                | 72,938   | ✅ 当前使用            |
| 1            | Collections          | 132,557  | ✅ 当前使用（合集数比物品还多）  |
| 2            | Art                  | 6        | ⚠️ L4D2 几乎没有      |
| 3 / 4        | Videos / Screenshots | 0        | ❌                 |
| 5            | CollectionEligible   | 205,495  | ⚠️ 与 19 数值相同，语义不同 |
| 10 / 11 / 12 | Guides 系列            | 0        | ❌                 |
| 13           | UsableInGame         | 72,950   | ⚠️ 与 0 几乎一样       |
| 15           | ControllerBindings   | 0        | ❌                 |
| 18           | Items_ReadyToUse     | 72,938   | ⚠️ 与 0 一样         |
| 19           | WorkshopShowcase     | 205,495  | ⚠️ 与 5 数值相同       |
| 20           | GameManagedItems     | 12       | ❌                 |

程序只认 0/1，这对 L4D2 是合理的；其它类型要么没数据，要么和 0/1 高度重叠。

## 6. 时间与活跃度：`days` / `include_recent_votes_only`

| 请求                          | total      | 说明                                    |
| --------------------------- | ---------- | ------------------------------------- |
| `qt=3 days=1/7/30/365`      | 都是 72,933  | **days 只改 trend 的排序权重，不改 total**        |
| `qt=3 recent_only`          | **1,936**  | 生效，但 Steam 的内部窗口太窄，结果偏少              |
| `qt=3 days=7 recent_only`   | **15,068** | 实用区间：近 7 天有投票的活跃 MOD                  |
| `qt=21 recent_only`         | 72,938     | **非 trend 完全无效**                         |
| `qt=21 days=7 recent_only`  | 72,938     | 同上，`days` 也不会让它在 qt=21 下生效               |
| `qt=12(搜索) days=7 recent` | 1,703      | 有搜索词时这个开关被忽略，`total` 和纯搜索一致           |

- 想做「最近 N 天新上传」：`days` 做不到（它只影响 trend 权重），  
  要么用 `query_type=1` + 本地按 `time_created` 过滤。
- 程序里的「近期活跃」勾选框会把排序强制切到 `trend` 并带 `days=7`，  
  因为只有这个组合才是稳定生效的强筛选；有搜索词时控件禁用。

## 7. 反查：`child_publishedfileid`

| 请求                                       | total |
| ---------------------------------------- | ----- |
| `child_publishedfileid=2927240371`（一个合集） | 0     |
| `child_publishedfileid=2927231410`（一个物品） | 0     |

官方定义是「找出所有**引用**给定物品的物品」，但 L4D2 实测两个已知 id 都返回 0。  
可能是 Steam 没为 L4D2 建这个索引，也可能这两个 id 没被别的物品引用。  
**结论：不能指望它做「哪些合集收录了它」**，要用就先拿更多 id 复测。

## 8. 输出控制

| 请求                            | 结果                                                       |
| ----------------------------- | -------------------------------------------------------- |
| 默认（4 个 `return_*`）            | 51 个字段                                                   |
| `totalonly:true`              | 只回 `total=72938`，零行（28 字节）                               |
| `ids_only:true`               | 100 行，每行 3 字段（`result` / `publishedfileid` / `language`） |
| 关掉 4 个 `return_*`             | 同上，3 字段——**这就是「搜索只回 id」的真相**                             |
| 加 `return_children:true`      | 52 字段（多 `children`），响应体积涨                                |
| 加 `return_kv_tags:true`       | 51 字段，无 `kv_tags`（L4D2 不用 kv tag）                        |
| 加 `return_metadata:true`      | 51 字段，无 `metadata`                                       |
| 加 `return_playtime_stats:7`   | 52 字段（多 `playtime_stats`）                                |
| 加 `return_for_sale_data:true` | 51 字段，无变化                                                |
| `language=7`                  | 51 字段，标题仍英文（**不翻译**）                                     |

默认 51 字段里已经包含：`title` / `short_description` / `preview_url` / `file_url` /  
`tags` / `vote_data` / `subscriptions` / `favorited` / `followers` / `views` /  
`time_created` / `time_updated` / `num_children` / `num_reports` / `flags` /  
`maybe_inappropriate_sex` / `maybe_inappropriate_violence` 等——  
**齐全到不需要逐条再查详情**。

`totalonly` 可做标签快筛的「每个标签多少 MOD」计数；`ids_only` 可做批量 id 拉取，  
都比拉整页省几十倍流量。当前程序都没接。

## 9. 无效 / 有害参数

| 参数                                       | 实测       | 结论                 |
| ---------------------------------------- | -------- | ------------------ |
| `required_flags:"0"/"8"`                 | total 不变 | 传了等于没传，别用          |
| `omitted_flags:"8"`                      | total 不变 | 同上                 |
| `required_kv_tags:[{key:"x",value:"y"}]` | total=0  | 格式或 L4D2 数据不匹配，直接空 |
| `numperpage=1`                           | 回 1 行    | ✅ 可用               |
| `numperpage=200/500`                     | 仍回 100 行 | **硬上限 100**，调大无意义  |

## 10. 按界面功能归纳：能实现到什么程度

### 现在就有

- 关键词搜索（中英文）＋ 标签多选（任一/全部）＋ 5 种排序 ＋ 物品/合集 ＋ 分页

### 加参数就能做（低风险，改 Rust 两个函数 + Worker 一处）

1. **排除标签**：UI 加「不想要」标签组 → `excludedtags`
2. **近期活跃筛选**：勾选框「只要有近期投票的」→ `include_recent_votes_only`
3. **更多排序**：6 种可用排序直接加进下拉框（总票数、好评票、游玩时长系列）
4. **标签计数**：快筛条每个标签旁显示数量 → `totalonly`
5. **审核视图**：按举报数 / 不当内容评级排序 → `query_type=6/19`
6. **合集卡片显示子项数** → `num_children` 已在返回里，纯前端

### 要改链路 / 需实测

1. **深分页翻遍全库**：把第 502 页起改成 `cursor`（顺带修掉现在的空白页 bug）
2. **按作者筛选**：QueryFiles 无 `steamid`，要新增 `GetUserFiles` 调用
3. **时间窗筛选**：`days` 不管用，得用 `query_type=1` + 本地按 `time_created` 过滤

### 做不了

1. 按订阅数 / 评分数值区间筛（接口无参数，只能全量拉回本地筛）
2. 按语言筛或拿中文简介（`language` 无效，中文得抓 `steamcommunity.com` 网页）
3. 反查合集收录关系（`child_publishedfileid` 在 L4D2 无数据）
4. flags / kv tag 过滤（`required_flags` 等实测无效）

## 11. 复现方法

```bash
cd saferoom
node scripts/queryfiles-probe.mjs base      # 必填参数
node scripts/queryfiles-probe.mjs sort      # query_type 0-21
node scripts/queryfiles-probe.mjs page      # 分页 / cursor
node scripts/queryfiles-probe.mjs tags      # 标签 / 排除标签
node scripts/queryfiles-probe.mjs search    # 搜索 + 组合
node scripts/queryfiles-probe.mjs filetype  # 类型枚举
node scripts/queryfiles-probe.mjs child     # 反查
node scripts/queryfiles-probe.mjs days      # 时间窗
node scripts/queryfiles-probe.mjs output    # 返回字段 / 输出控制
node scripts/queryfiles-probe.mjs extras    # flags / kv_tags / 页大小
node scripts/queryfiles-probe.mjs combo     # 组合与特殊排序
```

脚本从 `%APPDATA%/com.saferoom.app/settings.json` 读 Key 和代理，只打印统计数字，  
不打印 Key、不打印拼好的 URL。换机器或换 Key 后可直接重跑验证数量是否变化。
