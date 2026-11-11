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
 * 服务器给的 map 可能大小写混着、个别地方还带 `.bsp`，统一归一化后再查表。
 */
export function officialMapOf(map: string): OfficialMap | null {
  return INDEX.get(normalizeMapName(map)) ?? null;
}
