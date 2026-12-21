<script setup lang="ts">
/**
 * 首页右侧那张 Steam 卡片。
 *
 * 上半截是**本机登录状态**（后端读注册表 + `loginusers.vdf` + 本地头像缓存，不需要网络）；
 * 下半截是**正在玩 L4D2 的好友**：配了 Web API Key 就带 Key 查，没配 Key 由后端直接读
 * 本机 Steam 客户端组件（`steam_local`），不用申请 Key；两路都没取到才出错误和「去设置」入口。
 *
 * 好友行右侧的标签显示**所在服务器人数/最大人数**：后端拿到服务器地址后，卡片按地址排队
 * 调已有的 `server_detail`（A2S_INFO）查人数，带 45 秒缓存、最多两路并发。点好友行弹出
 * 悬浮窗显示服务器详情（名称 / 地图 / 人数 / 延迟 / VAC / 模式难度），不再在行内展开。
 *
 * 顶部「订阅管理」按钮打开已订阅 MOD 管理弹窗；订阅列表与订阅操作只能走 Steam Web API，
 * 没配自带 Key 时点击只弹提示并引导去设置。
 *
 * 轮询一分钟一次，但只有首页真的看得见时才发请求（其它视图是 `v-show`，根节点没布局）。
 */
import { computed, nextTick, onBeforeUnmount, onMounted, reactive, ref } from "vue";
import { api, toMessage } from "@/api";
import { ask } from "@/composables/useConfirm";
import type { ServerDetail, SteamPlayingFriend, SteamPresence } from "@/types";
import { formatRelative } from "@/utils";
import Icon from "./Icon.vue";
import SteamSubscriptionsDialog from "./SteamSubscriptionsDialog.vue";

const emit = defineEmits<{ (e: "goto-settings"): void }>();

/** 好友在线状态变得没那么快，一分钟一刷足够，也不会把接口打到限流 */
const POLL_MS = 60_000;
/** 服务器人数缓存 45 秒：比轮询短一点，每次刷新都能拿到新人数，又不会点一下打一次 */
const SERVER_TTL_MS = 45_000;
/** 刚查失败的地址 15 秒内不自动重查，留给「重新查询」按钮 */
const SERVER_ERR_BACKOFF_MS = 15_000;
/** 同时最多两路 A2S 查询，好友多时别一次全砸出去 */
const MAX_SERVER_QUERIES = 2;
/** 悬浮窗宽度（实际以渲染后的 offsetWidth 为准） */
const POPOVER_WIDTH = 288;

const root = ref<HTMLElement | null>(null);
const presence = ref<SteamPresence | null>(null);
const loading = ref(false);
/** 整条命令失败（比如权限或命令本身异常）时的提示；好友查询失败走 `presence.error` */
const loadError = ref("");

let timer: number | null = null;
let seq = 0;

async function load() {
  if (loading.value) return;
  loading.value = true;
  const ticket = ++seq;
  try {
    const next = await api.steamPresence();
    if (ticket !== seq) return;
    presence.value = next;
    loadError.value = "";
    // 好友下线了就把悬浮窗收掉，别留一个指向不存在行的浮层
    if (openId.value && !next.friends.some((f) => f.steamid === openId.value)) {
      closePopover();
    } else if (openId.value) {
      void nextTick(positionPopover);
    }
    queueFriendServers(next.friends);
  } catch (err) {
    if (ticket === seq) loadError.value = toMessage(err);
  } finally {
    if (ticket === seq) loading.value = false;
  }
}

/* ---------------- 好友所在服务器 ---------------- */

type ServerState =
  | { status: "loading"; at: number }
  | { status: "ok"; detail: ServerDetail; at: number }
  | { status: "error"; message: string; at: number };

/** 按 `ip:端口` 缓存服务器查询状态；同一地址多个好友共一份 */
const servers = reactive<Record<string, ServerState>>({});
const inflight = new Set<string>();
const queue: { addr: string; quiet: boolean }[] = [];
let running = 0;

/** 排队查一个地址；新鲜且成功的缓存直接复用（`force` 是手动「重新查询」） */
function requestServer(addr: string, opts: { force?: boolean; quiet?: boolean } = {}) {
  const quiet = !!opts.quiet;
  const queued = queue.find((q) => q.addr === addr);
  if (queued) {
    // 手动重新查询：把排队中的静默刷新升级成可见的加载态
    if (!quiet) queued.quiet = false;
    return;
  }
  if (inflight.has(addr)) return;
  const state = servers[addr];
  const fresh = state && state.status === "ok" && Date.now() - state.at < SERVER_TTL_MS;
  if (fresh && !opts.force) return;
  if (
    state &&
    state.status === "error" &&
    !opts.force &&
    Date.now() - state.at < SERVER_ERR_BACKOFF_MS
  ) {
    return;
  }
  queue.push({ addr, quiet });
  pumpServers();
}

function pumpServers() {
  while (running < MAX_SERVER_QUERIES && queue.length) {
    const job = queue.shift()!;
    if (inflight.has(job.addr)) continue;
    running++;
    void runServerQuery(job.addr, job.quiet).finally(() => {
      running--;
      pumpServers();
    });
  }
}

async function runServerQuery(addr: string, quiet: boolean) {
  inflight.add(addr);
  const prev = servers[addr];
  if (!quiet || !prev || prev.status !== "ok") {
    servers[addr] = { status: "loading", at: Date.now() };
  }
  try {
    const detail = await api.serverDetail(addr);
    servers[addr] = { status: "ok", detail, at: Date.now() };
  } catch (err) {
    const message = toMessage(err);
    // 静默刷新失败时保留上一份能用的数据
    if (!(quiet && prev && prev.status === "ok")) {
      servers[addr] = { status: "error", message, at: Date.now() };
    }
  } finally {
    inflight.delete(addr);
    // 悬浮窗正开着这一行：数据到了要重新量高度、重新定位
    if (openId.value && activeFriend.value?.serverIp === addr) {
      void nextTick(positionPopover);
    }
  }
}

function queueFriendServers(friends: SteamPlayingFriend[]) {
  const seen = new Set<string>();
  for (const friend of friends) {
    const addr = friend.serverIp;
    if (!addr || seen.has(addr)) continue;
    seen.add(addr);
    requestServer(addr, { quiet: true });
  }
}

interface ServerTag {
  /** `人数/最大人数`；查不到时是 `—`，查询中是 `…` */
  text: string;
  tone: "ok" | "warn" | "muted";
  title: string;
}

function serverTag(friend: SteamPlayingFriend): ServerTag {
  if (!friend.serverIp) {
    return { text: "—", tone: "muted", title: "好友未公开所在服务器地址" };
  }
  const state = servers[friend.serverIp];
  if (!state || state.status === "loading") {
    return { text: "…", tone: "muted", title: "正在查询所在服务器人数…" };
  }
  if (state.status === "error") {
    return { text: "—", tone: "muted", title: `查不到服务器人数：${state.message}` };
  }
  const players = Math.max(0, state.detail.info.players);
  const max = Math.max(0, state.detail.info.maxPlayers);
  return {
    text: max > 0 ? `${players}/${max}` : `${players}`,
    tone: max > 0 && players >= max ? "warn" : "ok",
    title: max > 0 ? `所在服务器人数 ${players}/${max}` : `所在服务器人数 ${players}`,
  };
}

function okDetail(friend: SteamPlayingFriend): ServerDetail | null {
  const state = friend.serverIp ? servers[friend.serverIp] : undefined;
  return state && state.status === "ok" ? state.detail : null;
}

function serverError(friend: SteamPlayingFriend): string | null {
  const state = friend.serverIp ? servers[friend.serverIp] : undefined;
  return state && state.status === "error" ? state.message : null;
}

function serverLoading(friend: SteamPlayingFriend): boolean {
  if (!friend.serverIp) return false;
  const state = servers[friend.serverIp];
  return !state || state.status === "loading";
}

/** 从 cvar 里取一条（模式 / 难度），没有就是 null */
function ruleOf(friend: SteamPlayingFriend, key: string): string | null {
  const detail = okDetail(friend);
  const hit = detail?.rules.find((r) => r.key.toLowerCase() === key);
  return hit && hit.value ? hit.value : null;
}

function initial(name?: string | null): string {
  const first = (name ?? "").trim().charAt(0);
  return first ? first.toUpperCase() : "?";
}

/* ---------------- 好友服务器悬浮窗 ---------------- */

const openId = ref<string | null>(null);
const anchorEl = ref<HTMLElement | null>(null);
const popRef = ref<HTMLElement | null>(null);
/** 先放在屏幕外，渲染完量到尺寸再定位，避免闪一下左上角 */
const popStyle = ref<Record<string, string>>({ left: "-9999px", top: "-9999px" });

const activeFriend = computed(
  () => presence.value?.friends.find((f) => f.steamid === openId.value) ?? null,
);

function toggleFriend(friend: SteamPlayingFriend, ev: MouseEvent) {
  if (openId.value === friend.steamid) {
    closePopover();
    return;
  }
  openId.value = friend.steamid;
  anchorEl.value = ev.currentTarget as HTMLElement;
  popStyle.value = { left: "-9999px", top: "-9999px" };
  if (friend.serverIp) requestServer(friend.serverIp, { quiet: true });
  void nextTick(positionPopover);
}

function closePopover() {
  openId.value = null;
  anchorEl.value = null;
}

function reloadServer(addr: string | null) {
  if (!addr) return;
  requestServer(addr, { force: true });
  void nextTick(positionPopover);
}

/** 悬浮窗贴在好友行左侧（卡片在最右边，往左展开不挡列表）；左边放不下就改到行下方 */
function positionPopover() {
  const anchor = anchorEl.value;
  if (!openId.value || !anchor || !anchor.isConnected) return;
  const rect = anchor.getBoundingClientRect();
  if (rect.bottom < 0 || rect.top > window.innerHeight) {
    closePopover();
    return;
  }
  const el = popRef.value;
  const vw = window.innerWidth;
  const vh = window.innerHeight;
  const width = el?.offsetWidth || POPOVER_WIDTH;
  const height = el?.offsetHeight || 170;
  const margin = 8;
  let left = rect.left - width - 10;
  let below = false;
  if (left < margin) {
    below = true;
    left = Math.min(Math.max(margin, rect.right - width), Math.max(margin, vw - width - margin));
  }
  let top = below ? rect.bottom + 6 : rect.top + rect.height / 2 - height / 2;
  top = Math.min(Math.max(margin, top), Math.max(margin, vh - height - margin));
  popStyle.value = { left: `${Math.round(left)}px`, top: `${Math.round(top)}px` };
}

function onDocPointerDown(e: PointerEvent) {
  if (!openId.value) return;
  const target = e.target as Node | null;
  if (!target) return;
  if (popRef.value?.contains(target)) return;
  // 点在好友行上交给 click 自己切换，避免 pointerdown 关掉、click 又打开
  if (anchorEl.value?.contains(target)) return;
  closePopover();
}

function onDocKeydown(e: KeyboardEvent) {
  if (e.key === "Escape" && openId.value) closePopover();
}

function onViewportChange() {
  if (openId.value) positionPopover();
}

/* ---------------- 订阅管理弹窗 ---------------- */

const subsOpen = ref(false);

async function openSubs() {
  if (!presence.value?.loggedIn) return;
  closePopover();
  if (!presence.value.apiReady) {
    const go = await ask({
      title: "管理订阅需要 Steam API Key",
      message:
        "订阅列表、订阅与取消订阅只能通过 Steam Web API 操作：本机 Steam 客户端不开放工坊订阅接口。",
      detail:
        "请到「设置 → 访问模式」选择自带 Key 并填入 Steam Web API Key，再回来管理订阅。",
      confirmText: "去设置",
      cancelText: "取消",
    });
    if (go) emit("goto-settings");
    return;
  }
  subsOpen.value = true;
}

const updatedLabel = computed(() =>
  presence.value ? `更新于${formatRelative(presence.value.updatedAt)}` : "",
);

function poll() {
  // 常驻视图（v-show）：不在首页时根节点没有布局，别白打 Steam 接口
  if (document.hidden || !root.value || root.value.offsetParent === null) return;
  void load();
}

onMounted(() => {
  void load();
  timer = window.setInterval(poll, POLL_MS);
  document.addEventListener("pointerdown", onDocPointerDown, true);
  document.addEventListener("keydown", onDocKeydown);
  document.addEventListener("scroll", onViewportChange, true);
  window.addEventListener("resize", onViewportChange);
});

onBeforeUnmount(() => {
  if (timer !== null) {
    window.clearInterval(timer);
    timer = null;
  }
  document.removeEventListener("pointerdown", onDocPointerDown, true);
  document.removeEventListener("keydown", onDocKeydown);
  document.removeEventListener("scroll", onViewportChange, true);
  window.removeEventListener("resize", onViewportChange);
});
</script>

<template>
  <aside ref="root" class="steam-card card">
    <div class="sp-head">
      <span class="sp-title"><Icon name="steamid" :size="15" /> Steam</span>
      <div class="sp-actions">
        <button
          v-if="presence?.loggedIn"
          class="sp-manage"
          :class="{ locked: presence && !presence.apiReady }"
          :title="
            presence && !presence.apiReady
              ? '管理已订阅的 L4D2 MOD（需要 Steam API Key）'
              : '管理已订阅的 L4D2 MOD'
          "
          @click="openSubs()"
        >
          <Icon name="workshop" :size="12" />
          <span>订阅管理</span>
        </button>
        <button
          class="sp-refresh"
          :disabled="loading"
          title="刷新 Steam 状态"
          aria-label="刷新 Steam 状态"
          @click="load()"
        >
          <Icon name="refresh" :size="13" :class="{ spin: loading }" />
        </button>
      </div>
    </div>

    <p v-if="!presence && !loadError" class="sp-note">正在读取 Steam 状态…</p>
    <p v-else-if="loadError" class="sp-err" :title="loadError">{{ loadError }}</p>

    <template v-else-if="presence">
      <!-- 未运行 / 未登录 -->
      <template v-if="!presence.running">
        <div class="sp-state"><span class="sp-dot" />Steam 未运行</div>
        <p class="sp-note">启动并登录 Steam 后，这里会列出正在玩 L4D2 的好友。</p>
      </template>
      <template v-else-if="!presence.loggedIn">
        <div class="sp-state"><span class="sp-dot" />Steam 未登录</div>
        <p class="sp-note">Steam 正在运行，但还没有登录账号。</p>
      </template>

      <!-- 已登录 -->
      <template v-else>
        <div class="sp-user">
          <img
            v-if="presence.account?.avatar"
            class="sp-ava lg"
            :src="presence.account.avatar"
            alt=""
          />
          <span v-else class="sp-ava lg ph">{{ initial(presence.account?.persona) }}</span>
          <div class="sp-user-text">
            <strong :title="presence.account?.steamid">{{ presence.account?.persona }}</strong>
            <span><i class="sp-dot on" />已登录 Steam</span>
          </div>
        </div>

        <div class="sp-sub">
          <span>正在玩 L4D2 的好友</span>
          <span v-if="!presence.error" class="sp-count">
            {{ presence.friends.length }}
          </span>
        </div>

        <p v-if="presence.error" class="sp-err" :title="presence.error">
          {{ presence.error }}
          <button v-if="!presence.apiReady" class="sp-link" @click="emit('goto-settings')">
            去设置
          </button>
        </p>
        <p v-else-if="!presence.friends.length" class="sp-note">暂无好友在玩 L4D2。</p>

        <ul v-else class="sp-list">
          <li
            v-for="f in presence.friends"
            :key="f.steamid"
            class="sp-item"
            :class="{ open: openId === f.steamid }"
          >
            <button
              class="sp-friend"
              :aria-expanded="openId === f.steamid"
              :title="f.serverIp ? `查看 ${f.name} 所在服务器` : `${f.name} 未公开所在服务器地址`"
              @click="toggleFriend(f, $event)"
            >
              <img v-if="f.avatar" class="sp-ava" :src="f.avatar" alt="" />
              <span v-else class="sp-ava ph">{{ initial(f.name) }}</span>
              <span class="sp-fname">{{ f.name }}</span>
              <span class="sp-tag" :class="serverTag(f).tone" :title="serverTag(f).title">
                {{ serverTag(f).text }}
              </span>
            </button>
          </li>
        </ul>

        <p class="sp-foot">{{ updatedLabel }}</p>
      </template>
    </template>
  </aside>

  <!-- 好友所在服务器：悬浮窗（挂在 body 下，不受卡片 overflow 裁剪） -->
  <Teleport to="body">
    <div
      v-if="activeFriend"
      ref="popRef"
      class="sp-pop"
      :style="popStyle"
      role="dialog"
      aria-label="好友所在服务器"
    >
      <div class="sp-pop-head">
        <span class="sp-pop-title" :title="`${activeFriend.name} 所在服务器`">
          <Icon name="server" :size="13" />
          <span>{{ activeFriend.name }} 所在服务器</span>
        </span>
        <button class="sp-pop-x" title="关闭" aria-label="关闭" @click="closePopover">
          <Icon name="x" :size="13" />
        </button>
      </div>

      <span v-if="!activeFriend.serverIp" class="sp-note">好友未公开所在服务器地址</span>
      <template v-else>
        <div class="sp-server-head">
          <span class="mono">{{ activeFriend.serverIp }}</span>
          <button
            class="sp-link"
            :disabled="serverLoading(activeFriend)"
            @click="reloadServer(activeFriend.serverIp)"
          >
            重新查询
          </button>
        </div>

        <div v-if="okDetail(activeFriend)" class="sp-srv">
          <strong class="sp-srv-name" :title="okDetail(activeFriend)?.info.name">
            {{ okDetail(activeFriend)?.info.name }}
          </strong>
          <div class="sp-srv-grid">
            <span><i>地图</i>{{ okDetail(activeFriend)?.info.map }}</span>
            <span>
              <i>人数</i>{{ okDetail(activeFriend)?.info.players }}/{{
                okDetail(activeFriend)?.info.maxPlayers
              }}
            </span>
            <span><i>延迟</i>{{ okDetail(activeFriend)?.info.pingMs }} ms</span>
            <span><i>VAC</i>{{ okDetail(activeFriend)?.info.vac ? "开启" : "关闭" }}</span>
          </div>
          <div
            v-if="
              ruleOf(activeFriend, 'mp_gamemode') || ruleOf(activeFriend, 'z_difficulty')
            "
            class="sp-srv-rules"
          >
            <span v-if="ruleOf(activeFriend, 'mp_gamemode')">
              模式 {{ ruleOf(activeFriend, "mp_gamemode") }}
            </span>
            <span v-if="ruleOf(activeFriend, 'z_difficulty')">
              难度 {{ ruleOf(activeFriend, "z_difficulty") }}
            </span>
          </div>
        </div>
        <p v-else-if="serverError(activeFriend)" class="sp-err" :title="serverError(activeFriend) ?? ''">
          {{ serverError(activeFriend) }}
        </p>
        <p v-else class="sp-note">正在查询服务器信息…</p>
      </template>
    </div>
  </Teleport>

  <!-- 已订阅的 L4D2 MOD 管理 -->
  <SteamSubscriptionsDialog
    v-if="subsOpen"
    :persona="presence?.account?.persona"
    @close="subsOpen = false"
  />
</template>

<style scoped>
.steam-card {
  display: flex;
  flex-direction: column;
  gap: 10px;
  padding: 14px 15px 13px;
  min-width: 0;
}

.sp-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
}

.sp-actions {
  display: flex;
  align-items: center;
  gap: 2px;
}

.sp-title {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  font-size: 10px;
  font-weight: 600;
  letter-spacing: 1.6px;
  text-transform: uppercase;
  color: var(--text-3);
}

.sp-manage {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  height: 24px;
  padding: 0 7px;
  border-radius: 6px;
  font-size: 10.5px;
  font-weight: 600;
  color: var(--text-2);
  white-space: nowrap;
  transition: background 0.15s, color 0.15s;
}

.sp-manage:hover {
  background: var(--hover);
  color: var(--text);
}

.sp-manage.locked {
  color: var(--text-3);
}

.sp-refresh {
  width: 24px;
  height: 24px;
  border-radius: 6px;
  display: grid;
  place-items: center;
  color: var(--text-3);
  transition: background 0.15s, color 0.15s;
}

.sp-refresh:hover:not(:disabled) {
  background: var(--hover);
  color: var(--text);
}

.sp-refresh:disabled {
  opacity: 0.55;
}

.sp-refresh .spin {
  animation: sp-spin 1s linear infinite;
}

@keyframes sp-spin {
  to {
    transform: rotate(360deg);
  }
}

.sp-state {
  display: flex;
  align-items: center;
  gap: 8px;
  font-size: 13.5px;
  font-weight: 600;
}

.sp-dot {
  width: 7px;
  height: 7px;
  border-radius: 50%;
  background: var(--text-3);
  flex: none;
}

.sp-dot.on {
  background: var(--ok);
  box-shadow: 0 0 0 3px var(--ok-soft);
}

.sp-note {
  font-size: 11.5px;
  line-height: 1.5;
  color: var(--text-3);
}

.sp-err {
  font-size: 11.5px;
  line-height: 1.5;
  color: var(--danger-text);
  overflow-wrap: anywhere;
}

.sp-hint {
  font-size: 11.5px;
  line-height: 1.55;
  color: var(--text-3);
}

.sp-link {
  color: var(--accent-text);
  font-size: 11.5px;
  font-weight: 600;
  cursor: pointer;
}

.sp-link:hover:not(:disabled) {
  text-decoration: underline;
}

.sp-link:disabled {
  opacity: 0.55;
  cursor: default;
}

.sp-user {
  display: flex;
  align-items: center;
  gap: 10px;
  min-width: 0;
}

.sp-user-text {
  display: flex;
  flex-direction: column;
  gap: 2px;
  min-width: 0;
}

.sp-user-text strong {
  font-size: 13.5px;
  font-weight: 650;
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}

.sp-user-text span {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  font-size: 11px;
  color: var(--text-3);
}

.sp-user-text .sp-dot {
  width: 6px;
  height: 6px;
  background: var(--ok);
  box-shadow: none;
}

.sp-ava {
  flex: none;
  width: 26px;
  height: 26px;
  border-radius: 6px;
  object-fit: cover;
  background: var(--fill);
  border: 1px solid var(--border);
}

.sp-ava.lg {
  width: 64px;
  height: 64px;
  border-radius: 14px;
}

.sp-ava.ph {
  display: grid;
  place-items: center;
  font-size: 12px;
  font-weight: 600;
  color: var(--text-2);
}

.sp-ava.ph.lg {
  font-size: 24px;
}

.sp-sub {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  padding-top: 9px;
  border-top: 1px solid var(--border);
  font-size: 11.5px;
  font-weight: 600;
  color: var(--text-2);
}

.sp-count {
  min-width: 18px;
  padding: 1px 6px;
  border-radius: 6px;
  background: var(--fill);
  color: var(--text-3);
  font-size: 10.5px;
  text-align: center;
  font-variant-numeric: tabular-nums;
}

.sp-list {
  display: flex;
  flex-direction: column;
  gap: 4px;
  margin: 0;
  padding: 0;
  list-style: none;
  /* 好友扎堆在线时别把整张卡顶得比左边两张加起来还高 */
  max-height: 300px;
  overflow-y: auto;
  overscroll-behavior: contain;
}

.sp-item {
  border-radius: 8px;
  border: 1px solid transparent;
  transition: border-color 0.15s, background 0.15s;
}

.sp-item.open {
  border-color: var(--border);
  background: var(--fill-soft);
}

.sp-friend {
  display: flex;
  align-items: center;
  gap: 8px;
  width: 100%;
  padding: 5px 6px;
  border-radius: 8px;
  text-align: left;
  transition: background 0.15s;
}

.sp-friend:hover {
  background: var(--hover);
}

.sp-fname {
  flex: 1 1 auto;
  min-width: 0;
  font-size: 12.5px;
  font-weight: 600;
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}

.sp-tag {
  flex: none;
  min-width: 38px;
  padding: 1px 6px;
  border-radius: 4px;
  font-size: 10px;
  font-weight: 600;
  letter-spacing: 0.2px;
  text-align: center;
  font-variant-numeric: tabular-nums;
  color: var(--ok-text);
  background: var(--ok-soft);
}

.sp-tag.muted {
  color: var(--text-3);
  background: var(--fill);
  font-weight: 500;
}

.sp-tag.warn {
  color: var(--warn-text);
  background: var(--warn-soft);
}

/* 悬浮窗（Teleport 到 body；scoped 属性仍会打在元素上） */
.sp-pop {
  position: fixed;
  z-index: 80;
  width: 288px;
  max-width: calc(100vw - 16px);
  display: flex;
  flex-direction: column;
  gap: 8px;
  padding: 11px 12px 12px;
  border-radius: 12px;
  border: 1px solid var(--border-strong);
  background: var(--panel);
  box-shadow: var(--shadow-lg);
  color: var(--text);
}

.sp-pop-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
}

.sp-pop-title {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  min-width: 0;
  font-size: 11.5px;
  font-weight: 600;
  color: var(--text-2);
}

.sp-pop-title span {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.sp-pop-x {
  flex: none;
  width: 22px;
  height: 22px;
  border-radius: 6px;
  display: grid;
  place-items: center;
  color: var(--text-3);
  transition: background 0.15s, color 0.15s;
}

.sp-pop-x:hover {
  background: var(--hover);
  color: var(--text);
}

.sp-server-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  font-size: 11px;
  color: var(--text-3);
}

.sp-server-head .mono {
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.sp-srv {
  display: flex;
  flex-direction: column;
  gap: 6px;
}

.sp-srv-name {
  font-size: 12.5px;
  font-weight: 600;
  color: var(--text);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.sp-srv-grid {
  display: grid;
  grid-template-columns: repeat(2, minmax(0, 1fr));
  gap: 5px 10px;
  font-size: 11.5px;
  color: var(--text-2);
}

.sp-srv-grid span {
  display: inline-flex;
  align-items: baseline;
  gap: 5px;
  min-width: 0;
}

.sp-srv-grid i {
  flex: none;
  font-style: normal;
  font-size: 10px;
  color: var(--text-3);
}

.sp-srv-rules {
  display: flex;
  flex-wrap: wrap;
  gap: 4px 10px;
  font-size: 10.5px;
  color: var(--text-3);
}

.sp-foot {
  margin-top: auto;
  padding-top: 2px;
  font-size: 10.5px;
  color: var(--text-3);
}
</style>
