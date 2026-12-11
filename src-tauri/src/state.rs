use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

use tauri::AppHandle;

use crate::cdn_ip::CdnJob;
use crate::downloads::DownloadManager;
use crate::error::{AppError, AppResult};
use crate::settings::Settings;
use crate::conflict_job::ConflictJob;
use crate::verify_job::VerifyJob;

/// 旧的应用标识（曾用项目名），配置还留在 `%APPDATA%\<旧标识>` 里。
const LEGACY_IDENTIFIER: &str = "com.l4d2.modmanager";

/// 全局共享状态：配置 + 配置落盘路径 + 下载队列 + 全库校验任务 + 冲突检测任务。
pub struct AppState {
    settings: Mutex<Settings>,
    config_path: PathBuf,
    pub downloads: DownloadManager,
    /// 全库校验的状态机（同一时间只跑一轮）
    pub verify: VerifyJob,
    /// 包内路径冲突检测的状态机（同一时间只跑一轮）
    pub conflicts: ConflictJob,
    /// CDN 节点优选测速的状态机（同一时间只跑一轮）
    pub cdn: CdnJob,
    /// 推送方式预检的缓存（`(键, 时间, 结果)`）。
    ///
    /// 预检要往磁盘上建/删临时链接，被实时扫描拖慢时一次能到好几秒；而结果在
    /// 「库 / 安装方式 / 游戏目录」不变时几乎不会变。同一次运行里连点几次「应用」，
    /// 只有第一次真的去探。
    probe: Mutex<Option<(String, std::time::Instant, crate::libraries::InstallProbe)>>,
}

impl AppState {
    pub fn new(app: &AppHandle) -> Self {
        // 便携模式会把这个目录指到 exe 旁边的 `data\`，其余照旧走 %APPDATA%
        let dir = crate::portable::config_dir(app);
        let _ = std::fs::create_dir_all(&dir);
        let config_path = dir.join("settings.json");
        migrate_legacy_config(&config_path, &dir);
        let settings = Settings::load(&config_path);
        // 原版路径索引只读一次：判「这个文件是不是顶掉了原版」、以及判 MOD 里的
        // 同名音效是否冗余，都要查它（官方 pak + 散装目录，约 4 万条路径）
        crate::vanilla::init(settings.game_dir.as_deref());
        // 节点缓存和配置放一起：换库不影响它。这里只读盘，不联网
        crate::cdn_ip::init(&dir);
        // 网络流量账本也放这里，跨启动累计
        crate::netstat::init(&dir);
        // 下载出口（直连 / 代理 / IP 优选）：正在跑的下载线程读的就是这份
        crate::egress::sync(&settings);
        let downloads = DownloadManager::default();
        // 下载记录（含历史）落盘到配置文件旁边：重启后队列不该凭空消失
        downloads.attach_store(dir.join("downloads.json"));
        downloads.restore();
        // 并发数来自配置，重启后要还原上次的选择
        downloads.set_limit(settings.max_concurrent_downloads() as usize);

        Self {
            settings: Mutex::new(settings),
            config_path,
            downloads,
            verify: VerifyJob::default(),
            conflicts: ConflictJob::default(),
            cdn: CdnJob::default(),
            probe: Mutex::new(None),
        }
    }

    /// 取缓存里的预检结果；键不符或超过 [`PROBE_TTL`] 就当没有。
    pub fn probe_cached(&self, key: &str) -> Option<crate::libraries::InstallProbe> {
        const PROBE_TTL: std::time::Duration = std::time::Duration::from_secs(60);
        let guard = self.probe.lock().ok()?;
        let (k, at, probe) = guard.as_ref()?;
        (k == key && at.elapsed() < PROBE_TTL).then(|| probe.clone())
    }

    pub fn probe_store(&self, key: String, probe: crate::libraries::InstallProbe) {
        if let Ok(mut guard) = self.probe.lock() {
            *guard = Some((key, std::time::Instant::now(), probe));
        }
    }

    fn lock(&self) -> AppResult<MutexGuard<'_, Settings>> {
        self.settings
            .lock()
            .map_err(|_| AppError::other("配置状态锁已损坏，请重启应用"))
    }

    pub fn settings(&self) -> AppResult<Settings> {
        let settings = self.lock()?.clone();
        // 作者缓存放在库内 `.saferoom`：顺手把它指到当前库。
        // 这里开销只有一次路径比较（`bind` 目录没变就直接返回），
        // 但能保证工坊页这种不打开库的命令也写到正确的库里。
        if let Some(library) = settings.active_library() {
            crate::authors::bind(&crate::mods_meta::state_dir(Path::new(&library.path)));
        }
        Ok(settings)
    }

    pub fn config_path(&self) -> &PathBuf {
        &self.config_path
    }

    /// 修改并落盘配置。
    ///
    /// 两件事必须一起做对：
    /// 1. **写盘留在锁内**。以前是「加锁改内存 → 放锁 → 写文件」，两个并发调用会各自
    ///    带着自己的快照去写，后落盘的那份把前一份的改动整份覆盖掉（用户看到的就是
    ///    「刚改的设置自己变回去了」）；两次 `fs::write` 交错还会写出半截 JSON。
    /// 2. **写成功才提交内存**。先改内存再写盘，写失败时内存和磁盘就不一致了，下一次
    ///    读到的还是旧值，界面却已经显示新值。这里在副本上改、写盘成功再换掉。
    pub fn mutate_settings<F>(&self, f: F) -> AppResult<Settings>
    where
        F: FnOnce(&mut Settings),
    {
        let next = {
            let mut guard = self.lock()?;
            let mut candidate = guard.clone();
            f(&mut candidate);
            // 这一句在锁内：同一时刻只可能有一个写者在动这个文件
            candidate.save(&self.config_path)?;
            *guard = candidate.clone();
            candidate
        };
        // 下载出口是全局的、被正在跑的线程读取：任何改设置的路径都顺手同步一次，
        // 不然从设置页 / 深链 / 导入备份改的出口，跑着的下载线程看不到
        crate::egress::sync(&next);
        Ok(next)
    }

    /// 从磁盘重读配置（导入备份后用）：库列表、代理、下载参数立刻按新配置走。
    pub fn reload_settings(&self) -> AppResult<Settings> {
        let fresh = Settings::load(&self.config_path);
        *self.lock()? = fresh.clone();
        crate::egress::sync(&fresh);
        Ok(fresh)
    }
}

/// 应用标识改成 `com.saferoom.app` 后配置目录跟着变了。
/// 新目录里还没有 `settings.json` 时，把旧标识目录下的那份拷过来，
/// 否则升级一次库列表、代理、下载设置就全丢。只拷一份，旧目录原样留着。
fn migrate_legacy_config(config_path: &Path, dir: &Path) {
    if config_path.is_file() {
        return;
    }
    let Some(parent) = dir.parent() else {
        return;
    };
    let legacy = parent.join(LEGACY_IDENTIFIER).join("settings.json");
    if !legacy.is_file() {
        return;
    }
    match std::fs::copy(&legacy, config_path) {
        Ok(_) => crate::logs::info(
            "app",
            format!("已迁移旧配置：{} → {}", legacy.display(), config_path.display()),
        ),
        Err(err) => crate::logs::warn("app", format!("迁移旧配置失败（{err}），按默认设置启动")),
    }
}
