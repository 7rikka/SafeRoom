import { createApp } from "vue";
import NotifyHost from "./NotifyHost.vue";
import "./styles/global.css";

/**
 * 桌面提醒窗口的入口（`notify.html`）。
 *
 * 单独一个页面而不是复用主界面：提醒窗口是无边框、透明、置顶的小窗，
 * 只装得下一条消息，跟主界面共享一套主题变量就够。
 */
createApp(NotifyHost).mount("#app");
