<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref, watch } from "vue";
import qrcode from "qrcode-generator";
import { api, toMessage } from "@/api";
import Icon from "@/components/Icon.vue";
import TagFilterPopover from "@/components/TagFilterPopover.vue";
import { ask } from "@/composables/useConfirm";
import { confirmMeteredDownload } from "@/composables/useMeteredGuard";
import { useApplyList } from "@/composables/useApplyList";
import { useConflicts } from "@/composables/useConflicts";
import { activeTags, useLibrary } from "@/composables/useLibrary";
import { useToast } from "@/composables/useToast";
import { decodeShare, encodeShare } from "@/modlist";
import { translateTag } from "@/tags";
import type { ListItem, ModEntry, ModList } from "@/types";
import { copyText } from "@/utils";

const props = defineProps<{
  libraryId: string | null;
  libraryName: string;
  /** 当前库里的全部 MOD，用来挑选和判断「缺失」 */
  mods: ModEntry[];
}>();

const emit = defineEmits<{ (e: "close"): void }>();

const toast = useToast();
/** 标签语言跟着设置走（与库页面的筛选浮层同一个来源） */
const { tagLang, isGameLibrary, installMode, hasGame, activeId, refresh } = useLibrary();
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

const newName = ref("");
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

/**
 * 清单内容按标签筛出来的条目（没选标签就是全部）。
 *
 * 带着**清单里的原始下标**一起返回 —— 清单支持拖拽排序，拖拽用的是
 * `selected.mods` 里的位置，筛完再拖要是拿筛选后的下标就会排错位。
 */
const visibleItems = computed<{ item: ListItem; index: number }[]>(() => {
  const items = selected.value?.mods ?? [];
  const tags = listTags.value;
  return items
    .map((item, index) => ({ item, index }))
    .filter(({ item }) => {
      if (!tags.length) return true;
      const mod = modOfItem(item);
      return mod ? tags.some((tag) => activeTags(mod).includes(tag)) : false;
    });
});

const missingItems = computed(() => (selected.value?.mods ?? []).filter(isMissing));
const missingCount = computed(() => missingItems.value.length);

const pickable = computed(() => {
  const inList = new Set((selected.value?.mods ?? []).map((m) => m.file.toLowerCase()));
  const query = pickQuery.value.trim().toLowerCase();
  const tags = pickTags.value;
  return props.mods.filter((mod) => {
    if (inList.has(mod.fileName.toLowerCase())) return false;
    // 标签判定和库页面共用 activeTags：设置里切到「内容标签」时，
    // 这里也按内容标签筛，不会跟库页面对不上
    if (tags.length && !tags.some((tag) => activeTags(mod).includes(tag))) return false;
    if (!query) return true;
    // 搜索范围跟库页面一致：名称 / 文件名 / 作者 / 标签都算
    const hay = [
      displayName(mod),
      mod.fileName,
      mod.author ?? "",
      ...(mod.tags ?? []),
      ...(mod.contentTags ?? []),
    ]
      .join(" ")
      .toLowerCase();
    return hay.includes(query);
  });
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

function displayName(mod: ModEntry): string {
  return (mod.customTitle ?? "").trim() || (mod.workshopTitle ?? "").trim() || mod.title;
}

function titleOf(item: ListItem): string {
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

async function createList() {
  const name = newName.value.trim();
  if (!name) {
    toast.info("先给清单起个名字");
    return;
  }
  busy.value = true;
  try {
    const created = await api.listCreate(props.libraryId, name);
    newName.value = "";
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
 */
async function verifyAndFetch() {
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

function togglePick(file: string) {
  const next = new Set(picked.value);
  if (next.has(file)) next.delete(file);
  else next.add(file);
  picked.value = next;
}

function toggleAll() {
  if (picked.value.size >= pickable.value.length) picked.value = new Set();
  else picked.value = new Set(pickable.value.map((m) => m.fileName));
}

async function confirmPick() {
  if (!selected.value || picked.value.size === 0) return;
  const items: ListItem[] = [...picked.value].map((file) => {
    const mod = existing.value.get(file.toLowerCase());
    return {
      file: mod?.fileName ?? file,
      title: mod ? displayName(mod) : null,
      workshopId: mod?.workshopId ?? null,
    };
  });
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
    // 自建库 + 配了游戏目录时，应用清单顺带把文件推进 addons（链接 / 复制按设置走）
    const install = !isGameLibrary.value && hasGame.value;
    const result = await runApply({
      libraryId: props.libraryId ?? activeId.value,
      listId: list.id,
      listName: list.name,
      install,
      expectPush: install,
      mode: installMode.value,
    });
    if (result) await refresh();
  } finally {
    applying.value = false;
  }
}

/* ---------------- 清单内拖拽排序 ---------------- */
const dragIndex = ref<number | null>(null);
const dragOverIndex = ref<number | null>(null);

function onItemDragStart(index: number) {
  dragIndex.value = index;
}

function onItemDragOver(index: number, e: DragEvent) {
  e.preventDefault();
  dragOverIndex.value = index;
}

async function onItemDrop(index: number) {
  const from = dragIndex.value;
  dragOverIndex.value = null;
  dragIndex.value = null;
  if (from === null || from === index || !selected.value) return;
  const list = selected.value;
  const next = list.mods.slice();
  const [moved] = next.splice(from, 1);
  next.splice(index, 0, moved);
  const files = next.map((m) => m.file);
  busy.value = true;
  try {
    lists.value = await api.listReorder(props.libraryId, list.id, files);
    toast.success("已调整清单顺序（分享时会按这个顺序恢复）");
  } catch (err) {
    toast.error(toMessage(err));
  }
  busy.value = false;
}

/** 把库里已经不存在的条目清掉（清单只存文件名，文件被删了就成了空引用） */
async function pruneMissing() {
  if (!selected.value) return;
  try {
    lists.value = await api.listPrune(props.libraryId, selected.value.id);
    toast.success("已清理不存在的条目");
  } catch (err) {
    toast.error(toMessage(err));
  }
}

/* ---------------- 分享 / 导入 ---------------- */

const shareCode = ref("");
const shareError = ref("");

function openShare() {
  if (!selected.value) return;
  shareError.value = "";
  try {
    shareCode.value = encodeShare(selected.value);
  } catch (err) {
    shareCode.value = "";
    shareError.value = toMessage(err);
  }
  mode.value = "share";
}

const qrSvg = computed(() => {
  if (!shareCode.value) return "";
  try {
    const qr = qrcode(0, "M");
    qr.addData(shareCode.value);
    qr.make();
    return qr.createSvgTag({ cellSize: 4, margin: 2, scalable: true });
  } catch {
    return "";
  }
});

async function copyShareCode() {
  if (!shareCode.value) return;
  if (await copyText(shareCode.value)) toast.success("分享码已复制，发给朋友即可");
  else toast.error("复制失败，可以手动选中下面的分享码复制");
}

async function doImport() {
  importError.value = "";
  let payload: { name: string; mods: ListItem[] };
  try {
    payload = decodeShare(importCode.value);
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
  window.addEventListener("keydown", onKey);
});

onUnmounted(() => window.removeEventListener("keydown", onKey));
</script>

<template>
  <Teleport to="body">
    <div class="overlay" @click.self="emit('close')">
      <div class="dialog fade-up" role="dialog" aria-modal="true" aria-label="MOD 清单">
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
            <div class="rail-new">
              <input
                v-model="newName"
                class="input"
                placeholder="新清单名称"
                maxlength="40"
                @keydown.enter.prevent="createList"
              />
              <button class="btn btn-sm" :disabled="busy" @click="createList">
                <Icon name="plus" :size="13" /> 新建
              </button>
            </div>

            <div v-if="loading" class="rail-empty">读取中…</div>
            <div v-else-if="!lists.length" class="rail-empty">
              还没有清单。<br />给清单起个名字，把常一起用的 MOD 归到一块。
            </div>
            <ul v-else class="rail-list">
              <li
                v-for="item in lists"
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
                  <template v-if="missingCount">
                    · <span class="warn">{{ missingCount }} 个未下载</span>
                    <button class="link" :disabled="verifying" @click="verifyAndFetch">
                      {{ verifying ? "入队中…" : "校验并下载" }}
                    </button>
                    <button class="link" @click="pruneMissing">清理掉</button>
                  </template>
                  · 清单只是引用，移除条目不会删除库里的文件
                </div>

                <!-- 标签筛选：与库页面同一个浮层、同一套判定（命中任一即可） -->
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
                    筛出 {{ visibleItems.length }} / {{ selected.mods.length }} 个
                  </span>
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

                <div v-if="!selected.mods.length" class="pane-empty">
                  这个清单还是空的。点右上角「添加 MOD」从当前库里挑几个。
                </div>
                <div v-else-if="!visibleItems.length" class="pane-empty">
                  没有符合标签筛选的条目。
                </div>
                <ul v-else class="items">
                  <li
                    v-for="v in visibleItems"
                    :key="v.item.file"
                    class="item"
                    :class="{ dragging: dragIndex === v.index, 'drop-target': dragOverIndex === v.index }"
                    draggable="true"
                    @dragstart="onItemDragStart(v.index)"
                    @dragover="onItemDragOver(v.index, $event)"
                    @dragend="dragIndex = null"
                    @drop="onItemDrop(v.index)"
                  >
                    <span class="rank">{{ v.index + 1 }}</span>
                    <div class="item-main">
                      <span class="item-title">{{ titleOf(v.item) }}</span>
                      <span class="item-file">{{ v.item.file }}</span>
                    </div>
                    <span v-if="v.item.workshopId" class="chip workshop">WORKSHOP</span>
                    <span v-if="isMissing(v.item)" class="chip missing" title="库里还没有这个 MOD">
                      未下载
                    </span>
                    <button class="icon-btn tiny" title="从清单移除" @click="removeItem(v.item)">
                      <Icon name="x" :size="14" />
                    </button>
                  </li>
                </ul>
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
                    加入清单（{{ picked.size }}）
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
                  v-for="mod in pickable"
                  :key="mod.fileName"
                  class="item pick-item"
                  :class="{ on: picked.has(mod.fileName) }"
                  @click="togglePick(mod.fileName)"
                >
                  <span class="checkbox" :class="{ on: picked.has(mod.fileName) }">
                    <Icon v-if="picked.has(mod.fileName)" name="check" :size="11" />
                  </span>
                  <div class="item-main">
                    <span class="item-title">{{ displayName(mod) }}</span>
                    <span class="item-file">{{ mod.fileName }}</span>
                  </div>
                  <span v-for="tag in activeTags(mod).slice(0, 2)" :key="tag" class="chip tag">
                    {{ labelOf(tag) }}
                  </span>
                  <span v-if="activeTags(mod).length > 2" class="chip tag">
                    +{{ activeTags(mod).length - 2 }}
                  </span>
                  <span v-if="mod.workshopId" class="chip workshop">WORKSHOP</span>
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
                <div class="qr" v-html="qrSvg" />
                <div class="share-info">
                  <p class="share-hint">用手机扫一扫，或把这串分享码发给朋友：</p>
                  <textarea class="code" readonly :value="shareCode" rows="5" />
                  <div class="share-actions">
                    <button class="btn btn-sm primary" @click="copyShareCode">复制分享码</button>
                    <span class="share-count">{{ selected?.mods.length }} 个 MOD</span>
                  </div>
                  <p class="share-note">
                    对方在「MOD 库 → 清单 → 导入分享码」里粘贴即可。<br />
                    分享码只包含文件名、标题和工坊 id，不包含 MOD 本体。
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
                <p class="share-hint">把朋友发来的分享码（以 SR1: 开头）粘进来：</p>
                <textarea
                  v-model="importCode"
                  class="code big"
                  rows="4"
                  placeholder="SR1:eyJuIjoi..."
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

.rail-new {
  display: flex;
  gap: 6px;
}

.rail-new .input {
  min-width: 0;
  flex: 1;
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
  display: flex;
  align-items: center;
  gap: 8px;
  padding: 8px 10px;
  border-radius: 9px;
  border: 1px solid var(--border);
  background: var(--bg-elev, var(--panel));
  cursor: grab;
}

.item.dragging {
  opacity: 0.45;
  cursor: grabbing;
}

.item.drop-target {
  border-color: var(--accent-line);
  box-shadow: 0 0 0 1px var(--accent-line) inset;
}

.rank {
  flex: 0 0 auto;
  width: 20px;
  height: 20px;
  display: flex;
  align-items: center;
  justify-content: center;
  border-radius: 6px;
  background: var(--accent-soft);
  color: var(--accent-text);
  font-size: 11px;
  font-weight: 600;
  user-select: none;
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
  margin-top: 10px;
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
