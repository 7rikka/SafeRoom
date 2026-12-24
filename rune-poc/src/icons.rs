use rune::Icon;

pub static SEARCH: Icon = Icon {
    name: "sr-search",
    view: 16.0,
    body: r#"<circle cx="7" cy="7" r="3.75" stroke="currentColor" stroke-width="1.3" fill="none"/><path d="M10 10L13 13" stroke="currentColor" stroke-width="1.3" stroke-linecap="round"/>"#,
};

/// 应用标记（对应原版 `BrandMark.vue`：深色圆角底 + 包裹箱 + 血红勾）。
pub static BRAND: Icon = Icon {
    name: "sr-brand",
    view: 128.0,
    body: r##"<defs><linearGradient id="srb" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#1b2029"/><stop offset="1" stop-color="#0b0d11"/></linearGradient></defs><rect x="1" y="1" width="126" height="126" rx="27" fill="url(#srb)" stroke="#2b323d"/><path d="M64 22 100 42v44L64 106 28 86V42z" fill="none" stroke="#e9edf3" stroke-width="6" stroke-linejoin="round"/><path d="M28 42 64 62l36-20M64 62v44" fill="none" stroke="#7d8794" stroke-width="5" stroke-linejoin="round"/><path d="M50 70l10 10 20-22" fill="none" stroke="#e8564a" stroke-width="7" stroke-linecap="round" stroke-linejoin="round"/>"##,
};

pub static WIN_MIN: Icon = Icon {
    name: "sr-win-min",
    view: 10.0,
    body: r#"<path d="M0 5h10" stroke="currentColor" stroke-width="1" fill="none"/>"#,
};
pub static WIN_MAX: Icon = Icon {
    name: "sr-win-max",
    view: 10.0,
    body: r#"<rect x="0.5" y="0.5" width="9" height="9" rx="1.2" stroke="currentColor" stroke-width="1" fill="none"/>"#,
};
pub static WIN_RESTORE: Icon = Icon {
    name: "sr-win-restore",
    view: 10.0,
    body: r#"<path d="M3.5 3.5V2.5h6v6h-1" stroke="currentColor" stroke-width="1" fill="none"/><rect x="0.5" y="3.5" width="6" height="6" rx="0.8" stroke="currentColor" stroke-width="1" fill="none"/>"#,
};
pub static WIN_CLOSE: Icon = Icon {
    name: "sr-win-close",
    view: 10.0,
    body: r#"<path d="M0.5 0.5l9 9M9.5 0.5l-9 9" stroke="currentColor" stroke-width="1" fill="none"/>"#,
};

// 24×24 描边图标：路径取自原版 `src/components/icon-paths.ts`，统一包一层 stroke 样式。
pub static REFRESH: Icon = Icon {
    name: "sr-refresh",
    view: 24.0,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M20 12a8 8 0 1 1-2.34-5.66"/><path d="M20 4v4h-4"/></g>"#,
};
pub static FOLDER: Icon = Icon {
    name: "sr-folder",
    view: 24.0,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M3 7a2 2 0 0 1 2-2h4l2 2h6a2 2 0 0 1 2 2v9a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z"/></g>"#,
};
pub static GRID: Icon = Icon {
    name: "sr-grid",
    view: 24.0,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><rect x="3" y="3" width="7" height="7" rx="1.5"/><rect x="14" y="3" width="7" height="7" rx="1.5"/><rect x="3" y="14" width="7" height="7" rx="1.5"/><rect x="14" y="14" width="7" height="7" rx="1.5"/></g>"#,
};
pub static LIST: Icon = Icon {
    name: "sr-list",
    view: 24.0,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M4 6h3M10.5 6H20"/><path d="M4 12h3M10.5 12H20"/><path d="M4 18h3M10.5 18H20"/></g>"#,
};
pub static MENU: Icon = Icon {
    name: "sr-menu",
    view: 24.0,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M4 7h16"/><path d="M4 12h16"/><path d="M4 17h16"/></g>"#,
};
pub static GALLERY: Icon = Icon {
    name: "sr-gallery",
    view: 24.0,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><rect x="3" y="4" width="8" height="7" rx="1.5"/><rect x="13" y="4" width="8" height="7" rx="1.5"/><rect x="3" y="13" width="8" height="7" rx="1.5"/><rect x="13" y="13" width="8" height="7" rx="1.5"/></g>"#,
};
pub static SLIDERS: Icon = Icon {
    name: "sr-sliders",
    view: 24.0,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M4 7h9M17 7h3M4 12h3M11 12h9M4 17h10M18 17h2"/><circle cx="15" cy="7" r="2"/><circle cx="9" cy="12" r="2"/><circle cx="16" cy="17" r="2"/></g>"#,
};
pub static CHECK: Icon = Icon {
    name: "sr-check",
    view: 24.0,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M4 12.5l5 5L20 6.5"/></g>"#,
};
pub static MINUS: Icon = Icon {
    name: "sr-minus",
    view: 24.0,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M5 12h14"/></g>"#,
};
pub static X: Icon = Icon {
    name: "sr-x",
    view: 24.0,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M6 6l12 12M18 6L6 18"/></g>"#,
};
pub static ALERT: Icon = Icon {
    name: "sr-alert",
    view: 24.0,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M12 3.5 21 19H3z"/><path d="M12 9.2v4.2"/><circle cx="12" cy="16.4" r="0.7" fill="currentColor" stroke="none"/></g>"#,
};
pub static BUG: Icon = Icon {
    name: "sr-bug",
    view: 24.0,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M8 2.6 9.9 4.5"/><path d="M16 2.6l-1.9 1.9"/><path d="M9 7.6V6.4a3 3 0 0 1 6 0v1.2"/><path d="M12 20.5c-3.2 0-5.7-2.5-5.7-5.7v-2.9a3.6 3.6 0 0 1 3.6-3.6h4.2a3.6 3.6 0 0 1 3.6 3.6v2.9c0 3.2-2.5 5.7-5.7 5.7"/><path d="M12 20.5v-8.6"/><path d="M6.6 9.3C4.7 9.1 3.2 7.5 3.2 5.5"/><path d="M6.3 13.2H2.6"/><path d="M3.2 21c0-2 1.6-3.7 3.6-3.8"/><path d="M20.8 5.5c0 2-1.5 3.6-3.4 3.8"/><path d="M21.4 13.2h-3.7"/><path d="M17.2 17.2c2 .1 3.6 1.8 3.6 3.8"/></g>"#,
};
pub static CROSSHAIR: Icon = Icon {
    name: "sr-crosshair",
    view: 24.0,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="8"/><path d="M12 2v4M12 18v4M2 12h4M18 12h4"/></g>"#,
};
pub static GAMEPAD: Icon = Icon {
    name: "sr-gamepad",
    view: 24.0,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><rect x="2.5" y="7" width="19" height="10" rx="4"/><path d="M7 10.5v3M5.5 12h3"/><circle cx="16" cy="11" r="0.8" fill="currentColor" stroke="none"/><circle cx="18.4" cy="13" r="0.8" fill="currentColor" stroke="none"/></g>"#,
};
pub static CLOCK: Icon = Icon {
    name: "sr-clock",
    view: 24.0,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="8.5"/><path d="M12 7.5V12l3 2"/></g>"#,
};
pub static TAG: Icon = Icon {
    name: "sr-tag",
    view: 24.0,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M20.6 12.4 12.4 20.6a2 2 0 0 1-2.8 0l-6.2-6.2a2 2 0 0 1-.6-1.4V5a2 2 0 0 1 2-2h8a2 2 0 0 1 1.4.6l6.4 6.4a2 2 0 0 1 0 2.4z"/><circle cx="7.5" cy="7.5" r="1.1"/></g>"#,
};
pub static USER: Icon = Icon {
    name: "sr-user",
    view: 24.0,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="8" r="4"/><path d="M4.5 20a7.5 7.5 0 0 1 15 0"/></g>"#,
};
pub static BOX: Icon = Icon {
    name: "sr-box",
    view: 24.0,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M12 2.8 21 7.4v9.2L12 21.2 3 16.6V7.4z"/><path d="M3 7.4l9 4.6 9-4.6M12 12v9.2"/></g>"#,
};
pub static INFO: Icon = Icon {
    name: "sr-info",
    view: 24.0,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="9"/><path d="M12 11v5.4"/><circle cx="12" cy="7.9" r="0.8" fill="currentColor" stroke="none"/></g>"#,
};
pub static EXTERNAL: Icon = Icon {
    name: "sr-external",
    view: 24.0,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M14 4h6v6"/><path d="M20 4l-8 8"/><path d="M9 6H6a2 2 0 0 0-2 2v10a2 2 0 0 0 2 2h10a2 2 0 0 0 2-2v-3"/></g>"#,
};
pub static POWER: Icon = Icon {
    name: "sr-power",
    view: 24.0,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M12 3v9"/><path d="M7 6.2a7 7 0 1 0 10 0"/></g>"#,
};
pub static SUN: Icon = Icon {
    name: "sr-sun",
    view: 24.0,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="4"/><path d="M12 2.6v2.2M12 19.2v2.2M4.2 4.2l1.6 1.6M18.2 18.2l1.6 1.6M2.6 12h2.2M19.2 12h2.2M4.2 19.8l1.6-1.6M18.2 5.8l1.6-1.6"/></g>"#,
};
pub static MOON: Icon = Icon {
    name: "sr-moon",
    view: 24.0,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M20.6 14.6A8.6 8.6 0 1 1 9.4 3.4a6.9 6.9 0 0 0 11.2 11.2z"/></g>"#,
};
pub static PALETTE: Icon = Icon {
    name: "sr-palette",
    view: 24.0,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M12 3a9 9 0 1 0 0 18c1.1 0 1.8-.8 1.8-1.8 0-.5-.2-.9-.5-1.2-.3-.3-.5-.7-.5-1.2 0-1 .8-1.8 1.8-1.8h2.1A4.3 4.3 0 0 0 21 10.7C21 6.4 17 3 12 3z"/><circle cx="8" cy="11.6" r="0.9" fill="currentColor" stroke="none"/><circle cx="10.6" cy="7.8" r="0.9" fill="currentColor" stroke="none"/><circle cx="15.2" cy="8.2" r="0.9" fill="currentColor" stroke="none"/></g>"#,
};
pub static HOME: Icon = Icon {
    name: "sr-home",
    view: 24.0,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M4 10.5 12 3l8 7.5"/><path d="M6.2 9.6V20h11.6V9.6"/><path d="M10 20v-5.2h4V20"/></g>"#,
};
pub static STORE: Icon = Icon {
    name: "sr-store",
    view: 24.0,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M3.5 9.5V19a1.5 1.5 0 0 0 1.5 1.5h14A1.5 1.5 0 0 0 20.5 19V9.5"/><path d="M2.6 9.5 5.2 4h13.6l2.6 5.5z"/><path d="M9.6 13.4a2.4 2.4 0 0 0 4.8 0"/></g>"#,
};
pub static PLUS: Icon = Icon {
    name: "sr-plus",
    view: 24.0,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M12 5v14M5 12h14"/></g>"#,
};
pub static DOWNLOAD: Icon = Icon {
    name: "sr-download",
    view: 24.0,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M12 3.6v10.8"/><path d="M7.6 10.4 12 14.8l4.4-4.4"/><path d="M4.6 19.4h14.8"/></g>"#,
};
pub static IMPORT: Icon = Icon {
    name: "sr-import",
    view: 24.0,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M12 3.4v9.2"/><path d="M8.2 8.8 12 12.6l3.8-3.8"/><path d="M4.6 15.6v2.6a2 2 0 0 0 2 2h10.8a2 2 0 0 0 2-2v-2.6"/></g>"#,
};
pub static TRASH: Icon = Icon {
    name: "sr-trash",
    view: 24.0,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M4 7h16"/><path d="M9.6 7V4.8h4.8V7"/><path d="M6.2 7l1 12.4h9.6L17.8 7"/></g>"#,
};
pub static LAYERS: Icon = Icon {
    name: "sr-layers",
    view: 24.0,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M12 3.2 3.2 8l8.8 4.8L20.8 8z"/><path d="M3.2 12.6 12 17.4l8.8-4.8"/><path d="M3.2 17 12 21.8 20.8 17"/></g>"#,
};
pub static WRENCH: Icon = Icon {
    name: "sr-wrench",
    view: 24.0,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M14.7 6.3a3.9 3.9 0 0 0 5 5L21 12l-3 3-8.5 8.5-2.5-2.5L15 13l-2-2-8 8 2.5 2.5"/><path d="M14.7 6.3 18 3l3 3-3.3 3.3"/></g>"#,
};
pub static SERVER: Icon = Icon {
    name: "sr-server",
    view: 24.0,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><rect x="3" y="3.5" width="18" height="7" rx="2"/><rect x="3" y="13.5" width="18" height="7" rx="2"/><path d="M7 7h.01M7 17h.01"/></g>"#,
};
pub static PENCIL: Icon = Icon {
    name: "sr-pencil",
    view: 24.0,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M4 20h4l10-10a2.8 2.8 0 0 0-4-4L4 16z"/><path d="M14.5 5.5 18.5 9.5"/></g>"#,
};
pub static PLAY: Icon = Icon {
    name: "sr-play",
    view: 24.0,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M8 5.2 19 12 8 18.8z"/></g>"#,
};
pub static PAUSE: Icon = Icon {
    name: "sr-pause",
    view: 24.0,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><rect x="7" y="5" width="3.6" height="14" rx="1.2"/><rect x="13.4" y="5" width="3.6" height="14" rx="1.2"/></g>"#,
};
pub static IMAGE: Icon = Icon {
    name: "sr-image",
    view: 24.0,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><rect x="3" y="4.5" width="18" height="15" rx="2"/><circle cx="8.5" cy="10" r="1.6"/><path d="M3.6 17.4 9 12.6l3.4 3 2.8-2.4 5.2 4.2"/></g>"#,
};
pub static PACKAGE: Icon = Icon {
    name: "sr-package",
    view: 24.0,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M12 2.8 21 7.4v9.2L12 21.2 3 16.6V7.4z"/><path d="M3 7.4l9 4.6 9-4.6"/><path d="M12 12v9.2"/><path d="M7.5 5 16.5 9.6"/></g>"#,
};
pub static ARROW_UP: Icon = Icon {
    name: "sr-arrowUp",
    view: 24.0,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M12 19V5"/><path d="M6.5 10.5 12 5l5.5 5.5"/></g>"#,
};
pub static ARROW_DOWN: Icon = Icon {
    name: "sr-arrowDown",
    view: 24.0,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M12 5v14"/><path d="M6.5 13.5 12 19l5.5-5.5"/></g>"#,
};
pub static SWAP: Icon = Icon {
    name: "sr-swap",
    view: 24.0,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M7.5 20.5v-17"/><path d="M4.5 6.5 7.5 3.5l3 3"/><path d="M16.5 3.5v17"/><path d="M13.5 17.5 16.5 20.5l3-3"/></g>"#,
};
pub static CHEVRON_LEFT: Icon = Icon {
    name: "sr-chevronLeft",
    view: 24.0,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M15 4.5 7.5 12 15 19.5"/></g>"#,
};
pub static CHEVRON_RIGHT: Icon = Icon {
    name: "sr-chevronRight",
    view: 24.0,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M9 4.5 16.5 12 9 19.5"/></g>"#,
};
pub static CHEVRON_DOWN: Icon = Icon {
    name: "sr-chevronDown",
    view: 24.0,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M4.5 9 12 16.5 19.5 9"/></g>"#,
};
pub static FILTER: Icon = Icon {
    name: "sr-filter",
    view: 24.0,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M3.5 5h17l-6.6 7.8V20l-3.8-2v-5.2z"/></g>"#,
};
pub static STAR: Icon = Icon {
    name: "sr-star",
    view: 24.0,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M12 3.8l2.5 5.1 5.6.8-4 4 1 5.6-5.1-2.7-5.1 2.7 1-5.6-4-4 5.6-.8z"/></g>"#,
};
pub static FILE: Icon = Icon {
    name: "sr-file",
    view: 24.0,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M14 3H7a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h10a2 2 0 0 0 2-2V8z"/><path d="M14 3v5h5"/></g>"#,
};
pub static COPY: Icon = Icon {
    name: "sr-copy",
    view: 24.0,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><rect x="9" y="9" width="11" height="11" rx="2"/><path d="M15 5.5A2.5 2.5 0 0 0 12.5 3h-6A2.5 2.5 0 0 0 4 5.5v6A2.5 2.5 0 0 0 6.5 14"/></g>"#,
};
pub static SHIELD: Icon = Icon {
    name: "sr-shield",
    view: 24.0,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M12 3 4.8 6v6.2c0 4.2 3 7.4 7.2 8.8 4.2-1.4 7.2-4.6 7.2-8.8V6z"/><path d="M8.8 12.2l2.2 2.2 4.2-4.4"/></g>"#,
};
pub static BAN: Icon = Icon {
    name: "sr-ban",
    view: 24.0,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="8.2"/><path d="M6.2 17.8 17.8 6.2"/></g>"#,
};
pub static KEY: Icon = Icon {
    name: "sr-key",
    view: 24.0,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><circle cx="8.6" cy="15.4" r="3.7"/><path d="M11.3 12.7 20 4"/><path d="M16.4 7.6l2.2 2.2"/><path d="M14 10l2.2 2.2"/></g>"#,
};
pub static EYE: Icon = Icon {
    name: "sr-eye",
    view: 24.0,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M2.5 12S6 5.8 12 5.8 21.5 12 21.5 12 18 18.2 12 18.2 2.5 12 2.5 12z"/><circle cx="12" cy="12" r="3.1"/></g>"#,
};
pub static EYE_OFF: Icon = Icon {
    name: "sr-eye-off",
    view: 24.0,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M4 4.5 20 19.5"/><path d="M9.9 6.2A9.7 9.7 0 0 1 12 5.8c6 0 9.5 6.2 9.5 6.2a17 17 0 0 1-3.4 4.1"/><path d="M6.4 7.9A17 17 0 0 0 2.5 12S6 18.2 12 18.2c1.2 0 2.3-.2 3.3-.6"/><path d="M9.8 9.9a3.1 3.1 0 0 0 4.3 4.3"/></g>"#,
};
pub static CONFLICT: Icon = Icon {
    name: "sr-conflict",
    view: 24.0,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M3.4 12h7"/><path d="M7.2 8.4 10.8 12l-3.6 3.6"/><path d="M20.6 12h-7"/><path d="M16.8 8.4 13.2 12l3.6 3.6"/></g>"#,
};
pub static VERIFY: Icon = Icon {
    name: "sr-verify",
    view: 24.0,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><rect x="5" y="4.2" width="14" height="16.4" rx="2.4"/><path d="M9 4.2v1.8a1.6 1.6 0 0 0 1.6 1.6h2.8A1.6 1.6 0 0 0 15 6V4.2"/><path d="M8.8 13.4l2 2 4-4.2"/></g>"#,
};
pub static STEAMID: Icon = Icon {
    name: "sr-steamid",
    view: 24.0,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><rect x="2.8" y="5.4" width="18.4" height="13.2" rx="2.4"/><circle cx="8.4" cy="10.8" r="2.1"/><path d="M5.6 16.4a3 3 0 0 1 5.6 0"/><path d="M14.2 10h4.2M14.2 13.2h3"/></g>"#,
};
pub static SPRAY: Icon = Icon {
    name: "sr-spray",
    view: 24.0,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M8.6 7.6h6.8v11.4a1.9 1.9 0 0 1-1.9 1.9h-3a1.9 1.9 0 0 1-1.9-1.9z"/><path d="M10.4 7.6V5.4h3.2v2.2"/><path d="M10.3 11.6h3.4"/><circle cx="18.6" cy="4.6" r=".95" fill="currentColor" stroke="none"/><circle cx="20.5" cy="7.3" r=".95" fill="currentColor" stroke="none"/><circle cx="18.6" cy="10" r=".95" fill="currentColor" stroke="none"/></g>"#,
};
pub static VPK: Icon = Icon {
    name: "sr-vpk",
    view: 24.0,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><rect x="3.6" y="4.6" width="16.8" height="14.8" rx="2.2"/><path d="M3.6 9.2h16.8"/><path d="M8.2 4.6v4.6M15.8 4.6v4.6"/><path d="M8.6 13.4h6.8M8.6 16.4h4.4"/></g>"#,
};
pub static LIBRARY: Icon = Icon {
    name: "sr-library",
    view: 24.0,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><rect x="3.4" y="4.4" width="7.6" height="15.2" rx="1.7"/><rect x="13" y="4.4" width="7.6" height="15.2" rx="1.7"/><path d="M5.8 8h2.8M15.4 8h2.8"/></g>"#,
};
pub static WORKSHOP: Icon = Icon {
    name: "sr-workshop",
    view: 24.0,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="8.4"/><path d="M3.6 12h16.8"/><path d="M12 3.6c2.6 2.5 2.6 14.4 0 16.8"/><path d="M12 3.6c-2.6 2.5-2.6 14.4 0 16.8"/></g>"#,
};
pub static GROUPS: Icon = Icon {
    name: "sr-groups",
    view: 24.0,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M3.6 7.6a2 2 0 0 1 2-2h3.4a2 2 0 0 1 1.5.7l1.5 1.9h5.4a2 2 0 0 1 2 2v7.2a2 2 0 0 1-2 2H5.6a2 2 0 0 1-2-2z"/></g>"#,
};
pub static LISTS: Icon = Icon {
    name: "sr-lists",
    view: 24.0,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><rect x="3.4" y="3.8" width="17.2" height="16.4" rx="2.2"/><path d="M7.6 8.6l1.6 1.6 3-3.2"/><path d="M7.6 15.2l1.6 1.6 3-3.2"/><path d="M14.4 9h3.4M14.4 15.6h3.4"/></g>"#,
};
pub static SERVERS: Icon = Icon {
    name: "sr-servers",
    view: 24.0,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><rect x="3.2" y="4.2" width="17.6" height="6.6" rx="1.9"/><rect x="3.2" y="13.2" width="17.6" height="6.6" rx="1.9"/><circle cx="6.9" cy="7.5" r=".95" fill="currentColor" stroke="none"/><circle cx="6.9" cy="16.5" r=".95" fill="currentColor" stroke="none"/><path d="M10.4 7.5h7.2M10.4 16.5h7.2"/></g>"#,
};
pub static UPDATE: Icon = Icon {
    name: "sr-update",
    view: 24.0,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M19.6 12a7.6 7.6 0 1 1-2.2-5.3"/><path d="M19.9 4.4v4.4h-4.4"/><path d="M12 9.2v6"/><path d="M9.6 12.8 12 15.2l2.4-2.4"/></g>"#,
};
pub static PROXY: Icon = Icon {
    name: "sr-proxy",
    view: 24.0,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><circle cx="5.6" cy="6.4" r="2.2"/><circle cx="18.4" cy="17.6" r="2.2"/><path d="M7.8 6.4h6.2a4.4 4.4 0 0 1 4.4 4.4v4.6"/></g>"#,
};
pub static LINK: Icon = Icon {
    name: "sr-link",
    view: 24.0,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M9.4 14.6 14.6 9.4"/><path d="M11 6.6l1.6-1.6a3.6 3.6 0 0 1 5.1 5.1l-1.6 1.6"/><path d="M13 17.4l-1.6 1.6a3.6 3.6 0 0 1-5.1-5.1l1.6-1.6"/></g>"#,
};
pub static AUDIO: Icon = Icon {
    name: "sr-audio",
    view: 24.0,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M4 10.2v3.6M8 7.2v9.6M12 4.6v14.8M16 7.2v9.6M20 10.2v3.6"/></g>"#,
};
pub static MAP: Icon = Icon {
    name: "sr-map",
    view: 24.0,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M3.4 6.8 9 4.4l6 2.4 5.6-2.4v12.4L15 19.2l-6-2.4-5.6 2.4z"/><path d="M9 4.4v12.4M15 6.8v12.4"/></g>"#,
};
pub static MODEL: Icon = Icon {
    name: "sr-model",
    view: 24.0,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M12 3.2 19.6 7.4v9.2L12 20.8 4.4 16.6V7.4z"/><path d="M4.4 7.4 12 11.6l7.6-4.2"/><path d="M12 11.6v9.2"/></g>"#,
};
pub static AUTHOR: Icon = Icon {
    name: "sr-author",
    view: 24.0,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><circle cx="8.8" cy="8.4" r="3.4"/><path d="M2.6 19.6a6.2 6.2 0 0 1 12.4 0"/><path d="M15.4 7.4h5.4M15.4 11h3.6"/></g>"#,
};

pub static NAV_ITEMS: [(&str, &Icon); 5] = [
    ("首页", &HOME),
    ("MOD 库", &LIBRARY),
    ("工坊", &WORKSHOP),
    ("下载", &DOWNLOAD),
    ("工具箱", &WRENCH),
];
