import { computed, readonly, ref } from "vue";
import { IS_TAURI, themeSnapshot } from "@/api";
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

/** 已经真正写进 DOM 的主题（诊断淡出中途又点的情况） */
let applied: ThemeName = theme.value;

/** 只改 DOM 上的主题标记（CSS 变量跟着切）；不改 Vue 状态 */
function applyTheme(next: ThemeName) {
  const root = document.documentElement;
  root.dataset.theme = next;
  root.style.colorScheme = next;
  applied = next;
}

/**
 * 换主题时的「旧画面淡出」。
 *
 * 为什么不直接给所有元素挂 CSS transition：实测首页 2000 多个节点会创建
 * 2300+ 条 CSSTransition，而且每个文字节点的 color 过渡把主线程拖到
 * 每帧 25~50ms（体感掉帧），第一帧出来时 200ms 已经过去，观感就是「卡一下再跳」。
 *
 * 现在改成：换之前先让后端 WebView2 截一张当前画面（JPEG），盖回页面最上层，
 * 底下立刻切到新配色（无过渡，样式重算实测只要几毫秒），等新页面画出第一帧后
 * 让旧图 200ms opacity 淡出 —— opacity 走合成器，整页（底图渐变、卡片、文字）
 * 一起平滑过渡，主线程不参与补间。
 *
 * 截图失败或浏览器预览模式直接切，不阻塞功能。
 */
const THEME_FADE_MS = 200;

/** 正在播淡出；期间再点只记下最后目标，播完再切，避免两层叠在一起 */
let fading = false;
let queued: ThemeName | null = null;

function takeQueued(): ThemeName | null {
  const q = queued;
  queued = null;
  return q === null || q === applied ? null : q;
}

function nextFrame(): Promise<void> {
  return new Promise((resolve) => requestAnimationFrame(() => resolve()));
}

/** 换主题前抓旧画面的缓存：WebView2 截图大约 120ms，pointerdown 时先开始 */
let snapCache: { at: number; promise: Promise<ArrayBuffer | null> } | null = null;

function snapshotRequest(): Promise<ArrayBuffer | null> {
  const now = performance.now();
  if (snapCache && now - snapCache.at < 600) return snapCache.promise;
  const promise = themeSnapshot().catch(() => null);
  snapCache = { at: now, promise };
  return promise;
}

/** 鼠标按下时先抓旧画面；等 click 触发时通常已经抓好了，淡出能立刻开始 */
export function prefetchThemeSnapshot() {
  if (!IS_TAURI || !motionAllowed()) return;
  void snapshotRequest();
}

function consumeSnapshot(): Promise<ArrayBuffer | null> {
  const entry = snapCache;
  snapCache = null;
  if (entry && performance.now() - entry.at < 800) return entry.promise;
  return themeSnapshot().catch(() => null);
}

async function makeLayer(buf: ArrayBuffer): Promise<{ img: HTMLImageElement; url: string } | null> {
  const url = URL.createObjectURL(new Blob([buf], { type: "image/jpeg" }));
  const img = new Image();
  img.className = "theme-fade-layer";
  img.decoding = "async";
  img.src = url;
  try {
    await img.decode();
  } catch {
    URL.revokeObjectURL(url);
    return null;
  }
  return { img, url };
}

async function crossfadeTo(target: ThemeName) {
  if (fading) {
    queued = target;
    return;
  }
  fading = true;
  let next: ThemeName | null = target === applied ? null : target;
  while (next) {
    queued = null;
    const buf = await consumeSnapshot();
    // 等截图期间又点过：以最后一次为准；若已经回到当前画面就不用切
    if (queued !== null) {
      next = takeQueued();
      continue;
    }
    const layer = buf && buf.byteLength > 0 ? await makeLayer(buf) : null;
    if (!layer) {
      // 没有截图（预览模式 / 截图失败）：直接切，保证主题仍然生效
      applyTheme(next);
      next = takeQueued();
      continue;
    }
    if (queued !== null) {
      URL.revokeObjectURL(layer.url);
      next = takeQueued();
      continue;
    }
    document.body.appendChild(layer.img);
    // 底层立刻换新配色；等新页面至少画出一帧后，再让旧图淡出
    applyTheme(next);
    await nextFrame();
    const fade = layer.img.animate([{ opacity: 1 }, { opacity: 0 }], {
      duration: THEME_FADE_MS,
      easing: "ease",
      fill: "forwards",
    });
    try {
      await fade.finished;
    } catch {
      /* 被打断也要收尾 */
    }
    layer.img.remove();
    URL.revokeObjectURL(layer.url);
    // 淡出期间又点过：接着切到队列里的最后目标
    next = takeQueued();
  }
  fading = false;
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
  // 系统要求「减少动态效果」或不在 Tauri 里时直接换，不播交叉淡出
  if (!motionAllowed() || !IS_TAURI) {
    applyTheme(next);
    return;
  }
  void crossfadeTo(next);
}

export function toggleTheme() {
  setTheme(theme.value === "light" ? "dark" : "light");
}

/** 应用启动时调用一次，把持久化的偏好写回 DOM（不重复写存储） */
export function initTheme() {
  const stored = readStored();
  theme.value = stored;
  applyTheme(stored);
  syncWindow(stored);
}

export function useTheme() {
  return {
    theme: readonly(theme),
    isDark: computed(() => theme.value === "dark"),
    themes: THEMES,
    setTheme,
    toggleTheme,
    prefetchThemeSnapshot,
  };
}
