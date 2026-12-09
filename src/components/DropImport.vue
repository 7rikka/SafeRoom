<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch } from "vue";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { api, IS_TAURI, onImportProgress, onImportVerify, toMessage } from "@/api";
import { useLibrary } from "@/composables/useLibrary";
import { useToast } from "@/composables/useToast";
import type { DroppedFile, ImportVerifyUpdate } from "@/types";
import { formatBytes } from "@/utils";
import Icon from "./Icon.vue";

/**
 * 把 VPK 从资源管理器拖进窗口来导入。
 *
 * 用 Tauri 的窗口级拖放事件（`onDragDropEvent`）而不是 HTML5 的 drop：
 * WebView2 里 HTML5 的 `dataTransfer.files` 拿不到真实磁盘路径，没法复制/移动。
 *
 * 注意 `tauri.conf.json` 必须保持 `dragDropEnabled: true`，否则事件根本不会来。
 * 页面内部的 HTML5 拖拽（把 MOD 拖到合集上）不受影响，那是 webview 内的行为。
 */
const toast = useToast();
const { activeLibrary, refresh } = useLibrary();

/**
 * 当前页由自己接管拖放，窗口级监听让位（工具箱 / 设置页）。
 *
 * 工具箱的喷漆页要把图片拖进去（那边自己订阅拖放事件），其余子页什么都不收；
 * 设置页整页都是表单，拖进来只会弹出「导入 VPK」把人吓一跳。
 * 让位只是「不亮遮罩、不弹框」，不注销监听 —— 切页回来不用重新订阅。
 */
const props = defineProps<{ disabled?: boolean }>();

/** 正在往窗口上拖（显示遮罩） */
const dragging = ref(false);
/** 松开鼠标后解析出来的候选清单；null = 不显示弹窗 */
const candidates = ref<DroppedFile[] | null>(null);
const picked = ref<Set<string>>(new Set());
const mode = ref<"copy" | "move">("copy");
const busy = ref(false);

/**
 * 「核对」——弹窗一露头就开始，不等用户点入库。
 *
 * 文件名像工坊 id 的那几个要问一次接口 + 读一遍盘算 sha1，190 MB 的包就是一两秒；
 * 以前这些活儿全闷在「复制入库」里，界面只显示「导入中…」，看着像卡死。
 * 现在结论按文件推过来，行上直接标「工坊物品 / 本地文件 / 库里已有」，
 * 后端同时把结论缓存住，点入库时不会再核一遍。
 */
const verdicts = ref(new Map<string, ImportVerifyUpdate>());
const verifyDone = ref(0);
const verifyTotal = ref(0);
const verifying = ref(false);

/** 本轮核对涉及哪些路径：上一批的迟到事件直接丢掉 */
let verifyPaths = new Set<string>();
let unlistenVerify: (() => void) | null = null;
/** 核对期间的兜底计时器：后端线程万一中途没了，别把「入库」永久禁在这儿 */
let verifyGuard: ReturnType<typeof setTimeout> | null = null;

/**
 * 真正入库（复制 / 移动）的进度。
 *
 * 一个 190 MB 的包从 C: 复制到 D: 要十几秒，以前界面只有一句「导入中…」，
 * 和后端在干嘛完全看不出来。后端按 1 MB 一块读、每 120ms 推一次字节数，
 * 这里画条进度条 + 正在搬的文件名。
 */
const importDone = ref(0);
const importTotal = ref(0);
const importFile = ref("");
let unlistenProgress: (() => void) | null = null;

const importPercent = computed(() =>
  importTotal.value
    ? Math.min(100, Math.round((importDone.value / importTotal.value) * 100))
    : 0,
);

let unlisten: (() => void) | null = null;

function finishVerify() {
  verifying.value = false;
  if (verifyGuard) {
    clearTimeout(verifyGuard);
    verifyGuard = null;
  }
}

function applyVerify(update: ImportVerifyUpdate) {
  if (!verifyPaths.has(update.path)) return;
  verifyTotal.value = update.total;
  // 多线程核对的完成顺序是乱的，进度只许往前 —— 否则条子会来回跳
  verifyDone.value = Math.max(verifyDone.value, update.done);
  if (update.verdict === "checking") return;
  verdicts.value.set(update.path, update);
  if (update.done >= update.total) finishVerify();
}

function startVerify(paths: string[]) {
  verifyPaths = new Set(paths);
  verdicts.value = new Map();
  verifyDone.value = 0;
  verifyTotal.value = paths.length;
  if (verifyGuard) clearTimeout(verifyGuard);
  verifyGuard = null;
  // 演示模式（浏览器里跑 mock）没有后端事件，别把按钮永久禁在这儿
  if (!paths.length || !IS_TAURI) {
    verifying.value = false;
    return;
  }
  verifying.value = true;
  // 后端线程万一中途没了（换库、进程被杀），不能让「入库」一直灰着
  verifyGuard = setTimeout(finishVerify, 180_000);
  api.importVerify(activeLibrary.value?.id ?? null, paths).catch((err) => {
    finishVerify();
    toast.error(toMessage(err));
  });
}

async function handleDrop(paths: string[]) {
  dragging.value = false;
  if (!paths.length) return;
  if (!activeLibrary.value) {
    toast.error("还没有 MOD 库，先在首页创建一个再导入");
    return;
  }
  // 上一批候选（尤其压缩包解出的临时文件）先收掉；新一批会重建自己的会话
  void api.importDiscard().catch(() => {});
  try {
    const found = await api.importProbe(activeLibrary.value.id, paths);
    candidates.value = found;
    picked.value = new Set(found.map((f) => f.path));
    startVerify(found.map((f) => f.path));
  } catch (err) {
    void api.importDiscard().catch(() => {});
    toast.error(toMessage(err));
  }
}

// 拖到一半切到工具箱 / 设置：遮罩得跟着消失，否则会一直盖在那页上
watch(
  () => props.disabled,
  (next) => {
    if (next) dragging.value = false;
  },
);

onMounted(async () => {
  if (!IS_TAURI) return;
  try {
    unlistenVerify = await onImportVerify(applyVerify);
  } catch {
    // 事件订阅不上就退化成「不显示核对进度」，不挡导入
  }
  try {
    unlistenProgress = await onImportProgress((p) => {
      importDone.value = p.done;
      importTotal.value = p.total;
      importFile.value = p.file;
    });
  } catch {
    // 同上：没有进度条也还能导入
  }
  try {
    unlisten = await getCurrentWebview().onDragDropEvent(async (event) => {
      const payload = event.payload;
      if (payload.type === "enter" || payload.type === "over") {
        // 没库的时候别亮遮罩：拖进来也导不进去，只会白高兴一场
        dragging.value = !!activeLibrary.value && !props.disabled;
        return;
      }
      if (payload.type === "leave") {
        dragging.value = false;
        return;
      }
      if (payload.type === "drop") {
        if (props.disabled) {
          dragging.value = false;
          return;
        }
        await handleDrop(payload.paths ?? []);
      }
    });
  } catch {
    // 拿不到拖放事件（旧 WebView / 配置关了）就当这个功能不存在，别刷错误提示
  }
});

onBeforeUnmount(() => {
  unlisten?.();
  unlisten = null;
  unlistenVerify?.();
  unlistenVerify = null;
  unlistenProgress?.();
  unlistenProgress = null;
  if (verifyGuard) {
    clearTimeout(verifyGuard);
    verifyGuard = null;
  }
  void api.importDiscard().catch(() => {});
});

const pickedFiles = computed(() => (candidates.value ?? []).filter((f) => picked.value.has(f.path)));
const pickedBytes = computed(() => pickedFiles.value.reduce((sum, f) => sum + f.size, 0));
/** 压缩包里的条目来自临时目录：整批按复制入库，原压缩包绝不改动 */
const pickedArchives = computed(
  () => pickedFiles.value.filter((f) => f.sourceKind === "archive").length,
);
const effectiveMode = computed<"copy" | "move">(() =>
  pickedArchives.value ? "copy" : mode.value,
);
const allPicked = computed(
  () => !!candidates.value?.length && candidates.value.every((f) => picked.value.has(f.path)),
);

const recognizedCount = computed(
  () => [...verdicts.value.values()].filter((v) => v.verdict === "workshop").length,
);
const verifyPercent = computed(() =>
  verifyTotal.value ? Math.round((verifyDone.value / verifyTotal.value) * 100) : 0,
);

/** 行尾那枚小徽标：核对中 / 工坊物品 / 本地文件 / 库里已有 / 核对失败 */
function badgeOf(file: DroppedFile): { cls: string; text: string; tip: string } {
  const v = verdicts.value.get(file.path);
  if (!v) {
    if (!verifying.value) return { cls: "", text: "", tip: "" };
    return { cls: "checking", text: "核对中", tip: "正在问工坊接口、比对内容指纹…" };
  }
  switch (v.verdict) {
    case "workshop":
      return {
        cls: "ws",
        text: "工坊物品",
        tip: `#${v.workshopId} ${v.title ?? ""} · 内容指纹对上了，入库不用重下`,
      };
    case "skip":
      return { cls: "skip", text: "库里已有", tip: v.note ?? "库里已经有这个工坊物品" };
    case "error":
      return { cls: "err", text: "核对失败", tip: v.note ?? "读盘失败" };
    default:
      return { cls: "plain", text: "本地文件", tip: v.note ?? "按普通 vpk 平铺导入" };
  }
}

/** 列表行 = 候选文件 + 它当前的核对结论（模板里不用反复查表） */
const rows = computed(() =>
  (candidates.value ?? []).map((file) => ({ file, badge: badgeOf(file) })),
);

function toggle(file: DroppedFile) {
  const next = new Set(picked.value);
  if (next.has(file.path)) next.delete(file.path);
  else next.add(file.path);
  picked.value = next;
}

function toggleAll() {
  if (!candidates.value) return;
  picked.value = allPicked.value ? new Set() : new Set(candidates.value.map((f) => f.path));
}

function close() {
  if (busy.value) return;
  void api.importDiscard().catch(() => {});
  candidates.value = null;
  picked.value = new Set();
  // 关弹窗就不再关心后台那轮核对了：迟到的结果按路径过滤掉
  verifyPaths = new Set();
  verdicts.value = new Map();
  verifyDone.value = 0;
  verifyTotal.value = 0;
  importDone.value = 0;
  importTotal.value = 0;
  importFile.value = "";
  finishVerify();
}

async function confirmImport() {
  const list = pickedFiles.value;
  if (!list.length || busy.value) return;
  const archiveCount = pickedArchives.value;
  const pickedMode = effectiveMode.value;
  busy.value = true;
  // 上一轮的进度别残留：后端第一条事件到之前先显示 0%
  importDone.value = 0;
  importTotal.value = list.reduce((sum, f) => sum + f.size, 0);
  importFile.value = list[0]?.fileName ?? "";
  try {
    const report = await api.importVpks(
      activeLibrary.value?.id,
      list.map((f) => f.path),
      pickedMode,
    );
    if (report.imported.length) {
      // 文件名就是工坊 id、内容 sha1 也对得上的那几个，是按工坊 MOD 入库的：
      // 标题/作者/封面/标签都补齐了，不用重下。这一句得说出来，
      // 否则用户会奇怪「我明明拖的是本地文件，怎么变成工坊物品了」
      const asWorkshop = report.recognized?.length ?? 0;
      const parts: string[] = [];
      if (archiveCount) parts.push(`${archiveCount} 个来自压缩包`);
      if (asWorkshop) parts.push(`${asWorkshop} 个认成工坊物品`);
      const extra = parts.length ? `，${parts.join("，")}` : "";
      toast.success(
        `已导入 ${report.imported.length} 个 VPK${extra}${report.mode === "move" ? "（源文件已移走）" : ""}`,
      );
      await refresh();
    }
    if (report.errors.length) {
      toast.error(`${report.errors.length} 个导入失败：${report.errors[0]}`);
    }
    if (!report.imported.length && !report.errors.length) {
      toast.info("没有文件被导入");
    }
    busy.value = false;
    close();
  } catch (err) {
    toast.error(toMessage(err));
    busy.value = false;
  }
}
</script>

<template>
  <!-- 拖拽遮罩：盖住整个窗口，明确告诉用户「松手就导入」 -->
  <Teleport to="body">
    <Transition name="drop">
    <div v-if="dragging" class="drop-overlay">
      <div class="drop-frame">
        <div class="drop-mark">
          <Icon name="import" :size="40" />
        </div>
        <p class="drop-title">拖入 VPK 文件完成导入</p>
        <p class="drop-sub">
          支持单个/多个 <code class="mono">.vpk</code>、文件夹，以及
          <code class="mono">.zip / .7z / .rar</code> 压缩包（自动找里面的 VPK）
          <span class="drop-target">→ {{ activeLibrary?.name }}</span>
        </p>
      </div>
    </div>
    </Transition>

    <!-- 松开后的确认弹窗：勾选 + 复制/移动。点窗口外面**不关**：这里面装的是刚拖进来的
         一批文件，误点一下就全没了，只能重新拖一次。要关走右上角 × 或「取消」。 -->
    <div v-if="candidates" class="import-overlay">
      <div class="import-box" role="dialog" aria-modal="true" aria-label="导入 VPK">
        <header class="import-head">
          <div class="head-text">
            <h3>导入 {{ candidates.length }} 个 VPK</h3>
            <p class="faint">
              文件名是工坊 id 的会按工坊物品认一遍（内容对得上就不用重下），其余放进库根目录
            </p>
          </div>
          <button class="icon-close" title="关闭" @click="close"><Icon name="x" :size="14" /></button>
        </header>

        <!-- 弹窗一露头就开始核对，进度明写在这儿：哪些认成工坊物品、核到第几个 -->
        <div v-if="verifyTotal" class="verify-strip">
          <div class="verify-line">
            <span v-if="verifying" class="verify-dot" aria-hidden="true"></span>
            <span v-if="verifying">正在核对 {{ verifyDone }} / {{ verifyTotal }}</span>
            <span v-else class="verify-done">
              核对完成 · {{ verifyTotal }} 个文件<template v-if="recognizedCount"
                >，<b>{{ recognizedCount }}</b> 个认出工坊物品</template
              >
            </span>
          </div>
          <!-- 核对完了就把进度条撤掉，只留一句结论；留着一条满格色带反倒像分隔线 -->
          <div v-if="verifying" class="verify-bar">
            <i :style="{ width: `${verifyPercent}%` }"></i>
          </div>
        </div>

        <div class="import-list">
          <label class="list-head">
            <input type="checkbox" class="pick" :checked="allPicked" @change="toggleAll" />
            <span>全选</span>
            <span class="faint">{{ pickedFiles.length }} / {{ candidates.length }}</span>
          </label>
          <label v-for="row in rows" :key="row.file.path" class="list-row">
            <input
              type="checkbox"
              class="pick"
              :checked="picked.has(row.file.path)"
              @change="toggle(row.file)"
            />
            <Icon name="package" :size="14" class="row-icon" />
            <span class="row-name" :title="row.file.path">{{ row.file.fileName }}</span>
            <span
              v-if="row.file.sourceKind === 'archive'"
              class="row-source"
              :title="`${row.file.archiveName ?? '压缩包'} → ${row.file.entryName ?? row.file.fileName}（原包保留）`"
            >
              {{ row.file.archiveName ?? "压缩包" }}
            </span>
            <span
              v-if="row.badge.text"
              class="row-badge"
              :class="`rb-${row.badge.cls}`"
              :title="row.badge.tip"
            >
              {{ row.badge.text }}
            </span>
            <span v-if="row.file.exists" class="row-warn" title="库里已有同名文件，导入时会自动改名">
              重名
            </span>
            <span class="row-size">{{ formatBytes(row.file.size) }}</span>
          </label>
        </div>

        <div class="mode-line">
          <span class="mode-label">导入方式</span>
          <div class="mode-group">
            <button
              class="mode-btn"
              :class="{ active: effectiveMode === 'copy' }"
              @click="mode = 'copy'"
            >
              复制
            </button>
            <button
              class="mode-btn"
              :class="{ active: effectiveMode === 'move' }"
              :disabled="pickedArchives > 0"
              :title="pickedArchives ? '含压缩包时按复制处理' : ''"
              @click="mode = 'move'"
            >
              移动
            </button>
          </div>
          <p class="mode-note">
            {{
              pickedArchives
                ? `含 ${pickedArchives} 个压缩包条目：整批按复制入库，原压缩包不会改动`
                : effectiveMode === "copy"
                  ? "源文件保留在原处，库里放一份副本"
                  : "源文件移到库里（原位置不再保留）"
            }}
          </p>
        </div>

        <!-- 真正入库的进度：复制 / 移动大包要十几秒，光转「导入中…」像卡死 -->
        <div v-if="busy && importTotal" class="import-strip">
          <div class="verify-line">
            <span class="verify-dot" aria-hidden="true"></span>
            <span>
              {{ effectiveMode === "move" ? "正在移动到库" : "正在复制到库" }} {{ importPercent }}%
            </span>
            <span class="import-file" :title="importFile">{{ importFile }}</span>
          </div>
          <div class="verify-bar">
            <i :style="{ width: `${Math.max(importPercent, 2)}%` }"></i>
          </div>
        </div>

        <footer class="import-foot">
          <span class="faint">
            已选 {{ pickedFiles.length }} 个 · {{ formatBytes(pickedBytes) }}
          </span>
          <span class="fold-actions">
            <button class="btn" :disabled="busy" @click="close">取消</button>
            <button
              class="btn btn-primary"
              :disabled="busy || verifying || !pickedFiles.length"
              @click="confirmImport"
            >
              <Icon :name="effectiveMode === 'move' ? 'import' : 'copy'" :size="14" />
              {{
                busy
                  ? importTotal
                    ? `导入中 ${importPercent}%`
                    : "导入中…"
                  : verifying
                    ? `核对中 ${verifyDone}/${verifyTotal}…`
                    : effectiveMode === "move"
                      ? "移动入库"
                      : "复制入库"
              }}
            </button>
          </span>
        </footer>
      </div>
    </div>
  </Teleport>
</template>

<style scoped>
/* 拖拽提示：快进慢出。进来要跟手（80ms，拖拽本来就急），出去从容一点 */
.drop-enter-active {
  transition: opacity 0.08s ease;
}
.drop-leave-active {
  transition: opacity 0.16s ease;
  pointer-events: none;
}
.drop-enter-from,
.drop-leave-to {
  opacity: 0;
}

@media (prefers-reduced-motion: reduce) {
  .drop-enter-active,
  .drop-leave-active {
    transition-duration: 0.01ms;
  }
}

/* ---------- 拖拽遮罩 ---------- */

.drop-overlay {
  position: fixed;
  inset: 0;
  z-index: 6000;
  display: grid;
  place-items: center;
  padding: 26px;
  background: var(--overlay);
  backdrop-filter: blur(3px);
  pointer-events: none;
}

.drop-frame {
  width: 100%;
  height: 100%;
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  gap: 10px;
  border-radius: 18px;
  border: 2px dashed var(--accent);
  background: var(--accent-soft);
}

.drop-mark {
  width: 86px;
  height: 86px;
  display: grid;
  place-items: center;
  border-radius: 24px;
  color: var(--accent-text);
  background: var(--panel);
  border: 1px solid var(--accent-line);
  box-shadow: var(--shadow-lg);
  animation: drop-float 1.7s ease-in-out infinite;
}

@keyframes drop-float {
  0%,
  100% {
    transform: translateY(0);
  }
  50% {
    transform: translateY(-7px);
  }
}

.drop-title {
  font-size: 19px;
  font-weight: 650;
  letter-spacing: 0.5px;
  color: var(--text);
}

.drop-sub {
  font-size: 12.5px;
  color: var(--text-2);
}

.drop-target {
  color: var(--accent-text);
  font-weight: 600;
}

/* ---------- 导入确认弹窗 ---------- */

.import-overlay {
  position: fixed;
  inset: 0;
  z-index: 77;
  display: flex;
  align-items: center;
  justify-content: center;
  padding: 24px;
  /* 浅色主题的 `--overlay` 只有 10% 黑，压不住底下的列表；雾璃皮肤的面板本身
     也是 72% 白，字会直接透过来。这里单独压一层，弹窗后面只留个轮廓。 */
  background: rgba(20, 24, 32, 0.34);
  backdrop-filter: blur(3px);
}

:global([data-theme="dark"]) .import-overlay {
  background: rgba(2, 4, 8, 0.62);
}

.import-box {
  width: min(560px, 100%);
  max-height: min(620px, 88vh);
  display: flex;
  flex-direction: column;
  padding: 16px 18px 14px;
  border-radius: 14px;
  /* 实底：`--panel` 在雾璃皮肤下是 72% 白的玻璃，文字会透出底下的列表 */
  background: var(--panel-solid, var(--panel));
  border: 1px solid var(--border-strong);
  box-shadow: var(--shadow-lg);
}

.import-head {
  display: flex;
  align-items: flex-start;
  justify-content: space-between;
  gap: 10px;
  margin-bottom: 10px;
}

.import-head h3 {
  font-size: 15px;
  font-weight: 620;
  color: var(--text);
}

.head-text .faint {
  margin-top: 3px;
  font-size: 11.5px;
  color: var(--text-3);
}

.icon-close {
  width: 24px;
  height: 24px;
  display: grid;
  place-items: center;
  border-radius: 7px;
  color: var(--text-3);
}

.icon-close:hover {
  color: var(--text);
  background: var(--hover-strong);
}

/* ---------- 核对进度 ---------- */

.verify-strip {
  display: flex;
  flex-direction: column;
  gap: 6px;
  margin: -2px 0 10px;
}

.verify-line {
  display: flex;
  align-items: center;
  gap: 6px;
  font-size: 11px;
  color: var(--text-3);
}

.verify-done b {
  color: var(--ok-text);
  font-weight: 620;
}

.verify-dot {
  width: 7px;
  height: 7px;
  border-radius: 50%;
  background: var(--accent);
  animation: verify-pulse 1.1s ease-in-out infinite;
}

.verify-bar {
  height: 3px;
  border-radius: 2px;
  background: var(--border);
  overflow: hidden;
}

.verify-bar i {
  display: block;
  height: 100%;
  width: 0;
  border-radius: 2px;
  background: var(--accent);
  transition: width 0.24s ease;
}

@keyframes verify-pulse {
  0%,
  100% {
    opacity: 1;
    transform: scale(1);
  }
  50% {
    opacity: 0.35;
    transform: scale(0.8);
  }
}

/* 行尾的核对徽标 */
.row-badge {
  flex: 0 0 auto;
  font-size: 10px;
  padding: 1px 5px;
  border-radius: 4px;
  border: 1px solid var(--border);
  color: var(--text-3);
  background: var(--fill);
  white-space: nowrap;
}

.row-badge.rb-ws {
  color: var(--ok-text);
  background: var(--ok-soft);
  border-color: var(--ok-line);
}

.row-badge.rb-skip {
  background: transparent;
  border-style: dashed;
}

.row-badge.rb-err {
  color: var(--danger-text);
  background: var(--danger-soft);
  border-color: transparent;
}

.row-badge.rb-checking {
  animation: verify-fade 1.2s ease-in-out infinite;
}

@keyframes verify-fade {
  0%,
  100% {
    opacity: 1;
  }
  50% {
    opacity: 0.45;
  }
}

/* 入库进度：和核对那条同一个长相，位置贴在按钮上方 */
.import-strip {
  display: flex;
  flex-direction: column;
  gap: 6px;
  margin-top: 12px;
}

.import-file {
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  color: var(--text-3);
}

.import-list {
  flex: 1;
  min-height: 0;
  overflow-y: auto;
  border: 1px solid var(--border);
  border-radius: 9px;
}

.list-head,
.list-row {
  display: flex;
  align-items: center;
  gap: 9px;
  padding: 0 11px;
  height: 32px;
  font-size: 12px;
  color: var(--text-2);
}

.list-head {
  position: sticky;
  top: 0;
  z-index: 1;
  /* 吸顶那行必须是实底，否则滚上来的文件名会从它后面透出来 */
  background: var(--panel-solid, var(--panel-2));
  border-bottom: 1px solid var(--border);
  font-size: 11px;
  color: var(--text-3);
}

.list-head .faint {
  margin-left: auto;
}

.list-row {
  border-bottom: 1px solid var(--line-soft);
}

.list-row:last-child {
  border-bottom: none;
}

.list-row:hover {
  background: var(--panel-2);
}

.pick {
  width: 14px;
  height: 14px;
  accent-color: var(--accent);
  cursor: pointer;
  flex: 0 0 auto;
}

.row-icon {
  flex: 0 0 auto;
  color: var(--text-3);
}

.row-name {
  flex: 1;
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  color: var(--text);
}

.row-source {
  flex: 0 0 auto;
  max-width: 130px;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  font-size: 10px;
  padding: 1px 5px;
  border-radius: 4px;
  color: var(--accent-text);
  background: var(--accent-soft);
  border: 1px solid var(--accent-line);
}

.row-warn {
  flex: 0 0 auto;
  font-size: 10px;
  padding: 1px 5px;
  border-radius: 4px;
  color: var(--warn-text);
  background: var(--warn-soft);
  border: 1px solid var(--warn-line);
}

.row-size {
  flex: 0 0 auto;
  font-size: 11px;
  color: var(--text-3);
  font-variant-numeric: tabular-nums;
}

.mode-line {
  display: flex;
  align-items: center;
  gap: 8px;
  flex-wrap: wrap;
  margin-top: 12px;
}

.mode-label {
  font-size: 11.5px;
  color: var(--text-3);
}

.mode-group {
  display: flex;
  gap: 2px;
  padding: 3px;
  border-radius: 8px;
  background: var(--fill);
  border: 1px solid var(--border);
}

.mode-btn {
  height: 24px;
  padding: 0 12px;
  border-radius: 6px;
  font-size: 12px;
  color: var(--text-2);
}

.mode-btn:disabled {
  opacity: 0.45;
  cursor: not-allowed;
}

.mode-btn.active {
  color: var(--accent-text);
  background: var(--seg-active-bg);
  box-shadow: var(--shadow-sm), inset 0 0 0 1px var(--border);
}

.mode-note {
  flex: 1 1 100%;
  font-size: 11px;
  color: var(--text-3);
}

.import-foot {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 10px;
  margin-top: 14px;
}

.import-foot .faint {
  font-size: 11px;
  color: var(--text-3);
}

.fold-actions {
  display: flex;
  gap: 8px;
}
</style>
