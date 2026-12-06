/**
 * 生成假的 L4D2 数据，用于后端联调 / 演示 / 性能采集，不碰真实游戏文件。
 *
 *   node scripts/fake-game.mjs [输出目录] [--mods=N] [--avg-size=300k] [--with-cover=0.8] [--valid=0.95] [--library]
 *
 * 两种输出形态：
 *
 *   游戏安装目录（默认）
 *     <out>/left4dead2/addons/*.vpk
 *     <out>/left4dead2/addonlist.txt
 *
 *   自建库（--library）
 *     <out>/<id>/<id>.vpk          —— 一个 MOD 一个文件夹，跟真实自建库一致
 *
 * 不加 `--mods` 时生成 6 个手工样例（标题 / 作者 / 标签都是像样的中文）；
 * 加了就生成 N 个合成样本，体积由 `--avg-size` 控制，用于性能阶梯测试。
 *
 * 生成的 vpk 是格式合法的 v1 归档（单文件，条目数据在目录树之后），
 * 里面带 scripts/addoninfo.txt，按比例带 addonimage.png 封面。
 */
import { deflateSync } from "node:zlib";
import { mkdirSync, writeFileSync, rmSync } from "node:fs";
import { join, resolve } from "node:path";
import { tmpdir } from "node:os";

/* ---------------- 参数 ---------------- */

const argv = process.argv.slice(2);
const flagOf = (name) => argv.find((a) => a === `--${name}` || a.startsWith(`--${name}=`));
const valueOf = (name) => {
  const hit = flagOf(name);
  if (!hit || !hit.includes("=")) return undefined;
  return hit.slice(hit.indexOf("=") + 1);
};

/** `300k` / `1.5m` / `1048576` → 字节 */
function parseSize(text) {
  const m = /^(\d+(?:\.\d+)?)\s*([kmg]?)b?$/i.exec(text.trim());
  if (!m) throw new Error(`看不懂的体积：${text}（写 300k / 1m 这种）`);
  const n = Number(m[1]);
  const unit = m[2].toLowerCase();
  const mul = unit === "g" ? 1 << 30 : unit === "m" ? 1 << 20 : unit === "k" ? 1 << 10 : 1;
  return Math.round(n * mul);
}

const outRoot = resolve(argv.find((a) => !a.startsWith("--")) ?? join(tmpdir(), "l4d2-fake-game"));
/** 自建库形态：`<out>/<id>/<id>.vpk`，不写 left4dead2/ 也不写 addonlist */
const libraryMode = Boolean(flagOf("library"));
const modCount = valueOf("mods") ? Number(valueOf("mods")) : 0;
const avgSize = valueOf("avg-size") ? parseSize(valueOf("avg-size")) : 0;
const coverRatio = valueOf("with-cover") ? Number(valueOf("with-cover")) : 1;
const validRatio = valueOf("valid") ? Number(valueOf("valid")) : 1;

if (modCount < 0 || Number.isNaN(modCount)) throw new Error("--mods 要是非负整数");
if (coverRatio < 0 || coverRatio > 1) throw new Error("--with-cover 要在 0..1 之间");
if (validRatio <= 0 || validRatio > 1) throw new Error("--valid 要在 (0,1] 之间");

const addonsDir = join(outRoot, "left4dead2", "addons");

/* ---------------- PNG 编码（纯 Node） ---------------- */

const CRC_TABLE = new Uint32Array(256);
for (let n = 0; n < 256; n += 1) {
  let c = n;
  for (let k = 0; k < 8; k += 1) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
  CRC_TABLE[n] = c >>> 0;
}

function crc32(buf) {
  let c = 0xffffffff;
  for (let i = 0; i < buf.length; i += 1) c = CRC_TABLE[(c ^ buf[i]) & 0xff] ^ (c >>> 8);
  return (c ^ 0xffffffff) >>> 0;
}

function chunk(type, data) {
  const len = Buffer.alloc(4);
  len.writeUInt32BE(data.length, 0);
  const body = Buffer.concat([Buffer.from(type, "ascii"), data]);
  const crc = Buffer.alloc(4);
  crc.writeUInt32BE(crc32(body), 0);
  return Buffer.concat([len, body, crc]);
}

/** 生成一张 256x144 的斜向渐变海报，带暗角，模拟 addon 封面 */
function poster(rgbA, rgbB) {
  const w = 256;
  const h = 144;
  const px = Buffer.alloc(w * h * 4);
  for (let y = 0; y < h; y += 1) {
    for (let x = 0; x < w; x += 1) {
      const t = (x / w) * 0.6 + (y / h) * 0.4;
      const dx = (x / w - 0.5) * 2;
      const dy = (y / h - 0.5) * 2;
      const vignette = Math.max(0, 1 - (dx * dx + dy * dy) * 0.75);
      const i = (y * w + x) * 4;
      for (let c = 0; c < 3; c += 1) {
        const base = rgbA[c] + (rgbB[c] - rgbA[c]) * t;
        // 加一点斜条纹，避免看起来太平
        const stripe = ((x + y) % 24 < 2 ? 14 : 0) * vignette;
        px[i + c] = Math.max(0, Math.min(255, Math.round(base * vignette + stripe)));
      }
      px[i + 3] = 255;
    }
  }

  const stride = w * 4;
  const raw = Buffer.alloc(h * (stride + 1));
  for (let y = 0; y < h; y += 1) {
    raw[y * (stride + 1)] = 0;
    px.copy(raw, y * (stride + 1) + 1, y * stride, (y + 1) * stride);
  }

  const ihdr = Buffer.alloc(13);
  ihdr.writeUInt32BE(w, 0);
  ihdr.writeUInt32BE(h, 4);
  ihdr[8] = 8;
  ihdr[9] = 6;
  return Buffer.concat([
    Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]),
    chunk("IHDR", ihdr),
    chunk("IDAT", deflateSync(raw, { level: 9 })),
    chunk("IEND", Buffer.alloc(0)),
  ]);
}

/* ---------------- VPK 编码 ---------------- */

const VPK_SIGNATURE = 0x55aa1234;
const DIR_INDEX = 0x7fff;

/**
 * files: [{ path: "scripts/addoninfo.txt", data: Buffer }]
 * 目录树按 Valve 的三层结构写：扩展名 → 目录 → 文件名，每层以空串结束；
 * 根目录用单个空格表示（空串是终止符）。
 */
function buildVpk(files) {
  const exts = new Map(); // ext -> Map(dir -> [{ name, data }])
  for (const { path, data } of files) {
    const slash = path.lastIndexOf("/");
    const dir = slash === -1 ? "" : path.slice(0, slash);
    const base = slash === -1 ? path : path.slice(slash + 1);
    const dot = base.lastIndexOf(".");
    const name = dot === -1 ? base : base.slice(0, dot);
    const ext = dot === -1 ? " " : base.slice(dot + 1);
    if (!exts.has(ext)) exts.set(ext, new Map());
    const dirs = exts.get(ext);
    if (!dirs.has(dir)) dirs.set(dir, []);
    dirs.get(dir).push({ name, data });
  }

  const treeParts = [];
  const dataParts = [];
  let offset = 0;

  for (const [ext, dirs] of exts) {
    treeParts.push(Buffer.from(`${ext}\0`, "utf8"));
    for (const [dir, names] of dirs) {
      treeParts.push(Buffer.from(`${dir === "" ? " " : dir}\0`, "utf8"));
      for (const item of names) {
        const head = Buffer.alloc(18);
        head.writeUInt32LE(0, 0); // crc
        head.writeUInt16LE(0, 4); // preload 字节数
        head.writeUInt16LE(DIR_INDEX, 6); // archive index
        head.writeUInt32LE(offset, 8); // offset
        head.writeUInt32LE(item.data.length, 12); // length
        head.writeUInt16LE(0xffff, 16); // terminator
        treeParts.push(Buffer.from(`${item.name}\0`, "utf8"), head);
        dataParts.push(item.data);
        offset += item.data.length;
      }
      treeParts.push(Buffer.alloc(1)); // 文件名列表结束
    }
    treeParts.push(Buffer.alloc(1)); // 目录列表结束
  }
  treeParts.push(Buffer.alloc(1)); // 扩展名列表结束

  const tree = Buffer.concat(treeParts);
  const header = Buffer.alloc(12);
  header.writeUInt32LE(VPK_SIGNATURE, 0);
  header.writeUInt32LE(1, 4);
  header.writeUInt32LE(tree.length, 8);

  return Buffer.concat([header, tree, ...dataParts]);
}

/* ---------------- 假 mod 数据 ---------------- */

const STATIC_MODS = [
  {
    file: "hf_bill_military.vpk",
    title: "Bill - 军人重制",
    author: "Soldier76",
    version: "1.4.0",
    tags: ["角色", "替换模型", "高清"],
    desc: "把 Bill 换成现代特种部队造型，包含 4 套迷彩变体、重新制作的法线贴图，以及两套武器挂载动作。已在合作模式与对抗模式下测试 20 小时无崩溃。",
    color: [[122, 28, 28], [28, 12, 12]],
    enabled: true,
    workshop: false,
  },
  {
    file: "hf_zoey_retex.vpk",
    title: "Zoey 高清单色重绘",
    author: "akemi",
    version: "2.0",
    tags: ["角色", "重绘"],
    desc: "重绘 Zoey 的服装与面部细节，4K 贴图，附带可选的红黑配色版本。",
    color: [[132, 40, 68], [30, 14, 24]],
    enabled: true,
    workshop: false,
  },
  {
    file: "weapon_ak47_reload.vpk",
    title: "AK47 换弹动作重制",
    author: "V社养老院",
    version: "1.1.3",
    tags: ["武器", "动作", "音效"],
    desc: "替换 AK47 的换弹动画与音效，节奏更贴近真实枪械，修复了原版换弹时枪身穿插手臂的问题。",
    color: [[52, 52, 44], [16, 16, 14]],
    enabled: true,
    workshop: false,
  },
  {
    file: "campaign_dead_air.vpk",
    title: "死亡机场 Dead Air 重制",
    author: "MapCrew",
    version: "3.2",
    tags: ["地图", "战役", "5 关"],
    desc: "经典地图 Dead Air 的高清重制，重做光照与材质，新增两条可选路径，支持对抗模式。",
    color: [[36, 52, 74], [12, 16, 24]],
    enabled: false,
    workshop: false,
  },
  {
    file: "ui_hud_minimal.vpk",
    title: "极简 HUD",
    author: "n0ne",
    version: "0.9.2",
    tags: ["界面", "HUD"],
    desc: "精简默认 HUD，只保留血量、弹药与队友状态，去掉了所有装饰性元素，适合追求画面干净的玩家。",
    color: [[40, 46, 48], [14, 16, 18]],
    enabled: true,
    workshop: false,
  },
  {
    file: "ui_hud_minimal_alt.cfg",
    isCfg: true,
    title: "极简 HUD 备用配置",
    author: "n0ne",
    version: "0.9.2",
    tags: ["界面"],
    desc: "极简 HUD 的备用 cfg（不会被当作 vpk 解析）。",
    enabled: false,
    workshop: false,
  },
  {
    file: "3812573461.vpk",
    title: "Steam 创意工坊 - 血月天空盒",
    author: "workshop",
    version: "",
    tags: ["环境", "天空盒"],
    desc: "替换全套天空盒为血月色调，含 4 张不同天气变体，白天与夜晚各一套。",
    color: [[92, 24, 40], [22, 10, 14]],
    enabled: false,
    workshop: true,
  },
];

/* ---------------- 合成样本（--mods） ---------------- */

/** 可复现的填充数据：真的占那么多字节，且不是全 0（全 0 会让某些工具走特殊路径） */
function filler(bytes) {
  const buf = Buffer.alloc(bytes);
  let x = 0x9e3779b9;
  for (let i = 0; i + 4 <= bytes; i += 4) {
    x ^= x << 13;
    x ^= x >>> 17;
    x ^= x << 5;
    buf.writeUInt32LE(x >>> 0, i);
  }
  return buf;
}

const TAG_POOL = [
  ["角色", "替换模型"],
  ["武器", "动作"],
  ["地图", "战役", "5 关"],
  ["界面", "HUD"],
  ["环境", "天空盒"],
  ["音效", "重制"],
];

/**
 * 合成 N 个样本 MOD。
 *
 * - 每 10 个里最后 1 个用工坊 ID 作文件名，覆盖 `workshop/<id>.vpk` 那条分支；
 * - `--with-cover` / `--valid` 用 `i % 100` 的均匀分布控制比例，结果完全可复现
 *   （用 Math.random 的话两次跑出来的库不一样，性能数据就没法比了）。
 */
function synthMods(n) {
  const coverCut = Math.round(coverRatio * 100);
  const brokenCut = Math.round((1 - validRatio) * 100);
  const out = [];
  for (let i = 0; i < n; i += 1) {
    const workshop = i % 10 === 9;
    const id = workshop ? String(3900000000 + i) : `perf_${String(i).padStart(4, "0")}`;
    const hasCover = i % 100 < coverCut;
    out.push({
      file: `${id}.vpk`,
      title: `性能样本 #${i + 1} ${TAG_POOL[i % TAG_POOL.length][0]}模组`,
      author: `author-${i % 37}`,
      version: `1.${i % 9}.${i % 5}`,
      tags: TAG_POOL[i % TAG_POOL.length],
      desc: `性能采集用样本，编号 ${i + 1}。占位材质与脚本条目，用来模拟真实 MOD 的目录结构与体积。`,
      color: hasCover ? [[60 + (i % 80), 40 + (i % 60), 50 + (i % 70)], [20, 16, 18]] : null,
      enabled: i % 4 !== 0,
      workshop,
      // 截断目录树，扫描时应进 warnings 而不是崩溃
      broken: i % 100 >= 100 - brokenCut && brokenCut > 0,
    });
  }
  return out;
}

const MODS = modCount > 0 ? synthMods(modCount) : STATIC_MODS;

function addonInfo(mod) {
  const lines = [
    '"AddonInfo"',
    "{",
    `\t"addonTitle"\t\t"${mod.title}"`,
    `\t"addonAuthor"\t\t"${mod.author}"`,
  ];
  if (mod.version) lines.push(`\t"addonVersion"\t\t"${mod.version}"`);
  if (mod.tags?.length) lines.push(`\t"addonTag"\t\t"${mod.tags.join(",")}"`);
  lines.push(`\t"addonDesc"\t\t"${mod.desc.replace(/"/g, "'")}"`);
  lines.push("}");
  return Buffer.from(`${lines.join("\n")}\n`, "utf8");
}

/* ---------------- 写盘 ---------------- */

/* ---------------- 写盘 ---------------- */

if (libraryMode) {
  // 自建库：输出目录本身就是库根，清空重来（这是测试库，删了不心疼）
  rmSync(outRoot, { recursive: true, force: true });
  mkdirSync(outRoot, { recursive: true });
} else {
  rmSync(addonsDir, { recursive: true, force: true });
  mkdirSync(join(addonsDir, "workshop"), { recursive: true });
}

const listLines = ['"AddonList"', "{"];
let totalBytes = 0;
let written = 0;

for (const mod of MODS) {
  if (mod.isCfg && libraryMode) continue;

  const stem = mod.file.replace(/\.vpk$/i, "");
  let target;
  if (libraryMode) {
    const dir = join(outRoot, stem);
    mkdirSync(dir, { recursive: true });
    target = join(dir, mod.file);
  } else {
    target = join(addonsDir, mod.workshop ? join("workshop", mod.file) : mod.file);
  }

  if (mod.isCfg) {
    writeFileSync(target, `// ${mod.title}\n`);
    continue;
  }

  const files = [{ path: "scripts/addoninfo.txt", data: addonInfo(mod) }];
  if (mod.color) {
    files.push({ path: "addonimage.png", data: poster(mod.color[0], mod.color[1]) });
  }
  if (avgSize > 0) {
    // 400 字节留给 vpk 头部 + 目录树（三个条目够了），剩下的才是填充
    const base = files.reduce((sum, f) => sum + f.data.length, 0);
    const pad = avgSize - base - 400;
    if (pad > 0) files.push({ path: "materials/perf/pad.bin", data: filler(pad) });
  }

  let data = buildVpk(files);
  // 坏包：截掉一半，目录树声明的长度就比实际长，扫描应记一条 warning
  if (mod.broken) data = data.subarray(0, Math.max(64, Math.floor(data.length * 0.55)));

  writeFileSync(target, data);
  totalBytes += data.length;
  written += 1;

  // 静态样例里故意漏掉第 5 个，用来验证「未记录默认启用」；合成样本不玩这个
  if (!libraryMode && !(modCount === 0 && mod === MODS[4])) {
    const rel = mod.workshop ? `workshop/${mod.file}` : mod.file;
    listLines.push(`\t"${rel}"\t\t"${mod.enabled ? 1 : 0}"`);
  }
}

if (!libraryMode) {
  listLines.push("}", "");
  writeFileSync(join(outRoot, "left4dead2", "addonlist.txt"), listLines.join("\r\n"), "utf8");
}

const mb = (totalBytes / (1 << 20)).toFixed(1);
console.log(
  `${libraryMode ? "自建库" : "游戏目录"}：${written} 个 MOD，共 ${mb} MB → ${outRoot}` +
    (modCount > 0 ? `（合成 ${modCount} 个，均值 ${Math.round(avgSize / 1024)} KB）` : ""),
);

if (libraryMode) {
  console.log(`\n自建库根目录：${outRoot}`);
  console.log(`  在应用里「新建库 → 选择文件夹」指向它，或直接写进 settings.json 的 libraries`);
} else {
  console.log(`\n启动应用时指定：`);
  console.log(`  PowerShell:  $env:L4D2_DIR="${outRoot}"; npm run desktop`);
}
