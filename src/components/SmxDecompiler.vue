<script setup lang="ts">
import { computed, ref, watch } from "vue";
import { api, IS_TAURI, pickDirectory, pickFile, toMessage } from "@/api";
import Icon from "@/components/Icon.vue";
import SlideThumb from "@/components/SlideThumb.vue";
import { useToast } from "@/composables/useToast";
import { formatBytes } from "@/utils";
import type { SmxAnalysis, SmxMethod, SmxSource } from "@/types";

/**
 * 工具箱「SMX 反编译」：
 * 只读解析 SourceMod 插件二进制，给出容器/调试元数据、SourcePawn IL 反汇编与近似 .sp 伪源码。
 * 支持本地 .smx、VPK 内 .smx，以及扫描目录批量选择。
 */
const props = defineProps<{
  preset?: SmxSource | null;
}>();
const emit = defineEmits<{ consumed: [] }>();

const toast = useToast();

type View = "overview" | "full" | "pseudo" | "disasm" | "strings" | "sections";
const VIEWS: { key: View; label: string }[] = [
  { key: "overview", label: "概览" },
  { key: "full", label: "完整 SP" },
  { key: "pseudo", label: "伪源码" },
  { key: "disasm", label: "反汇编" },
  { key: "strings", label: "字符串" },
  { key: "sections", label: "段表" },
];
const view = ref<View>("overview");

const busy = ref(false);
const fileInput = ref<HTMLInputElement | null>(null);
const dragOver = ref(false);
const error = ref("");
const analysis = ref<SmxAnalysis | null>(null);
const source = ref<SmxSource | null>(null);
const batch = ref<string[]>([]);
const selectedMethod = ref<number>(-1);
const methodQuery = ref("");
const pubOnly = ref(false);
const codeQuery = ref("");
const stringQuery = ref("");

const selected = computed<SmxMethod | null>(() => {
  const a = analysis.value;
  if (!a) return null;
  return a.methods[selectedMethod.value] ?? null;
});

const filteredMethods = computed(() => {
  const a = analysis.value;
  if (!a) return [];
  const q = methodQuery.value.trim().toLowerCase();
  return a.methods.filter((m) => {
    if (pubOnly.value && !m.isPublic) return false;
    if (!q) return true;
    return m.name.toLowerCase().includes(q) || (m.publicName ?? "").toLowerCase().includes(q);
  });
});

const filteredStrings = computed(() => {
  const a = analysis.value;
  if (!a) return [];
  const q = stringQuery.value.trim().toLowerCase();
  const list = q ? a.strings.filter((s) => s.value.toLowerCase().includes(q)) : a.strings;
  return list.slice(0, 1500);
});

const activeCode = computed(() => {
  const a = analysis.value;
  if (!a) return "";
  // 「完整 SP」始终展示整份插件的反编译伪源码，不受左侧选中函数影响
  if (view.value === "full") return a.pseudoSource;
  if (view.value === "disasm") return selected.value?.disassembly || a.fullDisassembly;
  return selected.value?.pseudoCode || a.pseudoSource;
});

function escapeHtml(s: string): string {
  return s.replace(/[&<>"]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" })[c] || c);
}

const highlightedCode = computed(() => {
  const text = escapeHtml(activeCode.value);
  const q = codeQuery.value.trim();
  if (!q) return text;
  const needle = escapeHtml(q);
  return text.replace(new RegExp(needle.replace(/[.*+?^${}()|[\]\\]/g, "\\$&"), "gi"), (m) => `<mark>${m}</mark>`);
});

async function openSource(src: SmxSource) {
  busy.value = true;
  error.value = "";
  source.value = src;
  try {
    const res = await api.smxAnalyze(src);
    analysis.value = res;
    selectedMethod.value = res.methods.findIndex((m) => m.isPublic);
    if (selectedMethod.value < 0) selectedMethod.value = 0;
    view.value = "overview";
  } catch (e) {
    analysis.value = null;
    error.value = toMessage(e);
  } finally {
    busy.value = false;
  }
}

async function pickSmxFile() {
  if (!IS_TAURI) {
    fileInput.value?.click();
    return;
  }
  const p = await pickFile("选择 SMX 插件", [{ name: "SourceMod 插件", extensions: ["smx"] }]);
  if (p) await openSource({ kind: "file", path: p });
}

async function onFileInput(e: Event) {
  const f = (e.target as HTMLInputElement).files?.[0];
  if (!f) return;
  const path = (f as File & { path?: string }).path || f.name;
  await openSource({ kind: "file", path });
  (e.target as HTMLInputElement).value = "";
}

async function scanDir() {
  const dir = await pickDirectory("扫描包含 .smx 的目录");
  if (!dir) return;
  busy.value = true;
  error.value = "";
  try {
    const list = await api.smxScanDir(dir);
    batch.value = list;
    if (list.length === 0) {
      toast.info("这个目录下没有找到 .smx 文件");
    } else if (list.length === 1) {
      await openSource({ kind: "file", path: list[0] });
    } else {
      toast.info(`找到 ${list.length} 个 .smx，选择后开始解析`);
    }
  } catch (e) {
    error.value = toMessage(e);
  } finally {
    busy.value = false;
  }
}

async function onDrop(e: DragEvent) {
  dragOver.value = false;
  const f = e.dataTransfer?.files?.[0];
  if (!f) return;
  const path = (f as File & { path?: string }).path || f.name;
  await openSource({ kind: "file", path });
}

async function exportSp() {
  const a = analysis.value;
  const src = source.value;
  if (!a || !src) return;
  let target = "";
  if (src.kind === "file" && src.path) {
    target = src.path.replace(/\.smx$/i, "") + ".decompiled.sp";
  } else {
    const dir = await pickDirectory("选择 .sp 导出目录");
    if (!dir) return;
    const stem = (src.entry || a.fileName).split("/").pop()?.replace(/\.smx$/i, "") || "plugin";
    target = `${dir.replace(/[\\/]+$/, "")}/${stem}.decompiled.sp`;
  }
  try {
    const out = await api.smxExport(src, target);
    const name = out.split(/[\\/]/).pop() || out;
    const dir = out.slice(0, out.length - name.length).replace(/[\\/]+$/, "");
    toast.success(`已导出 ${name}\n${dir}`);
  } catch (e) {
    toast.error(toMessage(e));
  }
}

async function copyCode() {
  try {
    await navigator.clipboard.writeText(activeCode.value);
    toast.success("已复制到剪贴板");
  } catch {
    toast.error("复制失败");
  }
}

function selectMethod(m: SmxMethod) {
  selectedMethod.value = analysis.value?.methods.findIndex((x) => x.start === m.start) ?? -1;
  if (view.value === "overview") view.value = "pseudo";
}

watch(
  () => props.preset,
  (p) => {
    if (!p) return;
    void openSource(p);
    emit("consumed");
  },
  { immediate: true },
);

// 调试直开：`?tab=smx&smx=D://xxx.smx`，与 `?tab=vpk&vpk=` 同一套约定
const querySmx = new URLSearchParams(window.location.search).get("smx");
if (querySmx) void openSource({ kind: "file", path: querySmx });
</script>

<template>
  <div class="smx-tool" @dragover.prevent="dragOver = true" @dragleave.prevent="dragOver = false" @drop.prevent="onDrop">
    <input ref="fileInput" type="file" accept=".smx" style="display:none" @change="onFileInput" />
    <div class="smx-head">
      <div>
        <h2>SMX 反编译</h2>
        <p class="faint">只读解析 SourceMod 插件二进制，还原近似 SourcePawn 源码与字节码反汇编</p>
      </div>
      <div class="smx-actions">
        <button class="btn btn-sm" :disabled="busy" @click="pickSmxFile">
          <Icon name="file" :size="14" /> 选择 .smx
        </button>
        <button class="btn btn-sm" :disabled="busy" @click="scanDir">
          <Icon name="folder" :size="14" /> 扫描目录
        </button>
        <button class="btn btn-sm btn-primary" :disabled="!analysis || busy" @click="exportSp">
          <Icon name="download" :size="14" /> 导出 .sp
        </button>
      </div>
    </div>

    <div v-if="error" class="smx-error">
      <Icon name="alert" :size="15" /> {{ error }}
    </div>

    <!-- 空状态 / 拖放区 -->
    <div v-if="!analysis" class="smx-empty" :class="{ 'is-over': dragOver }">
      <Icon name="code" :size="34" />
      <div class="smx-empty-title">{{ busy ? "正在解析…" : "把 .smx 文件拖到这里，或点上方选择" }}</div>
      <p class="faint">支持本地文件、VPK 内条目与目录批量扫描；全程离线，不上传文件</p>
      <div v-if="batch.length" class="smx-batch">
        <div class="smx-batch-title">扫描到 {{ batch.length }} 个插件：</div>
        <button v-for="p in batch" :key="p" class="smx-batch-item" @click="openSource({ kind: 'file', path: p })">
          {{ p.split(/[\\/]/).pop() }}
          <span class="faint">{{ p }}</span>
        </button>
      </div>
    </div>

    <template v-else>
      <!-- 解析器状态条 -->
      <div class="smx-meta-bar card">
        <div class="smx-meta-name">
          <Icon name="package" :size="15" />
          <strong>{{ analysis.fileName }}</strong>
          <span class="faint">{{ formatBytes(analysis.size) }}</span>
        </div>
        <div class="smx-meta-tags">
          <span class="chip">{{ analysis.header.versionLabel }}</span>
          <span class="chip">字节码 v{{ analysis.header.codeVersion }}</span>
          <span v-if="analysis.header.compression" class="chip">zlib 压缩</span>
          <span v-if="analysis.header.hasRtti" class="chip">RTTI</span>
          <span class="chip">{{ analysis.stats.methods }} 函数</span>
          <span class="chip">{{ analysis.stats.instructions }} 指令</span>
        </div>
      </div>

      <!-- 视图页签 -->
      <div class="seg smx-seg">
        <SlideThumb />
        <button
          v-for="v in VIEWS"
          :key="v.key"
          class="seg-btn"
          :class="{ active: view === v.key }"
          @click="view = v.key"
        >
          {{ v.label }}
        </button>
      </div>

      <div class="smx-body">
        <!-- 左侧函数列表（伪源码 / 反汇编时显示） -->
        <aside v-if="view === 'pseudo' || view === 'disasm'" class="smx-side card">
          <div class="smx-side-head">
            <input v-model="methodQuery" class="input smx-search" placeholder="筛选函数…" />
            <label class="smx-check"><input v-model="pubOnly" type="checkbox" /> 仅 public</label>
          </div>
          <div class="smx-methods">
            <button
              v-for="m in filteredMethods"
              :key="m.start"
              class="smx-method"
              :class="{ active: selected?.start === m.start }"
              @click="selectMethod(m)"
            >
              <span class="smx-method-name">{{ m.name }}</span>
              <span v-if="m.isPublic" class="smx-pub">public</span>
              <span class="faint smx-method-addr">0x{{ m.start.toString(16).padStart(4, "0") }}</span>
            </button>
          </div>
        </aside>

        <!-- 右侧内容 -->
        <section class="smx-main card">
          <!-- 概览 -->
          <div v-if="view === 'overview'" class="smx-overview">
            <div v-if="analysis.pluginInfo.length" class="smx-info-grid">
              <div v-for="[k, v] in analysis.pluginInfo" :key="k" class="smx-info-item">
                <span class="faint">{{ k }}</span>
                <strong>{{ v }}</strong>
              </div>
            </div>

            <div class="smx-cols">
              <div>
                <h3>容器信息</h3>
                <dl class="smx-kv">
                  <div><dt>容器版本</dt><dd>{{ analysis.header.versionLabel }}</dd></div>
                  <div><dt>字节码版本</dt><dd>v{{ analysis.header.codeVersion }} · features 0x{{ analysis.header.codeFeatures.toString(16) }}</dd></div>
                  <div><dt>cell 宽度</dt><dd>{{ analysis.header.cellSize }} 字节</dd></div>
                  <div><dt>镜像 / 磁盘</dt><dd>{{ formatBytes(analysis.header.imageSize) }} / {{ formatBytes(analysis.header.diskSize) }}</dd></div>
                  <div><dt>段数</dt><dd>{{ analysis.stats.sections }}</dd></div>
                  <div><dt>源码行映射</dt><dd>{{ analysis.stats.sourceLines }} 条</dd></div>
                </dl>
              </div>
              <div>
                <h3>统计</h3>
                <dl class="smx-kv">
                  <div><dt>函数</dt><dd>{{ analysis.stats.methods }}</dd></div>
                  <div><dt>public</dt><dd>{{ analysis.stats.publics }}</dd></div>
                  <div><dt>natives</dt><dd>{{ analysis.stats.natives }}</dd></div>
                  <div><dt>pubvars</dt><dd>{{ analysis.stats.pubvars }}</dd></div>
                  <div><dt>字符串</dt><dd>{{ analysis.stats.strings }}</dd></div>
                </dl>
              </div>
            </div>

            <div v-if="analysis.sourceFiles.length" class="smx-block">
              <h3>源文件</h3>
              <div class="smx-pills"><span v-for="(f, i) in analysis.sourceFiles" :key="i" class="chip">{{ f }}</span></div>
            </div>

            <div class="smx-block">
              <h3>依赖 natives（{{ analysis.natives.length }}）</h3>
              <div class="smx-pills"><span v-for="(n, i) in analysis.natives" :key="i" class="chip">{{ n }}</span></div>
            </div>

            <div v-if="analysis.globals.length" class="smx-block">
              <h3>全局变量（{{ analysis.globals.length }}）</h3>
              <div class="smx-pills">
                <span v-for="(g, i) in analysis.globals" :key="i" class="chip">{{ g.name }} <span class="faint">@{{ g.address }}</span></span>
              </div>
            </div>

            <div class="smx-tip">
              <Icon name="info" :size="14" />
              切到「完整 SP」查看整份插件的反编译代码，或「伪源码」「反汇编」按函数查看；SMX 是有损编译产物，无调试信息时变量与行号无法完全恢复。
            </div>
          </div>

          <!-- 完整 SP 代码 / 单函数伪源码 / 反汇编 -->
          <div v-else-if="view === 'full' || view === 'pseudo' || view === 'disasm'" class="smx-code-wrap">
            <div class="smx-code-head">
              <span class="smx-code-title">
                {{ view === "full"
                  ? `${analysis.fileName} · 完整 SP 代码（${analysis.methods.length} 个函数）`
                  : (selected ? `${selected.name} · 0x${selected.start.toString(16)}` : "整份插件") }}
              </span>
              <div class="smx-code-tools">
                <input v-model="codeQuery" class="input smx-search" placeholder="在代码里查找…" />
                <button class="btn btn-sm" @click="copyCode"><Icon name="copy" :size="13" /> 复制</button>
              </div>
            </div>
            <div v-if="view !== 'full' && selected && selected.notes.length" class="smx-notes">
              <span v-for="(n, i) in selected.notes" :key="i" class="chip">{{ n }}</span>
            </div>
            <pre class="smx-code" v-html="highlightedCode"></pre>
          </div>

          <!-- 字符串 -->
          <div v-else-if="view === 'strings'" class="smx-list-wrap">
            <div class="smx-code-head">
              <span class="smx-code-title">.data 字符串（{{ filteredStrings.length }}{{ analysis.strings.length > 1500 ? " / " + analysis.strings.length : "" }}）</span>
              <input v-model="stringQuery" class="input smx-search" placeholder="筛选字符串…" />
            </div>
            <div class="smx-list">
              <div v-for="(s, i) in filteredStrings" :key="i" class="smx-row">
                <code class="smx-row-addr">0x{{ s.address.toString(16) }}</code>
                <span class="smx-row-val">{{ s.value }}</span>
              </div>
            </div>
          </div>

          <!-- 段表 -->
          <div v-else class="smx-list-wrap">
            <div class="smx-code-head"><span class="smx-code-title">段表（{{ analysis.sections.length }}）</span></div>
            <div class="smx-list">
              <div v-for="s in analysis.sections" :key="s.name" class="smx-row">
                <code class="smx-row-addr">{{ s.name }}</code>
                <span class="faint">offset {{ s.dataOffset }} · {{ formatBytes(s.size) }}</span>
              </div>
            </div>
          </div>
        </section>
      </div>
    </template>
  </div>
</template>

<style scoped>
.smx-tool { display: flex; flex-direction: column; gap: 12px; height: 100%; min-height: 0; }
.smx-head { display: flex; align-items: flex-start; justify-content: space-between; gap: 16px; }
.smx-head h2 { margin: 0 0 4px; font-size: 16px; font-weight: 600; }
.smx-head p { margin: 0; font-size: 12px; }
.smx-actions { display: flex; gap: 8px; flex-shrink: 0; }
.smx-actions .btn { display: inline-flex; align-items: center; gap: 6px; }
.smx-error { display: flex; align-items: center; gap: 8px; padding: 10px 12px; border-radius: 8px; background: var(--accent-soft); color: var(--accent-text); font-size: 12px; }
.smx-empty { flex: 1; min-height: 260px; display: flex; flex-direction: column; align-items: center; justify-content: center; gap: 10px; border: 1.5px dashed var(--border-strong); border-radius: 12px; color: var(--text-2); background: var(--panel); text-align: center; }
.smx-empty.is-over { border-color: var(--accent); background: var(--accent-soft); }
.smx-empty-title { font-size: 14px; font-weight: 500; color: var(--text); }
.smx-empty p { margin: 0; font-size: 12px; }
.smx-batch { width: min(560px, 90%); max-height: 220px; overflow: auto; margin-top: 8px; text-align: left; border-top: 1px solid var(--border); padding-top: 10px; }
.smx-batch-title { font-size: 12px; color: var(--text-2); margin-bottom: 6px; }
.smx-batch-item { display: flex; flex-direction: column; width: 100%; padding: 6px 8px; border: 0; border-radius: 6px; background: transparent; color: var(--text); cursor: pointer; font-size: 12px; text-align: left; }
.smx-batch-item:hover { background: var(--panel-2); }
.smx-batch-item span { font-size: 11px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
.smx-meta-bar { display: flex; align-items: center; justify-content: space-between; gap: 12px; padding: 10px 14px; flex-wrap: wrap; }
.smx-meta-name { display: flex; align-items: center; gap: 8px; font-size: 13px; }
.smx-meta-tags { display: flex; gap: 6px; flex-wrap: wrap; }
.chip { display: inline-flex; align-items: center; padding: 2px 8px; border-radius: 5px; background: var(--panel-2); border: 1px solid var(--border); font-size: 11px; color: var(--text-2); }
/* 与工具箱 .seg / .seg-btn 一致的滑动分段控件（ToolboxView 的 scoped 样式不会透进子组件） */
.smx-seg {
  display: flex;
  flex: 0 0 auto;
  align-self: flex-start;
  gap: 3px;
  padding: 3px;
  border-radius: 8px;
  background: var(--fill);
  border: 1px solid var(--border);
  position: relative;
  --slide-thumb-radius: 6px;
}
.smx-seg .seg-btn {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  gap: 4px;
  flex: 0 0 auto;
  height: 26px;
  padding: 0 10px;
  border: 0;
  border-radius: 6px;
  background: transparent;
  color: var(--text-3);
  font-size: 11.5px;
  white-space: nowrap;
  position: relative;
  z-index: 1;
  cursor: pointer;
}
.smx-seg .seg-btn:hover:not(.active) { color: var(--text); background: var(--hover); }
.smx-seg .seg-btn.active { color: var(--accent-text); }
.smx-body { flex: 1; min-height: 0; display: flex; gap: 12px; }
.smx-side { width: 250px; flex-shrink: 0; display: flex; flex-direction: column; min-height: 0; overflow: hidden; }
.smx-side-head { padding: 10px; border-bottom: 1px solid var(--border); display: flex; flex-direction: column; gap: 6px; }
.smx-search { width: 100%; font-size: 12px; padding: 5px 8px; }
.smx-check { display: flex; align-items: center; gap: 5px; font-size: 11px; color: var(--text-2); cursor: pointer; }
.smx-methods { flex: 1; overflow: auto; padding: 6px; }
.smx-method { display: flex; align-items: center; gap: 6px; width: 100%; padding: 6px 8px; border: 0; border-radius: 6px; background: transparent; color: var(--text); cursor: pointer; font-size: 12px; text-align: left; }
.smx-method:hover { background: var(--panel-2); }
.smx-method.active { background: var(--accent-soft); color: var(--accent-text); }
.smx-method-name { flex: 1; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
.smx-pub { font-size: 10px; padding: 0 4px; border-radius: 3px; background: var(--accent-soft); color: var(--accent-text); }
.smx-method-addr { font-size: 10px; font-family: var(--font-mono, monospace); }
.smx-main { flex: 1; min-width: 0; min-height: 0; overflow: auto; }
.smx-overview { padding: 16px; display: flex; flex-direction: column; gap: 16px; }
.smx-info-grid { display: grid; grid-template-columns: repeat(auto-fit, minmax(180px, 1fr)); gap: 10px; }
.smx-info-item { display: flex; flex-direction: column; gap: 3px; padding: 10px 12px; border: 1px solid var(--border); border-radius: 8px; background: var(--panel-2); font-size: 12px; }
.smx-info-item strong { font-size: 13px; }
.smx-cols { display: grid; grid-template-columns: 1fr 1fr; gap: 20px; }
.smx-overview h3 { margin: 0 0 8px; font-size: 13px; font-weight: 600; }
.smx-kv { margin: 0; display: flex; flex-direction: column; gap: 6px; font-size: 12px; }
.smx-kv > div { display: flex; gap: 12px; }
.smx-kv dt { width: 100px; flex-shrink: 0; color: var(--text-3); }
.smx-kv dd { margin: 0; color: var(--text); }
.smx-block h3 { margin-bottom: 8px; }
.smx-pills { display: flex; gap: 6px; flex-wrap: wrap; max-height: 160px; overflow: auto; }
.smx-tip { display: flex; align-items: center; gap: 8px; padding: 8px 10px; border-radius: 8px; background: var(--panel-2); font-size: 12px; color: var(--text-2); }
.smx-code-wrap, .smx-list-wrap { display: flex; flex-direction: column; height: 100%; min-height: 0; }
.smx-code-head { display: flex; align-items: center; justify-content: space-between; gap: 12px; padding: 10px 14px; border-bottom: 1px solid var(--border); flex-shrink: 0; }
.smx-code-title { font-size: 12px; font-weight: 500; }
.smx-code-tools { display: flex; align-items: center; gap: 8px; }
.smx-code-tools .btn { display: inline-flex; align-items: center; gap: 5px; }
.smx-notes { display: flex; gap: 6px; flex-wrap: wrap; padding: 8px 14px; border-bottom: 1px solid var(--border); }
.smx-code { flex: 1; margin: 0; padding: 12px 14px; overflow: auto; font-family: var(--font-mono, ui-monospace, Consolas, monospace); font-size: 12px; line-height: 1.55; color: var(--text); background: var(--panel-2); white-space: pre; tab-size: 4; }
.smx-code :deep(mark) { background: #ffe800; color: #1a1400; border-radius: 2px; box-shadow: 0 0 6px rgba(255, 232, 0, 0.75); }
.smx-list { flex: 1; overflow: auto; padding: 8px 14px; }
.smx-row { display: flex; gap: 14px; padding: 5px 0; border-bottom: 1px solid var(--line-soft); font-size: 12px; }
.smx-row-addr { width: 96px; flex-shrink: 0; color: var(--text-3); font-size: 11px; }
.smx-row-val { word-break: break-all; }
</style>
