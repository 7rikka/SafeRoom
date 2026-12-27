//! 尚未复刻的页面占位（后续逐个替换为真实页面）。

use rune::{El, TextStyle, col, text};
use rune_kit::Kit;

use crate::App;

pub fn placeholder_view(s: &App, k: &Kit) -> El {
    let c = &k.c;
    let (title, sub) = match s.nav {
        2 => ("工坊", "解析工坊链接、浏览与订阅"),
        3 => ("下载", "下载队列与任务记录"),
        4 => ("工具箱", "喷漆 / VPK / VTF / 准星 / SteamID / 服务器 / 游戏路径 / 人物资源 / 音效缓存"),
        5 => ("设置", "游戏目录、访问模式、下载与界面偏好"),
        _ => ("页面", ""),
    };
    let wuli = crate::theme::tok::wuli();
    col()
        .key("placeholder-view")
        .w_full()
        .h_full()
        .grow(1.0)
        .min_h(0.0)
        .px(if wuli { 25.0 } else { 26.0 })
        .pt(if wuli { 25.0 } else { 22.0 })
        .pb(if wuli { 25.0 } else { 30.0 })
        .gap(6.0)
        .child(
            text(title.to_owned())
                .font(TextStyle::new(21.0, 650.0).tracking(0.4))
                .color(c.text_base),
        )
        .child(
            text(sub.to_owned())
                .font(TextStyle::new(12.0, 400.0))
                .color(c.text_faint),
        )
        .child(
            col()
                .w_full()
                .grow(1.0)
                .center()
                .child(
                    text("此页面正在复刻中…".to_owned())
                        .font(TextStyle::new(13.0, 500.0))
                        .color(c.text_faint),
                ),
        )
}
