# 第三方声明

本仓库整体以 MIT 协议发布（见 `LICENSE`）。运行时依赖几乎全部是宽松协议（MIT / Apache-2.0 / BSD），
本文件只列**需要在本仓库内保留声明**的部分，以及法律上容易被误会的几项。

完整依赖树见 `src-tauri/Cargo.lock` 与 `package-lock.json`。

---

## 1. 含第三方代码的源文件

### `src-tauri/src/compressonator.rs`

BC1 / BC3 块编码器的 Rust 移植，源自 AMD Compressonator 3.2（tag `v3.2.4691`）的
`cmp_core` 标量编码路径 `CompressRGBBlockX` / `Refine` / `RampSrchW`，
目标是让本程序生成的 DXT 数据与 VTFLib 自带 `Compressonator_MT.lib` 逐字节一致。

上游许可为 MIT，原文如下（取自 `GPUOpen-Tools/compressonator` 的 `license/corelicense.txt`）：

```
Copyright (c) 2024 Advanced Micro Devices, Inc. All rights reserved.

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files(the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and / or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions :

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT.IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

### `src-tauri/src/l4d2/vpk*.rs`、`src-tauri/src/vtf.rs`、`src-tauri/src/spray.rs`

VPK / VTF 的读写按 Valve 公开的格式规范自行实现，没有引入 Valve 的源码或 SDK。
`vpk.rs` 的文件名编解码刻意对齐官方 `vpk.exe`（按系统 ANSI 代码页），属于对**行为**的兼容，
不是对代码的复制。

---

## 2. 明确没有引入的东西

| 项目 | 情况 |
|---|---|
| **VTFLib**（`Jordon87/VTFLib`，上游为 LGPL-2.1） | 仅作为**兼容性参照**：对齐它的调用参数取值、并用它产出的 VTF 做黄金数据比对。未复制其源码、未链接其库、未分发其二进制，因此本项目不承担 LGPL 的分发义务。若今后要引入其代码，本项目需整体改为 LGPL 兼容协议。 |
| **Compressonator_MT.lib**（预编译二进制） | 未链接、未分发。压缩是纯 Rust 实现，报告 `report/VTFEdit产物字节一致性分析-2026-11-23.md` 里说明了为什么不上 FFI。 |
| **Steamworks SDK** | 未使用。工坊解析与下载全部走 HTTP 接口 + CDN 直链。 |
| **UnRAR / RARLAB 代码** | 未使用。rar 交给系统自带的 `bsdtar`（libarchive）处理，不随包分发。 |
| **WebView2 运行时** | 不随包分发，用系统/微软官方安装的运行时。 |
| **字体** | 界面只用系统字体，仓库与安装包内都没有字体文件。 |
| **游戏资源** | 不含任何 L4D2 原始资源。`src-tauri/src/**/tests` 里的样本是自造的，或运行时从用户本机读取。 |

---

## 3. 运行时依赖

主要直接依赖（均为宽松协议，可商用、可闭源再分发）：

| 依赖 | 协议 |
|---|---|
| `tauri` / `@tauri-apps/api` / `@tauri-apps/plugin-dialog` / `tauri-plugin-dialog` | MIT OR Apache-2.0 |
| `vue` | MIT |
| `image` | MIT OR Apache-2.0 |
| `ureq` | MIT OR Apache-2.0 |
| `zip` | MIT |
| `sevenz-rust` | MIT |
| `trash` | MIT |
| `sha2` | MIT OR Apache-2.0 |
| `serde` / `serde_json` | MIT OR Apache-2.0 |
| `thiserror` | MIT OR Apache-2.0 |
| `base64` | MIT OR Apache-2.0 |
| `windows` / `winreg` | MIT OR Apache-2.0 |
| `jsqr` | Apache-2.0 |
| `qrcode-generator` | MIT |

`package.json` / `Cargo.toml` 之外的传递依赖同理，逐条以 lock 文件为准。
发布二进制时若需附完整许可文本，可用 `cargo about` 或 `cargo-license` 生成后一并打包。

---

## 4. 商标与免责

- **Left 4 Dead 2**、**Steam**、**Steam 创意工坊** 是 Valve Corporation 的商标。
  本项目是**非官方**的第三方工具，与 Valve 无隶属、赞助或背书关系。
- 程序只读写用户本机的文件、调用 Valve 的公开 HTTP 接口；不破解、不绕过任何 DRM，
  不分发游戏本体或付费内容。
- README 与 `docs/` 里的截图是程序界面实拍，其中出现的 MOD 封面、MOD 名称、作者名
  版权归各自的 MOD 作者所有，仅用于说明功能。
- 使用本程序造成的存档损坏、MOD 丢失、账号风险等，由使用者自行承担；
  软件按 MIT 协议「AS IS」提供，不附带任何担保。
