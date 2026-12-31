import { convertFileSrc, invoke } from "@tauri-apps/api/core";
import { open as dialogOpen } from "@tauri-apps/plugin-dialog";
import { mockApi } from "./mock";
import type {
  ApplyListResult,
  UpdateCheck,
  UpdateLineProbe,
  UpdatePrefs,
  AuthorEntry,
  AuthorFillResult,
  Bootstrap,
  BrowsePage,
  CacheReport,
  CdnJobState,
  CdnStatus,
  ConfigBundleExport,
  ConfigBundleFile,
  ConfigBundleImport,
  ConfigBundleInspect,
  CustomFont,
  NetCost,
  NetStats,
  ConflictJobState,
  DebugLogLine,
  DeleteManyResult,
  DeeplinkNotice,
  DeeplinkStatus,
  FavoriteItem,
  DownloadTask,
  DownloadStrategy,
  CloseBehavior,
  CoverFitMode,
  CoverFitSlot,
  GroupDownloadItem,
  DroppedFile,
  EnqueueResult,
  GameLocation,
  GroupsFile,
  ImportProgress,
  ImportReport,
  ImportVerifyUpdate,
  OrganizeLocalReport,
  InstallMode,
  InstallProbe,
  InstallResult,
  LaunchReport,
  SteamLaunchOptionsSync,
  LibraryPayload,
  ListItem,
  MigrateOutcome,
  MigratePlan,
  MigrateProgress,
  ModAnalysis,
  ModEntry,
  ModDetail,
  QcItem,
  QcReport,
  ModList,
  ModMetaView,
  MetaNormalizeProgress,
  MetaNormalizeReport,
  ModUpdate,
  NetCheckReport,
  OrderSaveResult,
  PageDesc,
  ProbeResult,
  SavedImage,
  ScanResult,
  Sha1Result,
  ServerDetail,
  ServerFilters,
  ServerInfo,
  ServerBlockRule,
  Settings,
  SmxAnalysis,
  SmxSource,
  ProxyMode,
  DownloadEgress,
  PhonemeId,
  SoundCacheAnalysis,
  SoundCacheDialogue,
  SoundCacheEntryExtra,
  SoundCacheProgress,
  SoundCacheResult,
  RequestMode,
  SprayResult,
  SprayPlan,
  SprayStageResult,
  ToggleReport,
  VpkEntryView,
  VpkSummary,
  VtfInfo,
  VtfFrameRgba,
  VtfPreview,
  VtfSource,
  VerifyReport,
  VerifyJobState,
  VerifySteps,
  OneVerifyState,
  WorkshopLookup,
  PageMotionEffect,
  PageMotionEase,
  PerfSnapshot,
  VanillaPage,
  CharacterCatalog,
  CharacterPage,
  CharacterRefContext,
  SteamPresence,
  SteamSubscriptions,
  AccelStatus,
  WeaponReport,
  ScriptPair,
  ScriptDiffTarget,
  ItemCatalog,
  ItemDetail,
} from "./types";

/**
 * 是否运行在 Tauri 容器里。直接 `npm run dev` 用浏览器打开时为 false，
 * 此时所有调用走 mock，方便只调界面（不需要 Rust 工具链）。
 */
export const IS_TAURI =
  typeof window !== "undefined" &&
  Object.prototype.hasOwnProperty.call(window, "__TAURI_INTERNALS__");

/** 调试模式是否开启：开了以后把每次命令调用都写进后台日志窗口 */
let tracing = false;

export function setDebugTrace(on: boolean) {
  tracing = on;
}

/** 这些参数会原样写进调试窗口日志，必须打码（Steam key / 代理密码） */
const SECRET_ARGS = new Set(["key", "steamApiKey", "password", "proxyPassword"]);

/** 参数太长会把日志窗口刷爆，截断到 60 字 */
function briefArgs(args: Record<string, unknown> | undefined): string {
  if (!args) return "";
  const parts: string[] = [];
  for (const [name, value] of Object.entries(args)) {
    let text = SECRET_ARGS.has(name)
      ? "***"
      : typeof value === "string"
        ? value
        : JSON.stringify(value) ?? "";
    if (text.length > 60) text = `${text.slice(0, 57)}…`;
    parts.push(`${ARG_ZH[name] ?? name}=${text}`);
  }
  return parts.join(" ");
}

/* ---------------- 返回值的摘要 ----------------
 * 只记「读取下载队列 5ms」等于没记：看不出队列里有几条、在跑哪条、还剩多少。
 * 这里给常用命令各写一句摘要，其余按结构给个粗粒度结论（数组 → 几条）。
 * 摘要只是为了看懂，取不到的字段一律跳过，绝不能因为结构变了就抛错。 */

const STATUS_ZH: Record<string, string> = {
  queued: "排队",
  resolving: "准备",
  downloading: "下载中",
  copying: "复制缓存",
  verifying: "校验",
  paused: "已暂停",
  error: "失败",
  canceled: "已取消",
  done: "已完成",
};

/** 状态在摘要里的固定顺序：进行中在前，已结束在后 */
const STATUS_ORDER = [
  "downloading",
  "copying",
  "verifying",
  "resolving",
  "queued",
  "paused",
  "error",
  "canceled",
  "done",
];

function fmtBytes(n: number): string {
  if (!Number.isFinite(n) || n <= 0) return "0 B";
  const units = ["B", "KB", "MB", "GB"];
  let v = n;
  let i = 0;
  while (v >= 1024 && i < units.length - 1) {
    v /= 1024;
    i += 1;
  }
  return `${v < 10 ? v.toFixed(1) : Math.round(v)} ${units[i]}`;
}

function shorten(text: string, max = 14): string {
  const s = text.trim();
  return s.length > max ? `${s.slice(0, max - 1)}…` : s;
}

/** 下载队列：条数、各状态分布、正在跑的那几条到什么进度、还剩多少没下 */
function briefQueue(tasks: DownloadTask[]): string {
  if (!tasks.length) return "队列为空";
  const counts = new Map<string, number>();
  for (const t of tasks) counts.set(t.status, (counts.get(t.status) ?? 0) + 1);

  const parts: string[] = [];
  const live = tasks
    .filter((t) => t.status === "downloading" || t.status === "copying")
    .slice(0, 2)
    .map((t) => {
      const speed = t.speed > 0 ? ` · ${fmtBytes(t.speed)}/s` : "";
      return `${shorten(t.title || t.workshopId)} ${Math.round(t.percent)}%${speed}`;
    });
  parts.push(`共 ${tasks.length} 条`);
  const dist = STATUS_ORDER.filter((s) => counts.get(s))
    .map((s) => `${STATUS_ZH[s]} ${counts.get(s)}`)
    .join(" / ");
  if (dist) parts.push(dist);
  parts.push(...live);

  const pendingBytes = tasks.reduce((sum, t) => {
    if (t.status === "done" || t.status === "error" || t.status === "canceled") return sum;
    return sum + Math.max(0, t.bytesTotal - t.bytesDone);
  }, 0);
  if (pendingBytes > 0) parts.push(`剩余 ${fmtBytes(pendingBytes)}`);
  return parts.join(" · ");
}

/** 逐个命令的返回值摘要；没列出的走下面的通用规则 */
type ResultBrief = (result: unknown) => string;

const RESULT_ZH: Record<string, ResultBrief> = {
  download_list: (r) => briefQueue(r as DownloadTask[]),
  library_list: (r) => {
    const p = r as LibraryPayload;
    const active = p.libraries.find((l) => l.id === p.activeId);
    return `${p.libraries.length} 个库${active ? ` · 当前 ${shorten(active.name, 12)}` : ""}`;
  },
  lists_load: (r) => `${(r as ModList[]).length} 份清单`,
  mods_scan: (r) => {
    const s = r as ScanResult;
    return (
      `${shorten(s.libraryName, 12)} · ${s.mods.length} 个 MOD（启用 ${s.enabledCount}）· ${fmtBytes(s.totalSize)}` +
      (s.warnings.length ? ` · ${s.warnings.length} 条提示` : "")
    );
  },
  mod_detail: (r) => {
    const d = r as ModDetail;
    const name = d.entry.customTitle || d.entry.workshopTitle || d.entry.title;
    return (
      `${shorten(name, 18)} · ${d.fileCount} 个文件` +
      (d.vpkVersion ? ` · vpk v${d.vpkVersion}` : "")
    );
  },
  net_check: (r) => {
    const rep = r as NetCheckReport;
    const parts = [`${rep.passed} 通`];
    if (rep.failed) parts.push(`${rep.failed} 不通`);
    if (rep.skipped) parts.push(`${rep.skipped} 跳过`);
    return `${parts.join(" / ")} · ${rep.elapsedMs}ms`;
  },
};

/**
 * 把返回值压成一句话。结构不符合预期（后端改了字段）就退回通用规则，
 * 摘要本身不该让一次命令调用失败。
 */
function briefResult(command: string, result: unknown): string {
  const custom = RESULT_ZH[command];
  if (custom) {
    try {
      return custom(result);
    } catch {
      /* 结构变了，走通用规则 */
    }
  }
  if (result === null || result === undefined) return "无返回";
  if (Array.isArray(result)) return `${result.length} 条`;
  if (typeof result === "boolean") return result ? "成功" : "未生效";
  if (typeof result === "string") return shorten(result, 50);
  if (typeof result === "number") return String(result);
  return "";
}

/**
 * 调试日志是给中文用户看的，命令名 / 参数名都是代码里的英文标识，
 * 这里统一翻成短中文；没收录的（以后新加的）原样显示，不会缺信息。
 */
const COMMAND_ZH: Record<string, string> = {
  addons_dir_open: "打开 addons 目录",
  cdn_optimize_set: "设置 CDN 节点优选",
  cdn_status: "读取 CDN 节点状态",
  cdn_measure_start: "测速优选 CDN 节点",
  cdn_measure_state: "读取测速进度",
  cdn_measure_cancel: "停止测速",
  cdn_custom_ip_set: "设置 CDN 节点",
  net_stats: "读取网络流量统计",
  net_check: "测试网络连通性（七条链路）",
  net_stats_reset: "清零网络流量统计",
  net_cost: "查询网络计费状态",
  metered_guard_set: "设置节流模式",
  game_addons_open: "打开游戏 addons 目录",
  bootstrap: "初始化应用",
  deeplink_open: "打开深链",
  deeplink_register: "注册深链协议",
  deeplink_take: "取待处理深链",
  debug_shortcut_set: "设置调试快捷键",
  download_cancel: "取消下载",
  download_cancel_all: "取消全部下载",
  download_clear: "清理下载记录",
  download_concurrency_set: "设置同时下载数",
  download_list: "读取下载队列",
  download_pause: "暂停下载",
  download_pause_all: "暂停全部下载",
  download_proxy_set: "设置下载代理",
  download_remove: "移除下载任务",
  download_resume: "继续下载",
  download_resume_all: "继续全部下载",
  download_retry: "重试下载",
  download_retry_all: "全部重试下载",
  download_threads_set: "设置下载线程数",
  download_strategy_set: "设置分片策略",
  download_verify_set: "设置下载校验",
  game_detect: "探测游戏目录",
  game_launch: "启动游戏",
  game_set_dir: "设置游戏目录",
  install_mode_set: "设置安装方式",
  install_probe: "检查推送方式",
  library_activate: "切换库",
  library_create: "新建库",
  library_list: "读取库列表",
  library_open: "打开库",
  library_remove: "移除库",
  import_probe: "解析拖入的文件",
  import_discard: "清理压缩包临时文件",
  import_vpks: "导入 VPK",
  library_rename: "重命名库",
  launch_options_set: "保存启动参数",
  list_add_mods: "清单添加 MOD",
  list_apply_push: "应用清单",
  list_create: "新建清单",
  list_delete: "删除清单",
  list_import: "导入清单",
  list_prune: "清理清单失效项",
  list_remove_mod: "清单移除 MOD",
  list_rename: "重命名清单",
  lists_load: "读取清单",
  mod_analyze: "分析 MOD",
  mod_delete: "删除 MOD",
  mod_delete_many: "批量删除 MOD",
  mod_set_enabled_many: "启用 / 禁用 MOD",
  mod_detail: "读取 MOD 详情",
  mod_cover_fetch: "补下工坊封面",
  mod_image: "读取 MOD 封面",
  mod_install_to_game: "安装到游戏",
  mod_meta_read: "读取 MOD 元数据",
  mod_reveal: "在文件夹中显示",
  mod_verify: "校验 MOD",
  mod_workshop_refresh: "补全工坊字段",
  mod_weapons: "解析武器改动",
  weapon_sound: "读取试听音频",
  mods_backfill_titles: "补齐工坊标题",
  mods_backfill_stop: "中止补齐工坊标题",
  mods_cn_titles_fill: "补齐中文标题",
  mods_reorder: "调整加载顺序",
  mods_scan: "扫描 MOD 库",
  notifications_set: "设置桌面提醒",
  keep_old_version_on_update_set: "设置下载保留旧版",
  update_check: "检查更新",
  update_download: "下载更新",
  update_install: "安装更新",
  update_settings_set: "设置更新偏好",
  update_probe_lines: "探测更新线路",
  path_open: "打开本地路径",
  proxy_detect: "探测系统代理",
  proxy_set: "设置代理",
  proxy_mode_set: "设置全局代理",
  steam_accel_set: "设置 Steam 浏览加速",
  ip_optimize_set: "设置 IP 优选",
  proxy_auth_set: "设置代理账号",
  request_mode_set: "设置访问模式",
  steam_key_set: "保存 Steam Key",
  steam_key_verify: "验证 Steam Key",
  workshop_relay_set: "设置工坊中转",
  server_connect: "连接服务器",
  server_detail: "查询服务器详情",
  server_favorite_toggle: "收藏服务器",
  server_blocks_set: "保存屏蔽规则",
  server_blacklist_set: "保存黑名单",
  servers_browse: "浏览服务器列表",
  servers_query: "查询服务器",
  settings_get: "读取设置",
  close_behavior_set: "设置关闭按钮行为",
  app_quit: "退出程序",
  image_meta: "读取图片大小",
  image_save: "保存图片",
  image_fetch: "抓取外链图片",
  spray_build: "生成喷漆",
  spray_plan: "预估喷漆",
  url_open: "打开网页链接",
  vpk_entry_read: "读取 VPK 条目",
  vpk_summary: "读取 VPK 结构",
  vtf_inspect: "解析 VTF",
  vtf_preview: "预览 VTF",
  workshop_resolve: "解析工坊链接",
  workshop_page_desc: "读取工坊简介",
  authors_list: "读取作者缓存",
  authors_clear: "清空作者缓存",
  authors_fill: "补齐作者名",
  mods_meta_normalize: "重刷 MOD 元数据",
  perf_snapshot: "读取性能占用",
};

const ARG_ZH: Record<string, string> = {
  libraryId: "库",
  workshopId: "工坊ID",
  fileName: "文件",
  file: "文件",
  name: "名称",
  id: "ID",
  ids: "ID",
  addr: "地址",
  addrs: "地址",
  enabled: "启用",
  proxy: "代理",
  input: "输入",
  key: "键",
  requestMode: "访问模式",
  firstRunDone: "已完成首启引导",
  level: "级别",
  limit: "条数",
  threads: "线程数",
  format: "格式",
  mode: "模式",
  count: "数量",
  content: "内容",
  outDir: "输出目录",
  width: "宽",
  height: "高",
  alpha: "透明通道",
  mipmaps: "mipmap",
  playOnce: "仅播放一次",
  writeVmt: "写 VMT",
  options: "参数",
};

/**
 * 少数命令是「每秒轮询」触发的（下载队列），逐条写会把日志刷成瀑布，
 * 真正有用的行反被挤掉。这里按「内容形状 + 最短间隔」过滤：
 * 形状变了（任务增减、状态切换、换了个任务在跑）立刻写，
 * 形状没变就最多每 6 秒留一条心跳，顺带刷新百分比和速度。
 */
const POLL_MS: Record<string, number> = { download_list: 6000, perf_snapshot: 60_000 };
const pollState = new Map<string, { shape: string; at: number }>();

function passesPollFilter(command: string, message: string): boolean {
  const gap = POLL_MS[command];
  if (!gap) return true;
  // 数字和体积单位一起抹平：耗时、百分比、速度（1024 KB/s ↔ 1.1 MB/s）、剩余体积
  // 每秒都在变，但那是同一个状态，不该算「有新信息」
  const shape = message
    .replace(/[\d.]+\s*[KMG]?B(\/s)?/gi, "#")
    .replace(/\d+(\.\d+)?/g, "#");
  const prev = pollState.get(command);
  const now = Date.now();
  if (prev && prev.shape === shape && now - prev.at < gap) return false;
  pollState.set(command, { shape, at: now });
  return true;
}

/**
 * 不记成功的命令。
 *
 * `mod_image` 是一屏几十次、滚一下几百次的取图命令，成功那次除了耗时没有别的
 * 信息量（返回值是整张 base64，还得再截断），记下来只会把日志刷成封面瀑布。
 * `net_stats` 是设置页每 2 秒一次的轮询，读的是同一份内存账本，成功行里除了
 * 耗时也没有新信息，留在日志里只会把限流、下载、校验这些真正要看的东西挤出去。
 * 失败仍然照记；「清零」是另一条命令，照常留痕。
 */
const SILENT_COMMANDS = new Set(["mod_image", "net_stats"]);

/** 命令调用追踪：只上报，不等待、不影响主流程 */
function trace(level: "cmd" | "error", command: string, ms: number, detail = "") {
  if (!tracing || command.startsWith("debug_")) return;
  if (level === "cmd" && SILENT_COMMANDS.has(command)) return;
  const suffix = detail ? ` · ${detail}` : "";
  const label = COMMAND_ZH[command] ?? command;
  const message = `${label} ${Math.round(ms)}ms${suffix}`;
  if (!passesPollFilter(command, message)) return;
  void invoke("debug_log", { level, message }).catch(() => {
    /* 日志窗口没开就算了 */
  });
}

/**
 * 把一条前端错误记进后端调试日志（调试模式关着时后端会直接忽略）。
 *
 * 用来接住那些「用户看不到反馈」的失败：全局 unhandledrejection、后台任务抛错之类。
 * 不往界面上弹东西——调用方自己知道该不该提示。
 */
export function reportError(message: string) {
  void invoke("debug_log", { level: "error", message }).catch(() => {
    /* 日志窗口没开就算了 */
  });
}

/** 成功时的附加信息：先是入参，再是返回值摘要，两段都可能为空 */
function traceDetail(args: Record<string, unknown> | undefined, command: string, result: unknown) {
  return [briefArgs(args), briefResult(command, result)].filter(Boolean).join(" · ");
}

function call<T>(
  command: string,
  args: Record<string, unknown> | undefined,
  fallback: () => Promise<T>,
  timeoutMs?: number,
): Promise<T> {
  if (!IS_TAURI) return fallback();
  const started = performance.now();
  const task = invoke<T>(command, args).then(
    (result) => {
      trace("cmd", command, performance.now() - started, traceDetail(args, command, result));
      return result;
    },
    (err) => {
      trace(
        "error",
        command,
        performance.now() - started,
        `${briefArgs(args)} → ${toMessage(err)}`,
      );
      throw err;
    },
  );
  // 个别同步命令会跑在 Win32 的模态拖动循环里；主线程被占住时 invoke 永远不返回，
  // 界面按钮就会一直转圈。只给明确传了超时的命令加看门狗，避免无限 loading。
  if (timeoutMs == null) return task;
  let timer: number | undefined;
  const timeout = new Promise<never>((_, reject) => {
    timer = window.setTimeout(() => {
      reject(new Error(`请求超时（${Math.round(timeoutMs / 1000)} 秒无响应），请重试；持续如此请重启应用`));
    }, timeoutMs);
  });
  return Promise.race([task, timeout]).finally(() => {
    if (timer != null) window.clearTimeout(timer);
  });
}

/** 统一把后端错误转成可展示的字符串 */
export function toMessage(err: unknown): string {
  if (typeof err === "string") return err;
  if (err instanceof Error) return err.message;
  if (err && typeof err === "object" && "message" in err) {
    return String((err as { message: unknown }).message);
  }
  return "未知错误";
}

/** 系统目录选择（浏览器预览模式下返回 null，由界面手输兜底） */
export async function pickDirectory(title = "选择目录"): Promise<string | null> {
  if (!IS_TAURI) return null;
  const picked = await dialogOpen({ directory: true, multiple: false, title });
  if (typeof picked === "string") return picked;
  if (Array.isArray(picked) && typeof picked[0] === "string") return picked[0];
  return null;
}

/** 选择文件（用于 VPK 工具箱） */
export async function pickFile(
  title = "选择文件",
  filters?: { name: string; extensions: string[] }[],
): Promise<string | null> {
  if (!IS_TAURI) return null;
  const picked = await dialogOpen({ multiple: false, title, filters });
  if (typeof picked === "string") return picked;
  if (Array.isArray(picked) && typeof picked[0] === "string") return picked[0];
  return null;
}

/**
 * 读系统剪贴板里的纯文本（输入框右键菜单「粘贴」用）。
 *
 * 桌面端走 Rust 的 `clipboard_read_text`：WebView2 里 `navigator.clipboard.readText()`
 * 要过权限询问，Tauri 没接这个询问，Promise 永远不 settle；`execCommand("paste")`
 * 也被 WebView2 禁掉（直接返回 false）。只有浏览器预览模式才回退到 navigator，
 * 600ms 没响应就当没有文本。
 */
export async function readClipboardText(): Promise<string> {
  if (!IS_TAURI) {
    if (!navigator.clipboard?.readText) return "";
    const timeout = new Promise<"timeout">((resolve) => setTimeout(() => resolve("timeout"), 600));
    const first = await Promise.race([
      navigator.clipboard.readText().catch(() => ""),
      timeout,
    ]);
    return first === "timeout" ? "" : first;
  }
  try {
    return await invoke<string>("clipboard_read_text");
  } catch (err) {
    reportError(`读取剪贴板失败：${toMessage(err)}`);
    return "";
  }
}

/** 订阅下载队列变化；返回取消订阅函数 */
export async function onDownloadUpdate(
  handler: (task: DownloadTask) => void,
): Promise<() => void> {
  if (!IS_TAURI) return () => {};
  const { listen } = await import("@tauri-apps/api/event");
  const unlisten = await listen<DownloadTask>("downloads://update", (event) => {
    handler(event.payload);
  });
  return unlisten;
}

/**
 * 订阅「拖进来就核对」的进度：每核完一个 vpk 推一条，界面按路径归并。
 * 返回取消订阅函数。
 */
export async function onImportVerify(
  handler: (update: ImportVerifyUpdate) => void,
): Promise<() => void> {
  if (!IS_TAURI) return () => {};
  const { listen } = await import("@tauri-apps/api/event");
  const unlisten = await listen<ImportVerifyUpdate>("import://verify", (event) => {
    handler(event.payload);
  });
  return unlisten;
}

/**
 * 订阅「重建 sound.cache」的进度：每处理一个文件推一次（后端按约 40ms 节流），
 * `current` 是当前处理的缓存键（如 `sound\player\...\x.wav`）。
 * 返回取消订阅函数。
 */
export async function onSoundCacheProgress(
  handler: (progress: SoundCacheProgress) => void,
): Promise<() => void> {
  if (!IS_TAURI) return () => {};
  const { listen } = await import("@tauri-apps/api/event");
  const unlisten = await listen<SoundCacheProgress>("sound_cache://progress", (event) => {
    handler(event.payload);
  });
  return unlisten;
}

/**
 * 订阅「真正入库」的进度：复制 / 移动时按字节推，界面拿来画进度条。
 * 返回取消订阅函数。
 */
export async function onImportProgress(
  handler: (progress: ImportProgress) => void,
): Promise<() => void> {
  if (!IS_TAURI) return () => {};
  const { listen } = await import("@tauri-apps/api/event");
  const unlisten = await listen<ImportProgress>("import://progress", (event) => {
    handler(event.payload);
  });
  return unlisten;
}

/**
 * 订阅「按最新标准重刷 meta」的进度（取工坊数据 / 逐文件写盘两段）。
 * 返回取消订阅函数。
 */
export async function onMetaNormalize(
  handler: (progress: MetaNormalizeProgress) => void,
): Promise<() => void> {
  const { listen } = await import("@tauri-apps/api/event");
  const unlisten = await listen<MetaNormalizeProgress>("meta://normalize", (event) => {
    handler(event.payload);
  });
  return unlisten;
}

/**
 * 订阅整库迁移的进度（复制 / 校验 / 完成）。返回取消订阅函数。
 */
export async function onLibraryMigrate(
  handler: (progress: MigrateProgress) => void,
): Promise<() => void> {
  if (!IS_TAURI) return () => {};
  const { listen } = await import("@tauri-apps/api/event");
  const unlisten = await listen<MigrateProgress>("library://migrate", (event) => {
    handler(event.payload);
  });
  return unlisten;
}

/**
 * 订阅全库校验的进度。载荷是整份状态快照（前端直接替换，不做增量合并）。
 * 返回取消订阅函数。
 */
export async function onVerifyUpdate(
  handler: (job: VerifyJobState) => void,
): Promise<() => void> {
  if (!IS_TAURI) return () => {};
  const { listen } = await import("@tauri-apps/api/event");
  const unlisten = await listen<VerifyJobState>("verify://update", (event) => {
    handler(event.payload);
  });
  return unlisten;
}

/**
 * 订阅「单条校验」的分阶段进度。载荷是这一条当前状态的快照，
 * 前端按 `file` 归并。返回取消订阅函数。
 */
export async function onOneVerifyUpdate(
  handler: (state: OneVerifyState) => void,
): Promise<() => void> {
  if (!IS_TAURI) return () => {};
  const { listen } = await import("@tauri-apps/api/event");
  const unlisten = await listen<OneVerifyState>("verify-one://update", (event) => {
    handler(event.payload);
  });
  return unlisten;
}

/**
 * 订阅冲突检测的进度。载荷是整份状态快照（前端直接替换，不做增量合并）。
 * 返回取消订阅函数。
 */
export async function onConflictUpdate(
  handler: (job: ConflictJobState) => void,
): Promise<() => void> {
  if (!IS_TAURI) return () => {};
  const { listen } = await import("@tauri-apps/api/event");
  const unlisten = await listen<ConflictJobState>("conflict://update", (event) => {
    handler(event.payload);
  });
  return unlisten;
}

/**
 * 订阅 CDN 节点测速的进度（整份快照，前端直接替换）。
 * 返回取消订阅函数；浏览器预览模式没有事件，直接空实现。
 */
export async function onCdnUpdate(
  handler: (job: CdnJobState) => void,
): Promise<() => void> {
  if (!IS_TAURI) return () => {};
  const { listen } = await import("@tauri-apps/api/event");
  const unlisten = await listen<CdnJobState>("cdn://update", (event) => {
    handler(event.payload);
  });
  return unlisten;
}

/**
 * 订阅浏览器深链（`saferoom://item/<物品ID>` / `saferoom://list/<合集ID>`）。
 * 只负责「重新运行中的实例收到链接」这一半；冷启动那一半用 `deeplinkTake()` 取。
 */
export async function onDeeplink(
  handler: (notice: DeeplinkNotice) => void,
): Promise<() => void> {
  if (!IS_TAURI) return () => {};
  const { listen } = await import("@tauri-apps/api/event");
  const unlisten = await listen<DeeplinkNotice>("deeplink://workshop", (event) => {
    handler(event.payload);
  });
  return unlisten;
}

/**
 * 订阅托盘菜单的「打开 MOD 库」。
 *
 * 后端点完菜单项会先把主窗口叫回来，再发这个事件；主界面收到就切页。
 * 载荷是页面 key（目前只有 `library`），留成字符串是为了以后加别的跳转不用改签名。
 */
export async function onTrayNav(
  handler: (view: string) => void,
): Promise<() => void> {
  if (!IS_TAURI) return () => {};
  const { listen } = await import("@tauri-apps/api/event");
  const unlisten = await listen<string>("tray://nav", (event) => {
    handler(event.payload);
  });
  return unlisten;
}

/**
 * 后端想退出、但队列里还有下载在跑：先让界面问一句。
 *
 * 载荷是还没收尾的任务数（暂停的不算）。用户确认后调 `api.quitApp()`；
 * 取消就什么都不做——后端那边已经 `prevent_close` 过，窗口还在。
 */
export async function onQuitConfirm(
  handler: (running: number) => void,
): Promise<() => void> {
  if (!IS_TAURI) return () => {};
  const { listen } = await import("@tauri-apps/api/event");
  const unlisten = await listen<number>("app://quit-confirm", (event) => {
    handler(event.payload);
  });
  return unlisten;
}

export const api = {
  bootstrap: () => call<Bootstrap>("bootstrap", undefined, mockApi.bootstrap),

  /** 首页 Steam 卡片：本机登录状态 + 正在玩 L4D2 的好友 */
  steamPresence: () =>
    call<SteamPresence>(
      "steam_presence",
      undefined,
      () => mockApi.steamPresence(),
      25_000,
    ),

  /** 当前账号在 L4D2 下订阅的工坊 MOD 列表（仅自带 Key 模式可用） */
  steamSubscriptions: () =>
    call<SteamSubscriptions>("steam_subscriptions", undefined, () =>
      mockApi.steamSubscriptions(),
    ),

  /** 订阅 / 取消订阅一个工坊物品；`subscribe=false` 为取消订阅 */
  steamSubscriptionSet: (id: string, subscribe: boolean) =>
    call<void>("steam_subscription_set", { id, subscribe }, () =>
      mockApi.steamSubscriptionSet(id, subscribe),
    ),

  /** 读取 Steam 浏览加速状态（不触发提权与系统改动） */
  accelStatus: () =>
    call<AccelStatus>("accel_status", undefined, () => mockApi.accelStatus()),

  /** 开启 Steam 浏览加速：启动本机加速代理并自动拉取优选 IP */
  accelStart: () =>
    call<AccelStatus>("accel_start", undefined, () => mockApi.accelStart()),

  /** 关闭 Steam 浏览加速：停掉本机加速代理 */
  accelStop: () =>
    call<AccelStatus>("accel_stop", undefined, () => mockApi.accelStop()),

  settings: () =>
    call<Settings>("settings_get", undefined, async () => (await mockApi.bootstrap()).settings),

  /** 界面偏好：标签语言 / 标签来源 / 正文语言 / 服务器区域 / 服务器筛选 / 分页大小 / 启动页 / 实验性功能 */
  setUiPrefs: (payload: {
    tagLang?: "zh" | "en";
    tagSource?: "workshop" | "content";
    modTextLang?: "zh" | "original";
    serverRegion?: string;
    serverFilters?: ServerFilters;
    serverPageSize?: number;
    startView?: string;
    bulkConfirmThreshold?: number;
    experimentalFeatures?: boolean;
  }) =>
    call<Settings>(
      "settings_set_ui",
      {
        tagLang: payload.tagLang ?? null,
        tagSource: payload.tagSource ?? null,
        modTextLang: payload.modTextLang ?? null,
        serverRegion: payload.serverRegion ?? null,
        serverFilters: payload.serverFilters ?? null,
        serverPageSize: payload.serverPageSize ?? null,
        startView: payload.startView ?? null,
        bulkConfirmThreshold: payload.bulkConfirmThreshold ?? null,
        experimentalFeatures: payload.experimentalFeatures ?? null,
      },
      () => mockApi.setUiPrefs(payload),
    ),

  /** 保存游戏启动参数（Steam「启动选项」那一串），空串表示清空 */
  setLaunchOptions: (options: string) =>
    call<Settings>("launch_options_set", { options }, () =>
      mockApi.setLaunchOptions(options),
    ),

  /**
   * 点主窗口关闭按钮时的行为。
   *
   * 只落配置，判定在 Rust 侧（`tray::on_main_close`）——点 X 和托盘菜单的「退出」
   * 共用同一段逻辑，不会出现两边行为不一致。
   */
  setCloseBehavior: (behavior: CloseBehavior) =>
    call<Settings>("close_behavior_set", { behavior }, () =>
      mockApi.setCloseBehavior(behavior),
    ),

  /** 确认退出：前端已经在「有下载没跑完」的弹框里问过一次，这里不再二次确认 */
  quitApp: () => call<void>("app_quit", undefined, () => Promise.resolve()),

  /**
   * 封面填充方式（工坊 / 卡片 / 表格 / 详情抽屉）。
   *
   * 分项保存：改一处不会动其它三处。`auto` 表示回到该位置的默认观感，
   * 前端据此决定要不要写 CSS 变量（写了才覆盖组件里的规则）。
   */
  setCoverFit: (slot: CoverFitSlot, mode: CoverFitMode) =>
    call<Settings>("cover_fit_set", { slot, mode }, () => mockApi.setCoverFit(slot, mode)),

  /* ---- 库 ---- */
  libraries: () => call<LibraryPayload>("library_list", undefined, mockApi.libraries),

  createLibrary: (name: string, path: string) =>
    call<LibraryPayload>("library_create", { name, path }, () =>
      mockApi.createLibrary(name, path),
    ),

  removeLibrary: (id: string) =>
    call<LibraryPayload>("library_remove", { id }, () => mockApi.removeLibrary(id)),

  renameLibrary: (id: string, name: string) =>
    call<LibraryPayload>("library_rename", { id, name }, () =>
      mockApi.renameLibrary(id, name),
    ),

  activateLibrary: (id: string) =>
    call<LibraryPayload>("library_activate", { id }, () => mockApi.activateLibrary(id)),

  openLibrary: (id?: string) =>
    call<void>("library_open", { id: id ?? null }, () => mockApi.openLibrary()),

  /** 迁移前预检：文件数 / 体积 / 是否同卷 / 有多少软链接会失效。只读 */
  migrateProbe: (id: string, target: string) =>
    call<MigratePlan>(
      "library_migrate_probe",
      { id, target },
      () => mockApi.migrateProbe(id, target),
    ),

  /**
   * 整库迁移到 `target`。
   *
   * 进度通过 `library://migrate` 事件流式回报，所以调用方要先把进度界面画出来；
   * 这是长命令（几十 GB 的库要复制几分钟），不能用普通同步调用。
   */
  migrateLibrary: (id: string, target: string) =>
    call<MigrateOutcome>(
      "library_migrate",
      { id, target },
      () => mockApi.migrateLibrary(id, target),
    ),

  /* ---- mod ---- */
  scan: (libraryId?: string) =>
    call<ScanResult>("mods_scan", { libraryId: libraryId ?? null }, () =>
      mockApi.scan(libraryId),
    ),

  /**
   * 只重读这几个文件所在的版本组（校验 / 更新后用）。
   *
   * 不去整库扫：校验只动一两个包，整库那趟是几千次 `read_dir` 加一遍扫描缓存。
   * 返回的条目由调用方按 `fileName` 就地替换，同组的旧行（改名成 `_vN` 的）一起换掉。
   */
  refreshMods: (files: string[], libraryId?: string | null) =>
    call<ModEntry[]>("mods_refresh", { files, libraryId: libraryId ?? null }, () =>
      mockApi.refreshMods(files),
    ),

  /**
   * 启用 / 禁用一批 MOD —— 自建库是真的装进游戏 / 从游戏里撤掉。
   *
   * 进度走 `mods://toggle` 事件（复制模式下这是几百 MB 的搬运）。
   */
  setEnabledMany: (libraryId: string, files: string[], enabled: boolean, mode?: InstallMode) =>
    call<ToggleReport>(
      "mod_set_enabled_many",
      { libraryId, files, enabled, mode: mode ?? null },
      () => mockApi.setEnabledMany(files, enabled, mode),
    ),

  /**
   * 多版本里选中哪一份（记在库内 `.saferoom/versions.json`）。
   *
   * 选中 = 启用时推给游戏的那一份。这个调用只记选择、不动文件：这一份 MOD 正启着
   * 的时候，前端还要接着发一次 `setEnabledMany`，后端会把同组的其余版本一起撤掉。
   * 返回落盘的文件名（小写、只留文件名）。
   */
  versionPick: (libraryId: string, fileName: string) =>
    call<string>("mods_version_pick", { libraryId, fileName }, () =>
      mockApi.versionPick(fileName),
    ),

  image: (libraryId: string, fileName: string) =>
    call<string | null>("mod_image", { libraryId, fileName }, () => mockApi.image()),

  /**
   * 列表封面：后端给的是缩略图文件路径，这里转成 asset 协议的 URL。
   *
   * 不走 base64：一张封面 base64 之后是原图的 1.33 倍，几百张全躺在 JS 堆里；
   * 而且 `<img>` 拿到的是 1024×1024 的原图，解码就是 4 MB 位图。缩略图是
   * 480×270（见 `thumbs.rs`），解码成本只有原来的 1/16。
   *
   * 压不出来（格式怪、写盘失败）时退回原图 data URI，宁可多占点也不让卡片空着。
   *
   * `full`：设置里选「完整显示」时为真，后端出的是保比例不裁的那份。默认那份
   * 在写盘时已经中心裁成 16:9 了，`object-fit: contain` 摆它只是把裁好的图居中
   * 显示，被砍掉的边早就没了。
   */
  thumb: async (libraryId: string, fileName: string, full = false) => {
    if (!IS_TAURI) return mockApi.image();
    const path = await call<string | null>(
      "mod_thumb",
      { libraryId, fileName, full },
      async () => null,
    );
    if (path) return convertFileSrc(path);
    return call<string | null>("mod_image", { libraryId, fileName }, async () => null);
  },

  /**
   * 缺封面时按工坊预览图补下一张（详情面板专用）。
   *
   * 和 `image` 分开是有意的：这条会联网 + 写盘，只该在「用户正看着这一个 MOD」
   * 的时候跑；列表滚屏几百张走它会被 Steam 限流。
   */
  coverFetch: (libraryId: string, fileName: string) =>
    call<string | null>("mod_cover_fetch", { libraryId, fileName }, () => mockApi.image()),

  detail: (libraryId: string, fileName: string) =>
    call<ModDetail>("mod_detail", { libraryId, fileName }, () =>
      mockApi.detail(libraryId, fileName),
    ),

  analyze: (libraryId: string, fileName: string) =>
    call<ModAnalysis>("mod_analyze", { libraryId, fileName }, () =>
      mockApi.analyze(libraryId, fileName),
    ),

  /**
   * 质检一个 MOD：重读 vpk 目录树，按边界案例的规则判它装进 addons 有没有用。
   *
   * 结论会写进 MOD 自己的 `meta.json`，列表上的「无效」红标和筛选都读那份。
   */
  qc: (libraryId: string, fileName: string) =>
    call<QcReport>("mod_qc", { libraryId, fileName }, () =>
      mockApi.qc(libraryId, fileName),
    ),

  /**
   * 批量质检：传 `files` 只跑列表里勾中的，不传跑整库。
   *
   * 进度走 `mods://qc-progress`（和检查更新共用一条细条）。
   */
  qcMany: (libraryId?: string | null, files?: string[] | null) =>
    call<QcItem[]>(
      "mods_qc",
      { libraryId: libraryId ?? null, files: files ?? null },
      () => mockApi.qcMany(libraryId, files),
    ),

  /**
   * 质检「武器」页签：解析这个 MOD 改了哪些武器 / 字段 / 声音。
   *
   * 不是武器 MOD 时返回 `isWeapon: false`（前端据此决定要不要显示页签）。
   */
  weapons: (libraryId: string | null | undefined, fileName: string) =>
    call<WeaponReport>("mod_weapons", { libraryId: libraryId ?? null, fileName }, () =>
      mockApi.weapons(libraryId, fileName),
    ),

  /**
   * 读取一个音效文件用于试听，返回 `data:audio/...;base64,...`。
   * MOD 里替换了同名文件就用 MOD 的，否则从官方 pak / 散装目录取原版。
   */
  weaponSound: (libraryId: string | null | undefined, fileName: string, path: string) =>
    call<string>("weapon_sound", { libraryId: libraryId ?? null, fileName, path }, () =>
      mockApi.weaponSound(libraryId, fileName, path),
    ),

  /** 脚本比对窗口：读原版脚本与 MOD 包里脚本的原文 */
  weaponScriptPair: (libraryId: string | null | undefined, fileName: string, script: string) =>
    call<ScriptPair>(
      "weapon_script_pair",
      { libraryId: libraryId ?? null, fileName, script },
      () => mockApi.weaponScriptPair(libraryId, fileName, script),
    ),

  /** 打开（或复用）脚本比对窗口 */
  openScriptDiff: (
    libraryId: string | null | undefined,
    fileName: string,
    script: string,
    name: string,
  ) =>
    call<boolean>(
      "open_script_diff",
      { libraryId: libraryId ?? null, fileName, script, name },
      () => mockApi.openScriptDiff(libraryId, fileName, script, name),
    ),

  /** 脚本比对窗口挂载时读取当前比对目标 */
  scriptDiffCurrent: () =>
    call<ScriptDiffTarget | null>(
      "script_diff_current",
      undefined,
      () => mockApi.scriptDiffCurrent(),
    ),

  renameMod: (libraryId: string, fileName: string, title: string | null) =>
    call<string | null>(
      "mod_rename",
      { libraryId, fileName, title },
      () => mockApi.renameMod(fileName, title),
    ),

  reorderMods: (libraryId: string, order: string[]) =>
    call<string[]>("mods_reorder", { libraryId, order }, () => mockApi.reorderMods(order)),

  installToGame: (libraryId: string, fileName: string) =>
    call<InstallResult>("mod_install_to_game", { libraryId, fileName }, () =>
      mockApi.installToGame(libraryId, fileName),
    ),

  /** 设置安装到游戏的方式：copy / hardlink / symlink */
  setInstallMode: (mode: InstallMode) =>
    call<InstallMode>("install_mode_set", { mode }, () => mockApi.setInstallMode(mode)),

  /** 推送前预检：探测当前库到游戏 addons 之间各安装方式能不能用 */
  installProbe: (libraryId: string | null | undefined) =>
    call<InstallProbe>("install_probe", { libraryId: libraryId ?? null }, async () => ({
      configured: "hardlink",
      hardlinkOk: false,
      symlinkOk: false,
      symlinkNeedsElevation: true,
      copyOk: true,
      reasons: {
        hardlink: "跨卷或权限不足（mock）",
        symlink: "需要管理员或开发者模式（mock）",
      },
      recommended: "copy",
    })),

  reveal: (libraryId: string, fileName: string) =>
    call<void>("mod_reveal", { libraryId, fileName }, () => mockApi.reveal()),

  deleteMod: (libraryId: string | null | undefined, fileName: string) =>
    call<ModEntry[]>("mod_delete", { libraryId: libraryId ?? null, fileName }, () =>
      mockApi.scan(libraryId).then((r) => r.mods),
    ),

  /** 批量删除：`permanent` 为真是彻底删除（不进回收站），否则丢进回收站 */
  deleteMods: (
    libraryId: string | null | undefined,
    files: string[],
    permanent: boolean,
  ) =>
    call<DeleteManyResult>(
      "mod_delete_many",
      { libraryId: libraryId ?? null, files, permanent },
      async () => {
        const r = await mockApi.scan(libraryId);
        return {
          mods: r.mods.filter((m) => !files.includes(m.fileName)),
          deleted: files.length,
          failed: [],
          permanent,
        };
      },
    ),

  openAddonsDir: (libraryId?: string) =>
    call<void>("addons_dir_open", { libraryId: libraryId ?? null }, () => mockApi.openAddons()),

  /** 打开游戏自带的 addons（跟当前是哪个库无关，走游戏安装目录） */
  openGameAddonsDir: () =>
    call<void>("game_addons_open", undefined, () => mockApi.openGameAddons()),

  openPath: (path: string) => call<void>("path_open", { path }, () => mockApi.openPath()),

  /** 工具箱「物品档案」：官方全部物品脚本目录（枪械 / 近战 / 医疗 / 投掷物 / 搬运物等） */
  itemCatalog: () =>
    call<ItemCatalog>("item_catalog", undefined, () => mockApi.itemCatalog()),

  /** 工具箱「物品档案」：单个物品的脚本字段、关联声音与试听排程 */
  itemDetail: (key: string) =>
    call<ItemDetail>("item_detail", { key }, () => mockApi.itemDetail(key)),

  /** 工具箱「物品档案」：试听原版音效，返回 data URL */
  itemSound: (path: string) =>
    call<string>("item_sound", { path }, () => mockApi.itemSound(path)),

  /** 工具箱「人物资源」：按人物归档的官方资源目录（模型 / 贴图 / 脚本 / 语音数量） */
  characterCatalog: () =>
    call<CharacterCatalog>("character_catalog", undefined, () => mockApi.characterCatalog()),

  /** 某个人物名下的资源列表（分类 / 关键字 / 分页在后端做） */
  characterResources: (args: {
    id: string;
    category?: string;
    query?: string;
    ext?: string;
    refScript?: string;
    page?: number;
    pageSize?: number;
  }) =>
    call<CharacterPage>(
      "character_resources",
      {
        id: args.id,
        category: args.category ?? null,
        query: args.query ?? null,
        ext: args.ext ?? null,
        refScript: args.refScript ?? null,
        page: args.page ?? null,
        pageSize: args.pageSize ?? null,
      },
      () => mockApi.characterResources(args),
    ),

  /** 取某条语音在引用脚本里的原文片段（含上方 // 注释） */
  characterRefContext: (resource: string, script: string) =>
    call<CharacterRefContext | null>(
      "character_ref_context",
      { resource, script },
      () => mockApi.characterRefContext(resource, script),
    ),

  /** 读游戏目录里的散装文件（人物资源预览用），返回结构和 VPK 条目一致 */
  gameFileRead: (path: string, entry: string) =>
    call<VpkEntryView>("game_file_read", { path, entry }, () => mockApi.gameFileRead(path, entry)),

  /**
   * 工具箱「游戏路径」：官方 VPK / 散装路径索引，带全部来源与生效标记。
   *
   * 索引在应用启动时按游戏目录建好并缓存，这里只读；过滤 / 排序 / 分页都在
   * 后端做（路径总数八万条，不可能整包发给前端）。
   */
  vanillaPaths: (args: {
    query?: string;
    coverage?: "all" | "multi" | "single";
    source?: "all" | "vpk" | "loose";
    sort?: "path" | "sources";
    page?: number;
    pageSize?: number;
  }) =>
    call<VanillaPage>(
      "vanilla_paths",
      {
        query: args.query ?? null,
        coverage: args.coverage ?? null,
        source: args.source ?? null,
        sort: args.sort ?? null,
        page: args.page ?? null,
        pageSize: args.pageSize ?? null,
      },
      () => mockApi.vanillaPaths(args),
    ),

  /** 工具箱「音效缓存」：扫描指定目录里的 wav / mp3，重建 sound.cache */
  soundCacheRebuild: (dir: string) =>
    call<SoundCacheResult>(
      "sound_cache_rebuild",
      { dir },
      () => mockApi.soundCacheRebuild(dir),
    ),

  /** 工具箱「音效缓存」：解码并分析目录里的 sound.cache */
  soundCacheAnalyze: (dir: string) =>
    call<SoundCacheAnalysis>(
      "sound_cache_analyze",
      { dir },
      () => mockApi.soundCacheAnalyze(dir),
    ),

  /** 工具箱「音效缓存」：直接解码 VPK 里的 sound.cache（VPK 工具预览跳转用） */
  soundCacheAnalyzeVpk: (vpk: string, entry: string) =>
    call<SoundCacheAnalysis>(
      "sound_cache_analyze_vpk",
      { vpk, entry },
      () => mockApi.soundCacheAnalyzeVpk(vpk, entry),
    ),

  /** 工具箱「音效缓存」：解码 sound.cache 指定序号条目的口型附加数据 */
  soundCacheEntryExtra: (dir: string, index: number) =>
    call<SoundCacheEntryExtra>(
      "sound_cache_entry_extra",
      { dir, index },
      () => mockApi.soundCacheEntryExtra(dir, index),
    ),

  /** 工具箱「音效缓存」：解码 VPK 里 sound.cache 指定序号条目的口型附加数据 */
  soundCacheEntryExtraVpk: (vpk: string, entry: string, index: number) =>
    call<SoundCacheEntryExtra>(
      "sound_cache_entry_extra_vpk",
      { vpk, entry, index },
      () => mockApi.soundCacheEntryExtraVpk(vpk, entry, index),
    ),

  /** 工具箱「音效缓存」：读取指定条目的台词（WAV VDAT / 语音脚本注释） */
  soundCacheDialogue: (dir: string, index: number) =>
    call<SoundCacheDialogue>(
      "sound_cache_dialogue",
      { dir, index },
      () => mockApi.soundCacheDialogue(dir, index),
    ),

  /** 工具箱「音效缓存」：读取 VPK 里 sound.cache 指定条目的台词 */
  soundCacheDialogueVpk: (vpk: string, entry: string, index: number) =>
    call<SoundCacheDialogue>(
      "sound_cache_dialogue_vpk",
      { vpk, entry, index },
      () => mockApi.soundCacheDialogueVpk(vpk, entry, index),
    ),

  /** 工具箱「音效缓存」：完整音素 ID 对照表（VDAT ID / 码点 / 字符） */
  soundCachePhonemeTable: () =>
    call<PhonemeId[]>("sound_cache_phoneme_table", {}, () => mockApi.soundCachePhonemeTable()),

  /** 在资源管理器里定位文件（选中它）；文件不在时后端会退回父目录，返回 false */
  revealPath: (path: string) =>
    call<boolean>("path_reveal", { path }, () => mockApi.revealPath()),

  /**
   * 读本地文件的原始字节。
   *
   * 只有窗口级拖放这条路上用得到：WebView2 开了 `dragDropEnabled` 后，
   * 页面的 HTML5 `drop` 拿不到文件，事件里只有磁盘路径；而喷漆的解码和抽帧
   * 都在前端做，需要字节。后端用 `ipc::Response` 回裸二进制，不会变成 JSON 数组。
   */
  readFileBytes: (path: string) =>
    call<ArrayBuffer>("read_file_bytes", { path }, async () => new ArrayBuffer(0)),

  /* ---- 界面字体（列表 / 导入 / 移除；应用字体在 composables/useFont.ts） ---- */

  /**
   * 系统已安装的字体族名（Windows 下走 DirectWrite，本地化中文名优先）。
   * 在设置页外观区块里选字体用。
   */
  listSystemFonts: () => call<string[]>("fonts_list_system", undefined, async () => []),

  /** 已导入的外部字体文件（配置目录 fonts/ 下，拷进来的那一份） */
  listCustomFonts: () => call<CustomFont[]>("fonts_list_custom", undefined, async () => []),

  /** 导入一份外部字体文件（ttf / otf / woff / woff2），存进配置目录 fonts/ */
  importCustomFont: (path: string) =>
    call<CustomFont>("fonts_import", { path }, async () => {
      throw new Error("浏览器预览模式下不能导入字体文件");
    }),

  /** 移除一份已导入的字体（只删 fonts/ 里那份拷贝） */
  removeCustomFont: (file: string) =>
    call<void>("fonts_remove", { file }, async () => {}),

  openUrl: (url: string) =>
    call<void>("url_open", { url }, async () => {
      if (typeof window !== "undefined") window.open(url, "_blank", "noopener");
    }),

  /**
   * 打开 Windows「设置 → 系统 → 开发者选项」页。
   *
   * 开了开发者模式，普通账号也能直接建符号链接，推送时就不用每次过一遍
   * 「用户账户控制」。目标页面写死在后端，这里没有参数可传。
   */
  openDevMode: () =>
    call<void>("dev_mode_open", undefined, async () => {
      console.info("[demo] ms-settings:developers");
    }),

  /** 在 Steam 客户端里打开工坊页面：那里的「订阅」才是真订阅，也不用再登录一次 */
  openInSteam: (id: string) =>
    call<void>("workshop_open_in_steam", { id }, async () => {
      // 演示模式里没有 Steam：把要发的深链打到控制台，方便核对拼得对不对
      console.info(`[demo] steam://url/CommunityFilePage/${id}`);
    }),

  /* ---- 游戏 ---- */
  setGameDir: (dir: string) =>
    call<GameLocation>("game_set_dir", { dir }, () => mockApi.setGameDir(dir)),

  detectGame: () => call<GameLocation | null>("game_detect", undefined, mockApi.detect),

  /**
   * 启动游戏：不管有没有参数都直接执行 left4dead2.exe。
   * 走 Steam 协议时 Steam 会把它自己的启动选项塞进来，所以只有在直接执行走不通
   * （没设游戏目录 / 找不到 exe / Steam 没在跑）且没填参数时才退回协议。
   */
  launchGame: (options?: string) =>
    call<LaunchReport>(
      "game_launch",
      { options: options?.trim() ? options : null },
      () => mockApi.launchGame(options),
    ),

  /** 把启动选项写进 Steam 的 localconfig.vdf（要求 Steam 已完全退出） */
  syncSteamLaunchOptions: (options: string) =>
    call<SteamLaunchOptionsSync>(
      "steam_launch_options_sync",
      { options: options.trim() },
      () => mockApi.syncSteamLaunchOptions(options),
    ),

  connectServer: (addr: string) =>
    call<void>("server_connect", { addr }, () => mockApi.connectServer(addr)),

  /* ---- 服务器 ---- */
  /** 服务器列表：只告诉中转「哪个区域」，条数固定 10000（Steam 单次上限） */
  browseServers: (region: string) =>
    call<ServerInfo[]>("servers_browse", { region }, () => mockApi.browseServers(region)),

  /**
   * 批量查 A2S。
   *
   * `allowEmpty` 给「刷新列表」用：整批都没回应时返回空数组（= 全挂了，是有效结论），
   * 而不是抛错。单地址查询别开它——用户要的是「这个地址没回应」的明确提示。
   */
  queryServers: (addrs: string[], concurrency?: number, allowEmpty?: boolean) =>
    call<ServerInfo[]>("servers_query", { addrs, concurrency, allowEmpty }, () =>
      mockApi.queryServers(addrs),
    ),

  /** 给已下载但没存标题的工坊 MOD 补标题，返回补上的数量 */
  backfillTitles: (libraryId?: string | null) =>
    call<number>("mods_backfill_titles", { libraryId: libraryId ?? null }, () =>
      mockApi.backfillTitles(),
    ),

  /** 中止正在跑的补全任务：手上这一条处理完就停，已写入的不回滚 */
  backfillStop: () =>
    call<boolean>("mods_backfill_stop", {}, () => Promise.resolve(true)),

  /**
   * 按文件名补「工坊网页上的中文标题」（下载时没存中文的老 MOD）。
   *
   * 只抓网页那一份（固定简体中文），补过的跳过；返回这次补到几条。
   * 合集展开时静默调一次，补到了前端再重扫。
   */
  fillCnTitles: (fileNames: string[], libraryId?: string | null) =>
    call<number>(
      "mods_cn_titles_fill",
      { libraryId: libraryId ?? null, fileNames },
      async () => 0,
    ),

  /**
   * 补全**单个** MOD 的工坊原样字段（作者 ID / filename / file_size /
   * file_url / preview_url / 订阅收藏浏览数），写进它自己的 `meta.json`。
   *
   * 已经补过的返回 `null`（不重复联网）——所以详情面板可以每次都调。
   * 游戏库平铺的 MOD 没有自己的文件夹，永远返回 `null`。
   */
  modWorkshopRefresh: (fileName: string, libraryId?: string | null) =>
    call<Record<string, unknown> | null>(
      "mod_workshop_refresh",
      { libraryId: libraryId ?? null, fileName },
      async () => null,
    ),

  /** 读这个 MOD 自己的 `meta.json`（工坊原样字段），纯读不联网；平铺库返回 `null` */
  modMeta: (fileName: string, libraryId?: string | null) =>
    call<ModMetaView | null>(
      "mod_meta_read",
      { libraryId: libraryId ?? null, fileName },
      async () => mockApi.modMeta(fileName),
    ),

  /** 同上，但要**原文**：详情面板「完整信息」直接摊开这份文件，字段名和缺省都对得上磁盘 */
  modMetaRaw: (fileName: string, libraryId?: string | null) =>
    call<string | null>(
      "mod_meta_raw",
      { libraryId: libraryId ?? null, fileName },
      async () => mockApi.modMetaRaw(fileName),
    ),

  /**
   * 重新去工坊网页抓一次简介，写进 `meta.json` 并返回刷新后的视图。
   *
   * 详情面板只在打开时读本地那份，想让简介跟上网页就得点「重新获取」。
   * **无视后台那 10 分钟简介缓存**——点了按钮就是不信手上那份。
   */
  modDescRefresh: (fileName: string, libraryId?: string | null) =>
    call<ModMetaView>(
      "mod_desc_refresh",
      { libraryId: libraryId ?? null, fileName },
      async () => mockApi.modDescRefresh(fileName),
    ),

  /**
   * 校验单个 MOD：查工坊（接口 + 网页中文简介，并发）→ 检查更新（有新版就下完
   * 再往下走）→ 比对封面（和工坊那张不一样才换）→ 解析包结构 → 重算 sha1 →
   * 全部成功后写回 `meta.json`。
   */
  modVerify: (fileName: string, libraryId?: string | null) =>
    call<VerifyReport>(
      "mod_verify",
      { libraryId: libraryId ?? null, fileName },
      () => mockApi.modVerify(fileName),
    ),

  /**
   * 开始全库校验：库里每个 MOD 依次跑一遍「校验」。
   *
   * `steps` 是设置页那个小窗口里勾的项目；不传＝一整套（右键「校验」的行为）。
   * 后台跑，进度走 `verify://update`（下载页里那张卡片），可以随时取消。
   * 已经有一轮在跑时返回的是正在跑的那份状态，不会起第二个。
   */
  verifyAllStart: (
    libraryId?: string | null,
    steps?: VerifySteps | null,
    files?: string[] | null,
  ) =>
    call<VerifyJobState>(
      "verify_all_start",
      { libraryId: libraryId ?? null, steps: steps ?? null, files: files ?? null },
      () => mockApi.verifyAllStart(),
    ),

  /** 上一次（或正在跑的）全库校验状态；没跑过是 null */
  verifyAllState: () =>
    call<VerifyJobState | null>("verify_all_state", undefined, () => mockApi.verifyAllState()),

  /** 取消全库校验（当前这条跑完才停） */
  verifyAllCancel: () =>
    call<boolean>("verify_all_cancel", undefined, () => mockApi.verifyAllCancel()),

  /**
   * 开始一轮冲突检测。
   *
   * 三种范围，优先级从上到下：
   * - 传 `selected`：只测列表里勾中的这几个（顺序由后端按加载优先级重排）；
   * - 传 `listName` + `files`：只测这一个清单（顺序即加载顺序）；
   * - 都不传：测当前库所有已启用的 MOD（按加载优先级）。
   *
   * 后台跑，进度走 `conflict://update`。
   */
  conflictStart: (payload: {
    libraryId?: string | null;
    listName?: string | null;
    files?: string[] | null;
    selected?: string[] | null;
  }) =>
    call<ConflictJobState>(
      "conflict_start",
      {
        libraryId: payload.libraryId ?? null,
        listName: payload.listName ?? null,
        files: payload.files ?? null,
        selected: payload.selected ?? null,
      },
      () => mockApi.conflictStart(payload.listName ?? null, payload.selected ?? null),
    ),

  /** 上一次（或正在跑的）冲突检测状态；没跑过是 null */
  conflictState: () =>
    call<ConflictJobState | null>("conflict_state", undefined, () => mockApi.conflictState()),

  /** 取消冲突检测（没读全就不出结论） */
  conflictCancel: () =>
    call<boolean>("conflict_cancel", undefined, () => mockApi.conflictCancel()),

  /**
   * 按最新标准把整个库的 `meta.json` 刷一遍。
   *
   * 只对自建库有效（游戏库的 addons 目录归 Steam 管，不往里写状态文件）。
   * 会联网批量取工坊数据，几千个 MOD 要几十秒，进度走 `meta://normalize`。
   */
  normalizeMeta: (libraryId?: string | null, limit?: number | null) =>
    call<MetaNormalizeReport>(
      "mods_meta_normalize",
      { libraryId: libraryId ?? null, limit: limit ?? null },
      () => mockApi.normalizeMeta(),
    ),

  /** 单台服务器详情：基础信息 + 服内玩家 */
  serverDetail: (addr: string) =>
    call<ServerDetail>("server_detail", { addr }, () => mockApi.serverDetail(addr)),

  /** 收藏 / 取消收藏服务器，返回最新收藏列表 */
  toggleFavorite: (addr: string) =>
    call<string[]>("server_favorite_toggle", { addr }, () => mockApi.toggleFavorite(addr)),

  /** 整体保存屏蔽规则（增删改都是一次性整表提交），返回清洗后的列表 */
  setServerBlocks: (blocks: ServerBlockRule[]) =>
    call<ServerBlockRule[]>("server_blocks_set", { blocks }, () =>
      mockApi.setServerBlocks(blocks),
    ),

  /**
   * 整体保存黑名单（手动拉黑的单台地址），返回清洗后的列表。
   * 与屏蔽规则是两份数据：拉黑不会在规则弹窗里新增条目。
   */
  setServerBlacklist: (addrs: string[]) =>
    call<string[]>("server_blacklist_set", { addrs }, () => mockApi.setServerBlacklist(addrs)),

  /** 搜服务器是否经代理出去 */
  setServerViaProxy: (enabled: boolean) =>
    call<boolean>("server_via_proxy_set", { enabled }, async () => enabled),

  /* ---- MOD 版本 / 检查更新 ---- */

  /**
   * 检查工坊来源的 MOD 有没有新版（只打接口，不下载）。
   *
   * 传 `files` 就只查这几个（列表里勾中的），传空/不传 = 整个库。
   */
  checkUpdates: (libraryId?: string | null, files?: string[] | null) =>
    call<ModUpdate[]>(
      "mods_check_updates",
      { libraryId: libraryId ?? null, files: files?.length ? files : null },
      () => mockApi.checkUpdates(files),
    ),

  /** 下载新版并保留旧版（旧文件改名成 `<id>_v1.vpk`） */
  modUpdateDownload: (payload: {
    libraryId?: string | null;
    workshopId: string;
    title?: string | null;
    thumb?: string | null;
  }) =>
    call<EnqueueResult>(
      "mod_update_download",
      {
        libraryId: payload.libraryId ?? null,
        workshopId: payload.workshopId,
        title: payload.title ?? null,
        thumb: payload.thumb ?? null,
      },
      () =>
        mockApi.modUpdateDownload(payload.workshopId, payload.title ?? null, payload.thumb ?? null),
    ),

  /* ---- MOD 库「合集」（几个 VPK 合起来才算一个 MOD） ---- */
  groupsLoad: (libraryId?: string | null) =>
    call<GroupsFile>("groups_load", { libraryId: libraryId ?? null }, () =>
      mockApi.groupsLoad(),
    ),

  groupCreate: (
    libraryId: string | null | undefined,
    name: string,
    files: string[],
    opts?: { source?: "workshop" | "manual"; collectionId?: string | null },
  ) =>
    call<GroupsFile>(
      "group_create",
      {
        libraryId: libraryId ?? null,
        name,
        files,
        source: opts?.source ?? null,
        collectionId: opts?.collectionId ?? null,
      },
      () => mockApi.groupCreate(name, files),
    ),

  groupRename: (libraryId: string | null | undefined, id: string, name: string) =>
    call<GroupsFile>("group_rename", { libraryId: libraryId ?? null, id, name }, () =>
      mockApi.groupRename(id, name),
    ),

  /** 解散合集：只删记录，库里的 vpk 不动 */
  groupDelete: (libraryId: string | null | undefined, id: string) =>
    call<GroupsFile>("group_delete", { libraryId: libraryId ?? null, id }, () =>
      mockApi.groupDelete(id),
    ),

  groupAddMembers: (libraryId: string | null | undefined, id: string, files: string[]) =>
    call<GroupsFile>("group_add_members", { libraryId: libraryId ?? null, id, files }, () =>
      mockApi.groupAddMembers(id, files),
    ),

  groupRemoveMembers: (libraryId: string | null | undefined, id: string, files: string[]) =>
    call<GroupsFile>("group_remove_members", { libraryId: libraryId ?? null, id, files }, () =>
      mockApi.groupRemoveMembers(id, files),
    ),

  /** 整体替换成员，顺序即加载顺序 */
  groupSetMembers: (libraryId: string | null | undefined, id: string, files: string[]) =>
    call<GroupsFile>("group_set_members", { libraryId: libraryId ?? null, id, files }, () =>
      mockApi.groupSetMembers(id, files),
    ),

  /** 算 sha1 并缓存到各自目录的 meta.json；force=true 时跳过缓存真读一遍 */
  modsSha1: (libraryId: string | null | undefined, files: string[], force = false) =>
    call<Sha1Result[]>(
      "mods_sha1",
      { libraryId: libraryId ?? null, files, force },
      () => mockApi.modsSha1(files),
    ),

  /* ---- 拖入 VPK 导入 ---- */
  importProbe: (libraryId: string | null | undefined, paths: string[]) =>
    call<DroppedFile[]>("import_probe", { libraryId: libraryId ?? null, paths }, () =>
      mockApi.importProbe(paths),
    ),

  importVpks: (libraryId: string | null | undefined, paths: string[], mode: "copy" | "move") =>
    call<ImportReport>("import_vpks", { libraryId: libraryId ?? null, paths, mode }, () =>
      mockApi.importVpks(paths, mode),
    ),

  /** 把库根平铺的本地 MOD 整理成「每个 MOD 一个文件夹」（旧数据迁移） */
  organizeLocalMods: (libraryId: string | null | undefined) =>
    call<OrganizeLocalReport>("organize_local_mods", { libraryId: libraryId ?? null }, () =>
      mockApi.organizeLocalMods(),
    ),

  /** 取消 / 完成后清掉压缩包解出的临时 vpk（不动原压缩包） */
  importDiscard: () => call<void>("import_discard", {}, () => mockApi.importDiscard()),

  /** 弹窗一开就开始核对（结果走 `import://verify` 事件），这里只负责把活儿发出去 */
  importVerify: (libraryId: string | null | undefined, paths: string[]) =>
    call<void>("import_verify", { libraryId: libraryId ?? null, paths }, () =>
      mockApi.importVerify(paths),
    ),

  /* ---- MOD 清单 ---- */
  listsLoad: (libraryId?: string | null) =>
    call<ModList[]>("lists_load", { libraryId: libraryId ?? null }, () => mockApi.listsLoad()),

  listCreate: (libraryId: string | null | undefined, name: string) =>
    call<ModList>("list_create", { libraryId: libraryId ?? null, name }, () =>
      mockApi.listCreate(name),
    ),

  listRename: (libraryId: string | null | undefined, id: string, name: string) =>
    call<ModList[]>("list_rename", { libraryId: libraryId ?? null, id, name }, () =>
      mockApi.listRename(id, name),
    ),

  listDelete: (libraryId: string | null | undefined, id: string) =>
    call<ModList[]>("list_delete", { libraryId: libraryId ?? null, id }, () =>
      mockApi.listDelete(id),
    ),

  listAddMods: (libraryId: string | null | undefined, id: string, mods: ListItem[]) =>
    call<ModList[]>("list_add_mods", { libraryId: libraryId ?? null, id, mods }, () =>
      mockApi.listAddMods(id, mods),
    ),

  listRemoveMod: (libraryId: string | null | undefined, id: string, file: string) =>
    call<ModList[]>("list_remove_mod", { libraryId: libraryId ?? null, id, file }, () =>
      mockApi.listRemoveMod(id, file),
    ),

  /** 整块移除（合集）：一次摘掉多个文件 */
  listRemoveMods: (libraryId: string | null | undefined, id: string, files: string[]) =>
    call<ModList[]>("list_remove_mods", { libraryId: libraryId ?? null, id, files }, () =>
      mockApi.listRemoveMods(id, files),
    ),

  listImport: (libraryId: string | null | undefined, name: string, mods: ListItem[]) =>
    call<ModList>("list_import", { libraryId: libraryId ?? null, name, mods }, () =>
      mockApi.listImport(name, mods),
    ),

  listPrune: (libraryId: string | null | undefined, id: string) =>
    call<ModList[]>("list_prune", { libraryId: libraryId ?? null, id }, () =>
      mockApi.listPrune(id),
    ),

  listReorder: (libraryId: string | null | undefined, id: string, files: string[]) =>
    call<ModList[]>(
      "list_reorder",
      { libraryId: libraryId ?? null, id, files },
      () => mockApi.listPrune(id),
    ),

  /**
   * 应用清单；自建库还会把文件推送进游戏 addons。
   *
   * 推送进度通过 `list://push` 事件流式回报，所以调用方要先把进度对话框
   * 画出来再等结果——不能像普通命令那样只看返回值。
   */
  listApplyPush: (
    libraryId: string | null | undefined,
    id: string,
    install: boolean,
    /** 预检后用户确认改用的方式；不传则用设置里的方式 */
    mode?: InstallMode,
  ) =>
    call<ApplyListResult>(
      "list_apply_push",
      { libraryId: libraryId ?? null, id, install, mode: mode ?? null },
      async () => ({
        name: "演示清单",
        enabled: 3,
        disabled: 5,
        missing: 0,
        path: null,
        locked: false,
        pushed: install ? 3 : 0,
        pushFailed: 0,
        reused: [],
        pushModes: install ? [["copy", 3]] : [],
        pushFallbacks: [],
        pushFallbackCount: 0,
        pushFallbackReason: null,
        addonlistEntries: null,
        addonlistOk: null,
        addonlistNote: null,
        addonlistPruned: 0,
        sweep: null,
      }),
    ),

  /* ---- 加载顺序 / addonlist.txt ---- */
  /** 保存加载顺序并（按设置）把 addonlist.txt 设成只读 */
  saveOrder: (libraryId: string | null | undefined, order: string[]) =>
    call<OrderSaveResult>(
      "mods_order_save",
      { libraryId: libraryId ?? null, order },
      async () => ({
        path: "C:\\Program Files (x86)\\Steam\\steamapps\\common\\Left 4 Dead 2\\left4dead2\\addonlist.txt",
        count: order.length,
        locked: true,
      }),
    ),

  /** 打开 / 关掉 addonlist.txt 的只读保护 */
  setAddonlistLock: (libraryId: string | null | undefined, lock: boolean) =>
    call<boolean>("addonlist_lock_set", { libraryId: libraryId ?? null, lock }, async () => lock),

  /** 图片字节数（拿不到就是 null，界面不显示大小即可） */
  imageMeta: (url: string) =>
    call<number | null>("image_meta", { url }, () => Promise.resolve(1284 * 1024)),

  /** 另存图片：用户取消返回 null */
  saveImage: (url: string, name: string) =>
    call<SavedImage | null>("image_save", { url, name }, () =>
      Promise.resolve({ path: `C:\\Users\\demo\\Pictures\\${name}`, bytes: 1284 * 1024 }),
    ),

  /** 外链图片兜底：后端抓回来转成 data: URL（简介里的图床直连常被墙） */
  fetchImage: (url: string) =>
    call<string>("image_fetch", { url }, () => Promise.resolve("")),

  /* ---- 工坊 ---- */
  /** 单个物品返回 `kind: "item"`，合集返回 `kind: "collection"` + 子项清单 */
  /**
   * 单个物品返回 `kind: "item"`，合集返回 `kind: "collection"` + 子项清单。
   *
   * `libraryId` 只影响「已在库中」那行提示：按它判断文件在不在**目标库**里。
   */
  workshopResolve: (input: string, libraryId?: string | null) =>
    call<WorkshopLookup>(
      "workshop_resolve",
      { input, libraryId: libraryId ?? null },
      () => mockApi.workshopResolve(input),
    ),

  /** 工坊网页（简体中文）上的标题与简介：MOD 详情面板用 */
  workshopPageDesc: (id: string) => call<PageDesc | null>("workshop_page_desc", { id }, async () => null),

  /**
   * 浏览工坊列表：排序 / 搜索 / 标签 / 分页，每页固定 100 条。
   *
   * 后端按访问模式决定走中转 Worker 还是直连 Steam，这里不关心。
   * `search` 一旦非空，后端会把排序强制切成文本搜索（Steam 的限制）。
   * `page` 只到 501；再深用 `cursor`（响应里的 `nextCursor`），否则 Steam 回空数组。
   */
  workshopBrowse: (query: {
    page?: number;
    sort?: string;
    search?: string;
    tags?: string[];
    matchAll?: boolean;
    excludedTags?: string[];
    recentVotes?: boolean;
    cursor?: string | null;
    filetype?: number;
  }) =>
    call<BrowsePage>(
      "workshop_browse",
      {
        page: query.page ?? 1,
        sort: query.sort ?? "",
        search: query.search ?? "",
        tags: query.tags ?? [],
        matchAll: query.matchAll ?? false,
        excludedTags: query.excludedTags ?? [],
        recentVotes: query.recentVotes ?? false,
        cursor: query.cursor ?? null,
        filetype: query.filetype ?? 0,
      },
      () => mockApi.workshopBrowse(query),
    ),

  /* ---- 作者缓存（工坊 id → 昵称，全局复用） ---- */

  /** 缓存里现有的全部条目，新的在前 */
  authorsList: () => call<AuthorEntry[]>("authors_list", undefined, () => mockApi.authorsList()),

  /** 清空缓存，返回清掉的条数 */
  authorsClear: () => call<number>("authors_clear", undefined, () => mockApi.authorsClear()),

  /** 补一批没昵称的工坊物品（后端逐个抓网页，成功才进缓存） */
  authorsFill: (ids: string[], limit?: number) =>
    call<AuthorFillResult>(
      "authors_fill",
      { ids, limit: limit ?? null },
      () => mockApi.authorsFill(ids),
    ),

  /* ---- 工坊收藏（配置目录 favorites.json，跟库无关） ---- */

  /** 全部收藏，最近收的在前 */
  favoritesList: () =>
    call<FavoriteItem[]>("favorites_list", undefined, () => mockApi.favoritesList()),

  /**
   * 收藏一条，带上当时的标题 / 封面 / 订阅数快照。
   *
   * 返回整份列表：前端整体替换即可，同一条点两次也不会变成两行。
   */
  favoritesAdd: (item: FavoriteItem) =>
    call<FavoriteItem[]>("favorites_add", { item }, () => mockApi.favoritesAdd(item)),

  /** 取消收藏（本来就没有也算成功），返回整份列表 */
  favoritesRemove: (id: string) =>
    call<FavoriteItem[]>("favorites_remove", { id }, () => mockApi.favoritesRemove(id)),

  /* ---- 下载队列 ---- */
  downloadAdd: (payload: {
    workshopId: string;
    libraryId?: string;
    title?: string;
    thumb?: string | null;
    /** 详情页已经解析好的 CDN 直链；带上就不必在下载时再问一次接口 */
    directUrl?: string | null;
  }) =>
    call<EnqueueResult>(
      "download_add",
      {
        workshopId: payload.workshopId,
        libraryId: payload.libraryId ?? null,
        title: payload.title ?? null,
        thumb: payload.thumb ?? null,
        directUrl: payload.directUrl ?? null,
      },
      () => mockApi.downloadAdd(payload),
    ),

  /** 把工坊合集当「合集」整体下载：队列里只多一条合集任务 */
  downloadGroupAdd: (payload: {
    libraryId?: string | null;
    name: string;
    collectionId?: string | null;
    /** 合集封面：挂在合集任务上，下载完也写进合集的 cover */
    cover?: string | null;
    items: GroupDownloadItem[];
  }) =>
    call<EnqueueResult>(
      "download_group_add",
      {
        libraryId: payload.libraryId ?? null,
        name: payload.name,
        collectionId: payload.collectionId ?? null,
        cover: payload.cover ?? null,
        items: payload.items.map((item) => ({
          workshopId: item.workshopId,
          title: item.title,
          thumb: item.thumb ?? null,
          bytesTotal: item.bytesTotal ?? 0,
        })),
      },
      () =>
        mockApi.downloadGroupAdd({
          name: payload.name,
          items: payload.items.map((item) => ({
            workshopId: item.workshopId,
            title: item.title,
            thumb: item.thumb ?? null,
            bytesTotal: item.bytesTotal ?? 0,
          })),
        }),
    ),

  downloads: () => call<DownloadTask[]>("download_list", undefined, mockApi.downloads),

  cancelDownload: (key: string) =>
    call<boolean>("download_cancel", { key }, () => mockApi.cancelDownload(key)),

  retryDownload: (key: string) =>
    call<boolean>("download_retry", { key }, () => mockApi.retryDownload(key)),

  retryAllDownloads: () =>
    call<number>("download_retry_all", undefined, mockApi.retryAllDownloads),

  pauseDownload: (key: string) =>
    call<boolean>("download_pause", { key }, () => mockApi.pauseDownload(key)),

  resumeDownload: (key: string) =>
    call<boolean>("download_resume", { key }, () => mockApi.resumeDownload(key)),

  pauseAllDownloads: () =>
    call<number>("download_pause_all", undefined, mockApi.pauseAllDownloads),

  resumeAllDownloads: () =>
    call<number>("download_resume_all", undefined, mockApi.resumeAllDownloads),

  cancelAllDownloads: () =>
    call<number>("download_cancel_all", undefined, mockApi.cancelAllDownloads),

  removeDownload: (key: string) =>
    call<boolean>("download_remove", { key }, () => mockApi.removeDownload(key)),

  clearDownloads: () => call<number>("download_clear", undefined, mockApi.clearDownloads),

  /* ---- 工具箱 ---- */
  sprayBuild: (payload: {
    name: string;
    title: string;
    author: string;
    width: number;
    height: number;
    /** RGBA 像素的 base64（canvas 导出，单帧时与 frames[0] 相同） */
    rgba: string;
    format: string;
    /** VTF 文件格式版本（"7.1" / "7.2" / "7.3" / "7.4"，默认 7.2） */
    version: string;
    mipmaps: boolean;
    shader: string;
    translucent: boolean;
    ignoreZ: boolean;
    /** 动图喷漆：多帧 RGBA 的 base64 数组（按帧顺序），静态时为空或只含单帧 */
    animated: boolean;
    frameRate: number;
    frames: string[];
    /** 逐 mip 覆盖图：级别（1 起）+ 那一级分辨率的 RGBA base64 */
    mipOverrides?: { level: number; rgba: string }[];
    /** 封面 JPEG 的 base64，空串表示不生成 addonimage.jpg */
    cover: string;
    /** 是否生成材质 .vmt；false 时只输出 .vtf */
    vmt: boolean;
    /** "vpk" 打成 mod 进库；"files" 只写 VTF + VMT */
    mode: "vpk" | "files";
    /** 导出目录（绝对路径）：files 模式必填；vpk 模式填了则只导出、不进库 */
    outDir: string | null;
    libraryId?: string | null;
    fileName: string;
  }) => call<SprayResult>("spray_build", { req: payload }, () => mockApi.sprayBuild(payload)),

  /** 预览用：只算 VMT 文本与预估大小，不上传像素 */
  sprayPlan: (payload: {
    name: string;
    title: string;
    author: string;
    width: number;
    height: number;
    format: string;
    /** VTF 文件格式版本（"7.1" / "7.2" / "7.3" / "7.4"，默认 7.2） */
    version: string;
    mipmaps: boolean;
    shader: string;
    translucent: boolean;
    ignoreZ: boolean;
    animated: boolean;
    frameRate: number;
    frameCount: number;
    /** 封面字节数（前端知道 JPEG 实际大小），0 表示不生成 */
    coverBytes: number;
    /** 是否生成材质 .vmt；false 时 vmtBytes 为 0 */
    vmt: boolean;
    /** 多张喷漆：逐张的贴图名 / 显示名 / 帧数；空数组则按单张字段算 */
    items?: {
      name: string;
      label: string;
      frameCount: number;
      animated: boolean;
      frameRate: number;
    }[];
  }) => call<SprayPlan>("spray_plan", { req: payload }, () => mockApi.sprayPlan(payload)),

  /** 批量打包第 1 步：把一张喷漆编码好落到临时目录（每次只传一张的像素） */
  sprayStageItem: (payload: {
    /** 空串表示新建会话，返回值里带回 */
    session: string;
    name: string;
    width: number;
    height: number;
    /** 每帧 RGBA 的 base64 */
    frames: string[];
    /** 逐 mip 覆盖图：级别（1 起）+ 那一级分辨率的 RGBA base64 */
    mipOverrides?: { level: number; rgba: string }[];
    format: string;
    version: string;
    mipmaps: boolean;
    shader: string;
    translucent: boolean;
    ignoreZ: boolean;
    animated: boolean;
    frameRate: number;
    vmt: boolean;
  }) => call<SprayStageResult>("spray_stage_item", { req: payload }, () => mockApi.sprayStageItem(payload)),

  /** 批量打包第 2 步：按最终顺序拼清单并成包 */
  sprayPackFinish: (payload: {
    session: string;
    title: string;
    author: string;
    /** 顺序即喷漆菜单顺序 */
    items: { name: string; label: string }[];
    cover: string;
    mode: "vpk" | "files";
    outDir: string | null;
    libraryId?: string | null;
    fileName: string;
  }) => call<SprayResult>("spray_pack_finish", { req: payload }, () => mockApi.sprayPackFinish(payload)),

  /** 放弃这次批量打包，清掉暂存目录 */
  sprayAbort: (session: string) =>
    call<void>("spray_abort", { session }, () => mockApi.sprayAbort()),

  vpkSummary: (path: string) =>
    call<VpkSummary>("vpk_summary", { path }, () => mockApi.vpkSummary(path)),

  /** 点开包里某个文件：读内容（addoninfo.txt 会解析成键值表） */
  vpkEntryRead: (path: string, entry: string) =>
    call<VpkEntryView>("vpk_entry_read", { path, entry }, () =>
      mockApi.vpkEntryRead(path, entry),
    ),

  /** 解析 VTF：磁盘文件或 VPK 内条目，返回头部字段 + mip 链 + mip0 预览 */
  vtfInspect: (source: VtfSource) =>
    call<VtfInfo>("vtf_inspect", { source }, () => mockApi.vtfInspect(source)),

  /** 换 mip 层 / 帧时单独取预览（不重算整个头部） */
  vtfPreview: (source: VtfSource, level: number, frame: number) =>
    call<VtfPreview>("vtf_preview", { source, level, frame }, () =>
      mockApi.vtfPreview(source, level, frame),
    ),

  /** 取某一帧的原始尺寸像素（导出 PNG 用；预览那条会缩到 384px） */
  vtfFrameRgba: (source: VtfSource, level: number, frame: number) =>
    call<VtfFrameRgba>("vtf_frame_rgba", { source, level, frame }, async () => {
      // mock 只在浏览器里跑，退回预览那张图，尺寸标成源尺寸即可
      const p = await mockApi.vtfPreview(source, level, frame);
      return {
        width: p.sourceWidth,
        height: p.sourceHeight,
        level,
        frame,
        pixels: p.pixels,
      };
    }),

  vpkExtract: (path: string, outDir: string) =>
    call<{ files: number; bytes: number; outDir: string; conflicts: string[] }>(
      "vpk_extract",
      { path, outDir },
      () => mockApi.vpkExtract(path, outDir),
    ),

  /** 把预览里指定的单个文件导出到用户选定的完整路径，返回写入字节数 */
  vpkExtractEntry: (path: string, entry: string, outFile: string) =>
    call<number>("vpk_extract_entry", { path, entry, outFile }, () =>
      mockApi.vpkExtractEntry(path, entry, outFile),
    ),

  /** 把结构树里某个目录下的全部文件导出到用户选定的位置 */
  vpkExtractTree: (path: string, prefix: string, outDir: string) =>
    call<{ files: number; bytes: number; outDir: string; conflicts: string[] }>(
      "vpk_extract_tree",
      { path, prefix, outDir },
      () => mockApi.vpkExtractTree(path, prefix, outDir),
    ),

  vpkPack: (dir: string, outPath: string) =>
    call<{ files: number; bytes: number; outPath: string }>(
      "vpk_pack",
      { dir, outPath },
      () => mockApi.vpkPack(dir, outPath),
    ),

  /* ---- 网络 ---- */
  setDownloadThreads: (threads: number) =>
    call<number>("download_threads_set", { threads }, () => mockApi.setDownloadThreads(threads)),

  /** 分片策略：queue = 小块队列（下完一块取下一块），segmented = 按线程均分区间 */
  setDownloadStrategy: (strategy: DownloadStrategy) =>
    call<DownloadStrategy>("download_strategy_set", { strategy }, () =>
      mockApi.setDownloadStrategy(strategy),
    ),

  /** 小块队列的块大小（MB）：1/2/4/8/16，默认 8 */
  setDownloadBlock: (mb: number) =>
    call<number>("download_block_set", { mb }, () => mockApi.setDownloadBlock(mb)),

  /** 同时下载几条任务（1~5），与单任务的分块线程数是两回事 */
  setDownloadConcurrency: (count: number) =>
    call<number>("download_concurrency_set", { count }, () =>
      mockApi.setDownloadConcurrency(count),
    ),

  /** 下载完成后是否校验 VPK（目录树 + CRC32） */
  setDownloadVerify: (enabled: boolean) =>
    call<boolean>("download_verify_set", { enabled }, () =>
      mockApi.setDownloadVerify(enabled),
    ),

  setProxy: (proxy: string) =>
    call<string | null>("proxy_set", { proxy }, () => mockApi.setProxy(proxy)),

  /** 切换全局代理：无代理 / HTTP 代理；返回整份新设置 */
  setProxyMode: (mode: ProxyMode) =>
    call<Settings>("proxy_mode_set", { mode }, () => mockApi.setProxyMode(mode)),

  /** 开启 / 关闭 Steam 浏览加速（与全局代理相互独立）；返回整份新设置 */
  setSteamAccel: (enabled: boolean) =>
    call<Settings>("steam_accel_set", { enabled }, () => mockApi.setSteamAccel(enabled)),

  /** 选择访问模式；返回整份新设置，一次同步所有相关字段 */
  setRequestMode: (mode: RequestMode, key: string | null) =>
    call<Settings>("request_mode_set", { mode, key }, () =>
      mockApi.setRequestMode(mode, key),
    ),

  /** 保存 Steam Web API Key（空串 = 清除，当前模式自动切回匿名） */
  setSteamKey: (key: string) =>
    call<boolean>("steam_key_set", { key }, () => mockApi.setSteamKey(key)),

  /** 工坊浏览中转地址（空串 = 直连 Steam）；返回规范化后的地址 */
  setWorkshopRelay: (relay: string) =>
    call<string>("workshop_relay_set", { relay }, () => mockApi.setWorkshopRelay(relay)),

  /** 真打一次官方接口验证 key；传 null 表示验证已保存的那把 */
  verifySteamKey: (key: string | null) =>
    call<ProbeResult>("steam_key_verify", { key }, () => mockApi.verifySteamKey(key)),

  /** 代理的 HTTP Basic 账号密码（用户名留空 = 不需要认证） */
  setProxyAuth: (username: string | null, password: string | null) =>
    call<boolean>(
      "proxy_auth_set",
      { username, password },
      () => mockApi.setProxyAuth(username, password),
    ),

  /** 下载 MOD 本身是否走代理（关掉 = CDN 直连） */
  setDownloadProxy: (enabled: boolean) =>
    call<boolean>("download_proxy_set", { enabled }, () =>
      mockApi.setDownloadProxy(enabled),
    ),

  /**
   * 下载出口四选一：跟随网络设置 / 直连 / 代理 / IP 优选（只作用于 MOD 文件下载）。
   *
   * 正在下载的任务下一块就换出口，不用暂停再开始。
   */
  setDownloadEgress: (mode: DownloadEgress) =>
    call<string>("download_egress_set", { mode }, async () => {
      return mockApi.setDownloadEgress(mode);
    }),

  /* ---------- IP 优选 / CDN 节点优选 ---------- */

  /** 开启 / 关闭 IP 优选独立开关；返回整份新设置（含 steamAccel / downloadEgress 级联） */
  setIpOptimize: (enabled: boolean) =>
    call<Settings>("ip_optimize_set", { enabled }, () => mockApi.setIpOptimize(enabled)),

  /** 当前节点状态：开关、最快节点、列表、缓存新旧 */
  cdnStatus: () => call<CdnStatus>("cdn_status", undefined, () => mockApi.cdnStatus()),

  /** 手动发起一轮测速（返回的是起跑时的状态，后续走 `cdn://update`） */
  cdnMeasureStart: () =>
    call<CdnJobState>("cdn_measure_start", undefined, () => mockApi.cdnMeasureStart()),

  /** 拉一次测速进度：订阅事件晚了一帧时靠它兜底 */
  cdnMeasureState: () =>
    call<CdnJobState | null>("cdn_measure_state", undefined, () => mockApi.cdnMeasureState()),

  cdnMeasureCancel: () =>
    call<boolean>("cdn_measure_cancel", undefined, () => mockApi.cdnMeasureCancel()),

  /** 手动指定节点；传 null 回到自动选优 */
  setCdnCustomIp: (ip: string | null) =>
    call<string | null>("cdn_custom_ip_set", { ip }, () => mockApi.setCdnCustomIp(ip)),

  /* ---------- 网络统计 / 节流模式 ---------- */

  /** 三份流量账；设置页可见时轮询 */
  netStats: () => call<NetStats>("net_stats", undefined, () => mockApi.netStats()),

  /** 清零（会话 + 今日 + 累计） */
  netStatsReset: () =>
    call<boolean>("net_stats_reset", undefined, () => mockApi.netStatsReset()),

  /** 当前网络是不是计费网络 */
  netCost: () => call<NetCost>("net_cost", undefined, () => mockApi.netCost()),

  /** 打开 / 关闭节流模式 */
  setMeteredGuard: (enabled: boolean) =>
    call<boolean>("metered_guard_set", { enabled }, () => mockApi.setMeteredGuard(enabled)),

  /** 下载任务状态提醒（桌面右下角小窗） */
  setNotifications: (enabled: boolean) =>
    call<boolean>("notifications_set", { enabled }, () =>
      mockApi.setNotifications(enabled),
    ),

  /** 下载完成、MOD 入库后自动启用 */
  setAutoEnableAfterDownload: (enabled: boolean) =>
    call<boolean>("auto_enable_after_download_set", { enabled }, () =>
      mockApi.setAutoEnableAfterDownload(enabled),
    ),

  /** 下载 / 更新 MOD 时是否保留旧版本 */
  setKeepOldVersionOnUpdate: (enabled: boolean) =>
    call<boolean>("keep_old_version_on_update_set", { enabled }, () =>
      mockApi.setKeepOldVersionOnUpdate(enabled),
    ),

  /** 标题栏上的帧率读数（诊断用，默认关） */
  setFpsMeter: (enabled: boolean) =>
    call<boolean>("fps_meter_set", { enabled }, () => mockApi.setFpsMeter(enabled)),

  /** 性能检测：本进程 CPU / 内存 / GPU 占用（标题栏常驻读数定时轮询） */
  perfSnapshot: () =>
    call<PerfSnapshot>("perf_snapshot", {}, () => mockApi.perfSnapshot()),

  /** 切页动画：效果 + 时长（ms）+ 缓动，一次写完 */
  setPageMotion: (effect: PageMotionEffect, ms: number, ease: PageMotionEase) =>
    call<boolean>("page_motion_set", { effect, ms, ease }, () =>
      mockApi.setPageMotion(effect, ms, ease),
    ),

  /** 启动时是否自动补工坊标题/标签；关掉会立刻中止正在跑的那一趟 */
  setAutoBackfill: (enabled: boolean) =>
    call<boolean>("auto_backfill_set", { enabled }, () =>
      mockApi.setAutoBackfill(enabled),
    ),

  /** 探测 Windows 系统代理；没有就返回 null（应用会直连） */
  detectProxy: () =>
    call<string | null>("proxy_detect", undefined, () => mockApi.detectProxy()),

  /* ---- 调试模式 ---- */
  setDebugMode: (on: boolean) =>
    call<boolean>("debug_mode_set", { on }, () => mockApi.setDebugMode(on)),

  /** 改日志窗口的快捷键，后端会回传规范化之后的写法 */
  setDebugShortcut: (shortcut: string) =>
    call<string>("debug_shortcut_set", { shortcut }, () => mockApi.setDebugShortcut(shortcut)),

  debugLogs: (limit = 600) =>
    call<DebugLogLine[]>("debug_logs", { limit }, () => mockApi.debugLogs(limit)),

  debugClear: () => call<void>("debug_clear", undefined, () => mockApi.debugClear()),

  /** 上次启动是不是崩过（读一次就清），返回一句摘要 */
  crashLastReport: () =>
    call<string | null>("crash_last_report", undefined, () => mockApi.crashLastReport()),

  debugWindowOpen: () =>
    call<boolean>("debug_window_state", undefined, () => mockApi.debugWindowOpen()),

  /** 导出日志到配置目录 logs/ 下，返回文件绝对路径 */
  debugExport: (fileName: string, content: string) =>
    call<string>("debug_export", { fileName, content }, () =>
      mockApi.debugExport(fileName, content),
    ),

  /** 把前端生成的图片（二维码）写到用户选的路径，返回该路径 */
  saveImageBytes: (path: string, bytes: number[]) =>
    call<string>("save_image", { path, data: bytes }, () => mockApi.saveImageBytes(path)),

  /** 把文本（黑名单导出的 JSON）写到用户选的路径，返回该路径 */
  saveText: (path: string, content: string) =>
    call<string>("save_text", { path, content }, () => mockApi.saveText(path)),

  /** 程序里所有落盘缓存 / 状态的现状（调试窗口「全部缓存」） */
  debugCaches: () => call<CacheReport>("debug_caches", undefined, () => mockApi.debugCaches()),

  /* ---- 配置备份包 ---- */
  /** 可导出的几份配置文件（含本地是否存在、多大） */
  configBundleList: () =>
    call<ConfigBundleFile[]>("config_bundle_list", undefined, () => mockApi.configBundleList()),

  /** 把选中的几份打成 zip 写到 dest */
  configBundleExport: (items: string[], dest: string) =>
    call<ConfigBundleExport>("config_bundle_export", { items, dest }, () =>
      mockApi.configBundleExport(items, dest),
    ),

  /** 打开 zip 看里面有什么（导入前先列给用户挑） */
  configBundleInspect: (path: string) =>
    call<ConfigBundleInspect>("config_bundle_inspect", { path }, () =>
      mockApi.configBundleInspect(path),
    ),

  /** 从 zip 还原选中的几份；被覆盖的旧文件会留一份 .bak */
  configBundleImport: (path: string, items: string[]) =>
    call<ConfigBundleImport>("config_bundle_import", { path, items }, () =>
      mockApi.configBundleImport(path, items),
    ),

  /** 重读磁盘上的 settings.json（导入备份后用） */
  settingsReload: () => call<Settings>("settings_reload", undefined, () => mockApi.settingsReload()),

  /**
   * 初始化：删掉本机全部配置，重启到第一次打开的样子。
   *
   * 不返回任何东西——命令发出去以后进程就开始重启，正常情况这里等不到 resolve。
   */
  factoryReset: () =>
    call<void>("factory_reset", undefined, () => mockApi.factoryReset()),

  /** 设置页「网络测试」：七条链路各探一次（后端并行，最长约 10 秒） */
  netCheck: () => call<NetCheckReport>("net_check", undefined, () => mockApi.netCheck()),

  /* ---- 在线更新 ---- */
  /** 查一次更新（频道 / 地址都按设置里的走） */
  updateCheck: () =>
    call<UpdateCheck>("update_check", undefined, () => mockApi.updateCheck()),

  /** 下载安装包，进度走 `update://progress` 事件；返回落盘路径 */
  updateDownload: (url: string, sha256: string | null) =>
    call<string>("update_download", { url, sha256 }, () => mockApi.updateDownload(url)),

  /** 运行已下载的安装包并退出（只认更新目录里的 exe / msi） */
  updateInstall: (path: string) =>
    call<void>("update_install", { path }, () => mockApi.updateInstall(path)),

  /** 保存更新设置（四个字段都可选，只传改动的那个） */
  updateSettingsSet: (patch: { channel?: string; auto?: boolean; url?: string; line?: string }) =>
    call<UpdatePrefs>("update_settings_set", patch, () => mockApi.updateSettingsSet(patch)),

  /** 逐条探测更新线路（原始线路 + 各中转 + jsDelivr）能不能拿到 latest.json */
  updateProbeLines: () =>
    call<UpdateLineProbe[]>("update_probe_lines", undefined, () => mockApi.updateProbeLines()),

  /* ---- 浏览器扩展联动 ---- */
  /** 取走还没被显示的深链提示（冷启动时后端比界面先收到链接） */
  deeplinkTake: () =>
    call<DeeplinkNotice | null>("deeplink_take", undefined, async () => null),

  deeplinkStatus: () =>
    call<DeeplinkStatus>(
      "deeplink_status",
      undefined,
      async () => ({ command: null, exe: "", matchesCurrent: false }),
    ),

  /** 把 saferoom:// 重新指到当前 exe（启动时已自动做过，这里是手动兜底） */
  deeplinkRegister: () =>
    call<DeeplinkStatus>("deeplink_register", undefined, async () => ({
      command: null,
      exe: "",
      matchesCurrent: false,
    })),

  /** 手动喂一条链接，和浏览器点按钮走同一条路径 */
  deeplinkOpen: (url: string) =>
    call<DeeplinkNotice>("deeplink_open", { url }, async () => ({
      workshopId: "",
      ok: false,
      title: null,
      error: "浏览器预览模式下无法联动本机应用",
    })),

  /** SMX 反编译：解析本地文件或 VPK 条目 */
  smxAnalyze: (source: SmxSource) =>
    call<SmxAnalysis>("smx_analyze", { source }, async () => {
      throw new Error("浏览器预览模式下无法解析 SMX");
    }),

  /** 导出近似 .sp 伪源码到磁盘 */
  smxExport: (source: SmxSource, target: string) =>
    call<string>("smx_export", { source, target }, async () => {
      throw new Error("浏览器预览模式下无法导出 SMX");
    }),

  /** 扫描目录里的全部 .smx */
  smxScanDir: (path: string) =>
    call<string[]>("smx_scan_dir", { path }, async () => []),
};
