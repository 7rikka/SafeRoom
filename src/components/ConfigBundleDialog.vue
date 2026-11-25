<script setup lang="ts">
import { computed, onMounted, ref, watch } from "vue";
import { api, pickFile, toMessage } from "@/api";
import Icon from "@/components/Icon.vue";
import { useFavorites } from "@/composables/useFavorites";
import { useToast } from "@/composables/useToast";
import type { ConfigBundleFile } from "@/types";

const props = defineProps<{ mode: "export" | "import" }>();
const emit = defineEmits<{ (e: "close"): void; (e: "done"): void }>();

const toast = useToast();
const favorites = useFavorites();

type Tab = "export" | "import";
const tab = ref<Tab>(props.mode);

/** 两个页签各自的选择状态：切来切去不该把勾选清掉 */
const pickedExport = ref<Set<string>>(new Set());
const pickedImport = ref<Set<string>>(new Set());

const files = ref<ConfigBundleFile[]>([]);
const loadingList = ref(true);
const busy = ref(false);
const error = ref("");

/** 导入侧：选中的 zip 与里面认得的条目 */
const zipPath = ref("");
const zipEntries = ref<ConfigBundleFile[]>([]);
const zipOthers = ref<string[]>([]);

const exported = ref<{ path: string; count: number; bytes: number } | null>(null);
const imported = ref<{ count: number; backup: number; settings: boolean } | null>(null);

function human(bytes: number): string {
  if (!bytes) return "0 B";
  const units = ["B", "KB", "MB", "GB"];
  let value = bytes;
  let unit = 0;
  while (value >= 1024 && unit < units.length - 1) {
    value /= 1024;
    unit += 1;
  }
  return unit === 0 ? `${Math.round(value)} B` : `${value.toFixed(1)} ${units[unit]}`;
}

const exportable = computed(() => files.value.filter((f) => f.exists));

const canExport = computed(
  () => !busy.value && exportable.value.some((f) => pickedExport.value.has(f.name)),
);

const canImport = computed(
  () => !busy.value && zipEntries.value.some((f) => pickedImport.value.has(f.name)),
);

async function loadList() {
  loadingList.value = true;
  error.value = "";
  try {
    const list = await api.configBundleList();
    files.value = list;
    // 默认全勾上：多数人就是「全都带走」
    pickedExport.value = new Set(list.filter((f) => f.exists).map((f) => f.name));
  } catch (err) {
    error.value = toMessage(err);
  } finally {
    loadingList.value = false;
  }
}

onMounted(loadList);

// 从「导入」进来时不去碰导出列表也行，但切页签要有数据，直接一并读了
watch(tab, (next) => {
  error.value = "";
  if (next === "export" && !files.value.length) loadList();
});

function toggle(set: Set<string>, name: string) {
  const next = new Set(set);
  next.has(name) ? next.delete(name) : next.add(name);
  return next;
}

function toggleExport(name: string) {
  pickedExport.value = toggle(pickedExport.value, name);
}

function toggleImport(name: string) {
  pickedImport.value = toggle(pickedImport.value, name);
}

function allPickedExport() {
  return exportable.value.length > 0 && exportable.value.every((f) => pickedExport.value.has(f.name));
}

function allPickedImport() {
  return zipEntries.value.length > 0 && zipEntries.value.every((f) => pickedImport.value.has(f.name));
}

function toggleAllExport() {
  pickedExport.value = allPickedExport()
    ? new Set()
    : new Set(exportable.value.map((f) => f.name));
}

function toggleAllImport() {
  pickedImport.value = allPickedImport() ? new Set() : new Set(zipEntries.value.map((f) => f.name));
}

async function doExport() {
  if (!canExport.value) return;
  busy.value = true;
  error.value = "";
  exported.value = null;
  try {
    const { save } = await import("@tauri-apps/plugin-dialog");
    const dest = await save({
      title: "导出配置备份",
      defaultPath: "saferoom-config.zip",
      filters: [{ name: "ZIP 压缩包", extensions: ["zip"] }],
    });
    if (!dest) return;

    const report = await api.configBundleExport([...pickedExport.value], dest);
    exported.value = { path: report.path, count: report.count, bytes: report.bytes };
    toast.success(`已导出 ${report.count} 项配置`);
    emit("done");
  } catch (err) {
    error.value = toMessage(err);
    toast.error(toMessage(err));
  } finally {
    busy.value = false;
  }
}

async function chooseZip() {
  error.value = "";
  imported.value = null;
  try {
    const path = await pickFile("选择配置备份包", [
      { name: "ZIP 压缩包", extensions: ["zip"] },
    ]);
    if (!path) return;
    const report = await api.configBundleInspect(path);
    zipPath.value = path;
    zipEntries.value = report.entries;
    zipOthers.value = report.others;
    pickedImport.value = new Set(report.entries.map((f) => f.name));
    if (!report.entries.length) error.value = "这个压缩包里没有认识的配置文件";
  } catch (err) {
    error.value = toMessage(err);
  }
}

async function doImport() {
  if (!canImport.value) return;
  busy.value = true;
  error.value = "";
  try {
    const report = await api.configBundleImport(zipPath.value, [...pickedImport.value]);
    // 设置那份额外把内存里的配置也换掉，不然界面还是旧主题、旧库
    const withSettings = report.restored.includes("settings.json");
    if (withSettings) await api.settingsReload();
    // 收藏同理：后端重读了磁盘，前端这份全局单例也得强制拉一遍
    if (report.restored.includes("favorites.json")) await favorites.load(true);
    imported.value = {
      count: report.restored.length,
      backup: report.backup.length,
      settings: withSettings,
    };
    toast.success(`已导入 ${report.restored.length} 项配置`);
    emit("done");
  } catch (err) {
    error.value = toMessage(err);
    toast.error(toMessage(err));
  } finally {
    busy.value = false;
  }
}

function close() {
  if (busy.value) return;
  emit("close");
}

function onKey(e: KeyboardEvent) {
  if (e.key === "Escape") {
    e.preventDefault();
    close();
  }
}
</script>

<template>
  <Teleport to="body">
    <div class="overlay" @click.self="close" @keydown="onKey">
      <div class="dialog bundle" role="dialog" aria-modal="true" aria-label="配置备份与恢复">
        <header class="head">
          <div class="head-text">
            <span class="eyebrow">配置备份</span>
            <h2>把配置打成包，或者从包里恢复</h2>
          </div>
          <button class="icon-btn" :disabled="busy" title="关闭 (Esc)" @click="close">
            <Icon name="x" :size="15" />
          </button>
        </header>

        <div class="tabs">
          <button class="tab" :class="{ on: tab === 'export' }" @click="tab = 'export'">
            <Icon name="package" :size="13" />
            导出
          </button>
          <button class="tab" :class="{ on: tab === 'import' }" @click="tab = 'import'">
            <Icon name="import" :size="13" />
            导入
          </button>
        </div>

        <div class="body">
          <!-- 导出 -->
          <template v-if="tab === 'export'">
            <p class="hint">勾选要带走的内容，会打成一个 zip（默认名 saferoom-config.zip），换机器时导回去就行。</p>

            <div v-if="loadingList" class="empty">正在读取配置目录…</div>
            <template v-else>
              <div class="list-head">
                <label class="all">
                  <input
                    type="checkbox"
                    class="pick-box"
                    :checked="allPickedExport()"
                    :indeterminate.prop="!allPickedExport() && pickedExport.size > 0"
                    @change="toggleAllExport"
                  />
                  全选
                </label>
                <span class="faint small">共 {{ exportable.length }} 项可导出</span>
              </div>

              <div class="rows">
                <label
                  v-for="file in files"
                  :key="file.name"
                  class="row"
                  :class="{ off: !file.exists, on: pickedExport.has(file.name) }"
                >
                  <input
                    type="checkbox"
                    class="pick-box"
                    :disabled="!file.exists"
                    :checked="pickedExport.has(file.name)"
                    @change="toggleExport(file.name)"
                  />
                  <span class="row-main">
                    <span class="row-title">
                      {{ file.title }}
                      <code class="mono row-file">{{ file.name }}</code>
                    </span>
                    <span class="row-note">{{ file.note }}</span>
                  </span>
                  <span class="row-size mono">{{ file.exists ? human(file.size) : "暂无" }}</span>
                </label>
              </div>

              <p v-if="exported" class="result ok">
                <Icon name="check" :size="14" />
                <span class="ellipsis" :title="exported.path">
                  已导出 {{ exported.count }} 项（{{ human(exported.bytes) }}）：{{ exported.path }}
                </span>
              </p>
            </template>
          </template>

          <!-- 导入 -->
          <template v-else>
            <p class="hint">
              选一个 zip 备份包，勾选要恢复的内容。导入会覆盖本机同名文件，旧文件会先备份成
              <code class="mono">.bak</code>。
            </p>

            <div class="picker">
              <Icon name="file" :size="15" />
              <span class="mono ellipsis" :title="zipPath">{{ zipPath || "还没有选择备份包" }}</span>
              <button class="btn btn-sm" :disabled="busy" @click="chooseZip">
                {{ zipPath ? "换一个…" : "选择 zip…" }}
              </button>
            </div>

            <template v-if="zipEntries.length">
              <div class="list-head">
                <label class="all">
                  <input
                    type="checkbox"
                    class="pick-box"
                    :checked="allPickedImport()"
                    :indeterminate.prop="!allPickedImport() && pickedImport.size > 0"
                    @change="toggleAllImport"
                  />
                  全选
                </label>
                <span class="faint small">包里 {{ zipEntries.length }} 项可恢复</span>
              </div>

              <div class="rows">
                <label
                  v-for="file in zipEntries"
                  :key="file.name"
                  class="row"
                  :class="{ on: pickedImport.has(file.name) }"
                >
                  <input
                    type="checkbox"
                    class="pick-box"
                    :checked="pickedImport.has(file.name)"
                    @change="toggleImport(file.name)"
                  />
                  <span class="row-main">
                    <span class="row-title">
                      {{ file.title }}
                      <code class="mono row-file">{{ file.name }}</code>
                    </span>
                    <span class="row-note">{{ file.note }}</span>
                  </span>
                  <span class="row-size mono">{{ human(file.size) }}</span>
                </label>
              </div>

              <p v-if="zipOthers.length" class="faint small others">
                另有 {{ zipOthers.length }} 个不认识的条目会被忽略：{{ zipOthers.join("、") }}
              </p>
            </template>

            <p v-if="imported" class="result ok">
              <Icon name="check" :size="14" />
              <span>
                已恢复 {{ imported.count }} 项<span v-if="imported.backup">，覆盖前留了
                  {{ imported.backup }} 份 .bak</span
                ><span v-if="imported.settings">，设置已重新载入</span>。
                <template v-if="!imported.settings">重启程序后全部生效。</template>
              </span>
            </p>
          </template>

          <p v-if="error" class="result bad">
            <Icon name="alert" :size="14" />
            <span>{{ error }}</span>
          </p>
        </div>

        <footer class="foot">
          <span class="faint small">
            {{ tab === "export" ? "只打包配置文件，不含 MOD 本体" : "导入只认上面列出的这几份文件" }}
          </span>
          <div class="foot-actions">
            <button class="btn" :disabled="busy" @click="close">关闭</button>
            <button
              v-if="tab === 'export'"
              class="btn btn-primary"
              :disabled="!canExport"
              @click="doExport"
            >
              <Icon name="package" :size="14" />
              {{ busy ? "打包中…" : "导出 zip" }}
            </button>
            <button
              v-else
              class="btn btn-primary"
              :disabled="!canImport"
              @click="doImport"
            >
              <Icon name="import" :size="14" />
              {{ busy ? "恢复中…" : "导入选中项" }}
            </button>
          </div>
        </footer>
      </div>
    </div>
  </Teleport>
</template>

<style scoped>
/* 弹窗底座（.overlay / .dialog 在各弹窗里各写一份，全局没有） */
.overlay {
  position: fixed;
  inset: 0;
  z-index: 70;
  display: grid;
  place-items: center;
  background: var(--overlay);
  backdrop-filter: blur(3px);
  animation: fade-in 0.16s ease both;
}

@keyframes fade-in {
  from {
    opacity: 0;
  }
}

.dialog {
  border-radius: 14px;
  background: var(--drawer-bg);
  border: 1px solid var(--border-strong);
  box-shadow: var(--shadow-lg);
  overflow: hidden;
}

.dialog.bundle {
  width: min(620px, 94vw);
  display: flex;
  flex-direction: column;
  max-height: min(86vh, 720px);
}

.head {
  display: flex;
  align-items: flex-start;
  justify-content: space-between;
  gap: 14px;
  padding: 16px 18px 0;
}

.icon-btn {
  width: 28px;
  height: 28px;
  border-radius: 7px;
  display: grid;
  place-items: center;
  color: var(--text-3);
  transition:
    background 0.15s,
    color 0.15s;
}

.icon-btn:hover:not(:disabled) {
  background: var(--hover);
  color: var(--text);
}

.icon-btn:disabled {
  opacity: 0.4;
  cursor: default;
}

.small {
  font-size: 11.5px;
}

.ellipsis {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.head-text {
  display: flex;
  flex-direction: column;
  gap: 3px;
  min-width: 0;
}

.eyebrow {
  font-size: 11px;
  letter-spacing: 0.08em;
  text-transform: uppercase;
  color: var(--text-3);
}

.head h2 {
  margin: 0;
  font-size: 15px;
  font-weight: 650;
}

/* 页签：这颗药丸只是「当前在看哪一半」，别画成第二个按钮组 */
.tabs {
  display: flex;
  gap: 4px;
  margin: 14px 18px 0;
  padding: 3px;
  border-radius: 9px;
  background: var(--fill);
  align-self: flex-start;
}

.tab {
  display: inline-flex;
  align-items: center;
  gap: 5px;
  height: 26px;
  padding: 0 12px;
  border-radius: 7px;
  font-size: 12px;
  color: var(--text-2);
  cursor: pointer;
}

.tab:hover {
  color: var(--text);
}

.tab.on {
  background: var(--panel);
  color: var(--text);
  box-shadow: var(--shadow-sm);
}

.body {
  flex: 1;
  min-height: 0;
  overflow-y: auto;
  padding: 12px 18px 4px;
  display: flex;
  flex-direction: column;
  gap: 10px;
}

.hint {
  margin: 0;
  font-size: 12px;
  line-height: 1.6;
  color: var(--text-3);
}

.empty {
  padding: 26px 0;
  text-align: center;
  font-size: 12px;
  color: var(--text-3);
}

.list-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 10px;
  padding-bottom: 4px;
  border-bottom: 1px solid var(--line-soft);
}

.all {
  display: inline-flex;
  align-items: center;
  gap: 7px;
  font-size: 12px;
  color: var(--text-2);
  cursor: pointer;
}

.pick-box {
  width: 14px;
  height: 14px;
  accent-color: var(--accent);
  cursor: pointer;
  flex: 0 0 auto;
}

.rows {
  display: flex;
  flex-direction: column;
}

.row {
  display: flex;
  align-items: flex-start;
  gap: 10px;
  padding: 9px 8px;
  margin: 0 -8px;
  border-radius: 8px;
  border-bottom: 1px dashed var(--line-soft);
  cursor: pointer;
}

.row:last-child {
  border-bottom: none;
}

.row:hover {
  background: var(--fill);
}

.row.off {
  cursor: default;
  opacity: 0.55;
}

.row.off:hover {
  background: transparent;
}

.row .pick-box {
  margin-top: 2px;
}

.row-main {
  flex: 1;
  min-width: 0;
  display: flex;
  flex-direction: column;
  gap: 3px;
}

.row-title {
  display: flex;
  align-items: baseline;
  gap: 7px;
  font-size: 12.5px;
  color: var(--text);
}

.row-file {
  font-size: 11px;
  color: var(--text-3);
}

.row-note {
  font-size: 11.5px;
  line-height: 1.55;
  color: var(--text-3);
}

.row-size {
  flex: 0 0 auto;
  font-size: 11px;
  color: var(--text-3);
  padding-top: 2px;
}

.picker {
  display: flex;
  align-items: center;
  gap: 9px;
  padding: 8px 10px;
  border: 1px solid var(--border);
  border-radius: 9px;
  background: var(--fill);
  color: var(--text-2);
  font-size: 12px;
}

.picker .mono {
  flex: 1;
  min-width: 0;
}

.others {
  margin: 0;
  line-height: 1.6;
}

.result {
  display: flex;
  align-items: flex-start;
  gap: 7px;
  margin: 0;
  padding: 8px 10px;
  border-radius: 8px;
  font-size: 11.5px;
  line-height: 1.55;
}

.result.ok {
  background: var(--ok-soft);
  border: 1px solid var(--ok-line);
  color: var(--ok-text);
}

.result.bad {
  background: var(--danger-soft);
  border: 1px solid var(--danger-line);
  color: var(--danger-text);
}

.result .ellipsis {
  min-width: 0;
}

.foot {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  padding: 12px 18px 14px;
  border-top: 1px solid var(--line-soft);
}

.foot-actions {
  display: flex;
  gap: 8px;
}
</style>
