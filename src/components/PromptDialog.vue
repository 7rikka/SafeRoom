<script setup lang="ts">
import { computed, nextTick, ref, watch } from "vue";
import { settlePrompt, usePrompt } from "@/composables/usePrompt";

/**
 * 输入框弹窗（新建/重命名文件夹、清单名…）。
 *
 * 挂载在 App.vue 一次，全局 `promptText()` 都能用它。
 * 注意 Esc/Enter 要 `stopPropagation`：底下可能还压着别的弹窗的快捷键。
 */
const { state } = usePrompt();
const inputEl = ref<HTMLInputElement | null>(null);

const draft = ref("");
const settled = ref(false);

watch(
  () => state.value.open,
  async (open) => {
    if (!open) return;
    settled.value = false;
    draft.value = state.value.value ?? "";
    await nextTick();
    inputEl.value?.focus();
    inputEl.value?.select();
  },
);

const trimmed = computed(() => draft.value.trim());
const canSubmit = computed(() => {
  if (state.value.allowEmpty) return true;
  return trimmed.value.length > 0;
});

function submit() {
  if (!canSubmit.value || settled.value) return;
  settled.value = true;
  settlePrompt(trimmed.value);
}

function cancel() {
  if (settled.value) return;
  settled.value = true;
  settlePrompt(null);
}

function onKey(event: KeyboardEvent) {
  event.stopPropagation();
  if (event.key === "Escape") {
    event.preventDefault();
    cancel();
  } else if (event.key === "Enter") {
    event.preventDefault();
    submit();
  }
}
</script>

<template>
  <Teleport to="body">
    <!-- overlay / dialog 这两个类名是皮肤钩子：雾璃只认它们（glass + 22px 圆角） -->
    <Transition name="dlg">
      <div v-if="state.open" class="prompt-overlay overlay" @click.self="cancel">
        <div class="prompt-box dialog" role="dialog" aria-modal="true" :aria-label="state.title">
          <h3 class="prompt-title">{{ state.title }}</h3>
          <p v-if="state.message" class="prompt-msg">{{ state.message }}</p>
          <label v-if="state.label" class="prompt-label">{{ state.label }}</label>
          <input
            ref="inputEl"
            v-model="draft"
            class="input prompt-input"
            spellcheck="false"
            :placeholder="state.placeholder ?? ''"
            :maxlength="state.maxLength"
            @keydown="onKey"
          />
          <p class="prompt-foot">
            <span v-if="!canSubmit" class="faint">名称不能为空</span>
            <span v-else-if="state.maxLength" class="faint">{{ trimmed.length }} / {{ state.maxLength }}</span>
          </p>
          <div class="prompt-actions">
            <button class="btn" @click="cancel">取消</button>
            <button class="btn btn-primary" :disabled="!canSubmit" @click="submit">
              {{ state.confirmText || "确定" }}
            </button>
          </div>
        </div>
      </div>
    </Transition>
  </Teleport>
</template>

<style scoped>
.prompt-overlay {
  position: fixed;
  inset: 0;
  /* 和确认框同一层，低于 Toast */
  z-index: 76;
  display: flex;
  align-items: center;
  justify-content: center;
  padding: 24px;
  /* 皮肤给的遮罩已经很淡（浅色下 8%），这里直接用；分层主要靠模糊，3px 和其余弹窗一致 */
  background: var(--overlay);
  backdrop-filter: blur(3px);
}

.prompt-box {
  width: min(400px, 100%);
  padding: 18px 20px 16px;
  border-radius: 14px;
  background: var(--panel);
  border: 1px solid var(--border-strong);
  box-shadow: var(--shadow-lg);
}

.prompt-title {
  margin: 0 0 8px;
  font-size: 14.5px;
  font-weight: 600;
  color: var(--text);
}

.prompt-msg {
  margin: 0 0 10px;
  font-size: 12.5px;
  line-height: 1.7;
  color: var(--text-2);
}

.prompt-label {
  display: block;
  margin-bottom: 5px;
  font-size: 11.5px;
  color: var(--text-3);
}

.prompt-input {
  width: 100%;
}

.prompt-foot {
  margin: 5px 0 0;
  min-height: 14px;
  font-size: 10.5px;
  text-align: right;
}

.prompt-actions {
  display: flex;
  justify-content: flex-end;
  gap: 8px;
  margin-top: 10px;
}
</style>
