<script setup lang="ts">
/**
 * 简介正文：后端把作者写的 BBCode / 网页 HTML 都整理成了「文字 + 链接」的分段，
 * 这里只负责画出来。链接必须拦掉默认跳转——WebView 里点 `<a>` 会把整个界面导航走，
 * 真要用系统浏览器打开得走后端 `url_open`。
 */
import { computed } from "vue";
import { api, toMessage } from "@/api";
import { linkifyText } from "@/bbcode";
import { useToast } from "@/composables/useToast";
import type { DescSeg } from "@/types";

const props = defineProps<{
  /** 分段版简介；空数组时退回 `text` 平铺显示 */
  segments?: DescSeg[] | null;
  text: string;
}>();

const toast = useToast();
/**
 * 没有分段（老缓存 / 收藏快照 / 只给了纯文本）也得把作者贴的裸地址变成链接；
 * 有分段但某几段本身就是一串地址（早先抓的数据，后端还没做裸链接识别）同样过一次。
 */
const parts = computed<DescSeg[]>(() => {
  const segs = props.segments?.length
    ? props.segments
    : [{ text: props.text ?? "", url: null }];
  return segs.flatMap((seg) => {
    if (seg.url) return [seg];
    if (!seg.text) return [];
    return linkifyText(seg.text);
  });
});

async function open(url: string) {
  try {
    await api.openUrl(url);
  } catch (err) {
    toast.error(toMessage(err));
  }
}
</script>

<template>
  <p class="desc">
    <span v-for="(seg, i) in parts" :key="i" class="seg">
      <a
        v-if="seg.url"
        :href="seg.url"
        :title="seg.url"
        class="desc-link"
        @click.prevent="open(seg.url)"
        >{{ seg.text }}</a
      ><template v-else>{{ seg.text }}</template>
    </span>
    <template v-if="!parts.length">{{ text }}</template>
  </p>
</template>

<style scoped>
/* 排版（字号 / 行高 / 滚动）留在各页面原有的 `.desc` 规则里，这里只管链接本身 */
.seg {
  white-space: inherit;
}

.desc-link {
  color: var(--accent);
  text-decoration: underline;
  text-decoration-color: color-mix(in srgb, var(--accent) 45%, transparent);
  text-underline-offset: 2px;
  cursor: pointer;
  word-break: break-all;
}

.desc-link:hover {
  text-decoration-color: var(--accent);
}
</style>
