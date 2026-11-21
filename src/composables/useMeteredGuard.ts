import { api, toMessage } from "@/api";
import { useConfirm } from "@/composables/useConfirm";
import { useLibrary } from "@/composables/useLibrary";
import type { NetCost } from "@/types";
import { formatBytes } from "@/utils";

/**
 * 已经确认过的网络。
 *
 * 用户选的是「同一网络只提醒一次」：确认之后本次运行内不再打断。
 * 键用网络名（Wi-Fi 是 SSID），换网络会重新提醒；拿不到名字时退回
 * 「蜂窝 / 未知」两档，总比每次下载都弹好。
 */
const reminded = new Set<string>();

function networkKey(cost: NetCost): string {
  if (cost.network) return cost.network;
  return cost.wwan ? "wwan" : "unknown";
}

/**
 * 下载前的计费网络确认。
 *
 * 返回 `false` 表示用户放弃这次下载。任何「判不出来」的情况都放行——
 * 节流模式是提醒，不是把功能锁死。
 */
export async function confirmMeteredDownload(
  subject: string | null,
  bytes: number | null = null,
): Promise<boolean> {
  const { meteredGuard } = useLibrary();
  if (!meteredGuard.value) return true;

  let cost: NetCost;
  try {
    cost = await api.netCost();
  } catch (err) {
    // 判定失败不该挡住下载
    console.warn("查询网络计费状态失败", toMessage(err));
    return true;
  }
  if (!cost.metered) return true;

  const key = networkKey(cost);
  if (reminded.has(key)) return true;

  const size = bytes && bytes > 0 ? `，约 ${formatBytes(bytes)}` : "";
  const what = subject ? `「${subject}」` : "这个 MOD";
  const why = cost.wwan
    ? "当前是蜂窝网络（手机热点 / 流量卡）"
    : "当前网络被系统标记为按流量计费";
  const { ask } = useConfirm();
  const ok = await ask({
    title: "当前网络按流量计费",
    message: `${why}，下载${what}${size}会消耗流量套餐。`,
    detail: `网络：${cost.network || "未知"}\n确认后本次运行内同一网络不再提醒；想改判定请到系统网络设置。`,
    confirmText: "仍然下载",
    cancelText: "先不下",
  });
  if (ok) reminded.add(key);
  return ok;
}

/** 设置页「忘了提醒过的网络」用：重新允许提醒 */
export function forgetMeteredReminders() {
  reminded.clear();
}
