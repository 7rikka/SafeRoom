/**
 * 音频预览的音量：全局只有一个值，下一个文件接着用上一个的量。
 *
 * 原来 `<audio controls>` 完全交给浏览器：抽屉一关（元素销毁）、或者换一个文件
 * 重开预览，音量就回到 100%。试听一串音效时几乎每开一个都要重新往下拖一次滑块。
 *
 * 这里把「音量 + 静音」存在模块级变量里，并落到 localStorage：
 * - 元素一挂上就去套（[`applyVolume`]），所以在浏览器自己的音量条还没画稳之前
 *   就已经是上次的值；
 * - 用户拖滑块 / 点静音后由 [`rememberVolume`] 记下来；
 * - 重启应用也还是这个量（跟 `l4d2.motion`、`l4d2.fontScale` 一样存 localStorage）。
 */

const VOLUME_KEY = "l4d2.audioVolume";
const MUTED_KEY = "l4d2.audioMuted";

function readVolume(): number {
  const raw = localStorage.getItem(VOLUME_KEY);
  if (raw === null) return 1;
  const n = Number(raw);
  // 存坏了（手改过、或者是 NaN）就退回默认满音量
  return Number.isFinite(n) ? Math.min(1, Math.max(0, n)) : 1;
}

function readMuted(): boolean {
  return localStorage.getItem(MUTED_KEY) === "1";
}

let volume = readVolume();
let muted = readMuted();

/**
 * 把记住的音量套到元素上。
 *
 * 元素刚创建、换 `src`、以及 `loadedmetadata` 之后都调一次——这几处浏览器都可能
 * 把内部状态重置成默认值，重复设置是幂等的。
 */
export function applyVolume(el: HTMLAudioElement) {
  if (el.volume !== volume) el.volume = volume;
  if (el.muted !== muted) el.muted = muted;
}

/**
 * 记住用户刚调出来的音量。挂在 `volumechange` 上：拖滑块、点扬声器、按键盘
 * 上下键都会触发，不用挨个绑。
 */
export function rememberVolume(el: HTMLAudioElement) {
  if (el.volume === volume && el.muted === muted) return;
  volume = el.volume;
  muted = el.muted;
  try {
    localStorage.setItem(VOLUME_KEY, String(volume));
    localStorage.setItem(MUTED_KEY, muted ? "1" : "0");
  } catch {
    // 存储被禁（隐私模式）也不该让预览挂掉，只是记不住而已
  }
}

/**
 * 当前音量（0~1，静音时为 0）。Web Audio 试听排程不走 `<audio>` 元素，拿不到
 * [`applyVolume`]，直接读这里。
 */
export function previewGain(): number {
  return muted ? 0 : volume;
}

/** 记住的音量档位（0~1，静音时仍保留静音前的值） */
export function previewVolume(): number {
  return volume;
}

export function previewMuted(): boolean {
  return muted;
}

/**
 * 试听面板的滑块 / 静音按钮调用：更新模块级音量并写入 localStorage。
 * 调用方随后负责把它套到正在播的音频节点上（[`applyVolume`] / Web Audio 的 master gain）。
 */
export function setPreviewVolume(nextVolume: number, nextMuted: boolean): void {
  const v = Number.isFinite(nextVolume) ? Math.min(1, Math.max(0, nextVolume)) : 1;
  volume = v;
  muted = nextMuted;
  try {
    localStorage.setItem(VOLUME_KEY, String(volume));
    localStorage.setItem(MUTED_KEY, muted ? "1" : "0");
  } catch {
    // 存储被禁（隐私模式）也不该让预览挂掉，只是记不住而已
  }
}
