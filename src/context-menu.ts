import type { IconName } from "@/components/icon-paths";

/**
 * 右键菜单的一项。
 *
 * 放在独立文件里而不是 `ContextMenu.vue` 的 `<script setup>`：那里不允许 `export`，
 * 类型得能被 LibraryView / ModListsDialog 等调用方 import。
 */
export interface ContextMenuItem {
  key: string;
  label: string;
  icon?: IconName;
  /** 右侧的浅色说明，例如数量 */
  hint?: string;
  danger?: boolean;
  disabled?: boolean;
  /** 分隔线（此时其余字段忽略） */
  divider?: boolean;
  /** 子菜单：鼠标悬浮或右方向键展开 */
  children?: ContextMenuItem[];
  /**
   * 叶子项被点击时调用。菜单会**立即关闭**，动作在关闭之后执行
   * （不像原来那样等它结束——`新建文件夹` 这类会弹对话框，
   * 等的话菜单会一直挂在对话框后面）。
   *
   * 用 `unknown` 而不是 `void`：`assignFolder()` 这类会返回「移动了几个」的函数
   * 直接塞进来很自然，硬要包一层 `void` 只会让调用处更啰嗦。
   */
  action?: () => unknown;
}
