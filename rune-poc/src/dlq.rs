//! 下载队列与任务状态机（对齐主线 `downloads.rs` 的队列语义）。
//!
//! 所有下载统一进队列：详情页单个物品、更新下载、合集批量勾选都走这里。
//! 队列由一条后台工作线程按入队顺序串行消费，任务状态依次推进：
//!
//! `queued`（排队中）→ `resolving`（解析直链…）→ `downloading`（下载中）
//! → `copying`（写入库目录…）→ `done`（已完成）/ `error`（下载失败）/ `canceled`（已取消）
//!
//! 界面每帧读 [`Queue::snapshot`] 做纯展示，终止态（完成 / 失败 / 取消）由 `main.rs`
//! 的 `poll` 发现 `finished_at` 变化后落一条下载历史（`downloads.json`），完成的还会
//! 直接补进内存里的 MOD 列表。

use std::io::{Read, Write};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Instant;

use serde_json::Value;

use crate::data::{LibraryEntry, SettingsFile};
use crate::net::{self, WorkshopItem};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Status {
    Queued,
    Resolving,
    Downloading,
    Copying,
    Paused,
    Done,
    Failed,
    Canceled,
}

impl Status {
    /// 写进 `downloads.json` / `DownloadTask.status` 的取值（与主线一致）
    pub fn key(self) -> &'static str {
        match self {
            Status::Queued => "queued",
            Status::Resolving => "resolving",
            Status::Downloading => "downloading",
            Status::Copying => "copying",
            Status::Paused => "paused",
            Status::Done => "done",
            Status::Failed => "error",
            Status::Canceled => "canceled",
        }
    }

    /// 界面上的状态文案（对齐主线 `statusLabel`）
    #[allow(dead_code)]
    pub fn label(self) -> &'static str {
        match self {
            Status::Queued => "排队中",
            Status::Resolving => "解析直链…",
            Status::Downloading => "下载中",
            Status::Copying => "写入库目录…",
            Status::Paused => "已暂停",
            Status::Done => "已完成",
            Status::Failed => "下载失败",
            Status::Canceled => "已取消",
        }
    }

    /// 还在队列里（未到终态；暂停也算「进行中」那一栏）
    pub fn active(self) -> bool {
        matches!(
            self,
            Status::Queued
                | Status::Resolving
                | Status::Downloading
                | Status::Copying
                | Status::Paused
        )
    }

    /// 正在跑（暂停的不算：轮询不必为它持续重绘）
    pub fn running(self) -> bool {
        matches!(
            self,
            Status::Queued | Status::Resolving | Status::Downloading | Status::Copying
        )
    }
}

/// 队列任务对外可见的快照（界面展示只用这个）
#[derive(Clone)]
pub struct Task {
    pub key: String,
    pub workshop_id: String,
    pub title: String,
    pub thumb: String,
    pub library_id: String,
    pub library_name: String,
    pub status: Status,
    pub bytes_total: u64,
    pub bytes_done: u64,
    pub speed: f64,
    pub error: Option<String>,
    pub message: String,
    pub created_at: u64,
    pub started_at: Option<u64>,
    pub finished_at: Option<u64>,
    pub files: Vec<String>,
    pub files_present: Option<bool>,
    /// 排队中的位次（1 起，只在 `snapshot` 里算好）；不在排队则为 0
    pub queued_pos: usize,
    pub cancel_requested: bool,
    /// 运行中的任务收到暂停请求：当前这块读完后停下并保留 `.part`
    pub pause_requested: bool,
    /// 「作为合集下载」：同一 group_id 的全部任务下完后自动建库内合集
    pub group: Option<String>,
}

/// 入队请求
pub struct NewTask {
    pub workshop_id: String,
    pub title: String,
    pub thumb: String,
    pub file_size_hint: u64,
    pub direct_url: String,
    pub library_id: String,
    pub library_name: String,
    pub library_path: String,
    pub settings: Arc<SettingsFile>,
    /// 从详情页入队时带上的完整元数据（封面字节 / 作者 / 简介 / 标签），可跳过解析阶段
    pub seed: Option<WorkshopItem>,
    /// `(group_id, group_name)`：作为合集下载时填，全部完成后建合集
    pub group: Option<(String, String)>,
}

impl NewTask {
    /// 详情页单个物品：元数据齐全，直链现成
    pub fn from_item(item: WorkshopItem, lib: &LibraryEntry, settings: Arc<SettingsFile>) -> Self {
        NewTask {
            workshop_id: item.id.clone(),
            title: item.title.clone(),
            thumb: item.preview_url.clone(),
            file_size_hint: item.file_size,
            direct_url: item.file_url.clone(),
            library_id: lib.id.clone(),
            library_name: lib.name.clone(),
            library_path: lib.path.clone(),
            settings,
            seed: Some(item),
            group: None,
        }
    }

    /// 只有 id / 标题 / 体积的最小信息（合集子项批量入队走这个）：下载前先解析详情
    pub fn brief(
        workshop_id: String,
        title: String,
        thumb: String,
        file_size_hint: u64,
        direct_url: String,
        lib: &LibraryEntry,
        settings: Arc<SettingsFile>,
    ) -> Self {
        NewTask {
            workshop_id,
            title,
            thumb,
            file_size_hint,
            direct_url,
            library_id: lib.id.clone(),
            library_name: lib.name.clone(),
            library_path: lib.path.clone(),
            settings,
            seed: None,
            group: None,
        }
    }
}

struct Entry {
    task: Task,
    direct_url: String,
    settings: Arc<SettingsFile>,
    seed: Option<WorkshopItem>,
    library_path: String,
    group_name: Option<String>,
}

struct Shared {
    entries: Mutex<Vec<Entry>>,
    cv: Condvar,
}

static SEQ: AtomicU64 = AtomicU64::new(0);

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// 共享的下载队列句柄（克隆廉价，内部是同一个 Arc）
#[derive(Clone)]
pub struct Queue {
    shared: Arc<Shared>,
}

impl Default for Queue {
    fn default() -> Self {
        Self::new()
    }
}

impl Queue {
    pub fn new() -> Self {
        let shared = Arc::new(Shared {
            entries: Mutex::new(Vec::new()),
            cv: Condvar::new(),
        });
        let s2 = shared.clone();
        let _ = std::thread::Builder::new()
            .name("dlq-worker".to_owned())
            .spawn(move || worker(s2));
        Queue { shared }
    }

    /// 入队一条任务，返回它的唯一 key
    pub fn enqueue(&self, req: NewTask) -> String {
        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        let key = format!("{}-{}-{}", req.workshop_id, now_ms(), seq);
        let title = if req.title.trim().is_empty() {
            req.workshop_id.clone()
        } else {
            req.title.trim().to_owned()
        };
        let hint = req
            .seed
            .as_ref()
            .map(|s| s.file_size)
            .unwrap_or(req.file_size_hint)
            .max(req.file_size_hint);
        let task = Task {
            key: key.clone(),
            workshop_id: req.workshop_id,
            title,
            thumb: req.thumb,
            library_id: req.library_id,
            library_name: req.library_name,
            status: Status::Queued,
            bytes_total: hint,
            bytes_done: 0,
            speed: 0.0,
            error: None,
            message: String::new(),
            created_at: now_ms(),
            started_at: None,
            finished_at: None,
            files: Vec::new(),
            files_present: None,
            queued_pos: 0,
            cancel_requested: false,
            pause_requested: false,
            group: req.group.as_ref().map(|(id, _)| id.clone()),
        };
        let entry = Entry {
            task,
            direct_url: req.direct_url,
            settings: req.settings,
            seed: req.seed,
            library_path: req.library_path,
            group_name: req.group.map(|(_, name)| name),
        };
        if let Ok(mut entries) = self.shared.entries.lock() {
            // 长会话只保留最近 200 条终态记录
            if entries.len() >= 200 {
                if let Some(pos) = entries.iter().position(|e| !e.task.status.active()) {
                    entries.remove(pos);
                }
            }
            entries.push(entry);
            self.shared.cv.notify_one();
        }
        key
    }

    /// 当前所有任务（入队顺序），排队中的会带上位次
    pub fn snapshot(&self) -> Vec<Task> {
        let Ok(entries) = self.shared.entries.lock() else {
            return Vec::new();
        };
        let mut pos = 0usize;
        entries
            .iter()
            .map(|e| {
                let mut t = e.task.clone();
                if t.status == Status::Queued {
                    pos += 1;
                    t.queued_pos = pos;
                } else {
                    t.queued_pos = 0;
                }
                t
            })
            .collect()
    }

    pub fn active_count(&self) -> usize {
        self.shared
            .entries
            .lock()
            .map(|v| v.iter().filter(|e| e.task.status.active()).count())
            .unwrap_or(0)
    }

    pub fn has_active_for(&self, workshop_id: &str) -> bool {
        self.shared
            .entries
            .lock()
            .map(|v| {
                v.iter()
                    .any(|e| e.task.workshop_id == workshop_id && e.task.status.active())
            })
            .unwrap_or(false)
    }

    /// 某件物品最近的一条任务：进行中的优先，其次最新的终态
    pub fn latest_for(&self, workshop_id: &str) -> Option<Task> {
        let entries = self.shared.entries.lock().ok()?;
        let mut pos = 0usize;
        let mut best: Option<&Entry> = None;
        for e in entries.iter() {
            if e.task.status == Status::Queued {
                pos += 1;
            }
            if e.task.workshop_id != workshop_id {
                continue;
            }
            match best {
                None => best = Some(e),
                Some(b) => {
                    let newer_active = e.task.status.active() && !b.task.status.active();
                    let same_live = e.task.status.active() == b.task.status.active();
                    if newer_active || same_live {
                        best = Some(e);
                    }
                }
            }
        }
        let e = best?;
        let mut t = e.task.clone();
        t.queued_pos = if t.status == Status::Queued { pos } else { 0 };
        Some(t)
    }

    /// 取消一条任务：排队中的直接取消，正在跑的置取消标记由工作线程收尾；
    /// 已暂停的立刻取消并删掉留下的 `.part` 半成品
    pub fn cancel(&self, key: &str) {
        let mut cleanup: Option<std::path::PathBuf> = None;
        if let Ok(mut entries) = self.shared.entries.lock() {
            for e in entries.iter_mut() {
                if e.task.key != key {
                    continue;
                }
                match e.task.status {
                    Status::Queued => {
                        e.task.status = Status::Canceled;
                        e.task.finished_at = Some(now_ms());
                        e.task.message = "已取消".to_owned();
                        e.task.cancel_requested = false;
                        e.task.pause_requested = false;
                    }
                    Status::Paused => {
                        e.task.status = Status::Canceled;
                        e.task.finished_at = Some(now_ms());
                        e.task.message = "已取消".to_owned();
                        e.task.speed = 0.0;
                        e.task.cancel_requested = false;
                        e.task.pause_requested = false;
                        cleanup = Some(
                            Path::new(&e.library_path)
                                .join(&e.task.workshop_id)
                                .join(format!("{}.vpk.part", e.task.workshop_id)),
                        );
                    }
                    Status::Resolving | Status::Downloading | Status::Copying => {
                        e.task.cancel_requested = true;
                        e.task.pause_requested = false;
                    }
                    _ => {}
                }
            }
        }
        if let Some(p) = cleanup {
            let _ = std::fs::remove_file(p);
        }
    }

    pub fn cancel_all(&self) {
        if let Ok(entries) = self.shared.entries.lock() {
            let keys: Vec<String> = entries
                .iter()
                .filter(|e| e.task.status.active())
                .map(|e| e.task.key.clone())
                .collect();
            drop(entries);
            for k in keys {
                self.cancel(&k);
            }
        }
    }

    /// 失败 / 取消的任务重新排队（保持同一条记录）
    pub fn retry(&self, key: &str) -> bool {
        let mut entries = match self.shared.entries.lock() {
            Ok(v) => v,
            Err(_) => return false,
        };
        let Some(e) = entries.iter_mut().find(|e| e.task.key == key) else {
            return false;
        };
        if !matches!(e.task.status, Status::Failed | Status::Canceled) {
            return false;
        }
        e.task.status = Status::Queued;
        e.task.started_at = None;
        e.task.finished_at = None;
        e.task.bytes_done = 0;
        e.task.speed = 0.0;
        e.task.error = None;
        e.task.message.clear();
        e.task.files.clear();
        e.task.files_present = None;
        e.task.cancel_requested = false;
        e.task.pause_requested = false;
        drop(entries);
        self.shared.cv.notify_one();
        true
    }

    /// 暂停一条任务：排队中的直接置暂停；正在跑的置暂停标记，由工作线程收拾当前缓冲后落成暂停态
    pub fn pause(&self, key: &str) -> bool {
        if let Ok(mut entries) = self.shared.entries.lock() {
            for e in entries.iter_mut() {
                if e.task.key != key {
                    continue;
                }
                return match e.task.status {
                    Status::Queued => {
                        e.task.status = Status::Paused;
                        e.task.speed = 0.0;
                        e.task.finished_at = None;
                        e.task.message = "已暂停，进度已保留".to_owned();
                        true
                    }
                    Status::Resolving | Status::Downloading | Status::Copying => {
                        e.task.pause_requested = true;
                        true
                    }
                    _ => false,
                };
            }
        }
        false
    }

    /// 恢复一条已暂停的任务（重新排队，工作线程会接着下）
    pub fn resume(&self, key: &str) -> bool {
        let ok = if let Ok(mut entries) = self.shared.entries.lock() {
            let mut hit = false;
            for e in entries.iter_mut() {
                if e.task.key != key {
                    continue;
                }
                if e.task.status == Status::Paused {
                    e.task.status = Status::Queued;
                    e.task.pause_requested = false;
                    e.task.message = "排队中…".to_owned();
                    hit = true;
                }
                break;
            }
            hit
        } else {
            false
        };
        if ok {
            self.shared.cv.notify_one();
        }
        ok
    }

    /// 全部暂停：返回这次真正被暂停的任务数
    pub fn pause_all(&self) -> usize {
        let mut n = 0usize;
        if let Ok(mut entries) = self.shared.entries.lock() {
            for e in entries.iter_mut() {
                match e.task.status {
                    Status::Queued => {
                        e.task.status = Status::Paused;
                        e.task.speed = 0.0;
                        e.task.finished_at = None;
                        e.task.message = "已暂停，进度已保留".to_owned();
                        n += 1;
                    }
                    Status::Resolving | Status::Downloading | Status::Copying => {
                        if !e.task.pause_requested {
                            e.task.pause_requested = true;
                        }
                        n += 1;
                    }
                    _ => {}
                }
            }
        }
        n
    }

    /// 全部恢复：返回这次重新排队的任务数
    pub fn resume_all(&self) -> usize {
        let mut n = 0usize;
        if let Ok(mut entries) = self.shared.entries.lock() {
            for e in entries.iter_mut() {
                if e.task.status == Status::Paused {
                    e.task.status = Status::Queued;
                    e.task.pause_requested = false;
                    e.task.message = "排队中…".to_owned();
                    n += 1;
                }
            }
        }
        if n > 0 {
            self.shared.cv.notify_all();
        }
        n
    }
}

fn with_entry<R>(shared: &Shared, key: &str, f: impl FnOnce(&mut Entry) -> R) -> Option<R> {
    let mut entries = shared.entries.lock().ok()?;
    let e = entries.iter_mut().find(|e| e.task.key == key)?;
    Some(f(e))
}

fn is_cancelled(shared: &Shared, key: &str) -> bool {
    with_entry(shared, key, |e| e.task.cancel_requested).unwrap_or(false)
}

fn is_paused(shared: &Shared, key: &str) -> bool {
    with_entry(shared, key, |e| e.task.pause_requested).unwrap_or(false)
}

/// 把任务落成暂停态：保留已下字节与 `.part`，不算终态（`finished_at` 保持空）
fn to_paused(e: &mut Entry) {
    e.task.status = Status::Paused;
    e.task.speed = 0.0;
    e.task.finished_at = None;
    e.task.error = None;
    e.task.message = "已暂停，进度已保留".to_owned();
    e.task.files.clear();
    e.task.files_present = None;
    e.task.pause_requested = false;
}

fn finish(shared: &Shared, key: &str, status: Status, error: Option<String>, files: Vec<String>) {
    let mut completed_group: Option<(String, String, String)> = None;
    with_entry(shared, key, |e| {
        let cancelled = e.task.cancel_requested && status != Status::Done;
        if cancelled {
            e.task.status = Status::Canceled;
            e.task.speed = 0.0;
            e.task.finished_at = Some(now_ms());
            e.task.message = "已取消".to_owned();
            e.task.error = None;
            e.task.files.clear();
            e.task.files_present = None;
            e.task.cancel_requested = false;
            e.task.pause_requested = false;
            return;
        }
        if e.task.pause_requested && status != Status::Done {
            to_paused(e);
            return;
        }
        e.task.status = status;
        e.task.speed = 0.0;
        e.task.finished_at = Some(now_ms());
        if status == Status::Done {
            e.task.bytes_total = e.task.bytes_total.max(e.task.bytes_done);
            e.task.error = None;
            e.task.message = "已完成".to_owned();
            e.task.files = files;
            e.task.files_present = Some(true);
            if let (Some(gid), Some(gname)) = (&e.task.group, &e.group_name) {
                completed_group = Some((gid.clone(), gname.clone(), e.library_path.clone()));
            }
        } else {
            e.task.message = "下载失败".to_owned();
            e.task.error = error;
            e.task.files.clear();
            e.task.files_present = None;
        }
    });
    if let Some((gid, gname, lib_path)) = completed_group {
        maybe_create_group(shared, &gid, &gname, &lib_path);
    }
}

/// 同组任务全部下完后，把各自写进库的文件合成一个库内合集（对齐主线 download_group_add）。
fn maybe_create_group(shared: &Shared, gid: &str, gname: &str, lib_path: &str) {
    let members = {
        let Ok(entries) = shared.entries.lock() else { return };
        let group: Vec<&Entry> = entries
            .iter()
            .filter(|e| e.task.group.as_deref() == Some(gid))
            .collect();
        if group.is_empty() || group.iter().any(|e| e.task.status != Status::Done) {
            return;
        }
        let mut ordered = group;
        ordered.sort_by_key(|e| e.task.created_at);
        let mut members = Vec::new();
        for e in ordered {
            for f in &e.task.files {
                if !members.contains(f) {
                    members.push(f.clone());
                }
            }
        }
        members
    };
    if members.is_empty() {
        return;
    }
    let lib_root = Path::new(lib_path);
    let mut groups = crate::groups::load(lib_root);
    if groups.iter().any(|g| g.collection_id.as_deref() == Some(gid)) {
        return;
    }
    let mut seen = std::collections::HashSet::new();
    for g in groups.iter_mut() {
        g.members.retain(|m| seen.insert(crate::groups::key(m)));
    }
    for m in &members {
        seen.insert(crate::groups::key(m));
    }
    groups.push(crate::groups::Group {
        id: crate::groups::new_id(),
        name: gname.to_owned(),
        created_at: now_ms(),
        source: "workshop".to_owned(),
        collection_id: Some(gid.to_owned()),
        members,
        cover: None,
        note: None,
    });
    if let Err(e) = crate::groups::save(lib_root, &groups) {
        crate::debug_console::error("download", format!("合集下载完成后建组失败：{e}"));
    } else {
        crate::debug_console::info("download", format!("合集「{gname}」下载完成，已建库内合集"));
    }
}

fn worker(shared: Arc<Shared>) {
    loop {
        let key = {
            let (lock, cv) = (&shared.entries, &shared.cv);
            let mut entries = lock.lock().unwrap();
            loop {
                if let Some(i) = entries.iter().position(|e| e.task.status == Status::Queued) {
                    break entries[i].task.key.clone();
                }
                entries = cv.wait(entries).unwrap();
            }
        };
        run_task(&shared, &key);
    }
}

fn run_task(shared: &Arc<Shared>, key: &str) {
    // 启动：置开始态并取出本任务需要的数据
    let (settings, library_path, seed, mut direct, workshop_id) = {
        let mut entries = match shared.entries.lock() {
            Ok(v) => v,
            Err(_) => return,
        };
        let Some(e) = entries.iter_mut().find(|e| e.task.key == key) else {
            return;
        };
        if e.task.status != Status::Queued {
            return;
        }
        if e.task.pause_requested {
            to_paused(e);
            return;
        }
        e.task.status = if e.seed.is_none() {
            Status::Resolving
        } else {
            Status::Downloading
        };
        e.task.started_at = Some(now_ms());
        e.task.finished_at = None;
        e.task.bytes_done = 0;
        e.task.speed = 0.0;
        e.task.error = None;
        e.task.message.clear();
        e.task.files.clear();
        e.task.files_present = None;
        (
            e.settings.clone(),
            e.library_path.clone(),
            e.seed.clone(),
            e.direct_url.clone(),
            e.task.workshop_id.clone(),
        )
    };

    // 解析阶段：没有完整元数据（合集子项批量入队 / 更新下载）先向接口要一次
    let mut item_opt = seed;
    if item_opt.is_none() {
        match net::fetch_item(&workshop_id, &settings) {
            Ok(it) => {
                direct = it.file_url.clone();
                let (t2, thumb2, size2, it2) = (
                    it.title.clone(),
                    it.preview_url.clone(),
                    it.file_size,
                    it.clone(),
                );
                with_entry(shared, key, |e| {
                    if !t2.trim().is_empty() {
                        e.task.title = t2.trim().to_owned();
                    }
                    if !thumb2.trim().is_empty() {
                        e.task.thumb = thumb2;
                    }
                    if size2 > 0 {
                        e.task.bytes_total = size2;
                    }
                    e.seed = Some(it2);
                    e.direct_url = e.seed.as_ref().map(|s| s.file_url.clone()).unwrap_or_default();
                });
                item_opt = Some(it);
            }
            Err(err) => {
                if direct.trim().is_empty() {
                    finish(shared, key, Status::Failed, Some(err), Vec::new());
                    return;
                }
            }
        }
        if is_cancelled(shared, key) {
            finish(shared, key, Status::Canceled, None, Vec::new());
            return;
        }
        if is_paused(shared, key) {
            with_entry(shared, key, |e| to_paused(e));
            return;
        }
    }

    if direct.trim().is_empty() {
        finish(
            shared,
            key,
            Status::Failed,
            Some("这个物品没有可下载的文件（可能是合集或已被屏蔽）".to_owned()),
            Vec::new(),
        );
        return;
    }

    // 补全写 meta.json 用的字段（brief 入队且解析失败但有直链时只有最小信息）
    let mut item = match item_opt {
        Some(it) => it,
        None => {
            let (title, thumb, total) = with_entry(shared, key, |e| {
                (
                    e.task.title.clone(),
                    e.task.thumb.clone(),
                    e.task.bytes_total,
                )
            })
            .unwrap_or_default();
            let mut it = WorkshopItem::default();
            it.id = workshop_id.clone();
            it.title = title;
            it.preview_url = thumb;
            it.file_size = total;
            it
        }
    };
    item.id = workshop_id.clone();
    if item.title.trim().is_empty() {
        item.title = workshop_id.clone();
    }
    item.file_url = direct.clone();

    let dest_dir = Path::new(&library_path).join(&workshop_id);
    // 最终扩展名等文件下完按魔数定：工坊 filename 写 .vpk 但内容可能是 zip
    let tmp = dest_dir.join(format!("{}.vpk.part", workshop_id));
    if let Err(e) = std::fs::create_dir_all(&dest_dir) {
        finish(
            shared,
            key,
            Status::Failed,
            Some(format!("创建目录失败：{e}")),
            Vec::new(),
        );
        return;
    }

    with_entry(shared, key, |e| {
        e.task.status = Status::Downloading;
        e.task.bytes_done = 0;
    });
    let done_bytes = match download_stream(shared, key, &settings, &direct, &tmp) {
        Ok(out) => {
            if is_cancelled(shared, key) {
                let _ = std::fs::remove_file(&tmp);
                finish(shared, key, Status::Canceled, None, Vec::new());
                return;
            }
            if out.paused {
                with_entry(shared, key, |e| to_paused(e));
                return;
            }
            out.done
        }
        Err(e) => {
            let _ = std::fs::remove_file(&tmp);
            if is_cancelled(shared, key) {
                finish(shared, key, Status::Canceled, None, Vec::new());
            } else if is_paused(shared, key) {
                with_entry(shared, key, |e| to_paused(e));
            } else {
                finish(shared, key, Status::Failed, Some(e), Vec::new());
            }
            return;
        }
    };
    if is_cancelled(shared, key) {
        let _ = std::fs::remove_file(&tmp);
        finish(shared, key, Status::Canceled, None, Vec::new());
        return;
    }

    // 写入库目录：按文件头魔数决定落盘扩展名，再改名 + 封面 + meta.json
    let detected = crate::archive::sniff(&tmp);
    let head = std::fs::File::open(&tmp)
        .and_then(|mut f| {
            use std::io::Read;
            let mut m = [0u8; 4];
            f.read_exact(&mut m).map(|_| m)
        })
        .unwrap_or([0; 4]);
    if detected.is_none() && head != [0x34, 0x12, 0xAA, 0x55] {
        let _ = std::fs::remove_file(&tmp);
        finish(
            shared,
            key,
            Status::Failed,
            Some(format!(
                "物品 {workshop_id} 下载到的既不是 VPK 也不是已知压缩包（可能是错误页或被网络中断），已删除。"
            )),
            Vec::new(),
        );
        return;
    }
    let final_ext = detected.map(|k| k.ext()).unwrap_or("vpk");
    let dest = dest_dir.join(format!("{workshop_id}.{final_ext}"));
    let rel_file = format!("{workshop_id}/{workshop_id}.{final_ext}");
    with_entry(shared, key, |e| {
        e.task.status = Status::Copying;
        e.task.bytes_done = done_bytes;
    });
    if let Err(e) = std::fs::rename(&tmp, &dest) {
        let _ = std::fs::remove_file(&tmp);
        finish(
            shared,
            key,
            Status::Failed,
            Some(format!("写入库目录失败：{e}")),
            Vec::new(),
        );
        return;
    }
    // 封面：详情页带下来的字节优先，没有再用封面地址补抓一次
    if item.preview.is_none() && !item.preview_url.trim().is_empty() {
        item.preview = net::fetch_image_bytes(&item.preview_url, &settings, 8 * 1024 * 1024).ok();
    }
    let cover_name = if let Some(bytes) = &item.preview {
        let ext = if bytes.starts_with(&[0x89, b'P', b'N', b'G']) {
            "png"
        } else if bytes.starts_with(&[0xFF, 0xD8]) {
            "jpg"
        } else {
            "img"
        };
        let name = format!("{}.{ext}", workshop_id);
        let _ = std::fs::write(dest_dir.join(&name), bytes);
        name
    } else {
        String::new()
    };
    let meta = serde_json::json!({
        "customTitle": null,
        "workshopId": workshop_id,
        "title": item.title,
        "cnTitle": null,
        "author": item.creator,
        "authorName": null,
        "publishedAt": null,
        "description": item.description,
        "tags": item.tags,
        "cover": if cover_name.is_empty() { Value::Null } else { Value::String(cover_name.clone()) },
        "addedAt": now_ms(),
        "sourceUrl": format!("https://steamcommunity.com/sharedfiles/filedetails/?id={}", workshop_id),
        "filename": rel_file,
        "fileSize": done_bytes,
        "fileUrl": item.file_url,
        "previewUrl": item.preview_url,
    });
    let _ = std::fs::write(
        dest_dir.join("meta.json"),
        serde_json::to_string_pretty(&meta).unwrap_or_default(),
    );
    with_entry(shared, key, |e| {
        e.task.bytes_done = done_bytes;
        e.task.bytes_total = done_bytes;
    });
    finish(shared, key, Status::Done, None, vec![rel_file]);
    if let Some(kind) = detected {
        // 压缩包仅存档展示，下载完成时就把安全警告推给界面
        with_entry(shared, key, |e| {
            e.task.message = kind.warning();
        });
    }
}

/// 流式下载的结果：`done` 是已落盘字节，`paused` 表示是收到暂停请求提前收手的
struct StreamOutcome {
    done: u64,
    paused: bool,
}

/// 流式下载到 `.part`，每 200ms 回写一次进度与速度；用户取消 / 暂停时提前返回，由调用方处置
fn download_stream(
    shared: &Arc<Shared>,
    key: &str,
    settings: &SettingsFile,
    url: &str,
    tmp: &Path,
) -> Result<StreamOutcome, String> {
    let agent = net::agent(settings);
    let resp = agent
        .get(url)
        .call()
        .map_err(|e| format!("下载请求失败：{e}"))?;
    let total_hint = resp
        .headers()
        .get("content-length")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(0);
    if total_hint > 0 {
        with_entry(shared, key, |e| {
            e.task.bytes_total = total_hint;
        });
    }
    let mut file = std::fs::File::create(tmp).map_err(|e| format!("创建文件失败：{e}"))?;
    crate::netstat::count(crate::netstat::NetKind::Download);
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
        crate::netstat::add_in(crate::netstat::NetKind::Download, n as u64);
        done += n as u64;
        let now = Instant::now();
        if now.duration_since(last_at).as_millis() >= 200 {
            let dt = now.duration_since(last_at).as_secs_f64();
            let speed = if dt > 0.0 {
                (done - last_done) as f64 / dt
            } else {
                0.0
            };
            let (cancelled, paused) = with_entry(shared, key, |e| {
                e.task.bytes_done = done;
                e.task.speed = speed;
                (e.task.cancel_requested, e.task.pause_requested)
            })
            .unwrap_or((false, false));
            if cancelled {
                return Ok(StreamOutcome {
                    done,
                    paused: false,
                });
            }
            if paused {
                with_entry(shared, key, |e| {
                    e.task.bytes_done = done;
                    e.task.speed = 0.0;
                });
                return Ok(StreamOutcome { done, paused: true });
            }
            last_at = now;
            last_done = done;
        }
    }
    drop(file);
    with_entry(shared, key, |e| {
        e.task.bytes_done = done;
        e.task.speed = 0.0;
    });
    Ok(StreamOutcome {
        done,
        paused: false,
    })
}
