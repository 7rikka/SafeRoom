//! 作者缓存与收藏。

use super::prelude::*;

/* ---------------- 作者缓存 ---------------- */

/// 缓存里的全部作者（调试窗口的「作者缓存」面板直接铺这个）。
#[tauri::command]
pub fn authors_list() -> Vec<crate::authors::AuthorEntry> {
    crate::authors::all()
}

/// 清空作者缓存，返回清掉的条数。
#[tauri::command]
pub fn authors_clear() -> usize {
    crate::authors::clear()
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthorFilled {
    /// 这次补的是哪个**工坊物品**（前端按它更新列表里那一条）
    pub workshop_id: String,
    /// 作者 SteamID64（缓存里的键，同一个作者的多个 MOD 共用一条）
    pub author_id: String,
    pub name: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthorFillResult {
    /// 这次真正要去抓的条数（已经缓存过的不算）
    pub requested: usize,
    pub filled: Vec<AuthorFilled>,
    /// 抓失败的条数：网络不通、物品已下架都算，**不进缓存**，下次还能再试
    pub failed: usize,
}

/// 补一批没有昵称的工坊物品。
///
/// 前端在扫描后挑出「是工坊来源、但 author 为空」的 id 传进来。逐个抓网页有成本，
/// 所以一次最多 `limit` 个（默认 12）——抓太多不但慢，还容易被 steamcommunity 429。
#[tauri::command]
pub async fn authors_fill(
    state: State<'_, AppState>,
    ids: Vec<String>,
    limit: Option<usize>,
) -> AppResult<AuthorFillResult> {
    let settings = state.settings()?;
    let limit = limit.unwrap_or(12).clamp(1, 64);
    // 每个作者都要抓一次网页、中间还 sleep 250 ms，64 个能跑好几分钟。
    // 同步命令跑在主线程上，这段时间窗口会一直假死，必须挪到阻塞线程池。
    tauri::async_runtime::spawn_blocking(move || fill_authors(settings, ids, limit))
        .await
        .map_err(|e| AppError::other(format!("补作者任务异常: {e}")))?
}

fn fill_authors(settings: Settings, ids: Vec<String>, limit: usize) -> AppResult<AuthorFillResult> {
    let mut queue: Vec<String> = Vec::new();
    for raw in ids {
        let id = raw.trim().to_string();
        // 只认纯数字：它会被拼进 URL，别让奇怪的东西漏进去
        if id.is_empty() || !id.chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        if queue.contains(&id) {
            continue;
        }
        queue.push(id);
        if queue.len() >= limit {
            break;
        }
    }

    let requested = queue.len();
    let mut filled = Vec::new();
    let mut failed = 0usize;
    for (index, id) in queue.iter().enumerate() {
        // 连着抓会被限流，间隔一下；第一个不用等
        if index > 0 {
            std::thread::sleep(std::time::Duration::from_millis(250));
        }
        // 昵称和作者 id 都在同一页上：id 来自「创建者」区块里那个 profiles 链接，
        // 缓存按它建键（同一个作者的其他 MOD 立刻跟着有名字）
        let got = workshop::page_desc(id, &settings).and_then(|page| {
            let name = page.author_name?.trim().to_string();
            let author_id = page.author_id?;
            (!name.is_empty()).then_some((author_id, name))
        });
        match got {
            Some((author_id, name)) => {
                crate::authors::remember(&author_id, &name);
                filled.push(AuthorFilled {
                    workshop_id: id.clone(),
                    author_id,
                    name,
                });
            }
            None => {
                failed += 1;
                crate::logs::warn(
                    "authors",
                    format!("补作者失败：{id}（网页没抓到昵称或作者 id）"),
                );
            }
        }
    }
    if requested > 0 {
        crate::logs::info(
            "authors",
            format!("补作者：{requested} 个待补，成功 {} 个，失败 {failed} 个", filled.len()),
        );
    }
    Ok(AuthorFillResult {
        requested,
        filled,
        failed,
    })
}

/* ---------------- 创意工坊收藏 ---------------- */

/// 全部收藏，最近收的在前。
#[tauri::command]
pub fn favorites_list() -> Vec<crate::favorites::FavoriteItem> {
    crate::favorites::list()
}

/// 收藏一条（带上当时的标题 / 封面 / 订阅数快照）。
///
/// 返回整份列表：前端拿到就整体替换，不用自己 splice，「同一条点两次」也不会出现两行。
#[tauri::command]
pub fn favorites_add(item: crate::favorites::FavoriteItem) -> Vec<crate::favorites::FavoriteItem> {
    crate::favorites::add(item)
}

/// 取消收藏（本来就没有也算成功），返回整份列表。
#[tauri::command]
pub fn favorites_remove(id: String) -> Vec<crate::favorites::FavoriteItem> {
    crate::favorites::remove(&id)
}
