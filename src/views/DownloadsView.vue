<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref } from "vue";
import Icon from "@/components/Icon.vue";
import SlideThumb from "@/components/SlideThumb.vue";
import type { IconName } from "@/components/icon-paths";
import { useDownloads } from "@/composables/useDownloads";
import { useLibrary } from "@/composables/useLibrary";
import type { EgressMode } from "@/composables/useLibrary";
import { useVerify } from "@/composables/useVerify";
import { ask } from "@/composables/useConfirm";
import type { ChunkProgress, DownloadItem, DownloadTask } from "@/types";
import { archiveLabel, archiveWarning, formatBytes, formatRelative, hueOf, scaledThumb } from "@/utils";
import { isEveryStep, stepNames } from "@/verify-steps";

const emit = defineEmits<{
  (e: "goto", view: "library" | "workshop"): void;
  /** 把某条记录对应的工坊条目交给外面去「解析」，页面切到工坊由外层负责 */
  (e: "open-workshop", id: string): void;
}>();

const {
  tasks,
  active,
  history,
  paused,
  moving,
  init,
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
} = useDownloads();
const {
  openAddonsDir,
  activeLibrary,
  proxy,
  proxyMode,
  steamAccel,
  egressMode,
  setEgress,
  downloadStrategy,
} = useLibrary();

/**
 * 下载出口（跟随网络设置 / 直连 / 代理 / IP 优选）。
 *
 * 就是设置页那两项开关，只是挪到最常用的地方：想换出口的人通常在下载页看着速度
 * 发愁，不该再切到设置里翻两屏。四档一次只有一个成立（代理和优选互斥：走代理时
 * resolver 看到的是代理主机，钉 IP 不生效）。
 *
 * 「立即生效」的边界：后端下载线程每取一块前都会看一眼当前出口，所以正在下载的、
 * 排队中的、合集里还没开始的那些文件都会按新方式走——不用暂停再开始。
 */
const savingEgress = ref(false);

/**
 * 四种走法的真实含义（后端 `egress::of()` 的逻辑）：
 *
 * * 跟随网络设置 —— Steam 浏览加速开启且运行中 → Steam 浏览加速；不可用 → 全局 HTTP 代理 → 直连；
 * * 直连 —— 不走代理也不用 Steam 浏览加速；
 * * 代理 —— 固定走「网络设置」里保存的 HTTP 代理地址（不经过 Steam 浏览加速）；
 * * IP 优选 —— 直连并把 `cdn.steamusercontent.com` 钉到「IP 优选」卡片里测速最快的节点。
 *
 * 只作用于 MOD 文件下载；接口解析 / 工坊页 / 列表 / 更新始终按「网络设置」的路由走。
 */
const egressNote = computed(() => {
  if (egressMode.value === "cdn") return "IP 优选：钉住测速最快的 CDN 节点（直连，绕过代理与 Steam 浏览加速）";
  if (egressMode.value === "direct") return "直连：不走代理与 Steam 浏览加速";
  if (egressMode.value === "proxy") {
    return proxy.value
      ? `代理：固定走 ${proxy.value}（不经过 Steam 浏览加速）`
      : "代理：未填写 HTTP 代理地址，按直连处理";
  }
  if (steamAccel.value) {
    return proxyMode.value === "http" && proxy.value
      ? `跟随网络设置：经 Steam 浏览加速（不可用时回退 HTTP 代理 ${proxy.value}）`
      : "跟随网络设置：经 Steam 浏览加速";
  }
  if (proxyMode.value === "http") {
    return proxy.value ? `跟随网络设置：经 HTTP 代理 ${proxy.value}` : "跟随网络设置：HTTP 代理未配置（直连）";
  }
  return "跟随网络设置：直连";
});

async function onEgress(mode: EgressMode) {
  if (mode === egressMode.value) return;
  savingEgress.value = true;
  try {
    // setEgress 自己会 toast 结果，这里不再补一条
    await setEgress(mode);
  } finally {
    savingEgress.value = false;
  }
}

/**
 * 任务卡上的出口徽标（直连 / 代理 / IP 优选）。
 *
 * 优先级：真的钉过节点 → 真的走过代理 → 按当前开关给出「预告」。
 * 最后一档是给还没连网的任务（排队中 / 暂停）用的：用户刚把开关拨到 IP 优选，
 * 卡片却一律写着「直连」，会以为没生效。已经下完的历史按当时留下的痕迹说。
 */
function egressChip(task: DownloadTask): { cls: string; text: string; title: string } {
  // 合集壳只说「IP 优选」，不报具体节点：合集里几个文件各自钉的节点常常不是同一个，
  // 卡片上写某个 IP 反而像「全都走这个节点」。要看具体节点，展开子项那一行有。
  const isGroup = !task.parent && task.items.length > 0;
  // 合集壳的出口按子项汇总，不信后端镜像的那一格：镜像跟着「最后一个上报的子任务」，
  // 一个在下载、一个在收尾时卡片会来回跳。未收尾的子项优先，它们才代表「现在从哪出去」；
  // 全部收尾了就按这一批的实际结果——走没走优选是历史事实，不该随状态回落成「直连」。
  const groupRef: DownloadTask[] | null = (() => {
    if (!isGroup) return null;
    const kids = task.items
      .map((i) => childOf(i))
      .filter((c): c is DownloadTask => !!c);
    if (!kids.length) return null;
    const live = kids.filter(
      (c) => c.status !== "done" && c.status !== "error" && c.status !== "canceled",
    );
    return live.length ? live : kids;
  })();
  const onCdn = groupRef ? groupRef.some((i) => i.cdn || i.cdnIp) : !!task.cdn || !!task.cdnIp;
  if (isGroup && onCdn) {
    return {
      cls: "cdn",
      text: "IP 优选",
      title: `这个合集走 IP 优选：${task.items.length} 个文件各自钉在测速最快的节点上，展开可以看每个文件的节点`,
    };
  }
  if (task.cdnIp) {
    return {
      cls: "cdn",
      text: `节点 ${task.cdnGeo ? `${task.cdnGeo} · ` : ""}${task.cdnIp}`,
      title: `这条任务钉在 CDN 节点 ${task.cdnIp}（IP 优选）`,
    };
  }
  const pending = task.status === "queued" || task.status === "paused";
  if (task.proxy) {
    return {
      cls: "proxy",
      text: "代理",
      title: `${pending ? "轮到这条任务时会经代理下载" : "这条任务经代理下载"}：${task.proxy}`,
    };
  }
  // 出口已经切到优选、但这一轮还没钉上节点（池子在测速 / 连接刚重建）：
  // 写「直连」是假话，流量确实是按优选出去的
  if (onCdn || (pending && egressMode.value === "cdn")) {
    return {
      cls: "cdn",
      text: "IP 优选",
      title: onCdn
        ? "这条任务走 IP 优选，节点还在测速 / 刚重连，马上会显示具体 IP"
        : "轮到这条任务时钉最快的 CDN 节点（IP 优选）",
    };
  }
  return {
    cls: "direct",
    text: "直连",
    title: pending ? "轮到这条任务时直连（不走代理）" : "这条任务不走代理，直接连 Steam 下载",
  };
}

/**
 * 任务列表自己滚动，`scrollbar-gutter: stable` 会在右边永久留一条滚动条的宽度。
 * 那条缝只在滚动容器里，上面的汇总卡没有，于是卡片右边缘比汇总卡往里缩一截，
 * 上下看着对不齐。这里量出那条缝，让 `.task-scroll` 的右内边距（留白皮肤）
 * 或汇总卡的右外边距（雾璃皮肤）把它补回来，卡片右缘就回到同一条竖线上；
 * 保留 stable 是为了弹出滚动条时内容不横跳。
 *
 * 写到外层 `.view` 的自定义属性上（子元素都能继承）：两个皮肤一个要它补在
 * 滚动容器上、一个要它补在汇总卡上，写在公共祖先上两边都能读到。
 * 用 ResizeObserver 而不是 window.resize —— 这一页是 v-show 藏着的，
 * 挂载那一刻宽度是 0，等切过来才量得到真实值。
 */
const scroller = ref<HTMLElement | null>(null);
let gutterRO: ResizeObserver | null = null;

function measureGutter() {
  const el = scroller.value;
  if (!el || !el.offsetWidth) return;
  const next = `${Math.max(0, el.offsetWidth - el.clientWidth)}px`;
  const host = el.closest<HTMLElement>(".view") ?? el;
  // 值没变就别再写一次：写进去会让内容宽度变、再触发一轮 RO
  if (host.style.getPropertyValue("--sb-gutter") !== next) {
    host.style.setProperty("--sb-gutter", next);
  }
}

/** 全库校验不是下载任务（没有字节流、不能暂停），但同样是后台在跑，
    所以单独一张卡片挂在本页最上面，和下载队列共用「进度条」这一套视觉。 */
const {
  visible: verifyVisible,
  running: verifyRunning,
  percent: verifyPercent,
  cancelling: verifyCancelling,
  init: initVerify,
  cancel: cancelVerify,
  dismiss: dismissVerify,
} = useVerify();

/** 这一轮勾的项目（不是整套时在卡片上标出来：只跑了 sha1 和跑完整套不能长一个样） */
const verifyStepsNote = computed(() => {
  const steps = verifyVisible.value?.steps;
  if (!steps || isEveryStep(steps)) return "";
  const names = stepNames(steps);
  return names.length ? names.join("+") : "无";
});

/** 校验的并发线路：后端一开跑就给 4 条，跑完清空。老后端没这字段就退回单条进度 */
const verifyLanes = computed(() => verifyVisible.value?.lanes ?? []);
const verifyWorkers = computed(() => verifyVisible.value?.workers ?? 0);
/** 每段占整条的 1/N，段内填自己那份：四段填幅之和正好等于总进度 */
function laneFill(lane: { done: number }): number {
  const total = verifyVisible.value?.total ?? 0;
  const workers = verifyWorkers.value || 1;
  return total ? Math.min(100, (lane.done / total) * workers * 100) : 0;
}
const clearing = ref(false);
const bulkBusy = ref(false);

onMounted(() => {
  void init();
  void initVerify();
  // 页面切到前台、窗口缩放都由这个 RO 兜住（v-show 藏着时量不到宽度）
  if (scroller.value) {
    gutterRO = new ResizeObserver(measureGutter);
    gutterRO.observe(scroller.value);
  }
  requestAnimationFrame(measureGutter);
});

onBeforeUnmount(() => {
  gutterRO?.disconnect();
  gutterRO = null;
});

const stats = computed(() => {
  // 只算顶层任务：合集任务的子项也在表里，一起统计会把「1 个合集」数成 9 个任务，
  // 累计体积还会被父子重复加一遍
  const top = tasks.value.filter((t) => !t.parent);
  const done = top.filter((t) => t.status === "done").length;
  const failed = top.filter((t) => t.status === "error").length;
  const totalBytes = top
    .filter((t) => t.status === "done")
    .reduce((sum, t) => sum + t.bytesTotal, 0);
  return { done, failed, totalBytes };
});

/**
 * 真正在动（排队/解析/下载/复制/校验/整个合集在跑），用于右上角汇总。
 *
 * 只看顶层任务：合集任务的子项也在 tasks 里（只是列表里藏着），把它们算进来
 * 就会出现「1 个合集显示 9 个任务下载中」，速度还会被重复累加一遍。
 */
const RUNNING_STATUS = ["queued", "resolving", "downloading", "copying", "verifying", "grouping"];
const runningList = computed(() =>
  tasks.value.filter((t) => !t.parent && RUNNING_STATUS.includes(t.status)),
);

/** 所有在跑任务的合计速度：多任务并发时右上角要看整队的吞吐，而不是某一个 */
const totalSpeed = computed(() =>
  // 合集任务自己的 speed 恒为 0，速度在子任务身上，得走 speedOf 汇总
  runningList.value.reduce((sum, t) => sum + speedOf(t), 0),
);

/** 合计还要下多少字节（只统计已知体积的） */
const totalLeft = computed(() =>
  runningList.value.reduce(
    (sum, t) => sum + (t.bytesTotal > 0 ? Math.max(0, t.bytesTotal - t.bytesDone) : 0),
    0,
  ),
);

const totalEta = computed(() => {
  if (!totalSpeed.value || !totalLeft.value) return "";
  return humanEta(Math.round(totalLeft.value / totalSpeed.value));
});

/** 悬停时逐条列出：合计之外还能看到谁在拖后腿 */
const runningDetail = computed(() =>
  runningList.value
    .map((t) => {
      const speed = speedOf(t);
      return `${t.title} · ${statusText(t)} · ${speed ? `${formatBytes(speed)}/s` : "—"}`;
    })
    .join("\n"),
);

/** 合集里已经下完几项 */
function doneItemCount(task: DownloadTask): number {
  return task.items.filter((it) => itemStatus(it) === "done").length;
}

/**
 * 「部分失败」：合集里有下成的、也有没下成的。
 *
 * 后端这种情况只写 status = error（它不分「全挂」和「挂一个」），于是一个 8/9
 * 完成的合集在界面上跟「一个都没下成」长得一样 —— 用户看到「失败」会以为整个合集白下。
 */
function isPartial(task: DownloadTask): boolean {
  return task.items.length > 0 && task.status === "error" && doneItemCount(task) > 0;
}

function statusText(task: DownloadTask): string {
  if (isPartial(task)) return "部分失败";
  switch (task.status) {
    case "queued":
      return "排队中";
    case "resolving":
      return "解析直链";
    case "downloading":
      return "下载中";
    case "copying":
      return "本地复制";
    case "verifying":
      return "校验文件";
    case "grouping":
      return "整个合集下载";
    case "paused":
      return "已暂停";
    case "done":
      return "已完成";
    case "canceled":
      // 上次退出时没下完的被后端标成 canceled（message 里写「中断」），
      // 和用户主动取消区分开，免得以为是自己点了取消
      return task.message.includes("中断") ? "已中断" : "已取消";
    default:
      return "失败";
  }
}

/** 展开着子项列表的合集任务（key） */
const openItems = ref<string[]>([]);

function toggleItems(key: string) {
  openItems.value = openItems.value.includes(key)
    ? openItems.value.filter((k) => k !== key)
    : [...openItems.value, key];
}

/**
 * 合集任务的概况：「1.1 GB / 1.1 GB · 4/4 完成」。
 *
 * 不写「N 个文件」：分几卷在下面的子项列表里数得出来，这里挤进来只会把
 * id 和时间顶到两边去。
 */
function groupSummary(task: DownloadTask): string {
  const done = task.items.filter((i) => i.status === "done").length;
  const parts: string[] = [];
  const total = totalBytesOf(task);
  if (total) {
    // 已经下了多少 / 一共多少，两个数放一起才有意义（只报总量看不出进度）
    parts.push(`${formatBytes(doneBytesOf(task))} / ${formatBytes(total)}`);
  }
  parts.push(`${done}/${task.items.length} 完成`);
  return parts.join(" · ");
}

/**
 * 合集任务的总字节 / 已下字节。
 *
 * 合集任务自己没有连接，后端只在子任务收尾时汇总一次 `bytesDone`，所以整个合集下到一半时
 * 它还是 0。要看真实进度（以及按字节算的百分比）只能回到子任务上累加。
 */
function totalBytesOf(task: DownloadTask): number {
  if (!task.items.length) return task.bytesTotal;
  return task.bytesTotal || task.items.reduce((sum, it) => sum + (it.bytesTotal || 0), 0);
}

function doneBytesOf(task: DownloadTask): number {
  if (!task.items.length) return task.bytesDone;
  return task.items.reduce((sum, it) => sum + itemDoneBytes(it), 0);
}

/**
 * 子任务 key → 子任务。
 *
 * 合集任务自己的 `items` 里只有状态和总大小（后端只在子任务收尾时汇总一次），
 * 要看每个文件「下了多少」得回到子任务本身——它们从没离开过任务列表，只是
 * 列表里不显示（`parent` 非空的都被藏起来了）。
 */
const childByKey = computed(() => {
  const map = new Map<string, DownloadTask>();
  for (const task of tasks.value) if (task.parent) map.set(task.key, task);
  return map;
});

function childOf(item: DownloadItem): DownloadTask | null {
  return item.taskKey ? (childByKey.value.get(item.taskKey) ?? null) : null;
}

/**
 * 子项这一行的出口徽标（代理 / 直连 / 优选节点）。
 *
 * 出口只有子任务身上才有（合集壳自己不联网），跟单件下载的卡片是同一套语义：
 * 用户在合集里展开「看每个文件」看到的「代理」，和单独下一条时看到的那枚徽标
 * 必须是同一个意思，否则「这条到底走哪条路」还是得靠猜。
 *
 * 库里已有、直接跳过的文件没有子任务，这里不返回内容，模板不挂徽标——
 * 没发生过下载，标个「直连」反而是假信息。
 */
function itemEgress(item: DownloadItem): { cls: string; text: string; title: string } | null {
  const child = childOf(item);
  if (!child) return null;
  if (child.cdnIp) {
    return {
      cls: "cdn",
      text: `节点 ${child.cdnGeo ? `${child.cdnGeo} · ` : ""}${child.cdnIp}`,
      title: `这个文件钉在 CDN 节点 ${child.cdnIp}（节点优选）`,
    };
  }
  if (child.proxy) {
    const pending = child.status === "queued" || child.status === "paused";
    return {
      cls: "proxy",
      text: "代理",
      title: `${pending ? "轮到这个文件时会经代理下载" : "这个文件经代理下载"}：${child.proxy}`,
    };
  }
  const pending = child.status === "queued" || child.status === "paused";
  if (child.cdn || (pending && egressMode.value === "cdn")) {
    return {
      cls: "cdn",
      text: "IP 优选",
      title: child.cdn
        ? "这个文件走 IP 优选，节点还在测速 / 刚重连，马上会显示具体 IP"
        : "轮到这个文件时钉最快的 CDN 节点（IP 优选）",
    };
  }
  return { cls: "direct", text: "直连", title: "这个文件不走代理，直接连 Steam 下载" };
}

/**
 * 子项此刻的真实状态。
 *
 * 后端只在子任务「收尾」时把状态同步到合集的 `items` 上（见 settle_group 的注释），
 * 所以一个正在下载的文件，`items[].status` 从头到尾都还是 `queued` —— 展开合集任务
 * 就变成「整个合集都在排队」，明明第一行已经在跑。子任务自己一直在 tasks 里（只是列表
 * 里藏起来），直接问它，别信那份会滞后的快照。
 */
function itemStatus(item: DownloadItem): string {
  return childOf(item)?.status ?? item.status;
}

/** 子项已下载字节：完成的直接算满，没完成的看子任务实时值 */
function itemDoneBytes(item: DownloadItem): number {
  if (itemStatus(item) === "done") return item.bytesTotal;
  return childOf(item)?.bytesDone ?? 0;
}

/** 子项进度百分比；排队/解析阶段没有意义，返回 null 不显示 */
function itemPercent(item: DownloadItem): number | null {
  const status = itemStatus(item);
  if (status === "done") return 100;
  if (status === "queued" || status === "canceled" || status === "error") return null;
  const child = childOf(item);
  // 校验时字节早满了（按字节算永远是 100%），这时要看的是子任务报的校验进度
  if (child?.status === "verifying") return Math.min(100, Math.max(0, child.percent));
  const total = item.bytesTotal || child?.bytesTotal || 0;
  if (!total) return null;
  return Math.min(99.5, Math.max(0, (itemDoneBytes(item) / total) * 100));
}

/** 子项那格的大小：没下完是「已下 / 总」，下完了只留一个数，免得两个一样的数字并排 */
function itemSizeText(item: DownloadItem): string {
  if (itemStatus(item) === "done" || !item.bytesTotal) return formatBytes(item.bytesTotal);
  return `${formatBytes(itemDoneBytes(item))} / ${formatBytes(item.bytesTotal)}`;
}

/**
 * 子项那条窄进度条里的分块。
 *
 * 合集里每个文件都是独立的子任务，分块策略跟单 MOD 下载完全一样；展开合集任务时
 * 那条 84px 的小条也按块画，才能看出「这块下完了、正在抢下一块」。
 * 条太窄，格子数压到 10 以内，再碎就成虚线了。
 */
const MAX_ITEM_LANES = 10;

function itemLanes(item: DownloadItem): Lane[] {
  const child = childOf(item);
  if (!child || !hasChunks(child)) return [];
  return lanesOf(child, MAX_ITEM_LANES);
}

/** 子项状态 → 两三个字（列表里长句放不下） */
function itemStateText(status: string): string {
  const map: Record<string, string> = {
    queued: "排队",
    resolving: "解析",
    downloading: "下载中",
    copying: "复制中",
    verifying: "校验",
    grouping: "准备中",
    done: "完成",
    paused: "暂停",
    error: "失败",
    canceled: "已取消",
  };
  return map[status] ?? status;
}

/**
 * 合集任务那行说明。
 *
 * 后端只在入队和收尾时写 `message`，中间这段一直是「准备下载…」—— 明明已经有
 * 12 MB/s 的速度和 12% 的进度，文案却还停在准备阶段。改成跟着子任务的实际阶段说，
 * 数量那半句交给上面那行 meta（「0/9 完成」已经写了），这里不重复。
 */
const MOVING_TEXT: Record<string, string> = {
  resolving: "解析直链…",
  downloading: "下载中…",
  copying: "本地复制…",
  verifying: "校验文件…",
};

function messageOf(task: DownloadTask): string {
  if (!task.items.length) return task.message;
  const moving = task.items.find((it) => MOVING_TEXT[itemStatus(it)]);
  if (!moving) return task.message;
  return MOVING_TEXT[itemStatus(moving)];
}

/**
 * 进度行左边那句话。
 *
 * 下载中后端把「下载中 1.2 MB / 9.0 MB」整句写进 `message`；暂停时只把 message
 * 换成「已暂停，进度已保留」，大小就跟着没了——任务上明明还挂着 bytesDone /
 * bytesTotal。这里补回来，顺带去掉跟右侧重复的那半句：
 * 「已暂停 · 18.2 MB / 285.8 MB」。
 */
function progressOf(task: DownloadTask): string {
  if (task.status !== "paused") return messageOf(task);
  const total = totalBytesOf(task);
  if (!total) return messageOf(task);
  // 分块任务用各块已落盘的字节更准：`bytesDone` 只是上一次 tick 的快照，要滞后一点
  const chunked = task.chunks.reduce((sum, c) => sum + (c.done || 0), 0);
  const done = Math.min(total, Math.max(doneBytesOf(task), chunked));
  return `已暂停 · ${formatBytes(done)} / ${formatBytes(total)}`;
}

/** 状态 chip 的配色档：部分失败单独一档，别跟「全挂」用同一个红色 */
function statusClass(task: DownloadTask): string {
  return isPartial(task) ? "partial" : task.status;
}

/** 子项行首的状态图标 */
function itemIcon(item: DownloadItem): IconName {
  switch (itemStatus(item)) {
    case "done":
      return "check";
    case "error":
      return "alert";
    case "canceled":
      return "x";
    case "paused":
      return "pause";
    case "queued":
      return "clock";
    case "verifying":
      return "verify";
    case "copying":
      return "copy";
    default:
      return "download";
  }
}

/** 失败的子项可以单独重来，不用整个合集重下 */
function itemCanRetry(item: DownloadItem): boolean {
  const status = itemStatus(item);
  return !!item.taskKey && (status === "error" || status === "canceled");
}

/** 合集里已经废掉的分片数（整个合集还在跑时也用得上） */
function failItemCount(task: DownloadTask): number {
  return task.items.filter((it) => {
    const status = itemStatus(it);
    return status === "error" || status === "canceled";
  }).length;
}

function retryItem(item: DownloadItem): void {
  if (item.taskKey) void retry(item.taskKey);
}

/**
 * 合集任务的重试：父壳自己不下载，直接重试它只会让 worker 去取一个并不存在的物品。
 * 该重来的是合集里没下成的那几项 —— 已经下完的一条都不用动。
 */
async function retryGroup(task: DownloadTask): Promise<void> {
  const retryable = task.items.filter((it) => it.taskKey && itemCanRetry(it));
  const targets = retryable.length ? retryable : task.items.filter((it) => it.taskKey);
  for (const item of targets) {
    if (item.taskKey) await retry(item.taskKey);
  }
}

/**
 * 在工坊里重新解析这条记录。
 *
 * 合集任务开它来源的那个合集：点进合集页能看到合集里每一个物品，比单独开一个子项更接近
 * 「这条记录原本是什么」；普通任务开物品自己。页面切换交给外层，这里只管把 id 递出去。
 */
function openInWorkshop(task: DownloadTask): void {
  const id = task.collectionId || task.workshopId;
  if (!id) return;
  emit("open-workshop", id);
}

/** 秒数 → 人话 */
function humanEta(seconds: number): string {
  if (seconds <= 0) return "即将完成";
  if (seconds < 60) return `${seconds} 秒`;
  const m = Math.floor(seconds / 60);
  if (m < 60) return `${m} 分 ${seconds % 60} 秒`;
  // 合计速度慢的时候会算出几百分钟，得换成小时，否则读不出量级
  return `${Math.floor(m / 60)} 小时 ${m % 60} 分`;
}

/**
 * 这条任务此刻的下载速度。
 *
 * 合集任务自己没有连接，速度在各子任务身上，所以要把还在跑的子任务加起来——
 * 否则整个合集下载时卡片上永远没有速度，只能干看百分比涨。
 */
function speedOf(task: DownloadTask): number {
  if (task.speed) return task.speed;
  if (!task.items.length) return 0;
  let sum = 0;
  for (const item of task.items) {
    const status = itemStatus(item);
    if (status !== "done" && status !== "error" && status !== "canceled") {
      sum += childOf(item)?.speed ?? 0;
    }
  }
  return sum;
}

/**
 * 这条任务的起算时刻。
 *
 * 合集任务自己不进取牌队列，`startedAt` 可能是空的；退回到子任务里最早开始的那个，
 * 这样连旧记录也能算出「这一整趟花了多久」。
 */
function startMs(task: DownloadTask): number | null {
  if (task.startedAt) return task.startedAt;
  if (!task.items.length) return null;
  const starts = task.items
    .map((it) => childOf(it)?.startedAt)
    .filter((v): v is number => typeof v === "number" && v > 0);
  return starts.length ? Math.min(...starts) : null;
}

/**
 * 完成文案。老记录里后端把「用时 413.2s」写进了 message，现在这活儿归右边的统计，
 * 显示前把它剥掉，免得同一行说两遍。
 */
function doneMessage(task: DownloadTask): string {
  return task.message.replace(/[，,]?\s*用时\s*[\d.]+\s*s\s*$/, "").trim();
}

/** 完成任务的耗时（秒）；算不出来（缺时间戳）时返回 null */
function elapsedSeconds(task: DownloadTask): number | null {
  const start = startMs(task);
  if (!start || !task.finishedAt) return null;
  const ms = task.finishedAt - start;
  return ms > 500 ? ms / 1000 : null;
}

/**
 * 完成后的收尾统计：整轮的平均速度和总耗时。
 *
 * 下载中看的是瞬时速度和剩余时间，做完之后那两样都没意义了，要有的是
 * 「这一趟花了多久、平均多快」——重下 / 换网络时才知道该不该期待更快。
 */
function doneStat(task: DownloadTask): string {
  const secs = elapsedSeconds(task);
  if (!secs) return "";
  const bytes = doneBytesOf(task) || task.bytesTotal;
  if (!bytes) return "";
  return `平均 ${formatBytes(Math.round(bytes / secs))}/s · 用时 ${humanEta(Math.round(secs))}`;
}

/** 剩余时间：总字节 - 已下 / 速度 */
function eta(task: DownloadTask): string {
  const speed = speedOf(task);
  const total = totalBytesOf(task);
  if (!speed || total <= 0) return "—";
  const left = Math.max(0, total - doneBytesOf(task));
  return humanEta(Math.round(left / speed));
}

/**
 * 「进行中」的显示顺序：正在下载的置顶，排队的压到下面。
 *
 * 队列本身是先进先出，但新加进来的任务会插到列表最前面（见 useDownloads），
 * 于是一条正在下载的任务会被后面刚排队的顶下去——看起来像「它不动了」。
 * 这里按状态分三档，同档内保持原有先后（正在下载的几条之间、排队之间都别乱序）。
 */
const activeSorted = computed(() => {
  const rank = (task: DownloadTask) => {
    if (["downloading", "resolving", "copying", "verifying"].includes(task.status)) return 0;
    if (task.status === "paused") return 1;
    return 2; // queued
  };
  return active.value
    .map((task, index) => ({ task, index }))
    .sort((a, b) => rank(a.task) - rank(b.task) || a.index - b.index)
    .map((x) => x.task);
});

/** 编号按**显示顺序**给：从上到下 1、2、3，不要出现「#3 挂在 #1 上面」 */
function queuePosition(task: DownloadTask): number {
  return activeSorted.value.findIndex((t) => t.key === task.key) + 1;
}

async function onClear() {
  if (!history.value.length) return;
  // 按钮只差一个字（「全部取消」在旁边），误点的代价是历史全没了：加一道确认。
  // 失败的任务被清掉就没有「重试」入口了，这一点必须写在明面上。
  const failedTip = stats.value.failed ? `其中 ${stats.value.failed} 条是失败的，清掉之后不能重试。` : "";
  const ok = await ask({
    title: "清空已完成的任务？",
    message: `历史里还有 ${history.value.length} 条记录，清空后列表会变空。`,
    detail: failedTip + "只删下载记录，已经下到库里的 MOD 文件不受影响。",
    confirmText: "清空记录",
    cancelText: "取消",
    danger: true,
  });
  if (!ok) return;
  clearing.value = true;
  try {
    await clearFinished();
  } finally {
    clearing.value = false;
  }
}

function percentOf(task: DownloadTask): number {
  if (task.status === "done") return 100;
  // 校验阶段文件已经下完了，这时手里只有「校验到哪了」的百分比：
  // 拿它让进度条从 0 再走一遍，比原地转圈更能说明还要等多久。
  if (task.status === "verifying") {
    return Math.min(100, Math.max(0, task.percent));
  }
  // 合集任务按字节算：15 个文件里已经下了 3 个半，进度条就该走 1/4 左右，
  // 而「几个文件下完了」那种算法在长文件上会长时间纹丝不动。
  if (task.items.length) {
    const total = totalBytesOf(task);
    if (!total) return 0;
    return Math.min(99.5, Math.max(0, (doneBytesOf(task) / total) * 100));
  }
  if (!task.bytesTotal) return 0;
  return Math.min(99.5, Math.max(0, task.percent));
}

/** 历史里还能重试的任务数（失败 / 已取消）：「全部重试」按钮的可用条件与提示 */
const retryable = computed(
  () => history.value.filter((t) => t.status === "error" || t.status === "canceled").length,
);

async function onRetryAll() {
  if (!retryable.value) return;
  bulkBusy.value = true;
  try {
    await retryAll();
  } finally {
    bulkBusy.value = false;
  }
}

async function onPauseAll() {
  bulkBusy.value = true;
  try {
    await pauseAll();
  } finally {
    bulkBusy.value = false;
  }
}

async function onResumeAll() {
  bulkBusy.value = true;
  try {
    await resumeAll();
  } finally {
    bulkBusy.value = false;
  }
}

/** 全部取消是不可逆的：整队排队/进行中的任务都会被丢弃，先问一次 */
async function onCancelAll() {
  if (!active.value.length) return;
  const pausedTip = paused.value.length ? `其中 ${paused.value.length} 个是暂停中的（半成品会被删掉）。` : "";
  const ok = await ask({
    title: "取消全部下载？",
    message: `队列里还有 ${active.value.length} 个任务，取消后正在下载的部分会被丢弃。`,
    detail: pausedTip + "已完成的记录不受影响，之后还能在历史里「重试」。",
    confirmText: "全部取消",
    cancelText: "继续下载",
    danger: true,
  });
  if (!ok) return;
  bulkBusy.value = true;
  try {
    await cancelAll();
  } finally {
    bulkBusy.value = false;
  }
}

/** 只有真正分了块（≥2 线程）才画分段条，单线程/缓存复制保持原来的整条 */
function hasChunks(task: DownloadTask): boolean {
  // 校验阶段是「把整个文件读一遍」，跟几条线程下的一点关系都没有：
  // 继续画分段条的话每段都是满的，反而看不出校验走没走，所以切成整条。
  if (task.status === "verifying") return false;
  return (task.chunks?.length ?? 0) >= 2;
}

function chunkLen(c: ChunkProgress): number {
  return Math.max(1, c.end - c.start + 1);
}

function chunkPct(c: ChunkProgress, task: DownloadTask): number {
  if (task.status === "done" || c.status === "done") return 100;
  return Math.min(100, Math.max(0, (c.done / chunkLen(c)) * 100));
}

/**
 * 分段条的悬停说明。
 *
 * 均分策略下「第几段」就是「第几条线程」；小块队列不是——块是抢着下的，
 * 段只是为了不让进度条碎成几百格，按字节区间折出来的窗口。这里写成「段」，
 * 免得有人对照着「线程 2 一动不动」去找问题。
 */
function chunkTitle(c: ChunkProgress): string {
  const label = downloadStrategy.value === "segmented" ? `线程 ${c.index + 1}` : `第 ${c.index + 1} 段`;
  const speed = c.speed ? ` · ${formatBytes(c.speed)}/s` : "";
  return `${label} · ${formatBytes(c.done)} / ${formatBytes(chunkLen(c))}${speed}`;
}

/**
 * 进度条上最多画多少格。
 *
 * 小块队列是一块一格，几个 GB 的整合包会有上百块：再细分下去每格只有两三像素，
 * 看着像虚线，还会让浏览器每 180ms 重排上百个节点。超过就相邻合并，
 * 合并后的格子仍然按文件顺序排列，观感还是「从前往后点亮」。
 */
const MAX_LANES = 48;

interface Lane {
  key: string;
  pct: number;
  status: string;
  title: string;
}

function lanesOf(task: DownloadTask, limit = MAX_LANES): Lane[] {
  const chunks = task.chunks ?? [];
  if (!chunks.length) return [];

  // 均分策略：一块就是一条线程，原样画，tooltip 也说「线程」
  if (downloadStrategy.value === "segmented") {
    return chunks.map((c) => ({
      key: `t${c.index}`,
      pct: chunkPct(c, task),
      status: c.status,
      title: chunkTitle(c),
    }));
  }

  const per = Math.ceil(chunks.length / limit);
  const lanes: Lane[] = [];
  for (let i = 0; i < chunks.length; i += per) {
    const group = chunks.slice(i, i + per);
    const done = group.reduce((sum, c) => sum + c.done, 0);
    const len = group.reduce((sum, c) => sum + chunkLen(c), 0);
    const finished = task.status === "done" || group.every((c) => c.done >= chunkLen(c));
    const running = !finished && done > 0;
    const from = group[0].index + 1;
    const to = group[group.length - 1].index + 1;
    lanes.push({
      key: `b${group[0].index}`,
      pct: finished ? 100 : Math.min(100, (done / Math.max(1, len)) * 100),
      status: finished ? "done" : running ? "running" : "waiting",
      title:
        per === 1
          ? `第 ${from} 块 · ${formatBytes(done)} / ${formatBytes(len)}`
          : `第 ${from}–${to} 块 · ${formatBytes(done)} / ${formatBytes(len)}`,
    });
  }
  return lanes;
}
</script>

<template>
  <section class="view dl-view">
    <header class="head">
      <div>
        <h1>下载</h1>
        <p class="sub">
          队列里的任务会按顺序下载到当前库
          <template v-if="activeLibrary">（{{ activeLibrary.name }}）</template>
        </p>
      </div>
      <div class="head-actions">
        <div
          class="seg egress"
          :class="{ busy: savingEgress }"
          :title="`下载出口 · ${egressNote}（排队中的和正在下载的任务都会按新方式走）`"
        >
          <SlideThumb />
          <button
            class="seg-btn"
            :class="{ active: egressMode === 'follow' }"
            :disabled="savingEgress"
            title="跟随「设置 → 网络设置」：Steam 浏览加速 / HTTP 代理 / 直连"
            @click="onEgress('follow')"
          >
            跟随
          </button>
          <button
            class="seg-btn"
            :class="{ active: egressMode === 'direct' }"
            :disabled="savingEgress"
            title="不走代理，也不用 Steam 浏览加速，直接连 Steam CDN"
            @click="onEgress('direct')"
          >
            直连
          </button>
          <button
            class="seg-btn"
            :class="{ active: egressMode === 'proxy' }"
            :disabled="savingEgress"
            title="固定走「设置 → 网络设置」里保存的 HTTP 代理地址（不经过 Steam 浏览加速）"
            @click="onEgress('proxy')"
          >
            代理
          </button>
          <button
            class="seg-btn"
            :class="{ active: egressMode === 'cdn' }"
            :disabled="savingEgress"
            title="直连并钉住「IP 优选」卡片里测速最快的 CDN 节点（会绕过 HTTP 代理与 Steam 浏览加速）"
            @click="onEgress('cdn')"
          >
            IP 优选
          </button>
        </div>
        <span class="head-sep" />
        <button
          class="btn btn-ghost btn-sm"
          :disabled="bulkBusy || !paused.length"
          :title="paused.length ? `继续 ${paused.length} 个暂停的任务` : '没有暂停中的任务'"
          @click="onResumeAll"
        >
          <Icon name="play" :size="14" /> 全部开始
        </button>
        <button
          class="btn btn-ghost btn-sm"
          :disabled="bulkBusy || !moving"
          :title="moving ? '暂停队列，不再自动开始下一个' : '没有正在进行的任务'"
          @click="onPauseAll"
        >
          <Icon name="pause" :size="14" /> 全部暂停
        </button>
        <button
          class="btn btn-ghost btn-sm is-danger"
          :disabled="bulkBusy || !active.length"
          title="取消队列里的所有任务"
          @click="onCancelAll"
        >
          <Icon name="x" :size="14" /> 全部取消
        </button>
        <span class="head-sep" />
        <button
          class="btn btn-ghost btn-sm"
          :disabled="bulkBusy || !retryable"
          :title="
            retryable
              ? `把 ${retryable} 个失败 / 已取消的任务重新放回队列（合集只重下没成的文件）`
              : '没有失败或已取消的任务'
          "
          @click="onRetryAll"
        >
          <Icon name="refresh" :size="14" /> 全部重试
        </button>
        <button class="btn btn-ghost btn-sm" :disabled="clearing || !history.length" @click="onClear">
          <Icon name="trash" :size="14" /> 清空已完成
        </button>
      </div>
    </header>

    <!-- 概况 -->
    <div class="summary card">
      <div class="sum-item">
        <span class="sum-label">进行中</span>
        <strong>{{ active.length }}</strong>
      </div>
      <div class="sum-item">
        <span class="sum-label">已完成</span>
        <strong>{{ stats.done }}</strong>
      </div>
      <div class="sum-item">
        <span class="sum-label">失败</span>
        <strong :class="{ danger: stats.failed > 0 }">{{ stats.failed }}</strong>
      </div>
      <div class="sum-item">
        <span class="sum-label">累计下载</span>
        <strong>{{ formatBytes(stats.totalBytes) }}</strong>
      </div>
      <div class="sum-live" :title="runningDetail">
        <template v-if="runningList.length">
          <span class="dot" />
          <span class="live-text">
            <template v-if="runningList.length > 1">{{ runningList.length }} 个任务下载中</template>
            <template v-else>{{ runningList[0].title }} · {{ statusText(runningList[0]) }}</template>
            <template v-if="totalSpeed">
              · <strong class="live-speed">{{ formatBytes(totalSpeed) }}/s</strong>
            </template>
            <template v-if="totalEta"> · 剩余约 {{ totalEta }}</template>
          </span>
        </template>
        <template v-else>
          <span v-if="paused.length" class="idle">已暂停 {{ paused.length }} 个任务</span>
          <span v-else class="idle">空闲</span>
        </template>
      </div>
    </div>

    <!-- 任务区：标题和概况卡固定在上面，队列再长也只滚这一块 -->
    <div ref="scroller" class="task-scroll">
      <!-- 全库校验：从设置页点「校验全部 MOD」后出现在这里。
           它不是下载任务（没有字节流、不能暂停），所以不进队列，单独一张卡。 -->
      <section v-if="verifyVisible" class="verify card">
        <div class="verify-head">
          <span class="verify-mark"><Icon name="verify" :size="16" /></span>
          <div class="verify-title">
            <h3>全库校验</h3>
            <span class="faint ellipsis">{{ verifyVisible.libraryName }}</span>
            <span
              v-if="verifyStepsNote"
              class="chip steps"
              title="这一轮只跑了这几项，其余项没有执行"
            >
              只跑了 {{ verifyStepsNote }}
            </span>
          </div>
          <span v-if="verifyWorkers > 1" class="chip ws mono" :title="`${verifyWorkers} 条线路同时校验，谁空谁取下一个`">
            {{ verifyWorkers }} 路并发
          </span>
          <span class="chip" :class="{ on: verifyRunning }">
            {{
              verifyRunning
                ? verifyVisible.cancelling
                  ? "正在停止"
                  : "校验中"
                : verifyVisible.status === "canceled"
                  ? "已取消"
                  : "已完成"
            }}
          </span>
          <span v-if="verifyVisible.total" class="verify-count mono">
            {{ verifyVisible.done }} / {{ verifyVisible.total }}
          </span>
          <div class="verify-actions">
            <button
              v-if="verifyRunning"
              class="btn btn-ghost btn-sm"
              :disabled="verifyCancelling"
              title="当前这条跑完就停"
              @click="cancelVerify"
            >
              <Icon name="x" :size="13" /> 停止
            </button>
            <button v-else class="btn btn-ghost btn-sm" title="只收起这张卡片，记录还在" @click="dismissVerify">
              <Icon name="x" :size="13" /> 收起
            </button>
          </div>
        </div>

        <div
          class="track"
          :class="{ verifying: verifyRunning, segmented: verifyLanes.length > 1 }"
        >
          <template v-if="verifyLanes.length > 1">
            <div
              v-for="lane in verifyLanes"
              :key="lane.index"
              class="chunk"
              :class="{ running: lane.state === 'busy' }"
              :title="`#${lane.index}：已处理 ${lane.done} 条${lane.current ? `，正在校验 ${lane.current}` : ''}`"
            >
              <div class="chunk-fill" :style="{ width: `${laneFill(lane)}%` }" />
            </div>
          </template>
          <div v-else class="track-fill" :style="{ width: `${verifyPercent}%` }" />
        </div>

        <div class="progress-line">
          <span class="progress-text">{{ verifyVisible.message }}</span>
          <span class="progress-num">{{ Math.round(verifyPercent) }}%</span>
        </div>

        <!-- 四条线路各自在做什么。只看一条总进度，看不出是不是真的并发在跑 -->
        <div v-if="verifyLanes.length > 1" class="verify-lanes">
          <div v-for="lane in verifyLanes" :key="lane.index" class="v-lane" :class="lane.state">
            <span class="v-lane-tag mono">#{{ lane.index }}</span>
            <span class="v-lane-name ellipsis" :title="lane.current || undefined">
              {{ lane.current || (lane.state === "done" ? "已收工" : "空闲") }}
            </span>
            <span class="v-lane-num mono">{{ lane.done }}</span>
          </div>
        </div>

        <div class="verify-stats">
          <span>成功 <strong>{{ verifyVisible.ok }}</strong></span>
          <span v-if="verifyVisible.newer">
            发现新版 <strong class="warn">{{ verifyVisible.newer }}</strong>
          </span>
          <span v-if="verifyVisible.covers">补封面 <strong>{{ verifyVisible.covers }}</strong></span>
          <span v-if="verifyVisible.invalid">
            装了不生效 <strong class="danger">{{ verifyVisible.invalid }}</strong>
          </span>
          <span v-if="verifyVisible.failed">
            失败 <strong class="danger">{{ verifyVisible.failed }}</strong>
          </span>
        </div>

        <!-- 失败明细只给前几条：这里是「哪里出问题了」的入口，不是错误日志 -->
        <ul v-if="verifyVisible.errors.length" class="verify-errors">
          <li v-for="item in verifyVisible.errors" :key="item">{{ item }}</li>
        </ul>
      </section>

      <!-- 空状态 -->
      <div v-if="!tasks.length" class="empty card">
        <span class="empty-mark"><Icon name="download" :size="24" /></span>
        <p>还没有下载任务</p>
        <span class="faint">
          在「工坊」里解析物品后点「下载到库」，任务会出现在这里
        </span>
        <button class="btn btn-primary btn-sm" @click="emit('goto', 'workshop')">
          <Icon name="workshop" :size="14" /> 去工坊
        </button>
      </div>

      <!-- 进行中 -->
      <section v-if="active.length" class="group">
        <h2 class="group-title">
          进行中<span class="faint"> · {{ active.length }}</span>
          <span v-if="paused.length" class="faint"> · {{ paused.length }} 个已暂停</span>
        </h2>
        <article
          v-for="task in activeSorted"
          :key="task.key"
          class="task card is-active"
          :class="{ 'is-paused': task.status === 'paused' }"
        >
          <div class="thumb" :style="{ '--hue': hueOf(task.title) }">
            <img v-if="task.thumb" :src="scaledThumb(task.thumb, 192)" :alt="task.title" />
            <span v-else class="thumb-fallback"><Icon name="vpk" :size="20" /></span>
            <span class="queue-no">#{{ queuePosition(task) }}</span>
          </div>

          <div class="task-body">
            <div class="task-head">
              <h3 class="task-title">{{ task.title }}</h3>
              <span
                v-if="task.cdnIp && !task.items.length"
                class="chip cdn"
                :title="egressChip(task).title"
              >
                节点 {{ task.cdnGeo ? `${task.cdnGeo} · ` : "" }}{{ task.cdnIp }}
              </span>
              <span
                v-else
                class="chip"
                :class="egressChip(task).cls"
                :title="egressChip(task).title"
              >
                {{ egressChip(task).text }}
              </span>
              <template v-if="task.items.length">
                <span class="chip group" title="合集：这几个文件合起来才算一个 MOD">
                  合集 · {{ task.items.length }} 个文件
                </span>
              </template>
              <span v-else class="chip ws">创意工坊</span>
              <span class="chip" :class="statusClass(task)">{{ statusText(task) }}</span>
              <!-- 下完之后文件被删了（MOD 库里清掉 / 手动删了）：光写「已完成」
                   会让人以为文件还在库里 -->
              <span
                v-if="task.status === 'done' && task.filesPresent === false"
                class="chip gone"
                title="这条任务下好的文件已经不在库里了（在 MOD 库里删过，或手动删了文件）"
              >
                文件已不在
              </span>
            </div>

            <div class="meta-line">
              <!-- 工坊 id 可点：合集任务开合集页，单件任务开物品自己 -->
              <button
                class="id-link mono"
                :title="`在工坊里解析 #${task.collectionId || task.workshopId}`"
                @click="openInWorkshop(task)"
              >
                #{{ task.collectionId || task.workshopId }}
              </button>
              <template v-if="task.items.length">
                <span class="dot-sep">·</span>
                <span class="mono">{{ groupSummary(task) }}</span>
              </template>
              <template v-if="task.threads">
                <span class="dot-sep">·</span>
                <span class="thread-note">{{ task.threads }} 线程</span>
              </template>
              <button
                v-if="task.items.length"
                class="items-toggle"
                :aria-expanded="openItems.includes(task.key)"
                @click="toggleItems(task.key)"
              >
                {{ openItems.includes(task.key) ? "收起文件" : "看每个文件" }}
                <Icon :name="openItems.includes(task.key) ? 'chevronLeft' : 'chevronRight'" :size="10" />
              </button>
            </div>

            <div
              class="track"
              :class="{
                indeterminate: task.status === 'resolving',
                segmented: hasChunks(task),
                queue: hasChunks(task) && downloadStrategy !== 'segmented',
                verifying: task.status === 'verifying',
              }"
            >
              <template v-if="hasChunks(task)">
                <div
                  v-for="lane in lanesOf(task)"
                  :key="lane.key"
                  class="chunk"
                  :class="lane.status"
                  :title="lane.title"
                >
                  <div class="chunk-fill" :class="lane.status" :style="{ width: `${lane.pct}%` }" />
                </div>
              </template>
              <div v-else class="track-fill" :style="{ width: `${percentOf(task)}%` }" />
            </div>

            <div class="progress-line">
              <span class="progress-text">{{ progressOf(task) }}</span>
              <!-- 速度和剩余时间并到这一行末尾：单独一行只放两三个数字，白占高度 -->
              <span v-if="speedOf(task)" class="progress-speed">
                {{ formatBytes(speedOf(task)) }}/s · 剩余 {{ eta(task) }}
              </span>
              <span v-if="task.status === 'paused'" class="progress-speed paused-note">
                进度已保留，点「开始」继续
              </span>
              <!-- 整个合集还在跑的时候，也得让人知道里头已经有一条废了，否则要等收尾才看见 -->
              <span v-if="failItemCount(task)" class="progress-speed fail-note">
                {{ failItemCount(task) }} 个文件下载失败
              </span>
              <span class="progress-num">{{ Math.round(percentOf(task)) }}%</span>
            </div>

            <!-- 合集任务的子项：哪一 Part 卡住了一眼看得出来 -->
            <Transition name="items">
            <ul v-if="task.items.length && openItems.includes(task.key)" class="group-items">
              <li
                v-for="item in task.items"
                :key="item.workshopId"
                class="gi"
                :class="itemStatus(item)"
              >
                <span class="gi-state">
                  <Icon :name="itemIcon(item)" :size="11" />
                  {{ itemStateText(itemStatus(item)) }}
                </span>
                <span class="gi-title" :title="item.title">{{ item.title }}</span>
                <!-- 出口徽标跟单件任务同一套：代理 / 直连 / 优选节点 -->
                <span
                  v-if="itemEgress(item)"
                  class="chip gi-chip"
                  :class="itemEgress(item)!.cls"
                  :title="itemEgress(item)!.title"
                >
                  {{ itemEgress(item)!.text }}
                </span>
                <span
                  class="gi-track"
                  :class="{ segmented: itemLanes(item).length }"
                  aria-hidden="true"
                >
                  <template v-if="itemLanes(item).length">
                    <span
                      v-for="lane in itemLanes(item)"
                      :key="lane.key"
                      class="gi-seg"
                      :title="lane.title"
                    >
                      <span
                        class="gi-seg-fill"
                        :class="lane.status"
                        :style="{ width: `${lane.pct}%` }"
                      />
                    </span>
                  </template>
                  <span v-else class="gi-fill" :style="{ width: `${itemPercent(item) ?? 0}%` }" />
                </span>
                <span class="gi-pct mono">
                  {{ itemPercent(item) === null ? "—" : `${Math.round(itemPercent(item)!)}%` }}
                </span>
                <span class="gi-size mono">{{ itemSizeText(item) }}</span>
                <button
                  v-if="itemCanRetry(item)"
                  class="gi-retry"
                  :title="`只重下这一个文件：${item.title}`"
                  @click.stop="retryItem(item)"
                >
                  <Icon name="refresh" :size="10" /> 重试
                </button>
                <span v-else class="gi-retry-slot" />
              </li>
            </ul>
            </Transition>
          </div>

          <div class="task-actions">
            <button
              v-if="task.status === 'paused'"
              class="btn btn-ghost btn-sm"
              title="从断点继续下载"
              @click="resume(task.key)"
            >
              <Icon name="play" :size="14" /> 开始
            </button>
            <button v-else class="btn btn-ghost btn-sm" title="暂停并保留已下载的部分" @click="pause(task.key)">
              <Icon name="pause" :size="14" /> 暂停
            </button>
            <button class="btn btn-ghost btn-sm" @click="cancel(task.key)">
              <Icon name="x" :size="14" /> 取消
            </button>
          </div>
        </article>
      </section>

      <!-- 历史 -->
      <section v-if="history.length" class="group">
        <h2 class="group-title">
          历史记录<span class="faint"> · {{ history.length }}</span>
        </h2>
        <article
          v-for="task in history"
          :key="task.key"
          class="task card hist"
          :class="task.status"
        >
          <div class="thumb" :style="{ '--hue': hueOf(task.title) }">
            <img v-if="task.thumb" :src="scaledThumb(task.thumb, 192)" :alt="task.title" />
            <span v-else class="thumb-fallback"><Icon name="vpk" :size="20" /></span>
            <span class="state-mark" :class="task.status">
              <Icon :name="task.status === 'done' ? 'check' : task.status === 'error' ? 'alert' : 'x'" :size="12" />
            </span>
          </div>

          <div class="task-body">
            <div class="task-head">
              <h3 class="task-title">{{ task.title }}</h3>
              <span
                v-if="task.cdnIp && !task.items.length"
                class="chip cdn"
                :title="egressChip(task).title"
              >
                节点 {{ task.cdnGeo ? `${task.cdnGeo} · ` : "" }}{{ task.cdnIp }}
              </span>
              <span
                v-else
                class="chip"
                :class="egressChip(task).cls"
                :title="egressChip(task).title"
              >
                {{ egressChip(task).text }}
              </span>
              <span v-if="task.items.length" class="chip group">
                合集 · {{ task.items.length }} 个文件
              </span>
              <span v-else class="chip ws">创意工坊</span>
              <span class="chip" :class="statusClass(task)">{{ statusText(task) }}</span>
              <!-- 下完之后文件被删了（MOD 库里清掉 / 手动删了）：光写「已完成」
                   会让人以为文件还在库里 -->
              <span
                v-if="task.status === 'done' && task.filesPresent === false"
                class="chip gone"
                title="这条任务下好的文件已经不在库里了（在 MOD 库里删过，或手动删了文件）"
              >
                文件已不在
              </span>
              <!-- 只有「游戏缓存」值得单独标一下（说明没走网络）；CDN 直链是默认路径，
                   每张卡都挂一个等于噪音 -->
              <span v-if="task.source === 'game-cache'" class="chip">游戏缓存</span>
            </div>

            <div class="meta-line">
              <!-- 工坊 id 放最前面并且可点：合集任务是「一个合集」，普通任务是「一个物品」，
                   都该先报出自己是哪个 id；库名和文件名跟标题重复，这里不再写 -->
              <button
                class="id-link mono"
                :title="`在工坊里解析 #${task.collectionId || task.workshopId}`"
                @click="openInWorkshop(task)"
              >
                #{{ task.collectionId || task.workshopId }}
              </button>
              <template v-if="task.items.length">
                <span class="dot-sep">·</span>
                <span class="mono">{{ groupSummary(task) }}</span>
              </template>
              <template v-if="task.finishedAt">
                <span class="dot-sep">·</span>
                <span>{{ formatRelative(task.finishedAt) }}</span>
              </template>
              <!-- 已落定的合集任务也要能摊开看：哪些下成了、哪个是补下的 -->
              <button
                v-if="task.items.length"
                class="items-toggle"
                :aria-expanded="openItems.includes(task.key)"
                @click="toggleItems(task.key)"
              >
                {{ openItems.includes(task.key) ? "收起文件" : "看每个文件" }}
                <Icon :name="openItems.includes(task.key) ? 'chevronLeft' : 'chevronRight'" :size="10" />
              </button>
            </div>

            <p v-if="task.status === 'error' && task.error" class="error-text">
              <Icon name="alert" :size="13" /> {{ task.error }}
            </p>

            <div v-if="task.status === 'done' || isPartial(task)" class="done-line">
              <!-- 行首不放图标：勾会把文字往右顶一格，跟上面那行（#id · 库 · 文件）
                   的左缘错开；「已完成」已经有绿色 chip 和缩略图角标在说了 -->
              <template v-if="isPartial(task)">
                <span>已下成的 {{ doneItemCount(task) }} 个文件已经入库</span>
              </template>
              <template v-else>
                <span v-if="task.archive" class="archive-note" :title="archiveWarning(task.archive)">
                  <Icon name="alert" :size="12" /> {{ archiveLabel(task.archive) }} 压缩包
                </span>
                <span>{{ doneMessage(task) }}</span>
                <span v-if="doneStat(task)" class="progress-stat">{{ doneStat(task) }}</span>
              </template>
              <button class="link" @click="emit('goto', 'library')">在 MOD 库查看</button>
              <button class="link" @click="openAddonsDir()">打开库目录</button>
            </div>

            <!-- 历史里的合集任务同样能摊开：8/9 那种情况得看得出缺的是哪一个 -->
            <Transition name="items">
            <ul v-if="task.items.length && openItems.includes(task.key)" class="group-items">
              <li
                v-for="item in task.items"
                :key="item.workshopId"
                class="gi"
                :class="itemStatus(item)"
              >
                <span class="gi-state">
                  <Icon :name="itemIcon(item)" :size="11" />
                  {{ itemStateText(itemStatus(item)) }}
                </span>
                <span class="gi-title" :title="item.title">{{ item.title }}</span>
                <!-- 出口徽标跟单件任务同一套：代理 / 直连 / 优选节点 -->
                <span
                  v-if="itemEgress(item)"
                  class="chip gi-chip"
                  :class="itemEgress(item)!.cls"
                  :title="itemEgress(item)!.title"
                >
                  {{ itemEgress(item)!.text }}
                </span>
                <span
                  class="gi-track"
                  :class="{ segmented: itemLanes(item).length }"
                  aria-hidden="true"
                >
                  <template v-if="itemLanes(item).length">
                    <span
                      v-for="lane in itemLanes(item)"
                      :key="lane.key"
                      class="gi-seg"
                      :title="lane.title"
                    >
                      <span
                        class="gi-seg-fill"
                        :class="lane.status"
                        :style="{ width: `${lane.pct}%` }"
                      />
                    </span>
                  </template>
                  <span v-else class="gi-fill" :style="{ width: `${itemPercent(item) ?? 0}%` }" />
                </span>
                <span class="gi-pct mono">
                  {{ itemPercent(item) === null ? "—" : `${Math.round(itemPercent(item)!)}%` }}
                </span>
                <span class="gi-size mono">{{ itemSizeText(item) }}</span>
                <button
                  v-if="itemCanRetry(item)"
                  class="gi-retry"
                  :title="`只重下这一个文件：${item.title}`"
                  @click.stop="retryItem(item)"
                >
                  <Icon name="refresh" :size="10" /> 重试
                </button>
                <span v-else class="gi-retry-slot" />
              </li>
            </ul>
            </Transition>
          </div>

          <div class="task-actions">
            <button
              class="btn btn-ghost btn-sm"
              :title="
                task.items.length
                  ? `在工坊里重新解析这个合集：${task.groupName ?? task.title}`
                  : `在工坊里重新解析这个物品：${task.title}`
              "
              @click="openInWorkshop(task)"
            >
              <Icon name="workshop" :size="14" /> 在工坊打开
            </button>
            <button
              v-if="task.status !== 'done'"
              class="btn btn-ghost btn-sm"
              :title="task.items.length ? '重下这个合集里没成的文件，已完成的不会重下' : '从头重下这条任务'"
              @click="task.items.length ? retryGroup(task) : retry(task.key)"
            >
              <Icon name="refresh" :size="14" /> 重试
            </button>
            <button class="btn btn-ghost btn-sm" @click="remove(task.key)">
              <Icon name="trash" :size="14" /> 移除
            </button>
          </div>
        </article>
      </section>
    </div>
  </section>
</template>

<style scoped>
.view {
  height: 100%;
  display: flex;
  flex-direction: column;
  /* 整页不再滚动：滚动交给下面的 .task-scroll */
  overflow: hidden;
  padding: 0;
}

/* 左右留白从 .view 挪到各块身上：滚动条得贴窗口右边，
   如果留在父级 padding 里，滚动条会跑到内容中间那道缝上 */
.head {
  padding: 22px 26px 0;
  display: flex;
  align-items: flex-start;
  justify-content: space-between;
  gap: 16px;
  margin-bottom: 16px;
  /* 窄窗口时按钮组整体换到标题下面，而不是被挤出右边界 */
  flex-wrap: wrap;
}

.head h1 {
  font-size: 21px;
  letter-spacing: 0.4px;
}

.sub {
  margin-top: 4px;
  font-size: 12px;
  color: var(--text-3);
}

.head-actions {
  display: flex;
  align-items: center;
  justify-content: flex-end;
  /* 按钮组始终排成一行：之前限了 max-width + 允许折行，加了「全部重试」之后
     就挤成两行。窄窗口时由外层 .head 把整组换到标题下面，不在组内折行。 */
  flex-wrap: nowrap;
  gap: 4px;
  flex: 0 0 auto;
}

.head-actions > * {
  flex: 0 0 auto;
}

.head-sep {
  width: 1px;
  height: 16px;
  margin: 0 5px;
  background: var(--border);
}

/* 直连 / 代理 / 优选：四档分段控件，和工具箱、库页那几个是同一种长相 */
.seg {
  display: flex;
  flex: 0 0 auto;
  gap: 3px;
  padding: 3px;
  border-radius: 8px;
  background: var(--fill);
  border: 1px solid var(--border);
  position: relative;
  --slide-thumb-radius: 6px;
}

.seg-btn {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  flex: 0 0 auto;
  height: 26px;
  padding: 0 10px;
  border-radius: 6px;
  font-size: 11.5px;
  color: var(--text-3);
  white-space: nowrap;
  position: relative;
  z-index: 1;
  /* 选中态变色跟着滑块走：瞬间跳红会显得比滑块快半步 */
  transition: color 0.16s ease;
}

.seg-btn:hover:not(.active):not(:disabled) {
  color: var(--text);
  background: var(--hover);
}

.seg-btn.active {
  color: var(--accent-text);
}

.seg-btn:disabled {
  opacity: 0.45;
  cursor: default;
}

/*
 * 切换出口要写一次配置，这几十毫秒里按钮是 disabled（防连点）。
 *
 * 这里**不能再叠一层压暗**：原来 .seg.busy 是 opacity .7，乘上 :disabled 的 .45
 * 只剩 0.315——点一下整排先暗下去、请求回来再亮回来，就是一次闪烁；
 * 而且它正好盖住滑块换位置的那 240ms，看着更乱。
 * 忙碌提示交给鼠标指针（progress）就够，防连点本来就由 disabled 保证。
 */
.seg.busy {
  cursor: progress;
}

.seg.busy .seg-btn:disabled {
  opacity: 1;
  cursor: progress;
}

/* 「全部取消」是危险操作：平时低调，悬停/可用时给一点红 */
.btn.is-danger:not(:disabled) {
  color: var(--danger-text);
}

.btn.is-danger:not(:disabled):hover {
  background: var(--danger-soft);
  color: var(--danger-text);
}

/* ---------- 概况 ---------- */

.summary {
  display: flex;
  align-items: center;
  gap: 26px;
  padding: 12px 16px;
  margin: 0 26px 18px;
}

/*
 * 任务列表自己的滚动区。
 * min-height: 0 是必须的：flex 子项默认 min-height: auto，不加这行内容会把
 * 容器撑到内容高度，滚动的又变回整页。
 */
.task-scroll {
  flex: 1;
  min-height: 0;
  overflow-y: auto;
  scrollbar-gutter: stable;
  /* 右内边距减掉滚动条那条缝（--sb-gutter 由脚本量出），卡片右缘才和上面的汇总卡对齐 */
  padding: 0 max(0px, calc(26px - var(--sb-gutter, 0px))) 30px 26px;
}

/*
 * 数字列按内容宽度站定，不跟着容器一起收。
 * flex 子项默认可收缩，`min-width: 62px` 又比「77.1 MB」窄一点，
 * 于是「累计下载」在空格处折成「77.1 / MB」两行，整条概况卡被撑高。
 * 该收的是右边那句实时信息——它本来就有省略号。
 */
.sum-item {
  display: flex;
  flex-direction: column;
  gap: 2px;
  min-width: 62px;
  flex: 0 0 auto;
}

.sum-label {
  font-size: 10.5px;
  color: var(--text-3);
  letter-spacing: 0.4px;
  white-space: nowrap;
}

.sum-item strong {
  font-size: 17px;
  font-weight: 700;
  white-space: nowrap;
}

.sum-item strong.danger {
  color: var(--danger-text);
}

.sum-live {
  margin-left: auto;
  display: flex;
  align-items: center;
  gap: 7px;
  font-size: 11.5px;
  color: var(--text-2);
  min-width: 0;
}

.live-text {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  max-width: 380px;
}

/* 合计速度是这一栏的重点，给个正常字色压过周围的灰字 */
.live-speed {
  color: var(--text);
  font-weight: 600;
}

.dot {
  width: 7px;
  height: 7px;
  border-radius: 50%;
  background: var(--ok);
  box-shadow: 0 0 0 3px var(--ok-soft);
  animation: breathe 1.5s ease-in-out infinite;
  flex: 0 0 auto;
}

@keyframes breathe {
  0%,
  100% {
    opacity: 1;
  }
  50% {
    opacity: 0.35;
  }
}

.idle {
  color: var(--text-3);
}

/* ---------- 空状态 ---------- */

.empty {
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  gap: 8px;
  min-height: 300px;
  padding: 30px;
  text-align: center;
}

.empty-mark {
  width: 46px;
  height: 46px;
  border-radius: 13px;
  display: grid;
  place-items: center;
  color: var(--accent-text);
  background: var(--accent-soft);
  border: 1px solid var(--accent-line);
  margin-bottom: 4px;
}

.empty p {
  font-size: 14px;
  font-weight: 600;
}

.empty .btn {
  margin-top: 8px;
}

/* ---------- 任务 ---------- */

.group + .group {
  margin-top: 22px;
}

.group-title {
  font-size: 12.5px;
  font-weight: 600;
  color: var(--text-2);
  margin-bottom: 9px;
  letter-spacing: 0.3px;
}

.task {
  display: flex;
  align-items: center;
  gap: 14px;
  padding: 13px 15px;
  margin-bottom: 9px;
}

.task.is-active {
  border-color: var(--accent-line);
  box-shadow: var(--accent-ring) 0 0 0 3px;
}

/* 暂停的任务不再「活着」，去掉强调光晕，换成虚线边 */
.task.is-active.is-paused {
  border-style: dashed;
  border-color: var(--warn-line);
  box-shadow: none;
}

.thumb {
  position: relative;
  flex: 0 0 auto;
  /* 贴着卡片上沿，和标题同一行起头。
     合集任务展开文件列表后卡片能长到 300px 高，跟着 .task 的 align-items:center
     居中，封面就会漂到卡片腰上，看着像一块脱队的东西。 */
  align-self: flex-start;
  width: 64px;
  height: 64px;
  border-radius: 9px;
  overflow: hidden;
  background: linear-gradient(
    140deg,
    hsl(var(--hue, 210) 42% 62% / 0.28),
    hsl(calc(var(--hue, 210) + 40) 38% 52% / 0.16)
  );
  border: 1px solid var(--border);
  display: grid;
  place-items: center;
}

.thumb img {
  width: 100%;
  height: 100%;
  object-fit: cover;
}

.thumb-fallback {
  color: var(--text-3);
  opacity: 0.75;
}

.queue-no {
  position: absolute;
  left: 4px;
  bottom: 4px;
  font-size: 9.5px;
  font-weight: 700;
  color: #fff;
  background: rgba(18, 22, 30, 0.6);
  padding: 1px 5px;
  border-radius: 4px;
}

.state-mark {
  position: absolute;
  right: 4px;
  bottom: 4px;
  width: 18px;
  height: 18px;
  border-radius: 50%;
  display: grid;
  place-items: center;
  color: #fff;
  background: var(--text-3);
}

.state-mark.done {
  background: var(--ok);
}

.state-mark.error {
  background: var(--danger);
}

.task-body {
  flex: 1;
  min-width: 0;
}

.task-head {
  display: flex;
  align-items: center;
  gap: 7px;
  /* 窄窗口下宁可整枚徽标换到下一行，也别让它们各自缩成一列竖排字
     （「直」「连」上下摞着那种），那比多一行难看得多 */
  flex-wrap: wrap;
  row-gap: 4px;
  min-width: 0;
}

.task-head > .chip {
  flex: 0 0 auto;
}

.task-title {
  font-size: 13.5px;
  font-weight: 600;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  max-width: 46%;
}

.chip.ws {
  color: var(--info-text);
  background: var(--info-soft);
  border: 1px solid var(--info-line);
  font-size: 9.5px;
  letter-spacing: 0.6px;
  padding: 1px 6px;
}

/* 合集任务：一条任务代表好几个文件，用强调色标出来，
   否则用户会以为「下载列表里少了几条」 */
.chip.group {
  color: var(--accent);
  background: var(--accent-soft);
  border: 1px solid var(--accent-line);
  font-size: 9.5px;
  letter-spacing: 0.2px;
  padding: 1px 6px;
}

/* 展开子项的小按钮：贴在 meta 行末尾，不抢视线 */
.items-toggle {
  margin-left: auto;
  display: inline-flex;
  align-items: center;
  gap: 2px;
  padding: 1px 5px;
  border: 1px solid var(--border);
  border-radius: 5px;
  background: transparent;
  color: var(--text-3);
  font-size: 10.5px;
  cursor: pointer;
}

.items-toggle:hover {
  color: var(--text);
  border-color: var(--border-strong);
  background: var(--hover);
}

/* 合集的子项列表：一行一个文件。状态、进度、体积各占一列，行尾才放操作按钮 ——
   光靠一句文字说「排队 / 失败」，扫九行看不出谁在动、谁掉队了 */
.group-items {
  list-style: none;
  margin: 7px 0 0;
  padding: 4px;
  display: flex;
  flex-direction: column;
  gap: 1px;
  border-radius: var(--radius-sm);
  background: var(--fill-soft);
  border: 1px solid var(--border);
  max-height: 210px;
  overflow-y: auto;
}

/* 「收起文件 / 看每个文件」的过渡：高度撑开 + 淡入，别整块突然蹦出来。
   列表本身限高 210px，所以 max-height 从 0 到 210 就够用，不用 JS 量高度。 */
.items-enter-active,
.items-leave-active {
  transition:
    max-height 0.22s cubic-bezier(0.4, 0, 0.2, 1),
    margin-top 0.22s ease,
    padding 0.22s ease,
    opacity 0.18s ease,
    transform 0.22s ease;
  overflow: hidden;
}

.items-enter-from,
.items-leave-to {
  max-height: 0 !important;
  margin-top: 0;
  padding-top: 0;
  padding-bottom: 0;
  opacity: 0;
  transform: translateY(-4px);
}

@media (prefers-reduced-motion: reduce) {
  .items-enter-active,
  .items-leave-active {
    transition-duration: 0.01ms;
  }
}

.gi {
  /* flex 列里的行默认允许收缩：16 个子任务塞进 210px 的框时会被压成十几像素，
     看着就是「全挤在一起」。固定按内容高，超出的部分交给列表滚。 */
  flex: 0 0 auto;
  display: flex;
  align-items: center;
  gap: 8px;
  min-height: 24px;
  padding: 0 6px;
  border-radius: 5px;
  font-size: 11px;
  color: var(--text-2);
}

.gi:hover {
  background: var(--hover);
}

/* 状态列：图标 + 两个字，固定宽度让九行的标题左缘对齐 */
.gi-state {
  flex: none;
  display: inline-flex;
  align-items: center;
  gap: 4px;
  width: 58px;
  font-size: 10px;
  color: var(--text-3);
}

.gi.done .gi-state {
  color: var(--ok-text);
}

.gi.error .gi-state {
  color: var(--danger-text);
}

.gi.downloading .gi-state,
.gi.copying .gi-state,
.gi.resolving .gi-state,
.gi.verifying .gi-state {
  color: var(--accent-text);
}

/* 正在下载的那一行给整行一层极淡的底色，眼睛先找到它 */
.gi.downloading,
.gi.copying,
.gi.verifying {
  background: var(--accent-soft);
}

.gi.error {
  background: var(--danger-soft);
}

.gi-title {
  flex: 1;
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.gi.error .gi-title {
  color: var(--danger-text);
}

/* 子项行里的出口徽标：跟任务卡上那套同形同色，只把尺寸收小一圈——
   24px 的行高塞不下 22px 的标准 chip，会把标题挤成省略号 */
.gi-chip {
  flex: none;
  height: 15px;
  padding: 0 5px;
  gap: 0;
  font-size: 9px;
  letter-spacing: 0.3px;
}

/* 细进度条：只做「大概走到哪」的提示，精确数字在旁边 */
.gi-track {
  flex: none;
  width: 84px;
  height: 4px;
  border-radius: 999px;
  background: var(--fill);
  overflow: hidden;
}

.gi-fill {
  display: block;
  height: 100%;
  border-radius: 999px;
  background: var(--text-3);
  transition: width 0.3s ease;
}

/* 子项的分块条：和上面的大条同一套观感，只是窄——不留缝，一格接一格 */
.gi-track.segmented {
  display: flex;
  gap: 0;
}

.gi-seg {
  flex: 1 1 0;
  min-width: 2px;
  height: 100%;
  overflow: hidden;
}

.gi-seg-fill {
  display: block;
  height: 100%;
  background: var(--text-3);
  transition: width 0.3s ease;
}

.gi-seg-fill.done {
  background: var(--ok);
  opacity: 0.5;
}

.gi-seg-fill.running {
  background: var(--accent-grad);
}

.gi-seg-fill.waiting {
  opacity: 0.28;
}

.gi-seg-fill.retrying {
  background: var(--warn);
}

/* 下完的那几条压淡一半：九行满格绿条会连成一片「绿色矩阵」，把注意力从
   真正在动的那行抢走。状态列已经说了「完成」，条只是结构性的存在 */
.gi.done .gi-fill {
  background: var(--ok);
  opacity: 0.5;
}

.gi.downloading .gi-fill,
.gi.copying .gi-fill,
.gi.verifying .gi-fill {
  background: var(--accent);
}

.gi-pct {
  flex: none;
  width: 30px;
  font-size: 10px;
  color: var(--text-3);
  text-align: right;
  font-variant-numeric: tabular-nums;
}

.gi-size {
  flex: none;
  font-size: 10px;
  color: var(--text-3);
  /* 「已下 / 总」比单个数字长，给个下限 + 右对齐，各行的这一列才不会左右跳 */
  min-width: 96px;
  text-align: right;
  font-variant-numeric: tabular-nums;
}

/* 行尾重试：只有失败/取消的行有，其余留等宽占位，保证所有行的右缘是一条线 */
.gi-retry,
.gi-retry-slot {
  flex: none;
  width: 48px;
}

.gi-retry {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  gap: 3px;
  height: 18px;
  border-radius: 4px;
  border: 1px solid var(--danger-line);
  background: transparent;
  color: var(--danger-text);
  font-size: 10px;
}

.gi-retry:hover {
  background: var(--danger-soft);
}

/* 走代理下载的标记。虚线边框 + 品牌色，和实线的状态标签区分开：
   它说的是「流量从哪出去的」，不是任务成功还是失败。 */
.chip.cdn {
  color: var(--ok-text);
  background: var(--ok-soft);
  border: 1px solid var(--ok-line);
  font-size: 9.5px;
  letter-spacing: 0.4px;
  padding: 1px 6px;
}

.chip.proxy {
  color: var(--accent-text);
  background: var(--accent-soft);
  border: 1px dashed var(--accent-line);
  font-size: 9.5px;
  letter-spacing: 0.4px;
  padding: 1px 6px;
  cursor: help;
}

/* 不走代理：同一位置同一形状，只把颜色收灰——它和「代理」是同一件事的两种取值 */
.chip.direct {
  color: var(--text-3);
  background: var(--fill-soft);
  border: 1px dashed var(--border-strong);
  font-size: 9.5px;
  letter-spacing: 0.4px;
  padding: 1px 6px;
  cursor: help;
}

.chip.done {
  color: var(--ok-text);
  background: var(--ok-soft);
  border-color: var(--ok-line);
}

.chip.error {
  color: var(--danger-text);
  background: var(--danger-soft);
  border-color: var(--danger-line);
}

/* 部分失败：8/9 下成的那种。用警告色而不是失败红 —— 一大半已经落在库里了，
   跟「一个都没下成」用同一个颜色会让人以为整个合集白干 */
.chip.partial {
  color: var(--warn-text);
  background: var(--warn-soft);
  border-color: var(--warn-line);
}

/* 文件已经不在库里：用告警色，但比「失败」轻——这不是下载出错，是后来被删了 */
.chip.gone {
  color: var(--warn-text);
  background: var(--warn-soft);
  border-color: var(--warn-line);
  cursor: help;
}

.chip.canceled {
  color: var(--text-3);
}

.chip.paused {
  color: var(--warn-text);
  background: var(--warn-soft);
  border-color: var(--warn-line);
}

/* 校验是个很快的阶段，用信息色，别和「下载中」抢注意力 */
.chip.verifying {
  color: var(--info-text);
  background: var(--info-soft);
  border-color: var(--info-line);
}

.meta-line {
  display: flex;
  align-items: center;
  gap: 6px;
  margin-top: 3px;
  font-size: 11px;
  color: var(--text-3);
  overflow: hidden;
  white-space: nowrap;
}

/* 工坊 id：做成一颗小药丸，一眼看出是「可点的编号」而不是普通文字；
   点一下去解析页。颜色跟着主题的主色走（换肤时自动跟着变）。 */
.id-link {
  flex: none;
  padding: 1px 7px;
  border: 1px solid var(--accent-line);
  border-radius: 6px;
  background: var(--accent-soft);
  font: inherit;
  font-size: 11px;
  color: var(--accent-text);
  cursor: pointer;
  transition:
    color 0.12s ease,
    border-color 0.12s ease;
}

.id-link:hover {
  border-color: var(--accent-text);
  color: var(--accent-text);
}

.id-link:active {
  opacity: 0.75;
}

.dot-sep {
  opacity: 0.5;
}

.track {
  position: relative;
  height: 6px;
  border-radius: 999px;
  background: var(--fill);
  overflow: hidden;
  margin: 9px 0 5px;
}

.track-fill {
  height: 100%;
  border-radius: 999px;
  background: var(--accent-grad);
  transition: width 0.35s ease;
}

.track.indeterminate .track-fill {
  width: 34% !important;
  animation: slide 1.1s ease-in-out infinite;
}

/* 校验读的是本地盘，进度含义和下载不一样：换个信息色，一眼能分出
   「还在从网上拉」和「已经下完、正在核对」两种等待 */
.track.verifying .track-fill {
  background: var(--info-text);
}

/* ---------- 全库校验卡片 ---------- */
/* 和下载任务共用进度条和时间轴那套写法，但它是「按条数」推进的，
   没有缩略图、没有分块、不能暂停，所以不套 .task 的横向布局。 */
.verify {
  padding: 13px 16px 12px;
  margin-bottom: 16px;
}

.verify-head {
  display: flex;
  align-items: center;
  gap: 9px;
  min-width: 0;
}

.verify-mark {
  display: flex;
  color: var(--accent-text);
}

.verify-title {
  display: flex;
  align-items: baseline;
  gap: 8px;
  min-width: 0;
}

.verify-title h3 {
  font-size: 13.5px;
  font-weight: 600;
  white-space: nowrap;
}

.verify-count {
  margin-left: auto;
  font-size: 12px;
  color: var(--text-3);
  white-space: nowrap;
}

.verify-actions {
  display: flex;
  gap: 6px;
  margin-left: 2px;
}

.verify-stats {
  display: flex;
  gap: 14px;
  margin-top: 7px;
  font-size: 11.5px;
  color: var(--text-3);
}

.verify-stats strong {
  color: var(--text-2);
  font-weight: 600;
}

.verify-stats strong.warn {
  color: var(--warn-text);
}

.verify-stats strong.danger {
  color: var(--danger-text);
}

/* 四路并发的线路明细：两列铺开，窄窗也不会把卡片撑高成一长条 */
.verify-lanes {
  display: grid;
  grid-template-columns: repeat(2, minmax(0, 1fr));
  gap: 4px 10px;
  margin-top: 8px;
}

.v-lane {
  display: flex;
  align-items: center;
  gap: 6px;
  min-width: 0;
  height: 20px;
  padding: 0 7px;
  border-radius: var(--radius-sm);
  background: var(--fill);
  color: var(--text-3);
  font-size: 11px;
}

.v-lane.busy {
  color: var(--text-2);
  background: var(--info-soft);
}

.v-lane.stopping {
  color: var(--warn-text);
}

.v-lane-tag {
  flex: none;
  color: var(--info-text);
  font-size: 10px;
  font-weight: 600;
}

/* 本组件是 scoped 样式，之前在标题/线路名上挂了 ellipsis 却没有定义，
   长 MOD 名就折成两行、把 20px 高的线路条撑乱。这里补上，统一单行省略。 */
.ellipsis {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  min-width: 0;
}

.v-lane-name {
  flex: 1 1 auto;
  min-width: 0;
}

.v-lane-num {
  flex: none;
  font-size: 10.5px;
  color: var(--text-3);
}

.verify-errors {
  margin-top: 8px;
  padding: 8px 10px;
  max-height: 110px;
  overflow: auto;
  border-radius: var(--radius-sm);
  background: var(--danger-soft);
  color: var(--danger-text);
  font-size: 11.5px;
  line-height: 1.6;
}

.verify-errors li {
  list-style: none;
  word-break: break-word;
}

/* ---------- 多线程分段进度条 ----------
   一条进度条按线程数平分成 N 段，每段只填自己那一路的完成比例。
   段与段之间不留缝：整条底槽是连续的，各段只负责自己那截的填充，
   圆角交给外层裁切，否则 4 段并排会切出 8 个半圆缺口，看着像断成几节。
   小块队列也一样——1px 的缝在浅色底槽上就是一串白道，远看像进度条被打断了；
   「这一块下完了」靠的是填充色变绿、下一块开始冒头，不靠缝。 */
.track.segmented {
  display: flex;
  gap: 0;
  background: var(--fill);
  overflow: hidden;
}
.chunk {
  flex: 1 1 0;
  min-width: 3px;
  height: 100%;
  background: transparent;
  overflow: hidden;
}
.chunk-fill {
  height: 100%;
  background: var(--accent-grad);
  transition: width 0.25s ease;
}
.chunk.running .chunk-fill {
  animation: chunk-pulse 1.4s ease-in-out infinite;
}
.chunk-fill.done {
  background: var(--ok);
}
.chunk-fill.retrying {
  background: var(--warn);
}
.chunk-fill.waiting {
  opacity: 0.28;
}
/* 全库校验的四段用信息色，跟「正在从网上拉」的分段条一眼分得开 */
.track.segmented.verifying .chunk-fill {
  background: var(--info-text);
}
@keyframes chunk-pulse {
  0%,
  100% {
    filter: brightness(1);
  }
  50% {
    filter: brightness(1.18);
  }
}

.thread-note {
  color: var(--accent-text);
}

@keyframes slide {
  0% {
    transform: translateX(-100%);
  }
  100% {
    transform: translateX(320%);
  }
}

.progress-line {
  display: flex;
  align-items: center;
  gap: 10px;
  font-size: 11px;
  color: var(--text-2);
}

.archive-note {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  flex: none;
  padding: 1px 7px;
  border-radius: 999px;
  border: 1px solid var(--danger-line);
  background: var(--danger-soft);
  color: var(--danger-text);
  font-size: 10.5px;
  font-weight: 600;
  cursor: help;
}

.progress-stat {
  flex: none;
  font-size: 10.5px;
  color: var(--text-3);
  font-variant-numeric: tabular-nums;
  white-space: nowrap;
}

/* 消息吃剩余宽度，速度和百分比靠右，窄窗时消息先省略 */
.progress-text {
  flex: 1 1 auto;
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.progress-speed {
  flex: 0 0 auto;
  color: var(--text-3);
  font-variant-numeric: tabular-nums;
}

.progress-num {
  flex: 0 0 auto;
  font-variant-numeric: tabular-nums;
  font-weight: 600;
  color: var(--accent-text);
}

.paused-note {
  color: var(--warn-text);
}

.fail-note {
  color: var(--danger-text);
}

.task-actions {
  display: flex;
  flex-direction: column;
  gap: 6px;
  flex: 0 0 auto;
  /* 钉在卡片右上角，不跟着卡片高度居中：展开文件列表、进度条出现或换行时，
     这两个按钮会一直上下漂，点了几次都点不中 */
  align-self: flex-start;
}

/* 历史卡（已取消 / 已完成 / 出错）最多三个按钮（在工坊打开 / 重试 / 移除），
   和「进行中」那两枚一样**竖排贴在右上角** —— 两个区块的按钮位置要一致，
   不然看着像两套卡片。
   曾经试过两种一行摆法，都被否了：横排挤在标题行右边，窄窗下要多占约 160px，
   把标题行的徽标压成竖排字（「直」「连」上下摞着）；让它独占一行贴右下角，
   按钮又跑到卡片底部，和上面对不齐。

   竖排的代价：3 枚按钮纵排比「封面 + 两行字」高，卡片被撑到 130px 左右。
   这时 `.task` 的 `align-items: center` 会把整块文字按卡片高度居中 ——
   标题就掉到「重试」那一行去了。所以历史卡整体改成上对齐：
   标题行跟第一枚按钮「在工坊打开」同起一行，下面一行行往下排。 */
.task.hist {
  align-items: flex-start;
}

.task.hist .task-actions {
  gap: 4px;
}

/* 历史卡里「看每个文件」跟着元信息走，不顶到最右边。
   这张卡只有两行字，按钮一收，`margin-left: auto` 就把它推到卡片右半截，
   中间空出一大片，还正好落在操作按钮旁边——看着像第四枚按钮悬在卡片中间。
   跟在一行字后面（留 8px）就自然多了。 */
.task.hist .items-toggle {
  margin-left: 8px;
  /* 元信息那行是 nowrap + overflow:hidden，按钮别参与收缩，否则长标题下会被压没 */
  flex: 0 0 auto;
}

.error-text {
  display: flex;
  /* 图标和一行字的视觉中线对不上：文字 line-height 1.5（≈17px），13px 的图标
     顶到盒子上沿会显得偏高，居中对齐最省事，多行时图标落在中间也不难看 */
  align-items: center;
  gap: 5px;
  margin-top: 7px;
  font-size: 11.5px;
  color: var(--danger-text);
  background: var(--danger-soft);
  border: 1px solid var(--danger-line);
  border-radius: var(--radius-sm);
  padding: 7px 9px;
  line-height: 1.5;
}

.done-line {
  display: flex;
  align-items: center;
  gap: 7px;
  margin-top: 6px;
  font-size: 11.5px;
  color: var(--ok-text);
}

.done-line .link {
  color: var(--accent-text);
}
</style>
