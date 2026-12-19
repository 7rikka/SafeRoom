<script setup lang="ts">
import { computed, nextTick, onUnmounted, ref, watch } from "vue";
import { api, IS_TAURI, toMessage } from "@/api";
import Icon from "@/components/Icon.vue";
import { applyVolume, rememberVolume } from "@/composables/useMediaVolume";
import { mockApi } from "../mock";
import { useToast } from "@/composables/useToast";
import { copyText, formatBytes } from "@/utils";
import type {
  PhonemeId,
  SoundCacheAnalysis,
  SoundCacheDialogue,
  SoundCacheEntry,
  SoundCacheEntryExtra,
  SoundCachePhoneme,
} from "@/types";

/**
 * 工具箱「音效缓存 · 分析」：解码目录里的 sound.cache，逐条查看格式、时长、
 * 口型音素时间轴与原始字节。条目列表分页渲染（整份缓存有一万多条），
 * 点中某条时才按需向后端取它的口型明细。
 */
const props = defineProps<{
  dir: string;
  active: boolean;
  /** VPK 工具预览 sound.cache 跳转过来时，直接分析包里的这个条目 */
  vpk?: { path: string; entry: string } | null;
}>();

const hasSource = computed(() => !!props.vpk || !!props.dir);
const sourceHint = computed(() =>
  props.vpk ? "读取 VPK 里的 sound.cache" : "读取目录里的 sound.cache",
);

const analysis = ref<SoundCacheAnalysis | null>(null);
const busy = ref(false);
const error = ref("");
const toast = useToast();

/** 点详情头部的路径复制到剪贴板，方便拿去搜索 / 分享 */
async function copyEntryPath() {
  if (!selected.value) return;
  const ok = await copyText(selected.value.path);
  if (ok) toast.success("已复制资源路径");
  else toast.error("复制失败，可以手动选中文本");
}

type FilterKey = "all" | "extra" | "plain" | "wav" | "mp3";
const filter = ref<FilterKey>("all");
const keyword = ref("");
const PAGE_SIZE = 100;
const page = ref(1);

type SortKey = "index" | "path" | "format" | "duration" | "extra";
const sortKey = ref<SortKey>("path");
const sortDesc = ref(false);

const selected = ref<SoundCacheEntry | null>(null);
const detail = ref<SoundCacheEntryExtra | null>(null);
const detailBusy = ref(false);
const detailError = ref("");
/** 详情卡滚动容器：切换条目时回到顶部，避免上一条的滚动位置让内容看起来跳动 */
const detailScrollEl = ref<HTMLElement | null>(null);

const audioEl = ref<HTMLAudioElement | null>(null);
const audioUrl = ref("");
const audioBusy = ref(false);
const audioError = ref("");
const playing = ref(false);
const audioTime = ref(0);
const audioDuration = ref(0);
const volumeValue = ref(1);
const mutedValue = ref(false);

const dialogue = ref<SoundCacheDialogue | null>(null);
const dialogueBusy = ref(false);
const dialogueError = ref("");

/** 音素 ID 对照表：悬浮入口按需取一次，浮层 Teleport 到 body 免得被详情卡裁掉 */
const phonemeTable = ref<PhonemeId[]>([]);
const phonemeTableBusy = ref(false);
const phonemeTableError = ref("");
const phonemeTableOpen = ref(false);
const tablePos = ref({ left: 0, top: 0, maxHeight: 420 });
let phonemeTableToken = 0;
let tableCloseTimer = 0;

async function loadPhonemeTable() {
  if (phonemeTable.value.length || phonemeTableBusy.value) return;
  const token = ++phonemeTableToken;
  phonemeTableBusy.value = true;
  phonemeTableError.value = "";
  try {
    const rows = await api.soundCachePhonemeTable();
    if (token === phonemeTableToken) phonemeTable.value = rows;
  } catch (err) {
    if (token === phonemeTableToken) phonemeTableError.value = toMessage(err);
  } finally {
    if (token === phonemeTableToken) phonemeTableBusy.value = false;
  }
}

/** 悬浮入口：按触发元素定位浮层，优先放下方、空间不够就翻到上方，始终夹在视口内 */
function openPhonemeTable(ev: Event) {
  window.clearTimeout(tableCloseTimer);
  const rect = (ev.currentTarget as HTMLElement).getBoundingClientRect();
  const width = 300;
  const vw = window.innerWidth;
  const vh = window.innerHeight;
  const gap = 6;

  // 水平：靠触发元素左边，右侧放不下就往左收
  const left = Math.max(12, Math.min(rect.left, vw - width - 12));

  // 垂直：下方够放就放下方；不够就翻到上方；都不够就贴视口边，按可用高度收缩
  const below = vh - rect.bottom - gap - 12;
  const above = rect.top - gap - 12;
  let top: number;
  let maxHeight: number;
  if (below >= 420) {
    top = rect.bottom + gap;
    maxHeight = Math.min(420, below);
  } else if (above >= 420) {
    top = rect.top - gap - 420;
    maxHeight = 420;
  } else {
    const useBelow = below >= above;
    const room = Math.max(140, useBelow ? below : above);
    maxHeight = room;
    top = useBelow ? rect.bottom + gap : Math.max(12, rect.top - gap - room);
  }

  tablePos.value = { left, top, maxHeight };
  phonemeTableOpen.value = true;
  void loadPhonemeTable();
}

/** 离开入口/浮层时留一点缓冲，鼠标能移到浮层上 */
function scheduleCloseTable() {
  window.clearTimeout(tableCloseTimer);
  tableCloseTimer = window.setTimeout(() => {
    phonemeTableOpen.value = false;
  }, 140);
}

function cancelCloseTable() {
  window.clearTimeout(tableCloseTimer);
}

let analyzeToken = 0;
let detailToken = 0;
let audioToken = 0;
let dialogueToken = 0;
let audioBlobUrl: string | null = null;
let audioRaf = 0;

function stopAudioTicker() {
  if (audioRaf) {
    cancelAnimationFrame(audioRaf);
    audioRaf = 0;
  }
}

function startAudioTicker() {
  stopAudioTicker();
  const tick = () => {
    const el = audioEl.value;
    if (!el || el.paused) {
      audioRaf = 0;
      return;
    }
    audioTime.value = el.currentTime;
    audioRaf = requestAnimationFrame(tick);
  };
  audioRaf = requestAnimationFrame(tick);
}

/** 释放上一次预览的 Blob URL；data URL（浏览器预览模式）不用释放。 */
function releaseAudio() {
  stopAudioTicker();
  audioEl.value?.pause();
  if (audioBlobUrl) {
    URL.revokeObjectURL(audioBlobUrl);
    audioBlobUrl = null;
  }
  audioUrl.value = "";
  playing.value = false;
  audioTime.value = 0;
  audioDuration.value = 0;
}

function resetAudio() {
  audioToken++;
  releaseAudio();
  audioBusy.value = false;
  audioError.value = "";
  dialogueToken++;
  dialogue.value = null;
  dialogueBusy.value = false;
  dialogueError.value = "";
}

async function runAnalyze() {
  const target = props.dir;
  const token = ++analyzeToken;
  error.value = "";
  detailToken++;
  resetAudio();
  selected.value = null;
  detail.value = null;
  detailBusy.value = false;
  detailError.value = "";
  if (!hasSource.value) {
    analysis.value = null;
    busy.value = false;
    return;
  }
  busy.value = true;
  try {
    const res = props.vpk
      ? await api.soundCacheAnalyzeVpk(props.vpk.path, props.vpk.entry)
      : await api.soundCacheAnalyze(target);
    if (token !== analyzeToken) return;
    analysis.value = res;
    keyword.value = "";
    filter.value = "all";
    page.value = 1;
  } catch (err) {
    if (token !== analyzeToken) return;
    analysis.value = null;
    error.value = toMessage(err);
  } finally {
    if (token === analyzeToken) busy.value = false;
  }
}

// 切到「分析」页或目录 / VPK 来源变化时自动解码一次（重建后切回来也会刷新）
watch(
  () => [props.dir, props.vpk?.path ?? "", props.vpk?.entry ?? "", props.active] as const,
  ([dir, vpkPath, _vpkEntry, active]) => {
    if (!active) return;
    if (!dir && !vpkPath) {
      analysis.value = null;
      error.value = "";
      busy.value = false;
      resetAudio();
      selected.value = null;
      return;
    }
    void runAnalyze();
  },
  { immediate: true },
);

/* ---------- 筛选 / 分页 ---------- */

const filterOptions = computed(() => {
  const list = analysis.value?.entries ?? [];
  let extra = 0;
  let mp3 = 0;
  for (const e of list) {
    if (e.hasExtra) extra++;
    if (e.isMp3) mp3++;
  }
  return [
    { key: "all" as FilterKey, label: "全部", count: list.length },
    { key: "extra" as FilterKey, label: "带口型", count: extra },
    { key: "plain" as FilterKey, label: "无口型", count: list.length - extra },
    { key: "wav" as FilterKey, label: "WAV", count: list.length - mp3 },
    { key: "mp3" as FilterKey, label: "MP3", count: mp3 },
  ];
});

const filtered = computed(() => {
  const list = analysis.value?.entries ?? [];
  const kw = keyword.value.trim().toLowerCase();
  const f = filter.value;
  if (!kw && f === "all") return list;
  return list.filter((e) => {
    if (f === "extra" && !e.hasExtra) return false;
    if (f === "plain" && e.hasExtra) return false;
    if (f === "wav" && e.isMp3) return false;
    if (f === "mp3" && !e.isMp3) return false;
    if (kw && !e.path.toLowerCase().includes(kw)) return false;
    return true;
  });
});

/** 缓存键本身就是 ASCII 升序；字符串比较也用字节序，保持和原缓存一致。 */
function cmpText(a: string, b: string): number {
  return a < b ? -1 : a > b ? 1 : 0;
}

function compareEntries(a: SoundCacheEntry, b: SoundCacheEntry): number {
  let value = 0;
  switch (sortKey.value) {
    case "index":
      value = a.index - b.index;
      break;
    case "path":
      value = cmpText(a.path, b.path);
      break;
    case "format":
      value = cmpText(a.formatLabel, b.formatLabel) || cmpText(a.path, b.path);
      break;
    case "duration":
      value = a.duration - b.duration || cmpText(a.path, b.path);
      break;
    case "extra":
      value =
        Number(a.hasExtra) - Number(b.hasExtra) ||
        a.phonemeCount - b.phonemeCount ||
        cmpText(a.path, b.path);
      break;
  }
  return sortDesc.value ? -value : value;
}

const sorted = computed(() => [...filtered.value].sort(compareEntries));
const pageCount = computed(() => Math.max(1, Math.ceil(sorted.value.length / PAGE_SIZE)));
const paged = computed(() => {
  const start = (page.value - 1) * PAGE_SIZE;
  return sorted.value.slice(start, start + PAGE_SIZE);
});

function toggleSort(key: SortKey) {
  if (sortKey.value === key) {
    sortDesc.value = !sortDesc.value;
  } else {
    sortKey.value = key;
    // 时长 / 口型数量第一次点击看大的，更符合直觉
    sortDesc.value = key === "duration" || key === "extra";
  }
  page.value = 1;
}

function sortArrow(key: SortKey): string {
  if (sortKey.value !== key) return "↕";
  return sortDesc.value ? "↓" : "↑";
}

watch([keyword, filter], () => {
  page.value = 1;
});

watch(pageCount, (n) => {
  if (page.value > n) page.value = n;
});

/* ---------- 条目详情 ---------- */

async function selectEntry(entry: SoundCacheEntry) {
  selected.value = entry;
  detailError.value = "";
  // 切换时先回到顶部；保留上一条的详情直到新的就绪，避免内容先塌缩再撑开导致滚动条抽搐
  void nextTick(() => {
    if (detailScrollEl.value) detailScrollEl.value.scrollTop = 0;
  });
  const token = ++detailToken;
  void loadAudio(entry);
  void loadDialogue(entry);
  if (!entry.hasExtra) {
    detailBusy.value = false;
    detail.value = null;
    return;
  }
  detailBusy.value = true;
  try {
    const res = props.vpk
      ? await api.soundCacheEntryExtraVpk(props.vpk.path, props.vpk.entry, entry.index)
      : await api.soundCacheEntryExtra(props.dir, entry.index);
    if (token !== detailToken) return;
    detail.value = res;
  } catch (err) {
    if (token !== detailToken) return;
    detailError.value = toMessage(err);
  } finally {
    if (token === detailToken) detailBusy.value = false;
  }
}

/* ---------- 音频预览 ---------- */

/** `sound.cache` 里的键是 `sound\相对路径`，换回 sound 目录下的真实文件。 */
function audioFilePath(entry: SoundCacheEntry): string {
  const cache = analysis.value?.cachePath ?? "";
  const soundDir = cache.replace(/[\\/]sound\.cache$/i, "");
  if (!soundDir) return "";
  const sep = cache.includes("/") && !cache.includes("\\") ? "/" : "\\";
  const parts = entry.path
    .replace(/^sound[\\/]+/i, "")
    .split(/[\\/]+/)
    .filter(Boolean);
  if (!parts.length) return "";
  return `${soundDir}${sep}${parts.join(sep)}`;
}

function audioMime(entry: SoundCacheEntry): string {
  return entry.isMp3 ? "audio/mpeg" : "audio/wav";
}

async function loadAudio(entry: SoundCacheEntry | null) {
  const token = ++audioToken;
  if (!entry) {
    releaseAudio();
    audioBusy.value = false;
    audioError.value = "";
    return;
  }
  releaseAudio();
  audioError.value = "";

  // 浏览器预览模式没有真实游戏文件，用已有的演示 WAV 让控件可听。
  if (!IS_TAURI) {
    audioBusy.value = true;
    try {
      const url = await mockApi.soundCacheAudio();
      if (token !== audioToken) return;
      audioUrl.value = url;
    } catch (err) {
      if (token !== audioToken) return;
      audioError.value = `演示音频加载失败：${toMessage(err)}`;
    } finally {
      if (token === audioToken) audioBusy.value = false;
    }
    return;
  }

  if (props.vpk) {
    const rel = entry.path
      .replace(/^sound[\\/]+/i, "")
      .replace(/\\/g, "/");
    if (!rel) {
      audioBusy.value = false;
      return;
    }
    audioBusy.value = true;
    try {
      const res = await api.vpkEntryRead(props.vpk.path, `sound/${rel}`);
      if (token !== audioToken) return;
      if (!res.media?.dataUrl) {
        audioError.value = "这个音频不在 VPK 里，或体积太大没生成预览";
        return;
      }
      audioUrl.value = res.media.dataUrl;
    } catch (err) {
      if (token !== audioToken) return;
      audioError.value = `音频读取失败：${toMessage(err)}`;
    } finally {
      if (token === audioToken) audioBusy.value = false;
    }
    return;
  }

  const path = audioFilePath(entry);
  if (!path) {
    audioBusy.value = false;
    return;
  }

  audioBusy.value = true;
  try {
    const bytes = await api.readFileBytes(path);
    if (token !== audioToken) return;
    if (!bytes.byteLength) {
      audioError.value = "音频文件是空的";
      return;
    }
    const blob = new Blob([bytes], { type: audioMime(entry) });
    audioBlobUrl = URL.createObjectURL(blob);
    audioUrl.value = audioBlobUrl;
  } catch (err) {
    if (token !== audioToken) return;
    audioError.value = `音频读取失败：${toMessage(err)}`;
  } finally {
    if (token === audioToken) audioBusy.value = false;
  }
}

/* 自绘播放器：原生 controls 在 WebView 里带一个去不掉的「…」菜单 */
function fmtAudioTime(sec: number): string {
  if (!Number.isFinite(sec) || sec < 0) return "0:00";
  const m = Math.floor(sec / 60);
  const s = Math.floor(sec % 60);
  return `${m}:${String(s).padStart(2, "0")}`;
}

function onAudioLoaded() {
  const el = audioEl.value;
  if (!el) return;
  applyVolume(el);
  audioDuration.value = Number.isFinite(el.duration) ? el.duration : 0;
  volumeValue.value = el.volume;
  mutedValue.value = el.muted;
}

function onAudioTime() {
  const el = audioEl.value;
  if (!el) return;
  audioTime.value = el.currentTime;
  if (Number.isFinite(el.duration)) audioDuration.value = el.duration;
}

function onAudioPlay() {
  playing.value = true;
  startAudioTicker();
}

function onAudioPause() {
  playing.value = false;
  stopAudioTicker();
}

function onAudioEnded() {
  playing.value = false;
  stopAudioTicker();
  audioTime.value = 0;
  if (audioEl.value) audioEl.value.currentTime = 0;
}

async function togglePlay() {
  const el = audioEl.value;
  if (!el) return;
  if (!el.paused) {
    el.pause();
    return;
  }
  try {
    await el.play();
  } catch (err) {
    audioError.value = `播放失败：${toMessage(err)}`;
  }
}

function onSeek(event: Event) {
  const el = audioEl.value;
  const value = Number((event.target as HTMLInputElement).value);
  audioTime.value = value;
  if (el) el.currentTime = value;
}

function onVolume(event: Event) {
  const el = audioEl.value;
  const value = Number((event.target as HTMLInputElement).value);
  volumeValue.value = value;
  mutedValue.value = false;
  if (!el) return;
  el.volume = value;
  el.muted = false;
  rememberVolume(el);
}

function toggleMute() {
  const el = audioEl.value;
  if (!el) return;
  el.muted = !el.muted;
  mutedValue.value = el.muted;
  rememberVolume(el);
}

async function loadDialogue(entry: SoundCacheEntry | null) {
  const token = ++dialogueToken;
  dialogue.value = null;
  dialogueError.value = "";
  if (!entry) {
    dialogueBusy.value = false;
    return;
  }
  dialogueBusy.value = true;
  try {
    const res = props.vpk
      ? await api.soundCacheDialogueVpk(props.vpk.path, props.vpk.entry, entry.index)
      : await api.soundCacheDialogue(props.dir, entry.index);
    if (token !== dialogueToken) return;
    dialogue.value = res;
  } catch (err) {
    if (token !== dialogueToken) return;
    dialogueError.value = toMessage(err);
  } finally {
    if (token === dialogueToken) dialogueBusy.value = false;
  }
}

onUnmounted(() => {
  releaseAudio();
  window.clearTimeout(tableCloseTimer);
});

const timelineSpan = computed(() => {
  const d = detail.value;
  if (!d) return 1;
  let max = 0;
  for (const p of d.phonemes) max = Math.max(max, p.end);
  for (const e of d.emphasis) max = Math.max(max, e.time);
  return max > 0 ? max : 1;
});

/** 播放头落在哪个音素区间里：时间轴分段和下面的列表行共用这一个下标。 */
const activePhoneme = computed(() => {
  const d = detail.value;
  if (!d || !d.phonemes.length) return -1;
  const t = audioTime.value;
  let containing = -1;
  let lastStarted = -1;
  for (let i = 0; i < d.phonemes.length; i += 1) {
    const p = d.phonemes[i];
    // 官方 VDAT 里偶有重叠区间，取最近开始的那个，避免被前一个吞掉。
    if (t >= p.start && t <= p.end) {
      if (containing < 0 || p.start > d.phonemes[containing].start) containing = i;
    }
    // 音素之间留出极小间隙时沿用上一个，避免高亮闪断。
    if (p.start <= t && (lastStarted < 0 || p.start >= d.phonemes[lastStarted].start)) {
      lastStarted = i;
    }
  }
  return containing >= 0 ? containing : lastStarted;
});

function segStyle(p: SoundCachePhoneme) {
  const span = timelineSpan.value;
  const left = Math.max(0, Math.min(100, (p.start / span) * 100));
  const width = Math.max(0.6, Math.min(100 - left, ((p.end - p.start) / span) * 100));
  return { left: `${left}%`, width: `${width}%` };
}

/* ---------- 格式化 ---------- */

function fmtDuration(sec: number): string {
  if (!(sec > 0)) return "—";
  if (sec < 1) return `${Math.round(sec * 1000)} ms`;
  if (sec < 60) return `${sec.toFixed(2)} s`;
  const m = Math.floor(sec / 60);
  return `${m} 分 ${(sec - m * 60).toFixed(1)} 秒`;
}

function fmtTotalDuration(sec: number): string {
  if (!(sec > 0)) return "—";
  const total = Math.round(sec);
  const h = Math.floor(total / 3600);
  const m = Math.floor((total % 3600) / 60);
  const s = total % 60;
  if (h > 0) return `${h} 小时 ${m} 分`;
  if (m > 0) return `${m} 分 ${s} 秒`;
  return `${s} 秒`;
}

function fmtSec3(sec: number): string {
  return sec.toFixed(3);
}

function fmtFlags(n: number): string {
  return `0x${n.toString(16).padStart(8, "0")}`;
}

function fmtLoop(v: number): string {
  return v < 0 ? "不循环" : `${v} 帧`;
}

function fmtDate(ms: number): string {
  const d = new Date(ms);
  if (Number.isNaN(d.getTime())) return "";
  const pad = (n: number) => String(n).padStart(2, "0");
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())} ${pad(d.getHours())}:${pad(d.getMinutes())}`;
}
</script>

<template>
  <div class="sca">
    <div class="sca-toolbar">
      <div class="sca-tool-left">
        <button class="btn btn-sm" type="button" :disabled="!hasSource || busy" @click="runAnalyze">
          <Icon name="search" :size="14" :class="{ spin: busy }" />
          {{ busy ? "正在解码…" : analysis ? "重新分析" : "分析 sound.cache" }}
        </button>
        <span v-if="analysis" class="sca-path mono" :title="analysis.cachePath">
          {{ analysis.cachePath }}
        </span>
        <span v-else-if="hasSource" class="faint">{{ sourceHint }}</span>
        <span v-else class="faint">先在上方选择目录</span>
      </div>
      <div v-if="analysis" class="sca-tool-right faint">
        <span>{{ formatBytes(analysis.cacheSize) }}</span>
        <span v-if="analysis.modifiedMs">修改于 {{ fmtDate(analysis.modifiedMs) }}</span>
      </div>
    </div>

    <div v-if="error" class="sca-error">
      <Icon name="alert" :size="14" />
      <span>{{ error }}</span>
    </div>

    <div v-if="!hasSource" class="sca-empty">
      <span class="sca-empty-mark"><Icon name="file" :size="24" /></span>
      <p>还没有选择目录</p>
      <span class="faint">在上方选一个 MOD 根目录或 sound 目录，就能解码里面的 sound.cache</span>
    </div>

    <div v-else-if="busy && !analysis" class="sca-empty">
      <span class="sca-empty-mark"><Icon name="search" :size="24" :class="{ spin: busy }" /></span>
      <p>正在解码 sound.cache…</p>
    </div>

    <template v-else-if="analysis">
      <!-- 汇总 -->
      <div class="sca-summary">
        <div class="sca-stats">
          <div class="sca-stat">
            <b>{{ analysis.entryCount }}</b>
            <span>条目总数</span>
          </div>
          <div class="sca-stat">
            <b>{{ analysis.wavCount }}</b>
            <span>WAV</span>
          </div>
          <div class="sca-stat">
            <b>{{ analysis.mp3Count }}</b>
            <span>MP3</span>
          </div>
          <div class="sca-stat">
            <b>{{ analysis.extraCount }}</b>
            <span>带口型</span>
          </div>
          <div class="sca-stat">
            <b>{{ analysis.totalPhonemes }}</b>
            <span>音素记录</span>
          </div>
          <div class="sca-stat">
            <b>{{ formatBytes(analysis.cacheSize) }}</b>
            <span>缓存大小</span>
          </div>
          <div class="sca-stat">
            <b>{{ fmtTotalDuration(analysis.totalDuration) }}</b>
            <span>PCM 总时长</span>
          </div>
        </div>
      </div>

      <!-- 筛选 -->
      <div class="sca-filters">
        <div class="sca-search">
          <Icon name="search" :size="13" />
          <input v-model="keyword" type="text" placeholder="按路径筛选，如 voice / ambient / .mp3" />
          <button v-if="keyword" class="sca-clear" type="button" title="清空" @click="keyword = ''">
            <Icon name="x" :size="12" />
          </button>
        </div>
        <div class="sca-chips">
          <button
            v-for="c in filterOptions"
            :key="c.key"
            class="sca-chip"
            :class="{ on: filter === c.key }"
            type="button"
            @click="filter = c.key"
          >
            {{ c.label }}
            <span class="mono">{{ c.count }}</span>
          </button>
        </div>
        <span class="sca-count faint">筛选出 {{ filtered.length }} 条</span>
      </div>

      <!-- 列表 + 详情 -->
      <div class="sca-body">
        <div class="sca-list">
          <div class="sca-row sca-row-head">
            <button
              type="button"
              class="sca-sort c-index"
              :class="{ on: sortKey === 'index' }"
              title="点击按缓存序号排序"
              @click="toggleSort('index')"
            >
              # <span class="sca-sort-arrow">{{ sortArrow('index') }}</span>
            </button>
            <button
              type="button"
              class="sca-sort c-path"
              :class="{ on: sortKey === 'path' }"
              title="点击按路径排序"
              @click="toggleSort('path')"
            >
              路径 <span class="sca-sort-arrow">{{ sortArrow('path') }}</span>
            </button>
            <button
              type="button"
              class="sca-sort c-fmt"
              :class="{ on: sortKey === 'format' }"
              title="点击按格式排序"
              @click="toggleSort('format')"
            >
              格式 <span class="sca-sort-arrow">{{ sortArrow('format') }}</span>
            </button>
            <button
              type="button"
              class="sca-sort c-dur"
              :class="{ on: sortKey === 'duration' }"
              title="点击按时长排序"
              @click="toggleSort('duration')"
            >
              时长 <span class="sca-sort-arrow">{{ sortArrow('duration') }}</span>
            </button>
            <button
              type="button"
              class="sca-sort c-extra"
              :class="{ on: sortKey === 'extra' }"
              title="点击按口型数量排序"
              @click="toggleSort('extra')"
            >
              口型 <span class="sca-sort-arrow">{{ sortArrow('extra') }}</span>
            </button>
          </div>
          <div class="sca-rows">
            <button
              v-for="e in paged"
              :key="e.index"
              class="sca-row sca-item"
              :class="{ on: selected?.index === e.index }"
              type="button"
              :title="e.path"
              @click="selectEntry(e)"
            >
              <span class="c-index mono">{{ e.index }}</span>
              <span class="c-path mono">{{ e.path }}</span>
              <span class="c-fmt">{{ e.formatLabel }}</span>
              <span class="c-dur mono">{{ fmtDuration(e.duration) }}</span>
              <span class="c-extra">
                <template v-if="e.hasExtra">
                  <span class="sca-tag" :class="{ bad: !e.extraValid }">
                    {{ e.phonemeCount }} 音素
                  </span>
                  <span v-if="e.emphasisCount" class="sca-tag muted">
                    {{ e.emphasisCount }} 强调
                  </span>
                </template>
                <span v-else class="faint">—</span>
              </span>
            </button>
            <div v-if="!paged.length" class="sca-nolist">没有匹配的条目</div>
          </div>
          <div class="sca-pager">
            <button class="btn btn-ghost btn-sm" type="button" :disabled="page <= 1" @click="page--">
              上一页
            </button>
            <span class="mono sca-page-no">{{ page }} / {{ pageCount }}</span>
            <button
              class="btn btn-ghost btn-sm"
              type="button"
              :disabled="page >= pageCount"
              @click="page++"
            >
              下一页
            </button>
            <span class="faint sca-pager-hint">每页 {{ PAGE_SIZE }} 条</span>
          </div>
        </div>

        <aside
          ref="detailScrollEl"
          class="sca-detail"
          :class="{ 'sca-detail-refreshing': detailBusy && detail }"
        >
          <div v-if="!selected" class="sca-detail-empty">
            <span class="sca-empty-mark"><Icon name="file" :size="22" /></span>
            <p>点左侧条目查看解码详情</p>
            <span class="faint">字段、口型音素时间轴与原始字节</span>
          </div>

          <template v-else>
              <div class="sca-detail-head">
                <button
                  type="button"
                  class="sca-detail-path mono"
                  :title="`点击复制：${selected.path}`"
                  @click="copyEntryPath"
                >
                  {{ selected.path }}
                </button>
                <span class="chip mono">#{{ selected.index }}</span>
              </div>

            <dl class="sca-fields">
              <div>
                <dt>格式</dt>
                <dd>{{ selected.formatLabel }}</dd>
              </div>
              <div>
                <dt>格式标志</dt>
                <dd class="mono">{{ fmtFlags(selected.flags) }}</dd>
              </div>
              <div>
                <dt>文件大小</dt>
                <dd>{{ formatBytes(selected.fileSize) }}</dd>
              </div>
              <div>
                <dt>数据区</dt>
                <dd class="mono">
                  偏移 {{ selected.dataOffset }} · {{ formatBytes(selected.dataSize) }}
                </dd>
              </div>
              <div>
                <dt>采样帧</dt>
                <dd class="mono">{{ selected.frames }}</dd>
              </div>
              <div>
                <dt>时长</dt>
                <dd>{{ fmtDuration(selected.duration) }}</dd>
              </div>
              <div>
                <dt>循环点</dt>
                <dd>{{ fmtLoop(selected.loopStart) }}</dd>
              </div>
              <div>
                <dt>附加数据</dt>
                <dd>{{ selected.hasExtra ? `${selected.extraSize} 字节` : "无" }}</dd>
              </div>
              <template v-if="!selected.isMp3">
                <div>
                  <dt>声道 / 位深</dt>
                  <dd>{{ selected.channels }} 声道 / {{ selected.bits }}-bit</dd>
                </div>
                <div>
                  <dt>采样率</dt>
                  <dd>{{ selected.sampleRate }} Hz</dd>
                </div>
              </template>
            </dl>

            <div class="sca-audio">
              <div class="sca-audio-title">
                <Icon name="audio" :size="13" />
                音频预览
                <button
                  class="link"
                  type="button"
                  :disabled="audioBusy"
                  @click="loadAudio(selected)"
                >
                  重新加载
                </button>
              </div>
              <audio
                v-if="audioUrl"
                ref="audioEl"
                class="sca-audio-native"
                preload="metadata"
                :src="audioUrl"
                @error="audioError = '浏览器无法解码这个音频文件（可能是游戏专用压缩格式）'"
                @loadedmetadata="onAudioLoaded"
                @timeupdate="onAudioTime"
                @play="onAudioPlay"
                @pause="onAudioPause"
                @ended="onAudioEnded"
                @volumechange="onAudioLoaded"
              />
              <div v-if="audioUrl" class="sca-audio-player">
                <button
                  class="sca-audio-btn"
                  type="button"
                  :title="playing ? '暂停' : '播放'"
                  @click="togglePlay"
                >
                  <Icon :name="playing ? 'pause' : 'play'" :size="14" />
                </button>
                <span class="sca-audio-time mono">
                  {{ fmtAudioTime(audioTime) }} / {{ fmtAudioTime(audioDuration) }}
                </span>
                <input
                  class="sca-audio-seek"
                  type="range"
                  min="0"
                  :max="audioDuration || 0"
                  step="0.01"
                  :value="audioTime"
                  title="播放进度"
                  @input="onSeek"
                />
                <button
                  class="sca-audio-btn"
                  type="button"
                  :class="{ muted: mutedValue }"
                  :title="mutedValue ? '取消静音' : '静音'"
                  @click="toggleMute"
                >
                  <Icon name="audio" :size="14" />
                </button>
                <input
                  class="sca-audio-volume"
                  type="range"
                  min="0"
                  max="1"
                  step="0.01"
                  :value="volumeValue"
                  title="音量"
                  @input="onVolume"
                />
              </div>
              <p v-else-if="audioBusy" class="faint sca-audio-hint">正在读取音频…</p>
              <p v-else-if="audioError" class="sca-audio-error">{{ audioError }}</p>
              <p v-else class="faint sca-audio-hint">没有找到对应的音频文件</p>

              <div class="sca-dialogue">
                <div class="sca-dialogue-head">
                  <span>台词</span>
                  <span v-if="dialogue?.source === 'vdat'" class="sca-dialogue-src">WAV 内嵌</span>
                  <span
                    v-else-if="dialogue?.source === 'script'"
                    class="sca-dialogue-src"
                    :title="dialogue?.script ?? ''"
                  >
                    语音脚本
                  </span>
                </div>
                <p v-if="dialogueBusy" class="faint sca-audio-hint">正在读取台词…</p>
                <p v-else-if="dialogueError" class="sca-audio-error">{{ dialogueError }}</p>
                <p v-else-if="dialogue?.text" class="sca-dialogue-text">{{ dialogue.text }}</p>
                <p v-else class="faint sca-audio-hint">没有提取到台词（可能是纯音效）</p>
              </div>
            </div>

            <div class="sca-extra">
              <div class="sca-extra-title">
                <Icon name="audio" :size="13" />
                口型附加数据
              </div>

              <p v-if="!selected.hasExtra" class="faint sca-extra-empty">
                该条目没有口型附加数据（WAV 里没有 VDAT 块）。
              </p>
              <p v-else-if="detailBusy && !detail" class="faint sca-extra-empty">正在解码…</p>
              <div v-else-if="detailError" class="sca-error">
                <Icon name="alert" :size="14" />
                <span>{{ detailError }}</span>
              </div>
              <template v-else-if="detail">
                <div v-if="!detail.valid" class="sca-warn">
                  <Icon name="alert" :size="13" />
                  附加数据长度与头部计数不符，已尽量解码。
                </div>
                <div class="sca-extra-badges">
                  <span class="sca-tag">{{ detail.phonemes.length }} 个音素</span>
                  <span class="sca-tag muted">{{ detail.emphasis.length }} 个强调点</span>
                  <span v-if="detail.voiceDuck" class="sca-tag muted">voice_duck</span>
                  <span class="sca-tag muted mono">{{ detail.extraSize }} B</span>
                  <button
                    type="button"
                    class="sca-tag sca-ptable-trigger"
                    @mouseenter="openPhonemeTable"
                    @mouseleave="scheduleCloseTable"
                    @focus="openPhonemeTable"
                  >
                    <Icon name="info" :size="11" />
                    音素 ID 对照表
                  </button>
                </div>

                <template v-if="detail.phonemes.length">
                  <div class="sca-ipa mono">
                    <span
                      v-for="(p, i) in detail.phonemes"
                      :key="i"
                      class="sca-ipa-ph"
                      :class="{ on: activePhoneme === i }"
                      :title="`${p.ipa} ${fmtSec3(p.start)}–${fmtSec3(p.end)}`"
                    >
                      {{ p.ipa }}
                    </span>
                  </div>
                  <div class="sca-timeline" aria-hidden="true">
                    <span
                      v-for="(p, i) in detail.phonemes"
                      :key="i"
                      class="sca-seg"
                      :class="{ on: activePhoneme === i }"
                      :style="segStyle(p)"
                      :title="`${p.ipa} ${fmtSec3(p.start)}–${fmtSec3(p.end)}`"
                    />
                  </div>
                  <div class="sca-ph-list">
                    <div
                      v-for="(p, i) in detail.phonemes"
                      :key="i"
                      class="sca-ph-row"
                      :class="{ on: activePhoneme === i }"
                    >
                      <span class="sca-ph-idx mono">{{ i + 1 }}</span>
                      <span class="sca-ph-ipa">{{ p.ipa }}</span>
                      <span class="sca-ph-code mono">0x{{ p.code.toString(16).padStart(4, "0") }}</span>
                      <span class="sca-ph-time mono">
                        {{ fmtSec3(p.start) }} → {{ fmtSec3(p.end) }}
                      </span>
                    </div>
                  </div>
                </template>
                <p v-else class="faint sca-extra-empty">没有音素记录（空口型块）。</p>

                <template v-if="detail.emphasis.length">
                  <div class="sca-sub-title">强调点</div>
                  <div class="sca-ph-list">
                    <div v-for="(em, i) in detail.emphasis" :key="i" class="sca-ph-row">
                      <span class="sca-ph-idx mono">{{ i + 1 }}</span>
                      <span class="sca-ph-em-time mono">{{ fmtSec3(em.time) }} s</span>
                      <span class="sca-ph-code mono">权重 {{ em.weight }}</span>
                    </div>
                  </div>
                </template>

                <details class="sca-raw">
                  <summary>原始字节（{{ detail.extraSize }} B）</summary>
                  <code class="mono">{{ detail.extraHex }}</code>
                </details>
              </template>
            </div>
          </template>
        </aside>
      </div>
    </template>

    <!-- 音素 ID 对照表：Teleport 到 body，fixed 定位，免得被详情卡的滚动容器裁剪 -->
    <Teleport to="body">
      <div
        v-if="phonemeTableOpen"
        class="sca-ptable"
        :style="{ left: `${tablePos.left}px`, top: `${tablePos.top}px`, maxHeight: `${tablePos.maxHeight}px` }"
        @mouseenter="cancelCloseTable"
        @mouseleave="scheduleCloseTable"
      >
        <div class="sca-ptable-head">
          <span>音素 ID 对照表</span>
          <span class="faint">VDAT ID / 码点 / IPA</span>
        </div>
        <p v-if="phonemeTableBusy" class="faint sca-ptable-msg">正在读取…</p>
        <p v-else-if="phonemeTableError" class="sca-ptable-msg sca-ptable-err">{{ phonemeTableError }}</p>
        <div v-else class="sca-ptable-grid">
          <div class="sca-ptable-row sca-ptable-row-head">
            <span class="mono">ID</span>
            <span class="mono">码点</span>
            <span>IPA</span>
          </div>
          <div v-for="row in phonemeTable" :key="row.pid" class="sca-ptable-row">
            <span class="mono">{{ row.pid }}</span>
            <span class="mono">0x{{ row.code.toString(16).padStart(4, '0') }}</span>
            <span class="mono">{{ row.ipa }}</span>
          </div>
        </div>
      </div>
    </Teleport>
  </div>
</template>

<style scoped>
.sca {
  flex: 1 1 auto;
  min-height: 0;
  display: flex;
  flex-direction: column;
}

.spin {
  animation: sca-spin 0.9s linear infinite;
}

@keyframes sca-spin {
  to {
    transform: rotate(360deg);
  }
}

.sca-toolbar {
  flex: 0 0 auto;
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 10px;
  flex-wrap: wrap;
  margin-bottom: 10px;
}

.sca-tool-left {
  display: flex;
  align-items: center;
  gap: 9px;
  flex-wrap: wrap;
  min-width: 0;
  font-size: 11px;
}

.sca-tool-left .btn {
  flex: 0 0 auto;
}

.sca-path {
  min-width: 0;
  white-space: normal;
  overflow-wrap: anywhere;
  font-size: 10.5px;
  color: var(--text-3);
}

.sca-tool-right {
  display: flex;
  align-items: center;
  gap: 10px;
  flex-wrap: wrap;
  font-size: 10.5px;
}

.sca-error {
  display: flex;
  align-items: flex-start;
  gap: 7px;
  margin-bottom: 10px;
  padding: 9px 11px;
  border: 1px solid color-mix(in srgb, var(--danger) 35%, transparent);
  border-radius: 9px;
  background: var(--danger-soft);
  color: var(--danger);
  font-size: 11.5px;
  line-height: 1.6;
}

.sca-empty {
  flex: 1 1 auto;
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  gap: 6px;
  min-height: 220px;
  text-align: center;
  font-size: 12px;
  color: var(--text-2);
}

.sca-empty-mark {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  width: 46px;
  height: 46px;
  margin-bottom: 4px;
  border-radius: 14px;
  border: 1px dashed var(--border);
  background: var(--panel-2);
  color: var(--text-3);
}

.sca-empty .faint {
  font-size: 11px;
}

/* ---------- 汇总 ---------- */

.sca-summary {
  flex: 0 0 auto;
  margin-bottom: 10px;
  padding: 10px 12px;
  border: 1px solid var(--border);
  border-radius: 10px;
  background: var(--panel-2);
}

.sca-stats {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(92px, 1fr));
  gap: 7px;
}

.sca-stat {
  display: flex;
  flex-direction: column;
  gap: 2px;
  padding: 6px 8px;
  border: 1px solid var(--border);
  border-radius: 8px;
  background: var(--panel);
}

.sca-stat b {
  font-size: 13px;
  font-weight: 600;
  color: var(--text);
}

.sca-stat span {
  font-size: 10.5px;
  color: var(--text-3);
}

/* ---------- 筛选 ---------- */

.sca-filters {
  flex: 0 0 auto;
  display: flex;
  align-items: center;
  gap: 8px;
  flex-wrap: wrap;
  margin-bottom: 10px;
}

.sca-search {
  display: flex;
  align-items: center;
  gap: 6px;
  flex: 1 1 220px;
  max-width: 340px;
  height: 30px;
  padding: 0 9px;
  border: 1px solid var(--border);
  border-radius: 8px;
  background: var(--input-bg);
  color: var(--text-3);
}

.sca-search input {
  flex: 1 1 auto;
  min-width: 0;
  border: none;
  outline: none;
  background: transparent;
  color: var(--text);
  font-size: 11px;
}

.sca-clear {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  padding: 2px;
  border: none;
  border-radius: 4px;
  background: transparent;
  color: var(--text-3);
  cursor: pointer;
}

.sca-clear:hover {
  color: var(--text);
  background: var(--panel-2);
}

.sca-chips {
  display: flex;
  align-items: center;
  gap: 5px;
  flex-wrap: wrap;
}

.sca-chip {
  display: inline-flex;
  align-items: baseline;
  gap: 4px;
  padding: 4px 9px;
  border: 1px solid var(--border);
  border-radius: 999px;
  background: var(--panel-2);
  color: var(--text-2);
  font-size: 11px;
  cursor: pointer;
  transition: border-color 0.16s, background 0.16s, color 0.16s;
}

.sca-chip span {
  font-size: 10px;
  color: var(--text-3);
}

.sca-chip:hover {
  border-color: var(--accent-line, var(--border));
  color: var(--text);
}

.sca-chip.on {
  border-color: color-mix(in srgb, var(--accent) 45%, transparent);
  background: var(--accent-soft);
  color: var(--accent-text);
}

.sca-chip.on span {
  color: var(--accent-text);
}

.sca-count {
  margin-left: auto;
  font-size: 10.5px;
}

/* ---------- 列表 + 详情 ---------- */

.sca-body {
  flex: 1 1 auto;
  min-height: 0;
  display: grid;
  grid-template-columns: minmax(0, 1fr) 380px;
  gap: 12px;
}

@media (max-width: 1080px) {
  .sca-body {
    grid-template-columns: minmax(0, 1fr);
  }
  .sca-detail {
    max-height: 360px;
  }
}

.sca-list {
  display: flex;
  flex-direction: column;
  min-width: 0;
  min-height: 0;
  border: 1px solid var(--border);
  border-radius: 10px;
  background: var(--panel-2);
  overflow: hidden;
}

.sca-row {
  display: grid;
  grid-template-columns: 54px minmax(0, 1fr) 150px 62px 104px;
  align-items: center;
  gap: 8px;
  padding: 0 10px;
  min-height: 30px;
  font-size: 11px;
}

.sca-row-head {
  flex: 0 0 auto;
  border-bottom: 1px solid var(--border);
  background: var(--panel);
  color: var(--text-3);
  font-size: 10.5px;
  font-weight: 600;
}

.sca-sort {
  display: flex;
  align-items: center;
  gap: 4px;
  min-width: 0;
  padding: 0;
  border: none;
  background: transparent;
  color: inherit;
  font: inherit;
  text-align: left;
  cursor: pointer;
}

.sca-sort:hover,
.sca-sort.on {
  color: var(--text);
}

.sca-sort-arrow {
  flex: 0 0 auto;
  font-size: 9px;
  color: var(--text-3);
}

.sca-sort.on .sca-sort-arrow {
  color: var(--accent-text);
}

.sca-sort.c-dur {
  justify-content: flex-end;
  text-align: right;
}

.sca-rows {
  flex: 1 1 auto;
  min-height: 0;
  overflow-y: auto;
}

.sca-item {
  width: 100%;
  border: none;
  border-bottom: 1px solid color-mix(in srgb, var(--border) 55%, transparent);
  background: transparent;
  color: var(--text-2);
  text-align: left;
  cursor: pointer;
  transition: background 0.12s;
}

.sca-item:hover {
  background: color-mix(in srgb, var(--panel) 70%, transparent);
}

.sca-item.on {
  background: var(--accent-soft);
}

.sca-item.on .c-path {
  color: var(--accent-text);
}

.c-index {
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  font-size: 10.5px;
  color: var(--text-3);
}

.c-path {
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  font-size: 10.5px;
  color: var(--text-2);
}

.c-fmt {
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  font-size: 10.5px;
  color: var(--text-3);
}

.c-dur {
  font-size: 10.5px;
  color: var(--text-3);
  text-align: right;
}

.c-extra {
  display: flex;
  align-items: center;
  gap: 4px;
  min-width: 0;
  flex-wrap: wrap;
}

.sca-tag {
  display: inline-flex;
  align-items: center;
  padding: 1px 6px;
  border: 1px solid color-mix(in srgb, var(--accent) 35%, transparent);
  border-radius: 5px;
  background: var(--accent-soft);
  color: var(--accent-text);
  font-size: 10px;
  white-space: nowrap;
}

.sca-tag.muted {
  border-color: var(--border);
  background: var(--panel);
  color: var(--text-3);
}

.sca-ptable-trigger {
  gap: 3px;
  border-style: dashed;
  cursor: help;
}

.sca-ptable-trigger:hover {
  border-color: var(--accent);
  color: var(--accent-text);
}

/* 浮层 body 内定位，不跟随详情卡滚动；z-index 压过页面内容 */
.sca-ptable {
  position: fixed;
  z-index: 9995;
  width: 300px;
  /* max-height 由 openPhonemeTable 按视口空间算好后内联写入 */
  display: flex;
  flex-direction: column;
  padding: 9px 10px;
  border: 1px solid var(--border);
  border-radius: 9px;
  /* toast-bg 在各皮肤明暗主题下都是不透明的，玻璃感的 panel-2 会透出后面的字 */
  background: var(--toast-bg);
  box-shadow: var(--shadow-md);
  font-size: 11px;
}

.sca-ptable-head {
  display: flex;
  align-items: baseline;
  justify-content: space-between;
  gap: 8px;
  margin-bottom: 7px;
  font-size: 11.5px;
  font-weight: 600;
  color: var(--text-2);
}

.sca-ptable-head .faint {
  font-size: 10px;
  font-weight: 400;
}

.sca-ptable-msg {
  margin: 4px 0;
  font-size: 10.5px;
}

.sca-ptable-err {
  color: var(--danger);
}

.sca-ptable-grid {
  min-height: 0;
  overflow-y: auto;
}

.sca-ptable-row {
  display: grid;
  grid-template-columns: 1fr 1.2fr 1fr;
  gap: 8px;
  padding: 2px 4px;
  border-bottom: 1px solid color-mix(in srgb, var(--border) 50%, transparent);
  color: var(--text-2);
  line-height: 1.5;
}

.sca-ptable-row:last-child {
  border-bottom: none;
}

.sca-ptable-row-head {
  position: sticky;
  top: 0;
  z-index: 1;
  background: var(--toast-bg);
  color: var(--text-3);
  font-size: 10px;
  font-weight: 600;
}

.sca-tag.bad {
  border-color: color-mix(in srgb, var(--danger) 35%, transparent);
  background: var(--danger-soft);
  color: var(--danger);
}

.sca-nolist {
  padding: 26px 12px;
  text-align: center;
  font-size: 11.5px;
  color: var(--text-3);
}

.sca-pager {
  flex: 0 0 auto;
  display: flex;
  align-items: center;
  justify-content: center;
  gap: 8px;
  padding: 6px 10px;
  border-top: 1px solid var(--border);
  background: var(--panel);
}

.sca-page-no {
  min-width: 64px;
  text-align: center;
  font-size: 10.5px;
  color: var(--text-2);
}

.sca-pager-hint {
  font-size: 10px;
}

/* ---------- 详情 ---------- */

.sca-detail {
  min-width: 0;
  min-height: 0;
  overflow-y: auto;
  /* 内容高度在切换条目时会多次变化：关掉浏览器滚动锚定、常驻滚动条槽，避免滚动条来回抽搐 */
  overflow-anchor: none;
  scrollbar-gutter: stable;
  padding: 11px 12px;
  border: 1px solid var(--border);
  border-radius: 10px;
  background: var(--panel-2);
}

/* 切换条目时保留上一条内容直到新的就绪，用半透明提示「更新中」而不是塌缩成空白 */
.sca-detail-refreshing > :not(.sca-detail-head) {
  opacity: 0.45;
  transition: opacity 0.12s ease;
}

.sca-detail-empty {
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  gap: 5px;
  min-height: 180px;
  text-align: center;
  font-size: 11.5px;
  color: var(--text-2);
}

.sca-detail-empty .faint {
  font-size: 10.5px;
}

.sca-detail-head {
  display: flex;
  align-items: flex-start;
  justify-content: space-between;
  gap: 8px;
  margin-bottom: 9px;
}

.sca-detail-path {
  min-width: 0;
  padding: 0;
  border: none;
  background: none;
  text-align: left;
  cursor: pointer;
  font-size: 10.5px;
  line-height: 1.5;
  color: var(--text);
  word-break: break-all;
}

.sca-detail-path:hover {
  color: var(--accent-text, var(--accent));
  text-decoration: underline;
}

.sca-audio {
  margin-bottom: 10px;
  padding: 8px 10px;
  border: 1px solid var(--border);
  border-radius: 8px;
  background: var(--panel);
}

.sca-audio-title {
  display: flex;
  align-items: center;
  gap: 6px;
  margin-bottom: 6px;
  font-size: 11.5px;
  font-weight: 600;
  color: var(--text-2);
}

.sca-audio-title .link {
  margin-left: auto;
  font-size: 10.5px;
  font-weight: 400;
}

.sca-audio-native {
  display: none;
}

.sca-audio-player {
  display: flex;
  align-items: center;
  gap: 6px;
  width: 100%;
  min-width: 0;
}

.sca-audio-btn {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  flex: 0 0 24px;
  width: 24px;
  height: 24px;
  padding: 0;
  border: 1px solid var(--border);
  border-radius: 6px;
  background: var(--panel-2);
  color: var(--text-2);
  cursor: pointer;
}

.sca-audio-btn:hover {
  color: var(--text);
  border-color: var(--accent-line, var(--border));
}

.sca-audio-btn.muted {
  color: var(--text-3);
  opacity: 0.6;
}

.sca-audio-time {
  flex: 0 0 auto;
  font-size: 10.5px;
  color: var(--text-2);
}

.sca-audio-seek {
  flex: 1 1 auto;
  min-width: 0;
  height: 4px;
  accent-color: var(--accent);
  cursor: pointer;
}

.sca-audio-volume {
  flex: 0 0 46px;
  width: 46px;
  height: 4px;
  accent-color: var(--accent);
  cursor: pointer;
}

.sca-audio-hint,
.sca-audio-error {
  margin: 0;
  font-size: 10.5px;
  line-height: 1.5;
}

.sca-audio-error {
  color: var(--danger);
}

.sca-dialogue {
  margin-top: 8px;
  padding-top: 7px;
  border-top: 1px dashed var(--border);
}

.sca-dialogue-head {
  display: flex;
  align-items: center;
  gap: 6px;
  margin-bottom: 4px;
  font-size: 10.5px;
  color: var(--text-3);
}

.sca-dialogue-src {
  margin-left: auto;
  padding: 1px 6px;
  border: 1px solid var(--border);
  border-radius: 5px;
  color: var(--text-2);
  font-size: 10px;
}

.sca-dialogue-text {
  margin: 0;
  font-size: 11.5px;
  line-height: 1.55;
  color: var(--text);
  white-space: pre-wrap;
  word-break: break-word;
}

.sca-fields {
  margin: 0 0 10px;
  padding: 8px 10px;
  border: 1px solid var(--border);
  border-radius: 8px;
  background: var(--panel);
  display: grid;
  gap: 5px;
}

.sca-fields > div {
  display: flex;
  align-items: baseline;
  gap: 8px;
  font-size: 11px;
}

.sca-fields dt {
  flex: 0 0 74px;
  color: var(--text-3);
}

.sca-fields dd {
  margin: 0;
  min-width: 0;
  color: var(--text-2);
  word-break: break-all;
}

.sca-extra {
  padding-top: 9px;
  border-top: 1px dashed var(--border);
}

.sca-extra-title {
  display: flex;
  align-items: center;
  gap: 6px;
  margin-bottom: 7px;
  font-size: 11.5px;
  font-weight: 600;
  color: var(--text-2);
}

.sca-extra-empty {
  font-size: 11px;
  line-height: 1.6;
}

.sca-warn {
  display: flex;
  align-items: flex-start;
  gap: 6px;
  margin-bottom: 7px;
  padding: 6px 8px;
  border: 1px solid color-mix(in srgb, var(--warn, #d39b28) 40%, transparent);
  border-radius: 7px;
  background: var(--warn-soft, var(--panel));
  color: var(--text-2);
  font-size: 10.5px;
  line-height: 1.5;
}

.sca-extra-badges {
  display: flex;
  flex-wrap: wrap;
  gap: 4px 5px;
  margin-bottom: 8px;
}

.sca-ipa {
  margin-bottom: 7px;
  padding: 6px 8px;
  border: 1px solid var(--border);
  border-radius: 7px;
  background: var(--panel);
  font-size: 11px;
  line-height: 1.7;
  color: var(--text);
  word-break: break-word;
}

.sca-ipa-ph {
  display: inline-block;
  margin-right: 0.32em;
  padding: 0 2px;
  border-radius: 3px;
  transition: background 0.1s, color 0.1s;
}

.sca-ipa-ph.on {
  background: var(--accent-soft);
  color: var(--accent-text);
  box-shadow: inset 0 0 0 1px color-mix(in srgb, var(--accent) 45%, transparent);
}

.sca-timeline {
  position: relative;
  height: 14px;
  margin-bottom: 8px;
  border-radius: 5px;
  border: 1px solid var(--border);
  background: var(--panel);
  overflow: hidden;
}

.sca-seg {
  position: absolute;
  top: 2px;
  bottom: 2px;
  border-radius: 2px;
  background: color-mix(in srgb, var(--accent) 55%, transparent);
}

.sca-seg:nth-child(even) {
  background: color-mix(in srgb, var(--accent) 28%, transparent);
}

.sca-seg.on {
  background: var(--accent);
  box-shadow: 0 0 0 1px color-mix(in srgb, var(--accent) 70%, transparent);
}

.sca-ph-list {
  max-height: 190px;
  overflow-y: auto;
  margin-bottom: 8px;
  border: 1px solid var(--border);
  border-radius: 7px;
  background: var(--panel);
}

.sca-ph-row {
  display: flex;
  align-items: center;
  gap: 7px;
  padding: 3px 8px;
  border-bottom: 1px solid color-mix(in srgb, var(--border) 45%, transparent);
  font-size: 10.5px;
}

.sca-ph-row:last-child {
  border-bottom: none;
}

.sca-ph-row.on {
  background: var(--accent-soft);
}

.sca-ph-row.on .sca-ph-ipa,
.sca-ph-row.on .sca-ph-code,
.sca-ph-row.on .sca-ph-time {
  color: var(--accent-text);
}

.sca-ph-idx {
  flex: 0 0 22px;
  color: var(--text-3);
}

.sca-ph-ipa {
  flex: 0 0 34px;
  font-size: 12px;
  color: var(--text);
  white-space: nowrap;
}

.sca-ph-em-time {
  flex: 0 0 58px;
  color: var(--text);
  white-space: nowrap;
}

.sca-ph-code {
  flex: 0 0 auto;
  color: var(--text-3);
}

.sca-ph-time {
  margin-left: auto;
  color: var(--text-2);
  white-space: nowrap;
}

.sca-sub-title {
  margin: 4px 0 6px;
  font-size: 11px;
  font-weight: 600;
  color: var(--text-2);
}

.sca-raw {
  margin-top: 6px;
  font-size: 10.5px;
  color: var(--text-3);
}

.sca-raw summary {
  cursor: pointer;
  user-select: none;
  padding: 3px 0;
}

.sca-raw code {
  display: block;
  margin-top: 5px;
  padding: 7px 8px;
  max-height: 140px;
  overflow-y: auto;
  border: 1px solid var(--border);
  border-radius: 7px;
  background: var(--panel);
  font-size: 10px;
  line-height: 1.6;
  color: var(--text-2);
  word-break: break-all;
  white-space: normal;
}
</style>
