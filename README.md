# 安全屋 SafeRoom

**L4D2 MOD 管理器** —— 把「装 MOD」从手工搬文件、改 `addonlist.txt`，变成点几下。
Windows 桌面应用，Rust + Tauri 2 + Vue 3 编写，装 MOD 的活全在本机完成。

- **不用 SteamCMD、不用登录 Steam**：工坊 MOD 走 CDN 直链多线程下载，粘个链接就行
- **库和游戏不混在一起**：MOD 原文件放自建库，`addons` 里只放链接或副本，启用状态一眼可见
- **顺序说了算**：加载优先级、合集整包上下移、多套「清单」随时切换与分享
- **出了问题能看见**：冲突检测、封面/元数据校验、下载后 SHA1 核对

| 首页 | MOD 库 |
| --- | --- |
| ![首页](docs/manual/01-home.png) | ![MOD 库](docs/manual/02-library-list.png) |

| 详情抽屉 | 工坊 |
| --- | --- |
| ![详情](docs/manual/05-detail.png) | ![工坊](docs/manual/06-workshop.png) |

| 下载 | 工具箱 |
| --- | --- |
| ![下载](docs/manual/07-downloads.png) | ![工具箱](docs/manual/08-toolbox-spray.png) |

## 能做什么

| 页面 | 内容 |
| --- | --- |
| **首页** | 游戏位置、当前库、MOD 统计、最近一次扫描耗时；新建/迁移库、一键启动游戏 |
| **MOD 库** | 表格 / 大图卡片 / 缩略图三种视图；搜索、标签筛选、排序；行内改名、调加载顺序；右键启用、校验、加入合集、加进清单、删除；详情抽屉看简介、标签、拆包分析 |
| **工坊** | 浏览工坊（搜索 + 标签要求/排除 + 排序）、粘贴链接解析、收藏列表；解析后一键入队下载 |
| **下载** | 队列（进行中 / 已完成 / 失败）、速度与剩余时间、取消重试移除；直连、代理、IP 优选三种出口 |
| **工具箱** | 喷漆制作（图片 → VTF + VMT → VPK）、VPK 拆包封包与结构预览、VTF 解析、自定义准星、SteamID 互转、服务器搜索与直连 |
| **设置** | 访问模式、外观（明暗/皮肤/字号/切页动画/封面填充）、显示与筛选、库、校验、代理、服务器、更新、调试、下载、流量、扩展、目录、启动参数、文件 |

外加：把 `.vpk` 从资源管理器**拖进窗口**即可入库；浏览器装配套脚本后，创意工坊页面会出现「使用 SAFEROOM 下载」按钮。

## 下载

当前最新版本：**1.0.0**（2027-01-01 发布）

| 程序 | 说明 | 下载 |
| --- | --- | --- |
| `SafeRoom.exe` | 主程序，单文件免安装 | [v1.0.0 / SafeRoom.exe](https://github.com/7rikka/SafeRoom/releases/download/v1.0.0/SafeRoom.exe) |
| `SafeRoomLink.exe` | 软链接子程序，与 `SafeRoom.exe` 放同一目录（「链接」模式用） | [link-v1.0.0 / SafeRoomLink.exe](https://github.com/7rikka/SafeRoom/releases/download/link-v1.0.0/SafeRoomLink.exe) |

- 发行版页面：[SafeRoom 1.0.0](https://github.com/7rikka/SafeRoom/releases/tag/v1.0.0) ｜ [SafeRoomLink 1.0.0](https://github.com/7rikka/SafeRoom/releases/tag/link-v1.0.0)
- SHA-256：`SafeRoom.exe` `3144602a3ec0f20094ae7446dbad9fd747aadb7d43e008ee0645c7e9aeadd365`；`SafeRoomLink.exe` `a258e0b0981643e1a29e03c362251ec3352b12d42d43f934862c644a2fc0b94e`
- 自动更新客户端读 [latest.json](latest.json)，版本记录以它为准。

## 安装

- **单文件版**：`SafeRoom.exe` 放到任意可写目录，双击即可运行，免安装。配置与下载记录默认保存在 `%APPDATA%\com.saferoom.app`。
- **便携版**：在 `SafeRoom.exe` 同目录新建一个名为 `portable` 的空文件，配置与下载记录改写到同目录的 `data\` 下，不碰 `%APPDATA%`。
- **软链接模式**：把 `SafeRoomLink.exe` 和 `SafeRoom.exe` 放同一目录，「库 → 安装方式」选「链接」时由它建符号链接，MOD 不复制进游戏目录；没有它时只能用复制。

系统要求：Windows 10/11 64 位；WebView2 运行时（Win10 1803 之后一般自带）。

## 从源码构建

```bash
npm install
npm run app          # 类型检查 + 前端构建 + Rust 编译 + 启动窗口
npm run desktop:build# 打安装包（NSIS / MSI）
```

需要 Node.js ≥ 18、Rust ≥ 1.77.2、MSVC 生成工具（VS 生成工具勾「使用 C++ 的桌面开发」）。
`npm run dev` 只跑前端，走演示数据，不需要 Rust。

## 文档

| 文档 | 给谁看 |
| --- | --- |
| [初次使用手册](docs/getting-started.md) | 第一次装：从下载到装好第一个 MOD，十分钟走完 |
| [完整使用手册](docs/user-manual.md) | 每个页面、每个设置项、常见问题与排错 |
| [开发说明](docs/dev-guide.md) | 改代码：目录结构、IPC 命令、关键实现取舍、验证记录 |
| [性能检测计划](docs/perf-plan.md) | 采集口径与阈值（40 项指标） |

## 协议与声明

**MIT**，见 [`LICENSE`](LICENSE)。可自由使用、修改、再分发（含商用与闭源），保留版权与许可声明即可。
第三方来源与「明确未引入」清单见 [`THIRD-PARTY-NOTICES.md`](THIRD-PARTY-NOTICES.md)。

本项目是**非官方**第三方工具，与 Valve Corporation 无隶属或背书关系；Left 4 Dead 2、Steam、
Steam 创意工坊是 Valve 的商标。程序不含游戏本体或付费内容，只读写本机文件并调用公开接口。
文档截图里的 MOD 封面与名称版权归各自作者，仅用于功能演示。
