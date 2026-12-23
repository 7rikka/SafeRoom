# 内容标签：基于 VPK 结构的判断规则

SafeRoom 里每个 MOD 有两套标签，互不相干：

| | 工坊标签 | 内容标签（本文） |
|---|---|---|
| 来源 | 作者自己在工坊页面勾的 | 扫描时按包内文件结构算出来的 |
| 可靠性 | 常漏填，偶尔被当成广告位塞一整句话 | 由包内实际内容决定，作者改不了 |
| 是否需要联网 | 需要（解析工坊时写入 `meta.json`） | 不需要 |
| 界面开关 | 设置 →「标签来源」= 工坊标签 | 设置 →「标签来源」= 内容分析 |

代码只有一处：`src-tauri/src/content_tags.rs`（判定）+ `src/tags.ts`（英文显示）。

---

## 1. 一次判定做了什么

扫描每个 VPK 时会把目录树读进内存，`content_tags::classify()` 拿到的是
`(包内路径, 解包后字节数)` 的迭代器。它同时算两样东西：

1. **大类标签** —— 这个包主要是地图 / 模型贴图 / 音效……
2. **精细主体** —— 具体是谁、哪把枪、哪个道具（`人物 · 教练`、`武器 · AK-47`）

最后拼成一个字符串数组写进 `ModEntry.contentTags`，例如：

```json
["特感 · Charger", "感染者贴图", "感染者模型"]
```

第一个永远是精细主体（认得出的话），后面是大类。界面标签列按顺序显示前两个，
其余折叠成 `+N`。

---

## 2. 第一层：大类标签（27 条规则）

规则按**路径前缀**匹配，**顺序即优先级**，第一个命中的就是结果（`models/survivors/`
必须排在 `models/` 前面，否则角色模型会全部归到「模型」）。

| # | 路径前缀 | 标签 |
|---|---|---|
| 1 | `maps/` | 地图 |
| 2 | `missions/` | 战役脚本 |
| 3 | `models/survivors/` | 幸存者模型 |
| 4 | `models/infected/` | 感染者模型 |
| 5 | `models/weapons/` | 武器模型 |
| 6 | `models/w_models/` | 武器模型 |
| 7 | `models/v_models/` | 武器模型 |
| 8 | `models/props` | 场景模型 |
| 9 | `models/` | 模型 |
| 10 | `materials/models/survivors/` | 幸存者贴图 |
| 11 | `materials/models/infected/` | 感染者贴图 |
| 12 | `materials/models/weapons/` | 武器贴图 |
| 13 | `materials/models/` | 模型贴图 |
| 14 | `materials/vgui/logos/` | 喷漆 |
| 15 | `materials/vgui/` | 界面 HUD |
| 16 | `materials/spray/` | 喷漆（旧版工具目录，兼容保留） |
| 17 | `materials/particle/` | 粒子特效 |
| 18 | `materials/` | 材质贴图 |
| 19 | `sound/music/` | 音乐 |
| 20 | `sound/` | 音效 |
| 21 | `particles/` | 粒子特效 |
| 22 | `scripts/vscripts/` | 玩法脚本 |
| 23 | `scripts/` | 数值调整 |
| 24 | `resource/closecaption` | 字幕文本 |
| 25 | `resource/` | 界面 HUD |
| 26 | `scenes/` | 角色语音 |
| 27 | `cfg/` | 配置 |
| 28 | `survivors/` | 配置 |

匹配是 ASCII 大小写不敏感的（`starts()`），不区分 `Models/` 和 `models/`。

不在上表中的路径（`addoninfo.txt`、`readme.txt`、封面图等）不参与统计，
所以它们不会因为「条数多」把标签顶歪。

### 2.1 特殊一级标签：SourceMod插件

`addons/sourcemod/` 目录存在，且该目录下带有 `.smx` 文件时，强制加上一级标签
`SourceMod插件`（不看体积占比门槛——插件文件通常很小）。只有目录没有 `.smx`，
或 `.smx` 不在 `addons/sourcemod/` 下，都不算。

### 2.2 特殊一级标签：SourceMod插件源码

`addons/sourcemod/scripting/` 下存在 `.sp` 源码文件时，强制加上一级标签
`SourceMod插件源码`（同样不看体积占比门槛）。`scripting/include/` 下的 `.inc`
头文件、或不在 `scripting/` 下的 `.sp` 都不算。同时带 `.smx` 的完整包两个标签都会给。

### 2.3 特殊一级标签：玩法脚本

`maps/` 下被引擎按固定名加载的关卡脚本 txt（`*_level_sounds.txt`、`*_commentary.txt`、
`*_particles.txt`、`*_entities*.txt`）通常只有几十 KB，按字节份额会被 0.5% 门槛滤掉。
只要包里存在这类文件，就强制加上一级标签 `玩法脚本`（不走体积占比门槛）。

---

## 3. 第二层：精细主体（69 条）

### 3.1 匹配方式

不看目录，只看**路径里的词**：

```
materials/models/infected/armoured_charger/titan_body.vtf
└─ 最后 4 段：infected / armoured_charger / titan_body.vtf
└─ 切词后：infected, armoured, charger, titan, body, vtf
└─ 命中 charger → 特感 · Charger
```

- 路径按 `/` 取**最后 4 段**，再按非字母数字切词（`_`、`-`、`.`、空格都算分隔）
- 词表里带下划线的 key（`rifle_ak47`）切两段，所以能匹配到 `w_rifle_ak47`
- **两段 key 优先于单段**：`w_rifle_ak47` 不会变成「M16 步枪」
- 单段 key 走哈希表查询（`OnceLock` 初始化一次）

之所以不按目录判断类别：L4D2 的物品模型就摆在武器目录下
（`models/w_models/weapons/w_eq_defibrillator.mdl` 是除颤器），按目录猜必错。

### 3.2 人物（9）

| 路径关键词 | 显示 |
|---|---|
| `adawong` | 艾达·王 |
| `rochelle` | 罗谢尔 |
| `francis` | 弗朗西斯 |
| `louis` | 路易斯 |
| `ellis` | 埃利斯 |
| `coach` | 教练 |
| `zoey` | 佐伊 |
| `nick` | 尼克 |
| `bill` | 比尔 |

### 3.3 特感（8）

中文社区平时直接说英文名，「冲撞者」反而要反应一下，所以显示名保留英文。

| 路径关键词 | 显示 |
|---|---|
| `smoker` | Smoker |
| `boomer` | Boomer |
| `hunter` | Hunter |
| `witch` | Witch |
| `charger` | Charger |
| `jockey` | Jockey |
| `spitter` | Spitter |
| `tank` | Tank |

### 3.4 武器（38）

**多段 key（先匹配）**

| 路径关键词 | 显示 |
|---|---|
| `pistol_magnum` | 马格南手枪 |
| `shotgun_chrome` | 铬管霰弹枪 |
| `shotgun_spas` | SPAS 霰弹枪 |
| `sniper_military` | 军用狙击枪 |
| `sniper_scout` | 侦察狙击枪 |
| `grenade_launcher` | 榴弹发射器 |
| `hunting_rifle` | 猎枪 |
| `rifle_desert` | 沙漠步枪 |
| `rifle_ak47` | AK-47 |
| `smg_silenced` | 消音冲锋枪 |
| `pumpshotgun` | 木制霰弹枪 |
| `autoshotgun` | 战斗霰弹枪 |
| `baseball_bat` | 棒球棍 |
| `cricket_bat` | 板球棍 |
| `frying_pan` | 平底锅 |

**单段 key**

| 路径关键词 | 显示 |
|---|---|
| `chainsaw` | 电锯 |
| `crowbar` | 撬棍 |
| `golfclub` | 高尔夫球杆 |
| `nightstick` | 警棍 |
| `pitchfork` | 草叉 |
| `katana` | 武士刀 |
| `machete` | 砍刀 |
| `shovel` | 铁锹 |
| `pistol` | 手枪 |
| `rifle` | M16 步枪 |
| `smg` | 冲锋枪 |
| `shotgun` | 霰弹枪 |
| `ak47` | AK-47 |
| `deagle` | 沙鹰 |
| `guitar` | 吉他 |
| `tonfa` | 警棍 |
| `knife` | 小刀 |
| `m60` | M60 |
| `m16` | M16 |
| `mp5` | MP5 |
| `sg552` | SG552 |
| `awp` | AWP |
| `axe` | 斧头 |

### 3.5 物品（14）

| 路径关键词 | 显示 |
|---|---|
| `defibrillator` | 除颤器 |
| `upgradepack` | 弹药升级包 |
| `firework_crate` | 烟花箱 |
| `propanetank` | 瓦斯罐 |
| `oxygentank` | 氧气罐 |
| `cola_bottles` | 可乐瓶 |
| `pain_pills` | 止痛药 |
| `adrenaline` | 肾上腺素 |
| `pipe_bomb` | 土制炸弹 |
| `vomitjar` | 呕吐罐 |
| `medkit` | 医疗包 |
| `molotov` | 燃烧瓶 |
| `gascan` | 油桶 |
| `ammo` | 弹药 |

---

## 4. 输出规则

### 4.1 主体门槛

主体要**占包内总字节的 15%** 才写进标签（`SUBJECT_SHARE`）。
一个音效包里夹带几个模型文件，不该变成「人物 · 教练」。

**武器例外**：包里存在该武器的 `.mdl` 模型文件（`models/.../*.mdl`）时，即使单把枪
的份额不到 1%，也直接输出对应的 `武器 · XX` 标签——多武器整合包（如 2479504815）
每把枪占比都很小，按总字节门槛会被全部挡掉。武器文件名支持常见别名：
`huntingrifle`、`desert_eagle`、`desert_rifle`、`dual_pistola`/`pistola`、
`silenced_smg`、`snip_scout` 等。

同一类别（比如同时改了教练和尼克的皮肤）允许各出一条单人标签，
但其余主体的份额要 ≥10%（`SUBJECT_SHARE_SECOND`），并且必须同类别：

```
人物 · 教练   +   人物 · 尼克     ✓（两条独立单人标签）
人物 · 教练、尼克                  ✗（不拼成一行）
人物 · 教练   +   武器 · AK-47     ✗（跨类别不跟着出）
```

### 4.2 大类门槛

按**字节数**排序（不是文件条数——音效包常夹几百个小 xml，按条数会把「配置」顶上来）：

- 份额 ≥ 2%（`MIN_SHARE`）才上榜
- 或者：文件数 ≥ 8 且份额 ≥ 0.5%（`MIN_SHARE_MANY`）
- **不设标签数量上限**，所有达标的大类都保留
- 一个都过不了时，至少留体积最大的那一个

### 4.3 完整例子

| MOD | 包内主要路径 | 输出 |
|---|---|---|
| `[AOT/SNK] Armored Titan as Charger` | `models/infected/charger.*` + `materials/models/infected/armoured_charger/*` | `特感 · Charger`、`感染者贴图` |
| `[AOT/SNK] Mikasa as Rochelle` | `models/survivors/rochelle.*` + `materials/models/custom/*` | `人物 · 罗谢尔`、`幸存者贴图` |
| `Clank Defib Unit` | `models/w_models/weapons/w_eq_defibrillator.*` | `物品 · 除颤器`、`模型贴图` |
| `Let's Build: Deconstruction` | `maps/*.bsp` | `地图`、`材质贴图` |
| `Don't Stop Me Now Jukebox` | `sound/music/*.mp3` | `音乐` |

---

## 5. 已知限制

1. **自定义目录的皮肤认不出人**：`materials/models/sion/` 这种作者自建的目录名里没有
   角色名。能认出来是因为包里的**模型文件**还叫 `charger.mdl`；如果作者把模型也改名了，
   就只剩大类。
2. **`models/props*` 不参与主体识别**：场景道具动辄几万个文件，名字表里没有它们要
   的东西，直接跳过省时间。代价是 `models/props/.../medkit.mdl` 这类认不出。
3. **最多两段 key**：`pistol_magnum` 这种两段能匹配，真出现三段 key 会退化成单段匹配。
4. **只认名字表里有的东西**：自定义角色（非官方 8 人）没有名字可认，只给大类。

---

## 6. 性能

全库 4928 个 MOD、约 150 万条包内路径，首次全扫（缓存失效时）约 20 秒。

为了不让标签拖慢扫描，做了三件事：

1. **前缀筛**：只有 `models/`、`materials/models/`、`sound/player/` 的路径才切词，
   地图包 / 音效包 / 脚本包的文件直接跳过
2. **零分配小写化**：先判断路径里有没有大写字母，没有就直接用原串（Steam 包里几乎全小写）
3. **哈希索引**：单段 key 走 `HashMap`，两段 key 按首词分组，避免「每个词 × 七十条规则」
   的窗口比对（那是 34 秒的老实现）

扫描缓存（`<库>/.saferoom/scan-cache.json`）带版本号 `SCAN_CACHE_VERSION`：
判定逻辑一变就加一，老缓存整体作废、下次启动重扫。当前版本 **7**。

日常（缓存命中）扫描只做几次 `stat`，几秒内完成，标签直接读缓存。

---

## 7. 和界面的关系

- 设置 →「标签来源」切换到「内容分析」后，列表标签列、筛选浮层、MOD 详情里的「标签」
  全部换成这一套（`useLibrary.tagSource`）
- 设置 →「标签语言」只影响工坊标签的翻译；内容标签本身是中文，
  切成英文时 `src/tags.ts` 的 `CONTENT_TAG_EN` 会把「武器 · AK-47」翻成
  「Weapon · AK-47」（只翻类别前缀，名字保持可读）
- 精细主体标签在任何排序里都排最前（`sortTags` 里的 `·` 判断）
- 详情面板的「拆包分析」区块列的是原始统计（顶层目录、内容类型），和标签是同一份
  `ModAnalysis` 的两面，口径一致

---

## 8. 筛选浮层里的分类分组

标签面板（`src/components/TagFilterPopover.vue`）不再是一长串平铺的标签，
而是按**分类**分层显示：分类头（可折叠 + 全选框 + 合计命中数）下面挂具体标签。

分类表在 `src/tags.ts`（`TAG_CATEGORIES` / `CATEGORY_MEMBERS` / `SUBJECT_CATEGORY`），
归类键用的是**中文名**——工坊 tag 是英文枚举（`Sounds`），内容 tag 直接就是中文
（`音效`），两边都先翻成中文再归类，同一个词自然落进同一组。

| 分类 | 内容 |
| --- | --- |
| 玩法模式 | 战役 / 对抗 / 生存 / 清道夫 / 写实 / 合作 / 单人 / 突变 |
| 地图 | 地图 |
| 模型 | 模型 / 场景模型 / 幸存者模型 / 感染者模型 / 武器模型 / 动作 |
| 贴图 | 贴图 / 模型贴图 / 材质贴图 / 幸存者贴图 / 感染者贴图 / 武器贴图 |
| 音频 | 音效 / 音乐 / 角色语音 |
| 界面 | 界面 / 界面 HUD / 字幕文本 |
| 特效 | 粒子特效 / 喷漆 |
| 玩法 | 脚本 / 玩法脚本 / 战役脚本 / 数值调整 / 配置 |
| 武器 | 武器 / 近战武器 / 步枪 / 手枪 / 霰弹枪 / 冲锋枪 / 狙击枪 / 榴弹发射器 / M60 / 投掷物 |
| 感染者 | 特殊感染者 / 普通感染者 / 坦克 / 女巫 / 猎人 / 烟鬼 / 呕吐者 / 冲撞者 / 骑师 / 吐酸者 |
| 角色 | 角色 / 佐伊 / 路易斯 / 弗朗西斯 / 比尔 / 尼克 / 教练 / 埃利斯 / 罗谢尔 |
| 物品 | 物品 / 医疗包 / 除颤器 / 肾上腺素 / 止痛药 |
| 其它 | 其它 / 趣味 / 服务器 / 工具 / 插件 |

精细主体标签按**前缀**归类（`SUBJECT_CATEGORY`）：
`人物 · 罗谢尔` → 角色，`特感 · Charger` → 感染者，
`武器 · AK-47` → 武器，`物品 · 除颤器` → 物品。
前缀后面就是单个名字，按「 · 」取前缀归类即可。

几条交互约定：

- 分类头的勾选框 = 全选/全不选这一类；半选时画一条横杠（`minus` 图标），
  右边显示 `已选数/总数`（如 `3/5`）
- 分类头右侧的数字是**并集命中数**（命中任一标签即可），
  不是各标签数量相加——相加会重复计数。数值由 `countOf` 回调从列表算
- 标签超过 6 个的分类默认收起（武器 51 / 感染者 24 / 角色 12 / 物品 11），
  手动展开后保持展开状态
- 搜索时所有分类强制展开；搜到分类名（"贴图"）就整组显示，
  只搜到标签（"AK-47"）就只显示那一条

