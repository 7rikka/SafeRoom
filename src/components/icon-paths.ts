/** 图标路径表（24x24 viewBox，描边风格） */

export type IconName =
  | "search"
  | "refresh"
  | "folder"
  | "grid"
  | "list"
  | "menu"
  | "gallery"
  | "sliders"
  | "check"
  | "minus"
  | "x"
  | "alert"
  | "bug"
  | "crosshair"
  | "gamepad"
  | "clock"
  | "tag"
  | "user"
  | "box"
  | "info"
  | "external"
  | "power"
  | "sun"
  | "moon"
  | "palette"
  | "home"
  | "store"
  | "plus"
  | "download"
  | "import"
  | "trash"
  | "layers"
  | "wrench"
  | "server"
  | "pencil"
  | "play"
  | "pause"
  | "image"
  | "package"
  | "arrowUp"
  | "arrowDown"
  | "swap"
  | "chevronLeft"
  | "chevronRight"
  | "filter"
  | "shield"
  | "ban"
  | "eye"
  | "eye-off"
  | "star"
  | "file"
  | "copy";

export const ICON_PATHS: Record<IconName, string> = {
  search: '<circle cx="11" cy="11" r="7"/><path d="M20 20l-4.2-4.2"/>',
  refresh: '<path d="M20 12a8 8 0 1 1-2.34-5.66"/><path d="M20 4v4h-4"/>',
  folder:
    '<path d="M3 7a2 2 0 0 1 2-2h4l2 2h6a2 2 0 0 1 2 2v9a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z"/>',
  grid:
    '<rect x="3" y="3" width="7" height="7" rx="1.5"/><rect x="14" y="3" width="7" height="7" rx="1.5"/><rect x="3" y="14" width="7" height="7" rx="1.5"/><rect x="14" y="14" width="7" height="7" rx="1.5"/>',
  list:
    '<path d="M4 6h3M10.5 6H20"/><path d="M4 12h3M10.5 12H20"/><path d="M4 18h3M10.5 18H20"/>',
  // 三横杠：解析记录菜单
  menu: '<path d="M4 7h16"/><path d="M4 12h16"/><path d="M4 17h16"/>',
  gallery:
    '<rect x="3" y="4" width="8" height="7" rx="1.5"/><rect x="13" y="4" width="8" height="7" rx="1.5"/><rect x="3" y="13" width="8" height="7" rx="1.5"/><rect x="13" y="13" width="8" height="7" rx="1.5"/>',
  sliders:
    '<path d="M4 7h9M17 7h3M4 12h3M11 12h9M4 17h10M18 17h2"/><circle cx="15" cy="7" r="2"/><circle cx="9" cy="12" r="2"/><circle cx="16" cy="17" r="2"/>',
  check: '<path d="M4 12.5l5 5L20 6.5"/>',
  // 半选：分类下只选中了一部分时的状态
  minus: '<path d="M5 12h14"/>',
  x: '<path d="M6 6l12 12M18 6L6 18"/>',
  alert:
    '<path d="M12 3.5 21 19H3z"/><path d="M12 9.2v4.2"/><circle cx="12" cy="16.4" r="0.7" fill="currentColor" stroke="none"/>',
  // 调试模式：虫子（和「警告三角」区分开——调试不是错误，只是排查工具）
  bug: '<path d="M8 2.6 9.9 4.5"/><path d="M16 2.6l-1.9 1.9"/><path d="M9 7.6V6.4a3 3 0 0 1 6 0v1.2"/><path d="M12 20.5c-3.2 0-5.7-2.5-5.7-5.7v-2.9a3.6 3.6 0 0 1 3.6-3.6h4.2a3.6 3.6 0 0 1 3.6 3.6v2.9c0 3.2-2.5 5.7-5.7 5.7"/><path d="M12 20.5v-8.6"/><path d="M6.6 9.3C4.7 9.1 3.2 7.5 3.2 5.5"/><path d="M6.3 13.2H2.6"/><path d="M3.2 21c0-2 1.6-3.7 3.6-3.8"/><path d="M20.8 5.5c0 2-1.5 3.6-3.4 3.8"/><path d="M21.4 13.2h-3.7"/><path d="M17.2 17.2c2 .1 3.6 1.8 3.6 3.8"/>',
  crosshair: '<circle cx="12" cy="12" r="8"/><path d="M12 2v4M12 18v4M2 12h4M18 12h4"/>',
  gamepad:
    '<rect x="2.5" y="7" width="19" height="10" rx="4"/><path d="M7 10.5v3M5.5 12h3"/><circle cx="16" cy="11" r="0.8" fill="currentColor" stroke="none"/><circle cx="18.4" cy="13" r="0.8" fill="currentColor" stroke="none"/>',
  clock: '<circle cx="12" cy="12" r="8.5"/><path d="M12 7.5V12l3 2"/>',
  tag: '<path d="M20.6 12.4 12.4 20.6a2 2 0 0 1-2.8 0l-6.2-6.2a2 2 0 0 1-.6-1.4V5a2 2 0 0 1 2-2h8a2 2 0 0 1 1.4.6l6.4 6.4a2 2 0 0 1 0 2.4z"/><circle cx="7.5" cy="7.5" r="1.1"/>',
  user: '<circle cx="12" cy="8" r="4"/><path d="M4.5 20a7.5 7.5 0 0 1 15 0"/>',
  box: '<path d="M12 2.8 21 7.4v9.2L12 21.2 3 16.6V7.4z"/><path d="M3 7.4l9 4.6 9-4.6M12 12v9.2"/>',
  info: '<circle cx="12" cy="12" r="9"/><path d="M12 11v5.4"/><circle cx="12" cy="7.9" r="0.8" fill="currentColor" stroke="none"/>',
  external:
    '<path d="M14 4h6v6"/><path d="M20 4l-8 8"/><path d="M9 6H6a2 2 0 0 0-2 2v10a2 2 0 0 0 2 2h10a2 2 0 0 0 2-2v-3"/>',
  power: '<path d="M12 3v9"/><path d="M7 6.2a7 7 0 1 0 10 0"/>',
  sun:
    '<circle cx="12" cy="12" r="4"/><path d="M12 2.6v2.2M12 19.2v2.2M4.2 4.2l1.6 1.6M18.2 18.2l1.6 1.6M2.6 12h2.2M19.2 12h2.2M4.2 19.8l1.6-1.6M18.2 5.8l1.6-1.6"/>',
  moon: '<path d="M20.6 14.6A8.6 8.6 0 1 1 9.4 3.4a6.9 6.9 0 0 0 11.2 11.2z"/>',
  palette:
    '<path d="M12 3a9 9 0 1 0 0 18c1.1 0 1.8-.8 1.8-1.8 0-.5-.2-.9-.5-1.2-.3-.3-.5-.7-.5-1.2 0-1 .8-1.8 1.8-1.8h2.1A4.3 4.3 0 0 0 21 10.7C21 6.4 17 3 12 3z"/><circle cx="8" cy="11.6" r="0.9" fill="currentColor" stroke="none"/><circle cx="10.6" cy="7.8" r="0.9" fill="currentColor" stroke="none"/><circle cx="15.2" cy="8.2" r="0.9" fill="currentColor" stroke="none"/>',
  home: '<path d="M4 10.5 12 3l8 7.5"/><path d="M6.2 9.6V20h11.6V9.6"/><path d="M10 20v-5.2h4V20"/>',
  store:
    '<path d="M3.5 9.5V19a1.5 1.5 0 0 0 1.5 1.5h14A1.5 1.5 0 0 0 20.5 19V9.5"/><path d="M2.6 9.5 5.2 4h13.6l2.6 5.5z"/><path d="M9.6 13.4a2.4 2.4 0 0 0 4.8 0"/>',
  plus: '<path d="M12 5v14M5 12h14"/>',
  download: '<path d="M12 3.6v10.8"/><path d="M7.6 10.4 12 14.8l4.4-4.4"/><path d="M4.6 19.4h14.8"/>',
  /* 「导入」：箭头落进托盘。和 download（箭头出托盘）区分开，方向感相反 */
  import:
    '<path d="M12 3.4v9.2"/><path d="M8.2 8.8 12 12.6l3.8-3.8"/><path d="M4.6 15.6v2.6a2 2 0 0 0 2 2h10.8a2 2 0 0 0 2-2v-2.6"/>',
  trash: '<path d="M4 7h16"/><path d="M9.6 7V4.8h4.8V7"/><path d="M6.2 7l1 12.4h9.6L17.8 7"/>',
  layers:
    '<path d="M12 3.2 3.2 8l8.8 4.8L20.8 8z"/><path d="M3.2 12.6 12 17.4l8.8-4.8"/><path d="M3.2 17 12 21.8 20.8 17"/>',
  wrench:
    '<path d="M14.7 6.3a3.9 3.9 0 0 0 5 5L21 12l-3 3-8.5 8.5-2.5-2.5L15 13l-2-2-8 8 2.5 2.5"/><path d="M14.7 6.3 18 3l3 3-3.3 3.3"/>',
  server:
    '<rect x="3" y="3.5" width="18" height="7" rx="2"/><rect x="3" y="13.5" width="18" height="7" rx="2"/><path d="M7 7h.01M7 17h.01"/>',
  pencil:
    '<path d="M4 20h4l10-10a2.8 2.8 0 0 0-4-4L4 16z"/><path d="M14.5 5.5 18.5 9.5"/>',
  play: '<path d="M8 5.2 19 12 8 18.8z"/>',
  pause: '<rect x="7" y="5" width="3.6" height="14" rx="1.2"/><rect x="13.4" y="5" width="3.6" height="14" rx="1.2"/>',
  image:
    '<rect x="3" y="4.5" width="18" height="15" rx="2"/><circle cx="8.5" cy="10" r="1.6"/><path d="M3.6 17.4 9 12.6l3.4 3 2.8-2.4 5.2 4.2"/>',
  package:
    '<path d="M12 2.8 21 7.4v9.2L12 21.2 3 16.6V7.4z"/><path d="M3 7.4l9 4.6 9-4.6"/><path d="M12 12v9.2"/><path d="M7.5 5 16.5 9.6"/>',
  arrowUp: '<path d="M12 19V5"/><path d="M6.5 10.5 12 5l5.5 5.5"/>',
  arrowDown: '<path d="M12 5v14"/><path d="M6.5 13.5 12 19l5.5-5.5"/>',
  // 一上一下就「交换」：两根竖线各带一个箭头，比单个上行箭头更像在调顺序
  swap: '<path d="M7.5 20.5v-17"/><path d="M4.5 6.5 7.5 3.5l3 3"/><path d="M16.5 3.5v17"/><path d="M13.5 17.5 16.5 20.5l3-3"/>',
  chevronLeft: '<path d="M15 4.5 7.5 12 15 19.5"/>',
  chevronRight: '<path d="M9 4.5 16.5 12 9 19.5"/>',
  filter: '<path d="M3.5 5h17l-6.6 7.8V20l-3.8-2v-5.2z"/>',
  star: '<path d="M12 3.8l2.5 5.1 5.6.8-4 4 1 5.6-5.1-2.7-5.1 2.7 1-5.6-4-4 5.6-.8z"/>',
  file: '<path d="M14 3H7a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h10a2 2 0 0 0 2-2V8z"/><path d="M14 3v5h5"/>',
  copy: '<rect x="9" y="9" width="11" height="11" rx="2"/><path d="M15 5.5A2.5 2.5 0 0 0 12.5 3h-6A2.5 2.5 0 0 0 4 5.5v6A2.5 2.5 0 0 0 6.5 14"/>',
  shield:
    '<path d="M12 3 4.8 6v6.2c0 4.2 3 7.4 7.2 8.8 4.2-1.4 7.2-4.6 7.2-8.8V6z"/><path d="M8.8 12.2l2.2 2.2 4.2-4.4"/>',
  // 禁止标志：手动拉黑的专用图标，和「按规则屏蔽」的盾牌区分开
  ban: '<circle cx="12" cy="12" r="8.2"/><path d="M6.2 17.8 17.8 6.2"/>',
  // 密码框的显示/隐藏
  eye: '<path d="M2.5 12S6 5.8 12 5.8 21.5 12 21.5 12 18 18.2 12 18.2 2.5 12 2.5 12z"/><circle cx="12" cy="12" r="3.1"/>',
  "eye-off":
    '<path d="M4 4.5 20 19.5"/><path d="M9.9 6.2A9.7 9.7 0 0 1 12 5.8c6 0 9.5 6.2 9.5 6.2a17 17 0 0 1-3.4 4.1"/><path d="M6.4 7.9A17 17 0 0 0 2.5 12S6 18.2 12 18.2c1.2 0 2.3-.2 3.3-.6"/><path d="M9.8 9.9a3.1 3.1 0 0 0 4.3 4.3"/>',
};
