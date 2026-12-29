import type { ViewKey } from "./types";
import type { IconName } from "./components/icon-paths";

/**
 * 标题栏导航的导航项 —— **唯一来源**。
 *
 * 标题栏、设置页的「启动后默认打开」、以及启动时校验配置里的 startView 都读这一份，
 * 免得几个地方各写一份 key/中文名，加个页面时漏掉一处。
 *
 * 数组顺序 = 标题栏胶囊里的视觉顺序（切页方向也按它算）。
 * 「设置」不放在胶囊里：它是标题栏右侧的一枚图标按钮（当前库入口左边），
 * 这里仍保留它的条目，供 isViewKey / 启动页校验这些按 key 查的地方用。
 */
export const NAV_ITEMS: { key: ViewKey; label: string; icon: IconName }[] = [
  { key: "home", label: "首页", icon: "home" },
  { key: "library", label: "MOD 库", icon: "library" },
  { key: "workshop", label: "工坊", icon: "workshop" },
  { key: "downloads", label: "下载", icon: "download" },
  { key: "toolbox", label: "工具箱", icon: "wrench" },
  { key: "settings", label: "设置", icon: "sliders" },
];

/** 启动页白名单：配置里出现别的值就落回首页 */
export function isViewKey(value: unknown): value is ViewKey {
  return NAV_ITEMS.some((item) => item.key === value);
}

/** 工具箱的子页签（和 ToolboxView 的 Tab 一一对应） */
export const TOOLBOX_TABS = ["spray", "vpk", "vtf", "crosshair", "steamid", "servers", "vanilla", "characters", "soundcache", "weaponres", "smx"] as const;
export type ToolboxTab = (typeof TOOLBOX_TABS)[number];

/**
 * 「启动后默认打开」的可选值 —— 唯一来源，设置页和后端白名单都对着它。
 *
 * 工具箱不整块当选项，而是拆成四个子功能：落进去要的是「直接看服务器」，
 * 不是「打开工具箱再自己点第二个页签」。设置页本身不列，进设置当启动页没意义。
 */
export const START_VIEW_OPTIONS: { key: string; label: string }[] = [
  { key: "home", label: "首页" },
  { key: "library", label: "MOD 库" },
  { key: "workshop", label: "工坊" },
  { key: "downloads", label: "下载" },
  { key: "toolbox:spray", label: "工具箱 · 喷漆制作" },
  { key: "toolbox:vpk", label: "工具箱 · VPK 工具" },
  { key: "toolbox:vtf", label: "工具箱 · VTF 解析" },
  { key: "toolbox:crosshair", label: "工具箱 · 自定义准星" },
  { key: "toolbox:steamid", label: "工具箱 · SteamID 转换" },
  { key: "toolbox:servers", label: "工具箱 · 服务器" },
  { key: "toolbox:vanilla", label: "工具箱 · 游戏路径" },
  { key: "toolbox:characters", label: "工具箱 · 人物资源" },
  { key: "toolbox:soundcache", label: "工具箱 · 音效缓存" },
  { key: "toolbox:weaponres", label: "工具箱 · 物品档案" },
  { key: "toolbox:smx", label: "工具箱 · SMX 反编译" },
];

/** `toolbox:vpk` → `vpk`；不是工具箱前缀就返回 null */
export function startViewTab(value: string | undefined | null): ToolboxTab | null {
  if (!value || !value.startsWith("toolbox:")) return null;
  const sub = value.slice("toolbox:".length);
  return (TOOLBOX_TABS as readonly string[]).includes(sub) ? (sub as ToolboxTab) : null;
}
