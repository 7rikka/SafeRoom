/**
 * 临时探测脚本：系统测试 Steam IPublishedFileService/QueryFiles 的参数行为。
 *
 * - Key 和代理从本机 settings.json 读，**绝不回显 key**（URL 也不打印）。
 * - 用法：node scripts/tmp-queryfiles-probe.mjs <group>
 *   group: base | sort | page | tags | search | filetype | child | days | output | extras
 *
 * 只写统计（total / 行数 / 字段数 / 标题样本），用于判断「能不能实现某功能」。
 */
import fs from "node:fs";
import { execFileSync } from "node:child_process";

const cfgPath = `${process.env.APPDATA}/com.saferoom.app/settings.json`;
const cfg = JSON.parse(fs.readFileSync(cfgPath, "utf8"));
const KEY = cfg.steamApiKey;
const PROXY = cfg.proxy;
if (!KEY || !PROXY || !/^[0-9a-f]{32}$/i.test(KEY)) {
  console.error("需要有效的 32 位 steamApiKey 和 proxy（settings.json）");
  process.exit(1);
}

const APP_ID = 550;
const BASE = {
  appid: APP_ID,
  creator_appid: APP_ID,
  query_type: 21,
  numperpage: 100,
  filetype: 0,
  page: 1,
  cache_max_age_seconds: 300,
  return_vote_data: true,
  return_tags: true,
  return_previews: true,
  return_short_description: true,
};

const groups = {
  base: [
    ["baseline", {}],
    ["no appid/creator_appid", { appid: undefined, creator_appid: undefined }],
    ["no appid", { appid: undefined }],
    ["no creator_appid", { creator_appid: undefined }],
  ],
  sort: [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21].map(
    (qt) => [`query_type=${qt}`, { query_type: qt }],
  ),
  page: [
    ["page=1", { page: 1 }],
    ["page=2", { page: 2 }],
    ["page=10", { page: 10 }],
    ["page=1000", { page: 1000 }],
    ["page=1001", { page: 1001 }],
    ["cursor=*", { cursor: "*", page: undefined }],
  ],
  tags: [
    ["tag Co-op", { requiredtags: ["Co-op"] }],
    ["tag Co-op,Survivors any", { requiredtags: ["Co-op", "Survivors"], match_all_tags: false }],
    ["tag Co-op,Survivors all", { requiredtags: ["Co-op", "Survivors"], match_all_tags: true }],
    ["tag Maps (L4D2 不存在)", { requiredtags: ["Maps"] }],
    ["exclude Sounds", { excludedtags: ["Sounds"] }],
    ["exclude Sounds,UI", { excludedtags: ["Sounds", "UI"] }],
    ["req Co-op + excl Sounds", { requiredtags: ["Co-op"], excludedtags: ["Sounds"] }],
    ["match_all_tags=true 无 requiredtags", { match_all_tags: true }],
  ],
  search: [
    ["search zombie", { query_type: 12, search_text: "zombie" }],
    ["search 中文", { query_type: 12, search_text: "寂静岭" }],
    ["search zombie + tag Co-op", { query_type: 12, search_text: "zombie", requiredtags: ["Co-op"] }],
    ["search + sort=21 (被强制 12?)", { query_type: 21, search_text: "zombie" }],
    ["search 100 字", { query_type: 12, search_text: "zombie ".repeat(15).trim() }],
  ],
  filetype: [0, 1, 2, 3, 4, 5, 10, 11, 12, 13, 15, 18, 19, 20].map((ft) => [
    `filetype=${ft}`,
    { filetype: ft },
  ]),
  child: [
    ["child=2927240371 (合集)", { child_publishedfileid: "2927240371" }],
    ["child=2927231410 (物品)", { child_publishedfileid: "2927231410" }],
  ],
  days: [
    ["qt=3 days=1", { query_type: 3, days: 1 }],
    ["qt=3 days=7", { query_type: 3, days: 7 }],
    ["qt=3 days=30", { query_type: 3, days: 30 }],
    ["qt=3 days=365", { query_type: 3, days: 365 }],
    ["qt=3 days=7 recent_only", { query_type: 3, days: 7, include_recent_votes_only: true }],
    ["qt=21 days=7", { query_type: 21, days: 7 }],
  ],
  output: [
    ["baseline fields", {}],
    ["totalonly", { totalonly: true }],
    ["ids_only", { ids_only: true }],
    ["no return_*", { return_vote_data: false, return_tags: false, return_previews: false, return_short_description: false }],
    ["return_children", { return_children: true }],
    ["return_kv_tags", { return_kv_tags: true }],
    ["return_metadata", { return_metadata: true }],
    ["return_playtime_stats=7", { return_playtime_stats: 7 }],
    ["return_for_sale_data", { return_for_sale_data: true }],
    ["language=7", { language: 7 }],
  ],
  combo: [
    ["totalonly + tag Co-op", { totalonly: true, requiredtags: ["Co-op"] }],
    ["totalonly + search zombie", { totalonly: true, query_type: 12, search_text: "zombie" }],
    ["ids_only + tag Co-op", { ids_only: true, requiredtags: ["Co-op"] }],
    ["search zombie + exclude Sounds", { query_type: 12, search_text: "zombie", excludedtags: ["Sounds"] }],
    ["qt=19 (inappropriate rating)", { query_type: 19 }],
    ["qt=6 (num reports)", { query_type: 6 }],
    ["qt=4 (friends favorited)", { query_type: 4 }],
  ],
  extras: [
    ["required_flags=0", { required_flags: "0" }],
    ["required_flags=8", { required_flags: "8" }],
    ["omitted_flags=8", { omitted_flags: "8" }],
    ["required_kv_tags=[{key:x,value:y}]", { required_kv_tags: [{ key: "x", value: "y" }] }],
    ["numperpage=1", { numperpage: 1 }],
    ["numperpage=200", { numperpage: 200 }],
    ["numperpage=500", { numperpage: 500 }],
  ],
};

const groupName = process.argv[2] || "base";
const cases = groups[groupName];
if (!cases) {
  console.error(`未知分组 ${groupName}，可选：${Object.keys(groups).join(" | ")}`);
  process.exit(1);
}

function probe(label, overrides) {
  const input = {};
  for (const [k, v] of Object.entries({ ...BASE, ...overrides })) {
    if (v !== undefined) input[k] = v;
  }
  const url = new URL("https://api.steampowered.com/IPublishedFileService/QueryFiles/v1/");
  url.searchParams.set("key", KEY);
  url.searchParams.set("input_json", JSON.stringify(input));

  let text;
  try {
    text = execFileSync(
      "curl",
      ["-sS", "--max-time", "30", "-x", `http://${PROXY}`, url.toString()],
      { encoding: "utf8", maxBuffer: 32 * 1024 * 1024 },
    );
  } catch (err) {
    // 只回状态码类信息，绝不打印拼好的 URL（里面有 key）
    return { label, error: `curl 失败(code=${err.status ?? "?"})` };
  }

  let json;
  try {
    json = JSON.parse(text);
  } catch {
    return { label, error: `非 JSON：${text.slice(0, 60).replace(/[0-9a-f]{32}/gi, "***")}` };
  }
  const resp = json.response ?? {};
  const rows = Array.isArray(resp.publishedfiledetails) ? resp.publishedfiledetails : [];
  const fields = rows[0] ? Object.keys(rows[0]).length : 0;
  const sample = rows[0]?.title ? String(rows[0].title).slice(0, 40) : "";
  return {
    label,
    total: resp.total ?? null,
    rows: rows.length,
    fields,
    sample,
    nextCursor: resp.next_cursor ?? null,
    error: json.error ?? null,
    rawKeys: rows[0] ? Object.keys(rows[0]) : [],
  };
}

for (const [label, overrides] of cases) {
  const r = probe(label, overrides);
  if (r.error) {
    console.log(`${r.label.padEnd(34)} ERROR ${r.error}`);
    continue;
  }
  const extra = r.nextCursor ? ` cursor=${r.nextCursor}` : "";
  console.log(
    `${r.label.padEnd(34)} total=${String(r.total).padStart(6)} rows=${String(r.rows).padStart(3)} fields=${String(r.fields).padStart(2)}${extra} ${r.sample}`,
  );
  if (groupName === "output" && r.rawKeys.length) {
    console.log(`  keys: ${r.rawKeys.join(",")}`);
  }
}
