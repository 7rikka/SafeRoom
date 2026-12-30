<script setup lang="ts">
import { computed, nextTick, onMounted, onUnmounted, ref, watch } from "vue";
import Icon from "./Icon.vue";
import { api, toMessage } from "@/api";
import { useToast } from "@/composables/useToast";
import {
  applyVolume,
  previewGain,
  previewMuted,
  previewVolume,
  setPreviewVolume,
} from "@/composables/useMediaVolume";
import type {
  QcIssue,
  QcRefFile,
  QcRefKind,
  QcReport,
  WeaponChange,
  WeaponInfo,
  WeaponReport,
  WeaponSound,
  WeaponStatVal,
} from "@/types";
import { formatBytes, formatRelative } from "@/utils";

/**
 * 质检结果详情。
 *
 * 抽屉里只留一个入口按钮：结论（能生效 / 有毛病 / 装了没用）一句话就能看完，
 * 但「为什么」往往是一串路径样例，铺在抽屉里会把下面的指纹、完整信息挤到很远，
 * 所以明细搬到这里，一次看全。
 *
 * 只读 `report`，不自己发请求——重跑走抽屉那边的 `runQc`，免得两处各存一份结论。
 */
const props = defineProps<{
  /** 当前这份文件的质检报告；null = 还没质检过 */
  report: QcReport | null;
  /** 正在重跑质检 */
  busy: boolean;
  /** 详情还在读 VPK 目录树，报告可能马上就有 */
  loading?: boolean;
  /** 面板标题（MOD 名），用来告诉你查的是哪一个 */
  title: string;
  /** 包内文件名，多版本时同一组有几份，得写清 */
  file: string;
  /** 所属库 id：武器页签要按库定位这个 MOD 的 VPK（老调用方没传就用当前库） */
  libraryId?: string | null;
}>();

const emit = defineEmits<{
  (e: "close"): void;
  (e: "rerun"): void;
}>();

const verdictText = computed(() => {
  switch (props.report?.verdict) {
    case "invalid":
      return "装了不生效";
    case "warn":
      return "能用，但有毛病";
    case "ok":
      return "正常生效";
    default:
      return "未质检";
  }
});

const verdictNote = computed(() => {
  switch (props.report?.verdict) {
    case "invalid":
      return "游戏一个文件都不会读，装进去等于没装。";
    case "warn":
      return "主体能被读到，但下面这些问题值得看一眼。";
    case "ok":
      return "包内路径都对得上，游戏会正常读取。";
    default:
      return "";
  }
});

/**
 * 计数格：只有 `会生效 / 总数` 和体积永远显示。
 *
 * 其余几项为 0 时一律不显示——一排「说明 0 · 工程 0 · 压缩包 0」既占地方，
 * 又让人以为这个包有那些毛病。
 */
/**
 * 「会生效 x / y」里的分母。
 *
 * `addoninfo.txt`、`addonimage.*`、`thumbs.db` 这类元数据每个包都有，游戏只在
 * 「附加内容」列表里用它们显示标题和缩略图，不该拉低这个比例——否则一个干净的
 * 包也会看着像有文件没生效。
 */
const contentFiles = computed(() => {
  const c = props.report?.counts;
  if (!c) return 0;
  return Math.max(0, c.fileCount - c.meta);
});

/**
 * 「会生效」的分子：`counts.live` 里减掉冗余。
 *
 * `counts.live` 只按「路径落在游戏目录里」算，不关心有没有人引用——一个没人要的
 * `body.vtf` 也照样算「会生效」，于是出现「13/15 会生效」配「3 个冗余」这种自相矛盾的
 * 一行。冗余文件引擎根本不会加载，得从分子里扣掉。
 *
 * 游戏的「不读」（foreign）本来就不在 `live` 里，不用再扣。
 * 用图上的标记算而不是后端的 `counts.redundant`：后者是 `graph.redundant.len()`，
 * 万一混进一个 foreign 类的冗余，两边口径就对不上了。
 */
const redundantLive = computed(() => {
  const files = props.report?.graph?.files ?? [];
  return files.filter((f) => f.redundant && f.category === "live").length;
});
const liveFiles = computed(() => Math.max(0, (props.report?.counts?.live ?? 0) - redundantLive.value));

/**
 * 某一类占「解包后总字节」的百分比。
 *
 * 三类垃圾动辄几 MB，单看绝对值判断不了值不值得清——`851 B` 和 `3.3 MB` 摆在一起才有量级，
 * 但真正决定「要不要为它重打包」的是比例。小于 0.1% 的写 `<0.1%`，别显示成 `0%`
 * （否则看着像「一个字节都没有」，跟旁边那个体积自相矛盾）。
 */
function share(n: number): string {
  const total = props.report?.counts?.bytes ?? 0;
  if (total <= 0 || n <= 0) return "";
  const pct = (n / total) * 100;
  if (pct < 0.1) return "<0.1%";
  return pct >= 10 ? `${Math.round(pct)}%` : `${pct.toFixed(1)}%`;
}

const stats = computed(() => {
  const c = props.report?.counts;
  if (!c) return [];
  /** 体积只在真有内容时挂上去：0 字节的格子后面跟个「0 B」纯属噪音 */
  const size = (n: number) => {
    if (n <= 0) return "";
    const pct = share(n);
    return pct ? `${formatBytes(n)}（${pct}）` : formatBytes(n);
  };
  const out: Array<{
    label: string;
    value: string;
    tone?: "warn" | "bad";
    size?: string;
    title?: string;
  }> = [
    {
      label: "会生效",
      value: `${liveFiles.value} / ${contentFiles.value}`,
      title:
        "落在游戏目录里、且不是冗余的文件数。分母是除元数据（addoninfo / 封面）外的全部文件；冗余和游戏不读的都没算进分子。",
    },
    { label: "解包体积", value: formatBytes(c.bytes) },
  ];
  if (c.aux > 0) out.push({ label: "说明/截图", value: String(c.aux), size: size(c.auxBytes) });
  if (c.unread > 0) {
    out.push({ label: "不读", value: String(c.unread), size: size(c.unreadBytes) });
  }
  if (c.backup > 0) {
    out.push({ label: "备份", value: String(c.backup), size: size(c.backupBytes) });
  }
  if (c.source > 0) {
    out.push({ label: "工程文件", value: String(c.source), tone: "warn", size: size(c.sourceBytes) });
  }
  if (c.wrapped > 0) out.push({ label: "压缩包", value: String(c.wrapped), tone: "bad" });
  if (c.nested > 0) out.push({ label: "多套一层", value: String(c.nested), tone: "bad" });
  if (c.typo > 0) out.push({ label: "路径不规范", value: String(c.typo), tone: "warn" });
  if (c.modelRefs > 0) {
    const unused = c.typo - c.modelRefs;
    out.push({
      label: "其中在用 / 没用",
      value: `${c.modelRefs} / ${unused}`,
      tone: unused > 0 ? "warn" : undefined,
    });
  }
  if (c.foreign > 0) {
    out.push({ label: "游戏不读", value: String(c.foreign), size: size(c.foreignBytes) });
  }
  if (c.redundant > 0) {
    out.push({
      label: "冗余文件",
      value: String(c.redundant),
      tone: "warn",
      size: size(c.redundantBytes),
    });
  }
  return out;
});

/**
 * 冗余文件也按问题卡片列出来，和别的发现放在一起。
 * 它不影响「能不能生效」，所以是 info 级；只把 graph.redundant 的路径铺进 samples，
 * 卡片本身沿用已有的「一行一个 + 超高滚动」样式。
 */
const displayIssues = computed<QcIssue[]>(() => {
  const list = [...(props.report?.issues ?? [])];
  const redundant = props.report?.graph?.redundant ?? [];
  if (redundant.length) {
    list.push({
      code: "redundant-files",
      level: "info",
      title: "冗余文件",
      detail: `这些文件没有任何活着的文件引用，装进去也不会被游戏读取（共 ${redundant.length} 个，占 ${formatBytes(props.report?.counts?.redundantBytes ?? 0)}）。引用它的文件如果自己也没人要，一样算——所以作者改名留下的旧副本会成对出现在这里。地图、战役清单、脚本入口和模型配套文件已排除；只是占空间，不影响生效。`,
      count: redundant.length,
      samples: redundant,
    });
  }
  return list;
});
const issueCount = computed(() => displayIssues.value.length);

/* ---------- 详细页签：目录树 + 引用关系 ---------- */

type Tab = "basic" | "detail" | "weapon";
const tab = ref<Tab>("basic");

/**
 * 把扁平的包内路径折成目录树。
 * 目录在前、文件在后，各自按名字排，方便一层层点下去。
 */
interface TreeNode {
  name: string;
  path: string;
  folder: boolean;
  file?: QcRefFile;
  children: TreeNode[];
}

const tree = computed<TreeNode[]>(() => {
  const root: TreeNode[] = [];
  const dirs = new Map<string, TreeNode>();
  for (const f of props.report?.graph?.files ?? []) {
    const parts = f.path.split("/");
    let level = root;
    let prefix = "";
    parts.forEach((part, i) => {
      const isFile = i === parts.length - 1;
      const nodePath = isFile ? f.path : (prefix ? `${prefix}${part}/` : `${part}/`);
      let node = level.find((n) => n.name === part && n.folder === !isFile);
      if (!node) {
        node = { name: part, path: nodePath, folder: !isFile, children: [] };
        if (isFile) node.file = f;
        level.push(node);
        if (!isFile) dirs.set(nodePath, node);
      }
      if (!isFile) {
        prefix = nodePath;
        level = node.children;
      }
    });
  }
  const sort = (nodes: TreeNode[]) => {
    nodes.sort((a, b) => (a.folder === b.folder ? a.name.localeCompare(b.name) : a.folder ? -1 : 1));
    nodes.forEach((n) => sort(n.children));
  };
  sort(root);
  return root;
});

/** 展开的目录集合，默认把第一层全展开 */
const expanded = ref<Set<string>>(new Set());
const expandedOnce = ref(false);
function expandTopLevel() {
  if (expandedOnce.value) return;
  expandedOnce.value = true;
  tree.value.forEach((n) => n.folder && expanded.value.add(n.path));
}

/**
 * 右上角图例兼筛选器：点一下只看这一类，再点一下复原（单选）。
 *
 * 单选而不是多选——这些类别是互斥的视角（一个文件不会既是配套又是冗余），
 * 叠选只会得到空集，反而要用户自己试。
 */
type QcFilter =
  | "overrides"
  | "referenced"
  | "model"
  | "companion"
  | "redundant"
  | "missing"
  | "foreign"
  | "backup"
  | "entry"
  | "script"
  | "map"
  | "cc";

// 图例筛选支持多选：选中的几类取并集；一个都没选 = 全部
const filters = ref<QcFilter[]>([]);
const hasFilter = computed(() => filters.value.length > 0);
const legendItems: Array<{ key: QcFilter; label: string; title: string }> = [
  { key: "overrides", label: "覆盖", title: "会顶掉官方同名文件的" },
  { key: "referenced", label: "引用", title: "被包内其他活着的文件引用的" },
  { key: "model", label: "主件", title: "模型主件（MDL）" },
  { key: "companion", label: "配套", title: "模型配套文件（VVD / VTX / PHY / ANI）" },
  { key: "redundant", label: "冗余", title: "没有任何活着的文件引用（引用它的文件自己也没人要）" },
  { key: "missing", label: "目标缺失", title: "它引用的文件不在包里，原版也没有" },
  { key: "foreign", label: "不读", title: "游戏不读的：路径不对、格式不认，或作者留的备份副本" },
  { key: "backup", label: "备份", title: "CRC32 确认与原版 VPK 文件相同的备份副本" },
  { key: "entry", label: "入口", title: "引擎按固定名自动加载的 VScript 入口，无需被任何文件引用" },
  { key: "script", label: "脚本", title: "普通 VScript（.nut）或 missions 战役脚本，靠入口/配置加载" },
  { key: "map", label: "地图", title: "地图本体与同名导航网格（maps/*.bsp / .nav / .ain / .lmp）" },
  { key: "cc", label: "颜色校正", title: "颜色校正表（.vcc）及其色阶源数据（colorcorrection.raw）" },
];

function toggleFilter(key: QcFilter) {
  const i = filters.value.indexOf(key);
  if (i >= 0) filters.value.splice(i, 1);
  else filters.value.push(key);
}

function clearFilters() {
  filters.value = [];
}

/** 有「目标缺失」出边的文件：图例里那一项筛的就是它们 */
const danglingSources = computed(() => {
  const set = new Set<string>();
  for (const e of props.report?.graph?.edges ?? []) {
    // 目标是原版自带文件的（vanillaIn 有值）不算缺失：引擎会在官方 pak 里找到它
    if (!e.resolved && !e.vanillaIn) set.add(e.from);
  }
  return set;
});

function matchFilter(key: QcFilter, f: QcRefFile): boolean {
  switch (key) {
    case "overrides":
      return f.overrides;
    case "referenced":
      // 和树上的「引用」标一致：配套文件不算「被引用」，否则两种标同时出现
      return f.referenced > 0 && !f.companion;
    case "model":
      return isModelHost(f);
    case "companion":
      return f.companion;
    case "redundant":
      return f.redundant;
    case "missing":
      return danglingSources.value.has(f.path);
    case "foreign":
      return f.category === "foreign" || f.category === "unread";
    case "backup":
      return f.category === "backup";
    case "entry":
      return !!f.entry;
    case "script":
      return !!f.script;
    case "map":
      return !!f.map;
    case "cc":
      return !!f.colorCorrection;
    default:
      return true;
  }
}

function hitFilter(f: QcRefFile): boolean {
  if (!filters.value.length) return true;
  return filters.value.some((key) => matchFilter(key, f));
}

const visibleRows = computed(() => {
  expandTopLevel();
  const rows: Array<{ node: TreeNode; depth: number }> = [];
  if (!hasFilter.value) {
    const walk = (nodes: TreeNode[], depth: number) => {
      for (const n of nodes) {
        rows.push({ node: n, depth });
        if (n.folder && expanded.value.has(n.path)) walk(n.children, depth + 1);
      }
    };
    walk(tree.value, 0);
    return rows;
  }
  // 筛选态：忽略手动折叠，只留命中的文件，以及通往它们的目录（空目录不占行）
  const walkFiltered = (nodes: TreeNode[], depth: number) => {
    for (const n of nodes) {
      if (n.folder) {
        const before = rows.length;
        rows.push({ node: n, depth });
        walkFiltered(n.children, depth + 1);
        if (rows.length === before + 1) rows.pop();
      } else if (n.file && hitFilter(n.file)) {
        rows.push({ node: n, depth });
      }
    }
  };
  walkFiltered(tree.value, 0);
  return rows;
});

function toggleFolder(path: string) {
  if (expanded.value.has(path)) expanded.value.delete(path);
  else expanded.value.add(path);
}

/**
 * 全部展开 / 收起（和 VPK 工具箱结构树同一套做法）。
 *
 * 「全部收起」把集合清空即可——`expandTopLevel()` 只在第一次渲染时补第一层，
 * 之后就交给用户，否则收起了又会被它自动弹回来。
 */
const expandablePaths = computed(() => {
  const out: string[] = [];
  const walk = (nodes: TreeNode[]) => {
    for (const n of nodes) {
      if (!n.folder) continue;
      if (n.children.length) out.push(n.path);
      walk(n.children);
    }
  };
  walk(tree.value);
  return out;
});

function expandAll() {
  // 筛选态下树本来就只铺命中的分支，展开没意义，按钮这时是禁用的
  expanded.value = new Set(expandablePaths.value);
}

function collapseAll() {
  expanded.value = new Set();
}

const allExpanded = computed(
  () =>
    expandablePaths.value.length > 0 &&
    expandablePaths.value.every((p) => expanded.value.has(p)),
);

/** 当前选中的文件 */
const selectedPath = ref<string | null>(null);
const selectedFile = computed<QcRefFile | null>(
  () => props.report?.graph?.files.find((f) => f.path === selectedPath.value) ?? null,
);
function selectFile(f: QcRefFile) {
  selectedPath.value = f.path;
}

/** 选中的文件引用了谁 / 被谁引用 */
const outEdges = computed(() => {
  const key = selectedFile.value?.key;
  return (props.report?.graph?.edges ?? []).filter((e) => e.from === key);
});
const inEdges = computed(() => {
  const key = selectedFile.value?.key;
  return (props.report?.graph?.edges ?? []).filter((e) => e.to === key);
});

/**
 * MDL → 同名 VVD / VTX / PHY / ANI 是按文件名隐式配对的。
 * 后端已经有了 companion 边，这里把它们折成「同一套」，让 MDL 也不再是孤零零一行：
 * MDL 标「主件」，其余标「配套」，点任意一个都能在右侧看到整套并互相跳过去。
 */
interface CompanionSet {
  model: string;
  members: string[];
}
const companionSets = computed(() => {
  const byModel = new Map<string, CompanionSet>();
  const byMember = new Map<string, CompanionSet>();
  for (const e of props.report?.graph?.edges ?? []) {
    if (e.kind !== "companion" || !e.resolved) continue;
    let set = byModel.get(e.from);
    if (!set) {
      set = { model: e.from, members: [e.from] };
      byModel.set(e.from, set);
    }
    if (!set.members.includes(e.to)) set.members.push(e.to);
  }
  for (const set of byModel.values()) {
    set.members = [set.model, ...set.members.filter((m) => m !== set.model).sort()];
    for (const m of set.members) byMember.set(m, set);
  }
  return { byModel, byMember };
});

const pathByKey = computed(() => {
  const m = new Map<string, string>();
  for (const f of props.report?.graph?.files ?? []) m.set(f.key, f.path);
  return m;
});

/** 按引用边上的 key 找回文件本体：找得到才给跳转（原版脚本点名的目标不在包里） */
const fileByKey = computed(() => {
  const m = new Map<string, QcRefFile>();
  for (const f of props.report?.graph?.files ?? []) m.set(f.key, f);
  return m;
});

const treeEl = ref<HTMLElement | null>(null);

/** 自己也没人要的文件。它指着谁，那条边就等于不存在——界面上得标出来 */
const deadKeys = computed(() => {
  const s = new Set<string>();
  for (const f of props.report?.graph?.files ?? []) if (f.redundant) s.add(f.key);
  return s;
});

function setForFile(f: QcRefFile | undefined): CompanionSet | null {
  return f ? companionSets.value.byMember.get(f.key) ?? null : null;
}
function isHost(f: QcRefFile | undefined | null): boolean {
  return !!f && setForFile(f)?.model === f.key;
}
function isModelHost(f: QcRefFile | undefined | null): boolean {
  return !!f && !f.map && isHost(f);
}
function setTitle(f: QcRefFile | undefined): string {
  const set = setForFile(f);
  if (!set) return "";
  const paths = set.members.map((k) => pathByKey.value.get(k) ?? k).join(" / ");
  return `同一套（${set.members.length}）：${paths}`;
}
/**
 * 从右侧引用关系跳回左边的文件。
 *
 * 不能只是 `selectedFile = f`：目标可能被折叠的目录藏着，或者在当前筛选下根本不显示，
 * 那样一点就像没反应。所以先把它的上级目录逐个展开、必要时清掉筛选，再滚动到可见位置。
 */
async function jumpTo(key: string) {
  const f = fileByKey.value.get(key);
  if (!f) return;
  if (hasFilter.value && !hitFilter(f)) filters.value = [];
  const parts = f.path.split("/");
  parts.pop();
  let prefix = "";
  for (const part of parts) {
    prefix += `${part}/`;
    expanded.value.add(prefix);
  }
  selectedPath.value = f.path;
  await nextTick();
  const el = treeEl.value?.querySelector<HTMLElement>(
    `[data-path="${f.path.replace(/["\\]/g, "\\$&")}"]`,
  );
  el?.scrollIntoView({ block: "nearest" });
}
const selectedSet = computed<CompanionSet | null>(
  () => (selectedFile.value && setForFile(selectedFile.value)) ?? null,
);

/** 分包文件名只留主体（`3839417167/3839417167.vpk` → `3839417167`），全名放 title */
function partLabel(part: string | null | undefined): string {
  if (!part) return "";
  const base = part.split("/").pop() ?? part;
  return base.replace(/\.vpk$/i, "");
}

const refKindText: Record<QcRefKind, string> = {
  vmtTexture: "材质贴图",
  mdlTexture: "模型贴图",
  scriptPath: "脚本引用",
  resImage: "界面图片",
  companion: "配套文件",
  bspTexture: "地图贴图",
  colorCorrection: "颜色校正引用",
  bspSkybox: "天空盒",
  bspSound: "地图音效引用",
  bspModel: "地图模型引用",
  bspScript: "地图脚本引用",
  bspScene: "地图场景引用",
  pcfMaterial: "粒子材质引用",
  mdlModel: "模型引用",
};

/** `missions/*.txt` 是战役脚本（引擎扫描 missions/ 自动加载），不是普通 VScript */
function isMissionScript(path: string | undefined): boolean {
  if (!path) return false;
  const p = path.toLowerCase();
  return p.startsWith("missions/") && p.endsWith(".txt");
}

/** `sound.cache` 是引擎按目录重建的音频元数据缓存，不是普通二进制资源 */
function isSoundCache(path: string | undefined): boolean {
  return !!path && /(^|\/)sound\.cache$/i.test(path);
}

/**
 * 没有配套 VVD/VTX/PHY/ANI、也没覆盖原版的独立模型：给一枚「模型」类型签，
 * 免得树上看着像没有任何归属的裸文件（动画模型 / xnim / xdreanims 都是这种）。
 */
function isBareModel(f: QcRefFile | undefined | null): boolean {
  return (
    !!f &&
    f.path.toLowerCase().endsWith(".mdl") &&
    !f.companion &&
    !f.map &&
    !isHost(f)
  );
}

/**
 * 「同一套文件」里每个成员到底是什么：只标「主件 / 配套」看不出 `.dx90.vtx`、
 * `.phy` 各是哪一块，路径右侧补一枚类型签（悬停看一句解释）。
 */
function fileKindTag(path: string): { text: string; title: string } | null {
  const p = path.toLowerCase();
  if (isMissionScript(p)) {
    return {
      text: "战役脚本",
      title: "战役脚本：定义战役名称、地图顺序、模式与结局配置；引擎扫描 missions/ 下的 txt 自动加载，不需要别处引用",
    };
  }
  if (isSoundCache(p)) {
    return {
      text: "音频缓存",
      title: "音效缓存（sound.cache）：记录 sound/ 下每个音效的格式、时长与口型数据的二进制缓存，由素材目录生成",
    };
  }
  if (p.endsWith(".dx90.vtx")) {
    return {
      text: "DX9 顶点索引",
      title: "DirectX 9 顶点索引（VTX）：把 .vvd 里的顶点排成网格，DX9 渲染路径读这份",
    };
  }
  if (p.endsWith(".dx80.vtx")) {
    return { text: "DX8 顶点索引", title: "DirectX 8 顶点索引（VTX）：给老 DX8 渲染路径用的网格索引" };
  }
  if (p.endsWith(".sw.vtx")) {
    return { text: "软件顶点索引", title: "软件渲染顶点索引（VTX）：没有硬件顶点变换时由 CPU 处理" };
  }
  if (p.endsWith(".vtx")) {
    return { text: "顶点索引", title: "顶点索引（VTX）：配合 .mdl / .vvd，决定顶点怎么组成三角形网格" };
  }
  if (p.endsWith(".vvd")) {
    return { text: "顶点数据", title: "顶点数据（VVD）：每个顶点的坐标、法线、UV 和骨骼权重" };
  }
  if (p.endsWith(".phy")) {
    return { text: "物理碰撞", title: "物理碰撞模型（PHY）：布娃娃与碰撞用的刚体和关节" };
  }
  if (p.endsWith(".ani")) {
    return { text: "动画数据", title: "动画数据（ANI）：随模型自带的简单动画段" };
  }
  if (p.endsWith(".mdl")) {
    return { text: "模型", title: "模型主件（MDL）：骨架、网格、材质名与动画入口" };
  }
  if (p.endsWith(".bsp")) {
    return { text: "地图本体", title: "地图本体（BSP）：关卡几何、实体与内嵌资源都在里面" };
  }
  if (p.endsWith(".nav")) {
    return { text: "导航网格", title: "导航网格（NAV）：幸存者与 AI 的寻路数据，按同名 .bsp 加载" };
  }
  if (p.endsWith(".ain")) {
    return { text: "AI 导航", title: "AI 导航数据（AIN）：感染者寻路用，按同名 .bsp 加载" };
  }
  if (p.endsWith(".lmp")) {
    return { text: "地图附加数据", title: "地图附加数据（LMP）：随同名 .bsp 一起加载" };
  }
  if (p.endsWith("_level_sounds.txt")) {
    return {
      text: "关卡音效",
      title: "关卡音效清单：ambient_generic 按名字取用的音效事件表，引擎按地图名加载",
    };
  }
  if (p.endsWith("_particles.txt")) {
    return {
      text: "关卡粒子",
      title: "关卡粒子清单：这张地图额外加载的粒子效果，引擎按地图名加载",
    };
  }
  if (p.endsWith("_commentary.txt")) {
    return { text: "旁白实体", title: "地图的 Entities 块：旁白模式 / 实体注入用，引擎按地图名加载" };
  }
  if (p.includes("_entities") && p.endsWith(".txt")) {
    return {
      text: "模式实体",
      title: "各模式的实体表（基础 / 生存 / 对抗 / 清道夫 …），引擎按地图名加载",
    };
  }
  return null;
}

const categoryText: Record<string, string> = {
  live: "会生效",
  meta: "元数据",
  aux: "说明/截图",
  unread: "不读",
  backup: "备份",
  source: "工程文件",
  wrapped: "压缩包",
  nested: "多套一层",
  typo: "路径不规范",
  foreign: "游戏不读",
};

/**
 * 树上「这类文件本来就不进游戏」的标签。
 *
 * 之前只有覆盖 / 引用 / 配套 / 冗余四种标，最该被看见的两类反而是全裸的：
 * `addoninfo.txt` / `addonimage.jpg`（每个包都有，容易以为它们会进游戏）、
 * 以及 materials 里放 png 这种「游戏不认」的文件。不给标就看着和普通资产一样。
 *
 * `tone` 定颜色：元数据是无害的灰，游戏不读用蓝色 info——它和「冗余」都是「这文件白带了」，
 * 但成因不同：冗余是有人引用却没被引用的死资源，不读是路径/格式游戏根本不认。
 * 之前两者都用了 warn 琥珀，在树里几乎分不开。
 */
function noteTag(
  file?: QcRefFile | null,
): { text: string; title: string; tone: "note" | "info" | "backup" } | null {
  switch (file?.category) {
    case "meta":
      return {
        text: "元数据",
        title: "游戏只在「附加内容」列表里用它显示标题和缩略图，不进游戏世界",
        tone: "note",
      };
    case "foreign":
      return {
        text: "不读",
        title: "路径或扩展名游戏不认，装了也不会被读取",
        tone: "info",
      };
    case "unread":
      return {
        text: "不读",
        title: "作者留的备份副本，游戏只认 maps/<地图>_commentary.txt，不会读这个文件",
        tone: "info",
      };
    case "backup": {
      const b = file?.backupOf;
      return {
        text: "备份",
        title: b
          ? `是原版 ${b.path} 的备份（来自 ${b.source}，CRC32 0x${b.crc.toString(16)} 一致）`
          : "与原版 VPK 里的某个文件 CRC32 一致",
        tone: "backup",
      };
    }
    case "source":
      return {
        text: "工程文件",
        title: "作者的源文件 / 工程文件，游戏运行时不读取",
        tone: "note",
      };
    default:
      return null;
  }
}

/* ---------- 武器页签：这个 MOD 改了哪些武器 / 数值 / 声音，并带试听 ---------- */

const weaponReport = ref<WeaponReport | null>(null);
const weaponLoading = ref(false);
/** 只有真正的武器 MOD（改了武器脚本 / 音效脚本 / sound/weapons 下的音效）才显示页签 */
const hasWeaponTab = computed(() => !!weaponReport.value?.isWeapon);
const weaponCount = computed(() => weaponReport.value?.weapons.length ?? 0);
/** 多把武器时用二级页签切着看，默认第一把 */
const weaponIndex = ref(0);
const activeWeapon = computed<WeaponInfo | null>(() => {
  const list = weaponReport.value?.weapons ?? [];
  if (!list.length) return null;
  return list[Math.min(weaponIndex.value, list.length - 1)] ?? null;
});
/** 武器卡片一次只渲染当前选中的那把，多武器时靠上面的二级页签切 */
const shownWeapons = computed<WeaponInfo[]>(() => (activeWeapon.value ? [activeWeapon.value] : []));

function pickWeapon(i: number) {
  if (i === weaponIndex.value) return;
  stopPlayback();
  playHint.value = "";
  weaponIndex.value = i;
}

async function loadWeapons() {
  weaponLoading.value = true;
  weaponIndex.value = 0;
  try {
    weaponReport.value = await api.weapons(props.libraryId ?? null, props.file);
  } catch {
    // 解析失败（包被删 / 读不动）就不露这个页签，别干扰基础页签的结论
    weaponReport.value = null;
  } finally {
    weaponLoading.value = false;
  }
}

const toast = useToast();
const diffOpening = ref(false);

/** 打开独立的脚本比对窗口：原版脚本 vs 当前 MOD 脚本 */
async function openScriptDiff(info: WeaponInfo) {
  if (diffOpening.value) return;
  diffOpening.value = true;
  try {
    await api.openScriptDiff(props.libraryId ?? null, props.file, info.script, info.name);
  } catch (e) {
    toast.error(`打开脚本比对失败：${toMessage(e)}`);
  } finally {
    diffOpening.value = false;
  }
}

function setTab(next: Tab) {
  // 切走或关掉就停播，免得声音在后台继续响
  if (next !== "weapon") stopPlayback();
  tab.value = next;
}

/* ---- 试听调度 ---- */

/** 正在播放的武器（null = 没在播）；`playingLabel` 显示「开火 × 5」这类状态文字 */
const playingWeapon = ref<string | null>(null);
const playingLabel = ref("");
/** 试听失败时的提示（读不到音频文件等） */
const playHint = ref("");
/** 某把武器选了哪条开火事件（多开火声时供切换）；空 = 默认 single_shot */
const firePick = ref<Record<string, string>>({});
/** 某把武器试听用几发；缺省 5 */
const shots = ref<Record<string, number>>({});

/** 试听音量（全局共用，存 localStorage；和文件抽屉 / 音频分析里的音量是同一个） */
const volPct = ref(Math.round(previewVolume() * 100));
const volMuted = ref(previewMuted());
/** 试听进度：progTotal > 0 表示当前走的是可定位的排程播放，进度条可拖 */
const progNow = ref(0);
const progTotal = ref(0);
let progRaf = 0;
/** 每次拖动进度条自增：正在等播完的排程看到它变了就按新位置重排 */
let playEpoch = 0;
let seekTarget = 0;
/** 排程播放的等待唤醒函数（停播 / 拖动进度条时立刻叫醒） */
const scheduleWaiters = new Set<() => void>();

function fmtSec(sec: number): string {
  return (Number.isFinite(sec) && sec > 0 ? sec : 0).toFixed(1);
}

function stopProgress() {
  if (progRaf) {
    cancelAnimationFrame(progRaf);
    progRaf = 0;
  }
  playEpoch++;
  seekTarget = 0;
  progNow.value = 0;
  progTotal.value = 0;
}

function wakeScheduleWaiters() {
  for (const w of [...scheduleWaiters]) w();
  scheduleWaiters.clear();
}

/** 只停排程里的音源，不动 runToken / 播放状态（拖动进度条时用） */
function stopScheduledNodes() {
  for (const src of [...activeSources]) {
    try {
      src.onended = null;
      src.stop();
    } catch {
      // 还没 start / 已经停过：忽略
    }
  }
  activeSources.clear();
}

/** 音量变了：立刻套到正在响的 Web Audio 排程与 HTMLAudio 回退路径上 */
function applyPreviewVolume() {
  setPreviewVolume(volPct.value / 100, volMuted.value);
  if (fireMaster) {
    try {
      fireMaster.gain.setTargetAtTime(previewGain(), fireMaster.context.currentTime, 0.015);
    } catch {
      fireMaster.gain.value = previewGain();
    }
  }
  for (const el of audioPool) applyVolume(el);
}

function onVolume(e: Event) {
  const v = Number((e.target as HTMLInputElement).value);
  if (!Number.isFinite(v)) return;
  volPct.value = Math.max(0, Math.min(100, Math.round(v)));
  volMuted.value = false;
  applyPreviewVolume();
}

function toggleMute() {
  volMuted.value = !volMuted.value;
  applyPreviewVolume();
}

function onSeek(e: Event) {
  const v = Number((e.target as HTMLInputElement).value);
  if (!Number.isFinite(v) || !progTotal.value || playingWeapon.value === null) return;
  seekTarget = Math.max(0, Math.min(progTotal.value, v));
  progNow.value = seekTarget;
  playEpoch++;
  stopScheduledNodes();
  wakeScheduleWaiters();
}

/** 音频 data URL 缓存：同一个音效文件读一次就够 */
const soundCache = new Map<string, string>();
const soundPending = new Map<string, Promise<string>>();
/** 正在播 / 刚播完的 Audio（停播时要挨个 pause） */
const audioPool = new Set<HTMLAudioElement>();
/** 连发试听用 Web Audio 排程：HTMLAudio 元素每次新建再 play() 有几十毫秒启动延迟，
 *  节奏会被拖慢；AudioBufferSourceNode 可以按 CycleTime 精确排好每发的起点和掐断点 */
let fireCtx: AudioContext | null = null;
let fireMaster: GainNode | null = null;
const soundBuffers = new Map<string, AudioBuffer>();
const soundBufferPending = new Map<string, Promise<AudioBuffer>>();
const activeSources = new Set<AudioBufferSourceNode>();

function getFireCtx(): AudioContext | null {
  try {
    // 上下文被关掉（比如上次卸载时清理）就重建，别拿着 closed 的 ctx 去建源
    if (fireCtx && fireCtx.state === "closed") {
      fireCtx = null;
      fireMaster = null;
    }
    if (!fireCtx) fireCtx = new AudioContext();
    if (fireCtx.state === "suspended") void fireCtx.resume().catch(() => {});
    return fireCtx;
  } catch {
    return null;
  }
}

function getFireMaster(ctx: AudioContext): GainNode {
  if (!fireMaster || fireMaster.context !== ctx) {
    fireMaster = ctx.createGain();
    fireMaster.connect(ctx.destination);
  }
  return fireMaster;
}

/** 把试听音频解码成 AudioBuffer（每个文件只解一次） */
function loadSoundBuffer(path: string): Promise<AudioBuffer> {
  const hit = soundBuffers.get(path);
  if (hit) return Promise.resolve(hit);
  let p = soundBufferPending.get(path);
  if (!p) {
    p = withTimeout(loadSoundUrl(path), 6000)
      .then((url) => fetch(url))
      .then((res) => res.arrayBuffer())
      .then((buf) => {
        const ctx = getFireCtx();
        if (!ctx) throw new Error("no AudioContext");
        return withTimeout(ctx.decodeAudioData(buf), 6000);
      })
      .then((decoded) => {
        soundBuffers.set(path, decoded);
        soundBufferPending.delete(path);
        return decoded;
      })
      .catch((err) => {
        soundBufferPending.delete(path);
        throw err;
      });
    soundBufferPending.set(path, p);
  }
  return p;
}
/** 等待中的 `sleep` 唤醒函数：停播时立刻全部唤醒，正在跑的序列看到 token 变了就会退出 */
const pendingSleeps = new Set<() => void>();
/** 每次开播 / 停播自增；序列里每步都核对它，变了就放弃后面的步骤 */
let runToken = 0;

function loadSoundUrl(path: string): Promise<string> {
  const hit = soundCache.get(path);
  if (hit) return Promise.resolve(hit);
  let p = soundPending.get(path);
  if (!p) {
    p = api
      .weaponSound(props.libraryId ?? null, props.file, path)
      .then((url) => {
        soundCache.set(path, url);
        soundPending.delete(path);
        return url;
      })
      .catch((err) => {
        soundPending.delete(path);
        throw err;
      });
    soundPending.set(path, p);
  }
  return p;
}

function stopPlayback() {
  runToken++;
  for (const wake of [...pendingSleeps]) wake();
  pendingSleeps.clear();
  wakeScheduleWaiters();
  for (const el of [...audioPool]) {
    try {
      el.pause();
      // 顺带把等待 `ended` 的序列唤醒，不用等到超时
      el.dispatchEvent(new Event("ended"));
    } catch {
      // 元素已经释放之类：忽略
    }
  }
  audioPool.clear();
  stopScheduledNodes();
  stopProgress();
  playingWeapon.value = null;
  playingLabel.value = "";
}

/** 给可能悬挂的异步操作兜底：超时按失败（reject）处理，免得序列永远停在 await 上 */
function withTimeout<T>(p: Promise<T>, ms: number, label = "超时"): Promise<T> {
  return new Promise<T>((resolve, reject) => {
    let settled = false;
    const timer = window.setTimeout(() => {
      if (settled) return;
      settled = true;
      reject(new Error(label));
    }, ms);
    p.then(
      (v) => {
        if (settled) return;
        settled = true;
        window.clearTimeout(timer);
        resolve(v);
      },
      (err) => {
        if (settled) return;
        settled = true;
        window.clearTimeout(timer);
        reject(err);
      },
    );
  });
}

function sleep(ms: number): Promise<void> {
  return new Promise((resolve) => {
    let settled = false;
    const wake = () => {
      if (settled) return;
      settled = true;
      pendingSleeps.delete(wake);
      resolve();
    };
    pendingSleeps.add(wake);
    window.setTimeout(wake, ms);
  });
}

function waitEnded(el: HTMLAudioElement, maxMs: number): Promise<void> {
  return new Promise((resolve) => {
    let settled = false;
    const finish = () => {
      if (settled) return;
      settled = true;
      el.removeEventListener("ended", finish);
      el.removeEventListener("error", finish);
      resolve();
    };
    el.addEventListener("ended", finish);
    el.addEventListener("error", finish);
    // 解码失败 / 被截断都不该让整段序列卡死
    window.setTimeout(finish, maxMs);
  });
}

/** 播一条声音事件：多条 wave（rndwave）每次独立随机挑一条（和游戏 RandomInt 一致，可重复），
 *  失败换下一条；拿不到可播文件返回 null */
async function playSoundOnce(sound: WeaponSound, token: number): Promise<HTMLAudioElement | null> {
  const waves = sound.waves.filter((w) => w.source !== "missing");
  if (!waves.length) return null;
  const first = Math.floor(Math.random() * waves.length);
  const order = [...waves.slice(first), ...waves.slice(0, first)];
  for (const wave of order) {
    if (token !== runToken) return null;
    let url: string;
    try {
      url = await withTimeout(loadSoundUrl(wave.path), 8000);
    } catch {
      continue;
    }
    if (token !== runToken) return null;
    const el = new Audio(url);
    applyVolume(el);
    audioPool.add(el);
    const drop = () => audioPool.delete(el);
    el.addEventListener("ended", drop);
    el.addEventListener("error", drop);
    try {
      // play() 卡在 pending（解码失败 / 权限被拒又没 reject 等）时按失败处理，换下一条 wave
      await withTimeout(el.play(), 1500);
    } catch {
      try {
        el.pause();
      } catch {
        // ignore
      }
      audioPool.delete(el);
      continue;
    }
    // 起播期间用户已经点了停止 / 开了别的试听：别把这条漏在后台响
    if (token !== runToken) {
      try {
        el.pause();
      } catch {
        // ignore
      }
      audioPool.delete(el);
      return null;
    }
    return el;
  }
  return null;
}

function beginPlayback(info: WeaponInfo, label: string): number {
  stopPlayback();
  playHint.value = "";
  const token = runToken;
  playingWeapon.value = info.key;
  playingLabel.value = label;
  return token;
}

function endPlayback(token: number) {
  if (token !== runToken) return;
  playingWeapon.value = null;
  playingLabel.value = "";
  stopProgress();
}

/* ---- 武器 / 声音的小工具 ---- */

const ROLE_LABEL: Record<string, string> = {
  fire: "开火",
  reload: "换弹",
  deploy: "切枪",
  zoom: "开镜",
  other: "其他",
};

function playable(s: WeaponSound): boolean {
  return !s.missing && s.waves.some((w) => w.source !== "missing");
}
function fireOptions(info: WeaponInfo): WeaponSound[] {
  return info.sounds.filter((s) => s.role === "fire" && playable(s));
}
function reloadSounds(info: WeaponInfo): WeaponSound[] {
  return info.sounds.filter((s) => s.role === "reload" && playable(s));
}
function deploySounds(info: WeaponInfo): WeaponSound[] {
  return info.sounds.filter((s) => s.role === "deploy" && playable(s));
}
function zoomSounds(info: WeaponInfo): WeaponSound[] {
  return info.sounds.filter((s) => s.role === "zoom" && playable(s));
}
function hasAudition(info: WeaponInfo): boolean {
  return info.sounds.some(playable);
}
/** 连发试听用的开火声：优先 SoundData 的 single_shot，其次第一个可播的开火声 */
function fireEvent(info: WeaponInfo): WeaponSound | null {
  const opts = fireOptions(info);
  if (!opts.length) return null;
  const picked = firePick.value[info.key];
  if (picked) {
    const hit = opts.find((s) => s.event === picked);
    if (hit) return hit;
  }
  return opts.find((s) => s.key === "single_shot") ?? opts[0];
}

function groupedSounds(
  info: WeaponInfo,
): Array<{ role: string; label: string; items: WeaponSound[] }> {
  return ["fire", "reload", "deploy", "zoom", "other"]
    .map((role) => ({
      role,
      label: ROLE_LABEL[role] ?? role,
      items: info.sounds.filter((s) => s.role === role),
    }))
    .filter((g) => g.items.length > 0);
}

function sourceText(src: string): string {
  return src === "mod" ? "MOD" : src === "vanilla" ? "原版" : "缺失";
}

function waveName(path: string): string {
  const i = path.lastIndexOf("/");
  return i >= 0 ? path.slice(i + 1) : path;
}

function asNumber(v: string | null | undefined): number | null {
  if (v == null) return null;
  const n = Number.parseFloat(v);
  return Number.isFinite(n) ? n : null;
}

function shotsOf(info: WeaponInfo): number {
  return shots.value[info.key] ?? 5;
}
function setShots(info: WeaponInfo, e: Event) {
  const input = e.target as HTMLInputElement;
  const n = asNumber(input.value);
  const fixed = n == null ? 5 : Math.max(1, Math.min(150, Math.round(n)));
  shots.value[info.key] = fixed;
  input.value = String(fixed);
}
function clipCount(info: WeaponInfo): number {
  const n = asNumber(info.stats.clipSize?.value);
  return n == null ? 0 : Math.max(0, Math.round(n));
}
/** 霰弹枪「装填霰弹」事件按弹匣容量重复，最多 12 发（再长试听没意义） */
function shellCount(info: WeaponInfo): number {
  return Math.max(1, Math.min(12, clipCount(info) || 6));
}
/** 实际两发间隔（秒）：单发装填武器取装填动画时长（如榴弹 3.37 秒），不能只看脚本 CycleTime(0.5)；
 *  脚本把 CycleTime 删掉 / 写 0 时（如泵动霰弹枪脚本）取后端算出的开火动画时长 */
function fireIntervalSec(info: WeaponInfo): number {
  const ctRaw = asNumber(info.stats.cycleTime?.value);
  const ct = ctRaw != null && ctRaw > 0 ? ctRaw : 0.1;
  const extra = info.fireCycle?.interval ?? 0;
  return Math.max(0.03, Math.min(30, Math.max(ct, extra)));
}
/** 连发间隔（毫秒）：按实际射击循环（单发装填受装填动画限制） */
function cycleMs(info: WeaponInfo): number {
  return Math.round(fireIntervalSec(info) * 1000);
}
function cycleRate(info: WeaponInfo): string {
  const ct = asNumber(info.stats.cycleTime?.value);
  const sec = fireIntervalSec(info);
  if ((ct == null || ct <= 0) && !info.fireCycle?.interval) return "未知";
  const rpm = Math.round(60 / sec);
  if (info.fireCycle?.autoReload) return `单发装填 · 约 ${rpm} 发/分（间隔 ${sec} 秒）`;
  return `${rpm} 发/分 · 间隔 ${sec} 秒`;
}
/** 射击循环里动作事件对应的可播声音（优先同名，退而按事件后缀匹配） */
function cycleActionSound(info: WeaponInfo, event: string): WeaponSound | null {
  const low = event.toLowerCase();
  const exact = info.sounds.find((s) => s.event.toLowerCase() === low && playable(s));
  if (exact) return exact;
  const suffix = low.includes(".") ? low.slice(low.lastIndexOf(".") + 1) : low;
  return info.sounds.find((s) => playable(s) && s.event.toLowerCase().endsWith(`.${suffix}`)) ?? null;
}

function shotPresets(info: WeaponInfo): Array<{ n: number; label: string }> {
  const out = [1, 3, 5, 10].map((n) => ({ n, label: `${n} 发` }));
  const clip = clipCount(info);
  if (clip > 0 && clip <= 150 && !out.some((p) => p.n === clip)) {
    out.push({ n: clip, label: `整匣 ${clip} 发` });
  }
  return out;
}

interface StatCell {
  label: string;
  value: string;
  unit?: string;
  source: "mod" | "vanilla";
  /** MOD 改过的数值相对原版是增是减（红色 ↑ / 绿色 ↓） */
  dir?: "up" | "down" | null;
  extra?: string;
  title: string;
}

/** 数值比较：大了返回 up（红 ↑），小了返回 down（绿 ↓），非数字或相等返回 null */
function dirOf(current: string | number | null | undefined, base: string | number | null | undefined): "up" | "down" | null {
  const a = typeof base === "number" ? base : asNumber(base ?? null);
  const b = typeof current === "number" ? current : asNumber(current ?? null);
  if (a == null || b == null || a === b) return null;
  return b > a ? "up" : "down";
}

function changeDir(c: WeaponChange): "up" | "down" | null {
  return dirOf(c.current, c.vanilla);
}

function statCells(info: WeaponInfo): StatCell[] {
  const out: StatCell[] = [];
  const push = (label: string, v: WeaponStatVal | null, unit = "", extra?: string) => {
    if (!v) return;
    const title =
      v.source === "mod" && v.vanilla != null
        ? `MOD 改成 ${v.value}（原版 ${v.vanilla}）`
        : `原版值 ${v.value}（MOD 没改）`;
    const dir = v.source === "mod" ? dirOf(v.value, v.vanilla) : null;
    out.push({ label, value: v.value, unit, source: v.source, dir, extra, title });
  };
  const s = info.stats;
  push("伤害", s.damage);
  const ct = asNumber(s.cycleTime?.value);
  const fireSec = fireIntervalSec(info);
  const autoReload = !!info.fireCycle?.autoReload;
  push(
    "射击间隔",
    s.cycleTime,
    "秒",
    ct && ct > 0
      ? autoReload
        ? `单发装填，实际约 ${Math.round(60 / fireSec)} 发/分（${fireSec} 秒/发）`
        : `约 ${Math.round(60 / ct)} 发/分`
      : undefined,
  );
  // 近战 / 投掷物之类没有弹匣的脚本写 -1，别显示成「-1 发」
  const clip = asNumber(s.clipSize?.value);
  if (clip != null && clip > 0) push("弹匣容量", s.clipSize, "发");
  const rt = asNumber(s.reloadDuration?.value);
  if (rt != null && rt > 0) push("单发装填", s.reloadDuration, "秒");
  push("弹丸数", s.bullets, "颗");
  return out;
}

/* ---- 试听动作 ---- */

/** 等排程里最晚结束的那个音源播完；停播 / 拖动进度条会立刻唤醒（不必等到超时） */
function waitScheduled(src: AudioBufferSourceNode, maxMs: number): Promise<void> {
  return new Promise((resolve) => {
    let settled = false;
    let timer = 0;
    const finish = () => {
      if (settled) return;
      settled = true;
      scheduleWaiters.delete(finish);
      window.clearTimeout(timer);
      resolve();
    };
    timer = window.setTimeout(finish, maxMs);
    scheduleWaiters.add(finish);
    src.onended = () => {
      activeSources.delete(src);
      finish();
    };
  });
}

/** 缓冲区里真正有声的终点（秒）：wav 尾部常带一截纯静音（例：MOD 的 awp1.wav 长 5.03 秒，2 秒后就是静音；
 *  拉栓 / 装填音长 2.0 秒，实际只响 0.3~1 秒）。按有声终点排收尾，按钮能早 2~4 秒复位。
 *  阈值取峰值 0.1% 与 -60 dBFS 的较大者，结果按 buffer 缓存。 */
const audibleEndCache = new WeakMap<AudioBuffer, number>();
function audibleEnd(buf: AudioBuffer): number {
  const cached = audibleEndCache.get(buf);
  if (cached != null) return cached;
  let end = buf.duration;
  try {
    const n = buf.length;
    const chans: Float32Array[] = [];
    let peak = 0;
    for (let c = 0; c < buf.numberOfChannels; c++) {
      const d = buf.getChannelData(c);
      chans.push(d);
      for (let i = 0; i < n; i++) {
        const v = d[i] < 0 ? -d[i] : d[i];
        if (v > peak) peak = v;
      }
    }
    if (peak > 0.001) {
      const th = Math.max(peak * 0.001, 0.0009);
      let last = -1;
      outer: for (let i = n - 1; i >= 0; i--) {
        for (const d of chans) {
          const v = d[i] < 0 ? -d[i] : d[i];
          if (v > th) {
            last = i;
            break outer;
          }
        }
      }
      if (last >= 0) end = Math.min(buf.duration, (last + 1) / buf.sampleRate + 0.02);
    }
  } catch {
    end = buf.duration;
  }
  audibleEndCache.set(buf, end);
  return end;
}

/** 一次试听排成一条时间轴：每条音源有起点 / 终点，终点到点就停。
 *  进度条、拖动定位、音量都只认这一套时间轴。 */
interface TimelineStep {
  buffer: AudioBuffer;
  /** 相对试听开始的时间（秒） */
  at: number;
  /** 相对试听开始的停止时间（秒） */
  end: number;
  /** true = 被下一发声抢先掐断（开火被下一发顶掉）；false = 自然播完有声内容 */
  cut: boolean;
}

interface Timeline {
  steps: TimelineStep[];
  total: number;
}

/** 解出一个事件全部可播的 wave（随机池）；都读不到 / 解不出返回空数组 */
async function loadEventBuffers(sound: WeaponSound, token: number): Promise<AudioBuffer[]> {
  const out: AudioBuffer[] = [];
  for (const w of sound.waves) {
    if (w.source === "missing") continue;
    if (token !== runToken) return [];
    try {
      out.push(await loadSoundBuffer(w.path));
    } catch {
      // 这条读不到 / 解不了，跳过
    }
  }
  return out;
}

function pickBuf(bufs: AudioBuffer[]): AudioBuffer {
  return bufs[Math.floor(Math.random() * bufs.length)];
}

/** 连发时间轴：一次射击 = 开火声 + 模型动画里定义的动作声（拉栓、推栓、泵动，或单发装填的整套装填）。
 *  - 开火声排在每发起点，到下一发开火时掐掉上一发（游戏里同一把武器都在 CHAN_WEAPON 声道上，
 *    新的一发会顶掉还没播完的上一发），掐断前 6ms 淡出；
 *  - 动作声在 CHAN_ITEM 等其它声道，不会被下一发顶掉，按模型动画时间点跟播、放完整；
 *  - 单发装填武器（如榴弹发射器）的两发间隔取装填动画时长，而不是脚本里的 CycleTime。 */
async function buildFireTimeline(
  info: WeaponInfo,
  sound: WeaponSound,
  count: number,
  token: number,
  startAt = 0,
): Promise<Timeline | null> {
  const fireBufs = await loadEventBuffers(sound, token);
  if (token !== runToken || !fireBufs.length) return null;
  const actions: Array<{ at: number; bufs: AudioBuffer[] }> = [];
  for (const act of info.fireCycle?.actions ?? []) {
    if (!(act.at >= 0)) continue;
    const actSound = cycleActionSound(info, act.event);
    if (!actSound) continue;
    const abufs = await loadEventBuffers(actSound, token);
    if (token !== runToken) return null;
    if (abufs.length) actions.push({ at: act.at, bufs: abufs });
  }
  if (token !== runToken) return null;

  const gap = fireIntervalSec(info);
  const steps: TimelineStep[] = [];
  let total = startAt;
  for (let i = 0; i < count; i++) {
    const at = startAt + i * gap;
    // 开火声：除了最后一发，都在下一发起点掐断（最后一发放完整段尾音）
    const fb = pickBuf(fireBufs);
    if (i < count - 1) {
      steps.push({ buffer: fb, at, end: at + gap, cut: true });
      total = Math.max(total, at + gap);
    } else {
      const end = at + audibleEnd(fb);
      steps.push({ buffer: fb, at, end, cut: false });
      total = Math.max(total, end);
    }
    // 每发后的动作声（最后一发之后照样拉栓 / 装填）；落在下一发之后的动作会被下一发打断，不排
    for (const act of actions) {
      if (i < count - 1 && act.at >= gap - 0.005) continue;
      const ab = pickBuf(act.bufs);
      const aat = at + act.at;
      const aend = aat + audibleEnd(ab);
      steps.push({ buffer: ab, at: aat, end: aend, cut: false });
      total = Math.max(total, aend);
    }
  }
  return { steps, total };
}

/** 顺序时间轴：一条放完（有声部分）再放下一条；`reps` 用于霰弹「装填霰弹」按弹匣量重复 */
async function buildSeqTimeline(
  list: Array<{ sound: WeaponSound; reps?: number }>,
  token: number,
  startAt = 0,
): Promise<Timeline> {
  const steps: TimelineStep[] = [];
  let cursor = startAt;
  for (const { sound, reps = 1 } of list) {
    const bufs = await loadEventBuffers(sound, token);
    if (token !== runToken) return { steps: [], total: startAt };
    if (!bufs.length) continue;
    for (let r = 0; r < reps; r++) {
      const buf = pickBuf(bufs);
      const end = cursor + audibleEnd(buf);
      steps.push({ buffer: buf, at: cursor, end, cut: false });
      cursor = end;
    }
  }
  return { steps, total: cursor };
}

/** 换弹按事件先后（拔匣 → 插匣 → 锁紧 → 拉栓 / 上膛 …），霰弹的「装填霰弹」按弹匣量重复 */
function reloadPlan(info: WeaponInfo): Array<{ sound: WeaponSound; reps: number }> {
  return reloadSounds(info).map((sound) => ({
    sound,
    reps: /loadshell/i.test(sound.event) ? shellCount(info) : 1,
  }));
}

/** 把时间轴交给 Web Audio 排上：从 `from` 秒处开始，返回 "done" / "seek"（用户拖了进度条） / "stop" */
async function scheduleTimeline(
  ctx: AudioContext,
  steps: TimelineStep[],
  from: number,
  token: number,
): Promise<"done" | "seek" | "stop"> {
  const epoch = playEpoch;
  const master = getFireMaster(ctx);
  master.gain.value = previewGain();
  const fade = 0.006;
  const lead = 0.03;
  const t0 = ctx.currentTime + lead;

  if (progRaf) cancelAnimationFrame(progRaf);
  const tick = () => {
    progNow.value = Math.min(progTotal.value, Math.max(0, from + Math.max(0, ctx.currentTime - t0)));
    progRaf = requestAnimationFrame(tick);
  };
  progRaf = requestAnimationFrame(tick);

  let lastSrc: AudioBufferSourceNode | null = null;
  let lastEnd = 0;
  for (const st of steps) {
    if (st.end <= from + 0.0005) continue;
    const startAt = Math.max(st.at, from);
    const bufOffset = startAt - st.at;
    if (bufOffset >= st.buffer.duration - 0.002) continue;
    const remaining = st.end - startAt;
    if (remaining <= 0.002) continue;
    const when = t0 + (startAt - from);
    const playDur = Math.min(remaining, st.buffer.duration - bufOffset);

    const src = ctx.createBufferSource();
    src.buffer = st.buffer;
    const gain = ctx.createGain();
    src.connect(gain);
    gain.connect(master);
    gain.gain.setValueAtTime(1, when);
    activeSources.add(src);
    src.onended = () => activeSources.delete(src);
    // 必须先 start 再 stop：AudioScheduledSourceNode.stop() 在 start() 之前调用会抛
    // InvalidStateError（之前先 stop 导致连发第一发排完就异常退出、界面卡在「开火 × N…」）
    src.start(when, bufOffset);
    if (st.cut && playDur > fade * 2) {
      gain.gain.setValueAtTime(1, when + playDur - fade);
      gain.gain.linearRampToValueAtTime(0, when + playDur);
    }
    src.stop(when + playDur);
    const endAbs = when + playDur;
    if (endAbs >= lastEnd) {
      lastEnd = endAbs;
      lastSrc = src;
    }
  }

  if (!lastSrc) {
    cancelAnimationFrame(progRaf);
    progRaf = 0;
    if (token !== runToken) return "stop";
    if (epoch !== playEpoch) return "seek";
    progNow.value = progTotal.value;
    return "done";
  }
  // 等最晚结束的那个源（最后一发的开火尾音或收尾动作声）播完再复位按钮
  const tailMs = Math.min(30000, Math.max(600, Math.round((lastEnd - ctx.currentTime + 0.35) * 1000)));
  await waitScheduled(lastSrc, tailMs);
  cancelAnimationFrame(progRaf);
  progRaf = 0;
  if (token !== runToken) return "stop";
  if (epoch !== playEpoch) return "seek";
  progNow.value = progTotal.value;
  return "done";
}

/** 按时间轴播放；期间用户拖进度条就从新位置重排剩下的音源，直到播完 / 停播。
 *  返回是否真的排上了音源（false 交给 DOM 回退） */
async function runTimeline(timeline: Timeline, token: number): Promise<boolean> {
  if (!timeline.steps.length || token !== runToken) return false;
  progTotal.value = Math.max(0.01, timeline.total);
  progNow.value = 0;
  let from = 0;
  while (token === runToken) {
    const ctx = getFireCtx();
    if (!ctx) return false;
    const res = await scheduleTimeline(ctx, timeline.steps, from, token);
    if (res === "done" || res === "stop" || token !== runToken) return true;
    // 用户拖了进度条：从新位置继续
    from = Math.max(0, Math.min(seekTarget, Math.max(0, timeline.total - 0.02)));
    progNow.value = from;
  }
  return true;
}

/** 连发（DOM 回退）：没有 AudioContext / 解码失败时用，含每发后的动作声 */
async function fireShotsDom(
  info: WeaponInfo,
  sound: WeaponSound,
  count: number,
  token: number,
): Promise<number> {
  const gap = cycleMs(info);
  const actions = (info.fireCycle?.actions ?? [])
    .map((a) => ({ at: Math.max(0, Math.round(a.at * 1000)), sound: cycleActionSound(info, a.event) }))
    .filter((a): a is { at: number; sound: WeaponSound } => !!a.sound);
  let shot: HTMLAudioElement | null = null;
  let played = 0;
  for (let i = 0; i < count; i++) {
    if (token !== runToken) return played;
    if (shot) {
      try {
        shot.pause();
        shot.dispatchEvent(new Event("ended"));
      } catch {
        // ignore
      }
    }
    shot = await playSoundOnce(sound, token);
    if (token !== runToken) return played;
    if (!shot) break;
    played++;
    // 每发后的动作声：到点再播，不掐断；停播后 token 变了就不播
    for (const a of actions) {
      if (i < count - 1 && a.at >= gap - 5) continue;
      window.setTimeout(() => {
        if (token !== runToken) return;
        void playSoundOnce(a.sound, token);
      }, a.at);
    }
    if (i < count - 1) {
      await sleep(gap);
      if (token !== runToken) return played;
    }
  }
  const actionTail = actions.reduce((m, a) => Math.max(m, a.at), 0);
  if (shot && token === runToken) await waitEnded(shot, Math.max(2500, actionTail + 700));
  return played;
}

/** 开火 + 换弹的时间轴：连发之后再接整段换弹（单发装填武器不补换弹） */
async function buildFireReloadTimeline(
  info: WeaponInfo,
  sound: WeaponSound,
  count: number,
  hasReload: boolean,
  token: number,
): Promise<Timeline | null> {
  const steps: TimelineStep[] = [];
  let total = 0;
  const fire = await buildFireTimeline(info, sound, count, token);
  if (token !== runToken) return null;
  if (fire?.steps.length) {
    steps.push(...fire.steps);
    total = fire.total;
  }
  if (hasReload) {
    const startAt = steps.length ? total + 0.09 : 0;
    const rel = await buildSeqTimeline(reloadPlan(info), token, startAt);
    if (token !== runToken) return null;
    if (rel.steps.length) {
      steps.push(...rel.steps);
      total = Math.max(total, rel.total);
    }
  }
  return steps.length ? { steps, total } : null;
}

/** 换弹序列（DOM 回退）：按事件先后（拔匣 → 插匣 → 锁紧 → 拉栓 / 上膛 …），霰弹的「装填霰弹」按弹匣量重复 */
async function reloadPlay(info: WeaponInfo, token: number): Promise<boolean> {
  let any = false;
  for (const sound of reloadSounds(info)) {
    const reps = /loadshell/i.test(sound.event) ? shellCount(info) : 1;
    for (let r = 0; r < reps; r++) {
      if (token !== runToken) return any;
      const el = await playSoundOnce(sound, token);
      if (token !== runToken) return any;
      if (!el) break;
      any = true;
      await waitEnded(el, 4000);
    }
  }
  return any;
}

async function playFire(info: WeaponInfo) {
  const sound = fireEvent(info);
  if (!sound) return;
  const count = shotsOf(info);
  const token = beginPlayback(info, `开火 × ${count}`);
  try {
    let played = false;
    const ctx = getFireCtx();
    if (ctx) {
      try {
        const timeline = await buildFireTimeline(info, sound, count, token);
        if (token !== runToken) return;
        if (timeline) played = await runTimeline(timeline, token);
      } catch {
        // 排程中途意外（上下文被关 / 参数异常等）：停掉已排上的，退回 HTMLAudio 路径
        stopScheduledNodes();
        if (token !== runToken) return;
      }
    }
    if (!played && token === runToken) {
      const n = await fireShotsDom(info, sound, count, token);
      if (token !== runToken) return;
      played = n > 0;
    }
    if (token !== runToken) return;
    if (!played) playHint.value = "没读到可播放的开火音频文件（MOD 和原版里都没有）。";
  } finally {
    endPlayback(token);
  }
}

async function playFireReload(info: WeaponInfo) {
  const sound = fireEvent(info);
  if (!sound) return;
  const count = shotsOf(info);
  // 单发装填武器（榴弹发射器）开火过程中每发后已经装填过，不用再补一次换弹
  const hasReload = reloadSounds(info).length > 0 && !info.fireCycle?.autoReload;
  const token = beginPlayback(info, hasReload ? `开火 × ${count} → 换弹` : `开火 × ${count}`);
  try {
    let played = false;
    let reloaded = false;
    const ctx = getFireCtx();
    if (ctx) {
      try {
        const timeline = await buildFireReloadTimeline(info, sound, count, hasReload, token);
        if (token !== runToken) return;
        if (timeline) {
          played = await runTimeline(timeline, token);
          reloaded = hasReload;
        }
      } catch {
        stopScheduledNodes();
        if (token !== runToken) return;
      }
    }
    if (!played && token === runToken) {
      const n = await fireShotsDom(info, sound, count, token);
      if (token !== runToken) return;
      played = n > 0;
      if (hasReload) {
        await sleep(90);
        if (token !== runToken) return;
        reloaded = await reloadPlay(info, token);
      }
    }
    if (token !== runToken) return;
    if (!played && !reloaded) playHint.value = "没读到可播放的开火 / 换弹音频文件。";
  } finally {
    endPlayback(token);
  }
}

async function playReload(info: WeaponInfo) {
  if (!reloadSounds(info).length) return;
  const token = beginPlayback(info, "换弹");
  try {
    let ok = false;
    const ctx = getFireCtx();
    if (ctx) {
      try {
        const timeline = await buildSeqTimeline(reloadPlan(info), token);
        if (token !== runToken) return;
        if (timeline.steps.length) ok = await runTimeline(timeline, token);
      } catch {
        stopScheduledNodes();
        if (token !== runToken) return;
      }
    }
    if (!ok && token === runToken) ok = await reloadPlay(info, token);
    if (token !== runToken) return;
    if (!ok) playHint.value = "没读到可播放的换弹音频文件。";
  } finally {
    endPlayback(token);
  }
}

async function playRole(info: WeaponInfo, kind: "deploy" | "zoom") {
  const list = kind === "deploy" ? deploySounds(info) : zoomSounds(info);
  if (!list.length) return;
  const token = beginPlayback(info, ROLE_LABEL[kind]);
  try {
    let any = false;
    const ctx = getFireCtx();
    if (ctx) {
      try {
        const timeline = await buildSeqTimeline(
          list.map((sound) => ({ sound })),
          token,
        );
        if (token !== runToken) return;
        if (timeline.steps.length) any = await runTimeline(timeline, token);
      } catch {
        stopScheduledNodes();
        if (token !== runToken) return;
      }
    }
    if (!any && token === runToken) {
      for (const sound of list) {
        if (token !== runToken) return;
        const el = await playSoundOnce(sound, token);
        if (token !== runToken) return;
        if (!el) continue;
        any = true;
        await waitEnded(el, 4000);
      }
    }
    if (token !== runToken) return;
    if (!any) playHint.value = `没读到可播放的${ROLE_LABEL[kind]}音频文件。`;
  } finally {
    endPlayback(token);
  }
}

async function playSingle(info: WeaponInfo, sound: WeaponSound) {
  if (!playable(sound)) return;
  const token = beginPlayback(info, `试听「${sound.label}」`);
  try {
    let ok = false;
    const ctx = getFireCtx();
    if (ctx) {
      try {
        const timeline = await buildSeqTimeline([{ sound }], token);
        if (token !== runToken) return;
        if (timeline.steps.length) ok = await runTimeline(timeline, token);
      } catch {
        stopScheduledNodes();
        if (token !== runToken) return;
      }
    }
    if (!ok && token === runToken) {
      const el = await playSoundOnce(sound, token);
      if (token !== runToken) return;
      if (!el) playHint.value = `「${sound.event}」的音频文件读不到。`;
      else await waitEnded(el, 4000);
    }
  } finally {
    endPlayback(token);
  }
}

const footHint = computed(() =>
  tab.value === "weapon"
    ? "武器改动 · 射速 / 伤害没改时取原版游戏数据，改了取 MOD 的 · 试听按实际射击循环连发（含拉栓 / 装填）"
    : "目录树 + 引用关系 · 配套文件按「主件 / 配套」成套标记",
);

function onKey(e: KeyboardEvent) {
  if (e.key === "Escape") emit("close");
}

watch(
  () => props.file,
  () => {
    stopPlayback();
    soundCache.clear();
    weaponReport.value = null;
    void loadWeapons();
  },
);

watch(hasWeaponTab, (ok) => {
  if (!ok && tab.value === "weapon") tab.value = "basic";
});

onMounted(() => {
  window.addEventListener("keydown", onKey);
  void loadWeapons();
});
onUnmounted(() => {
  window.removeEventListener("keydown", onKey);
  stopPlayback();
  // 每次打开弹窗都会新建实例，关掉时释放 AudioContext，免得开开关关把浏览器的上下文配额耗光
  try {
    void fireCtx?.close();
  } catch {
    // ignore
  }
  fireCtx = null;
  fireMaster = null;
  activeSources.clear();
});
</script>

<template>
  <Teleport to="body">
    <Transition name="ovl">
      <div class="overlay qc-overlay" @click.self="emit('close')">
        <div class="dialog qc-box" role="dialog" aria-modal="true" aria-label="质检结果">
          <header class="qc-head">
            <div class="qc-head-text">
              <h3>质检结果</h3>
              <p class="qc-file" :title="title">
                {{ title }}<span class="mono qc-name"> · {{ file }}</span>
              </p>
            </div>
            <button class="icon-btn" title="关闭 (Esc)" @click="emit('close')">
              <Icon name="x" :size="16" />
            </button>
          </header>

          <!-- 基础 / 详细 / 武器 页签 -->
          <div class="qc-tabs">
            <button class="qc-tab" :class="{ active: tab === 'basic' }" @click="setTab('basic')">基础</button>
            <button class="qc-tab" :class="{ active: tab === 'detail' }" @click="setTab('detail')">
              详细
              <span v-if="report?.graph?.redundant.length" class="qc-tab-badge">
                {{ report.graph.redundant.length }}
              </span>
            </button>
            <button
              v-if="hasWeaponTab"
              class="qc-tab"
              :class="{ active: tab === 'weapon' }"
              @click="setTab('weapon')"
            >
              武器
              <span v-if="weaponCount" class="qc-tab-badge weapon">{{ weaponCount }}</span>
            </button>
          </div>

          <div v-show="tab === 'basic'" class="qc-body">
            <template v-if="report">
              <div class="qc-verdict" :class="report.verdict">
                <span class="qc-badge">{{ verdictText }}</span>
                <span class="qc-when">
                  {{ liveFiles }} / {{ contentFiles }} 个文件会被游戏读取
                  · {{ formatRelative(report.checkedAt) }}
                </span>
              </div>
              <p class="qc-note">{{ verdictNote }}</p>
              <p
                v-if="report.scope"
                class="qc-scope"
                :title="`联合质检的分包：${report.scope.members.join('、')}`"
              >
                已联合合集「{{ report.scope.name }}」的 {{ report.scope.members.length }} 个分包一起质检
                （跨包引用按整个合集算）
              </p>

              <div class="qc-stats">
                <div v-for="s in stats" :key="s.label" class="qc-stat" :class="s.tone" :title="s.title">
                  <span class="qc-stat-label">{{ s.label }}</span>
                  <span class="qc-stat-num">
                    <span class="qc-stat-value mono">{{ s.value }}</span>
                    <span v-if="s.size" class="qc-stat-size mono">{{ s.size }}</span>
                  </span>
                </div>
              </div>

              <p v-if="issueCount" class="qc-section">
                发现 {{ issueCount }} 项
              </p>
              <ul v-if="issueCount" class="qc-issues">
                <li
                  v-for="issue in displayIssues"
                  :key="issue.code"
                  class="qc-issue"
                  :class="`qc-${issue.level}`"
                >
                  <div class="qc-issue-head">
                    <i class="qc-dot" />
                    <span class="qc-title">{{ issue.title }}</span>
                    <span v-if="issue.count" class="qc-count mono">{{ issue.count }}</span>
                  </div>
                  <p class="qc-issue-detail">{{ issue.detail }}</p>
                  <ul v-if="issue.samples.length" class="qc-samples mono">
                    <li v-for="sample in issue.samples" :key="sample" :title="sample" class="qc-sample">
                      {{ sample }}
                    </li>
                  </ul>
                </li>
              </ul>
              <p v-else class="qc-empty-note">没有发现问题。</p>
            </template>

            <p v-else class="qc-placeholder">
              {{ loading ? "正在读取 VPK 目录树…" : "这个包还没有质检记录。" }}
            </p>
          </div>

          <!-- 详细：左边目录树，右边选中文件的引用关系 -->
          <div v-show="tab === 'detail'" class="qc-detail">
            <template v-if="report?.graph?.files.length">
              <div class="qc-detail-bar">
                <span>
                  共 {{ report.graph.files.length }} 个文件
                  · {{ report.graph.edges.length }} 条引用
                  · <b class="qc-overrides-text">{{ report.graph.overrides }} 个覆盖原版</b>
                  · <b class="qc-redundant-text">{{ report.graph.redundant.length }} 个冗余</b>
                  <span
                    v-if="report.graph.truncated"
                    class="qc-graph-partial"
                    :title="`${report.graph.skipped} 个文件太大没解析，它们引用谁看不到，冗余数字可能多算`"
                  >
                    （不完整）
                  </span>
                  <span
                    v-if="report.scope"
                    class="qc-scope-tag"
                    :title="`联合质检的分包：${report.scope.members.join('、')}`"
                  >
                    合集「{{ report.scope.name }}」{{ report.scope.members.length }} 个分包联合质检
                  </span>
                </span>
                <span class="qc-legend">
                  <button
                    class="qc-legend-btn qc-legend-all"
                    :class="{ on: !hasFilter }"
                    title="显示全部文件（清除筛选）"
                    @click="clearFilters"
                  >
                    全部
                  </button>
                  <button
                    v-for="item in legendItems"
                    :key="item.key"
                    class="qc-legend-btn"
                    :class="{ on: filters.includes(item.key) }"
                    :title="`${item.title}（可多选，取并集；再点取消）`"
                    @click="toggleFilter(item.key)"
                  >
                    <i class="qc-legend-dot" :class="item.key" />{{ item.label }}
                  </button>
                </span>
              </div>
              <div class="qc-detail-panes">
                <div class="qc-tree-wrap">
                  <div class="qc-tree-bar">
                    <span class="qc-tree-actions">
                      <button
                        class="qc-link"
                        :disabled="hasFilter || allExpanded || !expandablePaths.length"
                        :title="hasFilter ? '筛选时命中的分支已经全部展开' : '展开所有目录'"
                        @click="expandAll"
                      >
                        <Icon name="arrowDown" :size="11" /> 全部展开
                      </button>
                      <button
                        class="qc-link"
                        :disabled="hasFilter || !expandablePaths.length"
                        :title="hasFilter ? '筛选时命中的分支已经全部展开' : '只留第一层目录'"
                        @click="collapseAll"
                      >
                        <Icon name="arrowUp" :size="11" /> 全部收起
                      </button>
                    </span>
                  </div>
                  <div ref="treeEl" class="qc-tree">
                  <button
                    v-for="row in visibleRows"
                    :key="row.node.path"
                    class="qc-tree-row"
                    :class="{
                      folder: row.node.folder,
                      selected: !row.node.folder && row.node.path === selectedPath,
                      'in-set': !!setForFile(row.node.file),
                      'model-host': isHost(row.node.file),
                      companion: !!row.node.file?.companion,
                      redundant: !!row.node.file?.redundant,
                    }"
                    :title="setForFile(row.node.file) ? `${row.node.path}\n${setTitle(row.node.file)}` : row.node.path"
                    :style="{ paddingLeft: `${8 + row.depth * 15}px` }"
                    :data-path="row.node.folder ? undefined : row.node.path"
                    @click="row.node.folder ? toggleFolder(row.node.path) : selectFile(row.node.file!)"
                  >
                    <span class="qc-tree-caret">{{ row.node.folder ? (expanded.has(row.node.path) ? "▾" : "▸") : "" }}</span>
                    <span class="qc-tree-name">{{ row.node.name }}</span>
                    <span class="qc-tags">
                      <span
                        v-if="row.node.file?.overrides"
                        class="qc-tag overrides"
                        :title="`覆盖原版：${row.node.file.overridesIn ?? '原版'}`"
                      >
                        覆盖
                      </span>
                      <span
                        v-if="row.node.file?.entry"
                        class="qc-tag entry"
                        title="引擎按固定名自动加载的脚本入口，无需任何文件引用"
                      >入口</span>
                      <span
                        v-if="row.node.file?.script"
                        class="qc-tag script"
                        :title="
                          isMissionScript(row.node.file.path)
                            ? '战役脚本：定义战役名称、地图顺序、模式与结局配置；引擎扫描 missions/ 下的 txt 自动加载，不需要别处引用'
                            : '普通 VScript：靠入口或其它脚本 IncludeScript 加载'
                        "
                      >{{ isMissionScript(row.node.file.path) ? "战役脚本" : "脚本" }}</span>
                      <span
                        v-if="row.node.file?.map"
                        class="qc-tag map"
                        title="地图本体或同名导航网格（.bsp / .nav / .ain / .lmp）"
                      >地图</span>
                      <span
                        v-if="row.node.file?.colorCorrection"
                        class="qc-tag cc"
                        title="颜色校正表（.vcc）或色阶源数据（colorcorrection.raw）"
                      >颜色校正</span>
                      <span
                        v-if="row.node.file && row.node.file.referenced > 0 && !row.node.file.companion"
                        class="qc-tag referenced"
                        :title="`被 ${row.node.file.referenced} 个文件引用`"
                      >
                        引用
                      </span>
                      <span v-if="isHost(row.node.file)" class="qc-tag model" :title="setTitle(row.node.file)">
                        主件 · {{ setForFile(row.node.file)?.members.length }}
                      </span>
                      <span v-else-if="row.node.file?.companion" class="qc-tag companion" :title="setTitle(row.node.file)">配套</span>
                      <span
                        v-if="isBareModel(row.node.file)"
                        class="qc-tag model"
                        title="模型文件（MDL）：骨架、动画与模型引用；没有同名的 VVD / VTX / PHY / ANI 配套文件"
                      >模型</span>
                      <span
                        v-if="row.node.file && isSoundCache(row.node.file.path)"
                        class="qc-tag audio"
                        title="音效缓存（sound.cache）：记录 sound/ 下每个音效的格式、时长与口型数据的二进制缓存，由素材目录生成"
                      >音频缓存</span>
                      <span
                        v-if="row.node.file?.redundant"
                        class="qc-tag redundant"
                        title="没有任何活着的文件引用它（引用它的文件自己也没人要）"
                      >冗余</span>
                      <span
                        v-if="noteTag(row.node.file)"
                        class="qc-tag"
                        :class="noteTag(row.node.file)?.tone"
                        :title="noteTag(row.node.file)?.title"
                      >
                        {{ noteTag(row.node.file)?.text }}
                      </span>
                    </span>
                  </button>
                  </div>
                </div>

                <div class="qc-refpanel">
                  <template v-if="selectedFile">
                    <div class="qc-ref-head">
                      <p class="qc-ref-path mono">{{ selectedFile.path }}</p>
                      <div class="qc-ref-badges">
                        <span class="qc-ref-badge">{{ categoryText[selectedFile.category] ?? selectedFile.category }}</span>
                        <span class="qc-ref-badge mono">{{ formatBytes(selectedFile.bytes) }}</span>
                        <span v-if="selectedFile.overrides" class="qc-ref-badge overrides">覆盖原版</span>
                        <span v-if="selectedFile.entry" class="qc-ref-badge entry">脚本入口</span>
                        <span v-if="selectedFile.script" class="qc-ref-badge script">
                          {{ isMissionScript(selectedFile.path) ? "战役脚本" : "脚本" }}
                        </span>
                        <span v-if="selectedFile.map" class="qc-ref-badge map">地图</span>
                        <span v-if="selectedFile.colorCorrection" class="qc-ref-badge cc">颜色校正</span>
                        <span
                          v-if="selectedFile.referenced > 0"
                          class="qc-ref-badge referenced"
                          title="只算活着的引用方"
                        >
                          被引用 {{ selectedFile.referenced }}
                        </span>
                        <span v-if="isHost(selectedFile)" class="qc-ref-badge model">
                          {{ selectedFile.map ? "地图主件" : "模型主件" }}
                        </span>
                        <span v-else-if="selectedFile.companion" class="qc-ref-badge companion">配套文件</span>
                        <span v-if="isBareModel(selectedFile)" class="qc-ref-badge model">模型</span>
                        <span v-if="isSoundCache(selectedFile.path)" class="qc-ref-badge audio">音频缓存</span>
                        <span v-if="selectedFile.redundant" class="qc-ref-badge redundant">冗余</span>
                      </div>
                      <p v-if="selectedFile.overrides" class="qc-ref-note qc-ref-note-ok">
                        <b>覆盖原版：</b>官方游戏里本来就有 <code>{{ selectedFile.path }}</code>
                        （{{ selectedFile.overridesIn ?? "原版" }}）。装进 addons 后这一份会顶掉官方文件。
                      </p>
                      <p v-if="selectedFile.backupOf" class="qc-ref-note qc-ref-note-ok">
                        <b>原版备份：</b>这个文件是官方游戏里
                        <code>{{ selectedFile.backupOf.path }}</code>
                        （{{ selectedFile.backupOf.source }}）的备份，两份 CRC32 一致
                        <code>0x{{ selectedFile.backupOf.crc.toString(16) }}</code>。
                        引擎不会读这份带后缀的副本，真正生效的是原路径那份。
                      </p>
                      <p v-if="selectedFile.entry" class="qc-ref-note qc-ref-note-ok">
                        <b>脚本入口：</b>引擎在地图/模式启动时按固定文件名直接执行这个脚本，
                        不需要任何文件引用它。多个 MOD 的同名入口都会执行、共享同一张 Squirrel 根表，
                        所以同名全局函数会互相覆盖——它是脚本冲突最该留意的一类文件。
                      </p>
                      <p
                        v-if="selectedFile.script && isMissionScript(selectedFile.path)"
                        class="qc-ref-note qc-ref-note-ok"
                      >
                        <b>战役脚本：</b>定义战役名称、地图顺序、模式与结局配置；引擎启动或枚举战役时
                        直接扫描 <code>missions/</code> 下的 <code>.txt</code> 自动加载，不需要别处引用它。
                      </p>
                      <p
                        v-if="selectedFile.script && !isMissionScript(selectedFile.path)"
                        class="qc-ref-note qc-ref-note-ok"
                      >
                        <b>脚本：</b>这个文件不会被引擎直接执行，而是由入口脚本或其它脚本用
                        <code>IncludeScript</code> 加载后才生效。
                        它本身不算入口，改它时只要调用方没变就不会影响加载。
                      </p>
                      <p v-if="selectedFile.map" class="qc-ref-note qc-ref-note-ok">
                        <b>地图：</b>引擎按地图名从 <code>maps/</code> 直接加载，不需要任何文件引用它。
                        <template v-if="selectedFile.key.endsWith('.bsp')">
                          同名的 <code>.nav</code> / <code>.ain</code> / <code>.lmp</code> 配套文件按文件名配对，
                          列在下面「同一套文件」。
                        </template>
                        <template v-else>
                          这是地图的配套文件，按文件名和同名 <code>.bsp</code> 配对，内容里不写路径。
                        </template>
                      </p>
                      <p v-if="selectedFile.colorCorrection" class="qc-ref-note">
                        <b>颜色校正：</b>
                        <template v-if="selectedFile.key.endsWith('.vcc')">
                          这是调色工具的<b>工程文件</b>（VCC，DMX 调色操作列表：色彩平衡、色阶、曲线等），
                          用来编辑和导出颜色校正；游戏运行时不读取它。L4D2 实际加载的是导出后的
                          <code>.raw</code> / <code>.pwl.raw</code> 查找表，放在 <code>materials/correction/</code> 下。
                        </template>
                        <template v-else>
                          颜色校正查找表（<code>{{ selectedFile.key.endsWith(".pwl.raw") ? ".pwl.raw" : ".raw" }}</code>）：
                          由地图里的 <code>color_correction</code> 实体的 <code>filename</code> 按路径加载，
                          标准位置是 <code>materials/correction/&lt;名字&gt;.raw</code>
                          （<code>.pwl.raw</code> 是配套的分段线性版本）。
                          <template v-if="selectedFile.category === 'typo'">
                            现在它放在 <code>materials/materials/…</code> 多套了一层，引擎读不到，实际不会生效；
                            正确位置应是 <code>materials/correction/{{ selectedFile.key.split("/").pop() }}</code>。
                          </template>
                        </template>
                      </p>
                      <p v-if="isModelHost(selectedFile)" class="qc-ref-note">
                        模型主件：同名 <code>.vvd</code> / <code>.dx90.vtx</code> / <code>.dx80.vtx</code> /
                        <code>.sw.vtx</code> / <code>.phy</code> / <code>.ani</code>
                        按文件名配对，已列在下面「同一套文件」，点一个就能跳过去。
                      </p>
                      <p v-if="selectedFile.companion && !selectedFile.map" class="qc-ref-note">
                        配套文件按文件名和 MDL 配对（<code>.vvd</code> / <code>.dx90.vtx</code> /
                        <code>.dx80.vtx</code> / <code>.sw.vtx</code> / <code>.phy</code> / <code>.ani</code>），内容里不写路径，所以正文看不到引用边。
                      </p>
                    </div>

                    <div v-if="selectedSet" class="qc-ref-group qc-set-group">
                      <p class="qc-ref-title">同一套文件 <span class="mono">{{ selectedSet.members.length }}</span></p>
                      <ul class="qc-ref-list">
                        <li
                          v-for="p in selectedSet.members"
                          :key="p"
                          class="qc-ref-item set-item"
                          :class="{ current: p === selectedFile?.key }"
                        >
                          <span class="qc-ref-kind" :class="p === selectedSet.model ? 'model' : 'companion'">
                            {{ p === selectedSet.model ? "主件" : "配套" }}
                          </span>
                          <button class="qc-ref-target qc-set-link mono" :title="pathByKey.get(p) ?? p" @click="jumpTo(p)">
                            {{ pathByKey.get(p) ?? p }}
                          </button>
                          <span
                            v-if="fileKindTag(pathByKey.get(p) ?? p)"
                            class="qc-file-kind"
                            :title="fileKindTag(pathByKey.get(p) ?? p)?.title"
                          >
                            {{ fileKindTag(pathByKey.get(p) ?? p)?.text }}
                          </span>
                        </li>
                      </ul>
                    </div>

                    <div class="qc-ref-group">
                      <p class="qc-ref-title">引用了 <span class="mono">{{ outEdges.length }}</span></p>
                      <ul v-if="outEdges.length" class="qc-ref-list">
                        <li v-for="(e, i) in outEdges" :key="`o${i}`" class="qc-ref-item">
                          <span class="qc-ref-kind" :class="e.kind">{{ refKindText[e.kind] }}</span>
                          <button
                            v-if="fileByKey.has(e.to)"
                            class="qc-ref-target qc-ref-link mono"
                            :title="`点击跳到 ${pathByKey.get(e.to) ?? e.to}`"
                            @click="jumpTo(e.to)"
                          >
                            {{ e.to }}<span class="qc-ref-jump">跳转</span>
                          </button>
                          <span v-else class="qc-ref-target mono" :title="e.to">{{ e.to }}</span>
                          <span
                            v-if="e.embeddedIn"
                            class="qc-ref-embedded"
                            :title="`内嵌在 ${e.embeddedIn} 的 pakfile 里，引擎加载地图时会自动挂载，不在 VPK 目录树里`"
                          >内嵌</span>
                          <span
                            v-else-if="!e.resolved && e.vanillaIn"
                            class="qc-ref-vanilla"
                            :title="`游戏原版自带的文件（${e.vanillaIn}），不在包里是正常的`"
                          >原版</span>
                          <span
                            v-else-if="!e.resolved"
                            class="qc-ref-missing"
                            title="包里没有这个文件，原版也没有"
                          >缺失</span>
                          <span
                            v-else-if="report?.scope && !fileByKey.has(e.to)"
                            class="qc-ref-inpart"
                            :title="`目标在合集的其他分包里，已一起质检：${e.to}`"
                          >合集内</span>
                        </li>
                      </ul>
                      <p v-else class="qc-ref-none">没有引用其他文件。</p>
                    </div>

                    <div class="qc-ref-group">
                      <p class="qc-ref-title">被引用 <span class="mono">{{ inEdges.length }}</span></p>
                      <ul v-if="inEdges.length" class="qc-ref-list">
                        <li v-for="(e, i) in inEdges" :key="`i${i}`" class="qc-ref-item">
                          <span class="qc-ref-kind" :class="e.kind">{{ refKindText[e.kind] }}</span>
                          <button
                            v-if="fileByKey.has(e.from)"
                            class="qc-ref-target qc-ref-link mono"
                            :title="`点击跳到 ${pathByKey.get(e.from) ?? e.from}`"
                            @click="jumpTo(e.from)"
                          >
                            {{ e.from }}<span class="qc-ref-jump">跳转</span>
                          </button>
                          <span v-else class="qc-ref-target mono" :title="e.from">{{ e.from }}</span>
                          <span
                            v-if="e.fromPart && !fileByKey.has(e.from)"
                            class="qc-ref-inpart"
                            :title="`引用方在合集的其他分包里：${e.fromPart}`"
                          >分包 {{ partLabel(e.fromPart) }}</span>
                          <span
                            v-if="deadKeys.has(e.from)"
                            class="qc-ref-dead"
                            title="引用它的文件自己也没人要，这条引用救不了它"
                          >
                            引用方已死
                          </span>
                        </li>
                      </ul>
                      <p v-else class="qc-ref-none">没有被任何文件引用。</p>
                    </div>
                  </template>
                  <p v-else class="qc-ref-placeholder">点击左侧目录树里的文件，查看它引用了谁、又被谁引用；成套的 MDL 与配套文件会一起列出来。</p>
                </div>
              </div>
            </template>
            <p v-else class="qc-placeholder">
              {{ loading ? "正在读取 VPK 目录树…" : "这份质检记录还没有引用图，点右下角「重新质检」生成。" }}
            </p>
          </div>

          <!-- 武器：这个 MOD 改了哪些武器 / 数值 / 声音，并带试听 -->
          <div v-show="tab === 'weapon'" class="qc-body qc-weapon">
            <p v-if="weaponLoading && !weaponReport" class="qc-placeholder">正在解析武器改动…</p>
            <template v-else-if="weaponReport">
              <p v-if="weaponReport.note" class="qc-wnote">{{ weaponReport.note }}</p>
              <p v-if="!weaponReport.weapons.length" class="qc-placeholder">没有解析到改了哪些武器。</p>

              <!-- 多把武器：二级页签切换，一次只看一把 -->
              <div v-if="weaponReport.weapons.length > 1" class="qc-wtabs" role="tablist" aria-label="选择武器">
                <button
                  v-for="(w, i) in weaponReport.weapons"
                  :key="w.key"
                  class="qc-wtab"
                  :class="{ on: weaponIndex === i }"
                  role="tab"
                  :aria-selected="weaponIndex === i"
                  :title="`${w.script}${w.changes.length ? ` · 改了 ${w.changes.length} 项` : ''}`"
                  @click="pickWeapon(i)"
                >
                  <span class="qc-wtab-name">{{ w.name }}</span>
                  <span v-if="w.changes.length" class="qc-wtab-n">{{ w.changes.length }}</span>
                </button>
              </div>

              <section v-for="info in shownWeapons" :key="info.key" class="qc-wcard">
                <header class="qc-whead">
                  <div class="qc-wtitle">
                    <span class="qc-wname">{{ info.name }}</span>
                    <span v-if="info.printName && info.printName !== info.name" class="qc-wprint">
                      {{ info.printName }}
                    </span>
                    <code class="qc-wscript" :title="info.script">{{ info.script }}</code>
                  </div>
                  <div class="qc-wtags">
                    <span v-if="info.custom" class="qc-tag custom">自定义脚本</span>
                    <button
                      v-else-if="info.scriptChanged"
                      type="button"
                      class="qc-diff-btn"
                      title="打开独立窗口，比对原版脚本与当前 MOD 脚本的差异（差异行淡黄色高亮）"
                      :disabled="diffOpening"
                      @click="openScriptDiff(info)"
                    >
                      <Icon name="code" :size="12" />
                      <span>脚本比对</span>
                      <Icon name="external" :size="11" class="qc-diff-open" />
                    </button>
                    <span v-if="info.soundOnly" class="qc-tag sound">仅替换声音</span>
                  </div>
                </header>

                <!-- 关键数值：MOD 改过的标 MOD + 红↑/绿↓，没改的标原版 -->
                <div v-if="statCells(info).length" class="qc-wstats">
                  <div v-for="st in statCells(info)" :key="st.label" class="qc-wstat" :title="st.title">
                    <div class="qc-wstat-main">
                      <span class="qc-wstat-k">{{ st.label }}</span>
                      <span class="qc-wstat-v mono">
                        {{ st.value }}<small v-if="st.unit">{{ st.unit }}</small>
                        <span
                          v-if="st.dir"
                          class="qc-arrow"
                          :class="st.dir"
                          :title="st.dir === 'up' ? '比原版增加' : '比原版减少'"
                        >{{ st.dir === "up" ? "↑" : "↓" }}</span>
                      </span>
                      <span class="qc-src" :class="st.source">{{ st.source === "mod" ? "MOD" : "原版" }}</span>
                    </div>
                    <span v-if="st.extra" class="qc-wstat-extra">{{ st.extra }}</span>
                  </div>
                </div>

                <!-- 试听台 -->
                <div v-if="hasAudition(info)" class="qc-audition">
                  <div class="qc-au-title">试听</div>
                  <template v-if="fireOptions(info).length">
                    <div v-if="fireOptions(info).length > 1" class="qc-au-row">
                      <span class="qc-au-k">开火声</span>
                      <div class="qc-chips">
                        <button
                          v-for="f in fireOptions(info)"
                          :key="f.event"
                          class="qc-chip"
                          :class="{ on: fireEvent(info)?.event === f.event }"
                          :title="`用 ${f.event} 作为连发试听的开火声`"
                          @click="firePick[info.key] = f.event"
                        >
                          {{ f.label }}
                        </button>
                      </div>
                    </div>
                    <div class="qc-au-row">
                      <span class="qc-au-k">枪数</span>
                      <input
                        class="qc-shots mono"
                        type="number"
                        min="1"
                        max="150"
                        step="1"
                        :value="shotsOf(info)"
                        aria-label="开火试听的枪数"
                        @change="setShots(info, $event)"
                      />
                      <div class="qc-chips">
                        <button
                          v-for="p in shotPresets(info)"
                          :key="p.n"
                          class="qc-chip"
                          :class="{ on: shotsOf(info) === p.n }"
                          @click="shots[info.key] = p.n"
                        >
                          {{ p.label }}
                        </button>
                      </div>
                      <span
                        class="qc-au-rate"
                        :title="
                          info.fireCycle?.autoReload
                            ? `单发装填：每发后都要装填（约 ${info.fireCycle.interval} 秒），脚本 CycleTime 只是最小间隔`
                            : `按${info.stats.cycleTime?.source === 'mod' ? ' MOD 改过的' : '原版'}射击间隔连发`
                        "
                      >
                        射速 {{ cycleRate(info) }}
                      </span>
                    </div>
                  </template>
                  <div class="qc-au-actions">
                    <button
                      v-if="fireEvent(info)"
                      class="btn btn-sm btn-primary"
                      :disabled="playingWeapon !== null"
                      @click="playFire(info)"
                    >
                      开火 {{ shotsOf(info) }} 发
                    </button>
                    <button
                      v-if="fireEvent(info) && !info.fireCycle?.autoReload"
                      class="btn btn-sm"
                      :disabled="playingWeapon !== null"
                      @click="playFireReload(info)"
                    >
                      开火 + 换弹
                    </button>
                    <button
                      v-if="reloadSounds(info).length"
                      class="btn btn-sm"
                      :disabled="playingWeapon !== null"
                      @click="playReload(info)"
                    >
                      换弹
                    </button>
                    <button
                      v-if="deploySounds(info).length"
                      class="btn btn-sm"
                      :disabled="playingWeapon !== null"
                      @click="playRole(info, 'deploy')"
                    >
                      切枪
                    </button>
                    <button
                      v-if="zoomSounds(info).length"
                      class="btn btn-sm"
                      :disabled="playingWeapon !== null"
                      @click="playRole(info, 'zoom')"
                    >
                      开镜
                    </button>
                    <button
                      v-if="playingWeapon === info.key"
                      class="btn btn-sm"
                      @click="stopPlayback"
                    >
                      ■ 停止
                    </button>
                    <span v-if="playingWeapon === info.key && playingLabel" class="qc-au-now">
                      {{ playingLabel }}…
                    </span>
                  </div>
                  <!-- 进度条 + 音量：所有试听动作共用同一条时间轴（拖动可跳到该位置）；音量与文件预览等共用一份记录 -->
                  <div class="qc-au-player">
                    <span class="qc-au-time mono" title="已播放 / 总时长">
                      {{ fmtSec(progNow) }} / {{ fmtSec(progTotal) }} 秒
                    </span>
                    <input
                      class="qc-au-seek"
                      type="range"
                      min="0"
                      :max="progTotal || 0.01"
                      step="0.01"
                      :value="progNow"
                      :disabled="playingWeapon === null || progTotal <= 0"
                      aria-label="试听播放进度"
                      :title="progTotal > 0 ? '拖动可跳到该位置' : '播放后可拖动进度'"
                      @input="onSeek"
                    />
                    <button
                      type="button"
                      class="qc-au-vol-btn"
                      :class="{ muted: volMuted || volPct === 0 }"
                      :title="volMuted ? '取消静音' : '静音'"
                      @click="toggleMute"
                    >
                      <Icon name="audio" :size="13" />
                    </button>
                    <input
                      class="qc-au-vol"
                      type="range"
                      min="0"
                      max="100"
                      step="1"
                      :value="volMuted ? 0 : volPct"
                      aria-label="试听音量"
                      title="音量"
                      @input="onVolume"
                    />
                    <span class="qc-au-vol-val mono">{{ volMuted ? 0 : volPct }}%</span>
                  </div>
                  <p v-if="playHint" class="qc-au-hint">{{ playHint }}</p>
                </div>

                <!-- 改了哪些字段 -->
                <div class="qc-wsection">
                  <div class="qc-wsec-title">改动内容</div>
                  <p v-if="info.custom" class="qc-wmuted">
                    MOD 新增的武器脚本，原版没有同名脚本，无法逐项对比。
                  </p>
                  <p v-else-if="!info.changes.length" class="qc-wmuted">
                    脚本字段和原版完全一致（数值、特效等都没改）。
                  </p>
                  <!-- 项目 / 参数两列按内容完整显示，剩余空间由两列数值平分；数值不折行，过长省略并 hover 看全 -->
                  <div v-else class="qc-wtable">
                    <span class="qc-wth">项目</span>
                    <span class="qc-wth">参数</span>
                    <span class="qc-wth">原版</span>
                    <span class="qc-wth">MOD 当前</span>
                    <template v-for="c in info.changes" :key="c.key">
                      <span class="qc-wtd qc-wchg-label">{{ c.label }}</span>
                      <code class="qc-wtd qc-wchg-key">{{ c.key }}</code>
                      <span class="qc-wtd mono qc-wchg-old" :title="c.vanilla ?? '（无）'">
                        {{ c.vanilla ?? "（无）" }}
                      </span>
                      <span
                        class="qc-wtd mono qc-wchg-new"
                        :class="{ del: c.current == null }"
                        :title="c.current == null ? '（已删除）' : c.current"
                      >
                        <template v-if="c.current == null">（已删除）</template>
                        <template v-else>{{ c.current }}</template>
                        <span
                          v-if="changeDir(c)"
                          class="qc-arrow"
                          :class="changeDir(c)"
                          :title="changeDir(c) === 'up' ? '比原版增加' : '比原版减少'"
                        >{{ changeDir(c) === "up" ? "↑" : "↓" }}</span>
                      </span>
                    </template>
                  </div>
                </div>

                <!-- 声音事件 -->
                <div class="qc-wsection">
                  <div class="qc-wsec-title">声音（{{ info.sounds.length }}）</div>
                  <p v-if="!info.sounds.length" class="qc-wmuted">没找到这把武器的声音事件。</p>
                  <template v-else>
                    <div v-for="g in groupedSounds(info)" :key="g.role" class="qc-snd-group">
                      <div class="qc-snd-role">{{ g.label }}</div>
                      <div
                        v-for="s in g.items"
                        :key="`${s.role}:${s.event}:${s.key}`"
                        class="qc-snd"
                        :class="{ missing: s.missing }"
                      >
                        <button
                          class="qc-snd-play"
                          :disabled="!playable(s) || playingWeapon !== null"
                          :title="playable(s) ? `试听 ${s.event}` : '这个事件没有可播放的音频文件'"
                          @click="playSingle(info, s)"
                        >
                          ▶
                        </button>
                        <span class="qc-snd-label">{{ s.label }}</span>
                        <span class="qc-src" :class="s.source">{{ sourceText(s.source) }}</span>
                        <code
                          class="qc-snd-event"
                          :title="s.key ? `SoundData 键名：${s.key}` : '按事件前缀补出来的事件'"
                        >
                          {{ s.event }}
                        </code>
                        <div v-if="s.waves.length" class="qc-waves">
                          <code
                            v-for="w in s.waves"
                            :key="w.path"
                            class="qc-wave"
                            :class="w.source"
                            :title="`${w.path}（${sourceText(w.source)}）`"
                          >
                            {{ waveName(w.path) }}
                          </code>
                        </div>
                        <div v-else-if="!s.missing" class="qc-wmuted">事件表里没写 wave</div>
                      </div>
                    </div>
                  </template>
                </div>
              </section>
            </template>
          </div>

          <footer class="qc-foot">
            <span class="qc-hint">{{ footHint }}</span>
            <div class="qc-actions">
              <button class="btn btn-sm" :disabled="busy || loading" @click="emit('rerun')">
                <Icon name="shield" :size="12" :class="{ spin: busy }" />
                {{ busy ? "质检中…" : report ? "重新质检" : "立即质检" }}
              </button>
              <button class="btn btn-sm" @click="emit('close')">关闭</button>
            </div>
          </footer>
        </div>
      </div>
    </Transition>
  </Teleport>
</template>

<style scoped>
.qc-overlay {
  position: fixed;
  inset: 0;
  /* 层级：抽屉 60 < 质检窗口 72 < 确认框 75 < Toast 80 */
  z-index: 72;
  display: flex;
  align-items: center;
  justify-content: center;
  /* 应用内尽量大，但四周留出余地，别贴死窗口边缘 */
  padding: 32px;
  background: var(--overlay);
  backdrop-filter: blur(3px);
}

/* 宽一些好放路径清单；高度跟内容走，装不下时正文自己滚 */
.qc-box {
  width: min(1120px, 100%);
  /* 固定高度：内容多少都在正文里滚，窗口本身不跟着抽抽 */
  height: min(680px, 100%);
  max-height: 100%;
  display: flex;
  flex-direction: column;
  border-radius: 14px;
  background: var(--panel);
  border: 1px solid var(--border-strong);
  box-shadow: var(--shadow-lg);
  overflow: hidden;
}

.qc-head {
  display: flex;
  align-items: flex-start;
  justify-content: space-between;
  gap: 10px;
  padding: 18px 26px 12px;
  border-bottom: 1px solid var(--border);
}

.icon-btn {
  width: 28px;
  height: 28px;
  border-radius: 7px;
  display: grid;
  place-items: center;
  color: var(--text-2);
}

.icon-btn:hover {
  background: var(--hover-strong);
  color: var(--text);
}

.spin {
  animation: spin 0.9s linear infinite;
}

.qc-head-text {
  min-width: 0;
}

.qc-head h3 {
  margin: 0 0 3px;
  font-size: 14.5px;
  font-weight: 600;
  color: var(--text);
}

.qc-file {
  margin: 0;
  font-size: 11.5px;
  color: var(--text-2);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.qc-name {
  color: var(--text-3);
}

/* ---- 页签 ---- */
.qc-tabs {
  display: flex;
  gap: 4px;
  padding: 0 26px;
  border-bottom: 1px solid var(--border);
  flex: 0 0 auto;
}

.qc-tab {
  position: relative;
  padding: 9px 14px 10px;
  font-size: 12px;
  color: var(--text-2);
  border-bottom: 2px solid transparent;
}

.qc-tab:hover {
  color: var(--text);
}

.qc-tab.active {
  color: var(--text);
  font-weight: 600;
  border-bottom-color: var(--accent, var(--brand));
}

.qc-tab-badge {
  display: inline-block;
  margin-left: 5px;
  padding: 0 5px;
  border-radius: 8px;
  font-size: 10px;
  line-height: 15px;
  color: var(--warn-text);
  background: var(--warn-soft);
}

/* ---- 详细页签 ---- */
.qc-detail {
  flex: 1 1 auto;
  min-height: 0;
  display: flex;
  flex-direction: column;
  padding: 12px 26px 16px;
}

.qc-detail-bar {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  flex-wrap: wrap;
  font-size: 11.5px;
  color: var(--text-2);
  margin-bottom: 10px;
}

.qc-redundant-text {
  color: var(--warn-text);
}

/* 冗余清单只是下限时的提示：跟着数字走，别另起一行打断这句统计 */
.qc-graph-partial {
  color: var(--warn-text);
  cursor: help;
}

.qc-overrides-text {
  color: var(--ok-text);
}

.qc-legend {
  display: inline-flex;
  align-items: center;
  gap: 2px;
  color: var(--text-3);
}

/**
 * 图例每一项都是筛选开关。
 *
 * 从「带色点的说明文字」升级成按钮后，默认态要压得比正文还轻（不然七个按钮
 * 抢走眼睛），只在 hover / 选中时浮起来。
 */
.qc-legend-btn {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  padding: 2px 6px;
  border: 0;
  border-radius: 5px;
  background: transparent;
  color: inherit;
  font: inherit;
  font-size: 10px;
  line-height: 16px;
  cursor: pointer;
}

/* 按钮里的点靠 gap 定位，不再需要原来给行内文字留的左外边距 */
.qc-legend-btn .qc-legend-dot {
  margin-left: 0;
}

.qc-legend-btn:hover {
  background: var(--hover);
  color: var(--text-2);
}

.qc-legend-btn.on {
  background: var(--hover-strong);
  color: var(--text);
  box-shadow: inset 0 0 0 1px var(--border);
}

.qc-legend-dot {
  display: inline-block;
  width: 7px;
  height: 7px;
  border-radius: 2px;
  margin-left: 6px;
}

.qc-legend-dot.model { background: var(--accent, var(--brand)); }
.qc-legend-dot.companion { background: var(--info-text, var(--accent)); }
.qc-legend-dot.overrides { background: var(--ok); }
.qc-legend-dot.referenced { background: var(--text-3); }
.qc-legend-dot.redundant { background: var(--warn); }
.qc-legend-dot.missing { background: var(--danger); }
.qc-legend-dot.foreign { background: var(--info-text); }
.qc-legend-dot.backup { background: var(--accent-2, #7c3aed); }
.qc-legend-dot.entry { background: var(--accent, var(--brand)); }
.qc-legend-dot.script { background: var(--info-text); }
.qc-legend-dot.map { background: var(--info-text); }
.qc-legend-dot.cc { background: var(--accent-2, #7c3aed); }

.qc-detail-panes {
  flex: 1 1 auto;
  min-height: 0;
  display: grid;
  grid-template-columns: minmax(240px, 42%) 1fr;
  gap: 12px;
}

.qc-tree {
  flex: 1 1 auto;
  min-height: 0;
  overflow-y: auto;
  overscroll-behavior: contain;
  border: 1px solid var(--border);
  border-radius: 8px;
  padding: 4px 0;
  background: var(--fill);
}

/* 树上方那条工具行：文件数在左，展开/收起在右，和 VPK 工具箱结构树同一套交互 */
.qc-tree-wrap {
  display: flex;
  flex-direction: column;
  min-height: 0;
  gap: 5px;
}

.qc-tree-bar {
  flex: 0 0 auto;
  display: flex;
  align-items: center;
  gap: 10px;
  padding: 0 4px 0 1px;
  font-size: 11px;
  color: var(--text-3);
}

.qc-tree-actions {
  flex: 0 0 auto;
  display: inline-flex;
  align-items: center;
  gap: 10px;
  margin-left: auto;
}

.qc-link {
  display: inline-flex;
  align-items: center;
  gap: 3px;
  border: 0;
  padding: 0;
  background: transparent;
  font-size: 11px;
  color: var(--text-3);
  cursor: pointer;
}

.qc-link:hover:not(:disabled) {
  color: var(--accent-text, var(--accent));
}

.qc-link:disabled {
  opacity: 0.45;
  cursor: default;
}

.qc-tree-row {
  display: flex;
  align-items: center;
  gap: 4px;
  width: 100%;
  text-align: left;
  padding: 3px 8px;
  font-size: 11.5px;
  color: var(--text-2);
  white-space: nowrap;
  /* 同一套文件用左侧色条连起来，不额外占横向空间 */
  border-left: 2px solid transparent;
}

.qc-tree-row:hover {
  background: var(--hover);
  color: var(--text);
}

.qc-tree-row.folder {
  color: var(--text);
}

.qc-tree-row.selected {
  background: var(--hover-strong);
  color: var(--text);
}

.qc-tree-row.in-set {
  border-left-color: var(--info-line, var(--accent, var(--brand)));
}

.qc-tree-row.model-host {
  color: var(--text);
  font-weight: 600;
}

.qc-tree-caret {
  width: 11px;
  flex: 0 0 11px;
  color: var(--text-3);
}

.qc-tree-name {
  overflow: hidden;
  text-overflow: ellipsis;
  min-width: 0;
}

/* 一行里可能同时有「覆盖 / 引用 / 主件 / 冗余」几个标签，靠容器把它们推到右边 */
.qc-tags {
  flex: 0 0 auto;
  margin-left: auto;
  display: inline-flex;
  align-items: center;
  gap: 3px;
}

.qc-tag {
  flex: 0 0 auto;
  font-size: 9px;
  line-height: 14px;
  padding: 0 4px;
  border-radius: 3px;
  white-space: nowrap;
}

.qc-tag.companion {
  color: var(--info-text, var(--accent));
  background: var(--info-soft, var(--fill));
}

.qc-tag.model {
  color: var(--accent, var(--brand));
  background: var(--info-soft, var(--fill));
}

.qc-tag.overrides {
  color: var(--ok-text);
  background: var(--ok-soft);
}

/* 入口：品牌色，和图例同色；区别于「覆盖」的绿与「备份」的紫 */
.qc-tag.entry {
  color: var(--accent, var(--brand));
  background: var(--info-soft, var(--fill));
}

/* 脚本：信息蓝，和「入口」的品牌色区分开 */
.qc-tag.script {
  color: var(--info-text);
  background: var(--info-soft, var(--fill));
}

/* 地图：信息蓝 */
.qc-tag.map {
  color: var(--info-text);
  background: var(--info-soft, var(--fill));
}

/* 颜色校正：和「备份」同一套紫色 */
.qc-tag.cc {
  color: var(--accent-2, #7c3aed);
  background: var(--info-soft, var(--fill));
}

/* 音频缓存：信息蓝，和「模型」「脚本」同一套，只是多一种文件类型 */
.qc-tag.audio {
  color: var(--info-text);
  background: var(--info-soft, var(--fill));
}

.qc-tag.referenced {
  color: var(--text-2);
  background: var(--hover-strong, var(--fill));
}

.qc-tag.redundant {
  color: var(--warn-text);
  background: var(--warn-soft);
}

/* 元数据：比「引用」再淡一档，是一句说明而不是一条警告 */
.qc-tag.note {
  color: var(--text-3);
  background: var(--hover-strong, var(--fill));
}

/* 游戏不读：蓝色 info，和琥珀的「冗余」拉开距离——两者都白带，成因不一样 */
.qc-tag.info {
  color: var(--info-text);
  background: var(--info-soft);
}

/* 备份：和图例同一颜色；具体是哪个原版文件放在右侧说明里，标签只写「备份」 */
.qc-tag.backup {
  color: var(--accent-2, #7c3aed);
  background: var(--info-soft, var(--fill));
}

.qc-refpanel {
  min-height: 0;
  overflow-y: auto;
  overscroll-behavior: contain;
  border: 1px solid var(--border);
  border-radius: 8px;
  padding: 12px 14px;
  background: var(--fill);
}

.qc-ref-placeholder,
.qc-ref-none {
  font-size: 12px;
  color: var(--text-3);
  line-height: 1.6;
}

.qc-ref-head {
  padding-bottom: 10px;
  border-bottom: 1px solid var(--border);
}

.qc-ref-path {
  margin: 0;
  font-size: 12px;
  color: var(--text);
  word-break: break-all;
}

.qc-ref-badges {
  display: flex;
  flex-wrap: wrap;
  gap: 5px;
  margin-top: 7px;
}

.qc-ref-badge {
  font-size: 10.5px;
  padding: 2px 6px;
  border-radius: 4px;
  color: var(--text-2);
  background: var(--panel);
  border: 1px solid var(--border);
}

.qc-ref-badge.companion {
  color: var(--info-text, var(--accent));
  border-color: var(--info-line, var(--border));
}

.qc-ref-badge.model {
  color: var(--accent, var(--brand));
  border-color: var(--info-line, var(--border));
}

.qc-ref-badge.redundant {
  color: var(--warn-text);
  background: var(--warn-soft);
  border-color: var(--warn-line);
}

.qc-ref-badge.overrides {
  color: var(--ok-text);
  background: var(--ok-soft);
  border-color: var(--ok-line);
}

.qc-ref-badge.entry {
  color: var(--accent, var(--brand));
  background: var(--info-soft, var(--fill));
  border-color: var(--info-line, var(--border));
}

.qc-ref-badge.script {
  color: var(--info-text);
  background: var(--info-soft, var(--fill));
  border-color: var(--info-line, var(--border));
}

.qc-ref-badge.map {
  color: var(--info-text);
  background: var(--info-soft, var(--fill));
  border-color: var(--info-line, var(--border));
}

.qc-ref-badge.cc {
  color: var(--accent-2, #7c3aed);
  background: var(--info-soft, var(--fill));
  border-color: var(--info-line, var(--border));
}

.qc-ref-badge.audio {
  color: var(--info-text);
  background: var(--info-soft, var(--fill));
  border-color: var(--info-line, var(--border));
}

.qc-ref-badge.referenced {
  color: var(--text-2);
}

.qc-ref-note-ok {
  color: var(--ok-text);
}

.qc-ref-note-ok b {
  font-weight: 500;
}

.qc-ref-note {
  margin: 8px 0 0;
  font-size: 11px;
  line-height: 1.6;
  color: var(--text-3);
}

.qc-ref-note code {
  font-family: var(--mono, monospace);
}

.qc-ref-group {
  margin-top: 14px;
}

.qc-set-group {
  padding: 9px 10px;
  border-radius: 7px;
  background: var(--fill);
  border: 1px solid var(--info-line, var(--border));
}

.qc-ref-title {
  margin: 0 0 6px;
  font-size: 11px;
  letter-spacing: 0.4px;
  color: var(--text-3);
  font-weight: 600;
}

.qc-ref-list {
  list-style: none;
  margin: 0;
  padding: 0;
  display: flex;
  flex-direction: column;
  gap: 4px;
}

.qc-ref-item {
  display: flex;
  align-items: center;
  gap: 6px;
  padding: 5px 7px;
  border-radius: 5px;
  background: var(--panel);
  border: 1px solid var(--border);
  font-size: 11px;
}

.qc-ref-item.set-item.current {
  border-color: var(--info-line, var(--border));
  background: var(--info-soft, var(--panel));
}

.qc-set-link {
  border: 0;
  padding: 0;
  background: none;
  text-align: left;
  cursor: pointer;
}

.qc-set-link:hover {
  color: var(--accent, var(--brand));
}

.qc-ref-kind {
  flex: 0 0 auto;
  font-size: 9.5px;
  padding: 1px 4px;
  border-radius: 3px;
  color: var(--text-2);
  background: var(--fill);
}

.qc-ref-kind.companion {
  color: var(--info-text, var(--accent));
}

.qc-ref-kind.model {
  color: var(--accent, var(--brand));
}

.qc-ref-kind.colorCorrection {
  color: var(--accent-2, #7c3aed);
}

.qc-ref-kind.bspSkybox {
  color: var(--info-text, var(--accent));
}

.qc-ref-kind.bspSound {
  color: var(--ok-text, #15803d);
}

.qc-ref-kind.bspModel {
  color: var(--accent, var(--brand));
}

.qc-ref-kind.bspScript {
  color: var(--info-text, var(--accent));
}

.qc-ref-kind.bspScene {
  color: var(--text-2);
}

.qc-ref-kind.pcfMaterial {
  color: var(--ok-text, #15803d);
}

.qc-ref-kind.mdlModel {
  color: var(--accent, var(--brand));
}


/* 「同一套文件」路径右端的类型签（DX9 顶点索引 / 顶点数据 / 物理碰撞…）：
   比左边的 主件/配套 更淡，只补一句「这是什么」，不跟路径抢宽度 */
.qc-file-kind {
  flex: 0 0 auto;
  font-size: 10px;
  padding: 1px 5px;
  border-radius: 3px;
  color: var(--text-2);
  background: var(--fill);
  border: 1px solid var(--border);
  white-space: nowrap;
}

.qc-ref-target {
  flex: 1 1 auto;
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  color: var(--text);
  /* 路径字号统一写在这里：可点的 button 和不可点的 span 必须是同一号字。
     之前 button.qc-ref-link 里的 `font: inherit` 把字号覆盖成行高（11px），
     而 span 走 .mono 的 12px，同一列路径看着一大一小。 */
  font-family: var(--mono, ui-monospace, monospace);
  font-size: 12px;
  letter-spacing: -0.2px;
}

/* 能跳过去的引用目标：做成按钮，但长得还是一条路径，只多一个「跳转」提示 */
.qc-ref-link {
  display: inline-flex;
  align-items: center;
  gap: 5px;
  border: 0;
  padding: 0;
  background: none;
  text-align: left;
  cursor: pointer;
  color: var(--text);
}

.qc-ref-link:hover {
  color: var(--accent-text, var(--accent));
}

.qc-ref-jump {
  flex: 0 0 auto;
  font-size: 9px;
  padding: 0 3px;
  border-radius: 3px;
  color: var(--accent-text, var(--accent));
  background: var(--accent-soft, var(--fill));
  opacity: 0;
  transition: opacity 0.12s;
}

.qc-ref-link:hover .qc-ref-jump,
.qc-ref-link:focus-visible .qc-ref-jump {
  opacity: 1;
}

.qc-ref-missing {
  flex: 0 0 auto;
  font-size: 9.5px;
  color: var(--danger-text);
}

/* 目标不在包里、但原版自带：正常引用，别和真缺失混为一谈 */
.qc-ref-vanilla {
  flex: 0 0 auto;
  font-size: 9.5px;
  color: var(--info-text, var(--muted-text));
}

/* 目标内嵌在 BSP 的 pakfile 里：也不在 VPK 目录树里，但不是缺失 */
.qc-ref-embedded {
  flex: 0 0 auto;
  font-size: 9.5px;
  color: var(--accent-2, var(--info-text));
}

/* 合集联合质检：跨包引用命中的目标 / 来自其他分包的引用方 */
.qc-ref-inpart {
  flex: 0 0 auto;
  font-size: 9.5px;
  color: var(--accent-2, var(--info-text));
}

/* 引用方自己是冗余的：这条边在引擎里等于不存在 */
.qc-ref-dead {
  flex: 0 0 auto;
  font-size: 9.5px;
  color: var(--warn-text);
}

.qc-body {
  padding: 14px 26px 18px;
  overflow-y: auto;
  flex: 1 1 auto;
  min-height: 0;
}

.qc-verdict {
  display: flex;
  align-items: center;
  gap: 8px;
  flex-wrap: wrap;
}

.qc-badge {
  font-size: 12px;
  font-weight: 600;
  padding: 3px 9px;
  border-radius: 4px;
  color: var(--text-2);
  background: var(--fill);
  border: 1px solid var(--border);
}

.qc-verdict.ok .qc-badge {
  color: var(--ok-text);
  background: var(--ok-soft);
  border-color: var(--ok-soft);
}

.qc-verdict.warn .qc-badge {
  color: var(--warn-text);
  background: var(--warn-soft);
  border-color: var(--warn-soft);
}

.qc-verdict.invalid .qc-badge {
  color: var(--danger-text);
  background: var(--danger-soft);
  border-color: var(--danger-line);
}

.qc-when {
  font-size: 11.5px;
  color: var(--text-2);
}

/* 合集联合质检说明：这次是把同合集的分包并成一张引用图算的 */
.qc-scope {
  margin: 6px 0 0;
  font-size: 11.5px;
  color: var(--text-2);
}

.qc-scope-tag {
  margin-left: 8px;
  font-size: 10.5px;
  padding: 1px 6px;
  border-radius: 4px;
  color: var(--text-2);
  background: var(--fill);
  border: 1px solid var(--border);
}

.qc-note {
  margin: 8px 0 0;
  font-size: 12px;
  line-height: 1.6;
  color: var(--text-2);
}

.qc-stats {
  display: grid;
  /* 计数格别跟着窗口拉长：宽屏时一格里只有两三个字，摊开反而更难扫 */
  grid-template-columns: repeat(auto-fit, minmax(112px, 168px));
  gap: 8px;
  margin-top: 12px;
}

.qc-stat {
  display: flex;
  flex-direction: column;
  gap: 2px;
  padding: 7px 9px;
  border-radius: 7px;
  background: var(--fill);
  border: 1px solid var(--border);
}

.qc-stat-label {
  font-size: 10px;
  letter-spacing: 0.4px;
  color: var(--text-3);
}

.qc-stat-num {
  display: flex;
  align-items: baseline;
  gap: 5px;
  /* 数字长起来（「38 / 77」加体积）时别把格子撑破 */
  min-width: 0;
}

.qc-stat-value {
  font-size: 13px;
  color: var(--text);
}

.qc-stat-size {
  /* 体积 + 百分比顶到右边去，和左边那个数字保持一列对齐，方便逐格对比 */
  margin-left: auto;
  font-size: 10px;
  color: var(--text-3);
  white-space: nowrap;
}

.qc-stat.warn .qc-stat-value {
  color: var(--warn-text);
}

.qc-stat.bad .qc-stat-value {
  color: var(--danger-text);
}

.qc-section {
  margin: 16px 0 8px;
  font-size: 11px;
  letter-spacing: 1.2px;
  text-transform: uppercase;
  color: var(--text-3);
  font-weight: 600;
}

.qc-issues {
  list-style: none;
  margin: 0;
  padding: 0;
  /* 两列瀑布流，卡片按内容高度自然堆叠：以前用 grid，同一行里最高的一张
     会把矮卡片所在的格子一起撑高，中间留出一大块空白（见发现卡片那栏）。
     columns 没有「行」的概念，卡片之间只留 column-gap，不再有对齐空隙。 */
  columns: 2;
  column-gap: 10px;
}

/* 只有一张卡时别留半边空列，让它占满整行 */
.qc-issues:has(> .qc-issue:only-child) {
  columns: 1;
}

.qc-issues > .qc-issue {
  /* 一张卡片不能被拆到两列；margin-bottom 就是卡片之间的间距 */
  break-inside: avoid;
  margin: 0 0 10px;
}

.qc-issue {
  padding: 9px 11px;
  border-radius: 7px;
  background: var(--fill);
  border: 1px solid var(--border);
}

.qc-issue.qc-error {
  border-color: var(--danger-line);
  background: var(--danger-soft);
}

.qc-issue.qc-warn {
  border-color: var(--warn-line);
  background: var(--warn-soft);
}

.qc-issue-head {
  display: flex;
  align-items: center;
  gap: 6px;
}

.qc-dot {
  width: 6px;
  height: 6px;
  border-radius: 50%;
  background: var(--text-2);
  flex: 0 0 auto;
}

.qc-issue.qc-error .qc-dot {
  background: var(--danger);
}

.qc-issue.qc-warn .qc-dot {
  background: var(--warn);
}

.qc-title {
  font-size: 12.5px;
  font-weight: 600;
  color: var(--text);
}

.qc-count {
  margin-left: auto;
  font-size: 10.5px;
  color: var(--text-2);
}

.qc-issue-detail {
  margin: 5px 0 0;
  font-size: 12px;
  line-height: 1.65;
  color: var(--text-2);
}

/* 路径一行一条：包内路径本来就长，挤成一行读不动 */
.qc-samples {
  margin: 7px 0 0;
  padding: 0;
  list-style: none;
  font-size: 10.5px;
  line-height: 1.7;
  color: var(--text-3);
  /* 几百条路径（`materials/materials/` 那种整目录写错）别把卡片撑成一面墙：
     限制单条问题的高度，多出来的在里面滚 */
  max-height: 186px;
  overflow-y: auto;
  overscroll-behavior: contain;
  padding-right: 4px;
}

.qc-sample {
  padding-left: 10px;
  position: relative;
  /* 超长就省略，鼠标停上去看完整的（title） */
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}

.qc-sample::before {
  content: "";
  position: absolute;
  left: 2px;
  top: 0.85em;
  width: 2px;
  height: 2px;
  border-radius: 50%;
  background: currentColor;
  opacity: 0.5;
}

.qc-sample-more {
  color: var(--text-4, var(--text-3));
  opacity: 0.85;
}

.qc-empty-note {
  margin: 14px 0 0;
  font-size: 12px;
  color: var(--text-2);
}

.qc-placeholder {
  margin: 18px 0;
  font-size: 12.5px;
  color: var(--text-3);
  text-align: center;
}

.qc-foot {
  display: flex;
  align-items: center;
  gap: 10px;
  padding: 12px 26px 14px;
  border-top: 1px solid var(--border);
}

.qc-hint {
  font-size: 11px;
  color: var(--text-3);
}

.qc-actions {
  margin-left: auto;
  display: flex;
  gap: 6px;
}

/* ---- 武器页签：改动 + 数值 + 试听 ---- */
.qc-tab-badge.weapon {
  color: var(--accent-text, var(--accent, var(--brand)));
  background: var(--accent-soft, var(--fill));
}

.qc-wnote {
  margin: 0 0 10px;
  font-size: 11.5px;
  color: var(--warn-text);
}

/* 多武器时的二级页签 */
.qc-wtabs {
  display: flex;
  flex-wrap: wrap;
  gap: 5px;
  margin-bottom: 10px;
  padding-bottom: 8px;
  border-bottom: 1px solid var(--border);
}

.qc-wtab {
  display: inline-flex;
  align-items: center;
  gap: 5px;
  padding: 4px 10px;
  border: 1px solid var(--border);
  border-radius: 7px;
  background: var(--fill);
  color: var(--text-2);
  font-size: 11.5px;
  line-height: 1.3;
  white-space: nowrap;
}

.qc-wtab:hover {
  color: var(--text);
  border-color: var(--border-strong, var(--border));
}

.qc-wtab.on {
  color: var(--accent-text, var(--accent, var(--brand)));
  border-color: var(--accent, var(--brand));
  background: var(--accent-soft, var(--fill));
  font-weight: 600;
}

.qc-wtab-n {
  min-width: 16px;
  padding: 0 4px;
  border-radius: 999px;
  font-size: 9.5px;
  line-height: 15px;
  text-align: center;
  font-weight: 500;
  color: var(--text-3);
  background: var(--hover-strong, var(--panel));
}

.qc-wtab.on .qc-wtab-n {
  color: var(--accent-text, var(--accent, var(--brand)));
  background: var(--panel);
}

.qc-wcard {
  border: 1px solid var(--border);
  border-radius: 10px;
  background: var(--fill);
  padding: 12px 14px 14px;
  margin-bottom: 12px;
}

.qc-whead {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 10px;
  flex-wrap: wrap;
}

.qc-wtitle {
  display: flex;
  align-items: baseline;
  gap: 8px;
  flex-wrap: wrap;
  min-width: 0;
}

.qc-wname {
  font-size: 13.5px;
  font-weight: 600;
  color: var(--text);
}

.qc-wprint {
  font-size: 11px;
  color: var(--text-3);
}

.qc-wscript {
  font-size: 10.5px;
  color: var(--text-3);
  font-family: var(--mono, ui-monospace, monospace);
}

.qc-wtags {
  display: flex;
  align-items: center;
  gap: 5px;
  flex-wrap: wrap;
}

.qc-tag {
  font-size: 10px;
  line-height: 16px;
  padding: 0 6px;
  border-radius: 4px;
  color: var(--text-2);
  background: var(--hover-strong, var(--fill));
  border: 1px solid var(--border);
}

/* 「脚本比对」是动作按钮，不是标签：白底实边 + 轻微投影，与全局 .btn 家族同一语言；
   配色沿用差异语义的琥珀色，一眼能和旁边的「自定义脚本 / 仅替换声音」标签区分开 */
.qc-diff-btn {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  height: 24px;
  padding: 0 8px 0 8px;
  border-radius: 7px;
  border: 1px solid var(--warn-line, var(--border));
  background: var(--panel);
  color: var(--warn-text);
  font-family: inherit;
  font-size: 11.5px;
  font-weight: 500;
  line-height: 1;
  white-space: nowrap;
  cursor: pointer;
  box-shadow: 0 1px 2px rgba(22, 27, 37, 0.07);
  transition: background 0.13s, border-color 0.13s, color 0.13s, box-shadow 0.13s,
    transform 0.1s;
}

.qc-diff-btn:hover:not(:disabled) {
  background: var(--warn-soft);
  border-color: var(--warn);
  box-shadow: 0 2px 6px rgba(22, 27, 37, 0.1);
}

.qc-diff-btn:active:not(:disabled) {
  transform: translateY(1px);
  box-shadow: none;
}

.qc-diff-btn:focus-visible {
  outline: 2px solid color-mix(in srgb, var(--warn) 55%, transparent);
  outline-offset: 2px;
}

.qc-diff-btn:disabled {
  opacity: 0.5;
  cursor: default;
}

.qc-diff-btn .qc-diff-open {
  opacity: 0.7;
  margin-left: 1px;
}

.qc-tag.custom {
  color: var(--info-text, var(--accent));
  background: var(--info-soft, var(--fill));
  border-color: transparent;
}

.qc-tag.sound {
  color: var(--ok-text);
  background: var(--ok-soft);
  border-color: transparent;
}

.qc-wstats {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(150px, 1fr));
  gap: 6px;
  margin-top: 10px;
}

.qc-wstat {
  display: flex;
  flex-direction: column;
  gap: 3px;
  padding: 6px 8px;
  border: 1px solid var(--border);
  border-radius: 7px;
  background: var(--panel);
}

.qc-wstat-main {
  display: flex;
  align-items: baseline;
  gap: 6px;
  white-space: nowrap;
  min-width: 0;
}

.qc-wstat-k {
  font-size: 10.5px;
  color: var(--text-2);
}

.qc-wstat-v {
  font-size: 12.5px;
  font-weight: 600;
  color: var(--text);
}

.qc-wstat-v small {
  margin-left: 2px;
  font-size: 10px;
  font-weight: 400;
  color: var(--text-3);
}

.qc-wstat .qc-src {
  margin-left: auto;
}

.qc-wstat-extra {
  font-size: 10px;
  color: var(--text-3);
}

.qc-src {
  flex: 0 0 auto;
  font-size: 9.5px;
  line-height: 14px;
  padding: 0 4px;
  border-radius: 3px;
}

.qc-src.mod {
  color: var(--warn-text);
  background: var(--warn-soft);
}

.qc-src.vanilla {
  color: var(--text-2);
  background: var(--hover-strong, var(--fill));
}

.qc-src.missing {
  color: var(--danger-text);
  background: var(--danger-soft);
}

/* 数值增减标记：增加红色 ↑、减少绿色 ↓（A 股习惯：红涨绿跌） */
.qc-arrow {
  display: inline-block;
  margin-left: 3px;
  font-size: 11px;
  font-weight: 700;
  line-height: 1;
  vertical-align: 0.05em;
}

.qc-arrow.up {
  color: var(--danger-text);
}

.qc-arrow.down {
  color: var(--ok-text);
}

/* 试听台 */
.qc-audition {
  margin-top: 10px;
  padding: 9px 10px 10px;
  border: 1px solid var(--accent-line, var(--border));
  border-radius: 8px;
  background: var(--panel);
}

.qc-au-title {
  margin-bottom: 6px;
  font-size: 11px;
  font-weight: 600;
  color: var(--text);
}

.qc-au-row {
  display: flex;
  align-items: center;
  gap: 8px;
  flex-wrap: wrap;
  margin-bottom: 6px;
}

.qc-au-k {
  min-width: 40px;
  font-size: 10.5px;
  color: var(--text-2);
}

.qc-chips {
  display: inline-flex;
  gap: 4px;
  flex-wrap: wrap;
}

.qc-chip {
  font-size: 10.5px;
  padding: 2px 8px;
  border-radius: 999px;
  border: 1px solid var(--border);
  background: var(--fill);
  color: var(--text-2);
}

.qc-chip:hover {
  color: var(--text);
  border-color: var(--border-strong, var(--border));
}

.qc-chip.on {
  color: var(--accent-text, var(--accent, var(--brand)));
  border-color: var(--accent, var(--brand));
  background: var(--accent-soft, var(--fill));
  font-weight: 600;
}

.qc-shots {
  width: 58px;
  height: 24px;
  padding: 0 6px;
  border: 1px solid var(--border);
  border-radius: 6px;
  background: var(--fill);
  color: var(--text);
  font-size: 11.5px;
}

.qc-au-rate {
  margin-left: auto;
  font-size: 10.5px;
  color: var(--text-3);
}

.qc-au-actions {
  display: flex;
  align-items: center;
  gap: 6px;
  flex-wrap: wrap;
  margin-top: 8px;
}

.qc-au-now {
  font-size: 11px;
  color: var(--accent-text, var(--accent, var(--brand)));
}

.qc-au-hint {
  margin: 6px 0 0;
  font-size: 11px;
  color: var(--warn-text);
}

/* 试听进度条 + 音量 */
.qc-au-player {
  display: flex;
  align-items: center;
  gap: 8px;
  margin-top: 9px;
  padding-top: 8px;
  border-top: 1px dashed var(--border);
}

.qc-au-time {
  flex: 0 0 auto;
  min-width: 92px;
  font-size: 10.5px;
  color: var(--text-2);
  font-variant-numeric: tabular-nums;
}

.qc-au-seek {
  flex: 1 1 auto;
  min-width: 80px;
  height: 4px;
  accent-color: var(--accent, var(--brand));
  cursor: pointer;
}

.qc-au-seek:disabled {
  cursor: default;
  opacity: 0.55;
}

.qc-au-vol-btn {
  flex: 0 0 auto;
  display: inline-grid;
  place-items: center;
  width: 24px;
  height: 24px;
  padding: 0;
  border: 1px solid var(--border);
  border-radius: 6px;
  background: var(--panel-2, var(--fill));
  color: var(--text-2);
  cursor: pointer;
  transition: color 0.12s, border-color 0.12s;
}

.qc-au-vol-btn:hover {
  color: var(--text);
  border-color: var(--accent-line, var(--border));
}

.qc-au-vol-btn.muted {
  color: var(--text-3);
  opacity: 0.6;
}

.qc-au-vol {
  flex: 0 0 72px;
  width: 72px;
  height: 4px;
  accent-color: var(--accent, var(--brand));
  cursor: pointer;
}

.qc-au-vol-val {
  flex: 0 0 auto;
  min-width: 30px;
  text-align: right;
  font-size: 10px;
  color: var(--text-3);
  font-variant-numeric: tabular-nums;
}

/* 改动内容 */
.qc-wsection {
  margin-top: 12px;
}

.qc-wsec-title {
  margin-bottom: 5px;
  font-size: 11px;
  font-weight: 600;
  color: var(--text-2);
}

.qc-wmuted {
  margin: 2px 0;
  font-size: 11px;
  color: var(--text-3);
}

/* 改动内容：项目 / 参数两列按内容宽度完整显示，原版 / MOD 当前平分剩余空间；所有单元格都不折行 */
.qc-wtable {
  display: grid;
  grid-template-columns: max-content max-content minmax(0, 1fr) minmax(0, 1fr);
  column-gap: 18px;
  align-items: baseline;
  width: 100%;
  font-size: 11px;
}

.qc-wth {
  padding: 3px 0 4px;
  font-size: 11px;
  font-weight: 500;
  color: var(--text-3);
  border-bottom: 1px solid var(--border);
  white-space: nowrap;
}

.qc-wtd {
  min-width: 0;
  padding: 4px 0;
  border-bottom: 1px solid var(--border);
  color: var(--text-2);
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}

/* 最后一行（最后 4 个单元格）不要底边框 */
.qc-wtd:nth-last-child(-n + 4) {
  border-bottom: 0;
}

.qc-wchg-label {
  color: var(--text);
}

.qc-wchg-key {
  font-size: 10px;
  color: var(--text-3);
  font-family: var(--mono, ui-monospace, monospace);
}

.qc-wchg-old {
  color: var(--text-3);
}

.qc-wchg-new {
  color: var(--text);
  font-weight: 600;
}

.qc-wchg-new.del {
  color: var(--danger-text);
}

/* 声音列表 */
.qc-snd-group {
  margin-bottom: 6px;
}

.qc-snd-role {
  margin: 4px 0 2px;
  font-size: 10.5px;
  color: var(--text-3);
}

.qc-snd {
  display: flex;
  align-items: center;
  gap: 6px;
  flex-wrap: wrap;
  padding: 4px 0;
  border-bottom: 1px dashed var(--border);
}

.qc-snd:last-child {
  border-bottom: 0;
}

.qc-snd.missing {
  opacity: 0.65;
}

.qc-snd-play {
  flex: 0 0 auto;
  width: 20px;
  height: 20px;
  border-radius: 50%;
  display: grid;
  place-items: center;
  font-size: 8px;
  border: 1px solid var(--border);
  background: var(--panel);
  color: var(--text-2);
}

.qc-snd-play:hover:not(:disabled) {
  color: var(--accent, var(--brand));
  border-color: var(--accent, var(--brand));
}

.qc-snd-play:disabled {
  opacity: 0.4;
  cursor: default;
}

.qc-snd-label {
  min-width: 72px;
  font-size: 11.5px;
  color: var(--text);
}

.qc-snd-event {
  font-size: 10.5px;
  color: var(--text-2);
  font-family: var(--mono, ui-monospace, monospace);
}

.qc-waves {
  flex: 1 1 220px;
  display: flex;
  gap: 4px;
  flex-wrap: wrap;
  justify-content: flex-end;
}

.qc-wave {
  font-size: 10px;
  padding: 1px 5px;
  border-radius: 4px;
  font-family: var(--mono, ui-monospace, monospace);
  background: var(--hover-strong, var(--fill));
  color: var(--text-2);
}

.qc-wave.mod {
  color: var(--warn-text);
  background: var(--warn-soft);
}

.qc-wave.vanilla {
  color: var(--text-2);
}

.qc-wave.missing {
  color: var(--danger-text);
  background: var(--danger-soft);
}

.mono {
  font-family: var(--mono, ui-monospace, monospace);
}
</style>
