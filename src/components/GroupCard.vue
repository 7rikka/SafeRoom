<script setup lang="ts">
import { computed, ref, watch } from "vue";
import GroupDetail from "./GroupDetail.vue";
import Icon from "./Icon.vue";
import ToggleSwitch from "./ToggleSwitch.vue";
import { useLibrary } from "@/composables/useLibrary";
import { IMPORT_TAG, translateTag } from "@/tags";
import { formatBytes } from "@/utils";
import type { ModEntry, ModGroup } from "@/types";

/**
 * 卡片视图里的一张「合集」。
 *
 * 和 ModCard 同尺寸同网格、和文件夹卡一样是「容器」，但合集和文件夹的地位不同：
 * 合集里的文件合起来才算一个 MOD，所以卡片上要给文件数、总大小、启用数，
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
  /** 整个合集启停正在写盘 */
  busy?: boolean;
}>();

const emit = defineEmits<{
  (e: "toggle"): void;
  (e: "rename"): void;
  (e: "disband"): void;
  (e: "menu", event: MouseEvent): void;
  (e: "open", mod: ModEntry): void;
  (e: "remove-member", mod: ModEntry): void;
  /** 合集内上移 / 下移一个成员（合集内加载顺序） */
  (e: "move-member", mod: ModEntry, delta: number): void;
  /** 整个合集启用 / 禁用（成员不能单独开关） */
  (e: "toggle-all", enabled: boolean): void;
  (e: "copy", text: string): void;
}>();

const enabledCount = computed(() => props.members.filter((m) => m.enabled).length);

const { tagLang, activeTags } = useLibrary();

/**
 * 标签：合集自己没有标签，这一列是成员标签的并集——和表格视图里的合集行、
 * 以及单个 MOD 卡片同一套口径（`activeTags` 跟着设置里的「标签来源」走）。
 *
 * 去重按原始值、保持首次出现的顺序；「本地导入」是来源标记，不是内容标签，跳过。
 * 卡片上只放前 3 个（和 ModCard 一致），悬停能看到全部。
 */
const unionTags = computed(() => {
  const seen = new Set<string>();
  const out: { raw: string; label: string }[] = [];
  for (const mod of props.members) {
    for (const raw of activeTags(mod)) {
      if (raw === IMPORT_TAG || seen.has(raw)) continue;
      seen.add(raw);
      out.push({ raw, label: translateTag(raw, tagLang.value) });
    }
  }
  return out;
});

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
    :aria-label="`合集 ${group.name}`"
    :title="`${group.name} · 点开看合集内每个文件`"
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
      <span class="tag">合集</span>
      <span class="chev" :class="{ open: expanded }"><Icon name="chevronRight" :size="11" /></span>
      <!-- 开关和删除都是「整张卡」的附属操作，挡住卡片点击，免得点一下顺手展开了 -->
      <div class="thumb-actions" @click.stop>
        <ToggleSwitch
          :model-value="allEnabled"
          :busy="!!busy"
          @update:model-value="emit('toggle-all', $event)"
        />
        <button
          class="card-del"
          title="解散合集（不动 vpk 文件）"
          @click="emit('disband')"
        >
          <Icon name="trash" :size="13" />
        </button>
      </div>
    </div>
    <div class="body">
      <span class="title" :title="group.name">{{ group.name }}</span>
      <span class="meta">
        <span>{{ members.length }} 个文件</span>
        <template v-if="totalBytes">
          <span class="dot">·</span>
          <span>{{ formatBytes(totalBytes) }}</span>
        </template>
        <template v-if="group.source === 'workshop'">
          <span class="dot">·</span>
          <span>工坊合集</span>
        </template>
      </span>
      <!-- 标签跟在元信息下面，和 ModCard 的位置一致；卡片宽度不够就折行、超出裁掉 -->
      <div v-if="unionTags.length" class="content-tags" :title="unionTags.map((t) => t.label).join('、')">
        <span v-for="tag in unionTags.slice(0, 3)" :key="tag.raw" class="ctag" :title="tag.raw">
          {{ tag.label }}
        </span>
      </div>
    </div>
  </article>

  <!-- 明细卡占满整行：里面是张表，挤在网格的一格里读不了 -->
  <div v-if="expanded" class="group-detail-card">
    <header class="gd-head">
      <span class="gd-name">{{ group.name }}</span>
      <div class="gd-acts">
        <button class="gd-act" title="重命名合集" @click="emit('rename')">
          <Icon name="pencil" :size="12" />
        </button>
        <button class="gd-act danger" title="解散合集（不动 vpk 文件）" @click="emit('disband')">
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

/* 封面比例和 ModCard 的 .thumb 一致（16/9）：合集卡片和 MOD 卡片并排时，
   封面高度不该一个撑满、一个按比例，看着像两种东西。

   overflow: hidden 加绝对定位的 img 是必须的，不是装饰：合集封面来自工坊
   预览图，比例不一定是 16/9（这库里那张原图 5760×4608，4:3）。.thumb 是 grid
   容器，img 的 height: 100% 在「容器高度由 aspect-ratio 决定、img 又是容器内容」
   之间成环，百分比按 auto 处理，于是 img 按自身比例撑起网格行的 min-content
   （279 宽 × 4608/5760 = 223px），把 .thumb 顶到 223px —— MOD 卡片那边靠
   overflow: hidden 把自动最小尺寸压成 0 才没露出来。img 改成绝对定位后脱离
   网格流，高度由 .thumb 给定，object-fit 才真正生效。 */
.thumb {
  position: relative;
  aspect-ratio: 16 / 9;
  display: grid;
  place-items: center;
  overflow: hidden;
  background: var(--accent-soft);
}

.ico {
  color: var(--accent);
}

/* 工坊合集封面：铺满缩略图区，圆角由 .thumb 裁 */
.thumb.photo {
  background: var(--thumb-bg);
}

/* 和 ModCard / 工坊浏览页一个口径：格子 16/9 固定，图 contain 整张露出，
   比例不对（方图、竖图）就左右或上下留底色，不裁也不拉扁 */
.thumb-img {
  position: absolute;
  inset: 0;
  width: 100%;
  height: 100%;
  object-fit: var(--fit-card, contain);
  display: block;
}

/* 「合集」这个字是关键信息：这不是一个 vpk，是一套 */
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

/* 和 ModCard 的封面控件同位置同尺寸：两种卡片并排时不该有两种摆法 */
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

/* 缩略图模式一行挤三四个卡，控件跟着缩一点，别把封面盖住 */
.group-card.sm .thumb-actions {
  right: 5px;
  bottom: 5px;
  transform: scale(0.86);
  transform-origin: bottom right;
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

/* 成员标签并集：样式照抄 ModCard 的 `.tags` / `.tag`（那边是 scoped，落不到这里，
   所以类名换成 content-tags / ctag，别和封面角上那个「合集」徽章的 .tag 撞） */
.content-tags {
  display: flex;
  gap: 4px;
  flex-wrap: wrap;
  margin-top: 2px;
  max-height: 20px;
  overflow: hidden;
}

.ctag {
  font-size: 10.5px;
  color: var(--text-2);
  background: var(--fill);
  border: 1px solid var(--border);
  border-radius: 4px;
  padding: 1px 5px;
}

/* 缩略图模式一行挤三四个卡，和 ModCard 一样干脆不显示标签 */
.group-card.sm .content-tags {
  display: none;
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
