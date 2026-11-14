# 库内元数据 `mods.json` 字段说明

`mods.json` 是**库级**元数据，一条记录对应库里一个 VPK，跟着库走（库目录换位置不影响，
但记录不会跟着单个 MOD 文件夹搬走 —— 那种场景靠 MOD 自己的
[`meta.json`](./mod-meta-json.md) 兜底）。

- 位置：`<库目录>/.saferoom/mods.json`
- 代码：`src-tauri/src/mods_meta.rs`（结构 `ModMeta` / `MetaFile`，读写 `MetaStore`）
- 目录：`<库目录>/.saferoom/` 还放 `state.json`（自建库启停）、`folders.json`（虚拟分组）、
  `lists.json`（MOD 清单）、`groups.json`（多 VPK 组）。旧版本用的是 `.l4d2mm`，
  `state_dir()` 会整目录改名迁移一次，改不动就继续用旧目录名。

## 一、为什么要有这个文件

VPK 是只读的压缩包，改不了里面的 `scripts/addoninfo.txt`。而这些信息又不属于「MOD 本身」：

| 想记的东西 | addoninfo 里有没有 | 只能记在库旁边的原因 |
| --- | --- | --- |
| 自定义名称 | ❌ | 用户改名不该动原文件（改完还要能还原） |
| 工坊 id / 标题 / 标签 / 简介 | ❌ | addoninfo 基本不填 `addonTags`，标题也常是英文旧名 |
| 加载优先级 | ❌ | 顺序是「库」的属性，与文件内容无关 |
| 拆包分析结果 | ❌ | 算一次几百毫秒，缓存下来免得每次点开都重算 |

## 二、顶层结构

```json
{
  "mods": { "<相对路径>": { /* ModMeta */ } },
  "order": ["<相对路径>", "..."]
}
```

| 键 | 类型 | 说明 |
| --- | --- | --- |
| `mods` | `object<string, ModMeta>` | 以**相对库根的路径**为键。游戏库里就是 `workshop/xxx.vpk` 或 `xxx.vpk`，自建库按文件夹存放时是 `<id>/<id>.vpk` |
| `order` | `string[]` | 加载优先级顺序，见第五节。可能包含 `mods` 里没有的旧条目（不删，只忽略） |

### 键的归一化

键由 `key()` 统一处理：反斜杠转正斜杠 + `to_ascii_lowercase()`。所以手写 `WORKSHOP\1.VPK`
和 `workshop/1.vpk` 是同一个条目。**写文档/写脚本时按正斜杠小写写**，与扫描出来的
`ModEntry.fileName` 一致。

## 三、`mods` 下每个条目的字段

字段名是 camelCase（`#[serde(rename_all = "camelCase")]`），全部可选，缺字段按默认值
（`None` / 空数组）解析，不会因为少一个键就报错。

| 字段 | 类型 | 默认 | 写入者 | 说明 |
| --- | --- | --- | --- | --- |
| `customTitle` | `string \| null` | `null` | 重命名（`mod_rename`、批量重命名） | 用户自定义名称。**空白字符串会被过滤成 `null`**，表示恢复原始标题；值会 trim |
| `workshopId` | `string \| null` | `null` | 下载完成、补工坊信息 | 工坊物品 id。有它就算「工坊来源」（`isWorkshop`），列表显示 WORKSHOP 徽章与回链；自建库按 `<id>/` 存放时，路径上看不出来源，只能靠这个字段 |
| `workshopTitle` | `string \| null` | `null` | 下载完成、补工坊信息 | 工坊上的原始标题。vpk 里不一定有 addoninfo，光看文件名认不出是哪个 MOD |
| `publishedAt` | `number \| null` | `null` | 补工坊信息 | 工坊发布时间，**毫秒**（接口给秒，已 ×1000）。本地文件时间会被下载/复制改写，只有它靠得住；列表「上传于 …」用它 |
| `workshopDescription` | `string \| null` | `null` | 补工坊信息 | 工坊页简介。vpk 里的 addoninfo 往往是英文，工坊简介才是作者主要维护的那份 |
| `tags` | `string[]` | `[]` | 补工坊信息、导入 | 工坊标签，保留**英文原始值**（列表按 `src/tags.ts` 翻译）。写入时 trim + 大小写不敏感去重；本地导入的文件会被打上 `本地导入` |
| `analysis` | `object \| null` | `null` | 打开详情、重新分析（`mod_detail` / `mod_analyze`） | 拆包分析结果，结构见第四节 |
| `addedAt` | `number \| null` | `null` | 下载完成、入库记录 | 入库时间，毫秒。**已有值不会被覆盖**（`record_added` 只在为空时写） |
| `workshopUpdated` | `number \| null` | `null` | 下载完成、「检查更新」 | 工坊 `time_updated`，毫秒。检查更新拿它和接口现值比；为 `0` 或缺失视作没有基线 |

> `priorityRank`（加载优先级序号）**不在文件里**：它就是该条目在 `order` 数组里的下标，
> 由 `rank()` 现算。`versions`、`groupId`、`enabled`、`hasImage` 等也都是扫描期算出来的
> 运行时字段，不落盘（启停状态在 `addonlist.txt` / `state.json`，组在 `groups.json`）。

## 四、`analysis` 子结构（拆包分析）

只在打开过一次详情之后才有值（拆目录树很快，但没必要每次扫描都算），点一次缓存一次；
**不写进 MOD 文件夹的 `meta.json`**。

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `fileCount` | `number` | VPK 目录里的条目总数 |
| `totalBytes` | `number` | 解包后总字节数（preload + 数据段） |
| `storedBytes` | `number` | VPK 里实际占用的字节数（只算数据段），两者差就是压缩/内嵌 preload 的量 |
| `vpkVersion` | `number` | VPK 头里的版本号，目前都是 `1` |
| `kinds` | `string[]` | 内容类型（中文），**按文件数从多到少**排；只收录被 `classify()` 认出的目录 |
| `topDirs` | `DirCount[]` | 顶层目录占用，按字节降序，**最多 8 条** |
| `hasAddoninfo` | `bool` | 是否含 `scripts/addoninfo.txt` |
| `campaign` | `bool` | 含 `maps/` 或 `missions/`，大概率是战役/地图 |
| `analyzedAt` | `number` | 分析时间，毫秒 |

`topDirs` 的每一项：

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `dir` | `string` | 顶层目录名（`materials`、`models`…，根目录文件为空串） |
| `files` | `number` | 该目录下文件数 |
| `bytes` | `number` | 该目录解包后字节数 |

`kinds` 的取值只有这 11 种（见 `classify()`，按前缀匹配，先命中先用）：
`地图`(`maps/`)、`战役`(`missions/`)、`模型`(`models/`)、`材质贴图`(`materials/`)、
`音效`(`sound/`)、`粒子特效`(`particles/`)、`脚本`(`scripts/`)、`界面文本`(`resource/`)、
`场景`(`scenes/`)、`配置`(`cfg/`)、`角色配置`(`survivors/`)。其余目录不计入 `kinds`
（但仍计入 `topDirs` 与 `fileCount`）。

## 五、`order`：加载优先级

- **越靠前越优先**，`order[0]` 是 `rank = 0`（界面显示的优先级 1）。
- `addonlist.txt` 里没有、`order` 里也没有的条目：`rank = None`，界面显示「默认」。
- 扫描时会 `complete_order()` 一次：把没排过位置的条目**按扫描顺序追加到末尾**，
  从此全库都是 `1..N` 的连续序号（只在这份文件真的缺条目时才写盘）。
- 建组时 `coalesce_blocks()` 会把同组成员在 `order` 里**收拢成连续一段**（位置取组内第一个
  成员原来的槽位）。组是「这几个 VPK 合起来才算一个 MOD」，中间插进别的 MOD，分包在
  `addonlist.txt` 里就被隔开了，游戏会加载不全。
- 游戏库：调序会**同步重写 `addonlist.txt` 的条目顺序**（游戏按这个顺序加载，同名资源后者
  覆盖前者）。自建库只记在 `mods.json`，不碰游戏文件。
- 删除 MOD 时 `remove()` 同时删 `mods` 条目**和 `order` 里的位置**。

## 六、完整示例

真实文件里的一个条目（`I:\MOD\.saferoom\mods.json`，这个 MOD 还没打开过详情，所以
`analysis` 为 `null`、也没补工坊信息）：

```json
{
  "mods": {
    "180925247/180925247.vpk": {
      "customTitle": null,
      "workshopId": "180925247",
      "workshopTitle": "Day Break (Campaign)",
      "publishedAt": null,
      "workshopDescription": null,
      "tags": [],
      "analysis": null,
      "addedAt": 1794502184714,
      "workshopUpdated": null
    }
  },
  "order": ["180925247/180925247.vpk"]
}
```

打开过详情、也补过工坊信息之后，同一条会长成这样（`analysis` 结构示例，数值是示意）：

```json
{
  "mods": {
    "1086464333/1086464333.vpk": {
      "customTitle": "装甲巨人",
      "workshopId": "1086464333",
      "workshopTitle": "[AOT/SNK] Armored Titan as Charger",
      "publishedAt": 1500755392000,
      "workshopDescription": "Armored titan was a track star in highschool!",
      "tags": ["Charger", "Special Infected"],
      "analysis": {
        "fileCount": 12,
        "totalBytes": 4823014,
        "storedBytes": 4801200,
        "vpkVersion": 1,
        "kinds": ["模型", "材质贴图"],
        "topDirs": [
          { "dir": "materials", "files": 6, "bytes": 1820444 },
          { "dir": "models", "files": 6, "bytes": 3002570 }
        ],
        "hasAddoninfo": true,
        "campaign": false,
        "analyzedAt": 1794506134735
      },
      "addedAt": 1794506134735,
      "workshopUpdated": 1500755392000
    }
  },
  "order": ["1086464333/1086464333.vpk"]
}
```

## 七、写入时机一览

| 动作 | 入口 | 改动 |
| --- | --- | --- |
| 下载完成 | `downloads.rs` 收尾 | `workshopId`、`workshopTitle`、`addedAt`（同时给每个落盘文件写一份 `meta.json`） |
| 重命名 / 批量重命名 | `mod_rename`、批量改名命令 | `customTitle` |
| 调加载顺序 | `mods_reorder` | `order`（游戏库连带 `addonlist.txt`） |
| 打开详情 / 重新分析 | `mod_detail`、`mod_analyze` | `analysis` |
| 启动后补工坊信息 | `mods_enrich` | `workshopTitle`、`publishedAt`、`workshopDescription`、`tags` |
| 检查更新 | `mods_check_updates` | 只给**没有基线**（值为空或 0）的条目补写 `workshopUpdated`，已有基线不覆盖 |
| 拖入导入 .vpk | `import` | `tags += 本地导入`、`addedAt`（导入的文件没有工坊来源，id 仍为空） |
| 扫描 | `mods_scan` | 只补 `order`（缺条目时） |

## 八、读取与容错

- 序列化用 `to_string_pretty`（两空格缩进），UTF-8 无 BOM。
- **读取是「要么全有要么全无」**：`read_to_string` 或 `serde_json::from_str` 任一失败，
  整个文件按空结构处理（`unwrap_or_default()`），不弹错、不备份 —— 表现就是自定义名称、
  加载顺序、拆包缓存集体消失。手改这份文件请保证是合法 JSON。
- 写入是直接 `fs::write`，**不是原子写**。真正怕断电的是 MOD 文件夹里的 `meta.json`
  （那份是 tmp + rename），`mods.json` 丢了可以重扫重建大部分内容。
- `MetaStore` 是「读一次 → 改内存 → `save()` 整份写回」。多个实例并发写会互相覆盖
  （后保存的赢），所以 `save()` 都紧跟在一次完整操作之后，不长持有。

## 九、与单条 `meta.json` 的合并顺序

一次扫描里信息的来源有三层，后一层覆盖前一层：

1. VPK 内的 `scripts/addoninfo.txt` → 标题、作者、版本、`addonTags`、简介
2. `<MOD 文件夹>/meta.json` → 工坊 id/标题/作者/发布时间/简介/标签/封面/sha1/更新基线
3. **本文件 `mods.json`** → 非空时覆盖上一层（`None` 不会把已有值冲掉）

具体到字段（`MetaStore::apply()`）：

| 字段 | 合并方式 |
| --- | --- |
| `customTitle` | 直接用本文件的值（含清空）——单条 `meta.json` 没有这个字段 |
| `workshopId` / `workshopTitle` / `publishedAt` / `workshopDescription` / `workshopUpdated` | 本文件非空时覆盖 |
| `tags` | **追加合并**，大小写不敏感去重，不覆盖 |
| `analysis` | 直接替换（本文件为 `null` 时就把缓存清掉了） |

也就是说冲突时**库级记录赢**，单条 `meta.json` 主要是「文件夹被搬走 / 换库之后」的兜底。
两边的值来源相同（都写在下载完成那一刻），正常不会打架。

已知代价：

- `customTitle` 与 `analysis` **只存在库级**，把 MOD 文件夹单独搬到另一个库，自定义名称和
  拆包缓存会丢（工坊 id/标题/标签不会）。
- 作者名不在本文件里：库里 `meta.json` 的 `author` 存的是作者 SteamID64，昵称由
  同目录的 `author-cache.json`（`<库>/.saferoom/author-cache.json`）按物品 id 反查。
  缓存跟着库走，换库就换一份；没有库时（工坊页闲逛）才退到配置目录。

## 十、同目录下的 `scan-cache.json`（扫描缓存）

`.saferoom/` 里还有一份前端不读、只给扫描器自己用的文件：`scan-cache.json`。
它解决的问题很具体——打开一个 VPK 要读头部、把整棵目录树读进内存、再找
`addoninfo.txt`，机械盘上平均 3~4 ms 一个，1300 个就是四五秒；而绝大多数扫描
（启动、下载完自动刷新、手动点一下）文件根本没变。

结构（紧凑 JSON，1300 条约 1.4 MB）：

```json
{
  "version": 2,
  "entries": {
    "1086464333/1086464333.vpk": {
      "size": 31668828,
      "mtime": 1794506132929,
      "metaSize": 551,
      "metaMtime": 1794579015332,
      "coverName": "addonimage.jpg",
      "coverSize": 32331,
      "coverMtime": 1794579015326,
      "entry": { "fileName": "…", "title": "…", "hasImage": true, "…": "…" }
    }
  }
}
```

**命中条件**（全部相等才复用，否则重新解析该文件）：

| 字段 | 说明 |
| --- | --- |
| `size` / `mtime` | VPK 自己的大小与修改时间 |
| `metaSize` / `metaMtime` | 同目录 `meta.json`，都 0 表示没有这个文件。大小也要比——同一毫秒内连改两次时 mtime 可能一样 |
| `coverName` / `coverSize` / `coverMtime` | 封面文件。补封面（`tools/covers.py`）只往目录里丢文件，VPK 和 `meta.json` 都不动，所以必须单独记 |

`version` 对不上整份当空（宁可慢一次也不读错结构）。扫完只在有变化时才写，
写盘走 `tmp` + 改名。

这份文件**删掉是安全的**，下次扫描会重建，只是慢一次。怀疑标题/封面不对时，
删它比翻代码快。

缓存复用不改变语义：`enabled` 每次仍从 `addonlist.txt` 现读，`customTitle` /
`priorityRank` / `analysis` / `groupId` 仍由本文件与 `groups.json` 在扫描后覆盖。
