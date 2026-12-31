#!/usr/bin/env node
/**
 * 一条命令完成「编译 + 启动」，用于每次改动后的自检。
 *
 *   node scripts/run-app.mjs                  # 类型检查 + 前端构建 + Rust 编译 + 启动
 *   node scripts/run-app.mjs --no-build       # 只启动已编译的产物
 *   node scripts/run-app.mjs --game=<L4D2目录> # 指定游戏目录（等价于 L4D2_DIR）
 *   node scripts/run-app.mjs --cdp[=9223]     # 开 WebView2 远程调试端口，便于截图/抓 DOM
 *   node scripts/run-app.mjs --wait           # 前台等待（脚本不退出，app 关闭后才返回）
 *
 * 说明：tauri 的 generate_context! 在编译期就把 dist 嵌进二进制，所以改前端也必须重新编译后端，
 * 否则窗口里还是旧资源。因此这里统一走 `tauri build --debug --no-bundle`（会先跑 npm run build）。
 */
import { spawn, spawnSync } from "node:child_process";
import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { homedir } from "node:os";
import { fileURLToPath } from "node:url";
import { dirname, join, resolve } from "node:path";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
/** 产物目录：默认在当前项目里；C 盘不够时可以 `CARGO_TARGET_DIR=E:/xxx` 挪到别的盘 */
const targetDir = process.env.CARGO_TARGET_DIR
  ? resolve(process.env.CARGO_TARGET_DIR)
  : join(root, "src-tauri", "target");
const exe = join(targetDir, "debug", "SafeRoom.exe");
const isWin = process.platform === "win32";
/**
 * 构建临时文件（链接器中间文件、CDP 配置等）统一放到产物目录下的 .build-tmp。
 * 默认系统 TEMP 在 C 盘，调试构建的链接中间文件动辄几个 G，会把 C 盘直接写满；
 * 产物目录在 D 盘时这些文件也就跟着落在 D 盘。
 */
const buildTmp = join(targetDir, ".build-tmp");
const buildCache = join(root, ".build-cache");
mkdirSync(buildTmp, { recursive: true });
mkdirSync(buildCache, { recursive: true });

/** cargo 只装在 ~/.cargo/bin，不在系统 PATH；tauri CLI 内部要调 cargo metadata，必须能找得到 */
const env = { ...process.env };
// 构建子进程（cargo / rustc / MSVC 链接器 / npm / tauri CLI）的临时文件和缓存全部指向 D 盘
env.TEMP = buildTmp;
env.TMP = buildTmp;
env.TMPDIR = buildTmp;
env.npm_config_cache = join(buildCache, "npm");
{
  const cargoBin = join(homedir(), ".cargo", "bin");
  if (existsSync(cargoBin)) {
    // Windows 的环境变量名大小写不定（Path / PATH），只改已存在的那一个，避免出现两个键
    const key = Object.keys(env).find((k) => k.toUpperCase() === "PATH") ?? "PATH";
    const sep = isWin ? ";" : ":";
    const parts = (env[key] ?? "").split(sep).filter(Boolean);
    if (!parts.some((p) => p.toLowerCase() === cargoBin.toLowerCase())) {
      env[key] = [cargoBin, ...parts].join(sep);
    }
  }
}

const args = process.argv.slice(2);
const has = (name) => args.some((a) => a === `--${name}` || a.startsWith(`--${name}=`));
const argOf = (name) => {
  const hit = args.find((a) => a === `--${name}` || a.startsWith(`--${name}=`));
  if (!hit) return undefined;
  const [, value] = hit.split("=");
  return value ?? "";
};

function run(cmd, cmdArgs, extraEnv = {}) {
  const started = Date.now();
  const label = `${cmd.split(/[\\/]/).pop()} ${cmdArgs.join(" ")}`;
  console.log(`\n[run-app] ▶ ${label}`);
  const res = spawnSync(cmd, cmdArgs, {
    cwd: root,
    stdio: "inherit",
    shell: isWin && !cmd.includes("\\"),
    env: { ...env, ...extraEnv },
  });
  const secs = ((Date.now() - started) / 1000).toFixed(1);
  if (res.status !== 0) {
    console.error(`\n[run-app] ✗ 失败（${secs}s）：${label}`);
    process.exit(res.status ?? 1);
  }
  console.log(`[run-app] ✓ ${secs}s`);
}

const npxCmd = isWin ? "npx.cmd" : "npx";

/** 旧实例会占住 target/debug 里的文件和 incremental 锁，编译前先关掉 */
function killRunning() {
  if (!isWin) {
    spawnSync("pkill", ["-f", "SafeRoom"], { stdio: "ignore" });
    return;
  }
  const res = spawnSync("taskkill", ["/F", "/IM", "SafeRoom.exe", "/T"], {
    stdio: "ignore",
  });
  if (res.status === 0) console.log("[run-app] 已关闭上一个实例");
}

/**
 * 顺手收掉上一轮留下的 WebView2 进程，并等它把用户数据目录放开。
 *
 * 强制结束 SafeRoom.exe 时，它拉起来的 msedgewebview2 不一定会跟着退：这些
 * 孤儿进程还占着 `%LOCALAPPDATA%\<标识>\EBWebView` 这个用户数据目录，下一次
 * 启动就会卡在「WebView2 建出来了但页面永远空白」——现象是窗口全白、渲染进程
 * CPU 为 0、DevTools 连上也拿不到任何返回，非常像程序写坏了，其实只是目录被锁。
 *
 * 就算进程已经退出，profile 里的锁也要过一会儿才真正释放，所以杀完必须等一下；
 * 以前是「杀掉旧实例 → 立刻拉起新实例」，十次里有几次就撞在这个窗口上。
 *
 * 只杀命令行里带本应用标识的那些：同一台机器上 Clash、系统搜索也在用 WebView2，
 * 不能按进程名一刀切。
 */
async function killOrphanWebviews() {
  if (!isWin) return;
  const script =
    "$p = Get-CimInstance Win32_Process -Filter \"Name='msedgewebview2.exe'\" | " +
    "Where-Object { $_.CommandLine -match 'com\\.saferoom\\.app' }; " +
    "$p | ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }; " +
    "$p.Count";
  let tries = 0;
  for (;;) {
    const res = spawnSync("powershell", ["-NoProfile", "-NonInteractive", "-Command", script], {
      encoding: "utf8",
    });
    const left = Number((res.stdout ?? "").trim().split(/\s+/).pop() || 0);
    if (left > 0) console.log(`[run-app] 清理残留 WebView2：${left} 个`);
    if (!left || tries >= 10) break;
    tries += 1;
    await new Promise((r) => setTimeout(r, 400));
  }
  if (tries > 0) console.log("[run-app] 等 WebView2 释放用户数据目录");
}

killRunning();
await killOrphanWebviews();

/** 调试端口：编译前就要知道 —— 主窗口配置里的 `additionalBrowserArgs` 会盖掉
 *  `WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS`，只设环境变量是打不开端口的 */
const cdp = argOf("cdp");
const cdpPort = cdp || "9223";

/**
 * 造一份带调试端口的 tauri 配置。
 *
 * 只覆盖 `app.windows`，其余字段沿用原配置；窗口整份复制再往参数尾巴上补
 * `--remote-debugging-port`，避免和 `--no-sandbox` 那串既有参数打架。
 * 文件放系统临时目录，不落进仓库。
 */
function cdpConfigPath() {
  const src = join(root, "src-tauri", "tauri.conf.json");
  const conf = JSON.parse(readFileSync(src, "utf8"));
  const windows = (conf.app?.windows ?? []).map((w) => {
    const args = w.additionalBrowserArgs ?? "";
    if (w.label !== "main" || args.includes("remote-debugging-port")) return w;
    // 仅调试构建：启动时不抢前台焦点，免得重建/自检把用户正在操作的窗口顶掉；
    // 正式构建（不带 --cdp）仍沿用 tauri.conf.json 的默认聚焦行为。
    return {
      ...w,
      focus: false,
      additionalBrowserArgs: `${args} --remote-debugging-port=${cdpPort}`.trim(),
    };
  });
  const out = join(buildTmp, `saferoom-cdp-${cdpPort}.json`);
  writeFileSync(out, JSON.stringify({ app: { windows } }, null, 2), "utf8");
  return out;
}

if (!has("no-build")) {
  // 用 tauri build --debug：它把 dist 内嵌进二进制。
  // 注意不能用裸 cargo build —— debug 二进制会去连 devUrl(1420)，dev server 没起就是空白页。
  // beforeBuildCommand 已配置为 `npm run build`（vue-tsc + vite build），所以这里是完整校验。
  const buildArgs = ["tauri", "build", "--debug", "--no-bundle"];
  if (cdp !== undefined) buildArgs.push("--config", cdpConfigPath());
  run(npxCmd, buildArgs);

  // 软链接子程序是独立的 bin（src/bin/link.rs），tauri 只保证主程序，
  // 这里补编译一次，免得软链接模式因为找不到它而静默退回复制。
  run("cargo", ["build", "--manifest-path", join("src-tauri", "Cargo.toml"), "--bin", "SafeRoomLink"]);
}

if (!existsSync(exe)) {
  console.error(`[run-app] 找不到可执行文件：${exe}`);
  process.exit(1);
}

const game = argOf("game");
if (game) env.L4D2_DIR = game;

if (cdp !== undefined) {
  // 兜底：万一配置里的参数没带上（例如 --no-build 复用旧二进制），环境变量还能生效。
  // 正常情况下端口已经写进二进制了，这一行不改变行为。
  env.WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS = `--remote-debugging-port=${cdpPort}`;
}

const wait = has("wait");
const child = spawn(exe, [], {
  env,
  // detached 时脚本退出后 app 继续活着（普通终端用法）；
  // --wait 时保持前台附着，进程树被外部回收时 app 也会跟着退出（自动化验证用法）。
  detached: !wait,
  stdio: wait ? "inherit" : "ignore",
});
if (!wait) child.unref();

console.log(`\n[run-app] 已启动 pid=${child.pid}`);
if (game) console.log(`[run-app] 游戏目录: ${game}`);
if (cdp !== undefined) console.log(`[run-app] CDP: http://127.0.0.1:${cdp || "9223"}/json/list`);

if (wait) {
  child.on("exit", (code) => {
    console.log(`[run-app] app 已退出 code=${code}`);
    process.exit(code ?? 0);
  });
}
