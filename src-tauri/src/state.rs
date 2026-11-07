use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard};

use tauri::{AppHandle, Manager};

use crate::downloads::DownloadManager;
use crate::error::{AppError, AppResult};
use crate::settings::Settings;

/// 全局共享状态：配置 + 配置落盘路径 + 下载队列。
pub struct AppState {
    settings: Mutex<Settings>,
    config_path: PathBuf,
    pub downloads: DownloadManager,
}

impl AppState {
    pub fn new(app: &AppHandle) -> Self {
        let dir = app
            .path()
            .app_config_dir()
            .unwrap_or_else(|_| PathBuf::from("."));
        let _ = std::fs::create_dir_all(&dir);
        let config_path = dir.join("settings.json");
        let settings = Settings::load(&config_path);
        let downloads = DownloadManager::default();
        // 并发数来自配置，重启后要还原上次的选择
        downloads.set_limit(settings.max_concurrent_downloads() as usize);

        Self {
            settings: Mutex::new(settings),
            config_path,
            downloads,
        }
    }

    fn lock(&self) -> AppResult<MutexGuard<'_, Settings>> {
        self.settings
            .lock()
            .map_err(|_| AppError::other("配置状态锁已损坏，请重启应用"))
    }

    pub fn settings(&self) -> AppResult<Settings> {
        Ok(self.lock()?.clone())
    }

    pub fn config_path(&self) -> &PathBuf {
        &self.config_path
    }

    /// 修改并落盘配置。
    pub fn mutate_settings<F>(&self, f: F) -> AppResult<Settings>
    where
        F: FnOnce(&mut Settings),
    {
        let next = {
            let mut guard = self.lock()?;
            f(&mut guard);
            guard.clone()
        };
        next.save(&self.config_path)?;
        Ok(next)
    }
}
