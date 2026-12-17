<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch } from "vue";
import { api, toMessage } from "@/api";
import Icon from "@/components/Icon.vue";
import { useToast } from "@/composables/useToast";
import { copyText } from "@/utils";
import type { VanillaPage } from "@/types";

/**
 * 工具箱「游戏路径」：看官方 VPK / 散装文件里有哪些路径、每条路径来自哪里、
 * 多处同时命中时谁在生效。
 *
 * 索引是应用启动时按游戏目录建好缓存的（见 Rust `vanilla.rs`），这里只做查询：
 * 关键字 / 筛选 / 排序 / 分页全部下推给后端，一次只取一页（八万条路径不可能
 * 整包塞给前端）。查询互相竞速时用自增序号只认最后一次的结果。
 */
const toast = useToast();
const PAGE_SIZE = 50;

/** VPK 来源：请父级（工具箱）切到 VPK 页签打开这个包并定位到该文件 */
const emit = defineEmits<{
  (e: "open-vpk", payload: { vpk: string; entry: string }): void;
}>();

type CoverageKey = "all" | "multi" | "single";
type SourceKey = "all" | "vpk" | "loose";
type SortKey = "path" | "sources";

/** 覆盖情况：一条路径命中几处来源，与生效来源独立、可组合。 */
const COVERAGE_FILTERS: { key: CoverageKey; label: string; hint: string }[] = [
  { key: "all", label: "全部", hint: "不限定覆盖情况" },
  { key: "multi", label: "相互覆盖", hint: "同一条路径在多个来源里都出现" },
  { key: "single", label: "单一来源", hint: "只命中一个来源、没有发生覆盖的路径" },
];

/** 生效来源：最终被游戏读取的那份来自哪里，与覆盖情况独立、可组合。 */
const SOURCE_FILTERS: { key: SourceKey; label: string; hint: string }[] = [
  { key: "all", label: "全部", hint: "不限定生效来源" },
  { key: "vpk", label: "生效为 VPK", hint: "正在生效的来源是官方 pak01_dir.vpk" },
  { key: "loose", label: "生效为散装", hint: "正在生效的来源是游戏目录里的散装文件" },
];

const SORTS: { key: SortKey; label: string; hint: string }[] = [
  { key: "path", label: "路径 A→Z", hint: "按路径字典序排" },
  { key: "sources", label: "来源数优先", hint: "相互覆盖最多的排前面" },
];

const query = ref("");
const coverage = ref<CoverageKey>("all");
const source = ref<SourceKey>("all");
const sort = ref<SortKey>("path");
const page = ref(1);

const data = ref<VanillaPage | null>(null);
const loading = ref(false);
const error = ref("");
const listEl = ref<HTMLElement | null>(null);

let seq = 0;
let timer: number | null = null;

async function load() {
  const mine = ++seq;
  loading.value = true;
  error.value = "";
  try {
    const res = await api.vanillaPaths({
      query: query.value,
      coverage: coverage.value,
      source: source.value,
      sort: sort.value,
      page: page.value,
      pageSize: PAGE_SIZE,
    });
    if (mine !== seq) return;
    data.value = res;
    // 后端把页码夹回合法范围（比如筛选后页数变少），这里跟着对齐
    if (res.page !== page.value) page.value = res.page;
  } catch (err) {
    if (mine !== seq) return;
    error.value = toMessage(err);
  } finally {
    if (mine === seq) loading.value = false;
  }
}

/** 换筛选 / 换排序 / 翻页后回到列表顶部（列表本身不重建，滚动位置会留着） */
function scrollListTop() {
  if (listEl.value) listEl.value.scrollTop = 0;
}

function reload() {
  page.value = 1;
  scrollListTop();
  void load();
}

function goPage(next: number) {
  if (next === page.value) return;
  page.value = next;
  scrollListTop();
  void load();
}

watch(query, () => {
  if (timer !== null) window.clearTimeout(timer);
  timer = window.setTimeout(() => {
    timer = null;
    reload();
  }, 180);
});

watch([coverage, source, sort], reload);

onMounted(load);
onBeforeUnmount(() => {
  if (timer !== null) window.clearTimeout(timer);
});

const totalPages = computed(() => {
  const d = data.value;
  if (!d) return 1;
  return Math.max(1, Math.ceil(d.totalMatched / d.pageSize));
});

const rangeText = computed(() => {
  const d = data.value;
  if (!d) return loading.value ? "正在读取索引…" : "";
  if (d.totalMatched === 0) return "没有匹配的路径";
  const from = (d.page - 1) * d.pageSize + 1;
  const to = Math.min(d.page * d.pageSize, d.totalMatched);
  return `第 ${from}–${to} 条 · 共命中 ${d.totalMatched.toLocaleString()} 条`;
});

/**
 * 来源路径只显示游戏目录之后的部分（`update\pak01_dir.vpk`、
 * `left4dead2_dlc1\left4dead2\materials\...`）：前面那一长串安装路径每条都一样，
 * 既占地方又把真正用来区分来源的尾巴挤到第二行。复制 / 定位仍用完整路径。
 */
function relPath(full: string): string {
  const dir = data.value?.gameDir;
  if (!dir) return full;
  const base = `${dir.replace(/\//g, "\\").replace(/\\+$/, "")}\\`;
  const path = full.replace(/\//g, "\\");
  if (path.toLowerCase().startsWith(base.toLowerCase())) return path.slice(base.length);
  return full;
}

async function copy(text: string, what: string) {
  const ok = await copyText(text);
  if (ok) toast.success(`已复制${what}`);
  else toast.error("复制失败，可以手动选中文本");
}

async function reveal(path: string) {
  try {
    const ok = await api.revealPath(path);
    if (!ok) toast.info("文件不在原位了，已尝试打开它所在的文件夹");
  } catch (err) {
    toast.error(toMessage(err));
  }
}
</script>

<template>
  <div class="card panel vp">
    <div class="panel-head">
      <h2>游戏路径</h2>
      <div class="vp-help">
        <button
          class="vp-help-btn"
          type="button"
          aria-label="查看游戏路径说明"
          aria-describedby="vp-help-pop"
        >
          <Icon name="info" :size="13" />
          说明
        </button>
        <div id="vp-help-pop" class="vp-help-pop" role="tooltip">
          官方五份 <code>pak01_dir.vpk</code> 与游戏目录里的散装资源索引。同一条路径命中多处时，
          按游戏搜索顺序（<code>update → dlc3 → dlc2 → dlc1 → left4dead2</code>，同一内容根内散装优先于 VPK）
          列出<strong>全部来源</strong>，标「生效中」的就是游戏实际会读的那份。
        </div>
      </div>
    </div>

    <div v-if="data" class="vp-stats">
      <span class="vp-stat">
        <b>{{ data.totalPaths.toLocaleString() }}</b> 条路径
      </span>
      <span class="vp-stat is-multi" :class="{ zero: data.multiPaths === 0 }">
        <b>{{ data.multiPaths.toLocaleString() }}</b> 条相互覆盖
      </span>
      <span class="vp-stat">
        <b>{{ data.vpkSources.toLocaleString() }}</b> 个 VPK 来源
        <i>（涉及 {{ data.vpkPaths.toLocaleString() }} 条路径）</i>
      </span>
      <span class="vp-stat">
        <b>{{ data.looseSources.toLocaleString() }}</b> 个散装来源
        <i>（涉及 {{ data.loosePaths.toLocaleString() }} 条路径）</i>
      </span>
    </div>

    <div class="vp-bar">
      <label class="vp-search">
        <Icon name="search" :size="14" />
        <input
          v-model="query"
          type="text"
          spellcheck="false"
          autocomplete="off"
          placeholder="按路径关键字过滤，例如 sound/weapons/katana"
        />
        <button
          v-if="query"
          class="vp-icon-btn"
          type="button"
          title="清空关键字"
          @click="query = ''"
        >
          <Icon name="x" :size="12" />
        </button>
      </label>

      <div class="vp-seg" role="group" aria-label="覆盖情况筛选">
        <button
          v-for="f in COVERAGE_FILTERS"
          :key="f.key"
          class="vp-seg-btn"
          :class="{ active: coverage === f.key }"
          :title="f.hint"
          @click="coverage = f.key"
        >
          {{ f.label }}
        </button>
      </div>

      <div class="vp-seg" role="group" aria-label="生效来源筛选">
        <button
          v-for="f in SOURCE_FILTERS"
          :key="f.key"
          class="vp-seg-btn"
          :class="{ active: source === f.key }"
          :title="f.hint"
          @click="source = f.key"
        >
          {{ f.label }}
        </button>
      </div>

      <div class="vp-seg" role="group" aria-label="排序">
        <button
          v-for="s in SORTS"
          :key="s.key"
          class="vp-seg-btn"
          :class="{ active: sort === s.key }"
          :title="s.hint"
          @click="sort = s.key"
        >
          {{ s.label }}
        </button>
      </div>
    </div>

    <div v-if="error" class="vp-empty is-error">
      <Icon name="alert" :size="15" />
      <span>{{ error }}</span>
      <button class="vp-link" @click="load">重试</button>
    </div>

    <div v-else-if="data && !data.gameDir" class="vp-empty">
      <Icon name="info" :size="17" />
      <p class="vp-empty-title">还没有定位到游戏目录，游戏路径索引是空的</p>
      <p class="vp-empty-hint">
        在「设置」里选好 Left 4 Dead 2 的游戏目录后重启应用，这里才能读到官方的五份
        <code>pak01_dir.vpk</code> 与散装资源。
      </p>
    </div>

    <div v-else-if="data && data.entries.length === 0" class="vp-empty">
      <Icon name="info" :size="17" />
      <p class="vp-empty-title">没有符合条件的路径</p>
      <p class="vp-empty-hint">换个关键字，或把筛选切回「全部」。</p>
    </div>

    <div v-else ref="listEl" class="vp-list" :class="{ 'is-loading': loading }">
      <div class="vp-row vp-row-head">
        <span>路径</span>
        <span>来源（按优先级从高到低）</span>
      </div>

      <div
        v-for="entry in data?.entries ?? []"
        :key="entry.path"
        class="vp-row"
        :class="{ multi: entry.sources.length > 1 }"
      >
        <div class="vp-path">
          <code class="vp-path-text">{{ entry.path }}</code>
          <span v-if="entry.sources.length > 1" class="vp-multi-tag">
            <Icon name="layers" :size="11" />
            {{ entry.sources.length }} 处来源 · 相互覆盖
          </span>
          <button
            class="vp-icon-btn"
            title="复制路径"
            @click="copy(entry.path, '路径')"
          >
            <Icon name="copy" :size="12" />
          </button>
        </div>

        <div class="vp-sources">
          <div
            v-for="src in entry.sources"
            :key="`${src.kind}:${src.root}:${src.path}`"
            class="vp-src"
            :class="{ on: src.effective, shadowed: !src.effective }"
          >
            <span class="vp-kind" :class="src.kind">{{ src.kind === "vpk" ? "VPK" : "散装" }}</span>
            <span v-if="src.effective" class="vp-eff">
              <Icon name="check" :size="11" /> 生效中
            </span>
            <span v-else class="vp-shadowed-tag">被覆盖</span>
            <span class="vp-label">{{ src.label }}</span>
            <code class="vp-src-path" :title="src.path">{{ relPath(src.path) }}</code>
            <span class="vp-src-acts">
              <button
                class="vp-icon-btn"
                title="复制来源路径"
                @click="copy(src.path, '来源路径')"
              >
                <Icon name="copy" :size="12" />
              </button>
              <button
                v-if="src.kind === 'vpk'"
                class="vp-icon-btn"
                title="在 VPK 工具里打开这个 VPK，并定位到这个文件"
                @click="emit('open-vpk', { vpk: src.path, entry: entry.path })"
              >
                <Icon name="package" :size="12" />
              </button>
              <button
                v-else
                class="vp-icon-btn"
                title="在资源管理器中定位"
                @click="reveal(src.path)"
              >
                <Icon name="folder" :size="12" />
              </button>
            </span>
          </div>
        </div>
      </div>
    </div>

    <footer class="vp-foot">
      <span class="vp-range">{{ rangeText }}</span>
      <div class="vp-pager">
        <button
          class="vp-page-btn"
          :disabled="page <= 1 || loading"
          @click="goPage(page - 1)"
        >
          上一页
        </button>
        <span class="vp-page-num mono">{{ page }} / {{ totalPages }}</span>
        <button
          class="vp-page-btn"
          :disabled="page >= totalPages || loading"
          @click="goPage(page + 1)"
        >
          下一页
        </button>
      </div>
    </footer>
  </div>
</template>

<style scoped>
/*
 * `.panel` / `.panel-head` 是 ToolboxView 的 scoped 类，作用不到子组件内部，
 * 这里自己写一份（和 SteamIdTool 同一个处理）。
 */
.panel-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 10px;
  margin-bottom: 8px;
}

.panel-head h2 {
  font-size: 13px;
  font-weight: 600;
  letter-spacing: 0.3px;
}

.vp {
  flex: 1 1 auto;
  min-height: 0;
  display: flex;
  flex-direction: column;
  padding: 15px 16px 12px;
}

/*
 * 说明收进右上角：路径长条占地方且每条都一样，用户更关心覆盖规则；
 * 默认只露一个「说明」按钮，hover / focus 时才浮出这张小卡。
 */
.vp-help {
  position: relative;
  z-index: 5;
  flex: 0 0 auto;
}

.vp-help-btn {
  display: inline-flex;
  align-items: center;
  gap: 5px;
  height: 26px;
  padding: 0 9px;
  border: 1px solid var(--border);
  border-radius: 999px;
  background: var(--panel-2);
  color: var(--text-3);
  font-size: 11px;
  cursor: help;
  transition: color 0.15s, border-color 0.15s, background 0.15s;
}

.vp-help-btn:hover,
.vp-help-btn:focus-visible {
  color: var(--text);
  border-color: var(--border-strong);
  background: var(--panel-3);
  outline: none;
}

.vp-help-pop {
  position: absolute;
  top: calc(100% + 8px);
  right: 0;
  z-index: 30;
  width: min(520px, calc(100vw - 64px));
  padding: 10px 12px;
  border: 1px solid var(--border);
  border-radius: 10px;
  background: var(--panel-solid, var(--panel-3));
  box-shadow: var(--shadow-md);
  font-size: 11px;
  line-height: 1.75;
  color: var(--text-3);
  opacity: 0;
  visibility: hidden;
  transform: translateY(-4px);
  transition: opacity 0.12s ease, transform 0.12s ease, visibility 0.12s;
  pointer-events: none;
}

.vp-help:hover .vp-help-pop,
.vp-help:focus-within .vp-help-pop {
  opacity: 1;
  visibility: visible;
  transform: translateY(0);
  pointer-events: auto;
}

.vp-help-pop code {
  font-family: var(--mono);
  font-size: 10.5px;
  color: var(--text-2);
}

.vp-help-pop strong {
  font-weight: 600;
  color: var(--text-2);
}

.vp-stats {
  display: flex;
  flex-wrap: wrap;
  gap: 6px 8px;
  margin-bottom: 10px;
}

.vp-stat {
  display: inline-flex;
  align-items: baseline;
  gap: 4px;
  padding: 4px 9px;
  border-radius: 7px;
  border: 1px solid var(--border);
  background: var(--panel-2);
  font-size: 11px;
  color: var(--text-3);
  white-space: nowrap;
}

.vp-stat b {
  font-family: var(--mono);
  font-size: 12px;
  font-weight: 600;
  color: var(--text);
}

.vp-stat i {
  font-style: normal;
  font-size: 10px;
  color: var(--text-3);
}

.vp-stat.is-multi {
  border-color: var(--warn-line);
  background: var(--warn-soft);
  color: var(--warn-text);
}

.vp-stat.is-multi b {
  color: var(--warn-text);
}

.vp-stat.is-multi.zero {
  border-color: var(--border);
  background: var(--panel-2);
  color: var(--text-3);
}

.vp-stat.is-multi.zero b {
  color: var(--text);
}

.vp-bar {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 8px;
  margin-bottom: 10px;
}

.vp-search {
  flex: 1 1 260px;
  min-width: 200px;
  display: flex;
  align-items: center;
  gap: 7px;
  height: 32px;
  padding: 0 8px 0 10px;
  border-radius: 8px;
  border: 1px solid var(--border);
  background: var(--input-bg);
  color: var(--text-3);
}

.vp-search:focus-within {
  border-color: var(--accent);
  box-shadow: 0 0 0 3px var(--accent-ring);
}

.vp-search input {
  flex: 1 1 auto;
  min-width: 0;
  height: 100%;
  border: 0;
  outline: none;
  background: transparent;
  color: var(--text);
  font-family: var(--mono);
  font-size: 12px;
}

.vp-search input::placeholder {
  color: var(--text-3);
  font-family: inherit;
}

.vp-seg {
  display: inline-flex;
  align-items: center;
  padding: 2px;
  border-radius: 8px;
  border: 1px solid var(--border);
  background: var(--panel-2);
}

.vp-seg-btn {
  height: 26px;
  padding: 0 10px;
  border: 0;
  border-radius: 6px;
  background: transparent;
  color: var(--text-3);
  font-size: 11.5px;
  white-space: nowrap;
  cursor: pointer;
  transition: background 0.15s, color 0.15s;
}

.vp-seg-btn:hover {
  color: var(--text);
}

.vp-seg-btn.active {
  background: var(--seg-active-bg, var(--panel));
  color: var(--text);
  font-weight: 600;
  box-shadow: var(--shadow-sm);
}

.vp-list {
  flex: 1 1 auto;
  min-height: 0;
  overflow-y: auto;
  margin: 0 -6px;
  padding: 0 6px 4px;
  border-top: 1px solid var(--border);
  transition: opacity 0.15s;
}

.vp-list.is-loading {
  opacity: 0.55;
}

.vp-row {
  display: grid;
  grid-template-columns: minmax(0, 1fr) minmax(0, 1.2fr);
  gap: 4px 18px;
  padding: 9px 6px;
  border-bottom: 1px solid var(--line-soft);
}

.vp-row-head {
  position: sticky;
  top: 0;
  z-index: 1;
  padding: 8px 6px 7px;
  /* 雾璃皮肤的 --panel 是半透明的，吸顶表头会被下面滚过的行透出来，用实底 */
  background: var(--panel-solid, var(--panel));
  border-bottom: 1px solid var(--border);
  font-size: 10.5px;
  letter-spacing: 0.4px;
  color: var(--text-3);
}

.vp-row.multi {
  background: color-mix(in srgb, var(--warn-soft) 45%, transparent);
}

.vp-row:not(.vp-row-head):hover {
  background: var(--hover);
}

.vp-row.multi:hover {
  background: var(--warn-soft);
}

.vp-path {
  display: flex;
  flex-wrap: wrap;
  align-items: flex-start;
  gap: 5px 6px;
  min-width: 0;
}

.vp-path-text {
  min-width: 0;
  font-family: var(--mono);
  font-size: 12px;
  line-height: 1.55;
  color: var(--text);
  overflow-wrap: anywhere;
}

.vp-multi-tag {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  padding: 1px 6px;
  border-radius: 5px;
  border: 1px solid var(--warn-line);
  background: var(--warn-soft);
  color: var(--warn-text);
  font-size: 10px;
  line-height: 1.6;
  white-space: nowrap;
}

.vp-path > .vp-icon-btn {
  margin-left: auto;
}

.vp-sources {
  display: flex;
  flex-direction: column;
  gap: 5px;
  min-width: 0;
}

.vp-src {
  display: grid;
  grid-template-columns: auto auto minmax(0, 1fr) auto;
  align-items: center;
  gap: 3px 6px;
  padding: 5px 6px 5px 7px;
  border-radius: 7px;
  border: 1px solid var(--border);
  background: var(--panel-2);
}

.vp-src.on {
  border-color: var(--ok-line);
  background: color-mix(in srgb, var(--ok-soft) 70%, var(--panel));
}

.vp-src.shadowed {
  opacity: 0.78;
}

.vp-kind {
  display: inline-flex;
  align-items: center;
  height: 17px;
  padding: 0 6px;
  border-radius: 4px;
  font-size: 10px;
  font-weight: 600;
  letter-spacing: 0.3px;
  white-space: nowrap;
}

.vp-kind.vpk {
  border: 1px solid var(--info-line);
  background: var(--info-soft);
  color: var(--info-text);
}

.vp-kind.loose {
  border: 1px solid var(--border-strong);
  background: var(--panel);
  color: var(--text-2);
}

.vp-eff {
  display: inline-flex;
  align-items: center;
  gap: 2px;
  height: 17px;
  padding: 0 6px;
  border-radius: 4px;
  border: 1px solid var(--ok-line);
  background: var(--ok-soft);
  color: var(--ok-text);
  font-size: 10px;
  font-weight: 600;
  white-space: nowrap;
}

.vp-shadowed-tag {
  display: inline-flex;
  align-items: center;
  height: 17px;
  padding: 0 6px;
  border-radius: 4px;
  border: 1px dashed var(--border-strong);
  color: var(--text-3);
  font-size: 10px;
  white-space: nowrap;
}

.vp-label {
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  font-size: 11px;
  color: var(--text-2);
}

.vp-src-path {
  grid-column: 1 / 4;
  min-width: 0;
  font-family: var(--mono);
  font-size: 11px;
  line-height: 1.5;
  color: var(--text-3);
  overflow-wrap: anywhere;
}

.vp-src.on .vp-src-path {
  color: var(--text-2);
}

.vp-src-acts {
  grid-column: 4;
  grid-row: 1 / span 2;
  display: inline-flex;
  align-items: center;
  gap: 3px;
}

.vp-icon-btn {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  flex: 0 0 auto;
  width: 22px;
  height: 22px;
  border-radius: 5px;
  border: 1px solid transparent;
  background: transparent;
  color: var(--text-3);
  cursor: pointer;
  transition: background 0.15s, color 0.15s, border-color 0.15s;
}

.vp-icon-btn:hover {
  border-color: var(--border);
  background: var(--panel);
  color: var(--text);
}

.vp-empty {
  flex: 1 1 auto;
  min-height: 180px;
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  gap: 6px;
  padding: 24px 16px;
  border-radius: 10px;
  border: 1px dashed var(--border);
  background: var(--panel-2);
  color: var(--text-3);
  text-align: center;
}

.vp-empty.is-error {
  flex-direction: row;
  gap: 8px;
  min-height: 90px;
  border-color: var(--danger-line);
  background: var(--danger-soft);
  color: var(--danger-text);
}

.vp-empty-title {
  font-size: 12.5px;
  font-weight: 600;
  color: var(--text-2);
}

.vp-empty-hint {
  max-width: 460px;
  font-size: 11px;
  line-height: 1.75;
  color: var(--text-3);
}

.vp-empty-hint code {
  font-family: var(--mono);
  color: var(--text-2);
}

.vp-link {
  border: 0;
  background: transparent;
  color: var(--accent-text);
  font-size: 11.5px;
  text-decoration: underline;
  cursor: pointer;
}

.vp-foot {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 10px;
  padding-top: 9px;
  margin-top: 2px;
  border-top: 1px solid var(--border);
}

.vp-range {
  font-size: 11px;
  color: var(--text-3);
}

.vp-pager {
  display: inline-flex;
  align-items: center;
  gap: 8px;
}

.vp-page-num {
  min-width: 56px;
  text-align: center;
  font-family: var(--mono);
  font-size: 11.5px;
  color: var(--text-2);
}

.vp-page-btn {
  height: 27px;
  padding: 0 11px;
  border-radius: 7px;
  border: 1px solid var(--border);
  background: var(--panel-2);
  color: var(--text-2);
  font-size: 11.5px;
  cursor: pointer;
  transition: background 0.15s, border-color 0.15s, color 0.15s;
}

.vp-page-btn:hover:not(:disabled) {
  border-color: var(--border-strong);
  background: var(--panel-3);
  color: var(--text);
}

.vp-page-btn:disabled {
  opacity: 0.45;
  cursor: not-allowed;
}

@media (max-width: 980px) {
  .vp-row {
    grid-template-columns: minmax(0, 1fr);
  }

  .vp-row-head {
    display: none;
  }

  .vp-row:not(.vp-row-head) {
    padding-top: 10px;
  }
}
</style>
