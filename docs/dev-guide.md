# 开发说明（实现细节）

> 这份是**给改代码的人**看的：目录结构、后端命令、关键实现取舍、验证记录。
> 面向使用者的说明在 [`getting-started.md`](getting-started.md)（新手）与
> [`user-manual.md`](user-manual.md)（完整手册），概览在仓库根 `README.md`。
>
> 本文件由原 README 的技术部分归档而来，截图仍是旧界面，只作实现对照。

已经打通的主链路：

- **首页**：游戏位置 / 当前库 / MOD 统计一屏看完，库的切换、新建、移除都在这里
- **MOD 库**：分栏表格（名称+作者 / 体积 / 标签 / 状态 / 加载顺序），行点开右侧详情抽屉，支持行内重命名、调加载优先级、悬浮多选标签筛选
- **工坊**：粘贴 Steam 创意工坊链接 → 读物品信息（作者、体积、标签中文化）→ 加入**下载队列**，走 **CDN 直链多线程**下载 vpk 进当前库（不需要 SteamCMD）
- **下载**：队列页，进行中/已完成/失败一眼看清，带进度、速度、剩余时间、取消/重试/移除
- **工具箱**：喷漆制作（图片 → VTF + VMT → VPK）、VPK 拆包/封包/结构预览（包里的图片直接显示、音效直接播放）、服务器搜索与直连
- **显示方式**：表格 / 大图卡片 / 缩略图三档，可随时切换；字号支持 90%~125% 整体缩放
- **多库**：一个「游戏库」直接对应 `left4dead2/addons`，外加一个自建库（任意目录）

> 界面截图见 `docs/manual/`，由 `scripts/doc-shots.mjs` 抓取。


---

## 环境要求

| 依赖 | 说明 |
| --- | --- |
| Node.js ≥ 18 | 前端构建 |
| Rust ≥ 1.77.2 | 后端（用 [rustup](https://rustup.rs) 安装） |
| MSVC 生成工具 | Windows 上 Rust 的链接器（VS 生成工具勾选「使用 C++ 的桌面开发」） |
| WebView2 | Win10/11 一般自带运行时 |

```powershell
# 一次性安装（已装可跳过）
winget install Rustlang.Rustup
winget install Microsoft.VisualStudio.2022.BuildTools --override "--add Microsoft.VisualStudio.Workload.VCTools --includeRecommended"
```

## 常用命令

```bash
npm install          # 安装前端依赖
npm run app          # 【改完代码跑这个】类型检查 + 前端构建 + Rust 编译 + 启动窗口
npm run run          # 只启动已编译的产物，不重新编译
npm run dev          # 只跑前端（浏览器打开 localhost:1420，走演示数据，不需要 Rust）
npm run desktop      # Tauri dev：带前端热更新 + Rust 改动自动重启，适合长时间调界面
npm run desktop:build# 打包安装包（NSIS / MSI）
npm run typecheck    # vue-tsc 类型检查
npm run icons        # 重新生成应用图标（纯 Node，无需依赖）

node scripts/fake-game.mjs [目录]   # 生成一个假的 L4D2 目录（含合法 VPK），用于联调，不碰真实游戏
node scripts/cdp.mjs 9223 out.png   # 通过 WebView2 调试端口截图 + 抓取渲染数据
node scripts/verify.mjs 9223 shots  # 依次走一遍首页/库/工坊/设置，逐页截图 + 抽文本
```

`npm run app` 可以带参数（注意要加 `--`）：

```bash
npm run app -- --cdp=9223                        # 开调试端口，配合 scripts/cdp.mjs 截图/抓数据
npm run app -- --game="D:/L4D2/Left 4 Dead 2"    # 临时指定游戏目录（不写进配置）
npm run app -- --wait                            # 前台等待，窗口关掉才返回
```

> **C 盘不够时**：debug 产物有好几个 G（`target/debug/deps` + 符号表）。用
> `CARGO_TARGET_DIR=E:/l4d2-build npm run app -- --wait` 把产物挪到别的盘，
> 脚本会自动到该目录下找 `SafeRoom.exe`。

> **为什么必须重新编译 Rust**：`tauri::generate_context!` 在编译期就把 `dist` 嵌进二进制了，
> 只改前端也得重跑编译，否则窗口里还是旧资源。
>
> **为什么不用裸 `cargo build`**：tauri 的 `build.rs` 用 `custom-protocol` feature 判定
> dev/prod（`let dev = !has_feature("custom-protocol")`）。不开这个 feature 的二进制一律
> 当开发模式去连 `devUrl`（`localhost:1420`），没有 dev server 时窗口里就是
> 「localhost 拒绝连接」的空白错误页。**release 也一样**，不是只有 debug 会中招。
> 脚本走的是 `tauri build --debug --no-bundle`，把前端内嵌进去，产出的 exe 可以直接双击运行。
> 非要裸 cargo 时必须自己加 `--features custom-protocol`。

联调时不想用真实游戏目录，可以指向假目录（真实链路、真实 VPK 解析，只是数据是假的）：

```powershell
node scripts/fake-game.mjs "$env:TEMP\l4d2-fake-game"
$env:L4D2_DIR = "$env:TEMP\l4d2-fake-game"
$env:WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS = "--remote-debugging-port=9223"
npm run desktop
node scripts/cdp.mjs 9223 shot.png
```

> `npm run dev` 会自动进入**演示模式**：检测不到 Tauri 运行时就把所有 IPC 调用换成 `src/mock.ts` 的假数据，
> 方便只调界面时不用编译 Rust。

## 目录结构

```
src/                      前端（Vue 3 + TS）
├─ api.ts                 invoke 封装；非 Tauri 环境自动降级到 mock
├─ types.ts               与 Rust 结构体一一对应的类型
├─ tags.ts                工坊标签中英对照（Campaigns→战役…）+ 排序权重
├─ composables/
│  ├─ useLibrary.ts       全局状态：多库、扫描、搜索、标签筛选、启用切换、重命名、优先级、代理
│  ├─ useDownloads.ts     下载队列：事件推送 + 有任务时每秒轮询兜底
│  ├─ useTheme.ts         皮肤切换（浅色/深色，持久化 + 首屏防闪）
│  ├─ usePrefs.ts         字号缩放 + MOD 显示方式（持久化 + 首屏防跳）
│  └─ useToast.ts         轻量提示
├─ components/            Icon / ModCard / ModTable（分栏表格）/ TagFilterPopover（标签浮层）/
│                         ToggleSwitch / 详情抽屉 / 新建库对话框 / Toast
├─ views/
│  ├─ HomeView.vue        首页：游戏状态、库卡片、快捷操作
│  ├─ LibraryView.vue     MOD 库：表格 + 筛选 + 启停 + 优先级编辑 + 行内重命名
│  ├─ WorkshopView.vue    工坊：解析链接、加入队列、队列进度
│  ├─ DownloadsView.vue   下载：进行中 / 历史、取消重试移除
│  ├─ ToolboxView.vue     工具箱：喷漆制作、VPK 工具、服务器浏览器
│  └─ SettingsView.vue    设置：外观与字号、显示与筛选、库、代理、下载并发、游戏目录、数据
└─ styles/global.css      主题变量（浅色/深色两套）与基础样式

src-tauri/                后端（Rust）
├─ src/
│  ├─ lib.rs              注册状态与命令
│  ├─ commands.rs         所有 #[tauri::command]
│  ├─ state.rs            全局状态（配置 + 锁 + 下载队列）
│  ├─ settings.rs         配置读写（app_config_dir/settings.json）+ 库列表
│  ├─ libraries.rs        MOD 库：游戏库 / 自建库、启用状态来源、安装到游戏、排序写回
│  ├─ mods_meta.rs        库内加载顺序（`<库>/.saferoom/order.json`）：排位、合集块并拢、旧 `mods.json` 迁移
│  ├─ downloads.rs        下载队列：单工作线程串行跑任务、取消/重试/清理、事件推送
│  ├─ workshop.rs         工坊：链接解析、元数据、代理、CDN 直链分块下载（带取消）
│  ├─ servers.rs          Steam master server 列表 + A2S_INFO 查询（纯 UDP，无需 API key）
│  ├─ spray.rs            喷漆：RGBA → VTF（mip 链）+ VMT + VPK
│  ├─ error.rs            统一错误类型（序列化成字符串给前端）
│  └─ l4d2/
│     ├─ locator.rs       游戏目录探测（注册表 + libraryfolders.vdf + 兜底路径）
│     ├─ vpk.rs           VPK 归档只读解析（v1/v2、目录树、preload、分卷）
│     ├─ vpk_write.rs     VPK 拆包 / 封包 / 结构树统计
│     ├─ addonlist.rs     addonlist.txt 读写（带 .bak 备份）+ EnabledSource 抽象
│     ├─ keyvalues.rs     极简 KeyValues/VDF 解析器
│     └─ addons.rs        扫描 addons、提取标题/作者/标签/封面、拆包分析
└─ tauri.conf.json        窗口、打包、图标配置
```

## 详细文档

`md/` 下是按主题拆开的说明，改对应模块前先扫一眼：

| 文档 | 内容 |
| --- | --- |
| [md/order-json.md](md/order-json.md) | 库级 `<库>/.saferoom/order.json`：加载优先级的结构与写入时机、为什么库级只剩这一件事、旧 `mods.json` 的迁移 |
| [md/mod-meta-json.md](md/mod-meta-json.md) | 单条 MOD 文件夹里的 `meta.json`：工坊来源字段、封面、sha1 缓存机制、原子写、已知限制 |
| [md/workshop-api.md](md/workshop-api.md) | 工坊接口与页面字段：解析链路、作者/标签来源、踩过的坑 |
| [md/workshop-curl.md](md/workshop-curl.md) | 工坊解析的 curl 速查：详情 / 批量 / 合集 / 网页 / 作者 / CDN Range，附实测输出与排错表 |
| [md/tags.md](md/tags.md) | 工坊标签中英对照表（与 `src/tags.ts` 逐条对应） |
| [md/server-region.md](md/server-region.md) | 服务器列表的区域与中转说明 |

## 后端命令（IPC 接口）

| 命令 | 作用 |
| --- | --- |
| `bootstrap` | 启动信息：配置 + 库列表 + 当前游戏位置（必要时自动探测一次） |
| `settings_get` / `settings_set_ui` | 读取配置 / 保存界面偏好（标签语言、名称优先、服务器区域） |
| `library_list` / `library_create` / `library_remove` / `library_activate` | 库的增删与切换（自建库目前只允许一个） |
| `library_open` | 资源管理器打开库目录 |
| `game_detect` / `game_set_dir` | 自动探测 / 手动指定游戏目录 |
| `game_launch` | 一键启动游戏（`steam://rungameid/550`） |
| `mods_scan` | 扫描指定库（含 `workshop/` 子目录）并解析 VPK 元数据 + 库内元数据 |
| `mod_set_enabled` | 启用/禁用：游戏库写 `addonlist.txt`，自建库写库内 `state.json` |
| `mod_install_to_game` | 把自建库里的 vpk 复制进 `addons` 并写入 `addonlist.txt` |
| `mod_image` | 懒加载封面（从 VPK 里取 `addonimage.jpg/png`，返回 data URI） |
| `mod_detail` | 详情：描述、`addoninfo.txt` 原文、文件数、VPK 版本、拆包分析（带缓存） |
| `mod_analyze` | 重新拆包分析（只读目录树，不解压） |
| `mod_rename` | 设置/清除自定义名称（空字符串恢复原名） |
| `mods_reorder` | 保存加载优先级顺序；游戏库同时写回 `addonlist.txt` |
| `workshop_resolve` | 解析工坊链接，返回标题/作者/体积/标签/简介/本地已有状态 |
| `download_add` / `download_list` | 入队 / 列出任务 |
| `download_cancel` / `download_retry` / `download_remove` / `download_clear` | 取消、重试、移除、清空已完成 |
| `servers_browse` / `servers_query` | 按区域拉 master 列表 / 查询指定地址（A2S_INFO） |
| `server_connect` | 直连服务器（`steam://connect/ip:port`） |
| `spray_build` | RGBA（base64）→ VTF + VMT + VPK，写进指定库 |
| `vpk_summary` / `vpk_extract` / `vpk_pack` | VPK 结构预览 / 解包 / 封包 |
| `proxy_set` / `download_proxy_set` / `network_probe` | 设置 HTTP 代理 / 下载是否走代理 / 测试 Steam 接口连通性 |
| `download_threads_set` | 设置工坊下载的并发连接数（1~16） |
| `mod_reveal` / `path_open` / `url_open` / `addons_dir_open` | 资源管理器定位、打开任意路径、打开网页、打开库目录 |

## 关键实现说明

**MOD 库的两种形态**：一个「库」就是一个装着 `.vpk` 的目录，区别只在**启用状态存在哪**：

| | 游戏库 | 自建库 |
| --- | --- | --- |
| 路径 | `<game>/left4dead2/addons` | 任意目录 |
| 启用状态 | 游戏自己的 `addonlist.txt` | 库内 `.saferoom/state.json` |
| 对游戏的影响 | 直接生效 | 不生效，需「安装到游戏」 |

后端用 `EnabledSet` / `EnabledSource` 把这两种来源统一掉，扫描和启停代码只有一份。
自建库写自己的清单，**绝不会去动游戏的 `addonlist.txt`**；点「安装到游戏」才会把 vpk 复制进
`addons`（重名自动加 `_1` 后缀）并写进 `addonlist.txt`。

目前**只允许一个自建库**：这是刻意的限制，避免出现「同一个 vpk 在三个库里各有一份、不知道哪份生效」。
想换目录就先移除旧库（只删配置，不删磁盘文件）。

**工坊解析**：用 Steam 的公开接口，不需要 API key：

```
POST https://api.steampowered.com/ISteamRemoteStorage/GetPublishedFileDetails/v1/
     itemcount=1&publishedfileids[0]=<id>
```

链接支持 `sharedfiles/filedetails/?id=`、`workshop/filedetails/?id=`、`steam://url/CommunityFilePage/<id>`
和纯数字 id。返回的 `result != 1` 就是物品不存在/已删除/私有，直接报错而不是显示一堆空白字段。
简介里的 BBCode 会被剥掉，只留纯文本（截断到 1200 字）。

字段上有两个坑，都是真实接口的脾气（都有回归测试 `maps_detail_fields_with_correct_units`）：

- `file_size` 是**字符串**（`"309250000"`），用 `as_u64()` 取会静默得到 0 —— 界面上就是「体积 0 B」；
- `time_created` / `time_updated` 是 **Unix 秒**，而前端统一按毫秒格式化，不乘 1000 就会显示成 1970 年。

同一条数据里还有数字、字符串混着给的情况（`favorited` 有时是 `42`、有时是 `"42"`），所以取数统一走 `num()`。

**代理**：国内直连 `api.steampowered.com` 经常超时，所以「设置 → 网络代理」可以填 HTTP 代理
（`127.0.0.1:7890` 这种省略协议的写法也认）。保存前会校验：只允许 http/https、必须有**显式端口**——
`ureq::Proxy::new` 对 `abc` 这种字符串也会放行（当成主机名、端口默认 80），光靠它等于没校验。
连接超时压到 6s、整请求 15s，失败自动重试一次 —— 不设超时的话界面会一直转「解析中…」；
超时后给的提示是「先给结论、括号里附原始错误」，并直接指向设置页，而不是丢一个 `fetch failed`。

代理对两条链路是**分开控制**的：解析（`api.steampowered.com`、`steamcommunity.com`）几乎离不开它，
而拉文件的 `cdn.steamusercontent.com` 多数网络直连更快。所以「设置 → 工坊下载 → 下载时使用代理」
是一个独立开关：关掉时下载**连 Windows 系统代理都不套**（否则用户以为关了、流量还在走代理），
开关打开且有代理可用时，任务名后面会挂一个虚线的「代理」标签，鼠标悬停能看到具体地址。

**工坊下载**不走 SteamCMD，也不需要登录 —— `GetPublishedFileDetails` 返回的 `file_url` 本身就是
`https://cdn.steamusercontent.com/ugc/<ugc>/<sha>/` 的公开直链（GCS 后端，`Accept-Ranges: bytes`）：

1. 先看 `steamapps/workshop/content/550/<id>/` —— 浏览器里点过订阅、Steam 已经下好的，直接复制，不动网络；
2. 否则用 `file_url` 做 **`Range` 分块并发**下载：切成 N 段，每个线程独立连接 + 独立 `seek` 写同一文件的不同偏移，
   不需要临时分片再拼接。实测 9 MB 的 vpk 单线程 29.9s、4 线程 11.9s、8 线程 14.1s，所以默认 4（可在设置里改）。
3. 少数老物品 `file_url` 为空时，用 `hcontent_file` 走 `GetUGCFileDetails` 换一次直链。

下载完做两道体检：**体积必须与接口给的一致**、**文件头必须是 VPK 魔数 `34 12 AA 55`**。
少一道校验，网络中断时被截断的半个文件、或者代理返回的 HTML 错误页，就会被当成 mod 存进库里。

CDN 在部分网络下连不上，下载这段逻辑不能只靠「有网时手点一次」来验证，所以 `workshop.rs` 的测试里
起了一个只认 `Range: bytes=a-b` 的**本地 HTTP 服务**：把一份 1 MB 的合成 VPK 切成 4 段并发下载，
断言拼接结果与原文件逐字节一致、进度有上报、体积与魔数校验通过。另有两条用例覆盖单线程整文件下载，
以及「体积刚好对得上、内容却是 HTML 错误页」必须被拒绝并删除文件。

进度通过 Tauri 事件 `downloads://update` 推给前端（整条任务对象，前端按 `key` 合并）；
只有整数百分比或状态变化时才发事件，否则 64KB 一次的回调会把 IPC 打满。
下载后文件命名成 `<id>.vpk`，和游戏自己下载的命名一致，这样 `addonlist.txt` 里的键也能对上。

**下载队列**：工坊页的「下载到库」只是一次入队，真正的下载在后台队列里跑（`downloads.rs`）：

- 状态机 `queued → resolving → downloading → copying → done / error / canceled`，每个任务带着自己的进度、速度、字节数；
- **单 worker 线程串行执行**：两个任务同时抢 CDN 带宽只会互相拖慢，串行还能让进度条诚实；
- 取消用 `Arc<AtomicBool>` 协作式实现：`fetch_chunk` 每读一块就查一次标志，命中就抛 `AppError::Canceled`，
  上层把任务标成 `canceled` 并删掉半个文件（不删的话下次会被当成完整 vpk 扫进库）；
- 「已完成/失败」才能移除，正在跑的任务只能取消 —— 否则用户会把仍在写盘的任务从列表里删掉，文件却还在写；
- 下载成功后把 `workshop_id` 写进 **MOD 自己的** `meta.json`，列表和详情里的 **WORKSHOP 标识**就是从这里来的。

**单条元数据**（`<MOD 文件夹>/meta.json`）：vpk 是只读压缩包，改不了里面的 `addoninfo.txt`，
所以「自定义名称 / 工坊 id / 中英文标题简介 / 标签 / 拆包分析缓存」都记在 MOD 旁边（跟着文件夹搬走）：

```json
{ "workshopId": "123", "title": "AWP", "cnTitle": "狙击枪",
  "description": "…接口原文…", "desc": "…网页中文…", "customTitle": "我的狙击枪" }
```

库级只剩加载顺序（`<库>/.saferoom/order.json`，`{ "order": ["workshop/123.vpk", …] }`），
键统一成 `name.replace('\\', "/").to_ascii_lowercase()`，和 `addonlist.txt` 的比对规则保持一致。
自定义名称留空即恢复原名（不存一份跟原文一样的副本，避免"改了又改回去"留下垃圾）。
游戏库是平铺的（`addons/xxx.vpk`），整个目录共用一份 `meta.json`，所以那边**不存**任何单条元数据。

**拆包分析**：不是解压，而是读 VPK 的目录树 —— 三级目录里每个条目都带原始长度，
所以「内含文件数 / 解包后体积 / 压缩比 / 顶层目录体积」都能直接算出来，几百 MB 的包也是毫秒级。
路径按 `maps/` `models/` `materials/` … 归类成「地图/模型/贴图」等内容类型；
有 `maps/<name>.bsp` 且带 `missions/` 时标记为「战役地图」。结果缓存进 MOD 自己的 `meta.json`，详情页可手动重算。

**加载优先级**：L4D2 的加载顺序 = `addonlist.txt` 里条目的先后顺序，所以「上移/下移」最终是
把整份顺序写回文件（游戏库），自建库只改 `order.json` 的 `order`（安装到游戏时按这个顺序追加）。
第一次点箭头时会先按**当前屏幕上的顺序**给整库编号再交换，否则后端自己的扫描顺序会让行突然跳位。

**标签中文化**：工坊标签是固定英文枚举（`Campaigns` / `Versus` / `Textures` …），
`tags.ts` 里维护一份对照表，只翻**确定含义**的那些；没收录的标签原样显示，绝不瞎翻。
设置里可以切「中文 / 原文」，切换只影响显示，筛选仍然用原始 tag 值比对（换语言不会丢筛选状态）。

**喷漆制作**（`spray.rs`）：图片在前端 canvas 里缩放/裁切成 2 的幂方形，导出 RGBA 后
**base64** 传给后端（512×512 的像素数组如果按 JSON 数字数组传会是几 MB 的字符串）：

1. 生成 `materials/spray/<name>.vtf`：VTF 7.2 头 + 从最小 mip 到最大 mip 依次排列的数据；
   只有图片**真的有透明像素**时才写 `ONE_BITALPHA` / `EIGHTBITALPHA` 标志（否则整张图会被当成全透明）；
2. 生成同名 `.vmt`（`UnlitGeneric` / `DecalModulate` / `LightmappedGeneric`，可选 `$translucent`、`$ignorez`）；
3. 加一份 `scripts/addoninfo.txt`，打成单文件 vpk 写进所选库 —— 游戏只认 vpk，散文件不会生效。

**VPK 工具**：`vpk_write.rs` 负责拆包、封包和结构树。封包写 v1（数据全部内嵌），
目录树按「扩展名 → 目录 → 文件名」三级分组、`archive_index = 0x7FFF` 表示数据在本文件内，
条目元数据以 `0xFFFF` 结尾 —— 这几处细节错一个，游戏就会认为包是坏的。
解包/封包都会校验相对路径（拒绝 `..`、`:`、Windows 非法字符），避免把文件写到目标目录外面。

**服务器浏览器**：不碰 Steam Web API，全部走 UDP：

- master：向 `hl2master.steampowered.com:27011` 发 `31 <region> <start>\0\appid\550\0`，
  回包是 `FF FF FF FF 66 0A` + 若干 6 字节地址（4 字节 IP + 2 字节端口，大端），
  以 `0.0.0.0:0` 结束；要更多就用最后一条地址当 `start` 翻页；
- 状态：标准 A2S_INFO（`FF FF FF FF TSource Engine Query\0`），遇到 `0x41` 挑战包就带上挑战码重发一次；
- 域名必须先 `to_socket_addrs()` 解析，直接 `parse::<SocketAddr>()` 只认字面量 IP，
  这里踩过一次坑（搜索永远报「master 地址无效」），已修并有截图验证。

**界面缩放**用 CSS `zoom`（`html.style.zoom = 0.9/1/1.12/1.25`），不是逐个改 `font-size`：
界面里大量尺寸是写死的 px（按钮高度、卡片间距、封面比例），只放大字号会让文字撑破固定高度的容器；
`zoom` 整体缩放，文字、间距、缩略图同步变大，比例不变形。实测 1.25 倍下 `documentElement.scrollWidth`
仍等于 `clientWidth`，没有横向滚动条。

**启用状态**：L4D2 靠 `left4dead2/addonlist.txt` 决定生效范围：

```
"AddonList"
{
	"my_addon.vpk"		"1"
}
```

未记录在文件里的 vpk 视为启用（与游戏行为一致）。每次写入前会备份成 `addonlist.txt.bak`。
**操作前请完全退出游戏**，否则游戏退出时会覆盖这份配置。

写入时有三个刻意为之的细节（都是拿真实游戏的 `addonlist.txt` 校对出来的）：

1. **键的分隔符**：游戏写的是 `"workshop\123.vpk"`（反斜杠），扫描拿到的是 `workshop/123.vpk`。
   比对前统一抹平分隔符和大小写，否则会误判成「文件里没这一条」，从而追加重复键而不是改原键。
2. **反斜杠不转义**：VDF 只把 `\\` 和 `\"` 当转义。键名里的单个 `\` 若按转义处理会被吃掉，
   写回时也不能转成 `\\`，否则路径对不上。
3. **换行风格**：原文件是 LF 就继续写 LF，不做 CRLF 归一化，避免无意义地改动用户文件。

实测：在真实安装上禁用再启用同一个 mod，文件与原始内容**逐字节一致**。

**VPK 解析**：只读实现，按头部（v1 = 12 字节 / v2 = 28 字节）→ 目录树（扩展名/路径/文件名三级 C 字符串 + 每条目
CRC/preload/archive/offset/length）→ 数据段的顺序解析，只取 `scripts/addoninfo.txt` 与封面图，
不做全量解包。损坏文件不会让扫描中断，只在列表里标记「无法解析」。

**路径安全**：所有来自前端的文件名都经过 `resolve_inside` 校验（拒绝 `..`、绝对路径，并 canonicalize 后
确认仍在 addons 目录内）。

**皮肤 / 主题**：默认**浅色**，可在标题栏右侧或「设置 → 外观」切到深色。

- 颜色只有一份来源：`styles/global.css` 里的 `:root[data-theme="light"|"dark"]` 两套语义化变量
  （`--panel` / `--text-2` / `--accent-soft` / `--thumb-l1` …）。组件里不写死颜色，换肤就只是换一层变量。
- 主题写在 `<html data-theme>` 上，同时设置 `color-scheme`，让 `<select>`、滚动条等原生控件跟着变。
- 偏好存 `localStorage`，`index.html` 里有一段内联脚本在首屏渲染前先套用，避免启动时深色闪一下；
  切换时给 `<html>` 加 240ms 的 `theme-anim` 过渡类，让底色平滑过渡而不是硬切。
- 原生窗口（Windows 标题栏）通过 `getCurrentWindow().setTheme()` 同步，需要在
  `capabilities/default.json` 里有 `core:window:allow-set-theme` 权限。
- 封面角标（WORKSHOP / 无法解析）压在游戏截图上，两种主题统一用深色玻璃底，保证在任意封面上都能读。
- 无封面时的占位图只把**色相**透传给 CSS（`--hue`），明暗由 `--thumb-l1/--thumb-l2` 控制：
  浅色下是淡彩，深色下是暗调，同一套标记两副面孔。

## 验证状态

| 项目 | 结果 |
| --- | --- |
| `cargo build` | ✅ 无 error、无 warning（只有增量缓存锁被运行中的窗口占用时的一行删除警告） |
| `cargo test` | ✅ 29 个单元测试，含本地 HTTP/UDP 假服务跑真分块下载与真实协议交互（见下） |
| `vue-tsc` + `vite build` | ✅ 通过 |
| 自动探测真实安装 | ✅ 命中 `C:\Program Files (x86)\Steam\...\Left 4 Dead 2` |
| 扫描真实 addons | ✅ 解析出 `workshop/` 下的 VPK（27 个条目、23.4 MB） |
| 真实写入 `addonlist.txt` | ✅ 禁用→启用往返后与原始文件逐字节一致 |
| 游戏目录写权限 | ✅ Steam 安装目录对当前用户可写，无需管理员 |
| 皮肤切换 | ✅ 浅色为默认；切换后刷新仍保持（localStorage），原生窗口标题栏同步 |
| 浅色/深色两套渲染 | ✅ 首页、设置页、详情抽屉分别在两套主题下实测，无残留深色块 |
| 新建自建库 | ✅ 指向任意目录后立即扫描到 5 个 VPK 并切换为当前库，启停写库内 `state.json` |
| 只允许一个自建库 | ✅ 已有自建库时首页/设置的新建入口都变提示，后端 `library_create` 也会拒绝 |
| 分栏表格 | ✅ 名称+作者 / 体积 / 标签 / 状态 / 加载顺序五列实测；窄窗口先折标签列再折顺序列 |
| 行点击 → 抽屉 | ✅ 表格行点开右侧详情，抽屉里可改自定义名、重新拆包分析 |
| 行内重命名 | ✅ 铅笔图标就地改名，回车保存、Esc 取消、留空恢复原名（写 MOD 自己的 `meta.json`） |
| 标签筛选浮层 | ✅ 悬浮多选面板（带命中数量），选中后行数从 5 → 2，子工具栏显示已选标签可单个移除 |
| 加载优先级 | ✅ 上下移动后写回 `order.json` 的 `order`，列表按新顺序重排；游戏库同时写 `addonlist.txt` |
| 标签中文化 | ✅ 真实物品 `132381280` 的 `Campaigns/Versus/...` 显示为「战役/写实模式/合作/单人/突变模式」；设置里可切原文，切换不影响筛选状态 |
| 拆包分析 | ✅ 详情页显示内含文件数、解包体积、内容类型、顶层目录体积条、campaign/addoninfo 标记；下载回来的工坊 mod 也带 WORKSHOP 标识与「工坊 #id」 |
| 工坊解析（真实网络） | ⚠️ 网络时通时断：直连超时（os error 10060）、代理返回 `tls connection init failed`，两次都实测到明确提示与「配置代理」跳转 |
| 工坊解析 | ✅ 真实接口实测 `132381280`：作者 DasMaddi、295 MB、更新于 2020-04-28、5 个标签、方形封面全部正确（`file_size` 字符串 + 时间秒→毫秒的坑已修） |
| 工坊下载写盘 | ✅ `file_url` 支持 `Range`，1/4/8 线程实测耗时 29.9s / 11.9s / 14.1s，8 段拼接与原文件逐字节一致、VPK 魔数正确 |
| 分块下载（不依赖外网） | ✅ 本地 Range 服务 + 1 MB 合成 VPK，4 线程拼接逐字节一致；HTML 错误页被校验拦下并删除 |
| 下载队列 | ✅ 真实下载 `1424839258`（487 B，CDN 直链，3.7s）走完 入队→下载→落库 全流程，历史卡片显示来源/库/WORKSHOP；取消/重试/移除/清空都在 |
| 喷漆制作 | ✅ VTF 头（7.2 / 80 字节 / mip 链）、VMT 变量、三段式 VPK 打出来能被自家解析器读回（新增端到端测试） |
| VPK 工具 | ✅ 结构预览实测 `campaign_dead_air.vpk`：v1 / 2 个文件 / `addonimage.png` + `scripts/` |
| VPK 封包→拆包（真实 UI） | ✅ 界面里封 `materials/models/weapons/…` + `scripts/addoninfo.txt`（3 文件 / 134 B）→ 301 B 单文件 vpk → 再拆回来，三个文件逐字节一致 |
| 服务器浏览器（协议） | ✅ 本地 UDP 假 master + 假 A2S 服务器：请求带 `\appid\550`、响应解析、`0x41` 挑战重发全部通过 |
| 服务器浏览器（外网） | ⚠️ 本机 DNS 解析不了 `hl2master.steampowered.com`（os error 11001），界面给的是「解析域名失败，改用 ip:port 查询」而不是空白列表 |
| 一句话启动 / 直连 | ✅ 按钮已接好后端；`steam://rungameid/550` 与 `steam://connect/ip:port` 的拼接、地址缺端口时补 27015、非白名单协议被拦，都有单元测试（真实拉起 Steam 需用户自己点一次） |
| 字号缩放 | ✅ 90% / 100% / 112% / 125% 四档实测，125% 下无横向溢出、标题栏导航与卡片无裁切 |
| 三种显示方式 | ✅ 表格 / 大图 / 缩略图切换，选择持久化，重启后保持 |

> 抓不到真实 Steam 数据不代表链路没通：`workshop_resolve` 的失败路径（超时、`result != 1`、
> 代理格式错误）都实测过，成功路径的字段映射用 mock 数据做过类型校验。

## 待办 / 扩展点

- [ ] 删除 MOD、批量启用/禁用
- [ ] 拖拽导入 `.vpk` / 压缩包、拖拽调整加载顺序
- [ ] 工坊「已订阅列表」拉取（需要 Steam Web API key 或登录态）
- [x] 冲突检测（同名资源覆盖提示：路径索引 + CRC 比对，`conflict_job.rs` / `ConflictDrawer.vue`）
- [ ] 配置集（Profile）切换，对应多套 `addonlist.txt`
- [ ] i18n（界面已支持浅色/深色皮肤）
- [ ] `mods_scan` 结果缓存（按 mtime 跳过未变更的 vpk），大目录提速
- [ ] 自建库之间互相同步 / 迁移
- [ ] 服务器列表做收藏与历史，记住上次搜索到的地址（目前每次重新拉 master）

## 已知限制

- 目前只读取数据段内嵌（单文件）的 VPK；分卷 VPK 的 `_dir.vpk` 会解析出目录树，但读取分卷数据需同目录下的
  `pakXX_00N.vpk` 齐备。
- 未做图片缩略图缓存，封面每次进入视图都会重新从 VPK 读取（表格视图已改成串行排队加载，不会一次打几百个 IPC）。
- 只允许一个自建库（先跑通再加多库）。
- 工坊解析和下载都需要能访问 `api.steampowered.com` 与 `cdn.steamusercontent.com`；本机实测这条链路时通时断
  （同一接口一分钟内既有 200 也有超时），失败时按提示配置代理重试即可。
- 直链带时效（几十分钟到数小时），所以解析后应立即下载，不做长期缓存。
- 服务器浏览器的 UDP 走不了 HTTP 代理：被墙或 DNS 受限时，用「查询」直接填 `ip:port` 仍然可用。

## 开源协议

**MIT**，见 [`LICENSE`](LICENSE)。可以自由使用、修改、再分发，包括商用和闭源分发，
只需保留版权声明与许可声明。

前置条件都已经核对过：直接依赖全部是 MIT / Apache-2.0 / BSD，没有 GPL 传染；
唯一含第三方代码的 `src-tauri/src/compressonator.rs` 是 AMD Compressonator（MIT）的移植，
声明已写在 [`THIRD-PARTY-NOTICES.md`](THIRD-PARTY-NOTICES.md)。
VTFLib（LGPL）只作为兼容性参照，既不引用源码也不链接，不构成 LGPL 分发义务。

> 如果你更希望「改了必须开源」，可以把协议换成 GPL-3.0 / AGPL-3.0 —— 现在只有一位作者，
> 换的成本极低；一旦接受外部贡献再换，就需要逐个贡献者同意。

## 声明

本项目是**非官方**的第三方工具，与 Valve Corporation 无隶属或背书关系。
Left 4 Dead 2、Steam、Steam 创意工坊 是 Valve 的商标。
程序不含任何游戏本体或付费内容，只读写本机文件并调用公开接口。

README 与 `docs/` 截图里出现的 MOD 封面和名称，版权归各自作者，仅用于功能演示。
