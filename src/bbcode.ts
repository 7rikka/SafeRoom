/**
 * 工坊简介：BBCode → 结构化的「块 + 片段」。
 *
 * 为什么要有这一层：接口给的 `description` 是 BBCode 原文，后端为了搜索和截断
 * 把它拍平成了「文字 + 链接」的分段，格式全丢了——于是 `[h1]CN[/h1]` 变成一行
 * 大写字母、`[b]` 消失、`[color=#66c0f4]` 直接没了，和网页端差了十万八千里。
 *
 * 这里只做解析，不碰 DOM：输出纯数据，交给 `SteamDesc.vue` 用 Vue 模板渲染，
 * 全程不拼 HTML 字符串，作者写什么都不会变成可执行的东西。
 */

import type { DescSeg } from "@/types";

/** 一段同格式的文字（链接、加粗、颜色…） */
export interface DescSpan {
  text: string;
  url?: string;
  bold?: boolean;
  italic?: boolean;
  underline?: boolean;
  strike?: boolean;
  /** 已经校验过的颜色，只可能是 `#rgb` / `#rrggbb` / CSS 颜色名 */
  color?: string;
}

export type BlockKind = "p" | "h1" | "h2" | "h3" | "li" | "quote" | "code" | "hr" | "img";

export interface DescBlock {
  kind: BlockKind;
  spans: DescSpan[];
  /** 列表层级（`[list]` 嵌套），0 起 */
  level?: number;
  /** `[hr]` / `[img]` 用 */
  url?: string;
}

/** 正在生效的内联格式 */
interface Style {
  url?: string;
  bold?: boolean;
  italic?: boolean;
  underline?: boolean;
  strike?: boolean;
  color?: string;
}

/**
 * 颜色白名单：`#abc` / `#aabbcc` / 常见的 CSS 颜色名。
 * 别把任意字符串塞进 `style="color:…"`，作者写什么就执行什么，没必要给这个口子。
 */
function safeColor(raw: string): string | undefined {
  const value = raw.trim();
  if (/^#([0-9a-f]{3}|[0-9a-f]{4}|[0-9a-f]{6}|[0-9a-f]{8})$/i.test(value)) return value;
  if (/^[a-z]{3,20}$/i.test(value)) return value;
  return undefined;
}

/** 只放行 http(s)：简介是别人写的，`steam://` / `file://` 一律不当链接 */
function safeUrl(raw: string): string | undefined {
  const url = raw.trim().replace(/^"|"$/g, "");
  return /^https?:\/\//i.test(url) ? url : undefined;
}

/** 拆 `[b]` `[url=…]` `/h1` 这类标签；返回值不带方括号 */
function readTag(src: string, at: number): { tag: string; end: number } | null {
  if (src[at] !== "[") return null;
  const close = src.indexOf("]", at + 1);
  if (close < 0) return null;
  // BBCode 标签里不会有换行，跨行了说明是正文里的方括号
  const inner = src.slice(at + 1, close);
  if (inner.includes("\n") || inner.length > 200) return null;
  return { tag: inner, end: close + 1 };
}

/**
 * 裸地址：作者经常直接把链接贴进正文（`Where to post: https://…`），既不加 `[url]`
 * 也没有任何标签——Steam 网页端是前端脚本把它变成链接的。我们按纯文本渲染，
 * 界面上就是一串点不动的字（`3705096470` 整段简介全栽在这儿）。
 *
 * 遇到空白、尖括号、引号和中日文标点就断，结尾的英文标点另行剥掉。
 */
const BARE_URL_RE = /https?:\/\/[^\s<>"'`，。、；：！？（）《》「」『』【】]+/gi;
/** 地址尾巴上的句号逗号不能并进链接（`see https://x.com/a.`） */
const BARE_URL_TAIL_RE = /[.,;:!?)\]}>'"]+$/;

function pushText(spans: DescSpan[], text: string, style: Style) {
  if (!text) return;

  /** 落一个片段；和上一段同格式就合并，免得一行字被切成几十段 */
  const emit = (chunk: string, url?: string) => {
    if (!chunk) return;
    const last = spans[spans.length - 1];
    const same =
      last &&
      last.url === url &&
      !!last.bold === !!style.bold &&
      !!last.italic === !!style.italic &&
      !!last.underline === !!style.underline &&
      !!last.strike === !!style.strike &&
      last.color === style.color;
    if (same) {
      last.text += chunk;
      return;
    }
    const span: DescSpan = { text: chunk };
    if (url) span.url = url;
    if (style.bold) span.bold = true;
    if (style.italic) span.italic = true;
    if (style.underline) span.underline = true;
    if (style.strike) span.strike = true;
    if (style.color) span.color = style.color;
    spans.push(span);
  };

  // 已经在 `[url]` 里的文字不再二次切分，保持作者给的链接文字
  if (style.url) {
    emit(text, style.url);
    return;
  }

  let last = 0;
  BARE_URL_RE.lastIndex = 0;
  for (let m = BARE_URL_RE.exec(text); m; m = BARE_URL_RE.exec(text)) {
    const raw = m[0].replace(BARE_URL_TAIL_RE, "");
    if (!raw) continue;
    if (m.index > last) emit(text.slice(last, m.index));
    emit(raw, raw);
    // 被剥掉的标点（`.` 之类）要留在正文里，下一轮从那里继续扫
    last = m.index + raw.length;
    BARE_URL_RE.lastIndex = last;
  }
  if (last > 0) {
    if (last < text.length) emit(text.slice(last));
    return;
  }
  emit(text);
}

/** 解析一行正文里的内联标签 */
function parseInline(line: string, base: Style): DescSpan[] {
  const spans: DescSpan[] = [];
  const stack: { tag: string; style: Style }[] = [];
  let style: Style = { ...base };
  let text = "";
  let i = 0;

  const flush = () => {
    pushText(spans, text, style);
    text = "";
  };

  while (i < line.length) {
    const tag = readTag(line, i);
    if (!tag) {
      text += line[i];
      i += 1;
      continue;
    }
    i = tag.end;
    const raw = tag.tag.trim();
    const lower = raw.toLowerCase();

    if (lower === "noparse" || lower === "code") {
      // `[code]` 里的内容原样保留到对应的闭合标签
      const closeTag = `[/${lower}]`;
      const close = line.toLowerCase().indexOf(closeTag, i);
      const body = close < 0 ? line.slice(i) : line.slice(i, close);
      if (lower === "code") {
        // 代码块在行级处理（见 parseBbcode），这里只把内容当纯文本
        flush();
        spans.push({ text: body });
      } else {
        text += body;
      }
      i = close < 0 ? line.length : close + closeTag.length;
      continue;
    }

    if (lower.startsWith("/")) {
      const name = lower.slice(1);
      // 弹出到最近的同名标签（作者偶尔会漏写闭合，不能因此丢掉整行）
      for (let k = stack.length - 1; k >= 0; k -= 1) {
        if (stack[k].tag === name) {
          flush();
          style = stack[k].style;
          stack.length = k;
          break;
        }
      }
      continue;
    }

    const [name, value] = (() => {
      const eq = raw.indexOf("=");
      return eq < 0
        ? [lower, ""]
        : [raw.slice(0, eq).toLowerCase(), raw.slice(eq + 1).trim().replace(/^"|"$/g, "")];
    })();

    if (["b", "i", "u", "s", "strike", "color", "url"].includes(name)) {
      // `[url]地址[/url]` 不带参数时，正文本身就是地址
      if (name === "url" && !value) {
        const closeAt = line.toLowerCase().indexOf("[/url]", i);
        const body = closeAt < 0 ? "" : line.slice(i, closeAt);
        const href = safeUrl(body);
        if (href) {
          flush();
          pushText(spans, body, { ...style, url: href });
          i = closeAt + 6;
          continue;
        }
      }
      flush();
      stack.push({ tag: name, style });
      const next: Style = { ...style };
      if (name === "b") next.bold = true;
      else if (name === "i") next.italic = true;
      else if (name === "u") next.underline = true;
      else if (name === "s" || name === "strike") next.strike = true;
      else if (name === "color") next.color = safeColor(value);
      else if (name === "url") next.url = safeUrl(value);
      style = next;
      continue;
    }

    // 其余标签（`[list]` `[table]` `[size]` `[video]` …）在这里没有内联意义，
    // 直接吃掉标签本身、保留正文——总比把 `[size=4]` 原样显示出来强
  }
  flush();
  return spans;
}

/**
 * 纯文本简介兜底：把裸地址切成「文字 + 链接」的分段。
 *
 * 用在没有分段数据的地方（老缓存的库条目、收藏快照、接口只给了纯文本）。
 * 规则和 `pushText` 完全一致，意图只有一条：**作者贴的地址得点得动**。
 */
export function linkifyText(text: string): DescSeg[] {
  const out: DescSeg[] = [];
  const src = text ?? "";
  let last = 0;
  BARE_URL_RE.lastIndex = 0;
  for (let m = BARE_URL_RE.exec(src); m; m = BARE_URL_RE.exec(src)) {
    const raw = m[0].replace(BARE_URL_TAIL_RE, "");
    if (!raw) continue;
    if (m.index > last) out.push({ text: src.slice(last, m.index), url: null });
    out.push({ text: raw, url: raw });
    last = m.index + raw.length;
    BARE_URL_RE.lastIndex = last;
  }
  if (!out.length) return [{ text: src, url: null }];
  if (last < src.length) out.push({ text: src.slice(last), url: null });
  return out;
}

/** 判断一行里是否有标题标签，返回标题级别 */
function headingLevel(line: string): 1 | 2 | 3 | null {
  const lower = line.toLowerCase();
  if (lower.includes("[h1]") || lower.includes("[/h1]")) return 1;
  if (lower.includes("[h2]") || lower.includes("[/h2]")) return 2;
  if (lower.includes("[h3]") || lower.includes("[/h3]")) return 3;
  return null;
}

/**
 * BBCode 原文 → 渲染块。
 *
 * 按**行**切块是刻意的：工坊作者就是一行一行写的，Steam 也是把换行渲染成 `<br>`。
 * 按字符流做完整语法树不仅没必要，遇到写坏的标签还容易把整段吞掉。
 */
export function parseBbcode(src: string): DescBlock[] {
  const blocks: DescBlock[] = [];
  const text = src.replace(/\r\n?/g, "\n");
  let listDepth = 0;
  let blank = false;

  const pushBlank = () => {
    if (!blocks.length || blank) return;
    blocks.push({ kind: "p", spans: [] });
    blank = true;
  };

  for (const rawLine of text.split("\n")) {
    let line = rawLine.trimEnd();
    const lowerLine = line.toLowerCase();

    // `[list]` / `[/list]` 只影响缩进
    if (lowerLine.includes("[list")) listDepth += 1;
    if (lowerLine.includes("[/list]")) listDepth = Math.max(0, listDepth - 1);

    if (!line.trim()) {
      pushBlank();
      continue;
    }

    // 分隔线
    if (/^\[hr\]$/i.test(line.trim()) || lowerLine.includes("[hr]")) {
      line = line.replace(/\[hr\]/gi, "");
      blocks.push({ kind: "hr", spans: [] });
      blank = false;
      if (!line.trim()) continue;
    }

    // 整行就是一张图
    const img = /^\[img\](.*?)\[\/img\]$/i.exec(line.trim());
    if (img) {
      blocks.push({ kind: "img", spans: [], url: img[1].trim() });
      blank = false;
      continue;
    }

    // 图片夹在正文里：Steam 上「图可点」最常见的是 `[url=图][img]图[/img][/url]`，
    // 外层那圈 url 会让整行退化成一条指向图片的链接（简介里就只剩个蓝字）。
    // 先把外层剥掉，再把图拆成独立块，图前后残留的文字各自成段。
    const unwrapped = line.replace(
      /\[url=[^\]]*\]\s*(\[img\][^\]]*?\[\/img\])\s*\[\/url\]/gi,
      "$1",
    );
    if (/\[img\]/i.test(unwrapped)) {
      line = unwrapped;
      const parts = line.split(/\[img\]([^\]]+)\[\/img\]/i);
      for (let idx = 0; idx < parts.length; idx += 1) {
        if (idx % 2 === 1) {
          const url = safeUrl(parts[idx]);
          // 图床以外（或写坏了）的地址不画成图，按普通链接留在原文里
          if (url) blocks.push({ kind: "img", spans: [], url });
          else if (parts[idx].trim()) blocks.push({ kind: "p", spans: [{ text: parts[idx].trim() }] });
        } else if (parts[idx].trim()) {
          blocks.push({ kind: "p", spans: parseInline(parts[idx], {}) });
        }
      }
      blank = false;
      continue;
    }

    // 行首的 `[*]`：一个列表项；一行里写了多个 `[*]` 的也拆开
    if (/^\s*\[\*\]/.test(line)) {
      const parts = line.split(/\[\*\]/).map((p) => p.replace(/\[\/\*\]/g, "").trim());
      for (const part of parts) {
        if (!part) continue;
        blocks.push({
          kind: "li",
          spans: parseInline(part, {}),
          level: Math.max(0, listDepth - 1),
        });
      }
      blank = false;
      continue;
    }

    const level = headingLevel(line);
    if (level) {
      const spans = parseInline(line, {});
      if (spans.length) {
        blocks.push({ kind: (`h${level}` as BlockKind), spans });
        blank = false;
      }
      continue;
    }

    // 引用块
    if (/^\[quote[^\]]*\]/i.test(line)) {
      const stripped = line.replace(/\[quote[^\]]*\]/gi, "").replace(/\[\/quote\]/gi, "");
      const spans = parseInline(stripped, {});
      if (spans.length) {
        blocks.push({ kind: "quote", spans });
        blank = false;
      }
      continue;
    }

    const spans = parseInline(line, {});
    if (!spans.length) continue;
    blocks.push({ kind: "p", spans });
    blank = false;
  }

  // 结尾的空行和连续空行都没意义
  while (blocks.length && blocks[blocks.length - 1].kind === "p" && !blocks[blocks.length - 1].spans.length) {
    blocks.pop();
  }
  return blocks;
}
