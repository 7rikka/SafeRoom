import { computed, ref } from "vue";

import { api, toMessage } from "@/api";
import type { NetKind, NetStats } from "@/types";
import { formatBytes } from "@/utils";

/** 分类的中文名。顺序跟后端 `NetKind::ALL` 一致，展示时按流量大小再排。 */
const KIND_LABEL: Record<NetKind, string> = {
  download: "MOD 下载",
  workshop: "工坊解析",
  image: "图片",
  update: "更新检查",
  probe: "测速探测",
  servers: "服务器列表",
  other: "其它",
};

/** 分类的短说明，鼠标悬停时显示 */
const KIND_HINT: Record<NetKind, string> = {
  download: "MOD 本体从 Steam CDN 下载的字节",
  workshop: "工坊接口与页面：详情、搜索、作者、合集",
  image: "封面、截图、简介里的外链图",
  update: "检查新版本、下载安装包",
  probe: "CDN 节点测速、DoH 查询、连通性探测",
  servers: "服务器列表与详情",
  other: "没归到上面几类的请求",
};

export type NetRange = "session" | "today" | "total";

const RANGE_LABEL: Record<NetRange, string> = {
  session: "本次运行",
  today: "今天",
  total: "累计",
};

const stats = ref<NetStats | null>(null);
const range = ref<NetRange>("session");
const error = ref<string | null>(null);
/** 轮询间隔。统计只是给人看的，2 秒一次足够，也不会有可感开销 */
const POLL_MS = 2000;

let timer: number | null = null;
let refs = 0;

async function refresh() {
  try {
    stats.value = await api.netStats();
    error.value = null;
  } catch (err) {
    error.value = toMessage(err);
  }
}

/** 打开轮询。引用计数：设置页可能被重复挂载（路由缓存），别起两个定时器。 */
function start() {
  refs += 1;
  if (timer !== null) return;
  void refresh();
  timer = window.setInterval(() => void refresh(), POLL_MS);
}

function stop() {
  refs = Math.max(0, refs - 1);
  if (refs > 0 || timer === null) return;
  window.clearInterval(timer);
  timer = null;
}

/** 清零。后端会把会话 / 今日 / 累计一起清掉。 */
async function reset() {
  try {
    await api.netStatsReset();
    await refresh();
  } catch (err) {
    error.value = toMessage(err);
  }
}

const rows = computed(() => (stats.value ? stats.value[range.value] : []));

const totalBytes = computed(() => rows.value.reduce((sum, row) => sum + row.bytes, 0));
const totalRequests = computed(() => rows.value.reduce((sum, row) => sum + row.requests, 0));

/** 有流量的分类，按字节从多到少；0 字节的留在原位但排后面 */
const items = computed(() => {
  const total = totalBytes.value;
  return rows.value
    .map((row) => ({
      kind: row.kind,
      label: KIND_LABEL[row.kind],
      hint: KIND_HINT[row.kind],
      bytes: row.bytes,
      text: formatBytes(row.bytes),
      requests: row.requests,
      percent: total > 0 ? (row.bytes / total) * 100 : 0,
    }))
    .sort((a, b) => b.bytes - a.bytes || a.kind.localeCompare(b.kind));
});

export function useNetStats() {
  return {
    stats,
    range,
    rangeLabel: RANGE_LABEL,
    error,
    items,
    totalBytes,
    totalRequests,
    totalText: computed(() => formatBytes(totalBytes.value)),
    start,
    stop,
    refresh,
    reset,
  };
}
