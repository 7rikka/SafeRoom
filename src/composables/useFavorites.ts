import { computed, ref } from "vue";
import { api, toMessage } from "@/api";
import type { BrowseItem, FavoriteItem, WorkshopItem } from "@/types";
import { useToast } from "./useToast";

/**
 * 工坊收藏：全局单例。
 *
 * 收藏页、浏览页的星标、解析页的星标都是同一份数据——各存一份的话，
 * 在列表里点了星，切到收藏页还是空的，看着就是没生效。
 *
 * 后端（`favorites.json`）才是真身：这里只做乐观更新 + 用返回值覆盖，
 * 所以一次操作里不必自己维护数组顺序。
 */

const items = ref<FavoriteItem[]>([]);
const ids = computed(() => new Set(items.value.map((it) => it.id)));
/** 还没读过盘：第一次用到收藏的地方（含「是不是已收藏」判断）会触发一次加载 */
let loadOnce: Promise<void> | null = null;

async function load(force = false): Promise<void> {
  if (!force && loadOnce) return loadOnce;
  loadOnce = api
    .favoritesList()
    .then((list) => {
      items.value = list;
    })
    .catch((err) => {
      // 读失败不该把页面拦下来：收藏是附加功能，空着也能用
      useToast().error(toMessage(err));
    });
  return loadOnce;
}

function has(id: string): boolean {
  return ids.value.has(id);
}

/** 把浏览卡片 / 解析结果压成一条快照。字段缺就留默认值，别写 undefined */
function snapshot(
  source: Partial<BrowseItem> & Partial<WorkshopItem> & { id: string },
): FavoriteItem {
  return {
    id: source.id,
    title: source.title ?? "",
    previewUrl: source.previewUrl ?? null,
    tags: source.tags ?? [],
    subscriptions: source.subscriptions ?? 0,
    fileSize: source.fileSize ?? 0,
    timeUpdated: source.timeUpdated ?? 0,
    isCollection: "isCollection" in source ? !!source.isCollection : false,
    addedAt: Date.now(),
  };
}

/** 收藏 / 取消收藏，返回操作后是否处于「已收藏」 */
async function toggle(
  source: Partial<BrowseItem> & Partial<WorkshopItem> & { id: string },
): Promise<boolean> {
  const id = source.id;
  const wasFavorite = has(id);
  try {
    items.value = wasFavorite
      ? await api.favoritesRemove(id)
      : await api.favoritesAdd(snapshot(source));
    return !wasFavorite;
  } catch (err) {
    useToast().error(toMessage(err));
    return wasFavorite;
  }
}

/** 从收藏页移除（和 `toggle` 的区别只是语义，界面上的文案不一样） */
async function remove(id: string): Promise<void> {
  try {
    items.value = await api.favoritesRemove(id);
  } catch (err) {
    useToast().error(toMessage(err));
  }
}

export function useFavorites() {
  return { items, count: computed(() => items.value.length), load, has, toggle, remove };
}
