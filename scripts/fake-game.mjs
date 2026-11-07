/**
 * 生成一个假的 L4D2 安装目录，用于后端联调 / 演示，不碰真实游戏文件。
 *
 *   node scripts/fake-game.mjs [输出目录]
 *
 * 输出结构：
 *   <out>/left4dead2/addons/*.vpk
 *   <out>/left4dead2/addonlist.txt
 *
 * 生成的 vpk 是格式合法的 v1 归档（单文件，条目数据在目录树之后），
 * 里面带 scripts/addoninfo.txt，部分带 addonimage.png 封面。
 */
import { deflateSync } from "node:zlib";
import { mkdirSync, writeFileSync, rmSync } from "node:fs";
import { join, resolve } from "node:path";
import { tmpdir } from "node:os";

const outRoot = resolve(process.argv[2] ?? join(tmpdir(), "l4d2-fake-game"));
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

const MODS = [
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

rmSync(addonsDir, { recursive: true, force: true });
mkdirSync(join(addonsDir, "workshop"), { recursive: true });

const listLines = ['"AddonList"', "{"];

for (const mod of MODS) {
  const rel = mod.workshop ? join("workshop", mod.file) : mod.file;
  const target = join(addonsDir, rel);

  if (mod.isCfg) {
    writeFileSync(target, `// ${mod.title}\n`);
  } else {
    const files = [{ path: "scripts/addoninfo.txt", data: addonInfo(mod) }];
    if (mod.color) {
      files.push({ path: "addonimage.png", data: poster(mod.color[0], mod.color[1]) });
    }
    writeFileSync(target, buildVpk(files));
    // addonlist 里故意漏掉最后一个非 workshop 的 vpk，用来验证「未记录默认启用」
    if (mod !== MODS[4]) {
      listLines.push(`\t"${rel.split("\\").join("/")}"\t\t"${mod.enabled ? 1 : 0}"`);
    }
  }
}

listLines.push("}", "");
writeFileSync(join(outRoot, "left4dead2", "addonlist.txt"), listLines.join("\r\n"), "utf8");

console.log(`假游戏目录已生成: ${outRoot}`);
console.log(`  addons: ${addonsDir}`);
console.log(`  vpk 数量: ${MODS.filter((m) => !m.isCfg).length}`);
console.log(`\n启动应用时指定：`);
console.log(`  PowerShell:  $env:L4D2_DIR="${outRoot}"; npm run desktop`);
