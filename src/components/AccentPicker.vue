<script setup lang="ts">
/**
 * 自定义配色的调色板：两个颜色槽 + 一条渐变预览。
 *
 * 用原生 `<input type="color">`（WebView2 里就是系统的颜色对话框），
 * 不再自己造一个色轮：色轮要处理取样、色相拖动、无障碍，为了一个设置项
 * 写四百行不值。原生控件还自带吸管、十六进制输入和记忆调色板。
 *
 * 真正的色块是 `.swatch`，原生控件铺在它上面但透明——这样外观由我们控制
 * （圆角、白边、阴影），点哪儿都还能叫出系统对话框。
 */
defineProps<{
  a: string;
  b: string;
}>();

/**
 * 只上报「变的那一端」，另一端由父组件拿当前值补上。
 *
 * 不要在这里一次发两个颜色：`props` 要等父组件重渲染才更新，
 * 同一 tick 里连改两端，第二次会带着旧的 props 发出去，把第一次的改动覆盖掉
 * （实际用户点两次之间必然会重渲染，但让接口本身免疫这件事更省心）。
 */
const emit = defineEmits<{
  (e: "update:a", value: string): void;
  (e: "update:b", value: string): void;
}>();

function pickA(event: Event) {
  emit("update:a", (event.target as HTMLInputElement).value);
}

function pickB(event: Event) {
  emit("update:b", (event.target as HTMLInputElement).value);
}
</script>

<template>
  <div class="picker">
    <label class="slot" title="点击选主色">
      <span class="swatch" :style="{ background: a }">
        <input type="color" :value="a" @input="pickA" />
      </span>
      <span class="slot-text">
        <span class="slot-name">主色</span>
        <code>{{ a.toUpperCase() }}</code>
      </span>
    </label>

    <span class="arrow" aria-hidden="true">→</span>

    <label class="slot" title="点击选副色">
      <span class="swatch" :style="{ background: b }">
        <input type="color" :value="b" @input="pickB" />
      </span>
      <span class="slot-text">
        <span class="slot-name">副色</span>
        <code>{{ b.toUpperCase() }}</code>
      </span>
    </label>

    <span class="bar" :style="{ background: `linear-gradient(90deg, ${a}, ${b})` }" aria-hidden="true" />
  </div>
</template>

<style scoped>
.picker {
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: 8px;
  margin-top: 8px;
  padding: 8px 10px;
  border: 1px solid var(--border);
  border-radius: var(--radius-sm);
  background: var(--panel-2);
}

.slot {
  display: inline-flex;
  align-items: center;
  gap: 7px;
  cursor: pointer;
}

/* 显示用的色块；原生控件透明地盖在上面 */
.swatch {
  position: relative;
  width: 26px;
  height: 26px;
  flex: 0 0 26px;
  border-radius: 8px;
  border: 1px solid rgba(255, 255, 255, 0.6);
  box-shadow:
    0 0 0 1px var(--border),
    0 1px 4px rgba(24, 20, 34, 0.18);
  overflow: hidden;
}

.swatch input {
  position: absolute;
  inset: 0;
  width: 100%;
  height: 100%;
  padding: 0;
  border: none;
  opacity: 0;
  cursor: pointer;
}

.slot-text {
  display: flex;
  flex-direction: column;
  gap: 1px;
  line-height: 1.15;
}

.slot-name {
  color: var(--text-3);
  font-size: 11px;
}

.slot-text code {
  font-family: var(--mono);
  font-size: 11.5px;
  color: var(--text-2);
  letter-spacing: 0.2px;
}

.arrow {
  color: var(--text-3);
  font-size: 12px;
}

/* 渐变预览：把两端连起来的这一条，就是主按钮和滚动条会长的样子 */
.bar {
  flex: 1 1 84px;
  min-width: 84px;
  /* 预览条只用来对比两端，拉太长会像一条分隔线 */
  max-width: 240px;
  height: 10px;
  border-radius: 999px;
  box-shadow: inset 0 0 0 1px rgba(255, 255, 255, 0.35);
}
</style>
