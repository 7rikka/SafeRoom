<script setup lang="ts">
import { computed } from "vue";
import Icon from "./Icon.vue";
import { api } from "@/api";
import { useApplyList, INSTALL_MODE_LABEL } from "@/composables/useApplyList";
import { formatBytes, formatDuration } from "@/utils";

const {
  open,
  running,
  phase,
  listName,
  mode,
  modeLabel,
  push,
  total,
  done,
  current,
  bytesDone,
  bytesTotal,
  bytesLeft,
  speed,
  eta,
  elapsed,
  percent,
  result,
  error,
  closeIn,
  close,
} = useApplyList();

/** 阶段文案 */
const phaseText = computed(() => {
  switch (phase.value) {
    case "start":
      return "准备中";
    case "push":
      return "正在推送 MOD 到游戏";
    case "apply":
      return "正在写入添加列表";
    case "done":
      return "已完成";
    case "blocked":
      return "已停止";
    case "error":
      return "出错了";
    default:
      return "";
  }
});

/** 正在处理第几个（done 是「已处理完」，界面上要 +1 才符合直觉） */
const ordinal = computed(() => Math.min(done.value + (running.value ? 1 : 0), total.value || 1));

/** 复制模式才显示字节 / 速度 / 剩余时间 */
const showBytes = computed(() => push.value && mode.value === "copy" && bytesTotal.value > 0);

/** 软连接要管理员授权，得提前讲清楚，不然用户一脸懵地看着权限被拒 */
const showSymlinkHint = computed(() => push.value && mode.value === "symlink");

/** 完成后的统计行 */
const summary = computed(() => {
  const res = result.value;
  if (!res) return "";
  const parts = [`启用 ${res.enabled} 个`, `关闭 ${res.disabled} 个`];
  if (res.pushed) parts.push(`推送 ${res.pushed} 个进游戏`);
  if (res.reused.length) parts.push(`复用已有 ${res.reused.length} 个`);
  if (res.missing) parts.push(`跳过缺失 ${res.missing} 个`);
  // 老 addonlist 里堆着装过又删掉的条目，这一趟顺手清了，得说一声
  if (res.addonlistPruned) parts.push(`清理失效记录 ${res.addonlistPruned} 条`);
  return parts.join(" · ");
});

/**
 * 实际用了什么安装方式。
 *
 * 设置里选的只是「想要的方式」—— 硬链接跨卷建不起来会自动退成复制。
 * 这里报**实际**的结果，别让用户以为跨卷硬链接成功了。
 */
const actualModes = computed(() => {
  const modes = result.value?.pushModes ?? [];
  return modes
    .map(([mode, count]) => `${INSTALL_MODE_LABEL[mode] ?? mode} ${count} 个`)
    .join("、");
});

/** 有没有发生回退（实际方式跟设置里选的不一样） */
const fellBack = computed(() => {
  const res = result.value;
  if (!res || !res.pushModes.length) return false;
  const expected = mode.value;
  return res.pushModes.some(([m]) => m !== expected);
});

/** 顶部的模式标签：回退发生后就换成实际方式，别让标签继续骗人 */
const chipLabel = computed(() =>
  phase.value === "done" && fellBack.value && actualModes.value
    ? actualModes.value
    : modeLabel.value,
);

/**
 * addonlist.txt 那一行。
 *
 * 这是整次操作的最终落点：前面启用/关闭算得再对，文件没写进去游戏也不会变。
 * 自建库没有这个文件（`addonlistOk === null`），就不显示，避免误以为失败了。
 */
const addonlistLine = computed(() => {
  const res = result.value;
  if (!res || res.addonlistOk === null) return null;
  return res.addonlistOk
    ? { ok: true, text: `addonlist.txt 已写入，${res.addonlistEntries ?? 0} 条启用` }
    : { ok: false, text: res.addonlistNote ?? "addonlist.txt 写入校验失败" };
});

/**
 * addons 里不属于本库的文件。
 *
 * 非空 = 这次推送在动任何文件之前就停下了：那既不是本库能删的，
 * 也不能任由清单把它挤掉（apply_preset 会把不在清单里的关掉）。
 */
const blockedForeign = computed(() => result.value?.sweep?.foreign ?? []);

/** 想清却清不掉的旧副本（被游戏或安全软件占着，多半会出现 `_1` 副本） */
const sweepFailed = computed(() => result.value?.sweep?.failed ?? []);

/** 这次清掉了多少旧副本 */
const sweptCount = computed(() => result.value?.sweep?.removed.length ?? 0);

function openAddons() {
  void api.openGameAddonsDir().catch(() => {});
}

function onKey(e: KeyboardEvent) {
  // 别让 Esc / Enter 冒到下面的清单窗口，那边也有快捷键
  e.stopPropagation();
  if (e.key === "Escape") {
    e.preventDefault();
    close();
  }
}
</script>

<template>
  <Teleport to="body">
    <div
      v-if="open"
      class="apply-overlay"
      @keydown="onKey"
      @click.self="!running && close()"
    >
      <div
        class="apply-box"
        role="dialog"
        aria-modal="true"
        aria-live="polite"
        :aria-label="`应用清单 ${listName}`"
        tabindex="-1"
      >
        <header class="apply-head">
          <div class="apply-badge" :class="phase">
            <Icon
              :name="phase === 'done' ? 'check' : phase === 'error' || phase === 'blocked' ? 'alert' : 'layers'"
              :size="18"
            />
          </div>
          <div class="apply-title">
            <h3>应用清单《{{ listName }}》</h3>
            <p class="apply-sub">
              <span class="mode-chip">{{ chipLabel }}</span>
              <span v-if="total" class="faint">共 {{ total }} 个 MOD</span>
              <span class="faint">{{ phaseText }}</span>
            </p>
          </div>
          <button v-if="!running" class="apply-x" title="关闭" @click="close">
            <Icon name="x" :size="15" />
          </button>
        </header>

        <p v-if="showSymlinkHint && phase !== 'done' && phase !== 'blocked'" class="apply-note warn">
          <Icon name="shield" :size="14" />
          <span>
            符号链接（软连接）需要管理员权限，Windows 会弹出「用户账户控制」授权框，请点<strong>允许</strong>；
            拒绝了推送会失败（可在设置里换成硬链接或复制）。
          </span>
        </p>

        <p v-else-if="!push && phase !== 'done' && phase !== 'blocked'" class="apply-note info">
          <Icon name="info" :size="14" />
          <span>当前库不需要搬文件，只是把这份清单写进游戏添加列表。</span>
        </p>

        <!-- addons 里有不属于本库的文件：整次推送已经在动手前停下 -->
        <div v-if="phase === 'blocked'" class="apply-blocked">
          <p class="blocked-title">
            <Icon name="alert" :size="14" />
            <span>游戏 addons 里有 {{ blockedForeign.length }} 个文件不属于这个库，已停止推送</span>
          </p>
          <ul class="blocked-list">
            <li v-for="f in blockedForeign.slice(0, 50)" :key="f" :title="f">{{ f }}</li>
            <li v-if="blockedForeign.length > 50" class="more">
              还有 {{ blockedForeign.length - 50 }} 个…
            </li>
          </ul>
          <p class="blocked-note">
            这些文件不是本库装的。继续推送会把它们从游戏加载列表里挤掉，自动删掉又等于替你删文件，
            所以这次什么都没改动。把它们移走（或导入这个库）后再重新应用。
          </p>
          <button class="btn btn-ghost blocked-open" @click="openAddons">
            <Icon name="folder" :size="14" />
            打开 addons 目录
          </button>
        </div>

        <div v-if="phase !== 'blocked'" class="apply-progress">
          <div class="bar">
            <div class="bar-fill" :class="{ done: phase === 'done' }" :style="{ width: `${percent}%` }" />
          </div>
          <div class="bar-line">
            <span v-if="total && phase !== 'done'" class="count">
              第 {{ ordinal }} 个 / 共 {{ total }} 个
            </span>
            <span v-else-if="phase === 'done'" class="count">全部完成</span>
            <span v-else class="count">正在统计要推送的 MOD…</span>
            <span class="pct">{{ percent }}%</span>
          </div>
        </div>

        <!-- 复制模式：大小 / 速度 / 剩余时间 -->
        <dl v-if="showBytes" class="apply-stats">
          <div>
            <dt>已完成</dt>
            <dd>{{ formatBytes(bytesDone) }}</dd>
          </div>
          <div>
            <dt>剩余</dt>
            <dd>{{ formatBytes(bytesLeft) }}</dd>
          </div>
          <div>
            <dt>总大小</dt>
            <dd>{{ formatBytes(bytesTotal) }}</dd>
          </div>
          <div>
            <dt>速度</dt>
            <dd>{{ speed > 0 ? `${formatBytes(speed)}/s` : "—" }}</dd>
          </div>
          <div>
            <dt>剩余时间</dt>
            <dd>{{ eta !== null ? formatDuration(eta) : "—" }}</dd>
          </div>
        </dl>

        <p v-if="current && running" class="apply-current" :title="current">
          <Icon name="file" :size="13" />
          <span>{{ current }}</span>
          <span class="faint">已用 {{ formatDuration(elapsed) }}</span>
        </p>

        <!-- 完成 / 失败 -->
        <div v-if="phase === 'done'" class="apply-done">
          <p class="done-line">
            <Icon name="check" :size="14" />
            <span>{{ push ? "推送完成" : "已完成" }} · {{ summary }}</span>
          </p>
          <p v-if="actualModes" class="done-file">
            <Icon name="info" :size="13" />
            <span>实际方式：{{ actualModes }}</span>
          </p>
          <p v-if="fellBack" class="done-warn">
            <Icon name="alert" :size="13" />
            <span>
              没能用{{ modeLabel }}，已自动改用别的方式
              <template v-if="result?.pushFallbacks.length">
                ：{{ result.pushFallbacks.join("；") }}
              </template>
            </span>
          </p>
          <p v-if="result && result.pushFailed" class="done-warn">
            <Icon name="alert" :size="13" />
            {{ result.pushFailed }} 个推送失败，可在下载/日志窗口查看原因
          </p>
          <p v-if="result?.reused.length" class="done-file">
            <Icon name="check" :size="13" />
            <span>
              {{ result.reused.length }} 个已经在 addons 里且内容一致，这次跳过没有重复复制<template
                v-if="result.reused.length <= 3"
              >：{{ result.reused.join("、") }}</template>
            </span>
          </p>
          <p v-if="sweptCount" class="done-file">
            <Icon name="trash" :size="13" />
            <span>推送前清掉了 {{ sweptCount }} 个不在清单里的旧 MOD（已移入回收站）</span>
          </p>
          <p v-if="sweepFailed.length" class="done-warn">
            <Icon name="alert" :size="13" />
            <span>
              {{ sweepFailed.length }} 个旧副本没能清理（可能被游戏占用），这次可能多出 `_1` 副本：{{
                sweepFailed.slice(0, 3).join("；")
              }}
            </span>
          </p>
          <p v-if="addonlistLine" class="done-file" :class="{ bad: !addonlistLine.ok }">
            <Icon :name="addonlistLine.ok ? 'file' : 'alert'" :size="13" />
            <span :title="result?.path ?? ''">{{ addonlistLine.text }}</span>
          </p>
          <p v-if="closeIn !== null" class="done-count">
            {{ closeIn }} 秒后自动关闭
          </p>
        </div>

        <p v-if="error" class="apply-error">
          <Icon name="alert" :size="14" />
          <span>{{ error }}</span>
        </p>

        <footer class="apply-actions">
          <span v-if="running" class="faint hint">关掉这个窗口不影响推送，它会继续跑</span>
          <button v-if="running" class="btn btn-ghost" @click="close">后台运行</button>
          <button v-else-if="phase === 'error' || phase === 'blocked'" class="btn" @click="close">
            关闭
          </button>
          <button v-else class="btn btn-primary" @click="close">完成</button>
        </footer>
      </div>
    </div>
  </Teleport>
</template>

<style scoped>
.apply-overlay {
  position: fixed;
  inset: 0;
  /* 高于 Clarity 70、低于确认框 75，跟提示框同层但错开 */
  z-index: 74;
  display: flex;
  align-items: center;
  justify-content: center;
  padding: 24px;
  background: var(--overlay);
  backdrop-filter: blur(2px);
}

.apply-box {
  width: min(500px, 100%);
  padding: 18px 20px 16px;
  border-radius: 14px;
  background: var(--panel);
  border: 1px solid var(--border-strong);
  box-shadow: var(--shadow-lg);
  outline: none;
}

.apply-head {
  display: flex;
  align-items: flex-start;
  gap: 11px;
}

.apply-badge {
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

.apply-badge.done {
  background: var(--ok-soft);
  color: var(--ok-text);
  border-color: var(--ok-line);
}

.apply-badge.error,
.apply-badge.blocked {
  background: var(--danger-soft);
  color: var(--danger-text);
  border-color: var(--danger-line);
}

.apply-title {
  flex: 1 1 auto;
  min-width: 0;
}

.apply-title h3 {
  margin: 0;
  font-size: 14.5px;
  font-weight: 600;
  color: var(--text);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.apply-sub {
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: 8px;
  margin: 5px 0 0;
  font-size: 11.5px;
  color: var(--text-3);
}

.mode-chip {
  padding: 1px 7px;
  border-radius: 999px;
  background: var(--fill);
  border: 1px solid var(--line-soft);
  color: var(--text-2);
  font-weight: 500;
}

.faint {
  color: var(--text-3);
}

.apply-x {
  flex: 0 0 auto;
  width: 26px;
  height: 26px;
  display: grid;
  place-items: center;
  border: 0;
  border-radius: 7px;
  background: transparent;
  color: var(--text-3);
}

.apply-x:hover {
  background: var(--hover);
  color: var(--text);
}

.apply-note {
  display: flex;
  align-items: flex-start;
  gap: 7px;
  margin: 12px 0 0;
  padding: 8px 10px;
  border-radius: 8px;
  font-size: 11.5px;
  line-height: 1.6;
}

.apply-note.warn {
  background: var(--warn-soft);
  border: 1px solid var(--warn-line);
  color: var(--warn-text);
}

.apply-note.info {
  background: var(--info-soft);
  border: 1px solid var(--info-line);
  color: var(--info-text);
}

.apply-note strong {
  font-weight: 600;
}

.apply-progress {
  margin-top: 14px;
}

.bar {
  height: 8px;
  border-radius: 999px;
  background: var(--fill);
  overflow: hidden;
}

.bar-fill {
  height: 100%;
  border-radius: 999px;
  background: var(--accent-grad);
  transition: width 0.3s ease;
}

.bar-fill.done {
  background: var(--ok);
}

.bar-line {
  display: flex;
  align-items: baseline;
  justify-content: space-between;
  gap: 10px;
  margin-top: 7px;
  font-size: 11.5px;
  color: var(--text-2);
}

.count {
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.pct {
  flex: 0 0 auto;
  font-variant-numeric: tabular-nums;
  font-weight: 600;
  color: var(--accent-text);
}

.apply-stats {
  display: grid;
  grid-template-columns: repeat(5, minmax(0, 1fr));
  gap: 8px;
  margin: 12px 0 0;
  padding: 10px 12px;
  border-radius: 10px;
  background: var(--panel-2);
  border: 1px solid var(--line-soft);
}

.apply-stats dt {
  font-size: 10.5px;
  color: var(--text-3);
  white-space: nowrap;
}

.apply-stats dd {
  margin: 3px 0 0;
  font-size: 12px;
  font-weight: 600;
  color: var(--text);
  font-variant-numeric: tabular-nums;
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}

.apply-current {
  display: flex;
  align-items: center;
  gap: 7px;
  margin: 11px 0 0;
  font-size: 11.5px;
  color: var(--text-2);
}

.apply-current > span:first-of-type {
  flex: 1 1 auto;
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.apply-done {
  margin-top: 12px;
  padding: 10px 12px;
  border-radius: 10px;
  background: var(--ok-soft);
  border: 1px solid var(--ok-line);
}

.done-line {
  display: flex;
  align-items: flex-start;
  gap: 7px;
  margin: 0;
  font-size: 12px;
  line-height: 1.6;
  color: var(--ok-text);
}

.done-warn {
  display: flex;
  align-items: flex-start;
  gap: 6px;
  margin: 6px 0 0;
  font-size: 11.5px;
  color: var(--warn-text);
}

/* addonlist.txt 的写入回执：成功是灰色事实陈述，失败才抢眼（用警示色） */
.done-file {
  display: flex;
  align-items: center;
  gap: 6px;
  margin: 6px 0 0;
  font-size: 11.5px;
  color: var(--text-3);
  min-width: 0;
}

.done-file span {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.done-file.bad {
  color: var(--warn-text);
}

.done-count {
  margin: 6px 0 0;
  font-size: 11px;
  color: var(--text-3);
}

.apply-error {
  display: flex;
  align-items: flex-start;
  gap: 7px;
  margin: 12px 0 0;
  padding: 9px 11px;
  border-radius: 8px;
  background: var(--danger-soft);
  border: 1px solid var(--danger-line);
  color: var(--danger-text);
  font-size: 11.5px;
  line-height: 1.6;
}

/* addons 里有外来文件：红色面板，把文件名一条条摆出来，别让人只知道「被拦了」 */
.apply-blocked {
  margin-top: 12px;
  padding: 11px 12px 12px;
  border-radius: 10px;
  background: var(--danger-soft);
  border: 1px solid var(--danger-line);
}

.blocked-title {
  display: flex;
  align-items: flex-start;
  gap: 7px;
  margin: 0;
  font-size: 12px;
  font-weight: 600;
  line-height: 1.6;
  color: var(--danger-text);
}

.blocked-list {
  max-height: 132px;
  margin: 8px 0 0;
  padding: 6px 8px;
  list-style: none;
  overflow-y: auto;
  border-radius: 7px;
  background: var(--panel);
  border: 1px solid var(--line-soft);
}

.blocked-list li {
  padding: 1px 0;
  font-size: 11.5px;
  line-height: 1.7;
  color: var(--text-2);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  font-variant-numeric: tabular-nums;
}

.blocked-list .more {
  color: var(--text-3);
}

.blocked-note {
  margin: 8px 0 0;
  font-size: 11.5px;
  line-height: 1.7;
  color: var(--text-2);
}

.blocked-open {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  margin-top: 9px;
  font-size: 11.5px;
}

.apply-actions {
  display: flex;
  align-items: center;
  justify-content: flex-end;
  gap: 10px;
  margin-top: 15px;
}

.hint {
  margin-right: auto;
  font-size: 11px;
}
</style>
