import { readonly, ref } from "vue";

/**
 * 界面动画是否可用。
 *
 * 原先设置里有「界面过渡动画」开关，后来去掉了：动画统一开着，
 * 唯一还会关掉它的是系统的「减少动态效果」（prefers-reduced-motion）。
 *
 * 保留这个 composable 是因为很多地方要问「现在能不能播」——切页 `<Transition>`
 * 的 :css、主题切换的旧画面淡出、列表滚动的 smooth、抽屉动画都读这里，
 * 所以对外接口不变，只是 enabled 恒为 true。
 */
const enabled = ref(true);

/** 兼容旧调用：设置项已移除，这里不再改状态 */
export function setMotion(_next: boolean) {
  void _next;
}

/**
 * 现在能不能播动画：只看系统有没有要求减少动态效果。
 * 主题切换的旧画面淡出、以及需要 JS 决定「播不播」的地方都问这里。
 */
export function motionAllowed(): boolean {
  return !window.matchMedia("(prefers-reduced-motion: reduce)").matches;
}

/** 保留空实现，main.ts 启动仍会调用 */
export function initMotion() {
  document.documentElement.classList.remove("no-motion");
}

export function useMotion() {
  return { motion: readonly(enabled), setMotion };
}
