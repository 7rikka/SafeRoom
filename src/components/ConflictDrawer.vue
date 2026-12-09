<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from "vue";
import Icon from "@/components/Icon.vue";
import { useConflicts } from "@/composables/useConflicts";
import type { ConflictMod, ConflictPair } from "@/types";
import { uiZoom } from "@/utils";

/**
 * 冲突检测抽屉：按加载顺序把「同一条包内路径被多个 MOD 各带一份」画成关系图。
 *
 * 版式照抄一张手绘稿：一行一个 MOD，横条越长代表加载越早（越权威）；被更早的
 * MOD 盖掉路径的行画成斜纹虚线，并在右侧走廊引出一根主线、途中分叉，汇聚到
 * 那几行「占住路径」的横条末端，末端只有一个箭头。悬浮连线看冲突的具体路径。
 *
 * 为什么不画全部 MOD：真实库里有四千多个包互相撞（大量 MOD 都带同一份原版资源），
 * 全画是一束一万像素高的线。图里只留「牵涉冲突条数最多」的那几十个，排行和明细
 * 仍在下方给结论。
 */

const { job, report, visible, running, close, again, cancel, init } = useConflicts();

/** 组件常驻（App 里挂一次），订阅在这里起：还没打开时也在收进度 */
onMounted(() => {
  void init();
  window.addEventListener("keydown", onKey);
});

/** 现在是应用内窗口，Esc 就该能关（抽屉时代没做，浮在整页上更需要） */
function onKey(e: KeyboardEvent) {
  if (e.key === "Escape" && visible.value) {
    e.stopPropagation();
    close();
  }
}

/** 点一行只看它相关的冲突；再点一次取消 */
const focus = ref<number | null>(null);

/**
 * 画图范围：只看冲突相关的行，还是把检测范围内的每个 MOD 都列出来。
 *
 * 默认后者会更像一份「清单」——真实库里四千多个包互相撞，全列出来没人看；但勾选
 * 检测（几个到几十个）时，用户常想确认「我选的这些到底谁跟谁撞」，只看冲突行等于
 * 把没问题的那些藏了。所以给个开关，选择记在本地，下次打开还是同一口径。
 */
const SHOW_ALL_KEY = "l4d2.conflictAll";
const showAll = ref(localStorage.getItem(SHOW_ALL_KEY) === "1");

function setShowAll(next: boolean) {
  if (showAll.value === next) return;
  showAll.value = next;
  // 切换后原来聚焦的那行可能不在新集合里，留着会让上方结论条指着一行看不见的 MOD
  focus.value = null;
  try {
    localStorage.setItem(SHOW_ALL_KEY, next ? "1" : "0");
  } catch {
    /* 无痕模式写不进去，本次会话内照样生效 */
  }
}

const scopeLabel = computed(() => {
  const r = report.value;
  if (!r) return "";
  if (r.scope === "list") return `清单《${r.scopeName}》· ${r.mods.length} 个 MOD · 按清单内顺序`;
  if (r.scope === "selection") return `选中的 ${r.mods.length} 个 MOD · 按加载优先级`;
  return `「${r.libraryName}」当前启用的 ${r.mods.length} 个 MOD · 按加载优先级`;
});

const hasConflict = computed(() => (report.value?.conflictEntries ?? 0) > 0);

function clip(text: string, max: number): string {
  return text.length > max ? `${text.slice(0, max - 1)}…` : text;
}

function modOf(index: number): ConflictMod {
  return (
    report.value?.mods[index] ?? {
      file: "",
      title: "（未知）",
      rank: 0,
      files: 0,
      lost: 0,
      won: 0,
      dup: 0,
      indexed: false,
    }
  );
}

/* ---------------- 关系图：行 ---------------- */

/**
 * 图里最多画几行。
 *
 * 默认就是「全部」：参与过冲突的行都列出来，不按分数淘汰——否则「只撞一条路径」
 * 的行会被悄悄截掉，用户点了某一行才发现「原来还有这些」。数字只是性能护栏
 * （全库几千个 MOD 互撞时，几千行 DOM + 几千条线会卡），正常勾选检测远到不了。
 */
const MAX_ROWS = 400;

interface BoardRow {
  idx: number;
  rank: number;
  title: string;
  note: string;
  /** 冲突相关的路径样例（横条上那串字 + 悬浮补全） */
  paths: string[];
  invalid: boolean;
  /** 这一行被盖掉了多少条路径（文件条目数，不是冲突对数） */
  lost: number;
  /** 完全没参与冲突（只在「全部 MOD」里出现），画一行说明它干净 */
  clean: boolean;
  /** 所属合集（id / 名字 / 第几个 / 共几个），不在合集里则 id 为 null */
  groupId: string | null;
  groupName: string;
  groupPos: number;
  groupSize: number;
  /** 合集配色（色相角），同合集的行共用一条色轨 */
  hue: number;
  /** 横条宽度百分比：越靠后越短，表示权威性越低 */
  width: number;
}

/** 一条冲突对里出现在某一端的路径（按 MOD 聚合后当横条文字用） */
function pathsOf(idx: number): string[] {
  const pairs = report.value?.pairs ?? [];
  const out: string[] = [];
  const seen = new Set<string>();
  for (const p of pairs) {
    if (p.loser !== idx && p.winner !== idx) continue;
    for (const s of p.samples) {
      if (seen.has(s)) continue;
      seen.add(s);
      out.push(s);
    }
  }
  return out;
}

/** 参与画图的候选行（还没按上限截断）：两种口径，排序都是加载顺序 */
const boardIdxs = computed<number[]>(() => {
  const r = report.value;
  if (!r) return [];
  const byRank = (a: number, b: number) => (r.mods[a]?.rank ?? 0) - (r.mods[b]?.rank ?? 0);

  // 全部 MOD：连一条路径都不撞的也列出来，让「谁跟谁撞」有个背景
  if (showAll.value) {
    return r.mods.map((_, i) => i).sort(byRank);
  }

  // 行集合与「有没有聚焦」无关：默认就是全部参与冲突的行。
  // 曾经按「牵涉条数」取前 26 行，又在聚焦时换成「这一行的上下家」——两次换集合
  // 都让人以为数据在陆续加载（点一下冒出几行），所以行数固定，点行只做高亮。
  const score = new Map<number, number>();
  const bump = (i: number, n: number) => score.set(i, (score.get(i) ?? 0) + n);
  for (const p of r.pairs) {
    bump(p.loser, p.count * 2);
    bump(p.winner, p.count);
  }
  const picked = [...score.entries()]
    .sort((a, b) => b[1] - a[1])
    .slice(0, MAX_ROWS)
    .map(([i]) => i);
  const set = new Set(picked);
  for (const p of r.pairs) {
    if (set.has(p.loser)) set.add(p.winner);
  }
  return [...set].sort(byRank);
});

const boardRows = computed<BoardRow[]>(() => {
  const r = report.value;
  if (!r) return [];

  // 画的顺序就是加载顺序：横条从上到下逐行变短
  const idxs = boardIdxs.value.slice(0, MAX_ROWS);
  const n = idxs.length;
  // 只会变短，但别压成小方块：22% 时横条里只剩几个字符，路径看不到。
  // 40% 下限 + 平缓的步进，最长最短都还装得下一段路径。
  const floor = 40;
  const step = n > 1 ? (100 - floor) / (n - 1) : 0;

  return idxs.map((idx, i) => {
    const mod = modOf(idx);
    const paths = pathsOf(idx);
    const covered = r.pairs.filter((p) => p.loser === idx).length;
    const clean = mod.lost === 0 && mod.won === 0;
    const groupId = mod.groupId ?? null;
    return {
      idx,
      rank: mod.rank,
      title: mod.title,
      note:
        mod.lost > 0
          ? `被 ${covered} 个 MOD 覆盖`
          : clean
            ? `${mod.files} 条路径 · 无冲突`
            : `占住 ${mod.won} 条路径`,
      paths,
      invalid: mod.lost > 0,
      clean,
      groupId,
      groupName: mod.groupName ?? "",
      groupPos: mod.groupPos ?? 0,
      groupSize: mod.groupSize ?? 0,
      hue: groupId ? groupHue(groupId) : 0,
      lost: mod.lost,
      width: Math.max(100 - i * step, floor),
    };
  });
});

/** 画出来的「被覆盖」行数少于实际受影响数时，提示一句 */
const hiddenRows = computed(() => {
  const r = report.value;
  if (!r) return 0;
  const shown = boardRows.value.filter((row) => row.invalid).length;
  return Math.max(0, r.conflictedMods - shown);
});

/** 因行数上限没画出来的（「全部 MOD」在几千个包的库上会撞到这条线） */
const truncatedRows = computed(() => Math.max(0, boardIdxs.value.length - boardRows.value.length));

/**
 * 合集配色：同一合集的行共用一条色轨，隔着几行也能认出是一伙的。
 *
 * 只取 6 个色相，够区分常用的几个合集；合集特别多时会有重色，但同屏相邻的两组
 * 撞色概率很低，而且行上还写着合集名，不至于认错。
 */
const GROUP_HUES = [212, 158, 32, 280, 348, 96];

function groupHue(id: string): number {
  let h = 0;
  for (let i = 0; i < id.length; i++) h = (h * 31 + id.charCodeAt(i)) % 1000;
  return GROUP_HUES[h % GROUP_HUES.length];
}

function groupColor(hue: number, light = 46): string {
  return `hsl(${hue} 58% ${light}%)`;
}

/**
 * 聚焦某一行时，与它直接相关的行：它盖住了谁、又被谁盖住。
 *
 * 行集合不再因聚焦而改变，只是把无关的行压暗、相关的线提亮——不然点一下
 * 少了几行，看着像「数据没了」。
 */
const relatedIdxs = computed<Set<number> | null>(() => {
  const r = report.value;
  const f = focus.value;
  if (!r || f === null) return null;
  const set = new Set<number>([f]);
  for (const p of r.pairs) {
    if (p.loser === f) set.add(p.winner);
    if (p.winner === f) set.add(p.loser);
  }
  return set;
});

/**
 * 聚焦那一行的结论：谁占住了它、它又盖住了谁。
 *
 * 之前点一行是把无关的行压到 0.35 透明度，看着就像「只剩它和它的上下家」，
 * 用户以为别的行没了。所以改成：行全都留着（无关的只是淡一点点），把它跟谁
 * 冲突写在这一行文字里，看图的人不用去猜。
 */
const focusInfo = computed(() => {
  const r = report.value;
  const f = focus.value;
  if (!r || f === null) return null;
  /** 更早加载、占住了同一批路径的（= 这一行失效的原因） */
  const coveredBy = new Map<number, number>();
  /** 被这一行盖住的更晚加载的 */
  const covers = new Map<number, number>();
  let coveredPaths = 0;
  for (const p of r.pairs) {
    if (p.loser === f) {
      coveredBy.set(p.winner, (coveredBy.get(p.winner) ?? 0) + p.count);
      coveredPaths += p.count;
    } else if (p.winner === f) {
      covers.set(p.loser, (covers.get(p.loser) ?? 0) + p.count);
    }
  }
  const nameOf = (idx: number) => `#${modOf(idx).rank} ${clip(modOf(idx).title, 18)}`;
  const join = (m: Map<number, number>) =>
    [...m.entries()]
      .sort((a, b) => a[0] - b[0])
      .map(([idx]) => nameOf(idx))
      .join("、");
  let coverPaths = 0;
  for (const n of covers.values()) coverPaths += n;
  const self = modOf(f);
  return {
    rank: self.rank,
    title: self.title,
    coveredByText: join(coveredBy),
    coveredByCount: coveredBy.size,
    coveredPaths,
    coversText: join(covers),
    coversCount: covers.size,
    coverPaths,
  };
});

/* ---------------- 关系图：连线 ---------------- */

interface BoardLink {
  /** 被覆盖那行在 `boardRows` 里的下标（靠后 = 加载更晚） */
  from: number;
  /** 占住路径那行 */
  to: number;
  count: number;
  samples: string[];
}

/**
 * 一条冲突对的键：`引出方下标:目标下标`。
 *
 * 亮暗要按**对**判，不能按行判。以前把「聚焦行的上家 / 下家」收成两个行集合，
 * 线只要沾上任一个行就点亮——聚焦 #7 时，#9 那条一路开到 #2 的横线因为「出自 #9」
 * 整根亮起来，连 #2 头上的箭头也亮着，看着像 #7 的冲突指错了地方。现在每段线记下
 * 它具体承载哪几对，只有这几对里有一对跟聚焦行有关才点亮。
 */
const pairKey = (from: number, to: number) => `${from}:${to}`;

const rowIndexOf = computed(() => {
  const map = new Map<number, number>();
  boardRows.value.forEach((row, i) => map.set(row.idx, i));
  return map;
});

const links = computed<BoardLink[]>(() => {
  const r = report.value;
  if (!r) return [];
  const pos = rowIndexOf.value;
  // 一行可能同时被**好几个**更早加载的 MOD 覆盖，各管各的路径：A 的材质被 #2 占住、
  // B 的模型被 #7 占住，是两条独立的「谁盖了谁」，不能只留最早那个。
  // 曾经每行只画与最先加载那条的连线，其余并进悬浮说明——结果 #7 的横条上明明列着
  // `models/props_c17/signpole001.dx90.vtx`（它从 #9 手里赢下来的），图上却没有一根
  // 从 #9 指过来的箭头，看着像画错了。现在按冲突对逐条画。
  const byPair = new Map<string, BoardLink>();
  for (const p of r.pairs as ConflictPair[]) {
    const from = pos.get(p.loser);
    const to = pos.get(p.winner);
    // 两端都画出来了才连线，否则箭头会指向图外的行
    if (from === undefined || to === undefined || from === to) continue;
    const key = `${from}-${to}`;
    const cur = byPair.get(key);
    if (!cur) {
      byPair.set(key, { from, to, count: p.count, samples: [...p.samples] });
      continue;
    }
    // 同一对 MOD 理论上只有一条冲突，真重复了也别把样例丢掉
    cur.count += p.count;
    for (const s of p.samples) if (!cur.samples.includes(s)) cur.samples.push(s);
  }
  return [...byPair.values()];
});

/* ---------------- 关系图：几何与绘制 ---------------- */

const NS = "http://www.w3.org/2000/svg";
/**
 * 横条末端到第一根竖线的距离。
 *
 * 太近（原来 22）时，竖线的转角几乎贴在箭头尾巴上，看着像箭头本身多长出来一截；
 * 留出 44 之后，箭头、一小段空白、转角三样才分得开。
 */
const LANE_START = 44;
const LANE_GAP = 12;

const boardEl = ref<HTMLElement | null>(null);
let svgEl: SVGSVGElement | null = null;
let ro: ResizeObserver | null = null;
let raf = 0;

/** 一段可强调的线/点：hover 时整组变亮，其余变淡 */
interface Part {
  node: SVGElement;
  /** 线宽；<= 0 表示这是圆点，用半径做强调 */
  w: number;
  op: number;
  /**
   * 这段线承载了哪几对冲突（`pairKey`）。
   *
   * 走廊里的竖线是**共用**的：几行的路径汇到同一根竖线上，它就不只属于某一行。
   * 以前记成单个「来源行」，结果聚焦 #9 时这根竖线归 #10、被判成无关压暗，箭头却亮着——
   * 看着就是「有冲突却没连线」。后来改成「来源行集合」，又反过来太宽：横线从 #9 一路
   * 开到 #2，聚焦 #7 时整根连同 #2 的箭头一起亮了。按对记才两头都准。
   */
  ls: string[];
}
let parts: Part[] = [];

/* 悬浮提示：内容用 Vue 渲染，位置跟鼠标走 */
interface TipItem {
  /** group = 分组标题（「被 #1 … 占住（4 条）」）；path = 一行包内路径 */
  kind?: "path" | "group";
  path: string;
  text: string;
}
interface TipState {
  x: number;
  y: number;
  title: string;
  /** 标题下面那行小字：一句话说清「这组数字到底什么意思」 */
  sub?: string;
  items: TipItem[];
  foot?: string;
}
const tip = ref<TipState | null>(null);
const tipEl = ref<HTMLElement | null>(null);
/** 最后一次鼠标位置（**视觉**像素）：重画后要按它把提示贴回去 */
let lastPointer: { x: number; y: number } | null = null;
/** 已量过真实尺寸：每次新开一个提示都要重新量 */
let tipSized = false;
const TIP_PAD = 16;

/**
 * 提示框按**布局**坐标贴边。
 *
 * `clientX/clientY` 是视觉坐标（受 `html { zoom }` 影响），`style.left/top` 是布局
 * 坐标，直接写会越靠右下偏得越多——本机 125% 时能偏出 1/4 屏。折算见
 * `utils.uiZoom`。
 */
function placeTipNow() {
  const t = tip.value;
  if (!t) return;
  const zoom = uiZoom();
  const px = (lastPointer?.x ?? 0) / zoom;
  const py = (lastPointer?.y ?? 0) / zoom;
  // 视口尺寸也要折回布局坐标：`clientWidth` 在 html 带 zoom 时仍是视觉值
  const vw = window.innerWidth / zoom;
  const vh = window.innerHeight / zoom;
  // 还没挂上 DOM 时按最坏情况估一个，挂上后下一帧再量
  const w = tipEl.value?.offsetWidth ?? 260;
  const h = tipEl.value?.offsetHeight ?? 64;
  let x = px + TIP_PAD;
  let y = py + TIP_PAD;
  if (x + w > vw - 8) x = Math.max(8, px - w - TIP_PAD);
  if (y + h > vh - 8) y = Math.max(8, py - h - TIP_PAD);
  t.x = x;
  t.y = y;
}

/** 开一个新提示：先按鼠标位置摆上去，等 DOM 落地再按真实尺寸挪一次 */
function showTip(e: MouseEvent, body: Omit<TipState, "x" | "y">) {
  const zoom = uiZoom();
  lastPointer = { x: e.clientX, y: e.clientY };
  tipSized = false;
  tip.value = { ...body, x: e.clientX / zoom + TIP_PAD, y: e.clientY / zoom + TIP_PAD };
  void nextTick(() => {
    tipSized = true;
    placeTipNow();
  });
}

/** 鼠标在连线上移动时跟着走 */
function placeTip(e: MouseEvent) {
  if (!tip.value) return;
  lastPointer = { x: e.clientX, y: e.clientY };
  placeTipNow();
  if (!tipSized) {
    void nextTick(() => {
      tipSized = !!tipEl.value;
      placeTipNow();
    });
  }
}

function stroke(node: SVGElement, color = "var(--danger)") {
  node.style.stroke = color;
}

function scheduleDraw() {
  if (raf) cancelAnimationFrame(raf);
  raf = requestAnimationFrame(() => {
    raf = 0;
    drawLinks();
  });
}

let settleTimers: number[] = [];

function clearSettleTimers() {
  for (const id of settleTimers) window.clearTimeout(id);
  settleTimers = [];
}

/**
 * 数据一变就画，但**只画一次不够**：抽屉刚打开时滚动条可能还没出现、字体度量也
 * 可能晚一帧，横条末端的 x 会跟着变，线就指到旁边去了。这里补两帧 + 两个延时重画，
 * 重画只是换掉 SVG（不产生新布局），所以不会抖。
 */
function settleDraws() {
  clearSettleTimers();
  scheduleDraw();
  for (const delay of [120, 400]) {
    settleTimers.push(window.setTimeout(scheduleDraw, delay));
  }
}

function clearSvg() {
  svgEl?.remove();
  svgEl = null;
  parts = [];
  // 节点一换，鼠标底下的旧节点不会再有 mouseleave，提示框就会留在原地飘着
  // （用户看到的就是「悬浮框偏离鼠标」）。重画一律先收掉。
  tip.value = null;
  lastPointer = null;
}

/** 只把命中的连线拉亮，其余压暗 */
function emphasize(hit: (p: Part) => boolean) {
  for (const p of parts) {
    const on = hit(p);
    p.node.setAttribute("opacity", on ? "1" : "0.12");
    if (p.w > 0) {
      p.node.style.strokeWidth = on ? `${p.w + 1.1}` : `${p.w}`;
      stroke(p.node, on ? "var(--danger-text)" : "var(--danger)");
    }
  }
}

/** 恢复默认亮度 */
function resetEmphasis() {
  for (const p of parts) {
    p.node.setAttribute("opacity", String(p.op));
    if (p.w > 0) {
      p.node.style.strokeWidth = `${p.w}`;
      stroke(p.node);
    }
  }
}

/**
 * 按当前聚焦的行重新分配线的亮度：与它相关的那几条冲突拉亮，无关的压暗。
 *
 * 「相关」= 这一对里有一头就是聚焦行（它被谁占住、它占住了谁）。只判行的话，
 * 同一个引出方开往别处的线也会跟着亮，#2 头上的箭头就会被无辜点亮。
 */
function applyFocusEmphasis() {
  const f = focus.value;
  if (f === null) {
    resetEmphasis();
    return;
  }
  const fb = rowIndexOf.value.get(f);
  if (fb === undefined) {
    resetEmphasis();
    return;
  }
  const active = new Set<string>();
  for (const l of links.value) {
    if (l.from === fb || l.to === fb) active.add(pairKey(l.from, l.to));
  }
  emphasize((p) => p.ls.some((k) => active.has(k)));
}

function drawLinks() {
  const board = boardEl.value;
  clearSvg();
  if (!board) return;

  const rowEls = [...board.querySelectorAll<HTMLElement>(".row")];
  if (!rowEls.length || !links.value.length) return;

  // 用 offset* 而不是 getBoundingClientRect：窗口有 zoom / 缩放时 rect 返的是缩放
  // 后的值，而 SVG 的 width/height 与用户坐标用的是布局像素，两者混用会把连线画到
  // 卡片外面去（曾经真的发生过）。offsetTop/offsetWidth 永远是布局像素，跟 SVG 同一套。
  const geo = rowEls.map((el) => {
    const zone = el.querySelector<HTMLElement>(".barzone");
    const bar = el.querySelector<HTMLElement>(".bar");
    const barEnd =
      zone && bar
        ? el.offsetLeft + zone.offsetLeft + bar.offsetLeft + bar.offsetWidth
        : el.offsetLeft + el.offsetWidth;
    return { cy: el.offsetTop + el.offsetHeight / 2, barEnd };
  });

  const bw = board.clientWidth;
  const last = rowEls[rowEls.length - 1];
  const bh = Math.max(board.clientHeight, last.offsetTop + last.offsetHeight);
  if (bw <= 0 || bh <= 0) return;

  const svg = document.createElementNS(NS, "svg");
  svg.setAttribute("width", String(bw));
  svg.setAttribute("height", String(bh));
  svg.setAttribute("class", "links");
  svg.style.position = "absolute";
  svg.style.left = "0";
  svg.style.top = "0";
  svg.style.overflow = "visible";
  svg.style.pointerEvents = "none";

  const defs = document.createElementNS(NS, "defs");
  defs.innerHTML =
    '<marker id="cf-arrow" viewBox="0 0 10 10" refX="9" refY="5" markerWidth="8" markerHeight="8" orient="auto-start-reverse">' +
    '<path d="M 0 0 L 10 5 L 0 10 z" /></marker>';
  const arrow = defs.querySelector("path");
  if (arrow) arrow.style.fill = "var(--danger)";
  svg.appendChild(defs);

  /** 每个「引出方」一根主线：从它横条末端向右进走廊，再上行到最高的目标行 */
  interface Group {
    from: number;
    sx: number;
    sy: number;
    topY: number;
    topRow: number;
    span: number;
    /** 走廊里的起点（目标行横条末端再往右一点） */
    start: number;
    laneX: number;
    branches: { link: BoardLink; tx: number; ty: number }[];
  }
  const groups: Group[] = [];
  for (const link of links.value) {
    let g = groups.find((x) => x.from === link.from);
    if (!g) {
      g = {
        from: link.from,
        sx: geo[link.from].barEnd,
        sy: geo[link.from].cy,
        topY: 0,
        topRow: link.to,
        span: 0,
        start: 0,
        laneX: 0,
        branches: [],
      };
      groups.push(g);
    }
    g.branches.push({
      link,
      tx: geo[link.to].barEnd + 2,
      ty: geo[link.to].cy,
    });
  }
  for (const g of groups) {
    const top = g.branches.reduce((a, b) => (b.ty < a.ty ? b : a));
    g.topY = top.ty;
    g.topRow = top.link.to;
    g.span = g.sy - g.topY;
    g.start = geo[g.topRow].barEnd + LANE_START;
    g.laneX = g.start;
  }

  /** 指向同一行的所有支线共用一根竖线和一根接入线，末端只有一个箭头 */
  const collectors = new Map<
    number,
    { to: number; ty: number; tx: number; laneX: number; from: Group[] }
  >();
  for (const g of groups) {
    for (const b of g.branches) {
      const to = b.link.to;
      let c = collectors.get(to);
      if (!c) {
        c = { to, ty: b.ty, tx: b.tx, laneX: 0, from: [] };
        collectors.set(to, c);
      }
      c.from.push(g);
    }
  }

  // 走廊里的竖线**按目标行**分，不按引出方分：默认画全部行之后，一个目标可能
  // 压着几十行，按引出方分就是几十根竖线挤在 170px 里（压成一坨阴影）；按目标
  // 分则只占一根，其余是各自高度接进来的横线，走廊一下就干净了。
  // 间距按走廊可用宽度均分（下限 3px），保证再多目标也不会挤到同一条 x 上。
  const lanes = [...collectors.values()].sort(
    (a, b) => geo[a.to].barEnd - geo[b.to].barEnd,
  );
  const base = lanes.length ? geo[lanes[0].to].barEnd + LANE_START : 0;
  const gap = Math.max(
    3,
    Math.min(LANE_GAP, lanes.length > 1 ? (bw - 12 - base) / lanes.length : LANE_GAP),
  );
  let cursor = 0;
  for (const c of lanes) {
    const x = Math.max(geo[c.to].barEnd + LANE_START, cursor);
    c.laneX = Math.min(x, bw - 8);
    cursor = c.laneX + gap;
  }
  // 每条主线沿用它的目标行那根竖线
  for (const g of groups) {
    const c = collectors.get(g.topRow);
    if (c) g.laneX = c.laneX;
  }

  /** 接入线最下面那个引出方：它的横线直接拐成竖线，拐角要画圆 */
  const bottomOf = (c: { from: Group[] }) =>
    c.from.reduce((a, b) => (b.sy > a.sy ? b : a));
  const cornerR = (c: { ty: number; from: Group[] }) =>
    Math.max(4, Math.min(12, (Math.max(c.ty, ...c.from.map((g) => g.sy)) - c.ty) / 2));
  /** 这些引出方的横线要提前收一点，把拐角让给接入线的圆弧 */
  const cornerPulls = new Map<number, number>();
  for (const c of collectors.values()) {
    const bottom = bottomOf(c);
    if (Math.abs(bottom.laneX - c.laneX) < 0.5) cornerPulls.set(bottom.from, cornerR(c));
  }

  const addLink = (node: SVGElement, w: number, op: number, ls: string[]) => {
    svg.appendChild(node);
    parts.push({ node, w, op, ls });
    return node;
  };

  const hideTip = () => {
    // 悬停结束时回到「聚焦态」的亮度，而不是全亮：正在聚焦某行时，
    // 无关的线本来就该压着。
    if (focus.value !== null) applyFocusEmphasis();
    else resetEmphasis();
    tip.value = null;
  };

  /* ① 主线：从横条末端一条横线走进走廊，停在车道上；竖线和拐弯由 ② 画。
        同一个引出方可能同时跟好几个目标撞（#9 的材质被 #2 占、模型被 #7 占），
        横线要一路穿过它用到的每根车道，所以按车道**切段**画：每段只记它还没走完
        的那几对。焦点在 #7 时，#9 那条横线亮到 #7 的车道为止，伸向 #2 的后半截
        连同 #2 头上的箭头一起压暗——以前整根记成「#9 的线」，就会一起亮。 */
  for (const g of groups) {
    const pull = cornerPulls.get(g.from) ?? 0;
    const laneXOf = (to: number) => collectors.get(to)?.laneX ?? g.laneX;
    /** 这条横线要经过的车道（升序），至少包含它最上面那个目标的车道 */
    const stops = [
      ...new Set([g.laneX, ...g.branches.map((b) => laneXOf(b.link.to))]),
    ]
      .filter((x) => x > g.sx + 0.5)
      .sort((a, b) => a - b);
    if (!stops.length) stops.push(g.laneX);
    const xs = [g.sx, ...stops];
    for (let i = 0; i < xs.length - 1; i++) {
      const x1 = xs[i + 1];
      const last = i === xs.length - 2;
      // 最后一段要提前收一点，把拐角让给 ② 的圆弧
      const x2 = last ? x1 - pull : x1;
      if (x2 - xs[i] < 0.5) continue;
      // 一段横线服务于「车道在它右端（含）的所有目标」：越往右，还在车上的越少
      const ls = g.branches
        .filter((b) => laneXOf(b.link.to) >= x1 - 0.5)
        .map((b) => pairKey(g.from, b.link.to));
      const d = `M ${xs[i]} ${g.sy} L ${x2} ${g.sy}`;
      const spine = document.createElementNS(NS, "path");
      spine.setAttribute("d", d);
      spine.setAttribute("fill", "none");
      spine.setAttribute("stroke-dasharray", "6 4");
      spine.setAttribute("opacity", "0.95");
      stroke(spine);
      spine.style.strokeWidth = "2";
      spine.style.pointerEvents = "none";
      addLink(spine, 2, 0.95, ls);
    }

    const hit = document.createElementNS(NS, "path");
    hit.setAttribute("d", `M ${g.sx} ${g.sy} L ${stops[stops.length - 1]} ${g.sy}`);
    hit.setAttribute("fill", "none");
    hit.setAttribute("stroke", "transparent");
    hit.setAttribute("stroke-width", "12");
    hit.style.pointerEvents = "stroke";
    hit.style.cursor = "pointer";
    hit.addEventListener("mouseenter", (e) => {
      const mine = new Set(g.branches.map((b) => pairKey(g.from, b.link.to)));
      const targets = new Set(g.branches.map((b) => b.link.to));
      emphasize(
        (p) =>
          p.ls.some(
            (k) => mine.has(k) || targets.has(Number(k.split(":")[1])),
          ),
      );
      const row = boardRows.value[g.from];
      // 一处「冲突」是一对 MOD，但一对 MOD 之间常常撞了好几条路径（同一套材质、
      // 同一张原版资源）。标题按**这一行一共丢了多少条路径**说——那才是「我装它
      // 有没有用」的数字；画在图上的那一条线只占其中一部分，差别在脚注里说明。
      const total = g.branches.reduce((n, b) => n + b.link.count, 0);
      const lostAll = row?.lost ?? total;
      const items: TipItem[] = [];
      for (const b of g.branches) {
        const to = boardRows.value[b.link.to];
        // 先给出「这组路径归谁」，路径列在它下面：以前把「→ #1…（4 条）」挂在
        // 第一条路径后面，看着像只有那一条路径归 #1。
        items.push({
          kind: "group",
          path: `被 #${to?.rank ?? "?"} ${to?.title ?? ""} 占住（${b.link.count} 条）`,
          text: "",
        });
        if (!b.link.samples.length) {
          items.push({ path: "（这份报告没留下路径样例）", text: "" });
          continue;
        }
        // 全部列出：只给 3 条 + 「还有 1 条」时，用户会以为剩下那条是另一回事
        for (const p of b.link.samples) items.push({ path: p, text: "" });
        if (b.link.count > b.link.samples.length) {
          items.push({
            path:
              `… 另有 ${b.link.count - b.link.samples.length} 条没列出` +
              `（一份报告里每条冲突最多记 ${b.link.samples.length} 条样例）`,
            text: "",
          });
        }
      }
      showTip(e as MouseEvent, {
        title: `#${row?.rank ?? "?"} ${row?.title ?? ""}`,
        sub: `${lostAll} 条包内路径被更早加载的 MOD 占住，下面按「被谁拿走」分组`,
        items,
        foot:
          `同一路径只能装一份：这 ${lostAll} 条生效的都是上面那些 MOD 的版本，` +
          `本行自带的同名文件不会被游戏加载。`,
      });
    });
    hit.addEventListener("mousemove", (e) => placeTip(e as MouseEvent));
    hit.addEventListener("mouseleave", hideTip);
    svg.appendChild(hit);
  }

  /* ② 接入线：目标行自己的车道上，一根竖线（几个引出方共用）+ 一个圆角 + 一小段横线，
        末端就是箭头。
        以前拆成「竖线」「横线」「箭头」三条路径叠着画，拐角处两份描边互相压着：
        看着有毛边，还会在竖线尽头多出一小截。 */
  for (const c of collectors.values()) {
    const needY = Math.max(c.ty, ...c.from.map((g) => g.sy));
    const rr = cornerR(c);
    const bottom = bottomOf(c);
    // 最下面那个引出方就在这根车道上：它的横线直接拐上来，拐角画圆
    const rounded = Math.abs(bottom.laneX - c.laneX) < 0.5;

    const dFull = rounded
      ? `M ${c.laneX - rr} ${needY} Q ${c.laneX} ${needY} ${c.laneX} ${needY - rr}` +
        ` L ${c.laneX} ${c.ty + rr} Q ${c.laneX} ${c.ty} ${c.laneX - rr} ${c.ty} L ${c.tx} ${c.ty}`
      : `M ${c.laneX} ${needY} L ${c.laneX} ${c.ty + rr} Q ${c.laneX} ${c.ty} ${
          c.laneX - rr
        } ${c.ty} L ${c.tx} ${c.ty}`;

    /* 竖线按「接进来的位置」分段画，每段只承载它下面那些引出方。
       整根画成一条时，聚焦 #9 会让只属于 #10 的那一小段（连同它的拐角）跟着变亮——
       看着就是一截亮线头挂在一条淡线旁边，像多出来的。分段之后亮度从交汇点开始变，
       和「这一段是谁的」对得上。 */
    const joints = [...new Set(c.from.map((g) => g.sy))]
      .filter((y) => y > c.ty + 0.5)
      .sort((a, b) => b - a); // 从下往上

    for (let i = 0; i < joints.length; i++) {
      const lower = joints[i];
      const upper = i + 1 < joints.length ? joints[i + 1] : c.ty;
      const isBottom = i === 0;
      const isTop = i === joints.length - 1;
      // 这一段承载「接在它下方（含）的所有引出方」：越往上，共用它的行越多
      const ls = [
        ...new Set(
          c.from
            .filter((g) => g.sy >= lower - 0.5)
            .map((g) => pairKey(g.from, c.to)),
        ),
      ];
      // 圆角不能超过这一段自身的长度，否则会拐出这一段的范围
      const rrB = isBottom && rounded ? Math.min(rr, Math.max(2, (lower - upper) / 2)) : 0;
      const rrT = isTop ? Math.min(rr, Math.max(2, (lower - c.ty) / 2)) : 0;

      let d = rrB
        ? `M ${c.laneX - rrB} ${lower} Q ${c.laneX} ${lower} ${c.laneX} ${lower - rrB} L ${c.laneX} ${upper}`
        : `M ${c.laneX} ${lower} L ${c.laneX} ${upper}`;
      if (isTop) {
        d = rrB
          ? `M ${c.laneX - rrB} ${lower} Q ${c.laneX} ${lower} ${c.laneX} ${lower - rrB}`
          : `M ${c.laneX} ${lower}`;
        d +=
          ` L ${c.laneX} ${c.ty + rrT} Q ${c.laneX} ${c.ty} ${c.laneX - rrT} ${c.ty}` +
          ` L ${c.tx} ${c.ty}`;
      }

      const line = document.createElementNS(NS, "path");
      line.setAttribute("d", d);
      line.setAttribute("fill", "none");
      line.setAttribute("stroke-dasharray", "6 4");
      if (isTop) line.setAttribute("marker-end", "url(#cf-arrow)");
      line.setAttribute("opacity", "0.95");
      stroke(line);
      line.style.strokeWidth = "2.2";
      line.style.pointerEvents = "none";
      // 只有最上面那段接着箭头，才记「指向哪一行」；下面的段只属于它的引出方
      addLink(line, 2.2, 0.95, ls);
    }

    // 每个引出方接进来的位置点一个圆点：横线穿过竖线时，不点看着就是两条不相干的线。
    // 最下面那个是圆角拐弯，不需要点。
    for (const g of c.from) {
      if (g.sy <= c.ty + 0.5) continue;
      if (rounded && g === bottom) continue;
      const dot = document.createElementNS(NS, "circle");
      dot.setAttribute("cx", String(c.laneX));
      dot.setAttribute("cy", String(g.sy));
      dot.setAttribute("r", "2.4");
      dot.setAttribute("opacity", "0.95");
      dot.style.fill = "var(--danger)";
      addLink(dot, -1, 0.95, [pairKey(g.from, c.to)]);
    }

    const hit = document.createElementNS(NS, "path");
    hit.setAttribute("d", dFull);
    hit.setAttribute("fill", "none");
    hit.setAttribute("stroke", "transparent");
    hit.setAttribute("stroke-width", "14");
    hit.style.pointerEvents = "stroke";
    hit.style.cursor = "pointer";
    hit.addEventListener("mouseenter", (e) => {
      emphasize((p) =>
        p.ls.some(
          (k) =>
            Number(k.split(":")[1]) === c.to ||
            c.from.some((g) => Number(k.split(":")[0]) === g.from),
        ),
      );
      const row = boardRows.value[c.to];
      const items: TipItem[] = [];
      let sum = 0;
      for (const g of c.from) {
        const b = g.branches.find((x) => x.link.to === c.to);
        if (!b) continue;
        sum += b.link.count;
        const from = boardRows.value[g.from];
        items.push({
          kind: "group",
          path: `来自 #${from?.rank ?? "?"} ${from?.title ?? ""} 的 ${b.link.count} 条`,
          text: "",
        });
        if (!b.link.samples.length) {
          items.push({ path: "（这份报告没留下路径样例）", text: "" });
          continue;
        }
        for (const p of b.link.samples) items.push({ path: p, text: "" });
        if (b.link.count > b.link.samples.length) {
          items.push({
            path:
              `… 另有 ${b.link.count - b.link.samples.length} 条没列出` +
              `（一份报告里每条冲突最多记 ${b.link.samples.length} 条样例）`,
            text: "",
          });
        }
      }
      showTip(e as MouseEvent, {
        title: `#${row?.rank ?? "?"} ${row?.title ?? ""}`,
        sub: `它最先加载，所以后面 ${c.from.length} 个 MOD 的 ${sum} 条同名路径都被它占住`,
        items,
        foot: `以最先加载的 #${row?.rank ?? "?"} 为准：上面这些行自带的同名文件都会被它盖住，不生效。`,
      });
    });
    hit.addEventListener("mousemove", (e) => placeTip(e as MouseEvent));
    hit.addEventListener("mouseleave", hideTip);
    svg.appendChild(hit);
  }

  board.appendChild(svg);
  svgEl = svg;
  // 重画后线是默认亮度，聚焦态要重新贴上去（否则聚焦的那几行线也变暗了）
  if (focus.value !== null) applyFocusEmphasis();
}

watch(boardEl, (el) => {
  ro?.disconnect();
  ro = null;
  if (!el) return;
  ro = new ResizeObserver(() => scheduleDraw());
  ro.observe(el);
});

// 行集合、连线、抽屉可见性任何一样变了都重画：DOM 尺寸只有渲染完才拿得到
watch(
  [boardRows, links, visible, running],
  () => {
    if (!visible.value) {
      clearSvg();
      clearSettleTimers();
      tip.value = null;
      return;
    }
    settleDraws();
  },
  { immediate: true },
);

onBeforeUnmount(() => {
  ro?.disconnect();
  clearSettleTimers();
  clearSvg();
  if (raf) cancelAnimationFrame(raf);
});

function focusRow(idx: number) {
  focus.value = focus.value === idx ? null : idx;
}

// 聚焦只改「线的明暗 + 行的压暗」，不改行集合，所以这里不用重画
watch(focus, () => {
  void nextTick(() => applyFocusEmphasis());
});

watch(visible, (on) => {
  if (!on) {
    focus.value = null;
    tip.value = null;
  }
});
</script>

<template>
  <Teleport to="body">
    <Transition name="win">
    <div v-if="visible" class="overlay" @click.self="close">
      <section class="win" role="dialog" aria-modal="true" aria-label="路径冲突检测">
        <header class="head">
          <div class="head-main">
            <h2 class="title">
              <Icon name="conflict" :size="16" class="title-icon" />
              路径冲突检测
              <span class="tag">先加载优先</span>
            </h2>
            <p class="sub">{{ scopeLabel || "按加载顺序检查各 MOD 的包内路径" }}</p>
          </div>
          <div class="head-actions">
            <div v-if="report && !running" class="seg" role="group" aria-label="关系图显示范围">
              <button
                class="seg-btn"
                :class="{ on: !showAll }"
                :aria-pressed="!showAll"
                title="只画参与冲突的 MOD"
                @click="setShowAll(false)"
              >
                只看冲突相关
              </button>
              <button
                class="seg-btn"
                :class="{ on: showAll }"
                :aria-pressed="showAll"
                title="把这次检测的每个 MOD 都列出来，没冲突的也列"
                @click="setShowAll(true)"
              >
                显示所有 MOD
              </button>
            </div>
            <button v-if="running" class="btn btn-sm" :disabled="job?.cancelling" @click="cancel">
              {{ job?.cancelling ? "正在停止…" : "停止" }}
            </button>
            <button v-else class="btn btn-sm" @click="again">
              <Icon name="refresh" :size="13" />
              重新检测
            </button>
            <button class="icon-btn" title="关闭" @click="close">
              <Icon name="x" :size="15" />
            </button>
          </div>
        </header>

        <div class="body" @scroll.passive="tip = null">
          <!-- 进度 -->
          <section v-if="running" class="card progress-card">
            <div class="progress-top">
              <span class="phase">
                {{
                  job?.phase === "comparing"
                    ? "比对冲突"
                    : !job?.total
                      ? "清点 MOD"
                      : "读取包内路径"
                }}
              </span>
              <span class="count">{{ job?.done ?? 0 }} / {{ job?.total ?? 0 }}</span>
            </div>
            <div class="track">
              <i class="track-fill" :style="{ width: `${job?.percent ?? 0}%` }" />
            </div>
            <p class="progress-msg">{{ job?.message }}</p>
            <!-- 清点阶段要先把库扫一遍（几千个包十几秒到几十秒），这期间停止只能排队 -->
            <p v-if="!job?.total && job?.phase !== 'comparing'" class="progress-hint">
              正在按加载顺序清点要检测的 MOD，扫完才会开始逐个读包内路径；这一步停不下来，点「停止」会在清点结束后生效
            </p>
            <p v-if="(job?.indexed ?? 0) > 0" class="progress-hint">
              已现读 {{ job?.indexed }} 个包的目录树（首次检测会慢一些，结果写进库内路径索引，下次直接命中）
            </p>
          </section>

          <template v-if="report && !running">
            <!-- KPI -->
            <div class="kpis">
              <div class="kpi">
                <b>{{ report.mods.length }}</b>
                <span>参与检测</span>
              </div>
              <div class="kpi">
                <b>{{ report.uniquePaths.toLocaleString() }}</b>
                <span>包内路径</span>
              </div>
              <div class="kpi" :class="{ hot: report.conflictPaths > 0 }">
                <b>{{ report.conflictPaths.toLocaleString() }}</b>
                <span>被覆盖路径</span>
              </div>
              <div class="kpi" :class="{ warn: report.conflictedMods > 0 }">
                <b>{{ report.conflictedMods }}</b>
                <span>受影响 MOD</span>
              </div>
            </div>

            <p class="meta-line">
              用时 {{ (report.elapsedMs / 1000).toFixed(1) }}s
              <template v-if="job?.indexed"> · 现读 {{ job.indexed }} 个包的路径</template>
              <template v-if="report.duplicateEntries">
                · 另有 {{ report.duplicateEntries.toLocaleString() }} 条路径内容相同（无影响）
              </template>
              <template v-if="report.noIndex">
                · {{ report.noIndex }} 个 MOD 读不到包内路径（未参与判定）
              </template>
              <template v-if="report.pairsTruncated"> · 冲突对过多，只统计了前 200 组</template>
            </p>

            <!-- 无冲突：切到「显示所有 MOD」时这卡片让位给下面的关系图 -->
            <div v-if="!hasConflict && !showAll" class="clean card">
              <div class="clean-icon"><Icon name="check" :size="26" /></div>
              <h3>没有发现路径冲突</h3>
              <p class="muted">
                这些 MOD 带的包内路径互不重叠，谁也不会盖住谁。之后装了新 MOD 可以再点「重新检测」。
              </p>
            </div>

            <template v-if="hasConflict || showAll">
              <!-- 关系图 -->
              <section class="card board-card">
                <div class="card-head">
                  <h3>文件冲突关系图</h3>
                  <div class="legend">
                    <span class="legend-item"><i class="chip solid" />有效（权威）</span>
                    <span class="legend-item"><i class="chip dead" />无效（被覆盖）</span>
                    <span v-if="showAll" class="legend-item"><i class="chip plain" />无冲突</span>
                    <span class="legend-item"><i class="chip line" />冲突主线</span>
                  </div>
                </div>
                <p class="card-hint">
                  <template v-if="hasConflict">
                    横条越长、排得越靠前，权威性越高：后面行中的包内路径与前面行冲突时，判定为无效。<br />
                    每一行引出一根主线进右侧走廊，再按「被谁占住」分叉：这一行的路径被几个更早的
                    MOD 分别占住，就往那几行各指一根箭头（材质的归 #2、模型的归 #7 是两回事）。
                    多根线指向同一行时，在末端汇聚成一个箭头。<br />
                    点一行＝高亮它相关的冲突：<b>所有行都还在</b>，无关的行只是变淡，图上方那行字写清它和谁冲突。悬浮连线看冲突的文件路径。<br />
                    左边有彩色竖条、名字下面挂了色片的是<b>同一个合集</b>（同合集同色，<code class="mono">3/4</code>
                    是它在合集里的位置）——合集内部的覆盖多半是作者分包，判断时得连着一起看。
                  </template>
                  <template v-else>
                    这轮没有冲突，下面按加载顺序把 {{ report.mods.length }} 个 MOD
                    全列出来，横条上写着它带的包内路径数量。左边同色的竖条表示这几个
                    MOD 同属一个合集。
                  </template>
                </p>

                <!-- 聚焦结论：点一行后，这里直接说清它和谁冲突（不靠压暗别的行来表达） -->
                <div v-if="focusInfo" class="focus-strip">
                  <Icon name="info" :size="13" class="focus-icon" />
                  <div class="focus-text">
                    <b>#{{ focusInfo.rank }} {{ focusInfo.title }}</b>
                    <template v-if="focusInfo.coveredByCount">
                      被更早加载的 {{ focusInfo.coveredByText }} 占住 {{ focusInfo.coveredPaths }} 条路径
                      （{{ focusInfo.coveredByCount }} 个 MOD）
                    </template>
                    <template v-else>没有更早加载的 MOD 跟它抢路径</template>
                    <template v-if="focusInfo.coversCount">
                      · 它盖住 {{ focusInfo.coversText }} 共 {{ focusInfo.coverPaths }} 条
                    </template>
                  </div>
                  <button class="link-btn" @click="focus = null">清除聚焦</button>
                </div>

                <div ref="boardEl" class="board" @mouseleave="tip = null">
                  <div
                    v-for="row in boardRows"
                    :key="row.idx"
                    class="row"
                    :class="{
                      focused: focus === row.idx,
                      related:
                        relatedIdxs !== null &&
                        relatedIdxs.has(row.idx) &&
                        focus !== row.idx,
                      dim: relatedIdxs !== null && !relatedIdxs.has(row.idx),
                    }"
                    @click="focusRow(row.idx)"
                  >
                    <!-- 合集色轨：同色的行属于同一个合集，隔着几行也认得出 -->
                    <i
                      class="rail"
                      :class="{ on: !!row.groupId }"
                      :style="row.groupId ? { background: groupColor(row.hue) } : undefined"
                      :title="row.groupId ? `合集《${row.groupName}》第 ${row.groupPos}/${row.groupSize} 个` : ''"
                    />
                    <div class="ord" :class="{ dead: row.invalid, nc: row.clean }">#{{ row.rank }}</div>
                    <div class="src" :title="row.title">
                      {{ clip(row.title, 26) }}
                      <small
                        v-if="row.groupId"
                        class="gchip"
                        :style="{
                          color: groupColor(row.hue, 38),
                          borderColor: groupColor(row.hue, 68),
                        }"
                      >
                        <span class="gname">{{ row.groupName }}</span>
                        <span v-if="row.groupSize > 1" class="gpos">{{ row.groupPos }}/{{ row.groupSize }}</span>
                      </small>
                      <small>{{ row.note }}</small>
                    </div>
                    <div class="barzone">
                      <div
                        class="bar"
                        :class="row.invalid ? 'dead' : row.clean ? 'plain' : 'alive'"
                        :style="{ width: `${row.width}%` }"
                        :title="
                          row.clean
                            ? '这个 MOD 的包内路径没被谁盖住、也没盖住谁'
                            : row.paths.join('\n')
                        "
                      >
                        <span class="paths">
                          {{ row.paths.join(" · ") || (row.clean ? "无冲突路径" : "") }}
                        </span>
                        <span v-if="row.invalid" class="badge">无效</span>
                      </div>
                    </div>
                  </div>
                  <p v-if="!boardRows.length" class="board-empty">
                    这轮没有画出任何行：冲突对都被截断或读取失败。
                  </p>
                </div>

                <p v-if="truncatedRows > 0 || hiddenRows > 0" class="graph-more">
                  <template v-if="truncatedRows > 0">
                    图中列了 {{ boardRows.length }} 行；另外还有 {{ truncatedRows }} 个 MOD
                    因行数上限（{{ MAX_ROWS }} 行）没画入。
                  </template>
                  <template v-else>
                    图中列了 {{ boardRows.length }} 行；另外还有
                    {{ hiddenRows }} 个 MOD 的路径被覆盖，因行数过多未画入（上限
                    {{ MAX_ROWS }} 行）。
                  </template>
                </p>
              </section>

              <!-- 目录热度 -->
              <section v-if="report.dirs.length" class="card">
                <div class="card-head">
                  <h3>撞在哪些目录</h3>
                  <span class="card-note">按路径前缀聚合</span>
                </div>
                <ul class="dirs">
                  <li v-for="dir in report.dirs" :key="dir.dir" class="dir-row">
                    <code class="dir-name">{{ dir.dir }}</code>
                    <span class="dir-track">
                      <i
                        class="dir-fill"
                        :style="{
                          width: `${Math.max(
                            3,
                            (dir.count / (report.dirs[0]?.count || 1)) * 100,
                          )}%`,
                        }"
                      />
                    </span>
                    <span class="dir-count">{{ dir.count }}</span>
                  </li>
                </ul>
              </section>

              <!-- 其他信息 -->
              <section v-if="report.missingFiles.length || report.notes.length" class="card notes">
                <p v-for="file in report.missingFiles" :key="file" class="note-line">
                  要检测的 <code>{{ file }}</code> 在这个库找不到，已跳过
                </p>
                <p v-for="note in report.notes" :key="note" class="note-line">{{ note }}</p>
              </section>
            </template>
          </template>

          <!-- 还没跑过 / 中途停了 -->
          <div v-if="!report && !running" class="empty card">
            <div class="empty-icon">
              <Icon :name="job?.status === 'canceled' ? 'x' : 'layers'" :size="26" />
            </div>
            <h3>{{ job?.status === "canceled" ? "已取消" : "还没有检测结果" }}</h3>
            <p class="muted">
              {{
                job?.status === "canceled"
                  ? job.message
                  : "检测会读取每个 MOD 的包内路径清单（带 CRC），按加载顺序找同名且内容不同的路径。"
              }}
            </p>
            <button class="btn btn-primary" @click="again">开始检测</button>
          </div>
        </div>
      </section>
    </div>
    </Transition>
  </Teleport>

  <!--
    悬浮提示单独 Teleport：不能留在 `.overlay` 里 —— 它带 `backdrop-filter`，
    那会让 fixed 子元素以它为定位基准（只要哪天 overlay 有了位移/缩放，提示框就
    整体跟着偏）。放在 body 下、以视口为基准最稳。
  -->
  <Teleport to="body">
    <div
      v-if="tip && visible"
      ref="tipEl"
      class="cf-tip"
      :style="{ left: `${tip.x}px`, top: `${tip.y}px` }"
    >
      <div class="tip-title">{{ tip.title }}</div>
      <div v-if="tip.sub" class="tip-sub">{{ tip.sub }}</div>
      <div
        v-for="(item, i) in tip.items"
        :key="i"
        class="tip-item"
        :class="{ 'is-group': item.kind === 'group' }"
      >
        <span v-if="item.kind === 'group'" class="tip-group">{{ item.path }}</span>
        <code v-else>{{ item.path }}</code>
        <span v-if="item.text" class="tip-row">{{ item.text }}</span>
      </div>
      <div v-if="tip.foot" class="tip-foot">{{ tip.foot }}</div>
    </div>
  </Teleport>
</template>

<style scoped>
/*
 * 进出场：这扇是「应用内全屏」窗口（height: 100%，四周只留 8px），不能套对话框
 * 那套 translateY(6px) + scale(.97)——整块缩 3% 会让人以为整个应用在缩放。
 * 沿用原本克制的 scale(.99)，退场比进场快。
 */
.win-enter-active {
  transition: opacity 0.16s ease;
}
.win-leave-active {
  transition: opacity 0.12s ease;
  pointer-events: none;
}
.win-enter-from,
.win-leave-to {
  opacity: 0;
}
.win-enter-active .win {
  transition: transform 0.18s cubic-bezier(0.2, 0.8, 0.3, 1);
}
.win-leave-active .win {
  transition: transform 0.12s cubic-bezier(0.4, 0, 1, 1);
}
.win-enter-from .win,
.win-leave-to .win {
  transform: scale(0.99);
}

@media (prefers-reduced-motion: reduce) {
  .win-enter-active,
  .win-leave-active,
  .win-enter-active .win,
  .win-leave-active .win {
    transition-duration: 0.01ms;
  }
}

.overlay {
  position: fixed;
  inset: 0;
  /* 层级：MOD 详情抽屉 60 < 清单对话框 70 < 应用进度 74 < 本窗口 76 < Toast 80。
     要高于清单对话框：清单里点「冲突检测」时它是盖在那个对话框上面打开的。 */
  z-index: 76;
  background: var(--overlay);
  backdrop-filter: blur(2px);
  display: flex;
  align-items: center;
  justify-content: center;
  /* 应用内全屏：四周只留一圈边，看起来是一扇盖住整个应用的窗口 */
  padding: 8px;
}

.win {
  width: min(1560px, 100%);
  height: 100%;
  min-height: 0;
  display: flex;
  flex-direction: column;
  overflow: hidden;
  background: var(--drawer-bg);
  border: 1px solid var(--border-strong);
  border-radius: 12px;
  box-shadow: var(--shadow-lg);
}

.head {
  display: flex;
  align-items: flex-start;
  justify-content: space-between;
  gap: 12px;
  padding: 16px 20px 12px;
  border-bottom: 1px solid var(--border);
}

.title {
  display: flex;
  align-items: center;
  gap: 7px;
  font-size: 15px;
  font-weight: 650;
  color: var(--text);
}

.title-icon {
  color: var(--danger-text);
}

.tag {
  margin-left: 2px;
  padding: 1px 6px;
  border-radius: 5px;
  border: 1px solid var(--border);
  background: var(--panel-2);
  font-size: 10.5px;
  font-weight: 500;
  color: var(--text-3);
}

.sub {
  margin-top: 5px;
  font-size: 11.5px;
  color: var(--text-3);
}

.head-actions {
  display: flex;
  align-items: center;
  gap: 8px;
}

/* 显示范围切换：两段式，和「重新检测」并排 */
.seg {
  display: inline-flex;
  padding: 2px;
  border-radius: 7px;
  border: 1px solid var(--border);
  background: var(--panel-2);
}

.seg-btn {
  height: 22px;
  padding: 0 9px;
  border: 0;
  border-radius: 5px;
  background: transparent;
  color: var(--text-3);
  font-size: 11px;
  cursor: pointer;
  white-space: nowrap;
}

.seg-btn:hover {
  color: var(--text);
}

.seg-btn.on {
  background: var(--panel);
  color: var(--text);
  font-weight: 600;
  box-shadow: 0 1px 3px rgba(0, 0, 0, 0.1);
}

.icon-btn {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  width: 26px;
  height: 26px;
  border-radius: 6px;
  border: 1px solid transparent;
  background: transparent;
  color: var(--text-3);
  cursor: pointer;
}

.icon-btn:hover {
  background: var(--hover);
  color: var(--text);
}

.body {
  flex: 1;
  min-height: 0;
  overflow-y: auto;
  padding: 14px 20px 28px;
}

.card {
  margin-bottom: 12px;
  padding: 14px 16px;
  border-radius: 10px;
  border: 1px solid var(--border);
  background: var(--panel);
}

.card-head {
  display: flex;
  align-items: baseline;
  justify-content: space-between;
  gap: 10px;
  margin-bottom: 4px;
}

.card h3 {
  font-size: 12.5px;
  font-weight: 650;
  color: var(--text);
}

.card-hint,
.card-note {
  font-size: 10.5px;
  color: var(--text-3);
}

.card-hint {
  margin-bottom: 10px;
  line-height: 1.75;
}

.card-hint b {
  color: var(--text-2);
}

/* 聚焦结论条 */
.focus-strip {
  display: flex;
  align-items: flex-start;
  gap: 8px;
  margin-bottom: 10px;
  padding: 7px 10px;
  border-radius: 8px;
  border: 1px solid var(--border);
  background: var(--panel-2);
  font-size: 11px;
  line-height: 1.65;
  color: var(--text-2);
}

.focus-icon {
  margin-top: 2px;
  color: var(--info-text);
}

.focus-text {
  flex: 1;
  min-width: 0;
}

.focus-text b {
  color: var(--text);
  font-weight: 650;
  margin-right: 4px;
}

.focus-strip .link-btn {
  flex: 0 0 auto;
  margin-top: 1px;
  white-space: nowrap;
}

/* KPI */
.kpis {
  display: grid;
  grid-template-columns: repeat(4, 1fr);
  gap: 8px;
  margin-bottom: 8px;
}

.kpi {
  padding: 9px 10px;
  border-radius: 9px;
  border: 1px solid var(--border);
  background: var(--panel-2);
}

.kpi b {
  display: block;
  font-size: 17px;
  font-weight: 650;
  color: var(--text);
  font-variant-numeric: tabular-nums;
}

.kpi span {
  display: block;
  margin-top: 2px;
  font-size: 10.5px;
  color: var(--text-3);
}

.kpi.hot {
  border-color: var(--danger-line);
  background: var(--danger-soft);
}

.kpi.hot b {
  color: var(--danger-text);
}

.kpi.warn {
  border-color: var(--warn-line);
  background: var(--warn-soft);
}

.kpi.warn b {
  color: var(--warn-text);
}

.meta-line {
  margin: 0 0 12px 2px;
  font-size: 10.5px;
  color: var(--text-3);
}

/* 进度 */
.progress-card {
  border-color: var(--info-line);
}

.progress-top {
  display: flex;
  justify-content: space-between;
  margin-bottom: 8px;
  font-size: 11.5px;
  color: var(--text-2);
}

.phase {
  font-weight: 600;
}

.count {
  font-variant-numeric: tabular-nums;
  color: var(--text-3);
}

.track {
  height: 6px;
  border-radius: 999px;
  background: var(--fill);
  overflow: hidden;
}

.track-fill {
  display: block;
  height: 100%;
  border-radius: inherit;
  background: var(--accent-grad);
  transition: width 0.25s ease;
}

.progress-msg {
  margin-top: 8px;
  font-size: 11px;
  color: var(--text-2);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.progress-hint {
  margin-top: 4px;
  font-size: 10.5px;
  color: var(--text-3);
}

/* 图例 */
.legend {
  display: flex;
  align-items: center;
  gap: 14px;
  font-size: 10.5px;
  color: var(--text-3);
}

.legend-item {
  display: inline-flex;
  align-items: center;
  gap: 5px;
}

.chip {
  width: 18px;
  height: 10px;
  border-radius: 3px;
  display: inline-block;
}

.chip.solid {
  background: linear-gradient(90deg, var(--danger), var(--danger-text));
}

.chip.dead {
  background: repeating-linear-gradient(
    45deg,
    var(--danger-soft),
    var(--danger-soft) 4px,
    transparent 4px,
    transparent 8px
  );
  border: 1px dashed var(--danger-line);
}

.chip.plain {
  background: var(--panel-2);
  border: 1px solid var(--border-strong);
}

.chip.line {
  height: 2px;
  width: 18px;
  border-radius: 0;
  background: var(--danger);
  position: relative;
}

.chip.line::after {
  content: "";
  position: absolute;
  right: -1px;
  top: -3px;
  border-left: 6px solid var(--danger);
  border-top: 4px solid transparent;
  border-bottom: 4px solid transparent;
}

.link-btn {
  padding: 0;
  border: none;
  background: none;
  color: var(--info-text);
  font-size: 10.5px;
  cursor: pointer;
}

/* 关系图本体 */
.board {
  position: relative;
  /* 右侧走廊：给连线留出折返的空间。太宽横条就短，路径文字看不全，170 是折中 */
  padding-right: 170px;
}

.row {
  display: flex;
  align-items: center;
  gap: 12px;
  padding: 6px 0;
  position: relative;
  cursor: pointer;
}

/*
 * 无关的行不是「藏起来」：文字照旧能读，只是横条退到后面去。
 * 之前整行压到 0.35，看着就像只剩它和它的上下家，用户以为数据没了。
 */
.row.dim .bar {
  opacity: 0.4;
}

.row.dim .src {
  color: var(--text-3);
}

.row.related .src {
  color: var(--text);
}

.row.related .bar {
  box-shadow: 0 0 0 1.5px var(--accent-ring);
}

.row.focused .src {
  color: var(--text);
  font-weight: 650;
}

.row.focused .bar {
  box-shadow: 0 0 0 2px var(--accent-ring);
}

.ord {
  flex: 0 0 38px;
  font-family: var(--mono, Consolas, Menlo, monospace);
  font-size: 12px;
  font-weight: 600;
  color: var(--danger-text);
  letter-spacing: 0.03em;
}

.ord.dead {
  color: var(--text-3);
}

/* 没参与冲突的行：序号也退成次要色，别跟「被覆盖」的红混在一起。
   类名别叫 `clean` —— 本组件里 `.clean` 是「没有冲突」那张空状态卡片，会把
   序号格塞上 28px 内边距，整行横条跟着右移 20px（这个坑踩过一次）。 */
.ord.nc {
  color: var(--text-3);
  font-weight: 500;
}

/* 合集色轨：3px，行内拉满高度，相邻两行看着就是一条竖线 */
.rail {
  flex: 0 0 3px;
  align-self: stretch;
  /* 行的 padding 是 6px，色轨上下各多探 6px，相邻两行才能接成一条线。
     圆角必须去掉：2px 圆角会让每条的两端收进去，连起来看着像虚线。 */
  margin: -6px 0;
  background: transparent;
}

.src {
  flex: 0 0 186px;
  font-size: 12px;
  color: var(--text-2);
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}

.src small {
  display: block;
  margin-top: 1px;
  font-size: 10px;
  color: var(--text-3);
}

/* 合集标签：色相跟着左边色轨，写着「名字 3/4」（合集里的第几个） */
.src .gchip {
  display: flex;
  align-items: center;
  gap: 4px;
  max-width: 100%;
  margin-top: 3px;
  padding: 0 5px;
  border: 1px solid var(--border);
  border-radius: 4px;
  background: var(--panel-2);
  font-size: 9.5px;
  line-height: 14px;
  font-weight: 600;
  overflow: hidden;
}

/* 名字让位给位置：合集名可能很长，「3/4」是判断「这是第几包」的关键，不能被省略号吃掉 */
.src .gname {
  flex: 1;
  min-width: 0;
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}

.src .gpos {
  flex: 0 0 auto;
  opacity: 0.75;
  font-variant-numeric: tabular-nums;
}

.barzone {
  flex: 1;
  position: relative;
  height: 28px;
  min-width: 0;
}

.bar {
  position: absolute;
  left: 0;
  top: 0;
  height: 28px;
  border-radius: 5px;
  display: flex;
  align-items: center;
  gap: 8px;
  padding: 0 10px;
  overflow: hidden;
  transition: filter 0.15s ease, box-shadow 0.15s ease, opacity 0.15s ease;
}

.bar.alive {
  background: linear-gradient(90deg, var(--danger), var(--danger-text));
  box-shadow: 0 2px 6px rgba(0, 0, 0, 0.12);
}

.bar.dead {
  background: repeating-linear-gradient(
    45deg,
    var(--danger-soft),
    var(--danger-soft) 5px,
    transparent 5px,
    transparent 10px
  );
  border: 1.5px dashed var(--danger-line);
}

/* 无冲突：中性底，不抢红色的注意力 */
.bar.plain {
  background: var(--panel-2);
  border: 1px solid var(--border);
}

.row:hover .bar {
  filter: brightness(1.05);
}

.paths {
  flex: 1;
  min-width: 0;
  font-size: 10.5px;
  color: #fff;
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
  font-family: var(--mono, Consolas, Menlo, monospace);
  letter-spacing: 0.01em;
  pointer-events: none;
}

.bar.dead .paths {
  color: var(--danger-text);
}

.bar.plain .paths {
  color: var(--text-3);
}

.badge {
  flex: 0 0 auto;
  font-size: 10px;
  color: var(--danger-text);
  border: 1px solid var(--danger-line);
  border-radius: 10px;
  padding: 0 7px;
  background: var(--panel);
  white-space: nowrap;
}

.board-empty {
  padding: 10px 0;
  font-size: 11.5px;
  color: var(--text-3);
}

.graph-more {
  margin-top: 8px;
  font-size: 10.5px;
  line-height: 1.6;
  color: var(--text-3);
}

/* 目录 */
.dirs {
  display: flex;
  flex-direction: column;
  gap: 6px;
  margin-top: 8px;
}

.dir-row {
  display: flex;
  align-items: center;
  gap: 10px;
}

.dir-name {
  flex: 0 0 210px;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  font-size: 10.5px;
  color: var(--text-2);
}

.dir-track {
  flex: 1;
  height: 6px;
  border-radius: 999px;
  background: var(--fill);
  overflow: hidden;
}

.dir-fill {
  display: block;
  height: 100%;
  border-radius: inherit;
  background: var(--danger);
  opacity: 0.55;
}

.dir-count {
  flex: 0 0 40px;
  text-align: right;
  font-size: 10.5px;
  font-variant-numeric: tabular-nums;
  color: var(--text-3);
}

/* 空状态 */
.clean,
.empty {
  text-align: center;
  padding: 28px 20px;
}

.clean-icon,
.empty-icon {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  width: 48px;
  height: 48px;
  margin-bottom: 10px;
  border-radius: 50%;
  background: var(--ok-soft);
  color: var(--ok-text);
}

.empty-icon {
  background: var(--fill);
  color: var(--text-3);
}

.clean h3,
.empty h3 {
  margin-bottom: 6px;
  font-size: 13px;
  font-weight: 650;
}

.clean p,
.empty p {
  margin-bottom: 12px;
  font-size: 11.5px;
  line-height: 1.7;
}

.notes {
  background: var(--panel-2);
}

.note-line {
  font-size: 10.5px;
  line-height: 1.7;
  color: var(--text-3);
}

.note-line code {
  color: var(--text-2);
}

/* 悬浮提示 */
.cf-tip {
  position: fixed;
  z-index: 90;
  max-width: 420px;
  padding: 9px 12px;
  border-radius: 8px;
  background: var(--text);
  color: var(--drawer-bg);
  font-size: 11.5px;
  line-height: 1.65;
  box-shadow: 0 8px 24px rgba(0, 0, 0, 0.28);
  pointer-events: none;
}

.cf-tip .tip-title {
  margin-bottom: 2px;
  font-weight: 650;
  color: var(--danger);
}

/* 标题下面那句「这组数字什么意思」，比路径粗一点、比标题淡一点 */
.cf-tip .tip-sub {
  margin-bottom: 6px;
  opacity: 0.8;
}

.cf-tip .tip-item + .tip-item {
  margin-top: 3px;
}

/* 分组标题：「被 #1 … 占住（4 条）」，下面才是它拿走的那几条路径 */
.cf-tip .tip-item.is-group {
  margin-top: 7px;
  font-size: 11px;
  font-weight: 650;
  color: var(--danger);
}

.cf-tip .tip-item code {
  display: block;
  padding-left: 8px;
  font-family: var(--mono, Consolas, Menlo, monospace);
  font-size: 10.5px;
  line-height: 1.5;
  word-break: break-all;
}

.cf-tip .tip-row {
  display: block;
  opacity: 0.75;
}

.cf-tip .tip-foot {
  margin-top: 6px;
  font-size: 10.5px;
  opacity: 0.8;
}

@media (max-width: 860px) {
  .kpis {
    grid-template-columns: repeat(2, 1fr);
  }

  .src {
    flex-basis: 120px;
  }

  .dir-name {
    flex-basis: 140px;
  }
}
</style>
