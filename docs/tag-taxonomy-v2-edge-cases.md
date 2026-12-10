# 边界案例详录（v2 标签体系配套）

> 配套 `tag-taxonomy-v2.md` §10。全部样本取自本机 `I:\MOD` 的 4,923 个可解析条目，
> 数字由 `../vpk-scan/edge_cases*.py` 直接跑出，可复现。**未改任何代码。**
>
> 用法：每条案例给「现象 / 实测 / 为什么难 / 建议 / 规则」。§6 是可直接抄进 `classifier` 的
> 判定顺序，§7 是可以当回归用例的固定 id 集。

---

## 0. 总表

| # | 案例 | 实测规模 | 现方案结果 | 建议 |
|---|---|---|---|---|
| E01 | 空壳/说明包 | 41 未识别 + 21 包全无效 | 其它/未识别 | 待归类 + 落原因 |
| E02 | 包中包（.7z） | 3 语音包 | 靠标题猜 | 标「包内压缩，未展开」 |
| E03 | 嵌套根目录 | 8 包 | 一级乱飘（同一包判成环境/音效） | 剥前缀后再判 |
| E04 | 资产深埋（tutorial/、source files/） | 14 包 | 不命中任何域 | 剥到资产根 |
| E05 | 目录名写错 | 10 包 / 235 条 | `sounds/` 音效不生效 | 音效 + 无效路径 |
| E06 | 根目录直放资产 | 8 包 | 靠标题 | 按扩展名兜底 |
| E07 | 作者工程文件稀释权重 | ~30 包 | 份额被 source 目录吃掉 | 剔出统计 |
| E08 | 缺 meta/空目录 | 9 个 | 不进列表 | 静默跳过 |
| E09 | 标题关键词误伤 | 2 包误判地图 | 地图/单关 | 收窄关键词 + 需 bsp |
| E10 | 分卷/素材包（只有材质没 bsp） | ≥6 包（最大 10,062 文件） | 环境/场景道具 | 地图·素材包 |
| E11 | 地图附属文件 | 62 包 level_sounds / 8 包 nav / 9 包 lmp | 有的被吞进音效 | 一律当地图附属 |
| E12 | 只有 .raw/.pwl | 3 包 | 地图/地图修正 ✅ | 保留，但要剥 `left4dead2/` |
| E13 | 开场/菜单视频 media/*.bik | 11 包 | 3 未识别 / 3 环境 / 1 界面 | 界面·开场与菜单视频 |
| E14 | 加载图标 `l4d_spinner` | 20 包 | 3 未识别 | 界面·加载画面 |
| E15 | 方案文件 resource/*.res | 78 包 | 2 未识别 | 界面·菜单布局 |
| E16 | 工具贴图 materials/tools | 23 包 | 3 未识别 | 环境·材质（或无标签） |
| E17 | 道具音效被判「角色语音」 | 9 包 | 音效/角色语音 ❌ | 音效/道具音效 |
| E18 | 纯枪声包 | 84 包 | 音效/武器音效 | 保留 + 关联武器 |
| E19 | `s_panel_*` 头像分流 | 129 界面 / 542 角色 | 5 例明显错判 | 按命中数比 + 文件名兜底 |
| E20 | 幸存者·通用认不出人 | 222 | 通用 | 用**文件名**救回 171 |
| E21 | 特感·通用/多种 | 100 | 通用 | 文件名救 + 不读工坊标签 |
| E22 | 只有材质的皮肤包 | 569（无 models） | 环境/界面/未识别 | 角色·通用（材质包） |
| E23 | 全武器/多型号包 | 46（≥3 家族） | 落到单一型号 | 武器·通用（多类混合） |
| E24 | 数值 vs 动画（scripts 与 assets 同包） | 26 包 | 一半判「数值与机制」 | 先判脚本占比 |
| E25 | `.ani` 动作替换 | 249 包含 ani，103 走 slot 表 | 散在 8 个一级 | 新增「动作与动画」 |
| E26 | 替换率对角色失效 | 42/1127 纯替换 | 属性失真 | 只当筛选，不当标签 |
| E27 | 同一个人抢同一个 .mdl | 全库 | 只有 CRC 冲突 | 域重叠预警 |
| E28 | 重复投稿/同标题多包 | 5×、3×、2× | 各自独立 | 折叠成「同系列」 |
| E29 | 文件名乱码（GBK/UTF-8 混） | 数十条 | 关键词判据失效 | 解码失败降级 |
| E30 | 超大整合包（>8,000 文件） | 8 包 | 单域吞掉全包 | 主域 + 关联域 |

---

## 1. 输入层：还没开始判就已经错了

### E01 空壳 / 只有说明

**现象**：包里有 `addoninfo.txt` + 封面，再加一个 txt 或 docx。
**实测**（41 个未识别里的典型）：

| id | 标题 | 实际文件 |
|---|---|---|
| 3478746231 | sml the secrect door replace l4d2 intro | `read me!!.docx` |
| 3736773032 | PLACEHOLDER. | `placeholder.txt` |
| 3789122574 | Left 4 Dead 2 | `game.txt` |
| 3115433358 | Insufficient indexing solution | 一个乱码 txt |
| 3705096470 | (Read DESCRIPTION) Free Multi Aim … | `screenshot 2026-04-12 143101.png` |

**为什么难**：这类包在游戏里可能真有用（比如 `.docx` 里写的是安装说明，实际内容要靠外部下载），
但**从包内完全无法推断**。
**建议**：不要叫「其它」，叫 **待归类**，详情页显示具体原因：`只有说明文件` / `只有截图` /
`压缩包未展开` / `路径不在游戏命名空间`。
**规则**：剔除清单之外**没有任何**可判文件 → `其它/待归类` + `reason` 字段。

---

### E02 包中包

**现象**：真正的 MOD 是包里的一个 `.7z`。
**实测**：

- `2402086767` 明日方舟斯卡蒂语音包(Louis) → 3 个文件，只有一个 `skadi voice replace louis.7z`
- `3606107678` Elaina Japanese - Louis Voice Pack → 单文件 `elaina_ja_louis.7z`
- `2962324809` DOA Leifang Voice Pack (Ellis) → 同上，现在掉进未识别

**为什么难**：不解包就不知道里面是什么；解包要额外的 7z 运行时，且解压炸弹有风险。
**建议**：**不解包**。判据靠标题，同时打质量标记「内容在压缩包内」——这类包本来就需要用户手动处理，
提示比猜测有用。
**规则**：`*.7z|*.zip|*.rar` 且占包内文件 ≥30% → 走标题兜底 + `risk:["包内压缩"]`。

---

### E03 嵌套根目录（整包多套了一层）

**现象**：路径以 `left4dead2/`、`left4dead2_dlc1/`、`biker dlc1/`、`addons/`、`bluearchive_music_mod/` 开头。
**实测**：8 包，其中 4 个一级直接判错：

| id | 标题 | 首个路径 | 现判 | 应为 |
|---|---|---|---|---|
| 2562313298 | 碧蓝绫波语音 Ayanami Sounds for Coach | `left4dead2/sound/player/.../adrenaline01.wav` | 环境/材质与贴图 ❌ | 音效/角色语音 |
| 664216310 | Prinz Eugen Voice Pack for Francis | `biker dlc1/alertgiveitem01.wav` | 环境 ❌ | 音效/角色语音 |
| 3107518620 | Library Of Omen … Tank music | `bluearchive_music_mod/sound/music/tank/tank_metal.wav` | 角色/特感·坦克 ❌ | 音效/音乐 |
| 3801550626 | COD:MW2019 graphics overhaul | `left4dead2/materials/correction/*.pwl.raw` | 地图/地图修正 ✅ | 同（侥幸） |

**为什么难**：游戏**不会**读这些路径（addon 内容必须以 `sound/`、`materials/` 等为根），
但它们看起来"很像"内容，会被词表命中一部分、漏掉一部分，于是份额算歪。
**建议**：判定前先**剥根**——若首段是 `left4dead2*` / `addons` / 任何不含资产根的目录，
就把路径截到第一个已知资产根（`sound/materials/models/scripts/maps/particles/resource`）再判。
剥过根 = 打「路径多套一层」标记（游戏里大概率不生效）。
**规则**：`first_seg ∉ ROOTS` 且路径中存在 `/<ROOT>/` → 取该段起，`risk += "嵌套根"`。

---

### E04 资产深埋

**现象**：资产在 `tutorial/`、`source files/`、`decompiled 0.74/`、`modelsrc/` 里。
**实测**：14 包 / 2,838 条。典型 `1378984404` Shadow Company soldier：
`tutorial/materials/vgui/s_panel_lobby_mechanic.vtf` —— 这包其实是角色皮肤（判成了 角色/幸存者·Ellis，靠别的路径救的）。
`2016928299` MG42 替换 M60：38/68 个文件在 `source files/m60/...dmx/animation/*.smd`。
**为什么难**：同一现象有两种成因——(a) 作者把源工程一起打包了（该忽略），
(b) 作者把内容放错位置（该报警）。两者只能靠"目录名像不像工程目录"区分。
**建议**：`source files|source flies|src|modelsrc|mapsrc|decompiled|decom|_backup|materials_backup|original(s)|redundant` → 直接剔除统计，不报警（工程文件常见）。
`tutorial|555|skeeto|nekovpk` 这类不明目录 → 剥根后照常判 + 标记「资产不在标准路径」。
**规则**：两张名单分开；只有后者进 `risk`。

---

### E05 目录名写错

**现象**：根目录名拼错，游戏彻底不认。
**实测**（10 包 / 235 条）：

| 写法 | 条数 | 包 | 样本 |
|---|---|---|---|
| `sounds/`（多一个 s） | 14 | 2 | 2539442881 Corxea Champuru Hunter (Sounds pack) |
| `materials/model/`（少一个 s） | 208 | 6 | 2854761836 Xenoblade common infected（422 文件里 208 条在这） |
| `materials/models/models_kit/` | 4 | 1 | 3312879700 Disturbed in the Suburbs |
| `materials/vgui/vgui/` | 9 | 1 | 2269935628 Huế Citadel |

**为什么难**：`sounds/` 那包**全部 14 个 wav 都在 `sounds/` 下**，游戏里一句都播不出来，
但工坊照样有订阅。判"音效"是对的（用户确实是来找声音的），判"没问题"就错了。
**建议**：分两件事——**归属仍按剥根后的语义**（音效），**另打 `risk:["无效路径"]`**，
详情页红字提示「路径拼写错误，游戏可能不加载」。不要因为拼错就归"其它"。
**规则**：错拼表命中 → 剥成正确根再判，同时 `risk += "无效路径: sounds/"`。

---

### E06 根目录直放资产

**现象**：`.vtf/.wav/.mdl` 直接躺在 addon 根。
**实测**：8 包。`1865712476` Half Life Laser+Ammo Sound → `2ass123124.wav`、`lase sights.wav`（判音效/角色语音，勉强对）。
`3480609932` tank white day ost → 根目录 `taank.wav`（原文就拼错），判成 角色/特感·坦克 —— 实际是**坦克音乐**。
`3393936176` Furude Rika Spray Pack → `rika_1.vtf`…`rika_5.vtf`（喷漆，未识别）。
**为什么难**：没有目录就没有语义，只剩扩展名和文件名。
**建议**：扩展名兜底：`.wav/.mp3` → 音效（二级看文件名，`music/theme/ost` → 音乐）；
`.vtf/.vmt` → 若标题含 spray/喷漆 → 界面·喷漆，否则 环境·材质；`.mdl` → 看文件名里的人名/怪名。
**规则**：`/` 不在路径里 → 走「根目录兜底」分支，优先级低于所有目录判据。

---

### E07 工程文件稀释权重

**现象**：作者把 `.smd/.qc/.dmx/.psd` 源文件打包，导致"资产份额"被拉低。
**实测**：`source files` 9 包、`source flies` 5 包（作者把 files 拼成 flies）、`source` 2、`src` 1、
`modelsrc` 1、`mapsrc` 1。合计约 19 包。

`2548367272` COMM: Bonk! Sugar Frenzy [Pain Pills] 50 文件里 30 个在 `source files/`，
判 道具/医疗 是靠剩下 20 个；`2555532249` TRADE: Ami [Zoey] 45 个里 28 个是 smd，份额只剩 0.5。

**建议**：`*.smd|*.qc|*.qci|*.dmx|*.psd|*.blend|*.max|*.ma|*.mb` 一律不参与份额（连 `source files/` 一起剔）。
副作用：份额分母变小，conf 更可信。

---

### E08 缺 meta / 空目录

**实测**：9 个 —— `.saferoom`（本应用自己的状态目录，必须排除！）+ 8 个工坊 id
（2631342767、2789914911、2904572528、3278575046、3288114866、3320925608、3819171525、3835117660）。
**建议**：扫描时 `.saferoom`、`addonlist.txt`、`*.vpk` 同级临时目录必须在遍历阶段就跳过；
其余无 meta 的按"损坏条目"计数显示，不要静默吞掉（用户会以为丢了）。

---

## 2. 一级判定：域选错了

### E09 标题关键词误伤

**现象**：标题里有 `map`，但内容跟地图无关。
**实测**：

| id | 标题 | 内容 | 现判 | 应为 |
|---|---|---|---|---|
| 3096020990 | Weapon Normal **Map** Restorations | 8 个 `materials/models/v_models/weapons/*.vmt`（法线图修复） | 地图/单关 ❌ | 武器/通用（多类混合） |
| 3298020017 | Subtler Default Cube**map** | `materials/engine/defaultcubemap.vtf` | 地图/单关 ❌ | 环境/材质与贴图 |
| 2806848583 | **Campaign** Versus (Play as the infected) | 34 个 `models/znfected/*.mdl`（特感模型） | 地图/单关 ❌ | 角色/特感·通用 |

**为什么难**：`map` 在 3D 美术语境里是"贴图/法线图/立方体贴图"，在 L4D2 语境里是"关卡"。
**建议**：标题兜底里 `map` 只在**同时**满足"标题含 campaign/survival/versus/chapter 之一"或
"`part|chapter` 计数"时才当地图；`normal map|cubemap|bumpmap|texture` 一律从标题里先屏蔽。
**规则**：`title_hint()` 里加一层屏蔽词，且**标题兜底永不能产出「地图·单关」**，
除非有 `.nav/.lmp/.raw` 或 `maps/` 路径作证（地图必须有实锤）。

---

### E10 分卷 / 素材包（有材质、没 bsp）

**现象**：地图作者把一张图拆成多条工坊投稿：本体（bsp）一条、材质/模型一条。
**实测**（这是最容易被当成"环境贴图"的一类）：

| id | 标题 | 文件数 | 现判 |
|---|---|---|---|
| 3832046025 | Dark Carnival: 28 Years Later - **Content Pack** | 10,062 | 环境/场景道具 |
| 3761590125 | Paradise of Doom (Part 3) | 8,408 | 环境/场景道具 |
| 3828792302 | Pesaro 3a Dose [Part 3] | 7,969 | 环境/场景道具 |
| 121827720 | Death Woods - Part VI | 66（全是 `materials/nature`） | 环境/材质与贴图 |
| 191664206 | Stargate Atlantis Survival Map (Part 3) | 162 | 地图/单关（靠标题，conf 0.37） |
| 3125526392 | Fatal Freight "Patch" - Part 2 | 11（nav + 环境） | 环境/场景道具 |

注意同一系列的其他分卷：Death Woods Part II–V 都是"地图/单关"（有 bsp），
**只有 Part VI 掉到环境**——不是规则随机，是那一卷只发了材质。
**为什么难**：内容域判断（材质=环境）完全正确，但**玩家找的是地图**。
**建议**：地图二级新增 **素材包（无 bsp）**：命中条件 = 无 bsp，但
(a) 标题含 `part|content pack|map|chapter`，或
(b) 有 `maps/*.nav` / `maps/*_level_sounds.txt` / `maps/*.lmp` / `materials/correction/*`。
再挂辅助属性 `mapFor`（从标题里抽战役名，如 "Death Woods"），让"Death Woods"搜索能一次带出 6 卷。
**反向注意**：真正的环境贴图包（给官方图换材质的）不该进来 —— 它们没有 nav/lmp/level_sounds，
标题也不带 Part。这条区分是可靠的。

---

### E11 地图附属文件反被当成主内容

**现象**：`maps/*_level_sounds.txt`、`maps/*.nav`、`maps/*.lmp` 是地图的附属，但现规则把 `maps/` 前缀
一律 `return None`（不算任何域），于是这些包靠别的域定一级。

**实测**：

- 带 `maps/*_level_sounds.txt` 的 62 包，其中 12 包**不是**地图：
  `2587559199` Loony Park Melee Pack（近战包，150 文件，判音效/武器音效）、
  `2838078823` Resident Evil Stun Rod（判玩法）、`3123799099` The Sacrifice - Rebirth（判音效）。
- 只有 `.nav` 没有 bsp 的 8 包：`3125526392` Fatal Freight Patch Pt2、`2806848583` Campaign Versus 等。
- 带 `.lmp`（实体补丁，如 `maps/c8m2_subway_l_0.lmp`）的 9 包，`3045897759` 直接掉未识别。

**为什么难**：附属文件证明"作者在改某张官方图"，但不等于"这包是地图"——
一个近战武器包也可能附带 `level_sounds`（作者顺手调了出生音）。
**建议**：分两级证据：
- **强证据**（单独就能定地图）：`.bsp`、`materials/correction/*.raw`、`mission` 里引用 bsp。
- **弱证据**（只在没有其它域占优时生效）：`.nav/.lmp/level_sounds`。
**规则**：弱证据命中且最大域份额 < 25% → 地图·地图修正；否则挂 `related=["地图"]`，不改主域。

---

### E12 只有 `.raw/.pwl/.hdr`

**实测**：3 包 —— `3190542295` Dead Air Remastered（`materials/correction/airport_main.raw`）、
`3798654586` enhanced RTGI/raytracing（154 文件）、`3801550626` COD:MW2019 graphics overhaul（248 文件，含 `left4dead2/` 前缀）。
现判"地图/地图修正"是对的。
**注意**：这类包体积大、文件多（RTGI 154 个 `.raw`），是**光照/可见性重制的合集**，
玩家语义上属于"画面增强"而不是"新地图"。建议保留"地图修正"作为二级，
但在详情页写"改写官方地图光照/可见性"，不要与"新关卡"共用一套文案。
**规则**：`.raw/.pwl/.hdr` 计数 >0 且无 bsp → 地图/地图修正（不受份额影响，这是唯一允许"少量文件压过大量环境贴图"的例外）。

---

### E13 开场 / 菜单视频

**现象**：`media/l4d2_intro.bik`、`media/l4d2_background0*.bik`、`media/valve*.bik`。
**实测**：11 包，现在四种结果：

| 结果 | 例 |
|---|---|
| 未识别 | `198823475` Mirai Nikki Opening 1 Intro（单文件 `media/l4d2_intro.bik`） |
| 未识别 | `3126277516` Half-Life 2 ballin intro |
| 环境/材质与贴图 | `2084911481` RE2 Remake HUNK Menu Cinematic Background ❌ |
| 界面/加载画面与菜单 | `2984596049` 90s Rap Full Menu w/ Background ✅ |

**为什么难**：`.bik` 不在任何现有规则里，落进"含 media/ 但无其它信号"的灰区，
被判环境是因为文件名 `background` 命中了词表。
**建议**：`media/*.bik` 单列 → **界面 / 开场与菜单视频**（新二级）。判据极简单可靠。
**规则**：`media/` 下 `.bik` 计数 ≥1 且占包内文件 ≥50%（排除 addonimage） → 界面/开场与菜单视频。

---

### E14 加载图标

**现象**：`materials/engine/l4d_spinner.vtf`（加载转圈图）。
**实测** 20 包；其中 `2616811065` 加载图标19、`3834017325` 朝日捣蛋冬优子替换加载图标 掉未识别，
`1676770350` Eden's Cross [Loading Icon] 靠标题救回界面。
**为什么难**：`materials/engine/` 不在界面判据里（只认 `vgui` / `resource/ui`）。
**建议**：`materials/engine/l4d_spinner*` → 界面 / 加载画面与菜单。
同目录还有 `camerarendertarget.vtf`（地图自带，别抢）——所以只认 `spinner`。
**规则**：`materials/engine/l4d_spinner` → 界面（强判据，conf 1.0）。

---

### E15 方案文件 `resource/*.res`

**实测**：78 包。绝大多数已正确进"界面"（`1178432760` SCHISM HUD、`1587377210` HUD Lightning 614 文件），
但 `1873618093` Radio Space Font（`resource/clientscheme.res` + `l4d360uischeme.res`）掉未识别，
`3832031679` Semi-Transparent Developer Console（`resource/sourcescheme.res`）也掉未识别。
**为什么难**：现在只认 `resource/ui`，而方案文件在 `resource/` 根。
**建议**：`*.res`（`resource/` 任意层级）→ 界面；二级按内容分 `菜单与方案`（scheme/clientscheme）与
`HUD 与图标`（`resource/ui/hud/*`）。
**规则**：`resource/*.res` 且无 `materials/vgui` → 界面/菜单与方案。

---

### E16 工具贴图

**现象**：`materials/tools/climb.vtf`（爬梯高亮）、`toolsnodraw/toolsskybox`（地图自带的无渲染材质）。
**实测**：23 包。`131096435` Ladder of Barber's pole（只 2 个文件：`materials/tools/climb.vtf`）掉未识别；
`2969710076`、`321219474` 同类。
**为什么难**：`materials/tools/` 是编辑器辅助材质，本身不属于任何玩家域；
但 `climb.vtf` 是"爬梯提示"，玩家确实会找。
**建议**：`materials/tools/climb.vtf` 单列 → 界面/HUD（提示类）。其余 `tools*` 剔除不参与判定
（地图包里成百上千条 `toolsskybox`，会把份额灌成"环境"）。
**规则**：`toolsskybox|toolsnodraw|toolsblack|toolsinvisible|toolsblocklight` → 剔除；
`climb.vtf` → 界面（弱证据）。

---

### E17 道具音效被判「角色语音」

**现象**：`sound/player/survivor/heal/*.wav`（治疗音）挂在 `sound/player/` 下，按现规则
`player → 角色语音`。
**实测** 9 包：`3025963740` Medkit Pokemon Healing Station Sound、`3580566850` Lady Gaga Healing Sound For Medkit、
`2937689072` minecraft eating sound - pills、`3466446162` Medkit Sound: Item Roulette（单文件）、
`268928475` Soda Drink Sound For Pills。全部 conf=1.0，**自信地判错**。
**为什么难**：路径第二段（`player`）粒度太粗，`player/survivor/heal` 是**道具使用音**，
`player/<角色>/voice` 才是角色语音。
**建议**：音效二级改成按**第三段**切，且加一张"语义覆盖表"：

| 路径片段 | 二级 |
|---|---|
| `player/<角色>/voice` | 角色语音 |
| `player/survivor/heal|using|use` | 道具音效 |
| `weapons/`、`weapons/<枪名>/` | 武器音效 |
| `npc/infected/<类>/` | 感染者语音 |
| `music/` | 音乐 |

`道具音效` 是新增二级（与 E18 的"武器音效"对称），数量约 9–15 包，可直接挂关联域"道具"。
**规则**：先匹配第三段覆盖表，再不济才退回第二段。

---

### E18 纯枪声包（真实语义重叠，非错误）

**实测** 84 包（最大分歧类）。`2916493031`…`3436068071` 这类只有 `sound/weapons/*.wav`。
现判"音效/武器音效"。
**建议**：保持判定，但 `related=["武器"]`，让"武器"筛选也能带出来（详 `v2 §7.5`）。
**这条不需要改规则，只需要承认它是双域的。**

---

### E19 `s_panel_*` 头像分流

**现象**：`materials/vgui/s_panel_<角色>.vmt` 是 HUD 头像；整人皮肤常顺带它。
**实测**：带 `s_panel_*` 的包 671 个 —— 判界面 129、判角色 542。现规则（`s_panel < 角色路径` → 角色）
大体对，但有 5 例明显错：

| id | 标题 | s_panel | 角色路径 | 现判 |
|---|---|---|---|---|
| 1532723088 | FO4 Deathclaws | 8 | 28 | 界面/HUD（conf 0.30）❌ 应角色 |
| 195882024 | South Park Survivors | 8 | 12 | 界面（0.38）❌ |
| 2179275559 | Haku Maid 弱音女仆 R-18 | 2 | 6 | 界面（0.33）❌ |
| 1674657943 | RE:ORC Nighthawk HUD [Francis] | 4 | 0 | 界面（1.0）✅ 真 HUD |
| 1180789818 | Ink 4 Dead - Octoling Survivor (Zoey) | 2 | 6 | 界面（0.50）❌ |

**为什么难**：`s_panel` 命中数少（2–8）但**每张都是"信号量"很大的文件**（一张头像就能改一个人的辨识度），
按文件数比大小天然吃亏。
**建议**：改成"**s_panel 是否伴随 `.mdl`**"：
- 有 `models/**/*.mdl`（哪怕只有 1 个）→ 角色，s_panel 视为附带。
- 无 `.mdl`，只有 `.vtf/.vmt` → 界面。
这一条能同时修掉上面 4 个错，且不动 1674657943（它真没 mdl）。
**规则**：`has_mdl ? 角色 : 界面`，与命中数无关。

---

### E20 幸存者·通用：认不出是谁（222 个）

**现象**：作者把贴图放在自建目录（`materials/models/player/ct_sas/`、`materials/models/n7legion/`、
`materials/models/characters/toppi/`…），路径里没有官方内部名。
**实测** 222 个，抽查 12 例全部是"有角色路径但无人名"。
**关键发现**：**文件名里有** 人名 —— `deathclaw_bill.vmt`、`n7legion/deathclaws/deathclaw_louis.vtf`。
**统计**：222 个里，**171 个**仅靠文件名：`<人名>.vtf|.vmt|.mdl` 就能唯一确定 1 个人。
**建议**：判二级时把**文件名（去掉扩展名和 `_color/_normal/_d/_n` 后缀）**纳入内部名匹配，
命中唯一一人 → 该人；命中多人 → 通用；一人未命中 → 通用。
剩余 51 个（23%）才是真正的技术上限（作者改模型名 / 纯材质包，见 E22）。
**规则**：`basename` 匹配优先级高于目录；但**必须唯一**，`bill_and_francis.vmt` 之类不许硬猜。

---

### E21 特感·通用/多种（100 个）

**实测** 100 个，其中 53 个工坊标签里明确写了单个特感（`2942548630` Super RNG Tank(Remodel) tag=Tank，
`3410878926` WWZ Bull Charger tag=Charger）。
**为什么不能用**：标签是**评估基准**，当输入就是自证。
**建议**：这 53 个的路径其实"差一点"——多数是 `materials/models/infected/<自建名>/*`，
中文/英文怪名在标题里（`Destiny Darkblade Charger`、`Alien Runner Jockey`）。
**规则**：标题里的怪名匹配放在"角色域已定、二级未定"时启用（比通用标题兜底更窄）；
剩下的才是真·多种。
**迁移风险**：这条会让一致率从 88% 升到 ~91%，但**评估必须把这批排除**，否则是自证。

---

### E22 只有材质的皮肤包（569 个）

**现象**：包内**只有 `materials/`、没有 `models/`**，且路径里既没有 `survivors` 也没有 `infected`。
**实测** 569 包，结果四处散落：环境/材质与贴图（`Avril Lavigne Concert`、`Death Woods Part VI`）、
界面/HUD、玩法、未识别（`Destroyer [Girls' Frontline 2] : Materials`、
`[Blue Archive] Sunohara Kokona SwimSuit Material`、`[KSEP/L4N] Chiffon materials` 144 文件）。
**为什么难**：作者把"模型包"和"材质包"拆成两条投稿；单看材质包，只有目录名/贴图名暗示绑在谁身上。
**建议**：分三种处理
1. 目录/贴图名命中官方内部名或文件名人名 → 角色/<人>（E20 的规则）。
2. 目录名是纯作者名（`toppi`、`elaina20261104`、`xiaohei2026`、`tkelhci_0w0`）+ 标题含角色作品名 → 角色/通用（材质包）。
3. 完全无线索 → 待归类，reason=`纯材质包`。
绝不判"环境"——环境是场景美术，角色材质是皮肤，两者玩家不会在同一处找。

---

### E23 全武器 / 多型号包

**现象**：一个包改所有枪。
**实测** 46 包命中 ≥3 个武器家族。最典型 `1395791042` All Weapons Reanimations（195 文件，
4 个 `scripts/weapon_*` + 191 个材质），判成 **武器/近战**（why=46/183 —— 近战文件数最多）。
`2819677409` All Weapons Reanimation V2 判 **步枪**（263 assets）。
**为什么难**：按"文件最多的家族"取值，全武器包必然落到文件名前缀最多的那一类。
**建议**：命中家族数 ≥3 → **武器/通用（多类混合）**，不看数量。这条现在只有 168 个包在"通用"，
其中一部分是这种，但至少上面两个会归位。
**规则**：`distinct_family_count >= 3 → 通用（多类混合）`，且当 `通用` 时详情页列出家族清单。

---

### E24 数值 vs 动画（scripts 与 assets 同包）

**实测** 26 包同时有 `scripts/weapon_*.txt` 与模型/贴图。现判极不稳定：

| id | 标题 | scripts | assets | 现判 |
|---|---|---|---|---|
| 1578585482 | Aliens - M41A Full Conversion Pack | 3 | 6 | 数值与机制 |
| 2918826192 | Suzuran × Luo Xiao Hei Silenced HK USP | 1 | 35 | 步枪 |
| 2999154307 | Cheating Weapon 作弊武器 | 20 | 4 | 数值与机制 ✅ |
| 3270353193 | {Reincarnation} - Settings 1 | 19 | 32 | 数值与机制 |
| 2972192390 | COD:BO M202A1 FLASH | 1 | 23 | 通用（多类混合） |

问题：`1 个 scripts + 35 个贴图` 判"步枪"是对的（贴图为主），但 `3 scripts + 6 assets` 判"数值"就牵强。
**建议**：按**脚本占比**：`scripts_bytes / total_bytes >= 0.5` → 数值与机制；否则按型号。
并且加一条：`scripts/weapon_*` 的存在**只降为修饰面 `nature=数值`**，不参与一级二级竞争 ——
除非脚本占比过半。
**规则**：`weapon_script_share >= 0.5 → 武器/数值与机制`（现有 144 个仍成立）。

---

### E25 `.ani` 动作替换（结构缺失）

**现象**：`models/v_models/*.ani`、`models/infected/anim_*.ani`、`models/xdreanims/<角色>_slot_0NN.ani`。
**实测**：249 包含 `.ani`；其中 **103 包**走 `slot` 动画表（xdreanims 风格：同一动作对 4–8 个角色各一份）。
这 103 包现在的一级分布：角色 67、音效 17、其它 7、道具 6、界面 1、玩法 1、地图 2、环境 1、武器 1。

典型错判：

| id | 标题 | 现判 | 应为 |
|---|---|---|---|
| 2895993545 | [xdR] RE5 Hit Spin Animation | 其它/未识别 | 动作/受击 |
| 3034955102 | Witch挠人替换电击动作（for Defibrillator） | 道具/医疗 | 动作/治疗 |
| 3827855960 | 把全体治疗动作换成女性摩擦动作 | 其它/未识别 | 动作/治疗 |
| 3088074725 | xdR: TF2 Sniper Anims [Spitter] | 角色/特感·喷吐 | 动作/喷吐 |

**为什么难**：`.ani` 是纯动作数据，**没有对应模型**（模型还是官方的），所以任何"模型路径"判据都不命中；
而它又不是音效、不是脚本。
**建议**：新增**一级「动作与动画」**（或者退化方案：在角色/道具下加"动作"二级 + 全库统一 `facet=动画`）。
数据支持一级：103 包（2.1%），且与已有 10 域**几乎不重叠**（同一包很少既换模型又只换 .ani）。
二级按动作用途切（`slot` 号 + 标题）：治疗 / 受击 / 击杀 / 移动 / 嘲讽 / 其它。
**规则**：`*.ani` 计数 ≥3 且占包内文件 ≥40% → 动作与动画；`xdreanims/` 前缀直接命中。
**注意**：`models/v_models/v_painpills.ani` 这类是**武器/道具的动画**（249 包里的 146 个），
不要抢 —— 只有"占多数"时才判动作域。

---

### E26 替换率对角色失效

**实测**：角色 1,127 个里纯替换只有 42 个（3.7%），音效 232/1,195（19%），界面 56/358（16%）。
**为什么**：皮肤材质几乎总在作者自建目录（`materials/models/player/...`），只有 `.mdl/.vtx` 覆盖官方。
**建议**：属性改叫 `覆盖官方资产`（0–100%），并在 UI 上按域给不同阈值；不要叫"替换/新增"。
**规则**：`replace_ratio >= 0.99` 只对音效/界面/武器有意义；角色域一律显示百分比。

---

### E27 同一个人抢同一个 `.mdl`

**实测**：全库 `models/survivors/survivor_*.mdl` 被 1,000+ 个包覆盖（8 个人共 8 个文件）。
**为什么难**：现有冲突检测靠 CRC，只能告诉用户"两个包内容不同"，说不出"这俩都在改 Nick 的身体"。
**建议**：用覆盖的官方路径前缀聚成"域"，重叠即预警，文案照抄：
「这两个 MOD 都替换了 Nick 的身体模型，只能生效一个」。粒度表：
`models/survivors/survivor_<x>.mdl` → 人；`sound/music/zombat/*` → 事件音乐；`sound/player/<角色>/voice/*` → 语音。
**规则**：这属于属性层，不进标签；但详情页要显示"与库内 N 个 MOD 冲突"。

---

### E28 重复投稿

**实测**：同标题多包 —— `5× [skib&par] феодализм…`、`5× [metal family] глэм`、`3× …starlight`、`2× models_r18`、`2× cod:mw4 osis`。
**建议**：标题+文件数+体积 三同 → 折叠成一条「同系列 N 个版本」，列表只显示最新；
不要合并标签，用户可能想装旧版。

---

### E29 文件名乱码

**实测**：`2402086767` 的 `ע�����ΰ�װ.txt`、`3013351200` 的 `media/��˿����.bik`、
`3115433358` 的 `���������壬��ϸ�����⹤�����Ľ���.txt`、`3778589021` 的 `͸ɴ[yarns].7z`。
**为什么难**：VPK 内文件名是字节串，编码不统一（GBK 文件名被当 UTF-8 读）。
现有解包逻辑多半已经把非法字节替换掉，**不可逆**。
**建议**：检测到替换字符 `\uFFFD` 或 `\xef\xbf\xbd` → 该路径**只用于扩展名判定**，不参与关键词匹配；
标题（来自 meta.json，本身是 UTF-8）仍可用。这不是分类问题，是编码问题，
但会影响"文件名找人名"（E20）的可信度——所以要显式排除。

---

### E30 超大整合包

**实测** 8 个 >7,000 文件：`3832046025` 10,062、`2243054854` 10,048（RE2 Source，判地图·战役 ✅）、
`2964547853` 8,844、`3761590125` 8,408、`3828792302` 7,969、`3115675033` 7,345（南宁城，✅）、
`3567725078` 7,292（DE_Prodigy，✅）、`2498978864` 6,566（Yama，✅）。
**现象**：有 bsp 的都对，**没 bsp 的全落到"环境/场景道具"**（就是 E10 那一类）。
**建议**：一级只看 bsp/脚本/音效这类"决定性信号"；对 >3,000 文件的包，
二级允许挂 2 个（"场景道具 + 材质贴图"），因为这类包本来就是整套素材。

---

## 3. 与现有 28 大类的对照检查（迁移时别丢东西）

| 现有大类 | 新体系里会不会丢 | 兜底 |
|---|---|---|
| 喷漆 | **会** —— `materials/vgui/logos/*` 现在被归 HUD | 界面/喷漆（保留给喷漆工具链） |
| 模型（泛） | 会变模糊 | 环境/场景道具，或待归类 |
| 参考图/ffd | **会丢** | 剔除不判（`ffd/`、`*.png` 截图） |
| 数值调整 | 归位到武器/数值与机制 | — |
| 字幕文本 | 归位界面/字幕 | `resource/closecaption*.txt` + `left4dead2_subtitles_custom/`（嵌套根！） |

实测 `2269935628` Huế Citadel 的 `materials/vgui/vgui/logos/*` 是双前缀写错，
如果按"剥根"规则会变成 `vgui/logos/*`，仍不是喷漆的合法路径（`materials/vgui/logos/`）——
说明**剥根要剥到 `materials/` 为止，不能继续剥**。

---

## 4. 二级标签要不要为这些案例增删（结论）

**建议新增 4 个二级 / 1 个一级：**

| 新增 | 类型 | 依据 | 数量 |
|---|---|---|---|
| 动作与动画（治疗/受击/移动/嘲讽/其它） | **一级** | E25：103 包散在 8 个域 | 103 |
| 开场与菜单视频 | 界面二级 | E13：11 包 | 11 |
| 菜单与方案 | 界面二级 | E15：78 包里 2 个未识别，但语义独立 | 78 |
| 道具音效 | 音效二级 | E17：9–15 包被判角色语音 | ~15 |
| 素材包（无 bsp） | 地图二级 | E10：≥6 包，最大 1 万文件 | ≥6 |

**建议合并/改名：**

- `其它` → `待归类`，并强制带 `reason`（E01）
- `武器/数值与机制` 保留，但只在脚本占比 ≥50% 时进（E24）
- `幸存者·通用` 拆成 `幸存者·通用（可辨识）` 与 `幸存者·材质包`（E20/E22），
  前者不该出现（有人名就归人）

---

## 5. 这些案例对"最后一段判定阶梯"的修订

原 `v2 §6.2` 是 10 步。按边界案例，插 2 步、改 4 步：

```
0. 剔除：addonimage/addoninfo/readme/docx/screenshot/*.smd|qc|dmx|psd/
        source files|source flies|modelsrc|mapsrc|decompiled|_backup|toolsskybox…
1. 剥根：首段不是 ROOT 但路径含 /ROOT/ → 从 ROOT 起算（记 risk:嵌套根）
       首段在错拼表（sounds/material/model/vgui-vgui）→ 换成正确根（记 risk:无效路径）
2. 地图（强）：.bsp / materials/correction/*.raw
3. ★新 地图（弱）：.nav|.lmp|level_sounds 且最大域份额 <25% → 地图修正
4. 音效：sound 字节 ≥60%（二级按第三段覆盖表，先道具音效）
5. 界面：materials/vgui|resource/ui|materials/engine/l4d_spinner|media/*.bik
6. 特效：particles ≥2 且 ≥10%
7. ★新 动作：*.ani ≥3 且占比 ≥40%（xdreanims/ 直接命中）
8. 角色：survivors|infected 权重最高；二级 = 内部名 ∪ 文件名（唯一才取）
9. 武器/道具：家族数 ≥3 → 通用；scripts 占比 ≥50% → 数值与机制
10. 环境：props|decals|nature|skybox
11. 玩法：scripts|modes|missions|cfg
12. 兜底：标题（屏蔽 map/normal map/cubemap；不产地图·单关）→ 待归类 + reason
```

---

## 6. 可当回归用例的固定 id（12 条，覆盖 12 类错法）

| id | 标题 | 期望 | 防的是 |
|---|---|---|---|
| 2539442881 | Corxea Champuru Hunter (Sounds pack) | 音效/角色语音 + risk 无效路径 | E05 |
| 2562313298 | 碧蓝绫波语音 Ayanami for Coach | 音效/角色语音 | E03 |
| 3096020990 | Weapon Normal Map Restorations | 武器/通用（多类混合） | E09 |
| 3832046025 | Dark Carnival: 28 Years Later - Content Pack | 地图/素材包 | E10 |
| 2587559199 | Loony Park Melee Pack | 武器/近战（关联 地图） | E11 |
| 198823475 | Mirai Nikki Opening 1 Intro | 界面/开场与菜单视频 | E13 |
| 2616811065 | 加载图标19 | 界面/加载画面与菜单 | E14 |
| 3025963740 | Medkit Pokemon Healing Station Sound | 音效/道具音效 | E17 |
| 1532723088 | FO4 Deathclaws | 角色/幸存者·通用（或按文件名归人） | E19 |
| 1861707537 | Nathan Hale skin for Ellis | 角色/幸存者·埃利斯 | E20 |
| 1395791042 | All Weapons Reanimations. | 武器/通用（多类混合） | E23/E25 |
| 3827855960 | 全体治疗动作替换 | 动作与动画/治疗 | E25 |

---

## 7. 还需要你定的 6 件事（在 v2 §11 基础上新增）

1. **动作包要不要一级**：103 包（2.1%），但一旦上就变 11 个一级。若不上，
   退化方案是"角色+道具下挂动作二级"，代价是"全角色治疗动作包"无处安放（E25）。
2. **`s_panel` 判定换成 `has_mdl`**：这会改动 129 个界面包中的约 20 个，你接受吗？
3. **素材包挂地图还是环境**：E10 那 6 个包，玩家会在地图里找，但内容确实是场景素材。
4. **标题兜底是否彻底禁止产出"地图·单关"**：能修 E09 的两个错，但会让 74 个纯标题包中的
   约 10 个真地图掉进"待归类"（缺 bsp 的素材包已在 E10 兜住，风险不大）。
5. **文件名配人名是否可信**：171 个包靠它归位，但存在 `_n/_color` 后缀误剥风险。
6. **压缩包内的包（E02）**：只标注不展开，还是要接 7z 解包？（解包能救 3 个语音包，代价是新依赖）
