<script setup lang="ts">
import { computed, nextTick, onMounted, onUnmounted, ref, watch } from "vue";
import { useDownloads } from "@/composables/useDownloads";
import { useLibrary } from "@/composables/useLibrary";
import { useTheme } from "@/composables/useTheme";
import type { ViewKey } from "@/types";
import { NAV_ITEMS } from "@/nav";
import BrandMark from "./BrandMark.vue";
import FpsMeter from "./FpsMeter.vue";
import Icon from "./Icon.vue";

const props = defineProps<{ view: ViewKey }>();
defineEmits<{
  (e: "navigate", view: ViewKey): void;
  (e: "open-addons"): void;
  /** 没有自建库时，底部那块就是「新建」入口 */
  (e: "create-library"): void;
}>();

/** 版本号在构建时由 vite 从 package.json 注入（见 vite.config.ts） */
/**
 * 构建时的版本号，**和「接收哪个频道的更新」无关**。
 *
 * 那个频道只是「以后拉哪个 feed」的偏好：今天换成测试版，手上跑的仍然是同一个
 * 编译产物，版本号不该跟着变成 `0.0.1-beta`。`-beta` 后缀只用在 feed 回报的
 * 版本上（见 useUpdate 的 versionLabel）。
 */
const APP_VERSION = __APP_VERSION__;

const { mods, activeLibrary } = useLibrary();
/** 只为了版本号后缀：beta 频道显示 `x.y.z-beta` */
const { theme, themes, setTheme } = useTheme();
const { active: activeDownloads } = useDownloads();

// 导航项在 @/nav 里（设置页的「启动后默认打开」也读那一份）
const NAV = NAV_ITEMS;

/**
 * 收起侧栏，只留图标。
 *
 * 240px 对「只想点着切页」的人是白占地方（MOD 库那张表 1180px 以下就要收列），
 * 收起后 64px、只剩图标，名字挪到 title 里悬停可看。
 *
 * 和主题一样存 localStorage：这是「窗口怎么摆」的偏好，不该为了它去走后端配置，
 * 也不该每次启动复位。
 */
const COLLAPSE_KEY = "l4d2.sidebar.collapsed";

function readCollapsed(): boolean {
  try {
    return localStorage.getItem(COLLAPSE_KEY) === "1";
  } catch {
    return false;
  }
}

const collapsed = ref(readCollapsed());

function toggleCollapse() {
  collapsed.value = !collapsed.value;
  try {
    localStorage.setItem(COLLAPSE_KEY, collapsed.value ? "1" : "0");
  } catch {
    /* 隐私模式禁用存储时忽略：本次会话照样生效 */
  }
  // 宽度变了但行高没变，滑块位置不受影响；仍重测一次，免得将来改了折叠态的间距漏掉
  void nextTick(measureThumb);
}

/** 收起时没有文字，只能靠 title：带角标的把数字也说上，不然「有东西在下载」看不出来 */
function navTitle(key: ViewKey, label: string): string | undefined {
  if (!collapsed.value) return undefined;
  const n = badge(key);
  return n ? `${label} · ${n}` : label;
}

const total = computed(() => mods.value.length);
const libraryLabel = computed(() => activeLibrary.value?.name ?? "还没有 MOD 库");
const libraryHint = computed(() => {
  const lib = activeLibrary.value;
  if (!lib) return "点这里新建一个 MOD 库";
  return `MOD 库 · ${lib.path}`;
});

function badge(key: ViewKey): string {
  if (key === "library") return total.value ? String(total.value) : "";
  if (key === "downloads") return activeDownloads.value.length ? String(activeDownloads.value.length) : "";
  return "";
}

/**
 * 选中态的滑块。
 *
 * 不再让每个 `.nav-item` 自己画背景 —— 那样切页只是「这儿的背景瞬间没了、
 * 那儿瞬间有了」，六块高亮没有任何空间关系。改成一块绝对定位的滑块跟着选中的
 * 那一项平移，切页时眼睛能顺着它走，也能看出跳了几项。
 *
 * 位置**实测**而不是算 `index * (38 + 3)`：字号/系统缩放/将来加分隔线都可能改行高，
 * 算出来的常量迟早对不上。
 */
const navEl = ref<HTMLElement | null>(null);
const thumb = ref({ top: 0, height: 0, ready: false });

function measureThumb() {
  const nav = navEl.value;
  if (!nav) return;
  const active = nav.querySelector<HTMLElement>(".nav-item.active");
  if (!active) {
    thumb.value = { ...thumb.value, ready: false };
    return;
  }
  thumb.value = { top: active.offsetTop, height: active.offsetHeight, ready: true };
}

watch(
  () => props.view,
  () => void nextTick(measureThumb),
);
// 侧栏宽度/字体变化都会改行高，跟着窗口尺寸重测一次就够（侧栏不随内容变高）
onMounted(() => {
  void nextTick(measureThumb);
  window.addEventListener("resize", measureThumb);
});
onUnmounted(() => window.removeEventListener("resize", measureThumb));
</script>

<template>
  <aside class="sidebar" :class="{ collapsed }">
    <div class="brand">
      <div class="mark">
        <BrandMark :size="36" />
      </div>
      <div class="brand-text">
        <strong>安全屋</strong>
        <span class="brand-sub"
          >SAFEROOM<span
            class="ver"
            :title="`当前版本 v${APP_VERSION}`"
            >v{{ APP_VERSION }}</span
          ></span
        >
      </div>
    </div>

    <nav ref="navEl" class="nav">
      <span
        class="nav-thumb"
        :class="{ ready: thumb.ready }"
        :style="{ transform: `translateY(${thumb.top}px)`, height: `${thumb.height}px` }"
        aria-hidden="true"
      />
      <button
        v-for="item in NAV"
        :key="item.key"
        class="nav-item"
        :class="{
          active: view === item.key,
          pulse: item.key === 'downloads' && activeDownloads.length > 0,
          'has-badge': !!badge(item.key),
        }"
        :title="navTitle(item.key, item.label)"
        @click="$emit('navigate', item.key)"
      >
        <Icon :name="item.icon" :size="17" />
        <span class="label">{{ item.label }}</span>
        <span v-if="badge(item.key)" class="count">{{ badge(item.key) }}</span>
      </button>
    </nav>

    <div class="spacer" />

    <!-- 底部只留一行「当前库」：已启用统计与库卡片跟首页/库页重复，侧栏放不下也分散注意力。
         没有库时这行就是新建入口——title 写着「点这里新建」，那就得真的能新建。 -->
    <button
      class="path"
      :title="libraryHint"
      @click="activeLibrary ? $emit('open-addons') : $emit('create-library')"
    >
      <Icon name="layers" :size="14" />
      <span class="path-text">{{ libraryLabel }}</span>
      <Icon v-if="activeLibrary" name="external" :size="12" class="path-arrow" />
      <Icon v-else name="plus" :size="12" class="path-arrow" />
    </button>

    <!-- 帧率读数：只在设置里打开时出现，夹在「当前库」和皮肤切换之间，关掉整块收起 -->
    <FpsMeter />

    <!-- 皮肤：展开时两档并排；收起后只留当前这套的图标，点一下就换另一套 -->
    <div v-if="!collapsed" class="skin" role="group" aria-label="界面皮肤">
      <span class="skin-thumb" :class="{ dark: theme === 'dark' }" aria-hidden="true" />
      <button
        v-for="item in themes"
        :key="item.key"
        class="skin-btn"
        :class="{ active: theme === item.key }"
        :title="`${item.label}皮肤 · ${item.hint}`"
        :aria-pressed="theme === item.key"
        @click="setTheme(item.key, $event)"
      >
        <Icon :name="item.key === 'light' ? 'sun' : 'moon'" :size="13" />
        <span>{{ item.label }}</span>
      </button>
    </div>
    <button
      v-else
      class="skin-toggle"
      :title="theme === 'light' ? '切换到深色皮肤' : '切换到浅色皮肤'"
      @click="setTheme(theme === 'light' ? 'dark' : 'light', $event)"
    >
      <Icon :name="theme === 'light' ? 'sun' : 'moon'" :size="14" />
    </button>

    <!-- 收起 / 展开：放最底下，跟导航、当前库、皮肤这些「侧栏自己的东西」摆在一起 -->
    <button
      class="collapse"
      :title="collapsed ? '展开侧栏' : '收起侧栏，只留图标'"
      :aria-expanded="!collapsed"
      @click="toggleCollapse"
    >
      <Icon :name="collapsed ? 'chevronRight' : 'chevronLeft'" :size="14" />
      <span class="collapse-text">收起侧栏</span>
    </button>
  </aside>
</template>

<style scoped>
.sidebar {
  position: relative;
  z-index: 2;
  width: var(--sidebar-w);
  flex: 0 0 var(--sidebar-w);
  height: 100%;
  display: flex;
  flex-direction: column;
  gap: 18px;
  padding: 18px 14px 14px;
  background: var(--sidebar-bg);
  border-right: 1px solid var(--border);
  /*
   * 收起时收窄到 64px。宽度变化会让右边整页重排，所以过渡压到 0.2s ——
   * 再长就是在拖动列宽了，而且大列表上每帧都要重排，得不偿失。
   */
  transition:
    width 0.2s cubic-bezier(0.4, 0, 0.2, 1),
    flex-basis 0.2s cubic-bezier(0.4, 0, 0.2, 1),
    padding 0.2s cubic-bezier(0.4, 0, 0.2, 1);
}

/* 64px = 图标 17 + 两侧留白；再窄选中滑块就贴到图标上了 */
.sidebar.collapsed {
  width: 64px;
  flex-basis: 64px;
  padding-left: 9px;
  padding-right: 9px;
}

.sidebar.collapsed .brand {
  justify-content: center;
  padding-left: 0;
  padding-right: 0;
}

.sidebar.collapsed .brand-text {
  display: none;
}

.brand {
  display: flex;
  align-items: center;
  gap: 10px;
  padding: 0 6px 4px;
}

/* 品牌位直接用应用图标本体（深色底 36px），不再另外套一层主题色底板 */
.mark {
  display: grid;
  place-items: center;
  border-radius: 8px;
  overflow: hidden;
  box-shadow: 0 2px 8px rgba(10, 14, 20, 0.18);
}

.brand-text {
  display: flex;
  flex-direction: column;
  line-height: 1.15;
}

.brand-text strong {
  font-size: 16px;
  letter-spacing: 1.4px;
}

.brand-text span {
  font-size: 9.5px;
  letter-spacing: 2.2px;
  color: var(--text-3);
}

/* 版本号：跟在 SAFEROOM 后面，弱化成标签而不是正文 */
.brand-text .ver {
  margin-left: 5px;
  padding: 0 4px;
  border: 1px solid var(--border);
  border-radius: 4px;
  background: var(--fill-soft);
  color: var(--text-2);
  font-size: 9px;
  letter-spacing: 0.2px;
  font-variant-numeric: tabular-nums;
  white-space: nowrap;
}

.nav {
  position: relative;
  display: flex;
  flex-direction: column;
  gap: 3px;
}

/*
 * 选中滑块：平移 + 拉伸都走合成/尺寸过渡，不要给每项自己做背景切换。
 * top 恒为 0，位置全交给 translateY —— transform 改的是合成层，不触发布局。
 */
.nav-thumb {
  position: absolute;
  left: 0;
  right: 0;
  top: 0;
  z-index: 0;
  border-radius: 9px;
  border: 1px solid var(--accent-line);
  background: linear-gradient(90deg, var(--accent-soft), transparent);
  pointer-events: none;
  opacity: 0;
  transition:
    transform 0.26s cubic-bezier(0.34, 1.12, 0.44, 1),
    height 0.2s cubic-bezier(0.34, 1.12, 0.44, 1),
    opacity 0.18s ease;
}

.nav-thumb.ready {
  opacity: 1;
}

.nav-item {
  position: relative;
  z-index: 1;
  display: flex;
  align-items: center;
  gap: 10px;
  height: 38px;
  padding: 0 10px;
  border-radius: 9px;
  color: var(--text-2);
  font-weight: 500;
  transition: background 0.15s, color 0.15s, transform 0.12s ease;
  border: 1px solid transparent;
}

/* active 项的底色由滑块承载，自己保持透明（只要文字/图标变色） */
.nav-item:hover:not(.active) {
  background: var(--hover);
  color: var(--text);
}

/* 按下时往回收一点，切页的手感有回弹 */
.nav-item:active {
  transform: scale(0.985);
}

.nav-item.active {
  color: var(--accent-text);
}

.nav-item.active :deep(svg) {
  transform: translateX(1px);
}

.nav-item :deep(svg) {
  transition: transform 0.24s cubic-bezier(0.34, 1.16, 0.44, 1);
}

.count {
  margin-left: auto;
  font-size: 11px;
  color: var(--text-3);
  background: var(--fill);
  border-radius: 5px;
  padding: 1px 6px;
  min-width: 22px;
  text-align: center;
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

/* ---------- 收起态：只剩图标 ---------- */

/*
 * 文字直接 display:none 而不是淡出：这一版是「宽度过渡 + 图标归中」，
 * 文字留着不占位也会在收窄过程中被压成半个字，比消失更难看。
 */
.sidebar.collapsed .nav-item {
  justify-content: center;
  gap: 0;
  padding: 0;
}

.sidebar.collapsed .nav-item .label {
  display: none;
}

/*
 * 角标收成右上角一个点。不做「图标上叠数字」：17px 的图标里塞两位数是看不清的，
 * 具体条数留在 title 里。
 */
.sidebar.collapsed .nav-item .count {
  position: absolute;
  top: 5px;
  right: 6px;
  width: 7px;
  height: 7px;
  min-width: 0;
  padding: 0;
  border-radius: 50%;
  background: var(--accent);
  color: transparent;
  font-size: 0;
  line-height: 0;
  overflow: hidden;
}

.spacer {
  flex: 1;
}

.path {
  display: flex;
  align-items: center;
  gap: 7px;
  height: 34px;
  padding: 0 9px;
  border-radius: 8px;
  border: 1px dashed var(--border-strong);
  color: var(--text-2);
  font-size: 12px;
  transition: color 0.15s, border-color 0.15s, background 0.15s;
}

.path:hover {
  color: var(--text);
  border-color: var(--accent-line);
  background: var(--accent-soft);
}

.path-text {
  flex: 1;
  text-align: left;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.path-arrow {
  opacity: 0.7;
}

.sidebar.collapsed .path {
  justify-content: center;
  gap: 0;
  padding: 0;
}

.sidebar.collapsed .path-text,
.sidebar.collapsed .path-arrow {
  display: none;
}

/* ---------- 皮肤切换 ---------- */

.skin {
  position: relative;
  display: flex;
  gap: 3px;
  padding: 3px;
  border-radius: 9px;
  background: var(--fill);
  border: 1px solid var(--border);
}

/*
 * 选中块跟着皮肤平移（和侧栏导航同一套手感）。
 * 只有两项、又是等分的，所以直接算宽度：总宽减左右 padding(6) 和中间 gap(3) 再对半。
 */
.skin-thumb {
  position: absolute;
  top: 3px;
  bottom: 3px;
  left: 3px;
  width: calc((100% - 9px) / 2);
  border-radius: 6px;
  background: var(--seg-active-bg);
  box-shadow: var(--shadow-sm), inset 0 0 0 1px var(--accent-line);
  pointer-events: none;
  transition: transform 0.24s cubic-bezier(0.34, 1.12, 0.44, 1);
}

.skin-thumb.dark {
  transform: translateX(calc(100% + 3px));
}

.skin-btn {
  position: relative;
  z-index: 1;
  flex: 1;
  height: 26px;
  display: inline-flex;
  align-items: center;
  justify-content: center;
  gap: 5px;
  border-radius: 6px;
  font-size: 11.5px;
  color: var(--text-3);
  transition: background 0.15s, color 0.15s, box-shadow 0.15s;
}

.skin-btn:hover:not(.active) {
  color: var(--text);
  background: var(--hover);
}

/* 选中块的底色/描边交给 .skin-thumb，这里只管文字颜色 */
.skin-btn.active {
  color: var(--accent-text);
}

/*
 * 收起后皮肤只剩一个图标按钮：图标是当前这套（太阳=浅色、月亮=深色），
 * 点一下换另一套。两档并排在这个宽度里每个只有 17px，热区也好、观感也好都不划算。
 */
.skin-toggle {
  display: grid;
  place-items: center;
  height: 32px;
  border-radius: 9px;
  border: 1px solid var(--border);
  background: var(--fill);
  color: var(--text-2);
  transition: color 0.15s, border-color 0.15s, background 0.15s;
}

.skin-toggle:hover {
  color: var(--accent-text);
  border-color: var(--accent-line);
  background: var(--accent-soft);
}

/* 帧率读数：收起时只留数字（曲线和「fps」都放不下），掉帧的颜色提示还在 */
.sidebar.collapsed :deep(.fps) {
  justify-content: center;
  margin: 0;
  padding: 2px 0;
}

.sidebar.collapsed :deep(.fps .spark),
.sidebar.collapsed :deep(.fps span) {
  display: none;
}

/* ---------- 收起 / 展开 ---------- */

.collapse {
  display: flex;
  align-items: center;
  gap: 7px;
  height: 30px;
  padding: 0 9px;
  border-radius: 8px;
  color: var(--text-3);
  font-size: 12px;
  transition: color 0.15s, background 0.15s;
}

.collapse:hover {
  color: var(--text);
  background: var(--hover);
}

.sidebar.collapsed .collapse {
  justify-content: center;
  gap: 0;
  padding: 0;
}

.sidebar.collapsed .collapse-text {
  display: none;
}

/* 系统开了「减少动态效果」就别让滑块滑过去，直接落位 */
@media (prefers-reduced-motion: reduce) {
  .nav-thumb,
  .skin-thumb,
  .nav-item,
  .nav-item :deep(svg) {
    transition: none;
  }

  /* 收放侧栏也别演，宽度直接落 */
  .sidebar {
    transition: none;
  }
}
</style>
