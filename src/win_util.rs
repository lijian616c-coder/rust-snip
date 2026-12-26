use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use windows_sys::Win32::Foundation::SYSTEMTIME;
use windows_sys::Win32::System::SystemInformation::GetLocalTime;

/// Converts a Rust string slice into a null-terminated UTF-16 vector for Win32 W APIs.
pub fn to_wide(s: &str) -> Vec<u16> {
    OsStr::new(s)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

/// Copies a Rust string into a fixed-size UTF-16 buffer, always null-terminating it.
pub fn copy_to_wide_buf(s: &str, buf: &mut [u16]) {
    if buf.is_empty() {
        return;
    }
    buf.fill(0);
    let max_len = buf.len() - 1;
    for (dst, unit) in buf.iter_mut().take(max_len).zip(OsStr::new(s).encode_wide()) {
        *dst = unit;
    }
}

/// Extracts a Rust `String` from a null-terminated UTF-16 buffer.
pub fn from_wide_buf(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
}

/// Constructs a Win32 `COLORREF` (`0x00BBGGRR`) from RGB components.
#[inline]
pub const fn rgb(r: u8, g: u8, b: u8) -> u32 {
    (r as u32) | ((g as u32) << 8) | ((b as u32) << 16)
}

/// Generates a default timestamped filename stem such as `Screenshot_20261226_220530`.
pub fn default_screenshot_stem() -> String {
    let mut st: SYSTEMTIME = unsafe { std::mem::zeroed() };
    unsafe { GetLocalTime(&mut st) };
    format!(
        "Screenshot_{:04}{:02}{:02}_{:02}{:02}{:02}",
        st.wYear, st.wMonth, st.wDay, st.wHour, st.wMinute, st.wSecond
    )
}

/// Generates a default timestamped filename such as `Screenshot_20261226_220530.png`.
pub fn default_screenshot_filename(ext: &str) -> String {
    format!("{}.{}", default_screenshot_stem(), ext)
}

/// Returns the default screenshot folder (`%USERPROFILE%\Pictures\Screenshots`), creating it if needed.
pub fn ensure_default_save_dir() -> Result<PathBuf, String> {
    let dir = default_save_dir();
    if !dir.exists() {
        std::fs::create_dir_all(&dir)
            .map_err(|e| format!("无法创建默认截图目录 '{}': {e}", dir.display()))?;
    }
    Ok(dir)
}

/// Returns the preferred default folder for saving screenshots (`Pictures\Screenshots`,
/// falling back to `Desktop` or the user profile directory).
pub fn default_save_dir() -> PathBuf {
    if let Some(profile) = std::env::var_os("USERPROFILE") {
        let base = PathBuf::from(profile);
        let pictures = base.join("Pictures");
        if pictures.is_dir() {
            return pictures.join("Screenshots");
        }
        let desktop = base.join("Desktop");
        if desktop.is_dir() {
            return desktop;
        }
        return base;
    }
    std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
}

/// Produces a non-colliding file path inside `dir` (appending `_01`, `_02`, ... if taken).
pub fn next_unique_file_path(dir: &Path, stem: &str, ext: &str) -> PathBuf {
    let candidate = dir.join(format!("{stem}.{ext}"));
    if !candidate.exists() {
        return candidate;
    }
    for idx in 1..=999u32 {
        let numbered = dir.join(format!("{stem}_{idx:02}.{ext}"));
        if !numbered.exists() {
            return numbered;
        }
    }
    dir.join(format!("{stem}_extra.{ext}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unique_path_appends_suffix_when_file_exists() {
        let dir = std::env::temp_dir().join("rust_snip_unique_test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create temp test dir");

        let p0 = next_unique_file_path(&dir, "Shot", "png");
        assert_eq!(p0, dir.join("Shot.png"));
        std::fs::write(&p0, b"a").expect("write first");

        let p1 = next_unique_file_path(&dir, "Shot", "png");
        assert_eq!(p1, dir.join("Shot_01.png"));
        std::fs::write(&p1, b"b").expect("write second");

        let p2 = next_unique_file_path(&dir, "Shot", "png");
        assert_eq!(p2, dir.join("Shot_02.png"));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
