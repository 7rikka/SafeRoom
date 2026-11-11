<script setup lang="ts">
import { computed } from "vue";
import Icon from "./Icon.vue";
import { useUpdate } from "@/composables/useUpdate";
import { formatBytes, formatDuration } from "@/utils";

const {
  phase,
  available,
  done,
  total,
  speed,
  percent,
  eta,
  error,
  installerPath,
  bannerVisible,
  versionLabel,
  install,
  hideBanner,
} = useUpdate();

const title = computed(() => {
  if (phase.value === "verify") return "正在校验安装包";
  if (phase.value === "done") return "更新包已就绪";
  if (phase.value === "error") return "更新失败";
  return `正在下载 v${versionLabel(available.value?.latest ?? "")}`;
});

/** 下载中不给关：关掉会让用户以为下载停了 */
const canClose = computed(() => phase.value !== "download" && phase.value !== "verify");
</script>

<template>
  <Teleport to="body">
    <transition name="upd-slide">
      <aside v-if="bannerVisible" class="upd-banner" :class="phase">
        <header class="upd-row">
          <span class="upd-icon">
            <Icon :name="phase === 'done' ? 'check' : phase === 'error' ? 'alert' : 'download'" :size="15" />
          </span>
          <strong class="upd-name">{{ title }}</strong>
          <button v-if="canClose" class="upd-x" title="收起" @click="hideBanner">
            <Icon name="x" :size="14" />
          </button>
        </header>

        <template v-if="phase === 'download' || phase === 'verify'">
          <div class="upd-bar">
            <div class="upd-fill" :style="{ width: `${percent}%` }" />
          </div>
          <p class="upd-line">
            <span class="upd-num">{{ percent }}%</span>
            <span v-if="total">{{ formatBytes(done) }} / {{ formatBytes(total) }}</span>
            <span v-if="speed > 0">{{ formatBytes(speed) }}/s</span>
            <span v-if="eta !== null">剩余 {{ formatDuration(eta) }}</span>
          </p>
        </template>

        <template v-else-if="phase === 'done'">
          <p class="upd-line">下载完成，安装程序会关掉当前窗口再开始。</p>
          <div class="upd-actions">
            <button class="btn btn-sm btn-ghost" @click="hideBanner">稍后</button>
            <button class="btn btn-sm btn-primary" @click="install">
              <Icon name="play" :size="13" /> 安装并重启
            </button>
          </div>
        </template>

        <template v-else-if="phase === 'error'">
          <p class="upd-line err">{{ error }}</p>
          <div class="upd-actions">
            <button class="btn btn-sm" @click="hideBanner">知道了</button>
          </div>
        </template>

        <p v-if="phase === 'done' && installerPath" class="upd-path" :title="installerPath">
          {{ installerPath }}
        </p>
      </aside>
    </transition>
  </Teleport>
</template>

<style scoped>
.upd-banner {
  position: fixed;
  /* 紧贴右下角：toast 是临时提示，会从上面盖过来，没必要为它让位 */
  right: 18px;
  bottom: 18px;
  z-index: 72;
  width: 292px;
  padding: 12px 14px;
  border-radius: 12px;
  background: var(--toast-bg);
  border: 1px solid var(--border-strong);
  box-shadow: var(--shadow-md);
  backdrop-filter: blur(8px);
}

.upd-row {
  display: flex;
  align-items: center;
  gap: 8px;
}

.upd-icon {
  display: grid;
  place-items: center;
  width: 24px;
  height: 24px;
  border-radius: 8px;
  background: var(--accent-soft);
  color: var(--accent-text);
  flex: 0 0 auto;
}

.upd-banner.done .upd-icon {
  background: var(--ok-soft);
  color: var(--ok-text);
}

.upd-banner.error .upd-icon {
  background: var(--danger-soft);
  color: var(--danger-text);
}

.upd-name {
  flex: 1 1 auto;
  min-width: 0;
  font-size: 12.5px;
  font-weight: 600;
  color: var(--text);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.upd-x {
  flex: 0 0 auto;
  width: 22px;
  height: 22px;
  display: grid;
  place-items: center;
  border: 0;
  border-radius: 6px;
  background: transparent;
  color: var(--text-3);
}

.upd-x:hover {
  background: var(--hover);
  color: var(--text);
}

.upd-bar {
  height: 6px;
  margin: 10px 0 7px;
  border-radius: 999px;
  background: var(--fill);
  overflow: hidden;
}

.upd-fill {
  height: 100%;
  border-radius: 999px;
  background: var(--accent-grad);
  transition: width 0.3s ease;
}

.upd-line {
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: 8px;
  margin: 0;
  font-size: 11px;
  color: var(--text-3);
  font-variant-numeric: tabular-nums;
}

.upd-line.err {
  color: var(--danger-text);
  line-height: 1.5;
}

.upd-num {
  font-weight: 600;
  color: var(--accent-text);
}

.upd-actions {
  display: flex;
  justify-content: flex-end;
  gap: 8px;
  margin-top: 10px;
}

.upd-path {
  margin: 8px 0 0;
  font-size: 10.5px;
  color: var(--text-3);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.upd-slide-enter-active,
.upd-slide-leave-active {
  transition: opacity 0.2s ease, transform 0.2s ease;
}

.upd-slide-enter-from,
.upd-slide-leave-to {
  opacity: 0;
  transform: translateY(8px);
}
</style>
