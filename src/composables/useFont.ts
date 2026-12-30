import { readonly, ref } from "vue";
import { invoke } from "@tauri-apps/api/core";

/**
 * 界面字体：默认 / 系统已安装的字体 / 导入的外部字体文件。
 *
 * 选择本身存在 localStorage（`l4d2.font`），和明暗 / 配色 / 字号一样由每个窗口
 * 在首帧前自己套上，不用等 IPC；注意作用对象是 `--font`，等宽（`--mono`）不动。
 *
 * 外部字体文件的内容不走 asset 协议：字体跨源加载要过 CORS，asset 协议不带
 * `Access-Control-Allow-Origin`，`@font-face` 会被直接拦掉。改成 Rust 把字节
 * 通过 IPC 送过来，用 `FontFace` 注册成同源字体，再让 `--font` 指向它。
 *
 * 字体名最终落到 CSS 的 `font-family` 里，一律加引号并去掉引号 / 反斜杠 / 换行，
 * 防止名字里带奇怪字符把后面的回退栈吃掉。
 */

export const FONT_STORAGE_KEY = "l4d2.font";

/**
 * 和 skin-base.css 里 `--font` 的默认栈保持一致：选了某个字体之后，
 * 它缺的中文 / 符号仍然退到系统字体，不会变成豆腐块。
 */
export const DEFAULT_FONT_STACK =
  '"Segoe UI Variable Display", "Segoe UI", -apple-system, "PingFang SC", "Microsoft YaHei", "Noto Sans SC", sans-serif';

export type FontChoice =
  | { kind: "default" }
  | { kind: "system"; family: string }
  | { kind: "custom"; file: string; label: string };

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null;
}

/** 把 localStorage 里读出来的值收成合法的 FontChoice；认不出来一律回默认 */
function normalize(raw: unknown): FontChoice {
  if (isRecord(raw)) {
    if (raw.kind === "system" && typeof raw.family === "string" && raw.family.trim()) {
      return { kind: "system", family: raw.family.trim() };
    }
    if (raw.kind === "custom" && typeof raw.file === "string" && raw.file.trim()) {
      const file = raw.file.trim();
      const label =
        typeof raw.label === "string" && raw.label.trim()
          ? raw.label.trim()
          : file.replace(/\.[^.]+$/, "");
      return { kind: "custom", file, label };
    }
  }
  return { kind: "default" };
}

export function readFontChoice(): FontChoice {
  try {
    return normalize(JSON.parse(localStorage.getItem(FONT_STORAGE_KEY) || "null"));
  } catch {
    return { kind: "default" };
  }
}

/** CSS 字体名包成带引号的字符串 */
export function quoteFamily(family: string): string {
  return `"${family.replace(/["\\\r\n]/g, "")}"`;
}

const choice = ref<FontChoice>(readFontChoice());

/** 对外只读的当前选择（设置页的列表高亮用） */
export const fontChoice = readonly(choice);

/* ---------- 外部字体的 FontFace 注册（按文件缓存） ---------- */

let faceSeq = 0;
const loadedFaces = new Map<string, FontFace>();
const pendingFaces = new Map<string, Promise<string>>();

function hasTauri(): boolean {
  const internals = (window as unknown as { __TAURI_INTERNALS__?: { invoke?: unknown } })
    .__TAURI_INTERNALS__;
  return typeof internals?.invoke === "function";
}

/**
 * 把一个导入的字体文件注册成 FontFace，返回给 CSS 用的临时族名（`SR Custom N`）。
 *
 * 同一份文件只读一次：设置页列表里的预览和真正应用到界面都走这里，
 * 第二次直接拿缓存；并发调用共用同一个 Promise。
 */
export function loadCustomFace(file: string): Promise<string> {
  const ready = loadedFaces.get(file);
  if (ready) return Promise.resolve(ready.family);
  const running = pendingFaces.get(file);
  if (running) return running;
  if (!hasTauri()) return Promise.reject(new Error("浏览器预览模式下没有导入的字体"));

  const task = (async () => {
    const bytes = await invoke<ArrayBuffer>("custom_font_data", { file });
    if (!(bytes instanceof ArrayBuffer) || bytes.byteLength === 0) {
      throw new Error("字体文件读取失败");
    }
    // 族名用我们自己的序号，不依赖字体文件里写的名字（那可能是多套本地化名，
    // 也可能和系统里已装的同名撞车）
    const family = `SR Custom ${++faceSeq}`;
    const face = new FontFace(family, bytes);
    await face.load();
    document.fonts.add(face);
    loadedFaces.set(file, face);
    return family;
  })().finally(() => {
    pendingFaces.delete(file);
  });
  pendingFaces.set(file, task);
  return task;
}

/** 移除某份字体的注册（删掉导入的字体时调，别让它还占着内存） */
export function unloadCustomFace(file: string) {
  const face = loadedFaces.get(file);
  if (!face) return;
  loadedFaces.delete(file);
  try {
    document.fonts.delete(face);
  } catch {
    /* 已经不在集合里就算了 */
  }
}

/** 每次换字体的序号：异步读字体文件期间用户又换了一次，只有最后一次说了算 */
let paintSeq = 0;

async function paint(next: FontChoice) {
  const seq = ++paintSeq;
  const root = document.documentElement;
  if (next.kind === "system") {
    root.style.setProperty("--font", `${quoteFamily(next.family)}, ${DEFAULT_FONT_STACK}`);
    return;
  }
  if (next.kind === "custom") {
    try {
      const family = await loadCustomFace(next.file);
      if (seq !== paintSeq) return;
      root.style.setProperty("--font", `${quoteFamily(family)}, ${DEFAULT_FONT_STACK}`);
      return;
    } catch {
      // 文件被删了 / 坏了：退回默认字体，总比停在上一份字体上强
    }
  }
  if (seq === paintSeq) root.style.removeProperty("--font");
}

/** 换字体：立刻生效并记住（下次启动 / 其他窗口都能读到） */
export async function setFont(next: FontChoice): Promise<void> {
  choice.value = next;
  try {
    localStorage.setItem(FONT_STORAGE_KEY, JSON.stringify(next));
  } catch {
    /* 存储不可用时本次仍然生效 */
  }
  await paint(next);
}

/** 从 localStorage 重读并套用（托盘菜单 / 提醒窗在弹出前调，跟上主界面的改动） */
export function applyFont(): Promise<void> {
  const next = readFontChoice();
  choice.value = next;
  return paint(next);
}

/** 各窗口入口启动时调一次：首屏就按记住的字体显示 */
export function initFont(): Promise<void> {
  return applyFont();
}

export function useFont() {
  return { font: fontChoice, setFont, applyFont };
}
