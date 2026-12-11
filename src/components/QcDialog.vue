<script setup lang="ts">
import { computed, onMounted, onUnmounted } from "vue";
import Icon from "./Icon.vue";
import type { QcReport } from "@/types";
import { formatBytes, formatRelative } from "@/utils";

/**
 * 质检结果详情。
 *
 * 抽屉里只留一个入口按钮：结论（能生效 / 有毛病 / 装了没用）一句话就能看完，
 * 但「为什么」往往是一串路径样例，铺在抽屉里会把下面的指纹、完整信息挤到很远，
 * 所以明细搬到这里，一次看全。
 *
 * 只读 `report`，不自己发请求——重跑走抽屉那边的 `runQc`，免得两处各存一份结论。
 */
const props = defineProps<{
  /** 当前这份文件的质检报告；null = 还没质检过 */
  report: QcReport | null;
  /** 正在重跑质检 */
  busy: boolean;
  /** 详情还在读 VPK 目录树，报告可能马上就有 */
  loading?: boolean;
  /** 面板标题（MOD 名），用来告诉你查的是哪一个 */
  title: string;
  /** 包内文件名，多版本时同一组有几份，得写清 */
  file: string;
}>();

const emit = defineEmits<{
  (e: "close"): void;
  (e: "rerun"): void;
}>();

const verdictText = computed(() => {
  switch (props.report?.verdict) {
    case "invalid":
      return "装了不生效";
    case "warn":
      return "能用，但有毛病";
    case "ok":
      return "能正常生效";
    default:
      return "未质检";
  }
});

const verdictNote = computed(() => {
  switch (props.report?.verdict) {
    case "invalid":
      return "游戏一个文件都不会读，装进去等于没装。";
    case "warn":
      return "主体能被读到，但下面这些问题值得看一眼。";
    case "ok":
      return "包内路径都对得上，游戏会正常读取。";
    default:
      return "";
  }
});

/**
 * 计数格：只有 `会生效 / 总数` 和体积永远显示。
 *
 * 其余几项为 0 时一律不显示——一排「说明 0 · 工程 0 · 压缩包 0」既占地方，
 * 又让人以为这个包有那些毛病。
 */
const stats = computed(() => {
  const c = props.report?.counts;
  if (!c) return [];
  const out: Array<{ label: string; value: string; tone?: "warn" | "bad" }> = [
    { label: "会生效", value: `${c.live} / ${c.fileCount}` },
    { label: "解包体积", value: formatBytes(c.bytes) },
  ];
  if (c.aux > 0) out.push({ label: "说明/封面", value: String(c.aux) });
  if (c.source > 0) out.push({ label: "工程文件", value: String(c.source), tone: "warn" });
  if (c.wrapped > 0) out.push({ label: "压缩包", value: String(c.wrapped), tone: "bad" });
  if (c.nested > 0) out.push({ label: "多套一层", value: String(c.nested), tone: "bad" });
  if (c.typo > 0) out.push({ label: "目录名写错", value: String(c.typo), tone: "bad" });
  if (c.foreign > 0) out.push({ label: "游戏不读", value: String(c.foreign) });
  return out;
});

const issueCount = computed(() => props.report?.issues.length ?? 0);

function onKey(e: KeyboardEvent) {
  if (e.key === "Escape") emit("close");
}

onMounted(() => window.addEventListener("keydown", onKey));
onUnmounted(() => window.removeEventListener("keydown", onKey));
</script>

<template>
  <Teleport to="body">
    <Transition name="ovl">
      <div class="overlay qc-overlay" @click.self="emit('close')">
        <div class="dialog qc-box" role="dialog" aria-modal="true" aria-label="质检结果">
          <header class="qc-head">
            <div class="qc-head-text">
              <h3>质检结果</h3>
              <p class="qc-file" :title="title">
                {{ title }}<span class="mono qc-name"> · {{ file }}</span>
              </p>
            </div>
            <button class="icon-btn" title="关闭 (Esc)" @click="emit('close')">
              <Icon name="x" :size="16" />
            </button>
          </header>

          <div class="qc-body">
            <template v-if="report">
              <div class="qc-verdict" :class="report.verdict">
                <span class="qc-badge">{{ verdictText }}</span>
                <span class="qc-when">
                  {{ report.counts.live }} / {{ report.counts.fileCount }} 个文件会被游戏读取
                  · {{ formatRelative(report.checkedAt) }}
                </span>
              </div>
              <p class="qc-note">{{ verdictNote }}</p>

              <div class="qc-stats">
                <div v-for="s in stats" :key="s.label" class="qc-stat" :class="s.tone">
                  <span class="qc-stat-label">{{ s.label }}</span>
                  <span class="qc-stat-value mono">{{ s.value }}</span>
                </div>
              </div>

              <p v-if="issueCount" class="qc-section">
                发现 {{ issueCount }} 项
              </p>
              <ul v-if="issueCount" class="qc-issues">
                <li
                  v-for="issue in report.issues"
                  :key="issue.code"
                  class="qc-issue"
                  :class="`qc-${issue.level}`"
                >
                  <div class="qc-issue-head">
                    <i class="qc-dot" />
                    <span class="qc-title">{{ issue.title }}</span>
                    <span v-if="issue.count" class="qc-count mono">{{ issue.count }}</span>
                  </div>
                  <p class="qc-detail">{{ issue.detail }}</p>
                  <p v-if="issue.samples.length" class="qc-samples mono">
                    {{ issue.samples.join("  ·  ") }}
                  </p>
                </li>
              </ul>
              <p v-else class="qc-empty-note">没有发现问题。</p>
            </template>

            <p v-else class="qc-placeholder">
              {{ loading ? "正在读取 VPK 目录树…" : "这个包还没有质检记录。" }}
            </p>
          </div>

          <footer class="qc-foot">
            <span class="qc-hint">只读包内目录树，不读文件内容</span>
            <div class="qc-actions">
              <button class="btn btn-sm" :disabled="busy || loading" @click="emit('rerun')">
                <Icon name="shield" :size="12" :class="{ spin: busy }" />
                {{ busy ? "质检中…" : report ? "重新质检" : "立即质检" }}
              </button>
              <button class="btn btn-sm" @click="emit('close')">关闭</button>
            </div>
          </footer>
        </div>
      </div>
    </Transition>
  </Teleport>
</template>

<style scoped>
.qc-overlay {
  position: fixed;
  inset: 0;
  /* 层级：抽屉 60 < 质检窗口 72 < 确认框 75 < Toast 80 */
  z-index: 72;
  display: flex;
  align-items: center;
  justify-content: center;
  padding: 24px;
  background: var(--overlay);
  backdrop-filter: blur(3px);
}

.qc-box {
  width: min(560px, 100%);
  max-height: min(78vh, 680px);
  display: flex;
  flex-direction: column;
  border-radius: 14px;
  background: var(--panel);
  border: 1px solid var(--border-strong);
  box-shadow: var(--shadow-lg);
  overflow: hidden;
}

.qc-head {
  display: flex;
  align-items: flex-start;
  justify-content: space-between;
  gap: 10px;
  padding: 16px 16px 10px;
}

.icon-btn {
  width: 28px;
  height: 28px;
  border-radius: 7px;
  display: grid;
  place-items: center;
  color: var(--text-2);
}

.icon-btn:hover {
  background: var(--hover-strong);
  color: var(--text);
}

.spin {
  animation: spin 0.9s linear infinite;
}

.qc-head-text {
  min-width: 0;
}

.qc-head h3 {
  margin: 0 0 3px;
  font-size: 14.5px;
  font-weight: 600;
  color: var(--text);
}

.qc-file {
  margin: 0;
  font-size: 11.5px;
  color: var(--text-2);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.qc-name {
  color: var(--text-3);
}

.qc-body {
  padding: 0 16px 12px;
  overflow-y: auto;
  flex: 1 1 auto;
  min-height: 0;
}

.qc-verdict {
  display: flex;
  align-items: center;
  gap: 8px;
  flex-wrap: wrap;
}

.qc-badge {
  font-size: 12px;
  font-weight: 600;
  padding: 3px 9px;
  border-radius: 4px;
  color: var(--text-2);
  background: var(--fill);
  border: 1px solid var(--border);
}

.qc-verdict.ok .qc-badge {
  color: var(--ok-text);
  background: var(--ok-soft);
  border-color: var(--ok-soft);
}

.qc-verdict.warn .qc-badge {
  color: var(--warn-text);
  background: var(--warn-soft);
  border-color: var(--warn-soft);
}

.qc-verdict.invalid .qc-badge {
  color: var(--danger-text);
  background: var(--danger-soft);
  border-color: var(--danger-line);
}

.qc-when {
  font-size: 11.5px;
  color: var(--text-2);
}

.qc-note {
  margin: 8px 0 0;
  font-size: 12px;
  line-height: 1.6;
  color: var(--text-2);
}

.qc-stats {
  display: grid;
  grid-template-columns: repeat(auto-fill, minmax(104px, 1fr));
  gap: 6px;
  margin-top: 12px;
}

.qc-stat {
  display: flex;
  flex-direction: column;
  gap: 2px;
  padding: 7px 9px;
  border-radius: 7px;
  background: var(--fill);
  border: 1px solid var(--border);
}

.qc-stat-label {
  font-size: 10px;
  letter-spacing: 0.4px;
  color: var(--text-3);
}

.qc-stat-value {
  font-size: 13px;
  color: var(--text);
}

.qc-stat.warn .qc-stat-value {
  color: var(--warn-text);
}

.qc-stat.bad .qc-stat-value {
  color: var(--danger-text);
}

.qc-section {
  margin: 16px 0 8px;
  font-size: 11px;
  letter-spacing: 1.2px;
  text-transform: uppercase;
  color: var(--text-3);
  font-weight: 600;
}

.qc-issues {
  list-style: none;
  margin: 0;
  padding: 0;
  display: flex;
  flex-direction: column;
  gap: 8px;
}

.qc-issue {
  padding: 9px 11px;
  border-radius: 7px;
  background: var(--fill);
  border: 1px solid var(--border);
}

.qc-issue.qc-error {
  border-color: var(--danger-line);
  background: var(--danger-soft);
}

.qc-issue.qc-warn {
  border-color: var(--warn-line);
  background: var(--warn-soft);
}

.qc-issue-head {
  display: flex;
  align-items: center;
  gap: 6px;
}

.qc-dot {
  width: 6px;
  height: 6px;
  border-radius: 50%;
  background: var(--text-2);
  flex: 0 0 auto;
}

.qc-issue.qc-error .qc-dot {
  background: var(--danger);
}

.qc-issue.qc-warn .qc-dot {
  background: var(--warn);
}

.qc-title {
  font-size: 12.5px;
  font-weight: 600;
  color: var(--text);
}

.qc-count {
  margin-left: auto;
  font-size: 10.5px;
  color: var(--text-2);
}

.qc-detail {
  margin: 5px 0 0;
  font-size: 12px;
  line-height: 1.65;
  color: var(--text-2);
}

.qc-samples {
  margin: 6px 0 0;
  font-size: 10.5px;
  line-height: 1.55;
  color: var(--text-3);
  word-break: break-all;
}

.qc-empty-note {
  margin: 14px 0 0;
  font-size: 12px;
  color: var(--text-2);
}

.qc-placeholder {
  margin: 18px 0;
  font-size: 12.5px;
  color: var(--text-3);
  text-align: center;
}

.qc-foot {
  display: flex;
  align-items: center;
  gap: 10px;
  padding: 10px 16px 12px;
  border-top: 1px solid var(--border);
}

.qc-hint {
  font-size: 11px;
  color: var(--text-3);
}

.qc-actions {
  margin-left: auto;
  display: flex;
  gap: 6px;
}

.mono {
  font-family: var(--mono, ui-monospace, monospace);
}
</style>
