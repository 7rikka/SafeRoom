import { createApp } from "vue";
import TrayMenu from "./TrayMenu.vue";
import { initFont } from "./composables/useFont";
import "./styles/global.css";
import "./styles/skin-base.css";
import "./styles/skin-wuli.css";

/**
 * 托盘右键菜单的入口（`tray.html`）。
 *
 * 单独一个页面而不是复用主界面：菜单窗口是透明、无边框、置顶的小窗，
 * 只装得下一列菜单项，和主界面共享同一套皮肤变量就够了。
 */
void initFont();
createApp(TrayMenu).mount("#app");
