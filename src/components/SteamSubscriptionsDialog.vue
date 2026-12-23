<script setup lang="ts">
/**
 * 当前 Steam 账号在 L4D2 下订阅的工坊 MOD 管理弹窗。
 *
 * 数据全部来自 Steam Web API（`IPublishedFileService`）：列表用
 * `GetUserFiles(type=mysubscriptions)`，取消订阅 / 订阅用
 * `Unsubscribe` / `Subscribe`。本机 Steam 客户端组件不提供 `ISteamUGC`，
 * 所以这个窗口只在配置了自带 Key 时可用，入口按钮会先拦一次。
 *
 * 取消订阅是写操作：先弹确认框，成功后只从本地列表里摘掉那一行（不整表重拉）；
 * 按 ID 订阅成功后重拉一次列表，把 Steam 返回的标题、封面补全。
 */
import { computed, onBeforeUnmount, onMounted, reactive, ref } from "vue";
import Icon from "./Icon.vue";
import { api, toMessage } from "@/api";
import { useConfirm } from "@/composables/useConfirm";
import { useToast } from "@/composables/useToast";
import type { SteamSubscribedMod, SteamSubscriptions } from "@/types";
import { formatBytes, formatDate, formatRelative } from "@/utils";

const props = defineProps<{ persona?: string }>();
const emit = defineEmits<{ close: [] }>();

const { state: confirmState, ask } = useConfirm();
const toast = useToast();

const data = ref<SteamSubscriptions | null>(null);
const loading = ref(false);
const error = ref("");
const keyword = ref("");
/** 正在取消订阅的那一行（同时只允许一个写操作） */
const busyId = ref<string | null>(null);
const subId = ref("");
const subscribing = ref(false);
/** 封面加载失败的条目 → 退回首字方块，别留碎图 */
const brokenCovers = reactive(new Set<string>());

const items = computed(() => data.value?.items ?? []);

const list = computed(() => {
  const q = keyword.value.trim().toLowerCase();
  if (!q) return items.value;
  return items.value.filter(
    (m) =>
      m.title.toLowerCase().includes(q) ||
      m.id.includes(q) ||
      (m.shortDescription ?? "").toLowerCase().includes(q),
  );
});

let seq = 0;
async function load() {
  if (loading.value) return;
  loading.value = true;
  const ticket = ++seq;
  try {
    const next = await api.steamSubscriptions();
    if (ticket !== seq) return;
    data.value = next;
    error.value = "";
  } catch (err) {
    if (ticket === seq) error.value = toMessage(err);
  } finally {
    if (ticket === seq) loading.value = false;
  }
}

function count(n: number): string {
  return (n || 0).toLocaleString("zh-CN");
}

/** 秒级时间戳 → 「3 天前」；0 当作未知 */
function fromSeconds(sec: number): string {
  return sec > 0 ? formatRelative(sec * 1000) : "未知";
}

function fullDate(sec: number): string {
  return sec > 0 ? formatDate(sec * 1000) : "";
}

/** 粘贴整条工坊链接也认：纯数字直接用，否则从 `?id=` 或路径里抠 */
function parseWorkshopId(raw: string): string | null {
  const text = raw.trim();
  if (/^\d{1,20}$/.test(text)) return text;
  const hit =
    text.match(/[?&]id=(\d{1,20})/) ||
    text.match(/\/filedetails\/?\?.*?[?&]id=(\d{1,20})/) ||
    text.match(/\/sharedfiles\/filedetails\/?(\d{1,20})/);
  return hit ? hit[1] : null;
}

function openWorkshop(mod: SteamSubscribedMod) {
  void api.openUrl(`https://steamcommunity.com/sharedfiles/filedetails/?id=${mod.id}`);
}

async function unsubscribe(mod: SteamSubscribedMod) {
  if (busyId.value) return;
  const ok = await ask({
    title: "取消订阅这个 MOD？",
    message: mod.title,
    detail: `工坊 ID ${mod.id}。取消后会从当前 Steam 账号的 L4D2 订阅列表里移除，游戏下次启动时不再自动下载。`,
    confirmText: "取消订阅",
    cancelText: "保留",
    danger: true,
  });
  if (!ok) return;
  busyId.value = mod.id;
  try {
    await api.steamSubscriptionSet(mod.id, false);
    if (data.value) {
      data.value = { ...data.value, items: data.value.items.filter((m) => m.id !== mod.id) };
    }
    toast.success(`已取消订阅「${mod.title}」`);
  } catch (err) {
    toast.error(toMessage(err));
  } finally {
    busyId.value = null;
  }
}

async function subscribeById() {
  if (subscribing.value) return;
  const raw = subId.value.trim();
  if (!raw) return;
  const id = parseWorkshopId(raw);
  if (!id) {
    toast.error("没认出工坊 ID：填纯数字，或直接粘贴创意工坊物品链接");
    return;
  }
  if (items.value.some((m) => m.id === id)) {
    toast.info("这个 MOD 已经在订阅列表里了");
    return;
  }
  subscribing.value = true;
  try {
    await api.steamSubscriptionSet(id, true);
    subId.value = "";
    toast.success("订阅成功，正在刷新列表…");
    await load();
  } catch (err) {
    toast.error(toMessage(err));
  } finally {
    subscribing.value = false;
  }
}

function onKeydown(e: KeyboardEvent) {
  if (e.key !== "Escape") return;
  // 确认框开着时把 ESC 让给它，别顺手把整个订阅窗口也关了
  if (confirmState.value.open) return;
  if (keyword.value) {
    keyword.value = "";
    return;
  }
  emit("close");
}

onMounted(() => {
  document.addEventListener("keydown", onKeydown);
  void load();
});
onBeforeUnmount(() => document.removeEventListener("keydown", onKeydown));
</script>

<template>
  <Teleport to="body">
    <div class="overlay" @click.self="emit('close')">
      <div class="dialog" role="dialog" aria-modal="true" aria-label="已订阅的 L4D2 MOD">
        <header class="head">
          <div class="head-title">
            <span class="head-icon"><Icon name="workshop" :size="15" /></span>
            <strong>已订阅的 L4D2 MOD</strong>
            <span class="sub">
              <span v-if="data">{{ items.length }} 项</span>
              <span v-if="data && props.persona" class="who">{{ props.persona }}</span>
            </span>
          </div>
          <div class="head-acts">
            <button
              class="icon-btn"
              title="刷新订阅列表"
              aria-label="刷新订阅列表"
              :disabled="loading"
              @click="load()"
            >
              <Icon name="refresh" :size="15" :class="{ spin: loading }" />
            </button>
            <button class="icon-btn" title="关闭" aria-label="关闭" @click="emit('close')">
              <Icon name="x" :size="16" />
            </button>
          </div>
        </header>

        <div class="toolbar">
          <div class="search-box">
            <Icon name="search" :size="14" />
            <input
              v-model="keyword"
              class="input"
              placeholder="搜索标题或工坊 ID"
              spellcheck="false"
            />
            <button v-if="keyword" class="icon-btn" title="清空搜索" @click="keyword = ''">
              <Icon name="x" :size="14" />
            </button>
          </div>
          <form class="sub-form" @submit.prevent="subscribeById">
            <input
              v-model="subId"
              class="input id-input"
              placeholder="订阅：工坊 ID 或链接"
              spellcheck="false"
              :disabled="subscribing"
            />
            <button
              class="btn btn-sm btn-primary"
              type="submit"
              :disabled="subscribing || !subId.trim()"
            >
              <Icon
                :name="subscribing ? 'refresh' : 'plus'"
                :size="13"
                :class="{ spin: subscribing }"
              />
              {{ subscribing ? "订阅中…" : "订阅" }}
            </button>
          </form>
        </div>

        <!-- 有旧数据时出错只在顶部挂一条提示，列表保留 -->
        <p v-if="error && data" class="banner-err" :title="error">
          <Icon name="alert" :size="13" />
          <span>{{ error }}</span>
        </p>

        <div v-if="loading && !data" class="empty">
          <span class="spin"><Icon name="refresh" :size="18" /></span>
          <span class="faint">正在读取订阅列表…</span>
        </div>

        <div v-else-if="error && !data" class="empty">
          <span class="empty-icon err"><Icon name="alert" :size="20" /></span>
          <strong>拿不到订阅列表</strong>
          <span class="faint">{{ error }}</span>
          <button class="btn btn-sm" @click="load()">重试</button>
        </div>

        <div v-else-if="data && !items.length" class="empty">
          <span class="empty-icon"><Icon name="workshop" :size="20" /></span>
          <strong>还没有订阅任何 L4D2 MOD</strong>
          <span class="faint">
            在上方粘贴创意工坊物品 ID 或链接即可订阅，订阅后会出现在这里。
          </span>
        </div>

        <div v-else-if="data && !list.length" class="empty">
          <span class="faint">没有匹配「{{ keyword }}」的订阅</span>
        </div>

        <ul v-else-if="data" class="rows">
          <li v-for="mod in list" :key="mod.id" class="row">
            <div class="thumb">
              <img
                v-if="mod.previewUrl && !brokenCovers.has(mod.id)"
                :src="mod.previewUrl"
                alt=""
                loading="lazy"
                @error="brokenCovers.add(mod.id)"
              />
              <span v-else class="thumb-fallback">{{ mod.title.slice(0, 1) || "?" }}</span>
            </div>

            <div class="meta">
              <span class="title" :title="mod.shortDescription || mod.title">
                {{ mod.title }}
                <span v-if="mod.banned" class="badge-banned">已封禁</span>
              </span>
              <span class="line faint">
                <span>#{{ mod.id }}</span>
                <span v-if="mod.subscriptions">· {{ count(mod.subscriptions) }} 订阅</span>
                <span v-if="mod.favorited">· {{ count(mod.favorited) }} 收藏</span>
                <span v-if="mod.fileSize">· {{ formatBytes(mod.fileSize) }}</span>
              </span>
              <span class="line faint">
                <span :title="fullDate(mod.timeUpdated)">
                  {{ fromSeconds(mod.timeUpdated) }}更新
                </span>
                <span v-if="mod.timeCreated" :title="fullDate(mod.timeCreated)">
                  · {{ fromSeconds(mod.timeCreated) }}发布
                </span>
              </span>
            </div>

            <div class="acts">
              <button
                class="icon-btn"
                title="在浏览器打开发布页"
                aria-label="在浏览器打开创意工坊页面"
                @click="openWorkshop(mod)"
              >
                <Icon name="external" :size="14" />
              </button>
              <button
                class="btn btn-ghost btn-sm danger unsub"
                :disabled="busyId === mod.id"
                :title="`取消订阅「${mod.title}」`"
                @click="unsubscribe(mod)"
              >
                {{ busyId === mod.id ? "处理中…" : "取消订阅" }}
              </button>
            </div>
          </li>
        </ul>

        <p class="foot">
          取消订阅会立即作用到当前 Steam 账号，游戏下次启动时生效。
        </p>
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
  width: min(680px, 100%);
  max-height: min(680px, 100%);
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
  min-width: 0;
}

.head-title strong {
  font-size: 14px;
  line-height: 24px;
  white-space: nowrap;
}

.head-icon {
  display: inline-grid;
  place-items: center;
  flex: none;
  width: 24px;
  height: 24px;
  border-radius: 7px;
  color: var(--accent-text);
  background: color-mix(in srgb, var(--accent) 12%, transparent);
}

.sub {
  display: inline-flex;
  align-items: center;
  gap: 5px;
  min-width: 0;
  font-size: 12px;
  line-height: 24px;
  color: var(--text-dim);
}

.sub > span {
  white-space: nowrap;
}

.sub .who {
  overflow: hidden;
  text-overflow: ellipsis;
}

.sub .who::before {
  content: "·";
  margin-right: 5px;
}

.head-acts {
  display: flex;
  align-items: center;
  gap: 4px;
  flex: none;
}

.toolbar {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 8px;
  padding: 10px 14px;
  border-bottom: 1px solid var(--border);
  background: var(--bg-soft);
}

.search-box {
  display: flex;
  align-items: center;
  gap: 7px;
  flex: 1 1 170px;
  min-width: 0;
  color: var(--text-3);
}

.search-box .input {
  flex: 1;
  min-width: 0;
  height: 28px;
  padding: 0 8px;
  font-size: 12.5px;
}

.sub-form {
  display: flex;
  align-items: center;
  gap: 6px;
  flex: 1 1 250px;
  min-width: 0;
}

.sub-form .id-input {
  flex: 1;
  min-width: 0;
  height: 28px;
  padding: 0 8px;
  font-size: 12.5px;
}

.sub-form .btn {
  flex: none;
  display: inline-flex;
  align-items: center;
  gap: 4px;
  white-space: nowrap;
}

.banner-err {
  display: flex;
  align-items: flex-start;
  gap: 6px;
  margin: 0;
  padding: 8px 16px;
  font-size: 11.5px;
  line-height: 1.5;
  color: var(--danger-text);
  background: color-mix(in srgb, var(--danger) 8%, transparent);
  overflow-wrap: anywhere;
}

.banner-err :deep(svg) {
  flex: none;
  margin-top: 1px;
}

.empty {
  display: flex;
  flex: 1;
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

.empty-icon.err {
  color: var(--danger-text);
}

.empty strong {
  font-size: 13px;
}

.empty .faint {
  max-width: 400px;
  font-size: 12px;
  line-height: 1.6;
  overflow-wrap: anywhere;
}

.rows {
  flex: 1;
  min-height: 0;
  overflow-y: auto;
  overscroll-behavior: contain;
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
  display: block;
  width: 100%;
  aspect-ratio: 16 / 9;
  object-fit: var(--fit-workshop, cover);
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

.badge-banned {
  margin-left: 4px;
  padding: 0 5px;
  border-radius: 4px;
  font-size: 9.5px;
  font-weight: 600;
  color: var(--danger-text);
  background: color-mix(in srgb, var(--danger) 12%, transparent);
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
  align-items: center;
  gap: 4px;
}

.unsub {
  white-space: nowrap;
}

.unsub:hover:not(:disabled) {
  border-color: color-mix(in srgb, var(--danger) 40%, transparent);
  background: color-mix(in srgb, var(--danger) 10%, transparent);
  color: var(--danger-text);
}

.foot {
  margin: 0;
  padding: 9px 16px 11px;
  border-top: 1px solid var(--border);
  font-size: 10.5px;
  line-height: 1.5;
  color: var(--text-3);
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

.icon-btn:hover:not(:disabled) {
  border-color: var(--border);
  background: var(--panel);
  color: var(--text);
}

.icon-btn:disabled {
  opacity: 0.55;
  cursor: default;
}

.spin {
  display: inline-flex;
  animation: subs-spin 1s linear infinite;
}

@keyframes subs-spin {
  to {
    transform: rotate(360deg);
  }
}
</style>
