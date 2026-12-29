<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, reactive, ref, watch } from "vue";
import type { CSSProperties } from "vue";
import { api, pickDirectory, pickFile, toMessage, IS_TAURI } from "@/api";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import Icon from "@/components/Icon.vue";
import ContextMenu from "@/components/ContextMenu.vue";
import type { ContextMenuItem } from "@/context-menu";
import FramePickerDialog from "@/components/FramePickerDialog.vue";
import ToggleSwitch from "@/components/ToggleSwitch.vue";
import { useDownloads } from "@/composables/useDownloads";
import { useLibrary } from "@/composables/useLibrary";
import { useServerDetail } from "@/composables/useServerDetail";
import { useToast } from "@/composables/useToast";
import { ask } from "@/composables/useConfirm";
import { SERVER_REGIONS } from "@/regions";
import { CAMPAIGNS, normalizeMapName, officialMapOf } from "@/l4d2-maps";
import { TOOLBOX_TABS } from "@/nav";
import ServerBlockDialog from "@/components/ServerBlockDialog.vue";
import SlideThumb from "@/components/SlideThumb.vue";
import SteamIdTool from "@/components/SteamIdTool.vue";
import VanillaPathsTool from "@/components/VanillaPathsTool.vue";
import CharacterResourcesTool from "@/components/CharacterResourcesTool.vue";
import SoundCacheTool from "@/components/SoundCacheTool.vue";
import WeaponResourcesTool from "@/components/WeaponResourcesTool.vue";
import SmxDecompiler from "@/components/SmxDecompiler.vue";
import VpkFileDrawer from "@/components/VpkFileDrawer.vue";
import VpkPackDialog from "@/components/VpkPackDialog.vue";
import VtfInlinePreview from "@/components/VtfInlinePreview.vue";
import VtfInspector from "@/components/VtfInspector.vue";
import type {
  ServerBlockRule,
  ServerInfo,
  SmxSource,
  SprayPlan,
  VpkEntryView,
  VpkSummary,
  VpkTreeNode,
  VtfSource,
} from "@/types";
import { copyText, formatBytes, formatCrc, formatDuration, imageDataOf } from "@/utils";

const toast = useToast();
const { libraries, activeId, refresh, settings, saveUiPrefs } = useLibrary();
const { init: initDownloads } = useDownloads();
/**
 * 服务器详情是应用级的（抽屉挂在 App.vue）：这里只负责「点行」把它打开。
 * 以前这份状态在本页面，切页签会连同玩家列表一起卸载。
 */
const { detail: serverDetail, open: openServerDetail, connect } = useServerDetail();

/**
 * 外部要求「打开这个包」：详情面板点「在 VPK 工具里预览」时由 App 传下来。
 * 看的是 `seq`，同一个文件连点两次也能再解析一次。
 */
const props = defineProps<{
  vpkPreset?: { path: string; seq: number } | null;
  /** 当前是不是正在显示（视图用 v-show，切走时不会卸载） */
  active?: boolean;
  /** 启动落点指定的子页签（设置页「启动后默认打开 → 工具箱 · xxx」） */
  startTab?: "spray" | "vpk" | "vtf" | "crosshair" | "steamid" | "servers" | "vanilla" | "characters" | "soundcache" | "weaponres" | "smx";
}>();

type Tab = "spray" | "vpk" | "vtf" | "crosshair" | "steamid" | "servers" | "vanilla" | "characters" | "soundcache" | "weaponres" | "smx";

/** 被「实验性功能」开关控制的两页；关掉时既不显示页签，也不让启动落点落进去 */
const EXPERIMENTAL_TABS: Tab[] = ["vanilla", "characters"];
const isExperimental = (key: Tab) => EXPERIMENTAL_TABS.includes(key);

/** 实验性功能是否开启。缺字段（老配置）按开处理，和后端默认 true 一致 */
const experimentalOn = computed(() => settings.value?.experimentalFeatures !== false);

const tab = ref<Tab>("spray");

/** 「VTF 解析」当前要看的贴图（磁盘文件或 VPK 内条目，null 表示还没导入） */
const vtfSource = ref<VtfSource | null>(null);

const TABS: {
  key: Tab;
  label: string;
  icon: "layers" | "crosshair" | "spray" | "vpk" | "steamid" | "servers" | "user" | "audio" | "box" | "code";
  hint: string;
}[] = [
  { key: "spray", label: "喷漆制作", icon: "spray", hint: "图片 → VTF + VMT → VPK" },
  { key: "vpk", label: "VPK 工具", icon: "vpk", hint: "拆包 / 封包 / 结构预览" },
  { key: "vtf", label: "VTF 解析", icon: "layers", hint: "看头部字段、mip 链、资源目录" },
  { key: "crosshair", label: "自定义准星", icon: "crosshair", hint: "调颜色粗细，导出控制台代码" },
  { key: "steamid", label: "SteamID", icon: "steamid", hint: "任意格式的 SteamID 互转" },
  { key: "servers", label: "服务器", icon: "servers", hint: "搜索、查询、直连" },
  { key: "vanilla", label: "游戏路径", icon: "layers", hint: "官方 VPK / 散装路径与相互覆盖来源" },
  { key: "characters", label: "人物资源", icon: "user", hint: "按人物查看模型、贴图、脚本与语音" },
  { key: "soundcache", label: "音效缓存", icon: "audio", hint: "按目录里的 wav / mp3 重建 sound.cache" },
  { key: "weaponres", label: "物品档案", icon: "box", hint: "查看官方物品脚本参数、关联声音并试听" },
  { key: "smx", label: "SMX 反编译", icon: "code", hint: "解析 SourceMod 插件，还原近似 .sp 源码与反汇编" },
];

/** 实际展示的页签：实验性功能关掉时隐藏「游戏路径」「人物资源」 */
const visibleTabs = computed(() =>
  experimentalOn.value ? TABS : TABS.filter((t) => !isExperimental(t.key)),
);

// 实验性功能关掉、当前却停在隐藏页上时，退回第一个可见页签，别让界面停在一张不存在的页上
watch(experimentalOn, (on) => {
  if (!on && isExperimental(tab.value)) tab.value = visibleTabs.value[0].key;
});

// 启动落点指定了子页签就先落那儿（只跟一次，之后用户自己点页签说了算）
watch(
  () => props.startTab,
  (next) => {
    if (!next) return;
    // 启动页配置里若指向被隐藏的实验页，落回第一个可见页签
    if (!experimentalOn.value && isExperimental(next)) {
      tab.value = visibleTabs.value[0].key;
      return;
    }
    tab.value = next;
  },
  { immediate: true },
);

onMounted(async () => {
  window.addEventListener("keydown", onDragKeydown);
  void initDownloads();
  void loadPlan();
  void listenWindowDrop();

  // 调试用：`?tab=vpk&vpk=D://xx.vpk` 可以直接落到某个页签并打开一个包，
  // 省得每次截图都要点系统文件对话框。
  const params = new URLSearchParams(window.location.search);
  const preset = params.get("tab");
  if (
    preset &&
    (TOOLBOX_TABS as readonly string[]).includes(preset) &&
    (experimentalOn.value || !isExperimental(preset as Tab))
  ) {
    tab.value = preset as Tab;
  }
  const presetVpk = params.get("vpk");
  if (presetVpk) {
    tab.value = "vpk";
    await loadVpk(presetVpk);
  }
  // `?vtf=D://xx.vtf`：直接解析一个本地贴图，截图/复现都省事
  const presetVtf = params.get("vtf");
  if (presetVtf) {
    tab.value = "vtf";
    vtfSource.value = { kind: "file", path: presetVtf };
  }
});

/**
 * 详情面板点「在 VPK 工具里预览」：切到 VPK 页签并解析这个包。
 *
 * `immediate: false` —— 首帧没有 preset 也要跑一次 watch 的话，会在
 * `loadVpk` 定义之前执行（整个 setup 阶段就调），什么都打不开。
 */
watch(
  () => props.vpkPreset?.seq ?? 0,
  async (seq) => {
    const preset = props.vpkPreset;
    if (!seq || !preset) return;
    tab.value = "vpk";
    await nextTick();
    await loadVpk(preset.path);
  },
);

/* ===================== 喷漆 ===================== */

/** 喷漆设置的出厂值：重置按钮和首次初始化都用它，避免两处默认值各写一份 */
const SPRAY_DEFAULTS = {
  name: "my_spray",
  title: "我的喷漆",
  author: "",
  width: 256,
  height: 256,
  version: "7.2" as "7.1" | "7.2" | "7.3" | "7.4",
  format: "dxt5",
  mipmaps: true,
  shader: "UnlitGeneric",
  translucent: true,
  ignoreZ: false,
  fit: "cover" as "cover" | "contain" | "stretch",
  cover: true,
  vmt: true,
  output: "vpk" as "vpk" | "files",
  vpkTarget: "library" as "library" | "folder",
  outDir: "",
  libraryId: "",
  fileName: "",
};
const SPRAY = reactive({ ...SPRAY_DEFAULTS });

/**
 * 这次要打包的图，一格一张；一格就是「单个喷漆」，多格就是一个合集。
 *
 * 不再分「单个 / 多个」模式：模式切换只是限制列表长度，反而让「打包」看起来
 * 像附加功能。统一成列表后，单个喷漆就是只有一张的列表，「换掉这张图」由
 * `replaceItemFile` 负责。
 */

/* ---------- 喷漆设置持久化 ---------- */

/**
 * 把「配置」记到 localStorage：尺寸 / 格式 / 版本 / 输出方式 / 库 / 文件名等。
 *
 * 图片像素和抽帧结果不落盘 —— 那是几百 KB 的运行态数据，下次也未必还用同一张图。
 * 恢复时所有字段都过一遍校验，脏数据（改过 key、老版本枚举值）直接忽略用默认值，
 * 不能让一条坏配置把界面带偏。
 */
const SPRAY_STORAGE_KEY = "l4d2.spray.settings";
const SPRAY_PERSIST_KEYS = [
  "name",
  "title",
  "author",
  "width",
  "height",
  "version",
  "format",
  "mipmaps",
  "shader",
  "translucent",
  "ignoreZ",
  "fit",
  "cover",
  "vmt",
  "output",
  "vpkTarget",
  "outDir",
  "libraryId",
  "fileName",
] as const;
/** 枚举字段的白名单：只认这些值，其余一律丢弃 */
const SPRAY_ENUMS: Record<string, readonly string[]> = {
  version: ["7.1", "7.2", "7.3", "7.4"],
  format: ["dxt5", "dxt1", "bgra8888", "bgr888"],
  shader: ["UnlitGeneric", "DecalModulate", "LightmappedGeneric"],
  fit: ["cover", "contain", "stretch"],
  output: ["vpk", "files"],
  vpkTarget: ["library", "folder"],
};

function loadSpraySettings() {
  let saved: unknown;
  try {
    const raw = localStorage.getItem(SPRAY_STORAGE_KEY);
    if (!raw) return;
    saved = JSON.parse(raw);
  } catch {
    return;
  }
  if (!saved || typeof saved !== "object") return;
  const obj = saved as Record<string, unknown>;
  const target = SPRAY as unknown as Record<string, unknown>;

  for (const key of ["name", "title", "author", "outDir", "libraryId", "fileName"] as const) {
    const v = obj[key];
    // 限长：防止旧数据里塞了超长字符串把输入框撑坏
    if (typeof v === "string" && v.length <= 512) target[key] = v;
  }
  for (const key of ["mipmaps", "translucent", "ignoreZ", "cover", "vmt"] as const) {
    if (typeof obj[key] === "boolean") target[key] = obj[key];
  }
  for (const [key, allowed] of Object.entries(SPRAY_ENUMS)) {
    const v = obj[key];
    if (typeof v === "string" && allowed.includes(v)) target[key] = v;
  }

  const w = obj.width;
  const h = obj.height;
  if (
    typeof w === "number" &&
    typeof h === "number" &&
    Number.isInteger(w) &&
    Number.isInteger(h) &&
    w >= 4 &&
    h >= 4 &&
    w <= 4096 &&
    h <= 4096
  ) {
    SPRAY.width = w;
    SPRAY.height = h;
  }
  // 高清档只吃 DXT1 + 无 mipmap，老配置若存了别的组合，恢复时纠正回来
  if (!isPow2(SPRAY.width) || !isPow2(SPRAY.height)) {
    SPRAY.format = "dxt1";
    SPRAY.mipmaps = false;
  }
}

function saveSpraySettings() {
  try {
    const source = SPRAY as unknown as Record<string, unknown>;
    const out: Record<string, unknown> = {};
    for (const key of SPRAY_PERSIST_KEYS) out[key] = source[key];
    localStorage.setItem(SPRAY_STORAGE_KEY, JSON.stringify(out));
  } catch {
    /* 隐私模式 / 配额满：静默忽略，不影响生成 */
  }
}

loadSpraySettings();

// 改完 300ms 再落盘，拖尺寸 / 连点格式时不会高频写 localStorage
let spraySaveTimer: number | undefined;
watch(
  SPRAY,
  () => {
    if (spraySaveTimer) window.clearTimeout(spraySaveTimer);
    spraySaveTimer = window.setTimeout(saveSpraySettings, 300);
  },
  { deep: true },
);

// 历史偏好里若残留已删除的库 id，清掉，保证导出落到当前库
watch(libraries, (list) => {
  if (SPRAY.libraryId && !list.some((lib) => lib.id === SPRAY.libraryId)) {
    SPRAY.libraryId = "";
  }
});

/// VTF 版本档：7.1 头 64 字节，7.2 补到 80，7.3/7.4 在 80 之后再加 8 字节资源目录。
/// 喷漆这条路在所有分支上都吃 7.2，老引擎读不懂带资源目录的 7.3+，所以默认 7.2。
const VTF_VERSIONS: { key: "7.1" | "7.2" | "7.3" | "7.4"; label: string; hint: string }[] = [
  { key: "7.1", label: "7.1", hint: "HL2 时代的老格式，头 64 字节，比 7.2 小 16 字节；只有旧工具认它" },
  { key: "7.2", label: "7.2", hint: "Source 早期分支（含 L4D2）最稳妥，所有工具都吃" },
  { key: "7.3", label: "7.3", hint: "Source 2013+ 期望的写法，多 8 字节资源目录" },
  { key: "7.4", label: "7.4", hint: "结构同 7.3，修了 Xbox 360 电视输出的伽马（我们用不到）" },
];

/**
 * 尺寸预设。
 *
 * 前三档是正规的 2 的幂；`1020 × 1020` 是社区流传的「高清喷漆」黑科技：
 * 1024×1024 的 DXT1 是 524288 B，加 80 字节头就超了 L4D2 的 512 KB；
 * 边长砍到 1020（255 个 4×4 块）后是 65025 块 × 8 = 520200 B，加头 520280 B，
 * 刚好压在 512 KB 以下。代价是必须 DXT1 + 无 mipmap，且纹理过滤会异常。
 */
type SizePreset = { w: number; h: number; label: string; hd?: boolean; hint?: string };
const SIZES: SizePreset[] = [
  { w: 128, h: 128, label: "128 × 128" },
  { w: 256, h: 256, label: "256 × 256", hint: "最常用，动图能放十几帧" },
  { w: 512, h: 512, label: "512 × 512", hint: "静态清晰，动图基本只剩 1～2 帧" },
  {
    w: 1020,
    h: 1020,
    label: "1020 × 1020",
    hd: true,
    hint: "高清单帧：强制 DXT1、关闭 mipmap。1020 是为了把体积压回 512 KB 以下",
  },
];
const FIT_MODES: { key: "cover" | "contain" | "stretch"; label: string; hint: string }[] = [
  { key: "cover", label: "裁切填满", hint: "按短边铺满后居中裁切，不变形" },
  { key: "contain", label: "完整留白", hint: "整张图缩进去，四周透明" },
  { key: "stretch", label: "拉伸铺满", hint: "强行拉成目标比例，会变形" },
];
const SHADERS = [
  { key: "UnlitGeneric", label: "UnlitGeneric", hint: "自发光，喷漆最常用" },
  { key: "DecalModulate", label: "DecalModulate", hint: "像血迹那样叠加到表面" },
  { key: "LightmappedGeneric", label: "LightmappedGeneric", hint: "受场景光照影响" },
];

const canvasRef = ref<HTMLCanvasElement | null>(null);
const imageRef = ref<HTMLImageElement | null>(null);
const imageName = ref("");
/** 预览框里真正显示的那张图：canvas 只当离屏画布，展示交给 img */
const previewUrl = ref("");
const spraying = ref(false);
/** 批量打包时的进度文案（「编码 3/8」这类） */
const buildProgress = ref("");

/* ---------- 多张喷漆：列表 + 当前选中项 ---------- */

/** 一个包最多多少张，与后端 `spray::MAX_SPRAY_ITEMS` 保持一致 */
const MAX_SPRAY_ITEMS = 16;

/**
 * 列表里的一张喷漆。
 *
 * 图片解码结果、渲染到目标尺寸的帧、动图抽帧的保留标记都挂在条目上：
 * 换选中项只是把这套东西搬进「编辑区」（下面那些 ref），不是重新解析。
 */
type SprayItem = {
  id: number;
  fileName: string;
  /** 贴图名（决定 vgui/logos/<name>.vtf），只能 ASCII */
  name: string;
  /** 喷漆菜单里显示的名字（写进 manifest 的键） */
  label: string;
  nameTouched: boolean;
  labelTouched: boolean;
  file: File | null;
  image: HTMLImageElement | null;
  /** 渲染到目标尺寸后的帧；静态 1 帧 */
  frames: Uint8ClampedArray[];
  animated: boolean;
  frameRate: number;
  sourceFps: number;
  sourceFrameCount: number;
  /** 与 frames 等长：动图逐帧保留标记 */
  keep: boolean[];
  /** mip 级别 → 那一级分辨率的 RGBA；只放 1 起（mip0 是原图，不给替换） */
  mipOverrides: Record<number, Uint8ClampedArray>;
  thumb: string;
  error: string;
  busy: boolean;
};

const sprayItems = ref<SprayItem[]>([]);
/** 当前正在编辑的那张（0 = 没有） */
const activeSprayId = ref(0);
/** 明细卡看哪一段：体积 / VMT / mip 链（三段共用一张卡，省再叠两张长卡） */
const sprayDetailTab = ref<"pack" | "vmt" | "mip">("pack");
let spraySeq = 1;
/** 批量打包的暂存会话号，第一次暂存时由后端生成 */
const spraySession = ref("");

const activeItem = computed(
  () => sprayItems.value.find((i) => i.id === activeSprayId.value) ?? null,
);
const activeItemIndex = computed(() =>
  sprayItems.value.findIndex((i) => i.id === activeSprayId.value),
);

/** 贴图名清洗：与后端 `sanitize_name` 同一规则，边打边给用户看结果 */
function sprayNameOf(raw: string): string {
  return raw
    .trim()
    .toLowerCase()
    .replace(/[^a-z0-9_-]+/g, "_")
    .replace(/^_+|_+$/g, "")
    .slice(0, 32);
}

/** 文件名 → 贴图名：先去掉扩展名再清洗，否则 `a.jpg` 会变成 `a_jpg` */
function sprayNameFromFile(fileName: string): string {
  return sprayNameOf(fileName.replace(/\.[^.]+$/, ""));
}

/** 文件名 → 显示名：去扩展名，下划线/连字符变空格 */
function labelFromFile(fileName: string): string {
  return fileName
    .replace(/\.[^.]+$/, "")
    .replace(/[_\-]+/g, " ")
    .trim()
    .slice(0, 40);
}

/** 贴图名去重：撞了就加 _2、_3 */
function uniqueSprayName(base: string, selfId = 0): string {
  const taken = new Set(
    sprayItems.value.filter((i) => i.id !== selfId).map((i) => sprayNameOf(i.name)),
  );
  const root = base || "spray";
  let cand = root;
  let n = 2;
  while (taken.has(cand)) {
    cand = `${root}_${n}`;
    n += 1;
  }
  return cand;
}

/** 贴图名输入框失焦：清洗成合法名；纯中文等清洗后为空时按序号补一个，别把非法名留回去 */
function onNameBlur(it: SprayItem) {
  const cleaned = sprayNameOf(it.name);
  if (cleaned) {
    it.name = cleaned;
  } else if (it.name.trim()) {
    it.name = `spray_${it.id}`;
  }
}

/** 行内校验：空名 / 中文或非法字符 / 重名，返回错误文案（空串表示没问题） */
function itemNameError(it: SprayItem): string {
  const raw = it.name.trim();
  if (!raw) return "贴图名不能为空";
  // Source 引擎的贴图文件名只认 ASCII：中文会被后端清洗成下划线甚至整段丢掉，
  // 所以在行内就挡下来，并把原因说清楚，别等打包时才报一个含糊的错。
  if (/[^\x20-\x7E]/.test(raw)) return "VTF 文件名不能用中文，只能用英文、数字、下划线";
  const name = sprayNameOf(raw);
  if (!name) return "贴图名只能用英文、数字、下划线或连字符";
  const dup = sprayItems.value.some(
    (o) => o.id !== it.id && sprayNameOf(o.name) === name,
  );
  return dup ? "和别的张重名了" : "";
}

/** 瓦片下面那行小字：错误优先，其次帧数 / 帧率 / 体积 */
function tileMeta(it: SprayItem, index: number): string {
  const bad = itemNameError(it) || it.error;
  if (bad) return bad;
  if (it.busy) return "处理中…";
  const labeled = plan.value?.items[index];
  const size = labeled ? formatBytes(labeled.vtfBytes) : "";
  if (it.animated) {
    const kept = it.keep.filter((k) => k !== false).length;
    return [`${kept} 帧`, `${it.frameRate} fps`, size].filter(Boolean).join(" · ");
  }
  return size || "静态";
}

/**
 * 喷漆认的图片后缀 —— 文件对话框的 accept、拖拽过滤都用这一份。
 *
 * 和 VPK 结构树那套 `IMAGE_EXT` 不是一回事：那边只用来决定「能不能预览」，
 * 这里还多认 avif / apng —— 解码器能吃，但 VPK 预览的贴图组件不认。
 */
const SPRAY_IMAGE_EXT = /\.(png|jpe?g|webp|gif|bmp|avif|apng)$/i;

function isImageFile(file: File): boolean {
  return file.type.startsWith("image/") || SPRAY_IMAGE_EXT.test(file.name);
}

async function decodeImage(file: File): Promise<HTMLImageElement> {
  const url = URL.createObjectURL(file);
  const img = new Image();
  try {
    await new Promise<void>((resolve, reject) => {
      img.onload = () => resolve();
      img.onerror = () => reject(new Error("decode"));
      img.src = url;
    });
  } finally {
    URL.revokeObjectURL(url);
  }
  return img;
}

/** 帧数组 → 行内缩略图（48px） */
function thumbFromFrames(frames: Uint8ClampedArray[], w: number, h: number): string {
  if (!frames.length || !w || !h) return "";
  const full = document.createElement("canvas");
  full.width = w;
  full.height = h;
  const fctx = full.getContext("2d");
  if (!fctx) return "";
  fctx.putImageData(imageDataOf(frames[0], w, h), 0, 0);
  const k = Math.min(1, 48 / Math.max(w, h));
  const t = document.createElement("canvas");
  t.width = Math.max(1, Math.round(w * k));
  t.height = Math.max(1, Math.round(h * k));
  t.getContext("2d")?.drawImage(full, 0, 0, t.width, t.height);
  return t.toDataURL("image/png");
}

/** 把某一帧画到预览画布上（帧尺寸必须与当前设置一致） */
function putFrame(data: Uint8ClampedArray) {
  const canvas = canvasRef.value;
  if (!canvas) return;
  const w = SPRAY.width;
  const h = SPRAY.height;
  if (data.length !== w * h * 4) return;
  canvas.width = w;
  canvas.height = h;
  const ctx = canvas.getContext("2d", { willReadFrequently: true });
  if (!ctx) return;
  ctx.putImageData(imageDataOf(data, w, h), 0, 0);
}

/** canvas → dataURL，无图时清空，让占位提示露出来 */
function syncPreviewUrl() {
  const canvas = canvasRef.value;
  previewUrl.value = canvas && imageName.value ? canvas.toDataURL("image/png") : "";
}

/** 画布尺寸跟着「尺寸」设置走，每次改设置都要重画 */
async function renderPreview() {
  const canvas = canvasRef.value;
  if (!canvas) return;
  const w = SPRAY.width;
  const h = SPRAY.height;
  canvas.width = w;
  canvas.height = h;
  const ctx = canvas.getContext("2d", { willReadFrequently: true });
  if (!ctx) return;

  const item = activeItem.value;
  // 动图：帧已经在手，直接贴第一帧（重新抽帧由 extractAnimatedFrames 负责）
  if (item?.animated && item.frames.length) {
    if (item.frames[0].length === w * h * 4) {
      ctx.putImageData(imageDataOf(item.frames[0], w, h), 0, 0);
      syncPreviewUrl();
      return;
    }
  }

  ctx.clearRect(0, 0, w, h);
  const img = imageRef.value;
  if (img) {
    drawScaled(ctx, img, img.naturalWidth, img.naturalHeight, w, h, SPRAY.fit);
  }

  // 静态图的「帧」就是这张画布：顺手把列表条目也更新掉，省一次重画
  if (item && !item.animated) {
    item.frames = [ctx.getImageData(0, 0, w, h).data];
    item.thumb = thumbFromFrames(item.frames, w, h);
  }

  syncPreviewUrl();
}

/** 把某一项按当前设置重画成帧（静态图专用；动图要走抽帧） */
function renderItemFrames(item: SprayItem) {
  if (!item.image) {
    item.frames = [];
    item.thumb = "";
    return;
  }
  const w = SPRAY.width;
  const h = SPRAY.height;
  const cv = document.createElement("canvas");
  cv.width = w;
  cv.height = h;
  const ctx = cv.getContext("2d", { willReadFrequently: true });
  if (!ctx) return;
  ctx.clearRect(0, 0, w, h);
  drawScaled(ctx, item.image, item.image.naturalWidth, item.image.naturalHeight, w, h, SPRAY.fit);
  item.frames = [ctx.getImageData(0, 0, w, h).data];
  item.thumb = thumbFromFrames(item.frames, w, h);
}

/** 把一个条目装进编辑区：预览、抽帧面板、mip 预览都跟着它 */
function hydrate(item: SprayItem) {
  activeSprayId.value = item.id;
  imageRef.value = item.image;
  pickedFile.value = item.file;
  imageName.value = item.fileName;
  animated.value = item.animated;
  frameRate.value = item.frameRate || frameRate.value;
  rateDirty.value = false;
  sourceFps.value = item.sourceFps;
  sourceFrameCount.value = item.sourceFrameCount;
  extractedFrames.value = item.animated ? item.frames.slice() : [];
  frameKeep.value = item.animated ? item.keep.slice() : [];
  if (item.frames.length) putFrame(item.frames[0]);
  syncPreviewUrl();
  scheduleMipThumbs();
}

/** 列表空了 / 都删光了：把编辑区清干净，别留着上一张的残留 */
function clearActive() {
  activeSprayId.value = 0;
  imageRef.value = null;
  pickedFile.value = null;
  imageName.value = "";
  animated.value = false;
  extractedFrames.value = [];
  frameKeep.value = [];
  sourceFps.value = 0;
  sourceFrameCount.value = 0;
  previewUrl.value = "";
  mipThumbs.value = [];
  const canvas = canvasRef.value;
  const ctx = canvas?.getContext("2d");
  if (canvas && ctx) ctx.clearRect(0, 0, canvas.width, canvas.height);
}

function selectItem(id: number) {
  if (id === activeSprayId.value) return;
  const item = sprayItems.value.find((i) => i.id === id);
  if (!item) return;
  hydrate(item);
}

/** 列表上下移动（箭头按钮） */
function moveItem(index: number, delta: number) {
  const to = index + delta;
  if (to < 0 || to >= sprayItems.value.length) return;
  const [it] = sprayItems.value.splice(index, 1);
  sprayItems.value.splice(to, 0, it);
  void loadPlan();
}

function removeItem(id: number) {
  const index = sprayItems.value.findIndex((i) => i.id === id);
  if (index < 0) return;
  const wasActive = activeSprayId.value === id;
  sprayItems.value.splice(index, 1);
  if (wasActive) {
    const next = sprayItems.value[Math.min(index, sprayItems.value.length - 1)];
    activeSprayId.value = 0;
    if (next) hydrate(next);
    else clearActive();
  }
  syncAutoNames();
  void loadPlan();
}

async function clearItems() {
  sprayItems.value = [];
  clearActive();
  if (spraySession.value) {
    const session = spraySession.value;
    spraySession.value = "";
    void api.sprayAbort(session).catch(() => {});
  }
  await loadPlan();
}

/**
 * 重置整个喷漆工作区：清空图片与暂存、把设置恢复出厂值。
 * 会弹二次确认——重置不可撤销，别让误点把调好的一套参数清掉。
 */
async function resetSprayWorkspace() {
  const ok = await ask({
    title: "重置喷漆工作区？",
    message: "会清空当前所有图片和列表，并把尺寸、格式、输出方式等设置恢复为默认值。",
    detail: "图片只存在内存里，重置后需要重新选择；本机已保存的设置也会一并覆盖。此操作不可撤销。",
    confirmText: "重置",
    danger: true,
  });
  if (!ok) return;

  await clearItems();
  Object.assign(SPRAY, SPRAY_DEFAULTS);
  autoFileName = "";
  autoTitle = "";
  frameRate.value = 5;
  rateDirty.value = false;
  buildProgress.value = "";
  await loadPlan();
  toast.success("喷漆工作区已重置");
}

/* ---------------- 拖拽排序（手写指针拖拽） ----------------
 *
 * 为什么不用 HTML5 drag：窗口开着 Tauri 的原生文件拖放（dragDropEnabled: true），
 * Windows 上它会把 WebView2 的 drop target 换成只认 CF_HDROP 的那个，页面里的
 * dragstart 照常触发，但 dragover / drop 永远不会来 —— 一路红色禁止图标，拖不动。
 * 指针事件不走那套 OLE 通道，所以这里自己算「拖到哪一行、前半还是后半」。
 */
const dragFromIndex = ref<number | null>(null);
const dragOverIndex = ref<number | null>(null);
/** 落在目标行的前半还是后半 */
const dropSide = ref<"before" | "after">("before");
/** 刚挪动的那一行，用来播落位闪烁 */
const movedIndex = ref<number | null>(null);
let movedTimer: ReturnType<typeof setTimeout> | undefined;

/** 越过阈值才算真的在拖（否则点一下手柄也会挪） */
const draggingRow = ref(false);
const DRAG_THRESHOLD = 5;
let press: { index: number; x: number; y: number; pointerId: number } | null = null;
let pressEl: HTMLElement | null = null;

function flashRow(index: number) {
  movedIndex.value = null;
  void nextTick(() => {
    movedIndex.value = index;
    clearTimeout(movedTimer);
    movedTimer = setTimeout(() => {
      if (movedIndex.value === index) movedIndex.value = null;
    }, 560);
  });
}

function onRowPointerDown(index: number, e: PointerEvent) {
  if (e.button !== 0) return;
  const target = e.target as HTMLElement | null;
  // 行里的按钮 / 输入框照旧走自己的点击，别被拖拽接管
  if (target?.closest("button, input, a, textarea, select, label")) return;
  press = { index, x: e.clientX, y: e.clientY, pointerId: e.pointerId };
  pressEl = e.currentTarget as HTMLElement;
}

function releasePress() {
  if (press && pressEl?.hasPointerCapture?.(press.pointerId)) {
    pressEl.releasePointerCapture(press.pointerId);
  }
  press = null;
  pressEl = null;
  draggingRow.value = false;
  dragFromIndex.value = null;
  dragOverIndex.value = null;
  document.body.classList.remove("row-dragging");
}

function onRowPointerMove(e: PointerEvent) {
  if (!press) return;
  if (!draggingRow.value) {
    if (Math.hypot(e.clientX - press.x, e.clientY - press.y) < DRAG_THRESHOLD) return;
    draggingRow.value = true;
    dragFromIndex.value = press.index;
    pressEl?.setPointerCapture?.(press.pointerId);
    document.body.classList.add("row-dragging");
    window.getSelection()?.removeAllRanges();
  }
  // 捕获之后事件都回到源格，目标格只能靠坐标反查
  const under = document.elementFromPoint(e.clientX, e.clientY);
  const rowEl = under?.closest<HTMLElement>("[data-row-index]");
  if (!rowEl) {
    dragOverIndex.value = null;
    return;
  }
  const index = Number(rowEl.dataset.rowIndex);
  if (index === dragFromIndex.value) {
    dragOverIndex.value = null;
    return;
  }
  dragOverIndex.value = index;
  const rect = rowEl.getBoundingClientRect();
  // 网格瓦片一行里是从左往右读的，按左右中线判前后；竖列表按上下中线
  const horizontal = rowEl.classList.contains("spray-tile");
  dropSide.value = horizontal
    ? e.clientX > rect.left + rect.width / 2
      ? "after"
      : "before"
    : e.clientY > rect.top + rect.height / 2
      ? "after"
      : "before";
}

function onRowPointerUp(e: PointerEvent) {
  const target = dragOverIndex.value;
  const side = dropSide.value;
  const from = press?.index ?? null;
  const started = draggingRow.value;
  releasePress();
  if (!started || from === null || target === null || from === target) return;
  e.preventDefault();
  const list = sprayItems.value.slice();
  const [moved] = list.splice(from, 1);
  // 抽走源行后，目标在它后面就左移一位；再按落点前半/后半决定插到目标前还是后
  const at = target > from ? target - 1 : target;
  const insertAt = side === "after" ? at + 1 : at;
  list.splice(insertAt, 0, moved);
  if (list.every((it, i) => it.id === sprayItems.value[i].id)) return;
  sprayItems.value = list;
  flashRow(insertAt);
  void loadPlan();
}

function onDragKeydown(e: KeyboardEvent) {
  if (e.key === "Escape" && draggingRow.value) releasePress();
}

/** 文件对话框与拖拽共用的图片后缀清单 */
const IMAGE_ACCEPT = "image/png,image/jpeg,image/webp,image/bmp,image/gif,image/apng,image/avif";

/**
 * 把一张图灌进条目：解码 → 动图抽帧 / 静态渲染帧。
 *
 * 名字（`name` / `label`）不在这里定：新增按文件名起、替换保留用户改过的，
 * 由调用方决定。坏图只标在条目上，不抛 —— 一张坏图不该连累整批。
 */
async function fillItemFromFile(item: SprayItem, file: File) {
  item.file = file;
  item.fileName = file.name;
  item.image = null;
  item.frames = [];
  item.thumb = "";
  item.error = "";
  item.keep = [];
  // 换主图后旧的分级覆盖没意义了，跟着清掉
  item.mipOverrides = {};
  item.animated = false;
  item.busy = true;
  try {
    item.image = await decodeImage(file);
  } catch {
    item.error = "这张图片读不出来，换一张 PNG / JPG / GIF 试试";
    item.busy = false;
    return;
  }
  // 动图源自动按动图处理；高清档放不下多帧
  item.animated = isAnimatedFile(file) && imageDecoderSupported && !hdMode.value;
  if (item.animated) {
    try {
      const r = await extractFrames(file);
      if (r.frames.length) {
        item.frames = r.frames;
        item.keep = r.keep;
        item.sourceFps = r.sourceFps;
        item.sourceFrameCount = r.srcCount;
        item.frameRate = r.sourceFps || frameRate.value;
        if (r.skipped > 0) {
          toast.error(`「${file.name}」有 ${r.skipped} 帧解码失败已跳过`);
        }
      } else {
        item.animated = false;
        item.error = "动图一帧都解不出来";
      }
    } catch (e) {
      item.animated = false;
      item.error = `抽帧失败：${e instanceof Error ? e.message : String(e)}`;
    }
  }
  if (!item.animated) renderItemFrames(item);
  item.busy = false;
}

/**
 * 追加图片到列表，最多 16 张。
 *
 * 逐个处理：16 张 GIF 同时抽帧会把主线程顶死；顺带让「处理中…」一格一格亮。
 */
async function addFiles(files: File[]) {
  const images = files.filter(isImageFile);
  if (!images.length) {
    toast.error("这些文件里没有图片，喷漆只支持 PNG / JPG / WebP / GIF / BMP");
    return;
  }
  const room = MAX_SPRAY_ITEMS - sprayItems.value.length;
  if (room <= 0) {
    toast.error(`一个包最多 ${MAX_SPRAY_ITEMS} 张喷漆，先删掉几张再加`);
    return;
  }
  const take = images.slice(0, room);
  if (take.length < images.length) {
    toast.info(`最多 ${MAX_SPRAY_ITEMS} 张，多出来的 ${images.length - take.length} 张没有加进来`);
  }
  const wasEmpty = sprayItems.value.length === 0;

  for (const file of take) {
    const index = sprayItems.value.length + 1;
    // 名字要先算再 push：uniqueSprayName 会把列表里现有的都算作占用
    const name = uniqueSprayName(sprayNameFromFile(file.name) || `spray_${index}`);
    const label = labelFromFile(file.name) || `喷漆 ${index}`;
    const item: SprayItem = {
      id: spraySeq++,
      fileName: file.name,
      name,
      label,
      nameTouched: false,
      labelTouched: false,
      file,
      image: null,
      frames: [],
      animated: false,
      frameRate: frameRate.value,
      sourceFps: 0,
      sourceFrameCount: 0,
      keep: [],
      mipOverrides: {},
      thumb: "",
      error: "",
      busy: true,
    };
    sprayItems.value.push(item);
    await fillItemFromFile(item, file);
  }

  syncAutoNames();
  const target = wasEmpty
    ? sprayItems.value[0]
    : sprayItems.value.find((i) => i.id === activeSprayId.value) ?? sprayItems.value[0];
  await nextTick();
  if (target) hydrate(target);
  await loadPlan();
}

/**
 * 自动填的 VPK 文件名 / 合集名：跟着「一张」还是「多张」走。
 *
 * 只在用户没自己改过时才覆盖（记着上次自动填的值）。否则加第 2 张后，
 * 文件名还挂着第一张的贴图名，看着像只打了那一张。
 */
let autoFileName = "";
let autoTitle = "";

function syncAutoNames() {
  const first = sprayItems.value[0];
  if (!first) return;
  const many = sprayItems.value.length > 1;
  const wantName = many ? "spray_pack" : sprayNameFromFile(first.fileName) || "spray";
  if (!SPRAY.fileName || SPRAY.fileName === autoFileName) {
    SPRAY.fileName = wantName;
    autoFileName = wantName;
  }
  const wantTitle = many ? "我的喷漆合集" : labelFromFile(first.fileName);
  if (!SPRAY.title || SPRAY.title === autoTitle || SPRAY.title === "我的喷漆") {
    SPRAY.title = wantTitle;
    autoTitle = wantTitle;
  }
}

/**
 * 换掉某一格的图，其它格不动。
 *
 * 名字还是自动起的（没被用户改过）就跟着新文件名重算；改过的保留 ——
 * 换图通常只是图不满意，命名习惯没必要一起丢掉。
 */
function replaceItemFile(id: number) {
  const item = sprayItems.value.find((i) => i.id === id);
  if (!item) return;
  const input = document.createElement("input");
  input.type = "file";
  input.accept = IMAGE_ACCEPT;
  input.onchange = async () => {
    const file = input.files?.[0];
    if (!file) return;
    if (!isImageFile(file)) {
      toast.error("喷漆只收图片：PNG / JPG / WebP / GIF / BMP");
      return;
    }
    await fillItemFromFile(item, file);
    if (!item.nameTouched) {
      item.name = uniqueSprayName(sprayNameFromFile(file.name) || `spray_${item.id}`, item.id);
    }
    if (!item.labelTouched) item.label = labelFromFile(file.name) || item.label;
    if (activeSprayId.value === item.id) hydrate(item);
    await loadPlan();
  };
  input.click();
}

function onPickFile() {
  const input = document.createElement("input");
  input.type = "file";
  input.multiple = true;
  input.accept = IMAGE_ACCEPT;
  input.onchange = async () => {
    const files = Array.from(input.files ?? []);
    if (files.length) await addFiles(files);
  };
  input.click();
}

/* ---------- 拖拽导入 ---------- */

/**
 * 遮罩开关，两条路共用：
 * - 浏览器里跑 mock 时走下面这几个 HTML5 事件；
 * - 桌面端 WebView2 开了 `dragDropEnabled`，窗口级拖放会把 HTML5 的 drop
 *   整个吞掉（连 `dragover` 都不来），只能订阅 Tauri 的 onDragDropEvent，
 *   从磁盘路径读字节、自己造 File 再走同一套 addFiles。
 */
const dragActive = ref(false);
/// 窗口级拖放收到的 .smx 路径，交给 SmxDecompiler 的 preset 打开
const smxPreset = ref<SmxSource | null>(null);
let dragDepth = 0;

function onDragEnter(e: DragEvent) {
  if (!e.dataTransfer?.types?.includes("Files")) return;
  e.preventDefault();
  dragDepth += 1;
  dragActive.value = true;
}

function onDragOver(e: DragEvent) {
  if (!e.dataTransfer?.types?.includes("Files")) return;
  e.preventDefault();
  e.dataTransfer.dropEffect = "copy";
}

function onDragLeave(e: DragEvent) {
  if (!e.dataTransfer?.types?.includes("Files")) return;
  e.preventDefault();
  dragDepth = Math.max(0, dragDepth - 1);
  if (dragDepth === 0) dragActive.value = false;
}

async function onDrop(e: DragEvent) {
  if (!e.dataTransfer) return;
  e.preventDefault();
  dragDepth = 0;
  dragActive.value = false;
  const files = Array.from(e.dataTransfer.files ?? []);
  if (files.length) await addFiles(files);
}

/* ---------- 桌面端：窗口级拖放 ---------- */
let unlistenWindowDrop: (() => void) | null = null;

function imagePathsOf(paths: string[]): string[] {
  return paths.filter((p) => SPRAY_IMAGE_EXT.test(p));
}

function baseNameOf(path: string): string {
  const cut = Math.max(path.lastIndexOf("\\"), path.lastIndexOf("/"));
  return cut >= 0 ? path.slice(cut + 1) : path;
}

/** 后缀 → MIME。File 的 type 空着的话解码路径和动图判定都对不上 */
function mimeOf(path: string): string {
  const ext = path.slice(path.lastIndexOf(".") + 1).toLowerCase();
  if (ext === "png") return "image/png";
  if (ext === "jpg" || ext === "jpeg") return "image/jpeg";
  if (ext === "webp") return "image/webp";
  if (ext === "gif" || ext === "apng") return "image/gif";
  if (ext === "bmp") return "image/bmp";
  if (ext === "avif") return "image/avif";
  return "application/octet-stream";
}

/** 把拖进来的路径读成 File，之后与「选图片」完全同一条流水线 */
async function importDroppedImages(paths: string[]) {
  try {
    const files = await Promise.all(
      paths.map(async (path) => {
        const bytes = await api.readFileBytes(path);
        return new File([bytes], baseNameOf(path), { type: mimeOf(path) });
      }),
    );
    await addFiles(files);
  } catch (err) {
    toast.error(toMessage(err));
  }
}

/**
 * 订阅窗口拖放。只有「工具箱正显示 + 停在喷漆页签」才接手，
 * 其它情况一概不管 —— VPK 导入由 DropImport 负责，而它在工具箱 / 设置页
 * 已经让位，所以这些页面上拖文件什么也不会发生。
 */
async function listenWindowDrop() {
  if (!IS_TAURI) return;
  try {
    unlistenWindowDrop = await getCurrentWebview().onDragDropEvent(async (event) => {
      const isSpray = props.active === true && tab.value === "spray";
      const isSmx = props.active === true && tab.value === "smx";
      const payload = event.payload;
      if (!isSpray && !isSmx) {
        if (dragActive.value) dragActive.value = false;
        return;
      }
      if (payload.type === "enter") {
        // 拖的要是 VPK 或文件夹，喷漆收不了，干脆不亮遮罩
        dragActive.value = isSpray && imagePathsOf(payload.paths).length > 0;
        return;
      }
      if (payload.type === "leave") {
        dragActive.value = false;
        return;
      }
      if (payload.type === "drop") {
        dragActive.value = false;
        if (isSmx) {
          // WebView2 开了窗口级拖放后会吞掉 HTML5 drop，且 File.path 不可用；
          // 这里直接拿 Tauri 给的磁盘路径，交给 SmxDecompiler 的 preset 打开。
          const smx = payload.paths.find((p) => p.toLowerCase().endsWith(".smx"));
          if (!smx) {
            toast.error("SMX 反编译只收 .smx 文件");
            return;
          }
          smxPreset.value = { kind: "file", path: smx };
          return;
        }
        const paths = imagePathsOf(payload.paths);
        if (!paths.length) {
          toast.error("喷漆只收图片：PNG / JPG / WebP / GIF / BMP");
          return;
        }
        await importDroppedImages(paths);
      }
    });
  } catch {
    // 订阅不上就当没有这个功能（旧 WebView），别刷错误提示
  }
}

// 拖着图切页签：遮罩属于喷漆页，切走就收掉
watch(tab, () => {
  dragActive.value = false;
});

/** 是否 2 的幂（0 不是，留给后端报错） */
function isPow2(n: number): boolean {
  return n > 0 && (n & (n - 1)) === 0;
}

/**
 * 当前是不是「高清」档。
 *
 * 不能用「宽 ≠ 高」判断 —— 1020×1020 是正方形，但依然不是 2 的幂，
 * 只有 DXT1 + 无 mipmap 一条活路。这里按 2 的幂判定，宽高拆开也照样成立。
 */
const hdMode = computed(() => !isPow2(SPRAY.width) || !isPow2(SPRAY.height));
/** 进高清档前记下格式/mip 设置，切回来时还原，别让用户白白丢配置 */
let hdBackup: { format: string; mipmaps: boolean } | null = null;

async function onSizeChange(preset: SizePreset) {
  const wasHd = hdMode.value;
  if (preset.hd && !wasHd) {
    hdBackup = { format: SPRAY.format, mipmaps: SPRAY.mipmaps };
  } else if (!preset.hd && wasHd) {
    // 可能是启动时从持久化配置直接进的高清档，那时没有备份，回落到常规默认
    SPRAY.format = hdBackup?.format ?? "dxt5";
    SPRAY.mipmaps = hdBackup?.mipmaps ?? true;
    hdBackup = null;
  }
  SPRAY.width = preset.w;
  SPRAY.height = preset.h;
  if (preset.hd) {
    // 非 2 的幂只有这一种组合能被引擎接受，别让用户选出必定失败的配置
    SPRAY.format = "dxt1";
    SPRAY.mipmaps = false;
    if (animated.value) {
      animated.value = false;
      extractedFrames.value = [];
      toast.info("高清尺寸塞不下多帧，已关闭动图");
    }
    // 列表里别的动图也要一起降级，否则会带着多帧去占高清档的位置
    for (const it of sprayItems.value) {
      if (it.animated) {
        it.animated = false;
        it.keep = [];
      }
    }
  }
  await nextTick();
  await renderPreview();
  await loadPlan();
}

/** 逐帧挑选后真正要写进 VTF 的帧（keep 缺省视为保留） */
const keptFrames = computed(() =>
  extractedFrames.value.filter((_, i) => frameKeep.value[i] !== false),
);

/** 生成时要通过 IPC 传输的像素体积（base64 后）：逐张暂存，这里是全包总和 */
const transferBase64Bytes = computed(() => {
  const frames = sprayItems.value.reduce(
    (sum, it) => sum + (it.animated ? Math.max(1, keptCountOf(it)) : 1),
    0,
  );
  const total = frames || 1;
  return Math.round((SPRAY.width * SPRAY.height * 4 * total * 4) / 3);
});

/** 某张实际会写进 VTF 的帧数（动图按保留标记过滤） */
function keptCountOf(it: SprayItem): number {
  if (!it.animated) return 1;
  const kept = it.keep.filter((k) => k !== false).length;
  return Math.max(1, kept);
}

/** 有任意一张超过 512 KB 就算超限：L4D2 的限制是「每张贴图」 */
const overLimit = computed(() => plan.value?.items.some((i) => i.overLimit) ?? false);

/** 只出 VTF + VMT 时不需要库，也不打 addoninfo / 封面 */
const filesMode = computed(() => SPRAY.output === "files");

/** 打成 VPK 但导出到指定目录（不进库） */
const vpkToFolder = computed(() => !filesMode.value && SPRAY.vpkTarget === "folder");

/** 是否需要用户先选一个目录：files 模式必填；vpk 导出到文件夹也必填 */
const needsOutDir = computed(() => filesMode.value || vpkToFolder.value);

/**
 * 界面上的三选一输出方式。底层仍用 output + vpkTarget 两个字段（持久化、构建请求
 * 都不用动），只在这里把它们映射成「有效组合」，避免出现散文件＋进库这种无效搭配。
 */
type OutputChoice = "library" | "vpk-folder" | "files";
const outputChoice = computed<OutputChoice>({
  get: () =>
    filesMode.value ? "files" : vpkToFolder.value ? "vpk-folder" : "library",
  set: (v) => {
    if (v === "files") {
      SPRAY.output = "files";
    } else {
      SPRAY.output = "vpk";
      SPRAY.vpkTarget = v === "vpk-folder" ? "folder" : "library";
    }
  },
});

/**
 * 把当前预览画成 256×256 的 JPEG 当封面。
 *
 * JPEG 没有透明通道，直接存带透明的贴图会变成黑块，所以先铺一层深色底再
 * 按 contain 缩放居中 —— 跟 L4D2 addons 列表里的缩略图观感一致。
 */
function coverBase64(): string {
  const src = canvasRef.value;
  if (!src || !src.width || !src.height) return "";
  // 静态图看 imageRef；动图看抽出来的帧（画布上放的是第一帧）
  if (!imageRef.value && extractedFrames.value.length === 0) return "";
  const size = 256;
  const cv = document.createElement("canvas");
  cv.width = size;
  cv.height = size;
  const c = cv.getContext("2d");
  if (!c) return "";
  c.fillStyle = "#14161a";
  c.fillRect(0, 0, size, size);
  c.imageSmoothingEnabled = true;
  c.imageSmoothingQuality = "high";
  const scale = Math.min(size / src.width, size / src.height);
  const dw = src.width * scale;
  const dh = src.height * scale;
  c.drawImage(src, (size - dw) / 2, (size - dh) / 2, dw, dh);
  const url = cv.toDataURL("image/jpeg", 0.85);
  const comma = url.indexOf(",");
  return comma >= 0 ? url.slice(comma + 1) : "";
}

/** base64 长度换算成原始字节（去掉 padding） */
function base64Bytes(b64: string): number {
  if (!b64) return 0;
  const padding = b64.endsWith("==") ? 2 : b64.endsWith("=") ? 1 : 0;
  return Math.max(0, Math.floor((b64.length * 3) / 4) - padding);
}

/** 选导出目录；取消返回 false。files 与 vpk 导出共用同一份路径 */
async function pickOutDir(): Promise<boolean> {
  const title = vpkToFolder.value
    ? "选择 VPK 保存目录（只导出文件，不加入库）"
    : "选择导出目录（只写 .vtf 与 .vmt，不建子目录）";
  const dir = await pickDirectory(title);
  if (!dir) return false;
  SPRAY.outDir = dir;
  return true;
}

/**
 * 打包：先逐张暂存（每次 IPC 只传一张的像素），最后按列表顺序成包。
 *
 * 不一次性把 16 张的帧塞进一个请求 —— 单张 512×512×30 帧的 base64 就有 31 MB，
 * 批量请求会直接把 IPC 顶死；逐张来还能把失败精确标到某一行。
 */
async function buildSpray() {
  const list = sprayItems.value;
  if (!list.length) {
    toast.error("先选至少一张图片");
    return;
  }
  if (spraying.value) return;

  const broken = list.find((it) => !it.frames.length);
  if (broken) {
    toast.error(`「${broken.fileName}」还没有可用图像，先删掉或重新导入`);
    return;
  }
  const badName = list.find((it) => itemNameError(it));
  if (badName) {
    toast.error(`「${badName.label || badName.fileName}」的贴图名有问题：${itemNameError(badName)}`);
    return;
  }
  const noLabel = list.find((it) => !it.label.trim());
  if (noLabel) {
    toast.error(`「${noLabel.fileName}」的显示名不能为空（喷漆菜单里显示的就是它）`);
    return;
  }

  // files / vpk 导出到文件夹都必须有目录：没选过就弹一次系统对话框
  if (needsOutDir.value && !SPRAY.outDir.trim()) {
    if (!(await pickOutDir())) {
      toast.info(
        filesMode.value
          ? "已取消：导出 VTF / VMT 需要先选一个目录"
          : "已取消：导出 VPK 需要先选一个目录",
      );
      return;
    }
  }

  spraying.value = true;
  buildProgress.value = "";
  try {
    // 1) 逐张暂存
    for (let i = 0; i < list.length; i += 1) {
      const it = list[i];
      const kept = it.animated
        ? it.frames.filter((_, k) => it.keep[k] !== false)
        : it.frames;
      const frames = kept.length ? kept : it.frames.slice(0, 1);
      it.busy = true;
      it.error = "";
      buildProgress.value = `编码 ${i + 1}/${list.length}`;
      try {
        const r = await api.sprayStageItem({
          session: spraySession.value,
          name: sprayNameOf(it.name),
          width: SPRAY.width,
          height: SPRAY.height,
          frames: frames.map(rgbaToBase64),
          mipOverrides: mipOverridePayload(it),
          format: SPRAY.format,
          version: SPRAY.version,
          mipmaps: SPRAY.mipmaps,
          shader: SPRAY.shader,
          translucent: SPRAY.translucent,
          ignoreZ: SPRAY.ignoreZ,
          animated: it.animated && frames.length > 1,
          frameRate: it.frameRate || frameRate.value,
          vmt: SPRAY.vmt,
        });
        spraySession.value = r.session;
      } catch (err) {
        it.error = toMessage(err);
        throw err;
      } finally {
        it.busy = false;
      }
    }

    // 2) 成包：顺序就是 manifest 的顺序，也就是游戏菜单里的顺序
    buildProgress.value = "打包";
    const cover = !filesMode.value && SPRAY.cover ? coverBase64() : "";
    const fallback = list.length > 1 ? "spray_pack" : sprayNameOf(list[0].name);
    const result = await api.sprayPackFinish({
      session: spraySession.value,
      title: SPRAY.title,
      author: SPRAY.author,
      items: list.map((it) => ({ name: sprayNameOf(it.name), label: it.label.trim() })),
      cover,
      mode: SPRAY.output,
      // vpk 模式下给了目录 = 只导出不进库（后端按 out_dir 是否为空判断）
      outDir: needsOutDir.value ? SPRAY.outDir.trim() : null,
      libraryId: SPRAY.libraryId || activeId.value,
      fileName: SPRAY.fileName || fallback,
    });
    spraySession.value = "";

    if (filesMode.value) {
      const files = SPRAY.vmt ? ".vtf + .vmt" : ".vtf（未生成 VMT）";
      const what = list.length > 1 ? `${list.length} 组` : sprayNameOf(list[0].name);
      toast.success(`已导出 ${what}${files}（${formatBytes(result.bytes)}）到 ${result.path}`);
    } else if (vpkToFolder.value) {
      toast.success(
        `已导出 ${result.fileName}（${formatBytes(result.bytes)}）到 ${result.path}`,
      );
    } else {
      toast.success(
        `已生成 ${result.fileName}（${formatBytes(result.bytes)}，${result.count} 张喷漆），可在 MOD 库里查看`,
      );
      await refresh();
    }
  } catch (err) {
    toast.error(toMessage(err));
    // 半成品暂存留在临时目录没意义，清掉让下次从头来
    if (spraySession.value) {
      const session = spraySession.value;
      spraySession.value = "";
      void api.sprayAbort(session).catch(() => {});
    }
  } finally {
    spraying.value = false;
    buildProgress.value = "";
  }
}

/* ---------- 动图喷漆 + VMT 预览 ---------- */

const animated = ref(false);
const extractMode = ref<"auto" | "manual">("auto");
const maxFrames = ref(30);
const manualStart = ref(0);
const manualCount = ref(8);
const manualStep = ref(1);
const frameRate = ref(5);
/** 源动画自身的帧率，抽完帧后按它推算建议播放帧率 */
const sourceFps = ref(0);
/** 用户手动改过帧率后就不再自动覆盖 */
const rateDirty = ref(false);
const sourceFrameCount = ref(0);
const extractedFrames = ref<Uint8ClampedArray[]>([]);
/** 与 extractedFrames 等长：true 表示保留 */
const frameKeep = ref<boolean[]>([]);
const pickerOpen = ref(false);
const extractBusy = ref(false);
const plan = ref<SprayPlan | null>(null);
/**
 * 预估请求在途（含 120ms 防抖窗口）。
 *
 * 切换「生成材质 VMT」的瞬间 plan 还是上一轮的结果（vmt_bytes = 0），
 * 直接渲染会先闪一下「0 B」再变成真实体积。在途期间不显示过期数字。
 */
const planPending = ref(false);
const pickedFile = ref<File | null>(null);
const imageDecoderSupported =
  typeof (window as unknown as { ImageDecoder?: unknown }).ImageDecoder !== "undefined";

/**
 * 自动抽帧的体积预算。
 *
 * 直接卡 L4D2 的 512KB 喷漆上限：超了游戏根本不加载，抽再多帧也没意义。
 * 想要更多帧就换小尺寸 / DXT1，预算会跟着变。
 */
const VTF_BUDGET = 512 * 1024;
const TRANSPORT_BUDGET = 18 * 1024 * 1024; // IPC 传输软上限（base64 前）

/**
 * 是不是动图源。
 *
 * 不能只看 MIME：APNG 在各平台常被报成 `image/png`，部分工具导出的 GIF 干脆没有
 * MIME（空字符串）。所以 MIME 命中或扩展名命中都算。
 */
function isAnimatedFile(file: File | null | undefined): boolean {
  if (!file) return false;
  const t = (file.type || "").toLowerCase();
  if (t === "image/gif" || t === "image/webp" || t === "image/apng" || t === "image/avif") {
    return true;
  }
  return /\.(gif|webp|apng|avif)$/i.test(file.name || "");
}

/**
 * 按文件头推断 MIME。
 *
 * APNG 的字节流就是 PNG，靠 `acTL` 块区分 —— 只要文件里出现 acTL 就按 APNG 报，
 * 解码器才会走多帧路径。
 */
function resolveImageMime(file: File, buf: ArrayBuffer): string {
  const b = new Uint8Array(buf.slice(0, 64));
  const ascii = (from: number, to: number) =>
    String.fromCharCode(...b.subarray(from, Math.min(to, b.length)));
  if (ascii(0, 6) === "GIF87a" || ascii(0, 6) === "GIF89a") return "image/gif";
  if (ascii(0, 4) === "RIFF" && ascii(8, 12) === "WEBP") return "image/webp";
  if (b.length >= 8 && b[0] === 0x89 && ascii(1, 4) === "PNG") {
    // 往后扫 acTL（APNG 的动画控制块），最多扫 64KB
    const scan = new Uint8Array(buf.slice(0, Math.min(buf.byteLength, 65536)));
    const needle = [0x61, 0x63, 0x54, 0x4c]; // "acTL"
    for (let i = 0; i + 3 < scan.length; i += 1) {
      if (scan[i] === needle[0] && scan[i + 1] === needle[1] && scan[i + 2] === needle[2] && scan[i + 3] === needle[3]) {
        return "image/apng";
      }
    }
    return "image/png";
  }
  if (b.length >= 12 && ascii(4, 8) === "ftyp") return "image/avif";
  return file.type || "image/png";
}

/**
 * 单帧 VTF 的数据体积（含 mip 链）。
 *
 * 必须和后端 `vtf_size_estimate` 算得一模一样：DXT 按 4×4 块、mip 到 4×4 止。
 * 之前用「×1.33」近似会少算几十字节，导致「刚好卡在上限」的帧数其实已经超了。
 */
function frameRawBytes(): number {
  const block = SPRAY.format === "dxt1" ? 8 : SPRAY.format === "dxt5" ? 16 : 0;
  const minSide = block ? 4 : 1;
  const levelBytes = (w: number, h: number) =>
    block ? Math.ceil(w / 4) * Math.ceil(h / 4) * block : w * h * (SPRAY.format === "bgr888" ? 3 : 4);
  let w = SPRAY.width;
  let h = SPRAY.height;
  let total = levelBytes(w, h);
  while (SPRAY.mipmaps && (w > minSide || h > minSide)) {
    w = Math.max(minSide, Math.floor(w / 2));
    h = Math.max(minSide, Math.floor(h / 2));
    total += levelBytes(w, h);
  }
  return total;
}

function budgetFrames(): number {
  const per = frameRawBytes();
  if (per <= 0) return 1;
  // 留 128 字节给 VTF 头，避免「刚好等于上限」再超出去
  const px = Math.floor((VTF_BUDGET - 128) / per);
  const tx = Math.floor(TRANSPORT_BUDGET / per);
  return Math.max(1, Math.min(px, tx));
}

/** 从源动画里挑出要抽取的帧下标（自动：按预算均分；手动：起止/步进） */
function chooseIndices(total: number): number[] {
  if (total <= 0) return [];
  if (extractMode.value === "manual") {
    const out: number[] = [];
    let i = manualStart.value;
    let taken = 0;
    while (taken < manualCount.value && i < total) {
      out.push(i);
      taken += 1;
      i += Math.max(1, manualStep.value);
    }
    return out;
  }
  const cap = Math.min(maxFrames.value, budgetFrames(), total);
  const count = Math.max(1, cap);
  const out: number[] = [];
  for (let k = 0; k < count; k += 1) {
    out.push(count === 1 ? 0 : Math.round((k * (total - 1)) / (count - 1)));
  }
  return out;
}

function drawScaled(
  ctx: CanvasRenderingContext2D,
  img: CanvasImageSource,
  iw: number,
  ih: number,
  dw2: number,
  dh2: number,
  fit: "cover" | "contain" | "stretch",
) {
  if (fit === "stretch") {
    ctx.drawImage(img, 0, 0, dw2, dh2);
    return;
  }
  const scale = fit === "cover" ? Math.max(dw2 / iw, dh2 / ih) : Math.min(dw2 / iw, dh2 / ih);
  const dw = iw * scale;
  const dh = ih * scale;
  ctx.drawImage(img, (dw2 - dw) / 2, (dh2 - dh) / 2, dw, dh);
}

function rgbaToBase64(data: Uint8ClampedArray): string {
  let binary = "";
  const chunk = 0x8000;
  for (let i = 0; i < data.length; i += chunk) {
    binary += String.fromCharCode(...data.subarray(i, i + chunk));
  }
  return btoa(binary);
}

/** ImageDecoder 抽帧结果（纯数据，不碰界面状态：批量加图时每张各抽一套） */
type ExtractedFrames = {
  frames: Uint8ClampedArray[];
  keep: boolean[];
  /** 源动画帧率（推不出来为 0） */
  sourceFps: number;
  srcCount: number;
  skipped: number;
};

/** 用 ImageDecoder 抽帧：把每帧画到目标尺寸画布取 RGBA */
async function extractFrames(file: File): Promise<ExtractedFrames> {
  const DecoderCtor = (
    window as unknown as { ImageDecoder: new (init: unknown) => { [k: string]: unknown } }
  ).ImageDecoder;
  // ImageDecoderInit.data 只收 BufferSource，直接传 File（Blob）会抛
  // "Failed to construct 'ImageDecoder': The provided value is not of type ..."
  const buffer = await file.arrayBuffer();
  // APNG 可能被报成 image/png，解码器认 MIME 才好选对解码路径
  const mime = resolveImageMime(file, buffer);
  const dec = new DecoderCtor({ data: buffer, type: mime }) as {
    tracks: { ready: Promise<unknown>; selectedTrack?: { frameCount?: number } };
    decode: (opt: { frameIndex: number }) => Promise<unknown>;
  };
  await dec.tracks.ready;
  const total = dec.tracks.selectedTrack?.frameCount ?? 0;
  const idxs = chooseIndices(total);
  const frames: Uint8ClampedArray[] = [];
  /** 每帧的显示时长（微秒），用来推算源动画帧率 */
  const durations: number[] = [];
  let skipped = 0;
  const cv = document.createElement("canvas");
  cv.width = SPRAY.width;
  cv.height = SPRAY.height;
  const ctx = cv.getContext("2d", { willReadFrequently: true })!;
  for (const idx of idxs) {
    // 单帧损坏（常见于被工具重写过的 GIF）不该拖累整段动画，跳过继续
    let vf:
      | (CanvasImageSource & {
          displayWidth: number;
          displayHeight: number;
          duration?: number;
          close?: () => void;
        })
      | null = null;
    try {
      const res = (await dec.decode({ frameIndex: idx })) as {
        image?: CanvasImageSource & {
          displayWidth: number;
          displayHeight: number;
          duration?: number;
          close?: () => void;
        };
      };
      vf = res.image ?? null;
      if (!vf) throw new Error("帧没有像素数据");
      if (vf.duration && vf.duration > 0) durations.push(vf.duration);
      ctx.clearRect(0, 0, SPRAY.width, SPRAY.height);
      drawScaled(ctx, vf, vf.displayWidth, vf.displayHeight, SPRAY.width, SPRAY.height, SPRAY.fit);
      frames.push(ctx.getImageData(0, 0, SPRAY.width, SPRAY.height).data);
    } catch {
      skipped += 1;
    } finally {
      vf?.close?.();
    }
  }
  // VideoFrame.duration 是微秒：取中位数推源帧率，比用总时长更稳（有些 GIF 首帧延时异常）
  let fps = 0;
  if (durations.length > 0) {
    const sorted = [...durations].sort((a, b) => a - b);
    const mid = sorted[Math.floor(sorted.length / 2)];
    if (mid > 0) fps = Math.min(60, Math.max(1, Math.round(1_000_000 / mid)));
  }
  return { frames, keep: frames.map(() => true), sourceFps: fps, srcCount: total, skipped };
}

/** 重新抽当前选中这张的帧 */
async function extractAnimatedFrames() {
  const item = activeItem.value;
  if (!item || !item.file) return;
  extractBusy.value = true;
  try {
    const r = await extractFrames(item.file);
    if (r.skipped > 0) {
      toast.error(`有 ${r.skipped} 帧解码失败已跳过，实际抽取 ${r.frames.length} 帧`);
    }
    if (r.frames.length === 0) {
      toast.error("这个动图一帧都解不出来，可能文件损坏；换一个 GIF / WebP 试试");
      return;
    }
    item.frames = r.frames;
    item.keep = r.keep;
    item.sourceFps = r.sourceFps;
    item.sourceFrameCount = r.srcCount;
    item.thumb = thumbFromFrames(r.frames, SPRAY.width, SPRAY.height);

    extractedFrames.value = r.frames.slice();
    frameKeep.value = r.keep.slice();
    sourceFps.value = r.sourceFps;
    sourceFrameCount.value = r.srcCount;
    if (!rateDirty.value && r.sourceFps > 0) {
      // 抽帧只是跳过一部分帧，播放节奏仍按源动画的帧率，动画才不会忽快忽慢
      frameRate.value = r.sourceFps;
      item.frameRate = r.sourceFps;
    }
    putFrame(r.frames[0]);
    syncPreviewUrl();
    scheduleMipThumbs();
    await loadPlan();
  } catch (e) {
    toast.error("动图抽帧失败：" + (e instanceof Error ? e.message : String(e)));
    extractedFrames.value = [];
  } finally {
    extractBusy.value = false;
  }
}

function onAnimatedChange(v: boolean) {
  animated.value = v;
  const item = activeItem.value;
  if (item) item.animated = v;
  if (v) {
    maybeExtract();
  } else {
    extractedFrames.value = [];
    if (item) item.keep = [];
    void renderPreview();
    void loadPlan();
  }
}

function maybeExtract() {
  if (animated.value && pickedFile.value && isAnimatedFile(pickedFile.value)) {
    if (imageDecoderSupported) {
      void extractAnimatedFrames();
    } else {
      toast.error("当前运行环境不支持动图抽帧，请改用静态图片");
      extractedFrames.value = [];
    }
  } else {
    extractedFrames.value = [];
    void loadPlan();
  }
}

// 帧率、动图开关、逐帧保留都挂在「当前选中那张」上：改完立刻回写到条目
watch([animated, frameRate], () => {
  const item = activeItem.value;
  if (!item) return;
  item.animated = animated.value;
  item.frameRate = frameRate.value;
  void loadPlan();
});

watch(
  frameKeep,
  (keep) => {
    const item = activeItem.value;
    if (!item || !item.animated) return;
    item.keep = keep.slice();
    void loadPlan();
  },
  { deep: true },
);

/** 列表里任意一张改名 / 改顺序，预估与 VMT 预览都要跟着变 */
watch(
  () => sprayItems.value.map((it) => `${it.name}\u0000${it.label}`).join("\u0001"),
  () => void loadPlan(),
);

/** 关掉工具箱时如果还有半成品暂存，顺手清掉 */
onBeforeUnmount(() => {
  window.removeEventListener("keydown", onDragKeydown);
  unlistenWindowDrop?.();
  unlistenWindowDrop = null;
  document.body.classList.remove("row-dragging");
  clearTimeout(movedTimer);
  if (!spraySession.value) return;
  const session = spraySession.value;
  spraySession.value = "";
  void api.sprayAbort(session).catch(() => {});
});

let planTimer: ReturnType<typeof setTimeout> | undefined;
/** 调用后端 spray_plan，实时刷新 VMT 预览与预估大小（不传像素） */
async function loadPlan() {
  if (planTimer) clearTimeout(planTimer);
  planPending.value = true;
  planTimer = setTimeout(async () => {
    try {
      const list = sprayItems.value;
      const activeFrames = activeItem.value
        ? activeItem.value.animated
          ? keptCountOf(activeItem.value)
          : 1
        : 1;
      // 封面体积也算进总量：JPEG 由 canvas 现场编码，后端只知道字节数
      const coverB64 = !filesMode.value && SPRAY.cover ? coverBase64() : "";
      plan.value = await api.sprayPlan({
        name: sprayNameOf(list[0]?.name ?? SPRAY.name) || SPRAY.name,
        title: SPRAY.title,
        author: SPRAY.author,
        width: SPRAY.width,
        height: SPRAY.height,
        format: SPRAY.format,
        version: SPRAY.version,
        mipmaps: SPRAY.mipmaps,
        shader: SPRAY.shader,
        translucent: SPRAY.translucent,
        ignoreZ: SPRAY.ignoreZ,
        animated: list.some((it) => it.animated && keptCountOf(it) > 1),
        frameRate: activeItem.value?.frameRate ?? frameRate.value,
        frameCount: activeFrames,
        coverBytes: base64Bytes(coverB64),
        vmt: SPRAY.vmt,
        // 空列表时退回单张字段，保证预估卡不会突然空掉
        items: list.length
          ? list.map((it) => ({
              name: sprayNameOf(it.name) || "spray",
              label: it.label,
              frameCount: keptCountOf(it),
              animated: it.animated,
              frameRate: it.frameRate || frameRate.value,
            }))
          : undefined,
      });
    } catch {
      /* 计划预览失败不影响主流程 */
    } finally {
      planPending.value = false;
    }
  }, 120);
}

/**
 * 「材质 VMT」那一行的文案：不生成 / 计算中 / 真实体积，任何时刻都不会出现 0 B。
 *
 * 只有「上一轮的结果是 0」这种不可用的情况才显示「计算中」——
 * 改贴图名之类的输入会让 plan 每 120ms 重算一次，若在途时一律显示「计算中」
 * 这一行会跟着打字不停闪，所以有旧值就先用旧值。
 */
const vmtSizeLabel = computed(() => {
  if (!SPRAY.vmt) return "不生成";
  const cur = plan.value;
  if (!cur) return planPending.value ? "计算中…" : "—";
  if (cur.vmtBytes > 0) return formatBytes(cur.vmtBytes);
  return planPending.value ? "计算中…" : "—";
});

/* ---------- mipmap 链预览 ---------- */

/**
 * 块压缩格式的「最小单位」是 4×4 块，但 mip 链本身不会停在 4×4。
 *
 * VTFLib 的 ComputeMipmapCount 一路算到 1×1（后端 `build_vtf_with_frames` 也是
 * `log2(max(w,h)) + 1` 级），2×2 / 1×1 这两级各占一个完整块 ——
 * DXT5 各 16 B、DXT1 各 8 B。所以 256×256 是 9 级，不是 7 级。
 */

/** 某一级 mip 占多少字节：DXT1 每 4×4 块 8 B、DXT5 16 B，未压缩按 3/4 字节每像素 */
function mipLevelBytes(w: number, h: number): number {
  if (SPRAY.format === "dxt1" || SPRAY.format === "dxt5") {
    return Math.ceil(w / 4) * Math.ceil(h / 4) * (SPRAY.format === "dxt5" ? 16 : 8);
  }
  return w * h * (SPRAY.format === "bgra8888" ? 4 : 3);
}

/** 每一级的分辨率与体积（mip0 在前，跟人看图的顺序一致；文件里是反着存的） */
const mipLevels = computed(() => {
  if (!SPRAY.mipmaps) return [];
  const out: { w: number; h: number; bytes: number }[] = [];
  let w = SPRAY.width;
  let h = SPRAY.height;
  for (;;) {
    out.push({ w, h, bytes: mipLevelBytes(w, h) });
    if (w <= 1 && h <= 1) break;
    w = Math.max(1, Math.floor(w / 2));
    h = Math.max(1, Math.floor(h / 2));
  }
  return out;
});

/** 动图每一帧都带一整条 mip 链，估算总量要乘帧数 */
const mipFrameCount = computed(() => (animated.value ? Math.max(1, keptFrames.value.length) : 1));

/** 逐级缩小后的缩略图（dataURL），让用户直观看到小 mip 有多糊 */
const mipThumbs = ref<string[]>([]);
const MIP_THUMB_SIZE = 88;
let mipThumbTimer: number | undefined;

function buildMipThumbs() {
  const item = activeItem.value;
  const levels = mipLevels.value;
  if (!item || !levels.length || !imageName.value) {
    mipThumbs.value = [];
    return;
  }
  const w = SPRAY.width;
  const h = SPRAY.height;
  // mip0 从条目里存的原始帧取，不读预览画布：画布在切图/抽帧/重绘之间可能
  // 正好是空的，那时点「还原」重建会把十级全画成透明（看着像图丢了）。
  const base = item.frames[0];
  if (!base || base.length !== w * h * 4) {
    mipThumbs.value = [];
    return;
  }
  const source = document.createElement("canvas");
  source.width = w;
  source.height = h;
  source.getContext("2d")?.putImageData(new ImageData(new Uint8ClampedArray(base), w, h), 0, 0);

  const overrides = item.mipOverrides ?? {};
  const thumbs: string[] = [];
  for (const [i, lv] of levels.entries()) {
    let full: HTMLCanvasElement = source;
    if (overrides[i]) {
      // 被替换的级直接用用户挑的那张，不再是 mip0 缩出来的
      const step = document.createElement("canvas");
      step.width = lv.w;
      step.height = lv.h;
      step
        .getContext("2d")
        ?.putImageData(new ImageData(new Uint8ClampedArray(overrides[i]), lv.w, lv.h), 0, 0);
      full = step;
    } else if (lv.w !== w || lv.h !== h) {
      const step = document.createElement("canvas");
      step.width = lv.w;
      step.height = lv.h;
      const sctx = step.getContext("2d");
      if (!sctx) break;
      // 后端每一级都从 mip0 直接重采样，这里也别拿上一级接着缩
      sctx.imageSmoothingQuality = "high";
      sctx.drawImage(source, 0, 0, lv.w, lv.h);
      full = step;
    }
    const k = Math.min(1, MIP_THUMB_SIZE / Math.max(lv.w, lv.h));
    const thumb = document.createElement("canvas");
    thumb.width = Math.max(1, Math.round(lv.w * k));
    thumb.height = Math.max(1, Math.round(lv.h * k));
    thumb.getContext("2d")?.drawImage(full, 0, 0, thumb.width, thumb.height);
    thumbs.push(thumb.toDataURL("image/png"));
  }
  mipThumbs.value = thumbs;
}

/** 点 mip 预览框：挑一张图，按这一级的分辨率缩放后替换 */
async function pickMipOverride(index: number) {
  if (index === 0) return;
  const item = activeItem.value;
  const lv = mipLevels.value[index];
  if (!item || !lv) return;
  const input = document.createElement("input");
  input.type = "file";
  input.accept = IMAGE_ACCEPT;
  input.onchange = async () => {
    const file = input.files?.[0];
    if (!file) return;
    if (!isImageFile(file)) {
      toast.error("这里只收图片：PNG / JPG / WebP / GIF / BMP");
      return;
    }
    try {
      const img = await decodeImage(file);
      const step = document.createElement("canvas");
      step.width = lv.w;
      step.height = lv.h;
      const ctx = step.getContext("2d", { willReadFrequently: true });
      if (!ctx) return;
      ctx.clearRect(0, 0, lv.w, lv.h);
      drawScaled(ctx, img, img.naturalWidth, img.naturalHeight, lv.w, lv.h, SPRAY.fit);
      item.mipOverrides[index] = ctx.getImageData(0, 0, lv.w, lv.h).data;
      scheduleMipThumbs();
      toast.success(`mip ${index} 已换成 ${file.name}（${lv.w}×${lv.h}）`);
    } catch {
      toast.error("这张图片读不出来，换一张 PNG / JPG 试试");
    }
  };
  input.click();
}

/** 还原某一级：删掉覆盖图，写包时重新从 mip0 缩 */
function clearMipOverride(index: number) {
  const item = activeItem.value;
  if (!item || !item.mipOverrides[index]) return;
  delete item.mipOverrides[index];
  scheduleMipThumbs();
}

/** 打包时把覆盖图按级别交给后端 */
function mipOverridePayload(item: SprayItem) {
  return Object.entries(item.mipOverrides)
    .filter(([level, data]) => Number(level) > 0 && data?.length)
    .map(([level, data]) => ({ level: Number(level), rgba: rgbaToBase64(data) }));
}

/** 画布重绘 / 换图 / 改格式都异步发生，攒一下再一次性生成十几张小图 */
function scheduleMipThumbs() {
  if (mipThumbTimer) window.clearTimeout(mipThumbTimer);
  mipThumbTimer = window.setTimeout(buildMipThumbs, 120);
}

watch(
  () => [
    SPRAY.mipmaps,
    SPRAY.format,
    SPRAY.width,
    SPRAY.height,
    SPRAY.fit,
    imageName.value,
    animated.value,
    keptFrames.value.length,
  ],
  scheduleMipThumbs,
);

// 改尺寸/缩放方式：动图要重新抽帧；静态重画预览 + 刷新计划
/**
 * 只有「会改变像素数据」的选项才需要重新抽帧：尺寸和缩放方式。
 *
 * 像素格式 / mipmap 只影响写出时的体积，重抽会让「抽帧数按 512KB 预算反推」
 * 自动跟着变，结果换 DXT1 帧数翻倍、总体积还是 512KB，看起来像没变。
 * 不重抽就能直观看到「同样的帧，压缩后更小」。
 */
/**
 * 尺寸 / 缩放方式变了：列表里每一张都要按新设置重出帧。
 *
 * 静态图重画一次就够（很快）；动图得重新抽帧——抽帧本身就带缩放，
 * 不重抽的话帧还是老尺寸，打出来的 VTF 会直接对不上包里的尺寸声明。
 */
let rerendering = false;
async function rerenderAll() {
  if (rerendering) return;
  const list = sprayItems.value;
  if (!list.length) {
    await renderPreview();
    await loadPlan();
    return;
  }
  rerendering = true;
  try {
    for (const it of list) {
      if (!it.image) continue;
      if (it.animated && it.file && imageDecoderSupported) {
        try {
          const r = await extractFrames(it.file);
          if (r.frames.length) {
            it.frames = r.frames;
            it.keep = r.keep;
            it.sourceFps = r.sourceFps;
            it.sourceFrameCount = r.srcCount;
          }
        } catch {
          /* 单张抽帧失败就保留原帧，生成时后端会按尺寸报错而不是静默出错 */
        }
      } else {
        renderItemFrames(it);
      }
      it.thumb = thumbFromFrames(it.frames, SPRAY.width, SPRAY.height);
    }
  } finally {
    rerendering = false;
  }
  const active = activeItem.value;
  if (active) hydrate(active);
  await renderPreview();
  await loadPlan();
}

watch(
  () => [SPRAY.width, SPRAY.height, SPRAY.fit],
  () => {
    void rerenderAll();
  },
);

// 覆盖图是按当时那一级的分辨率裁好的，主尺寸一改就对不上了
watch(
  () => [SPRAY.width, SPRAY.height],
  () => {
    let cleared = 0;
    for (const it of sprayItems.value) {
      cleared += Object.keys(it.mipOverrides).length;
      it.mipOverrides = {};
    }
    if (cleared) toast.info("主尺寸已改，之前替换的 mip 图已清除");
  },
);

// 其它设置变化：只刷新 VMT 预览与预估大小
watch(
  () => [
    SPRAY.name,
    SPRAY.title,
    SPRAY.author,
    SPRAY.version,
    SPRAY.format,
    SPRAY.mipmaps,
    SPRAY.shader,
    SPRAY.translucent,
    SPRAY.ignoreZ,
    SPRAY.cover,
    SPRAY.vmt,
    SPRAY.output,
    animated.value,
    frameRate.value,
    maxFrames.value,
    manualStart.value,
    manualCount.value,
    manualStep.value,
    extractedFrames.value.length,
    keptFrames.value.length,
  ],
  () => {
    void loadPlan();
  },
);

// 逐帧挑选变化：预览换成第一个保留下来的帧，所见即所得
watch(
  () => frameKeep.value.slice(),
  () => {
    const first = keptFrames.value[0];
    const canvas = canvasRef.value;
    if (!first || !canvas) return;
    if (canvas.width !== SPRAY.width) canvas.width = SPRAY.width;
    if (canvas.height !== SPRAY.height) canvas.height = SPRAY.height;
    canvas.getContext("2d", { willReadFrequently: true })?.putImageData(
      imageDataOf(first, SPRAY.width, SPRAY.height),
      0,
      0,
    );
    syncPreviewUrl();
  },
);

/* ===================== VPK ===================== */
const vpkPath = ref("");
const vpk = ref<VpkSummary | null>(null);
const vpkBusy = ref<"" | "open" | "extract">("");
const expanded = ref<Record<string, boolean>>({});
/** 结构树筛选关键字：按路径片段匹配（文件名最常用，带上目录也能定位） */
const vpkFilter = ref("");
/** 封包表单已独立成弹窗，这里只管它的开关；表单状态在 VpkPackDialog 内部 */
const packOpen = ref(false);
const vpkEntry = ref<VpkEntryView | null>(null);
const vpkEntryLoading = ref(false);
/** 正在读的那个文件：路径 + 目录树里的大小，给右侧骨架用（读取期间 entry 还是 null） */
const vpkPending = ref<{ path: string; size: number } | null>(null);

/**
 * 结构树的滚动位置。
 *
 * 页签是 `v-if` 切的：从 VPK 切到 VTF 看一眼再切回来，整块 DOM 重建，
 * 树会回到顶部——大包刚翻到 `vgui/maps`，回来又得重新拖一遍。
 * 这里把 scrollTop 记在内存里，切回 VPK 时再放回去。
 */
const vpkCardEl = ref<HTMLElement | null>(null);
const treeScroll = ref(0);

function onTreeScroll(event: Event) {
  treeScroll.value = (event.target as HTMLElement).scrollTop;
}

watch(tab, async (next) => {
  if (next !== "vpk") return;
  // 等这一帧渲染完，树才重新存在
  await nextTick();
  const tree = vpkCardEl.value?.querySelector<HTMLElement>(".tree");
  // 0 不用管：新树本来就是顶格
  if (tree && treeScroll.value) tree.scrollTop = treeScroll.value;
});

/** 点树里的文件：内容读到右侧的预览面板（addoninfo.txt 会解析成键值表） */
/** 右侧预览区里正在看的 .vtf（不在抽屉里，也不跳页签） */
const inlineVtfPath = ref<string | null>(null);
const showingVtf = computed(() => !!inlineVtfPath.value);
/** 结构树高亮：普通文件看 vpkEntry，.vtf 看它自己的那条 */
const activePath = computed(() => vpkEntry.value?.path ?? inlineVtfPath.value ?? "");

/** 当前预览的是不是 sound.cache：标题栏给一个跳到「音效缓存」分析页的入口 */
const isSoundCacheEntry = computed(() => /(^|\/)sound\.cache$/i.test(activePath.value));
/** 跳转到「音效缓存」时带的 VPK 来源（包路径 + 条目） */
const soundCachePreset = ref<{ vpk: { path: string; entry: string }; seq: number } | null>(null);

function openSoundCacheTab() {
  if (!vpk.value || !isSoundCacheEntry.value) return;
  soundCachePreset.value = {
    vpk: { path: vpk.value.path, entry: activePath.value },
    seq: (soundCachePreset.value?.seq ?? 0) + 1,
  };
  tab.value = "soundcache";
}

async function openEntry(node: VpkTreeNode) {
  if (node.kind === "dir") {
    toggle(node.path);
    return;
  }
  if (!vpk.value) return;

  // .vtf 在右侧预览区里拆：不再跳到「VTF 解析」页签，也不用回头再找回这个包
  if (/\.vtf$/i.test(node.path)) {
    vpkEntryLoading.value = false;
    vpkEntry.value = null;
    vpkPending.value = null;
    inlineVtfPath.value = node.path;
    vtfSource.value = { kind: "vpk", vpk: vpk.value.path, entry: node.path };
    return;
  }

  inlineVtfPath.value = null;
  vpkEntryLoading.value = true;
  vpkEntry.value = null;
  vpkPending.value = { path: node.path, size: node.size };
  try {
    vpkEntry.value = await api.vpkEntryRead(vpk.value.path, node.path);
  } catch (err) {
    toast.error(toMessage(err));
    vpkEntryLoading.value = false;
  } finally {
    vpkEntryLoading.value = false;
    vpkPending.value = null;
  }
}

/* ---------- 结构树右键菜单：导出 / 复制 CRC ---------- */
const treeMenu = ref<{ x: number; y: number; items: ContextMenuItem[] } | null>(null);

/** VPK 里的文件名（取路径最后一段），当导出对话框的默认文件名 */
function baseName(path: string): string {
  return path.split(/[\\/]/).filter(Boolean).pop() ?? path;
}

/** 导出耗时：短操作显示毫秒，超过 1 分钟沿用项目的时长写法 */
function formatElapsed(ms: number): string {
  if (ms < 1000) return `${Math.max(1, Math.round(ms))}ms`;
  if (ms < 60000) return `${(ms / 1000).toFixed(ms < 10000 ? 1 : 0)}s`;
  return formatDuration(ms / 1000);
}

/** 导出单个文件：保存对话框定完整路径（可改名），走 vpk_extract_entry 原样落盘 */
async function exportTreeNodeFile(node: VpkTreeNode) {
  if (!vpk.value) return;
  try {
    const { save } = await import("@tauri-apps/plugin-dialog");
    const target = await save({
      title: `导出 ${node.name}`,
      defaultPath: baseName(node.path),
      filters: [{ name: "原文件", extensions: ["*"] }],
    });
    if (!target) return;
    const t0 = performance.now();
    const bytes = await api.vpkExtractEntry(vpk.value.path, node.path, target);
    const elapsed = formatElapsed(performance.now() - t0);
    toast.success(`已导出 ${formatBytes(bytes)} · 耗时 ${elapsed} → ${target}`);
  } catch (err) {
    toast.error(toMessage(err));
  }
}

/** 导出整个目录：选一个目标文件夹，里面的文件按包内相对路径原样写出 */
async function exportTreeNodeDir(node: VpkTreeNode) {
  if (!vpk.value) return;
  const outDir = await pickDirectory(`导出目录「${node.name}」到（保留包内路径）`);
  if (!outDir) return;
  try {
    const t0 = performance.now();
    const result = await api.vpkExtractTree(vpk.value.path, node.path, outDir);
    const elapsed = formatElapsed(performance.now() - t0);
    toast.success(
      `已导出 ${result.files} 个文件（${formatBytes(result.bytes)}）· 耗时 ${elapsed} → ${result.outDir}`,
    );
  } catch (err) {
    toast.error(toMessage(err));
  }
}

/** 复制条目在 VPK 包内的完整路径（结构树里只显示末段，看不全） */
async function copyNodePath(node: VpkTreeNode) {
  const ok = await copyText(node.path);
  if (ok) toast.success("已复制包内路径");
  else toast.error("复制失败：当前窗口没有剪贴板权限");
}

/** 复制 CRC32 到剪贴板；格式跟树里显示的一致（8 位大写十六进制） */
async function copyNodeCrc(node: VpkTreeNode) {
  if (!node.crc) {
    toast.info("这个条目没有 CRC（打包时填的是 0）");
    return;
  }
  try {
    await navigator.clipboard.writeText(formatCrc(node.crc));
    toast.success(`已复制 CRC ${formatCrc(node.crc)}`);
  } catch {
    toast.error("复制失败：当前窗口没有剪贴板权限");
  }
}

/** 预览卡「导出」的防连点：导出期间按钮禁用，避免重复写盘 */
const exportingEntry = ref(false);

/** 预览卡顶部的「导出」：导出当前正在看的那一条（VTF / 普通文件都走这里） */
async function exportActiveEntry() {
  if (!vpk.value || !activePath.value || exportingEntry.value) return;
  const path = activePath.value;
  try {
    const { save } = await import("@tauri-apps/plugin-dialog");
    const target = await save({
      title: "导出文件",
      defaultPath: baseName(path),
      filters: [{ name: "原文件", extensions: ["*"] }],
    });
    if (!target) return;
    exportingEntry.value = true;
    const t0 = performance.now();
    const bytes = await api.vpkExtractEntry(vpk.value.path, path, target);
    const elapsed = formatElapsed(performance.now() - t0);
    toast.success(`已导出 ${formatBytes(bytes)} · 耗时 ${elapsed} → ${target}`);
  } catch (err) {
    toast.error(toMessage(err));
  } finally {
    exportingEntry.value = false;
  }
}

/**
 * 预览卡「复制原文 / 复制 JSON」（按钮在标题行，和导出、清空排一起）。
 *
 * 复制的是后端这次读出来的那份内容：超过 64 KB 的文本在 `entry.text` 里本来
 * 就被截断了（`truncated`），和界面上看到的一致，要全文请用「导出」。
 */
async function copyPreview(kind: "text" | "json") {
  const text = kind === "json" ? vpkEntry.value?.json : vpkEntry.value?.text;
  if (!text) return;
  if (await copyText(text)) toast.success(kind === "json" ? "已复制 JSON" : "已复制原文");
  else toast.error("复制失败：当前窗口没有剪贴板权限");
}

/** 预览卡「复制 ▸」的菜单（跟结构树右键同一个 ContextMenu，只是挂在按钮下面） */
const copyMenu = ref<{ x: number; y: number; items: ContextMenuItem[] } | null>(null);

function openCopyMenu(event: MouseEvent) {
  const entry = vpkEntry.value;
  if (!entry?.text) return;
  const rect = (event.currentTarget as HTMLElement).getBoundingClientRect();
  const items: ContextMenuItem[] = [
    {
      key: "copy-text",
      label: "复制原文",
      icon: "copy",
      // 超过 64 KB 的文本后端只给了前 64 KB，这里明说，别让人以为复制了全文
      hint: entry.truncated ? "只到前 64 KB" : formatBytes(entry.bytes),
      action: () => void copyPreview("text"),
    },
  ];
  if (entry.json) {
    items.push({
      key: "copy-json",
      label: "复制 JSON",
      icon: "copy",
      hint: "按结构生成",
      action: () => void copyPreview("json"),
    });
  }
  copyMenu.value = { x: rect.left, y: rect.bottom + 6, items };
}

function onTreeMenu(node: VpkTreeNode, event: MouseEvent) {
  const items: ContextMenuItem[] = [
    {
      key: "export",
      label: "导出",
      icon: "download",
      hint: node.kind === "file" ? baseName(node.path) : `${node.children.length} 项`,
      action: () => (node.kind === "file" ? exportTreeNodeFile(node) : exportTreeNodeDir(node)),
    },
    { key: "divider", label: "", divider: true },
    {
      key: "path",
      label: "复制包内路径",
      icon: "link",
      action: () => copyNodePath(node),
    },
  ];
  if (node.kind === "file") {
    items.push({
      key: "crc",
      label: "复制 CRC 值",
      icon: "copy",
      hint: node.crc ? formatCrc(node.crc) : "无",
      disabled: !node.crc,
      action: () => copyNodeCrc(node),
    });
  }
  treeMenu.value = { x: event.clientX, y: event.clientY, items };
}

/** 预览区里只画图，想看 mip / 帧 / 标志位就去 VTF 解析页（vtfSource 已经带过去了） */
function openVtfTab() {
  if (!showingVtf.value) return;
  tab.value = "vtf";
}

/** 「VTF 解析」里点关闭：来源清空，右侧那栏内联预览也收掉，两边一起回到未打开状态 */
function closeVtf() {
  vtfSource.value = null;
  inlineVtfPath.value = null;
}

function closeEntry() {
  vpkEntry.value = null;
  vpkEntryLoading.value = false;
  vpkPending.value = null;
  inlineVtfPath.value = null;
}

/**
 * VPK 页「关闭当前」：把这一页重置到刚打开时的初始状态。
 *
 * 要清的不只是 `vpk`：结构树的展开 / 筛选 / 滚动位置、右侧预览的文件与内联
 * VTF、还有 VTF 解析页沿用同一份来源。少清一样，下次打开别的包就会带着上一包的
 * 残留——比如筛选词还在，新包看着像「里头没这个文件」。
 */
function closeVpk() {
  if (!vpk.value && !showingVtf.value && !vpkEntry.value) return;
  vpk.value = null;
  vpkPath.value = "";
  expanded.value = {};
  vpkFilter.value = "";
  filterClosed.value = new Set();
  treeScroll.value = 0;
  vtfSource.value = null;
  closeEntry();
}

/** 结构树每行的图标：图片 / 音效能预览，先在这里给出提示，不用点开才知道 */
const IMAGE_EXT = /\.(jpe?g|png|gif|webp|bmp)$/i;
const AUDIO_EXT = /\.(wav|mp3|ogg|mid|midi|flac)$/i;

function nodeIcon(node: VpkTreeNode): "arrowDown" | "image" | "play" | "file" {
  if (node.kind === "dir") return "arrowDown";
  if (IMAGE_EXT.test(node.path)) return "image";
  if (AUDIO_EXT.test(node.path)) return "play";
  return "file";
}

async function openVpk() {
  const picked = await pickFile("选择 VPK 文件", [{ name: "Valve Pak", extensions: ["vpk"] }]);
  if (!picked) return;
  await loadVpk(picked);
}

async function loadVpk(path: string): Promise<boolean> {
  vpkBusy.value = "open";
  try {
    vpk.value = await api.vpkSummary(path);
    vpkPath.value = path;
    expanded.value = {};
    // 上一个包的筛选词对新包没意义，留着只会让人以为「包里没东西」
    vpkFilter.value = "";
    // 换了包就得从顶上开始看，别把上一个包的位置带过来
    treeScroll.value = 0;
    closeEntry();
    // 默认全部收起：几千个文件的包全展开会卡，先给个概览
    return true;
  } catch (err) {
    toast.error(toMessage(err));
    return false;
  } finally {
    vpkBusy.value = "";
  }
}

/**
 * 「原版路径」页点 VPK 来源的定位按钮：切到 VPK 页签、打开那个包、
 * 展开到目标文件并选中预览。
 *
 * 结构树默认全部收起，不把上级目录逐级展开的话，树里根本看不到这一行。
 */
async function openVpkEntry(payload: { vpk: string; entry: string }) {
  tab.value = "vpk";
  await nextTick();
  if (!(await loadVpk(payload.vpk))) return;
  const root = vpk.value?.root;
  if (!root) return;
  const want = payload.entry.replace(/\\/g, "/").toLowerCase();
  const findFile = (node: VpkTreeNode): VpkTreeNode | null => {
    if (node.kind === "file") return node.path.toLowerCase() === want ? node : null;
    for (const child of node.children) {
      const hit = findFile(child);
      if (hit) return hit;
    }
    return null;
  };
  const found = findFile(root);
  if (!found) {
    toast.info(`这个 VPK 里没有 ${payload.entry}，可能被更高优先级的来源盖掉了`);
    return;
  }
  // 目录节点的 path 就是各级前缀（materials / materials/vgui），逐级展开
  const parts = found.path.split("/");
  const open: Record<string, boolean> = { ...expanded.value };
  for (let i = 1; i < parts.length; i += 1) open[parts.slice(0, i).join("/")] = true;
  expanded.value = open;
  await nextTick();
  const row = [
    ...(vpkCardEl.value?.querySelectorAll<HTMLElement>(".tree-row") ?? []),
  ].find((el) => el.dataset.path === found.path);
  row?.scrollIntoView({ block: "center" });
  void openEntry(found);
}

async function extractVpk() {
  if (!vpk.value) return;
  const dir = await pickDirectory("选择解包位置（会在其中新建一个以 VPK 命名的文件夹）");
  if (!dir) return;

  // 在用户选中的目录下再建一层以 VPK 文件名命名的文件夹，
  // 这样解包出来的 materials/、scripts/ 不会和目录里原有的东西混在一起。
  const vpkPath = vpk.value.path;
  const stem = vpkPath.split(/[\\/]/).pop()?.replace(/\.vpk$/i, "") || "vpk_extract";
  const sep = dir.includes("\\") ? "\\" : "/";
  const outDir = dir.replace(/[\\/]+$/, "") + sep + stem;

  vpkBusy.value = "extract";
  try {
    const result = await api.vpkExtract(vpkPath, outDir);
    // 右下角明确告知解包落点，并在资源管理器里弹出这个文件夹
    toast.success(`已解包 ${result.files} 个文件（${formatBytes(result.bytes)}）\n路径：${outDir}`);
    void api.openPath(outDir).catch(() => {});
    if (result.conflicts.length) {
      const head = result.conflicts.slice(0, 3).join("、");
      const more = result.conflicts.length > 3 ? " …" : "";
      toast.error(
        `有 ${result.conflicts.length} 个条目与前面的只差大小写，磁盘上是同一个文件，只保留了先出现的那份：${head}${more}`,
      );
    }
  } catch (err) {
    toast.error(toMessage(err));
  } finally {
    vpkBusy.value = "";
  }
}

/** 筛选关键字（小写）；空串表示没在筛选 */
const filterQuery = computed(() => vpkFilter.value.trim().toLowerCase());
/** 筛选态里手动收起的目录：默认整条链展开，点一下才收 */
const filterClosed = ref<Set<string>>(new Set());

function toggle(path: string) {
  // 筛选态下另有一套展开状态：清空筛选要能回到原来记着的折叠位置，两套不能混着改
  if (filterQuery.value) {
    const next = new Set(filterClosed.value);
    if (next.has(path)) next.delete(path);
    else next.add(path);
    filterClosed.value = next;
    return;
  }
  expanded.value = { ...expanded.value, [path]: !expanded.value[path] };
}

/** 收集所有还有子目录的目录路径（「全部展开」用） */
const expandablePaths = computed(() => {
  const out: string[] = [];
  const walk = (node: VpkTreeNode) => {
    if (node.kind !== "dir") return;
    if (node.children.length) out.push(node.path);
    for (const child of node.children) walk(child);
  };
  if (vpk.value) walk(vpk.value.root);
  return out;
});

function expandAll() {
  const next: Record<string, boolean> = {};
  for (const path of expandablePaths.value) next[path] = true;
  expanded.value = next;
}

function collapseAll() {
  expanded.value = {};
}

const allExpanded = computed(
  () =>
    expandablePaths.value.length > 0 &&
    expandablePaths.value.every((path) => expanded.value[path]),
);

/**
 * 筛选结果。
 *
 * `keep` 是「要显示的行」（命中的文件 + 它所有的上级目录），`files` 只数文件。
 * 大包两万多个文件，每次输入都整树走一遍，但只是字符串包含判断，
 * 比逐行递归渲染便宜得多；真正贵的树行渲染由 keep 挡在外面。
 */
const filterHits = computed(() => {
  const q = filterQuery.value;
  if (!q) return { keep: null as Set<string> | null, files: 0 };
  const keep = new Set<string>();
  let files = 0;
  const walk = (node: VpkTreeNode): boolean => {
    if (node.kind === "file") {
      if (!node.path.toLowerCase().includes(q)) return false;
      keep.add(node.path);
      files += 1;
      return true;
    }
    let any = false;
    for (const child of node.children) if (walk(child)) any = true;
    if (any) keep.add(node.path);
    return any;
  };
  if (vpk.value) walk(vpk.value.root);
  return { keep, files };
});

/** 树拍平成可见行，避免递归组件 */
const treeRows = computed(() => {
  const rows: { node: VpkTreeNode; depth: number; expandable: boolean }[] = [];
  const keep = filterHits.value.keep;
  const walk = (node: VpkTreeNode, depth: number) => {
    if (depth > 0) {
      rows.push({ node, depth, expandable: node.kind === "dir" && node.children.length > 0 });
    }
    // 筛选时命中的分支默认全展开：这时要看的是搜索结果，不该被记忆里的折叠状态挡住；
    // 想收起来就在树上点一下，收起记录在 filterClosed 里
    const open = keep
      ? !filterClosed.value.has(node.path)
      : depth === 0 || !!expanded.value[node.path];
    if (node.kind === "dir" && open) {
      for (const child of node.children) {
        if (keep && !keep.has(child.path)) continue;
        walk(child, depth + 1);
      }
    }
  };
  if (vpk.value) walk(vpk.value.root, 0);
  return rows;
});

/** 换了关键字就从树顶重新看，别停在上一份结果滚到的位置 */
watch(filterQuery, async () => {
  filterClosed.value = new Set();
  treeScroll.value = 0;
  await nextTick();
  const tree = vpkCardEl.value?.querySelector<HTMLElement>(".tree");
  if (tree) tree.scrollTop = 0;
});

/**
 * 每个目录下所有文件的大小之和。
 *
 * 大包里几千个文件，逐行递归会很卡，所以按 path 一次性算好缓存住。
 */
const dirBytes = computed(() => {
  const map = new Map<string, number>();
  const walk = (node: VpkTreeNode): number => {
    if (node.kind === "file") return node.size;
    let sum = 0;
    for (const child of node.children) sum += walk(child);
    map.set(node.path, sum);
    return sum;
  };
  if (vpk.value) walk(vpk.value.root);
  return map;
});

/* ===================== 服务器 ===================== */

const region = ref("asia");
const servers = ref<ServerInfo[]>([]);
const serverBusy = ref(false);
const serverError = ref<string | null>(null);
const manualAddr = ref("");

/* ---------- 上次拉到的列表 ---------- */

/**
 * 服务器列表落一份本地缓存，进页面先把表铺出来。
 *
 * 中转拉一次要十几秒，冷启动时页面是一片空白（只剩「搜索中…」），「已屏蔽 / 黑名单」
 * 这些按列表推出来的页签更是空的。缓存之后：一进页面就有表，「全部」是上次那批服，
 * 「已屏蔽」按当前规则重算命中，「黑名单」把名单完整列出来，不依赖这次搜没搜。
 *
 * 只是缓存，不是真数据：解析失败、配额满、字段缺失都当「没有缓存」，绝不让它挡住搜索。
 */
const SERVER_CACHE_KEY = "saferoom.servers.last";
/** 结构变了就换版本号，旧缓存自动作废（宁可重搜一次，也别拿老字段去渲染） */
const SERVER_CACHE_VER = 2;
/** 这份列表是什么时候真的从网络拿到的；null = 没有缓存或从没成功过 */
const serverCacheAt = ref<number | null>(null);

interface ServerCacheFile {
  ver: number;
  savedAt: number;
  region: string;
  list: ServerInfo[];
}

function loadServerCache(): ServerCacheFile | null {
  try {
    const raw = localStorage.getItem(SERVER_CACHE_KEY);
    if (!raw) return null;
    const data = JSON.parse(raw) as ServerCacheFile;
    if (data?.ver !== SERVER_CACHE_VER || !Array.isArray(data.list) || !data.list.length) return null;
    return data;
  } catch {
    return null;
  }
}

/** 这批数据是不是刚从网络拿的：落盘时据此决定要不要更新「上次获取」时间 */
let cacheFresh = false;
let cacheTimer: number | undefined;

function persistServerCache() {
  cacheTimer = undefined;
  if (!servers.value.length) return;
  if (cacheFresh) {
    serverCacheAt.value = Date.now();
    cacheFresh = false;
  }
  const payload: ServerCacheFile = {
    ver: SERVER_CACHE_VER,
    savedAt: serverCacheAt.value ?? Date.now(),
    region: region.value,
    // 列表已经带着 `blockedBy`（页签归属），缓存下来才能离线也分得清三档
    list: servers.value,
  };
  try {
    localStorage.setItem(SERVER_CACHE_KEY, JSON.stringify(payload));
  } catch {
    // 配额满（选了「不分页」一次上万台）就放弃缓存，下次进页面重新搜一遍，别让缓存把功能拖挂
  }
}

// 列表任何变化都落盘，但合并成一次：整页刷新 / 单条刷新会连着改很多行
watch(servers, () => {
  if (cacheTimer) window.clearTimeout(cacheTimer);
  cacheTimer = window.setTimeout(persistServerCache, 900);
});

/** 网络刚回来的那一批：落盘时把「上次获取」时间刷成现在 */
function markCacheFresh() {
  cacheFresh = true;
}

/** 上次获取时间的展示文案（本地时区，年月日 + 时分） */
const cacheStamp = computed(() => {
  const at = serverCacheAt.value;
  if (!at) return "";
  const d = new Date(at);
  const pad = (n: number) => String(n).padStart(2, "0");
  return `${d.getMonth() + 1}-${pad(d.getDate())} ${pad(d.getHours())}:${pad(d.getMinutes())}`;
});

/* 区域存在设置里（设置页那一项就是同一份值）。这里双向：设置变了同步过来，
   在工具箱里换区也静默存回去——下次启动还是你上次看的那个区。 */
watch(
  () => settings.value?.serverRegion,
  (next) => {
    // 配置里可能留着老版本的 key，认不出来就退回亚洲，别把 0xFF 当成地区传下去
    if (next && next !== region.value) {
      region.value = SERVER_REGIONS.some((r) => r.key === next) ? next : "asia";
    }
  },
  { immediate: true },
);

/* 一次往 DOM 里塞多少行由设置页的「服务器列表分页大小」决定：上万行全渲染会明显卡顿，
   所以默认 200 行、其余点按钮续；设成「不分页」就一次全给。
   （条数不用传：中转固定给满 10000，客户端只管区域。） */
const FALLBACK_PAGE_SIZE = 200;
/** 设置里的一页台数；`0`（或读不到设置）当默认，`Infinity` 表示不分页 */
const pageSize = computed(() => {
  const n = settings.value?.serverPageSize ?? FALLBACK_PAGE_SIZE;
  return n > 0 ? n : Number.POSITIVE_INFINITY;
});
/** 一次「再显示」追加多少台；不分页时按钮根本不出现，这里只是给个有限值兜住 */
const pageStep = computed(() =>
  Number.isFinite(pageSize.value) ? pageSize.value : FALLBACK_PAGE_SIZE,
);
/** 已放出行数；初值 Infinity，watch immediate 会立刻按设置纠正 */
const shownRows = ref(Number.POSITIVE_INFINITY);
watch(pageSize, (n) => (shownRows.value = n), { immediate: true });

/**
 * 一次刷新最多探多少台。
 *
 * A2S 得等超时才认「这台没了」，32 并发下 600 台也要十几二十秒；设成不分页时
 * 当前页可能有上万行，全探会把「搜完自动补一遍」拖成十几分钟。超出的部分
 * 等点「再显示」放出来后再刷。
 */
const REFRESH_CAP = 600;

/** 换区域：立刻重搜一次，并静默存进设置（下次启动还是这个区） */
async function changeRegion(next: string) {
  region.value = next;
  void saveUiPrefs({ serverRegion: next });
  await browseServers();
}

function onRegionChange(event: Event) {
  void changeRegion((event.target as HTMLSelectElement).value);
}

async function browseServers() {
  if (serverBusy.value) return;
  serverBusy.value = true;
  serverError.value = null;
  try {
    servers.value = await api.browseServers(region.value);
    markCacheFresh();
    // 新搜出来的列表自带「有没有响应」的信息，上一轮的沉底名单作废
    deadAddrs.value = new Set();
    shownRows.value = pageSize.value;
    if (!servers.value.length) serverError.value = "没有查到在线的服务器";
  } catch (err) {
    serverError.value = toMessage(err);
    servers.value = [];
  } finally {
    serverBusy.value = false;
  }
  // 中转给的列表只有名字和地址，人数 / 地图 / 延迟要靠 A2S 补一遍：
  // 列表一到就自己跑，不用再让人点一次「刷新」（静默，不弹成功提示）
  if (servers.value.length) void refreshRows({ quiet: true });
}

async function queryManual() {
  const addr = manualAddr.value.trim();
  if (!addr) {
    toast.error("填一个 ip:端口");
    return;
  }
  try {
    const found = await api.queryServers([addr]);
    servers.value = [...found, ...servers.value.filter((s) => s.addr !== found[0]?.addr)];
    toast.success(`已查询 ${found.length} 台服务器`);
  } catch (err) {
    toast.error(toMessage(err));
  }
}

/* ---------- 收藏的服务器 ---------- */

/**
 * 列表页签：全部 / 收藏 / 已屏蔽 / 黑名单。
 *
 * 后两个都来自后端随行返回的 `blockedBy`，区别只在规则类型：
 * - 「已屏蔽」是**规则顺手挡掉**的（地址 / 服务器名 / 地图），没有手动入口——
 *   想挡某台就去「屏蔽」里加规则，列表跟着变，不维护第二份状态
 * - 「黑名单」是**用户明确拉黑**的单台（kind = "black"），行内一键加删
 *
 * 仍然只有一份规则数据，所以「屏蔽列表」里改规则这里立刻跟着变，不存在两处状态要对齐。
 */
type ServerTab = "all" | "fav" | "shielded" | "black";
const serverTab = ref<ServerTab>("all");
const favorites = ref<string[]>([]);
const favBusy = ref(false);

watch(
  () => settings.value?.favoriteServers,
  (list) => {
    favorites.value = [...(list ?? [])];
  },
  { immediate: true },
);

async function toggleFav(addr: string) {
  try {
    favorites.value = await api.toggleFavorite(addr);
    if (settings.value) {
      settings.value = { ...settings.value, favoriteServers: favorites.value };
    }
  } catch (err) {
    toast.error(toMessage(err));
  }
}

/**
 * 已拉黑的地址集合（含只写 IP 的条目）。
 *
 * 黑名单是独立的一份数据（`settings.serverBlacklist`），不再混在屏蔽规则里：
 * 拉黑一台不会在「规则」弹窗里多出一条，改规则也不会动到黑名单。
 * 「已屏蔽」和「黑名单」仍然互斥：拉黑的服务器只出现在黑名单里。
 */
const blackAddrs = computed(() => {
  const set = new Set<string>();
  for (const raw of settings.value?.serverBlacklist ?? []) {
    const value = raw.trim().toLowerCase();
    if (value) set.add(value);
  }
  return set;
});

/** 地址里的 IP 部分（`1.2.3.4:27015` → `1.2.3.4`），黑名单可以只写 IP */
function ipOf(addr: string): string {
  const text = addr.trim().toLowerCase();
  return text.includes(":") ? text.slice(0, text.lastIndexOf(":")) : text;
}

/** 这台是否在黑名单里：完整地址或单独的 IP 命中都算 */
function isBlacklisted(server: ServerInfo): boolean {
  const addr = server.addr.trim().toLowerCase();
  return blackAddrs.value.has(addr) || blackAddrs.value.has(ipOf(addr));
}

/** 只有地址、没有任何实测数据的占位行：收藏/黑名单里还没探过、也不在列表里的那几条 */
function placeholderServer(addr: string): ServerInfo {
  return {
    addr,
    name: "（未响应）",
    map: "",
    game: "",
    players: 0,
    maxPlayers: 0,
    bots: 0,
    pingMs: 0,
    vac: false,
    password: false,
    version: "",
    dedicated: "",
    os: "",
    keywords: null,
    pinged: false,
    online: false,
  };
}

const shieldedRows = computed(() =>
  servers.value.filter((s) => {
    if (!s.blockedBy || s.blockedBy.kind === "black") return false;
    // 既然被明确拉黑，就不该再以「被规则屏蔽」的身份出现在另一个页签里
    return !isBlacklisted(s);
  }),
);

/**
 * 黑名单行 = 列表里命中的 + 名单里没命中的。
 *
 * 只从 `servers` 里筛的话，页签等于「这次搜到的黑名单」，没搜到 / 早已下线的那些就
 * 凭空消失了——名单是真的，列表只是缓存。所以命中列表的先按原样出，剩下的按名单
 * 补占位行（能直连、能移出），页签才等于「我拉黑过谁」。
 */
const blackRows = computed(() => {
  const out: ServerInfo[] = [];
  const seen = new Set<string>();
  const remember = (s: ServerInfo) => {
    const addr = s.addr.trim().toLowerCase();
    seen.add(addr);
    seen.add(ipOf(addr));
  };
  for (const s of servers.value) {
    if (s.blockedBy?.kind === "black" || isBlacklisted(s)) {
      out.push(s);
      remember(s);
    }
  }
  for (const raw of settings.value?.serverBlacklist ?? []) {
    const addr = raw.trim();
    const key = addr.toLowerCase();
    if (!key || seen.has(key)) continue;
    out.push(placeholderServer(addr));
    seen.add(key);
    seen.add(ipOf(key));
  }
  return out;
});
const freeRows = computed(() => servers.value.filter((s) => !s.blockedBy));

/** 页签上的数字 */
const shieldedCount = computed(() => shieldedRows.value.length);
const blackCount = computed(() => blackRows.value.length);

/** 列表里显示的行：已屏蔽 / 黑名单 / 收藏 / 全部，各是同一批 servers 的不同切面 */
function serverRows(): ServerInfo[] {
  if (serverTab.value === "shielded") return shieldedRows.value;
  if (serverTab.value === "black") return blackRows.value;
  if (serverTab.value === "all") return freeRows.value;
  return favorites.value.map((addr) => servers.value.find((s) => s.addr === addr) ?? placeholderServer(addr));
}

const rows = computed(serverRows);

/* ---------- 筛选（地图 / 人数 / 延迟 / VAC） ----------
   都在本地对已有列表过滤，不再请求中转：一次搜索最多几百台，前端筛比重新拉一遍快得多，
   而且筛完还能直接「清除筛选」退回原样。 */

const PLAYER_FILTERS = [
  { key: "any", label: "人数不限" },
  { key: "empty", label: "无人游玩" },
  { key: "has", label: "有人在玩" },
  { key: "busy", label: "8 人以上" },
  { key: "vacant", label: "还有空位" },
  { key: "full", label: "已满员" },
] as const;
const PING_FILTERS = [
  { key: "any", label: "延迟不限" },
  { key: "50", label: "≤50ms" },
  { key: "100", label: "≤100ms" },
  { key: "200", label: "≤200ms" },
  { key: "200plus", label: ">200ms" },
] as const;
const VAC_FILTERS = [
  { key: "any", label: "VAC 不限" },
  { key: "on", label: "仅 VAC" },
  { key: "off", label: "仅免 VAC" },
] as const;

type PlayerFilter = (typeof PLAYER_FILTERS)[number]["key"];
type PingFilter = (typeof PING_FILTERS)[number]["key"];
type VacFilter = (typeof VAC_FILTERS)[number]["key"];

/**
 * 地图筛选的两个「档位」值：只看官方 / 只看第三方。
 *
 * 和具体地图名共用同一个 select 和同一个 `filterMap`，靠这两个不会跟地图名撞车的
 * 哨兵值区分——这样切档位、选具体图、清除筛选都是同一套逻辑，不用多一个 ref。
 */
const MAP_SCOPE_OFFICIAL = "__official";
const MAP_SCOPE_CUSTOM = "__custom";

const filterMap = ref("");
const filterPlayers = ref<PlayerFilter>("any");
const filterPing = ref<PingFilter>("any");
const filterVac = ref<VacFilter>("any");

/* 筛选条件静默存盘：不设「应用」按钮，改一下就写进 settings.serverFilters，
   下次启动还是这一套。存的是原始 key，读回来要过白名单——用户可能改过
   settings.json，或者从新版本降级回旧版本，认不出来的选项一律落回「不限」。 */
let restoringFilters = false;

function applySavedFilters() {
  const f = settings.value?.serverFilters;
  if (!f) return;
  const pick = <T extends string>(keys: readonly { key: T }[], raw: string, fallback: T): T =>
    keys.some((k) => k.key === raw) ? (raw as T) : fallback;
  restoringFilters = true;
  // 存档里的地图名可能是旧的大小写写法（`C12m1_hilltop`），也可能还是「黑色狂欢节 1/5」
  // 这种战役写法，都先归一键再塞回下拉，否则 select 找不到匹配的 option 会显示成空白
  filterMap.value = f.map ? mapKeyOf(f.map) : "";
  filterPlayers.value = pick(PLAYER_FILTERS, f.players, "any");
  filterPing.value = pick(PING_FILTERS, f.ping, "any");
  filterVac.value = pick(VAC_FILTERS, f.vac, "any");
  restoringFilters = false;
}

// 设置从 null 变成对象的那一刻（启动加载完成）读一次，之后本页改动单向写回
watch(
  () => settings.value?.serverFilters,
  (next, prev) => {
    if (next && !prev) applySavedFilters();
  },
  { immediate: true },
);

watch([filterMap, filterPlayers, filterPing, filterVac], () => {
  if (restoringFilters || !settings.value) return;
  void saveUiPrefs({
    serverFilters: {
      map: filterMap.value,
      players: filterPlayers.value,
      ping: filterPing.value,
      vac: filterVac.value,
    },
  });
});

interface MapOption {
  map: string;
  n: number;
}
interface MapGroup {
  label: string;
  maps: MapOption[];
}

/**
 * 地图归一键：官方图统一抹成 `cXmY_xxx`，第三方就用归一化后的原始名。
 *
 * 同一个战役的不同写法（`c2m1_highway` / `黑色狂欢节 1/5` / `Dark Carnival 1/5`）
 * 必须落到同一个 key 上，否则地图下拉里会出现三行「同一张图」、台数还各算各的。
 */
function mapKeyOf(map: string): string {
  const hit = officialMapOf(map);
  return hit ? hit.map : normalizeMapName(map);
}

/**
 * 地图选项：从当前列表现算，再分成「官方 · 战役名」若干组 + 「第三方地图」一组，官方在前。
 *
 * 官方判定查的是 `l4d2-maps.ts` 里的白名单（Valve 官方 14 个战役 57 张图），
 * 不是「前缀像 cXmY_」——`c1m3_pre` 这类开发期残留图套着官方前缀，前缀匹配会把
 * 它塞进死亡中心。
 */
const mapGroups = computed<MapGroup[]>(() => {
  // key 走 `mapKeyOf`：有的服把同一张图报成 `C12m1_hilltop`，也有的报「黑色狂欢节 1/5」，
  // 不合并会在地图下拉里出现好几个长得不一样的选项、台数还各自算一半
  const count = new Map<string, number>();
  for (const s of servers.value) {
    if (!s.map) continue;
    const key = mapKeyOf(s.map);
    if (!key) continue;
    count.set(key, (count.get(key) ?? 0) + 1);
  }

  const official = new Map<number, (MapOption & { stage: number })[]>();
  const custom: MapOption[] = [];
  for (const [map, n] of count) {
    const hit = officialMapOf(map);
    if (!hit) {
      custom.push({ map, n });
      continue;
    }
    const list = official.get(hit.campaign) ?? [];
    list.push({ map, n, stage: hit.stage });
    official.set(hit.campaign, list);
  }

  const groups: MapGroup[] = [];
  for (const campaign of [...official.keys()].sort((a, b) => a - b)) {
    const maps = (official.get(campaign) ?? []).sort((a, b) => a.stage - b.stage);
    const name = CAMPAIGNS[campaign] ?? `战役 ${campaign}`;
    groups.push({ label: `官方 · ${name}（${maps.length}）`, maps });
  }
  // 第三方按台数降序，同数量按名字，热门图先露头
  custom.sort((a, b) => b.n - a.n || a.map.localeCompare(b.map));
  if (custom.length) groups.push({ label: `第三方地图（${custom.length}）`, maps: custom });
  return groups;
});

const filterActive = computed(
  () =>
    !!filterMap.value ||
    filterPlayers.value !== "any" ||
    filterPing.value !== "any" ||
    filterVac.value !== "any",
);

function clearFilters() {
  filterMap.value = "";
  filterPlayers.value = "any";
  filterPing.value = "any";
  filterVac.value = "any";
}

function matchesFilter(s: ServerInfo): boolean {
  if (filterMap.value === MAP_SCOPE_OFFICIAL) {
    if (!officialMapOf(s.map)) return false;
  } else if (filterMap.value === MAP_SCOPE_CUSTOM) {
    if (officialMapOf(s.map)) return false;
  } else if (filterMap.value && mapKeyOf(s.map) !== filterMap.value) {
    return false;
  }

  switch (filterPlayers.value) {
    // 空服：一个人都没有（有 bot 也算无人游玩，bot 不是人）
    case "empty":
      if (s.players !== 0) return false;
      break;
    case "has":
      if (s.players < 1) return false;
      break;
    case "busy":
      if (s.players < 8) return false;
      break;
    // 满员/空位要跟上限比，没拿到上限（A2S 失败）的服务器不参与判断
    case "vacant":
      if (s.maxPlayers < 1 || s.players >= s.maxPlayers) return false;
      break;
    case "full":
      if (s.maxPlayers < 1 || s.players < s.maxPlayers) return false;
      break;
  }

  // pingMs 为 0 表示没测到延迟，选任何阈值都不该把它算进来
  if (filterPing.value === "200plus") {
    // 「>200ms」只收真测到、而且真慢的：没测到的那些不是「慢」，是「不知道」
    if (!s.pingMs || s.pingMs <= 200) return false;
  } else if (filterPing.value !== "any") {
    if (!s.pingMs || s.pingMs > Number(filterPing.value)) return false;
  }

  if (filterVac.value === "on" && !s.vac) return false;
  if (filterVac.value === "off" && s.vac) return false;

  return true;
}

/* ---------- 排序（点表头切换） ---------- */

type SortField = "name" | "map" | "players" | "ping";

const sortField = ref<SortField | null>(null);
const sortDir = ref<"asc" | "desc">("asc");

/**
 * 最近一次刷新里「问了但没人应」的地址。
 *
 * 这些服不管当前按哪列、哪个方向排，都固定沉到列表末尾——让一排「无响应」
 * 混在活服中间，等于白刷新一次。重新搜索时清空。
 */
const deadAddrs = ref<Set<string>>(new Set());

/** 点同一列切换升降序；换列时给个合理初值（人数从多到少，其他从少到多/正序） */
function toggleSort(field: SortField) {
  if (sortField.value !== field) {
    sortField.value = field;
    sortDir.value = field === "players" ? "desc" : "asc";
    return;
  }
  sortDir.value = sortDir.value === "asc" ? "desc" : "asc";
}

function sortIcon(field: SortField) {
  return sortField.value === field ? (sortDir.value === "asc" ? "arrowUp" : "arrowDown") : null;
}

/** 按当前表头排序；不排就原样返回（browse 已按人数给了一版默认序） */
function sortRows(input: ServerInfo[]): ServerInfo[] {
  const field = sortField.value;
  if (!field) return input;
  const dir = sortDir.value === "asc" ? 1 : -1;
  return [...input].sort((a, b) => {
    switch (field) {
      case "name":
        return dir * (a.name || "").localeCompare(b.name || "", "zh-Hans-CN");
      case "map":
        return dir * (a.map || "").localeCompare(b.map || "");
      case "players":
        // 先比人数再比上限，8 人服和 16 人服满员时不会排在一起
        return dir * (a.players - b.players || a.maxPlayers - b.maxPlayers);
      case "ping": {
        // pingMs 为 0 = 没测到。不管升降序都沉底，别让它冒充「0ms 最快」
        const pa = a.pingMs || Number.POSITIVE_INFINITY;
        const pb = b.pingMs || Number.POSITIVE_INFINITY;
        if (pa === pb) return 0;
        if (pa === Number.POSITIVE_INFINITY) return 1;
        if (pb === Number.POSITIVE_INFINITY) return -1;
        return dir * (pa - pb);
      }
      default:
        return 0;
    }
  });
}

/**
 * 这台服务器算不算「没有响应」。
 *
 * 三种来源都认：本轮刷新确认挂了的（`deadAddrs`）、A2S 问过但没测到延迟的（`pinged`
 * 且 `pingMs` 为 0）、以及压根没在线过的（`online` 为 false，比如只留在收藏里的地址）。
 * 判定标准统一放这里，排序和样式的判断才不会各说各话。
 */
function isDeadRow(s: ServerInfo): boolean {
  return deadAddrs.value.has(s.addr) || !s.online || (s.pinged && !s.pingMs);
}

/**
 * 筛选 + 排序后的完整列表。
 *
 * 筛选在四个页签里都生效。以前「收藏 / 黑名单」两档跳过筛选，理由是怕「≤50ms」
 * 把没探测到的条目整片滤掉、看着像名单丢了——但筛选条那时候照样摆着、照样能选，
 * 选了没反应才是真的骗人。现在统一生效，整份名单被滤空时由空态里的
 * 「没有符合筛选条件的服务器」+ 清除按钮兜住。
 *
 * 没探测到的条目（`pingMs` 为 0）仍会被延迟类筛选排除，这是对的：「≤50ms」
 * 问的是「谁快」，不是「谁没测到」。
 *
 * 无响应的那些单独成段拼在最后：刷新完想找「还有谁活着」，眼睛不该被一片
 * 「无响应」挡在半路上，所以它们**不参与任何排序**（升序降序都原样沉底），
 * 只在合集内保持原来的先后。
 */
const visibleRows = computed(() => {
  const list = rows.value.filter(matchesFilter);
  const alive: ServerInfo[] = [];
  const gone: ServerInfo[] = [];
  for (const s of list) (isDeadRow(s) ? gone : alive).push(s);
  return [...sortRows(alive), ...gone];
});

/** 当前真正渲染的行（分页后面那段等点「显示更多」再给；不分页时就是全部） */
const pageRows = computed(() => visibleRows.value.slice(0, shownRows.value));
const moreRows = computed(() => Math.max(0, visibleRows.value.length - shownRows.value));

/** 「再显示 N 台」的步进；不分页时按钮不会出现，所以只需要有限值 */
function showMore() {
  shownRows.value += pageStep.value;
}

/** 刷新当前列表（本页那几十台）的时候置 true，按钮据此禁用 */
const refreshBusy = ref(false);

/** 刚刷新出数据的那几行：扫一道浅绿水幕，让「这次真取到新数据了」看得见 */
const flashAddrs = ref<Set<string>>(new Set());
/** 每行各自计时：单条刷新是陆续回来的，不能因为后一条回来就把前一条的动画掐掉 */
const flashTimers = new Map<string, ReturnType<typeof setTimeout>>();

const FLASH_MS = 900;

function flashRows(addrs: Set<string>) {
  for (const addr of addrs) {
    const timer = flashTimers.get(addr);
    if (timer) clearTimeout(timer);
    // 先摘掉、下一拍再加回去：连续刷同一台时 class 得先消失，浏览器才会重播动画
    if (flashAddrs.value.has(addr)) {
      const next = new Set(flashAddrs.value);
      next.delete(addr);
      flashAddrs.value = next;
    }
    requestAnimationFrame(() => {
      flashAddrs.value = new Set(flashAddrs.value).add(addr);
      flashTimers.set(
        addr,
        setTimeout(() => {
          const next = new Set(flashAddrs.value);
          next.delete(addr);
          flashAddrs.value = next;
          flashTimers.delete(addr);
        }, FLASH_MS),
      );
    });
  }
}

/**
 * 刷新当前列表内服务器的实时信息。
 *
 * 只重查 A2S（人数 / 地图 / 延迟），不重新走中转拉 master 列表——后者要十几秒，
 * 而「刷新」想知道的往往只是「这几台还活着吗、现在几个人」。
 *
 * 范围限定当前页，且**封顶** `REFRESH_CAP` 台：一次搜索可能上万台，A2S 又得等
 * 超时才判定「无响应」，全量重探能把「搜完自动补一遍」拖成十几分钟；想刷更多就点
 * 「再显示 N 台」把新行放出来再刷。刷新完顺手用 `remark()` 重算规则命中——
 * 服务器改名/换图后归属可能变，这样「已屏蔽 / 黑名单」不会留着旧判定。
 */
async function refreshRows(opts: { quiet?: boolean } = {}) {
  if (refreshBusy.value) return;
  const shown = pageRows.value;
  const targets = shown.slice(0, REFRESH_CAP).map((s) => s.addr);
  if (!targets.length) {
    if (!opts.quiet) toast.info("当前列表是空的，先搜索一批服务器");
    return;
  }
  refreshBusy.value = true;
  const started = performance.now();
  try {
    // 32 并发：200 台的整页刷新从 ~17 秒压到 4 秒上下；A2S 是 UDP，不怕开大
    // allowEmpty：整页都挂了也算刷新成功，界面要把每行标成「无响应」并沉底
    const fresh = await api.queryServers(targets, 32, true);
    const byAddr = new Map(fresh.map((s) => [s.addr, s]));
    const asked = new Set(targets);
    const dead = new Set<string>();
    const merged = servers.value.map((s) => {
      const hit = byAddr.get(s.addr);
      if (hit) return { ...hit, blockedBy: s.blockedBy };
      // 问了没人应：后端只返回有回应的，没回应的会从 fresh 里消失。
      // 这里必须自己把状态改掉——否则这一行还挂着上次的延迟和人数，
      // 用户会以为「刷新没用」。名字/地图留着，不然行里只剩个 IP 认不出是谁。
      if (!asked.has(s.addr)) return s;
      dead.add(s.addr);
      return { ...s, pingMs: 0, pinged: true, online: false, bots: 0 };
    });
    deadAddrs.value = dead;
    servers.value = remark(merged, blocks.value);
    markCacheFresh();
    flashRows(new Set(fresh.filter((s) => s.pingMs > 0).map((s) => s.addr)));
    const secs = (performance.now() - started) / 1000;
    const alive = fresh.filter((s) => s.pingMs > 0).length;
    // 自动刷新（搜索完就补一遍）不弹成功提示：每次换区域都弹一条太吵，
    // 行尾的水幕和数字已经在说「更新完了」
    if (!opts.quiet) {
      const capped = shown.length > targets.length ? `（本页 ${shown.length} 台，只探了前 ${targets.length} 台）` : "";
      toast.success(
        `刷新了本页 ${targets.length} 台 · 用时 ${secs.toFixed(1)}s · ${alive} 台有响应` +
          (dead.size > 0 ? `，${dead.size} 台无响应（已排到列表最后）` : "") +
          capped,
      );
    }
  } catch (err) {
    toast.error(toMessage(err));
  } finally {
    refreshBusy.value = false;
  }
}

// 换筛选条件或换排序都等于换了一份列表，分页从头开始，别让人滚在第三页看不见开头
watch([filterMap, filterPlayers, filterPing, filterVac, sortField, sortDir, serverTab], () => {
  shownRows.value = pageSize.value;
});

/** 正在单条刷新的地址：按钮据此转圈并禁用（整页刷新是另一套状态） */
const rowBusy = ref<Set<string>>(new Set());

/**
 * 只刷这一台。
 *
 * 整页刷新按 32 并发跑，几百台几秒钟就完；但列表里常有一两台「看着像挂了」的，
 * 单刷它不用等别人。合并逻辑和 `refreshRows` 保持一致：问了没回应就把这行标成
 * 无响应（否则界面上还挂着上次的人数，看着像没刷）。
 */
async function refreshOne(addr: string) {
  if (rowBusy.value.has(addr)) return;
  rowBusy.value = new Set(rowBusy.value).add(addr);
  try {
    const [hit] = await api.queryServers([addr], 1, true);
    const next = servers.value.map((s) => {
      if (s.addr !== addr) return s;
      if (hit) return { ...hit, blockedBy: s.blockedBy };
      return { ...s, pingMs: 0, pinged: true, online: false, bots: 0 };
    });
    servers.value = remark(next, blocks.value);
    if (hit?.pingMs) {
      // 之前沉底的那台活过来了：从沉底名单里摘掉，否则它一直在最后面
      if (deadAddrs.value.has(addr)) {
        const rest = new Set(deadAddrs.value);
        rest.delete(addr);
        deadAddrs.value = rest;
      }
      flashRows(new Set([addr]));
    } else {
      deadAddrs.value = new Set(deadAddrs.value).add(addr);
      toast.info(`${hit?.name || addr} 没有响应`);
    }
  } catch (err) {
    toast.error(toMessage(err));
  } finally {
    const rest = new Set(rowBusy.value);
    rest.delete(addr);
    rowBusy.value = rest;
  }
}

/**
 * 详情查回来，顺手把列表里那一行也更新成同一份数据。
 *
 * 抽屉里的人数、地图是刚用 A2S 问到的，列表行还挂着搜索那一刻的旧值；两边同屏
 * 对不上，看着像点了没反应。合并口径和 `refreshOne` 一致：只换 A2S 给的字段，
 * 屏蔽归属交给 `remark` 按当前规则重算（服务器改名 / 换图后可能换档）。
 *
 * 查失败（抽屉里显示原因）时不动列表：A2S_INFO 丢个包很常见，这一行是死了还是
 * 这次没问到，得由行内的「刷新」按钮显式下结论。
 */
watch(serverDetail, (next) => {
  const info = next?.info;
  if (!info) return;
  const index = servers.value.findIndex((s) => s.addr === info.addr);
  if (index < 0) {
    // 收藏页签里的占位行本来就不在 servers 里（收藏着、但这次没搜到），
    // 详情既然查到了活的，就补成真行，别让收藏里一直挂着「未响应」
    if (!favorites.value.includes(info.addr)) return;
    servers.value = remark([info, ...servers.value], blocks.value);
  } else {
    const rows = servers.value.slice();
    rows[index] = { ...info, blockedBy: rows[index].blockedBy };
    servers.value = remark(rows, blocks.value);
  }
  // 之前沉底（判过无响应）的那台现在有响应了，得从沉底名单里摘掉，
  // 否则排序时它还会被排到最后
  if (deadAddrs.value.has(info.addr)) {
    const rest = new Set(deadAddrs.value);
    rest.delete(info.addr);
    deadAddrs.value = rest;
  }
  flashRows(new Set([info.addr]));
});

/** 切到收藏时，把当前列表里没有的收藏地址补查一次 */
async function showFavorites() {
  serverTab.value = "fav";
  const missing = favorites.value.filter((a) => !servers.value.some((s) => s.addr === a));
  if (!missing.length) return;
  favBusy.value = true;
  try {
    const found = await api.queryServers(missing);
    servers.value = [...found, ...servers.value];
  } catch {
    // 离线也照样展示地址，用户还能自己复制或重试
  } finally {
    favBusy.value = false;
  }
}

/* ---------- 屏蔽列表 ---------- */

const blockOpen = ref(false);

// 弹窗是 Teleport 到 body 的：视图用 v-show 切走时它不会跟着消失，这里手动收起来
watch(
  () => props.active,
  (on) => {
    if (on === false) blockOpen.value = false;
  },
);
const blockBusy = ref(false);

/** 已保存的屏蔽规则，跟着设置走（设置页/弹窗改完都会回到这里）。
 *  黑名单已经独立成 `serverBlacklist`，这里过滤掉老配置残留的 kind="black" 条目，
 *  规则计数和弹窗都不会再看到它们。 */
const blocks = computed<ServerBlockRule[]>(() =>
  (settings.value?.serverBlocks ?? []).filter((rule) => rule.kind !== "black"),
);
const blockedCount = computed(() => blocks.value.filter((r) => r.enabled).length);

/**
 * 进页面先把上次的列表铺出来——不等中转、也不等设置加载完。
 *
 * 规则可能已经改过，所以铺完还要按当前规则重算一遍归属：
 * 设置到得早就现在算，到得晚就等 `settings` 那个 watcher 补算（缓存里那版是上次的判定，
 * 顶一会儿没关系，不能因为规则没读出来就把「已屏蔽」全清空）。
 */
function restoreServerCache() {
  const cached = loadServerCache();
  if (!cached || servers.value.length) return;
  serverCacheAt.value = cached.savedAt;
  servers.value = settings.value ? remark(cached.list, blocks.value) : cached.list;
}
onMounted(restoreServerCache);

/* 启动时设置是异步读的：读到之后按最新规则/黑名单重算一遍，缓存里那版判定只是垫场 */
watch(
  () => settings.value,
  (next, prev) => {
    if (next && !prev && servers.value.length) servers.value = remark(servers.value, blocks.value);
  },
  { immediate: true },
);

/** 保存整份规则；成功后按新规则重搜一次，让列表立刻符合规则 */
async function saveBlocks(next: ServerBlockRule[]) {
  blockBusy.value = true;
  try {
    const saved = await api.setServerBlocks(next);
    if (settings.value) settings.value = { ...settings.value, serverBlocks: saved };
    blockOpen.value = false;
    toast.success(`屏蔽列表已保存（${saved.filter((r) => r.enabled).length} 条生效）`);
    if (servers.value.length) await browseServers();
  } catch (err) {
    toast.error(toMessage(err));
  } finally {
    blockBusy.value = false;
  }
}

/**
 * 拉黑：只往黑名单列表里加这一台的地址，**不碰屏蔽规则**。
 *
 * 黑名单（`serverBlacklist`）和规则（`serverBlocks`）是两份数据：
 * 规则管「这一类不要」，拉黑管「这一台不要」。混在一张表里会让规则弹窗
 * 塞满单台条目，撤销时也容易误删一条挡着几十台的规则。
 */
async function blacklistServer(server: ServerInfo) {
  const addr = server.addr.trim();
  const prevSettings = settings.value;
  const prevRows = servers.value;
  if (!addr) return;
  if (isBlacklisted(server)) {
    toast.info("这台已经在黑名单里了");
    return;
  }
  const prevList = prevSettings?.serverBlacklist ?? [];
  const next = [...prevList, addr];
  if (settings.value) settings.value = { ...settings.value, serverBlacklist: next };
  // 先本地重算归属（black 优先），这台立刻从「已屏蔽」挪进「黑名单」
  servers.value = remark(prevRows, blocks.value);
  try {
    const saved = await api.setServerBlacklist(next);
    if (settings.value) settings.value = { ...settings.value, serverBlacklist: saved };
    toast.success(`已拉黑 ${server.name || addr}（可在「黑名单」里移出）`);
  } catch (err) {
    if (prevSettings) settings.value = prevSettings;
    servers.value = prevRows;
    toast.error(toMessage(err));
  }
}

/**
 * 批量拉黑：把「已屏蔽」里的每一台都加进黑名单列表（不新增任何规则）。
 *
 * 屏蔽列表本来就是「被规则连累」的一批，用户常常是「这批我都不想要」，
 * 逐台点太累。拉黑只写 `serverBlacklist`，原屏蔽规则一条不动——它们还在管着
 * 以后新出现的服务器；已经拉黑的这些则改由黑名单直接管，能逐台移出。
 */
const blackAllBusy = ref(false);
async function blacklistAllShielded() {
  const rows = shieldedRows.value;
  if (!rows.length || blackAllBusy.value) return;

  const ok = await ask({
    title: `把 ${rows.length} 台服务器全部拉黑？`,
    message: "会把「已屏蔽」里的每一台地址加进黑名单，之后可以在黑名单里逐台移出。",
    detail: "不会新增任何屏蔽规则：原来的规则继续生效，仍然挡住以后新出现的服务器。",
    confirmText: `拉黑 ${rows.length} 台`,
  });
  if (!ok) return;

  const prevSettings = settings.value;
  const prevRows = servers.value;
  const prevList = prevSettings?.serverBlacklist ?? [];
  const seen = new Set(prevList.map((addr) => addr.trim().toLowerCase()));
  const added: string[] = [];
  for (const server of rows) {
    const addr = server.addr.trim();
    const key = addr.toLowerCase();
    if (!key || seen.has(key)) continue;
    seen.add(key);
    added.push(addr);
  }
  if (!added.length) {
    toast.info("这些服务器已经在黑名单里了");
    return;
  }

  const next = [...prevList, ...added];
  blackAllBusy.value = true;
  // 先写本地 settings 再重算：remark 读的就是这份黑名单
  if (settings.value) settings.value = { ...settings.value, serverBlacklist: next };
  servers.value = remark(prevRows, blocks.value);
  try {
    const saved = await api.setServerBlacklist(next);
    if (settings.value) settings.value = { ...settings.value, serverBlacklist: saved };
    // 拉黑后这些行都不再算「已屏蔽」，留在那个页签只会看到空列表
    serverTab.value = "black";
    toast.success(`已把 ${added.length} 台服务器加入黑名单`);
  } catch (err) {
    if (prevSettings) settings.value = prevSettings;
    servers.value = prevRows;
    toast.error(toMessage(err));
  } finally {
    blackAllBusy.value = false;
  }
}

/**
 * 前端版的 `block_hit`：判断某台服务器命中哪条规则。
 *
 * 撤销 / 追加规则后必须**对所有行重算一遍归属**，不能只把命中的那条清掉——
 * 一台服常常同时被两条规则挡着（例如「名字包含无限火力」+「手动拉黑」），
 * 删掉黑名单那条后它应该退回「已屏蔽」，而不是短暂地出现在「全部」里。
 *
 * 匹配口径和后端 `servers::block_hit` 保持一致：black 优先，name/map 按包含，
 * addr 不带端口时按 IP 比。
 */
function matchRule(server: ServerInfo, rules: ServerBlockRule[]): ServerBlockRule | null {
  const addr = server.addr.trim().toLowerCase();
  const ip = addr.includes(":") ? addr.slice(0, addr.lastIndexOf(":")) : addr;
  const name = (server.name || "").toLowerCase();
  const map = (server.map || "").toLowerCase();
  const hits = (rule: ServerBlockRule) => {
    const value = rule.value.trim().toLowerCase();
    if (!rule.enabled || !value) return false;
    if (rule.kind === "name") return name.includes(value);
    if (rule.kind === "map") return map.includes(value);
    return value.includes(":") ? addr === value : ip === value || addr === value;
  };
  return (
    rules.find((r) => r.enabled && r.kind === "black" && hits(r)) ??
    rules.find((r) => r.enabled && r.kind !== "black" && hits(r)) ??
    null
  );
}

/**
 * 按当前规则重算每一行的 `blockedBy`，页签归属随之更新。
 *
 * 黑名单不存进规则表，但判定必须一起做：这里把它临时拼成 `kind = "black"` 的
 * 规则交给 `matchRule`，匹配口径与后端 `servers::block_hit` 完全一致。
 */
function remark(rows: ServerInfo[], rules: ServerBlockRule[]): ServerInfo[] {
  const black: ServerBlockRule[] = (settings.value?.serverBlacklist ?? [])
    .filter((addr) => addr.trim())
    .map((addr, index) => ({
      id: `black:${index}`,
      kind: "black",
      value: addr.trim(),
      enabled: true,
    }));
  const all = [...rules, ...black];
  return rows.map((s) => ({ ...s, blockedBy: matchRule(s, all) }));
}

/** 规则值的中文说明，列表里用来交代「为什么被挡」 */
function blockReason(rule: ServerBlockRule): string {
  const value = rule.value.trim() || "（空值）";
  if (rule.kind === "black") return `手动拉黑 ${value}`;
  if (rule.kind === "name") return `服务器名包含「${value}」`;
  if (rule.kind === "map") return `地图包含「${value}」`;
  return `地址 ${value}`;
}

/**
 * 移出黑名单 = 从 `serverBlacklist` 里删掉这个地址（含「只写 IP」的条目）。
 *
 * 不碰屏蔽规则：规则型屏蔽（地址段 / 名称 / 地图）管着一批服务器，
 * 要改就去「规则」弹窗改整条规则，不会因为移出一台就误删别人的挡板。
 */
async function unblacklistServer(server: ServerInfo) {
  const addr = server.addr.trim().toLowerCase();
  const ip = ipOf(server.addr);
  const prevSettings = settings.value;
  const prevRows = servers.value;
  const prevList = prevSettings?.serverBlacklist ?? [];
  const next = prevList.filter((raw) => {
    const value = raw.trim().toLowerCase();
    return value !== addr && value !== ip;
  });
  if (next.length === prevList.length) {
    toast.info("黑名单里没有这一台");
    return;
  }
  if (settings.value) settings.value = { ...settings.value, serverBlacklist: next };
  servers.value = remark(prevRows, blocks.value);
  try {
    const saved = await api.setServerBlacklist(next);
    if (settings.value) settings.value = { ...settings.value, serverBlacklist: saved };
    toast.success(`已移出黑名单：${server.name || server.addr}`);
  } catch (err) {
    if (prevSettings) settings.value = prevSettings;
    servers.value = prevRows;
    toast.error(toMessage(err));
  }
}

/**
 * 导出黑名单：给第三方防火墙 / 黑名单工具吃的 JSON。
 *
 * 外壳（`ver` / `tag` / `data`）和每条里的 `tmp_field_sel` 是对方定的字段名，
 * 照抄别改；`id` 只是行号，`memo` 我们没这个数据，留空串。
 *
 * 导的是**整份**黑名单（`settings.serverBlacklist`），不是本次搜索命中的那几台——
 * 重启或者没搜索的时候页签里看不见它们，但那份数据仍然要能导出去。
 */
async function exportBlacklist() {
  const list = (settings.value?.serverBlacklist ?? []).map((a) => a.trim()).filter(Boolean);
  if (!list.length) {
    toast.info("黑名单是空的，没有可导出的地址");
    return;
  }
  const payload = {
    ver: "6.0",
    tag: "ipblacklist",
    data: list.map((raddr, i) => ({
      id: i + 1,
      tmp_field_sel: true,
      raddr,
      memo: "",
    })),
  };
  try {
    const { save } = await import("@tauri-apps/plugin-dialog");
    const target = await save({
      title: "导出黑名单",
      defaultPath: "ipblacklist.json",
      filters: [{ name: "JSON", extensions: ["json"] }],
    });
    if (!target) return;
    await api.saveText(target, JSON.stringify(payload, null, 2));
    toast.success(`已导出 ${list.length} 条黑名单 → ${target}`);
  } catch (err) {
    toast.error(toMessage(err));
  }
}

/* ===================== 自定义准星 ===================== */

/**
 * L4D2 的准星只有 **6 个** convar 可调 —— 这份清单是从游戏运行时控制台
 * 实际导出的（`cl_crosshair_*` 全部能查到），每条都带 `client archive`，
 * 也就是能直接粘控制台、也能写进 autoexec.cfg 持久生效。
 *
 * 特别提醒：**L4D2 不支持** `cl_crosshair_file` / `cl_crosshair_scale` /
 * `cl_crosshair_gap` / `cl_crosshair_outline` —— 那是 TF2 / CS 的东西，
 * 这几个名字在 client.dll 里根本不存在。所以准星形状是固定的，
 * 只能调颜色、透明度、粗细和动态张合。
 *
 * 另有 `cl_crosshair_circle_alpha` / `cl_crosshair_circle_mode`（散布圆）
 * 在 client.dll 里注册了，但它们是**隐藏 cvar**：控制台直接输名字会报
 * Unknown command，只能用 `script Convars.SetValue(...)` 调用，而 script 是
 * 作弊命令、这两条也不带 archive 标记、换图就重置。属于实验性玩法，
 * 不适合做成常规参数，所以这里不做。
 */
interface CrosshairState {
  red: number;
  green: number;
  blue: number;
  alpha: number;
  thickness: number;
  dynamic: number;
}

/** 各 convar 的默认值（游戏控制台里的 def. 值） */
const CROSSHAIR_DEFAULTS: CrosshairState = {
  red: 138,
  green: 182,
  blue: 220,
  alpha: 255,
  thickness: 2,
  dynamic: 1,
};

const xhair = reactive<CrosshairState>({ ...CROSSHAIR_DEFAULTS });

/**
 * 预览背景：不同底色的用途是检验准星在各种明暗环境下的可见度
 * （亮墙上看清浅色准星、草地绿上看清绿色准星……），不是单纯好看。
 */
const XH_BACKGROUNDS = [
  { key: "scene", label: "游戏场景", note: "模拟 L4D2 昏暗走廊" },
  { key: "bright", label: "亮墙", note: "浅色墙面，检验浅色准星是否消失" },
  { key: "dark", label: "暗处", note: "近黑背景，检验深色准星" },
  { key: "grass", label: "草地", note: "绿色背景，检验绿色准星" },
] as const;
type XhBackground = (typeof XH_BACKGROUNDS)[number]["key"];
const xhBackground = ref<XhBackground>("scene");

/** 复原官方默认值 */
function resetCrosshair() {
  Object.assign(xhair, CROSSHAIR_DEFAULTS);
  toast.success("已恢复 L4D2 默认准星");
}

/**
 * 套用配色预设 —— 只改预设里给的字段，其余（粗细 / 动态）保持不动。
 * 整份覆盖会让用户调好的参数被无声重置掉。
 */
function applyPreset(state: Partial<CrosshairState>) {
  Object.assign(xhair, state);
}

/**
 * 常用配色。第一个就是官方默认值（淡蓝色），其余是玩家常用的几套。
 *
 * 只管颜色（RGB + 透明度），**不动**粗细 / 动态 ——
 * 用户换个配色时不该把自己调好的参数一起重置掉。
 */
const CROSSHAIR_PRESETS: { name: string; note: string; state: Partial<CrosshairState> }[] = [
  {
    name: "默认",
    note: "官方原始配色（淡蓝）",
    state: { red: 138, green: 182, blue: 220, alpha: 255 },
  },
  {
    name: "纯绿",
    note: "在沼泽等绿植场景最扎眼",
    state: { red: 0, green: 255, blue: 0 },
  },
  {
    name: "纯红",
    note: "高对比，背景亮时更清楚",
    state: { red: 255, green: 0, blue: 0 },
  },
  {
    name: "亮青",
    note: "深色背景下的经典选择",
    state: { red: 0, green: 255, blue: 255 },
  },
  {
    name: "隐形",
    note: "全透明，准星完全不可见",
    state: { alpha: 0 },
  },
];

/** 当前准星颜色的 CSS 写法 */
const xhairColor = computed(() => `rgb(${xhair.red}, ${xhair.green}, ${xhair.blue})`);

/** 色板用的十六进制，和 RGB 三通道双向同步 */
const xhairHex = computed({
  get: () =>
    "#" +
    [xhair.red, xhair.green, xhair.blue]
      .map((v) => Math.max(0, Math.min(255, v)).toString(16).padStart(2, "0"))
      .join(""),
  set: (hex: string) => {
    const m = /^#?([0-9a-f]{6})$/i.exec(hex.trim());
    if (!m) return;
    const n = parseInt(m[1], 16);
    xhair.red = (n >> 16) & 0xff;
    xhair.green = (n >> 8) & 0xff;
    xhair.blue = n & 0xff;
  },
});

/** 准星整体的透明度（0~1），供预览用 */
const xhairOpacity = computed(() => xhair.alpha / 255);

/**
 * 准星几何 —— 全部来自游戏内实拍截图（2560×1440，thickness 1~5 各一张，
 * 动态关的状态下逐像素量出来的）：
 *
 *   thickness | 臂宽 | 臂长 | 内边缘距中心 | 总跨度
 *      1      |  1   |  21  |      10      |    62
 *      2      |  2   |  22  |     9~10     |    62
 *      3      |  3   |  22  |      9       |    62
 *      4      |  4   |  22  |      9       |    62
 *      5      |  5   |  22  |      9       |    62
 *
 * 三个关键结论：
 * 1. **臂长和中心空隙是固定的**，只有臂的粗细随 thickness 变。
 *    （截图里量到的宽度比 thickness 多 1px，那是两侧各半像素的抗锯齿。）
 * 2. 准星是**四段独立短线**围出一个中心空隙，不是连通的十字。
 * 3. 臂的粗细是**以轴线为中心**向两侧展开的 —— thickness 调大只让臂变宽，
 *    不会让臂往中心挪。
 */

/** 中心空隙半径（游戏像素）—— 臂的内边缘离屏幕中心多远 */
const XHAIR_GAP = 10;

/** 臂长（游戏像素） */
const XHAIR_ARM_LEN = 20;

/**
 * 预览里那个「取景框」的边长（游戏像素）。
 *
 * 准星总跨度 = 2 × (10 + 20) = 60，正好占取景框的一半 ——
 * 所以取景框代表的是屏幕中心那块 120×120 像素的区域。
 * 几何全用百分比画，框随预览区一起缩放，比例永远和实拍一致。
 */
const XHAIR_VIEW = 120;

/** 单条臂的 CSS 矩形（百分比，相对取景框） */
interface XhairArm {
  key: string;
  style: CSSProperties;
}

const xhairArms = computed<XhairArm[]>(() => {
  // 臂宽 = thickness 像素，以臂的轴线为中心向两侧展开
  const thick = Math.max(1, xhair.thickness);
  const t = (thick / XHAIR_VIEW) * 100;
  const len = (XHAIR_ARM_LEN / XHAIR_VIEW) * 100;
  const gap = (XHAIR_GAP / XHAIR_VIEW) * 100;
  const c = 50;
  const arm = (key: string, style: CSSProperties): XhairArm => ({ key, style });
  return [
    // 上臂：水平居中，垂直向上
    arm("up", {
      left: `${c - t / 2}%`,
      top: `${c - gap - len}%`,
      width: `${t}%`,
      height: `${len}%`,
    }),
    // 下臂
    arm("down", {
      left: `${c - t / 2}%`,
      top: `${c + gap}%`,
      width: `${t}%`,
      height: `${len}%`,
    }),
    // 左臂
    arm("left", {
      left: `${c - gap - len}%`,
      top: `${c - t / 2}%`,
      width: `${len}%`,
      height: `${t}%`,
    }),
    // 右臂
    arm("right", {
      left: `${c + gap}%`,
      top: `${c - t / 2}%`,
      width: `${len}%`,
      height: `${t}%`,
    }),
  ];
});

/**
 * 常规 convar —— 游戏控制台里实测能查到的这 6 条，全部带 `client archive`：
 * 可以直接粘进控制台，也可以写进 autoexec.cfg 持久生效。
 */
const xhairCommands = computed<string[]>(() => [
  `cl_crosshair_red ${xhair.red}`,
  `cl_crosshair_green ${xhair.green}`,
  `cl_crosshair_blue ${xhair.blue}`,
  `cl_crosshair_alpha ${xhair.alpha}`,
  `cl_crosshair_thickness ${xhair.thickness}`,
  `cl_crosshair_dynamic ${xhair.dynamic}`,
]);

/**
 * 控制台代码：一条命令一行，用 `;` 收尾分隔。
 *
 * Source 引擎的控制台把 `;` 当命令分隔符，整段粘进去回车一次就全生效，
 * 不用一条一条敲（也方便直接写进 bind / alias 之类的一行命令里）。
 */
const xhairConsoleCode = computed(() =>
  xhairCommands.value.map((cmd) => `${cmd};`).join(" "),
);

/**
 * autoexec.cfg 片段：带注释，粘进 `left4dead2\cfg\autoexec.cfg` 就能用。
 *
 * 只放控制台里标着 `client archive`（可存档）的常规 convar —— 引擎存档时会记住它们。
 */
const xhairAutoexec = computed(() => {
  const lines = [
    "// ===== L4D2 准星（由 SafeRoom 工具箱 · 自定义准星 导出）=====",
    "// 粘进 left4dead2\\cfg\\autoexec.cfg，每次开游戏自动生效",
  ];
  for (const cmd of xhairCommands.value) lines.push(cmd);
  return lines.join("\n");
});

/** 复制一段文本并提示（copyText 失败会自己兜底 execCommand，所以只认返回值） */
async function copyXhair(text: string, what: string, tip = "去控制台粘贴就行") {
  const ok = await copyText(text);
  if (ok) toast.success(`${what}已复制，${tip}`);
  else toast.error("复制失败，手动选中下面的代码复制吧");
}

/** 复制控制台代码 */
function copyXhairConsole() {
  void copyXhair(xhairConsoleCode.value, "控制台代码");
}

/** 复制 autoexec.cfg 片段 */
function copyXhairAutoexec() {
  void copyXhair(xhairAutoexec.value, "autoexec.cfg 片段");
}
</script>

<template>
  <section
    class="view"
    :class="{
      'view-fit': tab === 'servers' || tab === 'crosshair',
      'view-fill': tab === 'vpk' || tab === 'soundcache' || tab === 'smx',
      'view-vtf': tab === 'vtf',
      'view-vanilla': tab === 'vanilla',
      'view-characters': tab === 'characters',
      'view-weaponres': tab === 'weaponres',
    }"
  >
    <header class="head">
      <div>
        <h1>工具箱</h1>
        <p class="sub">喷漆制作、VPK 拆包封包、服务器查询都在这里</p>
      </div>
    </header>

    <div class="tabs" role="tablist">
      <SlideThumb />
      <button
        v-for="item in visibleTabs"
        :key="item.key"
        class="tab"
        :class="{ active: tab === item.key }"
        :title="item.hint"
        @click="tab = item.key"
      >
        <Icon :name="item.icon" :size="15" />
        <span>{{ item.label }}</span>
      </button>
    </div>

    <!-- ================= 喷漆 ================= -->
    <div v-if="tab === 'spray'" class="pane pane-spray">
      <div class="spray-grid">
        <div class="spray-main">
          <!-- 1. 素材：一格一张，格子顺序 = 游戏菜单顺序 -->
          <div class="card panel">
            <div class="panel-head">
              <h2>图片素材</h2>
              <div class="head-actions">
                <span class="chip mono">{{ sprayItems.length }} / {{ MAX_SPRAY_ITEMS }}</span>
                <button class="btn btn-ghost btn-sm" @click="onPickFile">
                  <Icon name="plus" :size="13" /> 添加图片
                </button>
                <button
                  v-if="sprayItems.length"
                  class="btn btn-ghost btn-sm"
                  title="清空列表（不影响已保存的设置）"
                  @click="clearItems"
                >
                  <Icon name="trash" :size="13" /> 清空
                </button>
              </div>
            </div>

            <div v-if="sprayItems.length" class="tile-grid">
              <div
                v-for="(it, i) in sprayItems"
                :key="it.id"
                :data-row-index="i"
                class="spray-tile"
                :class="{
                  active: it.id === activeSprayId,
                  dragging: dragFromIndex === i,
                  'drop-target': dragOverIndex === i,
                  'drop-after': dragOverIndex === i && dropSide === 'after',
                  'just-moved': movedIndex === i,
                }"
                role="button"
                tabindex="0"
                :title="`${it.label} · ${it.fileName}`"
                @click="selectItem(it.id)"
                @keydown.enter.prevent="selectItem(it.id)"
                @pointerdown="onRowPointerDown(i, $event)"
                @pointermove="onRowPointerMove"
                @pointerup="onRowPointerUp"
                @pointercancel="releasePress"
              >
                <span class="tile-no mono">{{ i + 1 }}</span>
                <span class="tile-thumb checker">
                  <img v-if="it.thumb" :src="it.thumb" alt="" draggable="false" />
                  <Icon v-else name="image" :size="16" />
                </span>
                <span class="tile-name">{{ it.label || it.fileName }}</span>
                <span class="tile-meta mono" :class="{ bad: !!itemNameError(it) || !!it.error }">
                  {{ tileMeta(it, i) }}
                </span>
                <button
                  class="tile-del"
                  title="从列表里删掉这张"
                  @click.stop="removeItem(it.id)"
                >
                  <Icon name="x" :size="11" />
                </button>
              </div>
            </div>

            <div v-else class="spray-empty">
              <Icon name="image" :size="22" />
              <p>把图片拖进来，或点「添加图片」</p>
              <span class="faint">
                一次可多选，最多 {{ MAX_SPRAY_ITEMS }} 张；格子顺序就是游戏喷漆菜单里的顺序
              </span>
            </div>

            <p v-if="sprayItems.length" class="hint">
              拖动格子调整顺序，点一下选中再改名。一个包最多 {{ MAX_SPRAY_ITEMS }} 张，
              列表顺序就是游戏喷漆菜单里的顺序。
            </p>
          </div>

          <!-- 2. 预览 -->
          <div class="card panel">
            <div class="panel-head">
              <h2>预览</h2>
              <div class="head-actions">
                <span v-if="sprayItems.length" class="chip">
                  第 {{ activeItemIndex + 1 }} / {{ sprayItems.length }} 张
                </span>
                <span class="chip mono">{{ SPRAY.width }} × {{ SPRAY.height }}</span>
              </div>
            </div>

            <div
              class="preview checker"
              :class="{ empty: !imageName, dragging: dragActive }"
              @click="onPickFile"
              @dragenter="onDragEnter"
              @dragover="onDragOver"
              @dragleave="onDragLeave"
              @drop="onDrop"
            >
              <!-- canvas 只当离屏画布，真正显示的是下面那张 img：缩放更平滑，也能右键另存 -->
              <canvas ref="canvasRef" class="canvas-raw" />
              <img v-if="previewUrl" class="canvas" :src="previewUrl" alt="喷漆预览" />
              <div v-if="!imageName" class="preview-hint">
                <Icon name="image" :size="26" />
                <p>点击选择，或把图片拖进来（可多选）</p>
                <span class="faint">
                  PNG / JPG / WebP / GIF，会自动缩放到 {{ SPRAY.width }}×{{ SPRAY.height }}；
                  最多 {{ MAX_SPRAY_ITEMS }} 张打成同一个包
                </span>
              </div>
              <div v-if="dragActive" class="drop-veil">
                <Icon name="image" :size="24" />
                <p>松手导入</p>
              </div>
            </div>

            <p v-if="hdMode" class="note">
              <b>1020 × 1020 高清档</b>：边长不是 2 的幂，属于社区流传的特殊尺寸 ——
              1024×1024 的 DXT1 是 524288 B，加 80 字节头就超过 512 KB；边长砍到 1020 后
              是 520280 B（255×255 个 4×4 块），刚好压回上限以内。代价是只能 DXT1、不能带 mipmap，
              且纹理过滤会异常（喷漆 1:1 贴上去时几乎看不出）。
            </p>
          </div>

          <!-- 3. 这一张：名字 + 顺序 + 动图（都是 per-item 的） -->
          <div v-if="activeItem" class="card panel">
            <div class="panel-head">
              <h2>这一张</h2>
              <div class="head-actions">
                <span class="faint mono">第 {{ activeItemIndex + 1 }} / {{ sprayItems.length }} 张</span>
              </div>
            </div>

            <div class="row-2">
              <div class="field">
                <label class="label">喷漆菜单里显示的名字</label>
                <input
                  v-model="activeItem.label"
                  class="input"
                  placeholder="喷漆菜单里显示的名字"
                  @input="activeItem.labelTouched = true"
                />
              </div>
              <div class="field">
                <label class="label">VTF 文件名</label>
                <div class="name-row">
                  <input
                    v-model="activeItem.name"
                    class="input mono"
                    placeholder="贴图名"
                    spellcheck="false"
                    @input="activeItem.nameTouched = true"
                    @blur="onNameBlur(activeItem)"
                  />
                  <span class="faint mono">.vtf</span>
                </div>
              </div>
            </div>

            <p v-if="itemNameError(activeItem)" class="warn-note">{{ itemNameError(activeItem) }}</p>
            <p v-else-if="activeItem.error" class="warn-note">{{ activeItem.error }}</p>
            <p v-else class="hint">
              贴图文件名
              <code class="mono">{{ sprayNameOf(activeItem.name) || "my_spray" }}.vtf</code>，
              只能用英文、数字、下划线或连字符；喷漆菜单里显示的则是左边那个名字。
            </p>

            <div class="item-tools">
              <button
                class="btn btn-ghost btn-sm"
                :disabled="activeItemIndex <= 0"
                title="在列表里往前挪一位（游戏菜单里也更靠前）"
                @click="moveItem(activeItemIndex, -1)"
              >
                <Icon name="arrowUp" :size="13" /> 上移
              </button>
              <button
                class="btn btn-ghost btn-sm"
                :disabled="activeItemIndex >= sprayItems.length - 1"
                title="在列表里往后挪一位"
                @click="moveItem(activeItemIndex, 1)"
              >
                <Icon name="arrowDown" :size="13" /> 下移
              </button>
              <button class="btn btn-ghost btn-sm" title="换一张图，名字保留" @click="replaceItemFile(activeItem.id)">
                <Icon name="refresh" :size="13" /> 换这张图
              </button>
              <button class="btn btn-ghost btn-sm danger" @click="removeItem(activeItem.id)">
                <Icon name="trash" :size="13" /> 删掉
              </button>
            </div>

            <div class="switch-row">
              <div>
                <strong>动图喷漆 <span class="exp">实验性</span></strong>
                <i>{{
                  hdMode
                    ? "高清档单帧就顶满 512 KB，放不下动画"
                    : "多帧 VTF + AnimatedTexture 代理；只对这一张生效"
                }}</i>
              </div>
              <ToggleSwitch
                :model-value="animated"
                :disabled="hdMode"
                @update:model-value="onAnimatedChange"
              />
            </div>

            <template v-if="animated">
              <p v-if="!imageDecoderSupported" class="warn-note">
                ⚠️ 当前 WebView 不支持动图抽帧（需要 ImageDecoder），请改用静态图片或关闭动图。
              </p>
              <p v-else-if="!isAnimatedFile(pickedFile)" class="warn-note">
                动图抽帧需要 GIF / WebP / APNG 源文件；当前选的是静态图，将按单帧生成。
              </p>

              <div class="field">
                <label class="label">抽帧方式</label>
                <div class="seg">
                  <SlideThumb />
                  <button class="seg-btn" :class="{ active: extractMode === 'auto' }" @click="extractMode = 'auto'">自动</button>
                  <button class="seg-btn" :class="{ active: extractMode === 'manual' }" @click="extractMode = 'manual'">手动</button>
                </div>
              </div>

              <template v-if="extractMode === 'auto'">
                <div class="row-inline">
                  <label class="label">最大帧数</label>
                  <input v-model.number="maxFrames" class="input tiny" type="number" min="1" max="120" />
                  <span class="faint">按 512 KB 上限约 {{ budgetFrames() }} 帧</span>
                </div>
                <div class="row-inline">
                  <label class="label">帧率 (fps)</label>
                  <input
                    class="input tiny"
                    type="number"
                    min="1"
                    max="60"
                    :value="frameRate"
                    @input="((rateDirty = true), (frameRate = Number(($event.target as HTMLInputElement).value) || 1))"
                  />
                  <span v-if="sourceFps > 0" class="faint">源动画 {{ sourceFps }} fps</span>
                </div>
              </template>
              <template v-else>
                <div class="row-2">
                  <div class="field">
                    <label class="label">起始帧</label>
                    <input v-model.number="manualStart" class="input tiny" type="number" min="0" />
                  </div>
                  <div class="field">
                    <label class="label">帧数</label>
                    <input v-model.number="manualCount" class="input tiny" type="number" min="1" max="240" />
                  </div>
                </div>
                <div class="row-2">
                  <div class="field">
                    <label class="label">步进</label>
                    <input v-model.number="manualStep" class="input tiny" type="number" min="1" max="50" />
                  </div>
                  <div class="field">
                    <label class="label">帧率 (fps)</label>
                    <input
                      class="input tiny"
                      type="number"
                      min="1"
                      max="60"
                      :value="frameRate"
                      @input="((rateDirty = true), (frameRate = Number(($event.target as HTMLInputElement).value) || 1))"
                    />
                  </div>
                </div>
              </template>

              <div class="frame-bar">
                <p class="note">
                  源动画 <b>{{ sourceFrameCount || "—" }}</b> 帧，将写入
                  <b>{{ extractedFrames.length ? keptFrames.length : "—" }}</b> 帧
                  <template v-if="sourceFps > 0"> · 源 {{ sourceFps }} fps</template>
                  <span v-if="extractBusy">（抽帧中…）</span>
                </p>
                <button
                  class="btn btn-ghost btn-sm"
                  :disabled="!extractedFrames.length || extractBusy"
                  @click="pickerOpen = true"
                >
                  <Icon name="image" :size="13" /> 逐帧挑选
                </button>
              </div>
            </template>
          </div>

          <!-- 4. 打包明细：体积 / VMT / mip 三段共用一张卡 -->
          <div class="card panel">
            <div class="panel-head">
              <h2>打包明细</h2>
              <div class="head-actions">
                <div class="mini-seg">
                  <button
                    class="mini-seg-btn"
                    :class="{ active: sprayDetailTab === 'pack' }"
                    @click="sprayDetailTab = 'pack'"
                  >
                    体积
                  </button>
                  <button
                    class="mini-seg-btn"
                    :class="{ active: sprayDetailTab === 'vmt' }"
                    @click="sprayDetailTab = 'vmt'"
                  >
                    VMT
                  </button>
                  <button
                    class="mini-seg-btn"
                    :class="{ active: sprayDetailTab === 'mip' }"
                    @click="sprayDetailTab = 'mip'"
                  >
                    mip
                  </button>
                </div>
              </div>
            </div>

            <template v-if="sprayDetailTab === 'pack'">
              <div class="est">
                <div class="est-total" :class="plan ? (overLimit ? 'state-bad' : 'state-ok') : ''">
                  <span class="est-label">
                    {{ filesMode ? "预估 VTF + VMT" : "预估成品 VPK" }}
                    <span v-if="plan" class="est-state">
                      {{ overLimit ? "超出" : "未超" }}
                      {{ (plan.l4d2Limit / 1024).toFixed(0) }} KB
                    </span>
                  </span>
                  <strong class="est-num">{{
                    plan
                      ? formatBytes(filesMode ? plan.vtfBytes + plan.vmtBytes : plan.vpkBytes)
                      : "—"
                  }}</strong>
                  <i>{{ filesMode ? "只含两个导出文件" : "各文件原始数据之和，未压缩" }}</i>
                </div>
                <div class="est-rows">
                  <div :class="{ 'row-bad': overLimit }">
                    <span>贴图 VTF（{{ sprayItems.length || 1 }} 张合计）</span>
                    <b class="mono">{{ plan ? formatBytes(plan.vtfBytes) : "—" }}</b>
                  </div>
                  <div><span>像素格式</span><b class="mono">{{ SPRAY.format.toUpperCase() }}</b></div>
                  <div><span>材质 VMT</span><b class="mono">{{ vmtSizeLabel }}</b></div>
                  <div><span>addoninfo.txt</span><b class="mono">{{ filesMode ? "不生成" : plan ? formatBytes(plan.addonInfoBytes) : "—" }}</b></div>
                  <div><span>喷漆清单 manifest</span><b class="mono">{{ filesMode ? "不生成" : plan ? formatBytes(plan.manifestBytes) : "—" }}</b></div>
                  <div><span>封面 addonimage</span><b class="mono">{{ filesMode || !plan?.coverBytes ? "不生成" : formatBytes(plan.coverBytes) }}</b></div>
                  <div><span>动画帧数</span><b class="mono">{{ plan ? plan.frames : "—" }}</b></div>
                  <div><span>mipmap 级数</span><b class="mono">{{ plan ? plan.mipCount : "—" }}</b></div>
                </div>

                <p v-if="overLimit" class="warn-note">
                  ⚠️
                  {{ (plan?.items ?? []).filter((i) => i.overLimit).map((i) => i.label || i.name).join("、") }}
                  超过 L4D2 单张喷漆上限 {{ ((plan?.l4d2Limit ?? 0) / 1024).toFixed(0) }} KB，游戏里可能不加载。
                  建议换 DXT1 / 降尺寸 / 减帧数。
                </p>

                <!-- 逐张明细：哪一张大、哪一张超，一眼看到。清空后不再摆一行幽灵 -->
                <ul v-if="plan && plan.items.length && sprayItems.length" class="est-items">
                  <li v-for="(it, i) in plan.items" :key="it.name" :class="{ bad: it.overLimit }">
                    <span class="mono idx">{{ i + 1 }}</span>
                    <span class="nm">{{ it.label || it.name }}</span>
                    <span class="mono sz">{{ it.frames }} 帧 · {{ formatBytes(it.vtfBytes) }}</span>
                  </li>
                </ul>

                <p class="note">
                  按当前设置实时估算，不含 VPK 目录索引的几十字节。
                  <template v-if="hdMode">
                    高清档宽高不是 2 的幂，只写单帧、不带 mipmap；生成时需传输约
                    {{ formatBytes(transferBase64Bytes) }}，请耐心等待。
                  </template>
                  <template v-else-if="SPRAY.width >= 1024">
                    1024 尺寸像素较大，生成时需传输约 {{ formatBytes(transferBase64Bytes) }}，请耐心等待。
                  </template>
                  <template v-else-if="animated && (plan?.frames ?? 0) > 1">
                    动图属实验性功能：L4D2 的 decal 贴图对多帧支持有限，若游戏里只显示第一帧属正常现象。
                  </template>
                </p>
              </div>
            </template>

            <template v-else-if="sprayDetailTab === 'vmt'">
              <pre v-if="SPRAY.vmt" class="vmt">{{
                plan && plan.items.length
                  ? plan.items[Math.max(0, activeItemIndex)]?.vmt || plan.vmt
                  : "（预览生成中…）"
              }}</pre>
              <p v-else class="hint">
                已关闭「生成材质 VMT」，只会输出贴图 <code class="mono">.vtf</code>。
              </p>
              <p v-if="SPRAY.vmt" class="hint">
                显示的是<b>当前选中那张</b>的 VMT，内容与最终成品里的完全一致。
              </p>
            </template>

            <template v-else>
              <div v-if="SPRAY.mipmaps && imageName" class="mip-grid">
                <div
                  v-for="(lv, i) in mipLevels"
                  :key="`${lv.w}x${lv.h}`"
                  class="mip-item"
                  :class="{ replaced: !!activeItem?.mipOverrides[i] }"
                >
                  <div
                    v-if="i > 0"
                    class="mip-thumb checker-strong"
                    :title="`点击替换 mip ${i} 的图片（自动缩到 ${lv.w}×${lv.h}）`"
                    role="button"
                    @click="pickMipOverride(i)"
                  >
                    <img v-if="mipThumbs[i]" :src="mipThumbs[i]" alt="" />
                    <span v-else class="faint">—</span>
                  </div>
                  <div v-else class="mip-thumb checker-strong">
                    <img v-if="mipThumbs[i]" :src="mipThumbs[i]" alt="" />
                    <span v-else class="faint">—</span>
                  </div>
                  <div class="mip-meta">
                    <span class="mip-idx">
                      {{ i === 0 ? "原图" : `mip ${i}` }}
                      <button
                        v-if="activeItem?.mipOverrides[i]"
                        class="mip-clear"
                        title="还原这一级"
                        @click.stop="clearMipOverride(i)"
                      >
                        ×
                      </button>
                    </span>
                    <b class="mono">{{ lv.w }} × {{ lv.h }}</b>
                    <span class="mono faint">
                      {{ formatBytes(lv.bytes) }}
                      <template v-if="mipFrameCount > 1">× {{ mipFrameCount }}</template>
                    </span>
                  </div>
                </div>
              </div>
              <p v-else-if="!SPRAY.mipmaps" class="hint">
                已关闭 mipmap：只写最大一级，远处会闪烁。可以在右边「贴图」里打开。
              </p>
              <p v-else class="hint">
                先导入一张图片，这里才会按当前设置列出每一级 mip 的实际体积。
              </p>
            </template>
          </div>
        </div>

        <!-- 右栏：设置。分组从上到下 = 先决定输出到哪，再决定贴图怎么压 -->
        <div class="card panel spray-settings">
          <div class="panel-head">
            <h2>设置</h2>
            <div class="head-actions">
              <button class="btn btn-ghost btn-sm" title="重置整个工作区" @click="resetSprayWorkspace">
                <Icon name="refresh" :size="13" /> 重置
              </button>
              <!-- 设置卡很长，再放一枚在标题行：改完尺寸 / 格式就能直接点，
                   不用一路滑到底；底部那枚给「看完明细顺手生成」的人 -->
              <button
                class="btn btn-primary btn-sm"
                :disabled="spraying || !sprayItems.length"
                @click="buildSpray"
              >
                <Icon name="wrench" :size="13" /> {{ spraying ? "生成中…" : "生成" }}
              </button>
            </div>
          </div>

          <div class="set-group">
            <h3>输出</h3>

            <div class="field">
              <label class="label">输出方式</label>
              <div class="seg">
                <SlideThumb />
                <button
                  class="seg-btn"
                  :class="{ active: outputChoice === 'library' }"
                  title="打成 VPK 写进当前库并记录，MOD 列表里可启用 / 排序 / 删除"
                  @click="outputChoice = 'library'"
                >
                  输出到库
                </button>
                <button
                  class="seg-btn"
                  :class="{ active: outputChoice === 'vpk-folder' }"
                  title="打成 VPK 只存到指定文件夹，不加入 MOD 列表"
                  @click="outputChoice = 'vpk-folder'"
                >
                  VPK 到文件夹
                </button>
                <button
                  class="seg-btn"
                  :class="{ active: outputChoice === 'files' }"
                  :title="
                    SPRAY.vmt
                      ? '只写 xxx.vtf 和 xxx.vmt 两个散文件到指定文件夹'
                      : '只写 xxx.vtf 一个散文件到指定文件夹'
                  "
                  @click="outputChoice = 'files'"
                >
                  {{ SPRAY.vmt ? "VTF + VMT" : "VTF" }}
                </button>
              </div>
            </div>

            <div v-if="outputChoice === 'files'" class="field">
              <label class="label">导出目录</label>
              <div class="row-inline">
                <input
                  v-model="SPRAY.outDir"
                  class="input mono"
                  placeholder="选一个目录，只写 <贴图名>.vtf 与 .vmt"
                  spellcheck="false"
                />
                <button class="btn btn-ghost btn-sm" @click="pickOutDir">
                  <Icon name="folder" :size="14" /> 选择
                </button>
              </div>
              <p class="hint">只在所选目录生成 &lt;贴图名&gt;.vtf 与 .vmt 两个文件，不建子目录。</p>
            </div>

            <template v-else>
              <div v-if="outputChoice === 'vpk-folder'" class="field">
                <label class="label">保存目录</label>
                <div class="row-inline">
                  <input
                    v-model="SPRAY.outDir"
                    class="input mono"
                    placeholder="选一个目录，只会写入 .vpk"
                    spellcheck="false"
                  />
                  <button class="btn btn-ghost btn-sm" @click="pickOutDir">
                    <Icon name="folder" :size="14" /> 选择
                  </button>
                </div>
                <p class="hint">
                  会生成 &lt;目录&gt;/{{ SPRAY.fileName || sprayNameOf(activeItem?.name ?? "") || "my_spray" }}.vpk，不进库。
                </p>
              </div>

              <div class="field">
                <label class="label">VPK 文件名</label>
                <input
                  v-model="SPRAY.fileName"
                  class="input"
                  :placeholder="sprayItems.length > 1 ? 'spray_pack' : '留空用贴图名'"
                  spellcheck="false"
                />
              </div>

              <div class="switch-row">
                <div>
                  <strong>生成封面</strong>
                  <i>在 VPK 根目录写 addonimage.jpg，MOD 列表显示缩略图</i>
                </div>
                <ToggleSwitch
                  :model-value="SPRAY.cover"
                  @update:model-value="SPRAY.cover = $event"
                />
              </div>
            </template>
          </div>

          <div class="set-group">
            <h3>打包信息</h3>
            <div class="row-2">
              <div class="field">
                <label class="label">合集名称</label>
                <input v-model="SPRAY.title" class="input" placeholder="我的喷漆" />
                <p class="hint">
                  写进 <code class="mono">addoninfo.txt</code>，也是 MOD 列表里显示的名字。
                </p>
              </div>
              <div class="field">
                <label class="label">作者</label>
                <input v-model="SPRAY.author" class="input" placeholder="留空则写 SafeRoom" />
              </div>
            </div>
          </div>

          <div class="set-group">
            <h3>贴图</h3>

            <div class="field">
              <label class="label">尺寸</label>
              <div class="seg">
                <SlideThumb />
                <button
                  v-for="preset in SIZES"
                  :key="preset.label"
                  class="seg-btn"
                  :class="{ active: SPRAY.width === preset.w && SPRAY.height === preset.h }"
                  :title="preset.hint"
                  @click="onSizeChange(preset)"
                >
                  {{ preset.label }}<span v-if="preset.hd" class="seg-tag">高清</span>
                </button>
              </div>
            </div>

            <div class="field">
              <label class="label">缩放方式</label>
              <div class="seg">
                <SlideThumb />
                <button
                  v-for="mode in FIT_MODES"
                  :key="mode.key"
                  class="seg-btn"
                  :class="{ active: SPRAY.fit === mode.key }"
                  :title="mode.hint"
                  @click="((SPRAY.fit = mode.key), renderPreview())"
                >
                  {{ mode.label }}
                </button>
              </div>
            </div>

            <div class="field">
              <label class="label">像素格式</label>
              <div class="seg">
                <SlideThumb />
                <button
                  class="seg-btn"
                  :class="{ active: SPRAY.format === 'dxt5' }"
                  :disabled="hdMode"
                  :title="hdMode ? '高清单帧只支持 DXT1' : 'BC3 块压缩，体积约 1/4，带插值透明 —— 推荐'"
                  @click="SPRAY.format = 'dxt5'"
                >
                  DXT5
                </button>
                <button
                  class="seg-btn"
                  :class="{ active: SPRAY.format === 'dxt1' }"
                  title="BC1 块压缩，体积约 1/8，只有 1 位透明"
                  @click="SPRAY.format = 'dxt1'"
                >
                  DXT1
                </button>
                <button
                  class="seg-btn"
                  :class="{ active: SPRAY.format === 'bgra8888' }"
                  :disabled="hdMode"
                  :title="hdMode ? '高清单帧只支持 DXT1' : '无损，支持 8 位透明，体积最大'"
                  @click="SPRAY.format = 'bgra8888'"
                >
                  BGRA8888
                </button>
                <button
                  class="seg-btn"
                  :class="{ active: SPRAY.format === 'bgr888' }"
                  :disabled="hdMode"
                  :title="hdMode ? '高清单帧只支持 DXT1' : '丢掉透明通道，无损'"
                  @click="SPRAY.format = 'bgr888'"
                >
                  BGR888
                </button>
              </div>
            </div>

            <div class="switch-row">
              <div>
                <strong>生成 mipmap</strong>
                <i>{{ hdMode ? "高清档必须关闭：1020 没法逐级减半" : "远处不闪烁，体积约 +33%；链明细见左侧「打包明细 · mip」" }}</i>
              </div>
              <ToggleSwitch
                :model-value="SPRAY.mipmaps"
                :disabled="hdMode"
                @update:model-value="SPRAY.mipmaps = $event"
              />
            </div>

            <div class="field">
              <label class="label">VTF 版本</label>
              <div class="seg">
                <SlideThumb />
                <button
                  v-for="v in VTF_VERSIONS"
                  :key="v.key"
                  class="seg-btn"
                  :class="{ active: SPRAY.version === v.key }"
                  :title="v.hint"
                  @click="SPRAY.version = v.key"
                >
                  {{ v.label }}
                </button>
              </div>
            </div>
          </div>

          <div class="set-group">
            <h3>材质 VMT</h3>

            <div class="switch-row">
              <div>
                <strong>生成材质 VMT</strong>
                <i>{{
                  SPRAY.vmt
                    ? "定义贴图怎么渲染：$basetexture、透明、动画代理"
                    : "已关闭：只输出贴图，需要你自己写一份 VMT"
                }}</i>
              </div>
              <ToggleSwitch :model-value="SPRAY.vmt" @update:model-value="SPRAY.vmt = $event" />
            </div>

            <div class="field">
              <label class="label">着色器</label>
              <div class="seg">
                <SlideThumb />
                <button
                  v-for="s in SHADERS"
                  :key="s.key"
                  class="seg-btn"
                  :class="{ active: SPRAY.shader === s.key }"
                  :title="s.hint"
                  @click="SPRAY.shader = s.key"
                >
                  {{ s.label }}
                </button>
              </div>
            </div>

            <!-- 开关下面两块内容互斥：开→VMT 设置，关→警告。用 Transition 做收起/展开 -->
            <Transition name="fold" mode="out-in">
              <div v-if="SPRAY.vmt" key="vmt-on" class="subpanel">
                <div class="subpanel-head">
                  <strong>VMT 相关设置</strong>
                  <span class="faint">写进材质参数</span>
                </div>

                <div class="switch-row">
                  <div>
                    <strong>半透明</strong>
                    <i>写入 $translucent / $vertexalpha</i>
                  </div>
                  <ToggleSwitch
                    :model-value="SPRAY.translucent"
                    @update:model-value="SPRAY.translucent = $event"
                  />
                </div>
                <div class="switch-row">
                  <div>
                    <strong>穿透显示</strong>
                    <i>加 $ignorez，隔墙也能看到</i>
                  </div>
                  <ToggleSwitch :model-value="SPRAY.ignoreZ" @update:model-value="SPRAY.ignoreZ = $event" />
                </div>
              </div>
              <p v-else key="vmt-off" class="warn-note">
                没有 .vmt 时包里只有一张贴图：游戏不会自己找到它，透明 / 着色器 / 动图代理也全部失效。
                只有「已经有现成 VMT，只想换一张贴图」时才建议关掉。
              </p>
            </Transition>
          </div>

          <div class="build-row">
            <button
              class="btn btn-primary build"
              :disabled="spraying || !sprayItems.length"
              @click="buildSpray"
            >
              <Icon name="wrench" :size="15" />
              {{
                spraying
                  ? buildProgress
                    ? `${buildProgress}…`
                    : "生成中…"
                  : filesMode
                    ? SPRAY.vmt
                      ? "导出 VTF + VMT"
                      : "导出 VTF"
                    : vpkToFolder
                      ? "生成 VPK 并导出"
                      : sprayItems.length > 1
                        ? `打包 ${sprayItems.length} 张并加入库`
                        : "生成喷漆并加入库"
              }}
            </button>
          </div>
        </div>
      </div>
    </div>


    <!-- ================= VPK ================= -->
    <div v-else-if="tab === 'vpk'" class="pane">
      <div class="vpk-grid">
        <div ref="vpkCardEl" class="card panel">
          <div class="panel-head vpk-head">
            <!-- 标题和事实串打包成一组：这样标题行的两端只跟「四个按钮」分，
                 按钮放不下就整块落到下一行、贴右，不会夹在中间把事实串挤开 -->
            <div class="vpk-title">
              <h2>结构预览</h2>
              <!-- 文件名 / 版本 / 文件数跟标题同一行：这三个是「这个包是什么」，
                   跟右边四个操作按钮属于两类信息，别各占一行 -->
              <div v-if="vpk" class="vpk-facts">
                <span class="mono" :title="vpk.fileName">{{ vpk.fileName }}</span>
                <span class="chip">v{{ vpk.version }}</span>
                <span class="chip">{{ vpk.fileCount }} 个文件 · {{ formatBytes(vpk.totalBytes) }}</span>
              </div>
            </div>
            <div class="head-actions">
              <button
                class="btn btn-ghost btn-sm"
                :disabled="vpkBusy === 'open'"
                title="选一个本地 .vpk 文件打开"
                @click="openVpk"
              >
                <Icon name="folder" :size="14" /> 打开
              </button>
              <button
                class="btn btn-ghost btn-sm"
                :disabled="!vpk && !showingVtf && !vpkEntry"
                title="关闭当前 VPK，把结构树、筛选和预览重置到初始状态"
                @click="closeVpk"
              >
                <Icon name="x" :size="14" /> 关闭
              </button>
              <button class="btn btn-ghost btn-sm" :disabled="!vpk || vpkBusy === 'extract'" @click="extractVpk">
                <Icon name="package" :size="14" /> 解包
              </button>
              <button class="btn btn-ghost btn-sm" title="把目录封成一个 vpk" @click="packOpen = true">
                <Icon name="package" :size="14" /> 封包
              </button>
            </div>
          </div>

          <div v-if="!vpk" class="empty-mini">
            <Icon name="package" :size="22" />
            <p>选一个 vpk 文件看它的内部结构</p>
            <span class="faint">只读目录树，不会解压出文件</span>
          </div>

          <template v-else>
            <!-- 筛选框只占一小段（长 placeholder 会把整行撑满），展开/收起紧跟在它后面 -->
            <div class="vpk-tools">
              <!-- 按文件名筛选：两万多个文件的包，靠点目录一层层找太慢 -->
              <label class="vpk-search">
                <Icon name="search" :size="13" class="vpk-search-icon" />
                <input
                  v-model="vpkFilter"
                  class="input"
                  placeholder="筛选文件名，可带目录（hud/vgui）"
                  spellcheck="false"
                  title="按文件名筛选，也可以带目录，例如 hud / materials/vgui"
                  @keydown.esc="vpkFilter = ''"
                />
                <button
                  v-if="vpkFilter"
                  class="clear"
                  title="清空筛选（Esc）"
                  @click.prevent="vpkFilter = ''"
                >
                  <Icon name="x" :size="11" />
                </button>
              </label>

              <span class="facts-actions">
                <button
                  class="link"
                  :disabled="!!filterQuery || allExpanded"
                  :title="filterQuery ? '筛选时命中的分支已经全部展开' : ''"
                  @click="expandAll"
                >
                  <Icon name="arrowDown" :size="11" /> 全部展开
                </button>
                <button
                  class="link"
                  :disabled="!!filterQuery || !expandablePaths.length"
                  :title="filterQuery ? '筛选时命中的分支已经全部展开' : ''"
                  @click="collapseAll"
                >
                  <Icon name="arrowUp" :size="11" /> 全部收起
                </button>
              </span>

              <span v-if="filterQuery" class="vpk-hit" :class="{ none: !filterHits.files }">
                {{
                  filterHits.files
                    ? `筛出 ${filterHits.files} 个文件`
                    : `没有文件名包含「${vpkFilter.trim()}」的条目`
                }}
              </span>
            </div>

            <!-- 行数很多的包（几千个文件）不做过渡：几百个元素同时 FLIP 会明显掉帧，
                 这时 View 是「一眼扫完」，动画反而碍事 -->
            <TransitionGroup
              v-if="treeRows.length"
              :name="treeRows.length > 300 ? 'tree-off' : 'tree'"
              tag="div"
              class="tree"
              @scroll.passive="onTreeScroll"
            >
              <div
                v-for="row in treeRows"
                :key="row.node.path + row.depth"
                class="tree-row"
                :class="{
                  file: row.node.kind === 'file',
                  expandable: row.expandable,
                  active: activePath === row.node.path,
                }"
                :style="{ paddingLeft: `${8 + row.depth * 14}px` }"
                :data-path="row.node.path"
                :title="row.node.kind === 'file' ? '点击查看内容' : ''"
                @click="openEntry(row.node)"
                @contextmenu.prevent="onTreeMenu(row.node, $event)"
              >
                <Icon
                  :name="nodeIcon(row.node)"
                  :size="12"
                  class="tree-icon"
                  :class="{
                    folded:
                      row.node.kind === 'dir' &&
                      (filterQuery ? filterClosed.has(row.node.path) : !expanded[row.node.path]),
                  }"
                />
                <span class="tree-name">{{ row.node.name }}</span>
                <!-- 右侧两列定宽：文件行「CRC + 大小」，目录行「N 项 + 大小」，
                     列宽一致才能上下对齐着看 -->
                <span class="tree-tail">
                  <span
                    class="tree-crc"
                    :class="{ dir: row.node.kind !== 'file', empty: row.node.kind === 'file' && !row.node.crc }"
                    :title="
                      row.node.kind !== 'file'
                        ? ''
                        : row.node.crc
                          ? '目录树里记录的 CRC32（不校验 preload 段）'
                          : '打包时没填 CRC（目录树里记 0），这一条没法做内容校验'
                    "
                  >
                    {{
                      row.node.kind === "file"
                        ? formatCrc(row.node.crc)
                        : `${row.node.children.length} 项`
                    }}
                  </span>
                  <span class="tree-size">
                    {{
                      formatBytes(
                        row.node.kind === "file"
                          ? row.node.size
                          : (dirBytes.get(row.node.path) ?? 0),
                      )
                    }}
                  </span>
                </span>
              </div>
            </TransitionGroup>

            <div v-if="!treeRows.length" class="empty-mini tree-empty">
              <Icon :name="filterQuery ? 'search' : 'package'" :size="20" />
              <p v-if="filterQuery">包里没有文件名包含「{{ vpkFilter.trim() }}」的条目</p>
              <p v-else>这个包里没有文件</p>
              <span v-if="filterQuery" class="faint">换个关键字试试，Esc 可以清空筛选</span>
            </div>
          </template>
        </div>

        <div class="vpk-side">
          <!-- 预览：点结构树里的文件就在这里显示，不再盖一层抽屉 -->
          <div class="card panel preview-panel">
            <div class="panel-head">
              <h2>预览</h2>
              <div class="head-actions">
                <button
                  v-if="isSoundCacheEntry"
                  class="btn btn-ghost btn-sm"
                  title="在工具箱「音效缓存」里解码分析这个 sound.cache"
                  @click="openSoundCacheTab"
                >
                  <Icon name="audio" :size="13" /> 音效缓存
                </button>
                <button
                  v-if="showingVtf"
                  class="btn btn-ghost btn-sm"
                  title="mip、帧、缩放、标志位这些细活在「VTF 解析」页里做"
                  @click="openVtfTab"
                >
                  <Icon name="external" :size="13" /> VTF 解析
                </button>
                <!-- 复制挪到标题行，跟「导出 / 清空」排一起：以前在面板最底下，
                     内容是在框里滚的，滚到一半想复制还得先滑到底。
                     两颗文字按钮在这块（320px 宽的卡片）放不下，会把导出/清空挤到
                     第二行，所以收成一颗「复制 ▸」，两档跟删除 ▸ 一个做法。 -->
                <button
                  v-if="!showingVtf && vpkEntry?.text"
                  class="btn btn-ghost btn-sm"
                  title="复制这个文件的原文或 JSON"
                  @click="openCopyMenu"
                >
                  <Icon name="copy" :size="13" /> 复制
                </button>
                <button
                  class="btn btn-ghost btn-sm"
                  :disabled="!activePath || exportingEntry"
                  title="把当前预览的文件按原始字节导出到本地"
                  @click="exportActiveEntry"
                >
                  <Icon name="download" :size="13" />
                  {{ exportingEntry ? "导出中…" : "导出" }}
                </button>
                <button class="btn btn-ghost btn-sm" :disabled="!activePath" @click="closeEntry">
                  <Icon name="x" :size="13" /> 清空
                </button>
              </div>
            </div>

            <VtfInlinePreview v-if="showingVtf" :source="vtfSource" />
            <VpkFileDrawer
              v-else
              inline
              :entry="vpkEntry"
              :loading="vpkEntryLoading"
              :pending="vpkPending"
              @close="closeEntry"
            />

            <div v-if="!showingVtf && !vpkEntry && !vpkEntryLoading" class="empty-mini">
              <Icon name="file" :size="22" />
              <p>左边点一个文件看内容</p>
              <span class="faint">图片、音效、addoninfo.txt、.vtf 都在这里预览</span>
            </div>
          </div>
        </div>
      </div>

      <Transition name="ovl">
        <VpkPackDialog v-if="packOpen" @close="packOpen = false" />
      </Transition>
      <ContextMenu
        v-if="treeMenu"
        :x="treeMenu.x"
        :y="treeMenu.y"
        :items="treeMenu.items"
        @close="treeMenu = null"
      />
      <ContextMenu
        v-if="copyMenu"
        :x="copyMenu.x"
        :y="copyMenu.y"
        :items="copyMenu.items"
        @close="copyMenu = null"
      />
    </div>

    <!-- ================= VTF 解析 ================= -->
    <div v-else-if="tab === 'vtf'" class="pane pane-vtf">
      <VtfInspector :source="vtfSource" @loaded="vtfSource = $event" @close="closeVtf" />
    </div>

    <!-- ================= 自定义准星 ================= -->
    <div v-else-if="tab === 'crosshair'" class="pane">
      <div class="xh-grid">
        <!-- 预览 -->
        <div class="card panel xh-preview-panel">
          <div class="panel-head">
            <h2>预览</h2>
            <div class="head-actions">
              <span class="chip">
                粗细 {{ xhair.thickness }} · {{ xhair.dynamic ? "动态" : "静态" }}
              </span>
            </div>
          </div>

          <div class="xh-stage" :class="`xh-bg-${xhBackground}`">
            <!-- 背景切换：不同底色检验准星在各种明暗环境下的可见度 -->
            <div class="xh-bg-switch" role="group" aria-label="切换预览背景">
              <button
                v-for="bg in XH_BACKGROUNDS"
                :key="bg.key"
                class="xh-bg-dot"
                :class="[`dot-${bg.key}`, { active: xhBackground === bg.key }]"
                :aria-label="bg.label"
                :aria-pressed="xhBackground === bg.key"
                @click="xhBackground = bg.key"
              ></button>
            </div>

            <!-- 准星层：正方形，准星精确居中 -->
            <div class="xh-viewport">
              <!-- 准星四臂 -->
              <div class="xh-arms" :style="{ opacity: String(xhairOpacity) }">
                <div
                  v-for="arm in xhairArms"
                  :key="arm.key"
                  class="xh-arm"
                  :style="{ ...arm.style, background: xhairColor }"
                ></div>
              </div>
            </div>
          </div>

          <p class="hint">
            <template v-if="xhair.dynamic">
              动态准星在游戏里会随武器散布张开 —— 不同枪的散布不一样，
              这里只画<strong>基础形态</strong>（动态关闭时的大小）。
            </template>
            <template v-else>
              静态准星永远是固定大小（竞技玩家常用）。
            </template>
          </p>

          <!-- 配色预设 -->
          <div class="panel-head">
            <h2>配色预设</h2>
          </div>
          <div class="xh-presets">
            <button
              v-for="p in CROSSHAIR_PRESETS"
              :key="p.name"
              class="xh-preset"
              :title="p.note"
              @click="applyPreset(p.state)"
            >
              <span
                class="xh-dot"
                :style="{
                  background: `rgb(${p.state.red ?? xhair.red}, ${p.state.green ?? xhair.green}, ${p.state.blue ?? xhair.blue})`,
                  opacity: String((p.state.alpha ?? xhair.alpha) / 255),
                }"
              ></span>
              <span class="xh-preset-name">{{ p.name }}</span>
            </button>
          </div>
        </div>

        <!-- 参数 -->
        <div class="card panel">
          <div class="panel-head">
            <h2>参数</h2>
            <div class="head-actions">
              <button class="btn btn-ghost btn-sm" @click="resetCrosshair">
                <Icon name="refresh" :size="13" /> 恢复默认
              </button>
            </div>
          </div>

          <!-- 颜色 -->
          <div class="field">
            <label class="label">
              <span>颜色</span>
              <span class="mono faint">{{ xhair.red }}, {{ xhair.green }}, {{ xhair.blue }}</span>
            </label>
            <div class="xh-rgb">
              <label class="xh-chan">
                <span>R</span>
                <input v-model.number="xhair.red" class="input mono" type="number" min="0" max="255" />
              </label>
              <label class="xh-chan">
                <span>G</span>
                <input v-model.number="xhair.green" class="input mono" type="number" min="0" max="255" />
              </label>
              <label class="xh-chan">
                <span>B</span>
                <input v-model.number="xhair.blue" class="input mono" type="number" min="0" max="255" />
              </label>
              <label class="xh-chan xh-chan-color">
                <span class="faint">色板</span>
                <input v-model="xhairHex" class="xh-color" type="color" />
              </label>
            </div>
          </div>

          <!-- 透明度 -->
          <div class="field">
            <label class="label">
              <span>透明度</span>
              <span class="mono faint">{{ xhair.alpha }}</span>
            </label>
            <input
              v-model.number="xhair.alpha"
              class="xh-range"
              type="range"
              min="0"
              max="255"
              step="1"
            />
          </div>

          <!-- 粗细 -->
          <div class="field">
            <label class="label">
              <span>粗细</span>
              <span class="mono faint">{{ xhair.thickness }} 像素</span>
            </label>
            <input
              v-model.number="xhair.thickness"
              class="xh-range"
              type="range"
              min="1"
              max="5"
              step="1"
            />
          </div>

          <!-- 动态 -->
          <div class="field xh-field-row">
            <label class="label">动态准星</label>
            <ToggleSwitch
              :model-value="xhair.dynamic === 1"
              @update:model-value="xhair.dynamic = $event ? 1 : 0"
            />
          </div>
        </div>

        <!-- 交付 -->
        <div class="card panel xh-code-panel">
          <div class="panel-head">
            <h2>控制台代码</h2>
            <div class="head-actions">
              <button class="btn btn-primary btn-sm" @click="copyXhairConsole">
                <Icon name="copy" :size="13" /> 复制代码
              </button>
            </div>
          </div>

          <p class="hint">
            进游戏按 <kbd>~</kbd> 呼出控制台，整段粘进去回车即可生效
          </p>
          <pre class="xh-code mono">{{ xhairConsoleCode }}</pre>

          <div class="panel-head">
            <h2>autoexec.cfg</h2>
            <div class="head-actions">
              <button class="btn btn-ghost btn-sm" @click="copyXhairAutoexec">
                <Icon name="copy" :size="13" /> 复制片段
              </button>
            </div>
          </div>
          <p class="hint">
            粘到 <span class="mono">left4dead2\cfg\autoexec.cfg</span>，每次开游戏自动生效。
          </p>
          <pre class="xh-code mono">{{ xhairAutoexec }}</pre>
        </div>
      </div>
    </div>

    <!-- ================= 服务器 ================= -->
    <!-- ================= SteamID 转换 ================= -->
    <div v-else-if="tab === 'steamid'" class="pane">
      <SteamIdTool />
    </div>

    <!-- ================= 游戏路径 ================= -->
    <div v-else-if="tab === 'vanilla'" class="pane pane-vanilla">
      <VanillaPathsTool @open-vpk="openVpkEntry" />
    </div>

    <!-- ================= 人物资源 ================= -->
    <div v-else-if="tab === 'characters'" class="pane pane-characters">
      <CharacterResourcesTool @open-vpk="openVpkEntry" />
    </div>

    <!-- ================= 音效缓存 ================= -->
    <div v-else-if="tab === 'soundcache'" class="pane pane-soundcache">
      <SoundCacheTool :preset="soundCachePreset" @consumed="soundCachePreset = null" />
    </div>

    <!-- ================= 物品档案 ================= -->
    <div v-else-if="tab === 'weaponres'" class="pane pane-weaponres">
      <WeaponResourcesTool @open-vpk="openVpkEntry" />
    </div>

    <!-- ================= SMX 反编译 ================= -->
    <div v-else-if="tab === 'smx'" class="pane pane-smx">
      <SmxDecompiler :preset="smxPreset" @consumed="smxPreset = null" />
    </div>

    <div v-else class="pane pane-server">
      <div class="card panel">
        <div class="panel-head">
          <h2>服务器搜索</h2>
          <div class="head-actions">
            <div class="seg">
              <SlideThumb />
              <button
                class="seg-btn"
                :class="{ active: serverTab === 'all' }"
                :title="`本次搜索到、没被任何规则挡住的服务器（${freeRows.length} 台）`"
                @click="serverTab = 'all'"
              >
                全部 {{ freeRows.length || "" }}
              </button>
              <button
                class="seg-btn"
                :class="{ active: serverTab === 'fav' }"
                @click="showFavorites"
              >
                <Icon name="star" :size="12" /> 收藏 {{ favorites.length || "" }}
              </button>
              <button
                class="seg-btn"
                :class="{ active: serverTab === 'shielded' }"
                :title="`命中屏蔽规则、不进「全部」的服务器（本次 ${shieldedCount} 台）`"
                @click="serverTab = 'shielded'"
              >
                <Icon name="shield" :size="12" /> 已屏蔽 {{ shieldedCount || "" }}
              </button>
              <button
                class="seg-btn"
                :class="{ active: serverTab === 'black' }"
                :title="`你明确拉黑的服务器（本次 ${blackCount} 台）`"
                @click="serverTab = 'black'"
              >
                <Icon name="ban" :size="12" /> 黑名单 {{ blackCount || "" }}
              </button>
            </div>
            <select :value="region" class="input region" @change="onRegionChange">
              <option v-for="r in SERVER_REGIONS" :key="r.key" :value="r.key">{{ r.label }}</option>
            </select>
            <button class="btn btn-ghost btn-sm" :disabled="serverBusy" @click="browseServers">
              <Icon name="refresh" :size="14" :class="{ spin: serverBusy }" />
              {{ serverBusy ? "搜索中…" : "搜索" }}
            </button>
          </div>
        </div>

        <div class="manual">
          <input
            v-model="manualAddr"
            class="input mono"
            placeholder="直接查某台：1.2.3.4:27015"
            @keyup.enter="queryManual"
          />
          <button class="btn btn-ghost btn-sm" @click="queryManual">查询</button>
          <button class="btn btn-ghost btn-sm" @click="connect(manualAddr)">直连</button>
          <span v-if="servers.length" class="manual-count">
            已获取 {{ servers.length }} 台服务器<template v-if="shieldedCount || blackCount">
              （已屏蔽 {{ shieldedCount }} · 黑名单 {{ blackCount }}）</template>
          </span>
          <!-- 列表可能是上次留下的：把「这批数据什么时候拿的」写出来，别让人拿几小时前的
               人数当现在的，也提醒一句还能刷新 -->
          <span v-if="cacheStamp" class="cache-stamp" :title="`上次从网络获取：${cacheStamp}；要更新就点「刷新」`">
            上次获取 {{ cacheStamp }}
          </span>
        </div>

        <div v-if="servers.length || rows.length" class="filters">
          <Icon name="filter" :size="13" class="filter-mark" />
          <select v-model="filterMap" class="input f-map" title="按地图筛选（官方 / 第三方分组）">
            <option value="">全部地图</option>
            <option :value="MAP_SCOPE_OFFICIAL">只看官方图</option>
            <option :value="MAP_SCOPE_CUSTOM">只看第三方图</option>
            <optgroup v-for="g in mapGroups" :key="g.label" :label="g.label">
              <option v-for="m in g.maps" :key="m.map" :value="m.map">
                {{ m.map }}（{{ m.n }}）
              </option>
            </optgroup>
          </select>
          <select v-model="filterPlayers" class="input f-num" title="按人数筛选">
            <option v-for="f in PLAYER_FILTERS" :key="f.key" :value="f.key">{{ f.label }}</option>
          </select>
          <select v-model="filterPing" class="input f-num" title="按延迟筛选">
            <option v-for="f in PING_FILTERS" :key="f.key" :value="f.key">{{ f.label }}</option>
          </select>
          <select v-model="filterVac" class="input f-vac" title="按 VAC 状态筛选">
            <option v-for="f in VAC_FILTERS" :key="f.key" :value="f.key">{{ f.label }}</option>
          </select>
          <!-- 「清除」紧跟在下拉框后面，条数靠右：窗口窄的时候先换行的是它俩，
               不会像之前那样把按钮单独甩到第二行左侧 -->
          <button v-if="filterActive" class="f-clear" title="清除全部筛选" @click="clearFilters">
            <Icon name="x" :size="11" /> 清除
          </button>
          <!-- 右侧一组：筛选条数 + 规则 + 刷新当前列表 -->
          <span class="f-right">
            <span v-if="filterActive" class="f-count">
              {{ visibleRows.length }} / {{ rows.length }} 台
            </span>
            <!-- 全部拉黑：屏蔽列表是「被规则连累」的一批，整批不要时逐台点太累；
                 只在「已屏蔽」有内容时出现，平时不占位置 -->
            <button
              v-if="serverTab === 'shielded' && shieldedCount"
              class="f-refresh"
              :disabled="blackAllBusy"
              :title="`把「已屏蔽」里的 ${shieldedCount} 台全部加入黑名单（原屏蔽规则保留）`"
              @click="blacklistAllShielded"
            >
              <Icon name="ban" :size="12" /> {{ blackAllBusy ? "拉黑中…" : "全部拉黑" }}
            </button>
            <!-- 规则只在「已屏蔽」页签露出：那里才是「为什么被挡、怎么改规则」的地方，
                 在「全部」摆着只会让人以为它能筛什么 -->
            <button
              v-if="serverTab === 'shielded'"
              class="f-refresh"
              :title="
                blockedCount
                  ? `${blockedCount} 条屏蔽规则生效中，点此编辑`
                  : '管理屏蔽规则（按地址 / 服务器名 / 地图）'
              "
              @click="blockOpen = true"
            >
              <Icon name="shield" :size="12" /> 规则 {{ blockedCount || "" }}
            </button>
            <!-- 只跟「黑名单」页签走：导出的是那份持久名单，跟本次搜到几台无关 -->
            <button
              v-if="serverTab === 'black'"
              class="f-refresh"
              :disabled="!blackAddrs.size"
              :title="
                blackAddrs.size
                  ? `把 ${blackAddrs.size} 条黑名单导出成 JSON（ver 6.0 / tag ipblacklist）`
                  : '黑名单是空的，没有可导出的地址'
              "
              @click="exportBlacklist"
            >
              <Icon name="download" :size="12" /> 导出
            </button>
            <button
              class="f-refresh"
              :disabled="refreshBusy"
              :title="`重新探测本页 ${pageRows.length} 台的延迟 / 人数 / 地图（不重新拉列表）`"
              @click="refreshRows()"
            >
              <Icon name="refresh" :size="12" :class="{ spin: refreshBusy }" />
              {{ refreshBusy ? "刷新中…" : "刷新" }}
            </button>
          </span>
        </div>

        <div v-if="serverError" class="alert error">
          <Icon name="alert" :size="15" />
          <div class="err-body">
            <span class="err-text">{{ serverError }}</span>
          </div>
        </div>

        <div v-if="serverTab === 'fav' && !favorites.length" class="empty-mini">
          <Icon name="star" :size="22" />
          <p>还没有收藏的服务器</p>
          <span class="faint">在列表里点星标就能收藏，下次直接从这里进服</span>
        </div>

        <div v-else-if="serverTab === 'shielded' && !shieldedRows.length" class="empty-mini">
          <Icon name="shield" :size="22" />
          <p>当前列表里没有命中屏蔽规则的服务器</p>
          <span class="faint">
            这个列表完全由规则推出来：被地址 / 服务器名 / 地图规则命中的服务器
            会自动出现在这里，并从「全部」里消失
          </span>
        </div>

        <div v-else-if="serverTab === 'black' && !blackRows.length" class="empty-mini">
          <Icon name="ban" :size="22" />
          <p>黑名单还是空的</p>
          <span class="faint">
            在列表里点禁止图标是「明确拉黑」某一台，只有这种操作才会进这里
          </span>
        </div>

        <div v-else-if="!rows.length && !serverBusy && !serverError" class="empty-mini">
          <Icon name="servers" :size="22" />
          <p>点「搜索」拉一批 L4D2 服务器</p>
          <span class="faint">
            列表来自自建的中转接口（Steam 的 key 在那边，不用自己申请）；
            单台服务器随时可以直接查 ip:port
          </span>
        </div>

        <div v-else-if="!visibleRows.length && !serverBusy && !serverError" class="empty-mini">
          <Icon name="filter" :size="22" />
          <p>没有符合筛选条件的服务器</p>
          <span class="faint">
            当前 {{ rows.length }} 台里一台都不满足；放宽延迟阈值或点「清除」看全部
          </span>
          <button class="btn btn-ghost btn-sm" @click="clearFilters">清除筛选</button>
        </div>

        <!-- 表格常驻：正在搜索 / 列表还没铺开时也把表头先立起来，别让人对着一片空白等 -->
        <div v-if="visibleRows.length || serverBusy" class="server-table">
          <div class="server-head">
            <span class="fav-col" />
            <button
              class="sort"
              :class="{ on: sortField === 'name' }"
              title="按服务器名排序（再点一次反向）"
              @click="toggleSort('name')"
            >
              服务器
              <Icon v-if="sortIcon('name')" :name="sortIcon('name')!" :size="10" />
            </button>
            <button
              class="sort"
              :class="{ on: sortField === 'map' }"
              title="按地图排序（再点一次反向）"
              @click="toggleSort('map')"
            >
              地图
              <Icon v-if="sortIcon('map')" :name="sortIcon('map')!" :size="10" />
            </button>
            <button
              class="sort num"
              :class="{ on: sortField === 'players' }"
              title="按人数排序（再点一次反向）"
              @click="toggleSort('players')"
            >
              人数
              <Icon v-if="sortIcon('players')" :name="sortIcon('players')!" :size="10" />
            </button>
            <button
              class="sort num"
              :class="{ on: sortField === 'ping' }"
              title="按延迟排序（再点一次反向）"
              @click="toggleSort('ping')"
            >
              延迟
              <Icon v-if="sortIcon('ping')" :name="sortIcon('ping')!" :size="10" />
            </button>
            <span>标记</span>
            <button
              v-if="sortField"
              class="sort-reset"
              title="恢复默认顺序"
              @click="sortField = null"
            >
              默认序
            </button>
          </div>
          <div
            v-for="s in pageRows"
            :key="s.addr"
            class="server-row"
            :class="{
              offline: !s.online || !s.name || s.name === '（未响应）',
              picking: serverDetail?.info.addr === s.addr,
              flash: flashAddrs.has(s.addr),
            }"
            title="点击查看服务器详情"
            @click="openServerDetail(s.addr)"
          >
            <button
              class="fav"
              :class="{ on: favorites.includes(s.addr) }"
              :title="favorites.includes(s.addr) ? '取消收藏' : '收藏这台服务器'"
              @click.stop="toggleFav(s.addr)"
            >
              <Icon name="star" :size="14" />
            </button>
            <div class="server-name">
              <strong>{{ s.name || "（未响应）" }}</strong>
              <i class="mono">
                {{ s.addr }}<template v-if="s.blockedBy"> · {{ blockReason(s.blockedBy) }}</template>
              </i>
            </div>
            <span class="mono map">{{ s.map || "—" }}</span>
            <span class="num">
              <b :class="{ full: s.players >= s.maxPlayers }">{{ s.players }}</b>/{{ s.maxPlayers }}
            </span>
            <span
              class="num ping"
              :class="{
                high: s.pingMs > 120,
                mid: s.pingMs > 60 && s.pingMs <= 120,
                dead: s.pinged && !s.pingMs,
                unknown: !s.pinged,
              }"
            >
              <template v-if="s.pingMs">{{ s.pingMs }}ms</template>
              <template v-else-if="s.pinged">无响应</template>
              <template v-else>—</template>
            </span>
            <span class="marks">
              <span v-if="s.password" class="chip warn">密码</span>
              <span v-if="s.vac" class="chip ok">VAC</span>
              <span v-if="s.bots" class="chip">{{ s.bots }} bot</span>
            </span>
            <div class="row-actions">
              <button
                class="row-refresh"
                :disabled="rowBusy.has(s.addr)"
                :title="`只重查这一台：延迟 / 人数 / 地图（${s.addr}）`"
                @click.stop="refreshOne(s.addr)"
              >
                <Icon name="refresh" :size="14" :class="{ spin: rowBusy.has(s.addr) }" />
              </button>
              <button
                v-if="s.blockedBy?.kind === 'black'"
                class="shield ban stay"
                title="移出黑名单"
                @click.stop="unblacklistServer(s)"
              >
                <Icon name="x" :size="16" />
              </button>
              <button
                v-else
                class="shield ban"
                :title="s.blockedBy ? '改成明确拉黑（挪进「黑名单」）' : '拉黑这台（进「黑名单」）'"
                @click.stop="blacklistServer(s)"
              >
                <Icon name="ban" :size="16" />
              </button>
              <button class="btn btn-primary btn-sm" @click.stop="connect(s.addr)">
                <Icon name="play" :size="13" /> 进服
              </button>
            </div>
          </div>
          <!-- 表头已经立起来了，行还没到：给一行占位，别让空表看着像坏了 -->
          <div v-if="!pageRows.length" class="server-loading">
            <Icon name="refresh" :size="14" class="spin" />
            正在获取服务器列表…
          </div>
        </div>

        <div v-if="visibleRows.length" class="list-foot">
          <span class="faint">
            共 {{ visibleRows.length }} 台<template v-if="moreRows">，已显示 {{ pageRows.length }}</template>；
            延迟只测了已经放出来的那批，其余显示「—」，行尾 ↻ 可以单独探一台
          </span>
          <button
            v-if="moreRows"
            class="btn btn-ghost btn-sm"
            @click="showMore()"
          >
            再显示 {{ Math.min(moreRows, pageStep) }} 台
          </button>
        </div>
      </div>

      <Transition name="ovl">
        <ServerBlockDialog
          v-if="blockOpen"
          :rules="blocks"
          :busy="blockBusy"
          @close="blockOpen = false"
          @save="saveBlocks"
        />
      </Transition>

    </div>

    <Transition name="ovl">
      <FramePickerDialog
        v-if="pickerOpen"
        :frames="extractedFrames"
        :keep="frameKeep"
        :width="SPRAY.width"
        :height="SPRAY.height"
        :fps="frameRate"
        :source-fps="sourceFps"
        :source-frames="sourceFrameCount"
        @update:keep="frameKeep = $event"
        @update:fps="((frameRate = $event), (rateDirty = true))"
        @close="pickerOpen = false"
      />
    </Transition>
  </section>
</template>

<style scoped>
.view {
  height: 100%;
  overflow-y: auto;
  padding: 22px 26px 30px;
}

/*
 * 服务器页：整页不滚，滚动交给列表。
 *
 * 一屏能看十几台就够了，几千台那种列表整页滚起来会把搜索框、筛选条、页签
 * 一起滚走——翻到后面想换个筛选还得先滚回去。
 */
.view.view-fit {
  display: flex;
  flex-direction: column;
  overflow-y: auto;
}

/*
 * 铺满型子页统一不画外层滚动条 —— 见文件末尾 .view 系列那条公共规则。
 */

/* 除列表块以外都按自身高度占位，窗口变矮时宁可裁列表也不挤压工具栏 */
.view-fit > :not(.pane-server) {
  flex-shrink: 0;
}

.pane-server {
  flex: 1;
  min-height: 0;
  display: flex;
  flex-direction: column;
}

.pane-server .panel {
  flex: 1;
  min-height: 0;
  display: flex;
  flex-direction: column;
}

/*
 * 服务器主卡铺到页面底部，通用 .card 的 --shadow-md（0 10px 26px 大扩散）
 * 会在左右下角被窗口边缘裁成一团扇形灰影。这里降一档到 --shadow-sm，
 * 卡片层次还在，但底部不再露出被切开的投影。要压过皮肤里的 [data-skin] #app .card。
 */
.pane-server > .card {
  box-shadow: var(--shadow-sm) !important;
}

.pane-server .panel > :not(.server-table) {
  flex-shrink: 0;
}

/* 音效缓存页：主卡同样铺到底，阴影降一档，避免被窗口下缘裁出扇形灰影 */
.pane-smx { display: flex; }
.pane-smx > * { width: 100%; }

.pane-soundcache > .card {
  box-shadow: var(--shadow-sm) !important;
}

.head {
  display: flex;
  align-items: flex-start;
  justify-content: space-between;
  gap: 16px;
  margin-bottom: 14px;
}

.head h1 {
  font-size: 21px;
  letter-spacing: 0.4px;
}

.sub {
  margin-top: 4px;
  font-size: 12px;
  color: var(--text-3);
}

.head-actions {
  display: flex;
  align-items: center;
  gap: 8px;
}

.tabs {
  display: inline-flex;
  /* VPK 页的 .view 是纵向 flex，子项默认被拉伸到整行——这里按内容宽度收紧 */
  align-self: flex-start;
  gap: 3px;
  padding: 3px;
  border-radius: 10px;
  background: var(--fill);
  border: 1px solid var(--border);
  margin-bottom: 16px;
  /* 选中块由 <SlideThumb> 画，它要相对这层定位 */
  position: relative;
  /* 页签一多，窗口窄的时候别把文字压成竖排 —— 横向滚动即可 */
  max-width: 100%;
  overflow-x: auto;
  scrollbar-width: none;
}

.tabs::-webkit-scrollbar {
  display: none;
}

.tab {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  height: 30px;
  padding: 0 13px;
  border-radius: 7px;
  font-size: 12px;
  color: var(--text-3);
  transition: background 0.15s, color 0.15s;
  /* 压在滑块上面，否则滑块的底色会盖住文字 */
  position: relative;
  z-index: 1;
  /* 窄屏下宁可横向滚动，也不能把「自定义准星」压成竖排 */
  white-space: nowrap;
  flex: none;
}

.tab:hover:not(.active) {
  color: var(--text);
  background: var(--hover);
}

/* 底色与描边交给滑块（见 SlideThumb.vue），这里只留文字颜色 */
.tab.active {
  color: var(--accent-text);
}

/* ---------- 面板 ---------- */

.spray-grid {
  display: grid;
  /* 左栏要放下缩略图网格，右栏要放下四档选项的 seg，两边都别再互相挤 */
  grid-template-columns: minmax(340px, 1.12fr) minmax(300px, 0.88fr);
  gap: 14px;
  align-items: start;
}

/* ---------- 喷漆素材：一格一张 ---------- */

.tile-grid {
  display: grid;
  /* 82px 起步：默认窗口宽下一行四格，16 张正好四行，不至于把左栏撑到天上 */
  grid-template-columns: repeat(auto-fill, minmax(82px, 1fr));
  gap: 8px;
}

.spray-tile {
  position: relative;
  display: flex;
  flex-direction: column;
  gap: 5px;
  min-width: 0;
  padding: 6px 6px 7px;
  border: 1px solid var(--border);
  border-radius: 10px;
  background: var(--panel-2);
  cursor: grab;
  user-select: none;
  transition:
    border-color 0.12s ease,
    background 0.12s ease,
    transform 0.24s cubic-bezier(0.22, 0.61, 0.36, 1);
}

.spray-tile:hover {
  border-color: var(--border-strong, var(--border));
}

.spray-tile:focus-visible {
  outline: 2px solid var(--accent);
  outline-offset: 1px;
}

.spray-tile.active {
  border-color: var(--accent);
  background: var(--accent-soft, var(--panel-2));
  box-shadow: 0 0 0 1px var(--accent) inset;
}

/* 拖动中的源格：半透明 */
.spray-tile.dragging {
  opacity: 0.4;
  cursor: grabbing;
}

/* 拖拽期间全窗口一个手势，别在别的格子/按钮上闪回文字光标 */
:global(body.row-dragging),
:global(body.row-dragging *) {
  cursor: grabbing !important;
  user-select: none !important;
}

/* 落点：格子描边 + 缝隙里一条插入线（前半画左边、后半画右边） */
.spray-tile.drop-target {
  border-color: var(--accent-line, var(--accent));
}

.spray-tile.drop-target::after {
  content: "";
  position: absolute;
  top: 6px;
  bottom: 6px;
  left: -5px;
  width: 2px;
  border-radius: 2px;
  background: var(--accent);
  box-shadow: 0 0 6px var(--accent-line, var(--accent));
  pointer-events: none;
}

.spray-tile.drop-target.drop-after::after {
  left: auto;
  right: -5px;
}

/* 落位反馈：被挪的那格底色亮一下 */
.spray-tile.just-moved {
  animation: spray-tile-land 0.55s ease-out;
}

@keyframes spray-tile-land {
  0% {
    background: var(--accent-soft);
  }
  100% {
    background: var(--panel-2);
  }
}

@media (prefers-reduced-motion: reduce) {
  .spray-tile {
    transition: none;
  }
  .spray-tile.just-moved {
    animation: none;
  }
}

/* 序号：压在缩略图左上角，深底白字在两套皮肤上都读得清 */
.tile-no {
  position: absolute;
  top: 4px;
  left: 4px;
  z-index: 2;
  min-width: 16px;
  height: 16px;
  padding: 0 4px;
  display: inline-flex;
  align-items: center;
  justify-content: center;
  border-radius: 5px;
  background: rgba(18, 22, 30, 0.66);
  color: #fff;
  font-size: 10px;
  line-height: 1;
  pointer-events: none;
}

.tile-del {
  position: absolute;
  top: 4px;
  right: 4px;
  z-index: 2;
  width: 17px;
  height: 17px;
  display: inline-flex;
  align-items: center;
  justify-content: center;
  border-radius: 5px;
  background: rgba(18, 22, 30, 0.66);
  color: #fff;
  cursor: pointer;
  opacity: 0;
  transition: opacity 0.12s ease, background 0.12s ease;
}

.spray-tile:hover .tile-del,
.spray-tile.active .tile-del,
.spray-tile:focus-within .tile-del {
  opacity: 1;
}

.tile-del:hover {
  background: var(--danger, #cf4b4b);
}

.tile-thumb {
  display: flex;
  align-items: center;
  justify-content: center;
  width: 100%;
  aspect-ratio: 1 / 1;
  overflow: hidden;
  border-radius: 7px;
  border: 1px solid var(--line-soft);
  background-color: var(--panel-3, var(--panel));
  /* 格子小，棋盘格跟着缩一半，不然一格就占满半张 */
  background-size: 10px 10px;
  color: var(--text-3);
}

.tile-thumb img {
  width: 100%;
  height: 100%;
  object-fit: contain;
  /* 拖动时别触发浏览器自带的图片拖影 */
  -webkit-user-drag: none;
}

.tile-name {
  font-size: 11px;
  font-weight: 600;
  line-height: 1.35;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.tile-meta {
  font-size: 10px;
  line-height: 1.3;
  color: var(--text-3);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.tile-meta.bad {
  color: var(--danger-text);
}

.spray-empty {
  display: flex;
  flex-direction: column;
  align-items: center;
  gap: 6px;
  padding: 26px 14px;
  border: 1px dashed var(--border);
  border-radius: 10px;
  color: var(--text-3);
  text-align: center;
}

.spray-empty p {
  margin: 0;
  font-size: 12px;
  font-weight: 600;
  color: var(--text-2);
}

/* ---------- 「这一张」：改名 / 换图 / 排序 ---------- */

.name-row {
  display: flex;
  align-items: center;
  gap: 6px;
}

.name-row .input {
  flex: 1;
  min-width: 0;
}

.item-tools {
  display: flex;
  flex-wrap: wrap;
  gap: 6px;
  margin: 4px 0 2px;
  padding-top: 10px;
  border-top: 1px solid var(--line-soft);
}

.item-tools .danger:hover:not(:disabled) {
  color: var(--danger-text);
}

/* ---------- 明细卡的小分段条 ---------- */

.mini-seg {
  display: inline-flex;
  gap: 2px;
  padding: 2px;
  border-radius: 7px;
  background: var(--fill);
  border: 1px solid var(--border);
}

.mini-seg-btn {
  height: 22px;
  padding: 0 9px;
  border-radius: 5px;
  font-size: 11px;
  color: var(--text-3);
  cursor: pointer;
  white-space: nowrap;
}

.mini-seg-btn:hover:not(.active) {
  color: var(--text);
  background: var(--hover);
}

.mini-seg-btn.active {
  color: var(--accent-text);
  background: var(--accent-soft, var(--fill));
}

/* ---------- 设置卡：分组 ---------- */

.set-group {
  margin-top: 12px;
  padding-top: 12px;
  border-top: 1px solid var(--line-soft);
}

/* 紧跟标题的第一组不用再画一条线 */
.panel-head + .set-group {
  margin-top: 0;
  padding-top: 0;
  border-top: none;
}

.set-group > h3 {
  margin: 0 0 10px;
  font-size: 11px;
  font-weight: 600;
  letter-spacing: 0.4px;
  color: var(--text-3);
}

/* 底部这枚和标题行那枚是同一个动作：看完明细顺手生成 */
.build-row {
  margin-top: 14px;
  padding-top: 12px;
  border-top: 1px solid var(--line-soft);
}

.build-row .build {
  margin-top: 0;
}

/* 预估卡里的逐张明细 */
.est-items {
  list-style: none;
  margin: 10px 0 0;
  padding: 0;
  display: flex;
  flex-direction: column;
  gap: 3px;
}

.est-items li {
  display: flex;
  align-items: center;
  gap: 8px;
  font-size: 11px;
  padding: 3px 6px;
  border-radius: 5px;
  background: var(--panel-2);
}

.est-items li.bad {
  background: var(--danger-soft);
  color: var(--danger-text);
}

.est-items .idx {
  width: 14px;
  text-align: right;
  opacity: 0.6;
}

.est-items .nm {
  flex: 1;
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.est-items .sz {
  flex: 0 0 auto;
  opacity: 0.8;
}

/* 左列：预览框 + 预估大小上下叠着放 */
.spray-main {
  display: flex;
  flex-direction: column;
  gap: 14px;
  min-width: 0;
}

.vpk-grid {
  display: grid;
  grid-template-columns: minmax(280px, 1.15fr) minmax(280px, 0.85fr);
  gap: 14px;
  align-items: start;
}

/*
 * VPK 页：整页不滚，高度全分给左右两栏。
 *
 * 结构树和预览都是「内容可以无限长」的块，按自然高度排就会把页面撑出纵向滚动条，
 * 窗口越大越明显（全屏时右边半屏都是用不上的空白）。这里把整页锁成一屏高，
 * 滚动交给结构树、封包表单、预览框各自内部。
 */
/*
 * VTF 解析页：让内容区撑满标题/页签以下的剩余高度，
 * 空态卡吃掉整块空间、文字靠 VtfInspector 内部的 justify-content:center 垂直居中。
 * 有贴图时 .vtf-grid 是 align-items:start 的两列网格，撑满高度不影响它顶部对齐。
 */
.view.view-vtf {
  display: flex;
  flex-direction: column;
  overflow-y: auto;
}

.view-vtf > :not(.pane-vtf) {
  flex-shrink: 0;
}

.view-vtf > .pane-vtf {
  flex: 1 1 auto;
  min-height: 0;
  display: flex;
}

.view-vtf > .pane-vtf > :deep(.vtf-pane) {
  flex: 1 1 auto;
  min-height: 0;
}

/*
 * VTF 页顶部工具条和空态卡上下紧挨，通用 .card 的 --shadow-md（0 10px 26px 大扩散）
 * 会在两卡 14px 缝隙里叠成一条灰带，右缘还会被 .view 的滚动口裁出硬边。
 * 和 VPK 右栏两张卡一样降一档，只压这一层的直属卡片，不影响 .vtf-grid 里面的内容卡。
 */
.view-vtf > .pane-vtf > :deep(.vtf-pane > .card) {
  box-shadow: var(--shadow-sm) !important;
}

/*
 * 原版路径页：和 VPK / 服务器页一样整页不滚，滚动交给来源列表；
 * 列表很长，工具栏和分页条得一直留在视野里。
 */
.view.view-vanilla {
  display: flex;
  flex-direction: column;
  overflow-y: auto;
}

.view-vanilla > :not(.pane-vanilla) {
  flex-shrink: 0;
}

.view-vanilla > .pane-vanilla {
  flex: 1 1 auto;
  min-height: 460px;
  display: flex;
}

.view-vanilla > .pane-vanilla > :deep(.vp) {
  flex: 1 1 auto;
  min-height: 0;
}

/* 人物资源页：同「游戏路径」页，整页不滚，滚动交给资源列表与预览 */
.view.view-characters {
  display: flex;
  flex-direction: column;
  overflow-y: auto;
}

.view-characters > :not(.pane-characters) {
  flex-shrink: 0;
}

.view-characters > .pane-characters {
  flex: 1 1 auto;
  min-height: 460px;
  display: flex;
}

.view-characters > .pane-characters > :deep(.cr) {
  flex: 1 1 auto;
  min-height: 0;
}

/* 物品档案页：同「人物资源」页，整页不滚，滚动交给目录与详情 */
.view.view-weaponres {
  display: flex;
  flex-direction: column;
  overflow-y: auto;
}

.view-weaponres > :not(.pane-weaponres) {
  flex-shrink: 0;
}

.view-weaponres > .pane-weaponres {
  flex: 1 1 auto;
  min-height: 460px;
  display: flex;
}

.view-weaponres > .pane-weaponres > :deep(.wr) {
  flex: 1 1 auto;
  min-height: 0;
}

.view.view-fill {
  display: flex;
  flex-direction: column;
  /* 窗口矮到装不下两栏时退回整页滚动，不把卡片压成一条 */
  overflow-y: auto;
}

/* 标题、页签按自身高度占位，窗口变矮时不跟着挤压 */
.view-fill > :not(.pane) {
  flex-shrink: 0;
}

.view-fill > .pane {
  flex: 1 1 auto;
  /* 再矮也不低于这个高度，否则结构树和预览会被压没 */
  min-height: 460px;
  display: flex;
}

/*
 * 切换页签时，内容淡着浮上来。
 *
 * 没给六个 pane 各套一个 `<Transition>`：它们在模板里是 `v-if / v-else-if / v-else`
 * 一条链，要各包一层就得拆成六个互不相干的 `v-if`——六个条件从此不再互相排斥，
 * 今天改对一个、明天加一个，就是两屏内容叠在一起。而 pane 在切页签时是**新建**的，
 * 挂在 `.pane` 上的 animation 每次切换都会重放，效果一样，还不用碰模板。
 *
 * 只做进场：旧 pane 已经被 v-if 摘掉，没有可退场的对象。想让两页交叉淡入就得
 * 把它们同时留在流里，那会先把页面撑高一次、再收回来，滚动条跳一下比动画更显眼。
 */
.pane {
  animation: pane-in 0.16s cubic-bezier(0.22, 0.61, 0.36, 1) both;
}

@keyframes pane-in {
  from {
    opacity: 0;
    transform: translateY(6px);
  }
}

@media (prefers-reduced-motion: reduce) {
  .pane {
    animation: none;
  }
}

.view-fill .vpk-grid {
  flex: 1 1 auto;
  min-height: 0;
  /* 两栏都拉到整页高，左卡不再被结构树撑长 */
  align-items: stretch;
}

.view-fill .vpk-grid > .card {
  display: flex;
  flex-direction: column;
  min-height: 0;
  overflow: hidden;
}

/* 卡片里的固定件（标题、统计、说明）不让步，剩下的高度给结构树 */
.view-fill .vpk-grid > .card > :not(.tree) {
  flex-shrink: 0;
}

/*
 * 结构预览卡的空态：让它吃掉卡片里除去标题后的全部剩余高度，
 * 内部 justify-content:center 才能真正把图标+说明垂直居中。
 * 上面的 :not(.tree) 只写了 flex-shrink，没有 grow，空态才会贴在上面不居中。
 */
.view-fill .vpk-grid > .card > .empty-mini {
  flex: 1 1 0;
  min-height: 0;
}

.view-fill .vpk-grid .tree {
  /* basis 0：高度只由「剩下多少」决定，不被树里的行数拉高 */
  flex: 1 1 0;
  min-height: 0;
  max-height: none;
}

.view-fill .vpk-side {
  min-height: 0;
}

/* 封包已独立成弹窗，预览卡独占整个右栏 */
.view-fill .preview-panel {
  flex: 1 1 auto;
  min-height: 0;
}

/* 卡片定高之后，里面的东西只能在卡片内部滚 */
.view-fill .preview-panel {
  overflow: hidden;
}

.view-fill .preview-panel > :deep(.vtf-inline) {
  flex: 1 1 0;
  min-height: 0;
  overflow-y: auto;
}

.view-fill .preview-panel > .empty-mini {
  flex: 1 1 0;
  /* 220px 的固定下限比卡片内容区还高，会把空态连同说明撑出卡片、看着贴底 */
  min-height: 0;
}

/* 右栏：封包 + 预览上下排，预览吃掉剩下的高度 */
.vpk-side {
  display: flex;
  flex-direction: column;
  gap: 14px;
  min-width: 0;
}

/*
 * 右栏两张卡上下紧挨，通用 .card 的 --shadow-md（0 10px 26px 大扩散）
 * 会在两卡缝隙里叠成一条深色带、四角也露出方角阴影。这里换成极轻的
 * --shadow-sm，保留层次但不再糊成一片。要压过皮肤里的 [data-skin] #app .card。
 */
.vpk-side:deep(> .card) {
  box-shadow: var(--shadow-sm) !important;
}

.preview-panel {
  /* 预览卡自己也是个「卡片撑满 + 内部滚动」的容器 */
  display: flex;
  flex-direction: column;
  min-width: 0;
}

/* VPK 页两张卡的标题行在窄面板里会挤：「预览」两个字原来会被压成两行，按钮跟着
   错位；「结构预览」更惨，四个字竖着排成一根柱子。标题占自己那份不缩、不换行，
   按钮放不下就整块折到下一行，别去挤标题。 */
.vpk-grid .panel-head {
  flex: 0 0 auto;
}

/* 结构预览的 h2 现在包在 .vpk-title 里（不是 panel-head 的直接子元素了），
   这里一并保住它不被压扁 */
.vpk-grid .panel-head > h2,
.vpk-head .vpk-title h2 {
  flex: 0 0 auto;
  white-space: nowrap;
}

.vpk-grid .head-actions {
  flex: 0 1 auto;
  flex-wrap: wrap;
  justify-content: flex-end;
  row-gap: 6px;
  min-width: 0;
}

.vpk-grid .head-actions .btn {
  flex: 0 0 auto;
  white-space: nowrap;
}

/* VtfInspector 本来是按整页排的，塞进预览卡里要收掉它自己的间距 */
.preview-panel :deep(.vtf-pane) {
  gap: 10px;
}

.panel {
  padding: 15px 16px 16px;
}

.panel-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 10px;
  margin-bottom: 12px;
}

.panel-head h2 {
  font-size: 13px;
  font-weight: 600;
  letter-spacing: 0.3px;
}

/* ---------- 喷漆预览 ---------- */

.preview {
  position: relative;
  width: 100%;
  /* 正方形靠 max-width + aspect-ratio 一起保证：只写 width:100% 时窗口一拉宽，
     宽度涨、高度被 max-height 卡住，预览框就变成横条、图也变形了 */
  max-width: 340px;
  aspect-ratio: 1 / 1;
  margin-inline: auto;
  border-radius: 10px;
  border: 1px dashed var(--border-strong);
  background-color: var(--panel-2);
  display: grid;
  place-items: center;
  overflow: hidden;
  cursor: pointer;
}

/* 拖拽导入：整块预览框作为投放区 */
.preview.dragging {
  border-color: var(--accent);
  border-style: solid;
  box-shadow: 0 0 0 3px var(--accent-soft) inset;
}
.drop-veil {
  position: absolute;
  inset: 0;
  z-index: 3;
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  gap: 8px;
  background: var(--accent-soft);
  border-radius: 9px;
  color: var(--accent);
  font-size: 12.5px;
  font-weight: 600;
  pointer-events: none;
  backdrop-filter: blur(1px);
}

.preview.empty {
  border-style: dashed;
}


/* 离屏画布：只负责像素数据，不参与排版 */
.canvas-raw {
  display: none;
}

.canvas {
  width: 100%;
  height: 100%;
  object-fit: contain;
  /* 图片预览交给浏览器平滑缩放，边缘不再锯齿轮廓 */
  image-rendering: auto;
}

.preview-hint {
  position: absolute;
  inset: 0;
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  gap: 6px;
  color: var(--text-3);
  text-align: center;
  background: var(--panel-2);
}

.preview-hint p {
  font-size: 12.5px;
  color: var(--text-2);
  font-weight: 600;
}

/* ---------- 表单 ---------- */

.field {
  margin-bottom: 12px;
}

.label {
  display: block;
  font-size: 11px;
  color: var(--text-3);
  margin-bottom: 5px;
  letter-spacing: 0.3px;
}

.hint {
  margin-top: 4px;
  font-size: 10.5px;
  color: var(--text-3);
}

.row-2 {
  display: grid;
  grid-template-columns: 1fr 1fr;
  gap: 10px;
}

.seg {
  display: flex;
  flex: 0 0 auto;
  /* 尺寸档多了「1020 × 1020 高清」一个较宽的项，窄面板下允许折行 */
  flex-wrap: wrap;
  gap: 3px;
  padding: 3px;
  border-radius: 8px;
  background: var(--fill);
  border: 1px solid var(--border);
  position: relative; /* 滑块相对它定位（折行后纵向位置也由它算） */
  --slide-thumb-radius: 6px;
}

.seg-btn {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  gap: 4px;
  flex: 0 0 auto;
  height: 26px;
  border-radius: 6px;
  font-size: 11.5px;
  color: var(--text-3);
  white-space: nowrap;
  padding: 0 10px;
  position: relative; /* 压在滑块上面 */
  z-index: 1;
}

.seg-btn:hover:not(.active) {
  color: var(--text);
  background: var(--hover);
}

.seg-btn:disabled {
  opacity: 0.45;
  cursor: default;
  background: transparent;
  color: var(--text-3);
}

/* 底色与描边交给滑块，这里只留文字颜色 */
.seg-btn.active {
  color: var(--accent-text);
}

/* 「高清」角标：只在 1020×1020 那档出现，用中性色避免抢主色 */
.seg-tag {
  padding: 0 4px;
  border-radius: 4px;
  background: var(--fill);
  color: var(--text-3);
  font-size: 9.5px;
  line-height: 13px;
  letter-spacing: 0.02em;
}

.seg-btn.active .seg-tag {
  background: var(--accent-soft);
  color: var(--accent);
}

.switch-row {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  padding: 8px 0;
  border-top: 1px solid var(--line-soft);
}

.switch-row div {
  display: flex;
  flex-direction: column;
  gap: 1px;
}

.switch-row strong {
  font-size: 12px;
  font-weight: 600;
}

.switch-row i {
  font-style: normal;
  font-size: 10.5px;
  color: var(--text-3);
}

.build {
  width: 100%;
  margin-top: 12px;
}

.note {
  margin-top: 10px;
  font-size: 11px;
  line-height: 1.6;
  color: var(--text-3);
}

/* ---------- 设置里的子分组（VMT 相关设置 / mip 链） ---------- */

.subpanel {
  margin-bottom: 12px;
  padding: 10px 12px 12px;
  border-radius: 10px;
  border: 1px solid var(--border);
  background: var(--panel-2);
}

.subpanel-head {
  display: flex;
  align-items: baseline;
  justify-content: space-between;
  gap: 8px;
  margin-bottom: 9px;
}

.subpanel-head strong {
  font-size: 12px;
  font-weight: 600;
}

.subpanel-head .faint {
  font-size: 10.5px;
  text-align: right;
}

.subpanel .field:last-child,
.subpanel .switch-row:last-child {
  margin-bottom: 0;
}

/* VMT 开关下面的收起 / 展开：淡入 + 轻微下滑，两个状态之间平滑过渡 */
.fold-enter-active,
.fold-leave-active {
  transition:
    opacity 0.18s ease,
    transform 0.2s cubic-bezier(0.22, 0.61, 0.36, 1);
}

.fold-enter-from {
  opacity: 0;
  transform: translateY(-6px);
}

.fold-leave-to {
  opacity: 0;
  transform: translateY(-6px);
}

@media (prefers-reduced-motion: reduce) {
  .fold-enter-active,
  .fold-leave-active {
    transition: none;
  }
}

.mip-grid {
  display: grid;
  grid-template-columns: repeat(auto-fill, minmax(138px, 1fr));
  gap: 8px;
}

.mip-item {
  display: flex;
  align-items: center;
  gap: 8px;
  padding: 6px;
  border-radius: 8px;
  border: 1px solid var(--line-soft);
  background: var(--fill);
}

/* 棋盘底：小 mip 只剩几个像素，透明区域也能看清边界 */
.mip-thumb {
  flex: 0 0 auto;
  display: flex;
  align-items: center;
  justify-content: center;
  width: 44px;
  height: 44px;
  overflow: hidden;
  border-radius: 5px;
  border: 1px solid var(--line-soft);
  background-color: var(--panel-2);
  /* 缩略图只有 44px，格子跟着缩小一半，不然一格就占满半张 */
  background-size: 8px 8px;
}

.mip-thumb img {
  display: block;
  max-width: 100%;
  max-height: 100%;
  /* 放大时不插值，4×4 那种小 mip 一眼就能看出糊成几块 */
  image-rendering: pixelated;
}

/* 除原图外每一级都能点开换图；替换过的边框标出来，方便一眼看到哪几级动了 */
.mip-thumb[role="button"] {
  cursor: pointer;
  transition: border-color 0.15s, box-shadow 0.15s;
}

.mip-thumb[role="button"]:hover {
  border-color: var(--accent);
  box-shadow: 0 0 0 2px color-mix(in srgb, var(--accent) 18%, transparent);
}

.mip-item.replaced .mip-thumb {
  border-color: var(--accent);
}

.mip-clear {
  margin-left: 4px;
  padding: 0 3px;
  border: 0;
  border-radius: 3px;
  background: transparent;
  color: var(--text-3);
  font-size: 11px;
  line-height: 1;
  cursor: pointer;
}

.mip-clear:hover {
  color: var(--danger, #e5484d);
  background: var(--fill-hover, rgba(128, 128, 128, 0.12));
}

.mip-meta {
  display: flex;
  flex-direction: column;
  gap: 1px;
  min-width: 0;
}

.mip-idx {
  font-size: 9.5px;
  color: var(--text-3);
  letter-spacing: 0.3px;
}

.mip-meta b {
  font-size: 11px;
  font-weight: 600;
  white-space: nowrap;
}

.mip-meta .faint {
  font-size: 10px;
}

/* ---------- 动图喷漆 + VMT 预览 / 预估 ---------- */

.exp {
  display: inline-block;
  margin-left: 5px;
  padding: 1px 5px;
  border-radius: 4px;
  font-size: 9.5px;
  font-weight: 600;
  letter-spacing: 0.3px;
  vertical-align: 1px;
  color: var(--warn-text);
  background: var(--warn-soft);
  border: 1px solid var(--warn-line);
}

.warn-note {
  margin: 0 0 10px;
  padding: 8px 10px;
  border-radius: 8px;
  font-size: 11px;
  line-height: 1.55;
  color: var(--warn-text);
  background: var(--warn-soft);
  border: 1px solid var(--warn-line);
}

.row-inline {
  display: flex;
  align-items: center;
  gap: 8px;
  margin-bottom: 12px;
}

.row-inline .label {
  margin-bottom: 0;
}

/* 「源动画 N 帧 …」那行 + 逐帧挑选按钮 */
.frame-bar {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 10px;
  margin: 2px 0 10px;
}

.frame-bar .note {
  margin: 0;
}

.input.tiny {
  width: 84px;
  height: 28px;
  flex: 0 0 auto;
}

.vmt {
  margin: 0;
  padding: 9px 11px;
  min-height: 96px;
  max-height: 180px;
  overflow: auto;
  border-radius: 9px;
  border: 1px solid var(--border);
  background: var(--panel-2);
  font-family: var(--mono);
  font-size: 10.5px;
  line-height: 1.6;
  color: var(--text-2);
  white-space: pre;
  tab-size: 2;
}

.est-total {
  display: flex;
  flex-direction: column;
  gap: 3px;
  padding: 12px;
  margin-bottom: 10px;
  border-radius: 9px;
  border: 1px solid var(--accent-line);
  background: var(--accent-soft);
}

.est-label {
  display: flex;
  align-items: center;
  gap: 6px;
  font-size: 10.5px;
  color: var(--text-3);
  letter-spacing: 0.3px;
}

/* 上限状态小徽章：描边走 currentColor，跟着父级状态变色，不用另配主题 */
.est-state {
  padding: 0 4px;
  border-radius: 4px;
  border: 1px solid currentColor;
  font-size: 9.5px;
  line-height: 14px;
  letter-spacing: 0;
  white-space: nowrap;
}

.est-num {
  font-size: 21px;
  font-weight: 700;
  color: var(--accent-text);
  font-variant-numeric: tabular-nums;
}

/* 符合 L4D2 512 KB 上限 → 绿；超出 → 红 */
.est-total.state-ok {
  border-color: var(--ok-line);
  background: var(--ok-soft);
}

.est-total.state-ok .est-num,
.est-total.state-ok .est-state {
  color: var(--ok-text);
}

.est-total.state-bad {
  border-color: var(--danger-line);
  background: var(--danger-soft);
}

.est-total.state-bad .est-num,
.est-total.state-bad .est-state {
  color: var(--danger-text);
}

/* 超限时点名是哪一项拖出去的 */
.est-rows > div.row-bad span,
.est-rows > div.row-bad b {
  color: var(--danger-text);
}

.est-total i {
  font-style: normal;
  font-size: 10px;
  color: var(--text-3);
}

.est-rows > div {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 10px;
  height: 26px;
  font-size: 11.5px;
  color: var(--text-3);
  border-bottom: 1px solid var(--line-soft);
}

.est-rows > div:last-child {
  border-bottom: 0;
}

.est-rows b {
  font-size: 11px;
  font-weight: 600;
  color: var(--text-2);
}

@media (max-width: 1000px) {
  .spray-grid {
    grid-template-columns: 1fr;
  }
}

/* ---------- VPK ---------- */

.empty-mini {
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  gap: 5px;
  min-height: 220px;
  color: var(--text-3);
  text-align: center;
}

.empty-mini p {
  font-size: 12.5px;
  color: var(--text-2);
}

/* 空态里偶尔带一个按钮（比如「清除筛选」），给它一点呼吸 */
.empty-mini .btn {
  margin-top: 6px;
}

/* 标题行：标题 + 文件名 / 版本 / 文件数 / 大小 + 右侧四个操作按钮。
   `margin-right: auto` 把前三项收成靠左的一组，按钮自然顶到右边；
   面板窄的时候整串事实折行，不许把标题压成竖排。 */
.vpk-head {
  align-items: center;
  flex-wrap: wrap;
  row-gap: 8px;
}

/* 标题 + 事实串是一组，一起换成两行也只跟按钮分左右 */
.vpk-title {
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: 10px;
  row-gap: 8px;
  min-width: 0;
}

/* 按钮若被挤到自己一行，跟标题左对齐排成一块（同一行时由 space-between 顶到右边） */

/* 这一行混着 13px 的标题、11px 的等宽包名和 22px 高的 chip，
   统一行高后各元素的中线才对得齐，不会一个高一个低 */
.vpk-head h2,
.vpk-facts,
.vpk-facts .mono {
  line-height: 22px;
}

.vpk-facts {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 7px;
  min-width: 0;
  font-size: 11px;
}

/* 包名可能很长（工坊下下来的常常带一串描述），留 220px 就够认出是哪个包 */
.vpk-facts .mono {
  max-width: 220px;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.vpk-facts .chip {
  flex: 0 0 auto;
}

.facts-actions {
  flex: 0 0 auto;
  display: inline-flex;
  align-items: center;
  gap: 10px;
}

/* 筛选行：输入框只占一段，展开/收起紧跟在它后面，命中数推到行尾 */
.vpk-tools {
  display: flex;
  align-items: center;
  gap: 12px;
  margin-bottom: 7px;
}

/* 结构树筛选：这一行由筛选框和展开/收起填满，筛选框自己吃掉剩下的宽度 */
.vpk-search {
  position: relative;
  display: flex;
  align-items: center;
  flex: 1 1 auto;
  min-width: 120px;
}

.vpk-search .input {
  height: 28px;
  padding-left: 28px;
  padding-right: 28px;
  font-size: 11.5px;
}

.vpk-search-icon {
  position: absolute;
  left: 10px;
  color: var(--text-3);
  pointer-events: none;
}

.vpk-search .clear {
  position: absolute;
  right: 5px;
  display: grid;
  place-items: center;
  width: 17px;
  height: 17px;
  padding: 0;
  border: 0;
  border-radius: 50%;
  background: transparent;
  color: var(--text-3);
  cursor: pointer;
}

.vpk-search .clear:hover {
  color: var(--text);
  background: var(--hover-strong);
}

.vpk-hit {
  /* 跟着展开/收起排在后面；文案长了自己截断，不去挤筛选框里的字 */
  flex: 0 1 auto;
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  font-size: 11px;
  color: var(--text-3);
}

.vpk-hit.none {
  color: var(--warn-text);
}

/* 筛选没结果时，树上只剩一个“没有”的提示，别留个空边框 */
.tree-empty {
  flex: 1 1 0;
  min-height: 150px;
  border: 1px dashed var(--border);
  border-radius: 9px;
  padding: 18px 12px;
}

.facts-actions .link {
  display: inline-flex;
  align-items: center;
  gap: 3px;
  border: 0;
  background: transparent;
  padding: 0;
  font-size: 11px;
  color: var(--text-dim);
  cursor: pointer;
}

.facts-actions .link:hover:not(:disabled) {
  color: var(--accent-text);
}

.facts-actions .link:disabled {
  opacity: 0.45;
  cursor: default;
}

.tree {
  max-height: 340px;
  overflow-y: auto;
  border: 1px solid var(--border);
  border-radius: 9px;
  background: var(--panel-2);
  padding: 5px 0;
}

/* 展开：子行从父行下方淡淡滑出；收起：淡出后其余行 FLIP 让位。
   行是拍平渲染的，所以用 TransitionGroup 做进入/离开 + move 三段过渡 */
.tree-enter-active,
.tree-leave-active {
  transition:
    opacity 0.14s ease,
    transform 0.16s cubic-bezier(0.22, 0.61, 0.36, 1);
}

.tree-enter-from,
.tree-leave-to {
  opacity: 0;
  transform: translate(-4px, -6px);
}

.tree-move {
  transition: transform 0.18s cubic-bezier(0.22, 0.61, 0.36, 1);
}

@media (prefers-reduced-motion: reduce) {
  .tree-enter-active,
  .tree-leave-active,
  .tree-move {
    transition: none;
  }
}

.tree-row {
  display: flex;
  align-items: center;
  gap: 6px;
  height: 23px;
  padding-right: 9px;
  font-size: 11.5px;
  color: var(--text-2);
}

.tree-row.expandable {
  cursor: pointer;
}

.tree-row.expandable:hover {
  background: var(--hover);
}

.tree-row.file {
  color: var(--text-3);
  cursor: pointer;
}

.tree-row.file:hover {
  background: var(--hover);
  color: var(--text);
}

.tree-row.active {
  background: var(--seg-active-bg);
  color: var(--accent-text);
}

.tree-row.active .tree-name {
  font-weight: 600;
}

.tree-icon {
  flex: 0 0 auto;
  opacity: 0.7;
  transition: transform 0.12s ease;
}

/* 折叠时箭头转成「指向右」，展开时朝下，和资源管理器一致 */
.tree-icon.folded {
  transform: rotate(-90deg);
}

.tree-name {
  /* 名字让位给右侧两列：不写 min-width:0 的话 flex 不肯缩到内容宽度以下，
     窄面板下长文件名会把整行顶出横向滚动条 */
  flex: 1 1 auto;
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.tree-size {
  margin-left: auto;
  font-size: 10px;
  color: var(--text-3);
  font-variant-numeric: tabular-nums;
  text-align: right;
}

/* 名字右边固定两列：CRC（目录行放「N 项」）和大小。
   两列都给死宽度、各自右对齐，文件行和目录行的数字就能竖着对齐。 */
.tree-tail {
  display: inline-grid;
  grid-template-columns: 62px 56px;
  column-gap: 12px;
  justify-items: end;
  margin-left: auto;
  flex: 0 0 auto;
}

.tree-tail .tree-size {
  margin-left: 0;
  width: 100%;
}

.tree-crc {
  width: 100%;
  text-align: right;
  font-family: var(--mono);
  font-size: 10px;
  letter-spacing: 0.02em;
  color: var(--text-3);
  font-variant-numeric: tabular-nums;
  white-space: nowrap;
}

/* 目录行的「N 项」比 CRC 弱一档，别抢文件校验值的注意力 */
.tree-crc.dir {
  opacity: 0.72;
}

/* 目录树里记 0（打包时没填）比对不上任何东西，压暗一档 */
.tree-crc.empty {
  opacity: 0.45;
}

.path-row {
  display: flex;
  align-items: center;
  gap: 7px;
}

/* 封包的「选择」按钮：ghost 默认无边框，这里单独补一条 */
.path-row .btn-bordered {
  border-color: var(--border-strong, var(--border));
}

/* ---------- 服务器 ---------- */

.region {
  width: 92px;
  height: 28px;
  padding: 0 8px;
  font-size: 11.5px;
}

.manual {
  display: flex;
  align-items: center;
  gap: 7px;
  margin-bottom: 12px;
}

/* 输入框压到 28px 跟 btn-sm 同高：默认 34px 和旁边的按钮摆一排，
   中间那条水平线是错开的，看着像按钮陷下去一截 */
.manual .input {
  flex: 1;
  height: 28px;
}

.manual-count {
  margin-left: auto;
  align-self: center;
  font-size: 11px;
  color: var(--text-3);
  font-variant-numeric: tabular-nums;
}

/* 「上次获取」：列表可能是缓存留下的，把时间写在条数后面，别让人拿旧数据当现在 */
.cache-stamp {
  align-self: center;
  font-size: 11px;
  color: var(--text-3);
  opacity: 0.85;
  white-space: nowrap;
  font-variant-numeric: tabular-nums;
}

.cache-stamp::before {
  content: "·";
  margin-right: 5px;
}

/* 筛选行：和上面的「直接查某台」错开一档，靠左对齐做成一排，窄窗口自动换行 */
.filters {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 7px;
  margin-bottom: 12px;
}

.filters .filter-mark {
  color: var(--text-3);
  margin-right: 1px;
}

.filters .input {
  height: 28px;
  padding: 0 8px;
  font-size: 11.5px;
}

/* 地图名最长到 c7m3_port 这种，给宽一点；人数/延迟固定窄口 */
.f-map {
  width: 200px;
}

.f-num {
  width: 104px;
}

.f-vac {
  width: 104px;
}

.f-count {
  font-size: 11px;
  color: var(--text-3);
  font-variant-numeric: tabular-nums;
}

/* 筛选条右端：条数 + 规则 + 刷新按钮成组，整组靠右 */
.f-right {
  display: inline-flex;
  align-items: center;
  gap: 8px;
  margin-left: auto;
}

.f-refresh {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  height: 26px;
  padding: 0 10px;
  border: 1px solid var(--border);
  border-radius: 7px;
  background: var(--panel-2);
  color: var(--text-2);
  font-size: 11.5px;
  transition: border-color 0.15s, color 0.15s, opacity 0.15s;
}

.f-refresh:hover:not(:disabled) {
  border-color: var(--border-strong);
  color: var(--text);
}

/* 刷新中禁用：既防重复点击，也给一个「正在忙」的视觉反馈 */
.f-refresh:disabled {
  opacity: 0.6;
  cursor: default;
}

.f-clear {
  display: inline-flex;
  align-items: center;
  gap: 3px;
  height: 26px;
  padding: 0 9px;
  border: 1px solid var(--border);
  border-radius: 7px;
  background: var(--panel-2);
  color: var(--text-2);
  font-size: 11.5px;
  transition: border-color 0.15s, color 0.15s;
}

.f-clear:hover {
  border-color: var(--border-strong);
  color: var(--text);
}

.server-table {
  border: 1px solid var(--border);
  border-radius: 9px;
  /* 列全放不下时让表格自己横向滚，别把卡片撑破顶出窗口；
     纵向也滚——高度由父容器给（flex: 1），表头吸顶，整页不动 */
  overflow: auto;
  flex: 1;
  min-height: 200px;
  /* 滚到底后别把滚动传给外面的页面 */
  overscroll-behavior: contain;
  /* 滚动条出现/消失时列宽不跳 */
  scrollbar-gutter: stable;
}

/* 表头立起来了、行还在路上：一条占位提示，空表不至于看着像坏了 */
.server-loading {
  display: flex;
  align-items: center;
  justify-content: center;
  gap: 7px;
  height: 72px;
  font-size: 12px;
  color: var(--text-3);
}

/* 表格底栏：总数 / 已显示多少 / 续显按钮。左边淡字是说明，右边才是操作 */
.list-foot {
  display: flex;
  align-items: center;
  gap: 10px;
  margin-top: 9px;
  font-size: 11px;
}

.list-foot .faint {
  min-width: 0;
}

.list-foot .btn {
  margin-left: auto;
  flex: 0 0 auto;
}

.server-head,
.server-row {
  display: grid;
  /* 地图名普遍比服务器名长（`cave7downm17` / `洞穴之旅5鬼 [8/12]`），
     104px 一行放不下几个字就成省略号了，给到 152。
     名称 / 地图 / 标记三列都用 fr 收口：界面缩放 125% 时窗口 1320 只剩 1056
     布局像素，媒体查询仍然按 1320 算、不会触发，固定宽度会把「进服」那列挤出
     表格外（行被裁掉一半）。fr 没有下限，窄了就一起缩，文字走省略号。 */
  grid-template-columns: 24px minmax(0, 1.6fr) minmax(0, 1.1fr) 54px 66px minmax(0, 1fr) 112px;
  align-items: center;
  gap: 8px;
  padding: 0 12px;
}

/* 行尾两个动作：拉黑 / 进服 */
.row-actions {
  display: flex;
  align-items: center;
  justify-content: flex-end;
  gap: 6px;
}

/* 单台刷新：和拉黑同尺寸，但常显一半——「这台看着挂了」是这一行最想点的东西 */
.row-refresh {
  display: grid;
  place-items: center;
  width: 26px;
  height: 26px;
  border-radius: 7px;
  color: var(--text-3);
  opacity: 0.55;
  transition: opacity 0.15s, color 0.15s, background 0.15s;
}

.server-row:hover .row-refresh {
  opacity: 0.9;
}

.row-refresh:hover:not(:disabled) {
  opacity: 1;
  color: var(--accent);
  background: var(--hover);
}

.row-refresh:disabled {
  cursor: default;
}

/* 拉黑：按钮做得比星标大一圈，这是行里最容易误点、也最需要看清的动作 */
.shield {
  display: grid;
  place-items: center;
  width: 26px;
  height: 26px;
  border-radius: 7px;
  color: var(--text-3);
  opacity: 0;
  transition: opacity 0.15s, color 0.15s, background 0.15s;
}

.server-row:hover .shield {
  opacity: 0.8;
}

/* 黑名单里的「移出」常显：那是这个页签唯一的操作，藏起来就没人找得到撤销 */
.shield.stay {
  opacity: 0.85;
}

.shield:hover {
  opacity: 1;
  color: var(--danger-text);
  background: var(--danger-soft);
}

/* 收藏星标：默认灰，收藏后填成强调色 */
.fav {
  display: grid;
  place-items: center;
  width: 22px;
  height: 22px;
  border-radius: 6px;
  color: var(--text-3);
  opacity: 0.55;
  transition: opacity 0.15s, color 0.15s, background 0.15s;
}

.server-row:hover .fav,
.fav.on {
  opacity: 1;
}

.fav:hover {
  background: var(--hover);
  color: var(--accent);
}

.fav.on {
  color: var(--accent);
}

.fav.on :deep(svg) {
  fill: currentColor;
  fill-opacity: 0.22;
}

.server-row.offline .server-name strong {
  color: var(--text-3);
  font-weight: 500;
}

.err-text {
  white-space: pre-line;
  line-height: 1.55;
}

.server-head {
  height: 30px;
  font-size: 10.5px;
  color: var(--text-3);
  /* 吸顶表头**必须完全不透明**：`--fill-soft` 只有 2.8% 的透明度，
     行滚到下面就直接透出来，看着像表头没了。
     做法是底色铺满 panel，再叠一层淡色把表头和行区分开。 */
  background-color: var(--panel);
  background-image: linear-gradient(var(--fill-soft), var(--fill-soft));
  border-bottom: 1px solid var(--border);
  letter-spacing: 0.3px;
  /* 表头吸顶：列表自己滚动时列名一直看得见 */
  position: sticky;
  top: 0;
  z-index: 3;
}

/* 可排序的表头：整格都能点，箭头只在当前排序列出现（一直摆箭头太吵） */
.sort {
  display: inline-flex;
  align-items: center;
  gap: 3px;
  min-width: 0;
  padding: 0;
  border: 0;
  background: none;
  color: inherit;
  font: inherit;
  letter-spacing: inherit;
  text-align: left;
  cursor: pointer;
  transition: color 0.15s;
}

/* 表头一律左对齐：数字列的数据靠右，但标题跟着列左边缘站，读表时视线是直的 */
.sort.num {
  justify-content: flex-start;
}

/* 数字列右对齐，这样 8/15 和 7/16 的位数能对齐（只管数据行，不动表头） */
.server-row .num {
  text-align: right;
}

.sort:hover {
  color: var(--text-2);
}

.sort.on {
  color: var(--accent-text);
  font-weight: 600;
}

.sort-reset {
  justify-self: end;
  padding: 0;
  border: 0;
  background: none;
  color: var(--text-3);
  font: inherit;
  letter-spacing: inherit;
  text-decoration: underline dotted;
  text-underline-offset: 2px;
  cursor: pointer;
}

.sort-reset:hover {
  color: var(--accent-text);
}

.server-row {
  height: 44px;
  font-size: 11.5px;
  border-bottom: 1px solid var(--line-soft);
  cursor: pointer;
  /* 水幕是绝对定位的伪元素，给它一个定位上下文并裁掉两端的溢出 */
  position: relative;
  overflow: hidden;
}

.server-row.picking {
  background: var(--seg-active-bg);
}

.server-row:last-child {
  border-bottom: none;
}

.server-row:hover {
  background: var(--hover);
}

/*
 * 刷新成功：一道浅绿水幕从左冲到右。
 *
 * 之前是整行背景淡绿一下，看着更像「被选中」；扫过去的动势才像「刚灌进来一批
 * 新数据」。伪元素铺满整行、横向平移，两端淡出，不会在行尾留下硬边。
 */
.server-row::after {
  content: "";
  position: absolute;
  inset: 0;
  pointer-events: none;
  opacity: 0;
  transform: translateX(-100%);
  background: linear-gradient(
    90deg,
    rgba(126, 224, 146, 0) 0%,
    rgba(126, 224, 146, 0) 16%,
    rgba(126, 224, 146, 0.18) 34%,
    rgba(138, 230, 156, 0.52) 52%,
    rgba(126, 224, 146, 0.18) 70%,
    rgba(126, 224, 146, 0) 88%,
    rgba(126, 224, 146, 0) 100%
  );
}

.server-row.flash::after {
  animation: row-flash-sweep 0.9s cubic-bezier(0.22, 0.68, 0.28, 1);
}

@keyframes row-flash-sweep {
  0% {
    opacity: 0;
    transform: translateX(-100%);
  }
  14% {
    opacity: 1;
  }
  82% {
    opacity: 0.85;
  }
  100% {
    opacity: 0;
    transform: translateX(100%);
  }
}

/* 窄窗口先砍「地图」列：这一列最长又最不重要，砍掉后名称列才有呼吸空间 */
@media (max-width: 1180px) {
  .server-head,
  .server-row {
    grid-template-columns: 24px minmax(0, 1.6fr) 54px 54px minmax(0, 1fr) 112px;
  }

  .server-head > :nth-child(3),
  .server-row > :nth-child(3) {
    display: none;
  }
}

.server-name {
  display: flex;
  flex-direction: column;
  min-width: 0;
  line-height: 1.3;
}

.server-name strong {
  font-size: 12px;
  font-weight: 600;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.server-name i {
  font-style: normal;
  font-size: 10px;
  color: var(--text-3);
}

.map {
  font-size: 10.5px;
  color: var(--text-3);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.num {
  font-variant-numeric: tabular-nums;
  font-size: 11.5px;
}

.num b {
  font-weight: 700;
}

.num b.full {
  color: var(--danger-text);
}

.ping {
  color: var(--ok-text);
}

/* 探测了但没回应：不是「0ms」，用灰一点的颜色说清是死服 */
.ping.dead {
  color: var(--danger-text);
  font-size: 11px;
}

/* 没探测（超出探测预算）：留白，别让人以为是死服 */
.ping.unknown {
  color: var(--text-3);
}

.ping.mid {
  color: var(--warn-text);
}

.ping.high {
  color: var(--danger-text);
}

.marks {
  display: flex;
  gap: 4px;
  flex-wrap: nowrap;
  /* 三枚 chip（密码 / VAC / bot）在窄列里不该顶到右边的操作列上去 */
  overflow: hidden;
}

.chip.ok {
  color: var(--ok-text);
  background: var(--ok-soft);
  border-color: var(--ok-line);
}

.chip.warn {
  color: var(--warn-text);
  background: var(--warn-soft);
  border-color: var(--warn-line);
}

.alert.error {
  display: flex;
  align-items: center;
  gap: 8px;
  padding: 9px 11px;
  border-radius: 8px;
  color: var(--danger-text);
  background: var(--danger-soft);
  border: 1px solid var(--danger-line);
  font-size: 11.5px;
  margin-bottom: 10px;
}

/* 错误框里的操作按钮：说明一行、按钮一行，别挤成一坨 */
.err-body {
  display: flex;
  flex-direction: column;
  gap: 8px;
  min-width: 0;
}


.spin {
  animation: spin 0.9s linear infinite;
}

@keyframes spin {
  to {
    transform: rotate(360deg);
  }
}

/* ===================== 自定义准星 ===================== */

/* 三栏：预览 / 参数 / 交付。窄屏时依次竖排 */
.xh-grid {
  display: grid;
  grid-template-columns: minmax(260px, 1fr) minmax(270px, 0.9fr) minmax(300px, 1.15fr);
  gap: 14px;
  align-items: start;
}

@media (max-width: 1180px) {
  .xh-grid {
    grid-template-columns: minmax(0, 1fr) minmax(0, 1fr);
  }
  /* 交付那栏内容多，单独占满一行 */
  .xh-code-panel {
    grid-column: 1 / -1;
  }
}

@media (max-width: 760px) {
  .xh-grid {
    grid-template-columns: minmax(0, 1fr);
  }
  .xh-code-panel {
    grid-column: auto;
  }
}

/* 预览舞台：底色可切换，用来检验准星在不同明暗环境下的可见度。
   默认场景 = 纯 CSS 模拟 L4D2 昏暗走廊；其余三种是对比用的纯色底。 */
.xh-stage {
  position: relative;
  width: 100%;
  aspect-ratio: 16 / 9;
  /* 宽窗口别把预览拉得过高，否则整页会溢出出现滚动条 */
  max-height: clamp(150px, 20vh, 230px);
  border-radius: 8px;
  overflow: hidden;
  border: 1px solid var(--border);
  /* 默认：游戏场景 */
  background:
    radial-gradient(ellipse 92% 82% at 50% 46%, transparent 42%, rgba(0, 0, 0, 0.55) 100%),
    radial-gradient(ellipse 46% 40% at 50% 45%, rgba(216, 186, 135, 0.24) 0%, rgba(216, 186, 135, 0) 100%),
    linear-gradient(180deg, #4a4438 0%, #3d382f 44%, #322e27 52%, #26231e 72%, #161512 100%);
}

/* 亮墙：浅灰白，检验浅色准星是否会消失在亮背景上 */
.xh-stage.xh-bg-bright {
  background: linear-gradient(180deg, #f2f3f5 0%, #dfe2e6 55%, #cdd1d7 100%);
}

/* 暗处：近黑，检验深色准星 */
.xh-stage.xh-bg-dark {
  background: linear-gradient(180deg, #1a1c1f 0%, #101113 60%, #08090a 100%);
}

/* 草地：军绿，L4D2 户外场景，检验绿色准星 */
.xh-stage.xh-bg-grass {
  background:
    radial-gradient(ellipse 90% 80% at 50% 46%, transparent 45%, rgba(0, 0, 0, 0.32) 100%),
    linear-gradient(180deg, #4a6b32 0%, #3b5728 55%, #2c4320 100%);
}

/* 背景切换：舞台右上角一组小圆点，颜色即背景色 */
.xh-bg-switch {
  position: absolute;
  top: 10px;
  right: 10px;
  z-index: 2;
  display: flex;
  gap: 6px;
  padding: 5px 7px;
  border-radius: 999px;
  background: rgba(0, 0, 0, 0.28);
  backdrop-filter: blur(6px);
}
.xh-bg-dot {
  width: 15px;
  height: 15px;
  border-radius: 50%;
  border: 1.5px solid rgba(255, 255, 255, 0.35);
  padding: 0;
  cursor: pointer;
  transition: transform 0.12s ease, border-color 0.12s ease;
}
.xh-bg-dot:hover {
  transform: scale(1.18);
}
.xh-bg-dot.active {
  border-color: #fff;
  transform: scale(1.15);
  box-shadow: 0 0 0 2px rgba(255, 255, 255, 0.25);
}
.dot-scene { background: linear-gradient(180deg, #4a4438, #161512); }
.dot-bright { background: linear-gradient(180deg, #f2f3f5, #cdd1d7); }
.dot-dark { background: linear-gradient(180deg, #1a1c1f, #08090a); }
.dot-grass { background: linear-gradient(180deg, #4a6b32, #2c4320); }

/* 准星层：正方形居中，四臂用绝对百分比定位，所以基准必须正方形。
   用 aspect-ratio 锁住，别让它被 flex 拉扁 */
.xh-viewport {
  position: absolute;
  left: 50%;
  top: 50%;
  /* 取景框：正方形、高度等于预览区高度，准星按实拍比例画在里面 */
  height: 100%;
  aspect-ratio: 1 / 1;
  transform: translate(-50%, -50%);
  pointer-events: none;
}

/* 四条臂的容器，中心对齐用 flex */
.xh-arms {
  position: absolute;
  inset: 0;
  pointer-events: none;
}

.xh-arm {
  position: absolute;
  /* 实拍里准星是硬边平头，没有圆角 */
  border-radius: 0;
}

/* 配色预设 */
.xh-presets {
  display: flex;
  flex-wrap: wrap;
  gap: 8px;
}

/* 预览卡里「配色预设」是第二个分区，跟上一段拉开点距离 */
.xh-preview-panel .panel-head + .xh-presets,
.xh-preview-panel .hint + .panel-head {
  margin-top: 18px;
}

.xh-preset {
  display: flex;
  align-items: center;
  gap: 7px;
  padding: 6px 11px;
  border-radius: 7px;
  border: 1px solid var(--border);
  background: var(--panel-2);
  color: var(--text);
  font-size: 12px;
  cursor: pointer;
  transition:
    border-color 0.15s ease,
    background 0.15s ease;
}

.xh-preset:hover {
  border-color: var(--accent);
  background: var(--panel-3);
}

.xh-dot {
  width: 12px;
  height: 12px;
  border-radius: 50%;
  border: 1px solid rgba(0, 0, 0, 0.35);
  flex: none;
}

.xh-preset-name {
  white-space: nowrap;
}

/* RGB 三通道 */
.xh-rgb {
  display: flex;
  gap: 8px;
  align-items: flex-end;
  flex-wrap: wrap;
}

.xh-chan {
  display: flex;
  flex-direction: column;
  gap: 4px;
  font-size: 11px;
  color: var(--text-2);
}

.xh-chan .input {
  width: 68px;
}

.xh-chan-color {
  margin-left: auto;
}

/* 原生色板 */
.xh-color {
  width: 68px;
  height: 30px;
  padding: 2px;
  border-radius: 6px;
  border: 1px solid var(--border);
  background: var(--panel-2);
  cursor: pointer;
}

/* 滑杆 */
.xh-range {
  display: block;
  width: 100%;
  /* WebView2 的 range 控件默认会把轨道画得比盒子宽几像素，
     加上 border-box 才不会顶出容器 */
  box-sizing: border-box;
  margin: 0;
  accent-color: var(--accent);
}

/* 参数区的标题行：文字在左、数值在右 */
.xh-grid .field .label {
  display: flex;
  align-items: baseline;
  justify-content: space-between;
  gap: 8px;
  min-width: 0;
  /* flex 子项默认 min-width:auto，文字不换行就会把行撑破 4px */
  flex-wrap: wrap;
}

.xh-grid .field .label .mono {
  flex: none;
}

/* grid 里的 .field 默认 min-width:auto，滑杆会把整列撑破 —— 得允许收缩 */
.xh-grid .field {
  min-width: 0;
}

/* 同理，卡片本身也别被内容顶宽 */
.xh-grid > .panel {
  min-width: 0;
}

/* 动态准星那一行：标签在左，开关在右 */
.xh-field-row {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
}

/* 代码块 */
.xh-code {
  margin: 8px 0 10px;
  padding: 10px 12px;
  border-radius: 8px;
  background: var(--panel-2);
  border: 1px solid var(--border);
  font-size: 12px;
  line-height: 1.6;
  white-space: pre-wrap;
  word-break: break-all;
  color: var(--text);
  user-select: all;
}

/*
 * 铺满型子页（服务器 / VPK / VTF / 游戏路径 / 人物资源）统一不画外层滚动条。
 *
 * 切页有整页 scale 动画，动画头几帧 subpixel 舍入会让内容临时比容器高 1~4px，
 * overflow-y:auto 会为此弹出一条纵向滚动条、动画结束又收回，一进一出抢走/放回
 * 十来像素宽度，整页就明显跳一下。这几页都是「整页铺满、滚动交给内部列表/树/
 * 预览」的设计，外层那条滚动条本就不该出现。不画它后宽度全程恒定；overflow-y
 * 仍是 auto，窗口很矮时照样能用滚轮滚到被裁内容，只是没有那条会闪的竖条。
 * 雾璃皮肤把 .view 的 scrollbar-gutter 覆盖成 auto，这里不依赖 gutter，两种皮肤一致。
 */
.view.view-fit,
.view.view-fill,
.view.view-vtf,
.view.view-vanilla,
.view.view-characters,
.view.view-weaponres {
  scrollbar-width: none;
}
.view.view-fit::-webkit-scrollbar,
.view.view-fill::-webkit-scrollbar,
.view.view-vtf::-webkit-scrollbar,
.view.view-vanilla::-webkit-scrollbar,
.view.view-characters::-webkit-scrollbar,
.view.view-weaponres::-webkit-scrollbar {
  display: none;
}
</style>
