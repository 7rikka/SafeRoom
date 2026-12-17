//! 工具箱「原版路径」页：查询官方 VPK / 散装路径索引，看每条路径来自哪里、谁在生效。

/// 查询原版路径索引（关键字 / 筛选 / 排序 / 分页都在后端做）。
///
/// 索引在应用启动时按游戏目录建好并缓存，这里只读；换游戏目录需要重启才生效。
#[tauri::command]
pub fn vanilla_paths(
    query: Option<String>,
    coverage: Option<String>,
    source: Option<String>,
    sort: Option<String>,
    page: Option<usize>,
    page_size: Option<usize>,
) -> crate::vanilla::VanillaPage {
    crate::vanilla::query(
        query.as_deref().unwrap_or(""),
        coverage.as_deref().unwrap_or("all"),
        source.as_deref().unwrap_or("all"),
        sort.as_deref().unwrap_or("path"),
        page.unwrap_or(1),
        page_size.unwrap_or(100),
    )
}
