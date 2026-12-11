import { ask } from "./useConfirm";
import { useLibrary } from "./useLibrary";

/**
 * 批量动作开始前的确认（检查更新 / 质检 / 冲突检测）。
 *
 * 这三件事一点就可能跑几分钟：几千个包逐个读目录树、几千次跨境请求、按加载顺序
 * 比对整个启用列表。数量超过设置里的阈值就先问一句；十几个 MOD 属于日常操作，
 * 不拦。阈值存配置（`bulkConfirmThreshold`），`0` = 一律不问。
 *
 * 库页和清单对话框都要用，所以放在这里而不是各自写一份——两处的口径必须一样，
 * 否则「库里问、清单里不问」会让人以为清单那条不用等。
 *
 * 返回 `false` 时调用方必须直接收手——「用户没确认」和「跑完了没结果」是两件事。
 */
export async function confirmBulk(
  count: number,
  action: string,
  what: string,
): Promise<boolean> {
  // 设置还没读到（首帧 / 浏览器预览）时按后端同一个默认值处理
  const limit = useLibrary().bulkConfirmThreshold?.value ?? 20;
  if (limit <= 0 || count <= limit) return true;
  return ask({
    title: `确认${action}？`,
    message: `这轮要处理 ${count} 个 MOD。${what}`,
    detail: `处理数量超过 ${limit} 个就会先问一句，阈值可在「设置 → MOD 库 → 批量操作前确认」里改。`,
    confirmText: action,
  });
}
