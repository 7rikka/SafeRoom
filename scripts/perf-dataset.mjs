#!/usr/bin/env node
/**
 * 造一份用于性能测试的假库（C 组大列表用）。
 *
 *   node scripts/perf-dataset.mjs --dir=D:\perf-lib --count=5000
 *
 * 做法：拿库里最小的那条真 vpk 与它的封面，用**硬链接**复制 N 份。
 * 硬链接不占额外空间（同一 inode），但路径各不相同 —— 扫描器、缩略图缓存、
 * 前端的 key 都按路径区分，所以对被测代码来说就是 N 条独立 MOD。
 *
 * 为什么不用真 MOD：5000 条 × 平均 100 MB 是 500 GB，且没有任何测试价值 ——
 * C 组测的是「条目数」对渲染的影响，不测 vpk 内容。
 *
 * 造出来的目录可以直接在应用里「添加文件夹」指向它，测完删掉即可（真身文件不受影响，
 * 硬链接删除只是减一个引用计数）。
 */
import { existsSync, readdirSync, statSync, linkSync, mkdirSync } from "node:fs";
import { join, resolve } from "node:path";

const argOf = (name, dflt) => {
  const hit = process.argv.slice(2).find((a) => a === `--${name}` || a.startsWith(`--${name}=`));
  if (!hit) return dflt;
  return hit.includes("=") ? hit.split("=").slice(1).join("=") : "";
};

const dir = resolve(argOf("dir", "D:/perf-lib/mods"));
/** 复制源：默认取 ../../../mod 里最小的那条；也可以 --src= 指定 */
const srcRoot = resolve(argOf("src", "D:/mod"));
const count = Number(argOf("count", "5000"));

/** 在源库里挑体积最小的一条（带封面优先），这样硬链接的 inode 本身也小 */
function pickSource(root) {
  let best = null;
  for (const dirName of readdirSync(root)) {
    const p = join(root, dirName);
    let st;
    try {
      st = statSync(p);
    } catch {
      continue;
    }
    if (!st.isDirectory()) continue;
    let files;
    try {
      files = readdirSync(p);
    } catch {
      continue;
    }
    const vpk = files.find((f) => f.toLowerCase().endsWith(".vpk"));
    if (!vpk) continue;
    const vpkPath = join(p, vpk);
    const size = statSync(vpkPath).size;
    const cover = files.find((f) => /\.(jpe?g|png)$/i.test(f));
    const cand = { vpk: vpkPath, cover: cover ? join(p, cover) : null, size };
    if (!best || cand.size < best.size) best = cand;
  }
  return best;
}

const src = pickSource(srcRoot);
if (!src) {
  console.error(`[perf] ${srcRoot} 里找不到带 vpk 的子目录`);
  process.exit(1);
}
console.log(
  `[perf] 源: ${src.vpk} (${(src.size / 1024).toFixed(0)} KB)` +
    (src.cover ? ` + ${src.cover}` : "（无封面）"),
);

mkdirSync(dir, { recursive: true });

/** 硬链接；跨卷或不支持时退回复制（会提示，因为复制 5000 份很占地方） */
async function place(target, source, tag) {
  if (existsSync(target)) return "skip";
  try {
    linkSync(source, target);
    return "link";
  } catch (e) {
    if (e.code === "EEXIST") return "skip";
    console.warn(`[perf] ${tag} 硬链接失败（${e.code}），改用复制：${target}`);
    const { copyFileSync } = await import("node:fs");
    copyFileSync(source, target);
    return "copy";
  }
}

const started = Date.now();
let linked = 0;
let copied = 0;
let skipped = 0;

for (let i = 0; i < count; i += 1) {
  // 用 1000000+i 当文件名：纯数字，像工坊 id，也不会和真库里的键撞上
  const id = String(1_000_000 + i);
  const r = await place(join(dir, `${id}.vpk`), src.vpk, "vpk");
  if (r === "link") linked += 1;
  else if (r === "copy") copied += 1;
  else skipped += 1;
  if (src.cover) {
    const ext = src.cover.toLowerCase().endsWith(".png") ? ".png" : ".jpg";
    const r2 = await place(join(dir, `${id}${ext}`), src.cover, "cover");
    if (r2 === "copy") copied += 1;
  }
}

const secs = ((Date.now() - started) / 1000).toFixed(1);
console.log(
  `[perf] 完成 ${count} 条：硬链接 ${linked}，复制 ${copied}，已存在跳过 ${skipped}，用时 ${secs}s`,
);
console.log(`[perf] 目录: ${dir}`);
