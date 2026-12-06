//! 启动参数与游戏启动。

use super::prelude::*;
use super::*;

/* ---------------- 游戏启动参数 / 启动游戏 ---------------- */

/// 启动参数上限：Steam 那个启动选项框也就这么点地方，再长肯定是粘错了。
const MAX_LAUNCH_OPTIONS: usize = 400;

/// 规范化用户输入的启动参数：换行 / 制表符折成空格，连续空格压成一个，去掉首尾。
///
/// 只折叠空白、**不纠正参数拼写**——Steam 也是原样把这一串交给游戏的，
/// 这里擅自改写会让人误以为自己的参数生效了。
fn normalize_launch_options(raw: &str) -> AppResult<String> {
    let mut out = String::with_capacity(raw.len());
    let mut last_space = false;
    for ch in raw.chars() {
        let ch = if ch.is_whitespace() { ' ' } else { ch };
        if ch == ' ' {
            if last_space || out.is_empty() {
                continue;
            }
            last_space = true;
        } else {
            last_space = false;
        }
        out.push(ch);
    }
    let out = out.trim_end().to_string();
    if out.chars().count() > MAX_LAUNCH_OPTIONS {
        return Err(AppError::other(format!(
            "启动参数太长了（上限 {MAX_LAUNCH_OPTIONS} 个字符）"
        )));
    }
    Ok(out)
}

/// 把启动参数串切成一个个参数，支持用双引号（或单引号）包住带空格的值。
///
/// 和前端 `launch-options.ts::splitArgs` 是同一套规则：预览里看到几个参数，
/// 真正启动时就是几个，不会出现「预览对了、游戏没吃到」这种错位。
fn split_launch_args(raw: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;
    for ch in raw.chars() {
        match quote {
            Some(q) => {
                if ch == q {
                    quote = None;
                } else {
                    current.push(ch);
                }
            }
            None => {
                if ch == '"' || ch == '\'' {
                    quote = Some(ch);
                } else if ch.is_whitespace() {
                    if !current.is_empty() {
                        out.push(std::mem::take(&mut current));
                    }
                } else {
                    current.push(ch);
                }
            }
        }
    }
    if !current.is_empty() {
        out.push(current);
    }
    out
}

/// 保存游戏启动参数（设置页的输入框与常用参数按钮都落到这里）。空串表示清空。
#[tauri::command]
pub fn launch_options_set(state: State<'_, AppState>, options: String) -> AppResult<Settings> {
    let cleaned = normalize_launch_options(&options)?;
    let saved = state.mutate_settings(|s| s.launch_options = cleaned.clone())?;
    if cleaned.is_empty() {
        logs::info("steam", "已清空游戏启动参数");
    } else {
        logs::info("steam", format!("游戏启动参数已保存：{cleaned}"));
    }
    Ok(saved)
}

/// 把「启动选项」写进 Steam 账号配置（`localconfig.vdf`）。
///
/// 和 `launch_options_set` 不是一回事：那个只改本应用自己的设置文件，
/// 这个改的是 Steam 里那份，Effect 是「从 Steam 客户端启动也带同样的参数」。
/// Steam 必须完全退出，否则它退出时会把内存里的旧值写回去。
#[tauri::command]
pub async fn steam_launch_options_sync(
    options: String,
) -> AppResult<crate::steam_config::SyncReport> {
    // 读进来的是整个 localconfig.vdf（几 MB）再逐行改，别在主线程上做。
    tauri::async_runtime::spawn_blocking(move || crate::steam_config::sync_launch_options(&options))
        .await
        .map_err(|e| AppError::other(format!("同步启动选项异常: {e}")))?
}

/// 一次启动的结果，前端据此说明「走的是哪条路」。
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LaunchReport {
    /// `steam` = 走 Steam 协议；`exe` = 直接执行 left4dead2.exe
    pub via: String,
    pub args: Vec<String>,
    /// 退回 Steam 协议时的说明（比如 Steam 没在跑），正常为 `None`
    pub note: Option<String>,
}

/// 启动 L4D2。
///
/// **不管有没有参数，都优先直接执行 `left4dead2.exe`**：走 `steam://rungameid/550`
/// 时 Steam 会把它自己「启动选项」里那串塞进来，用户在应用里清空参数、期望的
/// 就是「一个参数都不带」，所以不能再借 Steam 的手。
///
/// 直接执行这条路要求 Steam 客户端已登录在跑。没填参数时可以退回 Steam 协议
/// （游戏照样能起来，但 Steam 里的启动选项会生效）；带了参数就只能报错，
/// 否则参数会被悄悄丢掉。
#[tauri::command]
pub fn game_launch(state: State<'_, AppState>, options: Option<String>) -> AppResult<LaunchReport> {
    let raw = options.unwrap_or_default();
    let args = split_launch_args(&raw);
    let with_args = !args.is_empty();
    let settings = state.settings()?;

    let Some(dir) = settings.game_dir.clone() else {
        return fallback_or_error(
            args,
            "还没设置游戏目录，没法带参数启动",
            "还没设置游戏目录",
        );
    };
    let exe = Path::new(&dir).join("left4dead2.exe");
    if !exe.is_file() {
        return fallback_or_error(
            args,
            &format!(
                "{} 下没找到 left4dead2.exe，请先在「游戏目录」里重新检测",
                dir
            ),
            "游戏目录里找不到 left4dead2.exe",
        );
    }
    if !steam_client_running() {
        return fallback_or_error(
            args,
            "Steam 客户端没在运行（游戏启动时要连它）。先打开 Steam 并登录，\
             或者改用「复制启动选项」粘贴进 Steam 的启动选项。",
            "Steam 客户端没在运行",
        );
    }

    let mut command = std::process::Command::new(&exe);
    command
        .args(&args)
        .current_dir(Path::new(&dir))
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
        .spawn()
        .map_err(|err| AppError::other(format!("启动 left4dead2.exe 失败：{err}")))?;
    if with_args {
        logs::info("steam", format!("已带参数启动游戏：{}", args.join(" ")));
    } else {
        logs::info("steam", "已直接启动游戏（未附加参数）");
    }
    Ok(LaunchReport {
        via: "exe".to_string(),
        args,
        note: None,
    })
}

/// 直接执行走不通时的两条路：没参数就退回 Steam 协议（并说明原因），
/// 有参数就报错——**绝不能把参数悄悄吞掉**。
fn fallback_or_error(
    args: Vec<String>,
    error: &str,
    reason: &str,
) -> AppResult<LaunchReport> {
    if !args.is_empty() {
        return Err(AppError::other(error));
    }
    open_external(GAME_URL)?;
    logs::warn("steam", format!("{reason}，无参数启动退回 Steam 协议"));
    Ok(LaunchReport {
        via: "steam".to_string(),
        args,
        note: Some(format!(
            "{reason}，这次交给 Steam 启动：Steam 里配的启动选项会生效"
        )),
    })
}

/// Steam 客户端是否登录在跑（`ActiveProcess\ActiveUser` 是当前登录的账号 id）。
///
/// 读不到就当作「在跑」：这条检查只是为了把失败说明白，
/// 不该因为注册表布局变了反倒把带参数启动整条路堵死。
#[cfg(windows)]
fn steam_client_running() -> bool {
    use winreg::RegKey;

    let Ok(key) = RegKey::predef(winreg::enums::HKEY_CURRENT_USER)
        .open_subkey(r"Software\Valve\Steam\ActiveProcess")
    else {
        return true;
    };
    match key.get_value::<u32, _>("ActiveUser") {
        Ok(user) => user != 0,
        Err(_) => true,
    }
}

#[cfg(not(windows))]
pub(crate) fn steam_client_running() -> bool {
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 启动参数：折叠空白别把引号里的空格吃掉，切分要认引号。
    #[test]
    fn normalizes_and_splits_launch_args() {
        assert_eq!(
            normalize_launch_options("  -novid   -console \n -windowed ").unwrap(),
            "-novid -console -windowed"
        );
        // 引号里的空格原样保留，否则半角空格一折叠，带空格的路径就废了
        assert_eq!(
            normalize_launch_options(r#"-language "schinese"  -novid"#).unwrap(),
            r#"-language "schinese" -novid"#
        );
        // 换行来自多行粘贴，必须折成空格而不是粘成一个词
        assert_eq!(
            normalize_launch_options("-novid\n-console").unwrap(),
            "-novid -console"
        );
        assert_eq!(normalize_launch_options("   ").unwrap(), "");
        assert!(normalize_launch_options(&"a".repeat(MAX_LAUNCH_OPTIONS + 1)).is_err());

        assert_eq!(
            split_launch_args("-novid -w 1920 -h 1080"),
            vec!["-novid", "-w", "1920", "-h", "1080"]
        );
        // 引号本身不进结果，包住的空格留在同一个参数里
        assert_eq!(
            split_launch_args(r#"+exec "my config.cfg" -console"#),
            vec!["+exec", "my config.cfg", "-console"]
        );
        // 引号没闭合时吃到结尾，不要整条丢掉
        assert_eq!(split_launch_args(r#"-x "abc"#), vec!["-x", "abc"]);
        assert!(split_launch_args("   ").is_empty());
    }
}
