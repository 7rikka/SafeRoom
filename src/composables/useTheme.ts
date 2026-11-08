import { computed, readonly, ref } from "vue";
import { IS_TAURI } from "@/api";

/**
 * 皮肤 / 主题。
 *
 * 颜色全部在 `styles/global.css` 里以 `[data-theme="..."]` 定义，
 * 这里只负责切换 `<html data-theme>`、持久化到 localStorage，
 * 并同步原生窗口的标题栏配色（Windows / macOS 的边框跟主题走）。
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

function paint(next: ThemeName, animate: boolean) {
  const root = document.documentElement;
  if (animate) {
    root.classList.add("theme-anim");
    window.setTimeout(() => root.classList.remove("theme-anim"), 240);
  }
  root.dataset.theme = next;
  root.style.colorScheme = next;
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
  theme.value = next;
  paint(next, true);
  syncWindow(next);
  broadcast(next);
  if (persist) {
    try {
      localStorage.setItem(THEME_STORAGE_KEY, next);
    } catch {
      /* 隐私模式禁用存储时忽略 */
    }
  }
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
