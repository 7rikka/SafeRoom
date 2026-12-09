<script setup lang="ts">
import { nextTick, ref, watch } from "vue";
import { settle, settleChoice, useConfirm } from "@/composables/useConfirm";

/**
 * 全局确认框。
 *
 * 外壳带 `.overlay` / `.dialog` 两个类名：雾璃皮肤只认这两个钩子
 * （skin-wuli.css 里 `body .overlay .dialog` 那条），玻璃、圆角和背景模糊靠它生效。
 * 遮罩直接用皮肤的 `--overlay`（浅色下 8%），页面退后一层靠模糊而不是压暗。
 */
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
      boxEl.value?.querySelector<HTMLButtonElement>(".confirm-actions .btn-primary")?.focus();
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
    <Transition name="dlg">
      <div
        v-if="state.open"
        class="confirm-overlay overlay"
        @click.self="settle(false)"
        @keydown="onKey"
      >
        <div
          ref="boxEl"
          class="confirm-box dialog"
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
                :class="action.primary ? 'btn-primary' : ''"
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
                :class="state.danger ? 'cf-danger' : 'btn-primary'"
                @click="settle(true)"
              >
                {{ state.confirmText || "确定" }}
              </button>
            </template>
          </div>
        </div>
      </div>
    </Transition>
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
  /* 遮罩走皮肤的 --overlay（浅色下是很淡的一层主色雾）。
     页面「退后一层」靠的是下面的模糊，不是压暗 —— 把颜色加重只会让整页发灰。
     模糊 3px 和新建库、迁移库那些弹窗一致：再大标题栏和侧栏就糊成一片了。 */
  background: var(--overlay);
  backdrop-filter: blur(3px);
}

/* 圆角 14 是留白皮肤的基准，雾璃那份皮肤规则会把它抬到 22（权重更高） */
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

/* 危险动作：实心 --danger，阴影也用它自己的色，别拿主色那套 */
.btn.cf-danger {
  background: var(--danger);
  border-color: color-mix(in srgb, var(--danger) 76%, #000);
  color: #fff;
  box-shadow: 0 6px 16px -10px color-mix(in srgb, var(--danger) 90%, transparent);
}

.btn.cf-danger:hover:not(:disabled) {
  background: color-mix(in srgb, var(--danger) 88%, #000);
  border-color: color-mix(in srgb, var(--danger) 70%, #000);
}
</style>
