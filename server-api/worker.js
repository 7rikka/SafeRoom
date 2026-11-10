/**
 * SafeRoom 服务器列表中转（Cloudflare Worker）
 *
 * 作用：把 Steam 的 IGameServersService/GetServerList 代理由来。
 *   - Steam API key 只存在 Worker 的 Secret 里，客户端不再带 key
 *   - 列表边缘缓存 60s，多台设备共用一份 key、也不容易被刷配额
 *
 * 局限（别指望它能干的事）：
 *   - 它替代不了 key：GetServerList 本身就是 key 鉴权
 *   - 它发不了 UDP：旧版 master 27011 查询和 A2S ping 都得客户端自己来
 *   - 它只返回向 Steam 主服务器注册过的服，国内社区服很多不在里面
 *
 * 部署：
 *   wrangler secret put STEAM_KEY            # 必填，steamcommunity.com/dev/apikey
 *   wrangler secret put CLIENT_TOKEN         # 选填，设了客户端就得带 x-saferoom-token
 *   wrangler secret put MIN_CLIENT_VERSION   # 选填，如 0.0.1，低于它的客户端返回 426
 *   wrangler deploy
 */

const UPSTREAM = "https://api.steampowered.com/IGameServersService/GetServerList/v1/";
const APP_ID = 550;

/**
 * 只放行本应用：`SafeRoom/<版本>`。
 *
 * 这个格式在客户端是硬契约：`src-tauri/src/ua.rs` 的 `USER_AGENT` 常量拼出它，
 * 文件末尾的单测锁住形状。三处（ua.rs / 本文件 / 单测）要一起改。
 *
 * 为什么这么短：UA 里不带空格和括号，中间设备（CDN、代理、日志系统）就没机会
 * 改写或截断，正则也不用处理空白变体。代价是没法拿括号里的产品描述做二次判断，
 * 那点信息本来就靠不住（UA 谁都能抄）。
 *
 * 为什么要这个 UA 而不是随便一个串：过掉 99% 的扫描器和爬虫（它们要不没 UA、
 * 要是 curl/python-requests/浏览器），省免费额度；日志里也能一眼看出是谁在拉。
 * 但记住 UA 是**客户端自己声明的**，能伪造——它是筛子不是门。
 * 真门是 CLIENT_TOKEN，以及（可选）MIN_CLIENT_VERSION 的版本闸门。
 */
const UA_RE = /^SafeRoom\/(\d+\.\d+\.\d+[^\s]*)$/;

/** `0.1.2` / `1.0.0-beta.1` 这类；逐段比数字，后缀不参与 */
function isOlder(current, minimum) {
  const num = (v) => (v.split(/[-+]/)[0] || "").split(".").map((p) => parseInt(p, 10) || 0);
  const a = num(current);
  const b = num(minimum);
  const len = Math.max(a.length, b.length);
  for (let i = 0; i < len; i += 1) {
    const x = a[i] ?? 0;
    const y = b[i] ?? 0;
    if (x !== y) return x < y;
  }
  return false;
}

const CORS = {
  // 客户端目前是 Rust 侧 ureq 发的请求，本来不需要 CORS；
  // 留着是为了以后从 WebView 直接 fetch 时不用再改 Worker。
  "access-control-allow-origin": "http://tauri.localhost",
  "access-control-allow-headers": "x-saferoom-token",
  "access-control-max-age": "86400",
};

function json(status, body, extra = {}) {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "content-type": "application/json; charset=utf-8", ...CORS, ...extra },
  });
}

/** 参数白名单化：region 只收 0-255，limit 收 1-5000，别把上游当万能转发器 */
function readParams(url) {
  const regionRaw = url.searchParams.get("region") ?? "255";
  const limitRaw = url.searchParams.get("limit") ?? "200";
  const region = /^\d{1,3}$/.test(regionRaw) ? Number(regionRaw) : 255;
  const limit = /^\d{1,4}$/.test(limitRaw) ? Number(limitRaw) : 200;
  return {
    region: region >= 0 && region <= 255 ? region : 255,
    limit: Math.min(Math.max(limit, 1), 5000),
  };
}

export default {
  async fetch(req, env, ctx) {
    const url = new URL(req.url);

    if (url.pathname !== "/servers") {
      return json(404, { error: "not found", hint: "只提供 /servers" });
    }
    if (req.method === "OPTIONS") {
      return new Response(null, { status: 204, headers: CORS });
    }
    if (req.method !== "GET" && req.method !== "HEAD") {
      return json(405, { error: "method not allowed" }, { allow: "GET, HEAD, OPTIONS" });
    }

    /* ---------- 1. UA 检查 ---------- */
    const ua = req.headers.get("user-agent") ?? "";
    const matched = UA_RE.exec(ua);

    if (!matched) {
      // 用浏览器直接打开时给一句人话，省得以为 Worker 挂了
      if (/mozilla|chrome|safari|edg\//i.test(ua)) {
        return new Response(
          "SafeRoom server-list relay.\n这个地址只给 SafeRoom 客户端用，浏览器打不开是正常的。",
          { status: 403, headers: { "content-type": "text/plain; charset=utf-8" } },
        );
      }
      // 空 UA / curl / python-requests / 扫描器一律拒，顺带记个日志方便排查
      console.log("blocked ua", JSON.stringify(ua).slice(0, 120), "from", req.headers.get("cf-connecting-ip"));
      return json(403, { error: "unexpected user-agent" });
    }

    /* ---------- 1.5 版本闸门（可选） ---------- */
    const minVersion = env.MIN_CLIENT_VERSION;
    if (minVersion && isOlder(matched[1], minVersion)) {
      return json(426, {
        error: "client too old",
        min: minVersion,
        got: matched[1],
        hint: "旧版 SafeRoom 请先升级",
      });
    }

    /* ---------- 2. 共享 token（可选） ---------- */
    const expected = env.CLIENT_TOKEN;
    if (expected) {
      const got = req.headers.get("x-saferoom-token") ?? "";
      // 长度先比，避免明显长的串走完整比较；这里不在乎时序泄露，够用就行
      if (got.length !== expected.length || got !== expected) {
        return json(403, { error: "bad token" });
      }
    }

    /* ---------- 3. 查 Steam（带边缘缓存） ---------- */
    const { region, limit } = readParams(url);
    let filter = `\\appid\\${APP_ID}`;
    if (region !== 255) filter += `\\region\\${region}`;

    // 缓存键故意不含 key：免得 API key 出现在边缘缓存的 URL 里
    const cacheKey = new Request(`https://cache.internal/servers/${filter}/${limit}`);
    const cache = caches.default;

    const hit = await cache.match(cacheKey);
    if (hit) {
      return new Response(req.method === "HEAD" ? null : hit.body, {
        status: 200,
        headers: { ...Object.fromEntries(hit.headers), "x-saferoom-cache": "hit" },
      });
    }

    const target = `${UPSTREAM}?key=${encodeURIComponent(env.STEAM_KEY)}&filter=${encodeURIComponent(filter)}&limit=${limit}`;

    let upstream;
    try {
      upstream = await fetch(target);
    } catch (err) {
      console.log("upstream fetch failed", String(err));
      return json(502, { error: "upstream unreachable" });
    }

    if (!upstream.ok) {
      // 403 = key 被拒（填错或没申请），原样透出状态码，客户端好区分是网络还是 key
      const body = await upstream.text();
      return new Response(body.slice(0, 400), {
        status: upstream.status,
        headers: { "content-type": "text/plain; charset=utf-8", ...CORS },
      });
    }

    const out = new Response(req.method === "HEAD" ? null : upstream.body, {
      status: 200,
      headers: {
        "content-type": "application/json",
        // 60s 对服务器列表足够新：人数变化本来就得靠客户端自己 A2S 刷
        "cache-control": "public, max-age=60",
        "x-saferoom-cache": "miss",
        ...CORS,
      },
    });

    if (req.method === "GET") {
      ctx.waitUntil(cache.put(cacheKey, out.clone()));
    }
    return out;
  },
};
