<script setup lang="ts">
import { onMounted, onUnmounted, ref } from "vue";
import Icon from "@/components/Icon.vue";
import { api, pickDirectory, toMessage } from "@/api";
import { useToast } from "@/composables/useToast";

const emit = defineEmits<{ (e: "close"): void }>();
const toast = useToast();

const packDir = ref("");
const packOut = ref("");
const busy = ref(false);

async function pickPackDir() {
  const dir = await pickDirectory("选择要封包的目录");
  if (!dir) return;
  packDir.value = dir;
  const name = dir.split(/[\\/]/).filter(Boolean).pop() ?? "packed";
  packOut.value = `${dir}${dir.includes("\\") ? "\\" : "/"}${name}.vpk`;
}

async function packVpk() {
  if (!packDir.value) {
    toast.error("先选一个目录");
    return;
  }
  if (!packOut.value.trim()) {
    toast.error("填一下输出 vpk 的完整路径");
    return;
  }
  busy.value = true;
  try {
    const result = await api.vpkPack(packDir.value, packOut.value.trim());
    toast.success(`已封包 ${result.files} 个文件 → ${result.outPath}`);
    emit("close");
  } catch (err) {
    toast.error(toMessage(err));
  } finally {
    busy.value = false;
  }
}

function onKey(e: KeyboardEvent) {
  if (e.key === "Escape") emit("close");
}
onMounted(() => window.addEventListener("keydown", onKey));
onUnmounted(() => window.removeEventListener("keydown", onKey));
</script>

<template>
  <Teleport to="body">
    <div class="overlay">
      <div class="dialog fade-up" role="dialog" aria-modal="true" aria-label="封包">
        <header class="head">
          <div class="head-title">
            <Icon name="package" :size="16" />
            <strong>封包</strong>
          </div>
          <button class="icon-btn" title="关闭（Esc）" @click="emit('close')">
            <Icon name="x" :size="16" />
          </button>
        </header>

        <div class="body">
          <p class="tip">把目录里的文件打成一个 vpk。源目录会递归打包，隐藏文件和本 vpk 自身会跳过。</p>

          <div class="field">
            <label class="label">源目录</label>
            <div class="path-row">
              <input v-model="packDir" class="input mono" placeholder="例如 D:\my_mod" spellcheck="false" />
              <button class="btn btn-ghost btn-sm btn-bordered" :disabled="busy" @click="pickPackDir">选择</button>
            </div>
          </div>
          <div class="field">
            <label class="label">输出 VPK 路径</label>
            <input v-model="packOut" class="input mono" placeholder="D:\my_mod\my_mod.vpk" spellcheck="false" />
          </div>
        </div>

        <footer class="foot">
          <button class="btn btn-ghost btn-sm" @click="emit('close')">取消</button>
          <div class="foot-right">
            <button class="btn btn-primary btn-sm" :disabled="busy" @click="packVpk">
              <Icon name="package" :size="15" />
              {{ busy ? "封包中…" : "开始封包" }}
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
  width: min(520px, 100%);
  max-height: min(560px, 100%);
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

.body {
  flex: 1 1 auto;
  min-height: 0;
  overflow-y: auto;
  padding: 14px 16px 18px;
}

.tip {
  margin: 0 0 14px;
  font-size: 11.5px;
  line-height: 1.7;
  color: var(--text-3);
}

.field {
  display: flex;
  flex-direction: column;
  gap: 6px;
  margin-bottom: 12px;
}

.label {
  font-size: 11.5px;
  color: var(--text-2);
}

.path-row {
  display: flex;
  gap: 8px;
  align-items: stretch;
}

.path-row .input {
  flex: 1 1 auto;
  min-width: 0;
}

/* btn-sm 固定 28px，会顶掉 stretch；这里跟输入框对齐到 34px */
.path-row .btn {
  flex: 0 0 auto;
  height: 34px;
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

.btn-bordered {
  border-color: var(--border-strong, var(--border));
}
</style>
