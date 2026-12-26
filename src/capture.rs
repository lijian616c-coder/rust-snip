use std::fs::File;
use std::io::{BufWriter, Cursor};
use std::path::Path;
use std::ptr::{null, null_mut};

use image::codecs::jpeg::JpegEncoder;
use image::codecs::png::PngEncoder;
use image::{ColorType, ImageEncoder};
use windows_sys::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, CAPTUREBLT, CreateCompatibleDC,
    CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC, ReleaseDC, SRCCOPY,
    SelectObject,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetSystemMetrics, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN,
    SM_YVIRTUALSCREEN,
};

/// Normalized integer rectangle in local capture coordinates (`0..width`, `0..height`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CaptureRect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl CaptureRect {
    pub fn from_points(x1: i32, y1: i32, x2: i32, y2: i32) -> Self {
        Self {
            left: x1.min(x2),
            top: y1.min(y2),
            right: x1.max(x2),
            bottom: y1.max(y2),
        }
    }

    pub fn width(&self) -> i32 {
        (self.right - self.left).max(0)
    }

    pub fn height(&self) -> i32 {
        (self.bottom - self.top).max(0)
    }

    pub fn is_valid(&self) -> bool {
        self.width() > 0 && self.height() > 0
    }

    pub fn clamp(&self, max_w: i32, max_h: i32) -> Self {
        let left = self.left.clamp(0, max_w);
        let top = self.top.clamp(0, max_h);
        let right = self.right.clamp(0, max_w);
        let bottom = self.bottom.clamp(0, max_h);
        Self::from_points(left, top, right, bottom)
    }
}

/// Top-down 32-bit BGRA capture of the entire Windows virtual screen (all monitors).
#[derive(Debug, Clone)]
pub struct CapturedScreen {
    /// Virtual desktop left coordinate (may be negative on multi-monitor setups).
    pub origin_x: i32,
    /// Virtual desktop top coordinate (may be negative on multi-monitor setups).
    pub origin_y: i32,
    /// Physical pixel width.
    pub width: u32,
    /// Physical pixel height.
    pub height: u32,
    /// Top-down tightly packed BGRA pixels (`width * height * 4` bytes).
    pub bgra: Vec<u8>,
}

/// A cropped BGRA image ready for clipboard copy or file export.
#[derive(Debug, Clone)]
pub struct CroppedImage {
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
}

/// Supported image export formats.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportFormat {
    Png,
    Jpeg,
}

impl ExportFormat {
    pub fn from_path(path: &Path, fallback_jpeg: bool) -> Self {
        match path
            .extension()
            .and_then(|e| e.to_str())
            .map(|s| s.to_ascii_lowercase())
            .as_deref()
        {
            Some("jpg") | Some("jpeg") => Self::Jpeg,
            Some("png") => Self::Png,
            _ => {
                if fallback_jpeg {
                    Self::Jpeg
                } else {
                    Self::Png
                }
            }
        }
    }
}

impl CapturedScreen {
    /// Captures the entire virtual screen (all connected monitors) via Win32 GDI.
    pub fn capture_virtual_screen() -> Result<Self, String> {
        unsafe {
            let origin_x = GetSystemMetrics(SM_XVIRTUALSCREEN);
            let origin_y = GetSystemMetrics(SM_YVIRTUALSCREEN);
            let width = GetSystemMetrics(SM_CXVIRTUALSCREEN);
            let height = GetSystemMetrics(SM_CYVIRTUALSCREEN);

            if width <= 0 || height <= 0 {
                return Err(format!(
                    "Invalid virtual screen dimensions: {}x{}",
                    width, height
                ));
            }

            let screen_dc = GetDC(null_mut());
            if screen_dc.is_null() {
                return Err("GetDC(NULL) failed".to_string());
            }

            let mem_dc = CreateCompatibleDC(screen_dc);
            if mem_dc.is_null() {
                ReleaseDC(null_mut(), screen_dc);
                return Err("CreateCompatibleDC failed".to_string());
            }

            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: width,
                    biHeight: -height, // Negative height = top-down DIB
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
            let dib = CreateDIBSection(
                mem_dc,
                &bmi,
                DIB_RGB_COLORS,
                &mut bits,
                null_mut(),
                0,
            );
            if dib.is_null() || bits.is_null() {
                DeleteDC(mem_dc);
                ReleaseDC(null_mut(), screen_dc);
                return Err("CreateDIBSection failed".to_string());
            }

            let old_obj = SelectObject(mem_dc, dib);
            let blt_ok = BitBlt(
                mem_dc,
                0,
                0,
                width,
                height,
                screen_dc,
                origin_x,
                origin_y,
                SRCCOPY | CAPTUREBLT,
            );

            let byte_len = (width as usize) * (height as usize) * 4;
            let mut bgra = Vec::new();
            let result = if blt_ok == 0 {
                Err("BitBlt screen capture failed".to_string())
            } else {
                let src = std::slice::from_raw_parts(bits as *const u8, byte_len);
                bgra.extend_from_slice(src);
                // Force opaque alpha channel so downstream encoders/GDI always see solid pixels.
                for chunk in bgra.chunks_exact_mut(4) {
                    chunk[3] = 255;
                }
                Ok(())
            };

            SelectObject(mem_dc, old_obj);
            DeleteObject(dib);
            DeleteDC(mem_dc);
            ReleaseDC(null_mut(), screen_dc);

            result?;
            Ok(Self {
                origin_x,
                origin_y,
                width: width as u32,
                height: height as u32,
                bgra,
            })
        }
    }

    /// Reads the RGB color at local coordinates `(x, y)`.
    pub fn pixel_rgb(&self, x: i32, y: i32) -> Option<(u8, u8, u8)> {
        if x < 0 || y < 0 || x >= self.width as i32 || y >= self.height as i32 {
            return None;
        }
        let idx = ((y as usize) * (self.width as usize) + (x as usize)) * 4;
        Some((self.bgra[idx + 2], self.bgra[idx + 1], self.bgra[idx]))
    }

    /// Creates a darkened copy of the BGRA pixel buffer for the unselected backdrop.
    pub fn make_dimmed_bgra(&self) -> Vec<u8> {
        let mut out = vec![0u8; self.bgra.len()];
        // ~48% brightness keeps screen content legible while highlighting the selection.
        const SCALE: u16 = 122;
        for (src, dst) in self.bgra.chunks_exact(4).zip(out.chunks_exact_mut(4)) {
            dst[0] = ((src[0] as u16 * SCALE) >> 8) as u8;
            dst[1] = ((src[1] as u16 * SCALE) >> 8) as u8;
            dst[2] = ((src[2] as u16 * SCALE) >> 8) as u8;
            dst[3] = 255;
        }
        out
    }

    /// Crops a rectangle from this captured screen.
    pub fn crop(&self, rect: CaptureRect) -> Result<CroppedImage, String> {
        let clamped = rect.clamp(self.width as i32, self.height as i32);
        if !clamped.is_valid() {
            return Err("Selection area is empty".to_string());
        }

        let crop_w = clamped.width() as usize;
        let crop_h = clamped.height() as usize;
        let src_stride = (self.width as usize) * 4;
        let dst_stride = crop_w * 4;
        let mut out = vec![0u8; crop_w * crop_h * 4];

        for row in 0..crop_h {
            let src_y = (clamped.top as usize) + row;
            let src_start = src_y * src_stride + (clamped.left as usize) * 4;
            let dst_start = row * dst_stride;
            out[dst_start..dst_start + dst_stride]
                .copy_from_slice(&self.bgra[src_start..src_start + dst_stride]);
        }

        Ok(CroppedImage {
            width: crop_w as u32,
            height: crop_h as u32,
            bgra: out,
        })
    }

    /// Converts the full captured screen into a `CroppedImage`.
    pub fn as_full_image(&self) -> CroppedImage {
        CroppedImage {
            width: self.width,
            height: self.height,
            bgra: self.bgra.clone(),
        }
    }
}

impl CroppedImage {
    /// Converts top-down BGRA pixels into tightly packed RGB bytes.
    pub fn to_rgb(&self) -> Vec<u8> {
        let mut rgb = Vec::with_capacity((self.width as usize) * (self.height as usize) * 3);
        for px in self.bgra.chunks_exact(4) {
            rgb.push(px[2]);
            rgb.push(px[1]);
            rgb.push(px[0]);
        }
        rgb
    }

    /// Encodes the cropped image as PNG bytes in memory.
    pub fn encode_png(&self) -> Result<Vec<u8>, String> {
        let rgb = self.to_rgb();
        let mut buf = Cursor::new(Vec::new());
        let encoder = PngEncoder::new(&mut buf);
        encoder
            .write_image(&rgb, self.width, self.height, ColorType::Rgb8.into())
            .map_err(|e| format!("PNG encode failed: {e}"))?;
        Ok(buf.into_inner())
    }

    /// Saves the cropped image to `path` as either PNG or high-quality JPEG (quality 92).
    pub fn save_to_file(&self, path: &Path, format: ExportFormat) -> Result<(), String> {
        let rgb = self.to_rgb();
        let file = File::create(path)
            .map_err(|e| format!("Failed to create '{}': {e}", path.display()))?;
        let mut writer = BufWriter::new(file);

        match format {
            ExportFormat::Png => {
                let encoder = PngEncoder::new(&mut writer);
                encoder
                    .write_image(&rgb, self.width, self.height, ColorType::Rgb8.into())
                    .map_err(|e| format!("Failed to write PNG: {e}"))?;
            }
            ExportFormat::Jpeg => {
                let mut encoder = JpegEncoder::new_with_quality(&mut writer, 92);
                encoder
                    .encode(&rgb, self.width, self.height, ColorType::Rgb8.into())
                    .map_err(|e| format!("Failed to write JPEG: {e}"))?;
            }
        }
        Ok(())
    }

    /// Builds a Windows `CF_DIB` payload (40-byte `BITMAPINFOHEADER` + bottom-up 4-byte padded 24-bit BGR).
    pub fn to_dib_bytes(&self) -> Vec<u8> {
        let w = self.width as usize;
        let h = self.height as usize;
        let row_stride = (w * 3 + 3) & !3;
        let image_bytes = row_stride * h;
        let header_size = std::mem::size_of::<BITMAPINFOHEADER>();

        let header = BITMAPINFOHEADER {
            biSize: header_size as u32,
            biWidth: self.width as i32,
            biHeight: self.height as i32, // Positive height = standard bottom-up DIB for maximum compatibility
            biPlanes: 1,
            biBitCount: 24,
            biCompression: BI_RGB,
            biSizeImage: image_bytes as u32,
            biXPelsPerMeter: 0,
            biYPelsPerMeter: 0,
            biClrUsed: 0,
            biClrImportant: 0,
        };

        let mut buf = vec![0u8; header_size + image_bytes];
        unsafe {
            std::ptr::copy_nonoverlapping(
                (&header as *const BITMAPINFOHEADER) as *const u8,
                buf.as_mut_ptr(),
                header_size,
            );
        }

        let src_stride = w * 4;
        for dst_row in 0..h {
            let src_row = h - 1 - dst_row;
            let src_line = &self.bgra[src_row * src_stride..(src_row + 1) * src_stride];
            let dst_line = &mut buf[header_size + dst_row * row_stride..header_size + (dst_row + 1) * row_stride];
            for x in 0..w {
                dst_line[x * 3] = src_line[x * 4];         // B
                dst_line[x * 3 + 1] = src_line[x * 4 + 1]; // G
                dst_line[x * 3 + 2] = src_line[x * 4 + 2]; // R
            }
        }
        buf
    }
}

/// Creates a top-down 32-bit DIBSection populated with `bgra` pixels.
/// Caller owns both the returned memory `HDC` and `HBITMAP` (and must restore `old_obj` before deletion).
pub unsafe fn create_bitmap_from_bgra(
    ref_dc: windows_sys::Win32::Graphics::Gdi::HDC,
    width: i32,
    height: i32,
    bgra: &[u8],
) -> Result<
    (
        windows_sys::Win32::Graphics::Gdi::HDC,
        windows_sys::Win32::Graphics::Gdi::HBITMAP,
        windows_sys::Win32::Graphics::Gdi::HGDIOBJ,
    ),
    String,
> {
    unsafe {
        let mem_dc = CreateCompatibleDC(ref_dc);
        if mem_dc.is_null() {
            return Err("CreateCompatibleDC failed".to_string());
        }

        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height,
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
        let hbmp = CreateDIBSection(mem_dc, &bmi, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        if hbmp.is_null() || bits.is_null() {
            DeleteDC(mem_dc);
            return Err("CreateDIBSection failed".to_string());
        }

        let expected = (width as usize) * (height as usize) * 4;
        if bgra.len() >= expected {
            std::ptr::copy_nonoverlapping(bgra.as_ptr(), bits as *mut u8, expected);
        } else {
            let _ = null::<u8>();
        }

        let old_obj = SelectObject(mem_dc, hbmp);
        Ok((mem_dc, hbmp, old_obj))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_screen() -> CapturedScreen {
        // 4x3 screen with distinct BGRA values at each coordinate:
        // B = x * 40, G = y * 80, R = (x + y) * 30, A = 255
        let w = 4u32;
        let h = 3u32;
        let mut bgra = Vec::with_capacity((w * h * 4) as usize);
        for y in 0..h {
            for x in 0..w {
                bgra.push((x * 40) as u8);
                bgra.push((y * 80) as u8);
                bgra.push(((x + y) * 30) as u8);
                bgra.push(255);
            }
        }
        CapturedScreen {
            origin_x: -1920,
            origin_y: 0,
            width: w,
            height: h,
            bgra,
        }
    }

    #[test]
    fn crop_and_clamping_preserve_exact_pixels() {
        let screen = sample_screen();
        let cropped = screen
            .crop(CaptureRect::from_points(3, 2, 1, 1))
            .expect("valid crop");
        assert_eq!(cropped.width, 2);
        assert_eq!(cropped.height, 1);
        // Pixel (1,1): B=40, G=80, R=60, A=255
        assert_eq!(&cropped.bgra[0..4], &[40, 80, 60, 255]);
        // Pixel (2,1): B=80, G=80, R=90, A=255
        assert_eq!(&cropped.bgra[4..8], &[80, 80, 90, 255]);
    }

    #[test]
    fn dib_layout_handles_non_multiple_of_4_width_and_bottom_up_rows() {
        // 3x2 image -> 3*3 = 9 bytes/row, padded to 12 bytes/row.
        let img = CroppedImage {
            width: 3,
            height: 2,
            bgra: vec![
                // Top row (y=0)
                10, 20, 30, 255, 40, 50, 60, 255, 70, 80, 90, 255,
                // Bottom row (y=1)
                11, 22, 33, 255, 44, 55, 66, 255, 77, 88, 99, 255,
            ],
        };
        let dib = img.to_dib_bytes();
        assert_eq!(dib.len(), 40 + 12 * 2);
        // First row in DIB must be bottom row (y=1)
        assert_eq!(&dib[40..49], &[11, 22, 33, 44, 55, 66, 77, 88, 99]);
        assert_eq!(&dib[49..52], &[0, 0, 0]); // padding
        // Second row in DIB must be top row (y=0)
        assert_eq!(&dib[52..61], &[10, 20, 30, 40, 50, 60, 70, 80, 90]);
    }

    #[test]
    fn png_and_jpeg_roundtrip_work() {
        let screen = sample_screen();
        let cropped = screen.as_full_image();
        let png_bytes = cropped.encode_png().expect("png encode");
        assert_eq!(&png_bytes[0..8], &[137, 80, 78, 71, 13, 10, 26, 10]);

        let tmp = std::env::temp_dir().join("rust_snip_unit_test.jpg");
        cropped
            .save_to_file(&tmp, ExportFormat::Jpeg)
            .expect("jpeg save");
        let jpeg_bytes = std::fs::read(&tmp).expect("read jpeg");
        let _ = std::fs::remove_file(&tmp);
        assert_eq!(&jpeg_bytes[0..2], &[0xFF, 0xD8]);
    }

    #[test]
    fn dimmed_buffer_darkens_and_keeps_opaque_alpha() {
        let screen = sample_screen();
        let dimmed = screen.make_dimmed_bgra();
        assert_eq!(dimmed.len(), screen.bgra.len());
        for (orig, dark) in screen.bgra.chunks_exact(4).zip(dimmed.chunks_exact(4)) {
            assert!(dark[0] <= orig[0]);
            assert!(dark[1] <= orig[1]);
            assert!(dark[2] <= orig[2]);
            assert_eq!(dark[3], 255);
        }
    }
}
