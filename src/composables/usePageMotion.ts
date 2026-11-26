import { computed, ref } from "vue";
import { api, toMessage } from "@/api";
import type { PageMotionEase, PageMotionEffect, Settings } from "@/types";
import { useToast } from "@/composables/useToast";

/**
 * 切页动画：效果 / 时长 / 缓动。
 *
 * 实际播动画的是 `src/styles/page-motion.css`，这里只负责把三项选择写到
 * `<html>` 上（`data-page-motion` + 两个 CSS 变量），以及存盘。
 *
 * 为什么写 `<html>` 而不是 `<main>`：设置页那个预览框在 `main` 里面，
 * 规则写成 `:root[data-page-motion="…"] .page-enter-from` 才能同时命中
 * 真页面和预览框——一份实现，两处使用。
 */

export interface MotionEffectOption {
  key: PageMotionEffect;
  label: string;
  hint: string;
}

export const MOTION_EFFECTS: MotionEffectOption[] = [
  { key: "parallax", label: "视差推进", hint: "从侧面推进，有纵深" },
  { key: "rise", label: "上浮淡入", hint: "轻轻往上浮，最克制" },
  { key: "scale", label: "缩放落定", hint: "像一张纸落到桌上" },
  { key: "blur", label: "模糊消散", hint: "从虚化里对出来" },
  { key: "wipe", label: "遮罩擦入", hint: "像翻页一样摆出来" },
];

export interface MotionEaseOption {
  key: PageMotionEase;
  label: string;
  hint: string;
}

export const MOTION_EASES: MotionEaseOption[] = [
  { key: "standard", label: "标准", hint: "起得快、收得稳" },
  { key: "soft", label: "柔和", hint: "起步收着，尾巴长" },
  { key: "decel", label: "快出慢收", hint: "一下出去，慢慢停" },
  { key: "spring", label: "轻回弹", hint: "过一点再回位" },
];

/** 和 CSS 里那份默认值保持一致；改动时两边一起改 */
const EASE_CURVES: Record<PageMotionEase, string> = {
  standard: "cubic-bezier(0.22, 0.61, 0.36, 1)",
  soft: "cubic-bezier(0.4, 0, 0.2, 1)",
  decel: "cubic-bezier(0.16, 1, 0.3, 1)",
  spring: "cubic-bezier(0.34, 1.4, 0.64, 1)",
};

export const MOTION_MS_MIN = 100;
export const MOTION_MS_MAX = 600;

const effect = ref<PageMotionEffect>("scale");
const ms = ref(260);
const ease = ref<PageMotionEase>("standard");

/** 每个预览层上一次的收尾动作（帧回调 / 定时器）；连点时先执行旧的，避免互相打架 */
const cleanups = new WeakMap<HTMLElement, () => void>();

// 模块一加载就先把默认值写到 <html> 上：读配置是异步的，这段时间里
// 没有 `data-page-motion` 属性，切页会「什么动画都不播」地闪一下。
paint();

/** 把当前三项写到 `<html>`：类名切效果，变量给时长和曲线 */
function paint() {
  const root = document.documentElement;
  root.dataset.pageMotion = effect.value;
  root.style.setProperty("--page-ms", `${ms.value}ms`);
  root.style.setProperty("--page-ease", EASE_CURVES[ease.value] ?? EASE_CURVES.standard);
}

function pickEffect(value: unknown): PageMotionEffect {
  return MOTION_EFFECTS.some((item) => item.key === value)
    ? (value as PageMotionEffect)
    : "scale";
}

function pickEase(value: unknown): PageMotionEase {
  return MOTION_EASES.some((item) => item.key === value) ? (value as PageMotionEase) : "standard";
}

function pickMs(value: unknown): number {
  const n = typeof value === "number" ? value : Number(value);
  if (!Number.isFinite(n)) return 260;
  return Math.min(MOTION_MS_MAX, Math.max(MOTION_MS_MIN, Math.round(n)));
}

/** 启动读到配置后同步一次（`useLibrary.init` 里调） */
export function initPageMotion(settings: Partial<Settings> | null | undefined) {
  effect.value = pickEffect(settings?.pageMotion);
  ms.value = pickMs(settings?.pageMotionMs);
  ease.value = pickEase(settings?.pageMotionEase);
  paint();
}

/**
 * 预览：在给定的盒子里把「新页进场」播一遍。
 *
 * 用的是和真页面完全相同的类名，所以预览看到什么、切页就是什么。
 * 盒子自己要是 `position: relative; overflow: hidden`，进场层是 absolute inset:0。
 */
export function replayPageMotion(box: HTMLElement | null): void {
  if (!box) return;
  const layer = box.firstElementChild as HTMLElement | null;
  if (!layer) return;

  // 连点两次时先把上一轮停掉：旧的 timeout 会在新动画播到一半时把 active 摘掉
  cleanups.get(layer)?.();

  layer.classList.remove("page-enter-active", "page-enter-from");
  // 强制结算一次样式，否则连着点两下「预览」时类名没变化、过渡不会重播
  void layer.offsetWidth;

  /*
   * 三个类必须**分三步**加，顺序不能换：
   *
   * 1. 先只贴 `page-enter-from`：这时还没有 `transition-property`，浏览器把元素
   *    直接落到起点（scale 0.982 / opacity 0），不会播任何东西。
   * 2. 再贴 `page-enter-active`：只是打开过渡属性，值没变，依然不播。
   * 3. 下一帧摘掉 `from`：这是唯一一次「值变化」，过渡从起点正着走到终点。
   *
   * 反例（以前的写法）：两个类一起贴。浏览器会把「当前最终态 → 起点」当成一次
   * 过渡开始播，紧接着摘掉 `from` 又把它取消——净效果是点了预览什么都没发生。
   */
  layer.classList.add("page-enter-from");
  void layer.offsetWidth;
  layer.classList.add("page-enter-active");
  void layer.offsetWidth;

  let started = false;
  const start = () => {
    if (started) return;
    started = true;
    layer.classList.remove("page-enter-from");
  };
  let raf1 = 0;
  let raf2 = 0;
  // 双 rAF：单层的话回调跑在这一帧的样式计算之前，等于立刻把起点删了
  raf1 = requestAnimationFrame(() => {
    raf2 = requestAnimationFrame(start);
  });
  // 窗口被遮住 / 最小化时 rAF 会暂停，光靠它会让起点永远留在身上（预览一片空白）
  const fallback = window.setTimeout(start, 80);

  const finish = window.setTimeout(() => {
    layer.classList.remove("page-enter-active");
    layer.classList.remove("page-enter-from");
    cleanups.delete(layer);
  }, ms.value + 120);

  cleanups.set(layer, () => {
    cancelAnimationFrame(raf1);
    cancelAnimationFrame(raf2);
    clearTimeout(fallback);
    clearTimeout(finish);
    layer.classList.remove("page-enter-active", "page-enter-from");
  });
}

export function usePageMotion() {
  const toast = useToast();
  const saving = ref(false);

  const effectLabel = computed(
    () => MOTION_EFFECTS.find((item) => item.key === effect.value)?.label ?? "缩放落定",
  );
  const easeLabel = computed(
    () => MOTION_EASES.find((item) => item.key === ease.value)?.label ?? "标准",
  );

  /**
   * 落盘。三项一起写：分三次会出现「时长改了、曲线还是旧的」那种中间态，
   * 而预览已经按新值播过了。
   */
  async function save(next?: {
    effect?: PageMotionEffect;
    ms?: number;
    ease?: PageMotionEase;
  }) {
    if (next?.effect) effect.value = next.effect;
    if (next?.ms != null) ms.value = pickMs(next.ms);
    if (next?.ease) ease.value = next.ease;
    paint();
    saving.value = true;
    try {
      await api.setPageMotion(effect.value, ms.value, ease.value);
    } catch (err) {
      toast.error(toMessage(err));
    } finally {
      saving.value = false;
    }
  }

  /**
   * 拖时长滑杆时只改本地、不落盘：一次拖动会发几十个事件，
   * 存盘等松手（`@change`）时再调 `save()`。
   */
  function previewMs(value: number) {
    ms.value = pickMs(value);
    paint();
  }

  return {
    effect,
    ms,
    ease,
    saving,
    effectLabel,
    easeLabel,
    setEffect: (key: PageMotionEffect) => save({ effect: key }),
    setEase: (key: PageMotionEase) => save({ ease: key }),
    previewMs,
    saveMs: () => save(),
    /** 设置页的「预览」按钮 */
    replay: (box: HTMLElement | null) => replayPageMotion(box),
  };
}
