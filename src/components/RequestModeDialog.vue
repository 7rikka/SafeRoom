<script setup lang="ts">
import { computed, ref } from "vue";
import { api, toMessage } from "@/api";
import Icon from "@/components/Icon.vue";
import { useLibrary } from "@/composables/useLibrary";
import { motionAllowed } from "@/composables/useMotion";
import type { RequestMode } from "@/types";
import { REQUEST_MODE_ANONYMOUS, REQUEST_MODE_OWN_KEY } from "@/types";

const emit = defineEmits<{ (e: "done"): void }>();

const { steamApiKey, setRequestMode, verifySteamKey } = useLibrary();

/** 全新安装才会弹；按配置里有没有 Key 预选一项，省得老用户重填一遍 */
const mode = ref<RequestMode>(steamApiKey.value ? REQUEST_MODE_OWN_KEY : REQUEST_MODE_ANONYMOUS);
const keyDraft = ref(steamApiKey.value ?? "");
const showKey = ref(false);
const saving = ref(false);
const verifying = ref(false);
const error = ref<string | null>(null);
const probe = ref<{ ok: boolean; latencyMs: number; message: string } | null>(null);

const keyValid = computed(() => /^[0-9a-fA-F]{32}$/.test(keyDraft.value.trim()));
const canSubmit = computed(
  () => !saving.value && (mode.value === REQUEST_MODE_ANONYMOUS || keyValid.value),
);

function choose(next: RequestMode) {
  mode.value = next;
  error.value = null;
  probe.value = null;
  if (next === REQUEST_MODE_OWN_KEY && !keyDraft.value) keyDraft.value = steamApiKey.value ?? "";
}

async function verify() {
  if (!keyValid.value || verifying.value) return;
  verifying.value = true;
  probe.value = null;
  error.value = null;
  try {
    probe.value = await verifySteamKey(keyDraft.value.trim());
  } catch (err) {
    probe.value = { ok: false, latencyMs: 0, message: toMessage(err) };
  } finally {
    verifying.value = false;
  }
}

async function submit() {
  if (!canSubmit.value) return;
  saving.value = true;
  error.value = null;
  try {
    const fresh = await setRequestMode(
      mode.value,
      mode.value === REQUEST_MODE_OWN_KEY ? keyDraft.value.trim() : null,
    );
    if (fresh) emit("done");
    else error.value = "模式没能保存，请重试";
  } catch (err) {
    error.value = toMessage(err);
  } finally {
    saving.value = false;
  }
}

/* ---------- 密钥面板的展开 / 收起 ---------- */

/** 弹窗正文是 flex 列，间距 16px；收起到 0 高度时这段间距也得一起收掉，否则留一条空缝 */
const BODY_GAP = 16;
/** 和 CSS 里写的时长保持一致：`css: false` 时由这里决定什么时候算播完 */
const TWEEN_MS = 220;

const TWEEN = `height ${TWEEN_MS}ms cubic-bezier(0.32, 0.72, 0.28, 1), margin-top ${TWEEN_MS}ms cubic-bezier(0.32, 0.72, 0.28, 1), opacity 160ms ease`;

/**
 * 展开：从 0 高度量到真实高度再放开。
 *
 * 高度不能写死——提示那一行会按宽度换行，窗口大小一变就换一个高度。
 * 动的是一层「夹子」（`.key-slot`），不是 `.key-panel` 本身：后者自带内边距和边框，
 * 直接压到 0 高度还会留一条 28px 的壳子，看起来像动画没播完。
 */
function onKeyEnter(el: Element, done: () => void) {
  const node = el as HTMLElement;
  if (!motionAllowed()) return done();
  const height = node.offsetHeight;
  node.style.overflow = "hidden";
  node.style.height = "0px";
  node.style.marginTop = `-${BODY_GAP}px`;
  node.style.opacity = "0";
  // 先把「起点」写进布局再开始过渡，否则浏览器会把起点和目标合成一步，看不出动画
  void node.offsetHeight;
  node.style.transition = TWEEN;
  node.style.height = `${height}px`;
  node.style.marginTop = "0px";
  node.style.opacity = "1";
  window.setTimeout(() => {
    // 收尾交还给 CSS：之后窗口怎么变化，高度都自己长
    node.style.transition = "";
    node.style.height = "";
    node.style.marginTop = "";
    node.style.opacity = "";
    node.style.overflow = "";
    done();
  }, TWEEN_MS);
}

/** 收起：和展开反过来，固定住当前高度才能从「有」过渡到「没有」 */
function onKeyLeave(el: Element, done: () => void) {
  const node = el as HTMLElement;
  if (!motionAllowed()) return done();
  node.style.overflow = "hidden";
  node.style.height = `${node.offsetHeight}px`;
  void node.offsetHeight;
  node.style.transition = TWEEN;
  node.style.height = "0px";
  node.style.marginTop = `-${BODY_GAP}px`;
  node.style.opacity = "0";
  window.setTimeout(done, TWEEN_MS);
}
</script>

<template>
  <Teleport to="body">
    <!-- 不点遮罩关闭、不监听 Esc：这是首启的必答题，没有「稍后再说」这条路 -->
    <div class="overlay">
      <div class="dialog fade-up" role="dialog" aria-modal="true" aria-label="选择访问模式">
        <header class="head">
          <span class="eyebrow">首次使用</span>
          <h2>选择读取工坊信息的方式</h2>
          <p class="lead">
            这一步决定工坊浏览、详情和服务器列表走哪条链路。以后随时能在「设置 → 访问模式」里改。
          </p>
        </header>

        <div class="body">
          <div class="choices">
            <button
              type="button"
              class="choice"
              :class="{ selected: mode === REQUEST_MODE_ANONYMOUS }"
              :aria-pressed="mode === REQUEST_MODE_ANONYMOUS"
              @click="choose(REQUEST_MODE_ANONYMOUS)"
            >
              <span class="choice-top">
                <Icon name="eye-off" :size="18" />
                <Icon v-if="mode === REQUEST_MODE_ANONYMOUS" name="check" :size="15" class="tick" />
              </span>
              <strong>匿名模式</strong>
              <span class="choice-desc">
                不用申请 Key。工坊与服务器列表走内置中转，详情走匿名接口。
              </span>
              <span class="tag">推荐</span>
            </button>

            <button
              type="button"
              class="choice"
              :class="{ selected: mode === REQUEST_MODE_OWN_KEY }"
              :aria-pressed="mode === REQUEST_MODE_OWN_KEY"
              @click="choose(REQUEST_MODE_OWN_KEY)"
            >
              <span class="choice-top">
                <Icon name="key" :size="18" />
                <Icon v-if="mode === REQUEST_MODE_OWN_KEY" name="check" :size="15" class="tick" />
              </span>
              <strong>API 模式</strong>
              <span class="choice-desc">
                填自己的 32 位 Steam Web API Key，工坊浏览、详情和服务器列表都带它。
              </span>
              <span class="tag warn">需要能直连 Steam</span>
            </button>
          </div>

          <!-- 判定密钥的那一整块：切到 API 模式时从 0 高度展开，切回匿名时收回去 -->
          <Transition :css="false" @enter="onKeyEnter" @leave="onKeyLeave">
            <div v-if="mode === REQUEST_MODE_OWN_KEY" class="key-slot">
              <div class="key-panel">
                <label class="label" for="request-key">Steam Web API Key</label>
                <div class="row">
                  <div class="pass-wrap">
                    <input
                      id="request-key"
                      v-model="keyDraft"
                      class="input mono"
                      :type="showKey ? 'text' : 'password'"
                      placeholder="32 位十六进制"
                      spellcheck="false"
                      autocomplete="off"
                      @input="probe = null"
                    />
                    <button
                      class="icon-btn tiny pass-eye"
                      type="button"
                      :title="showKey ? '隐藏密钥' : '显示密钥'"
                      @click="showKey = !showKey"
                    >
                      <Icon :name="showKey ? 'eye-off' : 'eye'" :size="13" />
                    </button>
                  </div>
                  <button class="btn key-verify" :disabled="!keyValid || verifying" @click="verify">
                    {{ verifying ? "验证中…" : "验证密钥" }}
                  </button>
                </div>
                <p v-if="probe" class="probe" :class="probe.ok ? 'ok' : 'bad'">
                  <Icon :name="probe.ok ? 'check' : 'alert'" :size="13" />
                  {{ probe.message }}
                  <i v-if="probe.latencyMs">{{ probe.latencyMs }} ms</i>
                </p>
                <p class="note">
                  失效或限流会直接报错，不会自动退回匿名接口；本机连不上 Steam 时需先到「设置 → 网络代理」配代理。
                  <button class="btn btn-ghost" @click="api.openUrl('https://steamcommunity.com/dev/apikey')">
                    去 Steam 申请密钥
                  </button>
                </p>
              </div>
            </div>
          </Transition>

          <div v-if="error" class="error">
            <Icon name="alert" :size="14" />
            <span>{{ error }}</span>
          </div>
        </div>

        <footer class="foot">
          <span class="foot-note">两种模式都只是在本机使用，不会上传你的配置。</span>
          <button class="btn btn-primary btn-sm" :disabled="!canSubmit" @click="submit">
            <Icon name="check" :size="14" />
            {{ saving ? "保存中…" : "进入应用" }}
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
  z-index: 90;
  display: grid;
  place-items: center;
  padding: 20px;
  background: var(--overlay);
  backdrop-filter: blur(4px);
  animation: fade-in 0.16s ease both;
}

@keyframes fade-in {
  from {
    opacity: 0;
  }
}

.dialog {
  width: min(620px, 94vw);
  border-radius: 14px;
  background: var(--drawer-bg);
  border: 1px solid var(--border-strong);
  box-shadow: var(--shadow-lg);
  overflow: hidden;
}

.head {
  padding: 20px 22px 14px;
  border-bottom: 1px solid var(--border);
}

.eyebrow {
  font-size: 10px;
  letter-spacing: 1.6px;
  text-transform: uppercase;
  color: var(--text-3);
}

.head h2 {
  margin-top: 5px;
  font-size: 18px;
  font-weight: 650;
}

.lead {
  margin-top: 6px;
  font-size: 12px;
  line-height: 1.6;
  color: var(--text-2);
}

.body {
  padding: 18px 22px;
  display: flex;
  flex-direction: column;
  gap: 16px;
}

.choices {
  display: grid;
  grid-template-columns: repeat(2, minmax(0, 1fr));
  gap: 10px;
}

.choice {
  position: relative;
  display: flex;
  flex-direction: column;
  align-items: flex-start;
  gap: 7px;
  min-width: 0;
  min-height: 124px;
  padding: 13px 14px 30px;
  border: 1px solid var(--border);
  border-radius: 11px;
  background: var(--panel-2);
  color: var(--text);
  text-align: left;
  cursor: pointer;
  transition: border-color 0.15s, background 0.15s;
}

.choice:hover {
  border-color: var(--border-strong);
}

.choice.selected {
  border-color: var(--accent-line);
  background: var(--accent-soft);
}

.choice-top {
  display: flex;
  align-items: center;
  justify-content: space-between;
  width: 100%;
  color: var(--accent-text);
}

.choice .tick {
  color: var(--accent-text);
}

.choice strong {
  font-size: 13.5px;
  font-weight: 650;
}

.choice-desc {
  font-size: 11.5px;
  line-height: 1.55;
  color: var(--text-2);
}

.tag {
  position: absolute;
  left: 14px;
  bottom: 9px;
  font-size: 10px;
  color: var(--accent-text);
}

.tag.warn {
  color: var(--warn-text, #c9891f);
}

.key-slot {
  min-width: 0;
}

.key-panel {
  display: flex;
  flex-direction: column;
  gap: 7px;
  padding: 13px 14px;
  border: 1px solid var(--border);
  border-radius: 10px;
  background: var(--panel-2);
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

.pass-wrap {
  position: relative;
  flex: 1;
  min-width: 0;
}

.input {
  width: 100%;
  height: 32px;
  padding: 0 32px 0 9px;
  border: 1px solid var(--border);
  border-radius: 7px;
  background: var(--panel);
  color: var(--text);
  font-size: 12px;
}

/* 和左边输入框齐平：`.btn` 默认 34，`.btn-sm` 是 28，这里两者都不合适 */
.key-verify {
  height: 32px;
  padding: 0 12px;
  border-radius: 7px;
  font-size: 12px;
}

.input.mono,
.mono {
  font-family: var(--mono, ui-monospace, monospace);
}

.pass-eye {
  position: absolute;
  right: 5px;
  top: 50%;
  transform: translateY(-50%);
}

.icon-btn {
  display: grid;
  place-items: center;
  width: 26px;
  height: 26px;
  border-radius: 6px;
  color: var(--text-3);
}

.icon-btn:hover {
  background: var(--hover);
  color: var(--text);
}

.icon-btn.tiny {
  width: 22px;
  height: 22px;
}

.note {
  font-size: 11px;
  line-height: 1.6;
  color: var(--text-2);
}

.probe {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  flex-wrap: wrap;
  font-size: 11px;
}

.probe.ok {
  color: var(--ok-text, var(--accent-text));
}

.probe.bad {
  color: var(--danger, #d9534f);
}

.probe i {
  font-style: normal;
  color: var(--text-3);
}

.error {
  display: flex;
  align-items: center;
  gap: 6px;
  font-size: 11.5px;
  color: var(--danger, #d9534f);
}

.foot {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  padding: 12px 22px;
  border-top: 1px solid var(--border);
}

.foot-note {
  font-size: 11px;
  color: var(--text-3);
}
</style>
