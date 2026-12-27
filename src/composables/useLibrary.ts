import { computed, ref, watch } from "vue";
import { listen } from "@tauri-apps/api/event";
import { api, IS_TAURI, setDebugTrace, toMessage } from "@/api";
import type {
  CloseBehavior,
  DownloadStrategy,
  FilterKey,
  GroupsFile,
  ModGroup,
  GameLocation,
  InstallMode,
  Library,
  LibraryPayload,
  ModEntry,
  ScanResult,
  ServerFilters,
  Settings,
  SortKey,
  ToggleReport,
  RequestMode,
  ProxyMode,
  DownloadEgress,
} from "@/types";
import { DEFAULT_WORKSHOP_RELAY, REQUEST_MODE_ANONYMOUS } from "@/types";
import { useToast } from "./useToast";
import { initPageMotion } from "./usePageMotion";
import { initCoverFit, useCoverFit } from "./useCoverFit";
import { chooseInstallMode } from "./useInstallModeChoice";
import { archiveWarning, basename, isLocalMod, vpkVersionBase, vpkVersionNo } from "@/utils";
import { readSortKey, saveSortKey } from "./usePrefs";

/**
 * 全局状态：库列表 + 当前库的 mod 列表。
 * 模块级单例，任何组件 `useLibrary()` 拿到的都是同一份数据。
 */

/** 下载出口四档：跟随网络设置 / 直连 / 代理 / IP 优选（只作用于 MOD 文件下载链路） */
export type EgressMode = DownloadEgress;

const mods = ref<ModEntry[]>([]);
const location = ref<GameLocation | null>(null);
const settingsRef = ref<Settings | null>(null);
const libraries = ref<Library[]>([]);
const activeId = ref<string | null>(null);
const downloadThreads = ref<number>(4);
/** 分片策略：queue = 小块队列（谁空谁取下一块），segmented = 按线程均分区间 */
const downloadStrategy = ref<DownloadStrategy>("queue");
/** 小块队列的块大小（MB）。默认 8，和设置页的按钮组一一对应 */
const downloadBlockMb = ref(8);
/** 同时下载几条任务（与 downloadThreads 是两个维度） */
const maxConcurrentDownloads = ref<number>(2);
/** 下载完成后校验 VPK */
const verifyDownloads = ref(true);
/** 下载出口：follow 跟随网络设置 / direct 直连 / cdn IP 优选 */
const downloadEgress = ref<DownloadEgress>("follow");
/** 节流模式：计费网络下开始下载前先确认 */
const meteredGuard = ref(false);
/** 下载任务的桌面右下角提醒 */
const notifications = ref(true);
/** 下载完成、MOD 入库后自动启用 */
const autoEnableAfterDownload = ref(false);
/** 下载 / 更新 MOD 时保留旧版本（旧文件改名为 <id>_v1.vpk） */
const keepOldVersionOnUpdate = ref(true);
/** 标题栏上的帧率读数（诊断用） */
const showFps = ref(false);
/** 启动后是否自动补工坊标题/标签（几千条时会连着跑很久） */
const autoBackfillTitles = ref(true);
/** 安装到游戏的方式 */
const installMode = ref<InstallMode>("hardlink");
/** 保存加载顺序时把 addonlist.txt 锁成只读 */
const addonlistLock = ref(true);
/** 搜服务器时是否经代理出去 */
const serverViaProxy = ref(true);
/** 游戏启动参数（Steam「启动选项」那一串），空串表示不加参数 */
const launchOptions = ref("");
const proxy = ref<string | null>(null);
/** Steam Web API Key：只在「API 模式」模式下使用（明文存在 settings.json） */
const steamApiKey = ref<string | null>(null);
/** 访问模式：匿名走中转/匿名接口，API 模式所有有 Key 版的请求都带它 */
const requestMode = ref<RequestMode>(REQUEST_MODE_ANONYMOUS);
/** 是否已经完成首次启动的模式选择（老配置迁移后为 true） */
const firstRunDone = ref(false);
/** 工坊浏览中转地址（Cloudflare Worker）：空串表示直连 Steam */
const workshopRelay = ref(DEFAULT_WORKSHOP_RELAY);
/** 全局代理模式：none 无代理 / http HTTP 代理（兜底出口） */
const proxyMode = ref<ProxyMode>("none");
/** 是否开启 Steam 浏览加速（原本地加速，仅代理程序内 Steam 相关请求） */
const steamAccel = ref(false);
/** 是否启用 IP 优选（独立开关；Steam 浏览加速与下载出口 IP 优选都从此处取 IP） */
const ipOptimize = ref(false);
/** 代理的 Basic 认证账号（企业代理常见），空 = 不认证 */
const proxyUsername = ref<string | null>(null);
/** 代理密码：明文存在 settings.json 里，界面也照实说明 */
const proxyPassword = ref<string | null>(null);
/** 调试模式（开一个窗口实时看后台日志） */
const debugMode = ref(false);
/** 开关调试窗口的快捷键，例如 Ctrl+F12（只在程序窗口有焦点时生效） */
const debugShortcut = ref("Ctrl+F12");
const appVersion = ref("");
const webview2Version = ref("");
const osVersion = ref("");
const cpuArch = ref("");
const totalMemory = ref("");
const configPath = ref("");
const warnings = ref<string[]>([]);
const scanning = ref(false);
/** 扫描进度：`null` 表示没有在扫或还没收到第一帧 */
const scanProgress = ref<{ done: number; total: number } | null>(null);
/**
 * 启用 / 禁用的进度。
 *
 * 自建库的一次开关是**真的在搬文件**（复制模式下几百 MB），光转个圈会被当成卡死；
 * 批量启用几十个更是要几分钟，所以后端每处理完一个、每搬 1MB 都报一次。
 */
const toggleProgress = ref<{ done: number; total: number; bytesDone: number; bytesTotal: number } | null>(
  null,
);
const initialized = ref(false);
const firstLoad = ref(true);
const busy = ref<Record<string, boolean>>({});
const lastScan = ref<ScanResult | null>(null);

const query = ref("");
const filter = ref<FilterKey>("all");
const sort = ref<SortKey>(readSortKey());
// 排序方式改一次记一次，下次启动还是上次选的那种（和字号 / 显示方式同一套 localStorage 偏好）
watch(sort, (value) => saveSortKey(value));
/** 标签多选筛选（空数组表示不过滤） */
const tagFilter = ref<string[]>([]);
const tagLang = ref<"zh" | "en">("zh");
/** 标签来源：工坊标签（作者填的） / 内容标签（按 vpk 结构算出来的） */
const tagSource = ref<"workshop" | "content">("workshop");
/**
 * MOD 标题/简介显示哪一套：`zh` 用网页中文那份，`original` 用接口原文。
 *
 * 两份都存在 `meta.json` 里（`title`/`description` 原文、`cnTitle`/`desc` 中文），
 * 这里只决定显示哪份，切换不需要重扫；中文缺失时一律回落原文。
 */
const modTextLang = ref<"zh" | "original">("zh");
const serverRegion = ref("asia");
/** 服务器列表一页多少台；0 = 不分页。服务器页读这个值决定一次挂多少行 */
const serverPageSize = ref(200);
const startView = ref<string>("home");
/**
 * 批量操作前确认的阈值：勾中的 / 整库要处理的 MOD 超过这个数，先弹一次确认框。
 * `0` = 不询问。默认 20，和后端 `DEFAULT_BULK_CONFIRM_THRESHOLD` 一致。
 */
const bulkConfirmThreshold = ref(20);
/** 点主窗口关闭按钮的行为：tray = 收进托盘（默认），quit = 退出程序 */
const closeBehavior = ref<CloseBehavior>("tray");

const groups = ref<ModGroup[]>([]);

/**
 * 自建库 —— 界面上所有「MOD 库」列表都用这一份。
 *
 * 游戏库（addons）虽然也注册在 `libraries` 里，但它不是工作库：只用来读
 * addons、写 addonlist.txt、给自建库的 MOD 建链接。列进 MOD 库列表，用户
 * 会以为「点一下就选好了」，MOD 转眼就落进游戏目录，原版和下载的分不开。
 */
const modLibraries = computed(() => libraries.value.filter((l) => l.kind === "folder"));
const hasLibrary = computed(() => modLibraries.value.length > 0);

const activeLibrary = computed<Library | null>(
  () => modLibraries.value.find((l) => l.id === activeId.value) ?? modLibraries.value[0] ?? null,
);
/** 现在当前库只可能是自建库，这里恒为 false。留着是给还没收干净的组件兜底用的 */
const isGameLibrary = computed(() => activeLibrary.value?.kind === "game");

/**
 * 「库里这一条」的清单：留档的旧版不算。
 *
 * 更新工坊 MOD 时旧文件会改名成 `<id>_v1.vpk` 留在磁盘上（新版出问题时能回退），
 * 但它不是第二个 MOD——列表里并排两行、标题和封面一模一样、只差体积，看着就像
 * 重复入库了。所以凡是「带 `_vN` 后缀、且同基名下还有当前版本」的那份，只留在
 * 详情抽屉的「多版本」区块里，不进列表、不进计数。
 *
 * 两种情况照旧算一条：库里只有旧版（当前版本被手动删了），或者同名但不同目录
 * 的两份拷贝（安装到游戏留下的硬链接、导入残留）——那是同一份内容，不是版本。
 */
const libraryMods = computed<ModEntry[]>(() => {
  const currentBases = new Set<string>();
  for (const m of mods.value) {
    if (vpkVersionNo(m.fileName) === null) currentBases.add(vpkVersionBase(m.fileName));
  }
  if (!currentBases.size) return mods.value;
  return mods.value.filter((m) => {
    const no = vpkVersionNo(m.fileName);
    return no === null || !currentBases.has(vpkVersionBase(m.fileName));
  });
});

const enabledCount = computed(() => libraryMods.value.filter((m) => m.enabled).length);
const disabledCount = computed(() => libraryMods.value.length - enabledCount.value);
const totalSize = computed(() => mods.value.reduce((sum, m) => sum + m.sizeBytes, 0));
const hasGame = computed(() => !!location.value);

/** 列表里显示的名字：自定义优先，否则原始标题 */
function displayTitle(mod: ModEntry): string {
  // 顺序：自定义名称 → 工坊标题（按设置挑中文/原文）→ vpk 内 addoninfo / 文件名
  // 工坊下载的 vpk 常常没有 addoninfo，不存标题就只能显示 `2396847377.vpk`
  const cn = (mod.cnTitle ?? "").trim();
  const original = (mod.workshopTitle ?? "").trim();
  // 选中的那份没有就回落另一份：宁可显示另一种语言，也别掉回文件名
  const shop = modTextLang.value === "zh" ? cn || original : original || cn;
  return (mod.customTitle ?? "").trim() || shop || mod.title;
}

/**
 * 原文名：用户改名之前，这条 MOD 该显示的名字。
 *
 * 工坊下载回来的 vpk 就叫 `<物品 id>.vpk`，包里又常常没写 addoninfo，于是
 * `title` 只有一串数字——那不是「原名」，是文件名。这种情况返回空串，
 * 让界面干脆别显示这一行，免得给人一个「原名 2927231410」的假信息。
 */
function originalTitle(mod: ModEntry): string {
  for (const raw of [mod.workshopTitle ?? "", mod.title ?? ""]) {
    const text = raw.trim();
    if (!text) continue;
    if (/^\d+$/.test(text) || text === mod.workshopId) continue;
    return text;
  }
  return "";
}

/**
 * 一个 MOD 当前生效的标签。
 *
 * 两套标签后端都算、都留着（内容标签在扫描时顺手算），这里只按设置挑一套
 * 给列表显示和筛选用——所以切换来源不需要重新扫描。
 *
 * **库页面、清单弹窗都要用这一个判定**（清单里那份以前自己写死 `mod.tags`，
 * 于是设置里切到「内容标签」时清单还是按工坊标签筛，两边对不上）。
 */
export function activeTags(mod: ModEntry): string[] {
  return tagSource.value === "content" ? (mod.contentTags ?? []) : (mod.tags ?? []);
}

const visibleMods = computed<ModEntry[]>(() => {
  const q = query.value.trim().toLowerCase();
  const picked = tagFilter.value;

  const filtered = libraryMods.value.filter((m) => {
    if (filter.value === "enabled" && !m.enabled) return false;
    if (filter.value === "disabled" && m.enabled) return false;
    // 来源：工坊 / 本地导入。判定和卡片角上的徽标同一套（`isLocalMod`），
    // 不看 `file_name` 是否以 `workshop/` 开头——自建库按 `<id>/` 存时路径里没有这个词
    if (filter.value === "workshop" && isLocalMod(m)) return false;
    if (filter.value === "imported" && !isLocalMod(m)) return false;
    // 无效：只有质检明确判「装了不会生效」的才算，没质检过的不算（不能冤枉人）
    if (filter.value === "invalid" && m.qc?.verdict !== "invalid") return false;
    if (picked.length && !picked.some((tag) => activeTags(m).includes(tag))) return false;
    if (!q) return true;
    const haystack = [
        m.title,
        m.customTitle ?? "",
        m.workshopTitle ?? "",
        m.fileName,
        m.author ?? "",
        // 搜索两套标签都算：用户不一定记得当前开的是哪一套
        ...(m.tags ?? []),
        ...(m.contentTags ?? []),
      ]
      .join(" ")
      .toLowerCase();
    return haystack.includes(q);
  });

  const list = [...filtered];
  // 排序一律用列表上看到的那个名字（自定义名优先）。以前这里还有个「原文 / 自定义」
  // 开关，可显示始终是自定义名，按原文排序时名字和顺序对不上，索性去掉开关。
  const byName = (a: ModEntry, b: ModEntry) =>
    displayTitle(a).localeCompare(displayTitle(b), "zh-CN");
  switch (sort.value) {
    case "title":
      list.sort(byName);
      break;
    case "priority":
      list.sort((a, b) => {
        const left = a.priorityRank ?? Number.MAX_SAFE_INTEGER;
        const right = b.priorityRank ?? Number.MAX_SAFE_INTEGER;
        return left - right || byName(a, b);
      });
      break;
    case "size":
      list.sort((a, b) => b.sizeBytes - a.sizeBytes);
      break;
    case "recent":
      list.sort((a, b) => b.modifiedAt - a.modifiedAt);
      break;
    default:
      // 后端按「原始标题」排的序，显示名可能被改过，这里统一按显示名重排
      list.sort(byName);
      break;
  }
  return list;
});

/** 所有出现过的标签（给筛选浮层用）；跟着「标签来源」走 */
const allTags = computed<string[]>(() => {
  const set = new Set<string>();
  for (const mod of mods.value) {
    for (const tag of activeTags(mod)) set.add(tag);
  }
  return [...set].sort((a, b) => a.localeCompare(b, "zh-CN"));
});

export function useLibrary() {
  const toast = useToast();
  // 封面填充方式：四个位置的取值写在 <html> 的 CSS 变量上，组件那边只认变量
  const { coverFit, setCoverFit } = useCoverFit();

  function applySettings(next: Settings) {
    settingsRef.value = next;
    // 切页动画的「效果 / 时长 / 曲线」存在配置里，读到就立刻按它刷 <html> 上的标记，
    // 不然要等用户再去设置页点一下才生效
    initPageMotion(next);
    // 封面填充方式同理：写 CSS 变量，四处封面立刻按新规则渲染
    initCoverFit(next);
    if (Array.isArray(next.libraries)) libraries.value = next.libraries;
    activeId.value = next.activeLibraryId;
    tagLang.value = next.tagLang ?? "zh";
    tagSource.value = next.tagSource ?? "workshop";
    modTextLang.value = next.modTextLang ?? "zh";
    serverRegion.value = next.serverRegion ?? "asia";
    serverPageSize.value = next.serverPageSize ?? 200;
    startView.value = next.startView ?? "home";
    bulkConfirmThreshold.value = next.bulkConfirmThreshold ?? 20;
    closeBehavior.value = next.closeBehavior ?? "tray";
    // 后端可能回空串（老配置还没迁移），界面一律按匿名处理
    requestMode.value = next.requestMode || REQUEST_MODE_ANONYMOUS;
    firstRunDone.value = !!next.firstRunDone;
  }

  /** 库的增删改只返回 libraries/activeId，其余配置沿用当前值 */
  function applyLibraries(payload: LibraryPayload) {
    libraries.value = payload.libraries;
    activeId.value = payload.activeId;
    if (settingsRef.value) {
      settingsRef.value = {
        ...settingsRef.value,
        libraries: payload.libraries,
        activeLibraryId: payload.activeId,
      };
    }
  }

  let backfillStarted = false;

  /** 早期下载没存工坊标题/标签，启动后补一次；补到了就重扫 */
  async function backfillTitles() {
    if (backfillStarted || !activeId.value || !autoBackfillTitles.value) return;
    backfillStarted = true;
    try {
      const filled = await api.backfillTitles(activeId.value);
      if (filled > 0) {
        await refresh();
        toast.success(`已补全 ${filled} 个工坊 MOD 的信息（标题 / 中文标题 / 标签）`);
      }
    } catch {
      // 没网就算了，下次启动再试
    }
  }

  /**
   * 按文件名补「工坊网页上的中文标题」（老 MOD 的 `meta.json` 里是 `null`）。
   *
   * 合集展开时静默调一次：同一个合集里只有补过的那几个显示中文，看着就像坏了。
   * 已请求过的文件不再重复发（补不到也别每次展开都去试），补到了就重扫。
   */
  const cnRequested = new Set<string>();

  async function fillCnTitles(files: string[]) {
    if (!activeId.value || modTextLang.value === "original") return;
    const todo = files.filter((f) => f && !cnRequested.has(f));
    if (!todo.length) return;
    todo.forEach((f) => cnRequested.add(f));
    try {
      const filled = await api.fillCnTitles(todo, activeId.value);
      if (filled > 0) await refresh();
    } catch {
      // 没网 / 代理不通：撤掉标记，下次展开再试
      todo.forEach((f) => cnRequested.delete(f));
    }
  }

  async function init() {
    if (initialized.value) return;
    try {
      const boot = await api.bootstrap();
      applySettings(boot.settings);
      location.value = boot.location;
      // 上一次初始化没删干净：磁盘上还留着旧配置，而这一轮跑的是默认值。
      // 不提示的话，用户关掉再打开会发现旧配置「回来了」，只会以为初始化没生效。
      if (boot.resetFailed) {
        const head = boot.resetFailed.split("\n")[0]?.trim();
        toast.error(`上次初始化没删干净：${head}，下次启动会再试一次`);
      }
      // 上一轮在窗口出现之前就退了（强杀、崩溃、WebView2 起不来）。只说一句，
      // 不拦启动：以前这个是启动前的模态框，被强杀一次就得点掉一次，很烦。
      if ((boot.bootAborted ?? 0) > 0) {
        toast.info(
          "上次启动没走完（窗口还没出现就退出了）。偶尔一次多半是被强制结束；" +
            "反复出现就结束程序后删掉配置目录里的 webview 文件夹再试。",
        );
      }
      downloadThreads.value = boot.settings.downloadThreads ?? 4;
      downloadStrategy.value = boot.settings.downloadStrategy ?? "queue";
      downloadBlockMb.value = boot.settings.downloadBlockMb ?? 8;
      maxConcurrentDownloads.value = boot.settings.maxConcurrentDownloads ?? 2;
      verifyDownloads.value = boot.settings.verifyDownloads ?? true;
      downloadEgress.value = boot.settings.downloadEgress ?? "follow";
      meteredGuard.value = boot.settings.meteredGuard ?? false;
      notifications.value = boot.settings.notifications ?? true;
      autoEnableAfterDownload.value = boot.settings.autoEnableAfterDownload ?? false;
      keepOldVersionOnUpdate.value = boot.settings.keepOldVersionOnUpdate ?? true;
      showFps.value = boot.settings.showFps ?? false;
      autoBackfillTitles.value = boot.settings.autoBackfillTitles ?? true;
      installMode.value = boot.settings.installMode ?? "hardlink";
      addonlistLock.value = boot.settings.addonlistLock ?? true;
      serverViaProxy.value = boot.settings.serverViaProxy ?? true;
      launchOptions.value = boot.settings.launchOptions ?? "";
      proxyMode.value = boot.settings.proxyMode ?? "none";
      steamAccel.value = boot.settings.steamAccel ?? false;
      ipOptimize.value = boot.settings.ipOptimize ?? false;
      proxy.value = boot.settings.proxy ?? null;
      steamApiKey.value = boot.settings.steamApiKey ?? null;
      requestMode.value = boot.settings.requestMode || REQUEST_MODE_ANONYMOUS;
      firstRunDone.value = !!boot.settings.firstRunDone;
      workshopRelay.value = boot.settings.workshopRelay ?? "";
      proxyUsername.value = boot.settings.proxyUsername ?? null;
      proxyPassword.value = boot.settings.proxyPassword ?? null;
      debugMode.value = boot.settings.debugMode ?? false;
      debugShortcut.value = boot.settings.debugShortcut || "Ctrl+F12";
      setDebugTrace(debugMode.value);
      watchDebugWindow();
      watchScanProgress();
      watchToggleProgress();
      watchAutoEnabled();
      appVersion.value = boot.appVersion;
      webview2Version.value = boot.webview2Version ?? "";
      osVersion.value = boot.osVersion ?? "";
      cpuArch.value = boot.cpuArch ?? "";
      totalMemory.value = boot.totalMemory ?? "";
      configPath.value = boot.configPath;
      initialized.value = true;
      // 落点只看「当前库」有没有：libraries 里可能只有自动注册的游戏库，
      // 那种情况等于还没有 MOD 库，直接走首屏空状态 + 新建引导。
      if (boot.settings.activeLibraryId) {
        activeId.value = boot.settings.activeLibraryId;
        await refresh();
        void backfillTitles();
      } else {
        firstLoad.value = false;
      }
    } catch (err) {
      firstLoad.value = false;
      toast.error(toMessage(err));
    }
  }

  /**
   * 扫描是独占的（后端会遍历整个目录），扫的过程中再点「重新扫描」
   * 或者下载完成要刷新，一律排队等这一轮结束，不能静默丢弃请求。
   */
  let pendingRefresh: { libraryId?: string } | null = null;

  async function refresh(libraryId?: string) {
    if (scanning.value) {
      pendingRefresh = { libraryId: libraryId ?? pendingRefresh?.libraryId };
      return;
    }
    const target = libraryId ?? activeId.value ?? undefined;
    scanning.value = true;
    scanProgress.value = null;
    try {
      const result = await api.scan(target);
      // 扫描过程中用户可能切了库，丢弃过期结果
      if (target && result.libraryId !== target) return;
      mods.value = result.mods;
      warnings.value = result.warnings;
      // 合集是库内另一份文件，失败不该挡住列表：扫完顺手读一次
      void loadGroups(result.libraryId);
      lastScan.value = result;
      activeId.value = result.libraryId;
      // 列表里还有工坊物品没昵称的话，趁后台闲着补几个（有节流，见函数注释）
      void fillMissingAuthors();
    } catch (err) {
      // 扫描失败保留上一次的结果：下载完了自动刷新失败就把列表清空太吓人
      toast.error(toMessage(err));
    } finally {
      scanning.value = false;
      scanProgress.value = null;
      firstLoad.value = false;
      if (pendingRefresh) {
        const next = pendingRefresh;
        pendingRefresh = null;
        void refresh(next.libraryId);
      }
    }
  }

  /**
   * 只换掉这几个文件所在的行（校验 / 更新完用，替代整库重扫）。
   *
   * 后端给回的是**整组**：更新时旧版会改名成 `_vN` 留在库里，只换「原文件名那一行」
   * 会把新出来的旧版漏掉，所以按基名整组替换。新条目放在原来那一行的位置，
   * 其余行连对象引用都不变 —— 滚动位置和已加载的缩略图都不白费。
   */
  function patchMods(entries: ModEntry[]) {
    if (!entries.length) return;
    const bases = new Set(entries.map((e) => vpkVersionBase(e.fileName)));
    const next: ModEntry[] = [];
    let placed = false;
    for (const mod of mods.value) {
      if (!bases.has(vpkVersionBase(mod.fileName))) {
        next.push(mod);
        continue;
      }
      if (!placed) {
        next.push(...entries);
        placed = true;
      }
    }
    if (!placed) next.push(...entries);
    mods.value = next;
    // 「共 N 个 · 占用 X」读的是 lastScan 这一份，不跟着改就会和列表对不上
    if (lastScan.value) {
      lastScan.value = {
        ...lastScan.value,
        mods: next,
        totalSize: next.reduce((sum, m) => sum + m.sizeBytes, 0),
        enabledCount: next.filter((m) => m.enabled).length,
      };
    }
  }

  async function activateLibrary(id: string) {
    if (id === activeId.value) return;
    try {
      const payload = await api.activateLibrary(id);
      applyLibraries(payload);
      mods.value = [];
      await refresh(id);
    } catch (err) {
      toast.error(toMessage(err));
    }
  }

  async function createLibrary(name: string, path: string) {
    const payload = await api.createLibrary(name, path);
    applyLibraries(payload);
    const created = payload.libraries.find((l) => l.id === payload.activeId)?.name ?? name;
    // 建库本身只是往配置里加一条（实测 24ms），耗时的从来是紧接着的整库首扫：
    // 4930 个 VPK、198 GB 的库冷缓存解析一次要三分钟。把扫描 await 在「创建」这一步，
    // 用户看到的就是一个转不动的「创建中…」，而且对话框的遮罩正好挡住库页的扫描进度条。
    // 所以这里只等建库，扫描交给库页——那边本来就有「正在扫描 x / y」和进度条。
    mods.value = [];
    firstLoad.value = true;
    toast.success(`已创建库「${created}」，正在扫描目录…`);
    void refresh(payload.activeId ?? undefined);
    return payload;
  }

  /**
   * 重命名库：只改显示名，目录和启用状态都不动。
   * 成功后`payload` 里带的是整张库表，直接覆盖本地那份，标题栏/首页一起更新。
   */
  async function renameLibrary(id: string, name: string) {
    const trimmed = name.trim();
    const target = libraries.value.find((l) => l.id === id);
    if (!trimmed || trimmed === target?.name) return false;
    try {
      const payload = await api.renameLibrary(id, trimmed);
      applyLibraries(payload);
      toast.success(`库已改名为「${trimmed}」`);
      return true;
    } catch (err) {
      toast.error(toMessage(err));
      return false;
    }
  }

  async function removeLibrary(id: string) {
    const target = libraries.value.find((l) => l.id === id);
    if (target?.kind === "game") {
      toast.error("游戏库不能移除");
      return;
    }
    try {
      const payload = await api.removeLibrary(id);
      applyLibraries(payload);
      toast.success(`已移除库「${target?.name ?? id}」（磁盘文件未删除）`);
      await refresh();
    } catch (err) {
      toast.error(toMessage(err));
    }
  }

  /**
   * 把一次启停的结果落到界面上。
   *
   * 刻意**不整库重扫**：默认排序是「启用优先 + 标题」，一重扫整张表就会跳 ——
   * 拨一个开关，行跑到顶上；批量启用更是把整个列表洗一遍。后端返回的
   * `enabled` / `disabled` 是按磁盘真实情况算出来的（文件在不在 addons、
   * addonlist 里是不是 "1"），所以直接照它改就够了。`revert` 是没成功的那几个
   * 该退回的状态 —— 界面不能比磁盘更乐观。
   */
  function applyToggleReport(report: ToggleReport, revert: boolean) {
    const mark = (file: string, on: boolean) => {
      const row = mods.value.find((m) => m.fileName === file);
      if (row) row.enabled = on;
    };
    for (const file of report.enabled) mark(file, true);
    for (const file of report.disabled) mark(file, false);
    for (const failure of report.failed) mark(failure.fileName, revert);
    // 多版本是一组：后端把同组的其余版本也一并处理了（报告里有名有姓），这里再
    // 按「整组」归一次口，列表那条不会出现「自己看着是禁用、旧版在游戏里跑着」
    syncVersionGroups();
  }

  /**
   * 同一基名的几份（含自己）。同名不同目录的拷贝也算进来——它们内容相同，
   * 整组归口时一起看才不会被当成两版。
   */
  function siblingsOf(mod: ModEntry): ModEntry[] {
    const base = vpkVersionBase(mod.fileName);
    return mods.value.filter((m) => vpkVersionBase(m.fileName) === base);
  }

  /**
   * 「启用时推给游戏的那一份」。
   *
   * 后端扫描时已经把选中结果写在 `activeVersion` 上（磁盘上真在跑的那份优先），
   * 这里只是把它解析成条目：选中文件被删了、或压根没选过，就回落到传进来这条。
   */
  function pickedOf(mod: ModEntry): ModEntry {
    const want = (mod.activeVersion ?? "").toLowerCase();
    if (!want) return mod;
    return siblingsOf(mod).find((m) => basename(m.fileName).toLowerCase() === want) ?? mod;
  }

  /**
   * 多版本归口：整组算不算在游戏里、选中的是哪一份。
   *
   * 口径和后端扫描**必须一致**（`addons::scan_with` 里那段）：任一份在 addons 里
   * 这组就算启用；选中的按「磁盘上真在跑的 > 上次记下的 > 当前版本 > 最新」定。
   * 启停不重扫整库，所以这里补一次，让列表那条立刻是实话。
   */
  function syncVersionGroups() {
    const groups = new Map<string, ModEntry[]>();
    for (const mod of mods.value) {
      const base = vpkVersionBase(mod.fileName);
      const bucket = groups.get(base);
      if (bucket) bucket.push(mod);
      else groups.set(base, [mod]);
    }
    for (const list of groups.values()) {
      if (list.length < 2) continue;
      // 同一个版本的两份拷贝不算多版本，它们本来就是一回事
      const distinct = new Set(list.map((m) => basename(m.fileName).toLowerCase()));
      if (distinct.size < 2) continue;
      const anyEnabled = list.some((m) => m.enabled);
      const byNewest = (a: ModEntry, b: ModEntry) => b.modifiedAt - a.modifiedAt;
      const live = list.filter((m) => m.enabled).sort(byNewest)[0];
      const remembered = list.find(
        (m) => basename(m.fileName).toLowerCase() === (m.activeVersion ?? "").toLowerCase(),
      );
      const current = list.find((m) => vpkVersionNo(m.fileName) === null);
      const newest = [...list].sort(byNewest)[0];
      // 顺序：已记下的 > 「在跑的」> 当前版本 > 最新。
      //
      // 记下的那个就是扫描时算出来的选中（磁盘上真在跑的那份优先），信息比这里能
      // 重算的准：`enabled` 是整组并集（任一份在跑这组就是 true），拿它反推「哪份
      // 在跑」只能取 mtime 最新，而最新那份恰恰可能是没在跑的那个。
      const picked = remembered ?? live ?? current ?? newest;
      const name = basename(picked.fileName).toLowerCase();
      for (const mod of list) {
        mod.enabled = anyEnabled;
        mod.activeVersion = name;
      }
    }
  }

  /**
   * 单个开关 = 把这一条装进游戏 / 从游戏里撤掉。
   *
   * 不再只是改一个标记：启用会按设置的方式把文件放进 addons（就位的跳过、失败回退
   * 复制），禁用会把 addons 里那份移进回收站；最后按库内顺序重写 addonlist。
   */
  async function toggle(mod: ModEntry) {
    if (busy.value[mod.fileName] || !activeId.value) return;
    const libraryId = activeId.value;
    const next = !mod.enabled;
    // 启用推的是「选中的那一份」，不是手上这条：多版本里选中旧版回退时，点列表上
    // 那一行（当前版本）也得把旧版推进去，否则等于白选
    const target = next ? pickedOf(mod) : mod;
    if (target.archive) {
      toast.warn(archiveWarning(target.archive));
      return;
    }

    // 启用才会真的往 addons 推文件。设置里的方式用不了时先让用户选这次怎么推，
    // 别等文件复制完才甩一条「已改用复制」——那等于替用户做了决定。
    let overrideMode: InstallMode | undefined;
    if (next && !isGameLibrary.value && hasGame.value) {
      let confirmed = false;
      busy.value = { ...busy.value, [target.fileName]: true };
      try {
        const choice = await chooseInstallMode(libraryId);
        if (choice.canceled) return;
        overrideMode = choice.mode;
        confirmed = true;
      } catch (err) {
        toast.error(toMessage(err));
        return;
      } finally {
        // 取消 / 出错要把转圈收掉；确认了就留着，交给下面正式的 try/finally
        if (!confirmed) {
          busy.value = { ...busy.value, [target.fileName]: false };
        }
      }
    }

    busy.value = { ...busy.value, [target.fileName]: true };
    mod.enabled = next; // 乐观更新，结果回来时按报告纠正
    try {
      const report = await api.setEnabledMany(libraryId, [target.fileName], next, overrideMode);
      applyToggleReport(report, !next);
      if (report.failed.length) {
        toast.error(report.failed[0].message);
      } else if (next && report.fallbackReason) {
        toast.success(`已启用「${displayTitle(mod)}」（${report.fallbackReason}，已改用复制）`);
      } else {
        toast.success(`已${next ? "启用" : "禁用"}「${displayTitle(mod)}」`);
      }
      if (report.addonlistOk === false) {
        toast.error(report.addonlistNote ?? "addonlist.txt 没写进去，游戏里的加载列表可能没变");
      }
    } catch (err) {
      mod.enabled = !next; // 整个请求都没成
      toast.error(toMessage(err));
    } finally {
      busy.value = { ...busy.value, [target.fileName]: false };
      toggleProgress.value = null;
    }
  }

  /**
   * 多版本里「选中」哪一份 —— 选中的就是启用时推给游戏的那一份。
   *
   * 两件事：把选择记进库内 `versions.json`（关着也能记住，下次启用照它推），
   * 这份 MOD 正启着的话顺手把游戏里那份换成它（同组只该有一份在跑）。
   * 只记选择不等于换版本：已经启用着却只改了记录，游戏里还是旧的那份，
   * 界面上「选中了」和「在跑」就分家了。
   */
  async function selectVersion(mod: ModEntry) {
    if (!activeId.value || busy.value[mod.fileName]) return;
    const libraryId = activeId.value;
    const name = basename(mod.fileName).toLowerCase();
    if ((mod.activeVersion ?? "").toLowerCase() === name) return; // 已经是它

    const group = siblingsOf(mod);
    const running = group.some((m) => m.enabled);
    // 换之前每人选的谁：取消推送方式时要退回来，不能退成「最新那份」
    const before = group.map((m) => m.activeVersion);
    busy.value = { ...busy.value, [mod.fileName]: true };
    try {
      const picked = await api.versionPick(libraryId, mod.fileName);
      for (const sibling of group) sibling.activeVersion = picked;
      if (!running) {
        // 这份 MOD 关着：只记选择，等下次启用时用它
        toast.success(`已选中这一版，启用「${displayTitle(mod)}」时推它进游戏`);
        return;
      }
      if (!isGameLibrary.value && hasGame.value) {
        // 换版本要真搬文件，方式不可用时仍让用户选一次（和单条启用同一套）
        const choice = await chooseInstallMode(libraryId);
        if (choice.canceled) {
          // 用户放弃换版本：圆点回到「游戏里实际在跑的那一份」，别留下一个
          // 看着选中、其实没生效的状态。先恢复成换之前的值——`versionPick` 那一步
          // 已经把 activeVersion 改成目标版了，直接重算会把「刚点的那个」当成事实。
          group.forEach((m, i) => (m.activeVersion = before[i]));
          syncVersionGroups();
          return;
        }
        const report = await api.setEnabledMany(libraryId, [mod.fileName], true, choice.mode);
        applyToggleReport(report, false);
        if (report.failed.length) {
          toast.error(report.failed[0].message);
        } else if (report.addonlistOk === false) {
          toast.error(report.addonlistNote ?? "addonlist.txt 没写进去，游戏里的加载列表可能没变");
        } else {
          toast.success(`已改用「${basename(mod.fileName)}」，同组的其它版本已从游戏里撤掉`);
        }
      } else {
        const report = await api.setEnabledMany(libraryId, [mod.fileName], true);
        applyToggleReport(report, false);
        if (report.failed.length) {
          toast.error(report.failed[0].message);
        } else {
          toast.success(`已改用「${basename(mod.fileName)}」，同组的其它版本已从游戏里撤掉`);
        }
      }
    } catch (err) {
      toast.error(toMessage(err));
    } finally {
      busy.value = { ...busy.value, [mod.fileName]: false };
      toggleProgress.value = null;
    }
  }

  /**
   * 批量启用 / 禁用（合集全开全关、勾选批量、整库批量都走这里）。
   *
   * 一次 IPC 交给后端整批处理：文件只搬一遍、addonlist 只重写一次 ——
   * 以前逐个发 N 次，每次都要把 addonlist 整份重写并备份一遍，勾 100 个就是 100 次。
   *
   * 界面上的状态**一次性**翻过去（不然合集行会在两百毫秒里连跳两三下），
   * 结果回来后再按真实情况把没成功的改回去。
   */
  async function setGroupEnabled(members: ModEntry[], enabled: boolean, scopeLabel = "合集内 ") {
    if (!activeId.value) return;
    const libraryId = activeId.value;
    // 启用推「选中的那一份」：多版本里选着旧版回退，整批开也得推旧版，否则
    // 一条条点是对的、批量一开又全变回新版。去重是因为几条可能指向同一份
    const resolved = members
      .filter((m) => m.enabled !== enabled)
      .map((m) => (enabled ? pickedOf(m) : m));
    const targets = resolved.filter(
      (m, index) => resolved.findIndex((x) => x.fileName === m.fileName) === index,
    );
    if (!targets.length) return;
    if (!hasGame.value) {
      toast.error("还没有设置游戏目录：启用 / 禁用要真的把文件放进游戏 addons，先到设置里选一次安装目录");
      return;
    }

    // 批量启用也一样：方式不可用时先问一次，整批用用户选的方式推，别逐条回退复制。
    let overrideMode: InstallMode | undefined;
    if (enabled && !isGameLibrary.value) {
      const waiting: Record<string, boolean> = {};
      for (const mod of targets) waiting[mod.fileName] = true;
      busy.value = { ...busy.value, ...waiting };
      let confirmed = false;
      try {
        const choice = await chooseInstallMode(libraryId);
        if (choice.canceled) return;
        overrideMode = choice.mode;
        confirmed = true;
      } catch (err) {
        toast.error(toMessage(err));
        return;
      } finally {
        if (!confirmed) {
          const cleared: Record<string, boolean> = {};
          for (const mod of targets) cleared[mod.fileName] = false;
          busy.value = { ...busy.value, ...cleared };
        }
      }
    }

    for (const mod of targets) {
      mod.enabled = enabled;
      const row = mods.value.find((m) => m.fileName === mod.fileName);
      if (row) row.enabled = enabled;
    }
    const pending: Record<string, boolean> = {};
    for (const mod of targets) pending[mod.fileName] = true;
    busy.value = { ...busy.value, ...pending };

    let done = 0;
    let failure: string | null = null;
    let fallback: string | null = null;
    try {
      const report = await api.setEnabledMany(
        libraryId,
        targets.map((mod) => mod.fileName),
        enabled,
        overrideMode,
      );
      applyToggleReport(report, !enabled);
      done = enabled ? report.enabled.length : report.disabled.length;
      fallback = report.fallbackReason;
      if (report.failed.length) {
        failure = `${report.failed.length} 个没成功：${report.failed[0].message}`;
      }
      if (report.addonlistOk === false) {
        toast.error(report.addonlistNote ?? "addonlist.txt 没写进去，游戏里的加载列表可能没变");
      }
    } catch (err) {
      // 整批都没成：界面全部退回原状态
      for (const mod of targets) {
        mod.enabled = !enabled;
        const row = mods.value.find((m) => m.fileName === mod.fileName);
        if (row) row.enabled = !enabled;
      }
      failure = toMessage(err);
    }

    const cleared: Record<string, boolean> = {};
    for (const mod of targets) cleared[mod.fileName] = false;
    busy.value = { ...busy.value, ...cleared };
    toggleProgress.value = null;

    if (failure) toast.error(failure);
    if (done) {
      const extra = fallback ? `（${fallback}，已改用复制）` : "";
      toast.success(`已${enabled ? "启用" : "禁用"}${scopeLabel}${done} 个文件${extra}`);
    }
  }

  async function installToGame(mod: ModEntry) {
    if (!activeId.value) return;
    if (isGameLibrary.value) {
      toast.error("这个 mod 已经在游戏库里了");
      return;
    }
    busy.value = { ...busy.value, [mod.fileName]: true };
    try {
      const result = await api.installToGame(activeId.value, mod.fileName);
      const how =
        result.mode === "hardlink" ? "硬链接" : result.mode === "symlink" ? "符号链接" : "复制";
      if (result.fallback) {
        toast.success(
          `已安装到游戏：${result.fileName}（${result.fallback}，已改用复制）`,
        );
      } else {
        toast.success(`已安装到游戏：${result.fileName}（${how}）`);
      }
    } catch (err) {
      toast.error(toMessage(err));
    } finally {
      busy.value = { ...busy.value, [mod.fileName]: false };
    }
  }

  async function detectGame() {
    try {
      const found = await api.detectGame();
      if (!found) {
        toast.error("没有自动找到游戏目录，请手动选择 Left 4 Dead 2 的安装根目录");
        return null;
      }
      location.value = found;
      toast.success("已定位游戏目录");
      const boot = await api.bootstrap();
      applySettings(boot.settings);
      await refresh(activeId.value ?? undefined);
      return found;
    } catch (err) {
      toast.error(toMessage(err));
      return null;
    }
  }

  async function setGameDir(dir: string) {
    try {
      const found = await api.setGameDir(dir);
      location.value = found;
      toast.success("游戏目录已更新");
      const boot = await api.bootstrap();
      applySettings(boot.settings);
      await refresh();
      return found;
    } catch (err) {
      toast.error(toMessage(err));
      return null;
    }
  }

  async function reveal(fileName: string) {
    if (!activeId.value) return;
    try {
      await api.reveal(activeId.value, fileName);
    } catch (err) {
      toast.error(toMessage(err));
    }
  }

  /**
   * 删完 MOD 之后，把「一个成员都不剩」的合集从界面上摘掉。
   *
   * 后端删文件时已经 `groups.forget()`，空合集在 `groups.json` 里当场解散；但这个
   * 命令只回新的 MOD 列表，不带上合集。不在这里同步的话，界面会一直挂着那行
   * 「0 个文件」的空合集（删光整库最明显），要等下次刷新才消失。
   *
   * 只摘「删完之后真没成员」的：分包地图少一个 Part 时合集还有别的文件，得留着。
   * 除了这批刚删掉的文件，`remaining` 里查不到的成员也算没了（可能在资源管理器里
   * 被手动删掉），一并算作空。
   */
  function pruneEmptyGroups(gone: string[], remaining: ModEntry[]) {
    if (!groups.value.length) return;
    const dropped = new Set(gone.map(fileKey));
    const alive = new Set(remaining.map((m) => fileKey(m.fileName)));
    groups.value = groups.value.filter((group) =>
      group.members.some((file) => {
        const k = fileKey(file);
        return !dropped.has(k) && alive.has(k);
      }),
    );
  }

  /** 删除 MOD：文件移入回收站，并刷新列表。返回是否成功。 */
  async function deleteMod(mod: ModEntry): Promise<boolean> {
    if (!activeId.value) return false;
    const libraryId = activeId.value;
    const fileName = mod.fileName;
    try {
      const next = await api.deleteMod(libraryId, fileName);
      mods.value = next;
      pruneEmptyGroups([fileName], next);
      // 以盘上的 groups.json 为准再对齐一次：删掉的这个文件可能同时牵动
      // 好几个合集（历史数据里一个文件挂两个合集的情况）逐个 prune 容易漏
      void loadGroups(libraryId);
      toast.success(`已删除「${(mod.customTitle ?? mod.workshopTitle ?? mod.title).trim() || fileName}」，文件已移入回收站`);
      return true;
    } catch (err) {
      toast.error(`删除失败：${toMessage(err)}`);
      return false;
    }
  }

  /**
   * 批量删除：`permanent` 为真是彻底删除（不进回收站，找不回来）。
   *
   * 能删的先删掉，删不掉的把原因带回去给调用方提示——不因为一个失败就把整批白删。
   */
  async function deleteMods(
    files: string[],
    permanent: boolean,
  ): Promise<{ deleted: number; failed: string[] } | null> {
    if (!activeId.value || !files.length) return null;
    const libraryId = activeId.value;
    try {
      const res = await api.deleteMods(libraryId, files, permanent);
      mods.value = res.mods;
      pruneEmptyGroups(files, res.mods);
      void loadGroups(libraryId);
      return { deleted: res.deleted, failed: res.failed };
    } catch (err) {
      toast.error(`删除失败：${toMessage(err)}`);
      return null;
    }
  }

  async function openAddonsDir() {
    try {
      const id = activeLibrary.value?.id;
      if (!id) {
        toast.error("还没有可用的库");
        return;
      }
      await api.openAddonsDir(id);
    } catch (err) {
      toast.error(toMessage(err));
    }
  }

  /**
   * 打开游戏自带的 addons。
   *
   * 「打开当前库」和「打开游戏的 addons」是两件事：当前库可能是自建库（在别的盘），
   * 而设置页那张卡写的是游戏安装目录，点开必须是游戏的 addons。
   *
   * 返回是否真的发出去了——调用方要靠它决定提示什么话（成功是静默的，
   * 界面上什么都不会发生，用户只会以为按钮坏了）。
   */
  async function openGameAddonsDir(): Promise<boolean> {
    try {
      await api.openGameAddonsDir();
      return true;
    } catch (err) {
      toast.error(toMessage(err));
      return false;
    }
  }

  async function setDownloadStrategy(strategy: DownloadStrategy) {
    try {
      const saved = await api.setDownloadStrategy(strategy);
      downloadStrategy.value = saved;
      if (settingsRef.value) {
        settingsRef.value = { ...settingsRef.value, downloadStrategy: saved };
      }
      toast.success(
        saved === "queue" ? "已改为小块队列（下完一块取下一块）" : "已改为按线程均分区间",
      );
      return saved;
    } catch (err) {
      toast.error(toMessage(err));
      return null;
    }
  }

  async function setDownloadBlock(mb: number) {
    try {
      const saved = await api.setDownloadBlock(mb);
      downloadBlockMb.value = saved;
      if (settingsRef.value) {
        settingsRef.value = { ...settingsRef.value, downloadBlockMb: saved };
      }
      toast.success(`小块大小已改为 ${saved} MB`);
      return saved;
    } catch (err) {
      toast.error(toMessage(err));
      return null;
    }
  }

  async function setDownloadThreads(threads: number) {
    try {
      const saved = await api.setDownloadThreads(threads);
      downloadThreads.value = saved;
      if (settingsRef.value) {
        settingsRef.value = { ...settingsRef.value, downloadThreads: saved };
      }
      toast.success(saved === 1 ? "已改为单线程下载" : `下载并发已设为 ${saved}`);
      return saved;
    } catch (err) {
      toast.error(toMessage(err));
      return null;
    }
  }

  /* ---------------- 作者名 ---------------- */

  /**
   * 把刚抓到的昵称写回列表里的那一条。
   *
   * 详情面板打开时才拿得到昵称，为这个再扫一遍库太重：直接改这一条，
   * 抽屉与表格立刻同步；下次扫描时后端缓存里已经有了。
   */
  function noteAuthor(fileName: string, name: string) {
    const trimmed = (name ?? "").trim();
    if (!trimmed) return;
    const target = mods.value.find((mod) => mod.fileName === fileName);
    if (target && !(target.author ?? "").trim()) target.author = trimmed;
  }

  /** 按工坊 id 回填：补齐任务一次会补好几条 */
  function noteAuthorById(id: string, name: string) {
    const trimmed = (name ?? "").trim();
    if (!trimmed) return;
    for (const mod of mods.value) {
      if (mod.workshopId === id && !(mod.author ?? "").trim()) mod.author = trimmed;
    }
  }

  /** 上次补作者的时间戳：一波没补完之前，别每次扫描都再打一遍网络 */
  let authorFillAt = 0;

  /**
   * 补一批没有昵称的工坊物品。
   *
   * 工坊下载来的 vpk 大多没有 addoninfo，昵称只能抓网页；后端有缓存 + 限流
   * （一次最多 12 个、抓到才入库）。抓到的直接改列表里那几条，不用等下次扫描。
   * 失败不提示：列表退回「不显示作者」，为这个弹红条太吵。
   */
  async function fillMissingAuthors() {
    // 和「补标题」同属启动后的自动补全：一条要抓一次工坊网页，几千个连着抓
    // 必然撞 429，所以共用一个开关，关掉就整条链路都不自动跑。
    if (!autoBackfillTitles.value) return;
    if (Date.now() - authorFillAt < 5 * 60_000) return;
    const ids = [
      ...new Set(
        mods.value
          .filter((mod) => mod.isWorkshop && !(mod.author ?? "").trim() && mod.workshopId)
          .map((mod) => mod.workshopId as string),
      ),
    ];
    if (!ids.length) return;
    authorFillAt = Date.now();
    try {
      const result = await api.authorsFill(ids);
      // 缓存按作者 SteamID64 建键，回写列表要用「这个作者是哪个物品的」
      for (const entry of result.filled) noteAuthorById(entry.workshopId, entry.name);
    } catch {
      // 网络不通就补不上，5 分钟后或下次启动再试
    }
  }

  /** 同时下载几条任务，改完对正在排队的任务立即生效 */
  async function setMaxConcurrentDownloads(count: number) {
    try {
      const saved = await api.setDownloadConcurrency(count);
      maxConcurrentDownloads.value = saved;
      if (settingsRef.value) {
        settingsRef.value = { ...settingsRef.value, maxConcurrentDownloads: saved };
      }
      toast.success(`同时下载任务数已设为 ${saved}`);
      return saved;
    } catch (err) {
      toast.error(toMessage(err));
      return null;
    }
  }

  /** 下载完成后是否做 VPK 内容校验 */
  async function setVerifyDownloads(enabled: boolean) {
    try {
      const saved = await api.setDownloadVerify(enabled);
      verifyDownloads.value = saved;
      if (settingsRef.value) {
        settingsRef.value = { ...settingsRef.value, verifyDownloads: saved };
      }
      toast.success(saved ? "已开启下载后校验" : "已关闭下载后校验");
      return saved;
    } catch (err) {
      toast.error(toMessage(err));
      return null;
    }
  }

  /**
   * 下载出口四档。
   *
   * 只作用于拉取 MOD 文件的 `cdn.steamusercontent.com` 链路：
   * * `follow` —— 跟随网络设置（Steam 浏览加速开启且运行中 → Steam 浏览加速；不可用 → HTTP 代理 → 直连）
   * * `direct` —— 直连，既不套代理也不走 Steam 浏览加速
   * * `proxy`  —— 固定走「网络设置」里保存的 HTTP 代理地址（不经过 Steam 浏览加速）
   * * `cdn`    —— IP 优选，直连并把 CDN 域名钉到测速最快的节点（自动打开 IP 优选开关）
   *
   * 接口、工坊页、列表、更新等控制面链路不看这一项，始终跟随「网络设置」。
   */
  const egressMode = computed<EgressMode>(() => downloadEgress.value);

  /**
   * 切换下载出口。正在下载的任务下一块就换出口，排队中的任务卡片立刻变。
   *
   * **先把界面切过去，再等后端确认**：写一次配置虽然只有几十毫秒，但界面要是等
   * 它回来才动，点下去到滑块起步之间就是一段什么都不发生的空窗，紧接着图标、
   * 文字颜色、滑块一起变——看着就是「闪一下」。失败时回滚，滑块滑回原处。
   */
  async function setEgress(mode: EgressMode) {
    const prev: EgressMode = egressMode.value;
    if (mode === prev) return prev;
    downloadEgress.value = mode;
    try {
      const saved = (await api.setDownloadEgress(mode)) as EgressMode;
      // 后端有自己的判定（旧值兼容等），照它说的再校准一次
      downloadEgress.value =
        saved === "follow" || saved === "direct" || saved === "proxy" || saved === "cdn"
          ? saved
          : prev;
      if (downloadEgress.value === "cdn") ipOptimize.value = true;
      if (settingsRef.value) {
        settingsRef.value = {
          ...settingsRef.value,
          downloadEgress: downloadEgress.value,
          downloadViaProxy: downloadEgress.value === "follow" || downloadEgress.value === "proxy",
          downloadCdnOptimize: downloadEgress.value === "cdn",
          ipOptimize: ipOptimize.value,
        };
      }
      toast.success(
        downloadEgress.value === "cdn"
          ? "下载出口：IP 优选（钉最快的 CDN 节点）"
          : downloadEgress.value === "direct"
            ? "下载出口：直连（不走代理与 Steam 浏览加速）"
            : downloadEgress.value === "proxy"
              ? "下载出口：代理（固定走已保存的 HTTP 代理地址）"
              : "下载出口：跟随网络设置",
      );
      return downloadEgress.value;
    } catch (err) {
      downloadEgress.value = prev;
      toast.error(toMessage(err));
      return null;
    }
  }

  /** 旧版兼容：下载是否走代理 —— 打开 = 跟随网络设置，关掉 = 直连 */
  async function setDownloadProxy(enabled: boolean) {
    await setEgress(enabled ? "follow" : "direct");
  }

  /** 旧版兼容：CDN 节点优选开关 —— 打开 = IP 优选出口，关掉 = 跟随网络设置 */
  async function setDownloadCdnOptimize(enabled: boolean) {
    await setEgress(enabled ? "cdn" : "follow");
  }

  /**
   * 节流模式开关。
   *
   * 只影响「新任务进队」时的确认弹窗，不会暂停已经在跑的任务。
   */
  async function setMeteredGuard(enabled: boolean) {
    try {
      const saved = await api.setMeteredGuard(enabled);
      meteredGuard.value = saved;
      if (settingsRef.value) {
        settingsRef.value = { ...settingsRef.value, meteredGuard: saved };
      }
      toast.success(
        saved
          ? "已开启节流模式：计费网络下下载前会先确认"
          : "已关闭节流模式，下载不再提示计费网络",
      );
      return saved;
    } catch (err) {
      toast.error(toMessage(err));
      return null;
    }
  }

  /** 下载任务状态提醒（桌面右下角） */
  async function setAutoBackfill(enabled: boolean) {
    try {
      const saved = await api.setAutoBackfill(enabled);
      autoBackfillTitles.value = saved;
      if (settingsRef.value) {
        settingsRef.value = { ...settingsRef.value, autoBackfillTitles: saved };
      }
      toast.success(
        saved ? "已开启：启动时自动补全工坊标题与标签" : "已关闭，并中止当前补全任务",
      );
      return saved;
    } catch (err) {
      toast.error(toMessage(err));
      return null;
    }
  }

  async function setNotifications(enabled: boolean) {
    try {
      const saved = await api.setNotifications(enabled);
      notifications.value = saved;
      if (settingsRef.value) {
        settingsRef.value = { ...settingsRef.value, notifications: saved };
      }
      toast.success(saved ? "已开启下载提醒" : "已关闭下载提醒");
      return saved;
    } catch (err) {
      toast.error(toMessage(err));
      return null;
    }
  }

  /**
   * 「下载完成后自动启用」开关。
   *
   * 触发点在后台：每条任务落盘成功后，把**它自己的**文件按手动勾选那条路启用，
   * 库里其它禁用的 MOD 不动。界面这边只负责存，不参与判定——窗口收进托盘时
   * 下载照样要能生效。
   */
  async function setAutoEnableAfterDownload(enabled: boolean) {
    try {
      const saved = await api.setAutoEnableAfterDownload(enabled);
      autoEnableAfterDownload.value = saved;
      if (settingsRef.value) {
        settingsRef.value = { ...settingsRef.value, autoEnableAfterDownload: saved };
      }
      toast.success(
        saved ? "已开启：下载完成后自动启用 MOD" : "已关闭：下载完成后不再自动启用",
      );
      return saved;
    } catch (err) {
      toast.error(toMessage(err));
      return null;
    }
  }

  /**
   * 「下载 / 更新 MOD 时保留旧版本」开关。
   *
   * 检查更新和手动下载共用这一条规则：开启时旧版改名为 `<id>_v1.vpk` 留档，
   * 关闭时新版直接覆盖旧版；已经排队的任务不回头改。
   */
  async function setKeepOldVersionOnUpdate(enabled: boolean) {
    try {
      const saved = await api.setKeepOldVersionOnUpdate(enabled);
      keepOldVersionOnUpdate.value = saved;
      if (settingsRef.value) {
        settingsRef.value = { ...settingsRef.value, keepOldVersionOnUpdate: saved };
      }
      toast.success(
        saved
          ? "已开启：下载 / 更新 MOD 时保留旧版本"
          : "已关闭：下载 / 更新 MOD 时直接覆盖旧版本",
      );
      return saved;
    } catch (err) {
      toast.error(toMessage(err));
      return null;
    }
  }

  /** 标题栏上的帧率读数；纯诊断，不弹 toast（开关本身就是反馈） */
  async function setShowFps(enabled: boolean) {
    try {
      const saved = await api.setFpsMeter(enabled);
      showFps.value = saved;
      if (settingsRef.value) {
        settingsRef.value = { ...settingsRef.value, showFps: saved };
      }
      return saved;
    } catch (err) {
      toast.error(toMessage(err));
      return null;
    }
  }

  /** 保存加载顺序时是否把 addonlist.txt 锁成只读 */
  async function setAddonlistLock(enabled: boolean) {
    try {
      const saved = await api.setAddonlistLock(activeId.value, enabled);
      addonlistLock.value = saved;
      if (settingsRef.value) {
        settingsRef.value = { ...settingsRef.value, addonlistLock: saved };
      }
      toast.success(
        saved
          ? "addonlist.txt 已设为只读，游戏不会再改回去"
          : "已解除只读，游戏可以自己改 addonlist.txt 了",
      );
      return saved;
    } catch (err) {
      toast.error(toMessage(err));
      return null;
    }
  }

  /** 搜服务器是否经代理出去 */
  async function setServerViaProxy(enabled: boolean) {
    try {
      const saved = await api.setServerViaProxy(enabled);
      serverViaProxy.value = saved;
      if (settingsRef.value) {
        settingsRef.value = { ...settingsRef.value, serverViaProxy: saved };
      }
      toast.success(saved ? "搜服务器改走代理" : "搜服务器改直连");
      return saved;
    } catch (err) {
      toast.error(toMessage(err));
      return null;
    }
  }

  /** 「安装到游戏」用复制 / 硬链接 / 符号链接 */
  async function setInstallMode(mode: InstallMode) {
    try {
      const saved = await api.setInstallMode(mode);
      installMode.value = saved;
      if (settingsRef.value) {
        settingsRef.value = { ...settingsRef.value, installMode: saved };
      }
      const label =
        saved === "hardlink" ? "硬链接" : saved === "symlink" ? "符号链接" : "复制";
      toast.success(`安装方式已改为${label}`);
      return saved;
    } catch (err) {
      toast.error(toMessage(err));
      return null;
    }
  }

  async function setProxy(value: string) {
    try {
      const saved = await api.setProxy(value.trim());
      proxy.value = saved;
      // 地址里若自带 user:pass@，后端会把它拆进两个字段，这里跟着刷一下
      const fresh = await api.settings();
      proxyMode.value = fresh.proxyMode ?? (saved ? "http" : "none");
      steamAccel.value = fresh.steamAccel ?? false;
      ipOptimize.value = fresh.ipOptimize ?? ipOptimize.value;
      proxyUsername.value = fresh.proxyUsername ?? null;
      proxyPassword.value = fresh.proxyPassword ?? null;
      if (settingsRef.value) settingsRef.value = fresh;
      toast.success(saved ? "全局代理：HTTP 代理已启用" : "全局代理已切换为无代理（直连）");
      return saved;
    } catch (err) {
      toast.error(toMessage(err));
      return null;
    }
  }

  /** 切换全局代理（无代理 / HTTP 代理）；后端返回整份配置，一次同步 proxyMode / proxy 等字段 */
  async function setProxyMode(mode: ProxyMode) {
    try {
      const fresh = await api.setProxyMode(mode);
      proxyMode.value = fresh.proxyMode ?? mode;
      proxy.value = fresh.proxy ?? null;
      proxyUsername.value = fresh.proxyUsername ?? null;
      proxyPassword.value = fresh.proxyPassword ?? null;
      steamAccel.value = fresh.steamAccel ?? false;
      ipOptimize.value = fresh.ipOptimize ?? ipOptimize.value;
      if (settingsRef.value) settingsRef.value = fresh;
      const label = mode === "http" ? "HTTP 代理" : "无代理（直连）";
      toast.success(`全局代理已切换为${label}`);
      return fresh;
    } catch (err) {
      toast.error(toMessage(err));
      return null;
    }
  }

  /** 开启 / 关闭 Steam 浏览加速（与全局代理相互独立）；返回整份新配置 */
  async function setSteamAccel(enabled: boolean) {
    try {
      const fresh = await api.setSteamAccel(enabled);
      proxyMode.value = fresh.proxyMode ?? "none";
      proxy.value = fresh.proxy ?? null;
      proxyUsername.value = fresh.proxyUsername ?? null;
      proxyPassword.value = fresh.proxyPassword ?? null;
      steamAccel.value = fresh.steamAccel ?? enabled;
      ipOptimize.value = fresh.ipOptimize ?? ipOptimize.value;
      if (settingsRef.value) settingsRef.value = fresh;
      toast.success(
        enabled ? "Steam 浏览加速已开启（自动启用 IP 优选并获取 IP）" : "Steam 浏览加速已关闭",
      );
      return fresh;
    } catch (err) {
      toast.error(toMessage(err));
      return null;
    }
  }

  /** 开启 / 关闭 IP 优选独立开关；后端返回整份新配置（含级联的 steamAccel / downloadEgress） */
  async function setIpOptimize(enabled: boolean) {
    try {
      const fresh = await api.setIpOptimize(enabled);
      proxyMode.value = fresh.proxyMode ?? proxyMode.value;
      proxy.value = fresh.proxy ?? proxy.value;
      proxyUsername.value = fresh.proxyUsername ?? null;
      proxyPassword.value = fresh.proxyPassword ?? null;
      steamAccel.value = fresh.steamAccel ?? false;
      ipOptimize.value = fresh.ipOptimize ?? enabled;
      downloadEgress.value = fresh.downloadEgress ?? downloadEgress.value;
      if (settingsRef.value) settingsRef.value = fresh;
      toast.success(
        enabled
          ? "已开启 IP 优选（自动测速并维护节点）"
          : "已关闭 IP 优选（Steam 浏览加速一并关闭）",
      );
      return fresh;
    } catch (err) {
      toast.error(toMessage(err));
      return null;
    }
  }

  /**
   * 选择访问模式；后端返回整份配置，一次同步 Key / 模式 / 首启标记。
   * 首启弹窗与设置页共用，模式切换本身不联网验 Key（那是「验证密钥」的事）。
   */
  async function setRequestMode(mode: RequestMode, key: string | null) {
    try {
      const fresh = await api.setRequestMode(mode, key);
      applySettings(fresh);
      steamApiKey.value = fresh.steamApiKey ?? null;
      toast.success(
        mode === REQUEST_MODE_ANONYMOUS
          ? "已切到匿名模式，工坊与服务器走内置中转"
          : "已切到 API 模式，相关请求都会带上这把 Key",
      );
      return fresh;
    } catch (err) {
      toast.error(toMessage(err));
      return null;
    }
  }

  /** 保存 / 清除 Steam Web API Key；只回传「有没有配」，key 本身不回显到日志 */
  async function setSteamKey(key: string) {
    try {
      const configured = await api.setSteamKey(key);
      const fresh = await api.settings();
      // 清空 Key 时后端会把模式切回匿名，这里一起同步，别让界面停在旧模式
      applySettings(fresh);
      steamApiKey.value = fresh.steamApiKey ?? null;
      toast.success(configured ? "Steam Key 已保存，相关请求都会带上它" : "已清除 Steam Key，切回匿名模式");
      return configured;
    } catch (err) {
      toast.error(toMessage(err));
      return null;
    }
  }

  /** 真打一次官方接口验 key；传 null 表示验已保存的那把 */
  async function verifySteamKey(key: string | null) {
    return api.verifySteamKey(key);
  }

  /**
   * 保存 / 清除工坊浏览中转地址。
   * @deprecated 访问模式已统一到「匿名 / API」，中转地址不再单独暴露；仅兼容旧调用。
   */
  async function setWorkshopRelay(value: string) {
    try {
      const saved = await api.setWorkshopRelay(value.trim());
      workshopRelay.value = saved;
      if (settingsRef.value) {
        settingsRef.value = { ...settingsRef.value, workshopRelay: saved };
      }
      toast.success(saved ? "中转地址已保存，工坊浏览改走中转" : "已清除中转地址，改为直连 Steam");
      return saved;
    } catch (err) {
      toast.error(toMessage(err));
      return null;
    }
  }

  /** 保存代理的账号密码；用户名清空即取消认证 */
  async function setProxyAuth(username: string, password: string) {
    try {
      const enabled = await api.setProxyAuth(
        username.trim() || null,
        password || null,
      );
      proxyUsername.value = enabled ? username.trim() : null;
      proxyPassword.value = enabled ? password : null;
      if (settingsRef.value) {
        settingsRef.value = {
          ...settingsRef.value,
          proxyUsername: proxyUsername.value,
          proxyPassword: proxyPassword.value,
        };
      }
      toast.success(enabled ? "代理账号已保存" : "已取消代理认证");
      return enabled;
    } catch (err) {
      toast.error(toMessage(err));
      return null;
    }
  }

  /**
   * 「设置 → 网络测试」：七条链路一次探完。
   *
   * 失败了不弹 toast —— 这一页本身就是用来看失败的，弹一个「测试失败」
   * 只是把同一条信息说两遍，还盖住刚画出来的行。调用方自己决定怎么显示。
   */
  async function netCheck() {
    return api.netCheck();
  }

  /**
   * 开关调试模式。后端会顺手把日志窗口打开 / 关掉，
   * 这里只负责同步界面状态和命令追踪开关。
   */
  async function setDebugMode(on: boolean) {
    try {
      const saved = await api.setDebugMode(on);
      debugMode.value = saved;
      setDebugTrace(saved);
      if (settingsRef.value) settingsRef.value = { ...settingsRef.value, debugMode: saved };
      toast.success(saved ? "调试模式已开启，日志窗口已打开" : "调试模式已关闭");
      return saved;
    } catch (err) {
      toast.error(toMessage(err));
      return false;
    }
  }

  /**
   * 改日志窗口的快捷键。
   *
   * 校验交给后端（它会把写法规范化），这里只同步界面状态；
   * 输入不合法时后端报错，toast 里已经带上正确示例。
   */
  async function setDebugShortcut(raw: string) {
    try {
      const saved = await api.setDebugShortcut(raw);
      debugShortcut.value = saved;
      if (settingsRef.value) settingsRef.value = { ...settingsRef.value, debugShortcut: saved };
      toast.success(`调试窗口快捷键已改为 ${saved}`);
      return saved;
    } catch (err) {
      toast.error(toMessage(err));
      return null;
    }
  }

  /**
   * 保存游戏启动参数。输入框是防抖自动保存的，成功时**不弹 toast**——
   * 每敲几个字弹一次太吵；失败必须报出来，否则用户以为早就存下了。
   */
  async function setLaunchOptions(raw: string) {
    try {
      const saved = await api.setLaunchOptions(raw);
      launchOptions.value = saved.launchOptions;
      if (settingsRef.value) {
        settingsRef.value = { ...settingsRef.value, launchOptions: saved.launchOptions };
      }
      return saved.launchOptions;
    } catch (err) {
      toast.error(toMessage(err));
      return null;
    }
  }

  /**
   * 用户直接点日志窗口的 X 关掉时，后端会把设置改回 false 并广播这个事件，
   * 主界面的开关要跟着回到关闭状态，不然会显示成「运行中」但其实没窗口。
   */
  function watchDebugWindow() {
    if (!IS_TAURI) return;
    void listen<boolean>("debug://mode", (event) => {
      debugMode.value = event.payload;
      setDebugTrace(event.payload);
      if (settingsRef.value) {
        settingsRef.value = { ...settingsRef.value, debugMode: event.payload };
      }
    }).catch(() => {
      /* 拿不到事件不影响主流程 */
    });
  }

  /**
   * 后台「下载完成自动启用」的结果。
   *
   * 不走整库重扫：几千个 MOD 扫一遍要好几秒，而这件事只改几个文件的启用位。
   * 只认当前库，别的库的事件直接丢掉（切过去时会重新扫）。
   */
  function watchAutoEnabled() {
    if (!IS_TAURI) return;
    void listen<{ libraryId: string; files: string[] }>(
      "library://auto-enabled",
      (event) => {
        const { libraryId, files } = event.payload;
        if (activeId.value && libraryId !== activeId.value) return;
        const changed = new Set(
          files.map((f) => f.replace(/\\/g, "/").toLowerCase()),
        );
        if (!changed.size) return;
        mods.value = mods.value.map((m) =>
          !m.enabled && changed.has(m.fileName.replace(/\\/g, "/").toLowerCase())
            ? { ...m, enabled: true }
            : m,
        );
      },
    ).catch(() => {
      /* 拿不到事件只少一次即时更新，下次重扫照样是对的 */
    });
  }

  /**
   * 启用 / 禁用的进度。自建库的一次开关是在搬文件，批量更是要几分钟，
   * 没有数字反馈就只能看着转圈猜。
   */
  function watchToggleProgress() {
    if (!IS_TAURI) return;
    void listen<{ done: number; total: number; bytesDone: number; bytesTotal: number }>(
      "mods://toggle",
      (event) => {
        const { done, total, bytesDone, bytesTotal } = event.payload;
        toggleProgress.value = { done, total, bytesDone, bytesTotal };
        if (total > 0 && done >= total) toggleProgress.value = null;
      },
    ).catch(() => {
      /* 事件通道不可用不影响开关本身 */
    });
  }

  /**
   * 扫描进度：大库（几千个 MOD）首次扫描要十几秒，只有一句「扫描中…」会被
   * 当成卡死。后端每 1% 报一次，这里只留最新一条。
   */
  function watchScanProgress() {
    if (!IS_TAURI) return;
    void listen<{ libraryId: string; done: number; total: number }>(
      "scan://progress",
      (event) => {
        // 切了库就把别的库的进度丢掉，别在 A 库头上画 B 库的进度条
        if (activeId.value && event.payload.libraryId !== activeId.value) return;
        scanProgress.value = { done: event.payload.done, total: event.payload.total };
      },
    ).catch(() => {
      /* 事件通道不可用不影响扫描本身 */
    });
  }

  async function openLibrary(id: string) {
    try {
      await api.openLibrary(id);
    } catch (err) {
      toast.error(toMessage(err));
    }
  }

  async function openPath(path: string) {
    try {
      await api.openPath(path);
    } catch (err) {
      toast.error(toMessage(err));
    }
  }

  /** 定位文件：资源管理器里选中它；文件还没生成时退回所在目录并说明一句 */
  async function revealPath(path: string) {
    try {
      const found = await api.revealPath(path);
      if (!found) toast.info("这个文件还没生成，已打开它所在的目录");
    } catch (err) {
      toast.error(toMessage(err));
    }
  }

  /** 与后端一致的比对键：正斜杠 + 小写 */
  function fileKey(fileName: string): string {
    return fileName.replace(/\\/g, "/").toLowerCase();
  }

  /* ---------------- 库内「合集」（几个 VPK 合起来才算一个 MOD） ---------------- */

  /**
   * 合集是「必须一起用」的整体，不是分类标签：成员会从根列表里摘走，
   * 只在合集行展开后的明细里出现（仍然可单独启停、单独进清单）。
   */
  async function loadGroups(libraryId?: string | null) {
    try {
      applyGroups(await api.groupsLoad(libraryId ?? activeId.value));
    } catch {
      // 读不到就当没有合集，别让库列表跟着报错
      groups.value = [];
    }
  }

  function applyGroups(next: GroupsFile) {
    groups.value = next.groups;
  }

  /** 某个 MOD 属于哪个合集；null = 没归合集 */
  function groupIdOf(fileName: string): string | null {
    const k = fileKey(fileName);
    for (const group of groups.value) {
      if (group.members.some((m) => fileKey(m) === k)) return group.id;
    }
    return null;
  }

  /** 建合集；`files` 里已在别的合集的会被后端自动摘走 */
  async function createGroup(
    name: string,
    files: string[],
    opts?: { source?: "workshop" | "manual"; collectionId?: string | null },
  ): Promise<ModGroup | null> {
    try {
      const next = await api.groupCreate(activeId.value, name, files, opts);
      applyGroups(next);
      const created = next.groups[next.groups.length - 1] ?? null;
      toast.success(`已建合集「${name.trim()}」· ${files.length} 个文件`);
      return created;
    } catch (err) {
      toast.error(toMessage(err));
      return null;
    }
  }

  async function renameGroup(id: string, name: string) {
    try {
      applyGroups(await api.groupRename(activeId.value, id, name));
      return true;
    } catch (err) {
      toast.error(toMessage(err));
      return false;
    }
  }

  async function deleteGroup(id: string) {
    try {
      applyGroups(await api.groupDelete(activeId.value, id));
      toast.success("合集已解散，里面的 MOD 恢复独立（文件没动）");
      return true;
    } catch (err) {
      toast.error(toMessage(err));
      return false;
    }
  }

  /** 把一批 MOD 加进合集；返回真正的增量 */
  async function addToGroup(id: string, files: string[]) {
    if (!files.length) return 0;
    // 一个 MOD 只能属于一个合集：只要选中项里有一个已经在别的合集里就挡住，
    // 不能让人把原合集拆残（后端同样会拒，这里只是先给一句人话）。
    const norm = (f: string) => f.replace(/\\/g, "/").toLowerCase();
    const picked = new Set(files.map(norm));
    const already = new Set((groups.value.find((g) => g.id === id)?.members ?? []).map(norm));
    const clashes = groups.value
      .filter((g) => g.id !== id)
      .map((g) => ({
        name: g.name,
        hits: g.members.filter((m) => picked.has(norm(m)) && !already.has(norm(m))).length,
      }))
      .filter((c) => c.hits > 0);
    if (clashes.length) {
      const total = clashes.reduce((n, c) => n + c.hits, 0);
      const names = clashes.map((c) => `「${c.name}」`).join("、");
      toast.error(
        `${total} 个 MOD 已经在 ${names} 里；先从原合集里移出来，再单独加进来`,
      );
      return 0;
    }
    try {
      const next = await api.groupAddMembers(activeId.value, id, files);
      applyGroups(next);
      const name = groups.value.find((g) => g.id === id)?.name ?? "合集";
      toast.success(`已把 ${files.length} 个 MOD 加入「${name}」`);
      return files.length;
    } catch (err) {
      toast.error(toMessage(err));
      return 0;
    }
  }

  async function removeFromGroup(id: string, files: string[]) {
    try {
      applyGroups(await api.groupRemoveMembers(activeId.value, id, files));
      return true;
    } catch (err) {
      toast.error(toMessage(err));
      return false;
    }
  }

  async function setGroupMembers(id: string, files: string[]) {
    try {
      applyGroups(await api.groupSetMembers(activeId.value, id, files));
      return true;
    } catch (err) {
      toast.error(toMessage(err));
      return false;
    }
  }

  /**
   * 补算 sha1（拿到的同时写进各自 meta.json 的缓存）。
   *
   * 只在需要展示时才调：读整份 VPK 算哈希，全库扫描时做会从几百毫秒变成几秒。
   * `force = true` 供「重算 sha1」按钮用：跳过缓存、真读整份文件再回写。
   */
  async function sha1Of(files: string[], force = false): Promise<Record<string, string>> {
    if (!files.length) return {};
    try {
      const rows = await api.modsSha1(activeId.value, files, force);
      const map: Record<string, string> = {};
      for (const row of rows) {
        if (row.sha1) map[row.file] = row.sha1;
      }
      // 顺手补到内存里，省得再算一遍
      for (const mod of mods.value) {
        const hash = map[mod.fileName];
        if (hash) mod.sha1 = hash;
      }
      return map;
    } catch {
      return {};
    }
  }

  async function refreshLibraries() {
    try {
      const payload = await api.libraries();
      applyLibraries(payload);
    } catch (err) {
      toast.error(toMessage(err));
    }
  }

  /** 保存界面偏好（标签语言 / 标签来源 / 正文语言 / 服务器区域 / 服务器分页大小） */
  async function saveUiPrefs(patch: {
    tagLang?: "zh" | "en";
    tagSource?: "workshop" | "content";
    modTextLang?: "zh" | "original";
    serverRegion?: string;
    serverFilters?: ServerFilters;
    serverPageSize?: number;
    startView?: string;
    bulkConfirmThreshold?: number;
    experimentalFeatures?: boolean;
  }) {
    try {
      const saved = await api.setUiPrefs(patch);
      applySettings(saved);
      return saved;
    } catch (err) {
      toast.error(toMessage(err));
      return null;
    }
  }

  /**
   * 点主窗口关闭按钮的行为。
   *
   * 只落配置：点 X 之后的判定在 Rust 侧（`tray::on_main_close`），点 X 和托盘菜单的
   * 「退出」共用同一段逻辑，还带「有下载没跑完先问一句」。
   */
  async function setCloseBehavior(next: CloseBehavior) {
    try {
      const saved = await api.setCloseBehavior(next);
      applySettings(saved);
      return saved;
    } catch (err) {
      toast.error(toMessage(err));
      return null;
    }
  }

  /** 改自定义名称；传空字符串恢复原始名称 */
  async function rename(mod: ModEntry, title: string | null) {
    if (!activeId.value) return false;
    try {
      const saved = await api.renameMod(activeId.value, mod.fileName, title);
      const target = mods.value.find((m) => m.fileName === mod.fileName);
      if (target) target.customTitle = saved;
      toast.success(saved ? `已重命名为「${saved}」` : "已恢复原始名称");
      return true;
    } catch (err) {
      toast.error(toMessage(err));
      return false;
    }
  }

  /** 后端确认顺序后，把新的 rank 写回本地列表（省一次全量重扫） */
  function appliedRanks(order: string[]) {
    order.forEach((name, index) => {
      const target = mods.value.find((m) => m.fileName === name);
      if (target) target.priorityRank = index;
    });
  }

  /** 保存加载优先级顺序（数组靠前 = 优先级高） */
  async function reorder(order: string[]) {
    if (!activeId.value) return false;
    try {
      const applied = await api.reorderMods(activeId.value, order);
      appliedRanks(applied);
      return true;
    } catch (err) {
      toast.error(toMessage(err));
      return false;
    }
  }

  /**
   * 「保存加载顺序」：把当前顺序写进游戏库的 `addonlist.txt`，
   * 并按设置把它设成只读——游戏退出时会重写这个文件，不锁顺序就白调了。
   */
  async function saveOrder(order: string[]) {
    if (!activeId.value) return null;
    try {
      const result = await api.saveOrder(activeId.value, order);
      appliedRanks(order);
      const where = result.path ? " addonlist.txt" : "库内顺序";
      if (result.locked) {
        toast.success(`已写入${where}（${result.count} 条），并设为只读，游戏不会再覆盖`);
      } else {
        toast.success(`已写入${where}（${result.count} 条）`);
      }
      return result;
    } catch (err) {
      toast.error(toMessage(err));
      return null;
    }
  }

  /** 重新拆包分析 */
  async function analyze(mod: ModEntry) {
    if (!activeId.value) return null;
    try {
      const analysis = await api.analyze(activeId.value, mod.fileName);
      const target = mods.value.find((m) => m.fileName === mod.fileName);
      if (target) target.analysis = analysis;
      return analysis;
    } catch (err) {
      toast.error(toMessage(err));
      return null;
    }
  }

  async function setTagFilter(tags: string[]) {
    tagFilter.value = tags;
  }

  function isBusy(fileName: string) {
    return !!busy.value[fileName];
  }

  return {
    // state
    mods,
    libraryMods,
    visibleMods,
    location,
    settings: settingsRef,
    libraries,
    modLibraries,
    hasLibrary,
    activeId,
    activeLibrary,
    isGameLibrary,
    downloadThreads,
    downloadStrategy,
    setDownloadStrategy,
    downloadBlockMb,
    setDownloadBlock,
    maxConcurrentDownloads,
    verifyDownloads,
    downloadEgress,
    egressMode,
    setEgress,
    setDownloadCdnOptimize,
    meteredGuard,
    setMeteredGuard,
    notifications,
    autoEnableAfterDownload,
    keepOldVersionOnUpdate,
    autoBackfillTitles,
    setAutoBackfill,
    bulkConfirmThreshold,
    installMode,
    addonlistLock,
    serverViaProxy,
    setServerViaProxy,
    proxyMode,
    setProxyMode,
    steamAccel,
    setSteamAccel,
    ipOptimize,
    setIpOptimize,
    proxy,
    steamApiKey,
    requestMode,
    firstRunDone,
    setRequestMode,
    workshopRelay,
    setWorkshopRelay,
    proxyUsername,
    proxyPassword,
    setProxyAuth,
    debugMode,
    debugShortcut,
    appVersion,
    webview2Version,
    osVersion,
    cpuArch,
    totalMemory,
    configPath,
    warnings,
    scanning,
    scanProgress,
    toggleProgress,
    initialized,
    firstLoad,
    lastScan,
    query,
    filter,
    sort,
    tagFilter,
    allTags,
    activeTags,
    tagLang,
    tagSource,
    modTextLang,
    serverRegion,
    serverPageSize,
    startView,
    closeBehavior,
    setCloseBehavior,
    coverFit,
    setCoverFit,
    groups,
    loadGroups,
    groupIdOf,
    createGroup,
    renameGroup,
    deleteGroup,
    addToGroup,
    removeFromGroup,
    setGroupMembers,
    setGroupEnabled,
    sha1Of,
    fillCnTitles,
    displayTitle,
    originalTitle,
    enabledCount,
    disabledCount,
    totalSize,
    hasGame,
    // actions
    init,
    refresh,
    patchMods,
    refreshLibraries,
    activateLibrary,
    createLibrary,
    removeLibrary,
    renameLibrary,
    toggle,
    selectVersion,
    installToGame,
    detectGame,
    setGameDir,
    setDownloadThreads,
    setMaxConcurrentDownloads,
    setVerifyDownloads,
    setDownloadProxy,
    setNotifications,
    setAutoEnableAfterDownload,
    setKeepOldVersionOnUpdate,
    showFps,
    setShowFps,
    setInstallMode,
    setAddonlistLock,
    setLaunchOptions,
    launchOptions,
    setProxy,
    setSteamKey,
    verifySteamKey,
    setDebugMode,
    setDebugShortcut,
    netCheck,
    reveal,
    deleteMod,
    deleteMods,
    openAddonsDir,
    openGameAddonsDir,
    openLibrary,
    openPath,
    revealPath,
    isBusy,
    saveUiPrefs,
    rename,
    reorder,
    saveOrder,
    analyze,
    setTagFilter,
    noteAuthor,
    noteAuthorById,
    fillMissingAuthors,
  };
}
