use std::ptr::null_mut;

use windows_sys::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateBitmap, CreateDIBSection, DIB_RGB_COLORS,
    DeleteObject, GetDC, ReleaseDC,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{CreateIconIndirect, HICON, ICONINFO};

/// Procedurally renders a crisp 32x32 ARGB tray icon (rounded sky-blue viewfinder with
/// white crop corners and center lens dot) so the executable needs zero external `.ico` files.
pub fn create_tray_icon() -> Result<HICON, String> {
    const SIZE: i32 = 32;
    let mut pixels = vec![0u8; (SIZE * SIZE * 4) as usize];

    for y in 0..SIZE {
        for x in 0..SIZE {
            let fx = x as f32 + 0.5;
            let fy = y as f32 + 0.5;

            // Signed distance to a rounded square centered at (16, 16) with half-extent 13.5, radius 6.5
            let dx = (fx - 16.0).abs() - 7.0;
            let dy = (fy - 16.0).abs() - 7.0;
            let dist = (dx.max(0.0).hypot(dy.max(0.0))) + dx.max(dy).min(0.0) - 6.5;
            let bg_alpha = (0.5 - dist).clamp(0.0, 1.0);

            if bg_alpha <= 0.0 {
                continue;
            }

            // Subtle vertical blue gradient (#0EA5E9 -> #0284C7)
            let t = (fy / SIZE as f32).clamp(0.0, 1.0);
            let mut r = 14.0 * (1.0 - t) + 2.0 * t;
            let mut g = 165.0 * (1.0 - t) + 132.0 * t;
            let mut b = 233.0 * (1.0 - t) + 199.0 * t;

            // White viewfinder corner brackets inside the rounded tile
            let in_corner_h = (6..=11).contains(&x) || (20..=25).contains(&x);
            let in_corner_v = (6..=11).contains(&y) || (20..=25).contains(&y);
            let on_h_bar = ((6..=8).contains(&y) || (23..=25).contains(&y)) && in_corner_h;
            let on_v_bar = ((6..=8).contains(&x) || (23..=25).contains(&x)) && in_corner_v;

            // Center shutter dot
            let center_dist = (fx - 16.0).hypot(fy - 16.0);
            let dot_alpha = (3.4 - center_dist).clamp(0.0, 1.0);

            let fg_alpha = if on_h_bar || on_v_bar {
                0.96
            } else {
                dot_alpha * 0.96
            };

            if fg_alpha > 0.0 {
                r = r * (1.0 - fg_alpha) + 255.0 * fg_alpha;
                g = g * (1.0 - fg_alpha) + 255.0 * fg_alpha;
                b = b * (1.0 - fg_alpha) + 255.0 * fg_alpha;
            }

            let a = (bg_alpha * 255.0).round().clamp(0.0, 255.0) as u8;
            // Premultiply RGB by alpha for crisp Win32 32-bit ARGB icon rendering.
            let premul = a as f32 / 255.0;
            let idx = ((y * SIZE + x) * 4) as usize;
            pixels[idx] = (b * premul).round().clamp(0.0, 255.0) as u8;
            pixels[idx + 1] = (g * premul).round().clamp(0.0, 255.0) as u8;
            pixels[idx + 2] = (r * premul).round().clamp(0.0, 255.0) as u8;
            pixels[idx + 3] = a;
        }
    }

    unsafe {
        let hdc = GetDC(null_mut());
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: SIZE,
                biHeight: -SIZE,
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

        let mut bits: *mut core::ffi::c_void = null_mut();
        let color_bmp = CreateDIBSection(hdc, &bmi, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        if !hdc.is_null() {
            ReleaseDC(null_mut(), hdc);
        }
        if color_bmp.is_null() || bits.is_null() {
            return Err("CreateDIBSection for tray icon failed".to_string());
        }
        std::ptr::copy_nonoverlapping(pixels.as_ptr(), bits as *mut u8, pixels.len());

        // All-zero monochrome mask lets Windows honor the 32-bit alpha channel.
        let mask_bytes = vec![0u8; ((SIZE * SIZE) / 8) as usize];
        let mask_bmp = CreateBitmap(SIZE, SIZE, 1, 1, mask_bytes.as_ptr() as *const _);
        if mask_bmp.is_null() {
            DeleteObject(color_bmp);
            return Err("CreateBitmap for tray icon mask failed".to_string());
        }

        let info = ICONINFO {
            fIcon: 1,
            xHotspot: 0,
            yHotspot: 0,
            hbmMask: mask_bmp,
            hbmColor: color_bmp,
        };
        let icon = CreateIconIndirect(&info);
        DeleteObject(color_bmp);
        DeleteObject(mask_bmp);

        if icon.is_null() {
            Err("CreateIconIndirect failed".to_string())
        } else {
            Ok(icon)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::UI::WindowsAndMessaging::DestroyIcon;

    #[test]
    fn procedural_tray_icon_creates_valid_hicon() {
        let hicon = create_tray_icon().expect("tray icon creation should succeed");
        assert!(!hicon.is_null());
        let destroyed = unsafe { DestroyIcon(hicon) };
        assert_ne!(destroyed, 0);
    }
}
