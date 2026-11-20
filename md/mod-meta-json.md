# 单条 MOD 的 `meta.json` 字段说明

每个按文件夹存放的 MOD 旁边会有一份 `meta.json`，记的是**这个 MOD 自己的来源信息**。
它跟文件放在一起，所以把整个文件夹搬到另一个库、或者库目录换位置，工坊 id、标题、标签、
封面都还在。库级那份 [`order.json`](./order-json.md) 只剩加载顺序。

```
I:\MOD\1086464333\
├── 1086464333.vpk      MOD 本体
├── addonimage.jpg      封面（VPK 里没有图时才存，见 cover 字段）
└── meta.json           本文件
```

- 代码：`src-tauri/src/l4d2/addons.rs`（结构 `FolderMeta`，读写 `read_folder_meta` / `write_folder_meta`）
- 文件名固定为 `meta.json`，与 VPK 同级

> **只在「按文件夹存放」的库里才写**。游戏库是平铺的（`addons/xxx.vpk`、`addons/workshop/xxx.vpk`），
> 往那儿写会让几百个 MOD 共用同一个 `meta.json`，所以下载收尾与补工时都会先判断
> 「父目录是不是库根」，是就跳过。

## 一、字段表

字段名 camelCase，全部可选，缺失或格式不对按默认值解析（`#[serde(default)]`）。
读取时会去掉 UTF-8 BOM（用记事本另存过的文件也能读）。

| 字段 | 类型 | 默认 | 说明 |
| --- | --- | --- | --- |
| `workshopId` | `string \| null` | `null` | 工坊物品 id。本地 MOD 为 `null`。有它 → 列表显示 WORKSHOP 徽章、能回链工坊页；自建库里目录名不是 id 时，这是唯一的来源线索 |
| `customTitle` | `string \| null` | `null` | 用户改的名字（「重命名」写的）。空表示仍用 addoninfo / 工坊标题。跟着文件夹走，换库换机器都还在；平铺的 vpk 没有这份文件，所以那边不支持改名 |
| `title` | `string \| null` | `null` | 工坊上的**原文标题**（接口给什么语言就是什么语言，多数作者写英文）。vpk 里不一定有 addoninfo，光看文件名认不出是哪个 MOD |
| `cnTitle` | `string \| null` | `null` | 工坊**网页**上的中文标题（`workshopItemTitle`）。接口不带本地化标题，中文只在 HTML 里。`null` = 还没抓过；空串 = 抓过、页面没有中文（当「补过」的标记，`finish_entry` 不把空串当标题）；非空直接用 |
| `author` | `string \| null` | `null` | 作者 **SteamID64**（纯数字，如 `76561198006306928`），不是昵称。存 id 是因为昵称会改、会重名；界面显示的昵称由库内 `.saferoom/author-cache.json` 按 id 反查。早期版本这里写的是昵称，读取时按「不是纯数字就当昵称用」兼容 |
| `authorName` | `string \| null` | `null` | 作者昵称的**快照**（接口当时返回的那份）。缓存没有这个 id 时用它兜底；界面优先用缓存（昵称可能已经改了） |
| `publishedAt` | `number \| null` | `null` | 工坊发布时间，**毫秒**（接口给秒，取时 ×1000）。`0` 视作没有 |
| `description` | `string \| null` | `null` | 工坊接口给的**原文简介**（写入时不截断，读进界面时按 320 字截断）。和下面的 `desc` 是两份东西，别互相覆盖 |
| `desc` | `string \| null` | `null` | 工坊**网页**（简体中文）简介。详情面板显示的那段就是它，不联网 |
| `descSegs` | `Seg[]` | `[]` | 上面那份简介的带链接分段版（`{ text, url? }`），空数组表示按 `desc` 平铺 |
| `descAt` | `number \| null` | `null` | 抓这份中文简介的时间（毫秒），`mod_desc_refresh` 的「多久前抓的」靠它 |
| `tags` | `string[]` | `[]` | 工坊标签，**英文原始值**（`Charger`、`Special Infected`…），界面按 `src/tags.ts` 翻中文。addoninfo 基本不填 `addonTags`，「标签」列只能靠这份；与 addoninfo 的标签合并去重（大小写不敏感） |
| `cover` | `string \| null` | `null` | **封面文件名**（不是路径），默认 `addonimage.jpg`。老 MOD 的 VPK 里常常没有图，这时下载会把工坊缩略图存到 MOD 旁边，并存下真正落盘的名字（可能是 `addonimage.gif`，按图片魔数决定扩展名）。**列表缩略图只认这个字段指向的同目录文件**，为空就不显示——不再去解 VPK（一张 500ms，滚一下几十张） |
| `addedAt` | `number \| null` | `null` | 下载/入库时间，毫秒 |
| `sourceUrl` | `string \| null` | `null` | 来源页面，形如 `https://steamcommunity.com/sharedfiles/filedetails/?id=<id>`，方便回去核对 |
| `filename` | `string \| null` | `null` | 工坊接口给的 VPK 文件名原值，可能带作者自己的子目录（`myl4d2addons/louis head_goatee blk_l4d2.vpk`）。注意它跟本地落盘的文件名不一定一致 |
| `fileSize` | `number \| null` | `null` | 工坊接口给的文件大小（字节）。与 `sizeBytes` 不同：这是**下载那一刻接口说的**大小，用来核对「本地这份是不是完整/同一版」 |
| `fileUrl` | `string \| null` | `null` | 内容直链（`https://cdn.steamusercontent.com/ugc/<ugc>/<sha>/`）。地址里带内容 sha，CDN 换了域名时靠它排查 |
| `previewUrl` | `string \| null` | `null` | 工坊封面图地址（`https://images.steamusercontent.com/ugc/...`）。封面文件丢了还能按它重新下 |
| `subscriptions` | `number \| null` | `null` | 当前订阅者数（工坊页「当前订阅者」） |
| `favorited` | `number \| null` | `null` | 当前收藏人数（工坊页「当前收藏人数」） |
| `lifetimeSubscriptions` | `number \| null` | `null` | 被订阅总次数（含已退订） |
| `lifetimeFavorited` | `number \| null` | `null` | 被收藏总次数（工坊页「不重复收藏总计」） |
| `views` | `number \| null` | `null` | 不重复访客数（接口字段就叫 `views`） |
| `sha1` | `string \| null` | `null` | VPK 内容的 sha1（40 位小写十六进制）。文件名会变（`_v1` 后缀、重命名），addoninfo 里的 version 作者又常常不写，只有内容哈希能确定「两个文件是不是同一个东西」 |
| `sha1Size` | `number \| null` | `null` | 算上面那份哈希时文件有多大（字节）。**校验用**，不是当前大小 |
| `sha1Mtime` | `number \| null` | `null` | 算哈希时文件的修改时间（毫秒）。**校验用** |
| `workshopUpdated` | `number \| null` | `null` | 工坊侧最后更新时间（`time_updated`，毫秒），「检查更新」的基线：接口现值比它大才提示有新版。它表示**本地这份对应工坊哪一版**，所以校验发现新版时不会推进它 |
| `files` | `string[]` | 字段缺省 | 包内文件路径清单（正斜杠相对路径，已排序去重）。只在**右键「校验」**时写：那时本来就要解一次包，顺手把目录树记下来，之后不开 vpk 也能查重、比对两版差在哪。没校验过的 MOD 没有这个字段（空数组不写进文件） |

### sha1 的三个字段是一组

算 sha1 要读完整个 VPK（几 GB 的整合包好几秒），所以是**懒算 + 缓存**：全库扫描时不算，
真正要展示时才补（打开组详情、检查更新、判断两份文件是不是同一内容）。

复用条件是「当时那个文件」与「现在这个文件」完全一致：

```
sha1 != null && sha1Size == 当前文件大小 && sha1Mtime == 当前修改时间
```

对不上就当作没有缓存（重新算，算完覆盖这三个字段）。所以**手动替换 VPK 内容后不用清缓存**
—— 大小或修改时间变了自动失效；但如果是「同名同大小、时间也被刻意改成一样」的替换，
会误用旧哈希。

## 二、示例

真实文件（`I:\MOD\121106052\meta.json`，作者缓存里有这个物品，所以 `author` 是 id、
`authorName` 是当时抓到的昵称；`sha1*` 三项还没算过）：

```json
{
  "workshopId": "121106052",
  "title": "Louis Head - goatee",
  "author": "76561198006306928",
  "authorName": "TOG | K1CHWA",
  "publishedAt": 1358492672000,
  "description": "added a goatee to louis head\ntexture/normal\n* this modifies head only\nLOUIS SKIN ARCHIVE\n...",
  "tags": ["Louis"],
  "cover": "addonimage.jpg",
  "addedAt": 1794504622408,
  "sourceUrl": "https://steamcommunity.com/sharedfiles/filedetails/?id=121106052",
  "filename": "myl4d2addons/louis head_goatee blk_l4d2.vpk",
  "fileSize": 8674863,
  "fileUrl": "https://cdn.steamusercontent.com/ugc/98351576809038816/D552F7E0A59501AE767531BB48BA84D42E0AEAEC/",
  "previewUrl": "https://images.steamusercontent.com/ugc/594744798342798306/51355B74543E37C3D5EA30C70E3B890EEACB007F/",
  "subscriptions": 12578,
  "favorited": 544,
  "lifetimeSubscriptions": 41003,
  "lifetimeFavorited": 827,
  "views": 25298,
  "sha1": null,
  "sha1Size": null,
  "sha1Mtime": null,
  "workshopUpdated": 1484417175000
}
```

早期版本写下的文件只有前一半字段（没有 `authorName` / `filename` / `fileSize` / `fileUrl` /
`previewUrl` / 三个订阅收藏浏览数），`author` 可能是昵称；打开一次详情面板就补齐（见下文「写入时机」）。

本地拖入的 MOD 没有工坊来源，只有封面与哈希（`workshopId` / `title` / `sourceUrl` 都是 `null`，
`addedAt` 是导入时间、`sha1Mtime` 是算哈希时那个文件自己的修改时间）：

```json
{
  "cover": "addonimage.png",
  "addedAt": 1794506134735,
  "sha1": "0f1d2c7a4b9e83d5c6019ab27f4e33d0c8b5a961",
  "sha1Size": 4823014,
  "sha1Mtime": 1794506130000
}
```

## 三、写入时机

| 动作 | 入口 | 写法 |
| --- | --- | --- |
| 下载完成（按文件夹存放时） | `downloads.rs` 收尾 | **整份重建**：一次写全 id / 标题 / 作者 id + 昵称快照 / 发布时间 / 简介 / 标签 / 封面 / `addedAt` / `sourceUrl` / 接口原样字段 / `workshopUpdated`；旧的 `sha1*` 三项因此被清空（内容确实换了，重新算才对） |
| 打开详情面板 | `mod_workshop_refresh` | **补齐**：只在该 MOD 的 `filename` / `file_size` / `subscriptions` 有缺失时才请求一次接口，`read → fill_workshop → write`；已有值一律不覆盖，所以**同一个 MOD 只会联网一次** |
| 启动后补工坊信息 | `mods_backfill_titles` | **增量 merge**：`read → fill_workshop → write`（同一套补齐规则，绝不覆盖人工改过的值）；界面选「中文」时把 `cnTitle` 也当一项「缺」来判断 |
| 展开合集补中文标题 | `mods_cn_titles_fill` | 只抓工坊网页那一份（不打接口），`cnTitle` 已有值（含空串标记）就跳过；抓到中文简介时顺手写 `desc` / `descSegs` / `descAt` |
| 详情面板「重新获取」简介 | `mod_desc_refresh` | 抓网页，覆盖 `desc` 三项，并把网页标题写进 `cnTitle`（`title` 保持接口原文） |
| 懒算 sha1 | `mods_sha1` | `read → 填 sha1 三项 → write`（其余字段原样保留） |
| 右键「校验」 | `mod_verify` | **刷新**：`read → refresh_workshop（工坊说了算的字段直接盖，统计数字同步）→ 重算 sha1 → 解包记 files → write`。本地字段（`cover` / `addedAt` / `workshopUpdated` 基线）不动；发现新版时**不推进基线**，新版由下载器落盘后自己写 |

- 写盘是**原子替换**：先写 `meta.json.tmp`，删旧文件，再 rename。半路断电不会留下半个 JSON。
- 下载时的封面写入先于本文件：`save_cover` 返回真正落盘的文件名，直接填进 `cover`；这次没存成
  （工坊图 404 / 网络断）就退回目录里已有的封面文件（游戏库里 Steam 自己放的 `<id>.jpg` 属于这种），
  两个都没有则为 `null`，界面按「无封面」显示而不是空白框。
- `title` 取工坊接口的标题；接口拉不到就退回下载任务里记的标题（那份是解析工坊链接时拿到的）。
- 三个订阅/收藏/访客数（`subscriptions` / `favorited` / `views`）是**抓取那一刻的快照**，不会自动刷新；
  在列表里右键「校验」会重新拉一遍接口并覆盖它们，详情面板的「工坊数据」那一段显示的就是这份值。

## 四、两层信息的合并顺序

一次扫描里，同一个字段最多两处有，后一层在值非空时覆盖前一层：

1. VPK 内的 `scripts/addoninfo.txt` → 标题、作者、版本、`addonTags`、简介
2. **本文件 `meta.json`** → `customTitle` / id / 标题 / 作者（`author` 是 id，显示前查库内作者缓存，
   缓存没有才用 `authorName` 快照）/ 时间 / 简介 / 标签（合并）/ 封面 / sha1 / 更新基线

库级那份 `order.json` 只有顺序，不参与这里的覆盖——所以一个 MOD 的信息永远只在它自己这一个文件里。

### 标题和简介各有两份

`title` / `description` 是接口原文，`cnTitle` / `desc` 是工坊简体中文网页上抓的。两份都留着，
界面按「设置 → 标题与简介语言」挑一套显示，缺一份就回落另一份（不会显示空白）。
切换不重扫、不联网。`description` 和 `desc` **不要互相覆盖**——早期版本把网页那段中文直接写进
`description`，结果「原文」模式下显示的其实是中文。

> 作者名缓存自己的位置：`<库>/.saferoom/author-cache.json`（键是**物品 id**）。
> 换库就换一份；第一次绑定某个库时，如果库内还没有这个文件，会把配置目录里的旧缓存抄过来
> （升级前存在 `%APPDATA%\com.saferoom.app\author-cache.json`）。

## 五、已知限制

- **游戏库不存这份文件**：`addons/xxx.vpk` 是平铺的，父目录就是库根（`workshop/` 也共用），
  写进去等于全库共用一份。所以那边拆包分析每次打开详情重算、`sha1` 不缓存、不能改名。
- `cover` 存的是文件名，不是路径，也不存图片本身：文件名搬动/改名后这个字段只会变成
  「猜得不对」，实际是否显示封面还看 `cover_path()` 找不找得到（它先认
  `addonimage.{jpg,jpeg,png,gif}`，再认 `<vpk 同名>.{jpg,jpeg,png}`），所以字段过期不会导致图片消失。
- `tags` 存英文原文，中文翻译在代码里（`src/tags.ts`），这里改中文不会生效。
- 游戏库平铺时作者缓存仍写在该库的 `.saferoom` 里（`author-cache.json`）。

## 六、按最新标准重刷整个库

老库里可能混着好几代字段：`author` 里存的是昵称、缺 `authorName`、缺接口原样字段、
甚至没有 `files`。`mods_meta_normalize` 一次性把整个库对齐到当前标准：

| 做的事 | 说明 |
| --- | --- |
| 格式归一 | 用当前 `FolderMeta` 读进来再写出去，字段名 / 顺序 / 缺失项一次对齐 |
| 作者迁移 | `author` 是昵称的，挪进 `authorName`，再从接口 `creator` 拿 **SteamID64** 填回 `author` |
| 字段补齐 | 批量请求 `GetPublishedFileDetails`（一次 100 个，1300 个 MOD 约 14 个请求） |
| 本地兜底 | `cover`（找得到封面文件才写）/ `addedAt`（没有就取 vpk 的修改时间）/ `sourceUrl` |

**不动的东西**：`sha1*`、`workshopUpdated`（版本基线）、已有的 `title` / `description` /
统计数只在接口给了非零值时才覆盖——基线被推进会让「检查更新」再也报不出新版。

几点行为约束：

- 有 MOD 自己的文件夹才处理（游戏库平铺、整个库共用一个 `meta.json` 的情况直接拒绝执行）；
- **第一批接口就失败就整体报错**、一个文件都不写：拿不到工坊字段时重写只是把 schema 重排一遍，
  还会把扫描缓存全部作废；
- 内容没变化的文件不写盘（`text == old_text` 就跳过）。**但不会严格幂等**：`subscriptions` /
  `views` / `favorited` 是实时计数，两次执行之间有人订阅、有人看就会变，这些文件会重写
  （实测 4928 个：首次 4454 个重写，之后每轮只剩 300~650 个）；
- 写盘走「写 `meta.json.new` → 改名覆盖」而不是原地覆盖：这台机器上直接覆盖已有文件会被拦
  （`os error 5 拒绝访问`，第三方杀软的文件保护），建新文件则放行；
- 作者昵称一次性做成快照再并发写盘——`authors::name()` 要抢全局锁，被后台「补作者」任务占着时，
  整批会从 50ms 一个文件退化到 2s 一个（实测 1314 个从 40 分钟降到 40 秒）。
- 接口给的是**快照**：`subscriptions` 之类只在非零时覆盖，所以从没被订阅过的物品这几栏仍是
  `null`，不是漏写。

入口在「设置 → MOD 库 → 元数据维护」，按钮右边会跟着显示两段进度（取工坊数据 / 写入
`meta.json`），跑完把「共 N 个 / 新建 / 重写 / 作者改存 ID / 未变 / 工坊查不到」留在下面。
只对自建库有效，游戏库那一条会被禁用。

