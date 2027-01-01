<script setup lang="ts">
import { computed } from "vue";
import Icon from "./Icon.vue";
import { useUpdate } from "@/composables/useUpdate";
import { formatBytes } from "@/utils";

const { available, dialogOpen, versionLabel, dismiss, startDownload, missingDigest } = useUpdate();

/** 发行说明按行拆开显示，空行忽略 */
const noteLines = computed(() =>
  (available.value?.notes ?? "")
    .split(/\r?\n/)
    .map((line) => line.trim())
    .filter(Boolean),
);

const sizeText = computed(() => {
  const size = available.value?.size ?? 0;
  return size > 0 ? formatBytes(size) : "";
});

function onKey(e: KeyboardEvent) {
  e.stopPropagation();
  if (e.key === "Escape") {
    e.preventDefault();
    dismiss();
  }
}
</script>

<template>
  <Teleport to="body">
    <Transition name="ovl">
    <div v-if="dialogOpen && available" class="upd-overlay overlay" @click.self="dismiss" @keydown="onKey">
      <div class="upd-box dialog" role="dialog" aria-modal="true" aria-label="发现新版本" tabindex="-1">
        <header class="upd-head">
          <div class="upd-badge">
            <Icon name="download" :size="18" />
          </div>
          <div class="upd-title">
            <h3>发现新版本</h3>
            <p class="upd-sub">
              <span class="ver">{{ available.current }}</span>
              <span class="arrow">→</span>
              <span class="ver new">{{ versionLabel(available.latest) }}</span>
              <span v-if="available.channel === 'beta'" class="chan">测试版</span>
              <span v-if="sizeText" class="faint">{{ sizeText }}</span>
            </p>
          </div>
        </header>

        <div v-if="noteLines.length" class="upd-notes">
          <p v-for="(line, index) in noteLines" :key="index" class="upd-note">{{ line }}</p>
        </div>
        <p v-else class="upd-notes empty">这个版本没有写更新说明。</p>

        <p v-if="available.publishedAt" class="upd-date">
          发布时间：{{ available.publishedAt.slice(0, 10) }}
        </p>

        <!-- 清单缺摘要时后端会直接拒绝下载，这里提前说清楚，别让用户点了才看到错 -->
        <p v-if="missingDigest" class="upd-warn">
          这次发布的清单里没有 sha256 摘要，无法确认安装包的来源，下载已禁用。请发布者重新生成
          <code>latest.json</code>。
        </p>

        <footer class="upd-actions">
          <button class="btn" @click="dismiss">{{ missingDigest ? "关闭" : "稍后" }}</button>
          <button
            class="btn btn-primary"
            :disabled="missingDigest"
            :title="missingDigest ? '清单里没有 sha256 摘要' : ''"
            @click="startDownload"
          >
            <Icon name="download" :size="14" /> 立即更新
          </button>
        </footer>
      </div>
    </div>
    </Transition>
  </Teleport>
</template>

<style scoped>
.upd-overlay {
  position: fixed;
  inset: 0;
  /* 低于确认框（75）和提示框（76）：更新弹窗后面可能还会弹确认 */
  z-index: 73;
  display: flex;
  align-items: center;
  justify-content: center;
  padding: 24px;
  background: var(--overlay);
  backdrop-filter: blur(2px);
}

.upd-box {
  width: min(460px, 100%);
  padding: 18px 20px 16px;
  border-radius: 14px;
  background: var(--panel);
  border: 1px solid var(--border-strong);
  box-shadow: var(--shadow-lg);
  outline: none;
}

.upd-head {
  display: flex;
  align-items: flex-start;
  gap: 11px;
}

.upd-badge {
  flex: 0 0 auto;
  display: grid;
  place-items: center;
  width: 34px;
  height: 34px;
  border-radius: 10px;
  background: var(--accent-soft);
  color: var(--accent-text);
  border: 1px solid var(--accent-line);
}

.upd-title h3 {
  margin: 0;
  font-size: 14.5px;
  font-weight: 600;
  color: var(--text);
}

.upd-sub {
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: 7px;
  margin: 5px 0 0;
  font-size: 11.5px;
  color: var(--text-3);
}

.ver {
  font-family: var(--mono, ui-monospace, SFMono-Regular, Menlo, monospace);
  color: var(--text-2);
}

.ver.new {
  color: var(--accent-text);
  font-weight: 600;
}

.arrow {
  color: var(--text-3);
}

.chan {
  padding: 1px 7px;
  border-radius: 999px;
  background: var(--warn-soft);
  border: 1px solid var(--warn-line);
  color: var(--warn-text);
}

.faint {
  color: var(--text-3);
}

.upd-notes {
  max-height: 220px;
  overflow-y: auto;
  margin-top: 13px;
  padding: 11px 13px;
  border-radius: 10px;
  background: var(--panel-2);
  border: 1px solid var(--line-soft);
}

.upd-notes.empty {
  margin: 13px 0 0;
  font-size: 11.5px;
  color: var(--text-3);
}

.upd-note {
  margin: 0;
  font-size: 12px;
  line-height: 1.7;
  color: var(--text-2);
  white-space: pre-wrap;
}

.upd-note + .upd-note {
  margin-top: 4px;
}

.upd-date {
  margin: 9px 0 0;
  font-size: 11px;
  color: var(--text-3);
}

.upd-warn {
  margin: 9px 0 0;
  padding: 9px 11px;
  border-radius: 8px;
  font-size: 11.5px;
  line-height: 1.6;
  color: var(--warn-text, #8a5a00);
  background: var(--warn-soft, rgb(255 176 32 / 12%));
}

.upd-warn code {
  font-size: 11px;
  font-family: var(--mono, ui-monospace, monospace);
}

.upd-actions {
  display: flex;
  justify-content: flex-end;
  gap: 8px;
  margin-top: 16px;
}
</style>
