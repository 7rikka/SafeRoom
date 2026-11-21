<script setup lang="ts">
import { ref, watch } from "vue";
import { api, toMessage } from "@/api";
import { formatBytes } from "@/utils";
import type { VtfInfo, VtfPreview, VtfSource } from "@/types";

/**
 * 只画图：给 VPK 工具右侧预览区用的极简 VTF 视图。
 *
 * 「VTF 解析」页要放 mip 切换、帧、缩放、标志位、兼容性判定一整页，
 * 塞进半屏的预览卡里挤成一团。这里只取 mip0/第 0 帧那张图，
 * 想细看再点「在 VTF 解析里打开」——那个按钮由调用方接。
 */
const props = defineProps<{ source: VtfSource | null }>();

const info = ref<VtfInfo | null>(null);
const url = ref("");
const loading = ref(false);
const message = ref("");

/** 后端给的是原始 RGBA，转成 dataURL 再交给 <img>（缩放更平滑） */
function rgbaToUrl(p: VtfPreview | null): string {
  if (!p || !p.ok || !p.pixels) return "";
  const raw = atob(p.pixels);
  const bytes = new Uint8ClampedArray(raw.length);
  for (let i = 0; i < raw.length; i += 1) bytes[i] = raw.charCodeAt(i);
  const canvas = document.createElement("canvas");
  canvas.width = p.width;
  canvas.height = p.height;
  const ctx = canvas.getContext("2d");
  if (!ctx) return "";
  ctx.putImageData(new ImageData(bytes, p.width, p.height), 0, 0);
  return canvas.toDataURL("image/png");
}

watch(
  () => props.source,
  async (src) => {
    info.value = null;
    url.value = "";
    message.value = "";
    if (!src) return;
    loading.value = true;
    try {
      const data = await api.vtfInspect(src);
      info.value = data;
      url.value = rgbaToUrl(data.preview);
      if (!url.value) message.value = data.preview?.message || "这张贴图解不出像素";
    } catch (err) {
      message.value = toMessage(err);
    } finally {
      loading.value = false;
    }
  },
  { immediate: true },
);
</script>

<template>
  <div class="vtf-inline">
    <div v-if="loading" class="state">
      <span class="skeleton-line" />
      <span>正在解析…</span>
    </div>

    <template v-else-if="url">
      <!-- 棋盘格底：带 alpha 的贴图贴在浅色面板上会看不出边界 -->
      <div class="canvas">
        <img :src="url" alt="" />
      </div>
      <div v-if="info" class="facts">
        <span class="chip">{{ info.width }} × {{ info.height }}</span>
        <span class="chip">{{ info.imageFormatName }}</span>
        <span class="chip">{{ formatBytes(info.fileBytes) }}</span>
        <span v-if="info.mipCount > 1" class="chip">{{ info.mipCount }} 级 mip</span>
      </div>
    </template>

    <p v-else class="state err">{{ message || "这张贴图没有预览" }}</p>
  </div>
</template>

<style scoped>
.vtf-inline {
  display: flex;
  flex-direction: column;
  gap: 10px;
}

.canvas {
  display: flex;
  align-items: center;
  justify-content: center;
  padding: 10px;
  border: 1px solid var(--border);
  border-radius: 10px;
  background-color: var(--fill);
  background-image:
    linear-gradient(45deg, var(--border) 25%, transparent 25%),
    linear-gradient(-45deg, var(--border) 25%, transparent 25%),
    linear-gradient(45deg, transparent 75%, var(--border) 75%),
    linear-gradient(-45deg, transparent 75%, var(--border) 75%);
  background-size: 14px 14px;
  background-position: 0 0, 0 7px, 7px -7px, -7px 0;
}

.canvas img {
  display: block;
  max-width: 100%;
  max-height: 320px;
  /* 像素画 / 锐利贴图放大后别糊成一团 */
  image-rendering: pixelated;
}

.facts {
  display: flex;
  align-items: center;
  gap: 6px;
  flex-wrap: wrap;
}

.state {
  display: flex;
  align-items: center;
  gap: 8px;
  font-size: 12px;
  color: var(--text-3);
}

.state.err {
  color: var(--warn-text, var(--warn));
}
</style>
