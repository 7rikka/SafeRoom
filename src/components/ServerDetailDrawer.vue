<script setup lang="ts">
import { computed, ref } from "vue";
import Icon from "@/components/Icon.vue";
import { useToast } from "@/composables/useToast";
import type { ServerDetail } from "@/types";
import { copyText, formatDuration } from "@/utils";

const props = defineProps<{
  detail: ServerDetail | null;
  loading: boolean;
  favorite: boolean;
}>();

const emit = defineEmits<{
  close: [];
  connect: [addr: string];
  favorite: [addr: string];
  refresh: [];
}>();

const info = computed(() => props.detail?.info ?? null);

/** 玩家人数按「真人 + bot」拆开显示，L4D2 的 bot 也占位 */
const occupied = computed(() => {
  if (!info.value) return 0;
  return info.value.players;
});

const pingClass = computed(() => {
  const ms = info.value?.pingMs ?? 0;
  if (!ms) return "";
  if (ms > 120) return "high";
  if (ms > 60) return "mid";
  return "ok";
});

const sortedPlayers = computed(() => {
  const list = props.detail?.players ?? [];
  return [...list].sort((a, b) => b.score - a.score);
});

/* ---------- 服务器 cvar ---------- */

/** 常看的几项放前面，并按 L4D2 的实际取值翻译成人话 */
const FEATURED: { key: string; label: string }[] = [
  { key: "mp_gamemode", label: "游戏模式" },
  { key: "z_difficulty", label: "难度" },
  { key: "sv_cheats", label: "作弊指令" },
  { key: "hostname", label: "服务器名" },
  { key: "sv_tags", label: "标签" },
];

const MODES: Record<string, string> = {
  coop: "战役",
  versus: "对抗",
  survival: "生存",
  scavenge: "清道夫",
  realism: "写实",
};

const DIFFICULTY: Record<string, string> = {
  easy: "简单",
  normal: "普通",
  hard: "高级",
  impossible: "专家",
};

/* ---------- 服务器属性：类型 / 系统 / 游戏模式 ---------- */

/** A2S 给的是单个字符，这里翻成人话；认不出来就原样显示，不吞信息 */
const DEDICATED: Record<string, string> = {
  d: "专用服务器",
  l: "监听服务器",
  p: "SourceTV 转播",
};

const SYSTEMS: Record<string, string> = {
  l: "Linux",
  w: "Windows",
  m: "Mac",
};

const dedicatedText = computed(() => {
  const raw = info.value?.dedicated?.trim() ?? "";
  return raw ? (DEDICATED[raw] ?? raw) : "";
});

const osText = computed(() => {
  const raw = info.value?.os?.trim() ?? "";
  return raw ? (SYSTEMS[raw] ?? raw) : "";
});

/**
 * gametype 就是 A2S 的 keywords，可能是 `coop,versus` 这种逗号串。
 * 认识的翻成中文，不认识的（服主自己加的 tag）保留原文。
 */
const gametypeText = computed(() => {
  const raw = info.value?.keywords?.trim() ?? "";
  if (!raw) return "";
  return raw
    .split(",")
    .map((token) => {
      const key = token.trim();
      return MODES[key.toLowerCase()] ?? key;
    })
    .filter(Boolean)
    .join(" / ");
});

const showAllRules = ref(false);

function friendlyValue(key: string, value: string): string {
  if (key === "mp_gamemode") {
    return value
      .split("+")
      .map((v) => MODES[v.trim()] ?? v.trim())
      .join(" + ");
  }
  if (key === "z_difficulty") return DIFFICULTY[value.toLowerCase()] ?? value;
  if (key === "sv_cheats") return value === "1" ? "已开启（可刷物品/穿墙）" : "关闭";
  return value;
}

const featuredRules = computed(() => {
  const rules = props.detail?.rules ?? [];
  return FEATURED.map(({ key, label }) => {
    const hit = rules.find((r) => r.key === key);
    // 很多插件服用自己的 cvar 名（a4d_* / l4d2_*），这里只显示真的有的，空值也不占行
    if (!hit || !hit.value.trim()) return null;
    return { label, key, value: friendlyValue(key, hit.value) };
  }).filter((x): x is { label: string; key: string; value: string } => !!x);
});

const restRules = computed(() => {
  const keys = new Set(FEATURED.map((f) => f.key));
  return (props.detail?.rules ?? [])
    .filter((r) => !keys.has(r.key))
    .sort((a, b) => a.key.localeCompare(b.key));
});

const toast = useToast();

async function copyAddr() {
  const addr = info.value?.addr;
  if (!addr) return;
  if (await copyText(addr)) toast.success(`已复制服务器地址 ${addr}`);
  else toast.error("复制失败：窗口没有剪贴板权限，可以手动选中地址复制");
}
</script>

<template>
  <div v-if="detail || loading" class="mask" @click="emit('close')" />
  <transition name="slide">
    <aside v-if="detail || loading" class="drawer" role="dialog">
      <header class="head">
        <div class="title">
          <Icon name="servers" :size="15" />
          <strong>{{ info?.name || "读取中…" }}</strong>
        </div>
        <button class="icon-btn" title="关闭" @click="emit('close')">
          <Icon name="x" :size="15" />
        </button>
      </header>

      <div v-if="loading" class="loading">
        <Icon name="refresh" :size="18" class="spin" />
        <span>正在查询服务器与玩家…</span>
      </div>

      <div v-else-if="detail" class="body">
        <div class="addr-line">
          <span class="mono">{{ detail.info.addr }}</span>
          <button class="link" title="复制地址" @click="copyAddr">复制</button>
        </div>

        <div class="stats">
          <div class="stat">
            <strong>
              {{ occupied }}<i>/{{ detail.info.maxPlayers }}</i>
            </strong>
            <span>人数</span>
          </div>
          <div class="stat">
            <strong :class="pingClass">
              {{ detail.info.pingMs ? `${detail.info.pingMs}` : "—" }}<i v-if="detail.info.pingMs">ms</i>
            </strong>
            <span>延迟</span>
          </div>
          <div class="stat">
            <strong class="map">{{ detail.info.map || "—" }}</strong>
            <span>地图</span>
          </div>
        </div>

        <div class="chips">
          <span v-if="detail.info.vac" class="chip ok">VAC 安全</span>
          <span v-if="detail.info.password" class="chip warn">有密码</span>
          <span v-if="detail.info.bots" class="chip">{{ detail.info.bots }} 个 bot</span>
          <span v-if="detail.info.version" class="chip mono">v{{ detail.info.version }}</span>
          <span
            v-if="detail.info.game"
            class="chip mono"
            title="服务器自己上报的游戏描述（A2S 的 game 字段），服主可以随便写，常见是房名/玩法标注"
          >
            {{ detail.info.game }}
          </span>
        </div>

        <div v-if="dedicatedText" class="field-line">
          <span class="k">类型</span>
          <span class="v">{{ dedicatedText }}</span>
        </div>

        <div v-if="osText" class="field-line">
          <span class="k">系统</span>
          <span class="v">{{ osText }}</span>
        </div>

        <div v-if="gametypeText" class="field-line">
          <span class="k">游戏模式</span>
          <span class="v mono" :title="detail.info.keywords ?? ''">{{ gametypeText }}</span>
        </div>

        <h3 class="sec">
          服内玩家
          <span class="count">{{ detail.players.length }}</span>
        </h3>

        <p v-if="detail.playersError" class="warn-line">
          <Icon name="alert" :size="13" />
          {{ detail.playersError }}
        </p>

        <div v-if="sortedPlayers.length" class="players">
          <div class="p-head">
            <span title="列表顺序；服务器通常不返回真实槽位">#</span>
            <span>玩家</span>
            <span class="num">击杀</span>
            <span class="num">在线</span>
          </div>
          <div v-for="(p, i) in sortedPlayers" :key="`${p.index}-${i}`" class="p-row">
            <span class="slot">{{ i + 1 }}</span>
            <span class="p-name">{{ p.name || "（无名）" }}</span>
            <span class="num">{{ p.score }}</span>
            <span class="num">{{ formatDuration(p.duration) }}</span>
          </div>
        </div>

        <div v-else-if="!detail.playersError" class="empty">
          <Icon name="user" :size="20" />
          <p>现在没有人在服里</p>
        </div>

        <h3 class="sec">
          服务器设置
          <span class="count">{{ detail.rules.length }}</span>
        </h3>

        <p v-if="detail.rulesError" class="warn-line">
          <Icon name="alert" :size="13" />
          {{ detail.rulesError }}
        </p>

        <div v-if="featuredRules.length" class="kv-table">
          <div v-for="row in featuredRules" :key="row.key" class="kv-row">
            <span class="k">{{ row.label }}</span>
            <span class="v">{{ row.value }}</span>
          </div>
        </div>

        <div v-if="restRules.length" class="all-rules">
          <button class="link" @click="showAllRules = !showAllRules">
            {{ showAllRules ? "收起全部 cvar" : `展开全部 ${restRules.length} 条 cvar` }}
          </button>
          <div v-if="showAllRules" class="kv-table scroll">
            <div v-for="row in restRules" :key="row.key" class="kv-row">
              <span class="k mono">{{ row.key }}</span>
              <span class="v mono">{{ row.value }}</span>
            </div>
          </div>
        </div>

        <p class="note">
          玩家列表来自 A2S_PLAYER、设置来自 A2S_RULES。部分服务器（尤其带插件/反作弊的）
          会拒绝这两个查询，这时只能看到人数和基础信息。
        </p>
      </div>

      <footer v-if="detail" class="foot">
        <button class="btn btn-primary btn-sm" @click="emit('connect', detail.info.addr)">
          <Icon name="play" :size="13" /> 进服
        </button>
        <button class="btn btn-ghost btn-sm" @click="emit('favorite', detail.info.addr)">
          <Icon name="star" :size="13" :class="{ faved: favorite }" />
          {{ favorite ? "取消收藏" : "收藏" }}
        </button>
        <button class="btn btn-ghost btn-sm" @click="emit('refresh')">
          <Icon name="refresh" :size="13" /> 刷新
        </button>
      </footer>
    </aside>
  </transition>
</template>

<style scoped>
.mask {
  position: fixed;
  inset: 0;
  background: var(--overlay, rgb(0 0 0 / 22%));
  z-index: 59;
}

.drawer {
  position: fixed;
  top: 0;
  right: 0;
  bottom: 0;
  width: 460px;
  max-width: 94vw;
  display: flex;
  flex-direction: column;
  background: var(--drawer-bg, var(--panel));
  border-left: 1px solid var(--border);
  /* 侧边抽屉只往左投（皮肤里给了 --shadow-drawer，留白下用这套兜底） */
  box-shadow: var(--shadow-drawer, -18px 0 40px rgb(0 0 0 / 18%));
  z-index: 60;
}

.head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 10px;
  padding: 13px 15px;
  border-bottom: 1px solid var(--border);
}

.title {
  display: flex;
  align-items: center;
  gap: 7px;
  min-width: 0;
  color: var(--text);
}

.title strong {
  font-size: 13px;
  font-weight: 600;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.icon-btn {
  display: grid;
  place-items: center;
  width: 26px;
  height: 26px;
  border-radius: 7px;
  color: var(--text-3);
}

.icon-btn:hover {
  background: var(--fill);
  color: var(--text);
}

.loading {
  display: flex;
  align-items: center;
  gap: 8px;
  padding: 24px 16px;
  color: var(--text-3);
  font-size: 12.5px;
}

.body {
  flex: 1;
  overflow-y: auto;
  padding: 14px 15px 18px;
}

.addr-line {
  display: flex;
  align-items: center;
  gap: 8px;
  font-size: 11.5px;
  color: var(--text-3);
}

.stats {
  display: grid;
  grid-template-columns: 0.9fr 0.9fr 1.4fr;
  gap: 8px;
  margin: 12px 0;
}

.stat {
  padding: 9px 10px;
  border-radius: 9px;
  border: 1px solid var(--border);
  background: var(--fill);
  text-align: center;
}

.stat strong {
  display: block;
  font-size: 17px;
  font-weight: 650;
  color: var(--text);
  line-height: 1.2;
}

.stat strong i {
  font-style: normal;
  font-size: 11px;
  font-weight: 500;
  color: var(--text-3);
}

.stat strong.map {
  font-size: 12px;
  font-family: ui-monospace, "Cascadia Mono", Consolas, monospace;
  word-break: break-all;
}

.stat strong.ok {
  color: var(--ok, #16a34a);
}

.stat strong.mid {
  color: #d97706;
}

.stat strong.high {
  color: var(--danger, #dc2626);
}

.stat span {
  font-size: 10.5px;
  color: var(--text-3);
}

.chips {
  display: flex;
  flex-wrap: wrap;
  gap: 6px;
}

.field-line {
  display: flex;
  gap: 10px;
  margin-top: 10px;
  font-size: 11.5px;
}

.field-line .k {
  flex: 0 0 auto;
  color: var(--text-3);
}

.field-line .v {
  color: var(--text-2);
  word-break: break-all;
}

.sec {
  display: flex;
  align-items: center;
  gap: 6px;
  margin: 16px 0 8px;
  font-size: 12px;
  font-weight: 600;
  color: var(--text);
}

.count {
  display: inline-grid;
  place-items: center;
  min-width: 18px;
  height: 17px;
  padding: 0 5px;
  border-radius: 9px;
  background: var(--fill);
  border: 1px solid var(--border);
  font-size: 10.5px;
  color: var(--text-3);
}

.warn-line {
  display: flex;
  align-items: center;
  gap: 6px;
  padding: 7px 9px;
  border-radius: 8px;
  background: var(--warn-soft, rgb(217 119 6 / 10%));
  color: var(--text-2);
  font-size: 11.5px;
}

.players {
  border: 1px solid var(--border);
  border-radius: 9px;
  overflow: hidden;
}

.p-head,
.p-row {
  display: grid;
  grid-template-columns: 28px minmax(0, 1fr) 52px 62px;
  align-items: center;
  gap: 6px;
  padding: 0 10px;
}

.p-head {
  height: 28px;
  font-size: 10.5px;
  color: var(--text-3);
  background: var(--fill-soft, var(--fill));
  border-bottom: 1px solid var(--border);
}

.p-row {
  height: 30px;
  font-size: 11.5px;
  border-bottom: 1px solid var(--line-soft, var(--border));
}

.p-row:last-child {
  border-bottom: none;
}

.p-row:hover {
  background: var(--hover);
}

.slot {
  color: var(--text-3);
  font-size: 10.5px;
}

.p-name {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  color: var(--text);
}

.num {
  text-align: right;
  color: var(--text-2);
}

.faved {
  color: var(--accent);
  fill: currentColor;
  fill-opacity: 0.2;
}

.empty {
  display: flex;
  flex-direction: column;
  align-items: center;
  gap: 5px;
  padding: 20px 0;
  color: var(--text-3);
  font-size: 12px;
}

.note {
  margin-top: 12px;
  font-size: 11px;
  line-height: 1.6;
  color: var(--text-3);
}

.kv-table {
  border: 1px solid var(--border);
  border-radius: 9px;
  overflow: hidden;
}

.kv-table.scroll {
  max-height: 220px;
  overflow-y: auto;
  margin-top: 8px;
}

/* 两列：左边命令，右边值；长 cvar 名允许换行，值对齐到同一列 */
.kv-row {
  display: grid;
  grid-template-columns: minmax(120px, 46%) minmax(0, 1fr);
  gap: 12px;
  align-items: start;
  padding: 6px 10px;
  font-size: 11.5px;
  border-bottom: 1px solid var(--line-soft, var(--border));
}

.kv-row:last-child {
  border-bottom: none;
}

.kv-row .k {
  color: var(--text-3);
  word-break: break-all;
}

.kv-row .v {
  color: var(--text);
  word-break: break-all;
  text-align: left;
}

.all-rules {
  margin-top: 8px;
}

.foot {
  display: flex;
  gap: 8px;
  padding: 10px 15px;
  border-top: 1px solid var(--border);
}

.slide-enter-active,
.slide-leave-active {
  transition: transform 0.18s ease, opacity 0.18s ease;
}

.slide-enter-from,
.slide-leave-to {
  transform: translateX(24px);
  opacity: 0;
}
</style>
