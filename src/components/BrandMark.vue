<script setup lang="ts">
/**
 * 应用标记（标题栏品牌位）：和 `src-tauri/icons/icon.svg` 是同一套画法
 * ——深色圆角底 + 包裹箱 + 血红勾。改这里记得同步那份源文件并用
 * `npx tauri icon src-tauri/icons/icon.svg` 重出各尺寸。
 *
 * 不做「跟着主题变色」：它就是应用图标本身，浅色主题下也该是同一张脸。
 */
import { useId } from "vue";

withDefaults(defineProps<{ size?: number }>(), { size: 36 });

const gid = useId();
</script>

<template>
  <svg
    :width="size"
    :height="size"
    viewBox="0 0 128 128"
    class="brand-mark"
    aria-hidden="true"
  >
    <defs>
      <linearGradient :id="gid" x1="0" y1="0" x2="0" y2="1">
        <stop offset="0" stop-color="#1b2029" />
        <stop offset="1" stop-color="#0b0d11" />
      </linearGradient>
    </defs>
    <rect x="1" y="1" width="126" height="126" rx="27" :fill="`url(#${gid})`" stroke="#2b323d" />
    <path
      d="M64 22 100 42v44L64 106 28 86V42z"
      fill="none"
      stroke="#e9edf3"
      stroke-width="6"
      stroke-linejoin="round"
    />
    <path
      d="M28 42 64 62l36-20M64 62v44"
      fill="none"
      stroke="#7d8794"
      stroke-width="5"
      stroke-linejoin="round"
    />
    <path
      d="M50 70l10 10 20-22"
      fill="none"
      stroke="#e8564a"
      stroke-width="7"
      stroke-linecap="round"
      stroke-linejoin="round"
    />
  </svg>
</template>

<style scoped>
.brand-mark {
  display: block;
  flex: none;
}
</style>
