/**
 * SafeRoom 服务器列表中转（Cloudflare Worker）
 *
 * 作用：把 Steam 的 IGameServersService/GetServerList 代理由来。
 *   - Steam API key 只存在 Worker 的 Secret 里，客户端不再带 key
 *   - 同一组参数的结果在边缘缓存 1 小时，多台设备共用一份 key、也不容易被刷配额
 *
 * 局限（别指望它能干的事）：
 *   - 它替代不了 key：GetServerList 本身就是 key 鉴权
 *   - 它发不了 UDP：旧版 master 27011 查询和 A2S ping 都得客户端自己来
 *   - 它只返回向 Steam 主服务器注册过的服，国内社区服很多不在里面
 *
 * 部署（只用网页控制台，不需要 wrangler / 不需要任何本地文件）：
 *   1. dash.cloudflare.com → Workers & Pages → Create application
 *      → Create Worker → 起个名字 → Deploy
 *   2. Edit code → 清空默认代码 → 粘入本文件全文 → Deploy
 *   3. Settings → Variables and Secrets → 加 STEAM_KEY（类型必须选 Secret）
 *      值去 steamcommunity.com/dev/apikey 申请，域名随便填 localhost
 *
 *   端点：https://<名字>.<你的子域>.workers.dev/servers?region=255&limit=200
 *   （limit 最大 10000 = Steam 单次响应上限；region 省略/255 = 不按地区筛）
 *
 * 没有 CORS / OPTIONS / 预检：唯一调用方是 Rust 侧 ureq，它不看同源策略。
 * 浏览器就算拿到地址也过不了 UA 白名单，加 CORS 只会显得「WebView 能直连」。
 */

const UPSTREAM = "https://api.steampowered.com/IGameServersService/GetServerList/v1/";
const APP_ID = 550;

/**
 * 边缘缓存存活多久（秒）。同一个 region/limit 在这一小时内只真正打一次 Steam。
 *
 * 这个值同时决定两件事：缓存条目什么时候过期（Cache API 认响应头的 max-age），
 * 以及客户端拿到的 `cache-control`。Steam 那边的配额和列表变化都很慢，一小时
 * 足够；代价是人数字段最多旧一小时——要实时人数得客户端自己 A2S 查。
 */
const CACHE_TTL = 3600;

/**
 * 只放行本应用：`SafeRoom/<版本>`。
 *
 * 这个格式在客户端是硬契约：`src-tauri/src/ua.rs` 的 `USER_AGENT` 常量拼出它，
 * 那边末尾的单测锁住形状。两处要一起改。
 *
 * 为什么这么短：UA 里不带空格和括号，中间设备（CDN、代理、日志系统）就没机会
 * 改写或截断，正则也不用处理空白变体。
 *
 * 为什么要这个 UA 而不是随便一个串：过掉 99% 的扫描器和爬虫（它们要不没 UA、
 * 要是 curl/python-requests/浏览器），省免费额度；日志里也能一眼看出是谁在拉。
 * 但记住 UA 是**客户端自己声明的**，能伪造——它是筛子不是门。真正的门只有
 * Cloudflare 账号本身：别公开 worker 地址，发现被白嫖就换一个名字重新部署。
 */
const UA_RE = /^SafeRoom\/\d+\.\d+\.\d+[^\s]*$/;

function json(status, body, extra = {}) {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "content-type": "application/json; charset=utf-8", ...extra },
  });
}

/**
 * 每次响应前打一行结构化日志（`wrangler tail` / 控制台 Logs 里能直接看）。
 *
 * 只打「谁、问了什么、命中缓存没有、多久、给了什么状态」，不打响应体——
 * 服务器列表动辄几百条，塞进日志既没用又会把免费额度烧在日志上。
 * 也不打 STEAM_KEY：那是 Secret，日志反而是最容易泄漏的地方。
 */
function logRequest(info) {
  console.log({
    userAgent: info.userAgent,
    method: info.method,
    path: info.path,
    query: info.query,
    region: info.region ?? null,
    limit: info.limit ?? null,
    // 缓存是否命中：hit / miss / null（还没查到缓存那一步，比如参数/UA 被拒）
    cache: info.cache ?? null,
    cached: info.cache === "hit",
    status: info.status,
    ms: info.ms,
    // 只在校验 UA 失败时才有值：用来判断是不是同一个人在刷
    ip: info.ip ?? null,
    note: info.note ?? null,
  });
}

/**
 * 参数白名单化：region 只收 0-255，limit 收 1-10000，别把上游当万能转发器。
 *
 * limit 的上限为什么是 10000：Steam 的 REST 版 GetServerList **单次响应最多
 * 10000 条**（再多也不会给，想要更多只能像 smsq 那样做 Discovery——按 filter
 * 拆成多次请求再合并）。所以这里放行到 10000 正好卡在硬上限，多给没有意义。
 *
 * 位数白名单 `\d{1,5}` 是故意的：`limit=10000` 有 5 位，收；`limit=999999`
 * 超过 5 位直接当没填（回退 200），不给上游塞一个荒唐数字。
 */
const MAX_LIMIT = 10000;

function readParams(url) {
  const regionRaw = url.searchParams.get("region") ?? "255";
  const limitRaw = url.searchParams.get("limit") ?? "200";
  const region = /^\d{1,3}$/.test(regionRaw) ? Number(regionRaw) : 255;
  const limit = /^\d{1,5}$/.test(limitRaw) ? Number(limitRaw) : 200;
  return {
    region: region >= 0 && region <= 255 ? region : 255,
    limit: Math.min(Math.max(limit, 1), MAX_LIMIT),
  };
}

export default {
  async fetch(req, env, ctx) {
    const started = Date.now();
    const url = new URL(req.url);
    const ua = req.headers.get("user-agent") ?? "";
    // 每个分支返回前都调一次，省得漏日志；具体字段在 logRequest 里拼
    const log = (fields) =>
      logRequest({
        userAgent: ua,
        method: req.method,
        path: url.pathname,
        query: url.search || null,
        ms: Date.now() - started,
        ...fields,
      });

    if (url.pathname !== "/servers") {
      log({ status: 404, note: "path" });
      return json(404, { error: "not found", hint: "只提供 /servers" });
    }
    if (req.method !== "GET" && req.method !== "HEAD") {
      log({ status: 405, note: "method" });
      return json(405, { error: "method not allowed" }, { allow: "GET, HEAD" });
    }

    /* ---------- 1. UA 检查 ---------- */
    if (!UA_RE.test(ua)) {
      // 用浏览器直接打开时给一句人话，省得以为 Worker 挂了
      if (/mozilla|chrome|safari|edg\//i.test(ua)) {
        log({ status: 403, note: "browser-ua" });
        return new Response(
          "SafeRoom server-list relay.\n这个地址只给 SafeRoom 客户端用，浏览器打不开是正常的。",
          { status: 403, headers: { "content-type": "text/plain; charset=utf-8" } },
        );
      }
      // 空 UA / curl / python-requests / 扫描器一律拒
      log({ status: 403, note: "bad-ua", ip: req.headers.get("cf-connecting-ip") });
      return json(403, { error: "unexpected user-agent" });
    }

    /* ---------- 2. 查 Steam（带边缘缓存） ---------- */
    const { region, limit } = readParams(url);
    let filter = `\\appid\\${APP_ID}`;
    if (region !== 255) filter += `\\region\\${region}`;

    // 缓存键用 region/limit 拼，故意不含 key：免得 API key 出现在边缘缓存的 URL 里。
    // （别用 filter 拼：里面的反斜杠会被 URL 规范化成斜杠，日志里一串 //appid//550。）
    const cacheKey = new Request(
      `https://cache.internal/servers?appid=${APP_ID}&region=${region}&limit=${limit}`,
    );
    const cache = caches.default;

    const hit = await cache.match(cacheKey);
    if (hit) {
      log({ status: 200, region, limit, cache: "hit" });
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
      log({ status: 502, region, limit, cache: "miss", note: `upstream: ${String(err)}` });
      return json(502, { error: "upstream unreachable" });
    }

    if (!upstream.ok) {
      // 403 = key 被拒（填错或没申请），原样透出状态码，客户端好区分是网络还是 key
      const body = await upstream.text();
      log({ status: upstream.status, region, limit, cache: "miss", note: "upstream-status" });
      return new Response(body.slice(0, 400), {
        status: upstream.status,
        headers: { "content-type": "text/plain; charset=utf-8" },
      });
    }

    const out = new Response(req.method === "HEAD" ? null : upstream.body, {
      status: 200,
      headers: {
        "content-type": "application/json",
        // 同时是缓存条目的 TTL：Cache API 按这个头算过期时间
        "cache-control": `public, max-age=${CACHE_TTL}`,
        "x-saferoom-cache": "miss",
      },
    });

    if (req.method === "GET") {
      ctx.waitUntil(cache.put(cacheKey, out.clone()));
    }
    log({ status: 200, region, limit, cache: "miss" });
    return out;
  },
};
