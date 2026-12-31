<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from "vue";
import type { ComponentPublicInstance, CSSProperties } from "vue";
import { listen } from "@tauri-apps/api/event";
import { api, IS_TAURI, toMessage } from "@/api";
import ContextMenu from "@/components/ContextMenu.vue";
import Icon from "@/components/Icon.vue";
import ModCard from "@/components/ModCard.vue";
import ModTable from "@/components/ModTable.vue";
import ModListsDialog from "@/components/ModListsDialog.vue";
import QcDialog from "@/components/QcDialog.vue";
import UpdateModsDialog from "@/components/UpdateModsDialog.vue";
import GroupCard from "@/components/GroupCard.vue";
import TagFilterPopover from "@/components/TagFilterPopover.vue";
import { useLibrary } from "@/composables/useLibrary";
import { useGridWindow } from "@/composables/useGridWindow";
import { useConflicts } from "@/composables/useConflicts";
import { useVerifyOne } from "@/composables/useVerifyOne";
import { useVerify } from "@/composables/useVerify";
import { usePrefs } from "@/composables/usePrefs";
import { useToast } from "@/composables/useToast";
import { ask } from "@/composables/useConfirm";
import { confirmBulk } from "@/composables/useBulkConfirm";
import { promptText } from "@/composables/usePrompt";
import type { ContextMenuItem } from "@/context-menu";
import { translateTag } from "@/tags";
import type { FilterKey, ListItem, ModEntry, ModGroup, ModList, ModUpdate, QcReport } from "@/types";
import { archiveWarning, formatBytes, formatRelative, isLocalMod } from "@/utils";

const emit = defineEmits<{
  (e: "open-detail", mod: ModEntry): void;
  (e: "toggle", mod: ModEntry): void;
  (e: "create-library"): void;
  (e: "goto", view: "downloads"): void;
}>();

const toast = useToast();
/** 右下角那块进度浮层（右键 / 合集「校验」走它，单条即时反馈） */
const hud = useVerifyOne();
/** 后台批量校验（工具栏「校验」走它）：多线程、可停止、进度在下载页 */
const { start: startVerifyJob, running: verifyJobRunning } = useVerify();

const {
  mods,
  libraryMods,
  visibleMods,
  patchMods,
  query,
  filter,
  sort,
  scanning,
  scanProgress,
  toggleProgress,
  firstLoad,
  location,
  warnings,
  enabledCount,
  disabledCount,
  totalSize,
  lastScan,
  refresh,
  detectGame,
  openAddonsDir,
  openGameAddonsDir,
  settings,
  isBusy,
  activeLibrary,
  isGameLibrary,
  tagFilter,
  allTags,
  tagLang,
  tagSource,
  rename,
  reorder,
  saveOrder,
  deleteMod,
  deleteMods,
  setTagFilter,
  displayTitle,
  toggle,
  groups,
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
} = useLibrary();

const { viewMode, viewModes, setViewMode } = usePrefs();
/** 大图 / 小卡片都算卡片模式：卡片模式下不提供勾选，批量操作只作用于单卡或整库 */
const isCardMode = computed(() => viewMode.value !== "list");
const { detect: detectConflicts, running: conflictsRunning } = useConflicts();
const showWarnings = ref(false);
/** MOD 清单弹窗（多套清单 + 二维码分享） */
const showLists = ref(false);

/**
 * 启动游戏：跟工具箱右上角那颗是同一件事。
 *
 * 后端不管有没有参数都直接执行 left4dead2.exe（走 Steam 协议会把 Steam 里的
 * 启动选项也带上，清空参数就该是一个参数都不带）。只有直接执行走不通时才退回协议，
 * 那时 report.note 会说明原因。
 */
const launching = ref(false);
async function launchGame() {
  if (launching.value) return;
  launching.value = true;
  try {
    const report = await api.launchGame(settings.value?.launchOptions ?? "");
    if (report.note) {
      toast.info(report.note);
    } else {
      toast.success(
        report.args.length ? `已带 ${report.args.length} 个参数启动游戏` : "已启动 Left 4 Dead 2",
      );
    }
  } catch (err) {
    toast.error(toMessage(err));
  } finally {
    launching.value = false;
  }
}

/**
 * 打开游戏自带的 addons（`<游戏目录>\left4dead2\addons`）。
 *
 * 点了必须有反馈：这个操作如果成功，界面上什么都不会变——只有资源管理器多出
 * 一个窗口，很容易被当成「按钮坏了」。所以成功也报一句打开了哪个目录；
 * 没探到游戏目录时不做成 disabled，而是点了说清楚去哪配。
 */
async function openGameAddonsFolder() {
  if (!location.value) {
    toast.info("还没找到游戏目录：先在「设置 → 游戏目录」里指定一次，才知道 addons 在哪");
    return;
  }
  const dir = location.value.addonsDir;
  if (await openGameAddonsDir()) toast.success(`已在资源管理器打开 ${dir}`);
}

/**
 * 按加载优先级检测路径冲突：抽屉挂在 `App.vue` 上（库页和清单对话框共用一份状态）。
 *
 * 有勾选就只测勾中的那几个（勾选顺序不代表加载顺序，后端按 priority_rank 重排）；
 * 没勾选则测整个库里已启用的 MOD。
 */
async function checkConflicts() {
  const lib = activeLibrary.value;
  if (!lib) {
    toast.info("先选一个 MOD 库");
    return;
  }
  const picked = selected.value;
  if (picked.length > 0) {
    const ok = await confirmBulk(
      picked.length,
      "冲突检测",
      "只比对勾中的：按加载顺序，先加载的先占路径。",
    );
    if (!ok) return;
    await detectConflicts({ libraryId: lib.id, selected: picked });
    return;
  }
  if (!enabledCount.value) {
    toast.info("这个库里没有已启用的 MOD");
    return;
  }
  const ok = await confirmBulk(
    enabledCount.value,
    "冲突检测",
    "读一遍整库已启用包的路径。",
  );
  if (!ok) return;
  await detectConflicts({ libraryId: lib.id });
}

/** 多选：右键菜单、拖拽都作用于这一批 */
const selected = ref<string[]>([]);
/** 右键菜单内容（null = 不显示） */
const menu = ref<{ x: number; y: number; items: ContextMenuItem[] } | null>(null);
const DRAG_TYPE = "application/x-saferoom-mods";

const lists = ref<ModList[]>([]);

async function refreshLists() {
  if (!activeLibrary.value) {
    lists.value = [];
    return;
  }
  try {
    lists.value = await api.listsLoad(activeLibrary.value.id);
  } catch {
    lists.value = [];
  }
}

/**
 * 关掉清单弹窗时重新拉一次清单。
 *
 * 弹窗里能新建 / 导入 / 改名 / 删清单，而右键菜单「添加到清单」用的是本视图这一份
 * `lists`——不重新拉就还是打开弹窗前的旧名单，新导入的清单在菜单里根本找不到。
 */
async function closeListsDialog() {
  showLists.value = false;
  await refreshLists();
}

onMounted(() => void refreshLists());
watch(
  () => activeLibrary.value?.id,
  () => {
    // 换库（删库后新建也算）时，上一份状态一律作废：
    // - `selected` 存的是文件名，新库里根本没有这些文件，留着只会让工具栏显示
    //   「检查选中 4930 个」而列表是空的；
    // - 右键菜单、合集展开、加载顺序编辑态、SHA1 缓存、更新检查结果，全是上一份
    //   列表的快照，新库里要么没有对应条目，要么同名文件对不上，留着只会骗人。
    selected.value = [];
    menu.value = null;
    expandedGroups.value = [];
    sha1Map.value = {};
    updates.value = [];
    updatesScope.value = "";
    showUpdates.value = false;
    orderEditing.value = false;
    void refreshLists();
  },
);

/**
 * 重新扫描：先清勾选，再扫。
 *
 * 扫描回来的是**一批新的行对象**（文件名、合集归属、多版本口径都可能变过），旧文件名
 * 也许已经不在库里了。留着勾选的话，工具栏照旧写着「选中 5 个」，可列表里可能一行都
 * 对不上——点「删除选中」就删了个空，或者删到的是另一批同名文件。与其扫完再回头猜
 * 哪些还活着，不如扫之前直接清空，扫完从零开始勾。
 */
async function rescan() {
  selected.value = [];
  await refresh();
}

/**
 * 列表里只画「不属于任何合集」的 MOD。
 *
 * 一个文件只在一处出现：进了合集就从根列表里消失，成员在合集行展开后的明细里看
 * （仍然可点开详情、可单独启停）。列表里再来一份只会让人以为它们是独立的 MOD。
 */
const shownMods = computed(() => visibleMods.value.filter((m) => !groupIdOf(m.fileName)));

/**
 * 合集在加载顺序里的位次（0 起）：成员连续，取最靠前的那个 rank。
 *
 * 合集在 `order.json` 里没有自己的一条记录，它占的位置就是成员占的那几个。
 */
function groupLoadRank(group: ModGroup): number | null {
  let min: number | null = null;
  for (const mod of groupMembers.value[group.id] ?? []) {
    const rank = mod.priorityRank;
    if (rank === null || rank === undefined) continue;
    if (min === null || rank < min) min = rank;
  }
  return min;
}

const listGroups = computed(() => {
  // 合集行只在该合集有「当前筛选下仍可见」的成员时才画。
  // 以前看的是全库成员（groupMembers），于是选「本地导入」时，一个成员全是工坊文件的
  // 工坊合集照样挂在列表顶部——点开一看没有一个符合筛选，很违和。这里改用 visibleMods：
  // 它已经过来源 / 启用 / 标签 / 搜索的全部筛选，合集成员也在其中（shownMods 才摘掉）。
  const visibleGroupIds = new Set(
    visibleMods.value.map((m) => groupIdOf(m.fileName)).filter((id): id is string => !!id),
  );
  // 成员文件全都找不到了的合集也不画行（手动在资源管理器里删了文件的情况）
  const live = groups.value.filter(
    (g) => visibleGroupIds.has(g.id) && (groupMembers.value[g.id]?.length ?? 0) > 0,
  );
  // 合集也排在加载顺序里：列表顶部的这几个合集按各自的位次排，而不是按建合集先后
  return [...live].sort((a, b) => {
    const left = groupLoadRank(a) ?? Number.MAX_SAFE_INTEGER;
    const right = groupLoadRank(b) ?? Number.MAX_SAFE_INTEGER;
    return left - right || a.name.localeCompare(b.name, "zh-CN");
  });
});

/* ---------------- 库内合集（几个 VPK 合起来才算一个 MOD） ---------------- */

/** 与后端一致的比对键 */
function keyOf(fileName: string): string {
  return fileName.replace(/\\/g, "/").toLowerCase();
}

/** 当前展开着的合集 id（可以同时展开多个，方便对比两个合集的内容） */
const expandedGroups = ref<string[]>([]);

/* ---------------- 卡片视图窗口化 ---------------- */

/** 卡片视图的滚动层和网格层：窗口化要靠它们量列数、行高、合集区块高度 */
const listBodyEl = ref<HTMLElement | null>(null);
const gridEl = ref<HTMLElement | null>(null);

const gridWindow = useGridWindow({
  scroller: listBodyEl,
  grid: gridEl,
  count: computed(() => shownMods.value.length),
  // 和 `.grid` / `.grid.sm` 的 minmax 与 gap 一一对应，改样式时两边一起改
  minColumnWidth: computed(() => (viewMode.value === "thumb" ? 152 : 226)),
  gap: computed(() => (viewMode.value === "thumb" ? 11 : 16)),
  estimatedRowHeight: computed(() => (viewMode.value === "thumb" ? 190 : 250)),
  // 合集展开时走出来的是整行明细，行高不定；这时候退回全量渲染，
  // 反正用户此刻看的就是那一个合集，不在大列表里翻
  enabled: computed(() => expandedGroups.value.length === 0),
});

/** 这一帧真正挂到 DOM 上的卡片；跳过的行由上下两块占位撑住 */
const windowMods = computed(() =>
  shownMods.value.slice(gridWindow.start.value, gridWindow.end.value),
);

/** 只渲染了一部分：此时关掉进场动画，免得滚动时卡片一直闪 */
const gridVirtual = computed(
  () =>
    gridWindow.padTopRows.value > 0 ||
    gridWindow.padBottomRows.value > 0 ||
    gridWindow.end.value < shownMods.value.length,
);

/** 统一行高下发给 CSS：`.grid.uniform` 用它锁 `grid-auto-rows` */
const gridStyle = computed<CSSProperties>(
  () =>
    ({ "--grid-row-h": `${gridWindow.rowHeight.value || 0}px` }) as CSSProperties,
);

/** 已经算出来的 sha1（fileName → hash）。算过的就留着，不随展开收起丢失 */
const sha1Map = ref<Record<string, string>>({});
/** 正在补算 sha1：读整份 vpk 要一会儿，得给人一个「在算」的信号 */
const computingSha1 = ref(false);

/**
 * 合集 id → 成员条目，顺序按合集里记的加载顺序。
 *
 * 库里已经删掉的文件会从合集里「消失」但 id 还留在 members 里——这里跳过它们，
 * 合集行用 `members.length` 和 `group.members.length` 的差算出「几个已丢失」。
 */
const groupMembers = computed<Record<string, ModEntry[]>>(() => {
  const byFile = new Map(mods.value.map((m) => [keyOf(m.fileName), m]));
  const map: Record<string, ModEntry[]> = {};
  for (const group of groups.value) {
    map[group.id] = group.members
      .map((file) => byFile.get(keyOf(file)))
      .filter((mod): mod is ModEntry => !!mod);
  }
  return map;
});

/** 每个合集在库里占多少字节 */
const groupSizes = computed<Record<string, number>>(() => {
  const map: Record<string, number> = {};
  for (const [id, members] of Object.entries(groupMembers.value)) {
    map[id] = members.reduce((sum, mod) => sum + (mod.sizeBytes || 0), 0);
  }
  return map;
});

/**
 * 加载顺序里的一块：**合集是一整块**，单个 MOD 也是一块。
 *
 * 合集不能拆着挪——几个 VPK 合起来才算一个 MOD（分包地图就是这样），成员在加载
 * 顺序里必须挨着。所以合集行和 MOD 行在这张表里是同一种「块」，只是块里装了
 * 一个文件还是几个文件。
 */
type OrderBlock = {
  /** `g:<合集 id>` 或 fileName */
  key: string;
  kind: "group" | "mod";
  /** 摊平后的文件名（合集 = 成员，MOD = 自己），调顺序时按这个写回 */
  files: string[];
};

/**
 * 优先级序列（只在「按加载顺序」排序时有意义，`shownMods` 那时已经按 rank 排好）。
 *
 * 合集的成员可能散在库里的各处（建合集之前各排各的），这里在显示上把它们收拢到
 * 合集里排最前的那个成员的位置——和写盘时后端的收拢规则一致，两边不会打架。
 *
 * `files` 只算**当前视图里看得到的**成员：`reorderVisible` 是按「可见行的槽位」
 * 回填的，塞进看不见的文件会直接让它判定失败、整次调序被静默丢掉。
 */
const orderBlocks = computed<OrderBlock[]>(() => {
  // 合集的成员不在根列表里（`shownMods` 摘掉了），所以这里从 `visibleMods` 走：
  // 它按 rank 排好了、也还留着成员，正好用来判断「这一块该落哪」
  const groupOfFile = new Map<string, ModGroup>();
  for (const group of groups.value) {
    for (const file of group.members) groupOfFile.set(keyOf(file), group);
  }
  const done = new Set<string>();
  const blocks: OrderBlock[] = [];
  for (const mod of visibleMods.value) {
    const group = groupOfFile.get(keyOf(mod.fileName));
    if (group) {
      if (done.has(group.id)) continue;
      done.add(group.id);
      blocks.push({ key: `g:${group.id}`, kind: "group", files: group.members.slice() });
      continue;
    }
    blocks.push({ key: mod.fileName, kind: "mod", files: [mod.fileName] });
  }
  // 成员全被搜索/标签筛掉的合集：还要露一行，不然切到按加载顺序时它凭空消失
  for (const group of groups.value) {
    if (done.has(group.id)) continue;
    blocks.push({ key: `g:${group.id}`, kind: "group", files: group.members.slice() });
  }
  return blocks;
});

/** 交给表格的块序列（行就是按这个顺序渲染的） */
const orderKeys = computed(() => orderBlocks.value.map((block) => block.key));

/**
 * 合集归属同步到扫描结果上。
 *
 * 后端只在扫描时填 `groupId`，而新建合集 / 加入合集不会重新扫库；不同步的话
 * 「合集」标签要等下次扫描才出现，用户刚拖进去会以为没生效。
 */
watch(
  groups,
  (list) => {
    const owner = new Map<string, string>();
    for (const group of list) {
      for (const file of group.members) owner.set(keyOf(file), group.id);
    }
    for (const mod of mods.value) {
      const id = owner.get(keyOf(mod.fileName)) ?? null;
      if (mod.groupId !== id) mod.groupId = id;
    }
  },
  { immediate: true },
);

async function toggleGroup(id: string) {
  if (expandedGroups.value.includes(id)) {
    expandedGroups.value = expandedGroups.value.filter((x) => x !== id);
    return;
  }
  expandedGroups.value = [...expandedGroups.value, id];
  // 成员里可能混着「下载时没存中文标题」的老 MOD，同一个合集一半中文一半英文
  // 看着就像坏了；这里静默补一次，补到了会自己重扫。不 await：别卡着 sha1 那一列。
  void fillCnTitles((groupMembers.value[id] ?? []).map((m) => m.fileName));
  // 展开时才补算 sha1：全库扫描不算哈希（读整份 vpk 太贵），这里按需补。
  // 逐个要而不是一次要一整批：算一个显示一个，大文件不会让人对着空白等半天
  const todo = (groupMembers.value[id] ?? [])
    .filter((m) => !sha1Map.value[m.fileName] && !m.sha1)
    .map((m) => m.fileName);
  if (!todo.length) return;
  computingSha1.value = true;
  try {
    for (const file of todo) {
      if (!expandedGroups.value.includes(id)) break; // 用户已经收起了，别再算
      const got = await sha1Of([file]);
      sha1Map.value = { ...sha1Map.value, ...got };
    }
  } finally {
    computingSha1.value = false;
  }
}

/** 这批文件里有几个已经归了合集 */
function groupedIn(files: string[]): number {
  return files.filter((file) => !!groupIdOf(file)).length;
}

/**
 * 选中的这批里含「已在合集里的文件」。
 *
 * 选中一个合集 = 把合集里那几个文件一起选上，它们都带着 groupId。这时候建合集没有意义：
 * 成员已经属于别的合集，新建出来的只会是个空合集。合集不能再套合集，要挪就先从原合集里移出来。
 */
const selectionGrouped = computed(() => groupedIn(selected.value) > 0);

/** 批量开关的作用范围：勾中了就只动这批，没勾就动整个库 */
const bulkTargets = computed(() =>
  selected.value.length
    ? libraryMods.value.filter((m) => selected.value.includes(m.fileName))
    : libraryMods.value,
);
const bulkEnabledCount = computed(() => bulkTargets.value.filter((m) => m.enabled).length);
const bulkDisabledCount = computed(() => bulkTargets.value.length - bulkEnabledCount.value);

/** 建合集：没选中就直接说清楚，别弹一个空合集的输入框 */
async function onNewGroup(files?: string[]): Promise<ModGroup | null> {
  const list = files ?? selected.value;
  if (!list.length) {
    toast.info("先选中要放进合集的 MOD（Ctrl 多选），再建合集");
    return null;
  }
  if (groupedIn(list)) {
    toast.info("选中的里有已在合集中的文件：合集不能再套合集，先从原来的合集里移出来");
    return null;
  }
  const name = await promptText({
    title: `新建合集 · ${list.length} 个文件`,
    label: "合集名",
    placeholder: "例如：死亡中心（3 部分）",
  });
  if (!name) return null;
  const created = await createGroup(name, list);
  if (created) expandedGroups.value = [...expandedGroups.value, created.id];
  return created;
}

async function onRenameGroup(group: ModGroup) {
  const name = await promptText({ title: "重命名合集", value: group.name });
  if (!name || name === group.name) return;
  await renameGroup(group.id, name);
}

async function onDeleteGroup(group: ModGroup) {
  const count = group.members.length;
  const ok = await ask({
    title: `解散合集「${group.name}」？`,
    message: `${count} 个文件会恢复成独立的 MOD。`,
    detail: "只是取消「它们是一套」的记录，库里的 vpk 文件一个都不会动。",
    confirmText: "解散",
    danger: true,
  });
  if (!ok) return;
  await deleteGroup(group.id);
  expandedGroups.value = expandedGroups.value.filter((x) => x !== group.id);
}

async function onRemoveMember(group: ModGroup, mod: ModEntry) {
  await removeFromGroup(group.id, [mod.fileName]);
}

async function copyText(text: string) {
  try {
    await navigator.clipboard.writeText(text);
    toast.success("sha1 已复制");
  } catch {
    toast.error("复制失败，可以手动选中那串哈希");
  }
}

/* ---------------- 检查更新 ---------------- */

const showUpdates = ref(false);
const checkingUpdates = ref(false);
const updates = ref<ModUpdate[]>([]);
/** 这轮查的范围（显示在结果框副标题上，免得「共检查 12 个」看不出是选中的） */
const updatesScope = ref("");
/** 正在提交更新的文件名（按钮转圈，也防重复点） */
const updatingMods = ref<string[]>([]);
/** 上一轮检查的范围：弹窗里的「重新检测」照着同一批再查一遍，不要变成查整库 */
const lastCheckScope = ref<{ files: string[] | null; note: string } | null>(null);
/** 检查更新进度：后端每查完一个工坊 MOD 报一次（`mods://updates-progress`） */
const updatesProgress = ref<{ done: number; total: number } | null>(null);

// 整库几十个工坊 MOD 要打几十次 Steam 接口，串行起来半分钟。没有进度条时
// 界面只有按钮从「检查更新」变成「检查中…」，看不出是在走还是卡住了。
onMounted(() => {
  if (!IS_TAURI) return;
  void listen<{ done: number; total: number }>("mods://updates-progress", (event) => {
    const { done, total } = event.payload;
    // 走到头就收掉：结果弹窗自己会说结论，留着条子只会挡住下面那行
    updatesProgress.value = total > 0 && done >= total ? null : { done, total };
  }).catch(() => {
    /* 事件通道不可用不影响检查本身 */
  });
});

const updatesPercent = computed(() => {
  const progress = updatesProgress.value;
  if (!progress || progress.total <= 0) return 0;
  return Math.min(100, Math.round((progress.done / progress.total) * 100));
});

/* ---------------- 质检 ---------------- */

/** 批量质检在跑：按钮变「质检中…」，同时挡住重复点 */
const qcRunning = ref(false);
/** 质检进度（`mods://qc-progress`），和检查更新共用同一条细条 */
const qcProgress = ref<{ done: number; total: number } | null>(null);

const qcPercent = computed(() => {
  const progress = qcProgress.value;
  if (!progress || progress.total <= 0) return 0;
  return Math.min(100, Math.round((progress.done / progress.total) * 100));
});

onMounted(() => {
  if (!IS_TAURI) return;
  void listen<{ done: number; total: number }>("mods://qc-progress", (event) => {
    const { done, total } = event.payload;
    qcProgress.value = total > 0 && done >= total ? null : { done, total };
  }).catch(() => {
    /* 事件通道不可用不影响质检本身 */
  });
});

/**
 * 单条质检的明细弹窗。右键一个 MOD 跑「质检」时，用户要的是「为什么」，
 * 一句 toast 说不清，所以跑完直接把这一层顶出来（和详情抽屉里那个按钮同一份报告）。
 */
const qcDialogReport = ref<QcReport | null>(null);
/** 弹窗对应的 MOD：重跑和标题都要用 */
const qcDialogMod = ref<ModEntry | null>(null);
/** 弹窗里正在重跑 */
const qcDialogBusy = ref(false);

const qcDialogTitle = computed(() => {
  const mod = qcDialogMod.value;
  if (!mod) return "";
  return (mod.customTitle ?? mod.workshopTitle ?? mod.title).trim() || mod.fileName;
});

/** 单条质检：跑完把明细顶出来，报告和详情抽屉里那个按钮同源（`mod_qc`） */
async function qcOne(mod: ModEntry, prefix: string) {
  qcRunning.value = true;
  qcDialogBusy.value = true;
  qcProgress.value = null;
  qcDialogMod.value = mod;
  try {
    const report = await api.qc(activeLibrary.value?.id ?? "", mod.fileName);
    qcDialogReport.value = report;
    // 列表上的红标和「无效」筛选读的是扫描结果里那份精简版，这里同步一下，
    // 不用等下次重扫几千个 vpk
    mod.qc = {
      verdict: report.verdict,
      checkedAt: report.checkedAt,
      fileCount: report.counts.fileCount,
      live: report.counts.live,
      issues: report.issues.length,
    };
    if (report.verdict === "invalid") {
      toast.info(`${prefix}质检完成：这个包装进 addons 不会改变游戏`);
    } else {
      toast.success(
        `${prefix}质检完成：${report.verdict === "ok" ? "正常生效" : "能用，但有毛病"}`,
      );
    }
  } catch (err) {
    toast.error(toMessage(err));
  } finally {
    qcRunning.value = false;
    qcDialogBusy.value = false;
  }
}

/** 弹窗里点「重新质检」：同一份报告再跑一遍 */
function rerunQcDialog() {
  const mod = qcDialogMod.value;
  if (mod) void qcOne(mod, "");
}

function closeQcDialog() {
  qcDialogReport.value = null;
  qcDialogMod.value = null;
}

/**
 * 质检：判一个包装进 addons 之后到底会不会改变游戏。
 *
 * 三个入口共用这一个函数：工具栏（勾了跑勾中的、没勾跑整库）、行/合集右键（跑这一批）、
 * 详情面板里那个按钮（单条，报告直接摊在面板里，走另一条命令）。
 *
 * 判定只看包内路径——有没有一个文件落在游戏会读的目录里，以及那几个典型错误
 * （多套一层、目录名写错、资产直接扔包根…）。结论写进 MOD 自己的 `meta.json`，
 * 所以跑完要 `refresh()`：列表上的红标和「无效」筛选读的是扫描结果里那份。
 */
async function qcMods(picked?: ModEntry[], scope?: string) {
  if (qcRunning.value) return;
  // 合集右键带着「质检合集」进来：结论里点名是哪一批，否则一条「3 个 MOD 都能
  // 正常生效」看不出刚才动的是合集还是整库
  const prefix = scope ? `${scope}：` : "";
  // 只有一条（行右键 / 合集里只有一个子项）：跑完直接弹明细，别只丢一句 toast
  if (picked?.length === 1) {
    await qcOne(picked[0], prefix);
    return;
  }
  const targets = picked?.length
    ? picked
    : selected.value.length
      ? libraryMods.value.filter((m) => selected.value.includes(m.fileName))
      : null;
  const files = targets ? targets.map((m) => m.fileName) : null;
  // 数量按「这轮真正要跑几个包」算：勾了就数勾中的，否则数整库的 vpk
  const count = files
    ? files.length
    : libraryMods.value.filter((m) => m.fileName.toLowerCase().endsWith(".vpk")).length;
  const ok = await confirmBulk(
    count,
    "质检",
    files ? "只查勾中的。" : "逐个读 VPK 目录树。",
  );
  if (!ok) return;
  qcRunning.value = true;
  qcProgress.value = null;
  try {
    const items = await api.qcMany(activeLibrary.value?.id, files);
    // 结论落盘了，直接把列表上的精简版换掉：整库重扫几千个 vpk 只为拿这几条结论
    // 太贵了（大库要十几秒），而扫描缓存本身已经因为 meta.json 变了而失效，
    // 下次真正重扫时自然会读到新值。
    const rows = new Map(libraryMods.value.map((m) => [m.fileName, m]));
    for (const item of items) {
      const row = rows.get(item.file);
      if (row) row.qc = item.summary;
    }
    if (!items.length) {
      toast.info("这个库里没有可质检的 MOD");
      return;
    }
    const invalid = items.filter((item) => item.summary.verdict === "invalid");
    if (!invalid.length) {
      toast.success(`${prefix}${items.length} 个 MOD 质检完成，都正常生效`);
    } else {
      const names = invalid.slice(0, 3).map((i) => i.title).join("、");
      toast.info(
        `${prefix}${items.length} 个 MOD 质检完成，${invalid.length} 个装了不生效：${names}` +
          (invalid.length > 3 ? "…" : "") +
          "（可用「无效」筛选查看）",
      );
    }
    if (!picked) selected.value = [];
  } catch (err) {
    toast.error(toMessage(err));
  } finally {
    qcRunning.value = false;
    qcProgress.value = null;
  }
}

/**
 * 检查更新：列表里勾了 MOD 就只查勾中的那几个，没勾才查整库。
 *
 * 勾选优先是必须的：库里几千个工坊 MOD，整库查一轮要半分钟并且会被 Steam
 * 限流；而用户勾三个多半就是想确认这三个是不是最新。
 *
 * 勾中的本地导入（没有 `workshopId`）在发请求前就摘掉：它们没有上游可比，
 * 交上去只会被后端丢掉，却让进度条和「选中的 N 个」凭空多算几个——看着像
 * 那几个查了没结果，其实压根没查。
 */
async function checkUpdates() {
  if (checkingUpdates.value) return;
  const pickedRows = selected.value.length
    ? libraryMods.value.filter((m) => selected.value.includes(m.fileName))
    : [];
  const targets = pickedRows.filter((m) => !!m.workshopId).map((m) => m.fileName);
  const localOnly = pickedRows.length - targets.length;
  // 勾的全是本地导入：一个都不查，也别清勾选——什么都没发生，选择留着还能去删/启用
  if (pickedRows.length && !targets.length) {
    toast.info(`选中的 ${pickedRows.length} 个都是本地导入，没有工坊上游可比`);
    return;
  }
  const picked = pickedRows.length ? targets : null;
  const count = picked
    ? picked.length
    : libraryMods.value.filter((m) => !!m.workshopId).length;
  const ok = await confirmBulk(
    count,
    "检查更新",
    picked
      ? "只问勾中的这批。"
      : "逐个问 Steam 有没有新版，可能撞限流。",
  );
  if (!ok) return;
  updatesScope.value = picked
    ? `选中的 ${targets.length} 个 MOD${localOnly ? `（跳过 ${localOnly} 个本地导入）` : ""}`
    : "整个库";
  // 记下这轮的范围：弹窗里的「重新检测」要照着同一批再查一遍
  lastCheckScope.value = { files: picked, note: updatesScope.value };
  checkingUpdates.value = true;
  updatesProgress.value = null;
  try {
    updates.value = await api.checkUpdates(activeLibrary.value?.id, picked);
    // 查完就清勾选：这批勾选的任务已经完成，结果都在弹窗里逐条列着；留着的话
    // 下一次点「检查更新」又会只查这几条，而用户那会儿多半是想查整库了。
    // 出错时不清——选择还在，重试的就是同一批。
    selected.value = [];
    showUpdates.value = true;
    const fresh = updates.value.filter((u) => u.newer).length;
    // 本地导入已在上面摘掉了，这里只兜「后端认不出工坊 id」的漏网之鱼
    const skipped = picked ? picked.length - updates.value.length : 0;
    const tail = skipped > 0 ? `；另有 ${skipped} 个查不到工坊来源，跳过` : "";
    if (!updates.value.length) {
      toast.info(picked ? "这几个 MOD 查不到工坊来源，没得比" : "库里还没有工坊来源的 MOD");
    } else if (!fresh) {
      toast.success(`都已是最新（检查了 ${updates.value.length} 个${tail}）`);
    }
  } catch (err) {
    toast.error(String((err as Error)?.message ?? err));
  } finally {
    checkingUpdates.value = false;
    updatesProgress.value = null;
  }
}

/**
 * 弹窗里的「重新检测」：照上一轮的范围，把这批 MOD 的更新检查整个重跑一遍。
 *
 * 这里刻意不扫盘：扫盘只是按大小/时间重读本地文件，改不了「工坊那边有没有新版」；
 * 用户点这个按钮想知道的恰恰是后者，而且工坊的 time_updated 随时在变，重问一次
 * 才可能拿到不同结论。扫盘另有入口（页头那个「重新扫描」），别混在一起做。
 *
 * 范围沿用上一轮（选中的那批），不会因为重查就悄悄变成查整库。
 */
async function recheckUpdates() {
  if (checkingUpdates.value) return;
  const scope = lastCheckScope.value;
  checkingUpdates.value = true;
  updatesProgress.value = null;
  try {
    updates.value = await api.checkUpdates(activeLibrary.value?.id, scope?.files ?? null);
    if (scope) updatesScope.value = scope.note;
    const fresh = updates.value.filter((u) => u.newer).length;
    if (!updates.value.length) toast.info("重新检测后没有可比的工坊 MOD");
    else if (!fresh) toast.success(`都已是最新（重新检测了 ${updates.value.length} 个）`);
  } catch (err) {
    toast.error(String((err as Error)?.message ?? err));
  } finally {
    checkingUpdates.value = false;
    updatesProgress.value = null;
  }
}

/** 更新单个：新版进下载队列，旧版由后端改名留档 */
async function updateOne(row: ModUpdate) {
  if (updatingMods.value.includes(row.file)) return;
  updatingMods.value = [...updatingMods.value, row.file];
  try {
    const res = await api.modUpdateDownload({
      libraryId: activeLibrary.value?.id,
      workshopId: row.workshopId,
      title: row.title,
    });
    if (res.created) {
      toast.success(`已加入下载：${row.title}（旧版会留成 _v1）`);
      // 已经提交过的不再重复提示「有新版」，但要让用户知道去哪看进度
      row.newer = false;
    } else {
      toast.info("这条已经在下载队列里了");
    }
  } catch (err) {
    toast.error(String((err as Error)?.message ?? err));
  } finally {
    updatingMods.value = updatingMods.value.filter((f) => f !== row.file);
  }
}

/** 合集右键菜单：展开、校验全部子项、加入清单、重命名、删除选中、解散 */
function openGroupMenu(group: ModGroup, event: MouseEvent) {
  event.preventDefault();
  const members = groupMembers.value[group.id] ?? [];
  // 「删除选中」动的是文件，跟工具栏那枚一致：勾了谁就删谁；一个都没勾时
  // 把右键的这个合集的成员当作目标（成员已经不在盘上的不列进来，删了只会报错）
  const filesToDelete = selected.value.length
    ? [...selected.value]
    : members.map((m) => m.fileName);
  const items: ContextMenuItem[] = [
    {
      key: "g-toggle",
      label: expandedGroups.value.includes(group.id) ? "收起成员" : "展开成员",
      icon: "layers",
      action: () => void toggleGroup(group.id),
    },
    {
      // 合集就是「一套分包地图 / 一整套替换」：坏一个子项，进游戏才炸；
      // 逐个点右键太费事，这里一次性把成员都过一遍（和逐个校验同一套流程）
      key: "g-verify",
      label: members.length ? `校验合集（${members.length} 个）` : "校验合集",
      icon: "shield",
      disabled: !members.length,
      action: () => void verifyMods(members, "校验合集"),
    },
    {
      // 和「校验合集」成对：合集里混进一个装进去不生效的分包，整套看着就是坏的，
      // 而校验只回答「本地文件和工坊对不对得上」，答不了「装了会不会生效」。
      // 只读目录树，几十个分包也就几秒，值得一次跑完。
      key: "g-qc",
      label: members.length ? `质检合集（${members.length} 个）` : "质检合集",
      icon: "shield",
      disabled: !members.length || qcRunning.value,
      action: () => void qcMods(members, "质检合集"),
    },
    {
      key: "g-list",
      label: "整体加入清单",
      icon: "list",
      disabled: !members.length,
      // 带上合集本身：清单里要保留成一块，不能拆成一堆散装 MOD
      children: listItems(members, group),
    },
    { key: "g-d1", divider: true, label: "" },
    { key: "g-rename", label: "重命名", icon: "pencil", action: () => void onRenameGroup(group) },
    {
      // 解散只是取消「它们是一套」的记录，一个文件都不动，所以不标红
      key: "g-delete",
      label: "解散合集",
      icon: "x",
      action: () => void onDeleteGroup(group),
    },
    {
      // 和工具栏那枚「删除选中」同一套：勾中了就删勾中的（可能跨合集、跨单个 MOD），
      // 一个都没勾时退化成删这个合集的成员 —— 否则右键点开它什么也不会发生，
      // 看着像坏掉了。二级菜单、确认框、回收站/彻底删除的文案都和 MOD 行上那枚
      // 「删除 ▸」一模一样（同一个 `deleteMenuItems`）；灭红是因为它真删文件。
      // 真删文件的放最后，避免点顺手误触。
      key: "g-del-files",
      label: filesToDelete.length ? `删除选中（${filesToDelete.length} 个）` : "删除选中",
      icon: "trash",
      danger: true,
      disabled: !filesToDelete.length,
      children: deleteMenuItems(filesToDelete),
    },
  ];
  menu.value = { x: event.clientX, y: event.clientY, items };
}

/** 右键「加入合集」：已有合集就往里加成员，或现场用选中的这批新建一个 */
function groupItems(targets: ModEntry[]): ContextMenuItem[] {
  const files = targets.map((m) => m.fileName);
  const items: ContextMenuItem[] = [];
  for (const group of groups.value) {
    const allHere = files.every((f) => groupIdOf(f) === group.id);
    items.push({
      key: `grp-${group.id}`,
      label: group.name,
      icon: "package",
      hint: `${group.members.length}`,
      disabled: allHere,
      action: () => addToGroup(group.id, files),
    });
  }
  if (!items.length) items.push({ key: "grp-none", label: "还没有合集", disabled: true });
  items.push({ key: "grp-div", divider: true, label: "" });
  items.push({
    key: "grp-new",
    label: "新建合集…",
    icon: "plus",
    disabled: groupedIn(files) > 0,
    action: () => void onNewGroup(files),
  });
  return items;
}


/* ---------------- 拖拽归类 ---------------- */

function allowDrop(event: DragEvent): boolean {
  if (!event.dataTransfer?.types.includes(DRAG_TYPE)) return false;
  event.preventDefault();
  event.dataTransfer.dropEffect = "move";
  return true;
}

function dragFiles(event: DragEvent): string[] {
  const raw = event.dataTransfer?.getData(DRAG_TYPE);
  if (!raw) return [];
  try {
    const parsed: unknown = JSON.parse(raw);
    return Array.isArray(parsed) ? parsed.filter((x): x is string => typeof x === "string") : [];
  } catch {
    return [];
  }
}

/**
 * 把 MOD 拖到某个合集上：加进这个合集。
 *
 * 合集是「这几个 VPK 必须一起用」，所以拖进合集之后成员会从列表里消失、只在合集里
 * 出现（一个文件只属于一个合集，重复拖会自动从原合集摘走，后端 detach 管这个）。
 */
async function onGroupDrop(group: ModGroup, event: DragEvent) {
  if (!allowDrop(event)) return;
  const files = dragFiles(event);
  if (!files.length) return;
  await addToGroup(group.id, files);
  selected.value = [];
}

/* ---------------- 右键菜单 ---------------- */

/** 右键的目标：点中已选中的就用整批，否则只有这一行 */
function targetsOf(mod: ModEntry): ModEntry[] {
  const files = selected.value.includes(mod.fileName) ? selected.value : [mod.fileName];
  return mods.value.filter((m) => files.includes(m.fileName));
}

/**
 * 加入清单。
 *
 * `group` 有值时（合集右键「整体加入清单」、或选中的正好是某个合集的全员），
 * 每条都补上 `groupId` / `groupName`：清单里要把它们当成连续的一块显示、
 * 整块移动 / 整块移除。只挑合集里一两个加进去时不带 —— 那会变成一个
 * 只有 1 个成员的「合集」，反而更乱。
 */
async function addToList(list: ModList, targets: ModEntry[], group?: ModGroup) {
  const items: ListItem[] = targets.map((m) => ({
    file: m.fileName,
    title: displayTitle(m),
    workshopId: m.workshopId,
    ...(group ? { groupId: group.id, groupName: group.name } : {}),
  }));
  try {
    const before = list.mods.length;
    lists.value = await api.listAddMods(activeLibrary.value?.id, list.id, items);
    const after = lists.value.find((l) => l.id === list.id)?.mods.length ?? before;
    // 用「实际新增数」而不是请求条数：清单里已有的会被后端去重，说 3 个其实 0 个就误导人了
    if (after > before) {
      toast.success(
        group
          ? `已把合集「${group.name}」（${after - before} 个）加入清单「${list.name}」`
          : `已把 ${after - before} 个 MOD 加入清单「${list.name}」`,
      );
    } else if (group) {
      toast.info(`合集「${group.name}」已经在清单「${list.name}」里了`);
    } else {
      toast.info(`这些 MOD 已经在清单「${list.name}」里了`);
    }
  } catch (err) {
    toast.error(String((err as Error)?.message ?? err));
  }
}

/**
 * `targets` 是否正好凑齐了某个合集的全员。
 *
 * 一样是按文件比，不看选了多少行：合集成员被筛掉几个（搜索 / 标签过滤）时
 * 也不能把「剩下的这些」当成整个合集塞进去。
 */
function coveringGroup(targets: ModEntry[]): ModGroup | undefined {
  if (!targets.length) return undefined;
  const files = new Set(targets.map((m) => m.fileName));
  return groups.value.find(
    (group) =>
      group.members.length > 0 &&
      group.members.length === files.size &&
      group.members.every((file) => files.has(file)),
  );
}

/**
 * 新建一份清单，并把这一批（/整个合集）直接放进去。
 *
 * 名字走和清单对话框里那枚「新建」完全相同的输入弹窗（WebView2 里 `prompt` 不弹）。
 * 建完立刻加，省掉「新建 → 重新展开子菜单 → 再点清单名」这三步——右键本来
 * 就是奔着「把这套东西放进某份清单」来的。
 */
async function createListWith(targets: ModEntry[], group?: ModGroup) {
  if (!targets.length) return;
  const name = (
    await promptText({
      title: "新建清单",
      label: "清单名称",
      placeholder: "比如「周末联机」",
      confirmText: "创建",
      maxLength: 40,
    })
  )?.trim();
  if (!name) return;
  try {
    const created = await api.listCreate(activeLibrary.value?.id, name);
    // 先塞进本地名单：后面那步添加万一失败，用户还能在子菜单里再点它一次
    lists.value = [...lists.value, created];
    await addToList(created, targets, group);
  } catch (err) {
    toast.error(toMessage(err));
  }
}

function listItems(targets: ModEntry[], group?: ModGroup): ContextMenuItem[] {
  // 在菜单打开时算一次就够：菜单开着的时候选择不会变，没必要每次点击重算
  const whole = group ?? coveringGroup(targets);
  const items: ContextMenuItem[] = lists.value.map((list) => ({
    key: `list-${list.id}`,
    label: list.name,
    icon: "list",
    hint: String(list.mods.length),
    action: () => addToList(list, targets, whole),
  }));
  if (!items.length) {
    items.push({ key: "list-none", label: "还没有清单", disabled: true });
  }
  items.push({ key: "list-div", divider: true, label: "" });
  items.push({
    key: "list-new",
    label: "创建清单…",
    icon: "plus",
    action: () => void createListWith(targets, whole),
  });
  items.push({
    key: "list-manage",
    label: "管理清单…",
    icon: "sliders",
    action: () => (showLists.value = true),
  });
  return items;
}

/** 正在校验的 MOD：校验要连工坊 + 读整份 vpk，期间防重复点 */
const verifying = ref<string[]>([]);

/**
 * 「校验」：查工坊（接口 + 网页中文简介）→ 检查更新（有新版就下完再往下走）→
 * 比对封面（不一样才换）→ 解析包结构 → 算 sha1 → 全部成功后写 meta.json。
 *
 * 多选时逐个来：每个都要打一次接口、可能还要读几百 MB 的包，并发只会互相拖慢，
 * 也更容易被 Steam 那边限流。
 *
 * `scope` 只影响右下角浮层的标题（比如「校验合集」），队列和逐条进度照旧。
 */
async function verifyMods(targets: ModEntry[], scope?: string) {
  const list = targets.filter((m) => !verifying.value.includes(m.fileName));
  if (!list.length) return;
  verifying.value = [...verifying.value, ...list.map((m) => m.fileName)];
  const many = list.length > 1;
  // 进度交给右下角浮层：查工坊 → 检查更新 → 比对封面 → 解析包 → 路径 → sha1，
  // 每一步都有名字和百分比，比一句「正在校验…」的 toast 有信息量得多
  hud.begin(list.length, scope);

  let newerCount = 0;
  const failed: string[] = [];
  // 校验过的文件：收尾时只重读这几个包所在的版本组，不整库重扫
  const touched: string[] = [];
  try {
    for (const mod of list) {
      const name = displayTitle(mod);
      hud.mark(mod.fileName, name);
      touched.push(mod.fileName);
      try {
        const rep = await api.modVerify(mod.fileName, activeLibrary.value?.id);
        const bits: string[] = [
          rep.sha1 ? `sha1 ${rep.sha1.slice(0, 10)}…` : "sha1 算不出来",
        ];
        if (rep.fileCount) bits.push(`包内 ${rep.fileCount} 个路径`);
        // 质检和解析包是同一趟（同一棵树），结论就摆在这里，不用再点一次「质检」
        if (rep.qc?.verdict === "invalid") bits.push("装了不生效");
        else if (rep.qc?.verdict === "warn") bits.push("能用但有毛病");
        if (rep.contentChanged) bits.push("本地内容有变化");
        // updated 和 newer 分开看：前者是「新版已经落盘、后面的结果都是新版的」，
        // 后者只是「工坊上有更新的」，下载可能是失败或没等到
        if (rep.updated) {
          bits.push("已更新到最新版");
        } else if (rep.newer) {
          bits.push(rep.queued ? "发现新版，下载没完成" : "发现新版，已加入下载");
        } else {
          bits.push(rep.remoteUpdated ? "已是最新" : "无工坊来源");
        }
        hud.settle(mod.fileName, "done", bits.join(" · "), { title: rep.title || name });

        if (rep.updated) {
          newerCount += 1;
          if (!many) toast.success(`已更新到最新版：${rep.title}（旧版留成 _v1）`);
        } else if (rep.newer) {
          newerCount += 1;
          if (!many) {
            toast.info(
              rep.queued
                ? `发现新版：${rep.title}（下载没完成，可在下载列表里看）`
                : `发现新版：${rep.title}（这条已经在下载队列里了）`,
            );
          }
        } else if (!many) {
          toast.success(`校验完成：${rep.title} · ${bits.join(" · ")}`);
        }
        if (!many && rep.note) toast.info(rep.note);
      } catch (err) {
        const message = String((err as Error)?.message ?? err);
        failed.push(name);
        hud.settle(mod.fileName, "failed", message, { title: name });
        if (!many) toast.error(`${name}：${message}`);
      } finally {
        hud.advance();
      }
    }
  } finally {
    hud.end();
    verifying.value = verifying.value.filter((f) => !list.some((m) => m.fileName === f));
    // 标题 / 标签 / sha1 / 多版本都可能变了 —— 但变的只有刚才这几个包，按文件重读
    // 它们所在的版本组就够了（更新时旧版会改名成 `_vN`，同组一起换）。
    // 整库重扫一次要遍历几千个包、读一遍扫描缓存，对「校验一个 MOD」是白跑。
    if (touched.length) {
      try {
        patchMods(await api.refreshMods(touched, activeLibrary.value?.id));
      } catch {
        // 局部刷新失败就退回整库扫：宁可慢一次，也别让列表停在旧标题上
        await refresh();
      }
    }
  }

  if (many) {
    if (newerCount) {
      toast.info(`${list.length} 个 MOD 校验完成，${newerCount} 个有新版（已更新或加入下载）`);
    } else if (failed.length !== list.length) {
      toast.success(`${list.length} 个 MOD 校验完成`);
    }
    if (failed.length) {
      const names = failed.slice(0, 3).join("、") + (failed.length > 3 ? "…" : "");
      toast.error(`${failed.length} 个校验失败：${names}`);
    }
  }
}

/**
 * 工具栏「校验」：勾了就校验勾中的，没勾就校验整库。
 *
 * 走后台任务（和设置里「校验全部 MOD」同一套）：4 路并发、随时能在下载页停止，
 * 进度也在那里看。以前是这里串行 await、又没取消入口，几百个 MOD 点下去就停不了。
 * 右键单条 / 合集那几处仍走 `verifyMods` 的即时浮层，口径不变。
 */
async function verifyToolbar() {
  const targets = selected.value.length
    ? libraryMods.value.filter((m) => selected.value.includes(m.fileName))
    : libraryMods.value;
  if (!targets.length || verifyJobRunning.value) return;
  // 只在「部分勾选」时把文件名传给后端；没勾就是全库，传 null 省得再拼一份长列表
  const files = selected.value.length ? targets.map((m) => m.fileName) : null;
  const state = await startVerifyJob(activeLibrary.value?.id ?? null, null, files);
  if (state) emit("goto", "downloads");
}

function openRowMenu(mod: ModEntry, event: MouseEvent) {
  const targets = targetsOf(mod);
  const n = targets.length;
  const withCount = (text: string) => (n > 1 ? `${text}（${n} 个）` : text);
  // 压缩包只作存档展示：启停 / 校验 / 质检 / 合集 / 清单都不可用，避免误推送到游戏
  const archiveTarget = targets.find((m) => !!m.archive);
  const archiveBlocked = !!archiveTarget;
  const items: ContextMenuItem[] = [
    {
      key: "open",
      label: "查看详情",
      icon: "info",
      disabled: n !== 1,
      action: () => emit("open-detail", mod),
    },
    {
      key: "toggle",
      label: mod.enabled ? "禁用" : "启用",
      icon: "check",
      disabled: n !== 1 || archiveBlocked,
      hint: archiveTarget ? archiveWarning(archiveTarget.archive) : undefined,
      action: () => toggle(mod),
    },
    {
      key: "verify",
      label: withCount("校验"),
      icon: "shield",
      disabled: archiveBlocked,
      action: () => void verifyMods(targets),
    },
    {
      key: "qc",
      label: withCount("质检"),
      icon: "shield",
      disabled: archiveBlocked,
      action: () => void qcMods(targets),
    },
    { key: "d1", divider: true, label: "" },
    {
      key: "group",
      label: withCount("加入合集"),
      icon: "package",
      disabled: archiveBlocked,
      children: groupItems(targets),
    },
    {
      key: "list",
      label: withCount("添加到清单"),
      icon: "list",
      disabled: archiveBlocked,
      children: listItems(targets),
    },
    { key: "d2", divider: true, label: "" },
    {
      key: "delete",
      label: withCount("删除"),
      icon: "trash",
      danger: true,
      // 两种删法：回收站留着后路，彻底删除腾空间，都得自己选
      children: [
        {
          key: "delete-trash",
          label: "移入回收站",
          hint: "可找回",
          action: () => void deleteFiles(deleteNames(targets), false),
        },
        {
          key: "delete-forever",
          label: "彻底删除",
          hint: "不可恢复",
          danger: true,
          action: () => void deleteFiles(deleteNames(targets), true),
        },
      ],
    },
  ];
  menu.value = { x: event.clientX, y: event.clientY, items };
}

/** 卡片右键：只对当前这张卡弹菜单，卡片模式不写入勾选状态 */
function onCardMenu(mod: ModEntry, event: MouseEvent) {
  openRowMenu(mod, event);
}

/** 卡片 Ctrl+点击：卡片模式不提供多选，直接忽略 */
function onCardPick(mod: ModEntry) {
  if (isCardMode.value) return;
  selected.value = selected.value.includes(mod.fileName)
    ? selected.value.filter((f) => f !== mod.fileName)
    : [...selected.value, mod.fileName];
}

/**
 * 卡片拖动时带走哪些文件。
 *
 * 和表格视图一个规矩：拖的是选中项之一就整批搬，否则只搬手上这张。
 * （选中状态在父组件，卡片自己不知道，所以在这里算好传下去。）
 */
function dragNamesOf(mod: ModEntry): string[] {
  return selected.value.includes(mod.fileName) ? [...selected.value] : [mod.fileName];
}

/** 来源 / 有效性筛选的计数：工坊、本地导入、质检判无效 */
const workshopCount = computed(() => libraryMods.value.filter((m) => !isLocalMod(m)).length);
const importedCount = computed(() => libraryMods.value.filter((m) => isLocalMod(m)).length);
const invalidCount = computed(
  () => libraryMods.value.filter((m) => m.qc?.verdict === "invalid").length,
);

const filters = computed(() => [
  { key: "all" as FilterKey, label: "全部", count: libraryMods.value.length },
  { key: "enabled" as FilterKey, label: "已启用", count: enabledCount.value },
  { key: "disabled" as FilterKey, label: "已禁用", count: disabledCount.value },
  { key: "workshop" as FilterKey, label: "创意工坊", count: workshopCount.value },
  { key: "imported" as FilterKey, label: "本地导入", count: importedCount.value },
  { key: "invalid" as FilterKey, label: "无效", count: invalidCount.value },
]);

// 筛选切换时让选中背景（滑块）在各项之间左右滑动。
// 位置由当前激活按钮的 offsetLeft / offsetWidth 决定，不写死宽度——
// 每个标签的数字位数不同（148 / 2），宽度本来就不同。
const segButtons = ref<HTMLElement[]>([]);
const segThumb = ref<{ x: number; w: number }>({ x: 0, w: 0 });
const segReady = ref(false);

function setSegRef(el: Element | ComponentPublicInstance | null, index: number) {
  if (el instanceof HTMLElement) segButtons.value[index] = el;
}

function measureSegThumb() {
  const idx = filters.value.findIndex((f) => f.key === filter.value);
  const el = segButtons.value[idx];
  // 隐藏视图里读到的宽度是 0，别把 0 尺寸当成有效位置（会闪一下左上角的点）
  if (!el || !el.offsetWidth) return;
  segThumb.value = { x: el.offsetLeft, w: el.offsetWidth };
  segReady.value = true;
}

// 数字变化会改变按钮宽度，切页回来布局也可能重算，都重新量一次。
watch([filter, () => filters.value.map((f) => f.count).join(",")], scheduleSegMeasure);

// 六个页面常驻，库页隐藏时 offsetWidth 全是 0，首次 mounted 量到的尺寸无效。
// ResizeObserver 盯着轨道容器：从隐藏切到可见（宽度 0→有值）时会自动回调，
// 这一下正是需要重测的时刻，比在 onMounted 里量一次可靠。
const segBar = ref<HTMLElement | null>(null);
let segObserver: ResizeObserver | null = null;

let segRaf = 0;
let segRetries = 0;
function scheduleSegMeasure() {
  // 切页那一刻布局还没排完，直接量还是 0；延到下一帧再量，量不到就再试几次。
  cancelAnimationFrame(segRaf);
  segRetries = 0;
  const tryMeasure = () => {
    measureSegThumb();
    // measureSegThumb 在宽度仍为 0 时不会置 ready；没就绪就下一帧再试，最多 20 帧。
    if (!segReady.value && segRetries++ < 20) {
      segRaf = requestAnimationFrame(() => void nextTick(tryMeasure));
    }
  };
  segRaf = requestAnimationFrame(() => void nextTick(tryMeasure));
}

onMounted(() => {
  scheduleSegMeasure();
  if (segBar.value && typeof ResizeObserver !== "undefined") {
    segObserver = new ResizeObserver(scheduleSegMeasure);
    segObserver.observe(segBar.value);
  }
  window.addEventListener("resize", scheduleSegMeasure);
});
onBeforeUnmount(() => {
  segObserver?.disconnect();
  cancelAnimationFrame(segRaf);
  window.removeEventListener("resize", scheduleSegMeasure);
});

/**
 * 扫描慢到值得说一声。
 *
 * 小库两毫秒就扫完，进度条、列表变暗、「正在扫描…」这些提示连一帧都占不满，
 * 点了「重新扫描」只看见画面闪一下——比不提示还吵。所以延迟 150ms 才显形：
 * 真正的长扫描（几千个文件）照样看得见进度，快扫则安静地过去。
 */
const scanSlow = ref(false);
let scanSlowTimer = 0;

watch(scanning, (on) => {
  window.clearTimeout(scanSlowTimer);
  if (!on) {
    scanSlow.value = false;
    return;
  }
  scanSlowTimer = window.setTimeout(() => (scanSlow.value = true), 150);
});

onBeforeUnmount(() => window.clearTimeout(scanSlowTimer));

/**
 * 启用 / 禁用的进度值不值得画条子。
 *
 * 建一条软连接是瞬间的事，为它闪一条进度条只会让人以为界面在抖；
 * 真正要等的是复制（按字节算）和批量（按个数算）。
 */
const toggleBusy = computed(() => {
  const progress = toggleProgress.value;
  if (!progress) return false;
  return progress.total > 1 || progress.bytesTotal > 0;
});

const togglePercent = computed(() => {
  const progress = toggleProgress.value;
  if (!progress) return 0;
  if (progress.bytesTotal > 0) {
    return Math.min(100, Math.round((progress.bytesDone / progress.bytesTotal) * 100));
  }
  if (progress.total <= 0) return 0;
  return Math.min(100, Math.round((progress.done / progress.total) * 100));
});

const summary = computed(() => {
  const toggle = toggleProgress.value;
  if (toggleBusy.value && toggle) {
    // 复制模式下按字节报更有用（「搬了 180 / 320 MB」），链接模式只有个数
    const size =
      toggle.bytesTotal > 0
        ? ` · ${formatBytes(toggle.bytesDone)} / ${formatBytes(toggle.bytesTotal)}`
        : "";
    return `正在写入游戏 addons ${toggle.done} / ${toggle.total}${size}`;
  }
  if (firstLoad.value || scanSlow.value) {
    const progress = scanProgress.value;
    // 带数字：几千个文件的库首次扫描要十几秒，只转圈会被当成程序卡死
    return progress && progress.total > 0
      ? `正在扫描 ${progress.done} / ${progress.total}…`
      : "正在扫描库目录…";
  }
  // 检查更新：查的是一个个工坊条目，数字比百分比直观（「8 / 12」）
  const check = updatesProgress.value;
  if (checkingUpdates.value && check) {
    return `正在检查更新 ${check.done} / ${check.total}…`;
  }
  const parts = [`共 ${libraryMods.value.length} 个 Mod`, `占用 ${formatBytes(totalSize.value)}`];
  if (lastScan.value) {
    parts.push(`扫描耗时 ${lastScan.value.elapsedMs} ms`);
  }
  return parts.join(" · ");
});

/** 扫描进度条宽度（0~100）。没收到首帧时给 0，别让条满着假装扫完了 */
const scanPercent = computed(() => {
  const progress = scanProgress.value;
  if (!progress || progress.total <= 0) return 0;
  return Math.min(100, Math.round((progress.done / progress.total) * 100));
});

const emptyTitle = computed(() =>
  query.value.trim() || tagFilter.value.length ? "没有匹配的 Mod" : "这个库里还没有 Mod",
);

const libraryPath = computed(() => activeLibrary.value?.path ?? "");

/**
 * 「加载顺序」编辑态：只有工具栏按钮能开。
 *
 * 和排序方式解耦——在下拉里选「按加载优先级」只是想按这个顺序**看**列表，
 * 不该顺手把整张表变成可拖拽、每行都塞两根箭头（点行还不弹详情）。要改顺序
 * 就明确点「加载顺序」。
 */
/**
 * 标签筛选条的出现 / 收起过渡。
 *
 * 这条栏是 v-if 挂载的，直接出现会「跳一下」：工具条和列表区之间突然多出
 * 一行，下面整块内容被顶下去。用 JS 钩子把高度、透明度、下边距一起过渡，
 * 收起时 Vue 会保留旧内容直到 done()，标签 chip 不会先消失再收起。
 */
const SUBBAR_MS = 220;
const SUBBAR_EASE = "cubic-bezier(0.22, 0.61, 0.36, 1)";
const subbarTimers = new WeakMap<Element, number>();

function stopSubbarTimer(el: Element) {
  const id = subbarTimers.get(el);
  if (id !== undefined) {
    window.clearTimeout(id);
    subbarTimers.delete(el);
  }
}

function clearSubbarInline(node: HTMLElement) {
  node.style.removeProperty("height");
  node.style.removeProperty("opacity");
  node.style.removeProperty("margin-bottom");
  node.style.removeProperty("overflow");
  node.style.removeProperty("transition");
}

function subbarEnter(el: Element, done: () => void) {
  const node = el as HTMLElement;
  stopSubbarTimer(el);
  const full = node.getBoundingClientRect().height;
  const margin = getComputedStyle(node).marginBottom;
  node.style.overflow = "hidden";
  node.style.height = "0px";
  node.style.opacity = "0";
  node.style.marginBottom = "0px";
  void node.offsetHeight;
  node.style.transition = `height ${SUBBAR_MS}ms ${SUBBAR_EASE}, opacity 180ms ease, margin-bottom ${SUBBAR_MS}ms ${SUBBAR_EASE}`;
  node.style.height = `${full}px`;
  node.style.opacity = "1";
  node.style.marginBottom = margin;
  subbarTimers.set(
    el,
    window.setTimeout(() => {
      clearSubbarInline(node);
      stopSubbarTimer(el);
      done();
    }, SUBBAR_MS + 40),
  );
}

function subbarLeave(el: Element, done: () => void) {
  const node = el as HTMLElement;
  stopSubbarTimer(el);
  const full = node.getBoundingClientRect().height;
  node.style.overflow = "hidden";
  node.style.height = `${full}px`;
  node.style.opacity = "1";
  void node.offsetHeight;
  node.style.transition = `height ${SUBBAR_MS}ms ${SUBBAR_EASE}, opacity 160ms ease, margin-bottom ${SUBBAR_MS}ms ${SUBBAR_EASE}`;
  node.style.height = "0px";
  node.style.opacity = "0";
  node.style.marginBottom = "0px";
  subbarTimers.set(
    el,
    window.setTimeout(() => {
      stopSubbarTimer(el);
      done();
    }, SUBBAR_MS + 40),
  );
}

const orderEditing = ref(false);
/** 优先级编辑模式 = 已显式进入编辑 + 表格视图（卡片没有行可上下移动） */
const priorityMode = computed(() => orderEditing.value && viewMode.value === "list");
/** 当前排序就是按加载顺序（只读）：行序按块序列交错，合集也要站在真实位次上 */
const sortedByPriority = computed(() => sort.value === "priority");

/** 标签 → 数量，给筛选浮层显示命中数；统计当前选中的那套标签 */
const pickTagsOf = (mod: ModEntry) =>
  tagSource.value === "content" ? (mod.contentTags ?? []) : (mod.tags ?? []);

const tagCounts = computed<Record<string, number>>(() => {
  const map: Record<string, number> = {};
  for (const mod of mods.value) {
    for (const tag of pickTagsOf(mod)) map[tag] = (map[tag] ?? 0) + 1;
  }
  return map;
});

/** 一组标签命中「任一即可」的 mod 数（筛选浮层里分类头的合计） */
function tagCountOf(list: string[]): number {
  const set = new Set(list);
  return mods.value.filter((mod) => pickTagsOf(mod).some((tag) => set.has(tag))).length;
}

/** 搜索框提示里塞上当前筛选状态 */
const searchHint = computed(() =>
  tagFilter.value.length ? `在 ${tagFilter.value.length} 个标签筛选内搜索…` : "搜索名称 / 作者 / 标签…",
);

function labelOf(tag: string): string {
  return translateTag(tag, tagLang.value);
}

async function removeTag(tag: string) {
  await setTagFilter(tagFilter.value.filter((t) => t !== tag));
}

async function clearTags() {
  await setTagFilter([]);
}

function editPriority() {
  orderEditing.value = true;
  sort.value = "priority";
  setViewMode("list");
  toast.info("上下箭头调整加载顺序，靠上的先加载");
}

/**
 * 选排序只是换一种「看」的方式，不该顺手把整张表变成编辑态：满屏箭头、
 * 行可以拖、点行不弹详情，很多人选它只是想按加载顺序看一眼。
 *
 * 要调顺序有两条明确的路：点工具栏的「加载顺序」进编辑；或者直接拖一行——
 * 拖到别的行上时会自动切进编辑并提示松手（见 onDragIntent）。
 *
 * 换成别的排序则退出编辑：箭头旁边的数字是「块在序列里的位次」，排序一变它
 * 指的位置就不对了。
 */
watch(sort, (value) => {
  if (value !== "priority") orderEditing.value = false;
});

/** 编辑要一行一行地挪，切到卡片就没得挪了；勾选也只属于列表模式 */
watch(viewMode, (value) => {
  if (value !== "list") {
    orderEditing.value = false;
    selected.value = [];
  }
});

/**
 * 用户没进编辑态就把一行拖到了另一行上。
 *
 * 拖动换位只认加载顺序——别的排序下行的先后不代表加载先后，照视觉顺序写回去
 * 会把既有顺序打乱。所以这里直接把他送到该去的地方：切到「按加载优先级」，
 * 再提示拖第二次。这次拖拽本身注定没结果（DOM 会重排），但至少不是石沉大海。
 */
function onDragIntent() {
  if (priorityMode.value) {
    // 编辑态但不让拖：只有筛选/进文件夹这几种，说清原因，别让人以为坏了
    if (query.value.trim() || filter.value !== "all" || tagFilter.value.length) {
      toast.info("搜索或筛选时不能拖动排序，清掉筛选再拖");
    }
    return;
  }
  sort.value = "priority";
  orderEditing.value = true;
  toast.info("已切到按加载顺序，再拖一次就能换位");
}

/**
 * 把「列表里的新顺序」写回整库顺序。
 *
 * 根视图只显示未归类的 MOD（归进文件夹的在这里看不到），所以列出的这几十行不等于
 * 整库顺序：可见的那些按新顺序填回它们原来的槽位，隐藏的原位不动。否则拖一次就
 * 把文件夹里的 MOD 全挤到一边去了。
 */
async function reorderVisible(names: string[]) {
  const full = visibleMods.value.map((m) => m.fileName);
  if (names.length === full.length) {
    await reorder(names);
    return;
  }
  const keep = new Set(names);
  const slots: number[] = [];
  full.forEach((f, i) => {
    if (keep.has(f)) slots.push(i);
  });
  if (slots.length !== names.length) return;
  slots.forEach((pos, k) => {
    full[pos] = names[k];
  });
  await reorder(full);
}

/**
 * 上移 / 下移**一块**（单个 MOD 或整个合集）。
 *
 * 传 key 不传 ModEntry：合集要整块挪，它是顺序里的一个条目而不是几个成员。
 */
async function moveBlock(key: string, delta: number) {
  const blocks = orderBlocks.value.slice();
  const from = blocks.findIndex((block) => block.key === key);
  const to = from + delta;
  if (from < 0 || to < 0 || to >= blocks.length) return;
  const [moved] = blocks.splice(from, 1);
  blocks.splice(to, 0, moved);
  await reorderVisible(blocks.flatMap((block) => block.files));
}

async function onRename(mod: ModEntry, title: string | null) {
  await rename(mod, title);
}

/** 有筛选时拖拽会打乱看不见的 MOD，直接禁用（箭头按钮仍然可用） */
const dragEnabled = computed(
  () =>
    priorityMode.value &&
    !query.value.trim() &&
    filter.value === "all" &&
    tagFilter.value.length === 0,
);

const savingOrder = ref(false);

/**
 * 保存加载顺序：把整库顺序写进 `addonlist.txt` 并（按设置）锁成只读。
 *
 * 有筛选时列表里只有一部分 MOD，那就退回「按已记录的优先级」排全库顺序，
 * 不能拿可见的那几行当整库顺序写下去。
 */
async function saveCurrentOrder() {
  if (savingOrder.value) return;
  savingOrder.value = true;
  try {
    const filtered =
      !!query.value.trim() || filter.value !== "all" || tagFilter.value.length > 0;
    const ordered = filtered
      ? mods.value.slice().sort(
          (a, b) =>
            (a.priorityRank ?? Number.MAX_SAFE_INTEGER) -
            (b.priorityRank ?? Number.MAX_SAFE_INTEGER),
        )
      : visibleMods.value.slice();
    const saved = await saveOrder(ordered.map((m) => m.fileName));
    // 顺序已经落盘，没必要还停在编辑态：留着箭头会让人以为没保存成功。
    // 保存失败（saved 为 null）时反过来——留在原位，好让人接着调。
    if (saved) orderEditing.value = false;
  } finally {
    savingOrder.value = false;
  }
}

/** 拖拽结果：表格给的已经是可见顺序，未筛选时它就是整库顺序 */
/** 拖拽后是一串块 key（合集占一格），摊平成文件名再写盘 */
async function onReorderKeys(keys: string[]) {
  const filesOf = new Map(orderBlocks.value.map((block) => [block.key, block.files]));
  await reorderVisible(keys.flatMap((key) => filesOf.get(key) ?? []));
}

/**
 * 合集内上下移动：`groups.json` 里的成员顺序**就是合集内加载顺序**。
 *
 * 合集内顺序和「合集的排位」是两回事：前者决定这几个 VPK 谁先加载（分包地图
 * part1/part2 的覆盖关系），后者决定整个合集排在库里的第几位。这里调的是前者。
 */
async function onMoveMember(group: ModGroup, mod: ModEntry, delta: number) {
  const members = group.members.slice();
  const from = members.findIndex((file) => keyOf(file) === keyOf(mod.fileName));
  const to = from + delta;
  if (from < 0 || to < 0 || to >= members.length) return;
  const [moved] = members.splice(from, 1);
  members.splice(to, 0, moved);
  await setGroupMembers(group.id, members);
}

/** 整个合集启用 / 禁用：合集里每个文件都跟着走 */
async function onToggleGroupAll(group: ModGroup, enabled: boolean) {
  await setGroupEnabled(groupMembers.value[group.id] ?? [], enabled);
}

/** 批量启用 / 禁用：勾中了只改选中项，没勾则改整个库（复用合集批量逻辑） */
function setBulkEnabled(enabled: boolean) {
  void setGroupEnabled(bulkTargets.value, enabled, selected.value.length ? "选中 " : "库内 ");
}

/** 删除 MOD：二次确认（确认框是自建的，window.confirm 在 WebView2 下不弹窗） */
async function onDelete(mod: ModEntry) {
  const ok = await ask({
    title: "删除这个 MOD？",
    message: (mod.customTitle ?? mod.workshopTitle ?? mod.title).trim() || mod.fileName,
    detail: "文件移入系统回收站（可找回），并取消启用；清单和合集不动。",
    confirmText: "删除",
    danger: true,
  });
  if (ok) await deleteMod(mod);
}

/** 右键菜单里的目标是条目，删除接口要的是库内相对路径 */
function deleteNames(mods: ModEntry[]): string[] {
  return mods.map((m) => m.fileName);
}

/**
 * 删一批文件（`permanent` 为真是彻底删除）。
 *
 * 两步都要过确认：彻底删除是不可逆操作，回收站至少还能从系统回收站捞回来。
 */
async function deleteFiles(files: string[], permanent: boolean) {
  const n = files.length;
  if (!n) return;
  const ok = await ask(
    permanent
      ? {
          title: `彻底删除选中的 ${n} 个 MOD？`,
          message: "文件会被直接删除，不进系统回收站。",
          detail: "删掉就找不回来了。只是想清理列表的话，改用「移入回收站」。",
          confirmText: `彻底删除 ${n} 个`,
          cancelText: "取消",
          danger: true,
        }
      : {
          title: `删除选中的 ${n} 个 MOD？`,
          message: "文件移入系统回收站（可找回），同时取消启用；清单不动、合集只摘成员。",
          detail: "库里的 MOD 文件可能有好几个 GB，删完记得清空回收站才真正腾出空间。",
          confirmText: "移入回收站",
          danger: true,
        },
  );
  if (!ok) return;

  const res = await deleteMods(files, permanent);
  if (!res) return;
  selected.value = selected.value.filter((f) => !files.includes(f));
  if (res.failed.length) {
    const first = res.failed[0];
    toast.error(
      `${res.failed.length} 个没删掉（${first}${res.failed.length > 1 ? " …" : ""}）` +
        (permanent ? "" : "，可在文件被占用时改用「彻底删除」"),
    );
  } else {
    toast.success(
      permanent ? `已彻底删除 ${res.deleted} 个 MOD` : `已把 ${res.deleted} 个 MOD 移入回收站`,
    );
  }
}

/**
 * 「删除」那两档的菜单项：移入回收站 / 彻底删除。
 *
 * 工具栏的「删除选中」和合集右键里的「删除选中」必须完全一样 —— 两处各写一遍
 * 迟早会分叉（一边加了提示、另一边忘了），所以只留这一份。
 */
function deleteMenuItems(files: string[]): ContextMenuItem[] {
  return [
    {
      key: "del-trash",
      label: `移入回收站（${files.length} 个）`,
      hint: "可找回",
      icon: "trash",
      action: () => void deleteFiles(files, false),
    },
    {
      key: "del-forever",
      label: `彻底删除（${files.length} 个）`,
      hint: "不可恢复",
      icon: "trash",
      danger: true,
      action: () => void deleteFiles(files, true),
    },
  ];
}

/** 工具栏「删除选中」：先选回收站还是彻底删除，选择落在按钮下方 */
function openBatchDelete(event: MouseEvent) {
  if (isCardMode.value) return;
  const files = [...selected.value];
  if (!files.length) return;
  const rect = (event.currentTarget as HTMLElement).getBoundingClientRect();
  menu.value = {
    x: rect.left,
    y: rect.bottom + 6,
    items: deleteMenuItems(files),
  };
}
</script>

<template>
  <section class="view">
    <header class="head">
      <div class="head-left">
        <h1 class="head-title">
          {{ activeLibrary?.name ?? "MOD 库" }}
          <span v-if="activeLibrary" class="kind-badge" :class="activeLibrary.kind">
            {{ isGameLibrary ? "游戏库" : "自建库" }}
          </span>
        </h1>
        <p class="sub">
          {{ summary }}<template v-if="lastScan"> · 上次扫描 {{ formatRelative(lastScan.scannedAt) }}</template>
        </p>
      </div>
      <div class="head-right">
        <button class="btn btn-ghost" :disabled="launching" @click="launchGame">
          <Icon name="play" :size="15" />
          {{ launching ? "启动中…" : "启动游戏" }}
        </button>
        <button class="btn btn-ghost" :disabled="!activeLibrary" @click="openAddonsDir">
          <Icon name="folder" :size="15" />
          打开库目录
        </button>
        <!-- 和上面那个不是一回事：库可能在别的盘，这个开的是游戏安装目录下的 addons -->
        <button
          class="btn btn-ghost"
          :title="
            location
              ? `打开游戏自带的 addons：${location.addonsDir}`
              : '还没找到游戏目录，先在「设置 → 游戏目录」里填一下'
          "
          @click="openGameAddonsFolder"
        >
          <Icon name="layers" :size="15" />
          打开 Addons
        </button>
        <button class="btn btn-primary" :disabled="!activeLibrary || scanning" @click="rescan()">
          <Icon name="refresh" :size="15" :class="{ spin: scanning && scanSlow }" />
          {{ scanning && scanSlow ? "扫描中…" : "重新扫描" }}
        </button>
      </div>
    </header>

    <!-- 扫描进度：几千个文件的库首次扫描要十几秒，光看按钮变「扫描中…」会以为卡死。
         整块高度为 0、条子绝对定位悬在页头下方的留白里：进度条一出现就占位的话，
         下面整列表会跟着下移 8px，扫完再弹回来，看着就是「点一下画面跳两下」。 -->
    <div v-if="scanning && scanSlow" class="scan-slot">
      <div
        class="scan-bar"
        role="progressbar"
        :aria-valuenow="scanPercent"
        aria-valuemin="0"
        aria-valuemax="100"
      >
        <i class="scan-bar-fill" :style="{ width: `${scanPercent}%` }" />
      </div>
    </div>

    <!-- 启用 / 禁用：真的在搬文件（复制模式下单个包就有几百 MB，批量更是几分钟），
         和扫描进度共用那条悬空细条，只是取值来自 `mods://toggle` -->
    <div v-if="toggleBusy" class="scan-slot">
      <div
        class="scan-bar"
        role="progressbar"
        :aria-valuenow="togglePercent"
        aria-valuemin="0"
        aria-valuemax="100"
      >
        <i class="scan-bar-fill" :style="{ width: `${togglePercent}%` }" />
      </div>
    </div>

    <!-- 检查更新：整库一轮要打几十次 Steam 接口，和上面两条共用同一条悬空细条 -->
    <div v-if="checkingUpdates && updatesProgress" class="scan-slot">
      <div
        class="scan-bar"
        role="progressbar"
        :aria-valuenow="updatesPercent"
        aria-valuemin="0"
        aria-valuemax="100"
      >
        <i class="scan-bar-fill" :style="{ width: `${updatesPercent}%` }" />
      </div>
    </div>

    <!-- 质检：整库几千个包要逐个读目录树，同样走这条细条 -->
    <div v-if="qcRunning && qcProgress" class="scan-slot">
      <div
        class="scan-bar"
        role="progressbar"
        :aria-valuenow="qcPercent"
        aria-valuemin="0"
        aria-valuemax="100"
      >
        <i class="scan-bar-fill" :style="{ width: `${qcPercent}%` }" />
      </div>
    </div>

    <!-- 一个库都没有 -->
    <div v-if="!activeLibrary" class="empty big card fade-up">
      <div class="empty-mark"><Icon name="layers" :size="30" /></div>
      <h2>还没有 MOD 库</h2>
      <p class="muted">
        新建一个库，指定任意目录来存放 MOD。游戏自带的
        <code class="mono">left4dead2/addons</code> 不算 MOD 库 —— 那里只放游戏自己的
        内容，从库里「安装到游戏」时才往里建链接。
      </p>
      <div class="empty-actions">
        <button class="btn btn-primary" @click="emit('create-library')">
          <Icon name="plus" :size="15" />
          新建库
        </button>
      </div>
      <p class="hint faint">游戏目录可以稍后再指定，不影响先建库</p>
    </div>

    <template v-else>
      <div v-if="!location" class="banner">
        <Icon name="info" :size="14" />
        <span>还没有定位到游戏，库里的 mod 暂时无法安装进游戏。</span>
        <button class="sub-link" @click="detectGame()">自动探测游戏</button>
      </div>

      <div class="toolbar">
        <label class="search">
          <Icon name="search" :size="15" class="search-icon" />
          <input v-model="query" class="input search-input" :placeholder="searchHint" />
          <button v-if="query" class="clear" title="清空" @click="query = ''">
            <Icon name="x" :size="12" />
          </button>
        </label>

        <div class="segmented" ref="segBar">
          <span
            class="seg-thumb"
            :class="{ ready: segReady }"
            :style="{ transform: `translateX(${segThumb.x}px)`, width: `${segThumb.w}px` }"
            aria-hidden="true"
          />
          <button
            v-for="(item, index) in filters"
            :key="item.key"
            :ref="(el) => setSegRef(el, index)"
            class="seg"
            :class="{ active: filter === item.key }"
            @click="filter = item.key"
          >
            {{ item.label }}
            <span class="seg-count">{{ item.count }}</span>
          </button>
        </div>

        <TagFilterPopover
          :tags="allTags"
          :selected="tagFilter"
          :counts="tagCounts"
          :count-of="tagCountOf"
          :lang="tagLang"
          @update="setTagFilter"
        />

        <select v-model="sort" class="input select" title="排序方式">
          <option value="default">默认排序</option>
          <option value="title">按名称</option>
          <option value="size">按体积</option>
          <option value="recent">按安装时间</option>
          <option value="priority">按优先级</option>
        </select>

        <button
          class="btn btn-sm prio-btn"
          :class="{ on: priorityMode }"
          :title="priorityMode ? '退出编辑（仍按加载顺序显示）' : '编辑 MOD 加载优先级'"
          @click="priorityMode ? (orderEditing = false) : editPriority()"
        >
          <Icon name="swap" :size="13" />
          加载顺序
        </button>

        <button
          class="btn btn-sm"
          :class="{ on: selected.length > 0 }"
          :title="
            selected.length > 0
              ? `只检查勾中的 ${selected.length} 个 MOD 有没有新版`
              : '检查工坊来源的 MOD 有没有新版（按工坊更新时间比，不下文件）'
          "
          :disabled="checkingUpdates"
          @click="checkUpdates()"
        >
          <Icon name="update" :size="13" />
          {{
            checkingUpdates
              ? updatesProgress
                ? `检查中 ${updatesProgress.done}/${updatesProgress.total}`
                : "检查中…"
              : "检查更新"
          }}
        </button>

        <button
          class="btn btn-sm"
          :class="{ on: selected.length > 0 }"
          :disabled="verifying.length > 0 || verifyJobRunning || !libraryMods.length"
          :title="
            verifyJobRunning || verifying.length > 0
              ? '校验还在跑，可在「下载」页停止'
              : selected.length > 0
                ? `校验勾中的 ${selected.length} 个 MOD：后台多线程，进度在「下载」页`
                : '校验整个库：后台多线程，进度和停止都在「下载」页'
          "
          @click="verifyToolbar()"
        >
          <Icon name="check" :size="13" />
          {{ verifyJobRunning || verifying.length > 0 ? "校验中…" : "校验" }}
        </button>

        <button
          class="btn btn-sm"
          :class="{ on: selected.length > 0 }"
          :disabled="qcRunning || !libraryMods.length"
          :title="
            qcRunning
              ? '质检还在跑'
              : selected.length > 0
                ? `只质检勾中的 ${selected.length} 个 MOD：判断装进游戏会不会生效`
                : '质检整个库：判断每个包装进 addons 会不会生效，无效的打红标'
          "
          @click="qcMods()"
        >
          <Icon name="shield" :size="13" />
          {{
            qcRunning
              ? qcProgress
                ? `质检中 ${qcProgress.done}/${qcProgress.total}`
                : "质检中…"
              : "质检"
          }}
        </button>

        <button
          class="btn btn-sm"
          :disabled="selectionGrouped"
          :title="
            selectionGrouped
              ? '选中的里有已在合集中的文件（选中合集本身也是这样）：合集不能再套合集，先从原来的合集里移出来'
              : '新建合集：几个 VPK 合起来才算一个 MOD（比如分包地图），选中 MOD 后再点这里'
          "
          @click="onNewGroup()"
        >
          <Icon name="package" :size="13" />
          新建合集
        </button>

        <button class="btn btn-sm" title="MOD 清单：把常一起用的 MOD 归到一块，可分享" @click="showLists = true">
          <Icon name="lists" :size="13" />
          清单
        </button>

        <button
          class="btn btn-sm"
          :class="{ on: selected.length > 0 }"
          :title="
            conflictsRunning
              ? '检测还在跑，点开看进度'
              : selected.length > 0
                ? `只检测勾中的 ${selected.length} 个 MOD：按加载顺序比对它们的包内路径`
                : '按加载顺序检测路径冲突：先加载的 MOD 先占用包内路径，后面带的同名路径不生效'
          "
          @click="checkConflicts()"
        >
          <Icon name="conflict" :size="13" />
          {{ conflictsRunning ? "检测中…" : "冲突检测" }}
        </button>

        <button
          class="btn btn-sm del-many"
          :class="{ on: !isCardMode && selected.length > 0 }"
          :disabled="isCardMode || !selected.length"
          :title="
            isCardMode
              ? '卡片模式不支持勾选，切回列表视图后再批量删除'
              : selected.length
                ? `删除勾中的 ${selected.length} 个 MOD：可选移入回收站或彻底删除`
                : '先勾选要删除的 MOD（Ctrl 点击多选、Shift 连选）'
          "
          @click="openBatchDelete"
        >
          <Icon name="trash" :size="13" />
          删除选中
        </button>

        <button
          class="btn btn-sm"
          :class="{ on: !isCardMode && selected.length > 0 }"
          :disabled="!activeLibrary || !bulkDisabledCount"
          :title="
            selected.length
              ? `启用勾中的 ${selected.length} 个 MOD`
              : `启用库内全部 ${libraryMods.length} 个 MOD（当前已启用 ${enabledCount} 个）`
          "
          @click="setBulkEnabled(true)"
        >
          <Icon name="check" :size="13" />
          {{ selected.length ? "启用选中" : "全部启用" }}
        </button>
        <button
          class="btn btn-sm"
          :class="{ on: !isCardMode && selected.length > 0 }"
          :disabled="!activeLibrary || !bulkEnabledCount"
          :title="
            selected.length
              ? `禁用勾中的 ${selected.length} 个 MOD`
              : `禁用库内全部 ${libraryMods.length} 个 MOD（当前已禁用 ${disabledCount} 个）`
          "
          @click="setBulkEnabled(false)"
        >
          <Icon name="x" :size="13" />
          {{ selected.length ? "禁用选中" : "全部禁用" }}
        </button>

        <!-- 显示方式接着按钮流走，靠 margin-left:auto 顶到这一行的右端。
             以前给它 flex-basis:100% 单独占一行，确实稳，但那一行除了它整片是空的，
             看着像和上面那排按钮「分家」了。窗口最窄 1100px 时它也塞得下，
             只有极端窄的情况才会自己换行。 -->
        <div class="view-switch" role="group" aria-label="显示方式">
          <button
            v-for="mode in viewModes"
            :key="mode.key"
            class="view-btn"
            :class="{ active: viewMode === mode.key }"
            :data-tip="`${mode.label} · ${mode.hint}`"
            :aria-label="`${mode.label}：${mode.hint}`"
            :aria-pressed="viewMode === mode.key"
            @click="setViewMode(mode.key)"
          >
            <Icon :name="mode.icon" :size="15" />
          </button>
        </div>
      </div>

      <!-- 已选标签 / 优先级编辑提示 -->
      <Transition :css="false" @enter="subbarEnter" @leave="subbarLeave">
        <div v-if="tagFilter.length || priorityMode" class="sub-bar">
          <template v-if="tagFilter.length">
            <span class="sub-label">标签筛选</span>
            <button v-for="tag in tagFilter" :key="tag" class="tag-chip" @click="removeTag(tag)">
              {{ labelOf(tag) }}
              <Icon name="x" :size="10" />
            </button>
            <button class="sub-link" @click="clearTags">清空</button>
          </template>
          <span v-if="priorityMode" class="sub-tip">
            <Icon name="arrowUp" :size="12" />
            调整加载顺序：靠上的先加载{{
              isGameLibrary ? "，会同步写入 addonlist.txt" : "，已装进游戏的那批按这个顺序写进游戏 addonlist.txt"
            }}
          </span>
          <button
            v-if="priorityMode"
            class="btn btn-sm sub-save"
            :disabled="savingOrder"
            :title="
              isGameLibrary
                ? '把当前顺序写进 left4dead2/addonlist.txt，并按设置设为只读'
                : '自建库没有 addonlist.txt，顺序只记在库内'
            "
            @click="saveCurrentOrder"
          >
            <Icon name="check" :size="12" />
            {{ savingOrder ? "写入中…" : "保存顺序" }}
          </button>
        </div>
      </Transition>

      <div v-if="warnings.length" class="warn">
        <button class="warn-head" @click="showWarnings = !showWarnings">
          <Icon name="alert" :size="14" />
          <span>{{ warnings.length }} 个文件无法解析</span>
          <span class="warn-more">{{ showWarnings ? "收起" : "查看" }}</span>
        </button>
        <ul v-if="showWarnings" class="warn-list">
          <li v-for="w in warnings" :key="w" class="mono">{{ w }}</li>
        </ul>
      </div>

      <!-- 列表区：只有这里滚动，页头 / 工具栏固定在上方 -->
      <div class="list-area">
        <!-- 骨架屏 -->
        <div v-if="firstLoad && scanning" class="skeleton-table">
          <div v-for="i in 8" :key="i" class="skeleton-row">
            <div class="skeleton sk-thumb" />
            <div class="sk-lines">
              <div class="skeleton line" style="width: 38%" />
              <div class="skeleton line small" style="width: 22%" />
            </div>
            <div class="skeleton line small" style="width: 54px" />
            <div class="skeleton line small" style="width: 76px" />
          </div>
        </div>

        <!-- 表格 / 卡片 -->
        <div
          v-else-if="shownMods.length || groups.length"
          ref="listBodyEl"
          class="list-body"
          :class="{ dim: scanning && scanSlow, scrolls: viewMode !== 'list' }"
        >
          <ModTable
            v-if="viewMode === 'list' && (shownMods.length || listGroups.length)"
            :key="`${filter}-${sort}`"
            :mods="shownMods"
            :groups="listGroups"
            :group-members="groupMembers"
            :group-sizes="groupSizes"
            :group-expanded="expandedGroups"
            :group-sha1="sha1Map"
            :group-computing="computingSha1"
            :priority-mode="priorityMode"
            :sorted-by-priority="sortedByPriority"
            :order-keys="orderKeys"
            :drag-enabled="dragEnabled"
            :tag-lang="tagLang"
            :tag-source="tagSource"
            :selected="selected"
            @open="emit('open-detail', $event)"
            @toggle="emit('toggle', $event)"
            @rename="onRename"
            @move="moveBlock"
            @reorder="onReorderKeys"
            @drag-intent="onDragIntent"
            @delete="onDelete"
            @update:selected="selected = $event"
            @menu="openRowMenu"
            @group-toggle="toggleGroup"
            @group-menu="openGroupMenu"
            @group-rename="onRenameGroup"
            @group-disband="onDeleteGroup"
            @group-remove-member="onRemoveMember"
            @group-move-member="onMoveMember"
            @group-toggle-all="onToggleGroupAll"
            @group-drop="onGroupDrop"
            @copy="copyText"
          />
          <div
            v-else-if="viewMode !== 'list'"
            :key="`${filter}-${sort}`"
            ref="gridEl"
            class="grid"
            :class="{ sm: viewMode === 'thumb', uniform: gridWindow.uniform.value }"
            :style="gridStyle"
          >
            <GroupCard
              v-for="group in listGroups"
              :key="`group-${group.id}`"
              :group="group"
              :members="groupMembers[group.id] ?? []"
              :expanded="expandedGroups.includes(group.id)"
              :sha1="sha1Map"
              :computing="computingSha1 && expandedGroups.includes(group.id)"
              :total-bytes="groupSizes[group.id] ?? 0"
              :busy="(groupMembers[group.id] ?? []).some((m) => isBusy(m.fileName))"
              :size="viewMode === 'thumb' ? 'sm' : 'md'"
              @toggle="toggleGroup(group.id)"
              @rename="onRenameGroup(group)"
              @disband="onDeleteGroup(group)"
              @menu="openGroupMenu(group, $event)"
              @open="emit('open-detail', $event)"
              @remove-member="onRemoveMember(group, $event)"
              @move-member="(mod, delta) => onMoveMember(group, mod, delta)"
              @toggle-all="onToggleGroupAll(group, $event)"
              @copy="copyText"
            />
            <!-- 跳过的行：跨整行的占位，按行数 span，网格总高度和滚动条长度都不变 -->
            <div
              v-if="gridWindow.padTopRows.value > 0"
              class="grid-pad"
              :style="{ gridRow: `span ${gridWindow.padTopRows.value}` }"
            />
            <ModCard
              v-for="mod in windowMods"
              :key="mod.fileName"
              :mod="mod"
              :size="viewMode === 'thumb' ? 'sm' : 'md'"
              :static="gridVirtual"
              :busy="isBusy(mod.fileName)"
              :picked="!isCardMode && selected.includes(mod.fileName)"
              :drag-names="dragNamesOf(mod)"
              @toggle="emit('toggle', mod)"
              @open="emit('open-detail', mod)"
              @delete="onDelete(mod)"
              @menu="onCardMenu"
              @pick="onCardPick"
            />
            <div
              v-if="gridWindow.padBottomRows.value > 0"
              class="grid-pad"
              :style="{ gridRow: `span ${gridWindow.padBottomRows.value}` }"
            />
          </div>
        </div>

        <!-- 空列表：不要卡片底。列表区本来就快半屏高，一张横贯整页的白板
             只剩中间一小撮内容，看着像条白带；底色去掉，图标文字直接落在
             页面空白里居中。 -->
        <div v-else class="empty fade-up">
          <div class="empty-mark subtle"><Icon name="library" :size="26" /></div>
          <h3>{{ emptyTitle }}</h3>
          <template v-if="query.trim() || tagFilter.length">
            <p class="muted">换个关键词，或清掉标签筛选再试。</p>
            <button v-if="tagFilter.length" class="btn btn-sm" @click="clearTags">清空标签筛选</button>
          </template>
          <template v-else>
            <p class="muted">
              把 <code class="mono">.vpk</code> 文件放进下面的目录，然后点「重新扫描」。
            </p>
            <button class="path-box" @click="openAddonsDir">
              <Icon name="folder" :size="13" />
              <span class="mono ellipsis">{{ libraryPath }}</span>
              <Icon name="external" :size="12" />
            </button>
          </template>
        </div>

      </div>
    </template>

    <!-- 组件的挂载由父级 v-if 控制，过渡只能包在这里 -->
    <Transition name="ovl">
      <UpdateModsDialog
        v-if="showUpdates"
        :rows="updates"
        :busy="updatingMods"
        :checking="checkingUpdates"
        :progress="updatesProgress"
        :library-name="activeLibrary?.name ?? '当前库'"
        :scope-note="updatesScope"
        @update="updateOne"
        @recheck="recheckUpdates()"
        @close="showUpdates = false"
      />
    </Transition>

    <Transition name="ovl">
      <ModListsDialog
        v-if="showLists"
        :library-id="activeLibrary?.id ?? null"
        :library-name="activeLibrary?.name ?? '当前库'"
        :mods="mods"
        @close="closeListsDialog"
        @goto="emit('goto', $event)"
      />
    </Transition>

    <!-- 单条质检的明细：行右键跑完自动顶上来，重跑就地再读一次目录树 -->
    <QcDialog
      v-if="qcDialogReport && qcDialogMod"
      :report="qcDialogReport"
      :busy="qcDialogBusy"
      :title="qcDialogTitle"
      :file="qcDialogMod.fileName"
      :library-id="activeLibrary?.id ?? null"
      @rerun="rerunQcDialog"
      @close="closeQcDialog"
    />

    <ContextMenu
      v-if="menu"
      :x="menu.x"
      :y="menu.y"
      :items="menu.items"
      @close="menu = null"
    />
  </section>
</template>

<style scoped>
.view {
  height: 100%;
  /* 整页不滚：滚动交给列表区，页头 / 工具栏 / 页脚始终留在原位 */
  overflow: hidden;
  padding: 22px 26px 26px;
  display: flex;
  flex-direction: column;
}

/* 除列表区以外的块都按自身高度占位，窗口变矮时宁可裁列表也不挤压工具栏 */
.view > *:not(.list-area) {
  flex-shrink: 0;
}

/* 列表区：吃满剩余高度，内部自己滚（表格滚在表内，卡片滚在这一层） */
.list-area {
  flex: 1;
  min-height: 0;
  display: flex;
  flex-direction: column;
  overflow: hidden;
}

.list-body {
  flex: 1;
  min-height: 0;
  display: flex;
  flex-direction: column;
  /* 表格的响应式列宽按**这里**的实际宽度算，不看视口：
     侧栏固定 270px，1280 的窗口里表格只有 900 出头，按视口判断永远慢半拍
     （名称被挤成一串省略号，右边几列还留着大把空地）。 */
  container: modlist / inline-size;
}

/* 卡片视图整块滚；表格视图由 .table 内部滚（表头才能吸顶） */
.list-body.scrolls {
  overflow-y: auto;
  overflow-x: hidden;
  /* 留一点余量，卡的阴影不被滚动容器裁掉 */
  padding-right: 3px;
}

.list-body.scrolls > .grid {
  flex: 0 0 auto;
}

/*
 * 表格 / 卡片切换时，新容器淡着落定。
 *
 * 两个容器是 `v-if / v-else-if` 的互斥分支，切换时旧的被摘掉、新的新建，
 * 所以挂在容器自己身上的 animation 每次都重放，不必再包一层 `<Transition>`。
 *
 * 「大图 ↔ 缩略图」不换容器，只给 `.grid` 加 `.sm`：同一个 animation 名字在
 * 元素没重建时不会重播，所以缩略图那条换一个名字——名字一变就是一条新动画。
 * 两套排法差别只在卡片尺寸，淡入即可，位移反而会显得整块版面在跳。
 */
.list-body > .table,
.list-body > .grid {
  animation: view-in 0.16s cubic-bezier(0.22, 0.61, 0.36, 1) both;
}

.list-body > .grid.sm {
  animation-name: view-in-soft;
}

@keyframes view-in {
  from {
    opacity: 0;
    transform: translateY(4px);
  }
}

@keyframes view-in-soft {
  from {
    opacity: 0;
  }
}

@media (prefers-reduced-motion: reduce) {
  .list-body > .table,
  .list-body > .grid {
    animation: none;
  }
}

/* 空态在列表区里垂直居中，不要贴在上沿 */
.list-area > .empty {
  margin: auto 0;
}

.head {
  display: flex;
  align-items: flex-start;
  justify-content: space-between;
  gap: 16px;
  margin-bottom: 16px;
}

.head h1 {
  font-size: 21px;
  font-weight: 650;
  letter-spacing: 0.4px;
}

.head-title {
  display: flex;
  align-items: center;
  gap: 9px;
}

.kind-badge {
  font-size: 10px;
  font-weight: 600;
  letter-spacing: 0.6px;
  padding: 2px 7px;
  border-radius: 5px;
  color: var(--text-2);
  background: var(--fill);
  border: 1px solid var(--border);
}

.kind-badge.game {
  color: var(--accent-text);
  background: var(--accent-soft);
  border-color: var(--accent-line);
}

.banner {
  display: flex;
  align-items: center;
  gap: 7px;
  margin-bottom: 12px;
  padding: 8px 11px;
  border-radius: 8px;
  background: var(--fill-soft);
  border: 1px solid var(--border);
  color: var(--text-3);
  font-size: 11.5px;
}

.sub {
  margin-top: 3px;
  font-size: 12px;
  color: var(--text-3);
}

/* 扫描进度条：2px 足够，不占版面，但一眼能看出在动 */
/* 进度条的占位槽：高度恒为 0，插进来不推挤任何东西 */
.scan-slot {
  position: relative;
  height: 0;
  flex-shrink: 0;
}

.scan-bar {
  /* -9px 正好落进页头下方那 16px 的留白里，上下各留 7px */
  position: absolute;
  top: -9px;
  left: 0;
  right: 0;
  height: 2px;
  border-radius: 2px;
  background: var(--line-soft);
  overflow: hidden;
}

.scan-bar-fill {
  display: block;
  height: 100%;
  border-radius: 2px;
  background: var(--accent);
  transition: width 0.2s ease;
}

.head-right {
  display: flex;
  gap: 8px;
}

.toolbar {
  display: flex;
  align-items: center;
  gap: 8px;
  flex-wrap: wrap;
  margin-bottom: 12px;
}

.search {
  position: relative;
  flex: 1 1 200px;
  max-width: 320px;
  min-width: 160px;
  display: flex;
  align-items: center;
}

.search-icon {
  position: absolute;
  left: 10px;
  color: var(--text-3);
  pointer-events: none;
}

.search-input {
  padding-left: 31px;
  padding-right: 28px;
}

.clear {
  position: absolute;
  right: 8px;
  color: var(--text-3);
  display: grid;
  place-items: center;
  width: 18px;
  height: 18px;
  border-radius: 50%;
}

.clear:hover {
  color: var(--text);
  background: var(--hover-strong);
}

.segmented {
  position: relative;
  display: flex;
  gap: 2px;
  padding: 3px;
  background: var(--fill);
  border: 1px solid var(--border);
  border-radius: 9px;
  flex: 0 0 auto;
}

/* 选中背景滑块：绝对定位在轨道内，切换时左右滑过去。
   初始 left 从 0 起、宽度由 JS 量当前按钮得到，用 transform 平移做动画。
   ready 之前 opacity 0，避免首帧宽度还是 0 时闪一下。 */
.seg-thumb {
  position: absolute;
  top: 3px;
  bottom: 3px;
  left: 0;
  border-radius: 6px;
  background: var(--seg-active-bg);
  box-shadow: var(--shadow-sm), inset 0 0 0 1px var(--border);
  opacity: 0;
  pointer-events: none;
  transition:
    transform 0.24s cubic-bezier(0.4, 0, 0.2, 1),
    width 0.24s cubic-bezier(0.4, 0, 0.2, 1),
    opacity 0.15s;
}

.seg-thumb.ready {
  opacity: 1;
}

.seg {
  position: relative;
  height: 24px;
  padding: 0 9px;
  border-radius: 6px;
  font-size: 12px;
  color: var(--text-2);
  display: inline-flex;
  align-items: center;
  gap: 5px;
  background: transparent;
  transition: color 0.15s;
}

.seg:hover {
  color: var(--text);
}

.seg:active {
  transform: scale(0.96);
}

.seg.active {
  color: var(--text);
}

.seg-count {
  font-size: 10.5px;
  color: var(--text-3);
}

.seg.active .seg-count {
  color: var(--accent-text);
}

.select {
  width: 118px;
  flex: 0 0 auto;
  cursor: pointer;
  color: var(--text-2);
}

/* 优先级编辑开关 */
.prio-btn {
  flex: 0 0 auto;
  gap: 5px;
  color: var(--text-2);
}

.prio-btn.on {
  color: var(--accent-text);
  border-color: var(--accent-line);
  background: var(--accent-soft);
}

/* 有勾选时才亮成危险色：平时是个灰按钮，不抢「重新扫描」的注意力 */
.del-many {
  flex: 0 0 auto;
  gap: 5px;
  color: var(--text-2);
}

.del-many.on:not(:disabled) {
  color: var(--danger-text);
  border-color: var(--danger-line);
  background: var(--danger-soft);
}

.del-many.on:not(:disabled):hover {
  background: var(--danger-soft);
  border-color: var(--danger-text);
}

/* 显示方式：留在按钮流里，auto 外边距把它顶到当前行最右端，
   和「全部禁用」并排；把它放大到 100% 单独占行会留一整片空白。 */
.view-switch {
  display: flex;
  gap: 2px;
  padding: 3px;
  background: var(--fill);
  border: 1px solid var(--border);
  border-radius: 9px;
  flex: 0 0 auto;
  margin-left: auto;
  align-self: center;
}

.view-btn {
  position: relative;
  width: 28px;
  height: 24px;
  display: grid;
  place-items: center;
  border-radius: 6px;
  color: var(--text-3);
  transition: background 0.15s, color 0.15s;
}

/* 自绘提示：朝上弹，右对齐到按钮自身的右边缘。
   朝下时正好压到工具栏面板的下沿 —— 面板是带圆角的半透明底，弹出的那块被截成
   一条边（截图里就是一条黑边），所以改成往上，落在面板内，怎么都不会被切。 */
.view-btn::after {
  content: attr(data-tip);
  position: absolute;
  bottom: calc(100% + 7px);
  right: 0;
  z-index: 40;
  padding: 5px 8px;
  border-radius: 6px;
  background: var(--tip-bg);
  border: 1px solid var(--tip-border);
  color: var(--tip-text);
  font-size: 11.5px;
  font-weight: 400;
  line-height: 1.25;
  white-space: nowrap;
  box-shadow: var(--shadow-md);
  opacity: 0;
  transform: translateY(3px);
  pointer-events: none;
  transition: opacity 0.13s ease 0.12s, transform 0.13s ease 0.12s;
}

.view-btn:hover::after,
.view-btn:focus-visible::after {
  opacity: 1;
  transform: translateY(0);
}

.view-btn:hover {
  color: var(--text);
}

.view-btn.active {
  background: var(--seg-active-bg);
  color: var(--accent-text);
  box-shadow: var(--shadow-sm), inset 0 0 0 1px var(--border);
}

/* 已选标签 / 优先级提示 */
.sub-bar {
  display: flex;
  align-items: center;
  gap: 6px;
  flex-wrap: wrap;
  margin-bottom: 10px;
  padding: 6px 9px;
  border-radius: 8px;
  background: var(--fill-soft);
  border: 1px solid var(--border);
}

.sub-label {
  font-size: 10.5px;
  color: var(--text-3);
}

.tag-chip {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  height: 20px;
  padding: 0 7px;
  border-radius: 5px;
  font-size: 11px;
  color: var(--accent-text);
  background: var(--accent-soft);
  border: 1px solid var(--accent-line);
}

.tag-chip:hover {
  color: var(--danger-text);
  border-color: var(--danger-line);
  background: var(--danger-soft);
}

.sub-link {
  font-size: 11.5px;
  color: var(--accent-text);
}

.sub-link:hover {
  text-decoration: underline;
}

.sub-tip {
  display: inline-flex;
  align-items: center;
  gap: 5px;
  font-size: 11px;
  color: var(--warn-text);
}

/* 保存顺序：钉在提示条右侧，调完顺序顺手就能点 */
.sub-save {
  margin-left: auto;
  gap: 5px;
  flex: 0 0 auto;
}

.warn {
  margin-bottom: 12px;
  border: 1px solid var(--warn-line);
  background: var(--warn-soft);
  border-radius: 9px;
  overflow: hidden;
}

.warn-head {
  display: flex;
  align-items: center;
  gap: 8px;
  width: 100%;
  height: 34px;
  padding: 0 12px;
  color: var(--warn-text);
  font-size: 12.5px;
}

.warn-more {
  margin-left: auto;
  color: var(--warn-text);
  opacity: 0.75;
  font-size: 11.5px;
}

.warn-list {
  margin: 0;
  padding: 2px 12px 10px 30px;
  color: var(--warn-text);
  display: flex;
  flex-direction: column;
  gap: 3px;
  max-height: 160px;
  overflow-y: auto;
}

.grid {
  display: grid;
  grid-template-columns: repeat(auto-fill, minmax(min(226px, 100%), 1fr));
  gap: 16px;
  transition: opacity 0.2s;
}

.grid.sm {
  grid-template-columns: repeat(auto-fill, minmax(min(152px, 100%), 1fr));
  gap: 11px;
}

/* 窗口化滚动的占位块：跨整行占位，自己不吃列宽也不吃行高 */
.grid > .grid-pad {
  grid-column: 1 / -1;
  min-width: 0;
}

/* 窗口化时锁死行高：行距必须可预测，否则补出来的占位高度会跟实际差开，
   几百行下来滚到底就是一大片空白。卡片本来就被同一行最高的那张撑满，
   统一之后只是把「行内补齐」变成「全表补齐」 */
.grid.uniform {
  grid-auto-rows: var(--grid-row-h);
}

.dim {
  opacity: 0.55;
}

.skeleton-table {
  display: flex;
  flex-direction: column;
  gap: 1px;
  border: 1px solid var(--border);
  border-radius: 11px;
  overflow: hidden;
  background: var(--panel);
}

.skeleton-row {
  display: flex;
  align-items: center;
  gap: 12px;
  padding: 9px 12px;
  border-bottom: 1px solid var(--line-soft);
}

.skeleton-row:last-child {
  border-bottom: none;
}

.sk-thumb {
  width: 34px;
  height: 34px;
  border-radius: 6px;
  flex: 0 0 auto;
}

.sk-lines {
  flex: 1;
  display: flex;
  flex-direction: column;
  gap: 6px;
}

.sk-lines .line {
  margin: 0;
}

.line {
  height: 9px;
  margin: 0;
}

.line.small {
  height: 8px;
}

.empty {
  display: flex;
  flex-direction: column;
  align-items: center;
  text-align: center;
  gap: 8px;
  padding: 40px 24px;
  margin: 12px 0;
}

.empty.big {
  padding: 56px 24px;
  margin: auto 0;
}

.empty h2 {
  font-size: 17px;
  font-weight: 600;
}

.empty h3 {
  font-size: 15px;
  font-weight: 600;
}

.empty p {
  max-width: 460px;
  font-size: 12.5px;
  line-height: 1.7;
}

.empty-mark {
  width: 62px;
  height: 62px;
  border-radius: 16px;
  display: grid;
  place-items: center;
  color: var(--accent-text);
  background: var(--mark-bg);
  border: 1px solid var(--accent-line);
  box-shadow: var(--mark-shadow);
  margin-bottom: 4px;
}

.empty-mark.subtle {
  width: 52px;
  height: 52px;
  color: var(--text-3);
  background: var(--fill-soft);
  border-color: var(--border-strong);
  box-shadow: none;
}

.empty-actions {
  display: flex;
  gap: 8px;
  margin-top: 8px;
}

.hint {
  font-size: 11.5px;
  margin-top: 2px;
}

.path-box {
  display: flex;
  align-items: center;
  gap: 8px;
  max-width: 100%;
  height: 32px;
  padding: 0 10px;
  margin-top: 6px;
  border-radius: 8px;
  border: 1px solid var(--border);
  background: var(--input-bg);
  color: var(--text-2);
  font-size: 11.5px;
  transition: border-color 0.15s, color 0.15s;
}

.path-box:hover {
  border-color: var(--accent-line);
  color: var(--text);
}

.ellipsis {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

code.mono {
  background: var(--fill);
  padding: 1px 5px;
  border-radius: 4px;
  font-size: 11px;
}

.spin {
  animation: spin 0.9s linear infinite;
}
</style>
