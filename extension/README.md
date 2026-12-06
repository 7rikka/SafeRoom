# Saferoom 创意工坊下载助手（浏览器扩展）

在 L4D2 创意工坊的**物品页**与**合集页**的操作按钮栏添加绿色按钮，点击后跳转 `saferoom://item/<物品ID>` 或 `saferoom://list/<合集ID>`，拉起本机的 Saferoom 应用并把内容加进下载队列。

- 物品页：`/sharedfiles/filedetails/?id=...` → 按钮 **「使用SAFEROOM下载」**
- 合集页：`/workshop/filedetails/?id=...` → 顶部按钮 **「使用SAFEROOM下载合集」**，并且列表中**每个条目**的「+」订阅按钮左侧都会出现 **「使用SAFEROOM下载」**

## 安装（Chrome / Edge 均适用）

1. 打开浏览器扩展管理页：
   - Chrome：`chrome://extensions`
   - Edge：`edge://extensions`
2. 打开右上角（Edge 在左侧栏）的 **开发者模式**。
3. 点击 **加载已解压的扩展程序**，选择本目录（项目里的 `extension/`）。
4. 访问下列页面验证：
   - 物品页：`https://steamcommunity.com/sharedfiles/filedetails/?id=2927231410`
   - 合集页：`https://steamcommunity.com/workshop/filedetails/?id=2927240371`
   
   按钮会出现在「点赞/收藏/分享/添加到合集/举报」那一排的最右侧。

## 协议链接格式

`content.js` 顶部有两个模板常量，`{ID}` 会被替换为创意工坊 ID：

```js
// 单个物品（含合集列表里的每个条目）：saferoom://item/2927231410
const PROTOCOL_ITEM = "saferoom://item/{ID}";

// 合集整体：saferoom://list/2927240371
const PROTOCOL_LIST = "saferoom://list/{ID}";
```

- 物品页的主按钮、以及合集页里每个条目的小按钮 → 走 `PROTOCOL_ITEM`
- 合集页顶部的「使用SAFEROOM下载合集」主按钮 → 走 `PROTOCOL_LIST`

修改后在扩展管理页点击该扩展的 **刷新（↻）** 按钮，再刷新创意工坊页面即可生效。

## 本机协议注册（一般无需手动处理）

Saferoom 应用**每次启动都会把 `saferoom://` 注册到当前用户**（`HKCU\Software\Classes\saferoom`，不需要管理员），指向正在运行的那个 exe。所以正常流程只要两步：

1. 先启动一次 Saferoom（注册在这一步完成）；
2. 再回浏览器点按钮。

按钮仍然拉不起应用时，去应用里 **设置 → 浏览器扩展联动** 看「协议注册」那一行：显示「未注册」或路径不对，点「重新注册」即可。也可以用下面的 `.reg` 手动兜底（把路径换成实际 exe）：

```reg
Windows Registry Editor Version 5.00

[HKEY_CURRENT_USER\Software\Classes\saferoom]
@="URL:saferoom Protocol"
"URL Protocol"=""

[HKEY_CURRENT_USER\Software\Classes\saferoom\DefaultIcon]
@="\"C:\\Path\\To\\SafeRoom.exe\",0"

[HKEY_CURRENT_USER\Software\Classes\saferoom\shell\open\command]
@="\"C:\\Path\\To\\SafeRoom.exe\" \"%1\""
```

- `"%1"` 会接收完整的 `saferoom://xxx` 链接，应用内部解析出创意工坊 ID。
- 首次点击按钮时，浏览器会弹出「打开 SafeRoom？」确认框，勾选「始终允许」后不再提示。

## 应用收到链接之后

- 应用**已经在跑**：新拉起的进程通过本机回环（一次性 token 校验）把链接转给已有窗口，然后立刻退出——
  不会开第二个窗口，也不会出现两个进程抢同一个下载队列。
- 应用**没在跑**：直接开窗，链接在启动阶段就入队。
- 两种情况都会把窗口拎到前台、切到「下载」页、弹出「已加入下载队列：<标题>」，
  标题先占位（`工坊物品 <ID>`），几百毫秒后由后台解析成真实名称（能拿到中文名就用中文名），封面一并补上。
- 还没建过 MOD 库时不会静默失败：会明确提示「还没有任何 MOD 库，请先在首页创建一个」。

## 工作原理

- 内容脚本匹配两类页面：`/sharedfiles/filedetails*`（物品）与 `/workshop/filedetails*`（合集）。
- 从页面 URL 的 `id` 参数提取 ID（仅接受纯数字，防止注入）。
- **类型识别**：合集不一定在 `/workshop/filedetails/` 下 —— `/sharedfiles/filedetails/?id=<合集ID>` 也会渲染合集页（302/同构页面）。所以优先按页面内容判断：存在 `.collectionItem` 列表、「订阅合集」按钮或 `onclick*="SubscribeCollection"` 即视为合集，路径仅作兜底；合集时主按钮文案变为「使用SAFEROOM下载合集」。
- **合集条目按钮**：遍历 `.collectionItem`，从容器 `id="sharedfile_<工坊ID>"` 取条目 ID，把按钮插到该行 `.subscriptionControls` 内「+」订阅按钮前面；并用 MutationObserver 兜住分批渲染的条目。
- **游戏识别**：读取页面面包屑导航（`.breadcrumbs`）第一级链接中的 `/app/<appid>`，与 `ALLOWED_APP_IDS`（L4D2 = `550`）比对；只有属于 L4D2 的内容才显示按钮。要支持其他游戏，在 `content.js` 顶部的 `ALLOWED_APP_IDS` 里加入对应 appid 即可。
- 按钮注入到操作行 `#ItemControls`（点赞/收藏/分享/添加到合集/举报 那一排）的最右侧，样式克隆原生「添加到合集」按钮，保证尺寸一致。
- 点击后在页面右下角弹出提示「正在调用 saferoom://item/<ID>」或 `saferoom://list/<ID>`，并通过真实 `<a href="saferoom://...">` 的 click 触发系统协议。

## 点击无反应排查

1. **看不到右下角提示** → 点击事件没触发：确认扩展已刷新（改了 `content.js` 后必须在扩展管理页点 ↻），然后强制刷新页面（`Ctrl+F5`）。
2. **有提示但应用没被拉起** → 点击与链接都正常，问题在本机协议注册。把 `saferoom://item/2927231410` 直接粘贴到地址栏回车验证：同样没反应即协议未注册，进应用「设置 → 浏览器扩展联动 → 重新注册」，或按上文导入 `.reg` 并重启浏览器。
3. **浏览器弹出「打开 SafeRoom？」被误关** → 重新点击一次，勾选「始终允许」。
4. **地址栏能拉起、按钮不能** → 打开 `chrome://extensions` 查看该扩展的「错误」与页面 `F12` 控制台的报错信息。

## 协议

MIT，与主程序一致，见仓库根目录的 [`LICENSE`](../LICENSE)。
