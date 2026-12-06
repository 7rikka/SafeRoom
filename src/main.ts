import { createApp } from "vue";
import { listen } from "@tauri-apps/api/event";
import App from "./App.vue";
import { api, IS_TAURI, reportError } from "./api";
import { useToast } from "./composables/useToast";
import { initAccent } from "./composables/useAccent";
import { initMotion } from "./composables/useMotion";
import { initPrefs } from "./composables/usePrefs";
import { initSkin } from "./composables/useSkin";
import { initTheme } from "./composables/useTheme";
import "./styles/global.css";
// 切页动画：五套效果 + 用户可调的时长/曲线。放全局是因为设置页的预览要复用同一套规则
import "./styles/page-motion.css";
// 皮肤：结构在 global.css，颜色和质感按皮肤分文件，顺序决定谁覆盖谁（留白铺底，雾璃在上）
import "./styles/skin-liubai.css";
import "./styles/skin-wuli.css";

/**
 * 屏蔽 WebView 自带的右键菜单。
 *
 * 桌面应用里右击空白处弹出「重新加载 / 另存为 / 检查」那一套是浏览器的东西，
 * 一看就知道这是个网页；应用自己的右键菜单是 Vue 组件画的（`ContextMenu.vue`），
 * 和这条原生菜单毫无关系——这里只 `preventDefault()` 掉默认行为，组件的
 * `@contextmenu` 照常触发，两个菜单不会打架。
 *
 * 输入框（搜索框、工坊链接、重命名）放行：剪切 / 复制 / 粘贴在那里只有系统菜单
 * 一条路，全封掉等于把粘贴也一起废了。
 *
 * 挂捕获阶段：有些节点会在冒泡阶段 `stopPropagation`，挂在冒泡上会漏。
 */
function blockNativeContextMenu(): void {
  document.addEventListener(
    "contextmenu",
    (event) => {
      const target = event.target;
      const editable =
        target instanceof Element &&
        target.closest("input, textarea, [contenteditable=''], [contenteditable='true']");
      if (editable) return;
      event.preventDefault();
    },
    { capture: true },
  );
}

/**
 * 全局禁用浏览器的 F5 刷新。
 *
 * 这是桌面应用，F5 刷新等于把整个 WebView 重载：正在进行的下载 / 解析状态全丢，
 * 看起来就像程序崩了一次。这里在捕获阶段把默认行为吃掉，事件本身照常往下传，
 * 所以各页面仍可以自己监听 F5 做业务刷新（工坊浏览页就接成了「重新拉取当前页」）。
 * 不做修饰键判断：Ctrl+F5 / Shift+F5 这些强制刷新同样会重载 WebView，一并禁掉。
 */
function blockF5Refresh(): void {
  document.addEventListener(
    "keydown",
    (event) => {
      if (event.key === "F5") event.preventDefault();
    },
    { capture: true },
  );
}

// 先把持久化的皮肤 / 明暗 / 配色 / 字号 / 动效开关写进 <html>，再挂载，避免首帧跳变
initSkin();
initTheme();
initAccent();
initPrefs();
initMotion();
blockNativeContextMenu();
blockF5Refresh();

/**
 * 兜底：把启动 / 渲染阶段的错误画到页面上，而不是留一个白窗口。
 *
 * 窗口白着是最难反馈的一种故障——用户只能说「打不开」，我们连是哪一步断的都
 * 不知道。`index.html` 里那段最早执行的脚本已经备好了一个 `__srFatal`，这里
 * 只是把 Vue 自己 catch 掉的渲染错误也交给它（Vue 的 errorHandler 会吃掉异常，
 * window 的 error 事件收不到）。挂载成功后 `__srMounted` 置位，之后运行期的
 * 错误照旧交给应用自己的 toast，不再接管整屏。
 */
type FatalPaint = (text: string, detail?: string) => void;
const fatal = (window as unknown as { __srFatal?: FatalPaint }).__srFatal;

const app = createApp(App);
app.config.errorHandler = (err, _instance, info) => {
  const detail = `${String((err as Error)?.stack ?? err)}\n\n[${info}]`;
  if (fatal) fatal("界面渲染出错了，请把这个窗口截图发给开发者。", detail);
  console.error("[saferoom] 渲染错误", err, info);
};

// 没人接的 Promise 拒绝：`void api.xxx()` 忘了 catch、后台任务里抛错，默认只会进
// 控制台，用户在界面上看不到任何反馈。这条兜底至少让它进调试日志、并弹一条提示——
// 沉默失败是最难排查的一类问题（点了没反应，反馈里也说不清是哪一步）。
window.addEventListener("unhandledrejection", (event) => {
  const reason = event.reason as { message?: unknown } | undefined;
  const message =
    typeof reason === "string"
      ? reason
      : typeof reason?.message === "string"
        ? reason.message
        : "未知错误";
  console.error("[saferoom] 未处理的异步错误", event.reason);
  reportError(`未处理的异步错误：${message}`);
  if ((window as unknown as { __srMounted?: boolean }).__srMounted) {
    useToast().error(message);
  }
});

app.mount("#app");
(window as unknown as { __srMounted?: boolean }).__srMounted = true;

/**
 * 上次启动是不是崩过。
 *
 * Rust 侧编译时是 `panic = "abort"`，崩溃的瞬间界面已经没了，提示只能留到这一次：
 * panic hook 会把「时间 · 位置 + 内容」写进配置目录的 `logs/crash-latest.txt`，
 * 这里读出来弹一条。摘要读完即清，同一次崩溃只提示一次；完整报告（含 backtrace）
 * 是 `logs/crash-<毫秒>.txt`，反馈时让用户带上那个文件即可。
 */
void api
  .crashLastReport()
  .then((report) => {
    if (!report) return;
    const [head, ...rest] = report.split("\n");
    const detail = rest.join(" ").slice(0, 120);
    useToast().error(`上次运行时崩溃了：${head}${detail ? ` — ${detail}` : ""}`);
  })
  .catch(() => {
    /* 这条自己就是兜底，读不到就别再闹了 */
  });

// 运行期崩溃：dev profile 是 unwind，tokio 任务里 panic 时进程还活着，
// panic hook 推的这个事件就收得到。release 是 abort，收不到，靠上面那条兜。
if (IS_TAURI) {
  void listen<{ message: string; location: string }>("app://crash", (event) => {
    useToast().error(`程序内部出错了：${event.payload.message}`);
  });
}

