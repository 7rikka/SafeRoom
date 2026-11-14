import { createApp } from "vue";
import App from "./App.vue";
import { initMotion } from "./composables/useMotion";
import { initPrefs } from "./composables/usePrefs";
import { initTheme } from "./composables/useTheme";
import "./styles/global.css";

// 先把持久化的皮肤 / 字号 / 动效开关写进 <html>，再挂载，避免首帧颜色和字号跳变
initTheme();
initPrefs();
initMotion();

createApp(App).mount("#app");
