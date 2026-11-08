<script setup lang="ts">
import { computed, nextTick, ref } from "vue";
import Icon from "@/components/Icon.vue";
import { useLibrary } from "@/composables/useLibrary";
import { formatBytes, formatRelative } from "@/utils";

const emit = defineEmits<{
  (e: "create-library"): void;
  (e: "goto", view: "library" | "workshop" | "settings"): void;
}>();

const {
  libraries,
  activeId,
  activeLibrary,
  mods,
  enabledCount,
  totalSize,
  location,
  lastScan,
  scanning,
  detectGame,
  activateLibrary,
  renameLibrary,
  removeLibrary,
  openLibrary,
  openAddonsDir,
  refresh,
} = useLibrary();

/** 待确认移除的库 id（避免用浏览器 confirm 阻塞主线程） */
const pendingRemove = ref<string | null>(null);

/* ---------- 库改名 ---------- */

/** 正在编辑名字的库 id；`null` 表示没有在编辑 */
const editingLib = ref<string | null>(null);
const libDraft = ref("");
/** 同一时刻只有一个输入框在页面上，单个 ref 就够 */
const libNameInput = ref<HTMLInputElement | null>(null);

async function startLibRename(id: string, name: string) {
  pendingRemove.value = null;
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
/** 目前只允许一个自建库（游戏库自动注册，不占名额） */
const folderLibrary = computed(() => libraries.value.find((l) => l.kind === "folder") ?? null);
const canCreate = computed(() => !folderLibrary.value);
const enabledPercent = computed(() =>
  mods.value.length === 0 ? 0 : Math.round((enabledCount.value / mods.value.length) * 100),
);
const lastScanLabel = computed(() => {
  if (scanning.value) return "扫描中…";
  if (!lastScan.value) return "还没有扫描过";
  return `${formatRelative(lastScan.value.scannedAt)} · ${lastScan.value.elapsedMs} ms`;
});

function askRemove(id: string) {
  if (pendingRemove.value === id) {
    void removeLibrary(id);
    pendingRemove.value = null;
    return;
  }
  pendingRemove.value = id;
  window.setTimeout(() => {
    if (pendingRemove.value === id) pendingRemove.value = null;
  }, 3000);
}
</script>

<template>
  <section class="view">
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
          class="btn btn-primary btn-sm"
          :disabled="!canCreate"
          :title="canCreate ? '创建一个自建库' : '目前只支持一个自建库，先移除现有的'"
          @click="emit('create-library')"
        >
          <Icon name="plus" :size="15" />
          新建库
        </button>
      </div>
    </header>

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
          <button class="btn btn-ghost btn-sm" @click="emit('goto', 'settings')">
            <Icon name="sliders" :size="14" /> 手动指定
          </button>
          <button class="btn btn-ghost btn-sm" @click="openAddonsDir()">
            <Icon name="folder" :size="14" /> 打开目录
          </button>
        </div>
      </div>

      <div class="stats">
        <div class="stat">
          <span class="stat-label">MOD 库</span>
          <strong class="stat-value">{{ libraries.length }}</strong>
        </div>
        <div class="stat">
          <span class="stat-label">当前库 MOD</span>
          <strong class="stat-value">{{ mods.length }}</strong>
        </div>
        <div class="stat">
          <span class="stat-label">已启用</span>
          <strong class="stat-value">
            {{ enabledCount }}<i>/{{ mods.length }}</i>
          </strong>
          <div class="bar"><div class="bar-fill" :style="{ width: `${enabledPercent}%` }" /></div>
        </div>
        <div class="stat">
          <span class="stat-label">占用空间</span>
          <strong class="stat-value">{{ formatBytes(totalSize) }}</strong>
        </div>
      </div>
    </div>

    <!-- 库管理 -->
    <section class="block">
      <div class="block-head">
        <h3>MOD 库</h3>
        <span class="faint">当前：{{ activeLibrary?.name ?? "无" }} · {{ lastScanLabel }}</span>
      </div>

      <div class="lib-grid">
        <article
          v-for="lib in libraries"
          :key="lib.id"
          class="lib-card"
          :class="{ active: lib.id === activeId, game: lib.kind === 'game' }"
        >
          <div class="lib-top">
            <span class="lib-icon" :class="lib.kind">
              <Icon :name="lib.kind === 'game' ? 'gamepad' : 'layers'" :size="16" />
            </span>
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
              <span class="lib-kind">{{ lib.kind === "game" ? "游戏库" : "自建库" }}</span>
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
            <button
              v-if="lib.kind !== 'game'"
              class="icon-btn danger"
              :class="{ confirm: pendingRemove === lib.id }"
              :title="pendingRemove === lib.id ? '再点一次确认移除' : '移除库（不删文件）'"
              @click="askRemove(lib.id)"
            >
              <Icon :name="pendingRemove === lib.id ? 'check' : 'trash'" :size="14" />
            </button>
          </div>
        </article>

        <button v-if="canCreate" class="lib-card new" @click="emit('create-library')">
          <span class="new-icon"><Icon name="plus" :size="18" /></span>
          <strong>新建 MOD 库</strong>
          <span class="faint">指定任意目录，把 mod 分门别类存放</span>
        </button>

        <div v-else class="lib-card hint-card">
          <span class="new-icon muted"><Icon name="info" :size="16" /></span>
          <strong>只能有一个自建库</strong>
          <span class="faint">
            已有「{{ folderLibrary?.name }}」。要换目录，先移除它（不会删磁盘文件）再新建。
          </span>
        </div>
      </div>
    </section>

    <!-- 快捷操作 -->
    <section class="block">
      <div class="block-head"><h3>快捷操作</h3></div>
      <div class="quick">
        <button class="quick-card" @click="emit('goto', 'workshop')">
          <span class="quick-icon"><Icon name="store" :size="17" /></span>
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

.head-actions {
  display: flex;
  gap: 8px;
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
  justify-content: space-between;
  gap: 12px;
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

.lib-icon.game {
  color: var(--accent-text);
  background: var(--accent-soft);
  border-color: var(--accent-line);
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

.icon-btn.danger:hover {
  color: var(--danger-text);
  background: var(--danger-soft);
}

.icon-btn.danger.confirm {
  color: var(--danger-text);
  background: var(--danger-soft);
  border-color: var(--danger-line);
}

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

.lib-card.hint-card {
  border-style: dashed;
  border-color: var(--border);
  background: transparent;
  cursor: default;
}

.lib-card.hint-card:hover {
  border-color: var(--border);
  box-shadow: none;
}

.lib-card.hint-card .faint {
  font-size: 11px;
  line-height: 1.6;
}

.new-icon.muted {
  color: var(--text-3);
  background: var(--fill);
  border-color: var(--border);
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

/* 两列最窄要 260 + 340 + gap ≈ 620 内容宽，折算到视口约 1160（侧栏 240 + 内边距）；
   原来写 1080，1080~1160 这一段两列塞不下，右侧统计卡会顶出窗口外 */
@media (max-width: 1160px) {
  .hero {
    grid-template-columns: 1fr;
  }
}
</style>
