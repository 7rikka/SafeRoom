<script setup lang="ts">
import { onBeforeUnmount, onMounted, ref } from "vue";
import type { ContextMenuItem } from "@/context-menu";
import { readClipboardText } from "@/api";
import { copyText } from "@/utils";
import { useToast } from "@/composables/useToast";
import ContextMenu from "./ContextMenu.vue";

/**
 * 输入框的右键菜单：全选 / 复制 / 粘贴。
 *
 * 原来输入框（搜索框、重命名、工坊链接…）放行的是 WebView2 自带的系统菜单
 * （见 main.ts 的 blockNativeContextMenu），桌面应用里那套「重新加载 / 检查」
 * 一看就像网页。这里统一换成应用自己的菜单，外观和其它右键菜单一致（同一个
 * ContextMenu 组件）。
 *
 * 挂在 document 的捕获阶段：
 *   - 输入框常嵌在表格行 / 合集卡里，父级自己也有右键菜单（重命名、质检、删除…），
 *     在捕获阶段 stopPropagation 把事件截住，免得两个菜单叠在一起弹；
 *   - 同时 preventDefault 掉 WebView 原生菜单。
 *
 * 读剪贴板走 Rust 的 clipboard_read_text（见 api.readClipboardText）：WebView2 的
 * navigator.clipboard.readText() 需要权限询问，Tauri 没接，Promise 永远不返回。
 * 写剪贴板复用 utils.copyText（navigator + execCommand 兜底）。
 */

type TextControl = HTMLInputElement | HTMLTextAreaElement;
type Field = TextControl | HTMLElement;

const toast = useToast();

/**
 * 支持 selectionStart / setSelectionRange 的 input 类型。
 * number / date / email 等读选区会抛 InvalidStateError，不进这套菜单
 * （原生菜单也不给弹）。
 */
const TEXT_INPUT_TYPES = new Set(["text", "search", "url", "tel", "password"]);

const menu = ref<{ x: number; y: number; items: ContextMenuItem[] } | null>(null);

function isField(el: Element): el is Field {
  if (el instanceof HTMLTextAreaElement) return true;
  if (el instanceof HTMLInputElement) {
    return TEXT_INPUT_TYPES.has((el.type || "text").toLowerCase());
  }
  return el instanceof HTMLElement && el.isContentEditable;
}

function resolveField(node: EventTarget | null): Field | null {
  if (!(node instanceof Element)) return null;
  const el = node.closest("input, textarea, [contenteditable]");
  if (!el || !isField(el)) return null;
  if (el instanceof HTMLInputElement || el instanceof HTMLTextAreaElement) {
    if (el.disabled) return null;
  }
  return el;
}

interface FieldState {
  value: string;
  start: number;
  end: number;
  /** 选中的文字（没选中为空串） */
  selected: string;
}

function stateOf(el: Field): FieldState {
  if (el instanceof HTMLInputElement || el instanceof HTMLTextAreaElement) {
    const value = el.value;
    const start = el.selectionStart ?? value.length;
    const end = el.selectionEnd ?? value.length;
    return { value, start, end, selected: value.slice(start, end) };
  }
  const sel = window.getSelection();
  const inside = !!sel && el.contains(sel.anchorNode);
  const selected = inside ? sel.toString() : "";
  return { value: el.textContent ?? "", start: 0, end: 0, selected };
}

/** 把焦点还回输入框，并恢复右键时的选区（菜单按钮点完焦点落在 body 上） */
function refocus(el: Field, st: FieldState) {
  el.focus({ preventScroll: true });
  if (el instanceof HTMLInputElement || el instanceof HTMLTextAreaElement) {
    el.setSelectionRange(st.start, st.end);
  }
}

function selectAll(el: Field) {
  el.focus({ preventScroll: true });
  if (el instanceof HTMLInputElement || el instanceof HTMLTextAreaElement) {
    el.select();
    return;
  }
  const range = document.createRange();
  range.selectNodeContents(el);
  const sel = window.getSelection();
  sel?.removeAllRanges();
  sel?.addRange(range);
}

async function copySelection(el: Field, st: FieldState) {
  if (!st.selected) return;
  const ok = await copyText(st.selected);
  // copyText 失败兜底时会临时建 textarea 抢焦点，成败都要把焦点和选区还回去
  refocus(el, st);
  if (!ok) toast.error("复制失败，请检查剪贴板是否被其它程序占用");
}

async function pasteInto(el: Field, st: FieldState) {
  const text = await readClipboardText();
  if (!text) {
    refocus(el, st);
    toast.info("剪贴板里没有可粘贴的文字");
    return;
  }
  if (el instanceof HTMLInputElement || el instanceof HTMLTextAreaElement) {
    refocus(el, st);
    el.setRangeText(text, st.start, st.end, "end");
    // setRangeText 不触发 input 事件，手动派一条让 v-model 同步：
    // 不派的话输入框里文字变了，但绑定值还是旧的，筛选结果不会跟着刷
    el.dispatchEvent(
      new InputEvent("input", { bubbles: true, inputType: "insertFromPaste", data: text }),
    );
    return;
  }
  el.focus({ preventScroll: true });
  document.execCommand("insertText", false, text);
}

function buildItems(el: Field): ContextMenuItem[] {
  const st = stateOf(el);
  const readOnly =
    el instanceof HTMLInputElement || el instanceof HTMLTextAreaElement
      ? el.readOnly
      : !el.isContentEditable;
  const isPassword = el instanceof HTMLInputElement && el.type === "password";
  return [
    {
      key: "field-select-all",
      label: "全选",
      icon: "selectAll",
      disabled: st.value.length === 0,
      action: () => selectAll(el),
    },
    {
      key: "field-copy",
      label: "复制",
      icon: "copy",
      // 没选中东西没什么可复制；密码框和原生菜单一样不给复制
      disabled: isPassword || st.selected.length === 0,
      action: () => void copySelection(el, st),
    },
    {
      key: "field-paste",
      label: "粘贴",
      icon: "paste",
      disabled: readOnly,
      action: () => void pasteInto(el, st),
    },
  ];
}

function onContextMenu(event: MouseEvent) {
  const el = resolveField(event.target);
  if (!el) {
    // 不是文本输入（复选框、空白处…）：父级 / 其它组件自己的右键菜单照常走
    menu.value = null;
    return;
  }
  // 截住事件：既挡原生菜单，也不让父级（表格行 / 合集卡）的右键菜单跟着弹
  event.preventDefault();
  event.stopPropagation();
  menu.value = { x: event.clientX, y: event.clientY, items: buildItems(el) };
}

onMounted(() => {
  document.addEventListener("contextmenu", onContextMenu, { capture: true });
});

onBeforeUnmount(() => {
  document.removeEventListener("contextmenu", onContextMenu, { capture: true });
});
</script>

<template>
  <ContextMenu
    v-if="menu"
    :x="menu.x"
    :y="menu.y"
    :items="menu.items"
    :keep-disabled="true"
    @close="menu = null"
  />
</template>
