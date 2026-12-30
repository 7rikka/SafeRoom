import { createApp } from "vue";
import { listen } from "@tauri-apps/api/event";
import ScriptDiff from "./ScriptDiff.vue";
import { initFont } from "./composables/useFont";
import "./styles/global.css";
// 皮肤文件的颜色变量（--panel / --border / --warn …）必须一起引入，
// 否则这里全是 fallback 的固定色，和主界面的皮肤对不上。
import "./styles/skin-base.css";
import "./styles/skin-wuli.css";

// 脚本比对窗口是独立的 HTML 入口：不复用 main.ts，
// 免得把主界面的状态、路由全都拖进来。
void initFont();
createApp(ScriptDiff).mount("#app");

/** 主题：和主窗口共用偏好，切换时跟着同步 */
function applyTheme(name: unknown) {
  if (name !== "light" && name !== "dark") return;
  const root = document.documentElement;
  root.dataset.theme = name;
  root.style.colorScheme = name;
}

void listen<string>("theme://change", (event) => applyTheme(event.payload)).catch(() => {
  /* 浏览器预览模式没有 Tauri 事件，忽略 */
});
