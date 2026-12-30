import { computed, readonly, ref } from "vue";
import type { SortKey } from "@/types";

/**
 * 界面偏好：字号（整体缩放）与 MOD 列表的显示方式。
 *
 * 字号用 CSS `zoom` 而不是逐个改 font-size：
 * 界面里大量尺寸是写死的 px（按钮高度、卡片间距、封面比例），
 * 只放大字号会让文字撑破固定高度的容器；`zoom` 是整体缩放，
 * 文字、间距、缩略图同步变大，布局比例不会走样。
 *
 * 字号可以点预设档（小 / 标准 / 大 / 特大），也可以在设置里用滑块按 1% 步进
 * 连续调（见 `setZoom` / `previewZoom`）。落盘存的是倍率（`"1.12"`），
 * 老版本存的档位 key（`"md"`）仍然认。
 *
 * 为什么拖动时只改数值、松手才真的写 `html { zoom }`：
 * `zoom` 一变，整棵文档的所有文字都要按新字号重新整形，实测设置页一次要
 * 一两百毫秒（字体列表里还有两百多项各自用不同字体渲染），每帧都写会直接卡死。
 * 拖动期间只用 `zoom` 这个响应式数值驱动滑块和预览文字，松手由 `commitZoom`
 * 应用一次。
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

/** 滑块范围（百分比整数，也是输入框的 min / max） */
export const FONT_ZOOM_MIN_PCT = 80;
export const FONT_ZOOM_MAX_PCT = 150;
export const FONT_ZOOM_MIN = FONT_ZOOM_MIN_PCT / 100;
export const FONT_ZOOM_MAX = FONT_ZOOM_MAX_PCT / 100;
const DEFAULT_ZOOM = 1;

export const FONT_SCALES: {
  key: FontScaleKey;
  label: string;
  hint: string;
  /** 整体缩放倍率，同时写在 html 的 `style.zoom` 里 */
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

/** 把任意输入收成合法倍率：保留两位小数（1% 步进），夹在滑块范围内 */
export function clampZoom(value: number): number {
  if (!Number.isFinite(value)) return DEFAULT_ZOOM;
  const snapped = Math.round(value * 100) / 100;
  return Math.min(FONT_ZOOM_MAX, Math.max(FONT_ZOOM_MIN, snapped));
}

/**
 * 读上次的字号。存的是倍率（`"1.12"`），也认老版本存的档位 key（`"md"`）；
 * 超出范围 / 认不出来就回标准。
 */
function readZoom(): number {
  try {
    const saved = localStorage.getItem(FONT_STORAGE_KEY);
    if (!saved) return DEFAULT_ZOOM;
    const preset = FONT_SCALES.find((f) => f.key === saved);
    if (preset) return preset.zoom;
    const n = Number(saved);
    return Number.isFinite(n) && n > 0 ? clampZoom(n) : DEFAULT_ZOOM;
  } catch {
    return DEFAULT_ZOOM;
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

const zoom = ref<number>(readZoom());
/** 当前真正写进 `html { zoom }` 的倍率：拖动中 `zoom` 会先变，这个还是旧值 */
const appliedZoom = ref<number>(zoom.value);
const view = ref<ViewMode>(readView());

/** 当前倍率恰好等于某个预设档时给出它的 key（预设按钮高亮用），滑块拖到别的值就是 null */
const fontScale = computed<FontScaleKey | null>(
  () => FONT_SCALES.find((f) => Math.abs(f.zoom - zoom.value) < 0.005)?.key ?? null,
);

/** 滑块绑定的百分比整数（80 ~ 150） */
const zoomPercent = computed(() => Math.round(zoom.value * 100));

function paint() {
  const root = document.documentElement;
  // data-font 目前只作标记（样式没用到它）：预设档写档位 key，其余写 custom
  root.dataset.font = fontScale.value ?? "custom";
  // 用内联样式而不是 CSS 类：index.html 的首屏脚本也写的是内联，
  // 两处各写一套才不会互相覆盖
  root.style.zoom = String(zoom.value);
  appliedZoom.value = zoom.value;
}

function persist(next: number) {
  try {
    localStorage.setItem(FONT_STORAGE_KEY, String(next));
  } catch {
    /* 隐私模式下忽略 */
  }
}

/**
 * 拖动滑块时每一帧调用：只改数值（滑块、百分比、预览文字跟着动），不写盘、
 * 也不动 `html { zoom }`——缩放整页太贵，每帧重排会掉帧。
 */
export function previewZoom(value: number) {
  zoom.value = clampZoom(value);
}

/** 松手时调用：把当前倍率真正应用到界面并写盘 */
export function commitZoom() {
  paint();
  persist(zoom.value);
}

/** 直接设成某个倍率并记住（键盘方向键、预设按钮） */
export function setZoom(value: number) {
  zoom.value = clampZoom(value);
  paint();
  persist(zoom.value);
}

export function setFontScale(key: FontScaleKey) {
  const preset = FONT_SCALES.find((f) => f.key === key);
  if (preset) setZoom(preset.zoom);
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
  zoom.value = readZoom();
  paint();
}

export function usePrefs() {
  return {
    zoom: readonly(zoom),
    appliedZoom: readonly(appliedZoom),
    zoomPercent,
    zoomMinPct: FONT_ZOOM_MIN_PCT,
    zoomMaxPct: FONT_ZOOM_MAX_PCT,
    fontScale,
    viewMode: readonly(view),
    fontScales: FONT_SCALES,
    viewModes: VIEW_MODES,
    setFontScale,
    setZoom,
    previewZoom,
    commitZoom,
    setViewMode,
  };
}
