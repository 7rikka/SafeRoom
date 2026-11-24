/**
 * 多页面巡检：依次点击左侧导航，逐页截图 + 抽取可见文本。
 *
 *   node scripts/verify.mjs [port] [outdir]
 *
 * 应用需要带调试端口启动（npm run app -- --cdp=9223 --wait）。
 * 额外动作可用第 3 个参数传入，例如：
 *   node scripts/verify.mjs 9223 shots "home:工坊"
 */
import { mkdirSync, writeFileSync } from "node:fs";

const port = process.argv[2] ?? "9223";
const outDir = process.argv[3] ?? "shots";
const only = process.argv[4] ?? "";

mkdirSync(outDir, { recursive: true });

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

// WebView2 有时只把调试端口绑在 ::1 上（IPv4 那头还在 TIME_WAIT 就会这样），
// 所以主机名留个口子：CDP_HOST="[::1]" node scripts/verify.mjs
const host = process.env.CDP_HOST ?? "127.0.0.1";
const targets = await (await fetch(`http://${host}:${port}/json/list`)).json();
// 多窗口时默认挑主窗口：提醒窗口 / 调试窗口也在 target 列表里，
// 取「第一个 page」会落到 notify.html，后面所有导航点击都报 nav not found。
const pages = targets.filter((t) => t.type === "page");
const match = process.env.CDP_URL_MATCH ?? "";
const page =
  (match.startsWith("=")
    ? pages.find((t) => t.url === match.slice(1))
    : pages.find((t) => t.url.endsWith("tauri.localhost/"))) ??
  pages[0] ??
  targets[0];
if (!page) {
  console.error("没有找到页面 target");
  process.exit(1);
}

const ws = new WebSocket(page.webSocketDebuggerUrl);
const pending = new Map();
let seq = 0;
const send = (method, params = {}) => {
  const id = ++seq;
  ws.send(JSON.stringify({ id, method, params }));
  return new Promise((res, rej) => pending.set(id, { res, rej }));
};
ws.onmessage = (ev) => {
  const msg = JSON.parse(ev.data);
  if (msg.id && pending.has(msg.id)) {
    const { res, rej } = pending.get(msg.id);
    pending.delete(msg.id);
    msg.error ? rej(new Error(JSON.stringify(msg.error))) : res(msg.result);
  }
};
await new Promise((res, rej) => {
  ws.onopen = res;
  ws.onerror = (e) => rej(new Error(String(e.message ?? e)));
});

await send("Runtime.enable");
await send("Page.enable");

// 窗口有 DPI 缩放时，CSS 视口比 tauri.conf.json 里的逻辑尺寸小；
// 截图又是按设备视口裁的，所以覆盖尺寸必须用实测值，否则右边会被切掉。
const vp = await send("Runtime.evaluate", {
  expression: "({ w: window.innerWidth, h: window.innerHeight, dpr: window.devicePixelRatio })",
  returnByValue: true,
});
const { w: vw, h: vh } = vp.result.value;
await send("Emulation.setDeviceMetricsOverride", {
  width: vw,
  height: vh,
  deviceScaleFactor: 1,
  mobile: false,
});
console.log(`viewport: ${vw}x${vh} (dpr ${vp.result.value.dpr})`);

async function evaluate(expression) {
  const r = await send("Runtime.evaluate", {
    expression,
    returnByValue: true,
    awaitPromise: true,
  });
  if (r.exceptionDetails) {
    return { __error: r.exceptionDetails.text ?? "eval error" };
  }
  return r.result?.value;
}

async function shot(name) {
  const s = await send("Page.captureScreenshot", { format: "png" });
  const file = `${outDir}/${name}.png`;
  writeFileSync(file, Buffer.from(s.data, "base64"));
  return file;
}

/** 点击左侧导航（按可见文字） */
async function nav(label) {
  return evaluate(`(() => {
    const btn = [...document.querySelectorAll('.nav-item')].find(
      (b) => b.textContent.trim().startsWith(${JSON.stringify(label)})
    );
    if (!btn) return 'nav not found: ' + ${JSON.stringify(label)};
    btn.click();
    return 'ok';
  })()`);
}

const PAGES = [
  { key: "home", label: "首页" },
  { key: "library", label: "MOD 库" },
  { key: "workshop", label: "工坊" },
  { key: "settings", label: "设置" },
];

const report = {};

for (const p of PAGES) {
  if (only && !only.includes(p.key)) continue;
  const clickResult = await nav(p.label);
  await sleep(900);
  const info = await evaluate(`(() => {
    // 所有 view 都用 v-show 常驻 DOM，只取可见的那个
    const views = [...document.querySelectorAll('section.view')];
    const view = views.find((e) => e.offsetParent !== null) ?? null;
    return {
      heading: view?.querySelector('h1')?.textContent?.trim() ?? null,
      navActive: [...document.querySelectorAll('.nav-item.active')].map((e) => e.textContent.trim()),
      cards: view ? view.querySelectorAll('.mod-card').length : 0,
      dialogs: document.querySelectorAll('.dialog, .drawer').length,
      buttons: view
        ? [...view.querySelectorAll('button')].map((b) => b.textContent.trim()).filter(Boolean).slice(0, 30)
        : [],
      text: (view?.innerText ?? '').replace(/\\n{2,}/g, '\\n').slice(0, 1800),
    };
  })()`);
  const file = await shot(p.key);
  report[p.key] = { clickResult, shot: file, ...info };
}

console.log(JSON.stringify(report, null, 2));
ws.close();
