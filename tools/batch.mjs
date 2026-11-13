/**
 * 批量下载驱动：把清单里的 5000 个 MOD 一条条灌进 SafeRoom 队列并盯到收工。
 *
 * 不点界面、不走深链，直接通过 CDP invoke 后端命令——5000 次要几万次点击，
 * 只能程序化。
 *
 * 几个必须自己兜住的点：
 *   - 应用的历史记录有 300 条上限，攒满会裁掉旧记录，所以要定期 download_clear
 *     （只清已完成，不动正在跑的）；
 *   - 同一 id 在队列里还活着时 download_add 会复用，但已完成的不会被复用，
 *     重复灌等于重下一遍，因此靠 results.jsonl 记住已经收工的 id；
 *   - 应用重启会把没收尾的任务标成 canceled，脚本看到 canceled 要把它放回待跑队列；
 *   - 外网说断就断（实测 02:02 一整批 52 条全部「无法连接 Steam 接口」），所以有
 *     熔断：连续若干条都栽在连不上，就停止灌新任务，每 60s 指数退避试探一条，
 *     通了再全速——不然 3700 条会被一次性烧成 error；
 *   - error 记录默认不再重跑（避免死循环），要重跑加 --retry-failed，它会把上一轮的
 *     error 行挪进 failed-round*.jsonl，results.jsonl 只剩 done。
 *
 * 用法：
 *   node tools/batch.mjs --list tools/mod-list.json --out tools/run --limit 20
 *   node tools/batch.mjs --list tools/mod-list.json --out tools/run --retry-failed
 */

import { appendFileSync, existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import path from "node:path";
import { connect, sleep } from "./lib/cdp.mjs";

const argv = process.argv.slice(2);
const arg = (name, dflt) => {
  const i = argv.indexOf(`--${name}`);
  return i >= 0 && argv[i + 1] ? argv[i + 1] : dflt;
};

const listFile = path.resolve(arg("list", path.join("tools", "mod-list.json")));
const outDir = path.resolve(arg("out", path.join("tools", "run")));
const depth = Number(arg("depth", 12)); // 队列里同时保持多少条
const maxRetry = Number(arg("retry", 2));
const limit = Number(arg("limit", 0)); // >0 时只跑前 N 条（试跑用）
const port = Number(arg("cdp", 9223));
const retryFailed = argv.includes("--retry-failed");
// 连续这么多条都栽在「连不上 Steam」就熔断，别把剩余的清单一次烧完
const breakAfter = Number(arg("break-after", 6));

const ACTIVE = new Set(["queued", "resolving", "downloading", "copying", "verifying", "grouping", "paused"]);

mkdirSync(outDir, { recursive: true });
const resultsFile = path.join(outDir, "results.jsonl");
const stateFile = path.join(outDir, "state.json");

// --retry-failed：把上一轮的 error 行挪进 failed-round*.jsonl，让这些 id 重新进待跑队列。
// 不挪的话 record() 看见 key 已存在会直接跳过，等于白跑一轮统计。
if (retryFailed && existsSync(resultsFile)) {
  const keep = [];
  const drop = [];
  for (const line of readFileSync(resultsFile, "utf8").split("\n")) {
    if (!line.trim()) continue;
    let r;
    try {
      r = JSON.parse(line);
    } catch {
      continue; // 半行（上次被硬杀）直接丢，别留着撑坏 JSON 解析
    }
    (r.status === "error" ? drop : keep).push(line);
  }
  if (drop.length) {
    let round = 1;
    while (existsSync(path.join(outDir, `failed-round${round}.jsonl`))) round += 1;
    writeFileSync(path.join(outDir, `failed-round${round}.jsonl`), `${drop.join("\n")}\n`, "utf8");
    writeFileSync(resultsFile, keep.length ? `${keep.join("\n")}\n` : "", "utf8");
    console.log(`--retry-failed：${drop.length} 条失败记录挪到 failed-round${round}.jsonl，本轮重跑`);
  }
}

const catalog = JSON.parse(readFileSync(listFile, "utf8"));
const byId = new Map(catalog.map((it) => [it.id, it]));

// ---------- 断点恢复 ----------
const recorded = []; // {id, status, bytes, key}
const recordedKeys = new Set();
const doneIds = new Set();
const failedIds = new Set();
if (existsSync(resultsFile)) {
  for (const line of readFileSync(resultsFile, "utf8").split("\n")) {
    if (!line.trim()) continue;
    try {
      const r = JSON.parse(line);
      recorded.push(r);
      recordedKeys.add(r.key);
      if (r.status === "done") doneIds.add(r.id);
      if (r.status === "error") failedIds.add(r.id);
    } catch {
      /* 半行（上次被中断）忽略 */
    }
  }
}

let pending = catalog.filter((it) => !doneIds.has(it.id) && !failedIds.has(it.id));
if (limit > 0) pending = pending.slice(0, limit);
const totalToRun = pending.length;
if (!totalToRun) {
  console.log("没有待跑的条目（results.jsonl 里都已经收工）。");
  process.exit(0);
}

const attempts = new Map();
const inflight = new Set();
// 本次进程期间真正灌进去过的 id：应用里可能还躺着上一轮的历史记录（status 已是
// done），不筛掉会被当成"刚跑完的一条"写进 results.jsonl，统计就虚了
const queuedIds = new Set();
const retriedAt = new Map();

const startedAt = new Date().toISOString();
let client = null;
let shutdown = false;

async function ensureClient() {
  if (client) return client;
  client = await connect(port);
  return client;
}

function record(task, status, extra = {}) {
  if (recordedKeys.has(task.key)) return false;
  recordedKeys.add(task.key);
  const item = byId.get(task.workshopId);
  const row = {
    id: task.workshopId,
    key: task.key,
    status,
    bytes: task.bytesDone ?? item?.bytes ?? 0,
    expectedBytes: item?.bytes ?? 0,
    elapsedMs: task.startedAt && task.finishedAt ? task.finishedAt - task.startedAt : null,
    title: task.title,
    group: item?.group ?? "",
    error: status === "error" ? (task.error ?? "").slice(0, 200) : null,
    at: new Date().toISOString(),
    ...extra,
  };
  appendFileSync(resultsFile, `${JSON.stringify(row)}\n`);
  recorded.push(row);
  if (status === "done") doneIds.add(task.workshopId);
  if (status === "error") failedIds.add(task.workshopId);
  return true;
}

let lastLog = 0;
let clearedAt = Date.now();
let failuresThisTick = 0;

// 熔断状态：连续若干条栽在「连不上 Steam」就停灌新任务，只放一条探针试探，
// 试探失败按 60s → 2min → 4min … 指数退避，通了立刻恢复全速。
let connFailStreak = 0;
let networkHold = false;
let holdProbeAt = 0;
const HOLD_PROBE_MS = 60000;
const HOLD_PROBE_MAX_MS = 10 * 60000;

/** 这类失败说明是外网断了，不是某个 MOD 有问题——重试它没意义，要停的是整条流水线 */
const isConnectFail = (task) =>
  /无法连接 Steam|连接超时|timed out|timeout|Connection reset|dns|actively refused/i.test(task.error ?? "");

function enterHold() {
  networkHold = true;
  holdProbeAt = Date.now() + HOLD_PROBE_MS;
  console.log(
    `[网络] 连续 ${connFailStreak} 条连不上 Steam 接口，停止灌新任务；每 ${HOLD_PROBE_MS / 1000}s 试探一条，通了自动恢复`,
  );
}

async function tick() {
  const c = await ensureClient();
  const tasks = await c.invoke("download_list");
  const rows = Array.isArray(tasks) ? tasks : [];
  const mine = rows.filter((t) => !t.parent);

  const active = mine.filter((t) => ACTIVE.has(t.status));
  for (const t of active) {
    inflight.add(t.workshopId);
    queuedIds.add(t.workshopId);
  }

  // 1) 收工 / 失败的结果先落盘，再谈别的
  let fresh = 0;
  for (const t of mine) {
    if (!queuedIds.has(t.workshopId)) continue; // 不是我灌的（历史残留），别记
    if (t.status === "done") {
      if (record(t, "done")) fresh += 1;
      inflight.delete(t.workshopId);
      if (networkHold) {
        networkHold = false;
        console.log("[网络] 探针下载成功，恢复全速灌任务");
      }
      connFailStreak = 0;
    } else if (t.status === "error") {
      const tries = (attempts.get(t.workshopId) ?? 0) + 1;
      if (tries > maxRetry) {
        if (record(t, "error", { attempts: tries })) fresh += 1;
        inflight.delete(t.workshopId);
        if (isConnectFail(t)) {
          connFailStreak += 1;
          if (!networkHold && connFailStreak >= breakAfter) {
            enterHold();
          } else if (networkHold) {
            const backoff = Math.min(HOLD_PROBE_MAX_MS, HOLD_PROBE_MS * 2 ** Math.min(4, connFailStreak - breakAfter));
            holdProbeAt = Date.now() + backoff;
            console.log(`[网络] 探针仍失败，${Math.round(backoff / 1000)}s 后再试`);
          }
        } else {
          // VPK 损坏之类：网络是通的，把熔断计数清掉
          connFailStreak = 0;
        }
      } else {
        attempts.set(t.workshopId, tries);
        const last = retriedAt.get(t.workshopId) ?? 0;
        if (Date.now() - last > 5000) {
          retriedAt.set(t.workshopId, Date.now());
          await c.invoke("download_retry", { key: t.key }).catch(() => {});
        }
      }
    } else if (t.status === "canceled") {
      // 应用重启 / 手动取消：放回队首重跑，别让清单里悄悄缺一条
      inflight.delete(t.workshopId);
      if (!doneIds.has(t.workshopId) && !failedIds.has(t.workshopId)) {
        const item = byId.get(t.workshopId);
        if (item && !pending.some((p) => p.id === item.id)) pending.unshift(item);
        await c.invoke("download_remove", { key: t.key }).catch(() => {});
      }
    }
  }

  // 2) 补任务：队列水位低于 depth 就继续灌
  let need = depth - active.length;
  if (networkHold) {
    // 熔断期间不补队列，只在退避时间到点时放一条探针——它成不成由结果说话
    need = Date.now() >= holdProbeAt ? Math.min(need, 1) : 0;
  }
  let enqueued = 0;
  for (let i = 0; i < need && pending.length; i += 1) {
    const item = pending.shift();
    try {
      await c.invoke("download_add", {
        workshopId: item.id,
        libraryId: null,
        title: item.name || null,
        thumb: null,
      });
      inflight.add(item.id);
      queuedIds.add(item.id);
      enqueued += 1;
    } catch (e) {
      // 入队失败（库不可用等）不能把条目丢掉，塞回队首等下一轮
      pending.unshift(item);
      failuresThisTick += 1;
      if (failuresThisTick > 5) throw e;
      break;
    }
  }

  // 3) 历史攒太多会触发 300 条裁剪，定期清掉收工的记录
  if (mine.length > 150 || fresh > 0) {
    if (Date.now() - clearedAt > 20000) {
      clearedAt = Date.now();
      await c.invoke("download_clear").catch(() => {});
    }
  }

  const finished = doneIds.size;
  const failed = failedIds.size;
  const running = active.length;
  const now = Date.now();
  if (now - lastLog > 30000) {
    lastLog = now;
    const speed = mine.reduce((s, t) => s + (t.speed ?? 0), 0);
    console.log(
      `[${new Date().toLocaleTimeString()}] 完成 ${finished}/${catalog.length} · 失败 ${failed} · 队列 ${running} · 待灌 ${pending.length} · ${(speed / 1048576).toFixed(1)} MB/s · 已运行 ${elapsedMin().toFixed(0)} 分${networkHold ? " · 网络熔断中" : ""}`,
    );
  }

  return { active: running, pending: pending.length, finished, failed, enqueued };
}

function elapsedMin() {
  return (Date.now() - Date.parse(startedAt)) / 60000;
}

function writeState(extra = {}) {
  writeFileSync(
    stateFile,
    JSON.stringify(
      {
        startedAt,
        endedAt: new Date().toISOString(),
        totalToRun,
        done: doneIds.size,
        failed: failedIds.size,
        pending: pending.length,
        depth,
        elapsedMin: Math.round(elapsedMin() * 10) / 10,
        ...extra,
      },
      null,
      2,
    ),
    "utf8",
  );
}

process.on("SIGINT", () => {
  shutdown = true;
  writeState({ interrupted: true });
  console.log("\n收到中断，已保存进度（再跑一遍会从 results.jsonl 续上）。");
  process.exit(0);
});

console.log(`清单 ${catalog.length} 条，本次要跑 ${totalToRun} 条；已收工 ${doneIds.size} 条`);
let idleTicks = 0;

for (;;) {
  if (shutdown) break;
  try {
    const s = await tick();
    if (s.active === 0 && s.pending === 0 && !networkHold) {
      idleTicks += 1;
      if (idleTicks >= 3) {
        writeState();
        console.log(`全部收工：完成 ${doneIds.size}，失败 ${failedIds.size}`);
        break;
      }
    } else {
      idleTicks = 0;
    }
  } catch (e) {
    console.error(`[tick] ${e.message}`);
    client?.close?.();
    client = null;
    await sleep(3000);
  }
  await sleep(1500);
}

writeState();
process.exit(0);
