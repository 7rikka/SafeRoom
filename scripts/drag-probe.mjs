/**
 * 用 CDP 的拖拽拦截（Input.setInterceptDrags）做一次**真实**的 HTML5 拖拽：
 * 鼠标按下 → 移动（浏览器自己生成 dragstart）→ 拖到目标 → 放下。
 *
 * 和直接 dispatchEvent 的区别：这条路径会走渲染引擎的拖拽状态机，能验证
 * 「draggable 属性、图片抢拖拽源、drop 目标是否真的接收」这些只有真拖才暴露的问题。
 *
 *   node scripts/drag-probe.mjs 9223 '<sourceSel>' '<targetSel>'
 */
const port = process.argv[2] ?? "9223";
const srcSel = process.argv[3] ?? ".mod-card";
const dstSel = process.argv[4] ?? ".folder-card";

const list = await (await fetch(`http://127.0.0.1:${port}/json/list`)).json();
const page = list
  .filter((t) => t.type === "page")
  .find((t) => t.url === "http://tauri.localhost/");
if (!page) {
  console.error("没有找到主窗口 target");
  process.exit(1);
}

const ws = new WebSocket(page.webSocketDebuggerUrl);
let id = 0;
const pending = new Map();
const events = [];
ws.onmessage = (ev) => {
  const msg = JSON.parse(ev.data);
  if (msg.id && pending.has(msg.id)) {
    const { res, rej } = pending.get(msg.id);
    pending.delete(msg.id);
    msg.error ? rej(new Error(JSON.stringify(msg.error))) : res(msg.result);
    return;
  }
  events.push(msg);
};
const send = (method, params = {}) =>
  new Promise((res, rej) => {
    const msgId = ++id;
    pending.set(msgId, { res, rej });
    ws.send(JSON.stringify({ id: msgId, method, params }));
  });
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

await new Promise((r) => (ws.onopen = r));
await send("Runtime.enable");
await send("Input.setInterceptDrags", { enabled: true });

// 上一轮探针如果没走完 drop，浏览器会一直卡在「拖拽进行中」，后面的按下再也起不来拖拽。
// 先发一个 dragCancel 把状态机复位，否则会误判成「draggable 没生效」。
const reset = await send("Runtime.evaluate", {
  expression: `(() => {
    const el = document.querySelector(${JSON.stringify(srcSel)});
    const r = el?.getBoundingClientRect();
    return JSON.stringify(r ? { x: Math.round(r.left + r.width / 2), y: Math.round(r.top + r.height / 2) } : null);
  })()`,
  returnByValue: true,
});
const start = JSON.parse(reset.result.value);
if (start) {
  await send("Input.dispatchDragEvent", {
    type: "dragCancel",
    x: start.x,
    y: start.y,
    data: { items: [], dragOperationsMask: 1 },
  }).catch(() => {});
  await new Promise((r) => setTimeout(r, 120));
}

// 装一个事件探针：真拖的时候「dragover 有没有到、preventDefault 有没有被调、drop 有没有来」
// 只有这条链都通，Vue 的 @drop 才会跑，所以必须能看到中间状态
await send("Runtime.evaluate", {
  expression: `(() => {
    window.__dragLog = [];
    const src = document.querySelector(${JSON.stringify(srcSel)});
    const dst = document.querySelector(${JSON.stringify(dstSel)});
    const snap = (e) => ({
      t: e.type,
      types: e.dataTransfer ? [...e.dataTransfer.types] : null,
      effect: e.dataTransfer ? e.dataTransfer.dropEffect : null,
      prevented: e.defaultPrevented,
    });
    for (const el of [src, dst]) {
      if (!el) continue;
      for (const t of ["dragenter", "dragover", "drop", "dragleave"]) {
        el.addEventListener(t, (e) => {
          // 放在冒泡末尾读 defaultPrevented：此时 Vue 的监听已经跑过
          const rec = { ...snap(e), on: el === src ? "src" : "dst" };
          window.__dragLog.push(rec);
        });
      }
    }
    return true;
  })()`,
  returnByValue: true,
});

const rects = await send("Runtime.evaluate", {
  expression: `(() => {
    const vis = (el) => el && el.offsetParent !== null;
    const pick = (sel, fromEnd) => {
      const all = [...document.querySelectorAll(sel)].filter(vis);
      const el = fromEnd ? all[all.length - 1] : all[0];
      if (!el) return null;
      const r = el.getBoundingClientRect();
      return { x: Math.round(r.left + r.width / 2), y: Math.round(r.top + r.height / 2), n: all.length };
    };
    return JSON.stringify({ src: pick(${JSON.stringify(srcSel)}, false), dst: pick(${JSON.stringify(dstSel)}, false) });
  })()`,
  returnByValue: true,
});
const { src, dst } = JSON.parse(rects.result.value);
if (!src || !dst) {
  console.error("找不到源或目标元素", { src, dst });
  process.exit(1);
}
console.log("源", src, "→ 目标", dst);

// 按下 → 分几步移动（浏览器在这里自己发起 dragstart，我们拦下来拿 dragData）
await send("Input.dispatchMouseEvent", { type: "mousePressed", x: src.x, y: src.y, button: "left", buttons: 1, clickCount: 1 });
for (let step = 1; step <= 6; step += 1) {
  await send("Input.dispatchMouseEvent", {
    type: "mouseMoved",
    x: src.x + step * 12,
    y: src.y + step * 6,
    button: "left",
    buttons: 1,
  });
  await sleep(40);
}

const intercepted = events.find((e) => e.method === "Input.dragIntercepted");
if (!intercepted) {
  console.error("没有拦截到拖拽：这次拖动根本没起来（draggable / 事件绑定有问题）");
  process.exit(2);
}
const data = intercepted.params.data;
console.log("拦截到拖拽数据", JSON.stringify(data.items?.map((i) => ({ mime: i.mimeType, data: i.data })) ?? data));

// 拖到目标上再放下。三步都不能少：Chromium 的拖拽状态机要先 dragEnter 建"落点"，
// 只发 dragOver/drop 一个事件都不会派发出去（探针会看到空事件链）。
await send("Input.dispatchDragEvent", { type: "dragEnter", x: dst.x, y: dst.y, data });
await sleep(80);
await send("Input.dispatchDragEvent", { type: "dragOver", x: dst.x, y: dst.y, data });
await sleep(120);
await send("Input.dispatchDragEvent", { type: "drop", x: dst.x, y: dst.y, data });
await sleep(600);

const log = await send("Runtime.evaluate", {
  expression: "JSON.stringify((window.__dragLog ?? []).slice(-12))",
  returnByValue: true,
});
console.log("事件链", log.result.value);
console.log("已放下");
ws.close();
