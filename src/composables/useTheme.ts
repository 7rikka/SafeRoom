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

/**
 * 换主题时的「圆形色幕」。
 *
 * 试过原生 View Transitions（拍新旧两张整页快照、新图按圆形推开）：效果最好，
 * 但快照要把整页光栅化，4928 行的列表上实测主线程卡 1.3 秒，不能用。
 * 现在改成一整块目标皮肤底色的纯色层做同样的圆形扩散 —— 只多一个合成层，
 * 扩散期间主线程不参与，卡顿点（样式重算）正好被铺满的色幕盖住。
 *
 * 圆心取鼠标位置，半径算到视口最远角，保证圆铺满整屏；没有点击坐标时（比如快捷键）
 * 从窗口中心扩散。
 */
type ThemeOrigin = { x: number; y: number };

function pointOf(from?: MouseEvent | ThemeOrigin | null): ThemeOrigin | undefined {
  if (!from) return undefined;
  // MouseEvent 和 {x,y} 靠 clientX 区分：前者是 DOM 事件，后者是我们自己的坐标
  if ("clientX" in from) return { x: from.clientX, y: from.clientY };
  return from;
}

function revealGeometry(origin?: ThemeOrigin) {
  const w = window.innerWidth;
  const h = window.innerHeight;
  const x = origin?.x ?? w / 2;
  const y = origin?.y ?? h / 2;
  return { x, y, r: Math.hypot(Math.max(x, w - x), Math.max(y, h - y)) };
}

/** 只改 DOM 上的主题标记（CSS 变量跟着切）；不改 Vue 状态 */
function applyTheme(next: ThemeName) {
  const root = document.documentElement;
  root.dataset.theme = next;
  root.style.colorScheme = next;
}

/** 降级路径：不支持 View Transitions 时用全局颜色过渡，聊胜于无 */
function paint(next: ThemeName, animate: boolean) {
  const root = document.documentElement;
  if (animate) {
    root.classList.add("theme-anim");
    window.setTimeout(() => root.classList.remove("theme-anim"), 240);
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

export function setTheme(
  next: ThemeName,
  from?: MouseEvent | ThemeOrigin | null,
  opts: { persist?: boolean } = {},
) {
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

  if (!motionAllowed()) {
    theme.value = next;
    paint(next, true);
    return;
  }
  revealTo(next, pointOf(from));
}

/** 正在播的那块色幕：上一次还没演完时忽略新点击，免得两层叠在一起 */
let veil: HTMLDivElement | null = null;

/**
 * 圆形色幕：从点击处铺开 → 铺满的那一刻换主题 → 淡出露出新界面。
 *
 * 动画只碰 transform 和 opacity（合成器管），别用 clip-path 做这件事：
 * 它是非合成属性，全屏层每帧重绘，实测把主线程占满、连 rAF 都排不上。
 *
 * 铺满时才换主题，是因为换主题本身要重算整棵样式树（4928 行实测 ~230ms），
 * 这段卡顿正好被色幕盖住，用户看到的是「纯色停一下，然后界面浮出来」。
 */
function revealTo(next: ThemeName, origin?: ThemeOrigin) {
  if (veil) return;
  const { x, y, r } = revealGeometry(origin);
  const el = document.createElement("div");
  el.className = "theme-veil";
  // 色幕自己带上目标皮肤，才能拿到目标皮肤的 --bg（也就是铺满后界面该有的底色）。
  // 皮肤也要一并带上：雾璃深色的底是墨紫，不写就退回留白的深色近黑，交界处会闪一下。
  el.dataset.theme = next;
  el.dataset.skin = document.documentElement.dataset.skin ?? "liubai";
  // 颜色也要带上：雾璃的强调色写在 [data-skin][data-accent] 上，
  // 不写 data-accent 的话色幕会命中基础规则用默认紫，盖掉当前配色。
  el.dataset.accent = document.documentElement.dataset.accent ?? "violet";
  el.style.setProperty("--veil-x", `${x}px`);
  el.style.setProperty("--veil-y", `${y}px`);
  el.style.setProperty("--veil-r", `${r}px`);
  document.body.appendChild(el);
  veil = el;

  const spread = el.animate(
    [
      { transform: "translate(-50%, -50%) scale(0)" },
      { transform: "translate(-50%, -50%) scale(1)" },
    ],
    { duration: 300, easing: "cubic-bezier(0.4, 0, 0.2, 1)", fill: "forwards" },
  );

  void spread.finished
    .then(() => {
      theme.value = next;
      applyTheme(next);
      return el.animate([{ opacity: 1 }, { opacity: 0 }], {
        duration: 160,
        easing: "ease-out",
        fill: "forwards",
      }).finished;
    })
    .catch(() => {
      /* 被打断（关窗/连续切换）也要把主题落下去，别卡在旧皮肤 */
      theme.value = next;
      applyTheme(next);
    })
    .finally(() => {
      el.remove();
      if (veil === el) veil = null;
    });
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
