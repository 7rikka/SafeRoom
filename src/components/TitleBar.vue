<script setup lang="ts">
/**
 * 主窗口的自绘标题栏（窗口 `decorations: false`）。
 *
 * 原生标题栏是一条系统画的白/黑带子，颜色、字号、按钮全改不了，跟在用的皮肤
 * 和圆角完全对不上，所以这 48px 全归自己画，结构是「品牌 + 居中胶囊导航 + 工具与窗口按钮」：
 *
 *   左边   品牌位：应用标记 + 名字 + 版本号；开了「显示帧率」时后面跟一枚帧率读数；
 *   中间   主导航（以前竖在侧栏里）：一条悬浮胶囊，图标 + 文字，选中项由滑块承载；
 *   右边   设置（纯图标）、当前库入口、明暗切换，最右是最小化 / 最大化 / 关闭，46px 一格，和 Windows 11 一致。
 *
 * 导航放中间用三栏 grid（1fr auto 1fr）：中栏永远落在窗口正中，左右两栏等宽。
 * 窗口很窄或字号放到特大时，容器查询会把导航文字收起来只留图标（title 里仍有名字和角标），
 * 免得胶囊和左右两边的按钮撞在一起。
 *
 * 拖动不要自己写 mousedown：Tauri 的 `data-tauri-drag-region="deep"` 已经处理了
 * 单点拖动、双击切最大化，而且遇到 button/a 这类可点元素会自动放行——手写一份
 * 反而会和它的行为打架（双击时它 toggle 一次、我们再 toggle 一次就白切了）。
 */
import { computed, nextTick, onMounted, onUnmounted, ref, watch } from "vue";
import type { Window } from "@tauri-apps/api/window";
import { IS_TAURI } from "@/api";
import { useDownloads } from "@/composables/useDownloads";
import { useLibrary } from "@/composables/useLibrary";
import { useTheme } from "@/composables/useTheme";
import { NAV_ITEMS } from "@/nav";
import type { ViewKey } from "@/types";
import BrandMark from "./BrandMark.vue";
import FpsMeter from "./FpsMeter.vue";
import Icon from "./Icon.vue";

const props = defineProps<{ view: ViewKey }>();
const emit = defineEmits<{
  (e: "navigate", view: ViewKey): void;
  (e: "open-addons"): void;
  /** 还没有自建库时，右侧那个库入口就是「新建」 */
  (e: "create-library"): void;
}>();

const APP_VERSION = __APP_VERSION__;

const { libraryMods, activeLibrary } = useLibrary();
const { theme, setTheme } = useTheme();
const { active: activeDownloads } = useDownloads();

/** 库入口的悬停说明：有库就报路径，没库就提示能新建 */
const libraryHint = computed(() => {
  const lib = activeLibrary.value;
  if (!lib) return "点这里新建一个 MOD 库";
  return `MOD 库 · ${lib.path}`;
});

// 导航项在 @/nav 里（设置页的「启动后默认打开」也读那一份）。
// 设置不进胶囊：它是右侧工具区里的一枚图标按钮（在当前库入口左边）。
const NAV = NAV_ITEMS.filter((item) => item.key !== "settings");

/** 角标：库是条目数、下载是队列里没跑完的任务数（和侧栏时代一致） */
const total = computed(() => libraryMods.value.length);
function badge(key: ViewKey): string {
  if (key === "library") return total.value ? String(total.value) : "";
  if (key === "downloads") return activeDownloads.value.length ? String(activeDownloads.value.length) : "";
  return "";
}
/** 收起成纯图标时没有文字，只能靠 title：带角标的把数字也说上 */
function navTitle(key: ViewKey, label: string): string {
  const n = badge(key);
  return n ? `${label} · ${n}` : label;
}

/**
 * 选中态的滑块：一块绝对定位的圆角块跟着选中项横向平移、宽度跟着变。
 *
 * 位置**实测**而不是算 `index * 固定宽`：字号缩放（90%~125%）、角标数字的位数、
 * 容器查询收起文字都会改每项的宽度。用 offsetLeft / offsetWidth 是因为它们和
 * `zoom` 同在布局坐标系里，混用 getBoundingClientRect 会在非 100% 字号下错位。
 */
const navEl = ref<HTMLElement | null>(null);
const thumb = ref({ left: 0, width: 0, ready: false });

function measureThumb() {
  const nav = navEl.value;
  if (!nav) return;
  const active = nav.querySelector<HTMLElement>(".nav-item.active");
  if (!active) {
    thumb.value = { ...thumb.value, ready: false };
    return;
  }
  thumb.value = { left: active.offsetLeft, width: active.offsetWidth, ready: true };
}

watch(
  () => props.view,
  () => void nextTick(measureThumb),
);
// 角标出现/消失/多一位数都会改导航项宽度，滑块要跟着重测
watch([total, activeDownloads], () => void nextTick(measureThumb));
// 导航自身尺寸变了（窗口缩放、容器查询收起文字、字体晚到）也重测一次
let navRo: ResizeObserver | null = null;

/* ---------------- 窗口按钮 ---------------- */

const win = ref<Window | null>(null);
const maximized = ref(false);
let unlisten: (() => void) | null = null;

/**
 * 窗口句柄在挂载后才有（浏览器预览模式下永远是 null，按钮点了没反应，不影响看界面）。
 */
onMounted(async () => {
  void nextTick(measureThumb);
  if (navEl.value && typeof ResizeObserver !== "undefined") {
    navRo = new ResizeObserver(measureThumb);
    navRo.observe(navEl.value);
  }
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

onUnmounted(() => {
  unlisten?.();
  navRo?.disconnect();
});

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
    <div class="tb-side left">
      <div class="tb-brand">
        <BrandMark :size="22" />
        <div class="tb-id">
          <strong>安全屋</strong>
          <span class="tb-ver" :title="`当前版本 v${APP_VERSION}`">v{{ APP_VERSION }}</span>
        </div>
      </div>
      <!-- 帧率读数只在设置里打开时出现；它自己带 v-if，关掉时这里不留空位 -->
      <FpsMeter />
    </div>

    <nav ref="navEl" class="tb-nav" aria-label="主导航">
      <span
        class="nav-thumb"
        :class="{ ready: thumb.ready }"
        :style="{ transform: `translateX(${thumb.left}px)`, width: `${thumb.width}px` }"
        aria-hidden="true"
      />
      <button
        v-for="item in NAV"
        :key="item.key"
        class="nav-item"
        :class="{
          active: view === item.key,
          pulse: item.key === 'downloads' && activeDownloads.length > 0,
        }"
        :title="navTitle(item.key, item.label)"
        :aria-current="view === item.key ? 'page' : undefined"
        @click="emit('navigate', item.key)"
      >
        <Icon :name="item.icon" :size="15" />
        <span class="label">{{ item.label }}</span>
        <span v-if="badge(item.key)" class="count">{{ badge(item.key) }}</span>
      </button>
    </nav>

    <div class="tb-side right">
      <!-- 设置：和胶囊里的页签并列的一页，但只占一枚图标，放在当前库入口左边 -->
      <button
        class="tb-icon"
        :class="{ active: view === 'settings' }"
        title="设置"
        aria-label="设置"
        :aria-current="view === 'settings' ? 'page' : undefined"
        @click="emit('navigate', 'settings')"
      >
        <Icon name="sliders" :size="16" />
      </button>
      <!-- 当前库入口：有库就在资源管理器里打开 addons，没库时就是新建入口 -->
      <button
        class="tb-icon"
        :title="libraryHint"
        :aria-label="libraryHint"
        @click="activeLibrary ? emit('open-addons') : emit('create-library')"
      >
        <Icon :name="activeLibrary ? 'layers' : 'plus'" :size="16" />
      </button>
      <!-- 明暗：两档互切，图标显示的是当前这档 -->
      <button
        class="tb-icon"
        :title="theme === 'light' ? '切换到深色' : '切换到浅色'"
        :aria-label="theme === 'light' ? '切换到深色' : '切换到浅色'"
        @click="setTheme(theme === 'light' ? 'dark' : 'light', $event)"
      >
        <Icon :name="theme === 'light' ? 'sun' : 'moon'" :size="16" />
      </button>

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
/*
 * 48px 高的窗口 chrome。三栏 grid：1fr / auto / 1fr，导航永远落在窗口正中；
 * 用 minmax(0, 1fr) 让两侧列能收缩（窄窗口时不把中栏挤走）。
 * container-type 给容器查询用：窄到放不下文字时导航收成纯图标（见文末）。
 */
.titlebar {
  position: relative;
  z-index: 3;
  flex: none;
  display: grid;
  grid-template-columns: minmax(0, 1fr) auto minmax(0, 1fr);
  /*
   * 三栏都拉满 48px 高，内容各自在栏内居中（见 .tb-side / .tb-nav）。
   * 不能在这里写 align-items: center：那样右侧栏只有内容高（36px），
   * 窗口按钮跟着缩到 36px，顶边和底边会各空出一条白边，鼠标悬停的色块也铺不满。
   */
  align-items: stretch;
  height: 48px;
  padding: 0 0 0 12px;
  /* 和页面同一份底色：留白下一整条是白的，雾璃下一整条是玻璃 */
  background: var(--sidebar-bg);
  /* 雾璃下是玻璃，留白下 --glass-blur 没定义，退化成 0 = 不起作用 */
  -webkit-backdrop-filter: blur(var(--glass-blur, 0px)) saturate(1.25);
  backdrop-filter: blur(var(--glass-blur, 0px)) saturate(1.25);
  user-select: none;
  /* 一整条细线压在下沿：标题栏是「窗口 chrome」，跟下面的内容分开 */
  box-shadow: inset 0 -1px 0 var(--border);
  container: titlebar / inline-size;
}

.tb-side {
  display: flex;
  align-items: center;
  min-width: 0;
}

.tb-side.left {
  gap: 10px;
}

.tb-side.right {
  justify-content: flex-end;
  gap: 2px;
}

/* ---------- 品牌位 ---------- */

.tb-brand {
  flex: none;
  display: flex;
  align-items: center;
  gap: 8px;
  overflow: hidden;
}

.tb-brand :deep(.brand-mark) {
  border-radius: 6px;
  box-shadow: 0 1px 4px rgba(10, 14, 20, 0.16);
}

.tb-id {
  display: flex;
  align-items: center;
  gap: 7px;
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
 */
.tb-ver {
  flex: none;
  display: inline-flex;
  align-items: center;
  height: 16px;
  padding: 0 5px;
  /*
   * 往下挪 1px：中文的墨迹在字身框里本来就偏下，标签按盒子居中看上去就「高了一点」，
   * 这 1px 是让盒子的中心落到文字的视觉中心上。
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

/* 帧率读数：只占一小段固定宽度，折线填满剩下的空间，不跟着内容把标题栏撑开 */
.tb-side.left :deep(.fps) {
  flex: none;
  width: 96px;
  margin: 0;
  padding: 2px 6px;
  gap: 5px;
}

/* ---------- 居中胶囊导航 ---------- */

.tb-nav {
  position: relative;
  display: flex;
  align-items: center;
  /* 栏是拉满的，胶囊自己按内容高（36px）在标题栏里垂直居中 */
  align-self: center;
  gap: 2px;
  height: 36px;
  padding: 3px;
  border-radius: 13px;
  /*
   * 边框用 inset box-shadow 而不是 border：offsetLeft 是相对 padding 盒量的，
   * 没有 border 时「滑块平移 offsetLeft」才和导航项严丝合缝，不用减那 1px。
   */
  box-shadow: inset 0 0 0 1px var(--border);
  background: var(--fill);
}

/*
 * 选中滑块：横向平移 + 宽度过渡，不要给每项自己做背景切换。
 * left 恒为 0，位置全交给 translateX —— transform 改的是合成层，不触发布局。
 */
.nav-thumb {
  position: absolute;
  left: 0;
  top: 3px;
  /* 和导航项同高（30px）：胶囊 36 = 上 3 + 30 + 下 3，滑块上下边距才是对称的 */
  height: 30px;
  z-index: 0;
  border-radius: 9px;
  background: var(--seg-active-bg);
  box-shadow: var(--shadow-sm), inset 0 0 0 1px var(--accent-line);
  pointer-events: none;
  opacity: 0;
  transition:
    transform 0.26s cubic-bezier(0.34, 1.12, 0.44, 1),
    width 0.2s cubic-bezier(0.34, 1.12, 0.44, 1),
    opacity 0.18s ease;
}

.nav-thumb.ready {
  opacity: 1;
}

.nav-item {
  position: relative;
  z-index: 1;
  display: inline-flex;
  align-items: center;
  gap: 5px;
  /* 撑满胶囊的 content 区（36 - 3×2 = 30），和滑块的 3px 上下边距对齐 */
  height: 30px;
  padding: 0 10px;
  border-radius: 9px;
  color: var(--text-2);
  font-size: 12.5px;
  font-weight: 500;
  white-space: nowrap;
  transition:
    background 0.15s,
    color 0.15s,
    transform 0.12s ease;
}

/* active 项的底色由滑块承载，自己保持透明（只要文字/图标变色） */
.nav-item:hover:not(.active) {
  background: var(--hover);
  color: var(--text);
}

/* 按下时往回收一点，切页的手感有回弹 */
.nav-item:active {
  transform: scale(0.97);
}

.nav-item.active {
  color: var(--accent-text);
}

.nav-item .label {
  line-height: 1;
}

.count {
  margin-left: 1px;
  padding: 2px 5px;
  min-width: 17px;
  border-radius: 6px;
  background: var(--fill);
  color: var(--text-3);
  font-size: 10.5px;
  line-height: 1;
  text-align: center;
  font-variant-numeric: tabular-nums;
}

.nav-item.active .count {
  color: var(--accent-text);
  background: var(--accent-soft);
}

/* 有任务在下载时，让「下载」的角标醒目一点 */
.nav-item.pulse .count {
  color: #fff;
  background: var(--accent);
  animation: nav-pulse 1.6s ease-in-out infinite;
}

@keyframes nav-pulse {
  0%,
  100% {
    opacity: 1;
  }
  50% {
    opacity: 0.55;
  }
}

/* ---------- 右侧工具按钮 ---------- */

.tb-icon {
  flex: none;
  width: 30px;
  height: 30px;
  display: grid;
  place-items: center;
  border-radius: 8px;
  color: var(--text-2);
  transition:
    background 0.12s ease,
    color 0.12s ease;
}

.tb-icon:hover {
  background: var(--hover-strong);
  color: var(--text);
}

/* 当前就在设置页：和胶囊里选中项一个调子（主色字 + 主色淡底 + 细描边） */
.tb-icon.active,
.tb-icon.active:hover {
  background: var(--accent-soft);
  color: var(--accent-text);
  box-shadow: inset 0 0 0 1px var(--accent-line);
}

/* ---------- 窗口按钮 ---------- */

.tb-actions {
  flex: none;
  display: flex;
  align-self: stretch;
  margin-left: 4px;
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

/*
 * 窄标题栏（小窗口 + 特大字号）放不下「图标 + 文字」时，导航收成纯图标：
 * 名字和角标数字还在 title 里，悬停可见。阈值按最挤的组合算：
 * 左侧品牌 + 帧率（~247px）× 2 + 带两个角标的胶囊（~491px）≈ 985px。
 */
@container titlebar (max-width: 1000px) {
  .nav-item {
    padding: 0 8px;
    gap: 0;
  }

  .nav-item .label,
  .nav-item .count {
    display: none;
  }
}

@media (prefers-reduced-motion: reduce) {
  .nav-thumb,
  .nav-item {
    transition: none;
  }

  .nav-item.pulse .count {
    animation: none;
  }
}
</style>
