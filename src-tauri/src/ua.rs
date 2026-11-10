//! 全应用对外请求的身份标识（User-Agent）。
//!
//! 为什么单独拎出来：工坊抓取、封面下载、服务器列表走的是三家不同的接口，
//! 但都属于「本程序」。之前 `workshop.rs` 里写的是 `saferoom/0.0.1`、
//! `servers.rs` 又硬编码了一份 `SafeRoom/0.1 (L4D2 mod manager)`——
//! 大小写和版本号都不一致，自建中转（比如 `server-api/worker.js` 那个 Cloudflare
//! Worker）想按 UA 只放行本程序时，一条规则盖不住。
//!
//! 格式固定为：
//!
//! ```text
//! SafeRoom/<版本>
//! ```
//!
//! 只有产品名和版本号两段，没有括号注释：UA 越短越不容易在中间设备（CDN、代理、
//! 日志系统）被改写或截断，Worker 那边也能用一个不依赖空白的正则锁死。
//!
//! 版本号来自 `Cargo.toml`，不要在这里写死——出问题时看对面（Steam 或自建中转）
//! 的日志，UA 里就带着是哪个版本在拉，不用让用户复述版本号。
//!
//! 改这里等于改对外的契约：`server-api/worker.js` 的 `UA_RE` 和本文件末尾的
//! 单测用的是同一个格式，要一起改。

/// 对外唯一使用的 UA。
///
/// 故意不带 `Mozilla` / `Windows NT` 之类的浏览器伪装：
/// 服务端（含自建 Worker）一眼能看出这是本程序，被挡的时候也好定位是谁。
///
/// `concat!` 只吃字面量，所以这里没法拿 `env!("CARGO_PKG_VERSION")` 之外的东西拼；
/// 想让版本号走别的变量，就得改成 `build.rs` 生成。
pub const USER_AGENT: &str = concat!("SafeRoom/", env!("CARGO_PKG_VERSION"));

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ua_keeps_the_shape_the_worker_expects() {
        // 和 server-api/worker.js 的 UA_RE 保持一致：
        //   /^SafeRoom\/\d+\.\d+\.\d+[^\s]*$/
        let ua = USER_AGENT;
        let version = ua
            .strip_prefix("SafeRoom/")
            .unwrap_or_else(|| panic!("UA 必须以 SafeRoom/ 开头：{ua}"));

        // 空格、括号、分号都会让中间设备有机会插话，也让正则得考虑空白
        assert!(
            !ua.contains(char::is_whitespace) && !ua.contains(['(', ')']),
            "UA 里不要空格和括号：{ua}"
        );

        let core = version.split(['-', '+']).next().unwrap_or(version);
        assert_eq!(core.split('.').count(), 3, "版本号得是 x.y.z：{version}");
        assert!(
            core.chars().all(|c| c.is_ascii_digit() || c == '.'),
            "版本号只能有数字和点：{version}"
        );
    }
}
