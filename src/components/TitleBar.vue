<script setup lang="ts">
/**
 * 主窗口的自绘标题栏。
 *
 * 原生标题栏是一条系统画的白/黑带子，颜色、字号、按钮全改不了，跟在用的皮肤
 * 和圆角完全对不上（托盘菜单已经是自绘卡片了，主窗口再留一条原生的就像两套软件）。
 * 所以窗口改成 `decorations: false`，这 40px 自己画：
 *
 *   左边   品牌位：应用标记 + 名字 + 版本号，左边距跟侧栏内容对齐；
 *   中间   空的，整条都是拖动区（双击最大化由 Tauri 的 drag 脚本处理）；
 *   最右   最小化 / 最大化 / 关闭，46px 一格，和 Windows 11 的尺寸一致。
 *
 * 拖动不要自己写 mousedown：Tauri 的 `data-tauri-drag-region="deep"` 已经处理了
 * 单点拖动、双击切最大化，而且遇到 button/a 这类可点元素会自动放行——手写一份
 * 反而会和它的行为打架（双击时它 toggle 一次、我们再 toggle 一次就白切了）。
 */
import { onMounted, onUnmounted, ref } from "vue";
import type { Window } from "@tauri-apps/api/window";
import { IS_TAURI } from "@/api";
import BrandMark from "./BrandMark.vue";

const APP_VERSION = __APP_VERSION__;

const win = ref<Window | null>(null);
const maximized = ref(false);
let unlisten: (() => void) | null = null;

/**
 * 窗口句柄在挂载后才有（浏览器预览模式下永远是 null，按钮点了没反应，不影响看界面）。
 */
onMounted(async () => {
  if (!IS_TAURI) return;
  const { getCurrentWindow } = await import("@tauri-apps/api/window");
  const w = getCurrentWindow();
  win.value = w;
  maximized.value = await w.isMaximized();
  /**
   * 不只是点按钮会切状态：双击标题栏、Win+↑、拖到屏幕上沿、从最大化拖下来……
   * 全都会改尺寸，所以只认 resize 事件，不去猜是哪个操作触发的。图标跟着它走。
   */
  unlisten = await w.onResized(async () => {
    maximized.value = await w.isMaximized();
  });
});

onUnmounted(() => unlisten?.());

/**
 * 窗口正在销毁 / 失焦时这些调用会 reject，接口又不关心结果，吞掉即可，
 * 免得控制台里刷一片 unhandled rejection。
 */
function act(fn: (w: Window) => Promise<unknown>) {
  const w = win.value;
  if (!w) return;
  void fn(w).catch(() => {});
}
</script>

<template>
  <header class="titlebar" data-tauri-drag-region="deep">
    <div class="tb-brand">
      <BrandMark :size="22" />
      <div class="tb-id">
        <strong>安全屋</strong>
        <span class="tb-ver" :title="`当前版本 v${APP_VERSION}`">v{{ APP_VERSION }}</span>
      </div>
    </div>

    <div class="tb-main">
      <div class="tb-drag" />
      <div class="tb-actions">
        <button class="wbtn" title="最小化" aria-label="最小化" @click="act((w) => w.minimize())">
          <svg viewBox="0 0 10 10" width="10" height="10" aria-hidden="true">
            <path d="M0 5h10" />
          </svg>
        </button>
        <button
          class="wbtn"
          :title="maximized ? '向下还原' : '最大化'"
          :aria-label="maximized ? '向下还原' : '最大化'"
          @click="act((w) => w.toggleMaximize())"
        >
          <svg viewBox="0 0 10 10" width="10" height="10" aria-hidden="true">
            <template v-if="maximized">
              <path d="M3.5 3.5V2.5h6v6h-1" />
              <rect x="0.5" y="3.5" width="6" height="6" rx="0.8" />
            </template>
            <rect v-else x="0.5" y="0.5" width="9" height="9" rx="1.2" />
          </svg>
        </button>
        <button
          class="wbtn close"
          title="关闭"
          aria-label="关闭"
          @click="act((w) => w.close())"
        >
          <svg viewBox="0 0 10 10" width="10" height="10" aria-hidden="true">
            <path d="M0.5 0.5l9 9M9.5 0.5l-9 9" />
          </svg>
        </button>
      </div>
    </div>
  </header>
</template>

<style scoped>
.titlebar {
  position: relative;
  z-index: 3;
  flex: none;
  display: flex;
  height: 40px;
  /* 和侧栏同一份底色：留白下一整条是白的，雾璃下一整条是玻璃 */
  background: var(--sidebar-bg);
  /* 雾璃下是玻璃，留白下 --glass-blur 没定义，退化成 0 = 不起作用 */
  -webkit-backdrop-filter: blur(var(--glass-blur, 0px)) saturate(1.25);
  backdrop-filter: blur(var(--glass-blur, 0px)) saturate(1.25);
  user-select: none;
  /*
   * 一整条细线压在下沿：标题栏是「窗口 chrome」，跟下面的内容分开。
   * 不跟着侧栏宽度画半截——雾璃的侧栏是浮起来的玻璃卡片（左边还有 12px 外边距），
   * 按 240px 对齐反而会在它右边留一条对不上的竖线。
   */
  box-shadow: inset 0 -1px 0 var(--border);
}

/* 品牌位：左边距跟侧栏内容对齐（留白 14，雾璃在皮肤文件里改成 26） */
.tb-brand {
  flex: none;
  display: flex;
  align-items: center;
  gap: 9px;
  padding: 0 14px;
  overflow: hidden;
}

.tb-brand :deep(.brand-mark) {
  border-radius: 6px;
  box-shadow: 0 1px 4px rgba(10, 14, 20, 0.16);
}

.tb-id {
  display: flex;
  align-items: center;
  gap: 8px;
  min-width: 0;
  /* 交给 flex 居中，不靠行高：行高会随字体度量把文字往上顶，标签就会看着偏一截 */
  line-height: 1;
}

.tb-id strong {
  font-size: 13.5px;
  font-weight: 600;
  letter-spacing: 1.2px;
  color: var(--text);
  white-space: nowrap;
}

/*
 * 版本号小标签：和设置页里那种 chip 一个调子。
 *
 * 高度写死 16px（含 1px 边框）并且用 flex 居中文字，不用 line-height 撑：
 * 行高是按字体 ascent/descent 算的，数字没有下伸部，行高撑出来的盒子
 * 和数字本身的光学中心差半像素到一像素，在 175% 缩放下会被放大成肉眼可见的「偏了」。
 * 现在盒子和里面的数字都靠同一个中心对齐，跟左边的 logo、文字共用一条中线。
 */
.tb-ver {
  flex: none;
  display: inline-flex;
  align-items: center;
  height: 16px;
  padding: 0 5px;
  /*
   * 往下挪 1px。
   * 中文的墨迹在字身框里本来就偏下（同一行里「安全屋」的笔画中心比它自己的
   * 盒子中心低一像素出头），标签是个规规矩矩的几何盒子，按盒子居中看上去就「高了一点」。
   * 这 1px 是让盒子的中心落到文字的视觉中心上，不是随手加的。
   */
  position: relative;
  top: 1px;
  border: 1px solid var(--border);
  border-radius: 4px;
  background: var(--fill-soft);
  color: var(--text-3);
  font-size: 9.5px;
  line-height: 1;
  letter-spacing: 0.2px;
  font-variant-numeric: tabular-nums;
  white-space: nowrap;
}

.tb-main {
  flex: 1;
  min-width: 0;
  display: flex;
  align-items: stretch;
}

.tb-drag {
  flex: 1;
  min-width: 0;
}

.tb-actions {
  flex: none;
  display: flex;
  align-items: stretch;
}

.wbtn {
  width: 46px;
  display: grid;
  place-items: center;
  color: var(--text-2);
  transition:
    background 0.12s ease,
    color 0.12s ease;
}

.wbtn svg {
  fill: none;
  stroke: currentColor;
  stroke-width: 1;
  stroke-linecap: round;
  stroke-linejoin: round;
}

.wbtn:hover {
  background: var(--hover-strong);
  color: var(--text);
}

.wbtn:active {
  background: var(--hover-strong);
}

/* 关闭键用语义色：两种皮肤下都是这块红，和 danger 按钮同一个色号 */
.wbtn.close:hover,
.wbtn.close:active {
  background: var(--danger);
  color: #fff;
}
</style>
