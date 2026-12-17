//! 工具箱「人物资源」页：按人物归档官方模型 / 贴图 / 脚本 / 语音，并提供散装文件预览。

/// 人物目录：每个人物的四类资源数量（首次调用时按原版路径索引归档一次）。
#[tauri::command]
pub fn character_catalog() -> crate::characters::CharacterCatalog {
    crate::characters::catalog()
}

/// 某个人物名下的资源列表：分类 / 关键字 / 分页都在后端做。
#[tauri::command]
pub fn character_resources(
    id: String,
    category: Option<String>,
    query: Option<String>,
    ext: Option<String>,
    ref_script: Option<String>,
    page: Option<usize>,
    page_size: Option<usize>,
) -> crate::characters::CharacterPage {
    crate::characters::resources(
        &id,
        category.as_deref().unwrap_or("all"),
        query.as_deref().unwrap_or(""),
        ext.as_deref().unwrap_or("all"),
        ref_script.as_deref().unwrap_or("all"),
        page.unwrap_or(1),
        page_size.unwrap_or(60),
    )
}

/// 取某条语音在指定引用脚本里的原文片段（含上方 `//` 注释）。
#[tauri::command]
pub async fn character_ref_context(
    resource: String,
    script: String,
) -> crate::error::AppResult<Option<crate::characters::ScriptRefContext>> {
    tauri::async_runtime::spawn_blocking(move || {
        Ok(crate::characters::ref_context(&resource, &script))
    })
    .await
    .map_err(|e| crate::error::AppError::other(format!("读取脚本异常: {e}")))?
}

/// 读一个散装文件并按 VPK 条目同一套结构返回（文本 / 图片 / 音频 / 二进制）。
#[tauri::command]
pub async fn game_file_read(
    path: String,
    entry: String,
) -> crate::error::AppResult<crate::l4d2::vpk_write::VpkEntryView> {
    tauri::async_runtime::spawn_blocking(move || {
        crate::l4d2::vpk_write::read_loose_view(std::path::Path::new(&path), &entry)
    })
    .await
    .map_err(|e| crate::error::AppError::other(format!("读取文件异常: {e}")))?
}
