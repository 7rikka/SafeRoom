<script setup lang="ts">
import { computed, nextTick, ref } from "vue";
import Icon from "@/components/Icon.vue";
import SteamPanel from "@/components/SteamPanel.vue";
import { useLibrary } from "@/composables/useLibrary";
import { useUpdate } from "@/composables/useUpdate";
import type { SettingsAnchor } from "@/types";
import { formatBytes, formatRelative } from "@/utils";

const emit = defineEmits<{
  (e: "create-library"): void;
  (e: "goto", view: "library" | "workshop" | "settings", anchor?: SettingsAnchor): void;
}>();

const {
  modLibraries,
  activeId,
  activeLibrary,
  libraryMods,
  enabledCount,
  totalSize,
  location,
  lastScan,
  scanning,
  appVersion,
  detectGame,
  activateLibrary,
  renameLibrary,
  openLibrary,
  openPath,
  refresh,
} = useLibrary();

/** 游戏状态卡的「打开目录」：打开卡片上显示的游戏安装目录，不是 MOD 库 */
function openGameDir() {
  const dir = location.value?.gameDir;
  if (dir) void openPath(dir);
}

/* ---------- 库改名 ---------- */

/** 正在编辑名字的库 id；`null` 表示没有在编辑 */
const editingLib = ref<string | null>(null);
const libDraft = ref("");
/** 同一时刻只有一个输入框在页面上，单个 ref 就够 */
const libNameInput = ref<HTMLInputElement | null>(null);

async function startLibRename(id: string, name: string) {
  editingLib.value = id;
  libDraft.value = name;
  await nextTick();
  libNameInput.value?.focus();
  libNameInput.value?.select();
}

function cancelLibRename() {
  editingLib.value = null;
  libDraft.value = "";
}

async function commitLibRename(id: string) {
  if (editingLib.value !== id) return;
  const next = libDraft.value;
  editingLib.value = null;
  await renameLibrary(id, next);
}

const gameReady = computed(() => !!location.value);
/** 目前只允许一个自建库。游戏库不在这里 —— 它不是工作库 */
const canCreate = computed(() => modLibraries.value.length === 0);
const enabledPercent = computed(() =>
  libraryMods.value.length === 0
    ? 0
    : Math.round((enabledCount.value / libraryMods.value.length) * 100),
);
const lastScanLabel = computed(() => {
  if (scanning.value) return "扫描中…";
  if (!lastScan.value) return "还没有扫描过";
  return `${formatRelative(lastScan.value.scannedAt)} · ${lastScan.value.elapsedMs} ms`;
});

/* ---------- 程序版本 / 检查更新 ---------- */

/**
 * 首页这张版本卡和「设置 → 在线更新」共用同一份状态（`useUpdate` 是模块级单例）。
 *
 * 好处是这里点「立即更新」下载到一半切去别的页面，进度条（右下角那条）照旧在走；
 * 回来这张卡也还认得出「已经下完了，等你装」。
 */
const {
  prefs: updatePrefs,
  available: updateAvailable,
  checking: updateChecking,
  phase: updatePhase,
  percent: updatePercent,
  lastError: updateLastError,
  lastCheckedAt: updateLastCheckedAt,
  installerPath: updateInstaller,
  missingDigest: updateMissingDigest,
  versionLabel,
  check: checkUpdate,
  startDownload,
  install: installUpdate,
} = useUpdate();

/** 频道名：`latest.json` 里 stable / beta，界面上说人话 */
const channelLabel = computed(() => (updatePrefs.value.channel === "beta" ? "测试版" : "稳定版"));

/** 查到新版本 */
const hasNewer = computed(() => !!updateAvailable.value?.newer);

/** 正在下安装包 / 校验摘要：这时按钮要让位给进度，别让人重复点 */
const downloading = computed(
  () => updatePhase.value === "download" || updatePhase.value === "verify",
);
/** 下载完了，等用户点「安装并重启」 */
const readyToInstall = computed(() => updatePhase.value === "done" && !!updateInstaller.value);
const installing = computed(() => updatePhase.value === "installing");

/**
 * 新版本号。
 *
 * 不直接在模板里写 `updateAvailable!.latest`：模板表达式不走 TypeScript 的
 * 非空断言，编译出来是语法错误。而且频道是 beta 时要补 `-beta` 后缀，
 * 这层口径本来就该收在 `versionLabel` 里。
 */
const newVersionLabel = computed(() =>
  updateAvailable.value?.newer ? versionLabel(updateAvailable.value.latest) : "",
);

const updateSizeText = computed(() => {
  const size = updateAvailable.value?.size ?? 0;
  return size > 0 ? formatBytes(size) : "";
});

/**
 * 卡片上那行说明。
 *
 * 顺序就是「此刻最该知道的事」：报错 > 正在下 > 下好了 > 有新版本 > 已最新 > 上次查的时间。
 * 检查失败不能静默——用户会以为「没提示＝已经是最新」。
 */
const updateNote = computed(() => {
  if (updateLastError.value) return `上次检查没成功：${updateLastError.value}`;
  if (downloading.value) return `正在下载更新包 ${updatePercent.value}%`;
  if (readyToInstall.value) return "更新包已就绪，点「安装并重启」就能换成新版";
  if (installing.value) return "正在启动安装程序，窗口会自己关掉";
  if (hasNewer.value) {
    return updateSizeText.value
      ? `发现新版本 ${newVersionLabel.value}（${updateSizeText.value}）`
      : `发现新版本 ${newVersionLabel.value}`;
  }
  if (updateAvailable.value) return `已是最新版本（${updateAvailable.value.current}）`;
  return `上次检查：${formatRelative(updateLastCheckedAt.value)}`;
});
</script>

<template>
  <section class="view home-view">
    <header class="head">
      <div>
        <h1>首页</h1>
        <p class="sub">游戏状态、MOD 库与最近一次扫描</p>
      </div>
      <div class="head-actions">
        <button class="btn btn-ghost btn-sm" :disabled="scanning" @click="refresh()">
          <Icon name="refresh" :size="14" :class="{ spin: scanning }" />
          重新扫描
        </button>
        <button
          v-if="canCreate"
          class="btn btn-primary btn-sm"
          title="创建一个自建库"
          @click="emit('create-library')"
        >
          <Icon name="plus" :size="15" />
          新建库
        </button>
      </div>
    </header>

    <!-- 顶部：左边 3/4 是游戏状态 + 版本卡，右边 1/4 是 Steam 状态卡 -->
    <div class="top-row">
      <div class="top-left">
      <!-- 游戏状态 -->
      <div class="hero card">
      <div class="hero-main">
        <span class="eyebrow">游戏状态</span>
        <h2 class="hero-title">
          <span class="dot" :class="{ on: gameReady }" />
          {{ gameReady ? "Left 4 Dead 2" : "未找到游戏安装" }}
        </h2>
        <p class="hero-path mono">
          {{ location?.gameDir ?? "还没有定位到游戏目录，可以自动探测或手动指定" }}
        </p>
        <div class="hero-actions">
          <button class="btn btn-sm" @click="detectGame()">
            <Icon name="crosshair" :size="14" /> 自动探测
          </button>
          <button class="btn btn-ghost btn-sm" @click="emit('goto', 'settings', 'game-dir')">
            <Icon name="sliders" :size="14" /> 手动指定
          </button>
          <button
            class="btn btn-ghost btn-sm"
            :disabled="!location?.gameDir"
            :title="location?.gameDir ? `打开游戏安装目录：${location.gameDir}` : '还没有定位到游戏目录'"
            @click="openGameDir()"
          >
            <Icon name="folder" :size="14" /> 打开目录
          </button>
        </div>
      </div>

      <div class="stats">
        <div class="stat">
          <span class="stat-label">MOD 库</span>
          <strong class="stat-value">{{ modLibraries.length }}</strong>
        </div>
        <div class="stat">
          <span class="stat-label">当前库 MOD</span>
          <strong class="stat-value">{{ libraryMods.length }}</strong>
        </div>
        <div class="stat">
          <span class="stat-label">已启用</span>
          <strong class="stat-value">
            {{ enabledCount }}<i>/{{ libraryMods.length }}</i>
          </strong>
          <div class="bar"><div class="bar-fill" :style="{ width: `${enabledPercent}%` }" /></div>
        </div>
        <div class="stat">
          <span class="stat-label">占用空间</span>
          <strong class="stat-value">{{ formatBytes(totalSize) }}</strong>
        </div>
      </div>
    </div>

    <!-- 版本：手上是哪一版、要不要更新，一眼看完 -->
    <section class="block">
      <div class="block-head">
        <h3>版本</h3>
      </div>

      <div class="ver-card card" :class="{ fresh: hasNewer && !readyToInstall }">
        <span class="ver-icon" :class="{ on: hasNewer }">
          <Icon :name="hasNewer ? 'download' : 'update'" :size="17" />
        </span>

        <div class="ver-main">
          <p class="ver-line">
            <strong class="ver-num">v{{ appVersion || "0.0.1" }}</strong>
            <span class="ver-chip">{{ channelLabel }}</span>
            <template v-if="hasNewer">
              <span class="ver-arrow">→</span>
              <strong class="ver-new">{{ newVersionLabel }}</strong>
            </template>
          </p>
          <p class="ver-sub" :class="{ warn: !!updateLastError }" :title="updateNote">
            {{ updateNote }}
          </p>
        </div>

        <div class="ver-actions">
          <button
            class="btn btn-sm"
            :disabled="updateChecking || downloading || installing"
            title="按当前频道查一次有没有新版本"
            @click="checkUpdate(false)"
          >
            <Icon name="refresh" :size="13" :class="{ spin: updateChecking }" />
            {{ updateChecking ? "检查中…" : "检查更新" }}
          </button>

          <button v-if="readyToInstall" class="btn btn-sm btn-primary" @click="installUpdate()">
            <Icon name="play" :size="13" /> 安装并重启
          </button>
          <button v-else-if="installing" class="btn btn-sm btn-primary" disabled>
            正在安装…
          </button>
          <button
            v-else-if="hasNewer"
            class="btn btn-sm btn-primary"
            :disabled="downloading || updateMissingDigest"
            :title="
              updateMissingDigest
                ? '这次发布的清单里没有 sha256 摘要，无法确认安装包来源，下载已禁用'
                : downloading
                  ? '正在下载，进度看右下角'
                  : `下载并安装 ${newVersionLabel}`
            "
            @click="startDownload()"
          >
            <Icon name="download" :size="13" />
            {{ downloading ? `下载中 ${updatePercent}%` : "立即更新" }}
          </button>
        </div>
      </div>
      </section>
      </div>

      <SteamPanel @goto-settings="emit('goto', 'settings', 'steam-key')" />
    </div>

    <!-- 库管理 -->
    <section class="block">
      <div class="block-head">
        <h3>MOD 库</h3>
        <span class="faint">当前：{{ activeLibrary?.name ?? "无" }} · {{ lastScanLabel }}</span>
      </div>

      <div class="lib-grid">
        <article
          v-for="lib in modLibraries"
          :key="lib.id"
          class="lib-card"
          :class="{ active: lib.id === activeId }"
        >
          <div class="lib-top">
            <span class="lib-icon"><Icon name="layers" :size="16" /></span>
            <div class="lib-name">
              <input
                v-if="editingLib === lib.id"
                ref="libNameInput"
                v-model="libDraft"
                class="lib-name-input"
                spellcheck="false"
                @click.stop
                @keydown.enter.stop.prevent="commitLibRename(lib.id)"
                @keydown.esc.stop.prevent="cancelLibRename()"
                @blur="commitLibRename(lib.id)"
              />
              <strong v-else :title="`${lib.name}（双击改名）`" @dblclick="startLibRename(lib.id, lib.name)">
                {{ lib.name }}
              </strong>
              <span class="lib-kind">自建库</span>
            </div>
            <span v-if="lib.id === activeId" class="badge-current">使用中</span>
          </div>

          <p class="lib-path mono" :title="lib.path">{{ lib.path }}</p>

          <div class="lib-actions">
            <button
              v-if="lib.id !== activeId"
              class="btn btn-sm"
              @click="activateLibrary(lib.id)"
            >
              切换到此库
            </button>
            <span v-else class="active-hint">
              <Icon name="check" :size="13" /> 已启用状态写在此库
            </span>
            <button class="icon-btn" title="重命名库" @click="startLibRename(lib.id, lib.name)">
              <Icon name="pencil" :size="14" />
            </button>
            <button class="icon-btn" title="打开目录" @click="openLibrary(lib.id)">
              <Icon name="external" :size="14" />
            </button>
          </div>
        </article>

        <button v-if="canCreate" class="lib-card new" @click="emit('create-library')">
          <span class="new-icon"><Icon name="plus" :size="18" /></span>
          <strong>新建 MOD 库</strong>
          <span class="faint">指定任意目录，把 mod 分门别类存放</span>
        </button>
      </div>
    </section>

    <!-- 快捷操作 -->
    <section class="block">
      <div class="block-head"><h3>快捷操作</h3></div>
      <div class="quick">
        <button class="quick-card" @click="emit('goto', 'workshop')">
          <span class="quick-icon"><Icon name="workshop" :size="17" /></span>
          <span class="quick-text">
            <strong>从工坊下载</strong>
            <i>粘贴工坊链接，直接下到当前库</i>
          </span>
        </button>
        <button class="quick-card" @click="emit('goto', 'library')">
          <span class="quick-icon"><Icon name="grid" :size="17" /></span>
          <span class="quick-text">
            <strong>管理 MOD</strong>
            <i>启用、禁用、查看详情</i>
          </span>
        </button>
        <button class="quick-card" @click="emit('goto', 'settings')">
          <span class="quick-icon"><Icon name="sliders" :size="17" /></span>
          <span class="quick-text">
            <strong>设置</strong>
            <i>游戏目录、下载并发、配置位置</i>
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
  padding: 22px 26px 26px;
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

.head-actions {
  display: flex;
  gap: 8px;
}

/* ---------- 顶部 3:1 分栏 ---------- */

/* 游戏状态 + 版本占 3/4，右侧 Steam 卡占 1/4；grid 拉伸让右卡与左两张加起来同高 */
.top-row {
  display: grid;
  grid-template-columns: minmax(0, 3fr) minmax(250px, 1fr);
  gap: 18px;
  align-items: stretch;
  margin-bottom: 20px;
}

.top-left {
  min-width: 0;
}

/* 版本是左列最后一块，底边距交给 .top-row，别叠出两道空隙 */
.top-left > .block:last-child {
  margin-bottom: 0;
}

/* ---------- 游戏状态 ---------- */

.hero {
  display: grid;
  grid-template-columns: minmax(260px, 1fr) minmax(340px, 1.15fr);
  gap: 18px;
  padding: 18px;
  margin-bottom: 18px;
}

.hero-main {
  min-width: 0;
}

.eyebrow {
  font-size: 10px;
  letter-spacing: 1.6px;
  text-transform: uppercase;
  color: var(--text-3);
}

.hero-title {
  display: flex;
  align-items: center;
  gap: 8px;
  margin: 7px 0 5px;
  font-size: 17px;
  font-weight: 650;
}

.dot {
  width: 8px;
  height: 8px;
  border-radius: 50%;
  background: var(--danger);
  box-shadow: 0 0 0 3px var(--danger-soft);
}

.dot.on {
  background: var(--ok);
  box-shadow: 0 0 0 3px var(--ok-soft);
}

.hero-path {
  font-size: 11.5px;
  color: var(--text-3);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.hero-actions {
  display: flex;
  gap: 7px;
  margin-top: 12px;
  flex-wrap: wrap;
}

.stats {
  display: grid;
  grid-template-columns: repeat(2, minmax(0, 1fr));
  gap: 10px;
}

.stat {
  padding: 11px 13px;
  border-radius: 10px;
  background: var(--fill-soft);
  border: 1px solid var(--border);
  min-width: 0;
}

.stat-label {
  font-size: 11px;
  color: var(--text-3);
}

.stat-value {
  display: block;
  margin-top: 4px;
  font-size: 19px;
  font-weight: 700;
  letter-spacing: 0.3px;
}

.stat-value i {
  font-style: normal;
  font-size: 11.5px;
  font-weight: 500;
  color: var(--text-3);
}

.bar {
  height: 3px;
  margin-top: 8px;
  border-radius: 999px;
  background: var(--fill);
  overflow: hidden;
}

.bar-fill {
  height: 100%;
  border-radius: 999px;
  background: var(--accent-grad);
  transition: width 0.3s ease;
}

/* ---------- 库列表 ---------- */

.block {
  margin-bottom: 20px;
}

.block-head {
  display: flex;
  align-items: baseline;
  justify-content: flex-start;
  gap: 10px;
  margin-bottom: 10px;
}

.block-head h3 {
  font-size: 13.5px;
  font-weight: 600;
}

.lib-grid {
  display: grid;
  grid-template-columns: repeat(auto-fill, minmax(268px, 1fr));
  gap: 12px;
}

.lib-card {
  display: flex;
  flex-direction: column;
  gap: 9px;
  padding: 13px 14px;
  border-radius: var(--radius);
  background: var(--panel);
  border: 1px solid var(--border);
  text-align: left;
  transition: border-color 0.15s, box-shadow 0.15s, transform 0.15s;
}

.lib-card:hover {
  border-color: var(--border-strong);
  box-shadow: var(--shadow-sm);
}

.lib-card.active {
  border-color: var(--accent-line);
  box-shadow: var(--shadow-sm), inset 0 0 0 1px var(--accent-line);
}

.lib-top {
  display: flex;
  align-items: center;
  gap: 9px;
}

.lib-icon {
  flex: 0 0 auto;
  width: 30px;
  height: 30px;
  border-radius: 8px;
  display: grid;
  place-items: center;
  color: var(--text-2);
  background: var(--fill);
  border: 1px solid var(--border);
}

.lib-name {
  display: flex;
  flex-direction: column;
  min-width: 0;
  line-height: 1.3;
}

.lib-name strong {
  font-size: 13px;
  font-weight: 600;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

/* 双击库名就地改名：输入框和标题同一行高，切换时不跳 */
.lib-name-input {
  width: 100%;
  min-width: 0;
  height: 20px;
  padding: 0 5px;
  border-radius: 5px;
  border: 1px solid var(--accent-line);
  background: var(--input-bg);
  color: var(--text);
  font-size: 13px;
  font-weight: 600;
  outline: none;
}

.lib-kind {
  font-size: 10.5px;
  color: var(--text-3);
}

.badge-current {
  margin-left: auto;
  font-size: 10px;
  letter-spacing: 0.4px;
  padding: 2px 7px;
  border-radius: 5px;
  color: var(--accent-text);
  background: var(--accent-soft);
  border: 1px solid var(--accent-line);
}

.lib-path {
  font-size: 11px;
  color: var(--text-3);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.lib-actions {
  display: flex;
  align-items: center;
  gap: 6px;
  margin-top: auto;
  padding-top: 4px;
}

.active-hint {
  display: inline-flex;
  align-items: center;
  gap: 5px;
  font-size: 11px;
  color: var(--ok-text);
}

.icon-btn {
  width: 26px;
  height: 26px;
  border-radius: 6px;
  display: grid;
  place-items: center;
  color: var(--text-3);
  border: 1px solid transparent;
  transition: background 0.15s, color 0.15s, border-color 0.15s;
}

.icon-btn:hover {
  background: var(--hover);
  color: var(--text);
}

/* 新建库的虚线卡片：和右上角按钮同进同出，没有自建库时才出现 */
.lib-card.new {
  align-items: flex-start;
  justify-content: center;
  gap: 6px;
  border-style: dashed;
  border-color: var(--border-strong);
  background: transparent;
  color: var(--text-2);
  min-height: 118px;
}

.lib-card.new:hover {
  border-color: var(--accent-line);
  background: var(--accent-soft);
}

.new-icon {
  width: 32px;
  height: 32px;
  border-radius: 9px;
  display: grid;
  place-items: center;
  color: var(--accent-text);
  background: var(--accent-soft);
  border: 1px solid var(--accent-line);
}

.lib-card.new strong {
  font-size: 13px;
}

.lib-card.new .faint {
  font-size: 11px;
}

/* ---------- 程序版本 ---------- */

/* 一行到底：左边图标，中间版本号 + 一行说明，右边按钮。
   竖排会白白吃掉半屏高度，而这张卡要说的其实只有「哪一版 / 要不要更新」两件事 */
.ver-card {
  display: flex;
  align-items: center;
  gap: 12px;
  padding: 13px 14px;
}

/* 有新版本时整张卡描一圈强调色：这张卡平时是静态信息，只有这一刻需要被看见 */
.ver-card.fresh {
  border-color: var(--accent-line);
  box-shadow: inset 0 0 0 1px var(--accent-line);
}

.ver-icon {
  flex: 0 0 auto;
  width: 34px;
  height: 34px;
  border-radius: 9px;
  display: grid;
  place-items: center;
  color: var(--text-2);
  background: var(--fill);
  border: 1px solid var(--border);
}

.ver-icon.on {
  color: var(--accent-text);
  background: var(--accent-soft);
  border-color: var(--accent-line);
}

.ver-main {
  flex: 1 1 auto;
  min-width: 0;
}

.ver-line {
  display: flex;
  align-items: center;
  gap: 7px;
  flex-wrap: wrap;
}

.ver-num {
  font-size: 15px;
  font-weight: 700;
  letter-spacing: 0.3px;
  font-variant-numeric: tabular-nums;
}

.ver-chip {
  font-size: 10px;
  letter-spacing: 0.3px;
  padding: 1px 6px;
  border-radius: 5px;
  color: var(--text-3);
  background: var(--fill);
  border: 1px solid var(--border);
}

.ver-arrow {
  font-size: 12px;
  color: var(--text-3);
}

.ver-new {
  font-size: 13px;
  font-weight: 650;
  color: var(--accent-text);
  font-variant-numeric: tabular-nums;
}

.ver-sub {
  margin-top: 3px;
  font-size: 11px;
  color: var(--text-3);
  /* 报错文案可能很长（网络原因、地址写错），一行截断，全文放 title */
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.ver-sub.warn {
  color: var(--danger-text);
}

.ver-actions {
  flex: 0 0 auto;
  display: flex;
  align-items: center;
  gap: 7px;
}

/* 窄窗口：按钮换到下一行，版本号那一行不至于被挤成省略号 */
@media (max-width: 720px) {
  .ver-card {
    flex-wrap: wrap;
  }

  .ver-actions {
    width: 100%;
    justify-content: flex-end;
  }
}

/* ---------- 快捷操作 ---------- */

.quick {
  display: grid;
  grid-template-columns: repeat(auto-fill, minmax(230px, 1fr));
  gap: 10px;
}

.quick-card {
  display: flex;
  align-items: center;
  gap: 11px;
  padding: 12px 13px;
  border-radius: var(--radius);
  background: var(--panel);
  border: 1px solid var(--border);
  text-align: left;
  transition: border-color 0.15s, transform 0.15s, box-shadow 0.15s;
}

.quick-card:hover {
  border-color: var(--accent-line);
  transform: translateY(-1px);
  box-shadow: var(--shadow-sm);
}

.quick-icon {
  flex: 0 0 auto;
  width: 32px;
  height: 32px;
  border-radius: 9px;
  display: grid;
  place-items: center;
  color: var(--text-2);
  background: var(--fill);
}

.quick-text {
  display: flex;
  flex-direction: column;
  gap: 2px;
  min-width: 0;
}

.quick-text strong {
  font-size: 12.5px;
  font-weight: 600;
}

.quick-text i {
  font-style: normal;
  font-size: 11px;
  color: var(--text-3);
}

.spin {
  animation: spin 1s linear infinite;
}

@keyframes spin {
  to {
    transform: rotate(360deg);
  }
}

/* 顶部 3:1 在 1100 以下并回单列；Steam 卡跟到版本下面、库列表上面 */
@media (max-width: 1100px) {
  .top-row {
    grid-template-columns: minmax(0, 1fr);
  }
}

/* 单列后 hero 自己的两列：260 + 340 + gap 18 + padding 36 ≈ 654 内容宽，折算视口约 720 */
@media (max-width: 720px) {
  .hero {
    grid-template-columns: 1fr;
  }
}
</style>
