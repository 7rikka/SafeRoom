import { readonly, ref } from "vue";

/**
 * 皮肤。
 *
 * 和「明暗」（浅色 / 深色）是两回事，两个维度正交：
 *
 *   皮肤 = 表面质感（留白：实色；雾璃：玻璃）
 *   明暗 = 同一套皮肤下的深浅两版
 *
 * 每套皮肤一个 CSS 文件，颜色全在里面以 `[data-skin="…"]` 定义：
 *
 *   styles/skin-liubai.css   留白（默认，`:root`）
 *   styles/skin-wuli.css     雾璃（`[data-skin="wuli"]`）
 *
 * 这里只负责切换 `<html data-skin>` 并持久化。首屏那段内联脚本会先套用一次，
 * 免得 Vue 挂载前闪一下默认皮肤。
 */
export type SkinName = "liubai" | "wuli";

export const SKIN_STORAGE_KEY = "l4d2.skin";
export const DEFAULT_SKIN: SkinName = "liubai";

export const SKINS: {
  key: SkinName;
  label: string;
  hint: string;
  /** 一句话说清它长什么样，设置页的副标题用 */
  desc: string;
}[] = [
  {
    key: "liubai",
    label: "留白",
    hint: "素面 · 实色",
    desc: "实色面板、紧圆角。所有装饰收掉，只留排版和信息。",
  },
  {
    key: "wuli",
    label: "雾璃",
    hint: "通透 · 玻璃",
    desc: "半透明玻璃、大圆角、背景光斑。支持换配色，包括自定义。",
  },
];

const KEYS = SKINS.map((s) => s.key);

function normalize(value: unknown): SkinName | null {
  return typeof value === "string" && (KEYS as string[]).includes(value)
    ? (value as SkinName)
    : null;
}

function readStored(): SkinName {
  try {
    return normalize(localStorage.getItem(SKIN_STORAGE_KEY)) ?? DEFAULT_SKIN;
  } catch {
    return DEFAULT_SKIN;
  }
}

const skin = ref<SkinName>(readStored());

function apply(next: SkinName) {
  document.documentElement.dataset.skin = next;
}

export function setSkin(next: SkinName, opts: { persist?: boolean } = {}) {
  const { persist = true } = opts;
  if (persist) {
    try {
      localStorage.setItem(SKIN_STORAGE_KEY, next);
    } catch {
      /* 隐私模式禁用存储时忽略 */
    }
  }
  skin.value = next;
  apply(next);
}

/** 应用启动时调用一次，把持久化的皮肤写回 DOM（不重复写存储） */
export function initSkin() {
  const stored = readStored();
  skin.value = stored;
  apply(stored);
}

export function useSkin() {
  return {
    skin: readonly(skin),
    skins: SKINS,
    setSkin,
  };
}
