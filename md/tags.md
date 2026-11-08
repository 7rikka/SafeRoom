# 创意工坊标签中英对照

L4D2 工坊的 tag 是作者勾选的**固定英文枚举**（`Campaigns` / `Versus` / `Co-op` …），
接口和网页都只给英文。界面要显示中文，靠 `src/tags.ts` 里的 `TAG_ZH` 做映射；
没收录的原样显示，避免瞎翻把作者自定义的标签改坏。

- 代码：`src/tags.ts`（`TAG_ZH` / `PRIORITY` / `translateTag` / `translateTags`）
- 使用处：工坊详情页的标签 chip、合集右栏的「游戏内容 / 游戏模式」分组
- 本文档与代码的对应关系：**加词条时两处都改**（代码是唯一生效的地方）

## 一、映射表（与 `TAG_ZH` 逐条一致，共 42 条）

### 玩法模式

| 英文（工坊原文） | 中文 | 说明 |
| --- | --- | --- |
| `Campaigns` | 战役 | 工坊页把它归在 **Game Content** 组里（见第二节） |
| `Campaign` | 战役 | 单数写法，个别老物品用 |
| `Versus` | 对抗 | |
| `Survival` | 生存 | |
| `Scavenge` | 清道夫 | |
| `ScavengeMode` | 清道夫 | 作者手填标签，会与 `Scavenge` 撞译，展示时去重 |
| `Realism` | 写实模式 | |
| `Realism Versus` | 写实对抗 | |
| `Co-op` | 合作 | 注意是半角连字符 |
| `Single Player` | 单人 | |
| `Mutations` | 突变模式 | |

### 内容类型

| 英文（工坊原文） | 中文 | 说明 |
| --- | --- | --- |
| `Maps` / `Map` | 地图 | 单复数同译 |
| `Scripts` | 脚本 | |
| `Survivors` / `Survivor` | 角色 | 「幸存者」这个 tag 本身也常与人物名一起出现 |
| `Sounds` / `Sound` | 音效 | |
| `Models` / `Model` | 模型 | |
| `Textures` / `Texture` | 贴图 | |
| `Weapons` / `Weapon` | 武器 | |
| `Melee` | 近战武器 | 工坊的近战/冷兵器 MOD 常用，别翻成「混战」 |
| `UI` | 界面 | |
| `HUD` | 界面 HUD | 与 `UI` 区分，避免两个 chip 一模一样 |
| `Animations` | 动作 | |
| `Particles` | 粒子特效 | |
| `Sprays` / `Spray` | 喷漆 | |
| `Items` / `Item` | 物品 | 道具类 MOD 的统称 |

### 医疗道具（L4D2 的细分 tag）

| 英文 | 中文 |
| --- | --- |
| `Medkit` | 医疗包 |
| `Pills` | 止痛药 |
| `Adrenaline` | 肾上腺素 |
| `Defibrillator` | 除颤器 |

### 其它

| 英文 | 中文 |
| --- | --- |
| `Other` | 其它 |
| `Fun` | 趣味 |
| `Music` | 音乐 |
| `Server` | 服务器 |
| `Tools` | 工具 |
| `Addon` | 插件 |

## 二、工坊页的真实分组（实测 2026-11-08）

工坊物品页右侧的标签不是一坨，而是**分组**的：`<div class="workshopTags">` 里先是
`<span class="workshopTagsTitle">Game Content:&nbsp;</span>`，后面跟若干个 `<a>标签</a>`。
接口只给扁平 `tags[]`，这层归类只能从网页 HTML 抓（`workshop::parse_tag_groups`）。

采集方式：抓 43 个物品页（2026-11-08 的 trend / toprated / mostrecent 三个列表）后聚合，出现的组：

| 分组（原文） | 该组出现过的 tag |
| --- | --- |
| `Game Content` | Campaigns、Scripts、Textures、Models、UI |
| `Game Modes` | Single Player、Co-op、Realism |
| `Survivors` | Survivors、Bill、Francis、Louis、Zoey、Coach、Ellis、Nick、Rochelle |
| `Infected` | Special Infected、Witch、Common Infected |

两点要注意：

1. `Survivors` / `Infected` 是**人物筛选器**，不是内容类型；人物名（`Bill`、`Witch` …）在
   `TAG_ZH` 里没有收录，界面按英文原样显示——这是有意的，人名不需要翻译。
2. 上面是**样本里出现过的** tag，不是官方全集。新版工坊浏览页不再渲染完整 tag 树
   （`browse/?appid=550` 的 HTML 里查不到 `workshopTags`），没法一次性列出全部，
   只能靠个案页反推。`Versus` / `Survival` / `Scavenge` / `Mutations` 等在
   `requiredtags[]` 筛选里可用，说明 tag 存在，只是样本物品没有勾到。

分组标题的中文只在界面层做映射（`WorkshopView.vue` 的 `TAG_GROUP_ZH`）：

| 网页原文 | 界面显示 |
| --- | --- |
| `Game Content` | 游戏内容 |
| `Game Modes` | 游戏模式 |
| 其它（`Survivors` / `Infected` …） | 原样显示 |

## 三、翻译与展示规则

1. **语言开关**：`translateTag(tag, "en")` 直接返回原文，不查表；只有 `zh` 才翻译。
   开关来自设置里的「标签语言」（`tagLang`）。
2. **大小写 / 空白不敏感**：`normalizeKey` 会再做一次忽略大小写的匹配，
   `campaigns`、`Campaigns ` 都能命中。
3. **未收录原样显示**：拼错的、作者自创的、人物名一律保持英文，不做机器翻译。
4. **去重**：`translateTags` 翻译后按结果去重（`Map` + `Maps` 都翻成「地图」→ 只留一个）。
5. **排序**：`sortTags` 先按 `PRIORITY` 里的常见玩法标签排（战役 → 对抗 → 生存 → … → 界面 HUD），
   不在表里的按中文 `localeCompare` 排。所以界面上「写实模式、合作、单人」的顺序是
   **我们排的**，不是作者勾选顺序。
6. 标签长度不做截断：chip 会换行，合集右栏用 `word-break: break-word`。

## 四、新增一个词条

```ts
// src/tags.ts
export const TAG_ZH: Record<string, string> = {
  // …
  "Last Stand": "最后一战",   // ← 英文原文必须和工坊完全一致（含空格、大小写）
};
```

- 只有**高频玩法**标签才值得加进 `PRIORITY`，否则会打乱现有展示顺序
- 加完在本文档对应分组补一行，保持两处一致
- 不要翻译人名（`Bill` / `Zoey` / `Witch`）和作者自创标签

## 五、和解析流程的关系

标签本身不用额外请求：`GetPublishedFileDetails` 每条都返回 `tags[{tag}]`
（见 [workshop-api.md](workshop-api.md) 第 1 节）。只有**分组**要抓网页，
而且和中文标题、星级、评价数共用同一次 HTML 请求（`workshop::scrape_page`），
所以带分组标签解析不会额外多一次网络往返。
