# 安全屋 SafeRoom · Rune 版（`rune-version` 分支）

**L4D2 MOD 管理器** —— 把「装 MOD」从手工搬文件、改 `addonlist.txt`，变成点几下。

本分支是 **Rune 原生 GPU 渲染实现**，与 `master` 分支（Tauri 2 + Vue 3 + WebView2）完全分离：
不含 `src-tauri/`、不含 Vue 前端、不依赖 Node.js / WebView2，全部界面与逻辑用 Rust 写在 `rune-poc/` 中。
两套实现的数据目录与配置格式保持兼容，可以在同一台机器上切换使用。

## 从源码构建

需要 Rust 工具链与 Windows 10/11 64 位（图标嵌入使用 Windows SDK 的 `rc.exe`，缺失时自动跳过，不影响编译）：

```bash
cargo run --manifest-path rune-poc/Cargo.toml
```

Rune 处于 pre-release，API 变动频繁，`rune-poc/Cargo.toml` 锁定了上游 `anomalyco/rune` dev 分支的具体 rev，
首次构建会由 Cargo 拉取该 rev。

**本机使用本地 Rune 源码调试**：在 `rune-poc/.cargo/config.toml`（已被 `.gitignore` 忽略）中添加：

```toml
[patch."https://github.com/anomalyco/rune"]
rune = { path = "D:/你的路径/rune/crates/rune" }
rune-kit = { path = "D:/你的路径/rune/crates/rune-kit" }
```

这样无需改动被跟踪的文件，也不会把本机绝对路径提交进仓库。

## 目录说明

| 路径 | 内容 |
| --- | --- |
| `rune-poc/` | Rune 版全部 Rust 源码、资源与 `Cargo.toml` |
| `docs/rune-evaluation.md` | 迁移可行性评估（为何做这个版本、与主线差异、风险） |
| `docs/`、`md/`、`report/`、`tools/`、`demo/`、`extension/`、`server-api/` | 与主线共用的设计文档、数据格式说明、测试夹具与工具 |

## 与主线分支的关系

- `master`：Tauri 2 + Vue 3 正式版，含 SMX 反编译等全部功能。
- `rune-version`：本分支，纯 Rust / Rune 重写版，不含 Tauri 与 WebView。
- 拆分前的完整历史（含 Tauri/Vue 与当前进度）已打备份 tag `rune-poc-before-split`，可随时回看或检出。

## 协议与声明

**MIT**，见 [`LICENSE`](LICENSE)。第三方来源与「明确未引入」清单见 [`THIRD-PARTY-NOTICES.md`](THIRD-PARTY-NOTICES.md)。

本项目是**非官方**第三方工具，与 Valve Corporation 无隶属或背书关系；Left 4 Dead 2、Steam、
Steam 创意工坊是 Valve 的商标。程序不含游戏本体或付费内容，只读写本机文件并调用公开接口。
