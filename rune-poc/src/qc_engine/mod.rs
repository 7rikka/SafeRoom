//! 主线完整质检引擎（v43）原样移植：
//!
//! - `qc.rs`：分类规则、问题汇总、`QcReport` 生成与合集作用域
//! - `ref_graph.rs`：VMT / MDL / 脚本 / RES / BSP 引用图与冗余判定
//! - `model_refs.rs`：MDL 贴图引用解析
//! - `vanilla.rs`：原版 pak01 索引（覆盖原版 / 音效 wave 引用）
//! - `vpk.rs`：与主线同构的只读 VPK 解析器（提供 `VpkArchive` / `VpkEntry`）
//! - `addons.rs` / `groups.rs` / `disk.rs`：`meta.json` 与合集的最小兼容层
//!
//! 与 Rune 侧原有的 `crate::qc`（路径归一化）/ `crate::vanilla`（轻量原版索引）
//! 分开存放，避免影响已有功能。

#![allow(dead_code)]

pub mod addons;
pub mod disk;
pub mod groups;
pub mod model_refs;
pub mod qc;
pub mod ref_graph;
pub mod vanilla;
pub mod vpk;

#[allow(unused_imports)]
pub use qc::QcReport;
#[allow(unused_imports)]
pub use vpk::VpkArchive;
