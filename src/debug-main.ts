import { createApp } from "vue";
import DebugConsole from "./DebugConsole.vue";
import "./styles/global.css";

// 调试窗口是独立的 HTML 入口：不复用 main.ts，
// 免得把主界面的状态、路由、主题监听全都拖进来。
createApp(DebugConsole).mount("#app");
