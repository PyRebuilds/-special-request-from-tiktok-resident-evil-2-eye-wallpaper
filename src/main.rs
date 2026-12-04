#![windows_subsystem = "windows"]

mod audio;
mod controls_ui;
mod renderer;
mod settings;
mod win32;

use std::ptr::{null, null_mut};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};
use std::thread;
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BeginPaint, BitBlt, CreateCompatibleBitmap,
    CreateCompatibleDC, DIB_RGB_COLORS, DeleteDC, DeleteObject, EndPaint, InvalidateRect,
    PAINTSTRUCT, SRCCOPY, SelectObject, SetDIBitsToDevice, UpdateWindow,
};
use windows_sys::Win32::Media::{timeBeginPeriod, timeEndPeriod};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Shell::{
    NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW, Shell_NotifyIconW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyIcon, DestroyMenu,
    DestroyWindow, DispatchMessageW, GetCursorPos, GetWindowLongPtrW, GWLP_USERDATA, HICON,
    IDC_ARROW, LoadCursorW, MF_CHECKED, MF_POPUP, MF_SEPARATOR, MF_STRING, MF_UNCHECKED, MSG,
    PeekMessageW, PM_REMOVE, PostQuitMessage, RegisterClassExW, SW_SHOW, SetForegroundWindow,
    SetWindowLongPtrW, ShowWindow, TPM_BOTTOMALIGN, TPM_LEFTALIGN, TPM_RIGHTBUTTON,
    TrackPopupMenu, TranslateMessage, WM_COMMAND, WM_DESTROY, WM_LBUTTONDBLCLK, WM_LBUTTONUP,
    WM_PAINT, WM_QUIT, WM_RBUTTONUP, WNDCLASSEXW, WS_OVERLAPPEDWINDOW, WS_POPUP,
};

use audio::AudioEngine;
use controls_ui::{
    ACT_BLINK, ACT_QUIT, ACT_SET_DISP_ALL, ACT_SET_DISP_SINGLE, ACT_SET_FPS, ACT_SET_SOURCE_MP3,
    ACT_SET_SOURCE_SYNTH, ACT_SET_VOLUME, ACT_TOGGLE_AUDIO, ACT_TOGGLE_AUTOSTART,
    ACT_TOGGLE_GAME_PAUSE, ACT_TOGGLE_PAUSE, ControlsPanel, UiSnapshot, WM_UI_ACTION,
};
use renderer::{EyeRenderer, SharedAssets, generate_eye_icon_bgra};
use settings::{Settings, load_settings, save_settings};
use win32::{
    MonitorInfo, acquire_single_instance_mutex, attach_to_desktop, create_hicon_from_bgra,
    detach_from_desktop, detect_game_or_fullscreen, enable_dpi_awareness, get_autostart,
    get_global_cursor_pos, get_monitors, release_mutex, set_autostart, wide,
};

const WM_TRAY_ICON: u32 = 0x0400 + 101;
const IDM_OPEN_UI: usize = 1001;
const IDM_AUDIO: usize = 1002;
const IDM_BLINK: usize = 1003;
const IDM_PAUSE: usize = 1004;
const IDM_DISP_ALL: usize = 1005;
const IDM_DISP_BASE: usize = 1010;
const IDM_AUTOSTART: usize = 1050;
const IDM_QUIT: usize = 1099;

struct MonitorSurface {
    monitor: MonitorInfo,
    hwnd: HWND,
    attached: bool,
    renderer: Box<EyeRenderer>,
}

impl MonitorSurface {
    fn create(
        cls_name: &[u16],
        hinst: windows_sys::Win32::Foundation::HMODULE,
        assets: Arc<SharedAssets>,
        monitor: MonitorInfo,
        preview: bool,
        smoke_test: bool,
        seed: u64,
    ) -> Self {
        let (win_w, win_h, style) = if preview {
            (960usize, 580usize, WS_OVERLAPPEDWINDOW)
        } else {
            (monitor.width as usize, monitor.height as usize, WS_POPUP)
        };

        let mut renderer = Box::new(EyeRenderer::new(assets, win_w, win_h, seed));
        let hwnd = unsafe {
            let h = CreateWindowExW(
                0,
                cls_name.as_ptr(),
                wide("Revelations 2 Eye").as_ptr(),
                style,
                if preview { monitor.x + 120 } else { monitor.x },
                if preview { monitor.y + 80 } else { monitor.y },
                win_w as i32,
                win_h as i32,
                null_mut(),
                null_mut(),
                hinst,
                null_mut(),
            );
            SetWindowLongPtrW(h, GWLP_USERDATA, (&mut *renderer as *mut EyeRenderer) as isize);
            h
        };

        let attached = if preview {
            unsafe { ShowWindow(hwnd, SW_SHOW) };
            false
        } else if !smoke_test {
            unsafe { ShowWindow(hwnd, SW_SHOW) };
            attach_to_desktop(hwnd, &monitor)
        } else {
            false
        };

        // Initial full paint (static background + eye)
        renderer.render(0.016, renderer.cx, renderer.cy);
        let surf = Self {
            monitor,
            hwnd,
            attached,
            renderer,
        };
        surf.blit_full_bg();
        surf.blit_eye();
        surf
    }

    fn blit_full_bg(&self) {
        if self.hwnd.is_null() {
            return;
        }
        unsafe {
            InvalidateRect(self.hwnd, null(), 0);
            UpdateWindow(self.hwnd);
        }
    }

    fn blit_eye(&self) {
        if self.hwnd.is_null() {
            return;
        }
        let rc = RECT {
            left: self.renderer.eye_x,
            top: self.renderer.eye_y,
            right: self.renderer.eye_x + self.renderer.eye_w as i32,
            bottom: self.renderer.eye_y + self.renderer.eye_h as i32,
        };
        unsafe {
            InvalidateRect(self.hwnd, &rc, 0);
            UpdateWindow(self.hwnd);
        }
    }

    fn destroy(&mut self) {
        if self.attached {
            detach_from_desktop(self.hwnd);
            self.attached = false;
        }
        if !self.hwnd.is_null() {
            unsafe {
                SetWindowLongPtrW(self.hwnd, GWLP_USERDATA, 0);
                DestroyWindow(self.hwnd);
            }
            self.hwnd = null_mut();
        }
    }
}

fn make_bmi(w: i32, h: i32) -> BITMAPINFO {
    BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            biHeight: -h, // top-down
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            biSizeImage: 0,
            biXPelsPerMeter: 0,
            biYPelsPerMeter: 0,
            biClrUsed: 0,
            biClrImportant: 0,
        },
        bmiColors: [unsafe { std::mem::zeroed() }; 1],
    }
}

unsafe extern "system" fn wall_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    unsafe {
        match msg {
            0x0014 => 1, // WM_ERASEBKGND: prevent flicker / blanking
            WM_PAINT => {
                let mut ps: PAINTSTRUCT = std::mem::zeroed();
                let hdc_screen = BeginPaint(hwnd, &mut ps);
                let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const EyeRenderer;
                if !ptr.is_null() {
                    let r = &*ptr;
                    let pw = (ps.rcPaint.right - ps.rcPaint.left).max(1);
                    let ph = (ps.rcPaint.bottom - ps.rcPaint.top).max(1);
                    let ox = ps.rcPaint.left;
                    let oy = ps.rcPaint.top;

                    // Double-buffer into compatible DDB and BitBlt (100% Win11 WS_EX_LAYERED compatible!)
                    let mem_dc = CreateCompatibleDC(hdc_screen);
                    let mem_bmp = CreateCompatibleBitmap(hdc_screen, pw, ph);
                    let old_bmp = SelectObject(mem_dc, mem_bmp);

                    let eye_only = ps.rcPaint.left >= r.eye_x
                        && ps.rcPaint.top >= r.eye_y
                        && ps.rcPaint.right <= r.eye_x + r.eye_w as i32
                        && ps.rcPaint.bottom <= r.eye_y + r.eye_h as i32;
                    if !eye_only {
                        let bmi_bg = make_bmi(r.w as i32, r.h as i32);
                        SetDIBitsToDevice(
                            mem_dc,
                            r.off_x - ox,
                            r.off_y - oy,
                            r.w as u32,
                            r.h as u32,
                            0,
                            0,
                            0,
                            r.h as u32,
                            r.bg_bgra.as_ptr() as *const core::ffi::c_void,
                            &bmi_bg,
                            DIB_RGB_COLORS,
                        );
                    }
                    let bmi_eye = make_bmi(r.eye_w as i32, r.eye_h as i32);
                    SetDIBitsToDevice(
                        mem_dc,
                        r.eye_x - ox,
                        r.eye_y - oy,
                        r.eye_w as u32,
                        r.eye_h as u32,
                        0,
                        0,
                        0,
                        r.eye_h as u32,
                        r.eye_bgra.as_ptr() as *const core::ffi::c_void,
                        &bmi_eye,
                        DIB_RGB_COLORS,
                    );

                    BitBlt(hdc_screen, ox, oy, pw, ph, mem_dc, 0, 0, SRCCOPY);
                    SelectObject(mem_dc, old_bmp);
                    DeleteObject(mem_bmp);
                    DeleteDC(mem_dc);
                }
                EndPaint(hwnd, &ps);
                0
            }
            WM_DESTROY => 0,
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }
}

struct AppController {
    preview: bool,
    smoke_test: bool,
    settings: Settings,
    monitors: Vec<MonitorInfo>,
    assets: Arc<SharedAssets>,
    wall_cls: Vec<u16>,
    hinst: windows_sys::Win32::Foundation::HMODULE,
    ctrl_hwnd: HWND,
    tray_icon: HICON,
    surfaces: Vec<MonitorSurface>,
    audio: AudioEngine,
    panel: Option<ControlsPanel>,
    manual_paused: bool,
    game_state: Arc<Mutex<(bool, String)>>,
    last_auto_paused: bool,
    last_auto_reason: String,
    quit_flag: bool,
}

impl AppController {
    fn snapshot(&self) -> UiSnapshot {
        UiSnapshot {
            settings: self.settings.clone(),
            has_mp3: self.audio.has_mp3,
            monitor_count: self.monitors.len(),
            active_screens: self.surfaces.len(),
            manual_paused: self.manual_paused,
            auto_paused: self.last_auto_paused,
            auto_pause_reason: self.last_auto_reason.clone(),
            autostart: get_autostart(),
        }
    }

    fn sync_panel(&mut self) {
        let snap = self.snapshot();
        if let Some(p) = self.panel.as_mut() {
            p.update_snapshot(snap);
        }
    }

    fn rebuild_surfaces(&mut self) {
        for s in &mut self.surfaces {
            s.destroy();
        }
        self.surfaces.clear();

        let targets: Vec<MonitorInfo> = if self.preview || self.settings.display_mode == "single" {
            let idx = self.settings.monitor_index.min(self.monitors.len().saturating_sub(1));
            vec![self.monitors[idx].clone()]
        } else {
            self.monitors.clone()
        };

        for (i, mon) in targets.into_iter().enumerate() {
            let surf = MonitorSurface::create(
                &self.wall_cls,
                self.hinst,
                Arc::clone(&self.assets),
                mon,
                self.preview,
                self.smoke_test,
                2026 + i as u64 * 97,
            );
            self.surfaces.push(surf);
        }
    }

    fn is_paused(&self) -> bool {
        self.manual_paused || self.last_auto_paused
    }

    fn handle_action(&mut self, act: usize, lparam: LPARAM) {
        match act {
            ACT_TOGGLE_AUDIO => {
                self.settings.audio_enabled = !self.settings.audio_enabled;
                self.audio.set_enabled(self.settings.audio_enabled);
                save_settings(&self.settings);
            }
            ACT_SET_VOLUME => {
                let v = (lparam as i32).clamp(0, 100) as u8;
                self.settings.volume = v;
                self.audio.set_volume(v);
                save_settings(&self.settings);
            }
            ACT_SET_SOURCE_MP3 => {
                self.settings.audio_source = "mp3".to_string();
                self.audio.set_source("mp3");
                save_settings(&self.settings);
            }
            ACT_SET_SOURCE_SYNTH => {
                self.settings.audio_source = "synth".to_string();
                self.audio.set_source("synth");
                save_settings(&self.settings);
            }
            ACT_SET_DISP_ALL => {
                if self.settings.display_mode != "all" {
                    self.settings.display_mode = "all".to_string();
                    save_settings(&self.settings);
                    if !self.preview {
                        self.rebuild_surfaces();
                    }
                }
            }
            ACT_SET_DISP_SINGLE => {
                let idx = (lparam as usize).min(self.monitors.len().saturating_sub(1));
                if self.settings.display_mode != "single" || self.settings.monitor_index != idx {
                    self.settings.display_mode = "single".to_string();
                    self.settings.monitor_index = idx;
                    save_settings(&self.settings);
                    if !self.preview {
                        self.rebuild_surfaces();
                    }
                }
            }
            ACT_SET_FPS => {
                let f = lparam as u32;
                if f == 30 || f == 45 || f == 60 {
                    self.settings.fps = f;
                    save_settings(&self.settings);
                }
            }
            ACT_TOGGLE_GAME_PAUSE => {
                self.settings.pause_on_game = !self.settings.pause_on_game;
                if !self.settings.pause_on_game {
                    self.last_auto_paused = false;
                    self.last_auto_reason.clear();
                    self.audio.set_paused(self.is_paused());
                }
                save_settings(&self.settings);
            }
            ACT_TOGGLE_AUTOSTART => {
                let cur = get_autostart();
                set_autostart(!cur);
            }
            ACT_BLINK => {
                for s in &mut self.surfaces {
                    s.renderer.force_blink();
                }
            }
            ACT_TOGGLE_PAUSE => {
                self.manual_paused = !self.manual_paused;
                self.audio.set_paused(self.is_paused());
            }
            ACT_QUIT => {
                self.quit_flag = true;
                unsafe { PostQuitMessage(0) };
                return;
            }
            _ => {}
        }
        self.sync_panel();
    }

    fn show_tray_menu(&self) {
        unsafe {
            let hmenu = CreatePopupMenu();
            AppendMenuW(hmenu, MF_STRING, IDM_OPEN_UI, wide("Controls & Volume...").as_ptr());
            AppendMenuW(
                hmenu,
                MF_STRING | if self.settings.audio_enabled { MF_CHECKED } else { MF_UNCHECKED },
                IDM_AUDIO,
                wide("Ambient Sound").as_ptr(),
            );
            AppendMenuW(hmenu, MF_SEPARATOR, 0, null());
            AppendMenuW(hmenu, MF_STRING, IDM_BLINK, wide("Blink Now").as_ptr());
            AppendMenuW(
                hmenu,
                MF_STRING | if self.manual_paused { MF_CHECKED } else { MF_UNCHECKED },
                IDM_PAUSE,
                wide("Pause Wallpaper").as_ptr(),
            );

            if self.monitors.len() > 1 && !self.preview {
                let sub = CreatePopupMenu();
                AppendMenuW(
                    sub,
                    MF_STRING | if self.settings.display_mode == "all" { MF_CHECKED } else { MF_UNCHECKED },
                    IDM_DISP_ALL,
                    wide(&format!("All Screens ({})", self.monitors.len())).as_ptr(),
                );
                AppendMenuW(sub, MF_SEPARATOR, 0, null());
                for (i, m) in self.monitors.iter().enumerate() {
                    let chk = self.settings.display_mode == "single" && self.settings.monitor_index == i;
                    let lbl = format!(
                        "Monitor {} ({}x{}){}",
                        i + 1,
                        m.width,
                        m.height,
                        if m.primary { " [Primary]" } else { "" }
                    );
                    AppendMenuW(
                        sub,
                        MF_STRING | if chk { MF_CHECKED } else { MF_UNCHECKED },
                        IDM_DISP_BASE + i,
                        wide(&lbl).as_ptr(),
                    );
                }
                AppendMenuW(hmenu, MF_POPUP, sub as usize, wide("Displays").as_ptr());
            }

            AppendMenuW(hmenu, MF_SEPARATOR, 0, null());
            AppendMenuW(
                hmenu,
                MF_STRING | if get_autostart() { MF_CHECKED } else { MF_UNCHECKED },
                IDM_AUTOSTART,
                wide("Start with Windows").as_ptr(),
            );
            AppendMenuW(hmenu, MF_STRING, IDM_QUIT, wide("Quit").as_ptr());

            let mut pt = POINT { x: 0, y: 0 };
            GetCursorPos(&mut pt);
            SetForegroundWindow(self.ctrl_hwnd);
            TrackPopupMenu(
                hmenu,
                TPM_RIGHTBUTTON | TPM_LEFTALIGN | TPM_BOTTOMALIGN,
                pt.x,
                pt.y,
                0,
                self.ctrl_hwnd,
                null(),
            );
            DestroyMenu(hmenu);
        }
    }
}

unsafe extern "system" fn ctrl_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    unsafe {
        let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut AppController;
        if ptr.is_null() {
            return DefWindowProcW(hwnd, msg, wparam, lparam);
        }
        let app = &mut *ptr;

        match msg {
            WM_TRAY_ICON => {
                let ev = (lparam & 0xFFFF) as u32;
                if ev == WM_RBUTTONUP {
                    app.show_tray_menu();
                } else if ev == WM_LBUTTONUP || ev == WM_LBUTTONDBLCLK {
                    let snap = app.snapshot();
                    if let Some(p) = app.panel.as_mut() {
                        p.show(snap);
                    }
                }
                0
            }
            WM_COMMAND => {
                let id = wparam & 0xFFFF;
                match id {
                    IDM_OPEN_UI => {
                        let snap = app.snapshot();
                        if let Some(p) = app.panel.as_mut() {
                            p.show(snap);
                        }
                    }
                    IDM_AUDIO => app.handle_action(ACT_TOGGLE_AUDIO, 0),
                    IDM_BLINK => app.handle_action(ACT_BLINK, 0),
                    IDM_PAUSE => app.handle_action(ACT_TOGGLE_PAUSE, 0),
                    IDM_DISP_ALL => app.handle_action(ACT_SET_DISP_ALL, 0),
                    IDM_AUTOSTART => app.handle_action(ACT_TOGGLE_AUTOSTART, 0),
                    IDM_QUIT => app.handle_action(ACT_QUIT, 0),
                    x if x >= IDM_DISP_BASE && x < IDM_DISP_BASE + 16 => {
                        app.handle_action(ACT_SET_DISP_SINGLE, (x - IDM_DISP_BASE) as LPARAM);
                    }
                    _ => {}
                }
                0
            }
            WM_UI_ACTION => {
                app.handle_action(wparam, lparam);
                0
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }
}

fn add_tray_icon(hwnd: HWND, hicon: HICON) {
    unsafe {
        let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
        nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
        nid.hWnd = hwnd;
        nid.uID = 1;
        nid.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
        nid.uCallbackMessage = WM_TRAY_ICON;
        nid.hIcon = hicon;
        let tip = wide("Revelations 2 Eye Wallpaper");
        let n = tip.len().min(nid.szTip.len());
        nid.szTip[..n].copy_from_slice(&tip[..n]);
        Shell_NotifyIconW(NIM_ADD, &nid);
    }
}

fn remove_tray_icon(hwnd: HWND) {
    unsafe {
        let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
        nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
        nid.hWnd = hwnd;
        nid.uID = 1;
        Shell_NotifyIconW(NIM_DELETE, &nid);
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let preview = args.iter().any(|a| a == "--preview");
    let smoke_test = args.iter().any(|a| a == "--smoke-test");
    let bench = args.iter().any(|a| a == "--bench");

    enable_dpi_awareness();

    if bench {
        let assets = SharedAssets::new();
        let mut r = EyeRenderer::new(assets, 1920, 1080, 1);
        let t0 = Instant::now();
        for i in 0..120 {
            r.render(1.0 / 60.0, 400.0 + i as f32 * 5.0, 300.0 + i as f32 * 3.0);
        }
        let active_ms = t0.elapsed().as_secs_f64() * 1000.0 / 120.0;
        for _ in 0..30 {
            r.render(1.0 / 30.0, 700.0, 500.0);
        }
        let t1 = Instant::now();
        let mut skipped = 0;
        for _ in 0..120 {
            if !r.render(1.0 / 60.0, 700.0, 500.0) {
                skipped += 1;
            }
        }
        let idle_ms = t1.elapsed().as_secs_f64() * 1000.0 / 120.0;
        let msg = format!(
            "RUST_BENCH: active={active_ms:.3} ms/frame | idle={idle_ms:.5} ms/frame (skipped {skipped}/120)\n"
        );
        let _ = std::fs::write(std::env::temp_dir().join("re_rust_bench.txt"), msg);
        return;
    }

    let mutex = if !preview && !smoke_test {
        match acquire_single_instance_mutex() {
            Some(m) => Some(m),
            None => return,
        }
    } else {
        None
    };

    unsafe { timeBeginPeriod(1) };

    let hinst = unsafe { GetModuleHandleW(null()) };
    let wall_cls = wide("RE_Rev2_Wallpaper_Surface");
    let ctrl_cls = wide("RE_Rev2_Wallpaper_Controller");

    unsafe {
        let wc_wall = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: 0x0003,
            lpfnWndProc: Some(wall_wnd_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinst,
            hIcon: null_mut(),
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            hbrBackground: null_mut(),
            lpszMenuName: null(),
            lpszClassName: wall_cls.as_ptr(),
            hIconSm: null_mut(),
        };
        RegisterClassExW(&wc_wall);

        let wc_ctrl = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: 0,
            lpfnWndProc: Some(ctrl_wnd_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinst,
            hIcon: null_mut(),
            hCursor: null_mut(),
            hbrBackground: null_mut(),
            lpszMenuName: null(),
            lpszClassName: ctrl_cls.as_ptr(),
            hIconSm: null_mut(),
        };
        RegisterClassExW(&wc_ctrl);
    }

    let ctrl_hwnd = unsafe {
        CreateWindowExW(
            0,
            ctrl_cls.as_ptr(),
            wide("RE_Rev2_Ctrl").as_ptr(),
            0,
            0,
            0,
            0,
            0,
            null_mut(),
            null_mut(),
            hinst,
            null_mut(),
        )
    };

    let settings = load_settings();
    let monitors = get_monitors();
    let assets = SharedAssets::new();
    let icon_bgra = generate_eye_icon_bgra(&assets, 32);
    let tray_icon = create_hicon_from_bgra(&icon_bgra, 32);
    let audio = AudioEngine::new(settings.audio_enabled, settings.volume, &settings.audio_source);

    let game_state = Arc::new(Mutex::new((false, String::new())));
    let stop_watcher = Arc::new(AtomicBool::new(false));

    let mut app = Box::new(AppController {
        preview,
        smoke_test,
        settings,
        monitors: monitors.clone(),
        assets: Arc::clone(&assets),
        wall_cls,
        hinst,
        ctrl_hwnd,
        tray_icon,
        surfaces: Vec::new(),
        audio,
        panel: None,
        manual_paused: false,
        game_state: Arc::clone(&game_state),
        last_auto_paused: false,
        last_auto_reason: String::new(),
        quit_flag: false,
    });

    app.rebuild_surfaces();

    let snap = app.snapshot();
    if !smoke_test {
        let panel = ControlsPanel::create(ctrl_hwnd, &monitors[0], &assets, snap);
        app.panel = Some(panel);
        add_tray_icon(ctrl_hwnd, tray_icon);
    }

    unsafe {
        SetWindowLongPtrW(ctrl_hwnd, GWLP_USERDATA, (&mut *app as *mut AppController) as isize);
    }

    // Background game-watcher thread (checks every 1.5s, near-zero CPU)
    let gs_c = Arc::clone(&game_state);
    let sw_c = Arc::clone(&stop_watcher);
    let mons_c = monitors;
    let own_hwnds: Vec<usize> = app.surfaces.iter().map(|s| s.hwnd as usize).collect();
    let watcher = thread::spawn(move || {
        let hwnds: Vec<HWND> = own_hwnds.into_iter().map(|h| h as HWND).collect();
        while !sw_c.load(Ordering::Relaxed) {
            if !preview && !smoke_test {
                let res = detect_game_or_fullscreen(&mons_c, &hwnds);
                if let Ok(mut guard) = gs_c.lock() {
                    *guard = res;
                }
            }
            for _ in 0..15 {
                if sw_c.load(Ordering::Relaxed) {
                    break;
                }
                thread::sleep(Duration::from_millis(100));
            }
        }
    });

    // High-efficiency main loop (message pump + direct GDI DIB blit)
    let start_t = Instant::now();
    let mut last_t = Instant::now();
    let mut msg: MSG = unsafe { std::mem::zeroed() };

    while !app.quit_flag {
        unsafe {
            while PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) != 0 {
                if msg.message == WM_QUIT {
                    app.quit_flag = true;
                    break;
                }
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        if app.quit_flag {
            break;
        }
        if smoke_test && start_t.elapsed() > Duration::from_millis(900) {
            break;
        }

        // Sync game watcher state
        if app.settings.pause_on_game && !preview && !smoke_test {
            let changed = if let Ok(guard) = app.game_state.try_lock() {
                if guard.0 != app.last_auto_paused || guard.1 != app.last_auto_reason {
                    Some((guard.0, guard.1.clone()))
                } else {
                    None
                }
            } else {
                None
            };
            if let Some((paused, reason)) = changed {
                app.last_auto_paused = paused;
                app.last_auto_reason = reason;
                app.audio.set_paused(app.is_paused());
                app.sync_panel();
            }
        }

        if app.is_paused() {
            thread::sleep(Duration::from_millis(60));
            last_t = Instant::now();
            continue;
        }

        let now = Instant::now();
        let dt = now.duration_since(last_t).as_secs_f32().clamp(0.0, 0.1);
        last_t = now;

        let (gx, gy) = get_global_cursor_pos();
        let mut any_rendered = false;
        for s in &mut app.surfaces {
            let mx = (gx - s.monitor.x) as f32;
            let my = (gy - s.monitor.y) as f32;
            if s.renderer.render(dt, mx, my) {
                s.blit_eye();
                any_rendered = true;
            }
        }

        if !any_rendered {
            // Eye settled & not blinking: sleep 25ms (~0.0% CPU!)
            thread::sleep(Duration::from_millis(25));
        } else {
            let target = Duration::from_secs_f64(1.0 / app.settings.fps as f64);
            let spent = now.elapsed();
            if target > spent {
                thread::sleep(target - spent);
            }
        }
    }

    // Clean shutdown
    stop_watcher.store(true, Ordering::SeqCst);
    let _ = watcher.join();
    app.audio.stop();
    if let Some(p) = app.panel.take() {
        p.destroy();
    }
    if !smoke_test {
        remove_tray_icon(ctrl_hwnd);
    }
    for s in &mut app.surfaces {
        s.destroy();
    }
    unsafe {
        SetWindowLongPtrW(ctrl_hwnd, GWLP_USERDATA, 0);
        DestroyWindow(ctrl_hwnd);
        if !tray_icon.is_null() {
            DestroyIcon(tray_icon);
        }
        timeEndPeriod(1);
    }
    if let Some(m) = mutex {
        release_mutex(m);
    }
}
