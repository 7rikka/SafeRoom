<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref, watch } from "vue";
import { api, onLibraryMigrate, pickDirectory, toMessage } from "@/api";
import Icon from "@/components/Icon.vue";
import type { Library, MigrateOutcome, MigratePlan, MigrateProgress } from "@/types";

const props = defineProps<{ library: Library }>();
const emit = defineEmits<{
  (e: "close"): void;
  (e: "done", outcome: MigrateOutcome): void;
}>();

const target = ref("");
const plan = ref<MigratePlan | null>(null);
const probing = ref(false);
const running = ref(false);
const progress = ref<MigrateProgress | null>(null);
const outcome = ref<MigrateOutcome | null>(null);
const error = ref<string | null>(null);

/** 迁移过程中不让关：后端还在搬文件，关了只会让人以为没在跑 */
const closable = computed(() => !running.value);

const canStart = computed(
  () => !!plan.value && !probing.value && !running.value && !outcome.value,
);

/** 进度百分比：优先按字节，拿不到总字节时退到文件数 */
const percent = computed(() => {
  const p = progress.value;
  if (!p) return 0;
  if (p.phase === "done") return 100;
  if (p.totalBytes > 0) {
    return Math.min(100, Math.round((p.doneBytes / p.totalBytes) * 100));
  }
  if (p.totalFiles > 0) {
    return Math.min(100, Math.round((p.doneFiles / p.totalFiles) * 100));
  }
  return 0;
});

const phaseText = computed(() => {
  const phase = progress.value?.phase;
  if (phase === "verify") return "校验复制结果…";
  if (phase === "done") return "完成";
  return "正在复制文件…";
});

function human(bytes: number): string {
  const units = ["B", "KB", "MB", "GB", "TB"];
  let value = bytes;
  let unit = 0;
  while (value >= 1024 && unit < units.length - 1) {
    value /= 1024;
    unit += 1;
  }
  return unit === 0 ? `${Math.round(value)} B` : `${value.toFixed(1)} ${units[unit]}`;
}

let unsubscribe: (() => void) | null = null;

async function probe() {
  const path = target.value.trim();
  if (!path) return;
  probing.value = true;
  error.value = null;
  try {
    plan.value = await api.migrateProbe(props.library.id, path);
  } catch (err) {
    plan.value = null;
    error.value = toMessage(err);
  } finally {
    probing.value = false;
  }
}

async function browse() {
  try {
    const picked = await pickDirectory("选择新的库位置（必须是一个空目录）");
    if (!picked) return;
    target.value = picked;
    await probe();
  } catch (err) {
    error.value = toMessage(err);
  }
}

async function start() {
  if (!canStart.value) return;
  error.value = null;
  running.value = true;
  progress.value = null;
  unsubscribe = await onLibraryMigrate((p) => {
    progress.value = p;
  });
  try {
    outcome.value = await api.migrateLibrary(props.library.id, target.value.trim());
  } catch (err) {
    error.value = toMessage(err);
  } finally {
    running.value = false;
    unsubscribe?.();
    unsubscribe = null;
  }
}

function close() {
  if (!closable.value) return;
  emit("close");
}

function finish() {
  if (outcome.value) emit("done", outcome.value);
  emit("close");
}

function onKey(event: KeyboardEvent) {
  if (event.key === "Escape") close();
}

// 手输路径时，改完再探测：每敲一个字就遍历一遍库太重
watch(target, () => {
  plan.value = null;
  if (!running.value) error.value = null;
});

onMounted(() => window.addEventListener("keydown", onKey));
onUnmounted(() => {
  window.removeEventListener("keydown", onKey);
  unsubscribe?.();
});
</script>

<template>
  <Teleport to="body">
    <div class="overlay" @click.self="close">
      <div class="dialog fade-up" role="dialog" aria-modal="true" aria-label="迁移 MOD 库">
        <header class="head">
          <div class="head-text">
            <span class="eyebrow">迁移 MOD 库</span>
            <h2>{{ library.name }} —— 换一个位置存</h2>
          </div>
          <button class="icon-btn" :disabled="!closable" title="关闭 (Esc)" @click="close">
            <Icon name="x" :size="15" />
          </button>
        </header>

        <div class="body">
          <div class="from">
            <span class="label">当前位置</span>
            <span class="mono ellipsis" :title="library.path">{{ library.path }}</span>
          </div>

          <label class="field">
            <span class="label">新的位置</span>
            <div class="row">
              <input
                v-model="target"
                class="input mono"
                type="text"
                placeholder="例如 D:\L4D2-MODS"
                spellcheck="false"
                :disabled="running || !!outcome"
                @keydown.enter.prevent="probe"
              />
              <button class="btn btn-sm" type="button" :disabled="running || !!outcome" @click="browse">
                <Icon name="folder" :size="14" /> 浏览…
              </button>
            </div>
            <span class="hint">
              目标必须是空目录或还不存在的位置；库里的 MOD、启用状态、加载顺序会一起搬过去。
            </span>
          </label>

          <button
            v-if="target.trim() && !plan && !running && !outcome"
            class="btn btn-sm check"
            :disabled="probing"
            @click="probe"
          >
            <Icon name="search" :size="13" />
            {{ probing ? "检查中…" : "检查这个位置" }}
          </button>

          <!-- 预检结果：把「要搬多少、怎么搬、会有什么影响」一次说清 -->
          <div v-if="plan && !outcome" class="plan">
            <div class="plan-row">
              <span>要搬</span>
              <strong>{{ plan.files }} 个文件 · {{ human(plan.bytes) }}</strong>
            </div>
            <div class="plan-row">
              <span>方式</span>
              <strong v-if="plan.sameVolume">同卷移动（瞬时完成，不复制、不占额外空间）</strong>
              <strong v-else>跨卷复制（要腾出 {{ human(plan.bytes) }} 空间，完成后删旧目录）</strong>
            </div>
            <div v-if="!plan.sameVolume && plan.freeBytes !== null" class="plan-row">
              <span>目标盘剩余</span>
              <strong :class="{ bad: plan.freeBytes < plan.bytes }">{{ human(plan.freeBytes) }}</strong>
            </div>
            <div v-if="plan.linked" class="plan-warn">
              <Icon name="alert" :size="13" />
              <span>
                {{ plan.linked }} 个 MOD 是用符号链接装进游戏的，迁移后链接会指向旧路径而失效。
                迁移完成后请重新应用一次清单（或重新「安装到游戏」），游戏才能加载到它们。
              </span>
            </div>
          </div>

          <!-- 进度 -->
          <div v-if="running || (progress && !outcome)" class="progress-box">
            <div class="progress-head">
              <span>{{ phaseText }}</span>
              <span class="mono">{{ percent }}%</span>
            </div>
            <div class="bar"><span class="fill" :style="{ width: `${percent}%` }" /></div>
            <p class="progress-meta">
              <span v-if="progress">
                {{ human(progress.doneBytes) }} / {{ human(progress.totalBytes) }} ·
                {{ progress.doneFiles }}/{{ progress.totalFiles }} 个文件
              </span>
              <span v-else>准备中…</span>
            </p>
            <p v-if="progress?.current" class="progress-file mono" :title="progress.current">
              {{ progress.current }}
            </p>
          </div>

          <!-- 完成 -->
          <div v-if="outcome" class="done">
            <div class="done-head">
              <Icon name="check" :size="14" />
              <span>已迁移到新位置</span>
            </div>
            <p class="done-path mono">{{ outcome.plan.target }}</p>
            <p class="done-meta">
              <template v-if="outcome.mode === 'rename'">同卷移动，没有复制文件。</template>
              <template v-else>
                跨卷复制完成并校验通过；
                <template v-if="outcome.sourceRemoved">旧目录已删除。</template>
                <template v-else>旧目录保留着（{{ outcome.plan.source }}）。</template>
              </template>
            </p>
            <p v-if="outcome.plan.linked" class="plan-warn">
              <Icon name="alert" :size="13" />
              <span>
                {{ outcome.plan.linked }} 个符号链接已失效，记得重新应用一次清单。
              </span>
            </p>
            <p v-if="outcome.note" class="plan-warn">
              <Icon name="alert" :size="13" />
              <span>{{ outcome.note }}</span>
            </p>
          </div>

          <div v-if="error" class="error">
            <Icon name="alert" :size="14" />
            <span>{{ error }}</span>
          </div>
        </div>

        <footer class="foot">
          <template v-if="outcome">
            <button class="btn btn-primary btn-sm" @click="finish">完成</button>
          </template>
          <template v-else>
            <button class="btn btn-ghost btn-sm" :disabled="running" @click="close">取消</button>
            <button class="btn btn-primary btn-sm" :disabled="!canStart" @click="start">
              <Icon name="swap" :size="14" />
              {{ running ? "迁移中…" : "开始迁移" }}
            </button>
          </template>
        </footer>
      </div>
    </div>
  </Teleport>
</template>

<style scoped>
.overlay {
  position: fixed;
  inset: 0;
  z-index: 70;
  display: grid;
  place-items: center;
  background: var(--overlay);
  backdrop-filter: blur(3px);
  animation: fade-in 0.16s ease both;
}

@keyframes fade-in {
  from {
    opacity: 0;
  }
}

.dialog {
  width: min(560px, 94vw);
  border-radius: 14px;
  background: var(--drawer-bg);
  border: 1px solid var(--border-strong);
  box-shadow: var(--shadow-lg);
  overflow: hidden;
}

.head {
  display: flex;
  align-items: flex-start;
  justify-content: space-between;
  gap: 12px;
  padding: 16px 18px 12px;
  border-bottom: 1px solid var(--border);
}

.eyebrow {
  font-size: 10px;
  letter-spacing: 1.6px;
  text-transform: uppercase;
  color: var(--text-3);
}

.head h2 {
  margin-top: 4px;
  font-size: 16px;
  font-weight: 650;
}

.icon-btn {
  width: 28px;
  height: 28px;
  border-radius: 7px;
  display: grid;
  place-items: center;
  color: var(--text-3);
  transition: background 0.15s, color 0.15s;
}

.icon-btn:hover:not(:disabled) {
  background: var(--hover);
  color: var(--text);
}

.icon-btn:disabled {
  opacity: 0.4;
  cursor: default;
}

.body {
  padding: 16px 18px;
  display: flex;
  flex-direction: column;
  gap: 14px;
}

.from {
  display: flex;
  flex-direction: column;
  gap: 4px;
  padding: 9px 11px;
  border-radius: 8px;
  background: var(--fill-soft);
  border: 1px solid var(--border);
}

.from .mono {
  font-size: 11.5px;
  color: var(--text-2);
}

.field {
  display: flex;
  flex-direction: column;
  gap: 6px;
}

.label {
  font-size: 12px;
  font-weight: 600;
  color: var(--text-2);
}

.row {
  display: flex;
  gap: 8px;
}

.row .input {
  flex: 1;
  min-width: 0;
}

.input {
  width: 100%;
  height: 34px;
  padding: 0 10px;
  border-radius: 8px;
  background: var(--input-bg);
  border: 1px solid var(--border);
  color: var(--text);
  font-size: 12.5px;
  transition: border-color 0.15s, box-shadow 0.15s;
}

.input:focus {
  outline: none;
  border-color: var(--accent-line);
  box-shadow: 0 0 0 2px var(--accent-ring);
}

.hint {
  font-size: 11px;
  color: var(--text-3);
  line-height: 1.6;
}

.check {
  align-self: flex-start;
}

.plan {
  display: flex;
  flex-direction: column;
  gap: 7px;
  padding: 11px 12px;
  border-radius: 9px;
  /* 中性底而不是主色底：这一块是「预检信息」，不是强调也不是警告。
     用 --accent-soft 的话，在红色主题下看着像报错。 */
  background: var(--fill-soft);
  border: 1px solid var(--border);
}

.plan-row {
  display: flex;
  justify-content: space-between;
  gap: 12px;
  font-size: 12px;
  color: var(--text-2);
}

.plan-row strong {
  font-weight: 600;
  color: var(--text);
  text-align: right;
  word-break: break-word;
}

.plan-row strong.bad {
  color: var(--danger-text);
}

.plan-warn {
  display: flex;
  gap: 8px;
  font-size: 11.5px;
  line-height: 1.65;
  color: var(--warn-text, var(--text-2));
}

.progress-box {
  display: flex;
  flex-direction: column;
  gap: 7px;
}

.progress-head {
  display: flex;
  justify-content: space-between;
  font-size: 12px;
  color: var(--text-2);
}

.bar {
  height: 6px;
  border-radius: 999px;
  background: var(--fill);
  overflow: hidden;
}

.fill {
  display: block;
  height: 100%;
  border-radius: 999px;
  background: var(--accent);
  transition: width 0.18s linear;
}

.progress-meta {
  font-size: 11.5px;
  color: var(--text-3);
}

.progress-file {
  font-size: 11px;
  color: var(--text-3);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.done {
  display: flex;
  flex-direction: column;
  gap: 7px;
  padding: 11px 12px;
  border-radius: 9px;
  background: var(--fill-soft);
  border: 1px solid var(--border);
}

.done-head {
  display: flex;
  align-items: center;
  gap: 7px;
  font-size: 12.5px;
  font-weight: 600;
}

.done-path {
  font-size: 11.5px;
  color: var(--text-2);
  word-break: break-all;
}

.done-meta {
  font-size: 11.5px;
  color: var(--text-3);
  line-height: 1.6;
}

.error {
  display: flex;
  align-items: flex-start;
  gap: 7px;
  padding: 9px 11px;
  border-radius: 8px;
  background: var(--danger-soft);
  border: 1px solid var(--danger-line);
  color: var(--danger-text);
  font-size: 12px;
  line-height: 1.5;
}

.foot {
  display: flex;
  justify-content: flex-end;
  gap: 8px;
  padding: 12px 18px;
  border-top: 1px solid var(--border);
  background: var(--fill-soft);
}

.fade-up {
  animation: fade-up 0.2s cubic-bezier(0.2, 0.8, 0.3, 1) both;
}

@keyframes fade-up {
  from {
    opacity: 0;
    transform: translateY(10px) scale(0.99);
  }
}
</style>
