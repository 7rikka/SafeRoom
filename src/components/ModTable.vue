<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from "vue";
import type { CSSProperties } from "vue";
import { api } from "@/api";
import { useLibrary } from "@/composables/useLibrary";
import { IMPORT_TAG, isQcInvalid, labeledTags, type LabeledTag } from "@/tags";
import type { ModEntry, ModGroup } from "@/types";
import { archiveLabel, archiveWarning, basename, formatBytes, formatDate, hueOf, isLocalMod } from "@/utils";
import Icon from "./Icon.vue";
import GroupRow from "./GroupRow.vue";
import ToggleSwitch from "./ToggleSwitch.vue";

/**
 * 分栏表格：名称 / 体积 / 标签 / 状态 / 优先级。
 *
 * 行点击由父组件统一打开右侧抽屉；行内只处理「重命名」「启停」「上下移动」，
 * 这些按钮都 @click.stop，避免误触抽屉。
 */
const props = defineProps<{
  mods: ModEntry[];
  /** 优先级编辑模式：显示上下移动按钮 */
  priorityMode: boolean;
  /** 允许拖拽排序（只在没筛选、且处于优先级编辑模式时为 true） */
  dragEnabled: boolean;
  tagLang: "zh" | "en";
  /** 标签来源：工坊标签 / 内容分析（决定标签列显示哪一套） */
  tagSource?: "workshop" | "content";
  /** 已选中的 fileName（多选来自 Ctrl/Shift 与复选框），状态由父组件持有 */
  selected?: string[];
  /** 库里的合集（和 MOD 同级，排在 MOD 之前） */
  groups?: ModGroup[];
  /** 合集 id → 成员条目 */
  groupMembers?: Record<string, ModEntry[]>;
  /** 合集 id → 总字节数 */
  groupSizes?: Record<string, number>;
  /** 当前展开着的合集 id */
  groupExpanded?: string[];
  /** 文件名 → sha1 */
  groupSha1?: Record<string, string>;
  /** 正在补算 sha1 */
  groupComputing?: boolean;
  /**
   * 优先级编辑模式下的「块序列」：`g:<合集 id>` 是一整个合集，其余是 fileName。
   *
   * 只在按加载顺序排的时候传：加载顺序是一串块，合集必须站在它**真实的位置**上——
   * 普通模式合集被提到所有 MOD 前面（那样一眼就能找到），但那不是它的加载位置。
   */
  orderKeys?: string[];
  /**
   * 当前排序就是「按加载优先级」（只读也算）。
   *
   * 和 `priorityMode` 分开：选了按优先级只看顺序时，行序也得按块序列交错（合集不能
   * 又跑到顶上），但上下箭头、拖拽这些编辑用的东西仍然只有 `priorityMode` 才有。
   */
  sortedByPriority?: boolean;
}>();

const emit = defineEmits<{
  (e: "open", mod: ModEntry): void;
  (e: "toggle", mod: ModEntry): void;
  (e: "rename", mod: ModEntry, title: string | null): void;
  /**
   * 上下移动一块（单个 MOD 或整个合集）。
   *
   * 传的是**块 key**而不是 fileName：合集必须整块移动，拆开挪一个成员会把这几个
   * VPK 在加载顺序里拆散，那正是合集要防的事。
   */
  (e: "move", key: string, delta: number): void;
  /** 拖拽后新的块序列（key 同 `orderKeys`） */
  (e: "reorder", keys: string[]): void;
  /**
   * 不在编辑态却把一行拖到了另一行上。
   *
   * 拖动换位只在按加载顺序排的时候有意义（别的排序下行的先后不代表加载先后），
   * 但用户不会先点按钮再拖——所以由父组件借这个信号把编辑态打开并提示再拖一次。
   */
  (e: "drag-intent"): void;
  (e: "delete", mod: ModEntry): void;
  (e: "update:selected", files: string[]): void;
  /** 右键：父组件据此弹菜单（多选时作用于整批） */
  (e: "menu", mod: ModEntry, event: MouseEvent): void;
  (e: "group-toggle", id: string): void;
  (e: "group-menu", group: ModGroup, event: MouseEvent): void;
  (e: "group-rename", group: ModGroup): void;
  (e: "group-disband", group: ModGroup): void;
  (e: "group-remove-member", group: ModGroup, mod: ModEntry): void;
  /** 合集内上下移动成员（合集内加载顺序） */
  (e: "group-move-member", group: ModGroup, mod: ModEntry, delta: number): void;
  /** 整个合集启用 / 禁用 */
  (e: "group-toggle-all", group: ModGroup, enabled: boolean): void;
  /** 有 MOD 被拖到某个合集上：外部把它加进这个合集 */
  (e: "group-drop", group: ModGroup, event: DragEvent): void;
  (e: "copy", text: string): void;
}>();

const { activeId, isBusy, displayTitle, originalTitle, coverFit } = useLibrary();

/** 行封面要「完整显示」吗：裁切在写缩略图时就做掉了，这里得让后端出那份不裁的 */
const wantFull = computed(() => coverFit.value.row === "contain");

/* ---------- 封面：滚到眼前才读，读的时候给几路并发 ---------- */

/**
 * 一张封面 = 打开一次 VPK、抽出 addonimage.jpg、base64 编码，实测 300–1100ms。
 * 库里五千个 MOD，开机就全排上队等于连读一个多小时，日志被「读取 MOD 封面」
 * 刷满、内存里还堆着几百 MB 的 base64。所以只在行进入视口（含 400px 预读）
 * 时才请求，滚动过去的会在视口里补上。
 */
const covers = ref<Record<string, string | null>>({});
/**
 * 这行此刻在不在视口附近。
 *
 * 缩略图 URL 留着（字符串很小），但离开视口的行把 `<img>` 摘掉：否则几百行
 * 的封面会被 Chromium 全部解码成位图留在内存里，滚过一遍就是一整屏内存。
 * 滚回来时重新挂上同一个 URL，命中内存/磁盘缓存，几乎无感。
 */
const live = ref<Record<string, boolean>>({});
const queue: string[] = [];
let pumping = false;
/** 同时解几张：串行太慢，开太多又把磁盘和 IPC 压住。
    首次解包是瓶颈，之后都命中磁盘缓存（几十 ms），所以这里给到 6 路足够用。 */
const COVER_CONCURRENCY = 6;

/** 按文件名取条目：一库上千个 MOD 时，每张封面都 `props.mods.find()` 是 O(n²) */
const modsByName = computed(() => {
  const map = new Map<string, ModEntry>();
  for (const mod of props.mods) map.set(mod.fileName, mod);
  return map;
});

/** 取图失败的重试次数：扫描刚结束时 IPC 正忙，失败一次不代表这张图不存在 */
const coverTries = new Map<string, number>();
const MAX_COVER_TRIES = 2;

async function loadCover(name: string) {
  const mod = modsByName.value.get(name);
  if (!mod || !mod.hasImage || !mod.valid) {
    // 确认没封面（或这条已经不在列表里）：记下「无图」，别再反复问
    covers.value[name] = null;
    return;
  }
  try {
    // 列表用小缩略图（480×270 的磁盘缓存 + asset URL），不是原图 data URI
    const image = await api.thumb(activeId.value ?? "", name, wantFull.value);
    // 逐键赋值而不是整份替换：换整份对象会让所有已渲染的行都重算一遍
    covers.value[name] = image;
    coverTries.delete(name);
  } catch {
    // 失败不能写进 covers：写一次 null 就再也救不回来（观察器已经 unobserve，
    // 重扫也不会重新入队），那张封面会永远停在首字母占位上。这里只清掉占位，
    // 隔一会儿重试。
    delete covers.value[name];
    const tries = (coverTries.get(name) ?? 0) + 1;
    coverTries.set(name, tries);
    if (tries <= MAX_COVER_TRIES) {
      window.setTimeout(() => enqueue(name), 1200);
    }
  }
}

async function pump() {
  if (pumping) return;
  pumping = true;
  const worker = async () => {
    while (queue.length) {
      const name = queue.shift();
      if (!name || name in covers.value) continue;
      await loadCover(name);
    }
  };
  await Promise.all(Array.from({ length: COVER_CONCURRENCY }, worker));
  pumping = false;
}

function enqueue(name: string) {
  if (name in covers.value || queue.includes(name)) return;
  queue.push(name);
  void pump();
}

/**
 * 列表刷新后回头清一遍「无图」的负缓存。
 *
 * 下载完成的那一刻，vpk 是先 rename 落位的，封面还要联网抓、还要写 meta.json，
 * 前端那次补扫（done 后 500 ms）有可能扫在封面落盘之前 —— 那一扫 `hasImage` 是
 * false，这张 MOD 就被记成「没图」；观察器早就把它 unobserve 了，之后重扫、
 * 搜索过滤都不会再问后端，列表里就一直挂着首字母占位。
 *
 * 所以每次 `mods` 换新都核一次：后端说有图、本地却记着「无图」的，重新排队。
 */
watch(
  () => props.mods,
  (list) => {
    for (const mod of list) {
      if (mod.hasImage && mod.valid && covers.value[mod.fileName] === null) {
        delete covers.value[mod.fileName];
        enqueue(mod.fileName);
      }
    }
  },
);

/**
 * 切换「自动 / 裁切填满 / 完整显示」后整批重取。
 *
 * 两种口径落在两个缓存文件上（`-full` 后缀），URL 本身就变了，所以已取到的
 * 封面一律作废；只重排视口内还在看的那几行，滚出去的行等回来再取。
 */
watch(wantFull, () => {
  covers.value = {};
  coverTries.clear();
  queue.length = 0;
  for (const [name, on] of Object.entries(live.value)) {
    if (on) enqueue(name);
  }
});

/** 视口观察器：进出视口由浏览器算，比在 scroll 里手动换算行号稳 */
let observer: IntersectionObserver | null = null;
const watched = new Map<string, Element>();

/** 挂在行元素上的 ref：渲染时登记，卸载时撤掉 */
function coverRef(name: string) {
  return (el: unknown) => {
    const node = el as HTMLElement | null;
    if (node) {
      node.dataset.cover = name;
      watched.set(name, node);
      observer?.observe(node);
    } else {
      const old = watched.get(name);
      if (old) observer?.unobserve(old);
      watched.delete(name);
    }
  };
}

/* ---------- 行内重命名 ---------- */

const editingName = ref<string | null>(null);
const draft = ref("");

function startRename(mod: ModEntry) {
  editingName.value = mod.fileName;
  draft.value = displayTitle(mod);
  // ref 在 v-for 里会变成数组，直接按类名找当前那个输入框更稳
  requestAnimationFrame(() => {
    const input = document.querySelector<HTMLInputElement>(".rename-input");
    input?.focus();
    input?.select();
  });
}

function cancelRename() {
  editingName.value = null;
  draft.value = "";
}

function commitRename(mod: ModEntry) {
  if (editingName.value !== mod.fileName) return;
  const next = draft.value.trim();
  // 与原名一致 ⇒ 当作恢复默认，避免 meta 里存一份完全相同的自定义名
  emit("rename", mod, !next || next === mod.title ? null : next);
  cancelRename();
}

/* ---------- 展示辅助 ---------- */

function coverStyle(mod: ModEntry): CSSProperties {
  return { "--hue": String(hueOf(displayTitle(mod) || mod.fileName)) } as CSSProperties;
}

function initialOf(mod: ModEntry): string {
  return (displayTitle(mod).trim()[0] || "?").toUpperCase();
}

function tagsOf(mod: ModEntry): LabeledTag[] {
  // 两套标签都一直带着，这里只挑设置里选的那套显示
  const source = props.tagSource === "content" ? (mod.contentTags ?? []) : (mod.tags ?? []);
  return labeledTags(
    source.filter((raw) => raw !== IMPORT_TAG),
    props.tagLang,
  );
}

/**
 * 来源标签「本地导入」：和 WORKSHOP 同级，挂在名字后面而不是塞进内容标签列。
 *
 * 后端早已不往 tags 里写 IMPORT_TAG，改成靠 is_workshop / workshop_id 区分来源，
 * 这里也跟着用 isLocalMod 判断，老数据里残留的标签由 tagsOf 过滤掉。
 */

/**
 * 副标题里的作者。
 *
 * 有昵称就用昵称；没有昵称时后端给的是作者 SteamID64（17 位数字，能定位到人），
 * 照样显示，不再留空。本地文件没有「作者」这个概念，退回文件名也还算有意义。
 * 但工坊物品不显示 `2927231410.vpk`——那是工坊物品 id / 文件名，
 * 显示在这儿会让人以为作者叫这个（作者名由后端缓存补，见 authors 模块）。
 */
function authorOf(mod: ModEntry): string | null {
  const author = (mod.author ?? "").trim();
  if (author) return author;
  return mod.isWorkshop ? null : basename(mod.fileName);
}

function rankOf(mod: ModEntry): number | null {
  return mod.priorityRank ?? null;
}

const tableEl = ref<HTMLElement | null>(null);

/**
 * 这张表当前需不需要滚动条。
 *
 * 滚动条槽是用 CSS `scrollbar-gutter: stable` 预留的，但它是**无条件**预留：
 * 库里只有一行（比如一整个合集）时根本没有滚动条，右边却还是空出十几像素，
 * 看起来就像表格右边缺了一块。所以只在真的溢出时才加那个类：
 * 溢出 = 马上就有滚动条，提前预留正好避免列宽跳动；没溢出就该占满整宽。
 */
const scrolls = ref(false);

function measureScroll() {
  const el = tableEl.value;
  if (!el) return;
  scrolls.value = el.scrollHeight > el.clientHeight + 1;
}

let tableResize: ResizeObserver | null = null;

/* ---------- 封面观察器（挂在滚动容器上） ---------- */

onMounted(() => {
  observer = new IntersectionObserver(
    (entries) => {
      for (const entry of entries) {
        const name = (entry.target as HTMLElement).dataset.cover;
        if (!name) continue;
        // 一直在观察：进视口取图 + 挂上 `<img>`，离开就摘掉，回来再挂
        live.value[name] = entry.isIntersecting;
        if (entry.isIntersecting) enqueue(name);
      }
    },
    // 下沿预读 400px：滚动时不至于滚到了才开始读、先看半屏占位符
    { root: tableEl.value, rootMargin: "400px 0px" },
  );
  // 首帧渲染时 observer 还不存在，元素都先存进了 watched，这里补登记
  for (const el of watched.values()) observer?.observe(el);

  tableEl.value?.addEventListener("scroll", onTableScroll, { passive: true });
  rowResize = new ResizeObserver(scheduleMeasure);
  tableResize = new ResizeObserver(() => {
    measureScroll();
    syncWindow();
  });
  if (tableEl.value) tableResize.observe(tableEl.value);
  measureScroll();
  measureRows();
  observeRows();
  syncWindow();
});

onBeforeUnmount(() => {
  tableEl.value?.removeEventListener("scroll", onTableScroll);
  if (windowRaf) {
    cancelAnimationFrame(windowRaf);
    windowRaf = 0;
  }
  if (measureRaf) {
    cancelAnimationFrame(measureRaf);
    measureRaf = 0;
  }
  rowResize?.disconnect();
  rowResize = null;
  observedRows.clear();
  tableResize?.disconnect();
  tableResize = null;
  observer?.disconnect();
  observer = null;
  watched.clear();
  queue.length = 0;
});


/* ---------- 上下移动的交换动画（手写 FLIP） ---------- */

/**
 * 刚点过上下箭头的行。
 *
 * 光有滑动还不够：一次移动只有一行高度（48px），在几十行的列表里眼睛未必跟得住
 * 是哪一行动了。所以让那一行底色亮一下，跟着它一起滑到新位置。
 */
const justMoved = ref<string | null>(null);
let flashTimer: number | undefined;

/** 只有用户主动换位（箭头 / 拖拽）才做位移动画，换排序方式时不跟着乱滑 */
let flipPending = false;
let flipTimer: number | undefined;
/** 换位前每行的纵向位置，key = fileName */
const rowTops = new Map<string, number>();

function readRows(): HTMLElement[] {
  return [...(tableEl.value?.querySelectorAll<HTMLElement>(".row") ?? [])];
}

/**
 * 在点击/落下的那一刻就把位置记下来。
 *
 * 这里不能交给 watcher：换顺序走的是 IPC（`reorder` 返回后才改 props），
 * 而 pre 钩子有时候会排在 DOM 更新之后，录到的「旧位置」其实是新位置，
 * 差值全是 0——表现就是时有时无的动画（实测过）。
 */
function armFlip() {
  rowTops.clear();
  for (const el of readRows()) {
    const name = el.dataset.file;
    if (name) rowTops.set(name, el.getBoundingClientRect().top);
  }
  flipPending = true;
  window.clearTimeout(flipTimer);
  // reorder 失败、或顺序其实没变时，别让这份快照一直挂着
  flipTimer = window.setTimeout(() => {
    flipPending = false;
    rowTops.clear();
  }, 700);
}

function move(key: string, delta: number) {
  justMoved.value = key;
  window.clearTimeout(flashTimer);
  flashTimer = window.setTimeout(() => {
    justMoved.value = null;
  }, 620);
  armFlip();
  emit("move", key, delta);
}

onBeforeUnmount(() => {
  window.clearTimeout(flashTimer);
  window.clearTimeout(flipTimer);
});


const showRank = computed(() => props.priorityMode);

/**
 * 合集占住的加载位次区间（0 起、闭区间）。
 *
 * 合集成员在顺序表里是连续的，所以首尾两个成员的 rank 就是这个合集覆盖的范围——
 * 合集在 `order.json` 里没有自己的一条，它占的就是成员占的那几个位置。
 * 界面上要显示 `#2–5` 而不是只写 `#2`：只给起点的话，排在后面的 MOD 编号
 * 会和它撞车（合集占 2、3、4、5，下一个 MOD 其实是 #6，却标成 #3）。
 */
function groupLoadSpan(group: ModGroup): { start: number; end: number } | null {
  let start: number | null = null;
  let end: number | null = null;
  for (const mod of props.groupMembers?.[group.id] ?? []) {
    const rank = mod.priorityRank;
    if (rank === null || rank === undefined) continue;
    if (start === null || rank < start) start = rank;
    if (end === null || rank > end) end = rank;
  }
  return start === null || end === null ? null : { start, end };
}

/** 合集那一格要写的文字：`#2–5`（只有一个成员时退化成 `#2`） */

/** 合集里有没有文件正在写（整个合集启停会一个一个写盘） */
function groupBusy(group: ModGroup): boolean {
  return (props.groupMembers?.[group.id] ?? []).some((mod) => isBusy(mod.fileName));
}

/** 块 key → 行号（拖拽排序按下标说话，合集占一行） */
function slotOf(key: string): number {
  return rows.value.findIndex((row) => row.key === key);
}

type TableRow =
  | { key: string; kind: "group"; group: ModGroup }
  | { key: string; kind: "mod"; mod: ModEntry }
  | { key: string; kind: "pad"; height: number };

/* ---------- 行窗口化 ---------- */

/**
 * 库里有五千多个 MOD 时，整张表五千多行全部建成 DOM 会非常卡：每行都带事件、
 * 封面观察器和一堆节点，任何一次刷新都要把整张表走一遍。这里只渲染视口上下
 * 各十几行，跳过的行用等高占位撑住滚动条，滚动时按 rAF 节流更新窗口。
 *
 * 优先级模式下合集与 MOD 交错、合集展开后还带成员明细，行高和顺序都不固定，
 * 所以按「key → 实测行高」建前缀和来定位视口，所有模式共用同一套窗口。
 */
const OVERSCAN_ROWS = 12;
const ROW_H_FALLBACK = 49;
const headH = ref(32);
const scrollTop = ref(0);
const viewportH = ref(0);
/** key → 实测行高（合集行含其展开明细的高度） */
const rowHeights = new Map<string, number>();
/** rowHeights 是非响应式 Map，用它通知计算属性重算前缀和 */
const heightVersion = ref(0);

/** 没量过的行先给估算值，渲染后立刻由 ResizeObserver / measureRows 校正 */
function estimateHeight(row: TableRow): number {
  if (row.kind === "group") {
    const n = (props.groupMembers?.[row.group.id] ?? []).length;
    return (props.groupExpanded ?? []).includes(row.group.id)
      ? ROW_H_FALLBACK + n * 44 + 36
      : ROW_H_FALLBACK;
  }
  return ROW_H_FALLBACK;
}

/** 每一行的顶部 y 坐标（相对表头下方），长度 = rows.length + 1，末尾即总高度 */
const rowOffsets = computed<number[]>(() => {
  void heightVersion.value;
  const out = new Array<number>(rows.value.length + 1);
  out[0] = 0;
  for (let i = 0; i < rows.value.length; i++) {
    const row = rows.value[i];
    out[i + 1] = out[i] + (rowHeights.get(row.key) ?? estimateHeight(row));
  }
  return out;
});

const virtualOn = computed(() => rows.value.length > 80);

/** 前缀和里找第一个 >= y 的行下标 */
function lowerBound(offsets: number[], y: number): number {
  let lo = 0;
  let hi = offsets.length - 1;
  while (lo < hi) {
    const mid = (lo + hi) >>> 1;
    if (offsets[mid] < y) lo = mid + 1;
    else hi = mid;
  }
  return lo;
}

/** 当前要渲染的行区间 [start, end) */
const windowRange = computed(() => {
  const total = rows.value.length;
  if (!virtualOn.value) return { start: 0, end: total };
  const offsets = rowOffsets.value;
  const top = scrollTop.value - headH.value;
  const bottom = top + Math.max(viewportH.value, 600);
  const start = Math.max(0, Math.min(total, lowerBound(offsets, top) - OVERSCAN_ROWS));
  const end = Math.max(start, Math.min(total, lowerBound(offsets, bottom) + OVERSCAN_ROWS));
  return { start, end };
});

/** 真正挂到 DOM 上的行：窗口内的一段，上下用等高占位撑住滚动条 */
const displayRows = computed<TableRow[]>(() => {
  const all = rows.value;
  if (!virtualOn.value) return all;
  const { start, end } = windowRange.value;
  const offsets = rowOffsets.value;
  const out: TableRow[] = [];
  if (offsets[start] > 0) out.push({ key: "__pad_top", kind: "pad", height: offsets[start] });
  out.push(...all.slice(start, end));
  const bottom = offsets[all.length] - offsets[end];
  if (bottom > 0) out.push({ key: "__pad_bottom", kind: "pad", height: bottom });
  return out;
});

/** 当前 DOM 中观察中的元素 → 它所属的虚拟行 key */
const observedRows = new Map<Element, string>();
let rowResize: ResizeObserver | null = null;
let measureRaf = 0;
let windowRaf = 0;

/** 测一遍当前挂着的行，把实测高度写回缓存 */
function measureRows() {
  const el = tableEl.value;
  if (!el) return;
  const measured = new Map<string, number>();
  for (const node of el.querySelectorAll<HTMLElement>(":scope > .row[data-file]")) {
    const key = node.dataset.file;
    if (!key) continue;
    let h = node.offsetHeight;
    // GroupRow 的展开明细是紧跟在合集行后面的兄弟 .row.group-expand，并到同一虚拟行里
    const expand = node.nextElementSibling as HTMLElement | null;
    if (expand && expand.classList.contains("group-expand")) h += expand.offsetHeight;
    measured.set(key, (measured.get(key) ?? 0) + h);
  }
  let changed = false;
  for (const [key, h] of measured) {
    if (h >= 20 && Math.abs((rowHeights.get(key) ?? 0) - h) > 1) {
      rowHeights.set(key, h);
      changed = true;
    }
  }
  if (changed) heightVersion.value++;
}

/** 新出现的行交给 ResizeObserver，离开窗口的行撤掉 */
function observeRows() {
  const el = tableEl.value;
  if (!el || !rowResize) return;
  const now = new Set<Element>();
  for (const node of el.querySelectorAll<HTMLElement>(":scope > .row[data-file]")) {
    const key = node.dataset.file;
    if (!key) continue;
    now.add(node);
    if (!observedRows.has(node)) {
      observedRows.set(node, key);
      rowResize.observe(node);
    }
    const expand = node.nextElementSibling;
    if (expand && expand.classList.contains("group-expand")) {
      now.add(expand);
      if (!observedRows.has(expand)) {
        observedRows.set(expand, key);
        rowResize.observe(expand);
      }
    }
  }
  for (const [node] of observedRows) {
    if (!now.has(node)) {
      rowResize.unobserve(node);
      observedRows.delete(node);
    }
  }
}

/** 读一次滚动位置 / 视口高度，同步窗口参数 */
function syncWindow() {
  const el = tableEl.value;
  if (!el) return;
  scrollTop.value = el.scrollTop;
  viewportH.value = el.clientHeight;
  const head = el.querySelector<HTMLElement>(":scope > .head-row");
  if (head) headH.value = head.offsetHeight;
  measureScroll();
  observeRows();
}

/** ResizeObserver 回调按帧合并，避免展开动画期间一帧内反复改 DOM */
function scheduleMeasure() {
  if (measureRaf) return;
  measureRaf = requestAnimationFrame(() => {
    measureRaf = 0;
    measureRows();
    observeRows();
    syncWindow();
  });
}

function onTableScroll() {
  if (windowRaf) return;
  windowRaf = requestAnimationFrame(() => {
    windowRaf = 0;
    syncWindow();
  });
}

/**
 * 实际渲染的行序列。
 *
 * 普通模式：合集排在 MOD 前面（合集是个容器，先列出来好找）。
 * 优先级模式：按块序列交错。一块要么是整个合集、要么是单个 MOD，**顺序就是加载顺序**，
 * 合集不会再被提到最上面——那样看不出它到底排在第几位。
 */
const rows = computed<TableRow[]>(() => {
  const keys = props.orderKeys ?? [];
  // 按加载顺序排的时候（编辑或只是看）都要按块序列交错，合集不能飘到顶上
  if ((props.priorityMode || props.sortedByPriority) && keys.length) {
    const groupById = new Map((props.groups ?? []).map((g) => [g.id, g]));
    const modByFile = new Map(props.mods.map((m) => [m.fileName, m]));
    const out: TableRow[] = [];
    for (const key of keys) {
      if (key.startsWith("g:")) {
        const group = groupById.get(key.slice(2));
        if (group) out.push({ key, kind: "group", group });
        continue;
      }
      const mod = modByFile.get(key);
      if (mod) out.push({ key, kind: "mod", mod });
    }
    return out;
  }
  return [
    ...(props.groups ?? []).map<TableRow>((group) => ({
      key: `g:${group.id}`,
      kind: "group",
      group,
    })),
    ...props.mods.map<TableRow>((mod) => ({ key: mod.fileName, kind: "mod", mod })),
  ];
});

/**
 * 行序列的指纹。
 *
 * 以前盯的是 `props.mods` 的顺序，但合集和它的成员不在一个数组里：挪动一整个合集时
 * 合集自己的位置变了、`mods` 里的顺序未必跟着变，于是只有 MOD 那一行滑走、合集原地
 * 不动。这里直接盯渲染出来的块序列，两种行一视同仁。
 */
const rowKeys = computed(() => rows.value.map((row) => row.key).join("|"));

/** 行数 / 顺序变了：清掉已不在表里的行高缓存，重算要不要滚动条，窗口也跟着校一遍 */
watch(rowKeys, () => {
  const liveKeys = new Set(rows.value.map((row) => row.key));
  for (const key of rowHeights.keys()) {
    if (!liveKeys.has(key)) rowHeights.delete(key);
  }
  void nextTick(() => {
    measureScroll();
    scheduleMeasure();
  });
});

/** 窗口滚动后：新挂上的行立刻登记测高，保证占位高度紧贴实际内容 */
watch(displayRows, () => scheduleMeasure(), { flush: "post" });

/** 合集展开 / 收起会多出或少掉一块成员明细，补登记观察对象并重算高度 */
watch(() => props.groupExpanded, () => void nextTick(scheduleMeasure));

/** 渲染后：先瞬移到它原来的位置，再放掉偏移，让 CSS 过渡把它滑到新位置 */
watch(
  rowKeys,
  () => {
    if (!flipPending || !rowTops.size) return;
    flipPending = false;
    window.clearTimeout(flipTimer);

    const shifted: HTMLElement[] = [];
    for (const el of readRows()) {
      const name = el.dataset.file;
      const before = name ? rowTops.get(name) : undefined;
      if (before === undefined) continue;
      const dy = Math.round(before - el.getBoundingClientRect().top);
      if (!dy) continue;
      el.style.transition = "none";
      el.style.transform = `translateY(${dy}px)`;
      shifted.push(el);
    }
    rowTops.clear();
    if (!shifted.length) return;

    // 先让浏览器吃下「停在旧位置」这一帧，否则两次改样式会被合并掉，看不到过渡
    void tableEl.value?.offsetHeight;
    for (const el of shifted) {
      el.style.transition = "";
      el.style.transform = "";
    }
  },
  { flush: "post" },
);

/** 块在加载顺序里的序号；普通模式下不给（合集行那格显示「合集」而不是假排名） */
function rankOfKey(key: string): number | null {
  if (!props.priorityMode) return null;
  const index = (props.orderKeys ?? []).indexOf(key);
  return index < 0 ? null : index;
}

/* ---------- 拖拽排序（优先级编辑模式下按住行上下拖） ---------- */

const dragIndex = ref<number | null>(null);
const dropIndex = ref<number | null>(null);
/** 这一次拖动是否已经喊过「想调顺序」了（dragover 每帧都触发，只能喊一次） */
let intentFired = false;

/* ---------- 多选（Ctrl 点选 / Shift 连选 / 复选框） ---------- */

const selectedSet = computed(() => new Set(props.selected ?? []));
/** Shift 连选的锚点 */
const anchorIndex = ref<number | null>(null);

function isPicked(mod: ModEntry): boolean {
  return selectedSet.value.has(mod.fileName);
}

/** 合集内已勾选的文件数：合集的勾选框据此显示全选 / 半选 */
function pickedCountOf(group: ModGroup): number {
  return (props.groupMembers?.[group.id] ?? []).filter((m) => selectedSet.value.has(m.fileName))
    .length;
}

/** 勾 / 取消勾一整个合集：改的还是文件级的 selected，批量操作（删除、校验、检查更新）全都认 */
function pickGroup(group: ModGroup, on: boolean) {
  const next = new Set(selectedSet.value);
  for (const mod of props.groupMembers?.[group.id] ?? []) {
    if (on) next.add(mod.fileName);
    else next.delete(mod.fileName);
  }
  emit("update:selected", [...next]);
}

/**
 * Ctrl / Cmd 点合集行：整组加入或移出选择。
 *
 * 方向按「是不是已经全选上」定：全选就取消，否则补齐——和合集那个勾选框
 * （`pick-all`）同一个口径，两处点出来的结果不会互相打脸。空合集没有文件可选，
 * 直接不响应，免得点一下把锚点弄乱。
 */
function toggleGroupPick(group: ModGroup) {
  const members = props.groupMembers?.[group.id] ?? [];
  if (!members.length) return;
  const all = members.every((mod) => selectedSet.value.has(mod.fileName));
  pickGroup(group, !all);
}

function setSelection(files: string[], anchor?: number) {
  emit("update:selected", files);
  if (anchor !== undefined) anchorIndex.value = anchor;
}

/**
 * 这一行在 `mods` 里的下标。
 *
 * 表格渲染的是「块序列」（合集占一行、成员不单独出行），行序号和 `mods` 下标不是一回事；
 * Shift 连选和锚点都按 `mods` 算，否则跨过合集行就选歪。
 */
function indexOf(mod: ModEntry): number {
  return props.mods.findIndex((m) => m.fileName === mod.fileName);
}

function toggleOne(mod: ModEntry) {
  const next = new Set(props.selected ?? []);
  if (next.has(mod.fileName)) next.delete(mod.fileName);
  else next.add(mod.fileName);
  setSelection([...next], indexOf(mod));
}

function selectRange(to: number) {
  const from = anchorIndex.value ?? to;
  const [start, end] = from <= to ? [from, to] : [to, from];
  setSelection(
    props.mods.slice(start, end + 1).map((m) => m.fileName),
    anchorIndex.value ?? to,
  );
}

/**
 * 表头的「全选」能勾到的全部文件。
 *
 * 归进合集里的 MOD 不在 `mods` 里（渲染成组行，成员收在展开明细里），只按 `mods` 算的话
 * 列表里全是合集时它是空的：全选框永远是半选态、点一下什么也选不上。这里把各合集成员一并算进来。
 */
const pickableFiles = computed(() => {
  const files = new Set(props.mods.map((m) => m.fileName));
  for (const group of props.groups ?? []) {
    for (const member of props.groupMembers?.[group.id] ?? []) files.add(member.fileName);
  }
  return [...files];
});

const allPicked = computed(
  () => pickableFiles.value.length > 0 && pickableFiles.value.every((f) => selectedSet.value.has(f)),
);

function toggleAll() {
  setSelection(allPicked.value ? [] : pickableFiles.value);
  anchorIndex.value = null;
}
/**
 * 把勾选框的勾中状态按 `selected` 硬写一遍。
 *
 * 勾选框的 `checked` 是 **DOM 自己的属性**：用户点一下，属性就变 true，Vue 只是收到
 * 一个事件，手里并没有存那个值。等外部把 `selected` 清空（重新扫描、换库、删完、
 * 拖进合集）之后重渲染，Vue 拿「上一份 vnode 的 false」跟「这一份的 false」比，
 * 判定没变化、不去写 DOM —— 于是框还留在勾中，工具栏却说「未选中」，两处各说一套。
 * 所以只要选中列表变了，就按真实状态补一遍。
 */
async function syncPickBoxes() {
  await nextTick();
  const root = tableEl.value;
  if (!root) return;
  const list = props.selected ?? [];
  const head = root.querySelector<HTMLInputElement>(".head-row .pick-box");
  if (head) {
    head.checked = allPicked.value;
    head.indeterminate = !allPicked.value && list.length > 0;
  }
  for (const box of root.querySelectorAll<HTMLInputElement>(".row .pick-box")) {
    const file = box.dataset.file;
    if (file) box.checked = list.includes(file);
  }
}

watch(() => props.selected, () => void syncPickBoxes());

function onRowClick(mod: ModEntry, event: MouseEvent | KeyboardEvent) {
  if (event.ctrlKey || event.metaKey) {
    toggleOne(mod);
    return;
  }
  if (event.shiftKey) {
    selectRange(indexOf(mod));
    return;
  }
  // 编辑优先级时点行只是在选位置，不该弹详情挡在前面
  if (props.priorityMode) return;
  // 只把连选锚点挪到这一行，不动勾选：抽屉是「看一眼」，看完还要接着批量操作
  anchorIndex.value = indexOf(mod);
  emit("open", mod);
}

function onRowMenu(mod: ModEntry, event: MouseEvent) {
  event.preventDefault();
  // 右键没选中的行 = 把选择重置成这一行（资源管理器也是这个行为）
  if (!isPicked(mod)) setSelection([mod.fileName], indexOf(mod));
  emit("menu", mod, event);
}

/*
 * 拖拽排序按「行」算（合集占一行、成员不单独出行），所以下标是 `rows` 的下标，
 * 和以前用 `mods` 下标不是一回事：交错之后两者就对不上了。
 */
function onDragStart(slot: number, mod: ModEntry | null, event: DragEvent) {
  intentFired = false;
  if (event.dataTransfer) {
    event.dataTransfer.effectAllowed = "move";
    if (mod) {
      // 拖到合集用的是这一份：选了多个就整批搬，没选就搬手上这个
      const batch =
        isPicked(mod) && (props.selected?.length ?? 0) > 0 ? props.selected! : [mod.fileName];
      event.dataTransfer.setData("application/x-saferoom-mods", JSON.stringify(batch));
    }
    // 某些 WebView 不设 text/plain 就不给拖
    event.dataTransfer.setData("text/plain", String(slot));
  }
  // 排序只在优先级编辑模式里做；其余情况这次拖动是「拖去合集」
  if (!props.dragEnabled) return;
  dragIndex.value = slot;
  dropIndex.value = null;
}

function onDragOver(slot: number, event: DragEvent) {
  if (!props.dragEnabled || dragIndex.value === null) {
    // 没在编辑态：用户正把一行拖到另一行上，说明他想调顺序，但这次拖拽注定
    // 没结果（拖动换位只认加载顺序）。让父组件把编辑态打开并提示再拖一次，
    // 免得松手之后什么都没发生。只喊一次，dragover 是每帧都在响的。
    if (!intentFired) {
      intentFired = true;
      emit("drag-intent");
    }
    return;
  }
  event.preventDefault();
  if (event.dataTransfer) event.dataTransfer.dropEffect = "move";
  if (dropIndex.value !== slot) dropIndex.value = slot;
}

function onDrop(slot: number, event: DragEvent) {
  if (!props.dragEnabled) return;
  event.preventDefault();
  const from = dragIndex.value;
  dragIndex.value = null;
  dropIndex.value = null;
  if (from === null || from === slot) return;
  const keys = rows.value.map((row) => row.key);
  const [moved] = keys.splice(from, 1);
  keys.splice(slot, 0, moved);
  armFlip();
  emit("reorder", keys);
}

/**
 * 合集行上的拖动，两种用法。
 *
 * - 正在编辑加载顺序（`dragEnabled`）：合集是一整块，和 MOD 行共用槽位那套换位逻辑。
 *   传 `null` 当 mod——合集不是一个文件，`application/x-saferoom-mods` 那份数据不写，
 *   所以拖到合集上不会把整个合集塞进去（整个合集要搬得走右键菜单）。
 * - 平时：这里是「装 MOD 的筐」，把 MOD 拖到合集上就是加进这个合集。别的行没有 drop
 *   处理，所以只有合集行接得住。
 */
function onBlockDrag(
  group: ModGroup,
  phase: "start" | "over" | "drop" | "leave" | "end",
  event: DragEvent,
) {
  if (!props.dragEnabled) {
    if (phase === "over") {
      // 不 preventDefault 浏览器不会触发 drop，整行高亮也就永远等不到松手
      event.preventDefault();
      groupDropTarget.value = group.id;
    } else if (phase === "leave") {
      if (groupDropTarget.value === group.id) groupDropTarget.value = null;
    } else if (phase === "drop") {
      event.preventDefault();
      groupDropTarget.value = null;
      emit("group-drop", group, event);
    }
    return;
  }
  const slot = slotOf(`g:${group.id}`);
  if (phase === "start") onDragStart(slot, null, event);
  else if (phase === "over") onDragOver(slot, event);
  else if (phase === "drop") onDrop(slot, event);
  else onDragEnd();
}

function onDragEnd() {
  dragIndex.value = null;
  dropIndex.value = null;
  groupDropTarget.value = null;
  intentFired = false;
}

/* ---------- 合集行 ---------- */

/** 正被 MOD 悬停的合集：松手就把这个 MOD 加进去 */
const groupDropTarget = ref<string | null>(null);

</script>

<template>
  <div ref="tableEl" class="table" :class="{ 'prio-mode': showRank, scrolls }">
    <div class="head-row">
      <div class="cell col-pick">
        <input
          type="checkbox"
          class="pick-box"
          :checked="allPicked"
          :indeterminate.prop="!allPicked && (selected?.length ?? 0) > 0"
          title="全选 / 取消全选"
          @change="toggleAll"
        />
      </div>
      <div class="cell">MOD 名称</div>
      <div class="cell col-size">体积</div>
      <div class="cell col-tags">标签</div>
      <div class="cell col-state">状态</div>
      <div class="cell col-rank">加载顺序</div>
      <div class="cell col-act" />
    </div>

    <!-- 行序列：合集和单个 MOD 都是加载顺序里的一块。
         普通模式下先列合集、再列 MOD；优先级编辑模式下按 `orderKeys` 交错排，
         合集整块移动——它不是一个成员一个成员地插进顺序里的。 -->
    <template v-for="row in displayRows" :key="row.key">
      <!-- 窗口化跳过的行：等高占位，滚动条长度和全量渲染一致 -->
      <div
        v-if="row.kind === 'pad'"
        class="row-pad"
        :style="{ height: `${row.height}px` }"
        aria-hidden="true"
      />
      <GroupRow
        v-else-if="row.kind === 'group'"
        :group="row.group"
        :members="groupMembers?.[row.group.id] ?? []"
        :expanded="(groupExpanded ?? []).includes(row.group.id)"
        :sha1="groupSha1 ?? {}"
        :computing="!!groupComputing && (groupExpanded ?? []).includes(row.group.id)"
        :total-bytes="groupSizes?.[row.group.id] ?? 0"
        :rank="rankOfKey(row.key)"
        :load-span="groupLoadSpan(row.group)"
        :busy="groupBusy(row.group)"
        :row-key="row.key"
        :moved="justMoved === row.key"
        :drag-enabled="dragEnabled"
        :dragging="dragIndex === slotOf(row.key)"
        :drop-target="dropIndex === slotOf(row.key) && dragIndex !== slotOf(row.key)"
        :drop-into="groupDropTarget === row.group.id"
        :picked-count="pickedCountOf(row.group)"
        :tag-source="tagSource"
        :tag-lang="tagLang"
        @pick-all="pickGroup(row.group, $event)"
        @pick-toggle="toggleGroupPick(row.group)"
        @drag="(phase, event) => onBlockDrag(row.group, phase, event)"
        @dropped="emit('group-drop', row.group, $event)"
        :can-up="rankOfKey(row.key) !== null && (rankOfKey(row.key) ?? 0) > 0"
        :can-down="
          rankOfKey(row.key) !== null && (rankOfKey(row.key) ?? 0) < (orderKeys?.length ?? 0) - 1
        "
        @toggle="emit('group-toggle', row.group.id)"
        @menu="emit('group-menu', row.group, $event)"
        @rename="emit('group-rename', row.group)"
        @disband="emit('group-disband', row.group)"
        @move="move(row.key, $event)"
        @open="emit('open', $event)"
        @remove-member="emit('group-remove-member', row.group, $event)"
        @move-member="(mod, delta) => emit('group-move-member', row.group, mod, delta)"
        @toggle-all="(enabled) => emit('group-toggle-all', row.group, enabled)"
        @copy="emit('copy', $event)"
      />

      <!-- data-file 是交换动画的抓手：脚本按它在两次渲染之间对位置 -->
      <div
        v-else
        :key="row.mod.fileName"
        :data-file="row.mod.fileName"
        :ref="coverRef(row.mod.fileName)"
        class="row"
        :class="{
          off: !row.mod.enabled,
          invalid: !row.mod.valid,
          editing: editingName === row.mod.fileName,
          draggable: dragEnabled,
          dragging: dragIndex === slotOf(row.key),
          'drop-target': dropIndex === slotOf(row.key) && dragIndex !== slotOf(row.key),
          moved: justMoved === row.key,
          picked: isPicked(row.mod),
        }"
        :draggable="editingName !== row.mod.fileName"
        tabindex="0"
        role="button"
        :aria-label="displayTitle(row.mod)"
        @click="onRowClick(row.mod, $event)"
        @keydown.enter.prevent="onRowClick(row.mod, $event)"
        @contextmenu="onRowMenu(row.mod, $event)"
        @dragstart="onDragStart(slotOf(row.key), row.mod, $event)"
        @dragover="onDragOver(slotOf(row.key), $event)"
        @drop="onDrop(slotOf(row.key), $event)"
        @dragend="onDragEnd"
      >
      <div class="cell col-pick" @click.stop>
        <input
          type="checkbox"
          class="pick-box"
          :data-file="row.mod.fileName"
          :checked="isPicked(row.mod)"
          :aria-label="`选择 ${displayTitle(row.mod)}`"
          @change="toggleOne(row.mod)"
        />
      </div>

      <!-- 名称 + 作者 -->
      <div class="cell name-cell">
        <span class="cover" :style="coverStyle(row.mod)">
          <img
            v-if="covers[row.mod.fileName] && live[row.mod.fileName]"
            :src="covers[row.mod.fileName]!"
            :alt="displayTitle(row.mod)"
            loading="lazy"
            draggable="false"
          />
          <span v-else class="cover-initial">{{ initialOf(row.mod) }}</span>
        </span>

        <span class="name-text">
          <span class="name-line">
            <input
              v-if="editingName === row.mod.fileName"
              v-model="draft"
              class="rename-input"
              spellcheck="false"
              @click.stop
              @keydown.enter.stop.prevent="commitRename(row.mod)"
              @keydown.esc.stop.prevent="cancelRename()"
              @blur="commitRename(row.mod)"
            />
            <template v-else>
              <span class="name" :title="displayTitle(row.mod)">{{ displayTitle(row.mod) }}</span>
            </template>
          </span>
          <span class="name-sub">
            <template v-if="authorOf(row.mod)">
              <Icon name="author" :size="10" />
              <span class="ellipsis" :title="authorOf(row.mod) || ''">{{ authorOf(row.mod) }}</span>
            </template>
            <!-- 工坊 MOD 显示「发表时间」：本地文件的修改时间会被下载/复制改掉，不能代表出品时间 -->
            <template v-if="row.mod.publishedAt">
              <span v-if="authorOf(row.mod)" class="dot">·</span>
              <Icon name="clock" :size="10" />
              <span :title="`工坊发表时间：${formatDate(row.mod.publishedAt)}`">
                {{ formatDate(row.mod.publishedAt) }}
              </span>
            </template>
            <template v-if="row.mod.customTitle && originalTitle(row.mod)">
              <span v-if="authorOf(row.mod) || row.mod.publishedAt" class="dot">·</span>
              <span class="ellipsis original" :title="originalTitle(row.mod)">原名 {{ originalTitle(row.mod) }}</span>
            </template>
          </span>
        </span>

        <!-- 徽章放在名称块外面：名称是两行，挂在标题行上会比右侧「体积」高半行，
             放在 name-cell 里由 flex 居中，才和体积数字、合集行的「合集」标签在同一条水平线上 -->
        <span class="badges">
          <span v-if="row.mod.customTitle" class="mini custom" title="使用了自定义名称">自定义</span>
          <span v-if="row.mod.versions > 1" class="mini many" :title="`库里还有同名的其它版本（共 ${row.mod.versions} 份）`">
            多版本
          </span>
          <span v-if="row.mod.groupId" class="mini group-of" title="属于一个合集：这些 VPK 必须一起用">
            合集
          </span>
          <span
            v-if="row.mod.archive"
            class="mini danger"
            :title="archiveWarning(row.mod.archive)"
          >
            {{ archiveLabel(row.mod.archive) }} 压缩包
          </span>
          <span v-else-if="!row.mod.valid" class="mini danger">无法解析</span>
          <!-- 来源标签固定排在最右：它说的是「这文件从哪来」，一份 MOD 只有一个来源，
               位置钉死才好在一长列里成列扫读；临时状态类的标签在它左边流动，不会把它挤走 -->
          <span v-if="row.mod.isWorkshop" class="mini workshop">创意工坊</span>
          <span v-else-if="isLocalMod(row.mod)" class="mini local" title="从本地文件导入的 MOD">
            本地导入
          </span>
        </span>
      </div>

      <!-- 体积 -->
      <div class="cell col-size num">{{ formatBytes(row.mod.sizeBytes) }}</div>

      <!-- 标签（来源标签「本地导入」不在这儿，它跟 WORKSHOP 一起挂在名字后面） -->
      <div class="cell col-tags">
        <div class="tag-wrap">
          <span v-if="isQcInvalid(row.mod)" class="tag danger" title="质检判定：装了不会改变游戏">
            无效
          </span>
          <!-- 窄屏只留第一条：用显式类名而不是 :nth-child，
               否则前面挂着「无效」时 child 序号会往后串一位，被藏掉的
               反而成了唯一那条内容标签（详情里有、列表里看不见） -->
          <span
            v-for="(tag, i) in tagsOf(row.mod).slice(0, 2)"
            :key="tag.raw"
            class="tag"
            :class="{ 'tag-x': i > 0 }"
          >
            {{ tag.label }}
          </span>
          <span
            v-if="tagsOf(row.mod).length > 2"
            class="tag more"
            :title="tagsOf(row.mod).slice(2).map((t) => t.label).join('、')"
          >
            +{{ tagsOf(row.mod).length - 2 }}
          </span>
          <span v-if="!tagsOf(row.mod).length && !isQcInvalid(row.mod)" class="faint">—</span>
        </div>
      </div>

      <!-- 状态 -->
      <div class="cell col-state" @click.stop>
        <span class="state" :class="{ on: row.mod.enabled }">
          {{ row.mod.archive ? "仅存档" : row.mod.enabled ? "已启用" : "已禁用" }}
        </span>
        <span v-if="row.mod.archive" class="archive-lock" :title="archiveWarning(row.mod.archive)">
          <Icon name="alert" :size="11" />
        </span>
        <ToggleSwitch
          v-else
          :model-value="row.mod.enabled"
          :busy="isBusy(row.mod.fileName)"
          :title="row.mod.groupId ? '只切这一份；合集里其它文件不动' : undefined"
          @update:model-value="emit('toggle', row.mod)"
        />
      </div>

      <!-- 加载顺序：编辑模式下按「行」算（合集占一行、成员不单独出行） -->
      <div class="cell col-rank" @click.stop>
        <div v-if="showRank" class="rank-ctrl">
          <!-- 显示真实加载位次而不是块序号：合集占掉好几个位次时，
               块序号会让后面的 MOD 编号和合集撞车 -->
          <span class="rank-num">{{ rankOf(row.mod) === null ? "—" : rankOf(row.mod)! + 1 }}</span>
          <button
            class="rank-btn"
            title="提高加载优先级（前移）"
            :disabled="(rankOfKey(row.key) ?? 0) <= 0"
            @click="move(row.key, -1)"
          >
            <Icon name="arrowUp" :size="12" />
          </button>
          <button
            class="rank-btn"
            title="降低加载优先级（后移）"
            :disabled="(rankOfKey(row.key) ?? 0) >= (orderKeys?.length ?? 0) - 1"
            @click="move(row.key, 1)"
          >
            <Icon name="arrowDown" :size="12" />
          </button>
        </div>
        <span v-else class="rank-plain">
          {{ rankOf(row.mod) === null ? "—" : `#${rankOf(row.mod)! + 1}` }}
        </span>
      </div>

      <!-- 操作 -->
      <div class="cell col-act" @click.stop>
        <button class="icon-btn" title="重命名" @click="startRename(row.mod)">
          <Icon name="pencil" :size="15" />
        </button>
        <button class="icon-btn" title="查看详情" @click="emit('open', row.mod)">
          <Icon name="info" :size="15" />
        </button>
        <button class="icon-btn danger" title="删除" @click="emit('delete', row.mod)">
          <Icon name="trash" :size="15" />
        </button>
      </div>
    </div>
    </template>
  </div>
</template>

<style scoped>
.table {
  position: relative;
  /* 选择 / 名称 / 体积 / 标签 / 状态 / 加载顺序 / 操作
     加载顺序只放「#12」这种短数字，给 54 就够——以前给 78，右边空出一大片，
     看着像是这一列特别宽。数字右对齐，紧挨着操作列。 */
  --cols: 22px minmax(0, 1fr) 74px 150px 102px 54px 96px;
  border: 1px solid var(--border);
  border-radius: 11px;
  background: var(--panel);
  /* 滚动条只出现在这张表里（整页不动）：1300 多个 MOD 也不会把页头、工具栏滚走。
     高度跟着内容走，最多到父容器给的高度——库小的时候不会撑出一大片空表格。 */
  overflow: auto;
  max-height: 100%;
  min-height: 0;
  /* 滚到底后别把滚动传给外面的页面 */
  overscroll-behavior: contain;
}

/* 只有真的溢出（马上会出现滚动条）才预留槽位：
   溢出时提前留好，列宽不跳；没溢出就占满整宽，右边不会凭空少一块 */
.table.scrolls {
  scrollbar-gutter: stable;
}

/* 编辑态多了序号和两个箭头按钮（20 + 3 + 20 + 3 + 20），加载顺序列得让到 68 */
.table.prio-mode {
  --cols: 22px minmax(0, 1fr) 74px 150px 102px 68px 96px;
}

.head-row,
.row {
  display: grid;
  grid-template-columns: var(--cols);
  align-items: center;
  gap: 10px;
  padding: 0 12px;
}

.head-row {
  /* 表头吸顶：滚动时列名一直看得见 */
  position: sticky;
  top: 0;
  z-index: 4;
  height: 32px;
  border-bottom: 1px solid var(--border);
  background: var(--panel-2);
  font-size: 10.5px;
  letter-spacing: 0.6px;
  color: var(--text-3);
}

.row-pad {
  pointer-events: none;
}

.row {
  min-height: 48px;
  padding-top: 5px;
  padding-bottom: 5px;
  border-bottom: 1px solid var(--line-soft);
  cursor: pointer;
  outline: none;
  /* 底色必须是不透明的：交换动画里两行会短暂互相掠过，
     透明的话上下两行的文字会叠在一起。颜色与 .table 一致，平时看不出区别。 */
  background: var(--panel);
  /* transform 这条是给交换动画用的（脚本会临时写死 transition，再清掉让它滑回去） */
  transition: background 0.13s, transform 0.24s cubic-bezier(0.22, 0.61, 0.36, 1);
  /* 一库五千行、一屏才九行：屏幕外的行没必要排版和绘制。
     Skypping（content-visibility:auto）比手写虚拟滚动稳——分组行、拖拽、FLIP
     动画都不必跟着改。intrinsic-size 用 auto 让浏览器记住真实高度，
     不给死值的话滚动条会随行高估算来回跳。 */
  content-visibility: auto;
  contain-intrinsic-size: auto 60px;
}

.row:last-child {
  border-bottom: none;
}

/* 优先级编辑模式：整行可以按住拖动 */
.row.draggable {
  cursor: grab;
  user-select: none;
}

.row.draggable:active {
  cursor: grabbing;
}

.row.dragging {
  opacity: 0.45;
  background: var(--fill);
}

/* 拖到哪一行就用一条强调色横线标出落点 */
.row.drop-target {
  box-shadow: inset 0 2px 0 var(--accent);
  background: var(--seg-active-bg);
}

.row:hover,
.row:focus-visible {
  background: var(--panel-2);
}

/* ---------- 调整加载顺序时的交换动画 ---------- */

/* 刚被移动的那一行：底色亮一下，跟着它一起滑到新位置（620ms 后由脚本摘掉）。
   强调色本身是半透明的，必须垫在不透明的 --panel 上——交换途中它要从相邻行上方掠过，
   直接拿半透明色当底色会让两行的文字叠在一起。 */
.row.moved {
  position: relative;
  /* 压在相邻行上面，滑动时不会一半被盖住 */
  z-index: 1;
  background: linear-gradient(var(--accent-soft), var(--accent-soft)), var(--panel);
}

.row.invalid {
  box-shadow: inset 3px 0 0 var(--danger);
}

.row.editing {
  background: var(--accent-soft);
}

.cell {
  min-width: 0;
}

/* 选择列：勾选框平时就可见，多选状态一眼看得出来 */
.col-pick {
  display: grid;
  place-items: center;
}

.pick-box {
  width: 14px;
  height: 14px;
  accent-color: var(--accent);
  cursor: pointer;
}

.row.picked {
  background: linear-gradient(var(--accent-soft), var(--accent-soft)), var(--panel);
}

/* ---------- 名称 ---------- */

.name-cell {
  display: flex;
  align-items: center;
  gap: 9px;
}

.cover {
  position: relative;
  flex: 0 0 auto;
  width: 34px;
  height: 34px;
  border-radius: 6px;
  overflow: hidden;
  display: grid;
  place-items: center;
  color: var(--thumb-initial);
  font-size: 13px;
  font-weight: 700;
  background:
    radial-gradient(
      120% 120% at 20% 0%,
      hsl(var(--hue, 0) var(--thumb-sat-1) var(--thumb-l1)) 0%,
      hsl(calc(var(--hue, 0) + 30) var(--thumb-sat-2) var(--thumb-l2)) 55%,
      var(--thumb-base) 100%
    );
}

.cover img {
  width: 100%;
  height: 100%;
  /* 表格行是 34×34 的小方框，默认裁切；设置里可以改成整张显示 */
  object-fit: var(--fit-row, cover);
  display: block;
}

.name-text {
  display: flex;
  flex-direction: column;
  gap: 1px;
  min-width: 0;
  flex: 1;
}

.name-line {
  display: flex;
  align-items: center;
  gap: 5px;
  min-width: 0;
}

/* 徽章组：和 name-text 并排、自己撑满高度内的居中，和合集行的「合集」标签对齐 */
.badges {
  flex: 0 0 auto;
  display: flex;
  align-items: center;
  gap: 4px;
}

.name {
  font-size: 12.5px;
  font-weight: 600;
  color: var(--text);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  /* 名称吃掉剩余空间，别被右侧徽章挤成一个字 */
  flex: 1 1 auto;
  min-width: 0;
}

.name-sub {
  display: flex;
  align-items: center;
  gap: 4px;
  font-size: 10.5px;
  color: var(--text-3);
  min-width: 0;
  /* 名称列被窗口宽度压窄时，作者/日期必须横着省略，不能各自折行 ——
     否则「2026-11-11 00:03」会竖着堆三行，整行高度被撑爆 */
  white-space: nowrap;
  overflow: hidden;
}

.name-sub .original {
  max-width: 52%;
  opacity: 0.85;
}

.dot {
  opacity: 0.5;
}

.rename-input {
  flex: 1;
  min-width: 0;
  height: 24px;
  padding: 0 7px;
  border-radius: 6px;
  border: 1px solid var(--accent-line);
  background: var(--input-bg);
  color: var(--text);
  font-size: 12.5px;
  font-weight: 600;
  outline: none;
}

/* ---------- 其它列 ---------- */

.num {
  font-size: 11.5px;
  color: var(--text-2);
  font-variant-numeric: tabular-nums;
}

.tag-wrap {
  display: flex;
  align-items: center;
  gap: 4px;
  min-width: 0;
  overflow: hidden;
}

.tag {
  flex: 0 1 auto;
  max-width: 74px;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  font-size: 10px;
  padding: 1px 6px;
  border-radius: 4px;
  color: var(--text-2);
  background: var(--fill);
  border: 1px solid var(--border);
}

.tag.more {
  flex: 0 0 auto;
  color: var(--text-3);
}

/* 「无效」红标：不能被省略号吃掉，也不能被后面两个标签挤没了 */
.tag.danger {
  flex: 0 0 auto;
  color: var(--danger-text);
  background: var(--danger-soft);
  border-color: var(--danger-line);
  font-weight: 600;
}

.col-state {
  display: flex;
  align-items: center;
  gap: 7px;
}

.state {
  font-size: 10.5px;
  color: var(--text-3);
  white-space: nowrap;
}

.state.on {
  color: var(--ok-text);
}

.archive-lock {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  width: 40px;
  height: 22px;
  border-radius: 999px;
  border: 1px solid var(--danger-line);
  background: var(--danger-soft);
  color: var(--danger-text);
  cursor: help;
}

.rank-ctrl {
  display: flex;
  align-items: center;
  gap: 3px;
}

.rank-num {
  width: 20px;
  font-size: 11.5px;
  font-weight: 600;
  color: var(--text-2);
  font-variant-numeric: tabular-nums;
}

.rank-btn {
  width: 20px;
  height: 20px;
  display: grid;
  place-items: center;
  border-radius: 5px;
  border: 1px solid var(--border);
  background: var(--panel-2);
  color: var(--text-2);
}

.rank-btn:hover:not(:disabled) {
  color: var(--accent-text);
  border-color: var(--accent-line);
  background: var(--accent-soft);
}

.rank-btn:disabled {
  opacity: 0.35;
  cursor: default;
}

/* 走 :deep()：合集行是子组件（GroupRow.vue）渲染的，scoped 选择器带的是本组件
   的 data-v，选不中它里面的格子——那样合集行的位次会左对齐、MOD 行右对齐，两种
   行在同一列里错开。 */
.table :deep(.col-rank) {
  display: flex;
  align-items: center;
  /* 左对齐：跟表头「加载顺序」的文字同一起点，一眼扫下来是齐的。
     右对齐看着像数字贴着操作列，但和表头错开，反而更乱。 */
  justify-content: flex-start;
}

.rank-plain {
  font-size: 11px;
  color: var(--text-3);
  font-variant-numeric: tabular-nums;
}

.col-act {
  display: flex;
  justify-content: flex-end;
  gap: 4px;
}

/* 24px 的按钮点起来太局促（尤其触控板），放大到 28 并把图标同步放大 */
.icon-btn {
  width: 28px;
  height: 28px;
  display: grid;
  place-items: center;
  border-radius: 6px;
  color: var(--text-3);
  opacity: 0;
  transition: opacity 0.14s, color 0.14s, background 0.14s;
}

.row:hover .icon-btn,
.row:focus-within .icon-btn,
.row.editing .icon-btn {
  opacity: 1;
}

.icon-btn:hover {
  color: var(--accent-text);
  background: var(--accent-soft);
}

.mini {
  flex: 0 0 auto;
  display: inline-flex;
  align-items: center;
  height: 15px;
  padding: 0 5px;
  border-radius: 4px;
  font-size: 9px;
  font-weight: 600;
  letter-spacing: 0.3px;
  border: 1px solid var(--border);
  background: var(--fill);
  color: var(--text-3);
}

.mini.workshop {
  color: var(--info-text);
  background: var(--info-soft);
  border-color: var(--info-line);
}

.mini.custom {
  color: var(--accent-text);
  background: var(--accent-soft);
  border-color: var(--accent-line);
}

.mini.danger {
  color: var(--danger-text);
  background: var(--danger-soft);
  border-color: var(--danger-line);
  letter-spacing: 0;
}

/* 来源是本地文件：和「创意工坊」同一个位置、同一种胶囊，只换配色 */
.mini.local {
  color: var(--text-2);
  background: var(--fill-soft);
  border-color: var(--border-strong);
  letter-spacing: 0;
}

/* 合集：说的是「这个 VPK 不能单独用」，用强调色，和来源标签区分开 */
.mini.group-of {
  color: var(--accent);
  background: var(--accent-soft);
  border-color: var(--accent-line);
  letter-spacing: 0;
  font-weight: 600;
}

/* 多：同一 MOD 在库里有多份（多版本），提醒去详情里挑一份启用的 */
.mini.many {
  color: var(--text-2);
  background: var(--fill-soft);
  border-color: var(--border-strong);
  letter-spacing: 0;
  font-weight: 600;
}

.ellipsis {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  min-width: 0;
}

/* 窄的时候先收紧右侧几列，再砍标签列，最后才砍加载顺序——保证名称不被挤没。

   判断的是**表格容器**的宽度（`.list-body` 上开了 container），不是视口：
   侧栏固定 270px，1280 的窗口里表格只有 900 出头，按视口写断点会慢一整档，
   结果名字全成了省略号、右边「加载顺序」还空着一大片。

   注意每档重写的都是**整套**列宽：`--cols` 里少写一档，格子就会整体错位一列
   （每行固定 7 个 cell，缺选择列那 22px 的话，全行都往右串一格，名称被压到
   70px 宽、勾选框跑到 1fr 的大格子里居中）。 */
@container modlist (max-width: 1020px) {
  .table {
    --cols: 22px minmax(0, 1fr) 70px 116px 96px 50px 88px;
  }

  .table.prio-mode {
    --cols: 22px minmax(0, 1fr) 70px 116px 96px 66px 88px;
  }

  /* 只留第一条内容标签。合集行是子组件渲染的，走 :deep() 才能一起收；
     两类行都有「无效 / 合集」这种前置小标，所以不能靠 nth-child 数位置 */
  .row .col-tags .tag-x,
  .table :deep(.col-tags .tag-x) {
    display: none;
  }

  /* 操作按钮跟着缩一档，给名称多让几个像素 */
  .icon-btn {
    width: 24px;
    height: 24px;
  }
}

@container modlist (max-width: 860px) {
  .table {
    --cols: 22px minmax(0, 1fr) 66px 96px 90px 48px 84px;
  }

  .table.prio-mode {
    /* 箭头按钮缩到 18：序号 14 + 2 + 18 + 2 + 18 = 54，60 塞得下 */
    --cols: 22px minmax(0, 1fr) 66px 96px 90px 60px 84px;
  }

  /* 同上：合集行的序号 / 箭头按钮在 GroupRow 里，必须 :deep() 才收得到 */
  .table :deep(.col-rank .rank-num) {
    width: 14px;
  }

  .table :deep(.col-rank .rank-ctrl) {
    gap: 2px;
  }

  .table :deep(.col-rank .rank-btn) {
    width: 18px;
    height: 18px;
  }
}

/* 再窄就把标签列收掉（加载顺序仍然留着：它是这个界面的核心信息，
   藏起来比挤一点更难受；真窄到 <560 才连它一起收）。 */
@container modlist (max-width: 700px) {
  .table {
    --cols: 22px minmax(0, 1fr) 62px 90px 48px 84px;
  }

  .table.prio-mode {
    --cols: 22px minmax(0, 1fr) 62px 90px 60px 84px;
  }

  /* 隐藏走 :deep()：合集行是子组件（GroupRow.vue）渲染的，scoped 的 `.col-tags`
     带的是本组件的 data-v 属性，选不中它内部那几个 cell —— 合集行会比别人多出
     一格，整格被挤到下一行去（编辑/删除按钮跑到行尾另起一行）。 */
  .table :deep(.col-tags) {
    display: none;
  }
}

@container modlist (max-width: 560px) {
  .table,
  .table.prio-mode {
    --cols: 22px minmax(0, 1fr) 62px 90px 84px;
  }

  .table :deep(.col-tags),
  .table :deep(.col-rank) {
    display: none;
  }
}

</style>
