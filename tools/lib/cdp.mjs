/**
 * 极简 CDP 客户端：连上 WebView2 的调试端口，往页面里执行 JS。
 *
 * 批量下载和监控都不走应用自己的 UI，而是直接 invoke 后端命令——
 * 5000 条任务靠点界面是不可能点完的。这里只保留 evaluate 一个能力。
 */

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

export async function listPages(port = 9223) {
  const res = await fetch(`http://127.0.0.1:${port}/json/list`);
  return res.json();
}

export async function pickPage(port = 9223, tries = 20) {
  for (let i = 0; i < tries; i += 1) {
    try {
      const pages = (await listPages(port)).filter((t) => t.type === "page");
      const page =
        pages.find((t) => t.url === "http://tauri.localhost/") ??
        pages.find((t) => t.url.includes("tauri.localhost")) ??
        pages[0];
      if (page) return page;
    } catch {
      /* 应用还没起来，等下一轮 */
    }
    await sleep(500);
  }
  throw new Error(`连不上调试端口 ${port}，应用可能没带 --cdp 启动`);
}

export async function connect(port = 9223) {
  const page = await pickPage(port);
  const ws = new WebSocket(page.webSocketDebuggerUrl);
  const pending = new Map();
  let id = 0;

  await new Promise((resolve, reject) => {
    ws.onopen = resolve;
    ws.onerror = (e) => reject(new Error(`ws error: ${e.message ?? e}`));
  });

  ws.onmessage = (ev) => {
    const msg = JSON.parse(ev.data);
    if (!msg.id || !pending.has(msg.id)) return;
    const { res, rej } = pending.get(msg.id);
    pending.delete(msg.id);
    msg.error ? rej(new Error(JSON.stringify(msg.error))) : res(msg.result);
  };

  const send = (method, params = {}) => {
    const msgId = ++id;
    ws.send(JSON.stringify({ id: msgId, method, params }));
    return new Promise((res, rej) => pending.set(msgId, { res, rej }));
  };

  await send("Runtime.enable");

  return {
    /** 执行一段 JS 并取回值（支持 Promise） */
    async evaluate(expression) {
      const r = await send("Runtime.evaluate", {
        expression,
        returnByValue: true,
        awaitPromise: true,
      });
      if (r.exceptionDetails) {
        throw new Error(r.exceptionDetails.exception?.description ?? "页面里执行失败");
      }
      return r.result?.value;
    },
    /** 直接调后端命令，省得拼 window.__TAURI_INTERNALS__ */
    async invoke(cmd, args = null) {
      const payload = JSON.stringify({ cmd, args });
      return this.evaluate(
        `window.__TAURI_INTERNALS__.invoke(${JSON.stringify(cmd)}, ${JSON.stringify(args)})`,
      ).catch((e) => {
        throw new Error(`invoke ${cmd} 失败（${payload.slice(0, 120)}）：${e.message}`);
      });
    },
    close() {
      ws.close();
    },
  };
}

export { sleep };
