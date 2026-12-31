<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from "vue";
import { IS_TAURI, api, onMetaNormalize, pickDirectory, toMessage } from "@/api";
import AccentPicker from "@/components/AccentPicker.vue";
import ConfigBundleDialog from "@/components/ConfigBundleDialog.vue";
import FontPicker from "@/components/FontPicker.vue";
import Icon from "@/components/Icon.vue";
import MigrateLibraryDialog from "@/components/MigrateLibraryDialog.vue";
import ToggleSwitch from "@/components/ToggleSwitch.vue";
import VerifyStepsDialog from "@/components/VerifyStepsDialog.vue";
import { ACCENTS, useAccent } from "@/composables/useAccent";
import { useCdn } from "@/composables/useCdn";
import { useLibrary } from "@/composables/useLibrary";
import type { EgressMode } from "@/composables/useLibrary";
import { COVER_FIT_OPTIONS, COVER_FIT_TARGETS } from "@/composables/useCoverFit";
import { useMotion } from "@/composables/useMotion";
import {
  MOTION_EASES,
  MOTION_EFFECTS,
  MOTION_MS_MAX,
  MOTION_MS_MIN,
  usePageMotion,
} from "@/composables/usePageMotion";
import { type NetRange, useNetStats } from "@/composables/useNetStats";
import { usePrefs } from "@/composables/usePrefs";
import { ask } from "@/composables/useConfirm";
import { THEMES, useTheme } from "@/composables/useTheme";
import { useToast } from "@/composables/useToast";
import { useUpdate } from "@/composables/useUpdate";
import { useVerify } from "@/composables/useVerify";
import {
  LAUNCH_ARGS,
  LAUNCH_GROUPS,
  hasArg,
  joinArgs,
  previewArgs,
  splitArgs,
  toggleArg,
  type LaunchArg,
  type LaunchGroup,
} from "@/launch-options";
import { START_VIEW_OPTIONS } from "@/nav";
import { VERIFY_ALWAYS, VERIFY_STEPS } from "@/verify-steps";
import { SERVER_REGIONS } from "@/regions";
import type {
  AccelStatus,
  DeeplinkStatus,
  Library,
  MigrateOutcome,
  NetCheckReport,
  NetCost,
  ProxyMode,
  SettingsAnchor,
  UpdateLineProbe,
  VerifySteps,
} from "@/types";
import {
  DEFAULT_WORKSHOP_RELAY,
  REQUEST_MODE_ANONYMOUS,
  REQUEST_MODE_OWN_KEY,
  WORKSHOP_RELAY_DIRECT,
} from "@/types";
import { copyText, formatDate, formatRelative, uiZoom, upperDrive } from "@/utils";

const emit = defineEmits<{
  (e: "create-library"): void;
  (e: "goto", view: "downloads"): void;
}>();

const props = defineProps<{
  /** 别的页面点「去设置」要求定位到某一项；`seq` 变化 = 新请求（同一项连点也要重新闪） */
  target?: { anchor: SettingsAnchor; seq: number } | null;
  /** 当前是不是正在显示（视图用 v-show，切走时不会卸载） */
  active?: boolean;
}>();

/**
 * 「去设置」落点：滚到视线正中，再把那一项闪两下。
 *
 * 不用 `v-if` 挂载/卸载来做，也不在模板上绑 `:class`——设置页常驻（v-show），
 * 直接操作 DOM 最省事：目标元素本来就一直在，只是藏起来时没有布局。
 */
let flashTimer: number | undefined;

function flash(el: HTMLElement) {
  // 连点两次：先摘掉类、强制回流，动画才会从头再放一遍
  el.classList.remove("set-flash");
  void el.offsetWidth;
  el.classList.add("set-flash");
  window.clearTimeout(flashTimer);
  // 2 × 1.5s 的动画，多留一点余量再摘类：早摘会让最后一帧突然消失
  flashTimer = window.setTimeout(() => el.classList.remove("set-flash"), 3300);
}

watch(
  () => props.target,
  async (want) => {
    if (!want) return;
    await nextTick();
    // v-show 刚切回来的那一帧还没有布局，得等下一帧量到的位置才是真的
    requestAnimationFrame(() => {
      // 旧锚点（Key / 中转）现在都在「访问模式」那张卡里，统一落到这里
      const anchor =
        want.anchor === "steam-key" || want.anchor === "relay" ? "request-mode" : want.anchor;
      const el = document.getElementById(`set-${anchor}`);
      if (!el) return;
      scrollToEl(el, "center");
      flash(el);
    });
  },
);

const toast = useToast();

const {
  location,
  settings,
  configPath,
  appVersion,
  webview2Version,
  osVersion,
  cpuArch,
  totalMemory,
  lastScan,
  mods,
  enabledCount,
  detectGame,
  setGameDir,
  openGameAddonsDir,
  openPath,
  revealPath,
  modLibraries,
  activeLibrary,
  refresh,
  refreshLibraries,
  downloadThreads,
  setDownloadThreads,
  downloadStrategy,
  setDownloadStrategy,
  downloadBlockMb,
  setDownloadBlock,
  maxConcurrentDownloads,
  setMaxConcurrentDownloads,
  verifyDownloads,
  setVerifyDownloads,
  egressMode,
  setEgress,
  meteredGuard,
  setMeteredGuard,
  notifications,
  setNotifications,
  autoEnableAfterDownload,
  setAutoEnableAfterDownload,
  keepOldVersionOnUpdate,
  setKeepOldVersionOnUpdate,
  showFps,
  setShowFps,
  autoBackfillTitles,
  setAutoBackfill,
  bulkConfirmThreshold,
  installMode,
  setInstallMode,
  addonlistLock,
  setAddonlistLock,
  serverViaProxy,
  setServerViaProxy,
  launchOptions,
  setLaunchOptions,
  openLibrary,
  activateLibrary,
  renameLibrary,
  removeLibrary,
  proxy,
  proxyMode,
  setProxyMode,
  steamAccel,
  setSteamAccel,
  ipOptimize,
  setIpOptimize,
  steamApiKey,
  requestMode,
  setRequestMode,
  setSteamKey,
  verifySteamKey,
  workshopRelay,
  proxyUsername,
  proxyPassword,
  setProxyAuth,
  setProxy,
  debugMode,
  setDebugMode,
  debugShortcut,
  setDebugShortcut,
  netCheck,
  tagLang,
  tagSource,
  setTagFilter,
  modTextLang,
  serverRegion,
  serverPageSize,
  startView,
  closeBehavior,
  setCloseBehavior,
  coverFit,
  setCoverFit,
  saveUiPrefs,
} = useLibrary();

const TAG_LANGS = [
  { key: "zh" as const, label: "中文", hint: "使用翻译后的中文标签" },
  { key: "en" as const, label: "英文", hint: "保持 Steam 上的英文标签" },
];

/**
 * MOD 标题与简介的语言：工坊的标题/简介有两份（接口原文 + 网页中文），
 * 两份都存进 meta.json，这里只决定界面显示哪一套。
 */
const TEXT_LANGS = [
  { key: "zh" as const, label: "中文", hint: "网页中文标题 / 简介（没有就回落原文）" },
  { key: "original" as const, label: "原文", hint: "接口返回的原始标题 / 简介" },
];

/** 标签来源：作者勾的工坊标签，还是按包里文件结构算出来的内容标签 */
const TAG_SOURCES = [
  {
    key: "workshop" as const,
    label: "工坊标签",
    icon: "tag" as const,
    hint: "作者在上传时勾选的标签",
  },
  {
    key: "content" as const,
    label: "内容分析",
    icon: "package" as const,
    hint: "基于VPK内容进行判断",
  },
];

const { theme, setTheme } = useTheme();
const { accent, custom, setAccent, setCustomPair, resetCustomPair } = useAccent();
const { motion } = useMotion();

/* ---------- 分区快速跳转 ---------- */

/**
 * 设置页有十五张卡片，一屏放不下：顶部钉一条目录，点一下滚到那块。
 *
 * 卡片上挂的是 `data-sec`，不是 id —— 有几张卡片本来就有 `id="set-xxx"`
 * （别的页面「去设置」直接指着那一项），一个元素不能挂两个 id。
 *
 * 标签都压到两三个字：十五个挤一行才放得下，全称留在 title 里。
 * 名称与卡片标题的对应关系靠顺序，改设置项时跟着改这里。
 */
const SECTIONS = [
  { key: "api-mode", label: "模式", full: "访问模式（匿名 / API）" },
  { key: "appearance", label: "外观", full: "外观与字号" },
  { key: "display", label: "显示", full: "显示与筛选" },
  { key: "library", label: "MOD 库", full: "MOD 库" },
  { key: "verify", label: "校验", full: "MOD 校验" },
  { key: "proxy", label: "网络", full: "网络设置（全局代理 / Steam 浏览加速）" },
  { key: "ip-optimize", label: "优选", full: "IP 优选（CDN 节点测速与手动指定）" },
  { key: "netcheck", label: "连通", full: "网络测试（连通性）" },
  { key: "servers", label: "服务器", full: "服务器搜索" },
  { key: "update", label: "更新", full: "在线更新" },
  { key: "debug", label: "调试", full: "调试模式" },
  { key: "download", label: "工坊下载", full: "工坊下载" },
  { key: "net", label: "流量", full: "网络与流量" },
  { key: "ext", label: "扩展", full: "浏览器扩展联动" },
  { key: "gamedir", label: "目录", full: "游戏目录" },
  { key: "args", label: "参数", full: "游戏启动参数" },
  { key: "files", label: "文件", full: "文件与数据" },
  { key: "about", label: "关于", full: "关于" },
] as const;

/**
 * 启动页选项：实验性功能关掉后，指向被隐藏两页的选项也一并收起，
 * 免得选了「工具箱 · 游戏路径」却落回喷漆页。
 */
const startViewOptions = computed(() =>
  settings.value?.experimentalFeatures === false
    ? START_VIEW_OPTIONS.filter(
        (o) => o.key !== "toolbox:vanilla" && o.key !== "toolbox:characters",
      )
    : START_VIEW_OPTIONS,
);

/** 启动页下拉选择：选中后落配置，下次启动生效 */
function onStartViewChange(event: Event) {
  const key = (event.target as HTMLSelectElement).value;
  void saveUiPrefs({ startView: key });
}

/*
 * 展开 / 收起的高度过渡（全局代理、Steam 浏览加速、皮肤配色、自定义配色、安装模式等）。
 *
 * 要点：.field 自带 14px 上下 padding 和 1px 边框，只动画 height 的话，收起时元素
 * 仍占 ~29px，到最后「啪」一下消失，切皮肤时尤其顿挫。所以 padding / border-width
 * 要一起收放。测量在自然状态做（scrollHeight 已含 padding），先临时关掉过渡把
 * 折叠态写进去，再恢复过渡设目标值——这样既量得准，也不会出现「先撑大再回弹」。
 */
function expandTarget(box: HTMLElement): number {
  return box.scrollHeight;
}
function onExpandEnter(el: Element) {
  const box = el as HTMLElement;
  const cs = getComputedStyle(box);
  const padT = cs.paddingTop;
  const padB = cs.paddingBottom;
  const bdT = cs.borderTopWidth;
  const bdB = cs.borderBottomWidth;
  const target = expandTarget(box);
  box.style.transition = "none";
  box.style.height = "0px";
  box.style.paddingTop = "0px";
  box.style.paddingBottom = "0px";
  box.style.borderTopWidth = "0px";
  box.style.borderBottomWidth = "0px";
  box.style.opacity = "0";
  void box.offsetHeight;
  box.style.transition = "";
  void box.offsetHeight;
  box.style.height = `${target}px`;
  box.style.paddingTop = padT;
  box.style.paddingBottom = padB;
  box.style.borderTopWidth = bdT;
  box.style.borderBottomWidth = bdB;
  box.style.opacity = "1";
}
function onExpandAfter(el: Element) {
  const box = el as HTMLElement;
  for (const prop of [
    "height",
    "paddingTop",
    "paddingBottom",
    "borderTopWidth",
    "borderBottomWidth",
    "opacity",
    "transition",
  ] as const) {
    box.style[prop] = "";
  }
}
function onExpandLeave(el: Element) {
  const box = el as HTMLElement;
  const target = expandTarget(box);
  box.style.transition = "none";
  box.style.height = `${target}px`;
  void box.offsetHeight;
  box.style.transition = "";
  void box.offsetHeight;
  box.style.height = "0px";
  box.style.paddingTop = "0px";
  box.style.paddingBottom = "0px";
  box.style.borderTopWidth = "0px";
  box.style.borderBottomWidth = "0px";
  box.style.opacity = "0";
}

const viewEl = ref<HTMLElement | null>(null);
const navEl = ref<HTMLElement | null>(null);
/** 当前滚到哪一块，目录里对应的那条高亮 */
const activeSec = ref<string>(SECTIONS[0].key);
/** 刚从目录点过来、还没被手动滚动打断的分区（为什么需要它见 jumpSec） */
let jumpedTo: string | null = null;
/** 跳转引起的那段平滑滚动还在飞：这期间不看位置，只认点的那一块 */
let jumpFlying = false;
function secEl(key: string): HTMLElement | null {
  return document.querySelector<HTMLElement>(`[data-sec="${key}"]`);
}

/**
 * 把元素滚到视口里（start = 顶到目录条下沿，center = 居中）。
 *
 * 不用 scrollIntoView：卡片挂在 CSS 多列（.stack { columns: 2 }）里，这个 WebView2 下
 * 对多列容器中的元素，`scrollIntoView({ block: "start" })` 有一半情况是空操作——
 * 点「MOD库」页面纹丝不动、点「校验」却能滚，行为还随元素变化，没法依赖。
 * 自己算：rect 是缩放后的视觉像素（zoom 1.25 时是布局值的 1.25 倍），scrollTop 是布局像素，
 * 先除掉 zoom，再减掉 scroll-margin-top，才是该补的那段距离。
 */
function scrollToEl(el: HTMLElement, block: "start" | "center") {
  const view = viewEl.value;
  if (!view) return;
  const zoom = uiZoom();
  const box = view.getBoundingClientRect();
  const rect = el.getBoundingClientRect();
  const delta =
    block === "center"
      ? (rect.top + rect.height / 2 - (box.top + box.height / 2)) / zoom
      : (rect.top - box.top) / zoom - (Number.parseFloat(getComputedStyle(el).scrollMarginTop) || 0);
  view.scrollTo({ top: view.scrollTop + delta, behavior: motion.value ? "smooth" : "auto" });
}

/**
 * 滚到某一块。
 */
function jumpSec(key: string) {
  const el = secEl(key);
  const view = viewEl.value;
  if (!el || !view) return;
  if (key === SECTIONS[0].key) {
    // 第一块连页面标题一起回到顶：滚到「外观」还留着一条标题在屏幕外，看着像没滚干净
    view.scrollTo({ top: 0, behavior: motion.value ? "smooth" : "auto" });
  } else {
    scrollToEl(el, "start");
  }
  /*
   * 记住这次是点哪儿跳的。两列布局里同一行的两张卡（比如「外观」和「工坊下载」，
   * 右列第一张和左列第一张都贴在内容顶部）top 完全相等，光看位置分不出该亮谁；
   * 落在文末的几张又根本滚不到判定线上（滚到底了）。两种情况都靠这个记号压住，
   * 只要那张卡还在屏幕里就一直亮它。
   */
  jumpedTo = key;
  jumpFlying = true;
  activeSec.value = key;
}

/**
 * 滚动的每一帧只算一次。
 *
 * 判据是「卡片顶端越过判定线」（线怎么取见下面）。两列布局里两列会同时压在屏幕上，
 * 怎么分见 `spyScroll` 里那段「先认左列」的说明。
 */
let spyFrame = 0;
/** 停手后再补算一次的定时器：平滑滚动的最后几像素不一定还有 scroll 事件 */
let spySettle: number | undefined;

/** 换高亮的死区：冠军只比现在这块近这么几像素时不换，免得在判定线附近来回抖 */
const SPY_DEADBAND = 18;

function onScroll() {
  spyScroll();
  window.clearTimeout(spySettle);
  spySettle = window.setTimeout(() => {
    // 160ms 没再有滚动事件 = 这段滚动停下来了，跳转的「在飞」状态到此为止
    jumpFlying = false;
    spyScroll();
  }, 160);
}

/** 用户自己动了滚动：把「刚点过目录」的记号丢掉，高亮交回位置判定 */
function dropJump() {
  jumpedTo = null;
  jumpFlying = false;
}

function spyScroll() {
  if (spyFrame) return;
  spyFrame = requestAnimationFrame(() => {
    spyFrame = 0;
    const view = viewEl.value;
    if (!view) return;
    /*
     * 判定线贴着目录条下沿，再多让 34px：越过这条线的卡片才算「正在看的那块」。
     *
     * 不能取「视口四分之一」——两列布局下会误判。点「校验」跳过去以后，校验卡片停在
     * 目录条下面，而右列某张卡（比如「目录」）正好从屏幕上方四分之一处冒头，它的 top
     * 比校验更靠下，按「取最靠下的」规则就抢走了高亮。线收到目录条底下，只从半腰露头
     * 的卡片就进不了候选。
     * 34px 的余量是给 scroll-margin-top（54px）留的：跳转落点在线下面一点，落地那张
     * 自己必须算进来，否则刚点完就会亮到上一块去。
     * 高度一律用 rect 量——界面缩放时 offsetHeight 是缩放前的值，和 rect 混着加会差一截。
     */
    const box = view.getBoundingClientRect();
    // 左侧纵向导航不占顶部空间，判定线只需比视口顶多让 34px
    const line = box.top + 34;
    /*
     * 点目录跳过来的那一块：滚动还在飞的时候只认它；落地后只要那张卡还在屏幕里，
     * 也继续亮它。纯靠位置在多列布局里有两个死角——同一行的两张卡 top 相等（分不出）、
     * 文末几张滚到底也对不上判定线（点「调试」会亮到「关于」）。「用户刚点了它」比位置
     * 可靠；手动滚轮/按键会把这个记号清掉，之后交回位置判定。
     */
    if (jumpedTo) {
      const target = secEl(jumpedTo);
      const rect = target && target.offsetHeight ? target.getBoundingClientRect() : null;
      const stillThere = !!rect && rect.bottom > line && rect.top < box.bottom;
      if (jumpFlying || stillThere) {
        activeSec.value = jumpedTo;
        return;
      }
      jumpedTo = null;
    }
    /*
     * 收候选：顶端已经越过判定线、还没整块滚出屏幕的卡。
     *
     * 两列（`.stack.two-col` 是 `columns: 2`）是把整串分区**从中间劈开**的：
     * 左列是目录前半、右列是后半，两列顶边齐平、同时往下走。所以同一时刻屏幕
     * 里必然同时压着「左列中段」和「右列中段」两块，谁都不比谁更该亮。
     * 之前逐帧取「全场最靠近判定线的一块」，两列就会互相抢——滚得快时同一秒里
     * 左一嗓子右一嗓子。既然用户是从上往下读、第一眼落在左上，就约定：
     * **先认左列**（顶边最靠左的那一列），左列没有候选了才交给右列。
     * 单列布局时所有卡左边界相同，这条规则退化成「全场取最靠下」，和以前一致。
     */
    const all: { key: string; top: number; left: number; bottom: number }[] = [];
    const cands: { key: string; top: number; left: number }[] = [];
    let minLeft = Number.POSITIVE_INFINITY;
    for (const sec of SECTIONS) {
      const el = secEl(sec.key);
      // 设置页是 v-show 挂着的：藏起来时所有卡片的 rect 都是 0，会被当成「全都滚过去了」，
      // 于是高亮停到最后一条。没有布局的块直接跳过。
      if (!el || !el.offsetHeight) continue;
      const rect = el.getBoundingClientRect();
      const card = { key: sec.key, top: rect.top, left: rect.left, bottom: rect.bottom };
      all.push(card);
      if (rect.top > line || rect.bottom < box.top) continue;
      cands.push(card);
      if (rect.left < minLeft) minLeft = rect.left;
    }
    // 停在最顶端时判定线还没被任何卡越过（内容从目录条下面一点开始）：认最靠上的那块
    if (!cands.length) {
      const ahead = all.filter((c) => c.bottom > box.top);
      if (!ahead.length) return;
      const base = Math.min(...ahead.map((c) => c.left));
      const first = ahead.filter((c) => c.left - base < 8).sort((a, b) => a.top - b.top)[0];
      activeSec.value = first.key;
      return;
    }

    const leftCol = cands.filter((c) => c.left - minLeft < 8);
    const pool = leftCol.length ? leftCol : cands;
    let current = pool[0].key;
    let best = Number.NEGATIVE_INFINITY;
    let activeTop = Number.NEGATIVE_INFINITY;
    for (const c of pool) {
      if (c.key === activeSec.value) activeTop = c.top;
      if (c.top > best) {
        best = c.top;
        current = c.key;
      }
    }
    // 滚到底：左列最后一张的顶早就越过判定线了，按上面那条会一直亮左列最后一块。
    // 文末几张在右列末尾，用户看到的就是它们，直接认目录最后一条。
    const atBottom = view.scrollTop + view.clientHeight >= view.scrollHeight - 24;
    if (atBottom) current = SECTIONS[SECTIONS.length - 1].key;
    /*
     * 死区：现在亮着的那块也在候选里、只是被冠军甩开不到 SPY_DEADBAND，就继续亮它。
     * 像素级的「甩开」在阈值附近来回抖时，这一条能压住高亮抽搐。
     */
    if (
      !atBottom &&
      current !== activeSec.value &&
      activeTop !== Number.NEGATIVE_INFINITY &&
      best - activeTop < SPY_DEADBAND
    ) {
      current = activeSec.value;
    }
    activeSec.value = current;
  });
}

/**
 * 高亮那条被挤到可视区外时（矮窗口或点了靠后的分区），纵向把它拉回来看得见。
 * 只在出界时才动，否则滚动时整条目录会一直上下抖。
 */
watch(activeSec, (key) => {
  const nav = navEl.value;
  const chip = nav?.querySelector<HTMLElement>(`[data-key="${key}"]`);
  if (!nav || !chip) return;
  const box = nav.getBoundingClientRect();
  const self = chip.getBoundingClientRect();
  if (self.top < box.top + 6 || self.bottom > box.bottom - 6) {
    nav.scrollTop += self.top - box.top - 14;
  }
});

/** 切回设置页时补算一次：藏着的时候量不到位置，露出那一帧才知道该亮哪条 */
let seen: IntersectionObserver | null = null;

onMounted(() => {
  const view = viewEl.value;
  if (!view) return;
  view.addEventListener("scroll", onScroll, { passive: true });
  // 滚轮 / 触控 / 翻页键都算「用户自己滚了」，清掉跳转记号
  for (const name of ["wheel", "touchstart", "keydown"] as const) {
    view.addEventListener(name, dropJump, { passive: true });
  }

  seen = new IntersectionObserver((entries) => {
    if (entries.some((e) => e.isIntersecting)) {
      spyScroll();
      // 第一次进设置页自动测一轮网络，之后只看按钮，
      // 免得每次翻设置都打七次请求
      if (!netAutoRan && !netReport.value && !netBusy.value) {
        netAutoRan = true;
        void onNetCheck();
      }
    }
  });
  seen.observe(view);
  spyScroll();
});

onBeforeUnmount(() => {
  viewEl.value?.removeEventListener("scroll", onScroll);
  for (const name of ["wheel", "touchstart", "keydown"] as const) {
    viewEl.value?.removeEventListener(name, dropJump);
  }
  seen?.disconnect();
  seen = null;
  if (spyFrame) cancelAnimationFrame(spyFrame);
  window.clearTimeout(spySettle);
});

/** 更新状态与设置（版本号后缀、频道、自动检查、更新地址） */
const {
  prefs: updatePrefs,
  available: updateAvailable,
  checking: updateChecking,
  lastCheckedAt: updateLastCheckedAt,
  versionLabel,
  check: checkUpdate,
  openDialog: openUpdateDialog,
  savePrefs: saveUpdatePrefs,
} = useUpdate();
const {
  zoomPercent,
  appliedZoom,
  zoomMinPct,
  zoomMaxPct,
  fontScale,
  viewMode,
  fontScales,
  viewModes,
  setFontScale,
  setZoom,
  previewZoom,
  commitZoom,
  setViewMode,
} = usePrefs();

/* ---------- 字号滑块 ----------
 *
 * 拖动期间不写 `html { zoom }`：整页缩放会强制全文档重新排版并重新整形所有文字，
 * 设置页一次要一两百毫秒（见 usePrefs 顶部注释），每帧都写就是一顿一顿的掉帧。
 * 拖的时候只有滑块、百分比和下面那行预览文字跟着变（只动一个文本节点的字号），
 * 松手（pointerup / 失焦）才由 commitZoom 应用到整个界面并落盘。
 */

/**
 * 拖动期间锁定的滑轨几何。
 *
 * 按下那一刻量一次，整次拖动都按这份几何换算；松手前界面不缩放，
 * 滑轨几何不会变，拇指也就不会来回跳。
 */
let zoomDrag: { pointerId: number; left: number; width: number } | null = null;
/** 是否正在拖动：模板里用它切换预览文字的内联字号 */
const zoomDragging = ref(false);

/** 滑块拇指半径（和样式里 14px 的拇指一致）：轨道两端各缩进这么多 */
const ZOOM_THUMB_PAD = 7;

function zoomFromClientX(clientX: number, geom: { left: number; width: number }): number {
  const usable = Math.max(1, geom.width - ZOOM_THUMB_PAD * 2);
  const frac = Math.min(1, Math.max(0, (clientX - geom.left - ZOOM_THUMB_PAD) / usable));
  return (zoomMinPct + frac * (zoomMaxPct - zoomMinPct)) / 100;
}

/** 当前倍率在滑轨上的位置：给轨道左侧填充做渐变用 */
const zoomFill = computed(() => {
  const span = zoomMaxPct - zoomMinPct;
  const pct = ((zoomPercent.value - zoomMinPct) / span) * 100;
  return `${Math.min(100, Math.max(0, pct)).toFixed(1)}%`;
});

/**
 * 拖动中预览文字内联字号。
 *
 * 不拖动时返回 undefined，文字就继承样式里的 13px（已包含整页 zoom 的缩放）。
 * 拖动时整页 zoom 还是旧的 `appliedZoom`，要让它的实际视觉大小等于 13px × 拖动倍率，
 * 内联字号就得再除以 `appliedZoom`。
 */
const ZOOM_PREVIEW_BASE = 13;
const zoomPreviewStyle = computed(() => {
  if (!zoomDragging.value) return undefined;
  return {
    fontSize: `${(ZOOM_PREVIEW_BASE * (zoomPercent.value / 100)) / appliedZoom.value}px`,
  };
});

function onZoomPointerDown(event: PointerEvent) {
  const el = event.currentTarget as HTMLInputElement;
  if (event.button !== 0) return;
  // 自己接管拖动：不让原生滑块按它自己的换算再改一次值
  event.preventDefault();
  const rect = el.getBoundingClientRect();
  zoomDrag = { pointerId: event.pointerId, left: rect.left, width: rect.width };
  zoomDragging.value = true;
  el.focus({ preventScroll: true });
  previewZoom(zoomFromClientX(event.clientX, zoomDrag));
}

/** 移动 / 松手挂在 window 上，不靠 setPointerCapture：指针移出滑块也能继续拖 */
function onZoomPointerMove(event: PointerEvent) {
  if (!zoomDrag || event.pointerId !== zoomDrag.pointerId) return;
  previewZoom(zoomFromClientX(event.clientX, zoomDrag));
}

function onZoomPointerUp(event: PointerEvent) {
  if (!zoomDrag || event.pointerId !== zoomDrag.pointerId) return;
  zoomDrag = null;
  zoomDragging.value = false;
  commitZoom();
}

/** 拖到一半窗口失焦（Alt+Tab）：按松手处理，把当前值应用并落盘 */
function onZoomPointerCancel() {
  if (!zoomDrag) return;
  zoomDrag = null;
  zoomDragging.value = false;
  commitZoom();
}

onMounted(() => {
  window.addEventListener("pointermove", onZoomPointerMove);
  window.addEventListener("pointerup", onZoomPointerUp);
  window.addEventListener("pointercancel", onZoomPointerCancel);
  window.addEventListener("blur", onZoomPointerCancel);
});

onBeforeUnmount(() => {
  window.removeEventListener("pointermove", onZoomPointerMove);
  window.removeEventListener("pointerup", onZoomPointerUp);
  window.removeEventListener("pointercancel", onZoomPointerCancel);
  window.removeEventListener("blur", onZoomPointerCancel);
});

/** 原生 input 事件只剩键盘方向键会触发（指针拖动被上面接管了） */
function onZoomInput(event: Event) {
  if (zoomDrag) return;
  const pct = Number((event.target as HTMLInputElement).value);
  if (Number.isFinite(pct)) setZoom(pct / 100);
}

/** 「上次检查」的时间：今天只显示时分，更早的带月日 */
function formatCheckedAt(ms: number) {
  const at = new Date(ms);
  if (Number.isNaN(at.getTime())) return "";
  const pad = (n: number) => String(n).padStart(2, "0");
  const hm = `${pad(at.getHours())}:${pad(at.getMinutes())}`;
  return at.toDateString() === new Date().toDateString()
    ? `今天 ${hm}`
    : `${at.getMonth() + 1}/${at.getDate()} ${hm}`;
}

/* ---------- 切页动画 ---------- */

const {
  effect: pageMotionEffect,
  ms: pageMotionMs,
  ease: pageMotionEase,
  setEffect: setPageMotionEffect,
  setEase: setPageMotionEase,
  previewMs: previewPageMotionMs,
  saveMs: savePageMotionMs,
  replay: replayPageMotion,
} = usePageMotion();

/** 预览小窗：点「预览」或换效果时在里面把「新页进场」播一遍 */
const motionBox = ref<HTMLElement | null>(null);

function playMotionPreview() {
  if (!motion.value) return;
  replayPageMotion(motionBox.value);
}

function onMotionMsInput(event: Event) {
  previewPageMotionMs(Number((event.target as HTMLInputElement).value));
}

/** 松手才存盘：拖动过程中一次几十个事件，顺带把预览按最终时长再播一遍 */
function onMotionMsCommit() {
  void savePageMotionMs();
  playMotionPreview();
}

/** 换效果 / 换曲线之后自动播一次，省一次点击 */
watch([pageMotionEffect, pageMotionEase], () => {
  nextTick(playMotionPreview);
});
const THREAD_CHOICES = [1, 2, 4, 8, 16];

/** 小块队列的块大小（MB） */
const BLOCK_CHOICES = [1, 2, 4, 8, 16];

/** 分片策略：队列（抗慢连接）/ 均分（每段一条线程） */
const STRATEGIES = [
  { value: "queue" as const, label: "小块队列", hint: "下完一块再取下一块" },
  { value: "segmented" as const, label: "按线程均分", hint: "一人一段下到底" },
];

/**
 * 点主窗口关闭按钮时的行为。
 *
 * 默认「收进托盘」：下载队列、深链监听这些后台活都在托盘那套里，默认关掉会让人
 * 以为程序没退出却找不到窗口。选「完全退出」的人多半是想要「点 X 就是关」，
 * 所以那条路直接退——只在真有下载在跑时拦一下、问一句。
 */
const CLOSE_BEHAVIORS = [
  { value: "tray" as const, label: "收进托盘", hint: "默认：程序继续在后台跑" },
  { value: "quit" as const, label: "完全退出程序", hint: "有下载未完成时会先确认" },
];
/** 同时下载的任务数：单条任务已经开了多路连接，任务级并发给太多反而互相抢带宽 */
const CONCURRENCY_CHOICES = [1, 2, 3, 4, 5];

/**
 * 服务器列表分页档位。
 *
 * `0` 是「不分页」：中转一次给满一万条，全塞进 DOM 会明显掉帧，所以默认 200；
 * 想一眼看全的人可以选不分页，代价是滚动/筛选变钝（尤其核显轻薄本）。
 */
const SERVER_PAGE_CHOICES = [
  { value: 100, label: "100 台" },
  { value: 200, label: "200 台" },
  { value: 500, label: "500 台" },
  { value: 1000, label: "1000 台" },
  { value: 0, label: "不分页" },
];

/** 「安装到游戏」的三种落盘方式 */
const INSTALL_MODES = [
  {
    key: "hardlink" as const,
    label: "硬链接",
    hint: "同一份数据在库里和 addons 各有一个名字：不占第二份空间，库里删掉文件游戏里照样能读。要求两边在同一个盘（同卷）。",
  },
  {
    key: "symlink" as const,
    label: "符号链接",
    hint: "addons 里是一个指向库里文件的快捷方式，可以跨盘。Windows 建符号链接要「管理员权限」或开启「开发者模式」：没权限时会弹一次授权框，点了「否」就自动改用复制。",
  },
  {
    key: "copy" as const,
    label: "复制",
    hint: "真复制一份到 addons，最稳、跨盘也没问题，代价是占双份空间；之后改库里的文件不会影响游戏那一份。",
  },
];

/**
 * 实验性功能开关：控制工具箱「游戏路径」「人物资源」两页的显示。
 * 读的是配置本体（applySettings 会整体替换 settings），关掉后两个页签立即从
 * 工具箱消失；老配置缺字段时按「开」处理（后端默认 true），页面不会突然不见。
 */
const experimentalFeatures = computed(() => settings.value?.experimentalFeatures !== false);
async function setExperimentalFeatures(on: boolean) {
  if (on === experimentalFeatures.value) return;
  await saveUiPrefs({ experimentalFeatures: on });
}

/** 更新频道：稳定版 / 测试版（beta 的版本号带 -beta 后缀） */
const UPDATE_CHANNELS = [
  {
    key: "stable",
    label: "稳定版",
    hint: "只收正式发布：新功能先在测试版里放一阵，确认没大问题再进这里。",
  },
  {
    key: "beta",
    label: "测试版",
    hint: "能更早拿到修好的问题，但可能有新坑；版本号会带 -beta 后缀，方便和正式版区分。",
  },
];

const updateChannelHint = computed(
  () => UPDATE_CHANNELS.find((c) => c.key === updatePrefs.value.channel)?.hint ?? "",
);

/** 更新地址输入框（防抖没必要，点保存才落盘，免得边打边发请求） */
const updateUrlDraft = ref("");
/**
 * 声明必须排在下面那个 `watch(..., { immediate: true })` **之前**：
 * immediate 回调在 setup 期间立刻执行，读到后面的 ref 就是 TDZ
 * （`Cannot access 'x' before initialization`，整个应用白屏）。
 */
const editingUpdateUrl = ref(false);

watch(
  () => updatePrefs.value.url,
  (url) => {
    if (!editingUpdateUrl.value) updateUrlDraft.value = url;
  },
  { immediate: true },
);

async function onPickUpdateChannel(key: string) {
  if (updatePrefs.value.channel === key) return;
  await saveUpdatePrefs({ channel: key });
  toast.success(key === "beta" ? "已切到测试版频道（版本号会带 -beta）" : "已切回稳定版频道");
}

async function onToggleAutoCheck(value: boolean) {
  await saveUpdatePrefs({ auto: value });
  toast.success(value ? "启动时会自动检查更新" : "已关闭自动检查，只能手动查");
}

async function onSaveUpdateUrl() {
  const saved = await saveUpdatePrefs({ url: updateUrlDraft.value.trim() });
  editingUpdateUrl.value = false;
  updateUrlDraft.value = saved.url;
  toast.success(saved.url ? "更新地址已保存" : "已恢复默认更新地址");
  // 地址变了，能用的线路也跟着变（自定义地址只有一条），重新测一遍
  void probeUpdateLines();
}

/* ---- 更新线路：GitHub 原始线路 + 各中转 + jsDelivr，逐条显示可用性 ---- */

const updateLines = ref<UpdateLineProbe[]>([]);
const updateLinesProbing = ref(false);

/** 当前手动指定那条线路的探测结果；选的是「自动」或列表里没有它时是 null */
const pickedUpdateLine = computed(
  () => updateLines.value.find((l) => l.id === updatePrefs.value.line) ?? null,
);
const pickedLineUnavailable = computed(
  () => Boolean(pickedUpdateLine.value) && !pickedUpdateLine.value!.ok,
);

/**
 * 探测每条线路能不能拿到 latest.json（后端并行请求，最坏等一个 8 秒超时）。
 * 进入设置页测一次、点「重新测试」或改了更新地址后再测。
 */
async function probeUpdateLines() {
  if (updateLinesProbing.value) return;
  updateLinesProbing.value = true;
  try {
    updateLines.value = await api.updateProbeLines();
    // 当前地址下已经没有手动指定的那条线路了（例如地址改成了自定义静态站）：
    // 自动退回「自动选择」，不然界面上没有任何一行是选中的
    const line = updatePrefs.value.line;
    if (line && updateLines.value.length && !updateLines.value.some((l) => l.id === line)) {
      await saveUpdatePrefs({ line: "" });
    }
  } catch (err) {
    toast.error(`探测更新线路失败：${toMessage(err)}`);
  } finally {
    updateLinesProbing.value = false;
  }
}

/** 手动指定某条线路；传空串 = 自动选择 */
async function onPickUpdateLine(id: string) {
  if (updatePrefs.value.line === id) return;
  const saved = await saveUpdatePrefs({ line: id });
  if (saved.line === id) {
    if (id) {
      const label = updateLines.value.find((l) => l.id === id)?.label ?? id;
      toast.success(`已指定更新线路：${label}`);
    } else {
      toast.success("已切回自动选择线路");
    }
  }
}

onMounted(() => {
  void probeUpdateLines();
});

const installModeHint = computed(
  () => INSTALL_MODES.find((m) => m.key === installMode.value)?.hint ?? "",
);

/** addonlist.txt 只读开关：改完立刻落盘（后端顺手改文件属性） */
const lockSaving = ref(false);
async function onToggleLock(value: boolean) {
  if (lockSaving.value) return;
  lockSaving.value = true;
  try {
    await setAddonlistLock(value);
  } finally {
    lockSaving.value = false;
  }
}
const themes = THEMES;
const currentTheme = computed(() => themes.find((t) => t.key === theme.value) ?? themes[0]);
const accents = ACCENTS;

/** 调色板改了哪一端，就用当前值补齐另一端——读完再写，不会互相覆盖 */
function applyCustomA(a: string) {
  setCustomPair(a, custom.value.b);
}

function applyCustomB(b: string) {
  setCustomPair(custom.value.a, b);
}

const manualPath = ref("");
const saving = ref(false);
const detecting = ref(false);
const proxyInput = ref("");
const savingProxy = ref(false);
/** 访问模式切换中：按钮禁用，避免连点写两次配置 */
const savingMode = ref(false);
/** Steam Key：草稿值，点保存才写盘；key 本身不回显到调试日志 */
const steamKeyDraft = ref("");
const steamKeyEditing = ref(false);
const savingSteamKey = ref(false);
const verifyingSteamKey = ref(false);
const steamKeyResult = ref<{ ok: boolean; latencyMs: number; message: string } | null>(null);
const showSteamKey = ref(false);
/** 匿名模式下 Key 框锁着：点「API 模式」先解锁让用户填，保存成功才真的切模式 */
const keyEntryUnlocked = ref(false);
/** 解锁后把焦点送进输入框，省得用户再点一下 */
const steamKeyInput = ref<HTMLInputElement | null>(null);
/** Key 框现在能不能写字：API 模式，或者刚点了「API 模式」等着填 */
const keyEditable = computed(
  () => requestMode.value === REQUEST_MODE_OWN_KEY || keyEntryUnlocked.value,
);
/** 工坊浏览中转地址的当前值（只读展示；`direct` 哨兵按内置中转显示） */
const relayDraft = ref("");
/** 当前配置是不是「直连 Steam」：老配置的哨兵，匿名模式按内置中转处理 */
const relayDirect = computed(
  () => (workshopRelay.value ?? "").trim().toLowerCase() === WORKSHOP_RELAY_DIRECT,
);
/** 代理认证：草稿值，点保存才写盘（密码框支持临时显示明文） */
const proxyUserDraft = ref("");
const proxyPassDraft = ref("");
const showProxyPass = ref(false);
const savingProxyAuth = ref(false);
/** 全局代理当前显示的那一档（保存的模式，或正在填写地址的 http 表单） */
const proxyTab = ref<"none" | "http">("none");
/** 切换全局代理中：按钮禁用，避免连点写两次配置 */
const savingProxyMode = ref(false);
/** 切换 Steam 浏览加速开关中 */
const savingAccel = ref(false);
/** 切换 IP 优选独立开关中 */
const savingIpOptimize = ref(false);
/** 网络测试：最近一次结果 / 是否在测 / 整条命令失败时的文案 */
const netReport = ref<NetCheckReport | null>(null);
const netBusy = ref(false);
const netCheckError = ref("");
/** 自动测过一轮就不再重复：每次进设置页都打七次请求太多了 */
let netAutoRan = false;
const savingDebug = ref(false);
/** 正在录制新的快捷键：拦下所有按键，按下的组合存进设置 */
const recordingShortcut = ref(false);
/** 录制中只按了修饰键时给的提示（不落盘，纯视觉） */
const recordHint = ref("");

function startRecordShortcut() {
  recordingShortcut.value = true;
  recordHint.value = "";
  // 捕获阶段拦：否则 App.vue 那层会先看到这个组合，把调试窗口开关掉
  window.addEventListener("keydown", onRecordShortcut, true);
}

function stopRecordShortcut() {
  recordingShortcut.value = false;
  recordHint.value = "";
  window.removeEventListener("keydown", onRecordShortcut, true);
}

function onRecordShortcut(e: KeyboardEvent) {
  e.preventDefault();
  e.stopPropagation();
  if (e.key === "Escape") {
    stopRecordShortcut();
    return;
  }
  const mods: string[] = [];
  if (e.ctrlKey) mods.push("Ctrl");
  if (e.altKey) mods.push("Alt");
  if (e.shiftKey) mods.push("Shift");
  // 只按住修饰键时先别收，等真正的按键
  if (["Control", "Alt", "Shift", "Meta"].includes(e.key)) {
    recordHint.value = mods.length ? `${mods.join("+")}+…` : "";
    return;
  }
  if (!mods.length) {
    recordHint.value = "至少要带 Ctrl / Alt / Shift 里的一个";
    return;
  }
  const key = e.key.length === 1 ? e.key.toUpperCase() : e.key;
  const combo = [...mods, key].join("+");
  stopRecordShortcut();
  void setDebugShortcut(combo);
}

/** 恢复默认快捷键（Ctrl+F12） */
function resetDebugShortcut() {
  void setDebugShortcut("Ctrl+F12");
}
const savingVerify = ref(false);
const savingAutoBackfill = ref(false);
/** 下载出口四档在切换在读盘 / 写配置的几十毫秒里禁用整组，免得连点 */
const savingEgress = ref(false);
const savingNotifications = ref(false);
const savingAutoEnable = ref(false);
const savingKeepOldVersion = ref(false);

/* 按最新标准重刷 meta：几千个文件要几十秒，中间靠后端事件报进度 */
const metaBusy = ref(false);
const metaText = ref("");
const metaResult = ref<string | null>(null);

/* 全库校验：跑在后端，进度推给「下载」页，这里只做入口 + 一眼可见的状态 */
const {
  job: verifyJob,
  running: verifyRunning,
  percent: verifyPercent,
  starting: verifyStarting,
  cancelling: verifyCancelling,
  init: initVerify,
  start: startVerify,
  cancel: cancelVerify,
} = useVerify();

/**
 * 点「校验全部 MOD」：先弹小窗口勾「这一轮要跑哪几项」，勾完才起跑。
 *
 * 以前是一个确认框直接开跑整套。但整套里最贵的两件事差别很大：查工坊是每条
 * 一次联网（几千条能跑几十分钟），sha1 只是读盘。用户常常只想其中一件，
 * 所以这里把选择权交出去，勾选结果会记住。
 */
const verifyDialog = ref(false);

function onVerifyAll() {
  if (!activeLibrary.value) return;
  verifyDialog.value = true;
}

/** 小窗口点「开始校验」：带着勾好的项目起跑，并跳到下载页看进度 */
async function onVerifyStart(steps: VerifySteps) {
  const lib = activeLibrary.value;
  verifyDialog.value = false;
  if (!lib) return;
  const state = await startVerify(lib.id, steps);
  if (state) emit("goto", "downloads");
}

async function onVerifyCancel() {
  await cancelVerify();
}

/** 换标签来源：顺手清掉旧的标签筛选（那套标签在新来源里多半不存在） */
async function setTagSource(next: "workshop" | "content") {
  if (tagSource.value === next) return;
  await setTagFilter([]);
  await saveUiPrefs({ tagSource: next });
}

async function onNormalizeMeta() {
  if (metaBusy.value) return;
  const target = activeLibrary.value;
  if (!target) return;
  if (target.kind === "game") {
    toast.error("游戏库的 addons 归 Steam 管，不能往里写状态文件；换成自建库再刷");
    return;
  }
  metaBusy.value = true;
  metaResult.value = null;
  metaText.value = "准备中…";
  let off: (() => void) | null = null;
  try {
    off = await onMetaNormalize((progress) => {
      const label = progress.phase === "fetch" ? "取工坊数据" : "写入 meta.json";
      metaText.value = `${label} ${progress.done}/${progress.total}`;
    });
    const report = await api.normalizeMeta(target.id);
    const parts = [`共 ${report.total} 个`];
    if (report.created) parts.push(`新建 ${report.created}`);
    if (report.updated) parts.push(`重写 ${report.updated}`);
    if (report.authorsMigrated) parts.push(`作者改存 ID ${report.authorsMigrated}`);
    parts.push(`未变 ${report.unchanged}`);
    if (report.remoteMissing) parts.push(`工坊查不到 ${report.remoteMissing}`);
    metaResult.value = parts.join(" · ") + (report.note ? `（${report.note}）` : "");
    toast.success("meta.json 已按最新标准刷完");
  } catch (err) {
    metaResult.value = null;
    toast.error(toMessage(err));
  } finally {
    off?.();
    metaBusy.value = false;
    metaText.value = "";
  }
}

async function onToggleDebug(next: boolean) {
  savingDebug.value = true;
  try {
    await setDebugMode(next);
  } finally {
    savingDebug.value = false;
  }
}

async function onToggleVerify(next: boolean) {
  savingVerify.value = true;
  try {
    await setVerifyDownloads(next);
  } finally {
    savingVerify.value = false;
  }
}

async function onToggleAutoBackfill(next: boolean) {
  savingAutoBackfill.value = true;
  try {
    await setAutoBackfill(next);
  } finally {
    savingAutoBackfill.value = false;
  }
}

/**
 * 批量操作前确认的阈值：0 = 不询问，其余夹在 0～5000（和后端 clamp 一致）。
 *
 * 只存配置，不在这一页拦任何东西——真正判断「要不要弹」的地方是库页那三个
 * 动作（检查更新 / 质检 / 冲突检测），它们各自知道自己要处理多少个。
 */
const BULK_CONFIRM_CHOICES = [0, 10, 20, 50, 100, 200];

async function setBulkConfirmThreshold(n: number) {
  if (n === bulkConfirmThreshold.value) return;
  await saveUiPrefs({ bulkConfirmThreshold: n });
}

/**
 * 切换下载出口（跟随网络设置 / 直连 / 代理 / IP 优选）。
 *
 * 一次只有一个成立：走代理时钉 IP 不生效（resolver 看到的是代理主机），所以
 * 代理和优选必须互斥。后端一次写两个开关，不会停在中间态；下载线程下一块就换。
 */
async function onEgress(mode: EgressMode) {
  if (mode === egressMode.value) return;
  savingEgress.value = true;
  try {
    const saved = await setEgress(mode);
    // 选「IP 优选」时后端会顺带打开独立开关，IP 优选卡片上的徽标要跟着刷
    if (saved === "cdn") void refreshCdn();
  } finally {
    savingEgress.value = false;
  }
}

/* ---------- CDN 节点优选 ---------- */

const {
  job: cdnJob,
  running: cdnRunning,
  starting: cdnStarting,
  nodes: cdnNodes,
  age: cdnAge,
  customIp: cdnCustomIp,
  customIpDraft: cdnCustomDraft,
  message: cdnMessage,
  percent: cdnPercent,
  init: initCdn,
  refresh: refreshCdn,
  measure: measureCdn,
  cancel: cancelCdn,
  saveCustomIp,
} = useCdn();

/** 一行状态：正在跑看进度文案，失败看错误，其余显示「上次测速于 …」 */
const cdnStateText = computed(() => {
  if (cdnRunning.value) return cdnMessage.value;
  if (cdnJob.value?.status === "failed") return cdnJob.value.error ?? "测速失败";
  return cdnAge.value;
});

/** 手动节点提交：失焦或回车才写盘，后端会再校验一遍 */
async function onCustomIpCommit() {
  const saved = await saveCustomIp(cdnCustomDraft.value);
  if (saved) toast.success(`已固定使用节点 ${saved}`);
}

/**
 * 当前真正在用的节点：手动指定优先，没指定就是测速排第一的那个。
 * 下载时后端也是这个顺序（`custom_ip` 压过 `best`），界面得说同一件事。
 */
const cdnUsingIp = computed(() => cdnCustomIp.value || cdnNodes.value[0]?.ip || "");

/** 点一下 IP 就复制：这一栏平时就是拿来贴进别处的 */
async function copyIp(ip: string) {
  if (await copyText(ip)) toast.success(`已复制 ${ip}`);
  else toast.error("复制失败，手动选中试试");
}

/** 行尾「指定」：把这颗 IP 固定下来；再点一次「取消」回到自动选优 */
async function specifyIp(ip: string) {
  if (cdnCustomIp.value === ip) {
    await saveCustomIp("");
    toast.success("已取消指定，回到自动选优");
    return;
  }
  const saved = await saveCustomIp(ip);
  if (saved) toast.success(`已指定使用节点 ${saved}`);
}

const cdnEgress = computed(() => {
  if (cdnCustomIp.value) return `${cdnCustomIp.value} · 手动指定`;
  const best = cdnNodes.value[0] ?? null;
  if (!best) return "还没测过速";
  const where = best.geo ? ` · ${best.geo}` : "";
  return `${best.ip}${where} · ${best.latencyMs} ms`;
});

/** 谁在用这里的优选 IP：Steam 浏览加速、下载出口「IP 优选」 */
const ipUsingText = computed(() => {
  const parts: string[] = [];
  if (steamAccel.value && accel.value?.running) parts.push("Steam 浏览加速");
  if (egressMode.value === "cdn") parts.push("下载出口「IP 优选」");
  return parts.join("、");
});

/* ---------- 网络与流量 ---------- */

const {
  range: netRange,
  rangeLabel: netRangeLabel,
  items: netItems,
  totalText: netTotalText,
  totalRequests: netTotalRequests,
  error: netError,
  start: startNetStats,
  stop: stopNetStats,
  reset: resetNetStats,
} = useNetStats();

/**
 * 流量账轮询跟着页面可见性走。
 * 视图用 v-show 常驻，切页不会触发 onBeforeUnmount，所以按 App 传下来的 active 启停：
 * 进来先刷一次并起定时器，离开就清掉。useNetStats 内部有引用计数，start/stop 成对调用即可。
 */
watch(
  () => props.active,
  (on) => {
    if (on) startNetStats();
    else stopNetStats();
  },
  { immediate: true },
);

const NET_RANGES: NetRange[] = ["session", "today", "total"];

function pickNetRange(next: NetRange) {
  netRange.value = next;
}

/**
 * 清零：后端一次把「本次运行 / 今天 / 累计」三档全抹掉，清完无法恢复，
 * 所以要点一次确认——这按钮就贴在统计数字右边，误点概率不低。
 */
async function onResetNetStats() {
  const ok = await ask({
    title: "清零流量统计？",
    detail: "「本次运行」「今天」「累计」三档会一起归零，已经记下的数据没法恢复。",
    confirmText: "清零",
    danger: true,
  });
  if (ok) await resetNetStats();
}

const savingMetered = ref(false);
const netCostInfo = ref<NetCost | null>(null);

/** 查一次当前网络的计费状态。失败就显示失败原因，不假装「不计费」 */
async function refreshNetCost() {
  try {
    netCostInfo.value = await api.netCost();
  } catch {
    netCostInfo.value = null;
  }
}

const netCostText = computed(() => {
  const cost = netCostInfo.value;
  if (!cost) return "正在检测…";
  if (cost.error) return cost.error;
  const name = cost.network || "未知网络";
  if (!cost.connected) return `${name} · 未联网`;
  if (cost.metered) {
    return `${name} · 计费网络${cost.wwan ? "（蜂窝）" : ""}`;
  }
  return `${name} · 不计费`;
});

const netCostClass = computed(() =>
  netCostInfo.value?.metered ? "warn" : netCostInfo.value?.error ? "err" : "",
);

async function onToggleMetered(next: boolean) {
  savingMetered.value = true;
  try {
    await setMeteredGuard(next);
    if (next) await refreshNetCost();
  } finally {
    savingMetered.value = false;
  }
}

async function onToggleNotifications(next: boolean) {
  savingNotifications.value = true;
  try {
    await setNotifications(next);
  } finally {
    savingNotifications.value = false;
  }
}

async function onToggleAutoEnable(next: boolean) {
  savingAutoEnable.value = true;
  try {
    await setAutoEnableAfterDownload(next);
  } finally {
    savingAutoEnable.value = false;
  }
}

async function onToggleKeepOldVersion(next: boolean) {
  savingKeepOldVersion.value = true;
  try {
    await setKeepOldVersionOnUpdate(next);
  } finally {
    savingKeepOldVersion.value = false;
  }
}

/* ---------- 浏览器扩展联动（saferoom://） ---------- */

const deeplink = ref<DeeplinkStatus | null>(null);
const savingDeeplink = ref(false);

/** 注册表里的命令行指向当前这个 exe 才算真的能用 */
const deeplinkReady = computed(() => deeplink.value?.matchesCurrent === true);

async function loadDeeplink() {
  try {
    deeplink.value = await api.deeplinkStatus();
  } catch {
    deeplink.value = null;
  }
}

async function registerDeeplink() {
  savingDeeplink.value = true;
  try {
    deeplink.value = await api.deeplinkRegister();
    toast.success("已把 saferoom:// 指向当前程序");
  } catch (err) {
    toast.error(toMessage(err));
  } finally {
    savingDeeplink.value = false;
  }
}

/** 一行「当前下载出口」：跟下载页那段 tooltip 说的是同一件事 */
const downloadEgress = computed(() => {
  if (egressMode.value === "cdn") {
    return cdnUsingIp.value ? `IP 优选 · 节点 ${cdnUsingIp.value}` : "IP 优选（按系统 DNS）";
  }
  if (egressMode.value === "direct") {
    return "直连（不走代理与 Steam 浏览加速）";
  }
  if (egressMode.value === "proxy") {
    return proxy.value
      ? `代理（固定走 ${proxy.value}）`
      : "代理（未填写 HTTP 代理地址，按直连处理）";
  }
  if (steamAccel.value && accel.value?.running) {
    return proxyMode.value === "http" && proxy.value
      ? `跟随网络设置 · 经 Steam 浏览加速（不可用时回退 HTTP 代理 ${proxy.value}）`
      : "跟随网络设置 · 经 Steam 浏览加速";
  }
  if (steamAccel.value) {
    return proxyMode.value === "http" && proxy.value
      ? `跟随网络设置 · Steam 浏览加速未运行（回退 HTTP 代理 ${proxy.value}）`
      : "跟随网络设置 · Steam 浏览加速未运行（回退直连）";
  }
  if (proxyMode.value === "http") {
    return proxy.value ? `跟随网络设置 · 经 HTTP 代理 ${proxy.value}` : "跟随网络设置 · HTTP 代理未配置（直连）";
  }
  return "跟随网络设置 · 直连";
});

onMounted(async () => {
  void loadDeeplink();
  // 校验可能在别的页面就已经开跑了，这里拿一次当前状态，卡片不至于空着
  void initVerify();
  // 节点优选：读缓存 + 订阅测速事件（开关关着也读，设置页要显示上次结果）
  void initCdn();
  void refreshNetCost();
});

/* ---------- 服务器搜索：是否走代理 ---------- */

const savingServerProxy = ref(false);

async function onToggleServerProxy(value: boolean) {
  savingServerProxy.value = true;
  try {
    await setServerViaProxy(value);
  } finally {
    savingServerProxy.value = false;
  }
}

/** 目前只允许一个自建库。游戏库不在这个列表里 —— 它不是工作库 */
const folderLibrary = computed(() => modLibraries.value[0] ?? null);

/* ---------- 库重命名（就地编辑，和首页一致） ---------- */

const renamingLib = ref<string | null>(null);
const libNameDraft = ref("");
const libNameInput = ref<HTMLInputElement | null>(null);

async function startLibRename(id: string, name: string) {
  renamingLib.value = id;
  libNameDraft.value = name;
  await nextTick();
  libNameInput.value?.focus();
  libNameInput.value?.select();
}

function cancelLibRename() {
  renamingLib.value = null;
  libNameDraft.value = "";
}

/** 回车或失焦提交；名字没变、为空都当取消，不发请求 */
async function commitLibRename(id: string) {
  if (renamingLib.value !== id) return;
  const next = libNameDraft.value;
  renamingLib.value = null;
  await renameLibrary(id, next);
}

/**
 * 移除库：删除入口只在设置页（首页只保留切换/改名/打开）。
 * 必须确认一次，而且要把「磁盘文件不动」写在弹窗里——这句话比任何提示都关键。
 */
async function onRemoveLibrary(lib: Library) {
  if (lib.kind === "game") return;
  const ok = await ask({
    title: "从应用里移除这个库？",
    message: `${lib.name}\n${lib.path}`,
    detail:
      "只删掉应用内的库记录，磁盘上已下载的 MOD 一个都不会删。之后把这个目录重新添加回来，就能继续用。",
    confirmText: "移除",
    danger: true,
  });
  if (ok) await removeLibrary(lib.id);
}

/* ---------- 整库迁移 ---------- */

/** 正在迁移的库：非空时挂载迁移对话框 */
const migratingLib = ref<Library | null>(null);

/* ---------- 配置备份 ---------- */

/** 非空时挂载配置备份对话框（export / import 决定默认页签） */
const bundleMode = ref<"export" | "import" | null>(null);

function openBundle(mode: "export" | "import") {
  bundleMode.value = mode;
}

/**
 * 导入可能换了库列表、游戏目录甚至安装方式，导完把库和 MOD 列表都重拉一遍，
 * 别让人对着还在显示旧路径的界面点来点去。
 */
async function onBundleDone() {
  await refreshLibraries();
  void refresh();
}

/* ---------- 初始化 ---------- */

/** 已经在重启路上了：按钮置灰，别再点第二次 */
const resetting = ref(false);

/**
 * 初始化：删掉本机全部配置，重启回到第一次打开的样子。
 *
 * 「MOD 文件不动」这句必须在弹窗正文里写出来——不说清楚，没人敢点第二个确认。
 * 后端只负责拉起新进程、自己随后正常退出（约 0.1 秒后窗口才消失），所以这里
 * `await` 完仍会往下走一趟；演示模式就是靠这一点把提示弹出来的。
 */
async function onFactoryReset() {
  const ok = await ask({
    title: "初始化：删除全部配置并重启",
    message:
      "会删掉这台机器上这个程序的全部配置：设置、MOD 库列表、下载队列与历史、工坊收藏、" +
      "作者昵称缓存、优选节点、流量统计，以及界面记住的主题、皮肤、字号与强调色。\n\n" +
      "MOD 文件、库目录、游戏目录都不动，但正在下载和排队的任务会中断并清空。",
    detail: "删完立即重启，回到第一次打开的样子，且无法撤销。想留底请先点「导出配置」。",
    confirmText: "删除并重启",
    danger: true,
  });
  if (!ok) return;
  resetting.value = true;
  try {
    await api.factoryReset();
    // 新进程已经拉起，本进程约 0.1 秒后退出；这里只需要把按钮恢复成可点状态
    resetting.value = false;
    if (!IS_TAURI) toast.info("浏览器演示模式：没有真的删除任何东西");
  } catch (err) {
    resetting.value = false;
    toast.error(`初始化失败：${toMessage(err)}`);
  }
}

/**
 * 迁移完成：库路径已经换了，这里要把库表与 MOD 列表都重新拉一遍。
 *
 * 不刷新的话，标题栏入口和首页还显示旧路径，MOD 列表也还指着旧目录（已经被删掉），
 * 用户一操作就是「文件不存在」。
 */
async function onLibraryMigrated(outcome: MigrateOutcome) {
  const wasActive = activeLibrary.value?.id === migratingLib.value?.id;
  await refreshLibraries();
  if (wasActive) await refresh();
  const how = outcome.mode === "rename" ? "已移动" : "已复制并校验";
  toast.success(`${how}到 ${outcome.plan.target}`);
  if (outcome.plan.linked) {
    toast.error(
      `有 ${outcome.plan.linked} 个 MOD 的符号链接已失效，去 MOD 库重新应用一次清单`,
    );
  }
}

async function onDetect() {
  detecting.value = true;
  await detectGame();
  detecting.value = false;
}

/** 选游戏目录：只把路径填进输入框，仍然要点「保存」才校验 / 写盘 */
async function onBrowsePath() {
  try {
    const picked = await pickDirectory("选择 Left 4 Dead 2 游戏目录");
    if (picked) manualPath.value = picked;
  } catch (err) {
    toast.error(toMessage(err));
  }
}

/** 跳到 Windows「开发者选项」：只有符号链接用得上，开了就不用每次都过 UAC */
function openDevMode() {
  void api.openDevMode().catch((err) => toast.error(toMessage(err)));
}

async function onSavePath() {
  if (!manualPath.value.trim()) return;
  saving.value = true;
  const found = await setGameDir(manualPath.value.trim());
  if (found) manualPath.value = "";
  saving.value = false;
}

/* ---------- 网络设置：全局代理（兜底） + Steam 浏览加速 ---------- */

// 保存的全局代理模式变化时面板跟着切过去（保存代理地址会自动切到 http，清空则回到 none）
watch(
  proxyMode,
  (mode) => {
    proxyTab.value = mode;
  },
  { immediate: true },
);

/** 卡片右上角状态徽标：Steam 浏览加速运行状态优先，其次全局代理 */
const networkBadge = computed(() => {
  if (steamAccel.value) {
    if (accel.value?.running) return { text: "Steam 浏览加速 · 运行中", cls: "ok" };
    if (accel.value?.error) return { text: "Steam 浏览加速 · 未运行", cls: "bad" };
    return { text: "Steam 浏览加速", cls: "" };
  }
  if (proxyMode.value === "http") {
    return proxy.value ? { text: "HTTP 代理", cls: "ok" } : { text: "HTTP 代理未配置", cls: "bad" };
  }
  return { text: "无代理", cls: "" };
});

/** 真正写后端并切换全局代理；返回是否成功 */
async function applyProxyMode(mode: ProxyMode): Promise<boolean> {
  savingProxyMode.value = true;
  netReport.value = null;
  try {
    const fresh = await setProxyMode(mode);
    if (!fresh) return false;
    void onNetCheck();
    return true;
  } finally {
    savingProxyMode.value = false;
  }
}

/** 点「全局代理」两档之一（无代理 / HTTP 代理） */
async function onPickProxyMode(mode: ProxyMode) {
  if (savingProxyMode.value) return;
  if (mode === "http") {
    // HTTP 代理要先有地址：没保存过地址就先把表单露出来，保存地址时自动启用
    const wasTab = proxyTab.value;
    proxyTab.value = "http";
    if (proxy.value && proxyMode.value !== "http") {
      if (!(await applyProxyMode("http"))) proxyTab.value = wasTab;
    }
    return;
  }
  const wasTab = proxyTab.value;
  proxyTab.value = "none";
  if (proxyMode.value === "none") return;
  if (!(await applyProxyMode("none"))) proxyTab.value = wasTab;
}

async function onSaveProxy(value?: string) {
  const target = value ?? proxyInput.value;
  savingProxy.value = true;
  // 改了代理，上一份结论立刻过期：清掉重测，用户就能看到「现在到底通不通」
  netReport.value = null;
  const saved = await setProxy(target);
  const done = saved !== null || !target.trim();
  if (done) proxyInput.value = "";
  savingProxy.value = false;
  if (done) void onNetCheck();
}

/** 保存代理账号密码（用户名留空 = 不需要认证） */
async function onSaveProxyAuth() {
  savingProxyAuth.value = true;
  try {
    await setProxyAuth(proxyUserDraft.value, proxyPassDraft.value);
    proxyPassDraft.value = "";
  } finally {
    savingProxyAuth.value = false;
  }
}

/** 取消代理认证：清两个字段，地址不动 */
async function onSaveProxyAuthClear() {
  savingProxyAuth.value = true;
  try {
    const done = await setProxyAuth("", "");
    if (done !== null) {
      proxyUserDraft.value = "";
      proxyPassDraft.value = "";
    }
  } finally {
    savingProxyAuth.value = false;
  }
}

/* ---------- Steam 浏览加速 ---------- */

const accel = ref<AccelStatus | null>(null);
const accelBusy = ref(false);
let accelTimer: number | null = null;

async function loadAccel() {
  try {
    accel.value = await api.accelStatus();
  } catch {
    // 状态查询失败不打断设置页，保留上一次的快照
  }
}

/** 切换 Steam 浏览加速开关（关闭 / 启用）；启用时自动打开 IP 优选并从中获取 IP */
async function onPickSteamAccel(enabled: boolean) {
  if (savingAccel.value || accelBusy.value) return;
  if (steamAccel.value === enabled) return;
  savingAccel.value = true;
  netReport.value = null;
  try {
    const fresh = await setSteamAccel(enabled);
    if (!fresh) return;
    void loadAccel();
    void refreshCdn();
    void onNetCheck();
  } finally {
    savingAccel.value = false;
  }
}

/**
 * 切换 IP 优选独立开关。
 *
 * 关闭时后端会级联关掉 Steam 浏览加速，并把下载出口从「IP 优选」切回「跟随网络设置」，
 * 所以这里也刷新加速状态与网络测试，避免卡片上残留旧结论。
 */
async function onToggleIpOptimize(enabled: boolean) {
  if (savingIpOptimize.value || enabled === ipOptimize.value) return;
  savingIpOptimize.value = true;
  netReport.value = null;
  try {
    const fresh = await setIpOptimize(enabled);
    if (!fresh) return;
    void refreshCdn();
    // 启用时立刻跑一轮测速，不必等缓存过期
    if (enabled) void measureCdn();
    if (!fresh.steamAccel) void loadAccel();
    void onNetCheck();
  } finally {
    savingIpOptimize.value = false;
  }
}

// 只在设置页可见时轮询；运行中每 2.5 秒刷一次请求数，关闭时清掉定时器
watch(
  () => props.active,
  (on) => {
    if (accelTimer !== null) {
      window.clearInterval(accelTimer);
      accelTimer = null;
    }
    if (!on) return;
    void loadAccel();
    accelTimer = window.setInterval(() => {
      if (accel.value?.running && !accelBusy.value) void loadAccel();
    }, 2500);
  },
  { immediate: true },
);

/**
 * 跑一轮网络测试。
 *
 * 七条链路后端并行探，最长 10 秒；这里只负责转圈和接结果。
 * 失败（命令层出错，比如状态锁拿不到）不算「某条不通」，单独一行报出来——
 * 把整页刷成红色会让人以为网全断了。
 */
async function onNetCheck() {
  if (netBusy.value) return;
  netBusy.value = true;
  netCheckError.value = "";
  try {
    netReport.value = await netCheck();
  } catch (err) {
    netCheckError.value = toMessage(err);
    netReport.value = null;
  } finally {
    netBusy.value = false;
  }
}

/** 表头那枚状态：未测 / 测试中 / 几条不通 / 全部连通 */
const netBadge = computed(() => {
  if (netBusy.value) return { text: "测试中", cls: "" };
  const rep = netReport.value;
  if (!rep) return { text: "未测试", cls: "" };
  if (rep.failed > 0) return { text: `${rep.failed} 条不通`, cls: "bad" };
  return { text: "全部连通", cls: "ok" };
});

/**
 * 切换访问模式。
 *
 * 匿名模式下 Key 框是锁着的（这个模式压根不用 Key）；点「API 模式」时若还没有 Key，
 * 不直接切模式，而是先 unlock 输入框并把焦点送进去——切过去却没 Key 在后端是个坏状态。
 * 填好保存会走 `onSaveSteamKey`，那里再真正切到 API 模式。
 */
async function onSetRequestMode(mode: "anonymous" | "own_key") {
  if (savingMode.value) return;

  if (mode === REQUEST_MODE_ANONYMOUS) {
    // 已经解锁等填 Key 的话，再点「匿名模式」等于放弃这次输入
    if (requestMode.value === REQUEST_MODE_ANONYMOUS) {
      if (keyEntryUnlocked.value) {
        keyEntryUnlocked.value = false;
        steamKeyEditing.value = false;
        steamKeyDraft.value = "";
        steamKeyResult.value = null;
      }
      return;
    }
    savingMode.value = true;
    try {
      await setRequestMode(REQUEST_MODE_ANONYMOUS, null);
    } finally {
      savingMode.value = false;
    }
    return;
  }

  if (requestMode.value === REQUEST_MODE_OWN_KEY) return;

  if (!steamKeyDraft.value.trim() && !steamApiKey.value) {
    keyEntryUnlocked.value = true;
    await nextTick();
    steamKeyInput.value?.focus();
    return;
  }

  savingMode.value = true;
  try {
    await setRequestMode(REQUEST_MODE_OWN_KEY, steamKeyDraft.value.trim() || null);
  } finally {
    savingMode.value = false;
  }
}

async function onSaveSteamKey(value?: string) {
  if (!keyEditable.value) return;
  const target = (value ?? steamKeyDraft.value).trim();
  savingSteamKey.value = true;
  steamKeyResult.value = null;
  try {
    // 匿名模式解锁后填的 Key：保存即生效，顺手把模式切过去，
    // 免得填完以为生效了、实际请求还在走匿名通道。
    if (target && requestMode.value !== REQUEST_MODE_OWN_KEY) {
      const fresh = await setRequestMode(REQUEST_MODE_OWN_KEY, target);
      if (fresh) {
        keyEntryUnlocked.value = false;
        steamKeyEditing.value = false;
        steamKeyDraft.value = target;
        showSteamKey.value = false;
      }
      return;
    }
    const configured = await setSteamKey(target);
    if (configured !== null) {
      keyEntryUnlocked.value = false;
      steamKeyEditing.value = false;
      steamKeyDraft.value = configured ? target : "";
      showSteamKey.value = false;
    }
  } finally {
    savingSteamKey.value = false;
  }
}

async function onVerifySteamKey() {
  if (!keyEditable.value) return;
  verifyingSteamKey.value = true;
  steamKeyResult.value = null;
  try {
    steamKeyResult.value = await verifySteamKey(steamKeyDraft.value.trim() || null);
  } catch (err) {
    steamKeyResult.value = { ok: false, latencyMs: 0, message: toMessage(err) };
  } finally {
    verifyingSteamKey.value = false;
  }
}

/* ---------- 游戏启动参数 ---------- */

/** 输入框里的原文；存盘时统一按「切分再拼回」的方式折叠空白 */
const argsDraft = ref("");
const argsSaving = ref(false);
const argsDirty = ref(false);
const launching = ref(false);
/** 正在把启动选项写进 Steam 的 localconfig.vdf */
const syncingSteam = ref(false);
/** 防抖句柄：连续敲字只在停手 600ms 后写一次配置 */
let argsTimer: number | null = null;

const argTokens = computed(() => splitArgs(argsDraft.value));
const argRows = computed(() => previewArgs(argTokens.value));
/** 给 Steam 的那一串：带空格的值统一加双引号，和游戏进程实际收到的保持一致 */
const optionLine = computed(() => joinArgs(argTokens.value));
const exePath = computed(() =>
  location.value?.gameDir
    ? `${upperDrive(location.value.gameDir)}\\left4dead2.exe`
    : "left4dead2.exe",
);
/** 文件与数据里的两条绝对路径：都挂在游戏目录上，跟当前是哪个库无关 */
const addonsPath = computed(() => location.value?.addonsDir ?? "");
const addonlistPath = computed(() =>
  location.value?.dataDir ? `${location.value.dataDir}\\addonlist.txt` : "",
);
const commandLine = computed(() =>
  optionLine.value ? `${exePath.value} ${optionLine.value}` : exePath.value,
);

/** 浏览器/WebView2 侧能直接读到的运行环境参数 */
const online = ref(typeof navigator !== "undefined" ? navigator.onLine : true);
const dpr = computed(() => (typeof window !== "undefined" ? window.devicePixelRatio || 1 : 1));
const systemLang = computed(() => (typeof navigator !== "undefined" ? navigator.language : "—"));
const timeZone = computed(() => {
  try {
    return Intl.DateTimeFormat().resolvedOptions().timeZone || "—";
  } catch {
    return "—";
  }
});
const cpuCores = computed(() =>
  typeof navigator !== "undefined" && navigator.hardwareConcurrency
    ? `${navigator.hardwareConcurrency} 核`
    : "—",
);

function onOnlineChange() {
  online.value = navigator.onLine;
}

/** 「关于」卡片里的运行环境参数列表，只展示有值的项 */
const envRows = computed(() => {
  const rows: Array<{ label: string; value: string; mono?: boolean }> = [
    { label: "操作系统", value: osVersion.value, mono: true },
    { label: "系统架构", value: cpuArch.value, mono: true },
    { label: "应用版本", value: appVersion.value ? `v${appVersion.value}` : "—", mono: true },
    { label: "WebView2", value: webview2Version.value, mono: true },
    { label: "界面缩放", value: `${dpr.value}×`, mono: true },
    { label: "系统语言", value: systemLang.value, mono: true },
    { label: "时区", value: timeZone.value, mono: true },
    { label: "网络状态", value: online.value ? "在线" : "离线" },
    { label: "CPU 逻辑核数", value: cpuCores.value, mono: true },
    { label: "总内存", value: totalMemory.value, mono: true },
  ];
  return rows.filter((r) => r.value && r.value !== "—");
});

// 配置读回来时填进输入框；用户已经在编辑（dirty）就别覆盖他——后端返回慢一点会吞掉刚敲的字
watch(
  launchOptions,
  (saved) => {
    if (!argsDirty.value && saved !== argsDraft.value) argsDraft.value = saved;
  },
  { immediate: true },
);

// Steam Key 同理：配置读回来先填上，用户正在编辑就不覆盖
watch(
  steamApiKey,
  (saved) => {
    if (!steamKeyEditing.value) steamKeyDraft.value = saved ?? "";
  },
  { immediate: true },
);

// 刚切到 API 模式时把已保存的 Key 填回草稿，用户能直接改/验证；
// 回到匿名模式就把输入框重新锁上、草稿清空——那个模式下 Key 不生效，留着只会误导
watch(requestMode, (mode) => {
  if (mode === REQUEST_MODE_OWN_KEY) {
    keyEntryUnlocked.value = false;
    if (!steamKeyEditing.value) steamKeyDraft.value = steamApiKey.value ?? "";
    return;
  }
  keyEntryUnlocked.value = false;
  steamKeyEditing.value = false;
  steamKeyDraft.value = "";
  showSteamKey.value = false;
  steamKeyResult.value = null;
});

// 中转地址只有一个输入框、没有「编辑中」状态：配置变了直接覆盖草稿。
// 直连时草稿留空——输入框里显示 "direct" 会让人以为是半截地址；
// 配置里是空串（= 内置中转）时回显内置地址，显示的就是当前真正在用的那个。
watch(
  workshopRelay,
  (saved) => {
    const raw = (saved ?? "").trim();
    relayDraft.value =
      raw.toLowerCase() === WORKSHOP_RELAY_DIRECT ? "" : raw || DEFAULT_WORKSHOP_RELAY;
  },
  { immediate: true },
);

// 代理账号同理：设置读回来先填上，用户改过就不再覆盖
watch(
  proxyUsername,
  (saved) => {
    if (!proxyUserDraft.value) proxyUserDraft.value = saved ?? "";
  },
  { immediate: true },
);

onMounted(() => {
  window.addEventListener("online", onOnlineChange);
  window.addEventListener("offline", onOnlineChange);
});

onBeforeUnmount(() => {
  window.removeEventListener("online", onOnlineChange);
  window.removeEventListener("offline", onOnlineChange);
  if (argsTimer !== null) window.clearTimeout(argsTimer);
  // 切走页面时别把刚敲的字丢掉：防抖还没到点就手动补一次
  if (argsDirty.value) void saveArgs();
  // 录制中切走页面会把键盘整个吞掉，务必摘掉监听
  stopRecordShortcut();
  stopNetStats();
  if (accelTimer !== null) {
    window.clearInterval(accelTimer);
    accelTimer = null;
  }
});

function argsOfGroup(group: LaunchGroup) {
  return LAUNCH_ARGS.filter((arg) => arg.group === group);
}

function onArgsInput() {
  argsDirty.value = true;
  if (argsTimer !== null) window.clearTimeout(argsTimer);
  argsTimer = window.setTimeout(() => void saveArgs(), 600);
}

async function saveArgs() {
  if (!argsDirty.value) return;
  argsTimer = null;
  argsSaving.value = true;
  const saved = await setLaunchOptions(joinArgs(splitArgs(argsDraft.value)));
  argsSaving.value = false;
  if (saved === null) return;
  // 用后端折叠过的结果回填，输入法里夹出来的多余空格也一起收干净
  argsDraft.value = saved;
  argsDirty.value = false;
}

function onToggleArg(arg: LaunchArg) {
  argsDraft.value = toggleArg(argsDraft.value, arg);
  onArgsInput();
}

function onClearArgs() {
  argsDraft.value = "";
  onArgsInput();
}

/**
 * 复制参数框里的原文。
 *
 * 和下面「复制启动选项」不是一回事：那个复制的是整理过的选项串（引号补齐、
 * 多余空格去掉），是给 Steam 的启动选项用的；这里复制用户自己写的原文，
 * 一个字都不动，方便发给别人或存进笔记。
 */
async function onCopyArgs() {
  const text = argsDraft.value.trim();
  if (!text) return;
  if (await copyText(text)) {
    toast.success("参数已复制");
  } else {
    toast.error("复制失败，可以手动选中这段参数复制");
  }
}

async function onCopyOptions() {
  if (!optionLine.value) return;
  if (await copyText(optionLine.value)) {
    toast.success("启动选项已复制，粘到 Steam 的启动选项里即可");
  } else {
    toast.error("复制失败，可以手动选中那一串复制");
  }
}

async function onLaunchGame() {
  launching.value = true;
  try {
    // 不管有没有参数都直接起 exe；只有直接起走不通时才退回 Steam 协议
    const report = await api.launchGame(argsDraft.value);
    if (report.note) {
      toast.info(report.note);
    } else if (report.via === "exe") {
      toast.success(
        report.args.length ? `已用 ${report.args.length} 个参数启动游戏` : "已启动游戏（未附加参数）",
      );
    } else {
      toast.success("已通过 Steam 启动游戏");
    }
  } catch (err) {
    toast.error(toMessage(err));
  } finally {
    launching.value = false;
  }
}

/**
 * 把当前这串写进 Steam 的启动选项。
 *
 * 不是改本应用的设置（那个是自动保存的），而是直接动 Steam 账号下的
 * `localconfig.vdf`：这样从 Steam 客户端启动也带同样的参数。Steam 必须完全退出，
 * 否则它退出时会把内存里的旧值写回去——这点在确认框里先说清楚。
 */
async function onSyncToSteam() {
  const line = optionLine.value;
  const ok = await ask({
    title: "写入 Steam 启动选项？",
    message: line
      ? `把这一串写进 Steam：\n${line}`
      : "当前没填参数：会把 Steam 里现有的启动选项清空。",
    detail:
      "会修改 Steam 账号下的 localconfig.vdf，写入前自动备份。" +
      "Steam 必须完全退出（托盘 → 退出），否则它退出时会把旧值写回去。",
    confirmText: "写入",
  });
  if (!ok) return;
  syncingSteam.value = true;
  try {
    const report = await api.syncSteamLaunchOptions(line);
    if (!report.changed) {
      toast.info("Steam 里本来就是这串，不用改");
    } else {
      const overwritten =
        report.previous && report.previous !== line ? `（原来：${report.previous}）` : "";
      toast.success(
        line
          ? `已写入 Steam 启动选项，下次从 Steam 启动就生效${overwritten}`
          : `已清空 Steam 里的启动选项${overwritten}`,
      );
    }
  } catch (err) {
    toast.error(toMessage(err));
  } finally {
    syncingSteam.value = false;
  }
}
</script>

<template>
  <section ref="viewEl" class="view">
    <header class="head">
      <div>
        <h1>设置</h1>
        <p class="sub">外观与字号、MOD 显示方式、工坊下载、游戏目录、启动参数与配置存储</p>
      </div>
    </header>

    <div class="view-inner">
      <!-- 分区目录：钉在左侧，纵向单列，滚到哪儿哪条亮 -->
      <nav ref="navEl" class="sec-nav" aria-label="设置分区">
        <button
          v-for="sec in SECTIONS"
          :key="sec.key"
          class="sec-chip"
          :data-key="sec.key"
          :class="{ on: activeSec === sec.key }"
          :title="sec.full"
          :aria-current="activeSec === sec.key ? 'true' : undefined"
          @click="jumpSec(sec.key)"
        >
          {{ sec.label }}
        </button>
      </nav>

      <div class="stack">
        <!-- 访问模式 -->
        <div data-sec="api-mode" class="card panel">
          <div class="panel-head">
            <div class="panel-title">
              <Icon name="shield" :size="16" />
              <h2>访问模式</h2>
            </div>
            <span class="status" :class="requestMode === REQUEST_MODE_OWN_KEY ? 'ok' : ''">
              {{ requestMode === REQUEST_MODE_OWN_KEY ? "API" : "匿名" }}
            </span>
          </div>

          <div id="set-request-mode" class="field">
            <label class="label">工坊与服务器列表用哪种方式读取</label>
            <div class="threads">
              <button
                class="thread-btn"
                :class="{ active: requestMode === REQUEST_MODE_ANONYMOUS }"
                :aria-pressed="requestMode === REQUEST_MODE_ANONYMOUS"
                :disabled="savingMode"
                @click="onSetRequestMode(REQUEST_MODE_ANONYMOUS)"
              >
                匿名模式
              </button>
              <button
                class="thread-btn"
                :class="{
                  active: requestMode === REQUEST_MODE_OWN_KEY,
                  pending: keyEntryUnlocked,
                }"
                :aria-pressed="requestMode === REQUEST_MODE_OWN_KEY"
                :title="keyEntryUnlocked ? '在下面填入 Key 并保存，就会切到 API 模式' : undefined"
                :disabled="savingMode"
                @click="onSetRequestMode(REQUEST_MODE_OWN_KEY)"
              >
                API 模式
              </button>
            </div>
            <p class="note">
              <strong>匿名模式</strong>不用申请 Key：工坊与服务器列表走内置中转，工坊详情走匿名接口，装上就能用。
            </p>
            <p class="note warn">
              <strong>API 模式</strong>下工坊浏览、详情和服务器列表都会带上你自己的 Key。
              Key 失效或限流会<strong>直接报错，不会自动退回匿名</strong>；这个模式需要本机能够直连 Steam 接口，
              连不上时请到下面的「网络设置」配置代理或开启 Steam 浏览加速。
            </p>
          </div>

          <div id="set-steam-key" class="field" :class="{ muted: !keyEditable }">
            <label class="label">Steam Web API Key（API 模式使用）</label>
            <div class="row key-row">
              <div class="pass-wrap">
                <input
                  ref="steamKeyInput"
                  v-model="steamKeyDraft"
                  class="input mono"
                  :type="showSteamKey ? 'text' : 'password'"
                  :placeholder="keyEditable ? '32 位十六进制 Key' : '切到 API 模式后可填写'"
                  spellcheck="false"
                  autocomplete="off"
                  :disabled="!keyEditable"
                  @input="steamKeyEditing = true"
                  @keydown.enter="onSaveSteamKey()"
                />
                <button
                  class="icon-btn tiny pass-eye"
                  type="button"
                  :disabled="!keyEditable"
                  :title="showSteamKey ? '隐藏密钥' : '显示密钥'"
                  @click="showSteamKey = !showSteamKey"
                >
                  <Icon :name="showSteamKey ? 'eye-off' : 'eye'" :size="13" />
                </button>
              </div>
              <button
                class="btn"
                :disabled="!keyEditable || savingSteamKey || !steamKeyDraft.trim()"
                @click="onSaveSteamKey()"
              >
                {{ savingSteamKey ? "保存中…" : "保存" }}
              </button>
              <button
                class="btn"
                :disabled="!keyEditable || verifyingSteamKey || !steamKeyDraft.trim()"
                @click="onVerifySteamKey"
              >
                {{ verifyingSteamKey ? "验证中…" : "验证密钥" }}
              </button>
              <button
                v-if="steamApiKey"
                class="btn btn-ghost"
                :disabled="!keyEditable || savingSteamKey"
                @click="onSaveSteamKey('')"
              >
                清除
              </button>
            </div>
            <p v-if="!keyEditable" class="note">
              匿名模式不用 Key，输入框锁着。点上面的<strong>「API 模式」</strong>就能填写，
              保存后自动切过去。
            </p>
            <p v-else class="note">
              保存 Key 会自动切到 API 模式；清除 Key 会回到匿名模式。Key 无效、限流或额度用尽会明确报错，
              不再自动退回匿名接口。
            </p>
            <button
              v-if="keyEditable"
              class="btn btn-sm apply-key-btn"
              @click="api.openUrl('https://steamcommunity.com/dev/apikey')"
            >
              去 Steam 申请密钥
            </button>
            <Transition
              name="expand"
              @enter="onExpandEnter"
              @after-enter="onExpandAfter"
              @leave="onExpandLeave"
              @after-leave="onExpandAfter"
            >
              <p v-if="keyEditable" class="note faint">
                密钥明文保存在本机 <code class="mono">settings.json</code>（和代理密码一样，不上传）。
                中文标题与简介仍来自工坊网页——Steam 不会机器翻译作者原文。
              </p>
            </Transition>
            <p v-if="verifyingSteamKey" class="probe">
              <Icon name="refresh" :size="13" class="spin" />
              正在连 Steam 验证 Key…（最长 8 秒）
            </p>
            <p v-else-if="steamKeyResult" class="probe" :class="steamKeyResult.ok ? 'ok' : 'bad'">
              <Icon :name="steamKeyResult.ok ? 'check' : 'alert'" :size="13" />
              {{ steamKeyResult.message }}
              <i v-if="steamKeyResult.latencyMs">{{ steamKeyResult.latencyMs }} ms</i>
            </p>
          </div>
        </div>

        <!-- 外观 -->
        <div data-sec="appearance" class="card panel">
          <div class="panel-head">
            <div class="panel-title">
              <Icon name="palette" :size="16" />
              <h2>外观</h2>
            </div>
            <span class="chip">{{ currentTheme.label }}</span>
          </div>

          <!-- 明暗：同一套皮肤下的浅色 / 深色两版 -->
          <div class="field">
            <label class="label">明暗</label>
            <div class="skins">
              <button
                v-for="item in themes"
                :key="item.key"
                class="skin-card"
                :class="[`preview-${item.key}`, { active: theme === item.key }]"
                :aria-pressed="theme === item.key"
                @click="setTheme(item.key, $event)"
              >
                <span class="skin-preview" aria-hidden="true">
                  <span class="sp-side">
                    <i class="dot" />
                    <i />
                    <i />
                  </span>
                  <span class="sp-main">
                    <span class="sp-title" />
                    <span class="sp-cards"><i /><i /><i /></span>
                  </span>
                </span>
                <span class="skin-meta">
                  <Icon :name="item.key === 'light' ? 'sun' : 'moon'" :size="13" />
                  <strong>{{ item.label }}</strong>
                  <em>{{ item.hint }}</em>
                  <Icon v-if="theme === item.key" name="check" :size="14" class="skin-check" />
                </span>
              </button>
            </div>
            <p class="note">切换立即生效，并会在下次启动时保留。默认使用浅色。</p>
          </div>

          <!-- 配色 -->
          <div class="field">
            <label class="label">配色</label>
            <div class="accents">
              <button
                v-for="a in accents"
                :key="a.key"
                class="accent-btn"
                :class="{ active: accent === a.key }"
                :aria-pressed="accent === a.key"
                :title="a.hint"
                @click="setAccent(a.key)"
              >
                <span
                  class="accent-dot"
                  :class="{ custom: a.key === 'custom', liubai: a.key === 'liubai' }"
                  aria-hidden="true"
                  :style="
                    a.key === 'custom'
                      ? undefined
                      : { background: `linear-gradient(135deg, ${a.from}, ${a.to})` }
                  "
                />
                <span class="accent-name">{{ a.label }}</span>
                <Icon v-if="accent === a.key" name="check" :size="12" class="accent-check" />
              </button>
            </div>

            <Transition
              name="expand"
              @enter="onExpandEnter"
              @after-enter="onExpandAfter"
              @leave="onExpandLeave"
              @after-leave="onExpandAfter"
            >
              <div v-if="accent === 'custom'" class="expand-wrap">
                <AccentPicker
                  :a="custom.a"
                  :b="custom.b"
                  @update:a="applyCustomA"
                  @update:b="applyCustomB"
                />
              </div>
            </Transition>

            <p v-if="accent === 'custom'" class="note">
              调色板里拖一下就立刻生效，改坏了可以
              <button type="button" class="reset-link" @click="resetCustomPair()">恢复默认</button>
              。深色下亮的那一档会自动提亮，暗底上也看得清。
            </p>
            <p v-else class="note">
              只换主色和背景光斑，玻璃质感、圆角、阴影都不动；切到深色会自动换成更亮的一档。
            </p>
          </div>

          <div class="field">
            <label class="label">字体</label>
            <FontPicker />
            <p class="note">
              选系统已安装的字体，或导入外部字体文件（ttf / otf / woff / woff2，会复制进配置目录的
              <code class="mono">fonts</code> 文件夹，原文件不动）。系统字体列表默认不读取，省内存和启动开销，
              点列表里的<strong>加载</strong>按钮才会枚举。列表里每一项都按自己的字体预览，点一下立刻生效；
              等宽字体（代码、路径）不受影响。
            </p>
          </div>

          <div class="field">
            <label class="label">字号</label>
            <div class="font-scale">
              <button
                v-for="f in fontScales"
                :key="f.key"
                class="font-btn"
                :class="{ active: fontScale === f.key }"
                :aria-pressed="fontScale === f.key"
                @click="setFontScale(f.key)"
              >
                <span class="font-demo" :style="{ fontSize: `${13 * f.zoom}px` }">Aa</span>
                <span class="font-label">{{ f.label }}</span>
                <span class="font-hint">{{ f.hint }}</span>
              </button>
            </div>

            <!-- 滑块：预设档之间按 1% 步进连续调；拖动只动这行预览，松手才应用到整页 -->
            <div class="zoom-slider">
              <span class="zoom-end">{{ zoomMinPct }}%</span>
              <input
                class="zoom-range"
                type="range"
                :min="zoomMinPct"
                :max="zoomMaxPct"
                step="1"
                :value="zoomPercent"
                :style="{ '--zoom-fill': zoomFill }"
                aria-label="界面缩放比例"
                title="拖动细调，松手生效，双击回到 100%"
                @mousedown.prevent
                @pointerdown="onZoomPointerDown"
                @dblclick="setZoom(1)"
                @input="onZoomInput"
              />
              <span class="zoom-end">{{ zoomMaxPct }}%</span>
              <span class="zoom-value">{{ zoomPercent }}%</span>
            </div>
            <div class="zoom-preview-row" aria-hidden="true">
              <span class="zoom-preview-label">预览</span>
              <span class="zoom-preview" :style="zoomPreviewStyle">安全屋 SafeRoom · 字号预览 Aa 0123</span>
            </div>
            <p class="note">
              整体缩放界面（文字、间距、封面一起变），而不是只放大文字——只放大字会把按钮和卡片撑破。
              也可以拖动上面的滑块在 {{ zoomMinPct }}%–{{ zoomMaxPct }}% 之间细调，拖动时预览文字实时跟着变、
              松手应用到整个界面，正好落在预设档上时按钮会跟着高亮。
            </p>
          </div>

          <!-- 切页动画：五种效果，时长和曲线都能调；预览框复用真实切页的那套 CSS -->
          <div class="field">
            <label class="label">切页动画</label>
            <div class="pm-effects">
              <button
                v-for="m in MOTION_EFFECTS"
                :key="m.key"
                class="pm-effect"
                :class="{ active: pageMotionEffect === m.key }"
                :aria-pressed="pageMotionEffect === m.key"
                :title="m.hint"
                @click="setPageMotionEffect(m.key)"
              >
                <strong>{{ m.label }}</strong>
                <em>{{ m.hint }}</em>
              </button>
            </div>

            <div class="pm-tune">
              <label class="pm-tune-row">
                <span class="pm-key">时长</span>
                <input
                  class="pm-range"
                  type="range"
                  :min="MOTION_MS_MIN"
                  :max="MOTION_MS_MAX"
                  step="20"
                  :value="pageMotionMs"
                  @input="onMotionMsInput"
                  @change="onMotionMsCommit"
                />
                <span class="mono pm-val">{{ pageMotionMs }} ms</span>
              </label>
              <div class="pm-tune-row">
                <span class="pm-key">缓动</span>
                <div class="pm-eases">
                  <button
                    v-for="e in MOTION_EASES"
                    :key="e.key"
                    class="pm-ease"
                    :class="{ active: pageMotionEase === e.key }"
                    :aria-pressed="pageMotionEase === e.key"
                    :title="e.hint"
                    @click="setPageMotionEase(e.key)"
                  >
                    {{ e.label }}
                  </button>
                </div>
              </div>
            </div>

            <div ref="motionBox" class="pm-demo" aria-hidden="true">
              <div class="pm-demo-page">
                <span class="pm-demo-bar"><i /><i /><i /></span>
                <span class="pm-demo-title" />
                <span class="pm-demo-line" />
                <span class="pm-demo-line short" />
              </div>
            </div>
            <div class="pm-demo-foot">
              <p class="note">
                预览和真正切页用的是同一套规则。视差方向跟着导航顺序走，擦入固定从左往右；
                模糊是每帧重绘，MOD 库那种长列表切过去可能会掉一帧。
              </p>
              <button class="pm-play" type="button" @click="playMotionPreview">预览</button>
            </div>
          </div>

          <div class="field">
            <label class="label">MOD 列表显示方式</label>
            <div class="mode-list">
              <button
                v-for="mode in viewModes"
                :key="mode.key"
                class="mode-btn"
                :class="{ active: viewMode === mode.key }"
                :aria-pressed="viewMode === mode.key"
                @click="setViewMode(mode.key)"
              >
                <Icon :name="mode.icon" :size="16" />
                <strong>{{ mode.label }}</strong>
                <em>{{ mode.hint }}</em>
                <Icon v-if="viewMode === mode.key" name="check" :size="13" class="mode-check" />
              </button>
            </div>
            <p class="note">MOD 库页面的工具栏里也有同一组按钮，可以随时切换。</p>
          </div>

          <!-- 封面填充方式：四个位置各一份，每处两种（裁切填满 / 完整显示） -->
          <div class="field">
            <label class="label">封面填充方式</label>
            <div class="fit-list">
              <div v-for="t in COVER_FIT_TARGETS" :key="t.key" class="fit-row">
                <div class="fit-name">
                  <strong>{{ t.label }}</strong>
                  <em>{{ t.desc }}</em>
                </div>
                <div class="threads">
                  <button
                    v-for="o in COVER_FIT_OPTIONS"
                    :key="o.key"
                    class="thread-btn"
                    :class="{ active: coverFit[t.key] === o.key }"
                    :aria-pressed="coverFit[t.key] === o.key"
                    :title="o.hint"
                    @click="setCoverFit(t.key, o.key)"
                  >
                    {{ o.label }}
                  </button>
                </div>
              </div>
            </div>
            <p class="note">
              「裁切填满」铺满格子但会切掉图片边缘；「完整显示」整张露出来，工坊封面会垫一层同一张图的模糊底图，
              其它位置比例不合时在格子里留底色。四个位置分开设，是因为它们的格子形状本来就不一样：
              卡片是 16:9 的大格，表格行只有 34×34——同一个值放这两处，效果会差很远。
            </p>
          </div>
        </div>

        <!-- 显示与筛选 -->
        <div data-sec="display" class="card panel">
          <div class="panel-head">
            <div class="panel-title">
              <Icon name="filter" :size="16" />
              <h2>显示与筛选</h2>
            </div>
            <span class="chip">{{ tagLang === "zh" ? "中文标签" : "英文标签" }}</span>
          </div>

          <div class="field">
            <label class="label">标签语言</label>
            <div class="mode-list">
              <button
                v-for="item in TAG_LANGS"
                :key="item.key"
                class="mode-btn"
                :class="{ active: tagLang === item.key }"
                :aria-pressed="tagLang === item.key"
                @click="saveUiPrefs({ tagLang: item.key })"
              >
                <Icon name="tag" :size="15" />
                <strong>{{ item.label }}</strong>
                <em>{{ item.hint }}</em>
                <Icon v-if="tagLang === item.key" name="check" :size="13" class="mode-check" />
              </button>
            </div>
          </div>

          <div class="field">
            <label class="label">标签来源</label>
            <div class="mode-list">
              <button
                v-for="item in TAG_SOURCES"
                :key="item.key"
                class="mode-btn"
                :class="{ active: tagSource === item.key }"
                :aria-pressed="tagSource === item.key"
                @click="setTagSource(item.key)"
              >
                <Icon :name="item.icon" :size="15" />
                <strong>{{ item.label }}</strong>
                <em>{{ item.hint }}</em>
                <Icon v-if="tagSource === item.key" name="check" :size="13" class="mode-check" />
              </button>
            </div>
            <p class="note">
              内容分析扫描 vpk 目录树得出，不联网、不额外读盘；两套标签都保留，切换会同步影响列表、筛选浮层和 MOD 详情，可随时切回。
            </p>
          </div>

          <div class="field">
            <label class="label">标题与简介语言</label>
            <div class="mode-list">
              <button
                v-for="item in TEXT_LANGS"
                :key="item.key"
                class="mode-btn"
                :class="{ active: modTextLang === item.key }"
                :aria-pressed="modTextLang === item.key"
                @click="saveUiPrefs({ modTextLang: item.key })"
              >
                <Icon name="file" :size="15" />
                <strong>{{ item.label }}</strong>
                <em>{{ item.hint }}</em>
                <Icon v-if="modTextLang === item.key" name="check" :size="13" class="mode-check" />
              </button>
            </div>
            <p class="note">
              工坊物品有两套文字：接口给的原文（多数作者写英文）和工坊网页上的中文标题 / 简介。
              下载时两份都写进 MOD 自己的
              <span class="mono">meta.json</span>，这里只决定列表和详情显示哪一套；
              中文那份缺失时自动回落原文，不会显示空白。
            </p>
          </div>

          <div class="field">
            <label class="label">启动后默认打开</label>
            <select
              class="input start-view-select"
              :value="startView"
              title="启动后默认打开"
              @change="onStartViewChange"
            >
              <option v-for="v in startViewOptions" :key="v.key" :value="v.key">
                {{ v.label }}
              </option>
            </select>
            <p class="note">下次启动直接落在这一页。</p>
          </div>

          <div class="field">
            <label class="label">点关闭按钮时</label>
            <div class="strategy">
              <button
                v-for="b in CLOSE_BEHAVIORS"
                :key="b.value"
                class="strategy-btn"
                :class="{ active: closeBehavior === b.value }"
                :aria-pressed="closeBehavior === b.value"
                @click="setCloseBehavior(b.value)"
              >
                <span class="strategy-name">{{ b.label }}</span>
                <span class="strategy-hint">{{ b.hint }}</span>
              </button>
            </div>
            <p class="note">
              收进托盘时程序继续在后台跑，下载队列、深链监听、托盘菜单都不受影响，点托盘图标就回来。
              选「完全退出」则直接关掉进程——<strong>不管选哪个，退出前只要还有下载没跑完，都会先弹一次确认</strong>。
            </p>
          </div>

          <div class="field">
            <label class="label">服务器搜索默认区域</label>
            <div class="threads">
              <button
                v-for="r in SERVER_REGIONS"
                :key="r.key"
                class="thread-btn"
                :class="{ active: serverRegion === r.key }"
                :aria-pressed="serverRegion === r.key"
                @click="saveUiPrefs({ serverRegion: r.key })"
              >
                {{ r.label }}
              </button>
            </div>
            <p class="note">
              工具箱里的服务器浏览器打开时先用这个区域拉列表；在那边换区会静默存回这里，
              所以这里显示的也等于「上次用的区」。「全部」= 不按地区筛。
              区域只影响列表拉取，不影响手动输入 <code class="mono">ip:port</code> 查询。
            </p>
          </div>

          <div class="field">
            <label class="label">服务器列表分页大小</label>
            <div class="threads">
              <button
                v-for="c in SERVER_PAGE_CHOICES"
                :key="c.value"
                class="thread-btn"
                :class="{ active: serverPageSize === c.value }"
                :aria-pressed="serverPageSize === c.value"
                @click="saveUiPrefs({ serverPageSize: c.value })"
              >
                {{ c.label }}
              </button>
            </div>
            <p class="note">
              一次往列表里铺多少行。中转一次给满一万台，全塞进页面会明显掉帧，所以默认 200，
              看不够点行尾的「再显示」续一页。「不分页」就一次全部显示——机器较弱时滚动会变钝。
              无论选哪档，浏览时自动补的那遍延迟都只探前 600 台，其余行显示「—」，可以点行尾 ↻ 单探。
            </p>
          </div>
        </div>

        <!-- MOD 库 -->
        <div id="set-library" data-sec="library" class="card panel">
          <div class="panel-head">
            <div class="panel-title">
              <Icon name="layers" :size="16" />
              <h2>MOD 库</h2>
            </div>
            <button
              class="btn btn-sm"
              :disabled="!!folderLibrary"
              :title="folderLibrary ? '目前只支持一个自建库，先移除现有的' : '新建自建库'"
              @click="emit('create-library')"
            >
              <Icon name="plus" :size="13" /> 新建库
            </button>
          </div>

          <div class="lib-rows">
            <div
              v-for="lib in modLibraries"
              :key="lib.id"
              class="lib-row"
              :class="{ current: lib.id === activeLibrary?.id }"
            >
              <span class="lib-dot folder" />
              <div class="lib-info">
                <div class="lib-name">
                  <input
                    v-if="renamingLib === lib.id"
                    :ref="(el) => (libNameInput = el as HTMLInputElement | null)"
                    v-model="libNameDraft"
                    class="lib-name-input"
                    maxlength="40"
                    spellcheck="false"
                    @keydown.enter.stop.prevent="commitLibRename(lib.id)"
                    @keydown.esc.stop.prevent="cancelLibRename()"
                    @blur="commitLibRename(lib.id)"
                  />
                  <strong
                    v-else
                    :title="`${lib.name}（双击改名）`"
                    @dblclick="startLibRename(lib.id, lib.name)"
                  >
                    {{ lib.name }}
                  </strong>
                  <button
                    v-if="renamingLib !== lib.id"
                    class="icon-btn tiny"
                    title="重命名库"
                    @click="startLibRename(lib.id, lib.name)"
                  >
                    <Icon name="pencil" :size="12" />
                  </button>
                  <em>自建库</em>
                </div>
                <span class="mono ellipsis" :title="lib.path">{{ lib.path }}</span>
              </div>
              <span v-if="lib.id === activeLibrary?.id" class="chip on">使用中</span>
              <button v-else class="link" @click="activateLibrary(lib.id)">切换</button>
              <button class="link" @click="openLibrary(lib.id)">打开</button>
              <button
                class="link"
                title="把整个库搬到另一个目录（MOD、启用状态、加载顺序一起走）"
                @click="migratingLib = lib"
              >
                迁移
              </button>
              <button
                class="icon-btn tiny danger"
                title="从应用里移除（磁盘上的 MOD 不会被删）"
                @click="onRemoveLibrary(lib)"
              >
                <Icon name="trash" :size="12" />
              </button>
            </div>
            <p v-if="!modLibraries.length" class="faint small">
              还没有自建库。点右上角「新建库」选一个目录开始 —— 游戏目录不能直接当 MOD 库用。
            </p>
          </div>

          <p class="note">
            MOD 原文件只存在自建库里，游戏目录的 <code class="mono">addons</code> 里放的是它的
            链接或副本。<b>MOD 列表就是唯一真值</b>：在列表里启用一份，就把它装进
            <code class="mono">addons</code> 并按库内顺序写进 <code class="mono">addonlist.txt</code>；
            禁用一份，就把 <code class="mono">addons</code> 里那份撤掉、连同清单里那条一起删掉
            （清单只留启用项，作用只是加载顺序）。所以列表上的开关状态 = 游戏目录里真实的样子。
            这里的「移除」只删应用内的记录，磁盘上的 MOD 原样留着。
            「迁移」会把整个目录（含启用状态和加载顺序）搬到新位置，并同步改掉库路径。
          </p>

          <div class="field">
            <label class="label">元数据维护</label>
            <div class="row">
              <button
                class="btn"
                :disabled="metaBusy || !activeLibrary || activeLibrary.kind === 'game'"
                @click="onNormalizeMeta"
              >
                <Icon name="wrench" :size="14" :class="{ spin: metaBusy }" />
                {{ metaBusy ? metaText || '刷写中…' : '按最新标准重刷 meta.json' }}
              </button>
            </div>
            <p class="note">
              给库内每个 MOD 目录重写一份 <code class="mono">meta.json</code>：工坊字段（订阅数、
              收藏数、直链、更新时间…）按接口原样补齐，<code class="mono">author</code> 统一存成
              SteamID64，昵称挪到 <code class="mono">authorName</code>。已经是新标准的文件不会重写。
            </p>
            <p v-if="metaResult" class="note">
              上次结果：{{ metaResult }}
            </p>
            <p v-else class="note faint">
              会联网批量取工坊数据，几千个 MOD 约几十秒；只对自建库有效。
            </p>
          </div>

          <div class="field">
            <div class="switch-line">
              <div>
                <strong>启动时自动补全工坊数据</strong>
                <p class="note">
                  给只有工坊 ID 的 MOD 补名称、简介、标签、发布时间。每条要打好几次网络，
                  新下载几千个时能跑几个小时，日志刷屏还容易撞 Steam 限流（429）。
                </p>
                <p class="note">
                  关掉后启动不再自动跑，<strong>正在跑的也会立刻停</strong>（当前这条处理完即止）；
                  之后用右键「校验」或详情面板单独拉。
                </p>
              </div>
              <ToggleSwitch
                :model-value="autoBackfillTitles"
                :busy="savingAutoBackfill"
                @update:model-value="onToggleAutoBackfill"
              />
            </div>
          </div>
          <div class="field">
            <label class="label">批量操作前确认</label>
            <div class="threads">
              <button
                v-for="n in BULK_CONFIRM_CHOICES"
                :key="n"
                class="thread-btn"
                :class="{ active: bulkConfirmThreshold === n }"
                :aria-pressed="bulkConfirmThreshold === n"
                @click="setBulkConfirmThreshold(n)"
              >
                {{ n === 0 ? "不询问" : `${n} 个` }}
              </button>
            </div>
            <p class="note">
              「检查更新」「质检」「冲突检测」要处理的 MOD
              <b>超过</b>这个数量时，先弹窗问一句再开始。默认 20：勾十几个查更新是日常
              操作，每次都拦一下只会烦；而整库那几千个点错一下就是几分钟（还会连着打几千次
              网络请求，容易撞 Steam 限流）。
            </p>
            <p class="note faint">
              只影响这三个批量动作。单个 MOD 的启用、校验、删除都不问；选「不询问」就一律直接跑。
            </p>
          </div>
        </div>

        <!-- MOD 校验 -->
        <div data-sec="verify" class="card panel">
          <div class="panel-head">
            <div class="panel-title">
              <Icon name="verify" :size="16" />
              <h2>MOD 校验</h2>
            </div>
            <span v-if="verifyRunning" class="chip on">校验中</span>
            <span v-else-if="verifyJob" class="chip">
              {{ verifyJob.status === "canceled" ? "上次已取消" : "上次已完成" }}
            </span>
          </div>

          <div class="check-layout">
            <div class="check-action">
              <div class="row">
                <button
                  class="btn"
                  :disabled="verifyStarting || verifyRunning || !activeLibrary"
                  :title="activeLibrary ? `校验「${activeLibrary.name}」里的全部 MOD` : '先选一个库'"
                  @click="onVerifyAll"
                >
                  <Icon name="verify" :size="14" />
                  {{ verifyRunning ? "校验中…" : "校验全部 MOD" }}
                </button>
                <button
                  v-if="verifyRunning"
                  class="btn btn-ghost"
                  :disabled="verifyCancelling"
                  title="当前这条跑完就停"
                  @click="onVerifyCancel"
                >
                  <Icon name="x" :size="14" /> 停止
                </button>
                <button
                  v-else-if="verifyJob"
                  class="link"
                  title="进度卡片和历史明细在「下载」页"
                  @click="emit('goto', 'downloads')"
                >
                  查看结果
                </button>
              </div>

              <div v-if="verifyRunning" class="check-track">
                <span :style="{ width: `${verifyPercent}%` }" />
              </div>
              <p v-if="verifyRunning" class="check-live">
                <template v-if="verifyJob?.total">
                  {{ verifyJob.done }} / {{ verifyJob.total }}
                </template>
                <template v-else>正在清点库里的 MOD…</template>
                <span v-if="verifyJob?.current" class="ellipsis"> · {{ verifyJob.current }}</span>
              </p>
              <p v-else-if="verifyJob" class="note">{{ verifyJob.message }}</p>
              <p v-else class="note faint">还没跑过。</p>
            </div>

            <div class="check-detail">
              <p class="note">
                对<strong>当前库</strong>里的每个 MOD 依次执行下面这些操作（按实际执行顺序，
                和右键「校验」是同一套逻辑，只是不用一个个点）；点上面的按钮可以只挑其中几项跑：
              </p>
              <ol class="check-list">
                <li v-for="step in VERIFY_STEPS" :key="step.key">
                  <b>{{ step.title }}</b> — {{ step.detail }}
                </li>
              </ol>
              <p class="note faint">{{ VERIFY_ALWAYS }}</p>
            </div>
          </div>

          <p class="note faint">
            含「联网」的项每条都要查一次工坊，几千个 MOD 会连着跑一阵；只勾本地项（包内路径 / sha1）
            则可以完全离线、快得多。中途可以停止（等手上这条跑完）。
            进度、失败明细和「发现新版」的下载都显示在「下载」页。
            游戏库的 MOD 平铺存放、没有各自的 <code class="mono">meta.json</code>，这类库只记 sha1 与封面。
          </p>
        </div>

        <!-- 网络设置：全局代理（兜底） + Steam 浏览加速 -->
        <div data-sec="proxy" class="card panel">
          <div class="panel-head">
            <div class="panel-title">
              <Icon name="proxy" :size="16" />
              <h2>网络设置</h2>
            </div>
            <span class="status" :class="networkBadge.cls">{{ networkBadge.text }}</span>
          </div>

          <!-- 全局代理：兜底出口 -->
          <div class="field">
            <label class="label">全局代理</label>
            <div class="threads" :class="{ busy: savingProxyMode }">
              <button
                class="thread-btn"
                :class="{ active: proxyTab === 'none' }"
                :aria-pressed="proxyTab === 'none'"
                :disabled="savingProxyMode"
                @click="onPickProxyMode('none')"
              >
                无代理
              </button>
              <button
                class="thread-btn"
                :class="{ active: proxyTab === 'http' }"
                :aria-pressed="proxyTab === 'http'"
                :disabled="savingProxyMode"
                @click="onPickProxyMode('http')"
              >
                HTTP 代理
              </button>
            </div>
            <p v-if="proxyTab === 'none'" class="note">
              兜底出口：非 Steam 相关请求直连；Steam 相关请求在 Steam 浏览加速不可用时也回退到直连。
              不使用任何代理，也不读取 Windows 系统代理设置。
            </p>
            <p v-else class="note">
              兜底出口：非 Steam 相关请求走这个 HTTP 代理；Steam 相关请求在 Steam 浏览加速不可用时回退到这里。
            </p>
          </div>

          <Transition
            name="expand"
            @enter="onExpandEnter"
            @after-enter="onExpandAfter"
            @leave="onExpandLeave"
            @after-leave="onExpandAfter"
          >
            <div v-if="proxyTab === 'http'" class="expand-wrap">
            <div id="set-proxy" class="field">
              <label class="label">HTTP 代理地址</label>
              <div class="row">
                <input
                  v-model="proxyInput"
                  class="input"
                  placeholder="http://127.0.0.1:7890 或 127.0.0.1:7890"
                  spellcheck="false"
                  @keydown.enter="onSaveProxy()"
                />
                <button class="btn" :disabled="!proxyInput.trim() || savingProxy" @click="onSaveProxy()">
                  {{ savingProxy ? "校验中…" : "保存并启用" }}
                </button>
                <button v-if="proxy" class="btn btn-ghost" :disabled="savingProxy" @click="onSaveProxy('')">
                  清除
                </button>
              </div>
              <p class="note">
                只支持 http / https 代理，且必须带端口（如 127.0.0.1:7890）；保存时会校验，保存成功后自动启用
                HTTP 代理。
              </p>
              <p v-if="proxy" class="note faint">
                当前已保存：<span class="mono ellipsis">{{ proxy }}</span>
              </p>
            </div>

            <div class="field">
              <label class="label">代理认证（可选）</label>
              <div class="row">
                <input
                  v-model="proxyUserDraft"
                  class="input"
                  placeholder="用户名"
                  spellcheck="false"
                  autocomplete="off"
                  @keydown.enter="onSaveProxyAuth"
                />
                <div class="pass-wrap">
                  <input
                    v-model="proxyPassDraft"
                    class="input"
                    :type="showProxyPass ? 'text' : 'password'"
                    placeholder="密码"
                    spellcheck="false"
                    autocomplete="new-password"
                    @keydown.enter="onSaveProxyAuth"
                  />
                  <button
                    class="icon-btn tiny pass-eye"
                    :title="showProxyPass ? '隐藏密码' : '显示密码'"
                    type="button"
                    @click="showProxyPass = !showProxyPass"
                  >
                    <Icon :name="showProxyPass ? 'eye-off' : 'eye'" :size="13" />
                  </button>
                </div>
                <button
                  class="btn"
                  :disabled="savingProxyAuth || (!proxyUserDraft.trim() && !proxyPassword)"
                  @click="onSaveProxyAuth"
                >
                  {{ savingProxyAuth ? "保存中…" : "保存" }}
                </button>
                <button
                  v-if="proxyUsername"
                  class="btn btn-ghost"
                  :disabled="savingProxyAuth"
                  @click="onSaveProxyAuthClear"
                >
                  取消认证
                </button>
              </div>
              <p class="note faint">
                企业代理常见 HTTP Basic 认证；用户名和密码与地址一起明文存在本机 settings.json 里。
              </p>
            </div>
            </div>
          </Transition>

          <!-- Steam 浏览加速：独立开关，仅代理程序内 Steam 相关请求 -->
          <div class="field net-accel">
            <label class="label">Steam 浏览加速</label>
            <div class="threads" :class="{ busy: savingAccel || accelBusy }">
              <button
                class="thread-btn"
                :class="{ active: !steamAccel }"
                :aria-pressed="!steamAccel"
                :disabled="savingAccel || accelBusy"
                @click="onPickSteamAccel(false)"
              >
                关闭
              </button>
              <button
                class="thread-btn"
                :class="{ active: steamAccel }"
                :aria-pressed="steamAccel"
                :disabled="savingAccel || accelBusy"
                @click="onPickSteamAccel(true)"
              >
                启用
              </button>
            </div>
            <p class="note">
              用于代理程序内与 Steam 相关的请求（社区、商店、工坊、Web API、图片与 MOD 下载）：
              启用后自动开启 IP 优选并从中获取 IP，Steam 相关请求优先经本机加速转发；不可用时回退到全局代理，
              全局代理未开启则回退到直连。程序内其他请求始终走全局代理，全局代理未开启则直连。
            </p>
            <p v-if="steamAccel" class="note">
              <template v-if="accel?.running">
                运行中：本程序代理 <code class="mono">127.0.0.1:{{ accel.port }}</code>，覆盖
                {{ accel.domains.length }} 个 Steam 域名；本次已转发 {{ accel.requests }} 个请求，失败
                {{ accel.failures }} 个。
                <template v-if="cdnUsingIp">优选节点：<code class="mono">{{ cdnUsingIp }}</code>。</template>
              </template>
              <template v-else-if="accelBusy || savingAccel">正在启动本机加速代理，无需管理员授权，稍等片刻。</template>
              <template v-else>
                尚未运行，Steam 相关请求已回退到{{ proxyMode === "http" && proxy ? "全局 HTTP 代理" : "直连" }}。
              </template>
            </p>
            <p v-if="steamAccel && accel?.error" class="note accel-err">{{ accel.error }}</p>
            <Transition
              name="expand"
              @enter="onExpandEnter"
              @after-enter="onExpandAfter"
              @leave="onExpandLeave"
              @after-leave="onExpandAfter"
            >
              <div v-if="steamAccel" class="expand-wrap">
                <p class="note faint">
                  仅在本程序内部跑一个本机回环代理，只接管本程序的 Steam 请求；不改 hosts、不占 443、不装系统根证书、不需管理员授权，关闭或退出即恢复。
                  <span class="accel-pop">
                    <button class="link" type="button">已接管域名（{{ accel?.domains.length ?? 0 }}）</button>
                    <span class="accel-pop-box">
                      <strong>已接管域名（{{ accel?.domains.length ?? 0 }}）</strong>
                      <span class="accel-pop-domains">
                        <span v-for="d in accel?.domains ?? []" :key="d" class="accel-pop-domain">{{ d }}</span>
                      </span>
                    </span>
                  </span>
                </p>
                <p v-if="accel?.caFingerprint" class="note faint">
                  本地证书 SHA-256 指纹（仅本程序信任，不装入系统）：<code class="mono accel-fp">{{ accel.caFingerprint }}</code>
                </p>
              </div>
            </Transition>
          </div>

          <Transition
            name="expand"
            @enter="onExpandEnter"
            @after-enter="onExpandAfter"
            @leave="onExpandLeave"
            @after-leave="onExpandAfter"
          >
            <div v-if="requestMode === REQUEST_MODE_ANONYMOUS" id="set-relay" class="field">
              <label class="label">工坊浏览中转</label>
              <p class="note">
                匿名模式下固定走内置中转
                <code class="mono">{{ relayDirect ? DEFAULT_WORKSHOP_RELAY : relayDraft }}</code>
                （代码在 <code class="mono">server-api/worker-query.js</code>）：密钥留在 Worker 的
                Secret 里，不用自己申请 Steam Web API Key；同一组筛选的列表在边缘缓存 5 分钟，
                多人共用时不容易撞限流。
              </p>
              <p class="note faint">
                中转地址不再单独设置：要用自己的 Key 直连 Steam，请在「访问模式」里切到「API 模式」。
              </p>
            </div>
          </Transition>
        </div>

        <!-- IP 优选：独立开关，Steam 浏览加速与下载出口「IP 优选」共用 -->
        <div data-sec="ip-optimize" class="card panel">
          <div class="panel-head">
            <div class="panel-title">
              <Icon name="crosshair" :size="16" />
              <h2>IP 优选</h2>
            </div>
            <span class="status" :class="ipOptimize ? 'ok' : ''">
              {{ ipOptimize ? "已开启" : "已关闭" }}
            </span>
          </div>

          <div class="field">
            <div class="switch-line">
              <div>
                <strong>启用 IP 优选</strong>
                <p class="note">
                  自动向阿里 / 腾讯 / 360 / Google 的 DoH 查
                  <code class="mono">cdn.steamusercontent.com</code> 的候选 IP
                  （再用几组 ECS 问出别的片区的节点），在本机逐个测速
                  （TCP 握手 + 一次真实 HTTPS 校验），留下最快的节点。
                  Steam 浏览加速启用后会自动从这里获取 IP；下载出口选「IP 优选」时
                  会钉住这里最快的节点。关闭时 Steam 浏览加速会一并关闭，
                  下载出口若为「IP 优选」则切回「跟随网络设置」。
                </p>
              </div>
              <ToggleSwitch
                :model-value="ipOptimize"
                :busy="savingIpOptimize"
                @update:model-value="onToggleIpOptimize"
              />
            </div>
          </div>

          <Transition
            name="expand"
            @enter="onExpandEnter"
            @after-enter="onExpandAfter"
            @leave="onExpandLeave"
            @after-leave="onExpandAfter"
          >
          <div v-if="ipOptimize" class="field">
            <p class="note">
              当前节点：<code class="mono">{{ cdnEgress }}</code>
              <span v-if="cdnNodes.length"> · 测速于 {{ cdnAge }}</span>
            </p>
            <p v-if="ipUsingText" class="note">
              正在使用这里的优选 IP：{{ ipUsingText }}。
            </p>

            <div class="cdn-box">
              <div class="cdn-head">
                <span class="cdn-state" :class="{ err: cdnJob?.status === 'failed' }">
                  {{ cdnStateText }}
                </span>
                <button
                  class="btn btn-sm btn-ghost"
                  :disabled="cdnStarting"
                  @click="cdnRunning ? cancelCdn() : measureCdn()"
                >
                  {{ cdnRunning ? "停止测速" : "重新测速" }}
                </button>
              </div>
              <div v-if="cdnRunning" class="cdn-bar">
                <i :style="{ width: `${cdnPercent}%` }" />
              </div>
              <ul v-if="cdnNodes.length" class="cdn-list">
                <li
                  v-for="(node, i) in cdnNodes"
                  :key="node.ip"
                  :class="{ best: i === 0, using: cdnUsingIp === node.ip }"
                >
                  <button
                    class="ip"
                    type="button"
                    :title="`点击复制 ${node.ip}`"
                    @click="copyIp(node.ip)"
                  >
                    <code class="mono">{{ node.ip }}</code>
                  </button>
                  <span class="geo" :title="node.geo ?? ''">{{ node.geo ?? "" }}</span>
                  <span class="ms">{{ node.latencyMs }} ms</span>
                  <span class="src">{{ node.source }}</span>
                  <span v-if="cdnUsingIp === node.ip" class="tag">使用中</span>
                  <span v-else-if="i === 0" class="tag">最快</span>
                  <span v-else class="tag-slot" aria-hidden="true" />
                  <button
                    class="spec"
                    type="button"
                    :class="{ on: cdnCustomIp === node.ip }"
                    :title="
                      cdnCustomIp === node.ip
                        ? '取消指定，回到自动选优'
                        : `固定使用 ${node.ip}`
                    "
                    @click="specifyIp(node.ip)"
                  >
                    {{ cdnCustomIp === node.ip ? "取消" : "指定" }}
                  </button>
                </li>
              </ul>
              <p v-else class="note">
                还没有测速结果。点「重新测速」跑一轮；开关打开后缓存过期时也会自动测。
              </p>

              <label class="label cdn-ip-label">手动指定节点（可选）</label>
              <div class="row">
                <input
                  v-model="cdnCustomDraft"
                  class="input mono"
                  placeholder="例如 203.0.113.10，留空 = 自动选优"
                  @change="onCustomIpCommit"
                  @keydown.enter="onCustomIpCommit"
                />
              </div>
              <p class="note">
                不填就用测速最快的那一个；列表行尾的「指定」是同一个开关，点一次固定、再点一次取消。
                填了它就只用这一个 IP、不再自动测速——是「优选出来的也不好使」时的逃生口。
                内网 / 回环 / 非法地址会被自动清空，回到自动选优。
              </p>
            </div>
          </div>
          </Transition>
        </div>

        <!-- 网络测试 -->
        <div data-sec="netcheck" class="card panel">
          <div class="panel-head">
            <div class="panel-title">
              <Icon name="link" :size="16" />
              <h2>网络测试</h2>
            </div>
            <span class="status" :class="netBadge.cls">{{ netBadge.text }}</span>
          </div>

          <div class="field">
            <p class="note">
              把程序实际会连的链路各探一次：工坊接口、浏览列表、网页标签、封面与下载、
              DNS 解析、服务器列表、在线更新。判定沿用程序自己的口径：拿到 HTTP
              响应就算通（4xx / 5xx 只代表这次请求被服务端拒了，链路本身是通的）。
            </p>
            <div class="row">
              <button class="btn" :disabled="netBusy" @click="onNetCheck">
                <Icon name="refresh" :size="14" :class="{ spin: netBusy }" />
                {{ netBusy ? "测试中…" : netReport ? "重新测试" : "开始测试" }}
              </button>
              <span v-if="netReport" class="net-meta mono">
                下载 {{ netReport.egress }} · 解析
                {{ netReport.proxy ?? (netReport.accel ? "Steam 浏览加速" : "直连") }} ·
                {{ netReport.passed }} 通<template v-if="netReport.skipped"
                  >，{{ netReport.skipped }} 跳过</template
                >
                · {{ netReport.elapsedMs }} ms
              </span>
            </div>
            <p v-if="netCheckError" class="note bad-text">{{ netCheckError }}</p>
          </div>

          <ul v-if="netReport" class="net-list net-check">
            <li v-for="item in netReport.items" :key="item.id" class="net-row" :class="item.state">
              <span class="net-dot" aria-hidden="true" />
              <div class="net-body">
                <div class="net-line">
                  <strong class="net-label">{{ item.label }}</strong>
                  <span class="net-target mono ellipsis" :title="item.target">
                    {{ item.target }}
                  </span>
                </div>
                <p class="net-detail">
                  {{ item.detail }}
                  <i v-if="item.latencyMs">{{ item.latencyMs }} ms</i>
                </p>
                <p v-if="item.hint" class="net-hint">{{ item.hint }}</p>
              </div>
            </li>
          </ul>
        </div>

        <!-- 服务器搜索 -->
        <div data-sec="servers" class="card panel">
          <div class="panel-head">
            <div class="panel-title">
              <Icon name="servers" :size="16" />
              <h2>服务器搜索</h2>
            </div>
            <span class="status" :class="serverViaProxy ? 'ok' : ''">
              {{ serverViaProxy ? '经代理' : '直连' }}
            </span>
          </div>

          <div class="field">
            <div class="switch-line">
              <div>
                <strong>搜服务器走代理</strong>
                <p class="note">
                  匿名模式列表来自自建中转（Key 在 Worker 那边）；API 模式直连 Steam。
                  本地打不开这些域名时打开它，请求改走上面填写的 HTTP 代理地址
                  （需在「全局代理」里选择「HTTP 代理」；选「无代理」时此项不生效）。
                </p>
              </div>
              <ToggleSwitch
                :model-value="serverViaProxy"
                :busy="savingServerProxy"
                @update:model-value="onToggleServerProxy"
              />
            </div>
          </div>
        </div>

        <!-- 在线更新 -->
        <div data-sec="update" class="card panel">
          <div class="panel-head">
            <div class="panel-title">
              <Icon name="update" :size="16" />
              <h2>在线更新</h2>
            </div>
            <span class="status" :class="updatePrefs.autoCheck ? 'ok' : ''">
              {{ updatePrefs.autoCheck ? "自动检查" : "手动检查" }}
            </span>
          </div>

          <div class="field">
            <label class="label">接收哪个频道的更新</label>
            <div class="threads">
              <button
                v-for="opt in UPDATE_CHANNELS"
                :key="opt.key"
                class="thread-btn"
                :class="{ active: updatePrefs.channel === opt.key }"
                :aria-pressed="updatePrefs.channel === opt.key"
                @click="onPickUpdateChannel(opt.key)"
              >
                {{ opt.label }}
              </button>
            </div>
            <p class="note">{{ updateChannelHint }}</p>
          </div>

          <div class="field">
            <div class="switch-line">
              <div>
                <strong>启动时自动检查更新</strong>
                <p class="note">
                  打开后每次启动静默查一次：有新版本才弹窗，没新版本或断网都一声不吭。
                </p>
              </div>
              <ToggleSwitch
                :model-value="updatePrefs.autoCheck"
                @update:model-value="onToggleAutoCheck"
              />
            </div>
          </div>

          <div class="field">
            <label class="label">手动检查</label>
            <div class="shortcut-line">
              <button class="btn btn-sm" :disabled="updateChecking" @click="checkUpdate(false)">
                <Icon name="refresh" :size="13" />
                {{ updateChecking ? "检查中…" : "检查更新" }}
              </button>
              <button
                v-if="updateAvailable && updateAvailable.newer"
                class="btn btn-sm btn-primary"
                @click="openUpdateDialog"
              >
                有新版本 {{ versionLabel(updateAvailable.latest) }}
              </button>
              <span v-else-if="updateAvailable" class="note">
                已是最新（{{ updateAvailable.current }}）
              </span>
            </div>
            <p class="note">
              查到的版本会跟当前 v{{ appVersion || "0.0.1" }} 比较（这一栏是手上这版程序，不随频道变）；「测试版」频道里
              的版本号带 <code class="mono">-beta</code> 后缀。
            </p>
            <p v-if="updateLastCheckedAt" class="note faint">
              上次检查：{{ formatCheckedAt(updateLastCheckedAt) }}
            </p>
          </div>

          <div class="field">
            <label class="label">更新地址（latest.json）</label>
            <div class="shortcut-line">
              <input
                v-model="updateUrlDraft"
                class="input"
                placeholder="留空使用默认地址"
                spellcheck="false"
                @focus="editingUpdateUrl = true"
              />
              <button class="btn btn-sm" :disabled="!editingUpdateUrl" @click="onSaveUpdateUrl">
                保存
              </button>
            </div>
            <p class="note">
              填 latest.json 的完整地址（支持 http / https）。留空就用内置默认地址（GitHub
              原始线路，连不上时按下面「更新线路」的顺序自动回退中转）。
            </p>
          </div>

          <div class="field">
            <div class="ul-head">
              <label class="label">更新线路</label>
              <button class="btn btn-sm" :disabled="updateLinesProbing" @click="probeUpdateLines">
                <Icon name="refresh" :size="12" :class="{ spin: updateLinesProbing }" />
                {{ updateLinesProbing ? "测试中…" : "重新测试" }}
              </button>
            </div>
            <div class="ul-list" role="radiogroup" aria-label="更新线路">
              <button
                type="button"
                class="ul-item"
                role="radio"
                :aria-checked="!updatePrefs.line"
                :class="{ active: !updatePrefs.line }"
                @click="onPickUpdateLine('')"
              >
                <span class="ul-radio" aria-hidden="true"></span>
                <span class="ul-main">
                  <span class="ul-name">
                    自动选择
                    <span class="ul-tag">推荐</span>
                  </span>
                  <span class="ul-desc">
                    按列表顺序逐条尝试：GitHub 原始线路 → 各中转 → jsDelivr，哪条通用哪条，失败自动换下一条
                  </span>
                </span>
                <span class="ul-state auto">默认</span>
              </button>

              <button
                v-for="l in updateLines"
                :key="l.id"
                type="button"
                class="ul-item"
                role="radio"
                :aria-checked="updatePrefs.line === l.id"
                :class="{ active: updatePrefs.line === l.id }"
                :title="l.ok ? l.url : `${l.url}\n${l.error ?? ''}`"
                @click="onPickUpdateLine(l.id)"
              >
                <span class="ul-radio" aria-hidden="true"></span>
                <span class="ul-main">
                  <span class="ul-name">{{ l.label }}</span>
                  <span class="ul-desc">{{ l.ok ? l.url : l.error || l.url }}</span>
                </span>
                <span class="ul-state" :class="l.ok ? 'ok' : 'bad'">
                  {{ l.ok ? `可用 · ${l.ms} ms` : "不可用" }}
                </span>
              </button>

              <p v-if="!updateLines.length" class="ul-empty">
                <Icon name="refresh" :size="13" :class="{ spin: updateLinesProbing }" />
                {{ updateLinesProbing ? "正在逐条测试线路…" : "还没测过，点右上角「重新测试」看看各条线路通不通。" }}
              </p>
            </div>
            <p v-if="pickedLineUnavailable" class="note warn">
              手动指定的线路现在不可用（{{ pickedUpdateLine?.error || "请求失败" }}）：检查更新和下载都会失败，可以点「重新测试」或切回自动选择。
            </p>
            <p class="note">
              每行的状态是刚刚逐个请求 latest.json 实测出来的（耗时以本机为准）。手动点选某条后，检查更新和下载安装包都只走这一条；选「自动选择」则按顺序逐条尝试、失败自动回退。jsDelivr 只能取清单文件，下载安装包时会自动改用其它线路。
            </p>
          </div>
        </div>

        <!-- 调试模式 -->
        <div data-sec="debug" class="card panel">
          <div class="panel-head">
            <div class="panel-title">
              <Icon name="bug" :size="16" />
              <h2>调试模式</h2>
            </div>
            <span class="status" :class="debugMode ? 'ok' : ''">
              {{ debugMode ? "已开启" : "已关闭" }}
            </span>
          </div>

          <div class="field">
            <div class="switch-line">
              <div>
                <strong>打开后台日志窗口</strong>
                <p class="note">
                  开启后会额外弹出一个窗口，实时打印后端在做什么：工坊解析、代理选择、
                  下载分块、扫描结果、写 addonlist 的每一步，以及前端每次调用命令的耗时和错误原因。
                  排查问题时把它开着，比翻终端快得多；关掉窗口就等于关闭调试模式。
                </p>
              </div>
              <ToggleSwitch
                :model-value="debugMode"
                :busy="savingDebug"
                @update:model-value="onToggleDebug"
              />
            </div>
          </div>

          <div class="field">
            <label class="label">打开 / 关闭日志窗口的快捷键</label>
            <div class="shortcut-line">
              <button
                class="shortcut-key"
                :class="{ recording: recordingShortcut }"
                :title="recordingShortcut ? '按 Esc 取消录制' : '点一下，再按下新的组合键'"
                @click="recordingShortcut ? stopRecordShortcut() : startRecordShortcut()"
              >
                {{ recordingShortcut ? recordHint || "请按下组合键…" : debugShortcut }}
              </button>
              <button class="btn btn-ghost btn-sm" @click="resetDebugShortcut">恢复默认</button>
            </div>
            <p class="note">
              默认 <code class="mono">Ctrl+F12</code>。只在程序窗口处于最前（有焦点）时生效，
              不会抢游戏或其它软件里的按键。
            </p>
          </div>

          <div class="field">
            <div class="switch-line">
              <div>
                <strong>性能检测</strong>
                <p class="note">
                  标题栏左侧常驻帧率（带最近 6 秒折线）、本程序占用的 CPU、内存与 GPU。
                  翻长列表、切主题、开抽屉时掉不掉帧、吃多少资源，一眼就能看出来。
                  平时不必一直开着——截图、录屏时它也会一起被拍进去。
                </p>
              </div>
              <ToggleSwitch :model-value="showFps" @update:model-value="setShowFps" />
            </div>
          </div>

          <div class="field">
            <div class="switch-line">
              <div>
                <strong>实验性功能</strong>
                <p class="note">
                  工具箱里的「游戏路径」和「人物资源」两页还在迭代，先收在这个开关后面。
                  开启时工具箱会显示这两页；关闭后两个页签直接从工具箱隐藏，也不会再去扫描
                  官方游戏目录建索引。当前停在隐藏页时会退回工具箱的第一个页签。
                </p>
              </div>
              <ToggleSwitch
                :model-value="experimentalFeatures"
                @update:model-value="setExperimentalFeatures"
              />
            </div>
          </div>
        </div>

        <!-- 工坊下载 -->
        <div data-sec="download" class="card panel">
          <div class="panel-head">
            <div class="panel-title">
              <Icon name="download" :size="16" />
              <h2>工坊下载</h2>
            </div>
            <span class="status" :class="downloadThreads > 1 ? 'ok' : ''">
              {{ downloadThreads > 1 ? `${downloadThreads} 线程` : "单线程" }}
            </span>
          </div>

          <div class="field">
            <label class="label">并发连接数</label>
            <div class="threads">
              <button
                v-for="n in THREAD_CHOICES"
                :key="n"
                class="thread-btn"
                :class="{ active: downloadThreads === n }"
                :aria-pressed="downloadThreads === n"
                @click="setDownloadThreads(n)"
              >
                {{ n === 1 ? "单线程" : `${n} 线程` }}
              </button>
            </div>
            <p class="note">
              文件走 Steam CDN 直链（<code class="mono">cdn.steamusercontent.com</code>，详情接口直接给
              <code class="mono">file_url</code>），匿名可下，不需要 SteamCMD、不用登录 Steam；
              下载按 <code class="mono">Range</code> 分块并发，游戏缓存里已有这份内容时直接本地复制。
            </p>
            <p class="note">
              实测 4 线程比单线程快 2~3 倍（9 MB 从 30s 降到 12s）；8 线程以上在部分网络下反而更慢。
              网络不稳或经常断流时，调成单线程更省心。
            </p>
          </div>
          <div class="field">
            <label class="label">分片方式</label>
            <div class="strategy">
              <button
                v-for="s in STRATEGIES"
                :key="s.value"
                class="strategy-btn"
                :class="{ active: downloadStrategy === s.value }"
                :aria-pressed="downloadStrategy === s.value"
                @click="setDownloadStrategy(s.value)"
              >
                <span class="strategy-name">{{ s.label }}</span>
                <span class="strategy-hint">{{ s.hint }}</span>
              </button>
            </div>
            <p class="note">
              <strong>小块队列</strong>：把文件切成 16 MB 以内的小块排队，谁下完一块谁取下一块。
              各连接快慢不一时（Steam CDN 常见）不会互相等，整体速度最稳，默认选它。
              <br />
              <strong>按线程均分</strong>：开始时就按线程数把文件切成几段，一人一段下到底。
              界面上每段正好一条线程，续传最直观；但只要有一段的分到的连接慢，其它线程下完就只能干等。
            </p>
          </div>

          <div class="field" :class="{ muted: downloadStrategy !== 'queue' }">
            <label class="label">小块大小</label>
            <div class="threads">
              <button
                v-for="mb in BLOCK_CHOICES"
                :key="mb"
                class="thread-btn"
                :class="{ active: downloadBlockMb === mb }"
                :aria-pressed="downloadBlockMb === mb"
                :disabled="downloadStrategy !== 'queue'"
                @click="setDownloadBlock(mb)"
              >
                {{ mb }} MB
              </button>
            </div>
            <p class="note">
              小块队列每取一块下一次，块越小越不容易被一条慢连接拖住，但每块都要单独握手。
              默认 8 MB。改完只影响之后开始的任务，正在跑的那条要「重试」才按新大小切。
            </p>
          </div>

          <div class="field">
            <label class="label">同时下载任务数</label>
            <div class="threads">
              <button
                v-for="n in CONCURRENCY_CHOICES"
                :key="n"
                class="thread-btn"
                :class="{ active: maxConcurrentDownloads === n }"
                :aria-pressed="maxConcurrentDownloads === n"
                @click="setMaxConcurrentDownloads(n)"
              >
                {{ n }} 个
              </button>
            </div>
            <p class="note">
              队列里同时跑几条任务。每条任务自己还会开上面那几路连接，所以这个值管的是
              「几个 MOD 一起下」：一次订阅一堆小 MOD 时调高更省事，下大文件时调回 1~2 更稳。
            </p>
          </div>

          <div class="field">
            <div class="switch-line">
              <div>
                <strong>下载后校验</strong>
                <p class="note">
                  下完先核对文件大小和 VPK 结构，再算一遍 SHA1，跟下载直链里带的 SHA1
                  比对（Steam CDN 路径末尾那串 40 位十六进制就是文件指纹）。指纹对不上就删掉文件并报错，
                  不会留一个坏 MOD 在库里；这份 sha1 顺手存进 meta.json，合集详情里能直接看到。
                  拿不到直链指纹时（比如从游戏缓存复制）退回比对 VPK 目录树里的 CRC32。
                  关掉只保留体积和 VPK 魔数检查，校验更快但抓不出内容损坏。
                </p>
              </div>
              <ToggleSwitch
                :model-value="verifyDownloads"
                :busy="savingVerify"
                @update:model-value="onToggleVerify"
              />
            </div>
          </div>

          <div class="field">
            <label class="label">下载出口</label>
            <div class="threads" :class="{ busy: savingEgress }">
              <button
                class="thread-btn"
                :class="{ active: egressMode === 'follow' }"
                :aria-pressed="egressMode === 'follow'"
                :disabled="savingEgress"
                @click="onEgress('follow')"
              >
                跟随网络设置
              </button>
              <button
                class="thread-btn"
                :class="{ active: egressMode === 'direct' }"
                :aria-pressed="egressMode === 'direct'"
                :disabled="savingEgress"
                @click="onEgress('direct')"
              >
                直连
              </button>
              <button
                class="thread-btn"
                :class="{ active: egressMode === 'proxy' }"
                :aria-pressed="egressMode === 'proxy'"
                :disabled="savingEgress"
                @click="onEgress('proxy')"
              >
                代理
              </button>
              <button
                class="thread-btn"
                :class="{ active: egressMode === 'cdn' }"
                :aria-pressed="egressMode === 'cdn'"
                :disabled="savingEgress"
                @click="onEgress('cdn')"
              >
                IP 优选
              </button>
            </div>
            <p class="note">
              拉取 MOD 文件（<code class="mono">cdn.steamusercontent.com</code>）的出口，四选一：
              <strong>跟随网络设置</strong>（加速 → 全局代理 → 直连）、
              <strong>直连</strong>、<strong>代理</strong>（固定走已保存的 HTTP 代理，未填则直连）、
              <strong>IP 优选</strong>（直连并钉住最快的 CDN 节点，节点在「IP 优选」卡片维护）。
              其他请求不受这里影响；切换后排队与下载中的任务都按新出口走。
            </p>
            <p class="note">
              当前出口：<code class="mono">{{ downloadEgress }}</code>。
              <button class="link" type="button" @click="jumpSec('ip-optimize')">去设置 IP 优选</button>
            </p>
          </div>

          <div class="field">
            <div class="switch-line">
              <div>
                <strong>下载提醒</strong>
                <p class="note">
                  任务开始、完成、失败时在<strong>桌面右下角</strong>弹一条提醒，显示 MOD 标题和状态。
                  提醒是独立的小窗口，主窗口最小化或被浏览器挡住时也看得见，不抢键盘焦点。
                  一次订阅一堆 MOD 时嫌吵就关掉，进度在「下载」页里照样能看。
                </p>
              </div>
              <ToggleSwitch
                :model-value="notifications"
                :busy="savingNotifications"
                @update:model-value="onToggleNotifications"
              />
            </div>
          </div>

          <div class="field">
            <div class="switch-line">
              <div>
                <strong>下载完成后自动启用</strong>
                <p class="note">
                  MOD 下载入库之后自动启用：按「安装到游戏的方式」放进 addons，并写进
                  <code class="mono">addonlist.txt</code>，省掉回列表里一个个勾。
                  只处理<strong>这次下载的那几个文件</strong>，库里其它禁用的 MOD 不会被顺手打开；
                  游戏库（把 addons 目录本身当库）只改 <code class="mono">addonlist.txt</code>，不搬文件。
                  还没设置游戏目录时启用会失败，后台日志与桌面提醒会说明原因，下载本身不受影响。
                </p>
              </div>
              <ToggleSwitch
                :model-value="autoEnableAfterDownload"
                :busy="savingAutoEnable"
                @update:model-value="onToggleAutoEnable"
              />
            </div>
          </div>

          <div class="field">
            <div class="switch-line">
              <div>
                <strong>下载 / 更新 MOD 时保留旧版本</strong>
                <p class="note">
                  检查更新或手动下载同一 MOD 时，旧版会改名为
                  <code class="mono">&lt;id&gt;_v1.vpk</code> 留在库里，默认禁用，方便回退。
                  关闭后新版直接覆盖旧版，不再保留旧副本。
                  只影响之后加入队列的任务，已经排队的任务不回头改。
                </p>
              </div>
              <ToggleSwitch
                :model-value="keepOldVersionOnUpdate"
                :busy="savingKeepOldVersion"
                @update:model-value="onToggleKeepOldVersion"
              />
            </div>
          </div>
        </div>

        <!-- 网络与流量 -->
        <div data-sec="net" class="card panel">
          <div class="panel-head">
            <div class="panel-title">
              <Icon name="proxy" :size="16" />
              <h2>网络与流量</h2>
            </div>
            <span class="status">{{ netTotalText }}</span>
          </div>

          <div class="field">
            <div class="switch-line">
              <div>
                <strong>节流模式</strong>
                <p class="note">
                  开着的时候，如果当前网络被系统标记为「按流量计费」（或者走的是蜂窝网络），
                  点下载会先弹窗说明大概要花多少流量，确认了才入队。
                  同一网络在本次运行内只提醒一次，换网络会重新提醒。
                </p>
                <p class="note" :class="netCostClass">现在：{{ netCostText }}</p>
              </div>
              <ToggleSwitch
                :model-value="meteredGuard"
                :busy="savingMetered"
                @update:model-value="onToggleMetered"
              />
            </div>
          </div>

          <div class="field">
            <div class="net-head">
              <label class="label">流量统计</label>
              <div class="net-ranges">
                <button
                  v-for="r in NET_RANGES"
                  :key="r"
                  :class="{ active: netRange === r }"
                  @click="pickNetRange(r)"
                >
                  {{ netRangeLabel[r] }}
                </button>
              </div>
              <button class="btn btn-sm btn-ghost" @click="onResetNetStats">清零</button>
            </div>

            <div class="net-total">
              <strong>{{ netTotalText }}</strong>
              <span>{{ netTotalRequests }} 次请求</span>
            </div>

            <ul class="net-list net-bars">
              <li v-for="it in netItems" :key="it.kind">
                <span class="name" :title="it.hint">{{ it.label }}</span>
                <span class="bar"><i :style="{ width: `${it.percent}%` }" /></span>
                <span class="val">{{ it.text }}</span>
                <span class="req">{{ it.requests }} 次</span>
              </li>
            </ul>

            <p class="note">
              只统计本程序自己发出的请求，算的是下行字节（请求头那几百字节不计）。
              界面渲染用的本地资源不经过网络，不在其中。
              <span v-if="netError"> · 读取失败：{{ netError }}</span>
            </p>
          </div>
        </div>

        <!-- 浏览器扩展联动 -->
        <div data-sec="ext" class="card panel">
          <div class="panel-head">
            <div class="panel-title">
              <Icon name="link" :size="16" />
              <h2>浏览器扩展联动</h2>
            </div>
            <span class="status" :class="deeplinkReady ? 'ok' : ''">
              {{ deeplinkReady ? "已启用" : "未启用" }}
            </span>
          </div>

          <div class="rows">
            <div class="info-row">
              <span class="label">当前程序</span>
              <div class="info-value">
                <span class="mono ellipsis">{{ deeplink?.exe || "—" }}</span>
              </div>
            </div>
            <div class="info-row">
              <span class="label">协议注册</span>
              <div class="info-value">
                <span class="ellipsis" :class="{ 'proto-warn': deeplink?.command && !deeplinkReady }">
                  {{
                    !deeplink?.command
                      ? "未注册 saferoom://"
                      : deeplinkReady
                        ? "已注册"
                        : "已注册，但未指向当前程序"
                  }}
                </span>
                <button class="btn btn-sm proto-btn" :disabled="savingDeeplink" @click="registerDeeplink">
                  <Icon name="refresh" :size="12" :class="{ spin: savingDeeplink }" />
                  {{ deeplink?.command ? "重新注册" : "立即注册" }}
                </button>
              </div>
            </div>
          </div>

          <div class="tip">
            <Icon name="info" :size="14" />
            <p>
              装上配套浏览器扩展后，Steam 创意工坊的物品页会多出一个「使用SAFEROOM下载」按钮，
              点它就通过 <code class="mono">saferoom://item/&lt;物品ID&gt;</code> 把链接交给本程序；
              合集页的按钮走 <code class="mono">saferoom://list/&lt;合集ID&gt;</code>，本程序会把合集里的物品整包加进队列。
              首次点击浏览器会问「是否打开 SafeRoom」，勾选始终允许即可。
            </p>
          </div>
        </div>

        <!-- 游戏目录 -->
        <div data-sec="gamedir" class="card panel">
          <div class="panel-head">
            <div class="panel-title">
              <Icon name="gamepad" :size="16" />
              <h2>游戏目录</h2>
            </div>
            <span v-if="location" class="status ok">已定位</span>
            <span v-else class="status bad">未定位</span>
          </div>

          <div class="field">
            <label class="label">当前路径</label>
            <div class="row">
              <div class="path-box mono">
                <span class="ellipsis" :title="upperDrive(location?.gameDir || '')">
                  {{ location?.gameDir ? upperDrive(location.gameDir) : "尚未设置" }}
                </span>
              </div>
              <button v-if="location" class="btn" @click="openGameAddonsDir">
                <Icon name="folder" :size="14" />
                打开 addons
              </button>
            </div>
            <p class="note">
              管理器通过注册表 + Steam <code class="mono">libraryfolders.vdf</code> 自动查找，
              每次启动会校验路径是否仍然有效。
            </p>
          </div>

          <div class="field">
            <label class="label">自动检测</label>
            <div class="row">
              <button class="btn btn-primary" :disabled="detecting" @click="onDetect">
                <Icon name="crosshair" :size="15" :class="{ spin: detecting }" />
                {{ detecting ? "检测中…" : "重新检测游戏位置" }}
              </button>
              <span v-if="settings?.lastScanAt" class="faint small">
                上次扫描 {{ formatRelative(settings.lastScanAt) }}
              </span>
            </div>
          </div>

          <div id="set-game-dir" class="field">
            <label class="label">手动指定</label>
            <div class="row">
              <input
                v-model="manualPath"
                class="input"
                placeholder="例如 D:\SteamLibrary\steamapps\common\Left 4 Dead 2"
                spellcheck="false"
                @keydown.enter="onSavePath"
              />
              <button class="btn" @click="onBrowsePath">
                <Icon name="folder" :size="14" />
                浏览
              </button>
              <button class="btn" :disabled="!manualPath.trim() || saving" @click="onSavePath">
                {{ saving ? "校验中…" : "保存" }}
              </button>
            </div>
            <p class="note">选择包含 <code class="mono">left4dead2</code> 文件夹的那一层即可。</p>
          </div>

          <div class="field">
            <label class="label">安装到游戏的方式</label>
            <div class="threads">
              <button
                v-for="opt in INSTALL_MODES"
                :key="opt.key"
                class="thread-btn"
                :class="{ active: installMode === opt.key }"
                :aria-pressed="installMode === opt.key"
                @click="setInstallMode(opt.key)"
              >
                {{ opt.label }}
              </button>
            </div>
            <p class="note">{{ installModeHint }}</p>
            <Transition
              name="expand"
              @enter="onExpandEnter"
              @after-enter="onExpandAfter"
              @leave="onExpandLeave"
              @after-leave="onExpandAfter"
            >
              <div v-if="installMode === 'symlink'" class="dev-mode-line">
                <button class="btn btn-sm" @click="openDevMode">
                  <Icon name="wrench" :size="13" />
                  打开「开发者模式」设置
                </button>
                <span class="note">
                  开了之后普通账号也能建链接，推送时不再弹「用户账户控制」；只是本机的一个开关，不影响游戏。
                </span>
              </div>
            </Transition>
          </div>

          <div class="field">
            <div class="switch-line">
              <div>
                <strong>锁定 addonlist.txt（只读）</strong>
                <p class="note">
                  游戏退出时会把 <code class="mono">left4dead2\addonlist.txt</code>
                  整个重写一遍，在这里调好的加载顺序一关游戏就被冲掉。设成只读后游戏写不进去，
                  顺序才能留住；本应用自己写之前会临时解锁、写完再锁回去。
                </p>
              </div>
              <ToggleSwitch
                :model-value="addonlistLock"
                :busy="lockSaving"
                @update:model-value="onToggleLock"
              />
            </div>
          </div>
        </div>

        <!-- 游戏启动参数 -->
        <div data-sec="args" class="card panel">
          <div class="panel-head">
            <div class="panel-title">
              <Icon name="play" :size="16" />
              <h2>游戏启动参数</h2>
            </div>
            <span class="status" :class="argTokens.length ? 'ok' : ''">
              {{ argsSaving ? "保存中…" : argTokens.length ? `${argTokens.length} 个参数` : "未设置" }}
            </span>
          </div>

          <div class="field">
            <div class="field-head">
              <label class="label">参数</label>
              <button
                class="btn btn-sm btn-ghost args-copy"
                :disabled="!argsDraft.trim()"
                title="复制这段参数原文"
                @click="onCopyArgs"
              >
                <Icon name="copy" :size="13" />复制
              </button>
            </div>
            <textarea
              v-model="argsDraft"
              class="input args-input mono"
              rows="2"
              spellcheck="false"
              placeholder="-novid -console -windowed -noborder"
              @input="onArgsInput"
            />
            <p class="note">
              空格分隔，值里带空格就用双引号包住（如 <code class="mono">+exec "my cfg.cfg"</code>）。
              下面两个按钮对应两种用法：<b>带参数启动</b>会直接执行
              <code class="mono">left4dead2.exe</code>（需要 Steam 已登录，且不会叠加 Steam 里那串选项）；
              <b>复制启动选项</b>则是给 Steam 用的，粘到「库 → 右键 Left 4 Dead 2 → 属性 → 启动选项」。
            </p>
          </div>

          <div class="field">
            <label class="label">常用参数（点一下加入 / 再点移除）</label>
            <div v-for="group in LAUNCH_GROUPS" :key="group.key" class="arg-group">
              <span class="arg-group-name">{{ group.label }}</span>
              <div class="arg-chips">
                <button
                  v-for="arg in argsOfGroup(group.key)"
                  :key="arg.id"
                  class="arg-chip"
                  :class="{ active: hasArg(argTokens, arg), caution: arg.level === 'caution' }"
                  :title="arg.desc"
                  :aria-pressed="hasArg(argTokens, arg)"
                  @click="onToggleArg(arg)"
                >
                  <span class="mono">{{ arg.insert }}</span>
                  <span class="arg-chip-name">{{ arg.name }}</span>
                </button>
              </div>
            </div>
          </div>

          <div class="field">
            <label class="label">预览</label>
            <div class="args-preview">
              <div class="args-line">
                <span class="args-line-label">启动选项</span>
                <span class="mono" :title="optionLine">{{ optionLine || "（空）" }}</span>
                <button class="btn btn-sm btn-ghost" :disabled="!optionLine" @click="onCopyOptions">
                  <Icon name="copy" :size="13" /> 复制
                </button>
                <button
                  class="btn btn-sm btn-ghost"
                  :disabled="syncingSteam"
                  :title="'直接把这一串写进 Steam 的启动选项（会先备份配置文件，要求 Steam 已完全退出）'"
                  @click="onSyncToSteam"
                >
                  <Icon name="steamid" :size="13" /> {{ syncingSteam ? "写入中…" : "写入 Steam" }}
                </button>
              </div>
              <div class="args-line">
                <span class="args-line-label">命令行</span>
                <span class="mono" :title="commandLine">{{ commandLine }}</span>
              </div>
            </div>

            <ul v-if="argRows.length" class="arg-rows">
              <li
                v-for="(row, i) in argRows"
                :key="`${row.flag}-${i}`"
                class="arg-row"
                :class="{ unknown: !row.known, secondary: row.secondary }"
              >
                <span class="mono arg-flag">{{ row.flag || "—" }}</span>
                <span v-if="row.values.length" class="mono arg-values">{{ row.values.join(" ") }}</span>
                <span class="arg-desc">
                  <template v-if="row.name"><b>{{ row.name }}</b> · </template>{{ row.desc }}
                </span>
              </li>
            </ul>
            <p v-else class="note">
              还没填参数：启动游戏时直接跑 left4dead2.exe，<b>不会</b>带上 Steam 里配置的那串。
            </p>
          </div>

          <div class="row">
            <button class="btn btn-primary" :disabled="launching" @click="onLaunchGame">
              <Icon name="play" :size="14" />
              {{ launching ? "启动中…" : argTokens.length ? "使用以上参数启动" : "启动游戏" }}
            </button>
            <button class="btn" :disabled="!argsDraft.trim()" @click="onClearArgs">清空</button>
            <span class="faint small">
              {{ argsSaving ? "保存中…" : argsDirty ? "有改动待保存…" : "只存在本应用里；要 Steam 也带上就点「写入 Steam」" }}
            </span>
          </div>
        </div>

        <!-- 文件与数据 -->
        <div data-sec="files" class="card panel">
          <div class="panel-head">
            <div class="panel-title">
              <Icon name="file" :size="16" />
              <h2>文件与数据</h2>
            </div>
            <div class="panel-actions">
              <button class="btn btn-sm" @click="openBundle('export')">
                <Icon name="package" :size="13" />
                导出配置
              </button>
              <button class="btn btn-sm" @click="openBundle('import')">
                <Icon name="import" :size="13" />
                导入配置
              </button>
            </div>
          </div>

          <div class="rows">
            <div class="info-row">
              <span class="label">当前库目录</span>
              <div class="info-value">
                <span class="mono ellipsis">{{ activeLibrary?.path ? upperDrive(activeLibrary.path) : "—" }}</span>
                <button v-if="activeLibrary" class="link" @click="openLibrary(activeLibrary.id)">
                  打开
                </button>
              </div>
            </div>
            <div class="info-row">
              <span class="label">addons 目录</span>
              <div class="info-value">
                <span class="mono ellipsis" :title="upperDrive(addonsPath)">
                  {{ addonsPath ? upperDrive(addonsPath) : "尚未设置游戏目录" }}
                </span>
                <button v-if="addonsPath" class="link" @click="openGameAddonsDir">打开</button>
              </div>
            </div>
            <div class="info-row">
              <span class="label">addonlist.txt</span>
              <div class="info-value">
                <span class="mono ellipsis" :title="upperDrive(addonlistPath)">
                  {{ addonlistPath ? upperDrive(addonlistPath) : "尚未设置游戏目录" }}
                </span>
                <button v-if="addonlistPath" class="link" @click="revealPath(addonlistPath)">
                  定位
                </button>
              </div>
            </div>
            <div class="info-row">
              <span class="label">配置文件</span>
              <div class="info-value">
                <span class="mono ellipsis">{{ configPath ? upperDrive(configPath) : "—" }}</span>
                <button v-if="configPath" class="link" @click="openPath(configPath)">打开</button>
              </div>
            </div>
            <div class="info-row">
              <span class="label">上次扫描</span>
              <div class="info-value">
                <span>{{ lastScan ? `${formatDate(lastScan.scannedAt)} · ${lastScan.elapsedMs} ms` : "—" }}</span>
              </div>
            </div>
            <div class="info-row">
              <span class="label">统计</span>
              <div class="info-value">
                <span>{{ mods.length }} 个 Mod · 已启用 {{ enabledCount }}</span>
              </div>
            </div>
          </div>

          <!-- 初始化：删配置 + 重启，是整个程序里最重的一次操作，单列一块并留出红字警告 -->
          <div class="reset-zone">
            <div class="reset-text">
              <strong>初始化</strong>
              <p class="note">
                删掉本机全部配置并重启，回到第一次打开的样子。<b>MOD 文件、库目录、游戏目录都不动。</b>
              </p>
            </div>
            <button class="btn reset-btn" :disabled="resetting" @click="onFactoryReset">
              <Icon name="refresh" :size="13" :class="{ spin: resetting }" />
              {{ resetting ? "正在重启…" : "初始化" }}
            </button>
          </div>
        </div>

        <!-- 关于 -->
        <div data-sec="about" class="card panel">
          <div class="panel-head">
            <div class="panel-title">
              <Icon name="info" :size="16" />
              <h2>关于</h2>
            </div>
            <span class="chip">v{{ appVersion || "0.0.1" }}</span>
          </div>

          <div class="about">
            <!-- 一句话说清是什么、装了什么活；换行会多出一个空格，所以整句写在一行 -->
            <p>安全屋 SafeRoom —— L4D2 MOD 管理器，Rust + Tauri 2 + Vue 3 桌面应用。装 MOD 的活都在本机完成：解析 VPK、读写 addonlist、浏览工坊下载、整理合集与加载清单、检测冲突。</p>
            <div v-if="!IS_TAURI" class="demo">
              <Icon name="alert" :size="14" />
              <span>
                当前是浏览器预览模式（没有 Tauri 运行时），显示的是演示数据。
                运行 <code class="mono">npm run desktop</code> 才是真实环境。
              </span>
            </div>
            <div v-if="envRows.length" class="env-grid">
              <template v-for="row in envRows" :key="row.label">
                <span class="env-k">{{ row.label }}</span>
                <span class="env-v" :class="{ mono: row.mono }">{{ row.value }}</span>
              </template>
            </div>
            <div class="stack-tags">
              <span class="chip">Rust 2021</span>
              <span class="chip">Tauri 2</span>
              <span class="chip">Vue 3.5</span>
              <span class="chip">TypeScript</span>
              <span class="chip">Vite 6</span>
            </div>
          </div>
        </div>
      </div>
    </div>
  </section>

  <!-- 校验前先问「跑哪几项」：整套里联网和读盘的成本差一个数量级 -->
  <Transition name="ovl">
    <VerifyStepsDialog
      v-if="verifyDialog"
      :library-name="activeLibrary?.name ?? ''"
      :count="mods.length"
      @close="verifyDialog = false"
      @start="onVerifyStart"
    />
  </Transition>

  <!-- 整库迁移：预检 → 复制/移动 → 换库路径 -->
  <Transition name="ovl">
    <MigrateLibraryDialog
      v-if="migratingLib"
      :library="migratingLib"
      @close="migratingLib = null"
      @done="onLibraryMigrated"
    />
  </Transition>

  <!-- 配置备份：勾几项打成 zip，或从 zip 里挑几项恢复 -->
  <Transition name="ovl">
    <ConfigBundleDialog
      v-if="bundleMode"
      :mode="bundleMode"
      @close="bundleMode = null"
      @done="onBundleDone"
    />
  </Transition>
</template>

<style scoped>
/*
 * 滚动容器自己不留内边距：粘性定位算的是滚动容器的内容盒，界面缩放（html 上的
 * zoom）下浏览器还会把这个原点再乘一次缩放，顶部就会空出一条缝——内容从缝里
 * 露出来，看起来像目录条浮在页面中间。内边距挪到 .view-inner 上就没这回事。
 */
.view {
  height: 100%;
  overflow-y: auto;
  /* 设置页右侧不显示滚动条：滚轮 / 触控板 / 目录条跳转照常滚，只是不画那条竖条 */
  scrollbar-width: none;
  scrollbar-gutter: auto;
}

.view::-webkit-scrollbar {
  width: 0;
  height: 0;
  display: none;
}

/*
 * 三列网格：两侧弹性等宽，中列卡片上限 760px 且始终水平居中。
 * 与 Rune 的 760px 卡片宽度对齐：最小窗口（1100px）下两侧各收到 124px，
 * 中列照样能撑满 760px；窗口放宽到 1200px 时两侧回到 174px，接近原来的 168px。
 * 两侧等宽让中列卡片在页面正中，而不是被左侧导航推得偏右。
 */
/* 标题与首页 / 下载页一致：贴着窗口左边距，不进居中容器 */
.head {
  padding: 22px 26px 0;
  margin-bottom: 16px;
}

.view-inner {
  display: grid;
  grid-template-columns: minmax(124px, 1fr) minmax(0, 760px) minmax(124px, 1fr);
  column-gap: 20px;
  align-items: start;
  padding: 0 26px 30px;
  max-width: 1200px;
  margin-inline: auto;
}

.head h1 {
  font-size: 21px;
  font-weight: 650;
  letter-spacing: 0.4px;
}

.sub {
  margin-top: 3px;
  font-size: 12px;
  color: var(--text-3);
}

/* 跳转落点：顶部已无横向目录条，留一点呼吸空间即可 */
[data-sec] {
  scroll-margin-top: 18px;
}

/*
 * 分区目录：左侧纵向单列，sticky 跟着滚动。
 * 它和卡片分属不同列，滚动时不会压在卡片文字上，所以不需要模糊垫底。
 */
.sec-nav {
  grid-column: 1;
  grid-row: 2;
  position: sticky;
  top: 0;
  z-index: 6;
  display: flex;
  flex-direction: column;
  gap: 4px;
  align-self: start;
  max-height: calc(100vh - 44px);
  padding: 12px 0 2px;
  overflow-x: hidden;
  overflow-y: auto;
  scrollbar-width: none;
}

.sec-nav::-webkit-scrollbar {
  display: none;
}

/* 纵向导航项：整列铺满、左对齐，像一列侧边目录 */
.sec-chip {
  flex: none;
  width: 100%;
  height: 30px;
  padding: 0 12px;
  text-align: left;
  border: 1px solid transparent;
  border-radius: 8px;
  background: transparent;
  color: var(--text-2);
  font-size: 12px;
  line-height: 1;
  cursor: pointer;
  transition:
    color 0.15s,
    background 0.15s,
    border-color 0.15s;
}

.sec-chip:hover {
  color: var(--text);
  background: var(--panel-2);
}

/* 当前所在分区：实心强调色，扫一眼就知道自己在哪 */
.sec-chip.on {
  color: #fff;
  background: var(--accent);
  border-color: var(--accent);
}

/* 关了过渡动画就别再给这排 chip 留动效 */
:global(html.no-motion) .sec-chip {
  transition: none;
}

/* 单列卡片：占满中列即可，宽度由中列上限决定 */
.stack {
  grid-column: 2;
  grid-row: 2;
  width: 100%;
  display: flex;
  flex-direction: column;
  gap: 16px;
}

.stack > * {
  break-inside: avoid;
}

.panel {
  padding: 16px 18px 18px;
}

.panel-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 10px;
  padding-bottom: 12px;
  margin-bottom: 14px;
  border-bottom: 1px solid var(--border);
}

.panel-title {
  display: flex;
  align-items: center;
  gap: 9px;
  color: var(--text-2);
}

/* 面板标题右侧的动作（导出 / 导入配置）：按钮小一号，别抢标题的注意力 */
.panel-actions {
  display: flex;
  align-items: center;
  gap: 6px;
}

.panel-title h2 {
  font-size: 13.5px;
  font-weight: 600;
  color: var(--text);
}

.status {
  font-size: 11px;
  padding: 2px 8px;
  border-radius: 999px;
  border: 1px solid transparent;
}

.status.ok {
  color: var(--ok-text);
  background: var(--ok-soft);
  border-color: var(--ok-line);
}

.status.bad {
  color: var(--danger-text);
  background: var(--danger-soft);
  border-color: var(--danger-line);
}

/* ---------- 外观：明暗选择 ---------- */

/*
 * 两张明暗卡永远并排一行。设置页切成两列后卡片内宽只剩 300 出头，
 * 按 flex-basis 210px + wrap 排会直接换行、上下各一张，浅色/深色这组
 * 左右对比就看不出「一选一」的关系了。
 * 改成 nowrap + 等分，窄到极限时由下面 .skin-meta 的省略号兜住文字。
 */
.skins {
  display: flex;
  gap: 12px;
  flex-wrap: nowrap;
  /* 给下面那条 @container 做尺寸基准：卡片行窄到放不下一行字时，副标题换到第二行 */
  container-type: inline-size;
}

.skin-card {
  flex: 1 1 0;
  min-width: 0;
  text-align: left;
  padding: 7px 7px 9px;
  border-radius: 10px;
  border: 1px solid var(--border);
  background: var(--panel-2);
  transition: border-color 0.15s, box-shadow 0.15s, transform 0.12s;
}

.skin-card:hover {
  border-color: var(--border-strong);
  transform: translateY(-1px);
}

.skin-card.active {
  border-color: var(--accent-line);
  box-shadow: 0 0 0 2px var(--accent-ring);
}

/* 缩略图固定展示目标皮肤本身的配色，不受当前主题影响 */
.skin-preview {
  display: flex;
  height: 82px;
  border-radius: 7px;
  overflow: hidden;
  border: 1px solid rgba(20, 26, 36, 0.12);
}

.preview-light .skin-preview {
  background: #eef1f5;
}

.preview-dark .skin-preview {
  background: #0b0d11;
}

.sp-side {
  width: 36px;
  flex: 0 0 36px;
  padding: 9px 6px;
  display: flex;
  flex-direction: column;
  gap: 5px;
}

.preview-light .sp-side {
  background: #ffffff;
  border-right: 1px solid #e4e7ec;
}

.preview-dark .sp-side {
  background: #12151a;
  border-right: 1px solid #232932;
}

.sp-side i {
  display: block;
  height: 4px;
  border-radius: 2px;
}

.preview-light .sp-side i {
  background: #dfe3ea;
}

.preview-dark .sp-side i {
  background: #2a313b;
}

.preview-light .sp-side i.dot {
  background: #c62f24;
  width: 62%;
}

.preview-dark .sp-side i.dot {
  background: #e2574a;
  width: 62%;
}

.sp-main {
  flex: 1;
  min-width: 0;
  padding: 9px 9px 0;
  display: flex;
  flex-direction: column;
  gap: 7px;
}

.sp-title {
  display: block;
  height: 6px;
  width: 44%;
  border-radius: 3px;
}

.preview-light .sp-title {
  background: #c8ced8;
}

.preview-dark .sp-title {
  background: #262d37;
}

.sp-cards {
  display: grid;
  grid-template-columns: repeat(3, 1fr);
  gap: 5px;
}

.sp-cards i {
  display: block;
  height: 34px;
  border-radius: 4px;
}

.preview-light .sp-cards i {
  background: #ffffff;
  box-shadow: inset 0 0 0 1px #e5e8ee;
}

.preview-dark .sp-cards i {
  background: #171b22;
  box-shadow: inset 0 0 0 1px #262d36;
}

.skin-meta {
  display: flex;
  align-items: center;
  gap: 6px;
  min-width: 0;
  padding: 8px 4px 0;
  color: var(--text-2);
  font-size: 12px;
}

/* 图标、标题、勾都不能被文字挤走，只有副标题让步 */
.skin-meta > svg:first-child,
.skin-meta strong {
  flex: 0 0 auto;
}

.skin-meta strong {
  font-weight: 600;
  color: var(--text);
}

.skin-meta em {
  flex: 0 1 auto;
  min-width: 0;
  overflow: hidden;
  white-space: nowrap;
  text-overflow: ellipsis;
  font-style: normal;
  font-size: 11px;
  color: var(--text-3);
}

.skin-check {
  flex: 0 0 auto;
  margin-left: auto;
  color: var(--accent-text);
}

/*
 * 卡片行窄（设置页两列时每张卡只剩 150 出头）一行塞不下「图标 + 名字 + 副标题 + 勾」，
 * 让副标题整体落到第二行、缩进对齐名字，比压成省略号好看，也不会再把卡撑高不同步。
 */
@container (max-width: 430px) {
  .skin-meta {
    flex-wrap: wrap;
    row-gap: 2px;
  }

  .skin-meta em {
    order: 2;
    flex: 0 0 100%;
    padding-left: 19px;
  }

  .skin-check {
    order: 1;
  }
}

/* 快捷键录制：看着像输入框，其实是个按钮 */
.shortcut-line {
  display: flex;
  align-items: center;
  gap: 8px;
}

.shortcut-key {
  min-width: 150px;
  height: 34px;
  padding: 0 14px;
  border-radius: var(--radius-sm);
  border: 1px dashed var(--border-strong);
  background: var(--input-bg);
  color: var(--text);
  font-family: var(--mono, ui-monospace, SFMono-Regular, Menlo, monospace);
  font-size: 12.5px;
  letter-spacing: 0.02em;
  transition: border-color 0.15s, background 0.15s, color 0.15s;
}

.shortcut-key:hover {
  border-color: var(--accent-line);
  color: var(--accent-text);
}

.shortcut-key.recording {
  border-style: solid;
  border-color: var(--accent);
  background: var(--accent-soft);
  color: var(--accent-text);
  animation: shortcut-pulse 1.4s ease-in-out infinite;
}

@keyframes shortcut-pulse {
  0%,
  100% {
    box-shadow: 0 0 0 0 var(--accent-ring);
  }
  50% {
    box-shadow: 0 0 0 4px var(--accent-ring);
  }
}

/*
 * 每个设置项之间给一条发丝线。
 *
 * 原来只靠 14px 间距分隔，而一项里就有「label + 输入框 + 两行说明」，
 * 说明文字和下一项的 label 差不多重，扫下来分不清哪儿是分界——
 * 线比留白更能说明「这一项到此为止」。
 */
.field {
  padding: 14px 0;
  border-top: 1px solid var(--border-strong);
}

/* 面板里第一项紧跟标题：不要线，也不要有双份的上下留白。
   限定直接子元素，避免折叠动画的包裹层里第一项也误去掉分隔线。 */
.panel-head + .field,
.card.panel > .field:first-child {
  padding-top: 0;
  border-top: none;
}

.card.panel > .field:last-child {
  padding-bottom: 0;
}

.label {
  display: block;
  font-size: 11px;
  color: var(--text-3);
  margin-bottom: 6px;
  letter-spacing: 0.3px;
}

/* 密码框：右边叠一个显示/隐藏按钮，输入的右边留出位置 */
.pass-wrap {
  position: relative;
  flex: 1;
  min-width: 160px;
  display: flex;
}

.pass-wrap .input {
  width: 100%;
  padding-right: 36px;
}

.pass-eye {
  position: absolute;
  right: 10px;
  top: 50%;
  transform: translateY(-50%);
}

/* 当前路径只读展示：和「手动指定」的输入框同高同宽，按钮放到框外靠右 */
.path-box {
  display: flex;
  align-items: center;
  flex: 1;
  min-width: 0;
  height: 34px;
  padding: 0 12px;
  border-radius: 8px;
  background: var(--input-bg);
  border: 1px solid var(--border);
  color: var(--text-2);
  font-size: 12px;
}

.row {
  display: flex;
  align-items: center;
  gap: 8px;
}

/* 左边说明、右边开关 */
.switch-line {
  display: flex;
  align-items: flex-start;
  justify-content: space-between;
  gap: 16px;
}

.switch-line strong {
  font-size: 13px;
  font-weight: 600;
}

.switch-line .note {
  margin-top: 6px;
}

.row .input {
  flex: 1;
}

/* Key 输入框常驻在窄卡片里：密码框独占一整行，按钮折到下一行 */
.key-row {
  flex-wrap: wrap;
}

.key-row .pass-wrap {
  flex: 1 1 100%;
}

/* 匿名模式下 Key 框锁着：看得出「现在不能填」，但不是坏掉的样子 */
.key-row .input:disabled {
  opacity: 0.5;
  cursor: not-allowed;
  color: var(--text-3);
}

.key-row .pass-eye:disabled {
  opacity: 0.4;
  cursor: not-allowed;
}

/* 符号链接下面那行「打开开发者模式」：按钮在前，一句解释跟在后面 */
.dev-mode-line {
  display: flex;
  align-items: center;
  gap: 8px;
  flex-wrap: wrap;
  margin-top: 7px;
}

.dev-mode-line .note {
  margin-top: 0;
}

.note {
  margin-top: 7px;
  font-size: 11.5px;
  color: var(--text-3);
  line-height: 1.6;
}

/* 说明文字后面紧跟一组控件时，别让标签贴上去 */
.note + .field {
  margin-top: 12px;
}

/* 「去 Steam 申请密钥」独立成行：与上一行说明、下一行说明都留出呼吸感 */
.apply-key-btn {
  margin-top: 10px;
}

.small {
  font-size: 11.5px;
}

.rows {
  display: flex;
  flex-direction: column;
  gap: 2px;
}

.info-row {
  display: flex;
  align-items: center;
  gap: 14px;
  min-height: 34px;
  padding: 5px 0;
  border-bottom: 1px dashed var(--line-soft);
}

.info-row:last-child {
  border-bottom: none;
}

.info-row .label {
  margin: 0;
  flex: 0 0 92px;
}

.info-value {
  flex: 1;
  display: flex;
  align-items: center;
  gap: 8px;
  min-width: 0;
  font-size: 12px;
  color: var(--text-2);
}

.info-value .hint-grow {
  flex: 1;
  min-width: 0;
  color: var(--text-3);
}

/* 协议注册行：状态靠左、操作按钮靠最右，和下面「文件与数据」的按钮同一套尺寸 */
.info-value .proto-btn {
  flex: none;
  margin-left: auto;
}

.proto-warn {
  color: var(--warn-text);
}

.link {
  flex: 0 0 auto;
  color: var(--accent-text);
  font-size: 11.5px;
}

.link:hover {
  text-decoration: underline;
}

/* ---------- 初始化 ---------- */
/* 和上面那排「文件现状」隔开：那不是同一种信息，而是整张卡里唯一会删东西的入口 */
.reset-zone {
  display: flex;
  align-items: flex-start;
  gap: 14px;
  margin-top: 12px;
  padding-top: 12px;
  border-top: 1px solid var(--line-soft);
}

.reset-text {
  flex: 1;
  min-width: 0;
}

.reset-text strong {
  font-size: 12.5px;
  font-weight: 600;
  color: var(--text);
}

.reset-text .note {
  margin: 4px 0 0;
}

.reset-text b {
  font-weight: 600;
  color: var(--text);
}

/* 红色只描边不填底：它是「等你确认」的入口，不该比旁边的导出色块更响 */
.reset-btn {
  flex: none;
  border-color: var(--danger-line);
  background: var(--danger-soft);
  color: var(--danger-text);
}

.reset-btn:hover:not(:disabled) {
  background: var(--danger);
  border-color: var(--danger);
  color: #fff;
}

.tip {
  display: flex;
  gap: 8px;
  margin-top: 14px;
  padding: 10px 12px;
  border-radius: 9px;
  background: var(--accent-soft);
  border: 1px solid var(--accent-line);
  color: var(--accent-text);
  font-size: 11.5px;
  line-height: 1.65;
}

.about p {
  font-size: 12.5px;
  line-height: 1.75;
  color: var(--text-2);
}

/* 运行环境参数：两列对齐的紧凑键值表 */
.env-grid {
  display: grid;
  grid-template-columns: auto 1fr;
  column-gap: 14px;
  row-gap: 4px;
  margin-top: 12px;
  padding: 10px 12px;
  border-radius: 8px;
  background: var(--fill);
  font-size: 11.5px;
  line-height: 1.6;
}

.env-k {
  color: var(--text-3);
  white-space: nowrap;
}

.env-v {
  color: var(--text-2);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

/* 运行环境表紧跟下面那排技术栈标签，别隔太开 */
.env-grid + .stack-tags {
  margin-top: 10px;
}

.demo {
  display: flex;
  gap: 8px;
  align-items: flex-start;
  margin-top: 12px;
  padding: 9px 11px;
  border-radius: 8px;
  background: var(--warn-soft);
  border: 1px solid var(--warn-line);
  color: var(--warn-text);
  font-size: 11.5px;
  line-height: 1.6;
}

.stack-tags {
  display: flex;
  flex-wrap: wrap;
  gap: 6px;
  margin-top: 14px;
}

code.mono {
  background: var(--fill);
  padding: 1px 5px;
  border-radius: 4px;
  font-size: 11px;
}

.ellipsis {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  min-width: 0;
}

.spin {
  animation: spin 0.9s linear infinite;
}

/* ---------- MOD 库列表 ---------- */

.lib-rows {
  display: flex;
  flex-direction: column;
  gap: 4px;
}

.lib-row {
  display: flex;
  align-items: center;
  gap: 9px;
  padding: 8px 9px;
  border-radius: 8px;
  border: 1px solid transparent;
}

.lib-row:hover {
  background: var(--fill-soft);
}

.lib-row.current {
  background: var(--accent-soft);
  border-color: var(--accent-line);
}

.lib-dot {
  flex: 0 0 auto;
  width: 7px;
  height: 7px;
  border-radius: 50%;
  background: var(--text-3);
}

.lib-info {
  display: flex;
  flex-direction: column;
  gap: 1px;
  min-width: 0;
  flex: 1;
}

.lib-info strong {
  font-size: 12.5px;
  font-weight: 600;
  display: flex;
  align-items: center;
  gap: 6px;
}

/* 名字 + 铅笔 + 类型标签排一行；铅笔平时压暗，悬停整行才亮，免得抢视线 */
.lib-name {
  display: flex;
  align-items: center;
  gap: 4px;
  min-width: 0;
}

.lib-name strong {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.lib-name .icon-btn {
  flex: 0 0 auto;
  width: 18px;
  height: 18px;
  opacity: 0;
  transition: opacity 0.15s, background 0.15s, color 0.15s;
}

.lib-row:hover .lib-name .icon-btn,
.lib-name .icon-btn:focus-visible {
  opacity: 1;
}

/* 移除库的小按钮挪到行尾，和「切换 / 打开」同一排。
   常驻但压暗（它是这里唯一的删除入口，不能只在悬停时才看得见），悬停变红。 */
.lib-row > .icon-btn {
  flex: 0 0 auto;
  width: 22px;
  height: 22px;
  display: grid;
  place-items: center;
  border-radius: 6px;
  border: 1px solid transparent;
  background: transparent;
  color: var(--text-3);
  cursor: pointer;
  opacity: 0.45;
  transition: opacity 0.15s, color 0.15s, background 0.15s, border-color 0.15s;
}

.lib-row:hover > .icon-btn,
.lib-row > .icon-btn:focus-visible {
  opacity: 1;
}

.lib-row > .icon-btn:hover {
  color: var(--danger-text);
  background: var(--danger-soft);
  border-color: var(--danger-line);
}

.lib-name-input {
  flex: 0 1 260px;
  min-width: 120px;
  height: 24px;
  padding: 0 7px;
  border-radius: 6px;
  border: 1px solid var(--accent-line);
  background: var(--panel);
  color: var(--text);
  font-size: 12.5px;
  font-weight: 600;
  outline: none;
}

.lib-info strong em {
  font-style: normal;
  font-size: 10px;
  font-weight: 500;
  color: var(--text-3);
  padding: 1px 5px;
  border-radius: 4px;
  background: var(--fill);
}

.lib-info > span {
  font-size: 10.5px;
  color: var(--text-3);
}

.chip.on {
  color: var(--accent-text);
  background: var(--accent-soft);
  border-color: var(--accent-line);
}

.small {
  font-size: 11px;
}

.probe {
  display: inline-flex;
  align-items: center;
  gap: 5px;
  font-size: 11.5px;
  line-height: 1.5;
}

.probe.ok {
  color: var(--ok-text);
}

.probe.bad {
  color: var(--danger-text);
}

.probe i {
  font-style: normal;
  opacity: 0.7;
  /* 报错文案占满整行时，耗时别被挤成「8011 / ms」两段 */
  flex: none;
  white-space: nowrap;
}

/* ---------- 网络测试 ---------- */
.net-meta {
  font-size: 11.5px;
  color: var(--text-3);
}

.bad-text {
  color: var(--danger-text);
}

/*
 * 两个列表都叫 .net-list：网络测试那七行一条条带下边框，流量统计是「柱子」。
 * 只有前者需要顶上那条线——放在 .net-check 上，别让流量统计白捡一道横线。
 */
.net-list {
  list-style: none;
  margin: 0;
  padding: 0;
}

.net-check {
  border-top: 1px solid var(--line-soft);
}

.net-row {
  display: flex;
  gap: 10px;
  padding: 9px 2px;
  border-bottom: 1px solid var(--line-soft);
}

.net-row:last-child {
  border-bottom: 0;
}

/* 状态点：颜色只是辅助，真正的结论在右边那行字里 */
.net-dot {
  flex: none;
  width: 7px;
  height: 7px;
  margin-top: 6px;
  border-radius: 50%;
  background: var(--text-3);
}

.net-row.ok .net-dot {
  background: var(--ok);
}

.net-row.slow .net-dot,
.net-row.warn .net-dot {
  background: var(--warn);
}

.net-row.fail .net-dot {
  background: var(--danger);
}

.net-row.skip .net-dot {
  background: transparent;
  border: 1.5px solid var(--border-strong);
}

.net-row.skip {
  opacity: 0.62;
}

.net-body {
  flex: 1;
  min-width: 0;
}

.net-line {
  display: flex;
  align-items: baseline;
  gap: 8px;
  min-width: 0;
}

.net-label {
  flex: none;
  font-size: 12.5px;
  font-weight: 500;
}

/* 地址一排很长：让它可以被压缩，标题和结论不被挤走 */
.net-target {
  flex: 1 1 auto;
  min-width: 0;
  font-size: 11px;
  color: var(--text-3);
}

.net-detail {
  margin: 3px 0 0;
  font-size: 11.5px;
  line-height: 1.55;
  color: var(--text-2);
  word-break: break-word;
}

.net-row.fail .net-detail {
  color: var(--danger-text);
}

.net-detail i {
  margin-left: 6px;
  font-style: normal;
  opacity: 0.7;
  white-space: nowrap;
}

.net-hint {
  margin: 2px 0 0;
  font-size: 11.5px;
  line-height: 1.55;
  color: var(--warn-text);
}

/* ---------- 字号 / 显示方式 / 下载并发 ---------- */
/* ---------- 外观：配色 ---------- */

.accents {
  display: flex;
  flex-wrap: wrap;
  gap: 6px;
}

/* 一行色卡：左边一个渐变色点，右边名字，选中时描边加勾 */
.accent-btn {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  height: 30px;
  padding: 0 10px 0 5px;
  border: 1px solid var(--border);
  border-radius: 999px;
  background: var(--panel-2);
  color: var(--text-2);
  font-size: 12px;
  transition:
    border-color 0.15s,
    background 0.15s,
    color 0.15s,
    box-shadow 0.15s;
}

.accent-btn:hover {
  border-color: var(--border-strong);
  color: var(--text);
}

.accent-btn.active {
  border-color: var(--accent-line);
  background: var(--accent-soft);
  color: var(--accent-text);
  box-shadow: inset 0 0 0 1px var(--accent-line);
}

/* 色点用该套配色的两个端点做 135° 渐变，跟主按钮是同一条渐变的方向 */
.accent-dot {
  width: 20px;
  height: 20px;
  flex: 0 0 20px;
  border-radius: 50%;
  border: 1px solid rgba(255, 255, 255, 0.55);
  box-shadow: 0 1px 3px rgba(24, 20, 34, 0.18);
}

/* 留白色点：纯白在浅色面板上容易糊没，用皮肤自适应的描边勾一圈 */
.accent-dot.liubai {
  border-color: var(--border-strong);
}

/* 自定义那格：一圈彩虹，暗示「这个可以自己调」 */
.accent-dot.custom {
  background: conic-gradient(
    from 200deg,
    #7c3aed,
    #2563eb,
    #10b981,
    #f59e0b,
    #e11d48,
    #7c3aed
  );
}

.accent-name {
  font-weight: 500;
}

.accent-check {
  color: var(--accent-text);
}

/* 说明文字里的「恢复默认」：当链接用，不要做成第二个按钮 */
.reset-link {
  padding: 0;
  border: none;
  background: none;
  color: var(--accent-text);
  font: inherit;
  text-decoration: underline;
  text-underline-offset: 2px;
  cursor: pointer;
}

.reset-link:hover {
  text-decoration-thickness: 2px;
}

.font-scale {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(84px, 1fr));
  gap: 8px;
}

.font-btn {
  display: flex;
  flex-direction: column;
  align-items: center;
  gap: 1px;
  padding: 9px 6px 7px;
  border: 1px solid var(--border);
  border-radius: 9px;
  background: var(--panel-2);
  color: var(--text-2);
  transition: border-color 0.15s, background 0.15s, color 0.15s;
}

.font-btn:hover {
  border-color: var(--border-strong);
  color: var(--text);
}

.font-btn.active {
  border-color: var(--accent-line);
  background: var(--accent-soft);
  color: var(--accent-text);
  box-shadow: inset 0 0 0 1px var(--accent-line);
}

.font-demo {
  font-weight: 650;
  line-height: 1.1;
  color: var(--text);
  letter-spacing: 0.3px;
}

.font-btn.active .font-demo {
  color: var(--accent-text);
}

.font-label {
  font-size: 12px;
  font-weight: 600;
}

.font-hint {
  font-size: 10px;
  color: var(--text-3);
  font-variant-numeric: tabular-nums;
}

/* 字号滑块：轨道左段按当前比例填主色，拇指是一颗主色圆点 */
.zoom-slider {
  display: flex;
  align-items: center;
  gap: 9px;
  margin-top: 10px;
}

.zoom-end {
  flex: 0 0 auto;
  font-size: 10.5px;
  color: var(--text-3);
  font-variant-numeric: tabular-nums;
}

.zoom-range {
  --zoom-fill: 0%;
  flex: 1;
  min-width: 0;
  height: 22px;
  margin: 0;
  padding: 0;
  -webkit-appearance: none;
  appearance: none;
  background: transparent;
  cursor: pointer;
}

.zoom-range::-webkit-slider-runnable-track {
  height: 4px;
  border-radius: 999px;
  background: linear-gradient(
    90deg,
    var(--accent) 0 var(--zoom-fill),
    var(--panel-3) var(--zoom-fill) 100%
  );
}

.zoom-range::-webkit-slider-thumb {
  -webkit-appearance: none;
  appearance: none;
  width: 14px;
  height: 14px;
  margin-top: -5px;
  border-radius: 50%;
  border: 2px solid var(--panel);
  background: var(--accent);
  box-shadow: 0 1px 4px rgba(24, 20, 34, 0.28);
  transition: transform 0.12s, box-shadow 0.12s;
}

.zoom-range:hover::-webkit-slider-thumb {
  transform: scale(1.1);
}

.zoom-range:active::-webkit-slider-thumb {
  transform: scale(1.18);
}

.zoom-range:focus {
  outline: none;
}

.zoom-range:focus-visible::-webkit-slider-thumb {
  box-shadow: 0 0 0 4px var(--accent-ring);
}

.zoom-value {
  flex: 0 0 auto;
  min-width: 42px;
  text-align: right;
  font-size: 12px;
  font-weight: 600;
  color: var(--accent-text);
  font-variant-numeric: tabular-nums;
}

/* 拖动中的即时预览：整页要松手才缩放，这行文字的 font-size 实时跟着滑块走。
   行高写死，预览字号变大时不会把下面的内容顶下去。 */
.zoom-preview-row {
  display: flex;
  align-items: center;
  gap: 10px;
  height: 26px;
  margin-top: 6px;
  overflow: hidden;
}

.zoom-preview-label {
  flex: 0 0 auto;
  font-size: 10.5px;
  color: var(--text-3);
}

.zoom-preview {
  min-width: 0;
  overflow: hidden;
  white-space: nowrap;
  text-overflow: ellipsis;
  font-size: 13px;
  line-height: 26px;
  color: var(--text-2);
  font-variant-numeric: tabular-nums;
}

/* ---------- 切页动画 ---------- */

.pm-effects {
  display: grid;
  /* 五档：3 + 2 两行，比 auto-fit 挤成 4 + 1 好看；窄栏宽栏都不至于把字压断 */
  grid-template-columns: repeat(3, minmax(0, 1fr));
  gap: 8px;
}

.pm-effect {
  display: flex;
  flex-direction: column;
  align-items: flex-start;
  gap: 1px;
  padding: 8px 9px 7px;
  border: 1px solid var(--border);
  border-radius: 9px;
  background: var(--panel-2);
  color: var(--text-2);
  text-align: left;
  transition: border-color 0.15s, background 0.15s, color 0.15s;
}

.pm-effect:hover {
  border-color: var(--border-strong);
  color: var(--text);
}

.pm-effect.active {
  border-color: var(--accent-line);
  background: var(--accent-soft);
  color: var(--accent-text);
  box-shadow: inset 0 0 0 1px var(--accent-line);
}

.pm-effect strong {
  font-size: 12.5px;
  font-weight: 600;
}

.pm-effect em {
  font-size: 10.5px;
  font-style: normal;
  color: var(--text-3);
}

.pm-effect.active em {
  color: inherit;
  opacity: 0.72;
}

.pm-tune {
  display: flex;
  flex-direction: column;
  gap: 8px;
  margin-top: 10px;
}

.pm-tune-row {
  display: flex;
  align-items: center;
  gap: 10px;
  min-width: 0;
}

.pm-key {
  flex: none;
  width: 30px;
  font-size: 12px;
  color: var(--text-3);
}

/* 滑杆用原生控件 + accent-color：WebView2 的轨道画得比盒子宽，
   这里给 min-width:0 让它能在 flex 里正常收缩 */
.pm-range {
  flex: 1;
  min-width: 0;
  margin: 0;
  accent-color: var(--accent);
}

.pm-val {
  flex: none;
  width: 58px;
  text-align: right;
  font-size: 11.5px;
  color: var(--text-2);
  font-variant-numeric: tabular-nums;
}

.pm-eases {
  display: flex;
  flex-wrap: wrap;
  gap: 6px;
}

.pm-ease {
  padding: 4px 10px;
  border: 1px solid var(--border);
  border-radius: 7px;
  background: var(--panel-2);
  color: var(--text-2);
  font-size: 12px;
  transition: border-color 0.15s, background 0.15s, color 0.15s;
}

.pm-ease:hover {
  border-color: var(--border-strong);
  color: var(--text);
}

.pm-ease.active {
  border-color: var(--accent-line);
  background: var(--accent-soft);
  color: var(--accent-text);
  box-shadow: inset 0 0 0 1px var(--accent-line);
}

/* 预览小窗：和主区一样是「一块能进场的板」——外层 overflow:hidden 负责裁掉
   位移/缩放出框的部分，里层绝对定位铺满，正好接住 .page-enter-* 那套类名 */
.pm-demo {
  position: relative;
  overflow: hidden;
  height: 104px;
  margin-top: 10px;
  border: 1px dashed var(--border);
  border-radius: 10px;
  background: var(--fill-soft);
}

.pm-demo-page {
  position: absolute;
  inset: 0;
  display: flex;
  flex-direction: column;
  gap: 7px;
  padding: 12px 14px;
  border: 1px solid var(--border);
  border-radius: 10px;
  background: var(--panel);
}

.pm-demo-bar {
  display: flex;
  gap: 4px;
}

.pm-demo-bar i {
  width: 6px;
  height: 6px;
  border-radius: 50%;
  background: var(--border-strong);
}

.pm-demo-title {
  width: 34%;
  height: 8px;
  border-radius: 4px;
  background: var(--accent-line);
  opacity: 0.85;
}

.pm-demo-line {
  width: 78%;
  height: 5px;
  border-radius: 3px;
  background: var(--border);
}

.pm-demo-line.short {
  width: 52%;
}

.pm-demo-foot {
  display: flex;
  align-items: flex-start;
  justify-content: space-between;
  gap: 14px;
  margin-top: 8px;
}

.pm-demo-foot .note {
  margin: 0;
}

.pm-play {
  flex: none;
  padding: 5px 12px;
  border: 1px solid var(--accent-line);
  border-radius: 7px;
  background: var(--accent-soft);
  color: var(--accent-text);
  font-size: 12px;
  font-weight: 600;
}

.pm-play:hover {
  filter: brightness(1.04);
}

/* 一行排开：三个选项叠成三行太占地方，设置页本来就一屏看不完。
   窗口收窄时 flex 会把各自的说明省略成「…」，文字不至于把按钮挤变形。 */
.mode-list {
  display: flex;
  flex-wrap: wrap;
  gap: 6px;
}

.mode-btn {
  flex: 1 1 0;
  min-width: 0;
  display: flex;
  align-items: center;
  gap: 9px;
  padding: 9px 11px;
  border: 1px solid var(--border);
  border-radius: 9px;
  background: var(--panel-2);
  color: var(--text-2);
  text-align: left;
  transition: border-color 0.15s, background 0.15s, color 0.15s;
}

.mode-btn:hover {
  border-color: var(--border-strong);
  color: var(--text);
}

.mode-btn.active {
  border-color: var(--accent-line);
  background: var(--accent-soft);
  color: var(--text);
}

.mode-btn strong {
  font-size: 12.5px;
  font-weight: 600;
  white-space: nowrap;
}

.mode-btn em {
  flex: 0 1 auto;
  min-width: 0;
  font-style: normal;
  font-size: 11.5px;
  color: var(--text-3);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.mode-check {
  margin-left: auto;
  color: var(--accent-text);
}

.threads {
  display: flex;
  flex-wrap: wrap;
  gap: 6px;
}

/* 启动页下拉：按内容宽度，不铺满整行 */
.start-view-select {
  width: auto;
  min-width: 220px;
  max-width: 100%;
  cursor: pointer;
}

/* 封面填充方式：四行「位置 + 三档按钮」，左侧名字给固定宽度，右边按钮才好对齐 */
.fit-list {
  display: flex;
  flex-direction: column;
  gap: 8px;
}

.fit-row {
  display: flex;
  align-items: center;
  gap: 12px;
  flex-wrap: wrap;
}

.fit-name {
  display: flex;
  flex-direction: column;
  gap: 1px;
  min-width: 0;
  flex: 1 1 260px;
}

.fit-name strong {
  font-size: 12.5px;
  font-weight: 600;
  color: var(--text);
}

/* 「自动 = …」，把各处的默认写清楚，不然「自动」看起来像什么都没设 */
.fit-name em {
  font-style: normal;
  font-size: 11.5px;
  color: var(--text-3);
}

.thread-btn {
  height: 30px;
  padding: 0 12px;
  border-radius: 8px;
  border: 1px solid var(--border);
  background: var(--panel-2);
  color: var(--text-2);
  font-size: 12.5px;
  transition: border-color 0.15s, background 0.15s, color 0.15s;
}

.thread-btn:hover {
  border-color: var(--border-strong);
  color: var(--text);
}

/* 按线程均分时不切块，「小块大小」那组按钮跟着失效 */
.field.muted .thread-btn:disabled,
.thread-btn:disabled {
  opacity: 0.45;
  cursor: not-allowed;
}
.field.muted .thread-btn:disabled:hover {
  border-color: var(--border);
  color: var(--text-2);
}

/*
 * 下载出口那四档是乐观更新，disabled 只存在几十毫秒（防连点）。
 * 这里不能再压暗：点一下整排变半透明、请求回来再亮回来，就是一次闪烁。
 */
.threads.busy .thread-btn:disabled {
  opacity: 1;
  cursor: default;
}

/* ---------- CDN 节点优选 ---------- */

.cdn-box {
  margin-top: 12px;
  padding: 12px 14px;
  border: 1px solid var(--border);
  border-radius: 10px;
  background: var(--panel-2);
}

.cdn-box.muted {
  opacity: 0.6;
}

.cdn-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
}

.cdn-state {
  font-size: 12.5px;
  color: var(--text-2);
}

.cdn-state.err {
  color: var(--danger, #d9534f);
}

.cdn-bar {
  height: 4px;
  margin: 8px 0 4px;
  border-radius: 999px;
  background: var(--border);
  overflow: hidden;
}

.cdn-bar i {
  display: block;
  height: 100%;
  background: var(--accent);
  transition: width 0.2s ease;
}

.cdn-list {
  margin: 10px 0 0;
  padding: 0;
  list-style: none;
  display: flex;
  flex-direction: column;
  gap: 4px;
  /* 最多 12 行：超了就在框里滚，别把整张卡片撑长 */
  max-height: 216px;
  overflow-y: auto;
  /* 滚动条常驻占位：不许它压在最后一列按钮上，否则「使用中」那行的底色
     在滚动条左边就被切断，看着像背景缺了一块 */
  scrollbar-gutter: stable;
}

.cdn-list li {
  /* 每行自己是独立的 grid，列宽只能用固定值：max-content 会按各自内容算，
     IP 长度不一样就整列错开。六列 = IP / 归属地 / 延迟（右对齐）/ 来源（右对齐）/
     徽标（空着也占位）/ 「指定」按钮。
     固定列 + gap 的总和必须留在右侧这一栏的宽度里：设置页是两列布局，右栏只有
     四百多 CSS 像素，列给大了整行会横向溢出——行背景（`使用中` 那层绿）只画到
     li 的盒子为止，溢出去的那截按钮就没有底色，看着像背景缺了一块。 */
  display: grid;
  /* 归属地这一列按最长的那几个名字给宽：港澳台必须写成「中国香港 / 中国澳门 /
     中国台湾」，四个字在 12px 下约 48px，原来的 42px 放不下就被折成两行，
     「中国香港」长出一条「港」。多出来的 20px 从来源那列（1fr）里拿，
     来源最长也就「alidns·成都」这种，够用。 */
  grid-template-columns: 104px 62px 52px minmax(0, 1fr) 52px auto;
  align-items: center;
  gap: 10px;
  padding: 5px 8px;
  /* 预留边框：best 那条加框时不能把整列顶下去 2px */
  border: 1px solid transparent;
  border-radius: 7px;
  font-size: 12.5px;
  color: var(--text-2);
  background: var(--panel);
}

.cdn-list li.best {
  color: var(--text);
  border: 1px solid var(--accent-ring);
}

/* 正在用的那颗单独标出来：自动选优时它就是最快的，手动指定时是用户挑的那颗 */
.cdn-list li.using {
  background: var(--accent-soft);
  border-color: var(--accent-ring);
}

/* IP 本身就是复制按钮：看起来是文本，指上去才知道能点 */
.cdn-list .ip {
  display: inline-flex;
  align-items: center;
  padding: 0;
  border: none;
  background: none;
  color: inherit;
  text-align: left;
  cursor: pointer;
}

.cdn-list .ip:hover .mono {
  color: var(--accent-text);
  text-decoration: underline;
}

.cdn-list .spec {
  justify-self: end;
  height: 20px;
  padding: 0 7px;
  border-radius: 6px;
  border: 1px solid var(--border);
  background: var(--panel);
  color: var(--text-2);
  font-size: 11px;
  line-height: 1;
  cursor: pointer;
  transition:
    color 0.15s,
    border-color 0.15s,
    background 0.15s;
}

.cdn-list .spec:hover {
  color: var(--accent-text);
  border-color: var(--accent-ring);
}

.cdn-list .spec.on {
  color: var(--accent-text);
  border-color: var(--accent-ring);
  background: var(--accent-soft);
}

.cdn-list .geo {
  font-size: 12px;
  color: var(--text-2);
  /* 一行放不下也不折行：折行的「中国香港」会把整行撑高，旁边几列跟着错位。
     认得出来的国家名都在六个字以内，真碰上接口退回的长英文名就省略号截断，
     完整值走 title。 */
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}

.cdn-list .ms {
  text-align: right;
  font-variant-numeric: tabular-nums;
}

.cdn-list .src {
  text-align: right;
  font-size: 11.5px;
  color: var(--text-3, var(--text-2));
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.cdn-list .tag {
  justify-self: end;
  padding: 1px 6px;
  border-radius: 999px;
  font-size: 11px;
  white-space: nowrap;
  color: var(--accent);
  border: 1px solid var(--accent-ring);
}

.cdn-ip-label {
  margin-top: 14px;
}

/* ---------- 网络与流量 ---------- */

.net-head {
  display: flex;
  align-items: center;
  gap: 10px;
}

.net-ranges {
  display: flex;
  gap: 2px;
  padding: 2px;
  border: 1px solid var(--border);
  border-radius: 8px;
  background: var(--panel-2);
}

.net-ranges button {
  padding: 3px 9px;
  border: 0;
  border-radius: 6px;
  background: transparent;
  color: var(--text-2);
  font-size: 12px;
  cursor: pointer;
}

.net-ranges button:hover {
  color: var(--text);
}

.net-ranges button.active {
  background: var(--panel);
  color: var(--text);
}

.net-head .btn {
  margin-left: auto;
}

.net-total {
  display: flex;
  align-items: baseline;
  gap: 8px;
  margin: 12px 0 4px;
}

.net-total strong {
  font-size: 20px;
  font-variant-numeric: tabular-nums;
}

.net-total span {
  font-size: 12px;
  color: var(--text-2);
}

/*
 * 总计与分类之间留一条分隔线：线上 10px、线下 12px。
 * 原来线贴着第一根柱子（8px），看着像柱子压着线。
 */
.net-bars {
  margin: 10px 0 0;
  padding: 12px 0 0;
  border-top: 1px solid var(--line-soft);
  display: flex;
  flex-direction: column;
  gap: 6px;
}

.net-bars li {
  display: grid;
  grid-template-columns: 92px 1fr 78px 52px;
  align-items: center;
  gap: 10px;
  font-size: 12.5px;
  color: var(--text-2);
}

.net-bars .name {
  color: var(--text);
}

.net-bars .bar {
  height: 6px;
  border-radius: 999px;
  background: var(--border);
  overflow: hidden;
}

.net-bars .bar i {
  display: block;
  height: 100%;
  border-radius: 999px;
  background: var(--accent);
  transition: width 0.3s ease;
}

.net-bars .val {
  text-align: right;
  color: var(--text);
  font-variant-numeric: tabular-nums;
}

.net-bars .req {
  text-align: right;
  font-size: 11.5px;
  color: var(--text-3, var(--text-2));
}

.note.warn {
  color: var(--warn-text, #c9891f);
}

.note.err {
  color: var(--danger, #d9534f);
}

.thread-btn.active {
  border-color: var(--accent-line);
  background: var(--accent-soft);
  color: var(--accent-text);
  font-weight: 600;
}

/* 点了「API 模式」但还没填 Key：模式没切过去，按钮用虚线表示「等这一步填完」 */
.thread-btn.pending:not(.active) {
  border-style: dashed;
  border-color: var(--accent-line);
  color: var(--text);
}

/* ---------- 更新线路列表（原始线路 / 各中转 / jsDelivr） ---------- */

.ul-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 10px;
  margin-bottom: 8px;
}

.ul-head .label {
  margin-bottom: 0;
}

.ul-list {
  display: flex;
  flex-direction: column;
  gap: 6px;
}

.ul-item {
  display: flex;
  align-items: center;
  gap: 10px;
  width: 100%;
  padding: 8px 12px;
  border: 1px solid var(--border);
  border-radius: 10px;
  background: var(--panel-2);
  color: var(--text);
  text-align: left;
  transition: border-color 0.15s, background 0.15s;
}

.ul-item:hover {
  border-color: var(--border-strong);
}

.ul-item.active {
  border-color: var(--accent-line);
  background: var(--accent-soft);
}

.ul-radio {
  position: relative;
  flex: 0 0 auto;
  width: 14px;
  height: 14px;
  border: 1.5px solid var(--border-strong);
  border-radius: 50%;
}

.ul-item.active .ul-radio {
  border-color: var(--accent);
}

.ul-item.active .ul-radio::after {
  content: "";
  position: absolute;
  inset: 2px;
  border-radius: 50%;
  background: var(--accent);
}

.ul-main {
  display: flex;
  flex: 1 1 auto;
  flex-direction: column;
  gap: 2px;
  min-width: 0;
}

.ul-name {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  color: var(--text);
  font-size: 12.5px;
  font-weight: 600;
}

.ul-item.active .ul-name {
  color: var(--accent-text);
}

.ul-tag {
  padding: 0 6px;
  border-radius: 999px;
  background: var(--accent-soft);
  color: var(--accent-text);
  font-size: 10.5px;
  font-weight: 500;
  line-height: 16px;
}

.ul-desc {
  overflow: hidden;
  color: var(--text-3, var(--text-2));
  font-size: 11.5px;
  white-space: nowrap;
  text-overflow: ellipsis;
}

.ul-state {
  flex: 0 0 auto;
  padding: 1px 8px;
  border-radius: 999px;
  font-size: 11px;
  font-weight: 500;
  line-height: 18px;
  white-space: nowrap;
}

.ul-state.ok {
  background: var(--ok-soft);
  color: var(--ok-text);
}

.ul-state.bad {
  background: var(--danger-soft);
  color: var(--danger-text);
}

.ul-state.auto {
  background: var(--panel);
  color: var(--text-3, var(--text-2));
}

.ul-empty {
  display: flex;
  align-items: center;
  gap: 6px;
  margin: 2px 0;
  padding: 8px 2px;
  color: var(--text-3, var(--text-2));
  font-size: 12px;
}

/* ---------- 分片方式 ---------- */

.strategy {
  display: flex;
  flex-wrap: wrap;
  gap: 8px;
}

/* 两个选项要能一眼说清区别，所以做成两行小卡片而不是一排同宽按钮 */
.strategy-btn {
  display: flex;
  flex-direction: column;
  align-items: flex-start;
  gap: 2px;
  padding: 8px 14px;
  border-radius: 9px;
  border: 1px solid var(--border);
  background: var(--panel-2);
  color: var(--text-2);
  text-align: left;
  transition: border-color 0.15s, background 0.15s, color 0.15s;
}

.strategy-btn:hover {
  border-color: var(--border-strong);
  color: var(--text);
}

.strategy-btn.active {
  border-color: var(--accent-line);
  background: var(--accent-soft);
  color: var(--accent-text);
}

.strategy-name {
  font-size: 12.5px;
  font-weight: 600;
}

.strategy-hint {
  font-size: 10.5px;
  color: var(--text-3);
}

.strategy-btn.active .strategy-hint {
  color: color-mix(in srgb, var(--accent-text) 70%, transparent);
}

/* ---------- 游戏启动参数 ---------- */

/* label 与「复制」同一行：复制按钮贴着参数框，找的时候不用往回看 */
.field-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 10px;
  margin-bottom: 6px;
}

/* label 自己有 6px 下边距，放在行里会把按钮顶偏 */
.field-head .label {
  margin-bottom: 0;
}

/* 字号缩到 11.5：这一行是辅助操作，不该和上面的标题抢注意力 */
.field-head .args-copy {
  height: 22px;
  padding: 0 7px;
  font-size: 11.5px;
  color: var(--text-3);
}

.field-head .args-copy:hover:not(:disabled) {
  color: var(--text);
}

/* 用 textarea 而不是 input：参数一多就要换行，横向滚动看不清自己在写什么 */
.args-input {
  display: block;
  width: 100%;
  height: auto;
  min-height: 58px;
  padding: 9px 12px;
  resize: vertical;
  line-height: 1.7;
  font-size: 12.5px;
  letter-spacing: 0;
}

/* 左边一列组名，右边按钮换行时组名不会跟着往下掉 */
.arg-group {
  display: grid;
  grid-template-columns: 34px 1fr;
  gap: 10px;
  margin-bottom: 10px;
  align-items: start;
}

.arg-group:last-child {
  margin-bottom: 0;
}

.arg-group-name {
  padding-top: 5px;
  font-size: 11px;
  color: var(--text-3);
}

.arg-chips {
  display: flex;
  flex-wrap: wrap;
  gap: 6px;
  min-width: 0;
}

.arg-chip {
  display: flex;
  align-items: center;
  gap: 6px;
  height: 27px;
  padding: 0 9px;
  border-radius: 7px;
  border: 1px solid var(--border);
  background: var(--panel-2);
  color: var(--text-2);
  font-size: 11.5px;
  transition: border-color 0.15s, background 0.15s, color 0.15s;
}

.arg-chip .mono {
  font-size: 11px;
  color: var(--text-3);
}

.arg-chip:hover {
  border-color: var(--border-strong);
  color: var(--text);
}

.arg-chip.active {
  border-color: var(--accent-line);
  background: var(--accent-soft);
  color: var(--accent-text);
}

.arg-chip.active .mono {
  color: var(--accent-text);
}

/* 有副作用的参数：名字先标红，别让人当普通选项随手点 */
.arg-chip.caution .arg-chip-name {
  color: var(--danger-text);
}

.arg-chip.active.caution {
  border-color: var(--danger-line);
  background: var(--danger-soft);
  color: var(--danger-text);
}

.args-preview {
  border: 1px solid var(--border);
  border-radius: 8px;
  background: var(--input-bg);
  overflow: hidden;
}

.args-line {
  display: flex;
  align-items: center;
  gap: 10px;
  padding: 7px 8px 7px 12px;
  font-size: 12px;
  color: var(--text);
}

.args-line + .args-line {
  border-top: 1px solid var(--border);
}

/* 参数串可能很长，宁可换行也别截断——预览的意义就是「看全」 */
.args-line .mono {
  flex: 1 1 auto;
  min-width: 0;
  white-space: normal;
  word-break: break-all;
  line-height: 1.55;
}

/* 列名定宽，两行的参数串才对得齐 */
.args-line-label {
  flex: 0 0 52px;
  font-size: 11px;
  color: var(--text-3);
}

.arg-rows {
  margin: 10px 0 0;
  padding: 0;
  list-style: none;
  display: flex;
  flex-direction: column;
  gap: 6px;
}

.arg-row {
  display: flex;
  align-items: baseline;
  gap: 8px;
  font-size: 11.5px;
  line-height: 1.6;
}

.arg-flag {
  flex: 0 0 auto;
  padding: 1px 6px;
  border-radius: 5px;
  border: 1px solid var(--border);
  background: var(--panel-2);
  color: var(--text);
  font-size: 11px;
}

.arg-values {
  flex: 0 0 auto;
  color: var(--accent-text);
}

.arg-desc {
  flex: 1 1 auto;
  min-width: 0;
  color: var(--text-3);
}

.arg-desc b {
  color: var(--text-2);
  font-weight: 600;
}

/* 认不出来的参数必须显眼：Steam 那边只会默默不生效，界面上这里是唯一线索 */
.arg-row.unknown .arg-flag {
  border-color: var(--danger-line);
  background: var(--danger-soft);
  color: var(--danger-text);
}

.arg-row.unknown .arg-desc {
  color: var(--danger-text);
}

/* 成对参数的后半截（-noborder / -h）：说明已经并进上一条，别再给一整段 */
.arg-row.secondary {
  opacity: 0.78;
}

/* ---------- MOD 校验 ---------- */

/* 左边是动作 + 实时进度，右边是「这一趟到底会做什么」。
   两栏各自有 min-width，窄窗口下自动堆成上下两块。 */
.check-layout {
  display: flex;
  gap: 22px;
  flex-wrap: wrap;
  align-items: flex-start;
}

.check-action {
  flex: 1 1 210px;
  min-width: 190px;
}

.check-detail {
  flex: 2 1 400px;
  min-width: 260px;
}

.check-detail .note {
  margin-bottom: 6px;
}

.check-list {
  margin: 0;
  padding-left: 18px;
  display: flex;
  flex-direction: column;
  gap: 5px;
  font-size: 12px;
  line-height: 1.55;
  color: var(--text-3);
}

.check-list b {
  color: var(--text-2);
  font-weight: 600;
}

.check-track {
  margin-top: 10px;
  height: 6px;
  border-radius: 999px;
  background: var(--fill);
  overflow: hidden;
}

.check-track span {
  display: block;
  height: 100%;
  border-radius: 999px;
  background: var(--accent-grad);
  transition: width 0.3s ease;
}

.check-live {
  display: flex;
  min-width: 0;
  margin-top: 6px;
  font-size: 12px;
  color: var(--text-2);
  white-space: nowrap;
}

/* ---------- 「去设置」定位到的那一项 ---------- */

/*
 * 从别的页面点「去设置」过来时，这一块要自己说明「就是这里」：
 * 铺一层浅红底 + 一圈描边，闪两下。
 *
 * 底色用 `inset 0 0 0 999px` 的阴影来铺，不用 `background-color`：
 * 阴影画在背景之上、文字之下，所以 ① 不覆盖输入框自己的白底，② 目标正好是
 * 整块 `.card`（MOD 库）时也不会把卡片原来的背景色顶掉、退出时闪一下白。
 * 描边用 outline，不占布局，页面不会因为高亮抖一下。
 */
.set-flash {
  border-radius: 8px;
  animation: set-flash 1.5s ease-out 2;
}

@keyframes set-flash {
  0% {
    box-shadow: inset 0 0 0 999px var(--accent-ring);
    outline: 2px solid var(--accent-line);
    outline-offset: 7px;
  }
  55% {
    box-shadow: inset 0 0 0 999px var(--accent-ring);
    outline: 2px solid var(--accent-line);
    outline-offset: 7px;
  }
  100% {
    box-shadow: inset 0 0 0 999px transparent;
    outline: 2px solid transparent;
    outline-offset: 7px;
  }
}

/* 关掉界面动画时不能闪：留一层静态底色 + 描边，同样等 JS 到点摘掉 */
html.no-motion .set-flash {
  animation: none;
  box-shadow: inset 0 0 0 999px var(--accent-ring);
  outline: 2px solid var(--accent-line);
  outline-offset: 7px;
}

/* ---------- 网络设置 / Steam 浏览加速 ---------- */

.net-accel {
  padding-top: 14px;
  border-top: 1px dashed var(--border);
}

.accel-err {
  color: var(--danger-text);
}

.accel-fp {
  word-break: break-all;
  user-select: all;
}

/* 全局代理 / Steam 浏览加速展开收起的高度过渡（高度由 JS 钩子写入）。
   只在动画期间 overflow:hidden，结束后恢复，免得裁掉内部的悬浮框。 */
.expand-enter-active,
.expand-leave-active {
  overflow: hidden;
  transition:
    height 0.24s cubic-bezier(0.22, 0.61, 0.36, 1),
    padding 0.24s cubic-bezier(0.22, 0.61, 0.36, 1),
    border-width 0.24s cubic-bezier(0.22, 0.61, 0.36, 1),
    opacity 0.18s ease;
}

/* 接管域名 / 证书指纹：悬浮框 */
.accel-pop {
  position: relative;
  display: inline-block;
}

/* 卡片带 backdrop-filter（雾璃皮肤）会各自建层叠上下文，悬浮框向下会盖不过后面的
   卡片；改为向上弹进本卡片内部，并在 hover 时把所在卡片整体抬到前面，双保险。 */
.card:has(.accel-pop:hover),
.card:has(.accel-pop:focus-within) {
  position: relative;
  z-index: 10;
}

/* 透明「桥」：盖住触发文字与悬浮框之间的 6px 间隙，鼠标往上移不会先离开 hover 区 */
.accel-pop::after {
  content: "";
  position: absolute;
  left: 0;
  bottom: 100%;
  width: min(420px, 82vw);
  height: 9px;
}

.accel-pop-box {
  position: absolute;
  left: 0;
  bottom: calc(100% + 6px);
  z-index: 30;
  display: flex;
  flex-direction: column;
  width: min(420px, 82vw);
  max-height: 340px;
  border: 1px solid var(--border-strong);
  border-radius: 10px;
  /* 实底：雾璃用 --panel-solid，留白本来就是实色 --panel-2，避免透出后面的字 */
  background: var(--panel-solid, var(--panel-2));
  box-shadow: 0 14px 36px rgba(0, 0, 0, 0.2), 0 2px 8px rgba(0, 0, 0, 0.08);
  color: var(--text-2);
  opacity: 0;
  visibility: hidden;
  transform: translateY(4px);
  transition: opacity 0.16s ease, transform 0.16s ease, visibility 0.16s;
  pointer-events: none;
  overflow: hidden;
}

.accel-pop:hover .accel-pop-box,
.accel-pop:focus-within .accel-pop-box {
  opacity: 1;
  visibility: visible;
  transform: translateY(0);
  pointer-events: auto;
}

.accel-pop-box > strong {
  flex: none;
  padding: 11px 14px 10px;
  font-size: 12px;
  font-weight: 600;
  color: var(--text);
  border-bottom: 1px solid var(--border);
}

.accel-pop-domains {
  flex: 1 1 auto;
  overflow-y: auto;
  display: flex;
  flex-direction: column;
  gap: 2px;
  padding: 6px 8px 8px;
}

.accel-pop-domain {
  display: block;
  padding: 4px 8px;
  border-radius: 6px;
  font-size: 12px;
  line-height: 1.5;
  color: var(--text-2);
  word-break: break-all;
  user-select: all;
  transition: background 0.12s, color 0.12s;
}

.accel-pop-domain:hover {
  background: var(--accent-soft);
  color: var(--accent-text);
}
</style>
