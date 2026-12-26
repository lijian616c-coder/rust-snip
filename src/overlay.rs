use std::path::PathBuf;
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    BitBlt, BeginPaint, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, COLORONCOLOR,
    CreateCompatibleBitmap, CreateCompatibleDC, CreateFontW, CreatePen, CreateSolidBrush,
    DEFAULT_CHARSET, DEFAULT_PITCH, DT_CENTER, DT_LEFT, DT_NOCLIP, DT_SINGLELINE, DT_VCENTER,
    DeleteDC, DeleteObject, DrawTextW, EndPaint, FF_SWISS, FW_MEDIUM, FW_NORMAL, FillRect,
    GetDC, GetStockObject, HBITMAP, HDC, HFONT, HGDIOBJ, InvalidateRect, LineTo, MoveToEx,
    NULL_BRUSH, OUT_DEFAULT_PRECIS, PAINTSTRUCT, PS_SOLID, Rectangle, ReleaseDC, RoundRect,
    SRCCOPY, SelectObject, SetBkMode, SetStretchBltMode, SetTextColor, StretchBlt, TRANSPARENT,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Controls::Dialogs::{
    GetSaveFileNameW, OFN_EXPLORER, OFN_NOCHANGEDIR, OFN_OVERWRITEPROMPT, OFN_PATHMUSTEXIST,
    OPENFILENAMEW,
};
use windows_sys::Win32::UI::HiDpi::GetDpiForSystem;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, ReleaseCapture, SetCapture, SetFocus, VK_CONTROL, VK_DOWN, VK_ESCAPE, VK_LEFT,
    VK_RETURN, VK_RIGHT, VK_SHIFT, VK_UP,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CS_DBLCLKS, CS_HREDRAW, CS_VREDRAW, CreateWindowExW, DefWindowProcW, DestroyWindow,
    GWLP_USERDATA, GetCursorPos, GetWindowLongPtrW, HWND_TOPMOST, IDC_ARROW, IDC_CROSS, IDC_HAND,
    IDC_SIZEALL, IDC_SIZENESW, IDC_SIZENS, IDC_SIZENWSE, IDC_SIZEWE, LoadCursorW, MB_ICONERROR,
    MB_OK, MessageBoxW, RegisterClassExW, SWP_SHOWWINDOW, SetCursor, SetForegroundWindow,
    SetWindowLongPtrW, SetWindowPos, WM_DESTROY, WM_ERASEBKGND, WM_KEYDOWN, WM_LBUTTONDBLCLK,
    WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_NCDESTROY, WM_PAINT, WM_RBUTTONUP,
    WM_SETCURSOR, WNDCLASSEXW, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP, WS_VISIBLE,
};

use crate::capture::{CaptureRect, CapturedScreen, ExportFormat, create_bitmap_from_bgra};
use crate::clipboard::{copy_image_to_clipboard, copy_text_to_clipboard};
use crate::win_util::{
    copy_to_wide_buf, default_save_dir, default_screenshot_filename, default_screenshot_stem,
    ensure_default_save_dir, from_wide_buf, next_unique_file_path, rgb, to_wide,
};

const OVERLAY_CLASS_NAME: &str = "RustSnipOverlayWindowClass";

/// Determines what happens when the user finishes dragging a selection region.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaptureMode {
    /// Immediately copy selection to clipboard upon mouse release.
    QuickCopy,
    /// Immediately save selection as PNG to the default screenshots directory upon mouse release.
    QuickSave,
    /// Keep selection open with resize handles and floating action toolbar.
    Interactive,
}

impl CaptureMode {
    fn accent_rgb(self) -> (u8, u8, u8) {
        match self {
            Self::QuickSave => (16, 185, 129), // Emerald green -> Save mode
            Self::QuickCopy | Self::Interactive => (0, 174, 255), // Sky blue -> Copy / Interactive
        }
    }

    fn badge_prefix(self) -> &'static str {
        match self {
            Self::QuickCopy => "复制 · ",
            Self::QuickSave => "保存 · ",
            Self::Interactive => "",
        }
    }
}

/// Outcome reported back to the tray host when the overlay session closes.
#[derive(Debug, Clone)]
pub enum OverlayOutcome {
    CopiedImage { width: u32, height: u32 },
    SavedFile { path: PathBuf, width: u32, height: u32 },
    CopiedColor { hex: String },
    Cancelled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ResizeHandle {
    TopLeft,
    Top,
    TopRight,
    Right,
    BottomRight,
    Bottom,
    BottomLeft,
    Left,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DragMode {
    Idle,
    Creating {
        anchor_x: i32,
        anchor_y: i32,
    },
    Moving {
        start_x: i32,
        start_y: i32,
        orig: CaptureRect,
    },
    Resizing {
        handle: ResizeHandle,
        orig: CaptureRect,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ToolbarAction {
    Copy,
    Save,
    Reselect,
    Cancel,
}

#[derive(Clone, Copy)]
struct ToolbarButton {
    action: ToolbarAction,
    label: &'static str,
    rect: RECT,
}

struct OverlayState {
    screen: CapturedScreen,
    bright_dc: HDC,
    bright_bmp: HBITMAP,
    bright_old: HGDIOBJ,
    dimmed_dc: HDC,
    dimmed_bmp: HBITMAP,
    dimmed_old: HGDIOBJ,
    back_dc: HDC,
    back_bmp: HBITMAP,
    back_old: HGDIOBJ,
    ui_font: HFONT,
    small_font: HFONT,
    ui_scale: f32,
    mode: CaptureMode,
    selection: Option<CaptureRect>,
    drag_mode: DragMode,
    cursor_x: i32,
    cursor_y: i32,
    hover_button: Option<ToolbarAction>,
    modal_open: bool,
    outcome: OverlayOutcome,
    on_close: Option<Box<dyn FnOnce(OverlayOutcome)>>,
}

impl OverlayState {
    fn screen_w(&self) -> i32 {
        self.screen.width as i32
    }

    fn screen_h(&self) -> i32 {
        self.screen.height as i32
    }

    #[inline]
    fn sc(&self, px: i32) -> i32 {
        ((px as f32) * self.ui_scale).round() as i32
    }

    fn cleanup_gdi(&mut self) {
        unsafe {
            if !self.back_dc.is_null() {
                if !self.back_old.is_null() {
                    SelectObject(self.back_dc, self.back_old);
                    self.back_old = null_mut();
                }
                if !self.back_bmp.is_null() {
                    DeleteObject(self.back_bmp);
                    self.back_bmp = null_mut();
                }
                DeleteDC(self.back_dc);
                self.back_dc = null_mut();
            }
            if !self.dimmed_dc.is_null() {
                if !self.dimmed_old.is_null() {
                    SelectObject(self.dimmed_dc, self.dimmed_old);
                    self.dimmed_old = null_mut();
                }
                if !self.dimmed_bmp.is_null() {
                    DeleteObject(self.dimmed_bmp);
                    self.dimmed_bmp = null_mut();
                }
                DeleteDC(self.dimmed_dc);
                self.dimmed_dc = null_mut();
            }
            if !self.bright_dc.is_null() {
                if !self.bright_old.is_null() {
                    SelectObject(self.bright_dc, self.bright_old);
                    self.bright_old = null_mut();
                }
                if !self.bright_bmp.is_null() {
                    DeleteObject(self.bright_bmp);
                    self.bright_bmp = null_mut();
                }
                DeleteDC(self.bright_dc);
                self.bright_dc = null_mut();
            }
            if !self.ui_font.is_null() {
                DeleteObject(self.ui_font);
                self.ui_font = null_mut();
            }
            if !self.small_font.is_null() {
                DeleteObject(self.small_font);
                self.small_font = null_mut();
            }
        }
    }

    fn handle_points(r: CaptureRect) -> [(ResizeHandle, i32, i32); 8] {
        let mid_x = (r.left + r.right) / 2;
        let mid_y = (r.top + r.bottom) / 2;
        [
            (ResizeHandle::TopLeft, r.left, r.top),
            (ResizeHandle::Top, mid_x, r.top),
            (ResizeHandle::TopRight, r.right, r.top),
            (ResizeHandle::Right, r.right, mid_y),
            (ResizeHandle::BottomRight, r.right, r.bottom),
            (ResizeHandle::Bottom, mid_x, r.bottom),
            (ResizeHandle::BottomLeft, r.left, r.bottom),
            (ResizeHandle::Left, r.left, mid_y),
        ]
    }

    fn hit_test_handle(&self, x: i32, y: i32) -> Option<ResizeHandle> {
        let r = self.selection?;
        if !r.is_valid() {
            return None;
        }
        let hit_radius = self.sc(7).max(6);
        for (handle, hx, hy) in Self::handle_points(r) {
            if (x - hx).abs() <= hit_radius && (y - hy).abs() <= hit_radius {
                return Some(handle);
            }
        }
        None
    }

    fn point_in_selection(&self, x: i32, y: i32) -> bool {
        if let Some(r) = self.selection {
            r.is_valid() && x >= r.left && x <= r.right && y >= r.top && y <= r.bottom
        } else {
            false
        }
    }

    /// Computes toolbar container and button rects when selection is finalized (not actively dragging).
    fn compute_toolbar(&self) -> Option<(RECT, [ToolbarButton; 4])> {
        if self.mode != CaptureMode::Interactive || self.drag_mode != DragMode::Idle {
            return None;
        }
        let sel = self.selection?;
        if !sel.is_valid() {
            return None;
        }

        let pad_x = self.sc(6);
        let pad_y = self.sc(5);
        let gap = self.sc(5);
        let btn_h = self.sc(28);
        let specs = [
            (ToolbarAction::Copy, "复制", self.sc(64)),
            (ToolbarAction::Save, "保存", self.sc(64)),
            (ToolbarAction::Reselect, "重选", self.sc(58)),
            (ToolbarAction::Cancel, "取消", self.sc(58)),
        ];

        let total_btn_w: i32 =
            specs.iter().map(|s| s.2).sum::<i32>() + gap * (specs.len() as i32 - 1);
        let bar_w = total_btn_w + pad_x * 2;
        let bar_h = btn_h + pad_y * 2;
        let margin = self.sc(8);

        let max_x = (self.screen_w() - bar_w - margin).max(margin);
        let bar_x = (sel.right - bar_w).clamp(margin, max_x);

        let bar_y = if sel.bottom + margin + bar_h + margin <= self.screen_h() {
            sel.bottom + margin
        } else if sel.top - margin - bar_h >= margin {
            sel.top - margin - bar_h
        } else {
            (sel.bottom - bar_h - margin)
                .clamp(margin, (self.screen_h() - bar_h - margin).max(margin))
        };

        let container = RECT {
            left: bar_x,
            top: bar_y,
            right: bar_x + bar_w,
            bottom: bar_y + bar_h,
        };

        let mut cursor_x = bar_x + pad_x;
        let btn_top = bar_y + pad_y;
        let buttons = specs.map(|(action, label, w)| {
            let rect = RECT {
                left: cursor_x,
                top: btn_top,
                right: cursor_x + w,
                bottom: btn_top + btn_h,
            };
            cursor_x += w + gap;
            ToolbarButton {
                action,
                label,
                rect,
            }
        });

        Some((container, buttons))
    }

    fn hit_test_toolbar(&self, x: i32, y: i32) -> Option<ToolbarAction> {
        let (_, buttons) = self.compute_toolbar()?;
        for btn in buttons {
            if x >= btn.rect.left
                && x <= btn.rect.right
                && y >= btn.rect.top
                && y <= btn.rect.bottom
            {
                return Some(btn.action);
            }
        }
        None
    }

    fn apply_resize(orig: CaptureRect, handle: ResizeHandle, x: i32, y: i32, max_w: i32, max_h: i32) -> CaptureRect {
        let x = x.clamp(0, max_w);
        let y = y.clamp(0, max_h);
        let (mut l, mut t, mut r, mut b) = (orig.left, orig.top, orig.right, orig.bottom);
        match handle {
            ResizeHandle::TopLeft => {
                l = x;
                t = y;
            }
            ResizeHandle::Top => {
                t = y;
            }
            ResizeHandle::TopRight => {
                r = x;
                t = y;
            }
            ResizeHandle::Right => {
                r = x;
            }
            ResizeHandle::BottomRight => {
                r = x;
                b = y;
            }
            ResizeHandle::Bottom => {
                b = y;
            }
            ResizeHandle::BottomLeft => {
                l = x;
                b = y;
            }
            ResizeHandle::Left => {
                l = x;
            }
        }
        CaptureRect::from_points(l, t, r, b)
    }

    fn apply_move(orig: CaptureRect, dx: i32, dy: i32, max_w: i32, max_h: i32) -> CaptureRect {
        let w = orig.width();
        let h = orig.height();
        let new_left = (orig.left + dx).clamp(0, (max_w - w).max(0));
        let new_top = (orig.top + dy).clamp(0, (max_h - h).max(0));
        CaptureRect {
            left: new_left,
            top: new_top,
            right: new_left + w,
            bottom: new_top + h,
        }
    }

    fn render(&self, target_hdc: HDC) {
        let w = self.screen_w();
        let h = self.screen_h();
        let dc = self.back_dc;

        unsafe {
            // 1. Draw darkened full screen backdrop
            BitBlt(dc, 0, 0, w, h, self.dimmed_dc, 0, 0, SRCCOPY);

            // 2. If there is a valid selection, reveal bright pixels inside it + draw chrome
            if let Some(sel) = self.selection.filter(|r| r.is_valid()) {
                BitBlt(
                    dc,
                    sel.left,
                    sel.top,
                    sel.width(),
                    sel.height(),
                    self.bright_dc,
                    sel.left,
                    sel.top,
                    SRCCOPY,
                );

                // Selection border (mode accent color, DPI-scaled)
                let (ar, ag, ab) = self.mode.accent_rgb();
                let border_pen = CreatePen(PS_SOLID, self.sc(2).max(2), rgb(ar, ag, ab));
                let old_pen = SelectObject(dc, border_pen);
                let old_brush = SelectObject(dc, GetStockObject(NULL_BRUSH));
                Rectangle(dc, sel.left, sel.top, sel.right, sel.bottom);
                SelectObject(dc, old_brush);
                SelectObject(dc, old_pen);
                DeleteObject(border_pen);

                // 8 resize handles (shown in Interactive mode, or subtle corners during quick drag)
                if self.mode == CaptureMode::Interactive {
                    let handle_pen = CreatePen(PS_SOLID, self.sc(1).max(1), rgb(0, 140, 220));
                    let handle_brush = CreateSolidBrush(rgb(255, 255, 255));
                    let old_pen = SelectObject(dc, handle_pen);
                    let old_brush = SelectObject(dc, handle_brush);
                    let half = self.sc(4).max(3);
                    for (_, hx, hy) in Self::handle_points(sel) {
                        Rectangle(dc, hx - half, hy - half, hx + half + 1, hy + half + 1);
                    }
                    SelectObject(dc, old_brush);
                    SelectObject(dc, old_pen);
                    DeleteObject(handle_brush);
                    DeleteObject(handle_pen);
                }

                // Dimension pill badge
                self.draw_dimension_badge(dc, sel);

                // Floating action toolbar (Interactive mode only)
                self.draw_toolbar(dc);
            } else {
                // Full-screen thin alignment guides colored by capture mode
                let (ar, ag, ab) = self.mode.accent_rgb();
                let guide_pen = CreatePen(PS_SOLID, 1, rgb(ar, ag, ab));
                let old_pen = SelectObject(dc, guide_pen);
                MoveToEx(dc, 0, self.cursor_y, null_mut());
                LineTo(dc, w, self.cursor_y);
                MoveToEx(dc, self.cursor_x, 0, null_mut());
                LineTo(dc, self.cursor_x, h);
                SelectObject(dc, old_pen);
                DeleteObject(guide_pen);
            }

            // 3. Draw pixel magnifier loupe when hovering, creating, or resizing
            let show_loupe = self.selection.is_none()
                || matches!(
                    self.drag_mode,
                    DragMode::Creating { .. } | DragMode::Resizing { .. }
                );
            if show_loupe {
                self.draw_magnifier(dc);
            }

            // 4. Present back buffer to screen in one atomic BitBlt (zero flicker)
            BitBlt(target_hdc, 0, 0, w, h, dc, 0, 0, SRCCOPY);
        }
    }

    unsafe fn draw_dimension_badge(&self, dc: HDC, sel: CaptureRect) {
        unsafe {
            let label = format!(
                "{}{} × {}",
                self.mode.badge_prefix(),
                sel.width(),
                sel.height()
            );
            let badge_w = ((label.chars().count() as i32) * self.sc(9) + self.sc(22)).max(self.sc(96));
            let badge_h = self.sc(24);
            let pad = self.sc(6);

            let x = sel.left.clamp(pad, (self.screen_w() - badge_w - pad).max(pad));
            let y = if sel.top >= badge_h + self.sc(8) {
                sel.top - badge_h - pad
            } else {
                (sel.top + pad).min((self.screen_h() - badge_h - pad).max(pad))
            };

            let (ar, ag, ab) = self.mode.accent_rgb();
            let bg_brush = CreateSolidBrush(rgb(28, 30, 38));
            let border_pen = CreatePen(PS_SOLID, 1, rgb(ar, ag, ab));
            let old_brush = SelectObject(dc, bg_brush);
            let old_pen = SelectObject(dc, border_pen);
            let r = self.sc(6);
            RoundRect(dc, x, y, x + badge_w, y + badge_h, r, r);
            SelectObject(dc, old_pen);
            SelectObject(dc, old_brush);
            DeleteObject(border_pen);
            DeleteObject(bg_brush);

            let old_font = SelectObject(dc, self.small_font);
            SetBkMode(dc, TRANSPARENT as i32);
            SetTextColor(dc, rgb(242, 245, 250));
            let wide = to_wide(&label);
            let mut text_rc = RECT {
                left: x,
                top: y,
                right: x + badge_w,
                bottom: y + badge_h,
            };
            DrawTextW(
                dc,
                wide.as_ptr(),
                -1,
                &mut text_rc,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOCLIP,
            );
            SelectObject(dc, old_font);
        }
    }

    unsafe fn draw_toolbar(&self, dc: HDC) {
        let Some((container, buttons)) = self.compute_toolbar() else {
            return;
        };

        unsafe {
            // Container pill
            let bar_brush = CreateSolidBrush(rgb(30, 32, 40));
            let bar_pen = CreatePen(PS_SOLID, 1, rgb(68, 74, 90));
            let old_brush = SelectObject(dc, bar_brush);
            let old_pen = SelectObject(dc, bar_pen);
            let bar_r = self.sc(8);
            RoundRect(
                dc,
                container.left,
                container.top,
                container.right,
                container.bottom,
                bar_r,
                bar_r,
            );
            SelectObject(dc, old_pen);
            SelectObject(dc, old_brush);
            DeleteObject(bar_pen);
            DeleteObject(bar_brush);

            let old_font = SelectObject(dc, self.ui_font);
            SetBkMode(dc, TRANSPARENT as i32);

            for btn in buttons {
                let hovered = self.hover_button == Some(btn.action);
                let (fill_color, border_color) = match (btn.action, hovered) {
                    (ToolbarAction::Copy, true) => (rgb(26, 148, 238), rgb(64, 178, 255)),
                    (ToolbarAction::Copy, false) => (rgb(0, 120, 212), rgb(0, 138, 232)),
                    (ToolbarAction::Cancel, true) => (rgb(196, 43, 28), rgb(220, 68, 52)),
                    (_, true) => (rgb(62, 68, 84), rgb(92, 100, 120)),
                    (_, false) => (rgb(42, 45, 56), rgb(56, 61, 74)),
                };

                let btn_brush = CreateSolidBrush(fill_color);
                let btn_pen = CreatePen(PS_SOLID, 1, border_color);
                let ob = SelectObject(dc, btn_brush);
                let op = SelectObject(dc, btn_pen);
                let btn_r = self.sc(5);
                RoundRect(
                    dc,
                    btn.rect.left,
                    btn.rect.top,
                    btn.rect.right,
                    btn.rect.bottom,
                    btn_r,
                    btn_r,
                );
                SelectObject(dc, op);
                SelectObject(dc, ob);
                DeleteObject(btn_pen);
                DeleteObject(btn_brush);

                SetTextColor(dc, rgb(248, 250, 252));
                let mut rc = btn.rect;
                let wide = to_wide(btn.label);
                DrawTextW(
                    dc,
                    wide.as_ptr(),
                    -1,
                    &mut rc,
                    DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOCLIP,
                );
            }

            SelectObject(dc, old_font);
        }
    }

    unsafe fn draw_magnifier(&self, dc: HDC) {
        let zoom = self.sc(5).max(5);
        const HALF_SAMPLE: i32 = 12; // 25x25 source patch centered on cursor
        const SAMPLE_SIZE: i32 = HALF_SAMPLE * 2 + 1;
        let preview_size = SAMPLE_SIZE * zoom;
        let footer_h = self.sc(60);
        let loupe_w = preview_size + 2;
        let loupe_h = preview_size + footer_h + 3;
        let off_x = self.sc(20);
        let off_y = self.sc(24);
        let edge_pad = self.sc(8);

        let cx = self.cursor_x.clamp(0, self.screen_w() - 1);
        let cy = self.cursor_y.clamp(0, self.screen_h() - 1);

        let mut lx = cx + off_x;
        let mut ly = cy + off_y;
        if lx + loupe_w + edge_pad > self.screen_w() {
            lx = (cx - loupe_w - off_x).max(edge_pad);
        }
        if ly + loupe_h + edge_pad > self.screen_h() {
            ly = (cy - loupe_h - off_y).max(edge_pad);
        }

        unsafe {
            // Outer frame
            let bg_brush = CreateSolidBrush(rgb(24, 26, 33));
            let frame_pen = CreatePen(PS_SOLID, 1, rgb(76, 84, 102));
            let old_brush = SelectObject(dc, bg_brush);
            let old_pen = SelectObject(dc, frame_pen);
            Rectangle(dc, lx, ly, lx + loupe_w, ly + loupe_h);
            SelectObject(dc, old_pen);
            SelectObject(dc, old_brush);
            DeleteObject(frame_pen);
            DeleteObject(bg_brush);

            // Clamped magnified patch so the center pixel stays aligned even at screen edges
            let preview_x = lx + 1;
            let preview_y = ly + 1;
            let want_x0 = cx - HALF_SAMPLE;
            let want_y0 = cy - HALF_SAMPLE;
            let want_x1 = want_x0 + SAMPLE_SIZE;
            let want_y1 = want_y0 + SAMPLE_SIZE;

            let src_x0 = want_x0.clamp(0, self.screen_w());
            let src_y0 = want_y0.clamp(0, self.screen_h());
            let src_x1 = want_x1.clamp(0, self.screen_w());
            let src_y1 = want_y1.clamp(0, self.screen_h());

            let src_w = src_x1 - src_x0;
            let src_h = src_y1 - src_y0;
            if src_w > 0 && src_h > 0 {
                let dst_x = preview_x + (src_x0 - want_x0) * zoom;
                let dst_y = preview_y + (src_y0 - want_y0) * zoom;
                SetStretchBltMode(dc, COLORONCOLOR as i32);
                StretchBlt(
                    dc,
                    dst_x,
                    dst_y,
                    src_w * zoom,
                    src_h * zoom,
                    self.bright_dc,
                    src_x0,
                    src_y0,
                    src_w,
                    src_h,
                    SRCCOPY,
                );
            }

            // Crosshair lines & center pixel box
            let mid_x = preview_x + HALF_SAMPLE * zoom + zoom / 2;
            let mid_y = preview_y + HALF_SAMPLE * zoom + zoom / 2;
            let (ar, ag, ab) = self.mode.accent_rgb();
            let cross_pen = CreatePen(PS_SOLID, 1, rgb(ar, ag, ab));
            let old_pen = SelectObject(dc, cross_pen);
            let old_brush = SelectObject(dc, GetStockObject(NULL_BRUSH));
            MoveToEx(dc, preview_x, mid_y, null_mut());
            LineTo(dc, preview_x + preview_size, mid_y);
            MoveToEx(dc, mid_x, preview_y, null_mut());
            LineTo(dc, mid_x, preview_y + preview_size);
            Rectangle(
                dc,
                preview_x + HALF_SAMPLE * zoom,
                preview_y + HALF_SAMPLE * zoom,
                preview_x + (HALF_SAMPLE + 1) * zoom + 1,
                preview_y + (HALF_SAMPLE + 1) * zoom + 1,
            );
            SelectObject(dc, old_brush);
            SelectObject(dc, old_pen);
            DeleteObject(cross_pen);

            // Footer text (Coordinates, Color Swatch + HEX, Shortcut Hint)
            let (r, g, b) = self.screen.pixel_rgb(cx, cy).unwrap_or((0, 0, 0));
            let hex = format!("#{:02X}{:02X}{:02X}", r, g, b);
            let pos_text = format!(
                "POS: {}, {}",
                self.screen.origin_x + cx,
                self.screen.origin_y + cy
            );
            let hint_text = match (self.mode, self.selection.is_some()) {
                (CaptureMode::QuickCopy, false) => "复制模式 · 拖拽框选",
                (CaptureMode::QuickCopy, true) => "松开即复制到剪贴板",
                (CaptureMode::QuickSave, false) => "保存模式 · 拖拽框选",
                (CaptureMode::QuickSave, true) => "松开即保存 PNG",
                (CaptureMode::Interactive, false) => "拖拽框选 · C复制色值",
                (CaptureMode::Interactive, true) => "松开完成 · Esc取消",
            };

            let footer_y = preview_y + preview_size + self.sc(4);
            let pad_l = self.sc(8);
            let pad_r = self.sc(6);
            let line_h = self.sc(18);
            let old_font = SelectObject(dc, self.small_font);
            SetBkMode(dc, TRANSPARENT as i32);

            SetTextColor(dc, rgb(218, 224, 236));
            let mut r1 = RECT {
                left: lx + pad_l,
                top: footer_y,
                right: lx + loupe_w - pad_r,
                bottom: footer_y + line_h,
            };
            let w1 = to_wide(&pos_text);
            DrawTextW(dc, w1.as_ptr(), -1, &mut r1, DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOCLIP);

            // Color swatch square
            let swatch_sz = self.sc(12);
            let row2_y = footer_y + line_h;
            let swatch_rc = RECT {
                left: lx + pad_l,
                top: row2_y + (line_h - swatch_sz) / 2,
                right: lx + pad_l + swatch_sz,
                bottom: row2_y + (line_h - swatch_sz) / 2 + swatch_sz,
            };
            let swatch_brush = CreateSolidBrush(rgb(r, g, b));
            FillRect(dc, &swatch_rc, swatch_brush);
            DeleteObject(swatch_brush);
            let swatch_pen = CreatePen(PS_SOLID, 1, rgb(180, 186, 200));
            let op = SelectObject(dc, swatch_pen);
            let ob = SelectObject(dc, GetStockObject(NULL_BRUSH));
            Rectangle(dc, swatch_rc.left, swatch_rc.top, swatch_rc.right, swatch_rc.bottom);
            SelectObject(dc, ob);
            SelectObject(dc, op);
            DeleteObject(swatch_pen);

            SetTextColor(dc, rgb(245, 248, 252));
            let mut r2 = RECT {
                left: swatch_rc.right + self.sc(6),
                top: row2_y,
                right: lx + loupe_w - pad_r,
                bottom: row2_y + line_h,
            };
            let w2 = to_wide(&hex);
            DrawTextW(dc, w2.as_ptr(), -1, &mut r2, DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOCLIP);

            SetTextColor(dc, rgb(148, 158, 178));
            let row3_y = row2_y + line_h;
            let mut r3 = RECT {
                left: lx + pad_l,
                top: row3_y,
                right: lx + loupe_w - pad_r,
                bottom: row3_y + line_h,
            };
            let w3 = to_wide(hint_text);
            DrawTextW(dc, w3.as_ptr(), -1, &mut r3, DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOCLIP);

            SelectObject(dc, old_font);
        }
    }

    fn execute_copy(&mut self, hwnd: HWND) {
        let Some(sel) = self.selection.filter(|r| r.is_valid()) else {
            return;
        };
        match self.screen.crop(sel) {
            Ok(cropped) => match copy_image_to_clipboard(hwnd, &cropped) {
                Ok(()) => {
                    self.outcome = OverlayOutcome::CopiedImage {
                        width: cropped.width,
                        height: cropped.height,
                    };
                    unsafe { DestroyWindow(hwnd) };
                }
                Err(err) => show_error_dialog(hwnd, &format!("复制到剪贴板失败:\n{err}")),
            },
            Err(err) => show_error_dialog(hwnd, &format!("裁剪图像失败:\n{err}")),
        }
    }

    fn execute_quick_save(&mut self, hwnd: HWND) {
        let Some(sel) = self.selection.filter(|r| r.is_valid()) else {
            return;
        };
        let cropped = match self.screen.crop(sel) {
            Ok(img) => img,
            Err(err) => {
                show_error_dialog(hwnd, &format!("裁剪图像失败:\n{err}"));
                return;
            }
        };
        let dir = match ensure_default_save_dir() {
            Ok(d) => d,
            Err(err) => {
                show_error_dialog(hwnd, &err);
                return;
            }
        };
        let stem = default_screenshot_stem();
        let path = next_unique_file_path(&dir, &stem, "png");
        match cropped.save_to_file(&path, ExportFormat::Png) {
            Ok(()) => {
                self.outcome = OverlayOutcome::SavedFile {
                    path,
                    width: cropped.width,
                    height: cropped.height,
                };
                unsafe { DestroyWindow(hwnd) };
            }
            Err(err) => {
                show_error_dialog(hwnd, &format!("自动保存截图失败:\n{err}"));
            }
        }
    }

    fn execute_save(&mut self, hwnd: HWND) {
        let Some(sel) = self.selection.filter(|r| r.is_valid()) else {
            return;
        };
        let cropped = match self.screen.crop(sel) {
            Ok(img) => img,
            Err(err) => {
                show_error_dialog(hwnd, &format!("裁剪图像失败:\n{err}"));
                return;
            }
        };

        unsafe { ReleaseCapture() };
        self.modal_open = true;
        let dialog_res = show_save_file_dialog(hwnd);
        self.modal_open = false;

        if let Some((mut path, filter_index)) = dialog_res {
            let prefer_jpeg = filter_index == 2;
            if path.extension().is_none() {
                path.set_extension(if prefer_jpeg { "jpg" } else { "png" });
            }
            let fmt = ExportFormat::from_path(&path, prefer_jpeg);
            match cropped.save_to_file(&path, fmt) {
                Ok(()) => {
                    self.outcome = OverlayOutcome::SavedFile {
                        path,
                        width: cropped.width,
                        height: cropped.height,
                    };
                    unsafe { DestroyWindow(hwnd) };
                }
                Err(err) => {
                    show_error_dialog(hwnd, &format!("保存截图失败:\n{err}"));
                }
            }
        } else {
            unsafe {
                SetForegroundWindow(hwnd);
                InvalidateRect(hwnd, null(), 0);
            }
        }
    }

    fn execute_copy_hex(&mut self, hwnd: HWND) {
        let cx = self.cursor_x.clamp(0, self.screen_w() - 1);
        let cy = self.cursor_y.clamp(0, self.screen_h() - 1);
        if let Some((r, g, b)) = self.screen.pixel_rgb(cx, cy) {
            let hex = format!("#{:02X}{:02X}{:02X}", r, g, b);
            if copy_text_to_clipboard(hwnd, &hex).is_ok() {
                self.outcome = OverlayOutcome::CopiedColor { hex };
                unsafe { DestroyWindow(hwnd) };
            }
        }
    }

    fn update_cursor(&self, x: i32, y: i32) {
        let cursor_id = if self.hit_test_toolbar(x, y).is_some() {
            IDC_HAND
        } else if let Some(handle) = self.hit_test_handle(x, y) {
            match handle {
                ResizeHandle::TopLeft | ResizeHandle::BottomRight => IDC_SIZENWSE,
                ResizeHandle::TopRight | ResizeHandle::BottomLeft => IDC_SIZENESW,
                ResizeHandle::Top | ResizeHandle::Bottom => IDC_SIZENS,
                ResizeHandle::Left | ResizeHandle::Right => IDC_SIZEWE,
            }
        } else if matches!(self.drag_mode, DragMode::Moving { .. })
            || (self.drag_mode == DragMode::Idle && self.point_in_selection(x, y))
        {
            IDC_SIZEALL
        } else if self.modal_open {
            IDC_ARROW
        } else {
            IDC_CROSS
        };
        unsafe {
            let hcur = LoadCursorW(null_mut(), cursor_id);
            if !hcur.is_null() {
                SetCursor(hcur);
            }
        }
    }
}

impl Drop for OverlayState {
    fn drop(&mut self) {
        self.cleanup_gdi();
    }
}

/// Opens the fullscreen borderless interactive selection overlay covering all monitors.
pub fn open_overlay<F>(screen: CapturedScreen, mode: CaptureMode, on_close: F) -> Result<HWND, String>
where
    F: FnOnce(OverlayOutcome) + 'static,
{
    unsafe {
        let hinstance = GetModuleHandleW(null());
        let class_name = to_wide(OVERLAY_CLASS_NAME);

        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW | CS_DBLCLKS,
            lpfnWndProc: Some(overlay_wnd_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinstance,
            hIcon: null_mut(),
            hCursor: LoadCursorW(null_mut(), IDC_CROSS),
            hbrBackground: null_mut(),
            lpszMenuName: null(),
            lpszClassName: class_name.as_ptr(),
            hIconSm: null_mut(),
        };
        // Ignore ALREADY_EXISTS error when registering the class on subsequent captures.
        RegisterClassExW(&wc);

        let w = screen.width as i32;
        let h = screen.height as i32;
        let origin_x = screen.origin_x;
        let origin_y = screen.origin_y;

        let dimmed_bgra = screen.make_dimmed_bgra();
        let ref_dc = GetDC(null_mut());
        if ref_dc.is_null() {
            return Err("GetDC(NULL) failed when creating overlay buffers".to_string());
        }

        let (bright_dc, bright_bmp, bright_old) =
            match create_bitmap_from_bgra(ref_dc, w, h, &screen.bgra) {
                Ok(res) => res,
                Err(e) => {
                    ReleaseDC(null_mut(), ref_dc);
                    return Err(e);
                }
            };

        let (dimmed_dc, dimmed_bmp, dimmed_old) =
            match create_bitmap_from_bgra(ref_dc, w, h, &dimmed_bgra) {
                Ok(res) => res,
                Err(e) => {
                    SelectObject(bright_dc, bright_old);
                    DeleteObject(bright_bmp);
                    DeleteDC(bright_dc);
                    ReleaseDC(null_mut(), ref_dc);
                    return Err(e);
                }
            };

        let back_dc = CreateCompatibleDC(ref_dc);
        let back_bmp = CreateCompatibleBitmap(ref_dc, w, h);
        ReleaseDC(null_mut(), ref_dc);
        if back_dc.is_null() || back_bmp.is_null() {
            if !back_bmp.is_null() {
                DeleteObject(back_bmp);
            }
            if !back_dc.is_null() {
                DeleteDC(back_dc);
            }
            SelectObject(dimmed_dc, dimmed_old);
            DeleteObject(dimmed_bmp);
            DeleteDC(dimmed_dc);
            SelectObject(bright_dc, bright_old);
            DeleteObject(bright_bmp);
            DeleteDC(bright_dc);
            return Err("Failed to allocate overlay back buffer".to_string());
        }
        let back_old = SelectObject(back_dc, back_bmp);

        let sys_dpi = GetDpiForSystem();
        let ui_scale = if sys_dpi > 0 {
            (sys_dpi as f32 / 96.0).clamp(1.0, 3.0)
        } else {
            1.0
        };
        let ui_font_h = -((14.0 * ui_scale).round() as i32);
        let small_font_h = -((12.0 * ui_scale).round() as i32);

        let font_face = to_wide("Microsoft YaHei UI");
        let ui_font = CreateFontW(
            ui_font_h,
            0,
            0,
            0,
            FW_MEDIUM as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET as u32,
            OUT_DEFAULT_PRECIS as u32,
            CLIP_DEFAULT_PRECIS as u32,
            CLEARTYPE_QUALITY as u32,
            (DEFAULT_PITCH | FF_SWISS) as u32,
            font_face.as_ptr(),
        );
        let small_font = CreateFontW(
            small_font_h,
            0,
            0,
            0,
            FW_NORMAL as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET as u32,
            OUT_DEFAULT_PRECIS as u32,
            CLIP_DEFAULT_PRECIS as u32,
            CLEARTYPE_QUALITY as u32,
            (DEFAULT_PITCH | FF_SWISS) as u32,
            font_face.as_ptr(),
        );

        let mut pt = POINT { x: 0, y: 0 };
        GetCursorPos(&mut pt);
        let init_x = (pt.x - origin_x).clamp(0, w - 1);
        let init_y = (pt.y - origin_y).clamp(0, h - 1);

        let state = Box::new(OverlayState {
            screen,
            bright_dc,
            bright_bmp,
            bright_old,
            dimmed_dc,
            dimmed_bmp,
            dimmed_old,
            back_dc,
            back_bmp,
            back_old,
            ui_font,
            small_font,
            ui_scale,
            mode,
            selection: None,
            drag_mode: DragMode::Idle,
            cursor_x: init_x,
            cursor_y: init_y,
            hover_button: None,
            modal_open: false,
            outcome: OverlayOutcome::Cancelled,
            on_close: Some(Box::new(on_close)),
        });

        let title = to_wide("RustSnip Capture");
        let hwnd = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            class_name.as_ptr(),
            title.as_ptr(),
            WS_POPUP | WS_VISIBLE,
            origin_x,
            origin_y,
            w,
            h,
            null_mut(),
            null_mut(),
            hinstance,
            null_mut(),
        );

        if hwnd.is_null() {
            drop(state);
            return Err("CreateWindowExW failed for overlay window".to_string());
        }

        let state_ptr = Box::into_raw(state);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, state_ptr as isize);

        SetWindowPos(hwnd, HWND_TOPMOST, origin_x, origin_y, w, h, SWP_SHOWWINDOW);
        SetForegroundWindow(hwnd);
        SetFocus(hwnd);
        InvalidateRect(hwnd, null(), 0);
        Ok(hwnd)
    }
}

#[inline]
fn extract_xy(lparam: LPARAM) -> (i32, i32) {
    let x = (lparam & 0xFFFF) as i16 as i32;
    let y = ((lparam >> 16) & 0xFFFF) as i16 as i32;
    (x, y)
}

#[inline]
fn is_key_down(vk: u16) -> bool {
    unsafe { (GetKeyState(vk as i32) as u16 & 0x8000) != 0 }
}

unsafe extern "system" fn overlay_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let state_ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut OverlayState };
    if state_ptr.is_null() {
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    }
    let state = unsafe { &mut *state_ptr };

    match msg {
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            unsafe {
                let mut ps: PAINTSTRUCT = std::mem::zeroed();
                let hdc = BeginPaint(hwnd, &mut ps);
                state.render(hdc);
                EndPaint(hwnd, &ps);
            }
            0
        }
        WM_SETCURSOR => {
            if !state.modal_open {
                state.update_cursor(state.cursor_x, state.cursor_y);
                return 1;
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_LBUTTONDOWN => {
            if state.modal_open {
                return 0;
            }
            let (x, y) = extract_xy(lparam);
            state.cursor_x = x.clamp(0, state.screen_w() - 1);
            state.cursor_y = y.clamp(0, state.screen_h() - 1);

            if let Some(action) = state.hit_test_toolbar(x, y) {
                match action {
                    ToolbarAction::Copy => state.execute_copy(hwnd),
                    ToolbarAction::Save => state.execute_save(hwnd),
                    ToolbarAction::Reselect => {
                        state.selection = None;
                        state.drag_mode = DragMode::Idle;
                        state.hover_button = None;
                        unsafe { InvalidateRect(hwnd, null(), 0) };
                    }
                    ToolbarAction::Cancel => {
                        state.outcome = OverlayOutcome::Cancelled;
                        unsafe { DestroyWindow(hwnd) };
                    }
                }
                return 0;
            }

            if let Some(handle) = state.hit_test_handle(x, y) {
                if let Some(orig) = state.selection {
                    state.drag_mode = DragMode::Resizing { handle, orig };
                    unsafe { SetCapture(hwnd) };
                }
            } else if state.point_in_selection(x, y) {
                if let Some(orig) = state.selection {
                    state.drag_mode = DragMode::Moving {
                        start_x: x,
                        start_y: y,
                        orig,
                    };
                    unsafe { SetCapture(hwnd) };
                }
            } else {
                let cx = x.clamp(0, state.screen_w());
                let cy = y.clamp(0, state.screen_h());
                state.selection = Some(CaptureRect::from_points(cx, cy, cx, cy));
                state.drag_mode = DragMode::Creating {
                    anchor_x: cx,
                    anchor_y: cy,
                };
                state.hover_button = None;
                unsafe { SetCapture(hwnd) };
            }
            unsafe { InvalidateRect(hwnd, null(), 0) };
            0
        }
        WM_MOUSEMOVE => {
            if state.modal_open {
                return 0;
            }
            let (x, y) = extract_xy(lparam);
            state.cursor_x = x.clamp(0, state.screen_w() - 1);
            state.cursor_y = y.clamp(0, state.screen_h() - 1);

            match state.drag_mode {
                DragMode::Creating { anchor_x, anchor_y } => {
                    let cx = x.clamp(0, state.screen_w());
                    let cy = y.clamp(0, state.screen_h());
                    state.selection = Some(CaptureRect::from_points(anchor_x, anchor_y, cx, cy));
                    unsafe { InvalidateRect(hwnd, null(), 0) };
                }
                DragMode::Moving {
                    start_x,
                    start_y,
                    orig,
                } => {
                    state.selection = Some(OverlayState::apply_move(
                        orig,
                        x - start_x,
                        y - start_y,
                        state.screen_w(),
                        state.screen_h(),
                    ));
                    unsafe { InvalidateRect(hwnd, null(), 0) };
                }
                DragMode::Resizing { handle, orig } => {
                    state.selection = Some(OverlayState::apply_resize(
                        orig,
                        handle,
                        x,
                        y,
                        state.screen_w(),
                        state.screen_h(),
                    ));
                    unsafe { InvalidateRect(hwnd, null(), 0) };
                }
                DragMode::Idle => {
                    let new_hover = state.hit_test_toolbar(x, y);
                    let needs_repaint = state.selection.is_none() || new_hover != state.hover_button;
                    state.hover_button = new_hover;
                    state.update_cursor(x, y);
                    if needs_repaint {
                        unsafe { InvalidateRect(hwnd, null(), 0) };
                    }
                }
            }
            0
        }
        WM_LBUTTONUP => {
            if state.drag_mode != DragMode::Idle {
                unsafe { ReleaseCapture() };
                state.drag_mode = DragMode::Idle;
                let valid_sel = state
                    .selection
                    .filter(|sel| sel.width() >= 2 && sel.height() >= 2);
                if valid_sel.is_none() {
                    // Discard accidental tiny 1x1 clicks so the user can smoothly start dragging again.
                    state.selection = None;
                } else {
                    match state.mode {
                        CaptureMode::QuickCopy => {
                            state.execute_copy(hwnd);
                            return 0;
                        }
                        CaptureMode::QuickSave => {
                            state.execute_quick_save(hwnd);
                            return 0;
                        }
                        CaptureMode::Interactive => {}
                    }
                }
                let (x, y) = extract_xy(lparam);
                state.hover_button = state.hit_test_toolbar(x, y);
                state.update_cursor(x, y);
                unsafe { InvalidateRect(hwnd, null(), 0) };
            }
            0
        }
        WM_LBUTTONDBLCLK => {
            if state.modal_open {
                return 0;
            }
            let (x, y) = extract_xy(lparam);
            if state.hit_test_toolbar(x, y).is_none() && state.point_in_selection(x, y) {
                state.execute_copy(hwnd);
            }
            0
        }
        WM_RBUTTONUP => {
            if state.modal_open {
                return 0;
            }
            if state.drag_mode != DragMode::Idle {
                unsafe { ReleaseCapture() };
                state.drag_mode = DragMode::Idle;
            }
            if state.selection.is_some() {
                state.selection = None;
                state.hover_button = None;
                unsafe { InvalidateRect(hwnd, null(), 0) };
            } else {
                state.outcome = OverlayOutcome::Cancelled;
                unsafe { DestroyWindow(hwnd) };
            }
            0
        }
        WM_KEYDOWN => {
            if state.modal_open {
                return 0;
            }
            let vk = wparam as u16;
            let ctrl = is_key_down(VK_CONTROL);
            let shift = is_key_down(VK_SHIFT);

            if vk == VK_ESCAPE {
                state.outcome = OverlayOutcome::Cancelled;
                unsafe { DestroyWindow(hwnd) };
                return 0;
            }
            if vk == VK_RETURN {
                state.execute_copy(hwnd);
                return 0;
            }
            if ctrl && vk == b'C' as u16 {
                state.execute_copy(hwnd);
                return 0;
            }
            if ctrl && vk == b'S' as u16 {
                state.execute_save(hwnd);
                return 0;
            }
            if ctrl && vk == b'A' as u16 {
                state.selection = Some(CaptureRect {
                    left: 0,
                    top: 0,
                    right: state.screen_w(),
                    bottom: state.screen_h(),
                });
                state.drag_mode = DragMode::Idle;
                match state.mode {
                    CaptureMode::QuickCopy => {
                        state.execute_copy(hwnd);
                        return 0;
                    }
                    CaptureMode::QuickSave => {
                        state.execute_quick_save(hwnd);
                        return 0;
                    }
                    CaptureMode::Interactive => {
                        unsafe { InvalidateRect(hwnd, null(), 0) };
                        return 0;
                    }
                }
            }
            if !ctrl && vk == b'C' as u16 && state.selection.is_none() {
                state.execute_copy_hex(hwnd);
                return 0;
            }

            if let Some(sel) = state.selection.filter(|r| r.is_valid()) {
                let updated = match (vk, shift) {
                    (v, false) if v == VK_LEFT => Some(OverlayState::apply_move(sel, -1, 0, state.screen_w(), state.screen_h())),
                    (v, false) if v == VK_RIGHT => Some(OverlayState::apply_move(sel, 1, 0, state.screen_w(), state.screen_h())),
                    (v, false) if v == VK_UP => Some(OverlayState::apply_move(sel, 0, -1, state.screen_w(), state.screen_h())),
                    (v, false) if v == VK_DOWN => Some(OverlayState::apply_move(sel, 0, 1, state.screen_w(), state.screen_h())),
                    (v, true) if v == VK_LEFT => Some(CaptureRect {
                        right: (sel.right - 1).max(sel.left + 1),
                        ..sel
                    }),
                    (v, true) if v == VK_RIGHT => Some(CaptureRect {
                        right: (sel.right + 1).min(state.screen_w()),
                        ..sel
                    }),
                    (v, true) if v == VK_UP => Some(CaptureRect {
                        bottom: (sel.bottom - 1).max(sel.top + 1),
                        ..sel
                    }),
                    (v, true) if v == VK_DOWN => Some(CaptureRect {
                        bottom: (sel.bottom + 1).min(state.screen_h()),
                        ..sel
                    }),
                    _ => None,
                };
                if let Some(new_sel) = updated {
                    state.selection = Some(new_sel);
                    unsafe { InvalidateRect(hwnd, null(), 0) };
                }
            }
            0
        }
        WM_DESTROY => 0,
        WM_NCDESTROY => {
            unsafe {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                let mut boxed = Box::from_raw(state_ptr);
                let outcome = boxed.outcome.clone();
                let callback = boxed.on_close.take();
                drop(boxed);
                if let Some(cb) = callback {
                    cb(outcome);
                }
            }
            0
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

fn show_save_file_dialog(owner: HWND) -> Option<(PathBuf, u32)> {
    let mut file_buf = vec![0u16; 1024];
    let stem = default_screenshot_filename("png");
    let stem = stem.strip_suffix(".png").unwrap_or(&stem);
    copy_to_wide_buf(stem, &mut file_buf);

    let filter = to_wide("PNG 图像 (*.png)\0*.png\0JPEG 图像 (*.jpg;*.jpeg)\0*.jpg;*.jpeg\0");
    let init_dir = to_wide(&default_save_dir().to_string_lossy());
    let title = to_wide("保存截图");
    let def_ext = to_wide("");

    let mut ofn: OPENFILENAMEW = unsafe { std::mem::zeroed() };
    ofn.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
    ofn.hwndOwner = owner;
    ofn.lpstrFilter = filter.as_ptr();
    ofn.nFilterIndex = 1;
    ofn.lpstrFile = file_buf.as_mut_ptr();
    ofn.nMaxFile = file_buf.len() as u32;
    ofn.lpstrInitialDir = init_dir.as_ptr();
    ofn.lpstrTitle = title.as_ptr();
    ofn.lpstrDefExt = def_ext.as_ptr();
    ofn.Flags = OFN_OVERWRITEPROMPT | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR | OFN_EXPLORER;

    let ok = unsafe { GetSaveFileNameW(&mut ofn) };
    if ok != 0 {
        let path_str = from_wide_buf(&file_buf);
        if !path_str.is_empty() {
            return Some((PathBuf::from(path_str), ofn.nFilterIndex));
        }
    }
    None
}

fn show_error_dialog(owner: HWND, message: &str) {
    let text = to_wide(message);
    let caption = to_wide("RustSnip 错误");
    unsafe {
        MessageBoxW(owner, text.as_ptr(), caption.as_ptr(), MB_OK | MB_ICONERROR);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn move_clamps_to_screen_without_shrinking() {
        let orig = CaptureRect {
            left: 100,
            top: 80,
            right: 300,
            bottom: 200,
        };
        let moved_tl = OverlayState::apply_move(orig, -500, -500, 1920, 1080);
        assert_eq!(moved_tl, CaptureRect { left: 0, top: 0, right: 200, bottom: 120 });

        let moved_br = OverlayState::apply_move(orig, 5000, 5000, 1920, 1080);
        assert_eq!(
            moved_br,
            CaptureRect {
                left: 1720,
                top: 960,
                right: 1920,
                bottom: 1080
            }
        );
    }

    #[test]
    fn resize_normalizes_inverted_drag() {
        let orig = CaptureRect {
            left: 100,
            top: 100,
            right: 200,
            bottom: 200,
        };
        // Dragging bottom-right handle above and left of top-left corner should invert smoothly.
        let resized = OverlayState::apply_resize(orig, ResizeHandle::BottomRight, 40, 50, 1920, 1080);
        assert_eq!(
            resized,
            CaptureRect {
                left: 40,
                top: 50,
                right: 100,
                bottom: 100
            }
        );
    }
}
