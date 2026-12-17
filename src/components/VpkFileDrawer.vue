<script setup lang="ts">
import { computed, ref, watch } from "vue";
import Icon from "@/components/Icon.vue";
import SlideThumb from "@/components/SlideThumb.vue";
import type { AudioInfo, VpkEntryView } from "@/types";
import { formatBytes } from "@/utils";
import { applyVolume, rememberVolume } from "@/composables/useMediaVolume";

const props = defineProps<{
  entry: VpkEntryView | null;
  loading: boolean;
  /**
   * 正在读取的那个文件（路径 + 目录树里的大小）。
   *
   * 读取期间 `entry` 还是 null，面板原本只能干巴巴写一句「正在读取…」；
   * 有了它就能把骨架画成待会儿真正出现的形状，并说清在读什么、多大。
   */
  pending?: { path: string; size: number } | null;
  /**
   * 嵌在页面里当预览面板，而不是从右边滑出抽屉。
   *
   * 工具箱的 VPK 页右侧本来就空着，点开一个文件再盖住半屏既不必要、也挡住结构树；
   * 这里只换外层容器和位置，内容渲染完全一样。
   */
  inline?: boolean;
}>();

const emit = defineEmits<{ close: [] }>();

/** `<img>` / `<audio>` 解不开时给一句人话，而不是留一块空白 */
const broken = ref(false);

/**
 * 音频预览的音量要跨文件、跨抽屉会话记住（试听一串音效时不用每次都重拖滑块）。
 *
 * 元素挂上就套一次记住的值：`<audio>` 用浏览器原生 controls，自己不会保留；
 * 换 `src` 后 `loadedmetadata` 再套一次，防浏览器把内部状态清回默认。
 */
const audioEl = ref<HTMLAudioElement | null>(null);

watch(
  audioEl,
  (el) => {
    if (el) applyVolume(el);
  },
  { flush: "post" },
);

/**
 * 读取中的样子：居中一个大图标 + 文件名 + 一条细的不定进度。
 *
 * 试过骨架（先把棋盘格 / 播放器形状占上），但读取期间 `entry` 还是 null，骨架只能靠
 * 扩展名猜形状，猜错就跳；而且那条占位本身也不像任何真控件。这里改成「先说清在等什么」：
 * 图标随类型换、名字完整显示、进度条只表示还在动，读完直接换成内容，不留半截占位。
 */
const IMAGE_EXT = ["png", "jpg", "jpeg", "gif", "bmp", "webp", "vtf", "tga"];
const AUDIO_EXT = ["wav", "mp3", "ogg", "flac"];
const TEXT_EXT = ["txt", "vmt", "vdf", "cfg", "res", "inf", "nut", "kv", "lua", "md", "rad", "lst"];

type PendingKind = "image" | "audio" | "text" | "binary";

const pendingName = computed(() => props.pending?.path.split("/").pop() ?? "");

const pendingKind = computed<PendingKind>(() => {
  const ext = pendingName.value.split(".").pop()?.toLowerCase() ?? "";
  if (IMAGE_EXT.includes(ext)) return "image";
  if (AUDIO_EXT.includes(ext)) return "audio";
  if (TEXT_EXT.includes(ext) || !pendingName.value.includes(".")) return "text";
  return "binary";
});

/** 图标沿用结构树那套（图 / 音符 / 文件），一眼对上左边点的那个条目 */
const PENDING_ICON: Record<PendingKind, "image" | "audio" | "file" | "package"> = {
  image: "image",
  audio: "audio",
  text: "file",
  binary: "package",
};

const PENDING_NOUN: Record<PendingKind, string> = {
  image: "图片",
  audio: "音频",
  text: "文本",
  binary: "文件",
};

/** 超过这个大小才说「解码」——音频要拼成 data URL，确实要多等一会儿 */
const SLOW_BYTES = 8 * 1024 * 1024;

const pendingIcon = computed(() => PENDING_ICON[pendingKind.value]);

const pendingTitle = computed(() => {
  const noun = PENDING_NOUN[pendingKind.value];
  return (props.pending?.size ?? 0) >= SLOW_BYTES ? `正在解码${noun}…` : `正在读取${noun}…`;
});

/** 名字完整放在第二行，不跟大小抢同一行（上一版就是在这里被挤成 `t…` 的） */
const pendingSub = computed(() => {
  const p = props.pending;
  if (!p) return "";
  return `${pendingName.value} · ${formatBytes(p.size)}`;
});

/**
 * 图片预览：和「VTF 解析」那块的预览框同一套（固定高度 + 棋盘格 + 右下角比例条），
 * 滚轮以指针为锚缩放、按住左键平移、双击还原。
 *
 * 缩放范围取 0.25~8：小图也能缩到看得清，大图缩小时留白反而方便跟旁边对照。
 */
const MIN_ZOOM = 0.25;
const MAX_ZOOM = 8;

const zoom = ref(1);
const pan = ref({ x: 0, y: 0 });
const dragging = ref(false);

function resetView() {
  zoom.value = 1;
  pan.value = { x: 0, y: 0 };
}

function onWheel(e: WheelEvent) {
  const rect = (e.currentTarget as HTMLElement).getBoundingClientRect();
  // 以光标所在点为锚：缩放前后，指针底下还是同一块像素
  const mx = e.clientX - rect.left - rect.width / 2;
  const my = e.clientY - rect.top - rect.height / 2;
  const next = Math.min(MAX_ZOOM, Math.max(MIN_ZOOM, zoom.value * Math.exp(-e.deltaY * 0.0015)));
  if (Math.abs(next - zoom.value) < 1e-4) return;
  const k = next / zoom.value;
  pan.value = { x: mx - (mx - pan.value.x) * k, y: my - (my - pan.value.y) * k };
  zoom.value = next;
}

/** 拖动起点：按下那一刻的指针位置与当时的平移量 */
let dragFrom = { x: 0, y: 0, px: 0, py: 0 };

function onDragStart(e: PointerEvent) {
  if (e.button !== 0) return;
  dragging.value = true;
  dragFrom = { x: e.clientX, y: e.clientY, px: pan.value.x, py: pan.value.y };
  (e.currentTarget as HTMLElement).setPointerCapture(e.pointerId);
}

function onDragMove(e: PointerEvent) {
  if (!dragging.value) return;
  pan.value = {
    x: dragFrom.px + (e.clientX - dragFrom.x),
    y: dragFrom.py + (e.clientY - dragFrom.y),
  };
}

function onDragEnd(e: PointerEvent) {
  if (!dragging.value) return;
  dragging.value = false;
  const el = e.currentTarget as HTMLElement;
  if (el.hasPointerCapture(e.pointerId)) el.releasePointerCapture(e.pointerId);
}

watch(
  () => props.entry?.path,
  () => {
    resetView();
    broken.value = false;
  },
);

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

/**
 * 二进制占位里说明「这是什么格式」。
 *
 * 旧文案写死了「贴图 / 音效这类资源就是这个格式」，但真正落到这里的往往是
 * MDL / PHY / VTX 这种模型配套文件，看着就像在胡说。按扩展名给一句准确说明，
 * 目录树里选什么文件，右边就说什么文件。
 */
const BINARY_KIND: Record<string, string> = {
  mdl: "模型文件",
  vvd: "模型顶点数据",
  vtx: "模型索引",
  phy: "物理碰撞数据",
  ani: "模型动画",
  pre: "表情预设",
  vfe: "表情定义",
  vtf: "贴图",
  vmt: "材质定义",
  wav: "音频",
  mp3: "音频",
  ogg: "音频",
  txt: "脚本文本",
  vpk: "VPK 归档",
};

const binaryKind = computed(() => {
  const ext = fileName.value.split(".").pop()?.toLowerCase() ?? "";
  return BINARY_KIND[ext] ?? "二进制文件";
});

/**
 * 音频预览下面那几行。
 *
 * 包里 600 KB 的 wav 光看体积什么也看不出来：可能是 0.3 秒的枪声，也可能是
 * 一段 3.5 秒的素材库原始片段（只有前 0.3 秒有声，剩下全是尾音）。格式、时长、
 * 电平这三样摆出来，「这个文件值不值得留」才有依据。
 */
const audio = computed<AudioInfo | null>(() => props.entry?.media?.audio ?? null);

/** `wFormatTag` 到名字。0xFFFE 是扩展格式，按位深当整数 PCM 处理 */
const CODECS: Record<number, string> = {
  1: "PCM",
  2: "ADPCM",
  3: "浮点",
  0x11: "IMA ADPCM",
  0x55: "MP3",
  0xfffe: "PCM",
};

function audioCodec(a: AudioInfo): string {
  const name = CODECS[a.formatTag] ?? `标签 ${a.formatTag}`;
  return name === "PCM" ? `${name} ${a.bitsPerSample} 位` : name;
}

function audioSeconds(ms: number): string {
  if (ms < 10) return `${ms} ms`;
  return `${(ms / 1000).toFixed(ms >= 10_000 ? 1 : 2)} s`;
}

function audioKhz(rate: number): string {
  const k = rate / 1000;
  // 44.1 / 22.05 都写得出来，但不留无意义的零（44.10 → 44.1）
  const text = Number.isInteger(k) ? String(k) : k.toFixed(2).replace(/0+$/, "").replace(/\.$/, "");
  return `${text} kHz`;
}

function audioChannels(ch: number): string {
  return ch === 1 ? "单声道" : ch === 2 ? "立体声" : `${ch} 声道`;
}

function audioKbps(byteRate: number): string {
  return `${Math.round((byteRate * 8) / 1000)} kbps`;
}

function audioDb(v: number | null): string {
  return v === null ? "整段静音" : `${v.toFixed(1)} dBFS`;
}

/** 八格：时长 / 格式 / 采样率 / 声道 / 码率 / 峰值 / 平均响度 / 首尾静音 */
const audioCells = computed(() => {
  const a = audio.value;
  if (!a) return [];
  return [
    { k: "时长", v: audioSeconds(a.durationMs) },
    { k: "格式", v: audioCodec(a) },
    { k: "采样率", v: audioKhz(a.sampleRate) },
    { k: "声道", v: audioChannels(a.channels) },
    { k: "码率", v: audioKbps(a.byteRate) },
    { k: "峰值", v: audioDb(a.peakDbfs) },
    { k: "平均响度", v: audioDb(a.rmsDbfs) },
    {
      k: "首 / 尾静音",
      v: `${audioSeconds(a.leadingSilenceMs)} / ${audioSeconds(a.tailSilenceMs)}`,
    },
  ];
});

/**
 * 光看数字还不够直白，这里给出结论。最多三条：全铺出来比播放器还长就没人看了。
 *
 * 削顶和「不是 16 位 PCM」排在前面 —— 那两条会真的影响听感/能不能响；
 * 立体声和尾音只是「这个文件白占了空间」，语气可以轻一点。
 */
const audioNotes = computed<{ text: string; warn: boolean }[]>(() => {
  const a = audio.value;
  if (!a) return [];
  const out: { text: string; warn: boolean }[] = [];
  const pcm = a.formatTag === 1 || a.formatTag === 0xfffe;
  if (!pcm || a.bitsPerSample !== 16) {
    out.push({ text: `${audioCodec(a)}：源引擎只认 16 位 PCM，这条可能放不出声`, warn: true });
  } else if (a.sampleRate !== 22_050 && a.sampleRate !== 44_100) {
    out.push({ text: `采样率 ${audioKhz(a.sampleRate)}，源引擎常用 22.05 / 44.1 kHz`, warn: true });
  }
  const samples = Math.round((a.durationMs / 1000) * a.sampleRate * a.channels);
  if (a.clipped > 0 && samples > 0) {
    const pct = (a.clipped / samples) * 100;
    out.push({
      text: `${a.clipped} 个满幅样本（${pct < 0.01 ? "<0.01" : pct.toFixed(2)}%），素材已削顶`,
      warn: true,
    });
  }
  if (a.leadingSilenceMs >= 200) {
    out.push({ text: `开头 ${audioSeconds(a.leadingSilenceMs)} 静音，触发会慢半拍`, warn: true });
  }
  if (a.tailSilenceMs >= 500 && a.tailSilenceMs * 4 >= a.durationMs) {
    out.push({ text: `尾部 ${audioSeconds(a.tailSilenceMs)} 基本是静音`, warn: false });
  }
  if (a.channels === 2) {
    out.push({ text: "立体声：源引擎按 2D 播放，不做 3D 定位", warn: false });
  }
  return out.slice(0, 3);
});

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

      <!-- 读取中：居中大图标 + 文件名 + 不定进度（形状不预示内容，所以读完不会跳） -->
      <div v-if="loading" class="reading">
        <span class="reading-ico"><Icon :name="pendingIcon" :size="19" /></span>
        <strong class="reading-title">{{ pendingTitle }}</strong>
        <span class="reading-sub mono">{{ pendingSub }}</span>
        <span class="reading-bar"><i /></span>
      </div>

      <div v-else-if="entry" class="body">
        <!-- 图片 / 音频：后端把原文件字节包成 data URL，这里直接显示 -->
        <template v-if="entry.kind === 'image' || entry.kind === 'audio'">
          <template v-if="entry.media">
            <!-- 和「VTF 解析」的预览框同款：固定高度、棋盘格底、右下角比例条 -->
            <div
              v-if="entry.kind === 'image'"
              class="preview-area checker"
              :class="{ grabbing: dragging }"
              @wheel.prevent="onWheel"
              @pointerdown="onDragStart"
              @pointermove="onDragMove"
              @pointerup="onDragEnd"
              @pointercancel="onDragEnd"
              @dblclick="resetView"
            >
              <img
                v-if="!broken"
                class="preview-img"
                :src="entry.media.dataUrl"
                :alt="fileName"
                draggable="false"
                :style="{ transform: `translate(${pan.x}px, ${pan.y}px) scale(${zoom})` }"
                @error="broken = true"
              />
              <div v-if="!broken" class="zoom-bar">
                <span class="mono">{{ Math.round(zoom * 100) }}%</span>
                <button class="link" @pointerdown.stop @click.stop="resetView">还原</button>
              </div>
            </div>
            <div v-else class="audio-box">
              <audio
                ref="audioEl"
                controls
                :src="entry.media.dataUrl"
                @error="broken = true"
                @loadedmetadata="audioEl && applyVolume(audioEl)"
                @volumechange="audioEl && rememberVolume(audioEl)"
              />
              <div v-if="audioCells.length" class="audio-spec">
                <div v-for="c in audioCells" :key="c.k" class="audio-spec-cell">
                  <span class="audio-spec-k">{{ c.k }}</span>
                  <span class="audio-spec-v">{{ c.v }}</span>
                </div>
              </div>
              <p
                v-for="n in audioNotes"
                :key="n.text"
                class="note"
                :class="{ warn: n.warn }"
              >
                {{ n.text }}
              </p>
            </div>
            <p v-if="broken" class="note warn">
              这个文件解不开（可能是游戏专用的压缩格式，比如 Xbox ADPCM 音效），解包后用外部工具看。
            </p>
            <p v-if="entry.note" class="note">{{ entry.note }}</p>
            <p v-if="entry.kind === 'image' && !broken" class="note">
              滚轮缩放，按住左键拖动，双击还原。
            </p>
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
            <p v-if="entry.truncated" class="note">文件较大，只显示了前面一部分（完整内容请点「导出」）</p>
          </div>
        </template>

        <div v-else-if="entry.kind === 'binary'" class="binary">
          <Icon name="package" :size="22" />
          <p>该文件类型暂不支持预览</p>
          <span class="faint">大小 {{ formatBytes(entry.bytes) }}（{{ binaryKind }}）</span>
        </div>
      </div>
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
  /* 侧边抽屉只往左投（皮肤里给了 --shadow-drawer，留白下用这套兜底） */
  box-shadow: var(--shadow-drawer, -18px 0 40px rgb(0 0 0 / 18%));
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
 * 「该文件类型暂不支持预览」这类没有实际内容的占位块，在卡片剩余空间里
 * 垂直居中，别贴着顶部、下面空一大片。上下 auto 外边距在 flex 列里会平分
 * 剩余空间；内容一旦超过卡片高度，auto 归零，照常由 .body 滚动。
 */
.preview-inline > .body > .binary {
  margin: auto 0;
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

/**
 * 读取中：居中大图标 + 标题 + 文件名 + 细进度。
 *
 * 不占内容的形状，所以读完换成真实内容不会有「明明读过还是跳一下」的感觉；
 * 图标沿用结构树那套（图 / 音符 / 文件 / 包），一眼对上左边刚点的条目。
 * 高度给到 132px，和图片、音频预览的最小视觉高度接近，切换时不至于塌一下。
 */
.reading {
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  gap: 5px;
  min-height: 132px;
  padding: 16px 18px 22px;
  text-align: center;
}

.reading-ico {
  display: grid;
  place-items: center;
  width: 40px;
  height: 40px;
  margin-bottom: 3px;
  border-radius: 12px;
  background: var(--accent-soft);
  color: var(--accent-text);
}

.reading-title {
  font-size: 12.5px;
  font-weight: 600;
  color: var(--text-2);
}

.reading-sub {
  min-width: 0;
  max-width: 100%;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  color: var(--text-3);
  font-size: 11.5px;
}

/* 细进度：一条 3px 的短轨，深色那截匀速扫过去，只表示「还在动」 */
.reading-bar {
  position: relative;
  width: 132px;
  height: 3px;
  margin-top: 6px;
  border-radius: 2px;
  background: var(--panel-3);
  overflow: hidden;
}

.reading-bar i {
  position: absolute;
  top: 0;
  left: 0;
  width: 46%;
  height: 100%;
  border-radius: 2px;
  background: var(--accent);
  opacity: 0.8;
  animation: reading-slide 1.3s ease-in-out infinite;
}

@keyframes reading-slide {
  from {
    left: -46%;
  }
  to {
    left: 100%;
  }
}

/* 系统要求减少动态效果时留在中间不动，别一直扫 */
@media (prefers-reduced-motion: reduce) {
  .reading-bar i {
    animation: none;
    left: 27%;
  }
}

.body {
  flex: 1;
  overflow-y: auto;
  padding: 12px 14px 18px;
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

/* 图片预览框：和「VTF 解析」里的那份同款（固定高度、棋盘格底、右下角比例条）。
   棋盘格是给带透明的 PNG / GIF 用的，不然白图贴在浅色面板上等于看不见边界 */
.preview-area {
  position: relative;
  display: grid;
  place-items: center;
  /* 固定高度：换文件时框不跟着跳，放大之后靠平移看局部 */
  height: 360px;
  padding: 12px;
  border: 1px solid var(--border);
  border-radius: 10px;
  background-color: var(--panel-2);
  overflow: hidden;
  cursor: grab;
  /* 拖动走自己的指针逻辑：别让浏览器当成滚动或选字 */
  touch-action: none;
  user-select: none;
}

.preview-area.grabbing {
  cursor: grabbing;
}

.preview-img {
  max-width: 100%;
  max-height: 100%;
  border-radius: 4px;
  transform-origin: center center;
  user-select: none;
  -webkit-user-drag: none;
}

/* 右下角的缩放比例：常驻显示，方便知道自己放到了几倍 */
.zoom-bar {
  position: absolute;
  right: 8px;
  bottom: 8px;
  display: flex;
  align-items: center;
  gap: 7px;
  padding: 2px 8px;
  border: 1px solid var(--border);
  border-radius: 6px;
  background: var(--panel);
  font-size: 10.5px;
  color: var(--text-3);
}

.zoom-bar .link {
  font-size: 10.5px;
}

/* 音频没有缩放可言，就是一条普通的播放条 */
.audio-box {
  padding: 14px 10px;
  border: 1px solid var(--border);
  border-radius: 10px;
  background-color: var(--fill);
}

.audio-box audio {
  width: 100%;
}

/* 格式 / 电平这几格：自适应列，窄面板下「平均响度」也不会被挤成两行 */
.audio-spec {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(88px, 1fr));
  gap: 10px 8px;
  margin-top: 12px;
  padding-top: 12px;
  border-top: 1px solid var(--border);
}

.audio-spec-cell {
  display: flex;
  flex-direction: column;
  gap: 2px;
  min-width: 0;
}

.audio-spec-k {
  font-size: 10.5px;
  color: var(--text-3);
}

.audio-spec-v {
  font-size: 12px;
  color: var(--text-2);
  font-variant-numeric: tabular-nums;
}

.binary {
  margin: auto 0;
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

.body {
  flex: 1;
  overflow-y: auto;
  padding: 12px 14px 18px;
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
  position: relative;
  /* 方形框；宽屏下（VTF 那页的面板能拉到 900px 宽）用 46vh 封顶再居中，
     免得一个方块把整块面板顶下去 */
  width: min(100%, 46vh);
  aspect-ratio: 1 / 1;
  margin-inline: auto;
  border: 1px solid var(--border);
  border-radius: 10px;
  background-color: var(--fill);
  overflow: hidden;
  cursor: grab;
  /* 指针拖动交给自己的逻辑：别让浏览器当成滚动或选字 */
  touch-action: none;
  user-select: none;
}

.media-box.dragging {
  cursor: grabbing;
}

.media-box img {
  position: absolute;
  left: 50%;
  top: 50%;
  display: block;
  /* 留 8px 边，缩放到 1 时别贴着描边 */
  max-width: calc(100% - 16px);
  max-height: calc(100% - 16px);
  border-radius: 6px;
  transform-origin: center;
  /* 拖动交给容器：图片自己抢事件的话 pointermove 会断在缩放手柄上 */
  pointer-events: none;
  -webkit-user-drag: none;
}

.media-box.audio {
  width: auto;
  aspect-ratio: auto;
  padding: 14px 10px;
  cursor: default;
  background-image: none;
  background-color: var(--fill);
  touch-action: auto;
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
