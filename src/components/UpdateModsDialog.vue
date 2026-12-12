<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref } from "vue";
import Icon from "./Icon.vue";
import { formatBytes, formatDate } from "@/utils";
import type { ModUpdate } from "@/types";

/**
 * 「检查更新」结果。
 *
 * 判据是工坊的 `time_updated` 比本地记的基线新——列表里把两侧时间都列出来，
 * 用户自己也能判断；只写「有新版」而不给依据，出问题时没人知道该信谁。
 *
 * 更新时旧版会改名留档（`<id>_v1.vpk`），所以这里明确写出来，免得用户以为
 * 旧文件被删了。
 */
const props = defineProps<{
  rows: ModUpdate[];
  /** 正在提交更新的文件名（按钮转圈用） */
  busy: string[];
  /** 正在「重新检测」：这一轮行数据还是旧的，按钮要挡住重复点 */
  checking?: boolean;
  /** 重新检测的进度（工坊接口逐个查），显示在按钮上 */
  progress?: { done: number; total: number } | null;
  libraryName: string;
  /** 这轮查的范围说明（「选中的 12 个 MOD」/「整个库」），没有就不显示 */
  scopeNote?: string;
}>();

const emit = defineEmits<{
  (e: "close"): void;
  (e: "update", row: ModUpdate): void;
  (e: "recheck"): void;
}>();

const newerRows = computed(() => props.rows.filter((r) => r.newer));
const failedRows = computed(() => props.rows.filter((r) => r.error));
const okRows = computed(() => props.rows.filter((r) => !r.error));

/** 重新检测的按钮文案：带上 3/12 的进度，否则整库重查那半分钟看不出在走 */
const recheckLabel = computed(() => {
  if (!props.checking) return "重新检测";
  const p = props.progress;
  return p && p.total > 0 ? `检测中… ${p.done}/${p.total}` : "检测中…";
});

/** 旧版只显示文件名：整条路径在 `title` 里，挤在一行里会把「另有 N 份」撑爆 */
function shortName(file: string): string {
  const parts = file.split(/[\\/]/);
  return parts[parts.length - 1] || file;
}

const updating = ref(false);

// 和别的对话框保持同一手感：Esc 关闭。更新进行中不响应——中途把进度关掉
// 只会让人以为任务被取消了，而任务其实还在跑。
function onKey(e: KeyboardEvent) {
  if (e.key === "Escape" && !updating.value && !props.checking) emit("close");
}
onMounted(() => window.addEventListener("keydown", onKey));
onUnmounted(() => window.removeEventListener("keydown", onKey));

function updateAll() {
  updating.value = true;
  try {
    for (const row of newerRows.value) emit("update", row);
  } finally {
    updating.value = false;
  }
}
</script>

<template>
  <div class="mask" @click.self="emit('close')">
    <div class="dlg card" role="dialog" aria-modal="true" aria-label="MOD 更新检查结果">
      <header class="dlg-head">
        <div>
          <h3>检查更新</h3>
          <p class="sub faint">
            库：{{ libraryName }}<template v-if="scopeNote"> · {{ scopeNote }}</template> ·
            共 {{ rows.length }} 个工坊 MOD<template v-if="failedRows.length">
              （{{ failedRows.length }} 个没查到）
            </template>
          </p>
        </div>
        <button class="x" title="关闭" @click="emit('close')"><Icon name="x" :size="14" /></button>
      </header>

      <div class="sum">
        <!-- 重新检测期间下面这些结论都是上一轮的，先说一句「正在检测」，
             别让它和「都已是最新」挤在一起自相矛盾 -->
        <span v-if="checking" class="pill">正在重新检测…</span>
        <template v-else>
          <span v-if="newerRows.length" class="pill new">
            {{ newerRows.length }} 个有新版
          </span>
          <!--
            全都查失败时不能说「都已是最新」：那是把「没问到」当成「问到了、没新版」，
            和右边「4 个查询失败」自相矛盾，用户会以为更新检查没问题。
          -->
          <span v-else-if="!okRows.length" class="pill bad">全部查询失败</span>
          <span v-else class="pill ok">都已是最新</span>
          <span v-if="failedRows.length" class="pill bad">{{ failedRows.length }} 个查询失败</span>
          <button v-if="newerRows.length" class="btn btn-primary btn-sm" :disabled="updating" @click="updateAll">
            <Icon name="download" :size="13" />
            全部更新
          </button>
        </template>
      </div>

      <ul class="list">
        <li v-for="row in rows" :key="row.file" class="row" :class="{ fresh: row.newer, bad: row.error }">
          <div class="main">
            <span class="title" :title="row.title">{{ row.title }}</span>
            <span class="file mono" :title="row.file">{{ row.file }}</span>
            <!--
              同一工坊物品的多份文件只出一行：这里把「还有几份旧版」说明白，
              否则用户会以为旧版被跳过了（它们确实不单独更新，跟着这一行走）。
            -->
            <span v-if="row.siblings.length" class="siblings" :title="row.siblings.join('\n')">
              另有 {{ row.siblings.length }} 份旧版（{{ row.siblings.map(shortName).join("、") }}）
            </span>
          </div>

          <div class="dates">
            <span class="dlabel">工坊更新</span>
            <span class="mono">{{ row.remoteUpdated ? formatDate(row.remoteUpdated) : "—" }}</span>
            <span v-if="row.knownUpdated" class="was">
              本地记录的上一版：{{ formatDate(row.knownUpdated) }}
            </span>
            <span v-else class="was">第一次检查，这一轮只记基线</span>
          </div>

          <div class="ver">
            <span v-if="row.localVersion" class="mono">v{{ row.localVersion }}</span>
            <span v-else class="faint">—</span>
            <span v-if="row.remoteSize" class="faint size">{{ formatBytes(row.remoteSize) }}</span>
          </div>

          <div class="state">
            <span v-if="row.error" class="tag bad" :title="row.error">检查失败</span>
            <span v-else-if="row.newer" class="tag new">有新版</span>
            <span v-else class="tag ok">最新</span>
          </div>

          <div class="act">
            <button
              v-if="row.newer"
              class="btn btn-sm"
              :disabled="busy.includes(row.file)"
              :title="`下载新版，旧版会改名成 ${row.workshopId}_v1.vpk 留在库里`"
              @click="emit('update', row)"
            >
              {{ busy.includes(row.file) ? "提交中…" : "更新" }}
            </button>
          </div>
        </li>
        <li v-if="!rows.length" class="empty">库里没有工坊来源的 MOD，没什么可比的。</li>
      </ul>

      <footer class="dlg-foot">
        <span class="faint hint">
          更新会在下载页跑，旧版保留为 <code class="mono">&lt;id&gt;_vN.vpk</code> 并默认禁用
        </span>
        <div class="foot-actions">
          <button class="btn btn-sm" :disabled="checking" @click="emit('recheck')">
            {{ recheckLabel }}
          </button>
          <button class="btn btn-sm" @click="emit('close')">关闭</button>
        </div>
      </footer>
    </div>
  </div>
</template>

<style scoped>
.mask {
  position: fixed;
  inset: 0;
  background: rgba(0, 0, 0, 0.42);
  display: grid;
  place-items: center;
  z-index: 60;
  padding: 24px;
}

.dlg {
  width: min(860px, 100%);
  max-height: min(76vh, 720px);
  display: flex;
  flex-direction: column;
  overflow: hidden;
  background: var(--panel);
  border: 1px solid var(--border);
  border-radius: 12px;
  box-shadow: 0 18px 50px rgba(0, 0, 0, 0.28);
}

.dlg-head {
  display: flex;
  align-items: flex-start;
  justify-content: space-between;
  gap: 12px;
  padding: 14px 16px 10px;
}

.dlg-head h3 {
  margin: 0;
  font-size: 15px;
  font-weight: 650;
}

.sub {
  margin: 2px 0 0;
  font-size: 11.5px;
}

.x {
  display: grid;
  place-items: center;
  width: 24px;
  height: 24px;
  border: 1px solid var(--border);
  border-radius: 6px;
  background: transparent;
  color: var(--text-3);
  cursor: pointer;
}

.x:hover {
  color: var(--text);
  background: var(--hover);
}

.sum {
  display: flex;
  align-items: center;
  gap: 8px;
  padding: 0 16px 10px;
}

.pill {
  font-size: 11px;
  padding: 2px 8px;
  border-radius: 5px;
  border: 1px solid var(--border-strong);
  background: var(--fill-soft);
  color: var(--text-2);
}

.pill.new {
  color: var(--accent);
  border-color: var(--accent-line);
  background: var(--accent-soft);
}

.pill.ok {
  color: var(--text-2);
}

.pill.bad {
  color: var(--danger-text, #c0392b);
  border-color: var(--danger-line, var(--border));
}

.list {
  list-style: none;
  margin: 0;
  padding: 0 16px 8px;
  overflow-y: auto;
  flex: 1;
  min-height: 0;
}

.row {
  display: grid;
  grid-template-columns: minmax(0, 1fr) 168px 96px 74px 72px;
  align-items: center;
  gap: 10px;
  padding: 8px 6px;
  border-bottom: 1px solid var(--border);
}

.row:last-child {
  border-bottom: 0;
}

.row.fresh {
  background: var(--accent-soft);
  border-radius: 7px;
}

.main {
  min-width: 0;
  display: flex;
  flex-direction: column;
  gap: 1px;
}

.title {
  font-size: 12.5px;
  font-weight: 600;
  color: var(--text);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.file {
  font-size: 10.5px;
  color: var(--text-3);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.siblings {
  font-size: 9.5px;
  color: var(--text-3);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.dates {
  display: flex;
  flex-direction: column;
  gap: 1px;
  font-size: 11px;
  color: var(--text-2);
}

.dlabel {
  font-size: 9.5px;
  color: var(--text-3);
}

.was {
  font-size: 9.5px;
  color: var(--text-3);
}

.ver {
  display: flex;
  flex-direction: column;
  gap: 1px;
  font-size: 11px;
  color: var(--text-2);
}

.size {
  font-size: 9.5px;
}

.tag {
  font-size: 10px;
  padding: 2px 6px;
  border-radius: 4px;
  border: 1px solid var(--border-strong);
  background: var(--fill-soft);
  color: var(--text-2);
  white-space: nowrap;
}

.tag.new {
  color: var(--accent);
  border-color: var(--accent-line);
  background: var(--accent-soft);
  font-weight: 600;
}

.tag.bad {
  color: var(--danger-text, #c0392b);
}

.act {
  text-align: right;
}

.empty {
  padding: 26px 0;
  text-align: center;
  color: var(--text-3);
  font-size: 12px;
}

.dlg-foot {
  display: flex;
  align-items: center;
  gap: 12px;
  padding: 10px 16px 12px;
  border-top: 1px solid var(--border);
}

.hint {
  font-size: 11px;
}

.foot-actions {
  margin-left: auto;
  display: flex;
  gap: 6px;
}

.faint {
  color: var(--text-3);
}

.mono {
  font-family: var(--mono, ui-monospace, monospace);
}
</style>
