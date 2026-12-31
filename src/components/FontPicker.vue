<script setup lang="ts">
/**
 * 界面字体选择器：默认字体 + 系统已安装字体 + 导入的外部字体文件。
 *
 * - 系统字体列表由 Rust 侧 DirectWrite 枚举（中文名优先），但**默认不拉取**：
 *   枚举本身要加载整套字体集合，拉回来之后每一项还要用各自的字体做预览（字体整形很贵），
 *   只是进设置页看看没必要付这个开销，所以列表里只放一个「加载」按钮，点了才读；
 * - 每项按自己的字体渲染（「所见即所得」），所以一眼就能看出哪个好看；
 * - 导入的字体是本机配置目录里的少数几个文件，开销很小，仍然进页面就列出来，
 *   排在系统字体前面，可单独移除；
 *
 * 列表是虚拟滚动的：系统字体有两百多项，每项又用各自不同的字体渲染，
 * 全部挂进 DOM 的话，字号缩放（`html { zoom }`）一变就要把这些文字全部重新整形，
 * 光这一块就占掉几百毫秒（实测）。所以只渲染滚动窗口里的十几项，
 * 用绝对定位的槽位撑出总高度。
 */
import { computed, onBeforeUnmount, onMounted, reactive, ref, watch } from "vue";
import { api, pickFile, toMessage } from "@/api";
import Icon from "@/components/Icon.vue";
import {
  DEFAULT_FONT_STACK,
  fontChoice,
  loadCustomFace,
  quoteFamily,
  setFont,
  unloadCustomFace,
  type FontChoice,
} from "@/composables/useFont";
import { useToast } from "@/composables/useToast";
import type { CustomFont } from "@/types";

const toast = useToast();

const systemFonts = ref<string[]>([]);
const customFonts = ref<CustomFont[]>([]);
/** 系统字体是否已经点过「加载」并读取成功 */
const systemLoaded = ref(false);
const loading = ref(false);
const loadError = ref("");
const query = ref("");
const importing = ref(false);
const removing = ref("");
/** 已导入字体注册成 FontFace 后的临时族名：列表里用它们自己的样子预览 */
const previewFamilies = reactive<Record<string, string>>({});
let alive = true;

const keyword = computed(() => query.value.trim().toLowerCase());

const shownCustom = computed(() => {
  const q = keyword.value;
  return q
    ? customFonts.value.filter(
        (f) => f.label.toLowerCase().includes(q) || f.file.toLowerCase().includes(q),
      )
    : customFonts.value;
});

const shownSystem = computed(() => {
  const q = keyword.value;
  return q ? systemFonts.value.filter((name) => name.toLowerCase().includes(q)) : systemFonts.value;
});

const isDefault = computed(() => fontChoice.value.kind === "default");

function isActive(next: FontChoice): boolean {
  const cur = fontChoice.value;
  if (cur.kind !== next.kind) return false;
  if (cur.kind === "system" && next.kind === "system") return cur.family === next.family;
  if (cur.kind === "custom" && next.kind === "custom") return cur.file === next.file;
  return true;
}

/** 预览条右边显示当前选中的是谁 */
const currentLabel = computed(() => {
  const cur = fontChoice.value;
  if (cur.kind === "system") return cur.family;
  if (cur.kind === "custom") return cur.label;
  return "默认字体";
});

/** 列表项按字体自己的样子显示：缺的中文 / 符号继续退到默认栈，别变豆腐块 */
function fontStyle(family: string) {
  return { fontFamily: `${quoteFamily(family)}, ${DEFAULT_FONT_STACK}` };
}

function customStyle(file: string) {
  const family = previewFamilies[file];
  return family ? fontStyle(family) : undefined;
}

function formatSize(bytes: number): string {
  if (bytes >= 1024 * 1024) return `${(bytes / 1024 / 1024).toFixed(1)} MB`;
  return `${Math.max(1, Math.round(bytes / 1024))} KB`;
}

/* ---------- 虚拟列表 ---------- */

/** 行高（px）：普通字体项 34 高 + 2 间距；分组标题矮一点；提示行和项差不多高 */
const ROW_ITEM = 36;
const ROW_GROUP = 28;
const ROW_NOTE = 40;
/** 可视区上下各多渲染一点，滚轮快滚时不至于看到空白 */
const OVERSCAN = 120;

type Row =
  | { kind: "default"; key: string; top: number; h: number }
  | { kind: "group"; key: string; label: string; top: number; h: number }
  | { kind: "custom"; key: string; font: CustomFont; top: number; h: number }
  | { kind: "system"; key: string; name: string; top: number; h: number }
  | { kind: "note"; key: string; text: string; spin?: boolean; top: number; h: number }
  | { kind: "prompt"; key: string; text: string; action: string; top: number; h: number };

const listEl = ref<HTMLDivElement | null>(null);
const scrollTop = ref(0);
const viewH = ref(292);
let resizeObs: ResizeObserver | null = null;

function onScroll() {
  if (listEl.value) scrollTop.value = listEl.value.scrollTop;
}

/** 把这几块（默认项 / 已导入 / 系统）摊平成一维行，每行记好 top 与高度 */
const virtualList = computed(() => {
  const rows: Row[] = [];
  let y = 0;
  rows.push({ kind: "default", key: "default", top: y, h: ROW_ITEM });
  y += ROW_ITEM;

  if (shownCustom.value.length) {
    rows.push({ kind: "group", key: "g:custom", label: "已导入", top: y, h: ROW_GROUP });
    y += ROW_GROUP;
    for (const f of shownCustom.value) {
      rows.push({ kind: "custom", key: `c:${f.file}`, font: f, top: y, h: ROW_ITEM });
      y += ROW_ITEM;
    }
  }

  const sysLabel = systemLoaded.value ? `系统已安装（${shownSystem.value.length}）` : "系统已安装";
  rows.push({ kind: "group", key: "g:system", label: sysLabel, top: y, h: ROW_GROUP });
  y += ROW_GROUP;

  if (!systemLoaded.value && !loading.value) {
    // 未点「加载」之前只占一行：说明 + 加载按钮（失败时同一个按钮变成「重试」）
    rows.push({
      kind: "prompt",
      key: "p:system",
      text: loadError.value
        ? `读取系统字体失败：${loadError.value}`
        : keyword.value
          ? "搜索系统字体前需要先加载列表"
          : "系统字体列表尚未加载",
      action: loadError.value ? "重试" : "加载",
      top: y,
      h: ROW_NOTE,
    });
  } else if (loading.value) {
    rows.push({ kind: "note", key: "n:loading", text: "正在读取系统字体…", spin: true, top: y, h: ROW_NOTE });
  } else if (!shownSystem.value.length) {
    rows.push({
      kind: "note",
      key: "n:empty",
      text: keyword.value ? `没有找到匹配「${query.value}」的字体` : "没有读取到系统字体",
      top: y,
      h: ROW_NOTE,
    });
  }
  for (const name of shownSystem.value) {
    rows.push({ kind: "system", key: `s:${name}`, name, top: y, h: ROW_ITEM });
    y += ROW_ITEM;
  }
  return { rows, total: y };
});

const visibleRows = computed(() => {
  const { rows } = virtualList.value;
  const top = scrollTop.value - OVERSCAN;
  const bottom = scrollTop.value + viewH.value + OVERSCAN;
  const out: Row[] = [];
  for (const r of rows) {
    if (r.top + r.h <= top) continue;
    if (r.top >= bottom) break;
    out.push(r);
  }
  return out;
});

/** 搜索词一变就回到列表顶部，免得停在一个和当前结果毫无关系的位置 */
watch(keyword, () => {
  scrollTop.value = 0;
  if (listEl.value) listEl.value.scrollTop = 0;
});

/** 列表变短（搜索、移除字体）后把滚动位置夹回合法范围 */
watch(
  () => virtualList.value.total,
  (total) => {
    const el = listEl.value;
    if (!el) return;
    const max = Math.max(0, total - el.clientHeight);
    if (el.scrollTop > max) {
      el.scrollTop = max;
      scrollTop.value = max;
    }
  },
);

/* ---------- 数据 ---------- */

async function previewCustom(file: string) {
  try {
    const family = await loadCustomFace(file);
    if (alive) previewFamilies[file] = family;
  } catch {
    /* 预览加载不出来就退回默认字体显示名字，不影响选择 */
  }
}

async function loadCustomList() {
  try {
    const list = await api.listCustomFonts();
    if (!alive) return;
    customFonts.value = list;
    for (const f of list) {
      if (!previewFamilies[f.file]) void previewCustom(f.file);
    }
  } catch {
    if (alive) customFonts.value = [];
  }
}

/**
 * 点「加载」才去枚举系统字体（DirectWrite 走一遍字体集合，耗时且吃内存）。
 * 读成功后不再重复拉；失败时保留错误文案，按钮变「重试」。
 */
async function loadSystemFonts() {
  if (loading.value) return;
  loading.value = true;
  loadError.value = "";
  try {
    const system = await api.listSystemFonts();
    if (!alive) return;
    systemFonts.value = system;
    systemLoaded.value = true;
  } catch (err) {
    if (alive) loadError.value = toMessage(err);
  } finally {
    if (alive) loading.value = false;
  }
}

onMounted(async () => {
  // 列表高度：内容不满 max-height 时是实际高度，用 ResizeObserver 跟着数据 / 缩放更新
  if (listEl.value) {
    viewH.value = listEl.value.clientHeight || 292;
    resizeObs = new ResizeObserver(() => {
      if (listEl.value) viewH.value = listEl.value.clientHeight || 292;
    });
    resizeObs.observe(listEl.value);
  }

  // 只读导入字体（本地配置目录里通常就几个文件）；系统字体等用户点「加载」
  await loadCustomList();
});

onBeforeUnmount(() => {
  alive = false;
  resizeObs?.disconnect();
  resizeObs = null;
});

async function pick(next: FontChoice) {
  await setFont(next);
}

async function importFont() {
  if (importing.value) return;
  importing.value = true;
  try {
    const picked = await pickFile("选择字体文件", [
      { name: "字体文件 (ttf / otf / woff / woff2)", extensions: ["ttf", "otf", "woff", "woff2"] },
    ]);
    if (!picked) return;
    const entry = await api.importCustomFont(picked);
    await loadCustomList();
    await setFont({ kind: "custom", file: entry.file, label: entry.label });
    toast.success(`已导入并应用字体「${entry.label}」`);
  } catch (err) {
    toast.error(`导入字体失败：${toMessage(err)}`);
  } finally {
    importing.value = false;
  }
}

async function removeCustom(entry: CustomFont) {
  if (removing.value) return;
  removing.value = entry.file;
  try {
    await api.removeCustomFont(entry.file);
    customFonts.value = customFonts.value.filter((f) => f.file !== entry.file);
    delete previewFamilies[entry.file];
    // 正在用这份字体就退回默认，别让界面挂着一个已经删掉的文件
    if (fontChoice.value.kind === "custom" && fontChoice.value.file === entry.file) {
      await setFont({ kind: "default" });
    }
    unloadCustomFace(entry.file);
    toast.success(`已移除字体「${entry.label}」`);
  } catch (err) {
    toast.error(`移除字体失败：${toMessage(err)}`);
  } finally {
    removing.value = "";
  }
}
</script>

<template>
  <div class="font-picker">
    <!-- 预览条：文字继承 body 的 --font，就是当前生效的那份字体 -->
    <div class="fp-preview">
      <span class="fp-sample">安全屋 SafeRoom · 字体预览 Aa 0123</span>
      <span class="fp-current" :title="currentLabel">{{ currentLabel }}</span>
    </div>

    <div class="fp-tools">
      <div class="fp-search">
        <Icon name="search" :size="13" />
        <input
          v-model="query"
          type="text"
          placeholder="搜索系统字体或已导入字体"
          spellcheck="false"
          autocomplete="off"
        />
        <button v-if="query" type="button" class="fp-clear" title="清空搜索" @click="query = ''">
          <Icon name="x" :size="12" />
        </button>
      </div>
      <button
        type="button"
        class="fp-import"
        :disabled="importing"
        title="从磁盘选一个字体文件导入（ttf / otf / woff / woff2）"
        @click="importFont"
      >
        <Icon :name="importing ? 'refresh' : 'import'" :size="13" :class="{ spin: importing }" />
        {{ importing ? "正在导入…" : "导入字体文件…" }}
      </button>
    </div>

    <div
      ref="listEl"
      class="fp-list"
      role="listbox"
      aria-label="界面字体"
      @scroll.passive="onScroll"
    >
      <div class="fp-spacer" :style="{ height: virtualList.total + 'px' }">
        <div
          v-for="e in visibleRows"
          :key="e.key"
          class="fp-slot"
          :style="{ top: e.top + 'px', height: e.h + 'px' }"
        >
          <button
            v-if="e.kind === 'default'"
            type="button"
            class="fp-item"
            role="option"
            :class="{ active: isDefault }"
            :aria-selected="isDefault"
            @click="pick({ kind: 'default' })"
          >
            <span class="fp-name">默认字体</span>
            <span class="fp-desc">Segoe UI · 微软雅黑</span>
            <Icon v-if="isDefault" name="check" :size="13" class="fp-check" />
          </button>

          <div v-else-if="e.kind === 'group'" class="fp-group">{{ e.label }}</div>

          <div
            v-else-if="e.kind === 'custom'"
            class="fp-row"
            :class="{ active: isActive({ kind: 'custom', file: e.font.file, label: e.font.label }) }"
          >
            <button
              type="button"
              class="fp-item"
              role="option"
              :class="{ active: isActive({ kind: 'custom', file: e.font.file, label: e.font.label }) }"
              :aria-selected="isActive({ kind: 'custom', file: e.font.file, label: e.font.label })"
              :style="customStyle(e.font.file)"
              @click="pick({ kind: 'custom', file: e.font.file, label: e.font.label })"
            >
              <span class="fp-name">{{ e.font.label }}</span>
              <span class="fp-desc">{{ formatSize(e.font.size) }} · {{ e.font.file }}</span>
              <Icon
                v-if="isActive({ kind: 'custom', file: e.font.file, label: e.font.label })"
                name="check"
                :size="13"
                class="fp-check"
              />
            </button>
            <button
              type="button"
              class="fp-remove"
              :disabled="removing === e.font.file"
              :title="`移除 ${e.font.label}`"
              @click="removeCustom(e.font)"
            >
              <Icon
                :name="removing === e.font.file ? 'refresh' : 'trash'"
                :size="13"
                :class="{ spin: removing === e.font.file }"
              />
            </button>
          </div>

          <p v-else-if="e.kind === 'note'" class="fp-empty">
            <Icon v-if="e.spin" name="refresh" :size="13" class="spin" />
            {{ e.text }}
          </p>

          <div v-else-if="e.kind === 'prompt'" class="fp-prompt">
            <span class="fp-prompt-text">{{ e.text }}</span>
            <button type="button" class="fp-load" title="读取系统已安装的字体" @click="loadSystemFonts">
              <Icon name="download" :size="12" />
              {{ e.action }}
            </button>
          </div>

          <button
            v-else
            type="button"
            class="fp-item"
            role="option"
            :class="{ active: isActive({ kind: 'system', family: e.name }) }"
            :aria-selected="isActive({ kind: 'system', family: e.name })"
            :style="fontStyle(e.name)"
            @click="pick({ kind: 'system', family: e.name })"
          >
            <span class="fp-name">{{ e.name }}</span>
            <Icon
              v-if="isActive({ kind: 'system', family: e.name })"
              name="check"
              :size="13"
              class="fp-check"
            />
          </button>
        </div>
      </div>
    </div>
  </div>
</template>

<style scoped>
.font-picker {
  display: flex;
  flex-direction: column;
  gap: 8px;
}

/* 当前字体预览条 */
.fp-preview {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  padding: 9px 12px;
  border: 1px solid var(--border);
  border-radius: var(--radius-sm);
  background: var(--panel-2);
}

.fp-sample {
  min-width: 0;
  overflow: hidden;
  white-space: nowrap;
  text-overflow: ellipsis;
  font-size: 16px;
  font-weight: 600;
  line-height: 1.35;
  color: var(--text);
}

.fp-current {
  flex: 0 0 auto;
  max-width: 42%;
  overflow: hidden;
  white-space: nowrap;
  text-overflow: ellipsis;
  padding: 2px 9px;
  border: 1px solid var(--accent-line);
  border-radius: 999px;
  background: var(--accent-soft);
  color: var(--accent-text);
  font-size: 11.5px;
}

.fp-tools {
  display: flex;
  align-items: center;
  gap: 8px;
}

.fp-search {
  flex: 1;
  min-width: 0;
  display: flex;
  align-items: center;
  gap: 6px;
  height: 32px;
  padding: 0 9px;
  border: 1px solid var(--border);
  border-radius: var(--radius-sm);
  background: var(--input-bg);
  color: var(--text-3);
  transition: border-color 0.15s, box-shadow 0.15s;
}

.fp-search:focus-within {
  border-color: var(--accent-line);
  box-shadow: 0 0 0 3px var(--accent-ring);
}

.fp-search input {
  flex: 1;
  min-width: 0;
  border: none;
  outline: none;
  background: none;
  color: var(--text);
  font-size: 12.5px;
}

.fp-search input::placeholder {
  color: var(--text-3);
}

.fp-clear {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  width: 18px;
  height: 18px;
  border-radius: 50%;
  color: var(--text-3);
}

.fp-clear:hover {
  background: var(--hover);
  color: var(--text);
}

.fp-import {
  flex: 0 0 auto;
  display: inline-flex;
  align-items: center;
  gap: 5px;
  height: 32px;
  padding: 0 11px;
  border: 1px solid var(--border);
  border-radius: var(--radius-sm);
  background: var(--panel-2);
  color: var(--text-2);
  font-size: 12px;
  font-weight: 500;
  transition: border-color 0.15s, background 0.15s, color 0.15s;
}

.fp-import:hover:not(:disabled) {
  border-color: var(--border-strong);
  background: var(--panel-3);
  color: var(--text);
}

.fp-import:disabled {
  opacity: 0.6;
  cursor: default;
}

/* 字体列表：固定高度自己滚，系统字体几百个不会把设置页撑到天边 */
.fp-list {
  display: block;
  max-height: 292px;
  overflow-y: auto;
  padding: 4px;
  border: 1px solid var(--border);
  border-radius: var(--radius-sm);
  background: var(--panel-2);
}

/* 虚拟滚动：spacer 撑出总高度，行绝对定位在里面 */
.fp-spacer {
  position: relative;
}

.fp-slot {
  position: absolute;
  left: 0;
  right: 0;
  display: flex;
  align-items: center;
}

.fp-slot > * {
  flex: 1 1 auto;
  min-width: 0;
}

.fp-group {
  display: flex;
  align-items: center;
  height: 100%;
  padding: 0 8px;
  color: var(--text-3);
  font-size: 10.5px;
  font-weight: 600;
  letter-spacing: 0.02em;
}

.fp-item {
  display: flex;
  align-items: center;
  gap: 8px;
  width: 100%;
  min-height: 34px;
  padding: 6px 9px;
  border-radius: 7px;
  color: var(--text);
  text-align: left;
  transition: background 0.12s, color 0.12s;
}

.fp-item:hover {
  background: var(--hover);
}

.fp-item.active {
  background: var(--accent-soft);
  color: var(--accent-text);
  box-shadow: inset 0 0 0 1px var(--accent-line);
}

.fp-name {
  flex: 1 1 auto;
  min-width: 0;
  overflow: hidden;
  white-space: nowrap;
  text-overflow: ellipsis;
  font-size: 13px;
}

.fp-desc {
  flex: 0 1 auto;
  max-width: 55%;
  overflow: hidden;
  white-space: nowrap;
  text-overflow: ellipsis;
  color: var(--text-3);
  font-size: 11px;
}

.fp-check {
  flex: 0 0 auto;
  color: var(--accent-text);
}

.fp-empty {
  display: flex;
  align-items: center;
  gap: 6px;
  height: 100%;
  margin: 0;
  padding: 0 9px;
  color: var(--text-3);
  font-size: 12px;
}

.fp-row {
  display: flex;
  align-items: center;
  gap: 2px;
}

/* 系统字体未加载时的占位行：左边说明、右边「加载 / 重试」按钮 */
.fp-prompt {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 10px;
  height: 100%;
  padding: 0 6px 0 9px;
  color: var(--text-3);
  font-size: 12px;
}

.fp-prompt-text {
  flex: 1 1 auto;
  min-width: 0;
  overflow: hidden;
  white-space: nowrap;
  text-overflow: ellipsis;
}

.fp-load {
  flex: 0 0 auto;
  display: inline-flex;
  align-items: center;
  gap: 4px;
  height: 26px;
  padding: 0 10px;
  border: 1px solid var(--accent-line);
  border-radius: 999px;
  background: var(--accent-soft);
  color: var(--accent-text);
  font-size: 11.5px;
  font-weight: 500;
  transition: background 0.15s, border-color 0.15s, color 0.15s;
}

.fp-load:hover {
  border-color: var(--accent);
  color: var(--accent);
}

.fp-row .fp-item {
  flex: 1;
  min-width: 0;
}

.fp-row.active .fp-remove {
  color: var(--accent-text);
}

.fp-remove {
  flex: 0 0 30px;
  display: inline-flex;
  align-items: center;
  justify-content: center;
  height: 30px;
  border-radius: 7px;
  color: var(--text-3);
  transition: background 0.12s, color 0.12s;
}

.fp-remove:hover:not(:disabled) {
  background: var(--danger-soft);
  color: var(--danger-text);
}

.fp-remove:disabled {
  opacity: 0.6;
  cursor: default;
}

@keyframes fp-spin {
  to {
    transform: rotate(360deg);
  }
}

.spin {
  animation: fp-spin 0.9s linear infinite;
}
</style>
