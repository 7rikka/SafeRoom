<script setup lang="ts">
import { computed, nextTick, onMounted, onUnmounted, ref, watch } from "vue";
import { useDownloads } from "@/composables/useDownloads";
import { useLibrary } from "@/composables/useLibrary";
import { useUpdate } from "@/composables/useUpdate";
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
/** 构建时的版本号；beta 频道会显示成 `0.0.1-beta`，由 useUpdate 统一处理 */
const APP_VERSION = __APP_VERSION__;

const { mods, activeLibrary } = useLibrary();
/** 只为了版本号后缀：beta 频道显示 `x.y.z-beta` */
const { versionLabel } = useUpdate();
const { theme, themes, setTheme } = useTheme();
const { active: activeDownloads } = useDownloads();

// 导航项在 @/nav 里（设置页的「启动后默认打开」也读那一份）
const NAV = NAV_ITEMS;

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
  <aside class="sidebar">
    <div class="brand">
      <div class="mark">
        <BrandMark :size="36" />
      </div>
      <div class="brand-text">
        <strong>安全屋</strong>
        <span class="brand-sub"
          >SAFEROOM<span
            class="ver"
            :title="`当前版本 ${versionLabel(APP_VERSION)}`"
            >v{{ versionLabel(APP_VERSION) }}</span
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
        :class="{ active: view === item.key, pulse: item.key === 'downloads' && activeDownloads.length > 0 }"
        @click="$emit('navigate', item.key)"
      >
        <Icon :name="item.icon" :size="17" />
        <span>{{ item.label }}</span>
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

    <!-- 皮肤切换 -->
    <div class="skin" role="group" aria-label="界面皮肤">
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

/* 系统开了「减少动态效果」就别让滑块滑过去，直接落位 */
@media (prefers-reduced-motion: reduce) {
  .nav-thumb,
  .skin-thumb,
  .nav-item,
  .nav-item :deep(svg) {
    transition: none;
  }
}
</style>
