use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BeginPaint, BitBlt, CLEARTYPE_QUALITY,
    CreateCompatibleBitmap, CreateCompatibleDC, CreateFontW, CreatePen, CreateSolidBrush,
    DIB_RGB_COLORS, DeleteDC, DeleteObject, DrawTextW, Ellipse, EndPaint, FW_BOLD, FW_NORMAL,
    FillRect, InvalidateRect, OUT_TT_PRECIS, PAINTSTRUCT, PS_SOLID, RoundRect, SRCCOPY,
    SelectObject, SetBkMode, SetDIBitsToDevice, SetTextColor, TRANSPARENT,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetClientRect, GetWindowLongPtrW,
    GWLP_USERDATA, IDC_ARROW, IDC_HAND, LoadCursorW, PostMessageW, RegisterClassExW,
    SW_HIDE, SW_SHOW, SendMessageW, SetCursor, SetForegroundWindow, SetWindowLongPtrW,
    SetWindowPos, ShowWindow, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_NCLBUTTONDOWN,
    WM_PAINT, WNDCLASSEXW, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

use crate::renderer::{SharedAssets, generate_eye_icon_bgra};
use crate::settings::Settings;
use crate::win32::{MonitorInfo, apply_win11_rounded_corners, get_autostart, wide};

// Grounded Resident Evil: Revelations 2 bulkhead palette (Win32 COLORREF = 0x00BBGGRR)
const fn rgb(r: u8, g: u8, b: u8) -> COLORREF {
    (r as u32) | ((g as u32) << 8) | ((b as u32) << 16)
}

const C_BG_DEEP: COLORREF = rgb(12, 10, 11);
const C_BG_HEADER: COLORREF = rgb(19, 15, 17);
const C_BG_SURFACE: COLORREF = rgb(23, 19, 21);
const C_BG_ACTIVE: COLORREF = rgb(36, 30, 33);
const C_BG_HOVER: COLORREF = rgb(33, 27, 30);
const C_BORDER: COLORREF = rgb(45, 37, 40);
const C_DIVIDER: COLORREF = rgb(34, 28, 31);
const C_TEXT: COLORREF = rgb(235, 226, 220);
const C_MUTED: COLORREF = rgb(143, 126, 120);
const C_EMERALD: COLORREF = rgb(58, 166, 120);
const C_EMERALD_HI: COLORREF = rgb(72, 190, 138);
const C_AMBER: COLORREF = rgb(217, 162, 59);
const C_CRIMSON: COLORREF = rgb(168, 36, 42);
const C_CRIMSON_HI: COLORREF = rgb(198, 48, 55);
const C_TRACK_OFF: COLORREF = rgb(40, 34, 37);
const C_KNOB: COLORREF = rgb(245, 238, 233);

pub const WM_UI_ACTION: u32 = 0x0400 + 201;

// Action IDs posted back to the main controller window via WM_UI_ACTION
pub const ACT_TOGGLE_AUDIO: usize = 1;
pub const ACT_SET_VOLUME: usize = 2;
pub const ACT_SET_SOURCE_MP3: usize = 3;
pub const ACT_SET_SOURCE_SYNTH: usize = 4;
pub const ACT_SET_DISP_ALL: usize = 5;
pub const ACT_SET_DISP_SINGLE: usize = 6; // lparam = monitor index
pub const ACT_SET_FPS: usize = 7;         // lparam = 30/45/60
pub const ACT_TOGGLE_GAME_PAUSE: usize = 8;
pub const ACT_TOGGLE_AUTOSTART: usize = 9;
pub const ACT_BLINK: usize = 10;
pub const ACT_TOGGLE_PAUSE: usize = 11;
pub const ACT_QUIT: usize = 12;

const PANEL_W: i32 = 376;

#[derive(Clone)]
pub struct UiSnapshot {
    pub settings: Settings,
    pub has_mp3: bool,
    pub monitor_count: usize,
    pub active_screens: usize,
    pub manual_paused: bool,
    pub auto_paused: bool,
    pub auto_pause_reason: String,
    pub autostart: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum HitId {
    None,
    Close,
    AudioToggle,
    VolumeSlider,
    SrcMp3,
    SrcSynth,
    DispAll,
    DispMon(usize),
    Fps(u32),
    GamePauseToggle,
    AutostartToggle,
    BtnBlink,
    BtnPause,
    BtnQuit,
}

struct HitRect {
    id: HitId,
    rc: RECT,
}

pub struct ControlsPanel {
    pub hwnd: HWND,
    state: Box<PanelState>,
}

struct PanelState {
    owner_hwnd: HWND,
    snap: UiSnapshot,
    badge_bgra: Vec<u8>,
    hits: Vec<HitRect>,
    hover: HitId,
    dragging_vol: bool,
    vol_rect: RECT,
    panel_h: i32,
}

impl ControlsPanel {
    pub fn create(
        owner_hwnd: HWND,
        primary_mon: &MonitorInfo,
        assets: &SharedAssets,
        snap: UiSnapshot,
    ) -> Self {
        let cls_name = wide("RE_Rev2_ControlsPanel_Class");
        let hinst = unsafe { GetModuleHandleW(null()) };

        unsafe {
            let wc = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                style: 0x0003, // CS_HREDRAW | CS_VREDRAW
                lpfnWndProc: Some(panel_wnd_proc),
                cbClsExtra: 0,
                cbWndExtra: 0,
                hInstance: hinst,
                hIcon: null_mut(),
                hCursor: LoadCursorW(null_mut(), IDC_ARROW),
                hbrBackground: null_mut(),
                lpszMenuName: null(),
                lpszClassName: cls_name.as_ptr(),
                hIconSm: null_mut(),
            };
            RegisterClassExW(&wc);
        }

        let panel_h = if snap.monitor_count > 1 { 512 } else { 452 };
        let px = primary_mon.x + primary_mon.width - PANEL_W - 20;
        let py = primary_mon.y + primary_mon.height - panel_h - 64;

        let badge_bgra = generate_eye_icon_bgra(assets, 24);
        let mut state = Box::new(PanelState {
            owner_hwnd,
            snap,
            badge_bgra,
            hits: Vec::new(),
            hover: HitId::None,
            dragging_vol: false,
            vol_rect: RECT { left: 0, top: 0, right: 0, bottom: 0 },
            panel_h,
        });

        let hwnd = unsafe {
            let h = CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
                cls_name.as_ptr(),
                wide("Revelations 2 Eye Controls").as_ptr(),
                WS_POPUP,
                px,
                py,
                PANEL_W,
                panel_h,
                null_mut(),
                null_mut(),
                hinst,
                null_mut(),
            );
            SetWindowLongPtrW(h, GWLP_USERDATA, (&mut *state as *mut PanelState) as isize);
            apply_win11_rounded_corners(h);
            h
        };

        Self { hwnd, state }
    }

    pub fn update_snapshot(&mut self, snap: UiSnapshot) {
        self.state.snap = snap;
        unsafe {
            InvalidateRect(self.hwnd, null(), 0);
        }
    }

    pub fn show(&mut self, snap: UiSnapshot) {
        self.state.snap = snap;
        self.state.snap.autostart = get_autostart();
        unsafe {
            ShowWindow(self.hwnd, SW_SHOW);
            SetWindowPos(self.hwnd, (-1isize) as HWND, 0, 0, 0, 0, 0x0001 | 0x0002);
            SetForegroundWindow(self.hwnd);
            InvalidateRect(self.hwnd, null(), 0);
        }
    }

    pub fn hide(&self) {
        unsafe {
            ShowWindow(self.hwnd, SW_HIDE);
        }
    }

    pub fn destroy(&self) {
        unsafe {
            if !self.hwnd.is_null() {
                DestroyWindow(self.hwnd);
            }
        }
    }
}

fn pt_in_rect(rc: &RECT, x: i32, y: i32) -> bool {
    x >= rc.left && x < rc.right && y >= rc.top && y < rc.bottom
}

unsafe fn fill_rect_col(hdc: windows_sys::Win32::Graphics::Gdi::HDC, rc: &RECT, col: COLORREF) {
    unsafe {
        let br = CreateSolidBrush(col);
        FillRect(hdc, rc, br);
        DeleteObject(br);
    }
}

unsafe fn draw_round_box(
    hdc: windows_sys::Win32::Graphics::Gdi::HDC,
    rc: &RECT,
    radius: i32,
    fill: COLORREF,
    border: COLORREF,
) {
    unsafe {
        let br = CreateSolidBrush(fill);
        let pen = CreatePen(PS_SOLID as i32, 1, border);
        let old_b = SelectObject(hdc, br);
        let old_p = SelectObject(hdc, pen);
        RoundRect(hdc, rc.left, rc.top, rc.right, rc.bottom, radius, radius);
        SelectObject(hdc, old_b);
        SelectObject(hdc, old_p);
        DeleteObject(br);
        DeleteObject(pen);
    }
}

unsafe fn draw_text(
    hdc: windows_sys::Win32::Graphics::Gdi::HDC,
    text: &str,
    rc: &RECT,
    col: COLORREF,
    size_px: i32,
    bold: bool,
    flags: u32,
) {
    unsafe {
        let face = wide("Segoe UI");
        let fnt = CreateFontW(
            -size_px,
            0,
            0,
            0,
            if bold { FW_BOLD as i32 } else { FW_NORMAL as i32 },
            0,
            0,
            0,
            0,
            OUT_TT_PRECIS as u32,
            0,
            CLEARTYPE_QUALITY as u32,
            0,
            face.as_ptr(),
        );
        let old = SelectObject(hdc, fnt);
        SetTextColor(hdc, col);
        let mut w = wide(text);
        let mut r = *rc;
        DrawTextW(hdc, w.as_mut_ptr(), (w.len() - 1) as i32, &mut r, flags);
        SelectObject(hdc, old);
        DeleteObject(fnt);
    }
}

unsafe fn draw_toggle(
    hdc: windows_sys::Win32::Graphics::Gdi::HDC,
    x: i32,
    y: i32,
    on: bool,
    hovered: bool,
) -> RECT {
    let rc = RECT {
        left: x,
        top: y,
        right: x + 42,
        bottom: y + 22,
    };
    let track = if on {
        if hovered { C_EMERALD_HI } else { C_EMERALD }
    } else if hovered {
        rgb(55, 47, 51)
    } else {
        C_TRACK_OFF
    };
    unsafe {
        draw_round_box(hdc, &rc, 22, track, track);
        let kx = if on { rc.right - 11 } else { rc.left + 11 };
        let ky = rc.top + 11;
        let br = CreateSolidBrush(C_KNOB);
        let pen = CreatePen(PS_SOLID as i32, 1, C_KNOB);
        let ob = SelectObject(hdc, br);
        let op = SelectObject(hdc, pen);
        Ellipse(hdc, kx - 7, ky - 7, kx + 7, ky + 7);
        SelectObject(hdc, ob);
        SelectObject(hdc, op);
        DeleteObject(br);
        DeleteObject(pen);
    }
    rc
}

unsafe fn paint_panel(hwnd: HWND, st: &mut PanelState) {
    unsafe {
        let mut ps: PAINTSTRUCT = std::mem::zeroed();
        let hdc_screen = BeginPaint(hwnd, &mut ps);
        let mut client: RECT = std::mem::zeroed();
        GetClientRect(hwnd, &mut client);
        let w = client.right - client.left;
        let h = client.bottom - client.top;

        // Double buffer to prevent any flicker
        let hdc = CreateCompatibleDC(hdc_screen);
        let bmp = CreateCompatibleBitmap(hdc_screen, w, h);
        let old_bmp = SelectObject(hdc, bmp);
        SetBkMode(hdc, TRANSPARENT as i32);

        st.hits.clear();

        // Outer border & background
        fill_rect_col(hdc, &client, C_BORDER);
        let inner = RECT { left: 1, top: 1, right: w - 1, bottom: h - 1 };
        fill_rect_col(hdc, &inner, C_BG_DEEP);

        // ---- Header ----
        let header_rc = RECT { left: 1, top: 1, right: w - 1, bottom: 58 };
        fill_rect_col(hdc, &header_rc, C_BG_HEADER);
        fill_rect_col(hdc, &RECT { left: 1, top: 58, right: w - 1, bottom: 59 }, C_DIVIDER);

        // Eye badge (24x24)
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: 24,
                biHeight: -24,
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
        SetDIBitsToDevice(
            hdc,
            16,
            17,
            24,
            24,
            0,
            0,
            0,
            24,
            st.badge_bgra.as_ptr() as *const core::ffi::c_void,
            &bmi,
            DIB_RGB_COLORS,
        );

        draw_text(
            hdc,
            "Revelations 2 Eye",
            &RECT { left: 50, top: 12, right: w - 48, bottom: 32 },
            C_TEXT,
            15,
            true,
            0x0020,
        );

        let (dot_col, status_txt) = if st.snap.auto_paused {
            let reason = if st.snap.auto_pause_reason.is_empty() {
                "Stopped — game running".to_string()
            } else {
                st.snap.auto_pause_reason.clone()
            };
            (C_AMBER, reason)
        } else if st.snap.manual_paused {
            (C_MUTED, "Paused".to_string())
        } else {
            let n = st.snap.active_screens;
            (
                C_EMERALD,
                format!("Active on {n} screen{}", if n == 1 { "" } else { "s" }),
            )
        };

        let br_dot = CreateSolidBrush(dot_col);
        let pen_dot = CreatePen(PS_SOLID as i32, 1, dot_col);
        let ob = SelectObject(hdc, br_dot);
        let op = SelectObject(hdc, pen_dot);
        Ellipse(hdc, 51, 37, 58, 44);
        SelectObject(hdc, ob);
        SelectObject(hdc, op);
        DeleteObject(br_dot);
        DeleteObject(pen_dot);

        draw_text(
            hdc,
            &status_txt,
            &RECT { left: 64, top: 32, right: w - 48, bottom: 48 },
            if st.snap.auto_paused { C_AMBER } else { C_MUTED },
            12,
            false,
            0x0020,
        );

        // Close X button
        let close_rc = RECT { left: w - 40, top: 13, right: w - 12, bottom: 41 };
        if st.hover == HitId::Close {
            draw_round_box(hdc, &close_rc, 6, C_CRIMSON, C_CRIMSON);
        }
        draw_text(
            hdc,
            "✕",
            &close_rc,
            if st.hover == HitId::Close { rgb(255, 255, 255) } else { C_MUTED },
            14,
            false,
            0x0025,
        );
        st.hits.push(HitRect { id: HitId::Close, rc: close_rc });

        // ---- Body ----
        let pad_x = 18;
        let right_x = w - 18;
        let mut y = 74;

        // 1. Ambient sound toggle
        draw_text(hdc, "Ambient sound", &RECT { left: pad_x, top: y, right: right_x - 52, bottom: y + 18 }, C_TEXT, 14, false, 0x0020);
        draw_text(hdc, "Play soundtrack or horror drone", &RECT { left: pad_x, top: y + 18, right: right_x - 52, bottom: y + 34 }, C_MUTED, 11, false, 0x0020);
        let sw_aud = draw_toggle(hdc, right_x - 42, y + 6, st.snap.settings.audio_enabled, st.hover == HitId::AudioToggle);
        st.hits.push(HitRect { id: HitId::AudioToggle, rc: sw_aud });
        y += 46;

        // 2. Volume slider
        draw_text(hdc, "Volume", &RECT { left: pad_x, top: y, right: pad_x + 120, bottom: y + 16 }, C_MUTED, 12, false, 0x0020);
        draw_text(
            hdc,
            &format!("{}%", st.snap.settings.volume),
            &RECT { left: right_x - 60, top: y, right: right_x, bottom: y + 16 },
            C_AMBER,
            12,
            true,
            0x0022, // DT_RIGHT | DT_SINGLELINE
        );
        y += 20;

        let vol_rc = RECT { left: pad_x, top: y, right: right_x, bottom: y + 24 };
        st.vol_rect = vol_rc;
        st.hits.push(HitRect { id: HitId::VolumeSlider, rc: vol_rc });
        let cy = (vol_rc.top + vol_rc.bottom) / 2;
        let rail_l = vol_rc.left + 8;
        let rail_r = vol_rc.right - 8;
        let span = (rail_r - rail_l).max(1);
        let tx = rail_l + (span * st.snap.settings.volume as i32) / 100;

        draw_round_box(hdc, &RECT { left: rail_l, top: cy - 3, right: rail_r, bottom: cy + 3 }, 6, C_TRACK_OFF, C_TRACK_OFF);
        if st.snap.settings.volume > 0 {
            draw_round_box(hdc, &RECT { left: rail_l, top: cy - 3, right: tx.max(rail_l + 4), bottom: cy + 3 }, 6, C_AMBER, C_AMBER);
        }
        let tr = if st.hover == HitId::VolumeSlider || st.dragging_vol { 8 } else { 7 };
        let br_t = CreateSolidBrush(C_KNOB);
        let pen_t = CreatePen(PS_SOLID as i32, 2, if st.snap.settings.volume > 0 { C_AMBER } else { C_BORDER });
        let ob = SelectObject(hdc, br_t);
        let op = SelectObject(hdc, pen_t);
        Ellipse(hdc, tx - tr, cy - tr, tx + tr, cy + tr);
        SelectObject(hdc, ob);
        SelectObject(hdc, op);
        DeleteObject(br_t);
        DeleteObject(pen_t);
        y += 32;

        // 3. Audio source segmented control
        let src_items = [
            (HitId::SrcMp3, "MP3 track", st.snap.settings.audio_source == "mp3", st.snap.has_mp3),
            (HitId::SrcSynth, "Horror synth", st.snap.settings.audio_source == "synth", true),
        ];
        draw_segmented(hdc, pad_x, y, right_x - pad_x, 30, &src_items, C_AMBER, st.hover, &mut st.hits);
        y += 44;

        // Divider
        fill_rect_col(hdc, &RECT { left: pad_x, top: y, right: right_x, bottom: y + 1 }, C_DIVIDER);
        y += 14;

        // 4. Displays segmented control (if >1 monitor)
        if st.snap.monitor_count > 1 {
            draw_text(hdc, "Displays", &RECT { left: pad_x, top: y, right: right_x, bottom: y + 16 }, C_MUTED, 12, false, 0x0020);
            y += 20;
            let mut disp_items: Vec<(HitId, String, bool, bool)> = Vec::new();
            disp_items.push((
                HitId::DispAll,
                format!("All screens ({})", st.snap.monitor_count),
                st.snap.settings.display_mode == "all",
                true,
            ));
            for i in 0..st.snap.monitor_count.min(3) {
                disp_items.push((
                    HitId::DispMon(i),
                    format!("Monitor {}", i + 1),
                    st.snap.settings.display_mode == "single" && st.snap.settings.monitor_index == i,
                    true,
                ));
            }
            let refs: Vec<(HitId, &str, bool, bool)> = disp_items
                .iter()
                .map(|(id, s, act, en)| (*id, s.as_str(), *act, *en))
                .collect();
            draw_segmented(hdc, pad_x, y, right_x - pad_x, 30, &refs, C_EMERALD, st.hover, &mut st.hits);
            y += 42;
        }

        // 5. Frame rate segmented control
        draw_text(hdc, "Frame rate", &RECT { left: pad_x, top: y, right: right_x, bottom: y + 16 }, C_MUTED, 12, false, 0x0020);
        y += 20;
        let fps_items = [
            (HitId::Fps(30), "30 FPS", st.snap.settings.fps == 30, true),
            (HitId::Fps(45), "45 FPS", st.snap.settings.fps == 45, true),
            (HitId::Fps(60), "60 FPS", st.snap.settings.fps == 60, true),
        ];
        draw_segmented(hdc, pad_x, y, right_x - pad_x, 30, &fps_items, C_EMERALD, st.hover, &mut st.hits);
        y += 44;

        // 6. Stop when a game opens
        draw_text(hdc, "Stop when a game opens", &RECT { left: pad_x, top: y, right: right_x - 52, bottom: y + 18 }, C_TEXT, 14, false, 0x0020);
        draw_text(hdc, "Suspends rendering and audio completely", &RECT { left: pad_x, top: y + 18, right: right_x - 52, bottom: y + 34 }, C_MUTED, 11, false, 0x0020);
        let sw_game = draw_toggle(hdc, right_x - 42, y + 6, st.snap.settings.pause_on_game, st.hover == HitId::GamePauseToggle);
        st.hits.push(HitRect { id: HitId::GamePauseToggle, rc: sw_game });
        y += 46;

        // Divider
        fill_rect_col(hdc, &RECT { left: pad_x, top: y, right: right_x, bottom: y + 1 }, C_DIVIDER);
        y += 14;

        // 7. Start with Windows
        draw_text(hdc, "Start with Windows", &RECT { left: pad_x, top: y, right: right_x - 52, bottom: y + 18 }, C_TEXT, 14, false, 0x0020);
        draw_text(hdc, "Launch automatically when you sign in", &RECT { left: pad_x, top: y + 18, right: right_x - 52, bottom: y + 34 }, C_MUTED, 11, false, 0x0020);
        let sw_auto = draw_toggle(hdc, right_x - 42, y + 6, st.snap.autostart, st.hover == HitId::AutostartToggle);
        st.hits.push(HitRect { id: HitId::AutostartToggle, rc: sw_auto });

        // ---- Footer ----
        let foot_top = h - 52;
        fill_rect_col(hdc, &RECT { left: 1, top: foot_top, right: w - 1, bottom: foot_top + 1 }, C_DIVIDER);
        fill_rect_col(hdc, &RECT { left: 1, top: foot_top + 1, right: w - 1, bottom: h - 1 }, C_BG_HEADER);

        let blink_rc = RECT { left: pad_x, top: foot_top + 11, right: pad_x + 68, bottom: foot_top + 41 };
        draw_round_box(
            hdc,
            &blink_rc,
            6,
            if st.hover == HitId::BtnBlink { C_BG_HOVER } else { C_BG_SURFACE },
            C_BORDER,
        );
        draw_text(hdc, "Blink", &blink_rc, C_TEXT, 13, true, 0x0025);
        st.hits.push(HitRect { id: HitId::BtnBlink, rc: blink_rc });

        let pause_rc = RECT { left: pad_x + 76, top: foot_top + 11, right: pad_x + 154, bottom: foot_top + 41 };
        draw_round_box(
            hdc,
            &pause_rc,
            6,
            if st.hover == HitId::BtnPause { C_BG_HOVER } else { C_BG_SURFACE },
            C_BORDER,
        );
        draw_text(
            hdc,
            if st.snap.manual_paused { "Resume" } else { "Pause" },
            &pause_rc,
            C_TEXT,
            13,
            true,
            0x0025,
        );
        st.hits.push(HitRect { id: HitId::BtnPause, rc: pause_rc });

        let quit_rc = RECT { left: right_x - 118, top: foot_top + 11, right: right_x, bottom: foot_top + 41 };
        let q_col = if st.hover == HitId::BtnQuit { C_CRIMSON_HI } else { C_CRIMSON };
        draw_round_box(hdc, &quit_rc, 6, q_col, q_col);
        draw_text(hdc, "Quit wallpaper", &quit_rc, rgb(255, 255, 255), 13, true, 0x0025);
        st.hits.push(HitRect { id: HitId::BtnQuit, rc: quit_rc });

        BitBlt(hdc_screen, 0, 0, w, h, hdc, 0, 0, SRCCOPY);
        SelectObject(hdc, old_bmp);
        DeleteObject(bmp);
        DeleteDC(hdc);
        EndPaint(hwnd, &ps);
    }
}

#[allow(clippy::too_many_arguments)]
unsafe fn draw_segmented(
    hdc: windows_sys::Win32::Graphics::Gdi::HDC,
    x: i32,
    y: i32,
    total_w: i32,
    h: i32,
    items: &[(HitId, &str, bool, bool)],
    accent: COLORREF,
    hover: HitId,
    hits: &mut Vec<HitRect>,
) {
    unsafe {
        let outer = RECT { left: x, top: y, right: x + total_w, bottom: y + h };
        fill_rect_col(hdc, &outer, C_BORDER);
        let n = items.len().max(1) as i32;
        let seg_w = (total_w - 2) / n;
        for (i, &(id, label, active, enabled)) in items.iter().enumerate() {
            let lx = x + 1 + i as i32 * seg_w;
            let rx = if i as i32 == n - 1 { x + total_w - 1 } else { lx + seg_w - 1 };
            let rc = RECT { left: lx, top: y + 1, right: rx, bottom: y + h - 1 };
            let bg = if !enabled {
                rgb(18, 15, 16)
            } else if active {
                C_BG_ACTIVE
            } else if hover == id {
                C_BG_HOVER
            } else {
                C_BG_SURFACE
            };
            fill_rect_col(hdc, &rc, bg);
            if active && enabled {
                fill_rect_col(hdc, &RECT { left: rc.left, top: rc.bottom - 2, right: rc.right, bottom: rc.bottom }, accent);
            }
            let fg = if !enabled {
                rgb(77, 66, 64)
            } else if active {
                C_TEXT
            } else {
                C_MUTED
            };
            draw_text(hdc, label, &rc, fg, 12, true, 0x0025);
            if enabled {
                hits.push(HitRect { id, rc });
            }
        }
    }
}

fn calc_vol_from_x(rc: &RECT, x: i32) -> u8 {
    let rail_l = rc.left + 8;
    let rail_r = rc.right - 8;
    let span = (rail_r - rail_l).max(1);
    let pct = ((x - rail_l) * 100 + span / 2) / span;
    pct.clamp(0, 100) as u8
}

unsafe extern "system" fn panel_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    unsafe {
        let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut PanelState;
        if ptr.is_null() {
            return DefWindowProcW(hwnd, msg, wparam, lparam);
        }
        let st = &mut *ptr;

        match msg {
            WM_PAINT => {
                paint_panel(hwnd, st);
                0
            }
            WM_MOUSEMOVE => {
                let x = (lparam & 0xFFFF) as i16 as i32;
                let y = ((lparam >> 16) & 0xFFFF) as i16 as i32;
                if st.dragging_vol {
                    let v = calc_vol_from_x(&st.vol_rect, x);
                    if v != st.snap.settings.volume {
                        st.snap.settings.volume = v;
                        PostMessageW(st.owner_hwnd, WM_UI_ACTION, ACT_SET_VOLUME, v as LPARAM);
                        InvalidateRect(hwnd, null(), 0);
                    }
                    return 0;
                }
                let mut found = HitId::None;
                for h in &st.hits {
                    if pt_in_rect(&h.rc, x, y) {
                        found = h.id;
                        break;
                    }
                }
                SetCursor(LoadCursorW(
                    null_mut(),
                    if found != HitId::None { IDC_HAND } else { IDC_ARROW },
                ));
                if found != st.hover {
                    st.hover = found;
                    InvalidateRect(hwnd, null(), 0);
                }
                0
            }
            WM_LBUTTONDOWN => {
                let x = (lparam & 0xFFFF) as i16 as i32;
                let y = ((lparam >> 16) & 0xFFFF) as i16 as i32;
                let mut hit = HitId::None;
                for h in &st.hits {
                    if pt_in_rect(&h.rc, x, y) {
                        hit = h.id;
                        break;
                    }
                }
                match hit {
                    HitId::None => {
                        // Drag window when clicking anywhere on header
                        if y < 58 {
                            ReleaseCapture();
                            SendMessageW(hwnd, WM_NCLBUTTONDOWN, 2, 0); // HTCAPTION = 2
                        }
                    }
                    HitId::Close => {
                        ShowWindow(hwnd, SW_HIDE);
                    }
                    HitId::AudioToggle => {
                        PostMessageW(st.owner_hwnd, WM_UI_ACTION, ACT_TOGGLE_AUDIO, 0);
                    }
                    HitId::VolumeSlider => {
                        st.dragging_vol = true;
                        SetCapture(hwnd);
                        let v = calc_vol_from_x(&st.vol_rect, x);
                        st.snap.settings.volume = v;
                        PostMessageW(st.owner_hwnd, WM_UI_ACTION, ACT_SET_VOLUME, v as LPARAM);
                        InvalidateRect(hwnd, null(), 0);
                    }
                    HitId::SrcMp3 => {
                        PostMessageW(st.owner_hwnd, WM_UI_ACTION, ACT_SET_SOURCE_MP3, 0);
                    }
                    HitId::SrcSynth => {
                        PostMessageW(st.owner_hwnd, WM_UI_ACTION, ACT_SET_SOURCE_SYNTH, 0);
                    }
                    HitId::DispAll => {
                        PostMessageW(st.owner_hwnd, WM_UI_ACTION, ACT_SET_DISP_ALL, 0);
                    }
                    HitId::DispMon(idx) => {
                        PostMessageW(st.owner_hwnd, WM_UI_ACTION, ACT_SET_DISP_SINGLE, idx as LPARAM);
                    }
                    HitId::Fps(f) => {
                        PostMessageW(st.owner_hwnd, WM_UI_ACTION, ACT_SET_FPS, f as LPARAM);
                    }
                    HitId::GamePauseToggle => {
                        PostMessageW(st.owner_hwnd, WM_UI_ACTION, ACT_TOGGLE_GAME_PAUSE, 0);
                    }
                    HitId::AutostartToggle => {
                        PostMessageW(st.owner_hwnd, WM_UI_ACTION, ACT_TOGGLE_AUTOSTART, 0);
                    }
                    HitId::BtnBlink => {
                        PostMessageW(st.owner_hwnd, WM_UI_ACTION, ACT_BLINK, 0);
                    }
                    HitId::BtnPause => {
                        PostMessageW(st.owner_hwnd, WM_UI_ACTION, ACT_TOGGLE_PAUSE, 0);
                    }
                    HitId::BtnQuit => {
                        PostMessageW(st.owner_hwnd, WM_UI_ACTION, ACT_QUIT, 0);
                    }
                }
                let _ = POINT { x, y };
                0
            }
            WM_LBUTTONUP => {
                if st.dragging_vol {
                    st.dragging_vol = false;
                    ReleaseCapture();
                    InvalidateRect(hwnd, null(), 0);
                }
                0
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }
}
