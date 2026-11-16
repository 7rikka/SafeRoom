/**
 * SteamID 换算（纯函数，不联网、不依赖 Tauri）。
 *
 * Steam 这套 ID 只有一个自由度：32 位账户 ID。
 *
 * - SteamID64   = 基值 76561197960265728 + 账户 ID
 * - 旧版        = `STEAM_<宇宙>:<Y>:<Z>`，其中 账户 ID = Z * 2 + Y
 * - Steam3      = `[U:1:<账户 ID>]`
 * - 好友代码    = 账户 ID（Steam 客户端「添加好友」里那串纯数字）
 *
 * 所以任意一种都能反解出账户 ID，再重新拼成其余几种。**自定义主页后缀
 * （`/id/xxx`）换算不了**：那是账号自己设的名字，要联网查 Steam 才知道对应谁。
 */

/** 个人账号 SteamID64 的基值（76561197960265728） */
const BASE = 76561197960265728n;
/** 账户 ID 是 32 位无符号 */
const MAX_ACCOUNT = 4294967295n;

export interface SteamId {
  /** 17 位 SteamID64 */
  id64: string;
  /** 32 位账户 ID，也是好友代码 */
  accountId: string;
  /** 旧版写法，宇宙位固定 1（公网都用这个） */
  legacy: string;
  /** 旧版写法，宇宙位 0（部分老工具只认这个） */
  legacy0: string;
  /** Steam3 写法 */
  steam3: string;
  /** 个人主页 */
  profileUrl: string;
  /** 该用户的 L4D2 创意工坊作品页 */
  workshopUrl: string;
  /** 输入被认成了哪种格式 */
  from: string;
}

export interface SteamIdResult {
  ok: boolean;
  id?: SteamId;
  /** 失败原因，直接显示给用户 */
  error?: string;
  /** 补充说明（自定义后缀这类「不是错，但也算不出来」的情况） */
  hint?: string;
}

function fromAccount(account: bigint, from: string): SteamIdResult {
  if (account < 0n) return { ok: false, error: "账户 ID 不能是负数" };
  if (account > MAX_ACCOUNT) return { ok: false, error: "账户 ID 超出 32 位范围（> 4294967295）" };

  const id64 = (BASE + account).toString();
  const y = (account & 1n) === 1n ? 1 : 0;
  const z = account >> 1n;

  return {
    ok: true,
    id: {
      id64,
      accountId: account.toString(),
      legacy: `STEAM_1:${y}:${z}`,
      legacy0: `STEAM_0:${y}:${z}`,
      steam3: `[U:1:${account}]`,
      profileUrl: `https://steamcommunity.com/profiles/${id64}`,
      workshopUrl: `https://steamcommunity.com/profiles/${id64}/myworkshopfiles/?appid=550`,
      from,
    },
  };
}

function fromId64(text: string, from: string): SteamIdResult {
  const id = BigInt(text);
  if (id < BASE) {
    return {
      ok: false,
      error: "这个数字比个人账号的基值还小，不可能是 SteamID64",
      hint: `个人 SteamID64 一定大于 ${BASE}（基值 + 账户 ID）。是不是把账户 ID 或好友代码粘进来了？`,
    };
  }
  return fromAccount(id - BASE, from);
}

/**
 * 解析用户粘进来的任意一种写法。
 *
 * 认得的：SteamID64、旧版 `STEAM_X:Y:Z`、Steam3 `[U:1:xxx]`、纯账户 ID／好友代码、
 * `steamcommunity.com/profiles/<64>` 链接（带不带查询串、尾斜杠都行）、
 * `steam://url/SteamIDPage/<账户 ID>` 深链。
 */
export function parseSteamId(raw: string): SteamIdResult {
  const text = (raw ?? "")
    .trim()
    .replace(/^[<>"'`\s]+/, "")
    .replace(/[>"'`\s]+$/, "");

  if (!text) return { ok: false, error: "先粘一个 Steam ID、主页链接或好友代码" };

  // 自定义主页后缀：算不出来，但要说清楚为什么、下一步怎么办
  const vanity = text.match(/steamcommunity\.com\/id\/([^/?#\s]+)/i);
  if (vanity) {
    return {
      ok: false,
      error: `「${vanity[1]}」是自定义主页后缀，离线算不出 SteamID64`,
      hint: "在浏览器打开这个主页，地址会变成 /profiles/7656… 的纯数字形式，把那串数字粘回来就行。",
    };
  }

  // 主页链接 / 深链里的数字 ID
  const inProfile = text.match(/steamcommunity\.com\/profiles\/(\d{17})/i);
  if (inProfile) return fromId64(inProfile[1], "主页链接");

  const inDeepLink = text.match(/steam:\/\/url\/SteamIDPage\/(\d+)/i);
  if (inDeepLink) return fromAccount(BigInt(inDeepLink[1]), "steam:// 深链");

  // 旧版 STEAM_X:Y:Z（X 是宇宙位，0/1 最常见）
  const legacy = text.match(/^steam_([0-9]):([01]):(\d{1,10})$/i);
  if (legacy) {
    return fromAccount(BigInt(legacy[3]) * 2n + BigInt(legacy[2]), `旧版 SteamID（STEAM_${legacy[1]}）`);
  }

  // Steam3：`[U:1:123]`；`[G:1:…]`（组）、`[c:…]`（群聊）都不是个人账号
  const steam3 = text.match(/^\[?([a-zA-Z]):([0-9]):(\d{1,10})\]?$/);
  if (steam3) {
    const kind = steam3[1].toUpperCase();
    if (kind !== "U") {
      return {
        ok: false,
        error: `Steam3 里的「${kind}:」不是个人账号`,
        hint: "只有 U（个人用户）能换算成 SteamID64；G 是组、c 是群聊、T 是聊天室。",
      };
    }
    return fromAccount(BigInt(steam3[3]), "Steam3（[U:1:…]）");
  }

  // 纯数字：17 位按 SteamID64，短一点按账户 ID（= 好友代码）
  if (/^\d{1,20}$/.test(text)) {
    if (text.length >= 16) return fromId64(text, "SteamID64");
    return fromAccount(BigInt(text), "账户 ID／好友代码");
  }

  // 兜底：文本里夹着一个 17 位 7656…（比如带片段的链接、带说明的整段话）
  const anywhere = text.match(/7656\d{13}/);
  if (anywhere) return fromId64(anywhere[0], "正文里的 SteamID64");

  return {
    ok: false,
    error: "认不出这个格式",
    hint: "支持 SteamID64、STEAM_1:0:123、[U:1:123]、好友代码、主页链接。",
  };
}
