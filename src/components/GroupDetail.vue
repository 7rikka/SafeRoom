<script setup lang="ts">
import { computed } from "vue";
import Icon from "./Icon.vue";
import ToggleSwitch from "./ToggleSwitch.vue";
import { useLibrary } from "@/composables/useLibrary";
import { IMPORT_TAG, translateTag } from "@/tags";
import { formatBytes, formatDate } from "@/utils";
import type { ModEntry, ModGroup } from "@/types";

/**
 * 合集的成员明细：合集内加载顺序、名称、标签、大小、来源、版本、发布、sha1。
 *
 * 表格视图和卡片视图都展开这块，所以单独抽出来——两边的合集外壳长得不一样，
 * 但「合集里到底有哪几个文件、谁先加载」这件事必须显示得一模一样。
 *
 * 以前这里有一列「文件名」（`2927231410/2927231410.vpk`）：一串数字 ID 又长又
 * 占地方，把右边的操作按钮挤出了格子。文件名在详情面板里能看到，这一列改成
 * 更有用的标签。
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
 * 子项自己就是一条 MOD 记录，启停走的是同一套（启用 = 装进游戏 addons，
 * 禁用 = 从 addons 撤掉并删掉 addonlist 里那条）。
 * 从前这里禁止单独开关，理由是「分包地图缺一块会报错」——但库外的工具（游戏内
 * 菜单、别的管理器）本来就改得动，界面上锁着只会让人以为坏了。现在照实给，
 * 缺部件的风险由用户自己判断，「全部启用 / 全部禁用」就在表头上。
 */
const { isBusy, toggle, setGroupEnabled, displayTitle, tagLang, tagSource } = useLibrary();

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

/**
 * 这一行显示哪些标签：跟主表同一口径，只挑设置里选的那一套（工坊 / 内容）。
 *
 * 「本地导入」不在这儿——它是「这 MOD 从哪来的」，和 WORKSHOP 同级，放「来源」列。
 */
function tagsOf(mod: ModEntry): { raw: string; label: string }[] {
  const source = tagSource.value === "content" ? (mod.contentTags ?? []) : (mod.tags ?? []);
  return source
    .filter((raw) => raw !== IMPORT_TAG)
    .map((raw) => ({ raw, label: translateTag(raw, tagLang.value) }));
}

/** 来源：工坊下载的标 WORKSHOP，其余（本地文件、早期导入）标本地 */
function sourceLabel(mod: ModEntry): string {
  return mod.isWorkshop ? "WORKSHOP" : "本地";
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
        合集的子项可以单独启用 / 禁用；整套一起用（分包地图）时要全开。顺序即加载先后。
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
          <th class="c-rank" title="合集内的加载顺序：数字小的先加载">顺序</th>
          <th class="c-name">名称</th>
          <th class="c-tags">标签</th>
          <th class="c-size">大小</th>
          <th class="c-src">来源</th>
          <th class="c-ver">版本</th>
          <th class="c-date">发布</th>
          <th class="c-sha">sha1</th>
          <th class="c-on">启用</th>
          <th class="c-act"></th>
        </tr>
      </thead>
      <tbody>
        <tr v-for="(mod, index) in members" :key="mod.fileName" :class="{ off: !mod.enabled }">
          <!-- 合集内顺序 = 合集内加载顺序：分包地图的 part 先后就靠这一列 -->
          <td class="c-rank">
            <span class="g-rank" :title="`合集内第 ${index + 1} 个加载`">{{ index + 1 }}</span>
          </td>
          <td class="c-name">
            <!-- 这一格必须是 flex 行：名字是行内块，长中文名在表格里会被当成一个
                 不可拆的原子块，撑破单元格后整块被裁掉，只剩一个省略号接在序号后面
                 （名字看着像没了）。交给 flex 分配宽度，名字才能按剩余空间正常截断 -->
            <div class="n-wrap">
              <button class="link" :title="nameOf(mod)" @click="emit('open', mod)">
                {{ nameOf(mod) }}
              </button>
              <span
                v-if="mod.versions > 1"
                class="mini many"
                :title="`库里还有同名的其它版本（共 ${mod.versions} 份）`"
              >
                多版本
              </span>
            </div>
          </td>
          <td class="c-tags">
            <div class="tag-wrap">
              <span v-for="tag in tagsOf(mod).slice(0, 2)" :key="tag.raw" class="tag" :title="tag.raw">
                {{ tag.label }}
              </span>
              <span
                v-if="tagsOf(mod).length > 2"
                class="tag more"
                :title="tagsOf(mod).slice(2).map((t) => t.label).join('、')"
              >
                +{{ tagsOf(mod).length - 2 }}
              </span>
              <span v-if="!tagsOf(mod).length" class="faint">—</span>
            </div>
          </td>
          <td class="c-size num">{{ formatBytes(mod.sizeBytes) }}</td>
          <td class="c-src">
            <span
              class="mini"
              :class="mod.isWorkshop ? 'workshop' : 'local'"
              :title="mod.isWorkshop ? '从创意工坊下载' : '本地文件（导入或手动放入）'"
            >
              {{ sourceLabel(mod) }}
            </span>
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
          <td colspan="10" class="g-empty">这个合集里没有还能找到的文件了。</td>
        </tr>
      </tbody>
    </table>
  </div>
</template>

<style scoped>
.g-detail {
  width: 100%;
  /* 明细表自己的宽度档位：它比主表窄（缩在合集行下面），按视口算会算错 */
  container: gdetail / inline-size;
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

/* 列宽：名称列**不写宽度**，让它吃掉所有剩下的宽度。其余几列按内容定死，
   全部用 px —— fixed 布局里百分比 + px 混用、总和又不到 100% 时，浏览器会把
   余量按比例摊回那几列，宽度就不受控了。

   从前「操作」列也是这样算出来 76px 的，但整张表比容器宽，右边那三颗按钮被
   挤到格子外、被 overflow: hidden 裁掉——所以合集行的明细块要跨满整行
   （见 GroupRow.vue 的 .group-expand），列宽也一律按内容给。

   下面每条都带 `.g-table ` 前缀：`.g-table td { padding: 5px 6px }` 是 (0,1,1)，
   单个类名 (0,1,0) 压不动它，内边距的调整会整条失效（操作列因此多出 12px，
   三颗按钮正好被挤出格子）。 */
.g-table .c-rank {
  width: 38px;
  padding-right: 0;
}

.c-name {
  width: auto;
}

/* 标签列：两个胶囊 + 「+N」，132px 够两三个字的中文标签 */
.g-table .c-tags {
  width: 132px;
  padding-left: 4px;
}

/* 「1.8 MB」这种：62px 够放，右对齐让数字竖着能对上。
   表头也跟着右对齐（`.g-table th` 那条把 text-align 固定成 left，所以要带 th 提优先级），
   否则「大小」两个字贴在左沿、数字贴右沿，看着像两列 */
.g-table .c-size {
  width: 66px;
  padding-left: 2px;
  padding-right: 4px;
  text-align: right;
}

/* WORKSHOP 是七个字母，9px 字号 + 左右 5px 内边距 ≈ 66px，给 76 不至于贴边 */
.g-table .c-src {
  width: 78px;
  padding-left: 4px;
  padding-right: 4px;
}

/* 版本就写 1.0 这种两三个字符，48px 够放下，表头「版本」也不会折行 */
.g-table .c-ver {
  width: 48px;
  padding-left: 4px;
  padding-right: 4px;
}

/* 日期是 `2022-11-04 12:10` 这种十六个字符，116px 里正好不截断 */
.c-date {
  width: 116px;
}

.c-sha {
  width: 104px;
}

/* 单行开关那一列：开关本身 30px 宽，左右各留 2px 就够。
   选择器带上 .g-table：`.g-table th` 那条把 text-align 固定成 left，单靠 .c-on
   压不住它，表头就会和下面居中的开关错开半格 */
.g-table .c-on {
  width: 44px;
  padding: 5px 2px;
  text-align: center;
}

/* 三颗小按钮（合集内上移/下移、移出）并排：3×20 + 2×3 的间距 = 66px，
   加右边 4px 内边距，72px 就够，76px 的格子还有富余 */
.g-table .c-act {
  width: 76px;
  padding-left: 0;
  padding-right: 4px;
  text-align: right;
  white-space: nowrap;
}

/* 窄下来先砍最没人看的：发布日期 → sha1 → 版本。标签、大小、来源、顺序这些都留着 ——
   它们才是「这一份是干什么的、装没装、多大」的答案。

   这三个数不是拍脑袋来的，是按「名称列至少留 190px」反推的：
   - 定宽列合计 482px（顺序 38 + 标签 132 + 大小 66 + 来源 78 + 版本 48 + 启用 44 + 操作 76）
   - 加发布日期 116 → 598；再加 sha1 104 → 702
   于是全放得下的最低宽度是 702 + 190 = 892，藏掉日期是 598 + 190 = 788，
   再藏掉 sha1 是 482 + 190 = 672，取整成 890 / 780 / 670。

   ⚠️ 这里的 px 是**布局**尺寸，不是视觉尺寸：界面字号是 `html { zoom: 1.25 }`
   （见 utils.uiZoom），1320px 的窗口下这块明细的 offsetWidth 只有 719，而
   `getBoundingClientRect().width` 会乘上 zoom 报 899。断点按布局尺寸写才对得上
   CSS 里的列宽，按 rect 的数值写会把三列全藏掉。 */
@container gdetail (max-width: 890px) {
  .c-date {
    display: none;
  }
}

@container gdetail (max-width: 780px) {
  .c-sha {
    display: none;
  }
}

@container gdetail (max-width: 670px) {
  .c-ver {
    display: none;
  }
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

/* 名称格内的一行：名字 + 「多版本」。名字占住剩下所有宽度，
   宽度不够时在格子右沿截断——不能让名字自己按内容撑开（长中文会整块被裁） */
.n-wrap {
  display: flex;
  align-items: center;
  min-width: 0;
}

.link {
  /* 0 1 auto：名字按内容宽度排，宽度不够时才收缩（收缩了才有省略号）。
     写成 1 1 auto 的话名字会把整格撑满，「多版本」标签被推到格子最右边、
     跟名字隔着一大片空白，看着像另一个字段 */
  flex: 0 1 auto;
  min-width: 0;
  padding: 0;
  border: 0;
  background: transparent;
  color: var(--text);
  font-size: 11.5px;
  cursor: pointer;
  text-align: left;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

/* 「多版本」小标签不参与收缩，被挤掉的应该是名字而不是它 */
.n-wrap .mini {
  flex: 0 0 auto;
}

.link:hover {
  color: var(--accent);
}

/* 标签胶囊：和主表（ModTable.vue）同一副样子。那边是 scoped 样式，落不到子组件里，
   所以这里照抄一份——改一处记得改另一处。 */
.tag-wrap {
  display: flex;
  align-items: center;
  gap: 4px;
  min-width: 0;
  overflow: hidden;
}

.tag {
  flex: 0 1 auto;
  max-width: 58px;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  font-size: 9.5px;
  padding: 1px 5px;
  border-radius: 4px;
  color: var(--text-2);
  background: var(--fill);
  border: 1px solid var(--border);
}

.tag.more {
  flex: 0 0 auto;
  color: var(--text-3);
}

/* 来源 / 多版本的小胶囊，同样是主表那副样子 */
.mini {
  flex: 0 0 auto;
  display: inline-flex;
  align-items: center;
  height: 15px;
  padding: 0 5px;
  border-radius: 4px;
  font-size: 9px;
  font-weight: 600;
  letter-spacing: 0.2px;
  border: 1px solid transparent;
  white-space: nowrap;
}

.mini.many {
  margin-left: 4px;
  color: var(--text-2);
  background: var(--fill-soft);
  border-color: var(--border-strong);
  letter-spacing: 0;
}

.mini.workshop {
  color: var(--info-text);
  background: var(--info-soft);
  border-color: var(--info-line);
}

.mini.local {
  color: var(--text-2);
  background: var(--fill-soft);
  border-color: var(--border-strong);
  letter-spacing: 0;
}

.mono {
  font-size: 10.5px;
}

.num {
  font-size: 11.5px;
  color: var(--text-2);
  font-variant-numeric: tabular-nums;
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
  min-width: 16px;
  height: 16px;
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
