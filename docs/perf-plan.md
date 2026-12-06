# SafeRoom 性能检测计划书

> 版本 v1.0 · 2026-12-05 · 适用 0.1.0（Windows 10/11 x64 + WebView2）
>
> 目标：给出当前主程序在**真实使用形态**下的性能基线，定位可感知的卡顿点，
> 并把基线固化成可重复执行的检测流程，供后续版本回归。

---

## 1. 目的

1. 量化「打开就要等多久」「点一下要等多久」，避免靠感觉判断。
2. 找出随 MOD 数量增长的**非线性退化点**（重点是扫描、列表渲染、内存）。
3. 建立基线数值，使后续每次改动都能回答「这次是快了还是慢了，快慢多少」。
4. 为 CI 提供可自动断言的少数几个关键指标（不追求全覆盖，只卡红线）。

---

## 2. 范围

### 2.1 在范围内

| 类别 | 覆盖内容 |
|---|---|
| 启动 | 进程冷启动 → 首帧 → 可交互；退出耗时 |
| IPC | 全部 184 条命令的单次耗时分布；按库规模分组 |
| 库扫描 | 冷扫 / 热扫（`ScanCache` 命中）、空库 / 大库 |
| 重活 | 清单推送（`list_apply_push`）、批量校验、喷漆打包、VPK 解析 |
| 网络 | 工坊搜索 / 详情解析 / 下载吞吐 / 批量更新检查 |
| 渲染 | 大列表首屏、滚动帧率、搜索输入响应、视图切换、长任务 |
| 资源 | 工作集 / 私有字节 / 句柄 / CPU / 磁盘读 |

### 2.2 不在范围内

- 游戏内表现（加载时长、FPS）——由游戏本身决定，非本程序可控。
- 安装包体积、二进制大小（属于构建指标，另有 release 流程）。
- `server-api/worker-query.js` 的服务端处理耗时——只测客户端侧 TTFB。
- macOS / Linux（当前仅 Windows 有 `window_chrome`、`single_instance` 等平台代码）。

---

## 3. 被测对象与场景矩阵

### 3.1 唯一被测形态

**release 构建**，不是 debug。理由：debug 关掉了优化，`spray` 的 VTF 压缩、`vpk` 解析
这类 CPU 密集路径会慢一个量级，测出来的数对用户毫无参考价值。debug 只用于「逻辑正确性」，
不进入本计划的任何数值。

启动方式（与 `run-app.mjs` 的区别：那是 debug 构建，性能测试不用它）：

```powershell
npm run build
npx tauri build --release --no-bundle
$env:WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS = "--remote-debugging-port=9223"
.\src-tauri\target\release\SafeRoom.exe
```

CDP 端口留给 `scripts/cdp-eval.mjs` / `scripts/verify.mjs` 取值用。

### 3.2 数据集

统一用**自建库**（写 `.saferoom/state.json`），不动真实游戏的 `addonlist.txt`——
性能测试会反复开关、重排几千个条目，绝不能碰玩家存档。

| 档位 | MOD 数 | 单包体积 | 说明 |
|---|---|---|---|
| S0 | 0 | — | 空库，测底噪 |
| S1 | 200 | 均值 300 KB | 普通玩家规模 |
| S2 | 1000 | 均值 300 KB | 重度玩家 |
| S3 | 3000 | 均值 300 KB | 压力档，验证非线性 |

磁盘需求：S3 约 1 GB，四档合计预留 **4 GB**。

自建库档位里把 `settings.game_dir` 指向 fake-game 生成的假游戏目录（`<out>/left4dead2`），
这样 `list_apply_push` 的「推送到游戏 addons」分支（B9b）也能测，且仍然不碰真实游戏。

**待补工具**：`scripts/fake-game.mjs` 目前固定造 6 个包（5 个普通名 + 1 个工坊 ID 名），
不足以做规模测试，需加参数：

```
node scripts/fake-game.mjs <out> --mods=1000 --avg-size=300k [--with-cover=0.8] [--valid=0.95]
```

- `--with-cover` 控制带 `addonimage.png` 的比例（影响封面解码路径）。
- `--valid` 控制「目录树合法」的比例，剩下的是损坏包（影响警告分支与负缓存）。
- 生成耗时记为一次性成本，不进指标。

### 3.3 缓存状态

| 状态 | 构造方式 |
|---|---|
| 冷 | 删除库内 `.saferoom/scan-cache.json`（`addons::ScanCache` 的落盘文件）与配置目录的封面缓存 |
| 热 | 先跑一次 `mods_scan` 让其落盘，再重启应用后测 |

冷/热必须分开报，混在一起没有意义（项目注释里写明「二次扫描从几秒掉到几百毫秒」）。

### 3.4 网络形态

| 形态 | 用途 |
|---|---|
| 直连（无代理） | 基线 |
| 显式 HTTP 代理 | 验证代理路径的额外开销 |
| 限速 1 Mbps（可选） | 验证分块队列策略在慢链路上的表现 |

注意：`download_via_proxy=false` 时现在会**显式关掉 ureq 的环境变量代理**（本版本修复），
所以「直连」档测出来的数才是真直连。测试机若装了 Clash 且写了 `HTTP_PROXY`，
必须在报告里记录该环境变量，否则数据不可比。

---

## 4. 指标字典

采集口径统一约定：

- 每个指标**至少 10 次**有效采样（重活类 5 次），报 **P50 / P95 / 最大值**。
- 首轮永远丢弃（JIT、页缓存、WebView2 首次初始化）。
- 单位：毫秒（ms）、兆字节（MB）、百分比（%）、帧（fps）。
- 阈值标 `[初版]` 的是经验值，**Phase 1 采完基线后须重新校准并冻结**，
  之后才允许写进断言。

### 4.1 A — 启动与退出

| 编号 | 指标 | 口径 | 采集方式 | 目标 P50 / P95 | 红线 |
|---|---|---|---|---|---|
| A1 | 进程冷启 → 首帧 | `Process.StartTime` → 首次 paint | PowerShell 取 `StartTime`；页面内 `performance.getEntriesByType('paint')` 取 `first-paint` / `first-contentful-paint` | 700 / 1200 | 2500 |
| A2 | 进程冷启 → 可交互 | 同上 + 主列表数据到位 | `(performance.timeOrigin − StartTime) + t_ready`，`t_ready` 取列表首个 `mods_scan` resolve 时刻 | 1100 / 1800 | 3500 |
| A3 | 热启动（缓存齐） | 同上，第二次启动 | 同 A2 | 800 / 1300 | 2200 |
| A4 | 首屏 IPC 数 | 启动到可交互期间的命令条数 | `debug_logs` 里 `cmd` 级条数 | ≤ 8 | 20 |
| A5 | 退出耗时 | 点关闭 → 进程消失 | PowerShell 轮询 `Get-Process` | 300 / 600 | 1500 |

> A2 的算法不需要改代码：`performance.timeOrigin` 是导航开始的 epoch 毫秒，
> `Process.StartTime` 是进程创建时刻，两者差值即「Tauri 初始化 + WebView 启动」，
> 加上前端 `performance.now()` 就是端到端总时长。
> PowerShell `StartTime` 精度约 10–15 ms，因此 A1/A2 的**绝对误差按 ±20 ms 记**，
> 只用来比趋势，不用来比单次快慢。

### 4.2 B — IPC 单命令

`api.ts` 的 `trace()` 已经把每次调用写成 `日志消息 = "<中文名> <毫秒>ms · <摘要>"` 进后端环形缓冲，
用 `debug_logs({ limit: 2000 })` 一次取出即可聚合，**无需新增埋点**。

聚合脚本按命令名分组取 P50/P95；一个命令在缓冲里出现 < 5 次时标注「样本不足」。

| 编号 | 命令 | 场景 | 目标 P50 / P95 | 红线 |
|---|---|---|---|---|
| B1 | `mods_scan` | S0 空库 | 40 / 80 | 200 |
| B2 | `mods_scan` | S1 冷扫 | 600 / 1000 | 2000 |
| B3 | `mods_scan` | S1 热扫 | 120 / 250 | 600 |
| B4 | `mods_scan` | S2 冷扫 | 2200 / 3500 | 6000 |
| B5 | `mods_scan` | S2 热扫 | 350 / 600 | 1200 |
| B6 | `mods_scan` | S3 热扫 | 900 / 1500 | 3000 |
| B7 | `mod_cover_fetch` | 单张，磁盘缓存命中 | 15 / 40 | 120 |
| B8 | `mod_cover_fetch` | 单张，需解包 vpk（首次） | 120 / 300 | 800 |
| B9 | `list_apply_push` | S2，只应用顺序（不推送游戏目录） | 80 / 200 | 600 |
| B10 | `mods_order_save` / `groups_load` | S2 | 60 / 150 | 400 |
| B11 | `settings_get` | 任意 | 5 / 15 | 60 |
| B12 | `spray_plan` | 单张 512×512 | 400 / 800 | 2000 |
| B13 | `spray_pack_finish` | 单张 512×512 | 600 / 1200 | 3000 |
| B9b | `list_apply_push` | S2，含推送到游戏 addons（900 MB） | 按安装模式分别记录 | 见注 |

> **B9 与 B9b 必须分开测。** `list_apply_push` 在不推送时只算一遍 `list_vpks`、写
> `order.json` 与 `addonlist.txt`，是毫秒到百毫秒级；一旦 `install=true` 且是自建库，
> 它要逐个把文件硬链/复制进 `left4dead2/addons`，成本由磁盘和安装模式决定（900 MB
> 硬链约 1–2 s，复制在 SSD 上约 3–4 s，机械盘能到 20 s 以上）。
> 把这两种混在一起报一个数，只会得出「这个命令很慢」的错误结论。
> `B9` 若 P95 超标，先看 `order.json` 的读改写闸门（`mods_meta::SAVE_LOCK`）是否在排队，
> 而不是序列化开销。

### 4.3 C — 网络

| 编号 | 指标 | 口径 | 采集 | 目标 | 红线 |
|---|---|---|---|---|---|
| C1 | 工坊搜索首页 | 发请求 → 列表可见 | 前后端两侧对齐：`debug_logs` 的 `workshop_browse` 耗时 + 首屏渲染 | 900 / 1800 | 4000 |
| C2 | 工坊详情解析 | 点开 → 详情可读 | `workshop_page_desc` 命令耗时 | 700 / 1500 | 3500 |
| C3 | 单任务下载吞吐 | 100 MB 包，`download_threads=4` | `netstat` 字节数 ÷ 墙钟 | ≥ 链路带宽 × 0.6 | × 0.3 |
| C4 | 4 任务并发 | 4 × 50 MB，`max_concurrent_downloads=4` | 同上，四任务总字节 ÷ 墙钟 | ≥ 单任务吞吐 × 2.5 | × 1.5 |
| C5 | 批量更新检查 | 50 个 ID | `mods_check_updates` 耗时 | 3.0 s / 5.0 s | 12 s |
| C6 | 下载期 CPU | C3 期间进程 CPU | `Get-Counter` 1 s 采样 | ≤ 25% | 60% |

> C3/C4 受链路影响极大，**必须同机、同时间窗、同目标节点**对比，报告中记录实际带宽。
> 若链路本身抖动 > 30%，本组数据作废重测。

### 4.4 D — 渲染

| 编号 | 指标 | 口径 | 采集 | 目标 | 红线 |
|---|---|---|---|---|---|
| D1 | S1 列表首屏 | `mods_scan` resolve → 列表最后一帧 | `requestAnimationFrame` 双帧打点 | 250 / 450 | 1000 |
| D2 | S2 列表首屏 | 同上 | 同上 | 700 / 1200 | 2500 |
| D3 | S3 列表首屏 | 同上 | 同上 | 1800 / 3000 | 6000 |
| D4 | S3 滚动帧率 | 连续滚 5 s | 页面内 rAF 计数 ÷ 时长 | ≥ 55 fps | 30 fps |
| D5 | 搜索输入响应 | 敲键 → 列表更新完成 | 防抖后过滤 + patch 两帧 | 80 / 160 | 400 |
| D6 | 视图切换 | 图标 ↔ 列表 ↔ 分组 | 点击 → 两帧 | 120 / 250 | 700 |
| D7 | 长任务数 | S3 首屏期间 > 50 ms 的任务 | `PerformanceObserver({entryTypes:['longtask']})` | ≤ 3 | 10 |
| D8 | DOM 节点数 | S3 列表渲染后 | `document.querySelectorAll('*').length` | ≤ 12000 | 30000 |

> **D3/D8 是本计划最可能超标的两项。** `LibraryView.vue:1678` 是
> `v-for="mod in shownMods"` 全量渲染，没有虚拟滚动也没有分页，
> 3000 个 `ModCard` 每个约 40 个节点，DOM 数会到 12 万量级。
> 这两项数据的作用是**量化代价、决定是否值得上虚拟滚动**，不是要求本版本达标。

### 4.5 E — 资源

| 编号 | 指标 | 口径 | 采集 | 目标 | 红线 |
|---|---|---|---|---|---|
| E1 | 空载工作集（整树） | 空库启动 60 s 后，无操作 | 进程树 `WorkingSetSize` 求和 | ≤ 700 MB | 950 MB |
| E2 | S1 渲染后工作集（整树） | 200 个，列表加载 + 滚一遍 | 同上 | ≤ 850 MB | 1100 MB |
| E3 | S2 渲染后工作集（整树） | 1000 个，封面未全加载 | 同上 | ≤ 1050 MB | 1400 MB |
| E4 | 长稳斜率 | 30 min 反复切换视图 | 每 10 s 采样线性回归 | ≤ 0.5 MB/min | 2 MB/min |
| E5 | 句柄数（整树） | 最重档，扫描 + 渲染稳定后 | 进程树 `HandleCount` 求和 | ≤ 5000 | 8000 |
| E6 | 空闲 CPU | 60 s 平均 | `Get-Counter` | ≤ 1% | 5% |
| E7 | 扫描期磁盘读 | S2 冷扫期间 | `Get-Counter '\Process(SafeRoom)\IO Read Bytes/sec'` | 记录值（无阈值） | — |

> **口径修正（首轮实测后）**：本表初版的 180 / 300 / 550 MB 是按**主进程**估的，
> 实测发现主进程稳定在 35 MB，真正的占用在 `msedgewebview2.exe` 的 9 个子进程里，
> 整树合计 S0 660 MB / S1 741 MB / S2 988 MB。按主进程设阈值会永远「达标」而没有意义，
> 所以全部改成**整棵进程树求和**，阈值同步上调。E5 句柄同理（主进程 400 上下，整树 4500）。
>
> **S3 一档**：3000 个 MOD 的档位本轮未建，E3 记的是 S2（1000 个）的点。
> 补测 S3 时用「封面平均驻留字节 × 3000」外推即可，不必重跑整轮。

> **E3 的依据**：`ModTable.vue:106` 的 `covers` 是 `Record<string, string|null>`，
> 值是图片 data URL，**无上限、无淘汰**。全量滚一遍后所有封面全部驻留内存。
> 本项要测出「单张封面平均驻留字节 × 张数」，据此判断是否需要 LRU。

---

## 5. 工具链

### 5.1 已有，直接复用

| 工具 | 用途 |
|---|---|
| `src/api.ts` 的 `trace()` | 每条 IPC 的耗时 → 后端日志（`<名> <ms>ms`） |
| `debug_logs({ limit })` | 取日志环形缓冲（2000 条），性能数据的主来源 |
| `debug_caches` | 缓存占用报告，含内存缓存的条目数与字节 |
| `netstat` 模块 / `net_stats` 命令 | 按用途分类的下行字节，算吞吐用 |
| `scripts/cdp-eval.mjs` | 在指定页面执行任意 JS（帧率、DOM 数、长任务、触发命令）。页面里调命令走 `window.__TAURI_INTERNALS__.invoke(cmd, args)`——本项目没开 `withGlobalTauri`，`window.__TAURI__` 是 undefined |
| `scripts/verify.mjs` | 逐页截图 + 抽文本，用于「渲染是否完成」的目视复核 |
| `scripts/fake-game.mjs` | 造合法 vpk 数据集（需扩参数，见 3.2） |
| 后端 `Instant::now()` 打点 | `mods_scan` / `list_apply_push` / 解析 / 下载等重活已有耗时日志 |

### 5.2 待补（Phase 0 产出）

| 产出 | 说明 | 工作量 |
|---|---|---|
| `scripts/perf.mjs` | 编排 + 采集 + 聚合。子命令 `startup` / `ipc` / `render` / `mem` / `report`，输出 CSV + Markdown 表 | 1.5 人日 |
| `fake-game.mjs --mods/--avg-size/--with-cover/--valid` | 数据集生成 | 0.5 人日 |
| `scripts/perf-mem.ps1` | 每 2 s 采样 `WorkingSet64/PrivateMemorySize64/HandleCount/CPU` 写 CSV | 0.2 人日 |
| `ModTable` 的 `window.__perfCovers()` 调试钩子 | 前端封面缓存（`covers`）在组件内部，页面里拿不到。加一个只读钩子返回 `Object.keys(covers).length` 与近似字节数，仅 `import.meta.env.DEV` 下挂 | 0.2 人日 |
| （可选）`benches/` + criterion | 只针对纯函数热点：`vpk::parse_tree`、`content_tags::scan`、`vtf` 编解码。不进主流程 | 1 人日 |

`scripts/perf.mjs` 的接口约定（实现前先定死，避免各人各写一套）：

```
node scripts/perf.mjs startup --runs=10 --out=perf/2026-12-05/startup.csv
node scripts/perf.mjs ipc     --port=9223 --clear --scenario=S2 --out=perf/.../ipc.csv
node scripts/perf.mjs render  --port=9223 --scenario=S3 --seconds=5 --out=perf/.../render.csv
node scripts/perf.mjs mem     --pid=<pid> --seconds=1800 --out=perf/.../mem.csv
node scripts/perf.mjs report  --dir=perf/2026-12-05        # 汇总成 report.md
```

`--clear` 会先调 `debug_clear()`，保证每次采样的样本窗口干净；
`--scenario` 负责准备对应档位的库并切换过去。

---

## 6. 执行流程

### Phase 0 — 准备（2.5 天）

1. 冻结测试机：记录 CPU / 内存 / 磁盘型号、OS build、WebView2 版本、是否插电。
2. 关掉 Defender 实时扫描做一轮、开着再做一轮（两轮都要，用户环境是有杀软的）。
3. 生成 S0–S3 四档数据集，校验包体完整性（`--valid` 分支要能正常报损坏）。
4. 补齐 `scripts/perf.mjs`、`fake-game` 参数、内存采样脚本。
5. 确认 release 构建可启动且 CDP 可连（`curl http://127.0.0.1:9223/json/list` 返回 200）。

### Phase 1 — 基线与校准（1 天）

1. 按 A1–A5 采 10 轮冷启动、5 轮热启动。
2. 按 E1 测空闲资源。
3. **用实测值重新校准第 4 章所有 `[初版]` 阈值**，偏差超过 2 倍的必须写明原因
   （是阈值定错了，还是程序确实慢）。
4. 冻结为 `perf/baseline-0.1.0.json`，此后所有报告与它对比。

### Phase 2 — 库规模阶梯（1.5 天）

对 S0/S1/S2/S3 × 冷/热，各跑 `mods_scan`：
- 记录耗时、警告数、`ScanCache` 命中率（冷扫后再扫一次对比）。
- 同步采 E7（磁盘读字节）、E2/E3（内存）。
- 重点看**耗时随 N 的增长曲线**：线性可接受，出现明显拐点就要定位是哪个环节
  （目录遍历 / vpk 目录树解析 / meta.json 解析 / content_tags 打分）。

### Phase 3 — 单命令微基准（1 天）

1. `--clear` 后逐个触发 B 组命令，每命令 ≥ 5 次。
2. `debug_logs` 取回，按命令聚合 P50/P95，生成 `ipc.csv`。
3. 对超红线的命令做**单点复现**：用 `cdp-eval.mjs` 直接
   `window.__TAURI_INTERNALS__.invoke("<命令>", {...})`，绕开界面干扰，
   确认是后端慢还是前端等待慢（对比 `api.ts` trace 与后端 `Instant` 日志）。

### Phase 4 — 端到端场景（1.5 天）

按用户真实动线跑，每场景录 `debug_logs` 全量 + 屏幕录制：

| 场景 | 动线 | 关注指标 |
|---|---|---|
| P1 首次打开 | 启动 → 库列表 → 点开一个 MOD 详情 | A2、D1、B7 |
| P2 批量启用 | 勾 200 个 → 启用 → 推送清单 | B9、B9b、E2 |
| P3 工坊找 MOD | 搜索 → 翻 3 页 → 点详情 → 订阅 → 下载完成 → 自动补扫 | C1、C2、C3、B7 |
| P4 批量更新 | 检查 50 个更新 → 全部下载 | C5、C4、E4 |
| P5 喷漆 | 选图 → 调参 → 打包 → 写出 | B12、B13 |
| P6 长稳 | 反复切视图 + 滚动 30 min | E4、E5、D4 |

### Phase 5 — 报告与结论（0.5 天）

1. 汇总所有 CSV → `report.md`，每项给「实测 / 目标 / 结论（达标·观察·超标）」。
2. 超标项按第 7 章分级，附**定位证据**（哪个函数、哪条日志、哪张火焰图/截图）。
3. 给出「值得做 / 不值得做」的优化建议，并估算收益与成本比。
4. 把可自动断言的红线（A2、B3、B6、D5、E1）写进 `scripts/perf.mjs --assert`，
   供 CI 后续按需跑（不放进每次 push，太慢）。

---

## 7. 判定与缺陷分级

| 级别 | 定义 | 处置 |
|---|---|---|
| P0 | 突破红线，且用户在正常使用中能明显感知 | 本版本必修，阻塞发版 |
| P1 | 突破红线但需极端规模（S3）才触发 | 记录 + 排期，不阻塞 |
| P2 | 在目标内但 P95 已贴近红线，或随 N 增长呈超线性 | 观察，进技术债清单 |
| P3 | 指标正常，但采集过程暴露的实现问题（如缓存无上限） | 建 issue，不改代码 |

单次报告结论分三类：**达标**（P95 在目标内）、**观察**（在目标与红线之间）、**超标**（超红线）。

---

## 8. 干扰控制

必须做到的：

1. **同一台机、同一个电源计划（高性能）、插电**。笔记本省电模式会让 CPU 频率腰斩，数据全废。
2. 关闭其他 Chromium/Electron/Tauri 进程（它们抢 GPU 与 WebView2 共享内存）。
3. 每档数据前 `debug_clear()`，并重启应用，避免上一轮的内存缓存污染下一轮。
4. 冷扫前删 `.saferoom/scan-cache.json`；确认删除成功（文件不存在）再开始计时。
5. 网络类指标同机同时段，记录实际带宽；抖动 > 30% 重测。
6. 不要边测边改代码。构建一次，测完再改。

已知会歪曲数据的因素，必须在报告中声明：

- 首次运行 WebView2 会创建用户数据目录（几百 ms），只影响第一次。
- Defender 实时扫描对「几千个小文件」的读取影响可达数倍，两轮都要报。
- CDP 挂上后本身有约 1–3% 开销，A 组启动耗时建议在**不挂 CDP** 时用日志时间戳测，
  D 组渲染必须挂 CDP。

---

## 9. 已知嫌疑点（按优先级）

这些是读代码时看到的具体位置，Phase 2/3/4 要重点验证：

| # | 位置 | 现象预判 | 验证指标 |
|---|---|---|---|
| 1 | `LibraryView.vue:1678` `v-for="mod in shownMods"` | 全量渲染无虚拟滚动，DOM 与首屏时间随 N 线性甚至超线性增长 | D3、D7、D8 |
| 2 | `ModTable.vue:106` `covers` 无淘汰 | 滚过一遍后所有封面 data URL 常驻内存 | E3 |
| 3 | `addons::ScanCache` 命中率 | 冷热差异极大；若缓存键失效（mtime/大小判定）会退化成每次冷扫 | B4 vs B6 |
| 4 | `list_apply_push` 的推送分支 | `install=true` 时逐文件硬链/复制进游戏 addons，IO 成本随 N × 包体积线性；与 `order.json` 写入闸门（`mods_meta::SAVE_LOCK`）的先后关系需实测确认 | B9b、P2 场景 |
| 5 | `mods_scan` 的进度事件节流（120 ms） | 大库时 emit 次数仍可能上千次，跨进程序列化有成本 | B6 期间 CPU |
| 6 | 下载 4 并发 × 每任务 4 线程 | 16 路并发下的 CPU 与内存峰值，以及 `netstat` 累加的锁竞争 | C4、C6 |
| 7 | `content_tags` 打分 | 每包都要跟七十多条规则比对，大库首扫的隐藏成本 | Phase 2 增长曲线 |
| 8 | 封面 6 路并发（`COVER_CONCURRENCY`） | 快速滚动时队列积压，占位符停留时间 | D4、B7 |

---

## 10. 交付物

```
perf/2026-12-05/
  report.md                 结论 + 每项实测/目标/判定
  baseline.json             冻结基线（后续版本对比用）
  startup.csv               A 组原始采样
  ipc.csv                   B 组按命令聚合
  render.csv                D 组帧率/长任务/DOM
  mem.csv                   E 组时间序列
  logs/                     各场景 debug_logs 全量导出
  shots/                    关键页面截图（verify.mjs 产出）
  recordings/               端到端场景录屏（可选）
```

报告必须包含的三张表：

1. **总览表**：每项指标一行，实测 P50/P95、目标、判定。
2. **规模曲线表**：S0→S3 的 `mods_scan`、首屏、内存，标出拐点。
3. **超标项清单**：位置、证据、建议、成本估算。

---

## 11. 排期

| 阶段 | 内容 | 人日 | 依赖 |
|---|---|---|---|
| Phase 0 | 环境冻结、数据集、采集脚本 | 2.5 | — |
| Phase 1 | 启动基线 + 阈值校准 | 1.0 | P0 |
| Phase 2 | 库规模阶梯 | 1.5 | P1 |
| Phase 3 | 单命令微基准 | 1.0 | P2（需真实大库） |
| Phase 4 | 端到端 6 场景 | 1.5 | P3 |
| Phase 5 | 报告与断言 | 0.5 | P4 |
| 合计 | | **8.0** | |

串行约 8 个工作日。若只做「启动 + S2 热扫 + 列表首屏 + 内存」四项最小集，
可压到 2.5 人日（复用现有 `cdp-eval` 与 `debug_logs`，不写 `perf.mjs`），
足以回答「现在卡不卡、卡在哪」。

---

## 附录 A — 命令清单（按指标归组）

**启动相关**：`bootstrap`、`settings_get`、`library_list`、`mods_scan`、`download_list`、`favorites_list`、`groups_load`、`lists_load`、`app_info`

**扫描 / 库**：`mods_scan`、`mod_set_enabled_many`、`mods_reorder`、`mods_order_save`、`group_set_members`、`library_create`、`library_activate`、`library_migrate`

**封面 / 详情**：`mod_cover_fetch`、`mod_image`、`mod_detail`、`mod_meta_read`、`mod_analyze`、`mods_check_updates`

**推送 / 安装**：`list_apply_push`、`mod_install_to_game`、`install_probe`、`game_set_dir`

**校验**：`mod_verify`、`verify_all_start`、`conflict_start`、`mods_sha1`、`vpk_summary`

**喷漆**：`spray_build`、`spray_plan`、`spray_stage_item`、`spray_pack_finish`、`vtf_inspect`、`vtf_preview`

**工坊**：`workshop_browse`、`workshop_page_desc`、`workshop_resolve`、`download_add`

**网络 / 流量**：`net_stats`、`net_cost`、`network_probe`、`proxy_detect`、`cdn_measure_start`、`cdn_status`

**调试**：`debug_mode_set`、`debug_logs`、`debug_clear`、`debug_caches`、`debug_export`

> 完整 184 条见 `src-tauri/src/commands/mod.rs` 的 `pub(crate) use` 列表或
> `lib.rs` 的 `generate_handler!`。上表只列会被性能测试直接触发的部分。
> 命令名以代码为准，需要核对时用：
>
> ```bash
> grep -A1 'tauri::command' src-tauri/src/commands/*.rs | grep -oP 'fn \K\w+'
> ```

## 附录 B — 采集片段（可直接粘进 `cdp-eval.mjs`）

**帧率（D4）**

```js
await new Promise((r) => {
  let n = 0; const t0 = performance.now();
  const tick = () => { n++; if (performance.now() - t0 < 5000) requestAnimationFrame(tick); else r(n / 5); };
  requestAnimationFrame(tick);
});
```

**DOM 节点数（D8）**

```js
document.querySelectorAll("*").length
```

**长任务（D7）**——需在操作**之前**注册：

```js
window.__lt = [];
new PerformanceObserver((l) => { for (const e of l.getEntries()) window.__lt.push(Math.round(e.duration)); })
  .observe({ entryTypes: ["longtask"] });
```

**首屏两帧耗时（D1–D3）**

由 `perf.mjs render` 负责，不在页面里留全局变量：触发刷新前记 `t0 = performance.now()`，
用 `MutationObserver` 等列表 DOM 条数稳定，再等两帧（`requestAnimationFrame` 嵌套），
`performance.now() - t0` 即首屏耗时。手测时可用同一套路写在 `cdp-eval` 的表达式里。

**IPC 聚合（B 组）**

```js
const lines = await window.__TAURI_INTERNALS__.invoke("debug_logs", { limit: 2000 });
const rows = lines
  .filter((l) => l.level === "cmd")
  .map((l) => { const m = l.message.match(/^(.*?)\s(\d+)ms/); return m && { name: m[1], ms: +m[2] }; })
  .filter(Boolean);
// 按 name 分组算 P50/P95
```

注意分组键是 `api.ts` 里 `COMMAND_ZH` 的**中文标签**，不是命令 id——`trace()` 写进日志的
就是标签。要按命令 id 聚合，需在 `trace()` 的 message 前缀补上 `command`（一行改动，
但会改变日志窗口的显示文本，先确认可接受再动）。

---

**本计划书的数值分两类**：红线（写死的上限）与目标（`[初版]`，Phase 1 校准后替换）。
校准完成后，第 4 章的表格就是这套程序的性能契约。
