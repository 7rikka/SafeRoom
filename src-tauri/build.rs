//! 构建脚本。
//!
//! 包里有两个 exe：主程序 `SafeRoom` 和软链接子程序 `SafeRoomLink`。
//! tauri-build 只按 `productName` 生成一份 Windows 版本资源，再用不带目标限定的
//! `rustc-link-arg` 链给所有构建目标——结果两个 exe 的文件描述都是「SafeRoom」，
//! 文件属性里看不出谁是谁。再单独链一份资源库会撞 `CVT1100 资源重复`（VERSION 只能有一份），
//! 所以这里把它拆开重排：
//!   1. 公共部分（图标 + manifest）留在原位 `resource.lib`，原全局 link-arg 继续指向它，
//!      所有目标（含测试二进制）照旧拿到 manifest；
//!   2. VERSIONINFO 单独拎出来，主程序一份、子程序一份（只把 FileDescription 换成
//!      `SafeRoomLink`），各自用 `rustc-link-arg-bin=<bin>` 只链给自己的 exe。

use std::env;
use std::fs;
use std::path::PathBuf;

fn main() {
    tauri_build::build();
    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        split_version_resource();
    }
}

fn split_version_resource() {
    let out = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));
    let rc_path = out.join("resource.rc");
    let rc = fs::read_to_string(&rc_path).expect("读不到 tauri-build 生成的 resource.rc");

    // VERSIONINFO 块：从 `1 VERSIONINFO` 到与它配对的 `}`
    let start = rc
        .find("1 VERSIONINFO")
        .expect("resource.rc 里没有 VERSIONINFO 块");
    let open = start
        + rc[start..]
            .find('{')
            .expect("VERSIONINFO 块没有块体");
    let mut depth = 0usize;
    let mut end = open;
    for (offset, ch) in rc[open..].char_indices() {
        match ch {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    end = open + offset + 1;
                    break;
                }
            }
            _ => {}
        }
    }
    let version = &rc[start..end];

    // 1) 公共部分覆盖回同名 rc，重编后 resource.lib 原地换新：tauri-build 的全局
    //    link-arg 本来就指向这个文件，不用（也不能）再发一条全局 link-arg。
    let common = format!("{}\n{}\n", &rc[..start], &rc[end..]);
    fs::write(&rc_path, common).expect("写公共 resource.rc 失败");
    embed_resource::compile_for(&rc_path, std::iter::empty::<&str>(), embed_resource::NONE)
        .manifest_required()
        .expect("编译公共资源失败");

    // 2) 主程序：原样 VERSIONINFO
    let main_rc = out.join("version-main.rc");
    fs::write(&main_rc, format!("#pragma code_page(65001)\n{version}\n"))
        .expect("写主程序版本资源失败");
    embed_resource::compile_for(&main_rc, ["SafeRoom"], embed_resource::NONE)
        .manifest_required()
        .expect("编译主程序版本资源失败");

    // 3) 子程序：只换 FileDescription
    let link_version = replace_string_value(version, "FileDescription", "SafeRoomLink");
    let link_rc = out.join("version-link.rc");
    fs::write(
        &link_rc,
        format!("#pragma code_page(65001)\n{link_version}\n"),
    )
    .expect("写子程序版本资源失败");
    embed_resource::compile_for(&link_rc, ["SafeRoomLink"], embed_resource::NONE)
        .manifest_required()
        .expect("编译子程序版本资源失败");
}

/// 把 rc 里 `VALUE "<key>", "<旧值>"` 的字符串值换成 `new_value`，其余原样保留。
fn replace_string_value(rc: &str, key: &str, new_value: &str) -> String {
    let needle = format!("VALUE \"{key}\", \"");
    let Some(at) = rc.find(&needle) else {
        // 没有这个键（理论上不会发生）：宁可原样，也别把资源编坏
        return rc.to_string();
    };
    let value_start = at + needle.len();
    let Some(len) = rc[value_start..].find('"') else {
        return rc.to_string();
    };
    let mut out = String::with_capacity(rc.len() + new_value.len());
    out.push_str(&rc[..value_start]);
    out.push_str(new_value);
    out.push_str(&rc[value_start + len..]);
    out
}
