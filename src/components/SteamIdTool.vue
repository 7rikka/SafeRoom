<script setup lang="ts">
import { computed, ref } from "vue";
import { api, toMessage } from "@/api";
import Icon from "@/components/Icon.vue";
import { useToast } from "@/composables/useToast";
import { parseSteamId } from "@/steamid";
import { copyText } from "@/utils";

/**
 * SteamID 转换：粘一种，输出全部。
 *
 * 换算本身是纯本地的（见 `@/steamid`），所以每敲一个字符就实时算，不用点按钮。
 * 唯一算不了的是自定义主页后缀（`/id/xxx`）——那要联网问 Steam 才能对上号，
 * 这里直接说清楚并给出下一步，而不是假装算不出来。
 */
const toast = useToast();
const input = ref("");

const result = computed(() => parseSteamId(input.value));

interface Row {
  key: string;
  label: string;
  value: string;
  /** 主页链接才给「打开」 */
  url?: boolean;
}

const rows = computed<Row[]>(() => {
  const id = result.value.id;
  if (!id) return [];
  return [
    { key: "id64", label: "SteamID64", value: id.id64 },
    { key: "legacy", label: "旧版 SteamID", value: id.legacy },
    { key: "legacy0", label: "旧版（宇宙位 0）", value: id.legacy0 },
    { key: "steam3", label: "Steam3", value: id.steam3 },
    { key: "account", label: "账户 ID / 好友代码", value: id.accountId },
    { key: "profile", label: "个人主页", value: id.profileUrl, url: true },
    { key: "workshop", label: "L4D2 工坊作品", value: id.workshopUrl, url: true },
  ];
});

const SAMPLES = [
  { label: "SteamID64", value: "76561197960287930" },
  { label: "旧版", value: "STEAM_1:0:11101" },
  { label: "主页链接", value: "https://steamcommunity.com/profiles/76561197960287930/" },
];

function useSample(value: string) {
  input.value = value;
}

async function copy(row: Row) {
  const ok = await copyText(row.value);
  if (ok) toast.success(`已复制${row.label}`);
  else toast.error("复制失败，可以手动选中那串字符");
}

async function open(url: string) {
  try {
    await api.openUrl(url);
  } catch (err) {
    toast.error(toMessage(err));
  }
}
</script>

<template>
  <div class="card panel sid">
    <div class="panel-head">
      <h2>SteamID 转换</h2>
      <span class="chip">本地换算 · 不联网</span>
    </div>

    <div class="field">
      <label class="label" for="sid-input">任意一种都能认</label>
      <input
        id="sid-input"
        v-model="input"
        class="sid-input"
        type="text"
        spellcheck="false"
        autocomplete="off"
        placeholder="SteamID64 / STEAM_1:0:11101 / [U:1:22202] / 好友代码 / 主页链接"
      />
      <p class="hint">
        支持 SteamID64（7656…）、旧版 <code>STEAM_X:Y:Z</code>、Steam3
        <code>[U:1:…]</code>、纯好友代码、<code>steamcommunity.com/profiles/…</code>
        链接和 <code>steam://url/SteamIDPage/…</code> 深链。
      </p>
    </div>

    <!-- 认出来是什么格式 -->
    <p v-if="result.ok && result.id" class="sid-from">
      识别为：<strong>{{ result.id.from }}</strong>
    </p>

    <!-- 认不出来 -->
    <div v-else-if="input.trim()" class="sid-bad">
      <p class="bad-line">
        <Icon name="alert" :size="13" />
        {{ result.error }}
      </p>
      <p v-if="result.hint" class="hint">{{ result.hint }}</p>
    </div>

    <!-- 结果 -->
    <div v-if="rows.length" class="sid-rows">
      <div v-for="row in rows" :key="row.key" class="sid-row">
        <span class="k">{{ row.label }}</span>
        <code class="v">{{ row.value }}</code>
        <span class="acts">
          <button
            v-if="row.url"
            class="mini-btn"
            title="在浏览器里打开"
            @click="open(row.value)"
          >
            <Icon name="external" :size="13" />
          </button>
          <button class="mini-btn" :title="`复制${row.label}`" @click="copy(row)">
            <Icon name="copy" :size="13" />
          </button>
        </span>
      </div>
    </div>

    <!-- 空态：给几个示例，省得用户不知道该粘什么 -->
    <div v-else-if="!input.trim()" class="sid-empty">
      <p class="hint">试试这些：</p>
      <div class="samples">
        <button
          v-for="s in SAMPLES"
          :key="s.label"
          class="sample"
          @click="useSample(s.value)"
        >
          <span class="sample-label">{{ s.label }}</span>
          <code>{{ s.value }}</code>
        </button>
      </div>
    </div>
  </div>
</template>

<style scoped>
/*
 * `.panel` / `.panel-head` / `.field` 这几个是 ToolboxView 里的 scoped 类，
 * 作用不到子组件的内部（scoped 只给本组件模板加属性），所以这里自己写一份。
 */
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

.field {
  margin-bottom: 12px;
}

.label {
  display: block;
  margin-bottom: 5px;
  font-size: 11px;
  letter-spacing: 0.3px;
  color: var(--text-3);
}

.hint {
  margin-top: 5px;
  font-size: 10.5px;
  line-height: 1.75;
  color: var(--text-3);
}

.hint code {
  font-family: var(--mono);
  color: var(--text-2);
}

.sid {
  max-width: 780px;
}

.sid-input {
  width: 100%;
  padding: 9px 11px;
  border-radius: 8px;
  border: 1px solid var(--border);
  background: var(--input-bg);
  color: var(--text);
  font-family: var(--mono);
  font-size: 12.5px;
  outline: none;
}

.sid-input:focus {
  border-color: var(--accent);
  box-shadow: 0 0 0 3px var(--accent-ring);
}

.sid-from {
  margin-bottom: 10px;
  font-size: 11px;
  color: var(--text-3);
}

.sid-from strong {
  font-weight: 600;
  color: var(--text-2);
}

.sid-bad {
  margin-bottom: 10px;
  padding: 9px 11px;
  border-radius: 8px;
  border: 1px solid var(--danger-line);
  background: var(--danger-soft);
}

.bad-line {
  display: flex;
  align-items: center;
  gap: 6px;
  font-size: 11.5px;
  color: var(--danger-text);
}

.sid-bad .hint {
  margin-top: 4px;
  color: var(--text-2);
}

.sid-rows {
  display: flex;
  flex-direction: column;
  gap: 6px;
}

.sid-row {
  display: grid;
  grid-template-columns: 132px minmax(0, 1fr) auto;
  align-items: center;
  gap: 10px;
  padding: 7px 9px;
  border-radius: 8px;
  border: 1px solid var(--border);
  background: var(--panel-2);
}

.sid-row .k {
  font-size: 11px;
  color: var(--text-3);
}

.sid-row .v {
  min-width: 0;
  font-family: var(--mono);
  font-size: 12px;
  color: var(--text);
  overflow-wrap: anywhere;
}

.sid-row .acts {
  display: flex;
  gap: 4px;
}

.mini-btn {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  width: 24px;
  height: 24px;
  border-radius: 6px;
  border: 1px solid var(--border);
  background: var(--panel);
  color: var(--text-3);
  cursor: pointer;
}

.mini-btn:hover {
  color: var(--text);
  border-color: var(--border-strong);
}

.sid-empty .samples {
  display: flex;
  flex-wrap: wrap;
  gap: 8px;
  margin-top: 6px;
}

.sample {
  display: flex;
  flex-direction: column;
  gap: 2px;
  padding: 7px 10px;
  border-radius: 8px;
  border: 1px dashed var(--border-strong);
  background: transparent;
  text-align: left;
  cursor: pointer;
}

.sample:hover {
  border-style: solid;
  background: var(--panel-2);
}

.sample-label {
  font-size: 10px;
  color: var(--text-3);
}

.sample code {
  font-family: var(--mono);
  font-size: 11.5px;
  color: var(--text-2);
}

@media (max-width: 720px) {
  .sid-row {
    grid-template-columns: 110px minmax(0, 1fr) auto;
  }
}
</style>
