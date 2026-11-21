import { computed, ref } from "vue";
import { api, onCdnUpdate } from "@/api";
import type { CdnJobState, CdnNode, CdnStatus } from "@/types";
import { formatRelative } from "@/utils";

/**
 * CDN 节点优选的前端状态（模块级单例，设置页只有一份）。
 *
 * 两条数据来源叠在一起：
 * - `status`：后端缓存里的「上一轮结果」，设置页首屏就有东西看；
 * - `job`：正在跑（或刚跑完）的这一轮进度，事件推过来就整份替换。
 *
 * 界面优先显示 `job` 里的节点——用户刚点完「重新测速」，最关心的是这一轮。
 */
const status = ref<CdnStatus | null>(null);
const job = ref<CdnJobState | null>(null);
const running = ref(false);
const starting = ref(false);
/** 手动节点输入框的草稿值：失焦 / 回车才提交，避免每敲一个字符就存盘 */
const customIpDraft = ref("");

let initialized = false;
let unlisten: (() => void) | null = null;

/** 后端 `status` 字符串转人话 */
function phaseText(state: CdnJobState | null): string {
  if (!state) return "";
  if (state.status === "failed") return state.error ?? "测速失败";
  if (state.status === "canceled") return "已停止测速";
  if (state.status !== "measuring") return state.message;
  switch (state.phase) {
    case "resolving":
      return "正在解析 CDN 候选节点…";
    case "tcp":
      return `正在测速（${state.done}/${state.total || "?"}）…`;
    case "verify":
      return `正在校验 HTTPS 连通性（${state.done}/${state.total || "?"}）…`;
    default:
      return state.message;
  }
}

export function useCdn() {
  /** 当前该展示的节点列表：这一轮的结果优先，没有就用缓存 */
  const nodes = computed<CdnNode[]>(() => {
    const live = job.value?.nodes ?? [];
    if (live.length) return live;
    return status.value?.nodes ?? [];
  });

  const best = computed<CdnNode | null>(() => job.value?.best ?? status.value?.best ?? null);
  const measuredAt = computed(() => job.value?.measuredAt || status.value?.measuredAt || 0);
  const age = computed(() => (measuredAt.value ? formatRelative(measuredAt.value) : "从未测速"));
  const enabled = computed(() => status.value?.enabled ?? false);
  /** 开关开着但下载走代理：整块置灰并说明原因 */
  const blockedByProxy = computed(() => enabled.value && !(status.value?.effective ?? false));
  const customIp = computed(() => status.value?.customIp ?? null);
  const message = computed(() => phaseText(job.value));
  const percent = computed(() => job.value?.percent ?? 0);

  async function refresh() {
    try {
      status.value = await api.cdnStatus();
      if (!customIpDraft.value) customIpDraft.value = status.value.customIp ?? "";
    } catch {
      /* 读不到就保持原样：设置页不该因为这一项读失败整页报错 */
    }
  }

  /** 订阅事件 + 拉一次首屏数据。重复调用无副作用。 */
  async function init() {
    // 订阅只装一次；但每次进设置页都重读一次状态——
    // 归属地是后台异步补的，重读才能看到新补上的那一行
    if (initialized) {
      void refresh();
      return;
    }
    initialized = true;
    unlisten = await onCdnUpdate((next) => {
      job.value = next;
      running.value = next.status === "measuring";
      if (next.status !== "measuring") {
        // 跑完要刷新缓存态：节点列表、measuredAt 都以落盘结果为准
        void refresh();
      }
    });
    void refresh();
    try {
      const last = await api.cdnMeasureState();
      if (last) {
        job.value = last;
        running.value = last.status === "measuring";
      }
    } catch {
      /* 没跑过就是 null */
    }
  }

  function dispose() {
    unlisten?.();
    unlisten = null;
    initialized = false;
  }

  /** 重新测速（手动 IP 模式下只测那一个） */
  async function measure() {
    if (running.value || starting.value) return;
    starting.value = true;
    try {
      job.value = await api.cdnMeasureStart();
      running.value = job.value?.status === "measuring";
    } finally {
      starting.value = false;
    }
  }

  async function cancel() {
    if (!running.value) return;
    try {
      await api.cdnMeasureCancel();
    } catch {
      /* 取消失败不外报：下一轮事件会纠正状态 */
    }
  }

  /** 提交手动节点：空串 = 回到自动选优。后端会再做一次校验并回写 */
  async function saveCustomIp(raw: string) {
    const trimmed = raw.trim();
    try {
      const saved = await api.setCdnCustomIp(trimmed || null);
      customIpDraft.value = saved ?? "";
      await refresh();
      return saved;
    } catch {
      // 校验失败就退回当前值，别让非法值留在框里
      customIpDraft.value = status.value?.customIp ?? "";
      return null;
    }
  }

  return {
    status,
    job,
    running,
    starting,
    nodes,
    best,
    measuredAt,
    age,
    enabled,
    blockedByProxy,
    customIp,
    customIpDraft,
    message,
    percent,
    init,
    dispose,
    refresh,
    measure,
    cancel,
    saveCustomIp,
  };
}
