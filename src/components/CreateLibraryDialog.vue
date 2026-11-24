<script setup lang="ts">
import { computed, nextTick, onMounted, onUnmounted, ref } from "vue";
import { pickDirectory, toMessage } from "@/api";
import Icon from "@/components/Icon.vue";
import { useLibrary } from "@/composables/useLibrary";

const emit = defineEmits<{ (e: "close"): void; (e: "created", id: string): void }>();

const { createLibrary } = useLibrary();

const name = ref("");
const path = ref("");
const error = ref<string | null>(null);
const saving = ref(false);
const pathInput = ref<HTMLInputElement | null>(null);

const canSubmit = computed(() => path.value.trim().length > 0 && !saving.value);

/** 路径最后一段作为默认库名 */
const suggested = computed(() => {
  const raw = path.value.trim().replace(/[\\/]+$/, "");
  if (!raw) return "";
  return raw.split(/[\\/]/).pop() ?? "";
});

async function browse() {
  try {
    const picked = await pickDirectory("选择 MOD 库目录");
    if (picked) {
      path.value = picked;
      if (!name.value.trim()) name.value = picked.split(/[\\/]/).pop() ?? "";
    }
  } catch (err) {
    error.value = toMessage(err);
  }
}

async function submit() {
  if (!canSubmit.value) return;
  error.value = null;
  saving.value = true;
  try {
    const payload = await createLibrary(name.value.trim() || suggested.value, path.value.trim());
    const created = payload.libraries.find((l) => l.id === payload.activeId);
    emit("created", created?.id ?? payload.activeId ?? "");
    emit("close");
  } catch (err) {
    error.value = toMessage(err);
  } finally {
    saving.value = false;
  }
}

function onKey(event: KeyboardEvent) {
  if (event.key === "Escape") emit("close");
}

onMounted(() => {
  window.addEventListener("keydown", onKey);
  void nextTick(() => pathInput.value?.focus());
});

onUnmounted(() => {
  window.removeEventListener("keydown", onKey);
});
</script>

<template>
  <Teleport to="body">
    <div class="overlay" @click.self="emit('close')">
      <div class="dialog fade-up" role="dialog" aria-modal="true" aria-label="新建 MOD 库">
        <header class="head">
          <div class="head-text">
            <span class="eyebrow">新建 MOD 库</span>
            <h2>指定一个目录来存放 MOD</h2>
          </div>
          <button class="icon-btn" title="关闭 (Esc)" @click="emit('close')">
            <Icon name="x" :size="15" />
          </button>
        </header>

        <div class="body">
          <label class="field">
            <span class="label">目录路径</span>
            <div class="row">
              <input
                ref="pathInput"
                v-model="path"
                class="input mono"
                type="text"
                placeholder="例如 E:\L4D2-MODS"
                spellcheck="false"
              />
              <button class="btn btn-sm" type="button" @click="browse">
                <Icon name="folder" :size="14" /> 浏览…
              </button>
            </div>
            <span class="hint">目录不存在会自动创建；已有的目录也可以直接指向</span>
          </label>

          <label class="field">
            <span class="label">库名称</span>
            <input
              v-model="name"
              class="input"
              type="text"
              :placeholder="suggested || '例如 我的 MOD 仓库'"
              spellcheck="false"
            />
            <span class="hint">留空就用目录名</span>
          </label>

          <div v-if="error" class="error">
            <Icon name="alert" :size="14" />
            <span>{{ error }}</span>
          </div>

          <div class="note">
            <Icon name="info" :size="14" />
            <span>
              游戏自带的 <code class="mono">addons</code> 不能当 MOD 库用——那里只放游戏自己的内容。
              这个库里存 MOD 原件；列表里的开关直接对应游戏 addons 的真实状态：
              启用就链接（或复制）进去并写上 addonlist.txt，禁用再撤掉。
            </span>
          </div>
        </div>

        <footer class="foot">
          <button class="btn btn-ghost btn-sm" @click="emit('close')">取消</button>
          <button class="btn btn-primary btn-sm" :disabled="!canSubmit" @click="submit">
            <Icon name="plus" :size="15" />
            {{ saving ? "创建中…" : "创建库" }}
          </button>
        </footer>
      </div>
    </div>
  </Teleport>
</template>

<style scoped>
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
  width: min(520px, 92vw);
  border-radius: 14px;
  background: var(--drawer-bg);
  border: 1px solid var(--border-strong);
  box-shadow: var(--shadow-lg);
  overflow: hidden;
}

.head {
  display: flex;
  align-items: flex-start;
  justify-content: space-between;
  gap: 12px;
  padding: 16px 18px 12px;
  border-bottom: 1px solid var(--border);
}

.eyebrow {
  font-size: 10px;
  letter-spacing: 1.6px;
  text-transform: uppercase;
  color: var(--text-3);
}

.head h2 {
  margin-top: 4px;
  font-size: 16px;
  font-weight: 650;
}

.icon-btn {
  width: 28px;
  height: 28px;
  border-radius: 7px;
  display: grid;
  place-items: center;
  color: var(--text-3);
  transition: background 0.15s, color 0.15s;
}

.icon-btn:hover {
  background: var(--hover);
  color: var(--text);
}

.body {
  padding: 16px 18px;
  display: flex;
  flex-direction: column;
  gap: 14px;
}

.field {
  display: flex;
  flex-direction: column;
  gap: 6px;
}

.label {
  font-size: 12px;
  font-weight: 600;
  color: var(--text-2);
}

.row {
  display: flex;
  gap: 8px;
}

/* 只有和「浏览…」并排的那只输入框需要 flex: 1。
   写在 .input 上会让「库名称」也跟着 flex: 1 —— 它爷爷是 column 方向的 flex
   容器，flex-basis 变 0 就把 34px 的高度压成一行字那么高，两个框看着像两套控件。 */
.row .input {
  flex: 1;
  min-width: 0;
}

.input {
  width: 100%;
  height: 34px;
  padding: 0 10px;
  border-radius: 8px;
  background: var(--input-bg);
  border: 1px solid var(--border);
  color: var(--text);
  font-size: 12.5px;
  transition: border-color 0.15s, box-shadow 0.15s;
}

.input:focus {
  outline: none;
  border-color: var(--accent-line);
  /* 光环收成 2px：3px 外扩后两个输入框一个「胖」一个「瘦」，并排看着不齐 */
  box-shadow: 0 0 0 2px var(--accent-ring);
}

.hint {
  font-size: 11px;
  color: var(--text-3);
}

.error {
  display: flex;
  align-items: flex-start;
  gap: 7px;
  padding: 9px 11px;
  border-radius: 8px;
  background: var(--danger-soft);
  border: 1px solid var(--danger-line);
  color: var(--danger-text);
  font-size: 12px;
  line-height: 1.5;
}

.note {
  display: flex;
  gap: 8px;
  padding: 10px 11px;
  border-radius: 9px;
  background: var(--accent-soft);
  border: 1px solid var(--accent-line);
  color: var(--text-2);
  font-size: 11.5px;
  line-height: 1.65;
}

.note strong {
  color: var(--accent-text);
}

.foot {
  display: flex;
  justify-content: flex-end;
  gap: 8px;
  padding: 12px 18px;
  border-top: 1px solid var(--border);
  background: var(--fill-soft);
}

.fade-up {
  animation: fade-up 0.2s cubic-bezier(0.2, 0.8, 0.3, 1) both;
}

@keyframes fade-up {
  from {
    opacity: 0;
    transform: translateY(10px) scale(0.99);
  }
}
</style>
