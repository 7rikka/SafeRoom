import { ref } from "vue";
import { api, toMessage } from "@/api";
import type { CoverFit, CoverFitMode, CoverFitSlot, Settings } from "@/types";
import { useToast } from "@/composables/useToast";

/**
 * 封面填充方式：工坊 / MOD 卡片 / 表格行 / 详情抽屉各一份。
 *
 * 和 `usePageMotion` 一个路子：把选择写到 `<html>` 上的 CSS 变量，各处封面的
 * 样式里写 `object-fit: var(--fit-card, contain)` —— 变量写了就覆盖，没写就落到
 * 各组件自己的默认值。所以 `auto` 的实现就是「把变量删掉」，不用在这层知道
 * 每个位置原本是 cover 还是 contain。
 *
 * 四个位置共用一套取值，但默认观感各不相同（表格行 34px 小方框只能裁，
 * 卡片 16:9 的格子适合整张露出），所以默认一律 `auto`，一个都不动。
 */

export interface CoverFitOption {
  key: CoverFitMode;
  label: string;
  hint: string;
}

export const COVER_FIT_OPTIONS: CoverFitOption[] = [
  { key: "auto", label: "自动", hint: "各处按自己的默认来" },
  { key: "cover", label: "裁切填满", hint: "铺满格子，切掉多出来的边" },
  { key: "contain", label: "完整显示", hint: "整张看全，比例不合就留底色" },
];

export interface CoverFitTarget {
  key: CoverFitSlot;
  label: string;
  /** `auto` 时实际是什么效果，写清楚免得用户以为「自动」= 什么都不做 */
  autoHint: string;
  /** 值不值得提示的一句话（有的位置小格子裁切无所谓） */
  note?: string;
}

export const COVER_FIT_TARGETS: CoverFitTarget[] = [
  {
    key: "workshop",
    label: "创意工坊物品封面",
    autoHint: "自动 = 方图整张显示（背后垫模糊图），其它比例裁切",
  },
  {
    key: "card",
    label: "MOD 卡片封面",
    autoHint: "自动 = 16:9 格子里整张显示",
    note: "大卡片和缩略图两档共用这一个设置。",
  },
  {
    key: "row",
    label: "表格 / 列表行封面",
    autoHint: "自动 = 34×34 小方框里裁切",
    note: "格子很小，「完整显示」会让大部分封面只剩中间一条。",
  },
  {
    key: "detail",
    label: "MOD 详情抽屉封面",
    autoHint: "自动 = 16:9 大图裁切填满",
  },
];

/** 变量名和组件里的 `var(--fit-…)` 一一对应 */
const VARS: Record<CoverFitSlot, string> = {
  workshop: "--fit-workshop",
  card: "--fit-card",
  row: "--fit-row",
  detail: "--fit-detail",
};

const DEFAULT_FIT: CoverFit = { workshop: "auto", card: "auto", row: "auto", detail: "auto" };

const fit = ref<CoverFit>({ ...DEFAULT_FIT });

/** 把当前四项写到 `<html>`：`auto` 就删掉变量，交回组件自己的默认规则 */
function paint() {
  const root = document.documentElement;
  for (const slot of Object.keys(VARS) as CoverFitSlot[]) {
    const mode = fit.value[slot] ?? "auto";
    if (mode === "auto") root.style.removeProperty(VARS[slot]);
    else root.style.setProperty(VARS[slot], mode);
  }
}

// 模块一加载就写一次（默认全 auto，等于清空），避免上一位用户留下的变量残留
paint();

function pick(value: unknown): CoverFitMode {
  return COVER_FIT_OPTIONS.some((item) => item.key === value) ? (value as CoverFitMode) : "auto";
}

function normalize(raw: Partial<CoverFit> | null | undefined): CoverFit {
  return {
    workshop: pick(raw?.workshop),
    card: pick(raw?.card),
    row: pick(raw?.row),
    detail: pick(raw?.detail),
  };
}

/** 启动读到配置后同步一次（`useLibrary.applySettings` 里调） */
export function initCoverFit(settings: Partial<Settings> | null | undefined) {
  fit.value = normalize(settings?.coverFit);
  paint();
}

export function useCoverFit() {
  const toast = useToast();

  /**
   * 改某一个位置的填充方式。
   *
   * 先写本地再发请求：切完立刻能看到封面变化，而不是等一个来回。
   * 失败就把刚改的那项退回去，并提示。
   */
  async function setCoverFit(slot: CoverFitSlot, mode: CoverFitMode) {
    const previous = fit.value;
    fit.value = { ...previous, [slot]: mode };
    paint();
    try {
      const saved = await api.setCoverFit(slot, mode);
      fit.value = normalize(saved.coverFit);
      paint();
      return saved;
    } catch (err) {
      fit.value = previous;
      paint();
      toast.error(toMessage(err));
      return null;
    }
  }

  return { coverFit: fit, setCoverFit };
}
