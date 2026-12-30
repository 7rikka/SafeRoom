//! IPC 命令。按功能拆到子模块，这里只做声明与再导出。
//!
//! `lib.rs` 的 `generate_handler!` 一路写作 `commands::xxx`，靠下面的 glob
//! 再导出兜住；`#[tauri::command]` 生成的 `__cmd__xxx` 宏也一并被带出来，
//! 所以拆分不影响 `lib.rs` 里那 180 多条登记。
//!
//! 子模块之间互相调用的辅助函数用 `pub(crate)` / `pub(super)`，并以
//! `use super::*;` 引入——跨模块依赖只有几处（`scan_library`、`open_external`
//! 之类），其余都还留在用到它的那个模块里。

mod accel_cmds;
mod apply;
mod authors;
mod bootstrap;
mod clipboard;
mod character_cmds;
mod debug;
mod files;
mod fonts;
mod images;
mod import_cmds;
mod launch;
mod library;
mod meta;
mod mods;
mod net;
mod perf;
mod organize;
mod organize_local;
mod qc_cmds;
mod servers_cmds;
mod settings;
mod smx_cmds;
mod sound_cache_cmds;
mod spray_cmds;
mod steam_cmds;
mod updates;
mod vanilla_cmds;
mod verify_cmds;
mod vpk_cmds;
mod weapons_cmds;
mod weapon_res_cmds;
mod workshop_cmds;

pub(crate) use accel_cmds::*;
pub(crate) use apply::*;
pub(crate) use authors::*;
pub(crate) use bootstrap::*;
pub(crate) use clipboard::*;
pub(crate) use character_cmds::*;
pub(crate) use debug::*;
pub(crate) use files::*;
pub(crate) use fonts::*;
pub(crate) use images::*;
pub(crate) use import_cmds::*;
pub(crate) use launch::*;
pub(crate) use library::*;
pub(crate) use meta::*;
pub(crate) use mods::*;
pub(crate) use net::*;
pub(crate) use perf::*;
pub(crate) use organize::*;
pub(crate) use organize_local::*;
pub(crate) use qc_cmds::*;
pub(crate) use servers_cmds::*;
pub(crate) use settings::*;
pub(crate) use smx_cmds::*;
pub(crate) use sound_cache_cmds::*;
pub(crate) use spray_cmds::*;
pub(crate) use steam_cmds::*;
pub(crate) use updates::*;
pub(crate) use vanilla_cmds::*;
pub(crate) use verify_cmds::*;
pub(crate) use vpk_cmds::*;
pub(crate) use weapons_cmds::*;
pub(crate) use weapon_res_cmds::*;
pub(crate) use workshop_cmds::*;

/// 原先 `commands.rs` 顶部那份 import 清单，挪进来让各子模块共享同一套名字。
///
/// 每个子模块开头都是 `use super::prelude::*;`，等价于拆分前那一个文件的全局作用域，
/// 省得为几十个符号各写一遍 import。
pub(crate) mod prelude {
    pub(crate) use std::path::{Path, PathBuf};
    pub(crate) use std::sync::atomic::{AtomicBool, Ordering};

    pub(crate) use serde::{Deserialize, Serialize};
    pub(crate) use tauri::{AppHandle, Emitter, Manager, State};

    pub(crate) use crate::debug_window;
    pub(crate) use crate::downloads;
    pub(crate) use crate::error::{AppError, AppResult};
    pub(crate) use crate::groups;
    pub(crate) use crate::import;
    pub(crate) use crate::l4d2::addons::{self, ModDetail, ModEntry, ScanResult};
    pub(crate) use crate::l4d2::locator::{self, GameLocation};
    pub(crate) use crate::l4d2::vpk_write;
    pub(crate) use crate::libraries::{self, LibraryContext};
    pub(crate) use crate::library_migrate;
    pub(crate) use crate::library_toggle;
    pub(crate) use crate::lists;
    pub(crate) use crate::logs;
    pub(crate) use crate::servers::{self, ServerInfo};
    pub(crate) use crate::settings::{
        InstallMode, LibraryEntry, LibraryKind, Settings, DOWNLOAD_EGRESS_CDN,
        DOWNLOAD_EGRESS_DIRECT, DOWNLOAD_EGRESS_FOLLOW, DOWNLOAD_EGRESS_PROXY, PROXY_MODE_ACCEL,
        PROXY_MODE_HTTP, PROXY_MODE_NONE, REQUEST_MODE_ANONYMOUS, REQUEST_MODE_OWN_KEY,
    };
    pub(crate) use crate::spray::{self, PixelFormat, SprayOptions};
    pub(crate) use crate::state::AppState;
    pub(crate) use crate::update;
    pub(crate) use crate::vtf;
    pub(crate) use crate::workshop::{self, WorkshopLookup};
}
