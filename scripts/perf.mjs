#!/usr/bin/env node
/**
 * SafeRoom 性能采集器：启动 / 扫描 / 渲染 / 内存，按 docs/perf-plan.md 的编号产出 JSON。
 *
 *   node scripts/perf.mjs --runs=6 --scenarios=S1,S2 --out=perf/perf-results.json
 *   node scripts/perf.mjs --scenarios=S1 --no-startup          # 只测扫描/渲染
 *   node scripts/perf.mjs --prepare-only                       # 只建数据集与便携目录
 *
 * 为什么要复制 exe 到临时目录：便携模式（exe 旁放 `portable`）会把配置写进
 * `<exe 目录>/data`，这样测试库、settings.json、扫描缓存全在临时目录里，
 * 不碰用户真实的 `%APPDATA%\com.saferoom.app`。
 *
 * 口径（和计划书对齐，差异写在 note 里）：
 *   - 启动 = (performance.timeOrigin − spawn 时刻) + performance.now()，含 WebView2 初始化
 *   - 冷扫 = 启动后首页自动那次扫描（走 api.ts，日志里有耗时）；热扫 = 同一进程内再扫
 *   - 内存 = tasklist 的 WorkingSet64，主进程
 *   - 帧率 = 页面内 rAF 计数 ÷ 墙钟，同时持续滚动
 */
import { execFileSync, spawn } from "node:child_process";
import {
  copyFileSync,
  existsSync,
  mkdirSync,
  readFileSync,
  rmSync,
  statSync,
  writeFileSync,
} from "node:fs";
import { cpus, totalmem, release as osRelease, platform } from "node:os";
import { join, resolve } from "node:path";
import { tmpdir } from "node:os";

/* ------------------------------------------------------------------ 参数 */

const argv = process.argv.slice(2);
const argOf = (name) => {
  const hit = argv.find((a) => a === `--${name}` || a.startsWith(`--${name}=`));
  if (!hit) return undefined;
  return hit.includes("=") ? hit.slice(hit.indexOf("=") + 1) : true;
};

const RUNS = Number(argOf("runs") ?? 6);
const SCENARIOS = String(argOf("scenarios") ?? "S1").split(",").map((s) => s.trim()).filter(Boolean);
const OUT = resolve(ROOTDIR(), String(argOf("out") ?? join("perf", "perf-results.json")));
const PREPARE_ONLY = Boolean(argOf("prepare-only"));
const NO_STARTUP = Boolean(argOf("no-startup"));
const PORT = Number(argOf("port") ?? 9223);
const AVG_SIZE = String(argOf("avg-size") ?? "300k");

function ROOTDIR() {
  return resolve(import.meta.dirname, "..");
}

/* ------------------------------------------------------------------ 路径 */

const ROOT = ROOTDIR();
const TARGET = process.env.CARGO_TARGET_DIR || join(ROOT, "src-tauri", "target");
// 编译产物可能在三个地方：显式指定的 target、仓库内 target、以及为了绕开杀毒
// 而重定向到临时目录的 target（开发机上常见）。按顺序挑第一个存在的。
const EXE_CANDIDATES = [
  process.env.SAFEROOM_EXE,
  join(TARGET, "release", "SafeRoom.exe"),
  join(tmpdir(), "sr-target", "release", "SafeRoom.exe"),
].filter(Boolean);
const SRC_EXE = EXE_CANDIDATES.find((p) => existsSync(p)) ?? EXE_CANDIDATES[0];
const PERF = join(tmpdir(), "saferoom-perf");
const RUN = join(PERF, "run");
const RUN_EXE = join(RUN, "SafeRoom.exe");
const DATA = join(RUN, "data");
const LIBS = join(PERF, "libs");
const FAKE_GAME = join(PERF, "fake-game");

const MOD_COUNTS = { S0: 0, S1: 200, S2: 1000, S3: 3000 };

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const log = (...a) => console.log("[perf]", ...a);

/* ------------------------------------------------------------------ 小工具 */

function sh(cmd, args) {
  try {
    return execFileSync(cmd, args, { encoding: "utf8", windowsHide: true });
  } catch {
    return "";
  }
}

/**
 * 进程树的内存与句柄。
 *
 * 只统计主进程会严重低估：WebView2 把渲染 / GPU / 网络都放在独立的
 * msedgewebview2.exe 子进程里（实测 200 个 MOD 时 9 个子进程合计 700 MB，
 * 主进程只有 35 MB）。用户看到的「这个程序占多少内存」是整棵树，
 * 所以两个口径都记下来，判定用整树。
 *
 * 注意 WorkingSetSize 求和会把共享页重复计入，绝对值偏高，
 * 但比只算主进程有意义得多；看趋势和档位差异足够。
 */
function processStats(pid) {
  const script = `
$rootId = ${pid}
$procs = Get-CimInstance Win32_Process
$ids = New-Object System.Collections.ArrayList
[void]$ids.Add([int]$rootId)
$i = 0
while ($i -lt $ids.Count) {
  $cur = $ids[$i]; $i++
  foreach ($c in ($procs | Where-Object { $_.ParentProcessId -eq $cur })) {
    if (-not $ids.Contains([int]$c.ProcessId)) { [void]$ids.Add([int]$c.ProcessId) }
  }
}
$sel = $procs | Where-Object { $ids -contains $_.ProcessId }
$rootWs = ($procs | Where-Object { $_.ProcessId -eq $rootId } | Select-Object -First 1).WorkingSetSize
$sumWs = ($sel | Measure-Object WorkingSetSize -Sum).Sum
$sumHc = ($sel | Measure-Object HandleCount -Sum).Sum
Write-Output ("{0};{1};{2};{3}" -f $rootWs, $sumWs, $sumHc, $sel.Count)
`;
  const out = sh("powershell", ["-NoProfile", "-Command", script]).trim();
  if (!out || !out.includes(";")) return null;
  const [mainWs, treeWs, handles, procs] = out.split(";").map(Number);
  if (!treeWs) return null;
  return {
    mainMB: Math.round((mainWs / (1 << 20)) * 10) / 10,
    wsMB: Math.round((treeWs / (1 << 20)) * 10) / 10,
    handles,
    procs,
  };
}

/** 库的扫描缓存文件 */
const scanCachePath = (libPath) => join(libPath, ".saferoom", "scan-cache.json");

function dropScanCache(libPath) {
  const p = scanCachePath(libPath);
  if (existsSync(p)) rmSync(p, { force: true });
  return !existsSync(p);
}

function killTree(pid) {
  if (!pid) return;
  sh("taskkill", ["/PID", String(pid), "/T", "/F"]);
}

async function waitGone(timeoutMs = 8000) {
  const t0 = Date.now();
  while (Date.now() - t0 < timeoutMs) {
    const out = sh("tasklist", ["/FI", "IMAGENAME eq SafeRoom.exe", "/NH"]);
    if (!/SafeRoom\.exe/i.test(out)) return true;
    await sleep(200);
  }
  return false;
}

/* ------------------------------------------------------------------ 准备 */

function prepareRunDir() {
  if (!existsSync(SRC_EXE)) {
    throw new Error(
      `找不到 release 产物：${SRC_EXE}\n先跑：npx tauri build --release --no-bundle`,
    );
  }
  mkdirSync(RUN, { recursive: true });
  // exe 没变就不用再复制（100 MB 级的文件，省点时间）
  const needCopy =
    !existsSync(RUN_EXE) ||
    statSync(SRC_EXE).size !== statSync(RUN_EXE).size ||
    statSync(SRC_EXE).mtimeMs > statSync(RUN_EXE).mtimeMs;
  if (needCopy) copyFileSync(SRC_EXE, RUN_EXE);
  // 便携模式标记：配置落到 <exe 目录>/data
  writeFileSync(join(RUN, "portable"), "");
  mkdirSync(DATA, { recursive: true });
}

function prepareLibrary(scenario) {
  const n = MOD_COUNTS[scenario];
  if (n === undefined) throw new Error(`未知档位 ${scenario}（只认 S0/S1/S2/S3）`);
  const dir = join(LIBS, scenario.toLowerCase());
  const stamp = join(dir, ".perf-built");
  if (existsSync(stamp)) {
    log(`${scenario} 数据集已存在，复用 ${dir}`);
    return dir;
  }
  rmSync(dir, { recursive: true, force: true });
  if (n === 0) {
    mkdirSync(dir, { recursive: true });
  } else {
    log(`生成 ${scenario}（${n} 个 MOD）…`);
    const out = sh("node", [
      join(ROOT, "scripts", "fake-game.mjs"),
      dir,
      "--library",
      `--mods=${n}`,
      `--avg-size=${AVG_SIZE}`,
      "--with-cover=0.8",
      "--valid=0.97",
    ]);
    log(out.trim().split("\n")[0] || `${scenario} 生成完毕`);
  }
  writeFileSync(stamp, String(Date.now()));
  return dir;
}

/** 假游戏目录（B9b 推送用；不指真实 Steam） */
function prepareGame() {
  const stamp = join(FAKE_GAME, "left4dead2", "addonlist.txt");
  if (existsSync(stamp)) return join(FAKE_GAME, "left4dead2");
  rmSync(FAKE_GAME, { recursive: true, force: true });
  sh("node", [join(ROOT, "scripts", "fake-game.mjs"), FAKE_GAME]);
  return join(FAKE_GAME, "left4dead2");
}

function writeSettings(libPath, gameDir) {
  const settings = {
    gameDir,
    installMode: "hardlink",
    libraries: [
      {
        id: "perf",
        name: "性能测试库",
        path: libPath,
        kind: "folder",
        createdAt: 0,
      },
    ],
    activeLibraryId: "perf",
    // 启动直接进 MOD 库：默认是首页，测列表渲染还得手动点导航，多一层不确定性
    startView: "library",
    // 关键：不置这个的话每次启动都当作全新安装，走引导流程把侧栏盖住，
    // 页面内点不到「MOD 库」，最后只能等 20 秒超时。
    firstRunDone: true,
    // 调试模式打开，前端 trace 才会把每条 IPC 耗时写进日志缓冲
    debugMode: true,
    downloadThreads: 4,
    maxConcurrentDownloads: 2,
    verifyDownloads: true,
  };
  writeFileSync(join(DATA, "settings.json"), JSON.stringify(settings, null, 2), "utf8");
}

/* ------------------------------------------------------------------ CDP */

async function listTargets(timeoutMs) {
  const t0 = Date.now();
  let lastErr = null;
  let seen = [];
  while (Date.now() - t0 < timeoutMs) {
    try {
      const res = await fetch(`http://127.0.0.1:${PORT}/json/list`);
      const list = await res.json();
      seen = list.filter((t) => t.type === "page").map((t) => t.url);
      // 主窗口是「主机根路径」那个：release 是 `http://tauri.localhost/`，
      // 开发服务器是 `http://localhost:1420/`，而 notify/tray/debug 都带 .html。
      // 所以按「路径恰好是 /」匹配，比硬编码主机名可靠。
      const page = list.find((t) => t.type === "page" && /^https?:\/\/[^/]+\/$/.test(t.url));
      if (page) return page;
    } catch (e) {
      lastErr = e;
    }
    await sleep(120);
  }
  const hint = seen.length ? `已见页面：${seen.join("，")}` : "一个页面 target 都没有";
  throw new Error(`等不到主窗口 CDP target（${timeoutMs}ms）：${hint}${lastErr ? `（${lastErr.message}）` : ""}`);
}

function openWs(url) {
  return new Promise((resolvePromise, reject) => {
    const ws = new WebSocket(url);
    let seq = 0;
    const pending = new Map();
    ws.onmessage = (ev) => {
      const msg = JSON.parse(ev.data);
      if (msg.id && pending.has(msg.id)) {
        pending.get(msg.id)(msg);
        pending.delete(msg.id);
      }
    };
    ws.onerror = (e) => reject(new Error(`CDP 连接失败：${e?.message ?? "unknown"}`));
    ws.onopen = async () => {
      const send = (method, params = {}) =>
        new Promise((res) => {
          const id = ++seq;
          pending.set(id, res);
          ws.send(JSON.stringify({ id, method, params }));
        });

      // 不 enable 的话 awaitPromise 拿不到值（返回 result 里没有 value）
      await send("Runtime.enable");

      /** 在页面里求值；返回 JS 的值（异常时抛）。
       *  刚连上时主窗口可能还在导航，执行上下文会被销毁，这里重试几次。 */
      const evaluate = async (expression) => {
        let lastErr = null;
        for (let attempt = 0; attempt < 15; attempt += 1) {
          const r = await send("Runtime.evaluate", {
            expression,
            awaitPromise: true,
            returnByValue: true,
          });

          if (r.error) {
            lastErr = new Error(`CDP: ${r.error.message}（code ${r.error.code}）`);
            if (/context was destroyed|Cannot find context/i.test(r.error.message)) {
              await sleep(300);
              continue;
            }
            throw lastErr;
          }

          const res = r.result;
          if (!res) throw new Error(`CDP 空响应：${JSON.stringify(r).slice(0, 300)}`);
          if (res.exceptionDetails) {
            throw new Error(
              `页面内异常：${res.exceptionDetails.text} ${res.exceptionDetails.exception?.description ?? ""}`.trim(),
            );
          }
          const v = res.result?.value;
          if (v === undefined && res.result?.type !== "undefined") {
            throw new Error(`CDP 没给返回值：${JSON.stringify(res).slice(0, 300)}`);
          }
          return v;
        }
        throw lastErr ?? new Error("求值失败：上下文一直不可用");
      };

      resolvePromise({ send, evaluate, close: () => ws.close() });
    };
  });
}

/* ------------------------------------------------------------------ 页面内脚本 */

/** 切到「MOD 库」并等列表出现 + 两帧。
 *
 *  不依赖 settings.startView：首次运行会被引导流程盖掉，而且不同版本的默认页
 *  也可能不同。直接在页面里点侧栏，点不到再退化成「等它自己出现」。
 *
 *  列表有两种渲染：网格 `.mod-card`，列表模式是 `div.table > div.row`（不是 <table>，
 *  是 flex 模拟的表格，所以不能用 tbody tr 计数）。 */
const GO_LIST = `(async () => {
  const count = () =>
    document.querySelectorAll('.mod-card').length + document.querySelectorAll('.table .row').length;
  // 空库时列表区走的是空状态分支，既没有 .table 也没有 .grid，
  // 所以再加一条文本判据（库页头部会写「共 N 个 Mod」）。
  const onLibrary = () =>
    !!document.querySelector('.table, .grid') ||
    /共\s*\d+\s*个\s*Mod/.test(document.body.innerText) ||
    /还没有\s*Mod/i.test(document.body.innerText);
  const norm = (el) => (el.textContent || '').replace(/\\s+/g, '');
  const clickLib = () => {
    const btn = [...document.querySelectorAll('button.nav-item, nav button')].find((b) =>
      norm(b).startsWith('MOD库'),
    );
    if (!btn) return false;
    btn.click();
    return true;
  };

  const tClick = performance.now();
  let clicked = false;
  const deadline = Date.now() + 20000;
  while (Date.now() < deadline && !onLibrary()) {
    if (!clicked) clicked = clickLib();
    await new Promise((r) => setTimeout(r, 50));
  }
  await new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)));
  const paint = performance.getEntriesByType('paint').find((e) => e.name === 'first-paint');
  return {
    nav: performance.timeOrigin,
    now: performance.now(),
    sinceClick: performance.now() - tClick,
    firstPaint: paint ? paint.startTime : null,
    cards: count(),
    clicked,
    dom: document.querySelectorAll('*').length,
    url: location.href,
  };
})()`;

/** 触发一次扫描，拿后端净耗时 */
const INVOKE_SCAN = `(async () => {
  const t0 = performance.now();
  const r = await window.__TAURI_INTERNALS__.invoke('mods_scan', { libraryId: null });
  return {
    roundTrip: performance.now() - t0,
    elapsedMs: r?.elapsedMs ?? null,
    count: r?.mods?.length ?? 0,
    warnings: r?.warnings?.length ?? 0,
  };
})()`;

/** 取调试日志（IPC trace 在里面） */
const READ_LOGS = `window.__TAURI_INTERNALS__.invoke('debug_logs', { limit: 600 })`;
const CLEAR_LOGS = `window.__TAURI_INTERNALS__.invoke('debug_clear')`;

/** 滚动帧率：同时持续滚动，5 秒内的 rAF 帧数 ÷ 时长 */
const ROLL_FPS = `(async () => {
  // 滚动容器是「有溢出且可见高度最大」的那个。列表页可能是 div.table，
  // 也可能整页滚动，所以不写死选择器。
  const scroller = (() => {
    let best = null;
    let bestH = -1;
    for (const el of [document.scrollingElement, ...document.querySelectorAll('div, main, section')]) {
      if (!el) continue;
      const over = el.scrollHeight - el.clientHeight;
      if (over < 60) continue;
      if (el.clientHeight > bestH) {
        best = el;
        bestH = el.clientHeight;
      }
    }
    return best || document.scrollingElement || document.documentElement;
  })();

  const before = scroller.scrollTop;
  let frames = 0;
  const t0 = performance.now();
  const tick = () => { frames += 1; if (performance.now() - t0 < 5000) requestAnimationFrame(tick); };
  requestAnimationFrame(tick);

  const scroll = () => {
    if (performance.now() - t0 > 5000) return;
    scroller.scrollTop = Math.min(
      scroller.scrollTop + 18,
      Math.max(0, scroller.scrollHeight - scroller.clientHeight),
    );
    requestAnimationFrame(scroll);
  };
  requestAnimationFrame(scroll);

  await new Promise((r) => setTimeout(r, 5150));
  const fps = frames / ((performance.now() - t0) / 1000);
  return {
    fps: Math.round(fps * 10) / 10,
    scrolledFrom: before,
    scrolledTo: scroller.scrollTop,
    height: scroller.scrollHeight,
    cls: scroller.className || scroller.tagName,
  };
})()`;

/* ------------------------------------------------------------------ 日志解析 */

/**
 * 从 api.ts 的 trace 日志里挑出「扫描 MOD 库 Nms」。
 *
 * 日志格式：`message = "<COMMAND_ZH 里的中文名> <毫秒>ms · <摘要>"`。
 */
function parseScanFromLogs(lines) {
  const hits = [];
  for (const l of lines ?? []) {
    if (l.level !== "cmd") continue;
    const m = /^扫描 MOD 库\s+(\d+)ms/.exec(l.message ?? "");
    if (m) hits.push(Number(m[1]));
  }
  return hits;
}

function countCmdLogs(lines) {
  return (lines ?? []).filter((l) => l.level === "cmd").length;
}

/* ------------------------------------------------------------------ 单档采集 */

/** WebView2 刚起来时 CDP target 已经可用，但页面还是 about:blank。
 *  这时候求值只会得到空 DOM，timeOrigin 也是 about:blank 的，必须等真导航。 */
async function waitRealPage(ws) {
  for (let i = 0; i < 80; i += 1) {
    const href = await ws.evaluate("location.href");
    if (typeof href === "string" && href.startsWith("http")) return href;
    await sleep(250);
  }
  throw new Error("页面一直停在 about:blank");
}

async function runScenario(scenario, libPath, gameDir) {
  // 空库不进库页（前端认为「没有可用库」，会弹建库引导），所以不点导航、
  // 不等列表，只等首屏和那一次自动扫描。
  const expectList = MOD_COUNTS[scenario] > 0;
  const out = {
    scenario,
    mods: MOD_COUNTS[scenario],
    coldScanMs: null,
    hotScanMs: [],
    startupMs: [],
    firstPaintMs: [],
    readyMs: [],
    cmdCount: null,
    dom: null,
    cards: null,
    mem: null,
    fps: null,
    notes: [],
  };

  writeSettings(libPath, gameDir);

  // 冷扫：删缓存 + 冷启动，首页挂载时自然会扫一次
  if (!dropScanCache(libPath)) out.notes.push("删 scan-cache 失败，冷扫可能不冷");

  const t0 = Date.now();
  const child = spawn(RUN_EXE, [], {
    cwd: RUN,
    env: {
      ...process.env,
      WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: `--remote-debugging-port=${PORT}`,
    },
    stdio: "ignore",
    windowsHide: false,
  });

  let ws = null;
  try {
    const page = await listTargets(40000);
    ws = await openWs(page.webSocketDebuggerUrl);
    await waitRealPage(ws);
    const ready = expectList
      ? await ws.evaluate(GO_LIST)
      : await ws.evaluate(`(async () => {
          await new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)));
          const paint = performance.getEntriesByType('paint').find((e) => e.name === 'first-paint');
          return {
            nav: performance.timeOrigin,
            now: performance.now(),
            sinceClick: performance.now(),
            firstPaint: paint ? paint.startTime : null,
            cards: 0,
            clicked: false,
            dom: document.querySelectorAll('*').length,
            url: location.href,
          };
        })()`);

    out.startupMs.push(Math.round(ready.nav - t0 + ready.now));
    if (ready.firstPaint != null) out.firstPaintMs.push(Math.round(ready.nav - t0 + ready.firstPaint));
    // D 组口径：从切到库页那一刻算到列表渲染完成，不含前面 600ms 的页面启动
    out.readyMs.push(Math.round(ready.sinceClick));
    out.dom = ready.dom;
    out.cards = ready.cards;
    if (expectList && !ready.clicked && ready.cards === 0) {
      out.notes.push("没找到「MOD 库」导航按钮，列表也没自己出现");
    }

    // 首页那次扫描的耗时（冷扫）
    await sleep(600);
    let logs = await ws.evaluate(READ_LOGS);
    const cold = parseScanFromLogs(logs);
    if (cold.length) out.coldScanMs = cold[0];
    else out.notes.push("日志里没抓到冷扫耗时，可能首页未自动扫描");

    out.cmdCount = countCmdLogs(logs);

    // 热扫：同进程内再来几次（缓存已落盘且内存态命中）
    for (let i = 0; i < 3; i += 1) {
      const r = await ws.evaluate(INVOKE_SCAN);
      if (r?.elapsedMs != null) out.hotScanMs.push(Math.round(r.elapsedMs));
      if (i === 0 && r?.warnings) out.warnCount = r.warnings;
    }

    // 内存：列表已渲染、扫描缓存也在内存里
    await sleep(800);
    out.mem = processStats(child.pid);

    // 帧率（列表模式全量渲染，滚动时最能看出卡不卡）
    if (out.cards > 20) {
      out.fps = await ws.evaluate(ROLL_FPS);
    } else {
      out.notes.push(`卡片仅 ${out.cards} 个，跳过帧率（太少看不出滚动成本）`);
    }
  } catch (e) {
    out.notes.push(`采集失败：${e.message}`);
    log(`  ${scenario} 失败：${e.message}`);
  } finally {
    if (ws) {
      try {
        ws.close();
      } catch {
        /* ignore */
      }
    }
    killTree(child.pid);
    await waitGone();
  }

  return out;
}

/* ------------------------------------------------------------------ 主流程 */

function collectEnv() {
  const c = cpus()[0];
  const proxyKeys = ["HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY", "http_proxy", "https_proxy"];
  const proxies = proxyKeys.filter((k) => process.env[k]).map((k) => `${k}=${process.env[k]}`);
  return {
    startedAt: new Date().toLocaleString("zh-CN", { hour12: false }),
    version: JSON.parse(readFileSync(join(ROOT, "package.json"), "utf8")).version,
    build: "release（cargo build --release，便携模式 + CDP）",
    os: `${platform()} ${osRelease()}`,
    cpu: c ? `${c.model.trim()}（${cpus().length} 线程）` : "unknown",
    ram: `${(totalmem() / (1 << 30)).toFixed(1)} GB`,
    disk: (() => {
      const out = sh("powershell", [
        "-NoProfile",
        "-Command",
        "$d = Get-PhysicalDisk | Sort-Object MediaType | Select-Object -First 1; " +
          'if ($d) { "$($d.Model)|$($d.MediaType)" }',
      ]).trim();
      const [model, media] = out.split("|");
      if (!model) return "";
      // 机械盘和 SSD 的随机读差一个量级，扫描耗时要连着这个一起看
      return media ? `${model}（${media}）` : model;
    })(),
    webview2: sh("powershell", [
      "-NoProfile",
      "-Command",
      "(Get-Item 'C:\\Program Files (x86)\\Microsoft\\EdgeWebView\\Application\\*\\msedgewebview2.exe' " +
        "-ErrorAction SilentlyContinue | Sort-Object LastWriteTime -Descending " +
        "| Select-Object -First 1).VersionInfo.FileVersion",
    ]).trim(),
    powerPlan: (() => {
      // powercfg 的输出是系统本地编码（中文系统是 GBK），直接读会乱码，
      // 所以只认 GUID，再映射成中文名
      const out = sh("powercfg", ["/getactivescheme"]).trim();
      const guid = (
        /[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}/i.exec(out) || [""]
      )[0].toLowerCase();
      const names = {
        "381b4222-f694-41f0-9685-ff5bb260df2e": "平衡",
        "8c5e7fda-e8bf-4a96-9a85-a6e23a8c635c": "高性能",
        "a1841308-3541-4fab-bc81-f71556f20b4a": "节能",
      };
      return names[guid] ?? (guid || "未知");
    })(),
    defender: (() => {
      const on = sh("powershell", [
        "-NoProfile",
        "-Command",
        "(Get-MpComputerStatus -ErrorAction SilentlyContinue).RealTimeProtectionEnabled",
      ]).trim();
      if (on === "True") return "实时保护开启";
      if (on === "False") return "实时保护关闭";
      return "未知（查询失败或无权限）";
    })(),
    proxyEnv: proxies.join("  ") || "无",
    scenarios: SCENARIOS.join(" / "),
  };
}

function pct(xs, q) {
  if (!xs.length) return null;
  const s = [...xs].sort((a, b) => a - b);
  if (s.length === 1) return s[0];
  const pos = (s.length - 1) * q;
  const lo = Math.floor(pos);
  const hi = Math.min(lo + 1, s.length - 1);
  return Math.round((s[lo] + (s[hi] - s[lo]) * (pos - lo)) * 10) / 10;
}

function put(metrics, code, samples, note) {
  const xs = samples.filter((v) => typeof v === "number" && Number.isFinite(v));
  if (!xs.length) return;
  metrics[code] = {
    samples: xs,
    p50: pct(xs, 0.5),
    p95: pct(xs, 0.95),
    max: Math.max(...xs),
    note,
  };
}

/** 把同一档位多轮的采集结果并成一条：数值全留，汇总项取中位数/最后一次 */
function mergeRounds(scenario, rounds) {
  const nums = (k) => rounds.map((r) => r[k]).filter((v) => typeof v === "number");
  const flat = (k) => rounds.flatMap((r) => r[k] ?? []);
  const colds = nums("coldScanMs");
  const mems = rounds.map((r) => r.mem).filter(Boolean);
  const fpsAll = rounds.map((r) => r.fps).filter(Boolean);
  return {
    scenario,
    mods: MOD_COUNTS[scenario],
    coldScanMs: colds.length ? colds[Math.floor(colds.length / 2)] : null,
    colds,
    hotScanMs: flat("hotScanMs"),
    startupMs: flat("startupMs"),
    firstPaintMs: flat("firstPaintMs"),
    readyMs: flat("readyMs"),
    cmdCount: nums("cmdCount")[0] ?? null,
    dom: nums("dom")[0] ?? null,
    cards: nums("cards")[0] ?? null,
    mem: mems.length ? mems[mems.length - 1] : null,
    // 逐轮内存/句柄，供 E 组算分位（只留最后一次会让 p50 = max，失去参考价值）
    memAll: mems.map((x) => x.wsMB).filter((v) => typeof v === "number"),
    mainAll: mems.map((x) => x.mainMB).filter((v) => typeof v === "number"),
    handleAll: mems.map((x) => x.handles).filter((v) => typeof v === "number"),
    fps: fpsAll.length ? fpsAll[fpsAll.length - 1] : null,
    fpsSamples: fpsAll.map((f) => f.fps),
    warnCount: rounds.find((r) => r.warnCount != null)?.warnCount ?? null,
    notes: [...new Set(rounds.flatMap((r) => r.notes))],
  };
}

async function main() {
  // 准备模式不要求 exe 已编译：先把数据集建出来，编译可以并行
  if (PREPARE_ONLY) {
    for (const s of SCENARIOS) prepareLibrary(s);
    prepareGame();
    log("准备完毕（--prepare-only，不启动应用）");
    return;
  }

  log(`exe: ${SRC_EXE}`);
  prepareRunDir();

  const gameDir = prepareGame();
  const results = {
    env: collectEnv(),
    metrics: {},
    samples: [],
    matrix: [],
    summary: [],
  };

  const perScenario = [];
  for (const s of SCENARIOS) {
    const lib = prepareLibrary(s);
    log(`=== ${s}（${MOD_COUNTS[s]} 个 MOD），${RUNS} 轮`);
    const rounds = [];
    for (let i = 0; i < RUNS; i += 1) {
      const row = await runScenario(s, lib, gameDir);
      rounds.push(row);
      log(
        `  第 ${i + 1}/${RUNS} 轮：冷扫 ${row.coldScanMs ?? "-"}ms · ` +
          `热扫 ${row.hotScanMs.join("/") || "-"}ms · 启动 ${row.startupMs[0] ?? "-"}ms · ` +
          `DOM ${row.dom ?? "-"} · 帧率 ${row.fps?.fps ?? "-"} · 内存 ${row.mem?.wsMB ?? "-"}MB`,
      );
      if (row.notes.length) for (const n of row.notes) log(`    ! ${n}`);
      await sleep(500);
    }
    const row = mergeRounds(s, rounds);
    perScenario.push(row);
    results.matrix.push({
      scenario: s,
      mods: row.mods,
      cold: true,
      scanMs: row.coldScanMs,
      firstPaintMs: row.cards > 0 ? row.readyMs[0] ?? null : null,
      domNodes: row.dom,
      wsMB: row.mem?.wsMB ?? null,
      mainMB: row.mem?.mainMB ?? null,
      warnings: row.warnCount ?? null,
    });
    results.matrix.push({
      scenario: s,
      mods: row.mods,
      cold: false,
      scanMs: row.hotScanMs.length ? row.hotScanMs[0] : null,
      firstPaintMs: null,
      domNodes: row.dom,
      wsMB: row.mem?.wsMB ?? null,
      mainMB: row.mem?.mainMB ?? null,
      warnings: null,
    });
  }

  // ---- 归到指标编号
  const m = results.metrics;
  const byS = (code0) => perScenario.find((r) => r.scenario === code0);

  const s1 = byS("S1");
  const s2 = byS("S2");
  const s3 = byS("S3");
  const s0 = byS("S0");

  if (s0?.colds?.length) put(m, "B1", s0.colds, "空库首次扫描（首页自动）");
  if (s1?.colds?.length) put(m, "B2", s1.colds, "S1 冷扫：删 scan-cache 后首页自动扫描");
  if (s1?.hotScanMs.length) put(m, "B3", s1.hotScanMs, "S1 热扫：同进程内重复调用");
  if (s2?.colds?.length) put(m, "B4", s2.colds, "S2 冷扫");
  if (s2?.hotScanMs.length) put(m, "B5", s2.hotScanMs, "S2 热扫");
  if (s3?.hotScanMs.length) put(m, "B6", s3.hotScanMs, "S3 热扫");

  if (s1?.startupMs.length) put(m, "A2", s1.startupMs, "冷启动到列表渲染完成（含 WebView2 初始化，±20ms）");
  if (s1?.firstPaintMs?.length) put(m, "A1", s1.firstPaintMs, "冷启动到 first-paint");
  if (s1?.readyMs?.length) put(m, "D1", s1.readyMs, "导航开始到 S1 列表渲染完成（含 IPC）");
  if (s2?.readyMs?.length) put(m, "D2", s2.readyMs, "导航开始到 S2 列表渲染完成（含 IPC）");
  if (s3?.readyMs?.length) put(m, "D3", s3.readyMs, "导航开始到 S3 列表渲染完成（含 IPC）");
  if (s1?.cmdCount) put(m, "A4", [s1.cmdCount], "启动到列表出现的 cmd 级日志条数");

  const dom3 = s3?.dom ?? s2?.dom ?? s1?.dom;
  if (dom3) put(m, "D8", [dom3], "列表渲染后的 DOM 节点总数");

  // 帧率取最差档：S2 有 1000 个 MOD 时才是真正会卡的场景
  const fpsWorst = [s3, s2, s1].find((r) => r?.fpsSamples?.length);
  if (fpsWorst) {
    put(m, "D4", fpsWorst.fpsSamples, `${fpsWorst.scenario} 持续滚动 5 秒的 rAF 帧率（最差档）`);
  }

  // 内存三项是三个不同档位，混在一起算分位没有意义，各取各的。
  // 口径统一为「整棵树」（SafeRoom + 9 个 msedgewebview2 子进程），主进程只有 35 MB。
  if (s0?.memAll?.length) put(m, "E1", s0.memAll, "空库整树工作集（主进程 35MB + WebView2 子进程）");
  if (s1?.memAll?.length) put(m, "E2", s1.memAll, "S1 200 个渲染后整树工作集");
  if (s2?.memAll?.length) put(m, "E3", s2.memAll, "S2 1000 个渲染后整树工作集（封面未全加载）");

  // 句柄取最重的一档
  const heaviest = [s3, s2, s1, s0].find((r) => r?.handleAll?.length);
  if (heaviest) put(m, "E5", heaviest.handleAll, `整树句柄数（${heaviest.scenario}）`);

  // ---- 原始采样（供 Excel「原始采样」页）：逐轮样本全留，编号必须落到具体指标
  const SCAN_CODE = {
    S0: { cold: "B1", hot: "B1" },
    S1: { cold: "B2", hot: "B3" },
    S2: { cold: "B4", hot: "B5" },
    S3: { cold: null, hot: "B6" },
  };
  const READY_CODE = { S1: "D1", S2: "D2", S3: "D3" };
  const MEM_CODE = { S0: "E1", S1: "E2", S2: "E3", S3: "E4" };
  for (const r of perScenario) {
    const scan = SCAN_CODE[r.scenario] ?? { cold: null, hot: null };
    const add = (code, name, value, unit) => {
      if (!code || typeof value !== "number" || !Number.isFinite(value)) return;
      results.samples.push({ at: results.env.startedAt, scenario: r.scenario, code, name, value, unit });
    };
    for (const v of r.colds ?? []) add(scan.cold, "冷扫", v, "ms");
    for (const v of r.hotScanMs) add(scan.hot, "热扫", v, "ms");
    for (const v of r.firstPaintMs ?? []) add("A1", "启动到首帧", v, "ms");
    for (const v of r.startupMs) add("A2", "启动到可交互", v, "ms");
    for (const v of r.readyMs ?? []) add(READY_CODE[r.scenario], "列表首屏", v, "ms");
    if (r.fps) add("D4", "滚动帧率", r.fps.fps, "fps");
    if (r.dom) add("D8", "DOM 节点数", r.dom, "个");
    for (const v of r.memAll ?? []) add(MEM_CODE[r.scenario], "整树工作集", v, "MB");
    if (r.handleAll?.length) add("E5", "整树句柄数", r.handleAll[r.handleAll.length - 1], "个");
  }

  // ---- 结论摘要
  const lines = [];
  lines.push(`共采集 ${perScenario.length} 个档位：${SCENARIOS.join(" / ")}。`);
  for (const r of perScenario) {
    lines.push(
      `${r.scenario}（${r.mods} 个）：冷扫 ${r.coldScanMs ?? "-"}ms，热扫 ` +
        `${r.hotScanMs.length ? Math.min(...r.hotScanMs) + "–" + Math.max(...r.hotScanMs) : "-"}ms，` +
        `启动 ${r.startupMs[0] ?? "-"}ms，DOM ${r.dom ?? "-"}，` +
        `滚动 ${r.fps?.fps ?? "-"}fps，内存 ${r.mem?.wsMB ?? "-"}MB。`,
    );
  }
  const slowest = perScenario
    .flatMap((r) => [
      { k: `${r.scenario} 冷扫`, v: r.coldScanMs },
      { k: `${r.scenario} 启动`, v: r.startupMs[0] },
    ])
    .filter((x) => typeof x.v === "number")
    .sort((a, b) => b.v - a.v)
    .slice(0, 3)
    .map((x) => `${x.k} ${x.v}ms`);
  if (slowest.length) lines.push(`最慢的三项：${slowest.join("、")}。`);
  results.summary = lines;

  mkdirSync(resolve(OUT, ".."), { recursive: true });
  writeFileSync(OUT, JSON.stringify(results, null, 2), "utf8");
  log(`写入 ${OUT}`);
  log(`指标 ${Object.keys(results.metrics).length} 条`);
  for (const l of lines) log(l);
}

main().catch((e) => {
  console.error("[perf] 失败:", e.message);
  process.exit(1);
});
