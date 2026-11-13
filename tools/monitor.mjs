/**
 * SafeRoom 资源监控（独立于应用的旁路程序）。
 *
 * 两路数据：
 *   1) 进程/系统计数器 —— 由 PowerShell 子进程按固定间隔产出 CSV 行；
 *   2) 下载队列状态 —— 通过 CDP 读后端 download_list，汇总条数与吞吐。
 *
 * 用法：
 *   node tools/monitor.mjs --out tools/monitor/run-20261113 --interval 5000
 *   加 --minutes 30 可定时收工（默认一直采到 Ctrl+C）。
 */

import { spawn } from "node:child_process";
import { createWriteStream, existsSync, mkdirSync, writeFileSync } from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { connect } from "./lib/cdp.mjs";

const argv = process.argv.slice(2);
const arg = (name, dflt) => {
  const i = argv.indexOf(`--${name}`);
  return i >= 0 && argv[i + 1] ? argv[i + 1] : dflt;
};

const interval = Number(arg("interval", 5000));
const outDir = path.resolve(arg("out", path.join("tools", "monitor", `run-${stamp()}`)));
const maxMinutes = Number(arg("minutes", 0));
const port = Number(arg("cdp", 9223));

function stamp() {
  const d = new Date();
  const p = (n) => String(n).padStart(2, "0");
  return `${d.getFullYear()}${p(d.getMonth() + 1)}${p(d.getDate())}-${p(d.getHours())}${p(d.getMinutes())}${p(d.getSeconds())}`;
}

function openWriter(file) {
  const stream = createWriteStream(path.join(outDir, file), { flags: "a" });
  return {
    write(line) {
      stream.write(line.endsWith("\n") ? line : `${line}\n`);
    },
    close() {
      stream.end();
    },
  };
}

mkdirSync(outDir, { recursive: true });

// 表头只在文件不存在时写一次：续采同一个目录时不能重复插表头
const queueFile = path.join(outDir, "queue.csv");
const queueIsNew = !existsSync(queueFile);

const procCsv = openWriter("process.csv");
const queueCsv = openWriter("queue.csv");
if (queueIsNew) {
  queueCsv.write("ts,total,queued,downloading,verifying,done,error,speed_mbps,bytes_done_gb,bytes_total_gb");
}

const startedAt = new Date().toISOString();
const meta = {
  startedAt,
  intervalMs: interval,
  host: os.hostname(),
  platform: `${os.platform()} ${os.release()}`,
  cpu: os.cpus()[0]?.model ?? "unknown",
  cores: os.cpus().length,
  totalMemGb: Math.round((os.totalmem() / 1024 ** 3) * 10) / 10,
  app: "SafeRoom.exe",
  node: process.version,
};
writeFileSync(path.join(outDir, "meta.json"), JSON.stringify(meta, null, 2), "utf8");

// ---------- 1) 进程与系统计数器 ----------
const psScript = fileURLToPath(new URL("./sample.ps1", import.meta.url));
const ps = spawn(
  "powershell.exe",
  ["-NoProfile", "-ExecutionPolicy", "Bypass", "-File", psScript, "-IntervalMs", String(interval)],
  { windowsHide: true },
);

let headerSeen = false;
let procBuf = "";
ps.stdout.setEncoding("utf8");
ps.stdout.on("data", (chunk) => {
  procBuf += chunk;
  let nl;
  while ((nl = procBuf.indexOf("\n")) >= 0) {
    const line = procBuf.slice(0, nl).trim();
    procBuf = procBuf.slice(nl + 1);
    if (!line) continue;
    if (line.startsWith("ts,")) {
      if (!headerSeen) {
        procCsv.write(line);
        headerSeen = true;
      }
      continue;
    }
    procCsv.write(line);
  }
});
ps.stderr.setEncoding("utf8");
ps.stderr.on("data", (d) => process.stderr.write(`[sample.ps1] ${d}`));

// ---------- 2) 队列状态 ----------
let client = null;
async function queueSnapshot() {
  if (!client) {
    try {
      client = await connect(port);
    } catch {
      return null;
    }
  }
  try {
    const tasks = await client.invoke("download_list");
    const rows = Array.isArray(tasks) ? tasks : [];
    if (!rows.length) return { total: 0, queued: 0, downloading: 0, verifying: 0, done: 0, error: 0, speed: 0, doneBytes: 0, totalBytes: 0 };
    const by = (s) => rows.filter((t) => t.status === s).length;
    const speed = rows
      .filter((t) => !t.parent)
      .reduce((sum, t) => sum + (t.speed ?? 0), 0);
    const doneBytes = rows
      .filter((t) => !t.parent)
      .reduce((sum, t) => sum + (t.bytesDone ?? 0), 0);
    const totalBytes = rows
      .filter((t) => !t.parent)
      .reduce((sum, t) => sum + (t.bytesTotal ?? 0), 0);
    return {
      total: rows.length,
      queued: by("queued") + by("resolving"),
      downloading: by("downloading") + by("copying") + by("paused"),
      verifying: by("verifying"),
      done: by("done"),
      error: by("error") + by("canceled"),
      speed,
      doneBytes,
      totalBytes,
    };
  } catch (e) {
    client?.close?.();
    client = null;
    process.stderr.write(`[queue] ${e.message}\n`);
    return null;
  }
}

const queueTimer = setInterval(async () => {
  const s = await queueSnapshot();
  if (!s) return;
  const ts = new Date().toISOString();
  queueCsv.write(
    [
      ts,
      s.total,
      s.queued,
      s.downloading,
      s.verifying,
      s.done,
      s.error,
      (s.speed / 1024 / 1024).toFixed(2),
      (s.doneBytes / 1024 ** 3).toFixed(3),
      (s.totalBytes / 1024 ** 3).toFixed(3),
    ].join(","),
  );
}, interval);

process.stdout.write(`监控目录：${outDir}\n采样间隔：${interval}ms\n`);

// ---------- 收尾 ----------
let stopping = false;
async function stop(code = 0) {
  if (stopping) return;
  stopping = true;
  clearInterval(queueTimer);
  ps.kill();
  procCsv.close();
  queueCsv.close();
  const endedAt = new Date().toISOString();
  writeFileSync(
    path.join(outDir, "meta.json"),
    JSON.stringify({ ...meta, endedAt, durationMin: Math.round(((Date.parse(endedAt) - Date.parse(startedAt)) / 60000) * 10) / 10 }, null, 2),
    "utf8",
  );
  process.stdout.write(`监控已停止：${outDir}\n`);
  process.exit(code);
}

process.on("SIGINT", () => stop(0));
process.on("SIGTERM", () => stop(0));
if (maxMinutes > 0) setTimeout(() => stop(0), maxMinutes * 60000);
