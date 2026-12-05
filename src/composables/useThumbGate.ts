/**
 * 缩略图请求的并发闸口。
 *
 * 卡片列表一进库页就是几十张同时入视口，每张都要后端解码一次 JPEG。放开了跑
 * 会把 CPU 顶满（6 路已经能明显听到风扇），串行又慢；这里给一个固定配额，
 * 多出来的排队，前一张回来再放下一张。
 *
 * 只约束「取图」这一段，不碰渲染：图片回来之后浏览器自己决定什么时候解码。
 */
const MAX_ACTIVE = 4;

let active = 0;
const waiting: (() => void)[] = [];

/** 排队执行一次取图。任务本身抛错也会把名额还回去，不会把队列卡死。 */
export function withThumbSlot<T>(task: () => Promise<T>): Promise<T> {
  return new Promise<T>((resolve, reject) => {
    const start = () => {
      active += 1;
      task()
        .then(resolve, reject)
        .finally(() => {
          active -= 1;
          const next = waiting.shift();
          if (next) next();
        });
    };
    if (active < MAX_ACTIVE) start();
    else waiting.push(start);
  });
}
