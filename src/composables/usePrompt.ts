import { ref } from "vue";

/**
 * 应用内文本输入框（替代 `window.prompt`）。
 *
 * WebView2 里 `window.prompt` 和 `confirm` 一样：不弹窗、直接返回空值，
 * 所以凡是需要用户输入一个名字的地方（重命名 / 给合集起名 / 清单名）都走这里。
 */

export interface PromptOptions {
  title: string;
  message?: string;
  /** 输入框上方的字段名 */
  label?: string;
  placeholder?: string;
  /** 预填值（重命名时就是原名） */
  value?: string;
  confirmText?: string;
  /** 允许留空（少数场景，比如清空自定义名） */
  allowEmpty?: boolean;
  /** 字符上限；不给就不限制（合集名走这条，名称只存 json，不参与路径） */
  maxLength?: number;
}

interface PromptState extends PromptOptions {
  open: boolean;
}

const state = ref<PromptState>({
  open: false,
  title: "",
  value: "",
});

let resolver: ((value: string | null) => void) | null = null;

export function usePrompt() {
  return { state };
}

/** 打开输入框；用户取消或按 Esc 时返回 null */
export function promptText(options: PromptOptions): Promise<string | null> {
  // 上一个还没关就又开一个：把旧的当取消处理，避免 resolver 泄漏
  resolver?.(null);
  state.value = {
    open: true,
    allowEmpty: false,
    confirmText: "确定",
    value: options.value ?? "",
    ...options,
  };
  return new Promise((resolve) => {
    resolver = resolve;
  });
}

export function settlePrompt(value: string | null) {
  const resolve = resolver;
  resolver = null;
  state.value = { ...state.value, open: false };
  resolve?.(value);
}
