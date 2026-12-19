import { computed, ref } from "vue";
import { api, onDownloadUpdate, toMessage } from "@/api";
import type { DownloadTask } from "@/types";
import { useToast } from "./useToast";
import { useLibrary } from "./useLibrary";
import { confirmMeteredDownload } from "./useMeteredGuard";

/**
 * 下载队列的全局状态。
 *
 * 状态来源有两条：后端推的 `downloads://update` 事件（精确、实时），
 * 以及「有任务在跑时每秒拉一次列表」的兜底轮询（防止漏事件，
 * 也让浏览器预览模式能跑起来——那里没有 Tauri 事件）。
 */

const tasks = ref<DownloadTask[]>([]);
const loaded = ref(false);
const starting = ref(false);
/**
 * 有下载刚完成、库里那份扫描结果可能还没跟上。
 *
 * 自动补扫偶尔会撞上「扫描开始时 `meta.json` 还没写完」的窗口；用户从下载页
 * 切回 MOD 库时再兜一次，保证工坊来源 / 清单缺失判定用的是最新元数据。
 */
const libraryDirty = ref(false);

let unlisten: (() => void) | null = null;
let timer: number | null = null;
/** 首次拉到历史记录之前，列表里的 done 都是旧任务，不算「刚下完」 */
let historyLoaded = false;
let rescanTimer: number | null = null;
/** 收尾那次补扫：vpk 落盘比 meta.json 早，5 秒内再扫一次才带得上工坊字段 */
let settleTimer: number | null = null;

/**
 * 一条任务刚下完 → 库里多了一个 vpk，但 MOD 列表还是上次扫描的缓存。
 * 不补扫的话，用户切回「MOD 库」会以为下载失败（必须手点「重新扫描」）。
 * 几条几乎同时完成时 debounce 成一次扫描。
 *
 * 为什么还要扫第二遍：vpk 的 rename 比 `meta.json` 的写入早一步（校验、算 sha1
 * 都在中间），扫在第一遍时这条 MOD 只是「一个有 vpk 的文件夹」——没有工坊 id、
 * 没有网页简介，于是面板上「重新获取」是灰的、来源写着「自建库」，用户得当它是
 * 本地导入的。隔几秒补扫一次，这条才补上工坊字段；扫的是 scan-cache，几十毫秒。
 */
function scheduleLibraryRescan(task: DownloadTask) {
  if (!historyLoaded) return;
  const lib = useLibrary();
  // 下到别的库（游戏库/另一个自建库）时不动当前列表，切过去时本来就会重扫
  if (!lib.activeId.value || task.libraryId !== lib.activeId.value) return;
  if (rescanTimer !== null) window.clearTimeout(rescanTimer);
  rescanTimer = window.setTimeout(() => {
    rescanTimer = null;
    void lib.refresh();
    if (settleTimer !== null) window.clearTimeout(settleTimer);
    settleTimer = window.setTimeout(() => {
      settleTimer = null;
      // 用户中途切了库就别再刷了：`refresh()` 不带 id 会去扫当前库
      if (lib.activeId.value === task.libraryId) void lib.refresh();
    }, 3000);
  }, 500);
}

function merge(task: DownloadTask) {
  const index = tasks.value.findIndex((t) => t.key === task.key);
  const prev = index >= 0 ? tasks.value[index].status : "";
  if (index >= 0) {
    tasks.value[index] = task;
  } else {
    tasks.value = [task, ...tasks.value];
  }
  if (task.status === "done" && prev !== "done") {
    const lib = useLibrary();
    if (task.libraryId === lib.activeId.value) libraryDirty.value = true;
    scheduleLibraryRescan(task);
  }
}

/** 还在队列里的状态。暂停也算「没结束」——它占着库里的半成品 */
const activeStatus = [
  "queued",
  "resolving",
  "downloading",
  "copying",
  "verifying",
  "paused",
  // grouping：合集任务的壳，子任务还在跑，得继续轮询
  "grouping",
];

function ensurePolling() {
  const hasActive = tasks.value.some((t) => activeStatus.includes(t.status));
  if (hasActive && timer === null) {
    timer = window.setInterval(() => {
      void refresh();
    }, 1000);
  } else if (!hasActive && timer !== null) {
    window.clearInterval(timer);
    timer = null;
  }
}

async function refresh() {
  try {
    const list = await api.downloads();
    const before = new Map(tasks.value.map((t) => [t.key, t.status]));
    tasks.value = list;
    // 事件漏了（或浏览器预览模式没有事件）时，靠这里补一次「刚下完」的刷新
    for (const task of list) {
      if (task.status === "done" && before.get(task.key) !== "done") {
        scheduleLibraryRescan(task);
      }
    }
  } catch {
    // 轮询失败不打扰用户，下一轮再试
  } finally {
    ensurePolling();
  }
}

export function useDownloads() {
  const toast = useToast();

  async function init() {
    if (loaded.value) return;
    loaded.value = true;
    if (!unlisten) {
      unlisten = await onDownloadUpdate((task) => {
        merge(task);
        ensurePolling();
      });
    }
    await refresh();
    historyLoaded = true;
  }

  async function add(
    payload: {
      workshopId: string;
      libraryId?: string;
      title?: string;
      thumb?: string | null;
      /** 详情页已经解析好的直链：入队后下载时就不必再解析一次 */
      directUrl?: string | null;
    },
    // 合集一次入队十几条，逐条弹 toast 会糊满屏幕，调用方自己汇总提示
    options: { silent?: boolean } = {},
  ) {
    // 节流模式：计费网络下先问一句。判不出来 / 没开开关都是直接放行
    if (!(await confirmMeteredDownload(payload.title ?? null))) return null;
    starting.value = true;
    try {
      const { task, created } = await api.downloadAdd(payload);
      merge(task);
      ensurePolling();
      if (!options.silent) {
        // 已经在跑的任务不会被再建一条，提示里也说清楚，免得用户以为点了没反应
        if (created) toast.success(`已加入下载队列：${task.title}`);
        else toast.info(`已经在下载队列里了：${task.title}`);
      }
      return { task, created };
    } catch (err) {
      toast.error(toMessage(err));
      return null;
    } finally {
      starting.value = false;
    }
  }

  async function cancel(key: string) {
    try {
      await api.cancelDownload(key);
      await refresh();
    } catch (err) {
      toast.error(toMessage(err));
    }
  }

  async function retry(key: string) {
    try {
      await api.retryDownload(key);
      await refresh();
    } catch (err) {
      toast.error(toMessage(err));
    }
  }

  async function pause(key: string) {
    try {
      await api.pauseDownload(key);
      await refresh();
    } catch (err) {
      toast.error(toMessage(err));
    }
  }

  async function resume(key: string) {
    try {
      const ok = await api.resumeDownload(key);
      await refresh();
      if (!ok) toast.error("这条任务已经不在暂停状态了");
    } catch (err) {
      toast.error(toMessage(err));
    }
  }

  async function retryAll() {
    try {
      const n = await api.retryAllDownloads();
      await refresh();
      if (n > 0) toast.success(`已重新加入队列：${n} 个任务`);
      return n;
    } catch (err) {
      toast.error(toMessage(err));
      return 0;
    }
  }

  async function pauseAll() {
    try {
      const n = await api.pauseAllDownloads();
      await refresh();
      if (n > 0) toast.success(`已暂停 ${n} 个任务`);
    } catch (err) {
      toast.error(toMessage(err));
    }
  }

  async function resumeAll() {
    try {
      const n = await api.resumeAllDownloads();
      await refresh();
      if (n > 0) toast.success(`已恢复 ${n} 个任务`);
    } catch (err) {
      toast.error(toMessage(err));
    }
  }

  async function cancelAll() {
    try {
      const n = await api.cancelAllDownloads();
      await refresh();
      if (n > 0) toast.success(`已取消 ${n} 个任务`);
      return n;
    } catch (err) {
      toast.error(toMessage(err));
      return 0;
    }
  }

  async function remove(key: string) {
    try {
      await api.removeDownload(key);
      await refresh();
    } catch (err) {
      toast.error(toMessage(err));
    }
  }

  async function clearFinished() {
    try {
      const removed = await api.clearDownloads();
      await refresh();
      if (removed > 0) toast.success(`已清理 ${removed} 条记录`);
      return removed;
    } catch (err) {
      toast.error(toMessage(err));
      return 0;
    }
  }

  /**
   * 顶层任务：合集任务本身留下，它拆出去的子任务不算。
   *
   * 子任务是实现细节（每件物品一条，为了复用单件下载/续传逻辑），
   * 界面上只该看到「一个合集任务 · N 个文件」这一条。
   */
  const topLevel = computed(() => tasks.value.filter((t) => !t.parent));

  const active = computed(() => topLevel.value.filter((t) => activeStatus.includes(t.status)));
  /** 「当前在动的那条」——暂停的不算，否则概况栏会把它当成正在下载 */
  const running = computed(
    () =>
      topLevel.value.find((t) =>
        ["queued", "resolving", "downloading", "copying", "verifying", "grouping"].includes(
          t.status,
        ),
      ) ?? null,
  );
  const history = computed(() => topLevel.value.filter((t) => !activeStatus.includes(t.status)));
  const paused = computed(() => topLevel.value.filter((t) => t.status === "paused"));
  /**
   * 还有活儿没干完的条数，用来决定「全部暂停」能不能点。
   *
   * 不能只看 queued/downloading 这几个：合集任务是「壳」，它自己不下载，
   * 从头到尾状态都是 grouping，按状态白名单数就会数出 0，按钮永远是灰的。
   * 这里改成「还在队列里、且不是暂停态」，壳子也算——它下面还有子任务在跑。
   */
  const moving = computed(
    () =>
      topLevel.value.filter(
        (t) => t.status !== "paused" && activeStatus.includes(t.status),
      ).length,
  );

  return {
    tasks,
    topLevel,
    active,
    running,
    history,
    paused,
    moving,
    starting,
    libraryDirty,
    init,
    refresh,
    add,
    cancel,
    retry,
    retryAll,
    pause,
    resume,
    pauseAll,
    resumeAll,
    cancelAll,
    remove,
    clearFinished,
  };
}
