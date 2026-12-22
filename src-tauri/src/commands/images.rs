//! 图片元信息、保存与抓取。

use super::prelude::*;

/* ---------------- 工坊图片：大小探测 / 保存到本地 ---------------- */

/// 只放行 Steam 图床：URL 来自工坊数据，别让这两个命令变成通用下载器。
fn check_image_url(url: &str) -> AppResult<String> {
    let trimmed = url.trim();
    if !trimmed.starts_with("https://") {
        return Err(AppError::InvalidPath("只支持 https 图片链接".to_string()));
    }
    let host = trimmed.split_once("://").map(|x| x.1)
        .unwrap_or_default()
        .split('/')
        .next()
        .unwrap_or_default()
        .split(':')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    const ALLOW: &[&str] = &[
        "steamusercontent.com",
        "steamstatic.com",
        "akamaihd.net",
        "steampowered.com",
    ];
    let ok = ALLOW
        .iter()
        .any(|suffix| host == *suffix || host.ends_with(&format!(".{suffix}")));
    if !ok {
        return Err(AppError::InvalidPath(format!("不是 Steam 图床的地址：{host}")));
    }
    Ok(trimmed.to_string())
}

/// 文件名里去掉路径分隔符与 Windows 不允许的字符，兜底 `.jpg`。
fn safe_image_name(raw: &str, fallback: &str) -> String {
    let cleaned: String = raw
        .chars()
        .filter(|c| !matches!(c, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|'))
        .take(80)
        .collect();
    let name = cleaned.trim().trim_matches('.').trim();
    let name = if name.is_empty() { fallback } else { name };
    let lower = name.to_ascii_lowercase();
    if [".jpg", ".jpeg", ".png", ".webp", ".gif"]
        .iter()
        .any(|ext| lower.ends_with(ext))
    {
        name.to_string()
    } else {
        format!("{name}.jpg")
    }
}

/// 图片的字节数（`Content-Length`）。拿不到就返回 `None`，界面不显示大小即可。
#[tauri::command]
pub async fn image_meta(state: State<'_, AppState>, url: String) -> AppResult<Option<u64>> {
    let url = check_image_url(&url)?;
    // 图片也吃「设置 → 网络设置」里的全局代理（Steam 浏览加速运行中时由加速代理优先接管），跟工坊接口一个策略
    let proxy = state.settings().ok().and_then(|s| s.proxy_url());
    tauri::async_runtime::spawn_blocking(move || -> AppResult<Option<u64>> {
        let agent = workshop::http_agent(proxy.as_deref())?;
        // HEAD 被图床拒掉不算错误：这只是个「顺手显示大小」的附加信息
        let resp = match agent.head(&url).call() {
            Ok(resp) => {
                // HEAD 没有响应体，只记一次请求
                crate::netstat::count(crate::netstat::NetKind::Image);
                resp
            }
            Err(err) => {
                logs::net("image", format!("HEAD 拿不到大小 · {err}"));
                return Ok(None);
            }
        };
        Ok(crate::netstat::header_str(&resp, "Content-Length")
            .and_then(|v| v.trim().parse::<u64>().ok()))
    })
    .await
    .map_err(|e| AppError::other(format!("探测任务异常: {e}")))?
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedImage {
    pub path: String,
    pub bytes: u64,
}

/// 把看中的截图另存到本地（走跟 Steam 接口同一套代理）。
///
/// 顺序是「先下载再弹另存为」：下载失败时不该让用户白选一遍目录。
/// 用户取消对话框返回 `Ok(None)`，前端据此不弹提示。
#[tauri::command]
pub async fn image_save(
    app: AppHandle,
    state: State<'_, AppState>,
    url: String,
    name: String,
) -> AppResult<Option<SavedImage>> {
    let url = check_image_url(&url)?;
    let file_name = safe_image_name(&name, "saferoom-image");
    let proxy = state.settings().ok().and_then(|s| s.proxy_url());
    tauri::async_runtime::spawn_blocking(move || -> AppResult<Option<SavedImage>> {
        use tauri_plugin_dialog::DialogExt;

        let agent = workshop::http_agent(proxy.as_deref())?;
        let resp = agent
            .get(&url)
            .call()
            .map_err(|e| AppError::other(format!("下载图片失败：{e}")))?;
        // 图片不可能上百 MB，给个上限免得被异常响应写爆内存
        let bytes = crate::netstat::read_bytes(resp, crate::netstat::NetKind::Image, 64 * 1024 * 1024)?;
        if bytes.is_empty() {
            return Err(AppError::other("下载到的图片是空的"));
        }

        let picked = app
            .dialog()
            .file()
            .set_file_name(&file_name)
            .blocking_save_file();
        let Some(picked) = picked else {
            logs::info("image", "保存图片：用户取消");
            return Ok(None);
        };
        let path = picked
            .into_path()
            .map_err(|e| AppError::other(format!("这个保存位置不可用：{e}")))?;
        std::fs::write(&path, &bytes)?;
        let bytes_len = bytes.len() as u64;
        logs::info(
            "image",
            format!("图片已保存 · {} · {bytes_len} 字节", path.display()),
        );
        Ok(Some(SavedImage {
            path: path.display().to_string(),
            bytes: bytes_len,
        }))
    })
    .await
    .map_err(|e| AppError::other(format!("保存任务异常: {e}")))?
}

/// 简介里的图片可能有外链（imgur / 各种图床），WebView 直连常被墙。
/// 这里用后端把图抓回来，转成 `data:` URL 交给前端显示——走的是同一套代理策略。
///
/// 只放行公网 http(s)：简介是别人写的，别让它顺手去摸内网地址。
fn check_public_http(url: &str) -> AppResult<String> {
    let trimmed = url.trim();
    if !trimmed.starts_with("http://") && !trimmed.starts_with("https://") {
        return Err(AppError::InvalidPath("只支持 http/https 图片链接".to_string()));
    }
    let host = trimmed.split_once("://").map(|x| x.1)
        .unwrap_or_default()
        .split('/')
        .next()
        .unwrap_or_default()
        .split(':')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    let blocked = host.is_empty()
        || host == "localhost"
        || host.ends_with(".local")
        || host.starts_with("127.")
        || host.starts_with("10.")
        || host.starts_with("192.168.")
        || host.starts_with("169.254.")
        || host == "[::1]"
        || (host.starts_with("172.") && {
            let second: u8 = host
                .split('.')
                .nth(1)
                .and_then(|s| s.parse().ok())
                .unwrap_or(0);
            (16..=31).contains(&second)
        });
    if blocked {
        return Err(AppError::InvalidPath(format!("不抓内网地址：{host}")));
    }
    Ok(trimmed.to_string())
}

/// 把外链图片抓回来（`data:` URL）。简介里的图床直连常失败，落到这里兜底。
#[tauri::command]
pub async fn image_fetch(state: State<'_, AppState>, url: String) -> AppResult<String> {
    let url = check_public_http(&url)?;
    // 简介里的图（imgur 之类）同样走「设置 → 网络设置」那份全局代理
    let proxy = state.settings().ok().and_then(|s| s.proxy_url());
    tauri::async_runtime::spawn_blocking(move || -> AppResult<String> {
        use base64::Engine;

        let agent = workshop::http_agent(proxy.as_deref())?;
        let resp = agent
            .get(&url)
            .call()
            .map_err(|e| AppError::other(format!("取图失败：{e}")))?;
        let mime = crate::netstat::header_str(&resp, "Content-Type")
            .filter(|v| v.starts_with("image/"))
            .unwrap_or("image/jpeg")
            .to_string();
        // 简介里的配图一般几百 KB，给 8 MB 上限足够，也防着被超大响应拖死
        let bytes = crate::netstat::read_bytes(resp, crate::netstat::NetKind::Image, 8 * 1024 * 1024)?;
        if bytes.is_empty() {
            return Err(AppError::other("取回来的图片是空的"));
        }
        let b64 = base64::engine::general_purpose::STANDARD.encode(&bytes);
        Ok(format!("data:{mime};base64,{b64}"))
    })
    .await
    .map_err(|e| AppError::other(format!("取图任务异常: {e}")))?
}
