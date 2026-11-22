# VPK 工具与官方 vpk.exe 对照测试报告

执行时间：初测 2026-11-22 21:17–21:25，修复复测 21:33–21:43。依据 `md/vpk-parity-test-plan.md`，**仅测单文件 VPK**，未构造/解包官方 `-M` 分卷。  
初次测试阶段只做测试、未修改项目代码；2026-11-22 21:33–21:43 已按第 7 节修复并复测（见第 8 节），当前项目代码已包含修复。产物与中间报告保存在 `%TEMP%\vpk-parity\`。

## 1. 结论摘要

| 维度         | 结论                                                                                                                |
| ---------- | ----------------------------------------------------------------------------------------------------------------- |
| 字节级（修复前）   | 全部不等。本程序 CRC 固定写 0，且同目录内条目顺序未排序，整包 SHA-256 必不同。                                                                   |
| 字节级（修复后）   | **C1–C5 与 C5-negative 整包 SHA-256 全部与官方相同**，逐字段差异 0，首差偏移为 `None`。                                                  |
| 结构级（修复前）   | 头签名/版本一致；`archive_index=0x7FFF`、`preload=0`、`terminator=0xFFFF` 一致；差异集中在 **CRC、条目顺序、offset**，以及 C3 的文件名大小写/编码。    |
| 数据级（T3）    | **所有样本的共同路径逐条 SHA-256 全部相等** —— 文件本体无损；修复后数据段偏移也与官方一致。                                                            |
| 功能级（T4/T5） | C1/C2/C4/C5 双向交叉解包成功、逐文件二进制相等；C6 真实包双方解包 51 文件 / 299,637,628 字节完全一致。修复后 C3 中文名也能正确解出；官方工具自身的中文文件名限制仍在。            |
| 总判定（修复前）   | C1/C2/C4/C5 = **B 语义等价**（且交叉解包通过）；C6 = **C 功能等价（解包侧）**；C3 = **D 不等**（路径集合不同 + 官方解不开本程序包）；C5-negative = 已知限制，不计等级。 |
| 总判定（修复后）   | C1–C5 与 C5-negative = **A 字节一致**；C6 真实包解包 51 文件逐文件全等；C3 用官方工具解包仍受其自身编码限制，但本程序已能从官方包正确解出 `中文名.txt`。                |

## 2. 环境与样本

- 被测：SafeRoom 工具箱 → VPK 工具（`vpk_pack` / `vpk_extract`），通过 CDP `window.__TAURI_INTERNALS__.invoke` 调用与 UI 两条路径。
- 对照：`C:\Program Files (x86)\Steam\steamapps\common\Left 4 Dead 2\bin\vpk.exe`（206016 B）。
- 样本根目录：`%TEMP%\vpk-parity\cases\`，输出 `out\saferoom\`、`out\official\`，解包 `unpack\`，原始报告 `reports\`。
- C5 按计划拆成两份：**C5**（空文件 + 8 层嵌套，无隐藏/无扩展名）用于正常矩阵；**C5-negative**（`.hidden.txt` + 无扩展名 `noext`）单独记录负面用例，避免一个样本同时触发两种预期差异而无法分级。

| Case        | 文件数   | 总字节            | 验证点                           |
| ----------- | ----- | -------------- | ----------------------------- |
| C1          | 1     | 51             | 最小包                           |
| C2          | 6     | 7,255          | 三目录、五扩展名                      |
| C3          | 5     | 327            | 大写扩展名、空格、中文名、多点名              |
| C4          | 2     | 9,437,322      | > 8 MB 大文件                    |
| C5          | 3     | 25             | 空文件、8 层嵌套                     |
| C5-negative | 3     | 40             | 隐藏文件、无扩展名（负面）                 |
| C6          | 51 条目 | 299,639,675（包） | 游戏目录真实包 `2927231410.vpk`，只读复制 |

## 3. T1–T3 封包对比

| Case | Saferoom SHA-256  | 官方 SHA-256        | 首差偏移 | tree_size(SR/官方) | 路径集合   | 数据 SHA     |
| ---- | ----------------- | ----------------- | ---- | ---------------- | ------ | ---------- |
| C1   | `b426afca…d35259` | `5356a0a4…999836` | 25   | 34 / 34          | 相同     | 全等         |
| C2   | `4eb962e7…dff5c`  | `eb034bc4…896113` | 12   | 251 / 251        | 相同     | 全等         |
| C3   | `b187a7fa…39ada`  | `bbd1dc71…7b3f9`  | 8    | 150 / 147        | **不同** | 全等（按可匹配路径） |
| C4   | `520576e7…e4b3`   | `6e2a2bb7…5ac7`   | 12   | 62 / 62          | 相同     | 全等         |
| C5   | `20365020…8656`   | `0008fc9c…9275`   | 18   | 107 / 107        | 相同     | 全等         |

完整哈希、逐字段差异与首个差异偏移见 `reports/cmp-C{1..5}.json`；官方包目录树见 `reports/analyze-official-C{1..5}.json`。

- **结构差异**：CRC 全部不同（本程序 0，官方真实 CRC32）；条目顺序全部不同（本程序 `read_dir` 顺序，官方按 ext→dir→name 字典序），offset 随顺序变化；`archive_index`、preload、终止符均一致。
- **C3 特例**：本程序路径 `LOGO.vtf` / `mixed.txt`，官方 `logo.vtf` / `mixed.txt`；`tree_size` 差 3 字节来自中文名编码（本程序 UTF-8 9 字节，官方 GBK 6 字节）。
- **T3**：`data_diff_paths` 在所有 case 均为空 —— 即使路径写法不同，同一源文件的载荷字节完全相同。

## 4. T4–T5 解包与交叉兼容

每种包各用两个工具解包，共四种组合：`sr-from-saferoom`（本程序解本程序包）、`sr-from-official`（本程序解官方包）、`of-from-saferoom`（官方解本程序包）、`official`（官方解官方包）。

| Case    | SR←SR            | SR←官方         | 官方←SR         | 官方←官方            | 逐文件 SHA           |
| ------- | ---------------- | ------------- | ------------- | ---------------- | ----------------- |
| C1      | 1 / 51 B         | 1 / 51 B      | 1 / 51 B      | 1 / 51 B         | 全等                |
| C2      | 6 / 7,255        | 6 / 7,255     | 6 / 7,255     | 6 / 7,255        | 全等                |
| C3      | 5 / 327          | 5 / 327       | **0 / 0**     | **4 / 305**      | 内容全等，路径有差异        |
| C4      | 2 / 9,437,322    | 2 / 9,437,322 | 2 / 9,437,322 | 2 / 9,437,322    | 全等                |
| C5      | 3 / 25           | 3 / 25        | 3 / 25        | 3 / 25           | 全等                |
| C6（真实包） | 51 / 299,637,628 | —             | —             | 51 / 299,637,628 | **全等，路径集合/目录也全等** |

C5-negative：本程序封包按预期拒绝（`包内文件必须有扩展名：noext`）；官方封包成功（2 条目，`noext. ` 以空格作扩展名），本程序能正常解开该包（2 文件 / 21 B）。

## 5. T6 UI 链路

| 步骤                              | 结果                                                                              |
| ------------------------------- | ------------------------------------------------------------------------------- |
| 调试 URL `?tab=vpk&vpk=…` 打开 C2 包 | 页签落到 VPK；事实栏显示 `C2.vpk / v1 / 6 个文件 · 7.1 KB`                                   |
| 「全部展开」                          | 结构树出现 6 个文件行（normal.vtf / logo.vmt / logo.vtf / body.mdl / body.txt / game.txt） |
| 点击 `game.txt`                   | 预览区显示路径 `scripts/game.txt` 与「键值文件解析结果 / scripts / 原始内容」                         |
| 填源目录 + 输出路径 → 点「开始封包」           | toast：`已封包 6 个文件 → …/out/saferoom/C2-ui.vpk`；产物 7,518 B，与 CDP 直调一致              |
| 点击「解包」                          | 触发系统原生目录选择器；自动化环境无法完成目录选择，未产生 UI 解包结果（见问题 10）                                   |

## 6. 遇到的问题（按要求记录）

1. **CDP 表达式**：`Runtime.evaluate` 不接受顶层 `await`，必须写成 `(async () => await …)()`。
2. **invoke 入口**：页面全局没有 `invoke`，只有 `window.__TAURI_INTERNALS__.invoke`；且它在模块加载时被捕获引用，**页面加载后替换无效**（尝试注入 hook 让 dialog 返回固定目录，未生效）。
3. **官方解包语法**：`vpk x <包>` 不带文件名不会解出任何文件；必须先 `vpk l <包>` 列条目，再 `vpk x <包> <name...>`。
4. **官方不建子目录**：带路径的条目不预先建目录会报 `FS: Tried to Write NULL file handle!` 并写出 0 文件；测试脚本先按条目名 `mkdir` 父目录后正常。
5. **官方不支持中文文件名解包**：`vpk x` 传中文名无法匹配，官方解官方 C3 包只得到 4/5 文件（缺 `中文名.txt`）。
6. **中文文件名编码不一致**：官方包把中文名以 **GBK** 字节写入（实测偏移 49 处为 `d6d0cec4c3fb`）；本程序 `read_cstr` 用 `String::from_utf8_lossy` 按 UTF-8 解码，解出的文件名变成 6 个替换字符（`??????.txt`）。这是 C3 判 D 的主因之一。
7. **文件名大小写策略相反**：官方把**主干与扩展名都转小写**（`LOGO.VTF` → `logo.vtf`），测试计划第 3 项「官方保留原始写法」的预期与实测不符；本程序只把扩展名转小写（`LOGO.VTF` → `LOGO.vtf`）。
8. **官方解不开本程序含大写文件名的包**：`vpk l` 列出的是小写化名字，用小写名去 `vpk x` 匹配本程序包里的大写条目，结果 5 个条目全部解出失败（0 文件）。
9. **无扩展名/隐藏文件**：本程序拒绝无扩展名文件（已知限制）；官方允许并写为 `noext. `（ext 为单个空格）。计划预期「官方可能包含隐藏文件」不成立——**双方都跳过** `.hidden.txt`。
10. **UI 解包无法自动化**：`extractVpk()` 先 `pickDirectory()` 打开原生对话框，CDP 无法操作；页面加载前注入 invoke hook 也因引用被捕获而失效。测试中该对话框可能仍处于挂起状态，需手动关闭。后端 `vpk_extract` 已通过 CDP 直调对 C1–C6 全量验证。
11. **测试脚本编码**：解析官方包路径时需按 UTF-8 → GBK → latin-1 顺序 fallback，否则中文路径无法写入 JSON 报告。

## 7. 可修复项（已在第 8 节实施）

以下 1–5 项已在后续迭代中修复；第 6 项实测无影响，未改动。按对「整包字节对齐 / 功能互通」的收益排序：

1. **CRC 写真实 CRC32**（当前固定 0）—— 每条 4 字节差异，是 C1 首个差异偏移 25 的直接来源。
2. **封包条目按 ext → dir → name 字典序排序** —— 消除 C2/C4/C5 从偏移 12 开始的整段目录树与数据区顺序差异。
3. **文件名主干也转小写** —— 与官方 `vpk` 工具一致，可解决 C3 的路径集合差异与问题 8。
4. **中文文件名按 GBK 编码写入/解码** —— 与官方工具互通；或至少解码时做 UTF-8/GBK 双探测，避免 `??????.txt`。
5. **支持无扩展名文件**（用空格 ext，与官方一致）—— 解除 C5-negative 的已知限制。
6. 根目录 token 单空格 vs 空串：双方实测互不干扰，优先级低。

1–5 全部对齐后，C1/C2/C4/C5 已从 B 升到 A（整包 SHA 相同）；C3 的中文编码问题也已解决，仅剩官方 `vpk x` 自身无法处理中文名。

## 8. 修复与复测（2026-11-22 21:33–21:43）

### 8.1 实测到的官方规则

之前报告里「官方按 ext→dir→name 字典序」的推断并不准确。用可控样本（`%TEMP%\vpk-probe\`）复测后确认：

1. 目录按文件系统枚举顺序递归扫描（本机 NTFS 表现为名称升序）；
2. 扩展名 / 目录 / 文件名分组按**首次遇到**建立，写出目录树时三层都**倒序**；
3. **数据段仍按扫描顺序**追加，不跟随目录树的倒序；
4. 每条写标准 CRC32（IEEE 802.3，空文件为 0）；
5. 扩展名、目录、文件名主干都按系统 ANSI 代码页（中文 Windows 即 GBK）编码后逐字节小写；
6. 无扩展名或结尾的点写成单个空格扩展名；隐藏文件（`.` 开头）双方都跳过。

### 8.2 改动点

- `src-tauri/src/l4d2/vpk_write.rs`：分组改为保序 Vec 并倒序写树；数据段单独按扫描顺序写；真实 CRC32；ANSI 编码 + 逐字节小写；支持无扩展名。
- `src-tauri/src/l4d2/vpk.rs`：提供共用的 CRC32 / CP_ACP 编解码；解析时先 UTF-8、失败再按 CP_ACP 解码；空格扩展名不再拼成 `. `。
- `src-tauri/Cargo.toml`：为 `windows` 依赖启用 `Win32_Globalization`。
- 新增 3 个单元测试（倒序分组 + 数据段顺序、无扩展名、中文 GBK 编解码）。

### 8.3 复测结果

| Case        | 修复前首差 | 修复后整包 SHA-256                                                      | 结论     |
| ----------- | ----: | ------------------------------------------------------------------ | ------ |
| C1          |    25 | `5356a0a4936f0fa1bb86638f60c432d386ff46915e52bb88e535677c6e999836` | A 字节一致 |
| C2          |    12 | `eb034bc4558b968ae054c174803596d04e3041a7b61248a641cc9952e1896113` | A 字节一致 |
| C3          |     8 | `bbd1dc715bfc68e1aa7980046bc085e91468f1c6f4d070a6d8959722d7f7b3f9` | A 字节一致 |
| C4          |    12 | `6e2a2bb76f8a954b489d9ed05da853340a2ed03a5b958664d6846e28e0a75ac7` | A 字节一致 |
| C5          |    18 | `0008fc9c76a35bcf43b0235f1c5637e240405196de8436c160ec27839a999275` | A 字节一致 |
| C5-negative |     — | `7175c1873479ad591e6c8c87c1a9f2d4408b5e2e352986d2d97650005e5412b3` | A 字节一致 |

逐字段报告：`reports/cmp-final-C*.json`（6 个样本的 `first_byte_diff` 均为 `null`，`tree_field_diff_count=0`，`data_diff_paths=[]`）。

解包侧：

- 本程序解官方 C3 包：`a.b.c.txt` / `file with space.txt` / `logo.vtf` / `mixed.txt` / `中文名.txt`，5/5 文件、327 字节，中文名不再乱码。
- 官方工具解本程序修复版产物：C1/C2/C4/C5 逐文件全等；C3 仍只解出 4/5（缺中文名），这是官方 `vpk x` 自身限制；C5-negative 无扩展名文件正常解出。
- C6 真实包重新解包：51 文件 / 299,637,628 字节，与官方解包结果路径集合、目录、逐文件 SHA-256 全等。
- UI 链路重新封包 C2：toast 正常，产物 SHA-256 与官方包相同。

验证：`npx vue-tsc --noEmit` exit=0，`cargo check` exit=0，`cargo test l4d2::vpk` 12/12 通过。全量 `cargo test` 仍有一项与本次无关的既有失败 `l4d2::addons::tests::scan_cache_notices_new_cover_file`（封面缓存 mtime 判定），未改动该模块。

## 9. 产物索引

```
%TEMP%\vpk-parity\
  cases\C1..C6, C5-negative\        原始样本（C6 为只读复制）
  out\saferoom\*.vpk                修复前本程序封包产物（含 UI 封的 C2-ui.vpk）
  out\saferoom-fixed\*.vpk          修复后本程序封包产物（与官方 SHA 全等）
  out\official\*.vpk                官方封包产物
  unpack\<case>\sr-from-*           修复前本程序解包结果
  unpack\<case>\fixed-from-official 修复后本程序解官方包结果
  unpack\<case>\of-from-fixed       官方解修复版产物结果
  unpack\C6\sr-from-real / of-from-real / fixed-from-real
  reports\cmp-C*.json               修复前逐字段比对、首差偏移、双方 SHA
  reports\cmp-final-C*.json         修复后逐字段比对（差异均为 0）
  reports\analyze-official-C*.json  官方包目录树逐条字段
  reports\treecmp-*.json            解包目录逐文件哈希对比
  reports\saferoom-pack-*.log       CDP 封包返回
  reports\sr-extract-*.log          CDP 解包返回
```

测试辅助脚本（非项目代码）：`%TEMP%\saferoom-commit\{make-samples.py,parity.py,official_unpack.py,ui-*.mjs}`。  
T7（真机加载）未执行：需改动游戏 `addons\`，且计划要求先退出游戏并备份 `addonlist.txt`；本次按「只测试、不碰游戏目录」跳过。

## 10. 补充覆盖与剩余缺口（2026-11-22 22:00–22:10）

按「原计划没写、但代码里确实存在的分支」又补了一轮。补测时只改临时样本/报告；随后按发现的 17 层差异修复了本程序的写死深度上限，见 10.4。产物在 `%TEMP%\vpk-extra\`（封包边界）与 `%TEMP%\vpk-crafted\`（构造包）。

### 10.1 补测：封包边界（与官方对照）

| 样本 | 覆盖点 | 本程序 | 官方 | 结论 |
| ---- | ---- | ---- | ---- | ---- |
| S1 | 大写目录 `Textures/`、中文目录 `中文目录/`、嵌套大写目录、结尾点文件名 `trailing.`、多点名、空目录 | 5 文件 / 251 B | 5 文件 | **整包 SHA-256 相同**；空目录双方都忽略 |
| D16 | 16 层目录 | 1 文件 / 114 B | 1 文件 | **整包 SHA-256 相同** |
| D17 | 17 层目录 | 修复前拒绝：`目录层级过深，已停止扫描`；修复后正常，1 文件 / 118 B | 正常封包，1 文件 | 修复后**整包 SHA-256 相同**；差异根因是本程序曾写死 `depth > 16` |
| S3 | 输出文件落在源目录内，连续封两次 | 两次都 1 文件 / 57 B，产物相同 | 未对照（官方固定输出到父目录） | 自排除生效，输出文件不会把自己打进去 |

### 10.2 补测：解析 / 解包分支（构造包，不对照官方）

| 构造包 | 覆盖点 | 结果 |
| ---- | ---- | ---- |
| `v1.vpk` | v1 头基线 | 正常解析、解出 `plain.txt = hello v1` |
| `v2.vpk` | v2 头（28 字节，多 16 字节扩展头） | `version=2`，正常解出 `plain.txt = hello v2` |
| `preload.vpk` | 条目 preload 段 | 解出 `PREDATA`（preload `PRE` + 数据段 `DATA`），拼接顺序正确 |
| `multi_dir.vpk` + `multi_000.vpk` | 分卷读取路径 `pak_path()` | 解出 `scripts/part.txt = SPLITDATA`；确认本程序按目录项里的 index 找 `<stem>_000.vpk` |
| `bad_terminator.vpk` | 条目终止符损坏 | 拒绝：`VPK 条目终止符无效` |
| `bad_treesize.vpk` | 目录树大小异常 | 拒绝，但提示是泛化的 `failed to fill whole buffer`，不是清晰的「树大小异常」 |
| `truncated.vpk` | 数据段截断 | 拒绝读取（读数据段时报错） |
| `traversal.vpk` | 包内路径 `../evil/bad.txt` | 拒绝：`包内路径不安全，已拒绝解包` |

### 10.3 仍未覆盖 / 无法覆盖

1. **T7 真机加载**：按约定不碰游戏 `addons\`，未做。
2. **官方分卷封包**：本机 `vpk.exe` 不支持 `-M`（打印 usage 后退出），无法生成官方 `_dir.vpk + NNN.vpk` 做对照；10.2 的分卷只验证了本程序自己的读取路径，且文件名按本程序规则命名，**不代表与官方分卷编号兼容**。
3. **UI 解包完整链路**：原生目录选择器无法在自动化环境完成；后端 `vpk_extract` 已覆盖，前端按钮只验证到唤起对话框。
4. **深度 >16 的兼容性**：10.1 的差异已修，见 10.4；不再由本程序额外设限。
5. **极端体积**：>1 GB 条目的解包和 >8 MB 条目的预览已用构造包测过（见 10.5）；**打包** >1 GB 条目仍未测，因为 `pack_dir` 会整文件读进内存。
6. **符号链接 / 硬链接**：封包侧已改为检测到就报错（见 10.5）；硬链接已实测，符号链接/目录联接因当前环境无创建权限，只做了代码路径与单元测试（测试会自动跳过）。
7. **大小写冲突条目**：已构造并实测（见 10.5）；本程序与官方都报 2 个文件，但最终保留的内容不同。
8. **CRC 校验 UI**：`verify_crc` 由 MOD 校验链路调用并有单元测试，VPK 工具本身没有独立校验按钮，未做 UI 级验证。

### 10.4 修复：去掉写死的目录深度上限（2026-11-22 22:18–22:22）

`src-tauri/src/l4d2/vpk_write.rs` 的 `collect_files` 原来写死 `depth > 16` 即报错，官方 `vpk.exe` 并没有这种层级限制，实测只受 Windows `MAX_PATH`（完整路径含 NUL ≤ 260 字符）约束。已删除该阈值及递归计数参数，并补了 17 层回归测试 `packs_deep_directories_like_official`。

实测（重新编译后通过 CDP 调 `vpk_pack`，与同一台机器官方 `vpk.exe` 对照）：

| 样本 | 完整路径长度 | 本程序 | 官方 | 结论 |
| ---- | ---- | ---- | ---- | ---- |
| D16 | 约 120 字符 | 114 B | 114 B | 整包 SHA-256 相同 |
| D17 | 约 123 字符 | 118 B | 118 B | 修复后整包 SHA-256 相同（修复前直接拒绝） |
| T122 | 259 字符 | 282 B | 282 B | 整包 SHA-256 相同 |
| T123 | 261 字符 | 284 B，含 1 个条目 | 13 B 空包（未纳入任何文件） | 本程序不再自设深度限制，能封官方因 `MAX_PATH` 漏掉的文件；这是官方工具的边界缺陷，非本程序产物差异 |

验证：`cargo check` 通过，`cargo test l4d2::vpk` 当时 13/13 通过（含新增深度回归；后续又加链接测试，现为 15/15，见 10.5），应用已按流程重新编译启动。

### 10.5 大条目、大小写冲突与链接检测（2026-11-22 22:33–22:45）

#### 10.5.1 >1GB 与 >8MB 条目

用构造 VPK 测，不实际占 1GB 磁盘：

| 样本 | 声称大小 | 操作 | 结果 |
| ---- | ----: | ---- | ---- |
| `over_1gb.vpk` | 1,073,741,825 B（1GB+1） | `vpk_extract` | 报错 `条目 big/huge.bin 过大（1073741825 字节），已跳过`；输出目录 **0 个文件** |
| `over_1gb.vpk` | 同上 | `vpk_entry_read` | 报错 `条目 big/huge.bin 过大（1073741825 字节），跳过读取` |
| `over_8mb_png.vpk` | 8,388,609 B（8MB+1） | `vpk_entry_read` | 报错 `条目 materials/big.png 过大（8388609 字节），跳过读取`，**没有出现“超过预览上限”提示** |

结论：解包硬上限确实生效，但提示文案“已跳过”与实际行为不符——`extract` 用 `?` 把错误直接返回，整个解包任务中止，已写文件不回滚（本样本在读取前就失败，所以是 0 文件）。另外 `read_entry_view` 先走 8MB 上限的 `read_entry`，导致 `IMAGE_PREVIEW_MAX` 的“超预览上限”分支在正常条目上基本不可达。

#### 10.5.2 大小写冲突条目

构造 `case_conflict.vpk`，同一目录下同时有 `scripts/dup.txt`（内容 `LOWER`）和 `scripts/DUP.txt`（内容 `UPPER`）：

| 工具 | 返回值 | 实际落盘 |
| ---- | ---- | ---- |
| 本程序 `vpk_extract` | `files=2, bytes=10` | 只剩 `scripts/dup.txt`，内容 **UPPER**（后写覆盖先写） |
| 官方 `vpk x` | rc=0，逐条打印 extracting | 只剩 `scripts/dup.txt`，内容 **LOWER** |

两边都按 2 个文件计数，但保留的内容不同；都没有冲突警告。

#### 10.5.3 封包时拒绝符号链接 / 硬链接

实现（`src-tauri/src/l4d2/vpk_write.rs`）：

- `collect_files` 改用 `symlink_metadata`，不再用会跟随链接的 `is_dir()/is_file()`；Windows 下检查 `FILE_ATTRIBUTE_REPARSE_POINT (0x400)`，符号链接、目录联接（junction）和其它重解析点一律拒绝。
- 普通文件用 `GetFileInformationByHandle` 读 `nNumberOfLinks`，大于 1 即判定硬链接并拒绝。
- 错误提示使用相对路径，例如 `待打包目录里不能有硬链接（文件有多个名字）：normal\a.txt`；命中时不会生成输出 VPK。
- `Cargo.toml` 增加 `Win32_Storage_FileSystem` 特性。

实测：

| 场景 | 结果 |
| ---- | ---- |
| 正常目录封包 | 成功，1 文件 / 52 B，整包 SHA-256 与官方相同 |
| 含硬链接的目录 | 拒绝，提示相对路径，无输出文件 |
| 17 层目录回归 | 成功，整包 SHA-256 仍与官方相同 |
| 符号链接 / junction | 当前环境无创建权限（`Win32Error 1314`），运行时未覆盖；单元测试里创建失败会自动跳过 |

验证：`cargo test l4d2::vpk` 15/15 通过（新增 `rejects_hardlinked_files`、`rejects_symlinked_files`），应用重新编译启动后 CDP 复测通过。以上改动未提交。

### 11. 修复：流式解包、重名拒绝、冲突上报（2026-11-22 22:52–23:10）

针对 10.5.1 / 10.5.2 暴露的三类问题做了代码改动。

#### 11.1 改动点

| 文件 | 改动 |
| ---- | ---- |
| `l4d2/vpk.rs` | 新增 `copy_entry_to(entry, &mut dyn Write)`：preload + `io::copy` 流式写，**不设体积上限**（`u32` 本身封顶 4 GiB−1），全程 256 KB 缓冲 |
| `l4d2/vpk.rs` | `read_entry` / `read_entry_unbounded` 文案去掉“跳过”（拿到的是 `Err`，任务就是停了），改为“超过 N MB 的一次性读取上限” |
| `l4d2/vpk_write.rs` | `extract` 先 `verify_layout()`：越界/截断包在**建输出目录之前**报错，不再写一半 |
| `l4d2/vpk_write.rs` | `extract` 改为流式落盘；目录树里只差大小写的条目按折叠键去重（先出现的那条落盘），其余记入 `conflicts`，`files` 只数真正写出的文件 |
| `l4d2/vpk_write.rs` | `build_vpk` 用「编码后小写」的三段名做键查重，命中直接报错并点名两个源文件 |
| `l4d2/vpk_write.rs` | `read_entry_view` 超过 8 MB 不再报错，返回 `oversize_view`（按扩展名给 kind + 一句“超过预览上限”）；删掉永远走不到的 `IMAGE_PREVIEW_MAX` / `AUDIO_PREVIEW_MAX` 分支 |
| `commands.rs` / `api.ts` / `mock.ts` / `ToolboxView.vue` | `ExtractResult` 增加 `conflicts: string[]`，解包后若有冲突额外弹一条错误提示 |

#### 11.2 实测（真实的 1 GiB + 1 数据段）

样本 `huge_entry.vpk`：一个条目 `big/huge.bin`，长度 1,073,741,825，数据段 1 GiB 全零（NTFS 稀疏扩展，逻辑大小真实）。目录树 CRC32 = `0x193838c3`。

| 操作 | 结果 |
| ---- | ---- |
| `vpk_extract` → `out-huge` | 成功：`files=1, bytes=1073741825, conflicts=[]`，耗时 **2724 ms** |
| 解包进程内存峰值 | **51 MB**（旧实现要 `Vec::with_capacity(1 GiB)`，必然 ~1 GB） |
| 落盘文件 | `out-huge/big/huge.bin` 大小 1,073,741,825，CRC32 **`0x193838c3`** 与目录树一致 |
| `vpk_entry_read` 该条目 | 不再报错：`kind=binary, bytes=1073741825`，note=`文件 1024.0 MB，超过 8 MB 预览上限（解包之后可以看原文件）`，无 media |
| `truncated.vpk`（声明 1 GiB、实际 16 B 数据段） | 报错 `VPK 内容不完整：条目 big/huge.bin 需要读到第 1073741825 字节，文件只有 16 字节的数据段`；**输出目录未被创建** |
| `case_conflict.vpk`（dup=LOWER / DUP=UPPER） | `files=1, bytes=5`，`conflicts=["scripts/dup.txt ／ scripts/DUP.txt"]`，落盘 `dup.txt` 内容 `LOWER`（先出现的胜，不再被静默覆盖） |
| `vpk_pack` 打包含 `😀.txt` + `😁.txt` 的目录 | 拒绝：`有两个文件在 VPK 里会重名：😀.txt 与 😁.txt。文件名只差大小写，或者编码成系统 ANSI 之后变成了同一串，改个名再打包` |

说明：`😀` / `😁` 在 CP_ACP（GBK）里都编成 `?`，是比大小写更隐蔽的一种撞名，查重键用编码后的字节，正好一并覆盖。

#### 11.3 验证

`cargo check --all-targets` 通过；`cargo test l4d2::vpk` **18/18** 通过（新增 `rejects_paths_that_only_differ_in_case`、`extract_merges_case_conflicts_and_reports_them`、`refuses_truncated_archive_before_writing_anything`，并重写 `flags_oversized_media_instead_of_inlining_it` 走真实 8 MB+1 条目）；`vue-tsc --noEmit` 通过；`tauri build --debug --no-bundle` 后 CDP 实测如上。以上改动未提交。

### 12. 结构树显示每个文件的 CRC（2026-11-22 23:10–23:30）

VPK 目录树里每条文件元数据是 18 字节：`crc32(4) + preload(2) + archive_index(2) + offset(4) + length(4) + 0xFFFF(2)`。
所以**每个条目都带 CRC32 字段**，但它有两点要注意：

- 官方 `vpk.exe` 会写真实值；第三方打包器、部分工坊包会留 `0`，这种条目没法做内容校验（`verify_crc` 会跳过）。
- CRC 只覆盖 `length` 那段数据，**不含 preload 段**，所以「目录树 CRC」≠「整份文件字节的 CRC」。

实现：

| 位置 | 改动 |
| ---- | ---- |
| `l4d2/vpk_write.rs` | `TreeNode` / `VpkEntryView` 增加 `crc`，`summary()` 把 `entry.crc` 带到文件节点（目录恒 0） |
| `src/utils.ts` | 新增 `formatCrc()`：8 位大写十六进制，`0` 显示成 `—`，避免有人拿 `00000000` 去对 |
| `ToolboxView.vue` | 结构树右侧改成两列定宽（`62px + 56px`，各自右对齐）：文件行 `CRC32 | 大小`，目录行 `N 项 | 大小`；`.tree-name` 加 `min-width:0` + `flex:1 1 auto`，窄面板下长文件名省略号截断而不是顶出横向滚动条 |
| `VpkFileDrawer.vue` | 预览头部加 `CRC xxxxxxxx` 徽标（`0` 时不显示） |

实测（`2927234358.vpk`，110 文件 / 257 MB）：110 条文件全部有 CRC，0 条为 `0`；`scripts/vscripts/bridge_stun.nut` 行显示 `5E640B43`，预览徽标同为 `5E640B43`；展开后 116 行（含 6 个目录）无横向溢出，目录 `N 项` 与文件 CRC 右边缘、两列大小右边缘实测均为同一 `x`（`1353.9` / `1438.9`）。

验证：`vue-tsc` 通过、`cargo test l4d2::vpk` 18/18（`builds_tree_summary` 增加 CRC 断言）、应用重编启动后 CDP 实测、`verify.mjs` 四页巡检 exit 0。以上改动未提交。



### 13. 路径超 MAX_PATH 改为报错（2026-11-23 00:00–00:05）

此前本程序能封 261 字符路径的包，官方 `vpk.exe` 会静默漏掉文件、产出 13 B 空包（见 10.1 的 T123）。
按「与官方一致、且不产出看起来成功实则缺文件的包」的要求，封包前显式检查：

- `collect_files` 对每个待打包文件量**完整路径**长度，`>= 260` 直接报错，文案带上相对路径并提示「把目录挪浅一点或缩短文件名」；
- 长度按 Windows 眼里的字符数算：`canonicalize()` 会加 `\\?\`（UNC 是 `\\?\UNC\`）前缀，测量时减掉，否则阈值比官方严 4 个字符；
- 259 字符仍然放行（官方实测的上限），260 起拒绝。

实测（同一台机器，`vpk_pack` 直调）：

| 样本 | 完整路径 | 结果 |
| ---- | ---- | ---- |
| `maxpath-ok` | 259 字符 | 打包成功，1 文件 / 235 B |
| `maxpath-too` | 260 字符 | 报错：`路径太长，超过 Windows 的 259 个字符上限（含完整路径）：aaaa….txt` + 处理建议 |

单测 `counts_path_length_without_verbatim_prefix` 覆盖前缀剥离与 259/260 边界。

### 14. 打包 > 1 GiB 单文件（2026-11-23 00:00–00:07）

样本：`big1g\huge.bin` = 1,073,741,825 字节（1 GiB + 1，首尾各写 4 字节标记，中间为 0）。

| 项 | 本程序 `vpk_pack` | 官方 `vpk.exe big1g` |
| ---- | ---- | ---- |
| 结果 | 成功 | **失败**：rc=3，无任何输出、不产出 `.vpk` |
| 耗时 | 11.1 s | — |
| 产物 | 1,073,741,869 B（比数据段多 44 B 结构开销） | 无 |
| 目录树 CRC | `f7aa9ebf` | — |
| 源文件 CRC（Python `zlib.crc32`） | `f7aa9ebf` | — |

- 官方侧失败原因：`vpk.exe` 是 32 位进程（L4D2 2009 年的工具），装不下 1 GiB 级缓冲；退出码 3、零输出，属于静默失败。
- 交叉兼容：官方 `vpk.exe l dump.vpk` 能正常列出 `huge.bin`（rc=0），说明本程序产出的大包格式合法。
- **内存代价**：打包期间 `PeakWorkingSet64` 实测 **3119 MB**（约 3× 文件体积）——`collect_files` 之后 `std::fs::read` 整份读入、`build_vpk` 再复制一份输出、CRC 再扫一遍。解包侧早已流式（1 GiB 峰值 51 MB），打包侧还没改；真要封 >1 GiB 的包，建议后续改成「边读边算 CRC + 直接写盘」。

验证：`cargo test l4d2::vpk` 20/20、`vue-tsc` 通过、应用重编启动后 CDP 实测，产物已删除（样本可用 `%TEMP%\saferoom-commit\make-maxpath-big.py` 复现）。

### 15. 键值文件按原文结构转 JSON（2026-11-23 00:08–00:20）

问题：`scripts/soundscapes_*.txt` 这类文件的「解析结果」是一长串重复的 `dsp` / `playlooping.volume` / `playlooping.wave`，
看不出哪个值属于哪个块——`flatten_kv` 把嵌套块拍平成 `组.键`，同名块（`playlooping` 成对出现）直接被并到一串里。

改法（后端出结构、前端只负责显示）：

| 位置 | 改动 |
| ---- | ---- |
| `l4d2/vpk_write.rs` | 新增 `kv_is_lossy()`：同层重名键、或块内再套块 → 扁平化会丢信息；新增 `kv_json()`：按原文结构输出 JSON，键序按首次出现，重名键合并成**数组** |
| `VpkEntryView` | 新增 `json: Option<String>`；`kv` 只在**不丢信息**时返回（addoninfo 这种一层分组），此时 `kind` 仍为 `kv` |
| `VpkFileDrawer.vue` | 有 `kv` → 表格（原样）；只有 `json` → 「解析结果」直接显示 JSON 代码块；「复制 JSON」条件改成 `entry.json`；删掉前端自己按点号还原嵌套的 `jsonText` 逻辑 |

实测 `2927234358.vpk` → `scripts/soundscapes_l4d_sh05_hospital.txt`（13.8 KB，CRC `F03108BB`）：

```json
{
  "fallingapart": {
    "dsp": "1",
    "playlooping": [
      { "volume": "1.0", "wave": "sh1/cliff2.wav", "pitch": "100", "attenuation": "ATTN_NONE" },
      { "volume": "1.0", "wave": "sh1/buildup0.wav", "pitch": "100", "attenuation": "ATTN_NONE" }
    ]
  },
  "suspense0": { "dsp": "1", "playlooping": { … } }
}
```

（`fallingapart` 下两个 `playlooping` 块 → 数组；`suspense0` 只有一个 → 对象。）

单测：`nested_kv_goes_to_json_and_keeps_repeated_blocks`（重名块判 lossy、JSON 里成数组、键序保留）、`flat_kv_keeps_the_table_view`（addoninfo 仍走表格）。
