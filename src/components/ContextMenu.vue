<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref } from "vue";
import type { ContextMenuItem } from "@/context-menu";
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
  /** 子菜单标题（例如「移动到文件夹」列表为空时的占位） */
  emptyHint?: string;
}>();

const emit = defineEmits<{ (e: "close"): void }>();

// 调用方可以 `import ContextMenu from ...` 同时从 "@/context-menu" 拿类型
defineOptions({ inheritAttrs: false });

const rootEl = ref<HTMLElement | null>(null);
const pos = ref({ left: props.x, top: props.y });
/** 当前展开的子菜单：父项 key + 它在屏幕上的锚点 */
const openSub = ref<{ key: string; left: number; top: number } | null>(null);
const subEl = ref<HTMLElement | null>(null);

const visible = computed(() => props.items.filter((i) => i.divider || !i.disabled || i.children?.length));

function clamp() {
  const el = rootEl.value;
  if (!el) return;
  const rect = el.getBoundingClientRect();
  let left = props.x;
  let top = props.y;
  const pad = 6;
  if (left + rect.width > window.innerWidth - pad) left = Math.max(pad, window.innerWidth - pad - rect.width);
  if (top + rect.height > window.innerHeight - pad) top = Math.max(pad, window.innerHeight - pad - rect.height);
  pos.value = { left, top };
}

function openSubmenu(item: ContextMenuItem, event: MouseEvent) {
  if (!item.children?.length) {
    openSub.value = null;
    return;
  }
  const target = (event.currentTarget as HTMLElement).getBoundingClientRect();
  // 子菜单默认贴着父项右侧，超出视口就翻到左侧
  const width = 208;
  let left = target.right - 2;
  if (left + width > window.innerWidth - 6) left = Math.max(6, target.left - width + 2);
  openSub.value = { key: item.key, left, top: Math.min(target.top - 4, window.innerHeight - 240) };
}

async function pick(item: ContextMenuItem) {
  if (item.divider || item.disabled) return;
  if (item.children?.length) return;
  await item.action?.();
  emit("close");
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
      if (el) {
        const rect = el.getBoundingClientRect();
        openSub.value = {
          key: item.key,
          left: rect.right - 2,
          top: Math.min(rect.top - 4, window.innerHeight - 240),
        };
      }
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

    <div
      v-if="openSub && subItems.length"
      ref="subEl"
      class="ctx sub"
      :style="{ left: `${openSub.left}px`, top: `${openSub.top}px` }"
      role="menu"
      @contextmenu.prevent
    >
      <button
        v-for="item in subItems"
        :key="item.key"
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
    </div>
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
