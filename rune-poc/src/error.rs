//! 主线解析模块（`weapons.rs` / `weapon_res.rs` / `kv.rs`）原样移植时的错误类型兼容层。
//!
//! 主线用 `AppError` / `AppResult<T>` 串联错误；Rune 版其余模块统一用 `String`。
//! 这里只保留武器解析用到的几个变体，并提供 `Display` 与 `From<String>` / `From<&str>`
//! 转换，调用方用 `.map_err(|e| e.to_string())` 接到 Rune 的 `String` 错误上。

use std::fmt;

#[derive(Debug, Clone)]
pub enum AppError {
    /// 解析失败：KeyValues / 脚本格式不对
    Parse(String),
    /// 路径无效：越界、空路径、绝对路径等
    InvalidPath(String),
    /// 其它（文案直接给用户看）
    Other(String),
}

impl AppError {
    pub fn parse(msg: impl Into<String>) -> Self {
        AppError::Parse(msg.into())
    }

    pub fn other(msg: impl Into<String>) -> Self {
        AppError::Other(msg.into())
    }
}

impl fmt::Display for AppError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AppError::Parse(s) => write!(f, "解析失败: {s}"),
            AppError::InvalidPath(s) => write!(f, "路径无效: {s}"),
            AppError::Other(s) => write!(f, "{s}"),
        }
    }
}

impl std::error::Error for AppError {}

impl From<String> for AppError {
    fn from(s: String) -> Self {
        AppError::Other(s)
    }
}

impl From<&str> for AppError {
    fn from(s: &str) -> Self {
        AppError::Other(s.to_owned())
    }
}

impl From<std::io::Error> for AppError {
    fn from(e: std::io::Error) -> Self {
        AppError::Other(format!("文件读写失败: {e}"))
    }
}

pub type AppResult<T> = Result<T, AppError>;
