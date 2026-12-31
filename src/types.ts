/**
 * 前后端共享的数据结构，字段与 Rust 端 `#[serde(rename_all = "camelCase")]`
 * 保持一致。
 */

export interface DirCount {
  dir: string;
  files: number;
  bytes: number;
}

/** 拆包分析：不解压，只读目录树统计 */
export interface ModAnalysis {
  fileCount: number;
  totalBytes: number;
  storedBytes: number;
  vpkVersion: number;
  topDirs: DirCount[];
  analyzedAt: number;
}

/** 质检结论的严重程度：info 只是提醒，warn 减分，error 直接判无效 */
export type QcLevel = "info" | "warn" | "error";

/** 质检里的一条结论 */
export interface QcIssue {
  /** 稳定标识：`no-functional` / `nested-root` / `typo-root` / `unparsable` … */
  code: string;
  level: QcLevel;
  /** 一句话结论 */
  title: string;
  /** 为什么、后果是什么 */
  detail: string;
  /** 涉及多少个文件 */
  count: number;
  /** 涉及的完整路径清单（可能几百条，界面上限高滚动） */
  samples: string[];
}

/** 质检的分项计数（语义见 Rust 端 `qc::QcCounts`） */
export interface QcCounts {
  fileCount: number;
  live: number;
  /** 元数据（addoninfo / 封面 / 系统垃圾）：不进游戏，也不算问题 */
  meta: number;
  aux: number;
  /** 作者备份副本（如 `*_commentary_original.txt`）：游戏不读，也不是说明文档 */
  unread: number;
  /** CRC32 确认与原版 VPK 文件相同的备份副本 */
  backup: number;
  source: number;
  wrapped: number;
  nested: number;
  /** 路径不规范的全部文件（含下面被模型引用的那些） */
  typo: number;
  /** 路径不规范、其中被模型贴图引用因而仍在生效的 */
  modelRefs: number;
  foreign: number;
  /** 冗余文件：被引用才加载、但没有任何文件指向它 */
  redundant: number;
  /** 覆盖原版同名路径的文件数（装了会顶掉官方文件） */
  overrides: number;
  bytes: number;
  /** 作者工程文件占的体积 */
  sourceBytes: number;
  /** 说明 / 封面 / 截图占的体积 */
  auxBytes: number;
  /** 游戏不读的备份副本占的体积 */
  unreadBytes: number;
  /** CRC32 确认的原版备份副本占的体积 */
  backupBytes: number;
  /** 游戏目录里没有、因而不读的文件占的体积 */
  foreignBytes: number;
  /** 冗余文件占的体积 */
  redundantBytes: number;
}

/** 引用关系类型 */
export type QcRefKind =
  | "vmtTexture"
  | "mdlTexture"
  | "scriptPath"
  | "resImage"
  | "companion"
  | "bspTexture"
  | "colorCorrection"
  | "bspSkybox"
  | "bspSound"
  | "bspModel"
  | "bspScript"
  | "bspScene"
  | "pcfMaterial"
  | "mdlModel";

/** 一条引用：from 文件引用了 to 文件 */
export interface QcRefEdge {
  from: string;
  to: string;
  kind: QcRefKind;
  /** to 是否真的在包里 */
  resolved: boolean;
  /** 包里没有、但游戏原版自带时记下来源（如 `pak01 · update`）；没有就是 null */
  vanillaIn?: string | null;
  /** 目标内嵌在这个 BSP 的 pakfile 里（如 `maps/jap2.bsp`），不算缺失 */
  embeddedIn?: string | null;
  /** 这条边是从哪个分包解析出来的（合集联合质检时才有；原版来源 / 单包为 null） */
  fromPart?: string | null;
}

/** 引用图目录树上的一个文件 */
export interface QcRefFile {
  path: string;
  key: string;
  bytes: number;
  category: string;
  /** 是 MDL 的同名配套（VVD / VTX / PHY / ANI） */
  companion: boolean;
  /** 没有任何入边、又不是入口的冗余文件 */
  redundant: boolean;
  /** 覆盖了原版同名路径（装了会顶掉官方文件） */
  overrides: boolean;
  /** 覆盖来源，例如 `pak01 · update` / `散装 · sound`；没覆盖是 null */
  overridesIn: string | null;
  /** CRC32 命中的原版备份：说明它是哪个原版文件的备份 */
  backupOf?: { path: string; source: string; crc: number } | null;
  /** 引擎按固定名自动加载的 VScript 入口（mapspawn/director_base/scriptedmode） */
  entry?: boolean;
  /** 普通 VScript（scripts/vscripts/ 下的 .nut，非入口，靠 IncludeScript 加载）/ 战役脚本 */
  script?: boolean;
  /** 地图本体或同名导航网格（maps/*.bsp / .nav / .ain / .lmp） */
  map?: boolean;
  /** 颜色校正表（.vcc）或色阶源数据（colorcorrection.raw） */
  colorCorrection?: boolean;
  /** 被多少个文件引用（入边数，含原版脚本点名的那些） */
  referenced: number;
  /** 属于哪个分包（合集联合质检时才有） */
  part?: string | null;
}

/** 引用图：目录树 + 引用边 + 冗余清单 */
export interface QcRefGraph {
  files: QcRefFile[];
  edges: QcRefEdge[];
  redundant: string[];
  /** 覆盖原版路径的文件数 */
  overrides: number;
  scanned: number;
  /** 因为太大 / 预算用尽没读成的文件数；> 0 时冗余清单只是下限 */
  skipped: number;
  truncated: boolean;
}

/** 合集联合质检的范围：这次是和哪些分包一起算的 */
export interface QcScope {
  groupId: string;
  /** 合集名（界面显示「已联合合集『xxx』」） */
  name: string;
  /** 参与联合建图的成员（库内文件名，合集成员顺序） */
  members: string[];
  /** 指纹：成员 + 各自 size/mtime；任一变化旧报告即作废 */
  fp: string;
}

/** 一次质检的完整报告（详情面板） */
export interface QcReport {
  version: number;
  /** `ok` 能用 / `warn` 能用但有毛病 / `invalid` 装了没用 */
  verdict: "ok" | "warn" | "invalid";
  checkedAt: number;
  counts: QcCounts;
  issues: QcIssue[];
  /** 引用图；老报告没有这段 */
  graph?: QcRefGraph;
  /** 联合了合集里其他分包一起质检时才有；单包质检为 null */
  scope?: QcScope | null;
}

/* ---------- 质检「武器」页签：武器 MOD 改了什么 / 声音试听 ---------- */

/** 关键数值 + 来源：`mod` = MOD 脚本改过（用 MOD 的值），`vanilla` = 没改（用原版的值） */
export interface WeaponStatVal {
  value: string;
  source: "mod" | "vanilla";
  /** 原版值（仅当来源是 mod 时有参考意义，否则等于 value） */
  vanilla: string | null;
}

/** 武器关键数值（射速等取「MOD 优先，没改则原版」） */
export interface WeaponStats {
  damage: WeaponStatVal | null;
  cycleTime: WeaponStatVal | null;
  clipSize: WeaponStatVal | null;
  reloadDuration: WeaponStatVal | null;
  bullets: WeaponStatVal | null;
}

/** 武器脚本里被 MOD 改动的一个字段 */
export interface WeaponChange {
  key: string;
  label: string;
  /** 原版值；null = 原版没有这个字段（MOD 新增） */
  vanilla: string | null;
  /** 当前值；null = MOD 删掉了这个字段 */
  current: string | null;
}

/** 声音事件引用的一条音频文件 */
export interface SoundWave {
  /** 规范化路径：`sound/weapons/...wav` */
  path: string;
  /** `mod` 被 MOD 替换 / `vanilla` 原版自带 / `missing` 两边都没有 */
  source: "mod" | "vanilla" | "missing";
}

/** 一把武器的一个声音事件（开火 / 换弹 / 切枪 …） */
export interface WeaponSound {
  event: string;
  /** SoundData 里的键名（如 `single_shot`）；由事件前缀补出来的换弹/切枪等为空 */
  key: string;
  label: string;
  role: "fire" | "use" | "reload" | "miss" | "hit" | "deploy" | "zoom" | "other";
  /** 换弹类事件内的先后顺序（数字越小越先） */
  order: number;
  /** `mod` 事件被改过或含 MOD 替换的音效 / `vanilla` / `missing` 事件表里找不到 */
  source: "mod" | "vanilla" | "missing";
  missing: boolean;
  waves: SoundWave[];
}

/** 每发开火后跟播的一次动作音效（拉栓 / 推栓 / 泵动 / 单发装填） */
export interface WeaponFireAction {
  /** 声音事件名（与 WeaponSound.event 对齐） */
  event: string;
  /** 相对本发开火起点的秒数 */
  at: number;
}

/** 一次射击的完整循环（从武器第一人称模型的动画事件推出） */
export interface WeaponFireCycle {
  /** 每发开火后要跟播的动作音效（`at` 相对本发开火起点，秒） */
  actions: WeaponFireAction[];
  /** 单发装填武器的实际两发间隔（秒，取装填动画时长）；null = 用脚本 CycleTime */
  interval: number | null;
  /** 每发后自动装填（弹匣 1 发，如榴弹发射器） */
  autoReload: boolean;
}

export interface WeaponInfo {
  /** 脚本名（不含 .txt），如 `weapon_rifle` */
  key: string;
  /** 包内脚本路径 */
  script: string;
  /** 中文武器名 */
  name: string;
  /** 脚本里的英文名（printname） */
  printName: string;
  /** MOD 新增的官方没有的武器脚本 */
  custom: boolean;
  /** 脚本有字段改动 */
  scriptChanged: boolean;
  /** 只替换了声音，没有改脚本 */
  soundOnly: boolean;
  changes: WeaponChange[];
  stats: WeaponStats;
  sounds: WeaponSound[];
  /** 射击循环（拉栓 / 装填动作与真实间隔）；读不到模型事件时为 null */
  fireCycle: WeaponFireCycle | null;
}

export interface WeaponReport {
  isWeapon: boolean;
  /** 是否读到了官方游戏目录（没读到就没法对比原版） */
  hasVanilla: boolean;
  note: string | null;
  weapons: WeaponInfo[];
}

/** 脚本比对窗口：原版脚本与 MOD 脚本原文 */
export interface ScriptPair {
  /** 规范化后的包内脚本路径 */
  script: string;
  /** 脚本中文名 */
  name: string;
  /** 脚本里的 printname */
  printName: string;
  /** 原版脚本原文；官方没有 / 读不到时为 null */
  vanilla: string | null;
  /** MOD 包里的脚本原文；包里没有时为 null */
  current: string | null;
  /** MOD 新增的官方没有的脚本 */
  custom: boolean;
}

/** 脚本比对窗口当前比对的目标 */
export interface ScriptDiffTarget {
  libraryId: string | null;
  fileName: string;
  script: string;
  name: string;
}

/* ---------- 工具箱 · 物品档案 ---------- */

export interface ItemCategory {
  key: string;
  label: string;
  count: number;
}

export interface ItemSummary {
  /** `weapon_rifle` / `melee/crowbar` */
  key: string;
  /** 中文名 */
  name: string;
  /** 脚本里的英文名 */
  printName: string;
  /** 包内脚本路径 */
  script: string;
  category: string;
  categoryLabel: string;
  /** 列表里的小标签：伤害、弹匣、间隔等 */
  tags: string[];
}

export interface ItemCatalog {
  /** 配置的游戏目录（没读到就是 null，目录为空） */
  gameDir: string | null;
  total: number;
  categories: ItemCategory[];
  items: ItemSummary[];
}

export interface ItemField {
  key: string;
  label: string;
  value: string;
  hint: string | null;
}

export interface ItemFieldGroup {
  key: string;
  label: string;
  fields: ItemField[];
}

export interface ItemSourceFile {
  /** 官方包内相对路径，如 scripts/weapon_jockey_claw.txt */
  path: string;
  /** 所在原版 VPK 绝对路径；散装覆盖文件为 null */
  vpk: string | null;
  /** VPK 内条目路径（一般等于 path；散装文件为 null） */
  entry: string | null;
}

export interface ItemDetail {
  key: string;
  name: string;
  printName: string;
  script: string;
  /** 实际涉及的官方原版文件：物品脚本 + 关联声音事件所在的 game_sounds*.txt */
  sourceFiles: ItemSourceFile[];
  category: string;
  categoryLabel: string;
  tags: string[];
  groups: ItemFieldGroup[];
  sounds: WeaponSound[];
  /** 射击循环（单发装填的真实间隔 + 每发跟播的动作音）；近战 / 物品为 null */
  fireCycle: WeaponFireCycle | null;
  /** 试听间隔（秒）：枪械 = max(CycleTime, 装填 / 开火动画时长)；近战 = refire_delay */
  cycleSec: number | null;
  /** gun = 开火连发；melee = 连续挥击；item = 单次使用；other = 仅逐条试听 */
  cycleKind: string;
  notes: string[];
}

/** 列表用的精简版：几千条一起扫，不能把样例路径也带着走 */
export interface QcSummary {
  verdict: "ok" | "warn" | "invalid";
  checkedAt: number;
  fileCount: number;
  live: number;
  issues: number;
}

/** 批量质检里的一条 */
export interface QcItem {
  file: string;
  title: string;
  summary: QcSummary;
  /** 写 meta.json 失败之类（不影响结论） */
  note: string | null;
}

export interface ModEntry {
  /** 相对库目录的路径，游戏库里同时也是 addonlist.txt 的键，例如 `workshop/123.vpk` */
  fileName: string;
  absPath: string;
  title: string;
  /** 用户自定义名称（存在 MOD 自己的 meta.json 里） */
  customTitle: string | null;
  /** 工坊来源 id */
  workshopId: string | null;
  /** 工坊上的物品标题（原文，下载时记录，优先于文件名） */
  workshopTitle: string | null;
  /** 前置 MOD 列表（工坊页「必需物品」），详情面板显示依赖与下载状态 */
  requiredItems: RequiredItem[];
  /** 工坊网页的中文标题；没有中文版时为 null（界面回落 workshopTitle） */
  cnTitle: string | null;
  /** 工坊发布时间（毫秒）；本地文件没有这个概念，只有工坊来源才有 */
  publishedAt: number | null;
  /** 工坊页面上的简介（作者主要维护的那份） */
  workshopDescription: string | null;
  /** 加载优先级序号，0 最高 */
  priorityRank: number | null;
  analysis: ModAnalysis | null;
  /** 包内文件数的轻量缓存（扫描时从 meta.json 读），详情「文件」格第一帧就有值 */
  fileCount: number | null;
  /** 工坊接口给的包文件名（可能带子目录），扫描时从 meta.json 带出，详情第一帧就有值 */
  filename: string | null;
  /** 工坊内容直链 / 预览图地址，扫描时从 meta.json 带出 */
  fileUrl: string | null;
  previewUrl: string | null;
  /** 工坊简介：网页中文原文 + 分段，扫描时带出，详情第一帧就有值 */
  desc: string | null;
  descSegs: DescSeg[];
  /** 质检结论（精简版）；没质检过为 null。`invalid` 时列表打红标 */
  qc?: QcSummary | null;
  author: string | null;
  version: string | null;
  tags: string[];
  /** 按包内文件结构算出来的内容标签（地图 / 音效 / 幸存者贴图…）；设置里可切换显示哪一套 */
  contentTags: string[];
  description: string | null;
  enabled: boolean;
  sizeBytes: number;
  modifiedAt: number;
  hasImage: boolean;
  isWorkshop: boolean;
  valid: boolean;
  parseError: string | null;
  /** VPK 内容的 sha1（身份标识）。只有缓存命中或主动算过才有值 */
  sha1: string | null;
  /** 工坊侧最后更新时间（毫秒），检查更新拿它和接口比 */
  workshopUpdated: number | null;
  /** 所属合集的 id（一个 VPK 最多一个合集），没归合集为 null */
  groupId: string | null;
  /** 同一基名的 VPK 份数（含自己），>1 表示库里有多份，界面标「多」 */
  versions: number;
  /**
   * 多版本里**选中的那一份**（文件名小写、只留文件名）。同组的几条拿到同一个值。
   *
   * 选中的就是「启用时推给游戏的那一份」：新旧版并存时游戏里只该有一份，用哪一版
   * 是用户的决定。没选过为 null，界面按「当前版本 > 最新那版」回退。单份的 MOD 恒为 null。
   */
  activeVersion?: string | null;
  /**
   * 非 VPK 但按魔数确认为压缩包的格式（`zip` / `7z` / `rar` …）；VPK 为 null。
   * 压缩包只在列表里存档展示，不能启用/推送，并提示不要运行其中的可执行文件。
   */
  archive?: string | null;
}

export interface GameLocation {
  gameDir: string;
  dataDir: string;
  addonsDir: string;
  addonsDirExists: boolean;
  source: string;
}

/** 库类型：game = 游戏 addons 目录；folder = 用户自建目录 */
export type LibraryKind = "game" | "folder";

export interface Library {
  id: string;
  name: string;
  /** mods 所在目录 */
  path: string;
  kind: LibraryKind;
  gameDir?: string | null;
  createdAt: number;
}

export interface LibraryPayload {
  libraries: Library[];
  activeId: string | null;
}

/** 整库迁移的预检结果（只读，不动文件） */
export interface MigratePlan {
  source: string;
  target: string;
  /** 要搬的文件数（不含目录） */
  files: number;
  bytes: number;
  /** 同一个卷：直接 rename，瞬时完成、不占额外空间 */
  sameVolume: boolean;
  /** 目标盘可用字节；取不到就是 null */
  freeBytes: number | null;
  /** 通过符号链接装进游戏的个数：迁移后会断链，要重新应用清单 */
  linked: number;
}

/** 迁移进度（`library://migrate`） */
export interface MigrateProgress {
  phase: "copy" | "verify" | "done";
  doneFiles: number;
  totalFiles: number;
  doneBytes: number;
  totalBytes: number;
  current: string | null;
}

/** 迁移结果 */
export interface MigrateOutcome {
  plan: MigratePlan;
  /** `rename` = 同卷直接移动；`copy` = 跨卷复制 */
  mode: "rename" | "copy";
  /** 旧目录删掉了吗（`null` = 不涉及） */
  sourceRemoved: boolean | null;
  /** 补充说明（旧目录没删掉之类） */
  note: string | null;
}

/** 「安装到游戏」用的方式 */
export type InstallMode = "copy" | "hardlink" | "symlink";

/** 推送前预检结果：当前库到游戏 addons 之间，每种安装方式能不能用 */
export interface InstallProbe {
  /** 设置里当前选的方式 */
  configured: InstallMode;
  /** 硬链接能不能用（同卷） */
  hardlinkOk: boolean;
  /** 符号链接本进程直接就能建（已开 Windows「开发者模式」；预检不试建，只读注册表） */
  symlinkOk: boolean;
  /** 没开开发者模式，但子程序会弹一次 UAC 提权去建——方式可用，代价是一次授权 */
  symlinkNeedsElevation: boolean;
  /** 复制永远可用 */
  copyOk: boolean;
  /** 每种方式不可用的原因（能用的方式没有这一项） */
  reasons: Record<string, string>;
  /** 推荐方式：设置选的可用就用它，否则复制兜底 */
  recommended: InstallMode;
}

/**
 * 分片策略。
 *
 * - `queue`：把文件切成小块排队，谁下完一块谁取下一块（默认，抗慢连接）
 * - `segmented`：开始时按线程数均分区间，一条线程一段下到底
 */
export type DownloadStrategy = "queue" | "segmented";

/** 安装到游戏的落盘结果：实际用了哪种方式、有没有回退 */
export interface InstallResult {
  fileName: string;
  /** 实际生效的方式（链接建不起来时会变成 copy） */
  mode: InstallMode;
  /** 设置里要求的方式 */
  requested: InstallMode;
  /** 回退原因，例如「硬链接不可用（跨卷）」 */
  fallback: string | null;
}

/** 切页动画效果。取值和后端 `settings::PAGE_MOTION_EFFECTS` 一一对应 */
export type PageMotionEffect = "parallax" | "rise" | "scale" | "blur" | "wipe";

/** 切页动画缓动。取值和后端 `settings::PAGE_MOTION_EASES` 一一对应 */
export type PageMotionEase = "standard" | "soft" | "decel" | "spring";

/** 访问模式：匿名走中转/匿名接口；API 模式所有有 Key 版的请求都带用户的 Key */
export type RequestMode = "anonymous" | "own_key";

/**
 * 点主窗口关闭按钮时的行为。取值和后端 `settings::CLOSE_BEHAVIORS` 一一对应：
 * `tray` 收进托盘（默认）／`quit` 退出程序。
 */
export type CloseBehavior = "tray" | "quit";

/**
 * 封面填充方式。取值和后端 `settings::COVER_FITS` 一一对应：
 * - `cover`：裁切填满格子
 * - `contain`：整张显示；工坊封面会垫一层同图模糊底，其它位置留底色
 */
export type CoverFitMode = "cover" | "contain";

/** 四个位置的封面填充方式，字段名和后端 `settings::COVER_FIT_SLOTS` 一一对应 */
export interface CoverFit {
  /** 创意工坊物品封面 */
  workshop: CoverFitMode;
  /** MOD 库卡片模式 */
  card: CoverFitMode;
  /** MOD 库表格 / 列表模式 */
  row: CoverFitMode;
  /** MOD 详情抽屉顶部 */
  detail: CoverFitMode;
}

/** 封面位置，用于分项保存 */
export type CoverFitSlot = keyof CoverFit;

/** 全局代理模式：无代理直连 / 手填 HTTP 代理（兜底出口） */
export type ProxyMode = "none" | "http";

/** 下载出口：跟随网络设置 / 直连 / 代理 / IP 优选（只作用于 MOD 文件下载链路） */
export type DownloadEgress = "follow" | "direct" | "proxy" | "cdn";

export interface Settings {
  gameDir: string | null;
  gameDirSource: string | null;
  /** 游戏启动参数（Steam「启动选项」那一串），空串表示不加参数 */
  launchOptions: string;
  libraries: Library[];
  activeLibraryId: string | null;
  /** 工坊下载的并发连接数，1 表示单线程 */
  downloadThreads: number;
  /** 分片策略：queue = 小块队列（谁空谁取下一块）；segmented = 按线程均分区间 */
  downloadStrategy: DownloadStrategy;
  /** 小块大小（MB），只对小块队列有效；可选 1/2/4/8/16 */
  downloadBlockMb: number;
  /** 同时下载几条任务（1~5） */
  maxConcurrentDownloads: number;
  /** 下载完成后校验 VPK 结构与 CRC32 */
  verifyDownloads: boolean;
  /** 旧版「下载时使用代理」开关，仅用于兼容旧配置（= downloadEgress 为 follow） */
  downloadViaProxy: boolean;
  /** 旧版「CDN 节点优选」开关，仅用于兼容旧配置（= downloadEgress 为 cdn） */
  downloadCdnOptimize: boolean;
  /** 下载出口：follow 跟随网络设置 / direct 直连 / proxy 代理 / cdn IP 优选 */
  downloadEgress: DownloadEgress;
  /** 手动指定的 CDN 节点；null = 自动测速选优 */
  downloadCdnIp: string | null;
  /** 节流模式：当前网络按流量计费时，开始下载前先弹窗确认 */
  meteredGuard: boolean;
  /** 下载任务开始/完成/失败时在桌面右下角弹提醒 */
  notifications: boolean;
  /** 下载完成、MOD 入库后自动启用（装进游戏 addons 并写 addonlist.txt） */
  autoEnableAfterDownload: boolean;
  /** 下载 / 更新 MOD 时保留旧版本（旧文件改名为 <id>_v1.vpk，默认禁用） */
  keepOldVersionOnUpdate: boolean;
  /** 安装到游戏 addons 的方式 */
  installMode: InstallMode;
  /** 保存加载顺序时把 addonlist.txt 设成只读（防止游戏退出时把顺序覆盖掉） */
  addonlistLock: boolean;
  /** 全局代理模式：none 无代理 / http HTTP 代理（兜底出口） */
  proxyMode: ProxyMode;
  /** 是否开启 Steam 浏览加速（原本地加速，仅代理程序内 Steam 相关请求） */
  steamAccel: boolean;
  /** 是否启用 IP 优选（独立开关；Steam 浏览加速与下载出口 IP 优选都从此处取 IP） */
  ipOptimize: boolean;
  /** 全局 HTTP 代理地址（仅 http 模式使用），例如 http://127.0.0.1:7890 */
  proxy: string | null;
  /** 代理的 HTTP Basic 认证用户名（可空；企业代理一般要） */
  proxyUsername: string | null;
  /** 代理密码。和 settings.json 里其它配置一样是明文存的 */
  proxyPassword: string | null;
  /** Steam Web API Key（32 位十六进制）；只在「API 模式」下使用 */
  steamApiKey: string | null;
  /** 访问模式（后端值为 anonymous / own_key；空串表示老配置还没迁移） */
  requestMode: RequestMode;
  /** 是否已经完成首启模式选择；全新安装为 false，老配置迁移后为 true */
  firstRunDone: boolean;
  /**
   * 工坊浏览中转地址（Cloudflare Worker）。UI 已不暴露；匿名模式固定用内置中转。
   */
  workshopRelay: string;
  /** 标签显示语言：zh / en */
  tagLang: "zh" | "en";
  /** 标签来源：workshop（工坊标签）/ content（按 vpk 内容分析） */
  tagSource: "workshop" | "content";
  /** MOD 标题与简介显示哪一套文字：zh（网页中文）/ original（接口原文） */
  modTextLang: "zh" | "original";
  /** 服务器搜索区域（设置页和工具箱共用这一份，工具箱里换区会静默存回来） */
  serverRegion: string;
  /** 服务器列表一页铺多少台；0 = 不分页（一次全渲染） */
  serverPageSize: number;
  /** 服务器页的筛选条件，静默存盘，下次启动照旧 */
  serverFilters: ServerFilters;
  /** 启动后默认打开哪个页面：home / library / workshop / downloads / toolbox:spray|vpk|vtf|servers */
  startView: string;
  /**
   * 点主窗口关闭按钮时的行为：
   * - `tray`：收进托盘，程序继续跑（默认）
   * - `quit`：退出程序；真有下载在跑时会先弹一次确认
   */
  closeBehavior: CloseBehavior;
  /** 四处封面的填充方式，默认全 `auto`（= 各自原本的观感） */
  coverFit: CoverFit;
  /** 搜服务器时是否经代理出去（列表来自中转接口，直连多数情况就够） */
  serverViaProxy: boolean;
  /** 服务器屏蔽规则：命中的服不出现在搜索结果里 */
  serverBlocks: ServerBlockRule[];
  /**
   * 手动拉黑的服务器地址（`ip:port`，也可以只写 IP 挡住该 IP 的所有端口）。
   *
   * 和 `serverBlocks` 分两份存：拉黑一台不会在规则弹窗里多出一条，改规则也不动黑名单。
   * 搜索结果里这些地址会以 `blockedBy.kind === "black"` 的形式返回。
   */
  serverBlacklist: string[];
  /** 收藏的服务器地址 */
  favoriteServers: string[];
  lastScanAt: number | null;
  lastScanCount: number | null;
  /** 调试模式：额外开一个窗口实时显示后台日志 */
  debugMode: boolean;
  /** 标题栏是否常驻一枚帧率读数（诊断用，默认关） */
  showFps: boolean;
  /** 实验性功能：控制工具箱「游戏路径」「人物资源」两页是否显示（默认开） */
  experimentalFeatures: boolean;
  /** 切页动画效果：parallax / rise / scale / blur / wipe */
  pageMotion: PageMotionEffect;
  /** 切页动画时长（毫秒，100–600） */
  pageMotionMs: number;
  /** 切页动画缓动：standard / soft / decel / spring */
  pageMotionEase: PageMotionEase;
  /** 启动后自动给缺标题/标签的工坊 MOD 补一遍工坊数据（几千条时会跑很久） */
  autoBackfillTitles: boolean;
  /**
   * 批量操作前确认的阈值：检查更新 / 质检 / 冲突检测要处理的 MOD **超过**这个数时
   * 先弹窗问一句；`0` 表示一律不问。默认 20。
   */
  bulkConfirmThreshold: number;
  /** 打开 / 关闭日志窗口的快捷键，例如 `Ctrl+F12` */
  debugShortcut: string;
  /** 接收哪个频道的更新：stable / beta */
  updateChannel: string;
  /** 启动后自动查一次更新 */
  autoCheckUpdate: boolean;
  /** latest.json 地址（留空用内置默认） */
  updateUrl: string;
  /** 手工指定的更新线路 id；空 = 自动选择 */
  updateLine: string;
}

/** 一条服务器屏蔽规则：命中就不出现在搜索结果里 */
export interface ServerBlockRule {
  id: string;
  /**
   * addr = 按 IP/地址挡；name = 服务器名包含；map = 地图名包含；
   * black = 黑名单命中（后端把 `serverBlacklist` 临时转成规则返回，
   * 只出现在 `ServerInfo.blockedBy` 里，不再存进 `serverBlocks`）
   */
  kind: "addr" | "name" | "map" | "black";
  value: string;
  /** 关掉的规则留着不删，方便临时放行 */
  enabled: boolean;
}

/** 一次「启动游戏」走了哪条路：steam = Steam 协议，exe = 直接执行 */
export interface LaunchReport {
  via: "steam" | "exe";
  /** 实际传到游戏进程的参数（走 Steam 协议时为空） */
  args: string[];
  /** 退回 Steam 协议时的说明（比如 Steam 没在跑），正常为 null */
  note: string | null;
}

/** 把启动选项写进 Steam 的结果 */
export interface SteamLaunchOptionsSync {
  /** 实际写入的 localconfig.vdf */
  path: string;
  /** 改的是哪个账号（userdata 下的数字目录） */
  accountId: string;
  /** 备份文件；值没变化时为 null */
  backup: string | null;
  /** 改之前 Steam 里的那串 */
  previous: string | null;
  /** 这次是否真的改了文件 */
  changed: boolean;
}

/** MOD 清单里的一项：只记引用，删掉不影响库里的文件 */
export interface ListItem {
  /** 相对库目录的文件名（正斜杠） */
  file: string;
  /** 加入清单时的显示名 */
  title: string | null;
  /** 工坊 id，对方库里没有时可以照着下 */
  workshopId: string | null;
  /** 清单内的合集归组（整组加进来时才有）；同组的条目在清单里是连续一段 */
  groupId?: string | null;
  /** 合集名快照：库里那个合集被删了也能照原样显示 */
  groupName?: string | null;
}

/** 一个 MOD 清单（库内 `.saferoom/lists.json`） */
export interface ModList {
  id: string;
  name: string;
  mods: ListItem[];
  createdAt: number;
  updatedAt: number;
  note: string | null;
}

/**
 * 库里的「合集」（`.saferoom/groups.json`）。
 *
 * 合集是「几个 VPK 合起来才算一个 MOD」——分包地图就是典型，拆开单独加载缺关卡，
 * 必须一起启用、一起装、一起进清单。它和普通 MOD 是**数据层**的差别，不是分类标签：
 * 成员会从根列表里摘走，只在合集行里出现。
 */
export interface ModGroup {
  id: string;
  name: string;
  createdAt: number;
  /** workshop = 从工坊合集下来的；manual = 库里选中几个 MOD 建的 */
  source: "workshop" | "manual";
  /** 工坊合集 id（`source=workshop` 时才有） */
  collectionId: string | null;
  /** 合集成员（相对库根的文件名），顺序即加载顺序 */
  members: string[];
  /** 合集封面（工坊合集预览图）；手动建的合集没有 */
  cover: string | null;
  note: string | null;
}

export interface GroupsFile {
  version: number;
  groups: ModGroup[];
}

/** 一次「检查更新」里某个 MOD 的结论 */
export interface ModUpdate {
  file: string;
  workshopId: string;
  title: string;
  /** 本地记录的基线（毫秒）；null = 第一次检查，这轮只记基线 */
  knownUpdated: number | null;
  /** 工坊侧现在的更新时间（毫秒） */
  remoteUpdated: number;
  /** 工坊侧文件大小（字节） */
  remoteSize: number;
  /** vpk 里 addoninfo 写的版本号（作者不一定填） */
  localVersion: string | null;
  /** 是否确认有新版 */
  newer: boolean;
  /** 查询失败的原因 */
  error: string | null;
  /**
   * 同一个工坊物品在库里的其它份（更新时留档的 `<id>_v1.vpk`）。
   *
   * 这些和当前行是同一份 MOD 的不同版本，带同一个工坊 id，所以不单独占一行：
   * 查一次、更新一次就够。这里只用来提示「库里还有几份旧版」。
   */
  siblings: string[];
}

/** 补算 sha1 的结果 */
export interface Sha1Result {
  file: string;
  sha1: string | null;
  /** 算不出来的原因 */
  error: string | null;
}

/** 「校验」一个 MOD 的结果：查工坊 → 检查更新（下完）→ 比对封面 → 解析包 → 算 sha1 → 写 meta.json */
export interface VerifyReport {
  file: string;
  /** 界面上该显示的名字（自定义名 > 工坊标题 > addoninfo 标题） */
  title: string;
  workshopId: string | null;
  localSize: number;
  /** 这次重新算出来的 sha1 */
  sha1: string | null;
  /** 之前缓存的 sha1 */
  prevSha1: string | null;
  /** 本地内容和上次算哈希时不一样（被手动覆盖过 / 换了文件） */
  contentChanged: boolean;
  /** 工坊最新更新时间（毫秒），0 = 没查到 */
  remoteUpdated: number;
  /** 之前记录的版本基线 */
  knownUpdated: number | null;
  /** 工坊上有比本地新的版本 */
  newer: boolean;
  /** 有新版并且这次已经下完落盘，后面的解析和 sha1 都跑在新文件上 */
  updated: boolean;
  /** 新版已进下载队列（没能等到它下完时看这个） */
  queued: boolean;
  parseError: string | null;
  /** 这次解包记录下来的包内路径数 */
  fileCount: number;
  /** 顺手算出来的质检结论（勾了「解析 vpk」才有，缺省视为没跑） */
  qc?: QcSummary | null;
  /** 封面这次有变化：缺的补下了，或和工坊那张不一样换掉了 */
  coverFilled: boolean;
  /** 补充说明（跳过版本检查、基线已记录、下载没下成…） */
  note: string | null;
}

/** 冲突检测里参与比对的一个 MOD（按加载顺序，`rank` 从 1 开始） */
export interface ConflictMod {
  file: string;
  title: string;
  /** 加载位次：1 = 最先加载 = 优先级最高 */
  rank: number;
  /** 包内路径条数 */
  files: number;
  /** 自己的路径被更早加载的 MOD 占掉多少条 */
  lost: number;
  /** 自己占住、挡住后来者的路径条数 */
  won: number;
  /** 自己有多少条路径和上面重复（内容完全相同，谁生效都一样） */
  dup: number;
  /** 有没有拿到路径清单（没拿到就不参与判定） */
  indexed: boolean;
  /** 所属合集 id（不在任何合集里就是 null） */
  groupId?: string | null;
  /** 合集名 */
  groupName?: string | null;
  /** 在合集里的第几个（从 1 起） */
  groupPos?: number | null;
  /** 合集成员总数 */
  groupSize?: number | null;
}

/** 一组冲突：`winner` 先占了路径，`loser` 后来带的同一路径不生效 */
export interface ConflictPair {
  /** 覆盖者在 `report.mods` 里的下标 */
  winner: number;
  loser: number;
  /** 共享（被抢）的路径条数 */
  count: number;
  /** 路径样例（最多 40 条） */
  samples: string[];
}

/** 目录维度的冲突热度 */
export interface ConflictDir {
  dir: string;
  count: number;
}

/** 一轮冲突检测的结论 */
export interface ConflictReport {
  libraryId: string;
  libraryName: string;
  /** library（当前库已启用）/ list（某个清单）/ selection（列表里勾选的几个） */
  scope: "library" | "list" | "selection";
  scopeName: string;
  mods: ConflictMod[];
  pairs: ConflictPair[];
  /** 按冲突条数降序 */
  dirs: ConflictDir[];
  /** 登记过的路径总数（含重复被抢的） */
  totalPaths: number;
  /** 去重后的路径总数 */
  uniquePaths: number;
  /** 被覆盖的路径条目数（一个路径被 3 个 MOD 抢算 2 次） */
  conflictEntries: number;
  /** 被覆盖的路径数（去重） */
  conflictPaths: number;
  /** 路径相同但内容一致（CRC 一样）的条目数，不影响使用 */
  duplicateEntries: number;
  /** 至少有一次冲突的 MOD 数 */
  conflictedMods: number;
  /** 有路径没拿到的 MOD 数 */
  noIndex: number;
  /** 冲突对是否被截断（超过 200 组） */
  pairsTruncated: boolean;
  /** 清单里在库中找不到的文件 */
  missingFiles: string[];
  notes: string[];
  elapsedMs: number;
  builtAt: number;
}

/** 冲突检测任务的状态（`conflict://update` 推的整份快照） */
export interface ConflictJobState {
  id: string;
  libraryId: string;
  libraryName: string;
  scope: "library" | "list" | "selection";
  scopeName: string;
  status: "running" | "done" | "canceled";
  /** indexing（读包内路径）/ comparing（算冲突）/ done */
  phase: "indexing" | "comparing" | "done";
  total: number;
  done: number;
  percent: number;
  current: string;
  message: string;
  /** 这一轮现算了多少个包的路径（没有缓存） */
  indexed: number;
  report: ConflictReport | null;
  startedAt: number;
  finishedAt: number | null;
  cancelling: boolean;
}

/**
 * 「校验」要做的几件事，逐项可关。
 *
 * 和 `src/verify-steps.ts` 里的说明一一对应；后端 `VerifySteps` 同名字段，
 * 缺省全开（＝以前那种一整套校验）。
 *
 * 注意 `version` 依赖 `workshop`：不查工坊就没有「工坊现值」可比，
 * 后端会把这种组合当成「只比对不了」处理，界面上也联动取消。
 */
export interface VerifySteps {
  /** 查工坊接口 + 网页中文简介，重写 meta.json */
  workshop: boolean;
  /** 基线 vs 工坊现值，有新版就入队 */
  version: boolean;
  /** 补封面（地址变过才真下） */
  cover: boolean;
  /** 解析 vpk、记录包内路径、算内容标签与质检 */
  paths: boolean;
  /** 重算 sha1 并和上次比 */
  sha1: boolean;
}

/**
 * 全库校验任务的状态（后端 `verify://update` 推的整份快照，前端直接替换）。
 *
 * 和下载任务分开：它没有字节级进度，也不需要续传/暂停，
 * 进度就是「处理到第几个 MOD」。
 */
/** 全库校验的一条并发线路（下载页按它画分段进度条） */
export interface VerifyLane {
  /** 1 起的线路号，也是分段条的段序 */
  index: number;
  /** 手上这一条的显示名，空闲时为空 */
  current: string;
  /** 这条线路自己处理完的条数 */
  done: number;
  /** busy / idle / stopping / done */
  state: string;
}

/** CDN 节点优选：一个测过的节点 */
export interface CdnNode {
  ip: string;
  /** TCP 握手与 HTTPS 校验的平均值 */
  latencyMs: number;
  /** alidns / doh.pub / google / 系统 DNS / 手动 */
  source: string;
  /** IP 归属地（中文国家 / 地区名）；查不到为 null */
  geo: string | null;
  ok: boolean;
}

/** 设置页首屏：当前开关、最快节点、节点列表、缓存新旧 */
export interface CdnStatus {
  enabled: boolean;
  /** 真的会生效（节点池会被维护） */
  effective: boolean;
  customIp: string | null;
  host: string;
  best: CdnNode | null;
  nodes: CdnNode[];
  measuredAt: number;
  /** 缓存为空或超过 24 小时 */
  stale: boolean;
}

/** 一轮测速的进度（`cdn://update` 事件的载荷） */
export interface CdnJobState {
  /** measuring / done / failed / canceled */
  status: string;
  /** resolving / tcp / verify / done */
  phase: string;
  total: number;
  done: number;
  percent: number;
  message: string;
  host: string;
  nodes: CdnNode[];
  best: CdnNode | null;
  measuredAt: number;
  elapsedMs: number;
  cancelling: boolean;
  error: string | null;
}

/** 网络流量分类（与后端的 `NetKind` 一一对应） */
export type NetKind =
  | "download"
  | "workshop"
  | "image"
  | "update"
  | "probe"
  | "servers"
  | "other";

export interface NetKindStat {
  kind: NetKind;
  bytes: number;
  requests: number;
}

/** 三份流量账：本次运行 / 今天 / 累计 */
export interface NetStats {
  session: NetKindStat[];
  today: NetKindStat[];
  total: NetKindStat[];
  /** 今天（YYYY-MM-DD），调试用 */
  day: string;
  /** 累计从哪天开始记 */
  since: string;
}

/** 当前网络的计费状态 */
export interface NetCost {
  /** 计费网络（系统标记按流量计费，或蜂窝网络） */
  metered: boolean;
  /** 系统给的计费类型 */
  cost: "unrestricted" | "fixed" | "variable" | "unknown";
  /** 网络名：Wi-Fi 是 SSID，有线是连接名 */
  network: string;
  /** 蜂窝网络 */
  wwan: boolean;
  /** 有网 */
  connected: boolean;
  /** 判定失败的原因；此时 metered 一律为 false */
  error: string | null;
}

export interface VerifyJobState {
  id: string;
  libraryId: string;
  libraryName: string;
  status: "running" | "done" | "canceled";
  /** 这一轮要处理多少个 MOD（清点完才有值） */
  total: number;
  /** 已处理完的条数（成功 + 失败） */
  done: number;
  percent: number;
  /** 当前这条的显示名 */
  current: string;
  message: string;
  ok: number;
  /** 发现工坊新版并已加入下载队列 */
  newer: number;
  /** 补下封面的条数 */
  covers: number;
  /** 质检判「装了不生效」的条数（勾了「解析 vpk」才有） */
  invalid: number;
  failed: number;
  /** 失败明细（`标题：原因`），最多 20 条 */
  errors: string[];
  startedAt: number;
  finishedAt: number | null;
  /** 已请求取消，正在等手上这条跑完 */
  cancelling: boolean;
  /** 这一轮勾了哪几项（老版本后端没这个字段，按全选兜底） */
  steps?: VerifySteps;
  /** 并发线路数（老版本后端没这个字段时不显示分段条） */
  workers?: number;
  /** 各线路自己的进度；跑完清空 */
  lanes?: VerifyLane[];
}

/**
 * 单条校验的分阶段进度（右下角浮层）。
 *
 * 和 `VerifyJobState` 是两套东西：那个按「N 个 MOD 的第几个」算，给全库校验用；
 * 这个按「这一条走到第几步 + 阶段内比例」算，只给单条校验用。
 */
export interface OneVerifyState {
  /** 一次运行的标识（起跑时间戳 + 文件名） */
  run: string;
  /** 库内文件名，前端按它归并同一条 */
  file: string;
  /** 显示名：后端解析出 addoninfo / 工坊标题后会更正 */
  title: string;
  /** 当前阶段 id：open / workshop / version / sha1 / files / cover */
  stage: string;
  /** 当前阶段的中文说明 */
  label: string;
  /** 第几步（1 起，0 = 还没开始） */
  step: number;
  steps: number;
  percent: number;
  status: "running" | "done" | "failed";
  message: string;
  startedAt: number;
  finishedAt: number | null;
}

/**
 * 「按最新标准重刷 meta」的进度。
 *
 * 两个阶段：先批量取工坊数据（`fetch`），再逐文件写盘（`write`）。
 */export interface MetaNormalizeProgress {
  phase: "fetch" | "write";
  done: number;
  total: number;
}

/** 「按最新标准重刷 meta」的结果汇总 */
export interface MetaNormalizeReport {
  /** 扫到的 MOD 文件夹数 */
  total: number;
  /** 其中有工坊 id 的（能联网补齐） */
  withWorkshop: number;
  /** 新建的 meta.json */
  created: number;
  /** 内容确实变了、重写的 */
  updated: number;
  /** 本来就是新标准，没动 */
  unchanged: number;
  /** author 从昵称改成 SteamID64 的条数 */
  authorsMigrated: number;
  /** 工坊上查不到（已删除 / 私有 / 没网） */
  remoteMissing: number;
  /** 前几条失败原因 */
  failed: string[];
  note: string | null;
}

/**
 * 单个 MOD 的 `meta.json`（工坊原样字段）。
 *
 * 只包含详情面板要展示的那部分——包里那份还有校验时记下的路径清单，
 * 后端只给条数，几千条路径不往界面搬。
 */
export interface ModMetaView {
  workshopId: string | null;
  /** 工坊原文标题（接口语言） */
  title: string | null;
  /** 工坊网页的中文标题；抓不到为 null */
  cnTitle: string | null;
  /** 作者 SteamID64 */
  author: string | null;
  /** 抓取那一刻的昵称快照 */
  authorName: string | null;
  publishedAt: number | null;
  addedAt: number | null;
  sourceUrl: string | null;
  /** 工坊接口给的 vpk 文件名（可能带作者自己的子目录） */
  filename: string | null;
  fileSize: number | null;
  fileUrl: string | null;
  previewUrl: string | null;
  subscriptions: number | null;
  favorited: number | null;
  lifetimeSubscriptions: number | null;
  lifetimeFavorited: number | null;
  views: number | null;
  /** 工坊星级 1–5（来自工坊网页；没抓到或没评分是 null） */
  rating: number | null;
  /** 工坊评价条数 */
  ratingCount: number | null;
  workshopUpdated: number | null;
  /** 包内文件数（校验或拆包分析时数出来的；null = 这个包还没打开过） */
  fileCount: number | null;
  /** 工坊接口给的原文简介（作者写什么语言就是什么语言） */
  description: string | null;
  /** 工坊网页（简体中文）简介：面板直接显示这份，不联网 */
  desc: string | null;
  /** 简介的带链接分段版，空数组表示按 `desc` 平铺 */
  descSegs: DescSeg[];
  /** 抓这份简介的时间（毫秒） */
  descAt: number | null;
}

/** 保存加载顺序的结果 */
export interface OrderSaveResult {
  /** `addonlist.txt` 的完整路径（自建库没有这个文件，为 null） */
  path: string | null;
  /** 写进去的条目数 */
  count: number;
  /** 文件现在是不是只读 */
  locked: boolean;
}

/** 应用一个清单的结果 */
export interface ApplyListResult {
  name: string;
  /** 清单里启用上的 MOD 数 */
  enabled: number;
  /** 为了让清单成为独立的一份列表而关掉的库内 MOD 数 */
  disabled: number;
  /** 清单里有几个文件当前库里没有 */
  missing: number;
  path: string | null;
  locked: boolean;
  /** 这次真正推送进游戏的个数 */
  pushed: number;
  /** 推送失败的个数 */
  pushFailed: number;
  /**
   * 清单里的、addons 里本来就有的文件（这次跳过、没有重复复制或重建链接）。
   *
   * 和 `pushed` 分开记：跳过多少要说清楚，不然「推送 0 个」看着像什么都没干，
   * 实际上 addonlist 已经按清单重排过了。
   */
  reused: string[];
  /**
   * **实际**用的安装方式统计：方式 → 个数。
   *
   * 不能只报「设置里选的方式」—— 硬链接跨卷建不起来时会自动回退复制，
   * 界面上还写着「硬链接」就成了误导。
   */
  pushModes: [string, number][];
  /** 回退成别的方式的**文件名**（最多几个，原因见 pushFallbackReason） */
  pushFallbacks: string[];
  /** 回退过方式的文件数（可能比 pushFallbacks 多，那边封顶） */
  pushFallbackCount: number;
  /** 回退原因（去重）；没回退是 null */
  pushFallbackReason: string | null;
  /**
   * 写完 addonlist.txt 后回读到的启用条数。
   *
   * `null` = 自建库没有这个文件（只写了库内状态），不是失败。
   */
  addonlistEntries: number | null;
  /** 回读结果是否与预期一致（`null` = 自建库，不涉及） */
  addonlistOk: boolean | null;
  /** 回读失败 / 条数不符时的说明 */
  addonlistNote: string | null;
  /**
   * 这次顺手清掉的失效条目数（文件已经不在 addons 里的那些）。
   *
   * 老 addonlist 里会堆着装过又删掉的 MOD，留着只会让「只启用 6 个」和文件里
   * 九十多条全写 1 自相矛盾，所以应用清单时一并清掉。
   */
  addonlistPruned: number;
  /**
   * 推送前对游戏 addons 的体检结果（不推送 / 没配游戏目录时是 `null`）。
   *
   * `foreign` 非空表示这次**没有推送**：addons 里有不属于本库的文件。
   */
  sweep: AddonsSweep | null;
}

/** 推送前清理游戏 addons 目录的结果 */
export interface AddonsSweep {
  /** 与库里的 MOD 同名（或 `xxx_1`）的旧副本，已经移进回收站 */
  removed: string[];
  /** 想清却清不掉的（多半被游戏占着） */
  failed: string[];
  /** 库里没有收录的文件：非空就中止了整次推送，什么都没改 */
  foreign: string[];
}

/**
 * 推送清单时的实时进度（事件 `list://push` 的负载）。
 *
 * `phase` 的顺序是 start → push（每个文件一条，复制时还会按 120ms 节流再发）→ apply → done。
 */
export interface ListPushProgress {
  phase: "start" | "push" | "apply" | "done";
  /** 这次要推的 MOD 总数 */
  total: number;
  /** 已经处理完的个数（不含正在处理的那个） */
  done: number;
  /** 当前正在处理的文件名 */
  current: string | null;
  /** 实际生效的安装方式：copy / hardlink / symlink */
  mode: string;
  /** 本次是否真在搬文件（false 时只是写 addonlist） */
  push: boolean;
  /** 复制模式下的累计 / 总字节数（链接模式两者都是 0） */
  bytesDone: number;
  bytesTotal: number;
}

/** 一次更新检查的结果（`latest.json` 里当前频道 + 当前平台那一条） */
export interface UpdateCheck {
  /** 当前程序版本 */
  current: string;
  /** 这次查的频道：stable / beta */
  channel: string;
  /** 频道里的最新版本 */
  latest: string;
  /** 有没有新版本 */
  newer: boolean;
  notes: string | null;
  publishedAt: string | null;
  url: string;
  /** 安装包的 SHA-256（64 位小写十六进制；没有就拒绝下载） */
  sha256: string | null;
  /** 安装包字节数（0 / null 表示未知） */
  size: number | null;
}

/** 更新设置 */
export interface UpdatePrefs {
  channel: string;
  autoCheck: boolean;
  url: string;
  /** 手工指定的线路 id；空 = 自动（按顺序回退） */
  line: string;
}

/** 在线更新一条线路的探测结果（`update_probe_lines`） */
export interface UpdateLineProbe {
  /** 稳定 id：direct / 中转域名 / jsdelivr / custom */
  id: string;
  /** 界面显示名，例如「GitHub 原始线路」「gh-proxy.com 中转」 */
  label: string;
  /** direct / mirror / jsdelivr / custom */
  kind: string;
  url: string;
  /** 能不能拿到并解析出合法的 latest.json */
  ok: boolean;
  /** HTTP 状态码；连不上时是 null */
  status: number | null;
  /** 耗时毫秒 */
  ms: number;
  /** 失败原因 */
  error: string | null;
}

/** 下载安装包的进度（事件 `update://progress`） */
export interface UpdateProgress {
  /** download / verify / done */
  phase: string;
  done: number;
  total: number;
  /** done 阶段才有值：安装包落盘路径 */
  path: string | null;
}

/** 调试窗口里的一行后台日志 */
export interface DebugLogLine {
  seq: number;
  /** info / net / cmd / warn / error */
  level: string;
  target: string;
  message: string;
  at: number;
}

/** 网络连通性探测结果 */
export interface ProbeResult {
  ok: boolean;
  latencyMs: number;
  message: string;
}

/**
 * 一条链路的结论。
 *
 * `slow` / `warn` 都算「通」：前者只是慢，后者是服务端 5xx（链路没问题，对面有问题）。
 * `skip` 是当前配置下这条链路本来就不会被用到。
 */
export type NetCheckState = "ok" | "slow" | "warn" | "fail" | "skip";

/** 「设置 → 网络测试」里的一行 */
export interface NetCheckItem {
  id: string;
  label: string;
  /** 这条链路打到哪儿：域名或完整地址 */
  target: string;
  state: NetCheckState;
  latencyMs: number;
  /** 一句结论 */
  detail: string;
  /** 该怎么处理；没事就没有这一项 */
  hint?: string;
}

/** 一轮完整测试的结果（后端七条链路并行探，顺序固定） */
export interface NetCheckReport {
  /** 工坊解析这条路的出口：「直连」/「代理 127.0.0.1:7890」 */
  egress: string;
  /** 实际生效的代理地址（已打码），没配就是 null */
  proxy: string | null;
  /** 当前是否经 Steam 浏览加速代理（真实出口不是直连） */
  accel?: boolean;
  items: NetCheckItem[];
  passed: number;
  failed: number;
  skipped: number;
  elapsedMs: number;
}

export interface ScanResult {
  libraryId: string;
  libraryName: string;
  libraryKind: LibraryKind;
  modsDir: string;
  mods: ModEntry[];
  warnings: string[];
  scannedAt: number;
  elapsedMs: number;
  enabledCount: number;
  totalSize: number;
}

export interface ModDetail {
  entry: ModEntry;
  description: string;
  addonInfoRaw: string;
  vpkVersion: number | null;
  fileCount: number;
  analysis: ModAnalysis | null;
  /** 地图信息；不是地图包时为 null */
  mapInfo: VpkMapInfo | null;
  /** 质检报告（详情本来就要读包内路径，顺手算出来） */
  qc: QcReport | null;
}

/** 战役文件里声明的一个游戏模式，`chapters` 是这个模式下的关卡数 */
export interface MapMode {
  /** `coop` / `versus` / `survival` / `scavenge` … */
  key: string;
  chapters: number;
}

export interface MapChapter {
  /** 战役文件里的序号（`"1"` `"2"` …） */
  index: number;
  /** bsp 名，不含 `maps/` 和扩展名 */
  map: string;
  /** `DisplayName`；官方图是 `#L4D360UI_…` 本地化 token */
  title: string;
  /** 这个 bsp 在不在当前包里（合集的每个分卷各自只带几关） */
  inVpk: boolean;
}

export interface MapCampaign {
  /** 战役文件路径，例如 `missions/bts.txt`；没有战役文件时为空串 */
  file: string;
  /** 战役短名（服务器匹配用） */
  name: string;
  /** `DisplayTitle` */
  title: string;
  author: string | null;
  description: string | null;
  modes: MapMode[];
  /** 展示用的关卡表：优先 coop */
  chapters: MapChapter[];
  /** 建图代码用的地图名（第一关） */
  startMap: string | null;
}

export interface VpkMapInfo {
  campaigns: MapCampaign[];
  /** 包里所有 bsp 名（小写） */
  maps: string[];
  /** 有没有战役文件；没有时关卡表是按 bsp 名字凑的，模式未知 */
  hasMission: boolean;
}

/** 本程序进程树（SafeRoom + WebView2 子进程）的 CPU / 内存 / GPU 占用快照（标题栏性能检测用） */
export interface PerfSnapshot {
  cpuPct: number;
  memMb: number;
  gpuPct: number | null;
  /** 进程树里的进程总数（含主进程） */
  processCount: number;
  /** 进程树里 msedgewebview2.exe 的数量 */
  webview2Count: number;
  mainCpuPct: number;
  mainMemMb: number;
  webview2CpuPct: number;
  webview2MemMb: number;
}

export interface Bootstrap {
  settings: Settings;
  location: GameLocation | null;
  appVersion: string;
  /** 本机 WebView2 Runtime 版本号；非 Windows 或读不到时为 null */
  webview2Version?: string | null;
  /** 操作系统版本、CPU 架构、物理总内存（供「关于」卡片展示运行环境） */
  osVersion?: string | null;
  cpuArch?: string;
  totalMemory?: string | null;
  platform: string;
  configPath: string;
  /**
   * 上一轮初始化没删掉的项（配置目录里的 `reset.failed` 原文）；没有就是 null。
   * 有值时说明「磁盘上还留着旧配置，本次进程跑的是默认值」，得提示用户。
   */
  resetFailed?: string | null;
  /**
   * 上次启动**连续**没走到「窗口建好」的次数；0 表示上次是正常启动的。
   * 大于 0 说明上一轮在窗口出现前就退了（强杀、崩溃、WebView2 起不来都可能）。
   */
  bootAborted?: number;
}

/** 一个 MOD 没切成。 */
export interface ToggleFailure {
  /** 库内相对名 */
  fileName: string;
  message: string;
}

/**
 * 一次启用 / 禁用的结果。
 *
 * 自建库的开关是**真的装进游戏 / 真的从游戏里撤掉**，所以这里除了「成了几个」，
 * 还要交代搬了几个、复用了几个、撤掉了哪些、addonlist 写没写进去。
 */
export interface ToggleReport {
  /** 要求启用、现在确实在 addons 里的 */
  enabled: string[];
  /** 要求禁用、现在确实撤掉了的 */
  disabled: string[];
  failed: ToggleFailure[];
  /** 这次真正搬进 addons 的个数 */
  installed: number;
  /** 已经就位、没重复搬的个数 */
  reused: number;
  /** 这次从 addons 撤掉的文件名 */
  removed: string[];
  /** addons 里不属于本库的文件（没动，只提示） */
  foreign: string[];
  addonlistEntries: number | null;
  addonlistOk: boolean | null;
  addonlistNote: string | null;
  /** 实际用到的落盘方式，例如 [["copy", 3]] */
  modes: [string, number][];
  fallbackCount: number;
  fallbacks: string[];
  fallbackReason: string | null;
}

/** 启用 / 禁用的实时进度（事件 `mods://toggle` 的负载）。 */
export interface ToggleProgress {
  done: number;
  total: number;
  current: string | null;
  /** 复制模式的累计字节 / 总字节（链接模式都是 0） */
  bytesDone: number;
  bytesTotal: number;
}

/* ---------------- 创意工坊 ---------------- */

export interface PlayerInfo {
  index: number;
  name: string;
  /** 击杀数 */
  score: number;
  /** 已在线秒数 */
  duration: number;
}

export interface ServerRule {
  key: string;
  value: string;
}

export interface ServerDetail {
  info: ServerInfo;
  players: PlayerInfo[];
  /** 玩家列表拿不到时的原因（服务器可能不回应 A2S_PLAYER） */
  playersError: string | null;
  /** 服务器 cvar（游戏模式、难度、作弊开关…） */
  rules: ServerRule[];
  rulesError: string | null;
}

/** 工坊页面上的 tag 分组（Game Content / Game Modes），只存在于网页 HTML 里 */
export interface TagGroup {
  label: string;
  tags: string[];
}

/** 简介里的一段：`url` 有值就是可点链接（后端只放行 http/https） */
export interface DescSeg {
  text: string;
  url: string | null;
}

/** 工坊网页（简体中文）上的标题与简介，MOD 详情面板直接显示这份 */
export interface PageDesc {
  id: string;
  title: string | null;
  /** 网页上的作者昵称。昵称只有这一个来源（`profiles/?xml=1` 已去掉），
   *  拿不到就是 null，由界面显示 `authorSteamId`。 */
  authorName: string | null;
  description: string;
  segments: DescSeg[];
  /** 工坊页「必需物品」区块（前置 MOD）；空列表后端不序列化 */
  requiredItems?: RequiredItem[];
}

/**
 * 作者缓存里的一条：工坊物品 id → 作者昵称。
 *
 * 工坊下载的 vpk 大多没有 addoninfo，`author` 只能靠网页抓；抓一次存下来，
 * 列表、详情、重新扫描都复用同一份（全局，不属于某个库）。
 */
export interface AuthorEntry {
  /** 作者 SteamID64（17 位纯数字），不是工坊物品 id */
  id: string;
  name: string;
  /** 写入时间（毫秒），调试面板按它倒序 */
  at: number;
}

/** 补到的一个作者：物品 id 用来回写列表，作者 id 是缓存里的键 */
export interface AuthorFilled {
  workshopId: string;
  authorId: string;
  name: string;
}

/** 补作者的结果：抓几个、成几个、失败几个 */
export interface AuthorFillResult {
  requested: number;
  filled: AuthorFilled[];
  failed: number;
}

/**
 * 一条工坊收藏。
 *
 * 存的是**收藏那一刻的快照**（标题、封面、订阅数、标签），不是光存 id：
 * 只存 id 的话收藏页要么联网逐条重查、离线就白屏，要么只剩一串数字。
 * 对应的后端文件是配置目录下的 `favorites.json`。
 */
export interface FavoriteItem {
  id: string;
  title: string;
  previewUrl: string | null;
  tags: string[];
  subscriptions: number;
  fileSize: number;
  /** 工坊侧的更新时间（秒），不是收藏时间 */
  timeUpdated: number;
  isCollection: boolean;
  /** 收藏时间（毫秒）：列表按它倒序 */
  addedAt: number;
}

/** 调试窗口「全部缓存」里的一行：一个落盘文件 */
export interface CacheItem {
  key: string;
  label: string;
  note: string;
  path: string;
  exists: boolean;
  size: number;
  /** 修改时间（毫秒，0 = 文件不存在） */
  mtime: number;
  entries: number | null;
  /** 文件里记的版本号（`v8` 之类），没有就是空串 */
  extra: string;
}

/** 只在内存里、进程退出就没的那几份 */
export interface MemoryCache {
  label: string;
  value: string;
}

export interface CacheReport {
  library: string;
  libraryDir: string;
  configDir: string;
  totalSize: number;
  items: CacheItem[];
  memory: MemoryCache[];
}

/** 配置备份包里的一份文件 */
export interface ConfigBundleFile {
  name: string;
  title: string;
  note: string;
  /** 本地 / 包里有没有这份 */
  exists: boolean;
  size: number;
  /** 修改时间（毫秒，0 = 不知道或不存在） */
  mtime: number;
}

export interface ConfigBundleExport {
  path: string;
  count: number;
  bytes: number;
  /** 勾了但本地没有的 */
  missing: string[];
}

export interface ConfigBundleInspect {
  path: string;
  entries: ConfigBundleFile[];
  /** 包里认不得的条目，导入时忽略 */
  others: string[];
}

export interface ConfigBundleImport {
  restored: string[];
  missing: string[];
  /** 被覆盖、已备份成 `<名字>.bak` 的 */
  backup: string[];
}

export interface WorkshopItem {
  id: string;
  title: string;
  description: string;
  /** `description` 的分段版（带链接），渲染时优先用它 */
  descriptionSegments: DescSeg[];
  authorSteamId: string;
  authorName: string | null;
  previewUrl: string | null;
  fileSize: number;
  timeCreated: number;
  timeUpdated: number;
  tags: string[];
  subscriptions: number;
  favorited: number;
  /** 被订阅总次数（含已退订） */
  lifetimeSubscriptions: number;
  /** 历史收藏总数（工坊页「不重复收藏总计」） */
  lifetimeFavorited: number;
  /** 工坊页「不重复访客数」 */
  views: number;
  /** 星级 1–5，网页抓不到为 null */
  rating: number | null;
  /** 评价条数，网页抓不到为 null */
  ratingCount: number | null;
  /** 网页上的 tag 分组，抓不到为空数组 */
  tagGroups: TagGroup[];
  filename: string | null;
  /** UGC 内容 id（hcontent_file） */
  ugcId: string | null;
  /** CDN 直链 */
  fileUrl: string | null;
  banned: boolean;
  /** 本地已有该内容时的说明 */
  localState: string | null;
  /** 接口返回的完整字段（未截断），用于「全部字段」展示 */
  raw: Record<string, unknown>;
  /** 工坊网页抓到的中文标题（取不到则为空） */
  cnTitle: string | null;
  /** 工坊网页抓到的中文简介（纯文本） */
  cnDescription: string | null;
  /** 中文简介的分段版（带链接） */
  cnDescriptionSegments: DescSeg[];
  /** 工坊页顶部轮播的截图地址（已去掉查询串，按显示尺寸自己拼 imw/imh） */
  screenshots: string[];
  /** 这件物品被收进了哪些合集 */
  parentCollections: ParentCollection[];
  /** 「必需物品」：用上它之前得先有的东西（工坊页 Required items） */
  requiredItems: RequiredItem[];
}

/** 「必需物品」里的一项 */
export interface RequiredItem {
  id: string;
  title: string;
  /** 那一项的小封面，取不到为 null */
  previewUrl: string | null;
}

/** 物品所属的合集（工坊页底部「在 X 的 N 个合集中」那一块） */
export interface ParentCollection {
  id: string;
  title: string;
  /** 合集里有多少件物品，网页没写就是 null */
  itemCount: number | null;
  rating: number | null;
}

/** 工坊合集：一堆物品的收藏夹，本身不是可下载的文件 */
export interface WorkshopCollection {
  id: string;
  title: string;
  description: string;
  /** `description` 的分段版（带链接） */
  descriptionSegments: DescSeg[];
  previewUrl: string | null;
  authorSteamId: string;
  timeCreated: number;
  timeUpdated: number;
  /** 合集自身的「不重复访客数」 */
  views: number;
  /** 当前收藏人数 */
  favorited: number;
  /** 不重复收藏总计 */
  lifetimeFavorited: number;
  rating: number | null;
  ratingCount: number | null;
  tagGroups: TagGroup[];
  /** 接口给扁平 tag，网页分组抓不到时前端回退用它 */
  tags: string[];
  cnTitle: string | null;
  cnDescription: string | null;
  /** 中文简介的分段版（带链接） */
  cnDescriptionSegments: DescSeg[];
  /** 工坊页顶部轮播的截图地址（合集页通常只有封面，可能为空） */
  screenshots: string[];
  /** 已链接的合集：合集里 `filetype = 2` 的子项，指向另一个合集，单独一块列出 */
  linkedCollections: LinkedCollection[];
  /** 按作者排好的子项 */
  items: WorkshopItem[];
}

/**
 * 合集里「已链接的合集」的卡片信息。
 *
 * 它不是一个可下载的物品：点开要重新解析那个合集，才会拿到它自己的物品清单。
 * 空合集（0 件物品）后端会直接滤掉，不会出现在这个列表里。
 */
export interface LinkedCollection {
  id: string;
  title: string;
  previewUrl: string | null;
  /** 那个合集直接包含多少件东西；`null` = 没问到（网络失败 / 对方已不是合集） */
  itemCount: number | null;
  views: number;
  favorited: number;
}

/** `workshop_resolve` 的返回：单个物品，或者一个合集 */
export type WorkshopLookup =
  | ({ kind: "item" } & WorkshopItem)
  | ({ kind: "collection" } & WorkshopCollection);

export interface DownloadReport {
  id: string;
  /** game-cache / cdn */
  source: string;
  /** 实际使用的并发连接数（game-cache 为 0） */
  threads: number;
  libraryId: string;
  libraryPath: string;
  files: string[];
  elapsedMs: number;
}

/* ---------------- 下载队列 ---------------- */

export type DownloadStatus =
  | "queued"
  | "resolving"
  | "downloading"
  | "copying"
  /** 下载完了，正在校验 VPK 结构与 CRC32 */
  | "verifying"
  /** 合集任务的壳：子任务在跑，它只汇总进度，本身不下载 */
  | "grouping"
  | "paused"
  | "done"
  | "error"
  | "canceled";

/** 单个下载线程（一个 HTTP Range 分块）的实时进度 */
export interface ChunkProgress {
  index: number;
  /** 负责区间的起止字节（含两端） */
  start: number;
  end: number;
  done: number;
  /** 该线程瞬时速度，字节/秒 */
  speed: number;
  /** waiting / running / retrying / done */
  status: string;
}

export interface DownloadTask {
  key: string;
  workshopId: string;
  title: string;
  thumb: string | null;
  libraryId: string;
  libraryName: string;
  status: DownloadStatus;
  percent: number;
  message: string;
  bytesDone: number;
  bytesTotal: number;
  /** 字节/秒 */
  speed: number;
  threads: number;
  /** 多线程分块下载时每个线程的独立进度；单线程/缓存复制为空 */
  chunks: ChunkProgress[];
  source: string | null;
  /** 这条任务下载时实际用的代理；null 表示直连（游戏缓存复制也一定是 null） */
  proxy: string | null;
  /** 这一轮下载钉住的 CDN 节点 IP（null = 还没钉上，按系统 DNS 解析） */
  cdnIp?: string | null;
  /** 上面那个节点的归属地（中文国家 / 地区名）；查不到就是 null，只显示 IP */
  cdnGeo?: string | null;
  /**
   * 这一轮是不是走「IP 优选」。
   *
   * 和 `cdnIp` 分开：出口切到优选后、池子还没测出节点时 `cdnIp` 是空的，
   * 但流量确实按优选走。只看 `cdnIp` 会把这种卡片写成「直连」，看着像开关没生效。
   */
  cdn?: boolean;
  /** 入队时从详情页带过来的 CDN 直链（有就不必再解析一次） */
  directUrl?: string | null;
  files: string[];
  /**
   * 落盘的文件现在还在不在库里。
   *
   * 后端列任务时按磁盘现算：`done` 只是「当时下完并写进过库」，用户在 MOD 库里
   * 把 MOD 删掉之后这条记录仍然在，但文件已经没了。
   */
  filesPresent: boolean;
  error: string | null;
  createdAt: number;
  startedAt: number | null;
  finishedAt: number | null;
  /** 合集任务的子项（空 = 普通单物品任务） */
  items: DownloadItem[];
  /** 合集名（合集任务才有） */
  groupName: string | null;
  /** 来源工坊合集 id（合集任务才有） */
  collectionId: string | null;
  /** 父合集任务的 key（子任务才有）：前端据此把子任务从列表里藏起来 */
  parent: string | null;
  /** 落盘文件按魔数识别为压缩包时的格式（`zip` / `7z` …）；VPK 为 null */
  archive?: string | null;
}

/** 批量删除的结果（`mod_delete_many`） */
export interface DeleteManyResult {
  /** 删除后重新扫出来的库列表 */
  mods: ModEntry[];
  deleted: number;
  /** 没删掉的，一条一句「文件名：原因」 */
  failed: string[];
  /** 这轮是彻底删除（false = 移入回收站） */
  permanent: boolean;
}

/** 合集下载里的一个子项 */
export interface DownloadItem {
  workshopId: string;
  title: string;
  status: string;
  bytesTotal: number;
  /** 落盘后的相对文件名（完成后才有） */
  file: string | null;
  error: string | null;
  taskKey: string | null;
}

/** 合集下载的一个子项（入队时从前端传） */
export interface GroupDownloadItem {
  workshopId: string;
  title: string;
  thumb?: string | null;
  bytesTotal?: number;
}

/** 入队结果：`created=false` 表示同一个库、同一个物品已经在队列里，返回的是复用的那条 */
export interface EnqueueResult {
  task: DownloadTask;
  created: boolean;
}

/* ---------------- 服务器 ---------------- */

/** 服务器页的筛选条件（地图 / 人数 / 延迟 / VAC），和 settings.json 里那一份同构 */
export interface ServerFilters {
  /** 地图名，空串 = 全部 */
  map: string;
  /** any / empty 无人游玩 / has 有人在玩 / busy 8 人以上 / vacant 有空位 / full 满员 */
  players: string;
  /** 延迟上限：any / 50 / 100 / 200 */
  ping: string;
  /** VAC：any / on 仅 VAC / off 仅免 VAC */
  vac: string;
}

export interface ServerInfo {
  addr: string;
  name: string;
  map: string;
  game: string;
  players: number;
  maxPlayers: number;
  bots: number;
  pingMs: number;
  vac: boolean;
  password: boolean;
  version: string;
  /** 服务器类型原始字符：d 专用 / l 监听 / p SourceTV */
  dedicated: string;
  /** 服务器系统原始字符：l Linux / w Windows / m Mac */
  os: string;
  /** A2S 的 keywords，也就是 Steam 列表里的 gametype（coop / versus …） */
  keywords: string | null;
  /** 这次是否真的用 A2S 问过：false = 没问（延迟显示「—」），true + pingMs 0 = 问了没回应 */
  pinged: boolean;
  online: boolean;
  /**
   * 命中的屏蔽规则；有值时这台只在「黑名单」页签里出现，不进「全部」。
   *
   * 后端**不会**再把被屏蔽的服务器丢掉——否则用户根本看不到自己挡掉了什么。
   */
  blockedBy?: ServerBlockRule | null;
}

/* ---------------- VPK 工具箱 ---------------- */

export interface VpkTreeNode {
  name: string;
  kind: "dir" | "file";
  size: number;
  /** 目录树里的 CRC32；0 表示打包时没填，界面显示成 — */
  crc: number;
  path: string;
  children: VpkTreeNode[];
}

export interface VpkSummary {
  path: string;
  fileName: string;
  version: number;
  fileCount: number;
  totalBytes: number;
  storedBytes: number;
  root: VpkTreeNode;
}

export interface KvPair {
  key: string;
  value: string;
}

/** 点开包里某个文件时拿到的内容 */
export interface VpkEntryView {
  path: string;
  bytes: number;
  /** 目录树里记录的 CRC32；0 表示打包时没填 */
  crc: number;
  kind: "kv" | "text" | "image" | "audio" | "binary";
  text: string | null;
  truncated: boolean;
  kv: KvPair[];
  /**
   * 键值文件按原文结构转成的 JSON 文本（保留嵌套与同名重复键）。
   *
   * 有嵌套块或同名块时 `kv` 为空、只给这个：扁平成 `组.键` 的表会丢结构，
   * soundscapes 这类文件必须看嵌套 JSON 才对得上原意。
   */
  json: string | null;
  /** 图片 / 音频的预览数据（`data:` URL）；超过上限或格式不认识时为 null */
  media: EntryMedia | null;
  /** 需要额外告诉用户的一句话（例如「文件太大，没生成预览」） */
  note: string | null;
}

/** 图片 / 音频预览：`dataUrl` 直接给 `<img>` / `<audio>` 用 */
export interface EntryMedia {
  mime: string;
  dataUrl: string;
  /** 只有图片有：像素尺寸，解析不出来为 null */
  width: number | null;
  height: number | null;
  /** 只有 wav 有：格式、时长、电平；mp3 / ogg / flac 为 null */
  audio: AudioInfo | null;
}

/**
 * wav 头 + 波形扫一遍的结果。
 *
 * `peakDbfs` / `rmsDbfs` 是整段数字静音时才有 null —— 那时候「-inf」没法画成数字。
 */
export interface AudioInfo {
  /** `wFormatTag`：1 = PCM，3 = IEEE 浮点，0xFFFE = 扩展（按位深当整数 PCM） */
  formatTag: number;
  channels: number;
  sampleRate: number;
  bitsPerSample: number;
  /** 每秒字节数，乘 8 就是码率 */
  byteRate: number;
  durationMs: number;
  peakDbfs: number | null;
  rmsDbfs: number | null;
  /** 顶到满幅的样本数（削顶是压限留下的） */
  clipped: number;
  leadingSilenceMs: number;
  tailSilenceMs: number;
}

export interface SprayResult {
  path: string;
  fileName: string;
  bytes: number;
  textureName: string;
  /** 这次打进去几张喷漆（单张恒为 1） */
  count: number;
}

/** 批量打包的一步：把单张编码好落到临时目录，返回体积 */
export interface SprayStageResult {
  session: string;
  name: string;
  vtfBytes: number;
  vmtBytes: number;
  frames: number;
  /** 这张的 VTF 超过 512 KB，游戏可能不加载 */
  overLimit: boolean;
}

/** 计划里的一张喷漆 */
export interface SprayPlanItem {
  name: string;
  label: string;
  vtfBytes: number;
  vmtBytes: number;
  frames: number;
  overLimit: boolean;
  /** 这张的 VMT 文本（关掉 VMT 时为空串） */
  vmt: string;
}

/** 喷漆计划：VMT 预览文本 + 各文件预估字节数（无需真实像素） */
export interface SprayPlan {
  vmt: string;
  vtfBytes: number;
  vmtBytes: number;
  addonInfoBytes: number;
  /** scripts/sprays_manifest.txt 的字节数（喷漆清单） */
  manifestBytes: number;
  vpkBytes: number;
  mipCount: number;
  frames: number;
  /** 封面 addonimage.jpg 的字节数，0 表示不生成 */
  coverBytes: number;
  /** L4D2 喷漆 VTF 的实际上限（字节），超出后游戏可能不加载 */
  l4d2Limit: number;
  /** 逐张明细，顺序同请求里的 items */
  items: SprayPlanItem[];
}

export interface DownloadProgress {
  id: string;
  phase: "resolving" | "downloading" | "copying" | "done" | "error";
  percent: number | null;
  message: string;
}

export type ViewKey = "home" | "library" | "workshop" | "downloads" | "toolbox" | "settings";

/**
 * 「去设置」能直接落到的那几项。
 *
 * 值就是设置页里对应元素的 id 后缀（拼成 `set-<anchor>`），两边改名要一起改。
 * 只收**真的会被别的页面指过去**的那几项，不是设置页的目录——列全了没人维护。
 */
export type SettingsAnchor =
  | "game-dir"
  | "library"
  | "proxy"
  | "api-mode"
  | "request-mode"
  | "steam-key"
  | "relay";
/**
 * 列表顶部那排筛选。
 *
 * 前三个是启用状态（互相独立），后三个是来源 / 有效性：
 * 「创意工坊」「本地导入」按来源分，「无效」按质检结论分。
 */
export type FilterKey =
  | "all"
  | "enabled"
  | "disabled"
  | "workshop"
  | "imported"
  | "invalid";
export type SortKey = "default" | "priority" | "title" | "size" | "recent";

/* ---------------- VTF 解析 ---------------- */

/** 解析对象：磁盘上的文件，或 VPK 里的某个条目 */
export type VtfSource =
  | { kind: "file"; path: string }
  | { kind: "vpk"; vpk: string; entry: string };

/** 预览图：后端解好的 RGBA8888，base64 编码，交给 canvas 画 */
export interface VtfPreview {
  ok: boolean;
  message: string | null;
  width: number;
  height: number;
  sourceWidth: number;
  sourceHeight: number;
  level: number;
  frame: number;
  pixels: string;
}

/** 导出用的整帧原始像素：width/height 是这一级 mip 的真实尺寸，不是预览缩放后的 */
export interface VtfFrameRgba {
  width: number;
  height: number;
  level: number;
  frame: number;
  pixels: string;
}

export interface VtfFlag {
  bit: number;
  name: string;
  set: boolean;
}

export interface VtfResource {
  typeId: number;
  name: string;
  flags: number;
  offset: number;
  /** `RSRCF_HAS_NO_DATA_CHUNK`：最后 4 字节是内联值，不是偏移 */
  inline: boolean;
}

export interface VtfMip {
  level: number;
  width: number;
  height: number;
  offset: number;
  bytes: number;
}

export interface VtfThumb {
  offset: number;
  bytes: number;
  width: number;
  height: number;
  formatName: string;
  preview: VtfPreview;
}

export interface VtfSegment {
  label: string;
  kind: "header" | "thumb" | "image" | "extra";
  offset: number;
  bytes: number;
}

export interface VtfCheck {
  key: string;
  label: string;
  ok: boolean;
  /** 只是提示，不算「不满足」：例如没有 alpha 只影响透明喷漆 */
  hint?: boolean;
  detail: string;
}

export interface VtfInfo {
  name: string;
  origin: string;
  sourceKind: "file" | "vpk";
  fileBytes: number;

  version: string;
  major: number;
  minor: number;
  headerSize: number;
  expectedHeaderSize: number;
  width: number;
  height: number;
  depth: number;
  frames: number;
  startFrame: number;
  flags: number;
  flagRows: VtfFlag[];
  reflectivity: [number, number, number];
  bumpScale: number;

  imageFormat: number;
  imageFormatName: string;
  mipCount: number;
  maxMips: number;
  lowResFormat: number;
  lowResFormatName: string;
  lowResWidth: number;
  lowResHeight: number;

  faces: number;
  isCube: boolean;

  resources: VtfResource[];
  mips: VtfMip[];
  thumbnail: VtfThumb | null;
  imageOffset: number;
  imageBytes: number;
  layout: VtfSegment[];
  trailingBytes: number;
  computedBytes: number;

  checks: VtfCheck[];
  warnings: string[];
  headerDump: number[];
  preview: VtfPreview;
}

/* ---------------- 浏览器扩展联动（saferoom:// 深链） ---------------- */

/** 浏览器里点「使用 SafeRoom 下载」之后，后端处理完这条链接的结论 */
export interface DeeplinkNotice {
  workshopId: string;
  /** 是否已经进了下载队列 */
  ok: boolean;
  /** 入队时的任务标题（后台解析到中文名后会再更新一次） */
  title: string | null;
  /** 失败原因，比如「还没有任何 MOD 库」 */
  error: string | null;
  /** 队列里本来就有这条（同一个库、同一个物品），没有新建任务 */
  duplicate?: boolean;
}

/** `saferoom://` 协议注册现状 */
export interface DeeplinkStatus {
  /** 注册表里当前指向的命令行，null = 没注册 */
  command: string | null;
  /** 当前进程的可执行文件路径 */
  exe: string;
  /** 注册的命令行是否就是当前这个 exe */
  matchesCurrent: boolean;
}

/* ---------------- 从系统拖入导入 ---------------- */

/** 拖入的候选文件（文件夹 / 压缩包已被展开成里面的 vpk） */
export interface DroppedFile {
  path: string;
  fileName: string;
  size: number;
  /** 库里已有同名文件：导入时会自动改名 */
  exists: boolean;
  /** file / folder / archive：压缩包里的条目指向临时目录 */
  sourceKind: "file" | "folder" | "archive";
  /** 来自哪个压缩包（仅 sourceKind === "archive"） */
  archiveName: string | null;
  /** 压缩包内的路径（仅 sourceKind === "archive"） */
  entryName: string | null;
}

export interface ImportReport {
  /** 实际落进库的文件名（可能带 `_1` 后缀） */
  imported: string[];
  skipped: string[];
  errors: string[];
  /** copy / move */
  mode: string;
  /** 文件名就是工坊 id、且本地 sha1 和工坊直链指纹对得上，按工坊 MOD 入库的那几个 */
  recognized: RecognizedImport[];
}

/** 把库根平铺的本地 MOD 整理成专用文件夹的迁移结果 */
export interface OrganizeLocalReport {
  migrated: Array<{
    old: string;
    new: string;
    title: string;
    cover: boolean;
  }>;
  skipped: string[];
  errors: string[];
}

/** 拖入的 vpk 被认成工坊物品的那一条 */
export interface RecognizedImport {
  /** 库内相对路径（`<id>/<id>.vpk`） */
  file: string;
  workshopId: string;
  title: string;
}

/**
 * 拖进来那一刻的「核对」进度（`import://verify` 载荷）。
 * 每个文件两条：先 `checking`，再 workshop / plain / skip / error 之一。
 */
export interface ImportVerifyUpdate {
  path: string;
  verdict: "checking" | "workshop" | "plain" | "skip" | "error";
  workshopId: string | null;
  /** 认成工坊物品时的标题，其余为 null */
  title: string | null;
  /** 没认成的原因（体积不符 / 指纹不符 / 接口查不到…），给悬浮提示用 */
  note: string | null;
  /** 已核完几个；`checking` 时是「前面已核完的」 */
  done: number;
  total: number;
}

/**
 * 真正入库（复制 / 移动）时的进度（`import://progress` 载荷）。
 * 复制几百 MB 要十几秒，靠这条事件画进度条，别让界面只说一句「导入中…」。
 */
export interface ImportProgress {
  /** 已处理字节（跨文件累计，到 `total` 就是全部搬完） */
  done: number;
  /** 这批文件的总体积 */
  total: number;
  /** 正在搬的文件名 */
  file: string;
  /** 第几个（1 基） */
  index: number;
  files: number;
  /** copy / move */
  mode: string;
}

/** 另存图片的结果（用户取消时整条为 null） */
export interface SavedImage {
  path: string;
  bytes: number;
}

/* ---------------- 工坊浏览（QueryFiles） ---------------- */

/**
 * 工坊浏览列表里的一条。
 *
 * 后端从 `QueryFiles` 的 51 个字段里只留了卡片要用的这些——想加字段（比如作者 id）
 * 要去 `workshop.rs` 的 `browse_item_from` 里加，前端单独取是拿不到的。
 */
export interface BrowseItem {
  id: string;
  title: string;
  previewUrl: string | null;
  fileSize: number;
  timeCreated: number;
  timeUpdated: number;
  /** 当前订阅数 */
  subscriptions: number;
  /** 收藏数 */
  favorited: number;
  views: number;
  tags: string[];
  votesUp: number;
  votesDown: number;
  banned: boolean;
  /** 合集（`file_type=2`，注意别和查询参数 `filetype=1` 混） */
  isCollection: boolean;
  shortDescription: string;
}

export interface BrowsePage {
  total: number;
  page: number;
  /** 每页条数是后端与 Worker 写死的 100，前端不该按它算别的 */
  perPage: number;
  items: BrowseItem[];
  /** 游标深分页的下一页游标；page 请求没有这个字段（null） */
  nextCursor: string | null;
}

/**
 * 内置的工坊浏览中转地址，和 Rust 端 `settings::DEFAULT_WORKSHOP_RELAY`
 * 是同一个值（改一处要改两处）。
 *
 * 后端 `Settings::default()`、字段缺失、空串三者都落到这个地址——空串不再
 * 表示直连（漏填和「故意直连」长得一模一样，混在一起容易掉进必须自备 key 的状态）。
 */
export const DEFAULT_WORKSHOP_RELAY = "https://queryfile.l4d2game.workers.dev";

/** 访问模式的两个取值，和 Rust 端 `settings::REQUEST_MODE_*` 一致 */
export const REQUEST_MODE_ANONYMOUS: RequestMode = "anonymous";
export const REQUEST_MODE_OWN_KEY: RequestMode = "own_key";

/**
 * 「直连 Steam」的显式取值，和 Rust 端 `settings::WORKSHOP_RELAY_DIRECT` 一致。
 * 存的是这个哨兵而不是空串，配置里一眼能看出是故意关掉中转。
 */
export const WORKSHOP_RELAY_DIRECT = "direct";

/* ---------- 工具箱 · 原版路径 ---------- */

/** 原版路径的一个来源：官方 VPK 里的条目，或游戏目录里真实存在的散装文件 */
export interface VanillaSource {
  kind: "vpk" | "loose";
  /** 所在内容根：left4dead2 / left4dead2_dlc1..3 / update */
  root: string;
  /** 界面标签：pak01 · update / 散装 · update · sound */
  label: string;
  /** 来源的实际磁盘路径：pak01_dir.vpk 的完整路径，或散装文件本身 */
  path: string;
  /** 多来源同时命中时，只有优先级最高的这一条为 true */
  effective: boolean;
}

/** 一条原版路径及其全部来源（已按优先级从高到低排好） */
export interface VanillaEntry {
  path: string;
  sources: VanillaSource[];
}

/** 原版路径查询的一页结果 */
export interface VanillaPage {
  gameDir: string | null;
  totalPaths: number;
  multiPaths: number;
  vpkPaths: number;
  loosePaths: number;
  vpkSources: number;
  looseSources: number;
  totalMatched: number;
  page: number;
  pageSize: number;
  entries: VanillaEntry[];
}

/* ---------- 工具箱 · 音效缓存 ---------- */

export interface SoundCacheSkip {
  path: string;
  reason: string;
}

export interface SoundCacheResult {
  selectedDir: string;
  soundDir: string;
  cachePath: string;
  wavFiles: number;
  mp3Files: number;
  entries: number;
  bytes: number;
  generatedExtras: number;
  skipped: SoundCacheSkip[];
}

export interface SoundCacheProgress {
  done: number;
  total: number;
  current: string;
}

export interface SoundCacheFormatStat {
  label: string;
  count: number;
}

export interface SoundCacheEntry {
  index: number;
  path: string;
  fileSize: number;
  flags: number;
  formatLabel: string;
  sampleRate: number;
  channels: number;
  bits: number;
  isMp3: boolean;
  hasExtra: boolean;
  dataOffset: number;
  dataSize: number;
  loopStart: number;
  frames: number;
  duration: number;
  extraSize: number;
  phonemeCount: number;
  emphasisCount: number;
  voiceDuck: boolean;
  extraValid: boolean;
}

export interface SoundCacheAnalysis {
  cachePath: string;
  cacheSize: number;
  modifiedMs: number | null;
  header: number[];
  entryCount: number;
  wavCount: number;
  mp3Count: number;
  otherCount: number;
  extraCount: number;
  totalPhonemes: number;
  totalEmphasis: number;
  totalDuration: number;
  extraBytes: number;
  formats: SoundCacheFormatStat[];
  entries: SoundCacheEntry[];
}

/** 音素 ID 对照表的一行：VDAT 数字 ID ↔ sound.cache 码点 ↔ IPA 字符 */
export interface PhonemeId {
  pid: number;
  code: number;
  ipa: string;
}

export interface SoundCachePhoneme {
  code: number;
  ipa: string;
  start: number;
  end: number;
}

export interface SoundCacheEmphasis {
  time: number;
  weight: number;
}

export interface SoundCacheEntryExtra {
  index: number;
  path: string;
  hasExtra: boolean;
  extraSize: number;
  extraHex: string;
  phonemes: SoundCachePhoneme[];
  emphasis: SoundCacheEmphasis[];
  voiceDuck: boolean;
  valid: boolean;
}

/** 单条音频的台词：vdat = WAV 内嵌原文，script = 语音脚本注释，none = 没有 */
export interface SoundCacheDialogue {
  text: string;
  source: "vdat" | "script" | "none" | string;
  script: string | null;
}

/* ---------- 工具箱 · 人物资源 ---------- */

export interface CharacterCounts {
  model: number;
  texture: number;
  script: number;
  voice: number;
  total: number;
}

export interface CharacterSummary {
  id: string;
  name: string;
  role: string;
  faction: "survivor" | "infected";
  counts: CharacterCounts;
}

export interface CharacterCatalog {
  gameDir: string | null;
  characters: CharacterSummary[];
  total: number;
}

export interface CharacterResource {
  /** 资源路径（相对游戏内容根，正斜杠小写） */
  path: string;
  name: string;
  ext: string;
  category: "model" | "texture" | "script" | "voice";
  sourceKind: "vpk" | "loose";
  sourceLabel: string;
  /** 生效来源的实际路径：VPK 是 pak01_dir.vpk 的完整路径，散装是文件本身 */
  sourcePath: string;
  /** 引用这条资源的原版脚本路径（语音主要是 scripts/game_sounds_*.txt） */
  refs: string[];
}

/** 文件类型（扩展名）计数 */
export interface CharacterExtCount {
  ext: string;
  count: number;
}

export interface CharacterPage {
  id: string;
  category: string;
  total: number;
  page: number;
  pageSize: number;
  /** 当前人物 + 分类 + 关键字下各文件类型的数量（不受文件类型筛选影响） */
  exts: CharacterExtCount[];
  /** 按引用脚本统计；path 为空表示没有脚本直接引用 */
  refScripts: { path: string; count: number }[];
  items: CharacterResource[];
}

/** 一条语音在某个脚本里的引用现场（含上方 // 注释） */
export interface CharacterRefContext {
  script: string;
  sourceLabel: string;
  resource: string;
  entryName: string;
  /** 直接显示的原文片段，包含注释 */
  text: string;
  comment: string | null;
  lineStart: number;
  lineEnd: number;
  note: string | null;
}

/* ---------------- 首页 Steam 卡片 ---------------- */

/** 本机当前登录的 Steam 账号 */
export interface SteamAccount {
  steamid: string;
  persona: string;
  /** 本地头像缓存转成的 data URL；没有缓存时为 null */
  avatar: string | null;
}

/** 正在玩 L4D2 的好友 */
export interface SteamPlayingFriend {
  steamid: string;
  name: string;
  avatar: string | null;
  /** `gameextrainfo`，例如 `Left 4 Dead 2` */
  gameName: string | null;
  /** 好友所在服务器（`ip:端口`）；对方未公开时为 null */
  serverIp: string | null;
}

/** `steam_presence` 的返回：本机登录状态 + 好友动态 */
export interface SteamPresence {
  running: boolean;
  loggedIn: boolean;
  account: SteamAccount | null;
  /** 当前请求模式配了 Web API Key；配了走 Web API，没配走本机 Steam 客户端 */
  apiReady: boolean;
  /** 好友数据来源：local = 本机 Steam 客户端（免 Key），webapi = 带 Key 请求，null = 没取到 */
  friendsSource: "local" | "webapi" | null;
  friends: SteamPlayingFriend[];
  updatedAt: number;
  /** 好友动态查询失败的原因；本地登录状态不受影响 */
  error: string | null;
}

/** 当前 Steam 账号在 L4D2 下订阅的一个工坊 MOD（`steam_subscriptions` 的一条） */
export interface SteamSubscribedMod {
  /** 工坊物品 id（纯数字字符串） */
  id: string;
  title: string;
  previewUrl: string | null;
  shortDescription: string | null;
  /** 字节数 */
  fileSize: number;
  /** 订阅数 */
  subscriptions: number;
  /** 收藏数 */
  favorited: number;
  /** 秒级时间戳 */
  timeCreated: number;
  /** 秒级时间戳 */
  timeUpdated: number;
  banned: boolean;
}

/** `steam_subscriptions` 的返回：当前账号的 L4D2 订阅列表 */
export interface SteamSubscriptions {
  steamid: string;
  items: SteamSubscribedMod[];
  updatedAt: number;
}

/** Steam 浏览加速状态（`accel_status` / `accel_start` / `accel_stop` 的返回） */
export interface AccelStatus {
  running: boolean;
  /** 本机加速代理监听端口（自动分配；未运行时为 0） */
  port: number;
  /** 会被本机代理接管的 Steam 域名白名单 */
  domains: string[];
  /** 本地证书（仅本程序信任）的 SHA-256 指纹（大写冒号分隔）；还没生成过时为 null */
  caFingerprint: string | null;
  /** 开启时间（毫秒时间戳） */
  startedAt: number | null;
  requests: number;
  failures: number;
  /** 上一次开启或关闭失败的原因；成功后为 null */
  error: string | null;
}

/** SMX（SourceMod 插件）只读解析 / 反汇编 / 近似反编译结果 */
export interface SmxSource {
  kind: "file" | "vpk";
  path?: string;
  vpk?: string;
  entry?: string;
}

export interface SmxSection {
  name: string;
  dataOffset: number;
  size: number;
}

export interface SmxHeader {
  magic: string;
  version: number;
  versionLabel: string;
  compression: number;
  diskSize: number;
  imageSize: number;
  stringtab: number;
  dataoffs: number;
  codeVersion: number;
  codeFeatures: number;
  cellSize: number;
  codeFlags: number;
  main: number;
  bytecodeCells: number;
  isV2Code: boolean;
  hasRtti: boolean;
  hasLegacyDebug: boolean;
}

export interface SmxPublic {
  name: string;
  address: number;
}

export interface SmxVar {
  name: string;
  address: number;
  vclass: number;
  vclassLabel: string;
  typeId: number;
}

export interface SmxMethod {
  index: number;
  name: string;
  publicName: string | null;
  start: number;
  end: number;
  signatureOffset: number;
  returnType: string;
  paramCount: number;
  isPublic: boolean;
  startLine: number | null;
  locals: SmxVar[];
  disassembly: string;
  pseudoCode: string;
  notes: string[];
}

export interface SmxDataString {
  address: number;
  value: string;
}

export interface SmxStats {
  sections: number;
  publics: number;
  natives: number;
  pubvars: number;
  methods: number;
  strings: number;
  sourceLines: number;
  instructions: number;
}

export interface SmxAnalysis {
  fileName: string;
  size: number;
  header: SmxHeader;
  sections: SmxSection[];
  sourceFiles: string[];
  pluginInfo: [string, string][];
  strings: SmxDataString[];
  publics: SmxPublic[];
  natives: string[];
  pubvars: SmxPublic[];
  tags: [number, string][];
  globals: SmxVar[];
  enums: string[];
  classdefs: string[];
  methods: SmxMethod[];
  fullDisassembly: string;
  pseudoSource: string;
  stats: SmxStats;
}

/** 已导入的外部字体文件（存在配置目录的 fonts/ 下） */
export interface CustomFont {
  /** fonts/ 里的文件名，前端存这个当唯一键 */
  file: string;
  /** 展示名：文件主名 */
  label: string;
  size: number;
}
