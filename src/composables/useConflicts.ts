import { computed, ref } from "vue";
import { api, onConflictUpdate, toMessage } from "@/api";
import type { ConflictJobState } from "@/types";
import { useToast } from "./useToast";

/**
 * 包内路径冲突检测的全局状态。
 *
 * 和「全库校验」一样是应用级单例：库页工具栏、清单对话框都从这里起手，
 * 抽屉本身只挂在 `App.vue` 上（Teleport 到 body），所以打开一次就够。
 *
 * 抽屉关闭**不取消任务**：几千个包首算要读一遍目录树，用户可能想先去看别的，
 * 关掉再点开会接着看同一份进度（`job` 不清空）。
 */

const job = ref<ConflictJobState | null>(null);
const visible = ref(false);
const starting = ref(false);
const cancelling = ref(false);

let unlisten: (() => void) | null = null;
let inited = false;
/** 上一份状态：只在「running → 结束」那一次弹提示，重复的结束快照不重复弹 */
let lastStatus = "";
/** 最近一次检测用的范围：清单名 + 文件顺序都在这里，点「重新检测」原样再来一遍 */
let lastScope: {
  libraryId?: string | null;
  listName?: string | null;
  files?: string[] | null;
  selected?: string[] | null;
} = {};

/** 跑着的时候的兜底轮询：事件丢了也要能自己追上（见 `ensurePolling`） */
let pollTimer: ReturnType<typeof setInterval> | null = null;
/** 同一时间只发一个 `conflict_state`，别把轮询叠成队列 */
let syncing = false;
/** 轮询间隔：一次 invoke 读的是内存里的状态，开销可以忽略 */
const POLL_MS = 800;

function apply(next: ConflictJobState | null) {
  if (!next) return;
  const prev = lastStatus;
  job.value = next;
  lastStatus = next.status;
  if (next.status === "running") {
    // 收到 running 就地确保轮询在跑（事件可能来自另一个窗口/另一条入口）
    ensurePolling();
    return;
  }
  stopPolling();

  const toast = useToast();
  if (prev === "running") {
    if (next.status === "done") {
      const report = next.report;
      if (report && report.conflictEntries > 0) {
        toast.info(
          `冲突检测完成：${report.conflictedMods} 个 MOD 的路径被更早加载的 MOD 占住，共 ${report.conflictPaths} 条路径`,
        );
      } else {
        toast.info(next.message || "冲突检测完成，没有发现冲突");
      }
    } else {
      toast.info(next.message || "冲突检测已取消");
    }
  }
}

/**
 * 后端状态是不是「比本地还旧」的快照。
 *
 * 事件和轮询同时在进行，慢一拍的 `conflict_state` 回复可能晚于更新的进度事件到达，
 * 直接覆盖会让进度条往回跳。同一轮任务里只比 `done`：跑完的终态永远采纳。
 */
function isStale(next: ConflictJobState, cur: ConflictJobState | null): boolean {
  if (!cur || next.id !== cur.id) return false;
  if (next.status !== "running") return false;
  if (cur.status !== "running") return true;
  return next.done < cur.done;
}

/**
 * 主动拉一次后端状态并同步到界面。
 *
 * 事件订阅是主路径，但它并不总是可靠（订阅晚于起手、窗口重载、emit 丢失），
 * 一旦漏掉终态，界面就会永远停在「0 / 0 正在清点」，而点停止又被告知
 * 「没有正在进行的检测」。所以跑着的时候配一条便宜的轮询兜底。
 */
async function sync(): Promise<ConflictJobState | null> {
  if (syncing) return null;
  syncing = true;
  try {
    const saved = await api.conflictState();
    if (saved && !isStale(saved, job.value)) apply(saved);
    return job.value ?? saved ?? null;
  } catch {
    return null;
  } finally {
    syncing = false;
  }
}

function ensurePolling() {
  // 抽屉没开就不轮询：关着的时候用户看不到进度，靠事件就够；重新打开时会 sync 一次
  if (!visible.value) return;
  if (pollTimer) return;
  pollTimer = setInterval(() => {
    if (syncing) return;
    void sync().then((state) => {
      if (state && state.status !== "running") stopPolling();
    });
  }, POLL_MS);
}

function stopPolling() {
  if (!pollTimer) return;
  clearInterval(pollTimer);
  pollTimer = null;
}

/** 报告里「有冲突的 MOD」按加载顺序过滤（可视化用） */
const conflicted = computed(() => (job.value?.report?.mods ?? []).filter((m) => m.lost > 0));

export function useConflicts() {
  const toast = useToast();

  async function init() {
    if (inited) return;
    inited = true;
    if (!unlisten) {
      try {
        unlisten = await onConflictUpdate((state) => apply(state));
      } catch {
        // 订阅失败也不致命：下面那次 sync + 轮询还能把状态追回来
      }
    }
    // 无条件拉一次：本地即使有状态也可能是上一轮的（比如窗口重载前正在跑的那次），
    // 只信后端。拿不到就当没有，下次检测时会推新状态。
    await sync();
  }

  /**
   * 打开抽屉并开始一轮检测。
   *
   * - 只传 `libraryId`：测当前库所有已启用的 MOD，按加载优先级；
   * - 传 `listName` + `files`：只测这个清单，顺序就是清单里的顺序（也就是推送时的加载顺序）；
   * - 传 `selected`：只测列表里勾中的这几个，顺序由后端按加载优先级重排。
   */
  async function detect(opts: {
    libraryId?: string | null;
    listName?: string | null;
    files?: string[] | null;
    selected?: string[] | null;
  } = {}) {
    visible.value = true;
    if (job.value?.status === "running") {
      ensurePolling();
      return job.value;
    }
    if (starting.value) return null;
    lastScope = opts;
    starting.value = true;
    try {
      const state = await api.conflictStart({
        libraryId: opts.libraryId ?? null,
        listName: opts.listName ?? null,
        files: opts.files ?? null,
        selected: opts.selected ?? null,
      });
      apply(state);
      return state;
    } catch (err) {
      toast.error(toMessage(err));
      visible.value = false;
      return null;
    } finally {
      starting.value = false;
    }
  }

  /** 用同一范围再测一遍（跑完之后点「重新检测」） */
  async function again() {
    if (!job.value) return;
    return detect(lastScope);
  }

  async function cancel() {
    if (cancelling.value) return;
    cancelling.value = true;
    try {
      const ok = await api.conflictCancel();
      if (ok) {
        toast.info("正在停止…");
        ensurePolling();
        return;
      }
      // 后端说没在跑：本地这份 running 是陈的（事件漏了 / 任务早已结束）。
      // 光弹「没有正在进行的检测」会让人以为点错了，得顺手把界面同步回真实状态。
      const saved = await sync();
      // 同步到终态：`apply` 已经把提示弹过了
      if (saved && saved.status !== "running") return;
      // 后端连状态都拿不到，就地把本地收尾，别让进度条一直转下去
      if (job.value) {
        job.value = {
          ...job.value,
          status: "canceled",
          phase: "done",
          cancelling: false,
          current: "",
          message: "检测已结束（状态已同步）",
          finishedAt: Date.now(),
        };
      }
      lastStatus = "canceled";
      stopPolling();
      toast.info("检测已经结束");
    } catch (err) {
      toast.error(toMessage(err));
    } finally {
      cancelling.value = false;
    }
  }

  function close() {
    visible.value = false;
    stopPolling();
  }

  function open() {
    visible.value = true;
    // 打开就对齐一次：抽屉常驻，但后端可能已经跑完/被别处起了一轮新的
    void sync().then((state) => {
      if (state?.status === "running") ensurePolling();
    });
  }

  return {
    job,
    visible,
    starting,
    cancelling,
    conflicted,
    init,
    detect,
    again,
    cancel,
    close,
    open,
    /** 当前是否在跑（界面按钮用） */
    running: computed(() => job.value?.status === "running"),
    report: computed(() => job.value?.report ?? null),
  };
}
