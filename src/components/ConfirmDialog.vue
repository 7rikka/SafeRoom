<script setup lang="ts">
import { nextTick, ref, watch } from "vue";
import { settle, settleChoice, useConfirm } from "@/composables/useConfirm";

const { state } = useConfirm();
const cancelBtn = ref<HTMLButtonElement | null>(null);
const boxEl = ref<HTMLElement | null>(null);

/** 多选一的主按钮（没标 primary 就取第一个） */
const primaryAction = () =>
  state.value.actions?.find((a) => a.primary) ?? state.value.actions?.[0];

watch(
  () => state.value.open,
  async (open) => {
    if (!open) return;
    await nextTick();
    if (state.value.actions?.length) {
      // 多选一：焦点落在主按钮上，回车即选它
      boxEl.value?.querySelector<HTMLButtonElement>(".confirm-actions .btn.primary")?.focus();
      return;
    }
    // 默认焦点给「取消」：手一抖敲回车也不会删东西
    cancelBtn.value?.focus();
  },
);

function onKey(e: KeyboardEvent) {
  // 别让 Esc / Enter 冒泡到下面的 ModListsDialog（那边自己也有快捷键）
  e.stopPropagation();
  if (e.key === "Escape") {
    e.preventDefault();
    if (state.value.actions?.length) settleChoice(null);
    else settle(false);
  } else if (e.key === "Enter") {
    e.preventDefault();
    if (state.value.actions?.length) {
      const action = primaryAction();
      settleChoice(action ? action.value : null);
    } else {
      settle(true);
    }
  }
}
</script>

<template>
  <Teleport to="body">
    <div
      v-if="state.open"
      class="confirm-overlay"
      @click.self="settle(false)"
      @keydown="onKey"
    >
      <div
        ref="boxEl"
        class="confirm-box"
        role="alertdialog"
        aria-modal="true"
        :aria-label="state.title"
        tabindex="-1"
      >
        <h3 class="confirm-title">{{ state.title }}</h3>
        <p v-if="state.message" class="confirm-msg">{{ state.message }}</p>
        <p v-if="state.detail" class="confirm-detail">{{ state.detail }}</p>
        <div class="confirm-actions">
          <template v-if="state.actions?.length">
            <button
              v-for="action in state.actions"
              :key="action.value"
              class="btn"
              :class="action.primary ? 'primary' : ''"
              @click="settleChoice(action.value)"
            >
              {{ action.label }}
            </button>
          </template>
          <template v-else>
            <button ref="cancelBtn" class="btn" @click="settle(false)">
              {{ state.cancelText || "取消" }}
            </button>
            <button
              class="btn"
              :class="state.danger ? 'danger' : 'primary'"
              @click="settle(true)"
            >
              {{ state.confirmText || "确定" }}
            </button>
          </template>
        </div>
      </div>
    </div>
  </Teleport>
</template>

<style scoped>
.confirm-overlay {
  position: fixed;
  inset: 0;
  /* 高于 Clarity 的 70，低于 Toast 的 80 */
  z-index: 75;
  display: flex;
  align-items: center;
  justify-content: center;
  padding: 24px;
  background: var(--overlay);
  backdrop-filter: blur(2px);
}

.confirm-box {
  width: min(420px, 100%);
  padding: 18px 20px 16px;
  border-radius: 14px;
  background: var(--panel);
  border: 1px solid var(--border-strong);
  box-shadow: var(--shadow-lg);
  outline: none;
}

.confirm-title {
  margin: 0 0 8px;
  font-size: 14.5px;
  font-weight: 600;
  color: var(--text);
}

.confirm-msg {
  margin: 0;
  font-size: 12.5px;
  line-height: 1.7;
  color: var(--text-2);
  white-space: pre-wrap;
}

.confirm-detail {
  margin: 8px 0 0;
  font-size: 11.5px;
  line-height: 1.65;
  color: var(--text-dim);
  white-space: pre-wrap;
}

.confirm-actions {
  display: flex;
  justify-content: flex-end;
  gap: 8px;
  margin-top: 16px;
}

.btn.danger {
  background: var(--danger, #c0392b);
  border-color: var(--danger, #c0392b);
  color: #fff;
}

.btn.danger:hover:not(:disabled) {
  filter: brightness(1.06);
}
</style>
