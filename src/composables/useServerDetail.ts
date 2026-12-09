import { computed, ref, type Ref } from "vue";
import { api, toMessage } from "@/api";
import type { ServerDetail, Settings } from "@/types";
import { useLibrary } from "./useLibrary";
import { useToast } from "./useToast";

/**
 * 服务器详情（基础信息 + 服内玩家）的全局状态。
 *
 * 抽屉挂在 `App.vue` 上，工具箱只是「点行」的一方。以前这份状态留在
 * `ToolboxView` 里：切个页签就把它连同刚查到的玩家列表一起卸载，回来得重新点；
 * 想从别处（首页、收藏、以后的服务器卡片）打开也没有入口。
 *
 * 查询失败时**不清空抽屉**，只把原因记在 `error` 里：A2S 查询本来就不稳，
 * 高延迟的服经常超时，抽屉闪一下就没了会让人以为程序挂了。
 */

const detail = ref<ServerDetail | null>(null);
const loading = ref(false);
/** 上一次查询失败的原因（`null` = 没出错） */
const error = ref<string | null>(null);
/** 最近一次请求的地址：详情为空时「重新查询」还得知道要查谁 */
const addr = ref("");

/** useLibrary 里的 settings 是应用级单例，这里懒取一次，避免模块初始化顺序问题 */
let librarySettings: Ref<Settings | null> | null = null;
function settingsRef(): Ref<Settings | null> {
  if (!librarySettings) librarySettings = useLibrary().settings;
  return librarySettings;
}

/** 打开某台服务器的详情；同一个地址重复点会重查一次（玩家进出很快） */
async function open(target: string) {
  const server = (target ?? "").trim();
  if (!server) return;
  addr.value = server;
  loading.value = true;
  error.value = null;
  detail.value = null;
  try {
    detail.value = await api.serverDetail(server);
  } catch (err) {
    error.value = toMessage(err);
  } finally {
    loading.value = false;
  }
}

function close() {
  detail.value = null;
  loading.value = false;
  error.value = null;
  addr.value = "";
}

/** 刷新当前这台（失败状态下按上次的地址重试） */
async function refresh() {
  const target = detail.value?.info.addr || addr.value;
  if (target) await open(target);
}

/** 当前这台是否已收藏。收藏是地址数组，存在 settings 里，行内星标和抽屉共用 */
const favorite = computed(() => {
  const server = detail.value?.info.addr;
  if (!server) return false;
  return (settingsRef().value?.favoriteServers ?? []).includes(server);
});

async function toggleFavorite() {
  const server = detail.value?.info.addr || addr.value;
  if (!server) return;
  try {
    const list = await api.toggleFavorite(server);
    const settings = settingsRef();
    if (settings.value) {
      settings.value = { ...settings.value, favoriteServers: list };
    }
  } catch (err) {
    useToast().error(toMessage(err));
  }
}

/** 通过 Steam 进服（`steam://connect/...`），和工具箱里的「进服」「直连」同一条路 */
async function connect(server: string) {
  try {
    await api.connectServer(server);
    useToast().success(`正在通过 Steam 连接 ${server}…`);
  } catch (err) {
    useToast().error(toMessage(err));
  }
}

export function useServerDetail() {
  return {
    detail,
    loading,
    error,
    addr,
    favorite,
    open,
    close,
    refresh,
    toggleFavorite,
    connect,
    /** 抽屉开着没（看得见 loading / 详情 / 失败说明任意一项） */
    visible: computed(() => !!detail.value || loading.value || !!error.value),
  };
}
