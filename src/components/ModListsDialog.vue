<script setup lang="ts">
import { computed, nextTick, onMounted, onUnmounted, ref, watch } from "vue";
import qrcode from "qrcode-generator";
import jsQR from "jsqr";
import { api, toMessage } from "@/api";
import Icon from "@/components/Icon.vue";
import TagFilterPopover from "@/components/TagFilterPopover.vue";
import { ask, askChoice } from "@/composables/useConfirm";
import { confirmBulk } from "@/composables/useBulkConfirm";
import { confirmMeteredDownload } from "@/composables/useMeteredGuard";
import { promptText } from "@/composables/usePrompt";
import { useApplyList } from "@/composables/useApplyList";
import { chooseInstallMode } from "@/composables/useInstallModeChoice";
import { useConflicts } from "@/composables/useConflicts";
import { activeTags, useLibrary } from "@/composables/useLibrary";
import { useToast } from "@/composables/useToast";
import { decodeShare, encodeShare } from "@/modlist";
import { translateTag } from "@/tags";
import type { InstallMode, ListItem, ModEntry, ModGroup, ModList } from "@/types";
import { copyText, formatBytes } from "@/utils";

const props = defineProps<{
  libraryId: string | null;
  libraryName: string;
  /** 当前库里的全部 MOD，用来挑选和判断「缺失」 */
  mods: ModEntry[];
}>();

const emit = defineEmits<{
  (e: "close"): void;
  /** 点「先下载」后让外层把下载页露出来 */
  (e: "goto", view: "downloads"): void;
}>();

const toast = useToast();
/** 标签语言跟着设置走（与库页面的筛选浮层同一个来源） */
const { tagLang, isGameLibrary, installMode, hasGame, activeId, refresh, displayTitle, groups } =
  useLibrary();
/** 应用清单的进度对话框（单例，挂在 App 上） */
const { run: runApply } = useApplyList();

const lists = ref<ModList[]>([]);
const selectedId = ref<string | null>(null);
const loading = ref(true);
const busy = ref(false);
/** 删除请求在飞：按钮单独禁用，避免确认框连开好几个 */
const deleting = ref(false);

/** edit = 编辑清单内容，pick = 从库里挑，share = 分享，import = 导入分享码 */
const mode = ref<"edit" | "pick" | "share" | "import">("edit");

/** 左侧清单列表的搜索词：只用来筛，不再兼职新建 */
const listQuery = ref("");
const filteredLists = computed(() => {
  const q = listQuery.value.trim().toLowerCase();
  if (!q) return lists.value;
  return lists.value.filter((item) => item.name.toLowerCase().includes(q));
});
const renaming = ref(false);
const renameDraft = ref("");

const pickQuery = ref("");
const picked = ref<Set<string>>(new Set());
/** 「添加 MOD」候选列表的标签筛选（与库页面一样：命中任一即显示） */
const pickTags = ref<string[]>([]);
/** 清单内容自身的标签筛选（同样的判定、同样的控件） */
const listTags = ref<string[]>([]);

const importCode = ref("");
const importError = ref("");

const selected = computed(() => lists.value.find((l) => l.id === selectedId.value) ?? null);

/** 换清单就把上一轮的标签筛选清掉（标签是按内容算的，换一本就不适用了） */
watch(selectedId, () => {
  listTags.value = [];
});

/** 库内文件名（小写）→ 用来判断清单里的条目还在不在 */
const existing = computed(() => {
  const map = new Map<string, ModEntry>();
  for (const mod of props.mods) map.set(mod.fileName.replace(/\\/g, "/").toLowerCase(), mod);
  return map;
});

/**
 * 清单条目里有多少「库里没有」。
 *
 * 优先按**工坊 id** 判：同一个 MOD 在游戏库叫 `workshop/123.vpk`、在自建库叫
 * `123/123.vpk`，光比文件名会把明明下过的条目误判成缺失。
 * 没有工坊 id 的（本地导入的 vpk）才退回比文件名。
 */
const existingById = computed(() => {
  const map = new Map<string, ModEntry>();
  for (const mod of props.mods) {
    if (mod.workshopId) map.set(mod.workshopId, mod);
  }
  return map;
});

function isMissing(item: ListItem): boolean {
  if (item.workshopId) return !existingById.value.has(item.workshopId);
  return !existing.value.has(item.file.replace(/\\/g, "/").toLowerCase());
}

/**
 * 清单条目 → 库里对应的 MOD。
 *
 * 清单只存「引用」（文件名 + 工坊 id），标签得从库里反查回来。
 * 优先按工坊 id（同一个 MOD 在游戏库和自建库文件名不一样），
 * 找不到再按文件名。
 */
function modOfItem(item: ListItem): ModEntry | undefined {
  if (item.workshopId) {
    const byId = existingById.value.get(item.workshopId);
    if (byId) return byId;
  }
  return existing.value.get(item.file.replace(/\\/g, "/").toLowerCase());
}

/** 清单里出现过的全部标签（按当前标签来源算） */
const listTagSet = computed<string[]>(() => {
  const set = new Set<string>();
  for (const item of selected.value?.mods ?? []) {
    const mod = modOfItem(item);
    if (!mod) continue;
    for (const tag of activeTags(mod)) set.add(tag);
  }
  return [...set].sort((a, b) => a.localeCompare(b, "zh-CN"));
});

/** 标签 → 清单内的条目数 */
const listTagCounts = computed<Record<string, number>>(() => {
  const map: Record<string, number> = {};
  for (const item of selected.value?.mods ?? []) {
    const mod = modOfItem(item);
    if (!mod) continue;
    for (const tag of activeTags(mod)) map[tag] = (map[tag] ?? 0) + 1;
  }
  return map;
});

/** 一组标签命中「任一即可」的条目数（浮层里分类头的合计） */
function listTagCountOf(list: string[]): number {
  const set = new Set(list);
  return (selected.value?.mods ?? []).filter((item) => {
    const mod = modOfItem(item);
    return mod ? activeTags(mod).some((tag) => set.has(tag)) : false;
  }).length;
}

/** 库内文件名归一（反斜杠转正斜杠 + 小写），合集成员和 MOD 文件名都走这个 */
function fileKeyOf(file: string): string {
  return file.replace(/\\/g, "/").toLowerCase();
}

/**
 * 清单内容里的「一行」：单个 MOD，或者一整块合集。
 *
 * 合集是整组加进清单的（同 `groupId`），在 `mods` 里是连续一段，界面上显示成一行：
 * 显示、上下移动、拖拽、移除都按块来，免得把一套分包地图拆散（拆散了应用清单
 * 就是一张缺关卡的地图）。历史数据里同一合集被拆成不相邻的两段时按两行如实显示，
 * 调整一次顺序就会重新并成一块。
 */
type ListRow = {
  key: string;
  /** 这一行第一个条目在清单里的下标（0 基） */
  start: number;
  /** 行内条目：单个 MOD 就一条，合集是整段 */
  items: ListItem[];
  groupId: string | null;
  groupName: string | null;
};

function itemMatchesTags(item: ListItem, tags: string[]): boolean {
  const mod = modOfItem(item);
  return mod ? tags.some((tag) => activeTags(mod).includes(tag)) : false;
}

const listRows = computed<ListRow[]>(() => {
  const items = selected.value?.mods ?? [];
  const rows: ListRow[] = [];
  for (let i = 0; i < items.length; i += 1) {
    const item = items[i];
    const gid = item.groupId ?? null;
    if (gid) {
      const last = rows[rows.length - 1];
      if (last && last.groupId === gid) {
        last.items.push(item);
        continue;
      }
    }
    rows.push({
      key: gid ? `g:${gid}:${fileKeyOf(item.file)}` : `m:${fileKeyOf(item.file)}`,
      start: i,
      items: [item],
      groupId: gid,
      // 合集名优先用库里那份（用户可能改过名），库里的合集没了才用快照
      groupName: gid
        ? (groups.value.find((g) => g.id === gid)?.name ?? item.groupName ?? "合集")
        : null,
    });
  }
  return rows;
});

/**
 * 清单内容按标签筛出来的行（没选标签就是全部）。
 *
 * 带 `listTags` 时只用于**看**：调整顺序要先清掉筛选，否则「上移一位」到底跨过了
 * 几行是看不见的，挪完界面会跳一下。
 */
const visibleRows = computed<ListRow[]>(() => {
  const tags = listTags.value;
  if (!tags.length) return listRows.value;
  return listRows.value.filter((row) => row.items.some((item) => itemMatchesTags(item, tags)));
});

/** 筛出来的 MOD 条数（合集按成员数算） */
const visibleCount = computed(() => visibleRows.value.reduce((n, row) => n + row.items.length, 0));

/** 清单里有几个合集块 */
const groupCount = computed(() => listRows.value.filter((row) => row.groupId).length);

/**
 * 展开着的合集（按 **合集 id** 记，不是按行 key）。
 *
 * 行 key 会随位置变（合集块的第一项、单条的文件名），拿它记展开状态的话，
 * 点一次 ↑↓ 状态就丢、合集自己收起来，正在调顺序的人会觉得「手没点它自己关了」。
 * 按合集 id 记就稳定：同一合集被拆成两段（中间夹了别的 MOD）时也会一起展开。
 */
const expandedGroups = ref<Set<string>>(new Set());

function isExpanded(groupId: string | null): boolean {
  return !!groupId && expandedGroups.value.has(groupId);
}

function toggleExpand(groupId: string | null) {
  if (!groupId) return;
  const next = new Set(expandedGroups.value);
  if (next.has(groupId)) next.delete(groupId);
  else next.add(groupId);
  expandedGroups.value = next;
}

/**
 * 真正渲染的行：合集头行 + （展开时）紧跟其后的成员子行。
 *
 * 展开的成员也放进同一个 TransitionGroup 里、作为**平级**子元素（靠缩进做视觉嵌套），
 * 这样整块上移时每一行都能各自播位移过渡；真嵌套成子列表就只有头行会滑。
 */
type RenderRow =
  | { key: string; kind: "head"; row: ListRow; pos: number }
  | { key: string; kind: "member"; row: ListRow; item: ListItem; pos: number };

const displayRows = computed<RenderRow[]>(() => {
  const out: RenderRow[] = [];
  for (const row of visibleRows.value) {
    out.push({ key: row.key, kind: "head", row, pos: row.start + 1 });
    if (!row.groupId || !expandedGroups.value.has(row.groupId)) continue;
    row.items.forEach((item, i) => {
      out.push({
        key: `${row.key}::${fileKeyOf(item.file)}`,
        kind: "member",
        row,
        item,
        pos: row.start + i + 1,
      });
    });
  }
  return out;
});

/** 行左侧的顺序标：`#3`（单条 / 合集成员）、`#2–5`（合集整块占的区间） */
function rankLabel(entry: RenderRow): string {
  if (entry.kind === "head" && entry.row.groupId) {
    return `#${entry.pos}–${entry.pos + entry.row.items.length - 1}`;
  }
  return `#${entry.pos}`;
}

function rankTitle(entry: RenderRow): string {
  if (entry.kind === "head" && entry.row.groupId) {
    return `这一块占第 ${entry.pos}–${entry.pos + entry.row.items.length - 1} 位`;
  }
  return `加载顺序 #${entry.pos}`;
}

/**
 * 单条 MOD 的副标题：`作者 · 体积`。
 *
 * 文件名（多半就是工坊 id）信息量太低，挪到 title 里——真要找文件还能 hover 看。
 * 作者或体积缺失就只显示有的那个；两样都查不到（库外条目）才退回文件名。
 */
function modSubtitle(item: ListItem): string {
  const mod = modOfItem(item);
  const parts: string[] = [];
  const author = (mod?.author ?? "").trim();
  if (author) parts.push(author);
  if (mod?.sizeBytes) parts.push(formatBytes(mod.sizeBytes));
  return parts.join(" · ") || item.file;
}

/** 合集块的总体积（成员在库里查得到才算），查不到就返回空串 */
function listRowBytes(row: ListRow): string {
  const bytes = row.items.reduce((sum, item) => sum + (modOfItem(item)?.sizeBytes ?? 0), 0);
  return bytes ? formatBytes(bytes) : "";
}

const missingItems = computed(() => (selected.value?.mods ?? []).filter(isMissing));
const missingCount = computed(() => missingItems.value.length);

/**
 * 「添加 MOD」里的一行。
 *
 * 合集（分包地图那种）必须整组出现：`map_p1..p4` 拆开单独加进清单，
 * 应用时就是缺关卡的地图。所以候选列表按合集归并成一行，
 * 勾选一次把这组里还没进清单的文件一起带上。
 */
type PickRow =
  | { kind: "mod"; key: string; mod: ModEntry }
  | { kind: "group"; key: string; group: ModGroup; mods: ModEntry[] };

const pickable = computed<PickRow[]>(() => {
  const inList = new Set((selected.value?.mods ?? []).map((m) => fileKeyOf(m.file)));
  const query = pickQuery.value.trim().toLowerCase();
  const tags = pickTags.value;

  /** 搜索范围跟库页面一致：名称 / 文件名 / 作者 / 标签都算。
   *  两种语言的标题都放进去——设置里显示中文，不代表搜英文原名就该搜不到。 */
  const hayOf = (mod: ModEntry) =>
    [
      displayTitle(mod),
      mod.customTitle ?? "",
      mod.cnTitle ?? "",
      mod.workshopTitle ?? "",
      mod.title ?? "",
      mod.fileName,
      mod.author ?? "",
      ...(mod.tags ?? []),
      ...(mod.contentTags ?? []),
    ]
      .join(" ")
      .toLowerCase();

  // 标签判定和库页面共用 activeTags：设置里切到「内容标签」时，
  // 这里也按内容标签筛，不会跟库页面对不上
  const tagOk = (list: ModEntry[]) =>
    !tags.length || list.some((mod) => tags.some((tag) => activeTags(mod).includes(tag)));

  const byFile = new Map(props.mods.map((mod) => [fileKeyOf(mod.fileName), mod]));
  /** 文件 → 所属合集（一个文件最多属于一个合集，后端保证过） */
  const groupOf = new Map<string, ModGroup>();
  for (const group of groups.value) {
    for (const member of group.members) groupOf.set(fileKeyOf(member), group);
  }

  const rows: PickRow[] = [];
  const emitted = new Set<string>();
  for (const mod of props.mods) {
    const key = fileKeyOf(mod.fileName);
    const group = groupOf.get(key);

    if (!group) {
      if (inList.has(key)) continue;
      if (!tagOk([mod])) continue;
      if (query && !hayOf(mod).includes(query)) continue;
      rows.push({ kind: "mod", key, mod });
      continue;
    }

    // 合集：只在第一次遇到成员时出一行，按合集内的加载顺序摆
    if (emitted.has(group.id)) continue;
    emitted.add(group.id);
    const members = group.members
      .map((file) => byFile.get(fileKeyOf(file)))
      .filter((m): m is ModEntry => !!m)
      .filter((m) => !inList.has(fileKeyOf(m.fileName)));
    // 整组都已经在清单里了，没有可加的
    if (!members.length) continue;
    if (!tagOk(members)) continue;
    if (query) {
      const hay = [group.name, ...members.map(hayOf)].join(" ").toLowerCase();
      if (!hay.includes(query)) continue;
    }
    rows.push({ kind: "group", key: `g:${group.id}`, group, mods: members });
  }
  return rows;
});

/** 一行代表几个文件（合集是整组） */
function rowFiles(row: PickRow): ModEntry[] {
  return row.kind === "group" ? row.mods : [row.mod];
}

function rowTags(row: PickRow): string[] {
  const set = new Set<string>();
  for (const mod of rowFiles(row)) for (const tag of activeTags(mod)) set.add(tag);
  return [...set];
}

/** 副标题：单个 MOD 显示文件名，合集显示「N 个文件 · 体积」 */
function rowFileLine(row: PickRow): string {
  if (row.kind === "mod") return row.mod.fileName;
  const bytes = row.mods.reduce((sum, m) => sum + (m.sizeBytes ?? 0), 0);
  return `${row.mods.length} 个文件 · ${formatBytes(bytes)}`;
}

/** 勾选了几行，会往清单里加几个文件（合集算整组） */
const pickedFiles = computed(() => {
  let total = 0;
  for (const key of picked.value) {
    const row = pickable.value.find((r) => r.key === key);
    if (row) total += rowFiles(row).length;
  }
  return total;
});

/** 库内出现过的全部标签（原始英文值），喂给筛选浮层 */
const allTags = computed<string[]>(() => {
  const set = new Set<string>();
  for (const mod of props.mods) for (const tag of activeTags(mod)) set.add(tag);
  return [...set].sort((a, b) => a.localeCompare(b, "zh-CN"));
});

/** 标签 → 库内数量，浮层右侧显示命中数 */
const tagCounts = computed<Record<string, number>>(() => {
  const map: Record<string, number> = {};
  for (const mod of props.mods) {
    for (const tag of activeTags(mod)) map[tag] = (map[tag] ?? 0) + 1;
  }
  return map;
});

/** 一组标签命中「任一即可」的 mod 数（浮层里分类头的合计） */
function tagCountOf(list: string[]): number {
  const set = new Set(list);
  return props.mods.filter((mod) => activeTags(mod).some((tag) => set.has(tag))).length;
}

function labelOf(tag: string): string {
  return translateTag(tag, tagLang.value);
}

/** 搜索框提示：和库页面一样，选了标签就说明是在筛选范围内搜 */
const pickSearchHint = computed(() =>
  pickTags.value.length
    ? `在 ${pickTags.value.length} 个标签筛选内搜索…`
    : "搜索名称 / 作者 / 标签…",
);

function removePickTag(tag: string) {
  pickTags.value = pickTags.value.filter((t) => t !== tag);
}

function clearPickTags() {
  pickTags.value = [];
}

function removeListTag(tag: string) {
  listTags.value = listTags.value.filter((t) => t !== tag);
}

function clearListTags() {
  listTags.value = [];
}

/** 进「添加 MOD」时把上一轮的勾选与筛选清掉，免得看着像是没数据 */
function openPick() {
  picked.value = new Set();
  pickTags.value = [];
  mode.value = "pick";
}

/**
 * 清单里的一行显示什么名字。
 *
 * 库里还有这个 MOD 就按展示名走（自定义名 → 工坊名，按设置挑中文/原文），
 * 这样设置里切「中文 / 原文」清单也一起变；MOD 已经不在了才退回当时存下的标题——
 * 那是加进清单那一刻的快照，没有别的来源可查。
 */
function titleOf(item: ListItem): string {
  const mod = modOfItem(item);
  if (mod) return displayTitle(mod);
  return (item.title ?? "").trim() || item.file;
}

/* ---------------- 加载 / 基础操作 ---------------- */

async function load(select?: string) {
  loading.value = true;
  try {
    lists.value = await api.listsLoad(props.libraryId);
    const target =
      select ?? selectedId.value ?? lists.value[0]?.id ?? null;
    selectedId.value = lists.value.some((l) => l.id === target) ? target : (lists.value[0]?.id ?? null);
  } catch (err) {
    toast.error(`读取清单失败：${toMessage(err)}`);
  }
  loading.value = false;
}

/** 搜索框里的 Esc：有词就清词，没词就交还给弹窗（等于关窗） */
function onSearchEsc(event: KeyboardEvent) {
  if (!listQuery.value) return;
  event.preventDefault();
  event.stopPropagation();
  listQuery.value = "";
}

/**
 * 新建清单：名字在独立的输入弹窗里填。
 *
 * 左侧那格输入框改成搜索后，名字就不该再顺手从那里拿——用户输入一半是在筛
 * 列表，回车却建出一份「abc」的清单，很容易误触。
 */
async function createList() {
  if (busy.value) return;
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
  busy.value = true;
  try {
    const created = await api.listCreate(props.libraryId, name);
    // 筛着呢就先清掉：新建完要能看见它，否则刚建好却“不在列表里”
    listQuery.value = "";
    await load(created.id);
    mode.value = "pick";
    toast.success(`已创建清单《${created.name}》，从下面挑 MOD 加进去`);
  } catch (err) {
    toast.error(toMessage(err));
  }
  busy.value = false;
}

/* ---------------- 完整性校验 ---------------- */

const verifying = ref(false);

/**
 * 校验清单完整性：把不在库里的条目直接加进下载队列。
 *
 * 逐条入队而不是批量：一条失败（下架 / 已删除）不该让整份清单都下不了，
 * 失败的条目单独报出来。
 *
 * `jump` 和「应用清单」里的「先下载」走同一条路：收起清单弹窗、切到下载页，
 * 入队继续在后台跑。`applyCurrent` 自己已经切过了，传 false 避免重复触发。
 */
async function verifyAndFetch(opts: { jump?: boolean } = {}) {
  if (!selected.value || verifying.value) return;
  const target = selected.value;
  const missing = missingItems.value;
  if (!missing.length) {
    toast.success(`《${target.name}》里的 MOD 都在库里`);
    return;
  }

  const withId = missing.filter((m) => !!m.workshopId);
  const noId = missing.length - withId.length;
  if (!withId.length) {
    toast.error("缺失的条目没有工坊 id，没法自动下载，请手动补");
    return;
  }

  // 一批缺失条目会连着入队，只弹一次
  if (!(await confirmMeteredDownload(null))) return;
  if (opts.jump !== false) {
    // 先收起弹窗再入队：用户点「校验并下载」就是想看着下载进度，
    // 留在清单弹窗里等只会看到按钮转圈。
    emit("close");
    emit("goto", "downloads");
  }
  verifying.value = true;
  let enqueued = 0;
  let duplicated = 0;
  const errors: string[] = [];
  try {
    for (const item of withId) {
      try {
        const result = await api.downloadAdd({
          workshopId: item.workshopId!,
          libraryId: props.libraryId ?? undefined,
          title: item.title ?? undefined,
        });
        if (result.created) enqueued += 1;
        else duplicated += 1;
      } catch (err) {
        errors.push(`${item.title ?? item.file}: ${toMessage(err)}`);
      }
    }
    if (enqueued) toast.success(`已把 ${enqueued} 个缺失的 MOD 加入下载队列`);
    if (duplicated) toast.info(`${duplicated} 个已经在下载队列里了`);
    if (errors.length) toast.error(`${errors.length} 个入队失败：${errors[0]}`);
    if (noId) toast.info(`另有 ${noId} 个条目没有工坊 id，需要手动补`);
  } finally {
    verifying.value = false;
  }
}

/* ---------------- 从 Steam 合集导入 ---------------- */

const collectionInput = ref("");
const importingCollection = ref(false);

/** 从「分享链接」或纯 id 里抠出合集 id */
function parseCollectionId(raw: string): string | null {
  const text = raw.trim();
  const fromUrl = text.match(/[?&]id=(\d+)/);
  if (fromUrl) return fromUrl[1];
  return /^\d+$/.test(text) ? text : null;
}

async function importFromCollection() {
  const id = parseCollectionId(collectionInput.value);
  if (!id) {
    toast.error("看不懂这个地址。可以直接粘贴合集 id（一串数字）或它的创意工坊链接");
    return;
  }
  importingCollection.value = true;
  try {
    const found = await api.workshopResolve(id);
    if (found.kind !== "collection") {
      toast.error("这个链接是单个物品，不是合集。单个物品可以直接下载，不用走清单");
      return;
    }
    const items: ListItem[] = found.items.map((item) => ({
      // 游戏库里工坊 MOD 就叫 workshop/<id>.vpk；自建库是 <id>/<id>.vpk。
      // 这里只是给个占位，判「未下载」靠 workshopId，不靠这个文件名。
      file: `workshop/${item.id}.vpk`,
      title: (item.cnTitle ?? item.title ?? "").trim() || null,
      workshopId: item.id,
    }));
    if (!items.length) {
      toast.error("这个合集里没有物品");
      return;
    }
    const name = ((found.cnTitle ?? found.title ?? "").trim() || `合集 ${id}`).slice(0, 40);
    const created = await api.listImport(props.libraryId, name, items);
    await load(created.id);
    collectionInput.value = "";
    mode.value = "edit";
    toast.success(
      `已导入合集《${name}》，${items.length} 个条目（只记引用，没有下载 MOD 本体）`,
    );
  } catch (err) {
    toast.error(toMessage(err));
  } finally {
    importingCollection.value = false;
  }
}

function startRename() {
  if (!selected.value) return;
  renameDraft.value = selected.value.name;
  renaming.value = true;
}

async function commitRename() {
  if (!renaming.value || !selected.value) return;
  renaming.value = false;
  const name = renameDraft.value.trim();
  if (!name || name === selected.value.name) return;
  try {
    lists.value = await api.listRename(props.libraryId, selected.value.id, name);
    toast.success("已重命名");
  } catch (err) {
    toast.error(toMessage(err));
  }
}

async function deleteList() {
  if (!selected.value || deleting.value) return;
  const target = selected.value;
  const name = target.name;
  // 不能用 window.confirm：Tauri/WebView2 下它不弹窗、直接返回 true，一点就删
  const ok = await ask({
    title: `删除清单《${name}》？`,
    message: `清单里的 ${target.mods.length} 个条目会一起移除。`,
    detail: "只会删掉这份清单，库里的 MOD 文件不会动。",
    confirmText: "删除清单",
    danger: true,
  });
  if (!ok) return;

  deleting.value = true;
  busy.value = true;
  try {
    lists.value = await api.listDelete(props.libraryId, target.id);
    selectedId.value = lists.value[0]?.id ?? null;
    mode.value = "edit";
    toast.success(`已删除清单《${name}》，库内文件未受影响`);
  } catch (err) {
    toast.error(toMessage(err));
  } finally {
    deleting.value = false;
    busy.value = false;
  }
}

/* ---------------- 挑 MOD ---------------- */

/** `key` 是行 key：单个 MOD 是文件 key，合集是 `g:<合集 id>` */
function togglePick(key: string) {
  const next = new Set(picked.value);
  if (next.has(key)) next.delete(key);
  else next.add(key);
  picked.value = next;
}

function toggleAll() {
  if (picked.value.size >= pickable.value.length) picked.value = new Set();
  else picked.value = new Set(pickable.value.map((row) => row.key));
}

async function confirmPick() {
  if (!selected.value || picked.value.size === 0) return;
  const items: ListItem[] = [];
  // 合集整组进去：每一条都带同一个 groupId，清单里才是连续一块（界面上显示成一行），
  // 应用 / 推送到游戏时仍然按文件名走，不用认识合集
  for (const key of picked.value) {
    const row = pickable.value.find((r) => r.key === key);
    if (!row) continue;
    for (const mod of rowFiles(row)) {
      items.push({
        file: mod.fileName,
        title: displayTitle(mod),
        workshopId: mod.workshopId ?? null,
        groupId: row.kind === "group" ? row.group.id : null,
        groupName: row.kind === "group" ? row.group.name : null,
      });
    }
  }
  busy.value = true;
  try {
    lists.value = await api.listAddMods(props.libraryId, selected.value.id, items);
    picked.value = new Set();
    pickQuery.value = "";
    mode.value = "edit";
    toast.success(`已添加 ${items.length} 个 MOD 到清单`);
  } catch (err) {
    toast.error(toMessage(err));
  }
  busy.value = false;
}

async function removeItem(item: ListItem) {
  if (!selected.value) return;
  try {
    lists.value = await api.listRemoveMod(props.libraryId, selected.value.id, item.file);
    toast.info(`已从清单移除「${titleOf(item)}」（库内文件保留）`);
  } catch (err) {
    toast.error(toMessage(err));
  }
}

/** 应用中状态：按钮转圈用 */
const applying = ref(false);

/**
 * 推送方式预检的「一次就好」句柄。
 *
 * 打开清单时先探一次（见 onMounted），点「应用」时直接拿这份结果——预检要碰
 * 文件系统，慢的时候要好几秒，不该让人盯着「应用中…」干等。还没落地就点应用
 * 时，这里共用同一个 promise，不会又发一次。
 */
let probePrefetch: ReturnType<typeof api.installProbe> | null = null;

function prefetchProbe(): void {
  if (probePrefetch) return;
  probePrefetch = api.installProbe(props.libraryId);
  // 预检失败先不声张：真点应用时会重试一次并把错误报出来
  probePrefetch.catch(() => {});
}

const { detect: detectConflicts, running: conflictsRunning } = useConflicts();

/**
 * 按清单内顺序检测冲突。
 *
 * 清单里的顺序**就是**推送时的加载顺序（`list_apply_push` 原样写进 addonlist.txt），
 * 所以这次检测的结论和「真的应用这份清单之后」一致。
 */
async function checkListConflicts() {
  const list = selected.value;
  if (!list || !list.mods.length) return;
  const ok = await confirmBulk(
    list.mods.length,
    "冲突检测",
    `「${list.name}」里的 MOD 按清单顺序比对包内路径，清单越长要读的包越多。`,
  );
  if (!ok) return;
  await detectConflicts({
    libraryId: props.libraryId ?? activeId.value,
    listName: list.name,
    files: list.mods.map((item) => item.file),
  });
}

/**
 * 把这份清单整份应用下去：清单里的 MOD 按顺序启用，库里其它 MOD 全关。
 *
 * 一份清单 = 一套独立的加载列表，所以必须把清单外的关掉，否则「切换清单」只是叠加。
 */
async function applyCurrent() {
  const list = selected.value;
  if (!list || !list.mods.length || applying.value) return;
  applying.value = true;
  try {
    // 先查缺：以前直接开「应用中」进度框，最后才报「都没下载」。
    // 现在提前拦一下，让用户先把缺的加进下载队列，或者明确选择跳过它们。
    const missing = missingItems.value;
    if (missing.length) {
      const downloadable = missing.filter((item) => !!item.workshopId);
      const sample = missing
        .slice(0, 5)
        .map((item) => `· ${titleOf(item)}`)
        .join("\n");
      const choice = await askChoice({
        title: `《${list.name}》有 ${missing.length} 个未下载`,
        message: "这些 MOD 不在当前库里，应用时会被跳过。",
        detail:
          (downloadable.length
            ? `其中 ${downloadable.length} 个能自动加入下载队列，下载完成后再应用。\n`
            : "这些条目没有工坊 id，需要手动补到库里。\n") +
          (sample
            ? `未下载：\n${sample}${missing.length > 5 ? `\n…等 ${missing.length} 个` : ""}`
            : ""),
        actions: downloadable.length
          ? [
              { label: "先下载（推荐）", value: "download", primary: true },
              { label: "仍然应用", value: "apply" },
              { label: "取消", value: "cancel" },
            ]
          : [
              { label: "仍然应用", value: "apply", primary: true },
              { label: "取消", value: "cancel" },
            ],
      });
      if (choice === "download") {
        // 先收起清单弹窗并切到下载页，入队继续在后台跑；
        // 任务列表自己监听下载事件，完成后会直接出现在眼前。
        emit("close");
        emit("goto", "downloads");
        await verifyAndFetch({ jump: false });
        return;
      }
      if (choice !== "apply") return;
    }

    // 自建库 + 配了游戏目录时，应用清单顺带把文件推进 addons（链接 / 复制按设置走）
    const install = !isGameLibrary.value && hasGame.value;
    const libraryId = props.libraryId ?? activeId.value;

    // 推送前先预检：设置里选的链接方式（硬链接跨卷）用不了时，别等几百个文件
    // 逐个回退完才甩一屏警告——先让用户挑这次用软连接还是复制，或者干脆取消。
    // 和列表开关共用同一套弹窗，行为保持一致。
    let overrideMode: InstallMode | undefined;
    if (install) {
      const probe = (await probePrefetch?.catch(() => null)) ?? null;
      const choice = await chooseInstallMode(libraryId, probe);
      if (choice.canceled) return;
      overrideMode = choice.mode;
    }

    const result = await runApply({
      libraryId,
      listId: list.id,
      listName: list.name,
      install,
      expectPush: install,
      mode: installMode.value,
      overrideMode,
    });
    if (result) await refresh();
  } catch (err) {
    toast.error(toMessage(err));
  } finally {
    applying.value = false;
  }
}

/* ---------------- 清单内排序（加载顺序） ---------------- */
const dragKey = ref<string | null>(null);
const dragOverKey = ref<string | null>(null);
/**
 * 刚被挪动的那一行。
 *
 * 位移动画（TransitionGroup 的 `rows-move`）负责「滑过去」，这里再让落位的那行
 * 闪一下底色——一行从 #3 跳到 #1 时，光看它是滑过去的，没个落点反馈容易以为没生效。
 */
const movedKey = ref<string | null>(null);
let movedTimer: ReturnType<typeof setTimeout> | undefined;

async function flashRow(key: string) {
  // 先让 class 真的摘掉、下一帧再加回来：同一个元素连点两次也要能重播动画
  movedKey.value = null;
  await nextTick();
  movedKey.value = key;
  clearTimeout(movedTimer);
  movedTimer = setTimeout(() => {
    if (movedKey.value === key) movedKey.value = null;
  }, 560);
}

/** 调顺序只在没筛选时开放：筛着拖，跨过几行是看不见的 */
const canReorder = computed(() => listTags.value.length === 0);

/**
 * 把一行的新顺序落盘。
 *
 * 先改本地再请求：拖拽 / 连点上下箭头时界面要立刻跟手，等一次 IO 会有顿感。
 * 连点时只认最后一次的返回值（`rowSeq`），否则先发的响应回来会把界面拽回去。
 * 返回是否落盘成功——失败时不播「落位」高亮，免得闪了但实际没动。
 */
let rowSeq = 0;

function applyRowsLocally(listId: string, mods: ListItem[]) {
  lists.value = lists.value.map((l) => (l.id === listId ? { ...l, mods } : l));
}

async function persistRows(rows: ListRow[], doneText?: string): Promise<boolean> {
  const list = selected.value;
  if (!list) return false;
  const before = list.mods;
  const flat = rows.flatMap((row) => row.items);
  applyRowsLocally(list.id, flat);
  const seq = ++rowSeq;
  try {
    const next = await api.listReorder(
      props.libraryId,
      list.id,
      flat.map((item) => item.file),
    );
    if (seq === rowSeq) lists.value = next;
    if (doneText) toast.success(doneText);
    return true;
  } catch (err) {
    if (seq === rowSeq) {
      applyRowsLocally(list.id, before);
      toast.error(toMessage(err));
    }
    return false;
  }
}

/** 上移 / 下移一行（合集整块移动），`delta` 是 -1 / +1 */
async function moveRow(key: string, delta: number) {
  const rows = listRows.value.slice();
  const from = rows.findIndex((row) => row.key === key);
  const to = from + delta;
  if (from < 0 || to < 0 || to >= rows.length) return;
  const [moved] = rows.splice(from, 1);
  rows.splice(to, 0, moved);
  if (await persistRows(rows)) await flashRow(key);
}

/* ---------------- 拖拽换位（手写指针拖拽） ----------------
 *
 * 为什么不用 HTML5 drag：窗口开着 Tauri 的原生文件拖放（`dragDropEnabled: true`，
 * 往窗口里拖 .vpk 要靠它拿真实路径），而在 Windows 上它会撤销 WebView2 自己的
 * drop target、换成只认 CF_HDROP 的一个。页面里的 `dragstart` 照常触发，但
 * `dragover` / `drop` 永远不会来，鼠标一路显示 🚫——表现就是「拖不动」。
 * 指针事件不走那套 OLE 通道，所以这里自己算「拖到哪一行、前半还是后半」。
 */
/**
 * 落在目标行的前半还是后半。
 *
 * 「拖到 B 上」得分成两种意思：插到 B 前面还是 B 后面。只看拖到哪一行的话，
 * 往下拖永远差一位（想放到 C 后面，松开时却插到了 C 前面）。松手时按这个决定插哪。
 */
const dropSide = ref<"before" | "after">("before");

/** 已经越过阈值、真的在拖（按下时还不算，否则点一下就会把行拿起来） */
const draggingRow = ref(false);
const DRAG_THRESHOLD = 5;

/** 按下但还没移动：记下起点，用来区分「点击」和「拖动」 */
let press: { key: string; x: number; y: number; pointerId: number } | null = null;
/** 按下时的那一行（li）：指针捕获要设在它身上 */
let pressEl: HTMLElement | null = null;

function onRowPointerDown(key: string, e: PointerEvent) {
  if (!canReorder.value || e.button !== 0) return;
  const target = e.target as HTMLElement | null;
  // 行里的按钮 / 输入框照旧走自己的点击，别被拖拽接管
  if (target?.closest("button, input, a, textarea, select, label")) return;
  press = { key, x: e.clientX, y: e.clientY, pointerId: e.pointerId };
  pressEl = e.currentTarget as HTMLElement;
}

function releasePress() {
  if (press && pressEl?.hasPointerCapture?.(press.pointerId)) {
    pressEl.releasePointerCapture(press.pointerId);
  }
  press = null;
  pressEl = null;
  draggingRow.value = false;
  dragKey.value = null;
  dragOverKey.value = null;
  document.body.classList.remove("row-dragging");
}

function onRowPointerMove(e: PointerEvent) {
  if (!press) return;
  if (!draggingRow.value) {
    if (Math.hypot(e.clientX - press.x, e.clientY - press.y) < DRAG_THRESHOLD) return;
    draggingRow.value = true;
    dragKey.value = press.key;
    // 占住指针：拖出行外也照样收 move，不必在每个子元素上挂监听
    pressEl?.setPointerCapture?.(press.pointerId);
    document.body.classList.add("row-dragging");
    window.getSelection()?.removeAllRanges();
  }
  // 捕获之后事件都回到源行，目标行只能靠坐标反查（不能信 e.target）
  const under = document.elementFromPoint(e.clientX, e.clientY);
  const rowEl = under?.closest<HTMLElement>("li.item[data-row-key]");
  const key = rowEl?.dataset.rowKey ?? null;
  if (!key || key === dragKey.value) {
    dragOverKey.value = null;
    return;
  }
  dragOverKey.value = key;
  // clientY 和 getBoundingClientRect 都是视觉坐标（界面字号走 html{zoom}），
  // 这里只做中线比较，两边同单位，不用再过 uiZoom 换算
  const rect = rowEl!.getBoundingClientRect();
  dropSide.value = e.clientY > rect.top + rect.height / 2 ? "after" : "before";
}

async function onRowPointerUp(e: PointerEvent) {
  const targetKey = dragOverKey.value;
  const side = dropSide.value;
  const fromKey = press?.key ?? null;
  const started = draggingRow.value;
  releasePress();
  if (!started || !fromKey || !targetKey) return;
  // 低层捕获后 click 仍会派发到源行；清单行本身没有点击行为，不用额外吞掉
  e.preventDefault();
  await dropRow(fromKey, targetKey, side);
}

/** 拖到一半按 Esc：当成没拖过 */
function onDragKeydown(e: KeyboardEvent) {
  if (e.key === "Escape" && draggingRow.value) releasePress();
}

async function dropRow(fromKey: string, key: string, side: "before" | "after") {
  if (!fromKey || fromKey === key) return;
  const rows = listRows.value.slice();
  const from = rows.findIndex((row) => row.key === fromKey);
  if (from < 0) return;
  const [moved] = rows.splice(from, 1);
  // 抽走之后重新找目标下标，否则往下拖时会差一位
  const at = rows.findIndex((row) => row.key === key);
  if (at < 0) return;
  rows.splice(side === "after" ? at + 1 : at, 0, moved);
  const unchanged = rows.every((row, i) => row.key === listRows.value[i].key);
  if (unchanged) return;
  if (await persistRows(rows, "已调整清单顺序（应用 / 分享时按这个顺序）")) {
    await flashRow(fromKey);
  }
}

onMounted(() => window.addEventListener("keydown", onDragKeydown));
onUnmounted(() => {
  window.removeEventListener("keydown", onDragKeydown);
  document.body.classList.remove("row-dragging");
});

/** 整块移除合集；单条走 removeItem */
async function removeRow(row: ListRow) {
  const list = selected.value;
  if (!list) return;
  if (row.items.length === 1) {
    await removeItem(row.items[0]);
    return;
  }
  try {
    lists.value = await api.listRemoveMods(
      props.libraryId,
      list.id,
      row.items.map((item) => item.file),
    );
    toast.info(
      `已从清单移除合集「${row.groupName}」（${row.items.length} 个文件，库内文件保留）`,
    );
  } catch (err) {
    toast.error(toMessage(err));
  }
}

/** 把库里已经不存在的条目清掉（清单只存文件名，文件被删了就成了空引用） */
async function pruneMissing() {
  const list = selected.value;
  if (!list) return;
  // 这是删条目，不再是一条命令直接执行：先把要清掉的是哪些摆出来，
  // 免得点错一下就得重新从工坊一条条加回来。
  const going = missingItems.value;
  const names = going.slice(0, 5).map((item) => `· ${titleOf(item)}`).join("\n");
  const ok = await ask({
    title: `清理掉 ${going.length} 个未下载条目？`,
    message: names || "清单里没有未下载的条目。",
    detail:
      (going.length > 5 ? `…等 ${going.length} 个。\n` : "") +
      "只从清单里移除这些引用，库里的文件不受影响；想找回来可以从工坊重新加入。",
    confirmText: "清理掉",
    danger: true,
  });
  if (!ok) return;
  try {
    lists.value = await api.listPrune(props.libraryId, list.id);
    toast.success("已清理不存在的条目");
  } catch (err) {
    toast.error(toMessage(err));
  }
}

/* ---------------- 分享 / 导入 ---------------- */

const shareCode = ref("");
const shareError = ref("");
/** 本次分享被排除掉的本地 MOD 名字（没有工坊 id，进不了分享码） */
const shareLocalNames = ref<string[]>([]);

/** 分享面板里的一行：合集头或成员（成员缩进一级） */
interface SharePreviewRow {
  key: string;
  kind: "group" | "mod";
  title: string;
  /** 左侧的序号，和编辑视图里的 #n 对得上 */
  label: string;
  depth: number;
  /** 合集成员数（只有合集行有） */
  count?: number;
}

/**
 * 分享内容预览：合集按「一行头 + 缩进成员」排，和编辑视图的层级一致。
 *
 * 只列真正会进分享码的条目（本地导入的没有工坊 id，跳过）；合集整组都被跳过时
 * 连头也不显示——不然会看到一个空合集。
 */
const sharePreview = computed<SharePreviewRow[]>(() => {
  const mods = selected.value?.mods ?? [];
  const out: SharePreviewRow[] = [];
  let i = 0;
  while (i < mods.length) {
    const item = mods[i];
    const gid = item.groupId?.trim() ?? "";
    if (gid) {
      let end = i;
      while (end + 1 < mods.length && (mods[end + 1].groupId?.trim() ?? "") === gid) end += 1;
      const members = mods
        .slice(i, end + 1)
        .map((mod, offset) => ({ mod, pos: i + offset }))
        .filter((m) => !!m.mod.workshopId);
      if (members.length) {
        out.push({
          key: `g:${gid}:${i}`,
          kind: "group",
          title: item.groupName?.trim() || "合集",
          label: `#${i + 1}–${end + 1}`,
          depth: 0,
          count: members.length,
        });
        for (const m of members) {
          out.push({
            key: m.mod.file,
            kind: "mod",
            title: m.mod.title || m.mod.file,
            label: `#${m.pos + 1}`,
            depth: 1,
          });
        }
      }
      i = end + 1;
      continue;
    }
    if (item.workshopId) {
      out.push({
        key: item.file,
        kind: "mod",
        title: item.title || item.file,
        label: `#${i + 1}`,
        depth: 0,
      });
    }
    i += 1;
  }
  return out;
});

const shareGroupCount = computed(() => sharePreview.value.filter((row) => row.kind === "group").length);

/** 本地导入的 MOD：没有工坊 id，分享码里放不进去 */
function localOnlyMods(list: ModList): ListItem[] {
  return list.mods.filter((item) => !item.workshopId);
}

async function openShare() {
  const list = selected.value;
  if (!list) return;

  // 分享码里只放工坊 id + 名称，本地导入的 MOD（没有 id）会被排除在外。
  // 这件事必须当面说清楚：用户以为「整份清单都发出去了」，对方却少了一截。
  const locals = localOnlyMods(list);
  const shareable = list.mods.length - locals.length;
  if (locals.length && shareable === 0) {
    toast.error(
      `《${list.name}》里的 ${locals.length} 个 MOD 全是本地导入的（没有工坊 id），没有可分享的内容`,
    );
    return;
  }
  if (locals.length) {
    const names = locals.slice(0, 3).map((item) => item.title || item.file);
    const tail = locals.length > names.length ? ` 等 ${locals.length} 个` : "";
    const ok = await ask({
      title: "有本地导入的 MOD 不会被分享",
      message: `《${list.name}》里的 ${locals.length} 个 MOD 是本地导入的（没有工坊 id）：${names.join("、")}${tail}。`,
      detail:
        `分享码只记工坊 id、名称和合集归组，这 ${locals.length} 个不会出现在分享内容里；` +
        `其余 ${shareable} 个照常分享。`,
      confirmText: "继续分享",
    });
    if (!ok) return;
  }
  shareLocalNames.value = locals.map((item) => item.title || item.file);

  shareError.value = "";
  shareCode.value = "";
  mode.value = "share";
  try {
    // SR1：紧凑结构 + deflate，合集用下标，比明文 JSON 短到 1/3 左右
    shareCode.value = await encodeShare(list);
  } catch (err) {
    shareCode.value = "";
    shareError.value = toMessage(err);
  }
}

/**
 * 二维码容错等级：先用 M，码太长塞不下再退到 L。
 *
 * L 能多装约 30% 的数据（v40 约 2.9KB），代价是脏一点就扫不出来；所以只在
 * 大清单上用——小清单没必要牺牲容错。
 */
const qrSvg = computed(() => {
  const code = shareCode.value;
  if (!code) return "";
  for (const level of ["M", "L"] as const) {
    try {
      const qr = qrcode(0, level);
      qr.addData(code);
      qr.make();
      return qr.createSvgTag({ cellSize: 4, margin: 2, scalable: true });
    } catch {
      // 这一级装不下，试下一级
    }
  }
  return "";
});

async function copyShareCode() {
  if (!shareCode.value) return;
  if (await copyText(shareCode.value)) toast.success("分享码已复制，发给朋友即可");
  else toast.error("复制失败，可以手动选中下面的分享码复制");
}

/** 保存中：按钮防连点，也用来显示「保存中…」 */
const savingQr = ref(false);

/**
 * 把二维码画成 1024px 的 PNG。
 *
 * 屏幕上的二维码是 SVG（`createSvgTag`），直接按矢量重画一遍比截 DOM 清晰：
 * 截图受界面缩放影响，存出来的图大小不固定，二维码边缘还会被抗锯齿糊掉。
 * 画布必须铺白底——透明底的二维码不少手机扫描器认不出来。
 */
async function renderQrPng(size = 1024): Promise<Uint8Array> {
  const svg = qrSvg.value;
  if (!svg) throw new Error("还没有可保存的二维码");
  const url = URL.createObjectURL(new Blob([svg], { type: "image/svg+xml;charset=utf-8" }));
  try {
    const img = new Image();
    await new Promise<void>((resolve, reject) => {
      img.onload = () => resolve();
      img.onerror = () => reject(new Error("二维码渲染失败"));
      img.src = url;
    });
    const canvas = document.createElement("canvas");
    canvas.width = size;
    canvas.height = size;
    const ctx = canvas.getContext("2d");
    if (!ctx) throw new Error("当前环境不支持 Canvas，没法导出图片");
    ctx.fillStyle = "#fff";
    ctx.fillRect(0, 0, size, size);
    // 四周留一圈静区：贴边的二维码扫起来容易失败
    const pad = Math.round(size * 0.06);
    ctx.drawImage(img, pad, pad, size - pad * 2, size - pad * 2);
    const blob = await new Promise<Blob | null>((resolve) => canvas.toBlob(resolve, "image/png"));
    if (!blob) throw new Error("导出 PNG 失败");
    return new Uint8Array(await blob.arrayBuffer());
  } finally {
    URL.revokeObjectURL(url);
  }
}

async function saveQrCode() {
  if (!qrSvg.value || savingQr.value) return;
  savingQr.value = true;
  try {
    const png = await renderQrPng();
    const { save } = await import("@tauri-apps/plugin-dialog");
    const safeName = (selected.value?.name || "MOD清单").replace(/[\\/:*?"<>|]/g, "_");
    const path = await save({
      title: "保存二维码",
      defaultPath: `${safeName}-分享码.png`,
      filters: [{ name: "PNG 图片", extensions: ["png"] }],
    });
    if (!path) return; // 用户取消了保存框
    await api.saveImageBytes(path, Array.from(png));
    toast.success("二维码已保存，可直接发给朋友");
  } catch (err) {
    toast.error(toMessage(err));
  } finally {
    savingQr.value = false;
  }
}

async function doImport() {
  importError.value = "";
  let payload: { name: string; mods: ListItem[] };
  try {
    payload = await decodeShare(importCode.value);
  } catch (err) {
    importError.value = toMessage(err);
    return;
  }
  busy.value = true;
  try {
    const created = await api.listImport(props.libraryId, payload.name, payload.mods);
    importCode.value = "";
    await load(created.id);
    mode.value = "edit";
    toast.success(`已导入清单《${created.name}》（${created.mods.length} 个 MOD）`);
  } catch (err) {
    importError.value = toMessage(err);
  }
  busy.value = false;
}

/**
 * 分享码导出成 txt。
 *
 * 分享码动辄几千字符，聊天窗口里容易被折叠、复制时还可能丢字符；存成文件发过去，
 * 对方用「导入分享码」把内容粘回来就行。只放分享码一行，不加标题，粘的时候不用删。
 */
async function exportShareCodeTxt() {
  if (!shareCode.value) return;
  const { save } = await import("@tauri-apps/plugin-dialog");
  const safeName = (selected.value?.name || "MOD清单").replace(/[\\/:*?"<>|]/g, "_");
  const path = await save({
    title: "导出分享码",
    defaultPath: `${safeName}-分享码.txt`,
    filters: [{ name: "文本文件", extensions: ["txt"] }],
  });
  if (!path) return; // 用户取消了保存框
  try {
    await api.saveText(path, `${shareCode.value}\n`);
    toast.success("分享码已导出，对方粘进「导入分享码」即可");
  } catch (err) {
    toast.error(toMessage(err));
  }
}

/**
 * 从二维码图片导入：朋友发来的分享二维码就是分享码的另一种形态。
 *
 * 图片走 `read_file_bytes`（后端白名单校验过的路径），在页面里用 canvas 取像素交给
 * jsQR 解。二维码只有黑白两格，先按最长边缩到 1024 以内——几 MB 的手机截图直接丢进
 * jsQR 会明显卡一下，缩小后定位精度也够。
 */
async function importFromQrImage() {
  importError.value = "";
  const { open } = await import("@tauri-apps/plugin-dialog");
  const picked = await open({
    title: "选择分享码二维码",
    multiple: false,
    filters: [{ name: "图片", extensions: ["png", "jpg", "jpeg", "webp", "bmp", "gif"] }],
  });
  if (!picked || Array.isArray(picked)) return;

  busy.value = true;
  try {
    const bytes = await api.readFileBytes(picked);
    const bitmap = await createImageBitmap(new Blob([bytes]));
    const scale = Math.min(1, 1024 / Math.max(bitmap.width, bitmap.height));
    const w = Math.max(1, Math.round(bitmap.width * scale));
    const h = Math.max(1, Math.round(bitmap.height * scale));
    const canvas = document.createElement("canvas");
    canvas.width = w;
    canvas.height = h;
    const ctx = canvas.getContext("2d");
    if (!ctx) throw new Error("图片解码失败，换一张试试");
    ctx.drawImage(bitmap, 0, 0, w, h);
    bitmap.close?.();
    const shot = ctx.getImageData(0, 0, w, h);
    const found = jsQR(shot.data, w, h, { inversionAttempts: "attemptBoth" });
    if (!found?.data) throw new Error("这张图里没认出二维码，换一张清晰、没裁切的试试");
    importCode.value = found.data.trim();
  } catch (err) {
    importError.value = toMessage(err);
    busy.value = false;
    return;
  }
  busy.value = false;
  await doImport();
}

/* ---------------- 杂项 ---------------- */

function onKey(event: KeyboardEvent) {
  if (event.key !== "Escape") return;
  if (mode.value !== "edit") {
    mode.value = "edit";
    return;
  }
  emit("close");
}

onMounted(() => {
  void load();
  // 打开清单就先把「推送方式」探掉：这一步只做只读判断（比卷号、读注册表），
  // 不建链接也不写文件。碰上磁盘刚唤醒时仍可能要等一会儿，所以放在这里探：
  // 点「应用」时弹窗就能立刻出来，不用先干等一屏「应用中…」。
  if (!isGameLibrary.value && hasGame.value) prefetchProbe();
  window.addEventListener("keydown", onKey);
});

onUnmounted(() => {
  window.removeEventListener("keydown", onKey);
  clearTimeout(movedTimer);
});
</script>

<template>
  <Teleport to="body">
    <div class="overlay" @click.self="emit('close')">
      <div class="dialog" role="dialog" aria-modal="true" aria-label="MOD 清单">
        <header class="head">
          <div class="head-title">
            <Icon name="lists" :size="16" />
            <strong>MOD 清单</strong>
            <span class="sub">{{ libraryName }}</span>
          </div>
          <button class="icon-btn" title="关闭" @click="emit('close')">
            <Icon name="x" :size="16" />
          </button>
        </header>

        <div class="body">
          <!-- 左：清单列表 -->
          <aside class="rail">
            <div class="rail-bar">
              <div class="rail-search">
                <Icon name="search" :size="13" class="rail-search-icon" />
                <input
                  v-model="listQuery"
                  class="input"
                  placeholder="搜索清单"
                  spellcheck="false"
                  @keydown.esc="onSearchEsc"
                />
                <button
                  v-if="listQuery"
                  class="rail-clear"
                  title="清空搜索"
                  @click="listQuery = ''"
                >
                  <Icon name="x" :size="12" />
                </button>
              </div>
              <button
                class="btn btn-sm"
                :disabled="busy"
                title="新建清单（在弹窗里填名字）"
                @click="createList"
              >
                <Icon name="plus" :size="13" /> 新建
              </button>
            </div>

            <div v-if="loading" class="rail-empty">读取中…</div>
            <div v-else-if="!lists.length" class="rail-empty">
              还没有清单。<br />点「新建」起个名字，把常一起用的 MOD 归到一块。
            </div>
            <div v-else-if="!filteredLists.length" class="rail-empty">
              没有匹配「{{ listQuery.trim() }}」的清单。<br />换个词，或者点「新建」。
            </div>
            <ul v-else class="rail-list">
              <li
                v-for="item in filteredLists"
                :key="item.id"
                class="rail-item"
                :class="{ on: item.id === selectedId }"
                @click="((selectedId = item.id), (mode = 'edit'), (renaming = false))"
              >
                <span class="rail-name">{{ item.name }}</span>
                <span class="rail-count">{{ item.mods.length }}</span>
              </li>
            </ul>

            <button
              class="btn btn-ghost btn-sm rail-import"
              title="粘贴分享码导入清单"
              @click="mode = 'import'"
            >
              <Icon name="download" :size="13" /> 导入
            </button>
          </aside>

          <!-- 右：内容 -->
          <section class="pane">
            <!-- 编辑清单 -->
            <template v-if="mode === 'edit'">
              <template v-if="selected">
                <div class="pane-head">
                  <div class="pane-lead">
                    <input
                      v-if="renaming"
                      v-model="renameDraft"
                      class="input name-input"
                      maxlength="40"
                      @keydown.enter.prevent="commitRename"
                      @blur="commitRename"
                    />
                    <h3 v-else class="pane-title" @dblclick="startRename">
                      {{ selected.name }}
                      <button class="icon-btn tiny" title="重命名" @click="startRename">
                        <Icon name="pencil" :size="13" />
                      </button>
                    </h3>

                    <!-- 标签筛选：与库页面同一个浮层、同一套判定（命中任一即可）。
                         跟标题同一行，省掉单独那一条空白行 -->
                    <div v-if="selected.mods.length" class="pick-bar list-bar">
                      <TagFilterPopover
                        :tags="listTagSet"
                        :selected="listTags"
                        :counts="listTagCounts"
                        :count-of="listTagCountOf"
                        :lang="tagLang"
                        :z-index="90"
                        @update="(next) => (listTags = next)"
                      />
                      <span v-if="listTags.length" class="list-filter-note">
                        筛出 {{ visibleCount }} / {{ selected.mods.length }} 个
                      </span>
                    </div>
                  </div>
                  <div class="pane-actions">
                    <button
                      class="btn btn-sm primary"
                      :disabled="!selected.mods.length || applying"
                      :title="
                        isGameLibrary
                          ? '把这份清单写成游戏当前的加载列表：清单内按顺序启用，库里其它 MOD 关掉（写 left4dead2/addonlist.txt）'
                          : '自建库没有 addonlist.txt，只在库里按这份清单启用 / 关闭'
                      "
                      @click="applyCurrent"
                    >
                      <Icon name="check" :size="13" />
                      {{ applying ? "应用中…" : "应用这份清单" }}
                    </button>
                    <button class="btn btn-sm" @click="openPick">
                      <Icon name="plus" :size="13" /> 添加 MOD
                    </button>
                    <button
                      class="btn btn-sm"
                      :disabled="!selected.mods.length"
                      :title="
                        conflictsRunning
                          ? '检测还在跑，点开看进度'
                          : '按清单里的顺序检测路径冲突：先出现的 MOD 先占用包内路径，后面的同名路径不生效'
                      "
                      @click="checkListConflicts()"
                    >
                      <Icon name="conflict" :size="13" />
                      {{ conflictsRunning ? "检测中…" : "冲突检测" }}
                    </button>
                    <button class="btn btn-sm" :disabled="!selected.mods.length" @click="openShare">
                      <Icon name="external" :size="13" /> 分享
                    </button>
                    <button
                      class="btn btn-ghost btn-sm danger"
                      :disabled="deleting"
                      @click="deleteList"
                    >
                      <Icon name="trash" :size="13" />
                      {{ deleting ? "删除中…" : "删除清单" }}
                    </button>
                  </div>
                </div>

                <div class="meta-line">
                  共 {{ selected.mods.length }} 个 MOD
                  <template v-if="groupCount"> · {{ groupCount }} 个合集 </template>
                  <template v-if="missingCount">
                    · <span class="warn">{{ missingCount }} 个未下载</span>
                    <button class="link" :disabled="verifying" @click="verifyAndFetch()">
                      {{ verifying ? "入队中…" : "校验并下载" }}
                    </button>
                    <button class="link" @click="pruneMissing">清理掉</button>
                  </template>
                  · 清单只是引用，移除条目不会删除库里的文件
                </div>
                <div v-if="listTags.length" class="pick-tags">
                  <span class="pick-tags-label">标签</span>
                  <button
                    v-for="tag in listTags"
                    :key="tag"
                    class="tag-chip"
                    :title="`移除「${labelOf(tag)}」筛选`"
                    @click="removeListTag(tag)"
                  >
                    {{ labelOf(tag) }}
                    <Icon name="x" :size="10" />
                  </button>
                  <button class="link" @click="clearListTags()">清空</button>
                </div>

                <div v-if="selected.mods.length" class="order-head">
                  <span class="order-head-label">加载顺序</span>
                  <span class="order-head-hint">
                    {{
                      canReorder
                        ? "从上到下就是应用清单时的加载顺序 · 拖动整行或点 ↑ ↓ 调整"
                        : "清掉标签筛选才能调整顺序"
                    }}
                  </span>
                </div>

                <div v-if="!selected.mods.length" class="pane-empty">
                  这个清单还是空的。点右上角「添加 MOD」从当前库里挑几个。
                </div>
                <div v-else-if="!visibleRows.length" class="pane-empty">
                  没有符合标签筛选的条目。
                </div>
                <!--
                  换清单：`:key` 绑清单 id，整块 ul 重建。

                  不绑的话是这个下场——两份清单共享大半 MOD，key 相同的行被 Vue 认成
                  「同一行挪了位置」，几十行一起 FLIP 滑过去；不在新清单里的行又走
                  `row-collapse` 原地收高 0.18s，而收的过程中**还占着高度**。于是旧行和
                  新行同屏两百毫秒（实测 119 行并存），滑的、收的、新进来的叠成一锅粥。

                  绑了 key，旧 ul 整体卸载（子元素不会走 leave 过渡，实测过），新 ul 直接
                  换上，顺带把滚动位置归零，换清单从第一行看起。调顺序不受影响：key 没变，
                  组还是同一个组，FLIP 照旧。
                -->
                <TransitionGroup
                  v-else
                  :key="selectedId ?? ''"
                  name="rows"
                  tag="ul"
                  class="items"
                >
                  <!--
                    头行和（展开后的）合集成员是同一个 `li` 的两种长相，不是两个元素：
                    TransitionGroup 要求每个直接子元素有唯一 key，嵌套/并列两种标签容易
                    撞 key 出幽灵行。合集成员靠缩进挂在头行下面，动画照样逐行播。
                  -->
                  <li
                    v-for="entry in displayRows"
                    :key="entry.key"
                    class="item"
                    :data-row-key="entry.kind === 'head' ? entry.row.key : undefined"
                    :class="{
                      member: entry.kind === 'member',
                      dragging: entry.kind === 'head' && dragKey === entry.row.key,
                      'drop-target': dragOverKey === entry.row.key,
                      'drop-after': dragOverKey === entry.row.key && dropSide === 'after',
                      'item-group': entry.kind === 'head' && !!entry.row.groupId,
                      locked: entry.kind === 'head' && !canReorder,
                      'just-moved': entry.kind === 'head' && movedKey === entry.row.key,
                    }"
                    @pointerdown="onRowPointerDown(entry.row.key, $event)"
                    @pointermove="onRowPointerMove"
                    @pointerup="onRowPointerUp"
                    @pointercancel="releasePress"
                  >
                    <span
                      class="rank"
                      :class="{
                        sub: entry.kind === 'member',
                        range: entry.kind === 'head' && !!entry.row.groupId,
                      }"
                      :title="rankTitle(entry)"
                    >
                      {{ rankLabel(entry) }}
                    </span>
                    <button
                      v-if="entry.kind === 'head' && entry.row.groupId"
                      class="caret"
                      :class="{ open: isExpanded(entry.row.groupId) }"
                      :title="isExpanded(entry.row.groupId) ? '收起合集成员' : '展开合集成员'"
                      @click.stop="toggleExpand(entry.row.groupId)"
                    >
                      <Icon name="chevronRight" :size="13" />
                    </button>
                    <div class="item-main">
                      <template v-if="entry.kind === 'head'">
                        <span class="item-title">
                          {{ entry.row.groupId ? entry.row.groupName : titleOf(entry.row.items[0]) }}
                        </span>
                        <span
                          class="item-file"
                          :title="entry.row.items.map((m) => m.file).join('\n')"
                        >
                          <template v-if="entry.row.groupId">
                            {{ entry.row.items.length }} 个文件<template
                              v-if="listRowBytes(entry.row)"
                            >
                              · {{ listRowBytes(entry.row) }}</template>
                          </template>
                          <template v-else>{{ modSubtitle(entry.row.items[0]) }}</template>
                        </span>
                      </template>
                      <template v-else>
                        <span class="item-title">{{ titleOf(entry.item) }}</span>
                        <span class="item-file" :title="entry.item.file">{{
                          modSubtitle(entry.item)
                        }}</span>
                      </template>
                    </div>
                    <template v-if="entry.kind === 'head'">
                      <span v-if="entry.row.groupId" class="chip group">合集</span>
                      <span
                        v-if="entry.row.items.some((m) => m.workshopId)"
                        class="chip workshop"
                      >
                        创意工坊
                      </span>
                      <span
                        v-if="entry.row.items.some((m) => isMissing(m))"
                        class="chip missing"
                        title="库里还没有这个 MOD"
                      >
                        {{
                          entry.row.items.filter((m) => isMissing(m)).length ===
                          entry.row.items.length
                            ? "未下载"
                            : "部分未下载"
                        }}
                      </span>
                      <span class="reorder">
                        <button
                          class="icon-btn tiny"
                          title="上移一位"
                          :disabled="!canReorder || entry.row.start === 0"
                          @click.stop="moveRow(entry.row.key, -1)"
                        >
                          <Icon name="arrowUp" :size="12" />
                        </button>
                        <button
                          class="icon-btn tiny"
                          title="下移一位"
                          :disabled="
                            !canReorder ||
                            entry.row.start + entry.row.items.length >= selected.mods.length
                          "
                          @click.stop="moveRow(entry.row.key, 1)"
                        >
                          <Icon name="arrowDown" :size="12" />
                        </button>
                      </span>
                    </template>
                    <span v-else-if="isMissing(entry.item)" class="chip missing">未下载</span>
                    <button
                      class="icon-btn tiny"
                      :title="
                        entry.kind === 'member'
                          ? '从清单移除这个文件'
                          : entry.row.groupId
                            ? '从清单移除整块合集'
                            : '从清单移除'
                      "
                      @click.stop="entry.kind === 'head' ? removeRow(entry.row) : removeItem(entry.item)"
                    >
                      <Icon name="x" :size="13" />
                    </button>
                  </li>
                </TransitionGroup>
              </template>
              <div v-else class="pane-empty">
                <Icon name="lists" :size="26" />
                <p>左侧选一个清单，或先新建一个。</p>
              </div>
            </template>

            <!-- 从库里挑 -->
            <template v-else-if="mode === 'pick'">
              <div class="pane-head">
                <h3 class="pane-title">添加到《{{ selected?.name }}》</h3>
                <div class="pane-actions">
                  <button class="btn btn-ghost btn-sm" @click="mode = 'edit'">返回</button>
                  <button class="btn btn-sm primary" :disabled="!picked.size" @click="confirmPick">
                    加入清单（{{ pickedFiles }}）
                  </button>
                </div>
              </div>
              <div class="pick-bar">
                <div class="search">
                  <Icon name="search" :size="14" />
                  <input v-model="pickQuery" :placeholder="pickSearchHint" />
                </div>
                <TagFilterPopover
                  :tags="allTags"
                  :selected="pickTags"
                  :counts="tagCounts"
                  :count-of="tagCountOf"
                  :lang="tagLang"
                  :z-index="90"
                  @update="(next) => (pickTags = next)"
                />
                <button class="link" @click="toggleAll">
                  {{ picked.size >= pickable.length ? "全不选" : "全选" }}
                </button>
              </div>

              <div v-if="pickTags.length" class="pick-tags">
                <span class="pick-tags-label">标签</span>
                <button
                  v-for="tag in pickTags"
                  :key="tag"
                  class="tag-chip"
                  :title="`移除「${labelOf(tag)}」筛选`"
                  @click="removePickTag(tag)"
                >
                  {{ labelOf(tag) }}
                  <Icon name="x" :size="10" />
                </button>
                <button class="link" @click="clearPickTags()">清空</button>
              </div>

              <div v-if="!pickable.length" class="pane-empty">
                {{
                  pickTags.length
                    ? "没有符合标签筛选、且还没加进清单的 MOD。"
                    : "当前库里没有可添加的 MOD（可能都已在清单里）。"
                }}
              </div>
              <ul v-else class="items pick">
                <li
                  v-for="row in pickable"
                  :key="row.key"
                  class="item pick-item"
                  :class="{ on: picked.has(row.key) }"
                  @click="togglePick(row.key)"
                >
                  <span class="checkbox" :class="{ on: picked.has(row.key) }">
                    <Icon v-if="picked.has(row.key)" name="check" :size="11" />
                  </span>
                  <div class="item-main">
                    <span class="item-title">
                      {{ row.kind === "group" ? row.group.name : displayTitle(row.mod) }}
                    </span>
                    <span class="item-file">{{ rowFileLine(row) }}</span>
                  </div>
                  <span v-if="row.kind === 'group'" class="chip group">
                    合集 · {{ row.mods.length }} 个文件
                  </span>
                  <span v-for="tag in rowTags(row).slice(0, 2)" :key="tag" class="chip tag">
                    {{ labelOf(tag) }}
                  </span>
                  <span v-if="rowTags(row).length > 2" class="chip tag">
                    +{{ rowTags(row).length - 2 }}
                  </span>
                  <span v-if="rowFiles(row).some((m) => m.workshopId)" class="chip workshop">
                    创意工坊
                  </span>
                </li>
              </ul>
            </template>

            <!-- 分享 -->
            <template v-else-if="mode === 'share'">
              <div class="pane-head">
                <h3 class="pane-title">分享《{{ selected?.name }}》</h3>
                <div class="pane-actions">
                  <button class="btn btn-ghost btn-sm" @click="mode = 'edit'">返回</button>
                </div>
              </div>

              <div v-if="shareError" class="pane-empty">
                <Icon name="alert" :size="22" />
                <p>{{ shareError }}</p>
              </div>
              <div v-else class="share">
                <div v-if="qrSvg" class="qr" v-html="qrSvg" />
                <div v-else class="qr qr-empty">
                  <Icon name="alert" :size="20" />
                  <span>分享码太长，一屏二维码放不下<br />直接复制发对方即可</span>
                </div>
                <div class="share-info">
                  <p class="share-hint">用手机扫一扫，或把这串分享码发给朋友：</p>
                  <textarea class="code" readonly :value="shareCode" rows="5" />
                  <div class="share-actions">
                    <button class="btn btn-sm primary" @click="copyShareCode">复制分享码</button>
                    <button class="btn btn-sm" :disabled="savingQr" @click="saveQrCode">
                      <Icon name="download" :size="13" />
                      {{ savingQr ? "保存中…" : "保存二维码" }}
                    </button>
                    <button class="btn btn-sm" @click="exportShareCodeTxt">
                      <Icon name="file" :size="13" />
                      导出为 txt
                    </button>
                    <span class="share-count">
                      {{ selected?.mods.length }} 个 MOD<template v-if="shareGroupCount">（{{ shareGroupCount }} 个合集）</template>
                      · 分享码 {{ shareCode.length }} 字符
                    </span>
                  </div>

                  <div v-if="sharePreview.length" class="share-tree">
                    <div class="share-tree-head">
                      <span>分享内容</span>
                      <span class="share-tree-tip">合集一行、成员缩进，对方导入后也是这个层级</span>
                    </div>
                    <ul>
                      <li
                        v-for="row in sharePreview"
                        :key="row.key"
                        :class="[`t-${row.kind}`, { child: row.depth > 0 }]"
                      >
                        <span class="t-label mono">{{ row.label }}</span>
                        <span class="t-title" :title="row.title">{{ row.title }}</span>
                        <span v-if="row.kind === 'group'" class="t-chip">合集 {{ row.count }}</span>
                      </li>
                    </ul>
                  </div>

                  <p v-if="shareLocalNames.length" class="share-warn">
                    <Icon name="alert" :size="13" />
                    已排除 {{ shareLocalNames.length }} 个本地导入的 MOD（没有工坊 id）：
                    {{ shareLocalNames.slice(0, 3).join("、") }}
                    <template v-if="shareLocalNames.length > 3"> 等</template>
                  </p>
                  <p class="share-note">
                    对方在「MOD 库 → 清单 → 导入分享码」里粘贴即可。<br />
                    分享码只包含清单名称、每个 MOD 的名称和工坊 id（数组顺序即加载顺序），
                    合集以归组的形式带上；不包含 MOD 本体。<br />
                    本地导入的 MOD 没有工坊 id，不会出现在分享内容里。
                  </p>
                </div>
              </div>
            </template>

            <!-- 导入 -->
            <template v-else>
              <div class="pane-head">
                <h3 class="pane-title">导入清单</h3>
                <div class="pane-actions">
                  <button class="btn btn-ghost btn-sm" @click="mode = 'edit'">返回</button>
                </div>
              </div>

              <!-- 从 Steam 合集导入：只记引用，不下载本体 -->
              <div class="import-block">
                <h4 class="block-title">
                  <Icon name="workshop" :size="14" />
                  从 Steam 工坊合集导入
                </h4>
                <p class="share-hint">
                  粘贴合集链接或合集 id。导入后每个条目都记着工坊 id，
                  没下载的会标「未下载」，可以一键补下载。
                </p>
                <div class="collection-line">
                  <input
                    v-model="collectionInput"
                    class="input"
                    spellcheck="false"
                    placeholder="https://steamcommunity.com/sharedfiles/filedetails/?id=…  或  1234567890"
                    @keydown.enter.prevent="importFromCollection"
                  />
                  <button
                    class="btn btn-sm primary"
                    :disabled="importingCollection || !collectionInput.trim()"
                    @click="importFromCollection"
                  >
                    {{ importingCollection ? "解析中…" : "导入合集" }}
                  </button>
                </div>
                <p class="share-note">只导入清单，<strong>不会下载 MOD 本体</strong>。</p>
              </div>

              <div class="import-block">
                <h4 class="block-title">
                  <Icon name="file" :size="14" />
                  导入分享码
                </h4>
                <p class="share-hint">把朋友发来的分享码（以 SR1: 开头）粘进来，或者直接选他发来的二维码图片：</p>
                <textarea
                  v-model="importCode"
                  class="code big"
                  rows="4"
                  placeholder="SR1:eJx…（一串字母数字，直接整段粘贴）"
                />
                <p v-if="importError" class="error-line">{{ importError }}</p>
                <div class="import-actions">
                  <button
                    class="btn btn-sm primary"
                    :disabled="busy || !importCode.trim()"
                    @click="doImport"
                  >
                    导入为新清单
                  </button>
                  <button class="btn btn-sm" :disabled="busy" @click="importFromQrImage">
                    <Icon name="image" :size="14" />
                    {{ busy ? "识别中…" : "从二维码图片导入" }}
                  </button>
                  <span class="share-note">导入只生成清单，不会自动下载；缺的条目标「未下载」。</span>
                </div>
              </div>
            </template>
          </section>
        </div>
      </div>
    </div>
  </Teleport>
</template>

<style scoped>
.overlay {
  position: fixed;
  inset: 0;
  z-index: 70;
  display: flex;
  align-items: center;
  justify-content: center;
  padding: 28px;
  background: var(--overlay);
  backdrop-filter: blur(2px);
}

.dialog {
  display: flex;
  flex-direction: column;
  width: min(940px, 100%);
  height: min(660px, 100%);
  border-radius: 16px;
  background: var(--panel);
  border: 1px solid var(--border-strong);
  box-shadow: var(--shadow-lg);
  overflow: hidden;
}

.head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  padding: 14px 16px;
  border-bottom: 1px solid var(--border);
}

.head-title {
  display: flex;
  align-items: center;
  gap: 8px;
  color: var(--text);
}

.head-title strong {
  font-size: 14px;
}

.sub {
  font-size: 12px;
  color: var(--text-dim);
}

.body {
  display: grid;
  grid-template-columns: 232px minmax(0, 1fr);
  min-height: 0;
  flex: 1;
}

/* ---- 左栏 ---- */
.rail {
  display: flex;
  flex-direction: column;
  gap: 10px;
  padding: 12px;
  border-right: 1px solid var(--border);
  background: var(--bg-soft);
  min-height: 0;
}

.rail-bar {
  display: flex;
  gap: 6px;
}

/* 搜索框：图标和清空按钮都浮在输入框里，两侧留出内边距免得字压到图标上 */
.rail-search {
  position: relative;
  flex: 1;
  min-width: 0;
  display: flex;
}

.rail-search .input {
  width: 100%;
  min-width: 0;
  padding-left: 26px;
  padding-right: 24px;
}

.rail-search-icon {
  position: absolute;
  left: 8px;
  top: 50%;
  transform: translateY(-50%);
  color: var(--text-dim);
  pointer-events: none;
}

.rail-clear {
  position: absolute;
  right: 5px;
  top: 50%;
  transform: translateY(-50%);
  display: inline-flex;
  align-items: center;
  justify-content: center;
  width: 16px;
  height: 16px;
  padding: 0;
  border: 0;
  border-radius: 50%;
  background: transparent;
  color: var(--text-dim);
  cursor: pointer;
}

.rail-clear:hover {
  background: var(--hover);
  color: var(--text);
}

.rail-list {
  flex: 1;
  overflow-y: auto;
  margin: 0;
  padding: 0;
  list-style: none;
  display: flex;
  flex-direction: column;
  gap: 2px;
}

.rail-item {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  padding: 8px 10px;
  border-radius: 8px;
  font-size: 12.5px;
  color: var(--text-2);
  cursor: pointer;
  border: 1px solid transparent;
}

.rail-item:hover {
  background: var(--hover);
}

.rail-item.on {
  background: var(--accent-soft);
  border-color: var(--accent-line);
  color: var(--text);
}

.rail-name {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.rail-count {
  flex: 0 0 auto;
  font-size: 11px;
  color: var(--text-dim);
  font-variant-numeric: tabular-nums;
}

.rail-empty {
  flex: 1;
  display: flex;
  align-items: center;
  justify-content: center;
  padding: 16px;
  text-align: center;
  font-size: 12px;
  line-height: 1.7;
  color: var(--text-dim);
}

.rail-import {
  justify-content: center;
}

/* ---- 右栏 ---- */
.pane {
  display: flex;
  flex-direction: column;
  min-height: 0;
  padding: 14px 16px;
  gap: 10px;
}

.pane-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  flex-wrap: wrap;
}

/* 标题 + 标签筛选挤在同一行：标签原本单独占一行，白白浪费一条高度 */
.pane-lead {
  display: flex;
  align-items: center;
  gap: 10px;
  min-width: 0;
  flex-wrap: wrap;
}

.pane-title {
  display: flex;
  align-items: center;
  gap: 6px;
  margin: 0;
  font-size: 14px;
  font-weight: 600;
  color: var(--text);
}

.pane-actions {
  display: flex;
  align-items: center;
  gap: 6px;
  flex-wrap: wrap;
}

.import-block {
  margin-bottom: 18px;
  padding-bottom: 16px;
  border-bottom: 1px solid var(--line-soft);
}

.import-block:last-child {
  border-bottom: none;
  margin-bottom: 0;
}

.block-title {
  display: flex;
  align-items: center;
  gap: 6px;
  margin: 0 0 6px;
  font-size: 12.5px;
  font-weight: 600;
  color: var(--text);
}

.collection-line {
  display: flex;
  gap: 8px;
  margin-top: 8px;
}

.collection-line .input {
  flex: 1;
  min-width: 0;
}

.meta-line {
  display: flex;
  align-items: center;
  gap: 6px;
  flex-wrap: wrap;
  font-size: 11.5px;
  color: var(--text-dim);
}

.warn {
  color: var(--warn-text, #b45309);
}

.pane-empty {
  flex: 1;
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  gap: 8px;
  padding: 24px;
  text-align: center;
  font-size: 12.5px;
  color: var(--text-dim);
}

.items {
  flex: 1;
  overflow-y: auto;
  margin: 0;
  padding: 0;
  list-style: none;
  display: flex;
  flex-direction: column;
  gap: 4px;
}

.item {
  position: relative;
  display: flex;
  align-items: center;
  gap: 8px;
  padding: 8px 10px;
  border-radius: 9px;
  border: 1px solid var(--border);
  background: var(--bg-elev, var(--panel));
  cursor: grab;
}

/* 合集整块：左边一道强调色，和单个 MOD 区分开 */
.item.item-group {
  border-left: 2px solid var(--accent-line);
}

/* 标签筛选着的时候不允许调顺序，别再给「可拖」的手型 */
.item.locked {
  cursor: default;
}

.item.dragging {
  opacity: 0.45;
  cursor: grabbing;
}

/* 拖拽期间全窗口一个手势：指针走到别的行、别的按钮上也不会闪回文字光标，
   顺便禁掉选中文字（手写拖拽没有浏览器原生拖拽那套自动处理） */
:global(body.row-dragging),
:global(body.row-dragging *) {
  cursor: grabbing !important;
  user-select: none !important;
}

.item.drop-target {
  border-color: var(--accent-line);
  box-shadow: 0 0 0 1px var(--accent-line) inset;
}

/* 插入位置指示线：落在目标行前半就画在上面，后半画在下面（松手就插到那一侧）。
   线画在**行内侧**而不是行外面 -3px：`.items` 是 overflow 容器，画到外面会被
   裁掉——拖到第一行前面时正好落在裁切边上，看起来像什么提示都没有。 */
.item.drop-target::after {
  content: "";
  position: absolute;
  left: 8px;
  right: 8px;
  top: 0;
  height: 2px;
  border-radius: 2px;
  background: var(--accent);
  box-shadow: 0 0 6px var(--accent-line);
  pointer-events: none;
}

.item.drop-target.drop-after::after {
  top: auto;
  bottom: 0;
}

/*
 * 换位动画（TransitionGroup 的 FLIP）：
 * Vue 在调顺序前后各量一次位置，给要挪的行加 `.rows-move` 并临时套上反向 transform，
 * 再过渡回 0，于是两行是「滑过去」交换，而不是闪一下瞬移。
 * 只动 transform（合成层），一屏几十行也不会掉帧。
 */
.rows-move {
  transition: transform 0.26s cubic-bezier(0.22, 0.68, 0.35, 1);
}

/* 落位反馈：被挪动的那行底色亮一下再退回去，和位移动画配着看才知道「是它动了」 */
.item.just-moved {
  animation: row-land 0.55s ease-out;
}

@keyframes row-land {
  0% {
    background: var(--accent-soft);
  }
  100% {
    background: var(--bg-elev, var(--panel));
  }
}

/* 加载顺序号：`#12` 这种，位数变化时别让整行抖 */
.rank {
  flex: 0 0 auto;
  min-width: 30px;
  height: 20px;
  padding: 0 6px;
  display: flex;
  align-items: center;
  justify-content: center;
  border-radius: 6px;
  background: var(--fill-soft);
  color: var(--text-dim);
  font-size: 11px;
  font-weight: 600;
  font-variant-numeric: tabular-nums;
  user-select: none;
}

/* 合集展开按钮：收起时箭头朝右，展开转 90° */
.caret {
  flex: 0 0 auto;
  width: 18px;
  height: 18px;
  display: flex;
  align-items: center;
  justify-content: center;
  padding: 0;
  border: 0;
  border-radius: 5px;
  background: transparent;
  color: var(--text-dim);
  cursor: pointer;
}

.caret:hover {
  background: var(--fill-soft);
  color: var(--text);
}

.caret .icon {
  transition: transform 0.16s ease;
}

.caret.open .icon {
  transform: rotate(90deg);
}

/*
 * 合集成员行：和头行平级、靠缩进挂在下面。
 *
 * 不写成头行的子列表是有原因的——子列表里的行拿不到 TransitionGroup 的位移过渡，
 * 整块上移时只有头行会滑，成员会瞬移。
 */
.item.member {
  margin-left: 24px;
  padding: 6px 10px 6px 8px;
  background: var(--fill-soft);
  border-style: dashed;
  cursor: default;
  animation: member-in 0.18s ease-out;
}

.item.member .item-title {
  font-size: 12px;
  color: var(--text-2);
}

.item.member .rank.sub {
  min-width: 26px;
  height: 18px;
  background: transparent;
  border: 1px solid var(--border);
  font-weight: 500;
  font-size: 10.5px;
}

@keyframes member-in {
  0% {
    opacity: 0;
    transform: translateY(-3px);
  }
  100% {
    opacity: 1;
    transform: none;
  }
}

/*
 * 收起合集 / 删掉一行：和展开（member-in）同向同速的淡出 + 收高。
 *
 * 两个坑都踩过：
 * 1. 不能加 `position: absolute`——一脱流，Vue 的 FLIP 会把这几行算成「从远处飞回来」，
 *    几个成员叠在列表顶上一起淡出，就是用户看到的残影；
 * 2. 选择器必须写到 `.item.rows-leave-active` 并且放在 `.item.member` / `.item.just-moved`
 *    之后——那两条也声明了 animation，同分优先级时后出现的赢，否则 member 上的
 *    `member-in` 会把收起的动画顶掉（表现是 opacity 瞬间 0、高度却没收）。
 */
.item.rows-leave-active {
  overflow: hidden;
  animation: row-collapse 0.18s ease-out forwards;
  pointer-events: none;
}

@keyframes row-collapse {
  0% {
    opacity: 1;
    max-height: 76px;
  }
  100% {
    opacity: 0;
    max-height: 0;
    padding-top: 0;
    padding-bottom: 0;
    border-top-width: 0;
    border-bottom-width: 0;
  }
}

/* 合集整块的区间标 `#2–5` 比单条宽一点，留够位置别把标题挤变形 */
.rank.range {
  min-width: 46px;
}

.order-head {
  display: flex;
  align-items: baseline;
  gap: 8px;
  padding: 0 2px;
  margin-top: 2px;
}

.order-head-label {
  font-size: 11px;
  font-weight: 600;
  color: var(--text-2);
}

.order-head-hint {
  font-size: 11px;
  color: var(--text-dim);
}

/* 上移 / 下移紧挨着，别和删除按钮混成一排点错 */
.reorder {
  flex: 0 0 auto;
  display: flex;
  gap: 2px;
}

/* 第一行的 ↑、最后一行的 ↓ 直接不出现（仍留着占位，否则两行按钮会错位） */
.reorder button:disabled {
  visibility: hidden;
}

.item-main {
  display: flex;
  flex-direction: column;
  gap: 2px;
  min-width: 0;
  flex: 1;
}

.item-title {
  font-size: 12.5px;
  color: var(--text);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.item-file {
  font-size: 11px;
  color: var(--text-dim);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.chip {
  flex: 0 0 auto;
  padding: 1px 6px;
  border-radius: 999px;
  font-size: 10px;
  letter-spacing: 0.04em;
  border: 1px solid var(--border-strong);
  color: var(--text-dim);
}

.chip.workshop {
  color: var(--info-text);
  border-color: var(--info-line);
}

.chip.missing {
  color: var(--danger-text);
  border-color: var(--danger-line);
}

/* 合集整组出现：和单个 MOD 区分开，别让人以为只加了第一包 */
.chip.group {
  letter-spacing: 0;
  background: var(--accent-soft);
  border-color: var(--accent-line);
  color: var(--accent);
}

/* ---- 挑选 ---- */
.pick-bar {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 10px;
}

/* 清单内容区的筛选条：左边是标签浮层，右边说明筛出几个 */
.list-bar {
  justify-content: flex-start;
  /* 已经挪到标题那一行了，不用再压一条上边距 */
  margin-top: 0;
}

.list-filter-note {
  font-size: 11.5px;
  color: var(--text-dim);
}

/* 已选标签：浮层里选完得能看见选了啥，也方便一个个摘掉 */
.pick-tags {
  display: flex;
  align-items: center;
  gap: 6px;
  flex-wrap: wrap;
  font-size: 11.5px;
  color: var(--text-dim);
}

.pick-tags-label {
  color: var(--text-3);
}

.tag-chip {
  display: inline-flex;
  align-items: center;
  gap: 3px;
  height: 22px;
  padding: 0 8px;
  border-radius: 999px;
  border: 1px solid var(--accent-line);
  background: var(--accent-soft);
  color: var(--accent-text);
  font-size: 11px;
  cursor: pointer;
}

.tag-chip:hover {
  border-color: var(--danger-line);
  color: var(--danger-text);
}

.chip.tag {
  color: var(--text-2);
  border-color: var(--border);
  background: var(--fill-soft);
}

.search {
  display: flex;
  align-items: center;
  gap: 6px;
  flex: 1;
  padding: 0 10px;
  height: 30px;
  border-radius: 8px;
  border: 1px solid var(--border);
  background: var(--bg-soft);
  color: var(--text-dim);
}

.search input {
  flex: 1;
  min-width: 0;
  border: 0;
  outline: 0;
  background: transparent;
  color: var(--text);
  font-size: 12.5px;
}

.pick-item {
  cursor: pointer;
}

.pick-item.on {
  border-color: var(--accent-line);
  background: var(--accent-soft);
}

.checkbox {
  width: 16px;
  height: 16px;
  flex: 0 0 auto;
  display: flex;
  align-items: center;
  justify-content: center;
  border-radius: 5px;
  border: 1px solid var(--border-strong);
  color: #fff;
}

.checkbox.on {
  background: var(--accent);
  border-color: var(--accent);
}

/* ---- 分享 ---- */
.share {
  display: flex;
  gap: 18px;
  align-items: flex-start;
  padding-top: 4px;
}

.qr {
  flex: 0 0 auto;
  width: 208px;
  height: 208px;
  padding: 10px;
  border-radius: 12px;
  background: #fff;
  border: 1px solid var(--border);
}

.qr-empty {
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  gap: 8px;
  padding: 18px;
  text-align: center;
  font-size: 12px;
  line-height: 1.6;
  color: var(--text-dim);
  background: var(--surface-2, #f7f7f8);
  border-style: dashed;
}

.qr :deep(svg) {
  width: 100%;
  height: 100%;
  display: block;
}

.share-info {
  flex: 1;
  min-width: 0;
  display: flex;
  flex-direction: column;
  gap: 8px;
}

.share-hint {
  margin: 0;
  font-size: 12px;
  color: var(--text-dim);
}

.share-note {
  margin: 0;
  font-size: 11.5px;
  line-height: 1.7;
  color: var(--text-dim);
}

/* 「其中 N 个是本地导入」：分享面板里也留一条，因为码可能被截图/转发出去，
   看的人未必是你自己——确认框点过一次就过去了，这里得一直挂着。 */
.share-warn {
  display: flex;
  flex-wrap: wrap;
  align-items: flex-start;
  gap: 5px;
  margin: 0;
  padding: 7px 9px;
  border-radius: 8px;
  border: 1px solid var(--warn-line);
  background: var(--warn-soft);
  font-size: 11.5px;
  line-height: 1.6;
  color: var(--warn-text);
}

.share-warn svg {
  flex: none;
  margin-top: 2px;
}

.code {
  width: 100%;
  resize: vertical;
  padding: 8px 10px;
  border-radius: 9px;
  border: 1px solid var(--border);
  background: var(--bg-soft);
  color: var(--text-2);
  font-family: var(--mono, ui-monospace, monospace);
  font-size: 11px;
  line-height: 1.6;
  word-break: break-all;
}

.code.big {
  min-height: 96px;
}

.share-actions {
  display: flex;
  align-items: center;
  gap: 10px;
}

.share-count {
  font-size: 11.5px;
  color: var(--text-dim);
}

/* 分享内容预览：合集头一行、成员缩进，先让人看清发出去的是什么结构 */
.share-tree {
  border: 1px solid var(--border);
  border-radius: 9px;
  overflow: hidden;
  background: var(--panel);
}

.share-tree-head {
  display: flex;
  align-items: baseline;
  justify-content: space-between;
  gap: 10px;
  padding: 6px 10px;
  border-bottom: 1px solid var(--border);
  background: var(--fill);
  font-size: 11.5px;
  color: var(--text-2);
}

.share-tree-tip {
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  font-size: 11px;
  color: var(--text-3);
}

.share-tree ul {
  margin: 0;
  padding: 4px 0;
  list-style: none;
  max-height: 176px;
  overflow-y: auto;
}

.share-tree li {
  display: flex;
  align-items: center;
  gap: 8px;
  padding: 3px 10px;
  font-size: 11.5px;
  line-height: 1.5;
}

.share-tree li.t-group {
  background: var(--fill);
  font-weight: 500;
}

/* 成员缩进一级：只靠左内边距，不改字体，长标题还能占满宽度 */
.share-tree li.child {
  padding-left: 28px;
}

.t-label {
  flex: none;
  width: 54px;
  color: var(--text-3);
  font-size: 11px;
}

.t-title {
  flex: 1;
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.t-chip {
  flex: none;
  padding: 1px 7px;
  border: 1px solid var(--border);
  border-radius: 999px;
  font-size: 10.5px;
  color: var(--text-dim);
}

.import-actions {
  display: flex;
  align-items: center;
  gap: 12px;
  flex-wrap: wrap;
}

.error-line {
  margin: 0;
  font-size: 12px;
  color: var(--danger-text);
}

/* ---- 通用 ---- */
.input {
  height: 30px;
  padding: 0 10px;
  border-radius: 8px;
  border: 1px solid var(--border);
  background: var(--panel);
  color: var(--text);
  font-size: 12.5px;
  outline: none;
}

.input:focus {
  border-color: var(--accent-line);
}

.name-input {
  height: 32px;
  font-size: 14px;
  font-weight: 600;
}

.btn {
  display: inline-flex;
  align-items: center;
  gap: 5px;
  height: 30px;
  padding: 0 11px;
  border-radius: 8px;
  border: 1px solid var(--border-strong);
  background: var(--panel);
  color: var(--text-2);
  font-size: 12.5px;
  cursor: pointer;
}

.btn:hover:not(:disabled) {
  border-color: var(--accent-line);
  color: var(--text);
}

.btn:disabled {
  opacity: 0.5;
  cursor: not-allowed;
}

.btn.primary {
  background: linear-gradient(180deg, var(--accent-bright), var(--accent));
  border-color: var(--accent-deep);
  color: #fff;
}

.btn.primary:hover:not(:disabled) {
  background: linear-gradient(180deg, var(--accent-bright), var(--accent-deep));
  color: #fff;
}

.btn.ghost {
  background: transparent;
}

.btn.danger:hover {
  border-color: var(--danger-line);
  color: var(--danger-text);
}

.btn-sm {
  height: 28px;
  padding: 0 9px;
  font-size: 12px;
}

.icon-btn {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  width: 26px;
  height: 26px;
  border-radius: 7px;
  border: 1px solid transparent;
  background: transparent;
  color: var(--text-dim);
  cursor: pointer;
}

.icon-btn:hover {
  background: var(--hover);
  color: var(--text);
}

.icon-btn.tiny {
  width: 20px;
  height: 20px;
}

.link {
  border: 0;
  background: transparent;
  padding: 0 2px;
  font-size: 11.5px;
  color: var(--accent-strong, var(--accent));
  cursor: pointer;
  text-decoration: underline;
  text-underline-offset: 2px;
}
</style>
