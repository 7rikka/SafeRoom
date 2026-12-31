import { computed, ref } from "vue";
import { listen } from "@tauri-apps/api/event";
import { api, IS_TAURI, toMessage } from "@/api";
import type { Settings, UpdateCheck, UpdatePrefs, UpdateProgress } from "@/types";
import { useToast } from "./useToast";

/**
 * 在线更新的全部前端状态（模块级单例）。
 *
 * 分两个界面用：`UpdateDialog`（发现有新版本时的弹窗）和 `UpdateBanner`
 * （下载进度常驻右下角）。状态放这里，是为了让用户在下载途中切页面、
 * 甚至关掉弹窗，进度条也还在。
 */

const prefs = ref<UpdatePrefs>({ channel: "stable", autoCheck: true, url: "", line: "" });
/** 查到的新版本；null = 没有 / 还没查 */
const available = ref<UpdateCheck | null>(null);
const checking = ref(false);
/** 用户点过「稍后」的版本号：同一个版本不再弹窗打扰 */
const skipped = ref<string | null>(null);
const dialogOpen = ref(false);

const phase = ref<"idle" | "download" | "verify" | "done" | "error" | "installing">("idle");
const done = ref(0);
const total = ref(0);
const speed = ref(0);
const installerPath = ref<string | null>(null);
const error = ref("");
/**
 * 上一次「检查更新」为什么失败。
 *
 * 启动时的自动检查是静默的（断网、服务器没部署都不该弹 toast 打扰），但如果连
 * 「查没查到」都不留痕迹，用户看到的就是「检查更新」按钮点了没反应，或者一直
 * 以为自己在用最新版。这里存一句原因，交给设置页显示。
 */
const lastError = ref("");
/** 上次成功检查的时间戳（毫秒）；从没成功过就是 0 */
const lastCheckedAt = ref(0);

let samples: { t: number; b: number }[] = [];
let unlisten: (() => void) | null = null;
let listening: Promise<void> | null = null;

const percent = computed(() => {
  if (phase.value === "done") return 100;
  if (!total.value) return phase.value === "idle" ? 0 : 4;
  return Math.min(100, Math.round((done.value / total.value) * 100));
});

/** 剩余时间（秒）；速度还没测出来时是 null */
const eta = computed(() => {
  if (phase.value !== "download" || speed.value <= 0) return null;
  return Math.max(0, (total.value - done.value) / speed.value);
});

/**
 * 界面上显示的版本号。
 *
 * beta 频道的版本号统一带 `-beta` 后缀（`latest.json` 里也这么写），
 * 这样一眼就能分清手上这个是正式版还是测试版；服务端漏写后缀时这里补上。
 */
function versionLabel(version: string, channel = prefs.value.channel) {
  const raw = (version ?? "").trim();
  if (!raw) return "";
  if (channel !== "beta") return raw;
  return /-beta/i.test(raw) ? raw : `${raw}-beta`;
}

/** 下载中或刚下完：右下角常驻卡片是否显示 */
const bannerVisible = computed(
  () => phase.value === "download" || phase.value === "verify" || phase.value === "done" || phase.value === "error",
);

/**
 * 有新版本、但清单里没写 sha256。
 *
 * 后端的 `download` 会直接拒绝（没有摘要就没法确认「下到的确实是发布者那份」），
 * 但让用户点一下才看到错误太晚了：这里提前算出来，弹窗上把按钮禁掉并说清原因。
 */
const missingDigest = computed(
  () => Boolean(available.value?.newer) && !(available.value?.sha256 ?? "").trim(),
);

function ensureListener() {
  if (!IS_TAURI || listening) return listening;
  listening = listen<UpdateProgress>("update://progress", (event) => {
    const payload = event.payload;
    if (payload.phase === "download") {
      phase.value = "download";
      done.value = payload.done;
      total.value = payload.total || total.value;
      sample(payload.done);
    } else if (payload.phase === "verify") {
      phase.value = "verify";
      speed.value = 0;
    } else if (payload.phase === "done") {
      phase.value = "done";
      speed.value = 0;
      if (payload.path) installerPath.value = payload.path;
    }
  }).then((off) => {
    unlisten = off;
  });
  return listening;
}

/** 速度采样：取最近 2.5 秒的增量，比「总量/总时间」更能反映当前快慢 */
function sample(bytes: number) {
  const now = performance.now();
  samples.push({ t: now, b: bytes });
  while (samples.length > 2 && now - samples[0].t > 2500) samples.shift();
  const first = samples[0];
  const last = samples[samples.length - 1];
  const span = (last.t - first.t) / 1000;
  if (span < 0.3) return;
  const instant = Math.max(0, (last.b - first.b) / span);
  speed.value = speed.value > 0 ? speed.value * 0.6 + instant * 0.4 : instant;
}

export function useUpdate() {
  const toast = useToast();

  /** 启动时把设置里的偏好读进来 */
  function init(settings: Settings | null) {
    if (settings) {
      prefs.value = {
        channel: settings.updateChannel || "stable",
        autoCheck: settings.autoCheckUpdate ?? true,
        url: settings.updateUrl ?? "",
        line: settings.updateLine ?? "",
      };
    }
    void ensureListener();
  }

  /**
   * 查一次更新。`silent` 是启动时的自动检查：没有新版本就一声不吭，
   * 查不到（断网 / 地址错）也只在设置页显示，不弹 toast 打扰。
   */
  async function check(silent = false) {
    if (checking.value) return null;
    checking.value = true;
    try {
      const info = await api.updateCheck();
      available.value = info;
      lastError.value = "";
      lastCheckedAt.value = Date.now();
      if (info.newer && skipped.value !== info.latest) {
        dialogOpen.value = true;
      } else if (!info.newer && !silent) {
        toast.success(`已经是最新版本（${info.current}）`);
      }
      return info;
    } catch (err) {
      // 静默检查不弹 toast，但原因必须留下来：设置页要靠它说明「为什么没查到」
      lastError.value = toMessage(err);
      if (!silent) toast.error(lastError.value);
      return null;
    } finally {
      checking.value = false;
    }
  }

  /** 稍后再说：关掉弹窗，但右下角不会偷偷开始下载 */
  function dismiss() {
    dialogOpen.value = false;
    if (available.value) skipped.value = available.value.latest;
  }

  /** 开始下载安装包，进度走事件 */
  async function startDownload() {
    const info = available.value;
    if (!info || phase.value === "download") return;
    dialogOpen.value = false;
    error.value = "";
    installerPath.value = null;
    done.value = 0;
    total.value = info.size ?? 0;
    speed.value = 0;
    samples = [];
    phase.value = "download";
    await ensureListener();
    try {
      const path = await api.updateDownload(info.url, info.sha256 || null);
      installerPath.value = path;
      phase.value = "done";
      speed.value = 0;
      toast.success("更新包已下载完成，点右下角的「安装」即可");
    } catch (err) {
      error.value = toMessage(err);
      phase.value = "error";
      speed.value = 0;
      toast.error(error.value);
    }
  }

  /** 运行安装包（后端只认更新目录里的 exe/msi），随后程序会自己退出 */
  async function install() {
    if (!installerPath.value) return;
    try {
      phase.value = "installing";
      await api.updateInstall(installerPath.value);
    } catch (err) {
      error.value = toMessage(err);
      phase.value = "error";
      toast.error(error.value);
    }
  }

  /** 收起右下角卡片（下载中不给收，免得以为停了） */
  function hideBanner() {
    if (phase.value === "download" || phase.value === "verify") return;
    phase.value = "idle";
  }

  async function savePrefs(patch: { channel?: string; auto?: boolean; url?: string; line?: string }) {
    try {
      prefs.value = await api.updateSettingsSet(patch);
      return prefs.value;
    } catch (err) {
      toast.error(toMessage(err));
      return prefs.value;
    }
  }

  return {
    prefs,
    versionLabel,
    available,
    checking,
    dialogOpen,
    phase,
    done,
    total,
    speed,
    percent,
    eta,
    installerPath,
    error,
    lastError,
    lastCheckedAt,
    missingDigest,
    bannerVisible,
    init,
    check,
    dismiss,
    startDownload,
    install,
    hideBanner,
    savePrefs,
    openDialog: () => {
      if (available.value?.newer) dialogOpen.value = true;
    },
  };
}

/** 热更新 / 关窗时摘掉监听 */
export function disposeUpdateListener() {
  unlisten?.();
  unlisten = null;
  listening = null;
}
