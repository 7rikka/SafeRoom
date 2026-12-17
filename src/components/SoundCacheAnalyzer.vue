<script setup lang="ts">
import { computed, ref, watch } from "vue";
import { api, toMessage } from "@/api";
import Icon from "@/components/Icon.vue";
import { formatBytes } from "@/utils";
import type {
  SoundCacheAnalysis,
  SoundCacheEntry,
  SoundCacheEntryExtra,
  SoundCachePhoneme,
} from "@/types";

/**
 * 工具箱「音效缓存 · 分析」：解码目录里的 sound.cache，逐条查看格式、时长、
 * 口型音素时间轴与原始字节。条目列表分页渲染（整份缓存有一万多条），
 * 点中某条时才按需向后端取它的口型明细。
 */
const props = defineProps<{
  dir: string;
  active: boolean;
}>();

const analysis = ref<SoundCacheAnalysis | null>(null);
const busy = ref(false);
const error = ref("");

type FilterKey = "all" | "extra" | "plain" | "wav" | "mp3";
const filter = ref<FilterKey>("all");
const keyword = ref("");
const PAGE_SIZE = 100;
const page = ref(1);

const selected = ref<SoundCacheEntry | null>(null);
const detail = ref<SoundCacheEntryExtra | null>(null);
const detailBusy = ref(false);
const detailError = ref("");

let analyzeToken = 0;
let detailToken = 0;

async function runAnalyze() {
  const target = props.dir;
  const token = ++analyzeToken;
  error.value = "";
  detailToken++;
  selected.value = null;
  detail.value = null;
  detailBusy.value = false;
  detailError.value = "";
  if (!target) {
    analysis.value = null;
    busy.value = false;
    return;
  }
  busy.value = true;
  try {
    const res = await api.soundCacheAnalyze(target);
    if (token !== analyzeToken) return;
    analysis.value = res;
    keyword.value = "";
    filter.value = "all";
    page.value = 1;
  } catch (err) {
    if (token !== analyzeToken) return;
    analysis.value = null;
    error.value = toMessage(err);
  } finally {
    if (token === analyzeToken) busy.value = false;
  }
}

// 切到「分析」页或目录变化时自动解码一次（重建后切回来也会刷新）
watch(
  () => [props.dir, props.active] as const,
  ([dir, active]) => {
    if (!active) return;
    if (!dir) {
      analysis.value = null;
      error.value = "";
      busy.value = false;
      return;
    }
    void runAnalyze();
  },
  { immediate: true },
);

/* ---------- 筛选 / 分页 ---------- */

const filterOptions = computed(() => {
  const list = analysis.value?.entries ?? [];
  let extra = 0;
  let mp3 = 0;
  for (const e of list) {
    if (e.hasExtra) extra++;
    if (e.isMp3) mp3++;
  }
  return [
    { key: "all" as FilterKey, label: "全部", count: list.length },
    { key: "extra" as FilterKey, label: "带口型", count: extra },
    { key: "plain" as FilterKey, label: "无口型", count: list.length - extra },
    { key: "wav" as FilterKey, label: "WAV", count: list.length - mp3 },
    { key: "mp3" as FilterKey, label: "MP3", count: mp3 },
  ];
});

const filtered = computed(() => {
  const list = analysis.value?.entries ?? [];
  const kw = keyword.value.trim().toLowerCase();
  const f = filter.value;
  if (!kw && f === "all") return list;
  return list.filter((e) => {
    if (f === "extra" && !e.hasExtra) return false;
    if (f === "plain" && e.hasExtra) return false;
    if (f === "wav" && e.isMp3) return false;
    if (f === "mp3" && !e.isMp3) return false;
    if (kw && !e.path.toLowerCase().includes(kw)) return false;
    return true;
  });
});

const pageCount = computed(() => Math.max(1, Math.ceil(filtered.value.length / PAGE_SIZE)));
const paged = computed(() => {
  const start = (page.value - 1) * PAGE_SIZE;
  return filtered.value.slice(start, start + PAGE_SIZE);
});

watch([keyword, filter], () => {
  page.value = 1;
});

watch(pageCount, (n) => {
  if (page.value > n) page.value = n;
});

/* ---------- 条目详情 ---------- */

async function selectEntry(entry: SoundCacheEntry) {
  selected.value = entry;
  detail.value = null;
  detailError.value = "";
  const token = ++detailToken;
  if (!entry.hasExtra) {
    detailBusy.value = false;
    return;
  }
  detailBusy.value = true;
  try {
    const res = await api.soundCacheEntryExtra(props.dir, entry.index);
    if (token !== detailToken) return;
    detail.value = res;
  } catch (err) {
    if (token !== detailToken) return;
    detailError.value = toMessage(err);
  } finally {
    if (token === detailToken) detailBusy.value = false;
  }
}

const ipaText = computed(() => detail.value?.phonemes.map((p) => p.ipa).join(" ") ?? "");

const timelineSpan = computed(() => {
  const d = detail.value;
  if (!d) return 1;
  let max = 0;
  for (const p of d.phonemes) max = Math.max(max, p.end);
  for (const e of d.emphasis) max = Math.max(max, e.time);
  return max > 0 ? max : 1;
});

function segStyle(p: SoundCachePhoneme) {
  const span = timelineSpan.value;
  const left = Math.max(0, Math.min(100, (p.start / span) * 100));
  const width = Math.max(0.6, Math.min(100 - left, ((p.end - p.start) / span) * 100));
  return { left: `${left}%`, width: `${width}%` };
}

/* ---------- 格式化 ---------- */

function fmtDuration(sec: number): string {
  if (!(sec > 0)) return "—";
  if (sec < 1) return `${Math.round(sec * 1000)} ms`;
  if (sec < 60) return `${sec.toFixed(2)} s`;
  const m = Math.floor(sec / 60);
  return `${m} 分 ${(sec - m * 60).toFixed(1)} 秒`;
}

function fmtTotalDuration(sec: number): string {
  if (!(sec > 0)) return "—";
  const total = Math.round(sec);
  const h = Math.floor(total / 3600);
  const m = Math.floor((total % 3600) / 60);
  const s = total % 60;
  if (h > 0) return `${h} 小时 ${m} 分`;
  if (m > 0) return `${m} 分 ${s} 秒`;
  return `${s} 秒`;
}

function fmtSec3(sec: number): string {
  return sec.toFixed(3);
}

function fmtFlags(n: number): string {
  return `0x${n.toString(16).padStart(8, "0")}`;
}

function fmtLoop(v: number): string {
  return v < 0 ? "不循环" : `${v} 帧`;
}

function fmtDate(ms: number): string {
  const d = new Date(ms);
  if (Number.isNaN(d.getTime())) return "";
  const pad = (n: number) => String(n).padStart(2, "0");
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())} ${pad(d.getHours())}:${pad(d.getMinutes())}`;
}
</script>

<template>
  <div class="sca">
    <div class="sca-toolbar">
      <div class="sca-tool-left">
        <button class="btn btn-sm" type="button" :disabled="!dir || busy" @click="runAnalyze">
          <Icon name="search" :size="14" :class="{ spin: busy }" />
          {{ busy ? "正在解码…" : analysis ? "重新分析" : "分析 sound.cache" }}
        </button>
        <span v-if="analysis" class="sca-path mono" :title="analysis.cachePath">
          {{ analysis.cachePath }}
        </span>
        <span v-else-if="dir" class="faint">读取目录里的 sound.cache</span>
        <span v-else class="faint">先在上方选择目录</span>
      </div>
      <div v-if="analysis" class="sca-tool-right faint">
        <span>{{ formatBytes(analysis.cacheSize) }}</span>
        <span v-if="analysis.modifiedMs">修改于 {{ fmtDate(analysis.modifiedMs) }}</span>
        <span class="mono">头部 {{ analysis.header.join(" / ") }}</span>
      </div>
    </div>

    <div v-if="error" class="sca-error">
      <Icon name="alert" :size="14" />
      <span>{{ error }}</span>
    </div>

    <div v-if="!dir" class="sca-empty">
      <span class="sca-empty-mark"><Icon name="file" :size="24" /></span>
      <p>还没有选择目录</p>
      <span class="faint">在上方选一个 MOD 根目录或 sound 目录，就能解码里面的 sound.cache</span>
    </div>

    <div v-else-if="busy && !analysis" class="sca-empty">
      <span class="sca-empty-mark"><Icon name="search" :size="24" :class="{ spin: busy }" /></span>
      <p>正在解码 sound.cache…</p>
    </div>

    <template v-else-if="analysis">
      <!-- 汇总 -->
      <div class="sca-summary">
        <div class="sca-stats">
          <div class="sca-stat">
            <b>{{ analysis.entryCount }}</b>
            <span>条目总数</span>
          </div>
          <div class="sca-stat">
            <b>{{ analysis.wavCount }}</b>
            <span>WAV</span>
          </div>
          <div class="sca-stat">
            <b>{{ analysis.mp3Count }}</b>
            <span>MP3</span>
          </div>
          <div class="sca-stat">
            <b>{{ analysis.extraCount }}</b>
            <span>带口型</span>
          </div>
          <div class="sca-stat">
            <b>{{ analysis.totalPhonemes }}</b>
            <span>音素记录</span>
          </div>
          <div class="sca-stat">
            <b>{{ formatBytes(analysis.cacheSize) }}</b>
            <span>缓存大小</span>
          </div>
          <div class="sca-stat">
            <b>{{ fmtTotalDuration(analysis.totalDuration) }}</b>
            <span>PCM 总时长</span>
          </div>
        </div>
        <div class="sca-formats">
          <span v-for="f in analysis.formats" :key="f.label" class="sca-fmt">
            <b class="mono">{{ f.count }}</b>
            {{ f.label }}
          </span>
          <span v-if="analysis.otherCount" class="sca-fmt is-warn">
            <b class="mono">{{ analysis.otherCount }}</b>
            未知格式
          </span>
        </div>
      </div>

      <!-- 筛选 -->
      <div class="sca-filters">
        <div class="sca-search">
          <Icon name="search" :size="13" />
          <input v-model="keyword" type="text" placeholder="按路径筛选，如 voice / ambient / .mp3" />
          <button v-if="keyword" class="sca-clear" type="button" title="清空" @click="keyword = ''">
            <Icon name="x" :size="12" />
          </button>
        </div>
        <div class="sca-chips">
          <button
            v-for="c in filterOptions"
            :key="c.key"
            class="sca-chip"
            :class="{ on: filter === c.key }"
            type="button"
            @click="filter = c.key"
          >
            {{ c.label }}
            <span class="mono">{{ c.count }}</span>
          </button>
        </div>
        <span class="sca-count faint">筛选出 {{ filtered.length }} 条</span>
      </div>

      <!-- 列表 + 详情 -->
      <div class="sca-body">
        <div class="sca-list">
          <div class="sca-row sca-row-head">
            <span class="c-path">路径</span>
            <span class="c-fmt">格式</span>
            <span class="c-dur">时长</span>
            <span class="c-extra">口型</span>
          </div>
          <div class="sca-rows">
            <button
              v-for="e in paged"
              :key="e.index"
              class="sca-row sca-item"
              :class="{ on: selected?.index === e.index }"
              type="button"
              :title="e.path"
              @click="selectEntry(e)"
            >
              <span class="c-path mono">{{ e.path }}</span>
              <span class="c-fmt">{{ e.formatLabel }}</span>
              <span class="c-dur mono">{{ fmtDuration(e.duration) }}</span>
              <span class="c-extra">
                <template v-if="e.hasExtra">
                  <span class="sca-tag" :class="{ bad: !e.extraValid }">
                    {{ e.phonemeCount }} 音素
                  </span>
                  <span v-if="e.emphasisCount" class="sca-tag muted">
                    {{ e.emphasisCount }} 强调
                  </span>
                </template>
                <span v-else class="faint">—</span>
              </span>
            </button>
            <div v-if="!paged.length" class="sca-nolist">没有匹配的条目</div>
          </div>
          <div class="sca-pager">
            <button class="btn btn-ghost btn-sm" type="button" :disabled="page <= 1" @click="page--">
              上一页
            </button>
            <span class="mono sca-page-no">{{ page }} / {{ pageCount }}</span>
            <button
              class="btn btn-ghost btn-sm"
              type="button"
              :disabled="page >= pageCount"
              @click="page++"
            >
              下一页
            </button>
            <span class="faint sca-pager-hint">每页 {{ PAGE_SIZE }} 条</span>
          </div>
        </div>

        <aside class="sca-detail">
          <div v-if="!selected" class="sca-detail-empty">
            <span class="sca-empty-mark"><Icon name="file" :size="22" /></span>
            <p>点左侧条目查看解码详情</p>
            <span class="faint">字段、口型音素时间轴与原始字节</span>
          </div>

          <template v-else>
            <div class="sca-detail-head">
              <div class="sca-detail-path mono" :title="selected.path">{{ selected.path }}</div>
              <span class="chip mono">#{{ selected.index }}</span>
            </div>

            <dl class="sca-fields">
              <div>
                <dt>格式</dt>
                <dd>{{ selected.formatLabel }}</dd>
              </div>
              <div>
                <dt>格式标志</dt>
                <dd class="mono">{{ fmtFlags(selected.flags) }}</dd>
              </div>
              <div>
                <dt>文件大小</dt>
                <dd>{{ formatBytes(selected.fileSize) }}</dd>
              </div>
              <div>
                <dt>数据区</dt>
                <dd class="mono">
                  偏移 {{ selected.dataOffset }} · {{ formatBytes(selected.dataSize) }}
                </dd>
              </div>
              <div>
                <dt>采样帧</dt>
                <dd class="mono">{{ selected.frames }}</dd>
              </div>
              <div>
                <dt>时长</dt>
                <dd>{{ fmtDuration(selected.duration) }}</dd>
              </div>
              <div>
                <dt>循环点</dt>
                <dd>{{ fmtLoop(selected.loopStart) }}</dd>
              </div>
              <div>
                <dt>附加数据</dt>
                <dd>{{ selected.hasExtra ? `${selected.extraSize} 字节` : "无" }}</dd>
              </div>
              <template v-if="!selected.isMp3">
                <div>
                  <dt>声道 / 位深</dt>
                  <dd>{{ selected.channels }} 声道 / {{ selected.bits }}-bit</dd>
                </div>
                <div>
                  <dt>采样率</dt>
                  <dd>{{ selected.sampleRate }} Hz</dd>
                </div>
              </template>
            </dl>

            <div class="sca-extra">
              <div class="sca-extra-title">
                <Icon name="audio" :size="13" />
                口型附加数据
              </div>

              <p v-if="!selected.hasExtra" class="faint sca-extra-empty">
                该条目没有口型附加数据（WAV 里没有 VDAT 块）。
              </p>
              <p v-else-if="detailBusy && !detail" class="faint sca-extra-empty">正在解码…</p>
              <div v-else-if="detailError" class="sca-error">
                <Icon name="alert" :size="14" />
                <span>{{ detailError }}</span>
              </div>
              <template v-else-if="detail">
                <div v-if="!detail.valid" class="sca-warn">
                  <Icon name="alert" :size="13" />
                  附加数据长度与头部计数不符，已尽量解码。
                </div>
                <div class="sca-extra-badges">
                  <span class="sca-tag">{{ detail.phonemes.length }} 个音素</span>
                  <span class="sca-tag muted">{{ detail.emphasis.length }} 个强调点</span>
                  <span v-if="detail.voiceDuck" class="sca-tag muted">voice_duck</span>
                  <span class="sca-tag muted mono">{{ detail.extraSize }} B</span>
                </div>

                <template v-if="detail.phonemes.length">
                  <div class="sca-ipa mono">{{ ipaText }}</div>
                  <div class="sca-timeline" aria-hidden="true">
                    <span
                      v-for="(p, i) in detail.phonemes"
                      :key="i"
                      class="sca-seg"
                      :style="segStyle(p)"
                      :title="`${p.ipa} ${fmtSec3(p.start)}–${fmtSec3(p.end)}`"
                    />
                  </div>
                  <div class="sca-ph-list">
                    <div v-for="(p, i) in detail.phonemes" :key="i" class="sca-ph-row">
                      <span class="sca-ph-idx mono">{{ i + 1 }}</span>
                      <span class="sca-ph-ipa">{{ p.ipa }}</span>
                      <span class="sca-ph-code mono">0x{{ p.code.toString(16).padStart(4, "0") }}</span>
                      <span class="sca-ph-time mono">
                        {{ fmtSec3(p.start) }} → {{ fmtSec3(p.end) }}
                      </span>
                    </div>
                  </div>
                </template>
                <p v-else class="faint sca-extra-empty">没有音素记录（空口型块）。</p>

                <template v-if="detail.emphasis.length">
                  <div class="sca-sub-title">强调点</div>
                  <div class="sca-ph-list">
                    <div v-for="(em, i) in detail.emphasis" :key="i" class="sca-ph-row">
                      <span class="sca-ph-idx mono">{{ i + 1 }}</span>
                      <span class="sca-ph-ipa">{{ fmtSec3(em.time) }} s</span>
                      <span class="sca-ph-code mono">权重 {{ em.weight }}</span>
                    </div>
                  </div>
                </template>

                <details class="sca-raw">
                  <summary>原始字节（{{ detail.extraSize }} B）</summary>
                  <code class="mono">{{ detail.extraHex }}</code>
                </details>
              </template>
            </div>
          </template>
        </aside>
      </div>
    </template>
  </div>
</template>

<style scoped>
.sca {
  flex: 1 1 auto;
  min-height: 0;
  display: flex;
  flex-direction: column;
}

.spin {
  animation: sca-spin 0.9s linear infinite;
}

@keyframes sca-spin {
  to {
    transform: rotate(360deg);
  }
}

.sca-toolbar {
  flex: 0 0 auto;
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 10px;
  flex-wrap: wrap;
  margin-bottom: 10px;
}

.sca-tool-left {
  display: flex;
  align-items: center;
  gap: 9px;
  flex-wrap: wrap;
  min-width: 0;
  font-size: 11px;
}

.sca-tool-left .btn {
  flex: 0 0 auto;
}

.sca-path {
  min-width: 0;
  max-width: 520px;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  font-size: 10.5px;
  color: var(--text-3);
}

.sca-tool-right {
  display: flex;
  align-items: center;
  gap: 10px;
  flex-wrap: wrap;
  font-size: 10.5px;
}

.sca-error {
  display: flex;
  align-items: flex-start;
  gap: 7px;
  margin-bottom: 10px;
  padding: 9px 11px;
  border: 1px solid color-mix(in srgb, var(--danger) 35%, transparent);
  border-radius: 9px;
  background: var(--danger-soft);
  color: var(--danger);
  font-size: 11.5px;
  line-height: 1.6;
}

.sca-empty {
  flex: 1 1 auto;
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  gap: 6px;
  min-height: 220px;
  text-align: center;
  font-size: 12px;
  color: var(--text-2);
}

.sca-empty-mark {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  width: 46px;
  height: 46px;
  margin-bottom: 4px;
  border-radius: 14px;
  border: 1px dashed var(--border);
  background: var(--panel-2);
  color: var(--text-3);
}

.sca-empty .faint {
  font-size: 11px;
}

/* ---------- 汇总 ---------- */

.sca-summary {
  flex: 0 0 auto;
  margin-bottom: 10px;
  padding: 10px 12px;
  border: 1px solid var(--border);
  border-radius: 10px;
  background: var(--panel-2);
}

.sca-stats {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(92px, 1fr));
  gap: 7px;
  margin-bottom: 8px;
}

.sca-stat {
  display: flex;
  flex-direction: column;
  gap: 2px;
  padding: 6px 8px;
  border: 1px solid var(--border);
  border-radius: 8px;
  background: var(--panel);
}

.sca-stat b {
  font-size: 13px;
  font-weight: 600;
  color: var(--text);
}

.sca-stat span {
  font-size: 10.5px;
  color: var(--text-3);
}

.sca-formats {
  display: flex;
  flex-wrap: wrap;
  gap: 5px 6px;
}

.sca-fmt {
  display: inline-flex;
  align-items: baseline;
  gap: 4px;
  padding: 3px 8px;
  border: 1px solid var(--border);
  border-radius: 6px;
  background: var(--panel);
  font-size: 10.5px;
  color: var(--text-3);
}

.sca-fmt b {
  font-weight: 600;
  color: var(--text-2);
}

.sca-fmt.is-warn {
  border-color: color-mix(in srgb, var(--danger) 35%, transparent);
  color: var(--danger);
}

/* ---------- 筛选 ---------- */

.sca-filters {
  flex: 0 0 auto;
  display: flex;
  align-items: center;
  gap: 8px;
  flex-wrap: wrap;
  margin-bottom: 10px;
}

.sca-search {
  display: flex;
  align-items: center;
  gap: 6px;
  flex: 1 1 220px;
  max-width: 340px;
  height: 30px;
  padding: 0 9px;
  border: 1px solid var(--border);
  border-radius: 8px;
  background: var(--input-bg);
  color: var(--text-3);
}

.sca-search input {
  flex: 1 1 auto;
  min-width: 0;
  border: none;
  outline: none;
  background: transparent;
  color: var(--text);
  font-size: 11px;
}

.sca-clear {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  padding: 2px;
  border: none;
  border-radius: 4px;
  background: transparent;
  color: var(--text-3);
  cursor: pointer;
}

.sca-clear:hover {
  color: var(--text);
  background: var(--panel-2);
}

.sca-chips {
  display: flex;
  align-items: center;
  gap: 5px;
  flex-wrap: wrap;
}

.sca-chip {
  display: inline-flex;
  align-items: baseline;
  gap: 4px;
  padding: 4px 9px;
  border: 1px solid var(--border);
  border-radius: 999px;
  background: var(--panel-2);
  color: var(--text-2);
  font-size: 11px;
  cursor: pointer;
  transition: border-color 0.16s, background 0.16s, color 0.16s;
}

.sca-chip span {
  font-size: 10px;
  color: var(--text-3);
}

.sca-chip:hover {
  border-color: var(--accent-line, var(--border));
  color: var(--text);
}

.sca-chip.on {
  border-color: color-mix(in srgb, var(--accent) 45%, transparent);
  background: var(--accent-soft);
  color: var(--accent-text);
}

.sca-chip.on span {
  color: var(--accent-text);
}

.sca-count {
  margin-left: auto;
  font-size: 10.5px;
}

/* ---------- 列表 + 详情 ---------- */

.sca-body {
  flex: 1 1 auto;
  min-height: 0;
  display: grid;
  grid-template-columns: minmax(0, 1fr) 320px;
  gap: 12px;
}

@media (max-width: 1080px) {
  .sca-body {
    grid-template-columns: minmax(0, 1fr);
  }
  .sca-detail {
    max-height: 360px;
  }
}

.sca-list {
  display: flex;
  flex-direction: column;
  min-width: 0;
  min-height: 0;
  border: 1px solid var(--border);
  border-radius: 10px;
  background: var(--panel-2);
  overflow: hidden;
}

.sca-row {
  display: grid;
  grid-template-columns: minmax(0, 1fr) 176px 72px 122px;
  align-items: center;
  gap: 8px;
  padding: 0 10px;
  min-height: 30px;
  font-size: 11px;
}

.sca-row-head {
  flex: 0 0 auto;
  border-bottom: 1px solid var(--border);
  background: var(--panel);
  color: var(--text-3);
  font-size: 10.5px;
  font-weight: 600;
}

.sca-rows {
  flex: 1 1 auto;
  min-height: 0;
  overflow-y: auto;
}

.sca-item {
  width: 100%;
  border: none;
  border-bottom: 1px solid color-mix(in srgb, var(--border) 55%, transparent);
  background: transparent;
  color: var(--text-2);
  text-align: left;
  cursor: pointer;
  transition: background 0.12s;
}

.sca-item:hover {
  background: color-mix(in srgb, var(--panel) 70%, transparent);
}

.sca-item.on {
  background: var(--accent-soft);
}

.sca-item.on .c-path {
  color: var(--accent-text);
}

.c-path {
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  font-size: 10.5px;
  color: var(--text-2);
}

.c-fmt {
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  font-size: 10.5px;
  color: var(--text-3);
}

.c-dur {
  font-size: 10.5px;
  color: var(--text-3);
  text-align: right;
}

.c-extra {
  display: flex;
  align-items: center;
  gap: 4px;
  min-width: 0;
  flex-wrap: wrap;
}

.sca-tag {
  display: inline-flex;
  align-items: center;
  padding: 1px 6px;
  border: 1px solid color-mix(in srgb, var(--accent) 35%, transparent);
  border-radius: 5px;
  background: var(--accent-soft);
  color: var(--accent-text);
  font-size: 10px;
  white-space: nowrap;
}

.sca-tag.muted {
  border-color: var(--border);
  background: var(--panel);
  color: var(--text-3);
}

.sca-tag.bad {
  border-color: color-mix(in srgb, var(--danger) 35%, transparent);
  background: var(--danger-soft);
  color: var(--danger);
}

.sca-nolist {
  padding: 26px 12px;
  text-align: center;
  font-size: 11.5px;
  color: var(--text-3);
}

.sca-pager {
  flex: 0 0 auto;
  display: flex;
  align-items: center;
  justify-content: center;
  gap: 8px;
  padding: 6px 10px;
  border-top: 1px solid var(--border);
  background: var(--panel);
}

.sca-page-no {
  min-width: 64px;
  text-align: center;
  font-size: 10.5px;
  color: var(--text-2);
}

.sca-pager-hint {
  font-size: 10px;
}

/* ---------- 详情 ---------- */

.sca-detail {
  min-width: 0;
  min-height: 0;
  overflow-y: auto;
  padding: 11px 12px;
  border: 1px solid var(--border);
  border-radius: 10px;
  background: var(--panel-2);
}

.sca-detail-empty {
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  gap: 5px;
  min-height: 180px;
  text-align: center;
  font-size: 11.5px;
  color: var(--text-2);
}

.sca-detail-empty .faint {
  font-size: 10.5px;
}

.sca-detail-head {
  display: flex;
  align-items: flex-start;
  justify-content: space-between;
  gap: 8px;
  margin-bottom: 9px;
}

.sca-detail-path {
  min-width: 0;
  font-size: 10.5px;
  line-height: 1.5;
  color: var(--text);
  word-break: break-all;
}

.sca-fields {
  margin: 0 0 10px;
  padding: 8px 10px;
  border: 1px solid var(--border);
  border-radius: 8px;
  background: var(--panel);
  display: grid;
  gap: 5px;
}

.sca-fields > div {
  display: flex;
  align-items: baseline;
  gap: 8px;
  font-size: 11px;
}

.sca-fields dt {
  flex: 0 0 74px;
  color: var(--text-3);
}

.sca-fields dd {
  margin: 0;
  min-width: 0;
  color: var(--text-2);
  word-break: break-all;
}

.sca-extra {
  padding-top: 9px;
  border-top: 1px dashed var(--border);
}

.sca-extra-title {
  display: flex;
  align-items: center;
  gap: 6px;
  margin-bottom: 7px;
  font-size: 11.5px;
  font-weight: 600;
  color: var(--text-2);
}

.sca-extra-empty {
  font-size: 11px;
  line-height: 1.6;
}

.sca-warn {
  display: flex;
  align-items: flex-start;
  gap: 6px;
  margin-bottom: 7px;
  padding: 6px 8px;
  border: 1px solid color-mix(in srgb, var(--warn, #d39b28) 40%, transparent);
  border-radius: 7px;
  background: var(--warn-soft, var(--panel));
  color: var(--text-2);
  font-size: 10.5px;
  line-height: 1.5;
}

.sca-extra-badges {
  display: flex;
  flex-wrap: wrap;
  gap: 4px 5px;
  margin-bottom: 8px;
}

.sca-ipa {
  margin-bottom: 7px;
  padding: 6px 8px;
  border: 1px solid var(--border);
  border-radius: 7px;
  background: var(--panel);
  font-size: 11px;
  line-height: 1.7;
  color: var(--text);
  word-break: break-word;
}

.sca-timeline {
  position: relative;
  height: 14px;
  margin-bottom: 8px;
  border-radius: 5px;
  border: 1px solid var(--border);
  background: var(--panel);
  overflow: hidden;
}

.sca-seg {
  position: absolute;
  top: 2px;
  bottom: 2px;
  border-radius: 2px;
  background: color-mix(in srgb, var(--accent) 55%, transparent);
}

.sca-seg:nth-child(even) {
  background: color-mix(in srgb, var(--accent) 28%, transparent);
}

.sca-ph-list {
  max-height: 190px;
  overflow-y: auto;
  margin-bottom: 8px;
  border: 1px solid var(--border);
  border-radius: 7px;
  background: var(--panel);
}

.sca-ph-row {
  display: flex;
  align-items: center;
  gap: 7px;
  padding: 3px 8px;
  border-bottom: 1px solid color-mix(in srgb, var(--border) 45%, transparent);
  font-size: 10.5px;
}

.sca-ph-row:last-child {
  border-bottom: none;
}

.sca-ph-idx {
  flex: 0 0 22px;
  color: var(--text-3);
}

.sca-ph-ipa {
  flex: 0 0 34px;
  font-size: 12px;
  color: var(--text);
}

.sca-ph-code {
  flex: 0 0 auto;
  color: var(--text-3);
}

.sca-ph-time {
  margin-left: auto;
  color: var(--text-2);
  white-space: nowrap;
}

.sca-sub-title {
  margin: 4px 0 6px;
  font-size: 11px;
  font-weight: 600;
  color: var(--text-2);
}

.sca-raw {
  margin-top: 6px;
  font-size: 10.5px;
  color: var(--text-3);
}

.sca-raw summary {
  cursor: pointer;
  user-select: none;
  padding: 3px 0;
}

.sca-raw code {
  display: block;
  margin-top: 5px;
  padding: 7px 8px;
  max-height: 140px;
  overflow-y: auto;
  border: 1px solid var(--border);
  border-radius: 7px;
  background: var(--panel);
  font-size: 10px;
  line-height: 1.6;
  color: var(--text-2);
  word-break: break-all;
  white-space: normal;
}
</style>
