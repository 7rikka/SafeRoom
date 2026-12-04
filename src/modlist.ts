import type { ListItem, ModList } from "./types";

/**
 * 清单分享码。
 *
 * 只有一种格式：**SR1: 紧凑结构 + deflate 压缩 + base64url**。
 *
 * ```
 * SR1:<base64url(deflate-raw({"n":"清单名","g":["合集名"],"m":[[工坊id,"标题",0]]}))>
 * ```
 *
 * 为什么不是明文 JSON：一个 30 段的合集，明文里每条都要重复
 * `"name":"…","id":"…","group":"g1795711312310"` 这些字段名和 14 位合集 id，
 * 一串下来几千字符，二维码根本装不下。现在字段名只出现一次（`n` / `g` / `m`），
 * 合集用下标引用，工坊 id 写成数字，再 deflate 一道，通常能短到原来的 1/3~1/2。
 *
 * 里面只有清单名称、每个 MOD 的标题 / 工坊 id，**不含文件本体**。
 * 没有顺序字段：`m` 数组的次序就是加载顺序，第几个就是第几。
 * **本地导入的 MOD（没有工坊 id）不进分享码**——对方那端根本没有这个文件可找，
 * 写进去只会变成一个指向空处的条目。
 *
 * 合集名单独放 `g` 表，成员行第三个元素是下标，不把合集名摊在每条成员上。
 */
const PREFIX = "SR1:";
/** 二维码 v40 字节模式约 2.9KB；超过这个量级说明清单已经大到该拆了 */
const MAX_CODE_LENGTH = 12000;
/**
 * 单份清单的条目上限，和后端 `lists::MAX_MODS_PER_LIST` 保持一致。
 *
 * 这里先挡一次是为了给出「对方该拆清单」的说法；真正落盘时后端还会再校验。
 * 条数上限同时也是解压体积的保险：码本身限制在 12000 字符内，最多也就解出
 * 几 MB JSON，不会被一个压缩炸弹拖死。
 */
export const MAX_MODS_PER_LIST = 200;

function b64urlToBytes(code: string): Uint8Array {
  const normalized = code.replace(/-/g, "+").replace(/_/g, "/");
  const pad = normalized.length % 4 ? "=".repeat(4 - (normalized.length % 4)) : "";
  const binary = atob(normalized + pad);
  const bytes = new Uint8Array(binary.length);
  for (let i = 0; i < binary.length; i += 1) bytes[i] = binary.charCodeAt(i);
  return bytes;
}

/** 反向：字节 → base64url，去掉 `=` 填充（分享码里填充位纯属浪费） */
function bytesToB64url(bytes: Uint8Array): string {
  let binary = "";
  // 分块拼：一次 spread 几万字节会爆栈
  const chunk = 0x8000;
  for (let i = 0; i < bytes.length; i += chunk) {
    binary += String.fromCharCode(...bytes.subarray(i, i + chunk));
  }
  return btoa(binary).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
}

function compressionStreamCtor(): (new (format: string) => TransformStream<Uint8Array, Uint8Array>) | null {
  const ctor = (globalThis as { CompressionStream?: unknown }).CompressionStream;
  return typeof ctor === "function"
    ? (ctor as new (format: string) => TransformStream<Uint8Array, Uint8Array>)
    : null;
}

function decompressionStreamCtor(): (new (format: string) => TransformStream<Uint8Array, Uint8Array>) | null {
  const ctor = (globalThis as { DecompressionStream?: unknown }).DecompressionStream;
  return typeof ctor === "function"
    ? (ctor as new (format: string) => TransformStream<Uint8Array, Uint8Array>)
    : null;
}

async function pipeThroughBytes(
  bytes: Uint8Array,
  stream: TransformStream<Uint8Array, Uint8Array>,
): Promise<Uint8Array> {
  // Blob 的签名要求「ArrayBuffer 背书」的视图，这里解压出来的字节是从
  // CompressionStream 拿的普通 Uint8Array，断言即可，不复制。
  const piped = new Blob([bytes as Uint8Array<ArrayBuffer>]).stream().pipeThrough(stream);
  return new Uint8Array(await new Response(piped).arrayBuffer());
}

async function deflateRaw(bytes: Uint8Array): Promise<Uint8Array> {
  const Ctor = compressionStreamCtor();
  if (!Ctor) throw new Error("当前环境不支持生成分享码，请把 SafeRoom 升级到最新版本");
  return pipeThroughBytes(bytes, new Ctor("deflate-raw"));
}

async function inflateRaw(bytes: Uint8Array): Promise<Uint8Array> {
  const Ctor = decompressionStreamCtor();
  if (!Ctor) throw new Error("当前环境不支持解压分享码，请把 SafeRoom 升级到最新版本");
  return pipeThroughBytes(bytes, new Ctor("deflate-raw"));
}

/**
 * 工坊包的文件名是固定套路：库里存成 `<工坊 id>/<工坊 id>.vpk`。
 *
 * 所以有 id 就能还原出文件名，不必把路径也塞进分享码。
 */
function fileFromWorkshop(id: string): string {
  return `${id}/${id}.vpk`;
}

/** 清单 → 分享码：`SR1:` + base64url(deflate-raw(紧凑 JSON)) */
export async function encodeShare(list: Pick<ModList, "name" | "mods">): Promise<string> {
  // 紧凑行：[工坊 id, 标题, 合集下标?]；合集下标省掉 14 位 id 的重复
  const rows: (string | number)[][] = [];
  const groups: string[] = [];
  const groupIndex = new Map<string, number>();
  for (const item of list.mods) {
    // 本地导入的 MOD 没有工坊 id：对方没有这个文件、也没地方去下，
    // 塞进分享码只会变成一个指向空处的条目。直接跳过。
    if (!item.workshopId) continue;
    const row: (string | number)[] = [
      // 工坊 id 全是数字，写成 number 能省掉一对引号
      /^\d{1,15}$/.test(item.workshopId) ? Number(item.workshopId) : item.workshopId,
      item.title ?? "",
    ];
    // 合集成员在清单里是连续一段，带上同一个 groupId；名字只记一次。
    const gid = item.groupId?.trim();
    if (gid) {
      let idx = groupIndex.get(gid);
      if (idx === undefined) {
        idx = groups.length;
        groupIndex.set(gid, idx);
        groups.push(item.groupName?.trim() || "合集");
      }
      row.push(idx);
    }
    rows.push(row);
  }
  if (!rows.length) {
    throw new Error("清单里的 MOD 全是本地导入的（没有工坊 id），分享不出去");
  }

  const payload: { n: string; g?: string[]; m: (string | number)[][] } = groups.length
    ? { n: list.name, g: groups, m: rows }
    : { n: list.name, m: rows };
  const packed = await deflateRaw(new TextEncoder().encode(JSON.stringify(payload)));
  const code = PREFIX + bytesToB64url(packed);
  if (code.length > MAX_CODE_LENGTH) {
    throw new Error(
      `清单太大（${list.mods.length} 个 MOD），分享码 ${code.length} 字符。可以先拆成两个清单再分享。`,
    );
  }
  return code;
}

function tryParseJson(text: string): unknown | null {
  try {
    return JSON.parse(text) as unknown;
  } catch {
    return null;
  }
}

/**
 * 紧凑 payload → ListItem：`{n, g?, m:[[id, 标题, 合集下标?]]}`。
 *
 * 合集名从 `g` 表按下标取；下标只是本次分享里的序号，落库时换成
 * `g0` / `g1` 这种稳定的 id，同一个合集的多条成员仍然归到一组。
 */
function readPayload(parsed: unknown): { name: string; mods: ListItem[] } {
  if (!parsed || typeof parsed !== "object") throw new Error("分享码里的内容不是清单");
  const obj = parsed as { n?: unknown; g?: unknown; m?: unknown };
  if (!Array.isArray(obj.m)) throw new Error("分享码里的内容不是清单");

  const names: string[] = [];
  if (Array.isArray(obj.g)) {
    for (const raw of obj.g) {
      names.push(typeof raw === "string" && raw.trim() ? raw.trim() : "合集");
    }
  }

  const mods: ListItem[] = [];
  for (const raw of obj.m) {
    if (!Array.isArray(raw)) continue;
    const id =
      typeof raw[0] === "number" && Number.isFinite(raw[0]) && raw[0] > 0
        ? String(Math.trunc(raw[0]))
        : typeof raw[0] === "string" && raw[0].trim()
          ? raw[0].trim()
          : "";
    if (!id) continue;
    const gi =
      typeof raw[2] === "number" && Number.isInteger(raw[2]) && raw[2] >= 0 ? raw[2] : null;
    mods.push({
      file: fileFromWorkshop(id),
      title: typeof raw[1] === "string" && raw[1] ? raw[1] : null,
      workshopId: id,
      groupId: gi === null ? null : `g${gi}`,
      groupName: gi === null ? null : (names[gi] ?? "合集"),
    });
  }

  if (!mods.length) throw new Error("分享码里没有 MOD 条目");
  if (mods.length > MAX_MODS_PER_LIST) {
    throw new Error(
      `这份清单有 ${mods.length} 个 MOD，超过单份清单上限 ${MAX_MODS_PER_LIST} 个；请让对方拆成两份再分享`,
    );
  }
  const name = typeof obj.n === "string" && obj.n.trim() ? obj.n.trim() : "";
  return { name: name || "朋友分享的清单", mods };
}

/** 分享码 → 清单内容；格式不对就抛出能直接展示的中文错误 */
export async function decodeShare(raw: string): Promise<{ name: string; mods: ListItem[] }> {
  const text = raw.trim();
  if (!text) throw new Error("分享码是空的");
  if (!text.startsWith(PREFIX)) {
    throw new Error("这串内容不是安全屋的清单分享码（应以 SR1: 开头）");
  }
  // 先按长度挡一道：既拦住「粘错了一大段东西」，也避免拿超大 base64 去解压
  if (text.length > MAX_CODE_LENGTH) {
    throw new Error(
      `分享码有 ${text.length} 字符，长度不对（单份清单的码不会超过 ${MAX_CODE_LENGTH}）；请让对方重新分享`,
    );
  }

  const body = text.slice(PREFIX.length).replace(/\s+/g, "");
  // 老版本发出去的明文 JSON 也是 SR1: 开头，这里直接说清楚，别让人对着
  // 「解不开」猜半天。
  if (body.startsWith("{") || body.startsWith("%7B")) {
    throw new Error("这是旧版明文分享码，已经不支持了；请让对方用新版本重新分享一次");
  }

  let json: string;
  try {
    json = new TextDecoder().decode(await inflateRaw(b64urlToBytes(body)));
  } catch (err) {
    // WebView 抛的 DOMException 有时 message 是空的，别拼出一对空括号
    const detail = (err as Error).message?.trim();
    throw new Error(
      detail
        ? `分享码解不开，可能复制时少了几个字符（${detail}）`
        : "分享码解不开，可能复制时少了几个字符",
    );
  }
  const parsed = tryParseJson(json);
  if (parsed === null) throw new Error("分享码已损坏，可能复制时少了几个字符");
  return readPayload(parsed);
}
