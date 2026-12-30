import type { ModEntry } from "./types";

/**
 * 是不是本地来源的 MOD（和工坊下载相对）。
 *
 * 后端现在靠 `is_workshop` / `workshop_id` 字段区分来源，不再往 tags 里写
 * 「本地导入」（见 import.rs 的注释）；老数据可能还留着那个标签，一并算本地。
 * 详情页还会读 meta.json 兜 workshopId 的时序漏标，列表没有那份额外 IO，
 * 这里用条目自身字段就够了。
 */
export function isLocalMod(mod: ModEntry): boolean {
  if (mod.isWorkshop || (mod.workshopId ?? "").trim()) return false;
  return true;
}

export function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return "0 B";
  const units = ["B", "KB", "MB", "GB", "TB"];
  const exp = Math.min(Math.floor(Math.log(bytes) / Math.log(1024)), units.length - 1);
  const value = bytes / 1024 ** exp;
  return `${value >= 100 || exp === 0 ? Math.round(value) : value.toFixed(1)} ${units[exp]}`;
}

/**
 * VPK 目录树里的 CRC32：8 位大写十六进制。
 *
 * 0 是「打包时没填」，不是真的校验值，统一显示成 `—`，
 * 免得有人拿 00000000 去对 CRC。
 */
export function formatCrc(crc: number | null | undefined): string {
  if (!crc) return "—";
  return (crc >>> 0).toString(16).toUpperCase().padStart(8, "0");
}

export function formatDate(ms: number | null | undefined): string {
  if (!ms) return "—";
  const d = new Date(ms);
  const pad = (n: number) => String(n).padStart(2, "0");
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())} ${pad(d.getHours())}:${pad(d.getMinutes())}`;
}

export function formatRelative(ms: number | null | undefined): string {
  if (!ms) return "从未";
  const diff = Date.now() - ms;
  if (diff < 60_000) return "刚刚";
  if (diff < 3_600_000) return `${Math.floor(diff / 60_000)} 分钟前`;
  if (diff < 86_400_000) return `${Math.floor(diff / 3_600_000)} 小时前`;
  if (diff < 30 * 86_400_000) return `${Math.floor(diff / 86_400_000)} 天前`;
  return formatDate(ms).slice(0, 10);
}

/** 用标题算一个稳定的色相，给没有封面的 mod 生成占位渐变 */
export function hueOf(text: string): number {
  let hash = 0;
  for (let i = 0; i < text.length; i += 1) {
    hash = (hash * 31 + text.charCodeAt(i)) % 360;
  }
  return hash;
}

/**
 * 工坊封面按框缩放。
 *
 * 工坊接口给的 preview_url 是原图（1024²、甚至几 MB 的动图），而列表里的封面
 * 只有几十像素。Steam 图床认 `imw/imh + ima=fit&impolicy=Letterbox`：**不带**
 * `letterbox=true` 时是「等比缩进框里」，输出尺寸自己跟着原图比例走，不补黑边。
 * 非 Steam 图床的地址（本地缓存等）原样返回。
 */
export function scaledThumb(url: string | null | undefined, px: number): string {
  if (!url) return "";
  if (!/steamusercontent\.com\/ugc\//.test(url)) return url;
  const sep = url.includes("?") ? "&" : "?";
  return `${url}${sep}imw=${px}&imh=${px}&ima=fit&impolicy=Letterbox`;
}

/**
 * `ImageData` 的构造函数在现行 lib.dom 里要求「背后是 ArrayBuffer 的视图」，
 * SharedArrayBuffer 背书的不收；而帧数据一路传下来都标成
 * `Uint8ClampedArray<ArrayBufferLike>`。这些帧在运行时都是普通 ArrayBuffer 背书的
 * （来自 WASM / 解包路径），所以直接断言，不做拷贝。
 *
 * 升级到 TS 5.9 + @types/node 26 之后，这类「看着一样、可见类型不同」的位置
 * 会集体报 TS2769，收成一个函数省得每个调用点写一遍断言。
 */
export function imageDataOf(data: Uint8ClampedArray, w: number, h: number): ImageData {
  return new ImageData(data as Uint8ClampedArray<ArrayBuffer>, w, h);
}

export function basename(path: string): string {
  const parts = path.split(/[\\/]/);
  return parts[parts.length - 1] || path;
}

/**
 * VPK 的「同一个 MOD」基名：剥掉自己加的 `_v1` 旧版后缀。
 *
 * 和后端 `addons::version_base` 保持同一套规则（大小写不敏感、循环剥），
 * 否则详情页会把同一份 MOD 的新旧版算成两个不同的东西。
 */
export function vpkVersionBase(fileName: string): string {
  const name = basename(fileName);
  const dot = name.lastIndexOf(".");
  const stem = dot > 0 ? name.slice(0, dot) : name;
  let base = stem.toLowerCase();
  for (;;) {
    const pos = base.lastIndexOf("_v");
    if (pos < 0) break;
    const tail = base.slice(pos + 2);
    if (!tail || !/^\d+$/.test(tail)) break;
    base = base.slice(0, pos);
  }
  return base;
}

/** 旧版序号：`123_v2.vpk` → 2；当前版本（没有后缀）→ null */
export function vpkVersionNo(fileName: string): number | null {
  const name = basename(fileName);
  const dot = name.lastIndexOf(".");
  const stem = (dot > 0 ? name.slice(0, dot) : name).toLowerCase();
  const match = /_v(\d+)$/.exec(stem);
  return match ? Number(match[1]) : null;
}

/**
 * 复制文本到剪贴板，返回是否成功。
 *
 * WebView2 里 `navigator.clipboard` 只在窗口有焦点时才 settle：没焦点时这个 Promise
 * 既不 resolve 也不 reject，直接 await 会永远卡住（用户看不到任何反馈）。所以这里
 * 加 600ms 竞速，超时后走 execCommand 兜底。
 */
export async function copyText(text: string): Promise<boolean> {
  const viaApi = (async () => {
    if (!navigator.clipboard?.writeText) return false;
    await navigator.clipboard.writeText(text);
    return true;
  })().catch(() => false);

  const timeout = new Promise<"timeout">((resolve) => setTimeout(() => resolve("timeout"), 600));
  const first = await Promise.race([viaApi, timeout]);
  if (first === true) return true;

  // 兜底：临时 textarea + execCommand（老 API，不受焦点策略限制）
  try {
    const ta = document.createElement("textarea");
    ta.value = text;
    ta.setAttribute("readonly", "");
    ta.style.cssText = "position:fixed;top:-1000px;left:-1000px;opacity:0";
    document.body.appendChild(ta);
    ta.select();
    ta.setSelectionRange(0, text.length);
    const ok = document.execCommand("copy");
    ta.remove();
    return ok;
  } catch {
    return false;
  }
}

/** 秒数 → 时长的短写法：45 → "45s"，95 → "1m35s"，3800 → "1h03m" */
export function formatDuration(seconds: number): string {
  const total = Math.max(0, Math.round(seconds || 0));
  if (total < 60) return `${total}s`;
  const minutes = Math.floor(total / 60);
  if (minutes < 60) return `${minutes}m${String(total % 60).padStart(2, "0")}s`;
  return `${Math.floor(minutes / 60)}h${String(minutes % 60).padStart(2, "0")}m`;
}

/**
 * 从创意工坊链接里抠出物品 / 合集 id。
 *
 * 简介里的超链接经常写成三种样子：
 * `https://steamcommunity.com/sharedfiles/filedetails/?id=123`、
 * `https://steamcommunity.com/workshop/filedetails/?id=123`、
 * `steam://url/CommunityFilePage/123`。
 * 只有工坊页面才返回 id，别的链接（YouTube、图片、作者主页）一律 null——
 * 调用方据此决定「应用内解析」还是「交给浏览器」。
 */
export function workshopIdFromUrl(url: string): string | null {
  const trimmed = (url ?? "").trim();
  if (!trimmed) return null;
  const isWorkshop =
    trimmed.includes("steamcommunity.com/sharedfiles/filedetails") ||
    trimmed.includes("steamcommunity.com/workshop/filedetails") ||
    trimmed.includes("steam://url/CommunityFilePage/");
  if (!isWorkshop) return null;
  const byQuery = trimmed.match(/[?&]id=(\d+)/);
  if (byQuery) return byQuery[1];
  const byDeepLink = trimmed.match(/CommunityFilePage\/(\d+)/);
  return byDeepLink ? byDeepLink[1] : null;
}

/**
 * 当前界面缩放。外观设置里的界面字号是 `html { zoom }`（滑块范围 80%~150%）。
 *
 * 关键点：`clientX/clientY` 与 `getBoundingClientRect()` 是**视觉**坐标，而
 * `position: fixed` 的 `left/top`、`offsetWidth`、`clientWidth` 是**布局**坐标，
 * 后者会被 zoom 再乘一次。直接把前者写进后者，缩放越大偏得越远（125% 时右下
 * 各偏 1/4 屏）。凡是跟着鼠标或元素定位的浮层，都先除一遍再写。
 */
export function uiZoom(): number {
  const z = Number.parseFloat(getComputedStyle(document.documentElement).zoom);
  return Number.isFinite(z) && z > 0 ? z : 1;
}

/** KeyValues 的一层：值要么是字符串，要么又是一层（addoninfo 的 `"AddonInfo" { … }`）。 */
export type KvNode = { [key: string]: string | KvNode };

/**
 * 解析 Source 的 KeyValues 文本（`addoninfo.txt` 就是这个格式）。
 *
 * 只为「读给人看」服务，所以不做严格校验：重复键后者覆盖前者，裸值（`550`、`1`）
 * 也保持字符串——转成数字再显示，跟原文就对不上了。注释只认 `//`（到行尾），
 * KeyValues 没有块注释。
 */
export function parseKeyValues(src: string): KvNode | null {
  const tokens: string[] = [];
  let i = 0;
  while (i < src.length) {
    const ch = src[i];
    if (ch === " " || ch === "\t" || ch === "\r" || ch === "\n") {
      i += 1;
      continue;
    }
    if (ch === "/" && src[i + 1] === "/") {
      while (i < src.length && src[i] !== "\n") i += 1;
      continue;
    }
    if (ch === "{" || ch === "}") {
      tokens.push(ch);
      i += 1;
      continue;
    }
    if (ch === '"') {
      let j = i + 1;
      let text = "";
      while (j < src.length && src[j] !== '"') {
        // `\"` / `\\` 是转义，别的反斜杠原样留着（Windows 路径里一堆）
        if (src[j] === "\\" && (src[j + 1] === '"' || src[j + 1] === "\\")) {
          text += src[j + 1];
          j += 2;
          continue;
        }
        text += src[j];
        j += 1;
      }
      tokens.push(text);
      i = j + 1;
      continue;
    }
    let j = i;
    while (j < src.length && !/[\s{}"]/.test(src[j])) j += 1;
    tokens.push(src.slice(i, j));
    i = j;
  }
  if (!tokens.length) return null;

  let p = 0;
  const block = (): KvNode => {
    const node: KvNode = {};
    while (p < tokens.length) {
      const key = tokens[p];
      p += 1;
      if (key === "}") return node;
      if (key === "{") continue;
      const next = tokens[p];
      if (next === "{") {
        p += 1;
        node[key] = block();
        continue;
      }
      // 没有值的裸键（块尾多写一行之类）不算一条
      if (next === undefined || next === "}") continue;
      p += 1;
      node[key] = next;
    }
    return node;
  };
  const root = block();
  return Object.keys(root).length ? root : null;
}

/**
 * Windows 盘符一律大写（`c:\...` → `C:\...`）。
 *
 * Steam 注册表和 libraryfolders.vdf 里经常写小写盘符，直接显示会跟
 * `%USERPROFILE%` 展开后那种大写路径混在一起；只改首字母，其余原样保留。
 */
export function upperDrive(path: string): string {
  return path.replace(/^([a-z]):/, (_, drive: string) => `${drive.toUpperCase()}:`);
}

/**
 * 把 KeyValues 摊平成表格行。
 *
 * addoninfo 惯常只有一层壳（`"AddonInfo" { … }`），壳名不带信息，剥掉；
 * 真出现嵌套时把父键拼进标签（`a / b`），不然两层的同名键会看着一模一样。
 */
export function flattenKeyValues(node: KvNode): Array<{ label: string; value: string }> {
  const keys = Object.keys(node);
  if (keys.length === 1) {
    const only = node[keys[0]];
    if (typeof only !== "string") return flattenKeyValues(only);
  }
  const rows: Array<{ label: string; value: string }> = [];
  const walk = (obj: KvNode, prefix: string) => {
    for (const [key, val] of Object.entries(obj)) {
      const label = prefix ? `${prefix} / ${key}` : key;
      if (typeof val === "string") rows.push({ label, value: val });
      else walk(val, label);
    }
  };
  walk(node, "");
  return rows;
}

/** 压缩包格式对应的显示名 */
export function archiveLabel(ext?: string | null): string {
  return (ext ?? "压缩包").toUpperCase();
}

/** 压缩包条目的安全提示：仅存档展示、不支持推送，且不要运行里面的可执行文件 */
export function archiveWarning(ext?: string | null): string {
  return `这是 ${archiveLabel(ext)} 压缩包，仅作为下载存档展示，不支持推送到游戏。解压后请先检查内容，不要随意运行压缩包中的可执行文件。`;
}
