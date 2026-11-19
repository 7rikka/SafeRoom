import { computed, ref } from "vue";
import { onOneVerifyUpdate } from "@/api";
import type { OneVerifyState } from "@/types";

/**
 * 单条校验的进度浮层状态（右下角那块）。
 *
 * 数据有两个来源，缺一不可：
 * - **后端事件** `verify-one://update` 给出「走到第几步、阶段内百分比」，
 *   其中 sha1 那一段是按字节回传的，几 GB 的包也不会假装卡死；
 * - **前端调用点**（`LibraryView.verifyMods`）负责队列计数和收尾文案 ——
 *   后端在动手之前就失败（文件没了、路径越界）时根本发不出事件，只能前端兜。
 *
 * 和 `useVerify` 一样是模块级单例：浮层挂在 App 上，调用点在库页。
 */

/** 完成态停留多久（毫秒）：够看清结论，又不至于赖着不走 */
const DONE_TTL = 2600;
/** 失败态多留一会儿，用户得有时间读完那句话 */
const FAIL_TTL = 7000;
/** 最多同时记几条（连点校验时不让列表无限长） */
const MAX_TASKS = 4;

export interface OneTask {
  /** 库内文件名，也是归并键 */
  file: string;
  title: string;
  stage: string;
  label: string;
  step: number;
  steps: number;
  percent: number;
  status: "running" | "done" | "failed";
  message: string;
  endedAt: number | null;
}

const tasks = ref<OneTask[]>([]);
/** 这一轮要校验几个、已完成几个（多个一起校验时才有意义），外加一句场景名 */
const queue = ref({ done: 0, total: 0, scope: "" });
/** 用户点了「收起」：只影响显示，不影响正在跑的校验 */
const collapsed = ref(false);
/** 浮层实际高度，Toast 靠它把自己顶上去，避免两块东西叠在一起 */
const hudHeight = ref(0);

const timers = new Map<string, number>();
let unlisten: (() => void) | null = null;
let inited = false;

function emptyTask(file: string): OneTask {
  return {
    file,
    title: file,
    stage: "",
    label: "准备中",
    step: 0,
    steps: 6,
    percent: 0,
    status: "running",
    message: "",
    endedAt: null,
  };
}

function upsert(file: string, patch: Partial<OneTask>) {
  const idx = tasks.value.findIndex((t) => t.file === file);
  if (idx < 0) {
    tasks.value = [...tasks.value, { ...emptyTask(file), ...patch }];
    if (tasks.value.length > MAX_TASKS) {
      tasks.value = tasks.value.slice(tasks.value.length - MAX_TASKS);
    }
    return;
  }
  const next = [...tasks.value];
  next[idx] = { ...next[idx], ...patch };
  // 又跑起来了就别让它被上一轮排的「自动收起」半路删掉
  if (next[idx].status === "running") clearTimer(file);
  tasks.value = next;
}

function clearTimer(file: string) {
  const id = timers.get(file);
  if (!id) return;
  window.clearTimeout(id);
  timers.delete(file);
}

function scheduleRemove(file: string, ttl: number) {
  const old = timers.get(file);
  if (old) window.clearTimeout(old);
  const id = window.setTimeout(() => {
    timers.delete(file);
    tasks.value = tasks.value.filter((t) => t.file !== file);
  }, ttl);
  timers.set(file, id);
}

function clearTimers() {
  for (const id of timers.values()) window.clearTimeout(id);
  timers.clear();
}

/** 事件到了就更新这一条：只认 running / done，失败由调用点决定（后端发不出来） */
function apply(state: OneVerifyState) {
  const percent = Math.max(0, Math.min(100, state.percent));
  // 后端只有解析出真标题时才给值：空着说明它还不知道，别覆盖前端从列表里拿到的名字
  const title = state.title?.trim();
  const named = title ? { title } : {};
  if (state.status === "running") {
    upsert(state.file, {
      ...named,
      stage: state.stage,
      label: state.label,
      step: state.step,
      steps: state.steps || 6,
      percent,
      status: "running",
      message: state.message,
    });
    return;
  }
  settle(state.file, "done", state.message, { ...named, percent: 100 });
}

/**
 * 收尾一条。`extra` 用来覆盖后端不知道的东西（比如调用点算出来的标题）。
 *
 * 幂等：后端发过 done、调用点回来又调一次，不会重复计时、重复计数。
 */
function settle(
  file: string,
  status: "done" | "failed",
  message: string,
  extra?: Partial<OneTask>,
) {
  const current = tasks.value.find((t) => t.file === file);
  const firstTime = !current || current.status === "running";
  upsert(file, {
    ...extra,
    status,
    message,
    label: status === "failed" ? "失败" : "完成",
    percent: status === "failed" ? (current?.percent ?? 0) : 100,
    endedAt: Date.now(),
  });
  if (!firstTime) return;
  scheduleRemove(file, status === "failed" ? FAIL_TTL : DONE_TTL);
}

export function useVerifyOne() {
  if (!inited) {
    inited = true;
    void onOneVerifyUpdate((state) => apply(state)).then((fn) => {
      unlisten = fn;
    });
  }

  /**
   * 开始一轮（`total` 个 MOD 排队）。
   *
   * `scope` 是浮层标题，比如合集菜单进来的「校验合集」；不传就是默认的「校验 MOD」。
   */
  function begin(total: number, scope = "") {
    clearTimers();
    tasks.value = [];
    collapsed.value = false;
    queue.value = { done: 0, total: Math.max(0, total), scope };
  }

  /** 轮到这一条了（调用点在 `await` 之前调，后端事件随后就到） */
  function mark(file: string, title: string) {
    upsert(file, { title, status: "running", percent: 0, label: "准备中", message: "" });
  }

  /** 这一条处理完了，队列 +1 */
  function advance() {
    queue.value = { ...queue.value, done: Math.min(queue.value.total, queue.value.done + 1) };
  }

  /** 整轮结束：把计数补平，省得停在 2/3 */
  function end() {
    queue.value = { ...queue.value, done: queue.value.total };
  }

  function dismiss() {
    collapsed.value = true;
  }

  function setHeight(height: number) {
    hudHeight.value = Math.max(0, Math.round(height));
  }

  const task = computed<OneTask | null>(() => {
    const running = tasks.value.filter((t) => t.status === "running");
    if (running.length) return running[running.length - 1];
    return tasks.value.length ? tasks.value[tasks.value.length - 1] : null;
  });

  const visible = computed(() => !!task.value && !collapsed.value);
  const running = computed(() => tasks.value.some((t) => t.status === "running"));
  const percent = computed(() => Math.round(task.value?.percent ?? 0));

  return {
    task,
    tasks,
    queue,
    visible,
    running,
    percent,
    hudHeight,
    begin,
    mark,
    advance,
    end,
    settle,
    dismiss,
    setHeight,
    unlistenEvents: () => {
      if (unlisten) unlisten();
      unlisten = null;
      inited = false;
    },
  };
}
