<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref } from "vue";
import type { ContextMenuItem } from "@/context-menu";
import { uiZoom } from "@/utils";
import Icon from "./Icon.vue";

/**
 * 全局右键菜单。
 *
 * Teleport 到 body + `position: fixed`：库页面是 `overflow-y: auto` 的容器，
 * 菜单留在里面会被裁掉一半（尤其在列表最底部右键时）。
 *
 * 定位策略：先按鼠标位置放，`nextTick` 量出实际尺寸后，超出视口就往回收
 * （右边界变左展开、下边界变上展开）。所以靠近屏幕边缘右键也能完整显示。
 */
const props = defineProps<{
  x: number;
  y: number;
  items: ContextMenuItem[];
  /** 子菜单为空时的占位标题 */
  emptyHint?: string;
  /**
   * 禁用项也照样画出来（置灰不可点）。
   *
   * 默认 false：库页 / 工具箱的菜单只列「此刻能做」的动作，禁用的直接不显示。
   * 输入框右键菜单要固定三格「全选 / 复制 / 粘贴」，当前用不了的置灰而不是消失，
   * 由调用方传 true。
   */
  keepDisabled?: boolean;
}>();

const emit = defineEmits<{ (e: "close"): void }>();

// 调用方可以 `import ContextMenu from ...` 同时从 "@/context-menu" 拿类型
defineOptions({ inheritAttrs: false });

const rootEl = ref<HTMLElement | null>(null);

const pos = ref({ left: props.x / uiZoom(), top: props.y / uiZoom() });
/** 当前展开的子菜单：父项 key + 它在屏幕上的锚点 */
const openSub = ref<{ key: string; left: number; top: number } | null>(null);
const subEl = ref<HTMLElement | null>(null);

const visible = computed(() =>
  props.items.filter(
    (i) => props.keepDisabled || i.divider || !i.disabled || i.children?.length,
  ),
);

function clamp() {
  const el = rootEl.value;
  if (!el) return;
  const zoom = uiZoom();
  const rect = el.getBoundingClientRect();
  const width = rect.width / zoom;
  const height = rect.height / zoom;
  const vw = window.innerWidth / zoom;
  const vh = window.innerHeight / zoom;
  const pad = 6;
  let left = props.x / zoom;
  let top = props.y / zoom;
  if (left + width > vw - pad) left = Math.max(pad, vw - pad - width);
  if (top + height > vh - pad) top = Math.max(pad, vh - pad - height);
  pos.value = { left, top };
}

/** 子菜单锚点：贴着父项右侧，超出视口就翻到左侧（同样要折算 zoom） */
function anchorSub(item: ContextMenuItem, target: DOMRect) {
  const zoom = uiZoom();
  const vw = window.innerWidth / zoom;
  const vh = window.innerHeight / zoom;
  const width = 208;
  let left = target.right / zoom - 2;
  if (left + width > vw - 6) left = Math.max(6, target.left / zoom - width + 2);
  // 顶部先跟父项对齐，越界与否等渲染出来量到真实高度再收（见 fitSub）
  openSub.value = { key: item.key, left, top: Math.min(target.top / zoom - 4, vh - 80) };
}

/** 子菜单渲染后按真实高度兜底：贴着底边就往上提，别让最后几项掉出视口 */
function fitSub() {
  const el = subEl.value;
  const sub = openSub.value;
  if (!el || !sub) return;
  const zoom = uiZoom();
  const height = el.getBoundingClientRect().height / zoom;
  const vh = window.innerHeight / zoom;
  const pad = 6;
  if (sub.top + height > vh - pad) sub.top = Math.max(pad, vh - pad - height);
}

/** 先按父项位置摆，再量尺寸修正——否则只能靠猜一个「大概 240px」的高度 */
async function showSub(item: ContextMenuItem, target: DOMRect) {
  anchorSub(item, target);
  await nextTick();
  fitSub();
}

function openSubmenu(item: ContextMenuItem, event: MouseEvent) {
  if (!item.children?.length) {
    openSub.value = null;
    return;
  }
  void showSub(item, (event.currentTarget as HTMLElement).getBoundingClientRect());
}

function pick(item: ContextMenuItem) {
  if (item.divider || item.disabled) return;
  if (item.children?.length) return;
  // 先关菜单再干活：有些 action 会当场弹对话框（重命名、建合集…），
  // 等它 resolve 才关的话菜单会一直挂在对话框后面。原生菜单也是点完就消失。
  emit("close");
  void Promise.resolve(item.action?.()).catch((err) => {
    console.error("[context-menu] action failed", err);
  });
}

function onDocPointer(event: PointerEvent) {
  const target = event.target as Node;
  if (rootEl.value?.contains(target)) return;
  if (subEl.value?.contains(target)) return;
  emit("close");
}

function onKey(event: KeyboardEvent) {
  if (event.key === "Escape") {
    emit("close");
    return;
  }
  // 右方向键展开当前（第一项有子菜单的）子菜单，符合传统菜单习惯
  if (event.key === "ArrowRight" && !openSub.value) {
    const item = visible.value.find((i) => i.children?.length);
    if (item) {
      const el = rootEl.value?.querySelector<HTMLElement>(`[data-key="${item.key}"]`);
      if (el) void showSub(item, el.getBoundingClientRect());
    }
  }
}

onMounted(() => {
  void nextTick(clamp);
  window.addEventListener("pointerdown", onDocPointer, true);
  window.addEventListener("keydown", onKey, true);
  window.addEventListener("blur", close, { once: true });
  window.addEventListener("resize", close, { once: true });
});

function close() {
  emit("close");
}

onBeforeUnmount(() => {
  window.removeEventListener("pointerdown", onDocPointer, true);
  window.removeEventListener("keydown", onKey, true);
  window.removeEventListener("blur", close);
  window.removeEventListener("resize", close);
});

const subItems = computed(() => {
  const parent = visible.value.find((i) => i.key === openSub.value?.key);
  return parent?.children ?? [];
});
</script>

<template>
  <Teleport to="body">
    <Transition name="ctx" appear>
      <div
        ref="rootEl"
        class="ctx"
        :style="{ left: `${pos.left}px`, top: `${pos.top}px` }"
        role="menu"
        @contextmenu.prevent
      >
        <template v-for="item in visible" :key="item.key">
          <div v-if="item.divider" class="ctx-divider" role="separator" />
          <button
            v-else
            :data-key="item.key"
            class="ctx-item"
            :class="{ danger: item.danger, off: item.disabled, open: openSub?.key === item.key }"
            role="menuitem"
            :disabled="item.disabled"
            @mouseenter="openSubmenu(item, $event)"
            @click="pick(item)"
          >
            <Icon v-if="item.icon" :name="item.icon" :size="14" class="ctx-icon" />
            <span class="ctx-label">{{ item.label }}</span>
            <span v-if="item.hint" class="ctx-hint">{{ item.hint }}</span>
            <Icon v-if="item.children?.length" name="chevronRight" :size="12" class="ctx-arrow" />
          </button>
        </template>
        <p v-if="!visible.length" class="ctx-empty">{{ emptyHint ?? "没有可用操作" }}</p>
      </div>
    </Transition>

    <Transition name="ctx" appear>
      <div
        v-if="openSub && subItems.length"
        ref="subEl"
        class="ctx sub"
        :style="{ left: `${openSub.left}px`, top: `${openSub.top}px` }"
        role="menu"
        @contextmenu.prevent
      >
        <!-- 子菜单也要走 divider 分支：直接 v-for 渲染成 button，分隔线会变成一条 30px 的空白 -->
        <template v-for="item in subItems" :key="item.key">
          <div v-if="item.divider" class="ctx-divider" role="separator" />
          <button
            v-else
            class="ctx-item"
            :class="{ danger: item.danger, off: item.disabled }"
            role="menuitem"
            :disabled="item.disabled"
            @click="pick(item)"
          >
            <Icon v-if="item.icon" :name="item.icon" :size="14" class="ctx-icon" />
            <span class="ctx-label">{{ item.label }}</span>
            <span v-if="item.hint" class="ctx-hint">{{ item.hint }}</span>
          </button>
        </template>
      </div>
    </Transition>
  </Teleport>
</template>

<style scoped>
.ctx {
  position: fixed;
  z-index: 5400;
  min-width: 186px;
  max-width: 300px;
  padding: 5px;
  border-radius: 10px;
  background: var(--menu-bg, var(--panel));
  border: 1px solid var(--border-strong);
  box-shadow: var(--shadow-lg);
  backdrop-filter: blur(10px);
}

/*
 * 出场：右键那一瞬间从光标处轻轻落下。
 *
 * 只做进场——菜单是被调用方 `v-if` 直接摘掉的，没有退场的时机（见模板里的说明）。
 * 110ms 足够盖住「啪」地一下，再长就会觉得菜单在等人。
 */
.ctx-enter-active {
  transition: opacity 0.11s ease, transform 0.11s cubic-bezier(0.22, 0.61, 0.36, 1);
}
.ctx-enter-from {
  opacity: 0;
  /* 只挪 3px、不缩放：clamp() 在 mounted 那一刻量尺寸，缩放会让量到的宽高偏小，
     菜单贴着视口边缘时就会溢出去几像素 */
  transform: translateY(-3px);
}

.ctx.sub {
  z-index: 5401;
  max-height: 320px;
  overflow-y: auto;
}

.ctx-item {
  display: flex;
  align-items: center;
  gap: 8px;
  width: 100%;
  height: 30px;
  padding: 0 8px;
  border-radius: 6px;
  font-size: 12.5px;
  color: var(--text-2);
  text-align: left;
  transition: background 0.12s, color 0.12s;
}

.ctx-item:not(.off):hover,
.ctx-item.open {
  background: var(--hover-strong);
  color: var(--text);
}

.ctx-item.danger {
  color: var(--danger-text);
}

.ctx-item.danger:not(.off):hover {
  background: var(--danger-soft);
}

.ctx-item.off {
  opacity: 0.42;
  cursor: default;
}

.ctx-icon {
  flex: 0 0 auto;
  color: var(--text-3);
}

.ctx-item:hover .ctx-icon {
  color: inherit;
}

.ctx-label {
  flex: 1;
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.ctx-hint {
  flex: 0 0 auto;
  font-size: 10.5px;
  color: var(--text-3);
  font-variant-numeric: tabular-nums;
}

.ctx-arrow {
  flex: 0 0 auto;
  color: var(--text-3);
}

.ctx-divider {
  height: 1px;
  margin: 4px 6px;
  background: var(--line-soft);
}

.ctx-empty {
  padding: 8px 10px;
  font-size: 11.5px;
  color: var(--text-3);
}
</style>
