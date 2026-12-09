<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch } from "vue";
import { api, toMessage } from "@/api";
import Icon from "@/components/Icon.vue";
import { useToast } from "@/composables/useToast";

/**
 * 大图预览：把缩略图点开，用整块窗口看原图，左右键切换上一张/下一张。
 *
 * 之所以单独做一个组件：工坊截图、MOD 封面以后都要「点开看大图」，
 * 各写一份的话键盘、遮罩、滚动锁的细节会散得到处都是。
 */
const props = defineProps<{
  /** 全部图片地址（调用方负责拼好想要的尺寸） */
  urls: string[];
  /** 当前第几张，0 起 */
  index: number;
  /** 无障碍描述前缀，例如 MOD 标题 */
  alt?: string;
}>();

const emit = defineEmits<{ close: []; change: [index: number] }>();

const count = computed(() => props.urls.length);
const current = computed(() => props.urls[props.index] ?? "");
const failed = ref(false);
const loaded = ref(false);

/** 原图像素尺寸，`<img>` 的 load 事件里拿到 */
const natural = ref<{ w: number; h: number } | null>(null);

/**
 * 舞台尺寸：宽 88vw、高 80vh。
 *
 * 以前只给 `max-width/max-height`，图小的时候（工坊封面常见 400×400）
 * 就按原始像素 1:1 摆着，在 1080p 窗口里只有一小块，看着像没加载完。
 * 现在统一「按比例放大/缩小到刚好塞进这个舞台」：
 * - 比例用 `min(宽比, 高比)`，单边先到边，绝不非等比拉伸；
 * - 小图允许放大，但最多 2 倍——再往上就是糊，不如老实显示原尺寸。
 *
 * 尺寸用**布局坐标**算，而且要除掉 `html { zoom }`：
 * `innerWidth/innerHeight` 与 `clientWidth/clientHeight` 都是窗口尺寸（860），
 * 而带 `zoom: 1.25` 的布局实际可用高度只有 860/1.25 = 688，
 * 按窗口尺寸算 80% 会正好铺满整屏、角标压到图上。
 */
const MAX_W = 0.88;
const MAX_H = 0.8;
const MAX_UPSCALE = 2;

function readViewport() {
  const root = document.documentElement;
  const z = Number.parseFloat(getComputedStyle(root).zoom || "1");
  const zoom = Number.isFinite(z) && z > 0 ? z : 1;
  return {
    w: (root.clientWidth || window.innerWidth) / zoom,
    h: (root.clientHeight || window.innerHeight) / zoom,
  };
}

const viewport = ref(readViewport());

const size = computed(() => {
  const n = natural.value;
  if (!n || !n.w || !n.h) return null;
  const fit = Math.min((viewport.value.w * MAX_W) / n.w, (viewport.value.h * MAX_H) / n.h);
  const scale = Math.min(fit, MAX_UPSCALE);
  return { w: Math.round(n.w * scale), h: Math.round(n.h * scale), scale };
});

/** 角标里的原图尺寸：让「方图」看得出是原图就这样，不是被裁成方的 */
const naturalText = computed(() => (natural.value ? `${natural.value.w} × ${natural.value.h}` : ""));

/* ---------------- 文件大小 / 保存 ---------------- */

const toast = useToast();
/** 当前这张图的字节数；HEAD 拿不到就保持 null，界面上不显示 */
const bytes = ref<number | null>(null);
const saving = ref(false);

function formatBytes(n: number): string {
  if (n < 1024) return `${n} B`;
  if (n < 1024 * 1024) return `${(n / 1024).toFixed(0)} KB`;
  return `${(n / 1024 / 1024).toFixed(2)} MB`;
}

const bytesText = computed(() => (bytes.value ? formatBytes(bytes.value) : ""));

/**
 * 要存的是**原图**：`urls` 里给的是拼好尺寸的地址（`?imw=1920…`），
 * 拿去保存等于存了张二次压缩的图，所以去掉查询参数再下。
 */
const originalUrl = computed(() => current.value.split("?")[0]);

/**
 * 请求序号：HEAD 是异步的，上一张的响应完全可能在换图之后才回来。
 * 没有这个序号的话，快速按左右键时底栏会一闪而过别人的文件大小。
 */
let sizeSeq = 0;

async function loadSize() {
  const url = originalUrl.value;
  const seq = ++sizeSeq;
  bytes.value = null;
  if (!url) return;
  try {
    const n = await api.imageMeta(url);
    // 期间换过图（或关掉又打开），这次结果作废
    if (seq !== sizeSeq) return;
    bytes.value = n;
  } catch {
    // 大小只是附加信息，拿不到不该打断看图
    if (seq === sizeSeq) bytes.value = null;
  }
}

async function save() {
  if (saving.value) return;
  saving.value = true;
  try {
    // 文件名：标题 + 序号，扩展名交给后端兜底成 .jpg
    const base = (props.alt ?? "saferoom").replace(/[\\/:*?"<>|]/g, "").trim() || "saferoom";
    const result = await api.saveImage(originalUrl.value, `${base}-${props.index + 1}`);
    if (!result) return; // 用户取消，不提示
    if (typeof result.bytes === "number") bytes.value = result.bytes;
    toast.success(`已保存 ${formatBytes(result.bytes)} · ${result.path}`);
  } catch (err) {
    toast.error(toMessage(err));
  } finally {
    saving.value = false;
  }
}

function onImgLoad(e: Event) {
  const img = e.target as HTMLImageElement;
  natural.value = { w: img.naturalWidth, h: img.naturalHeight };
  loaded.value = true;
}

function onResize() {
  viewport.value = readViewport();
}

/** 首尾相接：最后一张按右回到第一张，作者不太可能在意「到头了」这件事 */
function step(delta: number) {
  if (count.value < 2) return;
  emit("change", (props.index + delta + count.value) % count.value);
}

function onKey(e: KeyboardEvent) {
  if (e.key === "Escape") {
    e.preventDefault();
    emit("close");
  } else if (e.key === "ArrowLeft") {
    e.preventDefault();
    step(-1);
  } else if (e.key === "ArrowRight") {
    e.preventDefault();
    step(1);
  }
}

/** 换图后地址变了才需要重新判断加载失败 */
watch(current, () => {
  failed.value = false;
  loaded.value = false;
  natural.value = null;
  void loadSize();
  // 提前把左右两张拉进缓存，按方向键时不会先白一下
  for (const d of [-1, 1]) {
    if (count.value < 2) break;
    const url = props.urls[(props.index + d + count.value) % count.value];
    if (url) new Image().src = url;
  }
});

let prevOverflow = "";
onMounted(() => {
  // 大图铺满窗口时，底下列表还在跟着滚轮动会很难受
  prevOverflow = document.body.style.overflow;
  document.body.style.overflow = "hidden";
  window.addEventListener("keydown", onKey);
  window.addEventListener("resize", onResize);
  void loadSize();
});
onBeforeUnmount(() => {
  document.body.style.overflow = prevOverflow;
  window.removeEventListener("keydown", onKey);
  window.removeEventListener("resize", onResize);
});
</script>

<template>
  <Teleport to="body">
    <div class="lightbox" role="dialog" aria-modal="true" :aria-label="alt ? `${alt} 大图预览` : '大图预览'">
      <!-- 点空白处关闭；点图片本身不关，免得想细看时手一抖就没了 -->
      <!-- 图还没到之前铺纯黑：半透明遮罩会把底下的页面透上来，等几秒的加载期很难看 -->
      <div class="lb-backdrop" :class="{ pending: !loaded }" @click="emit('close')" />

      <button class="lb-close" title="关闭（Esc）" @click="emit('close')">
        <span aria-hidden="true">✕</span>
      </button>

      <button v-if="count > 1" class="lb-nav prev" title="上一张（←）" @click="step(-1)">
        <Icon name="chevronLeft" :size="22" />
      </button>
      <button v-if="count > 1" class="lb-nav next" title="下一张（→）" @click="step(1)">
        <Icon name="chevronRight" :size="22" />
      </button>

      <figure class="lb-figure">
        <!--
          新图没到位之前不能显示这张 <img>：换掉 src 后 Chromium 会继续画上一张的位图，
          于是「点下一张」的第一秒还是旧图，配着已经变纯黑的遮罩看着像没生效。
        -->
        <img
          v-if="!failed"
          :src="current"
          :alt="alt ? `${alt} ${index + 1}` : `预览图 ${index + 1}`"
          :class="{ ready: loaded }"
          :style="size ? { width: `${size.w}px`, height: `${size.h}px` } : undefined"
          @load="onImgLoad"
          @error="failed = true"
        />
        <div v-else class="lb-broken">这张图加载失败，可能被作者删掉了</div>
      </figure>

      <!-- 加载提示单独铺一层：图片没加载出来时 figure 是 0×0，挂在里面看不见 -->
      <div v-if="!loaded && !failed" class="lb-loading" role="status" aria-live="polite">
        <svg class="lb-spinner" viewBox="0 0 50 50" aria-hidden="true">
          <circle class="track" cx="25" cy="25" r="20" />
          <circle class="bar" cx="25" cy="25" r="20" />
        </svg>
        <p class="lb-loading-title">正在拉取高清大图…</p>
        <p class="lb-loading-sub">
          工坊原图通常有几 MB，网络慢时要等几秒；按 Esc 可以先关掉
        </p>
      </div>

      <!-- 图下方一条：序号 / 原图尺寸 / 文件大小 / 保存。看图时最常问的两件事都在这 -->
      <div class="lb-bar">
        <span v-if="count > 1" class="lb-pos">{{ index + 1 }} / {{ count }}</span>
        <span v-if="count > 1 && naturalText" class="lb-sep">·</span>
        <span v-if="naturalText" class="lb-dim">{{ naturalText }}</span>
        <!-- 文件大小要等 HEAD 回来（比图慢一两秒），直接蹦出来底栏会猛地变宽。
             用 grid 的 0fr → 1fr 展开 + 淡入，宽度按内容自己算，不用猜数字。 -->
        <span class="lb-size-wrap" :class="{ on: !!bytesText }">
          <span class="lb-size-inner">
            <span class="lb-sep">·</span>
            <span class="lb-size">{{ bytesText }}</span>
          </span>
        </span>
        <button
          class="lb-save"
          :disabled="saving || failed"
          title="把原图保存到本地"
          @click="save"
        >
          <Icon name="download" :size="13" />
          <span>{{ saving ? "保存中…" : "保存" }}</span>
        </button>
      </div>
    </div>
  </Teleport>
</template>

<style scoped>
/*
 * 大图预览只淡，不做位移：它是铺满全屏的一整块黑，跟着平移会露出下面的页面。
 * 由调用方的 `<Transition name="lb">` 驱动（两处调用各包一层）。
 */
.lb-enter-active {
  transition: opacity 0.16s ease;
}
.lb-leave-active {
  transition: opacity 0.12s ease;
  pointer-events: none;
}
.lb-enter-from,
.lb-leave-to {
  opacity: 0;
}

@media (prefers-reduced-motion: reduce) {
  .lb-enter-active,
  .lb-leave-active {
    transition-duration: 0.01ms;
  }
}

.lightbox {
  position: fixed;
  inset: 0;
  /* 高于确认框（75），低于 Toast（80）：预览大图时弹个提示还能看见 */
  z-index: 78;
  display: flex;
  align-items: center;
  justify-content: center;
  padding: 48px 64px 56px;
}

.lb-backdrop {
  position: absolute;
  inset: 0;
  /* 两套主题都用深色：看图时周围越暗越好，浅色遮罩会把图衬得发灰 */
  background: rgba(10, 11, 13, 0.88);
  backdrop-filter: blur(3px);
  transition: background 0.18s ease;
}

/* 图还在路上（工坊原图常常几 MB）：先铺纯黑，页面别透上来；
   图到了再淡回半透明，让遮罩里的模糊背景回到原来的观感 */
.lb-backdrop.pending {
  background: #000;
  backdrop-filter: none;
}

.lb-figure {
  position: relative;
  margin: 0;
  max-width: 100%;
  max-height: 100%;
  display: flex;
  align-items: center;
  justify-content: center;
}

.lb-figure img {
  /* 宽高由脚本按原比例算好（塞进 88% × 80% 的舞台），这里只兜底：
     图还没 load、拿不到 naturalWidth 时按原始像素排，别撑出窗口。
     用百分比而不是 vw/vh——vw/vh 不算 html 上的 zoom。 */
  max-width: 100%;
  max-height: 100%;
  object-fit: contain;
  border-radius: 6px;
  box-shadow: 0 18px 48px rgba(0, 0, 0, 0.55);
  display: block;
  /* 解码完成前整块透明：浏览器会留着上一张的位图，不藏起来就会「点下一张还是旧图」。
     尺寸在 load 的同一个 tick 里一起套上去，所以出现时不会先跳一下大小。 */
  opacity: 0;
  transition: opacity 0.16s ease;
}

.lb-figure img.ready {
  opacity: 1;
}

.lb-broken {
  padding: 40px 48px;
  border-radius: 8px;
  font-size: 13px;
  color: rgba(255, 255, 255, 0.72);
  background: rgba(255, 255, 255, 0.06);
  border: 1px dashed rgba(255, 255, 255, 0.22);
}

/* 加载态：圆形进度条转圈 + 一句人话，别让用户对着黑屏猜 */
.lb-loading {
  position: absolute;
  inset: 0;
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  gap: 6px;
  /* 只是提示，别挡住「点空白处关闭」 */
  pointer-events: none;
  color: rgba(255, 255, 255, 0.9);
}

.lb-spinner {
  width: 46px;
  height: 46px;
  margin-bottom: 4px;
  animation: lb-spin 0.9s linear infinite;
}

.lb-spinner circle {
  fill: none;
  stroke-width: 5;
}

.lb-spinner .track {
  stroke: rgba(255, 255, 255, 0.16);
}

.lb-spinner .bar {
  stroke: #fff;
  stroke-linecap: round;
  stroke-dasharray: 30 200;
  animation: lb-dash 1.5s ease-in-out infinite;
}

@keyframes lb-spin {
  to {
    transform: rotate(360deg);
  }
}

@keyframes lb-dash {
  0% {
    stroke-dasharray: 6 200;
  }
  55% {
    stroke-dasharray: 96 200;
  }
  100% {
    stroke-dasharray: 6 200;
  }
}

.lb-loading-title {
  margin: 0;
  font-size: 13px;
  letter-spacing: 0.02em;
}

.lb-loading-sub {
  margin: 0;
  font-size: 11.5px;
  color: rgba(255, 255, 255, 0.5);
}

.lb-close,
.lb-nav {
  position: absolute;
  display: grid;
  place-items: center;
  border-radius: 50%;
  border: 1px solid rgba(255, 255, 255, 0.2);
  background: rgba(24, 26, 30, 0.72);
  color: rgba(255, 255, 255, 0.88);
  cursor: pointer;
  backdrop-filter: blur(6px);
  transition: background 0.15s, color 0.15s;
}

.lb-close:hover,
.lb-nav:hover {
  background: rgba(48, 52, 58, 0.92);
  color: #fff;
}

.lb-close {
  top: 18px;
  right: 18px;
  width: 34px;
  height: 34px;
  font-size: 15px;
}

.lb-nav {
  top: 50%;
  transform: translateY(-50%);
  /* 图片是后画的（.lb-figure 在 DOM 里更靠后），不加 z-index 会被盖住 */
  z-index: 2;
  width: 48px;
  height: 48px;
  background: rgba(28, 31, 36, 0.86);
  border-color: rgba(255, 255, 255, 0.28);
  box-shadow: 0 8px 24px rgba(0, 0, 0, 0.45);
  transition: background 0.15s, color 0.15s, transform 0.15s, border-color 0.15s;
}

.lb-nav:hover {
  background: rgba(58, 62, 70, 0.95);
  border-color: rgba(255, 255, 255, 0.5);
}

.lb-nav.prev:hover {
  transform: translateY(-50%) translateX(-2px);
}

.lb-nav.next:hover {
  transform: translateY(-50%) translateX(2px);
}

.lb-nav.prev {
  left: 20px;
}

.lb-nav.next {
  right: 20px;
}

.lb-bar {
  position: absolute;
  left: 50%;
  bottom: 20px;
  transform: translateX(-50%);
  display: flex;
  align-items: center;
  gap: 7px;
  padding: 4px 6px 4px 12px;
  border-radius: 999px;
  font-size: 11.5px;
  font-variant-numeric: tabular-nums;
  color: rgba(255, 255, 255, 0.9);
  background: rgba(24, 26, 30, 0.78);
  border: 1px solid rgba(255, 255, 255, 0.18);
  backdrop-filter: blur(6px);
  white-space: nowrap;
}

.lb-pos {
  color: rgba(255, 255, 255, 0.95);
}

/* 大小这块平时收成 0 宽（元素留着才有的可过渡）：
   用 inline-grid 的 0fr → 1fr 做展开——列宽按内容自己算，
   不像 max-width 那样得猜一个上限（猜大了就前几毫秒撞顶，看着仍是「蹦出来」）。
   margin-left 抵掉父级的 gap，否则收起来也会空出 7px。 */
.lb-size-wrap {
  display: inline-grid;
  grid-template-columns: 0fr;
  overflow: hidden;
  margin-left: -7px;
  opacity: 0;
  transition: grid-template-columns 0.3s cubic-bezier(0.25, 0.46, 0.45, 0.94),
    opacity 0.24s ease, margin-left 0.3s ease;
}

.lb-size-wrap.on {
  grid-template-columns: 1fr;
  margin-left: 0;
  opacity: 1;
}

/* 0fr 下这层被压成 0 宽，内容得自己裁住，不然会溢出到「保存」上 */
.lb-size-inner {
  min-width: 0;
  overflow: hidden;
  display: inline-flex;
  align-items: center;
  gap: 7px;
  white-space: nowrap;
}

.lb-dim,
.lb-size {
  color: rgba(255, 255, 255, 0.62);
}

.lb-sep {
  color: rgba(255, 255, 255, 0.3);
}

.lb-save {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  margin-left: 2px;
  padding: 3px 9px;
  border-radius: 999px;
  border: 1px solid rgba(255, 255, 255, 0.2);
  background: rgba(255, 255, 255, 0.1);
  color: rgba(255, 255, 255, 0.92);
  font-size: 11.5px;
  cursor: pointer;
  transition: background 0.15s, border-color 0.15s;
}

.lb-save:hover:not(:disabled) {
  background: rgba(255, 255, 255, 0.2);
  border-color: rgba(255, 255, 255, 0.34);
}

.lb-save:disabled {
  opacity: 0.5;
  cursor: default;
}
</style>
