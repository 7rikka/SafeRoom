<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref, watch } from "vue";
import type { CSSProperties } from "vue";
import { api, toMessage } from "@/api";
import DescText from "@/components/DescText.vue";
import Icon from "@/components/Icon.vue";
import QcDialog from "@/components/QcDialog.vue";
import type { IconName } from "@/components/icon-paths";
import { useLibrary } from "@/composables/useLibrary";
import { useToast } from "@/composables/useToast";
import { motionAllowed } from "@/composables/useMotion";
import { IMPORT_TAG, labeledTags } from "@/tags";
import type {
  MapCampaign,
  ModAnalysis,
  ModDetail,
  ModEntry,
  ModMetaView,
  QcReport,
} from "@/types";
import {
  archiveLabel,
  archiveWarning,
  basename,
  copyText,
  flattenKeyValues,
  formatBytes,
  formatDate,
  formatRelative,
  hueOf,
  parseKeyValues,
  vpkVersionBase,
  vpkVersionNo,
} from "@/utils";

const props = defineProps<{ mod: ModEntry }>();
const emit = defineEmits<{
  (e: "close"): void;
  (e: "toggle"): void;
  /** 点「工坊 #id」：切到解析页并直接解析这一条 */
  (e: "open-workshop", id: string): void;
  /** 点已下载的前置：切到那个 MOD 的详情 */
  (e: "open-mod", fileName: string): void;
  /** 点「在 VPK 工具里预览」：把这个包丢给工具箱的 VPK 页签 */
  (e: "open-vpk", path: string): void;
}>();

const {
  mods,
  reveal,
  activeId,
  isGameLibrary,
  displayTitle,
  originalTitle: originalTitleOf,
  tagLang,
  tagSource,
  modTextLang,
  rename,
  analyze,
  noteAuthor,
  sha1Of,
  patchMods,
  selectVersion,
  isBusy,
} = useLibrary();

/**
 * 面板正在展示的是**哪一份文件**。
 *
 * 列表那一行永远是当前版本（`<id>.vpk`），但「多版本」里的圆点可以选中同组的旧版。
 * 选中旧版之后，体积、安装时间、`v` 版本号、文件数、拆包分析这些都该说旧版的话，
 * 而不是继续挂着当前版本的数字——那会让人以为旧版和它一样大、一样内容。
 *
 * 没选过 / 选中的就是自己 → 直接用列表那条，不多绕一层。
 */
const viewMod = computed<ModEntry>(() => {
  const want = (props.mod.activeVersion ?? "").trim().toLowerCase();
  if (!want || basename(props.mod.fileName).toLowerCase() === want) return props.mod;
  const base = vpkVersionBase(props.mod.fileName);
  return (
    mods.value.find(
      (m) =>
        basename(m.fileName).toLowerCase() === want && vpkVersionBase(m.fileName) === base,
    ) ?? props.mod
  );
});

const toast = useToast();

const detail = ref<ModDetail | null>(null);
const image = ref<string | null>(null);
/** 点封面看大图 */
const preview = ref(false);
const error = ref<string | null>(null);
const loading = ref(false);
const localAnalysis = ref<ModAnalysis | null>(null);
const analyzing = ref(false);

/** 手动重跑的质检结果（优先于详情接口带回的那份） */
const localQc = ref<QcReport | null>(null);
const qcBusy = ref(false);
/** 质检明细弹窗：抽屉里只留入口，报告铺开会把下面的指纹、完整信息顶得很远 */
const qcOpen = ref(false);

const editing = ref(false);
const draft = ref("");

const title = computed(() => displayTitle(props.mod));
const initial = computed(() => (title.value.trim()[0] || "?").toUpperCase());
const hue = computed(() => hueOf(title.value || props.mod.fileName));
// 只传色相，明暗交给主题变量，保证浅色下是淡彩而不是一块黑
const heroStyle = computed<CSSProperties>(() => ({ "--hue": String(hue.value) }) as CSSProperties);
const description = computed(
  () => detail.value?.description || viewMod.value.description || "",
);

/**
 * 简介：**只读 `meta.json` 里那份**，打开面板不联网。
 *
 * 工坊网页（简体中文）的文案比 vpk 里的 addoninfo 靠谱，但跨国网络不该卡在每次
 * 开面板上；想让它跟上网页就点标题右边的「重新获取」，那一下才真去抓。
 */
const descBusy = ref(false);

/**
 * 这个 MOD 自己 `meta.json` 里的工坊原样字段（作者 ID / 文件名 / 直链 / 订阅收藏浏览数…）。
 *
 * 纯读本地文件，不联网也不改盘，所以面板一打开就读；数据是用「校验」或下载时
 * 写进去的那份，想刷新就右键点「校验」。
 */
const wsMeta = ref<ModMetaView | null>(null);
/** `meta.json` 原文：面板底部「完整信息」摊的就是这份文件 */
const metaRaw = ref<string | null>(null);

/**
 * 读这个 MOD 自己的 `meta.json`。
 *
 * 带上 `name` 而不是现取：切版本时可能连续两次进来，回来晚的那次不能把前一次的
 * 结果盖回去（`meta.json` 是整组一份，但面板底部摊的是「此刻这份文件」的账）。
 */
async function loadMeta(name: string) {
  try {
    const [meta, raw] = await Promise.all([
      api.modMeta(name, activeId.value ?? undefined),
      api.modMetaRaw(name, activeId.value ?? undefined).catch(() => null),
    ]);
    if (viewMod.value.fileName !== name) return;
    wsMeta.value = meta;
    metaRaw.value = raw;
  } catch {
    if (viewMod.value.fileName === name) wsMeta.value = null;
  }
}

/**
 * 工坊 id：条目上的优先，列表里没有就退回去读 `meta.json`。
 *
 * 列表是扫描结果，而扫描可能赶在下载收尾写 `meta.json` 之前（那一刻文件已经落盘、
 * 但 workshopId 还没写），于是这条 MOD 一直顶着「自建库 / 本地导入」，连简介的
 * 「重新获取」都是灰的——用户得自己点一次「重新扫描」才对得上。面板本来就要读
 * `meta.json`，拿它的 id 兜一层，不用等用户发现要去刷新。
 */
const workshopId = computed(() => (props.mod.workshopId ?? wsMeta.value?.workshopId ?? "").trim());
/** 是不是工坊来源：`isWorkshop` 会因上面那个时序漏标，所以再看一眼 workshopId */
const fromWorkshop = computed(() => props.mod.isWorkshop || !!workshopId.value);

/**
 * 「工坊数据」那块要不要露。
 *
 * 两条都满足才露：来源是工坊、且真有统计数字。本地导入的 MOD 一律不出——
 * 它没走过工坊接口，五个格子只会是「—」，看着像数据丢了；而导进来的包如果
 * 顺带带了别人写的 meta.json（里面有 workshopId），只看来源又会被误判成工坊 MOD。
 * 五个数里有一个是真数字（含 0，0 也是真实值）才算有数据。
 */
const showWorkshopStats = computed(() => {
  const meta = wsMeta.value;
  if (!meta || !fromWorkshop.value) return false;
  return [
    meta.subscriptions,
    meta.favorited,
    meta.views,
    meta.lifetimeSubscriptions,
    meta.lifetimeFavorited,
  ].some((value) => typeof value === "number");
});

/** 统计数字：三位分组，缺数据给「—」而不是 0（0 是有意义的真实值） */
function fmtNum(value: number | null | undefined): string {
  return typeof value === "number" ? value.toLocaleString("zh-CN") : "—";
}

function openLink(url: string | null) {
  if (!url) return;
  // 后端只放行 http/https：作者在简介里塞了别的协议（或链接被改写坏）时，
  // 以前这里是个没人接的 Promise，点了没反应、也查不到原因
  void api.openUrl(url).catch((err) => toast.error(toMessage(err)));
}

async function copyLink(url: string | null) {
  if (!url) return;
  if (await copyText(url)) toast.success("已复制链接");
}

/**
 * 去工坊网页重新抓一次简介，结果由后端写进 `meta.json` 再返回。
 *
 * 成功之后整份视图都用返回值刷新（`descAt` / 作者昵称 / 原文都可能变），
 * 顺手把列表里那行的作者名也更新掉。
 */
async function refreshDesc() {
  if (descBusy.value) return;
  descBusy.value = true;
  try {
    wsMeta.value = await api.modDescRefresh(props.mod.fileName, activeId.value ?? undefined);
    metaRaw.value = await api
      .modMetaRaw(props.mod.fileName, activeId.value ?? undefined)
      .catch(() => metaRaw.value);
    if (wsMeta.value?.authorName) noteAuthor(props.mod.fileName, wsMeta.value.authorName);
    toast.success("简介已更新并写入 meta.json");
  } catch (err) {
    toast.error(toMessage(err));
  } finally {
    descBusy.value = false;
  }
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

/**
 * **原文**简介：优先读这个 MOD 自己 `meta.json` 里的 `description`，没有再退到
 * 列表那份（`ModEntry.workshopDescription`，来自扫描）。
 *
 * 两份简介是分开存的：`description` 是接口原文，`desc` 是工坊简体中文网页上抓的。
 * 以前这里只读库级那份，而下载收尾并不写库级简介 → 自建库里的新 MOD 切到
 * 「原文」时会掉到 addoninfo 的说明里，明明 meta.json 里就存着工坊原文。
 */
const workshopDesc = computed(
  () =>
    (wsMeta.value?.description ?? "").trim() ||
    (viewMod.value.workshopDescription ?? "").trim(),
);
/** 工坊网页中文简介：wsMeta 到了用它的，没到就用扫描时从 meta.json 带出来的那份 */
const descCn = computed(() => (wsMeta.value?.desc ?? viewMod.value.desc ?? "").trim());
/**
 * 选中的那份简介（中文 / 接口原文，缺一份就回落另一份）。
 *
 * 中文那份是网页抓的（带分段）；原文那份是接口给的。显示另一种语言，总比掉回
 * addoninfo 里那段英文说明（或空白）好。
 */
const pickedDesc = computed(() => {
  const cn = descCn.value;
  const original = workshopDesc.value;
  return modTextLang.value === "zh"
    ? cn || original || description.value
    : original || cn || description.value;
});
const descText = computed(() => plainText(pickedDesc.value));
/**
 * 带链接分段**只属于中文那份**。选中的是接口原文时不能拿它渲染：分段里是另一段
 * 文字，切到「原文」会照样显示中文，而且 `DescText` 只要有分段就优先用它，
 * 连 `descText` 都盖掉了。
 */
const descSegs = computed(() =>
  pickedDesc.value && pickedDesc.value === descCn.value
    ? (wsMeta.value?.descSegs ?? viewMod.value.descSegs ?? [])
    : [],
);
/** 简介是从哪来的：界面上标一下，免得用户以为 addoninfo 里就有这段中文 */
const descSource = computed(() => {
  if (modTextLang.value === "zh" && descCn.value) return "工坊网页";
  if (workshopDesc.value || descCn.value) return "工坊简介";
  return "addoninfo.txt";
});
/** 简介但还没存过网页抓取版：提示去点「重新获取」，而不是静默显示英文 */
const descFallback = computed(
  () => fromWorkshop.value && !descBusy.value && !descCn.value && !workshopDesc.value,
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
  // 本地没记下工坊标题（老 MOD）时，`meta.json` 里那份工坊标题也能顶上
  const fromMeta = (wsMeta.value?.title ?? "").trim();
  return fromMeta && !/^\d+$/.test(fromMeta) ? fromMeta : "";
});

/**
 * 作者：昵称优先。后端在没有昵称时给的是作者 SteamID64，这里加个前缀标出来，
 * 免得 17 位数字看着像乱码——点进 community 就能找到人。
 */
const authorName = computed(() => {
  const raw = (viewMod.value.author ?? "").trim() || (wsMeta.value?.authorName ?? "").trim();
  if (!raw) return "";
  return /^\d{17}$/.test(raw) ? `SteamID ${raw}` : raw;
});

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

/**
 * 「启用时推给游戏的那一份」。
 *
 * 后端扫描时算过一遍（磁盘上真在跑的那份优先，其次才是上次记下的选择），把结果
 * 写在每条的 `activeVersion` 上。这里只把它翻成文件名：选中的文件被删掉、或者
 * 压根没选过时，回落到列表第一行（最新那份），不会出现「一行都没选中」。
 */
const pickedName = computed(() => {
  const names = versions.value.map((m) => basename(m.fileName).toLowerCase());
  const want = (
    versions.value.find((m) => m.activeVersion)?.activeVersion ?? ""
  ).toLowerCase();
  if (want && names.includes(want)) return want;
  return names[0] ?? "";
});

function isPicked(item: ModEntry): boolean {
  return basename(item.fileName).toLowerCase() === pickedName.value;
}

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

/**
 * 重算这条 MOD 的 sha1。
 *
 * 和「重新分析」一样是显式动作：读整份 VPK 算哈希，几 GB 的整合包要好几秒。
 * 算完由后端写回它自己的 `meta.json`，下次扫描直接用。
 */
async function recalcSha1() {
  if (sha1Busy.value) return;
  const name = viewMod.value.fileName;
  sha1Busy.value = true;
  try {
    // 必须 force：默认会命中 meta.json 的 size+mtime 缓存，点了跟没点一样
    const map = await sha1Of([name], true);
    if (map[name]) toast.success("sha1 已重算并写回 meta.json");
    else toast.error("重算失败：文件读不了");
  } finally {
    sha1Busy.value = false;
  }
}

/**
 * 校验这一条：查工坊 → 检查更新 → 比对封面 → 解析包 → 算 sha1，结果写回 meta.json。
 * 和列表「校验」同一个命令，只是作用在当前这一份文件上；跑完重新载入详情，
 * 让体积 / 简介 / 质检 / 版本这些字段立刻跟上。
 */
const verifyBusy = ref(false);
async function verifyThis() {
  if (verifyBusy.value) return;
  const name = viewMod.value.fileName;
  verifyBusy.value = true;
  try {
    const rep = await api.modVerify(name, activeId.value ?? undefined);
    const bits: string[] = [];
    if (rep.fileCount) bits.push(`包内 ${rep.fileCount} 个路径`);
    if (rep.qc?.verdict === "invalid") bits.push("装了不生效");
    else if (rep.qc?.verdict === "warn") bits.push("能用但有毛病");
    if (rep.updated) bits.push("已更新到最新版");
    else if (rep.newer) bits.push(rep.queued ? "发现新版，下载没完成" : "发现新版，已加入下载");
    toast.success(`校验完成${bits.length ? `：${bits.join(" · ")}` : ""}`);
    // 指纹格读的是列表那条的 `sha1`，而校验只把哈希写进了 meta.json：这里不把那一行
    // 重读回来，格子会一直停在打开面板前扫描到的「未计算」。和列表上的「校验」走同一条
    // 局部刷新（只换这一组，不整库重扫）；刷新失败就把返回值直接贴回去兜底。
    try {
      patchMods(await api.refreshMods([name], activeId.value ?? undefined));
    } catch {
      if (rep.sha1) viewMod.value.sha1 = rep.sha1;
    }
    await load();
  } catch (err) {
    toast.error(`校验失败：${toMessage(err)}`);
  } finally {
    verifyBusy.value = false;
  }
}

/** 详情里那条 sha1 的说明：有值就一定和当前文件对得上（后端只放行 size+mtime 一致的缓存） */
const sha1State = computed(() => {
  if (viewMod.value.sha1) return "校验通过";
  return sha1Busy.value ? "计算中…" : "未计算";
});

/** 工坊 id 徽章：点了直接去解析页看这一条 */
function openWorkshop() {
  const id = workshopId.value;
  if (!id) return;
  emit("open-workshop", id);
}

/** 复制工坊 ID（纯数字，不带 # 和链接），方便粘进脚本、工坊链接或搜索框 */
async function copyWorkshopId() {
  const id = workshopId.value;
  if (!id) return;
  if (await copyText(id)) toast.success(`已复制工坊 ID：${id}`);
  else toast.error("复制失败，可以手动选中 ID 复制");
}

/** 用系统浏览器打开当前 MOD 的工坊页面；本地导入的没有工坊页，按钮不显示 */
function openInBrowser() {
  const id = workshopId.value;
  if (!id) return;
  void api.openUrl(`https://steamcommunity.com/sharedfiles/filedetails/?id=${id}`)
    .catch((err) => toast.error(toMessage(err)));
}

/* ---------- 前置依赖 ---------- */

interface DependencyRow {
  id: string;
  title: string;
  previewUrl: string | null;
  /** 库里已下载的对应 MOD（按工坊 id 找，同 id 多版本取当前版本那份） */
  local: ModEntry | null;
}

/**
 * 依赖列表：从 meta.json 存的 requiredItems 读，按工坊 id 在库里查「是否已下载」。
 * 只认工坊 id 精确匹配——本地导入的 MOD 没有 id，不会误认成某个前置。
 */
const dependencies = computed<DependencyRow[]>(() => {
  const list = viewMod.value.requiredItems ?? [];
  return list
    .filter((r) => !!r?.id?.trim())
    .map((r) => {
      const id = r.id.trim();
      const hits = mods.value.filter((m) => (m.workshopId ?? "").trim() === id);
      // 多版本时优先当前版本（fileName 不带 _vN），否则取第一个
      const local =
        hits.find((m) => vpkVersionNo(m.fileName) === null) ?? hits[0] ?? null;
      return { id, title: r.title || `工坊物品 ${id}`, previewUrl: r.previewUrl ?? null, local };
    });
});

const downloadedDeps = computed(() => dependencies.value.filter((d) => d.local).length);

/**
 * 已下载的点了切到它的详情；没下载的直接入队下载。
 * 依赖行已经有工坊 id 和标题，不必再去解析页绕一圈——点一下就进下载列表开始下。
 */
async function openDependency(dep: DependencyRow) {
  if (dep.local) {
    emit("open-mod", dep.local.fileName);
    return;
  }
  try {
    const r = await api.downloadAdd({
      workshopId: dep.id,
      libraryId: activeId.value ?? undefined,
      // 带上标题：后端入队时就不必再打一次接口补名字，也避免弹「工坊物品 <id>」
      title: dep.title,
    });
    toast.success(r.created ? `已加入下载：${dep.title}` : "这条已在下载队列里");
  } catch (err) {
    toast.error(toMessage(err));
  }
}

/** 「本地导入」不算内容标签（下方「来源」那行已经说了），列在这里只会重复 */
const tags = computed(() =>
  labeledTags(
    (props.mod.tags ?? []).filter((raw) => raw !== IMPORT_TAG),
    tagLang.value,
  ),
);

/** 按包内文件结构算出来的那套标签 */
const contentTags = computed(() =>
  labeledTags(props.mod.contentTags ?? [], tagLang.value),
);

/** 详情跟着「设置 → 标签来源」走，只显示选中的那一套 */
const isContentTag = computed(() => tagSource.value === "content");
const shownTags = computed(() => (isContentTag.value ? contentTags.value : tags.value));

/**
 * 内容标签按类别配图标：一个「音效包」和一个「地图包」长得很不一样，
 * 全挂打包盒等于没挂。判断用翻译后的中文，因为内容标签本身就是中文、
 * 工坊标签翻过来也是这几个词。
 */
function tagIcon(label: string): IconName {
  if (label.startsWith("地图") || label.startsWith("战役")) return "map";
  if (label.includes("模型")) return "model";
  if (label.includes("音效") || label.includes("语音") || label.includes("音乐")) return "audio";
  if (label.includes("角色")) return "user";
  if (label.includes("喷漆")) return "spray";
  if (label.includes("贴图")) return "image";
  if (label.includes("服务器")) return "servers";
  return "package";
}

/** 工坊体积：和本地一样就没什么可说，省掉那行重复的小字 */
const workshopSize = computed(() => {
  const remote = wsMeta.value?.fileSize ?? 0;
  return remote && remote !== props.mod.sizeBytes ? remote : 0;
});

/**
 * 「评分」格：工坊星级与评价条数，读 `meta.json`（校验或补全工坊信息时写入）。
 * 老数据没有这两个字段 —— 显示「—」，不假装 0 分；下次校验/刷新会补上。
 */
const wsRating = computed(() => wsMeta.value?.rating ?? null);
const wsRatingCount = computed(() => wsMeta.value?.ratingCount ?? null);

/**
 * 「工坊更新 / 工坊文件 / 内容直链 / 预览图」四格同样第一帧就要显示。
 * 扫描时已把 filename / fileUrl / previewUrl 带进列表条目，workshopUpdated 本来
 * 就有；wsMeta 是刚读回来的权威版本，到了就覆盖，没到之前用列表那份顶上。
 */
const wsFilename = computed(() => wsMeta.value?.filename ?? viewMod.value.filename ?? null);
const wsFileUrl = computed(() => wsMeta.value?.fileUrl ?? viewMod.value.fileUrl ?? null);
const wsPreviewUrl = computed(() => wsMeta.value?.previewUrl ?? viewMod.value.previewUrl ?? null);
const wsUpdated = computed(
  () => wsMeta.value?.workshopUpdated ?? viewMod.value.workshopUpdated ?? null,
);

/** 新分析过的优先，其次是详情接口带回来的，最后是列表里缓存的 */
const analysis = computed<ModAnalysis | null>(
  () => localAnalysis.value ?? detail.value?.analysis ?? viewMod.value.analysis ?? null,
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
 * `addoninfo.txt` 的三种看法：原文 / 解析成 JSON / 摊成表格。
 *
 * 它是 Source 的 KeyValues 文本，不是 JSON，所以「表格」得先解析一遍；
 * 老 VPK 里格式写得再乱（制表符、注释、没引号的数字）也能读，解析不了就只剩原文。
 */
const addonView = ref<"raw" | "json" | "table">("table");

const addonObj = computed(() => {
  const raw = detail.value?.addonInfoRaw;
  return raw ? parseKeyValues(raw) : null;
});

const addonJson = computed(() =>
  addonObj.value ? JSON.stringify(addonObj.value, null, 2) : "",
);

const addonRows = computed(() => (addonObj.value ? flattenKeyValues(addonObj.value) : []));

/**
 * 地图信息：后端从包里的 `missions/*.txt` 读出战役标题、关卡表和支持的模式。
 *
 * 不是地图包时 `detail.mapInfo` 是 null，整块不出现。合集的分卷各自只带一两关，
 * 所以关卡表里会标出「这一关的 bsp 不在本包」。
 */
const mapInfo = computed(() => detail.value?.mapInfo ?? null);

const MODE_LABELS: Record<string, string> = {
  coop: "战役",
  versus: "对抗",
  survival: "生存",
  scavenge: "清道夫",
  realism: "写实",
  versus_survival: "对抗生存",
};

/** 认不出来的模式原样显示（模组自己起的名字） */
function modeLabel(key: string): string {
  return MODE_LABELS[key.toLowerCase()] ?? key;
}

/**
 * 每个战役各自记住选了哪个模式：建图代码末尾要带上它，
 * 控制台里 `map xxx coop/versus/survival` 才会按那个模式开局。
 */
const mapModeChoice = ref<Record<string, string>>({});

function campaignChoiceKey(c: MapCampaign, index: number): string {
  return c.file || `${c.name || c.title || "campaign"}-${index}`;
}

/** 有战役就默认战役（coop），没有就取第一个模式 */
function defaultMode(c: MapCampaign): string {
  return (
    c.modes.find((m) => m.key.toLowerCase() === "coop")?.key ??
    c.modes[0]?.key ??
    ""
  );
}

function selectedMode(c: MapCampaign, index: number): string {
  // 这里只读不写：渲染期间改响应式对象会多触发一轮更新
  return mapModeChoice.value[campaignChoiceKey(c, index)] ?? defaultMode(c);
}

function chooseMode(c: MapCampaign, index: number, key: string) {
  mapModeChoice.value[campaignChoiceKey(c, index)] = key;
}

/** 建图代码：点模式就换末尾那段，没模式时保持原来的 `map <bsp>` */
function buildCommand(c: MapCampaign, index: number, map?: string | null): string {
  const mode = selectedMode(c, index);
  return `map ${map ?? c.startMap ?? ""}${mode ? ` ${mode}` : ""}`;
}

/** 这个包缺了几关（合集分卷常见） */
function missingChapters(c: MapCampaign): number {
  return c.chapters.filter((ch) => !ch.inVpk).length;
}

async function copyBuild(map: string, c: MapCampaign, index: number) {
  const cmd = buildCommand(c, index, map);
  if (await copyText(cmd)) toast.success(`已复制建图代码 ${cmd}`);
  else toast.error("复制失败，可以手动选中这段文字复制");
}

/** 解析 meta.json 原文；手改坏了解析不了，就只剩 JSON 视图可看 */
const metaObj = computed<Record<string, unknown> | null>(() => {
  const raw = metaRaw.value;
  if (!raw) return null;
  try {
    const parsed: unknown = JSON.parse(raw);
    return parsed && typeof parsed === "object" && !Array.isArray(parsed)
      ? (parsed as Record<string, unknown>)
      : null;
  } catch {
    return null;
  }
});

/**
 * 把 `meta.json` 的顶层字段摊成行，**顺序就用文件里的顺序**。
 *
 * 这里回答的是「磁盘上到底存了什么」，所以不做取舍：老版本留下的未知键、
 * 内部基线（`sha1Size` / `sha1Mtime`）、空数组都照列，字段名也不翻译。
 */
const metaFields = computed(() => {
  const obj = metaObj.value;
  if (!obj) return [];
  const rows: { label: string; value: string }[] = [];
  for (const [key, value] of Object.entries(obj)) {
    const text = metaText(key, value);
    if (text !== null) rows.push({ label: key, value: text });
  }
  return rows;
});

/** 值转成人能读的一行；`null` 表示这个字段干脆不列（空值占位没意义） */
function metaText(key: string, value: unknown): string | null {
  if (value === null || value === undefined) return null;
  // 拆包分析是个嵌套对象，直接 String() 会变成 [object Object]
  if (key === "analysis" && typeof value === "object") {
    const a = value as {
      fileCount?: number;
      totalBytes?: number;
      analyzedAt?: number;
    };
    const parts: string[] = [];
    if (a.fileCount) parts.push(`${fmtNum(a.fileCount)} 个文件`);
    if (a.totalBytes) parts.push(`解包 ${formatBytes(a.totalBytes)}`);
    if (a.analyzedAt) parts.push(formatDate(a.analyzedAt));
    return parts.length ? parts.join(" · ") : "有记录";
  }
  if (Array.isArray(value)) {
    // 包内路径动辄几千条，只报总数
    if (key === "files") return `${fmtNum(value.length)} 条路径`;
    // 简介分段是 `{text, url}` 数组，String() 会变成一串 [object Object]
    if (key === "descSegs") {
      const links = value.filter((seg) => (seg as { url?: string | null }).url).length;
      return links ? `${fmtNum(value.length)} 段 · ${fmtNum(links)} 条链接` : `${fmtNum(value.length)} 段`;
    }
    if (!value.length) return "空";
    const head = value.slice(0, 3).map(String).join("、");
    return value.length > 3 ? `${fmtNum(value.length)} 项：${head}…` : head;
  }
  if (typeof value === "number") {
    // 毫秒时间戳 / 字节数只能靠字段名认：meta.json 里没有类型标注
    if (/At$|[Uu]pdated$|mtime$/i.test(key)) return value > 0 ? formatDate(value) : "—";
    if (/[Ss]ize$|[Bb]ytes$/.test(key)) return formatBytes(value);
    return fmtNum(value);
  }
  if (typeof value === "boolean") return value ? "是" : "否";
  const text = String(value).trim();
  // 简介动辄上千字，字段表只给个开头，全文上面已经显示了
  if (key === "desc" && text.length > 80) return `${text.slice(0, 80)}…（${text.length} 字）`;
  return text ? text : null;
}

/** JSON 视图：能解析就美化缩进，解析不了原样贴出来，方便看出哪里写坏了 */
const rawJson = computed(() => {
  const raw = metaRaw.value;
  if (!raw) return "";
  try {
    return JSON.stringify(JSON.parse(raw), null, 2);
  } catch {
    return raw;
  }
});

async function copyJson() {
  if (await copyText(rawJson.value)) toast.success("已复制 meta.json 原文");
  else toast.error("复制失败，可以手动选中 JSON 复制");
}

/** 复制跟着视图走：JSON 视图给解析后的 JSON，原文/表格给文件原文 */
async function copyAddon() {
  const view = addonView.value;
  const text = view === "json" ? addonJson.value : (detail.value?.addonInfoRaw ?? "");
  const what = view === "json" ? "addoninfo JSON" : "addoninfo.txt 原文";
  if (await copyText(text)) toast.success(`已复制 ${what}`);
  else toast.error("复制失败，可以手动选中这段文字复制");
}

/**
 * 上一次 `load()` 真正落地的是哪一份文件。
 *
 * 换版本和换条目不是一回事：换条目得整块重来（上一份的封面、拆包、addoninfo 全不对），
 * 但同组换版本只是「同一件东西的另一份」，把内容清空再长回来，封面会掉到占位图、
 * 拆包那块变成「还没有记录」、滚动高度一缩一涨——看着就是整个面板闪一下。
 */
const loadedName = ref("");

async function load() {
  // 这一次读的是哪份文件：切版本时可能两次进来，回来晚的不许盖掉后发起的
  const name = viewMod.value.fileName;
  const sameGroup = !!loadedName.value && vpkVersionBase(loadedName.value) === vpkVersionBase(name);
  loading.value = true;
  error.value = null;
  if (!sameGroup) {
    detail.value = null;
    image.value = null;
    preview.value = false;
    wsMeta.value = null;
    metaRaw.value = null;
    // 换了个 MOD：上一份战役选的模式不该带到这一份来
    mapModeChoice.value = {};
  }
  // 拆包结果是「这份文件」的账，留着就等于拿上一版的数字给这一版报数
  localAnalysis.value = null;
  localQc.value = null;
  // 工坊数据（订阅/收藏/浏览数）由后端按接口补进 meta.json；已经补过的直接
  // 返回不联网，所以每次打开都调没事。简介**不在这里抓**——那份只在用户点
  // 「重新获取」时才更新。这一步针对整个 MOD，换版本不用重问，仍按列表那条走。
  void api.modWorkshopRefresh(props.mod.fileName, activeId.value ?? undefined).catch(() => null);
  try {
    const next = await api.detail(activeId.value ?? "", name);
    if (viewMod.value.fileName !== name) return;
    detail.value = next;
    loadedName.value = name;
    // 详情顺手做了质检，结论也写进了 meta.json：把列表那条的精简版同步过去，
    // 关掉面板就能看到红标和「无效」筛选计数，不用等下次重扫
    if (next.qc) {
      viewMod.value.qc = {
        verdict: next.qc.verdict,
        checkedAt: next.qc.checkedAt,
        fileCount: next.qc.counts.fileCount,
        live: next.qc.counts.live,
        issues: next.qc.issues.length,
      };
    }
  } catch (err) {
    if (viewMod.value.fileName !== name) return;
    error.value = toMessage(err);
  }
  // meta.json 要在详情之后读：第一次打开详情时后端会顺手把拆包分析写进这份文件，
  // 读早了就看不到刚写进去的 analysis。
  void loadMeta(name);
  try {
    if (viewMod.value.hasImage) {
      const img = await api.image(activeId.value ?? "", name);
      if (viewMod.value.fileName !== name) return;
      image.value = img;
    }
  } catch {
    if (viewMod.value.fileName !== name) return;
    image.value = null;
  }
  // 工坊 MOD 本地还没存封面（老数据、或下载时没拿到缩略图）：让后端按 previewUrl
  // 补一张，落盘之后列表和详情都走本地快路径。补不上就保持占位图，不报错。
  // 封面是整组共用的（同目录那张图），补到了就记在列表那条上。
  if (!image.value && fromWorkshop.value) {
    try {
      const fetched = await api.coverFetch(activeId.value ?? "", props.mod.fileName);
      if (fetched) {
        if (viewMod.value.fileName !== name) return;
        image.value = fetched;
        props.mod.hasImage = true;
      }
    } catch {
      if (viewMod.value.fileName !== name) return;
      image.value = null;
    }
  }
  loading.value = false;
}

/**
 * 质检报告：手动重跑的优先，其次详情接口带回来的那份（每次打开详情都会重算，
 * 因为它本来就要读同一棵目录树，判定只是再遍历一遍）。
 */
const qcReport = computed<QcReport | null>(() => localQc.value ?? detail.value?.qc ?? null);
/** 判「无效」才在标签最左边挂红标 */
const qcInvalid = computed(() => qcReport.value?.verdict === "invalid");

const qcVerdict = computed(() => {
  switch (qcReport.value?.verdict) {
    case "invalid":
      return "装了不生效";
    case "warn":
      return "能用，但有毛病";
    case "ok":
      return "正常生效";
    default:
      return "未质检";
  }
});

/** 质检条标题：结论一句话（通过 / 提醒 / 不通过） */
const qcTitle = computed(() => {
  switch (qcReport.value?.verdict) {
    case "ok":
      return "质检通过 · 无冲突";
    case "warn":
      return "质检提醒 · 能用但有毛病";
    case "invalid":
      return "质检不通过 · 装了不生效";
    default:
      return "尚未质检";
  }
});

/** 质检条副文案：核对了多少条目、多少会被读取、什么时候检查的 */
const qcSummary = computed(() => {
  const report = qcReport.value;
  if (!report) return "点开看明细，确认这个包会不会生效";
  const c = report.counts;
  return `已核对 ${fmtNum(c.fileCount)} 个条目，${fmtNum(c.live)} 个会被游戏读取 · ${formatRelative(report.checkedAt)}`;
});

/** 重跑质检：结论会写进 meta.json，列表上的红标和筛选跟着变 */
async function runQc() {
  if (qcBusy.value) return;
  qcBusy.value = true;
  try {
    const report = await api.qc(activeId.value ?? "", viewMod.value.fileName);
    localQc.value = report;
    // 列表那条拿的是精简版，同步一下，不用等下次扫描
    viewMod.value.qc = {
      verdict: report.verdict,
      checkedAt: report.checkedAt,
      fileCount: report.counts.fileCount,
      live: report.counts.live,
      issues: report.issues.length,
    };
    if (report.verdict === "invalid") {
      toast.info("质检完成：这个包装进 addons 不会改变游戏");
    } else {
      toast.success(`质检完成：${qcVerdict.value}`);
    }
  } catch (err) {
    toast.error(toMessage(err));
  } finally {
    qcBusy.value = false;
  }
}

async function reanalyze() {
  if (analyzing.value) return;
  analyzing.value = true;
  const target = viewMod.value;
  const next = await analyze(target);
  if (next) {
    localAnalysis.value = next;
    // 分析结果已经写回 meta.json，底下的「完整信息」也得跟着刷新
    void loadMeta(target.fileName);
  }
  analyzing.value = false;
}

function startEdit() {
  draft.value = title.value;
  editing.value = true;
}

/** 点标题复制：复制的是当前显示的名字（含自定义改名后的），不是文件名 */
async function copyTitle() {
  if (await copyText(title.value)) toast.success(`已复制标题：${title.value}`);
  else toast.error("复制失败，可以手动选中标题复制");
}

async function commitEdit() {
  if (!editing.value) return;
  editing.value = false;
  const next = draft.value.trim();
  await rename(props.mod, !next || next === props.mod.title ? null : next);
}

/**
 * 关抽屉：先播完滑出动画再交还给父组件。
 *
 * 父组件是 `v-if="selected"`，直接 emit 会让整块面板当场消失，右侧推入的那股
 * 动量就断在半空、关闭时又硬切。这里自己播完退场（CSS 的 drawer-out）再走，
 * 期间挡住重复触发（Esc 连按、按钮连点）。
 *
 * 用 animationend 而不是 setTimeout：定时器和 CSS 时长各写一个数，改一处忘了
 * 另一处就会在半路卸载面板（滑到七成突然消失）。400ms 只是兜底——动画被中途
 * 掐掉（窗口失焦、元素被隐藏）时也保证关得掉。
 */
const closing = ref(false);
let closeTimer = 0;

function requestClose() {
  if (closing.value) return;
  if (!motionAllowed()) {
    emit("close");
    return;
  }
  closing.value = true;
  closeTimer = window.setTimeout(() => emit("close"), 400);
}

/** 进来的动画也会冒到这里，靠 closing 挡掉；子元素的动画靠 target 判断 */
function onDrawerAnimEnd(event: AnimationEvent) {
  if (!closing.value || event.target !== event.currentTarget) return;
  window.clearTimeout(closeTimer);
  emit("close");
}

function onKey(event: KeyboardEvent) {
  if (event.key !== "Escape") return;
  // 质检明细开着时 Esc 只关它：抽屉面板是后面那层，整块一起关会让人丢掉正在看的东西
  if (qcOpen.value) {
    qcOpen.value = false;
    return;
  }
  // 大图开着时 Esc 只关大图，抽屉留着——不然看图看到一半整块面板都没了
  if (preview.value) {
    preview.value = false;
    return;
  }
  if (!editing.value) requestClose();
}

onMounted(() => {
  void load();
  window.addEventListener("keydown", onKey);
  document.body.style.overflow = "hidden";
});

onUnmounted(() => {
  window.removeEventListener("keydown", onKey);
  window.clearTimeout(closeTimer);
  document.body.style.overflow = "";
});

watch(
  () => props.mod.fileName,
  () => {
    editing.value = false;
    // 两块都回表格：换了条目，上一块停在哪一屏对这条没有意义
    fieldView.value = "table";
    addonView.value = "table";
    void load();
  },
);

/**
 * 圆点换了版本：面板里的体积 / 时间 / `v` 版本号 / 文件数 / 拆包都换成那一份的。
 *
 * 跟着 `isBusy` 一起看：换版本要真搬文件时，先被标记忙碌、搬完才落定；忙碌期间的
 * 那次重载读到的可能是搬了一半的包（或者干脆还没换），等它落地再读一次。
 */
watch(
  () => [viewMod.value.fileName, isBusy(viewMod.value.fileName)] as const,
  ([, busy]) => {
    if (busy) return;
    // 停在 cvar / JSON 那一屏，切了版本也该回表格：上一版的行数和内容对不上这一版
    fieldView.value = "table";
    addonView.value = "table";
    void load();
  },
);
</script>

<template>
  <Teleport to="body">
    <div class="overlay" :class="{ closing }" @click.self="requestClose">
      <aside class="drawer" role="dialog" aria-modal="true" @animationend="onDrawerAnimEnd">
        <header class="top">
          <span class="eyebrow">MOD 详情</span>
          <button class="icon-btn" title="关闭 (Esc)" @click="requestClose">
            <Icon name="x" :size="15" />
          </button>
        </header>

        <div class="scroll">
          <div
            class="hero"
            :class="{ zoomable: !!image }"
            :style="heroStyle"
            :title="image ? '点击查看大图' : ''"
            @click="image && (preview = true)"
          >
            <img v-if="image" :src="image" :alt="title" />
            <div v-else class="hero-fallback">
              <svg class="hero-mark" viewBox="0 0 100 100" aria-hidden="true">
                <circle cx="50" cy="50" r="34" fill="none" stroke="currentColor" stroke-width="0.9" />
                <path d="M50 4v18M50 78v18M4 50h18M78 50h18" stroke="currentColor" stroke-width="0.9" />
              </svg>
              <span>{{ initial }}</span>
            </div>
            <span v-if="fromWorkshop" class="hero-badge">创意工坊</span>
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
              <h2 v-else class="title copyable" title="点击复制标题" @click="copyTitle">{{ title }}</h2>
              <button
                v-if="!editing && !viewMod.archive"
                class="title-edit framed"
                title="重命名（留空恢复原名）"
                @click="startEdit"
              >
                <Icon name="pencil" :size="13" />
              </button>
              <button
                v-if="!editing && !viewMod.archive"
                class="title-verify framed"
                :disabled="verifyBusy"
                title="校验：查工坊、检查更新、解析包并算 sha1"
                @click="verifyThis()"
              >
                <Icon name="refresh" :size="12" :class="{ spin: verifyBusy }" />
                {{ verifyBusy ? "校验中" : "校验" }}
              </button>
            </div>
            <p v-if="mod.customTitle && originalTitle && originalTitle !== mod.customTitle" class="original-name">
              原名：<span>{{ originalTitle }}</span>
            </p>

            <div class="chips">
              <span class="chip" :class="{ on: mod.enabled }">
                <i class="dot" />
                {{ viewMod.archive ? "仅存档" : mod.enabled ? "已启用" : "已禁用" }}
              </span>
              <span v-if="viewMod.archive" class="chip danger" :title="archiveWarning(viewMod.archive)">
                <Icon name="alert" :size="11" /> {{ archiveLabel(viewMod.archive) }} 压缩包
              </span>
              <span v-if="fromWorkshop" class="chip info chip-split">
                <button
                  class="chip-part"
                  :disabled="!workshopId"
                  :title="workshopId ? '去工坊解析页看这一条' : '这个 MOD 没记下工坊 id'"
                  @click="openWorkshop"
                >
                  <Icon name="workshop" :size="11" />
                  工坊{{ workshopId ? ` #${workshopId}` : "" }}
                </button>
                <button
                  v-if="workshopId"
                  class="chip-part chip-copy"
                  title="复制工坊 ID"
                  @click="copyWorkshopId"
                >
                  <Icon name="copy" :size="11" />
                </button>
              </span>
              <button
                v-if="fromWorkshop && workshopId"
                class="chip info chip-link"
                title="用系统浏览器打开这个 MOD 的工坊页面"
                @click="openInBrowser"
              >
                <Icon name="external" :size="11" />
                浏览器打开
              </button>
              <span v-if="viewMod.priorityRank !== null" class="chip">
                加载顺序 #{{ viewMod.priorityRank + 1 }}
              </span>
              <span v-else-if="!viewMod.valid" class="chip danger">
                <Icon name="alert" :size="11" /> 文件异常
              </span>
            </div>

            <div v-if="viewMod.archive" class="archive-warning">
              <Icon name="alert" :size="16" />
              <div>
                <strong>{{ archiveLabel(viewMod.archive) }} 压缩包 · 不支持推送到游戏</strong>
                <p>{{ archiveWarning(viewMod.archive) }}</p>
              </div>
            </div>

            <div v-if="error" class="error">
              <Icon name="alert" :size="14" />
              <span>{{ error }}</span>
            </div>

            <!--
              质检入口移到标签行与信息卡之间：它是「装了有没有用」的第一结论，
              不该压在拆包分析后面要滚大半屏才看到。结论一句话就够（能生效 / 有毛病 /
              装了没用），明细是一串路径样例，收进 `QcDialog`，点开再看。判定规则来自
              边界案例详录（E01 空壳、E03 多套一层、E05 目录名写错 …），结论写进
              meta.json，列表上的红标和「无效」筛选都读那份。
            -->
            <section v-if="!viewMod.archive" class="block qc-block">
              <button
                class="qc-entry"
                :class="qcReport?.verdict ?? 'none'"
                :title="qcSummary"
                @click="qcOpen = true"
              >
                <span class="qc-entry-badge">
                  <Icon name="shield" :size="16" />
                </span>
                <span class="qc-entry-text">
                  <span class="qc-entry-title">{{ qcTitle }}</span>
                  <span class="qc-entry-sub">{{ qcSummary }}</span>
                </span>
                <span class="qc-entry-go">
                  查看明细
                  <Icon name="chevronRight" :size="12" />
                </span>
              </button>
            </section>

            <dl class="kv">
              <div><dt>作者</dt><dd>{{ authorName || "未知" }}</dd></div>
              <div>
                <dt>体积</dt>
                <dd>
                  {{ formatBytes(viewMod.sizeBytes) }}
                  <!-- 和本地一样就只说一遍，差几 MB 才值得单独标出工坊那份 -->
                  <span v-if="workshopSize" class="aside">
                    工坊 {{ formatBytes(workshopSize) }}
                  </span>
                </dd>
              </div>
              <div><dt>安装时间</dt><dd>{{ formatDate(viewMod.modifiedAt) }}</dd></div>
              <div v-if="mod.publishedAt">
                <dt>发表时间</dt>
                <dd :title="formatRelative(mod.publishedAt)">{{ formatDate(mod.publishedAt) }}</dd>
              </div>
              <div>
                <dt>评分</dt>
                <dd v-if="wsRating !== null" :title="wsRatingCount !== null ? `${fmtNum(wsRatingCount)} 条评价` : '工坊星级'">
                  <span class="rating-star">★</span> {{ wsRating.toFixed(1) }}
                  <span v-if="wsRatingCount" class="aside">{{ fmtNum(wsRatingCount) }} 条评价</span>
                </dd>
                <dd v-else class="aside" title="工坊评分；校验或刷新工坊信息后写入">—</dd>
              </div>
              <div>
                <dt>来源</dt>
                <dd>{{ fromWorkshop ? "创意工坊" : isGameLibrary ? "本地 addons" : "自建库" }}</dd>
              </div>
              <div v-if="wsUpdated">
                <dt>工坊更新</dt>
                <dd :title="formatDate(wsUpdated)">
                  {{ formatRelative(wsUpdated) }}
                </dd>
              </div>
              <div v-if="wsFilename">
                <dt>工坊文件</dt>
                <dd class="mono" :title="wsFilename">{{ wsFilename }}</dd>
              </div>
              <div v-if="wsFileUrl">
                <dt>内容直链</dt>
                <dd class="link-row">
                  <button class="mini-btn" @click="openLink(wsFileUrl)">
                    <Icon name="external" :size="11" /> 打开
                  </button>
                  <button class="mini-btn" @click="copyLink(wsFileUrl)">复制</button>
                </dd>
              </div>
              <div v-if="wsPreviewUrl">
                <dt>预览图</dt>
                <dd class="link-row">
                  <button class="mini-btn" @click="openLink(wsPreviewUrl)">
                    <Icon name="image" :size="11" /> 打开
                  </button>
                  <button class="mini-btn" @click="copyLink(wsPreviewUrl)">复制</button>
                </dd>
              </div>
            </dl>

            <!-- 前置依赖：有些 MOD 不装前置就不生效，下载时把工坊页的「必需物品」
                 存进了 meta.json。这里按工坊 id 在库里查每一件是否已下载 -->
            <section v-if="dependencies.length" class="block">
              <div class="block-head">
                <h4>
                  前置依赖
                  <span class="src-tag">{{ downloadedDeps }}/{{ dependencies.length }} 已下载</span>
                </h4>
              </div>
              <ul class="dep-list">
                <li v-for="dep in dependencies" :key="dep.id" class="dep-item">
                  <img
                    v-if="dep.previewUrl"
                    class="dep-thumb"
                    :src="dep.previewUrl"
                    :alt="dep.title"
                    loading="lazy"
                  />
                  <span v-else class="dep-thumb dep-thumb-empty">
                    <Icon name="workshop" :size="13" />
                  </span>
                  <span class="dep-info">
                    <span class="dep-title" :title="dep.title">{{ dep.title }}</span>
                    <span class="dep-id mono">#{{ dep.id }}</span>
                  </span>
                  <span
                    class="dep-state"
                    :class="dep.local ? 'ok' : 'missing'"
                  >
                    {{ dep.local ? "已下载" : "未下载" }}
                  </span>
                  <button
                    class="mini-btn dep-action"
                    :title="dep.local ? '打开这个前置的详情' : '直接加入下载队列并开始下载'"
                    @click="openDependency(dep)"
                  >
                    <Icon :name="dep.local ? 'external' : 'download'" :size="11" />
                    {{ dep.local ? "查看" : "下载" }}
                  </button>
                </li>
              </ul>
              <p v-if="downloadedDeps < dependencies.length" class="dep-hint">
                前置未全部下载时，当前 MOD 可能不会生效。
              </p>
            </section>

            <!-- 标签放在简介上面：先看「这属于什么」，再看「它讲了什么」。
                 只显示「设置 → 标签来源」选中的那一套——图标已经能看出处，
                 再顶一格「工坊」「内容」的小前缀纯属噪声 -->
            <section v-if="shownTags.length || qcInvalid" class="block">
              <h4>标签</h4>
              <div class="tags">
                <!-- 无效标固定在最左边：它比任何内容标签都重要 -->
                <span v-if="qcInvalid" class="tag danger" title="质检判定：装了不会改变游戏">
                  <Icon name="x" :size="10" />无效
                </span>
                <span
                  v-for="tag in shownTags"
                  :key="tag.raw"
                  class="tag"
                >
                  <Icon :name="isContentTag ? tagIcon(tag.label) : 'tag'" :size="10" />{{ tag.label }}
                </span>
              </div>
            </section>

            <!-- 简介：放在拆包分析前面，用户先看「这是什么」再看「里面有什么」。
                 内容只读 meta.json，想跟上网页得自己点右边那个按钮 -->
            <section class="block">
              <div class="block-head">
                <h4>
                  简介
                  <span class="src-tag">{{ descSource }}</span>
                </h4>
                <button
                  class="mini-btn"
                  :disabled="descBusy || !fromWorkshop"
                  :title="
                    fromWorkshop
                      ? '去工坊网页重新抓一次简介，写进这个 MOD 的 meta.json'
                      : '本地导入的 MOD 没有工坊网页'
                  "
                  @click="refreshDesc"
                >
                  <Icon name="refresh" :size="11" />
                  {{ descBusy ? "获取中…" : "重新获取" }}
                </button>
              </div>
              <p v-if="descBusy" class="desc desc-loading">正在从工坊网页获取简介…</p>
              <DescText v-else :segments="descSegs" :text="descText || '这个 Mod 没有写简介。'" />
              <!-- 没存过网页简介是要用户去处理的（多半是代理），不能只是一行灰字 -->
              <div v-if="descFallback" class="desc-warn">
                <Icon name="alert" :size="14" />
                <div>
                  <strong>还没存过工坊网页的中文简介</strong>
                  <p>
                    点右上角「重新获取」会去工坊页面抓一次并写入
                    <span class="mono">meta.json</span>；抓不到多半是代理不通，可以先到「设置 →
                    网络设置」看看。下面是 MOD 自带
                    <span class="mono">addoninfo.txt</span> 里的文字。
                  </p>
                </div>
              </div>
            </section>

            <!--
              工坊数据：`meta.json` 里跟工坊接口原样对齐的那几个字段。
              放在简介后面——看完「它讲了什么」，接着看「它有多热、源文件是哪个」。

              这里故意不写 `v-if="wsMeta"`：本地导入的 MOD 也有 meta.json（拆包分析
              就靠它），但没有工坊统计，露出来只会是五个「—」。判断见
              `showWorkshopStats`——来源得是工坊，且五个数里至少有一个是真的。
            -->
            <section v-if="wsMeta && showWorkshopStats" class="block">
              <div class="block-head">
                <h4>
                  工坊数据
                  <span class="src-tag">meta.json</span>
                </h4>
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
                  <span class="stat-num">{{ fmtNum(wsMeta.views) }}</span>
                  <span class="stat-label">不重复访客</span>
                </div>
                <div class="stat">
                  <span class="stat-num">{{ fmtNum(wsMeta.lifetimeSubscriptions) }}</span>
                  <span class="stat-label">订阅总计</span>
                </div>
                <div class="stat">
                  <span class="stat-num">{{ fmtNum(wsMeta.lifetimeFavorited) }}</span>
                  <span class="stat-label">收藏总计</span>
                </div>
              </div>

              <!-- 文件相关的那几项已经并到顶部信息网格，这里只留订阅/收藏这类数字 -->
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

              <ul class="ver-list" role="radiogroup" aria-label="选择要推给游戏的版本">
                <li
                  v-for="(item, index) in versions"
                  :key="item.fileName"
                  class="ver"
                  :class="{ cur: index === 0, picked: isPicked(item) }"
                >
                  <span class="ver-tag">{{ index === 0 ? "最新" : "旧版" }}</span>
                  <span class="ver-name mono" :title="item.fileName">{{ item.fileName }}</span>
                  <span class="ver-size">{{ formatBytes(item.sizeBytes) }}</span>
                  <span class="ver-time" :title="formatDate(item.modifiedAt)">
                    {{ shortDate(item.modifiedAt) }}
                  </span>
                  <button
                    class="ver-pick"
                    role="radio"
                    :aria-checked="isPicked(item)"
                    :disabled="isBusy(item.fileName)"
                    :title="
                      isPicked(item)
                        ? '启用时推给游戏的就是这一份'
                        : '选中这一版：启用这份 MOD 时推它进游戏，同组只会留一份在游戏里'
                    "
                    @click="selectVersion(item)"
                  >
                    <span class="ver-pick-dot" />
                  </button>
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
                列表里只留当前版本这一行，旧版改名成
                <span class="mono">&lt;id&gt;_v1.vpk</span>
                存在库里。圆点选中的那一份就是启用时推给游戏的版本——同组只可能有一份
                在游戏里，选中旧版后当前版本会自动撤掉；这份 MOD 关着的时候只记住选择，
                下次启用照它推。
              </p>
            </section>

            <!-- 拆包分析（压缩包没有 VPK 目录树，不提供分析/质检） -->
            <section v-if="!viewMod.archive" class="block">
              <div class="block-head">
                <h4>
                  拆包分析
                  <span class="src-tag">meta.json</span>
                </h4>
                <button class="mini-btn" :disabled="analyzing" @click="reanalyze">
                  <Icon name="package" :size="12" :class="{ spin: analyzing }" />
                  {{ analyzing ? "分析中…" : analysis ? "重新分析" : "立即分析" }}
                </button>
              </div>

              <template v-if="analysis">
                <div class="stat-grid slim">
                  <div class="stat">
                    <span class="stat-num">{{ analysis.fileCount }}</span>
                    <span class="stat-label">内含文件</span>
                  </div>
                  <div class="stat">
                    <span class="stat-num">{{ formatBytes(analysis.totalBytes) }}</span>
                    <span class="stat-label">解包后体积</span>
                  </div>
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

            <!--
              文件指纹：sha1 是「这份文件到底是什么」的唯一凭据，判断两份 MOD 是不是
              同一个东西、更新后内容有没有真变，都靠它。
              值来自 meta.json 的缓存——后端只在 size + mtime 都对得上时才放行，
              所以显示出来的就是当前文件的值；重算要读整份 VPK，做成显式按钮。
              多版本时看的是 `viewMod` 那一份：切圆点后指纹跟着换，否则两份不一样的
              文件会挂着同一个哈希，比更新前后有没有变就没意义了。
            -->
            <section class="block">
              <div class="block-head">
                <h4>
                  文件指纹
                  <span class="src-tag">meta.json</span>
                </h4>
                <button class="mini-btn" :disabled="sha1Busy" @click="recalcSha1">
                  <Icon name="refresh" :size="12" :class="{ spin: sha1Busy }" />
                  {{ sha1Busy ? "计算中…" : "重算 sha1" }}
                </button>
              </div>

              <div class="fingerprint">
                <div class="fp-head">
                  <span class="fp-hash mono">{{ viewMod.sha1 || "未计算" }}</span>
                  <button v-if="viewMod.sha1" class="mini-btn" @click="copySha1(viewMod)">
                    <Icon name="copy" :size="11" />
                    复制
                  </button>
                </div>
                <span class="fp-state">{{ sha1State }}</span>
              </div>
            </section>

            <!--
              地图包：战役标题 / 建图代码 / 支持的模式 / 关卡表，全从包里的
              missions/*.txt 读（没有战役文件就退回 maps/ 里的 bsp 名单）。
            -->
            <section v-if="mapInfo" class="block">
              <div class="block-head">
                <h4>
                  地图信息
                  <span class="src-tag">{{ mapInfo.hasMission ? "missions/*.txt" : "maps/*.bsp" }}</span>
                </h4>
              </div>

              <div v-for="(c, i) in mapInfo.campaigns" :key="c.file || `no-mission-${i}`" class="map-campaign">
                <div v-if="c.title || c.name" class="map-head">
                  <span class="map-name" :title="c.title || c.name">{{ c.title || c.name }}</span>
                  <span class="chip">{{ c.chapters.length }} 关</span>
                </div>

                <!-- 建图代码：末尾跟当前选中的模式，点下面的模式胶囊切换 -->
                <div v-if="c.startMap" class="map-build">
                  <span class="map-label">建图代码</span>
                  <code class="mono">{{ buildCommand(c, i, c.startMap) }}</code>
                  <button
                    class="mini-btn"
                    :title="`复制 ${buildCommand(c, i, c.startMap)}`"
                    @click="copyBuild(c.startMap ?? '', c, i)"
                  >
                    <Icon name="copy" :size="11" /> 复制
                  </button>
                </div>

                <div v-if="c.modes.length" class="map-modes">
                  <span class="map-label">支持模式</span>
                  <button
                    v-for="m in c.modes"
                    :key="m.key"
                    type="button"
                    class="chip chip-link mode-chip"
                    :class="{ on: selectedMode(c, i) === m.key }"
                    :title="`${modeLabel(m.key)} · ${m.chapters} 关（点击切换建图模式）`"
                    @click="chooseMode(c, i, m.key)"
                  >
                    {{ modeLabel(m.key) }}
                  </button>
                </div>
                <p v-else class="ver-note">
                  <Icon name="info" :size="12" />
                  包里没有战役文件，支持的模式只能进游戏里看；下面是从
                  <span class="mono">maps/</span> 里找到的地图。
                </p>

                <div class="map-chapters">
                  <button
                    v-for="ch in c.chapters"
                    :key="`${ch.index}-${ch.map}`"
                    class="map-row"
                    :class="{ missing: !ch.inVpk }"
                    :title="
                      ch.inVpk
                        ? `复制 ${buildCommand(c, i, ch.map)}`
                        : `${ch.map} 不在这个包里（在合集的其它分卷）`
                    "
                    @click="copyBuild(ch.map, c, i)"
                  >
                    <span class="map-idx mono">{{ ch.index }}</span>
                    <span class="map-ch-title" :title="ch.title || ch.map">{{ ch.title || ch.map }}</span>
                    <span class="map-ch-map mono" :title="ch.map">{{ ch.map }}</span>
                    <Icon name="copy" :size="11" class="map-copy" />
                  </button>
                </div>

                <p v-if="missingChapters(c)" class="ver-note">
                  <Icon name="info" :size="12" />
                  有 {{ missingChapters(c) }} 关的 bsp 不在这个包里——合集按分卷下载时，这部分在别的 VPK 里。
                </p>
              </div>
            </section>

            <!--
              addoninfo.txt：vpk 里那份 KeyValues 原文。和下面的 meta.json 是两回事
              （那份是我们自己写的缓存），所以单独一块，原文 / JSON / 表格三种看法。
            -->
            <section v-if="detail?.addonInfoRaw" class="block">
              <div class="block-head">
                <h4>
                  附加信息
                  <span class="src-tag">addoninfo.txt</span>
                </h4>
                <div class="field-switch">
                  <button
                    class="mini-btn"
                    :class="{ on: addonView === 'raw' }"
                    @click="addonView = 'raw'"
                  >
                    原文
                  </button>
                  <button
                    class="mini-btn"
                    :class="{ on: addonView === 'json' }"
                    @click="addonView = 'json'"
                  >
                    JSON
                  </button>
                  <button
                    class="mini-btn"
                    :class="{ on: addonView === 'table' }"
                    @click="addonView = 'table'"
                  >
                    表格
                  </button>
                  <button
                    class="mini-btn"
                    :title="addonView === 'json' ? '复制 addoninfo JSON' : '复制 addoninfo.txt 原文'"
                    @click="copyAddon"
                  >
                    <Icon name="file" :size="12" />
                    复制
                  </button>
                </div>
              </div>

              <pre v-if="addonView === 'raw'" class="json mono">{{ detail.addonInfoRaw }}</pre>
              <pre v-else-if="addonView === 'json'" class="json mono">{{ addonJson }}</pre>
              <div v-else-if="addonRows.length" class="fields">
                <dl class="field-list">
                  <div v-for="row in addonRows" :key="row.label">
                    <dt class="mono">{{ row.label }}</dt>
                    <dd :title="row.value">{{ row.value || "—" }}</dd>
                  </div>
                </dl>
              </div>
              <!-- 解析失败（格式坏得太离谱）：退回原文，别给个空表格 -->
              <pre v-else class="json mono">{{ detail.addonInfoRaw }}</pre>
            </section>

            <section class="block">
              <div class="block-head">
                <h4>
                  完整信息
                  <span class="src-tag">meta.json</span>
                </h4>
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
                  <button class="mini-btn" title="复制 meta.json 原文" @click="copyJson">
                    <Icon name="file" :size="12" />
                    复制
                  </button>
                </div>
              </div>

              <template v-if="metaObj">
                <div v-if="fieldView === 'table'" class="fields">
                  <dl class="field-list">
                    <div v-for="row in metaFields" :key="row.label">
                      <dt class="mono">{{ row.label }}</dt>
                      <dd :title="row.value">{{ row.value }}</dd>
                    </div>
                  </dl>
                </div>
                <pre v-else class="json mono">{{ rawJson }}</pre>
              </template>
              <p v-else class="analysis-empty">
                这个 MOD 没有自己的 <span class="mono">meta.json</span>
                （平铺在库根的 MOD 共用库级记录），没有可摊开的字段。
              </p>
            </section>
          </div>
        </div>

        <!-- 文件固定贴在底部：它属于「这条 MOD 在磁盘上是什么」，不跟着内容一起滚走。
             绝对路径不上屏（太长、也没人读），要的话在「拆包分析」里看分析结果。 -->
        <div class="file-bar">
          <Icon name="vpk" :size="13" />
          <span class="mono ellipsis">{{ viewMod.fileName }}</span>
          <button
            class="mini-btn"
            title="用系统资源管理器定位这个文件"
            @click="reveal(viewMod.fileName)"
          >
            <Icon name="folder" :size="11" /> 定位
          </button>
          <button
            class="mini-btn"
            title="在「工具箱 → VPK 工具」里打开这个包"
            @click="emit('open-vpk', viewMod.absPath)"
          >
            <Icon name="vpk" :size="11" /> 在 VPK 工具里预览
          </button>
        </div>

        <footer v-if="isGameLibrary" class="actions">
          <button class="btn btn-primary" @click="reveal(viewMod.fileName)">
            <Icon name="folder" :size="15" />
            在文件夹中显示
          </button>
        </footer>
      </aside>

      <!-- 大图：点封面打开。背景压暗但不改图片本身色彩（看图时颜色准确比氛围重要） -->
      <div v-if="preview && image" class="lightbox" @click.self="preview = false">
        <button class="lightbox-close" title="关闭 (Esc)" @click="preview = false">
          <Icon name="x" :size="18" />
        </button>
        <img :src="image" :alt="title" @click.stop />
        <span class="lightbox-hint">点击空白处或按 Esc 关闭</span>
      </div>

      <!-- 质检明细：单独一层（z 72），压在抽屉之上 -->
      <QcDialog
        v-if="qcOpen"
        :report="qcReport"
        :busy="qcBusy"
        :loading="loading"
        :title="title"
        :file="viewMod.fileName"
        :library-id="activeId"
        @rerun="runQc"
        @close="qcOpen = false"
      />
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

/* 退场：遮罩跟着一起淡掉，不然面板滑走了还剩一层灰挡着界面 */
.overlay.closing {
  animation: fade-out 0.2s ease both;
  /* 滑出的这一下别再接收点击：否则点到的是「已经要关掉的东西」 */
  pointer-events: none;
}

@keyframes fade-out {
  to {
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
  /* 圆角只画在本体上，子元素不会跟着裁：底部 .file-bar 有自己的背景色，
     会方方正正地铺到左下角、把圆弧那小块补成直角。overflow 裁一下子元素即可，
     本体的投影画在 border box 外，不受影响。 */
  overflow: hidden;
  /* 侧边抽屉撑满窗口高度，用横向投影；`--shadow-lg` 是对话框那套「往下 24px」，
     放在这里只会在左下角积成一团、再被窗口下沿切断 */
  box-shadow: var(--shadow-drawer, var(--shadow-lg));
  /* 从右边界外整块推进来（位移正好等于自身宽度），比淡入更有方向感 */
  animation: drawer-in 0.34s cubic-bezier(0.22, 1, 0.36, 1) both;
}

@keyframes drawer-in {
  from {
    transform: translateX(100%);
  }
}

.overlay.closing .drawer {
  /* 退出比进入快一点（0.22s vs 0.34s）：关是用户已经决定的事，不该等。
     曲线用减速而不是 ease-in——ease-in 的末段速度最高，量下来最后 10ms 要走
     130px，看着像闪没了；减速曲线一路匀速离开视野，收得干净。 */
  animation: drawer-out 0.22s cubic-bezier(0.4, 0, 0.2, 1) both;
}

@keyframes drawer-out {
  to {
    transform: translateX(100%);
  }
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

/* 面板内容照常滚动，但不显示右侧滚动条（460px 窄栏不挤占内容宽度） */
.scroll {
  flex: 1;
  overflow-y: auto;
  scrollbar-width: none;
}

.scroll::-webkit-scrollbar {
  width: 0;
  height: 0;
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
  /* 默认裁切填满 16:9 的头图；设置里可以改成整张显示（左右留底色） */
  object-fit: var(--fit-detail, cover);
}

/* 有图才可点：从 16:9 的裁切图点开看完整原图 */
.hero.zoomable {
  cursor: zoom-in;
}

.hero.zoomable img {
  transition: transform 0.35s cubic-bezier(0.22, 1, 0.36, 1);
}

.hero.zoomable:hover img {
  transform: scale(1.02);
}

.hero.zoomable::after {
  content: "看大图";
  position: absolute;
  right: 12px;
  bottom: 12px;
  padding: 3px 9px;
  border-radius: 999px;
  font-size: 11px;
  color: #fff;
  background: rgba(0, 0, 0, 0.46);
  backdrop-filter: blur(6px);
  opacity: 0;
  transition: opacity 0.2s ease;
  pointer-events: none;
}

.hero.zoomable:hover::after {
  opacity: 1;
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

/* 点标题复制：给个手型和悬停底色，不然没人知道能点 */
.title.copyable {
  cursor: pointer;
  border-radius: 6px;
  margin: -2px -4px;
  padding: 2px 4px;
  transition: background 0.12s, color 0.12s;
}

.title.copyable:hover {
  color: var(--accent-text);
  background: var(--accent-soft);
}

.title.copyable:active {
  opacity: 0.75;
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

/* 标题行的两个小按钮：描边让它们从标题里分出来，彼此靠 gap 留空隙 */
.framed {
  border: 1px solid var(--border);
  background: var(--card);
}

.title-verify {
  flex: 0 0 auto;
  margin-top: 3px;
  min-height: 24px;
  padding: 0 7px;
  display: inline-flex;
  align-items: center;
  gap: 4px;
  border-radius: 6px;
  color: var(--text-2);
  font-size: 12px;
  white-space: nowrap;
}

.title-verify:hover:not(:disabled) {
  color: var(--accent-text);
  background: var(--accent-soft);
}

.title-verify:disabled {
  opacity: 0.6;
  cursor: default;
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

/* 「工坊 #id」chip 拆成两段：左边去解析页，右边小图标复制工坊 ID。
   复制就放在展示 ID 的地方，不额外多占一个 chip、也不怕窄宽度换行。 */
.chip-split {
  padding: 0;
  gap: 0;
  overflow: hidden;
}

.chip-split .chip-part {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  height: 100%;
  padding: 0 7px;
  border: none;
  background: transparent;
  color: inherit;
  font: inherit;
  letter-spacing: inherit;
  cursor: pointer;
  transition: background 0.14s ease;
}

.chip-split .chip-part:hover:not(:disabled) {
  background: color-mix(in srgb, currentColor 14%, transparent);
}

.chip-split .chip-part:active:not(:disabled) {
  background: color-mix(in srgb, currentColor 22%, transparent);
}

.chip-split .chip-part:disabled {
  opacity: 0.6;
  cursor: default;
}

.chip-split .chip-copy {
  padding: 0 6px;
  border-left: 1px solid color-mix(in srgb, currentColor 22%, transparent);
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

.archive-warning {
  display: flex;
  align-items: flex-start;
  gap: 9px;
  margin-top: 12px;
  padding: 11px 12px;
  border-radius: 9px;
  background: var(--danger-soft);
  border: 1px solid var(--danger-line);
  color: var(--danger-text);
  font-size: 12px;
  line-height: 1.55;
}

.archive-warning strong {
  display: block;
  font-size: 12.5px;
  font-weight: 700;
}

.archive-warning p {
  margin: 3px 0 0;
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

.rating-star {
  color: #e0a11e;
  margin-right: 1px;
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

/* ---- 前置依赖列表 ---- */
.dep-list {
  list-style: none;
  margin: 0;
  padding: 0;
  display: flex;
  flex-direction: column;
  gap: 6px;
}

.dep-item {
  display: flex;
  align-items: center;
  gap: 8px;
  padding: 6px 8px;
  border: 1px solid var(--border);
  border-radius: 7px;
  background: var(--fill);
  min-width: 0;
}

.dep-thumb {
  flex: 0 0 auto;
  width: 30px;
  height: 30px;
  border-radius: 5px;
  object-fit: cover;
  background: var(--panel-2);
}

.dep-thumb-empty {
  display: grid;
  place-items: center;
  color: var(--text-3);
}

.dep-info {
  flex: 1 1 auto;
  min-width: 0;
  display: flex;
  flex-direction: column;
  gap: 1px;
}

.dep-title {
  font-size: 12px;
  color: var(--text);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.dep-id {
  font-size: 10px;
  color: var(--text-3);
}

/* 状态徽标和操作按钮都不许被长标题挤变形（下载两个字曾被挤成两行） */
.dep-state,
.dep-action {
  flex: 0 0 auto;
  white-space: nowrap;
}

.dep-state {
  font-size: 10.5px;
  padding: 1px 6px;
  border-radius: 4px;
}

.dep-state.ok {
  color: var(--ok-text);
  background: var(--ok-soft);
}

.dep-state.missing {
  color: var(--warn-text);
  background: var(--warn-soft);
}

.dep-hint {
  margin: 6px 0 0;
  font-size: 11px;
  color: var(--warn-text);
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

/* ---- 完整信息（meta.json 原文） ---- */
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
  /* break-all 连词中间也断（addonSteamGroupNam / e），有空格/tab 就优先断那里；
     anywhere 保证真超长的 URL、base64 还是能被塞进这一列 */
  overflow-wrap: anywhere;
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

/* 只有两项时别留一个空格子（拆包分析就是这种） */
.stat-grid.slim {
  grid-template-columns: repeat(2, minmax(0, 1fr));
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

/* 一行六格：标签 / 文件名 / 体积 / 时间 / 选中 / sha1 */
.ver {
  display: grid;
  grid-template-columns: 38px minmax(0, 1fr) 50px 58px 18px 74px;
  align-items: center;
  gap: 6px;
  padding: 5px 8px;
  border-radius: 6px;
  font-size: 11.5px;
}

/* 悬停底色只给没选中的行：选中的那行自己有底色，再叠一层会看不出选谁 */
.ver:hover:not(.picked) {
  background: var(--hover);
}

/* 选中的那一行整行铺底色。圆点只有 8px，扫一眼容易漏；整行铺开之后
   「启用时推给游戏的是这一版」不用凑近看。只上底色，不描边、不加左侧色条 ——
   左边那条红边太重，把一行里最该被看见的东西（圆点和文件名）压下去了。 */
.ver.picked {
  background: var(--accent-soft);
}

.ver:not(.picked):hover .ver-name {
  color: var(--text);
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
  height: 17px;
  padding: 0 4px;
  border: 1px solid transparent;
  border-radius: 4px;
  background: var(--fill-soft);
  color: var(--text-3);
  font-size: 9.5px;
  line-height: 1;
  white-space: nowrap;
}

/* 「最新」是这一组里的身份标记，不是交互态。用绿色描边+浅底把它顶出来，
   但**不用主色**——主色这一块只留给「选中」那个圆点，不然「最新」和
   「推给游戏的是它」两种含义会粘成一种颜色。 */
.ver.cur .ver-tag {
  height: 18px;
  border-color: var(--ok-line);
  background: var(--ok-soft);
  color: var(--ok-text);
  font-size: 10.5px;
  font-weight: 600;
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

/* 版本行里的「选中」圆点：选中那份就是启用时推给游戏的版本，同组只留一份 */
.ver-pick {
  display: grid;
  place-items: center;
  width: 16px;
  height: 16px;
  padding: 0;
  border: 1px solid var(--border);
  border-radius: 50%;
  background: var(--panel-2);
  cursor: pointer;
  transition: border-color 0.15s, background 0.15s;
}

.ver-pick:hover:not(:disabled) {
  border-color: var(--accent-line);
}

.ver-pick-dot {
  width: 8px;
  height: 8px;
  border-radius: 50%;
  background: transparent;
  transition: background 0.15s;
}

.ver-pick[aria-checked="true"] {
  border-color: var(--accent-line);
  background: var(--accent-soft);
}

.ver-pick[aria-checked="true"] .ver-pick-dot {
  background: var(--accent-text);
}

.ver-pick:disabled {
  opacity: 0.55;
  cursor: default;
}

/* 选中的那份文件名用正文色，其余淡下去：一眼看出推的是哪一版 */
.ver.picked .ver-name {
  color: var(--text);
}

/* ---------- 地图信息：战役 → 建图代码 → 模式 → 关卡表 ---------- */

/* 一个包里可能有多份战役文件（合集），相邻两份之间拉一条细线隔开 */
.map-campaign + .map-campaign {
  margin-top: 12px;
  padding-top: 12px;
  border-top: 1px solid var(--border);
}

.map-head {
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: 8px;
  min-width: 0;
}

.map-name {
  font-size: 12.5px;
  font-weight: 600;
  color: var(--text-1);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  max-width: 100%;
}

/* 关卡数贴右边，标题长了也不把它挤走 */
.map-head .chip {
  margin-left: auto;
}

/* 建图代码：一条能直接复制进控制台的命令 */
.map-build {
  display: flex;
  align-items: center;
  gap: 8px;
  margin-top: 9px;
  padding: 5px 9px;
  border: 1px solid var(--border);
  border-radius: 8px;
  background: var(--fill-soft);
}

.map-build code {
  flex: 1 1 auto;
  min-width: 0;
  font-size: 11.5px;
  color: var(--text-1);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  user-select: text;
}

.map-label {
  flex: none;
  font-size: 10.5px;
  letter-spacing: 0.3px;
  color: var(--text-3);
}

.map-modes {
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: 6px;
  margin-top: 9px;
}

.map-chapters {
  display: flex;
  flex-direction: column;
  gap: 1px;
  margin-top: 8px;
}

/* 一行一关：整行是按钮，点一下复制 `map <bsp>` */
.map-row {
  display: grid;
  /* 关卡名给一个最小宽度再按内容自适应，右侧留足间距，两列不会粘在一起 */
  grid-template-columns: 22px minmax(140px, auto) minmax(0, 1fr) 14px;
  align-items: center;
  column-gap: 10px;
  width: 100%;
  padding: 5px 8px;
  border: 0;
  border-radius: 7px;
  background: transparent;
  color: inherit;
  font: inherit;
  text-align: left;
  cursor: pointer;
  transition: background 0.12s ease;
}

.map-row:hover {
  background: var(--fill-soft);
}

.map-idx {
  font-size: 10.5px;
  color: var(--text-3);
  text-align: right;
  font-variant-numeric: tabular-nums;
}

.map-ch-title {
  font-size: 11.5px;
  color: var(--text-1);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.map-ch-map {
  padding-left: 10px;
  border-left: 1px solid var(--border);
  font-size: 10.5px;
  color: var(--text-3);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

/* 复制图标平时不占视觉，悬停才亮出来 */
.map-copy {
  color: var(--text-3);
  opacity: 0;
  transition: opacity 0.12s ease;
}

.map-row:hover .map-copy {
  opacity: 1;
}

/* 这一关的 bsp 不在本包里（合集分卷）：压暗 + 地图名划掉 */
.map-row.missing {
  opacity: 0.62;
}

.map-row.missing .map-ch-map {
  text-decoration: line-through;
}

/* 说明文字：不能是 flex——里面是「文字 + 行内代码 + 文字」，flex 会把每段
   拆成独立的一块，换行时各块各排各的，读起来是断的 */
.ver-note {
  margin: 8px 0 0;
  /* 图标 12px + 3px 间距：折行的那几行跟着文字对齐，别缩回图标下面 */
  padding-left: 15px;
  text-indent: -15px;
  font-size: 11px;
  line-height: 1.7;
  color: var(--text-3);
}

.ver-note .icon {
  /* Icon.vue 里 `.icon` 是 display:block（图标按钮里要撑满），直接放进 <p> 会独占一行 */
  display: inline-block;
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
  /* 外层 h4 是 uppercase（中文标题靠它撑整齐），但这里写的是文件名：
     `MISSIONS/*.TXT` 看着像在喊，文件名的真实大小写才有用 */
  text-transform: none;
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

/* 「无效」：质检判了装了不生效。红标，固定在标签最左边 */
.tag.danger {
  color: var(--danger-text);
  background: var(--danger-soft);
  border-color: var(--danger-line);
  font-weight: 600;
}

/* 质检入口：结论卡片（圆形徽标 + 结论 + 副文案 + 查看明细），明细在 QcDialog 里 */
/* 放在标签行与信息卡之间：上边比通用 .block 略紧，贴近 chips */
.qc-block {
  margin-top: 14px;
}

.qc-entry {
  display: flex;
  align-items: center;
  gap: 10px;
  width: 100%;
  padding: 9px 10px 9px 11px;
  border-radius: 12px;
  border: 1px solid var(--border);
  background: var(--fill-soft);
  color: var(--text-2);
  text-align: left;
  cursor: pointer;
  transition: border-color 0.14s ease, background 0.14s ease;
}

.qc-entry:hover {
  border-color: var(--border-strong);
}

.qc-entry-badge {
  display: grid;
  place-items: center;
  width: 32px;
  height: 32px;
  flex: 0 0 32px;
  border-radius: 50%;
  background: var(--fill);
  color: var(--text-2);
}

.qc-entry-text {
  display: flex;
  flex-direction: column;
  gap: 1px;
  flex: 1;
  min-width: 0;
}

.qc-entry-title {
  font-size: 13px;
  font-weight: 700;
  line-height: 1.35;
  color: var(--text);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.qc-entry-sub {
  font-size: 11px;
  line-height: 1.4;
  color: var(--text-3);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.qc-entry-go {
  display: inline-flex;
  align-items: center;
  gap: 2px;
  height: 26px;
  padding: 0 8px 0 10px;
  flex: 0 0 auto;
  border-radius: 8px;
  border: 1px solid var(--border);
  background: var(--panel);
  color: var(--text-2);
  font-size: 11.5px;
  transition: border-color 0.14s ease, color 0.14s ease;
}

.qc-entry:hover .qc-entry-go {
  border-color: var(--border-strong);
  color: var(--text);
}

/* 结论配色：通过=绿、提醒=黄、不通过=红；未质检保持中性 */
.qc-entry.ok {
  border-color: var(--ok-line);
  background: var(--ok-soft);
}

.qc-entry.warn {
  border-color: var(--warn-line);
  background: var(--warn-soft);
}

.qc-entry.invalid {
  border-color: var(--danger-line);
  background: var(--danger-soft);
}

.qc-entry.ok .qc-entry-badge,
.qc-entry.warn .qc-entry-badge,
.qc-entry.invalid .qc-entry-badge {
  background: var(--panel);
}

.qc-entry.ok .qc-entry-badge,
.qc-entry.ok .qc-entry-title {
  color: var(--ok-text);
}

.qc-entry.warn .qc-entry-badge,
.qc-entry.warn .qc-entry-title {
  color: var(--warn-text);
}

.qc-entry.invalid .qc-entry-badge,
.qc-entry.invalid .qc-entry-title {
  color: var(--danger-text);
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

/* 两个按钮都要靠右：只让第一个吃掉空余空间。
   若都带 margin-left:auto，flex 会在它们之间也分一份，两个按钮就被拉开了 */
.file-bar .mini-btn {
  margin-left: 0;
  flex: 0 0 auto;
}

.file-bar .mini-btn:first-of-type {
  margin-left: auto;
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

/* 40 位哈希在抽屉里一行放不下：允许换行，别用 dd 的省略号把它吃掉一半 */
.fingerprint {
  margin: 14px 0 4px;
  padding: 12px 14px;
  border-radius: 10px;
  background: var(--fill-soft);
  border: 1px solid var(--border);
}

.fp-head {
  display: flex;
  align-items: center;
  gap: 10px;
}

.fp-hash {
  flex: 1;
  min-width: 0;
  font-size: 12.5px;
  line-height: 1.55;
  color: var(--text);
  word-break: break-all;
  user-select: all;
}

.fp-state {
  display: inline-block;
  margin-top: 6px;
  font-size: 11.5px;
  color: var(--text-3);
}

.lightbox {
  position: fixed;
  inset: 0;
  z-index: 1;
  display: grid;
  place-items: center;
  padding: 4vh 4vw;
  background: rgba(0, 0, 0, 0.74);
  backdrop-filter: blur(6px);
  cursor: zoom-out;
  animation: fade-in 0.16s ease both;
}

.lightbox img {
  /* 小图保持原尺寸，别为了铺满网格把 640px 的工坊图吹成 1400px 的糊片 */
  justify-self: center;
  width: auto;
  height: auto;
  max-width: 100%;
  max-height: 86vh;
  object-fit: contain;
  border-radius: 10px;
  box-shadow: 0 28px 72px rgba(0, 0, 0, 0.55);
  cursor: default;
}

.lightbox-close {
  position: absolute;
  top: 16px;
  right: 18px;
  display: grid;
  place-items: center;
  width: 34px;
  height: 34px;
  border: none;
  border-radius: 50%;
  color: #fff;
  background: rgba(255, 255, 255, 0.14);
  cursor: pointer;
  transition: background 0.16s ease;
}

.lightbox-close:hover {
  background: rgba(255, 255, 255, 0.26);
}

.lightbox-hint {
  position: absolute;
  bottom: 18px;
  left: 50%;
  transform: translateX(-50%);
  font-size: 12px;
  color: rgba(255, 255, 255, 0.62);
  pointer-events: none;
}
</style>
