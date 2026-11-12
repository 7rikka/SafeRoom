<script setup lang="ts">
import Icon from "./Icon.vue";
import { formatDate } from "@/utils";
import type { ModEntry, ModGroup } from "@/types";

/**
 * 组的成员明细：名称、文件名、版本、工坊发布日期、sha1。
 *
 * 表格视图和卡片视图都展开这块，所以单独抽出来——两边的组外壳长得不一样，
 * 但「组里到底有哪几个文件」这件事必须显示得一模一样。
 */
const props = defineProps<{
  group: ModGroup;
  /** 组成员，已按组里记的加载顺序排好（库里没有的已剔除） */
  members: ModEntry[];
  /** 文件名 → sha1（算过的才有） */
  sha1: Record<string, string>;
  /** 正在补算 sha1 */
  computing: boolean;
}>();

const emit = defineEmits<{
  (e: "open", mod: ModEntry): void;
  (e: "remove-member", mod: ModEntry): void;
  /** 组内上下移动（组内加载顺序） */
  (e: "move-member", mod: ModEntry, delta: number): void;
  (e: "copy", text: string): void;
}>();

function nameOf(mod: ModEntry): string {
  return mod.customTitle?.trim() || mod.workshopTitle?.trim() || mod.title;
}

function sha1Of(mod: ModEntry): string {
  return props.sha1[mod.fileName] ?? mod.sha1 ?? "";
}

/** 40 位太长，列表里只给前 10 位；完整值放 title，点一下复制 */
function shortSha1(mod: ModEntry): string {
  const hash = sha1Of(mod);
  return hash ? hash.slice(0, 10) : "";
}
</script>

<template>
  <div class="g-detail">
    <p v-if="computing" class="g-hint">
      <Icon name="clock" :size="12" />
      正在计算 sha1（要读完整份 vpk，文件大的话稍等）…
    </p>

    <p class="g-hint">
      <Icon name="info" :size="12" />
      组内文件跟着整组一起启用 / 禁用，不能单独开关——这几个 VPK 合起来才算一个 MOD。
    </p>

    <table class="g-table">
      <thead>
        <tr>
          <th class="c-name">名称</th>
          <th class="c-file">文件名</th>
          <th class="c-ver">版本</th>
          <th class="c-date">工坊发布日期</th>
          <th class="c-sha">sha1</th>
          <th class="c-act"></th>
        </tr>
      </thead>
      <tbody>
        <tr v-for="(mod, index) in members" :key="mod.fileName" :class="{ off: !mod.enabled }">
          <td class="c-name">
            <!-- 组内顺序 = 组内加载顺序：分包地图的 part 先后就靠这一列 -->
            <span class="g-rank" :title="`组内第 ${index + 1} 个加载`">{{ index + 1 }}</span>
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
          <td class="c-act">
            <button
              class="row-act"
              title="在组内前移（更早加载）"
              :disabled="index === 0"
              @click="emit('move-member', mod, -1)"
            >
              <Icon name="arrowUp" :size="11" />
            </button>
            <button
              class="row-act"
              title="在组内后移（更晚加载）"
              :disabled="index === members.length - 1"
              @click="emit('move-member', mod, 1)"
            >
              <Icon name="arrowDown" :size="11" />
            </button>
            <button class="row-act" title="从组里移出（文件仍在库里）" @click="emit('remove-member', mod)">
              <Icon name="x" :size="11" />
            </button>
          </td>
        </tr>
        <tr v-if="!members.length">
          <td colspan="6" class="g-empty">这个组里没有还能找到的文件了。</td>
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
  margin: 2px 0 8px;
  font-size: 11px;
  color: var(--text-3);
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
  width: 26%;
}

.c-file {
  width: 21%;
}

.c-ver {
  width: 9%;
}

.c-date {
  width: 13%;
}

.c-sha {
  width: 17%;
}

/* 三个小按钮（组内上移/下移、移出）并排，7% 放不下会把名字挤没 */
.c-act {
  width: 12%;
  text-align: right;
  white-space: nowrap;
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

.row-act:disabled {
  opacity: 0.3;
  cursor: default;
}

/* 组内序号的方块：比正文小一号，退在后面，不抢名称 */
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
