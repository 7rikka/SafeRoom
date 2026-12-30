<script setup lang="ts">
import { computed, nextTick, onMounted, onUnmounted, ref, watch } from "vue";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { api, IS_TAURI, toMessage } from "@/api";
import Icon from "@/components/Icon.vue";
import type { ScriptDiffTarget, ScriptPair } from "@/types";

/**
 * 脚本比对窗口：并排显示原版脚本与当前 MOD 脚本。
 *
 * 行级 LCS 对齐后，同一行左右对照；有差异的行（改了 / 新增 / 删除）铺淡黄色底，
 * 一侧没有对应行的空白格用更淡的同色调，方便一眼看出是增是删。
 * 顶部工具栏支持在差异块之间跳转与全文搜索；脚本内容可鼠标拉选，
 * 右键菜单提供「全选 / 复制」。
 */

interface DiffRow {
  leftNo: number | null;
  left: string;
  rightNo: number | null;
  right: string;
  kind: "same" | "replace" | "del" | "add";
}

interface MatchPos {
  row: number;
  side: "left" | "right";
  start: number;
  end: number;
}

interface TextPart {
  text: string;
  hit: boolean;
  mi: number;
}

const EVENT = "script-diff://load";

const target = ref<ScriptDiffTarget | null>(null);
const pair = ref<ScriptPair | null>(null);
const loading = ref(false);
const errorText = ref("");
const bodyEl = ref<HTMLElement | null>(null);
let unlisten: UnlistenFn | null = null;
let loadSeq = 0;

/** 拆行：统一换行符，末尾那一个换行不额外算一行 */
function splitLines(text: string): string[] {
  const lines = text.replace(/\r\n?/g, "\n").split("\n");
  if (lines.length && lines[lines.length - 1] === "") lines.pop();
  return lines;
}

/** 比较用的归一化：忽略行首尾空白，避免 MOD 只改了缩进就把整篇标黄 */
function sameLine(a: string, b: string): boolean {
  return a.trim() === b.trim();
}

/** 行级 diff：LCS 对齐，连续的新增 / 删除配对成左右并排的「改了」行 */
function computeRows(leftText: string | null, rightText: string | null): DiffRow[] {
  const left = leftText == null ? [] : splitLines(leftText);
  const right = rightText == null ? [] : splitLines(rightText);
  const n = left.length;
  const m = right.length;
  const out: DiffRow[] = [];
  if (!n && !m) return out;

  // 脚本行数通常只有几十到几百行；超长文本退化按位置逐行比较，避免大矩阵占内存
  if (n * m > 4_000_000) {
    const max = Math.max(n, m);
    for (let i = 0; i < max; i++) {
      const l = i < n ? left[i] : null;
      const r = i < m ? right[i] : null;
      const same = l !== null && r !== null && sameLine(l, r);
      out.push({
        leftNo: l === null ? null : i + 1,
        left: l ?? "",
        rightNo: r === null ? null : i + 1,
        right: r ?? "",
        kind: same ? "same" : l === null ? "add" : r === null ? "del" : "replace",
      });
    }
    return out;
  }

  const stride = m + 1;
  const dp = new Uint32Array((n + 1) * stride);
  for (let i = n - 1; i >= 0; i--) {
    for (let j = m - 1; j >= 0; j--) {
      dp[i * stride + j] = sameLine(left[i], right[j])
        ? dp[(i + 1) * stride + j + 1] + 1
        : Math.max(dp[(i + 1) * stride + j], dp[i * stride + j + 1]);
    }
  }

  const del: number[] = [];
  const add: number[] = [];
  const flush = () => {
    if (!del.length && !add.length) return;
    const paired = Math.min(del.length, add.length);
    for (let k = 0; k < paired; k++) {
      out.push({
        leftNo: del[k] + 1,
        left: left[del[k]],
        rightNo: add[k] + 1,
        right: right[add[k]],
        kind: "replace",
      });
    }
    for (let k = paired; k < del.length; k++) {
      out.push({
        leftNo: del[k] + 1,
        left: left[del[k]],
        rightNo: null,
        right: "",
        kind: "del",
      });
    }
    for (let k = paired; k < add.length; k++) {
      out.push({
        leftNo: null,
        left: "",
        rightNo: add[k] + 1,
        right: right[add[k]],
        kind: "add",
      });
    }
    del.length = 0;
    add.length = 0;
  };

  let i = 0;
  let j = 0;
  while (i < n && j < m) {
    if (sameLine(left[i], right[j])) {
      flush();
      out.push({
        leftNo: i + 1,
        left: left[i],
        rightNo: j + 1,
        right: right[j],
        kind: "same",
      });
      i++;
      j++;
    } else if (dp[(i + 1) * stride + j] >= dp[i * stride + j + 1]) {
      del.push(i++);
    } else {
      add.push(j++);
    }
  }
  while (i < n) del.push(i++);
  while (j < m) add.push(j++);
  flush();
  return out;
}

const rows = computed<DiffRow[]>(() => {
  const p = pair.value;
  if (!p) return [];
  return computeRows(p.vanilla, p.current);
});

const stats = computed(() => {
  let changed = 0;
  let added = 0;
  let removed = 0;
  for (const row of rows.value) {
    if (row.kind === "same") continue;
    changed++;
    if (row.kind === "add" || row.kind === "replace") added++;
    if (row.kind === "del" || row.kind === "replace") removed++;
  }
  return { changed, added, removed };
});

const customNote = computed(() => {
  const p = pair.value;
  if (!p) return "";
  if (p.custom) return "官方没有这个脚本（MOD 新增），下方只显示 MOD 当前内容。";
  if (p.vanilla == null) {
    return "没读到原版脚本（可能没配置游戏目录，或原版包里没有这个文件），下方只显示 MOD 当前内容。";
  }
  if (p.current == null) return "MOD 包里没找到这个脚本，下方只显示原版内容。";
  return "";
});

/* ---------- 上一处 / 下一处差异 ---------- */

/** 连续的有差异行算一处差异（hunk），跳转时一站一站走 */
const hunks = computed<{ start: number; end: number }[]>(() => {
  const out: { start: number; end: number }[] = [];
  rows.value.forEach((row, i) => {
    if (row.kind === "same") return;
    const last = out[out.length - 1];
    if (last && i === last.end + 1) last.end = i;
    else out.push({ start: i, end: i });
  });
  return out;
});

const diffIndex = ref(-1);
const currentHunk = computed(() =>
  diffIndex.value >= 0 ? hunks.value[diffIndex.value] ?? null : null,
);

function isCurrentRow(i: number): boolean {
  const h = currentHunk.value;
  return !!h && i >= h.start && i <= h.end;
}

function scrollToRow(i: number, smooth = true) {
  const el = bodyEl.value?.querySelector<HTMLElement>(`.sd-cell.left[data-row="${i}"]`);
  el?.scrollIntoView({ block: "center", behavior: smooth ? "smooth" : "auto" });
}

function stepDiff(delta: number) {
  const total = hunks.value.length;
  if (!total) return;
  let next = diffIndex.value < 0 ? (delta > 0 ? 0 : total - 1) : diffIndex.value + delta;
  if (next < 0) next = total - 1;
  if (next >= total) next = 0;
  diffIndex.value = next;
  const h = hunks.value[next];
  if (h) scrollToRow(h.start);
}

/* ---------- 搜索 ---------- */

const query = ref("");
const matchIndex = ref(0);

const matches = computed<MatchPos[]>(() => {
  const q = query.value.trim().toLowerCase();
  if (!q) return [];
  const out: MatchPos[] = [];
  rows.value.forEach((row, i) => {
    for (const side of ["left", "right"] as const) {
      const text = side === "left" ? row.left : row.right;
      if (!text) continue;
      const lower = text.toLowerCase();
      let from = 0;
      while (from <= lower.length - q.length) {
        const at = lower.indexOf(q, from);
        if (at < 0) break;
        out.push({ row: i, side, start: at, end: at + q.length });
        from = at + Math.max(1, q.length);
      }
    }
  });
  return out;
});

const searchTotal = computed(() => matches.value.length);

const matchMap = computed(() => {
  const map = new Map<string, { start: number; end: number; mi: number }[]>();
  matches.value.forEach((m, mi) => {
    const key = `${m.row}:${m.side}`;
    const list = map.get(key);
    if (list) list.push({ start: m.start, end: m.end, mi });
    else map.set(key, [{ start: m.start, end: m.end, mi }]);
  });
  return map;
});

function segments(
  rowIndex: number,
  side: "left" | "right",
  text: string,
  map: Map<string, { start: number; end: number; mi: number }[]>,
): TextPart[] {
  const hits = map.get(`${rowIndex}:${side}`);
  if (!hits || !hits.length) return [{ text, hit: false, mi: -1 }];
  const out: TextPart[] = [];
  let pos = 0;
  for (const h of hits) {
    if (h.start > pos) out.push({ text: text.slice(pos, h.start), hit: false, mi: -1 });
    out.push({ text: text.slice(h.start, h.end), hit: true, mi: h.mi });
    pos = h.end;
  }
  if (pos < text.length) out.push({ text: text.slice(pos), hit: false, mi: -1 });
  return out;
}

/** 渲染用：每行带上搜索命中片段 */
const viewRows = computed(() => {
  const map = matchMap.value;
  return rows.value.map((row, index) => ({
    ...row,
    index,
    leftParts: segments(index, "left", row.left, map),
    rightParts: segments(index, "right", row.right, map),
  }));
});

function scrollToMatch() {
  const el = bodyEl.value?.querySelector<HTMLElement>(`.sd-hit[data-mi="${matchIndex.value}"]`);
  el?.scrollIntoView({ block: "center", behavior: "smooth" });
}

function stepMatch(delta: number) {
  const total = matches.value.length;
  if (!total) return;
  let next = matchIndex.value + delta;
  if (next < 0) next = total - 1;
  if (next >= total) next = 0;
  matchIndex.value = next;
  void nextTick(scrollToMatch);
}

function onSearchEnter(e: KeyboardEvent) {
  stepMatch(e.shiftKey ? -1 : 1);
}

function clearSearch() {
  query.value = "";
}

watch(query, () => {
  matchIndex.value = 0;
  if (matches.value.length) void nextTick(scrollToMatch);
});

/* ---------- 右键菜单：全选 / 复制 ---------- */

const menu = ref<{ x: number; y: number } | null>(null);
const canCopy = ref(false);
const hint = ref("");
/** 右键点击的是哪一栏：全选只选这一栏，避免把左右两边一起选上 */
const menuSide = ref<"left" | "right" | null>(null);
/** 拖选起始栏：按住鼠标期间把另一栏临时设为不可选，鼠标滑过去也不会串选 */
const dragLock = ref<"left" | "right" | null>(null);
let hintTimer: number | undefined;

function onBodyPointerDown(e: PointerEvent) {
  if (e.button !== 0) {
    dragLock.value = null;
    return;
  }
  const el = e.target as HTMLElement | null;
  const cell = el ? el.closest<HTMLElement>(".sd-cell") : null;
  dragLock.value = cell ? (cell.classList.contains("left") ? "left" : "right") : null;
}

function endDragLock() {
  dragLock.value = null;
}

function flashHint(text: string) {
  hint.value = text;
  window.clearTimeout(hintTimer);
  hintTimer = window.setTimeout(() => {
    hint.value = "";
  }, 1500);
}

function hasSelectionInBody(): boolean {
  const sel = window.getSelection();
  const body = bodyEl.value;
  if (!sel || sel.isCollapsed || !body) return false;
  const inside = (node: Node | null) => !!node && (body === node || body.contains(node));
  return inside(sel.anchorNode) && inside(sel.focusNode);
}

function onBodyContextMenu(e: MouseEvent) {
  e.preventDefault();
  const target = e.target as HTMLElement | null;
  const cell = target ? target.closest<HTMLElement>(".sd-cell") : null;
  menuSide.value = cell ? (cell.classList.contains("left") ? "left" : "right") : null;
  const w = 150;
  const h = 78;
  menu.value = {
    x: Math.max(6, Math.min(e.clientX, window.innerWidth - w)),
    y: Math.max(6, Math.min(e.clientY, window.innerHeight - h)),
  };
  canCopy.value = hasSelectionInBody();
}

function closeMenu() {
  menu.value = null;
}

function onWindowBlur() {
  closeMenu();
  endDragLock();
}

function selectAll() {
  const body = bodyEl.value;
  const sel = window.getSelection();
  if (!body || !sel) return;
  // 左栏与右栏在 DOM 里各自连续排列：只选右键所在那一栏的脚本正文，
  // 这样「全选」不会把另一侧的内容也带上（行号列 user-select: none，本就不入选区）
  const side = menuSide.value;
  const scope = side
    ? Array.from(body.querySelectorAll<HTMLElement>(`.sd-cell.${side} .sd-code`))
    : [];
  const range = document.createRange();
  if (scope.length) {
    range.setStart(scope[0], 0);
    const last = scope[scope.length - 1];
    range.setEnd(last, last.childNodes.length);
  } else {
    const grid = body.querySelector<HTMLElement>(".sd-grid");
    if (!grid) return;
    range.selectNodeContents(grid);
  }
  sel.removeAllRanges();
  sel.addRange(range);
  canCopy.value = true;
  closeMenu();
}

async function copySelection() {
  const sel = window.getSelection();
  const text = sel?.toString() ?? "";
  if (!text) return;
  let ok = false;
  try {
    await navigator.clipboard.writeText(text);
    ok = true;
  } catch {
    try {
      ok = document.execCommand("copy");
    } catch {
      ok = false;
    }
  }
  closeMenu();
  if (ok) flashHint("已复制");
  else flashHint("复制失败");
}

/* ---------- 加载 ---------- */

async function load(t: ScriptDiffTarget) {
  target.value = t;
  const seq = ++loadSeq;
  loading.value = true;
  errorText.value = "";
  pair.value = null;
  closeMenu();
  query.value = "";
  diffIndex.value = -1;
  try {
    const res = await api.weaponScriptPair(t.libraryId ?? null, t.fileName, t.script);
    if (seq !== loadSeq) return;
    pair.value = res;
    await nextTick();
    if (seq !== loadSeq) return;
    if (hunks.value.length) {
      diffIndex.value = 0;
      scrollToRow(hunks.value[0].start, false);
    } else {
      bodyEl.value?.scrollTo({ top: 0 });
    }
  } catch (e) {
    if (seq !== loadSeq) return;
    errorText.value = toMessage(e);
  } finally {
    if (seq === loadSeq) loading.value = false;
  }
}

onMounted(() => {
  window.addEventListener("pointerdown", closeMenu);
  window.addEventListener("pointerup", endDragLock);
  window.addEventListener("pointercancel", endDragLock);
  window.addEventListener("blur", onWindowBlur);
  void (async () => {
    try {
      unlisten = await listen<ScriptDiffTarget>(EVENT, (event) => {
        if (event.payload) void load(event.payload);
      });
    } catch {
      /* 浏览器预览模式没有 Tauri 事件 */
    }
    let cur: ScriptDiffTarget | null = null;
    try {
      cur = await api.scriptDiffCurrent();
    } catch {
      cur = null;
    }
    if (cur) {
      await load(cur);
    } else if (!IS_TAURI) {
      // 浏览器预览：直接拿一份演示脚本画出来
      await load({
        libraryId: null,
        fileName: "weapon_demo.vpk",
        script: "scripts/weapon_rifle.txt",
        name: "M16 突击步枪",
      });
    }
  })();
});

onUnmounted(() => {
  window.removeEventListener("pointerdown", closeMenu);
  window.removeEventListener("pointerup", endDragLock);
  window.removeEventListener("pointercancel", endDragLock);
  window.removeEventListener("blur", onWindowBlur);
  window.clearTimeout(hintTimer);
  unlisten?.();
  unlisten = null;
});
</script>

<template>
  <div class="sd">
    <header class="sd-bar">
      <div class="sd-title">
        <Icon name="code" :size="15" />
        <strong>{{ pair?.name || target?.name || "脚本比对" }}</strong>
        <span v-if="pair?.printName && pair.printName !== pair?.name" class="sd-en">
          {{ pair.printName }}
        </span>
        <code class="sd-path">{{ pair?.script || target?.script || "" }}</code>
      </div>
      <div class="sd-meta">
        <span v-if="pair && !loading && !errorText" class="sd-stat">
          差异 <b>{{ stats.changed }}</b> 行
          <template v-if="stats.changed">
            <em class="add">+{{ stats.added }}</em>
            <em class="del">-{{ stats.removed }}</em>
          </template>
        </span>
        <span class="sd-legend"><i /> 淡黄底 = 有差异</span>
      </div>
    </header>

    <!-- 工具栏：差异跳转 + 搜索 -->
    <div v-if="pair && !loading && !errorText" class="sd-tools">
      <div class="sd-tool-group">
        <button
          type="button"
          class="sd-btn"
          :disabled="!hunks.length"
          title="跳到上一处差异"
          @click="stepDiff(-1)"
        >
          <Icon name="chevronLeft" :size="12" />
          上一处差异
        </button>
        <span class="sd-pos" :title="hunks.length ? '当前第几处差异' : ''">
          {{ hunks.length ? `${diffIndex + 1} / ${hunks.length}` : "无差异" }}
        </span>
        <button
          type="button"
          class="sd-btn"
          :disabled="!hunks.length"
          title="跳到下一处差异"
          @click="stepDiff(1)"
        >
          下一处差异
          <Icon name="chevronRight" :size="12" />
        </button>
      </div>

      <div class="sd-search">
        <Icon name="search" :size="13" />
        <input
          v-model="query"
          class="sd-search-input"
          type="text"
          spellcheck="false"
          placeholder="搜索脚本内容…"
          title="按 Enter 下一个，Shift+Enter 上一个"
          @keydown.enter.prevent="onSearchEnter"
          @keydown.esc.prevent.stop="clearSearch"
        />
        <span v-if="query.trim()" class="sd-search-count">
          {{ searchTotal ? `${matchIndex + 1} / ${searchTotal}` : "无结果" }}
        </span>
        <button
          v-if="query"
          type="button"
          class="sd-btn icon-only ghost"
          title="清空搜索"
          @click="clearSearch"
        >
          ×
        </button>
        <button
          type="button"
          class="sd-btn icon-only"
          :disabled="!searchTotal"
          title="上一个匹配（Shift+Enter）"
          @click="stepMatch(-1)"
        >
          <Icon name="chevronLeft" :size="12" />
        </button>
        <button
          type="button"
          class="sd-btn icon-only"
          :disabled="!searchTotal"
          title="下一个匹配（Enter）"
          @click="stepMatch(1)"
        >
          <Icon name="chevronRight" :size="12" />
        </button>
      </div>
    </div>

    <div v-if="loading" class="sd-state">正在读取原版与 MOD 脚本…</div>
    <div v-else-if="errorText" class="sd-state err">{{ errorText }}</div>
    <div v-else-if="!pair" class="sd-state">没有指定的比对目标。</div>
    <template v-else>
      <p v-if="customNote" class="sd-note">{{ customNote }}</p>
      <p v-else-if="!stats.changed" class="sd-note same">两边的脚本内容完全一致。</p>

      <div class="sd-cols">
        <div class="sd-colhead">
          <span>原版脚本</span>
          <em>官方</em>
        </div>
        <div class="sd-colhead">
          <span>MOD 当前</span>
          <em>当前</em>
        </div>
      </div>

      <div
        ref="bodyEl"
        class="sd-body"
        aria-label="脚本差异"
        @pointerdown="onBodyPointerDown"
        @contextmenu="onBodyContextMenu"
        @scroll="closeMenu"
      >
        <!-- 左栏所有格子连续排在前面、右栏所有格子排在后面：这样在一栏里拖选不会把另一栏带进来；
             每格用 grid-row 显式定位到同一行，行高由两侧较高的一格决定 -->
        <div v-if="viewRows.length" class="sd-grid" :class="dragLock ? `lock-${dragLock}` : null">
          <template v-for="row in viewRows" :key="'L' + row.index">
            <div
              class="sd-cell left"
              :class="[row.kind, { empty: row.leftNo === null, current: isCurrentRow(row.index) }]"
              :style="{ gridRow: row.index + 1 }"
              :data-row="row.index"
            >
              <span class="sd-no">{{ row.leftNo ?? "" }}</span>
              <pre class="sd-code"><template v-for="(p, pi) in row.leftParts" :key="pi"><span v-if="p.hit" class="sd-hit" :class="{ on: p.mi === matchIndex }" :data-mi="p.mi">{{ p.text }}</span><template v-else>{{ p.text }}</template></template></pre>
            </div>
          </template>
          <template v-for="row in viewRows" :key="'R' + row.index">
            <div
              class="sd-cell right"
              :class="[row.kind, { empty: row.rightNo === null, current: isCurrentRow(row.index) }]"
              :style="{ gridRow: row.index + 1 }"
              :data-row="row.index"
            >
              <span class="sd-no">{{ row.rightNo ?? "" }}</span>
              <pre class="sd-code"><template v-for="(p, pi) in row.rightParts" :key="pi"><span v-if="p.hit" class="sd-hit" :class="{ on: p.mi === matchIndex }" :data-mi="p.mi">{{ p.text }}</span><template v-else>{{ p.text }}</template></template></pre>
            </div>
          </template>
        </div>
        <p v-else class="sd-state">两边都是空脚本。</p>
      </div>
    </template>

    <!-- 脚本内容区的右键菜单 -->
    <div
      v-if="menu"
      class="sd-menu"
      :style="{ left: `${menu.x}px`, top: `${menu.y}px` }"
      role="menu"
      @pointerdown.stop
      @contextmenu.prevent
    >
      <button type="button" class="sd-menu-item" role="menuitem" @click="selectAll">
        <span>全选</span>
        <em>Ctrl+A</em>
      </button>
      <button
        type="button"
        class="sd-menu-item"
        role="menuitem"
        :disabled="!canCopy"
        @click="copySelection"
      >
        <span>复制</span>
        <em>Ctrl+C</em>
      </button>
    </div>

    <div v-if="hint" class="sd-toast">{{ hint }}</div>
  </div>
</template>

<style scoped>
.sd {
  /* global.css 里 body::before 是一层 fixed 的装饰背景（z-index: 0），
     没定位的容器会被它整个盖住，所以这里必须抬一层 */
  position: relative;
  z-index: 1;
  display: flex;
  flex-direction: column;
  height: 100vh;
  background: var(--bg, #f6f7f9);
  color: var(--text, #1f2733);
  font-size: 12px;
  /* 差异高亮：浅色主题用淡黄，深色主题换成同色调的暗黄 */
  --sd-diff-bg: #fff7cc;
  --sd-diff-empty: #fffbeb;
  --sd-diff-edge: #e2b43c;
  /* 搜索命中：比差异底色更饱和的亮黄，当前命中再深一档 */
  --sd-find: #ffe066;
  --sd-find-on: #ffb020;
}

[data-theme="dark"] .sd {
  --sd-diff-bg: rgba(214, 158, 46, 0.2);
  --sd-diff-empty: rgba(214, 158, 46, 0.08);
  --sd-diff-edge: #c08a24;
  --sd-find: rgba(255, 214, 102, 0.42);
  --sd-find-on: #ffb020;
}

.sd-bar {
  flex: 0 0 auto;
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 14px;
  padding: 10px 14px;
  background: var(--panel, #fff);
  border-bottom: 1px solid var(--border, #e2e6ec);
}

.sd-title {
  display: flex;
  align-items: center;
  gap: 8px;
  min-width: 0;
  color: var(--text-2, #5d6878);
}

.sd-title strong {
  flex: 0 0 auto;
  font-size: 13.5px;
  color: var(--text, #1f2733);
}

.sd-en {
  flex: 0 0 auto;
  font-size: 11px;
  color: var(--text-3, #8a94a3);
}

.sd-path {
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  font-family: var(--mono, ui-monospace, monospace);
  font-size: 11px;
  color: var(--text-3, #8a94a3);
}

.sd-meta {
  flex: 0 0 auto;
  display: flex;
  align-items: center;
  gap: 10px;
  font-size: 11px;
  color: var(--text-2, #5d6878);
}

.sd-stat {
  display: inline-flex;
  align-items: center;
  gap: 5px;
  padding: 2px 9px;
  border-radius: 999px;
  background: var(--warn-soft, rgba(214, 158, 46, 0.14));
  color: var(--warn-text, #96631a);
}

.sd-stat b {
  font-weight: 700;
}

.sd-stat em {
  font-style: normal;
  font-family: var(--mono, ui-monospace, monospace);
  font-size: 10.5px;
}

.sd-stat em.add {
  color: var(--ok-text, #2f8f55);
}

.sd-stat em.del {
  color: var(--danger, #d64545);
}

.sd-legend {
  display: inline-flex;
  align-items: center;
  gap: 5px;
  color: var(--text-3, #8a94a3);
}

.sd-legend i {
  width: 11px;
  height: 11px;
  border-radius: 2px;
  background: var(--sd-diff-bg);
  border: 1px solid var(--sd-diff-edge);
}

/* ---------- 工具栏 ---------- */

.sd-tools {
  flex: 0 0 auto;
  display: flex;
  align-items: center;
  gap: 12px;
  padding: 7px 14px;
  background: var(--panel-2, #f3f5f8);
  border-bottom: 1px solid var(--border, #e2e6ec);
  flex-wrap: wrap;
}

.sd-tool-group {
  display: inline-flex;
  align-items: center;
  gap: 6px;
}

.sd-btn {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  gap: 3px;
  height: 26px;
  padding: 0 9px;
  border-radius: 7px;
  border: 1px solid var(--border, #e2e6ec);
  background: var(--panel, #fff);
  color: var(--text-2, #5d6878);
  font: inherit;
  font-size: 11.5px;
  cursor: pointer;
  white-space: nowrap;
  transition: background 0.12s, color 0.12s, border-color 0.12s;
}

.sd-btn:hover:not(:disabled) {
  color: var(--text, #1f2733);
  border-color: var(--warn-line, var(--border, #e2e6ec));
  background: var(--hover, #f5f6f8);
}

.sd-btn:disabled {
  opacity: 0.45;
  cursor: default;
}

.sd-btn.icon-only {
  padding: 0 5px;
}

.sd-btn.ghost {
  border-color: transparent;
  background: transparent;
  font-size: 14px;
  line-height: 1;
  color: var(--text-3, #8a94a3);
}

.sd-pos {
  min-width: 42px;
  text-align: center;
  font-size: 11px;
  color: var(--text-3, #8a94a3);
  font-variant-numeric: tabular-nums;
}

.sd-search {
  margin-left: auto;
  display: inline-flex;
  align-items: center;
  gap: 5px;
  height: 28px;
  padding: 0 6px 0 8px;
  border-radius: 8px;
  border: 1px solid var(--border, #e2e6ec);
  background: var(--panel, #fff);
  color: var(--text-3, #8a94a3);
}

.sd-search:focus-within {
  border-color: var(--accent, #e05252);
}

.sd-search-input {
  width: 170px;
  border: none;
  outline: none;
  background: transparent;
  color: var(--text, #1f2733);
  font: inherit;
  font-size: 11.5px;
  user-select: text;
}

.sd-search-input::placeholder {
  color: var(--text-3, #8a94a3);
}

.sd-search-count {
  flex: 0 0 auto;
  font-size: 11px;
  color: var(--text-3, #8a94a3);
  font-variant-numeric: tabular-nums;
  white-space: nowrap;
}

.sd-note {
  flex: 0 0 auto;
  margin: 10px 14px 0;
  padding: 7px 10px;
  border-radius: 8px;
  background: var(--warn-soft, rgba(214, 158, 46, 0.14));
  color: var(--warn-text, #96631a);
  font-size: 11.5px;
}

.sd-note.same {
  background: var(--ok-soft, rgba(53, 163, 95, 0.12));
  color: var(--ok-text, #2f8f55);
}

.sd-cols {
  flex: 0 0 auto;
  display: grid;
  grid-template-columns: minmax(0, 1fr) minmax(0, 1fr);
  margin-top: 10px;
  background: var(--panel-2, #f3f5f8);
  border-top: 1px solid var(--border, #e2e6ec);
  border-bottom: 1px solid var(--border, #e2e6ec);
}

.sd-colhead {
  display: flex;
  align-items: center;
  gap: 7px;
  padding: 7px 12px 7px 58px;
  font-size: 11.5px;
  font-weight: 600;
  color: var(--text, #1f2733);
}

.sd-colhead + .sd-colhead {
  border-left: 1px solid var(--border, #e2e6ec);
}

.sd-colhead em {
  font-style: normal;
  font-weight: 400;
  font-size: 10px;
  padding: 1px 6px;
  border-radius: 999px;
  color: var(--text-3, #8a94a3);
  background: var(--panel, #fff);
  border: 1px solid var(--border, #e2e6ec);
}

.sd-body {
  flex: 1 1 auto;
  min-height: 0;
  overflow: auto;
  background: var(--panel, #fff);
}

.sd-grid {
  display: grid;
  grid-template-columns: minmax(0, 1fr) minmax(0, 1fr);
}

.sd-cell {
  display: flex;
  align-items: flex-start;
  min-width: 0;
  padding: 2px 10px 2px 0;
  background: var(--panel, #fff);
  border-bottom: 1px solid var(--line-soft, #eef1f5);
}

.sd-cell.left {
  grid-column: 1;
  border-right: 1px solid var(--border, #e2e6ec);
}

.sd-cell.right {
  grid-column: 2;
}

/* 按住鼠标拖选时，非起始栏临时不可选，鼠标滑过去也不会把另一栏选进来 */
.sd-grid.lock-left .sd-cell.right .sd-code,
.sd-grid.lock-right .sd-cell.left .sd-code {
  user-select: none;
  -webkit-user-select: none;
}

.sd-no {
  flex: 0 0 48px;
  padding-right: 10px;
  text-align: right;
  font-family: var(--mono, ui-monospace, monospace);
  font-size: 10.5px;
  line-height: 19px;
  color: var(--text-3, #8a94a3);
  user-select: none;
}

.sd-code {
  flex: 1 1 auto;
  min-width: 0;
  margin: 0;
  font-family: var(--mono, ui-monospace, monospace);
  font-size: 11.5px;
  line-height: 19px;
  white-space: pre-wrap;
  overflow-wrap: anywhere;
  color: var(--text, #1f2733);
  /* 脚本内容区允许鼠标拉选（body 全局是 user-select: none） */
  user-select: text;
  -webkit-user-select: text;
  cursor: text;
}

.sd-code::selection,
.sd-code *::selection {
  background: color-mix(in srgb, var(--accent, #e05252) 30%, transparent);
}

/* 差异行：淡黄色底 + 左侧一条稍深的竖线；一侧缺行的空格用更淡的同色调 */
.sd-cell.replace,
.sd-cell.add,
.sd-cell.del {
  background: var(--sd-diff-bg);
  box-shadow: inset 3px 0 0 var(--sd-diff-edge);
}

.sd-cell.replace.empty,
.sd-cell.add.empty,
.sd-cell.del.empty {
  background: var(--sd-diff-empty);
  box-shadow: none;
}

/* 当前跳转到的差异块：边框再圈一下，和淡黄底区分开 */
.sd-cell.current:not(.empty) {
  box-shadow: inset 3px 0 0 var(--warn, #c08a24), inset 0 0 0 1px var(--warn-line, var(--warn, #c08a24));
}

/* 搜索命中 */
.sd-hit {
  border-radius: 2px;
  background: var(--sd-find);
  color: inherit;
}

.sd-hit.on {
  background: var(--sd-find-on);
  color: #1a1a1a;
  box-shadow: 0 0 0 1px color-mix(in srgb, var(--sd-find-on) 70%, #000);
}

[data-theme="dark"] .sd-hit.on {
  color: #1a1a1a;
}

.sd-state {
  margin: 0;
  padding: 36px 18px;
  text-align: center;
  color: var(--text-2, #5d6878);
  font-size: 12px;
}

.sd-state.err {
  color: var(--danger, #d64545);
}

/* ---------- 右键菜单 ---------- */

.sd-menu {
  position: fixed;
  z-index: 30;
  min-width: 142px;
  padding: 4px;
  border-radius: 9px;
  border: 1px solid var(--border, #e2e6ec);
  background: var(--panel, #fff);
  box-shadow: 0 10px 28px rgba(0, 0, 0, 0.16);
}

.sd-menu-item {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 18px;
  width: 100%;
  height: 28px;
  padding: 0 9px;
  border: none;
  border-radius: 6px;
  background: transparent;
  color: var(--text, #1f2733);
  font: inherit;
  font-size: 12px;
  text-align: left;
  cursor: pointer;
}

.sd-menu-item em {
  font-style: normal;
  font-size: 10.5px;
  color: var(--text-3, #8a94a3);
}

.sd-menu-item:hover:not(:disabled) {
  background: var(--hover, var(--fill, #f2f4f7));
}

.sd-menu-item:disabled {
  opacity: 0.4;
  cursor: default;
}

.sd-toast {
  position: fixed;
  left: 50%;
  bottom: 28px;
  transform: translateX(-50%);
  padding: 6px 14px;
  border-radius: 999px;
  background: var(--text, #1f2733);
  color: var(--bg, #fff);
  font-size: 11.5px;
  box-shadow: 0 8px 22px rgba(0, 0, 0, 0.2);
  pointer-events: none;
  z-index: 40;
}
</style>
