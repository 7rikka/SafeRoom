import { computed, nextTick, onBeforeUnmount, onMounted, ref, unref, watch, type Ref } from "vue";

/**
 * 卡片网格的窗口化滚动。
 *
 * 为什么不能简单 `slice()`：网格是 `repeat(auto-fill, minmax(...))`，一屏显示哪些
 * 卡片取决于窗口宽度算出来的列数，前端不该再重算一遍布局公式——那是 CSS 的活。
 * 所以做法是「留占位」：真正渲染视口附近的那几行，上下各插一块跨整行的空白块，
 * 高度按行数撑开。网格自己排它的版，我们只在两头支撑住总高度。
 *
 * 行高必须先统一，否则算不准：卡片的标题 1 行 / 2 行、有没有标签，会让每行高度
 * 在 240~260 之间浮动。按固定行距去补占位，几百行下来误差能攒出好几屏空白。
 * 所以这里给网格下发 `--grid-row-h`（`.grid.uniform` 用它锁 `grid-auto-rows`），
 * 行高取实测的最高的那一行；某一行的内容真超了（`scrollHeight` 比行高还大），
 * 再往上长。同一行的卡片本来就会被撑成最高的那个，统一之后只是把「行内补齐」
 * 变成「全表补齐」，视觉上不多出东西。
 *
 * 合集（`GroupCard`）不参与窗口化：它数量少，而且展开后是整行明细、高度不定。
 * 只要有合集展开着，窗口化就整体让位给全量渲染（`enabled` 置假）。
 */

export interface GridWindowOptions {
  /** 滚动容器（卡片视图里是 `.list-body.scrolls`） */
  scroller: Ref<HTMLElement | null>;
  /** 网格容器，用来量列数、行高和合集区块高度 */
  grid: Ref<HTMLElement | null>;
  /** 参与窗口化的条目总数 */
  count: Ref<number>;
  /** 与 CSS `minmax(min(<min>px, 100%), 1fr)` 保持一致 */
  minColumnWidth: number | Ref<number>;
  /** 与 CSS `gap` 保持一致 */
  gap: number | Ref<number>;
  /** 还没量到行高时的估值，只影响第一帧渲染的行数 */
  estimatedRowHeight: number | Ref<number>;
  /** 置假时退回全量渲染（例如有合集展开着） */
  enabled?: Ref<boolean>;
  /** 视口上下各多留几行；滚动时不至于看到空档 */
  overscanRows?: number;
}

export function useGridWindow(options: GridWindowOptions) {
  const overscan = options.overscanRows ?? 2;
  /** 量出来的行高低于这个值一定不对（卡片最小也有几十像素），当作「没量到」 */
  const MIN_ROW_H = 40;

  const start = ref(0);
  // 首帧先只挂两屏的量：万一挂载后没能立刻量出布局，也不至于把上千张卡片一次性
  // 建成 DOM；第一次 update() 就会把范围修正成真实视口
  const end = ref(Math.min(options.count.value, 24));
  /** 上面 / 下面被跳过多少行，模板里转成 `grid-row: span N` */
  const padTopRows = ref(0);
  const padBottomRows = ref(0);
  const columns = ref(1);
  /** 实测行高；0 表示还没量到 */
  const rowHeight = ref(0);

  /** 只在真的窗口化时才锁行高：小列表保持原来的自然行高 */
  const uniform = computed(
    () =>
      rowHeight.value > 0 &&
      (padTopRows.value > 0 ||
        padBottomRows.value > 0 ||
        end.value < options.count.value),
  );

  let frame = 0;
  let detach: (() => void) | null = null;

  function schedule() {
    if (frame) return;
    frame = requestAnimationFrame(() => {
      frame = 0;
      update();
    });
  }

  /**
   * 卡片的「自然高度」：封面（16:9）+ 正文。
   *
   * 不能直接量卡片本身：一旦锁了行高，卡片会被拉成行高，量出来永远是行高，
   * 换密度（大图 / 缩略图）之后就再也降不下来。封面和正文都是按内容撑的，
   * 加起来才是这张卡本来该多高。
   */
  function naturalHeight(card: HTMLElement): number {
    const thumb = card.querySelector<HTMLElement>(".thumb");
    const body = card.querySelector<HTMLElement>(".body");
    if (!thumb || !body) return card.getBoundingClientRect().height;
    return thumb.getBoundingClientRect().height + body.getBoundingClientRect().height + 2;
  }
  /**
   * 行高 = 实测最高的那一行；内容超出当前行高时跟着长。
   *
   * 注意不能无脑用 `scrollHeight + 边框`：卡片被撑成行高后，`scrollHeight` 等于
   * 可视高度（比外框少 1~2px 边框），加上补偿就永远比行高大一点，于是每次更新都
   * 往上长一像素，ResizeObserver 再触发更新——会自己把自己撑到几千像素。
   * 所以增长只走「内容真的顶出去」（`scrollHeight` 明显大于 `clientHeight`）。
   */
  function measureRowHeight(gridEl: HTMLElement): number {
    let tallest = rowHeight.value;
    const cards = gridEl.querySelectorAll<HTMLElement>(".mod-card, .group-card");
    for (const card of cards) {
      const natural = naturalHeight(card);
      // 卡片还没布局出来（页面隐藏、动画中、封面未解码）时量到的是个位数，
      // 拿它当行高会把网格压成一条线，而且之后再也不触发重算 —— 直接跳过
      if (natural < MIN_ROW_H) continue;
      if (natural > tallest) tallest = natural;
      if (rowHeight.value && card.scrollHeight - card.clientHeight > 2) {
        // 内容比锁定的行高还高（标题两行 + 标签），把这一行撑上去
        const needed = card.scrollHeight + 2;
        if (needed > tallest) tallest = needed;
      }
    }
    return Math.round(tallest);
  }

  function update() {
    const gridEl = options.grid.value;
    const scrollerEl = options.scroller.value;
    if (!gridEl || !scrollerEl) return;

    // 布局还没出来（页面被切走时保活的 `display:none`、切页动画的第一帧）：
    // 这时候量到的行高、列数、视口高度全是 0，一旦落到 rowHeight 上，
    // `.grid.uniform` 就把网格锁死成一条线，而 ResizeObserver 之后
    // 因为尺寸「没再变」也不会重算 —— 必须整轮跳过，等真可见了再来
    if (gridEl.clientWidth === 0 || scrollerEl.clientHeight === 0) return;

    const gap = unref(options.gap);
    const minWidth = unref(options.minColumnWidth);
    const estimate = unref(options.estimatedRowHeight);
    const count = options.count.value;

    if ((options.enabled && !unref(options.enabled)) || count <= 0) {
      start.value = 0;
      end.value = count;
      padTopRows.value = 0;
      padBottomRows.value = 0;
      return;
    }

    // 列数：和 CSS 的 `repeat(auto-fill, minmax(min(<min>px, 100%), 1fr))` 对齐
    const cols = Math.max(
      1,
      Math.floor((gridEl.clientWidth + gap) / (minWidth + gap)),
    );
    columns.value = cols;

    const measured = measureRowHeight(gridEl);
    if (measured >= MIN_ROW_H) rowHeight.value = measured;
    const pitch = (rowHeight.value || estimate) + gap;

    // MOD 区块的起点：合集整块排在前面，展开的整行明细也算在内
    const gridTop = gridEl.getBoundingClientRect().top;
    let origin = 0;
    const groupEls = gridEl.querySelectorAll<HTMLElement>(
      ".group-card, .group-detail-card",
    );
    if (groupEls.length) {
      let bottom = 0;
      groupEls.forEach((el) => {
        const rel = el.getBoundingClientRect().bottom - gridTop;
        if (rel > bottom) bottom = rel;
      });
      origin = bottom + gap;
    }

    const totalRows = Math.ceil(count / cols);
    if (totalRows <= 0) {
      start.value = 0;
      end.value = count;
      padTopRows.value = 0;
      padBottomRows.value = 0;
      return;
    }

    // 网格顶部在滚动内容里的坐标，再加上合集占掉的高度
    const scrollerTop = scrollerEl.getBoundingClientRect().top;
    const gridInContent = gridTop - scrollerTop + scrollerEl.scrollTop;
    const viewTop = scrollerEl.scrollTop - (gridInContent + origin);
    const viewHeight = scrollerEl.clientHeight;

    const firstRow = Math.max(0, Math.floor(viewTop / pitch) - overscan);
    const lastRow = Math.min(
      totalRows - 1,
      Math.floor((viewTop + viewHeight) / pitch) + overscan,
    );

    start.value = Math.min(firstRow * cols, count);
    end.value = Math.min(count, (lastRow + 1) * cols);
    padTopRows.value = firstRow;
    padBottomRows.value = totalRows - 1 - lastRow;
  }

  function listen() {
    if (detach) {
      detach();
      detach = null;
    }
    const scrollerEl = options.scroller.value;
    if (!scrollerEl) return;

    scrollerEl.addEventListener("scroll", schedule, { passive: true });
    // 宽度变化 → 列数和行高都变；高度变化 → 视口能装几行变了
    const ro = new ResizeObserver(schedule);
    ro.observe(scrollerEl);
    if (options.grid.value) ro.observe(options.grid.value);

    detach = () => {
      scrollerEl.removeEventListener("scroll", schedule);
      ro.disconnect();
      if (frame) {
        cancelAnimationFrame(frame);
        frame = 0;
      }
    };
  }

  onMounted(() => {
    listen();
    update();
  });

  watch([options.scroller, options.grid, options.enabled], () => {
    listen();
    update();
  });

  watch(options.count, () => update());

  watch(
    [() => unref(options.minColumnWidth), () => unref(options.gap)],
    () => {
      // 换了密度（大图 / 缩略图），行高得重新量。
      // 先把旧行高清掉，等 DOM 按新列宽、自然行高重排完再量；否则量到的还是
      // 上一套密度锁死的行高，会把大图封面压扁 / 卡片高度来回跳
      rowHeight.value = 0;
      void nextTick(() => update());
    },
    { flush: "post" },
  );

  onBeforeUnmount(() => {
    if (detach) detach();
  });

  return {
    start,
    end,
    padTopRows,
    padBottomRows,
    columns,
    rowHeight,
    uniform,
    update,
  };
}
