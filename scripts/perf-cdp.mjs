#!/usr/bin/env node
/**
 * 性能测试采样器：连上 WebView2 的 CDP，在**真实页面**里量 A/B/C 组指标。
 *
 *   node scripts/perf-cdp.mjs --view=grid --count=5000
 *   node scripts/perf-cdp.mjs --view=list --count=2000 --out=report/perf/c2000-list.json
 *
 * 前提：app 已经带 `--remote-debugging-port=9223` 跑起来，且指向被测库。
 *
 * 为什么不在 Node 侧算时间：切页、首屏、滚动掉帧都是「页面内」的事，
 * 跨进程取样会把 IPC 往返混进结果里。这里只把一段脚本注入 Runtime.evaluate，
 * 时间点全用页面的 performance.now()，Node 只负责搬运和汇总。
 *
 * 输出（stdout，一份 JSON）：
 *   view / count / firstScreenMs / fps{p50,p95,p99,long} / dom{nodes,cards,rows}
 *   / mem{heapMB} / grid{rowHeight,totalHeight,heights[],bottomGap} / asserts[]
 */
import { spawnSync } from "node:child_process";
import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, resolve } from "node:path";

const argOf = (name, dflt) => {
  const hit = process.argv.slice(2).find((a) => a === `--${name}` || a.startsWith(`--${name}=`));
  if (!hit) return dflt;
  const v = hit.includes("=") ? hit.split("=").slice(1).join("=") : "";
  return v === "" ? true : v;
};

const PORT = Number(argOf("port", "9223"));
const VIEW = argOf("view", "grid");
const COUNT = Number(argOf("count", "0"));
const OUT = argOf("out", null);

/** ---------- CDP 连接 ---------- */

async function attach(port) {
  for (let i = 0; i < 120; i += 1) {
    try {
      const list = await (await fetch(`http://127.0.0.1:${port}/json/list`)).json();
      // 主窗口的 url 是 http://tauri.localhost/（不是 index.html），托盘菜单和提醒小窗
      // 是另外两个 tauri.localhost 页面 —— 按标题挑主窗口，挑不到才退回第一个 page
      const pages = list.filter((t) => t.type === "page" && /tauri\.localhost/.test(t.url || ""));
      const page =
        pages.find((t) => /SafeRoom/.test(t.title || "")) ?? pages[0] ?? null;
      if (page) {
        const ws = new WebSocket(page.webSocketDebuggerUrl);
        const pending = new Map();
        let id = 0;
        ws.addEventListener("message", (ev) => {
          const msg = JSON.parse(ev.data);
          if (msg.id && pending.has(msg.id)) {
            pending.get(msg.id)(msg);
            pending.delete(msg.id);
          }
        });
        await new Promise((r, j) => {
          ws.addEventListener("open", r);
          ws.addEventListener("error", j);
        });
        const send = (method, params = {}) =>
          new Promise((res) => {
            const mid = ++id;
            pending.set(mid, res);
            ws.send(JSON.stringify({ id: mid, method, params }));
          });
        return { ws, send, page };
      }
    } catch {
      // 端口还没起来，继续等
    }
    await new Promise((r) => setTimeout(r, 250));
  }
  throw new Error(`CDP 端口 ${port} 连不上（app 没起？没带 --remote-debugging-port？）`);
}

/** 在页面里跑一段表达式，返回值按 JSON 取回 */
async function evalPage(send, expr, timeoutMs = 180000) {
  const res = await send("Runtime.evaluate", {
    expression: expr,
    awaitPromise: true,
    returnByValue: true,
    timeout: timeoutMs,
  });
  if (res.result?.exceptionDetails) {
    throw new Error(
      "页面脚本异常：" +
        (res.result.exceptionDetails.exception?.description ??
          JSON.stringify(res.result.exceptionDetails)),
    );
  }
  return res.result?.result?.value;
}

/** ---------- 页面内测量逻辑（作为一个函数整体注入） ---------- */

async function pageMeasure(opt) {
  const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
  const q = (sel) => document.querySelector(sel);
  const qa = (sel) => Array.from(document.querySelectorAll(sel));
  const now = () => performance.now();

  /** 等条件成立，返回等待毫秒数；超时返回 -1 */
  async function waitFor(fn, timeout = 60000, interval = 30) {
    const t0 = now();
    for (;;) {
      let ok = false;
      try {
        ok = fn();
      } catch {
        ok = false;
      }
      if (ok) return now() - t0;
      if (now() - t0 > timeout) return -1;
      await sleep(interval);
    }
  }

  const LABELS = { grid: "大图", thumb: "缩略图", list: "表格" };

  /**
   * 等「启动自己的跳转」落定。
   *
   * 应用在设置加载完（异步）之后才会按 `startView` 跳到首页/库页。采样器如果
   * 在这之前就点导航，点击会被这次启动跳转覆盖 —— 现象是 active 变回「首页」、
   * 库页 display:none、所有 rect 为 0，然后首屏一直等到超时。
   * 这个等待不计入首屏（首屏从我们自己的点击算起），只影响冷启动后的准备时间。
   */
  async function waitBootSettled(max = 20000) {
    const t0 = now();
    let last = null;
    let since = t0;
    while (now() - t0 < max) {
      const cur = q(".nav-item.active")?.textContent?.trim() ?? null;
      if (cur === null || cur !== last) {
        last = cur;
        since = now();
      } else if (now() - since >= 700) {
        return Math.round(now() - t0);
      }
      await sleep(100);
    }
    return -1;
  }

  /**
   * 等启动流程走完：设置加载 → 按 startView 跳转 → 扫描出条目数。
   *
   * 只等「导航高亮稳定」不够：startView 是 home 时，它晚到的跳转和当前的「首页」
   * 一模一样，从外部看不出还没发生；5000 条时扫描更久，这条晚到的跳转就会把
   * 采样器的点击顶掉（实测 active 变回「首页」、库页 display:none、rect 全 0）。
   * 侧栏的条数徽标要等扫描结束才出现，用它当「启动完成」的信号最可靠。
   */
  async function waitAppReady(count, max = 120000) {
    const t0 = now();
    const badge = () => (q(".nav-item.has-badge")?.textContent ?? "").replace(/\D/g, "");
    const got = await waitFor(
      () => (count > 0 ? Number(badge()) === count : badge() !== ""),
      max,
      80,
    );
    const settled = await waitBootSettled(20000);
    return { badgeMs: got < 0 ? -1 : Math.round(now() - t0), settled };
  }

  /** 确保在库页、且是目标视图 */
  async function goLibrary(view) {
    const navItem = qa(".nav-item").find((el) => (el.textContent || "").includes("MOD 库"));
    // 六个页面是保活切换（切换后旧页只是 display:none，DOM 还在），
    // 所以「能 query 到 .list-body」并不代表正停在库页 —— 必须看导航的高亮项
    const activeNav = q(".nav-item.active");
    const onLibrary = !!activeNav && (activeNav.textContent || "").includes("MOD 库");
    const t0 = now();
    if (!onLibrary) {
      if (!navItem) throw new Error("找不到「MOD 库」导航项");
      navItem.click();
      // 2000/5000 条的库首次扫描要十几秒，这期间 `.list-body` 还没挂（页面上是骨架屏），
      // 所以「页面可见」和「骨架出现」都算进页面，别在这里提前判死
      const ok = await waitFor(() => {
        const nav = q(".nav-item.active");
        if (!nav || !(nav.textContent || "").includes("MOD 库")) return false;
        const page = q(".list-body")?.closest(".page");
        if (page && getComputedStyle(page).display !== "none") return true;
        return q(".skeleton-table") !== null;
      }, 120000);
      if (ok < 0) throw new Error("库页没打开");
      // 页面「存在」不等于「可见」：保活页面可能还挂着 display:none，
      // 这时候量出来所有 rect 都是 0，行高 2px、总高 0，断言会全部「通过」——纯假绿
      const shown = await waitFor(
        () => (q(".list-body")?.getBoundingClientRect().width ?? 0) > 0,
        60000,
      );
      if (shown < 0) throw new Error("库页打开了但布局宽度为 0（窗口隐藏？）");
    }
    const btn = qa(".view-switch .view-btn").find((b) =>
      (b.getAttribute("aria-label") || "").startsWith(LABELS[view]),
    );
    if (!btn) throw new Error(`找不到「${LABELS[view]}」视图按钮`);
    if (btn.getAttribute("aria-pressed") !== "true") btn.click();
    // 视图切换本身会重排，等一帧再开始量首屏
    await sleep(50);
    return now() - t0;
  }

  /** 首屏：从点击到「有内容且扫描不再进行」 */
  async function waitFirstScreen(view) {
    const isGrid = view !== "list";
    const probe = () =>
      isGrid
        ? qa(".grid > .mod-card").length > 0
        : qa(".table .row[data-file], .table .row").length > 0;
    const cond = () =>
      (q(".list-body")?.getBoundingClientRect().width ?? 0) > 0 &&
      probe() &&
      q(".skeleton-table") === null;
    const t0 = now();
    const ms = await waitFor(cond, 180000, 25);
    // 首屏之后还要等扫描收尾：卡片数是逐步涨的，早取会把「渲染中」当成「渲染完」
    await settle(800);
    const fail =
      ms < 0
        ? {
            bodyW: q(".list-body")?.getBoundingClientRect().width ?? null,
            cards: qa(".grid > .mod-card").length,
            rows: qa(".table .row[data-file]").length,
            skeleton: !!q(".skeleton-table"),
            vis: document.visibilityState,
            activeView: q(".view-btn.active")?.getAttribute("aria-label") ?? null,
            activeNav: q(".nav-item.active")?.textContent?.trim().slice(0, 12) ?? null,
          }
        : null;
    return { ms: ms < 0 ? -1 : now() - t0, fail };
  }

  /** 数量在 120ms 内不再变化 → 认为渲染稳定 */
  async function settle(quiet = 120) {
    const counter = () =>
      qa(".grid > .mod-card").length + qa(".table .row[data-file]").length + qa(".grid-pad").length;
    let last = counter();
    let stableSince = now();
    const t0 = now();
    for (;;) {
      await sleep(40);
      const cur = counter();
      if (cur !== last) {
        last = cur;
        stableSince = now();
      } else if (now() - stableSince > quiet) {
        break;
      }
      if (now() - t0 > 120000) break;
    }
    return now() - t0;
  }

  function memInfo() {
    const m = performance.memory || {};
    return {
      heapMB: m.usedJSHeapSize ? +(m.usedJSHeapSize / 1048576).toFixed(1) : null,
      limitMB: m.jsHeapSizeLimit ? +(m.jsHeapSizeLimit / 1048576).toFixed(1) : null,
    };
  }

  function domInfo() {
    return {
      nodes: document.getElementsByTagName("*").length,
      cards: qa(".grid > .mod-card").length,
      pads: qa(".grid-pad").length,
      rows: qa(".table .row[data-file]").length,
      images: qa("img").length,
    };
  }

  function gridInfo() {
    const grid = q(".grid");
    if (!grid) return null;
    const cards = qa(".grid > .mod-card");
    const gr = grid.getBoundingClientRect();
    const last = cards.length ? cards[cards.length - 1].getBoundingClientRect() : null;
    return {
      cards: cards.length,
      rowHeight: getComputedStyle(grid).gridAutoRows,
      totalHeight: +gr.height.toFixed(1),
      scrollHeight: grid.scrollHeight,
      bottomGap: last ? +(gr.bottom - last.bottom).toFixed(1) : null,
      cardH: cards.length ? +cards[0].getBoundingClientRect().height.toFixed(1) : null,
      cols: (() => {
        // 用首行卡片数估列数：同一 top 的卡片
        if (!cards.length) return 0;
        const top = cards[0].getBoundingClientRect().top;
        return cards.filter((c) => Math.abs(c.getBoundingClientRect().top - top) < 2).length;
      })(),
      uniform: grid.classList.contains("uniform"),
      padTop: q(".grid-pad") ? getComputedStyle(q(".grid-pad")).gridRow : null,
    };
  }

  /** 网格几何收敛：总高在 quiet 毫秒内不再变化才算稳。
   *
   * 卡片高度不是常量 —— 封面按宽度算高、标题一到两行，图片解码后行高还会再涨一档，
   * `useGridWindow` 的 rowHeight 也只能「只增不减」地逼近。刚切到库页就采样，拿到的是
   * 收敛前的中间值（实测第一个快照 14484px，稳态 32734px），断言会全红，纯属自己坑自己。
   */
  async function gridSettle(quiet = 700, max = 20000, sel = ".grid") {
    const g = q(sel);
    if (!g) return -1;
    const t0 = now();
    let last = -1;
    let since = t0;
    while (now() - t0 < max) {
      const h = Math.round(g.getBoundingClientRect().height);
      if (h !== last) {
        last = h;
        since = now();
      } else if (now() - since >= quiet) {
        return Math.round(now() - t0);
      }
      await sleep(100);
    }
    return -1;
  }

  /** 滚动到某个比例，等窗口化重算，再读一次几何 */
  async function scrollTo(ratio) {
    const box = q(".list-body");
    const grid = q(".grid");
    const max = box ? box.scrollHeight - box.clientHeight : 0;
    if (box) box.scrollTop = Math.max(0, Math.min(max, Math.round(max * ratio)));
    // 两帧 + 一点余量：窗口化在 scroll 回调里重算，还要等 Vue 刷 DOM
    await sleep(220);
    return { ratio, scrollTop: box ? Math.round(box.scrollTop) : 0, ...gridInfo() };
  }

  /** 连续滚动采样帧时间：程序化匀速滚，rAF 记录间隔 */
  async function scrollFps(durationMs = 6000, stepPx = 60) {
    const box = q(".list-body");
    if (!box) throw new Error("找不到滚动容器 .list-body");
    const frames = [];
    let last = now();
    let stop = false;
    const loop = (t) => {
      frames.push(t - last);
      last = t;
      if (!stop) requestAnimationFrame(loop);
    };
    requestAnimationFrame(loop);

    const t0 = now();
    let dir = 1;
    while (now() - t0 < durationMs) {
      const max = box.scrollHeight - box.clientHeight;
      let next = box.scrollTop + stepPx * dir;
      if (next >= max) {
        next = max;
        dir = -1;
      } else if (next <= 0) {
        next = 0;
        dir = 1;
      }
      box.scrollTop = next;
      await sleep(16);
    }
    stop = true;
    await sleep(60);

    const sorted = frames.slice(1).sort((a, b) => a - b);
    const pct = (p) => (sorted.length ? +sorted[Math.min(sorted.length - 1, Math.floor(sorted.length * p))].toFixed(2) : null);
    return {
      frames: sorted.length,
      p50: pct(0.5),
      p95: pct(0.95),
      p99: pct(0.99),
      max: sorted.length ? +sorted[sorted.length - 1].toFixed(1) : null,
      long50: sorted.filter((f) => f > 50).length,
      long100: sorted.filter((f) => f > 100).length,
    };
  }

  const out = { view: opt.view, count: opt.count, info: {}, asserts: [] };
  const assert = (name, ok, detail) => out.asserts.push({ name, ok: !!ok, detail });

  // ---- 进入库页 + 首屏 ----
  const ready = await waitAppReady(opt.count);
  out.info.bootSettleMs = ready.settled;
  out.info.badgeMs = ready.badgeMs;
  out.info.navMs = Math.round(await goLibrary(opt.view));
  const first = await waitFirstScreen(opt.view);
  out.firstScreenMs = Math.round(first.ms);
  if (first.fail) out.info.firstScreenFail = first.fail;
  out.info.dom = domInfo();
  out.info.mem = memInfo();

  if (opt.view === "list") {
    // 表格行高固定，等几何不再变即可（全量渲染，行是一起出来的）
    out.info.settleMs = await gridSettle(600, 120000, ".table");
    out.info.table = {
      rows: qa(".table .row[data-file]").length,
      rowH: qa(".table .row[data-file]")[0]
        ? +qa(".table .row[data-file]")[0].getBoundingClientRect().height.toFixed(1)
        : null,
    };
    out.fps = await scrollFps(6000, 120);
    out.info.domAfter = domInfo();
    out.info.memAfter = memInfo();
    assert("行数 = 条目数（表格全量渲染）", out.info.table.rows === opt.count, {
      rows: out.info.table.rows,
      expected: opt.count,
    });
    return out;
  }

  // ---- 卡片视图：等行高收敛，再量几何一致性 ----
  out.info.convergeMs = await gridSettle();
  out.info.domSettled = domInfo();
  const g0 = gridInfo();
  out.info.grid = g0;
  const shots = [];
  for (const r of [0, 0.35, 0.7, 1]) shots.push(await scrollTo(r));
  out.grid = { first: g0, shots };

  const heights = shots.map((s) => s.totalHeight);
  const hSpread = Math.max(...heights) - Math.min(...heights);
  assert("四处滚动位置总高一致（±2px）", hSpread <= 2, { heights, spread: +hSpread.toFixed(1) });
  assert("滚到底无累积空白（±2px）", Math.abs(shots[3].bottomGap ?? 999) <= 2, {
    bottomGap: shots[3].bottomGap,
  });
  assert(
    "DOM 卡片数不随条目数线性增长",
    g0.cols > 0 && g0.cards <= g0.cols * (Math.ceil((q(".list-body").clientHeight || 800) / Math.max(1, g0.cardH || 250)) + 4),
    { cards: g0.cards, cols: g0.cols, cardH: g0.cardH },
  );

  // 卡片没被裁：可见卡片的 rect 高度不小于自身内容高度
  const clipped = qa(".grid > .mod-card").filter((c) => {
    const r = c.getBoundingClientRect();
    return r.height + 1 < c.scrollHeight;
  }).length;
  assert("无卡片被裁切", clipped === 0, { clipped });

  // ---- 来回滚动 20 次，行高不许自增 ----
  const rowH0 = g0.rowHeight;
  for (let i = 0; i < 20; i += 1) await scrollTo(i % 2 === 0 ? 1 : 0);
  const gAfter = gridInfo();
  assert("反复滚动后行高不变", gAfter.rowHeight === rowH0, {
    before: rowH0,
    after: gAfter.rowHeight,
  });
  assert("反复滚动后总高不变", Math.abs(gAfter.totalHeight - g0.totalHeight) <= 2, {
    before: g0.totalHeight,
    after: gAfter.totalHeight,
  });

  // ---- 滚动帧率 ----
  await scrollTo(0);
  out.fps = await scrollFps(6000, 60);
  out.info.domAfter = domInfo();
  out.info.memAfter = memInfo();
  out.info.gridAfter = gridInfo();

  return out;
}

/** ---------- Windows 侧内存（要算上 WebView2 的子进程） ---------- */

function procMemory() {
  // 只算 SafeRoom.exe 自己的工作集。
  // msedgewebview2.exe 不能按文件名统计：这台机器上 Clash、小米电脑管家、系统组件
  // 都在用 WebView2（实测同一时刻 37 个进程里有 30+ 是别人的），加起来毫无意义。
  // WebView2 那部分的真实占用另用 PowerShell 按命令行过滤 com.saferoom.app 单独测。
  const csv = spawnSync("tasklist", ["/FO", "CSV", "/NH"], { encoding: "utf8" }).stdout || "";
  let appKB = 0;
  let webviewCount = 0;
  for (const line of csv.split(/\r?\n/)) {
    const m = /^"([^"]+)","(\d+)","[^"]*","[^"]*","([\d,]+) K"$/.exec(line.trim());
    if (!m) continue;
    const kb = Number(m[3].replace(/,/g, ""));
    if (m[1] === "SafeRoom.exe") appKB += kb;
    else if (m[1] === "msedgewebview2.exe") webviewCount += 1;
  }
  return {
    appWSMB: +(appKB / 1024).toFixed(1),
    webviewCountAllApps: webviewCount,
  };
}

/** ---------- main ---------- */

const { ws, send } = await attach(PORT);
await send("Performance.enable");

// 窗口不可见时 Chromium 会节流 rAF 与定时器：`useGridWindow` 的重算全走 rAF，
// 页面隐藏时行高永远量不出来（实测 grid 高度 0、行高锁在 2px），断言还会「全绿」
await send("Page.bringToFront");
const visible = await evalPage(
  send,
  `(async () => {
    for (let i = 0; i < 100; i += 1) {
      if (document.visibilityState === "visible" && window.innerWidth > 0) return true;
      await new Promise((r) => setTimeout(r, 100));
    }
    return false;
  })()`,
);
if (!visible) throw new Error("窗口不可见（rAF 会被节流，测不出真实帧时间）");

const metricsBefore = await send("Performance.getMetrics");
const result = await evalPage(
  send,
  `(${pageMeasure})(${JSON.stringify({ view: VIEW, count: COUNT })})`,
);
const metricsAfter = await send("Performance.getMetrics");
ws.close();

const pick = (snap) =>
  Object.fromEntries(
    (snap.result?.metrics ?? [])
      .filter((m) => /JSHeap|Nodes|LayoutCount|RecalcStyleCount|Documents/.test(m.name))
      .map((m) => [m.name, Math.round(m.value)]),
  );

const payload = {
  view: VIEW,
  count: COUNT,
  measuredAt: new Date().toISOString(),
  firstScreenMs: result.firstScreenMs,
  firstScreenFail: result.info.firstScreenFail,
  navMs: result.info.navMs,
  bootSettleMs: result.info.bootSettleMs,
  badgeMs: result.info.badgeMs,
  settleMs: result.info.settleMs,
  convergeMs: result.info.convergeMs,
  fps: result.fps,
  dom: result.info.dom,
  domAfter: result.info.domAfter,
  heap: { before: result.info.mem, after: result.info.memAfter },
  grid: result.info.grid,
  gridShots: result.grid?.shots ?? null,
  table: result.info.table,
  asserts: result.asserts,
  cdpMetrics: { before: pick(metricsBefore), after: pick(metricsAfter) },
  processMemory: procMemory(),
};

const text = JSON.stringify(payload, null, 2);
console.log(text);

if (OUT) {
  const path = resolve(OUT);
  mkdirSync(dirname(path), { recursive: true });
  writeFileSync(path, text + "\n", "utf8");
  console.error(`[perf] 已写入 ${path}`);
}
