<script setup lang="ts">
import { computed, ref, watch } from "vue";
import Icon from "@/components/Icon.vue";
import ModCard from "@/components/ModCard.vue";
import ModTable from "@/components/ModTable.vue";
import ModListsDialog from "@/components/ModListsDialog.vue";
import TagFilterPopover from "@/components/TagFilterPopover.vue";
import { useLibrary } from "@/composables/useLibrary";
import { usePrefs } from "@/composables/usePrefs";
import { useToast } from "@/composables/useToast";
import { ask } from "@/composables/useConfirm";
import { translateTag } from "@/tags";
import type { FilterKey, ModEntry } from "@/types";
import { formatBytes, formatRelative } from "@/utils";

const emit = defineEmits<{
  (e: "open-detail", mod: ModEntry): void;
  (e: "toggle", mod: ModEntry): void;
  (e: "create-library"): void;
}>();

const toast = useToast();

const {
  mods,
  visibleMods,
  query,
  filter,
  sort,
  scanning,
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
  isBusy,
  activeLibrary,
  isGameLibrary,
  tagFilter,
  allTags,
  tagLang,
  namePriority,
  saveUiPrefs,
  rename,
  reorder,
  saveOrder,
  deleteMod,
  setTagFilter,
} = useLibrary();

const { viewMode, viewModes, setViewMode } = usePrefs();
const showWarnings = ref(false);
/** MOD 清单弹窗（多套清单 + 二维码分享） */
const showLists = ref(false);

const filters = computed(() => [
  { key: "all" as FilterKey, label: "全部", count: mods.value.length },
  { key: "enabled" as FilterKey, label: "已启用", count: enabledCount.value },
  { key: "disabled" as FilterKey, label: "已禁用", count: disabledCount.value },
]);

const summary = computed(() => {
  if (firstLoad.value || scanning.value) return "正在扫描库目录…";
  const parts = [`共 ${mods.value.length} 个 Mod`, `占用 ${formatBytes(totalSize.value)}`];
  if (lastScan.value) {
    parts.push(`扫描耗时 ${lastScan.value.elapsedMs} ms`);
  }
  return parts.join(" · ");
});

const emptyTitle = computed(() =>
  query.value.trim() || tagFilter.value.length ? "没有匹配的 Mod" : "这个库里还没有 Mod",
);

const libraryPath = computed(() => activeLibrary.value?.path ?? "");

/** 优先级编辑模式 = 按加载顺序排序 + 表格视图（否则没有行可上下移动） */
const priorityMode = computed(() => sort.value === "priority" && viewMode.value === "list");

/** 标签 → 数量，给筛选浮层显示命中数 */
const tagCounts = computed<Record<string, number>>(() => {
  const map: Record<string, number> = {};
  for (const mod of mods.value) {
    for (const tag of mod.tags ?? []) map[tag] = (map[tag] ?? 0) + 1;
  }
  return map;
});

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

async function setNamePriority(value: "original" | "custom") {
  if (namePriority.value === value) return;
  await saveUiPrefs({ namePriority: value });
}

function editPriority() {
  sort.value = "priority";
  setViewMode("list");
  toast.info("上下箭头调整加载顺序，靠上的先加载");
}

/** 选中「按加载优先级」时自动切回表格，否则看不到顺序 */
watch(sort, (value) => {
  if (value === "priority" && viewMode.value !== "list") setViewMode("list");
});

async function moveMod(mod: ModEntry, delta: number) {
  // 没筛选时以「用户当前看到的顺序」为准做交换，这样第一次点箭头就先把
  // 整库顺序钉下来（否则后端会按自己的扫描顺序编号，行会莫名跳位）。
  const filtered =
    !!query.value.trim() || filter.value !== "all" || tagFilter.value.length > 0;
  const ordered = filtered
    ? mods.value.slice().sort(
        (a, b) =>
          (a.priorityRank ?? Number.MAX_SAFE_INTEGER) - (b.priorityRank ?? Number.MAX_SAFE_INTEGER),
      )
    : visibleMods.value.slice();
  const from = ordered.findIndex((m) => m.fileName === mod.fileName);
  const to = from + delta;
  if (from < 0 || to < 0 || to >= ordered.length) return;
  const [moved] = ordered.splice(from, 1);
  ordered.splice(to, 0, moved);
  await reorder(ordered.map((m) => m.fileName));
}

async function onRename(mod: ModEntry, title: string | null) {
  await rename(mod, title);
}

/** 有筛选时拖拽会打乱看不见的 MOD，直接禁用（箭头按钮仍然可用） */
const dragEnabled = computed(
  () => priorityMode.value && !query.value.trim() && filter.value === "all" && tagFilter.value.length === 0,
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
    await saveOrder(ordered.map((m) => m.fileName));
  } finally {
    savingOrder.value = false;
  }
}

/** 拖拽结果：表格给的已经是可见顺序，未筛选时它就是整库顺序 */
async function onReorder(order: string[]) {
  if (order.length !== mods.value.length) return;
  await reorder(order);
}

/** 删除 MOD：二次确认（确认框是自建的，window.confirm 在 WebView2 下不弹窗） */
async function onDelete(mod: ModEntry) {
  const ok = await ask({
    title: "删除这个 MOD？",
    message: (mod.customTitle ?? mod.workshopTitle ?? mod.title).trim() || mod.fileName,
    detail: "文件移入系统回收站（可找回），并取消启用、移出清单。",
    confirmText: "删除",
    danger: true,
  });
  if (ok) await deleteMod(mod);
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
        <p class="sub">{{ summary }}</p>
      </div>
      <div class="head-right">
        <button class="btn btn-ghost" :disabled="!activeLibrary" @click="openAddonsDir">
          <Icon name="folder" :size="15" />
          打开库目录
        </button>
        <button class="btn btn-primary" :disabled="!activeLibrary || scanning" @click="refresh()">
          <Icon name="refresh" :size="15" :class="{ spin: scanning }" />
          {{ scanning ? "扫描中…" : "重新扫描" }}
        </button>
      </div>
    </header>

    <!-- 一个库都没有 -->
    <div v-if="!activeLibrary" class="empty big card fade-up">
      <div class="empty-mark"><Icon name="layers" :size="30" /></div>
      <h2>还没有 MOD 库</h2>
      <p class="muted">
        可以新建一个自建库指向任意目录，也可以用「自动探测」把游戏自带的
        <code class="mono">left4dead2/addons</code> 注册成游戏库。
      </p>
      <div class="empty-actions">
        <button class="btn btn-primary" @click="emit('create-library')">
          <Icon name="plus" :size="15" />
          新建库
        </button>
        <button class="btn" @click="detectGame">
          <Icon name="crosshair" :size="15" />
          自动探测游戏
        </button>
      </div>
      <p class="hint faint">手动指定游戏目录请前往「设置 → 游戏目录」</p>
    </div>

    <template v-else>
      <div v-if="!location" class="banner">
        <Icon name="info" :size="14" />
        <span>还没有定位到游戏，自建库里的 mod 暂时无法安装进游戏。</span>
      </div>

      <div class="toolbar">
        <label class="search">
          <Icon name="search" :size="15" class="search-icon" />
          <input v-model="query" class="input search-input" :placeholder="searchHint" />
          <button v-if="query" class="clear" title="清空" @click="query = ''">
            <Icon name="x" :size="12" />
          </button>
        </label>

        <div class="segmented">
          <button
            v-for="item in filters"
            :key="item.key"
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
          :lang="tagLang"
          @update="setTagFilter"
        />

        <div class="name-prio" role="group" aria-label="排序使用的名称">
          <button
            class="np-btn"
            :class="{ active: namePriority === 'original' }"
            title="按工坊/插件里的原始名称排序"
            @click="setNamePriority('original')"
          >
            原文
          </button>
          <button
            class="np-btn"
            :class="{ active: namePriority === 'custom' }"
            title="按你自定义的名称排序"
            @click="setNamePriority('custom')"
          >
            自定义
          </button>
        </div>

        <select v-model="sort" class="input select" title="排序方式">
          <option value="default">默认排序</option>
          <option value="title">按名称</option>
          <option value="size">按体积</option>
          <option value="recent">按安装时间</option>
          <option value="priority">按加载优先级</option>
        </select>

        <button
          class="btn btn-sm prio-btn"
          :class="{ on: priorityMode }"
          :title="priorityMode ? '退出优先级编辑' : '编辑 MOD 加载优先级'"
          @click="priorityMode ? (sort = 'default') : editPriority()"
        >
          <Icon name="arrowUp" :size="13" />
          加载顺序
        </button>

        <button class="btn btn-sm" title="MOD 清单：把常一起用的 MOD 归到一块，可分享" @click="showLists = true">
          <Icon name="list" :size="13" />
          清单
        </button>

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
          调整加载顺序：靠上的先加载{{ isGameLibrary ? "，会同步写入 addonlist.txt" : "，仅影响安装到游戏时的顺序" }}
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
      <div v-else-if="visibleMods.length" :class="{ dim: scanning }">
        <ModTable
          v-if="viewMode === 'list'"
          :mods="visibleMods"
          :priority-mode="priorityMode"
          :drag-enabled="dragEnabled"
          :tag-lang="tagLang"
          @open="emit('open-detail', $event)"
          @toggle="emit('toggle', $event)"
          @rename="onRename"
          @move="moveMod"
          @reorder="onReorder"
          @delete="onDelete"
        />
        <div v-else class="grid" :class="{ sm: viewMode === 'thumb' }">
          <ModCard
            v-for="mod in visibleMods"
            :key="mod.fileName"
            :mod="mod"
            :size="viewMode === 'thumb' ? 'sm' : 'md'"
            :busy="isBusy(mod.fileName)"
            @toggle="emit('toggle', mod)"
            @open="emit('open-detail', mod)"
            @delete="onDelete(mod)"
          />
        </div>
      </div>

      <!-- 空列表 -->
      <div v-else class="empty card fade-up">
        <div class="empty-mark subtle"><Icon name="box" :size="26" /></div>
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

      <footer class="foot faint">
        <span class="ellipsis">库目录：{{ libraryPath }}</span>
        <span v-if="lastScan">上次扫描 {{ formatRelative(lastScan.scannedAt) }}</span>
      </footer>
    </template>

    <ModListsDialog
      v-if="showLists"
      :library-id="activeLibrary?.id ?? null"
      :library-name="activeLibrary?.name ?? '当前库'"
      :mods="mods"
      @close="showLists = false"
    />
  </section>
</template>

<style scoped>
.view {
  height: 100%;
  overflow-y: auto;
  padding: 22px 26px 26px;
  display: flex;
  flex-direction: column;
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
  display: flex;
  gap: 2px;
  padding: 3px;
  background: var(--fill);
  border: 1px solid var(--border);
  border-radius: 9px;
  flex: 0 0 auto;
}

.seg {
  height: 24px;
  padding: 0 9px;
  border-radius: 6px;
  font-size: 12px;
  color: var(--text-2);
  display: inline-flex;
  align-items: center;
  gap: 5px;
  transition: background 0.15s, color 0.15s;
}

.seg:hover {
  color: var(--text);
}

.seg.active {
  background: var(--seg-active-bg);
  color: var(--text);
  box-shadow: var(--shadow-sm), inset 0 0 0 1px var(--border);
}

.seg-count {
  font-size: 10.5px;
  color: var(--text-3);
}

.seg.active .seg-count {
  color: var(--accent-text);
}

/* 原文 / 自定义 名称优先 */
.name-prio {
  display: flex;
  gap: 2px;
  padding: 3px;
  border-radius: 9px;
  background: var(--fill);
  border: 1px solid var(--border);
  flex: 0 0 auto;
}

.np-btn {
  height: 24px;
  padding: 0 8px;
  border-radius: 6px;
  font-size: 11.5px;
  color: var(--text-3);
  transition: background 0.15s, color 0.15s;
}

.np-btn:hover {
  color: var(--text);
}

.np-btn.active {
  color: var(--accent-text);
  background: var(--seg-active-bg);
  box-shadow: var(--shadow-sm), inset 0 0 0 1px var(--border);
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

.view-switch {
  display: flex;
  gap: 2px;
  padding: 3px;
  background: var(--fill);
  border: 1px solid var(--border);
  border-radius: 9px;
  flex: 0 0 auto;
  margin-left: auto;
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

/* 自绘提示：右对齐到按钮自身的右边缘，最右边那个也不会被窗口切掉 */
.view-btn::after {
  content: attr(data-tip);
  position: absolute;
  top: calc(100% + 7px);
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
  transform: translateY(-3px);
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

.foot {
  margin-top: auto;
  padding-top: 18px;
  display: flex;
  justify-content: space-between;
  gap: 12px;
  flex-wrap: wrap;
  font-size: 10.5px;
}

.spin {
  animation: spin 0.9s linear infinite;
}
</style>
