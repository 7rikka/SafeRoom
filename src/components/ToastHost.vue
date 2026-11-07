<script setup lang="ts">
import Icon from "@/components/Icon.vue";
import { useToast } from "@/composables/useToast";

const { toasts, dismiss } = useToast();
</script>

<template>
  <Teleport to="body">
    <div class="toast-host">
      <TransitionGroup name="toast">
        <div v-for="t in toasts" :key="t.id" class="toast" :class="t.type" @click="dismiss(t.id)">
          <Icon
            :name="t.type === 'success' ? 'check' : t.type === 'error' ? 'alert' : 'info'"
            :size="15"
          />
          <span class="msg">{{ t.message }}</span>
        </div>
      </TransitionGroup>
    </div>
  </Teleport>
</template>

<style scoped>
.toast-host {
  position: fixed;
  right: 18px;
  bottom: 18px;
  z-index: 80;
  display: flex;
  flex-direction: column;
  gap: 8px;
  align-items: flex-end;
  pointer-events: none;
}

.toast {
  display: flex;
  align-items: center;
  gap: 9px;
  max-width: 380px;
  padding: 10px 14px;
  border-radius: 10px;
  font-size: 12.5px;
  line-height: 1.5;
  color: var(--text);
  background: var(--toast-bg);
  border: 1px solid var(--border-strong);
  box-shadow: var(--shadow-md);
  backdrop-filter: blur(8px);
  pointer-events: auto;
  cursor: pointer;
}

.toast.success {
  border-color: var(--ok-line);
  color: var(--ok-text);
}

.toast.error {
  border-color: var(--danger-line);
  color: var(--danger-text);
}

.toast.info {
  border-color: var(--info-line);
  color: var(--info-text);
}

.msg {
  min-width: 0;
}

.toast-enter-active,
.toast-leave-active {
  transition: opacity 0.22s ease, transform 0.22s ease;
}

.toast-enter-from {
  opacity: 0;
  transform: translateY(8px) scale(0.98);
}

.toast-leave-to {
  opacity: 0;
  transform: translateX(12px);
}
</style>
