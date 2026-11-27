<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, ref, watch } from "vue";
import { api, pickFile, toMessage } from "@/api";
import Icon from "@/components/Icon.vue";
import { useToast } from "@/composables/useToast";
import type { VtfFlag, VtfInfo, VtfPreview, VtfSource } from "@/types";
import { formatBytes } from "@/utils";

const props = defineProps<{ source: VtfSource | null }>();
/** 自己导入文件时把来源回传，切到别的页签再回来才不会丢 */
const emit = defineEmits<{ loaded: [payload: VtfSource]; close: [] }>();
const toast = useToast();

const info = ref<VtfInfo | null>(null);
const loading = ref(false);
const current = ref<VtfSource | null>(null);

const level = ref(0);
const frame = ref(0);
const preview = ref<VtfPreview | null>(null);
const previewUrl = ref("");
const previewLoading = ref(false);

/* ---------------- 动图播放 ----------------
   播放必须先把当前 mip 的每一帧都取回来：逐帧走 IPC 的话，一次往返就是十几毫秒，
   10fps 下会明显卡顿甚至跳帧。预取成 dataURL 数组后，播放只是换 img 的 src。 */
const playing = ref(false);
const fps = ref(10);
/** 常用帧率档位。VTF 本身不存帧率（那是 VMT 里的 animatedTextureFrameRate），所以这里只是播放观赏用 */
const FPS_CHOICES = [5, 8, 10, 12, 15, 20, 24, 30];
/** 当前 mip 层所有帧的预览 dataURL，索引 = 帧号 */
const frameUrls = ref<string[]>([]);
/** 上面这份缓存是为哪个文件、哪层 mip 取的；换文件或换 mip 才算作废 */
let cachedFor: { src: VtfSource; level: number } | null = null;
const preparing = ref(false);
let playTimer: ReturnType<typeof setInterval> | null = null;

const thumbUrl = ref("");

/* 预览缩放状态：必须声明在 load 之前 —— 下面 immediate watch 会在 setup 阶段就调 load()，
   迟一步声明就会踩到 TDZ，整个解析卡在「正在解析…」 */
const MIN_ZOOM = 0.25;
const MAX_ZOOM = 8;
const zoom = ref(1);
const pan = ref({ x: 0, y: 0 });
/** 当前缩放/平移是按哪一级 mip 调好的：切帧沿用，换 mip 归零 */
const zoomedLevel = ref(0);
const dragging = ref(false);
let dragFrom = { x: 0, y: 0, px: 0, py: 0 };

watch(
  () => props.source,
  (src) => {
    // 自己 emit 出去、父组件又传回来的同一个对象，不用重新解析
    if (src && src !== current.value) void load(src);
  },
  { immediate: true },
);

/** 后端给的是原始 RGBA，用离屏 canvas 转成 dataURL 再交给 <img>（缩放更平滑） */
function rgbaToUrl(p: VtfPreview | null): string {
  if (!p || !p.ok || !p.pixels) return "";
  const raw = atob(p.pixels);
  const bytes = new Uint8ClampedArray(raw.length);
  for (let i = 0; i < raw.length; i += 1) bytes[i] = raw.charCodeAt(i);
  const canvas = document.createElement("canvas");
  canvas.width = p.width;
  canvas.height = p.height;
  const ctx = canvas.getContext("2d");
  if (!ctx) return "";
  ctx.putImageData(new ImageData(bytes, p.width, p.height), 0, 0);
  return canvas.toDataURL("image/png");
}

async function load(src: VtfSource) {
  current.value = src;
  emit("loaded", src);
  stopPlay();
  frameUrls.value = [];
  cachedFor = null;
  loading.value = true;
  info.value = null;
  preview.value = null;
  previewUrl.value = "";
  thumbUrl.value = "";
  level.value = 0;
  frame.value = 0;
  resetZoom();
  zoomedLevel.value = 0;
  try {
    const data = await api.vtfInspect(src);
    info.value = data;
    preview.value = data.preview;
    previewUrl.value = rgbaToUrl(data.preview);
    thumbUrl.value = rgbaToUrl(data.thumbnail?.preview ?? null);
  } catch (err) {
    toast.error(toMessage(err));
  } finally {
    loading.value = false;
  }
}

function reload() {
  if (current.value) void load(current.value);
}

/** 关掉当前文件，回到「还没有导入贴图」的初始态（父组件的 vtfSource 也一并清空） */
function closeFile() {
  if (!current.value && !info.value) return;
  stopPlay();
  frameUrls.value = [];
  cachedFor = null;
  current.value = null;
  info.value = null;
  preview.value = null;
  previewUrl.value = "";
  thumbUrl.value = "";
  level.value = 0;
  frame.value = 0;
  loading.value = false;
  previewLoading.value = false;
  resetZoom();
  zoomedLevel.value = 0;
  emit("close");
}

async function openFile() {
  const picked = await pickFile("选择 VTF 文件", [
    { name: "VTF 贴图", extensions: ["vtf"] },
  ]);
  if (!picked) return;
  await load({ kind: "file", path: picked });
}

async function refreshPreview() {
  const src = current.value;
  const data = info.value;
  if (!src || !data) return;
  // 手动换 mip / 帧就停播：否则下一次 tick 会把用户刚选的那帧顶掉
  stopPlay();
  // 只换帧时整批帧缓存还能用（同一 mip 各帧尺寸完全一样），换 mip 才作废
  if (!cachedFor || cachedFor.src !== src || cachedFor.level !== level.value) {
    frameUrls.value = [];
    cachedFor = null;
  }
  // 换层就回到 100% 居中：mip 尺寸本来就变了，上一层的倍数和位置没有可比性。
  // 切帧则保留缩放 —— 同一层各帧尺寸完全一样，看的就是同一处细节，跳回 100% 得重新对位。
  if (zoomedLevel.value !== level.value) {
    resetZoom();
    zoomedLevel.value = level.value;
  }
  if (level.value === 0 && frame.value === 0) {
    preview.value = data.preview;
    previewUrl.value = rgbaToUrl(data.preview);
    return;
  }
  previewLoading.value = true;
  try {
    const p = await api.vtfPreview(src, level.value, frame.value);
    preview.value = p;
    previewUrl.value = rgbaToUrl(p);
  } catch (err) {
    toast.error(toMessage(err));
  } finally {
    previewLoading.value = false;
  }
}

function pickLevel(next: number) {
  if (level.value === next) return;
  level.value = next;
  void refreshPreview();
}

/* ---------------- 动图播放 ---------------- */

/** 把当前 mip 的每一帧都取成 dataURL（同一文件同一层的完整缓存直接复用） */
async function ensureFrameUrls(): Promise<string[]> {
  const src = current.value;
  const data = info.value;
  if (!src || !data) return [];
  const lv = level.value;
  if (
    frameUrls.value.length === data.frames &&
    cachedFor?.src === src &&
    cachedFor.level === lv
  ) {
    return frameUrls.value;
  }
  const urls: string[] = [];
  for (let f = 0; f < data.frames; f += 1) {
    const p = await api.vtfPreview(src, lv, f);
    urls.push(rgbaToUrl(p));
  }
  // 预取期间用户可能已经切了 mip 或换了文件，这批数据就别写进缓存了
  if (current.value === src && level.value === lv) {
    frameUrls.value = urls;
    cachedFor = { src, level: lv };
  }
  return urls;
}

function startTimer() {
  if (playTimer) clearInterval(playTimer);
  playTimer = setInterval(() => {
    const total = info.value?.frames ?? 0;
    if (total <= 1) return;
    const next = (frame.value + 1) % total;
    frame.value = next;
    previewUrl.value = frameUrls.value[next] ?? previewUrl.value;
  }, Math.max(20, Math.round(1000 / fps.value)));
}

function stopPlay() {
  if (playTimer) {
    clearInterval(playTimer);
    playTimer = null;
  }
  playing.value = false;
}

async function togglePlay() {
  if (playing.value) {
    stopPlay();
    return;
  }
  const data = info.value;
  if (!data || data.frames <= 1) return;
  const lv = level.value;
  preparing.value = true;
  try {
    const urls = await ensureFrameUrls();
    // 预取这几百毫秒里可能已经切了 mip，那这批帧就不属于当前画面了
    if (level.value !== lv) return;
    if (!urls.some(Boolean)) {
      toast.error("这个格式解不出像素，没法播放");
      return;
    }
    playing.value = true;
    startTimer();
  } catch (err) {
    toast.error(toMessage(err));
  } finally {
    preparing.value = false;
  }
}

// 播放中改帧率：按新间隔重启定时器，不算暂停
watch(fps, () => {
  if (playing.value) startTimer();
});

/* ---------------- 导出 PNG ---------------- */

const exporting = ref(false);
const exportProgress = ref("");

/** 源文件名（去掉 .vtf），给导出的 PNG 当前缀 */
function exportBaseName(): string {
  const src = current.value;
  let name = "texture";
  if (src?.kind === "file") name = src.path.split(/[\\/]/).pop() ?? name;
  else if (src?.kind === "vpk") name = src.entry.split("/").pop() ?? name;
  return name.replace(/\.vtf$/i, "").replace(/[\\/:*?"<>|]/g, "_") || "texture";
}

/** RGBA 帧 → PNG 字节（尺寸用后端给的原始尺寸，不是预览的 384px） */
async function frameToPng(frame: {
  width: number;
  height: number;
  pixels: string;
}): Promise<Uint8Array> {
  const raw = atob(frame.pixels);
  const bytes = new Uint8ClampedArray(raw.length);
  for (let i = 0; i < raw.length; i += 1) bytes[i] = raw.charCodeAt(i);
  const canvas = document.createElement("canvas");
  canvas.width = frame.width;
  canvas.height = frame.height;
  const ctx = canvas.getContext("2d");
  if (!ctx) throw new Error("创建画布失败，导不出 PNG");
  ctx.putImageData(new ImageData(bytes, frame.width, frame.height), 0, 0);
  const blob = await new Promise<Blob | null>((resolve) =>
    canvas.toBlob(resolve, "image/png"),
  );
  if (!blob) throw new Error("PNG 编码失败");
  return new Uint8Array(await blob.arrayBuffer());
}

function frameSuffix(): string {
  const total = info.value?.frames ?? 1;
  return total > 1 ? `-mip${level.value}-f${frame.value + 1}` : `-mip${level.value}`;
}

/** 导出当前选中的那一帧（原始分辨率） */
async function exportFrame() {
  const src = current.value;
  if (!src || !info.value || exporting.value) return;
  exporting.value = true;
  try {
    const f = await api.vtfFrameRgba(src, level.value, frame.value);
    const png = await frameToPng(f);
    const { save } = await import("@tauri-apps/plugin-dialog");
    const path = await save({
      title: "导出 PNG",
      defaultPath: `${exportBaseName()}${frameSuffix()}.png`,
      filters: [{ name: "PNG 图片", extensions: ["png"] }],
    });
    if (!path) return;
    await api.saveImageBytes(path, Array.from(png));
    toast.success(`已导出 ${f.width}×${f.height} 的 PNG`);
  } catch (err) {
    toast.error(toMessage(err));
  } finally {
    exporting.value = false;
  }
}

/** 把当前 mip 的所有帧导成一个目录里的一组 PNG（帧号补零，文件名能直接排序） */
async function exportAllFrames() {
  const src = current.value;
  const data = info.value;
  if (!src || !data || exporting.value) return;
  const { open } = await import("@tauri-apps/plugin-dialog");
  const picked = await open({
    title: `选择导出目录（${data.frames} 帧）`,
    directory: true,
    multiple: false,
  });
  const dir = typeof picked === "string" ? picked : Array.isArray(picked) ? picked[0] : null;
  if (!dir) return;

  exporting.value = true;
  const pad = String(data.frames).length;
  const sep = dir.includes("\\") ? "\\" : "/";
  try {
    for (let f = 0; f < data.frames; f += 1) {
      exportProgress.value = `${f + 1}/${data.frames}`;
      const raw = await api.vtfFrameRgba(src, level.value, f);
      const png = await frameToPng(raw);
      const name = `${exportBaseName()}-mip${level.value}-f${String(f + 1).padStart(pad, "0")}.png`;
      await api.saveImageBytes(`${dir}${sep}${name}`, Array.from(png));
    }
    toast.success(`已导出 ${data.frames} 帧到所选目录`);
  } catch (err) {
    toast.error(toMessage(err));
  } finally {
    exporting.value = false;
    exportProgress.value = "";
  }
}

/* ---------------- 预览缩放 / 平移 ---------------- */

/** 滚轮缩放：以光标所在点为锚，缩放时那个像素不动 */
function onWheel(e: WheelEvent) {
  if (!previewUrl.value) return;
  const rect = (e.currentTarget as HTMLElement).getBoundingClientRect();
  const mx = e.clientX - rect.left - rect.width / 2;
  const my = e.clientY - rect.top - rect.height / 2;
  const factor = Math.exp(-e.deltaY * 0.0015);
  const next = Math.min(MAX_ZOOM, Math.max(MIN_ZOOM, zoom.value * factor));
  if (Math.abs(next - zoom.value) < 1e-4) return;
  const k = next / zoom.value;
  pan.value = {
    x: mx - (mx - pan.value.x) * k,
    y: my - (my - pan.value.y) * k,
  };
  zoom.value = next;
}

/** 任何缩放比例下都能按住拖动。缩小时图比框小，拖动用来把图挪到方便对比的位置；
 *  放大时用来平移看局部。两种情况下都不做边界吸附，双击一次性还原。 */
function onPanStart(e: PointerEvent) {
  if (!previewUrl.value) return;
  dragging.value = true;
  dragFrom = { x: e.clientX, y: e.clientY, px: pan.value.x, py: pan.value.y };
  (e.currentTarget as HTMLElement).setPointerCapture?.(e.pointerId);
}

function onPanMove(e: PointerEvent) {
  if (!dragging.value) return;
  pan.value = {
    x: dragFrom.px + (e.clientX - dragFrom.x),
    y: dragFrom.py + (e.clientY - dragFrom.y),
  };
}

function onPanEnd(e: PointerEvent) {
  if (!dragging.value) return;
  dragging.value = false;
  const el = e.currentTarget as HTMLElement;
  if (el.hasPointerCapture?.(e.pointerId)) el.releasePointerCapture(e.pointerId);
}

function resetZoom() {
  zoom.value = 1;
  pan.value = { x: 0, y: 0 };
}

/* ---------------- 展示用计算 ---------------- */

function hex(n: number, pad = 2): string {
  return n.toString(16).toUpperCase().padStart(pad, "0");
}

const previewDims = computed(() =>
  preview.value ? `${preview.value.sourceWidth} × ${preview.value.sourceHeight}` : "",
);

const reflectivityText = computed(() =>
  (info.value?.reflectivity ?? [])
    .map((v) => v.toFixed(4))
    .join(" / "),
);

const setFlags = computed(() =>
  (info.value?.flagRows ?? []).filter((f) => f.set).map((f) => f.name),
);

const flagsText = computed(() => (setFlags.value.length ? setFlags.value.join(" | ") : "无"));

/**
 * 每个 flag 位管什么。名字来自后端 FLAG_BITS，这里补人话解释，
 * 顺带点明「没开会怎样」——喷漆最常踩的是 NOMIP / EIGHTBITALPHA。
 */
const FLAG_DESC: Record<string, string> = {
  POINTSAMPLE: "最近点采样，不做插值。像素画、UI 图用得多，放大能看见方块。",
  TRILINEAR: "三线性过滤：mip 层内双线性、层与层之间再插值，最常见的一档。",
  CLAMPS: "S 轴（横向）钳制：UV 超出 0–1 就取边缘像素，不做平铺重复。",
  CLAMPT: "T 轴（纵向）钳制，同上，只是换成上下方向。",
  ANISOTROPIC: "各向异性过滤：斜着看地面、墙面不发糊，代价是采样稍贵。",
  HINT_DXT5: "提示位：按 DXT5 处理。老版编辑器写进来的，现代工具基本不看它。",
  SRGB: "按 sRGB 色彩空间采样：颜色过渡才对，否则整体发灰或过亮。",
  NORMAL: "法线贴图：RGB 存的是法线向量，不能当颜色看，也不能按 sRGB 处理。",
  NOMIP: "没有 mipmap 链：远处会闪烁、出摩尔纹。喷漆常见（省体积的代价）。",
  NOLOD: "忽略 LOD 设置，任何距离都用最高精度那一级。",
  MINMIP: "只保留最小的那一级 mip，老式省显存做法，现在很少见。",
  PROCEDURAL: "程序化纹理：运行时由代码填像素，文件里通常没有图像数据。",
  ONEBITALPHA: "1 位 alpha：只有全透明和全不透明两档，用来做镂空、裁剪。",
  EIGHTBITALPHA: "8 位 alpha：正常的半透明通道，渐变边缘靠它。",
  ENVMAP: "环境贴图（反射用），不是贴在模型表面的普通贴图。",
  RENDERTARGET: "渲染目标：运行时由 GPU 写入，不是静态素材。",
  DEPTHRENDERTARGET: "深度渲染目标：存的是深度值而不是颜色。",
};

/** 悬停的 flag：浮框挂在 .flag-chips 里用绝对定位，坐标取 offsetLeft，不受页面缩放影响 */
const flagTip = ref<{
  name: string;
  bit: number;
  set: boolean;
  desc: string;
  left: number;
} | null>(null);

function flagDesc(f: VtfFlag): string {
  return (
    FLAG_DESC[f.name] ??
    "这个位不在已知列表里：可能是更新版本的引擎新增的，或者文件里写了未定义的位。"
  );
}

const FLAG_TIP_W = 272;

function hoverFlag(f: VtfFlag | null, ev?: MouseEvent) {
  if (!f || !ev) {
    flagTip.value = null;
    return;
  }
  const el = ev.currentTarget as HTMLElement;
  // 定位用 offsetLeft（布局坐标），别用 getBoundingClientRect ——
  // 页面有 UI 缩放时那套坐标换算会把浮框推到窗口外
  const host = el.parentElement as HTMLElement | null;
  const maxLeft = Math.max(0, (host?.clientWidth ?? FLAG_TIP_W) - FLAG_TIP_W);
  const left = Math.min(
    maxLeft,
    Math.max(0, el.offsetLeft + el.offsetWidth / 2 - FLAG_TIP_W / 2),
  );
  flagTip.value = {
    name: f.name,
    bit: f.bit,
    set: f.set,
    desc: flagDesc(f),
    left,
  };
}

const layoutTotal = computed(() => {
  const list = info.value?.layout ?? [];
  return list.reduce((sum, seg) => sum + seg.bytes, 0) || 1;
});

function segShare(bytes: number): number {
  return bytes / layoutTotal.value;
}

/**
 * 占比文案。头部只有 80 B，除以几百 KB 会算成 0.015%，
 * 直接 `toFixed(1)` 就变成刺眼的「0.0%」；这种极小的段显示成「<0.1%」更老实。
 */
function segPercent(bytes: number): string {
  const pct = (bytes / layoutTotal.value) * 100;
  if (pct > 0 && pct < 0.1) return "<0.1%";
  return `${pct.toFixed(1)}%`;
}

/** flex-grow 不能是 0（否则那一段直接消失）；再小的段也给一点宽度 */
function segGrow(bytes: number): number {
  return Math.max(bytes, layoutTotal.value * 0.012);
}

const failedChecks = computed(() =>
  (info.value?.checks ?? []).filter((c) => !c.ok && !c.hint),
);
/** 不阻断生成的提示项（例如没有 alpha：只能做不透明喷漆） */
const hintChecks = computed(() => (info.value?.checks ?? []).filter((c) => c.hint));

/**
 * 头部字段表。`start` / `len` 是这段字段在文件里的真实位置，
 * 悬停时用它在下面的「原始字节」里高亮对应的字节 —— 所以偏移不再手写字符串，
 * 统一从 `start` 算，免得两边对不上。
 */
interface HeaderRow {
  start: number;
  len: number;
  offset: string;
  field: string;
  /** 该字段的类型标注，例如 `uint16` / `float[3]` / `char[4]` */
  type: string;
  value: string;
  /** 这个字段到底是干什么的 */
  desc: string;
  /** 对齐填充：不是真字段，界面上做淡一点区分 */
  pad?: boolean;
}

const headerRows = computed<HeaderRow[]>(() => {
  const i = info.value;
  if (!i) return [];
  const row = (
    start: number,
    len: number,
    field: string,
    type: string,
    value: string,
    desc: string,
  ): HeaderRow => ({
    start,
    len,
    offset: `0x${hex(start, 2)}`,
    field,
    type,
    value,
    desc,
  });

  /**
   * 填充段：头部里有四段没有任何含义的对齐字节，
   * 不标出来用户会以为「0x1C 到 0x1F 这几个 0 是丢了的字段」。
   * 直接把真实字节读出来显示，非 0 时标红 —— 改过头的文件经常在这露馅。
   */
  const padRow = (start: number, len: number, desc: string): HeaderRow => {
    const bytes = (i.headerDump ?? []).slice(start, start + len);
    const hexText = bytes.length
      ? bytes.map((b) => hex(b)).join(" ")
      : "— 超出已读范围";
    const nonZero = bytes.some((b) => b !== 0);
    return {
      start,
      len,
      offset: `0x${hex(start, 2)}`,
      field: `padding（${len} B）`,
      type: `uint8[${len}]`,
      value: bytes.length ? `${hexText} · ${nonZero ? "非 0" : "全 0"}` : hexText,
      desc,
      pad: true,
    };
  };

  const v72 = i.minor >= 2;
  return [
    row(
      0x00,
      4,
      "signature",
      "char[4]",
      "VTF\\0",
      "文件魔数，四个字节固定是 56 54 46 00。对不上就不是 VTF，或者文件被截断了。",
    ),
    row(
      0x04,
      4,
      "version[0] 主版本",
      "uint32",
      String(i.major),
      "主版本号。L4D2 的贴图一律是 7；旧引擎的资源可能是 7 以下，格式完全不同。",
    ),
    row(
      0x08,
      4,
      "version[1] 次版本",
      "uint32",
      String(i.minor),
      "次版本号，7.0 ~ 7.5 决定头部后面还有哪些字段（depth 7.2+、numResources 7.3+、7.5 又换了资源表布局）。",
    ),
    row(
      0x0c,
      4,
      "headerSize",
      "uint32",
      `${i.headerSize} B` +
        (i.headerSize === i.expectedHeaderSize ? "" : `（按版本应为 ${i.expectedHeaderSize}）`),
      "头部总长度，包含所有 padding 和资源目录；图像数据紧跟在它后面。写错会导致整张图错位。",
    ),
    row(
      0x10,
      2,
      "width",
      "uint16",
      `${i.width} px`,
      "主图像宽度。喷漆要求是 2 的幂（1024×1020 那种社区特例除外），且宽高都是 4 的倍数才用得了 DXT。",
    ),
    row(
      0x12,
      2,
      "height",
      "uint16",
      `${i.height} px`,
      "主图像高度。和宽度一起被游戏按正方形投影，非正方形不会报错但会被拉伸。",
    ),
    row(
      0x14,
      4,
      "flags",
      "uint32",
      `0x${hex(i.flags, 4)} · ${flagsText.value}`,
      "位标记：有没有 mipmap、是否带 alpha、是不是环境贴图/法线贴图/无 mip 无 lod 等，解码和渲染都看它。",
    ),
    row(
      0x18,
      2,
      "frames",
      "uint16",
      `${i.frames}`,
      "帧数。大于 1 就是动图喷漆（每帧一张图，按 mip-major / frame-minor 排列）。",
    ),
    row(
      0x1a,
      2,
      "startFrame",
      "uint16",
      `${i.startFrame}`,
      "动画起始帧序号，正常是 0；一般只在多帧素材里才有意义。",
    ),
    padRow(
      0x1c,
      4,
      "对齐填充，规范里连名字都没有，标准工具写出来固定 4 个 0。作用只是把后面的 reflectivity 推到 4 字节边界（0x20）。",
    ),
    row(
      0x20,
      12,
      "reflectivity[3]",
      "float[3]",
      reflectivityText.value,
      "反射率 RGB，给 Phong 材质算高光用。喷漆基本用不到，但引擎会读，值离谱时可能出现奇怪的反光。",
    ),
    padRow(
      0x2c,
      4,
      "又一段对齐填充，让 bumpScale 落在 0x30。头部就是被这几个 4 字节空洞切开的，全 0 属正常。",
    ),
    row(
      0x30,
      4,
      "bumpScale",
      "float",
      i.bumpScale.toFixed(3),
      "bumpmap 的高度缩放，1.0 为原样。普通贴图这个值无意义，通常是 1.0。",
    ),
    row(
      0x34,
      4,
      "highResImageFormat",
      "int32",
      `${i.imageFormat} · ${i.imageFormatName}`,
      "主图像的像素格式枚举（DXT1=13、DXT5=15、BGR888=3…）。它决定了怎么解码、以及同样尺寸下占多少字节。",
    ),
    row(
      0x38,
      1,
      "mipmapCount",
      "uint8",
      `${i.mipCount}（这个尺寸最多 ${i.maxMips}）`,
      "实际存了几级 mip。0 或 1 等于没有 mipmap；块压缩格式要一路缩到 4×4 才算完整。",
    ),
    row(
      0x39,
      4,
      "lowResImageFormat",
      "int32",
      i.lowResFormat < 0
        ? `${i.lowResFormat} · NONE（没有缩略图）`
        : `${i.lowResFormat} · ${i.lowResFormatName}`,
      "低分辨率缩略图的格式，-1 表示这张贴图干脆没带缩略图（VTFCmd 默认就不生成）。",
    ),
    row(
      0x3d,
      2,
      "lowResWidth / Height",
      "uint8 ×2",
      `${i.lowResWidth} × ${i.lowResHeight}`,
      "缩略图尺寸，一般 ≤16×16。没有缩略图时这两个字节是填充值，不用管。",
    ),
    // 7.0/7.1 的头部到 lowResHeight（0x3E）就结束了：depth / numResources
    // 和它们前后的填充都不存在，列出来只会让人去点一段根本不属于头部的字节
    ...(v72
      ? [
          row(
            0x3f,
            2,
            "depth（7.2+）",
            "uint16",
            `${i.depth}`,
            "深度：普通 2D 贴图是 1，只有体积贴图/立方体贴图会大于 1。7.0/7.1 没有这个字段，表里也不列。",
          ),
          padRow(
            0x41,
            3,
            "depth 之后的 3 字节填充，把 numResources 顶到 0x44 让 4 字节对齐。7.0/7.1 的头部到 0x3E 就结束，没有这一段。",
          ),
          row(
            0x44,
            4,
            "numResources（7.3+）",
            "uint32",
            i.major === 7 && i.minor >= 3 ? `${i.resources.length}` : "— 该版本无此项",
            "资源条目数量，每条 8 字节（3 字节 tag + flags + 偏移或内联值），用来挂低分辨率图和扩展数据。",
          ),
          padRow(
            0x48,
            8,
            "资源目录（7.3+ 从 0x50 起）之前预留的 8 字节填充，7.2 的头部到这里正好 80 字节收尾。全 0 才对。",
          ),
        ]
      : []),
  ];
});

/** 头部里所有填充段的字节数合计（7.2+ 是 19 B，7.0/7.1 只有 8 B） */
const padTotal = computed(() =>
  headerRows.value.filter((r) => r.pad).reduce((sum, r) => sum + r.len, 0),
);

/** 填充区里出现了非 0 字节：正常工具不会这么写，多半是文件被改过 */
const padDirty = computed(() =>
  headerRows.value.some((r) => r.pad && r.value.includes("非 0")),
);

/** 当前悬停的头部字段占用的字节区间（左闭右开）；null 表示没悬停 */
const hovered = ref<{ start: number; len: number } | null>(null);

/**
 * 悬停头部字段时只是记住区间：右边「原始字节」就在同一屏，
 * 直接在那份 hexdump 上高亮即可，不再额外漂一个浮条。
 */
function hoverField(row: HeaderRow | null) {
  hovered.value = row ? { start: row.start, len: row.len } : null;
}

function isHot(index: number): boolean {
  const h = hovered.value;
  return !!h && index >= h.start && index < h.start + h.len;
}

/**
 * hexdump 每行放几个字节。右栏只有半屏宽，16 字节一行要 ~470px，
 * 窄了就退到 8 字节，避免出现横向滚动条。
 */
const dumpEl = ref<HTMLElement | null>(null);
const dumpCols = ref(16);

function measureDump() {
  const w = dumpEl.value?.clientWidth ?? 0;
  // 有宽度才判断，隐藏状态（0）别把列数误判成 8
  if (w > 0) dumpCols.value = w >= 470 ? 16 : 8;
}

watch(info, () => {
  // 换文件时旧浮框要收掉，否则会残留在新文件的 chips 上
  flagTip.value = null;
  void nextTick(measureDump);
});

// 用 ResizeObserver 而不是 window resize：视图是 v-show，切页签/拉窗口都要重测
let dumpRO: ResizeObserver | null = null;
watch(dumpEl, (el) => {
  dumpRO?.disconnect();
  dumpRO = null;
  if (!el) return;
  dumpRO = new ResizeObserver(measureDump);
  dumpRO.observe(el);
  measureDump();
});

onBeforeUnmount(() => {
  dumpRO?.disconnect();
  stopPlay();
});

const dumpRows = computed(() => {
  const bytes = info.value?.headerDump ?? [];
  const cols = dumpCols.value;
  // 16 字节 → 47 格，8 字节 → 23 格；ASCII 列靠这个补齐
  const fullPad = cols * 3 - 1;
  const rows: {
    offset: string;
    bytes: { i: number; text: string; ch: string }[];
    pad: string;
  }[] = [];
  for (let i = 0; i < bytes.length; i += cols) {
    const slice = bytes.slice(i, i + cols);
    const cells = slice.map((b, k) => ({
      i: i + k,
      // 每个字节占 3 格（两位十六进制 + 一个空格），行尾那个不带空格
      text: hex(b) + (k === slice.length - 1 ? "" : " "),
      ch: b >= 32 && b < 127 ? String.fromCharCode(b) : ".",
    }));
    const used = Math.max(0, slice.length * 3 - 1);
    rows.push({
      offset: i.toString(16).toUpperCase().padStart(8, "0"),
      bytes: cells,
      pad: " ".repeat(fullPad - used),
    });
  }
  return rows;
});

async function copySummary() {
  const i = info.value;
  if (!i) return;
  const lines = [
    `${i.name}  (${i.origin})`,
    `版本 ${i.version} · ${i.width}×${i.height} · ${i.imageFormatName} · ${formatBytes(i.fileBytes)}`,
    `mip ${i.mips.length} 级 · 帧 ${i.frames} · 深度 ${i.depth} · 面 ${i.faces}`,
    `flags 0x${hex(i.flags, 4)} = ${flagsText.value}`,
    `headerSize ${i.headerSize} B · 图像数据 @0x${hex(i.imageOffset, 8)} (${formatBytes(i.imageBytes)})`,
    `reflectivity ${reflectivityText.value} · bumpScale ${i.bumpScale}`,
    ...i.warnings.map((w) => `! ${w}`),
  ];
  try {
    await navigator.clipboard.writeText(lines.join("\n"));
    toast.success("已复制摘要");
  } catch {
    toast.error("复制失败：当前窗口没有剪贴板权限");
  }
}
</script>

<template>
  <div class="vtf-pane">
    <div class="card panel toolbar">
      <div class="tool-actions">
        <button class="btn btn-sm" @click="openFile">
          <Icon name="folder" :size="14" /> 导入 VTF
        </button>
        <button v-if="current" class="btn btn-ghost btn-sm" :disabled="loading" @click="reload">
          <Icon name="refresh" :size="14" /> 重新解析
        </button>
      </div>
      <div v-if="info" class="file-line">
        <span class="mono file-name">{{ info.name }}</span>
        <span class="chip">{{ info.sourceKind === "vpk" ? "VPK 内" : "本地文件" }}</span>
        <span class="faint mono file-origin" :title="info.origin">{{ info.origin }}</span>
      </div>
      <span v-else class="faint hint">
        选一个 <code class="mono">.vtf</code>，或从 VPK 结构预览里点一下里面的 .vtf
      </span>
      <button
        v-if="current"
        class="btn btn-ghost btn-sm close-file"
        title="关闭当前文件，回到未打开状态"
        @click="closeFile"
      >
        <Icon name="x" :size="13" /> 关闭
      </button>
    </div>

    <div v-if="loading" class="card panel loading">
      <span class="skeleton-line" />
      <span class="faint">正在解析…</span>
    </div>

    <div v-else-if="!info" class="card panel empty-mini">
      <Icon name="layers" :size="24" />
      <p>还没有导入贴图</p>
      <span class="faint">只读解析：不会改动文件，也不会写回 VPK</span>
    </div>

    <div v-else class="vtf-grid">
      <!-- 左列：预览 / 布局 / mip -->
      <div class="col">
        <div class="card panel">
          <div class="panel-head">
            <h2>预览</h2>
            <div class="head-actions">
              <template v-if="info.frames > 1">
                <button
                  class="btn btn-ghost btn-sm"
                  :disabled="preparing"
                  :title="playing ? '暂停播放' : '按所选帧率循环播放'"
                  @click="togglePlay"
                >
                  <Icon :name="playing ? 'pause' : 'play'" :size="13" />
                  {{ preparing ? "准备中…" : playing ? "暂停" : "播放" }}
                </button>
                <select
                  v-model.number="fps"
                  class="input fps-select"
                  title="播放帧率"
                >
                  <option v-for="v in FPS_CHOICES" :key="v" :value="v">{{ v }} fps</option>
                </select>
              </template>
              <button
                class="btn btn-ghost btn-sm"
                :disabled="exporting"
                title="把当前选中的这一帧按原始分辨率导出成 PNG"
                @click="exportFrame"
              >
                <Icon name="download" :size="13" />
                导出帧
              </button>
              <button
                v-if="info.frames > 1"
                class="btn btn-ghost btn-sm"
                :disabled="exporting"
                title="把当前 mip 的每一帧各导出一张 PNG"
                @click="exportAllFrames"
              >
                <Icon name="image" :size="13" />
                {{ exporting && exportProgress ? `导出 ${exportProgress}` : `全部 ${info.frames} 帧` }}
              </button>
              <span class="chip mono">{{ info.imageFormatName }}</span>
              <span class="chip mono">{{ previewDims }}</span>
            </div>
          </div>

          <!-- 预览框固定高度：滚轮缩放、任意比例下都可拖动平移、双击还原 -->
          <div
            class="preview-area checker"
            :class="{ failed: !previewUrl, grabbing: dragging }"
            @wheel.prevent="onWheel"
            @pointerdown="onPanStart"
            @pointermove="onPanMove"
            @pointerup="onPanEnd"
            @pointercancel="onPanEnd"
            @dblclick="resetZoom"
          >
            <img
              v-if="previewUrl"
              class="preview-img"
              :src="previewUrl"
              alt="VTF 预览"
              draggable="false"
              :style="{
                transform: `translate(${pan.x}px, ${pan.y}px) scale(${zoom})`,
              }"
            />
            <div v-else class="preview-fail">
              <Icon name="alert" :size="16" />
              <span>{{ preview?.message ?? info.preview.message ?? "这个格式暂时解不出来" }}</span>
            </div>

            <div v-if="previewUrl" class="zoom-bar">
              <span class="mono">{{ Math.round(zoom * 100) }}%</span>
              <button class="link" @pointerdown.stop @click.stop="resetZoom">还原</button>
            </div>
          </div>

          <div class="preview-foot">
            <label class="mini">Mip</label>
            <select v-model.number="level" class="input select" @change="refreshPreview">
              <option v-for="m in info.mips" :key="m.level" :value="m.level">
                mip {{ m.level }} · {{ m.width }}×{{ m.height }} · {{ formatBytes(m.bytes) }}
              </option>
            </select>

            <template v-if="info.frames > 1">
              <label class="mini">帧</label>
              <select v-model.number="frame" class="input select" @change="refreshPreview">
                <option v-for="n in info.frames" :key="n - 1" :value="n - 1">
                  第 {{ n }} 帧 / 共 {{ info.frames }}
                </option>
              </select>
            </template>

            <span v-if="previewLoading" class="faint mini">解析中…</span>

            <span class="faint mini">滚轮缩放 · 拖动平移 · 双击还原</span>

            <span v-if="thumbUrl" class="thumb">
              <img :src="thumbUrl" alt="缩略图" />
              <span class="faint">
                缩略图 {{ info.thumbnail?.width }}×{{ info.thumbnail?.height }}
                {{ info.thumbnail?.formatName }}
              </span>
            </span>
          </div>
        </div>

        <div class="card panel">
          <div class="panel-head">
            <h2>文件布局</h2>
            <span class="chip">{{ formatBytes(info.fileBytes) }}</span>
          </div>

          <div class="layout-bar">
            <div
              v-for="seg in info.layout"
              :key="seg.kind + seg.offset"
              class="seg"
              :class="seg.kind"
              :style="{ flexGrow: segGrow(seg.bytes) }"
              :title="`${seg.label} @ 0x${hex(seg.offset, 8)} · ${formatBytes(seg.bytes)}`"
            >
              <span v-if="segShare(seg.bytes) > 0.13">{{ seg.label }}</span>
            </div>
          </div>

          <ul class="layout-list">
            <li v-for="seg in info.layout" :key="seg.kind + seg.offset">
              <i class="dot" :class="seg.kind" />
              <span class="label">{{ seg.label }}</span>
              <span class="mono off">0x{{ hex(seg.offset, 8) }}</span>
              <span class="mono size">{{ formatBytes(seg.bytes) }}</span>
              <span class="faint pct">{{ segPercent(seg.bytes) }}</span>
            </li>
          </ul>
        </div>

        <div class="card panel">
          <div class="panel-head">
            <h2>Mip 链</h2>
            <span class="chip">{{ info.mips.length }} 级</span>
          </div>
          <div class="tbl">
            <div class="tr th">
              <span>层</span><span>分辨率</span><span>偏移</span><span>大小</span>
            </div>
            <div
              v-for="m in info.mips"
              :key="m.level"
              class="tr"
              :class="{ active: m.level === level }"
              :title="`点击预览 mip ${m.level}`"
              @click="pickLevel(m.level)"
            >
              <span class="mono">{{ m.level }}</span>
              <span class="mono">{{ m.width }}×{{ m.height }}</span>
              <span class="mono faint">0x{{ hex(m.offset, 6) }}</span>
              <span class="mono">{{ formatBytes(m.bytes) }}</span>
            </div>
          </div>
          <p class="note">
            mip 链是倒着存的：紧跟数据区的是最小层，mip0（原图）在文件末尾。
          </p>
        </div>
      </div>

      <!-- 右列：概览 / 体检 / flags / 资源目录 -->
      <div class="col">
        <div v-if="info.warnings.length" class="card panel warn-card">
          <div class="panel-head">
            <h2><Icon name="alert" :size="14" /> 解析提示</h2>
            <span class="chip">{{ info.warnings.length }}</span>
          </div>
          <ul class="warn-list">
            <li v-for="w in info.warnings" :key="w">{{ w }}</li>
          </ul>
        </div>

        <div class="card panel">
          <div class="panel-head">
            <h2>概览</h2>
            <div class="head-actions">
              <button class="link" @click="copySummary">
                <Icon name="file" :size="11" /> 复制摘要
              </button>
            </div>
          </div>

          <dl class="kv">
            <div><dt>版本</dt><dd class="mono">{{ info.version }}</dd></div>
            <div><dt>尺寸</dt><dd class="mono">{{ info.width }} × {{ info.height }}</dd></div>
            <div><dt>格式</dt><dd>{{ info.imageFormatName }}</dd></div>
            <div><dt>Mip</dt><dd>{{ info.mips.length }} / 上限 {{ info.maxMips }}</dd></div>
            <div><dt>帧 / 面</dt><dd>{{ info.frames }} / {{ info.faces }}</dd></div>
            <div><dt>深度</dt><dd>{{ info.depth }}</dd></div>
            <div><dt>头部</dt><dd>{{ info.headerSize }} B</dd></div>
            <div><dt>文件</dt><dd>{{ formatBytes(info.fileBytes) }}</dd></div>
            <div><dt>图像数据</dt><dd class="mono">0x{{ hex(info.imageOffset, 6) }}</dd></div>
            <div><dt>数据量</dt><dd>{{ formatBytes(info.imageBytes) }}</dd></div>
            <div class="wide"><dt>反射率</dt><dd class="mono">{{ reflectivityText }}</dd></div>
            <div class="wide"><dt>BumpScale</dt><dd class="mono">{{ info.bumpScale.toFixed(3) }}</dd></div>
          </dl>
        </div>

        <div class="card panel">
          <div class="panel-head">
            <h2>喷漆适用性</h2>
            <span class="chip" :class="{ bad: failedChecks.length > 0, warn: !failedChecks.length && hintChecks.length > 0 }">
              {{
                failedChecks.length
                  ? `${failedChecks.length} 项不满足`
                  : hintChecks.length
                    ? `${hintChecks.length} 项提示`
                    : "全部满足"
              }}
            </span>
          </div>
          <ul class="checks">
            <li
              v-for="c in info.checks"
              :key="c.key"
              :class="c.hint ? 'hint' : c.ok ? 'ok' : 'bad'"
            >
              <Icon :name="c.hint ? 'info' : c.ok ? 'check' : 'x'" :size="11" />
              <span class="check-label">{{ c.label }}</span>
              <span class="check-detail">{{ c.detail }}</span>
            </li>
          </ul>
        </div>

        <div class="card panel">
          <div class="panel-head">
            <h2>Flags</h2>
            <span class="chip mono">0x{{ hex(info.flags, 4) }}</span>
          </div>
          <div class="flag-chips">
            <span
              v-for="f in info.flagRows"
              :key="f.bit + f.name"
              class="flag"
              :class="{ on: f.set }"
              @mouseenter="hoverFlag(f, $event)"
              @mouseleave="hoverFlag(null)"
            >
              {{ f.name }}
            </span>

            <!-- 说明框：挂在 chips 里做绝对定位，跟着被悬停的那一项走 -->
            <div v-if="flagTip" class="flag-tip" :style="{ left: `${flagTip.left}px` }">
              <div class="tip-head">
                <span class="mono tip-name">{{ flagTip.name }}</span>
                <span class="chip mono">0x{{ hex(flagTip.bit, 4) }}</span>
                <span class="chip state" :class="{ on: flagTip.set }">
                  {{ flagTip.set ? "已设置" : "未设置" }}
                </span>
              </div>
              <p class="tip-desc">{{ flagTip.desc }}</p>
            </div>
          </div>
          <p class="note">
            悬停任意一项看它管什么。亮的是已设置，暗的是未设置；喷漆最常踩的是
            <code class="mono">NOMIP</code> 和 <code class="mono">EIGHTBITALPHA</code>。
          </p>
        </div>

      </div>
    </div>

    <!-- 头部字段 / 原始字节左右各半：左边查字段含义，右边就地对照字节，不用滚到底部 -->
    <template v-if="info">
      <div class="head-split">
        <div class="card panel">
          <div class="panel-head">
            <h2>头部字段</h2>
            <div class="head-actions">
              <span class="chip">填充共 {{ padTotal }} B</span>
              <span v-if="padDirty" class="chip bad" title="填充区出现了非 0 字节，文件可能被改过">
                填充非 0
              </span>
              <span class="chip">{{ headerRows.length }} 项</span>
            </div>
          </div>
          <div class="tbl head-tbl">
            <div class="tr th">
              <span>偏移</span><span>字段</span><span>类型</span><span>值</span>
            </div>
            <div
              v-for="row in headerRows"
              :key="row.offset + row.field"
              class="tr field-row"
              :class="{ hot: hovered && hovered.start === row.start, pad: row.pad }"
              @mouseenter="hoverField(row)"
              @mouseleave="hoverField(null)"
            >
              <span class="mono faint">{{ row.offset }}</span>
              <span class="mono field">{{ row.field }}</span>
              <span class="mono type">{{ row.type }}</span>
              <span class="mono val" :class="{ bad: row.pad && row.value.includes('非 0') }">
                {{ row.value }}
              </span>
              <span class="desc">{{ row.desc }}</span>
            </div>
          </div>

          <p class="note">
            悬停任意一行，右边「原始字节」里对应的字节和 ASCII 会同步高亮<template v-if="hovered"
              >（这一段占 {{ hovered.len }} 字节）</template
            >。斜体的 <code class="mono">padding</code> 也是头部的一部分：不是丢了字段，是规范要求的
            对齐填充，正常一律全 0。
          </p>
        </div>

        <div class="card panel dump-panel">
          <div class="panel-head">
            <h2>原始字节</h2>
            <div class="head-actions">
              <span class="chip mono">{{ info.headerDump.length }} B</span>
              <span class="chip">{{ dumpRows.length }} 行</span>
            </div>
          </div>
          <pre ref="dumpEl" class="dump mono"><span v-for="row in dumpRows" :key="row.offset" class="dump-row">{{ row.offset }}{{ "  " }}<span
  v-for="b in row.bytes"
  :key="b.i"
  class="dump-byte"
  :class="{ hot: isHot(b.i) }"
>{{ b.text }}</span>{{ row.pad }}{{ "  " }}<span
  v-for="c in row.bytes"
  :key="'a' + c.i"
  class="dump-char"
  :class="{ hot: isHot(c.i) }"
>{{ c.ch }}</span>
</span></pre>
        </div>
      </div>

      <div v-if="info.resources.length" class="card panel">
        <div class="panel-head">
          <h2>资源目录</h2>
          <span class="chip">7.3+</span>
        </div>
        <div class="tbl res-tbl">
          <div class="tr th">
            <span>类型</span><span>flags</span><span>偏移 / 值</span>
          </div>
          <div v-for="r in info.resources" :key="r.typeId + '-' + r.offset" class="tr">
            <span class="res-name">{{ r.name }}</span>
            <span class="mono faint">{{ r.flags }}</span>
            <span class="mono">
              {{ r.inline ? `内联值 ${r.offset}` : `0x${hex(r.offset, 6)}` }}
            </span>
          </div>
        </div>
      </div>
    </template>
  </div>
</template>

<style scoped>
.vtf-pane {
  display: flex;
  flex-direction: column;
  gap: 14px;
}

/* 父级页面的 .panel / .panel-head 是 scoped 的，进不来子组件，这里补一份 */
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
  display: flex;
  align-items: center;
  gap: 6px;
  font-size: 13px;
  font-weight: 600;
  letter-spacing: 0.3px;
}

.head-actions {
  display: flex;
  align-items: center;
  gap: 8px;
  flex: 0 0 auto;
  flex-wrap: wrap;
  justify-content: flex-end;
  /* 标题在左、操作在右；挤的时候操作整体换到第二行，不压缩标题 */
  row-gap: 6px;
}

/* 帧率下拉：跟 28px 的小按钮同高，别用 .select 的 150px 最小宽 */
.fps-select {
  height: 28px;
  width: auto;
  min-width: 0;
  padding: 0 4px 0 8px;
  font-size: 12px;
}

.link {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  padding: 0;
  border: none;
  background: none;
  cursor: pointer;
  font-size: 11px;
  color: var(--text-3);
}

.link:hover {
  color: var(--accent-text);
}

.empty-mini {
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  gap: 6px;
  /* 占满父级剩余高度，让 justify-content:center 真正把文字放到垂直中央；
     原 220px 固定高会在下方留一大片空白 */
  flex: 1 1 0;
  min-height: 0;
  color: var(--text-3);
  text-align: center;
}

.empty-mini p {
  font-size: 12.5px;
  color: var(--text-2);
}

.chip {
  white-space: nowrap;
  flex: 0 0 auto;
}

/* ---------- 顶部工具条 ---------- */
.toolbar {
  display: flex;
  align-items: center;
  gap: 14px;
  flex-wrap: wrap;
  padding: 12px 14px;
}

.tool-actions {
  display: flex;
  align-items: center;
  gap: 8px;
}

.file-line {
  display: flex;
  align-items: center;
  gap: 8px;
  min-width: 0;
  flex: 1;
}

.file-name {
  font-size: 13px;
  font-weight: 600;
  color: var(--text);
  flex: 0 0 auto;
}

.file-origin {
  font-size: 11px;
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.hint {
  font-size: 12px;
}

/* 文件行 flex:1 已经把它顶到最右；解析中（还没有 info）时靠这条兜底 */
.close-file {
  margin-left: auto;
  flex: 0 0 auto;
}

.loading {
  display: flex;
  align-items: center;
  gap: 10px;
  padding: 22px;
}

.skeleton-line {
  width: 120px;
  height: 10px;
  border-radius: 6px;
  background: linear-gradient(90deg, var(--skeleton-a), var(--skeleton-b), var(--skeleton-a));
  background-size: 200% 100%;
  animation: shimmer 1.2s infinite linear;
}

@keyframes shimmer {
  from {
    background-position: 200% 0;
  }
  to {
    background-position: 0 0;
  }
}

/* ---------- 两列 ---------- */
/* 列宽必须和下面 .head-split 用同一套：否则上半部分左右列各是 1.12fr/0.88fr，
   跟「头部字段 / 原始字节」的 1fr/1fr 差几十像素，两段竖向分割线对不上，
   看着像错位。统一成等宽后，整页只有一条分割线。 */
.vtf-grid {
  display: grid;
  grid-template-columns: minmax(0, 1fr) minmax(0, 1fr);
  gap: 14px;
  align-items: start;
}

.col {
  display: flex;
  flex-direction: column;
  gap: 14px;
  min-width: 0;
}

@media (max-width: 1180px) {
  .vtf-grid {
    grid-template-columns: minmax(0, 1fr);
  }
}

/* ---------- 预览 ---------- */
.preview-area {
  border: 1px solid var(--border);
  border-radius: 10px;
  background-color: var(--panel-2);
  /* 棋盘格底走全局 `.checker`（纯色 SVG 瓦片）：老的四层渐变拼法在
     字号 zoom / 系统缩放下会漏出 1px 竖线，看着像图里多了一条黑线 */
  /* 固定高度：切 mip / 帧时框不跟着跳，放大后靠平移看局部 */
  height: 360px;
  position: relative;
  display: grid;
  place-items: center;
  padding: 12px;
  overflow: hidden;
  cursor: grab;
}

.preview-area.grabbing {
  cursor: grabbing;
}

.preview-img {
  max-width: 100%;
  max-height: 100%;
  image-rendering: auto;
  border-radius: 4px;
  transform-origin: center center;
  user-select: none;
  -webkit-user-drag: none;
}

/* 右下角的缩放比例：常驻显示，方便知道自己放到了几倍 */
.zoom-bar {
  position: absolute;
  right: 8px;
  bottom: 8px;
  display: flex;
  align-items: center;
  gap: 7px;
  padding: 2px 8px;
  border: 1px solid var(--border);
  border-radius: 6px;
  background: var(--panel);
  font-size: 10.5px;
  color: var(--text-3);
}

.zoom-bar .link {
  font-size: 10.5px;
}

.preview-area.failed {
  background-image: none;
}

.preview-fail {
  display: flex;
  align-items: center;
  gap: 8px;
  font-size: 12px;
  color: var(--danger-text);
  background: var(--danger-soft);
  border: 1px solid var(--danger-line);
  border-radius: 8px;
  padding: 10px 12px;
  max-width: 90%;
}

.preview-foot {
  display: flex;
  align-items: center;
  gap: 8px;
  flex-wrap: wrap;
  margin-top: 10px;
}

.mini {
  font-size: 11px;
  color: var(--text-3);
}

.select {
  width: auto;
  min-width: 150px;
  padding: 5px 8px;
  font-size: 11.5px;
}

.thumb {
  display: flex;
  align-items: center;
  gap: 6px;
  margin-left: auto;
  font-size: 10.5px;
}

.thumb img {
  width: 32px;
  height: 32px;
  border-radius: 4px;
  border: 1px solid var(--border);
  image-rendering: pixelated;
}

/* ---------- 文件布局 ---------- */
.layout-bar {
  display: flex;
  height: 26px;
  border-radius: 7px;
  overflow: hidden;
  border: 1px solid var(--border);
  background: var(--panel-2);
}

.seg {
  display: flex;
  align-items: center;
  justify-content: center;
  min-width: 6px;
  font-size: 10px;
  color: var(--text-2);
  overflow: hidden;
  white-space: nowrap;
  border-right: 1px solid var(--panel);
}

.seg:last-child {
  border-right: none;
}

.seg.header {
  background: var(--accent-soft);
  color: var(--accent-text);
}

.seg.thumb {
  background: var(--info-soft);
  color: var(--info-text);
}

.seg.image {
  background: var(--ok-soft);
  color: var(--ok-text);
}

.seg.extra {
  background: var(--warn-soft);
  color: var(--warn-text);
}

.layout-list {
  list-style: none;
  margin: 10px 0 0;
  padding: 0;
  display: flex;
  flex-direction: column;
  gap: 5px;
}

.layout-list li {
  display: grid;
  grid-template-columns: 10px 1fr auto auto 48px;
  align-items: center;
  gap: 8px;
  font-size: 11.5px;
  color: var(--text-2);
}

.dot {
  width: 8px;
  height: 8px;
  border-radius: 3px;
  display: block;
}

.dot.header {
  background: var(--accent-bright);
}

.dot.thumb {
  background: var(--info-text);
}

.dot.image {
  background: var(--ok);
}

.dot.extra {
  background: var(--warn);
}

.layout-list .off,
.layout-list .size {
  font-size: 11px;
  color: var(--text-3);
}

.layout-list .pct {
  text-align: right;
  font-size: 10.5px;
}

/* ---------- 表格 ---------- */
.tbl {
  display: flex;
  flex-direction: column;
  font-size: 11.5px;
}

.tr {
  display: grid;
  grid-template-columns: 44px 1fr 96px 84px;
  gap: 8px;
  padding: 5px 6px;
  border-radius: 6px;
  color: var(--text-2);
}

.tr.th {
  color: var(--text-3);
  font-size: 10.5px;
  text-transform: uppercase;
  letter-spacing: 0.4px;
  border-bottom: 1px solid var(--line-soft);
  border-radius: 0;
  padding-bottom: 6px;
  margin-bottom: 2px;
}

.tbl .tr:not(.th):hover {
  background: var(--hover);
}

/* 悬停（也就是下方字节被高亮）的那一行，用同一套配色呼应 */
.head-tbl .tr.field-row:hover,
.head-tbl .tr.field-row.hot {
  background: var(--accent-soft);
}

.tr.active {
  background: var(--accent-soft);
  color: var(--accent-text);
}

.head-tbl .tr {
  /* 半宽后只剩 ~340px 内容宽：偏移/字段/类型都要收紧，剩下的全给值列 */
  grid-template-columns: 46px 122px 56px minmax(0, 1fr);
  gap: 8px;
}

/* 每个字段两行：第一行 偏移/字段/类型/值，第二行整宽放说明 */
.head-tbl .field-row {
  align-items: baseline;
  gap: 8px 10px;
  padding-bottom: 8px;
  border-bottom: 1px dashed var(--line-soft);
  border-radius: 0;
}

.head-tbl .field-row:last-child {
  border-bottom: none;
}

.head-tbl .type {
  font-size: 10.5px;
  color: var(--text-3);
  letter-spacing: 0.2px;
}

/* 填充段不是真字段：名字斜一点、淡一档，但位置和字节照样列出来 */
.head-tbl .tr.pad .field {
  font-style: italic;
  color: var(--text-3);
}

.head-tbl .tr.pad .val {
  color: var(--text-3);
}

/* 填充里有非 0 字节 —— 这是会被游戏忽略、但说明文件被改过的信号 */
.head-tbl .val.bad {
  color: var(--danger-text);
}

/* 头部字段 / 原始字节左右各半：原先是上下两块，查字段时要来回滚 */
.head-split {
  display: grid;
  grid-template-columns: minmax(0, 1fr) minmax(0, 1fr);
  gap: 14px;
  align-items: start;
}

/* 右侧就是给人对照看的，撑满面板并把长 dump 关在框里滚，不拉长整页；
   左栏比它长得多，吸顶后往下翻字段时字节一直可见 */
.dump-panel {
  display: flex;
  flex-direction: column;
  min-width: 0;
  position: sticky;
  top: 12px;
}

.head-tbl .desc {
  grid-column: 1 / -1;
  font-size: 11px;
  line-height: 1.6;
  /* 是一整句说明，不是标签 —— 比类型列再亮一档，深色下才不糊 */
  color: var(--text-2);
}

.head-tbl .tr.field-row.hot .desc {
  color: inherit;
  opacity: 0.85;
}

.res-tbl .tr {
  grid-template-columns: 260px 70px 1fr;
}

.res-name {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.field {
  color: var(--text-3);
}

.val {
  color: var(--text);
  overflow-wrap: anywhere;
}

/* ---------- 概览 kv ---------- */
.kv {
  display: grid;
  grid-template-columns: minmax(0, 1fr) minmax(0, 1fr);
  gap: 6px 20px;
  margin: 0;
}

.kv > div {
  display: flex;
  align-items: baseline;
  justify-content: space-between;
  gap: 8px;
  padding: 5px 0;
  border-bottom: 1px dashed var(--line-soft);
  min-width: 0;
}

.kv > div.wide {
  grid-column: 1 / -1;
}

.kv dt {
  font-size: 11px;
  color: var(--text-3);
  flex: 0 0 auto;
}

.kv dd {
  margin: 0;
  font-size: 12px;
  color: var(--text);
  text-align: right;
  overflow-wrap: anywhere;
}

/* ---------- 体检 ---------- */
.checks {
  list-style: none;
  margin: 0;
  padding: 0;
  display: flex;
  flex-direction: column;
  gap: 6px;
}

.checks li {
  display: flex;
  align-items: center;
  gap: 7px;
  font-size: 11.5px;
  padding: 6px 8px;
  border-radius: 7px;
  background: var(--fill-soft);
}

.checks li.ok {
  background: var(--ok-soft);
  color: var(--ok-text);
}

.checks li.bad {
  background: var(--danger-soft);
  color: var(--danger-text);
}

/* 提示项：不阻断生成，别用红色吓人 */
.checks li.hint {
  background: var(--warn-soft);
  color: var(--warn-text);
}

.check-label {
  flex: 0 0 auto;
  font-weight: 550;
}

.check-detail {
  color: var(--text-3);
  font-size: 10.5px;
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.checks li.ok .check-detail,
.checks li.bad .check-detail,
.checks li.hint .check-detail {
  color: inherit;
  opacity: 0.72;
}

.chip.bad {
  color: var(--danger-text);
  background: var(--danger-soft);
  border-color: var(--danger-line);
}

.chip.warn {
  color: var(--warn-text);
  background: var(--warn-soft);
  border-color: var(--warn-line);
}

/* ---------- flags ---------- */
.flag-chips {
  display: flex;
  flex-wrap: wrap;
  gap: 6px;
  position: relative;
}

.flag {
  font-size: 10.5px;
  font-family: var(--mono);
  padding: 3px 7px;
  border-radius: 6px;
  border: 1px solid var(--border);
  color: var(--text-3);
  background: var(--panel-2);
  cursor: help;
}

.flag.on {
  color: var(--accent-text);
  background: var(--accent-soft);
  border-color: var(--accent-line);
}

/* 悬停说明框：绝对定位在 chips 里，坐标由 offsetLeft 算，不受页面 UI 缩放影响 */
.flag-tip {
  position: absolute;
  top: calc(100% + 8px);
  z-index: 20;
  width: 272px;
  padding: 9px 11px 10px;
  border: 1px solid var(--border);
  border-radius: 8px;
  background: var(--panel);
  box-shadow: 0 10px 26px rgba(16, 20, 28, 0.18);
  pointer-events: none;
}

.flag-tip .tip-head {
  display: flex;
  align-items: center;
  gap: 6px;
  margin-bottom: 6px;
}

.flag-tip .tip-name {
  font-size: 11.5px;
  color: var(--text);
  letter-spacing: 0.3px;
}

.flag-tip .chip.state.on {
  color: var(--ok-text);
  background: var(--ok-soft);
  border-color: var(--ok-line);
}

.flag-tip .tip-desc {
  margin: 0;
  font-size: 11px;
  line-height: 1.65;
  color: var(--text-2);
}

/* ---------- 提示 / 字节 ---------- */
.warn-card {
  border-color: var(--warn-line);
  background: var(--warn-soft);
}

.warn-card h2 {
  display: flex;
  align-items: center;
  gap: 6px;
  color: var(--warn-text);
}

.warn-list {
  margin: 0;
  padding-left: 16px;
  font-size: 11.5px;
  color: var(--warn-text);
  display: flex;
  flex-direction: column;
  gap: 4px;
}

.dump {
  margin: 0;
  font-size: 10.5px;
  line-height: 1.55;
  color: var(--text-2);
  /* 右侧面板宽度减半，长 dump（资源目录多时）关在框里滚，避免整页被拉长 */
  overflow: auto;
  max-height: 520px;
  white-space: pre;
}

.dump-row {
  display: block;
}

.dump-byte,
.dump-char {
  border-radius: 2px;
}

/* 头部字段悬停：十六进制和 ASCII 两列一起亮，位置一眼对上 */
.dump-byte.hot,
.dump-char.hot {
  background: var(--accent-soft);
  color: var(--accent-text);
}

.note {
  margin: 10px 0 0;
  font-size: 11px;
  line-height: 1.6;
  color: var(--text-3);
}

/* ---------- 窄窗口 ---------- */
/* 断点必须放在文件末尾：CSS 同特异性靠源码顺序决胜，
   写在前面的 @media 会被后面同名的 grid-template-columns / position 覆盖，等于没写 */
@media (max-width: 1180px) {
  .head-split {
    grid-template-columns: minmax(0, 1fr);
  }

  /* 单列布局下右侧不再吸顶，否则往下翻字段时 dump 会盖住内容 */
  .dump-panel {
    position: static;
  }
}
</style>
