import { createApp } from "vue";
import App from "./App.vue";
import { initMotion } from "./composables/useMotion";
import { initPrefs } from "./composables/usePrefs";
import { initTheme } from "./composables/useTheme";
import "./styles/global.css";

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

// 先把持久化的皮肤 / 字号 / 动效开关写进 <html>，再挂载，避免首帧颜色和字号跳变
initTheme();
initPrefs();
initMotion();
blockNativeContextMenu();
blockF5Refresh();

createApp(App).mount("#app");
