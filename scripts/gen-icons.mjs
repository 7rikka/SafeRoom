/**
 * 生成应用图标（无第三方依赖，纯 Node + zlib）。
 * 运行： npm run icons
 *
 * 图形：深色圆角底 + 血红准星，输出 PNG 与 ICO（ICO 内嵌 PNG，Vista+ 支持）。
 */
import { deflateSync } from "node:zlib";
import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const outDir = join(root, "src-tauri", "icons");

/* ---------------- PNG 编码 ---------------- */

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

function encodePng(size, rgba) {
  const stride = size * 4;
  const raw = Buffer.alloc(size * (stride + 1));
  for (let y = 0; y < size; y += 1) {
    raw[y * (stride + 1)] = 0; // filter: none
    rgba.copy(raw, y * (stride + 1) + 1, y * stride, (y + 1) * stride);
  }

  const ihdr = Buffer.alloc(13);
  ihdr.writeUInt32BE(size, 0);
  ihdr.writeUInt32BE(size, 4);
  ihdr[8] = 8; // bit depth
  ihdr[9] = 6; // RGBA
  ihdr[10] = 0;
  ihdr[11] = 0;
  ihdr[12] = 0;

  return Buffer.concat([
    Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]),
    chunk("IHDR", ihdr),
    chunk("IDAT", deflateSync(raw, { level: 9 })),
    chunk("IEND", Buffer.alloc(0)),
  ]);
}

/* ---------------- 画图 ---------------- */

const clamp = (v, a = 0, b = 1) => Math.min(b, Math.max(a, v));
const mix = (a, b, t) => a + (b - a) * t;

function insideRoundRect(x, y, inset, radius) {
  const min = inset;
  const max = 1 - inset;
  if (x < min || x > max || y < min || y > max) return false;
  const cx = Math.min(Math.max(x, min + radius), max - radius);
  const cy = Math.min(Math.max(y, min + radius), max - radius);
  return Math.hypot(x - cx, y - cy) <= radius || (x >= min + radius && x <= max - radius) || (y >= min + radius && y <= max - radius);
}

function redMask(x, y) {
  const d = Math.hypot(x - 0.5, y - 0.5);
  // 中心圆点
  if (d < 0.047) return 1;
  // 圆环
  if (Math.abs(d - 0.29) < 0.026) return 1;
  // 四向刻度
  const dx = Math.abs(x - 0.5);
  const dy = Math.abs(y - 0.5);
  const thick = 0.021;
  if (dx < thick && dy > 0.352 && dy < 0.452) return 1;
  if (dy < thick && dx > 0.352 && dx < 0.452) return 1;
  return 0;
}

function sampleColor(x, y) {
  if (!insideRoundRect(x, y, 0.015, 0.215)) return [0, 0, 0, 0];

  // 底色：上浅下深的炭黑
  const t = clamp(y);
  let r = mix(40, 10, t);
  let g = mix(44, 12, t);
  let b = mix(52, 16, t);

  // 左上角暗红辉光
  const glow = clamp(1 - Math.hypot(x - 0.18, y - 0.05) * 1.5) ** 2 * 0.5;
  r = mix(r, 168, glow * 0.55);
  g = mix(g, 44, glow * 0.55);
  b = mix(b, 38, glow * 0.55);

  const red = redMask(x, y);
  if (red > 0) {
    r = mix(r, 226, red);
    g = mix(g, 62, red);
    b = mix(b, 52, red);
  }

  return [r, g, b, 255];
}

function render(size) {
  const SS = 4; // 超采样
  const buf = Buffer.alloc(size * size * 4);

  for (let py = 0; py < size; py += 1) {
    for (let px = 0; px < size; px += 1) {
      let r = 0;
      let g = 0;
      let b = 0;
      let a = 0;
      for (let sy = 0; sy < SS; sy += 1) {
        for (let sx = 0; sx < SS; sx += 1) {
          const x = (px + (sx + 0.5) / SS) / size;
          const y = (py + (sy + 0.5) / SS) / size;
          const [sr, sg, sb, sa] = sampleColor(x, y);
          const alpha = sa / 255;
          // 预乘后累加，避免边缘出现黑边
          r += sr * alpha;
          g += sg * alpha;
          b += sb * alpha;
          a += alpha;
        }
      }
      const n = SS * SS;
      const alpha = a / n;
      const idx = (py * size + px) * 4;
      if (alpha <= 0) {
        buf[idx] = 0;
        buf[idx + 1] = 0;
        buf[idx + 2] = 0;
        buf[idx + 3] = 0;
      } else {
        buf[idx] = Math.round(r / a);
        buf[idx + 1] = Math.round(g / a);
        buf[idx + 2] = Math.round(b / a);
        buf[idx + 3] = Math.round(alpha * 255);
      }
    }
  }
  return buf;
}

/* ---------------- ICO 打包 ---------------- */

function buildIco(pngBuffer, size) {
  const header = Buffer.alloc(6);
  header.writeUInt16LE(0, 0); // reserved
  header.writeUInt16LE(1, 2); // type: icon
  header.writeUInt16LE(1, 4); // count

  const entry = Buffer.alloc(16);
  entry[0] = size >= 256 ? 0 : size;
  entry[1] = size >= 256 ? 0 : size;
  entry[2] = 0; // palette
  entry[3] = 0; // reserved
  entry.writeUInt16LE(1, 4); // color planes
  entry.writeUInt16LE(32, 6); // bits per pixel
  entry.writeUInt32LE(pngBuffer.length, 8);
  entry.writeUInt32LE(6 + 16, 12);

  return Buffer.concat([header, entry, pngBuffer]);
}

/* ---------------- 输出 ---------------- */

const targets = [
  { name: "32x32.png", size: 32 },
  { name: "128x128.png", size: 128 },
  { name: "128x128@2x.png", size: 256 },
  { name: "icon.png", size: 512 },
];

mkdirSync(outDir, { recursive: true });

for (const { name, size } of targets) {
  writeFileSync(join(outDir, name), encodePng(size, render(size)));
  console.log(`✓ ${name} (${size}x${size})`);
}

const icoSize = 256;
writeFileSync(join(outDir, "icon.ico"), buildIco(encodePng(icoSize, render(icoSize)), icoSize));
console.log(`✓ icon.ico (${icoSize}x${icoSize})`);
