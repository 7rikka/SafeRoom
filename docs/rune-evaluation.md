# SafeRoom × Rune 迁移可行性评估

> 评估分支：`spike/rune-eval`
> 评估日期：2026-12-23
> 评估对象：[anomalyco/rune](https://github.com/anomalyco/rune)（`dev` 分支，2026-12-23 查阅）
> 本地工具链：`rustc 1.99.1` / `cargo 1.99.1`（与 Rune 仓库声明的 1.99.x 一致）

## 1. 结论摘要

**技术上可行，且没有发现硬性阻断项；但这不是"迁移"，而是把 8.5 万行前端用 Rust 重写一遍。**

- Rune 是 Rust 原生 GPU 渲染 UI 框架，自带渲染器、文本/布局、弹簧动画、多窗口、托盘、原生菜单、文件对话框、剪贴板、拖放、IME、虚拟列表、图片/SVG/Canvas、系统毛玻璃等能力，基本覆盖 SafeRoom 目前用到的所有桌面交互。
- 唯一根本差异：**Rune 没有 WebView / HTML / CSS 引擎**。现有 Vue 模板、scoped CSS、Vue 响应式、Tauri 事件桥、`localStorage` 都要换成 Rune 的 `El` 构建器 + Rust 状态 + `Tx` 消息。
- 后端业务逻辑（约 7.3 万行 Rust）大部分可以原样保留，需要拆掉的是 Tauri 胶水层：226 个 `#[tauri::command]`、50 个引用 `tauri::` 的文件、126 处 emit/listen，以及托盘/通知/调试窗/单实例/深链/窗口装饰等约 2,500 行平台模块。
- 预估工作量：**单名熟练 Rust 开发者约 4–6 个月达到功能对等**（不含 1–2 周 PoC）。其中前端重写占大头，后端解耦约 3–5 周。
- 主要风险不在"能不能做"，而在 Rune 处于 **pre-release**（只能锁 git rev、无稳定 API、不接受 PR、文档以示例为主）以及 Windows 上的细节验证（IME、托盘弹窗、毛玻璃、打包更新）。

**建议**：先做 1–2 周 PoC（见第 10 节决策门），用真实 SafeRoom 场景验证 Windows 上的关键路径；PoC 通过再决定是否立项。若目标只是"降内存 / 提帧率"，优先继续优化现有 Tauri 方案；若是战略上要去掉 WebView2、统一 Rust 技术栈，Rune 是当前最合适的候选之一。

## 2. 现状盘点（SafeRoom）

### 2.1 前端规模

| 项目 | 数量 |
|---|---:|
| `src/` 总行数 | 85,425 |
| `.vue` | 65,982 行（模板 8,611 / 脚本 23,903 / 样式 27,569） |
| `.ts` | 17,905 行 |
| `.css` | 1,538 行 |
| 视图（`src/views/*.vue`） | 27,236 行（`ToolboxView` 8,175、`SettingsView` 6,595、`WorkshopView` 3,414、`LibraryView` 3,097 等） |
| 组件（`src/components/*.vue`） | 37,271 行（61 个组件，最大的 `ModDetailDrawer` 3,193、`ModListsDialog` 3,040、`QcDialog` 2,176、`ConflictDrawer` 2,131） |

前端特点：

- 纯手写组件，没有引入 UI 库 / 图表库；图标是 `Icon.vue` + SVG path（唯一 `v-html` 之一），二维码也是 `v-html` 塞 SVG。
- 4 个 HTML 入口：主界面、托盘菜单 `tray.html`、系统通知 `notify.html`、调试控制台 `debug.html`，对应 4 个 Tauri 窗口。
- 视觉：两套皮肤（留白 / 雾璃），雾璃大量使用 `backdrop-filter` 毛玻璃；240 处 `<Transition>` / CSS transition 动效；4 档字号缩放；自定义标题栏与窗口控制按钮。
- 浏览器 API 依赖：`localStorage` 55 处、`navigator.clipboard` 7 处、`ResizeObserver` 27 处、`IntersectionObserver` 7 处、`requestAnimationFrame` 22 处、`document.*` 90 处、`window.*` 195 处；`<canvas>` 出现在 5 个文件（VTF 预览、帧选择、二维码等）。
- 富文本：Steam 简介走自研 `SteamDesc.vue` / `bbcode.ts` 文本渲染，不使用 `v-html` 注入 HTML。
- Tauri 桥：约 219 处 `invoke` / `listen` / `emit`；事件监听 15+ 处。

### 2.2 后端规模

| 项目 | 数量 |
|---|---:|
| `src-tauri/src` | 104 个 `.rs`，72,643 行 |
| `#[tauri::command]` | 226 个 |
| 引用 `tauri::` 的文件 | 50 个 |
| 后端 `emit` / `listen` 相关行 | 126 处 |
| 平台/窗口相关模块 | `tray.rs` 425、`notify.rs` 406、`deeplink.rs` 765、`update.rs` 479、`window_state.rs` 136、`single_instance.rs` 129、`memory.rs` 90、`debug_window.rs` 45、`window_chrome.rs` 38 |

后端业务核心（`l4d2/`、`workshop.rs`、`downloads.rs`、`vtf.rs`、`qc.rs`、`content_tags.rs`、`steam_*`、`net*` 等）与 Tauri 耦合很浅，大部分是纯 Rust 逻辑，可以直接复用；需要改的是命令包装、事件推送、窗口/托盘/对话框/更新等壳层。

## 3. Rune 能力核对（基于其 README / `lib.rs` / `examples`）

已确认具备：

- **平台**：macOS / Windows / Linux / iOS / Android / Web。Windows 有预编译 DXBC shader、IMM32 IME（含 reconversion）、UI Automation、通知区图标、Mica/Acrylic（`windows-system-material`）、非激活 overlay 窗口。
- **窗口**：多窗口、共享状态副窗口（`App::shared_window`）、无边框/自定义标题栏（`Titlebar`/`Chrome`）、单实例（`App::single_instance`）、深链/打开文件（`on_open_url`/`on_open_files`）、窗口几何恢复（`on_placement`）、后台常驻（`windowless`/`keep_running`）。
- **系统集成**：托盘（`App::tray`，图标/菜单/勾选项）、原生菜单栏（`App::menu`）、弹出菜单（`Tx::popup_menu`）、文件对话框（`native-file-dialog`）、消息对话框（`MessageDialog`）、剪贴板（纯文本/HTML/图片，`clipboard` 模块）、拖入/拖出文件（`on_drop_files` / `drag_out`）、通知（`rune-notify`）、开机启动、凭据存储、全局快捷键。
- **UI 能力**：Flexbox / CSS Grid / Block 布局、自研文本（Parley 塑形、CJK 分词、富文本/可选中文本）、`text_input` 单行/多行/富文本、虚拟列表 `virtual_rows` / `virtual_items`、图片解码与 `Pixels` 动态像素、SVG 栅格化、Canvas/Shape 矢量绘制、弹簧动画与 `Transition` 退场保持、`backdrop_blur` 与系统材质、主题 token、无障碍（Windows UI Automation）。
- **开发/测试**：无头运行（`--snap` 出 PNG、`--tree` 导出元素树、`--script` 脚本输入驱动、`--video` 录屏）、`App::headless_runtime` 单测、`rune dev` 热补丁。
- **许可与依赖**：MIT；`rune = { git = "https://github.com/anomalyco/rune", rev = "<dev rev>" }`；零 vendored crate，不需要 `[patch.crates-io]`。

明确限制 / 不确定项：

- **pre-release**：只能锁 `dev` 的具体 rev，没有稳定 semver；API 仍在快速变化；不接受 PR（只收 issue）。
- **没有通用 WebView / HTML 引擎**：只有静态 HTML 子集和富文本，不提供浏览器 DOM/CSS 渲染。
- **文档与生态薄**：主要靠 `examples/` 和 crate 源码；遇到问题基本只能读源码或等上游。
- **Windows 细节需实测**：托盘弹出菜单定位、IME 在模态/浮层里的表现、中文字体回退、毛玻璃性能、高 DPI、多显示器。
- **打包/更新**：Rune 提供 `rune bundle` / `rune-update`，但和现有 NSIS/MSI、`latest.json` 更新链路的对接需要自己验证。
- **构建成本**：工作区有大量细粒度 crate，冷编译时间长；需要固定工具链（1.99.x）。
- 无 Vulkan 时回退 CPU 绘制（`CpuPainter`），需确认目标 Windows 机器的 GPU 兼容性。

## 4. 能力映射矩阵

图例：✅ 可直接实现；🔧 需要重写/适配；⚠️ 可行但有风险或体验差异；❌ 无对应能力，需要替代方案。

| 现有能力 | 现在怎么做 | Rune 方案 | 结论 |
|---|---|---|---|
| 主窗口 / 无边框标题栏 / 拖拽缩放 | Tauri window + 自绘 `TitleBar.vue` | `WindowSpec` + `Titlebar`/`Chrome` 或自绘标题栏 + `window_resize` 边角 | ✅ |
| 4 个窗口（主 / 托盘菜单 / 通知 / 调试） | 4 个 `WebviewWindowBuilder` | `run_windows` / `open_window` / `App::shared_window`；托盘菜单可改原生 `Tray` 菜单或自绘弹窗 | ✅ / 🔧 |
| 系统托盘 | `TrayIconBuilder` + 自绘 HTML 菜单窗口 | `App::tray` + `TrayItem`，或保留自绘弹窗 | ✅ |
| 系统通知 | 自建 `notify.html` 窗口 | `rune_notify::post` 或自建窗口 | ✅ |
| 自定义标题栏/主题/皮肤/明暗/4 档字号 | CSS 变量 + `data-skin` | 主题 token + 状态切换 + 字号缩放 token/根缩放 | 🔧 |
| 雾璃毛玻璃（大量 `backdrop-filter`） | CSS `backdrop-filter` | `El::backdrop_blur`、`WindowBackdrop`、`system_material`（Windows 为 Mica/Acrylic） | ⚠️ 需做视觉与性能调优 |
| 过渡/弹簧动效（240 处） | CSS transition / `<Transition>` | `motion` / `Spring` / `Transition`（keyed 退场保持） | 🔧 机械重写 |
| 列表/网格虚拟化 | `useGridWindow` + IntersectionObserver | `virtual_rows` / `virtual_items` + `on_visible` | ✅ 更省事 |
| 详情抽屉/对话框/浮层 | Vue 组件 + `position: fixed` | 状态驱动挂载 + `El::modal` / overlay 层；无头测试可断言 | 🔧 |
| 右键菜单/下拉菜单 | 自绘 `ContextMenu.vue` | `Tx::popup_menu` 原生弹出菜单，或自绘浮层 | ✅ |
| 文本输入/搜索/中文输入 | `<input>` + IME（WebView2） | `text_input` + Windows IMM32 IME | ✅（需 PoC 验证中文输入） |
| 富文本简介（BBCode/链接/表情） | `SteamDesc.vue` 自解析 + 文本组件 | 自研解析保留，渲染用 `rich`/文本 span；`bbcode.ts` 逻辑可翻成 Rust | 🔧 |
| 外部链接打开 | Tauri opener/plugin | `open_url` / `Tx::open_url` | ✅ |
| 图片封面/缩略图/预览 | `<img>` + `asset:` 协议 / base64 | `ImageCache::load_scaled`、`Image`、`Pixels`；后端已做缩略图缓存，可直接给路径/字节 | ✅ |
| VTF 预览 / 帧选择 Canvas | `<canvas>` 2D 绘制 | 后端 `vtf.rs` 解码为 RGBA → `Pixels` / `Image`；绘制用 `canvas`/`Shape` | ✅ 甚至更顺 |
| SVG 图标（`Icon.vue`） | 内联 SVG path | `rune-svg` / `Shape::fill_svg` / 预栅格化图标缓存 | 🔧 |
| 二维码（`qrcode-generator` + `v-html`） | 生成 SVG 字符串 | Rust `qrcode` crate 生成矩阵 → `Shape` 或 SVG 栅格 | ✅ |
| 拖放导入文件 | Tauri webview drag-drop 事件 | `El::on_drop_files` / `accepts_drag` | ✅（需实测） |
| 文件/保存对话框 | `tauri-plugin-dialog` | `file_dialog`（`native-file-dialog`） | ✅ |
| 剪贴板复制 | `navigator.clipboard` | `clipboard` / `Tx::copy` | ✅ |
| 本地存储（`localStorage` 55 处） | 浏览器存储 | 改为 Rust 状态 + JSON 持久化（后端已有 `settings.rs` 可承接） | 🔧 |
| 事件总线（invoke/listen/emit 219 处） | Tauri IPC | `Cx`/`Tx` + `AppHandle::update_if` / 通道 / `Latest`；长任务用后台线程 + 帧驱动 | 🔧 架构改造 |
| FPS / 进程性能面板 | rAF 计数 + 后端进程树 | Rune 帧统计 + 后端去掉 WebView2 进程统计；或保留后端采样 | 🔧 |
| 单实例 / 深链 / 开机启动 | Tauri 插件 + 自研 | `App::single_instance`、`on_open_url`、`login_item` | ✅ |
| 自动更新 | 自研 `update.rs` + `latest.json` | 保留下载/校验逻辑，触发与安装用 Rune 能力或自研；需验证打包链路 | ⚠️ |
| 打包（NSIS/MSI） | `tauri build` | `cargo build` + 现有 NSIS/MSI 脚本改造（或 `rune bundle`，需验证 Windows） | ⚠️ |
| WebView2 内存优化 | `ICoreWebView2_19::SetMemoryUsageTargetLevel` | 整体不再需要；改为 Rune 自身空闲回收/内存策略 | ✅ 移除 |
| HTML/CSS 像素级还原 | 浏览器排版 | 无 CSS 引擎，需用 Rune 布局重写；复杂视觉效果要重新设计 | ⚠️ |

## 5. 能实现到什么程度

### 5.1 可以做到

- **功能对等**：主界面、库管理、详情抽屉、冲突检测、下载队列、工坊浏览、设置、工具箱、托盘、通知、调试窗口、多窗口、主题/皮肤、动效、虚拟列表、图片预览、VTF 检查器、二维码、拖放导入，全部有对应实现路径。
- **性能/体积收益**：去掉 WebView2 运行时与 `msedgewebview2.exe` 进程树，内存和启动开销预计明显下降；原生 GPU 渲染 + 虚拟列表在超大列表上更有优势。
- **技术栈统一**：前后端同为 Rust，共享类型与业务逻辑，不再维护 TS 类型镜像和 IPC 序列化；无头测试（PNG/元素树/脚本输入）反而比 WebView E2E 更可控。
- **可逐步替换**：业务核心可以继续作为库复用，新 UI 可以按页面/模块渐进迁移，不必一次性推倒。

### 5.2 会有差异或变难的部分

- **视觉还原不是 1:1**：现有 27,569 行 scoped CSS 里大量依赖浏览器特性（复杂选择器、伪元素、`backdrop-filter` 层叠、自定义滚动条、CSS 动画）。Rune 能做同样的布局和效果，但需要用 Rune 的 API 重新表达，部分细节（阴影、圆角裁切、滚动条、hover 态）视觉上会有差异，需要重新验收。
- **毛玻璃与动效性能**：Rune 支持 `backdrop_blur`/系统材质/弹簧动画，但雾璃皮肤多层模糊 + 大窗口 + 高频滚动在 Windows 上的帧率必须实测。
- **富文本能力**：Steam 简介目前是自研文本渲染，迁移可行；如果未来要渲染任意 HTML，Rune 没有 WebView，需要自己解析或限制能力。
- **输入与 IME**：Rune 有 Windows IMM32 IME，但中文输入、候选窗定位、多行编辑、快捷键与模态浮层的组合需要 PoC 验证。
- **生态与长期维护**：Rune pre-release、API 变动、只收 issue；锁定 rev 意味着升级要自己评估 breaking change，遇到 bug 可能只能等上游或自己 fork 修。
- **打包与更新**：NSIS/MSI、自动更新、代码签名需要重新接；`rune bundle` 在 Windows 上的成熟度未验证。

### 5.3 无法直接实现（需要替代方案）

- **内嵌任意网页 / HTML 渲染**：没有通用 WebView。SafeRoom 目前不依赖这个能力，唯一接近的是二维码 SVG 和图标 SVG，都可以用 `Shape` / `rune-svg` 替代。
- **直接复用 Vue 组件与 CSS**：没有模板/CSS 兼容层，必须重写。
- **Tauri 插件生态**：dialog/opener/updater 等直接用 Rune 或 Rust crate 替代。

## 6. 建议架构（如果立项）

```
src-tauri/                # 保留现有后端核心，逐步拆出 Tauri 依赖
  crates/
    saferoom-core/        # l4d2、workshop、downloads、vtf、qc、content_tags…（纯 Rust）
    saferoom-steam/       # steam_*、本地 Steam 读取
    saferoom-net/         # 下载、加速、CDN、更新校验
    saferoom-app/         # 新：应用状态、任务队列、事件通道（不依赖 Tauri）
    saferoom-ui/          # 新：Rune 应用（窗口、页面、组件、主题、动效）
```

要点：

- 把 226 个 `#[tauri::command]` 改成 `saferoom-app` 的普通异步方法/消息接口；UI 通过 `Cx`/`Tx` 发消息，后台任务用线程 + `AppHandle::update_if` 回推，避免在 UI 线程做 IO。
- 页面状态尽量用 `Tracked` / `Selector` / `Live<T>`：滚动、进度、音频/下载进度走 `Live` 或节流更新，避免整页重建。
- 图片统一走 `ImageCache` + 后端缩略图缓存（现有 `thumbs.rs` 可直接复用）。
- 字体：统一走 Rune 文本系统，保留 4 档字号缩放 token；中文字体族在启动时注册/回退。
- 测试：用 Rune headless（`--snap`/`--tree`/`--script`）给核心页面做截图与交互回归，替代现有 WebView 测试。

一个 `ModCard` 在 Rune 里的大致形态（示意，非最终代码）：

```rust
fn mod_card(mod_: &ModView, tx: &Tx) -> El {
    col()
        .key(&mod_.file)
        .radius(12.0)
        .fill(tok::card())
        .p(12.0)
        .gap(8.0)
        .on_press(move |s: &mut State| s.open_detail(&mod_.file))
        .child(
            image(&mod_.cover)
                .w_full()
                .h(120.0)
                .radius(8.0)
                .fit(SurfaceFit::Cover),
        )
        .child(text(&mod_.title).font(type_::BODY).truncate())
        .child(
            row().gap(4.0).children(
                mod_.content_tags.iter().take(3).map(|t| {
                    text(t).font(type_::CAPTION).color(tok::muted())
                }),
            ),
        )
}
```

## 7. 分阶段路线与工作量

| 阶段 | 内容 | 预估 | 退出标准 |
|---|---|---:|---|
| P0 PoC | Windows 上跑通 Rune：中文 IME 输入、无边框标题栏 + 托盘 + 自绘/原生菜单、毛玻璃、虚拟网格 1000 条、图片解码、拖放、文件对话框；测启动/内存/帧率；验证打包 | 1–2 周 | 关键路径全部跑通，数据可接受 |
| P1 壳与基础设施 | 拆 `saferoom-app` 状态层；主题/皮肤/字号；设置持久化；主窗口导航；库扫描列表接入 | 3–4 周 | 库页可浏览/搜索/筛选，数据来自真实后端 |
| P2 核心页面 | 库详情抽屉、标签筛选、冲突抽屉、质检、下载页、导入流程 | 4–6 周 | 日常主流程可用 |
| P3 重页面 | 工具箱（8.2k 行）、设置（6.6k 行）、工坊（3.4k 行）、各类对话框/工具 | 6–10 周 | 功能对齐 |
| P4 平台与发布 | 托盘/通知/调试窗/深链/单实例/更新/安装包/性能回归/无头测试 | 3–4 周 | 可替换 master 发布 |
| 合计 | 单人熟练 Rust | **约 4–6 个月** | |

说明：P1–P3 是重写量最大的部分，实际取决于视觉还原标准（"能用"与"像素级一致"差 1.5–2 倍）。两人并行可压缩到约 3 个月，但需要先完成 P1 的架构与组件规范。

## 8. 风险与缓解

| 风险 | 影响 | 缓解 |
|---|---|---|
| Rune pre-release / API 变动 | 升级成本、偶发 bug | 锁 rev；把 Rune 用法封装在 `saferoom-ui` 内；保留 Tauri 分支作为回退 |
| Windows 平台细节（IME/托盘/毛玻璃/高 DPI） | 体验回退 | P0 必须用真实 Windows 机器逐项验证，不通过就不立项 |
| 85k 行前端重写 | 周期长、回归多 | 先写通用组件库（Button/Input/Dialog/Drawer/Table/VirtualGrid/Toast/Tag）；页面按优先级分批迁移 |
| CSS 视觉差异 | 用户感知明显 | 提前定设计 token 与验收基线；用无头截图对比 |
| 打包/更新链路 | 发布受阻 | P0 同步验证 NSIS/MSI、签名、自动更新；必要时保留外部安装器 |
| 生态/文档不足 | 排障慢 | 阅读 `examples/` 与源码；把问题沉淀到内部文档；必要时 fork 打补丁 |
| 单点依赖 | 上游停更风险 | MIT 许可可 fork；核心逻辑与 UI 分层，降低绑定 |

## 9. 备选方案

1. **保持 Tauri + Vue**：继续优化 WebView2（内存档位、虚拟化、减少 `backdrop-filter` 层数、按需加载页面），风险最低，但无法彻底去掉 WebView2 开销。
2. **Tauri 2 + 原生壳替换部分窗口**：例如托盘/通知/调试窗口改用 Rust 原生窗口，主界面仍用 Vue。改动小但收益有限，且要维护两套 UI 栈。
3. **Rune 全量重写**（本评估对象）：收益最大，周期与风险也最大。
4. **Rune 只做新工具/独立小应用**：先用 Rune 写一个独立工具（如 VTF/VPK 查看器）验证团队熟悉度与 Windows 稳定性，再决定是否迁移主程序。

## 10. 决策门（PoC 验收清单）

立项前用 1–2 周在 `spike/rune-eval` 上做一个最小 SafeRoom 原型，至少验证：

- [ ] Windows 10/11 上 Rune 窗口正常启动，中文字体渲染正常，无 GPU 驱动时能回退。
- [ ] `text_input` 中文输入法可用（候选窗位置、多行、快捷键、焦点切换）。
- [ ] 无边框窗口 + 自定义标题栏 + 最小化/最大化/关闭 + 窗口拖拽缩放正常。
- [ ] 系统托盘图标与菜单可用；通知可弹出；多窗口可独立开关。
- [ ] 雾璃皮肤 `backdrop_blur` 在大窗口滚动时帧率可接受（目标不低于现有 60fps 体验）。
- [ ] 虚拟网格 1000+ MOD 卡片滚动流畅，封面图片解码/缓存不卡顿。
- [ ] 拖放文件导入、文件对话框、剪贴板复制可用。
- [ ] 能读取现有后端数据（先直接读 `meta.json` / 复用 `l4d2` 模块），显示真实 MOD 列表与详情。
- [ ] 能产出可安装的 Windows 包（NSIS 或 MSI），并跑通一次更新检查。
- [ ] 冷启动时间、常驻内存、包体积相对 Tauri 版本的实测对比。

**建议**：PoC 全部通过再立项；若托盘/IME/毛玻璃/打包任一关键项失败，留在 Tauri 路线更稳妥。

## 11. 参考资料

- Rune 仓库：<https://github.com/anomalyco/rune>
- Rune crate README：<https://github.com/anomalyco/rune/blob/dev/crates/rune/README.md>
- Rune 示例索引：<https://github.com/anomalyco/rune/blob/dev/examples/README.md>
- 从 React / Electron 迁移说明：`REACT.md`、`ELECTRON.md`
- Rune 组件库：`rune-kit` / <https://anoma.ly/rune/components/>

## 12. 补充对比：改用 egui 会怎样

> 以下为 2026-12-23 对 [emilk/egui](https://github.com/emilk/egui) 的核对结论。egui 是纯 Rust **即时模式** GUI 库，`eframe` 是官方应用框架（`egui-winit` + `egui-glow` / `egui-wgpu`）。

### 12.1 结论

**egui 同样能实现 SafeRoom 的功能对等，而且工程风险明显低于 Rune；代价是视觉还原和"现代精致感"要自己补，毛玻璃没有现成方案。**

- 论"能不能做"：能。多窗口（viewport）、托盘（`tray-icon`）、菜单（`muda`）、文件对话框（`rfd`）、剪贴板（`arboard` / 内置）、拖放（`raw.dropped_files`）、虚拟列表（`ScrollArea::show_rows` / `TableBuilder`）、图片（`egui_extras` / 自建 `TextureHandle`）、SVG（`resvg`）、Canvas 自绘（`Painter`）、中文输入（winit IME + `TextEdit`）、无障碍（AccessKit）、无头测试（`egui_kittest`）都有成熟方案。
- 论"好不好看"：egui 默认是工具/调试器风格，**样式系统不如 CSS 强大**，没有 Rune 那样的弹簧动画、`backdrop_blur` 和精细布局 DSL。想还原现在的留白/雾璃两套皮肤、卡片圆角阴影、层次分明的抽屉与动效，需要大量自定义绘制和主题封装。
- 论"风险"：egui 社区大、文档全、版本发布频繁（2026 年已到 0.36 线），但官方同样声明接口仍在变化、会有破坏性更新；不过比 Rune 的"锁 git rev + 只收 issue + 示例当文档"稳得多。
- 论"工作量"：同样要重写 8.5 万行前端，但 egui 对表格/表单/检查器类页面（SafeRoom 的工具箱、设置、冲突列表）更顺手，**功能对齐大概能比 Rune 快 20–30%**；若要求视觉高度还原，补自定义主题/动效/模糊的时间会把差距吃回去。

### 12.2 egui vs Rune 关键差异

| 维度 | egui / eframe | Rune | 对 SafeRoom 的影响 |
|---|---|---|---|
| 编程模型 | 即时模式：每帧重建 UI，状态自己持有 | 声明式 `El` 树 + `Tracked`/`Selector`/`Live`，带记忆化 | egui 写起来直接，但复杂页面状态借用较啰嗦；Rune 更接近 Vue 心智 |
| 成熟度/生态 | 多年积累、社区大、crate 多（`egui_extras`、`egui_dock`、`egui_plot`、`egui_commonmark`、`egui_kittest`…） | pre-release、示例为主、生态小、只收 issue | egui 排障和招人更容易 |
| 版本稳定性 | 0.x 频繁发布，有破坏性更新但有 changelog/文档 | 必须锁 `dev` 的 git rev，API 变动更快 | egui 明显更稳 |
| 布局能力 | 水平/垂直/网格/`ScrollArea`，没有 Flexbox/Grid 那套 | 自研布局，支持 Flexbox / CSS Grid / Block | SafeRoom 的复杂响应式布局 Rune 更省事 |
| 文本/中文 | 需自备 CJK 字体；基础排版够用，复杂塑形弱；`TextEdit` 支持 IME | Parley 塑形 + CJK 分词 + 富文本 + IMM32 IME | 两者都要 PoC 验证中文输入与字体回退；Rune 文本能力更强 |
| 动效 | `animate_bool_with_time` 等基础补间，弹簧要自己写 | 内置 `Spring`、`Transition`（退场保持）、`Live` 高频值 | Rune 更接近现有 CSS 过渡体验 |
| 毛玻璃/系统材质 | 无内置 `backdrop-filter`；整窗可用 `window-vibrancy` 开 Mica/Acrylic，面板级模糊要自研离屏+模糊 shader | 内置 `backdrop_blur`、`WindowBackdrop`、`system_material` | **雾璃皮肤是 egui 最大短板** |
| 自绘/Canvas | `Painter` 很成熟，画图表/VTF 像素很顺手 | `Shape` / `Path` / `canvas` / `Pixels` 也够用 | 平手 |
| 虚拟列表/表格 | `ScrollArea::show_rows`、`TableBuilder` 成熟 | `virtual_rows` / `virtual_items` | 平手 |
| 托盘/多窗口/对话框 | 需组合 `tray-icon`、`muda`、`rfd`、viewport 等多个 crate，自行胶水 | 框架内置 `App::tray`、`App::menu`、`open_window`、`file_dialog` | Rune 集成度更高；egui 组合也不难 |
| 无头测试 | `egui_kittest` 可做快照与交互测试 | 内置 `--snap`/`--tree`/`--script`/`--video` | Rune 工具链更完整，egui 够用 |
| 性能特征 | 空闲不重绘；交互/动画期间每帧重建 UI，复杂页面 CPU 略高；虚拟化后列表没问题 | 保留树 + 记忆化 + 脏区追踪，复杂页面更省 | 两者都远轻于 WebView2；egui 复杂页需注意拆分与缓存 |
| 包体/内存 | 小（几 MB～十几 MB），无 WebView2 | 小，无 WebView2 | 都满足去 WebView2 的目标 |
| 打包/更新 | `cargo build` + 现有 NSIS/MSI；`self_update` 等 crate | `rune bundle` / `rune-update`，Windows 链路需验证 | egui 更可控 |
| 许可 | MIT / Apache-2.0 | MIT | 都兼容 |

### 12.3 用 egui 的落地方式（若选它）

- 壳层：`eframe` + `egui-wgpu`（或 glow）；无边框窗口 + 自绘标题栏（`viewport().with_decorations(false)` + `Window::drag` 区域 + 自绘最小化/最大化/关闭）；托盘 `tray-icon`；原生菜单 `muda`；对话框 `rfd`；通知 `notify-rust`；单实例/深链用对应 crate 或保留现有 Rust 逻辑。
- 多窗口：主窗口 + 托盘菜单/通知/调试窗用 `show_viewport` 或独立 `eframe` 窗口；托盘菜单也可以直接用 `muda` 原生菜单，省掉 `TrayMenu.vue`。
- 组件层：先写一套内部 `ui/` 模块（主题 token、Button、Input、Tag、Card、Drawer、Modal、Toast、Table、VirtualGrid、Tooltip、ContextMenu），统一 `Visuals`/`Style`，否则每个页面各写一套会失控。
- 毛玻璃：两条路——(a) 接受降级：雾璃皮肤改为半透明深色面板 + 整窗 `window-vibrancy`（Mica/Acrylic），不做面板级模糊；(b) 自研：把内容渲染到离屏纹理，用 wgpu 做 backdrop blur 再合成，工作量不小，且要处理裁剪/圆角/滚动同步。
- 字体：启动时注册系统/内置中文字体（如 Noto Sans SC / 微软雅黑），按 4 档字号缩放 `TextStyle`；图标统一用 `egui-phosphor` 或预栅格化 SVG。
- 图片：后端继续产出缩略图缓存；前端用 `egui_extras` 的 image loader 或自己解码成 `ColorImage` → `TextureHandle`；VTF 直接后端解码 RGBA 上传纹理。
- 异步：GUI 线程绝不阻塞，后台任务用 channel + `ctx.request_repaint()` 回推，沿用 Rune 方案的 `saferoom-app` 状态层。
- 测试：`egui_kittest` 做核心页面快照与交互回归；性能上对长列表用 `show_rows`，避免把上万行一次性塞进 `ScrollArea`。

### 12.4 选型建议

| 如果更看重… | 建议 |
|---|---|
| 尽快功能对齐、工程稳妥、生态与文档、表格/表单类工具页 | **egui**（风险最低的纯 Rust 方案） |
| 还原现有精致视觉（雾璃毛玻璃、弹簧动效、复杂响应式布局）、统一现代 UI 组件 | **Rune**（更贴合设计，但要接受 pre-release 风险） |
| 不想冒重写风险，只想降内存/去 WebView2 依赖 | 先做 egui PoC；仍不满意再考虑 Rune 或继续优化 Tauri |

**对 SafeRoom 的具体判断**：SafeRoom 的页面以「列表 + 抽屉 + 表格 + 表单 + 工具检查器」为主，egui 的 `TableBuilder` / `show_rows` / `Painter` 很合适，功能迁移阻力比 Rune 小；真正的短板是雾璃皮肤的面板级毛玻璃和整体视觉还原。如果团队接受「先功能对等、视觉逐步打磨」或接受毛玻璃降级为整窗 Mica/Acrylic，**egui 是比 Rune 更稳的落地方案**；如果视觉还原是硬指标，Rune 的现成能力更接近目标。无论选哪个，都建议先用 1–2 周 PoC 验证中文输入、托盘、虚拟列表、图片/ VTF 预览和打包更新。
