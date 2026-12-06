/**
 * 给文档抓一套界面截图（不参与构建，只在改写 README / 手册时手动跑一次）。
 *
 *   node scripts/doc-shots.mjs [端口] [输出目录]
 *
 * 前提：应用带 --remote-debugging-port 跑着，且打开了真实库（截图里有真数据）。
 * 只负责「导航 + 截图」，不修改任何配置：主题、显示方式回到浅色/表格后归位。
 */
import { mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";

const port = process.argv[2] ?? "9223";
const outDir = process.argv[3] ?? "docs/manual";
mkdirSync(outDir, { recursive: true });

const pages = await (await fetch(`http://127.0.0.1:${port}/json/list`)).json();
// 主窗口 URL 是主机根路径；debug.html / notify.html 会排在前面抢走 target
const page = pages.find((t) => t.type === "page" && /^https?:\/\/[^/]+\/$/.test(t.url));
if (!page) {
  console.error("没找到主窗口 target，应用没启动或没开调试端口");
  process.exit(1);
}

const ws = new WebSocket(page.webSocketDebuggerUrl);
const pending = new Map();
let seq = 0;
const send = (method, params = {}) =>
  new Promise((resolve, reject) => {
    const id = ++seq;
    pending.set(id, { resolve, reject });
    ws.send(JSON.stringify({ id, method, params }));
  });
await new Promise((resolve, reject) => {
  ws.onopen = resolve;
  ws.onerror = (e) => reject(new Error(String(e.message ?? e)));
  ws.onmessage = (ev) => {
    const msg = JSON.parse(ev.data);
    const slot = msg.id && pending.get(msg.id);
    if (!slot) return;
    pending.delete(msg.id);
    msg.error ? slot.reject(new Error(JSON.stringify(msg.error))) : slot.resolve(msg.result);
  };
});
await send("Runtime.enable");
await send("Page.enable");

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

/** 求值：表达式按语句包一层，失败时把页面里的异常打出来 */
async function js(code) {
  const r = await send("Runtime.evaluate", {
    expression: `(() => { ${code} })()`,
    returnByValue: true,
    awaitPromise: true,
  });
  if (r.exceptionDetails) throw new Error(r.exceptionDetails.exception?.description ?? "eval failed");
  return r.result?.value;
}

/** 点侧栏（文字带徽章数字，只能 startsWith） */
const nav = (label) => js(`
  const b = [...document.querySelectorAll('.nav-item')]
    .find((x) => x.textContent.trim().startsWith(${JSON.stringify(label)}));
  if (!b) return 'no nav';
  b.click(); return 'ok';`);

/** 只在「当前可见的那一页」里点，避免点到 v-show 藏起来的同名按钮 */
const clickIn = (selector, text) => js(`
  const page = [...document.querySelectorAll('.page')].find((e) => e.offsetParent !== null);
  if (!page) return 'no page';
  const el = [...page.querySelectorAll(${JSON.stringify(selector)})]
    .find((x) => x.textContent.trim().startsWith(${JSON.stringify(text)}));
  if (!el) return 'no ' + ${JSON.stringify(text)};
  el.click(); return 'ok';`);

const clickAt = (selector, index) => js(`
  const page = [...document.querySelectorAll('.page')].find((e) => e.offsetParent !== null);
  if (!page) return 'no page';
  const el = page.querySelectorAll(${JSON.stringify(selector)})[${index}];
  if (!el) return 'no el';
  el.click(); return 'ok';`);

async function shot(name) {
  const r = await send("Page.captureScreenshot", { format: "png" });
  const file = join(outDir, `${name}.png`);
  writeFileSync(file, Buffer.from(r.data, "base64"));
  console.log(`  → ${file}`);
}

async function step(name, code, wait = 900) {
  const info = await js(code);
  await sleep(wait);
  if (info !== "ok") console.log(`  ! ${name}: ${info}`);
  await shot(name);
}

// 统一从浅色 + 展开侧栏开始
await js(`
  const light = [...document.querySelectorAll('.skin-btn')].find((b) => b.textContent.trim() === '浅色');
  if (light && !light.classList.contains('active')) light.click();
  return 'ok';`);
await sleep(500);

// —— 首页
await nav("首页");
await sleep(800);
await shot("01-home");

// —— MOD 库：三种显示方式
await nav("MOD 库");
await sleep(1400);
await clickAt(".view-btn", 0);
await sleep(900);
await shot("02-library-list");

await clickAt(".view-btn", 1);
await sleep(1400);
await shot("03-library-card");

await clickAt(".view-btn", 2);
await sleep(1400);
await shot("04-library-thumb");

// —— 详情抽屉（回到表格点第一行）
await clickAt(".view-btn", 0);
await sleep(900);
const opened = await js(`
  const page = [...document.querySelectorAll('.page')].find((e) => e.offsetParent !== null);
  const row = page && page.querySelector('.table .row');
  if (!row) return 'no row';
  row.click(); return 'ok';`);
await sleep(1500);
if (opened === "ok") await shot("05-detail");
else console.log(`  ! 详情抽屉: ${opened}`);
await js(`
  const mask = document.querySelector('.drawer-mask, .drawer .close, .drawer [aria-label="关闭"]');
  if (mask) mask.click();
  document.body.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }));
  return 'ok';`);
await sleep(600);

// —— 工坊
await nav("工坊");
await sleep(1200);
await shot("06-workshop");

// —— 下载
await nav("下载");
await sleep(900);
await shot("07-downloads");

// —— 工具箱六个页签
await nav("工具箱");
await sleep(1000);
for (const [tab, name] of [
  ["喷漆制作", "08-toolbox-spray"],
  ["VPK 工具", "09-toolbox-vpk"],
  ["VTF 解析", "10-toolbox-vtf"],
  ["自定义准星", "11-toolbox-crosshair"],
  ["SteamID", "12-toolbox-steamid"],
  ["服务器", "13-toolbox-servers"],
]) {
  await js(`
    const page = [...document.querySelectorAll('.page')].find((e) => e.offsetParent !== null);
    const t = [...(page?.querySelectorAll('.tab') ?? [])].find((x) => x.textContent.trim().startsWith(${JSON.stringify(tab)}));
    if (!t) return 'no tab';
    t.click(); return 'ok';`);
  await sleep(1200);
  await shot(name);
}

// —— 设置
await nav("设置");
await sleep(1200);
await shot("14-settings");

// —— 深色首页（顺手验证两套皮肤都正常）
await js(`
  const dark = [...document.querySelectorAll('.skin-btn')].find((b) => b.textContent.trim() === '深色');
  if (dark) dark.click();
  return 'ok';`);
await sleep(500);
await nav("首页");
await sleep(900);
await shot("15-dark-home");
await js(`
  const light = [...document.querySelectorAll('.skin-btn')].find((b) => b.textContent.trim() === '浅色');
  if (light) light.click();
  return 'ok';`);
await sleep(400);

console.log("done");
ws.close();
