<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref } from "vue";
import Icon from "./Icon.vue";
import type { VerifySteps } from "@/types";
import {
  VERIFY_ALWAYS,
  VERIFY_STEPS,
  allSteps,
  isEveryStep,
  loadSteps,
  normalizeSteps,
  saveSteps,
  stepCount,
  type VerifyStepKey,
} from "@/verify-steps";

/**
 * 点「校验全部 MOD」先弹这个：勾要跑哪几项，再开始。
 *
 * 为什么不是简单一个确认框：一整套校验里，查工坊和 sha1 都挺贵（一个联网、
 * 一个整份读盘），用户常常只想其中一件事——比如只想知道「文件有没有被换过」，
 * 那就只勾 sha1，一条几毫秒，四千个 MOD 也就几十秒；反过来说，误勾了「查工坊」
 * 却只想算指纹，会白等一晚上的网络超时。
 *
 * 勾选结果记在 localStorage，下次打开还是这套。
 */
defineProps<{
  libraryName: string;
  /** 库里能校验的 MOD 数（给一句「要跑多少个」的预估） */
  count: number;
}>();

const emit = defineEmits<{
  (e: "close"): void;
  (e: "start", steps: VerifySteps): void;
}>();

const steps = ref<VerifySteps>(normalizeSteps(loadSteps()));

// 和其它对话框一致：Esc 关闭（这一步只是选项目，关掉不丢任何东西）
function onKey(e: KeyboardEvent) {
  if (e.key === "Escape") emit("close");
}
onMounted(() => window.addEventListener("keydown", onKey));
onUnmounted(() => window.removeEventListener("keydown", onKey));

const picked = computed(() => stepCount(steps.value));
const everything = computed(() => isEveryStep(steps.value));
const none = computed(() => picked.value === 0);

/** 网络项：勾了几个，用来提示「这一轮要联网几次」 */
const netCount = computed(
  () => VERIFY_STEPS.filter((s) => s.network && steps.value[s.key]).length,
);

/** 下拉项被依赖项关掉时置灰（不是隐藏：得让人知道「它需要先查工坊」） */
function blocked(key: VerifyStepKey): boolean {
  const def = VERIFY_STEPS.find((s) => s.key === key);
  return Boolean(def?.need && !steps.value[def.need]);
}

function toggle(key: VerifyStepKey) {
  if (blocked(key)) return;
  steps.value = normalizeSteps({ ...steps.value, [key]: !steps.value[key] });
}

function pickAll() {
  steps.value = allSteps();
}

function start() {
  if (none.value) return;
  saveSteps(steps.value);
  emit("start", { ...steps.value });
}
</script>

<template>
  <div class="mask" @click.self="emit('close')">
    <div class="dlg card" role="dialog" aria-modal="true" aria-label="选择校验项目">
      <header class="dlg-head">
        <div>
          <h3>校验整个库</h3>
          <p class="sub faint">
            库：{{ libraryName }} · 共 {{ count }} 个 MOD · 已勾 {{ picked }} 项
            <template v-if="netCount">（其中 {{ netCount }} 项要联网）</template>
          </p>
        </div>
        <button class="x" title="关闭" @click="emit('close')"><Icon name="x" :size="14" /></button>
      </header>

      <ul class="steps">
        <li
          v-for="(step, i) in VERIFY_STEPS"
          :key="step.key"
          class="step"
          :class="{ off: !steps[step.key], blocked: blocked(step.key) }"
        >
          <button
            class="box"
            role="checkbox"
            :aria-checked="steps[step.key]"
            :aria-label="step.title"
            :disabled="blocked(step.key)"
            @click="toggle(step.key)"
          >
            <Icon v-if="steps[step.key]" name="check" :size="12" />
          </button>

          <div class="txt">
            <div class="line">
              <span class="no">{{ i + 1 }}</span>
              <strong>{{ step.title }}</strong>
              <span v-if="step.network" class="tag net" title="要走网络：关掉代理时会很慢或直接失败">
                联网
              </span>
              <span v-else class="tag local">本地</span>
              <span v-if="blocked(step.key)" class="tag need">
                需要先勾「{{ VERIFY_STEPS.find((s) => s.key === step.need)?.title }}」
              </span>
            </div>
            <p class="detail">{{ step.detail }}</p>
          </div>
        </li>
      </ul>

      <p class="always">
        <Icon name="info" :size="12" />
        {{ VERIFY_ALWAYS }}
      </p>

      <footer class="dlg-foot">
        <button v-if="!everything" class="link" @click="pickAll">全选</button>
        <span v-else class="faint hint">这就是一整套校验（和右键「校验」一致）</span>
        <div class="foot-actions">
          <button class="btn btn-ghost" @click="emit('close')">取消</button>
          <button
            class="btn btn-primary"
            :disabled="none"
            :title="none ? '至少要勾一项' : '开始校验，进度在「下载」页'"
            @click="start"
          >
            <Icon name="verify" :size="14" />
            开始校验
          </button>
        </div>
      </footer>
    </div>
  </div>
</template>

<style scoped>
.mask {
  position: fixed;
  inset: 0;
  display: grid;
  place-items: center;
  background: rgba(10, 12, 16, 0.42);
  z-index: 62;
  padding: 24px;
}

.dlg {
  width: min(600px, 100%);
  max-height: min(84vh, 760px);
  display: flex;
  flex-direction: column;
  overflow: hidden;
  background: var(--panel);
  border: 1px solid var(--border);
  border-radius: 12px;
  box-shadow: 0 18px 50px rgba(0, 0, 0, 0.3);
}

.dlg-head {
  display: flex;
  align-items: flex-start;
  justify-content: space-between;
  gap: 12px;
  padding: 14px 16px 8px;
}

.dlg-head h3 {
  margin: 0;
  font-size: 15px;
  font-weight: 650;
}

.sub {
  margin: 3px 0 0;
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
  flex: none;
}

.x:hover {
  color: var(--text);
  background: var(--hover);
}

.steps {
  margin: 4px 0 0;
  padding: 0 16px;
  list-style: none;
  display: flex;
  flex-direction: column;
  gap: 2px;
  overflow: auto;
}

.step {
  display: flex;
  align-items: flex-start;
  gap: 10px;
  padding: 8px 8px;
  margin: 0 -8px;
  border-radius: 8px;
  transition: background 0.12s ease, opacity 0.12s ease;
}

.step:hover {
  background: var(--hover);
}

.step.off .txt strong {
  color: var(--text-3);
  font-weight: 550;
}

.step.off .detail {
  opacity: 0.55;
}

.step.blocked {
  opacity: 0.5;
}

.box {
  flex: none;
  width: 16px;
  height: 16px;
  margin-top: 1px;
  display: grid;
  place-items: center;
  border: 1.4px solid var(--border-strong);
  border-radius: 4px;
  background: var(--panel);
  color: #fff;
  cursor: pointer;
}

.step:not(.off):not(.blocked) .box {
  background: var(--accent);
  border-color: var(--accent);
}

.box:disabled {
  cursor: not-allowed;
}

.txt {
  flex: 1;
  min-width: 0;
}

.line {
  display: flex;
  align-items: center;
  gap: 7px;
  flex-wrap: wrap;
}

.no {
  display: grid;
  place-items: center;
  width: 15px;
  height: 15px;
  border-radius: 50%;
  background: var(--fill-soft);
  border: 1px solid var(--border);
  font-size: 9.5px;
  color: var(--text-3);
  flex: none;
}

.line strong {
  font-size: 12.5px;
  font-weight: 600;
}

.tag {
  font-size: 10px;
  padding: 0 5px;
  line-height: 15px;
  border-radius: 4px;
  border: 1px solid var(--border);
  color: var(--text-3);
  background: var(--fill-soft);
}

.tag.net {
  border-color: var(--accent-line);
  color: var(--accent);
  background: var(--accent-soft);
}

.tag.need {
  border-color: var(--danger-line, var(--border-strong));
  color: var(--danger);
  background: transparent;
}

.detail {
  margin: 3px 0 0;
  font-size: 11.5px;
  line-height: 1.6;
  color: var(--text-3);
}

.always {
  display: flex;
  align-items: flex-start;
  gap: 6px;
  margin: 8px 16px 0;
  padding: 7px 9px;
  border-radius: 7px;
  background: var(--fill-soft);
  border: 1px solid var(--border);
  font-size: 11px;
  line-height: 1.6;
  color: var(--text-3);
}

.dlg-foot {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 10px;
  padding: 12px 16px 14px;
  margin-top: 10px;
  border-top: 1px solid var(--border);
}

.hint {
  font-size: 11.5px;
}

.foot-actions {
  display: flex;
  gap: 8px;
  margin-left: auto;
}
</style>
