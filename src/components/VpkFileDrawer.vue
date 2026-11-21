<script setup lang="ts">
import { computed, ref, watch } from "vue";
import Icon from "@/components/Icon.vue";
import SlideThumb from "@/components/SlideThumb.vue";
import { useToast } from "@/composables/useToast";
import type { VpkEntryView } from "@/types";
import { formatBytes } from "@/utils";

const props = defineProps<{
  entry: VpkEntryView | null;
  loading: boolean;
  /**
   * 嵌在页面里当预览面板，而不是从右边滑出抽屉。
   *
   * 工具箱的 VPK 页右侧本来就空着，点开一个文件再盖住半屏既不必要、也挡住结构树；
   * 这里只换外层容器和位置，内容渲染完全一样。
   */
  inline?: boolean;
}>();

const emit = defineEmits<{ close: [] }>();
const toast = useToast();

const KIND_LABEL: Record<string, string> = {
  kv: "键值文件",
  text: "文本",
  image: "图片",
  audio: "音频",
  binary: "二进制",
};

/** 图片点一下看原尺寸（抽屉只有 440px 宽，封面基本都看不全） */
const zoomed = ref(false);
/** `<img>` / `<audio>` 解不开时给一句人话，而不是留一块空白 */
const broken = ref(false);

watch(
  () => props.entry?.path,
  () => {
    zoomed.value = false;
    broken.value = false;
  },
);

const mediaSize = computed(() => {
  const m = props.entry?.media;
  if (!m?.width || !m.height) return "";
  return `${m.width} × ${m.height}`;
});

/** addoninfo.txt 里的键名都是 Valve 的缩写，翻译一下更好读 */
const LABELS: Record<string, string> = {
  addonSteamAppID: "Steam AppID",
  addonversion: "版本号（整数）",
  addontitle: "名称",
  addonauthor: "作者",
  addondescription: "介绍",
  title: "名称",
  author: "作者",
  description: "介绍",
  version: "版本",
  tagline: "一句话简介",
  addonSteamID: "Steam ID",
};

const fileName = computed(() => props.entry?.path.split("/").pop() ?? "");

/** 只把顶层 `AddonInfo.xxx` 的前缀去掉；嵌套分组原样保留 */
function shortKey(key: string): string {
  const parts = key.split(".");
  return parts.length > 1 ? parts.slice(1).join(".") : key;
}

function label(key: string): string {
  const short = shortKey(key);
  return LABELS[short] ? `${LABELS[short]}（${short}）` : short;
}

/** 原文 / JSON 两种显示方式，JSON 由扁平键值还原成嵌套结构 */
const rawMode = ref<"text" | "json">("text");

/** `AddonInfo.title` → `{ AddonInfo: { title: ... } }` */
const jsonText = computed(() => {
  const root: Record<string, unknown> = {};
  for (const pair of props.entry?.kv ?? []) {
    const parts = pair.key.split(".");
    let node = root;
    for (const part of parts.slice(0, -1)) {
      if (typeof node[part] !== "object" || node[part] === null) node[part] = {};
      node = node[part] as Record<string, unknown>;
    }
    node[parts[parts.length - 1]] = pair.value;
  }
  return JSON.stringify(root, null, 2);
});

const shownText = computed(() =>
  rawMode.value === "json" ? jsonText.value : (props.entry?.text ?? ""),
);

async function copyJson() {
  try {
    await navigator.clipboard.writeText(jsonText.value);
    toast.success("已复制 JSON");
  } catch {
    toast.error("复制失败：当前窗口没有剪贴板权限");
  }
}

async function copy() {
  const text = props.entry?.text;
  if (!text) return;
  try {
    await navigator.clipboard.writeText(text);
    toast.success("已复制文件内容");
  } catch {
    toast.error("复制失败：当前窗口没有剪贴板权限");
  }
}
</script>

<template>
  <div v-if="!inline && (entry || loading)" class="mask" @click="emit('close')" />
  <transition :name="inline ? 'inline' : 'slide'">
    <aside
      v-if="entry || loading"
      :class="inline ? 'preview-inline' : 'drawer'"
      :role="inline ? undefined : 'dialog'"
    >
      <header v-if="!inline" class="head">
        <div class="title">
          <Icon name="file" :size="15" />
          <strong class="mono">{{ fileName }}</strong>
        </div>
        <button class="icon-btn" title="关闭" @click="emit('close')">
          <Icon name="x" :size="15" />
        </button>
      </header>

      <div v-if="loading" class="loading">
        <Icon name="refresh" :size="18" class="spin" />
        <span>正在读取…</span>
      </div>

      <div v-else-if="entry" class="body">
        <div class="meta">
          <span class="mono ellipsis" :title="entry.path">{{ entry.path }}</span>
          <span class="chip">{{ formatBytes(entry.bytes) }}</span>
          <span class="chip">{{ KIND_LABEL[entry.kind] ?? entry.kind }}</span>
          <span v-if="entry.media && mediaSize" class="chip">{{ mediaSize }}</span>
        </div>

        <!-- 图片 / 音频：后端把原文件字节包成 data URL，这里直接显示 -->
        <template v-if="entry.kind === 'image' || entry.kind === 'audio'">
          <template v-if="entry.media">
            <div
              v-if="entry.kind === 'image'"
              class="media-box"
              :class="{ zoomed }"
              :title="zoomed ? '点击还原' : '点击看原尺寸'"
              @click="zoomed = !zoomed"
            >
              <img :src="entry.media.dataUrl" :alt="fileName" @error="broken = true" />
            </div>
            <div v-else class="media-box audio">
              <audio controls :src="entry.media.dataUrl" @error="broken = true" />
            </div>
            <p v-if="broken" class="note warn">
              这个文件解不开（可能是游戏专用的压缩格式，比如 Xbox ADPCM 音效），解包后用外部工具看。
            </p>
            <p v-if="entry.note" class="note">{{ entry.note }}</p>
            <p v-if="entry.kind === 'image' && !broken" class="note">点击图片可切换原尺寸查看。</p>
          </template>
          <div v-else class="binary">
            <Icon name="package" :size="22" />
            <p>{{ entry.kind === "image" ? "图片太大，没生成预览" : "音频太大，没生成预览" }}</p>
            <span class="faint">{{ entry.note }}</span>
          </div>
        </template>

        <template v-else-if="entry.kind === 'kv' && entry.kv.length">
          <h3 class="sec">解析结果</h3>
          <table class="kv">
            <tbody>
              <tr v-for="pair in entry.kv" :key="pair.key">
                <th>{{ label(pair.key) }}</th>
                <td>{{ pair.value }}</td>
              </tr>
            </tbody>
          </table>
        </template>

        <template v-if="entry.text">
          <div class="sec-row">
            <h3 class="sec">{{ rawMode === "json" ? "JSON" : entry.kind === "kv" ? "原始内容" : "文件内容" }}</h3>
            <div v-if="entry.kind === 'kv' && entry.kv.length" class="seg">
              <SlideThumb />
              <button
                class="seg-btn"
                :class="{ active: rawMode === 'text' }"
                @click="rawMode = 'text'"
              >
                原文
              </button>
              <button
                class="seg-btn"
                :class="{ active: rawMode === 'json' }"
                @click="rawMode = 'json'"
              >
                转成 JSON
              </button>
            </div>
          </div>
          <pre class="code">{{ shownText }}</pre>
          <p v-if="entry.truncated" class="note">文件较大，只显示了前 64 KB</p>
        </template>

        <div v-else-if="entry.kind === 'binary'" class="binary">
          <Icon name="package" :size="22" />
          <p>二进制文件，不能直接预览</p>
          <span class="faint">大小 {{ formatBytes(entry.bytes) }}（贴图 / 音效这类资源就是这个格式）</span>
        </div>
      </div>

      <footer v-if="entry?.text" class="foot">
        <button class="btn btn-ghost btn-sm" @click="copy">
          <Icon name="copy" :size="13" /> 复制内容
        </button>
        <button
          v-if="entry.kind === 'kv' && entry.kv.length"
          class="btn btn-ghost btn-sm"
          @click="copyJson"
        >
          <Icon name="copy" :size="13" /> 复制 JSON
        </button>
      </footer>
    </aside>
  </transition>
</template>

<style scoped>
.mask {
  position: fixed;
  inset: 0;
  background: var(--overlay, rgb(0 0 0 / 22%));
  z-index: 59;
}

.drawer {
  position: fixed;
  top: 0;
  right: 0;
  bottom: 0;
  width: 440px;
  max-width: 92vw;
  display: flex;
  flex-direction: column;
  background: var(--drawer-bg, var(--panel));
  border-left: 1px solid var(--border);
  box-shadow: -18px 0 40px rgb(0 0 0 / 18%);
  z-index: 60;
}

.head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 10px;
  padding: 13px 14px;
  border-bottom: 1px solid var(--border);
}

/* 嵌在页面里的预览：没有遮罩、不占整屏，跟着卡片排 */
.preview-inline {
  display: flex;
  flex-direction: column;
  width: 100%;
  min-height: 0;
  background: transparent;
}

.preview-inline .body {
  flex: none;
  overflow: visible;
  padding: 0;
}

.preview-inline .foot {
  margin-top: 10px;
  padding: 10px 0 0;
  border-top: none;
}

.inline-enter-active,
.inline-leave-active {
  transition: opacity 0.14s ease;
}

.inline-enter-from,
.inline-leave-to {
  opacity: 0;
}

.title {
  display: flex;
  align-items: center;
  gap: 7px;
  min-width: 0;
  color: var(--text);
}

.title strong {
  font-size: 13px;
  font-weight: 600;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.icon-btn {
  display: grid;
  place-items: center;
  width: 26px;
  height: 26px;
  border-radius: 7px;
  color: var(--text-3);
}

.icon-btn:hover {
  background: var(--fill);
  color: var(--text);
}

.loading {
  display: flex;
  align-items: center;
  gap: 8px;
  padding: 22px 16px;
  color: var(--text-3);
  font-size: 12.5px;
}

.body {
  flex: 1;
  overflow-y: auto;
  padding: 12px 14px 18px;
}

.meta {
  display: flex;
  align-items: center;
  gap: 6px;
  flex-wrap: wrap;
  margin-bottom: 12px;
  font-size: 11.5px;
  color: var(--text-3);
}

.meta .mono {
  max-width: 100%;
}

.sec-row {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 10px;
  margin: 14px 0 7px;
}

.sec-row .sec {
  margin: 0;
}

.seg {
  display: flex;
  gap: 3px;
  padding: 2px;
  border-radius: 7px;
  background: var(--fill);
  border: 1px solid var(--border);
  position: relative;
  --slide-thumb-radius: 5px;
  /* 这里没有 --shadow-sm，描边比主界面轻一档 */
  --slide-thumb-shadow: inset 0 0 0 1px var(--accent-line);
}

.seg-btn {
  height: 22px;
  padding: 0 9px;
  border-radius: 5px;
  font-size: 11px;
  color: var(--text-3);
  white-space: nowrap;
  position: relative;
  z-index: 1;
}

.seg-btn:hover:not(.active) {
  color: var(--text);
}

/* 底色与描边交给滑块（SlideThumb.vue） */
.seg-btn.active {
  color: var(--accent-text);
}

.sec {
  margin: 14px 0 7px;
  font-size: 11px;
  font-weight: 600;
  letter-spacing: 0.6px;
  text-transform: uppercase;
  color: var(--text-3);
}

.kv {
  width: 100%;
  border-collapse: collapse;
  font-size: 12px;
  border: 1px solid var(--border);
  border-radius: 8px;
  overflow: hidden;
}

.kv th,
.kv td {
  padding: 7px 10px;
  text-align: left;
  vertical-align: top;
  border-bottom: 1px solid var(--border);
}

.kv tr:last-child th,
.kv tr:last-child td {
  border-bottom: none;
}

.kv th {
  width: 42%;
  font-weight: 500;
  color: var(--text-3);
  background: var(--fill);
  white-space: nowrap;
}

.kv td {
  color: var(--text);
  word-break: break-word;
}

.code {
  margin: 0;
  padding: 10px 12px;
  border-radius: 8px;
  border: 1px solid var(--border);
  background: var(--fill);
  color: var(--text-2);
  font-family: ui-monospace, "Cascadia Mono", Consolas, monospace;
  font-size: 11.5px;
  line-height: 1.65;
  white-space: pre-wrap;
  word-break: break-word;
  max-height: 46vh;
  overflow: auto;
}

/* 图片 / 音频预览框。棋盘格底是给带透明的 PNG / GIF 用的，
   不然白图贴在浅色面板上等于看不见边界 */
.media-box {
  display: flex;
  align-items: center;
  justify-content: center;
  padding: 8px;
  border: 1px solid var(--border);
  border-radius: 10px;
  background-color: var(--fill);
  background-image:
    linear-gradient(45deg, var(--border) 25%, transparent 25%),
    linear-gradient(-45deg, var(--border) 25%, transparent 25%),
    linear-gradient(45deg, transparent 75%, var(--border) 75%),
    linear-gradient(-45deg, transparent 75%, var(--border) 75%);
  background-size: 14px 14px;
  background-position: 0 0, 0 7px, 7px -7px, -7px 0;
  overflow: auto;
  cursor: zoom-in;
}

.media-box img {
  display: block;
  max-width: 100%;
  max-height: 46vh;
  border-radius: 6px;
}

.media-box.zoomed {
  cursor: zoom-out;
}

/* 原尺寸：抽屉里放不下就滚动看，别缩成看不清的小图 */
.media-box.zoomed img {
  max-width: none;
  max-height: none;
}

.media-box.audio {
  padding: 14px 10px;
  cursor: default;
  background-image: none;
  background-color: var(--fill);
}

.media-box audio {
  width: 100%;
}

.binary {
  display: flex;
  flex-direction: column;
  align-items: center;
  gap: 6px;
  padding: 34px 10px;
  color: var(--text-3);
  text-align: center;
}
.binary p {
  font-size: 12.5px;
  color: var(--text-2);
}

.note {
  margin-top: 8px;
  font-size: 11.5px;
  color: var(--text-3);
}

.note.warn {
  color: var(--warn);
}

.foot {
  display: flex;
  gap: 8px;
  padding: 10px 14px;
  border-top: 1px solid var(--border);
}

.slide-enter-active,
.slide-leave-active {
  transition: transform 0.18s ease, opacity 0.18s ease;
}

.slide-enter-from,
.slide-leave-to {
  transform: translateX(24px);
  opacity: 0;
}
</style>
