<script setup lang="ts">
import { computed, nextTick, onMounted, onUnmounted, ref, watch } from "vue";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { api, toMessage } from "@/api";
import DescText from "@/components/DescText.vue";
import FavoritesDialog from "@/components/FavoritesDialog.vue";
import Icon from "@/components/Icon.vue";
import ImageLightbox from "@/components/ImageLightbox.vue";
import SteamDesc from "@/components/SteamDesc.vue";
import { useDownloads } from "@/composables/useDownloads";
import { useFavorites } from "@/composables/useFavorites";
import { useLibrary } from "@/composables/useLibrary";
import { confirmMeteredDownload } from "@/composables/useMeteredGuard";
import { useToast } from "@/composables/useToast";
import { translateTagGroup, translateTags } from "@/tags";
import type { DownloadTask, SettingsAnchor, WorkshopCollection, WorkshopItem } from "@/types";
import { copyText, formatBytes, formatDate, formatRelative } from "@/utils";
import WorkshopBrowse from "./WorkshopBrowse.vue";

const emit = defineEmits<{
  (e: "goto", view: "library" | "settings" | "downloads", anchor?: SettingsAnchor): void;
  /** 还没有 MOD 库时由这里打开「新建库」：游戏目录不能当下载目标 */
  (e: "create-library"): void;
}>();

const props = defineProps<{
  /** 外部要求解析的条目（详情面板点「工坊 #id」），seq 变化 = 新请求 */
  preset?: { id: string; seq: number } | null;
}>();

/**
 * 详情面板里点「工坊 #id」：切到这一页就直接解析那一条，用户不用再抄一遍链接。
 * 看 `seq` 而不是 `id`——同一个物品连点两次也该重新解析一次。
 *
 * 必须**先切到「解析链接」页签**再解析，和浏览页点卡片（`openFromBrowse`）同一套：
 * 只调 `resolve()` 的话，请求在跑、界面还停在浏览列表上，用户看到的是「跳过来了
 * 但什么都没发生」。顺带把滚动位置归零——上次可能停在解析结果的下半截（下载列 /
 * 前置物品），不归零的话输入框和「正在解析」都在屏幕外面。
 */
watch(
  () => props.preset,
  (preset) => {
    if (!preset) return;
    setTab("resolve");
    void nextTick(() => {
      if (viewEl.value) viewEl.value.scrollTop = 0;
    });
    void resolve(`https://steamcommunity.com/sharedfiles/filedetails/?id=${preset.id}`);
  },
);

const toast = useToast();
const { mods, modLibraries, activeId, refresh, tagLang } = useLibrary();
const { tasks, add, starting, refresh: refreshTasks } = useDownloads();
const favorites = useFavorites();

/** 塞进 CSS 变量当 url("…") 用，给工坊封面的「完整显示」模糊底图用 */
function coverUrl(url: string | null | undefined) {
  if (!url) return undefined;
  return { "--cover-url": `url("${url.replace(/\\/g, "\\\\").replace(/"/g, '\\"')}")` };
}


/**
 * MOD 库里的文件变了（下载完成自动重扫、删掉某个 MOD）就重拉一次任务列表。
 *
 * 队列记录里 `done` 那几条的「文件还在不在」是后端按磁盘现算的，删完不重拉
 * 就一直停在旧结论上，工坊页会继续显示「已下载 · 已写入」。
 */
watch(
  () => mods.value.map((m) => m.fileName).join("\n"),
  () => void refreshTasks(),
);

const input = ref("");
const item = ref<WorkshopItem | null>(null);
/** 解析到合集时放在这里，和 item 互斥 */
const collection = ref<WorkshopCollection | null>(null);
/** 合集里勾中的物品 id（默认全选，库里已有的不勾） */
const picked = ref<string[]>([]);
/** 加载失败的封面 id：Steam 的缩略图偶尔给 404，别留一个空洞 */
const brokenCovers = ref<string[]>([]);

function markBroken(id: string) {
  if (!brokenCovers.value.includes(id)) brokenCovers.value.push(id);
}

/** 编号点一下就能拿走：粘进链接、丢给朋友查工坊，都比手抄 10 位数字省事 */
async function copyId(id: string) {
  const ok = await copyText(id);
  if (ok) toast.success(`已复制编号 ${id}`);
  else toast.error("复制失败，请手动选中编号");
}

/**
 * 复制直链（VPK / 封面）。
 *
 * 两个地址都是 CDN 上的真实文件地址：VPK 那条可以丢给下载器或命令行，
 * 封面那条能直接贴进 Markdown；页面上不展开整串 URL（太长，撑破布局），
 * 所以只给按钮，复制成功再说一句。
 */
async function copyDirectUrl(url: string | null | undefined, label: string) {
  const text = (url ?? "").trim();
  if (!text) {
    toast.error(`这条没有${label}`);
    return;
  }
  const ok = await copyText(text);
  if (ok) toast.success(`已复制${label}`);
  else toast.error("复制失败，请手动选中链接");
}

/** 复制封面直链；没抓到封面时退回工坊页链接，别让按钮灰着点不动 */
async function copyCover(previewUrl: string | null | undefined, pageUrl: string) {
  const cover = (previewUrl ?? "").trim();
  if (cover) {
    await copyDirectUrl(cover, "封面直链");
    return;
  }
  const ok = await copyText(pageUrl);
  if (ok) toast.info("没抓到封面直链，已复制工坊页链接");
  else toast.error("复制失败，请手动选中链接");
}

/** 合集子项的一行简介：优先网页中文那份，没有就用接口原文（已是拍平的纯文本） */
function itemBrief(it: WorkshopItem): string {
  const text = (it.cnDescription || it.description || "").replace(/\s+/g, " ").trim();
  return text.length > 140 ? `${text.slice(0, 140)}…` : text;
}
const bulkAdding = ref(false);
const loading = ref(false);
const error = ref<string | null>(null);
const targetLib = ref<string | null>(null);

/**
 * 顶部两个页签：浏览（按排序和标签翻列表）/ 解析（按链接查一条）。
 *
 * 收藏不在这里：它是一份跨页面的书签，塞进页签会把分段控件撑成三格、
 * 滑块也跟着对不齐（而且从别处想看还得先切到工坊页）。现在它是右上角
 * 一个按钮，点开就是一个独立的收藏弹窗。
 *
 * 记在 localStorage 而不是 settings.json：这是纯界面偏好，和主题、动效一个级别，
 * 没必要为它多一个后端字段、多一次写盘。
 */
type WorkshopTab = "resolve" | "browse";

function readTab(): WorkshopTab {
  try {
    // 老版本存过 "fav"：那个页签已经没了，落到默认的「浏览」
    return localStorage.getItem("l4d2.workshopTab") === "browse" ? "browse" : "resolve";
  } catch {
    // 隐私模式 / 存储被禁：不支持就别记，默认解析
    return "resolve";
  }
}

const tab = ref<WorkshopTab>(readTab());
/** 收藏弹窗开着没有：右上角那个按钮管它 */
const favOpen = ref(false);
/**
 * 滑块停在第几个：页签等宽，位移就是「格子宽 × 序号」。
 *
 * 序号必须**跟模板里的顺序一致**（浏览 0 / 解析 1）。之前三页签时写成了
 * browse=1，白色底块就比选中文字右移一格，看着像选错了页签。
 */
const tabIndex = computed(() => (tab.value === "browse" ? 0 : 1));

/**
 * 浏览页是否已经挂载过。
 *
 * 切到解析页时不能把浏览页卸载：`v-if` 一卸，回来重新挂载就会重新拉一页 100 条，
 * 用户刚才翻到的第 7 页、选中的标签全没了。所以浏览页用 `v-show` 常驻，
 * 只有「从没打开过」时才不创建——避免进工坊页就白打一次接口。
 */
const browseMounted = ref(tab.value === "browse");

/**
 * 浏览页的滚动位置。
 *
 * 浏览页被 `v-show` 藏起来时高度塌成 0，外层 `.view` 的 scrollTop 会被浏览器
 * 夹回 0；不记下来的话，切回来虽然数据还在（第 7 页也还在），人却停在列表顶部，
 * 看上去仍然像「刷新过一遍」。所以离开时记一笔，回来时放回去。
 */
const viewEl = ref<HTMLElement | null>(null);
let browseScroll = 0;

/**
 * 滚动条槽宽。
 *
 * 全局 `.view` 是 `scrollbar-gutter: stable`（右侧常驻 10px 槽），但工坊页的滚动都在
 * 容器里：浏览是 `.results`、合集是 `.col-list`、简介是 `.bb`，外层不该白占一条槽
 * （那会让左右 padding 虽然都是 26，右边看起来却多了 10px）。这里把 `.view` 覆盖成
 * auto：只有解析结果超过一屏、真的出现整页滚动条时才有滚动条。
 *
 * 真出现时量出它占的宽度写到 `--sb-gutter` 上，右内边距扣掉，内容左右仍对齐 26px
 * ——和下载页同一个约定。用 ResizeObserver 而不是只跑一次：页面被 v-show 藏着时
 * 宽度是 0，切过来才量得到；滚动条出现 / 消失时内容宽度变化也会触发。
 */
let viewGutterRO: ResizeObserver | null = null;

function measureGutter() {
  const el = viewEl.value;
  if (!el || !el.offsetWidth) return;
  const next = `${Math.max(0, el.offsetWidth - el.clientWidth)}px`;
  if (el.style.getPropertyValue("--sb-gutter") !== next) {
    el.style.setProperty("--sb-gutter", next);
  }
}

watch(tab, async (next, prev) => {
  if (next === "browse") browseMounted.value = true;
  const el = viewEl.value;
  if (!el) return;
  if (prev === "browse") browseScroll = el.scrollTop;
  // 等 DOM 切换（display 变化）落地再设，否则 scrollTop 还是被夹在 0
  await nextTick();
  el.scrollTop = next === "browse" ? browseScroll : 0;
  measureGutter();
});

function setTab(next: WorkshopTab) {
  tab.value = next;
  try {
    localStorage.setItem("l4d2.workshopTab", next);
  } catch {
    // 写不进去不影响使用
  }
}

/**
 * 浏览页点了卡片：先切到解析页，再按 id 解析。
 *
 * 只调 `resolve()` 不切 tab 的话，请求已经在跑、界面却还停在列表上，用户会以为
 * 点了没反应——而且解析要 2~5 秒，切过去至少能看到「正在解析」。
 */
function openFromBrowse(id: string, isCollection = false) {
  setTab("resolve");
  // 合集必须走 /workshop/filedetails：后端靠这个路径判 LinkKind 才展开子项列表，
  // 拼成 /sharedfiles 会当成单件解析，页面上看不到「下载选中」那一列。
  const path = isCollection ? "workshop" : "sharedfiles";
  void resolve(`https://steamcommunity.com/${path}/filedetails/?id=${id}`);
}

/* ---------------- 解析历史：后退 / 前进（全部走缓存，不发请求） ---------------- */

/**
 * 解析一次要串好几个跨境请求（2~5 秒），所以「看完点返回」必须落在本地：
 * 每次解析成功就把当时的界面快照压栈，后退/前进只把快照放回去。
 */
interface ParsedView {
  key: string;
  /** 菜单里显示的名字 */
  title: string;
  /** 解析完成的时间，用来算「x 分钟前」 */
  at: number;
  item: WorkshopItem | null;
  collection: WorkshopCollection | null;
  /** 合集里勾了哪些：回来时保持原样，别让用户重选一遍 */
  picked: string[];
}

const views = ref<ParsedView[]>([]);
const cursor = ref(-1);
const canBack = computed(() => cursor.value > 0);
const canForward = computed(() => cursor.value >= 0 && cursor.value < views.value.length - 1);

/** 菜单里的记录：最新的排最上面，带各自在栈里的下标（点它直接跳过去） */
const sessionRecords = computed(() =>
  views.value.map((view, index) => ({ ...view, index })).reverse(),
);
const menuOpen = ref(false);

function snapshotView(): ParsedView | null {
  if (item.value) {
    return {
      key: `item:${item.value.id}`,
      title: item.value.title,
      at: Date.now(),
      item: item.value,
      collection: null,
      picked: [],
    };
  }
  if (collection.value) {
    return {
      key: `collection:${collection.value.id}`,
      title: collection.value.title,
      at: Date.now(),
      item: null,
      collection: collection.value,
      picked: [...picked.value],
    };
  }
  return null;
}

/** 解析成功记一笔：从当前位置往前截断（新的分支会丢掉原来的「前进」） */
function rememberView() {
  const snap = snapshotView();
  if (!snap) return;
  const kept = views.value.slice(0, cursor.value + 1);
  const last = kept[kept.length - 1];
  // 连着解析同一条（比如重复点链接）只刷新快照，不在历史里多出一格
  if (last?.key === snap.key) kept[kept.length - 1] = snap;
  else kept.push(snap);
  while (kept.length > 50) kept.shift();
  views.value = kept;
  cursor.value = kept.length - 1;
}

/**
 * 解析结果之间切换时给卡片一次进场动画用的计数 / 方向。
 *
 * 用 key 让结果卡片重建一次：CSS 动画只在元素挂载时跑，单纯改 item/collection
 * 不会重播。方向按历史游标走——后退从左边进，前进从右边进，跟侧键的语义一致。
 */
const swapSeq = ref(0);
const swapDir = ref<-1 | 0 | 1>(0);

function showView(snap: ParsedView, dir: -1 | 0 | 1 = 0) {
  swapDir.value = dir;
  swapSeq.value += 1;
  item.value = snap.item;
  collection.value = snap.collection;
  picked.value = [...snap.picked];
  brokenCovers.value = [];
  lightbox.value = null;
  coverOpen.value = false;
  error.value = null;
  menuOpen.value = false;
  input.value = snap.item
    ? `https://steamcommunity.com/sharedfiles/filedetails/?id=${snap.item.id}`
    : `https://steamcommunity.com/workshop/filedetails/?id=${snap.collection?.id ?? ""}`;
  // 胶囊里的「已有 xxx.vpk」之类是解析那一刻的库状态，回来时不重新扫；
  // 想拿最新的直接点一次「解析」。
}

function goBack() {
  if (!canBack.value) return;
  cursor.value -= 1;
  showView(views.value[cursor.value], -1);
}

function goForward() {
  if (!canForward.value) return;
  cursor.value += 1;
  showView(views.value[cursor.value], 1);
}

/** 从菜单直接跳到某一条（同样走缓存） */
function jumpTo(record: ParsedView & { index: number }) {
  const dir: -1 | 0 | 1 = record.index === cursor.value ? 0 : record.index < cursor.value ? -1 : 1;
  cursor.value = record.index;
  showView(views.value[record.index], dir);
}

/** 菜单开着时点外面 / 按 Esc 收起来，别挡着下面的内容 */
function onDocMouseDown(event: MouseEvent) {
  if (!menuOpen.value) return;
  const el = event.target as HTMLElement | null;
  if (el?.closest(".hist-nav")) return;
  menuOpen.value = false;
}

function onDocKeydown(event: KeyboardEvent) {
  if (event.key === "Escape" && menuOpen.value) menuOpen.value = false;
}

/**
 * 鼠标侧键（后退/前进）走这里的解析历史：按一下等价于点标题栏那两个箭头，
 * 在上一条 / 下一条解析结果之间切，走缓存不重新请求。
 * 会话里没解析过第二条时 canBack / canForward 为 false，侧键就什么都不做。
 */
defineExpose({ goBack, goForward, canBack, canForward });

onMounted(() => {
  document.addEventListener("mousedown", onDocMouseDown);
  document.addEventListener("keydown", onDocKeydown);
  // 星标状态、收藏弹窗都要这份数据；内部只读一次盘，重复调用无副作用
  void favorites.load();
  if (viewEl.value) {
    viewGutterRO = new ResizeObserver(measureGutter);
    viewGutterRO.observe(viewEl.value);
  }
  measureGutter();
});
onUnmounted(() => {
  document.removeEventListener("mousedown", onDocMouseDown);
  document.removeEventListener("keydown", onDocKeydown);
  viewGutterRO?.disconnect();
  viewGutterRO = null;
});

/** 简介里的工坊链接：就地解析，不用去浏览器 */
function openWorkshopLink(url: string) {
  void resolve(url);
}

/**
 * 作者展示文案：昵称要另外访问 steamcommunity.com 才能拿到，
 * 那条链路在国内常不通。拿不到时至少把 SteamID 亮出来（可定位到人），
 * 不要笼统地写「未知」——那等于什么都没说。
 */
function authorLabel(w: WorkshopItem): string {
  if (w.authorName) return w.authorName;
  if (w.authorSteamId) return `SteamID …${w.authorSteamId.slice(-6)}`;
  return "未知作者";
}

function authorHint(w: WorkshopItem): string {
  if (w.authorName) return `SteamID ${w.authorSteamId}`;
  if (w.authorSteamId) {
    return `昵称未取到（需要能访问 steamcommunity.com，可在「设置 → 网络设置」配置代理或开启 Steam 浏览加速）。SteamID：${w.authorSteamId}`;
  }
  return "Steam 没有返回作者信息";
}

// 库是异步加载的，首次进这个页面时 activeId 还是 null，
// 所以在库列表到位后把目标库补上（同时兜底处理库被移除的情况）。
//
// 只在**自建库**里挑：游戏目录不是工作库，下载落到 addons 会让「原版」和
// 「下载的」彻底混在一起（后端 quick_add 也会拒）。一个自建库都没有时留空，
// 由模板把按钮换成「先建 MOD 库」。
//
// 注意 `activeId` 可能是游戏库（`left4dead2/addons`）——它不在 `modLibraries` 里，
// 不能直接拿来当下载目标，否则会「明明有自建库却一直提示先建库」。
watch(
  () => [modLibraries.value.length, activeId.value] as const,
  () => {
    const ids = modLibraries.value.map((l) => l.id);
    if (targetLib.value && ids.includes(targetLib.value)) return;
    const active = activeId.value;
    targetLib.value = active && ids.includes(active) ? active : (ids[0] ?? null);
  },
  { immediate: true },
);

const targetLibrary = computed(
  () => modLibraries.value.find((l) => l.id === targetLib.value) ?? null,
);

const ACTIVE = ["queued", "resolving", "downloading", "copying"];

/**
 * 这条任务还算不算「当前物品的状态」。
 *
 * 修复前没有自建库时下载会落到游戏 addons，那批任务在队列记录里永远停在
 * `done`、`libraryName` 写着「Left 4 Dead 2」。目标库现在既不是 MOD 库、
 * 多半也被删了，再把它读成「已写入……」只会让人以为又写进游戏目录一次，
 * 所以目标库不在自建库列表里的 `done` 任务在工坊页一律当作没有。
 *
 * 同理，下完之后用户在 MOD 库里把 MOD 删了，记录还是 `done`，但文件已经不在
 * （后端按磁盘算出的 `filesPresent`）。这种记录只能算历史，不能再当「现在在库里」。
 */
function isLiveTask(t: DownloadTask): boolean {
  if (t.status !== "done") return true;
  if (!modLibraries.value.some((l) => l.id === t.libraryId)) return false;
  return t.filesPresent !== false;
}

/**
 * 「连同依赖一起下载」默认勾上。
 *
 * 必需物品是工具包 / 前置材质，少一件装上去就是黑紫格子或报错；
 * 默认勾选让小白的路径也能走通，不想多下的自己取消。
 */
const withDeps = ref(true);

/** 当前物品在下载队列里的那条任务 */
const task = computed(() => {
  const found = tasks.value.find((t) => t.workshopId === item.value?.id) ?? null;
  return found && isLiveTask(found) ? found : null;
});
const isActive = computed(() => !!task.value && ACTIVE.includes(task.value.status));

/**
 * 下下来的不是 vpk（zip / 7z 工具包）。
 *
 * MOD 列表只认 vpk，这种包要用户自己解压到 addons 才有用。所以完成状态
 * 不能跟普通 MOD 一样直接收起来——得把「需手动解压」留在界面上。
 */
const needsUnzip = computed(() => {
  const t = task.value;
  if (!t || t.status !== "done") return false;
  return t.files.some((file) => !/\.vpk$/i.test(file));
});

/**
 * 还显示下载状态块吗。
 *
 * 下完 vpk 之后上面那条绿色的「库「X」里已有 xxx.vpk」已经说明了一切，
 * 再挂着一条 100% 的「已完成」只是重复占地方，所以完成后就收起来。
 */
const showQueue = computed(() => {
  const t = task.value;
  if (!t) return false;
  return !(t.status === "done" && !needsUnzip.value);
});

const statusLabel = computed(() => {
  const t = task.value;
  if (!t) return "";
  switch (t.status) {
    case "queued":
      return "排队中";
    case "resolving":
      return "解析直链…";
    case "downloading":
      return "下载中";
    case "copying":
      return "写入库目录…";
    // 字节下完后算 sha1 / 比对指纹的阶段。之前漏了这一档，落到最后兜底被
    // 显示成「已取消」，看着就像下完就自己取消了
    case "verifying":
      return "校验文件…";
    case "grouping":
      return "准备下载…";
    case "paused":
      return "已暂停";
    case "done":
      return "已完成";
    case "error":
      return "下载失败";
    case "canceled":
      // 重启时没下完的也会标成 canceled，但消息里写明是「中断」，别一律叫「已取消」
      // （用户没点过取消，看到「已取消」会以为是自己误触或程序抽风）
      return t.message.includes("中断") ? "已中断" : "已取消";
    default:
      return "已取消";
  }
});
const percent = computed(() => {
  const t = task.value;
  if (!t) return null;
  if (t.status === "done") return 100;
  return t.percent > 0 ? Math.min(100, t.percent) : null;
});
const speedText = computed(() => {
  const speed = task.value?.speed ?? 0;
  return speed > 0 ? `${formatBytes(speed)}/s` : "";
});

/**
 * 「库里已有」那条提示。
 *
 * `localState` 是解析那一刻的快照；下载记录说文件已经不在库里时它已经过期，
 * 继续显示会让人以为刚删掉的 MOD 还在。
 */
const localNote = computed(() => {
  const it = item.value;
  if (!it?.localState) return "";
  const t = tasks.value.find((x) => x.workshopId === it.id);
  if (t?.status === "done" && t.filesPresent === false) return "";
  return it.localState;
});

/** 单个物品右栏的标签分组：和合集同一套逻辑，网页分组优先、接口扁平标签兜底 */
const itemTagGroups = computed(() => {
  const it = item.value;
  if (!it) return [];
  if (it.tagGroups.length) {
    return it.tagGroups.map((g) => ({
      label: translateTagGroup(g.label, tagLang.value),
      tags: translateTags(g.tags, tagLang.value),
    }));
  }
  const flat = translateTags(it.tags, tagLang.value);
  return flat.length ? [{ label: "标签", tags: flat }] : [];
});

/** 物品右栏有没有东西可画（网页没抓到 + 接口也没数据时整块不出现） */
const hasItemStats = computed(() => {
  const it = item.value;
  if (!it) return false;
  return (
    it.rating !== null ||
    it.views > 0 ||
    it.favorited > 0 ||
    it.lifetimeFavorited > 0 ||
    it.timeCreated > 0 ||
    itemTagGroups.value.length > 0
  );
});

/** 访客 / 收藏这类数字动辄六七位，不分组根本数不清 */
function formatCount(n: number | null | undefined): string {
  return (n ?? 0).toLocaleString("zh-CN");
}

/**
 * 合集右栏的标签分组：优先用网页抓到的分组（「内容 / 模式」这层归类接口没有），
 * 抓不到就退回接口的扁平 tags，至少别让这一块空着。
 */
const collectionTagGroups = computed(() => {
  const c = collection.value;
  if (!c) return [];
  if (c.tagGroups.length) {
    return c.tagGroups.map((g) => ({
      label: translateTagGroup(g.label, tagLang.value),
      tags: translateTags(g.tags, tagLang.value),
    }));
  }
  const flat = translateTags(c.tags, tagLang.value);
  return flat.length ? [{ label: "标签", tags: flat }] : [];
});

/** 合集右栏有没有东西可画（网页没抓到 + 接口也没数据时整块不出现） */
const hasCollectionStats = computed(() => {
  const c = collection.value;
  if (!c) return false;
  return (
    c.rating !== null ||
    c.views > 0 ||
    c.favorited > 0 ||
    c.lifetimeFavorited > 0 ||
    c.timeCreated > 0 ||
    collectionTagGroups.value.length > 0
  );
});

/** 合集也照样只用网页中文文案（同一套规则） */
const colTitle = computed(() => {
  const c = collection.value;
  if (!c) return "";
  return c.cnTitle?.trim() || c.title;
});
const colDesc = computed(() => {
  const c = collection.value;
  if (!c) return "";
  return c.cnDescription?.trim() || c.description;
});
const colDescSegs = computed(() => {
  const c = collection.value;
  if (!c) return [];
  if (c.cnDescription?.trim()) return c.cnDescriptionSegments ?? [];
  return c.descriptionSegments ?? [];
});

/** 星级：1–5 的整数，实心星画到 rating，其余画空心 */
function stars(rating: number | null): boolean[] {
  const filled = Math.max(0, Math.min(5, Math.round(rating ?? 0)));
  return Array.from({ length: 5 }, (_, i) => i < filled);
}

/* ---------------- 截图 ---------------- */

/** 一张图 + 它是不是封面（封面通常是正方形，取图尺寸和截图不一样） */
interface Shot {
  url: string;
  cover: boolean;
}

/**
 * 截图带：**封面排第一**（接口/网页给的那张），后面接网页抓到的轮播截图。
 * 封面经常比第一张截图更能说明这个 MOD 是什么，排在后面反而没人看见。
 */
const slides = computed<Shot[]>(() => {
  const it = item.value;
  if (!it) return [];
  const out: Shot[] = [];
  if (it.previewUrl) out.push({ url: it.previewUrl, cover: true });
  for (const s of it.screenshots) {
    if (!out.some((o) => o.url === s)) out.push({ url: s, cover: false });
  }
  return out;
});
const brokenShots = ref<string[]>([]);

function markShotBroken(url: string) {
  if (!brokenShots.value.includes(url)) brokenShots.value.push(url);
}

/**
 * 后端存的是去掉查询串的原始地址，同一张图有 5000px / 637×358 / 116×65 三种写法，
 * 只差 `?imw=&imh=`，所以按显示尺寸现拼，省得存三份。
 * 封面的地址自带查询串（`?imw=512&imh=512…`），先切掉再拼，否则会拼出两个 `?`。
 */
function shotUrl(url: string, w: number, h: number): string {
  if (!url.includes("steamusercontent.com")) return url;
  const base = url.split("?")[0];
  return `${base}?imw=${w}&imh=${h}&ima=fit&impolicy=Letterbox&letterbox=false`;
}

/**
 * 缩略图统一按**正方形框**取：`ima=fit` 会把原图等比缩进这个框，
 * 再配 `letterbox=false` 把补边裁掉，拿到的就是「保持原比例的小图」
 * （实测 1580×910 的截图取 160×160 → 160×92，比例一模一样）。
 *
 * 以前按 160×90 取，是想让接口直接给一张铺满 16:9 的图；结果非 16:9 的截图
 * 会被拉成 16:9，再塞进同样 16:9 的缩略图格子，变形就这么带到了界面上。
 */
function thumbUrl(s: Shot): string {
  return shotUrl(s.url, 320, 320);
}

/** 点开大图也走正方形框：宽高都写死会重新把图拉变形，1280 在高分屏上明显发软 */
function bigUrl(s: Shot): string {
  return shotUrl(s.url, 1920, 1920);
}

/** 大图预览的当前下标；null 表示没打开。原来这里摆一张 16:9 大图，太占地方 */
const lightbox = ref<number | null>(null);
/** 合集封面点开看大图（132px 的方框里 cover 会裁掉两边） */
const coverOpen = ref(false);
const bigShots = computed(() => slides.value.map(bigUrl));

/**
 * 截图带默认展开，但一屏十几张确实挤——收起状态记在本地，
 * 下次解析别的物品还是同一个偏好，不用每次都手动收。
 */
const SHOTS_KEY = "l4d2.workshop.shotsCollapsed";
const shotsCollapsed = ref(readShotsCollapsed());

function readShotsCollapsed(): boolean {
  try {
    return localStorage.getItem(SHOTS_KEY) === "1";
  } catch {
    return false;
  }
}

function toggleShots() {
  shotsCollapsed.value = !shotsCollapsed.value;
  try {
    localStorage.setItem(SHOTS_KEY, shotsCollapsed.value ? "1" : "0");
  } catch {
    /* 隐私模式写不进去就算了，本次会话内仍然生效 */
  }
}

watch(slides, () => {
  brokenShots.value = [];
  lightbox.value = null;
});

/* ---------------- 文案来源 ---------------- */

/**
 * 标题和简介只用**工坊网页「简体中文」页面上那一份**：
 * 接口给的是作者原文（多半是英文），网页版才是中文用户真正在工坊页看到的内容。
 * 网页没抓到（代理不通 / 结构变了）才退回接口文本，不能让这块空着。
 */
const cnTitle = computed(() => item.value?.cnTitle?.trim() ?? "");
const cnDesc = computed(() => item.value?.cnDescription?.trim() ?? "");
const displayTitle = computed(() => cnTitle.value || item.value?.title || "");

/* ---------------- 收藏 ---------------- */

/** 当前这条解析结果是不是已经收藏了（星标点亮） */
const itemFavorite = computed(() => (item.value ? favorites.has(item.value.id) : false));

/**
 * 收藏 / 取消收藏当前这条。
 *
 * 解析页拿到的字段比浏览列表全（带 tags / subscriptions / timeUpdated），
 * 所以存下来的快照比从列表里收的更新——两边都点过时，以后点的这份为准。
 */
async function toggleItemFavorite() {
  const it = item.value;
  if (!it) return;
  const now = await favorites.toggle(it);
  toast.success(now ? "已收藏，右上角「收藏」里找得回来" : "已取消收藏");
}

/** 合集详情页的星标：合集也能收藏，回头从收藏弹窗一次点进去 */
const collectionFavorite = computed(() => (collection.value ? favorites.has(collection.value.id) : false));

async function toggleCollectionFavorite() {
  const col = collection.value;
  if (!col) return;
  // 合集没有「下载体积」这个概念，fileSize / subscriptions 留空即可
  const now = await favorites.toggle({ ...col, isCollection: true });
  toast.success(now ? "合集已收藏" : "已取消收藏");
}
const displayDesc = computed(() => {
  if (cnDesc.value) return cnDesc.value;
  return item.value?.description || "作者没有填写简介。";
});
/** 简介里的链接：跟着当前显示的那份分段走 */
const displayDescSegs = computed(() => {
  const it = item.value;
  if (!it) return [];
  if (cnDesc.value) return it.cnDescriptionSegments ?? [];
  return it.descriptionSegments ?? [];
});

/**
 * 接口给的 BBCode 原文。后端的 `description` 为了搜索/截断已经拍平了，
 * 但完整字段 `raw` 里的 `description` 还是作者写的那份，带 `[h1]` `[b]` `[color]`。
 * 有原文就按它渲染，样式才和网页端一致；没有（老数据 / 合集）退回纯文本分段。
 */
/** 中日韩汉字占比：用来判断一份简介「是不是中文写的」 */
const cjkRatio = (s: string) => {
  const t = s.replace(/\s+/g, "");
  if (!t) return 0;
  const m = t.match(/[\u3400-\u4dbf\u4e00-\u9fff]/g);
  return (m ? m.length : 0) / t.length;
};

const itemBbcode = computed(() => {
  const desc = (item.value?.raw as { description?: unknown } | undefined)?.description;
  if (typeof desc !== "string" || !desc.trim()) return "";
  // 接口原文和网页版是同一份内容时走 BBCode，保留 `[h1]` `[b]` 的排版。
  // 但作者在工坊页另填了一份中文简介时，接口只会给英文原文 ——
  // 那份中文在 cnDescription 里，若还渲染 BBCode 就把它整个盖掉了。
  // 判据不看字符串相等（BBCode 被剥过、空白也不同），只看语言：
  // 网页版中文占多数、原文几乎没中文 → 认为这是两套文案，让位给中文分段。
  if (cnDesc.value && cjkRatio(cnDesc.value) > 0.4 && cjkRatio(desc) < 0.2) return "";
  return desc.trim();
});

/* ---------------- 解析进度 ---------------- */

/**
 * 解析一次要串好几个跨境请求（接口 → 作者 → 网页），全在后台跑，
 * 界面上不给反馈就会被当成卡住。后端每进一段就发一条 `workshop://progress`。
 */
const progressText = ref("");
let unlistenProgress: UnlistenFn | null = null;
void listen<string>("workshop://progress", (event) => {
  progressText.value = event.payload;
})
  .then((fn) => {
    unlistenProgress = fn;
  })
  .catch(() => {
    /* 浏览器预览模式没有 Tauri 事件，忽略 */
  });
onUnmounted(() => {
  unlistenProgress?.();
});

/** 从「所属合集」直接跳过去解析，不用用户再复制一遍链接 */
/** 合集子项 -> 单独解析那一件的工坊页（顶栏 ← 能回到合集） */
function openChild(id: string) {
  void resolve(`https://steamcommunity.com/sharedfiles/filedetails/?id=${id}`);
}

function openCollection(id: string) {
  void resolve(`https://steamcommunity.com/workshop/filedetails/?id=${id}`);
}

/** 「必需物品」点一下：当成普通物品链接解析，详情页会切到那一件 */
function openRequired(id: string) {
  void resolve(`https://steamcommunity.com/sharedfiles/filedetails/?id=${id}`);
}


async function resolve(text?: string) {
  const value = (text ?? input.value).trim();
  if (!value || loading.value) return;
  input.value = value;
  loading.value = true;
  error.value = null;
  progressText.value = "正在解析链接…";
  item.value = null;
  collection.value = null;
  picked.value = [];
  brokenCovers.value = [];
  lightbox.value = null;
  try {
    // 带上「下载到」那本库：后端据此判断子项在不在**目标库**里，决定标不标「已在库中」
    const found = await api.workshopResolve(value, targetLib.value ?? activeId.value);
    if (found.kind === "collection") {
      collection.value = found;
      // 默认勾上新东西：库里已有的不必再下一遍（行尾仍会写明「已有 xxx.vpk」）
      picked.value = found.items.filter((it) => !it.localState).map((it) => it.id);
    } else {
      item.value = found;
    }
    if (!targetLib.value) targetLib.value = activeId.value;
    rememberView();
  } catch (err) {
    error.value = toMessage(err);
  } finally {
    loading.value = false;
    progressText.value = "";
  }
}

/**
 * 有库就返回它的 id；没有就弹建库引导并返回 null。
 *
 * 只弹一句 toast 用户不知道该去哪儿建，所以顺手把「新建 MOD 库」对话框打开。
 * 真正的拦截在后端 `quick_add`，这里是让入口干脆不出现「下到游戏目录」这个选项。
 */
function requireLibrary(): string | null {
  if (targetLib.value) return targetLib.value;
  toast.error("下载需要一个 MOD 库，游戏目录不能当库用");
  emit("create-library");
  return null;
}

/** 加入下载队列：真正的下载在后台队列里跑，这里只管入队和跳转 */
async function enqueue() {
  const target = item.value;
  if (!target || isActive.value || starting.value) return;
  const libraryId = requireLibrary();
  if (!libraryId) return;
  const added = await add({
    workshopId: target.id,
    libraryId,
    title: target.title,
    thumb: target.previewUrl,
    // 详情页刚解析过直链，直接带进队列：下载时不必再问一次接口
    directUrl: target.fileUrl,
  });
  if (!added) return;

  // 必需物品一起入队：少一件前置，装上去就是黑紫格子 / 直接报错
  const deps = withDeps.value ? (target.requiredItems ?? []) : [];
  let depAdded = 0;
  for (const dep of deps) {
    const already = tasks.value.some((t) => t.workshopId === dep.id && isLiveTask(t));
    if (already) continue;
    if (await add({ workshopId: dep.id, libraryId, title: dep.title, thumb: dep.previewUrl })) {
      depAdded += 1;
    }
  }
  if (depAdded) toast.success(`已连同 ${depAdded} 个依赖一起加入下载队列`);

  // 详情页里的「已在库中」提示刷新一下（下载完成后列表也会自己刷）
  setTimeout(() => void refresh(targetLib.value ?? undefined), 1200);
}

/* ---------------- 合集 ---------------- */

const collectionSize = computed(() =>
  (collection.value?.items ?? []).reduce((sum, it) => sum + it.fileSize, 0),
);

const pickedItems = computed(() =>
  (collection.value?.items ?? []).filter((it) => picked.value.includes(it.id)),
);

/** 合集里某一项当前在队列 / 库里的状态；长句放进 title，行里只留短标签 */
function itemState(it: WorkshopItem): { text: string; hint: string } {
  const found = tasks.value.find((x) => x.workshopId === it.id);
  const t = found && isLiveTask(found) ? found : null;
  if (t) {
    // 和「解析时就发现文件在库里」用同一套文案：用户关心的是现在库里有没有，
    // 至于是这一趟下的、还是之前就有的，提示里再说
    if (t.status === "done") return { text: "已在库中", hint: `已写入「${t.libraryName}」` };
    if (ACTIVE.includes(t.status)) return { text: "队列中", hint: "在「下载」页里排队" };
    if (t.status === "error") return { text: "上次失败", hint: t.error ?? "下载失败" };
  }
  // 记录说下完过、文件却已经不在库里（刚在 MOD 库里删掉）：解析那一刻抓到的
  // `localState` 已经过期，别拿它再说一遍「已在库中」
  if (found?.status === "done" && found.filesPresent === false) return { text: "", hint: "" };
  // 游戏缓存（Steam 订阅目录）不是「库」：文件在那儿不等于已经下进目标库，
  // 所以这两种情况分开说，别让人以为自己的库里已经有了
  if (it.localState) {
    const cached = it.localState.startsWith("游戏缓存");
    return { text: cached ? "游戏缓存已有" : "已在库中", hint: it.localState };
  }
  return { text: "", hint: "" };
}

function toggleAll() {
  const all = collection.value?.items ?? [];
  picked.value = picked.value.length === all.length ? [] : all.map((it) => it.id);
}

/** 合集入队：逐条调 download_add，最后只弹一条汇总——十几条 toast 会糊满屏幕 */
async function enqueueCollection() {
  const targets = pickedItems.value;
  if (!targets.length || bulkAdding.value) return;
  const libraryId = requireLibrary();
  if (!libraryId) return;
  bulkAdding.value = true;
  let ok = 0;
  let dup = 0;
  let failed = 0;
  try {
    for (const it of targets) {
      const res = await add(
        { workshopId: it.id, libraryId, title: it.title, thumb: it.previewUrl },
        { silent: true },
      );
      if (!res) failed += 1;
      else if (res.created) ok += 1;
      else dup += 1;
    }
  } finally {
    bulkAdding.value = false;
  }
  const notes = [
    ok ? `已加入 ${ok} 个下载任务` : "",
    dup ? `${dup} 个已在队列中` : "",
    failed ? `${failed} 个失败` : "",
  ].filter(Boolean);
  if (ok || dup) {
    toast.success(notes.join("，"));
    setTimeout(() => void refresh(targetLib.value ?? undefined), 1200);
  } else {
    toast.error("一个都没加入，具体原因见「下载」页的失败记录");
  }
}

/**
 * 把选中的物拼成一个「合集」整体下载。
 *
 * 和「逐个加入队列」的区别不只是省事：分包地图的几个 Part 拆开单独进队列，
 * 中间一断就只剩半张图；合成一个合集任务后进度是一条、落库后自动建合集，
 * 游戏里那几件才算一个完整 MOD。
 */
async function enqueueAsGroup() {
  const targets = pickedItems.value;
  if (!targets.length || bulkAdding.value) return;
  const libraryId = requireLibrary();
  if (!libraryId) return;
  const name = (collection.value?.cnTitle || collection.value?.title || "工坊合集").trim();
  // 一整包十几条，只在开头拦一次；总量按各条 fileSize 加起来
  const totalBytes = targets.reduce((sum, it) => sum + (it.fileSize ?? 0), 0);
  if (!(await confirmMeteredDownload(name, totalBytes))) return;
  bulkAdding.value = true;
  try {
    const res = await api.downloadGroupAdd({
      libraryId,
      name,
      collectionId: collection.value?.id ?? null,
      cover: collection.value?.previewUrl ?? null,
      items: targets.map((it) => ({
        workshopId: it.id,
        title: it.title,
        thumb: it.previewUrl,
        bytesTotal: it.fileSize,
      })),
    });
    if (res.created) {
      toast.success(`已把「${name}」作为合集加入下载队列（${targets.length} 个文件）`);
    } else {
      toast.info("这个合集已经在下载队列里了");
    }
    setTimeout(() => void refresh(targetLib.value ?? undefined), 1200);
  } catch (err) {
    toast.error(toMessage(err));
  } finally {
    bulkAdding.value = false;
  }
}

/** 用系统默认浏览器打开工坊页面（不是拉起 Steam 客户端——这里给的是网页地址） */
function openInBrowser(id: string) {
  void api
    .openUrl(`https://steamcommunity.com/sharedfiles/filedetails/?id=${id}`)
    .catch((err) => toast.error(toMessage(err)));
}

/**
 * 在 Steam 客户端里打开工坊页面：`steam://url/CommunityFilePage/<id>`。
 *
 * 和「使用浏览器打开」的区别不只是壳子——打开的是客户端里的工坊物品页，
 * 「订阅」按钮和评论区都在，不用再在浏览器里登录一遍账号。
 * Steam 没在跑时协议会先把客户端冷启动起来，窗口十几秒才出来，所以先提示一句，
 * 免得用户以为点了没反应又去点第二次。
 */
function openInSteam(id: string) {
  void api
    .openInSteam(id)
    .then(() => toast.info("已交给 Steam 打开；客户端没在跑时会先启动，稍等"))
    .catch((err) => toast.error(toMessage(err)));
}
</script>

<template>
  <section
    ref="viewEl"
    class="view"
    :class="{ fit: !!collection, 'browse-fit': tab === 'browse' }"
  >
    <header class="head">
      <div>
        <!-- 页签和标题同一行：单独占一行太浪费，而且这页本来就不高 -->
        <div class="title-row">
          <h1>工坊</h1>
          <!-- 顺序：浏览 / 解析。滑块按序号平移，两块等宽 -->
          <div class="tabs">
            <!-- 滑动的白色底块：两个页签等宽，用 translateX 平移，纯合成不重绘 -->
            <span
              class="tab-glider"
              aria-hidden="true"
              :style="{ transform: `translateX(${tabIndex * 100}%)` }"
            />
            <button class="tab" :class="{ on: tab === 'browse' }" @click="setTab('browse')">
              <Icon name="grid" :size="14" />
              浏览工坊
            </button>
            <button class="tab" :class="{ on: tab === 'resolve' }" @click="setTab('resolve')">
              <Icon name="link" :size="14" />
              解析链接
            </button>
          </div>
        </div>
        <p class="sub">
          {{
            tab === "browse"
              ? "搜索、筛选并下载工坊 MOD，点卡片查看详情"
              : "粘贴 Steam 创意工坊链接，解析后加入下载队列"
          }}
        </p>
      </div>

      <div class="head-actions">
        <!--
          只有一个自建库，所以不再给「下载到」下拉：目标库由 activeId 兜底决定，
          多一个只剩一项的 select 只是占地方。
        -->
        <button v-if="!modLibraries.length" class="btn" @click="emit('create-library')">
          <Icon name="plus" :size="15" />
          新建 MOD 库
        </button>

        <!-- 收藏是跨页面的书签，常驻在这里：翻列表 / 解析时都能一眼看到攒了多少 -->
        <button
          class="btn fav-entry"
          :class="{ on: favOpen }"
          title="打开收藏列表"
          @click="favOpen = true"
        >
          <Icon name="star" :size="15" />
          收藏列表
          <span v-if="favorites.count.value" class="fav-entry-count">
            {{ favorites.count.value }}
          </span>
        </button>
      </div>
    </header>

    <!-- 浏览点卡片 -> 切到解析页看详情；不切的话数据加载了但界面还停在列表，像点了没反应 -->
    <div v-show="tab === 'browse'" class="browse-pane">
      <WorkshopBrowse
        v-if="browseMounted"
        @resolve="openFromBrowse"
        @goto-settings="emit('goto', 'settings', 'steam-key')"
        @create-library="emit('create-library')"
      />
    </div>

    <!-- 收藏是一个独立弹窗（右上角入口），不在页签里：见文件末尾的 FavoritesDialog -->

    <!-- 这里不能写 v-else：上面那个容器是 v-show，而 v-else 只认 v-if / v-else-if，
         写在 v-show 后面会被编译器当成孤立分支，整个模板都解析不出来。 -->
    <template v-if="tab === 'resolve'">
      <!-- 链接输入 -->
      <div class="search card">
      <div class="search-row">
        <div class="hist-nav">
          <button
            class="hist-btn"
            :class="{ on: menuOpen }"
            title="本次会话的解析记录"
            @click.stop="menuOpen = !menuOpen"
          >
            <Icon name="menu" :size="16" />
          </button>
          <button
            class="hist-btn"
            :disabled="!canBack"
            title="上一个解析结果（走缓存，不重新解析）"
            @click="goBack"
          >
            <Icon name="chevronLeft" :size="16" />
          </button>
          <button
            class="hist-btn"
            :disabled="!canForward"
            title="下一个解析结果（走缓存，不重新解析）"
            @click="goForward"
          >
            <Icon name="chevronRight" :size="16" />
          </button>

          <!-- 本次会话解析过的都给出来：最新在最上面，点一下直接切过去 -->
          <div v-if="menuOpen" class="hist-menu" @click.stop>
            <div v-if="!sessionRecords.length" class="hist-empty">这次还没解析过任何条目</div>
            <button
              v-for="record in sessionRecords"
              :key="record.index"
              class="hist-row"
              :class="{ current: record.index === cursor }"
              :title="record.title"
              @click="jumpTo(record)"
            >
              <span class="hist-time">{{ formatRelative(record.at) }}</span>
              <span class="hist-name">{{ record.title }}</span>
            </button>
          </div>
        </div>
        <span class="search-icon"><Icon name="search" :size="16" /></span>
        <input
          v-model="input"
          class="search-input"
          type="text"
          placeholder="粘贴工坊链接，或直接输入物品 id"
          spellcheck="false"
          @keyup.enter="resolve()"
        />
        <button class="btn btn-primary btn-sm" :disabled="loading || !input.trim()" @click="resolve()">
          <Icon :name="loading ? 'refresh' : 'search'" :size="14" :class="{ spin: loading }" />
          {{ loading ? "解析中…" : "解析" }}
        </button>
      </div>
      <!-- 只在「自己点的这次解析」进行中才显示：深链（网页上点「下载合集」）也在后台
           走同一套进度事件，但那不是用户在这页发起的事，结束后也没人来清，
           留着这行字就会被当成页面卡住 -->
      <div v-if="loading && progressText" class="progress-hint">
        <Icon name="refresh" :size="12" class="spin" />{{ progressText }}
      </div>
    </div>

    <div v-if="error" class="alert error">
      <Icon name="alert" :size="15" />
      <span class="alert-text">{{ error }}</span>
      <button class="link" @click="emit('goto', 'settings', 'proxy')">配置代理</button>
    </div>

    <!-- 截图单独一张卡片：以前贴在物品卡片顶部，圆角被父级 overflow 切掉、和正文糊在一起 -->
    <section
      v-if="slides.length"
      :key="`gallery:${swapSeq}`"
      class="gallery card"
      :class="{ collapsed: shotsCollapsed, 'hist-swap': swapSeq > 0 }"
      :style="{ '--hist-dir': swapDir }"
    >
      <div class="gal-head">
        <span class="gal-title"><Icon name="gallery" :size="12" />截图 {{ slides.length }} 张</span>
        <span v-if="!shotsCollapsed" class="faint">点开看大图，← → 切换</span>
        <button
          class="gal-toggle"
          :title="shotsCollapsed ? '展开截图' : '收起截图'"
          @click="toggleShots"
        >
          <Icon :name="shotsCollapsed ? 'arrowDown' : 'arrowUp'" :size="12" />
          {{ shotsCollapsed ? "展开" : "收起" }}
        </button>
      </div>
      <div class="gal-wrap" :class="{ open: !shotsCollapsed }">
        <div class="gal-inner">
          <div class="gal-thumbs">
            <button
              v-for="(s, i) in slides"
              :key="s.url"
              class="gal-thumb"
              :title="`${s.cover ? '封面' : `第 ${i + 1} 张`} · 点开看大图`"
              @click="lightbox = i"
            >
              <img
                v-if="!brokenShots.includes(s.url)"
                :src="thumbUrl(s)"
                alt=""
                @error="markShotBroken(s.url)"
              />
              <Icon v-else name="image" :size="16" />
            </button>
          </div>
        </div>
      </div>
    </section>

    <Transition name="lb">
      <ImageLightbox
        v-if="lightbox !== null"
        :urls="bigShots"
        :index="lightbox"
        :alt="displayTitle"
        @close="lightbox = null"
        @change="lightbox = $event"
      />
    </Transition>

    <!-- 合集封面大图 -->
    <Transition name="lb">
      <ImageLightbox
        v-if="coverOpen && collection?.previewUrl"
        :urls="[collection.previewUrl]"
        :index="0"
        :alt="collection.title"
        @close="coverOpen = false"
      />
    </Transition>

    <!-- 解析结果：封面 + 标题/简介 + 右栏统计，和合集卡片一套版式 -->
    <article
      v-if="item"
      :key="`item:${swapSeq}`"
      class="item card"
      :class="{ 'hist-swap': swapSeq > 0 }"
      :style="{ '--hist-dir': swapDir }"
    >
      <div class="item-top">
        <div class="item-meta">
          <div class="item-head">
            <h2 class="title">{{ displayTitle }}</h2>
            <div class="head-actions">
              <button
                class="id mono copyable"
                type="button"
                :title="`复制物品编号 ${item.id}`"
                @click="copyId(item.id)"
              >
                #{{ item.id }}
              </button>
              <button
                class="head-fav"
                :class="{ on: itemFavorite }"
                type="button"
                :title="itemFavorite ? '取消收藏' : '收藏，之后在右上角「收藏列表」里挑'"
                :aria-label="itemFavorite ? '取消收藏' : '收藏'"
                @click="toggleItemFavorite()"
              >
                <Icon name="star" :size="14" />
              </button>
            </div>
          </div>

          <div class="chips">
            <span class="chip author" :title="authorHint(item)">
              <Icon name="author" :size="11" />{{ authorLabel(item) }}
            </span>
            <span class="chip"><Icon name="vpk" :size="11" />{{ formatBytes(item.fileSize) }}</span>
            <span v-if="item.filename" class="chip mono">{{ item.filename }}</span>
            <span class="chip">{{ formatCount(item.subscriptions) }} 订阅</span>
            <span v-if="item.banned" class="chip danger"><Icon name="alert" :size="11" />已被封禁</span>
          </div>

          <!-- 有 BBCode 原文就画富文本（标题 / 加粗 / 颜色 / 列表都照网页端）；
               没有就退回「文字 + 链接」的平铺版本 -->
          <SteamDesc v-if="itemBbcode" :bbcode="itemBbcode" @workshop="openWorkshopLink" />
          <DescText v-else :segments="displayDescSegs" :text="displayDesc" />
        </div>

        <!-- 右栏：和工坊页右侧一致（评分 / 访客 / 收藏 / 分类 / 时间） -->
        <aside v-if="hasItemStats" class="col-stats">
          <div v-if="item.rating !== null" class="stat-block stat-rating">
            <span class="stars" :title="`${item.rating} / 5 星`">
              <span v-for="(on, i) in stars(item.rating)" :key="i" :class="{ on }">★</span>
            </span>
            <span class="rating-count">
              {{ item.ratingCount !== null ? `${formatCount(item.ratingCount)} 个评价` : "已评级" }}
            </span>
          </div>

          <div
            v-if="item.views || item.favorited || item.lifetimeFavorited"
            class="stat-block"
          >
            <div v-if="item.views" class="stat-row">
              <span class="stat-num">{{ formatCount(item.views) }}</span>
              <span class="stat-label">不重复访客数</span>
            </div>
            <div v-if="item.favorited" class="stat-row">
              <span class="stat-num">{{ formatCount(item.favorited) }}</span>
              <span class="stat-label">当前收藏人数</span>
            </div>
            <div v-if="item.lifetimeFavorited" class="stat-row">
              <span class="stat-num">{{ formatCount(item.lifetimeFavorited) }}</span>
              <span class="stat-label">不重复收藏总计</span>
            </div>
          </div>

          <div v-if="itemTagGroups.length" class="stat-block">
            <div v-for="g in itemTagGroups" :key="g.label" class="stat-tag">
              <span class="stat-tag-label">{{ g.label }}：</span>
              <span class="stat-tag-val">{{ g.tags.join("、") }}</span>
            </div>
          </div>

          <div v-if="item.timeCreated || item.timeUpdated" class="stat-block">
            <div v-if="item.timeCreated" class="stat-row stat-row-date">
              <span class="stat-label">发表于</span>
              <span class="stat-date">{{ formatDate(item.timeCreated) }}</span>
            </div>
            <div v-if="item.timeUpdated" class="stat-row stat-row-date">
              <span class="stat-label">更新日期</span>
              <span class="stat-date">{{ formatDate(item.timeUpdated) }}</span>
            </div>
          </div>

          <p v-if="item.rating === null && !item.tagGroups.length" class="stat-hint">
            评分 / 标签分组 / 中文简介来自工坊网页，部分物品需登录 Steam 才能查看；这里不显示不影响下载与解析
          </p>
        </aside>
      </div>

      <div class="item-rest">
        <!-- 必需物品：作者标了「先有这些才能用」。有些依赖本身不是 VPK（工具包 zip），
             下载完也不会出现在 MOD 列表里，所以这里要显式列出来 -->
        <div v-if="item.requiredItems?.length" class="requires">
          <div class="requires-head">
            <Icon name="alert" :size="13" />
            <span>必需物品 · 先装上这 {{ item.requiredItems.length }} 件</span>
            <label class="requires-toggle" title="下载这个 MOD 时把这几个依赖一起加进队列">
              <input v-model="withDeps" type="checkbox" />
              连同依赖一起下载
            </label>
          </div>
          <div class="require-list">
            <button
              v-for="r in item.requiredItems"
              :key="r.id"
              class="require"
              :title="`在工坊里打开「${r.title}」（#${r.id}）`"
              @click="openRequired(r.id)"
            >
              <img
                v-if="r.previewUrl"
                class="require-thumb"
                :src="r.previewUrl"
                alt=""
                loading="lazy"
              />
              <span class="require-name">{{ r.title }}</span>
              <span class="require-id mono">#{{ r.id }}</span>
              <span class="require-go">打开 ›</span>
            </button>
          </div>
        </div>

        <!-- 所属合集：网页底部「在 N 个合集中」那块，点一下直接解析过去 -->
        <div v-if="item.parentCollections.length" class="parents">
          <div class="parents-head">
            <Icon name="layers" :size="13" />
            <span>这件物品出现在 {{ item.parentCollections.length }} 个合集里</span>
          </div>
          <div class="parent-list">
            <button
              v-for="p in item.parentCollections"
              :key="p.id"
              class="parent"
              :title="`解析合集 #${p.id}`"
              @click="openCollection(p.id)"
            >
              <span class="parent-name">{{ p.title }}</span>
              <span v-if="p.itemCount" class="parent-meta">{{ p.itemCount }} 个物品</span>
              <span v-if="p.rating" class="parent-stars" :title="`${p.rating} / 5 星`">
                {{ "★".repeat(p.rating) }}
              </span>
              <span class="parent-go">打开 ›</span>
            </button>
          </div>
        </div>

        <div v-if="localNote" class="local">
          <Icon name="info" :size="14" />
          <span>{{ localNote }}</span>
        </div>

        <!-- 队列状态：vpk 下完就收起（上面那条「库里已有」已经说明了） -->
        <div v-if="showQueue && task" class="queue-box" :class="task.status">
          <div class="queue-head">
            <span class="queue-phase">
              <Icon
                :name="task.status === 'error' ? 'alert' : task.status === 'done' ? 'check' : 'download'"
                :size="13"
              />
              {{ statusLabel }}
            </span>
            <span class="queue-nums">
              <template v-if="task.bytesTotal">
                {{ formatBytes(task.bytesDone) }} / {{ formatBytes(task.bytesTotal) }}
              </template>
              <template v-if="speedText"> · {{ speedText }}</template>
              <template v-if="percent !== null"> · {{ Math.round(percent) }}%</template>
            </span>
          </div>
          <div class="track" :class="{ indeterminate: percent === null && isActive }">
            <div class="track-fill" :style="percent !== null ? { width: `${percent}%` } : undefined" />
          </div>
          <p v-if="task.error" class="queue-error">{{ task.error }}</p>
          <p
            v-if="
              task.status === 'canceled' &&
              task.message &&
              task.message !== '已取消'
            "
            class="queue-note"
          >
            {{ task.message }}
          </p>
          <p v-if="task.status === 'done'" class="queue-done">
            已写入「{{ task.libraryName }}」{{ task.files.length ? `：${task.files.join("、")}` : "" }}
            <span v-if="needsUnzip" class="queue-hint">
              压缩包 / 工具包，需手动解压到 addons 才能用（MOD 列表只认 vpk）
            </span>
          </p>
        </div>

        <div class="item-actions">
          <!-- 没有自建库时不提供「下载」：目标只能是游戏 addons，那正是要避免的 -->
          <button
            v-if="!targetLibrary"
            class="btn btn-primary btn-sm"
            title="下载需要一个 MOD 库，游戏目录不能当库用"
            @click="emit('create-library')"
          >
            <Icon name="plus" :size="15" />
            先建 MOD 库
          </button>
          <button
            v-else
            class="btn btn-primary btn-sm"
            :disabled="isActive || starting"
            @click="enqueue()"
          >
            <Icon name="download" :size="15" />
            {{ isActive ? "已加入队列…" : starting ? "加入中…" : "下载到库" }}
          </button>
          <button v-if="task" class="btn btn-ghost btn-sm" @click="emit('goto', 'downloads')">
            <Icon name="download" :size="14" /> 打开下载页
          </button>
          <button
            class="btn btn-ghost btn-sm"
            :class="{ 'fav-on': itemFavorite }"
            :title="itemFavorite ? '取消收藏' : '先收藏，之后在右上角「收藏」里挑'"
            @click="toggleItemFavorite()"
          >
            <Icon name="star" :size="14" />
            {{ itemFavorite ? "已收藏" : "收藏" }}
          </button>
          <button
            class="btn btn-ghost btn-sm"
            title="在 Steam 客户端里打开这个工坊页，可以直接订阅"
            @click="openInSteam(item.id)"
          >
            <Icon name="gamepad" :size="14" /> 在 Steam 中打开
          </button>
          <button class="btn btn-ghost btn-sm" @click="openInBrowser(item.id)">
            <Icon name="external" :size="14" /> 使用浏览器打开
          </button>
          <!-- 直链：VPK 可以直接喂下载器，封面能贴进文档 -->
          <button
            class="btn btn-ghost btn-sm"
            :disabled="!item.fileUrl"
            :title="item.fileUrl || '接口没给这个物品的直链（可能要订阅后才拿得到）'"
            @click="copyDirectUrl(item.fileUrl, ' VPK 直链')"
          >
            <Icon name="copy" :size="13" /> 复制 VPK 直链
          </button>
          <button
            class="btn btn-ghost btn-sm"
            :title="item.previewUrl || '没抓到封面时复制工坊页链接'"
            @click="copyCover(item.previewUrl, 'https://steamcommunity.com/sharedfiles/filedetails/?id=' + item.id)"
          >
            <Icon name="copy" :size="13" /> 复制封面直链
          </button>
        </div>
      </div>
    </article>

    <!-- 合集：本身不是文件，列子项、勾选后批量入队 -->
    <article
      v-else-if="collection"
      :key="`collection:${swapSeq}`"
      class="collection card"
      :class="{ 'hist-swap': swapSeq > 0 }"
      :style="{ '--hist-dir': swapDir }"
    >
      <div class="col-head">
        <!-- 132×132 的方框里 object-fit: cover 会裁掉两边，点开看整张 -->
        <button
          class="col-cover-lg"
          :class="{ clickable: !!collection.previewUrl }"
          :style="coverUrl(collection.previewUrl)"
          type="button"
          :title="collection.previewUrl ? '点击看大图' : ''"
          @click="collection.previewUrl && (coverOpen = true)"
        >
          <img
            v-if="collection.previewUrl && !brokenCovers.includes(collection.id)"
            :src="collection.previewUrl"
            :alt="collection.title"
            @error="markBroken(collection.id)"
          />
          <div v-else class="thumb-fallback"><Icon name="layers" :size="30" /></div>
          <span class="badge">合集</span>
        </button>
        <div class="col-meta">
          <div class="item-head">
            <h2 class="title">{{ colTitle }}</h2>
            <div class="head-actions">
              <button
                class="id mono copyable"
                type="button"
                :title="`复制合集编号 ${collection.id}`"
                @click="copyId(collection.id)"
              >
                #{{ collection.id }}
              </button>
              <button
                class="head-fav"
                :class="{ on: collectionFavorite }"
                type="button"
                :title="collectionFavorite ? '取消收藏' : '收藏，之后在右上角「收藏列表」里挑'"
                :aria-label="collectionFavorite ? '取消收藏' : '收藏'"
                @click="toggleCollectionFavorite()"
              >
                <Icon name="star" :size="14" />
              </button>
            </div>
          </div>
          <div class="chips">
            <span class="chip"><Icon name="layers" :size="11" />{{ collection.items.length }} 个物品</span>
            <span v-if="collection.linkedCollections.length" class="chip">
              <Icon name="link" :size="11" />{{ collection.linkedCollections.length }} 个链接合集
            </span>
            <span class="chip"><Icon name="vpk" :size="11" />共 {{ formatBytes(collectionSize) }}</span>
            <span class="chip">目标：{{ targetLibrary?.name ?? "还没有 MOD 库" }}</span>
          </div>
          <DescText v-if="colDesc" :segments="colDescSegs" :text="colDesc" />
        </div>

        <!-- 右栏：和工坊页右侧一致（评分 / 访客 / 收藏 / 分类 / 时间） -->
        <aside v-if="hasCollectionStats" class="col-stats">
          <div v-if="collection.rating !== null" class="stat-block stat-rating">
            <span class="stars" :title="`${collection.rating} / 5 星`">
              <span v-for="(on, i) in stars(collection.rating)" :key="i" :class="{ on }">★</span>
            </span>
            <span class="rating-count">
              {{ collection.ratingCount !== null ? `${formatCount(collection.ratingCount)} 个评价` : "已评级" }}
            </span>
          </div>

          <div
            v-if="collection.views || collection.favorited || collection.lifetimeFavorited"
            class="stat-block"
          >
            <div v-if="collection.views" class="stat-row">
              <span class="stat-num">{{ formatCount(collection.views) }}</span>
              <span class="stat-label">不重复访客数</span>
            </div>
            <div v-if="collection.favorited" class="stat-row">
              <span class="stat-num">{{ formatCount(collection.favorited) }}</span>
              <span class="stat-label">当前收藏人数</span>
            </div>
            <div v-if="collection.lifetimeFavorited" class="stat-row">
              <span class="stat-num">{{ formatCount(collection.lifetimeFavorited) }}</span>
              <span class="stat-label">不重复收藏总计</span>
            </div>
          </div>

          <div v-if="collectionTagGroups.length" class="stat-block">
            <div v-for="g in collectionTagGroups" :key="g.label" class="stat-tag">
              <span class="stat-tag-label">{{ g.label }}：</span>
              <span class="stat-tag-val">{{ g.tags.join("、") }}</span>
            </div>
          </div>

          <div v-if="collection.timeCreated || collection.timeUpdated" class="stat-block">
            <div v-if="collection.timeCreated" class="stat-row stat-row-date">
              <span class="stat-label">发表于</span>
              <span class="stat-date">{{ formatDate(collection.timeCreated) }}</span>
            </div>
            <div v-if="collection.timeUpdated" class="stat-row stat-row-date">
              <span class="stat-label">更新日期</span>
              <span class="stat-date">{{ formatDate(collection.timeUpdated) }}</span>
            </div>
          </div>

          <p
            v-if="collection.rating === null && !collection.tagGroups.length"
            class="stat-hint"
          >
            评分 / 标签分组 / 中文简介来自工坊网页，部分物品需登录 Steam 才能查看；这里不显示不影响下载与解析
          </p>
        </aside>
      </div>

      <!--
        已链接的合集：`children[].filetype = 2`，指向另一个合集。
        和 Steam 合集页一样单独列一块——它们不是本合集的物品，混进下面那张表会变成
        「几百 KB、下下来是封面图」的假物品。点开才去完整解析那个合集。
      -->
      <div v-if="collection.linkedCollections.length" class="col-linked">
        <div class="col-linked-head">
          <span class="col-linked-name">已链接的合集</span>
          <span class="col-linked-count">{{ collection.linkedCollections.length }}</span>
          <span class="col-linked-hint">
            指向另一个合集，不计入上面的 {{ collection.items.length }} 个物品
          </span>
        </div>
        <div class="col-linked-grid">
          <button
            v-for="lc in collection.linkedCollections"
            :key="lc.id"
            class="linked-card"
            type="button"
            :title="`解析合集「${lc.title}」`"
            @click="openCollection(lc.id)"
          >
            <span class="linked-cover" :style="coverUrl(lc.previewUrl)">
              <img
                v-if="lc.previewUrl && !brokenCovers.includes(lc.id)"
                :src="lc.previewUrl"
                :alt="lc.title"
                @error="markBroken(lc.id)"
              />
              <span v-else class="thumb-fallback"><Icon name="layers" :size="18" /></span>
            </span>
            <span class="linked-body">
              <span class="linked-title">{{ lc.title }}</span>
              <span class="linked-meta">
                {{ lc.itemCount === null ? "件数未知" : `包含 ${lc.itemCount} 件物品` }}<template
                  v-if="lc.views"
                >
                  · {{ formatCount(lc.views) }} 访客</template>
              </span>
              <span class="linked-id mono">#{{ lc.id }}</span>
            </span>
            <Icon class="linked-go" name="external" :size="12" />
          </button>
        </div>
      </div>

      <div class="col-list">
        <!-- 空壳合集：内容全在链接合集里（或作者清空了），别留一个没有任何解释的空框 -->
        <div v-if="!collection.items.length" class="col-empty">
          这个合集没有直接包含可下载的物品{{
            collection.linkedCollections.length ? "，内容都在上面的链接合集里" : ""
          }}
        </div>
        <label
          v-for="it in collection.items"
          :key="it.id"
          class="col-row"
          :class="{ picked: picked.includes(it.id) }"
        >
          <input v-model="picked" type="checkbox" :value="it.id" />
          <img
            v-if="it.previewUrl && !brokenCovers.includes(it.id)"
            class="col-cover"
            :src="it.previewUrl"
            :alt="it.title"
            @error="markBroken(it.id)"
          />
          <span v-else class="col-cover fallback"><Icon name="vpk" :size="14" /></span>
          <span class="col-main">
            <span class="col-name">{{ it.title }}</span>
            <span v-if="itemBrief(it)" class="col-desc" :title="itemBrief(it)">
              {{ itemBrief(it) }}
            </span>
          </span>
          <span class="col-state" :title="itemState(it).hint">{{ itemState(it).text }}</span>
          <span class="col-size mono">{{ formatBytes(it.fileSize) }}</span>
          <!-- 合集里一件件看：单独解析它自己的工坊页（←/→ 能回到合集） -->
          <button
            class="col-open icon-btn"
            type="button"
            title="单独解析这一件的工坊页"
            @click.prevent.stop="openChild(it.id)"
          >
            <Icon name="external" :size="13" />
          </button>
        </label>
      </div>

      <div class="col-actions">
        <button
          v-if="!targetLibrary"
          class="btn btn-primary btn-sm"
          title="下载需要一个 MOD 库，游戏目录不能当库用"
          @click="emit('create-library')"
        >
          <Icon name="plus" :size="15" />
          先建 MOD 库
        </button>
        <button
          v-else
          class="btn btn-primary btn-sm"
          :disabled="bulkAdding || !picked.length"
          @click="enqueueCollection()"
        >
          <Icon name="download" :size="15" />
          {{ bulkAdding ? "加入中…" : `下载选中 ${picked.length} 个` }}
        </button>
        <button
          class="btn btn-sm group-add"
          :disabled="bulkAdding || !picked.length || !targetLibrary"
          title="把这几个物品当成一个合集整体下载：立刻只多一条任务，下完自动在库里建合集（分包地图就该这么下）"
          @click="enqueueAsGroup()"
        >
          <Icon name="package" :size="14" />
          作为合集下载
        </button>
        <button class="btn btn-ghost btn-sm" @click="toggleAll()">
          {{ picked.length === collection.items.length ? "取消全选" : "全选" }}
        </button>
        <button
          class="btn btn-ghost btn-sm"
          :class="{ 'fav-on': collectionFavorite }"
          :title="collectionFavorite ? '取消收藏' : '先收藏，之后在「收藏」页挑'"
          @click="toggleCollectionFavorite()"
        >
          <Icon name="star" :size="14" />
          {{ collectionFavorite ? "已收藏" : "收藏" }}
        </button>
        <button
          class="btn btn-ghost btn-sm"
          title="在 Steam 客户端里打开这个合集页，可以直接订阅全部"
          @click="openInSteam(collection.id)"
        >
          <Icon name="gamepad" :size="14" /> 在 Steam 中打开
        </button>
        <!-- 合集本身不是文件，没有 VPK 直链，只有封面 -->
        <button
          class="btn btn-ghost btn-sm"
          :title="collection.previewUrl || '没抓到封面时复制工坊页链接'"
          @click="copyCover(collection.previewUrl, 'https://steamcommunity.com/workshop/filedetails/?id=' + collection.id)"
        >
          <Icon name="copy" :size="13" /> 复制封面直链
        </button>
        <button class="btn btn-ghost btn-sm" @click="openInBrowser(collection.id)">
          <Icon name="external" :size="14" /> 使用浏览器打开
        </button>
      </div>
    </article>

    <!-- 空状态 -->
    <div v-if="!item && !collection && !loading" class="empty">
      <span class="empty-mark"><Icon name="workshop" :size="26" /></span>
      <p>粘贴一个工坊链接开始</p>
      <span class="faint">支持 sharedfiles / workshop / steam:// 以及纯物品 id</span>
    </div>
    </template>

    <!-- 收藏列表：右上角按钮打开，独立弹窗。选一条就切到解析页看详情 -->
    <Transition name="ovl">
      <FavoritesDialog
        v-if="favOpen"
        @close="favOpen = false"
        @resolve="openFromBrowse"
      />
    </Transition>
  </section>
</template>

<style scoped>
.view {
  height: 100%;
  overflow-y: auto;
  padding: 22px 26px 30px;
  /* 外层不预留滚动条槽：工坊页的滚动都在容器里（浏览 .results / 合集 .col-list /
     简介 .bb），全局 `.view` 的 `scrollbar-gutter: stable` 会在右侧白占 10px，
     左右 padding 明明都是 26，看起来右边却宽一截。auto 只在解析结果超过一屏时
     才按需出现滚动条。 */
  scrollbar-gutter: auto;
  /* 纵向弹性：结果卡片能吃掉剩余高度，简介不再被钉死在 240px、下面空一大片 */
  display: flex;
  flex-direction: column;
}

/*
 * 解析页结果超过一屏时按需出现滚动条（不常驻）：把量出来的滚动条宽（--sb-gutter，
 * 见 measureGutter）从右内边距扣掉，内容左右仍对齐 26px；没滚动条时是 26。
 */
.view {
  padding-right: max(0px, calc(26px - var(--sb-gutter, 0px)));
}

/* 合集视图：整页不滚，只有中间那个文件列表自己滚。
   之前卡片按内容撑开、整页跟着长，文件一多标题就被滚出屏幕；现在让卡片吃掉
   剩余高度但允许收缩，列表拿剩下的空间并在框内滚。 */
.view.fit {
  overflow-y: hidden;
}

.view.fit > :not(.collection) {
  flex: 0 0 auto;
}

/* 浏览页签：整页不滚，页头与筛选条固定，只有卡片区（.results）滚 */
.view.browse-fit {
  overflow: hidden;
  /* 分页条贴近窗口底边，别在它下面留一大片空白 */
  padding-bottom: 10px;
}

.view.browse-fit > .browse-pane {
  flex: 1;
  min-height: 0;
  display: flex;
  flex-direction: column;
  overflow: hidden;
}

.view > .head {
  flex-shrink: 0;
}

/* 标题和页签同一行（页签单独占一行太占地方）。窄窗口下换行，不影响对齐 */
.title-row {
  display: flex;
  align-items: center;
  gap: 14px;
  flex-wrap: wrap;
}

/* 页签做成一个凹槽里的分段控件，比两个并排按钮轻一些 */
.tabs {
  position: relative;
  display: flex;
  padding: 3px;
  border-radius: var(--radius-sm);
  border: 1px solid var(--border);
  background: var(--panel-2);
}

/*
 * 白色底块跟着选中项滑过去。
 *
 * 不做成「每个按钮各自换背景」：那样切换是左边瞬间变白、右边瞬间变灰，眼睛跟不上
 * 当前在哪个页签。一块底滑过去，动势就是「选中了那个」。两个页签等宽，
 * 所以位移就是「自身宽度 × 序号」，模板里按序号算 translateX，不用量 DOM。
 *
 * 宽度必须和页签实际宽度一致：`100%` 是撑满 `.tabs` 的内边距盒，
 * 减掉左右各 3px 再除以 2（页签数）。改成三页签时代漏了这一处，
 * 底块比格子窄一截，translateX 越走越偏，就成了「选浏览、底块停在收藏」。
 */
.tab-glider {
  position: absolute;
  top: 3px;
  bottom: 3px;
  left: 3px;
  width: calc((100% - 6px) / 2);
  border-radius: calc(var(--radius-sm) - 2px);
  background: var(--panel);
  box-shadow: 0 1px 3px rgba(20, 24, 33, 0.08);
  /* 只动 transform：纯合成层，不触发布局重算 */
  transition: transform 0.24s cubic-bezier(0.34, 0.16, 0.24, 1);
  pointer-events: none;
}

.tab {
  position: relative;
  z-index: 1;
  flex: 1 1 0;
  display: inline-flex;
  align-items: center;
  justify-content: center;
  gap: 6px;
  height: 30px;
  padding: 0 14px;
  border: none;
  border-radius: calc(var(--radius-sm) - 2px);
  background: transparent;
  color: var(--text-2);
  font-size: 13px;
  white-space: nowrap;
  cursor: pointer;
  transition: color 0.24s;
}

.tab:hover {
  color: var(--text);
}

.tab.on {
  color: var(--accent-text);
  font-weight: 500;
}

/* 浏览页常驻容器（v-show 切换）：切走再切回来不会重新挂载，列表和页码都还在 */
.browse-pane {
  flex: 0 0 auto;
}

/* ---------- 右上角：收藏入口 ---------- */

.head-actions {
  display: flex;
  align-items: center;
  gap: 8px;
  /* 解析页有「下载到」下拉时会占宽，靠右对齐让两块一起贴边 */
  flex-shrink: 0;
}

/*
 * 收藏入口：尺寸完全交给全局 `.btn`（高 34、内边距 14），和 MOD 库页的
 * 「重新扫描」那颗一样大——两个页面右上角按钮高度不一致，切页时会明显跳一下。
 * 这里只补「亮着的时候」和星标颜色，别再自己写 height / padding。
 */
.fav-entry.on {
  border-color: var(--border-strong);
  background: var(--panel-3);
}

/* 星标点亮成琥珀色：和卡片星标、已收藏按钮同一套颜色语义 */
.fav-entry :deep(svg) {
  color: #b8791a;
  fill: #b8791a;
}

.fav-entry-count {
  min-width: 16px;
  height: 16px;
  padding: 0 4px;
  border-radius: 999px;
  display: inline-grid;
  place-items: center;
  font-size: 10.5px;
  font-weight: 600;
  line-height: 1;
  color: #b8791a;
  background: rgba(255, 196, 83, 0.18);
}

/* 已收藏的按钮：星点亮成琥珀色，和浏览页的星标同一套颜色语义 */
.btn.fav-on {
  color: #b8791a;
  background: rgba(255, 196, 83, 0.14);
  border-color: rgba(255, 196, 83, 0.42);
}

.btn.fav-on :deep(svg) {
  fill: currentColor;
}


.head {
  display: flex;
  align-items: flex-start;
  justify-content: space-between;
  gap: 16px;
  /* 和 .sub 的上边距一致，副标题上下留白对称 */
  margin-bottom: 10px;
}

.head h1 {
  font-size: 21px;
  font-weight: 650;
  letter-spacing: 0.4px;
}

.sub {
  /* 上下留白对称：原来只有 margin-top 3px、下方靠 .head 的 16px，上紧下松 */
  margin: 10px 0 0;
  font-size: 12px;
  line-height: 1.4;
  color: var(--text-3);
}

/* ---------- 搜索框 ---------- */

.search {
  padding: 12px 14px;
  margin-bottom: 14px;
  /*
   * 解析记录菜单是浮层，要压在下面的截图卡 / 结果卡上。
   * 只给 .hist-menu 写 z-index 不够保险：它所在的搜索卡是最先出现的兄弟，
   * 后面的卡片一旦自己生成层叠上下文（切换记录时的 parsed-swap 动画就会），
   * 菜单就被压在下面，只剩半行露出来。把整张搜索卡抬起来，菜单跟着一起上来。
   */
  position: relative;
  z-index: 30;
}

.search-row {
  display: flex;
  align-items: center;
  gap: 9px;
}

/* 后退 / 前进：解析结果之间跳，全程走缓存 */
.hist-nav {
  position: relative;
  display: flex;
  align-items: center;
  gap: 2px;
  padding-right: 4px;
  border-right: 1px solid var(--border);
}

.hist-btn.on {
  background: var(--fill);
  color: var(--text);
}

/* 解析记录菜单：贴在按钮下面，标题过长就省略 */
.hist-menu {
  position: absolute;
  top: calc(100% + 8px);
  left: 0;
  z-index: 20;
  width: 268px;
  max-height: 320px;
  overflow-y: auto;
  padding: 5px;
  border-radius: 9px;
  border: 1px solid var(--border);
  background: var(--panel);
  box-shadow: 0 14px 34px rgba(0, 0, 0, 0.28);
}

.hist-empty {
  padding: 10px 10px;
  font-size: 11.5px;
  color: var(--text-3);
}

.hist-row {
  display: flex;
  align-items: baseline;
  gap: 8px;
  width: 100%;
  padding: 6px 9px;
  border: none;
  border-radius: 6px;
  background: transparent;
  color: var(--text-2);
  text-align: left;
  cursor: pointer;
}

.hist-row:hover {
  background: var(--fill);
  color: var(--text);
}

.hist-row.current {
  background: var(--fill);
  color: var(--text);
  font-weight: 600;
}

/* 时间固定宽度，「x 分钟前」和「x 小时前」不会把名字推得左右乱跳 */
.hist-time {
  flex: 0 0 auto;
  min-width: 56px;
  font-size: 11px;
  color: var(--text-3);
  font-variant-numeric: tabular-nums;
}

/* 名字限宽 + 省略号：工坊标题动辄几十个字，不截会把菜单撑爆 */
.hist-name {
  flex: 1 1 auto;
  min-width: 0;
  max-width: 178px;
  overflow: hidden;
  white-space: nowrap;
  text-overflow: ellipsis;
  font-size: 12px;
}

.hist-btn {
  display: grid;
  place-items: center;
  width: 24px;
  height: 24px;
  padding: 0;
  border: none;
  border-radius: 6px;
  background: transparent;
  color: var(--text-2);
  cursor: pointer;
  transition: background 0.15s, color 0.15s;
}

.hist-btn:hover:not(:disabled) {
  background: var(--fill);
  color: var(--text);
}

.hist-btn:disabled {
  color: var(--text-3);
  opacity: 0.45;
  cursor: default;
}

.search-icon {
  color: var(--text-3);
  display: grid;
  place-items: center;
}

.search-input {
  flex: 1;
  min-width: 0;
  height: 32px;
  border: none;
  background: transparent;
  color: var(--text);
  font-size: 13px;
}

.search-input:focus {
  outline: none;
}

.search-input::placeholder {
  color: var(--text-3);
}

/* 解析进度：解析时才出现，让人知道后台在跑而不是卡住 */
.progress-hint {
  display: inline-flex;
  align-items: center;
  gap: 5px;
  margin-top: 8px;
  font-size: 11px;
  color: var(--text-2);
}

.progress-hint .spin {
  color: var(--accent);
}

/* ---------- 结果卡片 ---------- */

.item {
  /* 撑满剩余高度；不写死最小高度——由右侧统计卡和简介内容自己撑出下限，
     内容多时整页滚动，不被裁在卡片里。 */
  flex: 1 0 auto;
  min-height: 0;
  display: flex;
  flex-direction: column;
  overflow: hidden;
  padding: 0;
  margin-bottom: 16px;
}

/*
 * 全局 body 上是 user-select: none（按钮 / 列表拖动不该选中一片文字），
 * 但解析页的标题和简介是正文，用户经常要抄名字、抄指令段；这里显式放开。
 * 富文本 (.bb) 和纯文本 (.desc) 两条渲染路径都要覆盖，单个物品和合集都一样。
 */
.item .title,
.item :deep(.bb),
.item :deep(.desc),
.collection .title,
.collection :deep(.bb),
.collection :deep(.desc) {
  -webkit-user-select: text;
  user-select: text;
  cursor: text;
}

/* 简介正文：高度跟着右栏统计卡走，内容多时在框内滚动。
   卡片高度不随简介增长，窗口矮时整页也不用为长简介拉长。 */
.item :deep(.bb),
.item :deep(.desc) {
  flex: 1 1 auto;
  max-height: none;
  min-height: 0;
  overflow-y: auto;
  overscroll-behavior: contain;
  scrollbar-gutter: stable;
}

/* ---------- 截图缩略图带（独立卡片） ---------- */

.gallery {
  /* 不再嵌在物品卡片里：自己带圆角和边框，跟下面的卡片留出间距 */
  margin-bottom: 12px;
  padding: 10px 14px 12px;
}

/* 收起后只剩标题行，底部别留出多余空白 */
.gallery.collapsed {
  padding-bottom: 10px;
}

.gallery.collapsed .gal-head {
  margin-bottom: 0;
}

.gal-head {
  display: flex;
  align-items: center;
  gap: 8px;
  margin-bottom: 7px;
  font-size: 11px;
}

.gal-title {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  color: var(--text-2);
}

/* 收起按钮靠右：标题和提示在左，操作在右，和卡片里其它 head 一致 */
.gal-toggle {
  margin-left: auto;
  display: inline-flex;
  align-items: center;
  gap: 3px;
  padding: 1px 7px;
  border-radius: 5px;
  border: 1px solid var(--border);
  background: var(--panel);
  color: var(--text-2);
  font-size: 10.5px;
  cursor: pointer;
  transition: border-color 0.15s, color 0.15s;
}

.gal-toggle:hover {
  border-color: var(--accent);
  color: var(--accent-text);
}

/* 展开/收起：折叠用 grid-template-rows 的 0fr → 1fr。
   高度是浏览器实测出来的，比 max-height 猜一个数字靠得住——截图张数一多，
   猜小了会切掉最后一行，猜大了收起时会先停顿一下。 */
.gal-wrap {
  display: grid;
  grid-template-rows: 0fr;
  opacity: 0;
  transition: grid-template-rows 0.26s ease, opacity 0.18s ease;
}

.gal-wrap.open {
  grid-template-rows: 1fr;
  opacity: 1;
}

/* 折叠动画要 overflow hidden：不然内容只是被「压扁」而不裁剪，会溢到卡片外 */
.gal-inner {
  overflow: hidden;
  min-height: 0;
}

.gal-thumbs {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 6px;
}

/* 缩略图统一 16:9 的格子：截图大多是 1580×910 那种，固定格子不会让整条带子高低不齐，
   图片用 cover 裁（裁掉一两像素，不是拉扁——原图比例是对的）。 */
.gal-thumb {
  flex: 0 0 auto;
  position: relative;
  width: 96px;
  height: 54px;
  display: grid;
  place-items: center;
  padding: 0;
  overflow: hidden;
  border-radius: 5px;
  border: 1px solid var(--border);
  background: var(--fill);
  color: var(--text-3);
  cursor: zoom-in;
  transition: border-color 0.15s, transform 0.12s;
}

/* 图片整张塞进格子，比例交给 object-fit：
   截图/封面比例五花八门（1580×910、1080×1080、竖构图都有），用 `cover` 一定会砍掉一块，
   所以统一 `contain`——格子尺寸一致、图整张可见，多出来的地方露出格子底色。
   用绝对定位而不是 `height: 100%`：格子是 `place-items: center` 的网格，
   百分比高度在网格项里会被当成 auto，图片会按自身比例撑出格子再被裁。 */
.gal-thumb img {
  position: absolute;
  inset: 0;
  width: 100%;
  height: 100%;
  object-fit: contain;
  display: block;
}

/* 封面那张不再特殊处理：外框和后面几张一样是 96×54，图同样 contain 整张露出
   （工坊封面多是 512×512 方图，contain 后左右留一点底色）。 */

.gal-thumb:hover {
  border-color: var(--accent);
  transform: translateY(-1px);
}

.gal-thumb:focus-visible {
  outline: 2px solid var(--accent);
  outline-offset: 1px;
}

.thumb-fallback {
  position: absolute;
  inset: 0;
  display: grid;
  place-items: center;
  color: var(--thumb-mark);
  background: linear-gradient(150deg, var(--thumb-bg), var(--panel-3));
}

.badge {
  position: absolute;
  top: 10px;
  left: 10px;
  font-size: 9.5px;
  letter-spacing: 0.9px;
  padding: 2px 7px;
  border-radius: 5px;
  color: var(--img-badge-info-text);
  background: var(--img-badge-info-bg);
  border: 1px solid var(--img-badge-info-border);
  backdrop-filter: blur(6px);
}

/* 上排：文案 + 右栏统计；下排：合集 / 队列 / 操作 */
.item-top {
  display: grid;
  grid-template-columns: minmax(0, 1fr) minmax(186px, 228px);
  /* 行高下限是右栏统计卡（左栏 .item-meta 用 contain:size 不参与 min-content），
     窗口够高时 1fr 让简介吃到剩余高度；窗口矮时回落到统计卡高度，简介在框内滚。 */
  grid-template-rows: minmax(min-content, 1fr);
  gap: 18px;
  align-items: start;
  padding: 16px 20px 0;
  /* 卡片多出来的高度先给上排；上排按内容撑开，不压缩 */
  flex: 1 0 auto;
  min-height: 0;
  overflow: hidden;
}

.item-meta {
  min-width: 0;
  /* 让栅格行高只按右栏统计卡算：左栏不拿长简介参与 min-content，
     自身高度由栅格行给，简介再在自己框里滚。 */
  contain: size;
  /* grid 的 align-items:start 会把它压成内容高，简介就没地方长了 */
  align-self: stretch;
  display: flex;
  flex-direction: column;
  /* 同上：不加就撑成内容高，简介那块永远拿不到「剩余高度」 */
  min-height: 0;
  /* 极端窗口（矮到放不下标题 + 160px 简介）时兜底，宁可在简介里滚，也别糊到别的块上 */
  overflow: hidden;
}

.item-rest {
  padding: 0 20px 18px;
  /* 合集 / 队列 / 按钮这一排不参与抢高度，永远按内容高 */
  flex: 0 0 auto;
}

/* 标题、徽标同理：简介在收缩时不该把它们压扁 */
.item-head,
.chips {
  flex: 0 0 auto;
}

/* 右栏只包住自己的内容：简介撑满或合集简介变长时，别把统计框跟着拉成一条长条。
   高度完全按内容走，不再限高/内部滚动——评分、访客、收藏、分组、日期都要完整可见。 */
.item .col-stats {
  max-height: none;
  overflow: visible;
}

.item-head {
  display: flex;
  align-items: baseline;
  justify-content: space-between;
  gap: 10px;
}

/* 标题右侧：编号 + 收藏星。星标放在标题行，不用滚到卡片底部才找得到 */
.head-actions {
  align-self: center;
  display: inline-flex;
  align-items: center;
  gap: 8px;
  margin-left: auto;
}

.head-fav {
  flex: 0 0 auto;
  width: 26px;
  height: 26px;
  display: grid;
  place-items: center;
  padding: 0;
  border: 1px solid var(--border);
  border-radius: 7px;
  background: var(--fill);
  color: var(--text-2);
  cursor: pointer;
  transition: color 0.15s, background 0.15s, border-color 0.15s;
}

.head-fav:hover {
  color: #b8791a;
  border-color: rgba(255, 196, 83, 0.42);
}

.head-fav.on {
  color: #b8791a;
  background: rgba(255, 196, 83, 0.14);
  border-color: rgba(255, 196, 83, 0.42);
}

.head-fav.on :deep(svg) {
  fill: currentColor;
}

.title {
  font-size: 18px;
  font-weight: 650;
  line-height: 1.35;
  word-break: break-word;
}

.id {
  flex: 0 0 auto;
  font-size: 11px;
  color: var(--text-3);
}

/* 编号可以点：点了复制纯数字（不带 #），方便拿去粘链接或查工坊 */
.id.copyable {
  border: 0;
  background: none;
  padding: 2px 6px;
  margin: -2px -6px;
  border-radius: 6px;
  font-family: inherit;
  cursor: pointer;
  transition: background 0.15s ease, color 0.15s ease;
}
.id.copyable:hover {
  color: var(--accent-text);
  background: var(--fill);
}

.chips {
  display: flex;
  flex-wrap: wrap;
  gap: 6px;
  margin-top: 10px;
}

.chip {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  font-size: 11px;
  color: var(--text-2);
  padding: 2px 7px;
  border-radius: 5px;
  background: var(--fill-soft);
  border: 1px solid var(--border);
}

.chip.author {
  color: var(--text);
  font-weight: 500;
}

.chip.danger {
  color: var(--danger-text);
  background: var(--danger-soft);
  border-color: var(--danger-line);
}

.tags {
  display: flex;
  flex-wrap: wrap;
  gap: 5px;
  margin-top: 8px;
}

.tag {
  font-size: 10.5px;
  color: var(--text-3);
  padding: 1px 6px;
  border-radius: 4px;
  background: var(--fill);
}

.desc {
  margin-top: 12px;
  font-size: 12px;
  line-height: 1.75;
  color: var(--text-2);
  white-space: pre-wrap;
  max-height: 190px;
  overflow-y: auto;
}

.local {
  display: flex;
  align-items: flex-start;
  gap: 7px;
  margin-top: 11px;
  padding: 8px 10px;
  border-radius: 8px;
  background: var(--ok-soft);
  border: 1px solid var(--ok-line);
  color: var(--ok-text);
  font-size: 11.5px;
  line-height: 1.5;
}

/* ---------- 所属合集 / 全部字段 ---------- */

/* 必需物品：用提醒色边框，和下面「所属合集」区分开（那块是补充信息，这块缺了会出问题） */
.requires {
  margin-top: 14px;
  padding: 10px 12px;
  border-radius: 10px;
  border: 1px solid var(--warn-line);
  background: var(--warn-soft);
}

.requires-head {
  display: flex;
  align-items: center;
  gap: 6px;
  margin-bottom: 8px;
  font-size: 11.5px;
  font-weight: 600;
  color: var(--warn-text);
}

/* 复选框推到右上角，跟标题同一行 */
.requires-toggle {
  display: flex;
  align-items: center;
  gap: 5px;
  margin-left: auto;
  font-weight: 500;
  color: var(--text-2);
  cursor: pointer;
  user-select: none;
}

.requires-toggle input {
  width: 13px;
  height: 13px;
  accent-color: var(--accent);
  cursor: pointer;
}

.require-list {
  display: flex;
  flex-direction: column;
  gap: 6px;
}

.require {
  display: flex;
  align-items: center;
  gap: 8px;
  width: 100%;
  padding: 6px 8px;
  border-radius: 8px;
  border: 1px solid var(--border);
  background: var(--panel);
  color: var(--text);
  text-align: left;
  cursor: pointer;
}

.require:hover {
  border-color: var(--accent-line);
}

.require-thumb {
  width: 28px;
  height: 28px;
  border-radius: 5px;
  object-fit: cover;
  flex: none;
}

.require-name {
  flex: 1;
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  font-size: 12px;
}

.require-id,
.require-go {
  font-size: 10.5px;
  color: var(--text-3);
  white-space: nowrap;
}

.parents {
  margin-top: 14px;
  padding: 10px 12px;
  border-radius: 10px;
  border: 1px solid var(--border);
  background: var(--fill-soft);
}

.parents-head {
  display: flex;
  align-items: center;
  gap: 6px;
  margin-bottom: 8px;
  font-size: 11.5px;
  color: var(--text-2);
}

.parent-list {
  display: flex;
  flex-direction: column;
  gap: 6px;
}

.parent {
  display: flex;
  align-items: center;
  gap: 8px;
  width: 100%;
  padding: 7px 10px;
  border-radius: 8px;
  border: 1px solid var(--border);
  background: var(--panel);
  color: var(--text);
  font-size: 12px;
  text-align: left;
  cursor: pointer;
  transition: border-color 0.15s, background 0.15s;
}

.parent:hover {
  border-color: var(--accent-line);
  background: var(--accent-soft);
}

.parent-name {
  flex: 1 1 auto;
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.parent-meta {
  flex: 0 0 auto;
  font-size: 11px;
  color: var(--text-3);
}

.parent-stars {
  flex: 0 0 auto;
  font-size: 10px;
  color: var(--warn);
  letter-spacing: 0.5px;
}

.parent-go {
  flex: 0 0 auto;
  font-size: 11px;
  color: var(--accent-text);
}

/* ---------- 队列进度 ---------- */

.queue-box {
  margin-top: 12px;
  padding: 9px 11px;
  border-radius: 8px;
  background: var(--fill-soft);
  border: 1px solid var(--border);
}

.queue-box.done {
  border-color: var(--ok-line);
  background: var(--ok-soft);
}

.queue-box.error {
  border-color: var(--danger-line);
  background: var(--danger-soft);
}

.queue-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 10px;
  font-size: 11.5px;
  color: var(--text-2);
  margin-bottom: 7px;
}

.queue-phase {
  display: inline-flex;
  align-items: center;
  gap: 5px;
  font-weight: 500;
}

.queue-box.done .queue-phase {
  color: var(--ok-text);
}

.queue-box.error .queue-phase {
  color: var(--danger-text);
}

.queue-nums {
  font-variant-numeric: tabular-nums;
  color: var(--text-3);
  font-size: 11px;
}

.track {
  height: 4px;
  border-radius: 999px;
  background: var(--fill);
  overflow: hidden;
}

.track-fill {
  height: 100%;
  border-radius: 999px;
  background: var(--accent-grad);
  transition: width 0.25s ease;
}

.track.indeterminate .track-fill {
  width: 38%;
  animation: slide 1.1s ease-in-out infinite;
}

@keyframes slide {
  0% {
    transform: translateX(-100%);
  }
  100% {
    transform: translateX(320%);
  }
}

.queue-error,
.queue-done,
.queue-note {
  margin-top: 7px;
  font-size: 11px;
  line-height: 1.5;
}

.queue-note {
  color: var(--text-3);
}

.queue-error {
  color: var(--danger-text);
}

.queue-done {
  color: var(--ok-text);
}

/* 「下下来的是压缩包」这种提醒不能跟「已完成」一个绿色，不然等于没说 */
.queue-hint {
  display: block;
  margin-top: 3px;
  color: var(--warn-text, #b45309);
}

.item-actions {
  display: flex;
  align-items: center;
  gap: 8px;
  margin-top: 14px;
  flex-wrap: wrap;
}

/* ---------- 空状态 ---------- */

.empty {
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  gap: 6px;
  /* 撑开剩余高度再居中，避免搜索框下面挂一大片空白 */
  /* 不用 vh：界面字号缩放（zoom）后 vh 会跟着放大，容易把空状态撑出滚动条 */
  min-height: 320px;
  padding: 40px 0;
  color: var(--text-2);
}

.empty-mark {
  width: 58px;
  height: 58px;
  border-radius: 15px;
  display: grid;
  place-items: center;
  color: var(--text-3);
  background: var(--fill-soft);
  border: 1px solid var(--border);
  margin-bottom: 4px;
}

.empty p {
  font-size: 13px;
  font-weight: 500;
}

.alert {
  display: flex;
  align-items: flex-start;
  gap: 8px;
  padding: 10px 12px;
  border-radius: 9px;
  margin-bottom: 14px;
  font-size: 12px;
  line-height: 1.55;
}

.alert-text {
  flex: 1;
  min-width: 0;
}

.alert.error .link {
  flex: 0 0 auto;
  color: var(--danger-text);
  text-decoration: underline;
}

.alert.error {
  background: var(--danger-soft);
  border: 1px solid var(--danger-line);
  color: var(--danger-text);
}

/* ---------- 合集 ---------- */

.collection {
  padding: 16px 20px 18px;
  margin-bottom: 16px;
  display: flex;
  flex-direction: column;
  gap: 14px;
  /* 吃掉页面剩余高度，但允许收缩：上面头部固定，剩下的全给文件列表。
     内容比一屏长时由 .col-list 自己滚，整页不再滚。 */
  flex: 1 1 auto;
  min-height: 0;
}

/*
 * 解析历史切换（侧键 / 顶部箭头 / 记录菜单）的进场动画：截图条 + 结果卡片一起走，
 * 只动他们自己、页头搜索栏不动。只动 opacity + transform，纯合成；方向来自
 * showView 传进来的 --hist-dir：后退从左侧进、前进从右侧进，纯淡入用于菜单点当前那条。
 */
@keyframes parsed-swap {
  from {
    opacity: 0.15;
    transform: translate3d(calc(var(--hist-dir, 0) * 36px), 0, 0);
  }
  to {
    opacity: 1;
    transform: translate3d(0, 0, 0);
  }
}

.gallery.hist-swap,
.item.hist-swap,
.collection.hist-swap {
  animation: parsed-swap 0.3s cubic-bezier(0.22, 0.61, 0.36, 1);
}

@media (prefers-reduced-motion: reduce) {
  .gallery.hist-swap,
  .item.hist-swap,
  .collection.hist-swap {
    animation-duration: 0.01ms;
  }
}

.col-head {
  display: flex;
  align-items: flex-start;
  gap: 16px;
  /* 标题/简介/统计这一块不参与压缩，压缩的只有中间那个列表 */
  flex: 0 0 auto;
}

/* 合集页的头部限个高：作者写几千字简介时，头部能长到一屏，
   把文件列表推到看不见的地方。超出的部分由简介自己滚。 */
.collection .col-head {
  flex: 0 0 auto;
  max-height: 260px;
  min-height: 0;
}

.collection .col-meta {
  display: flex;
  flex-direction: column;
  max-height: 100%;
  min-height: 0;
}

/* 右侧统计和简介一样会被限高：它内容也多（评分/访客/分类/时间），
   不裁就会画到下面的文件列表上 */
.collection .col-stats {
  max-height: 100%;
  min-height: 0;
  overflow-y: auto;
}

/* 简介内部滚动，标题和 chips 始终留在原位 */
.collection .col-meta :deep(.desc) {
  flex: 1 1 auto;
  min-height: 0;
  overflow-y: auto;
  overscroll-behavior: contain;
}

.col-cover-lg {
  position: relative;
  flex: 0 0 auto;
  width: 132px;
  aspect-ratio: 1 / 1;
  padding: 0;
  border-radius: 10px;
  overflow: hidden;
  background: var(--thumb-bg);
  border: 1px solid var(--border);
  cursor: default;
}

/* 封面是 cover 裁切过的，能点开看整张才不至于误会成「图就这样」 */
.col-cover-lg.clickable {
  cursor: zoom-in;
}

.col-cover-lg.clickable:hover {
  border-color: var(--accent-line);
}

.col-cover-lg img {
  position: relative;
  width: 100%;
  height: 100%;
  object-fit: var(--fit-workshop, cover);
  display: block;
}

/* 完整显示时垫一层同图模糊底，填满两侧留白 */
:root[data-fit-workshop="contain"] .col-cover-lg::before,
:root[data-fit-workshop="contain"] .linked-cover::before {
  content: "";
  position: absolute;
  inset: 0;
  background-image: var(--cover-url);
  background-size: cover;
  background-position: center;
  filter: blur(14px) brightness(0.68);
  transform: scale(1.1);
}

.col-meta {
  flex: 1 1 auto;
  min-width: 0;
}

/* ---------- 合集右栏统计（对齐工坊页右侧那一条） ---------- */

.col-stats {
  flex: 0 0 216px;
  /* 物品页和合集页都是「内容多高就多高」：父级分别是 grid / flex row，
     一旦写成 stretch，简介一长它就被拉成一根长条 */
  align-self: start;
  display: flex;
  flex-direction: column;
  /* 间距收一点：这张卡有 4 段，攒下来能省出十几像素，
     免得在稍矮的窗口里刚好差一行被裁掉 */
  gap: 8px;
  padding: 10px 14px;
  border: 1px solid var(--border);
  border-radius: 10px;
  background: var(--panel-2);
  font-size: 11.5px;
}

.stat-block {
  display: flex;
  flex-direction: column;
  gap: 5px;
}

/* 块与块之间来一条细线，最后一块不留尾巴 */
.stat-block + .stat-block {
  padding-top: 8px;
  border-top: 1px solid var(--line-soft);
}

.stat-rating {
  flex-direction: row;
  align-items: center;
  gap: 8px;
}

/* ★ 是文本不是图标：工坊的星级本来就是整颗实心 */
.stars {
  display: inline-flex;
  gap: 1px;
  font-size: 13px;
  line-height: 1;
  color: var(--border-strong);
}

.stars .on {
  color: var(--warn);
}

.rating-count {
  color: var(--text-3);
}

.stat-row {
  display: flex;
  align-items: baseline;
  gap: 8px;
}

.stat-num {
  flex: 0 0 auto;
  min-width: 54px;
  font-weight: 600;
  font-size: 12px;
  color: var(--text);
  font-variant-numeric: tabular-nums;
}

.stat-label {
  color: var(--text-3);
}

.stat-row-date {
  justify-content: space-between;
}

.stat-date {
  color: var(--text-2);
  font-variant-numeric: tabular-nums;
}

.stat-tag {
  display: flex;
  gap: 4px;
  line-height: 1.5;
}

.stat-tag-label {
  flex: 0 0 auto;
  color: var(--text-3);
}

.stat-tag-val {
  color: var(--text-2);
  word-break: break-word;
}

.stat-hint {
  margin: 0;
  color: var(--text-3);
  line-height: 1.5;
}

/* 物品卡片里的星级 chip */
.chip.rating {
  gap: 5px;
}

/* 已链接的合集：横向小卡片，位置和 Steam 合集页一致（物品清单上方）。
   固定高度，不跟列表抢空间——列表才是这块页面的主角 */
.col-linked {
  display: flex;
  flex-direction: column;
  gap: 8px;
  flex: 0 0 auto;
}

.col-linked-head {
  display: flex;
  align-items: baseline;
  gap: 8px;
  min-width: 0;
  font-size: 12px;
}

.col-linked-name {
  flex: 0 0 auto;
  font-weight: 600;
}

.col-linked-count {
  flex: 0 0 auto;
  min-width: 18px;
  padding: 0 6px;
  border-radius: 999px;
  background: var(--fill);
  color: var(--text-3);
  font-size: 10.5px;
  line-height: 17px;
  text-align: center;
}

.col-linked-hint {
  min-width: 0;
  color: var(--text-3);
  font-size: 11px;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.col-linked-grid {
  display: grid;
  grid-template-columns: repeat(auto-fill, minmax(240px, 1fr));
  gap: 8px;
}

.linked-card {
  display: flex;
  align-items: center;
  gap: 10px;
  min-width: 0;
  padding: 8px 10px;
  text-align: left;
  border: 1px solid var(--border);
  border-radius: 10px;
  background: var(--panel-2);
  transition: background 0.15s, border-color 0.15s;
}

.linked-card:hover {
  background: var(--fill-soft);
  border-color: var(--border-strong);
}

.linked-cover {
  /* 必须自成包含块：里面的 .thumb-fallback 是 absolute + inset:0，
     没有这句它会一路找上去钉在整张合集卡上，铺成一层 2000px 宽的占位渐变，
     把标题、条目列表全盖住（解析完看着像一张空白页）。 */
  position: relative;
  flex: 0 0 auto;
  width: 56px;
  height: 56px;
  display: grid;
  place-items: center;
  overflow: hidden;
  border-radius: 8px;
  border: 1px solid var(--border);
  background: var(--thumb-bg);
  color: var(--thumb-mark);
}

.linked-cover img {
  position: relative;
  width: 100%;
  height: 100%;
  object-fit: var(--fit-workshop, cover);
}

.linked-body {
  display: flex;
  flex: 1 1 auto;
  flex-direction: column;
  gap: 2px;
  min-width: 0;
}

.linked-title {
  display: -webkit-box;
  -webkit-line-clamp: 2;
  -webkit-box-orient: vertical;
  min-width: 0;
  font-size: 12.5px;
  font-weight: 500;
  line-height: 1.35;
  overflow: hidden;
  /* 卡片只有 240px 宽，长标题一行放不下：给两行，别一上来就省略成「BTS relat…」 */
  white-space: normal;
}

.linked-meta {
  font-size: 11px;
  color: var(--text-3);
}

.linked-id {
  font-size: 10.5px;
  color: var(--text-3);
  opacity: 0.8;
}

.linked-go {
  flex: 0 0 auto;
  color: var(--text-3);
}

.col-list {
  display: flex;
  flex-direction: column;
  border: 1px solid var(--border);
  border-radius: 10px;
  /* 跟着卡片一起长高，卡片压到一屏内时列表拿走剩下的空间；
     内容比空间长就在框内滚，不把整页拉长。 */
  flex: 1 1 auto;
  min-height: 0;
  overflow-y: auto;
  overflow-x: hidden;
}

.col-empty {
  padding: 22px 14px;
  color: var(--text-3);
  font-size: 12px;
  text-align: center;
}

.col-row {
  /* 列表压到一屏内时，这些行不能被 flex 挤扁；超出交给 .col-list 自己滚 */
  flex: 0 0 auto;
  display: flex;
  align-items: center;
  gap: 10px;
  min-width: 0;
  padding: 8px 12px;
  cursor: pointer;
  border-bottom: 1px solid var(--border);
}

.col-row:last-child {
  border-bottom: none;
}

.col-row:hover {
  background: var(--fill-soft);
}

/* 行尾那个「单独打开这一件」的小按钮：别跟着整行的勾选块一起变样 */
.col-open {
  flex: 0 0 auto;
  width: 22px;
  height: 22px;
  /* 全局 button 是 display:block，svg 按基线排会偏上；这里显式居中 */
  display: grid;
  place-items: center;
  border-radius: 6px;
  color: var(--text-3);
}

.col-open:hover {
  background: var(--fill);
  color: var(--text);
}

.col-row.picked {
  background: var(--accent-soft);
}

.col-row input[type="checkbox"] {
  flex: 0 0 auto;
  accent-color: var(--accent);
  cursor: pointer;
}

.col-cover {
  flex: 0 0 auto;
  width: 36px;
  height: 36px;
  border-radius: 6px;
  object-fit: var(--fit-workshop, cover);
  border: 1px solid var(--border);
  background: var(--thumb-bg);
}

.col-cover.fallback {
  display: grid;
  place-items: center;
  color: var(--thumb-mark);
}

.col-main {
  display: flex;
  flex: 1 1 auto;
  flex-direction: column;
  gap: 2px;
  min-width: 0;
}

.col-name {
  min-width: 0;
  font-size: 12.5px;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

/* 子项简介：和工坊网页的合集页一样，一行带过，长了就省略 */
.col-desc {
  min-width: 0;
  font-size: 11px;
  color: var(--text-3);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.col-state {
  flex: 0 0 auto;
  font-size: 11px;
  color: var(--ok-text);
}

.col-size {
  flex: 0 0 auto;
  min-width: 66px;
  text-align: right;
  font-size: 11px;
  color: var(--text-3);
}

/* 作为合集下载：和「下载选中」并排，但用次级样式——默认动作仍是逐个下，
   合集是给「必须一起用」的场景准备的 */
.group-add {
  color: var(--accent);
  border-color: var(--accent-line);
  background: var(--accent-soft);
}

.col-actions {
  display: flex;
  align-items: center;
  gap: 10px;
  flex-wrap: wrap;
  /* 底下那排按钮常驻，不跟着列表一起被压扁 */
  flex: 0 0 auto;
}

.spin {
  animation: spin 1s linear infinite;
}

@media (max-width: 1080px) {
  /* 窄窗口：统计栏落到文案下面，别把标题挤成一条竖线 */
  .item-top {
    grid-template-columns: minmax(0, 1fr);
  }

  .col-cover-lg {
    width: 96px;
  }

  /* 窄窗口：统计栏从右栏落到下面整行，别把标题挤成一条竖线 */
  .col-head {
    flex-wrap: wrap;
  }

  .col-stats {
    flex: 1 1 100%;
  }
}
</style>
