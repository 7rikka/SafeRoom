import { computed, ref } from "vue";
import { listen } from "@tauri-apps/api/event";
import { api, IS_TAURI, toMessage } from "@/api";
import type { ApplyListResult, InstallMode, ListPushProgress } from "@/types";
import { useToast } from "./useToast";

/**
 * 「应用清单」的进度对话框状态。
 *
 * 为什么单独做成一个模块级单例：推送几百 MB 要好几分钟，用户很可能顺手把
 * 清单窗口关掉，进度不能跟着一起消失；而且同一时刻只允许跑一份，避免两个
 * 清单互抢 addonlist.txt。
 */

export type ApplyPhase = "idle" | "start" | "push" | "apply" | "done" | "blocked" | "error";

export interface ApplyOptions {
  libraryId: string | null;
  listId: string;
  listName: string;
  /** 是否要把文件搬进游戏（自建库 + 配了游戏目录才有意义） */
  install: boolean;
  /** 预计是否真的搬文件，用来在第一条事件到来前就把模式显示出来 */
  expectPush: boolean;
  /** 设置里的安装方式，同上 */
  mode: InstallMode;
  /**
   * 预检后用户确认改用的方式；不传则用设置里的 mode。
   * 只作用于这一次推送，不写回设置。
   */
  overrideMode?: InstallMode;
}

/** MOD 安装方式的界面文案（跟设置页保持一致） */
export const INSTALL_MODE_LABEL: Record<string, string> = {
  copy: "复制",
  hardlink: "硬链接",
  symlink: "符号链接",
};

const open = ref(false);
const running = ref(false);
const phase = ref<ApplyPhase>("idle");
const listName = ref("");
const mode = ref<InstallMode>("hardlink");
/** 本次是否真在搬文件（游戏库 / 没配游戏目录时是 false，只写 addonlist） */
const push = ref(false);
const total = ref(0);
const done = ref(0);
const current = ref<string | null>(null);
const bytesDone = ref(0);
const bytesTotal = ref(0);
const speed = ref(0);
const result = ref<ApplyListResult | null>(null);
const error = ref("");
/** 成功后自动关闭的倒计时秒数，null = 不自动关 */
const closeIn = ref<number | null>(null);

/** 速度采样窗口（非响应式，只用来算瞬时速度） */
let samples: { t: number; b: number }[] = [];
let closeTimer: number | null = null;
let elapsedTimer: number | null = null;
let unlisten: (() => void) | null = null;
let listening: Promise<void> | null = null;

const MODE_LABEL_FALLBACK = "硬链接";

/** 模式的中文名 */
const modeLabel = computed(
  () => INSTALL_MODE_LABEL[mode.value] ?? MODE_LABEL_FALLBACK,
);

/**
 * 进度百分比。
 *
 * 复制模式下按字节算——一个 200MB 的 MOD 占掉大半时间，只按「第几个」走条
 * 会先冲到 90% 然后卡死；链接模式没有字节数，退回按个数算。
 */
const percent = computed(() => {
  if (phase.value === "done") return 100;
  if (bytesTotal.value > 0) {
    const pct = (bytesDone.value / bytesTotal.value) * 100;
    return Math.min(100, Math.max(0, Math.round(pct)));
  }
  if (!total.value) return phase.value === "idle" ? 0 : 4;
  return Math.min(100, Math.round((done.value / total.value) * 100));
});

/** 剩余字节（复制模式） */
const bytesLeft = computed(() => Math.max(0, bytesTotal.value - bytesDone.value));

/** 已用时（秒） */
const elapsed = ref(0);

/** 剩余时间（秒），算不出来就是 null */
const eta = computed(() => {
  if (phase.value === "done" || !push.value) return null;
  if (bytesTotal.value > 0) {
    if (speed.value <= 0) return null;
    return bytesLeft.value / speed.value;
  }
  // 链接模式没有字节数，只能按已用时间估：已完成 done 个，剩 total-done 个
  if (!elapsed.value || !done.value) return null;
  return (elapsed.value / done.value) * Math.max(0, total.value - done.value);
});

function reset(options: ApplyOptions) {
  phase.value = "start";
  listName.value = options.listName;
  mode.value = options.mode;
  push.value = options.expectPush;
  total.value = 0;
  done.value = 0;
  current.value = null;
  bytesDone.value = 0;
  bytesTotal.value = 0;
  speed.value = 0;
  result.value = null;
  error.value = "";
  closeIn.value = null;
  elapsed.value = 0;
  samples = [];
  stopTimers();
  elapsedTimer = window.setInterval(() => {
    elapsed.value += 1;
  }, 1000);
}

function stopTimers() {
  if (elapsedTimer !== null) {
    window.clearInterval(elapsedTimer);
    elapsedTimer = null;
  }
  if (closeTimer !== null) {
    window.clearInterval(closeTimer);
    closeTimer = null;
  }
}

/** 记一个字节采样点，算出近几秒的平均速度（比「总字节/总时间」更能反映当前快慢） */
function sampleSpeed(bytes: number) {
  const now = performance.now();
  samples.push({ t: now, b: bytes });
  // 只留最近 2.5 秒：窗口太长会把开头链接阶段的 0 速度一直算进去
  while (samples.length > 2 && now - samples[0].t > 2500) samples.shift();
  const first = samples[0];
  const last = samples[samples.length - 1];
  const span = (last.t - first.t) / 1000;
  if (span < 0.3) return;
  const instant = Math.max(0, (last.b - first.b) / span);
  speed.value = speed.value > 0 ? speed.value * 0.6 + instant * 0.4 : instant;
}

function onProgress(p: ListPushProgress) {
  // 别的窗口触发的推送不该污染当前对话框
  if (!open.value && !running.value) return;
  total.value = p.total || total.value;
  mode.value = (p.mode as InstallMode) || mode.value;
  push.value = p.push;

  switch (p.phase) {
    case "start":
      phase.value = "start";
      break;
    case "push":
      phase.value = "push";
      done.value = p.done;
      current.value = p.current;
      bytesTotal.value = p.bytesTotal;
      bytesDone.value = p.bytesDone;
      if (p.bytesTotal > 0) sampleSpeed(p.bytesDone);
      break;
    case "apply":
      phase.value = "apply";
      done.value = p.total;
      break;
    case "done":
      phase.value = "done";
      done.value = p.total;
      bytesDone.value = p.bytesTotal || bytesDone.value;
      speed.value = 0;
      break;
    default:
      break;
  }
}

async function ensureListener() {
  if (!IS_TAURI || listening) return listening;
  listening = listen<ListPushProgress>("list://push", (event) => {
    onProgress(event.payload);
  }).then((off) => {
    unlisten = off;
  });
  return listening;
}

/** 成功后开倒计时：10 秒没别的事就自己收掉，省得用户手动点 */
function startAutoClose(seconds = 10) {
  closeIn.value = seconds;
  closeTimer = window.setInterval(() => {
    const next = (closeIn.value ?? 0) - 1;
    if (next <= 0) {
      closeIn.value = null;
      close();
      return;
    }
    closeIn.value = next;
  }, 1000);
}

/** 关掉对话框（推送还在跑的话，任务本身继续，不中断） */
function close() {
  open.value = false;
  closeIn.value = null;
  stopTimers();
  if (!running.value) phase.value = "idle";
}

export function useApplyList() {
  const toast = useToast();

  /**
   * 应用一份清单：先弹进度对话框，再调后端（后端边推边发 `list://push`）。
   *
   * 返回应用结果；失败或已有任务在跑时返回 null。
   */
  async function run(options: ApplyOptions): Promise<ApplyListResult | null> {
    if (running.value) {
      toast.info("上一个清单还在推送，等它跑完再试");
      return null;
    }
    reset(options);
    open.value = true;
    running.value = true;

    try {
      await ensureListener();
      const res = await api.listApplyPush(
        options.libraryId,
        options.listId,
        options.install,
        options.overrideMode,
      );
      result.value = res;
      // 后端的 done 事件可能比返回值晚到，这里直接按结果收尾，别让条卡在 99%
      phase.value = "done";
      done.value = res.enabled;
      speed.value = 0;
      running.value = false;
      stopTimers();

      // addons 里有不属于本库的文件：后端在动任何东西之前就停了，
      // 这里不能说「已应用」，得让用户看清楚是什么挡住了
      const blocked = res.sweep?.foreign.length ?? 0;
      if (blocked) {
        phase.value = "blocked";
        toast.error(
          `游戏 addons 里有 ${blocked} 个文件不属于这个库，已停止推送，什么都没有改动`,
        );
        return res;
      }

      const extra = res.missing ? `，${res.missing} 个文件库里没有已跳过` : "";
      const pushed = res.pushed ? `，推送 ${res.pushed} 个进游戏` : "";
      // addonlist.txt 的写入结果是这次操作的最终落点：写没写进去要单独说一句，
      // 不然「启用 12 个」听起来像成了，实际上文件可能被游戏占着没改成
      const written =
        res.addonlistOk === null
          ? ""
          : res.addonlistOk
            ? `，addonlist.txt 已写入 ${res.addonlistEntries ?? 0} 条`
            : `，addonlist.txt 写入校验失败`;
      if (res.addonlistOk === false) {
        toast.error(res.addonlistNote ?? "addonlist.txt 写入校验失败，游戏里的加载列表可能没变");
      } else {
        toast.success(
          `已应用《${res.name}》：启用 ${res.enabled} 个、关闭 ${res.disabled} 个${pushed}${extra}${written}`,
        );
      }
      // 有推送失败或 addonlist 没写进去都不自动关，让人看清问题
      if (!res.pushFailed && res.addonlistOk !== false) startAutoClose();
      return res;
    } catch (err) {
      error.value = toMessage(err);
      phase.value = "error";
      running.value = false;
      stopTimers();
      toast.error(error.value);
      return null;
    }
  }

  return {
    open,
    running,
    phase,
    listName,
    mode,
    modeLabel,
    push,
    total,
    done,
    current,
    bytesDone,
    bytesTotal,
    bytesLeft,
    speed,
    eta,
    elapsed,
    percent,
    result,
    error,
    closeIn,
    run,
    close,
  };
}

/** 退出前把监听摘掉（调试热更新时会有多个实例） */
export function disposeApplyListener() {
  unlisten?.();
  unlisten = null;
  listening = null;
}
