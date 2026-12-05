use crate::settings::ThemeMode;
use std::ffi::c_void;
use std::ptr;
use std::sync::atomic::{AtomicIsize, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};
use windows_sys::Win32::Foundation::{
    GetLastError, COLORREF, ERROR_CLASS_ALREADY_EXISTS, HWND, LPARAM, LRESULT, POINT, RECT, SIZE,
    WPARAM,
};
use windows_sys::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, CreateFontW, DeleteDC, DeleteObject, DrawTextW, GdiFlush,
    GetMonitorInfoW, MonitorFromPoint, SelectObject, SetBkMode, SetTextColor, AC_SRC_ALPHA,
    AC_SRC_OVER, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, BLENDFUNCTION, CLEARTYPE_QUALITY,
    CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET, DEFAULT_PITCH, DIB_RGB_COLORS, DT_END_ELLIPSIS, DT_LEFT,
    DT_NOPREFIX, DT_RIGHT, DT_SINGLELINE, DT_VCENTER, FF_DONTCARE, FW_NORMAL, FW_SEMIBOLD,
    HBITMAP, HDC, HFONT, MONITORINFO, MONITOR_DEFAULTTONEAREST, OUT_DEFAULT_PRECIS, TRANSPARENT,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
use windows_sys::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, SetFocus, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT, VK_DOWN, VK_ESCAPE,
    VK_LBUTTON, VK_RBUTTON, VK_RETURN, VK_SPACE, VK_UP,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetCursorPos, GetMessageW,
    GetWindowLongPtrW, KillTimer, LoadCursorW, PostMessageW, PostQuitMessage, RegisterClassExW,
    SetForegroundWindow, SetTimer, SetWindowLongPtrW, SetWindowPos, ShowWindow,
    SystemParametersInfoW, TranslateMessage, UpdateLayeredWindow, CS_HREDRAW, CS_VREDRAW,
    GWLP_USERDATA, IDC_ARROW, MSG, SPI_GETCLIENTAREAANIMATION, SWP_NOACTIVATE, SWP_NOZORDER,
    SW_SHOW, ULW_ALPHA, WA_INACTIVE, WM_ACTIVATE, WM_APP, WM_CLOSE, WM_CREATE, WM_DESTROY,
    WM_KEYDOWN, WM_KILLFOCUS, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE,
    WM_NCCREATE, WM_SETTINGCHANGE, WM_TIMER, WNDCLASSEXW, WS_EX_LAYERED, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_POPUP,
};

const WM_MOUSELEAVE: u32 = 0x02A3;
const WM_TRAY_REFRESH: u32 = WM_APP + 1;
const TIMER_OUTSIDE_CLICK: usize = 1;
const TIMER_FADE: usize = 2;
const BLUR_DEBOUNCE_MS: u64 = 250;

static OPEN_MENU_HWND: AtomicIsize = AtomicIsize::new(0);
static LAST_CLOSE_MS: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RectPx {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MenuAction {
    SwapProfile(String),
    CaptureCurrent,
    OpenManager,
    OpenSettings,
    Quit,
}

#[derive(Debug, Clone)]
pub enum MenuRow {
    Header {
        title: String,
        status_text: String,
        running: bool,
    },
    Profile {
        id: String,
        label: String,
        hint: String,
        color_rgb: u32,
        active: bool,
        pinned: bool,
    },
    DisabledHint(String),
    Divider,
    Action {
        label: String,
        action: MenuAction,
        danger: bool,
    },
}

#[derive(Debug, Clone)]
pub struct MenuSnapshot {
    pub theme: ThemeMode,
    pub rows: Vec<MenuRow>,
}

#[derive(Debug, Clone, Copy)]
#[allow(dead_code)]
struct Palette {
    surface_solid: u32,
    surface_hover: u32,
    line: u32,
    line_strong: u32,
    text: u32,
    text_2: u32,
    text_3: u32,
    accent: u32,
    ok: u32,
    warn: u32,
    danger: u32,
    danger_hover: u32,
}

const DARK_PALETTE: Palette = Palette {
    surface_solid: 0x16181D,
    surface_hover: 0x272B34,
    line: 0x282B31,
    line_strong: 0x3B3E44,
    text: 0xF3F5F8,
    text_2: 0xB4BCC8,
    text_3: 0x7D8594,
    accent: 0x4F8CFF,
    ok: 0x34C759,
    warn: 0xFF9F0A,
    danger: 0xFF453A,
    danger_hover: 0x361E21,
};

const LIGHT_PALETTE: Palette = Palette {
    surface_solid: 0xF6F7F9,
    surface_hover: 0xECEFF4,
    line: 0xE4E6EA,
    line_strong: 0xCFD4DC,
    text: 0x111827,
    text_2: 0x4B5563,
    text_3: 0x6B7280,
    accent: 0x2563EB,
    ok: 0x16A34A,
    warn: 0xD97706,
    danger: 0xDC2626,
    danger_hover: 0xF5E1E3,
};

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn to_wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Parses `#RRGGBB` into `0x00RRGGBB`, falling back to `0x4F8CFF`.
pub fn parse_hex_rgb(hex: &str) -> u32 {
    let clean = hex.trim().trim_start_matches('#');
    if clean.len() == 6 {
        if let Ok(v) = u32::from_str_radix(clean, 16) {
            return v;
        }
    }
    0x4F8CFF
}

fn rgb_to_colorref(rgb: u32) -> COLORREF {
    let r = (rgb >> 16) & 0xFF;
    let g = (rgb >> 8) & 0xFF;
    let b = rgb & 0xFF;
    r | (g << 8) | (b << 16)
}

/// Resolves whether Light theme is active, reading Windows registry when `ThemeMode::System`.
pub fn resolve_is_light(theme: ThemeMode) -> bool {
    match theme {
        ThemeMode::Light => true,
        ThemeMode::Dark => false,
        ThemeMode::System => {
            let subkey = to_wide_null(
                "Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize",
            );
            let value_name = to_wide_null("AppsUseLightTheme");
            let mut data: u32 = 0;
            let mut size: u32 = std::mem::size_of::<u32>() as u32;
            let status = unsafe {
                RegGetValueW(
                    HKEY_CURRENT_USER,
                    subkey.as_ptr(),
                    value_name.as_ptr(),
                    RRF_RT_REG_DWORD,
                    ptr::null_mut(),
                    (&mut data as *mut u32).cast(),
                    &mut size,
                )
            };
            status == 0 && data == 1
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TaskbarEdge {
    Bottom,
    Top,
    Left,
    Right,
}

/// Computes the top-left origin for the tray menu so it grows away from the taskbar,
/// maintains a DPI-scaled `4–8 px` gap from `anchor_rect`, and clamps inside `rc_work`.
pub fn compute_menu_origin(
    menu_w: i32,
    menu_h: i32,
    anchor_rect: Option<RectPx>,
    cursor: (i32, i32),
    rc_monitor: RectPx,
    rc_work: RectPx,
    dpi_scale: f32,
) -> (i32, i32) {
    let gap = (6.0 * dpi_scale).round().clamp(4.0, 16.0) as i32;

    let edge = if rc_work.bottom < rc_monitor.bottom {
        TaskbarEdge::Bottom
    } else if rc_work.top > rc_monitor.top {
        TaskbarEdge::Top
    } else if rc_work.left > rc_monitor.left {
        TaskbarEdge::Left
    } else if rc_work.right < rc_monitor.right {
        TaskbarEdge::Right
    } else {
        // Auto-hide taskbar or equal work area: pick nearest monitor edge to cursor
        let d_bottom = (rc_monitor.bottom - cursor.1).abs();
        let d_top = (cursor.1 - rc_monitor.top).abs();
        let d_left = (cursor.0 - rc_monitor.left).abs();
        let d_right = (rc_monitor.right - cursor.0).abs();
        let min_d = d_bottom.min(d_top).min(d_left).min(d_right);
        if min_d == d_bottom {
            TaskbarEdge::Bottom
        } else if min_d == d_top {
            TaskbarEdge::Top
        } else if min_d == d_left {
            TaskbarEdge::Left
        } else {
            TaskbarEdge::Right
        }
    };

    let anchor = anchor_rect.unwrap_or(RectPx {
        left: cursor.0,
        top: cursor.1,
        right: cursor.0,
        bottom: cursor.1,
    });

    let (mut x, mut y) = match edge {
        TaskbarEdge::Bottom => (anchor.right - menu_w, anchor.top - gap - menu_h),
        TaskbarEdge::Top => (anchor.right - menu_w, anchor.bottom + gap),
        TaskbarEdge::Left => (anchor.right + gap, anchor.bottom - menu_h),
        TaskbarEdge::Right => (anchor.left - gap - menu_w, anchor.bottom - menu_h),
    };

    let max_x = (rc_work.right - menu_w).max(rc_work.left);
    let max_y = (rc_work.bottom - menu_h).max(rc_work.top);
    x = x.clamp(rc_work.left, max_x);
    y = y.clamp(rc_work.top, max_y);
    (x, y)
}

fn row_is_interactive(row: &MenuRow) -> bool {
    match row {
        MenuRow::Profile { active, .. } => !active,
        MenuRow::Action { .. } => true,
        MenuRow::Header { .. } | MenuRow::DisabledHint(_) | MenuRow::Divider => false,
    }
}

/// Moves keyboard focus across interactive rows (`delta = -1` or `+1`), wrapping around.
pub fn step_focus(rows: &[MenuRow], current: Option<usize>, delta: isize) -> Option<usize> {
    let interactive: Vec<usize> = rows
        .iter()
        .enumerate()
        .filter_map(|(i, r)| row_is_interactive(r).then_some(i))
        .collect();
    if interactive.is_empty() {
        return None;
    }
    match current.and_then(|c| interactive.iter().position(|&idx| idx == c)) {
        Some(pos) => {
            let len = interactive.len() as isize;
            let next = (pos as isize + delta).rem_euclid(len) as usize;
            Some(interactive[next])
        }
        None => Some(if delta >= 0 {
            interactive[0]
        } else {
            interactive[interactive.len() - 1]
        }),
    }
}

/// Posts `WM_APP + 1` to any open tray menu so it refreshes theme and account state live.
pub fn notify_refresh() {
    let raw = OPEN_MENU_HWND.load(Ordering::SeqCst);
    if raw != 0 {
        unsafe {
            PostMessageW(raw as HWND, WM_TRAY_REFRESH, 0, 0);
        }
    }
}

struct RowLayout {
    top: i32,
    bottom: i32,
}

struct MenuState {
    anchor: Option<RectPx>,
    cursor: (i32, i32),
    provider: Arc<dyn Fn() -> MenuSnapshot + Send + Sync>,
    on_action: Option<Box<dyn FnOnce(MenuAction) + Send>>,
    snapshot: MenuSnapshot,
    layouts: Vec<RowLayout>,
    width: i32,
    height: i32,
    dpi_scale: f32,
    hovered: Option<usize>,
    pressed: Option<usize>,
    tracking_mouse: bool,
    open_ms: u64,
    alpha: u8,
    target_alpha: u8,
    chosen: Option<MenuAction>,
}

impl MenuState {
    fn scale(&self, logical: f32) -> i32 {
        (logical * self.dpi_scale).round() as i32
    }

    fn recompute_layout(&mut self) {
        self.width = self.scale(264.0);
        let pad_y = self.scale(8.0);
        let mut y = pad_y;
        self.layouts.clear();

        for row in &self.snapshot.rows {
            let h = match row {
                MenuRow::Header { .. } => self.scale(38.0),
                MenuRow::Profile { .. } => self.scale(36.0),
                MenuRow::DisabledHint(_) => self.scale(30.0),
                MenuRow::Divider => self.scale(9.0),
                MenuRow::Action { .. } => self.scale(32.0),
            };
            self.layouts.push(RowLayout {
                top: y,
                bottom: y + h,
            });
            y += h;
        }
        self.height = y + pad_y;
    }

    fn hit_test(&self, _x: i32, y: i32) -> Option<usize> {
        for (idx, layout) in self.layouts.iter().enumerate() {
            if y >= layout.top && y < layout.bottom && row_is_interactive(&self.snapshot.rows[idx])
            {
                return Some(idx);
            }
        }
        None
    }
}

fn sdf_rounded_rect(px: f32, py: f32, w: f32, h: f32, r: f32) -> f32 {
    let half_w = w * 0.5 - r;
    let half_h = h * 0.5 - r;
    let cx = (px - w * 0.5).abs() - half_w;
    let cy = (py - h * 0.5).abs() - half_h;
    let outside = (cx.max(0.0).powi(2) + cy.max(0.0).powi(2)).sqrt();
    let inside = cx.max(cy).min(0.0);
    outside + inside - r
}

fn blend_rgb(bg: u32, fg: u32, t: f32) -> u32 {
    let t = t.clamp(0.0, 1.0);
    let br = ((bg >> 16) & 0xFF) as f32;
    let bgc = ((bg >> 8) & 0xFF) as f32;
    let bb = (bg & 0xFF) as f32;
    let fr = ((fg >> 16) & 0xFF) as f32;
    let fgc = ((fg >> 8) & 0xFF) as f32;
    let fb = (fg & 0xFF) as f32;
    let r = (br + (fr - br) * t).round() as u32;
    let g = (bgc + (fgc - bgc) * t).round() as u32;
    let b = (bb + (fb - bb) * t).round() as u32;
    (r << 16) | (g << 8) | b
}

fn write_bgra(pixel: *mut u8, rgb: u32, alpha: u8) {
    let r = ((rgb >> 16) & 0xFF) as u8;
    let g = ((rgb >> 8) & 0xFF) as u8;
    let b = (rgb & 0xFF) as u8;
    unsafe {
        *pixel.add(0) = b;
        *pixel.add(1) = g;
        *pixel.add(2) = r;
        *pixel.add(3) = alpha;
    }
}

fn draw_circle_aa(
    bits: *mut u8,
    stride: usize,
    w: i32,
    h: i32,
    cx: f32,
    cy: f32,
    radius: f32,
    rgb: u32,
    bg_rgb: u32,
) {
    let min_x = ((cx - radius - 1.5).floor() as i32).max(0);
    let max_x = ((cx + radius + 1.5).ceil() as i32).min(w - 1);
    let min_y = ((cy - radius - 1.5).floor() as i32).max(0);
    let max_y = ((cy + radius + 1.5).ceil() as i32).min(h - 1);

    for py in min_y..=max_y {
        for px in min_x..=max_x {
            let dx = px as f32 + 0.5 - cx;
            let dy = py as f32 + 0.5 - cy;
            let dist = (dx * dx + dy * dy).sqrt() - radius;
            let cov = (0.5 - dist).clamp(0.0, 1.0);
            if cov > 0.0 {
                let blended = blend_rgb(bg_rgb, rgb, cov);
                let ptr = unsafe { bits.add(py as usize * stride + px as usize * 4) };
                write_bgra(ptr, blended, 255);
            }
        }
    }
}

fn create_ui_font(height_px: i32, bold: bool) -> HFONT {
    let face = to_wide_null("Segoe UI Variable Text");
    unsafe {
        CreateFontW(
            -height_px,
            0,
            0,
            0,
            if bold { FW_SEMIBOLD as i32 } else { FW_NORMAL as i32 },
            0,
            0,
            0,
            DEFAULT_CHARSET as u32,
            OUT_DEFAULT_PRECIS as u32,
            CLIP_DEFAULT_PRECIS as u32,
            CLEARTYPE_QUALITY as u32,
            (DEFAULT_PITCH | FF_DONTCARE) as u32,
            face.as_ptr(),
        )
    }
}

fn draw_text(hdc: HDC, text: &str, mut rect: RECT, color: u32, flags: u32) {
    let mut wide: Vec<u16> = text.encode_utf16().collect();
    unsafe {
        SetTextColor(hdc, rgb_to_colorref(color));
        DrawTextW(
            hdc,
            wide.as_mut_ptr(),
            wide.len() as i32,
            &mut rect,
            flags | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX | DT_END_ELLIPSIS,
        );
    }
}

unsafe fn paint_and_present(hwnd: HWND, state: &MenuState, pos: Option<(i32, i32)>) {
    let w = state.width.max(1);
    let h = state.height.max(1);
    let palette = if resolve_is_light(state.snapshot.theme) {
        LIGHT_PALETTE
    } else {
        DARK_PALETTE
    };

    let bmi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            biHeight: -h, // top-down DIB
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            biSizeImage: 0,
            biXPelsPerMeter: 0,
            biYPelsPerMeter: 0,
            biClrUsed: 0,
            biClrImportant: 0,
        },
        bmiColors: [std::mem::zeroed()],
    };

    let hdc_mem = CreateCompatibleDC(ptr::null_mut());
    if hdc_mem.is_null() {
        return;
    }

    let mut bits_ptr: *mut c_void = ptr::null_mut();
    let hbmp: HBITMAP = CreateDIBSection(hdc_mem, &bmi, DIB_RGB_COLORS, &mut bits_ptr, ptr::null_mut(), 0);
    if hbmp.is_null() || bits_ptr.is_null() {
        DeleteDC(hdc_mem);
        return;
    }

    let old_bmp = SelectObject(hdc_mem, hbmp);
    let bits = bits_ptr as *mut u8;
    let stride = (w as usize) * 4;
    let radius = 10.0 * state.dpi_scale;
    let wf = w as f32;
    let hf = h as f32;

    // 1. Solid opaque card interior + 1px anti-aliased border
    for py in 0..h {
        for px in 0..w {
            let d = sdf_rounded_rect(px as f32 + 0.5, py as f32 + 0.5, wf, hf, radius);
            let p = bits.add(py as usize * stride + px as usize * 4);
            if d <= -1.0 {
                write_bgra(p, palette.surface_solid, 255);
            } else if d < 0.5 {
                let border_t = (d + 1.0).clamp(0.0, 1.0);
                let col = blend_rgb(palette.surface_solid, palette.line_strong, border_t);
                write_bgra(p, col, 255);
            } else {
                write_bgra(p, 0, 0);
            }
        }
    }

    // 2. Row backgrounds, dividers & dots
    let pad_x = state.scale(10.0);
    let pill_inset_x = state.scale(6.0);
    let pill_r = 6.0 * state.dpi_scale;

    for (idx, (row, layout)) in state.snapshot.rows.iter().zip(&state.layouts).enumerate() {
        let is_hover = state.hovered == Some(idx);
        let is_pressed = state.pressed == Some(idx);

        let mut row_bg = palette.surface_solid;
        if is_hover || is_pressed {
            let is_danger = matches!(row, MenuRow::Action { danger: true, .. });
            let hover_col = if is_danger {
                palette.danger_hover
            } else {
                palette.surface_hover
            };
            row_bg = if is_pressed {
                blend_rgb(hover_col, palette.line_strong, 0.25)
            } else {
                hover_col
            };

            let x0 = pill_inset_x;
            let x1 = w - pill_inset_x;
            let y0 = layout.top + 1;
            let y1 = layout.bottom - 1;
            let pw = (x1 - x0) as f32;
            let ph = (y1 - y0) as f32;
            for py in y0..y1 {
                for px in x0..x1 {
                    let d = sdf_rounded_rect(
                        (px - x0) as f32 + 0.5,
                        (py - y0) as f32 + 0.5,
                        pw,
                        ph,
                        pill_r,
                    );
                    if d <= 0.0 {
                        let p = bits.add(py as usize * stride + px as usize * 4);
                        write_bgra(p, row_bg, 255);
                    }
                }
            }
        }

        match row {
            MenuRow::Divider => {
                let mid_y = (layout.top + layout.bottom) / 2;
                for px in pad_x..(w - pad_x) {
                    let p = bits.add(mid_y as usize * stride + px as usize * 4);
                    write_bgra(p, palette.line, 255);
                }
            }
            MenuRow::Header { running, .. } => {
                let dot_col = if *running { palette.ok } else { palette.text_3 };
                let cx = (w - pad_x - state.scale(5.0)) as f32;
                let cy = (layout.top + layout.bottom) as f32 * 0.5;
                draw_circle_aa(bits, stride, w, h, cx, cy, 3.5 * state.dpi_scale, dot_col, row_bg);
            }
            MenuRow::Profile {
                color_rgb, active, ..
            } => {
                let cx = (pad_x + state.scale(6.0)) as f32;
                let cy = (layout.top + layout.bottom) as f32 * 0.5;
                let dot_col = if *active { palette.accent } else { *color_rgb };
                draw_circle_aa(bits, stride, w, h, cx, cy, 4.0 * state.dpi_scale, dot_col, row_bg);
            }
            _ => {}
        }
    }

    // 3. ClearType text pass
    let font_regular = create_ui_font(state.scale(13.0), false);
    let font_bold = create_ui_font(state.scale(13.0), true);
    let font_small = create_ui_font(state.scale(11.5), false);
    let old_font = SelectObject(hdc_mem, font_regular);
    SetBkMode(hdc_mem, TRANSPARENT as i32);

    for (row, layout) in state.snapshot.rows.iter().zip(&state.layouts) {
        match row {
            MenuRow::Header {
                title,
                status_text,
                running,
            } => {
                SelectObject(hdc_mem, font_bold);
                draw_text(
                    hdc_mem,
                    title,
                    RECT {
                        left: pad_x,
                        top: layout.top,
                        right: w / 2 + state.scale(10.0),
                        bottom: layout.bottom,
                    },
                    palette.text,
                    DT_LEFT,
                );
                SelectObject(hdc_mem, font_small);
                draw_text(
                    hdc_mem,
                    status_text,
                    RECT {
                        left: w / 2 - state.scale(10.0),
                        top: layout.top,
                        right: w - pad_x - state.scale(14.0),
                        bottom: layout.bottom,
                    },
                    if *running { palette.text_2 } else { palette.text_3 },
                    DT_RIGHT,
                );
            }
            MenuRow::Profile {
                label,
                hint,
                active,
                pinned,
                ..
            } => {
                let text_x = pad_x + state.scale(18.0);
                let badge_w = state.scale(62.0);
                SelectObject(hdc_mem, if *active { font_bold } else { font_regular });
                draw_text(
                    hdc_mem,
                    label,
                    RECT {
                        left: text_x,
                        top: layout.top + state.scale(2.0),
                        right: w - pad_x - badge_w,
                        bottom: layout.top + state.scale(20.0),
                    },
                    if *active { palette.text_2 } else { palette.text },
                    DT_LEFT,
                );
                SelectObject(hdc_mem, font_small);
                draw_text(
                    hdc_mem,
                    hint,
                    RECT {
                        left: text_x,
                        top: layout.top + state.scale(17.0),
                        right: w - pad_x - badge_w,
                        bottom: layout.bottom - state.scale(2.0),
                    },
                    palette.text_3,
                    DT_LEFT,
                );
                if *active {
                    let badge = if *pinned { "★ Active" } else { "Active" };
                    draw_text(
                        hdc_mem,
                        badge,
                        RECT {
                            left: w - pad_x - badge_w,
                            top: layout.top,
                            right: w - pad_x,
                            bottom: layout.bottom,
                        },
                        palette.accent,
                        DT_RIGHT,
                    );
                } else if *pinned {
                    draw_text(
                        hdc_mem,
                        "★",
                        RECT {
                            left: w - pad_x - badge_w,
                            top: layout.top,
                            right: w - pad_x,
                            bottom: layout.bottom,
                        },
                        palette.warn,
                        DT_RIGHT,
                    );
                }
            }
            MenuRow::DisabledHint(msg) => {
                SelectObject(hdc_mem, font_small);
                draw_text(
                    hdc_mem,
                    msg,
                    RECT {
                        left: pad_x,
                        top: layout.top,
                        right: w - pad_x,
                        bottom: layout.bottom,
                    },
                    palette.text_3,
                    DT_LEFT,
                );
            }
            MenuRow::Action { label, danger, .. } => {
                SelectObject(hdc_mem, font_regular);
                draw_text(
                    hdc_mem,
                    label,
                    RECT {
                        left: pad_x + state.scale(4.0),
                        top: layout.top,
                        right: w - pad_x,
                        bottom: layout.bottom,
                    },
                    if *danger { palette.danger } else { palette.text },
                    DT_LEFT,
                );
            }
            MenuRow::Divider => {}
        }
    }

    GdiFlush();

    // 4. Restore alpha=255 on solid interior after GDI ClearType text, premultiply AA outer edge
    for py in 0..h {
        for px in 0..w {
            let d = sdf_rounded_rect(px as f32 + 0.5, py as f32 + 0.5, wf, hf, radius);
            let p = bits.add(py as usize * stride + px as usize * 4);
            if d <= 0.0 {
                *p.add(3) = 255;
            } else if d < 1.0 {
                let cov = (1.0 - d).clamp(0.0, 1.0);
                let a = (cov * 255.0).round() as u8;
                let col = palette.line_strong;
                let r = (((col >> 16) & 0xFF) as f32 * cov).round() as u8;
                let g = (((col >> 8) & 0xFF) as f32 * cov).round() as u8;
                let b = ((col & 0xFF) as f32 * cov).round() as u8;
                *p.add(0) = b;
                *p.add(1) = g;
                *p.add(2) = r;
                *p.add(3) = a;
            } else {
                *p.add(0) = 0;
                *p.add(1) = 0;
                *p.add(2) = 0;
                *p.add(3) = 0;
            }
        }
    }

    let mut dst_pt = pos.map(|(x, y)| POINT { x, y });
    let dst_ptr = dst_pt.as_mut().map_or(ptr::null(), |p| p as *const POINT);
    let size = SIZE { cx: w, cy: h };
    let src_pt = POINT { x: 0, y: 0 };
    let blend = BLENDFUNCTION {
        BlendOp: AC_SRC_OVER as u8,
        BlendFlags: 0,
        SourceConstantAlpha: state.alpha,
        AlphaFormat: AC_SRC_ALPHA as u8,
    };

    UpdateLayeredWindow(
        hwnd,
        ptr::null_mut(),
        dst_ptr,
        &size,
        hdc_mem,
        &src_pt,
        0,
        &blend,
        ULW_ALPHA,
    );

    SelectObject(hdc_mem, old_font);
    DeleteObject(font_regular);
    DeleteObject(font_bold);
    DeleteObject(font_small);
    SelectObject(hdc_mem, old_bmp);
    DeleteObject(hbmp);
    DeleteDC(hdc_mem);
}

unsafe fn monitor_metrics_at(cursor: POINT) -> (RectPx, RectPx, f32) {
    let hmon = MonitorFromPoint(cursor, MONITOR_DEFAULTTONEAREST);
    let mut mi: MONITORINFO = std::mem::zeroed();
    mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
    GetMonitorInfoW(hmon, &mut mi);

    let mut dpi_x: u32 = 96;
    let mut dpi_y: u32 = 96;
    let _ = GetDpiForMonitor(hmon, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y);
    let scale = (dpi_x as f32 / 96.0).max(1.0);

    let rc_mon = RectPx {
        left: mi.rcMonitor.left,
        top: mi.rcMonitor.top,
        right: mi.rcMonitor.right,
        bottom: mi.rcMonitor.bottom,
    };
    let rc_work = RectPx {
        left: mi.rcWork.left,
        top: mi.rcWork.top,
        right: mi.rcWork.right,
        bottom: mi.rcWork.bottom,
    };
    (rc_mon, rc_work, scale)
}

fn animations_enabled() -> bool {
    let mut enabled: i32 = 1;
    unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            (&mut enabled as *mut i32).cast(),
            0,
        );
    }
    enabled != 0
}

unsafe extern "system" fn menu_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_NCCREATE {
        let cs = &*(lparam as *const windows_sys::Win32::UI::WindowsAndMessaging::CREATESTRUCTW);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, cs.lpCreateParams as isize);
        return 1;
    }

    let state_ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut MenuState;
    if state_ptr.is_null() {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    let state = &mut *state_ptr;

    match msg {
        WM_CREATE => {
            OPEN_MENU_HWND.store(hwnd as isize, Ordering::SeqCst);
            SetTimer(hwnd, TIMER_OUTSIDE_CLICK, 40, None);
            if state.alpha < state.target_alpha {
                SetTimer(hwnd, TIMER_FADE, 16, None);
            }
            0
        }
        WM_MOUSEMOVE => {
            if !state.tracking_mouse {
                let mut tme = TRACKMOUSEEVENT {
                    cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                TrackMouseEvent(&mut tme);
                state.tracking_mouse = true;
            }
            let x = (lparam & 0xFFFF) as i16 as i32;
            let y = ((lparam >> 16) & 0xFFFF) as i16 as i32;
            let hit = state.hit_test(x, y);
            if hit != state.hovered {
                state.hovered = hit;
                paint_and_present(hwnd, state, None);
            }
            0
        }
        WM_MOUSELEAVE => {
            state.tracking_mouse = false;
            if state.hovered.is_some() || state.pressed.is_some() {
                state.hovered = None;
                state.pressed = None;
                paint_and_present(hwnd, state, None);
            }
            0
        }
        WM_LBUTTONDOWN => {
            let x = (lparam & 0xFFFF) as i16 as i32;
            let y = ((lparam >> 16) & 0xFFFF) as i16 as i32;
            state.pressed = state.hit_test(x, y);
            paint_and_present(hwnd, state, None);
            0
        }
        WM_LBUTTONUP => {
            let x = (lparam & 0xFFFF) as i16 as i32;
            let y = ((lparam >> 16) & 0xFFFF) as i16 as i32;
            let hit = state.hit_test(x, y);
            let was_pressed = state.pressed.take();
            if hit.is_some() && hit == was_pressed {
                let idx = hit.unwrap();
                state.chosen = match &state.snapshot.rows[idx] {
                    MenuRow::Profile { id, .. } => Some(MenuAction::SwapProfile(id.clone())),
                    MenuRow::Action { action, .. } => Some(action.clone()),
                    _ => None,
                };
                DestroyWindow(hwnd);
            } else {
                paint_and_present(hwnd, state, None);
            }
            0
        }
        WM_KEYDOWN => {
            let vk = wparam as u16;
            if vk == VK_ESCAPE {
                DestroyWindow(hwnd);
            } else if vk == VK_UP {
                state.hovered = step_focus(&state.snapshot.rows, state.hovered, -1);
                paint_and_present(hwnd, state, None);
            } else if vk == VK_DOWN {
                state.hovered = step_focus(&state.snapshot.rows, state.hovered, 1);
                paint_and_present(hwnd, state, None);
            } else if vk == VK_RETURN || vk == VK_SPACE {
                if let Some(idx) = state.hovered {
                    state.chosen = match &state.snapshot.rows[idx] {
                        MenuRow::Profile { id, .. } => Some(MenuAction::SwapProfile(id.clone())),
                        MenuRow::Action { action, .. } => Some(action.clone()),
                        _ => None,
                    };
                    DestroyWindow(hwnd);
                }
            }
            0
        }
        WM_ACTIVATE => {
            if (wparam & 0xFFFF) as u32 == WA_INACTIVE {
                DestroyWindow(hwnd);
            }
            0
        }
        WM_KILLFOCUS => {
            DestroyWindow(hwnd);
            0
        }
        WM_SETTINGCHANGE | WM_TRAY_REFRESH => {
            state.snapshot = (state.provider)();
            state.recompute_layout();
            state.hovered = None;
            state.pressed = None;
            let (rc_mon, rc_work, scale) =
                monitor_metrics_at(POINT { x: state.cursor.0, y: state.cursor.1 });
            state.dpi_scale = scale;
            state.recompute_layout();
            let (nx, ny) = compute_menu_origin(
                state.width,
                state.height,
                state.anchor,
                state.cursor,
                rc_mon,
                rc_work,
                state.dpi_scale,
            );
            SetWindowPos(
                hwnd,
                ptr::null_mut(),
                nx,
                ny,
                state.width,
                state.height,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
            paint_and_present(hwnd, state, Some((nx, ny)));
            0
        }
        WM_TIMER => {
            if wparam == TIMER_FADE {
                let next = state.alpha.saturating_add(48).min(state.target_alpha);
                state.alpha = next;
                paint_and_present(hwnd, state, None);
                if state.alpha >= state.target_alpha {
                    KillTimer(hwnd, TIMER_FADE);
                }
            } else if wparam == TIMER_OUTSIDE_CLICK && now_ms().saturating_sub(state.open_ms) > 180
            {
                let lbtn = (GetAsyncKeyState(VK_LBUTTON as i32) as u16 & 0x8000) != 0;
                let rbtn = (GetAsyncKeyState(VK_RBUTTON as i32) as u16 & 0x8000) != 0;
                if lbtn || rbtn {
                    let mut pt = POINT { x: 0, y: 0 };
                    GetCursorPos(&mut pt);
                    let mut wr: RECT = std::mem::zeroed();
                    windows_sys::Win32::UI::WindowsAndMessaging::GetWindowRect(hwnd, &mut wr);
                    let inside = pt.x >= wr.left
                        && pt.x < wr.right
                        && pt.y >= wr.top
                        && pt.y < wr.bottom;
                    if !inside {
                        DestroyWindow(hwnd);
                    }
                }
            }
            0
        }
        WM_DESTROY => {
            KillTimer(hwnd, TIMER_OUTSIDE_CLICK);
            KillTimer(hwnd, TIMER_FADE);
            OPEN_MENU_HWND.store(0, Ordering::SeqCst);
            LAST_CLOSE_MS.store(now_ms(), Ordering::SeqCst);
            if let (Some(action), Some(cb)) = (state.chosen.take(), state.on_action.take()) {
                cb(action);
            }
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

/// Opens the Native Win32 Layered Window tray menu at the current mouse cursor position.
pub fn show_menu_at_cursor<F>(
    provider: Arc<dyn Fn() -> MenuSnapshot + Send + Sync>,
    on_action: F,
) where
    F: FnOnce(MenuAction) + Send + 'static,
{
    show_menu(None, provider, on_action);
}

/// Opens the Native Win32 Layered Window tray menu on an on-demand worker thread.
pub fn show_menu<F>(
    anchor: Option<RectPx>,
    provider: Arc<dyn Fn() -> MenuSnapshot + Send + Sync>,
    on_action: F,
) where
    F: FnOnce(MenuAction) + Send + 'static,
{
    let existing = OPEN_MENU_HWND.load(Ordering::SeqCst);
    if existing != 0 {
        unsafe {
            PostMessageW(existing as HWND, WM_CLOSE, 0, 0);
        }
        return;
    }

    if now_ms().saturating_sub(LAST_CLOSE_MS.load(Ordering::SeqCst)) < BLUR_DEBOUNCE_MS {
        return;
    }

    let mut cursor = POINT { x: 0, y: 0 };
    unsafe {
        GetCursorPos(&mut cursor);
    }

    std::thread::spawn(move || unsafe {
        let hinstance = GetModuleHandleW(ptr::null());
        let class_name = to_wide_null("AGYQuickSwapTrayMenu");

        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(menu_wnd_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinstance,
            hIcon: ptr::null_mut(),
            hCursor: LoadCursorW(ptr::null_mut(), IDC_ARROW),
            hbrBackground: ptr::null_mut(),
            lpszMenuName: ptr::null(),
            lpszClassName: class_name.as_ptr(),
            hIconSm: ptr::null_mut(),
        };
        if RegisterClassExW(&wc) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
            return;
        }

        let (rc_mon, rc_work, dpi_scale) = monitor_metrics_at(cursor);
        let snapshot = (provider)();
        let fade_on = animations_enabled();

        let mut state = Box::new(MenuState {
            anchor,
            cursor: (cursor.x, cursor.y),
            provider,
            on_action: Some(Box::new(on_action)),
            snapshot,
            layouts: Vec::new(),
            width: 0,
            height: 0,
            dpi_scale,
            hovered: None,
            pressed: None,
            tracking_mouse: false,
            open_ms: now_ms(),
            alpha: if fade_on { 120 } else { 255 },
            target_alpha: 255,
            chosen: None,
        });
        state.recompute_layout();

        let (x, y) = compute_menu_origin(
            state.width,
            state.height,
            state.anchor,
            state.cursor,
            rc_mon,
            rc_work,
            state.dpi_scale,
        );

        let state_raw = Box::into_raw(state);
        let hwnd = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
            class_name.as_ptr(),
            ptr::null(),
            WS_POPUP,
            x,
            y,
            (*state_raw).width,
            (*state_raw).height,
            ptr::null_mut(),
            ptr::null_mut(),
            hinstance,
            state_raw.cast(),
        );

        if hwnd.is_null() {
            drop(Box::from_raw(state_raw));
            return;
        }

        // Paint frame 0 before ShowWindow so there is zero wrong-theme flash
        paint_and_present(hwnd, &*state_raw, Some((x, y)));
        ShowWindow(hwnd, SW_SHOW);
        SetForegroundWindow(hwnd);
        SetFocus(hwnd);

        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        drop(Box::from_raw(state_raw));
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mon_1080p() -> RectPx {
        RectPx {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1080,
        }
    }

    fn assert_no_overlap_with_gap(
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        anchor: RectPx,
        min_gap: i32,
    ) {
        let menu = RectPx {
            left: x,
            top: y,
            right: x + w,
            bottom: y + h,
        };
        let sep_x = menu.right + min_gap <= anchor.left || menu.left >= anchor.right + min_gap;
        let sep_y = menu.bottom + min_gap <= anchor.top || menu.top >= anchor.bottom + min_gap;
        assert!(
            sep_x || sep_y,
            "menu {menu:?} overlapped or violated gap {min_gap}px from anchor {anchor:?}"
        );
    }

    #[test]
    fn origin_all_four_taskbar_edges_with_gap_and_clamp() {
        let mon = mon_1080p();
        let (w, h) = (264, 240);

        // Bottom taskbar
        let work_b = RectPx { left: 0, top: 0, right: 1920, bottom: 1032 };
        let anchor_b = RectPx { left: 1740, top: 1036, right: 1764, bottom: 1060 };
        let (xb, yb) = compute_menu_origin(w, h, Some(anchor_b), (1750, 1050), mon, work_b, 1.0);
        assert!(xb >= work_b.left && xb + w <= work_b.right);
        assert!(yb >= work_b.top && yb + h <= work_b.bottom);
        assert_no_overlap_with_gap(xb, yb, w, h, anchor_b, 4);

        // Top taskbar
        let work_t = RectPx { left: 0, top: 48, right: 1920, bottom: 1080 };
        let anchor_t = RectPx { left: 1740, top: 12, right: 1764, bottom: 36 };
        let (xt, yt) = compute_menu_origin(w, h, Some(anchor_t), (1750, 24), mon, work_t, 1.0);
        assert!(yt >= work_t.top && yt + h <= work_t.bottom);
        assert_no_overlap_with_gap(xt, yt, w, h, anchor_t, 4);

        // Left taskbar
        let work_l = RectPx { left: 60, top: 0, right: 1920, bottom: 1080 };
        let anchor_l = RectPx { left: 18, top: 960, right: 42, bottom: 984 };
        let (xl, yl) = compute_menu_origin(w, h, Some(anchor_l), (30, 972), mon, work_l, 1.0);
        assert!(xl >= work_l.left && yl >= work_l.top && yl + h <= work_l.bottom);
        assert_no_overlap_with_gap(xl, yl, w, h, anchor_l, 4);

        // Right taskbar
        let work_r = RectPx { left: 0, top: 0, right: 1860, bottom: 1080 };
        let anchor_r = RectPx { left: 1878, top: 960, right: 1902, bottom: 984 };
        let (xr, yr) = compute_menu_origin(w, h, Some(anchor_r), (1890, 972), mon, work_r, 1.0);
        assert!(xr + w <= work_r.right && yr >= work_r.top && yr + h <= work_r.bottom);
        assert_no_overlap_with_gap(xr, yr, w, h, anchor_r, 4);
    }

    #[test]
    fn origin_high_dpi_and_negative_secondary_monitor() {
        let mon = RectPx { left: -1920, top: 0, right: 0, bottom: 1080 };
        let work = RectPx { left: -1920, top: 0, right: 0, bottom: 1010 };
        let anchor = RectPx { left: -180, top: 1020, right: -140, bottom: 1060 };

        for scale in [1.5_f32, 2.0_f32] {
            let w = (264.0 * scale).round() as i32;
            let h = (240.0 * scale).round() as i32;
            let (x, y) = compute_menu_origin(w, h, Some(anchor), (-160, 1040), mon, work, scale);
            assert!(x >= work.left && x + w <= work.right);
            assert!(y >= work.top && y + h <= work.bottom);
            assert_no_overlap_with_gap(x, y, w, h, anchor, (4.0 * scale).round() as i32);
        }
    }

    #[test]
    fn origin_autohide_and_missing_anchor_fallback() {
        let mon = mon_1080p();
        let (x, y) = compute_menu_origin(264, 240, None, (1800, 1070), mon, mon, 1.0);
        assert!(x >= mon.left && x + 264 <= mon.right);
        assert!(y >= mon.top && y + 240 <= mon.bottom);
        assert!(y + 240 <= 1070 - 4);
    }

    #[test]
    fn hex_parser_and_keyboard_focus_navigation() {
        assert_eq!(parse_hex_rgb("#34c759"), 0x34C759);
        assert_eq!(parse_hex_rgb("invalid"), 0x4F8CFF);

        let rows = vec![
            MenuRow::Header {
                title: "AGY".into(),
                status_text: "Idle".into(),
                running: false,
            },
            MenuRow::Profile {
                id: "1".into(),
                label: "Active".into(),
                hint: "a***@x.com".into(),
                color_rgb: 0x4F8CFF,
                active: true,
                pinned: true,
            },
            MenuRow::Profile {
                id: "2".into(),
                label: "Other".into(),
                hint: "b***@x.com".into(),
                color_rgb: 0x34C759,
                active: false,
                pinned: false,
            },
            MenuRow::Divider,
            MenuRow::Action {
                label: "Quit".into(),
                action: MenuAction::Quit,
                danger: true,
            },
        ];

        assert_eq!(step_focus(&rows, None, 1), Some(2));
        assert_eq!(step_focus(&rows, Some(2), 1), Some(4));
        assert_eq!(step_focus(&rows, Some(4), 1), Some(2));
        assert_eq!(step_focus(&rows, Some(2), -1), Some(4));
    }
}
