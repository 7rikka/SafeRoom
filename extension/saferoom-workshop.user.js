// ==UserScript==
// @name         Saferoom 创意工坊下载助手
// @name:en      Saferoom Workshop Download Helper
// @namespace    saferoom.workshop.helper
// @version      1.0.0
// @description  在 L4D2 创意工坊的物品页与合集页添加「使用SAFEROOM下载」按钮，通过 saferoom:// 协议拉起本机 Saferoom 应用进行下载。需先安装 Saferoom 桌面应用。
// @description:en  Adds a "Download with SAFEROOM" button to Left 4 Dead 2 Workshop item and collection pages, launching the Saferoom desktop app via the saferoom:// protocol. Requires the Saferoom desktop app.
// @author       SafeRoom
// @license      MIT
// @match        https://steamcommunity.com/sharedfiles/filedetails*
// @match        https://steamcommunity.com/workshop/filedetails*
// @run-at       document-idle
// @grant        none
// @noframes
// ==/UserScript==

/**
 * Saferoom 创意工坊下载助手 - 用户脚本版
 * 在 Steam 创意工坊条目页注入「使用 Saferoom 下载」按钮（仅限 L4D2 物品）
 *
 * 与浏览器扩展版的区别：
 *   1. 元数据块替代 manifest.json 的 matches / run_at；
 *   2. @grant none 让脚本跑在页面上下文，避免沙箱导致 Steam 事件处理异常；
 *   3. 不依赖任何 chrome.* API（原版也没用到），其余逻辑保持一致。
 */

(function () {
  "use strict";

  // ============ 可配置项 ============
  // 协议链接模板，{ID} 会被替换为创意工坊 ID
  //   单个物品：saferoom://item/<物品ID>
  //   合集    ：saferoom://list/<合集ID>
  const PROTOCOL_ITEM = "saferoom://item/{ID}";
  const PROTOCOL_LIST = "saferoom://list/{ID}";

  // 允许显示按钮的游戏 App ID 列表
  // Left 4 Dead 2 = 550（若之后想支持其他游戏，把对应 appid 加进来即可）
  const ALLOWED_APP_IDS = new Set(["550"]);
  // =================================

  const BUTTON_ID = "saferoom-download-btn";

  // 从页面 URL 提取创意工坊条目 ID
  function getWorkshopId() {
    const params = new URLSearchParams(window.location.search);
    const id = params.get("id");
    return id && /^\d+$/.test(id) ? id : null;
  }

  /**
   * 判断当前是否「合集」页。
   * 注意：合集不一定在 /workshop/filedetails/ 下——
   *   https://steamcommunity.com/sharedfiles/filedetails/?id=<合集ID> 同样会渲染合集页，
   * 因此优先看页面内容（合集页一定有 .collectionItem 列表与「订阅合集」按钮），
   * 路径仅作为兜底判断。
   */
  function isCollectionPage() {
    if (/^\/workshop\/filedetails\/?/i.test(window.location.pathname)) return true;
    if (document.querySelector(".collectionItem")) return true;
    if (document.getElementById("SubscribeCollectionBtn")) return true;
    if (document.querySelector('[onclick*="SubscribeCollection"]')) return true;
    return false;
  }

  /**
   * 识别当前条目所属游戏的 App ID。
   * 依据：页面面包屑导航第一级链接指向该游戏的社区主页，如
   *   <div class="breadcrumbs">
   *     <a href="https://steamcommunity.com/app/550">Left 4 Dead 2</a> ...
   * 取该链接中的 /app/<appid> 即为所属游戏 App ID。
   */
  function getAppId() {
    const crumbLink = document.querySelector(".breadcrumbs a[href*='/app/']");
    if (!crumbLink) return null;
    const m = crumbLink.getAttribute("href").match(/\/app\/(\d+)/);
    return m ? m[1] : null;
  }

  // 判断当前物品是否属于允许列表中的游戏（L4D2）
  function isAllowedGame() {
    const appId = getAppId();
    return appId !== null && ALLOWED_APP_IDS.has(appId);
  }

  // 轻量提示：确认点击已生效，并能看出实际跳转的链接
  function showToast(text) {
    const old = document.getElementById("saferoom-toast");
    if (old) old.remove();
    const tip = document.createElement("div");
    tip.id = "saferoom-toast";
    tip.textContent = text;
    tip.style.cssText = [
      "position:fixed",
      "right:20px",
      "bottom:20px",
      "z-index:2147483647",
      "background:rgba(23,29,37,0.95)",
      "color:#fff",
      "font-size:13px",
      "line-height:1.5",
      "padding:10px 14px",
      "border-radius:3px",
      "box-shadow:0 2px 10px rgba(0,0,0,0.45)",
      "pointer-events:none",
    ].join(";");
    document.body.appendChild(tip);
    setTimeout(function () {
      tip.remove();
    }, 3200);
  }

  /**
   * 按钮点击：触发自定义协议拉起本机应用。
   * @param {string} id 创意工坊 ID
   * @param {boolean} isList true=合集（saferoom://list/<ID>），false=单个物品（saferoom://item/<ID>）
   */
  function openSaferoom(id, isList) {
    const tpl = isList ? PROTOCOL_LIST : PROTOCOL_ITEM;
    const url = tpl.replace("{ID}", id);
    showToast("正在调用 " + url);

    // 用真实 <a href="scheme://..."> 触发外部协议：
    // 比 location.href 更可靠（不会被视为脚本发起的导航而被丢弃）
    const a = document.createElement("a");
    a.href = url;
    a.style.display = "none";
    document.body.appendChild(a);
    a.click();
    setTimeout(function () {
      a.remove();
    }, 0);
  }

  // 创建按钮：克隆原生「添加到合集」按钮作为模板，保证尺寸/字体/对齐完全一致
  function createButton(id) {
    const template = document.getElementById("AddToCollectionBtn");
    // 合集页与单物品页文案不同
    const label = isCollectionPage()
      ? "使用SAFEROOM下载合集"
      : "使用SAFEROOM下载";

    let btn;
    if (template) {
      btn = template.cloneNode(true);
      btn.removeAttribute("onclick");
      btn.removeAttribute("data-panel"); // 避免 Steam 面板脚本接管点击
      // 去掉克隆带来的悬浮提示（Steam tooltip）
      btn.removeAttribute("data-tooltip-text");
      btn.removeAttribute("data-tooltip-html");
      btn.removeAttribute("data-tooltip-class");
      btn.className = "general_btn"; // 去掉 share 的图标类
      btn.innerHTML = "";
      btn.textContent = label;
      // 换成绿色实心，与蓝色原生按钮区分
      btn.style.background = "#4c6b22 none";
      btn.style.color = "#ffffff";
      btn.style.border = "none";
      btn.style.marginLeft = "8px";
    } else {
      btn = document.createElement("span");
      btn.className = "general_btn";
      btn.setAttribute("role", "button");
      btn.textContent = label;
      btn.style.background = "#4c6b22 none";
      btn.style.color = "#ffffff";
      btn.style.padding = "0 12px";
      btn.style.lineHeight = "24px";
      btn.style.height = "24px";
      btn.style.borderRadius = "2px";
      btn.style.marginLeft = "8px";
    }

    btn.id = BUTTON_ID;
    btn.setAttribute("role", "button");
    btn.setAttribute("tabindex", "0");
    btn.style.cursor = "pointer";
    btn.removeAttribute("title"); // 不要浏览器原生悬浮提示

    const handleClick = function (e) {
      e.preventDefault();
      e.stopPropagation();
      // 合集页走 list 协议，物品页走 item 协议
      openSaferoom(id, isCollectionPage());
    };
    // 捕获阶段监听，避免被 Steam 的全局事件处理拦截
    btn.addEventListener("click", handleClick, true);
    btn.addEventListener("keydown", function (e) {
      if (e.key === "Enter" || e.key === " ") handleClick(e);
    });

    const ctn = document.createElement("div");
    ctn.className = "workshopItemControlCtn";
    ctn.appendChild(btn);
    return ctn;
  }

  /**
   * 让注入按钮的高度与参照元素（如右侧「+」订阅按钮）完全一致。
   * 直接取实际渲染高度，避免依赖猜数值。
   */
  function syncHeightWith(el, ref) {
    const h = ref.offsetHeight;
    if (h > 0) {
      el.style.height = h + "px";
      el.style.lineHeight = h + "px";
    }
  }

  /**
   * 合集页：为列表中每一个条目注入「使用SAFEROOM下载」小按钮。
   * 条目结构：
   *   <div class="collectionItem" id="sharedfile_<工坊ID>">
   *     ...
   *     <div class="subscriptionControls">
   *       <a id="SubscribeItemBtn<工坊ID>" class="general_btn subscribe">+</a>
   *     </div>
   *   </div>
   * 按钮插在「+」订阅按钮左侧。
   */
  function injectCollectionItemButtons() {
    const items = document.querySelectorAll(".collectionItem");
    if (!items.length) return false;

    items.forEach(function (item) {
      const controls = item.querySelector(".subscriptionControls");
      if (!controls) return;

      // 条目 ID：优先取容器 id="sharedfile_<id>"，否则从内部链接解析
      let id = null;
      const m = (item.id || "").match(/^sharedfile_(\d+)$/);
      if (m) {
        id = m[1];
      } else {
        const link = item.querySelector('a[href*="filedetails"]');
        const lm = link && link.href.match(/[?&]id=(\d+)/);
        id = lm ? lm[1] : null;
      }
      if (!id) return;

      const btnId = BUTTON_ID + "-" + id;
      if (document.getElementById(btnId)) return; // 该条目已注入

      const btn = document.createElement("a");
      btn.id = btnId;
      btn.className = "general_btn";
      btn.textContent = "使用SAFEROOM下载";
      btn.style.cssText = [
        "background:#4c6b22 none",
        "color:#ffffff",
        "height:30px",
        "line-height:30px",
        "padding:0 10px",
        "border-radius:2px",
        "margin-right:6px",
        "font-size:12px",
        "display:inline-block",
        "vertical-align:middle",
        "white-space:nowrap",
        "flex:0 0 auto",
        "cursor:pointer",
        "text-decoration:none",
        "box-sizing:border-box",
      ].join(";");

      btn.addEventListener(
        "click",
        function (e) {
          e.preventDefault();
          e.stopPropagation();
          // 合集里的条目属于单个物品，走 item 协议
          openSaferoom(id, false);
        },
        true
      );

      const subscribeBtn = controls.querySelector('a[id^="SubscribeItemBtn"]');
      if (subscribeBtn) {
        // 高度对齐右侧「+」订阅按钮（读取其实际渲染高度）
        syncHeightWith(btn, subscribeBtn);
        controls.insertBefore(btn, subscribeBtn);
        // 布局/字体可能尚未就绪，下一帧再校正一次
        requestAnimationFrame(function () {
          syncHeightWith(btn, subscribeBtn);
        });
      } else {
        controls.appendChild(btn);
      }
    });

    return true;
  }

  // 把按钮放到操作按钮行（点赞/收藏/分享/添加到合集/举报）的最右侧
  function injectButton() {
    if (document.getElementById(BUTTON_ID)) return true; // 已注入

    const id = getWorkshopId();
    if (!id) return true; // 不是有效的条目页，不再重试

    // 仅在物品属于 L4D2（appid=550）时注入按钮
    if (!isAllowedGame()) return true;

    // 操作行容器 #ItemControls；兜底用「添加到合集」按钮所在行
    let row = document.getElementById("ItemControls");
    if (!row) {
      const anchor =
        document.getElementById("AddToCollectionBtn") ||
        document.getElementById("SubscribeItemBtn");
      row = anchor && anchor.parentElement && anchor.parentElement.parentElement;
    }
    if (!row) return false; // 稍后重试

    // 追加到该行末尾（举报按钮之后），即整排按钮的最右边
    row.appendChild(createButton(id));
    return true;
  }

  // 页面元素可能延迟渲染，轮询重试若干次
  let attempts = 0;
  const timer = setInterval(function () {
    attempts += 1;
    const rowDone = injectButton();
    // 合集页额外为每个条目注入按钮
    if (isCollectionPage() && isAllowedGame()) {
      injectCollectionItemButtons();
    }
    if (rowDone || attempts >= 20) {
      clearInterval(timer);
    }
  }, 250);

  // 合集列表可能是分批渲染的，监听 DOM 变化补注入
  // （不预先判断页面类型：合集也可能出现在 /sharedfiles/ 路径下）
  let scheduled = false;
  const observer = new MutationObserver(function () {
    if (scheduled) return;
    scheduled = true;
    setTimeout(function () {
      scheduled = false;
      if (isCollectionPage() && isAllowedGame()) {
        injectCollectionItemButtons();
      }
    }, 200);
  });
  observer.observe(document.body, { childList: true, subtree: true });
})();
