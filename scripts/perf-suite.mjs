#!/usr/bin/env node
/**
 * 性能测试编排：切换被测库 → 冷启动 release → 采样 → 收尸，逐个用例跑。
 *
 *   node scripts/perf-suite.mjs --runs=grid500,grid2000,grid5000,list2000,list5000
 *
 * 每个用例都**重启进程**：WebView2 的堆、缩略图缓存、扫描缓存跨用例复用会把
 * 内存数字越跑越干净（或越跑越脏），同一进程里连测五个用例，得到的是噪声。
 *
 * 前提：`src-tauri/target/release/SafeRoom.exe` 已构建，且二进制里带调试端口
 * （构建时 --config 覆盖 app.windows 补 --remote-debugging-port=9223）。
 *
 * 副作用：会临时改写 `%APPDATA%/com.saferoom.app/settings.json`（activeLibraryId
 * 指向 D:/perf-lib 下的假库），跑完（含异常退出）从 .perfbak 还原。
 */
import { spawn, spawnSync } from "node:child_process";
import { copyFileSync, existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { homedir } from "node:os";
import { join, resolve } from "node:path";

const argOf = (name, dflt) => {
  const hit = process.argv.slice(2).find((a) => a === `--${name}` || a.startsWith(`--${name}=`));
  if (!hit) return dflt;
  const v = hit.includes("=") ? hit.split("=").slice(1).join("=") : "";
  return v === "" ? true : v;
};

const EXE = resolve(argOf("exe", "src-tauri/target/release/SafeRoom.exe"));
const PORT = Number(argOf("port", "9223"));
const OUTDIR = resolve(argOf("out", "report/perf"));
mkdirSync(OUTDIR, { recursive: true });
const RUNS = String(argOf("runs", "grid500,grid2000,grid5000"))
  .split(",")
  .map((s) => s.trim())
  .filter(Boolean);

const CFG_DIR = join(homedir(), "AppData", "Roaming", "com.saferoom.app");
const CFG = join(CFG_DIR, "settings.json");
const BAK = join(CFG_DIR, "settings.json.perfbak");

if (!existsSync(EXE)) {
  console.error(`[suite] 找不到 ${EXE}，先跑 release 构建`);
  process.exit(1);
}

/** ---------- 进程 ---------- */

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

function taskkill() {
  spawnSync("taskkill", ["/F", "/IM", "SafeRoom.exe", "/T"], { stdio: "ignore" });
  // 残留的 WebView2 会占住用户数据目录，下一次启动会白屏
  const ps =
    "$p = Get-CimInstance Win32_Process -Filter \"Name='msedgewebview2.exe'\" | " +
    "Where-Object { $_.CommandLine -match 'com\\.saferoom\\.app' }; " +
    "$p | ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }; $p.Count";
  for (let i = 0; i < 10; i += 1) {
    const res = spawnSync("powershell", ["-NoProfile", "-NonInteractive", "-Command", ps], {
      encoding: "utf8",
    });
    const left = Number((res.stdout || "").trim().split(/\s+/).pop() || 0);
    if (!left) break;
    spawnSync("powershell", ["-NoProfile", "-Command", "Start-Sleep -Milliseconds 400"]);
  }
}

async function waitPort(port, timeoutMs = 60000) {
  const t0 = Date.now();
  for (;;) {
    try {
      const r = await fetch(`http://127.0.0.1:${port}/json/list`);
      const list = await r.json();
      // 主窗口 url 是 http://tauri.localhost/，不是 index.html
      const pages = list.filter((t) => t.type === "page" && /tauri\.localhost/.test(t.url || ""));
      const page = pages.find((t) => /SafeRoom/.test(t.title || "")) ?? pages[0] ?? null;
      if (page) return { ms: Date.now() - t0, page };
    } catch {
      // 还没起来
    }
    if (Date.now() - t0 > timeoutMs) return { ms: -1, page: null };
    await sleep(60);
  }
}

/** ---------- 配置切换 ---------- */

function patchSettings(libPath) {
  const conf = JSON.parse(readFileSync(CFG, "utf8"));
  conf.libraries = (conf.libraries || []).filter((l) => l.id !== "lib_perf");
  conf.libraries.push({
    id: "lib_perf",
    name: "perf",
    path: libPath,
    kind: "folder",
    createdAt: Date.now(),
  });
  conf.activeLibraryId = "lib_perf";
  // 帧率条自己就跑一个 rAF 循环，测滚动帧率时不能再叠一个
  conf.showFps = false;
  conf.debugMode = false;
  writeFileSync(CFG, JSON.stringify(conf, null, 2), "utf8");
}

/** ---------- 单个用例 ---------- */

async function runCase(runId) {
  const m = /^(grid|thumb|list)(\d+)$/.exec(runId);
  if (!m) throw new Error(`用例名不认识：${runId}（形如 grid5000 / list2000）`);
  const view = m[1];
  const count = Number(m[2]);
  const libPath = count === 5000 ? "D:\\perf-lib\\mods" : `D:\\perf-lib\\mods${count}`;
  if (!existsSync(libPath)) throw new Error(`数据集不存在：${libPath}`);

  taskkill();
  // 杀完立刻拉起，十次里有几次会撞在「profile 锁还没放开」上：现象是窗口全白、
  // 连 CDP 端口都不开（WebView2 根本没建起来）
  await sleep(600);
  patchSettings(libPath);

  const t0 = Date.now();
  // detached + unref：和 `run-app.mjs`（不带 --wait 时）一致，app 脱离父进程的
  // job 对象。绑定在父进程上时，窗口/渲染进程会跟着 node 的生命周期走，
  // 实测会出现「端口起来了但页面永远不可见、布局宽度 0」的怪状态。
  const child = spawn(EXE, [], {
    stdio: "ignore",
    detached: true,
    env: { ...process.env, WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: `--remote-debugging-port=${PORT}` },
  });
  child.unref();
  const port = await waitPort(PORT);
  const coldMs = Date.now() - t0;
  if (!port.page) {
    taskkill();
    throw new Error(`[${runId}] 60s 内没起来（白屏？用户数据目录被占？）`);
  }

  // 页面挂上之后还要等 Vue 把首屏画出来：#app 里出现 .nav-item
  const { spawnSync: sp } = await import("node:child_process");
  let appReadyMs = -1;
  for (let i = 0; i < 400; i += 1) {
    const probe = await fetch(`http://127.0.0.1:${PORT}/json/list`).then((r) => r.json());
    const page =
      probe
        .filter((t) => t.type === "page" && /tauri\.localhost/.test(t.url || ""))
        .find((t) => /SafeRoom/.test(t.title || "")) ?? null;
    if (page) {
      const ws = new WebSocket(page.webSocketDebuggerUrl);
      await new Promise((r) => ws.addEventListener("open", r));
      const ready = await new Promise((res) => {
        const id = 1;
        ws.addEventListener("message", (ev) => {
          const msg = JSON.parse(ev.data);
          if (msg.id === id) res(!!msg.result?.result?.value);
        });
        ws.send(
          JSON.stringify({
            id,
            method: "Runtime.evaluate",
            params: { expression: "!!document.querySelector('.nav-item')", returnByValue: true },
          }),
        );
      });
      ws.close();
      if (ready) {
        appReadyMs = Date.now() - t0;
        break;
      }
    }
    await sleep(50);
  }

  // 交给采样器（独立进程，避免它自己的 GC 影响页面）
  const args = [`scripts/perf-cdp.mjs`, `--view=${view}`, `--count=${count}`, `--port=${PORT}`];
  const outFile = join(OUTDIR, `${runId}.json`);
  args.push(`--out=${outFile}`);
  const res = sp(process.execPath, args, { encoding: "utf8", maxBuffer: 32 * 1024 * 1024 });

  taskkill();

  let sample = null;
  try {
    sample = existsSync(outFile) ? JSON.parse(readFileSync(outFile, "utf8")) : null;
  } catch {
    sample = null;
  }

  return {
    runId,
    view,
    count,
    coldStartMs: coldMs,
    appReadyMs,
    ok: !!sample,
    sample,
    exitCode: res.status,
    stderrTail: (res.stderr || "").slice(-1200) || undefined,
    stdoutTail: res.status !== 0 ? (res.stdout || "").slice(-800) : undefined,
  };
}

/** ---------- main ---------- */

if (existsSync(CFG) && !existsSync(BAK)) copyFileSync(CFG, BAK);

const results = [];
try {
  for (const runId of RUNS) {
    console.log(`\n[suite] ▶ ${runId}`);
    try {
      const r = await runCase(runId);
      results.push(r);
      const s = r.sample;
      console.log(
        `[suite] ✓ ${runId} 冷启动 ${r.coldStartMs}ms / 首屏 ${s?.firstScreenMs ?? "?"}ms` +
          ` / 卡片 ${s?.dom?.cards ?? "?"} / 节点 ${s?.dom?.nodes ?? "?"}` +
          ` / FPS p50 ${s?.fps?.p50 ?? "?"}`,
      );
      const bad = (s?.asserts ?? []).filter((a) => !a.ok);
      if (bad.length) console.log(`[suite]   ✗ 断言失败：${bad.map((b) => b.name).join("；")}`);
    } catch (e) {
      results.push({ runId, error: String(e) });
      console.error(`[suite] ✗ ${runId}: ${e}`);
    }
  }
} finally {
  taskkill();
  if (existsSync(BAK)) {
    copyFileSync(BAK, CFG);
    console.log("[suite] 已还原 settings.json");
  }
}

writeFileSync(join(OUTDIR, "suite-summary.json"), JSON.stringify(results, null, 2), "utf8");
console.log(`\n[suite] 汇总写入 ${join(OUTDIR, "suite-summary.json")}`);
