<script setup lang="ts">
import { computed, nextTick, onMounted, onUnmounted, reactive, ref, watch } from "vue";
import { api, toMessage } from "@/api";
import Icon from "@/components/Icon.vue";
import { useDownloads } from "@/composables/useDownloads";
import { useFavorites } from "@/composables/useFavorites";
import { useLibrary } from "@/composables/useLibrary";
import { useToast } from "@/composables/useToast";
import { translateTags, workshopTagLabel, WORKSHOP_TAG_GROUPS, WORKSHOP_TAGS } from "@/tags";
import { motionAllowed } from "@/composables/useMotion";
import { tagPanelOpen } from "@/composables/useTagPanel";
import type { BrowseItem } from "@/types";
import { REQUEST_MODE_OWN_KEY } from "@/types";
import { formatBytes, formatRelative, hueOf } from "@/utils";

const emit = defineEmits<{
  /** 点卡片：交给解析页看详情（合集则是展开子项） */
  /** 第二参数是「这条是不是合集」：解析页靠它拼 /workshop 链接，才能展开子项列表 */
  (e: "resolve", id: string, isCollection?: boolean): void;
  /** 显式选了直连又没配 key：把用户送去设置页 */
  (e: "goto-settings"): void;
  /** 没有自建库时点下载：弹出「新建库」对话框 */
  (e: "create-library"): void;
}>();

/**
 * 排序名必须和后端 `browse_sort_key` 的白名单一致，认不出来的一律回「最近更新」。
 *
 * 默认不是「热门」：MOD 的价值在「最近还在改」，trend 会长期把几个老牌热门顶在
 * 前面，用户点进浏览页想看的其实是这两天有什么新的。
 */
const SORTS = [
  { key: "recent_updated", label: "最近更新" },
  { key: "trend", label: "热门" },
  { key: "newest", label: "最新发布" },
  { key: "top_rated", label: "最多好评" },
  { key: "most_subscribed", label: "订阅最多" },
];

/** 后端同样是 8 个；不提示的话第 9 个会被静默丢掉 */
const MAX_TAGS = 8;
/**
 * Steam 的 `page` 形式只到 501 页（实测 502 起返回空数组，全库却有 730 页）。
 * 所以整条翻页链都走 cursor：第 1 页用 `*`，之后用上一页响应的 nextCursor。
 * 游标链必须逐页建立，因此按页码缓存，翻回去再翻回来不用重走一遍。
 */
function freshCursors(): Map<number, string> {
  return new Map([[1, "*"]]);
}

const toast = useToast();
const { mods, modLibraries, activeId, tagLang, requestMode, steamApiKey } = useLibrary();
const { add, starting } = useDownloads();
const favorites = useFavorites();

/* ---------------- 状态 ---------------- */

const page = ref(1);
const total = ref(0);
const items = ref<BrowseItem[]>([]);
const loading = ref(false);
const error = ref<string | null>(null);
/** 根节点：翻页后要拿它找到外层的滚动容器 */
const root = ref<HTMLElement | null>(null);

/* ---------------- 虚拟滚动 ----------------
 * 一页 100 张卡片全挂在 DOM 上是滚动卡顿的主因（每张还有 backdrop-filter 和 3 个标签）。
 * 卡片等高（标题固定两行、封面固定 16:9），所以按行虚拟：只渲染视口前后各 2 行，
 * 上下用占位撑出总高度，滚动条位置和亲手拖到底部的行为都保持原样。
 */
const GAP = 12;
const MIN_COL = 212;
/** 视口上下各多渲染几行，快速拖动时不露白 */
const OVERSCAN = 2;
/** 卡片布局高度 + gap 的兜底值；真实值在卡片渲染后由 ResizeObserver 覆盖 */
const ROW_FALLBACK = 300;
const resultsEl = ref<HTMLElement | null>(null);
const gridEl = ref<HTMLElement | null>(null);
const scrollY = ref(0);
const viewportH = ref(600);
const colCount = ref(1);
const rowHeight = ref(ROW_FALLBACK);
/** 正在滚动：滚动期间掐掉 hover 动效，避免鼠标划过一排卡片时连续重绘 */
const scrolling = ref(false);
let scrollIdle: ReturnType<typeof setTimeout> | undefined;
let resizeObserver: ResizeObserver | undefined;

/** 封面框实测宽度（CSS px）：封面要多少像素的图由它 × 设备像素比决定 */
const coverW = ref(0);
/** 设备像素比单独存一份：窗口拖到另一块屏时 dpr 会变，封面要按新 dpr 重新取图 */
const dpr = ref(window.devicePixelRatio || 1);

const sort = ref("recent_updated");
const filetype = ref(0);
/** 输入框里的字（还没提交） */
const keyword = ref("");
/** 已提交的搜索词：只有它进请求，避免每敲一个字就打一次 Steam */
const applied = ref("");
const tags = ref<string[]>([]);
const matchAll = ref(false);
const excludedTags = ref<string[]>([]);
/** Steam 只在 trend(query_type=3) 下认这个开关，且有搜索词时会被忽略 */
const recentVotes = ref(false);
/**
 * 标签面板默认收起；展开状态放在模块作用域（`useTagPanel`），切页回来还是上次的
 * 样子，但不落盘——软件退出后重新打开回到收起。
 */
const showAllTags = tagPanelOpen;

/** 面板容器：展开 / 收起要在两个 `auto` 高度之间过渡，只能量完再补间 */
const tagBox = ref<HTMLElement | null>(null);

/**
 * 展开 / 收起标签面板，带高度过渡。
 *
 * 两块内容不一样（展开是完整分组面板，收起是已选标签条），CSS 没法在 `auto`
 * 之间过渡，所以量一次前后高度用 WAAPI 补间；动画结束元素回到 `auto`，
 * 不留固定高度，窗口缩放后也不会卡在旧尺寸。系统要求减少动态效果时直接切。
 */
async function setTagPanel(open: boolean) {
  if (showAllTags.value === open) return;
  const el = tagBox.value;
  const from = el?.getBoundingClientRect().height ?? 0;
  showAllTags.value = open;
  await nextTick();
  const to = el?.getBoundingClientRect().height ?? 0;
  if (!el || !motionAllowed() || from < 1 || Math.abs(to - from) < 1) return;
  el.animate(
    [
      { height: `${from}px`, overflow: "hidden" },
      { height: `${to}px`, overflow: "hidden" },
    ],
    { duration: 220, easing: "cubic-bezier(.2,.7,.2,1)" },
  );
}

function isRequired(tag: string) {
  return tags.value.includes(tag);
}

function isExcluded(tag: string) {
  return excludedTags.value.includes(tag);
}
/** 页码 → 请求该页时用的游标 */
let pageCursors = freshCursors();

const targetLib = ref<string | null>(null);
/**
 * 真正能当下载目标的库：只认自建库。
 *
 * 当前激活的可能是游戏库（`left4dead2/addons`），而 `modLibraries` 里没有它，
 * 这里 find 不到就是 null——按钮变「先建库」，绝不会把工坊包直接写进游戏目录。
 */
const targetLibrary = computed(
  () => modLibraries.value.find((lib) => lib.id === targetLib.value) ?? null,
);

// 库是异步加载的：首次进这个页面时 activeId 还是 null，一上来就快照会留空，
// 于是一整页卡片全变成「先建 MOD 库」。库列表到位后把目标库补上，
// 同时兜底处理库被移除（或当前选中项已不存在）的情况。
//
// `activeId` 可能是游戏库 id，它不在 `modLibraries` 里，不能直接当目标库用。
watch(
  () => [modLibraries.value.length, activeId.value] as const,
  () => {
    const ids = modLibraries.value.map((l) => l.id);
    if (targetLib.value && ids.includes(targetLib.value)) return;
    const active = activeId.value;
    targetLib.value = active && ids.includes(active) ? active : (ids[0] ?? null);
  },
  { immediate: true },
);
const addingId = ref<string | null>(null);
/** 封面 404 的 id：Steam 缩略图偶尔挂，别留一个空洞 */
const brokenCovers = ref<string[]>([]);
/**
 * 方图封面的 id：Steam 有些预览图是 1:1，16:9 容器用 cover 会把上下裁掉。
 * 加载后按比例判定，方图改用 contain 完整显示（宽图仍铺满）。
 */
const squareCovers = ref<string[]>([]);

/**
 * 匿名模式一定可以浏览（走内置中转）；只有 API 模式没填 Key 时才拦下来。
 * 中转地址字段已不再决定链路，门禁只看模式。
 */
const configured = computed(() =>
  requestMode.value === REQUEST_MODE_OWN_KEY ? !!steamApiKey.value : true,
);

/** 库里已有的工坊 id：卡片上标「已入库」，不用每次渲染都遍历 4900 条 */
const ownedIds = computed(() => {
  const set = new Set<string>();
  for (const mod of mods.value) {
    if (mod.workshopId) set.add(mod.workshopId);
  }
  return set;
});

const totalPages = computed(() => Math.max(1, Math.ceil(total.value / 100)));

/**
 * 虚拟窗口：按行算出这一段该渲染哪些卡片。
 * startRow/endRow 用 scrollY 推，上下留 OVERSCAN 行缓冲；padding 用真实行高撑出
 * 完整滚动高度，滚动条长度和拖动感觉跟全量渲染时一致。
 */
const totalRows = computed(() => Math.ceil(items.value.length / colCount.value));
const startRow = computed(() =>
  Math.max(0, Math.floor(scrollY.value / rowHeight.value) - OVERSCAN),
);
const endRow = computed(() =>
  Math.min(
    totalRows.value,
    Math.ceil((scrollY.value + viewportH.value) / rowHeight.value) + OVERSCAN,
  ),
);
const visibleItems = computed(() =>
  items.value.slice(startRow.value * colCount.value, endRow.value * colCount.value),
);
const paddingTop = computed(() => startRow.value * rowHeight.value);
const paddingBottom = computed(() =>
  Math.max(0, (totalRows.value - endRow.value) * rowHeight.value),
);
/** 网格用固定列数（列宽 1fr 平分），不再 auto-fill——虚拟窗口的行数要跟列数对得上 */
const gridStyle = computed(() => ({
  gridTemplateColumns: `repeat(${colCount.value}, minmax(0, 1fr))`,
  // 行高钉成实测值：卡片正文长短不一时也不会把某一行撑高，
  // 滚动几何才和虚拟窗口的估算严格一致（否则误差按行累积，后面整屏空白）
  gridAutoRows: `${Math.max(1, rowHeight.value - GAP)}px`,
  paddingTop: `${paddingTop.value}px`,
  paddingBottom: `${paddingBottom.value}px`,
}));

/**
 * 只算封面框宽度，不依赖卡片已渲染。
 *
 * 封面要多少像素的图取决于它，而卡片第一次渲染就得拿定主意——等网格量完再改，
 * 同一张封面会先按兜底尺寸下一遍、再按真实尺寸下一遍。
 */
function measureCoverWidth() {
  const results = resultsEl.value;
  if (!results) return;
  const inner = results.clientWidth - 6;
  if (inner <= 0) return;
  const cols = Math.max(1, Math.floor((inner + GAP) / (MIN_COL + GAP)));
  coverW.value = (inner - GAP * (cols - 1)) / cols;
  dpr.value = window.devicePixelRatio || 1;
}

/**
 * 容器尺寸变化（窗口缩放、字号切换）时重算列数和行高。
 *
 * 顺序很关键：列数一变，卡片宽度跟着变，卡片高度（封面是 16:9）也就变了。
 * 以前是先赋值 `colCount` 再同步量 `.tile`，量的还是上一轮列数的布局——首次进页面
 * `colCount` 初值是 1，那张「单列、占满整行」的卡片能把行高量成 900px，之后整个
 * 虚拟窗口都按 900 算，滚到中后段就整屏空白。所以改完列数必须等一帧再量。
 */
async function measureGrid() {
  measureCoverWidth();
  const results = resultsEl.value;
  const grid = gridEl.value;
  if (!results || !grid) return;
  viewportH.value = results.clientHeight;
  // 用 results 的宽度算列数（减掉左右 padding），和 auto-fill 的规则一致
  const inner = results.clientWidth - 6;
  const cols = Math.max(1, Math.floor((inner + GAP) / (MIN_COL + GAP)));
  if (cols !== colCount.value) {
    colCount.value = cols;
    await nextTick();
  }
  // 取最高的一张：卡片正文（标题行数）会差几个像素，按最大值留出行距，
  // 宁可行尾多一点空，也不要后面的行越走越偏。
  //
  // 量之前必须先把行高放开：行高被 grid-auto-rows 钉成上一轮的实测值，
  // 卡片又被 height:100% 填满，直接量只会量到那个旧值——窗口缩放、列数变了
  // 也永远不更新，卡片被硬压/硬拉。
  const pinned = grid.style.gridAutoRows;
  grid.style.gridAutoRows = "auto";
  let tallest = 0;
  for (const tile of grid.querySelectorAll<HTMLElement>(".tile")) {
    tallest = Math.max(tallest, tile.offsetHeight);
  }
  grid.style.gridAutoRows = pinned;
  if (tallest > 0) rowHeight.value = tallest + GAP;
}

/** 滚动事件：更新虚拟窗口，滚动期间标记 scrolling 关掉 hover 动效 */
function onScroll() {
  const el = resultsEl.value;
  if (!el) return;
  scrollY.value = el.scrollTop;
  scrolling.value = true;
  if (scrollIdle) clearTimeout(scrollIdle);
  scrollIdle = setTimeout(() => {
    scrolling.value = false;
  }, 120);
}

/* ---------------- 加载 ---------------- */

/**
 * 请求序号：连点标签会同时飞好几个请求，回来顺序不定。
 * 只认最后一次发出去的那个，否则界面会「点了 A 却显示 B 的结果」。
 */
let seq = 0;

/**
 * 翻页 / 换筛选后回到卡片区顶部。
 *
 * 滚动容器是 `.results`（只有卡片区滚，页头和筛选条固定在原位）：一页 100 张卡片，
 * 用户翻到一半点「下一页」，不回去就会停在新一页的中间，还以为漏了几十条。
 */
function scrollTop() {
  const scroller = resultsEl.value;
  if (!scroller) return;
  scroller.scrollTop = 0;
  scrollY.value = 0;
  // 浏览器可能在 reload 后异步恢复旧滚动位置（且不触发 scroll 事件），
  // 下一帧再归零一次，避免虚拟窗口停在顶部而容器 Actual 滚到中间、露出空白。
  requestAnimationFrame(() => {
    if (scroller.scrollTop !== 0) scroller.scrollTop = 0;
    scrollY.value = scroller.scrollTop;
  });
}

/** 换筛选后旧游标全部作废，从第 1 页重新建立链 */
function resetCursors() {
  pageCursors = freshCursors();
}

async function load(nextPage = page.value) {
  if (!configured.value) return;
  const mine = ++seq;
  loading.value = true;
  error.value = null;
  try {
    let target = nextPage;
    // 游标链是逐页建立的。筛选变化、异常恢复后可能缺某一页的游标，
    // 这时从头重来，绝不发一个 page=502 的空白请求。
    if (target > 1 && !pageCursors.has(target)) {
      resetCursors();
      target = 1;
    }
    const res = await api.workshopBrowse({
      page: target,
      cursor: pageCursors.get(target) ?? null,
      sort: sort.value,
      search: applied.value,
      tags: tags.value,
      matchAll: matchAll.value,
      excludedTags: excludedTags.value,
      recentVotes: recentVotes.value && !applied.value,
      filetype: filetype.value,
    });
    if (mine !== seq) return;
    if (res.total > 0 || !res.items.length) total.value = res.total;
    items.value = res.items;
    page.value = res.page;
    if (res.nextCursor) pageCursors.set(res.page + 1, res.nextCursor);
    brokenCovers.value = [];
    squareCovers.value = [];
    // 等新卡片进 DOM 再量一次真实行高（列数已经由容器宽度定好，量之前还要等网格重排）
    await nextTick();
    await measureGrid();
    scrollTop();
  } catch (err) {
    if (mine !== seq) return;
    error.value = toMessage(err);
  } finally {
    if (mine === seq) loading.value = false;
  }
}

onMounted(() => {
  if (resultsEl.value) {
    resizeObserver = new ResizeObserver(() => measureGrid());
    resizeObserver.observe(resultsEl.value);
  }
  measureCoverWidth();
  void load(1);
  // 星标要点亮得先知道哪些已经收过：这里顺手读一次（内部只读一次盘）
  void favorites.load();
  window.addEventListener("keydown", onKeydown);
});

onUnmounted(() => {
  window.removeEventListener("keydown", onKeydown);
  resizeObserver?.disconnect();
  if (scrollIdle) clearTimeout(scrollIdle);
});

/**
 * F5 刷新 + PageUp / PageDown 翻页。
 * 全局（main.ts）已在捕获阶段吃掉 F5 的浏览器默认刷新，这里只负责业务动作：
 * F5 重新拉取当前页（保留页码与筛选条件），PageUp/PageDown 接管成翻页。
 *
 * 组件是 v-show 常驻的（解析页也在 DOM 里），所以先用 offsetParent 确认浏览页可见；
 * 输入框 / 文本域 / 可编辑区里对翻页放行，免得打字时按 PageDown 把列表翻走。
 */
function onKeydown(e: KeyboardEvent) {
  if (e.altKey || e.ctrlKey || e.metaKey || e.shiftKey) return;
  if (root.value?.offsetParent == null) return;

  if (e.key === "F5") {
    e.preventDefault();
    void load(page.value);
    return;
  }

  if (e.key !== "PageUp" && e.key !== "PageDown") return;
  const t = e.target as HTMLElement | null;
  if (
    t &&
    (t.isContentEditable || t.tagName === "INPUT" || t.tagName === "TEXTAREA" || t.tagName === "SELECT")
  ) {
    return;
  }
  e.preventDefault();
  goPage(e.key === "PageUp" ? page.value - 1 : page.value + 1);
}

/** 卡片右上角的星标：收藏 / 取消收藏，不跳解析页 */
async function toggleFavorite(item: BrowseItem) {
  await favorites.toggle(item);
}

/**
 * 所有筛选条件合成一个 key：一次 tick 里改多个（打开「近期活跃」会顺带切到热门）
 * 只发一次请求，不会先用旧排序打一遍再用新排序打一遍。
 */
const filterKey = computed(() =>
  [
    sort.value,
    filetype.value,
    matchAll.value,
    recentVotes.value,
    tags.value.join(","),
    excludedTags.value.join(","),
  ].join("|"),
);
watch(filterKey, () => {
  resetCursors();
  void load(1);
});

function submitSearch() {
  applied.value = keyword.value.trim();
  resetCursors();
  void load(1);
}

function clearSearch() {
  keyword.value = "";
  applied.value = "";
  resetCursors();
  void load(1);
}

function toggleTag(tag: string) {
  const index = tags.value.indexOf(tag);
  if (index >= 0) {
    tags.value.splice(index, 1);
    return;
  }
  if (tags.value.length >= MAX_TAGS) {
    toast.info(`最多同时选 ${MAX_TAGS} 个标签，先取消一个再试`);
    return;
  }
  // 同一个标签不能既要求又排除，否则结果恒为空
  const excluded = excludedTags.value.indexOf(tag);
  if (excluded >= 0) excludedTags.value.splice(excluded, 1);
  tags.value.push(tag);
}

function toggleExcluded(tag: string) {
  const index = excludedTags.value.indexOf(tag);
  if (index >= 0) {
    excludedTags.value.splice(index, 1);
    return;
  }
  if (excludedTags.value.length >= MAX_TAGS) {
    toast.info(`最多排除 ${MAX_TAGS} 个标签，先取消一个再试`);
    return;
  }
  const required = tags.value.indexOf(tag);
  if (required >= 0) tags.value.splice(required, 1);
  excludedTags.value.push(tag);
}

/** 近期活跃只在 trend 下生效，勾选时把排序切到热门，界面和请求保持一致 */
function onRecentChange() {
  if (recentVotes.value) sort.value = "trend";
}

function goPage(next: number) {
  const clamped = Math.min(Math.max(1, next), totalPages.value);
  if (clamped === page.value) return;
  void load(clamped);
}

/* ---------------- 展示 ---------------- */

/** 标签走项目的统一翻译表；翻不出来的原样显示 */
function tagLabel(tag: string) {
  return translateTags([tag], tagLang.value)[0] ?? tag;
}

/**
 * 筛选面板里那一行字：跟设置里的「标签语言」走。
 *
 * 中文模式下 `Survivors` 显示成「幸存者」（它在这个分组里就是总标签），
 * 原文模式就照 Steam 原样，一个汉字都不混进去。
 */
function panelTagLabel(tag: string) {
  return tagLang.value === "en" ? tag : workshopTagLabel(tag);
}

/** 筛选面板里按钮的提示：只说动作和标签本身，不再把另一种语言的原文也塞进来 */
function tagAction(verb: string, tag: string) {
  return `${verb} ${panelTagLabel(tag)}`;
}

/** 订阅数太长了：12.3 万比 123456 好读，卡片上也没空间 */
function shortNum(value: number) {
  if (value >= 100_000_000) return `${(value / 100_000_000).toFixed(1)} 亿`;
  if (value >= 10_000) return `${(value / 10_000).toFixed(1)} 万`;
  return String(value);
}

function coverStyle(item: BrowseItem) {
  return { "--hue": String(hueOf(item.title)) };
}

function markBroken(id: string) {
  if (!brokenCovers.value.includes(id)) brokenCovers.value.push(id);
}

function isBroken(id: string) {
  return brokenCovers.value.includes(id);
}

/** 图片加载完读原始比例：接近正方形就用 contain，别把方图上下裁掉 */
function onCoverLoad(e: Event, id: string) {
  const img = e.target as HTMLImageElement;
  const ratio = img.naturalWidth / img.naturalHeight;
  if (ratio > 0.8 && ratio < 1.25 && !squareCovers.value.includes(id)) {
    squareCovers.value.push(id);
  }
}

function isSquare(id: string) {
  return squareCovers.value.includes(id);
}

/** 塞进 CSS 变量当 url("…") 用，先转义引号和反斜杠，免得样式值被截断 */
function cssUrl(url: string) {
  return `url("${url.replace(/\\/g, "\\\\").replace(/"/g, '\\"')}")`;
}

/* ---------------- 封面取图尺寸 ----------------
 * 工坊给的 preview_url 是原图：1024² 的 PNG、甚至几 MB 的动图，而卡片上只占 275×155。
 * Steam 图床认 imw / imh + ima=fit&impolicy=Letterbox 这套参数（**不带** letterbox=true
 * 时是「等比缩进框里」，输出尺寸自己跟着比例走，不补黑边），所以请求像素直接按
 * 封面框实测尺寸 × dpr 算：窗口拉大、列数变多时档位自动跟着变。
 */
const COVER_STEPS = [128, 160, 192, 224, 256, 288, 320, 384, 448, 512, 640, 768];
/** 向上取档：窗口拖一两个像素不该换一组 URL 把整屏封面重下一遍 */
function snapCoverPx(px: number) {
  for (const step of COVER_STEPS) if (px <= step) return step;
  return COVER_STEPS[COVER_STEPS.length - 1];
}
/** 向下取档：动图那档宁小勿大（往大要只会把字节堆上去，画质并不会更好） */
function snapCoverPxDown(px: number) {
  let pick = COVER_STEPS[0];
  for (const step of COVER_STEPS) if (step <= px) pick = step;
  return pick;
}

/** 一次请求的框：宽按实测，高按 16:9（方图会缩成正方，不补边也不裁） */
const coverBox = computed(() => {
  const w = snapCoverPx(Math.round((coverW.value || 268) * dpr.value));
  return { w, h: Math.max(2, Math.round((w * 9) / 16)) };
});

/** 动图压一档：Steam 对 GIF 只缩尺寸、不降帧，按框的 45% 要能把字节砍到三分之一 */
const GIF_BOX_SCALE = 0.45;

/** 封面是静态图还是动图（HEAD 探到的），决定走哪个档位 */
const coverKind = reactive<Record<string, "gif" | "static">>({});
/** 图床不认参数时的退路：这张已经退回原图了，别再拼参数 */
const rawCovers = reactive<Record<string, boolean>>({});
const kindProbing = new Set<string>();

function coverSrc(item: BrowseItem, kind: "gif" | "static" | undefined = coverKind[item.id]) {
  const raw = item.previewUrl;
  if (!raw) return "";
  // 只有 Steam 图床认这套参数，别的地址（本地缓存等）原样用
  if (rawCovers[item.id] || !/steamusercontent\.com\/ugc\//.test(raw)) return raw;
  const scaled = kind === "gif" ? snapCoverPxDown(coverBox.value.w * GIF_BOX_SCALE) : coverBox.value.w;
  const h = Math.max(2, Math.round((scaled * 9) / 16));
  return `${raw}?imw=${scaled}&imh=${h}&ima=fit&impolicy=Letterbox`;
}

/**
 * 封面是不是动图只能问一次 CDN：图床对 GIF 也照缩尺寸，但「按框要」会把几百 KB 的
 * 动图放大重编码（字节更大还更糊），所以先 HEAD 看 content-type，是动图就用小一档。
 * HEAD 只回响应头，几百字节，而且按 URL 走 HTTP 缓存，滚动回头不会重探。
 */
async function probeCoverKinds(list: BrowseItem[]) {
  for (const item of list) {
    const id = item.id;
    if (!item.previewUrl || coverKind[id] || kindProbing.has(id)) continue;
    kindProbing.add(id);
    try {
      const res = await fetch(coverSrc(item, "static"), { method: "HEAD" });
      const type = res.headers.get("content-type") ?? "";
      coverKind[id] = /gif/i.test(type) ? "gif" : "static";
    } catch {
      // 探不到就当静态图：宁可清晰，也别因为一次 HEAD 失败把封面降成糊图
      coverKind[id] = "static";
    } finally {
      kindProbing.delete(id);
    }
  }
}

/** 只探当前可见的那几张：一页 100 条全探一遍没必要，滚到哪儿探到哪儿 */
watch(visibleItems, (list) => void probeCoverKinds(list), { immediate: true });

/**
 * 图床不认参数（4xx）时退回原图，别让整张封面直接变成字母占位。
 *
 * 注意这里要挡一下「换地址」的情况：窗口缩放会让档位变化、`src` 被换掉，浏览器
 * 把上一个没下完的请求 abort 掉也会触发 error——那不是真失败，地址已经换人了。
 */
function onCoverError(e: Event, item: BrowseItem) {
  const img = e.target as HTMLImageElement;
  if (img.getAttribute("src") !== coverSrc(item)) return;
  if (!rawCovers[item.id] && item.previewUrl && /steamusercontent\.com\/ugc\//.test(item.previewUrl)) {
    rawCovers[item.id] = true;
    return;
  }
  markBroken(item.id);
}

/* ---------------- 下载 ---------------- */

async function download(item: BrowseItem) {
  if (!targetLibrary.value) return;
  addingId.value = item.id;
  try {
    const result = await add({
      workshopId: item.id,
      libraryId: targetLibrary.value.id,
      title: item.title,
      thumb: item.previewUrl,
    });
    if (result) {
      toast.success(
        result.created
          ? `已加入下载队列：${item.title}`
          : `已经在队列里了：${item.title}`,
      );
    }
  } finally {
    addingId.value = null;
  }
}
</script>

<template>
  <div ref="root" class="browse">
    <!-- 筛选：搜索框 + 搜索 + 排序 + 类型 + 近期活跃 + 刷新同一行 -->
    <div class="filters card">
      <div class="row">
        <div class="search-box">
          <Icon name="search" :size="15" />
          <input
            v-model="keyword"
            class="search-input"
            placeholder="搜索工坊标题或简介，回车确认"
            @keydown.enter.prevent="submitSearch"
          />
          <button v-if="keyword" class="clear" title="清除" @click="clearSearch">
            <Icon name="x" :size="13" />
          </button>
        </div>
        <button class="btn btn-primary" :disabled="loading" @click="submitSearch">搜索</button>
        <label class="field">
          <span>排序</span>
          <select v-model="sort" class="select">
            <option v-for="option in SORTS" :key="option.key" :value="option.key">
              {{ option.label }}
            </option>
          </select>
        </label>
        <label class="field">
          <span>类型</span>
          <select v-model.number="filetype" class="select">
            <option :value="0">物品</option>
            <option :value="1">合集</option>
          </select>
        </label>
        <label
          class="match-all recent"
          :class="{ disabled: !!applied }"
          :title="
            applied
              ? '搜索模式下 Steam 会忽略这个筛选，先清空搜索词再用'
              : '只看近 7 天有投票的物品，自动按热门排序'
          "
        >
          <input
            v-model="recentVotes"
            type="checkbox"
            :disabled="!!applied"
            @change="onRecentChange"
          />
          近期活跃
        </label>
        <button class="btn btn-ghost btn-sm refresh" :disabled="loading" @click="load(page)">
          <Icon name="refresh" :size="14" />
          刷新
        </button>
      </div>
    </div>

    <!--
      标签筛选：展开时是完整的 Steam 风格分组面板，分类与标签跟着「标签语言」设置走
      （中文 / 英文），不再用悬浮提示补另一种语言。外层 `tagBox` 只用于量高度。
    -->
    <div ref="tagBox" class="tag-disclosure">
      <div v-if="showAllTags" class="tag-panel card">
      <div class="panel-head">
        <span class="filter-label">标签筛选 · {{ WORKSHOP_TAGS.length }} 个</span>
        <span class="panel-hint">＋ 要求 · − 排除，两边各最多 {{ MAX_TAGS }} 个</span>
        <label v-if="tags.length > 1" class="match-all">
          <input v-model="matchAll" type="checkbox" />
          全部命中
        </label>
        <div class="panel-actions">
          <button v-if="tags.length" class="tag-chip reset" @click="tags = []">清除筛选</button>
          <button v-if="excludedTags.length" class="tag-chip reset" @click="excludedTags = []">
            清除排除
          </button>
          <button class="tag-chip" @click="setTagPanel(false)">收起</button>
        </div>
      </div>
      <div class="tag-columns">
        <div v-for="group in WORKSHOP_TAG_GROUPS" :key="group.en" class="tag-column">
          <!-- 分组标题也跟着标签语言走：原文模式整块都是英文，中文模式才是「幸存者」 -->
          <div class="column-title">{{ tagLang === "en" ? group.en : group.label }}</div>
          <div
            v-for="tag in group.tags"
            :key="tag"
            class="tag-row"
            :class="{ required: isRequired(tag), excluded: isExcluded(tag) }"
          >
            <button
              class="tag-op plus"
              :class="{ on: isRequired(tag) }"
              :title="tagAction('要求', tag)"
              @click="toggleTag(tag)"
            >
              +
            </button>
            <button
              class="tag-op minus"
              :class="{ on: isExcluded(tag) }"
              :title="tagAction('排除', tag)"
              @click="toggleExcluded(tag)"
            >
              −
            </button>
            <span class="tag-name">{{ panelTagLabel(tag) }}</span>
          </div>
        </div>
      </div>
    </div>

    <!-- 收起态：只列当前生效的要求 / 排除标签，点标签即可移除 -->
    <div v-else class="selected-tags card">
      <div class="selected-group">
        <span class="filter-label">筛选</span>
        <button
          v-for="tag in tags"
          :key="tag"
          class="tag-chip selected"
          :title="tagAction('移除', tag)"
          @click="toggleTag(tag)"
        >
          {{ panelTagLabel(tag) }} <span class="x">×</span>
        </button>
        <span v-if="!tags.length" class="empty-hint">未选</span>
      </div>
      <div class="selected-group">
        <span class="filter-label">排除</span>
        <button
          v-for="tag in excludedTags"
          :key="tag"
          class="tag-chip selected exclude"
          :title="tagAction('移除', tag)"
          @click="toggleExcluded(tag)"
        >
          {{ panelTagLabel(tag) }} <span class="x">×</span>
        </button>
        <span v-if="!excludedTags.length" class="empty-hint">未选</span>
      </div>
      <label v-if="tags.length > 1" class="match-all">
        <input v-model="matchAll" type="checkbox" />
        全部命中
      </label>
      <button class="tag-chip expand" @click="setTagPanel(true)">展开标签筛选 ▾</button>
      </div>
    </div>

    <!-- 统计行固定在卡片区上方：放进 .results 会跟着卡片滚走，还会被第一行卡片顶掉 -->
    <div v-if="configured && !error" class="summary">
      <span v-if="loading" class="faint">正在加载…</span>
      <span v-else class="faint">
        共 <b>{{ total.toLocaleString() }}</b> 个{{ filetype === 1 ? "合集" : "物品" }} · 第
        {{ page }} / {{ totalPages }} 页
      </span>
    </div>

    <!-- 列表卡片：卡片区和分页条同一个卡，分页贴在卡片底部 -->
    <div class="list-card card">
      <!-- 错误提示贴在卡片区顶部：只提示，不清空上一次的列表 -->
      <div v-if="error" class="error-bar">
        <Icon name="alert" :size="16" />
        <span>{{ error }}</span>
        <button class="btn btn-sm" :disabled="loading" @click="load(page)">重试</button>
      </div>

      <!-- 卡片区：筛选 / 标签 / 统计固定在上面，只有这一块在容器里滚 -->
      <div
        ref="resultsEl"
        class="results"
        :class="{ scrolling }"
        @scroll.passive="onScroll"
      >
        <!-- 没配任何通道 -->
      <div v-if="!configured" class="state card gate">
      <Icon name="workshop" :size="22" />
      <div class="gate-body">
        <h3>还读不到工坊列表</h3>
        <p>
          API 模式还没填 Steam Web API Key，工坊列表读不到；请到「设置 → 访问模式」填写，
          或切回匿名模式（工坊与服务器列表走内置中转，不用自己申请 Key）。
        </p>
        <button class="btn btn-sm" @click="emit('goto-settings')">去设置</button>
      </div>
    </div>

    <template v-else>
      <!-- 首屏骨架：有内容时不清空，只压低透明度，避免翻页闪烁 -->
      <div v-if="loading && !items.length" class="grid skeleton-grid">
        <div v-for="index in 8" :key="index" class="tile card">
          <div class="cover-frame"><div class="cover skeleton" /></div>
          <div class="tile-body">
            <div class="skeleton line title-sk" style="width: 82%" />
            <div class="skeleton line title-sk" style="width: 54%" />
            <div class="skeleton line meta-sk" style="width: 60%" />
            <div class="skeleton chip-sk" style="width: 58px" />
            <div class="skeleton btn-sk" style="width: 78px" />
          </div>
        </div>
      </div>

      <!-- 出错时不再重复提示：上面的 error-bar 已经带了错误原因和「重试」按钮 -->
      <div v-else-if="!items.length && !error" class="state card">
        <Icon name="search" :size="18" />
        <p>没有匹配的内容{{ applied ? `：「${applied}」` : "" }}。换个关键词，或者清掉标签试试。</p>
      </div>

      <div ref="gridEl" v-else class="grid" :class="{ dim: loading }" :style="gridStyle">
        <!-- 整张卡片可点：只看封面和标题能点的话，用户点在空白处会以为坏了。
             「下载」那颗按钮必须 stop：不拦的话点一下既入队又去解析，白跑一趟 -->
        <article
          v-for="item in visibleItems"
          :key="item.id"
          class="tile card"
          :title="`查看 #${item.id} 的详情`"
          @click="emit('resolve', item.id, item.isCollection)"
        >
          <button class="cover-btn" @click.stop="emit('resolve', item.id, item.isCollection)">
            <div
              v-if="item.previewUrl && !isBroken(item.id)"
              class="cover-frame"
              :class="{ square: isSquare(item.id) }"
              :style="{ '--cover-url': cssUrl(coverSrc(item)) }"
            >
              <!-- 先由 HEAD 探明是静态图还是动图，再决定要不要下、下多大：
                   蒙一下先下，动图会白白多下一份几百 KB 的原尺寸。
                   `coverW` 同理——封面框还没量出来就先别定地址，否则量完一换档，
                   同一张图要下两遍（前一遍还是被 abort 掉的半截） -->
              <img
                v-if="coverKind[item.id] && coverW"
                class="cover"
                :src="coverSrc(item)"
                alt=""
                loading="lazy"
                decoding="async"
                @load="onCoverLoad($event, item.id)"
                @error="onCoverError($event, item)"
              />
            </div>
            <div v-else class="cover cover-fallback" :style="coverStyle(item)">
              {{ item.title.slice(0, 1) }}
            </div>
            <span v-if="item.isCollection" class="badge">合集</span>
            <span v-if="ownedIds.has(item.id)" class="badge owned">已入库</span>
          </button>

          <!-- 收藏：压在封面右上角。放在 cover-btn 外面——button 里再套 button
               在 HTML 里是非法的，点了也会被外层按钮的点击吞掉 -->
          <button
            class="fav-btn"
            :class="{ on: favorites.has(item.id) }"
            :title="favorites.has(item.id) ? '取消收藏' : '收藏，之后去「收藏」页挑'"
            @click.stop="toggleFavorite(item)"
          >
            <Icon name="star" :size="15" />
          </button>

          <div class="tile-body">
            <h3 class="title" :title="item.title">
              {{ item.title }}
            </h3>
            <div class="meta">
              <span title="订阅数">
                <Icon name="download" :size="12" />
                {{ shortNum(item.subscriptions) }}
              </span>
              <span v-if="item.fileSize">· {{ formatBytes(item.fileSize) }}</span>
              <span title="最后更新">· {{ formatRelative(item.timeUpdated * 1000) }}</span>
            </div>
            <div class="tags-row">
              <span v-for="tag in item.tags.slice(0, 3)" :key="tag" class="chip">
                {{ tagLabel(tag) }}
              </span>
            </div>
            <div class="actions" @click.stop>
              <button
                v-if="item.isCollection"
                class="btn btn-sm"
                @click="emit('resolve', item.id, item.isCollection)"
              >
                <Icon name="layers" :size="13" />
                查看合集
              </button>
              <button
                v-else-if="!targetLibrary"
                class="btn btn-sm"
                title="下载需要一个 MOD 库，游戏目录不能当库用"
                @click="emit('create-library')"
              >
                <Icon name="plus" :size="13" />
                先建 MOD 库
              </button>
              <button
                v-else
                class="btn btn-sm btn-primary"
                :disabled="addingId === item.id || starting"
                @click="download(item)"
              >
                <Icon name="download" :size="13" />
                {{ ownedIds.has(item.id) ? "重新下载" : "下载" }}
              </button>
            </div>
          </div>
        </article>
      </div>

      </template>
      </div>

      <!-- 分页条贴在卡片底部：和 MOD 区同一个卡，翻页不用滚到 100 张卡片末尾 -->
      <div v-if="configured && !error && totalPages > 1" class="pager">
      <button
        class="btn btn-sm"
        title="上一页（PageUp）"
        :disabled="page <= 1 || loading"
        @click="goPage(page - 1)"
      >
        <Icon name="chevronLeft" :size="14" />
        上一页
      </button>
      <span class="faint">{{ page }} / {{ totalPages }}</span>
      <button
        class="btn btn-sm"
        title="下一页（PageDown）"
        :disabled="page >= totalPages || loading"
        @click="goPage(page + 1)"
      >
        下一页
        <Icon name="chevronRight" :size="14" />
      </button>
      </div>
    </div>
  </div>
</template>

<style scoped>
.browse {
  display: flex;
  flex-direction: column;
  gap: 12px;
  /* 占满浏览页签：筛选条和分页固定，卡片区自己在 .results 里滚 */
  flex: 1;
  min-height: 0;
  overflow: hidden;
}

.filters {
  flex: 0 0 auto;
}

/* 列表卡片：卡片区 + 分页条同一个卡。卡片区吃剩余高度自己滚，分页条贴底不动。 */
.list-card {
  flex: 1;
  min-height: 0;
  display: flex;
  flex-direction: column;
  overflow: hidden;
}

/* 卡片区是唯一的滚动容器。整页不滚，翻页 / 换筛选时页头始终留在原位。 */
.results {
  flex: 1;
  min-height: 0;
  overflow-y: auto;
  overflow-x: hidden;
  overscroll-behavior: contain;
  /* both-edges：滚动条槽左右各留一份，否则只有右侧多出一条空白，卡片网格看着不居中 */
  scrollbar-gutter: stable both-edges;
  /*
   * 上下和左右按同一条视觉边走：左右是 3px padding + 10px 滚动条槽 = 13px，
   * 上下只写 2px 的话第一行卡片会明显贴顶，跟左侧留白对不齐。
   * 顺带给卡片阴影留余量，不被滚动容器裁掉。
   */
  padding: 13px 3px;
}

/* ---------- 筛选条 ---------- */

.filters {
  padding: 12px 14px;
}

.row {
  display: flex;
  gap: 10px;
  align-items: center;
  flex-wrap: wrap;
}

/* 后面的按钮 / 下拉保持自身宽度，剩下的空间全给搜索框 */
.row > :not(.search-box) {
  flex: 0 0 auto;
}

.search-box {
  position: relative;
  /* 吃掉一行里剩余的宽度；min-width 防止窄窗口下被挤到没法输入 */
  flex: 1 1 auto;
  min-width: 180px;
  display: flex;
  align-items: center;
  gap: 8px;
  height: 34px;
  padding: 0 10px;
  border: 1px solid var(--border);
  border-radius: var(--radius-sm);
  background: var(--input-bg);
  color: var(--text-3);
  transition: border-color 0.15s, box-shadow 0.15s;
}

.search-box:focus-within {
  border-color: var(--accent-line);
  box-shadow: 0 0 0 3px var(--accent-ring);
}

.search-input {
  flex: 1;
  min-width: 0;
  height: 100%;
  border: none;
  outline: none;
  background: none;
  color: var(--text);
  font-size: 13.5px;
}

.clear {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  width: 18px;
  height: 18px;
  border: none;
  border-radius: 50%;
  background: var(--fill);
  color: var(--text-2);
  cursor: pointer;
}

.clear:hover {
  background: var(--panel-3);
  color: var(--text);
}

.field {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  font-size: 12.5px;
  color: var(--text-2);
}

.select {
  height: 32px;
  padding: 0 8px;
  border-radius: var(--radius-sm);
  border: 1px solid var(--border);
  background: var(--panel-2);
  color: var(--text);
  font-size: 13px;
  outline: none;
}

.select:focus {
  border-color: var(--accent-line);
}

.refresh {
  margin-left: auto;
}

/* ---------- 标签筛选面板 ---------- */

.tag-chip {
  height: 26px;
  padding: 0 10px;
  border-radius: 999px;
  border: 1px solid var(--border);
  background: var(--panel);
  color: var(--text-2);
  font-size: 12px;
  cursor: pointer;
  transition: background 0.15s, border-color 0.15s, color 0.15s;
}

.tag-chip:hover {
  background: var(--panel-2);
  color: var(--text);
}

.tag-chip.reset {
  border-style: dashed;
  color: var(--text-3);
}

.match-all {
  display: inline-flex;
  align-items: center;
  gap: 5px;
  font-size: 12px;
  color: var(--text-2);
  cursor: pointer;
}

.match-all.disabled {
  opacity: 0.45;
  cursor: not-allowed;
}

.filter-label {
  font-size: 12px;
  color: var(--text-3);
  white-space: nowrap;
}

/* 50 个标签按大类分组，要求 / 排除共用一份 */
/* 展开 / 收起的外壳：只用来量高度，但要替里面那张卡占住原来的 flex 位置，
   否则父级纵向 flex 空间紧张时会把面板压扁（卡自己写的是 flex: 0 0 auto） */
.tag-disclosure {
  flex: 0 0 auto;
}

.tag-panel {
  flex: 0 0 auto;
  padding: 10px 12px;
  /* 6 列排一行时总高约 290px，340 只是极窄窗口折行时的兜底，正常不会出滚动条 */
  max-height: 340px;
  overflow-y: auto;
  display: flex;
  flex-direction: column;
  gap: 8px;
}

.panel-head {
  display: flex;
  align-items: center;
  gap: 10px;
  flex-wrap: wrap;
}

.panel-hint {
  font-size: 12px;
  color: var(--text-3);
}

.panel-actions {
  margin-left: auto;
  display: inline-flex;
  align-items: center;
  gap: 6px;
  flex-wrap: wrap;
}

/* 收起态：一行列出已选的要求 / 排除标签，点 chip 直接移除 */
.selected-tags {
  flex: 0 0 auto;
  padding: 10px 14px;
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: 8px 16px;
}

.selected-group {
  display: inline-flex;
  align-items: center;
  flex-wrap: wrap;
  gap: 6px;
}

.tag-chip.selected {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  background: var(--accent-soft);
  border-color: var(--accent-line);
  color: var(--accent-text);
  font-weight: 500;
}

.tag-chip.selected.exclude {
  background: var(--danger-soft);
  border-color: var(--danger-line);
  color: var(--danger-text);
}

.tag-chip.selected .x {
  font-size: 13px;
  line-height: 1;
  opacity: 0.65;
}

.tag-chip.expand {
  margin-left: auto;
}

.empty-hint {
  font-size: 12px;
  color: var(--text-3);
}

/* 每个大类一列，和 Steam 工坊的标签面板一样；窄窗口自动少几列 */
/*
 * 6 个分组尽量排成一横排，不要折成两行再把面板顶出纵向滚动条。
 * 每列真正占的宽度只有「两个按钮 + 标签名」（约 114px），原先写 200px 是在白送
 * 空隙：内容区只有 878px 时只排得下 4 列，剩下两组被挤到第二行，高度立刻超。
 * 126px 是「普通感染者 / 榴弹发射器 / Realism Versus」这类最长标签仍放得下的下限，
 * 6 列 + 5 道 12px 的缝 = 816px，窗口在 960 以上时都能排成一行。
 */
.tag-columns {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(126px, 1fr));
  gap: 6px 12px;
  align-items: start;
}

.tag-column {
  min-width: 0;
}

.column-title {
  font-size: 11.5px;
  font-weight: 600;
  letter-spacing: 0.08em;
  text-transform: uppercase;
  color: var(--text-2);
  margin-bottom: 3px;
}

.tag-row {
  display: flex;
  align-items: center;
  gap: 4px;
  /* 行高只留按钮高度：26px 一行时 10 行就要 260px，面板必然溢出 */
  min-height: 22px;
  padding: 0 2px;
  border-radius: 5px;
  color: var(--text-2);
  font-size: 12.5px;
}

.tag-row:hover {
  background: var(--panel-2);
}

.tag-row.required .tag-name {
  color: var(--text);
  font-weight: 600;
}

.tag-row.excluded .tag-name {
  color: var(--text-3);
  text-decoration: line-through;
}

.tag-op {
  flex: 0 0 auto;
  /* 按钮默认按基线排版，+ / − 会看着往下沉；flex 双向居中才真正对齐 */
  display: inline-flex;
  align-items: center;
  justify-content: center;
  width: 20px;
  height: 20px;
  padding: 0;
  border: 1px solid var(--border);
  border-radius: 4px;
  background: var(--panel-2);
  color: var(--text-2);
  font-size: 13px;
  line-height: 1;
  cursor: pointer;
}

.tag-op:hover {
  color: var(--text);
  border-color: var(--accent-line);
}

.tag-op.plus.on {
  background: var(--accent-soft);
  border-color: var(--accent-line);
  color: var(--accent-text);
  font-weight: 700;
}

.tag-op.minus.on {
  background: var(--danger-soft);
  border-color: var(--danger-line);
  color: var(--danger-text);
  font-weight: 700;
}

.tag-name {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

/* ---------- 状态块 ---------- */

.summary {
  font-size: 12.5px;
  padding: 0 2px;
}

.summary b {
  color: var(--text);
  font-weight: 600;
}

.state {
  display: flex;
  align-items: flex-start;
  gap: 12px;
  padding: 18px;
  color: var(--text-2);
  font-size: 13px;
}

.state p {
  margin: 0 0 10px;
  line-height: 1.6;
}

.state.error {
  border-color: var(--danger-line);
  background: var(--danger-soft);
  color: var(--danger-text);
}

/* 错误条：卡片区顶部的一条，不清空下面已经加载出来的 MOD 卡片 */
.error-bar {
  flex: 0 0 auto;
  display: flex;
  align-items: center;
  gap: 8px;
  padding: 9px 12px;
  border-bottom: 1px solid var(--danger-line);
  background: var(--danger-soft);
  color: var(--danger-text);
  font-size: 12.5px;
}

.error-bar span {
  flex: 1;
  line-height: 1.5;
}

.gate {
  border-style: dashed;
}

.gate-body h3 {
  margin: 0 0 6px;
  font-size: 14.5px;
  color: var(--text);
}

/* ---------- 卡片网格 ---------- */

.grid {
  display: grid;
  grid-template-columns: repeat(auto-fill, minmax(212px, 1fr));
  gap: 12px;
  transition: opacity 0.15s;
}

.grid.dim {
  opacity: 0.5;
  pointer-events: none;
}

.tile {
  position: relative;
  display: flex;
  flex-direction: column;
  overflow: hidden;
  /* 行高由 grid-auto-rows 钉死，卡片填满整行：正文长短不一也不会把这一行撑高 */
  height: 100%;
  /* 整张卡片可点（跳解析页看详情），所以整块都要给手型 */
  cursor: pointer;
  transition: border-color 0.15s, transform 0.15s, box-shadow 0.15s;
}

/* 滚动期间掐掉 hover 动效：鼠标划过一排卡片时不再连续重绘阴影 / 位移 */
.results.scrolling .tile:hover {
  border-color: var(--border);
  transform: none;
  box-shadow: none;
}

/*
 * 收藏星标：浮在封面右上角。
 *
 * 底色用半透明黑而不是面板色——封面深浅不一，浅色封面上白底按钮会糊掉。
 * 未收藏是空心描边星（`stroke`），收藏后填成琥珀色，一眼能看出状态。
 */
.fav-btn {
  position: absolute;
  top: 8px;
  right: 8px;
  z-index: 2;
  width: 26px;
  height: 26px;
  display: grid;
  place-items: center;
  border: none;
  border-radius: 8px;
  padding: 0;
  color: #fff;
  /* 不用 backdrop-filter：100 张卡各一个模糊层是滚动掉帧的主因 */
  background: rgba(0, 0, 0, 0.55);
  cursor: pointer;
  transition: background 0.15s, color 0.15s, transform 0.15s;
}

.fav-btn:hover {
  background: rgba(0, 0, 0, 0.62);
  transform: scale(1.06);
}

/* 已收藏：填满的琥珀色星，和工坊自己的「收藏」用同一个颜色语义 */
.fav-btn.on {
  color: #ffc453;
}

.fav-btn.on :deep(svg) {
  fill: #ffc453;
}

.tile:hover {
  border-color: var(--border-strong);
  transform: translateY(-1px);
  box-shadow: var(--shadow-sm, 0 4px 12px rgba(20, 24, 33, 0.06));
}

.cover-btn {
  position: relative;
  display: block;
  width: 100%;
  padding: 0;
  border: none;
  background: var(--panel-3);
  cursor: pointer;
}

/* 封面容器固定 16:9，不撑高卡片（虚拟滚动行高固定） */
.cover-frame {
  position: relative;
  width: 100%;
  aspect-ratio: 16 / 9;
  overflow: hidden;
  background: var(--panel-3);
}

.cover {
  position: relative;
  display: block;
  width: 100%;
  height: 100%;
  object-fit: cover;
}

/*
 * 方图：正图 contain 完整显示，两侧空白用同一张图放大模糊垫底，
 * 这样左右不再是大块纯色空白、又不会裁掉内容。容器高度不变。
 */
.cover-frame.square::before {
  content: "";
  position: absolute;
  inset: 0;
  background-image: var(--cover-url);
  background-size: cover;
  background-position: center;
  filter: blur(14px) brightness(0.68);
  transform: scale(1.1);
}

.cover-frame.square .cover {
  object-fit: contain;
}

.cover-fallback {
  aspect-ratio: 16 / 9;
  display: flex;
  align-items: center;
  justify-content: center;
  font-size: 30px;
  font-weight: 700;
  color: #fff;
  background: linear-gradient(
    140deg,
    hsl(var(--hue, 10) 68% 52%),
    hsl(calc(var(--hue, 10) + 26) 58% 36%)
  );
}

.badge {
  position: absolute;
  left: 8px;
  top: 8px;
  padding: 1px 7px;
  border-radius: 999px;
  font-size: 11px;
  background: rgba(0, 0, 0, 0.62);
  color: #fff;
  letter-spacing: 0.2px;
}

.badge.owned {
  left: auto;
  /* 和右上角的收藏星标排一行：星标 26px 宽 + 8px 边距，这里让开 40px */
  right: 40px;
  /* 星标中心在 8 + 13 = 21px，标签按自身高度（约 17px）对齐到同一中线 */
  top: 12px;
  background: var(--ok);
}

.tile-body {
  padding: 10px 11px 11px;
  display: flex;
  flex-direction: column;
  gap: 7px;
  flex: 1;
}

.title {
  margin: 0;
  font-size: 13.5px;
  line-height: 1.35;
  color: var(--text);
  cursor: pointer;
  display: -webkit-box;
  -webkit-line-clamp: 2;
  -webkit-box-orient: vertical;
  overflow: hidden;
  min-height: 36px;
}

.title:hover {
  color: var(--accent-text);
}

/* 单行不折行：这一截高度固定，卡片高度才稳定，虚拟滚动的行距才对得上 */
.meta {
  display: flex;
  align-items: center;
  gap: 5px;
  flex-wrap: nowrap;
  overflow: hidden;
  font-size: 11.5px;
  color: var(--text-3);
}

.meta span {
  display: inline-flex;
  align-items: center;
  gap: 3px;
}

/*
 * 标签固定只占一行（chip 自身 22px）：折成两行会让这张卡片比同排高一截。
 *
 * 但 `nowrap` 会连带让三个长标签被压扁：chip 默认 `flex-shrink:1`，宽度不够时
 * 它自己缩窄，里面的字就在 chip 内折行——「坦克」变成「坦 / 克」、「普通感染者」
 * 变成「普通感染 / 者」。所以让 chip 完全不参与压缩，排不下的整颗换到第二行，
 * 由 22px 的固定高度裁掉；裁掉的是完整一颗，不会再出现断字。
 */
.tags-row {
  display: flex;
  flex-wrap: wrap;
  gap: 4px;
  height: 22px;
  overflow: hidden;
}

.tags-row .chip {
  flex: 0 0 auto;
  white-space: nowrap;
}

.actions {
  margin-top: auto;
  display: flex;
  gap: 6px;
}

/* ---------- 分页 ---------- */

/* 分页条：列表卡片底部的一条，顶边一条分隔线和 MOD 区隔开。 */
.pager {
  flex: 0 0 auto;
  display: flex;
  align-items: center;
  justify-content: center;
  gap: 12px;
  padding: 10px 12px;
  border-top: 1px solid var(--border);
  background: var(--panel);
  font-size: 12.5px;
}

/* ---------- 骨架 ---------- */

/* 骨架行高和真实卡片一致，避免首屏加载完卡片区突然长高一截 */
.skeleton-grid {
  /* 骨架卡片和真实卡片结构一样，行高交给内容自己撑开；
     写死数值只会和真实行高对不上，加载完卡片区突然长高 */
  grid-auto-rows: auto;
}

.tile-body > .skeleton.title-sk {
  height: 14px;
}

.tile-body > .skeleton.meta-sk {
  height: 9px;
}

.tile-body > .skeleton.chip-sk {
  height: 15px;
}

.tile-body > .skeleton.btn-sk {
  height: 24px;
  margin-top: auto;
  border-radius: 6px;
}

.skeleton.line {
  height: 10px;
  border-radius: 4px;
}
</style>
