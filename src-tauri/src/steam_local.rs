//! 本机 Steam 客户端数据源：没配 Web API Key 时读取好友动态（谁在玩 L4D2、在哪个服务器）。
//!
//! 加载 Steam 安装目录自带的 `steamclient64.dll`（所有接入 Steam 的 64 位游戏都会
//! 加载的那份），通过它导出的 `CreateInterface` 拿到 `ISteamClient`，再用当前
//! **已登录账号**去取 `ISteamUser` / `ISteamFriends` / `ISteamUtils`。
//! 不调用 `SteamAPI_Init`、不声明 AppID，所以不会把账号标成正在玩某个游戏，
//! 也不用随程序附带任何 Valve 的 SDK DLL。
//!
//! 调用位置按公开接口头文件里的虚表顺序固定（`SteamClient0xx` / `SteamFriends0xx`
//! 这类版本名只有在布局变化时才会变，旧版本名 Steam 会保留一段时间），获取接口时
//! 从新到旧逐级探测；探测不到就返回 `ApiUnsupported`，由上层提示可以改用 Web API Key。
//! 每次读取临时建一条 Steam 管道，读完立即释放，不留线程、不挂回调——首页一分钟
//! 才刷一次，够用且不会在后台常驻。

use std::fmt;

use crate::steam_friends::PlayingFriend;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LocalError {
    NotRunning,
    Offline,
    DllMissing,
    ApiUnsupported,
    CallFailed,
}

impl fmt::Display for LocalError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::NotRunning => "Steam 未运行，读不到好友动态",
            Self::Offline => "Steam 还没登录，读不到好友动态",
            Self::DllMissing => "找不到 Steam 客户端组件 steamclient64.dll",
            Self::ApiUnsupported => "当前 Steam 客户端版本读不到好友，可在设置里填 Web API Key 备用",
            Self::CallFailed => "读取 Steam 好友失败",
        })
    }
}

impl std::error::Error for LocalError {}

/// L4D2 的 AppID，与 Web API 的 `gameid` 口径一致。
const L4D2_APP_ID: u32 = 550;
/// `k_EFriendFlagImmediate`：只取已接受的好友。
const FRIEND_FLAG_IMMEDIATE: i32 = 4;
/// 头像 data URL 总预算：首页卡片只画 26px 小图，够上百个好友用。
const AVATAR_BUDGET: usize = 2 * 1024 * 1024;

/// 读取正在玩 L4D2 的好友（带服务器地址与头像）。阻塞式调用，放 `spawn_blocking`。
pub fn playing_friends() -> Result<Vec<PlayingFriend>, LocalError> {
    #[cfg(windows)]
    {
        win::playing_friends()
    }
    #[cfg(not(windows))]
    {
        Err(LocalError::ApiUnsupported)
    }
}

#[cfg(windows)]
mod win {
    use super::*;
    use std::ffi::{c_char, c_int, c_void, CStr};
    use std::mem::size_of;
    use std::net::Ipv4Addr;
    use std::sync::{Mutex, OnceLock};

    #[link(name = "kernel32")]
    extern "system" {
        fn LoadLibraryExW(file: *const u16, hfile: *mut c_void, flags: u32) -> *mut c_void;
        fn GetProcAddress(module: *mut c_void, name: *const c_char) -> *mut c_void;
    }

    type CreateInterfaceFn = unsafe extern "C" fn(*const c_char, *mut c_int) -> *mut c_void;

    /// 常驻的 DLL 句柄 + `CreateInterface` 地址；`module` 只作保活，进程退出前不卸载。
    struct Api {
        _module: isize,
        create_interface: CreateInterfaceFn,
    }
    // 只存进程内固定的句柄与函数地址，跨线程只读使用。
    unsafe impl Send for Api {}
    unsafe impl Sync for Api {}

    static API: OnceLock<Result<Api, LocalError>> = OnceLock::new();
    /// 串行化「建管道 → 读取 → 释放」：手动刷新与定时刷新同时进来时别抢同一条管道。
    static SESSION: Mutex<()> = Mutex::new(());

    fn api() -> Result<&'static Api, LocalError> {
        API.get_or_init(load).as_ref().map_err(LocalError::clone)
    }

    fn load() -> Result<Api, LocalError> {
        use std::os::windows::ffi::OsStrExt;
        let root = crate::steam_config::steam_root().ok_or(LocalError::DllMissing)?;
        let dll = root.join("steamclient64.dll");
        if !dll.is_file() {
            return Err(LocalError::DllMissing);
        }
        let wide: Vec<u16> = dll.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
        // LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32：
        // steamclient64.dll 的依赖（tier0_s64 等）就在它旁边，同时挡掉当前目录 /
        // PATH 里同名 DLL 的劫持。
        const SEARCH_FLAGS: u32 = 0x0000_0100 | 0x0000_0800;
        let module = unsafe { LoadLibraryExW(wide.as_ptr(), std::ptr::null_mut(), SEARCH_FLAGS) };
        if module.is_null() {
            return Err(LocalError::DllMissing);
        }
        let proc = unsafe { GetProcAddress(module, b"CreateInterface\0".as_ptr().cast()) };
        if proc.is_null() {
            return Err(LocalError::ApiUnsupported);
        }
        let create_interface: CreateInterfaceFn = unsafe { std::mem::transmute(proc) };
        Ok(Api {
            _module: module as isize,
            create_interface,
        })
    }

    /* 接口版本名：从新到旧探测。同一系列里这些方法都在虚表前段，旧版本号只是少了末尾追加的方法。 */
    const CLIENT_VERSIONS: &[&str] = &[
        "SteamClient021",
        "SteamClient020",
        "SteamClient019",
        "SteamClient018",
        "SteamClient017",
    ];
    const USER_VERSIONS: &[&str] = &[
        "SteamUser023",
        "SteamUser022",
        "SteamUser021",
        "SteamUser020",
        "SteamUser019",
    ];
    const FRIENDS_VERSIONS: &[&str] = &["SteamFriends017", "SteamFriends016", "SteamFriends015"];
    const UTILS_VERSIONS: &[&str] = &["SteamUtils010", "SteamUtils009", "SteamUtils008", "SteamUtils007"];

    /* 虚表槽位（按公开接口头文件里的声明顺序，前面的方法不会重排） */
    // ISteamClient
    const CLIENT_CREATE_STEAM_PIPE: usize = 0;
    const CLIENT_B_RELEASE_STEAM_PIPE: usize = 1;
    const CLIENT_CONNECT_TO_GLOBAL_USER: usize = 2;
    const CLIENT_RELEASE_USER: usize = 4;
    const CLIENT_GET_ISTEAM_USER: usize = 5;
    const CLIENT_GET_ISTEAM_FRIENDS: usize = 8;
    const CLIENT_GET_ISTEAM_UTILS: usize = 9;
    // ISteamUser
    const USER_B_LOGGED_ON: usize = 1;
    // ISteamFriends
    const FRIENDS_GET_FRIEND_COUNT: usize = 3;
    const FRIENDS_GET_FRIEND_BY_INDEX: usize = 4;
    const FRIENDS_GET_FRIEND_PERSONA_NAME: usize = 7;
    const FRIENDS_GET_FRIEND_GAME_PLAYED: usize = 8;
    const FRIENDS_GET_SMALL_FRIEND_AVATAR: usize = 34;
    const FRIENDS_GET_MEDIUM_FRIEND_AVATAR: usize = 35;
    // ISteamUtils
    const UTILS_GET_IMAGE_SIZE: usize = 5;
    const UTILS_GET_IMAGE_RGBA: usize = 6;

    type FnCreateSteamPipe = unsafe extern "C" fn(*mut c_void) -> i32;
    type FnBReleaseSteamPipe = unsafe extern "C" fn(*mut c_void, i32) -> u8;
    type FnConnectToGlobalUser = unsafe extern "C" fn(*mut c_void, i32) -> i32;
    type FnReleaseUser = unsafe extern "C" fn(*mut c_void, i32, i32);
    /// `GetISteamUser(hSteamUser, hSteamPipe, version)` / `GetISteamFriends(同)`
    type FnGetIface = unsafe extern "C" fn(*mut c_void, i32, i32, *const c_char) -> *mut c_void;
    /// `GetISteamUtils(hSteamPipe, version)`
    type FnGetIfacePipe = unsafe extern "C" fn(*mut c_void, i32, *const c_char) -> *mut c_void;
    type FnLoggedOn = unsafe extern "C" fn(*mut c_void) -> u8;
    type FnGetFriendCount = unsafe extern "C" fn(*mut c_void, i32) -> i32;
    /// `CSteamID` 在 C++ 里是非平凡类型，MSVC 返回它时走隐藏返回指针：
    /// 槽位签名实际是 `(this, CSteamID* ret, iFriend, iFriendFlags)`。
    type FnGetFriendByIndex = unsafe extern "C" fn(*mut c_void, *mut u64, i32, i32);
    type FnGetFriendName = unsafe extern "C" fn(*mut c_void, u64) -> *const c_char;
    type FnGetFriendGamePlayed = unsafe extern "C" fn(*mut c_void, u64, *mut FriendGameInfo) -> u8;
    type FnGetAvatar = unsafe extern "C" fn(*mut c_void, u64) -> i32;
    type FnGetImageSize = unsafe extern "C" fn(*mut c_void, i32, *mut u32, *mut u32) -> u8;
    type FnGetImageRgba = unsafe extern "C" fn(*mut c_void, i32, *mut u8, i32) -> u8;

    /// `FriendGameInfo_t`（SDK 头文件结构：u64 + u32 + u16 + u16 + u64）。
    #[repr(C)]
    #[derive(Default, Clone, Copy)]
    pub(super) struct FriendGameInfo {
        pub(super) game_id: u64,
        /// 游戏服务器 IPv4，网络字节序
        pub(super) game_ip: u32,
        pub(super) game_port: u16,
        pub(super) query_port: u16,
        pub(super) _lobby_id: u64,
    }

    unsafe fn vtable(obj: *mut c_void) -> *const *const c_void {
        (*(obj as *const *const c_void)).cast()
    }

    /// 取虚表第 `index` 个槽位并当成函数指针。
    unsafe fn slot<T: Copy>(vt: *const *const c_void, index: usize) -> T {
        debug_assert_eq!(size_of::<T>(), size_of::<usize>());
        std::mem::transmute_copy(&*vt.add(index))
    }

    fn create_interface(api: &Api, versions: &[&str]) -> Option<*mut c_void> {
        for name in versions {
            let c = std::ffi::CString::new(*name).ok()?;
            let mut code: c_int = 0;
            let ptr = unsafe { (api.create_interface)(c.as_ptr(), &mut code) };
            if !ptr.is_null() {
                return Some(ptr);
            }
        }
        None
    }

    fn versioned(getter: impl Fn(*const c_char) -> *mut c_void, versions: &[&str]) -> Option<*mut c_void> {
        for name in versions {
            let c = std::ffi::CString::new(*name).ok()?;
            let ptr = getter(c.as_ptr());
            if !ptr.is_null() {
                return Some(ptr);
            }
        }
        None
    }

    /// 一次读取的完整结果；`total_friends` 只给本机集成测试看枚举是否真的跑通。
    pub(super) struct Scan {
        #[cfg_attr(not(test), allow(dead_code))]
        pub(super) total_friends: usize,
        pub(super) playing: Vec<PlayingFriend>,
    }

    pub(super) fn playing_friends() -> Result<Vec<PlayingFriend>, LocalError> {
        Ok(scan()?.playing)
    }

    pub(super) fn scan() -> Result<Scan, LocalError> {
        let _guard = SESSION.lock().unwrap_or_else(|e| e.into_inner());
        let api = api()?;
        if !crate::steam_config::steam_running() {
            return Err(LocalError::NotRunning);
        }
        let client = create_interface(api, CLIENT_VERSIONS).ok_or(LocalError::ApiUnsupported)?;
        let cvt = unsafe { vtable(client) };
        let create_pipe: FnCreateSteamPipe = unsafe { slot(cvt, CLIENT_CREATE_STEAM_PIPE) };
        let release_pipe: FnBReleaseSteamPipe = unsafe { slot(cvt, CLIENT_B_RELEASE_STEAM_PIPE) };
        let connect: FnConnectToGlobalUser = unsafe { slot(cvt, CLIENT_CONNECT_TO_GLOBAL_USER) };
        let release_user: FnReleaseUser = unsafe { slot(cvt, CLIENT_RELEASE_USER) };
        let get_user: FnGetIface = unsafe { slot(cvt, CLIENT_GET_ISTEAM_USER) };
        let get_friends: FnGetIface = unsafe { slot(cvt, CLIENT_GET_ISTEAM_FRIENDS) };
        let get_utils: FnGetIfacePipe = unsafe { slot(cvt, CLIENT_GET_ISTEAM_UTILS) };

        let pipe = unsafe { create_pipe(client) };
        if pipe == 0 {
            // 客户端进程在但管道建不起来：多半正在退出或切换账号
            return Err(LocalError::NotRunning);
        }
        let user = unsafe { connect(client, pipe) };
        if user == 0 {
            unsafe { release_pipe(client, pipe) };
            return Err(LocalError::Offline);
        }

        let result = (|| -> Result<Scan, LocalError> {
            let user_obj = versioned(|v| unsafe { get_user(client, user, pipe, v) }, USER_VERSIONS)
                .ok_or(LocalError::ApiUnsupported)?;
            let uvt = unsafe { vtable(user_obj) };
            let logged_on: FnLoggedOn = unsafe { slot(uvt, USER_B_LOGGED_ON) };
            if unsafe { logged_on(user_obj) } == 0 {
                return Err(LocalError::Offline);
            }

            let friends = versioned(|v| unsafe { get_friends(client, user, pipe, v) }, FRIENDS_VERSIONS)
                .ok_or(LocalError::ApiUnsupported)?;
            let utils = versioned(|v| unsafe { get_utils(client, pipe, v) }, UTILS_VERSIONS);

            let fvt = unsafe { vtable(friends) };
            let get_count: FnGetFriendCount = unsafe { slot(fvt, FRIENDS_GET_FRIEND_COUNT) };
            let get_by_index: FnGetFriendByIndex = unsafe { slot(fvt, FRIENDS_GET_FRIEND_BY_INDEX) };
            let get_name: FnGetFriendName = unsafe { slot(fvt, FRIENDS_GET_FRIEND_PERSONA_NAME) };
            let get_played: FnGetFriendGamePlayed = unsafe { slot(fvt, FRIENDS_GET_FRIEND_GAME_PLAYED) };
            let get_medium: FnGetAvatar = unsafe { slot(fvt, FRIENDS_GET_MEDIUM_FRIEND_AVATAR) };
            let get_small: FnGetAvatar = unsafe { slot(fvt, FRIENDS_GET_SMALL_FRIEND_AVATAR) };

            let count = unsafe { get_count(friends, FRIEND_FLAG_IMMEDIATE) };
            if count < 0 {
                return Err(LocalError::CallFailed);
            }
            let count = count as usize;
            let mut playing = Vec::new();
            let mut budget = AVATAR_BUDGET;
            for i in 0..count {
                let mut id = 0u64;
                unsafe { get_by_index(friends, &mut id, i as i32, FRIEND_FLAG_IMMEDIATE) };
                if id == 0 {
                    continue;
                }
                let mut info = FriendGameInfo::default();
                if unsafe { get_played(friends, id, &mut info) } == 0 {
                    continue;
                }
                if !is_l4d2(info.game_id) {
                    continue;
                }
                let name = unsafe { persona_name(get_name(friends, id)) }
                    .unwrap_or_else(|| format!("好友 {id}"));
                let avatar = unsafe { avatar(friends, utils, id, get_medium, get_small, &mut budget) };
                playing.push(PlayingFriend {
                    steamid: id.to_string(),
                    name,
                    avatar,
                    game_name: Some("Left 4 Dead 2".to_string()),
                    server_ip: server_endpoint(info.game_ip, info.game_port, info.query_port),
                });
            }
            Ok(Scan {
                total_friends: count,
                playing,
            })
        })();

        unsafe {
            release_user(client, pipe, user);
            release_pipe(client, pipe);
        }
        result
    }

    /// `CGameID` 的低 24 位才是 AppID（高字节是模组等标志位）。
    pub(super) fn is_l4d2(game_id: u64) -> bool {
        ((game_id as u32) & 0x00FF_FFFF) == L4D2_APP_ID
    }

    unsafe fn persona_name(ptr: *const c_char) -> Option<String> {
        if ptr.is_null() {
            return None;
        }
        let text = CStr::from_ptr(ptr).to_string_lossy();
        let trimmed = text.trim();
        (!trimmed.is_empty()).then(|| trimmed.to_string())
    }

    /// 取好友头像：先试 64px，拿不到退 32px；RGBA 像素编成 PNG 再转 data URL。
    /// `budget` 是本次读取还能放出去的头像字节数，用完就跳过后续头像。
    unsafe fn avatar(
        friends: *mut c_void,
        utils: Option<*mut c_void>,
        id: u64,
        get_medium: FnGetAvatar,
        get_small: FnGetAvatar,
        budget: &mut usize,
    ) -> Option<String> {
        let utils = utils?;
        if *budget < 8192 {
            return None;
        }
        let mut handle = get_medium(friends, id);
        if handle <= 0 {
            handle = get_small(friends, id);
        }
        if handle <= 0 {
            return None;
        }
        let uvt = vtable(utils);
        let get_size: FnGetImageSize = slot(uvt, UTILS_GET_IMAGE_SIZE);
        let get_rgba: FnGetImageRgba = slot(uvt, UTILS_GET_IMAGE_RGBA);
        let (mut w, mut h) = (0u32, 0u32);
        if get_size(utils, handle, &mut w, &mut h) == 0 {
            return None;
        }
        if w == 0 || h == 0 || w > 256 || h > 256 {
            return None;
        }
        let len = (w as usize).checked_mul(h as usize)?.checked_mul(4)?;
        let mut pixels = vec![0u8; len];
        if get_rgba(utils, handle, pixels.as_mut_ptr(), len as i32) == 0 {
            return None;
        }
        let url = encode_avatar_png(w, h, &pixels)?;
        if url.len() >= *budget {
            return None;
        }
        *budget -= url.len();
        Some(url)
    }

    pub(super) fn encode_avatar_png(w: u32, h: u32, rgba: &[u8]) -> Option<String> {
        let img = image::RgbaImage::from_raw(w, h, rgba.to_vec())?;
        let mut png = Vec::new();
        image::DynamicImage::ImageRgba8(img)
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .ok()?;
        Some(crate::steam_friends::data_url(&png, "image/png"))
    }

    /// 好友对局地址 → A2S 查询用的 `IP:端口`。优先查询端口（为 0 退回游戏端口），
    /// 内网 / 回环 / 保留地址一律不返回，免得拿奇怪的地址去发 UDP。
    pub(super) fn server_endpoint(game_ip: u32, game_port: u16, query_port: u16) -> Option<String> {
        // `m_unGameIP` 是按 A.B.C.D 顺序拼成的大端数值（124.222.210.29 → 0x7CDED21D），
        // 直接按数值转四段；别按本机字节序去拆内存。
        let ip = Ipv4Addr::from(game_ip);
        let port = if query_port != 0 { query_port } else { game_port };
        if port == 0 || !is_public_ipv4(ip) {
            return None;
        }
        Some(format!("{ip}:{port}"))
    }

    pub(super) fn is_public_ipv4(ip: Ipv4Addr) -> bool {
        let [a, b, c, _] = ip.octets();
        !(a == 0
            || a == 10
            || (a == 100 && (b & 0xC0) == 64)
            || a == 127
            || (a == 169 && b == 254)
            || (a == 172 && (16..=31).contains(&b))
            || (a == 192 && b == 0 && (c == 0 || c == 2))
            || (a == 192 && b == 168)
            || (a == 198 && (b == 18 || b == 19))
            || (a == 198 && b == 51 && c == 100)
            || (a == 203 && b == 0 && c == 113)
            || a >= 224)
    }
}

#[cfg(all(test, windows))]
mod tests {
    use std::mem::{offset_of, size_of};
    use std::net::Ipv4Addr;

    use super::win::{encode_avatar_png, is_public_ipv4, server_endpoint};

    #[test]
    fn friend_game_info_matches_sdk_layout() {
        assert_eq!(size_of::<super::win::FriendGameInfo>(), 24);
        assert_eq!(offset_of!(super::win::FriendGameInfo, game_port), 12);
        assert_eq!(offset_of!(super::win::FriendGameInfo, query_port), 14);
        assert_eq!(offset_of!(super::win::FriendGameInfo, _lobby_id), 16);
    }

    #[test]
    fn friend_game_ip_is_packed_big_endian() {
        // 实测值：124.222.210.29 在结构体里是 0x7CDED21D
        assert_eq!(
            server_endpoint(0x7CDE_D21D, 20010, 0).as_deref(),
            Some("124.222.210.29:20010")
        );
        assert_eq!(server_endpoint(0x0102_0304, 27015, 0).as_deref(), Some("1.2.3.4:27015"));
        assert_eq!(
            server_endpoint(0x0102_0304, 27015, 27016).as_deref(),
            Some("1.2.3.4:27016"),
            "有查询端口就优先用查询端口"
        );
        assert_eq!(server_endpoint(0x0102_0304, 0, 0), None, "两个端口都 0 不算地址");
        assert_eq!(server_endpoint(0xC0A8_0105, 27015, 0), None, "私网地址不查");
    }

    #[test]
    fn public_ip_filter_blocks_reserved_ranges() {
        for ip in [
            "0.1.2.3",
            "10.0.0.1", // privacy-scan: ignore private-ip
            "100.64.0.1",
            "127.0.0.1",
            "169.254.1.1",
            "172.16.0.1", // privacy-scan: ignore private-ip
            "172.31.255.1", // privacy-scan: ignore private-ip
            "192.0.0.8",
            "192.0.2.1",
            "192.168.1.1", // privacy-scan: ignore private-ip
            "198.18.0.1",
            "198.51.100.1",
            "203.0.113.9",
            "224.0.0.1",
            "240.0.0.1",
        ] {
            assert!(!is_public_ipv4(ip.parse::<Ipv4Addr>().unwrap()), "{ip} 不该当公网地址");
        }
        for ip in ["1.2.3.4", "93.184.216.34", "172.15.0.1", "172.32.0.1", "203.0.112.9"] {
            assert!(is_public_ipv4(ip.parse::<Ipv4Addr>().unwrap()), "{ip} 是公网地址");
        }
    }

    #[test]
    fn avatar_png_is_encoded_with_alpha() {
        let rgba = [
            255, 0, 0, 255, 0, 255, 0, 128, //
            0, 0, 255, 0, 255, 255, 255, 200,
        ];
        let url = encode_avatar_png(2, 2, &rgba).expect("能编码成 PNG");
        let payload = url.strip_prefix("data:image/png;base64,").expect("data URL 头");
        use base64::Engine;
        let png = base64::engine::general_purpose::STANDARD.decode(payload).unwrap();
        assert_eq!(&png[..8], &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]);
        let decoded = image::load_from_memory(&png).unwrap().to_rgba8();
        assert_eq!(decoded.dimensions(), (2, 2));
        assert_eq!(decoded.as_raw().as_slice(), &rgba[..]);
    }

    #[test]
    fn avatar_png_rejects_bad_pixel_count() {
        assert!(encode_avatar_png(2, 2, &[0u8; 12]).is_none());
        assert!(encode_avatar_png(0, 0, &[]).is_none());
    }

    #[test]
    fn game_id_low_24_bits_are_app_id() {
        use super::win::is_l4d2;
        assert!(is_l4d2(550));
        assert!(is_l4d2(0x0200_0000 | 550), "高位标志不影响 AppID");
        assert!(!is_l4d2(730));
        assert!(!is_l4d2(0));
    }

    /// 真实环境自检：本机 Steam 正在运行并已登录时，确认能读到好友列表。
    /// 运行：`cargo test --lib steam_local:: -- --ignored --nocapture`
    #[test]
    #[ignore = "需要本机 Steam 正在运行并已登录"]
    fn real_client_reads_friends() {
        let scan = super::win::scan().expect("本机 Steam 客户端读取失败");
        eprintln!(
            "好友总数 {}，正在玩 L4D2 {} 个",
            scan.total_friends,
            scan.playing.len()
        );
        for f in &scan.playing {
            eprintln!(
                "  {} | {} | {} | 头像 {} 字节",
                f.steamid,
                f.name,
                f.server_ip.as_deref().unwrap_or("-"),
                f.avatar.as_ref().map_or(0, String::len)
            );
        }
    }
}
