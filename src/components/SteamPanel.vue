<script setup lang="ts">
/**
 * 首页右侧那张 Steam 卡片。
 *
 * 上半截是**本机登录状态**（后端读注册表 + `loginusers.vdf` + 本地头像缓存，不需要网络）；
 * 下半截是**正在玩 L4D2 的好友**：配了 Web API Key 就带 Key 查，没配 Key 由后端直接读
 * 本机 Steam 客户端组件（`steam_local`），不用申请 Key；两路都没取到才出错误和「去设置」入口。
 *
 * 点好友行展开这个人的服务器：来源给了服务器地址才有得查（对方没公开就说未公开）；
 * 地址交回已有的 `server_detail`（A2S_INFO）拿服务器名 / 地图 / 人数 / 延迟。
 *
 * 轮询一分钟一次，但只有首页真的看得见时才发请求（其它视图是 `v-show`，根节点没布局）。
 */
import { computed, onBeforeUnmount, onMounted, reactive, ref } from "vue";
import { api, toMessage } from "@/api";
import type { ServerDetail, SteamPlayingFriend, SteamPresence } from "@/types";
import { formatRelative } from "@/utils";
import Icon from "./Icon.vue";

const emit = defineEmits<{ (e: "goto-settings"): void }>();

/** 好友在线状态变得没那么快，一分钟一刷足够，也不会把接口打到限流 */
const POLL_MS = 60_000;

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
    // 好友下线了就把折叠状态收掉，别留一个指向不存在行的展开块
    if (expanded.value && !next.friends.some((f) => f.steamid === expanded.value)) {
      expanded.value = null;
    }
  } catch (err) {
    if (ticket === seq) loadError.value = toMessage(err);
  } finally {
    if (ticket === seq) loading.value = false;
  }
}

/* ---------------- 好友所在服务器 ---------------- */

const expanded = ref<string | null>(null);
type ServerState =
  | { status: "loading" }
  | { status: "ok"; detail: ServerDetail }
  | { status: "error"; message: string };
const servers = reactive<Record<string, ServerState>>({});

function toggleFriend(friend: SteamPlayingFriend) {
  if (expanded.value === friend.steamid) {
    expanded.value = null;
    return;
  }
  expanded.value = friend.steamid;
  if (friend.serverIp && !servers[friend.serverIp]) void loadServer(friend.serverIp);
}

async function loadServer(addr: string) {
  servers[addr] = { status: "loading" };
  try {
    servers[addr] = { status: "ok", detail: await api.serverDetail(addr) };
  } catch (err) {
    servers[addr] = { status: "error", message: toMessage(err) };
  }
}

const okDetail = (friend: SteamPlayingFriend): ServerDetail | null => {
  const state = friend.serverIp ? servers[friend.serverIp] : undefined;
  return state && state.status === "ok" ? state.detail : null;
};
const serverError = (friend: SteamPlayingFriend): string | null => {
  const state = friend.serverIp ? servers[friend.serverIp] : undefined;
  return state && state.status === "error" ? state.message : null;
};
const serverLoading = (friend: SteamPlayingFriend): boolean => {
  const state = friend.serverIp ? servers[friend.serverIp] : undefined;
  return !state || state.status === "loading";
};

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
});

onBeforeUnmount(() => {
  if (timer !== null) {
    window.clearInterval(timer);
    timer = null;
  }
});
</script>

<template>
  <aside ref="root" class="steam-card card">
    <div class="sp-head">
      <span class="sp-title"><Icon name="steamid" :size="15" /> Steam</span>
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
            :class="{ open: expanded === f.steamid }"
          >
            <button
              class="sp-friend"
              :aria-expanded="expanded === f.steamid"
              :title="f.serverIp ? `查看 ${f.name} 所在服务器` : `${f.name} 未公开服务器地址`"
              @click="toggleFriend(f)"
            >
              <img v-if="f.avatar" class="sp-ava" :src="f.avatar" alt="" />
              <span v-else class="sp-ava ph">{{ initial(f.name) }}</span>
              <span class="sp-fname">{{ f.name }}</span>
              <span class="sp-tag">L4D2</span>
            </button>

            <div v-if="expanded === f.steamid" class="sp-server">
              <span v-if="!f.serverIp" class="sp-server-note">好友未公开所在服务器地址</span>
              <template v-else>
                <div class="sp-server-head">
                  <span class="mono">{{ f.serverIp }}</span>
                  <button
                    class="sp-link"
                    :disabled="serverLoading(f)"
                    @click="loadServer(f.serverIp)"
                  >
                    重新查询
                  </button>
                </div>

                <div v-if="okDetail(f)" class="sp-srv">
                  <strong class="sp-srv-name" :title="okDetail(f)?.info.name">
                    {{ okDetail(f)?.info.name }}
                  </strong>
                  <div class="sp-srv-grid">
                    <span><i>地图</i>{{ okDetail(f)?.info.map }}</span>
                    <span>
                      <i>人数</i>{{ okDetail(f)?.info.players }}/{{ okDetail(f)?.info.maxPlayers }}
                    </span>
                    <span><i>延迟</i>{{ okDetail(f)?.info.pingMs }} ms</span>
                    <span><i>VAC</i>{{ okDetail(f)?.info.vac ? "开启" : "关闭" }}</span>
                  </div>
                  <div
                    v-if="ruleOf(f, 'mp_gamemode') || ruleOf(f, 'z_difficulty')"
                    class="sp-srv-rules"
                  >
                    <span v-if="ruleOf(f, 'mp_gamemode')">模式 {{ ruleOf(f, "mp_gamemode") }}</span>
                    <span v-if="ruleOf(f, 'z_difficulty')">难度 {{ ruleOf(f, "z_difficulty") }}</span>
                  </div>
                </div>
                <p v-else-if="serverError(f)" class="sp-err" :title="serverError(f) ?? ''">
                  {{ serverError(f) }}
                </p>
                <p v-else class="sp-note">正在查询服务器信息…</p>
              </template>
            </div>
          </li>
        </ul>

        <p class="sp-foot">{{ updatedLabel }}</p>
      </template>
    </template>
  </aside>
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
  gap: 9px;
  min-width: 0;
}

.sp-user-text {
  display: flex;
  flex-direction: column;
  gap: 2px;
  min-width: 0;
}

.sp-user-text strong {
  font-size: 13px;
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
  width: 36px;
  height: 36px;
  border-radius: 9px;
}

.sp-ava.ph {
  display: grid;
  place-items: center;
  font-size: 12px;
  font-weight: 600;
  color: var(--text-2);
}

.sp-ava.ph.lg {
  font-size: 15px;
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

.sp-item.open .sp-friend:hover {
  background: transparent;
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
  padding: 1px 5px;
  border-radius: 4px;
  font-size: 9.5px;
  letter-spacing: 0.3px;
  color: var(--ok-text);
  background: var(--ok-soft);
}

.sp-server {
  display: flex;
  flex-direction: column;
  gap: 6px;
  padding: 2px 9px 9px 40px;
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

.sp-server-note {
  font-size: 11px;
  color: var(--text-3);
}

.sp-srv {
  display: flex;
  flex-direction: column;
  gap: 5px;
}

.sp-srv-name {
  font-size: 12px;
  font-weight: 600;
  color: var(--text);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.sp-srv-grid {
  display: grid;
  grid-template-columns: repeat(2, minmax(0, 1fr));
  gap: 4px 8px;
  font-size: 11px;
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
