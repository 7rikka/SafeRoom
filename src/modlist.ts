import type { ListItem, ModList } from "./types";

/**
 * 清单分享码。
 *
 * 格式：`SR1:<base64url(JSON)>`
 *
 * - 前缀是版本号，以后要改格式可以靠它区分；
 * - 内容用 base64url（只有 A-Z a-z 0-9 - _），二维码的字节模式能稳定编码，
 *   不会被中文/换行搞乱；
 * - JSON 用短键名 `n`/`m`，条目用数组而不是对象，省出来的字节直接换成二维码
 *   更低的容错等级（更宽松的像素容错）。
 */
const PREFIX = "SR1:";
/** 二维码放不下就别硬塞了（v40 字节模式约 2.9KB，留点余量） */
const MAX_CODE_LENGTH = 2600;

function b64urlEncode(text: string): string {
  const bytes = new TextEncoder().encode(text);
  let binary = "";
  for (const byte of bytes) binary += String.fromCharCode(byte);
  return btoa(binary).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
}

function b64urlDecode(code: string): string {
  const normalized = code.replace(/-/g, "+").replace(/_/g, "/");
  const pad = normalized.length % 4 ? "=".repeat(4 - (normalized.length % 4)) : "";
  const binary = atob(normalized + pad);
  const bytes = new Uint8Array(binary.length);
  for (let i = 0; i < binary.length; i += 1) bytes[i] = binary.charCodeAt(i);
  return new TextDecoder().decode(bytes);
}

/** 清单 → 分享码 */
export function encodeShare(list: Pick<ModList, "name" | "mods">): string {
  const payload = {
    n: list.name,
    // [文件名, 标题, 工坊 id] 是老三样；属于合集的条目再补 [合集 id, 合集名]，
    // 对方导入后仍然是一整块，不会被拆成几个散装 MOD
    m: list.mods.map((item) => {
      const base: string[] = [item.file, item.title ?? "", item.workshopId ?? ""];
      if (item.groupId) base.push(item.groupId, item.groupName ?? "");
      return base;
    }),
  };
  const code = PREFIX + b64urlEncode(JSON.stringify(payload));
  if (code.length > MAX_CODE_LENGTH) {
    throw new Error(
      `清单太大（${list.mods.length} 个 MOD），分享码 ${code.length} 字符放不进二维码。可以先拆成两个清单再分享。`,
    );
  }
  return code;
}

/** 分享码 → 清单内容；格式不对就抛出能直接展示的中文错误 */
export function decodeShare(raw: string): { name: string; mods: ListItem[] } {
  const text = raw.trim().replace(/\s+/g, "");
  if (!text) throw new Error("分享码是空的");
  if (!text.startsWith(PREFIX)) {
    throw new Error("这串内容不是安全屋的清单分享码（应以 SR1: 开头）");
  }
  let parsed: { n?: unknown; m?: unknown };
  try {
    parsed = JSON.parse(b64urlDecode(text.slice(PREFIX.length)));
  } catch {
    throw new Error("分享码已损坏，可能复制时少了几个字符");
  }
  const name = typeof parsed.n === "string" ? parsed.n.trim() : "";
  const rows = Array.isArray(parsed.m) ? parsed.m : [];
  const mods: ListItem[] = [];
  for (const row of rows) {
    if (!Array.isArray(row) || typeof row[0] !== "string" || !row[0]) continue;
    mods.push({
      file: row[0],
      title: typeof row[1] === "string" && row[1] ? row[1] : null,
      workshopId: typeof row[2] === "string" && row[2] ? row[2] : null,
      groupId: typeof row[3] === "string" && row[3] ? row[3] : null,
      groupName: typeof row[4] === "string" && row[4] ? row[4] : null,
    });
  }
  if (!mods.length) throw new Error("分享码里没有 MOD 条目");
  return { name: name || "朋友分享的清单", mods };
}
