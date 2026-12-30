import { readonly, ref } from "vue";

/**
 * 配色（强调色）。
 *
 * 雾璃是唯一外观，颜色原本全写死在 `styles/skin-wuli.css` 的紫粉色值里。
 * 这里把「主色」收成四个源变量（--accent / --accent-2 / --accent-bright /
 * --accent-deep），其余（柔和底、描边、渐变、阴影、背景光斑、滚动条、
 * 封面占位…）全部用 `color-mix()` 从这四个派生，所以换配色只需要换一个
 * data-accent。「留白」也只是其中一套配色（中性灰底 + 砖红强调，
 * 在 skin-wuli.css 里额外钉死了中性令牌）。
 *
 * 自定义那一套只有两个值是真由用户选的（--accent / --accent-2），
 * 亮/暗两档由 CSS 里的 color-mix 比例算出来；这两个值通过一段动态样式
 * 注入到 `[data-skin="wuli"][data-accent="custom"]` 上，而不是写内联到
 * `<html>`——内联变量的权重比任何选择器都高，会把基础令牌一起改掉。
 *
 * 和明暗一样在首屏前生效：`index.html` 里有一段内联脚本先套用。
 */
export type AccentName = "violet" | "ocean" | "mint" | "amber" | "rose" | "graphite" | "liubai" | "custom";

export const ACCENT_STORAGE_KEY = "l4d2.accent";
export const CUSTOM_STORAGE_KEY = "l4d2.accentCustom";
export const DEFAULT_ACCENT: AccentName = "violet";

export const ACCENTS: {
  key: AccentName;
  label: string;
  hint: string;
  /** 色卡渐变的两个端点，也对应皮肤里的 --accent / --accent-2（浅色版） */
  from: string;
  to: string;
}[] = [
  { key: "liubai", label: "留白", hint: "素白 · 砖红点缀", from: "#ffffff", to: "#ffffff" },
  { key: "violet", label: "紫粉", hint: "默认，玻璃紫", from: "#7c3aed", to: "#ec4899" },
  { key: "ocean", label: "海蓝", hint: "冷色，安静", from: "#2563eb", to: "#06b6d4" },
  { key: "mint", label: "薄荷", hint: "青绿，清爽", from: "#0f766e", to: "#10b981" },
  { key: "amber", label: "琥珀", hint: "暖色，复古", from: "#b45309", to: "#dc2626" },
  { key: "rose", label: "玫瑰", hint: "红粉，热烈", from: "#e11d48", to: "#fb7185" },
  { key: "graphite", label: "石墨", hint: "低饱和，克制", from: "#475569", to: "#94a3b8" },
  { key: "custom", label: "自定义", hint: "自己挑两个颜色", from: "#8b5cf6", to: "#06b6d4" },
];

const KEYS = ACCENTS.map((a) => a.key);

/** 自定义配色的两个端点 */
export type AccentPair = { a: string; b: string };

/** 第一次点「自定义」时的起点：紫到青，和上面六套都不撞色，一眼能看出被改过 */
const DEFAULT_CUSTOM: AccentPair = { a: "#8b5cf6", b: "#06b6d4" };

function normalize(value: unknown): AccentName | null {
  return typeof value === "string" && (KEYS as string[]).includes(value)
    ? (value as AccentName)
    : null;
}

function isHex(value: unknown): value is string {
  return typeof value === "string" && /^#[0-9a-f]{6}$/i.test(value);
}

function readStoredAccent(): AccentName {
  try {
    return normalize(localStorage.getItem(ACCENT_STORAGE_KEY)) ?? DEFAULT_ACCENT;
  } catch {
    return DEFAULT_ACCENT;
  }
}

function readStoredCustom(): AccentPair {
  try {
    const raw = localStorage.getItem(CUSTOM_STORAGE_KEY);
    if (!raw) return DEFAULT_CUSTOM;
    const parsed: unknown = JSON.parse(raw);
    if (parsed && typeof parsed === "object") {
      const { a, b } = parsed as Partial<AccentPair>;
      if (isHex(a) && isHex(b)) return { a: a.toLowerCase(), b: b.toLowerCase() };
    }
    return DEFAULT_CUSTOM;
  } catch {
    return DEFAULT_CUSTOM;
  }
}

const accent = ref<AccentName>(readStoredAccent());
const custom = ref<AccentPair>(readStoredCustom());

/**
 * 自定义色写进一段动态样式，而不是内联变量：
 *
 *   内联 `style="--accent: #xxx"` 挂在 `<html>` 上，权重高于任何选择器，
 *   会把基础令牌里的主色一起改掉。用 `[data-skin="wuli"][data-accent="custom"]`
 *   当作用域，只改雾璃下这一套。
 */
const CUSTOM_STYLE_ID = "sr-accent-custom";

function paintCustom() {
  const existing = document.getElementById(CUSTOM_STYLE_ID);
  if (accent.value !== "custom") {
    existing?.remove();
    return;
  }
  const { a, b } = custom.value;
  const el = (existing as HTMLStyleElement | null) ?? document.createElement("style");
  if (!existing) {
    el.id = CUSTOM_STYLE_ID;
    document.head.appendChild(el);
  }
  // 深色那条要带上 data-theme：皮肤自己的深色块是 2 个属性的权重，
  // 光靠 [data-skin][data-accent] 跟它打平，谁后加载谁赢——Vite 把 CSS
  // 注入到我们这条之后，深色下就会被紫色的默认值盖回去。
  el.textContent =
    `[data-theme="dark"][data-skin="wuli"][data-accent="custom"],` +
    `[data-skin="wuli"][data-accent="custom"]{` +
    `--accent:${a};--accent-2:${b};` +
    `}`;
}

function apply(next: AccentName) {
  document.documentElement.dataset.accent = next;
  paintCustom();
}

export function setAccent(next: AccentName, opts: { persist?: boolean } = {}) {
  const { persist = true } = opts;
  if (persist) {
    try {
      localStorage.setItem(ACCENT_STORAGE_KEY, next);
    } catch {
      /* 隐私模式禁用存储时忽略 */
    }
  }
  accent.value = next;
  apply(next);
}

/** 改自定义配色的两个端点；改完自动切到「自定义」这套 */
export function setCustomPair(a: string, b: string, opts: { persist?: boolean } = {}) {
  const { persist = true } = opts;
  if (!isHex(a) || !isHex(b)) return;
  const pair = { a: a.toLowerCase(), b: b.toLowerCase() };
  custom.value = pair;
  if (persist) {
    try {
      localStorage.setItem(CUSTOM_STORAGE_KEY, JSON.stringify(pair));
      localStorage.setItem(ACCENT_STORAGE_KEY, "custom");
    } catch {
      /* 同上 */
    }
  }
  accent.value = "custom";
  apply("custom");
}

/** 把当前自定义配色写回默认起点（紫→青） */
export function resetCustomPair() {
  setCustomPair(DEFAULT_CUSTOM.a, DEFAULT_CUSTOM.b);
}

/** 应用启动时调用一次，把持久化的配色写回 DOM（不重复写存储） */
export function initAccent() {
  const stored = readStoredAccent();
  accent.value = stored;
  custom.value = readStoredCustom();
  apply(stored);
}

export function useAccent() {
  return {
    accent: readonly(accent),
    custom: readonly(custom),
    accents: ACCENTS,
    setAccent,
    setCustomPair,
    resetCustomPair,
  };
}
