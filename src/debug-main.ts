import { createApp } from "vue";
import { listen } from "@tauri-apps/api/event";
import DebugConsole from "./DebugConsole.vue";
import "./styles/global.css";

// 调试窗口是独立的 HTML 入口：不复用 main.ts，
// 免得把主界面的状态、路由、主题监听全都拖进来。
createApp(DebugConsole).mount("#app");

/**
 * 主题：HTML 里那段内联脚本只负责「打开时的第一屏」。
 * 主窗口之后切主题要靠这条全局事件同步，否则会出现一浅一深两套配色。
 * 连 `color-scheme` 一起刷，滚动条和原生控件才会跟着变。
 */
function applyTheme(name: unknown) {
  if (name !== "light" && name !== "dark") return;
  const root = document.documentElement;
  root.dataset.theme = name;
  root.style.colorScheme = name;
}

void listen<string>("theme://change", (event) => applyTheme(event.payload)).catch(() => {
  /* 浏览器预览模式没有 Tauri 事件，忽略 */
});
