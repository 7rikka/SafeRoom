<script setup lang="ts">
import { nextTick, onMounted, ref } from "vue";
import Icon from "@/components/Icon.vue";
import type { IconName } from "@/components/icon-paths";
import { IS_TAURI } from "@/api";

/**
 * 桌面右下角提醒窗口的内容。
 *
 * 后端一次只推一条（`notify://show`），这里负责：入场动画 → 停 3.8 秒 →
 * 淡出 → 回一句 `notify_dismiss`，后端再决定放不放下一条。
 * 页面挂载完成要主动调 `notify_ready`：冷启动时第一条提醒可能比这个页面更早到，
 * 那个时刻的事件会丢。
 */

interface Notice {
  /** created / done / error */
  kind: "created" | "done" | "error";
  title: string;
  body: string;
}

const notice = ref<Notice | null>(null);
const leaving = ref(false);
const rootEl = ref<HTMLElement | null>(null);
/** 每次来新消息都自增：用作 key，逼着卡片和进度条重新入场 */
const seq = ref(0);
let timer: number | null = null;
let lastHeight = 0;

const ICONS: Record<Notice["kind"], IconName> = {
  created: "download",
  done: "check",
  error: "alert",
};

const LABELS: Record<Notice["kind"], string> = {
  created: "开始下载",
  done: "下载完成",
  error: "下载失败",
};

async function call(command: string, args?: Record<string, unknown>) {
  if (!IS_TAURI) return;
  try {
    const { invoke } = await import("@tauri-apps/api/core");
    await invoke(command, args);
  } catch {
    /* 提醒窗口只是附属功能，出异常不要连累主程序 */
  }
}

/**
 * 卡片高度由内容撑开（不再固定窗口高度），量到真实高度后告诉后端收放窗口；
 * 后端会按新高度重新贴右下角。短文案不空、长文案不裁。
 */
async function syncHeight() {
  if (!IS_TAURI || !notice.value || !rootEl.value) return;
  const h = Math.ceil(rootEl.value.offsetHeight);
  if (!h || h === lastHeight) return;
  lastHeight = h;
  await call("notify_resize", { height: h });
}

function show(next: Notice) {
  leaving.value = false;
  notice.value = next;
  seq.value += 1;
  syncTheme();
  void nextTick(() => void syncHeight());
  if (timer !== null) window.clearTimeout(timer);
  timer = window.setTimeout(dismiss, 3800);
}

/**
 * 提醒窗口是独立页面，启动时套过一次主题；主界面后来切了深色/浅色、换了皮肤，
 * 这里每次弹之前再对齐一次，免得半夜弹出一张白卡片、或者雾璃下弹出一张实色卡。
 */
function syncTheme() {
  try {
    const saved = localStorage.getItem("l4d2.theme");
    if (saved === "dark" || saved === "light") {
      document.documentElement.dataset.theme = saved;
      document.documentElement.style.colorScheme = saved;
    }
    const skin = localStorage.getItem("l4d2.skin");
    if (skin === "liubai" || skin === "wuli") {
      document.documentElement.dataset.skin = skin;
    }
    const accent = localStorage.getItem("l4d2.accent");
    if (accent) document.documentElement.dataset.accent = accent;
  } catch {
    /* 存储不可用时保持现状 */
  }
  syncCustomAccent();
}

/**
 * 自定义配色的两个端点在 localStorage 里，靠一段动态样式落到
 * `[data-skin="wuli"][data-accent="custom"]` 上（和主界面、托盘菜单同一套写法）。
 * 注意不能把这两个值写成内联变量：内联权重比任何选择器都高，切回留白皮肤
 * 时会把留白的固定色也一起改掉。
 */
function syncCustomAccent() {
  try {
    const style = document.getElementById("sr-accent-custom");
    if (localStorage.getItem("l4d2.accent") !== "custom") {
      style?.remove();
      return;
    }
    const pair = JSON.parse(localStorage.getItem("l4d2.accentCustom") || "null") as
      | { a?: string; b?: string }
      | null;
    const isHex = (v: unknown): v is string =>
      typeof v === "string" && /^#[0-9a-f]{6}$/i.test(v);
    if (!pair || !isHex(pair.a) || !isHex(pair.b)) return;
    const css = `[data-skin="wuli"][data-accent="custom"]{--accent:${pair.a};--accent-2:${pair.b}}`;
    if (style) {
      if (style.textContent !== css) style.textContent = css;
      return;
    }
    const created = document.createElement("style");
    created.id = "sr-accent-custom";
    created.textContent = css;
    document.head.appendChild(created);
  } catch {
    /* 存储不可用时保持现状 */
  }
}

function dismiss() {
  if (timer !== null) {
    window.clearTimeout(timer);
    timer = null;
  }
  if (!notice.value || leaving.value) return;
  leaving.value = true;
  // 等淡出动画走完再让后端藏窗口，否则会硬切
  window.setTimeout(() => {
    notice.value = null;
    leaving.value = false;
    void call("notify_dismiss");
  }, 170);
}

onMounted(async () => {
  window.addEventListener("keydown", (e) => {
    if (e.key === "Escape") dismiss();
  });
  // 字号/主题切换导致文字换行数变化时补一次同步；高度没变会被 lastHeight 过滤掉
  if (typeof ResizeObserver !== "undefined" && rootEl.value) {
    new ResizeObserver(() => void syncHeight()).observe(rootEl.value);
  }
  if (!IS_TAURI) return;
  const { listen } = await import("@tauri-apps/api/event");
  await listen<Notice>("notify://show", (event) => show(event.payload));
  await call("notify_ready");
});
</script>

<template>
  <div ref="rootEl" class="notify-root" :class="{ leaving }">
    <div
      v-if="notice"
      :key="seq"
      class="notice"
      :class="notice.kind"
      role="status"
      @click="dismiss"
    >
      <span class="notice-icon">
        <Icon :name="ICONS[notice.kind]" :size="18" />
      </span>

      <div class="notice-text">
        <div class="notice-label">{{ LABELS[notice.kind] }}</div>
        <div class="notice-title" :title="notice.title">{{ notice.title }}</div>
        <p class="notice-body">{{ notice.body }}</p>
      </div>

      <!-- 底部这条细线走完就代表这条提醒要消失了；放在卡片里，靠 overflow 收进圆角 -->
      <div :key="`life-${seq}`" class="life" />
    </div>
  </div>
</template>

<style>
/* 提醒窗口是透明的无边框小窗：页面本身不能有底色，圆角才不会被方块切断 */
html,
body.notify-body,
body.notify-body #app {
  background: transparent !important;
  overflow: hidden;
}

body.notify-body::before {
  display: none;
}

body.notify-body {
  margin: 0;
  padding: 0;
}
</style>

<style scoped>
.notify-root {
  box-sizing: border-box;
  width: 100vw;
  /* 高度由卡片内容决定，后端按这里的真实高度收放窗口（见 syncHeight） */
  height: auto;
  padding: 6px;
  animation: notice-in 180ms ease-out both;
}

.notify-root.leaving {
  animation: notice-out 170ms ease-in both;
}

.notice {
  position: relative;
  display: flex;
  align-items: center;
  gap: 11px;
  /* 高度随文字行数撑开，短文案不空、长文案不裁；窗口尺寸由 syncHeight 回传 */
  height: auto;
  box-sizing: border-box;
  padding: 10px 13px;
  border: 1px solid var(--border);
  border-radius: 12px;
  /* 这是悬在桌面上的透明小窗，卡片底下没有页面底色垫着：雾璃的 `--panel` 是
     `.72` 的白玻璃，直接用会连桌面壁纸一起透出来（看着像半透明贴纸），
     `backdrop-filter` 也糊不到窗口外面的东西。这里改用各皮肤的不透明面板
     `--panel-solid`（雾璃那格掺了 accent，卡片的暖色调和主窗口一致），
     留白没定义这一格就退回本来就是实色的 `--panel`。 */
  background: var(--panel-solid, var(--panel));
  box-shadow: var(--shadow-md);
  cursor: pointer;
  overflow: hidden;
}

/* 左侧色条区分状态，不靠颜色也能从图标和文字看出来 */
.notice::before {
  content: "";
  position: absolute;
  left: 0;
  top: 0;
  bottom: 0;
  width: 3px;
  background: var(--accent);
}

.notice.done::before {
  background: var(--ok);
}

.notice.error::before {
  background: var(--danger);
}

.notice-icon {
  flex: 0 0 auto;
  display: grid;
  place-items: center;
  width: 32px;
  height: 32px;
  border-radius: 9px;
  background: var(--accent-soft);
  color: var(--accent-text);
}

.notice.done .notice-icon {
  background: var(--ok-soft);
  color: var(--ok-text);
}

.notice.error .notice-icon {
  background: var(--danger-soft);
  color: var(--danger-text);
}

.notice-text {
  flex: 1 1 auto;
  min-width: 0;
}

/* 标签独占一行的小字，标题另起一行用满整宽：以前两者挤在同一行，
   标签先吃掉一截，长标题剩下没多少空间、很快就被截成「…」 */
.notice-label {
  font-size: 10px;
  font-weight: 600;
  letter-spacing: 0.02em;
  color: var(--text-3);
  line-height: 1.3;
}

.notice-title {
  margin-top: 1px;
  font-size: 12.5px;
  font-weight: 600;
  color: var(--text);
  line-height: 1.35;
  /* 通知窗口高度固定，标题最多两行，再长就省略；悬停 title 属性看全名 */
  display: -webkit-box;
  -webkit-line-clamp: 2;
  -webkit-box-orient: vertical;
  overflow: hidden;
  word-break: break-word;
}

.notice-body {
  margin: 2px 0 0;
  font-size: 10.5px;
  line-height: 1.35;
  color: var(--text-2);
  /* 失败原因可能很长，最多两行，多余的省略 */
  display: -webkit-box;
  -webkit-line-clamp: 2;
  -webkit-box-orient: vertical;
  overflow: hidden;
  word-break: break-word;
}

/* 底部那条细线走完就代表这条提醒要消失了（贴卡片底边，被圆角裁掉两角） */
.life {
  position: absolute;
  left: 0;
  right: 0;
  bottom: 0;
  height: 2px;
  background: var(--accent-line);
  transform-origin: left center;
  animation: life 3800ms linear both;
}

@keyframes life {
  from {
    transform: scaleX(1);
  }
  to {
    transform: scaleX(0);
  }
}

@keyframes notice-in {
  from {
    opacity: 0;
    transform: translateY(10px) scale(0.98);
  }
  to {
    opacity: 1;
    transform: translateY(0) scale(1);
  }
}

@keyframes notice-out {
  from {
    opacity: 1;
    transform: translateY(0) scale(1);
  }
  to {
    opacity: 0;
    transform: translateY(6px) scale(0.98);
  }
}
</style>
