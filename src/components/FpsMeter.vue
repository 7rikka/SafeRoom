<script setup lang="ts">
import { computed, onBeforeUnmount, ref, watch } from "vue";
import { api } from "@/api";
import { useLibrary } from "@/composables/useLibrary";
import type { PerfSnapshot } from "@/types";

/**
 * 标题栏左侧的性能读数条（设置 → 外观 →「性能检测」开关）。
 *
 * 帧率用 requestAnimationFrame 数帧：它数的就是「这台机器把一帧画出来」的节奏。
 * 主线程被大列表卡住、或者合成器跟不上，读数立刻掉下来；空闲时它会老老实实报
 * 显示器的刷新率（60 / 144），不会假装更高。
 *
 * CPU / 内存 / GPU 由后端 `perf_snapshot` 采集本进程树（主进程 + 它派生的
 * msedgewebview2.exe 子进程）的占用，每 1.5 秒轮询一次；每 250ms 才结算一次
 * 帧率，每个 rAF 都 setState 的话计数器自己就成了掉帧的原因。
 * 标题取最近 1 秒的均值（数字不跳），曲线留 6 秒 —— 刚卡的那一下能从折线里看出来。
 *
 * 悬停读数条会弹出一张小卡片（Teleport 到 body）：标题栏的 `.perf` 带 overflow
 * 裁剪、标题栏本身也有层叠上下文，卡片留在里面会被裁掉或被别的页面盖住。
 */

const { showFps: fpsShown } = useLibrary();

const SAMPLE_MS = 250;
/** 24 × 250ms = 6 秒 */
const KEEP = 24;
/** 标题用最近 1 秒（4 个采样）的均值 */
const SMOOTH = 4;
/** 后端性能采样间隔：后端一次采样本身要 200ms，1.5 秒一轮足够看清趋势 */
const PERF_MS = 1500;
/** 悬浮卡片宽度（用于贴边时夹取左坐标），和 CSS 里的 width 保持一致 */
const CARD_W = 236;

/* viewBox 的宽是个「任意单位」：横轴靠 flex 撑满剩下的宽度（preserveAspectRatio=none，
   两侧缩放只差一点点，线粗看不出来），这样窗口多宽、字号多大都不会缩成一小截 */
const SPARK_W = 100;
const SPARK_H = 13;

const samples = ref<number[]>([]);
const headline = ref(0);
const snap = ref<PerfSnapshot | null>(null);

const cpuPct = computed(() => snap.value?.cpuPct ?? null);
const memMb = computed(() => snap.value?.memMb ?? null);
const gpuPct = computed(() => snap.value?.gpuPct ?? null);

/* ---------------- 悬浮小卡片 ---------------- */

const rootEl = ref<HTMLElement | null>(null);
const cardOpen = ref(false);
const cardPos = ref({ left: 0, top: 0 });
let hideTimer: number | null = null;

function clearHideTimer() {
  if (hideTimer !== null) {
    window.clearTimeout(hideTimer);
    hideTimer = null;
  }
}

function openCard() {
  clearHideTimer();
  const el = rootEl.value;
  if (!el) return;
  const r = el.getBoundingClientRect();
  const maxLeft = Math.max(8, window.innerWidth - CARD_W - 8);
  cardPos.value = {
    left: Math.max(8, Math.min(r.left, maxLeft)),
    top: r.bottom + 6,
  };
  cardOpen.value = true;
}

/** 延迟收起：鼠标从读数条移到卡片上时留一段「过桥」时间，不然刚移出去就没了 */
function closeCard() {
  clearHideTimer();
  hideTimer = window.setTimeout(() => {
    cardOpen.value = false;
    hideTimer = null;
  }, 140);
}

let raf = 0;
let frames = 0;
let winStart = 0;
let lastTs = 0;
let perfTimer: number | null = null;
let perfBusy = false;

function reset() {
  samples.value = [];
  headline.value = 0;
  frames = 0;
  winStart = 0;
  lastTs = 0;
}

function resetPerf() {
  snap.value = null;
}

function push(value: number) {
  const next = samples.value.length >= KEEP ? samples.value.slice(1) : samples.value.slice();
  next.push(value);
  samples.value = next;
  const tail = next.slice(-SMOOTH);
  headline.value = Math.round(tail.reduce((sum, v) => sum + v, 0) / tail.length);
}

function tick(ts: number) {
  raf = requestAnimationFrame(tick);
  /* 窗口最小化 / 切到别的应用再回来，第一帧的间隔会长得离谱，
     计进去就是一次假的「卡死」——直接重开一个采样窗口 */
  if (!lastTs) {
    lastTs = ts;
    winStart = ts;
    return;
  }
  const dt = ts - lastTs;
  lastTs = ts;
  if (dt > 400) {
    winStart = ts;
    frames = 0;
    return;
  }
  frames += 1;
  const span = ts - winStart;
  if (span < SAMPLE_MS) return;
  push((frames * 1000) / span);
  frames = 0;
  winStart = ts;
}

async function pollPerf() {
  if (perfBusy) return;
  perfBusy = true;
  try {
    snap.value = await api.perfSnapshot();
  } catch {
    /* 采集失败（非 Windows / 权限）就留上一帧读数，不打扰用户 */
  } finally {
    perfBusy = false;
  }
}

function start() {
  reset();
  resetPerf();
  raf = requestAnimationFrame(tick);
  void pollPerf();
  perfTimer = window.setInterval(() => void pollPerf(), PERF_MS);
}

function stop() {
  cancelAnimationFrame(raf);
  raf = 0;
  if (perfTimer !== null) {
    window.clearInterval(perfTimer);
    perfTimer = null;
  }
  clearHideTimer();
  cardOpen.value = false;
  reset();
  resetPerf();
}

watch(fpsShown, (on) => (on ? start() : stop()), { immediate: true });
onBeforeUnmount(stop);

/**
 * 折线：满帧时贴着上方，掉帧才往下走（下限按 60 算，免得小抖动被放大成锯齿）。
 * 峰值留 5% 余量、上下各留 1.5px——不然满帧那条线正好压在边框上被裁掉半根，看着像没有。
 * 横轴按「已有几个采样」铺满整条：刚开始只有两三个点时右对齐会缩成一小截短线。
 */
const sparkPoints = computed(() => {
  const list = samples.value;
  if (list.length < 2) return "";
  const scale = Math.max(60, ...list) * 1.05;
  const pad = 1.5;
  const usable = SPARK_H - pad * 2;
  const step = SPARK_W / (list.length - 1);
  return list
    .map((v, i) => {
      const x = i * step;
      const y = SPARK_H - pad - (Math.min(v, scale) / scale) * usable;
      return `${x.toFixed(1)},${y.toFixed(1)}`;
    })
    .join(" ");
});

const tone = computed(() => {
  if (!samples.value.length) return "idle";
  if (headline.value >= 50) return "good";
  if (headline.value >= 30) return "slow";
  return "bad";
});

const label = computed(() => (headline.value > 0 ? String(headline.value) : "—"));
const cpuText = computed(() => (cpuPct.value === null ? "—" : `${Math.round(cpuPct.value)}%`));
const memText = computed(() =>
  memMb.value === null ? "—" : memMb.value >= 1024 ? `${(memMb.value / 1024).toFixed(1)}G` : `${Math.round(memMb.value)}M`,
);
const gpuText = computed(() => (gpuPct.value === null ? "—" : `${Math.round(gpuPct.value)}%`));

/* ---------------- 卡片内容 ---------------- */

function fmtPct(v: number | null | undefined): string {
  return v == null ? "—" : `${Math.round(v)}%`;
}

function fmtMem(v: number | null | undefined): string {
  if (v == null) return "—";
  return v >= 1024 ? `${(v / 1024).toFixed(2)} GB` : `${Math.round(v)} MB`;
}

/** 卡片里的帧率行：最近 1 秒均值 + 6 秒内最低 */
const fpsLow = computed(() => {
  const list = samples.value;
  if (!list.length) return null;
  return Math.round(Math.min(...list));
});

const procSub = computed(() => {
  const s = snap.value;
  if (!s) return "正在采集…";
  return `主进程 1 · WebView2 ${s.webview2Count}`;
});

const cpuSub = computed(() => {
  const s = snap.value;
  if (!s) return "";
  return `主进程 ${fmtPct(s.mainCpuPct)} · WebView2 ${fmtPct(s.webview2CpuPct)}`;
});

const memSub = computed(() => {
  const s = snap.value;
  if (!s) return "";
  return `主进程 ${fmtMem(s.mainMemMb)} · WebView2 ${fmtMem(s.webview2MemMb)}`;
});
</script>

<template>
  <div
    v-if="fpsShown"
    ref="rootEl"
    class="perf"
    @mouseenter="openCard"
    @mouseleave="closeCard"
  >
    <span class="perf-fps" :class="tone">
      <svg
        class="spark"
        :viewBox="`0 0 ${SPARK_W} ${SPARK_H}`"
        preserveAspectRatio="none"
        aria-hidden="true"
      >
        <polyline v-if="sparkPoints" :points="sparkPoints" />
      </svg>
      <b>{{ label }}</b>
      <span class="unit">fps</span>
    </span>
    <span class="perf-metric">
      <em>CPU</em><b>{{ cpuText }}</b>
    </span>
    <span class="perf-metric">
      <em>MEM</em><b>{{ memText }}</b>
    </span>
    <span class="perf-metric">
      <em>GPU</em><b>{{ gpuText }}</b>
    </span>

    <Teleport to="body">
      <Transition name="perf-pop">
        <div
          v-if="cardOpen"
          class="perf-card"
          :style="{ left: `${cardPos.left}px`, top: `${cardPos.top}px` }"
          role="tooltip"
          @mouseenter="openCard"
          @mouseleave="closeCard"
        >
          <div class="pc-head">
            <span>性能统计</span>
            <span class="pc-live" aria-hidden="true" />
          </div>

          <div class="pc-row">
            <span class="pc-label">帧率</span>
            <div class="pc-val">
              <b>{{ headline > 0 ? `${headline} fps` : "—" }}</b>
              <small v-if="fpsLow !== null">6 秒内最低 {{ fpsLow }} fps</small>
            </div>
          </div>

          <div class="pc-row">
            <span class="pc-label">进程</span>
            <div class="pc-val">
              <b>{{ snap ? `共 ${snap.processCount} 个` : "—" }}</b>
              <small>{{ procSub }}</small>
            </div>
          </div>

          <div class="pc-row">
            <span class="pc-label">CPU</span>
            <div class="pc-val">
              <b>{{ fmtPct(cpuPct) }}</b>
              <small v-if="snap">{{ cpuSub }}</small>
            </div>
          </div>

          <div class="pc-row">
            <span class="pc-label">内存</span>
            <div class="pc-val">
              <b>{{ fmtMem(memMb) }}</b>
              <small v-if="snap">{{ memSub }}</small>
            </div>
          </div>

          <div class="pc-row">
            <span class="pc-label">GPU</span>
            <div class="pc-val">
              <b>{{ fmtPct(gpuPct) }}</b>
              <small v-if="snap">{{ gpuPct === null ? "未取到 GPU 计数器" : "含 WebView2 子进程" }}</small>
            </div>
          </div>
        </div>
      </Transition>
    </Teleport>
  </div>
</template>

<style scoped>
.perf {
  display: flex;
  align-items: center;
  gap: 5px;
  min-width: 0;
  margin: 0 4px;
  padding: 2px 5px;
  border-radius: 8px;
  color: var(--text-3);
  font-size: 10.5px;
  font-variant-numeric: tabular-nums;
  cursor: default;
  user-select: none;
  white-space: nowrap;
}

.perf-fps {
  display: flex;
  align-items: center;
  gap: 4px;
}

.perf-fps b {
  font-size: 12px;
  font-weight: 650;
  color: var(--text-2);
}

.perf-fps .unit {
  letter-spacing: 0.3px;
}

.perf-metric {
  display: inline-flex;
  align-items: center;
  gap: 2px;
}

.perf-metric em {
  font-style: normal;
  opacity: 0.85;
}

.perf-metric b {
  font-weight: 600;
  color: var(--text-2);
}

.spark {
  flex: none;
  width: 22px;
  height: 12px;
  overflow: visible;
}

.spark polyline {
  fill: none;
  stroke: var(--text-2);
  stroke-width: 1.2;
  stroke-linejoin: round;
  stroke-linecap: round;
  opacity: 0.7;
}

/* 掉到 50 以下才变色：平时它是条安静的读数，不该一直在标题栏里喊 */
.perf-fps.slow b {
  color: var(--warn-text);
}

.perf-fps.slow .spark polyline {
  stroke: var(--warn);
  opacity: 0.8;
}

.perf-fps.bad b {
  color: var(--danger-text);
}

.perf-fps.bad .spark polyline {
  stroke: var(--danger);
  opacity: 0.9;
}

/* ---------- 悬浮小卡片 ---------- */

.perf-card {
  position: fixed;
  z-index: 5300;
  width: 236px;
  padding: 9px 11px 10px;
  border-radius: 11px;
  border: 1px solid var(--border-strong);
  /* 雾璃的 --panel 是半透明玻璃，悬浮卡片下面会透出页面文字；
     --panel-solid 是实底色（留白没定义它，退回 --panel 本身就是实色） */
  background: var(--panel-solid, var(--panel));
  box-shadow: var(--shadow-lg);
  color: var(--text-2);
  font-size: 11.5px;
  font-variant-numeric: tabular-nums;
  user-select: none;
}

.pc-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  margin-bottom: 6px;
  padding-bottom: 6px;
  border-bottom: 1px solid var(--border);
  color: var(--text-3);
  font-size: 10.5px;
  letter-spacing: 0.4px;
}

.pc-live {
  width: 6px;
  height: 6px;
  border-radius: 50%;
  background: var(--ok, #3ba55d);
  box-shadow: 0 0 0 3px color-mix(in srgb, var(--ok, #3ba55d) 18%, transparent);
}

.pc-row {
  display: flex;
  align-items: flex-start;
  justify-content: space-between;
  gap: 10px;
  padding: 3.5px 0;
}

.pc-label {
  flex: none;
  color: var(--text-3);
  line-height: 16px;
}

.pc-val {
  display: flex;
  flex-direction: column;
  align-items: flex-end;
  gap: 1px;
  min-width: 0;
  text-align: right;
}

.pc-val b {
  font-size: 12px;
  font-weight: 650;
  color: var(--text);
  line-height: 16px;
}

.pc-val small {
  font-size: 10px;
  color: var(--text-3);
  line-height: 13px;
  white-space: nowrap;
}

.perf-pop-enter-active,
.perf-pop-leave-active {
  transition:
    opacity 0.12s ease,
    transform 0.12s cubic-bezier(0.22, 0.61, 0.36, 1);
}

.perf-pop-enter-from,
.perf-pop-leave-to {
  opacity: 0;
  transform: translateY(-3px);
}

@media (prefers-reduced-motion: reduce) {
  .perf-pop-enter-active,
  .perf-pop-leave-active {
    transition: none;
  }
}
</style>
