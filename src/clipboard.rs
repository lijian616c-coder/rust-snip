use std::ptr::null_mut;

use windows_sys::Win32::Foundation::{GlobalFree, HWND};
use windows_sys::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, OpenClipboard, RegisterClipboardFormatW, SetClipboardData,
};
use windows_sys::Win32::System::Memory::{
    GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock,
};
use windows_sys::Win32::System::Ole::{CF_DIB, CF_UNICODETEXT};
use windows_sys::Win32::System::Threading::Sleep;

use crate::capture::CroppedImage;
use crate::win_util::to_wide;

/// Retries `OpenClipboard` briefly in case another app (e.g. Clipboard History) holds the lock.
unsafe fn open_clipboard_with_retry(owner: HWND) -> Result<(), String> {
    for _ in 0..6 {
        if unsafe { OpenClipboard(owner) } != 0 {
            return Ok(());
        }
        unsafe { Sleep(15) };
    }
    Err("Failed to open Windows clipboard (locked by another app)".to_string())
}

/// Allocates moveable global memory, copies `bytes` into it, and hands ownership to the clipboard.
unsafe fn set_clipboard_bytes(format: u32, bytes: &[u8]) -> Result<(), String> {
    unsafe {
        let hmem = GlobalAlloc(GMEM_MOVEABLE, bytes.len());
        if hmem.is_null() {
            return Err("GlobalAlloc failed".to_string());
        }
        let dst = GlobalLock(hmem) as *mut u8;
        if dst.is_null() {
            GlobalFree(hmem);
            return Err("GlobalLock failed".to_string());
        }
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), dst, bytes.len());
        GlobalUnlock(hmem);

        if SetClipboardData(format, hmem).is_null() {
            GlobalFree(hmem);
            return Err(format!("SetClipboardData failed for format {format}"));
        }
        Ok(())
    }
}

/// Copies a cropped screenshot to the Windows clipboard as both universal `CF_DIB`
/// (24-bit bottom-up BMP) and the registered `"PNG"` format.
pub fn copy_image_to_clipboard(owner: HWND, image: &CroppedImage) -> Result<(), String> {
    let dib_bytes = image.to_dib_bytes();
    let png_bytes = image.encode_png().ok();

    unsafe {
        open_clipboard_with_retry(owner)?;
        if EmptyClipboard() == 0 {
            CloseClipboard();
            return Err("EmptyClipboard failed".to_string());
        }

        let dib_res = set_clipboard_bytes(CF_DIB as u32, &dib_bytes);

        if let Some(png) = png_bytes {
            let png_name = to_wide("PNG");
            let png_fmt = RegisterClipboardFormatW(png_name.as_ptr());
            if png_fmt != 0 {
                let _ = set_clipboard_bytes(png_fmt, &png);
            }
        }

        CloseClipboard();
        dib_res
    }
}

/// Copies UTF-8 text (such as a `#RRGGBB` color code) to the Windows clipboard.
pub fn copy_text_to_clipboard(owner: HWND, text: &str) -> Result<(), String> {
    let wide = to_wide(text);
    let byte_slice =
        unsafe { std::slice::from_raw_parts(wide.as_ptr() as *const u8, wide.len() * 2) };

    unsafe {
        open_clipboard_with_retry(owner)?;
        if EmptyClipboard() == 0 {
            CloseClipboard();
            return Err("EmptyClipboard failed".to_string());
        }
        let res = set_clipboard_bytes(CF_UNICODETEXT as u32, byte_slice);
        CloseClipboard();
        res
    }
}

/// Convenience helper for headless/no-owner clipboard copies.
#[allow(dead_code)]
pub fn copy_image_headless(image: &CroppedImage) -> Result<(), String> {
    copy_image_to_clipboard(null_mut(), image)
}
