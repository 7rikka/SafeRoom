<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch } from "vue";
import type { CSSProperties } from "vue";
import { api } from "@/api";
import { withThumbSlot } from "@/composables/useThumbGate";
import { useLibrary } from "@/composables/useLibrary";
import { IMPORT_TAG, isQcInvalid, labeledTags } from "@/tags";
import type { ModEntry } from "@/types";
import { archiveLabel, archiveWarning, basename, formatBytes, formatDate, hueOf, isLocalMod } from "@/utils";
import Icon from "./Icon.vue";
import ToggleSwitch from "./ToggleSwitch.vue";

const props = withDefaults(
  defineProps<{
    mod: ModEntry;
    busy: boolean;
    size?: "md" | "sm";
    /** 是否在多选里（父组件持有选择状态） */
    picked?: boolean;
    /**
     * 这次拖动要带走的文件名。
     *
     * 卡片不知道自己是不是在多选里（选择状态在父组件），所以由父组件算好传进来：
     * 拖的是选中项之一就整批搬，否则只搬手上这张。列表视图的批量拖拽是同一套语义。
     */
    dragNames?: string[];
    /**
     * 关掉进场动画。
     *
     * 窗口化滚动会随着滚动反复挂载/卸载卡片，`fade-up` 每次重来一遍，卡片就会
     * 在眼皮底下闪一下。由父组件在「只渲染视口附近几行」时置真。
     */
    static?: boolean;
  }>(),
  { size: "md", picked: false, dragNames: () => [], static: false },
);

const emit = defineEmits<{
  (e: "toggle"): void;
  (e: "open"): void;
  (e: "delete"): void;
  /** 右键：父组件弹菜单 */
  (e: "menu", mod: ModEntry, event: MouseEvent): void;
  /** Ctrl / Shift 点击：交给父组件做多选 */
  (e: "pick", mod: ModEntry, event: MouseEvent): void;
}>();

function onClick(event: MouseEvent) {
  if (event.ctrlKey || event.metaKey || event.shiftKey) {
    emit("pick", props.mod, event);
    return;
  }
  emit("open");
}

function onDragStart(event: DragEvent) {
  if (!event.dataTransfer) return;
  const batch = props.dragNames.length ? props.dragNames : [props.mod.fileName];
  event.dataTransfer.effectAllowed = "move";
  event.dataTransfer.setData("application/x-saferoom-mods", JSON.stringify(batch));
  // 有些 WebView 不设 text/plain 就不认这次拖拽
  event.dataTransfer.setData("text/plain", props.mod.fileName);
}

const { activeId, displayTitle, tagLang, activeTags, coverFit } = useLibrary();

/**
 * 封面要「完整显示」吗。
 *
 * 裁切发生在后端写缩略图的时候（`thumbs.rs` 中心裁 16:9 落盘），所以选了
 * 「完整显示」不能只改 CSS —— 得让后端出那份保比例不裁的图，否则 contain
 * 只是在格子里居中一张已经砍过的图，看着还是被裁。
 */
const wantFull = computed(() => coverFit.value.card === "contain");

const image = ref<string | null>(null);
const loadingImage = ref(false);

/**
 * 标题：工坊 VPK 的 addoninfo 大多不写 addonTitle，`mod.title` 就只剩文件主名（一串工坊 ID）。
 * 跟表格视图保持一致，走 displayTitle（自定义名 → 工坊名 → 原名）。
 */
const title = computed(() => displayTitle(props.mod));
/**
 * 作者：有昵称显示昵称；没有昵称时后端给的是作者 SteamID64，照样显示
 * （17 位数字能定位到人，比空着有用）。本地文件退回文件名，但别把
 * `<id>.vpk` 当作者——那是工坊物品 id。
 */
const author = computed(() => {
  const known = (props.mod.author ?? "").trim();
  if (known) return known;
  if (props.mod.isWorkshop) return "";
  const base = basename(props.mod.fileName);
  return /^\d+\.vpk$/i.test(base) ? "" : base;
});

/**
 * 标签：跟着设置里的「标签语言」和「标签来源」走，
 * 和表格视图 / 清单弹窗同一套判定（以前这里写死 `mod.tags`，
 * 切到内容标签时卡片视图会跟表格对不上）。
 */
const tags = computed(() =>
  labeledTags(
    activeTags(props.mod).filter((raw) => raw !== IMPORT_TAG),
    tagLang.value,
  ).slice(0, 3),
);

/** 来源是本地文件：和 WORKSHOP 同级，所以放在封面角上而不是内容标签里 */
const isLocalImport = computed(() => isLocalMod(props.mod));

const initial = computed(() => (title.value.trim()[0] || "?").toUpperCase());
const hue = computed(() => hueOf(title.value || props.mod.fileName));
// 明暗由主题变量控制，这里只把色相透传给 CSS，浅色下是淡彩、深色下是暗色
const fallbackStyle = computed<CSSProperties>(
  () => ({ "--hue": String(hue.value) }) as CSSProperties,
);

/** 取图失败的重试次数：下载刚结束那会儿磁盘和 IPC 都忙，失败一次不代表没图 */
let retries = 0;
let retryTimer: number | null = null;
/** 当前这一次取图的取消句柄：卡片滚出视口 / 又发起新请求时把旧请求取消掉 */
let requestAbort: AbortController | null = null;

/**
 * 卡片离视口有多近。
 *
 * 库页一屏十几张卡、滚一遍几百张，全都在挂载时取图的话，既会把后端压住，
 * 也会让 Chromium 把几百张图都解码成位图留在内存里。这里只认「视口附近」的：
 * 离得远就既不请求、也把已经加载的 `<img>` 摘掉。
 */
const nearViewport = ref(false);
const rootEl = ref<HTMLElement | null>(null);
let viewObserver: IntersectionObserver | null = null;

async function loadImage() {
  // 滚出视口后又被回调唤醒的，别再往回填 —— 填完马上又会被清掉
  if (!nearViewport.value) return;
  if (!props.mod.hasImage || !props.mod.valid) {
    image.value = null;
    return;
  }
  // 上一次还没回来（比如刚切了完整显示 / 重新进入视口）就先取消，避免结果乱序覆盖
  requestAbort?.abort();
  const ctrl = new AbortController();
  requestAbort = ctrl;
  loadingImage.value = true;
  try {
    // 列表用小缩略图（480×270 的磁盘缓存 + asset URL），不是原图 data URI；
    // 加闸口是因为一屏会同时进来几十张，全放开会把 CPU 顶满
    image.value = await withThumbSlot(
      () => api.thumb(activeId.value ?? "", props.mod.fileName, wantFull.value),
      ctrl.signal,
    );
    if (ctrl.signal.aborted) return;
    retries = 0;
  } catch {
    if (ctrl.signal.aborted) return; // 取消不是失败：既不清图，也不重试
    image.value = null;
    // 失败一次就放弃的话，这张卡片会一直空着（文件名没变，没有别的触发点）
    if (retries < 2) {
      retries += 1;
      if (retryTimer !== null) window.clearTimeout(retryTimer);
      retryTimer = window.setTimeout(() => {
        retryTimer = null;
        if (nearViewport.value) void loadImage();
      }, 1200);
    }
  } finally {
    if (requestAbort === ctrl) {
      requestAbort = null;
      loadingImage.value = false;
    }
  }
}

onMounted(() => {
  if (typeof IntersectionObserver === "undefined") {
    // 老 WebView 没有观察器：退回「挂载即加载」，功能优先
    nearViewport.value = true;
    void loadImage();
    return;
  }
  viewObserver = new IntersectionObserver(
    (entries) => {
      for (const entry of entries) {
        if (entry.isIntersecting) {
          nearViewport.value = true;
          if (!image.value) void loadImage();
        } else {
          // 离屏不取图；已经加载的把 `<img>` 摘掉，解码后的位图交给 GC/Chromium 回收
          nearViewport.value = false;
          image.value = null;
          // 取消还在排队的取图，别让滚过去的卡片把队列和后台日志刷满
          requestAbort?.abort();
          requestAbort = null;
          loadingImage.value = false;
        }
      }
    },
    // 预读 600px：滚回来时图已经在了，不至于先看到一排首字母占位
    { rootMargin: "600px 0px" },
  );
  if (rootEl.value) viewObserver.observe(rootEl.value);
});
watch(() => props.mod.fileName, loadImage);
/**
 * 下载完成后补扫时，封面可能还差一步落盘（要联网抓、还要写 meta.json），
 * 那一次列表里 `hasImage` 是 false，卡片就把图置空了 —— 文件名没变，
 * 上面那个 watch 不会重跑。等 `hasImage` 翻回 true 时再取一次。
 */
watch(
  () => props.mod.hasImage,
  (has, was) => {
    if (has && !was) void loadImage();
  },
);

/**
 * 切换「自动 / 裁切填满 / 完整显示」后重新取图。
 *
 * 两种口径是两个缓存文件，URL 不同，必须整张换掉；只改 CSS 会得到一张比例
 * 对不上的图。先置空让占位块顶一下，避免旧图按新规则被拉伸。
 */
watch(wantFull, () => {
  image.value = null;
  retries = 0;
  void loadImage();
});

onBeforeUnmount(() => {
  if (retryTimer !== null) window.clearTimeout(retryTimer);
  requestAbort?.abort();
  requestAbort = null;
  viewObserver?.disconnect();
});
</script>

<template>
  <article
    ref="rootEl"
    class="mod-card"
    :class="{
      off: !mod.enabled,
      invalid: !mod.valid,
      sm: size === 'sm',
      picked,
      static: props.static,
    }"
    tabindex="0"
    role="button"
    :aria-label="title"
    draggable="true"
    @click="onClick"
    @keydown.enter.prevent="$emit('open')"
    @keydown.space.prevent="$emit('open')"
    @contextmenu.prevent="$emit('menu', mod, $event)"
    @dragstart="onDragStart"
  >
    <span v-if="picked" class="pick-mark"><Icon name="check" :size="11" /></span>
    <div class="thumb">
      <img
        v-if="image"
        class="thumb-img"
        :src="image"
        :alt="title"
        loading="lazy"
        draggable="false"
      />
      <div v-else class="thumb-fallback" :style="fallbackStyle">
        <span class="initial">{{ initial }}</span>
        <svg class="watermark" viewBox="0 0 100 100" aria-hidden="true">
          <circle cx="50" cy="50" r="34" fill="none" stroke="currentColor" stroke-width="1.2" />
          <path d="M50 4v18M50 78v18M4 50h18M78 50h18" stroke="currentColor" stroke-width="1.2" />
        </svg>
        <span v-if="loadingImage" class="thumb-loading" />
      </div>

      <div class="thumb-shade" v-if="image" />

      <!-- 徽章排一行：以前每个都是 absolute top-left，同时出现会互相盖住 -->
      <div class="badge-row">
        <span v-if="mod.groupId" class="badge group-of" title="属于一个合集：这些 VPK 必须一起用">合集</span>
        <span v-if="mod.versions > 1" class="badge many" :title="`库里还有同名的其它版本（共 ${mod.versions} 份）`">
          多版本
        </span>
        <!-- 来源标签排最后：和列表视图同一个规矩，位置钉死才好扫读 -->
        <span v-if="mod.isWorkshop" class="badge workshop">创意工坊</span>
        <span v-else-if="isLocalImport" class="badge local" title="从本地文件导入的 MOD">本地导入</span>
      </div>
      <span v-if="mod.archive" class="badge archive" :title="archiveWarning(mod.archive)">
        <Icon name="alert" :size="11" /> {{ archiveLabel(mod.archive) }}
      </span>
      <span v-else-if="!mod.valid" class="badge broken">
        <Icon name="alert" :size="11" /> 无法解析
      </span>

      <div class="thumb-actions" @click.stop>
        <span v-if="mod.archive" class="archive-lock" :title="archiveWarning(mod.archive)">
          <Icon name="alert" :size="11" /> 仅存档
        </span>
        <ToggleSwitch
          v-else
          :model-value="mod.enabled"
          :busy="busy"
          @update:model-value="$emit('toggle')"
        />
        <button class="card-del" title="删除" @click="$emit('delete')">
          <Icon name="trash" :size="13" />
        </button>
      </div>
    </div>

    <div class="body">
      <div class="title-row">
        <h3 class="title" :title="title">{{ title }}</h3>
        <!-- 加载顺序：卡片视图没有那一列，标在标题行最右边，改顺序时不用切回列表 -->
        <span
          v-if="mod.priorityRank !== null"
          class="rank"
          :title="`加载顺序 #${mod.priorityRank + 1}：数字越小越先加载（冲突时它覆盖后者）`"
          >#{{ mod.priorityRank + 1 }}</span
        >
      </div>
      <div class="meta">
        <template v-if="author">
          <span class="ellipsis author" :title="author">{{ author }}</span>
          <span class="sep">·</span>
        </template>
        <span class="size">{{ formatBytes(mod.sizeBytes) }}</span>
        <template v-if="mod.publishedAt">
          <span class="sep">·</span>
          <span class="date" :title="`工坊发表时间：${formatDate(mod.publishedAt)}`">
            {{ formatDate(mod.publishedAt) }}
          </span>
        </template>
      </div>
      <div v-if="tags.length || isQcInvalid(mod)" class="tags">
        <!-- 「无效」固定在最左边：它比任何内容标签都重要 -->
        <span v-if="isQcInvalid(mod)" class="tag danger" title="质检判定：装了不会改变游戏">
          无效
        </span>
        <span v-for="tag in tags" :key="tag.raw" class="tag">{{ tag.label }}</span>
      </div>
    </div>
  </article>
</template>

<style scoped>
.mod-card {
  position: relative;
  display: flex;
  flex-direction: column;
  background: var(--panel);
  border: 1px solid var(--border);
  border-radius: var(--radius);
  overflow: hidden;
  cursor: pointer;
  transition: transform 0.16s ease, border-color 0.16s ease, box-shadow 0.16s ease;
  animation: fade-up 0.26s ease both;
  outline: none;
}

/* 窗口化滚动的卡片不播进场动画：反复挂载会一直闪 */
.mod-card.static {
  animation: none;
}

.mod-card:hover,
.mod-card:focus-visible {
  transform: translateY(-3px);
  border-color: var(--accent-line);
  box-shadow: var(--shadow-card);
}

/* 选中态：边框加粗 + 左上角勾，和表格视图的 picked 行呼应 */
.mod-card.picked {
  border-color: var(--accent-line);
  box-shadow: 0 0 0 2px var(--accent-soft);
}

.pick-mark {
  position: absolute;
  top: 7px;
  left: 7px;
  z-index: 3;
  width: 18px;
  height: 18px;
  display: grid;
  place-items: center;
  border-radius: 5px;
  color: var(--accent-fg, #fff);
  background: var(--accent);
  box-shadow: var(--shadow-sm);
}

.thumb {
  position: relative;
  flex: 0 0 auto;
  aspect-ratio: 16 / 9;
  overflow: hidden;
  background: var(--thumb-bg);
}

/* 图整张塞进 16/9 的格子，和工坊浏览页一个口径：缩略图管线出来的都是
   480×270，但自定义封面、旧缓存、合集封面这类比例不一定对得上，cover 一定
   砍掉一块，所以用 contain —— 格子尺寸统一、图整张可见，多出来的地方露出
   .thumb 的底色。
   绝对定位而不是 height: 100%：.thumb 是 place-items: center 的网格，
   百分比高度在网格项里会退化成 auto，图按自身比例撑开格子再被裁。 */
.thumb-img {
  position: absolute;
  inset: 0;
  width: 100%;
  height: 100%;
  object-fit: var(--fit-card, contain);
  display: block;
  transition: transform 0.4s ease, filter 0.3s ease;
}

.mod-card:hover .thumb-img {
  transform: scale(1.04);
}

.thumb-fallback {
  position: absolute;
  inset: 0;
  display: grid;
  place-items: center;
  color: var(--thumb-mark);
  background:
    radial-gradient(
      120% 120% at 20% 0%,
      hsl(var(--hue, 0) var(--thumb-sat-1) var(--thumb-l1)) 0%,
      hsl(calc(var(--hue, 0) + 30) var(--thumb-sat-2) var(--thumb-l2)) 55%,
      var(--thumb-base) 100%
    );
}

.initial {
  font-size: 40px;
  font-weight: 700;
  color: var(--thumb-initial);
  letter-spacing: 1px;
}

.watermark {
  position: absolute;
  width: 74%;
  opacity: 0.5;
}

.thumb-loading {
  position: absolute;
  inset: 0;
  background: linear-gradient(90deg, transparent, var(--hover), transparent);
  background-size: 200% 100%;
  animation: shimmer 1.3s ease-in-out infinite;
}

.thumb-shade {
  position: absolute;
  inset: 0;
  background: linear-gradient(180deg, rgba(8, 9, 12, 0.25) 0%, transparent 40%, rgba(8, 9, 12, 0.72) 100%);
  pointer-events: none;
}

/* 左上角一组徽章：排成一行，装不下就换行，不再互相覆盖 */
.badge-row {
  position: absolute;
  top: 8px;
  left: 8px;
  display: flex;
  flex-wrap: wrap;
  gap: 4px;
  max-width: calc(100% - 84px);
  pointer-events: none;
}

.badge-row .badge {
  position: static;
}

.badge {
  position: absolute;
  top: 8px;
  left: 8px;
  display: inline-flex;
  align-items: center;
  gap: 4px;
  height: 20px;
  padding: 0 7px;
  border-radius: 5px;
  font-size: 10px;
  font-weight: 600;
  letter-spacing: 0.6px;
  background: var(--img-badge-bg);
  border: 1px solid var(--img-badge-border);
  color: var(--img-badge-text);
  backdrop-filter: blur(6px);
}

.badge.workshop {
  background: var(--img-badge-info-bg);
  border-color: var(--img-badge-info-border);
  color: var(--img-badge-info-text);
}

.badge.broken,
.badge.archive {
  left: auto;
  right: 8px;
  background: var(--img-badge-danger-bg);
  border-color: var(--img-badge-danger-border);
  color: var(--img-badge-danger-text);
  letter-spacing: 0;
}

.archive-lock {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  height: 22px;
  padding: 0 8px;
  border-radius: 999px;
  font-size: 10.5px;
  font-weight: 600;
  background: var(--img-badge-danger-bg);
  border: 1px solid var(--img-badge-danger-border);
  color: var(--img-badge-danger-text);
  cursor: help;
}

/* 本地导入：和「创意工坊」抢同一个左上角，两者互斥（工坊物品不会被标成本地导入） */
.badge.local {
  letter-spacing: 0;
  background: var(--img-badge-bg);
  border-color: var(--img-badge-border);
  color: var(--img-badge-text);
}

/* 合集：强调色，和来源标签区分开——它说的是「不能单独用」，不是「从哪来的」 */
.badge.group-of {
  letter-spacing: 0;
  background: var(--accent-soft);
  border-color: var(--accent-line);
  color: var(--accent);
}

/* 多：同名多版本，提醒去详情里挑一份启用的 */
.badge.many {
  letter-spacing: 0;
  background: var(--img-badge-bg);
  border-color: var(--img-badge-border);
  color: var(--img-badge-text);
}

.thumb-actions {
  position: absolute;
  right: 8px;
  bottom: 8px;
  display: flex;
  align-items: center;
  gap: 6px;
}

.card-del {
  width: 24px;
  height: 24px;
  display: flex;
  align-items: center;
  justify-content: center;
  border-radius: 7px;
  border: 1px solid var(--border-strong);
  color: var(--text-2);
  background: var(--panel);
  cursor: pointer;
  transition: color 0.14s ease, border-color 0.14s ease, background 0.14s ease;
}

.card-del:hover {
  color: var(--danger-text);
  border-color: var(--danger-line);
  background: var(--danger-soft, color-mix(in srgb, var(--danger) 10%, var(--panel)));
}

.body {
  padding: 10px 12px 12px;
  display: flex;
  flex-direction: column;
  gap: 5px;
  min-width: 0;
}

.title {
  font-size: 13.5px;
  font-weight: 600;
  line-height: 1.35;
  color: var(--text);
  display: -webkit-box;
  -webkit-line-clamp: 2;
  line-clamp: 2;
  -webkit-box-orient: vertical;
  overflow: hidden;
}

/* 标题 + 加载顺序同一行：标题吃掉宽度，序号贴在最右边不换行 */
.title-row {
  display: flex;
  align-items: baseline;
  gap: 6px;
  min-width: 0;
}

.title-row .title {
  flex: 1 1 auto;
  min-width: 0;
}

.rank {
  flex: 0 0 auto;
  font-size: 10.5px;
  font-weight: 600;
  color: var(--text-3);
  font-variant-numeric: tabular-nums;
}

.meta {
  display: flex;
  align-items: center;
  gap: 5px;
  font-size: 11.5px;
  color: var(--text-3);
  min-width: 0;
}

.author {
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.sep {
  opacity: 0.6;
}

.date {
  flex: 0 0 auto;
  font-size: 10.5px;
  color: var(--text-dim);
}

.size {
  flex: 0 0 auto;
}

.tags {
  display: flex;
  gap: 4px;
  flex-wrap: wrap;
  margin-top: 2px;
  max-height: 20px;
  overflow: hidden;
}

.tag {
  font-size: 10.5px;
  color: var(--text-2);
  background: var(--fill);
  border: 1px solid var(--border);
  border-radius: 4px;
  padding: 1px 5px;
}

/* 「无效」红标：卡片再窄也不缩，别把最重要的结论挤成省略号 */
.tag.danger {
  flex: 0 0 auto;
  color: var(--danger-text);
  background: var(--danger-soft);
  border-color: var(--danger-line);
  font-weight: 600;
}

/* 未启用只压标题颜色，封面保持原色。
   以前这里还挂了一层 grayscale + 压暗的 filter，缩略图墙满屏灰块，
   看着像图片加载失败；「这条没开」的标识交给开关和标题就够了。 */
.mod-card.off .title {
  color: var(--text-2);
}

.mod-card.invalid {
  border-color: var(--danger-line);
}

.ellipsis {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

/* 缩略图模式：只留封面 + 一行标题，单位面积塞更多封面 */
.mod-card.sm .body {
  padding: 7px 9px 9px;
  gap: 2px;
}

.mod-card.sm .title {
  font-size: 12px;
  line-height: 1.3;
  min-height: 0;
  -webkit-line-clamp: 1;
  line-clamp: 1;
}

.mod-card.sm .meta {
  font-size: 10.5px;
  gap: 4px;
}

.mod-card.sm .tags {
  display: none;
}

.mod-card.sm .badge {
  height: 17px;
  padding: 0 5px;
  font-size: 8.5px;
  letter-spacing: 0.4px;
  top: 6px;
  left: 6px;
}

.mod-card.sm .thumb-actions {
  right: 5px;
  bottom: 5px;
  transform: scale(0.86);
  transform-origin: bottom right;
}
</style>
