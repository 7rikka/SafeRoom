<script setup lang="ts">
import { computed } from "vue";
import GroupDetail from "./GroupDetail.vue";
import Icon from "./Icon.vue";
import ToggleSwitch from "./ToggleSwitch.vue";
import { formatBytes } from "@/utils";
import type { ModEntry, ModGroup } from "@/types";

/**
 * 表格视图里的一行「组」。
 *
 * 故意做得和 MOD 行同一副骨架（同样的 grid 列、同样的 min-height），因为组在库
 * 里就是和单个 MOD 同级的一个条目——它同样能整体加入清单、整体启用。区别只有
 * 两处：缩略图换成一个包（这几个文件合起来才算一个 MOD），展开后是成员明细，
 * 而不是打开详情抽屉。
 *
 * 两个根节点：第一是组行本身，第二是展开出来的明细行（跨满整行）。
 */
const props = defineProps<{
  group: ModGroup;
  members: ModEntry[];
  expanded: boolean;
  sha1: Record<string, string>;
  computing: boolean;
  totalBytes: number;
  /**
   * 这个组在加载顺序里的位置（0 起）。`null` = 当前不是按加载顺序看，
   * 那格就还显示「组」而不是一个假的排名。
   */
  rank?: number | null;
  canUp?: boolean;
  canDown?: boolean;
  /**
   * 组在加载顺序里的位次（0 起），只读。
   *
   * 编辑优先级时用 `rank`（那是块序号，可以上下挪）；其它排序方式下 `rank` 是
   * null，这一格就显示真正的位次——组和 MOD 一样排在加载顺序里，不该只写一个「组」。
   */
  loadRank?: number | null;
  /** 整组启停正在写盘 */
  busy?: boolean;
  /**
   * 这一块在加载顺序里的 key（`g:<组 id>`）。
   *
   * 表格的交换动画按 `data-file` 认行：块是组的时候没有名为「文件」的东西，
   * 只能把块 key 塞进去，否则组和 MOD 换位时组那一行是不动的（MOD 滑走了、
   * 组留在原地，看起来像两行交换了内容）。
   */
  rowKey?: string;
  /** 刚被用户挪过：底色亮一下，跟着一起滑 */
  moved?: boolean;
  /** 正在编辑加载顺序：这一行可以被拖动换位（和 MOD 行同一套） */
  dragEnabled?: boolean;
  dragging?: boolean;
  dropTarget?: boolean;
  /** 有 MOD 正被拖到这一行上（松手就加进这个组） */
  dropInto?: boolean;
}>();

const emit = defineEmits<{
  (e: "toggle"): void;
  (e: "rename"): void;
  (e: "disband"): void;
  (e: "menu", event: MouseEvent): void;
  (e: "open", mod: ModEntry): void;
  (e: "remove-member", mod: ModEntry): void;
  (e: "copy", text: string): void;
  /** 整组上移 / 下移一格（成员不能拆开单独挪） */
  (e: "move", delta: number): void;
  /** 组内上移 / 下移一个成员（组内加载顺序） */
  (e: "move-member", mod: ModEntry, delta: number): void;
  /**
   * 整组启用 / 禁用。
   *
   * 组成员不能单独开关：几个 VPK 合起来才算一个 MOD，只开其中一半等于装了个
   * 残缺的 MOD（分包地图缺一块会直接报错）。所以组行的开关就是这一组的开关。
   */
  (e: "toggle-all", enabled: boolean): void;
  /**
   * 拖动换位。
   *
   * 组要能拖：它和 MOD 都是加载顺序里的一块，箭头能挪、拖也应该能挪。
   * 原生事件照原样交出去，拼装 dataTransfer 和算槽位都在表格那边做——
   * 组自己不该知道「顺序表」长什么样。
   */
  (e: "drag", phase: "start" | "over" | "drop" | "leave" | "end", event: DragEvent): void;
  /** 有 MOD 落在这个组上：加进组里 */
  (e: "dropped", event: DragEvent): void;
}>();

function moveMember(mod: ModEntry, delta: number) {
  emit("move-member", mod, delta);
}

const enabledCount = computed(() => props.members.filter((m) => m.enabled).length);
/** 全开会显示为「开」；只要缺一个就是关，点一下把整组打开 */
const allEnabled = computed(() => props.members.length > 0 && enabledCount.value === props.members.length);

/**
 * 状态文字，和 MOD 行一样的两个词。
 *
 * 加「部分启用」这一档是因为组成员理论上不该分家：出现这种状态只可能是外部
 * 改了 addonlist（比如游戏里手动开关过、或者上次写盘被打断）。这时候既不能
 * 写「已启用」（骗人），也不能写「已禁用」（更像错的），就直接说出来。
 */
const stateText = computed(() => {
  if (props.members.length === 0) return "空组";
  if (enabledCount.value === 0) return "已禁用";
  if (allEnabled.value) return "已启用";
  return "部分启用";
});

/** 具体的分子分母只放在悬停提示里，别占着列宽 */
const stateHint = computed(() => `${enabledCount.value}/${props.members.length} 个文件已启用`);
</script>

<template>
  <div
    :data-file="rowKey"
    class="row group-row"
    :class="{
      open: expanded,
      moved,
      draggable: dragEnabled,
      dragging,
      'drop-target': dropTarget,
      'drop-into': dropInto,
    }"
    :draggable="!!dragEnabled"
    tabindex="0"
    role="button"
    :aria-expanded="expanded"
    :aria-label="`组 ${group.name}`"
    :title="`${group.name} · 点开看组内每个文件，右键有更多操作`"
    @click="emit('toggle')"
    @keydown.enter.prevent="emit('toggle')"
    @contextmenu="emit('menu', $event)"
    @dragstart="emit('drag', 'start', $event)"
    @dragover="emit('drag', 'over', $event)"
    @drop="emit('drag', 'drop', $event)"
    @dragleave="emit('drag', 'leave', $event)"
    @dragend="emit('drag', 'end', $event)"
  >
    <div class="cell col-pick" />

    <div class="cell name-cell">
      <span class="cover group-box">
        <Icon name="package" :size="16" />
      </span>
      <span class="name-text">
        <span class="name-line">
          <span class="name" :title="group.name">{{ group.name }}</span>
          <span class="mini group-tag" title="组：这些 VPK 必须一起用">组</span>
        </span>
        <span class="name-sub">
          <span>{{ members.length }} 个文件</span>
          <template v-if="totalBytes">
            <span class="dot">·</span>
            <span>{{ formatBytes(totalBytes) }}</span>
          </template>
          <template v-if="group.source === 'workshop'">
            <span class="dot">·</span>
            <span>工坊合集</span>
          </template>
        </span>
      </span>
    </div>

    <div class="cell col-size num">{{ formatBytes(totalBytes) }}</div>
    <div class="cell col-tags">
      <span class="faint">—</span>
    </div>
    <!-- 和 MOD 行同一套：文字 + 开关。文字说的是整组的状态（成员一律跟着走），
         不写「2/3 启用」那种计数——那是组详情里的事 -->
    <div class="cell col-state" @click.stop>
      <span
        class="state"
        :class="{ on: allEnabled, partial: !allEnabled && enabledCount > 0 }"
        :title="stateHint"
        >{{ stateText }}</span
      >
      <ToggleSwitch
        :model-value="allEnabled"
        :busy="!!busy"
        :title="`整组启用 / 禁用（${members.length} 个文件一起）`"
        @update:model-value="emit('toggle-all', $event)"
      />
    </div>
    <!-- 加载顺序：整组占一格。上移/下移把这一整块连同成员一起挪，
         组内成员的先后由展开后的明细里调 -->
    <div class="cell col-rank" @click.stop>
      <div v-if="rank !== null && rank !== undefined" class="rank-ctrl">
        <span class="rank-num">{{ rank + 1 }}</span>
        <button
          class="rank-btn"
          title="整组上移（提高加载优先级）"
          :disabled="canUp === false"
          @click="emit('move', -1)"
        >
          <Icon name="arrowUp" :size="12" />
        </button>
        <button
          class="rank-btn"
          title="整组下移（降低加载优先级）"
          :disabled="canDown === false"
          @click="emit('move', 1)"
        >
          <Icon name="arrowDown" :size="12" />
        </button>
      </div>
      <span
        v-else
        class="rank-plain"
        :title="
          loadRank !== null && loadRank !== undefined
            ? `整组从第 ${loadRank + 1} 位开始，${members.length} 个文件连续加载`
            : `组内 ${members.length} 个文件连续加载`
        "
      >
        {{ loadRank !== null && loadRank !== undefined ? `#${loadRank + 1}` : "组" }}
      </span>
    </div>
    <div class="cell col-act" @click.stop>
      <button class="icon-btn always" :title="expanded ? '收起成员' : '展开成员'" @click="emit('toggle')">
        <Icon name="chevronRight" :size="15" />
      </button>
      <button class="icon-btn always" title="重命名组" @click="emit('rename')">
        <Icon name="pencil" :size="14" />
      </button>
      <button class="icon-btn always danger" title="解散组（不动 vpk 文件）" @click="emit('disband')">
        <Icon name="trash" :size="14" />
      </button>
    </div>
  </div>

  <div v-if="expanded" class="row group-expand">
    <GroupDetail
      :group="group"
      :members="members"
      :sha1="sha1"
      :computing="computing"
      @open="emit('open', $event)"
      @remove-member="emit('remove-member', $event)"
      @move-member="moveMember"
      @copy="emit('copy', $event)"
    />
  </div>
</template>

<style scoped>
.row {
  display: grid;
  grid-template-columns: var(--cols);
  align-items: center;
  gap: 10px;
  padding: 0 12px;
  min-height: 48px;
  border-bottom: 1px solid var(--line-soft);
  background: var(--panel-2);
  cursor: pointer;
  outline: none;
  transition: background 0.13s;
}

.row:hover {
  background: var(--hover);
}

.cell {
  min-width: 0;
}

.col-pick {
  display: grid;
  place-items: center;
}

.name-cell {
  display: flex;
  align-items: center;
  gap: 9px;
}

/* 组图标：和文件夹卡一个语言（强调色淡底），但图标是「包」不是文件夹——
   文件夹是分类，组是「一整套」 */
.cover.group-box {
  flex: 0 0 auto;
  width: 34px;
  height: 34px;
  border-radius: 6px;
  display: grid;
  place-items: center;
  background: var(--accent-soft);
  border: 1px solid var(--accent-line);
  color: var(--accent);
}

.name-text {
  display: flex;
  flex-direction: column;
  gap: 1px;
  min-width: 0;
  flex: 1;
}

.name-line {
  display: flex;
  align-items: center;
  gap: 5px;
  min-width: 0;
}

.name {
  font-size: 12.5px;
  font-weight: 600;
  color: var(--text);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  /* 名字吃掉剩余宽度，右侧「组」标签就落在 WORKSHOP 那一列上 */
  flex: 1 1 auto;
  min-width: 0;
}

.name-sub {
  display: flex;
  align-items: center;
  gap: 4px;
  font-size: 10.5px;
  color: var(--text-3);
  min-width: 0;
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}

.dot {
  opacity: 0.5;
}

.mini.group-tag {
  font-size: 9.5px;
  font-weight: 600;
  padding: 1px 5px;
  border-radius: 4px;
  color: var(--accent);
  background: var(--accent-soft);
  border: 1px solid var(--accent-line);
}

.col-size {
  text-align: left;
  font-size: 11.5px;
  color: var(--text-2);
  font-variant-numeric: tabular-nums;
}

.col-state {
  display: flex;
  align-items: center;
  gap: 7px;
}

/* 和 MOD 行那套一模一样（字号、色号都对齐），两处说的都是「这一块开没开」 */
.state {
  font-size: 10.5px;
  color: var(--text-3);
  white-space: nowrap;
}

.state.on {
  color: var(--ok-text);
}

.state.partial {
  color: var(--warn-text, #b45309);
}

.rank-plain {
  font-size: 11px;
  color: var(--text-3);
}

/* 和 MOD 行那套上下箭头一模一样：两处都是「加载顺序」，长得不该有两套 */
.rank-ctrl {
  display: flex;
  align-items: center;
  gap: 3px;
}

.rank-num {
  width: 20px;
  font-size: 11.5px;
  font-weight: 600;
  color: var(--text-2);
  font-variant-numeric: tabular-nums;
}

.rank-btn {
  width: 20px;
  height: 20px;
  display: grid;
  place-items: center;
  border-radius: 5px;
  border: 1px solid var(--border);
  background: var(--panel-2);
  color: var(--text-2);
}

.rank-btn:hover:not(:disabled) {
  color: var(--accent-text);
  border-color: var(--accent-line);
  background: var(--accent-soft);
}

.rank-btn:disabled {
  opacity: 0.35;
  cursor: default;
}

.col-act {
  display: flex;
  justify-content: flex-end;
  gap: 2px;
}

/* 组的操作按钮常显：组没有「悬停才出现操作」的必要，它本来就是个容器 */
.icon-btn.always {
  width: 26px;
  height: 26px;
  display: grid;
  place-items: center;
  border: 1px solid transparent;
  border-radius: 6px;
  background: transparent;
  color: var(--text-3);
  cursor: pointer;
}

.icon-btn.always:hover {
  color: var(--text);
  background: var(--panel);
  border-color: var(--border);
}

.icon-btn.always.danger:hover {
  color: var(--danger-text, #c0392b);
}

.group-row.open .icon-btn:first-child {
  transform: rotate(90deg);
}

/* 和 MOD 行保持一致：动画脚本会临时写死 transition，再清掉让它滑回去 */
.group-row {
  transition: background 0.13s, transform 0.24s cubic-bezier(0.22, 0.61, 0.36, 1);
}

.group-row.draggable {
  cursor: grab;
}

.group-row.dragging {
  opacity: 0.5;
}

/* 拖到哪一行，哪一行上沿亮一条：和 MOD 行的落点提示一致 */
.group-row.drop-target {
  box-shadow: inset 0 2px 0 var(--accent);
}

/* 拖 MOD 进来：整行铺一层强调色，比一条线更清楚「松手就进这个组」 */
.group-row.drop-into {
  background: linear-gradient(var(--accent-soft), var(--accent-soft)), var(--panel);
  box-shadow: inset 0 0 0 1px var(--accent-line);
}

.group-row.moved {
  position: relative;
  /* 压在相邻行上面，滑动时不会一半被盖住 */
  z-index: 1;
  background: linear-gradient(var(--accent-soft), var(--accent-soft)), var(--panel);
}

/* 展开的明细：跨满整行，底色压暗一档表示这是组的内部 */
.group-expand {
  display: block;
  min-height: 0;
  padding: 10px 14px 12px;
  background: var(--panel);
  border-bottom: 1px solid var(--line-soft);
  cursor: default;
}

.group-expand:hover {
  background: var(--panel);
}

.faint {
  color: var(--text-3);
}

.num {
  font-variant-numeric: tabular-nums;
}
</style>
