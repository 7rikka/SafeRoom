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
import { computed, reactive, ref, watch } from "vue";
import { api, toMessage } from "@/api";
import { useToast } from "@/composables/useToast";
import { parseBbcode, type DescBlock } from "@/bbcode";
import { workshopIdFromUrl } from "@/utils";

const props = defineProps<{ bbcode: string }>();

/**
 * 工坊链接不走浏览器：简介里八成是「这个动作来自 XXX 模组」，
 * 用户想看的正是那一条的详情，在应用内解析一步到位。
 */
const emit = defineEmits<{ workshop: [url: string] }>();

const toast = useToast();
const blocks = computed<DescBlock[]>(() => parseBbcode(props.bbcode ?? ""));

/**
 * 简介框可能不在页面顶部（现在它还要吃掉剩余高度、自己滚），
 * 换一条物品时浏览器会保留原来那个 scrollTop，看起来像「新简介缺了开头」。
 */
const box = ref<HTMLDivElement | null>(null);
watch(
  () => props.bbcode,
  () => {
    if (box.value) box.value.scrollTop = 0;
  },
  { flush: "post" },
);

async function open(url?: string) {
  if (!url) return;
  if (workshopIdFromUrl(url)) {
    emit("workshop", url.trim());
    return;
  }
  try {
    await api.openUrl(url);
  } catch (err) {
    toast.error(toMessage(err));
  }
}

/**
 * 简介里的图不一定在 Steam 图床上（imgur 之类），WebView 直连经常被墙。
 * 先让 `<img>` 自己试，失败了再把地址交给后端抓（后端走代理），换成 `data:` URL。
 */
const proxied = reactive<Record<string, string>>({});
const failed = reactive<Record<string, boolean>>({});

async function onImgError(url: string) {
  if (proxied[url] || failed[url]) return;
  try {
    const data = await api.fetchImage(url);
    if (data) proxied[url] = data;
    else failed[url] = true;
  } catch {
    failed[url] = true;
  }
}

function imgSrc(url: string): string {
  return proxied[url] ?? url;
}
</script>

<template>
  <div class="bb">
    <template v-for="(block, i) in blocks" :key="i">
      <hr v-if="block.kind === 'hr'" class="bb-hr" />

      <!-- 简介里的图片：直连失败时由后端代抓（图床常被墙），点一下用系统浏览器打开 -->
      <button v-else-if="block.kind === 'img'" class="bb-img" :title="block.url" @click="open(block.url)">
        <img
          v-if="!failed[block.url!]"
          :src="imgSrc(block.url!)"
          alt=""
          :data-src="block.url"
          @error="onImgError(block.url!)"
        />
        <span v-else class="bb-img-broken">这张图没取回来，点一下用浏览器看</span>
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
  /* 不加描边：作者贴的是成品图，套一圈框看着像「输入框」 */
}

/* 图确实取不回来（图床挂了 / 作者删了）：给一句能看懂的话，别留个破图标 */
.bb-img-broken {
  display: block;
  padding: 6px 0;
  color: var(--text-3);
  font-size: 11.5px;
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
