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

function apply(next: ConflictJobState | null) {
  if (!next) return;
  const prev = lastStatus;
  job.value = next;
  lastStatus = next.status;
  if (next.status === "running") return;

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
      toast.info("冲突检测已取消");
    }
  }
}

/** 报告里「有冲突的 MOD」按加载顺序过滤（可视化用） */
const conflicted = computed(() => (job.value?.report?.mods ?? []).filter((m) => m.lost > 0));

export function useConflicts() {
  const toast = useToast();

  async function init() {
    if (inited) return;
    inited = true;
    if (!unlisten) {
      unlisten = await onConflictUpdate((state) => apply(state));
    }
    try {
      const saved = await api.conflictState();
      if (saved && !job.value) {
        lastStatus = saved.status;
        job.value = saved;
      }
    } catch {
      // 拿不到就当没有，下次检测时会推新状态
    }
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
    if (job.value?.status === "running") return job.value;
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
      job.value = state;
      lastStatus = state.status;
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
      if (ok) toast.info("正在停止…");
      else toast.info("没有正在进行的检测");
    } catch (err) {
      toast.error(toMessage(err));
    } finally {
      cancelling.value = false;
    }
  }

  function close() {
    visible.value = false;
  }

  function open() {
    visible.value = true;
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
