<script setup lang="ts">
import FolderCover from "./FolderCover.vue";
import Icon from "./Icon.vue";
import { formatBytes } from "@/utils";
import type { ModFolder } from "@/types";

/**
 * 卡片视图里的文件夹。和 ModCard 同尺寸、同网格，只是缩略图换成 SVG 文件夹，
 * 一眼能和「真 MOD」区分开（文件夹卡没有启停开关，也没有标签）。
 */
withDefaults(
  defineProps<{
    folder: ModFolder;
    count: number;
    /** 文件夹内 MOD 的总大小（字节） */
    sizeBytes: number;
    size?: "md" | "sm";
    /** 正有 MOD 悬停在这张卡上（父组件统一管，拖动离开时由它清掉） */
    dropActive?: boolean;
  }>(),
  { size: "md", dropActive: false },
);

const emit = defineEmits<{
  (e: "open"): void;
  (e: "menu", event: MouseEvent): void;
  (e: "drop", event: DragEvent): void;
  /** 有东西被拖到卡片上方：父组件据此点亮这张卡 */
  (e: "dragover", event: DragEvent): void;
  (e: "dragleave"): void;
}>();
</script>

<template>
  <article
    class="folder-card"
    :class="{ sm: size === 'sm', drop: dropActive }"
    tabindex="0"
    role="button"
    :aria-label="`文件夹 ${folder.name}`"
    :title="`打开文件夹「${folder.name}」`"
    @click="emit('open')"
    @keydown.enter.prevent="emit('open')"
    @contextmenu.prevent="emit('menu', $event)"
    @dragover.prevent="emit('dragover', $event)"
    @dragleave="emit('dragleave')"
    @drop.prevent="emit('drop', $event)"
  >
    <div class="thumb">
      <span class="ico"><FolderCover /></span>
    </div>
    <div class="body">
      <span class="title" :title="folder.name">{{ folder.name }}</span>
      <span class="meta">
        <Icon name="groups" :size="11" />
        文件夹 · {{ count }} 个 MOD
        <template v-if="sizeBytes"> · {{ formatBytes(sizeBytes) }}</template>
      </span>
    </div>
  </article>
</template>

<style scoped>
.folder-card {
  display: flex;
  flex-direction: column;
  min-width: 0;
  border: 1px solid var(--border);
  border-radius: 11px;
  overflow: hidden;
  background: var(--panel-2);
  cursor: pointer;
  transition: border-color 0.15s, background 0.15s;
}

.folder-card:hover {
  border-color: var(--accent-line);
  background: var(--hover);
}

/* 拖到卡上：和列表视图的文件夹行同一套高亮语言（描边 + 淡底），
   松手前就让人确信「放这里会进这个文件夹」 */
.folder-card.drop {
  border-color: var(--accent);
  background: var(--accent-soft);
}

.thumb {
  /* 不用固定宽高比：网格会把同一行的卡片拉成等高，这里吃掉剩余高度，
     图标才能在卡片里居中，而不是缩略图下面空一大块 */
  flex: 1;
  min-height: 96px;
  display: grid;
  place-items: center;
  background: var(--accent-soft);
}

.ico {
  display: block;
  width: 64px;
  height: 58px;
}

.folder-card.sm .ico {
  width: 46px;
  height: 42px;
}

.body {
  padding: 10px 12px 12px;
  display: flex;
  flex-direction: column;
  gap: 3px;
  min-width: 0;
}

.folder-card.sm .body {
  padding: 8px 9px 10px;
}

.title {
  font-size: 13.5px;
  font-weight: 600;
  color: var(--text);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.folder-card.sm .title {
  font-size: 12px;
}

.meta {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  font-size: 11px;
  color: var(--text-3);
}
</style>
