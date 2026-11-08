<script setup lang="ts">
import { computed, ref, watch } from "vue";
import { api, toMessage } from "@/api";
import Icon from "@/components/Icon.vue";
import { useDownloads } from "@/composables/useDownloads";
import { useLibrary } from "@/composables/useLibrary";
import { useToast } from "@/composables/useToast";
import { translateTags } from "@/tags";
import type { WorkshopCollection, WorkshopItem } from "@/types";
import { formatBytes, formatDate } from "@/utils";

const emit = defineEmits<{ (e: "goto", view: "library" | "settings" | "downloads"): void }>();

const toast = useToast();
const { libraries, activeId, downloadThreads, refresh, tagLang } = useLibrary();
const { tasks, add, starting } = useDownloads();

const input = ref("");
const item = ref<WorkshopItem | null>(null);
/** 解析到合集时放在这里，和 item 互斥 */
const collection = ref<WorkshopCollection | null>(null);
/** 合集里勾中的物品 id（默认全选，库里已有的不勾） */
const picked = ref<string[]>([]);
/** 加载失败的封面 id：Steam 的缩略图偶尔给 404，别留一个空洞 */
const brokenCovers = ref<string[]>([]);

function markBroken(id: string) {
  if (!brokenCovers.value.includes(id)) brokenCovers.value.push(id);
}
const bulkAdding = ref(false);
const loading = ref(false);
const error = ref<string | null>(null);
const targetLib = ref<string | null>(activeId.value);
const history = ref<WorkshopItem[]>([]);

/**
 * 作者展示文案：昵称要另外访问 steamcommunity.com 才能拿到，
 * 那条链路在国内常不通。拿不到时至少把 SteamID 亮出来（可定位到人），
 * 不要笼统地写「未知」——那等于什么都没说。
 */
function authorLabel(w: WorkshopItem): string {
  if (w.authorName) return w.authorName;
  if (w.authorSteamId) return `SteamID …${w.authorSteamId.slice(-6)}`;
  return "未知作者";
}

function authorHint(w: WorkshopItem): string {
  if (w.authorName) return `SteamID ${w.authorSteamId}`;
  if (w.authorSteamId) {
    return `昵称未取到（需要能访问 steamcommunity.com，可在「设置 → 网络代理」配置代理）。SteamID：${w.authorSteamId}`;
  }
  return "Steam 没有返回作者信息";
}

// 库是异步加载的，首次进这个页面时 activeId 还是 null，
// 所以在库列表到位后把目标库补上（同时兜底处理库被移除的情况）。
watch(
  () => [libraries.value.length, activeId.value] as const,
  () => {
    const ids = libraries.value.map((l) => l.id);
    if (!targetLib.value || !ids.includes(targetLib.value)) {
      targetLib.value = activeId.value ?? ids[0] ?? null;
    }
  },
  { immediate: true },
);

const targetLibrary = computed(
  () => libraries.value.find((l) => l.id === targetLib.value) ?? null,
);

const ACTIVE = ["queued", "resolving", "downloading", "copying"];
/** 当前物品在下载队列里的那条任务 */
const task = computed(
  () => tasks.value.find((t) => t.workshopId === item.value?.id) ?? null,
);
const isActive = computed(() => !!task.value && ACTIVE.includes(task.value.status));
const statusLabel = computed(() => {
  const t = task.value;
  if (!t) return "";
  if (t.status === "queued") return "排队中";
  if (t.status === "resolving") return "解析直链…";
  if (t.status === "downloading") return "下载中";
  if (t.status === "copying") return "写入库目录…";
  if (t.status === "done") return "已完成";
  if (t.status === "error") return "下载失败";
  return "已取消";
});
const percent = computed(() => {
  const t = task.value;
  if (!t) return null;
  if (t.status === "done") return 100;
  return t.percent > 0 ? Math.min(100, t.percent) : null;
});
const speedText = computed(() => {
  const speed = task.value?.speed ?? 0;
  return speed > 0 ? `${formatBytes(speed)}/s` : "";
});

const tags = computed(() => translateTags(item.value?.tags ?? [], tagLang.value));

/** 工坊网页的 tag 分组标题没有中文版（`Game Content` / `Game Modes` 恒为英文） */
const TAG_GROUP_ZH: Record<string, string> = {
  "Game Content": "游戏内容",
  "Game Modes": "游戏模式",
};

/** 访客 / 收藏这类数字动辄六七位，不分组根本数不清 */
function formatCount(n: number | null | undefined): string {
  return (n ?? 0).toLocaleString("zh-CN");
}

/**
 * 合集右栏的标签分组：优先用网页抓到的分组（「内容 / 模式」这层归类接口没有），
 * 抓不到就退回接口的扁平 tags，至少别让这一块空着。
 */
const collectionTagGroups = computed(() => {
  const c = collection.value;
  if (!c) return [];
  if (c.tagGroups.length) {
    return c.tagGroups.map((g) => ({
      label: TAG_GROUP_ZH[g.label] ?? g.label,
      tags: translateTags(g.tags, tagLang.value),
    }));
  }
  const flat = translateTags(c.tags, tagLang.value);
  return flat.length ? [{ label: "标签", tags: flat }] : [];
});

/** 合集右栏有没有东西可画（网页没抓到 + 接口也没数据时整块不出现） */
const hasCollectionStats = computed(() => {
  const c = collection.value;
  if (!c) return false;
  return (
    c.rating !== null ||
    c.views > 0 ||
    c.favorited > 0 ||
    c.lifetimeFavorited > 0 ||
    c.timeCreated > 0 ||
    collectionTagGroups.value.length > 0
  );
});

/** 星级：1–5 的整数，实心星画到 rating，其余画空心 */
function stars(rating: number | null): boolean[] {
  const filled = Math.max(0, Math.min(5, Math.round(rating ?? 0)));
  return Array.from({ length: 5 }, (_, i) => i < filled);
}

/** 「全部字段」：把接口返回的每个键摊开成 键/值 两列。 */
const rawEntries = computed(() => {
  const raw = item.value?.raw;
  if (!raw || typeof raw !== "object") return [];
  return Object.entries(raw).map(([key, value]) => ({
    key,
    value: valueToText(value),
  }));
});

function valueToText(value: unknown): string {
  if (value === null) return "null";
  if (typeof value === "string") return value;
  if (typeof value === "number" || typeof value === "boolean") return String(value);
  try {
    const text = JSON.stringify(value);
    return text.length > 280 ? `${text.slice(0, 280)}…` : text;
  } catch {
    return String(value);
  }
}


/** 封面走的是 Steam 的 CDN，被墙/超时时别留一个破图图标 */
const previewBroken = ref(false);
watch(
  () => item.value?.previewUrl,
  () => {
    previewBroken.value = false;
  },
);

const samples = [
  { url: "https://steamcommunity.com/sharedfiles/filedetails/?id=3830961032", label: "id=3830961032" },
  { url: "https://steamcommunity.com/sharedfiles/filedetails/?id=2927231410", label: "id=2927231410" },
  { url: "https://steamcommunity.com/sharedfiles/filedetails/?id=141632373", label: "id=141632373" },
  { url: "https://steamcommunity.com/workshop/filedetails/?id=2927240371", label: "合集 id=2927240371" },
];

async function resolve(text?: string) {
  const value = (text ?? input.value).trim();
  if (!value || loading.value) return;
  input.value = value;
  loading.value = true;
  error.value = null;
  item.value = null;
  collection.value = null;
  picked.value = [];
  brokenCovers.value = [];
  try {
    const found = await api.workshopResolve(value);
    if (found.kind === "collection") {
      collection.value = found;
      // 默认勾上新东西：库里已有的不必再下一遍（行尾仍会写明「已有 xxx.vpk」）
      picked.value = found.items.filter((it) => !it.localState).map((it) => it.id);
    } else {
      item.value = found;
      history.value = [found, ...history.value.filter((h) => h.id !== found.id)].slice(0, 6);
    }
    if (!targetLib.value) targetLib.value = activeId.value;
  } catch (err) {
    error.value = toMessage(err);
  } finally {
    loading.value = false;
  }
}

/** 加入下载队列：真正的下载在后台队列里跑，这里只管入队和跳转 */
async function enqueue() {
  const target = item.value;
  if (!target || isActive.value || starting.value) return;
  if (!targetLib.value) {
    toast.error("请先创建一个 MOD 库");
    return;
  }
  const added = await add({
    workshopId: target.id,
    libraryId: targetLib.value,
    title: target.title,
    thumb: target.previewUrl,
  });
  if (added) {
    // 详情页里的「已在库中」提示刷新一下（下载完成后列表也会自己刷）
    setTimeout(() => void refresh(targetLib.value ?? undefined), 1200);
  }
}

/* ---------------- 合集 ---------------- */

const collectionSize = computed(() =>
  (collection.value?.items ?? []).reduce((sum, it) => sum + it.fileSize, 0),
);

const pickedItems = computed(() =>
  (collection.value?.items ?? []).filter((it) => picked.value.includes(it.id)),
);

/** 合集里某一项当前在队列 / 库里的状态；长句放进 title，行里只留短标签 */
function itemState(it: WorkshopItem): { text: string; hint: string } {
  const t = tasks.value.find((x) => x.workshopId === it.id);
  if (t) {
    if (t.status === "done") return { text: "已下载", hint: `已写入「${t.libraryName}」` };
    if (ACTIVE.includes(t.status)) return { text: "队列中", hint: "在「下载」页里排队" };
    if (t.status === "error") return { text: "上次失败", hint: t.error ?? "下载失败" };
  }
  if (it.localState) return { text: "已在库中", hint: it.localState };
  return { text: "", hint: "" };
}

function toggleAll() {
  const all = collection.value?.items ?? [];
  picked.value = picked.value.length === all.length ? [] : all.map((it) => it.id);
}

/** 合集入队：逐条调 download_add，最后只弹一条汇总——十几条 toast 会糊满屏幕 */
async function enqueueCollection() {
  const targets = pickedItems.value;
  if (!targets.length || bulkAdding.value) return;
  if (!targetLib.value) {
    toast.error("请先创建一个 MOD 库");
    return;
  }
  bulkAdding.value = true;
  let ok = 0;
  let dup = 0;
  let failed = 0;
  try {
    for (const it of targets) {
      const res = await add(
        { workshopId: it.id, libraryId: targetLib.value, title: it.title, thumb: it.previewUrl },
        { silent: true },
      );
      if (!res) failed += 1;
      else if (res.created) ok += 1;
      else dup += 1;
    }
  } finally {
    bulkAdding.value = false;
  }
  const notes = [
    ok ? `已加入 ${ok} 个下载任务` : "",
    dup ? `${dup} 个已在队列中` : "",
    failed ? `${failed} 个失败` : "",
  ].filter(Boolean);
  if (ok || dup) {
    toast.success(notes.join("，"));
    setTimeout(() => void refresh(targetLib.value ?? undefined), 1200);
  } else {
    toast.error("一个都没加入，具体原因见「下载」页的失败记录");
  }
}

function openInSteam(id: string) {
  void api
    .openUrl(`https://steamcommunity.com/sharedfiles/filedetails/?id=${id}`)
    .catch((err) => toast.error(toMessage(err)));
}
</script>

<template>
  <section class="view">
    <header class="head">
      <div>
        <h1>工坊</h1>
        <p class="sub">粘贴 Steam 创意工坊链接，加入下载队列并直接落到 MOD 库</p>
      </div>
      <div class="target">
        <span class="target-label">下载到</span>
        <select v-model="targetLib" class="select" :disabled="!libraries.length">
          <option v-if="!libraries.length" :value="null" disabled>还没有库</option>
          <option v-for="lib in libraries" :key="lib.id" :value="lib.id">
            {{ lib.name }}{{ lib.kind === "game" ? "（游戏库）" : "" }}
          </option>
        </select>
      </div>
    </header>

    <!-- 链接输入 -->
    <div class="search card">
      <div class="search-row">
        <span class="search-icon"><Icon name="store" :size="16" /></span>
        <input
          v-model="input"
          class="search-input"
          type="text"
          placeholder="粘贴工坊链接，或直接输入物品 id"
          spellcheck="false"
          @keyup.enter="resolve()"
        />
        <button class="btn btn-primary btn-sm" :disabled="loading || !input.trim()" @click="resolve()">
          <Icon :name="loading ? 'refresh' : 'search'" :size="14" :class="{ spin: loading }" />
          {{ loading ? "解析中…" : "解析" }}
        </button>
      </div>
      <div class="samples">
        <span class="faint">试试：</span>
        <button v-for="s in samples" :key="s.url" class="sample" @click="resolve(s.url)">
          {{ s.label }}
        </button>
      </div>
    </div>

    <div v-if="error" class="alert error">
      <Icon name="alert" :size="15" />
      <span class="alert-text">{{ error }}</span>
      <button class="link" @click="emit('goto', 'settings')">配置代理</button>
    </div>

    <!-- 解析结果：让卡片吃满内容宽度 -->
    <article v-if="item" class="item card">
      <div class="thumb">
        <div class="thumb-frame">
          <img
            v-if="item.previewUrl && !previewBroken"
            :src="item.previewUrl"
            :alt="item.title"
            @error="previewBroken = true"
          />
          <div v-else class="thumb-fallback"><Icon name="store" :size="42" /></div>
          <span class="badge">WORKSHOP</span>
        </div>
      </div>

      <div class="item-body">
        <div class="item-head">
          <h2 class="title">{{ item.title }}</h2>
          <span class="id mono">#{{ item.id }}</span>
        </div>

        <div class="chips">
          <span class="chip author" :title="authorHint(item)">
            <Icon name="user" :size="11" />{{ authorLabel(item) }}
          </span>
          <span class="chip"><Icon name="box" :size="11" />{{ formatBytes(item.fileSize) }}</span>
          <span v-if="item.filename" class="chip mono">{{ item.filename }}</span>
          <span class="chip"><Icon name="clock" :size="11" />{{ formatDate(item.timeUpdated) }} 更新</span>
          <span class="chip">{{ formatCount(item.subscriptions) }} 订阅</span>
          <span class="chip">{{ formatCount(item.views) }} 访客</span>
          <span class="chip">{{ formatCount(item.favorited) }} 收藏</span>
          <span v-if="item.rating !== null" class="chip rating" :title="`${item.rating} / 5 星`">
            <span class="stars"><span v-for="(on, i) in stars(item.rating)" :key="i" :class="{ on }">★</span></span>
            {{ item.ratingCount !== null ? `${formatCount(item.ratingCount)} 个评价` : "已评级" }}
          </span>
          <span v-if="item.banned" class="chip danger"><Icon name="alert" :size="11" />已被封禁</span>
        </div>

        <div v-if="tags.length" class="tags">
          <span v-for="tag in tags" :key="tag" class="tag">{{ tag }}</span>
        </div>

        <p class="desc">{{ item.description || "作者没有填写简介。" }}</p>

        <div v-if="item.cnTitle || item.cnDescription" class="cn-box">
          <div class="cn-head">
            <Icon name="external" :size="13" />
            <span>工坊中文（来自 steamcommunity.com 网页）</span>
            <span class="cn-badge">中文</span>
          </div>
          <h3 v-if="item.cnTitle" class="cn-title">{{ item.cnTitle }}</h3>
          <p class="cn-desc">{{ item.cnDescription }}</p>
        </div>

        <div v-if="item.localState" class="local">
          <Icon name="info" :size="14" />
          <span>{{ item.localState }}</span>
        </div>

        <!-- 队列状态 -->
        <div v-if="task" class="queue-box" :class="task.status">
          <div class="queue-head">
            <span class="queue-phase">
              <Icon
                :name="task.status === 'error' ? 'alert' : task.status === 'done' ? 'check' : 'download'"
                :size="13"
              />
              {{ statusLabel }}
            </span>
            <span class="queue-nums">
              <template v-if="task.bytesTotal">
                {{ formatBytes(task.bytesDone) }} / {{ formatBytes(task.bytesTotal) }}
              </template>
              <template v-if="speedText"> · {{ speedText }}</template>
              <template v-if="percent !== null"> · {{ Math.round(percent) }}%</template>
            </span>
          </div>
          <div class="track" :class="{ indeterminate: percent === null && isActive }">
            <div class="track-fill" :style="percent !== null ? { width: `${percent}%` } : undefined" />
          </div>
          <p v-if="task.error" class="queue-error">{{ task.error }}</p>
          <p v-if="task.status === 'done'" class="queue-done">
            已写入「{{ task.libraryName }}」{{ task.files.length ? `：${task.files.join("、")}` : "" }}
          </p>
        </div>

        <div class="item-actions">
          <button
            class="btn btn-primary btn-sm"
            :disabled="isActive || starting"
            @click="enqueue()"
          >
            <Icon name="download" :size="15" />
            {{ isActive ? "已加入队列…" : starting ? "加入中…" : "下载到库" }}
          </button>
          <button v-if="task" class="btn btn-ghost btn-sm" @click="emit('goto', 'downloads')">
            <Icon name="download" :size="14" /> 打开下载页
          </button>
          <button class="btn btn-ghost btn-sm" @click="openInSteam(item.id)">
            <Icon name="external" :size="14" /> 在 Steam 打开
          </button>
          <span class="faint hint">目标：{{ targetLibrary?.name ?? "未选择库" }}</span>
        </div>

        <p class="tip">
          <Icon name="info" :size="13" />
          走 Steam CDN 直链下载（免登录、不需要 SteamCMD），默认 {{ downloadThreads }}
          线程并发；任务会进「下载」页排队，关掉这个页面也继续下。
        </p>

        <!-- 全部字段：接口返回的每个键都摊开 -->
        <details class="all-fields">
          <summary>
            <Icon name="list" :size="13" />
            全部字段（API 返回 {{ rawEntries.length }} 项）
          </summary>
          <div class="field-grid">
            <div v-for="row in rawEntries" :key="row.key" class="field-row">
              <span class="field-key mono">{{ row.key }}</span>
              <span class="field-val">{{ row.value }}</span>
            </div>
          </div>
        </details>
      </div>
    </article>

    <!-- 合集：本身不是文件，列子项、勾选后批量入队 -->
    <article v-else-if="collection" class="collection card">
      <div class="col-head">
        <div class="col-cover-lg">
          <img
            v-if="collection.previewUrl && !brokenCovers.includes(collection.id)"
            :src="collection.previewUrl"
            :alt="collection.title"
            @error="markBroken(collection.id)"
          />
          <div v-else class="thumb-fallback"><Icon name="layers" :size="30" /></div>
          <span class="badge">合集</span>
        </div>
        <div class="col-meta">
          <div class="item-head">
            <h2 class="title">{{ collection.title }}</h2>
            <span class="id mono">#{{ collection.id }}</span>
          </div>
          <div class="chips">
            <span class="chip"><Icon name="layers" :size="11" />{{ collection.items.length }} 个物品</span>
            <span class="chip"><Icon name="box" :size="11" />共 {{ formatBytes(collectionSize) }}</span>
            <span class="chip">目标：{{ targetLibrary?.name ?? "未选择库" }}</span>
          </div>
          <p v-if="collection.description" class="desc">{{ collection.description }}</p>
        </div>

        <!-- 右栏：和工坊页右侧一致（评分 / 访客 / 收藏 / 分类 / 时间） -->
        <aside v-if="hasCollectionStats" class="col-stats">
          <div v-if="collection.rating !== null" class="stat-block stat-rating">
            <span class="stars" :title="`${collection.rating} / 5 星`">
              <span v-for="(on, i) in stars(collection.rating)" :key="i" :class="{ on }">★</span>
            </span>
            <span class="rating-count">
              {{ collection.ratingCount !== null ? `${formatCount(collection.ratingCount)} 个评价` : "已评级" }}
            </span>
          </div>

          <div
            v-if="collection.views || collection.favorited || collection.lifetimeFavorited"
            class="stat-block"
          >
            <div v-if="collection.views" class="stat-row">
              <span class="stat-num">{{ formatCount(collection.views) }}</span>
              <span class="stat-label">不重复访客数</span>
            </div>
            <div v-if="collection.favorited" class="stat-row">
              <span class="stat-num">{{ formatCount(collection.favorited) }}</span>
              <span class="stat-label">当前收藏人数</span>
            </div>
            <div v-if="collection.lifetimeFavorited" class="stat-row">
              <span class="stat-num">{{ formatCount(collection.lifetimeFavorited) }}</span>
              <span class="stat-label">不重复收藏总计</span>
            </div>
          </div>

          <div v-if="collectionTagGroups.length" class="stat-block">
            <div v-for="g in collectionTagGroups" :key="g.label" class="stat-tag">
              <span class="stat-tag-label">{{ g.label }}：</span>
              <span class="stat-tag-val">{{ g.tags.join("、") }}</span>
            </div>
          </div>

          <div v-if="collection.timeCreated || collection.timeUpdated" class="stat-block">
            <div v-if="collection.timeCreated" class="stat-row stat-row-date">
              <span class="stat-label">发表于</span>
              <span class="stat-date">{{ formatDate(collection.timeCreated) }}</span>
            </div>
            <div v-if="collection.timeUpdated" class="stat-row stat-row-date">
              <span class="stat-label">更新日期</span>
              <span class="stat-date">{{ formatDate(collection.timeUpdated) }}</span>
            </div>
          </div>

          <p
            v-if="collection.rating === null && !collection.tagGroups.length"
            class="stat-hint"
          >
            评分 / 标签分组来自工坊网页，本次没抓到（检查「设置 → 网络代理」）
          </p>
        </aside>
      </div>

      <div class="col-list">
        <label
          v-for="it in collection.items"
          :key="it.id"
          class="col-row"
          :class="{ picked: picked.includes(it.id) }"
        >
          <input v-model="picked" type="checkbox" :value="it.id" />
          <img
            v-if="it.previewUrl && !brokenCovers.includes(it.id)"
            class="col-cover"
            :src="it.previewUrl"
            :alt="it.title"
            @error="markBroken(it.id)"
          />
          <span v-else class="col-cover fallback"><Icon name="box" :size="14" /></span>
          <span class="col-name">{{ it.title }}</span>
          <span class="col-state" :title="itemState(it).hint">{{ itemState(it).text }}</span>
          <span class="col-size mono">{{ formatBytes(it.fileSize) }}</span>
        </label>
      </div>

      <div class="col-actions">
        <button
          class="btn btn-primary btn-sm"
          :disabled="bulkAdding || !picked.length"
          @click="enqueueCollection()"
        >
          <Icon name="download" :size="15" />
          {{ bulkAdding ? "加入中…" : `下载选中 ${picked.length} 个` }}
        </button>
        <button class="btn btn-ghost btn-sm" @click="toggleAll()">
          {{ picked.length === collection.items.length ? "取消全选" : "全选" }}
        </button>
        <button class="btn btn-ghost btn-sm" @click="openInSteam(collection.id)">
          <Icon name="external" :size="14" /> 在 Steam 打开
        </button>
        <span class="faint hint">合集自己不是文件，只会把里面的物品逐个加进队列</span>
      </div>
    </article>

    <!-- 空状态 / 历史 -->
    <div v-if="!item && !collection && !loading" class="empty">
      <span class="empty-mark"><Icon name="store" :size="26" /></span>
      <p>粘贴一个工坊链接开始</p>
      <span class="faint">支持 sharedfiles / workshop / steam:// 以及纯物品 id</span>
    </div>

    <section v-if="history.length" class="history">
      <div class="block-head"><h3>本次打开过的物品</h3></div>
      <div class="history-list">
        <button
          v-for="h in history"
          :key="h.id"
          class="history-item"
          :class="{ active: item?.id === h.id }"
          @click="item = h"
        >
          <span class="history-thumb">
            <img v-if="h.previewUrl" :src="h.previewUrl" :alt="h.title" />
            <Icon v-else name="store" :size="16" />
          </span>
          <span class="history-text">
            <strong>{{ h.title }}</strong>
            <i>{{ formatBytes(h.fileSize) }} · #{{ h.id }}</i>
          </span>
        </button>
      </div>
    </section>
  </section>
</template>

<style scoped>
.view {
  height: 100%;
  overflow-y: auto;
  padding: 22px 26px 30px;
}

.head {
  display: flex;
  align-items: flex-start;
  justify-content: space-between;
  gap: 16px;
  margin-bottom: 16px;
}

.head h1 {
  font-size: 21px;
  font-weight: 650;
  letter-spacing: 0.4px;
}

.sub {
  margin-top: 3px;
  font-size: 12px;
  color: var(--text-3);
}

.target {
  display: flex;
  align-items: center;
  gap: 8px;
}

.target-label {
  font-size: 11.5px;
  color: var(--text-3);
}

.select {
  height: 30px;
  padding: 0 8px;
  border-radius: 7px;
  background: var(--input-bg);
  border: 1px solid var(--border);
  color: var(--text);
  font-size: 12px;
  max-width: 220px;
}

/* ---------- 搜索框 ---------- */

.search {
  padding: 12px 14px;
  margin-bottom: 14px;
}

.search-row {
  display: flex;
  align-items: center;
  gap: 9px;
}

.search-icon {
  color: var(--text-3);
  display: grid;
  place-items: center;
}

.search-input {
  flex: 1;
  min-width: 0;
  height: 32px;
  border: none;
  background: transparent;
  color: var(--text);
  font-size: 13px;
}

.search-input:focus {
  outline: none;
}

.search-input::placeholder {
  color: var(--text-3);
}

.samples {
  display: flex;
  align-items: center;
  gap: 8px;
  margin-top: 8px;
  padding-top: 8px;
  border-top: 1px dashed var(--border);
}

.sample {
  font-size: 11px;
  color: var(--text-2);
  padding: 2px 7px;
  border-radius: 5px;
  background: var(--fill);
  border: 1px solid var(--border);
}

.sample:hover {
  color: var(--accent-text);
  border-color: var(--accent-line);
}

/* ---------- 结果卡片 ---------- */

.item {
  display: grid;
  grid-template-columns: minmax(220px, 320px) minmax(0, 1fr);
  gap: 0;
  overflow: hidden;
  padding: 0;
  margin-bottom: 16px;
  align-items: stretch;
}

/* 工坊封面是方图（Steam 的网格也是按方形裁的），按 1:1 显示才对得上。
   注意别把 aspect-ratio 直接挂在 grid item 上：它会被拉伸到行高，
   然后按 1:1 反推出一个比轨道更宽的宽度，把右边的文字盖住。 */
.thumb {
  display: grid;
  place-items: center;
  background: var(--thumb-bg);
  border-right: 1px solid var(--border);
  overflow: hidden;
}

.thumb-frame {
  position: relative;
  width: 100%;
  aspect-ratio: 1 / 1;
  overflow: hidden;
}

.thumb img {
  position: absolute;
  inset: 0;
  width: 100%;
  height: 100%;
  object-fit: cover;
  display: block;
}

.thumb-fallback {
  position: absolute;
  inset: 0;
  display: grid;
  place-items: center;
  color: var(--thumb-mark);
  background: linear-gradient(150deg, var(--thumb-bg), var(--panel-3));
}

.badge {
  position: absolute;
  top: 10px;
  left: 10px;
  font-size: 9.5px;
  letter-spacing: 0.9px;
  padding: 2px 7px;
  border-radius: 5px;
  color: var(--img-badge-info-text);
  background: var(--img-badge-info-bg);
  border: 1px solid var(--img-badge-info-border);
  backdrop-filter: blur(6px);
}

.item-body {
  padding: 16px 20px 18px;
  min-width: 0;
  display: flex;
  flex-direction: column;
}

.item-head {
  display: flex;
  align-items: baseline;
  justify-content: space-between;
  gap: 10px;
}

.title {
  font-size: 18px;
  font-weight: 650;
  line-height: 1.35;
  word-break: break-word;
}

.id {
  flex: 0 0 auto;
  font-size: 11px;
  color: var(--text-3);
}

.chips {
  display: flex;
  flex-wrap: wrap;
  gap: 6px;
  margin-top: 10px;
}

.chip {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  font-size: 11px;
  color: var(--text-2);
  padding: 2px 7px;
  border-radius: 5px;
  background: var(--fill-soft);
  border: 1px solid var(--border);
}

.chip.author {
  color: var(--text);
  font-weight: 500;
}

.chip.danger {
  color: var(--danger-text);
  background: var(--danger-soft);
  border-color: var(--danger-line);
}

.tags {
  display: flex;
  flex-wrap: wrap;
  gap: 5px;
  margin-top: 8px;
}

.tag {
  font-size: 10.5px;
  color: var(--text-3);
  padding: 1px 6px;
  border-radius: 4px;
  background: var(--fill);
}

.desc {
  margin-top: 12px;
  font-size: 12px;
  line-height: 1.75;
  color: var(--text-2);
  white-space: pre-wrap;
  max-height: 190px;
  overflow-y: auto;
}

.local {
  display: flex;
  align-items: flex-start;
  gap: 7px;
  margin-top: 11px;
  padding: 8px 10px;
  border-radius: 8px;
  background: var(--ok-soft);
  border: 1px solid var(--ok-line);
  color: var(--ok-text);
  font-size: 11.5px;
  line-height: 1.5;
}

/* ---------- 工坊中文 / 全部字段 ---------- */
.cn-box {
  margin-top: 12px;
  padding: 10px 12px;
  border-radius: 10px;
  border: 1px solid var(--accent-line);
  background: var(--accent-soft);
}

.cn-head {
  display: flex;
  align-items: center;
  gap: 6px;
  font-size: 11px;
  color: var(--text-dim);
  margin-bottom: 6px;
}

.cn-badge {
  margin-left: auto;
  padding: 0 7px;
  border-radius: 999px;
  background: var(--accent);
  color: var(--accent-text);
  font-size: 10px;
  font-weight: 600;
}

.cn-title {
  margin: 0 0 4px;
  font-size: 13px;
  font-weight: 600;
  color: var(--text);
}

.cn-desc {
  margin: 0;
  font-size: 12px;
  line-height: 1.7;
  color: var(--text-2);
  white-space: pre-wrap;
  max-height: 180px;
  overflow-y: auto;
}

.all-fields {
  margin-top: 14px;
  border: 1px solid var(--border);
  border-radius: 10px;
  background: var(--bg-elev, var(--panel));
  overflow: hidden;
}

.all-fields > summary {
  list-style: none;
  cursor: pointer;
  padding: 9px 12px;
  font-size: 12px;
  font-weight: 600;
  color: var(--text);
  display: flex;
  align-items: center;
  gap: 6px;
  user-select: none;
}

.all-fields > summary::-webkit-details-marker {
  display: none;
}

.field-grid {
  border-top: 1px solid var(--border);
  max-height: 360px;
  overflow-y: auto;
}

.field-row {
  display: grid;
  grid-template-columns: 200px 1fr;
  gap: 10px;
  padding: 6px 12px;
  border-bottom: 1px solid var(--border);
  font-size: 11.5px;
  align-items: start;
}

.field-row:last-child {
  border-bottom: none;
}

.field-key {
  color: var(--text-dim);
  word-break: break-all;
}

.field-val {
  color: var(--text);
  word-break: break-all;
  white-space: pre-wrap;
}

/* ---------- 队列进度 ---------- */

.queue-box {
  margin-top: 12px;
  padding: 9px 11px;
  border-radius: 8px;
  background: var(--fill-soft);
  border: 1px solid var(--border);
}

.queue-box.done {
  border-color: var(--ok-line);
  background: var(--ok-soft);
}

.queue-box.error {
  border-color: var(--danger-line);
  background: var(--danger-soft);
}

.queue-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 10px;
  font-size: 11.5px;
  color: var(--text-2);
  margin-bottom: 7px;
}

.queue-phase {
  display: inline-flex;
  align-items: center;
  gap: 5px;
  font-weight: 500;
}

.queue-box.done .queue-phase {
  color: var(--ok-text);
}

.queue-box.error .queue-phase {
  color: var(--danger-text);
}

.queue-nums {
  font-variant-numeric: tabular-nums;
  color: var(--text-3);
  font-size: 11px;
}

.track {
  height: 4px;
  border-radius: 999px;
  background: var(--fill);
  overflow: hidden;
}

.track-fill {
  height: 100%;
  border-radius: 999px;
  background: var(--accent-grad);
  transition: width 0.25s ease;
}

.track.indeterminate .track-fill {
  width: 38%;
  animation: slide 1.1s ease-in-out infinite;
}

@keyframes slide {
  0% {
    transform: translateX(-100%);
  }
  100% {
    transform: translateX(320%);
  }
}

.queue-error,
.queue-done {
  margin-top: 7px;
  font-size: 11px;
  line-height: 1.5;
}

.queue-error {
  color: var(--danger-text);
}

.queue-done {
  color: var(--ok-text);
}

.item-actions {
  display: flex;
  align-items: center;
  gap: 8px;
  margin-top: 14px;
  flex-wrap: wrap;
}

.hint {
  font-size: 11px;
}

.tip {
  display: flex;
  gap: 6px;
  margin-top: auto;
  padding-top: 10px;
  font-size: 11px;
  color: var(--text-3);
  line-height: 1.6;
}

/* ---------- 空状态 / 历史 ---------- */

.empty {
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  gap: 6px;
  /* 撑开剩余高度再居中，避免搜索框下面挂一大片空白 */
  /* 不用 vh：界面字号缩放（zoom）后 vh 会跟着放大，容易把空状态撑出滚动条 */
  min-height: 320px;
  padding: 40px 0;
  color: var(--text-2);
}

.empty-mark {
  width: 58px;
  height: 58px;
  border-radius: 15px;
  display: grid;
  place-items: center;
  color: var(--text-3);
  background: var(--fill-soft);
  border: 1px solid var(--border);
  margin-bottom: 4px;
}

.empty p {
  font-size: 13px;
  font-weight: 500;
}

.history {
  margin-top: 8px;
}

.block-head {
  margin-bottom: 9px;
}

.block-head h3 {
  font-size: 13px;
  font-weight: 600;
}

.history-list {
  display: grid;
  grid-template-columns: repeat(auto-fill, minmax(240px, 1fr));
  gap: 8px;
}

.history-item {
  display: flex;
  align-items: center;
  gap: 9px;
  padding: 8px 10px;
  border-radius: 9px;
  background: var(--panel);
  border: 1px solid var(--border);
  text-align: left;
  transition: border-color 0.15s, background 0.15s;
}

.history-item:hover {
  border-color: var(--accent-line);
}

.history-item.active {
  border-color: var(--accent-line);
  background: var(--accent-soft);
}

.history-thumb {
  width: 36px;
  height: 36px;
  border-radius: 6px;
  overflow: hidden;
  display: grid;
  place-items: center;
  background: var(--fill);
  color: var(--text-3);
  flex: 0 0 auto;
}

.history-thumb img {
  width: 100%;
  height: 100%;
  object-fit: cover;
}

.history-text {
  display: flex;
  flex-direction: column;
  gap: 2px;
  min-width: 0;
}

.history-text strong {
  font-size: 12px;
  font-weight: 600;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.history-text i {
  font-style: normal;
  font-size: 10.5px;
  color: var(--text-3);
}

.alert {
  display: flex;
  align-items: flex-start;
  gap: 8px;
  padding: 10px 12px;
  border-radius: 9px;
  margin-bottom: 14px;
  font-size: 12px;
  line-height: 1.55;
}

.alert-text {
  flex: 1;
  min-width: 0;
}

.alert.error .link {
  flex: 0 0 auto;
  color: var(--danger-text);
  text-decoration: underline;
}

.alert.error {
  background: var(--danger-soft);
  border: 1px solid var(--danger-line);
  color: var(--danger-text);
}

/* ---------- 合集 ---------- */

.collection {
  padding: 16px 20px 18px;
  margin-bottom: 16px;
  display: flex;
  flex-direction: column;
  gap: 14px;
}

.col-head {
  display: flex;
  align-items: flex-start;
  gap: 16px;
}

.col-cover-lg {
  position: relative;
  flex: 0 0 auto;
  width: 132px;
  aspect-ratio: 1 / 1;
  border-radius: 10px;
  overflow: hidden;
  background: var(--thumb-bg);
  border: 1px solid var(--border);
}

.col-cover-lg img {
  width: 100%;
  height: 100%;
  object-fit: cover;
  display: block;
}

.col-meta {
  flex: 1 1 auto;
  min-width: 0;
}

/* ---------- 合集右栏统计（对齐工坊页右侧那一条） ---------- */

.col-stats {
  flex: 0 0 216px;
  align-self: stretch;
  display: flex;
  flex-direction: column;
  gap: 10px;
  padding: 12px 14px;
  border: 1px solid var(--border);
  border-radius: 10px;
  background: var(--panel-2);
  font-size: 11.5px;
}

.stat-block {
  display: flex;
  flex-direction: column;
  gap: 5px;
}

/* 块与块之间来一条细线，最后一块不留尾巴 */
.stat-block + .stat-block {
  padding-top: 10px;
  border-top: 1px solid var(--line-soft);
}

.stat-rating {
  flex-direction: row;
  align-items: center;
  gap: 8px;
}

/* ★ 是文本不是图标：工坊的星级本来就是整颗实心 */
.stars {
  display: inline-flex;
  gap: 1px;
  font-size: 13px;
  line-height: 1;
  color: var(--border-strong);
}

.stars .on {
  color: var(--warn);
}

.rating-count {
  color: var(--text-3);
}

.stat-row {
  display: flex;
  align-items: baseline;
  gap: 8px;
}

.stat-num {
  flex: 0 0 auto;
  min-width: 54px;
  font-weight: 600;
  font-size: 12px;
  color: var(--text);
  font-variant-numeric: tabular-nums;
}

.stat-label {
  color: var(--text-3);
}

.stat-row-date {
  justify-content: space-between;
}

.stat-date {
  color: var(--text-2);
  font-variant-numeric: tabular-nums;
}

.stat-tag {
  display: flex;
  gap: 4px;
  line-height: 1.5;
}

.stat-tag-label {
  flex: 0 0 auto;
  color: var(--text-3);
}

.stat-tag-val {
  color: var(--text-2);
  word-break: break-word;
}

.stat-hint {
  margin: 0;
  color: var(--text-3);
  line-height: 1.5;
}

/* 物品卡片里的星级 chip */
.chip.rating {
  gap: 5px;
}

.col-list {
  display: flex;
  flex-direction: column;
  border: 1px solid var(--border);
  border-radius: 10px;
  overflow: hidden;
}

.col-row {
  display: flex;
  align-items: center;
  gap: 10px;
  min-width: 0;
  padding: 8px 12px;
  cursor: pointer;
  border-bottom: 1px solid var(--border);
}

.col-row:last-child {
  border-bottom: none;
}

.col-row:hover {
  background: var(--fill-soft);
}

.col-row.picked {
  background: var(--accent-soft);
}

.col-row input[type="checkbox"] {
  flex: 0 0 auto;
  accent-color: var(--accent);
  cursor: pointer;
}

.col-cover {
  flex: 0 0 auto;
  width: 36px;
  height: 36px;
  border-radius: 6px;
  object-fit: cover;
  border: 1px solid var(--border);
  background: var(--thumb-bg);
}

.col-cover.fallback {
  display: grid;
  place-items: center;
  color: var(--thumb-mark);
}

.col-name {
  flex: 1 1 auto;
  min-width: 0;
  font-size: 12.5px;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.col-state {
  flex: 0 0 auto;
  font-size: 11px;
  color: var(--ok-text);
}

.col-size {
  flex: 0 0 auto;
  min-width: 66px;
  text-align: right;
  font-size: 11px;
  color: var(--text-3);
}

.col-actions {
  display: flex;
  align-items: center;
  gap: 10px;
  flex-wrap: wrap;
}

.spin {
  animation: spin 1s linear infinite;
}

@media (max-width: 1080px) {
  .item {
    grid-template-columns: 1fr;
  }

  .thumb {
    border-right: none;
    border-bottom: 1px solid var(--border);
  }

  .thumb-frame {
    aspect-ratio: 16 / 9;
  }

  .col-cover-lg {
    width: 96px;
  }

  /* 窄窗口：统计栏从右栏落到下面整行，别把标题挤成一条竖线 */
  .col-head {
    flex-wrap: wrap;
  }

  .col-stats {
    flex: 1 1 100%;
  }
}
</style>
