<script setup lang="ts">
import { computed, nextTick, onUnmounted, ref, watch } from "vue";
import { translateTag } from "@/tags";
import Icon from "./Icon.vue";

/**
 * 悬浮多选标签筛选。
 *
 * 面板用 Teleport 挂到 body 并按触发按钮的位置定位，
 * 这样不会被库列表那个 overflow 容器裁掉，也不会把页面顶出横向滚动条。
 */
const props = defineProps<{
  /** 全部标签（原始值，即 mods 里的英文 tag） */
  tags: string[];
  /** 当前选中的标签（原始值） */
  selected: string[];
  /** 每个标签对应的 mod 数量 */
  counts?: Record<string, number>;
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

const rows = computed(() => {
  const q = keyword.value.trim().toLowerCase();
  return props.tags
    .map((raw) => ({ raw, label: translateTag(raw, props.lang), count: props.counts?.[raw] ?? 0 }))
    .filter((row) => {
      if (!q) return true;
      return row.raw.toLowerCase().includes(q) || row.label.toLowerCase().includes(q);
    })
    .sort((a, b) => b.count - a.count || a.label.localeCompare(b.label, "zh-CN"));
});

const selectedCount = computed(() => props.selected.length);

/**
 * 界面字号用的是 `html { zoom }`（0.9~1.25）。此时 `getBoundingClientRect` 与
 * `position: fixed` 的 left/top 不在同一坐标系：fixed 的数值会被 zoom 再乘一次，
 * 直接把 rect.left 写进去，缩放越大面板偏得越远（125% 时右移 1/4 屏）。
 * 所以先按当前 zoom 折算回布局坐标；视口尺寸同理。
 */
function uiZoom(): number {
  const z = Number(getComputedStyle(document.documentElement).zoom);
  return Number.isFinite(z) && z > 0 ? z : 1;
}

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

function clearAll() {
  emit("update", []);
}

/** 把当前搜索结果一次性全选（已经选中的保持不动） */
function selectVisible() {
  const merged = new Set(props.selected);
  for (const row of rows.value) merged.add(row.raw);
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
          <button
            v-for="row in rows"
            :key="row.raw"
            class="tf-row"
            :class="{ picked: selected.includes(row.raw) }"
            @click="toggleTag(row.raw)"
          >
            <span class="tf-box">
              <Icon v-if="selected.includes(row.raw)" name="check" :size="11" />
            </span>
            <span class="tf-label">{{ row.label }}</span>
            <span v-if="lang === 'zh' && row.label !== row.raw" class="tf-raw">{{ row.raw }}</span>
            <span class="tf-num">{{ row.count }}</span>
          </button>
          <p v-if="!rows.length" class="tf-empty">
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
    </Teleport>
  </div>
</template>

<style scoped>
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
