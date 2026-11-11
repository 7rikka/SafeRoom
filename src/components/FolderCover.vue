<script setup lang="ts">
/**
 * 文件夹封面：纯 SVG 画的，不依赖任何图片资源。
 *
 * 用主题的强调色而不是写死颜色——深色/浅色主题下都跟着变，也不会像截图那样
 * 一个红文件夹配蓝页面。后板 / 前板 / 两张「纸」分三层，缩到 34px 也能看出是文件夹。
 */
</script>

<template>
  <svg class="folder-cover" viewBox="0 0 48 44" role="img" aria-label="文件夹">
    <!-- 后板：翻开的盖子，让文件夹有厚度 -->
    <path
      class="back"
      d="M4.2 10.2a3.6 3.6 0 0 1 3.6-3.6h9.9l3.7 4.1h19.6a3.6 3.6 0 0 1 3.6 3.6v18.9a4.2 4.2 0 0 1-4.2 4.2H8.4a4.2 4.2 0 0 1-4.2-4.2z"
    />
    <!-- 前板：正面那一层 -->
    <path class="front" d="M4.2 16.4h39.6v16.8a4.2 4.2 0 0 1-4.2 4.2H8.4a4.2 4.2 0 0 1-4.2-4.2z" />
    <!-- 两张「纸」：暗示里面装着东西 -->
    <rect class="paper" x="12.6" y="20.4" width="22.8" height="3.3" rx="1.65" />
    <rect class="paper dim" x="12.6" y="26.4" width="15.2" height="3.3" rx="1.65" />
  </svg>
</template>

<style scoped>
.folder-cover {
  display: block;
  width: 100%;
  height: 100%;
}

/* 后板压暗一点，前板是主色：两层叠出「打开的文件袋」的层次 */
.back {
  fill: var(--accent-deep);
  opacity: 0.55;
}

.front {
  fill: var(--accent);
  opacity: 0.92;
}

.paper {
  fill: #fff;
  opacity: 0.86;
}

.paper.dim {
  fill: #fff;
  opacity: 0.5;
}
</style>
