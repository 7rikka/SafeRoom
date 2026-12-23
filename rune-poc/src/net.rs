//! 网络访问（Steam 工坊接口 / 封面 / 下载）与工坊链接解析。

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::data::SettingsFile;

const API_URL: &str =
    "https://api.steampowered.com/ISteamRemoteStorage/GetPublishedFileDetails/v1/";
const COLLECTION_URL: &str =
    "https://api.steampowered.com/ISteamRemoteStorage/GetCollectionDetails/v1/";

/// 从用户输入里提取工坊物品 id：纯数字、`?id=123`、`CommunityFilePage/123`、末尾数字段。
pub fn parse_id(input: &str) -> Option<String> {
    let raw = input.trim();
    if raw.is_empty() {
        return None;
    }
    if raw.chars().all(|c| c.is_ascii_digit()) {
        return Some(raw.to_owned());
    }
    for key in ["?id=", "&id="] {
        if let Some(pos) = raw.find(key) {
            let rest = &raw[pos + key.len()..];
            let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
            if !digits.is_empty() {
                return Some(digits);
            }
        }
    }
    if let Some(pos) = raw.find("CommunityFilePage/") {
        let rest = &raw[pos + "CommunityFilePage/".len()..];
        let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
        if !digits.is_empty() {
            return Some(digits);
        }
    }
    let tail: String = raw
        .rsplit('/')
        .next()
        .unwrap_or("")
        .chars()
        .take_while(|c| c.is_ascii_digit())
        .collect();
    (!tail.is_empty()).then_some(tail)
}

/// 按设置里的全局 HTTP 代理构造 ureq Agent；没填代理就直连（不读系统环境变量）。
pub fn agent(settings: &SettingsFile) -> ureq::Agent {
    let mut b = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(20)))
        .user_agent("SafeRoom/0.0.1 (Rune prototype)");
    let proxy = settings
        .proxy
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    match proxy {
        Some(p) => {
            let url = if p.starts_with("http://") || p.starts_with("https://") {
                p.to_owned()
            } else {
                format!("http://{p}")
            };
            match ureq::Proxy::new(&url) {
                Ok(px) => b = b.proxy(Some(px)),
                Err(_) => b = b.proxy(None),
            }
        }
        None => b = b.proxy(None),
    }
    ureq::Agent::new_with_config(b.build())
}

#[derive(Default, Clone)]
pub struct WorkshopChild {
    pub id: String,
    pub title: String,
    pub size: u64,
    pub file_url: String,
    pub preview_url: String,
}

#[derive(Default, Clone)]
pub struct WorkshopItem {
    pub id: String,
    pub title: String,
    pub description: String,
    pub creator: String,
    pub preview_url: String,
    pub preview: Option<Vec<u8>>,
    pub file_size: u64,
    pub time_updated: u64,
    pub file_url: String,
    pub tags: Vec<String>,
    pub is_collection: bool,
    pub children: Vec<WorkshopChild>,
}

fn get_text(agent: &ureq::Agent, url: &str) -> Result<String, String> {
    let resp = agent
        .get(url)
        .call()
        .map_err(|e| format!("请求失败：{e}"))?;
    let mut text = String::new();
    resp.into_body()
        .into_reader()
        .take(4 * 1024 * 1024)
        .read_to_string(&mut text)
        .map_err(|e| format!("读取响应失败：{e}"))?;
    Ok(text)
}

fn get_bytes(agent: &ureq::Agent, url: &str, limit: u64) -> Result<Vec<u8>, String> {
    let resp = agent
        .get(url)
        .call()
        .map_err(|e| format!("请求失败：{e}"))?;
    let mut out = Vec::new();
    resp.into_body()
        .into_reader()
        .take(limit)
        .read_to_end(&mut out)
        .map_err(|e| format!("读取响应失败：{e}"))?;
    Ok(out)
}

fn details_json(agent: &ureq::Agent, ids: &[String]) -> Result<Vec<Value>, String> {
    let mut form: Vec<(String, String)> = Vec::with_capacity(ids.len() + 1);
    form.push(("itemcount".to_owned(), ids.len().to_string()));
    for (i, id) in ids.iter().enumerate() {
        form.push((format!("publishedfileids[{i}]"), id.clone()));
    }
    let pairs: Vec<(&str, &str)> = form.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
    let resp = agent
        .post(API_URL)
        .send_form(pairs)
        .map_err(|e| format!("请求 Steam 接口失败：{e}"))?;
    let mut text = String::new();
    resp.into_body()
        .into_reader()
        .take(4 * 1024 * 1024)
        .read_to_string(&mut text)
        .map_err(|e| format!("读取响应失败：{e}"))?;
    let json: Value = serde_json::from_str(&text).map_err(|e| format!("解析接口响应失败：{e}"))?;
    let arr = json
        .pointer("/response/publishedfiledetails")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    Ok(arr)
}

fn collection_children(agent: &ureq::Agent, id: &str) -> Option<Vec<(String, i64)>> {
    let resp = agent
        .post(COLLECTION_URL)
        .send_form([("collectioncount", "1"), ("publishedfileids[0]", id)])
        .ok()?;
    let mut text = String::new();
    resp.into_body()
        .into_reader()
        .take(1024 * 1024)
        .read_to_string(&mut text)
        .ok()?;
    let json: Value = serde_json::from_str(&text).ok()?;
    let entry = json.pointer("/response/collectiondetails/0")?;
    if entry.get("result").and_then(|v| v.as_i64()) != Some(1) {
        return None;
    }
    let mut out = Vec::new();
    for child in entry
        .get("children")
        .and_then(|v| v.as_array())
        .into_iter()
        .flatten()
    {
        if let Some(id) = child.get("publishedfileid").and_then(|v| v.as_str()) {
            let ft = child.get("filetype").and_then(|v| v.as_i64()).unwrap_or(0);
            out.push((id.to_owned(), ft));
        }
    }
    Some(out)
}

fn parse_detail(v: &Value, id: &str) -> WorkshopItem {
    let s = |key: &str| {
        v.get(key)
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .to_owned()
    };
    let u = |key: &str| -> u64 {
        match v.get(key) {
            Some(Value::String(s)) => s.parse().unwrap_or(0),
            Some(Value::Number(n)) => n.as_u64().unwrap_or(0),
            _ => 0,
        }
    };
    let tags: Vec<String> = v
        .get("tags")
        .and_then(|t| t.as_array())
        .into_iter()
        .flatten()
        .filter_map(|t| t.get("tag").and_then(|x| x.as_str()).map(str::to_owned))
        .collect();
    WorkshopItem {
        id: id.to_owned(),
        title: s("title"),
        description: s("description"),
        creator: s("creator"),
        preview_url: s("preview_url"),
        preview: None,
        file_size: u("file_size"),
        time_updated: u("time_updated"),
        file_url: s("file_url"),
        tags,
        is_collection: false,
        children: Vec::new(),
    }
}

/// 解析一个工坊物品（含合集子项与封面图片字节）。阻塞调用，放到后台线程里跑。
pub fn fetch_item(id: &str, settings: &SettingsFile) -> Result<WorkshopItem, String> {
    let agent = agent(settings);
    let details = details_json(&agent, &[id.to_owned()])?;
    let detail = details
        .first()
        .ok_or_else(|| format!("Steam 没有返回这个物品的信息（id={id}）"))?;
    let result = detail.get("result").and_then(|v| v.as_i64()).unwrap_or(0);
    if result != 1 {
        return Err(format!(
            "找不到这个工坊物品（id={id}），可能已被删除或设为私有"
        ));
    }
    let mut item = parse_detail(detail, id);
    if let Some(children) = collection_children(&agent, id) {
        item.is_collection = true;
        let ids: Vec<String> = children
            .iter()
            .filter(|(_, ft)| *ft != 2)
            .map(|(id, _)| id.clone())
            .collect();
        if !ids.is_empty() {
            if let Ok(list) = details_json(&agent, &ids) {
                let mut by_id: std::collections::HashMap<String, WorkshopItem> = list
                    .iter()
                    .enumerate()
                    .map(|(i, v)| (ids.get(i).cloned().unwrap_or_default(), parse_detail(v, &ids[i])))
                    .collect();
                for cid in ids {
                    if let Some(c) = by_id.remove(&cid) {
                        item.children.push(WorkshopChild {
                            id: c.id,
                            title: c.title,
                            size: c.file_size,
                            file_url: c.file_url,
                            preview_url: c.preview_url,
                        });
                    }
                }
            }
        }
    }
    if !item.preview_url.is_empty() {
        item.preview = get_bytes(&agent, &item.preview_url, 8 * 1024 * 1024).ok();
    }
    Ok(item)
}

// ---------------------------------------------------------------------------
// 下载
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum DlStatus {
    Running,
    Done,
    Failed,
    Canceled,
}

pub struct DlProgress {
    pub id: String,
    pub title: String,
    pub dest: PathBuf,
    pub total: u64,
    pub done: u64,
    pub status: DlStatus,
    pub error: Option<String>,
    pub speed: f64,
    pub updated_at: Instant,
    pub finished_at: Option<u64>,
}

/// 后台下载一个工坊物品到 `D:/mod/<id>/<id>.vpk`，完成后写 meta.json 与封面。
pub fn spawn_download(
    item: WorkshopItem,
    settings: SettingsFile,
    target_library: String,
) -> Arc<Mutex<DlProgress>> {
    let dest_dir = Path::new(&target_library).join(&item.id);
    let file_name = format!("{}.vpk", item.id);
    let dest = dest_dir.join(&file_name);
    let progress = Arc::new(Mutex::new(DlProgress {
        id: item.id.clone(),
        title: item.title.clone(),
        dest: dest.clone(),
        total: item.file_size,
        done: 0,
        status: DlStatus::Running,
        error: None,
        speed: 0.0,
        updated_at: Instant::now(),
        finished_at: None,
    }));
    let p = progress.clone();
    std::thread::spawn(move || {
        let result = run_download(&item, &settings, &dest_dir, &dest, &p);
        let mut st = p.lock().unwrap();
        match result {
            Ok(()) => {
                st.status = DlStatus::Done;
                st.done = st.total.max(st.done);
                st.finished_at = Some(now_ms());
            }
            Err(e) => {
                st.status = DlStatus::Failed;
                st.error = Some(e);
                st.finished_at = Some(now_ms());
            }
        }
        st.updated_at = Instant::now();
    });
    progress
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn run_download(
    item: &WorkshopItem,
    settings: &SettingsFile,
    dest_dir: &Path,
    dest: &Path,
    progress: &Arc<Mutex<DlProgress>>,
) -> Result<(), String> {
    if item.file_url.is_empty() {
        return Err("这个物品没有可下载的文件（可能是合集或已被屏蔽）".to_owned());
    }
    std::fs::create_dir_all(dest_dir).map_err(|e| format!("创建目录失败：{e}"))?;
    let agent = agent(settings);
    let resp = agent
        .get(&item.file_url)
        .call()
        .map_err(|e| format!("下载请求失败：{e}"))?;
    let total_hint = resp
        .headers()
        .get("content-length")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(item.file_size);
    {
        let mut st = progress.lock().unwrap();
        if total_hint > 0 {
            st.total = total_hint;
        }
    }
    let tmp = dest.with_extension("vpk.part");
    let mut file = std::fs::File::create(&tmp).map_err(|e| format!("创建文件失败：{e}"))?;
    let mut reader = resp.into_body().into_reader();
    let mut buf = vec![0u8; 128 * 1024];
    let mut done: u64 = 0;
    let mut last_at = Instant::now();
    let mut last_done: u64 = 0;
    loop {
        let n = reader
            .read(&mut buf)
            .map_err(|e| format!("读取下载流失败：{e}"))?;
        if n == 0 {
            break;
        }
        file.write_all(&buf[..n])
            .map_err(|e| format!("写入文件失败：{e}"))?;
        done += n as u64;
        let now = Instant::now();
        if now.duration_since(last_at).as_millis() >= 200 {
            let dt = now.duration_since(last_at).as_secs_f64();
            let mut st = progress.lock().unwrap();
            st.done = done;
            st.speed = if dt > 0.0 {
                (done - last_done) as f64 / dt
            } else {
                0.0
            };
            st.updated_at = now;
            last_at = now;
            last_done = done;
        }
    }
    drop(file);
    std::fs::rename(&tmp, dest).map_err(|e| format!("重命名文件失败：{e}"))?;
    // 封面
    let cover_name = if let Some(bytes) = &item.preview {
        let ext = if bytes.starts_with(&[0x89, b'P', b'N', b'G']) {
            "png"
        } else if bytes.starts_with(&[0xFF, 0xD8]) {
            "jpg"
        } else {
            "img"
        };
        let name = format!("{}.{ext}", item.id);
        let _ = std::fs::write(dest_dir.join(&name), bytes);
        name
    } else {
        String::new()
    };
    // meta.json（和原版同名字段）
    let meta = serde_json::json!({
        "customTitle": null,
        "workshopId": item.id,
        "title": item.title,
        "cnTitle": null,
        "author": item.creator,
        "authorName": null,
        "publishedAt": null,
        "description": item.description,
        "tags": item.tags,
        "cover": if cover_name.is_empty() { Value::Null } else { Value::String(cover_name.clone()) },
        "addedAt": now_ms(),
        "sourceUrl": format!("https://steamcommunity.com/sharedfiles/filedetails/?id={}", item.id),
        "filename": format!("{}/{}", item.id, format!("{}.vpk", item.id)),
        "fileSize": done,
        "fileUrl": item.file_url,
        "previewUrl": item.preview_url,
    });
    let _ = std::fs::write(
        dest_dir.join("meta.json"),
        serde_json::to_string_pretty(&meta).unwrap_or_default(),
    );
    {
        let mut st = progress.lock().unwrap();
        st.done = done;
        st.total = done;
    }
    Ok(())
}
