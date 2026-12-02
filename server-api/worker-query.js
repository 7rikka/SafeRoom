/**
 * SafeRoom 工坊浏览中转（Cloudflare Worker）
 *
 * 作用：把 Steam 的 IPublishedFileService/QueryFiles 代理由来。
 *   - Steam API key 只存在 Worker 的 Secret 里，客户端不再带 key
 *     （QueryFiles 是 GET，key 一定出现在 URL 里；放在客户端就等于把 key
 *      写进日志、写进代理记录。这是单独开一个 worker 最主要的理由）
 *   - 每页固定 100 条，客户端不能改：100 条一份的边缘缓存命中率远高于
 *     按 30 条切，而且一页 240KB 正好在「一次拿完首屏 + 翻页很快」之间
 *   - 排序名统一在这份代码里翻成 Steam 的魔法数字，客户端只说 `sort=trend`
 *
 * 局限（别指望它能干的事）：
 *   - 它翻译不了简介：实测 QueryFiles 的 language 参数只影响返回的
 *     `language` 字段，不翻译标题/描述（见 md/workshop-official-api.md）
 *   - 它不补全字段：但**必须带 return_\***。不带的话搜索
 *     （query_type=12）只回 {result, publishedfileid, language} 三个字段，
 *     一页 100 个空白卡片。本文件的 return 位是写死的，客户端碰不到
 *   - 它查不了合集内容：合集里的物品走 GetCollectionDetails，不在本端点。
 *     （`child_publishedfileid` 是反查「哪些物品引用了它」，不是正查子项）
 *
 * 改这个文件前必读（踩过的坑）：
 *   **标签过滤只能走 input_json**。用普通查询参数传 requiredtags，Steam 不报错
 *   也不筛选，直接回全库 7.2 万条——看上去「请求成功了」，其实标签白传。所以
 *   `buildUpstream()` 把 key 留在 URL、其余参数整体塞进 input_json，别图好看挪回去。
 *   同理：这个接口只认 GET，POST 一律 405。
 *
 * 部署（只用网页控制台，不需要 wrangler / 不需要任何本地文件）：
 *   1. dash.cloudflare.com → Workers & Pages → Create application
 *      → Create Worker → 起个名字（建议 saferoom-workshop）→ Deploy
 *   2. Edit code → 清空默认代码 → 粘入本文件全文 → Deploy
 *   3. Settings → Variables and Secrets → 加 STEAM_KEY（类型必须选 Secret）
 *      可以和服务器列表那个 worker 用同一个 key，也可以各自申请
 *   4. 浏览器直接打开 https://<名字>.<子域>.workers.dev/ 自检，
 *      页面会告诉你 STEAM_KEY 配上了没有
 *
 * 端点：GET https://<名字>.<子域>.workers.dev/query
 *   sort=recent_updated|trend|newest|top_rated|most_subscribed   默认 recent_updated
 *   page=1..501                                                   默认 1（每页固定 100 条）
 *   cursor=<next_cursor>                                          深分页；传了就忽略 page
 *   search=<文本>                                                 最长 100 字，给了就切文本搜索
 *   tags=Co-op,Zombies                                            最多 8 个，逗号分隔
 *   matchAll=1                                                    标签「全部命中」还是「任一命中」
 *   excludeTags=Sounds,UI                                         排除标签，最多 8 个
 *   recentVotes=1                                                 只看近期有投票的条目
 *   filetype=0|1                                                  0=物品（默认） 1=合集
 *   days=1..30                                                    只影响 trend 的排序权重
 *   totalOnly=1                                                   只回 {"response":{"total":N}}，28 字节
 *
 * 例：/query?sort=recent_updated&page=1
 *     /query?sort=trend&tags=Co-op&filetype=0
 *     /query?search=zombie&page=2
 *     /query?totalOnly=1&tags=Maps
 *
 * 没有 CORS / OPTIONS / 预检：调用方是 Rust 侧 ureq（src-tauri），
 * 它不看同源策略。前端直接 fetch 会被浏览器拦掉——这是故意的，
 * 免得 worker 地址被网页里的脚本白嫖。
 */

const UPSTREAM = "https://api.steampowered.com/IPublishedFileService/QueryFiles/v1/";
const APP_ID = 550;

/**
 * 每页固定 100，不开放给客户端。
 *
 * 实测 100 是 Steam 能接受的上限（再多不会给），单页约 240KB。
 * 固定下来有三个好处：
 *   - 缓存键里少一个变量，命中率高；「第 1 页」全世界的 SafeRoom 共用一份
 *   - 客户端不用记「一页多少条」这个数，翻页就是 page + 1
 *   - 有人想拿这个端点当爬虫批量抓库时，一次 100 条也比一次 1000 条好数
 */
const NUM_PER_PAGE = 100;

/**
 * page 形式的**实测**上限：501。官方文档写 1000，但 502 起 Steam 返回空数组
 * （连 total 都不给），而 L4D2 全库 72,938 条有 730 页。
 * 再往下翻必须用 cursor（cursor=* 起手，之后用响应里的 next_cursor）。
 */
const MAX_PAGE = 501;

/**
 * 边缘缓存存活多久（秒）。
 *
 * 比服务器列表（3600）短得多：热度排序（trend）和最近更新（recent_updated）
 * 都是实时算的，缓存久了会出现「翻到第 3 页和第 2 页重复」。300 秒是折中，
 * 同一个热门标签在这 5 分钟内只真正打一次 Steam，够挡掉绝大多数重复请求。
 *
 * 这个值同时是 Cache API 条目的 TTL（它认响应头的 max-age）。
 */
const CACHE_TTL = 300;

/**
 * 让 Steam 自己也可以回最多 120 秒的旧数据（cache_max_age_seconds）。
 *
 * 这一项纯粹为了压 429：一次 100 条的查询在 Steam 侧不便宜，命中它自己的
 * 缓存比重新算一遍更容易过。120 秒的误差在浏览场景里看不出来。
 */
const UPSTREAM_STALE_OK = 120;

/**
 * 上游超时。Steam 偶发挂几十秒，而 Worker 有时间预算，
 * 卡住不如快速失败让客户端重试（客户端那边有 5s/10s 的短超时约定）。
 */
const TIMEOUT_MS = 8000;

const MAX_TAGS = 8;
const MAX_SEARCH_LEN = 100;
/** days 的文档范围是 [1,7]，实测 30 也生效、365 与 30 结果相同（疑似上限 30）。 */
const MAX_DAYS = 30;

/**
 * 只放行本应用：`SafeRoom/<版本>`。和 server-api/worker.js 同一个契约，
 * src-tauri/src/ua.rs 的 USER_AGENT 拼出它、那侧单测锁住形状，两处要一起改。
 */
const UA_RE = /^SafeRoom\/\d+\.\d+\.\d+[^\s]*$/;

/**
 * 排序名 → Steam 的 query_type（EPublishedFileQueryType）。
 *
 *  21  RankedByLastUpdatedDate  按最后更新——实测 time_updated 严格降序
 *   3  RankedByTrend            Steam 工坊首页那个默认热度
 *   1  RankedByPublicationDate  按发布日（新上传但有 bug 的也会排前面）
 *   0  RankedByVote             按好评
 *   9  RankedByTotalUniqueSubscriptions  按订阅数
 *
 * 为什么默认是 21 而不是 3：MOD 的价值在「最近还在改」。trend 会长期把
 * 几个老牌热门顶在前面，用户点进浏览页想看的其实是「这两天有什么新的」。
 *
 * 白名单不放别的：查好友收藏（4/5/7）、按举报排序（6）这些对浏览没意义，
 * 反而让缓存键空间变大、命中率下降。
 */
const QUERY_TYPES = {
  recent_updated: 21,
  trend: 3,
  newest: 1,
  top_rated: 0,
  most_subscribed: 9,
};
const QT_TEXT_SEARCH = 12;

function json(status, body, extra = {}) {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "content-type": "application/json; charset=utf-8", ...extra },
  });
}

/**
 * 每次响应前打一行结构化日志（控制台 Logs / wrangler tail 里能直接看）。
 *
 * 只打「谁、要了哪一页、命中缓存没有、多久、多大、什么状态」，不打响应体
 * （一页 240KB，进日志既没用又烧额度），也不打 STEAM_KEY。
 * search 截断到 60 字：够判断是不是同一个人在反复搜同一串，又不会把长句塞满日志。
 */
function logRequest(info) {
  console.log({
    userAgent: info.userAgent,
    method: info.method,
    path: info.path,
    query: info.query,
    sort: info.sort ?? null,
    page: info.page ?? null,
    perPage: NUM_PER_PAGE,
    filetype: info.filetype ?? null,
    search: info.search ? info.search.slice(0, 60) : null,
    tags: info.tags ?? null,
    excludeTags: info.excludeTags ?? null,
    recentVotes: info.recentVotes ?? null,
    totalOnly: info.totalOnly ?? null,
    cursor: info.cursor ? `${info.cursor.slice(0, 6)}…` : null,
    // 缓存是否命中：hit / miss / null（还没走到查缓存那步，比如参数/UA 被拒）
    cache: info.cache ?? null,
    cached: info.cache === "hit",
    status: info.status,
    bytes: info.bytes ?? null,
    ms: info.ms,
    // 只在 UA 校验失败时才有值：用来判断是不是同一个人在刷
    ip: info.ip ?? null,
    note: info.note ?? null,
  });
}

/**
 * 整数参数：非法值静默回退默认，但记一笔 note 进日志。
 *
 * 为什么不像 400 那样直接拒：客户端拼错一个 sort 就整页空白，用户只会以为
 * 「工坊坏了」。回退 + 日志能让开发者在 Logs 里一眼看到 `note: "page=abc"`。
 * 超范围的（page=9999）夹到边界而不是回退，翻到底比跳回第 1 页合理。
 */
function clampInt(raw, min, max, fallback, notes, name) {
  if (raw === null || raw === "") return fallback;
  if (!/^\d{1,6}$/.test(raw)) {
    notes.push(`${name}=${raw}`);
    return fallback;
  }
  const n = Number(raw);
  if (n < min || n > max) {
    notes.push(`${name}=${raw}->${Math.min(max, Math.max(min, n))}`);
    return Math.min(max, Math.max(min, n));
  }
  return n;
}

/** 搜索词：去掉控制字符、压平空白、限长。Steam 自己也会截，这里先截省得上游报错。 */
function readSearch(raw) {
  if (!raw) return "";
  return raw
    .replace(/[\u0000-\u001f\u007f]/g, " ")
    .replace(/\s+/g, " ")
    .trim()
    .slice(0, MAX_SEARCH_LEN);
}

/**
 * 标签：逗号分隔，逐个去空白、限长、去控制字符，最多 8 个。
 * 不做字符白名单——工坊标签有中文、括号、`&`，手写白名单一定会误杀。
 */
function readTags(raw) {
  if (!raw) return [];
  const seen = new Set();
  const out = [];
  for (const piece of raw.split(",")) {
    const t = piece.trim();
    if (!t || t.length > 40) continue;
    if (/[\u0000-\u001f]/.test(t)) continue;
    if (seen.has(t)) continue; // Steam 侧重复标签会让 total 变怪
    seen.add(t);
    out.push(t);
    if (out.length >= MAX_TAGS) break;
  }
  return out;
}

function readParams(url) {
  const notes = [];
  const q = url.searchParams;

  const sortRaw = (q.get("sort") ?? "recent_updated").toLowerCase();
  let sort = "recent_updated";
  if (Object.prototype.hasOwnProperty.call(QUERY_TYPES, sortRaw)) sort = sortRaw;
  else if (sortRaw !== "") notes.push(`sort=${sortRaw}`);

  const page = clampInt(q.get("page"), 1, MAX_PAGE, 1, notes, "page");
  const filetype = clampInt(q.get("filetype"), 0, 1, 0, notes, "filetype");

  /**
   * days 只对 trend 有意义。别的排序传上去不报错但被静默忽略，
   * 那还不如根本不传——否则日志里看到 days=7 会误以为筛过了。
   */
  let days = 0;
  if (sort === "trend") {
    days = clampInt(q.get("days"), 1, MAX_DAYS, 0, notes, "days");
  } else if (q.get("days") !== null) {
    notes.push(`days ignored (sort=${sort})`);
  }

  const search = readSearch(q.get("search"));
  const tags = readTags(q.get("tags"));
  // 同一个标签既要求又排除只会回空列表，排除侧主动去掉重合项
  const excludedTags = readTags(q.get("excludeTags")).filter((t) => !tags.includes(t));
  const matchAll = q.get("matchAll") === "1" || q.get("matchAll") === "true";
  const recentVotes = q.get("recentVotes") === "1" || q.get("recentVotes") === "true";
  const totalOnly = q.get("totalOnly") === "1" || q.get("totalOnly") === "true";

  /** 游标直接透传（Steam 生成的不透明串），有它就不用 page。 */
  const cursor = (q.get("cursor") ?? "").trim().slice(0, 64);

  /**
   * 有搜索词就必须走 12（RankedByTextSearch）。
   * totalOnly 也是同一套逻辑：只想要数量时不需要排序，但 query_type 仍必填，
   * 沿用当前的（trend/最近更新）能保证数量一致。
   */
  let queryType = search ? QT_TEXT_SEARCH : QUERY_TYPES[sort];
  /**
   * recentVotes 实测只在 trend(query_type=3) 下生效，且要配 days 才有实用数量：
   * 不配 days 只有 1936 条，days=7 约 1.5 万条。qt=21 下完全无效。
   * 有搜索词时必须让位给 12，否则列表只剩空白卡片。
   */
  if (recentVotes && !search) {
    queryType = 3;
    days = 7;
  }

  return {
    p: {
      sort,
      queryType,
      page,
      filetype,
      days,
      search,
      tags,
      matchAll,
      excludedTags,
      recentVotes,
      totalOnly,
      cursor,
    },
    notes,
  };
}

/**
 * 缓存键：只拼规范化之后的参数，故意不含 key（免得 API key 出现在边缘缓存里）。
 *
 * query_type 必须进键——最近更新和 trend 是同一个 page 但内容完全不同。
 * 键里带上 filetype/tags/search 同理；totalOnly 单独成键，因为它返回的是
 * 28 字节的另一个形状，混进列表缓存会让客户端解析失败。
 */
function cacheKeyOf(p) {
  const k = new URLSearchParams();
  k.set("appid", String(APP_ID));
  k.set("qt", String(p.queryType));
  k.set("per_page", String(NUM_PER_PAGE));
  k.set("filetype", String(p.filetype));
  // 有 cursor 时 page 不参与查询，也不该进键
  if (p.cursor) k.set("cursor", p.cursor);
  else k.set("page", String(p.page));
  if (p.search) k.set("q", p.search);
  if (p.tags.length) {
    k.set("tags", p.tags.join(","));
    k.set("all", p.matchAll ? "1" : "0");
  }
  if (p.excludedTags.length) k.set("exclude", p.excludedTags.join(","));
  if (p.recentVotes) k.set("recentVotes", "1");
  if (p.days) k.set("days", String(p.days));
  if (p.totalOnly) k.set("totalonly", "1");
  return new Request(`https://cache.internal/query?${k.toString()}`);
}

function buildUpstream(env, p) {
  /**
   * 参数一律塞进 input_json，URL 上只留 key。
   *
   * 这不是风格选择，是**唯一能让标签过滤生效**的形式。实测用普通查询参数传
   * `requiredtags`，无论写成逗号分隔、重复参数、数组括号还是数字 id，Steam
   * 全部静默忽略——total 恒等于不带标签的 7.2 万：
   *
   *   ?requiredtags=Co-op                          → total 72791（标签白传）
   *   ?key=...&input_json={"requiredtags":["Co-op"]} → total 3158   ✅
   *
   * `excludedtags` 同理（["Sounds"] → 56530）。这也是 IPublishedFileService
   * 作为 Service 接口的官方调用约定（"should be called with the input_json
   * parameter"）——只是绝大多数查询参数在 query 形式下也能用，唯独标签不行，
   * 所以特别容易踩。
   *
   * 顺带解决两件事：标签在 JSON 里是真正的数组（不用操心逗号被编码成 %2C），
   * 布尔值是真正的布尔（query 形式的 "0"/"1" 全靠 Steam 宽容）。
   */
  const input = {
    appid: APP_ID,
    creator_appid: APP_ID,
    query_type: p.queryType,
    numperpage: NUM_PER_PAGE,
    filetype: p.filetype,
    cache_max_age_seconds: UPSTREAM_STALE_OK,
  };

  if (p.cursor) input.cursor = p.cursor;
  else input.page = p.page;

  if (p.search) input.search_text = p.search;
  if (p.tags.length) {
    input.requiredtags = p.tags;
    // 只在设了 tags 时传，否则 Steam 会因为「空标签还要 match_all」而回空
    input.match_all_tags = p.matchAll;
  }
  if (p.excludedTags.length) input.excludedtags = p.excludedTags;
  if (p.recentVotes) input.include_recent_votes_only = true;
  if (p.days) input.days = p.days;

  if (p.totalOnly) {
    /**
     * 只数数量：28 字节，不打列表。分页器、标签计数都用它，
     * 别为了拿 total 去拉一页 240KB。
     */
    input.totalonly = true;
  } else {
    /**
     * 这四个返回位是**必须**的，写死不让客户端碰。
     *
     * 实测：不带它们时，搜索（query_type=12）只回
     * {result, publishedfileid, language} —— 一页 100 个空白卡片。
     * 带上之后是 51 个字段（title / preview_url / tags / vote_data /
     * short_description / subscriptions / time_created 全在）。
     *
     * 不开 return_children：合集子项会让一页 100 个合集的响应翻几倍，
     * 而列表卡片上只需要 num_children（默认就有）。点开合集再单独查。
     */
    input.return_vote_data = true;
    input.return_tags = true;
    input.return_previews = true;
    input.return_short_description = true;
  }

  /**
   * input_json 里有中文（搜索词、标签），URLSearchParams 会按 UTF-8 百分号编码，
   * 不用自己处理。整串长度实测最长约 900 字符（8 个长标签 + 100 字搜索），
   * 远低于 Steam 的 URL 上限。
   */
  const u = new URL(UPSTREAM);
  u.searchParams.set("key", env.STEAM_KEY);
  u.searchParams.set("input_json", JSON.stringify(input));
  return u.toString();
}

async function handleQuery(req, env, ctx, url, ua, log) {
  /* ---------- 1. key 是否配了 ---------- */
  if (typeof env.STEAM_KEY !== "string" || env.STEAM_KEY.trim() === "") {
    log({ status: 500, note: "no-key" });
    return json(500, {
      error: "STEAM_KEY 未配置",
      hint: "Worker → Settings → Variables and Secrets 加一个 Secret 类型的 STEAM_KEY",
    });
  }

  /* ---------- 2. 规范化参数 ---------- */
  const { p, notes } = readParams(url);
  const base = {
    sort: p.sort,
    page: p.cursor ? null : p.page,
    filetype: p.filetype,
    search: p.search || null,
    tags: p.tags.length ? p.tags.join(",") : null,
    excludeTags: p.excludedTags.length ? p.excludedTags.join(",") : null,
    recentVotes: p.recentVotes ? true : null,
    totalOnly: p.totalOnly,
    cursor: p.cursor || null,
  };
  const note = notes.length ? `fallback: ${notes.join(" ")}` : null;

  /* ---------- 3. 查边缘缓存 ---------- */
  const cache = caches.default;
  const cacheKey = cacheKeyOf(p);

  const hit = await cache.match(cacheKey);
  if (hit) {
    /**
     * 只复制 content-type，不整包复制上游头：Cache API 存过 gzip 的响应时，
     * 头里可能留着 content-encoding，而 body 已经解压过，客户端解压就炸。
     */
    const body = await hit.text();
    log({ ...base, cache: "hit", status: 200, bytes: body.length, note });
    return new Response(req.method === "HEAD" ? null : body, {
      status: 200,
      headers: {
        "content-type": "application/json; charset=utf-8",
        "cache-control": `public, max-age=${CACHE_TTL}`,
        "x-saferoom-cache": "hit",
      },
    });
  }

  /* ---------- 4. 打 Steam ---------- */
  const target = buildUpstream(env, p);

  let upstream;
  try {
    upstream = await fetch(target, { signal: AbortSignal.timeout(TIMEOUT_MS) });
  } catch (err) {
    // 超时（TimeoutError）和 DNS/连接失败都走这里，都算「上游不通」
    const timedOut = String(err?.name ?? "").includes("Timeout");
    log({ ...base, cache: "miss", status: timedOut ? 504 : 502, note: `upstream: ${String(err)}` });
    return json(timedOut ? 504 : 502, {
      error: timedOut ? "upstream timeout" : "upstream unreachable",
      hint: "这一侧出网正常时才会这样；连续出现说明 Steam 在拒 Cloudflare 的出口 IP",
    });
  }

  if (!upstream.ok) {
    /**
     * 429 单独处理：QueryFiles 的限流比服务器列表严得多（每页 100 条是重查询，
     * 一页一页翻很快就会撞上）。透出 Retry-After 让客户端按秒退避，
     * 并且**绝不缓存**——缓存一个 429 等于把限流放大到所有用户身上。
     */
    const body = await upstream.text();
    const retryAfter = upstream.headers.get("retry-after");
    const headers = { "content-type": "application/json; charset=utf-8" };
    if (retryAfter) headers["retry-after"] = retryAfter;
    log({
      ...base,
      cache: "miss",
      status: upstream.status,
      note: upstream.status === 429 ? "upstream-429" : "upstream-status",
    });
    return new Response(
      JSON.stringify({
        error: upstream.status === 429 ? "steam rate limited" : "upstream error",
        status: upstream.status,
        detail: body.slice(0, 300),
        hint:
          upstream.status === 429
            ? `等 ${retryAfter ?? "几十"} 秒再翻页；别连点下一页，同一个筛选组合 5 分钟内只查一次`
            : upstream.status === 403
              ? "403 通常是 STEAM_KEY 无效或没有 QueryFiles 权限，去 Settings → Secrets 换一个"
              : null,
      }),
      { status: upstream.status, headers },
    );
  }

  const text = await upstream.text();

  /* ---------- 5. 写缓存 + 回给客户端 ---------- */
  const out = new Response(text, {
    status: 200,
    headers: {
      "content-type": "application/json; charset=utf-8",
      // 同时是缓存条目的 TTL：Cache API 按这个头算过期
      "cache-control": `public, max-age=${CACHE_TTL}`,
      "x-saferoom-cache": "miss",
    },
  });

  if (req.method === "GET") {
    // 写缓存失败不该影响这次响应，所以放 waitUntil，不 await
    ctx.waitUntil(cache.put(cacheKey, out.clone()));
  }
  log({ ...base, cache: "miss", status: 200, bytes: text.length, note });
  return out;
}

/**
 * 自检页。故意不检查 UA：部署完用浏览器打开域名，能看到这页 + key 状态，
 * 就知道「地址对不对、Secret 漏没漏」，不用去翻 Logs。
 * 只报「配了/没配」，不回显 key 的任何字符。
 */
function helpPage(env) {
  const keyOk = typeof env.STEAM_KEY === "string" && env.STEAM_KEY.trim().length >= 16;
  return [
    "SafeRoom 工坊浏览中转",
    "",
    "端点：GET /query（每页固定 100 条）",
    "  sort=recent_updated|trend|newest|top_rated|most_subscribed   默认 recent_updated",
    "  page=1..501                                                  默认 1（再深要用 cursor）",
    "  cursor=<上一页的 next_cursor>                                 深分页，传了就忽略 page",
    "  search=<文本>                                                给了就自动切文本搜索",
    "  tags=Co-op,Zombies                                           最多 8 个（Steam 英文精确名）",
    "  matchAll=1                                                   标签全部命中（默认任一）",
    "  excludeTags=Sounds,UI                                        排除标签，最多 8 个",
    "  recentVotes=1                                                只看近期有投票的条目",
    "  filetype=0|1                                                 0=物品 1=合集",
    "  days=1..30                                                   只影响 trend 的排序",
    "  totalOnly=1                                                  只回总数，28 字节",
    "",
    "标签名必须和 Steam 返回的完全一致（区分大小写，中文标签极少）。",
    "L4D2 里没有 Maps —— 找地图用 Campaigns / Survival / Single Player。",
    "",
    "例：/query?sort=recent_updated&page=1",
    "    /query?sort=trend&tags=Co-op",
    "    /query?search=zombie&page=2",
    "    /query?totalOnly=1&tags=Co-op",
    "",
    `STEAM_KEY：${keyOk ? "已配置" : "未配置 —— Settings → Variables and Secrets 加一个 Secret"}`,
    "调用方要求 User-Agent: SafeRoom/<版本>，浏览器能打开本页但打不开 /query 是正常的。",
  ].join("\n");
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

    if (url.pathname === "/") {
      return new Response(helpPage(env), {
        status: 200,
        headers: { "content-type": "text/plain; charset=utf-8" },
      });
    }

    if (url.pathname !== "/query") {
      log({ status: 404, note: "path" });
      return json(404, { error: "not found", hint: "只提供 /query（/ 是自检页）" });
    }

    if (req.method !== "GET" && req.method !== "HEAD") {
      log({ status: 405, note: "method" });
      return json(405, { error: "method not allowed" }, { allow: "GET, HEAD" });
    }

    /* ---------- UA 检查 ---------- */
    if (!UA_RE.test(ua)) {
      // 浏览器直接打开 /query 时给一句人话，省得以为 Worker 挂了
      if (/mozilla|chrome|safari|edg\//i.test(ua)) {
        log({ status: 403, note: "browser-ua" });
        return new Response("SafeRoom workshop relay.\n这个端点只给 SafeRoom 客户端用，浏览器打不开是正常的。", {
          status: 403,
          headers: { "content-type": "text/plain; charset=utf-8" },
        });
      }
      // 空 UA / curl / python-requests / 扫描器一律拒
      log({ status: 403, note: "bad-ua", ip: req.headers.get("cf-connecting-ip") });
      return json(403, { error: "unexpected user-agent" });
    }

    return handleQuery(req, env, ctx, url, ua, log);
  },
};
