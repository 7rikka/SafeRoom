<script setup lang="ts">
/**
 * 界面字体选择器：默认字体 + 系统已安装字体 + 导入的外部字体文件。
 *
 * - 系统字体列表由 Rust 侧 DirectWrite 枚举（中文名优先），进设置页时拉一次；
 * - 每项按自己的字体渲染（「所见即所得」），所以一眼就能看出哪个好看；
 * - 导入的字体文件拷进配置目录 `fonts/`，列表里排在系统字体前面，可单独移除。
 */
import { computed, onBeforeUnmount, onMounted, reactive, ref } from "vue";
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
const loading = ref(true);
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

onMounted(async () => {
  loading.value = true;
  loadError.value = "";
  try {
    const [system, custom] = await Promise.all([api.listSystemFonts(), api.listCustomFonts()]);
    if (!alive) return;
    systemFonts.value = system;
    customFonts.value = custom;
    for (const f of custom) void previewCustom(f.file);
  } catch (err) {
    if (alive) loadError.value = toMessage(err);
  } finally {
    if (alive) loading.value = false;
  }
});

onBeforeUnmount(() => {
  alive = false;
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

    <div class="fp-list" role="listbox" aria-label="界面字体">
      <button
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

      <template v-if="shownCustom.length">
        <div class="fp-group">已导入</div>
        <div
          v-for="f in shownCustom"
          :key="f.file"
          class="fp-row"
          :class="{ active: isActive({ kind: 'custom', file: f.file, label: f.label }) }"
        >
          <button
            type="button"
            class="fp-item"
            role="option"
            :class="{ active: isActive({ kind: 'custom', file: f.file, label: f.label }) }"
            :aria-selected="isActive({ kind: 'custom', file: f.file, label: f.label })"
            :style="customStyle(f.file)"
            @click="pick({ kind: 'custom', file: f.file, label: f.label })"
          >
            <span class="fp-name">{{ f.label }}</span>
            <span class="fp-desc">{{ formatSize(f.size) }} · {{ f.file }}</span>
            <Icon
              v-if="isActive({ kind: 'custom', file: f.file, label: f.label })"
              name="check"
              :size="13"
              class="fp-check"
            />
          </button>
          <button
            type="button"
            class="fp-remove"
            :disabled="removing === f.file"
            :title="`移除 ${f.label}`"
            @click="removeCustom(f)"
          >
            <Icon
              :name="removing === f.file ? 'refresh' : 'trash'"
              :size="13"
              :class="{ spin: removing === f.file }"
            />
          </button>
        </div>
      </template>

      <div class="fp-group">系统已安装</div>
      <p v-if="loading" class="fp-empty">
        <Icon name="refresh" :size="13" class="spin" />
        正在读取系统字体…
      </p>
      <p v-else-if="loadError" class="fp-empty">读取系统字体失败：{{ loadError }}</p>
      <p v-else-if="!shownSystem.length" class="fp-empty">没有找到匹配「{{ query }}」的字体</p>
      <button
        v-for="name in shownSystem"
        :key="name"
        type="button"
        class="fp-item"
        role="option"
        :class="{ active: isActive({ kind: 'system', family: name }) }"
        :aria-selected="isActive({ kind: 'system', family: name })"
        :style="fontStyle(name)"
        @click="pick({ kind: 'system', family: name })"
      >
        <span class="fp-name">{{ name }}</span>
        <Icon
          v-if="isActive({ kind: 'system', family: name })"
          name="check"
          :size="13"
          class="fp-check"
        />
      </button>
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
  display: flex;
  flex-direction: column;
  gap: 2px;
  max-height: 292px;
  overflow-y: auto;
  padding: 4px;
  border: 1px solid var(--border);
  border-radius: var(--radius-sm);
  background: var(--panel-2);
}

.fp-group {
  padding: 8px 8px 3px;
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
  margin: 0;
  padding: 10px 9px;
  color: var(--text-3);
  font-size: 12px;
}

.fp-row {
  display: flex;
  align-items: center;
  gap: 2px;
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
