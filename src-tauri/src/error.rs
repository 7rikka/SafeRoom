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

    /// 是不是「磁盘写满了」这类错误。
    ///
    /// 下载 / 复制 / 校验写盘、自动启用写游戏目录，任何一步撞上它都不该让队列
    /// 继续一条接一条地失败：调用方据此把整队暂停下来，等用户腾出空间。
    pub fn is_disk_full(&self) -> bool {
        // Windows: ERROR_DISK_FULL(112) / ERROR_HANDLE_DISK_FULL(39)；POSIX: ENOSPC(28)
        if let AppError::Io(err) = self {
            if matches!(err.raw_os_error(), Some(112) | Some(39) | Some(28)) {
                return true;
            }
        }
        let text = self.to_string();
        let lower = text.to_ascii_lowercase();
        text.contains("磁盘空间不足")
            || lower.contains("no space left on device")
            || lower.contains("disk full")
            || lower.contains("not enough space")
    }
}

impl Serialize for AppError {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.to_string())
    }
}

pub type AppResult<T> = Result<T, AppError>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disk_full_errors_are_recognized() {
        // Windows 的 ERROR_DISK_FULL / ERROR_HANDLE_DISK_FULL
        assert!(AppError::Io(std::io::Error::from_raw_os_error(112)).is_disk_full());
        assert!(AppError::Io(std::io::Error::from_raw_os_error(39)).is_disk_full());
        // 下载前预检 / 包装成文字的错误
        assert!(AppError::other("磁盘空间不足：这次还要下载 2.0 GB，目标盘只剩 100.0 MB。").is_disk_full());
        assert!(AppError::other("启用失败：No space left on device").is_disk_full());

        // 别的错误不能被误判
        assert!(!AppError::Io(std::io::Error::from_raw_os_error(2)).is_disk_full());
        assert!(!AppError::other("解析直链失败：HTTP 404").is_disk_full());
        assert!(!AppError::Canceled.is_disk_full());
    }
}
