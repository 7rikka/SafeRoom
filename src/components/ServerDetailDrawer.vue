<script setup lang="ts">
import { computed, onBeforeUnmount, ref, watch } from "vue";
import Icon from "@/components/Icon.vue";
import { useToast } from "@/composables/useToast";
import type { ServerDetail } from "@/types";
import { copyText } from "@/utils";

const props = defineProps<{
  detail: ServerDetail | null;
  loading: boolean;
  favorite: boolean;
  /** 查询失败的原因（A2S 超时/被拒不回包都很常见），有它就留着抽屉说明情况 */
  error?: string | null;
  /** 正在查/查失败的地址：详情还没回来时标题栏得有个东西显示 */
  addr?: string;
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

/**
 * 按在线时长倒序：待得最久的排最上面。
 *
 * 同一秒的按名字排一下，不然每次重查（服务器返回顺序不稳定）两人的位置会互换。
 */
const sortedPlayers = computed(() => {
  const list = props.detail?.players ?? [];
  return [...list].sort(
    (a, b) => b.duration - a.duration || a.name.localeCompare(b.name),
  );
});

/**
 * 在线时长要自己走秒。
 *
 * A2S 给的是「查询那一刻」的秒数，界面停在那儿不动，看着像卡住了——尤其是
 * 盯着某个人等它进服/掉线的时候。这里记下详情到达的时刻，之后每秒本地往上加。
 *
 * 只做本地推算，不为了这一列去重查服务器：A2S 一次查询要等 1.8s 超时窗口，
 * 每秒打一遍既慢又吵。下次刷新（或点「刷新」）会用服务器返回的真值重新校准，
 * 所以长时间开着窗口的误差不会累积。
 */
const anchor = ref(Date.now());
const now = ref(Date.now());
let ticker: ReturnType<typeof setInterval> | null = null;

function stopTicker() {
  if (ticker !== null) {
    clearInterval(ticker);
    ticker = null;
  }
}

watch(
  () => props.detail,
  (next) => {
    stopTicker();
    anchor.value = Date.now();
    now.value = anchor.value;
    if (!next) return;
    ticker = setInterval(() => {
      now.value = Date.now();
    }, 1000);
  },
  { immediate: true },
);

onBeforeUnmount(stopTicker);

/**
 * 查询已经等了多少秒。
 *
 * A2S 要依次问 info / players / rules，每步 1.8s 超时，最坏能拖到 5 秒多。
 * 只放一句「正在查询」的话，等两秒就像卡住了；带上秒数，用户至少知道它还在动。
 */
const waited = ref(0);
let waitTimer: ReturnType<typeof setInterval> | null = null;

function stopWaitTimer() {
  if (waitTimer !== null) {
    clearInterval(waitTimer);
    waitTimer = null;
  }
}

watch(
  () => props.loading,
  (busy) => {
    stopWaitTimer();
    waited.value = 0;
    if (!busy) return;
    const started = Date.now();
    waitTimer = setInterval(() => {
      waited.value = Date.now() - started;
    }, 200);
  },
  { immediate: true },
);

onBeforeUnmount(stopWaitTimer);

const waitedText = computed(() => `${(waited.value / 1000).toFixed(1)} 秒`);
/** 等过 3 秒基本就是在等超时了，给一句解释免得以为卡死 */
const slowHint = computed(() => waited.value > 3000);

/** 玩家列表里的在线秒数 + 详情到达后走过的秒数 */
function liveSeconds(seconds: number): number {
  return (seconds || 0) + (now.value - anchor.value) / 1000;
}

/**
 * 在线时长写成「x小时x分x秒」。
 *
 * 不用 utils 里的 `formatDuration`：那个是给下载进度条用的紧凑写法（`2h08m`），
 * 贴在 ETA 后面一行，讲究短；这里是独立表格列，中文字面更好认。
 * 不足一小时省掉「0小时」，不足一分钟只写秒——表格里不摆没意义的零。
 */
function formatOnline(seconds: number): string {
  const total = Math.max(0, Math.round(seconds || 0));
  const h = Math.floor(total / 3600);
  const m = Math.floor((total % 3600) / 60);
  const s = total % 60;
  if (h > 0) {
    return `${h}小时${String(m).padStart(2, "0")}分${String(s).padStart(2, "0")}秒`;
  }
  if (m > 0) return `${m}分${String(s).padStart(2, "0")}秒`;
  return `${s}秒`;
}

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
    // raw 留给「点击复制」：界面上的 value 是翻过的人话（「战役」），抄进 cfg 要用原值
    return { label, key, value: friendlyValue(key, hit.value), raw: hit.value };
  }).filter((x): x is { label: string; key: string; value: string; raw: string } => !!x);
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

/**
 * 点一行 cvar，复制「命令 + 值」。
 *
 * 拼的是原始值，不是界面翻过的人话（`mp_gamemode` 要 `coop`，不是「战役」）——
 * 抄进控制台或写成 cfg 都直接能用。值里带空格的（`hostname`、`sv_tags`）要加引号，
 * 否则贴进 cfg 只会剩下第一个词。
 */
async function copyRule(key: string, value: string) {
  const text = /\s/.test(value) ? `${key} "${value}"` : `${key} ${value}`;
  if (await copyText(text)) toast.success(`已复制 ${text}`);
  else toast.error("复制失败：窗口没有剪贴板权限，可以选中文字手动复制");
}
</script>

<template>
  <div v-if="detail || loading || error" class="mask" @click="emit('close')" />
  <transition name="slide">
    <aside v-if="detail || loading || error" class="drawer" role="dialog">
      <header class="head">
        <div class="title">
          <Icon name="servers" :size="15" />
          <strong>{{ info?.name || props.addr || (loading ? "读取中…" : "查询失败") }}</strong>
        </div>
        <button class="icon-btn" title="关闭" @click="emit('close')">
          <Icon name="x" :size="15" />
        </button>
      </header>

      <!-- 骨架按真实布局摆：地址、三个数字、标签、玩家表。
           这样详情回来时不跳版，等的时候也不是一片空白 -->
      <div v-if="loading" class="body loading-body">
        <div class="addr-line">
          <span class="skeleton sk-addr" />
        </div>

        <div class="stats">
          <div v-for="label in ['人数', '延迟', '地图']" :key="label" class="stat">
            <span class="skeleton sk-stat" :class="{ wide: label === '地图' }" />
            <span>{{ label }}</span>
          </div>
        </div>

        <div class="chips">
          <span v-for="w in [62, 48, 56]" :key="w" class="skeleton sk-chip" :style="{ width: `${w}px` }" />
        </div>

        <!-- 类型 / 系统 / 游戏模式是 A2S 常规字段，真实内容里基本都会出现，先占住位置，
             否则详情回来时下面整块会被往下顶七八十像素 -->
        <div v-for="k in ['类型', '系统', '游戏模式']" :key="k" class="field-line">
          <span class="k">{{ k }}</span>
          <span class="skeleton sk-field" :style="{ width: k === '游戏模式' ? '132px' : '92px' }" />
        </div>

        <h3 class="sec">
          服内玩家
          <span class="count">—</span>
        </h3>

        <!-- 三行：L4D2 服平日也就 2~4 人，行数取中位，回来时空态／真表的高度差最小 -->
        <div class="players">
          <div class="p-head">
            <span>#</span>
            <span>玩家名</span>
            <span class="num">在线时长</span>
          </div>
          <div v-for="k in 3" :key="k" class="p-row">
            <span class="slot">{{ k }}</span>
            <span class="skeleton sk-name" :style="{ width: `${42 + ((k * 29) % 52)}%` }" />
            <span class="skeleton sk-time" />
          </div>
        </div>

        <p class="wait-line">
          <Icon name="refresh" :size="13" class="spin" />
          <span>正在查询服务器与玩家 · 已等 {{ waitedText }}</span>
        </p>
        <p v-if="slowHint" class="wait-hint">
          服务器回得慢，还在等 A2S 回包。带插件 / 反作弊的服有时会直接不理这类查询，
          再等几秒没结果就点右上角关掉。
        </p>
      </div>

      <!-- 查询失败也留在抽屉里：A2S 不稳，抽屉一关就只剩一句 toast 飘过，
           用户既看不完原因，也没地方重试 -->
      <div v-else-if="error" class="failed">
        <Icon name="alert" :size="18" />
        <p>{{ error }}</p>
        <button class="btn btn-ghost btn-sm" @click="emit('refresh')">
          <Icon name="refresh" :size="13" /> 重新查询
        </button>
        <span class="faint">服务器可能没开、端口不对，或拒绝了 A2S 查询</span>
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
            <strong class="map" :title="detail.info.map || undefined">{{ detail.info.map || "—" }}</strong>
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
            <span>玩家名</span>
            <span class="num" title="按查询那一刻的秒数每秒走动；点「刷新」会按服务器返回的真值校准"
              >在线时长</span
            >
          </div>
          <div v-for="(p, i) in sortedPlayers" :key="`${p.index}-${i}`" class="p-row">
            <span class="slot">{{ i + 1 }}</span>
            <span class="p-name">{{ p.name || "（无名）" }}</span>
            <span class="num">{{ formatOnline(liveSeconds(p.duration)) }}</span>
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
          <div
            v-for="row in featuredRules"
            :key="row.key"
            class="kv-row copy"
            :title="`点击复制：${row.key} ${row.raw}`"
            @click="copyRule(row.key, row.raw)"
          >
            <span class="k">{{ row.label }}</span>
            <span class="v">{{ row.value }}</span>
          </div>
        </div>

        <div v-if="restRules.length" class="all-rules">
          <button class="link" @click="showAllRules = !showAllRules">
            {{ showAllRules ? "收起全部 cvar" : `展开全部 ${restRules.length} 条 cvar` }}
          </button>
          <div v-if="showAllRules" class="kv-table scroll">
            <div
              v-for="row in restRules"
              :key="row.key"
              class="kv-row copy"
              :title="`点击复制：${row.key} ${row.value}`"
              @click="copyRule(row.key, row.value)"
            >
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

      <!-- 查询中先把操作栏的位置占住：详情回来时栏高一变，滚动区会矮 50px，
           滚到一半的人会觉得内容被往上拽了一下 -->
      <footer v-else-if="loading" class="foot" aria-hidden="true">
        <span class="skeleton sk-btn" style="width: 64px" />
        <span class="skeleton sk-btn" style="width: 58px" />
        <span class="skeleton sk-btn" style="width: 58px" />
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

.loading-body {
  /* 骨架比真内容矮一点，但不能让抽屉看起来空着 */
  min-height: 260px;
}

.sk-addr {
  display: inline-block;
  width: 150px;
  /* 真地址是 12px 等宽 × 1.2 = 14.4px 的行盒，骨架矮下去会让下面整块往上抬 */
  height: 14px;
  border-radius: 5px;
}

.sk-stat {
  display: block;
  width: 42px;
  height: 15px;
  margin: 3.5px auto; /* 15 + 2*3.5 = 22px，和真内容的取值行等高 */
  border-radius: 5px;
}

.sk-stat.wide {
  width: 68px;
}

.sk-chip {
  display: inline-block;
  /* 和 .chip 的 22px 等高：真标签一出现会整行拔高 5px */
  height: 22px;
  border-radius: 9px;
}

/* 行高由左边的「类型 / 系统」文字撑起来，灰条只负责视觉，不参与定高 */
.sk-field {
  display: inline-block;
  width: 92px;
  height: 9px;
  margin-top: 3px;
  border-radius: 5px;
}

.sk-name {
  display: inline-block;
  height: 9px;
  border-radius: 5px;
}

.sk-time {
  justify-self: end;
  width: 74px;
  height: 9px;
  border-radius: 5px;
}

.wait-line {
  display: flex;
  align-items: center;
  gap: 6px;
  margin: 14px 0 0;
  color: var(--text-3);
  font-size: 11.5px;
}

.wait-hint {
  margin: 6px 0 0;
  color: var(--text-3);
  font-size: 11px;
  line-height: 1.6;
}

.failed {
  display: flex;
  flex-direction: column;
  align-items: flex-start;
  gap: 10px;
  padding: 20px 16px;
  color: var(--text-3);
  font-size: 12.5px;
}

.failed p {
  margin: 0;
  color: var(--text-2);
  line-height: 1.6;
}

.failed .faint {
  font-size: 11px;
  line-height: 1.55;
}

.body {
  flex: 1;
  overflow-y: auto;
  /* 骨架内容短、不滚；详情回来内容一超一屏就多出 10px 滚动条，整块横向缩一下。
     槽位常驻后，切换时宽度不动（和 .view 的约定一致）。 */
  scrollbar-gutter: stable;
  padding: 14px 15px 18px;
}

.addr-line {
  display: flex;
  align-items: baseline; /* 地址是 12px 等宽、右邻是 11.5px 的按钮，居中对齐会错开一两像素 */
  gap: 8px;
  font-size: 11.5px;
  color: var(--text-3);
}

.addr-line .mono {
  font-size: 12px;
  line-height: 1.2;
}

.addr-line .link {
  font-size: 11.5px;
  line-height: 1.2;
  color: var(--text-3);
}

.addr-line .link:hover {
  color: var(--text);
  text-decoration: underline;
}

.stats {
  display: grid;
  grid-template-columns: 0.9fr 0.9fr 1.4fr;
  gap: 8px;
  margin: 12px 0;
}

.stat {
  display: flex;
  flex-direction: column;
  justify-content: center;
  gap: 2px;
  padding: 8px 10px;
  border-radius: 9px;
  border: 1px solid var(--border);
  background: var(--fill);
  text-align: center;
}

/* 三张卡片的取值都占同一行 22px：数字靠基线排（`13` + `/15`、`144` + `ms`），
   地图是整串文本，靠同一行高居中。这样三张卡的字号不同，但行、基线是一致的，
   不会出现「地图那张整体矮一截」的错位。 */
.stat strong {
  display: flex;
  align-items: baseline;
  justify-content: center;
  gap: 1px;
  height: 22px;
  font-size: 17px;
  font-weight: 650;
  color: var(--text);
  line-height: 22px;
  font-variant-numeric: tabular-nums; /* 数字等宽，两张数字卡的字符对得上 */
}

.stat strong i {
  font-style: normal;
  font-size: 11px;
  font-weight: 500;
  color: var(--text-3);
}

.stat strong.map {
  display: block; /* 整串文本，用 block 才能让省略号生效 */
  width: 100%;
  font-size: 12px;
  font-family: var(--mono);
  line-height: 22px;
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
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
  line-height: 1.4;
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
  grid-template-columns: 28px minmax(0, 1fr) 96px;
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

/* 两列：左边命令，右边值。
   左列给到 68%：`l4d_multislots_versus_command_balance` 这种 38 字符的 cvar 名按
   11.5px 等宽算是 262px，抽屉里 46% 只有 188px，一折行整张表就高一行、还认不出来是谁。
   值列保底 72px，真遇到比 68% 还长的自造 cvar，再靠 overflow-wrap 断词兜住。 */
.kv-row {
  display: grid;
  grid-template-columns: minmax(0, 68%) minmax(72px, 1fr);
  gap: 12px;
  align-items: start;
  padding: 6px 10px;
  font-size: 11.5px;
  border-bottom: 1px solid var(--line-soft, var(--border));
}

/* 点一行复制「命令 值」：给个手型 + 悬停底色，别让人猜这块能不能点 */
.kv-row.copy {
  cursor: pointer;
}

.kv-row.copy:hover {
  background: var(--hover);
}

.kv-row:last-child {
  border-bottom: none;
}

.kv-row .k {
  color: var(--text-3);
  /* 先在词边界断；实在放不下才切字。断词仍要能断，否则超长 cvar 会把值列顶出去 */
  overflow-wrap: anywhere;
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

.sk-btn {
  display: inline-block;
  height: 28px;
  border-radius: 8px;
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
