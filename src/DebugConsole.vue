<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from "vue";
import { api, IS_TAURI, toMessage } from "@/api";
import { formatBytes } from "@/utils";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import type { AuthorEntry, CacheReport, DebugLogLine } from "@/types";

/**
 * 调试窗口：只干一件事——把后端日志实时铺出来。
 *
 * 不引第三方日志库，也不连主窗口的状态：它是一个独立的 HTML 入口，
 * 单独跑一个 Vue 应用，主窗口崩了它也能活着看到最后的日志。
 */

const LEVELS = [
  { key: "all", label: "全部" },
  { key: "http", label: "网络请求" },
  { key: "error", label: "错误" },
  { key: "warn", label: "警告" },
  { key: "net", label: "网络" },
  { key: "cmd", label: "调用" },
  { key: "info", label: "信息" },
] as const;

/**
 * 日志里的等级 / 来源都是英文短名（后端枚举值，也用于 CSS 类名），
 * 但窗口是给中文用户看的，显示时统一翻译一遍；筛选、导出仍按原始值走。
 */
const LEVEL_ZH: Record<string, string> = {
  info: "信息",
  net: "网络",
  cmd: "操作",
  warn: "警告",
  error: "错误",
};

const TARGET_ZH: Record<string, string> = {
  ui: "界面",
  http: "请求",
  workshop: "工坊",
  download: "下载",
  scan: "扫描",
  mods: "MOD",
  lists: "清单",
  library: "库",
  vpk: "VPK",
  servers: "服务器",
  deeplink: "深链",
  notify: "提醒",
  debug: "调试",
  app: "应用",
  spray: "喷漆",
  settings: "设置",
  vtf: "VTF",
  steam: "Steam",
};

function levelLabel(level: string): string {
  return LEVEL_ZH[level] ?? level;
}

function targetLabel(target: string): string {
  return TARGET_ZH[target] ?? target;
}

const lines = ref<DebugLogLine[]>([]);
const filter = ref<(typeof LEVELS)[number]["key"]>("all");
const keyword = ref("");
const follow = ref(true);
const paused = ref(false);
const errorText = ref("");
const listRef = ref<HTMLElement | null>(null);
const stats = ref({ total: 0, errors: 0, warns: 0 });

let unlisten: UnlistenFn | null = null;
let buffer: DebugLogLine[] = [];
let flushTimer: number | null = null;

/** 高频日志（下载进度那类）攒 80ms 批量刷，避免每行都触发一次渲染 */
function pushLines(next: DebugLogLine[]) {
  if (paused.value) {
    buffer.push(...next);
    return;
  }
  lines.value.push(...next);
  if (lines.value.length > 4000) {
    lines.value = lines.value.slice(-3000);
  }
  stats.value = {
    total: lines.value.length,
    errors: lines.value.filter((l) => l.level === "error").length,
    warns: lines.value.filter((l) => l.level === "warn").length,
  };
}

function schedule(next: DebugLogLine) {
  buffer.push(next);
  if (flushTimer !== null) return;
  flushTimer = window.setTimeout(() => {
    flushTimer = null;
    const batch = buffer;
    buffer = [];
    if (batch.length) pushLines(batch);
  }, 80);
}

const visible = computed(() => {
  const kw = keyword.value.trim().toLowerCase();
  return lines.value.filter((line) => {
    if (filter.value === "http") {
      // 「HTTP」按来源筛：请求地址 / 入参 / 状态码 / 响应体都来自 http 这一个 target
      if (line.target !== "http") return false;
    } else if (filter.value !== "all" && line.level !== filter.value) {
      return false;
    }
    if (!kw) return true;
    // 中文标签也参与搜索：用户看到的是「下载 / 警告」，不会去搜 download / warn
    return (
      line.message.toLowerCase().includes(kw) ||
      line.target.toLowerCase().includes(kw) ||
      line.level.toLowerCase().includes(kw) ||
      targetLabel(line.target).includes(kw) ||
      levelLabel(line.level).includes(kw)
    );
  });
});

function timeOf(ms: number): string {
  const d = new Date(ms);
  const pad = (n: number, w = 2) => String(n).padStart(w, "0");
  return `${pad(d.getHours())}:${pad(d.getMinutes())}:${pad(d.getSeconds())}.${pad(
    d.getMilliseconds(),
    3,
  )}`;
}

async function scrollToEnd() {
  if (!follow.value) return;
  await nextTick();
  const el = listRef.value;
  if (el) el.scrollTop = el.scrollHeight;
}

watch(
  () => visible.value.length,
  () => {
    void scrollToEnd();
  },
);

async function load() {
  try {
    const history = await api.debugLogs(800);
    lines.value = history;
    stats.value = {
      total: history.length,
      errors: history.filter((l) => l.level === "error").length,
      warns: history.filter((l) => l.level === "warn").length,
    };
    errorText.value = "";
    await scrollToEnd();
  } catch (err) {
    errorText.value = toMessage(err);
  }
}

async function onClear() {
  lines.value = [];
  buffer = [];
  stats.value = { total: 0, errors: 0, warns: 0 };
  try {
    await api.debugClear();
  } catch (err) {
    errorText.value = toMessage(err);
  }
}

async function onCopy() {
  const text = visible.value
    .map((l) => `${timeOf(l.at)} [${levelLabel(l.level)}] ${targetLabel(l.target)} · ${l.message}`)
    .join("\n");
  await writeClipboard(text);
}

/** 单行复制：排查时通常只想把某一条（比如那次 502）发给别人 */
const copiedSeq = ref<number | null>(null);
let copiedTimer: number | null = null;

async function copyLine(line: DebugLogLine) {
  await writeClipboard(`${timeOf(line.at)} [${levelLabel(line.level)}] ${targetLabel(line.target)} · ${line.message}`);
  copiedSeq.value = line.seq;
  if (copiedTimer !== null) window.clearTimeout(copiedTimer);
  copiedTimer = window.setTimeout(() => {
    copiedSeq.value = null;
  }, 1200);
}

async function writeClipboard(text: string) {
  try {
    await navigator.clipboard.writeText(text);
  } catch {
    errorText.value = "复制失败：当前窗口没有剪贴板权限";
  }
}

/** 导出：把「当前筛选出来的这些行」写成文件，路径回显出来方便直接去翻 */
const exportedPath = ref("");

function stamp(): string {
  const d = new Date();
  const p = (n: number) => String(n).padStart(2, "0");
  return `${d.getFullYear()}${p(d.getMonth() + 1)}${p(d.getDate())}-${p(d.getHours())}${p(
    d.getMinutes(),
  )}${p(d.getSeconds())}`;
}

async function onExport() {
  if (!visible.value.length) {
    errorText.value = "当前没有可导出的日志";
    return;
  }
  const header = [
    "# 安全屋 SafeRoom 后台日志",
    `# 导出时间：${new Date().toLocaleString()}`,
    `# 共 ${visible.value.length} 条（筛选：${filter.value}${keyword.value ? `，关键字 ${keyword.value}` : ""}）`,
    "",
  ].join("\n");
  const body = visible.value
    .map((l) => `${timeOf(l.at)} [${levelLabel(l.level)}] ${targetLabel(l.target)} · ${l.message}`)
    .join("\n");
  try {
    const path = await api.debugExport(`debug-${stamp()}.log`, `${header}${body}\n`);
    exportedPath.value = path;
    errorText.value = "";
  } catch (err) {
    errorText.value = `导出失败：${toMessage(err)}`;
  }
}

async function openExported() {
  if (!exportedPath.value) return;
  try {
    await api.openPath(exportedPath.value);
  } catch (err) {
    errorText.value = `打开失败：${toMessage(err)}`;
  }
}

/* ---------------- 作者缓存 ---------------- */

/**
 * 工坊下载的 vpk 大多没有 addoninfo，作者名靠「工坊网页抓一次 → 存进缓存」补上。
 * 这里只是把缓存摊开给人看：条数、每条对应的昵称、什么时候写进去的。
 */
const authors = ref<AuthorEntry[] | null>(null);
const authorsOpen = ref(false);
const authorsLoading = ref(false);
const authorsNote = ref("");
/** 清空是两步：第一次点变成「确认清空」，3 秒没有第二次就退回去 */
const clearArmed = ref(false);
let clearTimer: number | null = null;

async function toggleAuthors() {
  if (authorsOpen.value) {
    authorsOpen.value = false;
    return;
  }
  authorsOpen.value = true;
  await loadAuthors();
}

async function loadAuthors() {
  authorsLoading.value = true;
  try {
    authors.value = await api.authorsList();
    authorsNote.value = "";
  } catch (err) {
    authorsNote.value = `读取失败：${toMessage(err)}`;
  } finally {
    authorsLoading.value = false;
  }
}

async function clearAuthors() {
  if (!clearArmed.value) {
    clearArmed.value = true;
    if (clearTimer !== null) window.clearTimeout(clearTimer);
    clearTimer = window.setTimeout(() => {
      clearArmed.value = false;
    }, 3000);
    return;
  }
  clearArmed.value = false;
  if (clearTimer !== null) window.clearTimeout(clearTimer);
  try {
    const removed = await api.authorsClear();
    authors.value = [];
    authorsNote.value = `已清空 ${removed} 条；下次解析工坊物品时会重新写入。`;
  } catch (err) {
    authorsNote.value = `清空失败：${toMessage(err)}`;
  }
}

function restoredAt(ms: number): string {
  const d = new Date(ms);
  const p = (n: number) => String(n).padStart(2, "0");
  return `${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())} ${p(d.getHours())}:${p(
    d.getMinutes(),
  )}`;
}

/* ---------------- 全部缓存 ---------------- */

/**
 * 程序里所有落盘的状态 / 缓存（设置、扫描缓存、作者表、清单、冲突索引…）。
 * 排查「作者没显示」「标签不对」这类问题时，先看是哪个文件在起作用、多久没更新。
 */
const caches = ref<CacheReport | null>(null);
const cachesOpen = ref(false);
const cachesLoading = ref(false);
const cachesNote = ref("");

async function toggleCaches() {
  if (cachesOpen.value) {
    cachesOpen.value = false;
    return;
  }
  cachesOpen.value = true;
  await loadCaches();
}

async function loadCaches() {
  cachesLoading.value = true;
  try {
    caches.value = await api.debugCaches();
    cachesNote.value = "";
  } catch (err) {
    cachesNote.value = `读取失败：${toMessage(err)}`;
  } finally {
    cachesLoading.value = false;
  }
}

/** 点路径就在资源管理器里定位到那个文件（不存在的会失败，提示在标题栏说明） */
async function revealCache(path: string) {
  try {
    await api.openPath(path);
  } catch (err) {
    cachesNote.value = `打开失败：${toMessage(err)}`;
  }
}

function countText(entries: number | null): string {
  return entries === null ? "—" : `${entries.toLocaleString()} 条`;
}

function togglePause() {
  paused.value = !paused.value;
  if (!paused.value && buffer.length) {
    const batch = buffer;
    buffer = [];
    pushLines(batch);
    void scrollToEnd();
  }
}

onMounted(async () => {
  // 主题跟主窗口保持一致（两套 token 由 data-theme 决定）
  try {
    const theme = localStorage.getItem("l4d2.theme");
    document.documentElement.dataset.theme = theme === "dark" ? "dark" : "light";
  } catch {
    /* 读不到就用浅色 */
  }

  if (!IS_TAURI) {
    errorText.value = "浏览器预览模式下没有真实后台日志，这里显示的是演示数据。";
    await load();
    return;
  }

  try {
    unlisten = await listen<DebugLogLine>("debug://log", (event) => {
      schedule(event.payload);
    });
  } catch (err) {
    errorText.value = `订阅日志事件失败：${toMessage(err)}`;
  }
  await load();
});

onBeforeUnmount(() => {
  if (flushTimer !== null) window.clearTimeout(flushTimer);
  if (clearTimer !== null) window.clearTimeout(clearTimer);
  unlisten?.();
});
</script>

<template>
  <div class="console">
    <header class="bar">
      <div class="title">
        <span class="dot" />
        <strong>后台日志</strong>
        <span class="meta">
          {{ stats.total }} 条
          <em v-if="stats.errors" class="err">{{ stats.errors }} 错误</em>
          <em v-if="stats.warns" class="warn">{{ stats.warns }} 警告</em>
        </span>
      </div>

      <div class="tools">
        <input v-model="keyword" class="search" placeholder="过滤关键字…" spellcheck="false" />
        <button class="btn" :class="{ on: !paused }" @click="togglePause">
          {{ paused ? "已暂停" : "实时" }}
        </button>
        <button class="btn" @click="onClear">清空</button>
        <button class="btn" @click="onExport">导出</button>
        <button class="btn" @click="onCopy">复制</button>
        <button class="btn" :class="{ on: authorsOpen }" @click="toggleAuthors">作者缓存</button>
        <button class="btn" :class="{ on: cachesOpen }" @click="toggleCaches">全部缓存</button>
      </div>
    </header>

    <nav class="filters">
      <button
        v-for="lv in LEVELS"
        :key="lv.key"
        class="chip"
        :class="{ on: filter === lv.key }"
        @click="filter = lv.key"
      >
        {{ lv.label }}
      </button>
      <label class="follow">
        <input v-model="follow" type="checkbox" />
        自动滚动
      </label>
    </nav>

    <p v-if="errorText" class="hint">{{ errorText }}</p>

    <div v-if="exportedPath" class="saved">
      <span class="mono" :title="exportedPath">{{ exportedPath }}</span>
      <button class="link" @click="openExported">打开</button>
      <button class="link" @click="exportedPath = ''">收起</button>
    </div>

    <section v-if="authorsOpen" class="authors">
      <header class="authors-head">
        <strong>作者缓存</strong>
        <span class="authors-count">{{ authorsLoading ? "读取中…" : `${authors?.length ?? 0} 条` }}</span>
        <span v-if="authorsNote" class="authors-note">{{ authorsNote }}</span>
        <span class="authors-gap" />
        <button class="link" @click="loadAuthors">刷新</button>
        <button class="link danger" :disabled="!authors?.length" @click="clearAuthors">
          {{ clearArmed ? "确认清空" : "清空" }}
        </button>
        <button class="link" @click="authorsOpen = false">收起</button>
      </header>
      <div class="authors-list">
        <p v-if="!authorsLoading && !authors?.length" class="authors-empty">
          还没有缓存。打开任意工坊 MOD 的详情面板、或解析一个工坊物品，就会写入这里。
        </p>
        <div v-for="row in authors ?? []" :key="row.id" class="authors-row">
          <span class="authors-id">{{ row.id }}</span>
          <span class="authors-name" :title="row.name">{{ row.name }}</span>
          <span class="authors-time">{{ restoredAt(row.at) }}</span>
        </div>
      </div>
    </section>

    <section v-if="cachesOpen" class="caches">
      <header class="authors-head">
        <strong>全部缓存</strong>
        <span class="authors-count">
          {{
            cachesLoading
              ? "读取中…"
              : `${caches?.items.length ?? 0} 个文件 · ${formatBytes(caches?.totalSize ?? 0)}`
          }}
        </span>
        <span v-if="cachesNote" class="authors-note">{{ cachesNote }}</span>
        <span class="authors-gap" />
        <button class="link" @click="loadCaches">刷新</button>
        <button class="link" @click="cachesOpen = false">收起</button>
      </header>
      <div class="caches-body">
        <p class="caches-sub">
          库：{{ caches?.library ?? "—" }}
          <span v-if="caches?.libraryDir" class="mono">· {{ caches.libraryDir }}</span>
        </p>
        <div v-for="item in caches?.items ?? []" :key="item.key" class="cache-row">
          <span class="cache-name" :title="item.note">
            {{ item.label }}
            <em v-if="item.extra" class="cache-ver">{{ item.extra }}</em>
            <em v-if="!item.exists" class="cache-off">无</em>
          </span>
          <span class="cache-count">{{ countText(item.entries) }}</span>
          <span class="cache-size">{{ item.exists ? formatBytes(item.size) : "—" }}</span>
          <span class="cache-time">{{ item.mtime ? restoredAt(item.mtime) : "—" }}</span>
          <button class="cache-path mono" :title="item.path" @click="revealCache(item.path)">
            {{ item.path }}
          </button>
        </div>
        <div class="caches-mem">
          <span v-for="m in caches?.memory ?? []" :key="m.label" class="mem-chip">
            <b>{{ m.label }}</b>
            {{ m.value }}
          </span>
        </div>
      </div>
    </section>

    <div ref="listRef" class="list">
      <p v-if="!visible.length" class="empty">还没有日志。在主窗口里操作一下试试。</p>
      <div v-for="line in visible" :key="line.seq" class="row" :class="line.level">
        <span class="time">{{ timeOf(line.at) }}</span>
        <span class="badge">{{ levelLabel(line.level) }}</span>
        <span class="target">{{ targetLabel(line.target) }}</span>
        <span class="msg">{{ line.message }}</span>
        <button
          class="copy-row"
          :class="{ done: copiedSeq === line.seq }"
          :title="copiedSeq === line.seq ? '已复制' : '复制这一行'"
          @click.stop="copyLine(line)"
        >
          {{ copiedSeq === line.seq ? "✓" : "⧉" }}
        </button>
      </div>
    </div>
  </div>
</template>

<style scoped>
.console {
  /* global.css 里 body::before 是一层 fixed 的装饰背景（z-index: 0），
     没定位的容器会被它整个盖住（表现为一片空白），所以这里必须抬一层 */
  position: relative;
  z-index: 1;
  display: flex;
  flex-direction: column;
  height: 100vh;
  background: var(--bg, #f6f7f9);
  color: var(--text, #1f2733);
  font-size: 12px;
}

.bar {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  padding: 10px 12px;
  border-bottom: 1px solid var(--border, #e2e6ec);
  background: var(--panel, #fff);
  flex-wrap: wrap;
}

.title {
  display: flex;
  align-items: center;
  gap: 8px;
  font-size: 13px;
}

.dot {
  width: 8px;
  height: 8px;
  border-radius: 50%;
  background: var(--ok, #35a35f);
  box-shadow: 0 0 0 3px color-mix(in srgb, var(--ok, #35a35f) 22%, transparent);
}

.meta {
  color: var(--text-2, #5d6878);
  font-size: 11px;
  display: inline-flex;
  gap: 6px;
}

.meta .err {
  color: var(--danger, #d64545);
  font-style: normal;
}

.meta .warn {
  color: var(--warn, #c8860d);
  font-style: normal;
}

.tools {
  display: flex;
  align-items: center;
  gap: 6px;
}

.search {
  width: 170px;
  height: 26px;
  padding: 0 8px;
  border-radius: 6px;
  border: 1px solid var(--border, #dfe3ea);
  background: var(--input-bg, #fff);
  color: inherit;
  font-size: 12px;
}

.search:focus {
  outline: none;
  border-color: var(--accent, #3a7afe);
}

.btn {
  height: 26px;
  padding: 0 10px;
  border-radius: 6px;
  border: 1px solid var(--border, #dfe3ea);
  background: var(--panel, #fff);
  color: inherit;
  font-size: 12px;
  cursor: pointer;
}

.btn:hover {
  border-color: var(--border-strong, #c9d0da);
}

.btn.on {
  border-color: var(--ok, #35a35f);
  color: var(--ok, #35a35f);
}

.filters {
  display: flex;
  align-items: center;
  gap: 6px;
  padding: 8px 12px;
  border-bottom: 1px solid var(--border, #e2e6ec);
  background: var(--panel, #fff);
  flex-wrap: wrap;
}

.chip {
  height: 22px;
  padding: 0 9px;
  border-radius: 999px;
  border: 1px solid var(--border, #dfe3ea);
  background: transparent;
  color: var(--text-2, #5d6878);
  font-size: 11px;
  cursor: pointer;
}

.chip.on {
  background: color-mix(in srgb, var(--accent, #3a7afe) 14%, transparent);
  border-color: var(--accent, #3a7afe);
  color: var(--accent, #3a7afe);
}

.follow {
  margin-left: auto;
  display: inline-flex;
  align-items: center;
  gap: 5px;
  color: var(--text-2, #5d6878);
  font-size: 11px;
  cursor: pointer;
}

.hint {
  margin: 0;
  padding: 6px 12px;
  color: var(--warn, #a9700a);
  background: color-mix(in srgb, var(--warn, #c8860d) 10%, transparent);
  font-size: 11px;
}

.list {
  flex: 1;
  overflow: auto;
  padding: 6px 0 12px;
  font-family: ui-monospace, "Cascadia Mono", Consolas, "Courier New", monospace;
  font-size: 11.5px;
  line-height: 1.55;
}

/* 导出成功后回显落地路径 */
.saved {
  display: flex;
  align-items: center;
  gap: 10px;
  padding: 5px 12px;
  border-bottom: 1px solid var(--border, #e2e6ec);
  background: color-mix(in srgb, var(--ok, #35a35f) 8%, transparent);
  font-size: 11px;
  color: var(--text-2, #5d6878);
}

.saved .mono {
  flex: 1;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.saved .link {
  border: none;
  background: transparent;
  color: var(--accent, #3a7afe);
  font-size: 11px;
  cursor: pointer;
  padding: 0;
}

.empty {
  padding: 18px 12px;
  color: var(--text-2, #7a8494);}

.row {
  display: grid;
  grid-template-columns: 82px 46px 66px 1fr 20px;
  gap: 8px;
  padding: 1px 12px;
  align-items: start;
}

/* 每行右侧的复制按钮：平时不抢注意力，鼠标划过才出现 */
.copy-row {
  width: 18px;
  height: 16px;
  padding: 0;
  border: none;
  border-radius: 3px;
  background: transparent;
  color: var(--text-3, #8d97a6);
  font-size: 11px;
  line-height: 16px;
  cursor: pointer;
  opacity: 0;
  transition: opacity 0.12s ease, color 0.12s ease;
}

.row:hover .copy-row,
.copy-row:focus-visible {
  opacity: 1;
}

.copy-row:hover {
  color: var(--accent, #3a7afe);
  background: color-mix(in srgb, var(--accent, #3a7afe) 12%, transparent);
}

.copy-row.done {
  opacity: 1;
  color: var(--ok, #35a35f);
}

.row:hover {
  background: color-mix(in srgb, var(--accent, #3a7afe) 7%, transparent);
}

.time {
  color: var(--text-3, #8d97a6);
}

.badge {
  text-transform: uppercase;
  font-size: 10px;
  color: var(--text-2, #6b7684);
}

.target {
  color: var(--text-2, #6b7684);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.msg {
  white-space: pre-wrap;
  word-break: break-word;
}

.row.error .badge,
.row.error .msg {
  color: var(--danger, #d64545);
}

.row.warn .badge,
.row.warn .msg {
  color: var(--warn, #b57a08);
}

.row.net .badge {
  color: var(--accent, #2f6fd0);
}

.row.cmd .badge {
  color: var(--text-2, #6b7684);
}

/* ---------- 作者缓存面板 ---------- */

.authors {
  border-bottom: 1px solid var(--border, #e2e6ec);
  background: var(--panel, #fff);
  display: flex;
  flex-direction: column;
  /* 面板最多占窗口的 1/3，日志区还要留着看 */
  max-height: 34vh;
}

.authors-head {
  display: flex;
  align-items: center;
  gap: 8px;
  padding: 7px 12px;
  font-size: 12px;
  border-bottom: 1px solid var(--border, #e2e6ec);
  flex-wrap: wrap;
}

.authors-count {
  color: var(--text-2, #5d6878);
  font-size: 11px;
  font-variant-numeric: tabular-nums;
}

.authors-note {
  color: var(--text-2, #7a8494);
  font-size: 11px;
  max-width: 46ch;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.authors-gap {
  flex: 1;
}

.authors-head .link {
  border: none;
  background: transparent;
  color: var(--accent, #3a7afe);
  font-size: 11px;
  cursor: pointer;
  padding: 0;
}

.authors-head .link.danger {
  color: var(--danger, #d64545);
}

.authors-head .link:disabled {
  color: var(--text-3, #9aa4b2);
  cursor: default;
}

.authors-list {
  overflow: auto;
  padding: 4px 12px 8px;
}

.authors-row {
  display: grid;
  /* id 定宽：作者 SteamID64 恒为 17 位，对齐之后一眼能扫 */
  grid-template-columns: 132px 1fr auto;
  gap: 10px;
  align-items: baseline;
  padding: 3px 0;
  font-size: 11.5px;
  border-bottom: 1px dashed var(--border, #eef1f5);
}

.authors-row:last-child {
  border-bottom: none;
}

.authors-id {
  font-variant-numeric: tabular-nums;
  color: var(--text-2, #6b7684);
}

.authors-name {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.authors-time {
  color: var(--text-3, #9aa4b2);
  font-variant-numeric: tabular-nums;
}

.authors-empty {
  padding: 10px 0;
  color: var(--text-2, #7a8494);
  font-size: 11.5px;
}

/* ---------- 全部缓存面板 ---------- */

.caches {
  border-bottom: 1px solid var(--border, #e2e6ec);
  background: var(--panel, #fff);
  display: flex;
  flex-direction: column;
  /* 比作者缓存高一点：要铺九行；日志区仍留得住 */
  max-height: 44vh;
}

.caches .authors-head {
  flex: none;
}

.caches-body {
  overflow: auto;
  padding: 6px 12px 10px;
}

.caches-sub {
  margin: 0 0 6px;
  font-size: 11px;
  color: var(--text-2, #5d6878);
}

.cache-row {
  display: grid;
  grid-template-columns: 148px 82px 66px 118px 1fr;
  gap: 10px;
  align-items: baseline;
  padding: 3px 0;
  font-size: 11.5px;
  border-bottom: 1px dashed var(--border, #eef1f5);
}

.cache-row:last-of-type {
  border-bottom: none;
}

.cache-name {
  display: inline-flex;
  align-items: center;
  gap: 5px;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.cache-ver,
.cache-off {
  font-style: normal;
  font-size: 9.5px;
  padding: 0 4px;
  border-radius: 4px;
  color: var(--text-2, #6b7684);
  background: var(--fill, #eef1f5);
}

.cache-off {
  color: var(--text-3, #9aa4b2);
}

.cache-count,
.cache-size,
.cache-time {
  font-variant-numeric: tabular-nums;
  color: var(--text-2, #6b7684);
}

.cache-path {
  border: none;
  background: transparent;
  padding: 0;
  text-align: left;
  color: var(--accent, #3a7afe);
  font-size: 11px;
  cursor: pointer;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.cache-path:hover {
  text-decoration: underline;
}

.caches-mem {
  display: flex;
  flex-wrap: wrap;
  gap: 6px;
  margin-top: 8px;
}

.mem-chip {
  font-size: 10.5px;
  padding: 2px 7px;
  border-radius: 5px;
  background: var(--fill, #f1f3f6);
  color: var(--text-2, #5d6878);
  border: 1px solid var(--border, #e2e6ec);
}

.mem-chip b {
  font-weight: 600;
  margin-right: 5px;
}
</style>
