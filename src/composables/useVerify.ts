import { computed, ref } from "vue";
import { api, onVerifyUpdate, toMessage } from "@/api";
import type { VerifyJobState, VerifySteps } from "@/types";
import { useLibrary } from "./useLibrary";
import { useToast } from "./useToast";

/**
 * 全库校验的全局状态。
 *
 * 和下载队列一样是「应用级单例」：设置页点开始、下载页看进度、随时点取消，
 * 三处看到的是同一份，所以状态放在模块作用域而不是组件里。
 *
 * 后端只在状态变化时推一次（每条 MOD 一次），不需要轮询：校验一条要几秒，
 * 比下载慢得多，没有「事件漏了看不出来」的问题。
 */

const job = ref<VerifyJobState | null>(null);
const starting = ref(false);
const cancelling = ref(false);
/** 已经点过「关掉」的任务 id。后端状态不删，换一轮会换 id，卡片就自己回来 */
const dismissed = ref<string[]>([]);

let unlisten: (() => void) | null = null;
let inited = false;
/** 上一份状态：只在「running → 结束」那一次做提示 / 刷库，重复的结束快照不重复做 */
let lastStatus = "";

function apply(next: VerifyJobState | null) {
  if (!next) return;
  const prev = lastStatus;
  job.value = next;
  lastStatus = next.status;
  if (next.status === "running") return;

  const toast = useToast();
  if (prev === "running") {
    if (next.status === "done") {
      const bits = [next.message];
      if (next.errors.length) bits.push(`失败明细：${next.errors.slice(0, 3).join("；")}`);
      toast.info(bits.join(" · "));
    } else {
      toast.info("全库校验已取消");
    }
    // 校验会改 meta.json / 版本信息，跑完让库列表重扫一次，切回去就是新的
    void useLibrary().refresh();
  }
}

export function useVerify() {
  const toast = useToast();

  async function init() {
    if (inited) return;
    inited = true;
    if (!unlisten) {
      unlisten = await onVerifyUpdate((state) => apply(state));
    }
    try {
      const saved = await api.verifyAllState();
      if (saved && !job.value) {
        // 打开应用时上一次运行的进度早就没了，这里拿到的只可能是本次运行的
        lastStatus = saved.status;
        job.value = saved;
      }
    } catch {
      // 拿不到就当没有，下次开始校验时会推新状态
    }
  }

  /**
   * 开始一轮；`libraryId` 空 = 当前激活的库。
   *
   * `steps` 是这次要跑的项目（设置页小窗口里勾的）；不传＝整套。
   */
  async function start(
    libraryId?: string | null,
    steps?: VerifySteps | null,
    files?: string[] | null,
  ) {
    if (starting.value) return null;
    starting.value = true;
    try {
      const state = await api.verifyAllStart(libraryId ?? null, steps ?? null, files ?? null);
      dismissed.value = dismissed.value.filter((id) => id !== state.id);
      job.value = state;
      // 起手就是 running，这样收尾那次事件推过来时能认出「刚刚从跑变成结束」
      lastStatus = state.status;
      if (state.status === "running") {
        const threads = state.workers && state.workers > 1 ? `${state.workers} 路并发` : "";
        toast.info(
          `已开始${threads}校验${state.total ? ` ${state.total} 个 MOD` : ""}，进度在「下载」页`,
        );
      }
      return state;
    } catch (err) {
      toast.error(toMessage(err));
      return null;
    } finally {
      starting.value = false;
    }
  }

  async function cancel() {
    if (cancelling.value) return;
    cancelling.value = true;
    try {
      const ok = await api.verifyAllCancel();
      if (ok) toast.info("正在停止，各线路手上这条跑完就结束");
      else toast.info("没有正在进行的校验");
    } catch (err) {
      toast.error(toMessage(err));
    } finally {
      cancelling.value = false;
    }
  }

  /** 关掉卡片。只关前端这一份显示，任务继续跑（再开始会换 id 又冒出来） */
  function dismiss() {
    if (!job.value) return;
    dismissed.value = [...dismissed.value, job.value.id];
  }

  const running = computed(() => job.value?.status === "running");
  const visible = computed(() =>
    job.value && !dismissed.value.includes(job.value.id) ? job.value : null,
  );
  /** 进度百分比：跑完/取消都按实际处理数算，不留一个卡在 87% 的条 */
  const percent = computed(() => {
    const state = job.value;
    if (!state) return 0;
    if (state.status !== "running") return state.total ? (state.done / state.total) * 100 : 100;
    return Math.min(100, Math.max(0, state.percent));
  });

  return { job, visible, running, percent, starting, cancelling, init, start, cancel, dismiss };
}
