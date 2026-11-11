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
import { existsSync } from "node:fs";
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

/** cargo 只装在 ~/.cargo/bin，不在系统 PATH；tauri CLI 内部要调 cargo metadata，必须能找得到 */
const env = { ...process.env };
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

killRunning();

if (!has("no-build")) {
  // 用 tauri build --debug：它把 dist 内嵌进二进制。
  // 注意不能用裸 cargo build —— debug 二进制会去连 devUrl(1420)，dev server 没起就是空白页。
  // beforeBuildCommand 已配置为 `npm run build`（vue-tsc + vite build），所以这里是完整校验。
  run(npxCmd, ["tauri", "build", "--debug", "--no-bundle"]);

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

const cdp = argOf("cdp");
if (cdp !== undefined) {
  env.WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS = `--remote-debugging-port=${cdp || "9223"}`;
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
