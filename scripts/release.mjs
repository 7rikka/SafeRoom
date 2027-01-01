#!/usr/bin/env node
/**
 * 发版收尾：把打好的安装包算成 `latest.json` 里的一条记录。
 *
 * 为什么要有这个脚本：`latest.json` 的 `sha256` 是**客户端硬性要求**的（没有摘要
 * 一律拒绝下载，`update.rs` 里写明了原因）。手填摘要意味着每次发版都要：
 * 找产物 → 跑 certutil → 复制 64 位十六进制 → 粘进 JSON → 别粘错行。
 * 漏一次，所有客户端就都更新不了，而且报错是「清单里没有 sha256」，看着像客户端坏了。
 *
 * 用法：
 *   node scripts/release.mjs --channel stable --notes "修了 xxx"
 *   node scripts/release.mjs --channel beta --dry-run       # 只看会写什么
 *   node scripts/release.mjs --verify                       # 只检查清单完整性
 *
 * 默认从 `src-tauri/target/release/bundle/**` 找当前版本的安装包；用
 * `CARGO_TARGET_DIR` 时传 `--target-dir <dir>`。找不到就报错退出，不猜。
 */
import { createHash } from "node:crypto";
import { createReadStream, existsSync, readdirSync, readFileSync, statSync, writeFileSync } from "node:fs";
import { basename, dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const MANIFEST = join(ROOT, "latest.json");
/**
 * 默认下载前缀：GitHub Release 的原始地址（`…/releases/download/<tag>`）。
 *
 * tag 约定为 `v<版本号>`；客户端下载时会从这条原始地址开始，连不上再自动
 * 回退到内置的中转线路（见 `src-tauri/src/update.rs` 的 `candidate_urls`），
 * 所以清单里写的永远是 GitHub 原始地址，不要写成某个中转。
 */
const DEFAULT_RELEASE_BASE = "https://github.com/7rikka/SafeRoom/releases/download";
const PLATFORM_KEY = "windows-x86_64";
/** 两条产品线：Tauri 主线（stable / beta）与 Rune 版（rune / rune-beta） */
const CHANNELS = ["stable", "beta", "rune", "rune-beta"];

function fail(message) {
  console.error(`\n[release] ${message}\n`);
  process.exit(1);
}

function parseArgs(argv) {
  const opts = {
    channel: "",
    version: "",
    notes: "",
    installer: "",
    targetDir: "",
    urlBase: "",
    dryRun: false,
    verify: false,
  };
  for (let i = 0; i < argv.length; i += 1) {
    const arg = argv[i];
    const value = () => {
      const next = argv[i + 1];
      if (!next || next.startsWith("--")) fail(`${arg} 需要一个值`);
      i += 1;
      return next;
    };
    switch (arg) {
      case "--channel":
        opts.channel = value();
        break;
      case "--version":
        opts.version = value();
        break;
      case "--notes":
        opts.notes = value();
        break;
      case "--installer":
        opts.installer = value();
        break;
      case "--target-dir":
        opts.targetDir = value();
        break;
      case "--url-base":
        opts.urlBase = value();
        break;
      case "--dry-run":
        opts.dryRun = true;
        break;
      case "--verify":
        opts.verify = true;
        break;
      case "-h":
      case "--help":
        console.log(
          [
            "用法: node scripts/release.mjs [选项]",
            "",
            "  --channel stable|beta|rune|rune-beta   要发布的频道（必填，--verify 除外）",
            "  --version <x.y.z>       默认读 package.json",
            "  --notes <文字>          这个版本的更新说明",
            "  --installer <路径>      直接指定安装包，跳过自动查找（rune / rune-beta 必须指定）",
            "  --target-dir <路径>     cargo target 目录（默认 src-tauri/target）",
            "  --url-base <前缀>       下载地址前缀，默认 GitHub Release 原始地址（v<版本号>）",
            "  --dry-run               只打印结果，不写 latest.json",
            "  --verify                只检查清单里每个平台的 sha256 是否齐全",
          ].join("\n"),
        );
        process.exit(0);
        break;
      default:
        fail(`不认识的参数：${arg}`);
    }
  }
  return opts;
}

function readManifest() {
  if (!existsSync(MANIFEST)) fail(`找不到 ${MANIFEST}`);
  try {
    return JSON.parse(readFileSync(MANIFEST, "utf8"));
  } catch (err) {
    fail(`latest.json 不是合法 JSON：${err.message}`);
  }
}

/** 流式算 sha256：安装包几十兆，读进内存没必要 */
function sha256Of(path) {
  return new Promise((ok, no) => {
    const hash = createHash("sha256");
    createReadStream(path)
      .on("data", (chunk) => hash.update(chunk))
      .on("error", no)
      .on("end", () => ok(hash.digest("hex")));
  });
}

/** 在 bundle 目录下找当前版本的安装包（NSIS 优先，MSI 次之） */
function findInstaller(version, targetDir) {
  const base = join(ROOT, targetDir || "src-tauri/target", "release", "bundle");
  if (!existsSync(base)) {
    fail(`找不到打包产物目录：${base}\n先跑 npm run desktop:build，或用 --installer 指定文件`);
  }
  const wanted = [
    `SafeRoom_${version}_x64-setup.exe`,
    `SafeRoom_${version}_x64_en-US.msi`,
    `SafeRoom_${version}_x64.msi`,
  ];
  const found = [];
  const walk = (dir, depth = 0) => {
    if (depth > 3) return;
    for (const entry of readdirSync(dir, { withFileTypes: true })) {
      const path = join(dir, entry.name);
      if (entry.isDirectory()) walk(path, depth + 1);
      else if (wanted.includes(entry.name)) found.push(path);
    }
  };
  walk(base);
  if (!found.length) {
    fail(
      [
        `在 ${base} 下没找到 ${version} 的安装包。`,
        `期望的文件名：${wanted.join(" / ")}`,
        "可能原因：版本号没改（package.json / tauri.conf.json / Cargo.toml 要一致），或者还没打包。",
      ].join("\n"),
    );
  }
  // NSIS 在前：客户端按 exe 走安装器（免 UAC），msi 只是备选
  found.sort((a, b) => (a.endsWith(".exe") ? -1 : 1) - (b.endsWith(".exe") ? -1 : 1));
  return found[0];
}

function verify(manifest) {
  const problems = [];
  const channels = manifest.channels ?? {};
  for (const [name, entry] of Object.entries(channels)) {
    const asset = entry.platforms?.[PLATFORM_KEY];
    if (!asset) {
      problems.push(`${name}：缺 ${PLATFORM_KEY} 平台`);
      continue;
    }
    const digest = (asset.sha256 ?? "").trim();
    if (!/^[0-9a-f]{64}$/.test(digest)) {
      problems.push(`${name}：sha256 ${digest ? `格式不对（${digest.length} 位）` : "是空的"}，客户端会拒绝下载`);
    }
    if (!asset.size) problems.push(`${name}：size 没填（弹窗里不显示体积）`);
    if (!asset.url) problems.push(`${name}：url 是空的`);
  }
  if (problems.length) {
    console.error("[release] 清单有问题：");
    for (const line of problems) console.error(`  - ${line}`);
    console.error("\n用 node scripts/release.mjs --channel <频道> --notes \"...\" 重新生成。");
    process.exit(1);
  }
  console.log(`[release] latest.json 完整（${Object.keys(channels).length} 个频道）`);
}

async function main() {
  const opts = parseArgs(process.argv.slice(2));
  const manifest = readManifest();

  if (opts.verify) {
    verify(manifest);
    return;
  }

  if (!CHANNELS.includes(opts.channel)) {
    fail(`--channel 必须是 ${CHANNELS.join(" 或 ")}`);
  }

  const pkg = JSON.parse(readFileSync(join(ROOT, "package.json"), "utf8"));
  const version = opts.version || pkg.version;
  if (!/^\d+\.\d+\.\d+/.test(version)) fail(`版本号不像版本号：${version}`);
  // 频道和版本号要对得上：带 beta 的频道版本号带 -beta，正式频道不带
  const beta = opts.channel.endsWith("beta");
  if (beta && !/-beta/.test(version)) {
    console.warn(`[release] 提醒：在 ${opts.channel} 频道发 ${version}（不带 -beta 后缀）`);
  }
  if (!beta && /-beta/.test(version)) {
    fail(`${opts.channel} 频道不能发带 -beta 的版本：${version}`);
  }

  let installer;
  if (opts.installer) {
    installer = resolve(opts.installer);
  } else if (opts.channel.startsWith("rune")) {
    // Rune 版是单文件便携 exe（没有 NSIS 安装包），产物名随构建而定，不猜
    fail(`Rune 版请用 --installer 指定单文件 exe 的路径`);
  } else {
    installer = findInstaller(version, opts.targetDir);
  }
  if (!existsSync(installer)) fail(`安装包不存在：${installer}`);
  const size = statSync(installer).size;
  const sha256 = await sha256Of(installer);
  // 默认写 GitHub Release 原始地址；客户端下载时会自动回退到内置中转
  const urlBase = opts.urlBase.trim() || `${DEFAULT_RELEASE_BASE}/v${version}`;
  const url = `${urlBase.replace(/\/+$/, "")}/${basename(installer)}`;

  const entry = manifest.channels[opts.channel];
  if (!entry) fail(`latest.json 里没有「${opts.channel}」频道`);
  entry.version = version;
  entry.pubDate = new Date().toISOString().replace(/\.\d{3}Z$/, "Z");
  if (opts.notes.trim()) entry.notes = opts.notes.trim();
  entry.platforms = entry.platforms ?? {};
  entry.platforms[PLATFORM_KEY] = {
    url,
    sha256,
    size,
  };

  const text = `${JSON.stringify(manifest, null, 2)}\n`;
  if (opts.dryRun) {
    console.log("[release] --dry-run，不写文件。将要写进 latest.json：");
    console.log(JSON.stringify({ channel: opts.channel, [PLATFORM_KEY]: entry.platforms[PLATFORM_KEY] }, null, 2));
    console.log(`[release] 安装包：${installer}（${(size / 1024 / 1024).toFixed(1)} MB）`);
    return;
  }
  writeFileSync(MANIFEST, text);
  console.log(`[release] 已更新 latest.json（${opts.channel}）`);
  console.log(`  version : ${version}`);
  console.log(`  file    : ${basename(installer)}（${(size / 1024 / 1024).toFixed(1)} MB）`);
  console.log(`  sha256  : ${sha256}`);
  console.log(`  url     : ${url}`);
  console.log("\n接下来把安装包传到 GitHub Release（tag 与 url 里的 v<版本号> 一致），");
  console.log("并把 latest.json 推到仓库根目录（master 分支），客户端才能通过原始线路或中转拿到。");
}

main().catch((err) => fail(err?.stack || String(err)));
