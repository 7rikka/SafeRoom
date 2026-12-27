import { ref } from "vue";

export type ToastType = "success" | "error" | "info";

export interface ToastItem {
  id: number;
  type: ToastType;
  message: string;
}

const toasts = ref<ToastItem[]>([]);
let seq = 0;

function push(type: ToastType, message: string, ttl = 3200) {
  const id = ++seq;
  toasts.value.push({ id, type, message });
  window.setTimeout(() => dismiss(id), ttl);
}

function dismiss(id: number) {
  toasts.value = toasts.value.filter((t) => t.id !== id);
}

export function useToast() {
  return {
    toasts,
    dismiss,
    success: (msg: string) => push("success", msg),
    error: (msg: string) => push("error", msg, 4200),
    /** 安全警告：文案较长，多留一会儿让人看清 */
    warn: (msg: string) => push("error", msg, 6500),
    info: (msg: string) => push("info", msg),
  };
}
