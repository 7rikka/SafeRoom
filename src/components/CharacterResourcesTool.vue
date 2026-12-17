<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch } from "vue";
import { api, toMessage } from "@/api";
import Icon from "@/components/Icon.vue";
import VpkFileDrawer from "@/components/VpkFileDrawer.vue";
import VtfInlinePreview from "@/components/VtfInlinePreview.vue";
import { useToast } from "@/composables/useToast";
import { copyText } from "@/utils";
import type {
  CharacterCatalog,
  CharacterPage,
  CharacterRefContext,
  CharacterResource,
  CharacterSummary,
  VpkEntryView,
  VtfSource,
} from "@/types";

/**
 * 工具箱「人物资源」：把官方游戏资源按具体人物归档，分模型 / 贴图 / 脚本 / 语音四类。
 *
 * 目录与筛选都在后端做（`character_catalog` / `character_resources`），这里只负责
 * 展示与预览：贴图 `.vtf` 交给 VtfInlinePreview，其余类型读成和 VPK 工具一样的
 * `VpkEntryView` 交给 VpkFileDrawer（文本、键值、图片、音频、二进制都能显示）。
 * VPK 里的条目走 `vpk_entry_read`，散装文件走 `game_file_read`。
 */
const emit = defineEmits<{
  (e: "open-vpk", payload: { vpk: string; entry: string }): void;
}>();

const toast = useToast();
const PAGE_SIZE = 60;

type CategoryKey = "all" | "model" | "texture" | "script" | "voice";

const CATEGORY_LABELS: Record<Exclude<CategoryKey, "all">, string> = {
  model: "模型",
  texture: "贴图",
  script: "脚本",
  voice: "语音",
};

const catalog = ref<CharacterCatalog | null>(null);
const catalogLoading = ref(false);
const catalogError = ref("");

const selectedId = ref("");
const category = ref<CategoryKey>("all");
/** 第二层筛选：文件类型（扩展名），`all` 表示不挑类型 */
const extFilter = ref("all");
/** 第三层筛选：语音的引用脚本；`all` 不过滤，`__none__` 是没被脚本直接引用 */
const refScriptFilter = ref("all");
const query = ref("");
const page = ref(1);

const pageData = ref<CharacterPage | null>(null);
const loading = ref(false);
const error = ref("");

const selected = ref<CharacterResource | null>(null);
const entryView = ref<VpkEntryView | null>(null);
const previewLoading = ref(false);
const previewError = ref("");

/** 语音引用脚本原文：当前查看哪条脚本 + 后端截出的那段原文（含 // 注释） */
const activeRefScript = ref("");
const refContext = ref<CharacterRefContext | null>(null);
const refContextLoading = ref(false);

const listEl = ref<HTMLElement | null>(null);

let listSeq = 0;
let previewSeq = 0;
let refContextSeq = 0;
let timer: number | null = null;

const gameDir = computed(() => catalog.value?.gameDir ?? null);

const survivors = computed(
  () => catalog.value?.characters.filter((c) => c.faction === "survivor") ?? [],
);
const infected = computed(
  () => catalog.value?.characters.filter((c) => c.faction === "infected") ?? [],
);

const current = computed<CharacterSummary | null>(() => {
  const list = catalog.value?.characters ?? [];
  return list.find((c) => c.id === selectedId.value) ?? null;
});

const categories = computed(() => {
  const c = current.value?.counts;
  return [
    { key: "all" as const, label: "全部", count: c?.total ?? 0 },
    { key: "model" as const, label: CATEGORY_LABELS.model, count: c?.model ?? 0 },
    { key: "texture" as const, label: CATEGORY_LABELS.texture, count: c?.texture ?? 0 },
    { key: "script" as const, label: CATEGORY_LABELS.script, count: c?.script ?? 0 },
    { key: "voice" as const, label: CATEGORY_LABELS.voice, count: c?.voice ?? 0 },
  ];
});

/** 常见扩展名的中文说明（分组标题里显示；没有收录的直接不显示说明） */
const EXT_LABELS: Record<string, string> = {
  mdl: "模型",
  vvd: "顶点数据",
  vtx: "模型索引",
  phy: "物理数据",
  ani: "动画",
  pre: "表情预设",
  vmt: "材质定义",
  vtf: "贴图",
  swatch: "色板缓存",
  txt: "脚本",
  vfe: "表情定义",
  wav: "音频",
  mp3: "音频",
  ogg: "音频",
  png: "图片",
  jpg: "图片",
  jpeg: "图片",
};

/** 当前人物 + 分类 + 关键字下各文件类型的数量（由后端统计） */
const exts = computed(() => pageData.value?.exts ?? []);

const extCounts = computed(() => {
  const map = new Map<string, number>();
  for (const e of exts.value) map.set(e.ext, e.count);
  return map;
});

/** 全部脚本的条数：扩展名统计不会像引用脚本那样重复计数，拿它当总数 */
const allScriptCount = computed(() =>
  exts.value.reduce((sum, e) => sum + e.count, 0),
);

/** 当前人物 + 分类 + 关键字下，每条语音被哪些脚本引用（由后端统计） */
const refScripts = computed(() => pageData.value?.refScripts ?? []);

const refScriptOptions = computed(() =>
  refScripts.value.map((s) => ({
    value: s.path || "__none__",
    label: s.path || "未被脚本引用",
    title: s.path || "没有脚本直接引用这条语音",
    count: s.count,
  })),
);

/** 列表分组：非语音按扩展名；语音按第一条引用脚本，没引用归到「未被脚本引用」 */
const groups = computed(() => {
  const items = pageData.value?.items ?? [];
  const byVoice = category.value === "voice";
  const out: {
    key: string;
    label: string;
    hint: string;
    count: number;
    isPageCount: boolean;
    category: string;
    items: CharacterResource[];
  }[] = [];

  for (const item of items) {
    const key = byVoice ? (item.refs[0] ?? "") : item.ext;
    const label = byVoice ? refScriptLabel(key) : item.ext.toUpperCase();
    const last = out[out.length - 1];
    if (last && last.key === key) {
      last.items.push(item);
      continue;
    }
    out.push({
      key,
      label,
      hint: byVoice ? (key || "没有脚本直接引用") : extLabel(item.ext),
      // 引用脚本的总数在筛选条上显示；这里的分组数按当前页算，避免分页时虚高
      count: byVoice ? 0 : (extCounts.value.get(key) ?? 0),
      isPageCount: byVoice,
      category: item.category,
      items: [item],
    });
  }
  return out;
});

function extLabel(ext: string): string {
  return EXT_LABELS[ext] ?? "";
}

function refScriptLabel(path: string): string {
  return path || "未被脚本引用";
}

function rowTitle(r: CharacterResource): string {
  if (r.category !== "voice" || !r.refs.length) return r.path;
  return `${r.path}\n\n引用脚本：\n${r.refs.join("\n")}`;
}

const totalPages = computed(() => {
  const d = pageData.value;
  if (!d) return 1;
  return Math.max(1, Math.ceil(d.total / d.pageSize));
});

const rangeText = computed(() => {
  const d = pageData.value;
  if (!d) return loading.value ? "正在读取…" : "";
  if (d.total === 0) return "没有匹配的资源";
  const from = (d.page - 1) * d.pageSize + 1;
  const to = Math.min(d.page * d.pageSize, d.total);
  return `第 ${from}–${to} 条 · 共命中 ${d.total.toLocaleString()} 条`;
});

/** VTF 贴图交给 VtfInlinePreview：VPK 里的条目与磁盘上的散装文件各用各的来源 */
const vtfSource = computed<VtfSource | null>(() => {
  const r = selected.value;
  if (!r || r.ext !== "vtf") return null;
  return r.sourceKind === "vpk"
    ? { kind: "vpk", vpk: r.sourcePath, entry: r.path }
    : { kind: "file", path: r.sourcePath };
});

/** 来源路径只显示游戏目录之后的部分（与「游戏路径」页同一处理） */
function relPath(full: string): string {
  const dir = gameDir.value;
  if (!dir) return full;
  const base = `${dir.replace(/\//g, "\\").replace(/\\+$/, "")}\\`;
  const path = full.replace(/\//g, "\\");
  if (path.toLowerCase().startsWith(base.toLowerCase())) return path.slice(base.length);
  return full;
}

async function loadCatalog() {
  catalogLoading.value = true;
  catalogError.value = "";
  try {
    const data = await api.characterCatalog();
    catalog.value = data;
    if (!selectedId.value && data.characters.length) {
      selectedId.value = data.characters[0].id;
    }
  } catch (err) {
    catalogError.value = toMessage(err);
  } finally {
    catalogLoading.value = false;
  }
}

async function loadResources() {
  if (!selectedId.value) return;
  const mine = ++listSeq;
  loading.value = true;
  error.value = "";
  try {
    const res = await api.characterResources({
      id: selectedId.value,
      category: category.value,
      query: query.value,
      ext: extFilter.value,
      // 只有语音分类才按引用脚本筛；其它分类沿用后端默认值 all
      refScript: category.value === "voice" ? refScriptFilter.value : "all",
      page: page.value,
      pageSize: PAGE_SIZE,
    });
    if (mine !== listSeq) return;
    pageData.value = res;
    if (res.page !== page.value) page.value = res.page;
  } catch (err) {
    if (mine !== listSeq) return;
    error.value = toMessage(err);
  } finally {
    if (mine === listSeq) loading.value = false;
  }
}

function scrollListTop() {
  if (listEl.value) listEl.value.scrollTop = 0;
}

function reload() {
  page.value = 1;
  scrollListTop();
  void loadResources();
}

function goPage(next: number) {
  if (next === page.value) return;
  page.value = next;
  scrollListTop();
  void loadResources();
}

function pickCharacter(id: string) {
  if (id === selectedId.value) return;
  selectedId.value = id;
  // 换了人物，上一个人物挑的文件类型 / 脚本不一定还有，都回到「全部」
  extFilter.value = "all";
  refScriptFilter.value = "all";
  reload();
}

function setCategory(key: CategoryKey) {
  if (key === category.value) return;
  category.value = key;
  extFilter.value = "all";
  refScriptFilter.value = "all";
  reload();
}

function setExt(key: string) {
  if (key === extFilter.value) return;
  extFilter.value = key;
  reload();
}

function setRefScript(key: string) {
  if (key === refScriptFilter.value) return;
  refScriptFilter.value = key;
  reload();
}

watch(query, () => {
  if (timer !== null) window.clearTimeout(timer);
  timer = window.setTimeout(() => {
    timer = null;
    // 关键字变了，原来那条脚本的计数可能归零，回到「全部脚本」更直观
    refScriptFilter.value = "all";
    reload();
  }, 180);
});

function clearPreview() {
  previewSeq += 1;
  refContextSeq += 1;
  selected.value = null;
  entryView.value = null;
  previewLoading.value = false;
  previewError.value = "";
  activeRefScript.value = "";
  refContext.value = null;
  refContextLoading.value = false;
}

/** 读当前语音在指定脚本里的引用块；切脚本时旧请求直接作废 */
async function showRefContext(script: string) {
  const r = selected.value;
  if (!r || r.category !== "voice") return;
  activeRefScript.value = script;
  const mine = ++refContextSeq;
  if (!script) {
    refContext.value = null;
    refContextLoading.value = false;
    return;
  }
  refContextLoading.value = true;
  try {
    const ctx = await api.characterRefContext(r.path, script);
    if (mine !== refContextSeq) return;
    refContext.value = ctx;
  } catch {
    if (mine !== refContextSeq) return;
    // 原文只是附加信息，读不到不要盖掉音频预览和上面的脚本列表
    refContext.value = null;
  } finally {
    if (mine === refContextSeq) refContextLoading.value = false;
  }
}

/** 预览里的脚本芯片：既切列表筛选，也把这个脚本的原文片段拿出来 */
function chooseRefScript(script: string) {
  setRefScript(script);
  void showRefContext(script);
}

async function selectResource(r: CharacterResource) {
  selected.value = r;
  entryView.value = null;
  previewError.value = "";
  const mine = ++previewSeq;

  // 语音：把引用脚本的原文（含注释）先挂上，音频读取与它并行
  if (r.category === "voice") {
    void showRefContext(r.refs[0] ?? "");
  } else {
    activeRefScript.value = "";
    refContext.value = null;
    refContextLoading.value = false;
    refContextSeq += 1;
  }

  // .vtf 走 VtfInlinePreview，它自己按 source 去解析，不用在这里读字节
  if (r.ext === "vtf") {
    previewLoading.value = false;
    return;
  }

  previewLoading.value = true;
  try {
    const view =
      r.sourceKind === "vpk"
        ? await api.vpkEntryRead(r.sourcePath, r.path)
        : await api.gameFileRead(r.sourcePath, r.path);
    if (mine !== previewSeq) return;
    entryView.value = view;
  } catch (err) {
    if (mine !== previewSeq) return;
    previewError.value = toMessage(err);
  } finally {
    if (mine === previewSeq) previewLoading.value = false;
  }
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

function openInVpk(r: CharacterResource) {
  emit("open-vpk", { vpk: r.sourcePath, entry: r.path });
}

onMounted(async () => {
  await loadCatalog();
  if (selectedId.value) await loadResources();
});

onBeforeUnmount(() => {
  if (timer !== null) window.clearTimeout(timer);
});
</script>

<template>
  <div class="cr">
    <!-- 人物选择 -->
    <div class="card cr-card cr-pick">
      <div class="cr-head">
        <h2>人物资源</h2>
      </div>
      <p class="cr-lead">
        官方游戏资源按人物归档：模型、贴图、脚本、语音。点开右侧可预览贴图、脚本与语音；
        模型等二进制文件显示体积与来源，并可一键定位。
      </p>

      <div v-if="catalogError" class="cr-empty is-error">
        <Icon name="alert" :size="15" />
        <span>{{ catalogError }}</span>
        <button class="cr-link" @click="loadCatalog">重试</button>
      </div>

      <div v-else-if="catalog && !catalog.gameDir" class="cr-empty">
        <Icon name="info" :size="17" />
        <p class="cr-empty-title">还没有定位到游戏目录，人物资源目录是空的</p>
        <p class="cr-empty-hint">
          在「设置」里选好 Left 4 Dead 2 的游戏目录后重启应用，这里才能读取官方资源。
        </p>
      </div>

      <div v-else-if="catalogLoading && !catalog" class="cr-empty">
        <Icon name="info" :size="17" />
        <p class="cr-empty-title">正在整理人物资源…</p>
      </div>

      <template v-else-if="catalog">
        <div class="cr-group">
          <span class="cr-group-label">幸存者</span>
          <div class="cr-chips">
            <button
              v-for="c in survivors"
              :key="c.id"
              class="cr-chip"
              :class="{ active: c.id === selectedId }"
              :title="`${c.name} · ${c.role}（${c.counts.total} 项）`"
              @click="pickCharacter(c.id)"
            >
              <span class="cr-chip-name">{{ c.name }}</span>
              <span class="cr-chip-count mono">{{ c.counts.total.toLocaleString() }}</span>
            </button>
          </div>
        </div>
        <div class="cr-group">
          <span class="cr-group-label">感染者</span>
          <div class="cr-chips">
            <button
              v-for="c in infected"
              :key="c.id"
              class="cr-chip"
              :class="{ active: c.id === selectedId }"
              :title="`${c.name} · ${c.role}（${c.counts.total} 项）`"
              @click="pickCharacter(c.id)"
            >
              <span class="cr-chip-name">{{ c.name }}</span>
              <span class="cr-chip-count mono">{{ c.counts.total.toLocaleString() }}</span>
            </button>
          </div>
        </div>
      </template>
    </div>

    <!-- 资源列表 + 预览 -->
    <div class="cr-main">
      <div class="card cr-card cr-list-card">
        <div v-if="current" class="cr-char-head">
          <div class="cr-char-title">
            <strong>{{ current.name }}</strong>
            <span class="cr-char-role">{{ current.role }}</span>
            <span class="cr-char-faction" :class="current.faction">
              {{ current.faction === "survivor" ? "幸存者" : "感染者" }}
            </span>
          </div>
          <span class="cr-char-total">{{ current.counts.total.toLocaleString() }} 项资源</span>
        </div>

        <div class="cr-tools">
          <div class="cr-seg" role="group" aria-label="资源分类">
            <button
              v-for="c in categories"
              :key="c.key"
              class="cr-seg-btn"
              :class="{ active: category === c.key }"
              @click="setCategory(c.key)"
            >
              {{ c.label }}
              <i class="mono">{{ c.count.toLocaleString() }}</i>
            </button>
          </div>
        </div>

        <!-- 第二层：文件类型（扩展名）。只有一种类型时不占一行，列表里仍有分组标题 -->
        <div v-if="exts.length > 1" class="cr-tools cr-tools-ext">
          <div class="cr-seg cr-seg-ext" role="group" aria-label="文件类型">
            <button
              class="cr-seg-btn"
              :class="{ active: extFilter === 'all' }"
              @click="setExt('all')"
            >
              全部类型
              <i class="mono">{{ allScriptCount.toLocaleString() }}</i>
            </button>
            <button
              v-for="e in exts"
              :key="e.ext"
              class="cr-seg-btn"
              :class="{ active: extFilter === e.ext }"
              :title="`只看 .${e.ext} 文件${extLabel(e.ext) ? ' · ' + extLabel(e.ext) : ''}`"
              @click="setExt(e.ext)"
            >
              {{ e.ext.toUpperCase() }}{{ extLabel(e.ext) }}
              <i class="mono">{{ e.count.toLocaleString() }}</i>
            </button>
          </div>
        </div>

        <!-- 语音独有：按引用脚本分类。计数来自后端，不受「引用脚本 / 文件类型」筛选影响 -->
        <div v-if="category === 'voice'" class="cr-tools cr-tools-ref">
          <span class="cr-group-label">引用脚本</span>
          <div class="cr-seg cr-seg-ref" role="group" aria-label="引用脚本">
            <button
              class="cr-seg-btn"
              :class="{ active: refScriptFilter === 'all' }"
              @click="setRefScript('all')"
            >
              全部脚本
              <i class="mono">{{ allScriptCount.toLocaleString() }}</i>
            </button>
            <button
              v-for="s in refScriptOptions"
              :key="s.value"
              class="cr-seg-btn"
              :class="{ active: refScriptFilter === s.value }"
              :title="`只看被 ${s.title} 引用的语音`"
              @click="setRefScript(s.value)"
            >
              {{ s.label }}
              <i class="mono">{{ s.count.toLocaleString() }}</i>
            </button>
          </div>
        </div>

        <label class="cr-search">
          <Icon name="search" :size="13" />
          <input
            v-model="query"
            type="text"
            spellcheck="false"
            autocomplete="off"
            placeholder="按文件名或路径筛选，例如 voice/coach 或 .wav"
          />
          <button
            v-if="query"
            class="cr-icon-btn"
            type="button"
            title="清空关键字"
            @click="query = ''"
          >
            <Icon name="x" :size="11" />
          </button>
        </label>

        <div v-if="error" class="cr-empty is-error">
          <Icon name="alert" :size="15" />
          <span>{{ error }}</span>
          <button class="cr-link" @click="loadResources">重试</button>
        </div>

        <div v-else ref="listEl" class="cr-rows" :class="{ 'is-loading': loading }">
          <div v-if="pageData && pageData.items.length === 0" class="cr-empty-mini">
            <Icon name="info" :size="16" />
            <span>没有符合条件的资源</span>
          </div>
          <template v-for="g in groups" :key="g.key">
            <div class="cr-group-head">
              <span class="cr-ext" :class="g.category">
                {{ category === "voice" ? "REF" : g.key.toUpperCase() }}
              </span>
              <span class="cr-group-label" :title="g.hint">{{ g.label }}</span>
              <span class="cr-group-count mono">
                {{ g.isPageCount ? "本页 " : "" }}{{ (g.isPageCount ? g.items.length : g.count).toLocaleString() }} 个
              </span>
            </div>
            <button
              v-for="r in g.items"
              :key="`${r.path}|${r.sourcePath}`"
              class="cr-row"
              :class="{
                active:
                  selected?.path === r.path && selected?.sourcePath === r.sourcePath,
              }"
              :title="rowTitle(r)"
              @click="selectResource(r)"
            >
              <span class="cr-row-path mono">{{ r.path }}</span>
              <span
                v-if="category === 'voice' && r.refs.length > 1"
                class="cr-ref-badge mono"
                :title="`还被这些脚本引用：\n${r.refs.slice(1).join('\n')}`"
              >
                +{{ r.refs.length - 1 }}
              </span>
              <span class="cr-src-kind" :class="r.sourceKind">
                {{ r.sourceKind === "vpk" ? "VPK" : "散装" }}
              </span>
            </button>
          </template>
        </div>

        <footer class="cr-foot">
          <span class="cr-range">{{ rangeText }}</span>
          <div class="cr-pager">
            <button
              class="cr-page-btn"
              :disabled="page <= 1 || loading"
              @click="goPage(page - 1)"
            >
              上一页
            </button>
            <span class="cr-page-num mono">{{ page }} / {{ totalPages }}</span>
            <button
              class="cr-page-btn"
              :disabled="page >= totalPages || loading"
              @click="goPage(page + 1)"
            >
              下一页
            </button>
          </div>
        </footer>
      </div>

      <div class="card cr-card cr-preview">
        <div class="cr-head">
          <h2>预览</h2>
          <div v-if="selected" class="cr-preview-acts">
            <button
              class="cr-icon-btn"
              title="复制资源路径"
              @click="copy(selected.path, '资源路径')"
            >
              <Icon name="copy" :size="13" />
            </button>
            <button
              v-if="selected.sourceKind === 'vpk'"
              class="cr-icon-btn"
              title="在 VPK 工具里打开这个 VPK，并定位到这个文件"
              @click="openInVpk(selected)"
            >
              <Icon name="package" :size="13" />
            </button>
            <button
              v-else
              class="cr-icon-btn"
              title="在资源管理器中定位"
              @click="reveal(selected.sourcePath)"
            >
              <Icon name="folder" :size="13" />
            </button>
          </div>
        </div>

        <template v-if="selected">
          <div class="cr-info">
            <code class="cr-info-path">{{ selected.path }}</code>
            <div class="cr-info-src">
              <span class="cr-kind" :class="selected.sourceKind">
                {{ selected.sourceKind === "vpk" ? "VPK" : "散装" }}
              </span>
              <span class="cr-info-label">{{ selected.sourceLabel }}</span>
              <code class="cr-info-file" :title="selected.sourcePath">
                {{ relPath(selected.sourcePath) }}
              </code>
            </div>
            <div v-if="selected.category === 'voice'" class="cr-info-refs">
              <span class="cr-group-label">引用脚本</span>
              <div v-if="selected.refs.length" class="cr-ref-chips">
                <button
                  v-for="s in selected.refs"
                  :key="s"
                  class="cr-ref-chip mono"
                  :class="{ active: activeRefScript === s }"
                  :title="`按 ${s} 筛选语音，并显示脚本原文`"
                  @click="chooseRefScript(s)"
                >
                  {{ s }}
                </button>
              </div>
              <span v-else class="cr-info-label">未被脚本直接引用</span>
            </div>
          </div>

          <div v-if="previewError" class="cr-preview-msg">
            <Icon name="alert" :size="14" />
            <span>{{ previewError }}</span>
          </div>
          <VtfInlinePreview
            v-else-if="selected.ext === 'vtf' && vtfSource"
            :source="vtfSource"
          />
          <VpkFileDrawer
            v-else
            inline
            :entry="entryView"
            :loading="previewLoading"
            @close="clearPreview"
          />

          <!-- 语音：把引用这条 wav 的 soundscript 原文片段摊开，连上面的 // 注释一起 -->
          <div v-if="selected.category === 'voice'" class="cr-ref-context">
            <div class="cr-ref-context-head">
              <span>引用脚本原文</span>
              <span
                v-if="refContext || activeRefScript"
                class="cr-ref-source mono"
                :title="refContext?.script ?? activeRefScript"
              >
                {{ refContext?.script ?? activeRefScript }}
                <template v-if="refContext"> · {{ refContext.lineStart }}–{{ refContext.lineEnd }}</template>
              </span>
              <span v-if="refContext?.comment" class="cr-ref-tag">含注释</span>
            </div>
            <div v-if="refContextLoading" class="cr-ref-none">正在读取脚本原文…</div>
            <pre v-else-if="refContext" class="cr-ref-code"><code>{{ refContext.text }}</code></pre>
            <div v-else-if="!activeRefScript" class="cr-ref-none">
              这条语音没有被脚本直接引用，所以没有引用原文
            </div>
            <div v-else class="cr-ref-none">没有找到这段引用原文</div>
          </div>
        </template>

        <div v-else class="cr-empty-preview">
          <Icon name="user" :size="22" />
          <p>点左边一条资源查看</p>
          <span class="cr-faint">
            贴图、脚本、语音可直接预览；模型等二进制文件会显示体积与来源
          </span>
        </div>
      </div>
    </div>
  </div>
</template>

<style scoped>
/*
 * `.card` 是全局样式；`.cr-card` 自己补内边距（ToolboxView 的 `.panel` 是
 * scoped 的，作用不到子组件内部的这些卡片）。
 */
.cr {
  flex: 1 1 auto;
  min-height: 0;
  display: flex;
  flex-direction: column;
  gap: 12px;
}

.cr-card {
  padding: 14px 16px;
}

.cr-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 10px;
  margin-bottom: 8px;
}

.cr-head h2 {
  font-size: 13px;
  font-weight: 600;
  letter-spacing: 0.3px;
}

.cr-pick {
  flex: 0 0 auto;
}

.cr-lead {
  margin-bottom: 10px;
  font-size: 11px;
  line-height: 1.7;
  color: var(--text-3);
}

.cr-group {
  display: flex;
  align-items: center;
  gap: 10px;
  margin-top: 7px;
}

.cr-group-label {
  flex: 0 0 52px;
  padding-top: 6px;
  font-size: 11px;
  color: var(--text-3);
  letter-spacing: 0.3px;
}

/* 人物分组的「幸存者 / 感染者」和 chip 同一行垂直居中，别再靠 padding 凑 */
.cr-group > .cr-group-label {
  display: flex;
  align-items: center;
  height: 28px;
  padding-top: 0;
}

.cr-chips {
  flex: 1 1 auto;
  min-width: 0;
  display: flex;
  flex-wrap: wrap;
  gap: 5px;
}

.cr-chip {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  height: 28px;
  padding: 0 7px;
  border-radius: 7px;
  border: 1px solid var(--border);
  background: var(--panel-2);
  color: var(--text-2);
  font-size: 11.5px;
  white-space: nowrap;
  cursor: pointer;
  transition: background 0.15s, border-color 0.15s, color 0.15s;
}

.cr-chip:hover {
  border-color: var(--border-strong);
  color: var(--text);
}

.cr-chip.active {
  border-color: var(--accent-line);
  background: var(--accent-soft);
  color: var(--accent-text);
}

.cr-chip-name {
  min-width: 48px;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  font-weight: 600;
}

.cr-chip-count {
  min-width: 30px;
  text-align: right;
  font-family: var(--mono);
  font-size: 10px;
  color: var(--text-3);
}

.cr-chip.active .cr-chip-count {
  color: var(--accent-text);
}

.cr-main {
  flex: 1 1 auto;
  min-height: 0;
  display: grid;
  grid-template-columns: minmax(0, 1fr) 330px;
  gap: 12px;
  align-items: stretch;
}

.cr-list-card,
.cr-preview {
  min-height: 0;
  display: flex;
  flex-direction: column;
  overflow: hidden;
}

.cr-char-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 10px;
  margin-bottom: 9px;
  flex-shrink: 0;
}

.cr-char-title {
  display: inline-flex;
  align-items: baseline;
  gap: 7px;
  min-width: 0;
}

.cr-char-title strong {
  font-size: 13.5px;
  font-weight: 600;
  color: var(--text);
}

.cr-char-role {
  font-size: 11px;
  color: var(--text-3);
}

.cr-char-faction {
  padding: 1px 6px;
  border-radius: 4px;
  border: 1px solid var(--border);
  font-size: 10px;
  color: var(--text-3);
  white-space: nowrap;
}

.cr-char-faction.survivor {
  border-color: var(--info-line);
  background: var(--info-soft);
  color: var(--info-text);
}

.cr-char-faction.infected {
  border-color: var(--warn-line);
  background: var(--warn-soft);
  color: var(--warn-text);
}

.cr-char-total {
  font-size: 11px;
  color: var(--text-3);
  white-space: nowrap;
}

.cr-tools {
  display: flex;
  align-items: center;
  gap: 8px;
  margin-bottom: 8px;
  flex-shrink: 0;
}

.cr-seg {
  display: inline-flex;
  align-items: center;
  padding: 2px;
  border-radius: 8px;
  border: 1px solid var(--border);
  background: var(--panel-2);
  flex-wrap: wrap;
}

.cr-seg-btn {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  gap: 4px;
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

.cr-seg-btn i {
  font-style: normal;
  font-size: 10px;
  line-height: 1;
  opacity: 0.75;
}

.cr-seg-btn:hover {
  color: var(--text);
}

.cr-seg-btn.active {
  background: var(--seg-active-bg, var(--panel));
  color: var(--text);
  font-weight: 600;
  box-shadow: var(--shadow-sm);
}

.cr-tools-ext {
  margin-top: -2px;
}

.cr-seg-ext .cr-seg-btn {
  height: 24px;
  padding: 0 8px;
  font-family: var(--mono);
  font-size: 10.5px;
}

/* 语音的引用脚本筛选：路径可能较长，按钮限宽后用 title 看全路径 */
.cr-tools-ref {
  margin-top: -2px;
  align-items: flex-start;
}

.cr-tools-ref .cr-group-label {
  padding-top: 5px;
}

.cr-seg-ref .cr-seg-btn {
  max-width: 260px;
  height: 24px;
  padding: 0 8px;
  overflow: hidden;
  text-overflow: ellipsis;
  font-family: var(--mono);
  font-size: 10.5px;
}

.cr-ref-badge {
  flex: 0 0 auto;
  padding: 1px 5px;
  border-radius: 4px;
  border: 1px solid var(--accent-line);
  background: var(--accent-soft);
  color: var(--accent-text);
  font-size: 9.5px;
}

.cr-search {
  flex: 0 0 auto;
  display: flex;
  align-items: center;
  gap: 7px;
  height: 32px;
  margin-bottom: 8px;
  padding: 0 8px 0 10px;
  border-radius: 8px;
  border: 1px solid var(--border);
  background: var(--input-bg);
  color: var(--text-3);
}

.cr-search:focus-within {
  border-color: var(--accent);
  box-shadow: 0 0 0 3px var(--accent-ring);
}

.cr-search input {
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

.cr-search input::placeholder {
  color: var(--text-3);
  font-family: inherit;
}

.cr-rows {
  flex: 1 1 auto;
  min-height: 0;
  overflow-y: auto;
  margin: 0 -6px;
  padding: 0 6px;
  border-top: 1px solid var(--border);
  transition: opacity 0.15s;
}

.cr-rows.is-loading {
  opacity: 0.55;
}

.cr-row {
  display: flex;
  align-items: center;
  gap: 8px;
  width: 100%;
  padding: 6px 6px;
  border: 0;
  border-bottom: 1px solid var(--line-soft);
  background: transparent;
  text-align: left;
  cursor: pointer;
  transition: background 0.12s;
}

.cr-group-head {
  position: sticky;
  top: 0;
  z-index: 1;
  display: flex;
  align-items: center;
  gap: 6px;
  padding: 5px 6px;
  /* 雾璃的 --panel 半透明，吸顶分组头会被下面滚过的行透出来 */
  background: var(--panel-solid, var(--panel));
  border-bottom: 1px solid var(--line-soft);
  font-size: 10.5px;
  color: var(--text-3);
}

.cr-group-label {
  color: var(--text-2);
}

.cr-group-head .cr-group-label {
  /* 分组头里跟彩色扩展名标签同一行，去掉基础样式带下来的 padding-top，
     靠 .cr-group-head 的 align-items: center 精确居中对齐 */
  flex: 0 1 auto;
  min-width: 0;
  padding-top: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.cr-group-count {
  margin-left: auto;
  font-family: var(--mono);
  font-size: 10px;
  color: var(--text-3);
}

.cr-row:hover {
  background: var(--hover);
}

.cr-row.active {
  background: var(--accent-soft);
}

.cr-ext {
  flex: 0 0 auto;
  display: inline-flex;
  align-items: center;
  justify-content: center;
  width: 40px;
  height: 17px;
  border-radius: 4px;
  border: 1px solid var(--border);
  background: var(--panel-2);
  color: var(--text-3);
  font-family: var(--mono);
  font-size: 9.5px;
  font-weight: 600;
  letter-spacing: 0.2px;
}

.cr-ext.model {
  border-color: var(--warn-line);
  background: var(--warn-soft);
  color: var(--warn-text);
}

.cr-ext.texture {
  border-color: var(--info-line);
  background: var(--info-soft);
  color: var(--info-text);
}

.cr-ext.script {
  border-color: var(--ok-line);
  background: var(--ok-soft);
  color: var(--ok-text);
}

.cr-ext.voice {
  border-color: var(--accent-line);
  background: var(--accent-soft);
  color: var(--accent-text);
}

.cr-row-path {
  flex: 1 1 auto;
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  font-family: var(--mono);
  font-size: 11.5px;
  color: var(--text);
}

.cr-row.active .cr-row-path {
  color: var(--accent-text);
}

.cr-src-kind {
  flex: 0 0 auto;
  padding: 1px 5px;
  border-radius: 4px;
  border: 1px solid var(--border);
  font-size: 9.5px;
  color: var(--text-3);
  white-space: nowrap;
}

.cr-src-kind.vpk {
  border-color: var(--info-line);
  background: var(--info-soft);
  color: var(--info-text);
}

.cr-empty-mini {
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  gap: 6px;
  padding: 26px 10px;
  font-size: 11.5px;
  color: var(--text-3);
}

.cr-foot {
  flex: 0 0 auto;
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 10px;
  padding-top: 9px;
  margin-top: 2px;
  border-top: 1px solid var(--border);
}

.cr-range {
  font-size: 11px;
  color: var(--text-3);
}

.cr-pager {
  display: inline-flex;
  align-items: center;
  gap: 8px;
}

.cr-page-num {
  min-width: 56px;
  text-align: center;
  font-family: var(--mono);
  font-size: 11.5px;
  color: var(--text-2);
}

.cr-page-btn {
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

.cr-page-btn:hover:not(:disabled) {
  border-color: var(--border-strong);
  background: var(--panel-3);
  color: var(--text);
}

.cr-page-btn:disabled {
  opacity: 0.45;
  cursor: not-allowed;
}

/* ---------- 预览卡 ---------- */

.cr-preview-acts {
  display: inline-flex;
  align-items: center;
  gap: 4px;
}

.cr-icon-btn {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  flex: 0 0 auto;
  width: 24px;
  height: 24px;
  border-radius: 6px;
  border: 1px solid var(--border);
  background: var(--panel);
  color: var(--text-3);
  cursor: pointer;
  transition: background 0.15s, color 0.15s, border-color 0.15s;
}

.cr-icon-btn:hover {
  border-color: var(--border-strong);
  color: var(--text);
}

.cr-info {
  flex: 0 0 auto;
  margin-bottom: 8px;
  padding: 7px 9px;
  border-radius: 8px;
  border: 1px solid var(--border);
  background: var(--panel-2);
}

.cr-info-path {
  display: block;
  font-family: var(--mono);
  font-size: 11px;
  line-height: 1.55;
  color: var(--text);
  overflow-wrap: anywhere;
}

.cr-info-src {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 4px 6px;
  margin-top: 5px;
}

.cr-kind {
  display: inline-flex;
  align-items: center;
  height: 17px;
  padding: 0 6px;
  border-radius: 4px;
  border: 1px solid var(--border-strong);
  background: var(--panel);
  color: var(--text-2);
  font-size: 10px;
  font-weight: 600;
  white-space: nowrap;
}

.cr-kind.vpk {
  border-color: var(--info-line);
  background: var(--info-soft);
  color: var(--info-text);
}

.cr-info-label {
  font-size: 10.5px;
  color: var(--text-3);
  white-space: nowrap;
}

.cr-info-file {
  min-width: 0;
  font-family: var(--mono);
  font-size: 10.5px;
  color: var(--text-3);
  overflow-wrap: anywhere;
}

.cr-info-refs {
  display: flex;
  align-items: flex-start;
  gap: 6px;
  margin-top: 7px;
  padding-top: 7px;
  border-top: 1px solid var(--line-soft);
}

.cr-info-refs .cr-group-label {
  flex: 0 0 52px;
  padding-top: 3px;
}

.cr-ref-chips {
  display: flex;
  flex-wrap: wrap;
  gap: 4px;
  min-width: 0;
}

.cr-ref-chip {
  max-width: 100%;
  padding: 2px 6px;
  border-radius: 5px;
  border: 1px solid var(--ok-line);
  background: var(--ok-soft);
  color: var(--ok-text);
  font-size: 10px;
  text-align: left;
  overflow-wrap: anywhere;
  cursor: pointer;
}

.cr-ref-chip:hover,
.cr-ref-chip.active {
  border-color: var(--accent-line);
  background: var(--accent-soft);
  color: var(--accent-text);
}

.cr-ref-context {
  flex: 0 0 auto;
  margin-top: 8px;
  padding-top: 8px;
  border-top: 1px solid var(--border);
}

.cr-ref-context-head {
  display: flex;
  align-items: center;
  gap: 6px;
  margin-bottom: 6px;
  font-size: 11px;
  color: var(--text-2);
}

.cr-ref-source {
  flex: 1 1 auto;
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  font-size: 10px;
  color: var(--text-3);
}

.cr-ref-tag {
  flex: 0 0 auto;
  padding: 1px 5px;
  border-radius: 4px;
  border: 1px solid var(--ok-line);
  background: var(--ok-soft);
  color: var(--ok-text);
  font-size: 9.5px;
}

.cr-ref-code {
  max-height: 220px;
  margin: 0;
  padding: 9px 10px;
  overflow: auto;
  border-radius: 8px;
  border: 1px solid var(--border);
  background: var(--code-bg, var(--panel-2));
  color: var(--text);
  font-family: var(--mono);
  font-size: 10.5px;
  line-height: 1.65;
  /* 右侧预览只有 330px，wave 那行很长，折行才不会把路径吞掉 */
  white-space: pre-wrap;
  overflow-wrap: anywhere;
  tab-size: 4;
}

.cr-ref-none {
  padding: 8px 10px;
  border-radius: 8px;
  border: 1px dashed var(--border);
  background: var(--panel-2);
  color: var(--text-3);
  font-size: 10.5px;
  line-height: 1.6;
}

.cr-preview > :deep(.preview-inline),
.cr-preview > :deep(.vtf-inline) {
  flex: 1 1 0;
  min-height: 0;
  overflow-y: auto;
}

.cr-preview-msg {
  display: flex;
  align-items: center;
  gap: 7px;
  padding: 10px 12px;
  border-radius: 8px;
  border: 1px solid var(--danger-line);
  background: var(--danger-soft);
  color: var(--danger-text);
  font-size: 11.5px;
}

.cr-empty,
.cr-empty-preview {
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  gap: 6px;
  padding: 22px 14px;
  border-radius: 10px;
  border: 1px dashed var(--border);
  background: var(--panel-2);
  color: var(--text-3);
  text-align: center;
}

.cr-empty.is-error {
  flex-direction: row;
  gap: 8px;
  padding: 10px 12px;
  border-color: var(--danger-line);
  background: var(--danger-soft);
  color: var(--danger-text);
}

.cr-empty-title {
  font-size: 12px;
  font-weight: 600;
  color: var(--text-2);
}

.cr-empty-hint {
  max-width: 460px;
  font-size: 11px;
  line-height: 1.7;
  color: var(--text-3);
}

.cr-empty-preview {
  flex: 1 1 auto;
  min-height: 140px;
}

.cr-empty-preview p {
  font-size: 12px;
  color: var(--text-2);
}

.cr-faint {
  font-size: 10.5px;
  line-height: 1.7;
  color: var(--text-3);
}

.cr-link {
  border: 0;
  background: transparent;
  color: var(--accent-text);
  font-size: 11.5px;
  text-decoration: underline;
  cursor: pointer;
}

@media (max-width: 980px) {
  .cr-main {
    grid-template-columns: minmax(0, 1fr);
  }

  .cr-preview {
    min-height: 360px;
  }
}
</style>
