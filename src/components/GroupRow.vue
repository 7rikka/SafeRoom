<script setup lang="ts">
import { computed } from "vue";
import GroupDetail from "./GroupDetail.vue";
import Icon from "./Icon.vue";
import ToggleSwitch from "./ToggleSwitch.vue";
import { formatBytes } from "@/utils";
import { IMPORT_TAG, labeledTags } from "@/tags";
import type { ModEntry, ModGroup } from "@/types";

/**
 * 表格视图里的一行「合集」。
 *
 * 故意做得和 MOD 行同一副骨架（同样的 grid 列、同样的 min-height），因为合集在库
 * 里就是和单个 MOD 同级的一个条目——它同样能整体加入清单、整体启用。区别只有
 * 两处：缩略图换成一个包（这几个文件合起来才算一个 MOD），展开后是成员明细，
 * 而不是打开详情抽屉。
 *
 * 两个根节点：第一是合集行本身，第二是展开出来的明细行（跨满整行）。
 */
const props = defineProps<{
  group: ModGroup;
  members: ModEntry[];
  expanded: boolean;
  sha1: Record<string, string>;
  computing: boolean;
  totalBytes: number;
  /**
   * 这个合集在加载顺序里的位置（0 起）。`null` = 当前不是按加载顺序看，
   * 那格就还显示「合集」而不是一个假的排名。
   */
  rank?: number | null;
  canUp?: boolean;
  canDown?: boolean;
  /**
   * 合集占住的加载位次区间（0 起、闭区间），只读。
   *
   * 合集在顺序表里占好几个位次（4 个文件就是连续 4 位），所以这一格要写
   * `#2–5` 而不是起点 `#2`：只写起点的话，排在合集后面的 MOD 编号会和它撞车。
   * 编辑优先级时用 `rank` 决定箭头能不能按，但那格里的数字照样是这里的真实位次。
   */
  loadSpan?: { start: number; end: number } | null;
  /** 整个合集启停正在写盘 */
  busy?: boolean;
  /**
   * 这一块在加载顺序里的 key（`g:<合集 id>`）。
   *
   * 表格的交换动画按 `data-file` 认行：块是合集的时候没有名为「文件」的东西，
   * 只能把块 key 塞进去，否则合集和 MOD 换位时合集那一行是不动的（MOD 滑走了、
   * 合集留在原地，看起来像两行交换了内容）。
   */
  rowKey?: string;
  /** 刚被用户挪过：底色亮一下，跟着一起滑 */
  moved?: boolean;
  /** 正在编辑加载顺序：这一行可以被拖动换位（和 MOD 行同一套） */
  dragEnabled?: boolean;
  dragging?: boolean;
  dropTarget?: boolean;
  /** 有 MOD 正被拖到这一行上（松手就加进这个合集） */
  dropInto?: boolean;
  /**
   * 合集内已被勾选的文件数。
   *
   * 合集的勾选框不代表「合集」这个对象（合集没法删，只能解散），它代表合集里的文件：
   * 数到几个就画成全选 / 半选，勾上就是把这几个文件一起加进 selected。
   */
  pickedCount?: number;
  /**
   * 标签用哪一套：工坊标签（作者勾的）还是内容标签（按包内目录算的）。
   *
   * 合集自己没标签，这一列是成员标签的并集，所以得跟 MOD 行走同一套口径，
   * 否则用户在设置里一换，合集这边还是老样子。
   */
  tagSource?: "workshop" | "content";
  /** 标签显示语言（中文 / 原文），和 MOD 行一致 */
  tagLang?: "zh" | "en";
}>();

/** 合集内文件是否已全被勾上（勾选框的全选态） */
const allPicked = computed(
  () => props.members.length > 0 && (props.pickedCount ?? 0) >= props.members.length,
);
/** 只勾了一部分：显示半选，提示「这一组里还有没选上的」 */
const somePicked = computed(() => !allPicked.value && (props.pickedCount ?? 0) > 0);

const emit = defineEmits<{
  (e: "toggle"): void;
  (e: "rename"): void;
  (e: "disband"): void;
  (e: "menu", event: MouseEvent): void;
  (e: "open", mod: ModEntry): void;
  (e: "remove-member", mod: ModEntry): void;
  (e: "copy", text: string): void;
  /** 整个合集上移 / 下移一格（成员不能拆开单独挪） */
  (e: "move", delta: number): void;
  /** 合集内上移 / 下移一个成员（合集内加载顺序） */
  (e: "move-member", mod: ModEntry, delta: number): void;
  /**
   * 整个合集启用 / 禁用。
   *
   * 合集行的开关是一次批量操作：把这一整块设成同一个状态。子项本身也能单独开关
   * （展开后的明细里每行一个开关），所以这里只是「全开 / 全关」的快捷方式。
   */
  (e: "toggle-all", enabled: boolean): void;
  /** 勾选 / 取消勾选合集内全部文件 */
  (e: "pick-all", on: boolean): void;
  /**
   * 按住 Ctrl / Cmd 点整行：把整个合集加入 / 移出选择。
   *
   * 以前整行只有「展开 / 收起」一个动作，Ctrl 点也被它吃掉，于是合集没法用
   * Ctrl 点选——只能去点那个小勾选框。这里把修饰键的点击单独抛出去，
   * 由表格按「全选就取消、否则补齐」决定方向。
   */
  (e: "pick-toggle"): void;
  /**
   * 拖动换位。
   *
   * 合集要能拖：它和 MOD 都是加载顺序里的一块，箭头能挪、拖也应该能挪。
   * 原生事件照原样交出去，拼装 dataTransfer 和算槽位都在表格那边做——
   * 合集自己不该知道「顺序表」长什么样。
   */
  (e: "drag", phase: "start" | "over" | "drop" | "leave" | "end", event: DragEvent): void;
  /** 有 MOD 落在这个合集上：加进合集里 */
  (e: "dropped", event: DragEvent): void;
}>();

function moveMember(mod: ModEntry, delta: number) {
  emit("move-member", mod, delta);
}

/**
 * 整行点击。
 *
 * 默认是展开 / 收起；按住 Ctrl / Cmd 时改成「把整个合集加进选择」，和 MOD 行的
 * Ctrl 点选是同一套语义（那边在 ModTable 的 `onRowClick` 里）。不区分的话合集
 * 就只有那个 14px 的勾选框能选，Ctrl 点在整行上只会把明细展开，看着像没反应。
 *
 * Shift 不在这儿处理：连选是按 `mods` 的下标算的，而合集成员不在 `mods` 里，
 * 硬接会算出半截区间；合集要整组选，Ctrl 点已经够了。
 */
function onRowClick(event: MouseEvent | KeyboardEvent) {
  if (event.ctrlKey || event.metaKey) {
    emit("pick-toggle");
    return;
  }
  emit("toggle");
}

/** 加载顺序那一格的文字：`#2–5`（只占一位时退化成 `#2`，没有位次就写「合集」） */
const orderText = computed(() => {
  const span = props.loadSpan;
  if (!span) return "合集";
  return span.end > span.start ? `#${span.start + 1}–${span.end + 1}` : `#${span.start + 1}`;
});

const orderHint = computed(() => {
  const span = props.loadSpan;
  if (!span) return `合集内 ${props.members.length} 个文件连续加载`;
  const range =
    span.end > span.start ? `#${span.start + 1}–${span.end + 1}` : `#${span.start + 1}`;
  return `加载顺序 ${range}：整个合集 ${props.members.length} 个文件连续加载`;
});

/*
 * 展开 / 收起的高度过渡。
 *
 * 明细高度不固定（成员从一两个到几十个），CSS 里写不出终点，只能用 JS 把
 * scrollHeight 拿来当这一帧的 height；动画结束再清掉，之后内容变高（比如 sha1
 * 补算完多出一行提示）不会被固定高度裁掉。
 */
function onExpandEnter(el: Element) {
  const box = el as HTMLElement;
  box.style.height = "0px";
  box.style.opacity = "0";
  // 先把 0 高度吃进一帧，否则这次赋值会和下面的目标值合并，动画根本不发生
  void box.offsetHeight;
  box.style.height = `${box.scrollHeight}px`;
  box.style.opacity = "1";
}

function onExpandAfter(el: Element) {
  const box = el as HTMLElement;
  box.style.height = "";
  box.style.opacity = "";
}

function onExpandLeave(el: Element) {
  const box = el as HTMLElement;
  box.style.height = `${box.scrollHeight}px`;
  box.style.opacity = "1";
  void box.offsetHeight;
  box.style.height = "0px";
  box.style.opacity = "0";
}

const enabledCount = computed(() => props.members.filter((m) => m.enabled).length);
/** 全开会显示为「开」；只要缺一个就是关，点一下把整个合集打开 */
const allEnabled = computed(() => props.members.length > 0 && enabledCount.value === props.members.length);

/**
 * 状态文字，和 MOD 行一样的两个词。
 *
 * 「部分启用」是常态之一（子项可以单独开关），但仍然要写清楚：合集里几个文件
 * 只开了一半时，既不能说「已启用」也不能说「已禁用」，直接说出来最省事。
 */
const stateText = computed(() => {
  if (props.members.length === 0) return "空合集";
  if (enabledCount.value === 0) return "已禁用";
  if (allEnabled.value) return "已启用";
  return "部分启用";
});

/** 具体的分子分母只放在悬停提示里，别占着列宽 */
const stateHint = computed(() => `${enabledCount.value}/${props.members.length} 个文件已启用`);

/**
 * 合集行的标签 = 所有成员标签的并集（去重，保留第一次出现的顺序）。
 *
 * 合集本身没有标签——它是几个 VPK 的组合，能代表它的只有成员各自的分类。
 * 「本地导入」照旧不在这儿显示：那是「从哪来的」，和「创意工坊」一起挂在名字后面。
 * 去重按原始值，不按翻译后的文字：两套标签里的同义项（比如 `地图` 和 `Campaign`）
 * 在后端就是两个值，硬合会丢信息。
 */
const unionTags = computed(() => {
  const seen = new Set<string>();
  const raws: string[] = [];
  for (const mod of props.members) {
    const source = props.tagSource === "content" ? (mod.contentTags ?? []) : (mod.tags ?? []);
    for (const raw of source) {
      if (raw === IMPORT_TAG || seen.has(raw)) continue;
      seen.add(raw);
      raws.push(raw);
    }
  }
  return labeledTags(raws, props.tagLang ?? "zh");
});
</script>

<template>
  <div
    :data-file="rowKey"
    class="row group-row"
    :class="{
      open: expanded,
      picked: allPicked,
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
    :aria-label="`合集 ${group.name}`"
    :title="`${group.name} · 点开看合集内每个文件，Ctrl 点选整个合集，右键有更多操作`"
    @click="onRowClick"
    @keydown.enter.prevent="onRowClick"
    @contextmenu="emit('menu', $event)"
    @dragstart="emit('drag', 'start', $event)"
    @dragover="emit('drag', 'over', $event)"
    @drop="emit('drag', 'drop', $event)"
    @dragleave="emit('drag', 'leave', $event)"
    @dragend="emit('drag', 'end', $event)"
  >
    <!-- 勾选框：勾的是「合集内这几个文件」，和单个 MOD 的勾选是同一份 selected，
         所以批量删除、检查更新这些按文件走的操作能直接复用到整个合集 -->
    <div class="cell col-pick" @click.stop>
      <input
        v-if="members.length"
        type="checkbox"
        class="pick-box"
        :checked="allPicked"
        :indeterminate.prop="somePicked"
        :aria-label="`选择合集「${group.name}」里的 ${members.length} 个文件`"
        :title="allPicked ? '取消勾选合集内全部文件' : '勾选合集内全部文件'"
        @change="emit('pick-all', !allPicked)"
      />
    </div>

    <div class="cell name-cell">
      <span class="cover group-box">
        <Icon name="package" :size="16" />
      </span>
      <span class="name-text">
        <span class="name-line">
          <span class="name" :title="group.name">{{ group.name }}</span>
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
      <!-- 徽章放在名称块外面：名称是两行，挂在第一行上会跟右侧「体积」错半行，
           放在 name-cell 里由 flex 居中，才和体积数字在同一水平线上 -->
      <span class="mini group-tag" title="合集：这些 VPK 必须一起用">合集</span>
    </div>

    <div class="cell col-size num">{{ formatBytes(totalBytes) }}</div>
    <div class="cell col-tags">
      <div class="tag-wrap">
        <span
          v-for="(tag, i) in unionTags.slice(0, 2)"
          :key="tag.raw"
          class="tag"
          :class="{ 'tag-x': i > 0 }"
          :title="tag.raw"
        >
          {{ tag.label }}
        </span>
        <span
          v-if="unionTags.length > 2"
          class="tag more"
          :title="unionTags
            .slice(2)
            .map((t) => t.label)
            .join('、')"
        >
          +{{ unionTags.length - 2 }}
        </span>
        <span v-if="!unionTags.length" class="faint">—</span>
      </div>
    </div>
    <!-- 和 MOD 行同一套：文字 + 开关。文字说的是整个合集的状态（成员一律跟着走），
         不写「2/3 启用」那种计数——那是合集详情里的事 -->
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
        :title="`整个合集启用 / 禁用（${members.length} 个文件一起）`"
        @update:model-value="emit('toggle-all', $event)"
      />
    </div>
    <!-- 加载顺序：整个合集占一格。上移/下移把这一整块连同成员一起挪，
         合集内成员的先后由展开后的明细里调 -->
    <div class="cell col-rank" @click.stop>
      <div v-if="rank !== null && rank !== undefined" class="rank-ctrl">
        <span class="rank-num" :title="orderHint">{{ orderText }}</span>
        <button
          class="rank-btn"
          title="整个合集上移（提高加载优先级）"
          :disabled="canUp === false"
          @click="emit('move', -1)"
        >
          <Icon name="arrowUp" :size="12" />
        </button>
        <button
          class="rank-btn"
          title="整个合集下移（降低加载优先级）"
          :disabled="canDown === false"
          @click="emit('move', 1)"
        >
          <Icon name="arrowDown" :size="12" />
        </button>
      </div>
      <span v-else class="rank-plain" :title="orderHint">{{ orderText }}</span>
    </div>
    <div class="cell col-act" @click.stop>
      <button class="icon-btn always" :title="expanded ? '收起成员' : '展开成员'" @click="emit('toggle')">
        <Icon name="chevronRight" :size="15" />
      </button>
      <button class="icon-btn always" title="重命名合集" @click="emit('rename')">
        <Icon name="pencil" :size="14" />
      </button>
      <button class="icon-btn always danger" title="解散合集（不动 vpk 文件）" @click="emit('disband')">
        <Icon name="trash" :size="14" />
      </button>
    </div>
  </div>

  <Transition
    name="g-slide"
    @enter="onExpandEnter"
    @after-enter="onExpandAfter"
    @leave="onExpandLeave"
    @after-leave="onExpandAfter"
  >
    <div v-if="expanded" class="row group-expand">
      <div class="g-clip">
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
    </div>
  </Transition>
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

/* 合集内文件全被勾上：和 MOD 行选中时同一个底色，一眼看出「这整个合集都在选里」 */
.group-row.picked {
  background: linear-gradient(var(--accent-soft), var(--accent-soft)), var(--panel);
}

.cell {
  min-width: 0;
}

.col-pick {
  display: grid;
  place-items: center;
}

.pick-box {
  width: 14px;
  height: 14px;
  accent-color: var(--accent);
  cursor: pointer;
}

.name-cell {
  display: flex;
  align-items: center;
  gap: 9px;
}

/* 合集图标：和文件夹卡一个语言（强调色淡底），但图标是「包」不是文件夹——
   文件夹是分类，合集是「一整套」 */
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
  /* 名字吃掉剩余宽度，右侧「合集」标签就落在 WORKSHOP 那一列上 */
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
  flex: 0 0 auto;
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
  font-variant-numeric: tabular-nums;
  /* `#2–5` 不能被折成两行——这一格只有 78px，折行会把行高顶起来 */
  white-space: nowrap;
}

/* 和 MOD 行那套上下箭头一模一样：两处都是「加载顺序」，长得不该有两套 */
.rank-ctrl {
  display: flex;
  align-items: center;
  gap: 3px;
}

.rank-num {
  /* 位次区间的写法 `#2–5` 比单个数字宽，用 min-width 保住单个数字的对齐，
     又不会被写死成 20px 把范围挤出去 */
  min-width: 20px;
  font-size: 11.5px;
  font-weight: 600;
  color: var(--text-2);
  font-variant-numeric: tabular-nums;
  white-space: nowrap;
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

/* 合集的操作按钮常显：合集没有「悬停才出现操作」的必要，它本来就是个容器 */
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

/* 拖 MOD 进来：整行铺一层强调色，比一条线更清楚「松手就进这个合集」 */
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

/* 展开的明细：跨满整行，底色压暗一档表示这是合集的内部。
   padding 挪到内层 .g-clip：外层要参与高度动画，自己带 padding 时 height:0
   也还剩二十几像素，收起时那一条细缝一直在 */
.group-expand {
  display: block;
  /* 外层 .row 是 7 列的 grid，明细块必须跨满整行：只占第一列（22px）时，
     它会按内容的最小宽度往右溢出，右边那几颗操作按钮就被父级的 overflow 裁掉了 */
  grid-column: 1 / -1;
  min-height: 0;
  padding: 0;
  overflow: hidden;
  background: var(--panel);
  border-bottom: 1px solid var(--line-soft);
  cursor: default;
  transition:
    height 0.22s cubic-bezier(0.22, 0.61, 0.36, 1),
    opacity 0.16s ease;
}

.g-clip {
  /* 左右和普通行的 12px 内边距对齐：明细表的右边线不该比上面那行的按钮更靠里 */
  padding: 10px 12px 12px;
}

.group-expand:hover {
  background: var(--panel);
}

.faint {
  color: var(--text-3);
}

/* 标签列：和 MOD 行（ModTable.vue）同一副样子。那边是 scoped 样式，落不到
   子组件里，所以这里照抄一份——改一处记得改另一处。 */
.tag-wrap {
  display: flex;
  align-items: center;
  gap: 4px;
  min-width: 0;
  overflow: hidden;
}

.tag {
  flex: 0 1 auto;
  max-width: 74px;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  font-size: 10px;
  padding: 1px 6px;
  border-radius: 4px;
  color: var(--text-2);
  background: var(--fill);
  border: 1px solid var(--border);
}

.tag.more {
  flex: 0 0 auto;
  color: var(--text-3);
}

.num {
  font-variant-numeric: tabular-nums;
}
</style>
