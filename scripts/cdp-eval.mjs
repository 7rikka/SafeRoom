/**
 * 按 URL 片段选页面并执行 JS（cdp.mjs 只认第一个 target，多窗口时不够用）。
 *
 *   node scripts/cdp-eval.mjs <port> <url片段> <表达式> [等待ms]
 *
 * 例：node scripts/cdp-eval.mjs 9223 "tauri.localhost/" "await invoke('mods_scan')"
 */
const port = process.argv[2] ?? "9223";
const match = process.argv[3] ?? "tauri.localhost/";
const expression = process.argv[4] ?? "document.title";
const waitMs = Number(process.argv[5] ?? 1500);

// 调试端口可能只绑在 ::1（见 verify.mjs 的说明），CDP_HOST="[::1]" 可覆盖
const host = process.env.CDP_HOST ?? "127.0.0.1";
const list = await (await fetch(`http://${host}:${port}/json/list`)).json();
const pages = list.filter((t) => t.type === "page");
// `=url` 表示精确匹配（主窗口和调试窗口的 URL 有包含关系，用 includes 会撞车）
const exact = match.startsWith("=");
const page = exact
  ? pages.find((t) => t.url === match.slice(1))
  : pages.find((t) => t.url.includes(match)) ?? pages[0];
if (!page) {
  console.error("没有匹配的页面 target");
  process.exit(1);
}

const ws = new WebSocket(page.webSocketDebuggerUrl);
let id = 0;
const pending = new Map();
ws.onmessage = (ev) => {
  const msg = JSON.parse(ev.data);
  if (msg.id && pending.has(msg.id)) {
    pending.get(msg.id)(msg);
    pending.delete(msg.id);
  }
};
const send = (method, params = {}) =>
  new Promise((res) => {
    const msgId = ++id;
    pending.set(msgId, res);
    ws.send(JSON.stringify({ id: msgId, method, params }));
  });

await new Promise((r) => (ws.onopen = r));
await send("Runtime.enable");

const run = await send("Runtime.evaluate", {
  expression,
  awaitPromise: true,
  returnByValue: true,
});
await new Promise((r) => setTimeout(r, waitMs));

console.log("url:", page.url);
console.log(
  "RESULT:",
  JSON.stringify(run.result?.result?.value ?? run.result?.exceptionDetails ?? run, null, 2),
);
ws.close();
