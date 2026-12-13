<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref } from "vue";
import Icon from "./Icon.vue";
import type { QcIssue, QcRefFile, QcRefKind, QcReport } from "@/types";
import { formatBytes, formatRelative } from "@/utils";

/**
 * 质检结果详情。
 *
 * 抽屉里只留一个入口按钮：结论（能生效 / 有毛病 / 装了没用）一句话就能看完，
 * 但「为什么」往往是一串路径样例，铺在抽屉里会把下面的指纹、完整信息挤到很远，
 * 所以明细搬到这里，一次看全。
 *
 * 只读 `report`，不自己发请求——重跑走抽屉那边的 `runQc`，免得两处各存一份结论。
 */
const props = defineProps<{
  /** 当前这份文件的质检报告；null = 还没质检过 */
  report: QcReport | null;
  /** 正在重跑质检 */
  busy: boolean;
  /** 详情还在读 VPK 目录树，报告可能马上就有 */
  loading?: boolean;
  /** 面板标题（MOD 名），用来告诉你查的是哪一个 */
  title: string;
  /** 包内文件名，多版本时同一组有几份，得写清 */
  file: string;
}>();

const emit = defineEmits<{
  (e: "close"): void;
  (e: "rerun"): void;
}>();

const verdictText = computed(() => {
  switch (props.report?.verdict) {
    case "invalid":
      return "装了不生效";
    case "warn":
      return "能用，但有毛病";
    case "ok":
      return "能正常生效";
    default:
      return "未质检";
  }
});

const verdictNote = computed(() => {
  switch (props.report?.verdict) {
    case "invalid":
      return "游戏一个文件都不会读，装进去等于没装。";
    case "warn":
      return "主体能被读到，但下面这些问题值得看一眼。";
    case "ok":
      return "包内路径都对得上，游戏会正常读取。";
    default:
      return "";
  }
});

/**
 * 计数格：只有 `会生效 / 总数` 和体积永远显示。
 *
 * 其余几项为 0 时一律不显示——一排「说明 0 · 工程 0 · 压缩包 0」既占地方，
 * 又让人以为这个包有那些毛病。
 */
/**
 * 「会生效 x / y」里的分母。
 *
 * `addoninfo.txt`、`addonimage.*`、`thumbs.db` 这类元数据每个包都有，游戏只在
 * 「附加内容」列表里用它们显示标题和缩略图，不该拉低这个比例——否则一个干净的
 * 包也会看着像有文件没生效。
 */
const contentFiles = computed(() => {
  const c = props.report?.counts;
  if (!c) return 0;
  return Math.max(0, c.fileCount - c.meta);
});

const stats = computed(() => {
  const c = props.report?.counts;
  if (!c) return [];
  const out: Array<{ label: string; value: string; tone?: "warn" | "bad" }> = [
    { label: "会生效", value: `${c.live} / ${contentFiles.value}` },
    { label: "解包体积", value: formatBytes(c.bytes) },
  ];
  if (c.aux > 0) out.push({ label: "说明/截图", value: String(c.aux) });
  if (c.source > 0) out.push({ label: "工程文件", value: String(c.source), tone: "warn" });
  if (c.wrapped > 0) out.push({ label: "压缩包", value: String(c.wrapped), tone: "bad" });
  if (c.nested > 0) out.push({ label: "多套一层", value: String(c.nested), tone: "bad" });
  if (c.typo > 0) out.push({ label: "路径不规范", value: String(c.typo), tone: "warn" });
  if (c.modelRefs > 0) {
    const unused = c.typo - c.modelRefs;
    out.push({
      label: "其中在用 / 没用",
      value: `${c.modelRefs} / ${unused}`,
      tone: unused > 0 ? "warn" : undefined,
    });
  }
  if (c.foreign > 0) out.push({ label: "游戏不读", value: String(c.foreign) });
  if (c.redundant > 0) {
    out.push({ label: "冗余文件", value: String(c.redundant), tone: "warn" });
  }
  return out;
});

/**
 * 冗余文件也按问题卡片列出来，和别的发现放在一起。
 * 它不影响「能不能生效」，所以是 info 级；只把 graph.redundant 的路径铺进 samples，
 * 卡片本身沿用已有的「一行一个 + 超高滚动」样式。
 */
const displayIssues = computed<QcIssue[]>(() => {
  const list = [...(props.report?.issues ?? [])];
  const redundant = props.report?.graph?.redundant ?? [];
  if (redundant.length) {
    list.push({
      code: "redundant-files",
      level: "info",
      title: "冗余文件",
      detail: `这些文件没有任何其他文件引用，装进去也不会被游戏读取（共 ${redundant.length} 个）。地图、战役清单、脚本入口和模型配套文件已排除；只是占空间，不影响生效。`,
      count: redundant.length,
      samples: redundant,
    });
  }
  return list;
});
const issueCount = computed(() => displayIssues.value.length);

/* ---------- 详细页签：目录树 + 引用关系 ---------- */

type Tab = "basic" | "detail";
const tab = ref<Tab>("basic");

/**
 * 把扁平的包内路径折成目录树。
 * 目录在前、文件在后，各自按名字排，方便一层层点下去。
 */
interface TreeNode {
  name: string;
  path: string;
  folder: boolean;
  file?: QcRefFile;
  children: TreeNode[];
}

const tree = computed<TreeNode[]>(() => {
  const root: TreeNode[] = [];
  const dirs = new Map<string, TreeNode>();
  for (const f of props.report?.graph?.files ?? []) {
    const parts = f.path.split("/");
    let level = root;
    let prefix = "";
    parts.forEach((part, i) => {
      const isFile = i === parts.length - 1;
      const nodePath = isFile ? f.path : (prefix ? `${prefix}${part}/` : `${part}/`);
      let node = level.find((n) => n.name === part && n.folder === !isFile);
      if (!node) {
        node = { name: part, path: nodePath, folder: !isFile, children: [] };
        if (isFile) node.file = f;
        level.push(node);
        if (!isFile) dirs.set(nodePath, node);
      }
      if (!isFile) {
        prefix = nodePath;
        level = node.children;
      }
    });
  }
  const sort = (nodes: TreeNode[]) => {
    nodes.sort((a, b) => (a.folder === b.folder ? a.name.localeCompare(b.name) : a.folder ? -1 : 1));
    nodes.forEach((n) => sort(n.children));
  };
  sort(root);
  return root;
});

/** 展开的目录集合，默认把第一层全展开 */
const expanded = ref<Set<string>>(new Set());
const expandedOnce = ref(false);
function expandTopLevel() {
  if (expandedOnce.value) return;
  expandedOnce.value = true;
  tree.value.forEach((n) => n.folder && expanded.value.add(n.path));
}
const visibleRows = computed(() => {
  expandTopLevel();
  const rows: Array<{ node: TreeNode; depth: number }> = [];
  const walk = (nodes: TreeNode[], depth: number) => {
    for (const n of nodes) {
      rows.push({ node: n, depth });
      if (n.folder && expanded.value.has(n.path)) walk(n.children, depth + 1);
    }
  };
  walk(tree.value, 0);
  return rows;
});

function toggleFolder(path: string) {
  if (expanded.value.has(path)) expanded.value.delete(path);
  else expanded.value.add(path);
}

/** 当前选中的文件 */
const selectedPath = ref<string | null>(null);
const selectedFile = computed<QcRefFile | null>(
  () => props.report?.graph?.files.find((f) => f.path === selectedPath.value) ?? null,
);
function selectFile(f: QcRefFile) {
  selectedPath.value = f.path;
}

/** 选中的文件引用了谁 / 被谁引用 */
const outEdges = computed(() => {
  const key = selectedFile.value?.key;
  return (props.report?.graph?.edges ?? []).filter((e) => e.from === key);
});
const inEdges = computed(() => {
  const key = selectedFile.value?.key;
  return (props.report?.graph?.edges ?? []).filter((e) => e.to === key);
});

/**
 * MDL → 同名 VVD / VTX / PHY / ANI 是按文件名隐式配对的。
 * 后端已经有了 companion 边，这里把它们折成「同一套」，让 MDL 也不再是孤零零一行：
 * MDL 标「主件」，其余标「配套」，点任意一个都能在右侧看到整套并互相跳过去。
 */
interface CompanionSet {
  model: string;
  members: string[];
}
const companionSets = computed(() => {
  const byModel = new Map<string, CompanionSet>();
  const byMember = new Map<string, CompanionSet>();
  for (const e of props.report?.graph?.edges ?? []) {
    if (e.kind !== "companion" || !e.resolved) continue;
    let set = byModel.get(e.from);
    if (!set) {
      set = { model: e.from, members: [e.from] };
      byModel.set(e.from, set);
    }
    if (!set.members.includes(e.to)) set.members.push(e.to);
  }
  for (const set of byModel.values()) {
    set.members = [set.model, ...set.members.filter((m) => m !== set.model).sort()];
    for (const m of set.members) byMember.set(m, set);
  }
  return { byModel, byMember };
});

const pathByKey = computed(() => {
  const m = new Map<string, string>();
  for (const f of props.report?.graph?.files ?? []) m.set(f.key, f.path);
  return m;
});

function setForFile(f: QcRefFile | undefined): CompanionSet | null {
  return f ? companionSets.value.byMember.get(f.key) ?? null : null;
}
function isModelHost(f: QcRefFile | undefined | null): boolean {
  return !!f && setForFile(f)?.model === f.key;
}
function setTitle(f: QcRefFile | undefined): string {
  const set = setForFile(f);
  if (!set) return "";
  const paths = set.members.map((k) => pathByKey.value.get(k) ?? k).join(" / ");
  return `同一套（${set.members.length}）：${paths}`;
}
function selectByKey(key: string) {
  const f = props.report?.graph?.files.find((x) => x.key === key);
  if (f) selectFile(f);
}
const selectedSet = computed<CompanionSet | null>(
  () => (selectedFile.value && setForFile(selectedFile.value)) ?? null,
);

const refKindText: Record<QcRefKind, string> = {
  vmtTexture: "材质贴图",
  mdlTexture: "模型贴图",
  scriptPath: "脚本引用",
  resImage: "界面图片",
  companion: "配套文件",
  bspTexture: "地图贴图",
};

const categoryText: Record<string, string> = {
  live: "会生效",
  meta: "元数据",
  aux: "说明/截图",
  source: "工程文件",
  wrapped: "压缩包",
  nested: "多套一层",
  typo: "路径不规范",
  foreign: "游戏不读",
};

function onKey(e: KeyboardEvent) {
  if (e.key === "Escape") emit("close");
}

onMounted(() => window.addEventListener("keydown", onKey));
onUnmounted(() => window.removeEventListener("keydown", onKey));
</script>

<template>
  <Teleport to="body">
    <Transition name="ovl">
      <div class="overlay qc-overlay" @click.self="emit('close')">
        <div class="dialog qc-box" role="dialog" aria-modal="true" aria-label="质检结果">
          <header class="qc-head">
            <div class="qc-head-text">
              <h3>质检结果</h3>
              <p class="qc-file" :title="title">
                {{ title }}<span class="mono qc-name"> · {{ file }}</span>
              </p>
            </div>
            <button class="icon-btn" title="关闭 (Esc)" @click="emit('close')">
              <Icon name="x" :size="16" />
            </button>
          </header>

          <!-- 基础 / 详细 页签 -->
          <div class="qc-tabs">
            <button class="qc-tab" :class="{ active: tab === 'basic' }" @click="tab = 'basic'">基础</button>
            <button class="qc-tab" :class="{ active: tab === 'detail' }" @click="tab = 'detail'">
              详细
              <span v-if="report?.graph?.redundant.length" class="qc-tab-badge">
                {{ report.graph.redundant.length }}
              </span>
            </button>
          </div>

          <div v-show="tab === 'basic'" class="qc-body">
            <template v-if="report">
              <div class="qc-verdict" :class="report.verdict">
                <span class="qc-badge">{{ verdictText }}</span>
                <span class="qc-when">
                  {{ report.counts.live }} / {{ contentFiles }} 个文件会被游戏读取
                  · {{ formatRelative(report.checkedAt) }}
                </span>
              </div>
              <p class="qc-note">{{ verdictNote }}</p>

              <div class="qc-stats">
                <div v-for="s in stats" :key="s.label" class="qc-stat" :class="s.tone">
                  <span class="qc-stat-label">{{ s.label }}</span>
                  <span class="qc-stat-value mono">{{ s.value }}</span>
                </div>
              </div>

              <p v-if="issueCount" class="qc-section">
                发现 {{ issueCount }} 项
              </p>
              <ul v-if="issueCount" class="qc-issues">
                <li
                  v-for="issue in displayIssues"
                  :key="issue.code"
                  class="qc-issue"
                  :class="`qc-${issue.level}`"
                >
                  <div class="qc-issue-head">
                    <i class="qc-dot" />
                    <span class="qc-title">{{ issue.title }}</span>
                    <span v-if="issue.count" class="qc-count mono">{{ issue.count }}</span>
                  </div>
                  <p class="qc-issue-detail">{{ issue.detail }}</p>
                  <ul v-if="issue.samples.length" class="qc-samples mono">
                    <li v-for="sample in issue.samples" :key="sample" :title="sample" class="qc-sample">
                      {{ sample }}
                    </li>
                  </ul>
                </li>
              </ul>
              <p v-else class="qc-empty-note">没有发现问题。</p>
            </template>

            <p v-else class="qc-placeholder">
              {{ loading ? "正在读取 VPK 目录树…" : "这个包还没有质检记录。" }}
            </p>
          </div>

          <!-- 详细：左边目录树，右边选中文件的引用关系 -->
          <div v-show="tab === 'detail'" class="qc-detail">
            <template v-if="report?.graph?.files.length">
              <div class="qc-detail-bar">
                <span>
                  共 {{ report.graph.files.length }} 个文件
                  · {{ report.graph.edges.length }} 条引用
                  · <b class="qc-overrides-text">{{ report.graph.overrides }} 个覆盖原版</b>
                  · <b class="qc-redundant-text">{{ report.graph.redundant.length }} 个冗余</b>
                  <span
                    v-if="report.graph.truncated"
                    class="qc-graph-partial"
                    :title="`${report.graph.skipped} 个文件太大没解析，冗余数字只能当下限看`"
                  >
                    （不完整）
                  </span>
                </span>
                <span class="qc-legend">
                  <i class="qc-legend-dot overrides" />覆盖
                  <i class="qc-legend-dot referenced" />引用
                  <i class="qc-legend-dot model" />主件
                  <i class="qc-legend-dot companion" />配套
                  <i class="qc-legend-dot redundant" />冗余
                  <i class="qc-legend-dot missing" />目标缺失
                </span>
              </div>
              <div class="qc-detail-panes">
                <div class="qc-tree">
                  <button
                    v-for="row in visibleRows"
                    :key="row.node.path"
                    class="qc-tree-row"
                    :class="{
                      folder: row.node.folder,
                      selected: !row.node.folder && row.node.path === selectedPath,
                      'in-set': !!setForFile(row.node.file),
                      'model-host': isModelHost(row.node.file),
                      companion: !!row.node.file?.companion,
                      redundant: !!row.node.file?.redundant,
                    }"
                    :title="setForFile(row.node.file) ? `${row.node.path}\n${setTitle(row.node.file)}` : row.node.path"
                    :style="{ paddingLeft: `${8 + row.depth * 15}px` }"
                    @click="row.node.folder ? toggleFolder(row.node.path) : selectFile(row.node.file!)"
                  >
                    <span class="qc-tree-caret">{{ row.node.folder ? (expanded.has(row.node.path) ? "▾" : "▸") : "" }}</span>
                    <span class="qc-tree-name">{{ row.node.name }}</span>
                    <span class="qc-tags">
                      <span
                        v-if="row.node.file?.overrides"
                        class="qc-tag overrides"
                        :title="`覆盖原版：${row.node.file.overridesIn ?? '原版'}`"
                      >
                        覆盖
                      </span>
                      <span
                        v-if="row.node.file && row.node.file.referenced > 0 && !row.node.file.companion"
                        class="qc-tag referenced"
                        :title="`被 ${row.node.file.referenced} 个文件引用`"
                      >
                        引用
                      </span>
                      <span v-if="isModelHost(row.node.file)" class="qc-tag model" :title="setTitle(row.node.file)">
                        主件 · {{ setForFile(row.node.file)?.members.length }}
                      </span>
                      <span v-else-if="row.node.file?.companion" class="qc-tag companion" :title="setTitle(row.node.file)">配套</span>
                      <span v-if="row.node.file?.redundant" class="qc-tag redundant" title="没有任何文件引用它">冗余</span>
                    </span>
                  </button>
                </div>

                <div class="qc-refpanel">
                  <template v-if="selectedFile">
                    <div class="qc-ref-head">
                      <p class="qc-ref-path mono">{{ selectedFile.path }}</p>
                      <div class="qc-ref-badges">
                        <span class="qc-ref-badge">{{ categoryText[selectedFile.category] ?? selectedFile.category }}</span>
                        <span class="qc-ref-badge mono">{{ formatBytes(selectedFile.bytes) }}</span>
                        <span v-if="selectedFile.overrides" class="qc-ref-badge overrides">覆盖原版</span>
                        <span v-if="selectedFile.referenced > 0" class="qc-ref-badge referenced">
                          被引用 {{ selectedFile.referenced }}
                        </span>
                        <span v-if="isModelHost(selectedFile)" class="qc-ref-badge model">模型主件</span>
                        <span v-else-if="selectedFile.companion" class="qc-ref-badge companion">配套文件</span>
                        <span v-if="selectedFile.redundant" class="qc-ref-badge redundant">冗余</span>
                      </div>
                      <p v-if="selectedFile.overrides" class="qc-ref-note qc-ref-note-ok">
                        <b>覆盖原版：</b>官方游戏里本来就有 <code>{{ selectedFile.path }}</code>
                        （{{ selectedFile.overridesIn ?? "原版" }}）。装进 addons 后这一份会顶掉官方文件，
                        游戏读的是它；想让原版效果回来，就别装这个包、或把这条从包里删掉。
                      </p>
                      <p v-if="isModelHost(selectedFile)" class="qc-ref-note">
                        模型主件：同名 <code>.vvd</code> / <code>.dx90.vtx</code> / <code>.dx80.vtx</code> /
                        <code>.sw.vtx</code> / <code>.phy</code> / <code>.ani</code>
                        按文件名配对，已列在下面「同一套文件」，点一个就能跳过去。
                      </p>
                      <p v-if="selectedFile.companion" class="qc-ref-note">
                        配套文件按文件名和 MDL 配对（<code>.vvd</code> / <code>.dx90.vtx</code> /
                        <code>.dx80.vtx</code> / <code>.sw.vtx</code> / <code>.phy</code> / <code>.ani</code>），内容里不写路径，所以正文看不到引用边。
                      </p>
                    </div>

                    <div v-if="selectedSet" class="qc-ref-group qc-set-group">
                      <p class="qc-ref-title">同一套文件 <span class="mono">{{ selectedSet.members.length }}</span></p>
                      <ul class="qc-ref-list">
                        <li
                          v-for="p in selectedSet.members"
                          :key="p"
                          class="qc-ref-item set-item"
                          :class="{ current: p === selectedFile?.key }"
                        >
                          <span class="qc-ref-kind" :class="p === selectedSet.model ? 'model' : 'companion'">
                            {{ p === selectedSet.model ? "主件" : "配套" }}
                          </span>
                          <button class="qc-ref-target qc-set-link mono" :title="pathByKey.get(p) ?? p" @click="selectByKey(p)">
                            {{ pathByKey.get(p) ?? p }}
                          </button>
                        </li>
                      </ul>
                    </div>

                    <div class="qc-ref-group">
                      <p class="qc-ref-title">引用了 <span class="mono">{{ outEdges.length }}</span></p>
                      <ul v-if="outEdges.length" class="qc-ref-list">
                        <li v-for="(e, i) in outEdges" :key="`o${i}`" class="qc-ref-item">
                          <span class="qc-ref-kind" :class="e.kind">{{ refKindText[e.kind] }}</span>
                          <span class="qc-ref-target mono" :title="e.to">{{ e.to }}</span>
                          <span v-if="!e.resolved" class="qc-ref-missing" title="包里没有这个文件">缺失</span>
                        </li>
                      </ul>
                      <p v-else class="qc-ref-none">没有引用其他文件。</p>
                    </div>

                    <div class="qc-ref-group">
                      <p class="qc-ref-title">被引用 <span class="mono">{{ inEdges.length }}</span></p>
                      <ul v-if="inEdges.length" class="qc-ref-list">
                        <li v-for="(e, i) in inEdges" :key="`i${i}`" class="qc-ref-item">
                          <span class="qc-ref-kind" :class="e.kind">{{ refKindText[e.kind] }}</span>
                          <span class="qc-ref-target mono" :title="e.from">{{ e.from }}</span>
                        </li>
                      </ul>
                      <p v-else class="qc-ref-none">没有被任何文件引用。</p>
                    </div>
                  </template>
                  <p v-else class="qc-ref-placeholder">点击左侧目录树里的文件，查看它引用了谁、又被谁引用；成套的 MDL 与配套文件会一起列出来。</p>
                </div>
              </div>
            </template>
            <p v-else class="qc-placeholder">
              {{ loading ? "正在读取 VPK 目录树…" : "这份质检记录还没有引用图，点右下角「重新质检」生成。" }}
            </p>
          </div>

          <footer class="qc-foot">
            <span class="qc-hint">目录树 + 引用关系 · 配套文件按「主件 / 配套」成套标记</span>
            <div class="qc-actions">
              <button class="btn btn-sm" :disabled="busy || loading" @click="emit('rerun')">
                <Icon name="shield" :size="12" :class="{ spin: busy }" />
                {{ busy ? "质检中…" : report ? "重新质检" : "立即质检" }}
              </button>
              <button class="btn btn-sm" @click="emit('close')">关闭</button>
            </div>
          </footer>
        </div>
      </div>
    </Transition>
  </Teleport>
</template>

<style scoped>
.qc-overlay {
  position: fixed;
  inset: 0;
  /* 层级：抽屉 60 < 质检窗口 72 < 确认框 75 < Toast 80 */
  z-index: 72;
  display: flex;
  align-items: center;
  justify-content: center;
  /* 应用内尽量大，但四周留出余地，别贴死窗口边缘 */
  padding: 32px;
  background: var(--overlay);
  backdrop-filter: blur(3px);
}

/* 宽一些好放路径清单；高度跟内容走，装不下时正文自己滚 */
.qc-box {
  width: min(1120px, 100%);
  /* 固定高度：内容多少都在正文里滚，窗口本身不跟着抽抽 */
  height: min(680px, 100%);
  max-height: 100%;
  display: flex;
  flex-direction: column;
  border-radius: 14px;
  background: var(--panel);
  border: 1px solid var(--border-strong);
  box-shadow: var(--shadow-lg);
  overflow: hidden;
}

.qc-head {
  display: flex;
  align-items: flex-start;
  justify-content: space-between;
  gap: 10px;
  padding: 18px 26px 12px;
  border-bottom: 1px solid var(--border);
}

.icon-btn {
  width: 28px;
  height: 28px;
  border-radius: 7px;
  display: grid;
  place-items: center;
  color: var(--text-2);
}

.icon-btn:hover {
  background: var(--hover-strong);
  color: var(--text);
}

.spin {
  animation: spin 0.9s linear infinite;
}

.qc-head-text {
  min-width: 0;
}

.qc-head h3 {
  margin: 0 0 3px;
  font-size: 14.5px;
  font-weight: 600;
  color: var(--text);
}

.qc-file {
  margin: 0;
  font-size: 11.5px;
  color: var(--text-2);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.qc-name {
  color: var(--text-3);
}

/* ---- 页签 ---- */
.qc-tabs {
  display: flex;
  gap: 4px;
  padding: 0 26px;
  border-bottom: 1px solid var(--border);
  flex: 0 0 auto;
}

.qc-tab {
  position: relative;
  padding: 9px 14px 10px;
  font-size: 12px;
  color: var(--text-2);
  border-bottom: 2px solid transparent;
}

.qc-tab:hover {
  color: var(--text);
}

.qc-tab.active {
  color: var(--text);
  font-weight: 600;
  border-bottom-color: var(--accent, var(--brand));
}

.qc-tab-badge {
  display: inline-block;
  margin-left: 5px;
  padding: 0 5px;
  border-radius: 8px;
  font-size: 10px;
  line-height: 15px;
  color: var(--warn-text);
  background: var(--warn-soft);
}

/* ---- 详细页签 ---- */
.qc-detail {
  flex: 1 1 auto;
  min-height: 0;
  display: flex;
  flex-direction: column;
  padding: 12px 26px 16px;
}

.qc-detail-bar {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  flex-wrap: wrap;
  font-size: 11.5px;
  color: var(--text-2);
  margin-bottom: 10px;
}

.qc-redundant-text {
  color: var(--warn-text);
}

/* 冗余清单只是下限时的提示：跟着数字走，别另起一行打断这句统计 */
.qc-graph-partial {
  color: var(--warn-text);
  cursor: help;
}

.qc-overrides-text {
  color: var(--ok-text);
}

.qc-legend {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  color: var(--text-3);
}

.qc-legend-dot {
  display: inline-block;
  width: 7px;
  height: 7px;
  border-radius: 2px;
  margin-left: 6px;
}

.qc-legend-dot.model { background: var(--accent, var(--brand)); }
.qc-legend-dot.companion { background: var(--info-text, var(--accent)); }
.qc-legend-dot.overrides { background: var(--ok); }
.qc-legend-dot.referenced { background: var(--text-3); }
.qc-legend-dot.redundant { background: var(--warn); }
.qc-legend-dot.missing { background: var(--danger); }

.qc-detail-panes {
  flex: 1 1 auto;
  min-height: 0;
  display: grid;
  grid-template-columns: minmax(240px, 42%) 1fr;
  gap: 12px;
}

.qc-tree {
  min-height: 0;
  overflow-y: auto;
  overscroll-behavior: contain;
  border: 1px solid var(--border);
  border-radius: 8px;
  padding: 4px 0;
  background: var(--fill);
}

.qc-tree-row {
  display: flex;
  align-items: center;
  gap: 4px;
  width: 100%;
  text-align: left;
  padding: 3px 8px;
  font-size: 11.5px;
  color: var(--text-2);
  white-space: nowrap;
  /* 同一套文件用左侧色条连起来，不额外占横向空间 */
  border-left: 2px solid transparent;
}

.qc-tree-row:hover {
  background: var(--hover);
  color: var(--text);
}

.qc-tree-row.folder {
  color: var(--text);
}

.qc-tree-row.selected {
  background: var(--hover-strong);
  color: var(--text);
}

.qc-tree-row.in-set {
  border-left-color: var(--info-line, var(--accent, var(--brand)));
}

.qc-tree-row.model-host {
  color: var(--text);
  font-weight: 600;
}

.qc-tree-caret {
  width: 11px;
  flex: 0 0 11px;
  color: var(--text-3);
}

.qc-tree-name {
  overflow: hidden;
  text-overflow: ellipsis;
  min-width: 0;
}

/* 一行里可能同时有「覆盖 / 引用 / 主件 / 冗余」几个标签，靠容器把它们推到右边 */
.qc-tags {
  flex: 0 0 auto;
  margin-left: auto;
  display: inline-flex;
  align-items: center;
  gap: 3px;
}

.qc-tag {
  flex: 0 0 auto;
  font-size: 9px;
  line-height: 14px;
  padding: 0 4px;
  border-radius: 3px;
  white-space: nowrap;
}

.qc-tag.companion {
  color: var(--info-text, var(--accent));
  background: var(--info-soft, var(--fill));
}

.qc-tag.model {
  color: var(--accent, var(--brand));
  background: var(--info-soft, var(--fill));
}

.qc-tag.overrides {
  color: var(--ok-text);
  background: var(--ok-soft);
}

.qc-tag.referenced {
  color: var(--text-2);
  background: var(--hover-strong, var(--fill));
}

.qc-tag.redundant {
  color: var(--warn-text);
  background: var(--warn-soft);
}

.qc-refpanel {
  min-height: 0;
  overflow-y: auto;
  overscroll-behavior: contain;
  border: 1px solid var(--border);
  border-radius: 8px;
  padding: 12px 14px;
  background: var(--fill);
}

.qc-ref-placeholder,
.qc-ref-none {
  font-size: 12px;
  color: var(--text-3);
  line-height: 1.6;
}

.qc-ref-head {
  padding-bottom: 10px;
  border-bottom: 1px solid var(--border);
}

.qc-ref-path {
  margin: 0;
  font-size: 12px;
  color: var(--text);
  word-break: break-all;
}

.qc-ref-badges {
  display: flex;
  flex-wrap: wrap;
  gap: 5px;
  margin-top: 7px;
}

.qc-ref-badge {
  font-size: 10.5px;
  padding: 2px 6px;
  border-radius: 4px;
  color: var(--text-2);
  background: var(--panel);
  border: 1px solid var(--border);
}

.qc-ref-badge.companion {
  color: var(--info-text, var(--accent));
  border-color: var(--info-line, var(--border));
}

.qc-ref-badge.model {
  color: var(--accent, var(--brand));
  border-color: var(--info-line, var(--border));
}

.qc-ref-badge.redundant {
  color: var(--warn-text);
  background: var(--warn-soft);
  border-color: var(--warn-line);
}

.qc-ref-badge.overrides {
  color: var(--ok-text);
  background: var(--ok-soft);
  border-color: var(--ok-line);
}

.qc-ref-badge.referenced {
  color: var(--text-2);
}

.qc-ref-note-ok {
  color: var(--ok-text);
}

.qc-ref-note-ok b {
  font-weight: 500;
}

.qc-ref-note {
  margin: 8px 0 0;
  font-size: 11px;
  line-height: 1.6;
  color: var(--text-3);
}

.qc-ref-note code {
  font-family: var(--mono, monospace);
}

.qc-ref-group {
  margin-top: 14px;
}

.qc-set-group {
  padding: 9px 10px;
  border-radius: 7px;
  background: var(--fill);
  border: 1px solid var(--info-line, var(--border));
}

.qc-ref-title {
  margin: 0 0 6px;
  font-size: 11px;
  letter-spacing: 0.4px;
  color: var(--text-3);
  font-weight: 600;
}

.qc-ref-list {
  list-style: none;
  margin: 0;
  padding: 0;
  display: flex;
  flex-direction: column;
  gap: 4px;
}

.qc-ref-item {
  display: flex;
  align-items: center;
  gap: 6px;
  padding: 5px 7px;
  border-radius: 5px;
  background: var(--panel);
  border: 1px solid var(--border);
  font-size: 11px;
}

.qc-ref-item.set-item.current {
  border-color: var(--info-line, var(--border));
  background: var(--info-soft, var(--panel));
}

.qc-set-link {
  border: 0;
  padding: 0;
  background: none;
  text-align: left;
  cursor: pointer;
}

.qc-set-link:hover {
  color: var(--accent, var(--brand));
}

.qc-ref-kind {
  flex: 0 0 auto;
  font-size: 9.5px;
  padding: 1px 4px;
  border-radius: 3px;
  color: var(--text-2);
  background: var(--fill);
}

.qc-ref-kind.companion {
  color: var(--info-text, var(--accent));
}

.qc-ref-kind.model {
  color: var(--accent, var(--brand));
}

.qc-ref-target {
  flex: 1 1 auto;
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  color: var(--text);
}

.qc-ref-missing {
  flex: 0 0 auto;
  font-size: 9.5px;
  color: var(--danger-text);
}

.qc-body {
  padding: 14px 26px 18px;
  overflow-y: auto;
  flex: 1 1 auto;
  min-height: 0;
}

.qc-verdict {
  display: flex;
  align-items: center;
  gap: 8px;
  flex-wrap: wrap;
}

.qc-badge {
  font-size: 12px;
  font-weight: 600;
  padding: 3px 9px;
  border-radius: 4px;
  color: var(--text-2);
  background: var(--fill);
  border: 1px solid var(--border);
}

.qc-verdict.ok .qc-badge {
  color: var(--ok-text);
  background: var(--ok-soft);
  border-color: var(--ok-soft);
}

.qc-verdict.warn .qc-badge {
  color: var(--warn-text);
  background: var(--warn-soft);
  border-color: var(--warn-soft);
}

.qc-verdict.invalid .qc-badge {
  color: var(--danger-text);
  background: var(--danger-soft);
  border-color: var(--danger-line);
}

.qc-when {
  font-size: 11.5px;
  color: var(--text-2);
}

.qc-note {
  margin: 8px 0 0;
  font-size: 12px;
  line-height: 1.6;
  color: var(--text-2);
}

.qc-stats {
  display: grid;
  /* 计数格别跟着窗口拉长：宽屏时一格里只有两三个字，摊开反而更难扫 */
  grid-template-columns: repeat(auto-fit, minmax(112px, 168px));
  gap: 8px;
  margin-top: 12px;
}

.qc-stat {
  display: flex;
  flex-direction: column;
  gap: 2px;
  padding: 7px 9px;
  border-radius: 7px;
  background: var(--fill);
  border: 1px solid var(--border);
}

.qc-stat-label {
  font-size: 10px;
  letter-spacing: 0.4px;
  color: var(--text-3);
}

.qc-stat-value {
  font-size: 13px;
  color: var(--text);
}

.qc-stat.warn .qc-stat-value {
  color: var(--warn-text);
}

.qc-stat.bad .qc-stat-value {
  color: var(--danger-text);
}

.qc-section {
  margin: 16px 0 8px;
  font-size: 11px;
  letter-spacing: 1.2px;
  text-transform: uppercase;
  color: var(--text-3);
  font-weight: 600;
}

.qc-issues {
  list-style: none;
  margin: 0;
  padding: 0;
  /* 两列瀑布流，卡片按内容高度自然堆叠：以前用 grid，同一行里最高的一张
     会把矮卡片所在的格子一起撑高，中间留出一大块空白（见发现卡片那栏）。
     columns 没有「行」的概念，卡片之间只留 column-gap，不再有对齐空隙。 */
  columns: 2;
  column-gap: 10px;
}

/* 只有一张卡时别留半边空列，让它占满整行 */
.qc-issues:has(> .qc-issue:only-child) {
  columns: 1;
}

.qc-issues > .qc-issue {
  /* 一张卡片不能被拆到两列；margin-bottom 就是卡片之间的间距 */
  break-inside: avoid;
  margin: 0 0 10px;
}

.qc-issue {
  padding: 9px 11px;
  border-radius: 7px;
  background: var(--fill);
  border: 1px solid var(--border);
}

.qc-issue.qc-error {
  border-color: var(--danger-line);
  background: var(--danger-soft);
}

.qc-issue.qc-warn {
  border-color: var(--warn-line);
  background: var(--warn-soft);
}

.qc-issue-head {
  display: flex;
  align-items: center;
  gap: 6px;
}

.qc-dot {
  width: 6px;
  height: 6px;
  border-radius: 50%;
  background: var(--text-2);
  flex: 0 0 auto;
}

.qc-issue.qc-error .qc-dot {
  background: var(--danger);
}

.qc-issue.qc-warn .qc-dot {
  background: var(--warn);
}

.qc-title {
  font-size: 12.5px;
  font-weight: 600;
  color: var(--text);
}

.qc-count {
  margin-left: auto;
  font-size: 10.5px;
  color: var(--text-2);
}

.qc-issue-detail {
  margin: 5px 0 0;
  font-size: 12px;
  line-height: 1.65;
  color: var(--text-2);
}

/* 路径一行一条：包内路径本来就长，挤成一行读不动 */
.qc-samples {
  margin: 7px 0 0;
  padding: 0;
  list-style: none;
  font-size: 10.5px;
  line-height: 1.7;
  color: var(--text-3);
  /* 几百条路径（`materials/materials/` 那种整目录写错）别把卡片撑成一面墙：
     限制单条问题的高度，多出来的在里面滚 */
  max-height: 186px;
  overflow-y: auto;
  overscroll-behavior: contain;
  padding-right: 4px;
}

.qc-sample {
  padding-left: 10px;
  position: relative;
  /* 超长就省略，鼠标停上去看完整的（title） */
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}

.qc-sample::before {
  content: "";
  position: absolute;
  left: 2px;
  top: 0.85em;
  width: 2px;
  height: 2px;
  border-radius: 50%;
  background: currentColor;
  opacity: 0.5;
}

.qc-sample-more {
  color: var(--text-4, var(--text-3));
  opacity: 0.85;
}

.qc-empty-note {
  margin: 14px 0 0;
  font-size: 12px;
  color: var(--text-2);
}

.qc-placeholder {
  margin: 18px 0;
  font-size: 12.5px;
  color: var(--text-3);
  text-align: center;
}

.qc-foot {
  display: flex;
  align-items: center;
  gap: 10px;
  padding: 12px 26px 14px;
  border-top: 1px solid var(--border);
}

.qc-hint {
  font-size: 11px;
  color: var(--text-3);
}

.qc-actions {
  margin-left: auto;
  display: flex;
  gap: 6px;
}

.mono {
  font-family: var(--mono, ui-monospace, monospace);
}
</style>
