import type { VerifySteps } from "@/types";

/**
 * 「校验」到底做哪几件事 —— **唯一来源**。
 *
 * 设置页右侧的说明文字、点「校验全部 MOD」弹出的勾选窗口，都读这一份，
 * 免得两个地方各写一套、改了一边忘了另一边（以前文案的顺序就是错的：
 * 写的是「解析 → 工坊 → 版本 → sha1 → 路径 → 封面」，实际执行顺序不是这样）。
 *
 * 顺序就是 `commands::mod_verify` 里的真实执行顺序，不能随便调：
 * - 包结构 / sha1 必须排在「查工坊 + 比对版本」之后，否则读的是马上要被
 *   下载器替换掉的旧文件，算出来的指纹隔一分钟就过期；
 * - 封面和版本比对在代码里是并发的（各走各的网络），但对外按「版本在前」讲，
 *   因为只有先发现有新版，用户才关心封面是不是也跟着换了。
 */
export type VerifyStepKey = keyof VerifySteps;

export interface VerifyStepDef {
  key: VerifyStepKey;
  /** 说明文字里的小标题 */
  title: string;
  /** 进度/结果里用的短名（两个字） */
  short: string;
  detail: string;
  /** 要走网络：关掉代理就连不上，勾了会明显变慢 */
  network?: boolean;
  /** 依赖另一项：那项没勾，这项也没得做 */
  need?: VerifyStepKey;
}

export const VERIFY_STEPS: VerifyStepDef[] = [
  {
    key: "workshop",
    title: "查工坊数据",
    short: "工坊",
    network: true,
    detail:
      "接口取版本、订阅/收藏数、标签、直链，同时抓网页里的中文标题与简介；拿到后重写进 meta.json。",
  },
  {
    key: "version",
    title: "比对版本",
    short: "版本",
    need: "workshop",
    detail:
      "本地记的「这份对应工坊哪一版」和工坊现值比大小；有新版就加入下载队列，旧文件留成 _v1.vpk 备查。",
  },
  {
    key: "cover",
    title: "同步封面",
    short: "封面",
    network: true,
    detail:
      "只有预览图地址变过才真去比字节；本地缺图、工坊换了图时按 <MOD id>.jpg 补一张。",
  },
  {
    key: "paths",
    title: "解析 vpk、记录包内路径并质检",
    short: "包内路径",
    detail:
      "直接读文件、不走扫描缓存，只解目录树不解压；顺手算内容标签，并按同一棵树判质检（装进去会不会生效）。包坏了或被手动换过会当场报错，同时记成「装了不生效」。",
  },
  {
    key: "sha1",
    title: "重算 sha1",
    short: "sha1",
    detail:
      "整份 vpk 读一遍，和上次记的比；不一致说明文件被覆盖过，会一并清掉上一版的拆包分析缓存。",
  },
];

/** 最后一步不给人取消：算完不写盘，等于白跑一遍 */
export const VERIFY_ALWAYS =
  "全部走完才写 meta.json；中途哪一步出错，磁盘上还是上一份记录，不会留半份。";

export function allSteps(): VerifySteps {
  return { workshop: true, version: true, cover: true, paths: true, sha1: true };
}

/** 勾了几项（用来判断「是不是整套」） */
export function stepCount(steps: VerifySteps): number {
  return VERIFY_STEPS.filter((s) => steps[s.key]).length;
}

export function isEveryStep(steps: VerifySteps): boolean {
  return stepCount(steps) === VERIFY_STEPS.length;
}

/** 「工坊数据、封面」这种短名串，给结果提示用 */
export function stepNames(steps: VerifySteps): string[] {
  return VERIFY_STEPS.filter((s) => steps[s.key]).map((s) => s.short);
}

/** 依赖项没勾时自动跟着取消（工坊数据都不查，就没有「工坊现值」可比） */
export function normalizeSteps(next: VerifySteps): VerifySteps {
  const out = { ...next };
  for (const s of VERIFY_STEPS) {
    if (s.need && !out[s.need]) out[s.key] = false;
  }
  return out;
}

const KEY = "l4d2.verifySteps";

/** 上次勾的那套（默认全勾，等于以前的行为） */
export function loadSteps(): VerifySteps {
  const base = allSteps();
  try {
    const raw = localStorage.getItem(KEY);
    if (!raw) return base;
    const saved = JSON.parse(raw) as Partial<VerifySteps>;
    for (const s of VERIFY_STEPS) {
      if (typeof saved[s.key] === "boolean") base[s.key] = saved[s.key] as boolean;
    }
    return normalizeSteps(base);
  } catch {
    return base;
  }
}

export function saveSteps(steps: VerifySteps) {
  try {
    localStorage.setItem(KEY, JSON.stringify(steps));
  } catch {
    /* 存不了就下次再问一遍，不影响这一轮 */
  }
}
