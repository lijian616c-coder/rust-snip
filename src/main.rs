#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod capture;
mod clipboard;
mod icon;
mod overlay;
mod tray;
mod win_util;

use std::path::PathBuf;
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE};
use windows_sys::Win32::System::Threading::CreateMutexW;
use windows_sys::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_ICONINFORMATION, MB_OK, MessageBoxW};

use crate::capture::{CapturedScreen, ExportFormat};
use crate::win_util::to_wide;

struct SingleInstanceGuard(HANDLE);

impl Drop for SingleInstanceGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { CloseHandle(self.0) };
        }
    }
}

fn enable_per_monitor_dpi() {
    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
}

fn acquire_single_instance() -> Option<SingleInstanceGuard> {
    let name = to_wide("Local\\RustSnipSingleInstanceMutex");
    unsafe {
        let handle = CreateMutexW(null(), 0, name.as_ptr());
        if handle.is_null() {
            return None;
        }
        if GetLastError() == ERROR_ALREADY_EXISTS {
            CloseHandle(handle);
            return None;
        }
        Some(SingleInstanceGuard(handle))
    }
}

fn run_cli_capture(out_path: PathBuf) -> Result<(), String> {
    let screen = CapturedScreen::capture_virtual_screen()?;
    let full = screen.as_full_image();
    let fmt = ExportFormat::from_path(&out_path, false);
    full.save_to_file(&out_path, fmt)?;
    println!(
        "Captured {}x{} (origin {},{}) -> {}",
        screen.width,
        screen.height,
        screen.origin_x,
        screen.origin_y,
        out_path.display()
    );
    Ok(())
}

fn main() {
    enable_per_monitor_dpi();

    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Some(first) = args.first().map(|s| s.as_str()) {
        match first {
            "--help" | "-h" => {
                println!("RustSnip - Lightweight Native Windows Screenshot Tool");
                println!("Usage:");
                println!("  rust-snip                       Launch system tray app (default)");
                println!("  rust-snip --capture-out <PATH>  Capture full virtual screen to PNG/JPG");
                println!("  rust-snip --check-screen        Print detected virtual screen geometry");
                return;
            }
            "--check-screen" => {
                match CapturedScreen::capture_virtual_screen() {
                    Ok(screen) => {
                        println!(
                            "VirtualScreen origin=({},{}) size={}x{} bytes={}",
                            screen.origin_x,
                            screen.origin_y,
                            screen.width,
                            screen.height,
                            screen.bgra.len()
                        );
                    }
                    Err(err) => {
                        eprintln!("Screen capture check failed: {err}");
                        std::process::exit(1);
                    }
                }
                return;
            }
            "--capture-out" => {
                let Some(path) = args.get(1) else {
                    eprintln!("Missing output path after --capture-out");
                    std::process::exit(2);
                };
                if let Err(err) = run_cli_capture(PathBuf::from(path)) {
                    eprintln!("Capture failed: {err}");
                    std::process::exit(1);
                }
                return;
            }
            _ => {}
        }
    }

    let _guard = match acquire_single_instance() {
        Some(g) => g,
        None => {
            let msg = to_wide("RustSnip 已在系统托盘中运行，可直接按快捷键或点击右下角托盘图标截图。");
            let title = to_wide("RustSnip");
            unsafe { MessageBoxW(null_mut(), msg.as_ptr(), title.as_ptr(), MB_OK | MB_ICONINFORMATION) };
            return;
        }
    };

    if let Err(err) = tray::run_tray_app() {
        let msg = to_wide(&format!("RustSnip 启动失败:\n{err}"));
        let title = to_wide("RustSnip 错误");
        unsafe { MessageBoxW(null_mut(), msg.as_ptr(), title.as_ptr(), MB_OK | MB_ICONERROR) };
        std::process::exit(1);
    }
}
