import type { ListItem, ModList } from "./types";

/**
 * 清单分享码。
 *
 * 当前发出去的是 **SR1: 后面直接跟一段 JSON**——不压缩、不 base64，肉眼就能看懂：
 *
 * ```json
 * SR1:{"name":"mod","mods":[{"name":"MOD 名称","id":"2235066594"}]}
 * ```
 *
 * 里面只有清单名称、每个 MOD 的 `name` / `id`，**不含文件本体**。
 * 没有顺序字段：`mods` 数组的次序就是加载顺序，第几个就是第几。
 * **本地导入的 MOD（没有工坊 id）不进分享码**——对方那端根本没有这个文件可找，
 * 写进去只会变成一个指向空处的条目。
 *
 * 合集归组单独放一张 `groups` 表，成员行只记 `group` 引用：
 *
 * ```json
 * SR1:{"name":"mod","groups":[{"id":"g1","name":"Silent Hill"}],
 *      "mods":[{"name":"寂静岭 (1/4)","id":"111","group":"g1"}]}
 * ```
 *
 * 不把合集名摊在每条成员上——一个 30 段的分包地图会把名字重复 30 遍，
 * 分享码白白长一截，还容易超过二维码容量。
 * 之所以回到明文 JSON：先要能一眼看清分享码里到底装了什么，出问题好核对；
 * 压缩（SR2）留作后续再上，解码这边一直认。
 *
 * 老码两种都还能导：
 * - `SR1:<base64url(JSON)>` ：早期版本发的；
 * - `SR2:<base64url(deflate-raw(JSON))>`：上一版压过的，条目是短键名数组。
 */
const PREFIX_V1 = "SR1:";
const PREFIX_V2 = "SR2:";
/**
 * 二维码放不下就别硬塞（v40 字节模式约 2.9KB）。
 * 明文 JSON 比压缩版长得多，这里只拦「长到明显不合理」的，正常清单交给
 * 界面上那句「太长，直接复制发对方」兜底。
 */
const MAX_CODE_LENGTH = 12000;

/**
 * 分享码里的一条：只有 `name` 和 `id`（外加可选的合集引用 `group`）。
 *
 * 不带顺序字段——数组位置即顺序，写 `order` 等于把同一个信息存两遍，
 * 还给了「数组顺序和 order 打架」这种自相矛盾的可能。
 */
interface ShareModRow {
  name: string;
  id: string;
  /** 所属合集：指向 `groups[].id`；没有这个字段就是单独加进来的一条 */
  group?: string;
}

/** 分享码里的一个合集：id 只在本次分享里有意义，name 是发出去时的快照 */
interface ShareGroupRow {
  id: string;
  name: string;
}

interface SharePayload {
  name: string;
  /** 只有清单里真的有合集时才写这一节，老码没有它也能照常解 */
  groups?: ShareGroupRow[];
  mods: ShareModRow[];
}

function b64urlDecode(code: string): string {
  return new TextDecoder().decode(b64urlToBytes(code));
}

function b64urlToBytes(code: string): Uint8Array {
  const normalized = code.replace(/-/g, "+").replace(/_/g, "/");
  const pad = normalized.length % 4 ? "=".repeat(4 - (normalized.length % 4)) : "";
  const binary = atob(normalized + pad);
  const bytes = new Uint8Array(binary.length);
  for (let i = 0; i < binary.length; i += 1) bytes[i] = binary.charCodeAt(i);
  return bytes;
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
  const piped = new Blob([bytes]).stream().pipeThrough(stream);
  return new Uint8Array(await new Response(piped).arrayBuffer());
}

async function inflateRaw(bytes: Uint8Array): Promise<Uint8Array> {
  const Ctor = decompressionStreamCtor();
  if (!Ctor) throw new Error("当前环境不支持解压这版分享码，请升级到最新版本");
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

/** 清单 → 分享码：`SR1:` + 明文 JSON */
export async function encodeShare(list: Pick<ModList, "name" | "mods">): Promise<string> {
  const rows: ShareModRow[] = [];
  const groups: ShareGroupRow[] = [];
  const groupNames = new Map<string, string>();
  for (const item of list.mods) {
    // 本地导入的 MOD 没有工坊 id：对方没有这个文件、也没地方去下，
    // 塞进分享码只会变成一个指向空处的条目。直接跳过。
    if (!item.workshopId) continue;
    const row: ShareModRow = { name: item.title ?? "", id: item.workshopId };
    // 合集成员在清单里是连续一段，带上同一个 groupId；名字只记一次。
    const gid = item.groupId?.trim();
    if (gid) {
      row.group = gid;
      if (!groupNames.has(gid)) {
        const name = item.groupName?.trim() || "合集";
        groupNames.set(gid, name);
        groups.push({ id: gid, name });
      }
    }
    rows.push(row);
  }
  if (!rows.length) {
    throw new Error("清单里的 MOD 全是本地导入的（没有工坊 id），分享不出去");
  }

  const payload: SharePayload = groups.length
    ? { name: list.name, groups, mods: rows }
    : { name: list.name, mods: rows };
  const code = PREFIX_V1 + JSON.stringify(payload);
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
 * 新格式条目 → ListItem。数组位置即加载顺序，这里不看任何顺序字段
 * （老码里可能还留着 `order`，忽略即可，顺序本来就和数组一致）。
 * 文件名优先用显式 `file`；合集名从顶层 `groups` 表里查，查不到再用行内的。
 */
function rowFromObject(raw: Record<string, unknown>, groups: Map<string, string>): ListItem | null {
  const id = typeof raw.id === "string" ? raw.id.trim() : typeof raw.id === "number" ? String(raw.id) : "";
  const file = typeof raw.file === "string" && raw.file ? raw.file : id ? fileFromWorkshop(id) : "";
  if (!file) return null;

  // 新码写 `group`；也认行内直接给 `groupId` / `groupName` 的写法，省得以后再改一次
  const groupId =
    typeof raw.group === "string" && raw.group.trim()
      ? raw.group.trim()
      : typeof raw.groupId === "string" && raw.groupId.trim()
        ? raw.groupId.trim()
        : null;
  const inlineName =
    typeof raw.groupName === "string" && raw.groupName.trim() ? raw.groupName.trim() : null;

  return {
    file,
    title: typeof raw.name === "string" && raw.name ? raw.name : null,
    workshopId: id || null,
    groupId,
    groupName: groupId ? (groups.get(groupId) ?? inlineName ?? "合集") : null,
  };
}

/** 上一版（SR2 与老 SR1）的条目是数组：`[文件名, 标题, 工坊 id, 合集 id, 合集名]` */
function rowFromArray(row: unknown[]): ListItem | null {
  let file: string | null = null;
  if (typeof row[0] === "number" && Number.isFinite(row[0]) && row[0] > 0) {
    file = fileFromWorkshop(String(Math.trunc(row[0])));
  } else if (typeof row[0] === "string" && row[0]) {
    file = row[0];
  }
  if (!file) return null;

  let id: string | null = null;
  if (typeof row[2] === "number" && Number.isFinite(row[2]) && row[2] > 0) {
    id = String(Math.trunc(row[2]));
  } else if (typeof row[2] === "string" && row[2]) {
    id = row[2];
  } else if (typeof row[0] === "number" && Number.isFinite(row[0]) && row[0] > 0) {
    id = String(Math.trunc(row[0]));
  }

  return {
    file,
    title: typeof row[1] === "string" && row[1] ? row[1] : null,
    workshopId: id,
    groupId: typeof row[3] === "string" && row[3] ? row[3] : null,
    groupName: typeof row[4] === "string" && row[4] ? row[4] : null,
  };
}

/** 两种 payload 形状都收：新的 `{name, groups, mods:[对象]}`、旧的 `{n, m:[数组]}` */
function readPayload(parsed: unknown): { name: string; mods: ListItem[] } {
  if (!parsed || typeof parsed !== "object") throw new Error("分享码里的内容不是清单");
  const obj = parsed as {
    name?: unknown;
    n?: unknown;
    groups?: unknown;
    mods?: unknown;
    m?: unknown;
  };

  const name =
    typeof obj.name === "string" && obj.name.trim()
      ? obj.name.trim()
      : typeof obj.n === "string" && obj.n.trim()
        ? obj.n.trim()
        : "";

  // 合集 id → 名称；没有这一节的（老码）就当全是散装条目
  const groups = new Map<string, string>();
  if (Array.isArray(obj.groups)) {
    for (const raw of obj.groups) {
      if (!raw || typeof raw !== "object") continue;
      const row = raw as Record<string, unknown>;
      const gid = typeof row.id === "string" ? row.id.trim() : "";
      if (!gid || groups.has(gid)) continue;
      const gname = typeof row.name === "string" && row.name.trim() ? row.name.trim() : "合集";
      groups.set(gid, gname);
    }
  }

  const mods: ListItem[] = [];
  if (Array.isArray(obj.mods)) {
    // 不排序：数组次序就是加载顺序，原样收下
    for (const raw of obj.mods) {
      if (!raw || typeof raw !== "object") continue;
      const item = rowFromObject(raw as Record<string, unknown>, groups);
      if (item) mods.push(item);
    }
  } else if (Array.isArray(obj.m)) {
    for (const raw of obj.m) {
      if (!Array.isArray(raw)) continue;
      const item = rowFromArray(raw);
      if (item) mods.push(item);
    }
  }

  if (!mods.length) throw new Error("分享码里没有 MOD 条目");
  return { name: name || "朋友分享的清单", mods };
}

/** 分享码 → 清单内容；格式不对就抛出能直接展示的中文错误 */
export async function decodeShare(raw: string): Promise<{ name: string; mods: ListItem[] }> {
  const text = raw.trim();
  if (!text) throw new Error("分享码是空的");

  // 新格式：本体就是 JSON，**不要动里面的空白**——清单名和标题里可能就有空格
  if (text.startsWith(PREFIX_V1)) {
    const body = text.slice(PREFIX_V1.length).trim();
    const direct = tryParseJson(body);
    if (direct !== null) return readPayload(direct);
    // 老格式：base64 过的 JSON
    const compact = body.replace(/\s+/g, "");
    const parsed = tryParseJson(b64urlDecode(compact));
    if (parsed === null) throw new Error("分享码已损坏，可能复制时少了几个字符");
    return readPayload(parsed);
  }

  // 上一版压缩格式
  if (text.startsWith(PREFIX_V2)) {
    const bytes = b64urlToBytes(text.slice(PREFIX_V2.length).replace(/\s+/g, ""));
    let json: string;
    try {
      json = new TextDecoder().decode(await inflateRaw(bytes));
    } catch (err) {
      throw new Error(`分享码解不开，可能复制时少了几个字符（${(err as Error).message}）`);
    }
    const parsed = tryParseJson(json);
    if (parsed === null) throw new Error("分享码已损坏，可能复制时少了几个字符");
    return readPayload(parsed);
  }

  // 有人只把 JSON 部分粘过来
  if (text.startsWith("{")) {
    const parsed = tryParseJson(text);
    if (parsed !== null) return readPayload(parsed);
  }

  throw new Error("这串内容不是安全屋的清单分享码（应以 SR1: 开头）");
}
