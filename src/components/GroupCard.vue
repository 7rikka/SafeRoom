<script setup lang="ts">
import { computed, ref, watch } from "vue";
import GroupDetail from "./GroupDetail.vue";
import Icon from "./Icon.vue";
import ToggleSwitch from "./ToggleSwitch.vue";
import { formatBytes } from "@/utils";
import type { ModEntry, ModGroup } from "@/types";

/**
 * 卡片视图里的一张「组」。
 *
 * 和 ModCard 同尺寸同网格、和文件夹卡一样是「容器」，但组和文件夹的地位不同：
 * 组里的文件合起来才算一个 MOD，所以卡片上要给文件数、总大小、启用数，
 * 展开后是成员明细（名称 / 文件名 / 版本 / 发布日期 / sha1）。
 */
const props = defineProps<{
  group: ModGroup;
  members: ModEntry[];
  expanded: boolean;
  sha1: Record<string, string>;
  computing: boolean;
  totalBytes: number;
  size?: "md" | "sm";
  /** 整组启停正在写盘 */
  busy?: boolean;
}>();

const emit = defineEmits<{
  (e: "toggle"): void;
  (e: "rename"): void;
  (e: "disband"): void;
  (e: "menu", event: MouseEvent): void;
  (e: "open", mod: ModEntry): void;
  (e: "remove-member", mod: ModEntry): void;
  /** 组内上移 / 下移一个成员（组内加载顺序） */
  (e: "move-member", mod: ModEntry, delta: number): void;
  /** 整组启用 / 禁用（成员不能单独开关） */
  (e: "toggle-all", enabled: boolean): void;
  (e: "copy", text: string): void;
}>();

const enabledCount = computed(() => props.members.filter((m) => m.enabled).length);

/** 封面加载失败（工坊图挂了 / 没网）时退回图标，别在卡片上留一块空白 */
const coverBroken = ref(false);
watch(
  () => props.group.cover,
  () => {
    coverBroken.value = false;
  },
);
const cover = computed(() =>
  props.group.cover && !coverBroken.value ? props.group.cover : null,
);
const allEnabled = computed(
  () => props.members.length > 0 && enabledCount.value === props.members.length,
);
</script>

<template>
  <article
    class="group-card"
    :class="{ sm: size === 'sm', open: expanded }"
    tabindex="0"
    role="button"
    :aria-expanded="expanded"
    :aria-label="`组 ${group.name}`"
    :title="`${group.name} · 点开看组内每个文件`"
    @click="emit('toggle')"
    @keydown.enter.prevent="emit('toggle')"
    @contextmenu.prevent="emit('menu', $event)"
  >
    <div class="thumb" :class="{ photo: cover }">
      <img
        v-if="cover"
        class="thumb-img"
        :src="cover"
        :alt="group.name"
        loading="lazy"
        @error="coverBroken = true"
      />
      <span v-else class="ico"><Icon name="package" :size="size === 'sm' ? 22 : 30" /></span>
      <span class="tag">组</span>
      <span class="chev" :class="{ open: expanded }"><Icon name="chevronRight" :size="11" /></span>
    </div>
    <div class="body">
      <span class="title" :title="group.name">{{ group.name }}</span>
      <span class="meta">
        <span>{{ members.length }} 个文件</span>
        <template v-if="totalBytes">
          <span class="dot">·</span>
          <span>{{ formatBytes(totalBytes) }}</span>
        </template>
      </span>
      <span class="meta">
        <span v-if="group.source === 'workshop'">工坊合集</span>
        <ToggleSwitch
          :model-value="allEnabled"
          :busy="!!busy"
          @update:model-value="emit('toggle-all', $event)"
        />
      </span>
    </div>
  </article>

  <!-- 明细卡占满整行：里面是张表，挤在网格的一格里读不了 -->
  <div v-if="expanded" class="group-detail-card">
    <header class="gd-head">
      <span class="gd-name">{{ group.name }}</span>
      <div class="gd-acts">
        <button class="gd-act" title="重命名组" @click="emit('rename')">
          <Icon name="pencil" :size="12" />
        </button>
        <button class="gd-act danger" title="解散组（不动 vpk 文件）" @click="emit('disband')">
          <Icon name="trash" :size="12" />
        </button>
        <button class="gd-act" title="收起" @click="emit('toggle')">
          <Icon name="x" :size="12" />
        </button>
      </div>
    </header>
    <GroupDetail
      :group="group"
      :members="members"
      :sha1="sha1"
      :computing="computing"
      @open="emit('open', $event)"
      @remove-member="emit('remove-member', $event)"
      @move-member="(mod, delta) => emit('move-member', mod, delta)"
      @copy="emit('copy', $event)"
    />
  </div>
</template>

<style scoped>
.group-card {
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

.group-card:hover {
  border-color: var(--accent-line);
  background: var(--hover);
}

.group-card.open {
  border-color: var(--accent);
}

.thumb {
  position: relative;
  flex: 1;
  min-height: 96px;
  display: grid;
  place-items: center;
  background: var(--accent-soft);
}

.ico {
  color: var(--accent);
}

/* 工坊合集封面：铺满缩略图区，圆角由 .thumb 裁 */
.thumb.photo {
  background: var(--thumb-bg);
}

.thumb-img {
  width: 100%;
  height: 100%;
  object-fit: cover;
  display: block;
}

/* 「组」这个字是关键信息：这不是一个 vpk，是一套 */
.tag {
  position: absolute;
  top: 8px;
  left: 8px;
  font-size: 9.5px;
  font-weight: 700;
  letter-spacing: 0.5px;
  padding: 2px 6px;
  border-radius: 4px;
  color: var(--accent);
  background: var(--panel);
  border: 1px solid var(--accent-line);
}

.chev {
  position: absolute;
  top: 8px;
  right: 8px;
  display: grid;
  place-items: center;
  width: 20px;
  height: 20px;
  border-radius: 5px;
  color: var(--text-3);
  background: var(--panel);
  border: 1px solid var(--border);
  transition: transform 0.15s;
}

.chev.open {
  transform: rotate(90deg);
}

.body {
  padding: 10px 12px 12px;
  display: flex;
  flex-direction: column;
  gap: 3px;
  min-width: 0;
}

.group-card.sm .body {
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

.group-card.sm .title {
  font-size: 12px;
}

.meta {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  font-size: 11px;
  color: var(--text-3);
}

.dot {
  opacity: 0.5;
}

.group-detail-card {
  grid-column: 1 / -1;
  border: 1px solid var(--accent-line);
  border-radius: 11px;
  background: var(--panel);
  padding: 10px 14px 12px;
}

.gd-head {
  display: flex;
  align-items: center;
  gap: 8px;
  margin-bottom: 6px;
}

.gd-name {
  font-size: 12.5px;
  font-weight: 600;
  color: var(--text);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.gd-acts {
  margin-left: auto;
  display: inline-flex;
  gap: 3px;
}

.gd-act {
  display: grid;
  place-items: center;
  width: 22px;
  height: 22px;
  padding: 0;
  border: 1px solid var(--border);
  border-radius: 5px;
  background: transparent;
  color: var(--text-3);
  cursor: pointer;
}

.gd-act:hover {
  color: var(--text);
  background: var(--hover);
}

.gd-act.danger:hover {
  color: var(--danger-text, #c0392b);
}
</style>
