import { readonly, ref } from "vue";

/**
 * 通用确认弹窗。
 *
 * 为什么不用 `window.confirm`：Tauri v2 + WebView2 下它**不弹窗、直接返回 true**，
 * 于是"删除清单"一点就删（这是用户报的 bug 的根因）。这里自己实现一个。
 */
export interface ConfirmOptions {
  title: string;
  /** 正文，可以多段用 \n 分隔 */
  message?: string;
  /** 补充说明，用更小的字显示在正文下面 */
  detail?: string;
  confirmText?: string;
  cancelText?: string;
  /** 危险操作：确认按钮变红，默认焦点落在「取消」 */
  danger?: boolean;
}

interface ConfirmState extends ConfirmOptions {
  open: boolean;
}

const state = ref<ConfirmState>({
  open: false,
  title: "",
  danger: false,
});

/** 同一时刻只允许一个确认框；后进来的请求直接拒绝，避免堆叠 */
let pending: ((ok: boolean) => void) | null = null;

/**
 * 弹一个确认框，用户点确定 resolve(true)，取消 / Esc / 点遮罩 resolve(false)。
 */
export function ask(options: ConfirmOptions): Promise<boolean> {
  // 上一张还没关：先当作取消，防止 promise 永远悬挂
  if (pending) {
    const prev = pending;
    pending = null;
    prev(false);
  }
  state.value = {
    open: true,
    danger: false,
    confirmText: "确定",
    cancelText: "取消",
    ...options,
  };
  return new Promise<boolean>((resolve) => {
    pending = resolve;
  });
}

/** 由 ConfirmDialog.vue 调用 */
export function settle(ok: boolean) {
  const done = pending;
  pending = null;
  state.value = { ...state.value, open: false };
  // 关窗动画期间保留内容，下一帧再清空
  window.setTimeout(() => {
    if (!pending) state.value = { open: false, title: "", danger: false };
  }, 180);
  done?.(ok);
}

export function useConfirm() {
  return { state: readonly(state), ask, settle };
}
