<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref } from "vue";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { api, IS_TAURI, toMessage } from "@/api";
import { useLibrary } from "@/composables/useLibrary";
import { useToast } from "@/composables/useToast";
import type { DroppedFile } from "@/types";
import { formatBytes } from "@/utils";
import Icon from "./Icon.vue";

/**
 * 把 VPK 从资源管理器拖进窗口来导入。
 *
 * 用 Tauri 的窗口级拖放事件（`onDragDropEvent`）而不是 HTML5 的 drop：
 * WebView2 里 HTML5 的 `dataTransfer.files` 拿不到真实磁盘路径，没法复制/移动。
 *
 * 注意 `tauri.conf.json` 必须保持 `dragDropEnabled: true`，否则事件根本不会来。
 * 页面内部的 HTML5 拖拽（把 MOD 拖到文件夹上）不受影响，那是 webview 内的行为。
 */
const toast = useToast();
const { activeLibrary, refresh } = useLibrary();

/** 正在往窗口上拖（显示遮罩） */
const dragging = ref(false);
/** 松开鼠标后解析出来的候选清单；null = 不显示弹窗 */
const candidates = ref<DroppedFile[] | null>(null);
const picked = ref<Set<string>>(new Set());
const mode = ref<"copy" | "move">("copy");
const busy = ref(false);

let unlisten: (() => void) | null = null;

async function handleDrop(paths: string[]) {
  dragging.value = false;
  if (!paths.length) return;
  if (!activeLibrary.value) {
    toast.error("还没有 MOD 库，先在首页创建一个再导入");
    return;
  }
  try {
    const found = await api.importProbe(activeLibrary.value.id, paths);
    candidates.value = found;
    picked.value = new Set(found.map((f) => f.path));
  } catch (err) {
    toast.error(toMessage(err));
  }
}

onMounted(async () => {
  if (!IS_TAURI) return;
  try {
    unlisten = await getCurrentWebview().onDragDropEvent(async (event) => {
      const payload = event.payload;
      if (payload.type === "enter" || payload.type === "over") {
        // 没库的时候别亮遮罩：拖进来也导不进去，只会白高兴一场
        dragging.value = !!activeLibrary.value;
        return;
      }
      if (payload.type === "leave") {
        dragging.value = false;
        return;
      }
      if (payload.type === "drop") {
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
});

const pickedFiles = computed(() => (candidates.value ?? []).filter((f) => picked.value.has(f.path)));
const pickedBytes = computed(() => pickedFiles.value.reduce((sum, f) => sum + f.size, 0));
const allPicked = computed(
  () => !!candidates.value?.length && candidates.value.every((f) => picked.value.has(f.path)),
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
  candidates.value = null;
  picked.value = new Set();
}

async function confirmImport() {
  const list = pickedFiles.value;
  if (!list.length || busy.value) return;
  busy.value = true;
  try {
    const report = await api.importVpks(
      activeLibrary.value?.id,
      list.map((f) => f.path),
      mode.value,
    );
    if (report.imported.length) {
      toast.success(
        `已导入 ${report.imported.length} 个 VPK${report.mode === "move" ? "（源文件已移走）" : ""}`,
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
    <div v-if="dragging" class="drop-overlay">
      <div class="drop-frame">
        <div class="drop-mark">
          <Icon name="import" :size="40" />
        </div>
        <p class="drop-title">拖入 VPK 文件完成导入</p>
        <p class="drop-sub">
          支持单个/多个 <code class="mono">.vpk</code>，也支持整个文件夹
          <span class="drop-target">→ {{ activeLibrary?.name }}</span>
        </p>
      </div>
    </div>

    <!-- 松开后的确认弹窗：勾选 + 复制/移动 -->
    <div v-if="candidates" class="import-overlay" @click.self="close">
      <div class="import-box" role="dialog" aria-modal="true" aria-label="导入 VPK">
        <header class="import-head">
          <div class="head-text">
            <h3>导入 {{ candidates.length }} 个 VPK</h3>
            <p class="faint">
              导入后放到库根目录，并标记为「本地导入」
            </p>
          </div>
          <button class="icon-close" title="关闭" @click="close"><Icon name="x" :size="14" /></button>
        </header>

        <div class="import-list">
          <label class="list-head">
            <input type="checkbox" class="pick" :checked="allPicked" @change="toggleAll" />
            <span>全选</span>
            <span class="faint">{{ pickedFiles.length }} / {{ candidates.length }}</span>
          </label>
          <label v-for="file in candidates" :key="file.path" class="list-row">
            <input
              type="checkbox"
              class="pick"
              :checked="picked.has(file.path)"
              @change="toggle(file)"
            />
            <Icon name="package" :size="14" class="row-icon" />
            <span class="row-name" :title="file.path">{{ file.fileName }}</span>
            <span v-if="file.exists" class="row-warn" title="库里已有同名文件，导入时会自动改名">
              重名
            </span>
            <span class="row-size">{{ formatBytes(file.size) }}</span>
          </label>
        </div>

        <div class="mode-line">
          <span class="mode-label">导入方式</span>
          <div class="mode-group">
            <button
              class="mode-btn"
              :class="{ active: mode === 'copy' }"
              @click="mode = 'copy'"
            >
              复制
            </button>
            <button
              class="mode-btn"
              :class="{ active: mode === 'move' }"
              @click="mode = 'move'"
            >
              移动
            </button>
          </div>
          <p class="mode-note">
            {{
              mode === "copy"
                ? "源文件保留在原处，库里放一份副本"
                : "源文件移到库里（原位置不再保留）"
            }}
          </p>
        </div>

        <footer class="import-foot">
          <span class="faint">
            已选 {{ pickedFiles.length }} 个 · {{ formatBytes(pickedBytes) }}
          </span>
          <span class="fold-actions">
            <button class="btn" :disabled="busy" @click="close">取消</button>
            <button
              class="btn btn-primary"
              :disabled="busy || !pickedFiles.length"
              @click="confirmImport"
            >
              <Icon :name="mode === 'move' ? 'import' : 'copy'" :size="14" />
              {{ busy ? "导入中…" : mode === "move" ? "移动入库" : "复制入库" }}
            </button>
          </span>
        </footer>
      </div>
    </div>
  </Teleport>
</template>

<style scoped>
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
  background: var(--overlay);
  backdrop-filter: blur(2px);
}

.import-box {
  width: min(560px, 100%);
  max-height: min(620px, 88vh);
  display: flex;
  flex-direction: column;
  padding: 16px 18px 14px;
  border-radius: 14px;
  background: var(--panel);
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
  background: var(--panel-2);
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
