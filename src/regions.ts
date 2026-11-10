/**
 * 服务器区域选项：**唯一来源**。
 *
 * 之前工具箱和设置页各写了一份，两份都只有 5 个（亚洲/欧洲/美东/美西/全部），
 * 而后端 `servers::region_code` 其实认 8 个地区码。结果就是「澳洲/南美/中东/非洲
 * 的服只能靠『全部』捞」——多一层没必要的过滤。这里补全，两处都引这一份，
 * 免得以后再加地区又漏掉一边。
 *
 * key 必须和 `src-tauri/src/servers.rs::region_code` 的字面量一致：
 *   us-east=0x00 us-west=0x01 sa=0x02 eu=0x03 asia=0x04 au=0x05 me=0x06 af=0x07
 *   all → 0xFF（255，中转接口里等价于「不按地区筛」）
 */
export interface ServerRegionOption {
  key: string;
  label: string;
}

export const SERVER_REGIONS: ServerRegionOption[] = [
  { key: "asia", label: "亚洲" },
  { key: "eu", label: "欧洲" },
  { key: "us-east", label: "美东" },
  { key: "us-west", label: "美西" },
  { key: "sa", label: "南美" },
  { key: "au", label: "澳洲" },
  { key: "me", label: "中东" },
  { key: "af", label: "非洲" },
  { key: "all", label: "全部" },
];

/** 区域 key → 中文名（详情/日志里兜底用，认不出来就原样返回） */
export function regionLabel(key: string): string {
  return SERVER_REGIONS.find((r) => r.key === key)?.label ?? key;
}
