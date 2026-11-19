<script setup lang="ts">
import { computed, onMounted, ref, watch } from "vue";
import { api, toMessage } from "@/api";
import Icon from "@/components/Icon.vue";
import { useDownloads } from "@/composables/useDownloads";
import { useLibrary } from "@/composables/useLibrary";
import { useToast } from "@/composables/useToast";
import { translateTags } from "@/tags";
import type { BrowseItem } from "@/types";
import { WORKSHOP_RELAY_DIRECT } from "@/types";
import { formatBytes, formatRelative, hueOf } from "@/utils";

const emit = defineEmits<{
  /** 点卡片：交给解析页看详情（合集则是展开子项） */
  (e: "resolve", id: string): void;
  /** 显式选了直连又没配 key：把用户送去设置页 */
  (e: "goto-settings"): void;
  /** 没有自建库时点下载：弹出「新建库」对话框 */
  (e: "create-library"): void;
}>();

/**
 * 排序名必须和后端 `browse_sort_key` 的白名单一致，认不出来的一律回「最近更新」。
 *
 * 默认不是「热门」：MOD 的价值在「最近还在改」，trend 会长期把几个老牌热门顶在
 * 前面，用户点进浏览页想看的其实是这两天有什么新的。
 */
const SORTS = [
  { key: "recent_updated", label: "最近更新" },
  { key: "trend", label: "热门" },
  { key: "newest", label: "最新发布" },
  { key: "top_rated", label: "最多好评" },
  { key: "most_subscribed", label: "订阅最多" },
];

/**
 * 常用的工坊标签，写死一份快筛条。
 *
 * 不做「从当前页动态收集」：一页只有 100 条，收集出来的标签集合每翻一页都在变，
 * 用户刚想点那个「Weapons」下一屏就没了。这些名字都是 Steam 返回的精确值（区分大小写），
 * 中文显示靠 `translateTags`。
 *
 * 注意 L4D2 **没有** `Maps` 标签，找地图要用 Campaigns / Survival / Single Player。
 */
const QUICK_TAGS = [
  "Campaigns",
  "Survival",
  "Versus",
  "Co-op",
  "Single Player",
  "Models",
  "Textures",
  "Weapons",
  "Sounds",
  "UI",
  "Scripts",
  "Miscellaneous",
];

const toast = useToast();
const { mods, modLibraries, activeId, tagLang, workshopRelay, steamApiKey } = useLibrary();
const { add, starting } = useDownloads();

/* ---------------- 状态 ---------------- */

const page = ref(1);
const total = ref(0);
const items = ref<BrowseItem[]>([]);
const loading = ref(false);
const error = ref<string | null>(null);
/** 根节点：翻页后要拿它找到外层的滚动容器 */
const root = ref<HTMLElement | null>(null);

const sort = ref("recent_updated");
const filetype = ref(0);
/** 输入框里的字（还没提交） */
const keyword = ref("");
/** 已提交的搜索词：只有它进请求，避免每敲一个字就打一次 Steam */
const applied = ref("");
const tags = ref<string[]>([]);
const matchAll = ref(false);

const targetLib = ref<string | null>(activeId.value);
/**
 * 真正能当下载目标的库：只认自建库。
 *
 * 当前激活的可能是游戏库（`left4dead2/addons`），而 `modLibraries` 里没有它，
 * 这里 find 不到就是 null——按钮变「先建库」，绝不会把工坊包直接写进游戏目录。
 */
const targetLibrary = computed(
  () => modLibraries.value.find((lib) => lib.id === targetLib.value) ?? null,
);
const addingId = ref<string | null>(null);
/** 封面 404 的 id：Steam 缩略图偶尔挂，别留一个空洞 */
const brokenCovers = ref<string[]>([]);

/**
 * 只有「显式直连且没配 key」才会读不到列表：空串 / 漏配都走内置中转。
 * 中转地址的优先级和 key 一样——配了任一个就能浏览。
 */
const relayDirect = computed(
  () => (workshopRelay.value ?? "").trim().toLowerCase() === WORKSHOP_RELAY_DIRECT,
);
const configured = computed(() => !relayDirect.value || !!steamApiKey.value);

/** 库里已有的工坊 id：卡片上标「已入库」，不用每次渲染都遍历 4900 条 */
const ownedIds = computed(() => {
  const set = new Set<string>();
  for (const mod of mods.value) {
    if (mod.workshopId) set.add(mod.workshopId);
  }
  return set;
});

const totalPages = computed(() => Math.max(1, Math.ceil(total.value / 100)));

/* ---------------- 加载 ---------------- */

/**
 * 请求序号：连点标签会同时飞好几个请求，回来顺序不定。
 * 只认最后一次发出去的那个，否则界面会「点了 A 却显示 B 的结果」。
 */
let seq = 0;

/**
 * 翻页 / 换筛选后回到页首。
 *
 * 滚动容器是外层的 `.view`（整页滚，不只是卡片区）：一页 100 张卡片，用户翻到
 * 一半点「下一页」，不回去就会停在新一页的中间，还以为漏了几十条。
 */
function scrollTop() {
  const scroller = root.value?.closest(".view");
  scroller?.scrollTo({ top: 0, behavior: "smooth" });
}

async function load(nextPage = page.value) {
  if (!configured.value) return;
  const mine = ++seq;
  loading.value = true;
  error.value = null;
  try {
    const res = await api.workshopBrowse({
      page: nextPage,
      sort: sort.value,
      search: applied.value,
      tags: tags.value,
      matchAll: matchAll.value,
      filetype: filetype.value,
    });
    if (mine !== seq) return;
    total.value = res.total;
    items.value = res.items;
    page.value = res.page;
    scrollTop();
  } catch (err) {
    if (mine !== seq) return;
    error.value = toMessage(err);
  } finally {
    if (mine === seq) loading.value = false;
  }
}

onMounted(() => {
  void load(1);
});

// 换排序 / 换类型 / 换匹配方式都是「重新从第一页开始」
watch([sort, filetype, matchAll], () => {
  void load(1);
});
watch(
  tags,
  () => {
    void load(1);
  },
  { deep: true },
);

function submitSearch() {
  applied.value = keyword.value.trim();
  void load(1);
}

function clearSearch() {
  keyword.value = "";
  applied.value = "";
  void load(1);
}

function toggleTag(tag: string) {
  const index = tags.value.indexOf(tag);
  if (index >= 0) tags.value.splice(index, 1);
  else tags.value.push(tag);
}

function goPage(next: number) {
  const clamped = Math.min(Math.max(1, next), totalPages.value);
  if (clamped === page.value) return;
  void load(clamped);
}

/* ---------------- 展示 ---------------- */

/** 标签走项目的统一翻译表；翻不出来的原样显示 */
function tagLabel(tag: string) {
  return translateTags([tag], tagLang.value)[0] ?? tag;
}

/** 订阅数太长了：12.3 万比 123456 好读，卡片上也没空间 */
function shortNum(value: number) {
  if (value >= 100_000_000) return `${(value / 100_000_000).toFixed(1)} 亿`;
  if (value >= 10_000) return `${(value / 10_000).toFixed(1)} 万`;
  return String(value);
}

function coverStyle(item: BrowseItem) {
  return { "--hue": String(hueOf(item.title)) };
}

function markBroken(id: string) {
  if (!brokenCovers.value.includes(id)) brokenCovers.value.push(id);
}

function isBroken(id: string) {
  return brokenCovers.value.includes(id);
}

/* ---------------- 下载 ---------------- */

async function download(item: BrowseItem) {
  if (!targetLibrary.value) return;
  addingId.value = item.id;
  try {
    const result = await add({
      workshopId: item.id,
      libraryId: targetLibrary.value.id,
      title: item.title,
      thumb: item.previewUrl,
    });
    if (result) {
      toast.success(
        result.created
          ? `已加入下载队列：${item.title}`
          : `已经在队列里了：${item.title}`,
      );
    }
  } finally {
    addingId.value = null;
  }
}
</script>

<template>
  <div ref="root" class="browse">
    <!-- 筛选 -->
    <div class="filters card">
      <div class="row">
        <div class="search-box">
          <Icon name="search" :size="15" />
          <input
            v-model="keyword"
            class="search-input"
            placeholder="搜索工坊标题或简介，回车确认"
            @keydown.enter.prevent="submitSearch"
          />
          <button v-if="keyword" class="clear" title="清除" @click="clearSearch">
            <Icon name="x" :size="13" />
          </button>
        </div>
        <button class="btn btn-primary" :disabled="loading" @click="submitSearch">搜索</button>
      </div>

      <div class="row">
        <label class="field">
          <span>排序</span>
          <select v-model="sort" class="select">
            <option v-for="option in SORTS" :key="option.key" :value="option.key">
              {{ option.label }}
            </option>
          </select>
        </label>
        <label class="field">
          <span>类型</span>
          <select v-model.number="filetype" class="select">
            <option :value="0">物品</option>
            <option :value="1">合集</option>
          </select>
        </label>
        <label v-if="modLibraries.length" class="field">
          <span>下载到</span>
          <select v-model="targetLib" class="select">
            <option v-for="lib in modLibraries" :key="lib.id" :value="lib.id">
              {{ lib.name }}
            </option>
          </select>
        </label>
        <button class="btn btn-ghost btn-sm refresh" :disabled="loading" @click="load(page)">
          <Icon name="refresh" :size="14" />
          刷新
        </button>
      </div>
    </div>

    <!-- 标签快筛 -->
    <div class="tags">
      <button
        v-for="tag in QUICK_TAGS"
        :key="tag"
        class="tag-chip"
        :class="{ on: tags.includes(tag) }"
        :title="tag"
        @click="toggleTag(tag)"
      >
        {{ tagLabel(tag) }}
      </button>
      <label v-if="tags.length > 1" class="match-all">
        <input v-model="matchAll" type="checkbox" />
        全部命中
      </label>
      <button v-if="tags.length" class="tag-chip reset" @click="tags = []">清空标签</button>
    </div>

    <!-- 没配任何通道 -->
    <div v-if="!configured" class="state card gate">
      <Icon name="workshop" :size="22" />
      <div class="gate-body">
        <h3>还读不到工坊列表</h3>
        <p>
          现在是「直连 Steam」，需要上面填一个 Steam Web API Key；或者在设置里点
          「改回内置中转」——内置中转把 key 放在服务端，不用自己申请，列表还有 5 分钟边缘缓存。
        </p>
        <button class="btn btn-sm" @click="emit('goto-settings')">去设置</button>
      </div>
    </div>

    <!-- 出错 -->
    <div v-else-if="error" class="state card error">
      <Icon name="alert" :size="18" />
      <div class="gate-body">
        <p>{{ error }}</p>
        <button class="btn btn-sm" @click="load(page)">重试</button>
      </div>
    </div>

    <template v-else>
      <div class="summary">
        <span v-if="loading" class="faint">正在加载…</span>
        <span v-else class="faint">
          共 <b>{{ total.toLocaleString() }}</b> 个{{ filetype === 1 ? "合集" : "物品" }} · 第
          {{ page }} / {{ totalPages }} 页
        </span>
      </div>

      <!-- 首屏骨架：有内容时不清空，只压低透明度，避免翻页闪烁 -->
      <div v-if="loading && !items.length" class="grid">
        <div v-for="index in 8" :key="index" class="tile card">
          <div class="cover skeleton" />
          <div class="tile-body">
            <div class="skeleton line" style="width: 82%" />
            <div class="skeleton line" style="width: 54%" />
          </div>
        </div>
      </div>

      <div v-else-if="!items.length" class="state card">
        <Icon name="search" :size="18" />
        <p>
          没有匹配的内容{{ applied ? `：「${applied}」` : "" }}。换个关键词，或者清掉标签试试。
        </p>
      </div>

      <div v-else class="grid" :class="{ dim: loading }">
        <!-- 整张卡片可点：只看封面和标题能点的话，用户点在空白处会以为坏了。
             「下载」那颗按钮必须 stop：不拦的话点一下既入队又去解析，白跑一趟 -->
        <article
          v-for="item in items"
          :key="item.id"
          class="tile card"
          :title="`查看 #${item.id} 的详情`"
          @click="emit('resolve', item.id)"
        >
          <button class="cover-btn" @click.stop="emit('resolve', item.id)">
            <img
              v-if="item.previewUrl && !isBroken(item.id)"
              class="cover"
              :src="item.previewUrl"
              alt=""
              loading="lazy"
              @error="markBroken(item.id)"
            />
            <div v-else class="cover cover-fallback" :style="coverStyle(item)">
              {{ item.title.slice(0, 1) }}
            </div>
            <span v-if="item.isCollection" class="badge">合集</span>
            <span v-if="ownedIds.has(item.id)" class="badge owned">已入库</span>
          </button>

          <div class="tile-body">
            <h3 class="title" :title="item.title">
              {{ item.title }}
            </h3>
            <div class="meta">
              <span title="订阅数">
                <Icon name="download" :size="12" />
                {{ shortNum(item.subscriptions) }}
              </span>
              <span v-if="item.fileSize">· {{ formatBytes(item.fileSize) }}</span>
              <span title="最后更新">· {{ formatRelative(item.timeUpdated * 1000) }}</span>
            </div>
            <div class="tags-row">
              <span v-for="tag in item.tags.slice(0, 3)" :key="tag" class="chip">
                {{ tagLabel(tag) }}
              </span>
            </div>
            <div class="actions" @click.stop>
              <button
                v-if="item.isCollection"
                class="btn btn-sm"
                @click="emit('resolve', item.id)"
              >
                <Icon name="layers" :size="13" />
                查看合集
              </button>
              <button
                v-else-if="!targetLibrary"
                class="btn btn-sm"
                title="下载需要一个 MOD 库，游戏目录不能当库用"
                @click="emit('create-library')"
              >
                <Icon name="plus" :size="13" />
                先建 MOD 库
              </button>
              <button
                v-else
                class="btn btn-sm btn-primary"
                :disabled="addingId === item.id || starting"
                @click="download(item)"
              >
                <Icon name="download" :size="13" />
                {{ ownedIds.has(item.id) ? "重新下载" : "下载" }}
              </button>
            </div>
          </div>
        </article>
      </div>

      <div v-if="totalPages > 1" class="pager">
        <button class="btn btn-sm" :disabled="page <= 1 || loading" @click="goPage(page - 1)">
          <Icon name="chevronLeft" :size="14" />
          上一页
        </button>
        <span class="faint">{{ page }} / {{ totalPages }}</span>
        <button
          class="btn btn-sm"
          :disabled="page >= totalPages || loading"
          @click="goPage(page + 1)"
        >
          下一页
          <Icon name="chevronRight" :size="14" />
        </button>
      </div>
    </template>
  </div>
</template>

<style scoped>
.browse {
  display: flex;
  flex-direction: column;
  gap: 12px;
  /* 内容按自然高度撑开，由外层 .view 负责滚动 */
  flex: 0 0 auto;
}

/* ---------- 筛选条 ---------- */

.filters {
  padding: 12px 14px;
  display: flex;
  flex-direction: column;
  gap: 10px;
}

.row {
  display: flex;
  gap: 10px;
  align-items: center;
  flex-wrap: wrap;
}

.search-box {
  position: relative;
  flex: 1;
  min-width: 220px;
  display: flex;
  align-items: center;
  gap: 8px;
  height: 34px;
  padding: 0 10px;
  border: 1px solid var(--border);
  border-radius: var(--radius-sm);
  background: var(--input-bg);
  color: var(--text-3);
  transition: border-color 0.15s, box-shadow 0.15s;
}

.search-box:focus-within {
  border-color: var(--accent-line);
  box-shadow: 0 0 0 3px var(--accent-ring);
}

.search-input {
  flex: 1;
  min-width: 0;
  height: 100%;
  border: none;
  outline: none;
  background: none;
  color: var(--text);
  font-size: 13.5px;
}

.clear {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  width: 18px;
  height: 18px;
  border: none;
  border-radius: 50%;
  background: var(--fill);
  color: var(--text-2);
  cursor: pointer;
}

.clear:hover {
  background: var(--panel-3);
  color: var(--text);
}

.field {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  font-size: 12.5px;
  color: var(--text-2);
}

.select {
  height: 32px;
  padding: 0 8px;
  border-radius: var(--radius-sm);
  border: 1px solid var(--border);
  background: var(--panel-2);
  color: var(--text);
  font-size: 13px;
  outline: none;
}

.select:focus {
  border-color: var(--accent-line);
}

.refresh {
  margin-left: auto;
}

/* ---------- 标签快筛 ---------- */

.tags {
  display: flex;
  flex-wrap: wrap;
  gap: 6px;
  align-items: center;
}

.tag-chip {
  height: 26px;
  padding: 0 10px;
  border-radius: 999px;
  border: 1px solid var(--border);
  background: var(--panel);
  color: var(--text-2);
  font-size: 12px;
  cursor: pointer;
  transition: background 0.15s, border-color 0.15s, color 0.15s;
}

.tag-chip:hover {
  background: var(--panel-2);
  color: var(--text);
}

.tag-chip.on {
  background: var(--accent-soft);
  border-color: var(--accent-line);
  color: var(--accent-text);
  font-weight: 500;
}

.tag-chip.reset {
  border-style: dashed;
  color: var(--text-3);
}

.match-all {
  display: inline-flex;
  align-items: center;
  gap: 5px;
  font-size: 12px;
  color: var(--text-2);
  cursor: pointer;
}

/* ---------- 状态块 ---------- */

.summary {
  font-size: 12.5px;
  padding: 0 2px;
}

.summary b {
  color: var(--text);
  font-weight: 600;
}

.state {
  display: flex;
  align-items: flex-start;
  gap: 12px;
  padding: 18px;
  color: var(--text-2);
  font-size: 13px;
}

.state p {
  margin: 0 0 10px;
  line-height: 1.6;
}

.state.error {
  border-color: var(--danger-line);
  background: var(--danger-soft);
  color: var(--danger-text);
}

.gate {
  border-style: dashed;
}

.gate-body h3 {
  margin: 0 0 6px;
  font-size: 14.5px;
  color: var(--text);
}

/* ---------- 卡片网格 ---------- */

.grid {
  display: grid;
  grid-template-columns: repeat(auto-fill, minmax(212px, 1fr));
  gap: 12px;
  transition: opacity 0.15s;
}

.grid.dim {
  opacity: 0.5;
  pointer-events: none;
}

.tile {
  display: flex;
  flex-direction: column;
  overflow: hidden;
  /* 整张卡片可点（跳解析页看详情），所以整块都要给手型 */
  cursor: pointer;
  transition: border-color 0.15s, transform 0.15s, box-shadow 0.15s;
}

.tile:hover {
  border-color: var(--border-strong);
  transform: translateY(-1px);
  box-shadow: var(--shadow-sm, 0 4px 12px rgba(20, 24, 33, 0.06));
}

.cover-btn {
  position: relative;
  display: block;
  width: 100%;
  padding: 0;
  border: none;
  background: var(--panel-3);
  cursor: pointer;
}

.cover {
  display: block;
  width: 100%;
  aspect-ratio: 16 / 9;
  object-fit: cover;
}

.cover-fallback {
  display: flex;
  align-items: center;
  justify-content: center;
  font-size: 30px;
  font-weight: 700;
  color: #fff;
  background: linear-gradient(
    140deg,
    hsl(var(--hue, 10) 68% 52%),
    hsl(calc(var(--hue, 10) + 26) 58% 36%)
  );
}

.badge {
  position: absolute;
  left: 8px;
  top: 8px;
  padding: 1px 7px;
  border-radius: 999px;
  font-size: 11px;
  background: rgba(0, 0, 0, 0.62);
  color: #fff;
  letter-spacing: 0.2px;
}

.badge.owned {
  left: auto;
  right: 8px;
  background: var(--ok);
}

.tile-body {
  padding: 10px 11px 11px;
  display: flex;
  flex-direction: column;
  gap: 7px;
  flex: 1;
}

.title {
  margin: 0;
  font-size: 13.5px;
  line-height: 1.35;
  color: var(--text);
  cursor: pointer;
  display: -webkit-box;
  -webkit-line-clamp: 2;
  -webkit-box-orient: vertical;
  overflow: hidden;
  min-height: 36px;
}

.title:hover {
  color: var(--accent-text);
}

.meta {
  display: flex;
  align-items: center;
  gap: 5px;
  flex-wrap: wrap;
  font-size: 11.5px;
  color: var(--text-3);
}

.meta span {
  display: inline-flex;
  align-items: center;
  gap: 3px;
}

.tags-row {
  display: flex;
  flex-wrap: wrap;
  gap: 4px;
  min-height: 22px;
}

.actions {
  margin-top: auto;
  display: flex;
  gap: 6px;
}

/* ---------- 分页 ---------- */

.pager {
  display: flex;
  align-items: center;
  justify-content: center;
  gap: 12px;
  padding: 6px 0 2px;
  font-size: 12.5px;
}

/* ---------- 骨架 ---------- */

.skeleton.line {
  height: 10px;
  border-radius: 4px;
}
</style>
