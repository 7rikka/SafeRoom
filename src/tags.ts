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
  // 部分旧接口/作者标签写成连写形式，同样按「单人」显示
  Singleplayer: "单人",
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
  // 武器细分：工坊把枪按大类挂了标签，不翻的话标签列是半屏英文
  Rifle: "步枪",
  Pistol: "手枪",
  Shotgun: "霰弹枪",
  SMG: "冲锋枪",
  Sniper: "狙击枪",
  "Grenade Launcher": "榴弹发射器",
  M60: "M60 机枪",
  Throwable: "投掷物",
  // 感染者
  "Special Infected": "特殊感染者",
  "Common Infected": "普通感染者",
  Tank: "坦克",
  Witch: "女巫",
  Hunter: "猎人",
  Smoker: "烟鬼",
  Boomer: "呕吐者",
  Charger: "冲撞者",
  Jockey: "骑师",
  Spitter: "吐酸者",
  // 幸存者（作者的「替换某个角色」标签）
  Zoey: "佐伊",
  Louis: "路易斯",
  Francis: "弗朗西斯",
  Bill: "比尔",
  Nick: "尼克",
  Coach: "教练",
  Ellis: "埃利斯",
  Rochelle: "罗谢尔",
  // 其它
  Other: "其它",
  // 工坊把它们放在两个不同的分组里（`Other` 属于物品，`Miscellaneous` 属于游戏内容），
  // 是两条独立的标签；都译成「其它」会让同一个 MOD 上并排出现两个一模一样的标签。
  Miscellaneous: "杂项",
  Fun: "趣味",
  Music: "音乐",
  Server: "服务器",
  Tools: "工具",
  Addon: "插件",
};

/**
 * L4D2 工坊可用于筛选的全部标签（2026-12-02 从 Steam 工坊页官方 tag 配置提取，
 * 再用 `QueryFiles` 的 `totalonly` 逐个实测：去掉 0 条和被 Steam 忽略的之后共 50 个）。
 *
 * 这里只收**真标签**：`TAG_ZH` 里的 `Campaign` / `Map` / `Sound` 那些是显示别名，
 * 拿去 `requiredtags` 筛会得到 0 条，不能混进来。
 */
export interface WorkshopTagGroup {
  /** Steam 原文分组名（面板里放在 title 里，鼠标悬停时显示） */
  en: string;
  /** 界面上显示的中文分组名 */
  label: string;
  /** Steam 返回的精确英文名（区分大小写），顺序对齐 Steam 工坊页面 */
  tags: string[];
}

export const WORKSHOP_TAG_GROUPS: WorkshopTagGroup[] = [
  {
    en: "Survivors",
    label: "幸存者",
    tags: [
      "Survivors", "Bill", "Francis", "Louis", "Zoey",
      "Coach", "Ellis", "Nick", "Rochelle",
    ],
  },
  {
    en: "Infected",
    label: "感染者",
    tags: [
      "Common Infected", "Special Infected", "Boomer", "Charger", "Hunter",
      "Jockey", "Smoker", "Spitter", "Tank", "Witch",
    ],
  },
  {
    en: "Game Content",
    label: "游戏内容",
    tags: [
      "Campaigns", "Weapons", "Items", "Sounds", "Scripts",
      "UI", "Miscellaneous", "Models", "Textures",
    ],
  },
  {
    en: "Game Modes",
    label: "游戏模式",
    tags: [
      "Single Player", "Co-op", "Versus", "Scavenge",
      "Survival", "Realism", "Realism Versus", "Mutations",
    ],
  },
  {
    en: "Weapons",
    label: "武器",
    tags: [
      "Grenade Launcher", "M60", "Melee", "Pistol",
      "Rifle", "Shotgun", "SMG", "Sniper", "Throwable",
    ],
  },
  {
    en: "Items",
    label: "物品",
    tags: ["Adrenaline", "Defibrillator", "Medkit", "Pills", "Other"],
  },
];

/** 全部可选标签的扁平列表，界面上用来显示总数 */
export const WORKSHOP_TAGS: string[] = WORKSHOP_TAG_GROUPS.flatMap((group) => group.tags);

/**
 * 本地导入时后端打上的标签（和 `src-tauri/src/import.rs` 的 `IMPORT_TAG` 必须一致）。
 *
 * 它混在内容标签里会显得莫名其妙——「本地导入」说的是来源，和 WORKSHOP 同级，
 * 所以界面上单独当来源标签显示，不再列进标签列。
 */
export const IMPORT_TAG = "本地导入";

/** 质检判「装了不生效」时打的红标，界面上永远排在最左边 */
export const INVALID_TAG = "无效";

/**
 * 这个 MOD 是否被质检判为「无效」。
 *
 * 只看质检结论：`valid` 是「vpk 头能不能解析」，一个打不开的包和「打开了一看
 * 全是说明文件」是两回事，后者才是这里说的无效。没质检过（`qc` 为 null）不算。
 */
export function isQcInvalid(mod: { qc?: { verdict?: string } | null } | null | undefined): boolean {
  return mod?.qc?.verdict === "invalid";
}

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
  "步枪",
  "手枪",
  "霰弹枪",
  "冲锋枪",
  "狙击枪",
  "榴弹发射器",
  "投掷物",
  "近战武器",
  "特殊感染者",
  "普通感染者",
  "模型",
  "贴图",
  "音效",
  "脚本",
  "界面",
  "界面 HUD",
];

/**
 * 内容标签（按 vpk 内的文件结构算出来的那套）的中英对照。
 *
 * 这套标签**以中文为键**（后端直接产出中文），所以方向和老表相反：
 * 界面选「原文」时把它翻成英文。没收录的原样显示。
 */
export const CONTENT_TAG_EN: Record<string, string> = {
  地图: "Map",
  战役脚本: "Campaign Scripts",
  幸存者模型: "Survivor Models",
  感染者模型: "Infected Models",
  武器模型: "Weapon Models",
  场景模型: "Prop Models",
  模型: "Models",
  幸存者贴图: "Survivor Textures",
  感染者贴图: "Infected Textures",
  武器贴图: "Weapon Textures",
  模型贴图: "Model Textures",
  "界面 HUD": "UI / HUD",
  喷漆: "Spray",
  粒子特效: "Particles",
  材质贴图: "Textures",
  音乐: "Music",
  音效: "Sounds",
  玩法脚本: "VScript",
  数值调整: "Gameplay Tweaks",
  字幕文本: "Captions",
  角色语音: "Voice Lines",
  配置: "Config",
  SourceMod插件: "SourceMod Plugin",
  SourceMod插件源码: "SourceMod Plugin Source",
  // 「人物 · 教练」这类精细标签：只翻前面的类别，名字（教练 / Charger / AK-47）已经是可读的了
  人物: "Survivor",
  特感: "Special Infected",
  武器: "Weapon",
  物品: "Item",
};

/**
 * 标签分类表：把标签按「这是什么内容」归组，筛选浮层里按组分层显示。
 *
 * 归类键用的是**中文名**：工坊 tag 是英文枚举（`Sounds`），内容 tag 直接就是中文
 * （`音效`），两边都先翻成中文再归类，同一个词自然落进同一组。
 * 组内顺序 = 本表顺序，不随数量变化，位置稳定。
 */
export interface TagCategory {
  key: string;
  zh: string;
  en: string;
}

export const TAG_CATEGORIES: TagCategory[] = [
  { key: "mode", zh: "玩法模式", en: "Game Modes" },
  { key: "map", zh: "地图", en: "Maps" },
  { key: "model", zh: "模型", en: "Models" },
  { key: "texture", zh: "贴图", en: "Textures" },
  { key: "audio", zh: "音频", en: "Audio" },
  { key: "ui", zh: "界面", en: "Interface" },
  { key: "effect", zh: "特效", en: "Effects" },
  { key: "gameplay", zh: "玩法", en: "Gameplay" },
  { key: "firearm", zh: "枪械", en: "Firearms" },
  { key: "melee", zh: "近战武器", en: "Melee" },
  { key: "infected", zh: "感染者", en: "Infected" },
  { key: "role", zh: "角色", en: "Survivors" },
  { key: "item", zh: "物品", en: "Items" },
  { key: "sourcemod", zh: "SourceMod插件", en: "SourceMod Plugin" },
  { key: "other", zh: "其它", en: "Other" },
];

/** 精细标签 `武器 · xxx` 里属于近战武器的显示名（与后端 `content_tags.rs` 的 SUBJECTS 保持一致） */
const MELEE_WEAPONS = [
  "电锯",
  "撬棍",
  "高尔夫球杆",
  "警棍",
  "草叉",
  "武士刀",
  "砍刀",
  "铁锹",
  "棒球棍",
  "板球棍",
  "平底锅",
  "吉他",
  "小刀",
  "斧头",
];

/** 每个分类包含哪些标签（中文名） */
const CATEGORY_MEMBERS: Record<string, string[]> = {
  mode: ["战役", "对抗", "生存", "清道夫", "写实对抗", "写实模式", "合作", "单人", "突变模式"],
  map: ["地图"],
  model: ["模型", "场景模型", "幸存者模型", "感染者模型", "武器模型", "动作"],
  texture: ["贴图", "模型贴图", "材质贴图", "幸存者贴图", "感染者贴图", "武器贴图"],
  audio: ["音效", "音乐", "角色语音"],
  ui: ["界面", "界面 HUD", "字幕文本"],
  effect: ["粒子特效", "喷漆"],
  gameplay: ["脚本", "玩法脚本", "战役脚本", "数值调整", "配置"],
  firearm: [
    "武器",
    "步枪",
    "手枪",
    "霰弹枪",
    "冲锋枪",
    "狙击枪",
    "榴弹发射器",
    "M60 机枪",
    "投掷物",
  ],
  melee: ["近战武器", ...MELEE_WEAPONS],

  infected: [
    "特殊感染者",
    "普通感染者",
    "坦克",
    "女巫",
    "猎人",
    "烟鬼",
    "呕吐者",
    "冲撞者",
    "骑师",
    "吐酸者",
  ],
  role: [
    "角色",
    "佐伊",
    "路易斯",
    "弗朗西斯",
    "比尔",
    "尼克",
    "教练",
    "埃利斯",
    "罗谢尔",
  ],
  item: ["物品", "医疗包", "除颤器", "肾上腺素", "止痛药"],
  sourcemod: ["SourceMod插件", "SourceMod插件源码"],
  other: ["其它", "杂项", "趣味", "服务器", "工具", "插件"],
};

/**
 * 精细标签（`特感 · Charger`）按前缀归类。
 *
 * 前缀本身就是类别，按「 · 」取前缀即可（精细标签一律单人）。
 * `武器 · xxx` 需要再按名字细分：近战武器（`武器 · 警棍`）归「近战武器」，
 * 其余归「枪械」。
 */
const SUBJECT_CATEGORY: Record<string, string> = {
  人物: "role",
  特感: "infected",
  物品: "item",
};

/** 标签（中文名）→ 分类 key；认不出来归「其它」 */
export function categoryKeyOf(zhLabel: string): string {
  const at = zhLabel.indexOf(" · ");
  if (at > 0) {
    const prefix = zhLabel.slice(0, at);
    if (prefix === "武器") {
      return MELEE_WEAPONS.includes(zhLabel.slice(at + 3)) ? "melee" : "firearm";
    }
    const key = SUBJECT_CATEGORY[prefix];
    if (key) return key;
  }
  for (const [key, members] of Object.entries(CATEGORY_MEMBERS)) {
    if (members.includes(zhLabel)) return key;
  }
  return "other";
}

export function translateTag(tag: string, lang: "zh" | "en"): string {
  if (lang === "en") {
    const mapped = CONTENT_TAG_EN[tag];
    if (mapped) return mapped;
    // `武器 · AK-47`：拆开只翻类别，名字原样保留
    const at = tag.indexOf(" · ");
    if (at > 0) {
      const kind = CONTENT_TAG_EN[tag.slice(0, at)];
      if (kind) return `${kind} · ${tag.slice(at + 3)}`;
    }
    return tag;
  }
  return TAG_ZH[tag] ?? TAG_ZH[normalizeKey(tag)] ?? tag;
}

/**
 * 工坊标签面板里的显示名覆盖（只影响筛选面板，不影响列表里的内容标签）。
 *
 * `Survivors` 在内容标签那套里译作「角色」（它是一个分类名），但在工坊自己的
 * 分组里，它是「幸存者」这一栏的总标签，和同组的 Bill / Zoey 并列着写成「角色」
 * 反而看不懂。面板里按分组名显示，分组标题和总标签才是一回事。
 */
const WORKSHOP_TAG_LABEL: Record<string, string> = {
  Survivors: "幸存者",
  // 特感在工坊里玩家一律按英文原名认（Boomer / Charger …），
  // 中文译名（呕吐者 / 冲撞者）反而对不上号，筛选面板里直接用原名
  Boomer: "Boomer",
  Charger: "Charger",
  Hunter: "Hunter",
  Jockey: "Jockey",
  Smoker: "Smoker",
  Spitter: "Spitter",
  Tank: "Tank",
  Witch: "Witch",
};

/** 工坊标签面板里那一行文字：先查面板专用覆盖，其余走通用翻译 */
export function workshopTagLabel(tag: string): string {
  return WORKSHOP_TAG_LABEL[tag] ?? translateTag(tag, "zh");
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

/** 一条要渲染的标签：`raw` 只用来做 key 和 title，`label` 是界面上的字 */
export interface LabeledTag {
  raw: string;
  label: string;
}

/** 精细标签的类别前缀（`人物 · 教练` 的 `人物`） */
const SUBJECT_PREFIXES_ZH = ["武器", "人物", "特感", "物品"];
const SUBJECT_PREFIXES_EN = ["Weapon", "Survivor", "Special Infected", "Item"];

/**
 * 精细标签去掉类别前缀：`武器 · 手枪` → `手枪`，`特感 · Charger` → `Charger`。
 *
 * 卡片/表格/详情里的标签都是并排的 chip，`武器 · ` 这种前缀重复且占地方；
 * 筛选浮层有分类标题，同样不需要它。原始名仍留在 `raw` 里供悬停查看。
 */
function bareSubject(label: string): string {
  const at = label.indexOf(" · ");
  if (at <= 0) return label;
  const prefix = label.slice(0, at);
  if (!SUBJECT_PREFIXES_ZH.includes(prefix) && !SUBJECT_PREFIXES_EN.includes(prefix)) {
    return label;
  }
  return label.slice(at + 3);
}

/**
 * 一列原始标签 → `{ raw, label }`，译名相同的合并成一条。
 *
 * 光把英文枚举翻成中文还不够：工坊里本来就有几条不同名、翻过来却同名的标签
 * （`Sound` / `Sounds`、`Campaign` / `Campaigns`），作者也可能把意思一样的都勾上。
 * 逐条渲染就会出现两个一模一样的标签，看着像 bug。合并时把原始名拼进 `raw`，
 * 悬停仍能看出它原本是哪几条。
 */
export function labeledTags(tags: string[], lang: "zh" | "en"): LabeledTag[] {
  const raws = new Map<string, string[]>();
  for (const tag of tags) {
    const label = bareSubject(translateTag(tag, lang));
    const list = raws.get(label);
    if (list) {
      if (!list.includes(tag)) list.push(tag);
    } else {
      raws.set(label, [tag]);
    }
  }
  return [...raws].map(([label, list]) => ({ raw: list.join(" / "), label }));
}

/**
 * 工坊页右侧标签的**分组标题**中英对照（`workshopTagsTitle`）。
 *
 * Steam 的简体中文页面只翻了 `Game Content` / `Game Modes` 这两条通用标题，
 * 游戏自己的分栏（`Infected` / `Weapons` / `Items` …）永远是英文，只能自己补。
 * 认不出的原样显示——宁可留英文，也别塞一个猜出来的词。
 */
export const TAG_GROUP_ZH: Record<string, string> = {
  "Game Content": "游戏内容",
  "Game Modes": "游戏模式",
  Infected: "感染者",
  Survivors: "幸存者",
  Weapons: "武器",
  Items: "物品",
  Maps: "地图",
  Media: "媒体",
  Miscellaneous: "杂项",
  Other: "其它",
  Tools: "工具",
};

/** 反向表：网页被抓成中文时（`游戏内容`）在「原文」模式下换回英文 */
const TAG_GROUP_EN: Record<string, string> = {};
for (const [en, zh] of Object.entries(TAG_GROUP_ZH)) {
  // 多个英文共用一个中文时保留先出现的（表里 `Maps` 在前），避免来回翻不稳定
  if (!(zh in TAG_GROUP_EN)) TAG_GROUP_EN[zh] = en;
}

/** 分组标题按设置里的标签语言显示，和标签本身保持一致 */
export function translateTagGroup(label: string, lang: "zh" | "en"): string {
  return lang === "en"
    ? TAG_GROUP_EN[label] ?? label
    : TAG_GROUP_ZH[label] ?? label;
}

/** 常用标签排前面，其余按长度/字典序，界面更整齐 */
export function sortTags(tags: string[]): string[] {
  // 精细标签（`武器 · AK-47`）永远排最前：认出「这是哪把枪」比「这是个武器包」有用得多
  const detailed = (tag: string) => tag.includes(" · ");
  return [...tags].sort((a, b) => {
    if (detailed(a) !== detailed(b)) return detailed(a) ? -1 : 1;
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
