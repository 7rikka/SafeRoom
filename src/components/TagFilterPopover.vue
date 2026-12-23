<script setup lang="ts">
import { computed, nextTick, onUnmounted, ref, watch } from "vue";
import { TAG_CATEGORIES, TAG_ZH, categoryKeyOf, translateTag } from "@/tags";
import { uiZoom } from "@/utils";
import Icon from "./Icon.vue";

/**
 * 悬浮多选标签筛选。
 *
 * 面板用 Teleport 挂到 body 并按触发按钮的位置定位，
 * 这样不会被库列表那个 overflow 容器裁掉，也不会把页面顶出横向滚动条。
 *
 * 标签按「分类」分层显示：分类头（可折叠、带合计命中数）+ 分类下的具体标签。
 * 分类是由 `src/tags.ts` 的分类表按中文名归的，工坊 tag 和内容 tag 同一套归类。
 */
const props = defineProps<{
  /** 全部标签（原始值，即 mods 里的英文 tag） */
  tags: string[];
  /** 当前选中的标签（原始值） */
  selected: string[];
  /** 每个标签对应的 mod 数量 */
  counts?: Record<string, number>;
  /**
   * 给一组标签返回「命中任一即可」的 mod 数量（分类头上的合计）。
   * 不传就不显示合计数——各标签的数量相加会重复计数，是错的。
   */
  countOf?: (tags: string[]) => number;
  lang: "zh" | "en";
  /**
   * 浮层层级。默认 50；放进模态对话框里时要压过遮罩（弹窗一般是 70），
   * 否则面板会被遮罩盖住——它被 Teleport 到 body，不在弹窗的堆叠上下文里。
   */
  zIndex?: number;
}>();

const emit = defineEmits<{ (e: "update", tags: string[]): void }>();

const open = ref(false);
const keyword = ref("");
const trigger = ref<HTMLElement | null>(null);
const panel = ref<HTMLElement | null>(null);
const pos = ref({ top: 0, left: 0 });
const PANEL_W = 296;

/** 一行标签 */
interface TagRow {
  raw: string;
  /** 当前语言的显示名 */
  label: string;
  /** 中文名（归类用，也用来做搜索匹配） */
  zh: string;
  /** 显示名已去掉 `武器 · ` 前缀（不再额外显示原始标签） */
  bare: boolean;
  count: number;
}

/** 中文名 → 工坊英文标签名（如 `冲锋枪` → `SMG`），没有对应就原样返回 */
function enNameForZh(zh: string): string {
  const hit = Object.entries(TAG_ZH).find(([, v]) => v === zh);
  return hit ? hit[0] : zh;
}

/** 精细标签的类别前缀（`人物 · 教练` 的 `人物`） */
const SUBJECT_PREFIXES = ["武器", "人物", "特感", "物品"];

/** `人物 · 教练` → `教练`；不是精细标签就返回 null */
function subjectNameOf(zh: string): string | null {
  const at = zh.indexOf(" · ");
  if (at <= 0) return null;
  return SUBJECT_PREFIXES.includes(zh.slice(0, at)) ? zh.slice(at + 3) : null;
}

/** 一个分类 */
interface TagGroup {
  key: string;
  label: string;
  rows: TagRow[];
}

const groups = computed<TagGroup[]>(() => {
  const q = keyword.value.trim().toLowerCase();
  const buckets = new Map<string, TagRow[]>();
  for (const raw of props.tags) {
    const zh = translateTag(raw, "zh");
    const key = categoryKeyOf(zh);
    // 精细标签（`武器 · AK-47` / `人物 · 教练` / `特感 · Charger` / `物品 · 医疗包`）：
    // 分类头已经说明是哪一类，再带一遍「武器 · 」前缀是多余的，只显示名字。
    const bare = subjectNameOf(zh);
    const label =
      bare !== null
        ? props.lang === "zh"
          ? bare
          : enNameForZh(bare)
        : translateTag(raw, props.lang);
    let list = buckets.get(key);
    if (!list) {
      list = [];
      buckets.set(key, list);
    }
    list.push({
      raw,
      label,
      zh,
      bare: bare !== null,
      count: props.counts?.[raw] ?? 0,
    });
  }

  const out: TagGroup[] = [];
  for (const cat of TAG_CATEGORIES) {
    const rows = buckets.get(cat.key);
    if (!rows || !rows.length) continue;
    rows.sort((a, b) => b.count - a.count || a.label.localeCompare(b.label, "zh-CN"));
    // 搜到分类名就整组显示；否则只留命中的标签
    const hitGroup =
      !!q && (cat.zh.toLowerCase().includes(q) || cat.en.toLowerCase().includes(q));
    const matched = q
      ? rows.filter(
          (r) =>
            r.raw.toLowerCase().includes(q) ||
            r.label.toLowerCase().includes(q) ||
            r.zh.toLowerCase().includes(q),
        )
      : rows;
    if (q && !hitGroup && !matched.length) continue;
    out.push({
      key: cat.key,
      label: props.lang === "en" ? cat.en : cat.zh,
      rows: hitGroup ? rows : matched,
    });
  }
  return out;
});

/** 标签太多的分类默认收起（找东西时先看大类，点开再看细的） */
const DEFAULT_EXPAND_LIMIT = 6;

const searching = computed(() => keyword.value.trim().length > 0);
/** 用户手动收起的分类 */
const collapsed = ref<Set<string>>(new Set());
/** 用户手动展开的分类（覆盖默认收起） */
const expanded = ref<Set<string>>(new Set());

function isCollapsed(group: TagGroup): boolean {
  if (searching.value) return false;
  if (collapsed.value.has(group.key)) return true;
  if (expanded.value.has(group.key)) return false;
  return group.rows.length > DEFAULT_EXPAND_LIMIT;
}

function toggleCollapsed(group: TagGroup) {
  const nextCollapsed = new Set(collapsed.value);
  const nextExpanded = new Set(expanded.value);
  if (isCollapsed(group)) {
    nextCollapsed.delete(group.key);
    nextExpanded.add(group.key);
  } else {
    nextCollapsed.add(group.key);
    nextExpanded.delete(group.key);
  }
  collapsed.value = nextCollapsed;
  expanded.value = nextExpanded;
}

/** 分类下已选了几个 */
function groupState(group: TagGroup) {
  let picked = 0;
  for (const row of group.rows) {
    if (props.selected.includes(row.raw)) picked += 1;
  }
  return {
    picked,
    all: picked > 0 && picked === group.rows.length,
    mixed: picked > 0 && picked < group.rows.length,
  };
}

/** 分类头右侧的合计命中数（命中任一标签即可） */
function groupCount(group: TagGroup): number | null {
  if (!props.countOf) return null;
  return props.countOf(group.rows.map((r) => r.raw));
}

const selectedCount = computed(() => props.selected.length);

function place() {
  const rect = trigger.value?.getBoundingClientRect();
  if (!rect) return;
  const zoom = uiZoom();
  const vw = window.innerWidth / zoom;
  const vh = window.innerHeight / zoom;
  const maxLeft = Math.max(8, vw - PANEL_W - 12);
  pos.value = {
    top: Math.min((rect.bottom + 8) / zoom, Math.max(8, vh - 380)),
    left: Math.min(rect.left / zoom, maxLeft),
  };
}

async function togglePanel() {
  open.value = !open.value;
  if (open.value) {
    place();
    await nextTick();
    window.addEventListener("mousedown", onOutside, true);
    window.addEventListener("keydown", onKey, true);
    window.addEventListener("scroll", onScroll, true);
  } else {
    detach();
  }
}

function detach() {
  window.removeEventListener("mousedown", onOutside, true);
  window.removeEventListener("keydown", onKey, true);
  window.removeEventListener("scroll", onScroll, true);
}

function close() {
  open.value = false;
  detach();
}

function onOutside(event: MouseEvent) {
  const target = event.target as Node | null;
  if (!target) return;
  if (trigger.value?.contains(target) || panel.value?.contains(target)) return;
  close();
}

function onKey(event: KeyboardEvent) {
  if (event.key !== "Escape") return;
  // 这里注册的是 window 的**捕获**阶段监听，比弹窗的冒泡监听先跑；
  // 不掐掉的话，在弹窗里按 Esc 会同时关面板 + 关弹窗上一步（一次退两级）。
  event.stopPropagation();
  close();
}

/** 点面板内部滚动不该关闭；页面整体滚动时位置会飘，直接收起 */
function onScroll(event: Event) {
  const target = event.target as Node | null;
  if (panel.value && target instanceof Node && panel.value.contains(target)) return;
  close();
}

/** 只改面板位置，不重开 */
function reposition() {
  if (!open.value) return;
  place();
}

watch(() => props.selected.length, reposition);

function toggleTag(raw: string) {
  const next = props.selected.includes(raw)
    ? props.selected.filter((t) => t !== raw)
    : [...props.selected, raw];
  emit("update", next);
}

/** 分类头上的勾选框：全选/全不选这一类 */
function toggleGroup(group: TagGroup) {
  const next = new Set(props.selected);
  const allPicked = group.rows.every((r) => next.has(r.raw));
  if (allPicked) {
    for (const row of group.rows) next.delete(row.raw);
  } else {
    for (const row of group.rows) next.add(row.raw);
  }
  emit("update", [...next]);
}

function clearAll() {
  emit("update", []);
}

/** 把当前搜索结果一次性全选（已经选中的保持不动） */
function selectVisible() {
  const merged = new Set(props.selected);
  for (const group of groups.value) {
    for (const row of group.rows) merged.add(row.raw);
  }
  emit("update", [...merged]);
}

onUnmounted(detach);
</script>

<template>
  <div ref="trigger" class="tf">
    <button
      class="tf-btn"
      :class="{ on: selectedCount > 0, open }"
      :aria-expanded="open"
      title="按标签筛选（可多选）"
      @click="togglePanel()"
    >
      <Icon name="filter" :size="14" />
      <span>标签</span>
      <span v-if="selectedCount" class="tf-count">{{ selectedCount }}</span>
    </button>

    <Teleport to="body">
      <Transition name="pop">
      <div
        v-if="open"
        ref="panel"
        class="tf-panel"
        :style="{
          top: `${pos.top}px`,
          left: `${pos.left}px`,
          width: `${PANEL_W}px`,
          zIndex: zIndex ?? 50,
        }"
        role="dialog"
        aria-label="标签筛选"
      >
        <div class="tf-head">
          <label class="tf-search">
            <Icon name="search" :size="13" />
            <input v-model="keyword" placeholder="搜索标签…" spellcheck="false" autofocus />
            <button v-if="keyword" class="tf-clear" title="清空" @click="keyword = ''">
              <Icon name="x" :size="11" />
            </button>
          </label>
        </div>

        <div class="tf-body">
          <section v-for="group in groups" :key="group.key" class="tf-group">
            <div class="tf-ghead">
              <button
                class="tf-caret"
                :class="{ open: !isCollapsed(group) }"
                :title="isCollapsed(group) ? '展开' : '收起'"
                @click="toggleCollapsed(group)"
              >
                <Icon name="chevronRight" :size="12" />
              </button>
              <button
                class="tf-box tf-gbox"
                :class="{ mixed: groupState(group).mixed, on: groupState(group).all }"
                :title="groupState(group).all ? '取消这一类' : '全选这一类'"
                @click="toggleGroup(group)"
              >
                <Icon v-if="groupState(group).all" name="check" :size="11" />
                <Icon v-else-if="groupState(group).mixed" name="minus" :size="11" />
              </button>
              <button class="tf-glabel" @click="toggleCollapsed(group)">
                {{ group.label }}
              </button>
              <span v-if="groupState(group).picked" class="tf-picked">
                {{ groupState(group).picked }}/{{ group.rows.length }}
              </span>
              <span v-if="groupCount(group) !== null" class="tf-num tf-gnum">
                {{ groupCount(group) }}
              </span>
            </div>

            <div v-show="!isCollapsed(group)" class="tf-gbody">
              <button
                v-for="row in group.rows"
                :key="row.raw"
                class="tf-row tf-child"
                :class="{ picked: selected.includes(row.raw) }"
                @click="toggleTag(row.raw)"
              >
                <span class="tf-box">
                  <Icon v-if="selected.includes(row.raw)" name="check" :size="11" />
                </span>
                <span class="tf-label">{{ row.label }}</span>
                <span v-if="lang === 'zh' && !row.bare && row.label !== row.raw" class="tf-raw">
                  {{ row.raw }}
                </span>
                <span class="tf-num">{{ row.count }}</span>
              </button>
            </div>
          </section>

          <p v-if="!groups.length" class="tf-empty">
            {{ tags.length ? "没有匹配的标签" : "这个库里还没有标签" }}
          </p>
        </div>

        <div class="tf-foot">
          <span class="tf-hint">
            {{ selectedCount ? `已选 ${selectedCount} 个 · 命中任一即可` : "未筛选" }}
          </span>
          <button class="tf-link" @click="selectVisible()">全选结果</button>
          <button class="tf-link" :disabled="!selectedCount" @click="clearAll()">清空</button>
        </div>
      </div>
      </Transition>
    </Teleport>
  </div>
</template>

<style scoped>
/* 弹出层：和右键菜单同一套参数（110ms 淡入 + 上浮 3px），两处手感一致 */
.pop-enter-active {
  transition: opacity 0.11s ease, transform 0.11s ease;
}
.pop-leave-active {
  transition: opacity 0.09s ease, transform 0.09s ease;
}
.pop-enter-from,
.pop-leave-to {
  opacity: 0;
  transform: translateY(-3px);
}

@media (prefers-reduced-motion: reduce) {
  .pop-enter-active,
  .pop-leave-active {
    transition-duration: 0.01ms;
  }
}

.tf {
  flex: 0 0 auto;
}

.tf-btn {
  display: inline-flex;
  align-items: center;
  gap: 5px;
  height: 30px;
  padding: 0 10px;
  border-radius: 8px;
  border: 1px solid var(--border);
  background: var(--input-bg);
  color: var(--text-2);
  font-size: 12px;
  transition: border-color 0.15s, color 0.15s, background 0.15s;
}

.tf-btn:hover {
  color: var(--text);
  border-color: var(--border-strong);
}

.tf-btn.on {
  color: var(--accent-text);
  background: var(--accent-soft);
  border-color: var(--accent-line);
}

.tf-btn.open {
  box-shadow: 0 0 0 2px var(--accent-ring);
}

.tf-count {
  min-width: 16px;
  height: 16px;
  padding: 0 4px;
  border-radius: 999px;
  font-size: 10px;
  font-weight: 600;
  display: inline-grid;
  place-items: center;
  color: #fff;
  background: var(--accent);
}
</style>

<style>
/* Teleport 出去的节点不在 scoped 作用域里，样式必须放全局 */
.tf-panel {
  position: fixed;
  z-index: 50;
  display: flex;
  flex-direction: column;
  max-height: 340px;
  border-radius: 11px;
  border: 1px solid var(--border-strong);
  background: var(--panel);
  box-shadow: var(--shadow-lg);
  overflow: hidden;
  animation: tf-in 0.14s ease both;
}

@keyframes tf-in {
  from {
    opacity: 0;
    transform: translateY(-4px);
  }
}

.tf-head {
  padding: 9px;
  border-bottom: 1px solid var(--border);
}

.tf-search {
  display: flex;
  align-items: center;
  gap: 6px;
  height: 28px;
  padding: 0 8px;
  border-radius: 7px;
  background: var(--input-bg);
  border: 1px solid var(--border);
  color: var(--text-3);
}

.tf-search input {
  flex: 1;
  min-width: 0;
  border: none;
  background: transparent;
  color: var(--text);
  font-size: 12px;
  outline: none;
}

.tf-search input::placeholder {
  color: var(--text-3);
}

.tf-clear {
  display: grid;
  place-items: center;
  color: var(--text-3);
}

.tf-clear:hover {
  color: var(--text);
}

.tf-body {
  flex: 1;
  overflow-y: auto;
  padding: 5px;
}

/* ---- 分类头 ---- */
.tf-ghead {
  display: flex;
  align-items: center;
  gap: 5px;
  height: 26px;
  padding: 0 6px 0 2px;
  border-radius: 6px;
  color: var(--text);
}

.tf-ghead:hover {
  background: var(--hover);
}

.tf-caret {
  flex: 0 0 auto;
  display: grid;
  place-items: center;
  width: 16px;
  height: 16px;
  color: var(--text-3);
  transition: transform 0.15s ease;
}

.tf-caret:hover {
  color: var(--text);
}

.tf-caret.open {
  transform: rotate(90deg);
}

.tf-gbox {
  width: 13px;
  height: 13px;
  border-radius: 3px;
}

.tf-gbox.on {
  background: var(--accent);
  border-color: var(--accent);
}

.tf-gbox.mixed {
  background: var(--accent-soft);
  border-color: var(--accent-line);
  color: var(--accent-text);
}

.tf-glabel {
  flex: 1 1 auto;
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  text-align: left;
  font-size: 12px;
  font-weight: 600;
  color: var(--text);
}

.tf-picked {
  flex: 0 0 auto;
  font-size: 10px;
  color: var(--accent-text);
  font-variant-numeric: tabular-nums;
}

.tf-gnum {
  min-width: 26px;
  text-align: right;
}

/* ---- 分类下的标签 ---- */
.tf-gbody {
  margin-left: 10px;
  padding-left: 8px;
  border-left: 1px solid var(--border);
}

.tf-row {
  display: flex;
  align-items: center;
  gap: 7px;
  width: 100%;
  padding: 5px 7px;
  border-radius: 6px;
  color: var(--text-2);
  font-size: 12px;
  text-align: left;
}

.tf-row:hover {
  background: var(--hover);
  color: var(--text);
}

.tf-row.picked {
  color: var(--accent-text);
  background: var(--accent-soft);
}

.tf-box {
  flex: 0 0 auto;
  width: 14px;
  height: 14px;
  border-radius: 4px;
  border: 1px solid var(--border-strong);
  background: var(--panel-2);
  display: grid;
  place-items: center;
  color: #fff;
}

.tf-row.picked .tf-box {
  background: var(--accent);
  border-color: var(--accent);
}

.tf-label {
  flex: 1 1 auto;
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.tf-raw {
  flex: 0 0 auto;
  font-size: 10px;
  color: var(--text-3);
  opacity: 0.8;
}

.tf-num {
  flex: 0 0 auto;
  font-size: 10.5px;
  color: var(--text-3);
  font-variant-numeric: tabular-nums;
}

.tf-empty {
  padding: 18px 10px;
  text-align: center;
  font-size: 11.5px;
  color: var(--text-3);
}

.tf-foot {
  display: flex;
  align-items: center;
  gap: 8px;
  padding: 7px 10px;
  border-top: 1px solid var(--border);
  background: var(--panel-2);
}

.tf-hint {
  flex: 1;
  min-width: 0;
  font-size: 10.5px;
  color: var(--text-3);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.tf-link {
  font-size: 11.5px;
  color: var(--accent-text);
}

.tf-link:disabled {
  color: var(--text-3);
  cursor: default;
}

.tf-link:hover:not(:disabled) {
  text-decoration: underline;
}
</style>
