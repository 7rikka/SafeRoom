import { computed, readonly, ref } from "vue";
import { IS_TAURI } from "@/api";
import { motionAllowed } from "./useMotion";

/**
 * 明暗（浅色 / 深色）。
 *
 * 和「皮肤」（留白 / 雾璃，见 useSkin）是两个正交的维度：皮肤决定表面质感，
 * 这里决定同一套皮肤下的深色那版。颜色定义在各自的皮肤文件里：
 *
 *   styles/skin-liubai.css   `:root` / `[data-theme="dark"]`
 *   styles/skin-wuli.css     `[data-skin="wuli"]` / `[data-theme="dark"][data-skin="wuli"]`
 *
 * 这里只负责切换 `<html data-theme>`、持久化到 localStorage，
 * 并同步原生窗口的标题栏配色（Windows / macOS 的边框跟明暗走）。
 *
 * 默认浅色：`index.html` 里有一段内联脚本在首屏渲染前先套用，
 * 避免 Vue 挂载前出现深色闪屏。
 */
export type ThemeName = "light" | "dark";

export const THEME_STORAGE_KEY = "l4d2.theme";
export const DEFAULT_THEME: ThemeName = "light";

export const THEMES: { key: ThemeName; label: string; hint: string }[] = [
  { key: "light", label: "浅色", hint: "默认，干净明亮" },
  { key: "dark", label: "深色", hint: "夜间护眼" },
];

function normalize(value: unknown): ThemeName | null {
  return value === "light" || value === "dark" ? value : null;
}

function readStored(): ThemeName {
  try {
    return normalize(localStorage.getItem(THEME_STORAGE_KEY)) ?? DEFAULT_THEME;
  } catch {
    return DEFAULT_THEME;
  }
}

const theme = ref<ThemeName>(readStored());

/** 让原生窗口边框跟随主题；浏览器预览模式下静默跳过 */
function syncWindow(next: ThemeName) {
  if (!IS_TAURI) return;
  void import("@tauri-apps/api/window")
    .then(({ getCurrentWindow }) => getCurrentWindow().setTheme(next))
    .catch(() => {
      /* 老版本 WebView2 或权限缺失时忽略，不影响页面主题 */
    });
}

/** 只改 DOM 上的主题标记（CSS 变量跟着切）；不改 Vue 状态 */
function applyTheme(next: ThemeName) {
  const root = document.documentElement;
  root.dataset.theme = next;
  root.style.colorScheme = next;
}

/** 换主题时全局颜色过渡的时长（ms），与 global.css 里 `.theme-anim` 的 transition 对齐 */
const THEME_ANIM_MS = 200;
/** 过渡结束、撤掉 `.theme-anim` 的定时器（连续快速切换时重置，避免提前收掉过渡） */
let animTimer = 0;

/**
 * 换主题：整页颜色在 ~200ms 内从旧配色过渡到新配色，不铺整屏色幕。
 *
 * 做法是给 `<html>` 短暂挂上 `.theme-anim`（global.css 里给所有元素统一加
 * background-color / border-color / color / fill / box-shadow 的 200ms transition），
 * 再改 `data-theme` 让 CSS 变量切到新主题，颜色变化就被 transition 接住了。
 * 换主题本身仍要重算整棵样式树（4928 行实测 ~230ms），但过渡期间主线程不参与补间，
 * 卡顿点被摊进颜色渐变里，观感比整屏色幕更轻。
 *
 * 底图 `--bg-layer` 是整串渐变，transition 插不了值：先把旧底图存到
 * `--bg-layer-prev`，由 global.css 里的 `body::after` 盖在新底图上方淡出，同步收尾。
 */
function paint(next: ThemeName, animate: boolean) {
  const root = document.documentElement;
  if (animate) {
    const prevBg = getComputedStyle(document.body, "::before").backgroundImage;
    if (prevBg && prevBg !== "none") {
      root.style.setProperty("--bg-layer-prev", prevBg);
    }
    root.classList.add("theme-anim");
    window.clearTimeout(animTimer);
    animTimer = window.setTimeout(() => {
      root.classList.remove("theme-anim");
      animTimer = 0;
    }, THEME_ANIM_MS + 40);
  }
  applyTheme(next);
}

/**
 * 调试窗口是**另一个** WebView 页面：它只在加载时读一次 localStorage，
 * 主窗口切主题它不会自己变。用全局事件广播一下，那边收到就重刷。
 */
function broadcast(next: ThemeName) {
  if (!IS_TAURI) return;
  void import("@tauri-apps/api/event")
    .then(({ emit }) => emit("theme://change", next))
    .catch(() => {
      /* 事件系统不可用时忽略：最坏情况是调试窗口保持旧配色 */
    });
}

export function setTheme(next: ThemeName, opts: { persist?: boolean } = {}) {
  const { persist = true } = opts;
  const changed = theme.value !== next;
  syncWindow(next);
  broadcast(next);
  if (persist) {
    try {
      localStorage.setItem(THEME_STORAGE_KEY, next);
    } catch {
      /* 隐私模式禁用存储时忽略 */
    }
  }
  // 同一套皮肤点了第二下：不播动画，免得白闪一次
  if (!changed) {
    theme.value = next;
    return;
  }

  theme.value = next;
  // 系统要求「减少动态效果」时直接换，不播颜色过渡
  paint(next, motionAllowed());
}

export function toggleTheme() {
  setTheme(theme.value === "light" ? "dark" : "light");
}

/** 应用启动时调用一次，把持久化的偏好写回 DOM（不重复写存储） */
export function initTheme() {
  const stored = readStored();
  theme.value = stored;
  paint(stored, false);
  syncWindow(stored);
}

export function useTheme() {
  return {
    theme: readonly(theme),
    isDark: computed(() => theme.value === "dark"),
    themes: THEMES,
    setTheme,
    toggleTheme,
  };
}
