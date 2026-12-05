#!/usr/bin/env node
/**
 * 强制 GC 后再量内存。
 *
 *   node scripts/cdp-gc.mjs 9223
 *
 * 为什么要这一步：扫描结果、缩略图解码缓冲、Vue 的临时对象都是一次性的，
 * Chromium 不会立刻回收，`performance.memory` 与进程工作集里能看到几百 MB 的
 * 「垃圾峰值」（实测 5000 条库刚进页面时 JS 堆 306 MB，GC 后 21 MB）。
 * 报内存必须先 collectGarbage，否则量的是瞬时分配量，不是占用。
 */
const port = process.argv[2] ?? "9223";
const list = await (await fetch(`http://127.0.0.1:${port}/json/list`)).json();
const pages = list.filter((t) => t.type === "page" && /tauri\.localhost/.test(t.url || ""));
const page = pages.find((t) => /SafeRoom/.test(t.title || "")) ?? pages[0];
if (!page) {
  console.error("没有找到主窗口页面");
  process.exit(1);
}
const ws = new WebSocket(page.webSocketDebuggerUrl);
await new Promise((r) => ws.addEventListener("open", r));
const send = (method, params = {}) =>
  new Promise((res) => {
    const id = Math.floor(Math.random() * 1e9);
    const onMsg = (ev) => {
      const msg = JSON.parse(ev.data);
      if (msg.id === id) {
        ws.removeEventListener("message", onMsg);
        res(msg);
      }
    };
    ws.addEventListener("message", onMsg);
    ws.send(JSON.stringify({ id, method, params }));
  });

await send("HeapProfiler.enable");
await send("HeapProfiler.collectGarbage");
await new Promise((r) => setTimeout(r, 1200));
const after = await send("Runtime.evaluate", {
  expression:
    "JSON.stringify({heapMB:+(performance.memory.usedJSHeapSize/1048576).toFixed(1),nodes:document.getElementsByTagName('*').length})",
  returnByValue: true,
});
console.log(after.result?.result?.value ?? "(no result)");
ws.close();
