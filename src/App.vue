<script setup lang="ts">
import { computed, defineAsyncComponent, onMounted, onUnmounted, ref, watch } from "vue";
import ApplyListDialog from "@/components/ApplyListDialog.vue";
import ConflictDrawer from "@/components/ConflictDrawer.vue";
import ConfirmDialog from "@/components/ConfirmDialog.vue";
import DropImport from "@/components/DropImport.vue";
import InputContextMenu from "@/components/InputContextMenu.vue";
import PromptDialog from "@/components/PromptDialog.vue";
import CreateLibraryDialog from "@/components/CreateLibraryDialog.vue";
import RequestModeDialog from "@/components/RequestModeDialog.vue";
import ModDetailDrawer from "@/components/ModDetailDrawer.vue";
import ServerDetailDrawer from "@/components/ServerDetailDrawer.vue";
import TitleBar from "@/components/TitleBar.vue";
import ToastHost from "@/components/ToastHost.vue";
import UpdateBanner from "@/components/UpdateBanner.vue";
import UpdateDialog from "@/components/UpdateDialog.vue";
import VerifyHud from "@/components/VerifyHud.vue";
import { api, onDeeplink, onQuitConfirm, onTrayNav } from "@/api";
import { useDownloads } from "@/composables/useDownloads";
import { useLibrary } from "@/composables/useLibrary";
import { useMotion } from "@/composables/useMotion";
import { useServerDetail } from "@/composables/useServerDetail";
import { useToast } from "@/composables/useToast";
import { ask } from "@/composables/useConfirm";
import { useUpdate } from "@/composables/useUpdate";
import { isViewKey, NAV_ITEMS, startViewTab, type ToolboxTab } from "@/nav";
import type { DeeplinkNotice, ModEntry, SettingsAnchor, ViewKey } from "@/types";
/**
 * 六个页面按需加载（各自一个 chunk），但仍然全部常驻。
 *
 * v-show 的架构没变：异步组件一挂载就一直在，切页仍然只是显隐，滚动位置和
 * 页面内状态不会丢。拆开的好处是主包只留框架和公共逻辑，安装包里各页的代码
 * 分开解析，首屏不用等其余五页编译完。
 */
const HomeView = defineAsyncComponent(() => import("@/views/HomeView.vue"));
const LibraryView = defineAsyncComponent(() => import("@/views/LibraryView.vue"));
const WorkshopView = defineAsyncComponent(() => import("@/views/WorkshopView.vue"));
const DownloadsView = defineAsyncComponent(() => import("@/views/DownloadsView.vue"));
const ToolboxView = defineAsyncComponent(() => import("@/views/ToolboxView.vue"));
const SettingsView = defineAsyncComponent(() => import("@/views/SettingsView.vue"));

/** 工坊页对外暴露的方法（侧键 / 箭头翻上一份解析），异步组件也要拿到实例类型 */
type WorkshopHandle = InstanceType<(typeof import("@/views/WorkshopView.vue"))["default"]>;

const lib = useLibrary();
const downloads = useDownloads();
/**
 * 服务器详情抽屉：状态放全局，工具箱点行、以后别处也能开。
 * 挂在这里还有一个好处——切页签/换页面时查询结果不会被卸载，回来还在。
 */
const {
  detail: serverDetail,
  loading: serverDetailLoading,
  error: serverDetailError,
  addr: serverDetailAddr,
  favorite: serverDetailFavorite,
  close: closeServerDetail,
  refresh: refreshServerDetail,
  toggleFavorite: toggleServerFavorite,
  connect: connectServer,
} = useServerDetail();
const update = useUpdate();
const toast = useToast();
/** 设置里关掉「界面过渡动画」后，切页直接换，不要那两帧的等待窗口 */
const { motion } = useMotion();

const view = ref<ViewKey>("home");
/**
 * 切页方向：1 = 往后翻（新页从右侧进），-1 = 往前翻，0 = 没有方向感。
 *
 * 只有「视差推进」这一套效果会用它（见 `styles/page-motion.css` 里的 `--page-dir`），
 * 缩放 / 上浮 / 模糊 / 擦入都不需要知道从哪来。方向只取**导航顺序的先后**，
 * 不跟视觉上的左右走——标题栏导航是横排的，按「往右走」理解反而像拖抽屉，不像翻页。
 */
const pageDir = ref(1);
/** 启动落点是「瞬间到位」：给 main 挂上这个类，首屏显示时就不播过渡 */
const noPageAnim = ref(false);
const pageStyle = computed(() => `--page-dir:${pageDir.value}`);

const selectedName = ref<string | null>(null);
/** 全新安装首次启动：必须先选访问模式，选完才继续建库引导 */
const showRequestMode = ref(false);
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
/**
 * 请求设置页滚到某一项并高亮（工坊说「去设置」填 Key、首页说「设置里移除」库…）。
 * `seq` 同理：同一项连着点两次也要重新闪一次，只比 anchor 看不出变化。
 */
const settingsTarget = ref<{ anchor: SettingsAnchor; seq: number } | null>(null);
let presetSeq = 0;

/**
 * 工坊页暴露的解析历史导航（`defineExpose` 出来的）。
 * 鼠标侧键在工坊页要先走「上一条解析」，走完了才退到页面历史。
 */
const workshopRef = ref<WorkshopHandle | null>(null);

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

/**
 * 切到某一页，顺便定好过渡方向（只有视差推进用得上）。
 *
 * 全应用只有这一个入口改 `view`（启动落点例外，走 `jumpTo`），
 * 否则总会漏掉方向，动画一半从右进一半从左进，看着像坏了。
 */
function switchView(next: ViewKey) {
  selectedName.value = null;
  if (view.value === next) return;
  const from = NAV_ITEMS.findIndex((item) => item.key === view.value);
  const to = NAV_ITEMS.findIndex((item) => item.key === next);
  pageDir.value = from < 0 || to < 0 || from === to ? 1 : to > from ? 1 : -1;
  view.value = next;
}

/** 启动落点：不播过渡，直接停在配置的那一页 */
function jumpTo(next: ViewKey) {
  noPageAnim.value = true;
  switchView(next);
  // 两帧后放开：Transition 的 enter-from / enter-active 类都在这两帧内结算完。
  // 但窗口最小化到托盘 / 被遮挡时 rAF 会暂停，光靠它会让这个类永久留在 main 上，
  // 之后所有切页都变成「瞬间到位」——再兜一个定时器，谁先到算谁。
  const clear = () => {
    noPageAnim.value = false;
  };
  requestAnimationFrame(() => {
    requestAnimationFrame(clear);
  });
  window.setTimeout(clear, 150);
}

function applyStartView() {
  if (deeplinkSeen) return;
  const want = lib.settings.value?.startView;
  if (!want) return;
  const tab = startViewTab(want);
  if (tab) {
    toolboxStartTab.value = tab;
    jumpTo("toolbox");
    return;
  }
  // 设置页故意不作为启动页选项，手改配置写进来也忽略
  if (isViewKey(want) && want !== "settings") jumpTo(want);
}

onMounted(() => {
  void lib.init().then(() => {
    applyStartView();
    // 更新偏好跟着配置走；开了「自动检查」才在启动时静默查一次
    update.init(lib.settings.value);
    if (update.prefs.value.autoCheck) void update.check(true);
    // 全新安装先选访问模式；老配置迁移时 firstRunDone 已置 true，不会被打断。
    // 两道引导排队弹，不叠加：选完模式才轮到「建库」。
    if (!lib.firstRunDone.value) {
      showRequestMode.value = true;
    } else if (!lib.hasLibrary.value) {
      // 第一次用：一个 MOD 库都没有。不弹这一下，六个页签全是空的，用户不知道
      // 该从哪开始 —— 而游戏目录本身不能当库用，所以这里没有别的可选动作。
      showCreateLibrary.value = true;
    }
  });
  // 队列要在启动时就订阅，这样在别的页面也能看到下载角标
  void downloads.init();
  void bindDeeplink();
  void bindTrayNav();
  void bindQuitConfirm();
  window.addEventListener("keydown", onDebugShortcut);
  window.addEventListener("mousedown", onMouseNavDown);
  window.addEventListener("mouseup", onMouseNavUp);
});

onUnmounted(() => {
  window.removeEventListener("keydown", onDebugShortcut);
  window.removeEventListener("mousedown", onMouseNavDown);
  window.removeEventListener("mouseup", onMouseNavUp);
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

/**
 * 托盘菜单的「打开 MOD 库」。
 *
 * 后端已经先把窗口从托盘里叫回来了，这里只负责切页；载荷是页面 key，
 * 认不出来就当没收到（以后要加别的跳转，后端直接发 key 即可）。
 */
async function bindTrayNav() {
  await onTrayNav((target) => {
    if (isViewKey(target) && target !== "settings") switchView(target);
  });
}

/**
 * 后端想退出、但队列里还有下载在跑：先在这里问一句。
 *
 * 点 X（关了就走的那种设置）和托盘菜单的「退出」都会走到这里；后端已经
 * `prevent_close` 过，所以用户点「继续下载」就什么都不做、窗口照旧。
 *
 * 退出确实会中断：重启时那些没跑完的记录会被标成「已中断」，得重新添加，
 * 所以文案要说清楚，而不是只写「确定要退出吗」。
 */
async function bindQuitConfirm() {
  await onQuitConfirm(async (running) => {
    const ok = await ask({
      title: "还有下载没跑完",
      message: `队列里还有 ${running} 个任务在跑或排队，现在退出会中断它们。`,
      detail: "未完成的分块不会保留：下次启动时这些记录会标为「已中断」，需要重新添加。",
      confirmText: "仍然退出",
      cancelText: "继续下载",
      danger: true,
    });
    if (ok) await api.quitApp();
  });
}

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
  switchView(next);
}

/**
 * 下载完成后补一次库扫描。
 *
 * `useDownloads` 完成时会自动补扫，但那次可能正撞上 `meta.json` 还没落盘的窗口，
 * 缓存里就留下一条「有 vpk、没有工坊 id」的记录——界面上表现为「本地导入」，
 * 清单也认不出这个条目。切回库页时再兜一次，扫描缓存只重读变化的那条，很快。
 */
watch(view, (next) => {
  // 服务器详情是从工具箱点开的浮层，换页面就收起：留着会拿一层蒙版盖住新页面。
  // （工具箱内部换页签不在这里，那种情况要留着，不然来回切就得重查一遍玩家列表）
  if (serverDetail.value || serverDetailError.value) closeServerDetail();
  if (next !== "library" || !downloads.libraryDirty.value) return;
  downloads.libraryDirty.value = false;
  void lib.refresh();
});

/**
 * 「去设置」：切到设置页，并把要改的那一项滚到眼前、闪两下。
 *
 * 设置页有十几个分节、几千像素长，只切页等于让人自己从头找——
 * 尤其是「工坊说缺 Key」「首页说库满了」这种带着明确目的过来的。
 */
function openSettings(anchor?: SettingsAnchor) {
  // 已经在设置页时 switchView 会直接 return，但锚点还是得生效
  if (anchor) settingsTarget.value = { anchor, seq: ++presetSeq };
  switchView("settings");
}

/** 各视图的 `goto` 统一走这里：带锚点的就落到设置页对应那一项 */
function onGoto(next: ViewKey, anchor?: SettingsAnchor) {
  if (next === "settings") {
    openSettings(anchor);
    return;
  }
  switchView(next);
}

/* ---------------- 鼠标侧键：上一条 / 下一条解析结果 ---------------- */

/**
 * 侧键只在工坊页有意义：那里有一份「本次会话解析过的条目」历史，
 * 就是顶部两个箭头按钮走的那套缓存，按侧键等价于点它们。
 *
 * 不做页面级历史：标题栏六个页签是并列的，按侧键在页签之间跳来跳去
 * 想不起来自己在哪儿，用户要的是「刚才解析的那个 MOD」。
 */
function navParsed(delta: -1 | 1) {
  const ws = workshopRef.value;
  if (view.value !== "workshop" || !ws) return;
  // 建库对话框 / MOD 详情抽屉开着时不响应：底下悄悄换了内容，关掉浮层会一脸问号
  if (showRequestMode.value || showCreateLibrary.value || selected.value) return;
  if (delta < 0) {
    if (ws.canBack) ws.goBack();
    return;
  }
  if (ws.canForward) ws.goForward();
}

/**
 * 侧键的默认动作是 WebView 的浏览器后退/前进。
 *
 * 单页应用里没有历史条目，放过去就是「按了没反应」，偶尔还会把页面导走，
 * 所以不管在哪个页面都先按住；真正切解析结果留到 mouseup，避免连按时一路闪过去。
 */
function onMouseNavDown(event: MouseEvent) {
  if (event.button === 3 || event.button === 4) event.preventDefault();
}

function onMouseNavUp(event: MouseEvent) {
  if (event.button !== 3 && event.button !== 4) return;
  event.preventDefault();
  navParsed(event.button === 3 ? -1 : 1);
}

function onLibraryCreated() {
  switchView("library");
}

/** 首启模式选完才放建库引导出来，两个弹窗不会叠在一起 */
function onModeChosen() {
  showRequestMode.value = false;
  if (!lib.hasLibrary.value) showCreateLibrary.value = true;
}

/**
 * 外面（MOD 详情面板、下载历史）要把某条工坊条目交给解析页：切过去并压一条 preset，
 * 工坊页收到就自己按 id 解析，等于在搜索框里粘链接再点解析。
 */
function openWorkshopItem(id: string) {
  switchView("workshop");
  workshopPreset.value = { id, seq: ++presetSeq };
}

/** 详情面板 → 工具箱的 VPK 页签，直接解析这条 MOD 的包 */
function openVpkFromDetail(path: string) {
  switchView("toolbox");
  vpkPreset.value = { path, seq: ++presetSeq };
}
</script>

<template>
  <div class="frame" :class="{ 'no-page-anim': noPageAnim }">
    <TitleBar
      :view="view"
      @navigate="navigate"
      @open-addons="lib.openAddonsDir()"
      @create-library="showCreateLibrary = true"
    />
    <div class="shell">
      <main
        class="main"
        :class="{ 'no-page-anim': noPageAnim, 'main-settings': view === 'settings' }"
        :style="pageStyle"
      >
        <!--
          每个页面常驻（v-show），切页是「新页整块盖上来 + 旧页原位淡出」。
          没有换成 v-if / 动态组件：六个视图都带着自己的一次性状态（滚动位置、
          筛选、正在解析的结果），重建一次就得重新扫库、重新请求，代价比动画本身大得多。

          v-show 必须落在这一层普通 div 上，不能直接挂在视图组件根节点：
          挂在组件上时 BaseTransition 只把 hooks 塞进 `vnode.component.subTree`，
          v-show 的 enter 分支拿不到 transition（leave 却能拿到），结果就是
          退场有动画、进场没有——新页「啪」地出现，旧页还在下面慢慢淡出。
        -->
        <Transition name="page" :css="motion">
          <div v-show="view === 'home'" class="page">
            <HomeView @create-library="showCreateLibrary = true" @goto="onGoto" />
          </div>
        </Transition>
        <Transition name="page" :css="motion">
          <div v-show="view === 'library'" class="page">
            <LibraryView
              @open-detail="openDetail"
              @toggle="handleToggle"
              @create-library="showCreateLibrary = true"
              @goto="onGoto"
            />
          </div>
        </Transition>
        <Transition name="page" :css="motion">
          <div v-show="view === 'workshop'" class="page">
            <WorkshopView
              ref="workshopRef"
              :preset="workshopPreset"
              @goto="onGoto"
              @create-library="showCreateLibrary = true"
            />
          </div>
        </Transition>
        <Transition name="page" :css="motion">
          <div v-show="view === 'downloads'" class="page">
            <DownloadsView @goto="onGoto" @open-workshop="openWorkshopItem" />
          </div>
        </Transition>
        <Transition name="page" :css="motion">
          <div v-show="view === 'toolbox'" class="page">
            <ToolboxView
              :active="view === 'toolbox'"
              :vpk-preset="vpkPreset"
              :start-tab="toolboxStartTab"
            />
          </div>
        </Transition>
        <Transition name="page" :css="motion">
          <div v-show="view === 'settings'" class="page">
            <SettingsView
              :active="view === 'settings'"
              :target="settingsTarget"
              @create-library="showCreateLibrary = true"
              @goto="onGoto"
            />
          </div>
        </Transition>
      </main>

      <!-- 服务器详情：以前挂在工具箱的「服务器」页签里，切页签就把详情和玩家列表一起卸载 -->
      <ServerDetailDrawer
        :detail="serverDetail"
        :loading="serverDetailLoading"
        :error="serverDetailError"
        :addr="serverDetailAddr"
        :favorite="serverDetailFavorite"
        @close="closeServerDetail"
        @connect="connectServer"
        @favorite="toggleServerFavorite"
        @refresh="refreshServerDetail"
      />

      <ModDetailDrawer
        v-if="selected"
        :mod="selected"
        @close="selectedName = null"
        @toggle="handleToggle(selected)"
        @open-workshop="openWorkshopItem"
        @open-mod="selectedName = $event"
        @open-vpk="openVpkFromDetail"
      />

      <!-- 这些弹窗的挂载由 v-if 在父级控制，过渡只能包在这里：
           组件内部写 Transition 没用——整棵子树被卸载时不走离开钩子 -->
      <Transition name="ovl">
        <RequestModeDialog v-if="showRequestMode" @done="onModeChosen" />
      </Transition>

      <Transition name="ovl">
        <CreateLibraryDialog
          v-if="showCreateLibrary"
          @close="showCreateLibrary = false"
          @created="onLibraryCreated"
        />
      </Transition>

      <DropImport :disabled="view === 'toolbox' || view === 'settings'" />
      <ApplyListDialog />
      <!-- 冲突检测抽屉：库页和清单对话框共用一份状态，所以挂在这里 -->
      <ConflictDrawer />
      <UpdateDialog />
      <UpdateBanner />
      <ConfirmDialog />
      <PromptDialog />
      <!-- 单条校验的阶段性进度：右下角浮层，任何页面都看得到 -->
      <VerifyHud />
      <ToastHost />
      <!-- 输入框右键菜单（全选 / 复制 / 粘贴）：挂在 document 捕获阶段，全局生效 -->
      <InputContextMenu />
    </div>
  </div>
</template>

<style scoped>
/*
 * 窗口 = 自绘标题栏 + 内容。标题栏按 48px 固定高度占一行（高度在 TitleBar.vue 的
 * .titlebar 里），下面的内容区铺满剩下的全部高度和宽度 —— 导航搬进标题栏之后
 * 不再有左侧栏占位。
 */
.frame {
  position: relative;
  z-index: 1;
  display: flex;
  flex-direction: column;
  height: 100%;
  overflow: hidden;
}

.shell {
  position: relative;
  display: flex;
  /* 标题栏吃掉 48px 之后，剩下的全给内容；min-height:0 让内部滚动区能正常收缩 */
  flex: 1;
  min-height: 0;
  overflow: hidden;
}

.main {
  flex: 1;
  min-width: 0;
  height: 100%;
  position: relative;
  overflow: hidden;
}

/* ---------- 页面切换过渡 ---------- */

/* 视图外面那层常驻壳：只负责占满主区和承载过渡类 */
.page {
  height: 100%;
}

/*
 * 过渡本身（五套效果、时长、曲线）全在 `src/styles/page-motion.css`：
 * 设置页的预览框要复用同一套类名，写在这里的 scoped 样式它吃不到。
 *
 * 「启动落点直接到位」那条也搬过去了，而且在那儿只认 `.main > .page`——
 * 写在这里的 `:deep()` 会连预览框一起静音（它也在 main 里）。
 */

/*
 * 启动时导航滑块也得跟着「瞬移」：落点是「工具箱」的话，
 * 不然会看见高亮从首页一路滑过去，而内容早就切完了。
 * 滑块的测量发生在 nextTick（microtask），比清除这个类的双 rAF 更早，还能吃到这条规则。
 */
.frame.no-page-anim :deep(.nav-thumb) {
  transition: none;
}
</style>
