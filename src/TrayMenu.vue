<script setup lang="ts">
import { onMounted, onUnmounted, ref } from "vue";
import Icon from "@/components/Icon.vue";
import type { IconName } from "@/components/icon-paths";
import { initAccent } from "@/composables/useAccent";
import { applyFont } from "@/composables/useFont";
import { initTheme } from "@/composables/useTheme";

/**
 * 托盘右键菜单的内容。
 *
 * 后端（`tray.rs`）把窗口摆到图标旁边再发 `tray://open`，这里只管画和派活动作。
 * 窗口在指针划到托盘图标时就悄悄建好了，之后一直藏着复用；每次打开都要重读一遍
 * 外观偏好，不重读的话中途换了皮肤 / 配色，菜单还停在旧样子上。
 *
 * 尺寸由后端定死（见 `tray.rs` 的 CARD_W / CARD_H），这里只负责把卡片撑满：
 * 5 行 × 33px + 3 处 2px 间距 + 分隔线 9px + 内边距 12 + 边框 2 = 194。
 */

type Action = "show" | "game" | "library" | "restart" | "quit";

const ITEMS: { action: Action; label: string; icon: IconName; danger?: boolean }[] = [
  { action: "show", label: "显示窗口", icon: "eye" },
  { action: "game", label: "打开游戏", icon: "play" },
  { action: "library", label: "打开 MOD 库", icon: "library" },
  { action: "restart", label: "重启程序", icon: "refresh" },
  { action: "quit", label: "退出", icon: "power", danger: true },
];

const menu = ref<HTMLElement | null>(null);
/** 正在派活：防止连点两下把动作发两遍（比如「退出」） */
const busy = ref(false);

async function call(cmd: string, args?: Record<string, unknown>) {
  try {
    const { invoke } = await import("@tauri-apps/api/core");
    await invoke(cmd, args);
  } catch (err) {
    /* 菜单窗口只是入口，出异常也不该把窗口卡住 */
    console.error(err);
  }
}

function hide() {
  void call("tray_menu_hide");
}

function run(action: Action) {
  if (busy.value) return;
  busy.value = true;
  void call("tray_menu_action", { action });
}

/** 重新套用主界面的明暗 / 配色 / 字体，并把入场动画重播一遍 */
function refresh() {
  // 每次打开都重新解锁：窗口只是藏起来、页面没有重建，
  // 上次点完留下的 busy 会把这一次的所有点击都吃掉
  busy.value = false;
  initTheme();
  initAccent();
  void applyFont();
  const el = menu.value;
  if (!el) return;
  el.classList.remove("in");
  // 强制回流，否则去掉再加同一个类不会重新播动画
  void el.offsetWidth;
  el.classList.add("in");
}

function onKey(e: KeyboardEvent) {
  if (e.key === "Escape") {
    e.preventDefault();
    hide();
  }
}

let unlisten: (() => void) | null = null;

onMounted(async () => {
  refresh();
  window.addEventListener("keydown", onKey);
  // 兜底：窗口层已经管失焦收起了，这里再挂一次，免得某些环境下焦点事件没到
  window.addEventListener("blur", hide);
  try {
    const { listen } = await import("@tauri-apps/api/event");
    unlisten = await listen("tray://open", refresh);
  } catch {
    /* 事件不可用时菜单仍能显示，只是换皮肤后要重开程序才跟上 */
  }
});

onUnmounted(() => {
  window.removeEventListener("keydown", onKey);
  window.removeEventListener("blur", hide);
  unlisten?.();
});
</script>

<template>
  <div class="tray">
    <div ref="menu" class="menu" role="menu" aria-label="SafeRoom 托盘菜单">
      <template v-for="item in ITEMS" :key="item.action">
        <div v-if="item.danger" class="sep" role="separator" />
        <button
          class="item"
          :class="{ danger: item.danger }"
          type="button"
          role="menuitem"
          :disabled="busy"
          @click="run(item.action)"
        >
          <span class="ico"><Icon :name="item.icon" :size="14" /></span>
          <span class="text">{{ item.label }}</span>
        </button>
      </template>
    </div>
  </div>
</template>

<style>
/* 菜单窗口是透明的无边框小窗：页面本身不能有底色，圆角才不会被方块切断 */
html,
body.tray-body,
body.tray-body #app {
  background: transparent !important;
  overflow: hidden;
}

body.tray-body::before {
  display: none;
}

body.tray-body {
  margin: 0;
  padding: 0;
}
</style>

<style scoped>
/*
 * 窗口比卡片大一圈（四周 SHADOW_PAD = 12px），多出来的是透明的投影余量。
 * 这个数必须和 tray.rs 里的一致，否则卡片会被窗口边缘切掉一角。
 */
.tray {
  box-sizing: border-box;
  width: 100vw;
  height: 100vh;
  padding: 12px;
}

.menu {
  box-sizing: border-box;
  width: 100%;
  height: 100%;
  display: flex;
  flex-direction: column;
  padding: 6px;
  /* 行高加起来正好填满 180px 的内高（194 - 2 边框 - 12 内边距），见脚本注释 */
  border: 1px solid var(--border);
  border-radius: var(--radius);
  background: var(--panel);
  box-shadow: var(--shadow-md);
  overflow: hidden;
}

/* 入场：从托盘那侧轻轻顶上来。只播 130ms —— 菜单是「随手就点」的东西，
   动画再长一点就会挡手 */
.menu.in {
  animation: tray-in 130ms cubic-bezier(0.22, 0.61, 0.36, 1) both;
}

@keyframes tray-in {
  from {
    opacity: 0;
    transform: translateY(5px) scale(0.985);
  }
}

@media (prefers-reduced-motion: reduce) {
  .menu.in {
    animation: none;
  }
}

.item {
  display: flex;
  align-items: center;
  gap: 9px;
  flex: none;
  height: 33px;
  padding: 0 9px;
  border-radius: var(--radius-sm);
  color: var(--text-2);
  font-size: 13px;
  line-height: 1;
  text-align: left;
  cursor: pointer;
}

.item + .item {
  margin-top: 2px;
}

.item .ico {
  display: flex;
  color: var(--text-3);
  transition: color 120ms ease;
}

.item:hover,
.item:focus-visible {
  background: var(--hover);
  color: var(--text);
  outline: none;
}

.item:hover .ico,
.item:focus-visible .ico {
  color: var(--accent);
}

.item:active {
  background: var(--hover-strong);
}

.item:disabled {
  cursor: default;
}

/* 退出：唯一的破坏性动作，hover 走危险色，别和上面三条混成一片 */
.item.danger:hover,
.item.danger:focus-visible {
  background: var(--danger-soft);
  color: var(--danger-text);
}

.item.danger:hover .ico,
.item.danger:focus-visible .ico {
  color: var(--danger);
}

.sep {
  flex: none;
  height: 1px;
  margin: 4px 9px;
  background: var(--line-soft);
}

/* 雾璃：和侧栏、卡片同一套白玻璃，圆角也放大一档 */
[data-skin="wuli"] .menu {
  border-color: var(--glass-edge);
  border-radius: 16px;
  background: var(--glass-panel-strong);
  -webkit-backdrop-filter: blur(var(--glass-blur)) saturate(1.25);
  backdrop-filter: blur(var(--glass-blur)) saturate(1.25);
}

[data-skin="wuli"] .item {
  border-radius: 10px;
}
</style>
