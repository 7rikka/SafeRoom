//! 浏览器扩展联动：`saferoom://item/<工坊ID>`、`saferoom://list/<合集ID>`。
//!
//! 与主线 `src-tauri/src/deeplink.rs` 对齐：链接由 `rune::single_instance` +
//! `AppSpec::on_open_url` 收进来（冷启动参数与运行中唤起都会到达同一个回调），
//! 这里只负责解析、去重并入下载队列；标题与封面由 `dlq` 的 worker 后台补。

use std::sync::{Arc, Mutex};

use crate::data::SettingsFile;
use crate::dlq::{NewTask, Queue};
use crate::net;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkKind {
    Item,
    Collection,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeepLink {
    pub id: String,
    pub kind: LinkKind,
}

#[allow(dead_code)]  // 数据模型字段，保留以兼容外部数据/解析结果
/// 一次深链的结果，给界面提示用。
#[derive(Debug, Clone)]
pub struct Notice {
    pub id: String,
    pub kind: LinkKind,
    pub ok: bool,
    pub title: Option<String>,
    pub error: Option<String>,
    pub duplicate: bool,
}

/// 从 `saferoom://` 链接里挖出工坊 id 和类型；只认 `item/mod/file` 与 `list/collection/collections`。
pub fn parse_link(url: &str) -> Option<DeepLink> {
    let raw = url.trim().trim_matches('"');
    let lower = raw.to_ascii_lowercase();
    let rest = if let Some(pos) = lower.find("saferoom:") {
        &raw[pos + "saferoom:".len()..]
    } else {
        raw
    };
    let body = rest.trim_start_matches('/');
    let (head, tail) = match body.split_once('/') {
        Some((head, tail)) => (head, tail),
        None => (body, ""),
    };
    let kind = match head.to_ascii_lowercase().as_str() {
        "item" | "mod" | "file" => LinkKind::Item,
        "list" | "collection" | "collections" => LinkKind::Collection,
        _ => return None,
    };
    let id: String = tail
        .trim_start_matches('/')
        .chars()
        .skip_while(|c| !c.is_ascii_digit())
        .take_while(|c| c.is_ascii_digit())
        .collect();
    // 工坊 id 至少 4 位；`saferoom://item/12` 这种明显是拼错的，别拿去请求
    if id.len() < 4 {
        return None;
    }
    Some(DeepLink { id, kind })
}

/// 单个物品立刻入队；合集交给后台解析（结果由 `poll` 消费）。
pub fn accept(
    url: &str,
    dlq: &Queue,
    settings: &SettingsFile,
    collection_slot: &Arc<Mutex<Option<Result<(String, Vec<(String, String)>), String>>>>,
) -> Option<Notice> {
    let link = parse_link(url)?;
    match link.kind {
        LinkKind::Item => {
            if dlq.has_active_for(&link.id) {
                return Some(Notice {
                    id: link.id,
                    kind: link.kind,
                    ok: true,
                    title: None,
                    error: None,
                    duplicate: true,
                });
            }
            let Some(lib) = settings.active_library().cloned() else {
                return Some(Notice {
                    id: link.id,
                    kind: link.kind,
                    ok: false,
                    title: None,
                    error: Some("还没有可用的 MOD 库，请先新建一个库".to_owned()),
                    duplicate: false,
                });
            };
            dlq.enqueue(NewTask::brief(
                link.id.clone(),
                format!("工坊物品 {}", link.id),
                String::new(),
                0,
                String::new(),
                &lib,
                Arc::new(settings.clone()),
            ));
            Some(Notice {
                id: link.id,
                kind: link.kind,
                ok: true,
                title: None,
                error: None,
                duplicate: false,
            })
        }
        LinkKind::Collection => {
            let cfg = settings.clone();
            let id = link.id.clone();
            if let Ok(mut g) = collection_slot.lock() {
                *g = None;
            }
            let slot = collection_slot.clone();
            std::thread::spawn(move || {
                let res = match net::fetch_item(&id, &cfg) {
                    Ok(item) if item.is_collection => {
                        let children: Vec<(String, String)> = item
                            .children
                            .iter()
                            .filter(|c| !c.id.is_empty())
                            .map(|c| (c.id.clone(), c.title.clone()))
                            .collect();
                        Ok((item.title.clone(), children))
                    }
                    Ok(item) => Ok((item.title.clone(), vec![(item.id.clone(), item.title.clone())])),
                    Err(e) => Err(e),
                };
                if let Ok(mut g) = slot.lock() {
                    *g = Some(res);
                }
            });
            Some(Notice {
                id: link.id,
                kind: link.kind,
                ok: true,
                title: None,
                error: None,
                duplicate: false,
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_links() {
        let a = parse_link("saferoom://item/2927231410").unwrap();
        assert_eq!(a.id, "2927231410");
        assert_eq!(a.kind, LinkKind::Item);
        let b = parse_link("\"saferoom://list/2927240371?x=1\"").unwrap();
        assert_eq!(b.id, "2927240371");
        assert_eq!(b.kind, LinkKind::Collection);
        assert!(parse_link("saferoom://item/12").is_none());
        assert!(parse_link("https://example.com").is_none());
    }
}
