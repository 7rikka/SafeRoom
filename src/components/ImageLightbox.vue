<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch } from "vue";
import Icon from "@/components/Icon.vue";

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
});
onBeforeUnmount(() => {
  document.body.style.overflow = prevOverflow;
  window.removeEventListener("keydown", onKey);
});
</script>

<template>
  <Teleport to="body">
    <div class="lightbox" role="dialog" aria-modal="true" :aria-label="alt ? `${alt} 大图预览` : '大图预览'">
      <!-- 点空白处关闭；点图片本身不关，免得想细看时手一抖就没了 -->
      <div class="lb-backdrop" @click="emit('close')" />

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
        <img v-if="!failed" :src="current" :alt="alt ? `${alt} ${index + 1}` : `预览图 ${index + 1}`" @load="loaded = true" @error="failed = true" />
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

      <div v-if="count > 1" class="lb-count">{{ index + 1 }} / {{ count }}</div>
    </div>
  </Teleport>
</template>

<style scoped>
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
  max-width: calc(100vw - 128px);
  max-height: calc(100vh - 110px);
  object-fit: contain;
  border-radius: 6px;
  box-shadow: 0 18px 48px rgba(0, 0, 0, 0.55);
  display: block;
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

.lb-count {
  position: absolute;
  left: 50%;
  bottom: 20px;
  transform: translateX(-50%);
  padding: 3px 10px;
  border-radius: 999px;
  font-size: 11.5px;
  font-variant-numeric: tabular-nums;
  color: rgba(255, 255, 255, 0.9);
  background: rgba(24, 26, 30, 0.72);
  border: 1px solid rgba(255, 255, 255, 0.18);
  backdrop-filter: blur(6px);
}
</style>
