use std::f32::consts::PI;
use std::sync::Arc;
use windows_sys::Win32::Foundation::RECT;
use windows_sys::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CLEARTYPE_QUALITY, CreateCompatibleDC, CreateDIBSection,
    CreateFontW, DIB_RGB_COLORS, DeleteDC, DeleteObject, DrawTextW, FW_BOLD, GetTextMetricsW,
    OUT_TT_PRECIS, SelectObject, SetBkColor, SetTextColor, TEXTMETRICW,
};

pub const RAMP_CHARS: &[u8] = b" .,-~:;=+/1379#%@8W";
pub const N_RAMP: usize = RAMP_CHARS.len();
pub const IDX_GLINT: usize = N_RAMP;
pub const IDX_VEIN: usize = 4; // '~'
pub const VEIN_TEX_N: usize = 320;
pub const IRIS_TEX_N: usize = 256;

#[inline]
pub fn clamp_f32(v: f32, lo: f32, hi: f32) -> f32 {
    if v < lo {
        lo
    } else if v > hi {
        hi
    } else {
        v
    }
}

/// Deterministic fast PRNG (xorshift64*) for procedural textures & micro-saccades.
#[derive(Clone)]
pub struct FastRng {
    state: u64,
}

impl FastRng {
    pub fn new(seed: u64) -> Self {
        Self {
            state: seed.wrapping_add(0x9E37_79B9_7F4A_7C15),
        }
    }

    #[inline]
    pub fn next_u64(&mut self) -> u64 {
        let mut x = self.state;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.state = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    #[inline]
    pub fn next_f32(&mut self) -> f32 {
        ((self.next_u64() >> 40) as f32) * (1.0 / 16_777_216.0)
    }

    #[inline]
    pub fn uniform(&mut self, lo: f32, hi: f32) -> f32 {
        lo + (hi - lo) * self.next_f32()
    }
}

/// Shared pre-baked procedural noise tables, LUTs, veins, iris, and ASCII glyph atlas.
pub struct SharedAssets {
    pub perm: [u8; 256],
    pub vals: [f32; 256],
    pub flesh_lut: [[u8; 3]; 256],
    pub sclera_lut: [[u8; 3]; 256],
    pub vein_tex: Vec<f32>,       // VEIN_TEX_N * VEIN_TEX_N
    pub iris_tex: Vec<[u8; 3]>,   // IRIS_TEX_N * IRIS_TEX_N
    pub cw: usize,
    pub ch: usize,
    pub glyph_atlas: Vec<u8>,     // (N_RAMP + 1) * ch * cw (0 or 1)
}

impl SharedAssets {
    pub fn new() -> Arc<Self> {
        let mut rng = FastRng::new(1337);
        let mut perm = [0u8; 256];
        for (i, slot) in perm.iter_mut().enumerate() {
            *slot = i as u8;
        }
        // Fisher-Yates shuffle
        for i in (1..256).rev() {
            let j = (rng.next_u64() as usize) % (i + 1);
            perm.swap(i, j);
        }
        let mut vals = [0.0f32; 256];
        for v in &mut vals {
            *v = rng.uniform(-1.0, 1.0);
        }

        let flesh_lut = build_ramp_lut(&[
            (0.00, [0.02, 0.005, 0.01]),
            (0.18, [0.11, 0.02, 0.04]),
            (0.38, [0.26, 0.05, 0.08]),
            (0.58, [0.44, 0.11, 0.13]),
            (0.76, [0.62, 0.21, 0.20]),
            (0.90, [0.80, 0.38, 0.34]),
            (1.00, [0.98, 0.72, 0.66]),
        ]);

        let sclera_lut = build_ramp_lut(&[
            (0.00, [0.28, 0.01, 0.02]),
            (0.22, [0.58, 0.06, 0.07]),
            (0.48, [0.80, 0.28, 0.26]),
            (0.72, [0.88, 0.66, 0.60]),
            (0.90, [0.95, 0.85, 0.80]),
            (1.00, [1.00, 0.96, 0.93]),
        ]);

        let vein_tex = build_bloodshot_vein_texture(VEIN_TEX_N);
        let iris_tex = build_iris_texture(IRIS_TEX_N, &perm, &vals);
        let (cw, ch, glyph_atlas) = build_gdi_glyph_atlas();

        Arc::new(Self {
            perm,
            vals,
            flesh_lut,
            sclera_lut,
            vein_tex,
            iris_tex,
            cw,
            ch,
            glyph_atlas,
        })
    }

    #[inline]
    pub fn vnoise2d(&self, x: f32, y: f32) -> f32 {
        vnoise2d(&self.perm, &self.vals, x, y)
    }

    #[inline]
    pub fn fbm2d(&self, x: f32, y: f32, octaves: u32) -> f32 {
        fbm2d(&self.perm, &self.vals, x, y, octaves)
    }
}

#[inline]
fn vnoise2d(perm: &[u8; 256], vals: &[f32; 256], x: f32, y: f32) -> f32 {
    let xfl = x.floor();
    let yfl = y.floor();
    let xf = x - xfl;
    let yf = y - yfl;
    let xi = (xfl as i32) & 255;
    let yi = (yfl as i32) & 255;
    let x1 = (xi + 1) & 255;
    let y1 = (yi + 1) & 255;
    let u = xf * xf * (3.0 - 2.0 * xf);
    let v = yf * yf * (3.0 - 2.0 * yf);
    let px0 = perm[xi as usize] as usize;
    let px1 = perm[x1 as usize] as usize;
    let aa = vals[perm[(px0 + yi as usize) & 255] as usize];
    let ba = vals[perm[(px1 + yi as usize) & 255] as usize];
    let ab = vals[perm[(px0 + y1 as usize) & 255] as usize];
    let bb = vals[perm[(px1 + y1 as usize) & 255] as usize];
    aa + (ba - aa) * u + (ab - aa) * v + (aa - ba - ab + bb) * u * v
}

#[inline]
fn fbm2d(perm: &[u8; 256], vals: &[f32; 256], x: f32, y: f32, octaves: u32) -> f32 {
    let mut total = 0.0f32;
    let mut amp = 0.5f32;
    let mut freq = 1.0f32;
    let mut norm = 0.0f32;
    for _ in 0..octaves {
        total += amp * vnoise2d(perm, vals, x * freq, y * freq);
        norm += amp;
        freq *= 2.04;
        amp *= 0.5;
    }
    total / norm
}

fn build_ramp_lut(stops: &[(f32, [f32; 3])]) -> [[u8; 3]; 256] {
    let mut out = [[0u8; 3]; 256];
    for (i, slot) in out.iter_mut().enumerate() {
        let v = i as f32 / 255.0;
        for w in stops.windows(2) {
            let (a, ca) = w[0];
            let (b, cb) = w[1];
            if v <= b {
                let t = (v - a) / (b - a);
                *slot = [
                    (clamp_f32(ca[0] + (cb[0] - ca[0]) * t, 0.0, 1.0) * 255.0) as u8,
                    (clamp_f32(ca[1] + (cb[1] - ca[1]) * t, 0.0, 1.0) * 255.0) as u8,
                    (clamp_f32(ca[2] + (cb[2] - ca[2]) * t, 0.0, 1.0) * 255.0) as u8,
                ];
                break;
            }
        }
    }
    out
}

fn draw_line_buf(buf: &mut [f32], size: usize, x0: f32, y0: f32, x1: f32, y1: f32, width: f32, val: f32) {
    let dx = x1 - x0;
    let dy = y1 - y0;
    let steps = dx.abs().max(dy.abs()).ceil().max(1.0) as i32;
    let rad = (width * 0.5).max(0.6);
    let r_i = rad.ceil() as i32;
    for s in 0..=steps {
        let t = s as f32 / steps as f32;
        let px = x0 + dx * t;
        let py = y0 + dy * t;
        let ix = px.round() as i32;
        let iy = py.round() as i32;
        for oy in -r_i..=r_i {
            let ny = iy + oy;
            if ny < 0 || ny >= size as i32 {
                continue;
            }
            for ox in -r_i..=r_i {
                let nx = ix + ox;
                if nx < 0 || nx >= size as i32 {
                    continue;
                }
                if (ox * ox + oy * oy) as f32 <= rad * rad + 0.5 {
                    let idx = ny as usize * size + nx as usize;
                    if val > buf[idx] {
                        buf[idx] = val;
                    }
                }
            }
        }
    }
}

fn box_blur(src: &[f32], size: usize, radius: usize) -> Vec<f32> {
    if radius == 0 {
        return src.to_vec();
    }
    let mut tmp = vec![0.0f32; size * size];
    let mut dst = vec![0.0f32; size * size];
    let r = radius as i32;
    let inv = 1.0 / (2 * radius + 1) as f32;

    for y in 0..size {
        let row = y * size;
        for x in 0..size {
            let mut sum = 0.0f32;
            for k in -r..=r {
                let cx = (x as i32 + k).clamp(0, size as i32 - 1) as usize;
                sum += src[row + cx];
            }
            tmp[row + x] = sum * inv;
        }
    }
    for y in 0..size {
        for x in 0..size {
            let mut sum = 0.0f32;
            for k in -r..=r {
                let cy = (y as i32 + k).clamp(0, size as i32 - 1) as usize;
                sum += tmp[cy * size + x];
            }
            dst[y * size + x] = sum * inv;
        }
    }
    dst
}

fn build_bloodshot_vein_texture(size: usize) -> Vec<f32> {
    let mut sharp = vec![0.0f32; size * size];
    let mut glow = vec![0.0f32; size * size];
    let mut rng = FastRng::new(2026);
    let cx = size as f32 * 0.5;
    let cy = size as f32 * 0.5;
    let max_r = size as f32 * 0.49;

    #[allow(clippy::too_many_arguments)]
    fn draw_branch(
        sharp: &mut [f32],
        glow: &mut [f32],
        size: usize,
        rng: &mut FastRng,
        x: f32,
        y: f32,
        ang: f32,
        length: f32,
        width: f32,
        depth: u32,
        intensity: f32,
    ) {
        let steps = ((length / 5.0) as usize).max(4);
        let seg_len = length / steps as f32;
        let mut cur_x = x;
        let mut cur_y = y;
        let mut cur_a = ang;
        for s in 0..steps {
            cur_a += rng.uniform(-0.34, 0.34);
            let nx = cur_x + cur_a.cos() * seg_len;
            let ny = cur_y + cur_a.sin() * seg_len;
            let frac = s as f32 / steps as f32;
            let w_now = (width * (1.0 - 0.55 * frac)).max(1.0);
            let val = intensity * (1.0 - 0.35 * frac);
            draw_line_buf(sharp, size, cur_x, cur_y, nx, ny, w_now, val);
            draw_line_buf(glow, size, cur_x, cur_y, nx, ny, w_now + 3.0, val * 0.65);

            if depth > 0 && s > 1 && rng.next_f32() < 0.38 {
                let fork_dir = if rng.next_f32() < 0.5 { 1.0 } else { -1.0 };
                let a2 = cur_a + fork_dir * rng.uniform(0.32, 0.72);
                let l2 = length * rng.uniform(0.35, 0.62);
                draw_branch(
                    sharp,
                    glow,
                    size,
                    rng,
                    nx,
                    ny,
                    a2,
                    l2,
                    (width * 0.62).max(1.0),
                    depth - 1,
                    val * 0.85,
                );
            }
            cur_x = nx;
            cur_y = ny;
        }
    }

    for i in 0..30 {
        let base_a = (i as f32 / 30.0) * 2.0 * PI + rng.uniform(-0.08, 0.08);
        let sx = cx + base_a.cos() * max_r;
        let sy = cy + base_a.sin() * max_r;
        let inward_a = base_a + PI + rng.uniform(-0.28, 0.28);
        let len = rng.uniform(size as f32 * 0.24, size as f32 * 0.38);
        let w = rng.uniform(2.2, 3.6);
        let inten = rng.uniform(185.0 / 255.0, 1.0);
        draw_branch(&mut sharp, &mut glow, size, &mut rng, sx, sy, inward_a, len, w, 2, inten);
    }

    let sharp_b = box_blur(&sharp, size, 1);
    let glow_b = box_blur(&box_blur(&glow, size, 3), size, 3);
    let mut out = vec![0.0f32; size * size];
    for i in 0..out.len() {
        out[i] = clamp_f32(sharp_b[i] * 0.85 + glow_b[i] * 0.45, 0.0, 1.0);
    }
    out
}

fn build_iris_texture(size: usize, perm: &[u8; 256], vals: &[f32; 256]) -> Vec<[u8; 3]> {
    let mut out = vec![[0u8; 3]; size * size];
    let inv = 2.0 / (size as f32 - 1.0);
    for y in 0..size {
        let gy = -1.0 + y as f32 * inv;
        for x in 0..size {
            let gx = -1.0 + x as f32 * inv;
            let r = gx.hypot(gy) + 1e-6;
            let ang = gy.atan2(gx);
            let ca = ang.cos();
            let sa = ang.sin();

            let fib1 = fbm2d(perm, vals, ca * 8.5 + gx * 1.4, sa * 8.5 + gy * 1.4, 3);
            let fib2 = vnoise2d(perm, vals, ca * 24.0 + r * 2.5, sa * 24.0 + r * 2.5);
            let crypts = fbm2d(perm, vals, ca * 5.2 + gx * 2.8 + 7.1, sa * 5.2 + gy * 2.8 - 3.4, 3);

            let fibers = clamp_f32(0.55 + 0.35 * fib1 + 0.22 * fib2, 0.0, 1.0);
            let crypt_dark = if crypts < -0.22 { 0.42 } else { 1.0 };

            let collar_r = 0.54 + 0.07 * fib1;
            let collar_band = (-((r - collar_r) / 0.13).powi(2)).exp();
            let inner_gold = clamp_f32(1.0 - (r - 0.30) / 0.34, 0.0, 1.0);
            let gold_mix = clamp_f32(collar_band * 0.85 + inner_gold * 0.65, 0.0, 1.0);
            let limbal = clamp_f32(1.0 - ((r - 0.84) / 0.16).max(0.0).powf(1.6), 0.08, 1.0);

            let em = [0.05 + 0.14 * fibers, 0.34 + 0.48 * fibers, 0.22 + 0.28 * fibers];
            let am = [0.78 + 0.22 * fibers, 0.62 + 0.34 * fibers, 0.08 + 0.18 * fibers];

            let mut r_c = em[0] * (1.0 - gold_mix) + am[0] * gold_mix + collar_band * fibers * 0.25 * 1.0;
            let mut g_c = em[1] * (1.0 - gold_mix) + am[1] * gold_mix + collar_band * fibers * 0.25 * 0.92;
            let mut b_c = em[2] * (1.0 - gold_mix) + am[2] * gold_mix + collar_band * fibers * 0.25 * 0.45;
            let mul = crypt_dark * limbal;
            r_c *= mul;
            g_c *= mul;
            b_c *= mul;

            out[y * size + x] = [
                (clamp_f32(r_c, 0.0, 1.0) * 255.0) as u8,
                (clamp_f32(g_c, 0.0, 1.0) * 255.0) as u8,
                (clamp_f32(b_c, 0.0, 1.0) * 255.0) as u8,
            ];
        }
    }
    out
}

/// Renders crisp monospace ASCII glyphs using Win32 GDI Consolas Bold (matches 7pt Tk Consolas).
fn build_gdi_glyph_atlas() -> (usize, usize, Vec<u8>) {
    unsafe {
        let hdc = CreateCompatibleDC(std::ptr::null_mut());
        let face: Vec<u16> = "Consolas\0".encode_utf16().collect();
        let hfont = CreateFontW(
            -11, // crisp 7-8pt monospace cell
            0,
            0,
            0,
            FW_BOLD as i32,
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
        let old_font = SelectObject(hdc, hfont);

        let mut tm: TEXTMETRICW = std::mem::zeroed();
        GetTextMetricsW(hdc, &mut tm);
        let cw = (tm.tmAveCharWidth.max(5) as usize).min(12);
        let ch = (tm.tmHeight.max(9) as usize).min(18);

        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: cw as i32,
                biHeight: -(ch as i32), // top-down DIB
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

        let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
        let hbmp = CreateDIBSection(hdc, &bmi, DIB_RGB_COLORS, &mut bits, std::ptr::null_mut(), 0);
        let old_bmp = SelectObject(hdc, hbmp);
        SetBkColor(hdc, 0x0000_0000);
        SetTextColor(hdc, 0x00FF_FFFF);

        let total_chars = N_RAMP + 1;
        let mut atlas = vec![0u8; total_chars * ch * cw];
        let mut all_chars = Vec::with_capacity(total_chars);
        all_chars.extend_from_slice(RAMP_CHARS);
        all_chars.push(b'*');

        let pixels = std::slice::from_raw_parts_mut(bits as *mut u32, cw * ch);
        for (idx, &byte_ch) in all_chars.iter().enumerate() {
            pixels.fill(0);
            let mut wch = [byte_ch as u16];
            let mut rc = RECT {
                left: 0,
                top: 0,
                right: cw as i32,
                bottom: ch as i32,
            };
            // DT_CENTER (1) | DT_VCENTER (4) | DT_SINGLELINE (32)
            DrawTextW(hdc, wch.as_mut_ptr(), 1, &mut rc, 0x0025);
            let base = idx * ch * cw;
            for p_i in 0..(cw * ch) {
                let px = pixels[p_i];
                let r = (px >> 16) & 0xFF;
                let g = (px >> 8) & 0xFF;
                let b = px & 0xFF;
                atlas[base + p_i] = if (r + g + b) >= 240 { 1 } else { 0 };
            }
        }

        SelectObject(hdc, old_bmp);
        SelectObject(hdc, old_font);
        DeleteObject(hbmp);
        DeleteObject(hfont);
        DeleteDC(hdc);
        (cw, ch, atlas)
    }
}

/// Generates a crisp BGRA (premultiplied-ready) icon image of the emerald-gold RE eye.
pub fn generate_eye_icon_bgra(assets: &SharedAssets, size: usize) -> Vec<u8> {
    let mut out = vec![0u8; size * size * 4];
    let inv = 2.0 / (size as f32 - 1.0);
    for y in 0..size {
        let gy = -1.0 + y as f32 * inv;
        for x in 0..size {
            let gx = -1.0 + x as f32 * inv;
            let r = gx.hypot(gy);
            if r > 0.96 {
                continue;
            }
            let mut rgb = [34u8, 16, 18];
            if r >= 0.84 {
                rgb = [68, 72, 78];
            }
            let x_cl = clamp_f32(gx / 0.82, -1.0, 1.0);
            let arch = (1.0 - x_cl * x_cl).max(0.0).powf(0.62);
            let in_eye = gx.abs() < 0.82 && gy.abs() < 0.56 * arch;
            if in_eye {
                let s_lum = clamp_f32(0.92 - 0.55 * (r / 0.82).powi(2), 0.15, 0.98);
                rgb = assets.sclera_lut[(s_lum * 255.0) as usize];

                let iris_r = 0.44;
                if r < iris_r {
                    let iu = ((gx / iris_r * 0.5 + 0.5) * IRIS_TEX_N as f32)
                        .clamp(0.0, (IRIS_TEX_N - 1) as f32) as usize;
                    let iv = ((gy / iris_r * 0.5 + 0.5) * IRIS_TEX_N as f32)
                        .clamp(0.0, (IRIS_TEX_N - 1) as f32) as usize;
                    rgb = assets.iris_tex[iv * IRIS_TEX_N + iu];
                }
                if r < 0.17 {
                    rgb = [6, 3, 3];
                }
                if (gx + 0.12).hypot(gy + 0.13) < 0.085 || (gx - 0.15).hypot(gy - 0.11) < 0.042 {
                    rgb = [245, 252, 248];
                }
            }
            let i = (y * size + x) * 4;
            out[i] = rgb[2];     // B
            out[i + 1] = rgb[1]; // G
            out[i + 2] = rgb[0]; // R
            out[i + 3] = 255;    // A
        }
    }
    out
}

pub struct EyeRenderer {
    assets: Arc<SharedAssets>,
    pub req_w: usize,
    pub req_h: usize,
    pub w: usize,
    pub h: usize,
    pub off_x: i32,
    pub off_y: i32,
    pub cx: f32,
    pub cy: f32,
    eye_rx: f32,
    eye_ry: f32,
    eye_r: f32,
    iris_r: f32,
    pup_r: f32,

    pub bg_bgra: Vec<u32>,
    pub eye_x: i32,
    pub eye_y: i32,
    pub eye_w: usize,
    pub eye_h: usize,
    b_rows: usize,
    b_cols: usize,
    pub eye_bgra: Vec<u32>,

    // Pre-computed per-cell eye bounding box arrays (zero allocations per frame!)
    sub_static_rgb: Vec<[u8; 3]>,
    sub_static_ch: Vec<u8>,
    prev_rgb: Vec<[u8; 3]>,
    prev_ch: Vec<u8>,
    ex_sub: Vec<f32>,
    ey_sub: Vec<f32>,
    y_top_open: Vec<f32>,
    y_bot_open: Vec<f32>,
    y_mid: Vec<f32>,
    in_open_socket: Vec<bool>,
    in_lash_x: Vec<bool>,
    caruncle_mask: Vec<bool>,
    lid_rgb: Vec<[u8; 3]>,
    sphere_light: Vec<f32>,

    // Animation state
    rng: FastRng,
    look_x: f32,
    look_y: f32,
    last_pup_r: f32,
    blink: f32,
    blink_timer: f32,
    frame_count: u64,
    has_rendered_once: bool,
    dirty_force: bool,
}

impl EyeRenderer {
    pub fn new(assets: Arc<SharedAssets>, req_w: usize, req_h: usize, seed: u64) -> Self {
        let cw = assets.cw;
        let ch = assets.ch;
        let cols = req_w.div_ceil(cw).max(44);
        let rows = req_h.div_ceil(ch).max(22);
        let w = cols * cw;
        let h = rows * ch;
        let off_x = (req_w as i32 - w as i32) / 2;
        let off_y = (req_h as i32 - h as i32) / 2;

        let cx_local = w as f32 * 0.50;
        let cy_local = h as f32 * 0.50;

        let base_r = (w as f32 * 0.26).min(h as f32 * 0.38);
        let eye_rx = base_r * 1.06;
        let eye_ry = base_r * 0.86;
        let eye_r = base_r * 1.02;
        let iris_r = base_r * 0.45;
        let pup_r = iris_r * 0.36;

        let total_cells = rows * cols;
        let mut z_skin = vec![0.0f32; total_cells];
        let mut concentric_folds_v = vec![0.0f32; total_cells];
        let mut upper_crease_v = vec![0.0f32; total_cells];
        let mut skin_veins_v = vec![0.0f32; total_cells];
        let mut nx_v = vec![0.0f32; total_cells];
        let mut ny_v = vec![0.0f32; total_cells];

        for r in 0..rows {
            let sy = (r as f32 + 0.5) * ch as f32;
            let ny = (sy - cy_local) / eye_ry;
            for c in 0..cols {
                let sx = (c as f32 + 0.5) * cw as f32;
                let nx = (sx - cx_local) / eye_rx;
                let idx = r * cols + c;
                nx_v[idx] = nx;
                ny_v[idx] = ny;

                let ang = ny.atan2(nx);
                let warp1 = assets.fbm2d(nx * 2.0 + 3.2, ny * 2.0 - 1.7, 3);
                let warp2 = assets.fbm2d(nx * 4.4 - 5.1, ny * 4.4 + 2.9, 3);
                let pores = assets.fbm2d(nx * 13.5 + 1.3, ny * 13.5 + 6.7, 2);

                let d_orb = (nx * 0.96).hypot(ny * 1.04) - 0.82 + 0.14 * warp1;
                let fold_wave = (d_orb.max(0.0) * 14.0 + warp2 * 2.2).sin();
                let concentric_folds = fold_wave.abs().powf(0.72);
                let upper_crease = if ny < 0.0 {
                    (-((d_orb - 0.16) / 0.055).powi(2)).exp()
                } else {
                    0.0
                };
                let lower_bag = if ny > 0.0 {
                    (-((d_orb - 0.24) / 0.08).powi(2)).exp()
                } else {
                    0.0
                };

                let corner_weight =
                    clamp_f32((nx.abs() - 0.58) / 0.55, 0.0, 1.0) * (-(ny * ny) / 0.65).exp();
                let crows_feet =
                    (ang * 13.0 + d_orb * 5.0 + warp2 * 1.8).sin().abs().powf(0.65) * corner_weight;

                let vein_field = assets.fbm2d(nx * 3.6 + warp1 * 1.5 + 9.4, ny * 3.6 - warp2 * 1.2 - 4.1, 3);
                let skin_veins = clamp_f32(1.0 - vein_field.abs() * 9.0, 0.0, 1.0).powf(1.8);

                concentric_folds_v[idx] = concentric_folds;
                upper_crease_v[idx] = upper_crease;
                skin_veins_v[idx] = skin_veins;
                z_skin[idx] = 0.52 * concentric_folds - 0.36 * upper_crease + 0.24 * lower_bag
                    - 0.28 * (1.0 - crows_feet) * corner_weight
                    + 0.24 * skin_veins
                    + 0.12 * pores;
            }
        }

        // Compute static flesh RGB using surface normals
        let mut static_rgb = vec![[0u8; 3]; total_cells];
        for r in 0..rows {
            let r_up = r.saturating_sub(1);
            let r_dn = (r + 1).min(rows - 1);
            let dy_div = if r == 0 || r == rows - 1 { 1.0 } else { 2.0 };
            for c in 0..cols {
                let c_lt = c.saturating_sub(1);
                let c_rt = (c + 1).min(cols - 1);
                let dx_div = if c == 0 || c == cols - 1 { 1.0 } else { 2.0 };
                let idx = r * cols + c;

                let gx = (z_skin[r * cols + c_rt] - z_skin[r * cols + c_lt]) / dx_div;
                let gy = (z_skin[r_dn * cols + c] - z_skin[r_up * cols + c]) / dy_div;
                let mut n_x = -gx * 4.6;
                let mut n_y = -gy * 4.6;
                let mut n_z = 1.0f32;
                let inv_l = 1.0 / (n_x * n_x + n_y * n_y + n_z * n_z).sqrt();
                n_x *= inv_l;
                n_y *= inv_l;
                n_z *= inv_l;

                let diff = clamp_f32(n_x * (-0.25) + n_y * (-0.58) + n_z * 0.77, 0.0, 1.0);
                let spec = clamp_f32(n_x * (-0.14) + n_y * (-0.32) + n_z * 0.94, 0.0, 1.0).powi(16);

                let crevice_ao = clamp_f32(0.35 + 0.65 * concentric_folds_v[idx], 0.20, 1.0)
                    * (1.0 - 0.52 * upper_crease_v[idx]);
                let vig = clamp_f32(
                    1.14 - 0.20 * (nx_v[idx] * 0.55).hypot(ny_v[idx] * 0.62),
                    0.32,
                    1.0,
                );
                let skin_lum = clamp_f32(
                    clamp_f32((0.12 + 0.68 * diff) * crevice_ao * vig + 0.42 * spec, 0.0, 1.0)
                        - 0.16 * skin_veins_v[idx],
                    0.0,
                    1.0,
                );
                static_rgb[idx] = assets.flesh_lut[(skin_lum * 255.0) as usize];
            }
        }

        // 2. Detailed 3D Corroded Steel Bulkhead Frame with Rivets, Rust & Blood Drips
        let border_x = (w.min(h) as f32 * 0.068).max(28.0);
        let border_y = (w.min(h) as f32 * 0.068).max(26.0);
        let riv_r = border_x.min(border_y).mul_add(0.34, 0.0).max(8.0);
        let n_x_riv = ((w as f32 / (border_x * 3.8).max(135.0)).round() as usize).max(4);
        let n_y_riv = ((h as f32 / (border_y * 3.8).max(135.0)).round() as usize).max(3);

        let mut rivets = Vec::with_capacity(n_x_riv * 2 + n_y_riv * 2);
        for i in 0..n_x_riv {
            let t = i as f32 / (n_x_riv - 1) as f32;
            let rx = border_x * 0.52 + t * (w as f32 - border_x * 1.04);
            rivets.push((rx, border_y * 0.52));
            rivets.push((rx, h as f32 - border_y * 0.52));
        }
        for i in 1..(n_y_riv.saturating_sub(1)) {
            let t = i as f32 / (n_y_riv - 1) as f32;
            let ry = border_y * 0.52 + t * (h as f32 - border_y * 1.04);
            rivets.push((border_x * 0.52, ry));
            rivets.push((w as f32 - border_x * 0.52, ry));
        }

        let mut z_metal = vec![0.0f32; total_cells];
        let mut is_frame = vec![false; total_cells];
        let mut f_edge_v = vec![0.0f32; total_cells];
        let mut pit1_v = vec![0.0f32; total_cells];
        let mut pit2_v = vec![0.0f32; total_cells];
        let mut rivet_dome_v = vec![0.0f32; total_cells];
        let mut rivet_collar_v = vec![0.0f32; total_cells];
        let mut rivet_rust_v = vec![0.0f32; total_cells];
        let mut corner_seam_v = vec![0.0f32; total_cells];
        let mut inner_groove_v = vec![0.0f32; total_cells];

        for r in 0..rows {
            let sy = (r as f32 + 0.5) * ch as f32;
            let dy_min = sy.min(h as f32 - sy);
            let fy = dy_min / border_y;
            for c in 0..cols {
                let sx = (c as f32 + 0.5) * cw as f32;
                let dx_min = sx.min(w as f32 - sx);
                let fx = dx_min / border_x;
                let idx = r * cols + c;

                if fx <= 1.0 || fy <= 1.0 {
                    is_frame[idx] = true;
                    let f_edge = fx.min(fy);
                    f_edge_v[idx] = f_edge;

                    let bevel_outer = clamp_f32(f_edge / 0.16, 0.0, 1.0);
                    let bevel_inner = clamp_f32((1.0 - f_edge) / 0.14, 0.0, 1.0);
                    let plate_z = bevel_outer.min(bevel_inner) * 0.55;
                    let inner_groove = (-((f_edge - 0.86) / 0.045).powi(2)).exp() * 0.25;
                    let corner_seam = if fx < 1.05 && fy < 1.05 {
                        (-((fx - fy).abs() / 0.055).powi(2)).exp() * 0.35
                    } else {
                        0.0
                    };

                    let pit1 = assets.fbm2d(sx * 0.032 + 4.1, sy * 0.032 - 2.7, 4);
                    let pit2 = assets.fbm2d(sx * 0.095 - 6.3, sy * 0.095 + 1.9, 3);
                    let brush = if fy <= fx {
                        assets.vnoise2d(sx * 0.015, sy * 0.28)
                    } else {
                        assets.vnoise2d(sx * 0.28, sy * 0.015)
                    } * 0.08;

                    let mut r_dome = 0.0f32;
                    let mut r_collar = 0.0f32;
                    let mut r_rust = 0.0f32;
                    for &(rx, ry) in &rivets {
                        if (sx - rx).abs() > riv_r * 4.0 || (sy - ry).abs() > riv_r * 6.0 {
                            continue;
                        }
                        let d_r = (sx - rx).hypot(sy - ry);
                        if d_r < riv_r {
                            let dh = (1.0 - (d_r / riv_r).powi(2)).max(0.0).sqrt();
                            if dh > r_dome {
                                r_dome = dh;
                            }
                        }
                        let col_h = (-((d_r - riv_r * 1.15) / (riv_r * 0.22)).powi(2)).exp();
                        if col_h > r_collar {
                            r_collar = col_h;
                        }
                        let drip_d = ((sx - rx) * 1.6)
                            .hypot((sy - ry).max(0.0) * 0.42 + (ry - sy).max(0.0) * 1.6);
                        let rh = (-(drip_d / (riv_r * 1.85)).powi(2)).exp();
                        if rh > r_rust {
                            r_rust = rh;
                        }
                    }

                    pit1_v[idx] = pit1;
                    pit2_v[idx] = pit2;
                    rivet_dome_v[idx] = r_dome;
                    rivet_collar_v[idx] = r_collar;
                    rivet_rust_v[idx] = r_rust;
                    corner_seam_v[idx] = corner_seam;
                    inner_groove_v[idx] = inner_groove;
                    z_metal[idx] = plate_z - inner_groove - corner_seam + 0.16 * pit1 + 0.09 * pit2
                        + brush
                        + 0.65 * r_dome
                        - 0.24 * r_collar;
                } else {
                    // Ambient occlusion cast by frame onto flesh
                    let dist_inner = (sx - border_x)
                        .min((w as f32 - border_x) - sx)
                        .min((sy - border_y).min((h as f32 - border_y) - sy));
                    let f_sh = clamp_f32(dist_inner / (border_x * 1.35), 0.12, 1.0);
                    let c0 = static_rgb[idx];
                    static_rgb[idx] = [
                        (c0[0] as f32 * f_sh) as u8,
                        (c0[1] as f32 * f_sh) as u8,
                        (c0[2] as f32 * f_sh) as u8,
                    ];
                }
            }
        }

        for r in 0..rows {
            let sy = (r as f32 + 0.5) * ch as f32;
            let r_up = r.saturating_sub(1);
            let r_dn = (r + 1).min(rows - 1);
            let dy_div = if r == 0 || r == rows - 1 { 1.0 } else { 2.0 };
            for c in 0..cols {
                let idx = r * cols + c;
                if !is_frame[idx] {
                    continue;
                }
                let sx = (c as f32 + 0.5) * cw as f32;
                let c_lt = c.saturating_sub(1);
                let c_rt = (c + 1).min(cols - 1);
                let dx_div = if c == 0 || c == cols - 1 { 1.0 } else { 2.0 };

                let gx = (z_metal[r * cols + c_rt] - z_metal[r * cols + c_lt]) / dx_div;
                let gy = (z_metal[r_dn * cols + c] - z_metal[r_up * cols + c]) / dy_div;
                let mut nx_m = -gx * 3.8;
                let mut ny_m = -gy * 3.8;
                let mut nz_m = 1.0f32;
                let inv_l = 1.0 / (nx_m * nx_m + ny_m * ny_m + nz_m * nz_m).sqrt();
                nx_m *= inv_l;
                ny_m *= inv_l;
                nz_m *= inv_l;

                let f_edge = f_edge_v[idx];
                let diff = clamp_f32(nx_m * (-0.38) + ny_m * (-0.54) + nz_m * 0.75, 0.0, 1.0);
                let spec = clamp_f32(nx_m * (-0.25) + ny_m * (-0.36) + nz_m * 0.90, 0.0, 1.0).powi(18);
                let inner_glint = (-((f_edge - 0.94) / 0.04).powi(2)).exp() * (0.35 + 0.65 * diff);

                let pit1 = pit1_v[idx];
                let pit2 = pit2_v[idx];
                let rust_mask = clamp_f32((pit1 * 0.75 + pit2 * 0.55 + 0.35 * rivet_rust_v[idx] - 0.02) * 1.85, 0.0, 1.0);
                let verdigris = clamp_f32((-pit1 - 0.12) * 2.1, 0.0, 1.0) * 0.45;

                let drip_wave = assets.fbm2d(sx * 0.055 + 8.2, sy * 0.012 - 1.4, 3);
                let blood_noise = assets.fbm2d(sx * 0.022 - 3.5, sy * 0.022 + 5.1, 3);
                let blood_mask = clamp_f32((blood_noise + 0.35 * drip_wave - 0.18) * 2.6, 0.0, 1.0)
                    * clamp_f32(0.55 + 0.45 * (-((f_edge - 0.78) / 0.35).powi(2)).exp(), 0.0, 1.0);

                let steel = [0.24 + 0.34 * diff, 0.25 + 0.35 * diff, 0.27 + 0.37 * diff];
                let rust = [0.46 + 0.44 * diff, 0.17 + 0.20 * diff, 0.06 + 0.08 * diff];

                let mut col_r = steel[0] * (1.0 - rust_mask) + rust[0] * rust_mask - verdigris * 0.08;
                let mut col_g = steel[1] * (1.0 - rust_mask) + rust[1] * rust_mask + verdigris * 0.12;
                let mut col_b = steel[2] * (1.0 - rust_mask) + rust[2] * rust_mask + verdigris * 0.09;

                col_r = col_r * (1.0 - blood_mask * 0.78) + (0.38 + 0.22 * diff) * (blood_mask * 0.78);
                col_g = col_g * (1.0 - blood_mask * 0.88) + (0.03 + 0.03 * diff) * (blood_mask * 0.88);
                col_b = col_b * (1.0 - blood_mask * 0.88) + (0.03 + 0.03 * diff) * (blood_mask * 0.88);

                let dome_boost = if rivet_dome_v[idx] > 0.05 { 1.20 } else { 0.45 };
                let metal_spec = spec * (1.0 - 0.65 * rust_mask) * dome_boost;
                col_r += metal_spec * 0.65 + inner_glint * 0.28;
                col_g += metal_spec * 0.64 + inner_glint * 0.27;
                col_b += metal_spec * 0.68 + inner_glint * 0.30;

                let bevel_outer = clamp_f32(f_edge / 0.16, 0.0, 1.0);
                let ao = clamp_f32(
                    (0.28 + 0.72 * bevel_outer)
                        * (1.0 - 0.65 * rivet_collar_v[idx])
                        * (1.0 - 0.60 * corner_seam_v[idx])
                        * (1.0 - 0.45 * inner_groove_v[idx]),
                    0.08,
                    1.0,
                );
                static_rgb[idx] = [
                    (clamp_f32(col_r * ao, 0.0, 1.0) * 255.0) as u8,
                    (clamp_f32(col_g * ao, 0.0, 1.0) * 255.0) as u8,
                    (clamp_f32(col_b * ao, 0.0, 1.0) * 255.0) as u8,
                ];
            }
        }

        // Pre-render static ASCII background into BGRA u32 buffer (0xFFRRGGBB — fully opaque alpha!)
        let mut static_ch = vec![0u8; total_cells];
        let mut bg_bgra = vec![0xFF00_0000u32; w * h];
        for r in 0..rows {
            for c in 0..cols {
                let idx = r * cols + c;
                let rgb = static_rgb[idx];
                let lum = ((rgb[0] as u32 * 77 + rgb[1] as u32 * 128 + rgb[2] as u32 * 51) >> 8) as usize;
                let ch_idx = ((lum * (N_RAMP - 1)) / 255).min(N_RAMP - 1);
                static_ch[idx] = ch_idx as u8;
                blit_glyph(&assets.glyph_atlas, ch_idx, rgb, &mut bg_bgra, w, c * cw, r * ch, cw, ch);
            }
        }

        // 3. Compact Eye Bounding Box
        let pad_x = eye_rx * 1.04;
        let pad_y = eye_ry * 0.94;
        let c0 = (((cx_local - pad_x) / cw as f32).floor() as i32).max(0) as usize;
        let c1 = ((((cx_local + pad_x) / cw as f32).floor() as usize) + 2).min(cols);
        let r0 = (((cy_local - pad_y) / ch as f32).floor() as i32).max(0) as usize;
        let r1 = ((((cy_local + pad_y) / ch as f32).floor() as usize) + 2).min(rows);

        let b_rows = r1 - r0;
        let b_cols = c1 - c0;
        let b_total = b_rows * b_cols;
        let eye_x = off_x + (c0 * cw) as i32;
        let eye_y = off_y + (r0 * ch) as i32;
        let eye_w = b_cols * cw;
        let eye_h = b_rows * ch;

        let mut sub_static_rgb = vec![[0u8; 3]; b_total];
        let mut sub_static_ch = vec![0u8; b_total];
        let mut ex_sub = vec![0.0f32; b_total];
        let mut ey_sub = vec![0.0f32; b_total];
        let mut y_top_open = vec![0.0f32; b_total];
        let mut y_bot_open = vec![0.0f32; b_total];
        let mut y_mid = vec![0.0f32; b_total];
        let mut in_open_socket = vec![false; b_total];
        let mut in_lash_x = vec![false; b_total];
        let mut caruncle_mask = vec![false; b_total];
        let mut lid_rgb = vec![[0u8; 3]; b_total];
        let mut sphere_light = vec![0.0f32; b_total];
        let mut eye_bgra = vec![0xFF00_0000u32; eye_w * eye_h];

        for br in 0..b_rows {
            let gr = r0 + br;
            let sy = (gr as f32 + 0.5) * ch as f32;
            let ey = sy - cy_local;
            for bc in 0..b_cols {
                let gc = c0 + bc;
                let sx = (gc as f32 + 0.5) * cw as f32;
                let ex = sx - cx_local;
                let b_idx = br * b_cols + bc;
                let g_idx = gr * cols + gc;

                sub_static_rgb[b_idx] = static_rgb[g_idx];
                sub_static_ch[b_idx] = static_ch[g_idx];
                blit_glyph(
                    &assets.glyph_atlas,
                    static_ch[g_idx] as usize,
                    static_rgb[g_idx],
                    &mut eye_bgra,
                    eye_w,
                    bc * cw,
                    br * ch,
                    cw,
                    ch,
                );

                ex_sub[b_idx] = ex;
                ey_sub[b_idx] = ey;
                let nx_s = ex / eye_rx;
                let x_cl = clamp_f32(nx_s, -1.0, 1.0);
                let top_arch = (1.0 - x_cl * x_cl).max(0.0).powf(0.58);
                let bot_arch = (1.0 - x_cl * x_cl).max(0.0).powf(0.68);
                let yt = -eye_ry * (0.84 * top_arch + 0.04 * x_cl * top_arch);
                let yb = eye_ry * (0.76 * bot_arch - 0.04 * x_cl * bot_arch);
                y_top_open[b_idx] = yt;
                y_bot_open[b_idx] = yb;
                y_mid[b_idx] = (yt + yb) * 0.5 + eye_ry * 0.10;
                let in_sock = ey >= yt && ey <= yb;
                in_open_socket[b_idx] = in_sock;
                in_lash_x[b_idx] = ex.abs() < eye_rx * 0.98;

                let car_d = ((nx_s + 0.87) * 1.45).hypot((ey / eye_ry - 0.05) * 2.1);
                caruncle_mask[b_idx] = in_sock && car_d < 0.25;

                let lw_n = assets.fbm2d(ex * 0.025 + 1.1, ey * 0.045 - 2.3, 3);
                let l_cr = (ey * 0.14 + lw_n * 2.4).sin().abs().powf(0.7);
                let l_lum = clamp_f32(0.24 + 0.42 * l_cr + 0.12 * lw_n, 0.0, 1.0);
                lid_rgb[b_idx] = assets.flesh_lut[(l_lum * 255.0) as usize];

                let r_sq = (ex / eye_r).powi(2) + (ey / eye_r).powi(2);
                let nz_e = (1.0 - r_sq).max(0.0).sqrt();
                sphere_light[b_idx] = 0.36 * nz_e
                    + 0.64 * (0.90 * nz_e - (ey / eye_r) * 0.22 - (ex / eye_r) * 0.10).max(0.0);
            }
        }

        let prev_rgb = sub_static_rgb.clone();
        let prev_ch = sub_static_ch.clone();

        Self {
            assets,
            req_w,
            req_h,
            w,
            h,
            off_x,
            off_y,
            cx: off_x as f32 + cx_local,
            cy: off_y as f32 + cy_local,
            eye_rx,
            eye_ry,
            eye_r,
            iris_r,
            pup_r,
            bg_bgra,
            eye_x,
            eye_y,
            eye_w,
            eye_h,
            b_rows,
            b_cols,
            eye_bgra,
            sub_static_rgb,
            sub_static_ch,
            prev_rgb,
            prev_ch,
            ex_sub,
            ey_sub,
            y_top_open,
            y_bot_open,
            y_mid,
            in_open_socket,
            in_lash_x,
            caruncle_mask,
            lid_rgb,
            sphere_light,
            rng: FastRng::new(seed),
            look_x: 0.0,
            look_y: 0.0,
            last_pup_r: -1.0,
            blink: 0.0,
            blink_timer: 3.0,
            frame_count: 0,
            has_rendered_once: false,
            dirty_force: true,
        }
    }

    pub fn force_blink(&mut self) {
        if self.blink == 0.0 {
            self.blink = 0.01;
            self.dirty_force = true;
        }
    }

    /// Renders one frame in-place into `self.eye_bgra`. Returns `true` if any pixel changed.
    pub fn render(&mut self, dt: f32, mouse_x: f32, mouse_y: f32) -> bool {
        self.frame_count += 1;

        let tgt_dx = mouse_x - self.cx;
        let tgt_dy = mouse_y - self.cy;
        let tgt_dist = tgt_dx.hypot(tgt_dy) + 1e-6;

        let max_def_x = self.eye_rx * 0.38;
        let max_def_y = self.eye_ry * 0.34;
        let reach = (tgt_dist / (self.eye_rx * 2.2)).min(1.0);
        let mut tlx = (tgt_dx / tgt_dist) * max_def_x * reach;
        let mut tly = (tgt_dy / tgt_dist) * max_def_y * reach;

        if self.frame_count % 105 == 0 && self.rng.next_f32() < 0.40 {
            tlx += self.rng.uniform(-6.0, 6.0);
            tly += self.rng.uniform(-3.5, 3.5);
        }

        let prox = (tgt_dist / self.eye_rx).min(2.5);
        let pupil_scale = clamp_f32(0.68 + 0.25 * prox, 0.65, 1.32);
        let cur_pup_r = self.pup_r * pupil_scale;

        self.blink_timer -= dt;
        if self.blink_timer <= 0.0 && self.blink == 0.0 {
            self.blink = 0.01;
        }

        if self.has_rendered_once
            && !self.dirty_force
            && self.blink == 0.0
            && (tlx - self.look_x).abs() < 0.08
            && (tly - self.look_y).abs() < 0.08
            && (cur_pup_r - self.last_pup_r).abs() < 0.15
        {
            return false;
        }

        self.dirty_force = false;
        let lerp = (dt * 11.5).min(1.0);
        self.look_x += (tlx - self.look_x) * lerp;
        self.look_y += (tly - self.look_y) * lerp;
        self.last_pup_r = cur_pup_r;

        if self.blink > 0.0 {
            self.blink += dt * 8.2;
            if self.blink >= PI {
                self.blink = 0.0;
                self.blink_timer = self.rng.uniform(2.4, 6.2);
            }
        }
        let blink_open = if self.blink == 0.0 {
            1.0
        } else {
            (1.0 - self.blink.sin()).max(0.0)
        };

        let lx = self.look_x;
        let ly = self.look_y;
        let iris_r = self.iris_r;
        let pup_norm = cur_pup_r / iris_r;
        let inv_2r = 1.0 / (self.eye_r * 2.0);
        let inv_ir = 0.5 / iris_r;
        let inv_top_cast = 1.0 / (self.eye_ry * 0.34);
        let inv_bot_cast = 1.0 / (self.eye_ry * 0.20);
        let lash_top_t = (self.eye_ry * 0.045).max(3.0);
        let lash_bot_t = (self.eye_ry * 0.032).max(2.5);
        let cw = self.assets.cw;
        let ch = self.assets.ch;
        let eye_w = self.eye_w;

        let mut changed_any = false;

        for br in 0..self.b_rows {
            let row_off = br * self.b_cols;
            for bc in 0..self.b_cols {
                let i = row_off + bc;
                let in_sock = self.in_open_socket[i];
                let ex = self.ex_sub[i];
                let ey = self.ey_sub[i];

                let (yt_cur, yb_cur) = if blink_open >= 0.999 {
                    (self.y_top_open[i], self.y_bot_open[i])
                } else {
                    let ym = self.y_mid[i];
                    (
                        ym + (self.y_top_open[i] - ym) * blink_open,
                        ym + (self.y_bot_open[i] - ym) * blink_open,
                    )
                };

                let lash_rim = self.in_lash_x[i]
                    && ((ey - yt_cur).abs() < lash_top_t || (ey - yb_cur).abs() < lash_bot_t);

                let (rgb, ch_idx) = if !in_sock && !lash_rim {
                    (self.sub_static_rgb[i], self.sub_static_ch[i])
                } else {
                    let in_vis = ey >= yt_cur && ey <= yb_cur;
                    if in_vis {
                        let su = (((ex - lx * 0.72) * inv_2r + 0.5) * VEIN_TEX_N as f32)
                            .clamp(0.0, (VEIN_TEX_N - 1) as f32) as usize;
                        let sv = (((ey - ly * 0.72) * inv_2r + 0.5) * VEIN_TEX_N as f32)
                            .clamp(0.0, (VEIN_TEX_N - 1) as f32) as usize;
                        let veins = self.assets.vein_tex[sv * VEIN_TEX_N + su];

                        let lid_cast = clamp_f32((ey - yt_cur) * inv_top_cast, 0.24, 1.0)
                            * clamp_f32((yb_cur - ey) * inv_bot_cast, 0.45, 1.0);

                        let s_lum = clamp_f32(self.sphere_light[i] * lid_cast - veins * 0.58, 0.0, 1.0);
                        let mut c_rgb = self.assets.sclera_lut[(s_lum * 255.0) as usize];

                        if self.caruncle_mask[i] {
                            c_rgb = [150, 38, 42];
                        }

                        let idx_x = ex - lx;
                        let idx_y = ey - ly;
                        let iris_dist = idx_x.hypot(idx_y);
                        let in_iris = iris_dist < iris_r;

                        if in_iris {
                            let r_norm = iris_dist / iris_r;
                            let r_tex = if r_norm > pup_norm {
                                0.34 + (r_norm - pup_norm) / (1.0 - pup_norm).max(0.1) * 0.66
                            } else {
                                0.34
                            };
                            let scale_r = r_tex / (r_norm + 1e-6);
                            let iu = ((idx_x * scale_r * inv_ir + 0.5) * IRIS_TEX_N as f32)
                                .clamp(0.0, (IRIS_TEX_N - 1) as f32) as usize;
                            let iv = ((idx_y * scale_r * inv_ir + 0.5) * IRIS_TEX_N as f32)
                                .clamp(0.0, (IRIS_TEX_N - 1) as f32) as usize;
                            let ic = self.assets.iris_tex[iv * IRIS_TEX_N + iu];
                            c_rgb = [
                                (ic[0] as f32 * lid_cast) as u8,
                                (ic[1] as f32 * lid_cast) as u8,
                                (ic[2] as f32 * lid_cast) as u8,
                            ];
                        }

                        let in_pupil = iris_dist < cur_pup_r;
                        if in_pupil {
                            c_rgb = [4, 2, 2];
                        }

                        let g1 = (idx_x + cur_pup_r * 0.58).hypot(idx_y + cur_pup_r * 0.62);
                        let g2 = (idx_x - iris_r * 0.36).hypot(idx_y - iris_r * 0.28);
                        let is_glint = g1 < cur_pup_r * 0.44 || g2 < cur_pup_r * 0.22;
                        if is_glint {
                            c_rgb = [242, 252, 246];
                        }

                        let mut ch_i = if is_glint {
                            IDX_GLINT as u8
                        } else if in_pupil {
                            0u8
                        } else if !in_iris && veins > 0.48 {
                            IDX_VEIN as u8
                        } else {
                            let lum = (c_rgb[0] as u32 * 77 + c_rgb[1] as u32 * 128 + c_rgb[2] as u32 * 51) >> 8;
                            (((lum as usize) * (N_RAMP - 1)) / 255).min(N_RAMP - 1) as u8
                        };

                        if lash_rim {
                            c_rgb = [
                                ((c_rgb[0] as u16 * 35) / 100) as u8,
                                ((c_rgb[1] as u16 * 35) / 100) as u8,
                                ((c_rgb[2] as u16 * 35) / 100) as u8,
                            ];
                            let lum = (c_rgb[0] as u32 * 77 + c_rgb[1] as u32 * 128 + c_rgb[2] as u32 * 51) >> 8;
                            ch_i = (((lum as usize) * (N_RAMP - 1)) / 255).min(N_RAMP - 1) as u8;
                        }
                        (c_rgb, ch_i)
                    } else if in_sock {
                        let mut c_rgb = self.lid_rgb[i];
                        if lash_rim {
                            c_rgb = [
                                ((c_rgb[0] as u16 * 35) / 100) as u8,
                                ((c_rgb[1] as u16 * 35) / 100) as u8,
                                ((c_rgb[2] as u16 * 35) / 100) as u8,
                            ];
                        }
                        let lum = (c_rgb[0] as u32 * 77 + c_rgb[1] as u32 * 128 + c_rgb[2] as u32 * 51) >> 8;
                        let ch_i = (((lum as usize) * (N_RAMP - 1)) / 255).min(N_RAMP - 1) as u8;
                        (c_rgb, ch_i)
                    } else {
                        // lash_rim outside socket
                        let s = self.sub_static_rgb[i];
                        let c_rgb = [
                            ((s[0] as u16 * 35) / 100) as u8,
                            ((s[1] as u16 * 35) / 100) as u8,
                            ((s[2] as u16 * 35) / 100) as u8,
                        ];
                        let lum = (c_rgb[0] as u32 * 77 + c_rgb[1] as u32 * 128 + c_rgb[2] as u32 * 51) >> 8;
                        let ch_i = (((lum as usize) * (N_RAMP - 1)) / 255).min(N_RAMP - 1) as u8;
                        (c_rgb, ch_i)
                    }
                };

                if ch_idx != self.prev_ch[i] || rgb != self.prev_rgb[i] {
                    self.prev_ch[i] = ch_idx;
                    self.prev_rgb[i] = rgb;
                    changed_any = true;
                    blit_glyph(
                        &self.assets.glyph_atlas,
                        ch_idx as usize,
                        rgb,
                        &mut self.eye_bgra,
                        eye_w,
                        bc * cw,
                        br * ch,
                        cw,
                        ch,
                    );
                }
            }
        }

        if !self.has_rendered_once {
            self.has_rendered_once = true;
            return true;
        }
        changed_any
    }
}

#[inline]
#[allow(clippy::too_many_arguments)]
fn blit_glyph(
    atlas: &[u8],
    ch_idx: usize,
    rgb: [u8; 3],
    dst: &mut [u32],
    dst_w: usize,
    x0: usize,
    y0: usize,
    cw: usize,
    ch: usize,
) {
    let px_col = 0xFF00_0000u32 | ((rgb[0] as u32) << 16) | ((rgb[1] as u32) << 8) | (rgb[2] as u32);
    let g_base = ch_idx * ch * cw;
    for gy in 0..ch {
        let dst_row = (y0 + gy) * dst_w + x0;
        let g_row = g_base + gy * cw;
        for gx in 0..cw {
            dst[dst_row + gx] = if atlas[g_row + gx] != 0 { px_col } else { 0xFF00_0000u32 };
        }
    }
}
