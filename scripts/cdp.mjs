/**
 * 通过 WebView2 的远程调试端口给桌面应用截图 / 取值。
 *
 *   node scripts/cdp.mjs <port> <out.png> [先执行的 JS] [等待毫秒]
 *
 * 应用需要带 --remote-debugging-port 启动，例如：
 *   WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS="--remote-debugging-port=9223" ./SafeRoom.exe
 */
import { writeFileSync } from "node:fs";

const port = process.argv[2] ?? "9223";
const outFile = process.argv[3] ?? "shot.png";
const preScript = process.argv[4] ?? "";
const waitMs = Number(process.argv[5] ?? 1200);
const probe = process.argv[6] ?? "";

// 调试端口可能只绑在 ::1（见 verify.mjs 的说明），CDP_HOST="[::1]" 可覆盖
const host = process.env.CDP_HOST ?? "127.0.0.1";
async function targets() {
  const res = await fetch(`http://${host}:${port}/json/list`);
  return res.json();
}

function connect(url) {
  return new Promise((resolve, reject) => {
    const ws = new WebSocket(url);
    const pending = new Map();
    let id = 0;
    ws.onopen = () =>
      resolve({
        send(method, params = {}) {
          const msgId = ++id;
          ws.send(JSON.stringify({ id: msgId, method, params }));
          return new Promise((res, rej) => pending.set(msgId, { res, rej }));
        },
        close: () => ws.close(),
      });
    ws.onerror = (e) => reject(new Error(`ws error: ${e.message ?? e}`));
    ws.onmessage = (ev) => {
      const msg = JSON.parse(ev.data);
      if (msg.id && pending.has(msg.id)) {
        const { res, rej } = pending.get(msg.id);
        pending.delete(msg.id);
        msg.error ? rej(new Error(JSON.stringify(msg.error))) : res(msg.result);
      }
    };
  });
}

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

const list = await targets();
const pages = list.filter((t) => t.type === "page");
// 多窗口时用 CDP_URL_MATCH 选目标：`=url` 精确匹配，否则按包含匹配
const match = process.env.CDP_URL_MATCH ?? "";
const page = match
  ? (match.startsWith("=")
      ? pages.find((t) => t.url === match.slice(1))
      : pages.find((t) => t.url.includes(match))) ?? pages[0]
  : pages[0] ?? list[0];
if (!page) {
  console.error("没有找到页面 target，应用可能没启动或没开调试端口");
  process.exit(1);
}

const client = await connect(page.webSocketDebuggerUrl);
await client.send("Runtime.enable");
await client.send("Page.enable");

// 等应用把首屏数据渲染出来
let cards = 0;
for (let i = 0; i < 40; i += 1) {
  const r = await client.send("Runtime.evaluate", {
    expression: "document.querySelectorAll('.mod-card').length",
    returnByValue: true,
  });
  cards = r.result?.value ?? 0;
  if (cards > 0) break;
  await sleep(250);
}

if (preScript) {
  await client.send("Runtime.evaluate", { expression: preScript, awaitPromise: true });
  await sleep(waitMs);
}

const dump = await client.send("Runtime.evaluate", {
  expression: `(() => {
    const txt = (sel) => [...document.querySelectorAll(sel)].map((e) => e.textContent.trim());
    return {
      title: document.title,
      modCards: txt('.mod-card'),
      sidebar: txt('.nav-item'),
      statLabels: txt('.stat, .stat-row'),
      bodyText: document.body.innerText.slice(0, 1400),
    };
  })()`,
  returnByValue: true,
});

// 窗口被别的窗口盖住时 captureScreenshot 会返回上一帧（截图看着像没生效）。
// 先让它到前台，否则「脚本改了但画面没变」这种误判很容易骗到自己。
// 最小化状态下单靠 bringToFront 也拿不到新帧，得先把窗口恢复正常。
try {
  const win = await client.send("Browser.getWindowForTarget", { targetId: page.id });
  await client.send("Browser.setWindowBounds", { windowId: win.windowId, bounds: { windowState: "normal" } });
  await sleep(300);
} catch {
  // 老版本 WebView2 没有 Browser 域，退化成只提到前台
}
await client.send("Page.bringToFront");
await sleep(400);
const shot = await client.send("Page.captureScreenshot", { format: "png" });
writeFileSync(outFile, Buffer.from(shot.data, "base64"));

if (probe) {
  const r = await client.send("Runtime.evaluate", {
    expression: probe,
    returnByValue: true,
    awaitPromise: true,
  });
  console.log("PROBE:", JSON.stringify(r.result?.value ?? r.result ?? r, null, 2));
}

console.log(JSON.stringify(dump.result?.value ?? dump, null, 2));
console.log(`\nscreenshot -> ${outFile} (card 数: ${cards})`);
client.close();
