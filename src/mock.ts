import type {
  AuthorEntry,
  AuthorFillResult,
  AudioInfo,
  BrowseItem,
  BrowsePage,
  CacheReport,
  CdnJobState,
  CdnNode,
  CdnStatus,
  Bootstrap,
  ConfigBundleExport,
  ConfigBundleFile,
  ConfigBundleImport,
  ConfigBundleInspect,
  ConflictJobState,
  DebugLogLine,
  DownloadTask,
  DownloadStrategy,
  CloseBehavior,
  CoverFitMode,
  CoverFitSlot,
  DroppedFile,
  EnqueueResult,
  FavoriteItem,
  GroupsFile,
  ImportReport,
  OrganizeLocalReport,
  GameLocation,
  InstallMode,
  InstallResult,
  LaunchReport,
  SteamLaunchOptionsSync,
  AccelStatus,
  ProxyMode,
  DownloadEgress,
  SteamPresence,
  SteamSubscribedMod,
  SteamSubscriptions,
  Library,
  LibraryPayload,
  ListItem,
  MigrateOutcome,
  MigratePlan,
  ModAnalysis,
  ModDetail,
  ModEntry,
  RequiredItem,
  ModList,
  QcItem,
  QcReport,
  QcSummary,
  WeaponReport,
  ScriptPair,
  ScriptDiffTarget,
  ItemCatalog,
  ItemDetail,
  WeaponSound,
  ModMetaView,
  PerfSnapshot,
  NetCheckItem,
  NetCheckReport,
  NetCost,
  NetKindStat,
  NetStats,
  MetaNormalizeReport,
  ModUpdate,
  ProbeResult,
  ScanResult,
  Sha1Result,
  ServerDetail,
  ServerFilters,
  ServerInfo,
  ServerBlockRule,
  Settings,
  RequestMode,
  SprayResult,
  SprayPlan,
  SprayPlanItem,
  SprayStageResult,
  UpdateCheck,
  UpdateLineProbe,
  UpdatePrefs,
  ToggleReport,
  VpkEntryView,
  VpkSummary,
  VtfInfo,
  VtfPreview,
  VtfSource,
  VerifyReport,
  VanillaEntry,
  VanillaPage,
  PhonemeId,
  SoundCacheAnalysis,
  SoundCacheDialogue,
  SoundCacheEntryExtra,
  SoundCacheResult,
  CharacterCatalog,
  CharacterPage,
  CharacterRefContext,
  CharacterResource,
  VerifyJobState,
  WorkshopCollection,
  WorkshopItem,
  WorkshopLookup,
} from "./types";
import {
  DEFAULT_WORKSHOP_RELAY,
  REQUEST_MODE_ANONYMOUS,
  REQUEST_MODE_OWN_KEY,
  WORKSHOP_RELAY_DIRECT,
} from "./types";
import { basename, vpkVersionBase } from "./utils";

/**
 * 纯前端预览模式（`npm run dev` 直接开浏览器、没有 Tauri 运行时）下的假数据。
 * 这样在没装 Rust 工具链时也能先把界面调好。
 */

const now = Date.now();
const DAY = 86_400_000;

function analysis(seed: number, campaign = false): ModAnalysis {
  return {
    fileCount: 40 + (seed % 260),
    totalBytes: 12_000_000 + seed * 100_000,
    storedBytes: 20_000_000 + seed * 120_000,
    vpkVersion: 1,
    topDirs: [
      { dir: campaign ? "maps" : "models", files: 12, bytes: 8_000_000 + seed },
      { dir: "materials", files: 36, bytes: 5_000_000 },
      { dir: "sound", files: 8, bytes: 900_000 },
    ],
    analyzedAt: Date.now(),
  };
}

/** 演示用的引用图：几类边各来一条，方便在预览模式里看目录树 + 右侧引用 */
function mockQcGraph(): NonNullable<QcReport["graph"]> {
  const files = [
    ["models/v_models/v_rifle.mdl", 900_000, "live", false, false],
    ["models/v_models/v_rifle.vvd", 120_000, "live", true, false],
    ["models/v_models/v_rifle.dx90.vtx", 80_000, "live", true, false],
    ["materials/v_models/v_rifle.vmt", 900, "live", false, false],
    ["materials/v_models/v_rifle.vtf", 260_000, "live", false, false],
    ["scripts/weapon_rifle.txt", 2400, "live", false, false],
    ["scripts/unused_old_weapon.txt", 1200, "live", false, true],
    ["materials/vgui/orphan.vtf", 4000, "live", false, true],
  ] as const;
  const edges = [
    { from: "models/v_models/v_rifle.mdl", to: "materials/v_models/v_rifle.vmt", kind: "mdlTexture", resolved: true },
    { from: "models/v_models/v_rifle.mdl", to: "models/v_models/v_rifle.vvd", kind: "companion", resolved: true },
    { from: "models/v_models/v_rifle.mdl", to: "models/v_models/v_rifle.dx90.vtx", kind: "companion", resolved: true },
    { from: "materials/v_models/v_rifle.vmt", to: "materials/v_models/v_rifle.vtf", kind: "vmtTexture", resolved: true },
    { from: "scripts/weapon_rifle.txt", to: "models/v_models/v_rifle.mdl", kind: "scriptPath", resolved: true },
  ] as const;
  /** 入边数：右侧面板和「引用」标签都读它 */
  const refs = new Map<string, number>();
  for (const e of edges) refs.set(e.to, (refs.get(e.to) ?? 0) + 1);
  /** 演示「覆盖原版」：这几个是原版就有的同名文件，装进去等于换皮 */
  const vanilla: Record<string, string> = {
    "models/v_models/v_rifle.mdl": "pak01 · update",
    "models/v_models/v_rifle.vvd": "pak01 · update",
    "models/v_models/v_rifle.dx90.vtx": "pak01 · update",
    "materials/v_models/v_rifle.vmt": "pak01 · update",
    "materials/v_models/v_rifle.vtf": "pak01 · update",
  };
  const mapped = files.map(([path, bytes, category, companion, redundant]) => ({
    path,
    key: path.toLowerCase(),
    bytes,
    category,
    companion,
    redundant,
    overrides: path in vanilla,
    overridesIn: vanilla[path] ?? null,
    entry: [
      "scripts/vscripts/mapspawn.nut",
      "scripts/vscripts/mapspawn_addon.nut",
      "scripts/vscripts/director_base.nut",
      "scripts/vscripts/director_base_addon.nut",
      "scripts/vscripts/scriptedmode.nut",
      "scripts/vscripts/scriptedmode_addon.nut",
    ].includes(path.toLowerCase()),
    script:
      (path.toLowerCase().startsWith("scripts/vscripts/") &&
        path.toLowerCase().endsWith(".nut") &&
        ![
          "scripts/vscripts/mapspawn.nut",
          "scripts/vscripts/mapspawn_addon.nut",
          "scripts/vscripts/director_base.nut",
          "scripts/vscripts/director_base_addon.nut",
          "scripts/vscripts/scriptedmode.nut",
          "scripts/vscripts/scriptedmode_addon.nut",
        ].includes(path.toLowerCase())) ||
      (path.toLowerCase().startsWith("missions/") && path.toLowerCase().endsWith(".txt")),
    map:
      path.toLowerCase().startsWith("maps/") &&
      /\.(bsp|nav|ain|lmp)$/.test(path.toLowerCase()),
    colorCorrection:
      path.toLowerCase().endsWith(".vcc") ||
      (path.toLowerCase().startsWith("materials/correction/") &&
        path.toLowerCase().endsWith(".raw")) ||
      (/^colorcorrection\./.test(path.split("/").pop()?.toLowerCase() ?? "") &&
        path.toLowerCase().endsWith(".raw")),
    referenced: refs.get(path.toLowerCase()) ?? 0,
  }));
  return {
    files: mapped,
    edges: [...edges],
    redundant: ["scripts/unused_old_weapon.txt", "materials/vgui/orphan.vtf"],
    overrides: mapped.filter((f) => f.overrides).length,
    scanned: files.length,
    skipped: 0,
    truncated: false,
  };
}

/** 演示用的质检报告：无效包给一条 error，健康包给一条 info */
function mockQcReport(invalid: boolean): QcReport {
  const counts = {
    fileCount: invalid ? 3 : 128,
    live: invalid ? 0 : 126,
    meta: invalid ? 0 : 2,
    aux: invalid ? 3 : 0,
    unread: 0,
    backup: 0,
    source: 0,
    wrapped: 0,
    nested: 0,
    typo: 0,
    modelRefs: 0,
    foreign: 0,
    redundant: invalid ? 0 : 7,
    overrides: invalid ? 0 : 5,
    bytes: invalid ? 4096 : 48_000_000,
    sourceBytes: 0,
    auxBytes: invalid ? 1_800 : 0,
    unreadBytes: 0,
    backupBytes: 0,
    foreignBytes: 0,
    redundantBytes: invalid ? 0 : 2_400_000,
  };
  const issues = invalid
    ? [
        {
          code: "no-functional",
          level: "error" as const,
          title: "没有任何文件会被游戏读取",
          detail: "3 个说明 / 截图。这个包装进 addons 里不会改变游戏里的任何东西。",
          count: 3,
          samples: ["readme.txt", "preview.png", "changelog.txt"],
        },
      ]
    : [
        {
          code: "no-addoninfo",
          level: "info" as const,
          title: "没有 addoninfo.txt",
          detail: "不影响加载，但游戏里的名字会退回文件名。",
          count: 0,
          samples: [],
        },
      ];
  return {
    version: 1,
    verdict: invalid ? "invalid" : "ok",
    checkedAt: Date.now(),
    counts,
    issues,
    graph: invalid ? undefined : mockQcGraph(),
  };
}

function mockQcSummary(report: QcReport): QcSummary {
  return {
    verdict: report.verdict,
    checkedAt: report.checkedAt,
    fileCount: report.counts.fileCount,
    live: report.counts.live,
    issues: report.issues.length,
  };
}

/* ---------- 质检「武器」页签的演示数据 ---------- */

/** 演示用试听音频：一段 0.12 秒 440Hz 的短音（wav data URL），只在浏览器 mock 里用 */
let mockBeepCache: string | null = null;
function mockBeepDataUrl(): string {
  if (mockBeepCache) return mockBeepCache;
  const rate = 8000;
  const n = 960;
  const buf = new ArrayBuffer(44 + n * 2);
  const dv = new DataView(buf);
  const ascii = (off: number, text: string) => {
    for (let i = 0; i < text.length; i++) dv.setUint8(off + i, text.charCodeAt(i));
  };
  ascii(0, "RIFF");
  dv.setUint32(4, 36 + n * 2, true);
  ascii(8, "WAVEfmt ");
  dv.setUint32(16, 16, true);
  dv.setUint16(20, 1, true);
  dv.setUint16(22, 1, true);
  dv.setUint32(24, rate, true);
  dv.setUint32(28, rate * 2, true);
  dv.setUint16(32, 2, true);
  dv.setUint16(34, 16, true);
  ascii(36, "data");
  dv.setUint32(40, n * 2, true);
  for (let i = 0; i < n; i++) {
    const sample = 12000 * Math.sin((2 * Math.PI * 440 * i) / rate) * (1 - i / n);
    dv.setInt16(44 + i * 2, Math.round(sample), true);
  }
  let bin = "";
  const u8 = new Uint8Array(buf);
  for (let i = 0; i < u8.length; i++) bin += String.fromCharCode(u8[i]);
  mockBeepCache = `data:audio/wav;base64,${btoa(bin)}`;
  return mockBeepCache;
}

/** 脚本比对窗口当前目标（浏览器预览用） */
let mockDiffTarget: ScriptDiffTarget | null = null;

/** 演示用的原版 / MOD 脚本原文：带一行改数值和一行新增字段 */
function mockScriptPair(script: string): ScriptPair {
  const vanilla = [
    '"weapon_rifle"',
    "{",
    '    "printname"        "#L4D_Weapon_Rifle"',
    '    "viewmodel"        "models/weapons/v_rifle.mdl"',
    '    "Damage"           "33"',
    '    "CycleTime"        "0.0875"',
    '    "ClipSize"         "50"',
    '    "Bullets"          "1"',
    '    "SoundData"',
    "    {",
    '        "single_shot"   "Rifle.Fire"',
    '        "reload"        "Rifle.ClipIn"',
    "    }",
    "}",
    "",
  ].join("\n");
  const current = [
    '"weapon_rifle"',
    "{",
    '    "printname"        "#L4D_Weapon_Rifle"',
    '    "viewmodel"        "models/weapons/v_rifle.mdl"',
    '    "Damage"           "40"',
    '    "CycleTime"        "0.075"',
    '    "Range"            "4000"',
    '    "ClipSize"         "50"',
    '    "Bullets"          "1"',
    '    "SoundData"',
    "    {",
    '        "single_shot"   "Rifle.Fire"',
    '        "reload"        "Rifle.ClipIn"',
    "    }",
    "}",
    "",
  ].join("\n");
  return {
    script,
    name: "M16 突击步枪",
    printName: "Assault Rifle",
    vanilla,
    current,
    custom: false,
  };
}

/** 演示用的武器报告：模拟一个改了射速 / 伤害并替换了枪声的 M16 */
function mockWeaponReport(): WeaponReport {
  const w = (file: string) => `sound/weapons/rifle/gunfire/${file}`;
  const v = (file: string) => `sound/weapons/rifle/gunother/${file}`;
  return {
    isWeapon: true,
    hasVanilla: true,
    note: null,
    weapons: [
      {
        key: "weapon_rifle",
        script: "scripts/weapon_rifle.txt",
        name: "M16 突击步枪",
        printName: "Assault Rifle",
        custom: false,
        scriptChanged: true,
        soundOnly: false,
        changes: [
          { key: "Damage", label: "伤害", vanilla: "33", current: "40" },
          { key: "CycleTime", label: "射击间隔（射速）", vanilla: "0.0875", current: "0.075" },
        ],
        stats: {
          damage: { value: "40", source: "mod", vanilla: "33" },
          cycleTime: { value: "0.075", source: "mod", vanilla: "0.0875" },
          clipSize: { value: "50", source: "vanilla", vanilla: "50" },
          reloadDuration: null,
          bullets: { value: "1", source: "vanilla", vanilla: "1" },
        },
        sounds: [
          {
            event: "Rifle.Fire",
            key: "single_shot",
            label: "开火",
            role: "fire",
            order: 0,
            source: "mod",
            missing: false,
            waves: [
              { path: w("rifle_fire_1.wav"), source: "mod" },
              { path: w("rifle_fire_2.wav"), source: "mod" },
              { path: w("rifle_fire_3.wav"), source: "vanilla" },
            ],
          },
          {
            event: "Rifle.ClipOut",
            key: "",
            label: "拔出弹匣",
            role: "reload",
            order: 1,
            source: "vanilla",
            missing: false,
            waves: [{ path: v("rifle_clip_out_1.wav"), source: "vanilla" }],
          },
          {
            event: "Rifle.ClipIn",
            key: "",
            label: "插入弹匣",
            role: "reload",
            order: 2,
            source: "vanilla",
            missing: false,
            waves: [{ path: v("rifle_clip_in_1.wav"), source: "vanilla" }],
          },
          {
            event: "Rifle.ClipLocked",
            key: "",
            label: "弹匣锁紧",
            role: "reload",
            order: 3,
            source: "vanilla",
            missing: false,
            waves: [{ path: v("rifle_clip_locked_1.wav"), source: "vanilla" }],
          },
          {
            event: "Rifle.SlideBack",
            key: "",
            label: "拉栓",
            role: "reload",
            order: 4,
            source: "vanilla",
            missing: false,
            waves: [{ path: v("rifle_slideback.wav"), source: "vanilla" }],
          },
          {
            event: "Rifle.SlideForward",
            key: "",
            label: "上膛",
            role: "reload",
            order: 5,
            source: "vanilla",
            missing: false,
            waves: [{ path: v("rifle_slideforward.wav"), source: "vanilla" }],
          },
          {
            event: "Rifle.Deploy",
            key: "",
            label: "切枪",
            role: "deploy",
            order: 0,
            source: "vanilla",
            missing: false,
            waves: [{ path: v("rifle_deploy_1.wav"), source: "vanilla" }],
          },
        ],
        fireCycle: null,
      },
    ],
  };
}

/** 演示数据用：从工坊标签粗糙映射出几个「内容标签」，让切换来源时看得出区别 */
function demoContentTags(tags: string[]): string[] {
  const map: Record<string, string> = {
    Campaigns: "地图",
    Maps: "地图",
    Textures: "材质贴图",
    Models: "模型",
    Sounds: "音效",
    Weapons: "武器模型",
    UI: "界面 HUD",
    Particles: "粒子特效",
    Scripts: "数值调整",
  };
  const out = tags.map((tag) => map[tag]).filter((v): v is string => !!v);
  return out.length ? [...new Set(out)] : ["材质贴图"];
}

function demoMod(
  fileName: string,
  title: string,
  author: string,
  sizeBytes: number,
  enabled: boolean,
  tags: string[],
  description: string,
  dayOffset: number,
  extra: Omit<Partial<ModEntry>, "requiredItems"> & { requiredItems?: RequiredItem[] } = {},
): ModEntry {
  return {
    fileName,
    absPath: `D:\\SteamLibrary\\steamapps\\common\\Left 4 Dead 2\\left4dead2\\addons\\${fileName}`,
    title,
    customTitle: null,
    workshopId: null,
    workshopTitle: null,
    requiredItems: [],
    cnTitle: null,
    publishedAt: fileName.startsWith("workshop/") ? now - dayOffset * DAY - 30 * DAY : null,
    workshopDescription: fileName.startsWith("workshop/")
      ? "工坊页上作者写的简介（这里是演示数据）。"
      : null,
    priorityRank: null,
    analysis: null,
    fileCount: null,
    filename: fileName.split("/").pop() ?? null,
    fileUrl: null,
    previewUrl: null,
    desc: null,
    descSegs: [],
    author,
    version: "1.0",
    tags,
    contentTags: demoContentTags(tags),
    description,
    enabled,
    sizeBytes,
    modifiedAt: now - dayOffset * DAY,
    hasImage: false,
    isWorkshop: fileName.startsWith("workshop/"),
    valid: true,
    parseError: null,
    sha1: null,
    workshopUpdated: null,
    groupId: null,
    versions: 1,
    activeVersion: null,
    ...extra,
  };
}

const gameMods: ModEntry[] = [
  demoMod("hd_weapons.vpk", "HD 武器模型重制", "ZombieHunter", 184_320_000, true, ["模型", "武器"], "替换全部第一人称武器模型，附带高精度贴图与法线。", 3, { priorityRank: 0 }),
  demoMod("l4d1_survivors.vpk", "L4D1 生还者替换", "ValveFan", 96_500_000, true, ["角色", "模型"], "把 L4D2 的八名生还者替换成初代形象，保留全部语音与动作。", 8, { priorityRank: 1 }),
  demoMod("hard_rain.vpk", "暴雨天气增强", "RainyDay", 12_800_000, true, ["环境", "音效"], "更密集的雨幕、更好的水面反射，附带新的雷声采样。", 12, { priorityRank: 2 }),
  demoMod("no_smoker_tongue.vpk", "取消 Smoker 拉扯", "FairPlay", 2_400_000, false, ["玩法", "平衡"], "把 Smoker 的舌头改成纯视觉表现，适合练习走位。", 20),
  demoMod("hd_tank.vpk", "HD Tank 重制", "ZombieHunter", 220_100_000, true, ["模型", "特殊感染者"], "Tank 高模替换，含 4 套皮肤与破坏动画修正。", 26),
  demoMod("workshop/3124531.vpk", "最后一刻 · 自定义战役", "MapMaker", 412_000_000, false, ["战役", "地图"], "五章节自制战役，包含全新配音与结局动画。", 41, {
    workshopId: "3124531",
    analysis: analysis(7, true),
  }),
  demoMod("ui_clean.vpk", "极简 HUD", "Minimalist", 5_600_000, true, ["界面"], "去除多余边框与提示，只保留血量、弹药与队友状态。", 55),
  demoMod("broken_addon.vpk", "损坏的示例 Mod", "Unknown", 900_000, false, ["未知"], "", 60),
].map((m) =>
  m.fileName === "broken_addon.vpk"
    ? { ...m, valid: false, parseError: "VPK 签名不匹配（不是 VPK 文件）" }
    : m,
);

const folderMods: ModEntry[] = [
  {
    ...demoMod("hunter_night.vpk", "猎人夜袭（待安装）", "NightOwl", 64_200_000, true, ["角色", "皮肤"], "从工坊下载后暂存在自建库里，还没装进游戏。", 1),
    absPath: "E:\\L4D2-MODS\\hunter_night.vpk",
  },
  {
    ...demoMod("witch_dress.vpk", "女巫换装合集", "Dressmaker", 12_100_000, true, ["角色", "皮肤"], "八套女巫服装，含发光贴图。", 2),
    absPath: "E:\\L4D2-MODS\\witch_dress.vpk",
    // 演示「多版本」：库里留着上一版，当前选中的是旧版（回退过），游戏里跑的是它
    versions: 2,
    activeVersion: "witch_dress_v1.vpk",
    // 两版各自的分析结果给不同的数，切版本时「信息跟着换」才看得出来
    analysis: analysis(372),
    // 指纹也各有各的：切圆点后「文件指纹」那一格要跟着换，同一条哈希挂在两个不同的包上说不通
    sha1: "643d7616d184eb99dd5e49fd5958f01ed3e8c2b6",
  },
  {
    ...demoMod("witch_dress_v1.vpk", "女巫换装合集", "Dressmaker", 11_840_000, true, ["角色", "皮肤"], "八套女巫服装，含发光贴图。", 38),
    absPath: "E:\\L4D2-MODS\\witch_dress_v1.vpk",
    versions: 2,
    activeVersion: "witch_dress_v1.vpk",
    analysis: analysis(348),
    sha1: "0b9a4c2e7f13d5806ab1c9e24d7f8a305c61be92",
  },
  {
    ...demoMod("sound_pack_cn.vpk", "中文语音包", "Localizer", 38_400_000, false, ["音效", "语音"], "全角色中文配音替换。", 5),
    absPath: "E:\\L4D2-MODS\\sound_pack_cn.vpk",
  },
];

const location: GameLocation = {
  gameDir: "D:\\SteamLibrary\\steamapps\\common\\Left 4 Dead 2",
  dataDir: "D:\\SteamLibrary\\steamapps\\common\\Left 4 Dead 2\\left4dead2",
  addonsDir: "D:\\SteamLibrary\\steamapps\\common\\Left 4 Dead 2\\left4dead2\\addons",
  addonsDirExists: true,
  source: "demo",
};

let libraries: Library[] = [
  {
    id: "game",
    name: "Left 4 Dead 2",
    path: location.addonsDir,
    kind: "game",
    gameDir: location.gameDir,
    createdAt: now - 30 * DAY,
  },
  {
    id: "lib_demo_folder",
    name: "我的 MOD 仓库",
    path: "E:\\L4D2-MODS",
    kind: "folder",
    createdAt: now - 6 * DAY,
  },
];

// 游戏库不是工作库：默认落在自建库上，跟后端 `Settings::active_library()` 一致
let activeId: string | null = "lib_demo_folder";

const modsByLibrary: Record<string, ModEntry[]> = {
  game: gameMods,
  lib_demo_folder: folderMods,
};

/** 演示模式里按文件名找条目（各库都翻一遍，名字不重复） */
function findMockMod(fileName: string): ModEntry | undefined {
  for (const list of Object.values(modsByLibrary)) {
    const hit = list.find((m) => m.fileName === fileName);
    if (hit) return hit;
  }
  return undefined;
}

/** 预览用的假节点：第一次点「测速」就有结果 */
const DEMO_CDN_NODES: CdnNode[] = [
  { ip: "203.0.113.10", latencyMs: 32, source: "alidns", geo: "中国香港", ok: true },
  { ip: "203.0.113.11", latencyMs: 78, source: "doh.pub", geo: "日本", ok: true },
  { ip: "203.0.113.12", latencyMs: 145, source: "系统 DNS", geo: "新加坡", ok: true },
];
let cdnNodes: CdnNode[] = [];
let cdnMeasuredAt = 0;
let cdnJob: CdnJobState | null = null;

/** 预览用的流量账：数字是编的，但分类齐全，能看出卡片长什么样 */
function demoStats(factor: number): NetKindStat[] {
  const rows: [NetKindStat["kind"], number, number][] = [
    ["download", 1_482_000_000, 86],
    ["workshop", 3_600_000, 412],
    ["image", 21_400_000, 168],
    ["update", 900_000, 12],
    ["probe", 90_000, 26],
    ["servers", 1_200_000, 8],
    ["other", 24_000, 4],
  ];
  return rows.map(([kind, bytes, requests]) => ({
    kind,
    bytes: Math.round(bytes * factor),
    requests: Math.round(requests * factor),
  }));
}
let demoSessionTick = 0;

let settings: Settings = {
  gameDir: location.gameDir,
  gameDirSource: "demo",
  launchOptions: "-novid -console",
  libraries,
  activeLibraryId: activeId,
  downloadThreads: 4,
  downloadStrategy: "queue",
  downloadBlockMb: 8,
  maxConcurrentDownloads: 2,
  verifyDownloads: true,
  downloadViaProxy: true,
  downloadCdnOptimize: false,
  downloadEgress: "follow",
  downloadCdnIp: null,
  meteredGuard: false,
  notifications: true,
  autoEnableAfterDownload: false,
  keepOldVersionOnUpdate: true,
  installMode: "hardlink",
  addonlistLock: true,
  proxyMode: "none",
  steamAccel: false,
  ipOptimize: false,
  proxy: null,
  proxyUsername: null,
  proxyPassword: null,
  steamApiKey: null,
  // 浏览器预览不弹首启引导
  requestMode: "anonymous",
  firstRunDone: true,
  workshopRelay: DEFAULT_WORKSHOP_RELAY,
  tagLang: "zh",
  tagSource: "workshop",
  modTextLang: "zh",
  serverRegion: "asia",
  serverPageSize: 200,
  serverFilters: { map: "", players: "any", ping: "any", vac: "any" },
  startView: "home",
  closeBehavior: "tray",
  coverFit: { workshop: "cover", card: "contain", row: "cover", detail: "cover" },
  serverViaProxy: true,
  serverBlocks: [],
  serverBlacklist: [],
  favoriteServers: [],
  lastScanAt: now - 3_600_000,
  lastScanCount: gameMods.length,
  debugMode: false,
  showFps: false,
  experimentalFeatures: true,
  pageMotion: "scale",
  pageMotionMs: 260,
  pageMotionEase: "standard",
  debugShortcut: "Ctrl+F12",
  autoBackfillTitles: true,
  bulkConfirmThreshold: 20,
  updateChannel: "stable",
  autoCheckUpdate: true,
  updateUrl: "",
  updateLine: "",
};

const delay = (ms = 320) => new Promise((resolve) => setTimeout(resolve, ms));

/** 浏览器预览用的工坊收藏：和后端一样是内存里的一份快照，刷新页面就回到初始值 */
let mockFavorites: FavoriteItem[] = [
  {
    id: "2927231410",
    title: "【Wuthering Waves】Shorekeeper replaces Zoey",
    previewUrl: null,
    tags: ["Character", "Zoey"],
    subscriptions: 17_000,
    fileSize: 42_000_000,
    timeUpdated: Math.floor(now / 1000) - 3600,
    isCollection: false,
    addedAt: now - 90_000,
  },
];

let mockGroups: GroupsFile = {
  version: 1,
  groups: [
    {
      id: "g1",
      name: "最后一刻（3 部分）",
      createdAt: now - 3 * DAY,
      source: "workshop",
      collectionId: "2380405611",
      cover: null,
      members: ["workshop/3124531.vpk", "workshop/3124532.vpk"],
      note: null,
    },
  ],
};

let mockLists: ModList[] = [
  {
    id: "l1",
    name: "战役必装",
    mods: [
      { file: "hard_rain.vpk", title: "暴雨天气增强", workshopId: null },
      { file: "workshop/3124531.vpk", title: "最后一刻 · 自定义战役", workshopId: "3124531" },
    ],
    createdAt: now - 10 * DAY,
    updatedAt: now - DAY,
    note: null,
  },
];

function currentLibrary(): Library {
  return libraries.find((l) => l.id === activeId) ?? libraries[0];
}

function scanResult(libraryId?: string | null): ScanResult {
  const lib = libraries.find((l) => l.id === (libraryId ?? activeId)) ?? currentLibrary();
  const mods = modsByLibrary[lib.id] ?? [];
  return {
    libraryId: lib.id,
    libraryName: lib.name,
    libraryKind: lib.kind,
    modsDir: lib.path,
    mods: mods.map((m) => ({ ...m })),
    warnings: mods.some((m) => !m.valid)
      ? ["broken_addon.vpk：VPK 签名不匹配（不是 VPK 文件）"]
      : [],
    scannedAt: Date.now(),
    elapsedMs: 128,
    enabledCount: mods.filter((m) => m.enabled).length,
    totalSize: mods.reduce((sum, m) => sum + m.sizeBytes, 0),
  };
}

function payload(): LibraryPayload {
  return { libraries: libraries.map((l) => ({ ...l })), activeId };
}

/**
 * 工坊浏览的演示数据。
 *
 * 刻意混了几种情况：战役、模型、武器、音效、UI、对抗，外加一条合集——
 * 这样浏览器里点标签筛选和「合集」角标都能看到效果，不用真连 Steam。
 */
const demoBrowseItems: BrowseItem[] = [
  {
    id: "3006080001",
    title: "Dead Before Dawn DC",
    previewUrl: null,
    fileSize: 214_000_000,
    timeCreated: 1_600_000_000,
    timeUpdated: 1_760_000_000,
    subscriptions: 412_000,
    favorited: 88_000,
    views: 3_100_000,
    tags: ["Campaigns", "Co-op", "Single Player"],
    votesUp: 21_000,
    votesDown: 640,
    banned: false,
    isCollection: false,
    shortDescription: "五关战役，穿越被感染者占领的小镇和地下实验室。",
  },
  {
    id: "3006080002",
    title: "女巫重制模型 Witch Remaster",
    previewUrl: null,
    fileSize: 63_500_000,
    timeCreated: 1_700_000_000,
    timeUpdated: 1_759_000_000,
    subscriptions: 96_000,
    favorited: 21_000,
    views: 720_000,
    tags: ["Models", "Special Infected", "Witch"],
    votesUp: 5_400,
    votesDown: 120,
    banned: false,
    isCollection: false,
    shortDescription: "4K 材质 + 重新绑定骨骼，替换全部动作。",
  },
  {
    id: "3006080003",
    title: "Modern Weapons Pack",
    previewUrl: null,
    fileSize: 340_000_000,
    timeCreated: 1_650_000_000,
    timeUpdated: 1_755_000_000,
    subscriptions: 288_000,
    favorited: 54_000,
    views: 1_900_000,
    tags: ["Weapons", "Models", "Sounds"],
    votesUp: 12_000,
    votesDown: 400,
    banned: false,
    isCollection: false,
    shortDescription: "16 把枪 + 对应音效与弹道参数。",
  },
  {
    id: "3006080004",
    title: "L4D2 必备合集（2026 版）",
    previewUrl: null,
    fileSize: 0,
    timeCreated: 1_720_000_000,
    timeUpdated: 1_760_500_000,
    subscriptions: 530_000,
    favorited: 130_000,
    views: 4_400_000,
    tags: ["Items", "Miscellaneous"],
    votesUp: 30_000,
    votesDown: 900,
    banned: false,
    isCollection: true,
    shortDescription: "42 个常用模组打包，装完就能进服。",
  },
  {
    id: "3006080005",
    title: "Realistic Gun Sounds",
    previewUrl: null,
    fileSize: 41_000_000,
    timeCreated: 1_600_500_000,
    timeUpdated: 1_758_000_000,
    subscriptions: 71_000,
    favorited: 15_000,
    views: 460_000,
    tags: ["Sounds", "Weapons"],
    votesUp: 3_900,
    votesDown: 90,
    banned: false,
    isCollection: false,
    shortDescription: "实录音效，含换弹和空仓细节。",
  },
  {
    id: "3006080006",
    title: "极简 HUD",
    previewUrl: null,
    fileSize: 2_400_000,
    timeCreated: 1_730_000_000,
    timeUpdated: 1_760_200_000,
    subscriptions: 38_000,
    favorited: 9_100,
    views: 210_000,
    tags: ["UI", "Miscellaneous"],
    votesUp: 2_100,
    votesDown: 60,
    banned: false,
    isCollection: false,
    shortDescription: "去掉多余装饰，只留血量、弹药和队友状态。",
  },
  {
    id: "3006080007",
    title: "Versus Balance Patch",
    previewUrl: null,
    fileSize: 6_800_000,
    timeCreated: 1_700_200_000,
    timeUpdated: 1_759_500_000,
    subscriptions: 24_000,
    favorited: 5_600,
    views: 180_000,
    tags: ["Versus", "Realism", "Scripts"],
    votesUp: 1_400,
    votesDown: 210,
    banned: false,
    isCollection: false,
    shortDescription: "调整感染者血量与复活时间，适配比赛规则。",
  },
  {
    id: "3006080008",
    title: "废弃医院（Survival）",
    previewUrl: null,
    fileSize: 98_000_000,
    timeCreated: 1_745_000_000,
    timeUpdated: 1_760_400_000,
    subscriptions: 17_000,
    favorited: 3_800,
    views: 96_000,
    tags: ["Survival", "Campaigns"],
    votesUp: 820,
    votesDown: 30,
    banned: false,
    isCollection: false,
    shortDescription: "单人生存图，四面刷怪，适合练枪。",
  },
];

const demoWorkshopItem: WorkshopItem = {
  id: "3155389301",
  title: "L4D2 HD 天空盒合集",
  description:
    "替换全部官方地图的天空盒，4K 分辨率。\n· 包含 12 张天空\n· 兼容第三方地图\n· 支持低配模式\n下载：GameMaps 版本",
  // 演示「简介里的外链」：分段版的最后一段带 url，点一下会用系统浏览器打开
  descriptionSegments: [
    {
      text: "替换全部官方地图的天空盒，4K 分辨率。\n· 包含 12 张天空\n· 兼容第三方地图\n· 支持低配模式\n下载：",
      url: null,
    },
    { text: "GameMaps 版本", url: "https://www.gamemaps.com/details/29064" },
  ],
  authorSteamId: "76561198000000000",
  authorName: "SkyBoxer",
  previewUrl: null,
  fileSize: 48_700_000,
  timeCreated: 1_690_000_000_000,
  timeUpdated: 1_712_000_000_000,
  tags: ["Campaigns", "Textures"],
  subscriptions: 128_400,
  favorited: 9_820,
  lifetimeSubscriptions: 143_900,
  lifetimeFavorited: 11_260,
  views: 3_120_000,
  rating: 5,
  ratingCount: 1_284,
  tagGroups: [
    { label: "Game Content", tags: ["Campaigns"] },
    { label: "Game Modes", tags: ["Single Player", "Co-op"] },
  ],
  filename: "skybox_hd.vpk",
  ugcId: "12309611754740409425",
  fileUrl: "https://cdn.steamusercontent.com/ugc/12309611754740409425/29DCCB88340D1BD5A8A8D211E9CE085647C12A53/",
  banned: false,
  localState: null,
  raw: {
    publishedfileid: "3155389301",
    title: "L4D2 HD 天空盒合集",
    description: "替换全部官方地图的天空盒，4K 分辨率。",
    creator: "76561198000000000",
    file_size: "48700000",
    time_created: "1690000000",
    time_updated: "1712000000",
    subscriptions: "128400",
    favorited: "9820",
    views: "3120000",
    filename: "skybox_hd.vpk",
    hcontent_file: "12309611754740409425",
    file_url: "https://cdn.steamusercontent.com/ugc/12309611754740409425/29DCCB88340D1BD5A8A8D211E9CE085647C12A53/",
    banned: "0",
  },
  cnTitle: "L4D2 HD 天空盒合集",
  cnDescription: "替换全部官方地图的天空盒，4K 分辨率。",
  cnDescriptionSegments: [],
  screenshots: [
    "https://images.steamusercontent.com/ugc/12309611754740409425/29DCCB88340D1BD5A8A8D211E9CE085647C12A53",
    "https://images.steamusercontent.com/ugc/12309611754740409425/29DCCB88340D1BD5A8A8D211E9CE085647C12A54",
    "https://images.steamusercontent.com/ugc/12309611754740409425/29DCCB88340D1BD5A8A8D211E9CE085647C12A55",
  ],
  parentCollections: [
    { id: "2927240371", title: "Silent Hill 1 for L4D2", itemCount: 4, rating: 5 },
  ],
  // 演示「必需物品」：浏览器模式下能看到那块提醒卡片
  requiredItems: [
    {
      id: "3558049615",
      title: "NekoShaders & L4N",
      previewUrl: null,
    },
  ],
};

/** 演示合集：浏览器模式下贴 2927240371 就能看到合集长什么样 */
const demoCollection: WorkshopCollection = {
  id: "2927240371",
  title: "Silent Hill 1 for L4D2（演示合集）",
  description: "4 个部件打包在一起，一次把整条战役拖下来。",
  descriptionSegments: [
    { text: "4 个部件打包在一起，一次把整条战役拖下来。", url: null },
  ],
  previewUrl: null,
  authorSteamId: "76561198000000000",
  timeCreated: 1_675_342_378_000,
  timeUpdated: 1_778_993_315_000,
  views: 84_892,
  favorited: 1_785,
  lifetimeFavorited: 1_966,
  rating: 5,
  ratingCount: 627,
  tagGroups: [
    { label: "Game Content", tags: ["Campaigns"] },
    { label: "Game Modes", tags: ["Single Player", "Co-op", "Realism"] },
  ],
  tags: ["Campaigns", "Single Player", "Co-op", "Realism"],
  cnTitle: null,
  cnDescription: null,
  cnDescriptionSegments: [],
  screenshots: [],
  linkedCollections: [
    {
      id: "121115793",
      title: "BTS related add-ons（演示链接合集）",
      previewUrl: null,
      itemCount: 3,
      views: 12_480,
      favorited: 96,
    },
  ],
  items: ["第 1 部分", "第 2 部分", "第 3 部分", "第 4 部分"].map((part, index) => ({
    ...demoWorkshopItem,
    id: `29272314${10 + index}`,
    title: `Silent Hill 1 · ${part}`,
    fileSize: 60_000_000 + index * 12_000_000,
    localState: null,
  })),
};

/* ---------------- 下载队列（浏览器里用定时器模拟进度） ---------------- */
const tasks: DownloadTask[] = [];
let seq = 0;

const DEMO_THREADS = 4;
/** 各线程步速故意不同，用来演示分段进度条不同步的效果 */
const DEMO_PACE = [0.055, 0.078, 0.041, 0.064];

function tickDemo(): void {
  for (const task of tasks) {
    if (task.status === "queued") {
      task.status = "resolving";
      task.message = "正在获取直链…";
    } else if (task.status === "resolving") {
      task.status = "downloading";
      task.message = `开始下载（${DEMO_THREADS} 线程）…`;
      task.bytesTotal = 48_700_000;
      task.threads = DEMO_THREADS;
      // 预览里没有系统代理可探测，就按下载出口与网络设置推断
      const egress = settings.downloadEgress ?? "follow";
      const follow = egress === "follow";
      const accel = follow && settings.steamAccel;
      task.proxy =
        egress === "proxy"
          ? settings.proxy
          : follow && !accel && settings.proxyMode === "http"
            ? settings.proxy
            : null;
      task.cdnIp = egress === "cdn" && settings.ipOptimize ? "203.0.113.10" : null;
      task.cdnGeo = task.cdnIp ? "日本" : null;
      const len = Math.ceil(task.bytesTotal / DEMO_THREADS);
      task.chunks = Array.from({ length: DEMO_THREADS }, (_, i) => ({
        index: i,
        start: i * len,
        end: Math.min((i + 1) * len, task.bytesTotal) - 1,
        done: 0,
        speed: 0,
        status: "waiting",
      }));
    } else if (task.status === "downloading") {
      let sum = 0;
      for (const c of task.chunks) {
        const size = c.end - c.start + 1;
        const pace = DEMO_PACE[c.index % DEMO_PACE.length];
        if (c.done < size) {
          c.done = Math.min(size, c.done + size * pace);
          c.speed = Math.round(size * pace * 2);
          c.status = c.done >= size ? "done" : "running";
        } else {
          c.speed = 0;
          c.status = "done";
        }
        sum += c.done;
      }
      task.bytesDone = Math.min(task.bytesTotal, sum);
      task.percent = Math.min(99, (task.bytesDone / task.bytesTotal) * 100);
      task.speed = task.chunks.reduce((s, c) => s + c.speed, 0);
      task.message = "下载中（演示数据）";
      if (task.bytesDone >= task.bytesTotal) {
        task.status = "done";
        task.percent = 100;
        task.speed = 0;
        task.source = "cdn";
        task.files = [`${task.workshopId}.vpk`];
        task.message = "已完成";
        task.finishedAt = Date.now();
      }
    }
  }
}


/* ---------------- VTF 解析（浏览器预览的假数据） ---------------- */

/**
 * 演示用的极简 wav：8 kHz / 8 bit / 单声道，0.4 秒 440 Hz 正弦。
 *
 * 只是为了浏览器模式下点开 `sound/*.wav` 时 `<audio>` 有东西可放——
 * 真机走的是后端返回的原文件字节，不经过这个函数。
 */
function demoWav(): string {
  const rate = 8000;
  const samples = Math.round(rate * 0.4);
  const bytes = new Uint8Array(44 + samples);
  const view = new DataView(bytes.buffer);
  const ascii = (at: number, s: string) => {
    for (let i = 0; i < s.length; i += 1) bytes[at + i] = s.charCodeAt(i);
  };
  ascii(0, "RIFF");
  view.setUint32(4, 36 + samples, true);
  ascii(8, "WAVEfmt ");
  view.setUint32(16, 16, true);
  view.setUint16(20, 1, true); // PCM
  view.setUint16(22, 1, true); // 单声道
  view.setUint32(24, rate, true);
  view.setUint32(28, rate, true);
  view.setUint16(32, 1, true);
  view.setUint16(34, 8, true);
  ascii(36, "data");
  view.setUint32(40, samples, true);
  for (let i = 0; i < samples; i += 1) {
    const fade = Math.min(1, i / 400, (samples - i) / 400);
    bytes[44 + i] = 128 + Math.round(60 * fade * Math.sin((i / rate) * 440 * 2 * Math.PI));
  }
  let bin = "";
  const CHUNK = 0x8000;
  for (let i = 0; i < bytes.length; i += CHUNK) {
    bin += String.fromCharCode(...bytes.subarray(i, i + CHUNK));
  }
  return `data:audio/wav;base64,${btoa(bin)}`;
}

/**
 * 跟 `demoWav()` 对得上的探测结果。
 *
 * 波形是 60/128 振幅的正弦、两端有 400 样本淡入淡出，所以峰值 -6.6 dB、
 * RMS 再低 3 dB；首尾那一个样本正好落在零点上，静音时长不到 1 ms。
 */
function demoAudioInfo(): AudioInfo {
  return {
    formatTag: 1,
    channels: 1,
    sampleRate: 8000,
    bitsPerSample: 8,
    byteRate: 8000,
    durationMs: 400,
    peakDbfs: -6.6,
    rmsDbfs: -9.6,
    clipped: 0,
    leadingSilenceMs: 0,
    tailSilenceMs: 0,
  };
}

/** 画一张渐变图当预览，省得在浏览器模式下打开是空白 */
function fakeVtfPixels(w: number, h: number): string {  const arr = new Uint8Array(w * h * 4);
  for (let y = 0; y < h; y += 1) {
    for (let x = 0; x < w; x += 1) {
      const i = (y * w + x) * 4;
      arr[i] = Math.round((x / Math.max(1, w - 1)) * 220) + 20;
      arr[i + 1] = Math.round((y / Math.max(1, h - 1)) * 180) + 40;
      arr[i + 2] = 110;
      arr[i + 3] = 255;
    }
  }
  let s = "";
  const CHUNK = 0x8000;
  for (let i = 0; i < arr.length; i += CHUNK) {
    s += String.fromCharCode(...arr.subarray(i, i + CHUNK));
  }
  return btoa(s);
}

function fakeVtfPreview(w: number, h: number, level: number, frame: number): VtfPreview {
  return {
    ok: true,
    message: null,
    width: w,
    height: h,
    sourceWidth: w,
    sourceHeight: h,
    level,
    frame,
    pixels: fakeVtfPixels(w, h),
  };
}

/** 演示环境的 Steam 浏览加速状态：不碰系统设置和真实端口，只切开关给界面看 */
let mockAccel: AccelStatus = {
  running: false,
  port: 18443,
  domains: [
    "steamcommunity.com",
    "www.steamcommunity.com",
    "store.steampowered.com",
    "api.steampowered.com",
    "images.steamusercontent.com",
    "cdn.steamusercontent.com",
  ],
  caFingerprint:
    "7A:31:9C:4E:20:B8:55:0D:1F:6E:92:C3:48:A1:5B:7D:0E:33:F6:8C:11:2A:64:9D:57:BC:08:E2:41:6F:C0",
  startedAt: null,
  requests: 0,
  failures: 0,
  error: null,
};

/** 演示环境里的 L4D2 已订阅列表（弹窗里取消/添加只改这份内存数据） */
let subscribedMods: SteamSubscribedMod[] = [
  {
    id: "3482847628",
    title: "Miside Cappie Replaces Nick R-18",
    previewUrl: null,
    shortDescription: "把 Nick 的模型替换成米塔里的 Cappie（演示条目）",
    fileSize: 24_501_388,
    subscriptions: 82_368,
    favorited: 18_621,
    timeCreated: 1_747_466_282,
    timeUpdated: 1_747_466_282,
    banned: false,
  },
  {
    id: "2999853120",
    title: "【演示】更清晰的准星 Crosshair",
    previewUrl: null,
    shortDescription: "演示用的第二条订阅",
    fileSize: 1_234_567,
    subscriptions: 5_432,
    favorited: 1_234,
    timeCreated: 1_712_000_000,
    timeUpdated: 1_720_000_000,
    banned: false,
  },
];

export const mockApi = {
  async bootstrap(): Promise<Bootstrap> {
    await delay(120);
    return {
      settings,
      location,
      appVersion: "0.0.1-demo",
      webview2Version: null,
      osVersion: "Windows 11 专业版 23H2 (22631)",
      cpuArch: "x64",
      totalMemory: "16.0 GB",
      platform: "browser",
      configPath: "%APPDATA%\\com.saferoom.app\\settings.json",
    };
  },

  async steamPresence(): Promise<SteamPresence> {
    await delay(160);
    return {
      running: true,
      loggedIn: true,
      account: { steamid: "76561198085723701", persona: "MitaKind", avatar: null },
      apiReady: true,
      friendsSource: "webapi",
      friends: [
        {
          steamid: "76561198258169716",
          name: "666",
          avatar: null,
          gameName: "Left 4 Dead 2",
          serverIp: "203.0.113.9:27015",
        },
        {
          steamid: "76561198000000001",
          name: "Coach",
          avatar: null,
          gameName: "Left 4 Dead 2",
          serverIp: null,
        },
      ],
      updatedAt: Date.now(),
      error: null,
    };
  },

  async steamSubscriptions(): Promise<SteamSubscriptions> {
    await delay(260);
    return {
      steamid: "76561198085723701",
      items: subscribedMods.map((m) => ({ ...m })),
      updatedAt: Date.now(),
    };
  },

  async steamSubscriptionSet(id: string, subscribe: boolean): Promise<void> {
    await delay(320);
    if (!/^\d{1,20}$/.test(id)) throw new Error("工坊 ID 必须是一串数字（例如 3482847628）");
    if (subscribe) {
      if (subscribedMods.some((m) => m.id === id)) return;
      subscribedMods = [
        {
          id,
          title: `演示订阅 MOD #${id}`,
          previewUrl: null,
          shortDescription: "演示环境里添加的占位条目",
          fileSize: 12_345_678,
          subscriptions: 1234,
          favorited: 321,
          timeCreated: Math.floor(Date.now() / 1000) - 86400 * 30,
          timeUpdated: Math.floor(Date.now() / 1000) - 3600,
          banned: false,
        },
        ...subscribedMods,
      ];
      return;
    }
    subscribedMods = subscribedMods.filter((m) => m.id !== id);
  },

  async accelStatus(): Promise<AccelStatus> {
    await delay(90);
    return { ...mockAccel, domains: [...mockAccel.domains] };
  },

  async accelStart(): Promise<AccelStatus> {
    await delay(600);
    settings = { ...settings, steamAccel: true };
    mockAccel = {
      ...mockAccel,
      running: true,
      startedAt: mockAccel.startedAt ?? Date.now(),
      requests: mockAccel.running ? mockAccel.requests : 0,
      failures: 0,
      error: null,
    };
    return { ...mockAccel, domains: [...mockAccel.domains] };
  },

  async accelStop(): Promise<AccelStatus> {
    await delay(420);
    settings = { ...settings, steamAccel: false };
    mockAccel = { ...mockAccel, running: false, startedAt: null, requests: 0, failures: 0, error: null };
    return { ...mockAccel, domains: [...mockAccel.domains] };
  },

  async libraries(): Promise<LibraryPayload> {
    await delay(80);
    return payload();
  },

  async createLibrary(name: string, path: string): Promise<LibraryPayload> {
    await delay(260);
    if (libraries.some((l) => l.path.toLowerCase() === path.toLowerCase())) {
      throw new Error(`该目录已经是库了: ${path}`);
    }
    const id = `lib_${Date.now()}`;
    const entry: Library = {
      id,
      name: name.trim() || path.split(/[\\/]/).pop() || "新建库",
      path,
      kind: "folder",
      createdAt: Date.now(),
    };
    libraries = [...libraries, entry];
    modsByLibrary[id] = [];
    activeId = id;
    return payload();
  },

  async removeLibrary(id: string): Promise<LibraryPayload> {
    await delay(160);
    libraries = libraries.filter((l) => l.id !== id);
    delete modsByLibrary[id];
    if (activeId === id) activeId = libraries[0]?.id ?? null;
    return payload();
  },

  async renameLibrary(id: string, name: string): Promise<LibraryPayload> {
    await delay(120);
    const target = libraries.find((l) => l.id === id);
    if (target) target.name = name.trim() || target.name;
    return payload();
  },

  async activateLibrary(id: string): Promise<LibraryPayload> {
    await delay(120);
    const target = libraries.find((l) => l.id === id);
    if (!target) throw new Error(`库不存在: ${id}`);
    if (target.kind !== "folder") {
      throw new Error("游戏目录不能当 MOD 库用：它只负责游戏自己的 addons。请先新建一个自建库。");
    }
    activeId = id;
    return payload();
  },

  /** 演示环境：只把库路径换过去，磁盘上没有真的搬 */
  async migrateProbe(id: string, target: string): Promise<MigratePlan> {
    await delay(200);
    const lib = libraries.find((l) => l.id === id);
    if (!lib) throw new Error(`库不存在: ${id}`);
    if (lib.kind !== "folder") throw new Error("游戏库就是游戏的 addons 目录，不能迁移");
    const mods = modsByLibrary[id] ?? [];
    const bytes = mods.reduce((sum, m) => sum + (m.sizeBytes ?? 0), 0);
    return {
      source: lib.path,
      target,
      files: mods.length * 2,
      bytes,
      sameVolume: lib.path.slice(0, 2).toLowerCase() === target.slice(0, 2).toLowerCase(),
      freeBytes: null,
      linked: 0,
    };
  },

  async migrateLibrary(id: string, target: string): Promise<MigrateOutcome> {
    await delay(700);
    const plan = await this.migrateProbe(id, target);
    const lib = libraries.find((l) => l.id === id);
    if (lib) lib.path = target;
    return {
      plan,
      mode: plan.sameVolume ? "rename" : "copy",
      sourceRemoved: true,
      note: null,
    };
  },

  async openLibrary(): Promise<void> {
    await delay(60);
  },

  async openAddons(): Promise<void> {
    await delay(60);
  },

  async openGameAddons(): Promise<void> {
    await delay(60);
  },

  async reveal(): Promise<void> {
    await delay(60);
  },

  async openPath(): Promise<void> {
    await delay(60);
  },

  async revealPath(): Promise<boolean> {
    await delay(60);
    return true;
  },

  async scan(libraryId?: string | null): Promise<ScanResult> {
    await delay(420);
    return scanResult(libraryId);
  },

  /**
   * 演示模式：本地文件不会真的变，直接把库里同基名的条目原样交回去。
   * 真实路径下这一步会重读这几个包的 meta.json 与目录树。
   */
  async refreshMods(files: string[]): Promise<ModEntry[]> {
    await delay(80);
    const bases = new Set(files.map((f) => vpkVersionBase(f)));
    return Object.values(modsByLibrary)
      .flat()
      .filter((m) => bases.has(vpkVersionBase(m.fileName)));
  },

  /** 演示模式的多版本选择：只记下文件名，同组的条目一起更新（真实路径写 versions.json） */
  async versionPick(fileName: string): Promise<string> {
    await delay(60);
    const picked = basename(fileName).toLowerCase();
    const base = vpkVersionBase(fileName);
    for (const list of Object.values(modsByLibrary)) {
      for (const mod of list) {
        if (vpkVersionBase(mod.fileName) === base) mod.activeVersion = picked;
      }
    }
    return picked;
  },

  /**
   * 演示模式没有真 addons 可搬：只把标记翻过去，并装成「搬了几个」的样子。
   * 真实路径下这一步是复制 / 建链接 + 重写 addonlist。
   */
  async setEnabledMany(files: string[], enabled: boolean, _mode?: InstallMode): Promise<ToggleReport> {
    await delay(160);
    const touched: string[] = [];
    for (const list of Object.values(modsByLibrary)) {
      for (const mod of list) {
        if (!files.includes(mod.fileName)) continue;
        mod.enabled = enabled;
        touched.push(mod.fileName);
      }
    }
    return {
      enabled: enabled ? touched : [],
      disabled: enabled ? [] : touched,
      failed: [],
      installed: touched.length,
      reused: 0,
      removed: [],
      foreign: [],
      addonlistEntries: enabled ? touched.length : null,
      addonlistOk: null,
      addonlistNote: null,
      modes: [["copy", touched.length]],
      fallbackCount: 0,
      fallbacks: [],
      fallbackReason: null,
    };
  },

  async image(): Promise<string | null> {
    await delay(80);
    return null;
  },

  async detail(libraryId: string, fileName: string): Promise<ModDetail> {
    await delay(200);
    const list = modsByLibrary[libraryId] ?? [];
    const entry = list.find((m) => m.fileName === fileName) ?? list[0];
    const info = entry.analysis ?? analysis(3, fileName.includes("3124531"));
    entry.analysis = info;
    return {
      entry: { ...entry },
      description: entry.description ?? "",
      addonInfoRaw: `"AddonInfo"\n{\n\t"addonTitle"\t"${entry.title}"\n\t"addonAuthor"\t"${entry.author ?? ""}"\n\t"addonVersion"\t"1.0"\n}`,
      vpkVersion: 1,
      fileCount: info.fileCount,
      analysis: info,
      mapInfo: null,
      qc: mockQcReport((entry.sizeBytes ?? 0) < 20_000),
    };
  },

  async analyze(libraryId: string, fileName: string): Promise<ModAnalysis> {
    await delay(260);
    const list = modsByLibrary[libraryId] ?? [];
    const entry = list.find((m) => m.fileName === fileName);
    const info = analysis(9, fileName.includes("campaign"));
    if (entry) entry.analysis = info;
    return info;
  },

  async qc(libraryId: string, fileName: string): Promise<QcReport> {
    await delay(160);
    const list = modsByLibrary[libraryId] ?? [];
    const entry = list.find((m) => m.fileName === fileName);
    // 演示数据里没有真 vpk：「特别小」的那些当作无效包，其余给一份健康报告
    const report = mockQcReport((entry?.sizeBytes ?? 0) < 20_000);
    if (entry) entry.qc = mockQcSummary(report);
    return report;
  },

  async weapons(libraryId: string | null | undefined, fileName: string): Promise<WeaponReport> {
    await delay(120);
    void libraryId;
    if (!fileName.toLowerCase().includes("weapon")) {
      return { isWeapon: false, hasVanilla: true, note: null, weapons: [] };
    }
    return mockWeaponReport();
  },

  async weaponSound(
    libraryId: string | null | undefined,
    fileName: string,
    path: string,
  ): Promise<string> {
    await delay(50);
    void libraryId;
    void fileName;
    void path;
    return mockBeepDataUrl();
  },

  async weaponScriptPair(
    libraryId: string | null | undefined,
    fileName: string,
    script: string,
  ): Promise<ScriptPair> {
    await delay(80);
    void libraryId;
    void fileName;
    return mockScriptPair(script);
  },

  async openScriptDiff(
    libraryId: string | null | undefined,
    fileName: string,
    script: string,
    name: string,
  ): Promise<boolean> {
    await delay(20);
    mockDiffTarget = { libraryId: libraryId ?? null, fileName, script, name };
    return true;
  },

  async scriptDiffCurrent(): Promise<ScriptDiffTarget | null> {
    return mockDiffTarget;
  },

  async itemCatalog(): Promise<ItemCatalog> {
    await delay(80);
    const all = mockItemLibrary();
    const counts = new Map<string, { label: string; count: number }>();
    for (const d of all) {
      const c = counts.get(d.category) ?? { label: d.categoryLabel, count: 0 };
      c.count++;
      counts.set(d.category, c);
    }
    return {
      gameDir: "（浏览器演示模式）",
      total: all.length,
      categories: [...counts.entries()].map(([key, v]) => ({ key, label: v.label, count: v.count })),
      items: all.map((d) => ({
        key: d.key,
        name: d.name,
        printName: d.printName,
        script: d.script,
        category: d.category,
        categoryLabel: d.categoryLabel,
        tags: d.tags,
      })),
    };
  },

  async itemDetail(key: string): Promise<ItemDetail> {
    await delay(60);
    const hit = mockItemLibrary().find((d) => d.key === key);
    if (!hit) throw new Error(`没找到物品脚本 ${key}`);
    return hit;
  },

  async itemSound(path: string): Promise<string> {
    await delay(30);
    void path;
    return mockBeepDataUrl();
  },

  async qcMany(libraryId: string | null | undefined, files?: string[] | null): Promise<QcItem[]> {
    await delay(400);
    const list = modsByLibrary[libraryId ?? ""] ?? [];
    const picked = files ? list.filter((m) => files.includes(m.fileName)) : list;
    return picked.map((m) => {
      const report = mockQcReport(m.sizeBytes < 20_000);
      const summary = mockQcSummary(report);
      m.qc = summary;
      return { file: m.fileName, title: m.title, summary, note: null };
    });
  },

  async renameMod(fileName: string, title: string | null): Promise<string | null> {
    await delay(120);
    const clean = title?.trim() || null;
    for (const list of Object.values(modsByLibrary)) {
      const entry = list.find((m) => m.fileName === fileName);
      if (entry) entry.customTitle = clean;
    }
    return clean;
  },

  async reorderMods(order: string[]): Promise<string[]> {
    await delay(120);
    const list = modsByLibrary[activeId ?? "game"] ?? [];
    order.forEach((name, index) => {
      const entry = list.find((m) => m.fileName === name);
      if (entry) entry.priorityRank = index;
    });
    return order;
  },

  async installToGame(libraryId: string, fileName: string): Promise<InstallResult> {
    await delay(420);
    const list = modsByLibrary[libraryId] ?? [];
    const entry = list.find((m) => m.fileName === fileName);
    if (!entry) throw new Error("文件不存在");
    const target = gameMods.find((m) => m.fileName === fileName);
    if (!target) {
      gameMods.push({ ...entry, absPath: `${location.addonsDir}\\${fileName}` });
    }
    return {
      fileName,
      mode: settings.installMode,
      requested: settings.installMode,
      fallback: null,
    };
  },

  async setGameDir(dir: string): Promise<GameLocation> {
    await delay(200);
    settings = { ...settings, gameDir: dir, gameDirSource: "manual" };
    return { ...location, gameDir: dir, source: "manual" };
  },

  async detect(): Promise<GameLocation | null> {
    await delay(500);
    return location;
  },

  async launchGame(options?: string): Promise<LaunchReport> {
    await delay(120);
    // 浏览器里只做界面演示：不真的起进程，按有没有参数回一个形状
    return {
      via: "exe",
      args: options?.trim() ? options.trim().split(/\s+/) : [],
      note: null,
    };
  },

  async syncSteamLaunchOptions(options: string): Promise<SteamLaunchOptionsSync> {
    await delay(300);
    // 演示：浏览器里没有 Steam 配置文件，回一个形状让界面能走完
    const dir = "C:\\Program Files (x86)\\Steam\\userdata\\12345678\\config";
    return {
      path: `${dir}\\localconfig.vdf`,
      accountId: "12345678",
      backup: `${dir}\\localconfig.vdf.saferoom-0.bak`,
      previous: options.trim() ? null : settings.launchOptions || null,
      changed: true,
    };
  },

  async connectServer(_addr?: string): Promise<void> {
    await delay(120);
  },

  async setServerBlocks(blocks: ServerBlockRule[]): Promise<ServerBlockRule[]> {
    await delay(60);
    // 黑名单独立了：规则表不再接收单台条目
    settings = { ...settings, serverBlocks: blocks.filter((r) => r.kind !== "black") };
    return settings.serverBlocks;
  },

  async setServerBlacklist(addrs: string[]): Promise<string[]> {
    await delay(60);
    const out: string[] = [];
    for (const raw of addrs) {
      const value = raw.trim();
      if (!value) continue;
      if (out.some((saved) => saved.toLowerCase() === value.toLowerCase())) continue;
      out.push(value);
    }
    settings = { ...settings, serverBlacklist: out };
    return out;
  },

  async toggleFavorite(addr: string): Promise<string[]> {
    await delay(60);
    const list = settings.favoriteServers ?? [];
    settings = {
      ...settings,
      favoriteServers: list.includes(addr) ? list.filter((a) => a !== addr) : [...list, addr],
    };
    return settings.favoriteServers;
  },

  async backfillTitles(): Promise<number> {
    await delay(120);
    return 0;
  },

  /* ---- MOD 清单（内存态，够界面调试用） ---- */
  async importProbe(paths: string[]): Promise<DroppedFile[]> {
    await delay(80);
    return paths
      .filter((p) => p.toLowerCase().endsWith(".vpk"))
      .map((p) => {
        const fileName = p.split(/[\\/]/).pop() ?? p;
        return {
          path: p,
          fileName,
          size: 12 * 1024 * 1024,
          exists: false,
          sourceKind: "file",
          archiveName: null,
          entryName: null,
        };
      });
  },

  async importVpks(paths: string[], mode: "copy" | "move"): Promise<ImportReport> {
    await delay(200);
    return {
      imported: paths.map((p) => p.split(/[\\/]/).pop() ?? p),
      skipped: [],
      errors: [],
      mode,
      recognized: [],
    };
  },

  /** 演示模式直接报「没有需要整理的」 */
  async organizeLocalMods(): Promise<OrganizeLocalReport> {
    await delay(120);
    return { migrated: [], skipped: [], errors: [] };
  },

  /** 演示模式没有临时目录可清 */
  async importDiscard(): Promise<void> {
    await delay(20);
  },

  /** 演示模式没有后端事件，核对直接当「不用核」处理 */
  async importVerify(_paths: string[]): Promise<void> {
    await delay(40);
  },

  async checkUpdates(_files?: string[] | null): Promise<ModUpdate[]> {
    await delay(600);
    return [];
  },

  /** 演示模式：拿演示数据拼一份「工坊字段」，让详情面板那一段有东西可看 */
  async modMeta(fileName: string): Promise<ModMetaView | null> {
    await delay(60);
    const mod = findMockMod(fileName);
    if (!mod?.isWorkshop) return null;
    return {
      workshopId: mod.workshopId,
      title: mod.workshopTitle,
      cnTitle: mod.cnTitle,
      author: "76561198000000000",
      authorName: mod.author,
      publishedAt: mod.publishedAt,
      addedAt: mod.modifiedAt,
      sourceUrl: mod.workshopId
        ? `https://steamcommunity.com/sharedfiles/filedetails/?id=${mod.workshopId}`
        : null,
      filename: `${mod.workshopId ?? "demo"}.vpk`,
      fileSize: mod.sizeBytes,
      fileUrl: null,
      previewUrl: null,
      subscriptions: 12_840,
      favorited: 982,
      lifetimeSubscriptions: 41_003,
      lifetimeFavorited: 1_260,
      views: 3_120_000,
      rating: 4.6,
      ratingCount: 1284,
      workshopUpdated: mod.publishedAt,
      fileCount: 137,
      description: mod.workshopDescription,
      desc: "（演示数据）这是一段存在 meta.json 里的工坊简介，打开详情不会再联网。",
      descSegs: [],
      descAt: Date.now() - 3_600_000,
    };
  },

  async modDescRefresh(fileName: string): Promise<ModMetaView> {
    await delay(700);
    const meta = await this.modMeta(fileName);
    if (!meta) throw new Error("演示模式：这个 MOD 没有 meta.json");
    return {
      ...meta,
      desc: `（演示数据）刚刚从网页重新获取的简介 · ${new Date().toLocaleTimeString("zh-CN")}`,
      descSegs: [],
      descAt: Date.now(),
    };
  },

  async modMetaRaw(fileName: string): Promise<string | null> {
    const meta = await this.modMeta(fileName);
    if (!meta) return null;
    return JSON.stringify(meta, null, 2);
  },

  async modVerify(file: string): Promise<VerifyReport> {
    await delay(500);
    return {
      file,
      title: findMockMod(file)?.title ?? file,
      workshopId: null,
      localSize: 0,
      sha1: null,
      prevSha1: null,
      contentChanged: false,
      remoteUpdated: 0,
      knownUpdated: null,
      newer: false,
      updated: false,
      queued: false,
      parseError: null,
      fileCount: 0,
      coverFilled: false,
      note: "演示模式不校验",
    };
  },

  /** 演示模式：不真跑，直接给一份「刚做完」的结果，界面能看出卡片长什么样 */
  async verifyAllStart(): Promise<VerifyJobState> {
    await delay(300);
    const now = Date.now();
    return {
      id: `verify-${now}`,
      libraryId: "mock",
      libraryName: "示例库",
      status: "done",
      total: 12,
      done: 12,
      percent: 100,
      current: "",
      message: "校验了 12/12 个 MOD · 2 个发现新版（已加入下载） · 补下 3 张封面",
      ok: 12,
      newer: 2,
      covers: 3,
      invalid: 1,
      failed: 0,
      errors: [],
      startedAt: now - 42_000,
      finishedAt: now,
      cancelling: false,
      steps: { workshop: true, version: true, cover: true, paths: true, sha1: true },
      workers: 4,
      lanes: [],
    };
  },

  async verifyAllState(): Promise<VerifyJobState | null> {
    return null;
  },

  async verifyAllCancel(): Promise<boolean> {
    return false;
  },

  /** 演示模式：给一份「有 3 组冲突」的假报告，界面能看到可视化的样子 */
  async conflictStart(
    listName: string | null,
    selected: string[] | null = null,
  ): Promise<ConflictJobState> {
    await delay(400);
    const now = Date.now();
    const scope = selected?.length ? "selection" : listName ? "list" : "library";
    const files = [
      "models/infected/charger.mdl",
      "materials/models/infected/charger/charger.vmt",
      "sound/npc/charger/scream.wav",
      "scripts/npc_sounds_charger.txt",
      "materials/hud/hud_icons.vtf",
    ];
    return {
      id: `conflict-${now}`,
      libraryId: "mock",
      libraryName: "示例库",
      scope,
      scopeName: listName ?? "",
      status: "done",
      phase: "done",
      total: 4,
      done: 4,
      percent: 100,
      current: "",
      message: "4 个 MOD 里有 3 个撞车，8 条路径被覆盖",
      indexed: 2,
      report: {
        libraryId: "mock",
        libraryName: "示例库",
        scope,
        scopeName: listName ?? "",
        mods: [
          {
            file: "1001.vpk",
            title: "装甲泰坦 (Charger)",
            rank: 1,
            files: 17,
            lost: 0,
            won: 5,
            dup: 0,
            indexed: true,
          },
          {
            file: "1002.vpk",
            title: "Charger 音效重制",
            rank: 2,
            files: 42,
            lost: 3,
            won: 2,
            dup: 0,
            indexed: true,
          },
          {
            file: "1003.vpk",
            title: "HUD 清爽版",
            rank: 3,
            files: 9,
            lost: 2,
            won: 1,
            dup: 0,
            indexed: true,
          },
          {
            file: "1004.vpk",
            title: "Rochelle 米卡莎",
            rank: 4,
            files: 52,
            lost: 3,
            won: 0,
            dup: 0,
            indexed: true,
          },
        ],
        pairs: [
          {
            winner: 0,
            loser: 1,
            count: 3,
            samples: files.slice(0, 3),
          },
          {
            winner: 0,
            loser: 3,
            count: 3,
            samples: files.slice(0, 3),
          },
          {
            winner: 2,
            loser: 3,
            count: 2,
            samples: files.slice(3),
          },
        ],
        dirs: [
          { dir: "models/infected", count: 3 },
          { dir: "materials/models/infected", count: 3 },
          { dir: "sound/npc/charger", count: 1 },
          { dir: "materials/hud", count: 1 },
        ],
        totalPaths: 120,
        uniquePaths: 108,
        conflictEntries: 8,
        conflictPaths: 6,
        duplicateEntries: 12,
        conflictedMods: 3,
        noIndex: 0,
        pairsTruncated: false,
        missingFiles: [],
        notes: [],
        elapsedMs: 1500,
        builtAt: now,
      },
      startedAt: now - 1500,
      finishedAt: now,
      cancelling: false,
    };
  },

  async conflictState(): Promise<ConflictJobState | null> {
    return null;
  },

  async conflictCancel(): Promise<boolean> {
    return false;
  },

  async normalizeMeta(): Promise<MetaNormalizeReport> {
    await delay(400);
    return {
      total: 0,
      withWorkshop: 0,
      created: 0,
      updated: 0,
      unchanged: 0,
      authorsMigrated: 0,
      remoteMissing: 0,
      failed: [],
      note: "演示模式不重刷 meta",
    };
  },

  async modUpdateDownload(
    workshopId: string,
    title: string | null,
    thumb: string | null,
  ): Promise<EnqueueResult> {
    return this.downloadAdd({
      workshopId,
      libraryId: activeId ?? undefined,
      title: title ?? undefined,
      thumb,
    });
  },

  async groupsLoad(): Promise<GroupsFile> {
    await delay(40);
    return mockGroups;
  },

  async groupCreate(name: string, files: string[]): Promise<GroupsFile> {
    await delay(60);
    const key = (f: string) => f.replace(/\\/g, "/").toLowerCase();
    const drop = new Set(files.map(key));
    mockGroups = {
      version: 1,
      groups: [
        ...mockGroups.groups.map((g) => ({
          ...g,
          members: g.members.filter((m) => !drop.has(key(m))),
        })).filter((g) => g.members.length > 0),
        {
          id: `g${Date.now()}`,
          name: name.trim(),
          createdAt: Date.now(),
          source: "manual",
          collectionId: null,
          cover: null,
          members: files.map((f) => f.replace(/\\/g, "/")),
          note: null,
        },
      ],
    };
    return mockGroups;
  },

  async groupRename(id: string, name: string): Promise<GroupsFile> {
    await delay(40);
    mockGroups = {
      ...mockGroups,
      groups: mockGroups.groups.map((g) => (g.id === id ? { ...g, name: name.trim() } : g)),
    };
    return mockGroups;
  },

  async groupDelete(id: string): Promise<GroupsFile> {
    await delay(40);
    mockGroups = { ...mockGroups, groups: mockGroups.groups.filter((g) => g.id !== id) };
    return mockGroups;
  },

  async groupAddMembers(id: string, files: string[]): Promise<GroupsFile> {
    await delay(40);
    const key = (f: string) => f.replace(/\\/g, "/").toLowerCase();
    const drop = new Set(files.map(key));
    mockGroups = {
      ...mockGroups,
      groups: mockGroups.groups.map((g) => {
        const kept = g.members.filter((m) => g.id === id || !drop.has(key(m)));
        if (g.id !== id) return { ...g, members: kept };
        const have = new Set(kept.map(key));
        return { ...g, members: [...kept, ...files.filter((f) => !have.has(key(f)))] };
      }),
    };
    return mockGroups;
  },

  async groupRemoveMembers(id: string, files: string[]): Promise<GroupsFile> {
    await delay(40);
    const key = (f: string) => f.replace(/\\/g, "/").toLowerCase();
    const drop = new Set(files.map(key));
    mockGroups = {
      ...mockGroups,
      groups: mockGroups.groups
        .map((g) => (g.id === id ? { ...g, members: g.members.filter((m) => !drop.has(key(m))) } : g))
        .filter((g) => g.members.length > 0),
    };
    return mockGroups;
  },

  async groupSetMembers(id: string, files: string[]): Promise<GroupsFile> {
    await delay(40);
    mockGroups = {
      ...mockGroups,
      groups: mockGroups.groups.map((g) => (g.id === id ? { ...g, members: files } : g)),
    };
    return mockGroups;
  },

  async modsSha1(files: string[]): Promise<Sha1Result[]> {
    await delay(200);
    return files.map((file) => ({ file, sha1: null, error: "演示模式不算 sha1" }));
  },

  async listsLoad(): Promise<ModList[]> {
    await delay(60);
    return mockLists;
  },

  async listCreate(name: string): Promise<ModList> {
    await delay(80);
    const created: ModList = {
      id: `l${Date.now()}`,
      name: name.trim(),
      mods: [],
      createdAt: Date.now(),
      updatedAt: Date.now(),
      note: null,
    };
    mockLists = [...mockLists, created];
    return created;
  },

  async listRename(id: string, name: string): Promise<ModList[]> {
    await delay(60);
    mockLists = mockLists.map((l) => (l.id === id ? { ...l, name: name.trim() } : l));
    return mockLists;
  },

  async listDelete(id: string): Promise<ModList[]> {
    await delay(60);
    mockLists = mockLists.filter((l) => l.id !== id);
    return mockLists;
  },

  async listAddMods(id: string, mods: ListItem[]): Promise<ModList[]> {
    await delay(60);
    mockLists = mockLists.map((l) => {
      if (l.id !== id) return l;
      const seen = new Set(l.mods.map((m) => m.file.toLowerCase()));
      const next = [...l.mods];
      for (const item of mods) {
        if (!seen.has(item.file.toLowerCase())) next.push(item);
      }
      return { ...l, mods: next };
    });
    return mockLists;
  },

  async listRemoveMod(id: string, file: string): Promise<ModList[]> {
    await delay(60);
    mockLists = mockLists.map((l) =>
      l.id === id ? { ...l, mods: l.mods.filter((m) => m.file !== file) } : l,
    );
    return mockLists;
  },

  async listRemoveMods(id: string, files: string[]): Promise<ModList[]> {
    await delay(60);
    const drop = new Set(files.map((f) => f.replace(/\\/g, "/").toLowerCase()));
    mockLists = mockLists.map((l) =>
      l.id === id
        ? { ...l, mods: l.mods.filter((m) => !drop.has(m.file.replace(/\\/g, "/").toLowerCase())) }
        : l,
    );
    return mockLists;
  },

  async listImport(name: string, mods: ListItem[]): Promise<ModList> {
    await delay(120);
    const created: ModList = {
      id: `l${Date.now()}`,
      name: name.trim() || "导入的清单",
      mods,
      createdAt: Date.now(),
      updatedAt: Date.now(),
      note: "从分享码导入",
    };
    mockLists = [...mockLists, created];
    return created;
  },

  async listPrune(id: string): Promise<ModList[]> {
    await delay(60);
    return mockLists.map((l) => (l.id === id ? l : l));
  },

  async listReorder(id: string, files: string[]): Promise<ModList[]> {
    await delay(60);
    mockLists = mockLists.map((l) => {
      if (l.id !== id) return l;
      const byFile = new Map(l.mods.map((m) => [m.file.toLowerCase(), m]));
      const next: ListItem[] = [];
      for (const f of files) {
        const item = byFile.get(f.toLowerCase());
        if (item) {
          next.push(item);
          byFile.delete(f.toLowerCase());
        }
      }
      for (const rest of byFile.values()) next.push(rest);
      return { ...l, mods: next };
    });
    return mockLists;
  },

  async deleteMod(libraryId: string | null | undefined, fileName: string): Promise<ModEntry[]> {
    await delay(80);
    return (await this.scan(libraryId)).mods.filter((m) => m.fileName !== fileName);
  },

  async serverDetail(addr: string): Promise<ServerDetail> {
    await delay(500);
    return {
      info: {
        addr,
        name: "【CN】安全屋 #1 合作专家",
        map: "c8m2_subway",
        game: "left4dead2",
        players: 6,
        maxPlayers: 8,
        bots: 0,
        pingMs: 38,
        vac: true,
        password: false,
        version: "2.2.3.4",
        dedicated: "d",
        os: "l",
        pinged: true,
        keywords: "coop,hard",
        online: true,
      },
      players: [
        { index: 0, name: "橙子", score: 128, duration: 1832 },
        { index: 1, name: "SkyBoxer", score: 96, duration: 1204 },
        { index: 2, name: "求生之路", score: 54, duration: 640 },
        { index: 3, name: "Bill", score: 31, duration: 210 },
      ],
      playersError: null,
      rules: [
        { key: "mp_gamemode", value: "coop" },
        { key: "z_difficulty", value: "Hard" },
        { key: "sv_cheats", value: "0" },
        { key: "sv_tags", value: "coop,hard" },
        { key: "hostname", value: "【CN】安全屋 #1 合作专家" },
      ],
      rulesError: null,
    };
  },

  async browseServers(_region?: string): Promise<ServerInfo[]> {    await delay(900);
    return [
      {
        addr: "203.0.113.10:27015",
        name: "【CN】安全屋 #1 合作专家",
        map: "c8m2_subway",
        game: "Left 4 Dead 2",
        players: 6,
        maxPlayers: 8,
        bots: 0,
        pingMs: 38,
        vac: true,
        password: false,
        version: "2.2.3.4",
        dedicated: "d",
        os: "l",
        pinged: true,
        keywords: "coop,hard",
        online: true,
      },
      {
        addr: "203.0.113.24:27015",
        name: "【CN】生存模式竞技场",
        map: "c1m4_atrium",
        game: "Left 4 Dead 2",
        players: 12,
        maxPlayers: 16,
        bots: 0,
        pingMs: 52,
        vac: false,
        password: false,
        version: "2.2.3.4",
        dedicated: "d",
        os: "l",
        pinged: true,
        keywords: "survival",
        online: true,
      },
      {
        addr: "198.51.100.7:27016",
        name: "Realism Versus 24/7",
        map: "c5m1_waterfront",
        game: "Left 4 Dead 2",
        players: 2,
        maxPlayers: 8,
        bots: 4,
        pingMs: 180,
        vac: true,
        password: true,
        version: "2.2.3.4",
        dedicated: "d",
        os: "l",
        pinged: true,
        keywords: "versus,realism",
        online: true,
      },
      {
        // 中文服常见的上报写法：「战役名 [关卡中文名]」，没有序号。
        // 地图分组要能把它认成官方 c3m2，而不是塞进「第三方地图」
        addr: "192.0.2.66:27015",
        name: "【CN】沼泽激战 8人合作",
        map: "沼泽激战 [沼泽]",
        game: "Left 4 Dead 2",
        players: 6,
        maxPlayers: 8,
        bots: 0,
        pingMs: 46,
        vac: true,
        password: false,
        version: "2.2.3.4",
        dedicated: "d",
        os: "l",
        pinged: true,
        keywords: "coop",
        online: true,
      },
    ];
  },

  async queryServers(addrs: string[]): Promise<ServerInfo[]> {
    await delay(500);
    if (!addrs.length) throw new Error("没有有效的服务器地址");
    return (await this.browseServers()).filter((s) => addrs.includes(s.addr));
  },

  async workshopResolve(input: string): Promise<WorkshopLookup> {
    await delay(700);
    const id = input.match(/\d{5,}/)?.[0] ?? demoWorkshopItem.id;
    if (/nothing|bad/i.test(input)) throw new Error("找不到这个工坊物品，可能已被删除");
    if (id === demoCollection.id || /collection|合集/i.test(input)) {
      return { kind: "collection", ...demoCollection };
    }
    return { kind: "item", ...demoWorkshopItem, id };
  },

  async downloadAdd(payloadIn: {
    workshopId: string;
    libraryId?: string;
    title?: string;
    thumb?: string | null;
    directUrl?: string | null;
  }): Promise<EnqueueResult> {
    await delay(80);
    const lib = libraries.find((l) => l.id === (payloadIn.libraryId ?? activeId)) ?? currentLibrary();
    // 和后端一样：同一个库、同一个物品还在队列里就复用，不再新建一条
    const existing = tasks.find(
      (t) =>
        t.workshopId === payloadIn.workshopId &&
        t.libraryId === lib.id &&
        ["queued", "resolving", "downloading", "copying", "paused"].includes(t.status),
    );
    if (existing) return { task: { ...existing }, created: false };
    const task: DownloadTask = {
      key: `${payloadIn.workshopId}-${Date.now()}-${seq++}`,
      workshopId: payloadIn.workshopId,
      title: payloadIn.title?.trim() || `工坊物品 ${payloadIn.workshopId}`,
      thumb: payloadIn.thumb ?? null,
      libraryId: lib.id,
      libraryName: lib.name,
      status: "queued",
      percent: 0,
      message: "排队中…",
      bytesDone: 0,
      bytesTotal: 0,
      speed: 0,
      threads: 0,
      chunks: [],
      source: null,
      proxy: null,
      cdnIp: null,
      cdnGeo: null,
      files: [],
      filesPresent: true,
      error: null,
      createdAt: Date.now(),
      startedAt: null,
      finishedAt: null,
      items: [],
      groupName: null,
      collectionId: null,
      parent: null,
    };
    tasks.unshift(task);
    const timer = setInterval(() => {
      tickDemo();
      if (tasks.every((t) => !["queued", "resolving", "downloading"].includes(t.status))) {
        clearInterval(timer);
      }
    }, 700);
    return { task: { ...task }, created: true };
  },

  async downloadGroupAdd(payload: {
    name: string;
    items: { workshopId: string; title: string; thumb: string | null; bytesTotal: number }[];
  }): Promise<EnqueueResult> {
    await delay(80);
    const lib = currentLibrary();
    const key = `group-${Date.now()}`;
    const task: DownloadTask = {
      key,
      workshopId: key,
      title: payload.name,
      thumb: payload.items[0]?.thumb ?? null,
      libraryId: lib.id,
      libraryName: lib.name,
      status: "grouping",
      percent: 0,
      message: `0/${payload.items.length} 个文件完成`,
      bytesDone: 0,
      bytesTotal: payload.items.reduce((sum, i) => sum + i.bytesTotal, 0),
      speed: 0,
      threads: 0,
      chunks: [],
      source: null,
      proxy: null,
      cdnIp: null,
      cdnGeo: null,
      files: [],
      filesPresent: true,
      error: null,
      createdAt: Date.now(),
      startedAt: null,
      finishedAt: null,
      items: payload.items.map((i) => ({
        workshopId: i.workshopId,
        title: i.title,
        status: "queued",
        bytesTotal: i.bytesTotal,
        file: null,
        error: null,
        taskKey: null,
      })),
      groupName: payload.name,
      collectionId: null,
      parent: null,
    };
    tasks.push(task);
    return { task, created: true };
  },

  async downloads(): Promise<DownloadTask[]> {
    await delay(40);
    return tasks.map((t) => ({ ...t }));
  },

  async cancelDownload(key: string): Promise<boolean> {
    const task = tasks.find((t) => t.key === key);
    if (!task) return false;
    task.status = "canceled";
    task.message = "已取消";
    task.speed = 0;
    return true;
  },

  async retryDownload(key: string): Promise<boolean> {
    const task = tasks.find((t) => t.key === key);
    if (!task) return false;
    task.status = "queued";
    task.percent = 0;
    task.bytesDone = 0;
    task.speed = 0;
    task.error = null;
    task.proxy = null;
    task.message = "排队中…";
    return true;
  },

  async retryAllDownloads(): Promise<number> {
    let n = 0;
    // 与后端 retry_all 同口径：只看顶层任务；合集只重试没成的子项
    for (const task of tasks.filter((t) => !t.parent)) {
      if (task.status !== "error" && task.status !== "canceled") continue;
      const isGroup = task.items.length > 0;
      const targets = isGroup
        ? task.items.filter((it) => it.taskKey && ["error", "canceled"].includes(it.status))
        : [{ taskKey: task.key, status: task.status }];
      let any = false;
      for (const it of targets) {
        if (!it.taskKey) continue;
        const child = tasks.find((t) => t.key === it.taskKey);
        if (!child) continue;
        child.status = "queued";
        child.percent = 0;
        child.bytesDone = 0;
        child.speed = 0;
        child.error = null;
        child.proxy = null;
        child.message = "排队中…";
        any = true;
      }
      if (isGroup && any) {
        task.status = "grouping";
        task.message = "准备下载…";
      }
      if (any) n += 1;
    }
    return n;
  },

  async pauseDownload(key: string): Promise<boolean> {
    const task = tasks.find((t) => t.key === key);
    if (!task) return false;
    if (task.status !== "queued" && !["resolving", "downloading", "copying"].includes(task.status)) {
      return false;
    }
    task.status = "paused";
    task.message = "已暂停，进度已保留";
    task.speed = 0;
    for (const c of task.chunks) c.speed = 0;
    return true;
  },

  async resumeDownload(key: string): Promise<boolean> {
    const task = tasks.find((t) => t.key === key);
    if (!task || task.status !== "paused") return false;
    task.status = "queued";
    task.message = task.bytesDone > 0 ? "排队中…（接着上次进度）" : "排队中…";
    return true;
  },

  async pauseAllDownloads(): Promise<number> {
    let n = 0;
    for (const task of tasks) {
      if (["queued", "resolving", "downloading", "copying"].includes(task.status)) {
        task.status = "paused";
        task.message = "已暂停";
        task.speed = 0;
        for (const c of task.chunks) c.speed = 0;
        n += 1;
      }
    }
    return n;
  },

  async resumeAllDownloads(): Promise<number> {
    let n = 0;
    for (const task of tasks) {
      if (task.status === "paused") {
        task.status = "queued";
        task.message = "排队中…";
        n += 1;
      }
    }
    return n;
  },

  async cancelAllDownloads(): Promise<number> {
    let n = 0;
    for (const task of tasks) {
      if (["queued", "resolving", "downloading", "copying", "paused"].includes(task.status)) {
        task.status = "canceled";
        task.message = "已取消";
        task.speed = 0;
        n += 1;
      }
    }
    return n;
  },

  async removeDownload(key: string): Promise<boolean> {
    const index = tasks.findIndex((t) => t.key === key);
    if (index < 0) return false;
    tasks.splice(index, 1);
    return true;
  },

  async clearDownloads(): Promise<number> {
    const before = tasks.length;
    for (let i = tasks.length - 1; i >= 0; i -= 1) {
      if (["done", "error", "canceled"].includes(tasks[i].status)) tasks.splice(i, 1);
    }
    return before - tasks.length;
  },

  async sprayBuild(payloadIn: {
    name: string;
    title: string;
    frames?: string[];
  }): Promise<SprayResult> {
    await delay(700);
    return {
      path: `E:\\L4D2-MODS\\${payloadIn.name}.vpk`,
      fileName: `${payloadIn.name}.vpk`,
      bytes: 420_000 + (payloadIn.frames?.length ?? 1) * 12_000,
      textureName: payloadIn.name,
      count: 1,
    };
  },

  async sprayStageItem(payloadIn: {
    session: string;
    name: string;
    frames: string[];
    animated: boolean;
    vmt?: boolean;
  }): Promise<SprayStageResult> {
    await delay(120);
    const vtfBytes = 48_000 + Math.max(1, payloadIn.frames.length) * 8_000;
    return {
      session: payloadIn.session || "mock-session",
      name: payloadIn.name,
      vtfBytes,
      vmtBytes: payloadIn.vmt === false ? 0 : 220,
      frames: Math.max(1, payloadIn.frames.length),
      overLimit: vtfBytes > 512 * 1024,
    };
  },

  async sprayPackFinish(payloadIn: {
    items: { name: string; label: string }[];
    mode?: "vpk" | "files";
    fileName?: string;
  }): Promise<SprayResult> {
    await delay(500);
    const stem = payloadIn.fileName || payloadIn.items[0]?.name || "spray";
    const count = payloadIn.items.length;
    return {
      path: `E:\\L4D2-MODS\\${stem}.vpk`,
      fileName: `${stem}.vpk`,
      bytes: 300_000 + count * 90_000,
      textureName: payloadIn.items[0]?.name ?? stem,
      count,
    };
  },

  async sprayAbort(): Promise<void> {
    await delay(20);
  },

  async sprayPlan(payloadIn: {
    name: string;
    title: string;
    width: number;
    height: number;
    format: string;
    mipmaps: boolean;
    animated: boolean;
    frameCount: number;
    coverBytes?: number;
    /** 关掉 VMT 时只算 vtf + addoninfo（+ 封面） */
    vmt?: boolean;
    items?: { name: string; label: string; frameCount: number; animated: boolean }[];
  }): Promise<SprayPlan> {
    await delay(60);
    const w = payloadIn.width;
    const h = payloadIn.height;
    /** 每帧数据量与后端保持一致：DXT 按 4×4 块算，未压缩按像素算 */
    const blockBytes = (cw: number, ch: number): number => {
      if (payloadIn.format === "dxt1") return Math.ceil(cw / 4) * Math.ceil(ch / 4) * 8;
      if (payloadIn.format === "dxt5") return Math.ceil(cw / 4) * Math.ceil(ch / 4) * 16;
      return cw * ch * (payloadIn.format === "bgr888" ? 3 : 4);
    };
    let px = blockBytes(w, h);
    if (payloadIn.mipmaps) {
      let cw = w;
      let ch = h;
      const minSide = payloadIn.format.startsWith("dxt") ? 4 : 1;
      while (cw > minSide || ch > minSide) {
        cw = Math.max(minSide, cw >> 1);
        ch = Math.max(minSide, ch >> 1);
        px += blockBytes(cw, ch);
      }
    }
    const withVmt = payloadIn.vmt !== false;
    const addonInfoBytes = 180;
    const mipCount = payloadIn.mipmaps
      ? Math.max(1, Math.round(Math.log2(Math.max(w, h))) + 1)
      : 1;
    const coverBytes = payloadIn.coverBytes ?? 0;
    const vmtFor = (name: string, animated: boolean, frames: number) =>
      withVmt
        ? `"UnlitGeneric"\n{\n\t"$basetexture" "vgui/logos/${name}"\n\t"$translucent" "1"\n\t"$vertexalpha" "1"\n\t"$nolod" "1"${animated && frames > 1 ? '\n\t"Proxies"\n\t{\n\t\t"AnimatedTexture"\n\t\t{\n\t\t\t"animatedTextureVar" "$basetexture"\n\t\t}\n\t}' : ""}\n}\n`
        : "";

    // 多张：逐张算，总量是各张之和（清单按行数增长）
    if (payloadIn.items?.length) {
      const plans: SprayPlanItem[] = payloadIn.items.map((it) => {
        const frames = Math.max(1, it.frameCount);
        const vtfBytes = 80 + px * frames;
        const vmtBytes = withVmt ? 220 : 0;
        return {
          name: it.name,
          label: it.label || it.name,
          vtfBytes,
          vmtBytes,
          frames,
          overLimit: vtfBytes > 512 * 1024,
          vmt: vmtFor(it.name, it.animated, frames),
        };
      });
      const vtfBytes = plans.reduce((s, p) => s + p.vtfBytes, 0);
      const vmtBytes = plans.reduce((s, p) => s + p.vmtBytes, 0);
      const frames = plans.reduce((s, p) => s + p.frames, 0);
      const manifestBytes = 96 + (plans.length - 1) * 48;
      return {
        vmt: plans[0]?.vmt ?? "",
        vtfBytes,
        vmtBytes,
        addonInfoBytes,
        manifestBytes,
        vpkBytes: vtfBytes + vmtBytes + addonInfoBytes + manifestBytes + coverBytes,
        mipCount,
        frames,
        coverBytes,
        l4d2Limit: 512 * 1024,
        items: plans,
      };
    }

    const frames = Math.max(1, payloadIn.frameCount);
    const vtfBytes = 80 + px * frames;
    const vmtBytes = withVmt ? 220 : 0;
    const manifestBytes = 96;
    return {
      vmt: vmtFor(payloadIn.name, payloadIn.animated, frames),
      vtfBytes,
      vmtBytes,
      addonInfoBytes,
      manifestBytes,
      vpkBytes: vtfBytes + vmtBytes + addonInfoBytes + manifestBytes + coverBytes,
      mipCount,
      frames,
      coverBytes,
      l4d2Limit: 512 * 1024,
      items: [
        {
          name: payloadIn.name,
          label: payloadIn.title || payloadIn.name,
          vtfBytes,
          vmtBytes,
          frames,
          overLimit: vtfBytes > 512 * 1024,
          vmt: vmtFor(payloadIn.name, payloadIn.animated, frames),
        },
      ],
    };
  },

  async vpkSummary(path: string): Promise<VpkSummary> {
    await delay(400);
    return {
      path,
      fileName: path.split(/[\\/]/).pop() ?? "demo.vpk",
      version: 1,
      fileCount: 4,
      totalBytes: 1_240_000,
      storedBytes: 980_000,
      root: {
        name: path.split(/[\\/]/).pop() ?? "demo.vpk",
        kind: "dir",
        crc: 0,
        size: 1_240_000,
        path: "",
        children: [
          {
            name: "materials",
            kind: "dir",
            crc: 0,
            size: 1_100_000,
            path: "materials",
            children: [
              {
                name: "vgui",
                kind: "dir",
                crc: 0,
                size: 1_100_000,
                path: "materials/vgui",
                children: [
                  {
                    name: "logos",
                    kind: "dir",
                    crc: 0,
                    size: 1_100_000,
                    path: "materials/vgui/logos",
                    children: [
                      { name: "logo.vtf", crc: 0xC3A1B2D4, kind: "file", size: 1_050_000, path: "materials/vgui/logos/logo.vtf", children: [] },
                      { name: "logo.vmt", crc: 0x1A2B3C4D, kind: "file", size: 180, path: "materials/vgui/logos/logo.vmt", children: [] },
                    ],
                  },
                ],
              },
            ],
          },
          {
            name: "scripts",
            kind: "dir",
            crc: 0,
            size: 200,
            path: "scripts",
            children: [
              { name: "sprays_manifest.txt", crc: 0x5E1F0B22, kind: "file", size: 96, path: "scripts/sprays_manifest.txt", children: [] },
            ],
          },
          { name: "addoninfo.txt", crc: 0x9F8E7D6C, kind: "file", size: 180, path: "addoninfo.txt", children: [] },
        ],
      },
    };
  },

  async vpkEntryRead(_path: string, entry: string): Promise<VpkEntryView> {
    await delay(120);

    // 演示模式也给一条能看的图片 / 能听的音频，否则这两个预览分支在浏览器里没法验
    if (/\.(jpe?g|png|gif|webp|bmp)$/i.test(entry)) {
      const svg = `<svg xmlns="http://www.w3.org/2000/svg" width="512" height="288">
        <defs><linearGradient id="g" x1="0" y1="0" x2="1" y2="1">
          <stop offset="0" stop-color="#3a4250"/><stop offset="1" stop-color="#1d2229"/>
        </linearGradient></defs>
        <rect width="512" height="288" fill="url(#g)"/>
        <text x="256" y="140" fill="#c8d2e0" font-family="monospace" font-size="22" text-anchor="middle">addonimage 预览</text>
        <text x="256" y="170" fill="#7d8798" font-family="monospace" font-size="13" text-anchor="middle">演示模式 · 512 × 288</text>
      </svg>`;
      return {
        path: entry,
        bytes: 240_640,
        crc: 0xC3A1B2D4,
        kind: "image",
        text: null,
        truncated: false,
        kv: [],
        json: null,
        media: {
          mime: "image/svg+xml",
          dataUrl: `data:image/svg+xml,${encodeURIComponent(svg)}`,
          width: 512,
          height: 288,
          audio: null,
        },
        note: null,
      };
    }
    if (/\.(wav|mp3|ogg|mid|midi|flac)$/i.test(entry)) {
      return {
        path: entry,
        bytes: 96_256,
        crc: 0x55667788,
        kind: "audio",
        text: null,
        truncated: false,
        kv: [],
        json: null,
        media: {
          mime: "audio/wav",
          dataUrl: demoWav(),
          width: null,
          height: null,
          audio: demoAudioInfo(),
        },
        note: null,
      };
    }

    const isAddon = entry.endsWith("addoninfo.txt");
    const text = isAddon
      ? '"AddonInfo"\n{\n\t"addonSteamAppID"\t"550"\n\t"title"\t"演示 Mod"\n\t"description"\t"浏览器预览模式下的假数据"\n}\n'
      : `// ${entry}\n`;
    return {
      path: entry,
      bytes: text.length,
      crc: isAddon ? 0x9F8E7D6C : 0x0BADF00D,
      kind: isAddon ? "kv" : "text",
      text,
      truncated: false,
      kv: isAddon
        ? [
            { key: "AddonInfo.addonSteamAppID", value: "550" },
            { key: "AddonInfo.title", value: "演示 Mod" },
            { key: "AddonInfo.description", value: "浏览器预览模式下的假数据" },
          ]
        : [],
      json: isAddon
        ? JSON.stringify(
            {
              AddonInfo: {
                addonSteamAppID: "550",
                title: "演示 Mod",
                description: "浏览器预览模式下的假数据",
              },
            },
            null,
            2,
          )
        : null,
      media: null,
      note: null,
    };
  },

  async vpkExtract(
    _path: string,
    outDir: string,
  ): Promise<{ files: number; bytes: number; outDir: string; conflicts: string[] }> {
    await delay(600);
    return { files: 3, bytes: 1_240_000, outDir, conflicts: [] };
  },

  async vpkExtractEntry(_path: string, _entry: string, _outFile: string): Promise<number> {
    await delay(300);
    return 4096;
  },

  async vpkExtractTree(
    _path: string,
    _prefix: string,
    outDir: string,
  ): Promise<{ files: number; bytes: number; outDir: string; conflicts: string[] }> {
    await delay(500);
    return { files: 3, bytes: 1_240_000, outDir, conflicts: [] };
  },

  async vpkPack(dir: string, outPath: string): Promise<{ files: number; bytes: number; outPath: string }> {
    await delay(600);
    return { files: 3, bytes: 1_200_000, outPath: outPath || `${dir}.vpk` };
  },

  async vtfInspect(source: VtfSource): Promise<VtfInfo> {
    await delay(260);
    const width = 256;
    const height = 256;
    const levels = [256, 128, 64, 32, 16, 8, 4];
    let cursor = 80;
    const mips = levels.map((size, level) => {
      const blocks = Math.ceil(size / 4) ** 2;
      const bytes = blocks * 16;
      const row = {
        level,
        width: size,
        height: size,
        offset: 0,
        bytes,
      };
      cursor += bytes;
      return row;
    });
    // 倒序摆放：最小层紧跟数据区
    let at = 80;
    for (let i = mips.length - 1; i >= 0; i -= 1) {
      mips[i].offset = at;
      at += mips[i].bytes;
    }
    const imageBytes = at - 80;
    const name = source.kind === "vpk" ? (source.entry.split("/").pop() ?? "texture.vtf") : "demo_spray.vtf";

    return {
      name,
      origin: source.kind === "vpk" ? `${source.vpk} → ${source.entry}` : source.path,
      sourceKind: source.kind === "vpk" ? "vpk" : "file",
      fileBytes: 349_600,
      version: "7.2",
      major: 7,
      minor: 2,
      headerSize: 80,
      expectedHeaderSize: 80,
      width,
      height,
      depth: 1,
      frames: 1,
      startFrame: 0,
      flags: 0x200c,
      flagRows: [
        { bit: 0x0004, name: "CLAMPS", set: true },
        { bit: 0x0008, name: "CLAMPT", set: true },
        { bit: 0x2000, name: "EIGHTBITALPHA", set: true },
        { bit: 0x1000, name: "ONEBITALPHA", set: false },
        { bit: 0x0100, name: "NOMIP", set: false },
        { bit: 0x4000, name: "ENVMAP", set: false },
      ],
      reflectivity: [0.3748, 0.4475, 0.3091],
      bumpScale: 1,
      imageFormat: 15,
      imageFormatName: "DXT5",
      mipCount: 7,
      maxMips: 7,
      lowResFormat: 13,
      lowResFormatName: "DXT1",
      lowResWidth: 16,
      lowResHeight: 16,
      faces: 1,
      isCube: false,
      resources: [],
      mips,
      thumbnail: {
        offset: 80,
        bytes: 128,
        width: 16,
        height: 16,
        formatName: "DXT1",
        preview: fakeVtfPreview(16, 16, 0, 0),
      },
      imageOffset: 208,
      imageBytes,
      layout: [
        { label: "头部", kind: "header", offset: 0, bytes: 80 },
        { label: "缩略图", kind: "thumb", offset: 80, bytes: 128 },
        { label: "图像数据（mip 链）", kind: "image", offset: 208, bytes: imageBytes },
      ],
      trailingBytes: 0,
      computedBytes: 208 + imageBytes,
      checks: [
        { key: "pot", label: "宽高是 2 的幂", ok: true, detail: "引擎按 POT 采样，没问题" },
        { key: "size", label: "边长 ≤ 512", ok: true, detail: "256×256 在喷漆上限内" },
        { key: "limit", label: "体积 < 512 KB", ok: true, detail: "当前 341.4 KB" },
        { key: "alpha", label: "带 alpha", ok: true, detail: "DXT5 + flags 里 alpha 位正常" },
        { key: "square", label: "正方形", ok: true, detail: "喷漆按正方形投影，比例正确" },
        { key: "mips", label: "完整 mip 链", ok: true, detail: "7 级" },
        { key: "version", label: "L4D2 能吃这个版本", ok: true, detail: "7.2" },
      ],
      warnings: [],
      headerDump: Array.from({ length: 80 }, (_, i) => (i === 0 ? 0x56 : i === 1 ? 0x54 : i === 2 ? 0x46 : 0)),
      preview: fakeVtfPreview(width, height, 0, 0),
    };
  },

  async vtfPreview(_source: VtfSource, level: number, frame: number): Promise<VtfPreview> {
    await delay(80);
    const size = Math.max(4, 256 >> level);
    return fakeVtfPreview(size, size, level, frame);
  },

  async setUiPrefs(prefs: {
    tagLang?: "zh" | "en";
    tagSource?: "workshop" | "content";
    modTextLang?: "zh" | "original";
    serverRegion?: string;
    serverFilters?: ServerFilters;
    serverPageSize?: number;
    startView?: string;
    bulkConfirmThreshold?: number;
    experimentalFeatures?: boolean;
  }): Promise<Settings> {
    await delay(80);
    settings = { ...settings, ...prefs };
    return settings;
  },

  /** 浏览器里只折叠空白，和后端 normalize_launch_options 保持一致的观感 */
  async setLaunchOptions(options: string): Promise<Settings> {
    await delay(120);
    settings = { ...settings, launchOptions: options.split(/\s+/).filter(Boolean).join(" ") };
    return settings;
  },

  async setCloseBehavior(behavior: CloseBehavior): Promise<Settings> {
    await delay(60);
    settings = { ...settings, closeBehavior: behavior };
    return settings;
  },

  async setCoverFit(slot: CoverFitSlot, mode: CoverFitMode): Promise<Settings> {
    await delay(60);
    settings = { ...settings, coverFit: { ...settings.coverFit, [slot]: mode } };
    return settings;
  },

  async setDownloadBlock(mb: number): Promise<number> {
    settings = { ...settings, downloadBlockMb: mb };
    return mb;
  },

  async setDownloadStrategy(strategy: DownloadStrategy): Promise<DownloadStrategy> {
    await delay(80);
    settings = { ...settings, downloadStrategy: strategy };
    return strategy;
  },

  async setDownloadThreads(threads: number): Promise<number> {
    await delay(80);
    settings = { ...settings, downloadThreads: threads };
    return threads;
  },

  async setDownloadConcurrency(count: number): Promise<number> {
    await delay(80);
    settings = { ...settings, maxConcurrentDownloads: count };
    return count;
  },

  async setDownloadVerify(enabled: boolean): Promise<boolean> {
    await delay(80);
    settings = { ...settings, verifyDownloads: enabled };
    return enabled;
  },

  async setInstallMode(mode: InstallMode): Promise<InstallMode> {
    await delay(80);
    settings = { ...settings, installMode: mode };
    return mode;
  },

  async setProxy(proxy: string): Promise<string | null> {
    await delay(80);
    settings = {
      ...settings,
      proxy: proxy || null,
      proxyMode: proxy ? "http" : "none",
    };
    return proxy || null;
  },

  async setProxyMode(mode: ProxyMode): Promise<Settings> {
    await delay(120);
    if (mode === "http" && !settings.proxy) throw new Error("请先填写 HTTP 代理地址");
    // 全局代理与 Steam 浏览加速相互独立：这里只改全局代理，不动 Steam 浏览加速状态
    settings = { ...settings, proxyMode: mode };
    return { ...settings };
  },

  async setSteamAccel(enabled: boolean): Promise<Settings> {
    await delay(180);
    settings = { ...settings, steamAccel: enabled, ipOptimize: enabled ? true : settings.ipOptimize };
    mockAccel = enabled
      ? {
          ...mockAccel,
          running: true,
          startedAt: mockAccel.startedAt ?? Date.now(),
          requests: mockAccel.running ? mockAccel.requests : 0,
          failures: 0,
          error: null,
        }
      : { ...mockAccel, running: false, startedAt: null, requests: 0, failures: 0, error: null };
    return { ...settings };
  },

  async workshopBrowse(query: {
    page?: number;
    sort?: string;
    search?: string;
    tags?: string[];
    matchAll?: boolean;
    excludedTags?: string[];
    recentVotes?: boolean;
    cursor?: string | null;
    filetype?: number;
  }): Promise<BrowsePage> {
    await delay(420);
    const perPage = 100;
    const page = query.page ?? 1;
    const keyword = (query.search ?? "").trim().toLowerCase();
    const tags = query.tags ?? [];
    const excluded = (query.excludedTags ?? []).filter((t) => !tags.includes(t));
    const wantCollection = (query.filetype ?? 0) === 1;

    const items = demoBrowseItems.filter((item) => {
      if (item.isCollection !== wantCollection) return false;
      if (keyword && !item.title.toLowerCase().includes(keyword)) return false;
      if (excluded.some((tag) => item.tags.includes(tag))) return false;
      if (tags.length) {
        return query.matchAll
          ? tags.every((tag) => item.tags.includes(tag))
          : tags.some((tag) => item.tags.includes(tag));
      }
      return true;
    });

    return {
      total: items.length,
      page,
      perPage,
      items: items.slice((page - 1) * perPage, page * perPage),
      // 演示数据只有几页，用不到 cursor 深分页
      nextCursor: null,
    };
  },

  async setRequestMode(mode: RequestMode, key: string | null): Promise<Settings> {
    await delay(80);
    if (mode !== REQUEST_MODE_ANONYMOUS && mode !== REQUEST_MODE_OWN_KEY) {
      throw new Error("访问模式只能是「匿名」或「API」");
    }
    let saved: string | null = null;
    if (mode === REQUEST_MODE_OWN_KEY) {
      const raw = (key ?? settings.steamApiKey ?? "").trim();
      if (!/^[0-9a-fA-F]{32}$/.test(raw)) {
        throw new Error("API 模式需要 32 位十六进制的 Steam Web API Key");
      }
      saved = raw.toLowerCase();
    }
    settings = {
      ...settings,
      requestMode: mode,
      steamApiKey: saved,
      firstRunDone: true,
    };
    return settings;
  },

  async setSteamKey(key: string): Promise<boolean> {
    await delay(80);
    const value = key.trim() || null;
    settings = {
      ...settings,
      steamApiKey: value,
      requestMode: value ? settings.requestMode : REQUEST_MODE_ANONYMOUS,
    };
    return value !== null;
  },

  async setWorkshopRelay(relay: string): Promise<string> {
    await delay(80);
    const raw = relay.trim().replace(/\/+$/, "");
    // 和 Rust 端一致：`direct` 存小写哨兵，空串照存（读取时按内置中转处理）
    const value = raw.toLowerCase() === WORKSHOP_RELAY_DIRECT ? WORKSHOP_RELAY_DIRECT : raw;
    settings = { ...settings, workshopRelay: value };
    return value;
  },

  async verifySteamKey(key: string | null): Promise<ProbeResult> {
    await delay(500);
    const configured = key ?? settings.steamApiKey;
    return {
      ok: !!configured,
      latencyMs: 380,
      message: configured
        ? "Steam Web API Key 可用（演示数据）"
        : "还没配置 Steam Web API Key",
    };
  },

  async setProxyAuth(username: string | null, password: string | null): Promise<boolean> {
    await delay(80);
    const user = (username ?? "").trim() || null;
    settings = {
      ...settings,
      proxyUsername: user,
      proxyPassword: user ? password : null,
    };
    return user !== null;
  },

  async setDownloadProxy(enabled: boolean): Promise<boolean> {
    return (await mockApi.setDownloadEgress(enabled ? "follow" : "direct")) === "follow";
  },

  async setDownloadEgress(mode: DownloadEgress): Promise<DownloadEgress> {
    await delay(80);
    const next: DownloadEgress =
      mode === "follow" || mode === "direct" || mode === "proxy" || mode === "cdn"
        ? mode
        : "follow";
    settings = {
      ...settings,
      downloadEgress: next,
      downloadViaProxy: next === "follow" || next === "proxy",
      downloadCdnOptimize: next === "cdn",
      ipOptimize: next === "cdn" ? true : settings.ipOptimize,
    };
    return next;
  },

  /* ---------- 网络统计 / 节流模式 ---------- */

  async netStats(): Promise<NetStats> {
    // 每次多算一点，看起来像在涨
    demoSessionTick += 1;
    const grown = 1 + demoSessionTick / 40;
    return {
      session: demoStats(grown),
      today: demoStats(1),
      total: demoStats(12),
      day: "2026-11-21",
      since: "2026-11-01",
    };
  },

  async netStatsReset(): Promise<boolean> {
    demoSessionTick = 0;
    return true;
  },

  async netCost(): Promise<NetCost> {
    return {
      metered: false,
      cost: "unrestricted",
      network: "SafeRoom-Demo",
      wwan: false,
      connected: true,
      error: null,
    };
  },

  async setMeteredGuard(enabled: boolean): Promise<boolean> {
    await delay(80);
    settings = { ...settings, meteredGuard: enabled };
    return enabled;
  },

  /* ---------- IP 优选 / CDN 节点优选（预览里给一份假测速结果） ---------- */

  async setIpOptimize(enabled: boolean): Promise<Settings> {
    await delay(120);
    settings = {
      ...settings,
      ipOptimize: enabled,
      steamAccel: enabled ? settings.steamAccel : false,
      downloadEgress:
        !enabled && settings.downloadEgress === "cdn" ? "follow" : settings.downloadEgress,
    };
    if (!enabled) {
      mockAccel = { ...mockAccel, running: false, startedAt: null, requests: 0, failures: 0, error: null };
    }
    return { ...settings };
  },

  async cdnStatus(): Promise<CdnStatus> {
    const on = settings.ipOptimize;
    return {
      enabled: on,
      effective: on,
      customIp: settings.downloadCdnIp,
      host: "cdn.steamusercontent.com",
      best: cdnNodes[0] ?? null,
      nodes: cdnNodes,
      measuredAt: cdnMeasuredAt,
      stale: cdnNodes.length === 0,
    };
  },

  async cdnMeasureStart(): Promise<CdnJobState> {
    // 预览里没有后台事件，直接等一小会儿再回一份「已完成」，界面照样能看到结果
    await delay(600);
    cdnNodes = DEMO_CDN_NODES.map((n) => ({ ...n }));
    cdnMeasuredAt = Date.now();
    cdnJob = {
      status: "done",
      phase: "done",
      total: cdnNodes.length,
      done: cdnNodes.length,
      percent: 100,
      message: `已选出 ${cdnNodes.length} 个节点，最快 ${cdnNodes[0].ip} · ${cdnNodes[0].latencyMs} ms`,
      host: "cdn.steamusercontent.com",
      nodes: cdnNodes,
      best: cdnNodes[0],
      measuredAt: cdnMeasuredAt,
      elapsedMs: 600,
      cancelling: false,
      error: null,
    };
    return cdnJob;
  },

  async cdnMeasureState(): Promise<CdnJobState | null> {
    return cdnJob;
  },

  async cdnMeasureCancel(): Promise<boolean> {
    cdnJob = null;
    return true;
  },

  async setCdnCustomIp(ip: string | null): Promise<string | null> {
    await delay(80);
    settings = { ...settings, downloadCdnIp: ip };
    return ip;
  },

  async setNotifications(enabled: boolean): Promise<boolean> {
    await delay(80);
    settings = { ...settings, notifications: enabled };
    return enabled;
  },

  async setAutoEnableAfterDownload(enabled: boolean): Promise<boolean> {
    await delay(80);
    settings = { ...settings, autoEnableAfterDownload: enabled };
    return enabled;
  },

  async setKeepOldVersionOnUpdate(enabled: boolean): Promise<boolean> {
    await delay(80);
    settings = { ...settings, keepOldVersionOnUpdate: enabled };
    return enabled;
  },

  async setFpsMeter(enabled: boolean): Promise<boolean> {
    await delay(80);
    settings = { ...settings, showFps: enabled };
    return enabled;
  },

  async perfSnapshot(): Promise<PerfSnapshot> {
    await delay(60);
    const webview2Count = 3;
    const mainCpuPct = 1 + Math.random() * 4;
    const mainMemMb = 48 + Math.random() * 14;
    const webview2CpuPct = 2 + Math.random() * 6;
    const webview2MemMb = 180 + Math.random() * 50;
    return {
      cpuPct: mainCpuPct + webview2CpuPct,
      memMb: mainMemMb + webview2MemMb,
      gpuPct: 1 + Math.random() * 6,
      processCount: 1 + webview2Count,
      webview2Count,
      mainCpuPct,
      mainMemMb,
      webview2CpuPct,
      webview2MemMb,
    };
  },

  async setPageMotion(
    effect: Settings["pageMotion"],
    ms: number,
    ease: Settings["pageMotionEase"],
  ): Promise<boolean> {
    await delay(80);
    settings = { ...settings, pageMotion: effect, pageMotionMs: ms, pageMotionEase: ease };
    return true;
  },

  async setAutoBackfill(enabled: boolean): Promise<boolean> {
    await delay(80);
    settings = { ...settings, autoBackfillTitles: enabled };
    return enabled;
  },

  /** 浏览器预览没有注册表可读，就当没有系统代理 */
  async detectProxy(): Promise<string | null> {
    await delay(40);
    return null;
  },

  /* ---- 调试模式（浏览器里只做界面演示，不产生真实后端日志）---- */
  async setDebugMode(on: boolean): Promise<boolean> {
    await delay(60);
    settings = { ...settings, debugMode: on };
    return on;
  },

  /* ---- 在线更新（浏览器里只演示界面，不真的下载）---- */
  async updateCheck(): Promise<UpdateCheck> {
    await delay(150);
    return {
      current: "0.0.1",
      channel: settings.updateChannel,
      latest: settings.updateChannel === "beta" ? "0.1.1" : "0.1.0",
      newer: true,
      notes: "演示数据：新增文件夹分组、拖入导入、清单推送进度与在线更新。",
      publishedAt: new Date(now - 86_400_000).toISOString(),
      url: "https://example.com/SafeRoom_0.1.0_x64-setup.exe",
      sha256: "",
      size: 84_000_000,
    };
  },

  async updateDownload(url: string): Promise<string> {
    await delay(500);
    return `C:/tmp/${url.split("/").pop() ?? "SafeRoom-update.exe"}`;
  },

  async updateInstall(_path: string): Promise<void> {
    await delay(80);
  },

  async updateSettingsSet(patch: {
    channel?: string;
    auto?: boolean;
    url?: string;
    line?: string;
  }): Promise<UpdatePrefs> {
    await delay(50);
    settings = {
      ...settings,
      updateChannel: patch.channel ?? settings.updateChannel,
      autoCheckUpdate: patch.auto ?? settings.autoCheckUpdate,
      updateUrl: patch.url ?? settings.updateUrl,
      updateLine: patch.line ?? settings.updateLine,
    };
    return {
      channel: settings.updateChannel,
      autoCheck: settings.autoCheckUpdate,
      url: settings.updateUrl,
      line: settings.updateLine,
    };
  },

  /** 浏览器预览：假装探测了一遍线路（第一条通、中间两条红、其余通） */
  async updateProbeLines(): Promise<UpdateLineProbe[]> {
    await delay(400);
    const primary = settings.updateUrl.trim() || "https://raw.githubusercontent.com/7rikka/SafeRoom/master/latest.json";
    const mirror = (host: string) => ({
      id: host,
      label: `${host} 中转`,
      kind: "mirror",
      url: `https://${host}/${primary}`,
    });
    return [
      { id: "direct", label: "GitHub 原始线路", kind: "direct", url: primary, ok: false, status: 404, ms: 620, error: "404 找不到 latest.json" },
      { ...mirror("gh-proxy.com"), ok: true, status: 200, ms: 880, error: null },
      { ...mirror("gh-proxy.org"), ok: false, status: null, ms: 8010, error: "连不上：超时（演示数据）" },
      { ...mirror("ghproxy.net"), ok: true, status: 200, ms: 1150, error: null },
      { ...mirror("ghproxy.com"), ok: true, status: 200, ms: 990, error: null },
      { id: "jsdelivr", label: "jsDelivr 加速（仅清单文件）", kind: "jsdelivr", url: "https://cdn.jsdelivr.net/gh/7rikka/SafeRoom@master/latest.json", ok: true, status: 200, ms: 340, error: null },
    ];
  },

  /** 浏览器预览不做规范化，原样存下（真实校验在后端） */
  async setDebugShortcut(shortcut: string): Promise<string> {
    await delay(40);
    settings = { ...settings, debugShortcut: shortcut };
    return shortcut;
  },

  async debugLogs(limit = 600): Promise<DebugLogLine[]> {
    await delay(40);
    const now = Date.now();
    const demo: DebugLogLine[] = [
      { seq: 1, level: "info", target: "debug", message: "调试模式已开启（浏览器预览为模拟数据）", at: now - 5200 },
      { seq: 2, level: "net", target: "workshop", message: "代理：http://127.0.0.1:7897（系统代理）", at: now - 4300 },
      { seq: 3, level: "net", target: "workshop", message: "解析物品 id=2121557118", at: now - 4200 },
      { seq: 4, level: "net", target: "workshop", message: "接口返回：xdReanimsBase (L4D2) Anim Mods base", at: now - 3900 },
      { seq: 5, level: "info", target: "workshop", message: "作者：xdshot（76561198048089766）", at: now - 3100 },
      { seq: 6, level: "cmd", target: "ui", message: "workshop_resolve 402ms · input=https://steamcommunity.com/sharedfiles/f…", at: now - 3050 },
      { seq: 7, level: "info", target: "download", message: "开始下载 #2121557118 《xdReanimsBase》→ 演示库", at: now - 2400 },
      { seq: 8, level: "info", target: "scan", message: "扫描「游戏库」：6 个 MOD，6 个启用，0 条警告，8ms", at: now - 1600 },
      { seq: 9, level: "warn", target: "scan", message: "addonlist.txt 里有 1 条指向不存在的文件：old_test.vpk", at: now - 1200 },
      { seq: 10, level: "error", target: "download", message: "下载失败 #2121557118：Steam CDN 连接超时（10s）", at: now - 600 },
    ];
    return demo.slice(-limit);
  },

  async debugClear(): Promise<void> {
    await delay(30);
  },

  async crashLastReport(): Promise<string | null> {
    await delay(30);
    return null;
  },

  async debugWindowOpen(): Promise<boolean> {
    await delay(30);
    return false;
  },

  async debugExport(fileName: string, _content: string): Promise<string> {
    await delay(120);
    return `C:\\\\Users\\\\demo\\\\.saferoom\\\\logs\\\\${fileName}`;
  },

  async saveImageBytes(path: string): Promise<string> {
    await delay(120);
    return path;
  },

  async saveText(path: string): Promise<string> {
    await delay(120);
    return path;
  },

  /**
   * 浏览器预览里的网络测试。
   *
   * 演示数据里固定留一条不通（CDN），好让失败样式也看得见；
   * 其余按当前开关联动（没开 CDN 优选时 DoH 那条就该是「跳过」）。
   */
  async netCheck(): Promise<NetCheckReport> {
    await delay(900);
    const optimize = settings.ipOptimize;
    const items: NetCheckItem[] = [
      {
        id: "steam-api",
        label: "工坊接口",
        target: "https://api.steampowered.com/ISteamRemoteStorage/GetPublishedFileDetails/v1/",
        state: "ok",
        latencyMs: 412,
        detail: "HTTP 200 · 物品查询可用",
      },
      {
        id: "browse",
        label: "工坊浏览列表",
        target: "https://queryfile.l4d2game.workers.dev/query",
        state: "ok",
        latencyMs: 536,
        detail: "HTTP 200 · 内置中转",
      },
      {
        id: "page",
        label: "工坊网页（标签 / 作者）",
        target: "https://steamcommunity.com/sharedfiles/filedetails/?id=3727233094",
        state: "slow",
        latencyMs: 3821,
        detail: "HTTP 200 · 页面可达",
      },
      {
        id: "cdn",
        label: "封面与 MOD 下载",
        target: "https://cdn.steamusercontent.com/",
        state: "fail",
        latencyMs: 5002,
        detail: "连接超时（timed out）",
        hint: "地址不可达。这类失败换 IP 通常无效，换条出口更实际",
      },
      {
        id: "doh",
        label: "DNS 解析（DoH）",
        target: "https://dns.alidns.com/resolve?name=cdn.steamusercontent.com&type=A",
        state: optimize ? "warn" : "skip",
        latencyMs: optimize ? 188 : 0,
        detail: optimize
          ? "HTTP 503 · 链路已通，是对方服务出错 · alidns（优选候选来源）"
          : "未开启「CDN 节点优选」，下载走系统 DNS",
        hint: optimize ? "链路是通的，是对方服务出错；隔一会儿再试" : undefined,
      },
      {
        id: "servers",
        label: "服务器列表",
        target: "https://server.l4d2game.workers.dev/servers?region=0",
        state: "ok",
        latencyMs: 744,
        detail: "HTTP 200 · 内置中转",
      },
      {
        id: "update",
        label: "在线更新",
        target: "https://server.l4d2game.workers.dev/latest.json",
        state: "ok",
        latencyMs: 617,
        detail: "HTTP 404 · 链路已通，但这个地址没内容 · 检查更新",
      },
    ];
    const count = (states: string[]) => items.filter((i) => states.includes(i.state)).length;
    const egress = settings.downloadEgress ?? "follow";
    const follow = egress === "follow";
    const accel = follow && settings.steamAccel;
    const controlProxy = follow && !accel && settings.proxyMode === "http";
    const egressText = accel
      ? "Steam 浏览加速"
      : egress === "cdn" && settings.ipOptimize
        ? "IP 优选"
        : egress === "proxy" || controlProxy
          ? "代理 127.0.0.1:7890"
          : "直连";
    return {
      egress: egressText,
      proxy: controlProxy ? "127.0.0.1:7890" : null,
      accel: settings.steamAccel,
      items,
      passed: count(["ok", "slow", "warn"]),
      failed: count(["fail"]),
      skipped: count(["skip"]),
      elapsedMs: 1263,
    };
  },

  /* ---- 作者缓存：浏览器预览里给两条假数据，别让面板空着像坏了 ---- */

  async authorsList(): Promise<AuthorEntry[]> {
    await delay(40);
    // 键是作者 SteamID64：同一个人发多个 MOD 也只占一条
    return [
      { id: "76561198099877724", name: "popic", at: Date.now() - 64_000 },
      { id: "76561197960265728", name: "DasMaddi", at: Date.now() - 120_000 },
    ];
  },

  async authorsClear(): Promise<number> {
    await delay(40);
    return 2;
  },

  async authorsFill(_ids: string[]): Promise<AuthorFillResult> {
    await delay(80);
    return { requested: 0, filled: [], failed: 0 };
  },

  /* ---- 工坊收藏：浏览器预览里存在内存里，刷新就没了 ---- */

  async favoritesList(): Promise<FavoriteItem[]> {
    await delay(30);
    return [...mockFavorites];
  },

  async favoritesAdd(item: FavoriteItem): Promise<FavoriteItem[]> {
    await delay(30);
    const index = mockFavorites.findIndex((it) => it.id === item.id);
    if (index >= 0) {
      // 收藏时间保留：重新点一下不该把它顶到最前
      mockFavorites[index] = { ...item, addedAt: mockFavorites[index].addedAt };
    } else {
      mockFavorites.unshift({ ...item, addedAt: Date.now() });
    }
    return [...mockFavorites];
  },

  async favoritesRemove(id: string): Promise<FavoriteItem[]> {
    await delay(30);
    const index = mockFavorites.findIndex((it) => it.id === id);
    if (index >= 0) mockFavorites.splice(index, 1);
    return [...mockFavorites];
  },

  /** 浏览器预览里的假缓存清单：字段和真实接口一一对应，方便调样式 */
  async debugCaches(): Promise<CacheReport> {
    await delay(60);
    const now = Date.now();
    return {
      library: "MOD 库",
      libraryDir: "I:\\MOD",
      configDir: "C:\\Users\\demo\\AppData\\Roaming\\com.saferoom.app",
      totalSize: 7_120_000,
      items: [
        {
          key: "settings",
          label: "设置",
          note: "外观、安装方式、代理、库列表",
          path: "C:\\Users\\demo\\AppData\\Roaming\\com.saferoom.app\\settings.json",
          exists: true,
          size: 4_120,
          mtime: now - 300_000,
          entries: null,
          extra: "",
        },
        {
          key: "scan",
          label: "扫描缓存",
          note: "每个 vpk 的解析结果，文件没变就直接复用",
          path: "I:\\MOD\\.saferoom\\scan-cache.json",
          exists: true,
          size: 5_100_000,
          mtime: now - 600_000,
          entries: 4928,
          extra: "v8",
        },
        {
          key: "authors",
          label: "作者昵称",
          note: "作者 SteamID64 → 昵称",
          path: "I:\\MOD\\.saferoom\\author-cache.json",
          exists: true,
          size: 324_000,
          mtime: now - 900_000,
          entries: 3052,
          extra: "",
        },
      ],
      memory: [
        { label: "作者昵称表", value: "3052 条（上面那个文件的常驻副本）" },
        { label: "工坊网页简介", value: "0 条（10 分钟过期，最多 64 条）" },
        { label: "后台日志", value: "18 / 2000 条（环形缓冲）" },
      ],
    };
  },

  /* ---- 配置备份包：预览模式下只摆样子，不落盘 ---- */
  async configBundleList(): Promise<ConfigBundleFile[]> {
    await delay(80);
    const now = Date.now();
    return [
      {
        name: "settings.json",
        title: "设置",
        note: "外观与皮肤、字号、库列表、代理、下载参数、启动参数——换机器时最要紧的就是这一份",
        exists: true,
        size: 1_822,
        mtime: now - 420_000,
      },
      {
        name: "downloads.json",
        title: "下载记录",
        note: "排队中和已完成的工坊任务。恢复后不用重新订阅一遍，历史也还在",
        exists: true,
        size: 25_305,
        mtime: now - 3_600_000,
      },
      {
        name: "author-cache.json",
        title: "作者昵称缓存",
        note: "作者 SteamID64 → 昵称。丢了也能用，只是要重新去工坊网页抓一遍",
        exists: true,
        size: 381,
        mtime: now - 86_400_000,
      },
      {
        name: "cdn-ips.json",
        title: "CDN 优选 IP",
        note: "上次测速挑出来的下载节点。丢了会在下次下载前重新测速",
        exists: true,
        size: 1_640,
        mtime: now - 172_800_000,
      },
      {
        name: "netstat.json",
        title: "流量统计",
        note: "按日累计的下载流量。纯记录，不影响任何功能",
        exists: false,
        size: 0,
        mtime: 0,
      },
    ];
  },

  async configBundleExport(items: string[], dest: string): Promise<ConfigBundleExport> {
    await delay(240);
    return { path: dest, count: items.length, bytes: 6_842, missing: [] };
  },

  async configBundleInspect(path: string): Promise<ConfigBundleInspect> {
    await delay(160);
    const list = await this.configBundleList();
    return {
      path,
      entries: list.filter((f) => f.name !== "netstat.json").map((f) => ({ ...f, exists: true })),
      others: [],
    };
  },

  async configBundleImport(_path: string, items: string[]): Promise<ConfigBundleImport> {
    await delay(240);
    return { restored: items, missing: [], backup: items };
  },

  async settingsReload(): Promise<Settings> {
    await delay(80);
    return settings;
  },

  /** 浏览器演示模式没有进程可重启：什么都不做，让界面自己提示一句 */
  async factoryReset(): Promise<void> {
    await delay(600);
  },

  /** 工具箱「人物资源」：演示几个人物的资源目录 */
  async characterCatalog(): Promise<CharacterCatalog> {
    await delay(40);
    return {
      gameDir: "D://SteamLibrary//steamapps//common//Left 4 Dead 2",
      total: 5,
      characters: [
        {
          id: "coach",
          name: "Coach",
          role: "教练",
          faction: "survivor",
          counts: { model: 1, texture: 1, script: 1, voice: 1, total: 4 },
        },
        {
          id: "boomer",
          name: "Boomer",
          role: "呕吐者",
          faction: "infected",
          counts: { model: 1, texture: 0, script: 0, voice: 0, total: 1 },
        },
      ],
    };
  },

  async characterResources(args: {
    id: string;
    category?: string;
    query?: string;
    ext?: string;
    refScript?: string;
    page?: number;
    pageSize?: number;
  }): Promise<CharacterPage> {
    await delay(40);
    const dir = "D:\\SteamLibrary\\steamapps\\common\\Left 4 Dead 2";
    const all: CharacterResource[] = [
      {
        path: "models/survivors/survivor_coach.mdl",
        name: "survivor_coach.mdl",
        ext: "mdl",
        category: "model" as const,
        sourceKind: "vpk" as const,
        sourceLabel: "pak01 · left4dead2",
        sourcePath: `${dir}\\left4dead2\\pak01_dir.vpk`,
        refs: [],
      },
      {
        path: "materials/models/survivors/coach/coach_color.vmt",
        name: "coach_color.vmt",
        ext: "vmt",
        category: "texture" as const,
        sourceKind: "vpk" as const,
        sourceLabel: "pak01 · left4dead2",
        sourcePath: `${dir}\\left4dead2\\pak01_dir.vpk`,
        refs: [],
      },
      {
        path: "scripts/talker/coach.txt",
        name: "coach.txt",
        ext: "txt",
        category: "script" as const,
        sourceKind: "vpk" as const,
        sourceLabel: "pak01 · left4dead2",
        sourcePath: `${dir}\\left4dead2\\pak01_dir.vpk`,
        refs: [],
      },
      {
        path: "sound/player/survivor/voice/coach/alertgiveitem01.wav",
        name: "alertgiveitem01.wav",
        ext: "wav",
        category: "voice" as const,
        sourceKind: "loose" as const,
        sourceLabel: "散装 · sound",
        sourcePath: `${dir}\\left4dead2\\sound\\player\\survivor\\voice\\coach\\alertgiveitem01.wav`,
        refs: ["scripts/game_sounds_coach.txt"],
      },
      {
        path: "models/infected/boomer.mdl",
        name: "boomer.mdl",
        ext: "mdl",
        category: "model" as const,
        sourceKind: "vpk" as const,
        sourceLabel: "pak01 · left4dead2",
        sourcePath: `${dir}\\left4dead2\\pak01_dir.vpk`,
        refs: [],
      },
    ].filter((r) => (args.id === "boomer" ? r.path.includes("boomer") : r.path.includes("coach")));
    const cat = args.category ?? "all";
    const ext = (args.ext ?? "all").toLowerCase();
    const refScript = args.refScript ?? "all";
    const needle = (args.query ?? "").trim().toLowerCase();
    const base = all.filter(
      (r) => (cat === "all" || r.category === cat) && (!needle || r.path.includes(needle)),
    );
    const extMap = new Map<string, number>();
    for (const r of base) extMap.set(r.ext, (extMap.get(r.ext) ?? 0) + 1);
    const exts = [...extMap.entries()]
      .map(([e, count]) => ({ ext: e, count }))
      .sort((a, b) => a.ext.localeCompare(b.ext));
    const refMap = new Map<string, number>();
    for (const r of base) {
      if (!r.refs.length) refMap.set("", (refMap.get("") ?? 0) + 1);
      for (const s of r.refs) refMap.set(s, (refMap.get(s) ?? 0) + 1);
    }
    const refScripts = [...refMap.entries()]
      .map(([path, count]) => ({ path, count }))
      .sort((a, b) => a.path.localeCompare(b.path));
    const matched = base
      .filter((r) => ext === "all" || r.ext === ext)
      .filter((r) =>
        refScript === "all"
          ? true
          : refScript === "__none__"
            ? r.refs.length === 0
            : r.refs.includes(refScript),
      )
      .sort((a, b) => a.ext.localeCompare(b.ext) || a.path.localeCompare(b.path));
    const pageSize = args.pageSize ?? 60;
    const page = Math.max(1, args.page ?? 1);
    return {
      id: args.id,
      category: cat,
      total: matched.length,
      page,
      pageSize,
      exts,
      refScripts,
      items: matched.slice((page - 1) * pageSize, page * pageSize),
    };
  },

  async characterRefContext(
    resource: string,
    script: string,
  ): Promise<CharacterRefContext | null> {
    await delay(40);
    if (!script) return null;
    const name = resource.split("/").pop()?.replace(/\.wav$/i, "") ?? "voice";
    const label = name.charAt(0).toUpperCase() + name.slice(1);
    const comment = "//That's some bullshit!";
    return {
      script,
      sourceLabel: "pak01 · left4dead2",
      resource,
      entryName: `Coach_${label}`,
      text: [
        comment,
        `"Coach_${label}"`,
        "{",
        '    "channel" "CHAN_VOICE"',
        '    "volume" "0.65"',
        '    "pitch" "PITCH_NORM"',
        '    "soundlevel" "SNDLVL_90dB"',
        `    "wave" "player\\survivor\\voice\\Coach\\${label}.wav"`,
        "}",
      ].join("\n"),
      comment,
      lineStart: 1,
      lineEnd: 9,
      note: null,
    };
  },

  async gameFileRead(path: string, entry: string): Promise<VpkEntryView> {
    await delay(80);
    return {
      path: entry,
      bytes: 128,
      crc: 0,
      kind: "text",
      text: `（浏览器演示模式）\n${path}`,
      truncated: false,
      kv: [],
      json: null,
      media: null,
      note: null,
    };
  },

  /** 工具箱「音效缓存」：浏览器演示模式不写磁盘，只返回一份示例结果 */
  async soundCacheRebuild(dir: string): Promise<SoundCacheResult> {
    await delay(80);
    const clean = dir.replace(/[\\/]+$/, "");
    const soundDir = /[\\/]sound$/i.test(clean) ? clean : `${clean}\\sound`;
    return {
      selectedDir: dir,
      soundDir,
      cachePath: `${soundDir}\\sound.cache`,
      wavFiles: 12,
      mp3Files: 0,
      entries: 12,
      bytes: 2048,
      generatedExtras: 0,
      skipped: [],
    };
  },

  async soundCacheAnalyze(dir: string): Promise<SoundCacheAnalysis> {
    await delay(120);
    const clean = dir.replace(/[\\/]+$/, "");
    const soundDir = /[\\/]sound$/i.test(clean) ? clean : `${clean}\\sound`;
    const entries = [
      {
        index: 0,
        path: "sound\\ambient\\alarms\\alarm1.wav",
        fileSize: 24044,
        flags: 0x2b1114c1,
        formatLabel: "PCM 16-bit 单声道 · 44100 Hz",
        sampleRate: 44100,
        channels: 1,
        bits: 16,
        isMp3: false,
        hasExtra: false,
        dataOffset: 44,
        dataSize: 24000,
        loopStart: -1,
        frames: 12000,
        duration: 0.272,
        extraSize: 0,
        phonemeCount: 0,
        emphasisCount: 0,
        voiceDuck: false,
        extraValid: true,
      },
      {
        index: 1,
        path: "sound\\player\\survivor\\voice\\mechanic\\worldc1m1b125.wav",
        fileSize: 54912,
        flags: 0x158894c1,
        formatLabel: "PCM 16-bit 单声道 · 22050 Hz",
        sampleRate: 22050,
        channels: 1,
        bits: 16,
        isMp3: false,
        hasExtra: true,
        dataOffset: 44,
        dataSize: 54848,
        loopStart: -1,
        frames: 27424,
        duration: 1.244,
        extraSize: 76,
        phonemeCount: 7,
        emphasisCount: 0,
        voiceDuck: false,
        extraValid: true,
      },
      {
        index: 2,
        path: "sound\\common\\mail.mp3",
        fileSize: 50200,
        flags: 0xac400002,
        formatLabel: "MP3 · 44100 Hz",
        sampleRate: 44100,
        channels: 0,
        bits: 0,
        isMp3: true,
        hasExtra: false,
        dataOffset: 0,
        dataSize: 50200,
        loopStart: 0,
        frames: 0,
        duration: 0,
        extraSize: 0,
        phonemeCount: 0,
        emphasisCount: 0,
        voiceDuck: false,
        extraValid: true,
      },
    ];
    return {
      cachePath: `${soundDir}\\sound.cache`,
      cacheSize: 2048,
      modifiedMs: Date.now() - 3600_000,
      header: [2, 3, 0],
      entryCount: entries.length,
      wavCount: 2,
      mp3Count: 1,
      otherCount: 0,
      extraCount: 1,
      totalPhonemes: 7,
      totalEmphasis: 0,
      totalDuration: 1.516,
      extraBytes: 76,
      formats: [
        { label: "PCM 16-bit 单声道 · 44100 Hz", count: 1 },
        { label: "PCM 16-bit 单声道 · 22050 Hz", count: 1 },
        { label: "MP3 · 44100 Hz", count: 1 },
      ],
      entries,
    };
  },

  /** 浏览器预览模式：给音效缓存分析页的 `<audio>` 一段可播放的演示 WAV。 */
  async soundCacheAudio(): Promise<string> {
    await delay(30);
    return demoWav();
  },

  async soundCacheAnalyzeVpk(vpk: string, entry: string): Promise<SoundCacheAnalysis> {
    const res = await mockApi.soundCacheAnalyze(vpk);
    return { ...res, cachePath: `${vpk}!${entry}` };
  },

  async soundCacheEntryExtraVpk(vpk: string, entry: string, index: number): Promise<SoundCacheEntryExtra> {
    void vpk;
    void entry;
    return mockApi.soundCacheEntryExtra("", index);
  },

  async soundCacheDialogueVpk(vpk: string, entry: string, index: number): Promise<SoundCacheDialogue> {
    void vpk;
    void entry;
    return mockApi.soundCacheDialogue("", index);
  },

  async soundCacheDialogue(_dir: string, index: number): Promise<SoundCacheDialogue> {
    await delay(40);
    return {
      text: index === 2 ? "No, No, NO, NOOOOOOO!!!!!!!!!" : "Here, take this.",
      source: "vdat",
      script: null,
    };
  },

  async soundCachePhonemeTable(): Promise<PhonemeId[]> {
    await delay(20);
    const pairs: [number, number, string][] = [
      [95, 0x5f, "_"], [97, 0x61, "a"], [98, 0x62, "b"], [100, 0x64, "d"],
      [101, 0x65, "e"], [102, 0x66, "f"], [103, 0x67, "g"], [104, 0x68, "h"],
      [105, 0x69, "i"], [106, 0x6a, "j"], [107, 0x6b, "k"], [108, 0x6c, "l"],
      [109, 0x6d, "m"], [110, 0x6e, "n"], [111, 0x6f, "o"], [112, 0x70, "p"],
      [114, 0x72, "r"], [115, 0x73, "s"], [116, 0x74, "t"], [117, 0x75, "u"],
      [118, 0x76, "v"], [119, 0x77, "w"], [122, 0x7a, "z"], [230, 0xe6, "æ"],
      [240, 0xf0, "ð"], [331, 0x14b, "ŋ"], [593, 0x251, "ɑ"], [596, 0x254, "ɔ"],
      [601, 0x259, "ə"], [602, 0x25a, "ɚ"], [603, 0x25b, "ɛ"], [604, 0x25c, "ɜ"],
      [605, 0x25d, "ɝ"], [609, 0x261, "ɡ"], [614, 0x266, "ɦ"], [616, 0x268, "ɨ"],
      [618, 0x26a, "ɪ"], [619, 0x26b, "ɫ"], [633, 0x279, "ɹ"], [635, 0x27b, "ɻ"],
      [638, 0x27e, "ɾ"], [643, 0x283, "ʃ"], [650, 0x28a, "ʊ"], [652, 0x28c, "ʌ"],
      [658, 0x292, "ʒ"], [676, 0x2a4, "ʤ"], [679, 0x2a7, "ʧ"], [952, 0x3b8, "θ"],
    ];
    return pairs.map(([pid, code, ipa]) => ({ pid, code, ipa }));
  },

  async soundCacheEntryExtra(_dir: string, index: number): Promise<SoundCacheEntryExtra> {
    await delay(60);
    const phonemes = [
      { code: 0x67, ipa: "g", start: 0.0, end: 0.08 },
      { code: 0x26a, ipa: "ɪ", start: 0.08, end: 0.144 },
      { code: 0x74, ipa: "t", start: 0.144, end: 0.16 },
      { code: 0x279, ipa: "ɹ", start: 0.16, end: 0.272 },
      { code: 0x25b, ipa: "ɛ", start: 0.272, end: 0.432 },
      { code: 0x64, ipa: "d", start: 0.432, end: 0.464 },
      { code: 0x69, ipa: "i", start: 0.464, end: 0.512 },
    ];
    return {
      index,
      path: "sound\\player\\survivor\\voice\\mechanic\\worldc1m1b125.wav",
      hasExtra: true,
      extraSize: 76,
      extraHex: "01 07 00 67 00 00 00 00 00 00 a3 3d ...",
      phonemes,
      emphasis: [],
      voiceDuck: false,
      valid: true,
    };
  },

  /** 工具箱「原版路径」：演示几条带 VPK / 散装 / 多来源覆盖的路径 */
  async vanillaPaths(args: {
    query?: string;
    coverage?: "all" | "multi" | "single";
    source?: "all" | "vpk" | "loose";
    sort?: "path" | "sources";
    page?: number;
    pageSize?: number;
  }): Promise<VanillaPage> {
    await delay(60);
    const dir = "D:\\SteamLibrary\\steamapps\\common\\Left 4 Dead 2";
    const entries: VanillaEntry[] = [
      {
        path: "sound/weapons/katana/katana_swing_miss1.wav",
        sources: [
          {
            kind: "loose",
            root: "left4dead2",
            label: "散装 · sound",
            path: `${dir}\\left4dead2\\sound\\weapons\\katana\\katana_swing_miss1.wav`,
            effective: true,
          },
        ],
      },
      {
        path: "materials/models/weapons/v_models/v_rifle/v_rifle.vmt",
        sources: [
          {
            kind: "vpk",
            root: "update",
            label: "pak01 · update",
            path: `${dir}\\update\\pak01_dir.vpk`,
            effective: true,
          },
          {
            kind: "vpk",
            root: "left4dead2_dlc3",
            label: "pak01 · left4dead2_dlc3",
            path: `${dir}\\left4dead2_dlc3\\pak01_dir.vpk`,
            effective: false,
          },
          {
            kind: "vpk",
            root: "left4dead2",
            label: "pak01 · left4dead2",
            path: `${dir}\\left4dead2\\pak01_dir.vpk`,
            effective: false,
          },
        ],
      },
      {
        path: "sound/ui/click.wav",
        sources: [
          {
            kind: "vpk",
            root: "left4dead2",
            label: "pak01 · left4dead2",
            path: `${dir}\\left4dead2\\pak01_dir.vpk`,
            effective: true,
          },
        ],
      },
      {
        path: "materials/models/dlc_skin.vmt",
        sources: [
          {
            kind: "loose",
            root: "left4dead2_dlc1",
            label: "散装 · left4dead2_dlc1 · materials",
            path: `${dir}\\left4dead2_dlc1\\left4dead2\\materials\\models\\dlc_skin.vmt`,
            effective: true,
          },
          {
            kind: "vpk",
            root: "left4dead2",
            label: "pak01 · left4dead2",
            path: `${dir}\\left4dead2\\pak01_dir.vpk`,
            effective: false,
          },
        ],
      },
      {
        path: "cfg/autoexec.cfg",
        sources: [
          {
            kind: "loose",
            root: "left4dead2",
            label: "散装 · cfg",
            path: `${dir}\\left4dead2\\cfg\\autoexec.cfg`,
            effective: true,
          },
        ],
      },
    ];
    const needle = (args.query ?? "").trim().replace(/\\/g, "/").toLowerCase();
    const coverage = args.coverage ?? "all";
    const source = args.source ?? "all";
    let matched = entries.filter((e) => {
      if (needle && !e.path.includes(needle)) return false;
      if (coverage === "multi" && e.sources.length <= 1) return false;
      if (coverage === "single" && e.sources.length !== 1) return false;
      const top = e.sources[0];
      if (source === "vpk") return top?.kind === "vpk";
      if (source === "loose") return top?.kind === "loose";
      return true;
    });
    if (args.sort === "sources") {
      matched = [...matched].sort(
        (a, b) => b.sources.length - a.sources.length || a.path.localeCompare(b.path),
      );
    }
    const pageSize = args.pageSize ?? 50;
    const pages = Math.max(1, Math.ceil(matched.length / pageSize));
    const page = Math.min(Math.max(1, args.page ?? 1), pages);
    const vpkSources = entries.reduce(
      (n, e) => n + e.sources.filter((s) => s.kind === "vpk").length,
      0,
    );
    const looseSources = entries.reduce(
      (n, e) => n + e.sources.filter((s) => s.kind === "loose").length,
      0,
    );
    return {
      gameDir: dir,
      totalPaths: entries.length,
      multiPaths: entries.filter((e) => e.sources.length > 1).length,
      vpkPaths: entries.filter((e) => e.sources.some((s) => s.kind === "vpk")).length,
      loosePaths: entries.filter((e) => e.sources.some((s) => s.kind === "loose")).length,
      vpkSources,
      looseSources,
      totalMatched: matched.length,
      page,
      pageSize,
      entries: matched.slice((page - 1) * pageSize, page * pageSize),
    };
  },
};


/** 工具箱「物品档案」演示数据（浏览器预览用）：枪械 / 近战 / 医疗 / 投掷各一件 */
function mockItemLibrary(): ItemDetail[] {
  const snd = (
    event: string,
    key: string,
    label: string,
    role: WeaponSound["role"],
    order: number,
    path: string,
  ): WeaponSound => ({
    event,
    key,
    label,
    role,
    order,
    source: "vanilla",
    missing: false,
    waves: [{ path, source: "vanilla" }],
  });
  const w = (f: string) => `sound/weapons/rifle/gunfire/${f}`;
  return [
    {
      key: "weapon_rifle",
      name: "M16 突击步枪",
      printName: "Assault Rifle",
      script: "scripts/weapon_rifle.txt",
      sourceFiles: [{ path: "scripts/weapon_rifle.txt", vpk: null, entry: null }],
      category: "gun",
      categoryLabel: "枪械",
      tags: ["伤害 33", "弹匣 50", "0.0875s/发"],
      groups: [
        {
          key: "combat",
          label: "核心数值",
          fields: [
            { key: "Damage", label: "伤害", value: "33", hint: "单发基础伤害，实际伤害还受距离衰减、命中部位、穿透影响" },
            { key: "CycleTime", label: "射击间隔（射速）", value: "0.0875", hint: "两发之间的最短间隔（秒），射速 = 60 ÷ 该值" },
            { key: "Bullets", label: "每次射击弹丸数", value: "1", hint: null },
          ],
        },
        {
          key: "ammo",
          label: "弹匣与弹药",
          fields: [
            { key: "clip_size", label: "弹匣容量", value: "50", hint: "弹匣容量；-1 表示不是弹匣装填的消耗品" },
            { key: "primary_ammo", label: "主弹药类型", value: "AMMO_TYPE_ASSAULTRIFLE", hint: null },
          ],
        },
      ],
      sounds: [
        snd("Rifle.Fire", "single_shot", "开火", "fire", 0, w("rifle_fire_1.wav")),
        snd("Rifle.ClipOut", "", "拔出弹匣", "reload", 1, "sound/weapons/rifle/gunother/rifle_clip_out_1.wav"),
        snd("Rifle.ClipIn", "", "插入弹匣", "reload", 2, "sound/weapons/rifle/gunother/rifle_clip_in_1.wav"),
        snd("Rifle.Deploy", "", "切枪", "deploy", 0, "sound/weapons/rifle/gunother/rifle_deploy_1.wav"),
      ],
      fireCycle: null,
      cycleSec: 0.0875,
      cycleKind: "gun",
      notes: [],
    },
    {
      key: "melee/crowbar",
      name: "撬棍",
      printName: "",
      script: "scripts/melee/crowbar.txt",
      sourceFiles: [{ path: "scripts/melee/crowbar.txt", vpk: null, entry: null }],
      category: "melee",
      categoryLabel: "近战武器",
      tags: ["伤害 50", "0.8s/挥"],
      groups: [
        {
          key: "combat",
          label: "核心数值",
          fields: [
            { key: "damage", label: "伤害", value: "50", hint: null },
            { key: "refire_delay", label: "挥击间隔（秒）", value: "0.8", hint: "近战武器两次挥击之间的间隔（秒）" },
          ],
        },
      ],
      sounds: [
        snd("Crowbar.Miss", "melee_miss", "挥空", "miss", 0, "sound/weapons/melee/miss.wav"),
        snd("Crowbar.ImpactFlesh", "melee_hit", "命中血肉", "hit", 0, "sound/weapons/melee/hit_flesh.wav"),
        snd("Crowbar.ImpactWorld", "melee_hit_world", "命中场景", "hit", 1, "sound/weapons/melee/hit_world.wav"),
      ],
      fireCycle: null,
      cycleSec: 0.8,
      cycleKind: "melee",
      notes: ["近战武器：refire_delay 是两次挥击的间隔，试听按它连挥；命中音效分血肉与场景两套。"],
    },
    {
      key: "weapon_first_aid_kit",
      name: "急救包",
      printName: "First Aid Kit",
      script: "scripts/weapon_first_aid_kit.txt",
      sourceFiles: [{ path: "scripts/weapon_first_aid_kit.txt", vpk: null, entry: null }],
      category: "heal",
      categoryLabel: "医疗与辅助",
      tags: ["伤害 50"],
      groups: [
        {
          key: "placement",
          label: "类型与槽位",
          fields: [
            { key: "WeaponType", label: "武器类型", value: "healing", hint: "武器类型，决定引擎走哪套射击 / 使用逻辑" },
            { key: "viewmodel", label: "第一人称模型", value: "models/v_models/v_medkit.mdl", hint: null },
          ],
        },
      ],
      sounds: [],
      fireCycle: null,
      cycleSec: null,
      cycleKind: "other",
      notes: ["脚本 SoundData 为空，官方音效事件表里也没有匹配到它的事件族。"],
    },
    {
      key: "weapon_pain_pills",
      name: "止痛药",
      printName: "Pain Pills",
      script: "scripts/weapon_pain_pills.txt",
      sourceFiles: [{ path: "scripts/weapon_pain_pills.txt", vpk: null, entry: null }],
      category: "heal",
      categoryLabel: "医疗与辅助",
      tags: ["伤害 50"],
      groups: [
        {
          key: "combat",
          label: "核心数值",
          fields: [{ key: "Damage", label: "伤害", value: "50", hint: null }],
        },
      ],
      sounds: [snd("PainPills.Use", "single_shot", "使用", "fire", 0, "sound/player/items/pain_pills/pills_use_1.wav")],
      fireCycle: null,
      cycleSec: null,
      cycleKind: "item",
      notes: [],
    },
  ];
}
