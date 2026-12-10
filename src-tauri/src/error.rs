use serde::{Serialize, Serializer};

/// 应用统一错误类型。所有 `#[tauri::command]` 的 `Err` 分支都会以字符串形式
/// 传递到前端（见下方 `Serialize` 实现），前端直接展示 message 即可。
#[derive(Debug, thiserror::Error)]
pub enum AppError {
    #[error("文件读写失败: {0}")]
    Io(#[from] std::io::Error),

    #[error("解析失败: {0}")]
    Parse(String),

    #[error("还没有设置游戏目录，请先在「设置」里指定 Left 4 Dead 2 的安装路径")]
    GameDirMissing,

    #[error("路径无效: {0}")]
    InvalidPath(String),

    #[error("代理无效: {0}")]
    Proxy(String),

    #[error("找不到 addons 目录: {0}")]
    AddonsDirMissing(String),

    /// 用户主动取消（下载队列据此把任务标成「已取消」而不是「失败」）
    #[error("已取消")]
    Canceled,

    /// 被远端限流（HTTP 429）。
    ///
    /// 单独一类是为了让批量调用方能认出「这不是网络坏了，而是我打得太快」：
    /// 这种情况继续一条接一条地重试只会把限流时间越拖越长，正确做法是退避。
    #[error("{0}")]
    RateLimited(String),

    #[error("{0}")]
    Other(String),
}

impl AppError {
    pub fn parse(msg: impl Into<String>) -> Self {
        AppError::Parse(msg.into())
    }

    pub fn other(msg: impl Into<String>) -> Self {
        AppError::Other(msg.into())
    }

    /// 被远端限流：调用方应当退避，而不是当成普通网络失败继续重试。
    pub fn rate_limited(msg: impl Into<String>) -> Self {
        AppError::RateLimited(msg.into())
    }

    pub fn is_rate_limited(&self) -> bool {
        matches!(self, AppError::RateLimited(_))
    }
}

impl Serialize for AppError {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.to_string())
    }
}

pub type AppResult<T> = Result<T, AppError>;
