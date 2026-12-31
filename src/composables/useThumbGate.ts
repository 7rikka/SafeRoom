/**
 * 缩略图请求的并发闸口。
 *
 * 卡片列表一进库页就是几十张同时入视口，每张都要后端解码一次 JPEG。放开了跑
 * 会把 CPU 顶满（6 路已经能明显听到风扇），串行又慢；这里给一个固定配额，
 * 多出来的排队，前一张回来再放下一张。
 *
 * 只约束「取图」这一段，不碰渲染：图片回来之后浏览器自己决定什么时候解码。
 *
 * 支持 AbortSignal：卡片滚出视口时取消排队中的请求，避免快速滚过几百张卡片后
 * 队列里堆满已经离屏的旧请求，既白刷后端日志，又把当前屏的封面堵在后面。
 */
const MAX_ACTIVE = 4;

let active = 0;
interface Waiter {
  start: () => void;
  signal?: AbortSignal;
  onAbort?: () => void;
}
const waiting: Waiter[] = [];

function release() {
  const next = waiting.shift();
  if (!next) return;
  if (next.signal && next.onAbort) next.signal.removeEventListener("abort", next.onAbort);
  next.start();
}

/** 排队执行一次取图。任务本身抛错也会把名额还回去，不会把队列卡死。 */
export function withThumbSlot<T>(task: () => Promise<T>, signal?: AbortSignal): Promise<T> {
  return new Promise<T>((resolve, reject) => {
    const abortErr = () => new DOMException("缩略图请求已取消", "AbortError");
    if (signal?.aborted) {
      reject(abortErr());
      return;
    }
    const start = () => {
      if (signal?.aborted) {
        reject(abortErr());
        release();
        return;
      }
      active += 1;
      task()
        .then(resolve, reject)
        .finally(() => {
          active -= 1;
          release();
        });
    };
    if (active < MAX_ACTIVE) {
      start();
      return;
    }
    const entry: Waiter = { start, signal };
    if (signal) {
      entry.onAbort = () => {
        const i = waiting.indexOf(entry);
        if (i >= 0) {
          waiting.splice(i, 1);
          reject(abortErr());
        }
      };
      signal.addEventListener("abort", entry.onAbort, { once: true });
    }
    waiting.push(entry);
  });
}
