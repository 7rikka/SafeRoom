/**
 * L4D2 官方战役与地图白名单。
 *
 * 名单来源（两处交叉核对）：
 * - Valve Developer Community「Left 4 Dead 2 · Official maps/campaigns」
 *   https://developer.valvesoftware.com/wiki/Left_4_Dead_2
 * - BisectHosting「How to Change the Default Map on a Left 4 Dead 2 Server」的默认图对照表
 *   （No Mercy 在 wiki 上写成复数 `c8m1_apartments` / `c8m5_rooftops`，游戏文件与服务器
 *    启动参数里是单数，两边都收）
 *
 * 共 14 个战役 57 张图，含 L4D1 移植的 4 个战役（No Mercy / Crash Course / Death Toll /
 * Dead Air / Blood Harvest）和后续 DLC（The Passing / The Sacrifice / Cold Stream /
 * The Last Stand）。
 *
 * 为什么用白名单而不是「前缀像 cXmY_ 就算官方」：
 * `c1m3_pre` 是开发期残留的预发布图，套着官方 c1m3 的壳，却不是死亡中心的正式关卡。
 * 前缀匹配会把它塞进「官方 · 死亡中心」，白名单不会——服务器上跑的第三方图因此也不会
 * 因为撞了官方命名习惯而混进官方分组。
 */

/** 战役编号 → 中文名 */
export const CAMPAIGNS: Record<number, string> = {
  1: "死亡中心",
  2: "黑色狂欢节",
  3: "沼泽激战",
  4: "暴风骤雨",
  5: "教区",
  6: "短暂时刻",
  7: "牺牲",
  8: "毫不留情",
  9: "坠机险途",
  10: "死亡丧钟",
  11: "寂静时分",
  12: "血腥收获",
  13: "刺骨寒溪",
  14: "临死一搏",
};

/** 战役编号 → 该战役的官方地图（数组顺序就是关卡顺序） */
const OFFICIAL_MAPS: Record<number, string[]> = {
  1: ["c1m1_hotel", "c1m2_streets", "c1m3_mall", "c1m4_atrium"],
  2: ["c2m1_highway", "c2m2_fairgrounds", "c2m3_coaster", "c2m4_barns", "c2m5_concert"],
  3: ["c3m1_plankcountry", "c3m2_swamp", "c3m3_shantytown", "c3m4_plantation"],
  4: [
    "c4m1_milltown_a",
    "c4m2_sugarmill_a",
    "c4m3_sugarmill_b",
    "c4m4_milltown_b",
    "c4m5_milltown_escape",
  ],
  5: ["c5m1_waterfront", "c5m2_park", "c5m3_cemetery", "c5m4_quarter", "c5m5_bridge"],
  6: ["c6m1_riverbank", "c6m2_bedlam", "c6m3_port"],
  7: ["c7m1_docks", "c7m2_barge", "c7m3_port"],
  8: ["c8m1_apartment", "c8m2_subway", "c8m3_sewers", "c8m4_interior", "c8m5_rooftop"],
  9: ["c9m1_alleys", "c9m2_lots"],
  10: ["c10m1_caves", "c10m2_drainage", "c10m3_ranchhouse", "c10m4_mainstreet", "c10m5_houseboat"],
  11: ["c11m1_greenhouse", "c11m2_offices", "c11m3_garage", "c11m4_terminal", "c11m5_runway"],
  12: ["c12m1_hilltop", "c12m2_traintunnel", "c12m3_bridge", "c12m4_barn", "c12m5_cornfield"],
  13: ["c13m1_alpinecreek", "c13m2_southpinestream", "c13m3_memorialbridge", "c13m4_cutthroatcreek"],
  14: ["c14m1_junkyard", "c14m2_lighthouse"],
};

/** 同一张图的另一种写法（wiki 复数 / 游戏文件单数）→ 主名 */
const MAP_ALIASES: Record<string, string> = {
  c8m1_apartments: "c8m1_apartment",
  c8m5_rooftops: "c8m5_rooftop",
};

export interface OfficialMap {
  /** 战役编号（1–14） */
  campaign: number;
  /** 关卡序号，从 1 开始 */
  stage: number;
  /** 对应的官方地图名（别名会被换成主名） */
  map: string;
}

const INDEX = new Map<string, OfficialMap>();
for (const [campaign, maps] of Object.entries(OFFICIAL_MAPS)) {
  maps.forEach((map, i) => {
    INDEX.set(map, { campaign: Number(campaign), stage: i + 1, map });
  });
}
for (const [alias, map] of Object.entries(MAP_ALIASES)) {
  const hit = INDEX.get(map);
  if (hit) INDEX.set(alias, { ...hit, map: alias });
}

/**
 * 服务器上报的地图名归一化：去空白、转小写、去 `.bsp`。
 *
 * 大小写不统一是实际存在的（同一张 `c12m1_hilltop` 会被不同的服报成 `C12m1_hilltop`），
 * 不归一化的话地图下拉里会并排出现两个选项、各带各的台数，白名单查找也会漏。
 */
export function normalizeMapName(map: string): string {
  return map.trim().toLowerCase().replace(/\.bsp$/, "");
}

/**
 * 服务器上报的地图名 → 官方地图信息；不是官方图就返回 null。
 *
 * 服务器给的 map 可能大小写混着、个别地方还带 `.bsp`，统一归一化后再查表；
 * 查不到再看是不是「战役名 + 数字」那种写法（见 `parseCampaignLabel`）。
 */
export function officialMapOf(map: string): OfficialMap | null {
  const key = normalizeMapName(map);
  return INDEX.get(key) ?? parseCampaignLabel(key) ?? null;
}

/** 战役英文名 → 编号（中文名在 `CAMPAIGNS` 里，两套都认） */
const CAMPAIGNS_EN: Record<number, string> = {
  1: "Dead Center",
  2: "Dark Carnival",
  3: "Swamp Fever",
  4: "Hard Rain",
  5: "The Parish",
  6: "The Passing",
  7: "The Sacrifice",
  8: "No Mercy",
  9: "Crash Course",
  10: "Death Toll",
  11: "Dead Air",
  12: "Blood Harvest",
  13: "Cold Stream",
  14: "The Last Stand",
};

const CAMPAIGN_BY_NAME = new Map<string, number>();
for (const [id, name] of Object.entries(CAMPAIGNS)) {
  CAMPAIGN_BY_NAME.set(name, Number(id));
}
for (const [id, name] of Object.entries(CAMPAIGNS_EN)) {
  CAMPAIGN_BY_NAME.set(name.toLowerCase(), Number(id));
}
// 同一个战役在服务器上被译成了不止一种写法的，都收进来（只能是一对一，别乱加）
CAMPAIGN_BY_NAME.set("静寂时分", 11);

/**
 * 「战役名 + 数字」形式的地图 → 官方地图。
 *
 * 有些服务器 / 地图包上报的不是 `c5m2_park`，而是战役名加第几关。实际见到过的写法：
 *
 * - `教区 2/5`、`教区 2`
 * - `黑色狂欢节 [1/5]`、`黑色狂欢节[1]`（方括号是地图包作者随手敲的）
 * - `黑色狂欢节 [1:高速公路]`、`死亡中心[1:旅馆]`（后面还跟了地图中文名）
 * - `静寂时分[1:花房]`（「寂静时分」的另一种译名）
 * - `沼泽激战 [沼泽]`（只有战役名 + 关卡中文名，没有序号，见 `matchCampaignMapName`）
 * - `沼泽激战 [沼泽] 2/4`（名字和序号都写了，顺序还不固定）
 *
 * 这些在 `cXmY_xxx` 的白名单里查不到，会被归进「第三方地图」，于是「只看官方图」的
 * 筛选、按战役分组、按图筛选全都漏掉它。
 *
 * 只认最后那个数字（也就是「第几关」），`/5` 是作者写的总数，不参与定位；
 * 名字必须能对上 14 个战役之一，其它「xxx 2」形式的字符串照样返回 null，
 * 不会被误认成官方图。
 */
export function parseCampaignLabel(map: string): OfficialMap | null {
  // 方括号、全角冒号这些包装先削掉，剩下的才是「名字 + 数字」
  const text = map
    .replace(/[[\]【】]/g, " ")
    .replace(/\s+/g, " ")
    .trim();
  const m = text.match(
    /^(.*?)[\s:：\-_]*(\d{1,2})(?:\s*\/\s*\d{1,2})?(?:\s*[:：][\s\S]*)?$/,
  );
  // 没有序号、只有地图名的写法（`黑色狂欢节 [高速公路]`）走另一条路
  if (!m) return matchCampaignMapName(text);
  const name = m[1].trim();
  const campaign = CAMPAIGN_BY_NAME.get(name) ?? CAMPAIGN_BY_NAME.get(name.replace(/\s+/g, " "));
  // 序号前面那段不是战役名，说明名字里还裹着关卡名（`沼泽激战 沼泽 2/4`）：
  // 交给按关卡名查的那条路，别在这里直接判死
  if (!campaign) return matchCampaignMapName(text);
  const maps = OFFICIAL_MAPS[campaign] ?? [];
  const stage = Number(m[2]);
  if (stage < 1 || stage > maps.length) return null;
  return { campaign, stage, map: maps[stage - 1] };
}

/**
 * 战役 → 关卡中文名 → 关卡序号。
 *
 * 服务器上报里真的见过、并且能和数字写法对上的名字才收：`黑色狂欢节 [1:高速公路]`
 * 与 `黑色狂欢节 [高速公路]` 是同一张图，前者给了序号，后者只能靠这张表。
 * **没见过的名字一律不猜**——猜错会把第三方图塞进官方分组，比留在「第三方地图」里
 * 糟糕得多。
 *
 * 名字取自官方简体中文版的章节名。同名但不是同一关的（暴风骤雨的「糖厂」「密尔镇」
 * 各出现两次）干脆不收：一个键只能指一个序号，指错了等于把服务器挂到错的图上。
 */
const MAP_NAMES_ZH: Record<number, Record<string, number>> = {
  1: { 旅馆: 1, 街道: 2, 购物中心: 3, 中庭: 4 },
  2: { 高速公路: 1, 游乐场: 2, 过山车: 3, 谷仓: 4, 音乐会: 5, 演唱会: 5 },
  // 「沼泽」是 c3m2 的关卡名，不是「沼泽激战」这个战役名的一部分——
  // 服务器上报的 `沼泽激战 [沼泽]` 就是这种写法
  3: { 乡村: 1, 沼泽乡村: 1, 沼泽: 2, 贫民窟: 3, 种植园: 4 },
  5: { 河岸: 1, 公园: 2, 墓地: 3, 法国区: 4, 大桥: 5 },
  6: { 河畔: 1, 港口: 3 },
  7: { 码头: 1, 驳船: 2, 港口: 3 },
  8: { 公寓: 1, 地铁: 2, 下水道: 3, 内部: 4, 屋顶: 5 },
  9: { 小巷: 1, 停车场: 2 },
  10: { 洞穴: 1, 排水沟: 2, 牧场: 3, 大街: 4, 船屋: 5 },
  11: { 花房: 1, 办公室: 2, 车库: 3, 航站楼: 4, 跑道: 5 },
  12: { 山顶: 1, 火车隧道: 2, 隧道: 2, 桥: 3, 谷仓: 4, 玉米地: 5 },
  14: { 废车场: 1, 灯塔: 2 },
};

/**
 * 把「关卡名（可能还跟着序号）」定位到某一关。
 *
 * 号码有时候写在名字后面（`沼泽 2/4`），有时候用冒号隔开（`高速公路:2`），
 * 都先剥掉再查表——但剥不出已知名字就不算数，宁可返回 null。
 */
function stageFromName(campaign: number, rest: string): number | null {
  const table = MAP_NAMES_ZH[campaign];
  if (!table) return null;
  const key = rest.trim();
  const direct = table[key];
  if (direct) return direct;
  const head = key.split(/[:：]/)[0].trim();
  if (head !== key && table[head]) return table[head];
  // 末尾的「2」「2/4」是关卡序号，不是名字的一部分
  const bare = key.replace(/\s*\d{1,2}\s*(?:\/\s*\d{1,2})?\s*$/, "").trim();
  if (bare && bare !== key && table[bare]) return table[bare];
  return null;
}

/**
 * 「战役名 + 关卡中文名」但不带序号的形式（`黑色狂欢节 [高速公路]`、
 * `沼泽激战 [沼泽]`）。
 *
 * 名字要整段命中才能定位，`死亡丧钟 [白嫖公路]` 这种借用官方战役名的自制图
 * 会因为查不到名字而返回 null——宁可留在第三方，也不硬塞进官方分组。
 */
function matchCampaignMapName(text: string): OfficialMap | null {
  const entries = [...CAMPAIGN_BY_NAME.entries()].sort((a, b) => b[0].length - a[0].length);
  for (const [name, campaign] of entries) {
    if (!text.toLowerCase().startsWith(name.toLowerCase())) continue;
    const rest = text.slice(name.length).replace(/^[\s:：\-_]+/, "").trim();
    if (!rest) continue;
    const stage = stageFromName(campaign, rest);
    if (!stage) continue;
    const maps = OFFICIAL_MAPS[campaign] ?? [];
    if (stage < 1 || stage > maps.length) continue;
    return { campaign, stage, map: maps[stage - 1] };
  }
  return null;
}
