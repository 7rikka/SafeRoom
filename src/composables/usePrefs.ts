import { readonly, ref } from "vue";
import type { SortKey } from "@/types";

/**
 * 界面偏好：字号（整体缩放）与 MOD 列表的显示方式。
 *
 * 字号用 CSS `zoom` 而不是逐个改 font-size：
 * 界面里大量尺寸是写死的 px（按钮高度、卡片间距、封面比例），
 * 只放大字号会让文字撑破固定高度的容器；`zoom` 是整体缩放，
 * 文字、间距、缩略图同步变大，布局比例不会走样。
 *
 * WebView2（Chromium）对 `html { zoom }` 的处理是把 html 的可用宽度
 * 按缩放倒数放大，所以不会出现横向滚动条，这一点已实测。
 */

export type FontScaleKey = "sm" | "md" | "lg" | "xl";
export type ViewMode = "grid" | "thumb" | "list";

export const FONT_STORAGE_KEY = "l4d2.fontScale";
export const VIEW_STORAGE_KEY = "l4d2.viewMode";
/** MOD 列表排序方式：和字号 / 显示方式一样属于「怎么看列表」的偏好，存 localStorage */
export const SORT_STORAGE_KEY = "l4d2.sortKey";

export const SORT_KEYS: SortKey[] = ["default", "priority", "title", "size", "recent"];

export const DEFAULT_FONT: FontScaleKey = "md";
/** 库页面默认用分栏表格：名称/体积/标签/状态一列一项，便于逐个核对 */
export const DEFAULT_VIEW: ViewMode = "list";

export const FONT_SCALES: {
  key: FontScaleKey;
  label: string;
  hint: string;
  /** 整体缩放倍率，同时写在 global.css 的 html[data-font] 里 */
  zoom: number;
}[] = [
  { key: "sm", label: "小", hint: "90%", zoom: 0.9 },
  { key: "md", label: "标准", hint: "100%", zoom: 1 },
  { key: "lg", label: "大", hint: "112%", zoom: 1.12 },
  { key: "xl", label: "特大", hint: "125%", zoom: 1.25 },
];

export const VIEW_MODES: {
  key: ViewMode;
  label: string;
  hint: string;
  icon: "grid" | "gallery" | "list";
}[] = [
  { key: "list", label: "表格", hint: "分栏显示名称/体积/标签/状态", icon: "list" },
  { key: "grid", label: "大图", hint: "封面卡片，信息最全", icon: "grid" },
  { key: "thumb", label: "缩略图", hint: "小卡片，一屏看更多", icon: "gallery" },
];

function readFont(): FontScaleKey {
  try {
    const saved = localStorage.getItem(FONT_STORAGE_KEY);
    return FONT_SCALES.some((f) => f.key === saved) ? (saved as FontScaleKey) : DEFAULT_FONT;
  } catch {
    return DEFAULT_FONT;
  }
}

/** 读上次选的排序方式；没存过或不认识就回落到默认排序 */
export function readSortKey(): SortKey {
  try {
    const saved = localStorage.getItem(SORT_STORAGE_KEY);
    return SORT_KEYS.includes(saved as SortKey) ? (saved as SortKey) : "default";
  } catch {
    return "default";
  }
}

export function saveSortKey(key: SortKey) {
  try {
    localStorage.setItem(SORT_STORAGE_KEY, key);
  } catch {
    /* 忽略 */
  }
}

function readView(): ViewMode {
  try {
    const saved = localStorage.getItem(VIEW_STORAGE_KEY);
    return VIEW_MODES.some((v) => v.key === saved) ? (saved as ViewMode) : DEFAULT_VIEW;
  } catch {
    return DEFAULT_VIEW;
  }
}

/** 与 index.html 里的 zoom 表保持一致 */
const ZOOMS: Record<FontScaleKey, number> = { sm: 0.9, md: 1, lg: 1.12, xl: 1.25 };

const font = ref<FontScaleKey>(readFont());
const view = ref<ViewMode>(readView());

function paint(key: FontScaleKey) {
  const root = document.documentElement;
  root.dataset.font = key;
  // 用内联样式而不是 CSS 类：index.html 的首屏脚本也写的是内联，
  // 两处各写一套才不会互相覆盖
  root.style.zoom = String(ZOOMS[key]);
}

export function setFontScale(key: FontScaleKey) {
  font.value = key;
  paint(key);
  try {
    localStorage.setItem(FONT_STORAGE_KEY, key);
  } catch {
    /* 隐私模式下忽略 */
  }
}

export function setViewMode(mode: ViewMode) {
  view.value = mode;
  try {
    localStorage.setItem(VIEW_STORAGE_KEY, mode);
  } catch {
    /* 忽略 */
  }
}

/** 启动时调用一次，把持久化的字号写回 DOM（index.html 里已先套过一次，避免闪动） */
export function initPrefs() {
  const key = readFont();
  font.value = key;
  paint(key);
}

export function usePrefs() {
  return {
    fontScale: readonly(font),
    viewMode: readonly(view),
    fontScales: FONT_SCALES,
    viewModes: VIEW_MODES,
    setFontScale,
    setViewMode,
  };
}
