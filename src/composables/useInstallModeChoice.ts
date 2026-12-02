import { api, toMessage } from "@/api";
import { askChoice } from "@/composables/useConfirm";
import { INSTALL_MODE_LABEL } from "@/composables/useApplyList";
import type { InstallMode, InstallProbe } from "@/types";
import { useToast } from "@/composables/useToast";

/**
 * 推送方式预检后的用户选择。
 *
 * - `canceled`：用户在弹窗里点了取消 / Esc / 遮罩，这次推送整体不做。
 * - `mode`：用户临时改用的方式，只作用于这一次，不写回设置。
 *   undefined 表示设置里的方式本来就能用，不需要覆盖。
 */
export interface InstallModeChoice {
  canceled: boolean;
  mode?: InstallMode;
}

/** 弹窗里的方式名：符号链接补一句「软连接」，用户平时就这么叫 */
export function installModeName(mode: string): string {
  if (mode === "symlink") return "符号链接（软连接）";
  return INSTALL_MODE_LABEL[mode] ?? mode;
}

/**
 * 当前方式不可用时，弹窗让用户选这次怎么推送。
 *
 * 清单应用、列表单个开关、批量启停都走这里，文案和行为保持一致：
 * 能建软连接就给「软连接 / 复制 / 取消」，否则只给「复制 / 取消」。
 * 预检失败时不拦住操作，交给后端沿用原来的回退逻辑，只把失败报出来。
 */
export async function chooseInstallMode(
  libraryId: string | null | undefined,
  probeInput?: InstallProbe | null,
): Promise<InstallModeChoice> {
  const toast = useToast();
  let probe = probeInput ?? null;
  if (!probe) {
    try {
      probe = await api.installProbe(libraryId);
    } catch (err) {
      toast.error(`推送方式预检失败：${toMessage(err)}`);
      return { canceled: false };
    }
  }

  const configured = probe.configured;
  // 「要提权」也算可用：子程序会弹一次 UAC 自己提权去建链接
  const symlinkUsable = probe.symlinkOk || probe.symlinkNeedsElevation;
  const configuredOk =
    configured === "copy" ||
    (configured === "hardlink" && probe.hardlinkOk) ||
    (configured === "symlink" && symlinkUsable);
  if (configuredOk) return { canceled: false };

  const why = probe.reasons[configured] ?? "当前环境不可用";
  // 预检不真的试建链接（试建会被安全软件当成可疑动作拦下来）：
  // 只按「子程序在不在 + 开发者模式开没开」判断。子程序缺失才根本摆不出这一项。
  const actions: { label: string; value: string; primary?: boolean }[] = [];
  if (symlinkUsable) {
    actions.push({
      label: probe.symlinkNeedsElevation ? "软连接（会请求管理员授权）" : "软连接",
      value: "symlink",
      primary: probe.recommended === "symlink",
    });
  }
  actions.push({ label: "复制", value: "copy", primary: probe.recommended !== "symlink" });
  actions.push({ label: "取消", value: "cancel" });

  const chosen = await askChoice({
    title: "这次怎么推送",
    message: `设置里选的是「${installModeName(configured)}」，但当前用不了：${why}。`,
    detail: symlinkUsable
      ? "选一种方式推送这次的 MOD（只作用于这一次，不会改设置）。\n" +
        "「软连接」在 addons 里只放指向库内文件的链接，能跨盘、不占额外空间；" +
        "「复制」会真的复制一份文件过去。" +
        (probe.symlinkNeedsElevation
          ? "\n第一次建链接时 Windows 会弹「用户账户控制」，点「是」就会继续；点了「否」的条目改用复制。"
          : "")
      : "「复制」会把文件真的搬一份进 addons，占双份空间。\n" +
        "想用软连接：开启 Windows 自带的「开发者模式」（设置 → 系统 → 开发者选项），" +
        "开了之后普通账号也能直接建链接，不用每次过 UAC；本应用「设置 → 安装方式」下面有直达按钮。\n" +
        "也可以确认程序目录里没有缺失 SafeRoomLink，或把方式固定成「复制」，这样每次推送都不会先试一遍再回退。",
    actions,
  });
  if (!chosen || chosen === "cancel") return { canceled: true };
  return { canceled: false, mode: chosen as InstallMode };
}
