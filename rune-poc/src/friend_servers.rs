//! 好友所在服务器的 A2S 查询与缓存（对齐主线 `SteamPanel.vue` 的服务器查询队列）。
//!
//! - 按 `ip:端口` 缓存，同一地址多个好友共用一份结果；
//! - 45 秒缓存、失败 15 秒退避、后台单路排队，不阻塞 UI 帧；
//! - 列表标签显示 `在线/上限`，悬浮窗显示服务器名称 / 地图 / 人数 / 延迟 / VAC / 模式难度。

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::servers::{self, ServerInfo};
use crate::steam_friends::PlayingFriend;

const TTL: Duration = Duration::from_secs(45);
const ERR_BACKOFF: Duration = Duration::from_secs(15);

#[allow(dead_code)]  // 数据模型字段，保留以兼容外部数据/解析结果
#[derive(Clone)]
pub enum FriendServerState {
    Loading { at: Instant },
    Ok {
        info: ServerInfo,
        rules: Vec<(String, String)>,
        at: Instant,
    },
    Err { message: String, at: Instant },
}

pub type QueryResult = Result<(ServerInfo, Vec<(String, String)>), String>;

#[derive(Clone)]
pub struct FriendServers {
    pub cache: HashMap<String, FriendServerState>,
    pub slot: Arc<Mutex<Option<(String, QueryResult)>>>,
    queue: VecDeque<String>,
    inflight: Option<String>,
}

impl Default for FriendServers {
    fn default() -> Self {
        Self {
            cache: HashMap::new(),
            slot: Arc::new(Mutex::new(None)),
            queue: VecDeque::new(),
            inflight: None,
        }
    }
}

impl FriendServers {
    /// 排队查一个地址；`force` 用于悬浮窗的「重新查询」。
    pub fn request(&mut self, addr: &str, force: bool) {
        let addr = addr.trim().to_owned();
        if addr.is_empty() || servers::parse_addr(&addr).is_err() {
            return;
        }
        if self.inflight.as_deref() == Some(addr.as_str()) || self.queue.contains(&addr) {
            return;
        }
        let now = Instant::now();
        if let Some(state) = self.cache.get(&addr) {
            match state {
                FriendServerState::Ok { at, .. } if !force && now.duration_since(*at) < TTL => {
                    return;
                }
                FriendServerState::Err { at, .. }
                    if !force && now.duration_since(*at) < ERR_BACKOFF =>
                {
                    return;
                }
                _ => {}
            }
        }
        self.cache.insert(
            addr.clone(),
            FriendServerState::Loading { at: now },
        );
        self.queue.push_back(addr);
        self.pump();
    }

    pub fn queue_friends(&mut self, friends: &[PlayingFriend]) {
        let mut seen = std::collections::HashSet::new();
        for f in friends {
            if let Some(addr) = f.server_ip.as_deref() {
                if seen.insert(addr.to_owned()) {
                    self.request(addr, false);
                }
            }
        }
    }

    fn pump(&mut self) {
        if self.inflight.is_some() {
            return;
        }
        let Some(addr) = self.queue.pop_front() else {
            return;
        };
        if servers::parse_addr(&addr).is_err() {
            return;
        }
        self.inflight = Some(addr.clone());
        let slot = self.slot.clone();
        std::thread::spawn(move || {
            let res = match servers::query(&addr, Duration::from_millis(2000)) {
                Ok(info) => {
                    let rules = servers::query_rules(&addr, Duration::from_millis(1500))
                        .unwrap_or_default();
                    Ok((info, rules))
                }
                Err(e) => Err(e),
            };
            if let Ok(mut g) = slot.lock() {
                *g = Some((addr, res));
            }
        });
    }

    /// `poll` 回收后台查询结果并启动下一路。
    pub fn sync(&mut self) -> bool {
        let res = self.slot.lock().ok().and_then(|mut g| g.take());
        let Some((addr, res)) = res else {
            return false;
        };
        let state = match res {
            Ok((info, rules)) => FriendServerState::Ok {
                info,
                rules,
                at: Instant::now(),
            },
            Err(message) => FriendServerState::Err {
                message,
                at: Instant::now(),
            },
        };
        self.cache.insert(addr, state);
        self.inflight = None;
        self.pump();
        true
    }

    pub fn tag(&self, addr: Option<&str>) -> String {
        let Some(addr) = addr else {
            return "—".to_owned();
        };
        match self.cache.get(addr) {
            None | Some(FriendServerState::Loading { .. }) => "…".to_owned(),
            Some(FriendServerState::Err { .. }) => "—".to_owned(),
            Some(FriendServerState::Ok { info, .. }) => {
                if info.max_players > 0 {
                    format!("{}/{}", info.players, info.max_players)
                } else {
                    format!("{}", info.players)
                }
            }
        }
    }

    pub fn detail(&self, addr: &str) -> Option<(&ServerInfo, &[(String, String)])> {
        match self.cache.get(addr) {
            Some(FriendServerState::Ok { info, rules, .. }) => Some((info, rules)),
            _ => None,
        }
    }

    pub fn error(&self, addr: &str) -> Option<&str> {
        match self.cache.get(addr) {
            Some(FriendServerState::Err { message, .. }) => Some(message),
            _ => None,
        }
    }

    pub fn rule<'a>(rules: &'a [(String, String)], key: &str) -> Option<&'a str> {
        rules
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(key))
            .map(|(_, v)| v.as_str())
            .filter(|v| !v.is_empty())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tag_without_addr_is_dash() {
        let fs = FriendServers::default();
        assert_eq!(fs.tag(None), "—");
        assert_eq!(fs.tag(Some("1.2.3.4:27015")), "…");
    }

    #[test]
    fn rule_lookup_is_case_insensitive() {
        let rules = vec![("mp_GameMode".to_owned(), "coop".to_owned())];
        assert_eq!(FriendServers::rule(&rules, "mp_gamemode"), Some("coop"));
        assert_eq!(FriendServers::rule(&rules, "z_difficulty"), None);
    }
}
