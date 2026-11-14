<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref, watch } from "vue";
import type { CSSProperties } from "vue";
import { api, toMessage } from "@/api";
import DescText from "@/components/DescText.vue";
import Icon from "@/components/Icon.vue";
import { useLibrary } from "@/composables/useLibrary";
import { useToast } from "@/composables/useToast";
import { ask } from "@/composables/useConfirm";
import { IMPORT_TAG, translateTag } from "@/tags";
import type { ModAnalysis, ModDetail, ModEntry, ModMetaView, PageDesc } from "@/types";
import {
  basename,
  copyText,
  formatBytes,
  formatDate,
  formatRelative,
  hueOf,
  vpkVersionBase,
  vpkVersionNo,
} from "@/utils";

const props = defineProps<{ mod: ModEntry }>();
const emit = defineEmits<{
  (e: "close"): void;
  (e: "toggle"): void;
  /** 点「工坊 #id」：切到解析页并直接解析这一条 */
  (e: "open-workshop", id: string): void;
  /** 点「在 VPK 工具里预览」：把这个包丢给工具箱的 VPK 页签 */
  (e: "open-vpk", path: string): void;
}>();

const {
  mods,
  reveal,
  isBusy,
  activeId,
  isGameLibrary,
  installToGame,
  deleteMod,
  displayTitle,
  originalTitle: originalTitleOf,
  tagLang,
  rename,
  analyze,
  noteAuthor,
  sha1Of,
} = useLibrary();

const toast = useToast();

const detail = ref<ModDetail | null>(null);
const image = ref<string | null>(null);
const error = ref<string | null>(null);
const loading = ref(false);
const localAnalysis = ref<ModAnalysis | null>(null);
const analyzing = ref(false);

const editing = ref(false);
const draft = ref("");

const title = computed(() => displayTitle(props.mod));
const initial = computed(() => (title.value.trim()[0] || "?").toUpperCase());
const hue = computed(() => hueOf(title.value || props.mod.fileName));
// 只传色相，明暗交给主题变量，保证浅色下是淡彩而不是一块黑
const heroStyle = computed<CSSProperties>(() => ({ "--hue": String(hue.value) }) as CSSProperties);
const description = computed(() => detail.value?.description || props.mod.description || "");

/**
 * 简介一律用工坊网页（简体中文）那份：vpk 里的 addoninfo 常常是英文，
 * 而作者真正在维护的是工坊页面上那段文字。面板一打开就去拿，拿不到再退回本地。
 */
const pageDesc = ref<PageDesc | null>(null);
const descLoading = ref(false);

/**
 * 这个 MOD 自己 `meta.json` 里的工坊原样字段（作者 ID / 文件名 / 直链 / 订阅收藏浏览数…）。
 *
 * 纯读本地文件，不联网也不改盘，所以面板一打开就读；数据是用「校验」或下载时
 * 写进去的那份，想刷新就右键点「校验」。
 */
const wsMeta = ref<ModMetaView | null>(null);

async function loadMeta() {
  wsMeta.value = null;
  try {
    wsMeta.value = await api.modMeta(props.mod.fileName, activeId.value ?? undefined);
  } catch {
    wsMeta.value = null;
  }
}

/** 统计数字：三位分组，缺数据给「—」而不是 0（0 是有意义的真实值） */
function fmtNum(value: number | null | undefined): string {
  return typeof value === "number" ? value.toLocaleString("zh-CN") : "—";
}

function openLink(url: string | null) {
  if (url) void api.openUrl(url);
}

async function copyLink(url: string | null) {
  if (!url) return;
  if (await copyText(url)) toast.success("已复制链接");
}

async function loadPageDesc() {
  pageDesc.value = null;
  const id = props.mod.workshopId;
  if (!props.mod.isWorkshop || !id) return;
  // 让后端把接口原样字段（作者 ID、filename、file_size、订阅收藏浏览数…）
  // 写回 MOD 自己的 meta.json。已经补过时后端直接返回，不联网，所以每次都调没事。
  void api.modWorkshopRefresh(props.mod.fileName).catch(() => {});
  descLoading.value = true;
  try {
    pageDesc.value = await api.workshopPageDesc(id);
    // 这一页顺带给了昵称：写回列表，表格那一行立刻跟着更新（后端也存进缓存了）
    if (pageDesc.value?.authorName) noteAuthor(props.mod.fileName, pageDesc.value.authorName);
  } catch {
    // 抓不到不算错误：代理不通时退回本地简介，面板其余部分照常可用
    pageDesc.value = null;
  }
  descLoading.value = false;
}

/** 工坊简介里有 BBCode（[h1]、[b]、[url]…），转成能读的纯文本 */
function plainText(raw: string): string {
  return raw
    .replace(/\[\/?(h[1-6]|b|i|u|list|olist|\*|quote|code|noparse|table|tr|td|th|hr)\]/gi, "\n")
    .replace(/\[url=([^\]]+)\]([\s\S]*?)\[\/url\]/gi, "$2（$1）")
    .replace(/\[url\]([\s\S]*?)\[\/url\]/gi, "$1")
    .replace(/\[img\]([\s\S]*?)\[\/img\]/gi, "[图片]")
    .replace(/\[[^\]]+\]/g, "")
    .replace(/\n{3,}/g, "\n\n")
    .trim();
}

/** 网页简介带链接分段；没有分段（抓到的是纯文本）就让 DescText 平铺显示 */
const descSegs = computed(() => pageDesc.value?.segments ?? []);
const descText = computed(() => {
  if (pageDesc.value?.description) return pageDesc.value.description;
  const local = (props.mod.workshopDescription ?? "").trim() || description.value;
  return plainText(local);
});
/** 简介是从哪来的：界面上标一下，免得用户以为工坊页面也是这么写的 */
const descSource = computed(() => (pageDesc.value ? "工坊网页" : "addoninfo.txt"));
/** 工坊物品但网页没抓到：给一句能操作的提示，而不是静默显示英文 */
const descFallback = computed(
  () => props.mod.isWorkshop && !descLoading.value && !pageDesc.value,
);

/**
 * 「原名」：用户没改名时这条 MOD 该显示的名字。
 *
 * 工坊下载回来的 vpk 文件名就是物品 id（`2927231410.vpk`），包里又常常没写
 * addoninfo，于是 `mod.title` 只有一串数字——把它当「原始名称」纯属误导。
 * 顺序：工坊标题 → 网页中文标题 → 本地标题（跳过纯数字 / 与 id 相同的那种）。
 */
const originalTitle = computed(() => {
  const own = originalTitleOf(props.mod);
  if (own) return own;
  // 本地没记下工坊标题（老 MOD）时，网页那份中文标题也能顶上
  const fromPage = (pageDesc.value?.title ?? "").trim();
  return fromPage && !/^\d+$/.test(fromPage) ? fromPage : "";
});

/** 作者名：本地 meta 没有时用网页那份（同一个页面顺手抓的，不用再打限流接口） */
const authorName = computed(
  () => (props.mod.author ?? "").trim() || (pageDesc.value?.authorName ?? "").trim(),
);

/**
 * 同一份 MOD 的其它版本（`<id>_v1.vpk` 这种）。
 *
 * 更新时旧版不改名留着：玩家可能还在用旧版配的存档 / 服务器，也可能新版出问题
 * 要回退。它们平时在列表里各占一行，只有「多版本」标签提示还有别的；真要看清单
 * 得进这里。
 */
const versions = computed(() => {
  const base = vpkVersionBase(props.mod.fileName);
  const siblings = mods.value.filter((m) => vpkVersionBase(m.fileName) === base);
  if (siblings.length < 2) return [];
  // 最新在最前：没有 `_vN` 后缀的那份就是当前版本；旧版之间按修改时间倒序
  // （`_v2` 其实比 `_v1` 新——每次更新都往下顺延一个号，号大不代表老）
  const ordered = [...siblings].sort((a, b) => {
    const left = vpkVersionNo(a.fileName);
    const right = vpkVersionNo(b.fileName);
    if (left === null && right !== null) return -1;
    if (right === null && left !== null) return 1;
    return (b.modifiedAt ?? 0) - (a.modifiedAt ?? 0);
  });
  // 同名不同目录的两份是同一版本的拷贝（安装到游戏留下的硬链接、导入残留），
  // 不是两个版本：只列第一条，否则「最新」会出现在两行上，没法判断该用哪份
  const seen = new Set<string>();
  const unique = ordered.filter((m) => {
    const key = basename(m.fileName).toLowerCase();
    if (seen.has(key)) return false;
    seen.add(key);
    return true;
  });
  return unique.length > 1 ? unique : [];
});

/** 正在补算 sha1（读整份 vpk，大包要等一会） */
const sha1Busy = ref(false);

async function fillVersionsSha1() {
  const missing = versions.value.filter((m) => !m.sha1).map((m) => m.fileName);
  if (!missing.length || sha1Busy.value) return;
  sha1Busy.value = true;
  try {
    await sha1Of(missing);
  } finally {
    sha1Busy.value = false;
  }
}

// 打开抽屉、或换了一条 MOD 时补算：sha1 是版本身份，缺了这一段就没什么可比的
watch(versions, () => void fillVersionsSha1(), { immediate: true });

/** 版本行里的时间：省掉年份（`11-08 20:32`），年份放在 title 里——这一列太宽
 *  会把文件名挤成省略号，而文件名的差异才是看版本时要找的东西 */
function shortDate(ms: number | null | undefined): string {
  const full = formatDate(ms);
  return full ? full.slice(5) : "—";
}

function sha1Text(mod: ModEntry): string {
  if (mod.sha1) return `${mod.sha1.slice(0, 10)}…`;
  return sha1Busy.value ? "计算中…" : "未计算";
}

async function copySha1(mod: ModEntry) {
  if (!mod.sha1) {
    void fillVersionsSha1();
    return;
  }
  const ok = await copyText(mod.sha1);
  if (ok) toast.success("已复制 sha1");
}

/** 工坊 id 徽章：点了直接去解析页看这一条 */
function openWorkshop() {
  const id = props.mod.workshopId;
  if (!id) return;
  emit("open-workshop", id);
}

/** 「本地导入」不算内容标签（下方「来源」那行已经说了），列在这里只会重复 */
const tags = computed(() =>
  (props.mod.tags ?? [])
    .filter((raw) => raw !== IMPORT_TAG)
    .map((raw) => ({ raw, label: translateTag(raw, tagLang.value) })),
);

/** 新分析过的优先，其次是详情接口带回来的，最后是列表里缓存的 */
const analysis = computed<ModAnalysis | null>(
  () => localAnalysis.value ?? detail.value?.analysis ?? props.mod.analysis ?? null,
);

const topDirs = computed(() => (analysis.value?.topDirs ?? []).slice(0, 6));
const maxDirBytes = computed(() =>
  Math.max(1, ...topDirs.value.map((d) => d.bytes)),
);

const compression = computed(() => {
  const a = analysis.value;
  if (!a || !a.storedBytes) return null;
  const ratio = a.totalBytes / a.storedBytes;
  return ratio > 1.02 ? `${ratio.toFixed(2)}×` : null;
});

/* ---------- 完整字段 ---------- */

/** 展示方式：表格（好读）/ JSON（原样，方便复制反馈） */
const fieldView = ref<"table" | "json">("table");

/**
 * 解析接口返回的**全部**字段。
 *
 * 之前详情页只挑了 6 个字段拼摘要，用户看不出「VPK 里到底有什么」，
 * 也没法判断一个 MOD 为什么跟别的冲突。这里把 entry / analysis / detail
 * 三段原样摊开：字段名用后端 serde 的名字，值做人类可读的转换。
 */
const allFields = computed(() => {
  const a = analysis.value;
  const rows: { group: string; label: string; value: string }[] = [];
  const push = (group: string, label: string, value: unknown) => {
    if (value === null || value === undefined || value === "") return;
    rows.push({
      group,
      label,
      value: typeof value === "number" ? value.toLocaleString("zh-CN") : String(value),
    });
  };

  push("文件", "fileName", props.mod.fileName);
  push("文件", "sizeBytes", formatBytes(props.mod.sizeBytes));
  push("文件", "modifiedAt", formatDate(props.mod.modifiedAt));
  push("文件", "absPath", props.mod.absPath);

  push("解析", "analysis.fileCount", a?.fileCount);
  push("解析", "analysis.totalBytes", a ? formatBytes(a.totalBytes) : null);
  push("解析", "analysis.storedBytes", a ? formatBytes(a.storedBytes) : null);
  push("解析", "analysis.vpkVersion", a?.vpkVersion);
  push("解析", "analysis.kinds", a?.kinds.join("、"));
  push("解析", "analysis.topDirs", a ? `${a.topDirs.length} 个顶层目录` : null);
  push("解析", "analysis.hasAddoninfo", a ? (a.hasAddoninfo ? "是" : "否") : null);
  push("解析", "analysis.campaign", a ? (a.campaign ? "是（含 maps / missions）" : "否") : null);
  push("解析", "analysis.analyzedAt", a ? formatDate(a.analyzedAt) : null);

  push("元数据", "title", props.mod.title);
  push("元数据", "customTitle", props.mod.customTitle);
  push("元数据", "workshopId", props.mod.workshopId);
  push("元数据", "workshopTitle", props.mod.workshopTitle);
  push("元数据", "publishedAt", props.mod.publishedAt ? formatDate(props.mod.publishedAt) : null);
  push("元数据", "author", props.mod.author);
  push("元数据", "version", props.mod.version);
  push("元数据", "tags", props.mod.tags.join("、"));
  push("元数据", "priorityRank", props.mod.priorityRank === null ? "未登记" : `#${props.mod.priorityRank + 1}`);
  push("元数据", "enabled", props.mod.enabled ? "已启用" : "已禁用");
  push("元数据", "isWorkshop", props.mod.isWorkshop ? "是" : "否");
  push("元数据", "hasImage", props.mod.hasImage ? "是" : "否");
  push("元数据", "valid", props.mod.valid ? "正常" : "异常");
  push("元数据", "parseError", props.mod.parseError);

  push("详情", "detail.vpkVersion", detail.value?.vpkVersion);
  push("详情", "detail.fileCount", detail.value?.fileCount);
  push("详情", "detail.description", detail.value?.description ? `${detail.value.description.length} 字` : null);
  push(
    "详情",
    "detail.addonInfoRaw",
    detail.value?.addonInfoRaw ? `${detail.value.addonInfoRaw.split("\n").length} 行` : null,
  );

  return rows;
});

/** 原始 JSON：字段名与后端一致，排查问题直接复制这段 */
const rawJson = computed(() =>
  JSON.stringify(
    {
      entry: props.mod,
      analysis: analysis.value,
      detail: detail.value ? { ...detail.value, addonInfoRaw: detail.value.addonInfoRaw ?? null } : null,
    },
    null,
    2,
  ),
);

const groupedFields = computed(() => {
  const map = new Map<string, { label: string; value: string }[]>();
  for (const row of allFields.value) {
    if (!map.has(row.group)) map.set(row.group, []);
    map.get(row.group)?.push({ label: row.label, value: row.value });
  }
  return [...map.entries()].map(([group, rows]) => ({ group, rows }));
});

async function copyJson() {
  if (await copyText(rawJson.value)) toast.success("已复制解析后的完整 JSON");
  else toast.error("复制失败，可以手动选中 JSON 复制");
}

async function load() {
  loading.value = true;
  error.value = null;
  detail.value = null;
  image.value = null;
  localAnalysis.value = null;
  // 简介和封面各走各的网络，别让其中一条慢的拖住整个面板
  void loadPageDesc();
  // meta.json 是本地文件，几十微秒，直接读
  void loadMeta();
  try {
    detail.value = await api.detail(activeId.value ?? "", props.mod.fileName);
  } catch (err) {
    error.value = toMessage(err);
  }
  try {
    if (props.mod.hasImage) image.value = await api.image(activeId.value ?? "", props.mod.fileName);
  } catch {
    image.value = null;
  }
  loading.value = false;
}

async function reanalyze() {
  if (analyzing.value) return;
  analyzing.value = true;
  const next = await analyze(props.mod);
  if (next) localAnalysis.value = next;
  analyzing.value = false;
}

function startEdit() {
  draft.value = title.value;
  editing.value = true;
}

async function commitEdit() {
  if (!editing.value) return;
  editing.value = false;
  const next = draft.value.trim();
  await rename(props.mod, !next || next === props.mod.title ? null : next);
}

function onKey(event: KeyboardEvent) {
  if (event.key === "Escape" && !editing.value) emit("close");
}

async function onDelete() {
  const ok = await ask({
    title: `删除这个 MOD？`,
    message: displayTitle(props.mod),
    detail: "文件会移入系统回收站（可找回），同时取消其在库里的启用、并从清单中移除。",
    confirmText: "删除",
    danger: true,
  });
  if (!ok) return;
  const ok2 = await deleteMod(props.mod);
  if (ok2) emit("close");
}

onMounted(() => {
  void load();
  window.addEventListener("keydown", onKey);
  document.body.style.overflow = "hidden";
});

onUnmounted(() => {
  window.removeEventListener("keydown", onKey);
  document.body.style.overflow = "";
});

watch(
  () => props.mod.fileName,
  () => {
    editing.value = false;
    void load();
  },
);
</script>

<template>
  <Teleport to="body">
    <div class="overlay" @click.self="emit('close')">
      <aside class="drawer fade-up" role="dialog" aria-modal="true">
        <header class="top">
          <span class="eyebrow">MOD 详情</span>
          <button class="icon-btn" title="关闭 (Esc)" @click="emit('close')">
            <Icon name="x" :size="15" />
          </button>
        </header>

        <div class="scroll">
          <div class="hero" :style="heroStyle">
            <img v-if="image" :src="image" :alt="title" />
            <div v-else class="hero-fallback">
              <svg class="hero-mark" viewBox="0 0 100 100" aria-hidden="true">
                <circle cx="50" cy="50" r="34" fill="none" stroke="currentColor" stroke-width="0.9" />
                <path d="M50 4v18M50 78v18M4 50h18M78 50h18" stroke="currentColor" stroke-width="0.9" />
              </svg>
              <span>{{ initial }}</span>
            </div>
            <div class="hero-shade" v-if="image" />
            <span v-if="mod.isWorkshop" class="hero-badge">WORKSHOP</span>
          </div>

          <div class="content">
            <!-- 标题：点铅笔改名 -->
            <div class="title-row">
              <input
                v-if="editing"
                v-model="draft"
                class="title-input"
                spellcheck="false"
                @keydown.enter.prevent="commitEdit()"
                @keydown.esc.prevent="editing = false"
                @blur="commitEdit()"
              />
              <h2 v-else class="title">{{ title }}</h2>
              <button v-if="!editing" class="title-edit" title="重命名（留空恢复原名）" @click="startEdit">
                <Icon name="pencil" :size="13" />
              </button>
            </div>
            <p v-if="mod.customTitle && originalTitle && originalTitle !== mod.customTitle" class="original-name">
              原名：<span>{{ originalTitle }}</span>
            </p>

            <div class="chips">
              <span class="chip" :class="{ on: mod.enabled }">
                <i class="dot" />
                {{ mod.enabled ? "已启用" : "已禁用" }}
              </span>
              <button
                v-if="mod.isWorkshop"
                class="chip info chip-link"
                :disabled="!mod.workshopId"
                :title="mod.workshopId ? '去工坊解析页看这一条' : '这个 MOD 没记下工坊 id'"
                @click="openWorkshop"
              >
                <Icon name="store" :size="11" />
                工坊{{ mod.workshopId ? ` #${mod.workshopId}` : "" }}
              </button>
              <span v-if="mod.version" class="chip">v{{ mod.version }}</span>
              <span v-if="mod.priorityRank !== null" class="chip">加载顺序 #{{ mod.priorityRank + 1 }}</span>
              <span v-if="!mod.valid" class="chip danger">
                <Icon name="alert" :size="11" /> 文件异常
              </span>
            </div>

            <div v-if="error" class="error">
              <Icon name="alert" :size="14" />
              <span>{{ error }}</span>
            </div>

            <dl class="kv">
              <div><dt>作者</dt><dd>{{ authorName || "未知" }}</dd></div>
              <div><dt>体积</dt><dd>{{ formatBytes(mod.sizeBytes) }}</dd></div>
              <div><dt>安装时间</dt><dd>{{ formatDate(mod.modifiedAt) }}</dd></div>
              <div v-if="mod.publishedAt">
                <dt>发表时间</dt>
                <dd :title="formatRelative(mod.publishedAt)">{{ formatDate(mod.publishedAt) }}</dd>
              </div>
              <div>
                <dt>文件</dt>
                <dd>
                  <span v-if="loading" class="skeleton inline" />
                  <template v-else>{{ detail ? `${detail.fileCount} 个` : "—" }}</template>
                </dd>
              </div>
              <div>
                <dt>来源</dt>
                <dd>{{ mod.isWorkshop ? "创意工坊" : isGameLibrary ? "本地 addons" : "自建库" }}</dd>
              </div>
            </dl>

            <!-- 标签放在简介上面：先看「这属于什么」，再看「它讲了什么」 -->
            <section v-if="tags.length" class="block">
              <h4>标签</h4>
              <div class="tags">
                <span v-for="tag in tags" :key="tag.raw" class="tag" :title="tag.raw">
                  <Icon name="tag" :size="10" />{{ tag.label }}
                </span>
              </div>
            </section>

            <!-- 简介：放在拆包分析前面，用户先看「这是什么」再看「里面有什么」 -->
            <section class="block">
              <div class="block-head">
                <h4>
                  简介
                  <span class="src-tag">{{ descSource }}</span>
                </h4>
              </div>
              <p v-if="descLoading" class="desc desc-loading">正在读取工坊简介…</p>
              <DescText v-else :segments="descSegs" :text="descText || '这个 Mod 没有写简介。'" />
              <!-- 抓不到中文简介是要用户去处理的（多半是代理），不能只是一行灰字 -->
              <div v-if="descFallback" class="desc-warn">
                <Icon name="alert" :size="14" />
                <div>
                  <strong>没能从工坊网页读到中文简介</strong>
                  <p>
                    多半是代理不通，可以到「设置 → 网络代理」检查一下再重新打开本面板。
                    下面是 MOD 自带 <span class="mono">addoninfo.txt</span> 里的文字。
                  </p>
                </div>
              </div>
            </section>

            <!--
              工坊数据：`meta.json` 里跟工坊接口原样对齐的那几个字段。
              放在简介后面——看完「它讲了什么」，接着看「它有多热、源文件是哪个」。
            -->
            <section v-if="wsMeta" class="block">
              <div class="block-head">
                <h4>工坊数据</h4>
                <span class="src-tag">meta.json</span>
              </div>

              <div class="stat-grid">
                <div class="stat">
                  <span class="stat-num">{{ fmtNum(wsMeta.subscriptions) }}</span>
                  <span class="stat-label">当前订阅者</span>
                </div>
                <div class="stat">
                  <span class="stat-num">{{ fmtNum(wsMeta.favorited) }}</span>
                  <span class="stat-label">当前收藏</span>
                </div>
                <div class="stat">
                  <span class="stat-num">{{ fmtNum(wsMeta.lifetimeSubscriptions) }}</span>
                  <span class="stat-label">订阅总计</span>
                </div>
                <div class="stat">
                  <span class="stat-num">{{ fmtNum(wsMeta.lifetimeFavorited) }}</span>
                  <span class="stat-label">收藏总计</span>
                </div>
                <div class="stat">
                  <span class="stat-num">{{ fmtNum(wsMeta.views) }}</span>
                  <span class="stat-label">不重复访客</span>
                </div>
              </div>

              <dl class="kv">
                <div v-if="wsMeta.filename">
                  <dt>工坊文件</dt>
                  <dd class="mono" :title="wsMeta.filename">{{ wsMeta.filename }}</dd>
                </div>
                <div v-if="wsMeta.fileSize">
                  <dt>工坊体积</dt>
                  <dd>
                    {{ formatBytes(wsMeta.fileSize) }}
                    <span class="aside">本地 {{ formatBytes(mod.sizeBytes) }}</span>
                  </dd>
                </div>
                <div v-if="wsMeta.workshopUpdated">
                  <dt>工坊更新</dt>
                  <dd :title="formatDate(wsMeta.workshopUpdated)">
                    {{ formatRelative(wsMeta.workshopUpdated) }}
                  </dd>
                </div>
                <div v-if="wsMeta.filesRecorded">
                  <dt>包内路径</dt>
                  <dd>
                    {{ fmtNum(wsMeta.filesRecorded) }} 条
                    <span class="aside">校验时记录</span>
                  </dd>
                </div>
                <div v-if="wsMeta.fileUrl">
                  <dt>内容直链</dt>
                  <dd class="link-row">
                    <button class="mini-btn" @click="openLink(wsMeta.fileUrl)">
                      <Icon name="external" :size="11" /> 打开
                    </button>
                    <button class="mini-btn" @click="copyLink(wsMeta.fileUrl)">复制</button>
                  </dd>
                </div>
                <div v-if="wsMeta.previewUrl">
                  <dt>预览图</dt>
                  <dd class="link-row">
                    <button class="mini-btn" @click="openLink(wsMeta.previewUrl)">
                      <Icon name="image" :size="11" /> 打开
                    </button>
                    <button class="mini-btn" @click="copyLink(wsMeta.previewUrl)">复制</button>
                  </dd>
                </div>
              </dl>

              <p class="ver-note">
                <Icon name="info" :size="12" />
                这些是工坊接口返回的原样数据，存在 MOD 自己的
                <span class="mono">meta.json</span> 里；右键「校验」会重新拉一遍。
              </p>
            </section>

            <!--
              多版本：同名 VPK 的其它份。
              放在拆包分析上面——拆包说的是「这一份里有什么」，多版本说的是「这几份
              之间是什么关系」，先看清是哪一份再往里看更顺。
            -->
            <section v-if="versions.length > 1" class="block">
              <div class="block-head">
                <h4>多版本</h4>
                <span class="ver-count">{{ versions.length }} 份</span>
              </div>

              <ul class="ver-list">
                <li
                  v-for="(item, index) in versions"
                  :key="item.fileName"
                  class="ver"
                  :class="{ cur: index === 0 }"
                >
                  <span class="ver-tag">{{ index === 0 ? "最新" : "旧版" }}</span>
                  <span class="ver-name mono" :title="item.fileName">{{ item.fileName }}</span>
                  <span class="ver-size">{{ formatBytes(item.sizeBytes) }}</span>
                  <span class="ver-time" :title="formatDate(item.modifiedAt)">
                    {{ shortDate(item.modifiedAt) }}
                  </span>
                  <button
                    class="ver-sha mono"
                    :title="item.sha1 ? `点击复制完整 sha1\n${item.sha1}` : '点击计算 sha1'"
                    @click="copySha1(item)"
                  >
                    {{ sha1Text(item) }}
                  </button>
                </li>
              </ul>

              <p class="ver-note">
                <Icon name="info" :size="12" />
                只有最新那份参与加载；旧版改名成
                <span class="mono">&lt;id&gt;_v1.vpk</span>
                留在库里，回退时把它改回原名即可。
              </p>
            </section>

            <!-- 拆包分析 -->
            <section class="block">
              <div class="block-head">
                <h4>拆包分析</h4>
                <button class="mini-btn" :disabled="analyzing" @click="reanalyze">
                  <Icon name="package" :size="12" :class="{ spin: analyzing }" />
                  {{ analyzing ? "分析中…" : analysis ? "重新分析" : "立即分析" }}
                </button>
              </div>

              <template v-if="analysis">
                <div class="stat-grid">
                  <div class="stat">
                    <span class="stat-num">{{ analysis.fileCount }}</span>
                    <span class="stat-label">内含文件</span>
                  </div>
                  <div class="stat">
                    <span class="stat-num">{{ formatBytes(analysis.totalBytes) }}</span>
                    <span class="stat-label">解包后体积</span>
                  </div>
                  <div class="stat">
                    <span class="stat-num">{{ analysis.kinds.length || "—" }}</span>
                    <span class="stat-label">内容类型</span>
                  </div>
                </div>

                <div v-if="analysis.kinds.length" class="kinds">
                  <span v-for="kind in analysis.kinds" :key="kind" class="kind">{{ kind }}</span>
                </div>

                <ul v-if="topDirs.length" class="dirs">
                  <li v-for="dir in topDirs" :key="dir.dir" class="dir">
                    <span class="dir-name mono">{{ dir.dir }}</span>
                    <span class="dir-bar">
                      <span :style="{ width: `${Math.max(4, (dir.bytes / maxDirBytes) * 100)}%` }" />
                    </span>
                    <span class="dir-meta">{{ dir.files }} 个 · {{ formatBytes(dir.bytes) }}</span>
                  </li>
                </ul>

                <p class="analysis-note">
                  <template v-if="analysis.campaign">
                    <span class="flag ok">战役地图</span>
                  </template>
                  <template v-if="analysis.hasAddoninfo">
                    <span class="flag">含 addoninfo.txt</span>
                  </template>
                  <template v-if="compression">
                    <span class="flag">压缩比 {{ compression }}</span>
                  </template>
                  <span class="faint">分析于 {{ formatRelative(analysis.analyzedAt) }}</span>
                </p>
              </template>
              <p v-else class="analysis-empty">
                {{ loading ? "正在读取 VPK 目录树…" : "还没有拆包记录，点「立即分析」读一下 VPK 的目录树。" }}
              </p>
            </section>

            <section class="block">
              <div class="block-head">
                <h4>完整字段</h4>
                <div class="field-switch">
                  <button
                    class="mini-btn"
                    :class="{ on: fieldView === 'table' }"
                    @click="fieldView = 'table'"
                  >
                    表格
                  </button>
                  <button
                    class="mini-btn"
                    :class="{ on: fieldView === 'json' }"
                    @click="fieldView = 'json'"
                  >
                    JSON
                  </button>
                  <button class="mini-btn" title="复制完整 JSON" @click="copyJson">
                    <Icon name="file" :size="12" />
                    复制
                  </button>
                </div>
              </div>

              <div v-if="fieldView === 'table'" class="fields">
                <div v-for="section in groupedFields" :key="section.group" class="field-group">
                  <div class="field-group-title">{{ section.group }}</div>
                  <dl class="field-list">
                    <div v-for="row in section.rows" :key="row.label">
                      <dt class="mono">{{ row.label }}</dt>
                      <dd :title="row.value">{{ row.value }}</dd>
                    </div>
                  </dl>
                </div>
              </div>
              <pre v-else class="json mono">{{ rawJson }}</pre>
            </section>

            <details v-if="detail?.addonInfoRaw" class="raw">
              <summary>addoninfo.txt 原文</summary>
              <pre class="mono">{{ detail.addonInfoRaw }}</pre>
            </details>
          </div>
        </div>

        <!-- 文件固定贴在底部：它属于「这条 MOD 在磁盘上是什么」，不跟着内容一起滚走。
             绝对路径不上屏（太长、也没人读），要的话在「完整字段」里看 absPath。 -->
        <div class="file-bar">
          <Icon name="box" :size="13" />
          <span class="mono ellipsis">{{ mod.fileName }}</span>
          <button class="link" title="用系统资源管理器定位这个文件" @click="reveal(mod.fileName)">
            定位
          </button>
          <button class="link" title="在「工具箱 → VPK 工具」里打开这个包" @click="emit('open-vpk', mod.absPath)">
            在 VPK 工具里预览
          </button>
        </div>

        <footer class="actions">
          <button class="btn" :disabled="isBusy(mod.fileName)" @click="emit('toggle')">
            <Icon name="power" :size="15" />
            {{ mod.enabled ? "禁用此 Mod" : "启用此 Mod" }}
          </button>
          <button
            v-if="!isGameLibrary"
            class="btn btn-primary"
            :disabled="isBusy(mod.fileName)"
            @click="installToGame(mod)"
          >
            <Icon name="download" :size="15" />
            安装到游戏
          </button>
          <button v-else class="btn btn-primary" @click="reveal(mod.fileName)">
            <Icon name="folder" :size="15" />
            在文件夹中显示
          </button>
          <button
            class="btn btn-ghost danger"
            :disabled="isBusy(mod.fileName)"
            @click="onDelete"
          >
            <Icon name="trash" :size="15" />
            删除
          </button>
        </footer>
      </aside>
    </div>
  </Teleport>
</template>

<style scoped>
.overlay {
  position: fixed;
  inset: 0;
  /* 层级：标签浮层 50 < 抽屉 60 < 新建库对话框 70 < Toast 80 */
  z-index: 60;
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
  width: min(460px, 94vw);
  height: 100%;
  display: flex;
  flex-direction: column;
  background: var(--drawer-bg);
  border-left: 1px solid var(--border-strong);
  box-shadow: var(--shadow-lg);
}

.top {
  display: flex;
  align-items: center;
  justify-content: space-between;
  height: 46px;
  padding: 0 14px 0 18px;
  border-bottom: 1px solid var(--border);
}

.eyebrow {
  font-size: 10.5px;
  letter-spacing: 2px;
  color: var(--text-3);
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

.scroll {
  flex: 1;
  overflow-y: auto;
}

.hero {
  position: relative;
  aspect-ratio: 16 / 9;
  overflow: hidden;
  border-bottom: 1px solid var(--border);
  background:
    radial-gradient(
      120% 120% at 20% 0%,
      hsl(var(--hue, 0) var(--thumb-sat-1) var(--thumb-l1)) 0%,
      hsl(calc(var(--hue, 0) + 30) var(--thumb-sat-2) var(--thumb-l2)) 55%,
      var(--thumb-base) 100%
    );
}

.hero img {
  width: 100%;
  height: 100%;
  object-fit: cover;
}

.hero-fallback {
  position: absolute;
  inset: 0;
  display: grid;
  place-items: center;
}

.hero-mark {
  position: absolute;
  left: 50%;
  top: 50%;
  width: 46%;
  transform: translate(-50%, -50%);
  color: var(--thumb-mark);
  opacity: 0.75;
}

.hero-fallback span {
  position: relative;
  font-size: 62px;
  font-weight: 700;
  color: var(--thumb-initial);
}

.hero-shade {
  position: absolute;
  inset: 0;
  background: linear-gradient(180deg, transparent 45%, rgba(12, 14, 18, 0.85) 100%);
}

.hero-badge {
  position: absolute;
  top: 10px;
  left: 10px;
  font-size: 10px;
  letter-spacing: 0.8px;
  padding: 2px 7px;
  border-radius: 5px;
  color: var(--img-badge-info-text);
  background: var(--img-badge-info-bg);
  border: 1px solid var(--img-badge-info-border);
  backdrop-filter: blur(6px);
}

.content {
  padding: 16px 18px 22px;
}

.title-row {
  display: flex;
  align-items: flex-start;
  gap: 7px;
}

.title {
  flex: 1;
  font-size: 17px;
  font-weight: 650;
  line-height: 1.4;
  word-break: break-word;
}

.title-edit {
  flex: 0 0 auto;
  margin-top: 3px;
  width: 24px;
  height: 24px;
  display: grid;
  place-items: center;
  border-radius: 6px;
  color: var(--text-3);
}

.title-edit:hover {
  color: var(--accent-text);
  background: var(--accent-soft);
}

.title-input {
  flex: 1;
  min-width: 0;
  height: 30px;
  padding: 0 9px;
  border-radius: 7px;
  border: 1px solid var(--accent-line);
  background: var(--input-bg);
  color: var(--text);
  font-size: 15px;
  font-weight: 600;
  outline: none;
}

.original-name {
  margin-top: 5px;
  font-size: 11px;
  color: var(--text-3);
  word-break: break-word;
}

.original-name span {
  color: var(--text-2);
}

.chips {
  display: flex;
  gap: 6px;
  flex-wrap: wrap;
  margin-top: 10px;
}

.chip.on {
  color: var(--ok-text);
  border-color: var(--ok-line);
  background: var(--ok-soft);
}

.chip.info {
  color: var(--info-text);
  border-color: var(--info-line);
  background: var(--info-soft);
}

/* 「工坊 #id」是按钮：点了直接去解析页 */
.chip-link {
  font-family: inherit;
  cursor: pointer;
  transition: filter 0.14s ease;
}

.chip-link:hover:not(:disabled) {
  filter: brightness(1.1);
}

.chip-link:active:not(:disabled) {
  filter: brightness(0.96);
}

.chip-link:disabled {
  opacity: 0.6;
  cursor: default;
}

.chip.danger {
  color: var(--danger-text);
  border-color: var(--danger-line);
  background: var(--danger-soft);
}

.chip .dot {
  width: 5px;
  height: 5px;
  border-radius: 50%;
  background: currentColor;
}

.error {
  display: flex;
  align-items: flex-start;
  gap: 7px;
  margin-top: 12px;
  padding: 9px 11px;
  border-radius: 8px;
  background: var(--danger-soft);
  border: 1px solid var(--danger-line);
  color: var(--danger-text);
  font-size: 12px;
  line-height: 1.5;
}

.kv {
  display: grid;
  grid-template-columns: 1fr 1fr;
  gap: 12px 14px;
  margin: 16px 0 4px;
  padding: 14px;
  border-radius: 10px;
  background: var(--fill-soft);
  border: 1px solid var(--border);
}

.kv > div {
  min-width: 0;
}

dt {
  font-size: 10.5px;
  color: var(--text-3);
  margin-bottom: 3px;
}

dd {
  margin: 0;
  font-size: 12.5px;
  color: var(--text);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.skeleton.inline {
  display: inline-block;
  width: 40px;
  height: 9px;
}

.block {
  margin-top: 18px;
}

.block h4 {
  font-size: 11px;
  letter-spacing: 1.4px;
  color: var(--text-3);
  font-weight: 600;
  margin-bottom: 8px;
  text-transform: uppercase;
}

.block-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  margin-bottom: 8px;
}

.block-head h4 {
  margin-bottom: 0;
}

.mini-btn {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  height: 22px;
  padding: 0 7px;
  border-radius: 6px;
  border: 1px solid var(--border);
  background: var(--panel-2);
  color: var(--text-2);
  font-size: 10.5px;
}

.mini-btn:hover:not(:disabled) {
  color: var(--accent-text);
  border-color: var(--accent-line);
  background: var(--accent-soft);
}

.mini-btn.on {
  color: var(--accent-text);
  border-color: var(--accent-line);
  background: var(--accent-soft);
}

/* ---- 完整字段 ---- */
.field-switch {
  display: flex;
  align-items: center;
  gap: 4px;
}

.fields {
  display: flex;
  flex-direction: column;
  gap: 12px;
}

.field-group-title {
  font-size: 10.5px;
  letter-spacing: 0.08em;
  text-transform: uppercase;
  color: var(--text-dim);
  margin-bottom: 4px;
}

.field-list {
  margin: 0;
  display: flex;
  flex-direction: column;
  gap: 3px;
}

.field-list > div {
  display: grid;
  grid-template-columns: minmax(150px, 44%) minmax(0, 1fr);
  gap: 10px;
  align-items: baseline;
  padding: 3px 6px;
  border-radius: 6px;
}

.field-list > div:nth-child(odd) {
  background: var(--bg-soft);
}

.field-list dt {
  font-size: 11px;
  color: var(--text-dim);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.field-list dd {
  margin: 0;
  font-size: 11.5px;
  color: var(--text-2);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.json {
  margin: 0;
  max-height: 320px;
  overflow: auto;
  padding: 10px 12px;
  border-radius: 9px;
  border: 1px solid var(--border);
  background: var(--bg-soft);
  font-size: 11px;
  line-height: 1.6;
  color: var(--text-2);
  white-space: pre-wrap;
  word-break: break-all;
}

.mini-btn:disabled {
  opacity: 0.6;
  cursor: default;
}

/* ---------- 拆包分析 ---------- */

.stat-grid {
  display: grid;
  grid-template-columns: repeat(3, minmax(0, 1fr));
  gap: 7px;
}

.stat {
  display: flex;
  flex-direction: column;
  gap: 2px;
  padding: 8px 9px;
  border-radius: 8px;
  background: var(--fill-soft);
  border: 1px solid var(--border);
}

.stat-num {
  font-size: 14px;
  font-weight: 650;
  color: var(--text);
  font-variant-numeric: tabular-nums;
}

.stat-label {
  font-size: 10px;
  color: var(--text-3);
}

.kinds {
  display: flex;
  flex-wrap: wrap;
  gap: 5px;
  margin-top: 9px;
}

.kind {
  font-size: 10.5px;
  padding: 2px 7px;
  border-radius: 5px;
  color: var(--text-2);
  background: var(--fill);
  border: 1px solid var(--border);
}

.dirs {
  list-style: none;
  margin: 10px 0 0;
  padding: 0;
  display: flex;
  flex-direction: column;
  gap: 6px;
}

.dir {
  display: grid;
  grid-template-columns: 92px minmax(0, 1fr) auto;
  align-items: center;
  gap: 8px;
}

.dir-name {
  font-size: 10.5px;
  color: var(--text-2);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.dir-bar {
  height: 5px;
  border-radius: 999px;
  background: var(--fill);
  overflow: hidden;
}

.dir-bar span {
  display: block;
  height: 100%;
  border-radius: 999px;
  background: var(--accent-grad);
}

.dir-meta {
  font-size: 10px;
  color: var(--text-3);
  font-variant-numeric: tabular-nums;
  white-space: nowrap;
}

.analysis-note {
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: 6px;
  margin-top: 10px;
  font-size: 10.5px;
}

.flag {
  padding: 1px 6px;
  border-radius: 4px;
  color: var(--text-2);
  background: var(--fill);
  border: 1px solid var(--border);
}

.flag.ok {
  color: var(--ok-text);
  background: var(--ok-soft);
  border-color: var(--ok-line);
}

.analysis-empty {
  font-size: 11.5px;
  color: var(--text-3);
  line-height: 1.6;
}

/* ---------- 多版本 ---------- */

.ver-count {
  font-size: 11px;
  color: var(--text-3);
  font-variant-numeric: tabular-nums;
}

.ver-list {
  display: flex;
  flex-direction: column;
  gap: 2px;
  margin: 2px 0 0;
  padding: 0;
  list-style: none;
}

/* 一行五格：标签 / 文件名 / 体积 / 时间 / sha1 */
.ver {
  display: grid;
  grid-template-columns: 32px minmax(0, 1fr) 50px 62px 80px;
  align-items: center;
  gap: 6px;
  padding: 5px 8px;
  border-radius: 6px;
  font-size: 11.5px;
}

.ver:hover {
  background: var(--hover);
}

/* 当前版本压在后面，旧版淡一点：一眼看出哪个在用 */
.ver:not(.cur) .ver-name,
.ver:not(.cur) .ver-size,
.ver:not(.cur) .ver-time {
  color: var(--text-3);
}

.ver-tag {
  display: inline-grid;
  place-items: center;
  height: 16px;
  border-radius: 4px;
  background: var(--fill-soft);
  color: var(--text-3);
  font-size: 9.5px;
}

.ver.cur .ver-tag {
  background: var(--accent-soft);
  color: var(--accent-text);
}

.ver-name {
  min-width: 0;
  overflow: hidden;
  white-space: nowrap;
  text-overflow: ellipsis;
  color: var(--text-2);
}

.ver-size,
.ver-time {
  color: var(--text-3);
  font-variant-numeric: tabular-nums;
  text-align: right;
  /* 日期是「2026-11-08 20:32」，窄一点就折成两行，这一列不能换行 */
  white-space: nowrap;
}

/* sha1 只漏前 10 位：40 位铺开会把这一行挤成一团，点一下复制全文 */
.ver-sha {
  min-width: 0;
  padding: 2px 6px;
  border: 1px solid var(--border);
  border-radius: 5px;
  background: var(--panel-2);
  color: var(--text-3);
  font-size: 10.5px;
  text-align: center;
  cursor: pointer;
  overflow: hidden;
  white-space: nowrap;
  text-overflow: ellipsis;
}

.ver-sha:hover {
  color: var(--accent-text);
  border-color: var(--accent-line);
  background: var(--accent-soft);
}

/* 说明文字：不能是 flex——里面是「文字 + 行内代码 + 文字」，flex 会把每段
   拆成独立的一块，换行时各块各排各的，读起来是断的 */
.ver-note {
  margin: 8px 0 0;
  font-size: 11px;
  line-height: 1.7;
  color: var(--text-3);
}

.ver-note .icon {
  vertical-align: -2px;
  margin-right: 3px;
}

.ver-note .mono {
  padding: 0 3px;
  border-radius: 3px;
  background: var(--fill-soft);
}

.desc {
  font-size: 12.5px;
  line-height: 1.75;
  color: var(--text-2);
  white-space: pre-wrap;
  user-select: text;
  margin: 0;
  max-height: 260px;
  overflow-y: auto;
}

.desc-loading {
  color: var(--text-dim);
}

.src-tag {
  margin-left: 4px;
  padding: 0 5px;
  border-radius: 999px;
  border: 1px solid var(--border-strong);
  font-size: 9.5px;
  font-weight: 400;
  color: var(--text-dim);
  letter-spacing: 0.03em;
}

.desc-note {
  margin: 8px 0 0;
  font-size: 11px;
  line-height: 1.7;
  color: var(--text-dim);
}

/* 工坊简介抓不到＝需要用户动手（多半是代理），所以整块用警示色抬出来，
   而不是像原来那样只给一行灰字——一眼扫过去很容易当成简介本身 */
.desc-warn {
  display: flex;
  gap: 8px;
  margin: 10px 0 0;
  padding: 10px 12px;
  border-radius: 9px;
  background: var(--warn-soft);
  border: 1px solid var(--warn-line);
  font-size: 12px;
  line-height: 1.65;
}

.desc-warn > svg {
  flex: none;
  margin-top: 2px;
  color: var(--warn);
}

.desc-warn strong {
  display: block;
  font-size: 12.5px;
  font-weight: 650;
  color: var(--warn-text);
  margin-bottom: 2px;
}

.desc-warn p {
  margin: 0;
  color: var(--text-dim);
}

/* 主值后面的小字补充（本地体积、数据来源这类） */
.aside {
  margin-left: 5px;
  font-size: 10.5px;
  color: var(--text-3);
}

.link-row {
  display: flex;
  gap: 6px;
}

.tags {
  display: flex;
  flex-wrap: wrap;
  gap: 6px;
}

.tag {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  font-size: 11px;
  color: var(--text-2);
  background: var(--fill);
  border: 1px solid var(--border);
  border-radius: 5px;
  padding: 3px 7px;
}

/* 底部固定条：文件名 + 定位。只显示库内相对路径，绝对路径留给「完整字段」 */
.file-bar {
  display: flex;
  align-items: center;
  gap: 8px;
  height: 38px;
  flex: 0 0 auto;
  padding: 0 16px;
  border-top: 1px solid var(--border);
  background: var(--panel-2);
  color: var(--text-2);
  font-size: 11.5px;
}

.file-bar .mono {
  flex: 1 1 auto;
  min-width: 0;
}

/* 两个链接都要靠右：只让第一个吃掉空余空间。
   若两个都带 margin-left:auto，flex 会在它们之间也分一份，两个链接就被拉开了 */
.file-bar .link {
  margin-left: 0;
}

.file-bar .link:first-of-type {
  margin-left: auto;
}

.link {
  margin-left: auto;
  color: var(--accent-text);
  font-size: 11.5px;
}

.link:hover {
  text-decoration: underline;
}

.raw {
  margin-top: 18px;
  border: 1px solid var(--border);
  border-radius: 9px;
  background: var(--fill-soft);
  overflow: hidden;
}

.raw summary {
  padding: 9px 12px;
  font-size: 11.5px;
  color: var(--text-2);
  cursor: pointer;
  list-style: none;
}

.raw summary::-webkit-details-marker {
  display: none;
}

.raw pre {
  margin: 0;
  padding: 0 12px 12px;
  font-size: 10.5px;
  line-height: 1.6;
  color: var(--text-3);
  white-space: pre-wrap;
  word-break: break-all;
  max-height: 220px;
  overflow: auto;
  user-select: text;
}

.actions {
  display: flex;
  gap: 8px;
  padding: 12px 16px;
  border-top: 1px solid var(--border);
  background: var(--panel-2);
}

.actions .btn {
  flex: 1;
  justify-content: center;
}

.ellipsis {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  min-width: 0;
}

.spin {
  animation: spin 0.9s linear infinite;
}
</style>
