<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch } from "vue";
import Icon from "./Icon.vue";
import { imageDataOf } from "@/utils";

const props = defineProps<{
  /** 已抽出的帧，每项是 width×height 的 RGBA */
  frames: Uint8ClampedArray[];
  /** 与 frames 等长的保留标记 */
  keep: boolean[];
  width: number;
  height: number;
  fps: number;
  /** 源动画的原始帧率，用于提示「建议帧率」 */
  sourceFps: number;
  /** 源动画总帧数 */
  sourceFrames: number;
}>();

const emit = defineEmits<{
  (e: "update:keep", value: boolean[]): void;
  (e: "update:fps", value: number): void;
  (e: "close"): void;
}>();

/* ---------- 缩略图 ---------- */

const thumbs = ref<string[]>([]);
const THUMB = 104;

function buildThumbs(frames: Uint8ClampedArray[]) {
  const out: string[] = [];
  for (const px of frames) {
    const cv = document.createElement("canvas");
    cv.width = THUMB;
    cv.height = THUMB;
    const ctx = cv.getContext("2d");
    if (!ctx) {
      out.push("");
      continue;
    }
    // RGBA 是 width×height 的，先还原成同尺寸画布再缩放
    const src = document.createElement("canvas");
    src.width = props.width;
    src.height = props.height;
    src.getContext("2d")?.putImageData(imageDataOf(px, props.width, props.height), 0, 0);
    ctx.imageSmoothingQuality = "high";
    ctx.drawImage(src, 0, 0, THUMB, THUMB);
    out.push(cv.toDataURL("image/jpeg", 0.82));
  }
  thumbs.value = out;
}

watch(() => props.frames, buildThumbs, { immediate: true });

/* ---------- 保留标记 ---------- */

const flags = computed<boolean[]>(() => {
  const n = props.frames.length;
  const out = props.keep.slice(0, n);
  while (out.length < n) out.push(true);
  return out;
});

const keptCount = computed(() => flags.value.filter(Boolean).length);
const droppedCount = computed(() => flags.value.length - keptCount.value);

function setKeep(next: boolean[]) {
  emit("update:keep", next);
}

function toggle(index: number) {
  const next = flags.value.slice();
  next[index] = !next[index];
  setKeep(next);
}

/* ---------- 快捷操作 ---------- */

function keepAll() {
  setKeep(props.frames.map(() => true));
}
function dropAll() {
  setKeep(props.frames.map(() => false));
}
function invert() {
  setKeep(flags.value.map((k) => !k));
}
/** 隔一帧保留：索引 0、2、4… 留，1、3、5… 丢 */
function alternate() {
  setKeep(flags.value.map((_, i) => i % 2 === 0));
}

const headCount = ref(0);
function keepHead() {
  const n = headCount.value > 0 ? Math.min(headCount.value, props.frames.length) : Math.ceil(props.frames.length / 2);
  setKeep(flags.value.map((_, i) => i < n));
}

/** 建议播放帧率：直接沿用源动画帧率（抽帧是跳帧，不改变播放节奏） */
const suggestedFps = computed(() =>
  props.sourceFps > 0 ? Math.min(60, Math.max(1, Math.round(props.sourceFps))) : 0,
);

function useSuggested() {
  if (suggestedFps.value > 0) emit("update:fps", suggestedFps.value);
}

function onKey(e: KeyboardEvent) {
  if (e.key === "Escape") emit("close");
}
onMounted(() => window.addEventListener("keydown", onKey));
onBeforeUnmount(() => window.removeEventListener("keydown", onKey));

const ready = computed(() => props.frames.length > 0);
</script>

<template>
  <Teleport to="body">
    <div class="fp-overlay" @click.self="emit('close')">
      <div class="fp-dialog" role="dialog" aria-modal="true">
        <header class="fp-head">
          <div class="fp-title">
            <Icon name="image" :size="16" />
            <h2>逐帧挑选</h2>
            <span class="fp-chip">
              保留 {{ keptCount }} / {{ frames.length }}
              <template v-if="sourceFrames > 0"> · 源 {{ sourceFrames }} 帧</template>
            </span>
          </div>
          <button class="fp-close" title="关闭" @click="emit('close')">
            <Icon name="x" :size="14" />
          </button>
        </header>

        <div v-if="!ready" class="fp-empty">
          <p>还没有抽出任何帧。先打开「动图喷漆」并选一个 GIF / WebP。</p>
        </div>

        <template v-else>
          <!-- 固定列：每一帧横坐标永不变化，点击只在上下两行之间移动 -->
          <div class="fp-board">
            <div class="fp-lanes">
              <div class="fp-lane">
                <b>抛弃</b><em>{{ droppedCount }}</em>
              </div>
              <div class="fp-lane keep">
                <b>保留</b><em>{{ keptCount }}</em>
              </div>
            </div>

            <div class="fp-scroll">
              <div class="fp-track">
                <div v-for="(_, i) in frames" :key="i" class="fp-col">
                  <span class="fp-slot" />
                  <span class="fp-slot" />
                  <button
                    class="fp-frame"
                    :class="{ kept: flags[i] }"
                    :title="`第 ${i + 1} 帧 · 当前${flags[i] ? '保留' : '抛弃'}，点击${flags[i] ? '抛弃' : '保留'}`"
                    @click="toggle(i)"
                  >
                    <img :src="thumbs[i]" alt="" draggable="false" />
                    <span class="fp-no">{{ i + 1 }}</span>
                  </button>
                </div>
              </div>
            </div>
          </div>

          <footer class="fp-foot">
            <div class="fp-quick">
              <span class="fp-foot-label">快捷</span>
              <button class="fp-btn" @click="keepAll">全部保留</button>
              <button class="fp-btn" @click="dropAll">全部抛弃</button>
              <button class="fp-btn" @click="invert">反选</button>
              <button class="fp-btn" @click="alternate">隔一帧</button>
              <span class="fp-inline">
                前
                <input
                  v-model.number="headCount"
                  class="fp-input"
                  type="number"
                  min="1"
                  :max="frames.length"
                  :placeholder="String(Math.ceil(frames.length / 2))"
                />
                帧
                <button class="fp-btn" @click="keepHead">保留</button>
              </span>
            </div>

            <div class="fp-rate">
              <label class="fp-foot-label" for="fp-fps">播放帧率</label>
              <input
                id="fp-fps"
                class="fp-input wide"
                type="number"
                min="1"
                max="60"
                :value="fps"
                @input="emit('update:fps', Number(($event.target as HTMLInputElement).value) || 1)"
              />
              <span class="fp-unit">fps</span>
              <button
                v-if="suggestedFps > 0"
                class="fp-btn"
                :title="`源动画是 ${sourceFps} fps，按这个节奏播放`"
                @click="useSuggested"
              >
                用建议值 {{ suggestedFps }}
              </button>
              <span v-if="sourceFps > 0" class="fp-src">源动画 {{ sourceFps }} fps</span>
            </div>
          </footer>
        </template>
      </div>
    </div>
  </Teleport>
</template>

<style scoped>
.fp-overlay {
  position: fixed;
  inset: 0;
  z-index: 70;
  display: grid;
  place-items: center;
  padding: 24px;
  background: rgba(10, 12, 16, 0.42);
  backdrop-filter: blur(2px);
}

.fp-dialog {
  width: min(980px, 96vw);
  max-height: 86vh;
  display: flex;
  flex-direction: column;
  gap: 12px;
  padding: 16px 18px 14px;
  border-radius: 14px;
  border: 1px solid var(--line);
  background: var(--panel);
  box-shadow: 0 24px 60px rgba(8, 10, 14, 0.32);
  overflow: hidden;
}

.fp-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
}

.fp-title {
  display: flex;
  align-items: center;
  gap: 8px;
  color: var(--text);
}

.fp-title h2 {
  margin: 0;
  font-size: 14px;
  font-weight: 650;
}

.fp-chip {
  padding: 2px 8px;
  border-radius: 999px;
  background: var(--accent-soft);
  border: 1px solid var(--accent-line);
  color: var(--accent);
  font-size: 11px;
  font-variant-numeric: tabular-nums;
}

.fp-close {
  width: 26px;
  height: 26px;
  display: grid;
  place-items: center;
  border-radius: 7px;
  border: 1px solid transparent;
  background: transparent;
  color: var(--text-3);
}

.fp-close:hover {
  background: var(--fill);
  color: var(--text);
}

.fp-empty {
  padding: 28px 8px;
  text-align: center;
  color: var(--text-3);
  font-size: 12.5px;
}

/* ---------- 两行轨道 + 固定列 ---------- */

.fp-board {
  --cell: 72px;
  --gap: 10px;
  display: flex;
  gap: 10px;
  min-height: 0;
}

.fp-lanes {
  flex: 0 0 auto;
  display: flex;
  flex-direction: column;
  gap: var(--gap);
  padding-top: 2px;
}

.fp-lane {
  height: var(--cell);
  width: 52px;
  display: flex;
  flex-direction: column;
  align-items: flex-end;
  justify-content: center;
  gap: 2px;
  padding-right: 4px;
  color: var(--text-3);
  font-size: 11px;
  border-right: 1px solid var(--line-soft);
}

.fp-lane b {
  font-weight: 600;
  color: var(--text-2);
}

.fp-lane.keep b {
  color: var(--ok);
}

.fp-lane em {
  font-style: normal;
  font-variant-numeric: tabular-nums;
  font-size: 10.5px;
}

.fp-scroll {
  flex: 1 1 auto;
  overflow-x: auto;
  overflow-y: hidden;
  padding: 2px 2px 6px;
  scrollbar-width: thin;
}

.fp-track {
  display: flex;
  gap: 8px;
  width: max-content;
}

/* 一列 = 一帧：横坐标固定，上下由 transform 决定 */
.fp-col {
  position: relative;
  flex: 0 0 auto;
  width: var(--cell);
  height: calc(var(--cell) * 2 + var(--gap));
  display: flex;
  flex-direction: column;
  gap: var(--gap);
}

.fp-slot {
  height: var(--cell);
  border-radius: 9px;
  border: 1px dashed var(--line-soft);
  background: var(--fill-soft);
}

.fp-frame {
  position: absolute;
  top: 0;
  left: 0;
  width: var(--cell);
  height: var(--cell);
  padding: 0;
  border-radius: 9px;
  border: 1px solid var(--line);
  background: var(--fill-soft);
  overflow: hidden;
  transform: translateY(0);
  transition: transform 0.26s cubic-bezier(0.34, 1.28, 0.64, 1), border-color 0.18s ease,
    box-shadow 0.18s ease, opacity 0.18s ease, filter 0.18s ease;
}

/* 保留 = 滑到第二行 */
.fp-frame.kept {
  transform: translateY(calc(var(--cell) + var(--gap)));
  border-color: var(--ok-line);
}

.fp-frame img {
  width: 100%;
  height: 100%;
  object-fit: cover;
  display: block;
  transition: filter 0.18s ease, opacity 0.18s ease;
}

/* 抛弃态：灰度表示「不写进贴图」 */
.fp-frame:not(.kept) img {
  filter: grayscale(1);
  opacity: 0.5;
}

.fp-frame:hover {
  border-color: var(--accent-line);
  box-shadow: 0 6px 14px rgba(10, 12, 16, 0.16);
}

.fp-frame:active {
  box-shadow: 0 2px 6px rgba(10, 12, 16, 0.2);
}

.fp-no {
  position: absolute;
  left: 3px;
  bottom: 3px;
  padding: 0 4px;
  border-radius: 4px;
  background: rgba(8, 10, 14, 0.58);
  color: #fff;
  font-size: 9.5px;
  line-height: 14px;
  font-variant-numeric: tabular-nums;
}

/* ---------- 底部快捷栏 ---------- */

.fp-foot {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 10px 18px;
  padding-top: 2px;
}

.fp-quick,
.fp-rate {
  display: flex;
  align-items: center;
  gap: 7px;
  flex-wrap: wrap;
}

.fp-rate {
  margin-left: auto;
}

.fp-foot-label {
  font-size: 11px;
  color: var(--text-3);
}

.fp-inline {
  display: inline-flex;
  align-items: center;
  gap: 5px;
  font-size: 11px;
  color: var(--text-3);
}

.fp-btn {
  height: 26px;
  padding: 0 9px;
  border-radius: 7px;
  border: 1px solid var(--line);
  background: var(--panel);
  color: var(--text-2);
  font-size: 11.5px;
  transition: border-color 0.15s ease, color 0.15s ease, background 0.15s ease;
}

.fp-btn:hover {
  border-color: var(--border-strong);
  color: var(--text);
  background: var(--fill-soft);
}

.fp-input {
  width: 52px;
  height: 26px;
  padding: 0 6px;
  border-radius: 7px;
  border: 1px solid var(--line);
  background: var(--panel);
  color: var(--text);
  font-size: 11.5px;
  font-variant-numeric: tabular-nums;
}

.fp-input.wide {
  width: 62px;
}

.fp-unit,
.fp-src {
  font-size: 11px;
  color: var(--text-3);
}
</style>
