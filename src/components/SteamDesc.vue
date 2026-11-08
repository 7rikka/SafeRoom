<script setup lang="ts">
/**
 * 工坊简介的富文本渲染：把 BBCode 原文画成接近网页端的排版。
 *
 * 之前简介是「拍平成文字 + 链接」再显示的，标题、加粗、颜色全丢，
 * 作者精心排的版到了这里变成一坨灰字。这里按解析出来的块来画：
 * 标题大一号、列表带项目符号、颜色照作者写的走、链接可点。
 *
 * 不用 `v-html`：链接和文字都走 Vue 模板，作者写什么都只是文本。
 */
import { computed } from "vue";
import { api, toMessage } from "@/api";
import { useToast } from "@/composables/useToast";
import { parseBbcode, type DescBlock } from "@/bbcode";

const props = defineProps<{ bbcode: string }>();

const toast = useToast();
const blocks = computed<DescBlock[]>(() => parseBbcode(props.bbcode ?? ""));

async function open(url?: string) {
  if (!url) return;
  try {
    await api.openUrl(url);
  } catch (err) {
    toast.error(toMessage(err));
  }
}
</script>

<template>
  <div class="bb">
    <template v-for="(block, i) in blocks" :key="i">
      <hr v-if="block.kind === 'hr'" class="bb-hr" />

      <!-- 简介里的图片：不给撑满整行，点一下用系统浏览器打开 -->
      <button v-else-if="block.kind === 'img'" class="bb-img" :title="block.url" @click="open(block.url)">
        <img :src="block.url" alt="" loading="lazy" />
      </button>

      <!-- 空行：作者用它造段落间距，直接留白 -->
      <div v-else-if="!block.spans.length" class="bb-gap" />

      <div
        v-else
        class="bb-line"
        :class="[
          `bb-${block.kind}`,
          block.level ? `bb-indent-${Math.min(block.level, 3)}` : '',
        ]"
      >
        <template v-for="(span, j) in block.spans" :key="j">
          <a
            v-if="span.url"
            class="bb-link"
            :href="span.url"
            :title="span.url"
            @click.prevent="open(span.url)"
            >{{ span.text }}</a
          ><span
            v-else
            :class="{ bold: span.bold, italic: span.italic, under: span.underline, strike: span.strike }"
            :style="span.color ? { color: span.color } : undefined"
            >{{ span.text }}</span
          >
        </template>
      </div>
    </template>
  </div>
</template>

<style scoped>
.bb {
  margin-top: 12px;
  /* 和原来的纯文本简介占同一个位置：太长就滚动，别把右边的统计挤下去 */
  max-height: 240px;
  overflow-y: auto;
  padding-right: 4px;
  font-size: 12.5px;
  line-height: 1.72;
  color: var(--text-2);
  /* 简介是作者手排的，保留他敲的空格；换行已经在解析时切成块了 */
  white-space: pre-wrap;
  word-break: break-word;
}

.bb-line {
  margin: 0;
}

/* 标题：只靠字号 + 字重拉层次，颜色走正文色。
   试过用主题色（红）画标题，整段简介像报错现场——网页端是蓝色，但那是 Steam 的品牌色，
   搬进这个红色主题里反而更不协调。 */
.bb-h1 {
  font-size: 15.5px;
  font-weight: 700;
  color: var(--text);
  margin: 10px 0 2px;
  line-height: 1.5;
}

.bb-h2 {
  font-size: 14px;
  font-weight: 700;
  color: var(--text);
  margin: 8px 0 2px;
}

.bb-h3 {
  font-size: 13px;
  font-weight: 600;
  color: var(--text);
  margin: 6px 0 2px;
}

/* 列表项：项目符号用伪元素，缩进跟层级走 */
.bb-li {
  position: relative;
  padding-left: 13px;
}

.bb-li::before {
  content: "·";
  position: absolute;
  left: 3px;
  color: var(--text-3);
  font-weight: 700;
}

.bb-indent-1 {
  padding-left: 26px;
}

.bb-indent-2 {
  padding-left: 39px;
}

.bb-indent-3 {
  padding-left: 52px;
}

.bb-quote {
  margin: 4px 0;
  padding: 2px 0 2px 10px;
  border-left: 3px solid var(--border-strong);
  color: var(--text-3);
}

.bb-gap {
  height: 9px;
}

.bb-hr {
  margin: 8px 0;
  border: 0;
  border-top: 1px solid var(--border);
}

.bb-img {
  display: block;
  padding: 0;
  margin: 4px 0;
  border: 0;
  background: transparent;
  cursor: zoom-in;
}

.bb-img img {
  display: block;
  max-width: min(100%, 420px);
  max-height: 260px;
  border-radius: 6px;
  border: 1px solid var(--border);
}

.bb-link {
  color: var(--accent);
  text-decoration: underline;
  text-decoration-color: color-mix(in srgb, var(--accent) 45%, transparent);
  text-underline-offset: 2px;
  cursor: pointer;
  word-break: break-all;
}

.bb-link:hover {
  text-decoration-color: var(--accent);
}

.bold {
  font-weight: 700;
  color: var(--text);
}

.italic {
  font-style: italic;
}

.under {
  text-decoration: underline;
  text-underline-offset: 2px;
}

.strike {
  text-decoration: line-through;
  opacity: 0.75;
}
</style>
