<script setup lang="ts">
import { computed, ref, watch } from "vue";
import Icon from "@/components/Icon.vue";
import SlideThumb from "@/components/SlideThumb.vue";
import { useToast } from "@/composables/useToast";
import type { VpkEntryView } from "@/types";
import { formatBytes, formatCrc } from "@/utils";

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

/**
 * 解析结果只有一个框，用分段按钮在几种视图之间切。
 *
 * 键值文件三种视图：表格（扁平、信息不丢时才有）、原文、JSON（后端按 KeyValues
 * 原文结构生成）。以前是「解析结果」+「原始内容」两块并排堆着，同一个文件的两种
 * 表示各占一屏，来回对照还得上下滚。
 */
type ViewId = "table" | "text" | "json";

const view = ref<ViewId>("table");

const views = computed<{ id: ViewId; label: string }[]>(() => {
  const e = props.entry;
  if (!e) return [];
  const list: { id: ViewId; label: string }[] = [];
  if (e.kv.length) list.push({ id: "table", label: "表格" });
  if (e.text) list.push({ id: "text", label: "原文" });
  if (e.json) list.push({ id: "json", label: "JSON" });
  return list;
});

/** 视图可能比数据晚一步（切换文件时），落回第一个可用项 */
const activeView = computed<ViewId>(() => {
  const ids = views.value.map((v) => v.id);
  if (ids.includes(view.value)) return view.value;
  if (ids.includes("table")) return "table";
  return ids.includes("json") ? "json" : "text";
});

/** 默认停在解析结果上；解析不出结构（比如语法错）才退回原文 */
watch(
  () => props.entry,
  (e) => {
    if (!e) return;
    view.value = e.kv.length ? "table" : e.json ? "json" : "text";
  },
  { immediate: true },
);

const jsonText = computed(() => props.entry?.json ?? "");

/** 解析出东西了才叫「解析结果」，普通文本（或键值语法错）就是文件内容 */
const panelTitle = computed(() =>
  props.entry?.kv.length || props.entry?.json ? "解析结果" : "文件内容",
);

/** 框里的内容：表格走 entry.kv，其余两种都是纯文本 */
const shownText = computed(() => {
  if (activeView.value === "json") return jsonText.value;
  return props.entry?.text ?? "";
});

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
    toast.success("已复制原文");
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
          <span
            v-if="entry.crc"
            class="chip mono"
            title="目录树里记录的 CRC32（不校验 preload 段）"
          >
            CRC {{ formatCrc(entry.crc) }}
          </span>
          <span class="chip">{{ KIND_LABEL[entry.kind] ?? entry.kind }}</span>
          <span v-if="entry.media && mediaSize" class="chip">{{ mediaSize }}</span>
        </div>

        <!-- 图片 / 音频：后端把原文件字节包成 data URL，这里直接显示 -->
        <template v-if="entry.kind === 'image' || entry.kind === 'audio'">
          <template v-if="entry.media">
            <div
              v-if="entry.kind === 'image'"
              class="media-box checker-strong"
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

        <template v-if="entry.text">
          <div class="text-box">
            <div class="sec-row">
              <h3 class="sec">{{ panelTitle }}</h3>
              <div v-if="views.length > 1" class="seg">
                <SlideThumb />
                <button
                  v-for="v in views"
                  :key="v.id"
                  class="seg-btn"
                  :class="{ active: activeView === v.id }"
                  @click="view = v.id"
                >
                  {{ v.label }}
                </button>
              </div>
            </div>

            <div class="panel">
              <div v-if="activeView === 'table'" class="panel-scroll">
                <table class="kv">
                  <tbody>
                    <tr v-for="pair in entry.kv" :key="pair.key">
                      <th>{{ label(pair.key) }}</th>
                      <td>{{ pair.value }}</td>
                    </tr>
                  </tbody>
                </table>
              </div>
              <pre v-else class="code">{{ shownText }}</pre>
            </div>
            <p v-if="entry.truncated" class="note">文件较大，只显示了前 64 KB</p>
          </div>
        </template>

        <div v-else-if="entry.kind === 'binary'" class="binary">
          <Icon name="package" :size="22" />
          <p>二进制文件，不能直接预览</p>
          <span class="faint">大小 {{ formatBytes(entry.bytes) }}（贴图 / 音效这类资源就是这个格式）</span>
        </div>
      </div>

      <footer v-if="entry?.text" class="foot">
        <button class="btn btn-ghost btn-sm" @click="copy">
          <Icon name="copy" :size="13" /> 复制原文
        </button>
        <button
          v-if="entry.json"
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
  /* basis 0：内容多长都不参与分高度，只吃卡片给的那块 */
  flex: 1 1 0;
  width: 100%;
  min-height: 0;
  background: transparent;
}

/*
 * 高度由卡片给：内容比剩下的一屏还长时，滚动条落在预览框内部，
 * 而不是把整页顶出一条纵向滚动条。
 */
.preview-inline .body {
  flex: 1 1 0;
  min-height: 0;
  overflow-y: auto;
  display: flex;
  flex-direction: column;
  padding: 0;
}

/* 文本类预览：说明行固定，框吃掉剩下的高度，框里的代码自己滚 */
.preview-inline .text-box {
  flex: 1 1 0;
  min-height: 0;
  display: flex;
  flex-direction: column;
}

.preview-inline .text-box > .sec-row,
.preview-inline .text-box > .note {
  flex: 0 0 auto;
}

.preview-inline .panel {
  flex: 1 1 0;
  /* 留个下限：这样窗口再矮也能看到两三行，不会缩成一条线 */
  min-height: 96px;
  display: flex;
  flex-direction: column;
}

.preview-inline .panel > .panel-scroll {
  flex: 1 1 0;
  min-height: 0;
}

.preview-inline .panel > .code {
  flex: 1 1 0;
  min-height: 0;
  max-height: none;
}

/* 图片 / 音频：别被 flex 压扁，超高了交给 .body 滚 */
.preview-inline .media-box,
.preview-inline .binary,
.preview-inline .note {
  flex: 0 0 auto;
}

/*
 * 「二进制文件，不能直接预览」这类没有实际内容的占位块，在卡片剩余空间里
 * 垂直居中，别贴着顶部、下面空一大片。上下 auto 外边距在 flex 列里会平分
 * 剩余空间；内容一旦超过卡片高度，auto 归零，照常由 .body 滚动。
 */
.preview-inline > .body > .binary {
  margin: auto 0;
}

.preview-inline .foot {
  flex: 0 0 auto;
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

/* 解析结果 / 原文 / JSON 共用的外框：换视图只换里面的内容，框本身不动 */
.panel {
  border: 1px solid var(--border);
  border-radius: 8px;
  background: var(--fill);
  overflow: hidden;
}

/* 条目多的时候在框里滚：给表格一层可滚动容器，别指望 table 自己滚 */
.panel-scroll {
  overflow: auto;
}

.kv {
  width: 100%;
  border-collapse: collapse;
  font-size: 12px;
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
  /* 外框已经是 --fill，表头要再压一档才分得出来 */
  background: var(--panel);
  white-space: nowrap;
}

.kv td {
  color: var(--text);
  word-break: break-word;
}

/* 滚动条留给代码块自己，边框/底色归 .panel，不然框里套框 */
.code {
  margin: 0;
  padding: 10px 12px;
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
