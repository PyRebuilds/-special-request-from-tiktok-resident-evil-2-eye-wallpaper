use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::ptr::{null, null_mut};
use std::thread;
use std::time::Duration;

use windows_sys::Win32::Foundation::{
    BOOL, CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, HWND, INVALID_HANDLE_VALUE,
    LPARAM, POINT, RECT,
};
use windows_sys::Win32::Graphics::Dwm::{
    DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE, DwmSetWindowAttribute,
};
use windows_sys::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateBitmap, CreateDIBSection, DIB_RGB_COLORS,
    DeleteObject, EnumDisplayMonitors, GetDC, GetMonitorInfoW, HDC, HMONITOR, MapWindowPoints,
    MONITORINFOEXW, ReleaseDC, UpdateWindow,
};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows_sys::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_READ, KEY_SET_VALUE, REG_SZ, RegCloseKey,
    RegCreateKeyExW, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW,
};
use windows_sys::Win32::System::Threading::{
    CreateMutexW, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows_sys::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
};
use windows_sys::Win32::UI::Shell::SHQueryUserNotificationState;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateIconIndirect, EnumWindows, FindWindowExW, FindWindowW, GWL_EXSTYLE, GWL_STYLE,
    GetClassNameW, GetCursorPos, GetForegroundWindow, GetSystemMetrics, GetWindowLongPtrW,
    GetWindowRect, HICON, ICONINFO, IsWindowVisible, LWA_ALPHA, SM_CXSCREEN, SM_CYSCREEN,
    SMTO_NORMAL, SPI_SETDESKWALLPAPER, SPIF_SENDCHANGE, SW_SHOWNOACTIVATE, SWP_FRAMECHANGED,
    SWP_NOACTIVATE, SWP_SHOWWINDOW, SendMessageTimeoutW, SetLayeredWindowAttributes, SetParent,
    SetWindowLongPtrW, SetWindowPos, ShowWindow, SystemParametersInfoW, WS_CAPTION, WS_CHILD,
    WS_EX_APPWINDOW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_MAXIMIZEBOX,
    WS_MINIMIZEBOX, WS_POPUP, WS_SYSMENU, WS_THICKFRAME, WS_VISIBLE,
};

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

#[derive(Debug, Clone)]
pub struct MonitorInfo {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub primary: bool,
    pub name: String,
}

pub fn enable_dpi_awareness() {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
}

pub fn apply_win11_rounded_corners(hwnd: HWND) {
    unsafe {
        let dark: i32 = 1;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE as u32,
            &dark as *const i32 as *const core::ffi::c_void,
            std::mem::size_of::<i32>() as u32,
        );
        let round: i32 = 2; // DWMWCP_ROUND
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE as u32,
            &round as *const i32 as *const core::ffi::c_void,
            std::mem::size_of::<i32>() as u32,
        );
    }
}

pub fn acquire_single_instance_mutex() -> Option<HANDLE> {
    let name = wide("Global\\RE_Rev2_Eye_Wallpaper_SingleInstance");
    unsafe {
        let h = CreateMutexW(null(), 0, name.as_ptr());
        if h.is_null() {
            return None;
        }
        if GetLastError() == ERROR_ALREADY_EXISTS {
            CloseHandle(h);
            return None;
        }
        Some(h)
    }
}

pub fn release_mutex(h: HANDLE) {
    if !h.is_null() {
        unsafe {
            CloseHandle(h);
        }
    }
}

pub fn get_monitors() -> Vec<MonitorInfo> {
    unsafe extern "system" fn enum_cb(
        hmon: HMONITOR,
        _hdc: HDC,
        _rc: *mut RECT,
        lparam: LPARAM,
    ) -> BOOL {
        unsafe {
            let list = &mut *(lparam as *mut Vec<MonitorInfo>);
            let mut info: MONITORINFOEXW = std::mem::zeroed();
            info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
            if GetMonitorInfoW(hmon, &mut info.monitorInfo) != 0 {
                let r = info.monitorInfo.rcMonitor;
                let len = info
                    .szDevice
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(info.szDevice.len());
                let name = OsString::from_wide(&info.szDevice[..len])
                    .to_string_lossy()
                    .into_owned();
                list.push(MonitorInfo {
                    x: r.left,
                    y: r.top,
                    width: r.right - r.left,
                    height: r.bottom - r.top,
                    primary: (info.monitorInfo.dwFlags & 1) != 0,
                    name,
                });
            }
            1
        }
    }

    let mut monitors = Vec::new();
    unsafe {
        EnumDisplayMonitors(
            null_mut(),
            null(),
            Some(enum_cb),
            (&mut monitors as *mut Vec<MonitorInfo>) as LPARAM,
        );
        if monitors.is_empty() {
            monitors.push(MonitorInfo {
                x: 0,
                y: 0,
                width: GetSystemMetrics(SM_CXSCREEN),
                height: GetSystemMetrics(SM_CYSCREEN),
                primary: true,
                name: "Primary".to_string(),
            });
        }
    }
    monitors.sort_by(|a, b| (!a.primary).cmp(&(!b.primary)).then(a.x.cmp(&b.x)).then(a.y.cmp(&b.y)));
    monitors
}

pub fn get_global_cursor_pos() -> (i32, i32) {
    let mut pt = POINT { x: 0, y: 0 };
    unsafe {
        if GetCursorPos(&mut pt) != 0 {
            return (pt.x, pt.y);
        }
    }
    (0, 0)
}

fn get_class_name(hwnd: HWND) -> String {
    let mut buf = [0u16; 256];
    let len = unsafe { GetClassNameW(hwnd, buf.as_mut_ptr(), 256) } as usize;
    if len == 0 {
        return String::new();
    }
    OsString::from_wide(&buf[..len]).to_string_lossy().into_owned()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum DesktopMode {
    Raised,
    Classic,
    Progman,
}

fn find_desktop_targets() -> Option<(DesktopMode, HWND, HWND)> {
    let cls_progman = wide("Progman");
    let title_progman = wide("Program Manager");
    let cls_defview = wide("SHELLDLL_DefView");
    let cls_workerw = wide("WorkerW");

    unsafe extern "system" fn find_worker_cb(top_hwnd: HWND, lparam: LPARAM) -> BOOL {
        unsafe {
            let cls_dv = wide("SHELLDLL_DefView");
            let cls_ww = wide("WorkerW");
            let dv = FindWindowExW(top_hwnd, null_mut(), cls_dv.as_ptr(), null());
            if !dv.is_null() {
                let w = FindWindowExW(null_mut(), top_hwnd, cls_ww.as_ptr(), null());
                if !w.is_null() {
                    *(lparam as *mut HWND) = w;
                    return 0;
                }
            }
            1
        }
    }

    for attempt in 0..12 {
        unsafe {
            let mut progman = FindWindowW(cls_progman.as_ptr(), title_progman.as_ptr());
            if progman.is_null() {
                progman = FindWindowW(cls_progman.as_ptr(), null());
            }
            if !progman.is_null() {
                let mut res: usize = 0;
                SendMessageTimeoutW(
                    progman,
                    0x052C,
                    0x0000_000D,
                    0x0000_0001,
                    SMTO_NORMAL,
                    1000,
                    &mut res,
                );
                thread::sleep(Duration::from_millis(60));

                // 1. Windows 11 24H2 / 25H2 Raised Desktop layout
                let defview = FindWindowExW(progman, null_mut(), cls_defview.as_ptr(), null());
                if !defview.is_null() {
                    return Some((DesktopMode::Raised, progman, defview));
                }

                // 2. Classic Windows 10 / Windows 11 <= 23H2 layout
                let mut workerw: HWND = null_mut();
                EnumWindows(Some(find_worker_cb), (&mut workerw as *mut HWND) as LPARAM);
                if !workerw.is_null() {
                    return Some((DesktopMode::Classic, workerw, null_mut()));
                }

                if attempt >= 2 {
                    let _ = &cls_workerw;
                    return Some((DesktopMode::Progman, progman, null_mut()));
                }
            }
        }
        thread::sleep(Duration::from_millis(400));
    }
    None
}

pub fn attach_to_desktop(hwnd: HWND, mon: &MonitorInfo) -> bool {
    let Some((mode, parent_hwnd, insert_after)) = find_desktop_targets() else {
        return false;
    };

    unsafe {
        let mut pt = POINT { x: mon.x, y: mon.y };
        MapWindowPoints(null_mut(), parent_hwnd, &mut pt, 1);

        let prev_parent = SetParent(hwnd, parent_hwnd);

        let mut style = GetWindowLongPtrW(hwnd, GWL_STYLE) as u32;
        style &= !(WS_CAPTION | WS_THICKFRAME | WS_MINIMIZEBOX | WS_MAXIMIZEBOX | WS_SYSMENU | WS_POPUP);
        style |= WS_CHILD | WS_VISIBLE;
        SetWindowLongPtrW(hwnd, GWL_STYLE, style as isize);

        let mut ex_style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
        ex_style &= !WS_EX_APPWINDOW;
        ex_style |= WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
        if mode == DesktopMode::Raised {
            ex_style |= WS_EX_LAYERED;
        }
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex_style as isize);

        let lwa_ok = if mode == DesktopMode::Raised {
            SetLayeredWindowAttributes(hwnd, 0, 255, LWA_ALPHA)
        } else {
            1
        };
        let ex_after = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;

        let _ = SetWindowPos(
            hwnd,
            insert_after,
            pt.x,
            pt.y,
            mon.width,
            mon.height,
            SWP_NOACTIVATE | SWP_SHOWWINDOW | SWP_FRAMECHANGED,
        );
        ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        UpdateWindow(hwnd);
    }
    true
}

pub fn detach_from_desktop(hwnd: HWND) {
    unsafe {
        if !hwnd.is_null() {
            SetParent(hwnd, null_mut());
        }
        SystemParametersInfoW(SPI_SETDESKWALLPAPER, 0, null_mut(), SPIF_SENDCHANGE);
    }
}

pub fn create_hicon_from_bgra(bgra: &[u8], size: i32) -> HICON {
    unsafe {
        let hdc = GetDC(null_mut());
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: size,
                biHeight: -size,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                biSizeImage: 0,
                biXPelsPerMeter: 0,
                biYPelsPerMeter: 0,
                biClrUsed: 0,
                biClrImportant: 0,
            },
            bmiColors: [std::mem::zeroed(); 1],
        };
        let mut bits: *mut core::ffi::c_void = null_mut();
        let hcolor = CreateDIBSection(hdc, &bmi, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        if !bits.is_null() && !hcolor.is_null() {
            std::ptr::copy_nonoverlapping(bgra.as_ptr(), bits as *mut u8, (size * size * 4) as usize);
        }
        let hmask = CreateBitmap(size, size, 1, 1, null());
        let mut ii = ICONINFO {
            fIcon: 1,
            xHotspot: 0,
            yHotspot: 0,
            hbmMask: hmask,
            hbmColor: hcolor,
        };
        let hicon = CreateIconIndirect(&mut ii);
        DeleteObject(hcolor);
        DeleteObject(hmask);
        ReleaseDC(null_mut(), hdc);
        hicon
    }
}

// ==============================================================================
// GAME & FULLSCREEN DETECTOR
// ==============================================================================
const GAME_PATH_MARKERS: &[&str] = &[
    "\\steamapps\\common\\",
    "\\epic games\\",
    "\\xboxgames\\",
    "\\ubisoft game launcher\\games\\",
    "\\ea games\\",
    "\\origin games\\",
    "\\gog galaxy\\games\\",
    "\\riot games\\valorant\\",
    "\\riot games\\league of legends\\",
];

const GAME_PATH_EXCLUDES: &[&str] = &[
    "crashhandler",
    "crashreporter",
    "eac_launcher",
    "easyanticheat",
    "battleye",
    "beservice",
    "vgc.exe",
    "vgtray.exe",
    "riotclient",
    "epicwebhelper",
    "epicgameslauncher",
    "steamwebhelper",
    "steam.exe",
    "wallpaper32.exe",
    "wallpaper64.exe",
    "obs64.exe",
    "medal.exe",
    "overwolf",
    "unitycrashhandler",
    "redist",
    "setup.exe",
    "unins",
];

const KNOWN_GAME_EXES: &[&str] = &[
    "robloxplayerbeta.exe",
    "valorant-win64-shipping.exe",
    "fortniteclient-win64-shipping.exe",
    "league of legends.exe",
    "cs2.exe",
    "csgo.exe",
    "dota2.exe",
    "overwatch.exe",
    "r5apex.exe",
    "rainbowsix.exe",
    "rainbowsix_vulkan.exe",
    "cod.exe",
    "modernwarfare.exe",
    "bf2042.exe",
    "bfv.exe",
    "bf1.exe",
    "bf6.exe",
    "gta5.exe",
    "gtav.exe",
    "rdr2.exe",
    "cyberpunk2077.exe",
    "eldenring.exe",
    "genshinimpact.exe",
    "starrail.exe",
    "zenlesszonezero.exe",
    "minecraft.windows.exe",
    "among us.exe",
    "beamng.drive.x64.exe",
    "helldivers2.exe",
    "gmod.exe",
    "hl2.exe",
    "repo.exe",
    "lethal company.exe",
    "phasmophobia.exe",
    "rocketleague.exe",
    "destiny2.exe",
    "warframe.x64.exe",
    "tslgame.exe",
    "escapefromtarkov.exe",
    "osu!.exe",
    "geometrydash.exe",
    "terraria.exe",
    "stardew valley.exe",
    "palworld-win64-shipping.exe",
    "valheim.exe",
    "rustclient.exe",
    "dayz_x64.exe",
    "re2.exe",
    "re3.exe",
    "re4.exe",
    "re7.exe",
    "re8.exe",
    "rerev2.exe",
    "plagueincevolved.exe",
    "bluestacks.exe",
    "hd-player.exe",
];

const IGNORED_FS_CLASSES: &[&str] = &[
    "Progman",
    "WorkerW",
    "Shell_TrayWnd",
    "Shell_SecondaryTrayWnd",
    "SHELLDLL_DefView",
    "Windows.UI.Core.CoreWindow",
    "ApplicationFrameWindow",
];

fn detect_running_game_process() -> Option<String> {
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap.is_null() || snap == INVALID_HANDLE_VALUE {
            return None;
        }
        let mut entry: PROCESSENTRY32W = std::mem::zeroed();
        entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        let mut found = None;
        let mut path_buf = [0u16; 512];

        if Process32FirstW(snap, &mut entry) != 0 {
            loop {
                let len = entry
                    .szExeFile
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(entry.szExeFile.len());
                let exe = OsString::from_wide(&entry.szExeFile[..len])
                    .to_string_lossy()
                    .into_owned();
                let exe_low = exe.to_lowercase();

                if KNOWN_GAME_EXES.contains(&exe_low.as_str()) {
                    found = Some(exe);
                    break;
                }

                if !GAME_PATH_EXCLUDES.iter().any(|ex| exe_low.contains(ex)) {
                    let hproc = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, entry.th32ProcessID);
                    if !hproc.is_null() {
                        let mut sz: u32 = 512;
                        if QueryFullProcessImageNameW(hproc, 0, path_buf.as_mut_ptr(), &mut sz) != 0 {
                            let full_low = OsString::from_wide(&path_buf[..sz as usize])
                                .to_string_lossy()
                                .to_lowercase();
                            if GAME_PATH_MARKERS.iter().any(|m| full_low.contains(m))
                                && !GAME_PATH_EXCLUDES.iter().any(|ex| full_low.contains(ex))
                            {
                                CloseHandle(hproc);
                                found = Some(exe);
                                break;
                            }
                        }
                        CloseHandle(hproc);
                    }
                }

                if Process32NextW(snap, &mut entry) == 0 {
                    break;
                }
            }
        }
        CloseHandle(snap);
        found
    }
}

pub fn detect_game_or_fullscreen(_monitors: &[MonitorInfo], _own_hwnds: &[HWND]) -> (bool, String) {
    // 1. Running game process check (Steam, Epic, Riot, Roblox, Ubisoft, EA, Xbox, standalone games)
    if let Some(game) = detect_running_game_process() {
        return (true, format!("Game running ({game})"));
    }

    // 2. Windows native Direct3D exclusive fullscreen game state (QUNS_RUNNING_D3D_FULL_SCREEN = 3)
    unsafe {
        let mut state: i32 = 0;
        if SHQueryUserNotificationState(&mut state) == 0 && state == 3 {
            return (true, "Fullscreen game active".to_string());
        }
    }

    (false, String::new())
}

// ==============================================================================
// START WITH WINDOWS (HKCU\Software\Microsoft\Windows\CurrentVersion\Run)
// ==============================================================================
const RUN_SUBKEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
const RUN_VAL_NAME: &str = "RERev2EyeWallpaper";

pub fn get_autostart() -> bool {
    let subkey = wide(RUN_SUBKEY);
    let val_name = wide(RUN_VAL_NAME);
    unsafe {
        let mut hkey: HKEY = null_mut();
        if RegOpenKeyExW(HKEY_CURRENT_USER, subkey.as_ptr(), 0, KEY_READ, &mut hkey) != 0 {
            return false;
        }
        let mut size: u32 = 0;
        let rc = RegQueryValueExW(hkey, val_name.as_ptr(), null_mut(), null_mut(), null_mut(), &mut size);
        RegCloseKey(hkey);
        rc == 0 && size > 2
    }
}

pub fn set_autostart(enabled: bool) -> bool {
    let subkey = wide(RUN_SUBKEY);
    let val_name = wide(RUN_VAL_NAME);
    unsafe {
        let mut hkey: HKEY = null_mut();
        if RegCreateKeyExW(
            HKEY_CURRENT_USER,
            subkey.as_ptr(),
            0,
            null_mut(),
            0,
            KEY_SET_VALUE | KEY_QUERY_VALUE,
            null(),
            &mut hkey,
            null_mut(),
        ) != 0
        {
            return false;
        }
        let ok = if enabled {
            if let Ok(exe) = std::env::current_exe() {
                let cmd = format!("\"{}\"", exe.display());
                let data = wide(&cmd);
                let bytes = (data.len() * 2) as u32;
                RegSetValueExW(
                    hkey,
                    val_name.as_ptr(),
                    0,
                    REG_SZ,
                    data.as_ptr() as *const u8,
                    bytes,
                ) == 0
            } else {
                false
            }
        } else {
            let rc = RegDeleteValueW(hkey, val_name.as_ptr());
            rc == 0 || rc == 2 // ERROR_FILE_NOT_FOUND
        };
        RegCloseKey(hkey);
        ok
    }
}
