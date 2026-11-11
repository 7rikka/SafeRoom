/**
 * 创意工坊标签的中英对照。
 *
 * L4D2 工坊的 tag 是固定的英文枚举（Campaigns / Versus / ...），
 * 这里只翻译「常见且有确定含义」的那些；没收录的原样显示，
 * 避免瞎翻把作者自定义的标签也改坏。
 */

export const TAG_ZH: Record<string, string> = {
  // 玩法模式
  Campaigns: "战役",
  Campaign: "战役",
  Versus: "对抗",
  Survival: "生存",
  Scavenge: "清道夫",
  "Realism Versus": "写实对抗",
  Realism: "写实模式",
  "Co-op": "合作",
  "Single Player": "单人",
  Mutations: "突变模式",
  ScavengeMode: "清道夫",
  // 内容类型
  Maps: "地图",
  Map: "地图",
  Scripts: "脚本",
  Survivors: "角色",
  Survivor: "角色",
  Sounds: "音效",
  Sound: "音效",
  Models: "模型",
  Model: "模型",
  Textures: "贴图",
  Texture: "贴图",
  Weapons: "武器",
  Weapon: "武器",
  Melee: "近战武器",
  UI: "界面",
  HUD: "界面 HUD",
  Animations: "动作",
  Particles: "粒子特效",
  Sprays: "喷漆",
  Spray: "喷漆",
  Items: "物品",
  Item: "物品",
  // 医疗道具（L4D2 工坊里的细分）
  Adrenaline: "肾上腺素",
  Defibrillator: "除颤器",
  Medkit: "医疗包",
  Pills: "止痛药",
  // 其它
  Other: "其它",
  Fun: "趣味",
  Music: "音乐",
  Server: "服务器",
  Tools: "工具",
  Addon: "插件",
};

/**
 * 本地导入时后端打上的标签（和 `src-tauri/src/import.rs` 的 `IMPORT_TAG` 必须一致）。
 *
 * 它混在内容标签里会显得莫名其妙——「本地导入」说的是来源，和 WORKSHOP 同级，
 * 所以界面上单独当来源标签显示，不再列进标签列。
 */
export const IMPORT_TAG = "本地导入";

/** 常见标签的展示顺序权重（越小的排前面） */
const PRIORITY = [
  "战役",
  "对抗",
  "生存",
  "清道夫",
  "写实模式",
  "写实对抗",
  "合作",
  "单人",
  "突变模式",
  "地图",
  "角色",
  "武器",
  "近战武器",
  "模型",
  "贴图",
  "音效",
  "脚本",
  "界面",
  "界面 HUD",
];

export function translateTag(tag: string, lang: "zh" | "en"): string {
  if (lang === "en") return tag;
  return TAG_ZH[tag] ?? TAG_ZH[normalizeKey(tag)] ?? tag;
}

export function translateTags(tags: string[], lang: "zh" | "en"): string[] {
  const seen = new Set<string>();
  const out: string[] = [];
  for (const tag of tags) {
    const text = translateTag(tag, lang);
    if (!seen.has(text)) {
      seen.add(text);
      out.push(text);
    }
  }
  return sortTags(out);
}

/** 常用标签排前面，其余按长度/字典序，界面更整齐 */
export function sortTags(tags: string[]): string[] {
  return [...tags].sort((a, b) => {
    const ai = PRIORITY.indexOf(a);
    const bi = PRIORITY.indexOf(b);
    if (ai !== -1 || bi !== -1) {
      return (ai === -1 ? 999 : ai) - (bi === -1 ? 999 : bi);
    }
    return a.localeCompare(b, "zh-CN");
  });
}

/** 大小写 / 空格 / 下划线的轻微差异也当作同一个标签 */
function normalizeKey(raw: string): string {
  const key = raw.trim();
  const direct = Object.keys(TAG_ZH).find(
    (k) => k.toLowerCase() === key.toLowerCase(),
  );
  return direct ?? key;
}
