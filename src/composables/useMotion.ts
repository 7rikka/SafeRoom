import { readonly, ref } from "vue";

/**
 * 界面动画总开关（设置 → 外观 → 界面过渡动画）。
 *
 * 关掉之后 `<html>` 挂 `no-motion`，global.css 把全站的 transition / animation
 * 压到 0.01ms（不是 0：`transitionend` 还得照常触发，否则 Vue 的 `<Transition>`
 * 会等不到结束事件、把元素卡在过渡态）。主题切换的色幕是 JS 驱动的，另外判断。
 *
 * 存在 localStorage 而不是 settings.json：它和皮肤一样纯属这台机器的观感偏好，
 * 不值得为它加一趟 IPC 往返。
 */
export const MOTION_STORAGE_KEY = "l4d2.motion";

function read(): boolean {
  try {
    return localStorage.getItem(MOTION_STORAGE_KEY) !== "off";
  } catch {
    return true;
  }
}

const enabled = ref(read());

/** 只动 DOM，不碰存储（启动时用） */
function apply() {
  document.documentElement.classList.toggle("no-motion", !enabled.value);
}

export function setMotion(next: boolean) {
  enabled.value = next;
  try {
    localStorage.setItem(MOTION_STORAGE_KEY, next ? "on" : "off");
  } catch {
    /* 隐私模式禁用存储时忽略 */
  }
  apply();
}

/**
 * 现在能不能播动画：用户开关放行 **且** 系统没要求减少动态效果。
 * 主题色幕、以及需要 JS 决定「播不播」的地方都问这里。
 */
export function motionAllowed(): boolean {
  if (!enabled.value) return false;
  return !window.matchMedia("(prefers-reduced-motion: reduce)").matches;
}

/** 启动时调用一次，把持久化的偏好写进 DOM */
export function initMotion() {
  enabled.value = read();
  apply();
}

export function useMotion() {
  return { motion: readonly(enabled), setMotion };
}
