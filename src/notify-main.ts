import { createApp } from "vue";
import NotifyHost from "./NotifyHost.vue";
import { initFont } from "./composables/useFont";
import "./styles/global.css";
// 颜色 / 质感全在皮肤文件里（global.css 只有结构和控件），这里必须一并引入：
// 少一个，提醒卡片的 --panel / --border / --shadow-md 全是空值，弹出来是个透明框。
// 顺序和 main.ts 一致：基础令牌铺底，雾璃在上。
import "./styles/skin-base.css";
import "./styles/skin-wuli.css";

/**
 * 桌面提醒窗口的入口（`notify.html`）。
 *
 * 单独一个页面而不是复用主界面：提醒窗口是无边框、透明、置顶的小窗，
 * 只装得下一条消息，跟主界面共享一套主题变量就够。
 */
void initFont();
createApp(NotifyHost).mount("#app");
