<script setup lang="ts">
import { computed } from "vue";
import Icon from "./Icon.vue";
import ToggleSwitch from "./ToggleSwitch.vue";
import { useLibrary } from "@/composables/useLibrary";
import { formatDate } from "@/utils";
import type { ModEntry, ModGroup } from "@/types";

/**
 * 合集的成员明细：名称、文件名、版本、工坊发布日期、sha1。
 *
 * 表格视图和卡片视图都展开这块，所以单独抽出来——两边的合集外壳长得不一样，
 * 但「合集里到底有哪几个文件」这件事必须显示得一模一样。
 */
const props = defineProps<{
  group: ModGroup;
  /** 合集成员，已按合集里记的加载顺序排好（库里没有的已剔除） */
  members: ModEntry[];
  /** 文件名 → sha1（算过的才有） */
  sha1: Record<string, string>;
  /** 正在补算 sha1 */
  computing: boolean;
}>();

const emit = defineEmits<{
  (e: "open", mod: ModEntry): void;
  (e: "remove-member", mod: ModEntry): void;
  /** 合集内上下移动（合集内加载顺序） */
  (e: "move-member", mod: ModEntry, delta: number): void;
  (e: "copy", text: string): void;
}>();

/** 成员名：和列表同一个判定（自定义 → 工坊标题按语言设置挑 → addoninfo/文件名） */
function nameOf(mod: ModEntry): string {
  return displayTitle(mod);
}

function sha1Of(mod: ModEntry): string {
  return props.sha1[mod.fileName] ?? mod.sha1 ?? "";
}

/** 40 位太长，列表里只给前 10 位；完整值放 title，点一下复制 */
function shortSha1(mod: ModEntry): string {
  const hash = sha1Of(mod);
  return hash ? hash.slice(0, 10) : "";
}

/*
 * 子项自己就是一条 MOD 记录，启停走的是同一套（`addonlist.txt` 里按文件写一行）。
 * 从前这里禁止单独开关，理由是「分包地图缺一块会报错」——但库外的工具（游戏内
 * 菜单、别的管理器）本来就改得动，界面上锁着只会让人以为坏了。现在照实给，
 * 缺部件的风险由用户自己判断，「全部启用 / 全部禁用」就在表头上。
 */
const { isBusy, toggle, setGroupEnabled, displayTitle } = useLibrary();

const canEnableAll = computed(() => props.members.some((mod) => !mod.enabled));
const canDisableAll = computed(() => props.members.some((mod) => mod.enabled));
/** 有任何一行在写盘就先把批量按钮压住，免得和单行操作抢 addonlist */
const bulkBusy = computed(() => props.members.some((mod) => isBusy(mod.fileName)));

function enableAll() {
  void setGroupEnabled(props.members, true);
}

function disableAll() {
  void setGroupEnabled(props.members, false);
}
</script>

<template>
  <div class="g-detail">
    <p v-if="computing" class="g-hint">
      <Icon name="clock" :size="12" />
      正在计算 sha1（要读完整份 vpk，文件大的话稍等）…
    </p>

    <div class="g-bar">
      <p class="g-hint">
        <Icon name="info" :size="12" />
        合集的子项可以单独启用 / 禁用；整套一起用（分包地图）时要全开。
      </p>
      <div class="g-bulk">
        <button
          class="g-bulk-btn"
          :disabled="!canEnableAll || bulkBusy"
          title="把合集里每个文件都设为启用"
          @click.stop="enableAll"
        >
          全部启用
        </button>
        <button
          class="g-bulk-btn"
          :disabled="!canDisableAll || bulkBusy"
          title="把合集里每个文件都设为禁用"
          @click.stop="disableAll"
        >
          全部禁用
        </button>
      </div>
    </div>

    <table class="g-table">
      <thead>
        <tr>
          <th class="c-name">名称</th>
          <th class="c-file">文件名</th>
          <th class="c-ver">版本</th>
          <th class="c-date">工坊发布日期</th>
          <th class="c-sha">sha1</th>
          <th class="c-on">启用</th>
          <th class="c-act"></th>
        </tr>
      </thead>
      <tbody>
        <tr v-for="(mod, index) in members" :key="mod.fileName" :class="{ off: !mod.enabled }">
          <td class="c-name">
            <!-- 合集内顺序 = 合集内加载顺序：分包地图的 part 先后就靠这一列 -->
            <span class="g-rank" :title="`合集内第 ${index + 1} 个加载`">{{ index + 1 }}</span>
            <button class="link" :title="nameOf(mod)" @click="emit('open', mod)">{{ nameOf(mod) }}</button>
            <span
              v-if="mod.versions > 1"
              class="mini many"
              :title="`库里还有同名的其它版本（共 ${mod.versions} 份）`"
            >
              多版本
            </span>
          </td>
          <td class="c-file">
            <span class="mono" :title="mod.fileName">{{ mod.fileName }}</span>
          </td>
          <td class="c-ver">
            <span v-if="mod.version" class="mono">{{ mod.version }}</span>
            <span v-else class="faint">—</span>
          </td>
          <td class="c-date">
            <span v-if="mod.publishedAt">{{ formatDate(mod.publishedAt) }}</span>
            <span v-else class="faint">—</span>
          </td>
          <td class="c-sha">
            <button
              v-if="shortSha1(mod)"
              class="sha mono"
              :title="`${sha1Of(mod)}（点击复制）`"
              @click="emit('copy', sha1Of(mod))"
            >
              {{ shortSha1(mod) }}…
            </button>
            <span v-else class="faint" :title="computing ? '正在计算' : '还没算过 sha1'">—</span>
          </td>
          <td class="c-on">
            <ToggleSwitch
              class="sm-toggle"
              :model-value="mod.enabled"
              :busy="isBusy(mod.fileName)"
              :title="mod.enabled ? '禁用这一份（合集里其它文件不动）' : '启用这一份'"
              @update:model-value="toggle(mod)"
            />
          </td>
          <td class="c-act">
            <button
              class="row-act"
              title="在合集内前移（更早加载）"
              :disabled="index === 0"
              @click="emit('move-member', mod, -1)"
            >
              <Icon name="arrowUp" :size="11" />
            </button>
            <button
              class="row-act"
              title="在合集内后移（更晚加载）"
              :disabled="index === members.length - 1"
              @click="emit('move-member', mod, 1)"
            >
              <Icon name="arrowDown" :size="11" />
            </button>
            <button class="row-act" title="从合集里移出（文件仍在库里）" @click="emit('remove-member', mod)">
              <Icon name="x" :size="11" />
            </button>
          </td>
        </tr>
        <tr v-if="!members.length">
          <td colspan="7" class="g-empty">这个合集里没有还能找到的文件了。</td>
        </tr>
      </tbody>
    </table>
  </div>
</template>

<style scoped>
.g-detail {
  width: 100%;
}

.g-hint {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  margin: 0;
  font-size: 11px;
  color: var(--text-3);
}

/* 提示和「全部启用 / 全部禁用」排一行：两个批量按钮靠右，别挤着标题 */
.g-bar {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 10px;
  min-height: 22px;
  margin: 2px 0 8px;
}

.g-bulk {
  display: flex;
  flex: 0 0 auto;
  gap: 6px;
}

.g-bulk-btn {
  padding: 2px 8px;
  border-radius: 5px;
  border: 1px solid var(--border);
  background: var(--panel-2);
  color: var(--text-2);
  font-size: 11px;
  cursor: pointer;
}

.g-bulk-btn:hover:not(:disabled) {
  color: var(--accent-text);
  border-color: var(--accent-line);
  background: var(--accent-soft);
}

.g-bulk-btn:disabled {
  opacity: 0.4;
  cursor: default;
}

.g-table {
  width: 100%;
  border-collapse: collapse;
  table-layout: fixed;
  font-size: 11.5px;
}

.g-table th {
  text-align: left;
  font-weight: 500;
  font-size: 10.5px;
  color: var(--text-3);
  padding: 4px 6px;
  border-bottom: 1px solid var(--border);
  white-space: nowrap;
}

.g-table td {
  padding: 5px 6px;
  border-bottom: 1px solid var(--line-soft);
  vertical-align: middle;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.g-table tr:last-child td {
  border-bottom: 0;
}

.c-name {
  width: 24%;
}

.c-file {
  width: 19%;
}

.c-ver {
  width: 8%;
}

.c-date {
  width: 12%;
}

.c-sha {
  width: 15%;
}

/* 单行开关那一列：开关本身 30px 宽，给 8% 刚好放下。
   选择器带上 .g-table：`.g-table th` 那条把 text-align 固定成 left，单靠 .c-on
   压不住它，表头就会和下面居中的开关错开半格 */
.g-table .c-on {
  width: 8%;
  text-align: center;
}

/* 三个小按钮（合集内上移/下移、移出）并排，7% 放不下会把名字挤没 */
.c-act {
  width: 14%;
  text-align: right;
  white-space: nowrap;
}

/* 明细里的开关比表格行那个小一号：这里一行只有 11.5px 字号，40px 的开关太抢眼。
   `class="sm-toggle"` 落在 ToggleSwitch 的根元素（就是 .toggle 本身），所以尺寸写
   在 .sm-toggle 上，不要去选 `.sm-toggle .toggle`（那是后代，选不到自己） */
.sm-toggle {
  width: 30px;
  height: 17px;
  /* 放小之后轨道两端要按新宽度收圆角，不然胶囊形状会显得扁 */
  border-radius: 999px;
}

.sm-toggle :deep(.knob) {
  width: 12px;
  height: 12px;
  top: 2px;
  left: 2px;
}

.sm-toggle.on :deep(.knob) {
  transform: translateX(14px);
}

tr.off {
  opacity: 0.55;
}

.link {
  padding: 0;
  border: 0;
  background: transparent;
  color: var(--text);
  font-size: 11.5px;
  cursor: pointer;
  text-align: left;
  max-width: 100%;
  overflow: hidden;
  text-overflow: ellipsis;
  vertical-align: bottom;
}

.link:hover {
  color: var(--accent);
}

.mini {
  margin-left: 4px;
  font-size: 9.5px;
  padding: 1px 4px;
  border-radius: 3px;
  border: 1px solid var(--border-strong);
  color: var(--text-2);
  background: var(--fill-soft);
}

.mini.many {
  color: var(--accent);
  border-color: var(--accent-line);
  background: var(--accent-soft);
}

.mono {
  font-size: 10.5px;
}

.c-file .mono {
  color: var(--text-2);
}

.sha {
  padding: 1px 4px;
  border: 1px dashed var(--border-strong);
  border-radius: 4px;
  background: transparent;
  color: var(--text-2);
  cursor: pointer;
}

.sha:hover {
  color: var(--text);
  border-style: solid;
}

.row-act {
  display: inline-grid;
  place-items: center;
  width: 20px;
  height: 20px;
  margin-left: 3px;
  padding: 0;
  border: 1px solid var(--border);
  border-radius: 4px;
  background: transparent;
  color: var(--text-3);
  cursor: pointer;
}

.row-act:hover:not(:disabled) {
  color: var(--text);
  background: var(--hover);
}

/* 第一行的「上移」、最后一行的「下移」直接藏起来：那个方向没有位置可换，
   留一个灰按钮只会让人以为是自己点错了。用 visibility 而不是 display，
   后面的「下移 / 移出」才不会跟着左移（三颗按钮得对齐同一列）。 */
.row-act:disabled {
  visibility: hidden;
  cursor: default;
}

/* 合集内序号的方块：比正文小一号，退在后面，不抢名称 */
.g-rank {
  display: inline-grid;
  place-items: center;
  min-width: 15px;
  height: 15px;
  margin-right: 5px;
  padding: 0 3px;
  border-radius: 4px;
  background: var(--fill-soft);
  color: var(--text-3);
  font-size: 9.5px;
  font-variant-numeric: tabular-nums;
}

.g-empty {
  text-align: center;
  color: var(--text-3);
  padding: 10px 0;
}

.faint {
  color: var(--text-3);
}
</style>
