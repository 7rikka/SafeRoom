<script setup lang="ts">
import { computed } from "vue";

const props = withDefaults(
  defineProps<{ modelValue: boolean; busy?: boolean; disabled?: boolean }>(),
  { busy: false, disabled: false },
);

const emit = defineEmits<{ (e: "update:modelValue", value: boolean): void }>();

const label = computed(() => (props.modelValue ? "已启用，点击禁用" : "已禁用，点击启用"));

function onClick() {
  if (props.busy || props.disabled) return;
  emit("update:modelValue", !props.modelValue);
}
</script>

<template>
  <button
    type="button"
    class="toggle"
    :class="{ on: modelValue, busy }"
    :disabled="disabled || busy"
    :aria-pressed="modelValue"
    :title="label"
    @click.stop="onClick"
  >
    <span class="knob">
      <span v-if="busy" class="dot-spinner" />
    </span>
  </button>
</template>

<style scoped>
.toggle {
  position: relative;
  /* 放在 flex 行里时会被压缩成窄圆，滑块就跑到轨道外面去了 */
  flex: 0 0 auto;
  width: 40px;
  height: 22px;
  border-radius: 999px;
  background: var(--switch-track);
  border: 1px solid var(--switch-border);
  padding: 0;
  transition: background 0.18s ease, border-color 0.18s ease;
  box-shadow: inset 0 1px 2px rgba(0, 0, 0, 0.18);
}

.toggle:hover:not(:disabled) {
  border-color: var(--border-strong);
}

.toggle.on {
  background: var(--switch-on);
  border-color: var(--ok);
}

.knob {
  position: absolute;
  top: 2px;
  left: 2px;
  width: 16px;
  height: 16px;
  border-radius: 50%;
  background: var(--switch-knob);
  display: grid;
  place-items: center;
  transition: transform 0.18s cubic-bezier(0.4, 1.6, 0.6, 1);
  box-shadow: var(--switch-knob-shadow);
}

.toggle.on .knob {
  transform: translateX(18px);
}

.toggle:disabled {
  opacity: 0.6;
  cursor: default;
}

.dot-spinner {
  width: 9px;
  height: 9px;
  border-radius: 50%;
  border: 1.5px solid var(--border);
  border-top-color: var(--text-2);
  animation: spin 0.7s linear infinite;
}
</style>
