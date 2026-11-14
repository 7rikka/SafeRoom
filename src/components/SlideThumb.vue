<script setup lang="ts">
import { onBeforeUnmount, onMounted, ref } from "vue";

/**
 * 分段控件（`.tabs` / `.seg`）的选中滑块。
 *
 * 用法：把它当容器的第一个子元素放进去，容器自己 `position: relative` 即可：
 *
 *   <div class="seg"><SlideThumb /><button class="seg-btn active">…</button></div>
 *
 * 它自己去找容器里的 `.active`，位置用 offsetLeft/offsetTop 实测——按钮宽度随
 * 文案变（「72」「1020 × 1020 高清」差好几倍），尺寸档那组还会 flex-wrap 折行，
 * 按 `index * 宽度` 算迟早对不上。
 *
 * 选中态是 Vue 用 `:class` 绑的，从 DOM 看就是一次 class 属性变更，所以用
 * MutationObserver 盯住容器子树就够了：不用知道谁在改、也不用往外抛事件。
 */
const el = ref<HTMLElement | null>(null);
const box = ref({ x: 0, y: 0, w: 0, h: 0, ready: false });
/** 首帧不能带过渡，否则滑块会从左上角「飞」到选中项上 */
const animate = ref(false);

let mo: MutationObserver | null = null;
let ro: ResizeObserver | null = null;
let raf = 0;

function measure() {
  const thumb = el.value;
  const host = thumb?.parentElement;
  if (!thumb || !host) return;
  const target = host.querySelector<HTMLElement>(".active");
  if (!target) {
    if (box.value.ready) box.value = { ...box.value, ready: false };
    return;
  }
  const next = {
    x: target.offsetLeft,
    y: target.offsetTop,
    w: target.offsetWidth,
    h: target.offsetHeight,
    ready: true,
  };
  const cur = box.value;
  if (cur.w === next.w && cur.h === next.h && cur.x === next.x && cur.y === next.y && cur.ready) return;
  box.value = next;
}

function schedule() {
  if (raf) return;
  raf = requestAnimationFrame(() => {
    raf = 0;
    measure();
  });
}

onMounted(() => {
  const host = el.value?.parentElement;
  if (!host) return;
  measure();
  // 两帧之后再开过渡：第一帧得先把「已经在选中项上」这个位置画出去
  requestAnimationFrame(() => requestAnimationFrame(() => (animate.value = true)));

  mo = new MutationObserver(schedule);
  mo.observe(host, { attributes: true, attributeFilter: ["class"], subtree: true, childList: true });
  ro = new ResizeObserver(schedule);
  ro.observe(host);
  window.addEventListener("resize", schedule);
});

onBeforeUnmount(() => {
  mo?.disconnect();
  ro?.disconnect();
  window.removeEventListener("resize", schedule);
  if (raf) cancelAnimationFrame(raf);
});
</script>

<template>
  <span
    ref="el"
    class="slide-thumb"
    :class="{ ready: box.ready, animate }"
    :style="{
      transform: `translate(${box.x}px, ${box.y}px)`,
      width: `${box.w}px`,
      height: `${box.h}px`,
    }"
    aria-hidden="true"
  />
</template>

<style scoped>
/* 圆角、底色、描边都可以由外层容器用变量改（`.seg` 的按钮是 6px 圆角，比 .tabs 小） */
.slide-thumb {
  position: absolute;
  top: 0;
  left: 0;
  border-radius: var(--slide-thumb-radius, 7px);
  background: var(--slide-thumb-bg, var(--seg-active-bg));
  box-shadow: var(--slide-thumb-shadow, var(--shadow-sm), inset 0 0 0 1px var(--accent-line));
  opacity: 0;
  pointer-events: none;
  transition: opacity 0.18s ease;
}

.slide-thumb.ready {
  opacity: 1;
}

.slide-thumb.animate {
  /* 只有位移与宽高要动；底色/描边跟着主题走，不该跟着滑块滑 */
  transition:
    transform 0.24s cubic-bezier(0.32, 0.72, 0.28, 1),
    width 0.24s cubic-bezier(0.32, 0.72, 0.28, 1),
    height 0.24s cubic-bezier(0.32, 0.72, 0.28, 1),
    opacity 0.18s ease,
    background 0.2s ease,
    box-shadow 0.2s ease;
  will-change: transform, width;
}
</style>
