<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from "vue";
import { api, IS_TAURI, toMessage } from "@/api";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import type { DebugLogLine } from "@/types";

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
  color: var(--text-2, #7a8494);
}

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
</style>
