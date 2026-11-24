import { readonly, ref } from "vue";

/**
 * 通用确认弹窗。
 *
 * 为什么不用 `window.confirm`：Tauri v2 + WebView2 下它**不弹窗、直接返回 true**，
 * 于是"删除清单"一点就删（这是用户报的 bug 的根因）。这里自己实现一个。
 */
/** 多选一的一个按钮 */
export interface ConfirmAction {
  label: string;
  /** 点这个按钮时 askChoice 返回的值 */
  value: string;
  /** 强调色（主按钮），默认焦点也落在它上面 */
  primary?: boolean;
}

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
  /** 三个及以上选择时用：按顺序渲染按钮，配 askChoice 使用 */
  actions?: ConfirmAction[];
}

interface ConfirmState extends ConfirmOptions {
  open: boolean;
}

const state = ref<ConfirmState>({
  open: false,
  title: "",
  danger: false,
});

/**
 * 同一时刻只允许一个确认框；后进来的请求直接拒绝，避免堆叠。
 * 值可能是 boolean（ask）或 string | null（askChoice），所以这里用联合类型。
 */
let pending: ((value: boolean | string | null) => void) | null = null;

/** 上一张还没关时先把它收掉，防止 promise 永远悬挂 */
function dropPending() {
  if (pending) {
    const prev = pending;
    pending = null;
    prev(false);
  }
}

/**
 * 弹一个确认框，用户点确定 resolve(true)，取消 / Esc / 点遮罩 resolve(false)。
 */
export function ask(options: ConfirmOptions): Promise<boolean> {
  dropPending();
  state.value = {
    open: true,
    danger: false,
    confirmText: "确定",
    cancelText: "取消",
    ...options,
  };
  return new Promise<boolean>((resolve) => {
    pending = (value) => resolve(value === true);
  });
}

/**
 * 多选一的弹窗：按钮内容由 `actions` 决定，返回所点按钮的 `value`。
 *
 * 取消 / Esc / 点遮罩返回 `null`——调用方据此区分「选了某个方式」和「不想弄了」，
 * 这是两件不同的事（前者继续推送，后者必须中止）。
 */
export function askChoice(
  options: ConfirmOptions & { actions: ConfirmAction[] },
): Promise<string | null> {
  dropPending();
  state.value = { open: true, danger: false, ...options };
  return new Promise<string | null>((resolve) => {
    pending = (value) => resolve(typeof value === "string" ? value : null);
  });
}

/** 由 ConfirmDialog.vue 调用 */
export function settle(ok: boolean) {
  finish(ok);
}

/** 由 ConfirmDialog.vue 调用：多选一按钮 */
export function settleChoice(value: string | null) {
  finish(value);
}

function finish(value: boolean | string | null) {
  const done = pending;
  pending = null;
  state.value = { ...state.value, open: false };
  // 关窗动画期间保留内容，下一帧再清空
  window.setTimeout(() => {
    if (!pending) state.value = { open: false, title: "", danger: false };
  }, 180);
  done?.(value);
}

export function useConfirm() {
  return { state: readonly(state), ask, askChoice, settle, settleChoice };
}
