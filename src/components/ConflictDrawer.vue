<script setup lang="ts">
import { computed, onMounted, ref, watch } from "vue";
import Icon from "@/components/Icon.vue";
import { useConflicts } from "@/composables/useConflicts";
import type { ConflictMod, ConflictPair } from "@/types";

/**
 * 冲突检测抽屉：按加载优先级把「同一条包内路径被多个 MOD 各带一份」找出来。
 *
 * 三块可视化：
 * - **覆盖关系图**：左列先加载（生效），右列后加载（被挡），连线越粗撞得越多；
 * - **冲突 MOD 排行**：自己有多少条路径被上面占掉，占比一眼看出「这个 MOD 基本白装」；
 * - **目录热度**：撞在 models / materials / sound 哪一块，决定要不要动。
 */

const { job, report, visible, running, close, again, cancel, conflicted, init } = useConflicts();

/** 组件常驻（App 里挂一次），订阅在这里起：抽屉还没打开时也在收进度 */
onMounted(() => {
  void init();
});

/** 点节点后只看这个 MOD 相关的冲突对；再点一次取消 */
const focus = ref<number | null>(null);
/** 展开路径样例的组（key = winner:loser） */
const open = ref<Set<string>>(new Set());

const scopeLabel = computed(() => {
  const r = report.value;
  if (!r) return "";
  return r.scope === "list"
    ? `清单《${r.scopeName}》· ${r.mods.length} 个 MOD · 按清单内顺序`
    : `「${r.libraryName}」当前启用的 ${r.mods.length} 个 MOD · 按加载优先级`;
});

const hasConflict = computed(() => (report.value?.conflictEntries ?? 0) > 0);

function clip(text: string, max: number): string {
  return text.length > max ? `${text.slice(0, max - 1)}…` : text;
}

function modOf(index: number): ConflictMod {
  return (
    report.value?.mods[index] ?? {
      file: "",
      title: "（未知）",
      rank: 0,
      files: 0,
      lost: 0,
      won: 0,
      dup: 0,
      indexed: false,
    }
  );
}

/* ---------------- 覆盖关系图 ---------------- */

interface Node {
  idx: number;
  title: string;
  rank: number;
  total: number;
  y: number;
}

interface Link {
  key: string;
  pair: ConflictPair;
  y1: number;
  y2: number;
  width: number;
}

const NODE_W = 244;
const NODE_H = 40;
const GAP = 10;
const PAD = 14;
const VIEW_W = 640;
/**
 * 图里每列最多几个节点。
 *
 * 真实库里有四千多个 MOD 互相撞车（大量 MOD 都带同名的基础脚本 / 材质），
 * 全画出来是一万多像素高的一束线，什么也看不出来。这里只画「被挡得最狠的
 * 那几个」和「挡住它们的几个」，其余交给下面的排行和明细。
 */
const MAX_NODES = 6;

const graph = computed(() => {
  const r = report.value;
  if (!r || !r.pairs.length) return null;

  // 右列（后加载、被挡）：按被覆盖条数取前几个
  const lostTotal = new Map<number, number>();
  for (const p of r.pairs) lostTotal.set(p.loser, (lostTotal.get(p.loser) ?? 0) + p.count);
  const loserIdx = [...lostTotal.entries()]
    .sort((a, b) => b[1] - a[1])
    .slice(0, MAX_NODES)
    .map(([idx]) => idx);

  // 左列（先加载、生效）：只留和上面这几个 loser 有关的 winner，按牵连条数排
  const wonTotal = new Map<number, number>();
  for (const p of r.pairs) {
    if (!loserIdx.includes(p.loser)) continue;
    wonTotal.set(p.winner, (wonTotal.get(p.winner) ?? 0) + p.count);
  }
  const winnerIdx = [...wonTotal.entries()]
    .sort((a, b) => b[1] - a[1])
    .slice(0, MAX_NODES)
    .map(([idx]) => idx);

  const node = (idx: number, total: number): Node => ({
    idx,
    title: modOf(idx).title,
    rank: modOf(idx).rank,
    total,
    y: 0,
  });

  const byRank = (a: Node, b: Node) => a.rank - b.rank;
  const left: Node[] = winnerIdx.map((idx) => node(idx, wonTotal.get(idx) ?? 0)).sort(byRank);
  const right: Node[] = loserIdx.map((idx) => node(idx, lostTotal.get(idx) ?? 0)).sort(byRank);

  const rows = Math.max(left.length, right.length);
  const height = PAD * 2 + rows * (NODE_H + GAP) - GAP;
  left.forEach((n, i) => (n.y = PAD + i * (NODE_H + GAP)));
  right.forEach((n, i) => (n.y = PAD + i * (NODE_H + GAP)));

  const yOf = (list: Node[], idx: number) => list.find((n) => n.idx === idx)?.y ?? 0;
  const shown = r.pairs.filter((p) => winnerIdx.includes(p.winner) && loserIdx.includes(p.loser));
  const maxCount = Math.max(1, ...shown.map((p) => p.count));
  const links: Link[] = shown.map((p) => ({
    key: `${p.winner}:${p.loser}`,
    pair: p,
    y1: yOf(left, p.winner) + NODE_H / 2,
    y2: yOf(right, p.loser) + NODE_H / 2,
    // 面积感：线宽跟 sqrt(条数) 走，几千条对几十条时细线仍然看得见
    width: 1.4 + (Math.sqrt(p.count) / Math.sqrt(maxCount)) * 7,
  }));

  /** 没画出来的「被覆盖」MOD 数（图下面提示用；右列就是被覆盖的一侧） */
  const hidden = Math.max(0, r.conflictedMods - right.length);

  return { left, right, links, height, hidden };
});

/** 一条线是否和当前聚焦的 MOD 有关 */
function linkActive(link: Link): boolean {
  if (focus.value === null) return true;
  return link.pair.winner === focus.value || link.pair.loser === focus.value;
}

function focusMod(idx: number) {
  focus.value = focus.value === idx ? null : idx;
}

/* ---------------- 冲突 MOD 排行 ---------------- */

const topLost = computed(() =>
  [...conflicted.value].sort((a, b) => b.lost - a.lost).slice(0, 12),
);

function lostRatio(mod: ConflictMod): number {
  if (!mod.files) return 0;
  return Math.min(1, mod.lost / mod.files);
}

/* ---------------- 明细 ---------------- */

const visiblePairs = computed(() => {
  const pairs = report.value?.pairs ?? [];
  if (focus.value === null) return pairs;
  return pairs.filter((p) => p.winner === focus.value || p.loser === focus.value);
});

function pairKey(p: ConflictPair): string {
  return `${p.winner}:${p.loser}`;
}

function togglePair(p: ConflictPair) {
  const key = pairKey(p);
  const next = new Set(open.value);
  if (next.has(key)) next.delete(key);
  else next.add(key);
  open.value = next;
}

watch(visible, (on) => {
  if (!on) {
    focus.value = null;
    open.value = new Set();
  }
});
</script>

<template>
  <Teleport to="body">
    <div v-if="visible" class="overlay" @click.self="close">
      <aside class="drawer" role="dialog" aria-modal="true" aria-label="路径冲突检测">
        <header class="head">
          <div class="head-main">
            <h2 class="title">
              <Icon name="alert" :size="16" class="title-icon" />
              路径冲突检测
              <span class="tag">先加载优先</span>
            </h2>
            <p class="sub">{{ scopeLabel || "按加载顺序检查各 MOD 的包内路径" }}</p>
          </div>
          <div class="head-actions">
            <button
              v-if="running"
              class="btn btn-sm"
              :disabled="job?.cancelling"
              @click="cancel"
            >
              {{ job?.cancelling ? "正在停止…" : "停止" }}
            </button>
            <button v-else class="btn btn-sm" @click="again">
              <Icon name="refresh" :size="13" />
              重新检测
            </button>
            <button class="icon-btn" title="关闭" @click="close">
              <Icon name="x" :size="15" />
            </button>
          </div>
        </header>

        <div class="body">
          <!-- 规则说明：只在第一次/没结果时占地方，有结果后收成一行小字 -->
          <p class="rule">
            游戏按加载顺序加载：<b>先加载的 MOD 先占住路径</b>，后面带的同一条路径不生效。
            路径相同但内容一致（VPK 里的 CRC 一样）不算冲突 —— 很多地图包会把同一份原版资源
            再打包一遍，谁生效都没差别。下面把「谁先占了哪条路径」按优先级列出来。
          </p>

          <!-- 进度 -->
          <section v-if="running" class="card progress-card">
            <div class="progress-top">
              <span class="phase">{{ job?.phase === "comparing" ? "比对冲突" : "读取包内路径" }}</span>
              <span class="count">{{ job?.done ?? 0 }} / {{ job?.total ?? 0 }}</span>
            </div>
            <div class="track">
              <i class="track-fill" :style="{ width: `${job?.percent ?? 0}%` }" />
            </div>
            <p class="progress-msg">{{ job?.message }}</p>
            <p v-if="(job?.indexed ?? 0) > 0" class="progress-hint">
              已现读 {{ job?.indexed }} 个包的目录树（首次检测会慢一些，结果会写回 meta.json，下次直接命中）
            </p>
          </section>

          <template v-if="report && !running">
            <!-- KPI -->
            <div class="kpis">
              <div class="kpi">
                <b>{{ report.mods.length }}</b>
                <span>参与检测</span>
              </div>
              <div class="kpi">
                <b>{{ report.uniquePaths.toLocaleString() }}</b>
                <span>包内路径</span>
              </div>
              <div class="kpi" :class="{ hot: report.conflictPaths > 0 }">
                <b>{{ report.conflictPaths.toLocaleString() }}</b>
                <span>被覆盖路径</span>
              </div>
              <div class="kpi" :class="{ warn: report.conflictedMods > 0 }">
                <b>{{ report.conflictedMods }}</b>
                <span>受影响 MOD</span>
              </div>
            </div>

            <p class="meta-line">
              用时 {{ (report.elapsedMs / 1000).toFixed(1) }}s
              <template v-if="job?.indexed"> · 现读 {{ job.indexed }} 个包的路径</template>
              <template v-if="report.duplicateEntries">
                · 另有 {{ report.duplicateEntries.toLocaleString() }} 条路径内容相同（无影响）
              </template>
              <template v-if="report.noIndex"> · {{ report.noIndex }} 个 MOD 读不到包内路径（未参与判定）</template>
              <template v-if="report.pairsTruncated"> · 冲突对过多，只列前 200 组</template>
            </p>

            <!-- 无冲突 -->
            <div v-if="!hasConflict" class="clean card">
              <div class="clean-icon"><Icon name="check" :size="26" /></div>
              <h3>没有发现路径冲突</h3>
              <p class="muted">
                这些 MOD 带的包内路径互不重叠，谁也不会盖住谁。之后装了新 MOD 可以再点「重新检测」。
              </p>
            </div>

            <template v-else>
              <!-- ① 覆盖关系图 -->
              <section v-if="graph" class="card">
                <div class="card-head">
                  <h3>谁覆盖了谁</h3>
                  <div class="legend">
                    <span class="legend-item"><i class="dot win" />先加载 · 生效</span>
                    <span class="legend-item"><i class="dot lose" />后加载 · 被挡</span>
                    <button v-if="focus !== null" class="link-btn" @click="focus = null">清除聚焦</button>
                  </div>
                </div>
                <p class="card-hint">
                  连线粗细 = 被挡下的路径条数；点一个 MOD 只看它相关的冲突。
                </p>

                <div class="graph-scroll">
                  <div class="graph" :style="{ height: `${graph.height}px` }">
                    <svg
                      class="links"
                      :viewBox="`0 0 ${VIEW_W} ${graph.height}`"
                      preserveAspectRatio="xMidYMid meet"
                    >
                    <path
                      v-for="link in graph.links"
                      :key="link.key"
                      :d="`M ${NODE_W} ${link.y1} C ${NODE_W + 56} ${link.y1}, ${VIEW_W - NODE_W - 56} ${link.y2}, ${VIEW_W - NODE_W} ${link.y2}`"
                      :stroke-width="link.width"
                      class="link"
                      :class="{ dim: !linkActive(link) }"
                    />
                  </svg>

                  <div class="col left">
                    <button
                      v-for="(node, i) in graph.left"
                      :key="`w${node.idx}`"
                      class="node winner"
                      :class="{ focus: focus === node.idx, dim: focus !== null && focus !== node.idx }"
                      :style="{ top: `${node.y}px`, '--i': i }"
                      :title="`${node.title}（第 ${node.rank} 个加载）占了 ${node.total} 条路径`"
                      @click="focusMod(node.idx)"
                    >
                      <span class="rank">#{{ node.rank }}</span>
                      <span class="name">{{ clip(node.title, 13) }}</span>
                      <span class="count">{{ node.total }}</span>
                    </button>
                  </div>

                  <div class="col right">
                    <button
                      v-for="(node, i) in graph.right"
                      :key="`l${node.idx}`"
                      class="node loser"
                      :class="{ focus: focus === node.idx, dim: focus !== null && focus !== node.idx }"
                      :style="{ top: `${node.y}px`, '--i': i }"
                      :title="`${node.title}（第 ${node.rank} 个加载）有 ${node.total} 条路径被更早的 MOD 占住`"
                      @click="focusMod(node.idx)"
                    >
                      <span class="rank">#{{ node.rank }}</span>
                      <span class="name">{{ clip(node.title, 13) }}</span>
                      <span class="count">{{ node.total }}</span>
                    </button>
                  </div>
                  </div>
                </div>
                <p v-if="graph.hidden > 0" class="graph-more">
                  图中只画了被挡得最狠的 {{ graph.right.length }} 个 MOD，
                  另外还有 {{ graph.hidden }} 个也有路径被覆盖，完整排行见下。
                </p>
              </section>

              <!-- ② 冲突 MOD 排行 -->
              <section class="card">
                <div class="card-head">
                  <h3>被挡得最狠的 MOD</h3>
                  <span class="card-note">被覆盖路径 / 自己带的路径</span>
                </div>
                <ul class="bars">
                  <li v-for="mod in topLost" :key="mod.file" class="bar-row">
                    <span class="bar-rank">#{{ mod.rank }}</span>
                    <span class="bar-name" :title="mod.title">{{ clip(mod.title, 16) }}</span>
                    <span class="bar-track">
                      <i
                        class="bar-fill"
                        :style="{ width: `${Math.max(2, lostRatio(mod) * 100)}%` }"
                      />
                    </span>
                    <span class="bar-val">
                      {{ mod.lost }}<template v-if="mod.files"> / {{ mod.files }}</template>
                    </span>
                  </li>
                </ul>
              </section>

              <!-- ③ 目录热度 -->
              <section v-if="report.dirs.length" class="card">
                <div class="card-head">
                  <h3>撞在哪些目录</h3>
                  <span class="card-note">按路径前缀聚合</span>
                </div>
                <ul class="dirs">
                  <li v-for="dir in report.dirs" :key="dir.dir" class="dir-row">
                    <code class="dir-name">{{ dir.dir }}</code>
                    <span class="dir-track">
                      <i
                        class="dir-fill"
                        :style="{
                          width: `${Math.max(
                            3,
                            (dir.count / (report.dirs[0]?.count || 1)) * 100,
                          )}%`,
                        }"
                      />
                    </span>
                    <span class="dir-count">{{ dir.count }}</span>
                  </li>
                </ul>
              </section>

              <!-- ④ 冲突明细 -->
              <section class="card">
                <div class="card-head">
                  <h3>冲突明细</h3>
                  <span class="card-note">
                    {{ visiblePairs.length }} 组<template v-if="focus !== null">（已聚焦 1 个 MOD）</template>
                  </span>
                </div>

                <ul class="pairs">
                  <li v-for="pair in visiblePairs" :key="pairKey(pair)" class="pair">
                    <button class="pair-head" @click="togglePair(pair)">
                      <span class="chip win">#{{ modOf(pair.winner).rank }}</span>
                      <span class="pair-name" :title="modOf(pair.winner).title">
                        {{ clip(modOf(pair.winner).title, 14) }}
                      </span>
                      <span class="arrow">覆盖</span>
                      <span class="chip lose">#{{ modOf(pair.loser).rank }}</span>
                      <span class="pair-name" :title="modOf(pair.loser).title">
                        {{ clip(modOf(pair.loser).title, 14) }}
                      </span>
                      <span class="pair-count">{{ pair.count }} 条</span>
                      <Icon
                        :name="open.has(pairKey(pair)) ? 'x' : 'plus'"
                        :size="11"
                        class="pair-toggle"
                      />
                    </button>

                    <ul v-if="open.has(pairKey(pair))" class="paths">
                      <li v-for="path in pair.samples" :key="path" class="path">
                        <code>{{ path }}</code>
                      </li>
                      <li v-if="pair.count > pair.samples.length" class="path more">
                        仅列出前 {{ pair.samples.length }} 条，共 {{ pair.count }} 条
                      </li>
                    </ul>
                  </li>
                </ul>

                <p v-if="!visiblePairs.length" class="muted small">
                  这个 MOD 没有冲突（不在任何覆盖关系里）。
                </p>
              </section>

              <!-- 其他信息 -->
              <section
                v-if="report.missingFiles.length || report.notes.length"
                class="card notes"
              >
                <p v-for="file in report.missingFiles" :key="file" class="note-line">
                  清单里的 <code>{{ file }}</code> 在这个库找不到，已跳过
                </p>
                <p v-for="note in report.notes" :key="note" class="note-line">{{ note }}</p>
              </section>
            </template>
          </template>

          <!-- 还没跑过 / 中途停了 -->
          <div v-if="!report && !running" class="empty card">
            <div class="empty-icon">
              <Icon :name="job?.status === 'canceled' ? 'x' : 'layers'" :size="26" />
            </div>
            <h3>{{ job?.status === "canceled" ? "已取消" : "还没有检测结果" }}</h3>
            <p class="muted">
              {{
                job?.status === "canceled"
                  ? job.message
                  : "检测会读取每个 MOD 的包内路径清单（带 CRC），按加载顺序找同名且内容不同的路径。"
              }}
            </p>
            <button class="btn btn-primary" @click="again">开始检测</button>
          </div>
        </div>
      </aside>
    </div>
  </Teleport>
</template>

<style scoped>
.overlay {
  position: fixed;
  inset: 0;
  /* 层级：MOD 详情抽屉 60 < 清单对话框 70 < 应用进度 74 < 本抽屉 76 < Toast 80。
     要高于清单对话框：清单里点「冲突检测」时它是盖在那个对话框上面打开的。 */
  z-index: 76;
  background: var(--overlay);
  backdrop-filter: blur(2px);
  display: flex;
  justify-content: flex-end;
  animation: fade-in 0.18s ease both;
}

@keyframes fade-in {
  from {
    opacity: 0;
  }
}

.drawer {
  width: min(760px, 96vw);
  height: 100%;
  display: flex;
  flex-direction: column;
  background: var(--drawer-bg);
  border-left: 1px solid var(--border-strong);
  box-shadow: var(--shadow-lg);
}

.head {
  display: flex;
  align-items: flex-start;
  justify-content: space-between;
  gap: 12px;
  padding: 16px 20px 12px;
  border-bottom: 1px solid var(--border);
}

.title {
  display: flex;
  align-items: center;
  gap: 7px;
  font-size: 15px;
  font-weight: 650;
  color: var(--text);
}

.title-icon {
  color: var(--warn-text);
}

.tag {
  margin-left: 2px;
  padding: 1px 6px;
  border-radius: 5px;
  border: 1px solid var(--border);
  background: var(--panel-2);
  font-size: 10.5px;
  font-weight: 500;
  color: var(--text-3);
}

.sub {
  margin-top: 5px;
  font-size: 11.5px;
  color: var(--text-3);
}

.head-actions {
  display: flex;
  align-items: center;
  gap: 8px;
}

.icon-btn {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  width: 26px;
  height: 26px;
  border-radius: 6px;
  border: 1px solid transparent;
  background: transparent;
  color: var(--text-3);
  cursor: pointer;
}

.icon-btn:hover {
  background: var(--hover);
  color: var(--text);
}

.body {
  flex: 1;
  min-height: 0;
  overflow-y: auto;
  padding: 14px 20px 28px;
}

.rule {
  margin-bottom: 12px;
  font-size: 11.5px;
  line-height: 1.7;
  color: var(--text-3);
}

.rule b {
  color: var(--text-2);
  font-weight: 600;
}

.card {
  margin-bottom: 12px;
  padding: 14px 16px;
  border-radius: 10px;
  border: 1px solid var(--border);
  background: var(--panel);
}

.card-head {
  display: flex;
  align-items: baseline;
  justify-content: space-between;
  gap: 10px;
  margin-bottom: 4px;
}

.card h3 {
  font-size: 12.5px;
  font-weight: 650;
  color: var(--text);
}

.card-hint,
.card-note {
  font-size: 10.5px;
  color: var(--text-3);
}

.card-hint {
  margin-bottom: 10px;
}

/* KPI */
.kpis {
  display: grid;
  grid-template-columns: repeat(4, 1fr);
  gap: 8px;
  margin-bottom: 8px;
}

.kpi {
  padding: 9px 10px;
  border-radius: 9px;
  border: 1px solid var(--border);
  background: var(--panel-2);
}

.kpi b {
  display: block;
  font-size: 17px;
  font-weight: 650;
  color: var(--text);
  font-variant-numeric: tabular-nums;
}

.kpi span {
  display: block;
  margin-top: 2px;
  font-size: 10.5px;
  color: var(--text-3);
}

.kpi.hot {
  border-color: var(--danger-line);
  background: var(--danger-soft);
}

.kpi.hot b {
  color: var(--danger-text);
}

.kpi.warn {
  border-color: var(--warn-line);
  background: var(--warn-soft);
}

.kpi.warn b {
  color: var(--warn-text);
}

.meta-line {
  margin: 0 0 12px 2px;
  font-size: 10.5px;
  color: var(--text-3);
}

/* 进度 */
.progress-card {
  border-color: var(--info-line);
}

.progress-top {
  display: flex;
  justify-content: space-between;
  margin-bottom: 8px;
  font-size: 11.5px;
  color: var(--text-2);
}

.phase {
  font-weight: 600;
}

.count {
  font-variant-numeric: tabular-nums;
  color: var(--text-3);
}

.track {
  height: 6px;
  border-radius: 999px;
  background: var(--fill);
  overflow: hidden;
}

.track-fill {
  display: block;
  height: 100%;
  border-radius: inherit;
  background: var(--accent-grad);
  transition: width 0.25s ease;
}

.progress-msg {
  margin-top: 8px;
  font-size: 11px;
  color: var(--text-2);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.progress-hint {
  margin-top: 4px;
  font-size: 10.5px;
  color: var(--text-3);
}

/* 关系图 */
.legend {
  display: flex;
  align-items: center;
  gap: 12px;
  font-size: 10.5px;
  color: var(--text-3);
}

.legend-item {
  display: inline-flex;
  align-items: center;
  gap: 5px;
}

.dot {
  width: 7px;
  height: 7px;
  border-radius: 2px;
}

.dot.win {
  background: var(--accent);
}

.dot.lose {
  background: var(--warn);
}

.link-btn {
  padding: 0;
  border: none;
  background: none;
  color: var(--info-text);
  font-size: 10.5px;
  cursor: pointer;
}

.graph {
  position: relative;
  /* 坐标写死 640：SVG 的 viewBox 和 HTML 节点必须用同一套像素，缩放会让连线和方块错位。
     窗口太窄时由下面 `.graph-scroll` 横向滚动，而不是把两者压变形。 */
  width: 640px;
  margin: 4px auto 0;
}

.graph-scroll {
  overflow-x: auto;
}

.graph-more {
  margin-top: 8px;
  font-size: 10.5px;
  line-height: 1.6;
  color: var(--text-3);
}

.links {
  position: absolute;
  inset: 0;
  width: 100%;
  height: 100%;
  pointer-events: none;
}

.link {
  fill: none;
  stroke: var(--warn);
  opacity: 0.42;
  transition: opacity 0.18s ease;
}

.link.dim {
  opacity: 0.07;
}

.col {
  position: absolute;
  top: 0;
  bottom: 0;
  width: 244px;
}

.col.left {
  left: 0;
}

.col.right {
  right: 0;
}

.node {
  position: absolute;
  left: 0;
  right: 0;
  height: 40px;
  display: flex;
  align-items: center;
  gap: 7px;
  padding: 0 9px;
  border-radius: 8px;
  border: 1px solid var(--border);
  background: var(--panel-2);
  color: var(--text-2);
  font-size: 11.5px;
  text-align: left;
  cursor: pointer;
  overflow: hidden;
  animation: node-in 0.28s ease both;
  animation-delay: calc(var(--i) * 22ms);
  transition: opacity 0.18s ease, border-color 0.18s ease, box-shadow 0.18s ease;
}

@keyframes node-in {
  from {
    opacity: 0;
    transform: translateY(4px);
  }
}

.node.winner {
  border-left: 3px solid var(--accent);
}

.node.loser {
  border-left: 3px solid var(--warn);
}

.node:hover {
  border-color: var(--border-strong);
  color: var(--text);
}

.node.focus {
  border-color: var(--accent-line);
  box-shadow: 0 0 0 2px var(--accent-ring);
  background: var(--panel);
}

.node.dim {
  opacity: 0.35;
}

.node .rank {
  flex: 0 0 auto;
  font-size: 10px;
  font-variant-numeric: tabular-nums;
  color: var(--text-3);
}

.node .name {
  flex: 1;
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.node .count {
  flex: 0 0 auto;
  padding: 1px 6px;
  border-radius: 999px;
  background: var(--fill);
  font-size: 10px;
  font-variant-numeric: tabular-nums;
  color: var(--text-2);
}

/* 排行 */
.bars {
  display: flex;
  flex-direction: column;
  gap: 7px;
  margin-top: 8px;
}

.bar-row {
  display: flex;
  align-items: center;
  gap: 8px;
  font-size: 11px;
}

.bar-rank {
  flex: 0 0 32px;
  color: var(--text-3);
  font-size: 10px;
  font-variant-numeric: tabular-nums;
}

.bar-name {
  flex: 0 0 150px;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  color: var(--text-2);
}

.bar-track {
  flex: 1;
  height: 7px;
  border-radius: 999px;
  background: var(--fill);
  overflow: hidden;
}

.bar-fill {
  display: block;
  height: 100%;
  border-radius: inherit;
  background: linear-gradient(90deg, var(--warn), var(--danger));
  opacity: 0.85;
}

.bar-val {
  flex: 0 0 auto;
  min-width: 58px;
  text-align: right;
  font-size: 10.5px;
  font-variant-numeric: tabular-nums;
  color: var(--text-2);
}

/* 目录 */
.dirs {
  display: flex;
  flex-direction: column;
  gap: 6px;
  margin-top: 8px;
}

.dir-row {
  display: flex;
  align-items: center;
  gap: 10px;
}

.dir-name {
  flex: 0 0 210px;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  font-size: 10.5px;
  color: var(--text-2);
}

.dir-track {
  flex: 1;
  height: 6px;
  border-radius: 999px;
  background: var(--fill);
  overflow: hidden;
}

.dir-fill {
  display: block;
  height: 100%;
  border-radius: inherit;
  background: var(--info-text);
  opacity: 0.6;
}

.dir-count {
  flex: 0 0 40px;
  text-align: right;
  font-size: 10.5px;
  font-variant-numeric: tabular-nums;
  color: var(--text-3);
}

/* 明细 */
.pairs {
  display: flex;
  flex-direction: column;
  gap: 6px;
  margin-top: 8px;
  list-style: none;
}

.pair {
  border-radius: 8px;
  border: 1px solid var(--border);
  background: var(--panel-2);
  overflow: hidden;
}

.pair-head {
  display: flex;
  align-items: center;
  gap: 7px;
  width: 100%;
  padding: 8px 10px;
  border: none;
  background: transparent;
  color: var(--text-2);
  font-size: 11.5px;
  text-align: left;
  cursor: pointer;
}

.pair-head:hover {
  background: var(--hover);
}

.chip {
  flex: 0 0 auto;
  padding: 1px 5px;
  border-radius: 4px;
  font-size: 10px;
  font-variant-numeric: tabular-nums;
}

.chip.win {
  background: var(--accent-soft);
  color: var(--accent-text);
}

.chip.lose {
  background: var(--warn-soft);
  color: var(--warn-text);
}

.pair-name {
  min-width: 0;
  max-width: 150px;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.arrow {
  flex: 0 0 auto;
  font-size: 10px;
  color: var(--text-3);
}

.pair-count {
  margin-left: auto;
  font-size: 10.5px;
  font-variant-numeric: tabular-nums;
  color: var(--text-3);
}

.pair-toggle {
  flex: 0 0 auto;
  color: var(--text-3);
}

.paths {
  padding: 2px 10px 9px 10px;
  border-top: 1px dashed var(--border);
  list-style: none;
}

.path {
  padding: 3px 0;
  font-size: 10.5px;
  color: var(--text-3);
  word-break: break-all;
}

.path code {
  font-size: 10.5px;
  color: var(--text-2);
}

.path.more {
  font-style: italic;
}

/* 空状态 */
.clean,
.empty {
  text-align: center;
  padding: 28px 20px;
}

.clean-icon,
.empty-icon {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  width: 48px;
  height: 48px;
  margin-bottom: 10px;
  border-radius: 50%;
  background: var(--ok-soft);
  color: var(--ok-text);
}

.empty-icon {
  background: var(--fill);
  color: var(--text-3);
}

.clean h3,
.empty h3 {
  margin-bottom: 6px;
  font-size: 13px;
  font-weight: 650;
}

.clean p,
.empty p {
  margin-bottom: 12px;
  font-size: 11.5px;
  line-height: 1.7;
}

.notes {
  background: var(--panel-2);
}

.note-line {
  font-size: 10.5px;
  line-height: 1.7;
  color: var(--text-3);
}

.note-line code {
  color: var(--text-2);
}

.small {
  font-size: 10.5px;
}

@media (max-width: 720px) {
  .kpis {
    grid-template-columns: repeat(2, 1fr);
  }

  .dir-name {
    flex-basis: 130px;
  }

  .bar-name {
    flex-basis: 100px;
  }
}
</style>
