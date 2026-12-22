//! Steam 浏览加速的域名白名单与 Host 归一化。
//!
//! 只接管 Steam 网页、接口、社区、工坊与静态图片这些走 HTTPS 的域名；
//! 游戏联机、内容下载节点、更新服务器和第三方中转都不在列表里。
//! 本地反向代理只认这份名单，避免变成任意站点的中间人代理。

/// 需要改写到本机反向代理的域名（hosts 只能逐条写，不支持通配符）。
///
/// 排序按用途分组，新增域名时一并补单元测试里的覆盖检查。
pub const DOMAINS: &[&str] = &[
    // 社区、工坊与个人资料
    "steamcommunity.com",
    "www.steamcommunity.com",
    // 商店、登录与 Web API
    "store.steampowered.com",
    "api.steampowered.com",
    "login.steampowered.com",
    "help.steampowered.com",
    "checkout.steampowered.com",
    "partner.steampowered.com",
    "media.steampowered.com",
    // 静态资源（不同地区会落到 akamai / cloudflare 两套前端）
    "community.akamai.steamstatic.com",
    "community.cloudflare.steamstatic.com",
    "store.akamai.steamstatic.com",
    "store.cloudflare.steamstatic.com",
    "cdn.cloudflare.steamstatic.com",
    "clan.cloudflare.steamstatic.com",
    "shared.cloudflare.steamstatic.com",
    "avatars.akamai.steamstatic.com",
    "avatars.steamstatic.com",
    "steamcommunity-a.akamaihd.net",
    "steamcdn-a.akamaihd.net",
    "steamuserimages-a.akamaihd.net",
    // 用户上传的工坊封面、截图与 MOD 文件直链
    "images.steamusercontent.com",
    "cdn.steamusercontent.com",
];

/// 把 Host 头 / URL 主机名归一成小写、不带端口和结尾点的形式。
///
/// 只接受普通 DNS 名（字母、数字、连字符和点），IP 字面量与带端口的一律
/// 返回 `None`：反向代理只按域名转发，不替任意地址做中转。
pub fn normalize_host(raw: &str) -> Option<String> {
    let raw = raw.trim();
    // 允许 Host 头带一个数字端口（`steamcommunity.com:443`）；IPv6 字面量不支持
    let without_port = match raw.rsplit_once(':') {
        Some((host, port)) if !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()) => host,
        Some(_) => return None,
        None => raw,
    };
    if without_port.contains('[') || without_port.contains(']') {
        return None;
    }
    let trimmed = without_port.trim_end_matches('.');
    if trimmed.is_empty() || trimmed.len() > 253 {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    let valid = lower
        .split('.')
        .all(|label| !label.is_empty() && label.len() <= 63 && label.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'));
    if !valid || lower.split('.').all(|label| label.bytes().all(|b| b.is_ascii_digit())) {
        return None;
    }
    Some(lower)
}

/// 这个域名是否在加速白名单内。
pub fn is_allowed(host: &str) -> bool {
    let Some(host) = normalize_host(host) else {
        return false;
    };
    DOMAINS.contains(&host.as_str())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_hosts() {
        assert_eq!(normalize_host("SteamCommunity.COM:443").as_deref(), Some("steamcommunity.com"));
        assert_eq!(normalize_host("steamcommunity.com:abc").as_deref(), None);
        assert_eq!(normalize_host("STORE.steampowered.com.").as_deref(), Some("store.steampowered.com"));
        assert_eq!(normalize_host("127.0.0.1"), None);
        assert_eq!(normalize_host("[::1]"), None);
        assert_eq!(normalize_host("bad host"), None);
    }

    #[test]
    fn whitelist_is_exact() {
        assert!(is_allowed("steamcommunity.com"));
        assert!(is_allowed("API.steampowered.com"));
        assert!(!is_allowed("evil.steamcommunity.com"));
        assert!(!is_allowed("steamcommunity.com.evil.example"));
        assert!(!is_allowed("example.com"));
        assert!(DOMAINS.len() >= 20);
        assert!(DOMAINS.iter().all(|d| normalize_host(d).as_deref() == Some(*d)));
    }
}
