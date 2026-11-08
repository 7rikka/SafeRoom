<script setup lang="ts">
import { computed } from "vue";
import { useDownloads } from "@/composables/useDownloads";
import { useLibrary } from "@/composables/useLibrary";
import { useTheme } from "@/composables/useTheme";
import type { ViewKey } from "@/types";
import { basename, formatBytes } from "@/utils";
import Icon from "./Icon.vue";
import type { IconName } from "./icon-paths";

defineProps<{ view: ViewKey }>();
defineEmits<{ (e: "navigate", view: ViewKey): void; (e: "open-addons"): void }>();

/** 版本号在构建时由 vite 从 package.json 注入（见 vite.config.ts） */
const APP_VERSION = __APP_VERSION__;

const { mods, enabledCount, totalSize, activeLibrary, libraries, isGameLibrary } = useLibrary();
const { theme, themes, setTheme } = useTheme();
const { active: activeDownloads } = useDownloads();

const NAV: { key: ViewKey; label: string; icon: IconName }[] = [
  { key: "home", label: "首页", icon: "home" },
  { key: "library", label: "MOD 库", icon: "grid" },
  { key: "workshop", label: "工坊", icon: "store" },
  { key: "downloads", label: "下载", icon: "download" },
  { key: "toolbox", label: "工具箱", icon: "wrench" },
  { key: "settings", label: "设置", icon: "sliders" },
];

const total = computed(() => mods.value.length);
const percent = computed(() =>
  total.value === 0 ? 0 : Math.round((enabledCount.value / total.value) * 100),
);
const libraryLabel = computed(() => activeLibrary.value?.name ?? "还没有库");
const libraryHint = computed(() => {
  const lib = activeLibrary.value;
  if (!lib) return "点击创建或选择 MOD 库";
  return `${lib.kind === "game" ? "游戏库" : "自建库"} · ${lib.path}`;
});

function badge(key: ViewKey): string {
  if (key === "library") return total.value ? String(total.value) : "";
  if (key === "downloads") return activeDownloads.value.length ? String(activeDownloads.value.length) : "";
  return "";
}
</script>

<template>
  <aside class="sidebar">
    <div class="brand">
      <div class="mark">
        <Icon name="crosshair" :size="20" />
      </div>
      <div class="brand-text">
        <strong>安全屋</strong>
        <span class="brand-sub"
          >SAFEROOM<span class="ver" :title="`当前版本 ${APP_VERSION}`">v{{ APP_VERSION }}</span></span
        >
      </div>
    </div>

    <nav class="nav">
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

    <div class="stat">
      <div class="stat-head">
        <span class="faint">已启用</span>
        <span class="stat-value">
          {{ enabledCount }}<i>/{{ total }}</i>
        </span>
      </div>
      <div class="bar">
        <div class="bar-fill" :style="{ width: `${percent}%` }" />
      </div>
      <div class="stat-foot">
        <span>{{ formatBytes(totalSize) }}</span>
        <span>{{ percent }}%</span>
      </div>
    </div>

    <button class="lib" :title="libraryHint" @click="$emit('navigate', 'home')">
      <span class="lib-mark" :class="{ game: isGameLibrary }">
        <Icon :name="isGameLibrary ? 'gamepad' : 'layers'" :size="13" />
      </span>
      <span class="lib-text">
        <strong>{{ libraryLabel }}</strong>
        <i>{{ libraries.length }} 个库 · {{ isGameLibrary ? "游戏" : "自建" }}</i>
      </span>
    </button>

    <button class="path" :title="activeLibrary?.path ?? '点击前往首页'" @click="$emit('open-addons')">
      <Icon name="folder" :size="14" />
      <span class="path-text">{{ activeLibrary ? basename(activeLibrary.path) : "未选择库" }}</span>
      <Icon v-if="activeLibrary" name="external" :size="12" class="path-arrow" />
    </button>

    <!-- 皮肤切换 -->
    <div class="skin" role="group" aria-label="界面皮肤">
      <button
        v-for="item in themes"
        :key="item.key"
        class="skin-btn"
        :class="{ active: theme === item.key }"
        :title="`${item.label}皮肤 · ${item.hint}`"
        :aria-pressed="theme === item.key"
        @click="setTheme(item.key)"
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

.mark {
  width: 36px;
  height: 36px;
  border-radius: 10px;
  display: grid;
  place-items: center;
  color: var(--mark-fg);
  background: var(--mark-bg);
  border: 1px solid var(--accent-line);
  box-shadow: var(--mark-shadow);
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
  display: flex;
  flex-direction: column;
  gap: 3px;
}

.nav-item {
  display: flex;
  align-items: center;
  gap: 10px;
  height: 38px;
  padding: 0 10px;
  border-radius: 9px;
  color: var(--text-2);
  font-weight: 500;
  transition: background 0.15s, color 0.15s;
  border: 1px solid transparent;
}

.nav-item:hover {
  background: var(--hover);
  color: var(--text);
}

.nav-item.active {
  background: linear-gradient(90deg, var(--accent-soft), transparent);
  border-color: var(--accent-line);
  color: var(--accent-text);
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

.stat {
  padding: 12px;
  border-radius: 10px;
  background: var(--fill-soft);
  border: 1px solid var(--border);
}

.stat-head {
  display: flex;
  align-items: baseline;
  justify-content: space-between;
  font-size: 11.5px;
}

.stat-value {
  font-size: 15px;
  font-weight: 700;
  color: var(--text);
}

.stat-value i {
  font-style: normal;
  font-size: 11px;
  color: var(--text-3);
  font-weight: 500;
}

.bar {
  height: 4px;
  border-radius: 999px;
  background: var(--fill);
  margin: 9px 0 7px;
  overflow: hidden;
}

.bar-fill {
  height: 100%;
  border-radius: 999px;
  background: var(--accent-grad);
  transition: width 0.3s ease;
}

.stat-foot {
  display: flex;
  justify-content: space-between;
  font-size: 10.5px;
  color: var(--text-3);
}

.path {
  display: flex;
  align-items: center;
  gap: 7px;
  height: 32px;
  padding: 0 9px;
  border-radius: 8px;
  border: 1px dashed var(--border-strong);
  color: var(--text-3);
  font-size: 11.5px;
  transition: color 0.15s, border-color 0.15s, background 0.15s;
}

.path:hover {
  color: var(--text-2);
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

/* ---------- 当前库 ---------- */

.lib {
  display: flex;
  align-items: center;
  gap: 8px;
  padding: 8px 9px;
  border-radius: 9px;
  background: var(--fill-soft);
  border: 1px solid var(--border);
  text-align: left;
  transition: border-color 0.15s, background 0.15s;
}

.lib:hover {
  border-color: var(--accent-line);
  background: var(--accent-soft);
}

.lib-mark {
  flex: 0 0 auto;
  width: 22px;
  height: 22px;
  border-radius: 6px;
  display: grid;
  place-items: center;
  color: var(--text-3);
  background: var(--fill);
}

.lib-mark.game {
  color: var(--accent-text);
  background: var(--accent-soft);
}

.lib-text {
  display: flex;
  flex-direction: column;
  min-width: 0;
  line-height: 1.3;
}

.lib-text strong {
  font-size: 12px;
  font-weight: 600;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.lib-text i {
  font-style: normal;
  font-size: 10.5px;
  color: var(--text-3);
}

/* ---------- 皮肤切换 ---------- */

.skin {
  display: flex;
  gap: 3px;
  padding: 3px;
  border-radius: 9px;
  background: var(--fill);
  border: 1px solid var(--border);
}

.skin-btn {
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

.skin-btn:hover {
  color: var(--text);
  background: var(--hover);
}

.skin-btn.active {
  background: var(--seg-active-bg);
  color: var(--accent-text);
  box-shadow: var(--shadow-sm), inset 0 0 0 1px var(--accent-line);
}
</style>
