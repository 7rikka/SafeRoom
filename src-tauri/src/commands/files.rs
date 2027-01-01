//! 路径打开、文件读写、配置包、外壳调用。

use super::prelude::*;

/// 在资源管理器里定位 vpk 文件。
#[tauri::command]
pub fn mod_reveal(
    state: State<'_, AppState>,
    library_id: Option<String>,
    file_name: String,
) -> AppResult<()> {
    let settings = state.settings()?;
    let ctx = libraries::open(&settings, library_id.as_deref())?;
    let path = addons::resolve_inside(&ctx.mods_dir, &file_name)?;
    open_in_file_manager(&path)
}

/// 打开当前库目录。
#[tauri::command]
pub fn addons_dir_open(state: State<'_, AppState>, library_id: Option<String>) -> AppResult<()> {
    let settings = state.settings()?;
    let ctx = libraries::open(&settings, library_id.as_deref())?;
    open_in_file_manager(&ctx.mods_dir)
}

/// 打开**游戏自带**的 addons 目录（与「当前库」无关）。
///
/// 设置页「游戏目录」那张卡写的是游戏安装位置，按钮就必须落到
/// `<游戏目录>/left4dead2/addons`。不能复用 `addons_dir_open`：那个按当前库解析，
/// 一切到自建库，点了打开的就是自建库目录，跟卡片上显示的路径对不上。
#[tauri::command]
pub fn game_addons_open(state: State<'_, AppState>) -> AppResult<()> {
    let settings = state.settings()?;
    let game_dir = settings.game_dir.clone().ok_or(AppError::GameDirMissing)?;
    let loc = locator::validate(&game_dir)
        .ok_or_else(|| AppError::InvalidPath("游戏目录已失效，请重新设置".to_string()))?;

    let addons = PathBuf::from(&loc.addons_dir);
    // 没装过 MOD 的游戏可能还没有 addons 目录，先建出来再打开，别让资源管理器报错
    std::fs::create_dir_all(&addons)?;
    open_in_file_manager(&addons)
}

/// 打开任意已存在路径（用于打开配置目录等）。
#[tauri::command]
pub fn path_open(path: String) -> AppResult<()> {
    let p = PathBuf::from(&path);
    if !p.exists() {
        return Err(AppError::InvalidPath(path));
    }
    open_in_file_manager(&p)
}

/// 在资源管理器里**定位**任意路径：文件会被选中。
///
/// 与 `path_open` 的区别是文件不在时不算失败——退回最近一层存在的父目录就好，
/// 返回值说明到底选中了没有（`addonlist.txt` 在自建库 / 没启用过 MOD 时可能还没生成）。
#[tauri::command]
pub fn path_reveal(path: String) -> AppResult<bool> {
    let p = PathBuf::from(&path);
    if p.exists() {
        open_in_file_manager(&p)?;
        return Ok(true);
    }

    let mut dir = p.parent().map(|d| d.to_path_buf());
    while let Some(d) = dir {
        if d.is_dir() {
            open_in_file_manager(&d)?;
            return Ok(false);
        }
        dir = d.parent().map(|x| x.to_path_buf());
    }
    Err(AppError::InvalidPath(path))
}

/// 文件体积上限：喷漆图片再大也就几十 MB，挡住误拖视频/压缩包把内存吃爆
const READ_FILE_MAX: u64 = 256 * 1024 * 1024;

/// 把本地文件的原始字节读回来（喷漆页把图片从资源管理器拖进来时用）。
///
/// 为什么要有这条命令：WebView2 里打开了窗口级拖放（`dragDropEnabled: true`），
/// 页面的 HTML5 `drop` 拿不到东西，只有 Tauri 那边给得到磁盘路径；而喷漆的
/// 解码/抽帧全在前端（canvas + ImageDecoder），需要的是字节而不是路径。
///
/// 返回 `ipc::Response` 而不是 `Vec<u8>`：后者会被序列化成 JSON 数字数组，
/// 一张 20 MB 的 GIF 会膨胀成几百 MB 文本，IPC 直接卡死。
#[tauri::command]
pub fn read_file_bytes(path: String) -> AppResult<tauri::ipc::Response> {
    let p = PathBuf::from(&path);
    let meta = std::fs::metadata(&p).map_err(AppError::Io)?;
    if !meta.is_file() {
        return Err(AppError::InvalidPath(path));
    }
    if meta.len() > READ_FILE_MAX {
        return Err(AppError::other(format!(
            "文件超过 {} MB，不能读进内存",
            READ_FILE_MAX / 1024 / 1024
        )));
    }
    Ok(tauri::ipc::Response::new(std::fs::read(&p)?))
}

/* ---------------- 配置备份包：导出 / 导入 ---------------- */

/// 配置目录里可导出的那几份文件（含大小与是否存在）。
#[tauri::command]
pub fn config_bundle_list(app: AppHandle) -> AppResult<Vec<crate::config_bundle::BundleFile>> {
    Ok(crate::config_bundle::list(&crate::portable::config_dir(&app)))
}

/// 把选中的几份文件打成 zip 写到 `dest`。
#[tauri::command]
pub fn config_bundle_export(
    app: AppHandle,
    items: Vec<String>,
    dest: String,
) -> AppResult<crate::config_bundle::ExportReport> {
    crate::config_bundle::export(
        &crate::portable::config_dir(&app),
        &items,
        Path::new(&dest),
    )
}

/// 看一眼 zip 里有什么（导入前先把可选项列给用户）。
#[tauri::command]
pub fn config_bundle_inspect(path: String) -> AppResult<crate::config_bundle::InspectReport> {
    crate::config_bundle::inspect(Path::new(&path))
}

/// 从 zip 还原选中的几份文件，旧文件先备份成 `.bak`。
#[tauri::command]
pub fn config_bundle_import(
    app: AppHandle,
    path: String,
    items: Vec<String>,
) -> AppResult<crate::config_bundle::ImportReport> {
    let report = crate::config_bundle::import(
        &crate::portable::config_dir(&app),
        Path::new(&path),
        &items,
    )?;
    // 收藏是启动时读进内存的（OnceLock），文件被覆盖后必须重读一遍，
    // 否则收藏页和列表里的星标还是导入前那份。settings 由前端另外调 settings_reload。
    if report.restored.iter().any(|name| name == "favorites.json") {
        crate::favorites::reload();
    }
    Ok(report)
}

/// 用系统默认程序打开一个 URL / 文件 / 文件夹（Windows 走 `ShellExecuteW`）。
///
/// **不要改回 `cmd /C start`**：cmd 会在 `&` `|` `^` 处拆分命令。链接来自工坊作者写的
/// 简介（`<a href>` 是别人写的），路径来自用户自己的目录名（`A & B` 完全合法），
/// 两者都能让「打开一个东西」变成「顺带执行一段命令」。
/// `ShellExecuteW` 收的是完整字符串，不经过任何命令行解析。
#[cfg(windows)]
pub(super) fn shell_open(target: &str) -> AppResult<()> {
    use windows::core::HSTRING;
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    // 带控制字符的字符串转 HSTRING 会截断，先挡掉
    if target.chars().any(|c| c.is_control()) {
        return Err(AppError::InvalidPath(target.to_string()));
    }
    let verb = HSTRING::from("open");
    let file = HSTRING::from(target);
    // 返回值 > 32 才算成功（沿用 Win16 时代的老约定）
    let code = unsafe { ShellExecuteW(None, &verb, &file, None, None, SW_SHOWNORMAL) };
    let raw = code.0 as isize;
    if raw <= 32 {
        return Err(AppError::other(format!(
            "系统没能打开「{target}」（错误码 {raw}）"
        )));
    }
    Ok(())
}

/// 在资源管理器里打开 `folder` 并选中 `item`（Windows `SHOpenFolderAndSelectItems`）。
///
/// 不 spawn 进程：由已经在跑的资源管理器去开窗并选中，既没有 `explorer /select,...`
/// 那条命令行，也不会撞上本机 `explorer <参数>` 直接「拒绝访问」的问题。
#[cfg(windows)]
fn select_in_folder(folder: &Path, item: &Path) -> AppResult<()> {
    use std::os::windows::ffi::OsStrExt;

    use windows::core::PCWSTR;
    use windows::Win32::System::Com::{
        CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE,
    };
    use windows::Win32::UI::Shell::Common::ITEMIDLIST;
    use windows::Win32::UI::Shell::{ILFree, SHOpenFolderAndSelectItems, SHParseDisplayName};

    // SHParseDisplayName 依赖 COM。命令跑在线程池线程上，不能假设这条线程已经初始化过；
    // 别的代码先初始化过会返回 RPC_E_CHANGED_MODE，不算错，也不用反初始化。
    let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) };
    let owned = hr.is_ok();

    let parse = |p: &Path| -> Option<*mut ITEMIDLIST> {
        let wide: Vec<u16> = p.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
        let mut pidl: *mut ITEMIDLIST = std::ptr::null_mut();
        let ok = unsafe { SHParseDisplayName(PCWSTR(wide.as_ptr()), None, &mut pidl, 0, None) }.is_ok();
        (ok && !pidl.is_null()).then_some(pidl)
    };

    let folder_pidl = parse(folder);
    let item_pidl = parse(item);
    let mut out = Err(AppError::InvalidPath(item.to_string_lossy().to_string()));
    if let (Some(fp), Some(ip)) = (folder_pidl, item_pidl) {
        let list = [ip as *const ITEMIDLIST];
        out = match unsafe { SHOpenFolderAndSelectItems(fp, Some(&list), 0) } {
            Ok(()) => Ok(()),
            Err(e) => Err(AppError::other(format!("资源管理器定位失败：{e}"))),
        };
    }
    if let Some(p) = item_pidl {
        unsafe { ILFree(Some(p)) };
    }
    if let Some(p) = folder_pidl {
        unsafe { ILFree(Some(p)) };
    }
    if owned {
        unsafe { CoUninitialize() };
    }
    out
}

/// 用系统默认浏览器打开链接（工坊页面等）。只允许 http/https。
#[tauri::command]
pub fn url_open(url: String) -> AppResult<()> {
    let target = url.trim();
    if !target.starts_with("https://") && !target.starts_with("http://") {
        return Err(AppError::InvalidPath(url));
    }

    #[cfg(windows)]
    {
        shell_open(target)
    }

    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open").arg(target).spawn()?;
        Ok(())
    }

    #[cfg(all(not(windows), not(target_os = "macos")))]
    {
        std::process::Command::new("xdg-open").arg(target).spawn()?;
        Ok(())
    }
}

/// 打开 Windows「设置 → 系统 → 开发者选项」页。
///
/// 不复用 `url_open`：那条只放行 http/https，而 `ms-settings:` 是 Windows 自己的
/// 设置协议。这里把目标写死成一个页面、不收任何参数，前端也就没有「让它开任意
/// 协议」的能力（走 `shell_open`，同样不经过命令行解析）。
///
/// 开发者模式值得单独开个口子：开了之后普通账号（非管理员）也能建符号链接，
/// 推送时不再一次次弹「用户账户控制」。这是我们最推荐用户打开的那个开关。
#[tauri::command]
pub fn dev_mode_open() -> AppResult<()> {
    #[cfg(windows)]
    {
        shell_open("ms-settings:developers")
    }
    #[cfg(not(windows))]
    {
        Err(AppError::Other(
            "只有 Windows 需要「开发者模式」".to_string(),
        ))
    }
}

/// 在 Steam 客户端里打开工坊页面。
///
/// 走 `steam://url/CommunityFilePage/<id>`：参数是 Steam 自己的社区路径，域名由客户端补，
/// 打开的是客户端里的工坊物品页，订阅按钮、评论区都在。
///
/// 不用 `steam://openurl/https://...`：那条要拼完整 URL（`&` `#` 进了 `cmd /C start`
/// 会被当成命令分隔符，必须一路转义），而且外面调它打开站外页面会被 Steam 直接忽略。
///
/// id 只收数字 —— 这条命令最后是一次 shell 调用，别的字符一个都不放进来。
/// 拼 Steam 工坊深链：`steam://url/CommunityFilePage/<id>`。
///
/// 单独拆出来是为了能测：这条最后要交给系统去拉起 Steam，测试里不能真去开窗口。
fn workshop_steam_url(raw: &str) -> AppResult<String> {
    let id = raw.trim();
    if id.is_empty() || !id.bytes().all(|b| b.is_ascii_digit()) {
        return Err(AppError::InvalidPath(raw.to_string()));
    }
    Ok(format!("steam://url/CommunityFilePage/{id}"))
}

#[tauri::command]
pub fn workshop_open_in_steam(id: String) -> AppResult<()> {
    let url = workshop_steam_url(&id)?;
    open_external(&url)?;
    logs::info("workshop", format!("在 Steam 中打开 {url}"));
    Ok(())
}

/// 把主窗口从托盘 / 最小化状态叫回来。
///
/// 前端目前没直接用它；留着是因为「关闭即隐藏」之后总会有人问
/// 「怎么把它调出来」，命令行 / 脚本也能用。
#[tauri::command]
pub fn window_reveal(app: tauri::AppHandle) {
    crate::tray::reveal(&app);
}

/// 把日志导出成文件，落在配置目录的 `logs/` 下（不弹保存框，少一步点击）。
///
/// 内容由前端拼好传进来，这样导出的就是「当前筛选看到的那几条」，
/// 和「复制」按钮的行为一致。
#[tauri::command]
pub fn debug_export(app: AppHandle, file_name: String, content: String) -> AppResult<String> {
    // 走 portable::config_dir：便携版要导出到 exe 旁边的 data\logs，不能写到 %APPDATA%
    let dir = crate::portable::config_dir(&app).join("logs");
    std::fs::create_dir_all(&dir)?;

    // 只留安全字符：文件名来自前端，不能让它带路径分隔符跑出去
    let safe: String = file_name
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.') { c } else { '_' })
        .collect();
    let target = dir.join(if safe.is_empty() { "debug.log".to_string() } else { safe });

    std::fs::write(&target, content)?;
    logs::info("debug", format!("日志已导出：{}", target.display()));
    Ok(target.to_string_lossy().to_string())
}

/// 把前端生成的图片写到用户选的路径（清单分享二维码的「保存图片」）。
///
/// 路径来自系统保存对话框，但这条命令前端可以任意调，所以仍然只放行图片后缀——
/// 别让它变成「往任意位置写任意内容」的后门。
#[tauri::command]
pub fn save_image(path: String, data: Vec<u8>) -> AppResult<String> {
    let target = std::path::PathBuf::from(&path);
    let ext = target
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    if !matches!(ext.as_str(), "png" | "svg" | "jpg" | "jpeg" | "webp") {
        return Err(AppError::other("只能保存为图片文件（png / svg）"));
    }
    if data.is_empty() {
        return Err(AppError::other("图片内容是空的，没有写入"));
    }
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(&target, &data)?;
    logs::info("cmd", format!("图片已保存：{}", target.display()));
    Ok(path)
}

/// 把前端拼好的文本写到用户选的路径（黑名单导出的 JSON 走这条）。
///
/// 和 `save_image` 同一套约束：路径来自系统保存对话框，但命令前端随时能调，
/// 所以只放行文本后缀，别让它变成「往任意位置写任意内容」的后门。
#[tauri::command]
pub fn save_text(path: String, content: String) -> AppResult<String> {
    let target = std::path::PathBuf::from(&path);
    let ext = target
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    if !matches!(ext.as_str(), "json" | "txt" | "cfg" | "vdf" | "ini" | "csv") {
        return Err(AppError::other(
            "只能保存为文本文件（json / txt / cfg / vdf / ini / csv）",
        ));
    }
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(&target, content)?;
    logs::info("cmd", format!("文本已导出：{}", target.display()));
    Ok(path)
}

/* ---------------- 内部工具 ---------------- */

/// 打开外部协议（`steam://` 这类），只允许白名单协议。
pub(super) fn open_external(target: &str) -> AppResult<()> {
    let allowed = ["steam://", "http://", "https://"];
    if !allowed.iter().any(|p| target.starts_with(p)) {
        return Err(AppError::InvalidPath(target.to_string()));
    }
    open_command(target)
}

pub(super) fn safe_stem(raw: &str) -> AppResult<String> {
    let cleaned: String = raw
        .trim()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                // 空白和标点一律换成下划线：这里要的是「能在资源管理器里双击的文件名」，
                // 保留冒号、斜杠之类的字符只会让后续落盘失败
                '_'
            }
        })
        .collect();
    let cleaned = cleaned.trim_matches('_').to_string();
    if cleaned.is_empty() {
        return Err(AppError::Other("文件名不能为空".to_string()));
    }
    Ok(cleaned)
}

pub(super) fn open_command(target: &str) -> AppResult<()> {
    #[cfg(windows)]
    {
        // 同一个理由：文件夹名里带 `&` 很常见，走 cmd 会被拆成两条命令
        shell_open(target)
    }

    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open").arg(target).spawn()?;
        Ok(())
    }

    #[cfg(all(not(windows), not(target_os = "macos")))]
    {
        std::process::Command::new("xdg-open").arg(target).spawn()?;
        Ok(())
    }
}

pub(super) fn open_in_file_manager(path: &Path) -> AppResult<()> {
    #[cfg(windows)]
    {
        // 不要 spawn `explorer <路径>` / `explorer /select,...`：本机实测 CreateProcess
        // 直接返回「拒绝访问 (os error 5)」，点「打开」就弹文件读写失败。
        // 改走 Shell：目录用 ShellExecuteW("open")，文件用 SHOpenFolderAndSelectItems
        // 让已经在跑的资源管理器打开所在目录并选中它——不新建进程，也没有命令行拼接。
        if path.is_dir() {
            return shell_open(&path.to_string_lossy());
        }
        if let Some(parent) = path.parent() {
            if select_in_folder(parent, path).is_ok() {
                return Ok(());
            }
            // 定位失败（Shell 不认这条路径等）至少把所在目录打开
            return shell_open(&parent.to_string_lossy());
        }
        Err(AppError::InvalidPath(path.to_string_lossy().to_string()))
    }

    #[cfg(target_os = "macos")]
    {
        let mut cmd = std::process::Command::new("open");
        if path.is_dir() {
            cmd.arg(path);
        } else {
            cmd.arg("-R").arg(path);
        }
        cmd.spawn()?;
        Ok(())
    }

    #[cfg(all(not(windows), not(target_os = "macos")))]
    {
        let target = if path.is_dir() {
            path.to_path_buf()
        } else {
            path.parent()
                .map(|p| p.to_path_buf())
                .ok_or_else(|| AppError::InvalidPath(path.to_string_lossy().to_string()))?
        };
        std::process::Command::new("xdg-open").arg(target).spawn()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 白名单之外的目标不许下发到系统（这里只测拒绝分支，不会真的拉起进程）。
    #[test]
    fn rejects_targets_outside_the_allowlist() {
    assert!(open_external("file:///C:/Windows/System32/calc.exe").is_err());
    assert!(open_external("ms-settings:privacy").is_err());
    }

    /// 「在 Steam 中打开」拼的是 `steam://url/CommunityFilePage/<id>`。
    ///
    /// 这条字符串会经 `cmd /C start` 交给系统，所以 id 必须是纯数字：
    /// 带 `&`、空格、引号的一律拒掉，别让用户粘进来的东西变成第二条命令。
    #[test]
    fn builds_steam_workshop_url() {
        assert_eq!(
            workshop_steam_url("2927231410").unwrap(),
            "steam://url/CommunityFilePage/2927231410"
        );
        // 首尾空白（从网页复制常带）容忍
        assert_eq!(
            workshop_steam_url("  2927231410  ").unwrap(),
            "steam://url/CommunityFilePage/2927231410"
        );
        assert!(workshop_steam_url("").is_err());
        assert!(workshop_steam_url("   ").is_err());
        assert!(workshop_steam_url("2927 231410").is_err());
        assert!(workshop_steam_url("2927231410&calc").is_err());
        assert!(workshop_steam_url("2927231410\" & calc & \"").is_err());
        assert!(workshop_steam_url("steam://url/CommunityFilePage/1").is_err());
        assert!(workshop_steam_url("合集").is_err());
    }
}
