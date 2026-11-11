<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref } from "vue";
import AppSidebar from "@/components/AppSidebar.vue";
import ApplyListDialog from "@/components/ApplyListDialog.vue";
import ConfirmDialog from "@/components/ConfirmDialog.vue";
import DropImport from "@/components/DropImport.vue";
import PromptDialog from "@/components/PromptDialog.vue";
import CreateLibraryDialog from "@/components/CreateLibraryDialog.vue";
import ModDetailDrawer from "@/components/ModDetailDrawer.vue";
import ToastHost from "@/components/ToastHost.vue";
import UpdateBanner from "@/components/UpdateBanner.vue";
import UpdateDialog from "@/components/UpdateDialog.vue";
import { api, onDeeplink } from "@/api";
import { useDownloads } from "@/composables/useDownloads";
import { useLibrary } from "@/composables/useLibrary";
import { useToast } from "@/composables/useToast";
import { useUpdate } from "@/composables/useUpdate";
import { isViewKey, startViewTab, type ToolboxTab } from "@/nav";
import type { DeeplinkNotice, ModEntry, ViewKey } from "@/types";
import DownloadsView from "@/views/DownloadsView.vue";
import HomeView from "@/views/HomeView.vue";
import LibraryView from "@/views/LibraryView.vue";
import SettingsView from "@/views/SettingsView.vue";
import ToolboxView from "@/views/ToolboxView.vue";
import WorkshopView from "@/views/WorkshopView.vue";

const lib = useLibrary();
const downloads = useDownloads();
const update = useUpdate();
const toast = useToast();

const view = ref<ViewKey>("home");
const selectedName = ref<string | null>(null);
const showCreateLibrary = ref(false);
/**
 * 请求工坊解析页去解析某条物品（详情面板里点「工坊 #id」）。
 * `seq` 让同一个 id 连点两次也能重新触发——只传 id 的话 watch 看不到变化。
 */
const workshopPreset = ref<{ id: string; seq: number } | null>(null);
/**
 * 请求工具箱的 VPK 页签打开某个包（详情面板里点「在 VPK 工具里预览」）。
 * 同样带 `seq`：同一个文件连点两次，watch 也得能再打开一次。
 */
const vpkPreset = ref<{ path: string; seq: number } | null>(null);
let presetSeq = 0;

// 从 mods 里实时取，保证详情面板里的启用状态跟着列表走
const selected = computed<ModEntry | null>(
  () => lib.mods.value.find((m) => m.fileName === selectedName.value) ?? null,
);

/**
 * 「启动后默认打开」在设置里（settings.startView）。
 *
 * 时序上两件事会抢着决定落点：读配置（异步）和深链（saferoom:// 冷启动）。
 * 深链是用户这一次的明确意图，永远优先——`deeplinkSeen` 一旦置上就不再改落点。
 */
let deeplinkSeen = false;
/** 启动落点是「工具箱 · xxx」时，把子页签一起带过去 */
const toolboxStartTab = ref<ToolboxTab>("spray");

function applyStartView() {
  if (deeplinkSeen) return;
  const want = lib.settings.value?.startView;
  if (!want) return;
  const tab = startViewTab(want);
  if (tab) {
    toolboxStartTab.value = tab;
    view.value = "toolbox";
    return;
  }
  // 设置页故意不作为启动页选项，手改配置写进来也忽略
  if (isViewKey(want) && want !== "settings") view.value = want;
}

onMounted(() => {
  void lib.init().then(() => {
    applyStartView();
    // 更新偏好跟着配置走；开了「自动检查」才在启动时静默查一次
    update.init(lib.settings.value);
    if (update.prefs.value.autoCheck) void update.check(true);
  });
  // 队列要在启动时就订阅，这样在别的页面也能看到下载角标
  void downloads.init();
  void bindDeeplink();
  window.addEventListener("keydown", onDebugShortcut);
});

onUnmounted(() => {
  window.removeEventListener("keydown", onDebugShortcut);
});

/**
 * 调试窗口的快捷键（默认 Ctrl+F12，可在设置里改）。
 *
 * 只用窗口内的 keydown，不注册系统级热键：需求是「仅程序窗口可视时生效」，
 * 全局热键在游戏里按 F12 系组合也照样触发，反而更烦人。
 * 窗口最小化 / 失焦时收不到键盘事件，天然满足这个约束。
 */
function onDebugShortcut(e: KeyboardEvent) {
  const shortcut = lib.debugShortcut.value;
  if (!shortcut || document.visibilityState !== "visible") return;
  if (!matchesShortcut(e, shortcut)) return;
  // 别让浏览器/WebView 自己吃掉（F12 会开 DevTools）
  e.preventDefault();
  e.stopPropagation();
  void lib.setDebugMode(!lib.debugMode.value);
}

/** `Ctrl+Shift+F12` 这种写法与真实按键事件比对（不区分大小写） */
function matchesShortcut(e: KeyboardEvent, shortcut: string) {
  const parts = shortcut
    .split("+")
    .map((part) => part.trim().toLowerCase())
    .filter(Boolean);
  const key = parts.pop();
  if (!key) return false;
  const needCtrl = parts.includes("ctrl");
  const needAlt = parts.includes("alt");
  const needShift = parts.includes("shift");
  if (e.ctrlKey !== needCtrl || e.altKey !== needAlt || e.shiftKey !== needShift) return false;
  if (e.metaKey) return false;
  return e.key.toLowerCase() === key;
}

/**
 * 浏览器里点了「使用 SafeRoom 下载」：后端已经把它塞进队列，
 * 这里只负责把界面切到下载页并说清楚结果。
 */
async function handleDeeplink(notice: DeeplinkNotice | null) {
  if (!notice) return;
  // 深链优先：迟到的「默认页面」不该把用户从下载页拽回去
  deeplinkSeen = true;
  if (!notice.ok) {
    toast.error(
      `没能开始下载（工坊 ${notice.workshopId}）：${notice.error ?? "原因未知"}`,
    );
    return;
  }
  navigate("downloads");
  await downloads.refresh();
  if (notice.duplicate) {
    // 同一个物品再点一次：不会新建任务，说清楚免得用户以为点了没反应
    toast.info(`已经在下载队列里了：${notice.title ?? `工坊 ${notice.workshopId}`}`);
    return;
  }
  toast.success(`已加入下载队列：${notice.title ?? `工坊 ${notice.workshopId}`}`);
}

let deeplinkBound = false;

async function bindDeeplink() {
  if (deeplinkBound) return;
  deeplinkBound = true;
  // 应用已经在跑：后端把链接转过来，走事件
  await onDeeplink((notice) => {
    void handleDeeplink(notice);
  });
  // 冷启动：链接比界面挂载更早到，事件发的时候还没人听，只能主动取一次
  void handleDeeplink(await api.deeplinkTake());
}

function openDetail(mod: ModEntry) {
  selectedName.value = mod.fileName;
}

function handleToggle(mod: ModEntry) {
  void lib.toggle(mod);
}

function navigate(next: ViewKey) {
  view.value = next;
  selectedName.value = null;
}

function onLibraryCreated() {
  view.value = "library";
  selectedName.value = null;
}

/** 详情面板里点了「工坊 #id」：关掉面板，切到解析页，让它自己解析这一条 */
function openWorkshopFromDetail(id: string) {
  selectedName.value = null;
  view.value = "workshop";
  workshopPreset.value = { id, seq: ++presetSeq };
}

/** 详情面板 → 工具箱的 VPK 页签，直接解析这条 MOD 的包 */
function openVpkFromDetail(path: string) {
  selectedName.value = null;
  view.value = "toolbox";
  vpkPreset.value = { path, seq: ++presetSeq };
}
</script>

<template>
  <div class="shell">
    <AppSidebar :view="view" @navigate="navigate" @open-addons="lib.openAddonsDir()" />

    <main class="main">
      <HomeView
        v-show="view === 'home'"
        @create-library="showCreateLibrary = true"
        @goto="navigate"
      />
      <LibraryView
        v-show="view === 'library'"
        @open-detail="openDetail"
        @toggle="handleToggle"
        @create-library="showCreateLibrary = true"
      />
      <WorkshopView v-show="view === 'workshop'" :preset="workshopPreset" @goto="navigate" />
      <DownloadsView v-show="view === 'downloads'" @goto="navigate" />
      <ToolboxView
        v-show="view === 'toolbox'"
        :active="view === 'toolbox'"
        :vpk-preset="vpkPreset"
        :start-tab="toolboxStartTab"
      />
      <SettingsView v-show="view === 'settings'" @create-library="showCreateLibrary = true" />
    </main>

    <ModDetailDrawer
      v-if="selected"
      :mod="selected"
      @close="selectedName = null"
      @toggle="handleToggle(selected)"
      @open-workshop="openWorkshopFromDetail"
      @open-vpk="openVpkFromDetail"
    />

    <CreateLibraryDialog
      v-if="showCreateLibrary"
      @close="showCreateLibrary = false"
      @created="onLibraryCreated"
    />

    <DropImport />
    <ApplyListDialog />
    <UpdateDialog />
    <UpdateBanner />
    <ConfirmDialog />
    <PromptDialog />
    <ToastHost />
  </div>
</template>

<style scoped>
.shell {
  position: relative;
  z-index: 1;
  display: flex;
  height: 100%;
  overflow: hidden;
}

.main {
  flex: 1;
  min-width: 0;
  height: 100%;
  position: relative;
  overflow: hidden;
}
</style>
