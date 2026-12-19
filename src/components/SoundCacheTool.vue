<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref, watch } from "vue";
import { api, onSoundCacheProgress, pickDirectory, toMessage } from "@/api";
import Icon from "@/components/Icon.vue";
import SoundCacheAnalyzer from "@/components/SoundCacheAnalyzer.vue";
import { useToast } from "@/composables/useToast";
import { formatBytes } from "@/utils";
import type { SoundCacheAnalysis, SoundCacheProgress, SoundCacheResult } from "@/types";

/**
 * 工具箱「音效缓存」：选一个目录，按目录里的 wav / mp3 重建 sound.cache，
 * 或解码查看已有 sound.cache 的详细内容。
 *
 * 目录可以选 MOD 根目录（下面有 sound 子目录），也可以直接选 sound 目录。
 * 重建只写 sound.cache，不动音频文件。口型附加数据只从 WAV 内嵌的 VDAT 块解析并
 * 编译，不读取已有缓存；没有 VDAT 的 WAV 不写口型数据。
 */
const props = defineProps<{
  /** VPK 工具预览 sound.cache 时跳转过来：直接打开 VPK 里的这个条目 */
  preset?: { vpk?: { path: string; entry: string }; dir?: string; seq: number } | null;
}>();
const emit = defineEmits<{ consumed: [] }>();

const toast = useToast();
const STORAGE_KEY = "saferoom.soundcache.dir";
const VIEW_KEY = "saferoom.soundcache.view";

type View = "build" | "analyze";

function readView(): View {
  try {
    return localStorage.getItem(VIEW_KEY) === "analyze" ? "analyze" : "build";
  } catch {
    return "build";
  }
}

const view = ref<View>(readView());
const viewIndex = computed(() => (view.value === "build" ? 0 : 1));

/**
 * 页签切换动画：构建 → 分析从右侧滑入，分析 → 构建从左侧滑入。
 * v-show 的两个面板都留在 DOM 里（构建结果、分析筛选不会丢），所以只在切换的
 * 那一瞬间给新面板挂上动画类，等动画跑完再摘掉。
 */
type PaneAnim = "" | "left" | "right";
const paneAnim = ref<PaneAnim>("");
let paneAnimTimer: number | null = null;

watch(view, (next) => {
  paneAnim.value = next === "analyze" ? "right" : "left";
  if (paneAnimTimer !== null) window.clearTimeout(paneAnimTimer);
  paneAnimTimer = window.setTimeout(() => {
    paneAnim.value = "";
    paneAnimTimer = null;
  }, 240);
});

function setView(next: View) {
  view.value = next;
  try {
    localStorage.setItem(VIEW_KEY, next);
  } catch {
    // 写不进去不影响使用
  }
}

const dir = ref("");
/** 从 VPK 工具跳转过来时的来源（与 dir 二选一，vpk 优先） */
const vpkSource = ref<{ path: string; entry: string } | null>(null);
const sourcePath = computed(() => {
  const v = vpkSource.value;
  return v ? `${v.path} › ${v.entry}` : dir.value;
});
const busy = ref(false);
const error = ref("");
const result = ref<SoundCacheResult | null>(null);
const progress = ref<SoundCacheProgress | null>(null);

function applyPreset() {
  const p = props.preset;
  if (!p || !p.seq) return;
  if (p.vpk) {
    // 只清掉当前显示的目录，不动 localStorage 里记住的目录：下次正常打开还能恢复
    dir.value = "";
    vpkSource.value = { ...p.vpk };
    setView("analyze");
  } else if (p.dir) {
    vpkSource.value = null;
    dir.value = p.dir;
    try {
      localStorage.setItem(STORAGE_KEY, p.dir);
    } catch {
      // 写不进去不影响使用
    }
    setView("analyze");
  }
  // 让父组件清掉这份一次性预设：之后用户再点「音效缓存」页签，不应又跳回这个 VPK 来源
  emit("consumed");
}

watch(() => props.preset?.seq ?? 0, (seq) => {
  if (seq) applyPreset();
});

/* ---------- 构建页右侧：当前目录缓存概览 ---------- */

const cacheOverview = ref<SoundCacheAnalysis | null>(null);
const overviewBusy = ref(false);
const overviewError = ref("");
let overviewToken = 0;

const overviewMissing = computed(
  () => !!overviewError.value && overviewError.value.includes("找不到 sound.cache"),
);

async function refreshOverview() {
  const target = dir.value;
  const token = ++overviewToken;
  cacheOverview.value = null;
  overviewError.value = "";
  if (!target) {
    overviewBusy.value = false;
    return;
  }
  overviewBusy.value = true;
  try {
    const res = await api.soundCacheAnalyze(target);
    if (token !== overviewToken) return;
    // 侧栏只要汇总数字，条目数组丢掉省内存
    cacheOverview.value = { ...res, entries: [] };
  } catch (err) {
    if (token !== overviewToken) return;
    overviewError.value = toMessage(err);
  } finally {
    if (token === overviewToken) overviewBusy.value = false;
  }
}

watch(dir, () => {
  result.value = null;
  error.value = "";
  progress.value = null;
  void refreshOverview();
});

/* ---------- 重建进度 ---------- */

const progressPercent = computed(() => {
  const p = progress.value;
  if (!p || p.total <= 0) return 0;
  return Math.min(100, Math.round((p.done / p.total) * 100));
});

let stopProgress: (() => void) | null = null;

onMounted(async () => {
  // 跳转来源只消费一次：先应用预设，再决定要不要读上次记住的目录
  applyPreset();
  const saved = localStorage.getItem(STORAGE_KEY);
  // 已经从 VPK 跳转过来时别让上次记住的目录把来源顶掉
  if (saved && !vpkSource.value) dir.value = saved; // watch(dir) 会去刷新右侧缓存概览
  try {
    stopProgress = await onSoundCacheProgress((p) => {
      if (busy.value) progress.value = p;
    });
  } catch {
    // 浏览器预览没有事件，不影响按钮本身
  }
});

onUnmounted(() => {
  stopProgress?.();
  if (paneAnimTimer !== null) window.clearTimeout(paneAnimTimer);
});

function formatDate(ms: number): string {
  const d = new Date(ms);
  if (Number.isNaN(d.getTime())) return "";
  const pad = (n: number) => String(n).padStart(2, "0");
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())} ${pad(d.getHours())}:${pad(d.getMinutes())}`;
}

async function chooseDir() {
  if (busy.value) return;
  try {
    const picked = await pickDirectory("选择要重建或分析 sound.cache 的目录");
    if (!picked) return;
    vpkSource.value = null;
    dir.value = picked;
    localStorage.setItem(STORAGE_KEY, picked);
  } catch (err) {
    error.value = toMessage(err);
  }
}

function clearDir() {
  if (busy.value) return;
  vpkSource.value = null;
  dir.value = "";
  localStorage.removeItem(STORAGE_KEY);
}

async function rebuild() {
  if (!dir.value || busy.value) return;
  busy.value = true;
  error.value = "";
  result.value = null;
  progress.value = { done: 0, total: 0, current: "" };
  try {
    const res = await api.soundCacheRebuild(dir.value);
    result.value = res;
    toast.success(`已重建 sound.cache：${res.entries} 条`);
    void refreshOverview();
  } catch (err) {
    error.value = toMessage(err);
    toast.error(error.value);
  } finally {
    busy.value = false;
    progress.value = null;
  }
}
</script>

<template>
  <div class="card panel sc">
    <div class="panel-head sc-head">
      <div class="sc-head-left">
        <h2>
          <Icon name="audio" :size="15" />
          音效缓存
        </h2>
        <!-- 和工坊页一样的分段页签：白色底块跟着选中项平移 -->
        <div class="sc-tabs" role="tablist" aria-label="音效缓存页面">
          <span
            class="sc-tab-glider"
            aria-hidden="true"
            :style="{ transform: `translateX(${viewIndex * 100}%)` }"
          />
          <button
            class="sc-tab"
            :class="{ on: view === 'build' }"
            type="button"
            role="tab"
            :aria-selected="view === 'build'"
            @click="setView('build')"
          >
            <Icon name="refresh" :size="13" />
            构建
          </button>
          <button
            class="sc-tab"
            :class="{ on: view === 'analyze' }"
            type="button"
            role="tab"
            :aria-selected="view === 'analyze'"
            @click="setView('analyze')"
          >
            <Icon name="search" :size="13" />
            分析
          </button>
        </div>
      </div>
    </div>

    <!-- 两个页签共用同一个来源（目录或 VPK 里的 sound.cache） -->
    <div class="sc-pick">
      <div class="sc-path" :title="sourcePath">
        <Icon :name="vpkSource ? 'vpk' : 'folder'" :size="14" />
        <span v-if="sourcePath" class="mono">{{ sourcePath }}</span>
        <span v-else class="faint">还没有选择目录</span>
      </div>
      <button class="btn btn-ghost btn-sm" type="button" :disabled="busy" @click="chooseDir">
        <Icon name="folder" :size="13" />
        选择目录
      </button>
      <button
        v-if="dir || vpkSource"
        class="btn btn-ghost btn-sm"
        type="button"
        :disabled="busy"
        @click="clearDir"
      >
        <Icon name="x" :size="13" />
        清除
      </button>
    </div>

    <!-- ================= 构建 ================= -->
    <div
      v-show="view === 'build'"
      class="sc-view sc-build"
      :class="{ 'sc-pane-left': paneAnim === 'left' }"
    >
      <div class="sc-main">
        <p class="sc-lead">
          选一个 MOD 根目录（下面有 <code>sound</code> 子目录），或直接选 <code>sound</code> 目录。
          扫描其中的 <code>.wav</code> / <code>.mp3</code>，按 L4D2 的二进制格式重建
          <code>sound.cache</code>；只写缓存文件，不会改动音频本身。口型数据从 WAV 内嵌的
          <code>VDAT</code> 块解析写入，不读取旧缓存。
        </p>

        <div class="sc-actions">
          <button class="btn btn-sm" type="button" :disabled="!dir || busy" @click="rebuild">
            <Icon name="refresh" :size="14" :class="{ spin: busy }" />
            {{ busy ? "正在重建…" : "重建 sound.cache" }}
          </button>
          <span class="faint">支持 8/16-bit PCM WAV 与 MP3；不支持的音频会列在结果里</span>
        </div>

        <!-- 重建进度 -->
        <div v-if="busy" class="sc-progress" role="status" aria-live="polite">
          <div class="sc-progress-top">
            <span class="sc-progress-label">
              <Icon name="refresh" :size="13" class="spin" />
              {{ progress && progress.total > 0 ? "正在重建 sound.cache" : "正在扫描目录…" }}
            </span>
            <span v-if="progress && progress.total > 0" class="sc-progress-count mono">
              {{ progress.done }} / {{ progress.total }} · {{ progressPercent }}%
            </span>
          </div>
          <div
            class="sc-bar"
            :class="{ indeterminate: !progress || progress.total <= 0 }"
            role="progressbar"
            :aria-valuemin="0"
            :aria-valuemax="100"
            :aria-valuenow="progressPercent"
          >
            <i
              class="sc-bar-fill"
              :style="{ width: progress && progress.total > 0 ? `${progressPercent}%` : '100%' }"
            />
          </div>
          <div class="sc-progress-file mono" :title="progress?.current || ''">
            <template v-if="progress?.current">{{ progress.current }}</template>
            <template v-else-if="progress && progress.total > 0">准备写入缓存文件…</template>
            <template v-else>正在收集音频文件列表…</template>
          </div>
        </div>

        <div v-if="error" class="sc-error">
          <Icon name="alert" :size="14" />
          <span>{{ error }}</span>
        </div>

        <div v-if="result" class="sc-result">
          <div class="sc-result-head">
            <Icon name="check" :size="15" />
            已生成 <code class="mono">{{ result.entries }}</code> 条缓存记录
          </div>

          <div class="sc-stats">
            <span class="sc-stat">
              <b>{{ result.wavFiles }}</b> 个 WAV
            </span>
            <span class="sc-stat">
              <b>{{ result.mp3Files }}</b> 个 MP3
            </span>
            <span class="sc-stat">
              <b>{{ result.entries }}</b> 条写入
            </span>
            <span class="sc-stat">
              <b>{{ formatBytes(result.bytes) }}</b> 缓存大小
            </span>
            <span v-if="result.skipped.length" class="sc-stat is-warn">
              <b>{{ result.skipped.length }}</b> 个跳过
            </span>
          </div>

          <div class="sc-out">
            <span class="faint">输出</span>
            <code class="mono">{{ result.cachePath }}</code>
          </div>

          <p v-if="result.generatedExtras" class="sc-note">
            已从 WAV 内嵌 VDAT 写入 {{ result.generatedExtras }} 条口型附加数据。
          </p>

          <div v-if="result.skipped.length" class="sc-skips">
            <div class="sc-skips-title">跳过的文件</div>
            <div v-for="s in result.skipped" :key="s.path" class="sc-skip-row">
              <span class="mono sc-skip-path" :title="s.path">{{ s.path }}</span>
              <span class="faint">{{ s.reason }}</span>
            </div>
          </div>

          <div class="sc-result-foot">
            <button class="btn btn-ghost btn-sm" type="button" @click="setView('analyze')">
              <Icon name="search" :size="13" />
              去「分析」查看缓存内容
            </button>
          </div>
        </div>

        <!-- 空闲时给一点引导，别让页面空着 -->
        <div v-if="!busy && !result && !error" class="sc-steps">
          <div class="sc-step">
            <span class="sc-step-no mono">1</span>
            <div>
              <strong>选择目录</strong>
              <p>选 MOD 根目录或 <code>sound</code> 目录，右侧会读取现有 <code>sound.cache</code> 概览。</p>
            </div>
          </div>
          <div class="sc-step">
            <span class="sc-step-no mono">2</span>
            <div>
              <strong>重建缓存</strong>
              <p>逐个解析 WAV / MP3 并编译口型数据，进度条会显示当前处理的文件。</p>
            </div>
          </div>
          <div class="sc-step">
            <span class="sc-step-no mono">3</span>
            <div>
              <strong>分析验证</strong>
              <p>切到「分析」解码生成的缓存，按条目查看格式、时长与音素时间轴。</p>
            </div>
          </div>
        </div>
      </div>

      <aside class="sc-side">
        <section class="sc-side-card">
          <div class="sc-side-title">
            <Icon name="file" :size="13" />
            当前目录缓存
          </div>
          <template v-if="vpkSource">
            <p class="sc-side-empty">
              正在分析 VPK 里的 <code>sound.cache</code>，切到「分析」页查看。
            </p>
          </template>
          <template v-else-if="!dir">
            <p class="sc-side-empty">还没有选择目录。</p>
          </template>
          <template v-else-if="overviewBusy && !cacheOverview">
            <p class="sc-side-empty">正在读取 sound.cache…</p>
          </template>
          <template v-else-if="cacheOverview">
            <div class="sc-ov-path mono" :title="cacheOverview.cachePath">
              {{ cacheOverview.cachePath }}
            </div>
            <div class="sc-ov-grid">
              <div>
                <b>{{ cacheOverview.entryCount }}</b>
                <span>条目</span>
              </div>
              <div>
                <b>{{ cacheOverview.wavCount }}</b>
                <span>WAV</span>
              </div>
              <div>
                <b>{{ cacheOverview.mp3Count }}</b>
                <span>MP3</span>
              </div>
              <div>
                <b>{{ cacheOverview.extraCount }}</b>
                <span>带口型</span>
              </div>
            </div>
            <div class="sc-ov-meta">
              <span>{{ formatBytes(cacheOverview.cacheSize) }}</span>
              <span v-if="cacheOverview.modifiedMs">{{ formatDate(cacheOverview.modifiedMs) }}</span>
            </div>
            <button
              class="btn btn-ghost btn-sm sc-ov-btn"
              type="button"
              @click="setView('analyze')"
            >
              <Icon name="search" :size="13" />
              在「分析」里查看
            </button>
          </template>
          <template v-else>
            <p class="sc-side-empty">
              <template v-if="overviewMissing">
                该目录还没有 <code>sound.cache</code>，重建后会生成。
              </template>
              <template v-else>{{ overviewError || "读取失败" }}</template>
            </p>
          </template>
        </section>

        <section class="sc-side-card">
          <div class="sc-side-title">
            <Icon name="info" :size="13" />
            重建说明
          </div>
          <ul class="sc-tips">
            <li>扫描目录里的 <code>.wav</code> / <code>.mp3</code>，按路径 ASCII 升序写入缓存。</li>
            <li>支持 8/16-bit PCM WAV 与 MP3；不支持的音频会被跳过并列在结果里。</li>
            <li>口型数据从 WAV 内嵌的 <code>VDAT</code> 块编译，不读取旧缓存。</li>
            <li>只写入 <code>sound.cache</code>，不会改动音频文件本身。</li>
            <li>写入采用临时文件替换，中途失败不会破坏原有缓存。</li>
          </ul>
        </section>
      </aside>
    </div>

    <!-- ================= 分析 ================= -->
    <SoundCacheAnalyzer
      v-show="view === 'analyze'"
      :dir="dir"
      :vpk="vpkSource"
      :active="view === 'analyze'"
      :class="{ 'sc-pane-right': paneAnim === 'right' }"
    />
  </div>
</template>

<style scoped>
.panel-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 10px;
  margin-bottom: 10px;
}

.panel-head h2 {
  display: flex;
  align-items: center;
  gap: 6px;
  font-size: 13px;
  font-weight: 600;
  letter-spacing: 0.3px;
}

.sc-head {
  flex: 0 0 auto;
  flex-wrap: wrap;
  row-gap: 8px;
}

.sc-head-left {
  display: flex;
  align-items: center;
  gap: 14px;
  flex-wrap: wrap;
}

/* 和工坊页一样的凹槽分段控件 + 滑动底块 */
.sc-tabs {
  position: relative;
  display: flex;
  padding: 3px;
  border-radius: var(--radius-sm);
  border: 1px solid var(--border);
  background: var(--panel-2);
}

.sc-tab-glider {
  position: absolute;
  top: 3px;
  bottom: 3px;
  left: 3px;
  width: calc((100% - 6px) / 2);
  border-radius: calc(var(--radius-sm) - 2px);
  background: var(--panel);
  box-shadow: 0 1px 3px rgba(20, 24, 33, 0.08);
  transition: transform 0.24s cubic-bezier(0.34, 0.16, 0.24, 1);
  pointer-events: none;
}

.sc-tab {
  position: relative;
  z-index: 1;
  flex: 1 1 0;
  display: inline-flex;
  align-items: center;
  justify-content: center;
  gap: 5px;
  height: 26px;
  padding: 0 14px;
  border: none;
  border-radius: calc(var(--radius-sm) - 2px);
  background: transparent;
  color: var(--text-2);
  font-size: 12px;
  white-space: nowrap;
  cursor: pointer;
  transition: color 0.24s;
}

.sc-tab:hover {
  color: var(--text);
}

.sc-tab.on {
  color: var(--accent-text);
  font-weight: 500;
}

.sc {
  flex: 1 1 auto;
  min-height: 0;
  display: flex;
  flex-direction: column;
  padding: 15px 16px 16px;
}

.sc-lead {
  margin-bottom: 12px;
  font-size: 11px;
  line-height: 1.75;
  color: var(--text-3);
}

.sc-lead code,
.sc-result-head code,
.sc-out code,
.sc-steps code,
.sc-side code {
  font-family: var(--mono);
  font-size: 10.5px;
  color: var(--text-2);
}

.sc-pick {
  display: flex;
  align-items: center;
  gap: 8px;
  flex-wrap: wrap;
  margin-bottom: 12px;
  flex: 0 0 auto;
}

.sc-path {
  flex: 1 1 300px;
  min-width: 0;
  display: flex;
  align-items: center;
  gap: 7px;
  height: 32px;
  padding: 0 10px;
  border: 1px solid var(--border);
  border-radius: 8px;
  background: var(--input-bg);
  color: var(--text-3);
  font-size: 11px;
}

.sc-path .mono {
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  color: var(--text-2);
}

.sc-view {
  flex: 1 1 auto;
  min-height: 0;
  overflow-y: auto;
  padding-right: 2px;
}

/* 页签切换：新面板从对应方向淡入滑入；滑块动效在 .sc-tab-glider 上 */
.sc-pane-left {
  animation: sc-pane-left 0.24s cubic-bezier(0.22, 0.61, 0.36, 1) both;
}

.sc-pane-right {
  animation: sc-pane-right 0.24s cubic-bezier(0.22, 0.61, 0.36, 1) both;
}

@keyframes sc-pane-left {
  from {
    opacity: 0;
    transform: translateX(-12px);
  }
  to {
    opacity: 1;
    transform: translateX(0);
  }
}

@keyframes sc-pane-right {
  from {
    opacity: 0;
    transform: translateX(12px);
  }
  to {
    opacity: 1;
    transform: translateX(0);
  }
}

@media (prefers-reduced-motion: reduce) {
  .sc-pane-left,
  .sc-pane-right {
    animation: none;
  }
}

.sc-build {
  display: grid;
  grid-template-columns: minmax(0, 1fr) 270px;
  gap: 14px;
  align-items: start;
}

@media (max-width: 980px) {
  .sc-build {
    grid-template-columns: minmax(0, 1fr);
  }
}

.sc-main {
  min-width: 0;
}

.sc-actions {
  display: flex;
  align-items: center;
  gap: 10px;
  flex-wrap: wrap;
  margin-bottom: 12px;
  font-size: 11px;
}

.sc-actions .btn {
  flex: 0 0 auto;
}

.spin {
  animation: sc-spin 0.9s linear infinite;
}

@keyframes sc-spin {
  to {
    transform: rotate(360deg);
  }
}

/* ---------- 进度 ---------- */

.sc-progress {
  margin-bottom: 12px;
  padding: 11px 12px;
  border: 1px solid var(--border);
  border-radius: 10px;
  background: var(--panel-2);
}

.sc-progress-top {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 10px;
  margin-bottom: 8px;
  font-size: 11.5px;
}

.sc-progress-label {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  color: var(--text-2);
  font-weight: 500;
}

.sc-progress-count {
  flex: 0 0 auto;
  font-size: 10.5px;
  color: var(--text-3);
}

.sc-bar {
  position: relative;
  height: 6px;
  border-radius: 999px;
  background: var(--border);
  overflow: hidden;
}

.sc-bar-fill {
  display: block;
  height: 100%;
  border-radius: inherit;
  background: var(--accent, var(--accent-text));
  transition: width 0.12s linear;
}

.sc-bar.indeterminate .sc-bar-fill {
  width: 40% !important;
  animation: sc-indeterminate 1.1s ease-in-out infinite;
}

@keyframes sc-indeterminate {
  0% {
    transform: translateX(-110%);
  }
  100% {
    transform: translateX(260%);
  }
}

.sc-progress-file {
  margin-top: 8px;
  min-height: 15px;
  font-size: 10.5px;
  color: var(--text-3);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

/* ---------- 错误 / 结果 ---------- */

.sc-error {
  display: flex;
  align-items: flex-start;
  gap: 7px;
  margin-bottom: 12px;
  padding: 9px 11px;
  border: 1px solid color-mix(in srgb, var(--danger) 35%, transparent);
  border-radius: 9px;
  background: var(--danger-soft);
  color: var(--danger);
  font-size: 11.5px;
  line-height: 1.6;
}

.sc-result {
  margin-bottom: 12px;
  padding: 12px 13px;
  border: 1px solid var(--border);
  border-radius: 10px;
  background: var(--panel-2);
}

.sc-result-head {
  display: flex;
  align-items: center;
  gap: 6px;
  margin-bottom: 10px;
  font-size: 12px;
  font-weight: 600;
  color: var(--text);
}

.sc-result-head .icon {
  color: var(--ok);
}

.sc-stats {
  display: flex;
  flex-wrap: wrap;
  gap: 6px 8px;
  margin-bottom: 10px;
}

.sc-stat {
  display: inline-flex;
  align-items: baseline;
  gap: 4px;
  padding: 4px 9px;
  border: 1px solid var(--border);
  border-radius: 7px;
  background: var(--panel);
  font-size: 11px;
  color: var(--text-3);
}

.sc-stat b {
  font-weight: 600;
  color: var(--text-2);
}

.sc-stat.is-warn b {
  color: var(--danger);
}

.sc-out {
  display: flex;
  align-items: baseline;
  gap: 8px;
  min-width: 0;
  font-size: 11px;
}

.sc-out code {
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.sc-note {
  margin-top: 8px;
  font-size: 11px;
  color: var(--text-3);
}

.sc-skips {
  margin-top: 10px;
  padding-top: 9px;
  border-top: 1px dashed var(--border);
}

.sc-skips-title {
  margin-bottom: 6px;
  font-size: 11px;
  font-weight: 600;
  color: var(--text-2);
}

.sc-skip-row {
  display: flex;
  gap: 8px;
  min-width: 0;
  padding: 2px 0;
  font-size: 10.5px;
}

.sc-skip-path {
  flex: 0 1 auto;
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  color: var(--text-2);
}

.sc-result-foot {
  margin-top: 10px;
  padding-top: 9px;
  border-top: 1px dashed var(--border);
}

/* ---------- 空闲步骤 ---------- */

.sc-steps {
  display: grid;
  gap: 8px;
}

.sc-step {
  display: flex;
  align-items: flex-start;
  gap: 10px;
  padding: 9px 11px;
  border: 1px dashed var(--border);
  border-radius: 9px;
  background: color-mix(in srgb, var(--panel-2) 60%, transparent);
}

.sc-step-no {
  flex: 0 0 auto;
  display: inline-flex;
  align-items: center;
  justify-content: center;
  width: 20px;
  height: 20px;
  border-radius: 50%;
  background: var(--panel);
  border: 1px solid var(--border);
  font-size: 10.5px;
  color: var(--text-3);
}

.sc-step strong {
  display: block;
  margin-bottom: 2px;
  font-size: 11.5px;
  font-weight: 600;
  color: var(--text-2);
}

.sc-step p {
  font-size: 11px;
  line-height: 1.6;
  color: var(--text-3);
}

/* ---------- 右侧栏 ---------- */

.sc-side {
  display: flex;
  flex-direction: column;
  gap: 10px;
  min-width: 0;
}

.sc-side-card {
  padding: 11px 12px;
  border: 1px solid var(--border);
  border-radius: 10px;
  background: var(--panel-2);
}

.sc-side-title {
  display: flex;
  align-items: center;
  gap: 6px;
  margin-bottom: 8px;
  font-size: 11.5px;
  font-weight: 600;
  color: var(--text-2);
}

.sc-side-empty {
  font-size: 11px;
  line-height: 1.65;
  color: var(--text-3);
}

.sc-ov-path {
  margin-bottom: 8px;
  font-size: 10.5px;
  color: var(--text-3);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.sc-ov-grid {
  display: grid;
  grid-template-columns: repeat(4, minmax(0, 1fr));
  gap: 6px;
  margin-bottom: 8px;
}

.sc-ov-grid > div {
  display: flex;
  flex-direction: column;
  align-items: center;
  gap: 2px;
  padding: 6px 2px;
  border: 1px solid var(--border);
  border-radius: 7px;
  background: var(--panel);
}

.sc-ov-grid b {
  font-size: 12px;
  font-weight: 600;
  color: var(--text);
}

.sc-ov-grid span {
  font-size: 10px;
  color: var(--text-3);
}

.sc-ov-meta {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  margin-bottom: 8px;
  font-size: 10.5px;
  color: var(--text-3);
}

.sc-ov-btn {
  width: 100%;
  justify-content: center;
}

.sc-tips {
  margin: 0;
  padding-left: 16px;
  display: grid;
  gap: 5px;
  font-size: 11px;
  line-height: 1.6;
  color: var(--text-3);
}

.sc-tips li::marker {
  color: var(--text-3);
}
</style>
