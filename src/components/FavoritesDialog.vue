<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, reactive, ref } from "vue";
import Icon from "@/components/Icon.vue";
import { useFavorites } from "@/composables/useFavorites";
import type { FavoriteItem } from "@/types";
import { formatBytes, formatDate, formatRelative } from "@/utils";

/**
 * 工坊收藏：一个独立的清单弹窗。
 *
 * 以前它是工坊页的第三个页签，把顶部那块分段控件撑成三格、滑块也跟着错位；
 * 而且「收藏」本质上是一份跨页面的书签，挂在工坊页里，从别处想看还得先过来。
 * 现在入口放在工坊页右上角，弹窗自己滚自己的，翻列表的页码和滚动都不受影响。
 *
 * 数据全走 `useFavorites` 这份单例，取消收藏后这里立刻少一行，不用再拉一遍盘。
 */
const emit = defineEmits<{ close: []; resolve: [id: string, isCollection: boolean] }>();

const favorites = useFavorites();
const keyword = ref("");

/**
 * 封面加载失败的条目。
 *
 * 收藏存的是快照，`previewUrl` 会一直留着；但工坊物品被作者删掉后，Steam 连
 * CDN 上的那张图一起清了，再取就是 404。没有兜底的话这里会留一个碎图图标，
 * 看着像程序坏了——退回首字方块，和「本来就没有封面」一个样子。
 */
const brokenCovers = reactive(new Set<string>());

const list = computed(() => {
  const q = keyword.value.trim().toLowerCase();
  const all = favorites.items.value;
  if (!q) return all;
  return all.filter(
    (it) => it.title.toLowerCase().includes(q) || it.id.includes(q),
  );
});

function pick(fav: FavoriteItem) {
  // 合集标记必须一起传：解析页要靠它拼 /workshop 链接，否则子项列表出不来
  emit("resolve", fav.id, !!fav.isCollection);
  emit("close");
}

/** 数字带千分位，和详情页的「订阅」写法一致 */
function count(n: number): string {
  return (n || 0).toLocaleString("zh-CN");
}

/** 塞进 CSS 变量当 url("…") 用，给「完整显示」时的模糊底图用 */
function coverUrl(url: string | null | undefined) {
  if (!url) return undefined;
  return { "--cover-url": `url("${url.replace(/\\/g, "\\\\").replace(/"/g, '\\"')}")` };
}

function onKeydown(e: KeyboardEvent) {
  if (e.key === "Escape") {
    // 输入框里按 ESC 先清搜索词，再按一次才关窗——手在键盘上时不用去摸鼠标
    if (keyword.value) {
      keyword.value = "";
      return;
    }
    emit("close");
  }
}

onMounted(() => document.addEventListener("keydown", onKeydown));
onBeforeUnmount(() => document.removeEventListener("keydown", onKeydown));

void favorites.load();
</script>

<template>
  <Teleport to="body">
    <div class="overlay" @click.self="emit('close')">
      <div class="dialog" role="dialog" aria-modal="true" aria-label="工坊收藏">
        <header class="head">
          <div class="head-title">
            <span class="head-icon"><Icon name="star" :size="15" /></span>
            <strong>收藏</strong>
            <span class="sub">{{ favorites.count.value }} 项</span>
          </div>
          <button class="icon-btn" title="关闭" @click="emit('close')">
            <Icon name="x" :size="16" />
          </button>
        </header>

        <!-- 收藏多了之后翻起来很费眼，给个搜索框按标题 / id 过滤 -->
        <div v-if="favorites.items.value.length" class="search-row">
          <Icon name="search" :size="14" />
          <input
            v-model="keyword"
            class="input"
            placeholder="在收藏里找（标题或工坊 ID）"
            spellcheck="false"
          />
          <button v-if="keyword" class="icon-btn" title="清空" @click="keyword = ''">
            <Icon name="x" :size="14" />
          </button>
        </div>

        <div v-if="!favorites.items.value.length" class="empty">
          <span class="empty-icon"><Icon name="star" :size="20" /></span>
          <strong>还没有收藏</strong>
          <span class="faint">
            在「浏览工坊」的卡片右上角点星标，或者解析页点「收藏」，都会存到这里。
          </span>
        </div>

        <div v-else-if="!list.length" class="empty">
          <span class="faint">没有匹配「{{ keyword }}」的收藏</span>
        </div>

        <ul v-else class="rows">
          <li v-for="fav in list" :key="fav.id" class="row" @click="pick(fav)">
            <div class="thumb" :style="coverUrl(fav.previewUrl)">
              <img
                v-if="fav.previewUrl && !brokenCovers.has(fav.id)"
                :src="fav.previewUrl"
                alt=""
                loading="lazy"
                @error="brokenCovers.add(fav.id)"
              />
              <span v-else class="thumb-fallback">{{ fav.title.slice(0, 1) || "?" }}</span>
              <span v-if="fav.isCollection" class="thumb-badge">合集</span>
            </div>

            <div class="meta">
              <span class="title" :title="fav.title">
                {{ fav.title || `#${fav.id}` }}
              </span>
              <span class="line faint">
                <span>#{{ fav.id }}</span>
                <span v-if="fav.subscriptions">· {{ count(fav.subscriptions) }} 订阅</span>
                <span v-if="fav.fileSize">· {{ formatBytes(fav.fileSize) }}</span>
              </span>
              <span class="line faint">
                <span :title="formatDate(fav.addedAt)">{{ formatRelative(fav.addedAt) }}收藏</span>
                <span v-if="fav.timeUpdated">· {{ formatRelative(fav.timeUpdated * 1000) }}更新</span>
              </span>
            </div>

            <div class="acts">
              <button class="icon-btn" title="在工坊页解析这一条" @click.stop="pick(fav)">
                <Icon name="search" :size="14" />
              </button>
              <button
                class="icon-btn danger"
                title="取消收藏"
                @click.stop="favorites.remove(fav.id)"
              >
                <Icon name="trash" :size="14" />
              </button>
            </div>
          </li>
        </ul>
      </div>
    </div>
  </Teleport>
</template>

<style scoped>
.overlay {
  position: fixed;
  inset: 0;
  z-index: 74;
  display: flex;
  align-items: center;
  justify-content: center;
  padding: 28px;
  background: var(--overlay);
  backdrop-filter: blur(2px);
}

.dialog {
  display: flex;
  flex-direction: column;
  width: min(620px, 100%);
  max-height: min(640px, 100%);
  overflow: hidden;
  border-radius: 16px;
  border: 1px solid var(--border-strong);
  background: var(--panel);
  box-shadow: var(--shadow-lg);
}

.head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  padding: 13px 14px 13px 16px;
  border-bottom: 1px solid var(--border);
}

.head-title {
  display: flex;
  align-items: center;
  gap: 8px;
}

.head-title strong {
  font-size: 14px;
}

.head-icon {
  display: inline-grid;
  place-items: center;
  width: 24px;
  height: 24px;
  border-radius: 7px;
  color: #b8791a;
  background: rgba(255, 196, 83, 0.16);
}

/* 星标只描边看着灰，点亮时填充才有「收藏」的意思 */
.head-icon :deep(svg) {
  fill: currentColor;
}

.sub {
  font-size: 12px;
  color: var(--text-dim);
}

.search-row {
  display: flex;
  align-items: center;
  gap: 8px;
  padding: 10px 14px;
  border-bottom: 1px solid var(--border);
  color: var(--text-3);
  background: var(--bg-soft);
}

.search-row .input {
  flex: 1;
  min-width: 0;
  height: 28px;
  padding: 0 8px;
  font-size: 12.5px;
}

.empty {
  display: flex;
  flex-direction: column;
  align-items: center;
  gap: 7px;
  padding: 44px 24px;
  text-align: center;
  color: var(--text-2);
}

.empty-icon {
  color: var(--text-3);
}

.empty strong {
  font-size: 13px;
}

.empty .faint {
  max-width: 340px;
  font-size: 12px;
  line-height: 1.6;
}

.rows {
  flex: 1;
  min-height: 0;
  overflow-y: auto;
  margin: 0;
  padding: 6px;
  list-style: none;
}

.row {
  display: grid;
  grid-template-columns: 104px minmax(0, 1fr) auto;
  align-items: center;
  gap: 12px;
  padding: 8px;
  border-radius: 10px;
  cursor: pointer;
  transition: background 0.14s;
}

.row:hover {
  background: var(--fill);
}

.thumb {
  position: relative;
  overflow: hidden;
  border-radius: 8px;
  background: var(--panel-3);
}

.thumb img {
  position: relative;
  display: block;
  width: 100%;
  aspect-ratio: 16 / 9;
  object-fit: var(--fit-workshop, cover);
}

/* 完整显示时垫一层同图模糊底，填满两侧留白 */
:root[data-fit-workshop="contain"] .thumb::before {
  content: "";
  position: absolute;
  inset: 0;
  background-image: var(--cover-url);
  background-size: cover;
  background-position: center;
  filter: blur(14px) brightness(0.68);
  transform: scale(1.1);
}

.thumb-fallback {
  display: grid;
  place-items: center;
  width: 100%;
  aspect-ratio: 16 / 9;
  font-size: 17px;
  font-weight: 600;
  color: var(--text-3);
}

.thumb-badge {
  position: absolute;
  left: 4px;
  top: 4px;
  padding: 0 5px;
  border-radius: 999px;
  font-size: 10px;
  line-height: 15px;
  background: rgba(0, 0, 0, 0.62);
  color: #fff;
}

.meta {
  display: flex;
  flex-direction: column;
  gap: 3px;
  min-width: 0;
}

.title {
  overflow: hidden;
  font-size: 12.5px;
  font-weight: 600;
  line-height: 1.4;
  white-space: nowrap;
  text-overflow: ellipsis;
}

.line {
  display: flex;
  gap: 5px;
  overflow: hidden;
  font-size: 11px;
  white-space: nowrap;
  text-overflow: ellipsis;
}

.acts {
  display: flex;
  gap: 4px;
  /* 行尾按钮平时淡一点，指到这一行才实——否则一屏两列图标比标题还抢眼 */
  opacity: 0.5;
  transition: opacity 0.14s;
}

.row:hover .acts {
  opacity: 1;
}

.icon-btn {
  display: inline-grid;
  place-items: center;
  width: 26px;
  height: 26px;
  border: 1px solid transparent;
  border-radius: 7px;
  background: none;
  color: var(--text-2);
  cursor: pointer;
  transition: background 0.14s, color 0.14s, border-color 0.14s;
}

.icon-btn:hover {
  border-color: var(--border);
  background: var(--panel);
  color: var(--text);
}

.icon-btn.danger:hover {
  border-color: rgba(214, 92, 92, 0.4);
  color: var(--danger);
  background: rgba(214, 92, 92, 0.1);
}
</style>
