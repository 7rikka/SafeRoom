<script setup lang="ts">
import { computed, onBeforeUnmount, ref, watchEffect } from "vue";
import Icon from "@/components/Icon.vue";
import { useVerifyOne } from "@/composables/useVerifyOne";

/**
 * 单条校验的进度浮层（右下角）。
 *
 * 为什么不用 toast：校验一条要几秒到十几秒，toast 只有一句话、还会自己消失，
 * 看的时候根本不知道在干什么。这里给阶段名 + 真实百分比 + 队列位置，
 * 跑完显示一句结论，然后自己收起。
 */

const { task, queue, visible, percent, running, dismiss, setHeight } = useVerifyOne();

const el = ref<HTMLElement | null>(null);
let observer: ResizeObserver | null = null;

/** 高度上报给 ToastHost：toast 也贴在右下角，得让它往上让位 */
watchEffect(() => {
  observer?.disconnect();
  observer = null;
  if (!el.value) {
    setHeight(0);
    return;
  }
  const node = el.value;
  observer = new ResizeObserver(() => setHeight(node.offsetHeight));
  observer.observe(node);
  setHeight(node.offsetHeight);
});

onBeforeUnmount(() => {
  observer?.disconnect();
  observer = null;
  setHeight(0);
});

const status = computed(() => task.value?.status ?? "running");
/** 只在这一轮多于一条时才显示 3/8 这种计数，单条校验显示它反而像噪声 */
const showQueue = computed(() => queue.value.total > 1);
/**
 * 显示「正在处理第几个 / 共几个」而不是「已完成几个」：
 * 刚开始时 0/2 会让人以为还没动，1/2 才符合直觉。
 */
const queueLabel = computed(() => {
  const { done, total } = queue.value;
  const current = running.value ? Math.min(total, done + 1) : done;
  return `${current} / ${total}`;
});
</script>

<template>
  <Teleport to="body">
    <Transition name="hud">
      <div v-if="visible && task" ref="el" class="hud" :class="status">
        <div class="hud-head">
          <span class="mark">
            <span v-if="running" class="pulse" />
            <Icon v-else :name="status === 'failed' ? 'alert' : 'check'" :size="12" />
          </span>
          <!-- 合集菜单进来的整轮校验写「校验合集」，单条 / 多选还是「校验 MOD」 -->
          <span class="hud-name">{{
            status === "failed" ? "校验失败" : queue.scope || "校验 MOD"
          }}</span>
          <span v-if="showQueue" class="hud-queue mono">{{ queueLabel }}</span>
          <button class="hud-close" title="收起（校验继续跑）" @click="dismiss">
            <Icon name="x" :size="12" />
          </button>
        </div>

        <div class="hud-title" :title="task.title">{{ task.title }}</div>

        <div class="hud-track">
          <div class="hud-fill" :style="{ width: `${task.percent}%` }" />
        </div>

        <div class="hud-foot">
          <span class="hud-stage">
            <template v-if="status === 'running'">
              <span v-if="task.step > 0" class="mono">{{ task.step }}/{{ task.steps }}</span>
              <span v-if="task.step > 0" class="dot">·</span>
              {{ task.label }}
              <!-- 阶段内的细节（下载百分比 / 已暂停）：等新版那几十秒里，
                   没有这行字就只能看着条在爬，看不出到底在干什么 -->
              <template v-if="task.message">
                <span class="dot">·</span>{{ task.message }}
              </template>
            </template>
            <template v-else>{{ task.message || task.label }}</template>
          </span>
          <span class="hud-num mono">{{ status === "running" ? `${percent}%` : "" }}</span>
        </div>
      </div>
    </Transition>
  </Teleport>
</template>

<style scoped>
.hud {
  position: fixed;
  right: 18px;
  bottom: 18px;
  z-index: 79;
  width: 322px;
  padding: 11px 12px 12px;
  border-radius: 12px;
  background: var(--toast-bg);
  border: 1px solid var(--border-strong);
  box-shadow: var(--shadow-md);
  backdrop-filter: blur(10px);
  font-size: 12.5px;
  color: var(--text);
  pointer-events: auto;
}

.hud.done {
  border-color: var(--ok-line);
}

.hud.failed {
  border-color: var(--danger-line);
}

.hud-head {
  display: flex;
  align-items: center;
  gap: 7px;
}

.mark {
  display: grid;
  place-items: center;
  width: 18px;
  height: 18px;
  flex: none;
  border-radius: 6px;
  background: var(--accent-soft);
  color: var(--accent-text);
}

.done .mark {
  background: var(--ok-soft);
  color: var(--ok-text);
}

.failed .mark {
  background: var(--danger-soft);
  color: var(--danger-text);
}

/* 一个小圆点在呼吸，比转圈图标更能说明「还在动」且不抢视线 */
.pulse {
  width: 6px;
  height: 6px;
  border-radius: 50%;
  background: var(--accent);
  animation: hud-pulse 1.1s ease-in-out infinite;
}

@keyframes hud-pulse {
  0%,
  100% {
    opacity: 0.35;
    transform: scale(0.8);
  }
  50% {
    opacity: 1;
    transform: scale(1);
  }
}

.hud-name {
  font-weight: 600;
  letter-spacing: 0.01em;
}

.hud-queue {
  margin-left: 2px;
  padding: 1px 6px;
  border-radius: 999px;
  background: var(--fill);
  color: var(--text-3);
  font-size: 11px;
}

.hud-close {
  margin-left: auto;
  display: grid;
  place-items: center;
  width: 20px;
  height: 20px;
  border: none;
  border-radius: 6px;
  background: transparent;
  color: var(--text-3);
  cursor: pointer;
}

.hud-close:hover {
  background: var(--hover);
  color: var(--text);
}

.hud-title {
  margin-top: 7px;
  font-size: 13px;
  line-height: 1.4;
  color: var(--text);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.hud-track {
  margin-top: 8px;
  height: 5px;
  border-radius: 999px;
  /* 用 panel-3 而不是 fill：10% 的进度配几乎看不见的轨道，会像一根孤零零的红线 */
  background: var(--panel-3);
  overflow: hidden;
}

.hud-fill {
  position: relative;
  height: 100%;
  border-radius: 999px;
  background: var(--accent-grad);
  transition: width 0.22s ease;
  overflow: hidden;
}

/* 一段高光在跑：工坊接口那段没有真实比例，条会停在 10% 好几秒，
   有这道扫光才看得出「在动」而不是卡死 */
.hud-fill::after {
  content: "";
  position: absolute;
  inset: 0;
  background: linear-gradient(90deg, transparent, rgba(255, 255, 255, 0.5), transparent);
  animation: hud-sweep 1.5s linear infinite;
}

.done .hud-fill::after,
.failed .hud-fill::after {
  display: none;
}

@keyframes hud-sweep {
  from {
    transform: translateX(-100%);
  }
  to {
    transform: translateX(100%);
  }
}

.done .hud-fill {
  background: var(--ok);
}

.failed .hud-fill {
  background: var(--danger);
}

.hud-foot {
  margin-top: 7px;
  display: flex;
  align-items: baseline;
  gap: 8px;
  color: var(--text-3);
  font-size: 11.5px;
  line-height: 1.45;
}

.hud-stage {
  flex: 1;
  min-width: 0;
  /* 结论可能有两三句（sha1 · 路径数 · 有新版本），允许两行就收 */
  display: -webkit-box;
  -webkit-line-clamp: 2;
  -webkit-box-orient: vertical;
  overflow: hidden;
}

.hud-num {
  flex: none;
  color: var(--text-2);
}

/* 阶段名和细节之间的分隔点：模板里一直有这个 span，样式漏了会挤成一个点 */
.dot {
  margin: 0 3px;
  opacity: 0.55;
}

.hud-enter-active,
.hud-leave-active {
  transition: opacity 0.2s ease, transform 0.2s ease;
}

.hud-enter-from,
.hud-leave-to {
  opacity: 0;
  transform: translateY(10px) scale(0.98);
}
</style>
