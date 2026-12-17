import { ref } from "vue";
import { api, toMessage } from "@/api";
import type { CoverFit, CoverFitMode, CoverFitSlot, Settings } from "@/types";
import { useToast } from "@/composables/useToast";

/**
 * 封面填充方式：工坊 / MOD 卡片 / 表格行 / 详情抽屉各一份，每个位置都只有两种。
 *
 * 把选择写到 `<html>` 上的 CSS 变量，各处封面的样式里写
 * `object-fit: var(--fit-card, contain)`；同时把取值挂到 `data-fit-*` 属性上，
 * 工坊封面的「完整显示」靠 `:root[data-fit-workshop="contain"]` 给封面框垫模糊底图。
 *
 * 四个位置的默认值沿用改版前「自动」时各自的观感：工坊裁切、卡片完整、
 * 表格行裁切、详情抽屉裁切。
 */

export interface CoverFitOption {
  key: CoverFitMode;
  label: string;
  hint: string;
}

export const COVER_FIT_OPTIONS: CoverFitOption[] = [
  { key: "cover", label: "裁切填满", hint: "铺满格子，切掉多出来的边" },
  { key: "contain", label: "完整显示", hint: "整张看全；工坊封面垫模糊底图，其它位置留底色" },
];

export interface CoverFitTarget {
  key: CoverFitSlot;
  label: string;
  /** 这个位置的特点 / 完整显示时的具体表现 */
  desc: string;
  /** 该位置的默认取值（旧配置里的 `auto` 也按它迁移） */
  fallback: CoverFitMode;
}

export const COVER_FIT_TARGETS: CoverFitTarget[] = [
  {
    key: "workshop",
    label: "创意工坊物品封面",
    desc: "完整显示时背后垫同一张图的模糊底图",
    fallback: "cover",
  },
  {
    key: "card",
    label: "MOD 卡片封面",
    desc: "大卡片和缩略图两档共用这一个设置",
    fallback: "contain",
  },
  {
    key: "row",
    label: "表格 / 列表行封面",
    desc: "格子只有 34×34，完整显示会让大部分封面只剩中间一条",
    fallback: "cover",
  },
  {
    key: "detail",
    label: "MOD 详情抽屉封面",
    desc: "抽屉顶部 16:9 大图",
    fallback: "cover",
  },
];

/** 变量名和组件里的 `var(--fit-…)` 一一对应 */
const VARS: Record<CoverFitSlot, string> = {
  workshop: "--fit-workshop",
  card: "--fit-card",
  row: "--fit-row",
  detail: "--fit-detail",
};

/** 同步到 `<html>` 的 data 属性名，给需要按取值换样式的 CSS 用 */
const DATA_ATTR: Record<CoverFitSlot, string> = {
  workshop: "fitWorkshop",
  card: "fitCard",
  row: "fitRow",
  detail: "fitDetail",
};

const DEFAULT_FIT: CoverFit = { workshop: "cover", card: "contain", row: "cover", detail: "cover" };

const fit = ref<CoverFit>({ ...DEFAULT_FIT });

/** 把当前四项写到 `<html>`：CSS 变量管 object-fit，data 属性管模糊底图这类分支样式 */
function paint() {
  const root = document.documentElement;
  for (const slot of Object.keys(VARS) as CoverFitSlot[]) {
    const mode = fit.value[slot] ?? DEFAULT_FIT[slot];
    root.style.setProperty(VARS[slot], mode);
    root.dataset[DATA_ATTR[slot]] = mode;
  }
}

// 模块一加载就写一次，避免上一位用户留下的变量残留
paint();

function pick(value: unknown, fallback: CoverFitMode): CoverFitMode {
  return COVER_FIT_OPTIONS.some((item) => item.key === value) ? (value as CoverFitMode) : fallback;
}

function normalize(raw: Partial<CoverFit> | null | undefined): CoverFit {
  const out = {} as CoverFit;
  for (const target of COVER_FIT_TARGETS) {
    out[target.key] = pick(raw?.[target.key], target.fallback);
  }
  return out;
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
