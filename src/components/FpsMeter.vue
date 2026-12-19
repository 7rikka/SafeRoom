<script setup lang="ts">
import { computed, onBeforeUnmount, ref, watch } from "vue";
import { useLibrary } from "@/composables/useLibrary";

/**
 * 标题栏左侧的帧率条（设置 → 外观 →「显示帧率」开关）。
 *
 * 为什么用 requestAnimationFrame 数帧：它数的就是「这台机器把一帧画出来」的节奏。
 * 主线程被大列表卡住（翻 4928 行那种）、或者合成器跟不上，读数立刻掉下来；
 * 空闲时它会老老实实报显示器的刷新率（60 / 144），不会假装更高。
 *
 * 每 250ms 才结算一次：每个 rAF 都 setState 的话，这个计数器自己就成了掉帧的原因。
 * 标题取最近 1 秒的均值（数字不跳），曲线留 6 秒 —— 刚卡的那一下能从折线里看出来。
 */

const { showFps: fpsShown } = useLibrary();

const SAMPLE_MS = 250;
/** 24 × 250ms = 6 秒 */
const KEEP = 24;
/** 标题用最近 1 秒（4 个采样）的均值 */
const SMOOTH = 4;

/* viewBox 的宽是个「任意单位」：横轴靠 flex 撑满剩下的宽度（preserveAspectRatio=none，
   两侧缩放只差一点点，线粗看不出来），这样窗口多宽、字号多大都不会缩成一小截 */
const SPARK_W = 100;
const SPARK_H = 13;

const samples = ref<number[]>([]);
const headline = ref(0);

let raf = 0;
let frames = 0;
let winStart = 0;
let lastTs = 0;

function reset() {
  samples.value = [];
  headline.value = 0;
  frames = 0;
  winStart = 0;
  lastTs = 0;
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

function start() {
  reset();
  raf = requestAnimationFrame(tick);
}

function stop() {
  cancelAnimationFrame(raf);
  raf = 0;
  reset();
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

/** 悬停才给的细节：1 秒均值 / 6 秒内最低 / 采样数 */
const hint = computed(() => {
  const list = samples.value;
  if (!list.length) return "正在测帧率…";
  const low = Math.round(Math.min(...list));
  return `最近 1 秒平均 ${headline.value} fps · 6 秒内最低 ${low} fps`;
});

const label = computed(() => (headline.value > 0 ? String(headline.value) : "—"));
</script>

<template>
  <div v-if="fpsShown" class="fps" :class="tone" :title="hint">
    <svg
      class="spark"
      :viewBox="`0 0 ${SPARK_W} ${SPARK_H}`"
      preserveAspectRatio="none"
      aria-hidden="true"
    >
      <polyline v-if="sparkPoints" :points="sparkPoints" />
    </svg>
    <b>{{ label }}</b>
    <span>fps</span>
  </div>
</template>

<style scoped>
.fps {
  display: flex;
  align-items: center;
  gap: 6px;
  /* 只在开着的时候占位；关掉时整块收起，标题栏左侧的 flex gap 跟着合拢，品牌位照原位不动 */
  margin: 0 6px;
  padding: 2px 8px;
  border-radius: 8px;
  color: var(--text-3);
  font-size: 11px;
  font-variant-numeric: tabular-nums;
  /* 一行纯读数：不响应点击（没有可点的东西），但要能悬停看明细 */
  cursor: default;
  user-select: none;
}

.fps b {
  font-size: 12px;
  font-weight: 650;
  color: var(--text-2);
}

.fps span {
  letter-spacing: 0.3px;
}

.spark {
  flex: 1 1 auto;
  min-width: 34px;
  height: 13px;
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
.fps.slow b {
  color: var(--warn-text);
}

.fps.slow .spark polyline {
  stroke: var(--warn);
  opacity: 0.8;
}

.fps.bad b {
  color: var(--danger-text);
}

.fps.bad .spark polyline {
  stroke: var(--danger);
  opacity: 0.9;
}
</style>
