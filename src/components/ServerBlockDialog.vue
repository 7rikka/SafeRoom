<script setup lang="ts">
import { computed, ref } from "vue";
import Icon from "@/components/Icon.vue";
import ToggleSwitch from "@/components/ToggleSwitch.vue";
import type { ServerBlockRule } from "@/types";

const props = withDefaults(defineProps<{ rules: ServerBlockRule[]; busy?: boolean }>(), {
  busy: false,
});

const emit = defineEmits<{
  (e: "close"): void;
  (e: "save", rules: ServerBlockRule[]): void;
}>();

/** 编辑的是副本：点「保存」才提交，直接关掉等于放弃 */
// 黑名单已独立成 settings.serverBlacklist，这里只编辑三类规则；
// 老配置若还残留 kind="black" 的条目，直接过滤掉不显示（读盘时已迁移）
const baseline = props.rules.filter((r) => r.kind !== "black").map((r) => ({ ...r }));
const draft = ref<ServerBlockRule[]>(baseline.map((r) => ({ ...r })));
const dirty = computed(() => JSON.stringify(draft.value) !== JSON.stringify(baseline));

const KINDS = [
  { key: "addr" as const, label: "地址", hint: "1.2.3.4 挡这个 IP 的所有端口；写全 1.2.3.4:27015 只挡这一台" },
  { key: "name" as const, label: "服务器名", hint: "名称里包含这段文字就挡（不分大小写）" },
  { key: "map" as const, label: "地图", hint: "地图名包含这段文字就挡，例如 c8m" },
];

function placeholder(kind: string): string {
  if (kind === "name") return "例如：满级 / 刷分";
  if (kind === "map") return "例如：c8m";
  return "1.2.3.4 或 1.2.3.4:27015";
}

function addRule() {
  draft.value.push({
    // 用时间戳 + 序号，纯前端生成：保存时后端只按 (类型, 值) 去重
    id: `blk-${Date.now().toString(36)}-${draft.value.length + 1}`,
    kind: "addr",
    value: "",
    enabled: true,
  });
}

function removeRule(rule: ServerBlockRule) {
  draft.value = draft.value.filter((r) => r.id !== rule.id);
}

/** 空值规则后端会丢掉，这里提前提示，省得「点了保存但列表没变」 */
const emptyCount = computed(() => draft.value.filter((r) => !r.value.trim()).length);

function submit() {
  emit("save", draft.value.filter((r) => r.value.trim()));
}
</script>

<template>
  <Teleport to="body">
    <div class="overlay" @click.self="emit('close')">
      <div class="dialog fade-up" role="dialog" aria-modal="true" aria-label="服务器屏蔽列表">
        <header class="head">
          <div class="head-title">
            <Icon name="shield" :size="16" />
            <strong>屏蔽列表</strong>
            <span class="sub">{{ draft.filter((r) => r.enabled).length }} 条生效</span>
          </div>
          <button class="icon-btn" title="关闭" @click="emit('close')">
            <Icon name="x" :size="16" />
          </button>
        </header>

        <div class="body">
          <p class="tip">
            命中的服务器不会出现在「全部」列表里：规则挡掉的归「已屏蔽」，手动拉黑的归「黑名单」。
            收藏夹里已经有的照样能进。规则不分大小写，按「包含」算，空值会被忽略。
          </p>

          <div v-if="!draft.length" class="empty">
            <Icon name="shield" :size="22" />
            <p>还没有屏蔽规则</p>
            <span class="faint">
              这里只按名字或地图挡一类；拉黑单台不占规则，在服务器列表里点禁止图标即可
            </span>
          </div>

          <div v-else class="rules">
            <div v-for="rule in draft" :key="rule.id" class="rule" :class="{ off: !rule.enabled }">
              <select v-model="rule.kind" class="input kind">
                <option v-for="k in KINDS" :key="k.key" :value="k.key">{{ k.label }}</option>
              </select>
              <input
                v-model="rule.value"
                class="input mono"
                :placeholder="placeholder(rule.kind)"
                spellcheck="false"
              />
              <ToggleSwitch v-model="rule.enabled" />
              <button class="icon-btn danger" title="删除这条规则" @click="removeRule(rule)">
                <Icon name="trash" :size="14" />
              </button>
            </div>
          </div>

          <ul class="legend">
            <li v-for="k in KINDS" :key="k.key">
              <b>{{ k.label }}</b>
              <span>{{ k.hint }}</span>
            </li>
          </ul>
        </div>

        <footer class="foot">
          <button class="btn btn-ghost btn-sm" @click="addRule">
            <Icon name="plus" :size="13" /> 添加规则
          </button>
          <span v-if="emptyCount" class="faint">有 {{ emptyCount }} 条没填内容，保存时会跳过</span>
          <div class="foot-right">
            <button class="btn btn-ghost btn-sm" @click="emit('close')">取消</button>
            <button class="btn btn-primary btn-sm" :disabled="busy || !dirty" @click="submit">
              {{ busy ? "保存中…" : "保存" }}
            </button>
          </div>
        </footer>
      </div>
    </div>
  </Teleport>
</template>

<style scoped>
.overlay {
  position: fixed;
  inset: 0;
  z-index: 80;
  display: flex;
  align-items: center;
  justify-content: center;
  padding: 28px;
  background: var(--overlay);
  backdrop-filter: blur(2px);
}

.dialog {
  display: flex;
  flex-direction: column;
  width: min(680px, 100%);
  max-height: min(620px, 100%);
  border-radius: 16px;
  background: var(--panel);
  border: 1px solid var(--border-strong);
  box-shadow: var(--shadow-lg);
  overflow: hidden;
}

.head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  padding: 13px 16px;
  border-bottom: 1px solid var(--border);
}

.head-title {
  display: flex;
  align-items: center;
  gap: 8px;
  color: var(--text);
}

.head-title strong {
  font-size: 13.5px;
}

.head-title .sub {
  font-size: 11px;
  color: var(--text-3);
}

.body {
  flex: 1 1 auto;
  min-height: 0;
  overflow-y: auto;
  padding: 14px 16px;
}

.tip {
  margin: 0 0 12px;
  font-size: 11.5px;
  line-height: 1.7;
  color: var(--text-3);
}

.rules {
  display: flex;
  flex-direction: column;
  gap: 8px;
}

.rule {
  display: grid;
  grid-template-columns: 96px minmax(0, 1fr) auto auto;
  align-items: center;
  gap: 8px;
  padding: 7px 9px;
  border: 1px solid var(--border);
  border-radius: 9px;
  background: var(--fill);
}

.rule.off {
  opacity: 0.55;
}

.rule .input {
  height: 30px;
  font-size: 11.5px;
}

.kind {
  width: 96px;
}

.legend {
  margin: 14px 0 0;
  padding: 10px 12px;
  list-style: none;
  display: flex;
  flex-direction: column;
  gap: 5px;
  border-radius: 9px;
  background: var(--fill);
  border: 1px solid var(--border);
}

.legend li {
  display: flex;
  gap: 8px;
  font-size: 11px;
  color: var(--text-3);
}

.legend b {
  flex: 0 0 52px;
  color: var(--text-2);
  font-weight: 600;
}

.empty {
  display: flex;
  flex-direction: column;
  align-items: center;
  gap: 6px;
  padding: 30px 16px;
  color: var(--text-3);
  text-align: center;
}

.empty p {
  margin: 0;
  font-size: 12.5px;
  color: var(--text-2);
}

.foot {
  display: flex;
  align-items: center;
  gap: 10px;
  padding: 11px 16px;
  border-top: 1px solid var(--border);
}

.foot-right {
  margin-left: auto;
  display: flex;
  gap: 8px;
}

.icon-btn.danger {
  color: var(--text-3);
}

.icon-btn.danger:hover {
  color: var(--danger-text);
  background: var(--danger-soft);
}
</style>
