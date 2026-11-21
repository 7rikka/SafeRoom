//! 计费网络判定（Windows）。
//!
//! 「是不是计费网络」这件事不靠猜：Windows 自己就有这个设置（连 Wi-Fi 时
//! 属性里那个「按流量计费」开关），WinRT 的 `ConnectionCost` 会把它连同
//! 运营商的计费类型一起报上来。蜂窝网络一律按计费处理——没有哪个 4G/5G
//! 套餐是不限量的。
//!
//! 这个模块只做判定，不记住「已经提醒过」。那是界面层的事：同一次运行里
//! 用户确认过一次，后面就不该反复弹。

use std::sync::mpsc;
use std::time::Duration;

use serde::Serialize;

/// 等 WinRT 的上限。正常几毫秒就回，冷启动要加载系统组件，给宽松一点。
const TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NetCost {
    /// 计费（按流量收费 / 系统标记了按流量计费）
    pub metered: bool,
    /// `unrestricted` / `fixed` / `variable` / `unknown`
    pub cost: String,
    /// 网络名：Wi-Fi 是 SSID，有线是连接名。用来判断「换没换网络」
    pub network: String,
    /// 蜂窝网络
    pub wwan: bool,
    /// 有网
    pub connected: bool,
    /// 判定失败时的原因；此时 `metered` 一律为 false（宁可不下结论）
    pub error: Option<String>,
}

impl NetCost {
    fn unknown(err: String) -> Self {
        Self {
            metered: false,
            cost: "unknown".into(),
            network: String::new(),
            wwan: false,
            connected: false,
            error: Some(err),
        }
    }
}

/// 查当前网络的计费状态。
///
/// 放到独立线程里跑并带上超时：WinRT 要 COM 初始化，而这个函数会被
/// 前端在「点下载」这种交互路径上调用，不能在极端情况下把界面卡住。
pub fn current() -> NetCost {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(query());
    });
    match rx.recv_timeout(TIMEOUT) {
        Ok(cost) => cost,
        Err(_) => NetCost::unknown("查询网络计费状态超时".into()),
    }
}

#[cfg(windows)]
fn query() -> NetCost {
    use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};

    // 失败通常意味着这个线程已经有 apartment（tauri 的工作线程就是这样），
    // 直接沿用即可；配对的 CoUninitialize 只在这次真的初始化成功时才调。
    // SAFETY: 两个调用本身是标准 COM 生命周期管理，没有额外的前置条件。
    let initialized = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok();
    let result = query_winrt();
    if initialized {
        // SAFETY: 与上面的 CoInitializeEx 成对
        unsafe { CoUninitialize() };
    }
    result
}

#[cfg(windows)]
fn query_winrt() -> NetCost {
    use windows::Networking::Connectivity::{NetworkCostType, NetworkConnectivityLevel};
    use windows::Networking::Connectivity::NetworkInformation;

    let profile = match NetworkInformation::GetInternetConnectionProfile() {
        Ok(p) => p,
        Err(err) => {
            // 没联网时这个调用会直接失败，不是异常状态
            return NetCost {
                metered: false,
                cost: "unknown".into(),
                network: String::new(),
                wwan: false,
                connected: false,
                error: Some(format!("当前没有可用网络（{err}）")),
            };
        }
    };

    let network = profile
        .ProfileName()
        .map(|s| s.to_string())
        .unwrap_or_default();
    let wwan = profile.IsWwanConnectionProfile().unwrap_or(false);
    let connected = matches!(
        profile.GetNetworkConnectivityLevel(),
        Ok(NetworkConnectivityLevel::InternetAccess)
    );

    let (cost, metered_cost) = match profile.GetConnectionCost() {
        Ok(c) => match c.NetworkCostType() {
            Ok(NetworkCostType::Unrestricted) => ("unrestricted", false),
            Ok(NetworkCostType::Fixed) => ("fixed", true),
            Ok(NetworkCostType::Variable) => ("variable", true),
            // 系统不知道，就别替它断言
            _ => ("unknown", false),
        },
        Err(_) => ("unknown", false),
    };

    NetCost {
        // 蜂窝无论系统怎么标，都按计费处理
        metered: wwan || metered_cost,
        cost: cost.to_string(),
        network,
        wwan,
        connected,
        error: None,
    }
}

#[cfg(not(windows))]
fn query() -> NetCost {
    NetCost::unknown("非 Windows 平台不支持计费网络检测".into())
}

#[cfg(test)]
mod net_cost_tests {
    use super::*;

    #[test]
    fn unknown_result_is_not_metered() {
        let cost = NetCost::unknown("测试".into());
        assert!(!cost.metered);
        assert_eq!(cost.cost, "unknown");
        assert!(cost.error.is_some());
    }

    #[test]
    fn live_query_returns_within_timeout() {
        // 真实调用：不管有没有网都必须按时返回，且不 panic
        let cost = current();
        assert!(!cost.cost.is_empty());
    }
}
