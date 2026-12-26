use std::process::Command;
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, RegisterHotKey, UnregisterHotKey, VK_F1, VK_F2,
};
use windows_sys::Win32::UI::Shell::{
    NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIIF_INFO, NIM_ADD, NIM_DELETE, NIM_MODIFY,
    NOTIFYICONDATAW, Shell_NotifyIconW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyIcon, DestroyMenu,
    DestroyWindow, DispatchMessageW, GWLP_USERDATA, GetCursorPos, GetMessageW, GetWindowLongPtrW,
    HICON, KillTimer, MB_ICONINFORMATION, MB_OK, MF_CHECKED, MF_POPUP, MF_SEPARATOR, MF_STRING,
    MF_UNCHECKED, MSG, MessageBoxW, PostMessageW, PostQuitMessage, RegisterClassExW,
    RegisterWindowMessageW, SetForegroundWindow, SetMenuDefaultItem, SetTimer, SetWindowLongPtrW,
    TPM_BOTTOMALIGN, TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTBUTTON, TrackPopupMenu,
    TranslateMessage, WM_APP, WM_CONTEXTMENU, WM_DESTROY, WM_HOTKEY, WM_LBUTTONUP, WM_NCDESTROY,
    WM_NULL, WM_RBUTTONUP, WM_TIMER, WNDCLASSEXW, WS_OVERLAPPEDWINDOW,
};

use crate::capture::CapturedScreen;
use crate::icon::create_tray_icon;
use crate::overlay::{CaptureMode, OverlayOutcome, open_overlay};
use crate::win_util::{copy_to_wide_buf, default_save_dir, ensure_default_save_dir, to_wide};

const TRAY_CLASS_NAME: &str = "RustSnipTrayHostWindowClass";
const TRAY_ICON_ID: u32 = 1;

const HOTKEY_COPY_ID: i32 = 1;
const HOTKEY_SAVE_ID: i32 = 2;

const WM_TRAY_ICON: u32 = WM_APP + 1;
const WM_OVERLAY_CLOSED: u32 = WM_APP + 2;

const TIMER_PENDING_CAPTURE: usize = 100;

const CMD_CAPTURE_COPY: usize = 1001;
const CMD_CAPTURE_SAVE: usize = 1002;
const CMD_CAPTURE_INTERACTIVE: usize = 1003;
const CMD_DELAY_3S_COPY: usize = 1004;
const CMD_DELAY_3S_SAVE: usize = 1005;
const CMD_OPEN_SAVE_DIR: usize = 1006;

const CMD_COPY_HK_ALT_A: usize = 1010;
const CMD_COPY_HK_CTRL_SHIFT_A: usize = 1011;
const CMD_COPY_HK_F1: usize = 1012;

const CMD_SAVE_HK_ALT_S: usize = 1020;
const CMD_SAVE_HK_CTRL_SHIFT_S: usize = 1021;
const CMD_SAVE_HK_F2: usize = 1022;

const CMD_HELP: usize = 1030;
const CMD_EXIT: usize = 1099;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CopyHotkeyPreset {
    AltA,
    CtrlShiftA,
    F1,
}

impl CopyHotkeyPreset {
    const ALL: [Self; 3] = [Self::AltA, Self::CtrlShiftA, Self::F1];

    fn label(self) -> &'static str {
        match self {
            Self::AltA => "Alt+A",
            Self::CtrlShiftA => "Ctrl+Shift+A",
            Self::F1 => "F1",
        }
    }

    fn modifiers_and_vk(self) -> (u32, u32) {
        match self {
            Self::AltA => (MOD_ALT | MOD_NOREPEAT, b'A' as u32),
            Self::CtrlShiftA => (MOD_CONTROL | MOD_SHIFT | MOD_NOREPEAT, b'A' as u32),
            Self::F1 => (MOD_NOREPEAT, VK_F1 as u32),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SaveHotkeyPreset {
    AltS,
    CtrlShiftS,
    F2,
}

impl SaveHotkeyPreset {
    const ALL: [Self; 3] = [Self::AltS, Self::CtrlShiftS, Self::F2];

    fn label(self) -> &'static str {
        match self {
            Self::AltS => "Alt+S",
            Self::CtrlShiftS => "Ctrl+Shift+S",
            Self::F2 => "F2",
        }
    }

    fn modifiers_and_vk(self) -> (u32, u32) {
        match self {
            Self::AltS => (MOD_ALT | MOD_NOREPEAT, b'S' as u32),
            Self::CtrlShiftS => (MOD_CONTROL | MOD_SHIFT | MOD_NOREPEAT, b'S' as u32),
            Self::F2 => (MOD_NOREPEAT, VK_F2 as u32),
        }
    }
}

struct TrayState {
    icon: HICON,
    copy_hotkey: Option<CopyHotkeyPreset>,
    save_hotkey: Option<SaveHotkeyPreset>,
    pending_mode: CaptureMode,
    overlay_hwnd: HWND,
    taskbar_created_msg: u32,
}

impl TrayState {
    fn copy_hk_label(&self) -> &'static str {
        self.copy_hotkey.map(|p| p.label()).unwrap_or("未绑定")
    }

    fn save_hk_label(&self) -> &'static str {
        self.save_hotkey.map(|p| p.label()).unwrap_or("未绑定")
    }

    fn tooltip_text(&self) -> String {
        format!(
            "RustSnip (复制:{} | 保存:{})",
            self.copy_hk_label(),
            self.save_hk_label()
        )
    }

    unsafe fn add_tray_icon(&self, hwnd: HWND) {
        unsafe {
            let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
            nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
            nid.hWnd = hwnd;
            nid.uID = TRAY_ICON_ID;
            nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
            nid.uCallbackMessage = WM_TRAY_ICON;
            nid.hIcon = self.icon;
            copy_to_wide_buf(&self.tooltip_text(), &mut nid.szTip);
            Shell_NotifyIconW(NIM_ADD, &nid);
        }
    }

    unsafe fn update_tooltip(&self, hwnd: HWND) {
        unsafe {
            let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
            nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
            nid.hWnd = hwnd;
            nid.uID = TRAY_ICON_ID;
            nid.uFlags = NIF_TIP;
            copy_to_wide_buf(&self.tooltip_text(), &mut nid.szTip);
            Shell_NotifyIconW(NIM_MODIFY, &nid);
        }
    }

    unsafe fn show_balloon(&self, hwnd: HWND, title: &str, body: &str) {
        unsafe {
            let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
            nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
            nid.hWnd = hwnd;
            nid.uID = TRAY_ICON_ID;
            nid.uFlags = NIF_INFO;
            nid.dwInfoFlags = NIIF_INFO;
            copy_to_wide_buf(title, &mut nid.szInfoTitle);
            copy_to_wide_buf(body, &mut nid.szInfo);
            Shell_NotifyIconW(NIM_MODIFY, &nid);
        }
    }

    unsafe fn remove_tray_icon(&self, hwnd: HWND) {
        unsafe {
            let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
            nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
            nid.hWnd = hwnd;
            nid.uID = TRAY_ICON_ID;
            Shell_NotifyIconW(NIM_DELETE, &nid);
        }
    }

    unsafe fn register_initial_hotkeys(&mut self, hwnd: HWND) {
        for preset in CopyHotkeyPreset::ALL {
            let (mods, vk) = preset.modifiers_and_vk();
            if unsafe { RegisterHotKey(hwnd, HOTKEY_COPY_ID, mods, vk) } != 0 {
                self.copy_hotkey = Some(preset);
                break;
            }
        }
        for preset in SaveHotkeyPreset::ALL {
            let (mods, vk) = preset.modifiers_and_vk();
            if unsafe { RegisterHotKey(hwnd, HOTKEY_SAVE_ID, mods, vk) } != 0 {
                self.save_hotkey = Some(preset);
                break;
            }
        }
    }

    unsafe fn switch_copy_hotkey(&mut self, hwnd: HWND, target: CopyHotkeyPreset) {
        if self.copy_hotkey == Some(target) {
            return;
        }
        let prev = self.copy_hotkey;
        if prev.is_some() {
            unsafe { UnregisterHotKey(hwnd, HOTKEY_COPY_ID) };
        }
        let (mods, vk) = target.modifiers_and_vk();
        if unsafe { RegisterHotKey(hwnd, HOTKEY_COPY_ID, mods, vk) } != 0 {
            self.copy_hotkey = Some(target);
            unsafe {
                self.update_tooltip(hwnd);
                self.show_balloon(
                    hwnd,
                    "复制快捷键已更新",
                    &format!("截图并复制: {}（框选松开即进剪贴板）", target.label()),
                );
            }
        } else {
            if let Some(old) = prev {
                let (om, ovk) = old.modifiers_and_vk();
                if unsafe { RegisterHotKey(hwnd, HOTKEY_COPY_ID, om, ovk) } != 0 {
                    self.copy_hotkey = Some(old);
                } else {
                    self.copy_hotkey = None;
                }
            }
            let msg = to_wide(&format!(
                "无法注册「复制截图」快捷键 {}（可能已被其他程序占用）。",
                target.label()
            ));
            let title = to_wide("RustSnip 快捷键提示");
            unsafe { MessageBoxW(hwnd, msg.as_ptr(), title.as_ptr(), MB_OK | MB_ICONINFORMATION) };
        }
    }

    unsafe fn switch_save_hotkey(&mut self, hwnd: HWND, target: SaveHotkeyPreset) {
        if self.save_hotkey == Some(target) {
            return;
        }
        let prev = self.save_hotkey;
        if prev.is_some() {
            unsafe { UnregisterHotKey(hwnd, HOTKEY_SAVE_ID) };
        }
        let (mods, vk) = target.modifiers_and_vk();
        if unsafe { RegisterHotKey(hwnd, HOTKEY_SAVE_ID, mods, vk) } != 0 {
            self.save_hotkey = Some(target);
            unsafe {
                self.update_tooltip(hwnd);
                self.show_balloon(
                    hwnd,
                    "保存快捷键已更新",
                    &format!("截图并保存 PNG: {}（框选松开即自动保存）", target.label()),
                );
            }
        } else {
            if let Some(old) = prev {
                let (om, ovk) = old.modifiers_and_vk();
                if unsafe { RegisterHotKey(hwnd, HOTKEY_SAVE_ID, om, ovk) } != 0 {
                    self.save_hotkey = Some(old);
                } else {
                    self.save_hotkey = None;
                }
            }
            let msg = to_wide(&format!(
                "无法注册「保存截图」快捷键 {}（可能已被其他程序占用）。",
                target.label()
            ));
            let title = to_wide("RustSnip 快捷键提示");
            unsafe { MessageBoxW(hwnd, msg.as_ptr(), title.as_ptr(), MB_OK | MB_ICONINFORMATION) };
        }
    }

    unsafe fn schedule_capture(&mut self, hwnd: HWND, mode: CaptureMode, delay_ms: u32) {
        self.pending_mode = mode;
        unsafe { SetTimer(hwnd, TIMER_PENDING_CAPTURE, delay_ms, None) };
    }

    fn start_capture(&mut self, tray_hwnd: HWND, mode: CaptureMode) {
        if !self.overlay_hwnd.is_null() {
            unsafe { SetForegroundWindow(self.overlay_hwnd) };
            return;
        }

        let screen = match CapturedScreen::capture_virtual_screen() {
            Ok(s) => s,
            Err(err) => {
                unsafe {
                    self.show_balloon(tray_hwnd, "截图失败", &err);
                }
                return;
            }
        };

        let host_hwnd_raw = tray_hwnd as usize;
        match open_overlay(screen, mode, move |outcome| {
            let payload = Box::into_raw(Box::new(outcome)) as LPARAM;
            unsafe {
                PostMessageW(host_hwnd_raw as HWND, WM_OVERLAY_CLOSED, 0, payload);
            }
        }) {
            Ok(hwnd) => {
                self.overlay_hwnd = hwnd;
            }
            Err(err) => unsafe {
                self.show_balloon(tray_hwnd, "无法打开截图界面", &err);
            },
        }
    }

    unsafe fn open_save_directory(&self, hwnd: HWND) {
        match ensure_default_save_dir() {
            Ok(dir) => {
                let _ = Command::new("explorer.exe").arg(&dir).spawn();
            }
            Err(err) => unsafe {
                self.show_balloon(hwnd, "打开目录失败", &err);
            },
        }
    }

    unsafe fn show_context_menu(&mut self, hwnd: HWND) {
        unsafe {
            let menu = CreatePopupMenu();
            if menu.is_null() {
                return;
            }

            let copy_label = format!("截图并复制 ({})", self.copy_hk_label());
            let save_label = format!("截图并保存 PNG ({})", self.save_hk_label());
            let w_copy = to_wide(&copy_label);
            let w_save = to_wide(&save_label);
            let w_interactive = to_wide("自由框选（微调工具栏 / 另存为 JPG）");
            let w_delay_menu = to_wide("延时 3 秒截图");
            let w_delay_copy = to_wide("延时 3 秒 · 框选并复制");
            let w_delay_save = to_wide("延时 3 秒 · 框选并保存 PNG");
            let w_open_dir = to_wide("打开默认截图目录");
            let w_hotkey_menu = to_wide("快捷键设置");
            let w_copy_hk_menu = to_wide("复制截图快捷键");
            let w_save_hk_menu = to_wide("保存截图快捷键");
            let w_help = to_wide("使用说明");
            let w_exit = to_wide("退出 RustSnip");

            AppendMenuW(menu, MF_STRING, CMD_CAPTURE_COPY, w_copy.as_ptr());
            AppendMenuW(menu, MF_STRING, CMD_CAPTURE_SAVE, w_save.as_ptr());
            AppendMenuW(menu, MF_STRING, CMD_CAPTURE_INTERACTIVE, w_interactive.as_ptr());

            let delay_sub = CreatePopupMenu();
            if !delay_sub.is_null() {
                AppendMenuW(delay_sub, MF_STRING, CMD_DELAY_3S_COPY, w_delay_copy.as_ptr());
                AppendMenuW(delay_sub, MF_STRING, CMD_DELAY_3S_SAVE, w_delay_save.as_ptr());
                AppendMenuW(menu, MF_POPUP, delay_sub as usize, w_delay_menu.as_ptr());
            }

            AppendMenuW(menu, MF_SEPARATOR, 0, null());
            AppendMenuW(menu, MF_STRING, CMD_OPEN_SAVE_DIR, w_open_dir.as_ptr());

            let hotkey_sub = CreatePopupMenu();
            if !hotkey_sub.is_null() {
                let copy_sub = CreatePopupMenu();
                if !copy_sub.is_null() {
                    let copy_presets = [
                        (CopyHotkeyPreset::AltA, CMD_COPY_HK_ALT_A, "Alt + A"),
                        (CopyHotkeyPreset::CtrlShiftA, CMD_COPY_HK_CTRL_SHIFT_A, "Ctrl + Shift + A"),
                        (CopyHotkeyPreset::F1, CMD_COPY_HK_F1, "F1"),
                    ];
                    for (preset, cmd, text) in copy_presets {
                        let flags = MF_STRING
                            | if self.copy_hotkey == Some(preset) {
                                MF_CHECKED
                            } else {
                                MF_UNCHECKED
                            };
                        let w_text = to_wide(text);
                        AppendMenuW(copy_sub, flags, cmd, w_text.as_ptr());
                    }
                    AppendMenuW(hotkey_sub, MF_POPUP, copy_sub as usize, w_copy_hk_menu.as_ptr());
                }

                let save_sub = CreatePopupMenu();
                if !save_sub.is_null() {
                    let save_presets = [
                        (SaveHotkeyPreset::AltS, CMD_SAVE_HK_ALT_S, "Alt + S"),
                        (SaveHotkeyPreset::CtrlShiftS, CMD_SAVE_HK_CTRL_SHIFT_S, "Ctrl + Shift + S"),
                        (SaveHotkeyPreset::F2, CMD_SAVE_HK_F2, "F2"),
                    ];
                    for (preset, cmd, text) in save_presets {
                        let flags = MF_STRING
                            | if self.save_hotkey == Some(preset) {
                                MF_CHECKED
                            } else {
                                MF_UNCHECKED
                            };
                        let w_text = to_wide(text);
                        AppendMenuW(save_sub, flags, cmd, w_text.as_ptr());
                    }
                    AppendMenuW(hotkey_sub, MF_POPUP, save_sub as usize, w_save_hk_menu.as_ptr());
                }

                AppendMenuW(menu, MF_POPUP, hotkey_sub as usize, w_hotkey_menu.as_ptr());
            }

            AppendMenuW(menu, MF_STRING, CMD_HELP, w_help.as_ptr());
            AppendMenuW(menu, MF_SEPARATOR, 0, null());
            AppendMenuW(menu, MF_STRING, CMD_EXIT, w_exit.as_ptr());

            SetMenuDefaultItem(menu, CMD_CAPTURE_COPY as u32, 0);

            let mut pt = POINT { x: 0, y: 0 };
            GetCursorPos(&mut pt);
            SetForegroundWindow(hwnd);
            let selected = TrackPopupMenu(
                menu,
                TPM_RIGHTBUTTON | TPM_BOTTOMALIGN | TPM_RETURNCMD | TPM_NONOTIFY,
                pt.x,
                pt.y,
                0,
                hwnd,
                null(),
            ) as usize;
            PostMessageW(hwnd, WM_NULL, 0, 0);
            DestroyMenu(menu);

            match selected {
                CMD_CAPTURE_COPY => self.schedule_capture(hwnd, CaptureMode::QuickCopy, 150),
                CMD_CAPTURE_SAVE => self.schedule_capture(hwnd, CaptureMode::QuickSave, 150),
                CMD_CAPTURE_INTERACTIVE => {
                    self.schedule_capture(hwnd, CaptureMode::Interactive, 150)
                }
                CMD_DELAY_3S_COPY => {
                    self.show_balloon(hwnd, "延时截图（复制模式）", "3 秒后进入框选，松开即复制到剪贴板...");
                    self.schedule_capture(hwnd, CaptureMode::QuickCopy, 3000);
                }
                CMD_DELAY_3S_SAVE => {
                    self.show_balloon(hwnd, "延时截图（保存模式）", "3 秒后进入框选，松开即自动保存 PNG...");
                    self.schedule_capture(hwnd, CaptureMode::QuickSave, 3000);
                }
                CMD_OPEN_SAVE_DIR => self.open_save_directory(hwnd),
                CMD_COPY_HK_ALT_A => self.switch_copy_hotkey(hwnd, CopyHotkeyPreset::AltA),
                CMD_COPY_HK_CTRL_SHIFT_A => {
                    self.switch_copy_hotkey(hwnd, CopyHotkeyPreset::CtrlShiftA)
                }
                CMD_COPY_HK_F1 => self.switch_copy_hotkey(hwnd, CopyHotkeyPreset::F1),
                CMD_SAVE_HK_ALT_S => self.switch_save_hotkey(hwnd, SaveHotkeyPreset::AltS),
                CMD_SAVE_HK_CTRL_SHIFT_S => {
                    self.switch_save_hotkey(hwnd, SaveHotkeyPreset::CtrlShiftS)
                }
                CMD_SAVE_HK_F2 => self.switch_save_hotkey(hwnd, SaveHotkeyPreset::F2),
                CMD_HELP => show_help_dialog(hwnd, self.copy_hk_label(), self.save_hk_label()),
                CMD_EXIT => {
                    if !self.overlay_hwnd.is_null() {
                        DestroyWindow(self.overlay_hwnd);
                    }
                    DestroyWindow(hwnd);
                }
                _ => {}
            }
        }
    }
}

/// Runs the background system-tray event loop until the user chooses "退出 RustSnip".
pub fn run_tray_app() -> Result<(), String> {
    unsafe {
        let hinstance = GetModuleHandleW(null());
        let class_name = to_wide(TRAY_CLASS_NAME);
        let taskbar_msg_name = to_wide("TaskbarCreated");
        let taskbar_created_msg = RegisterWindowMessageW(taskbar_msg_name.as_ptr());

        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: 0,
            lpfnWndProc: Some(tray_wnd_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinstance,
            hIcon: null_mut(),
            hCursor: null_mut(),
            hbrBackground: null_mut(),
            lpszMenuName: null(),
            lpszClassName: class_name.as_ptr(),
            hIconSm: null_mut(),
        };
        RegisterClassExW(&wc);

        let title = to_wide("RustSnip");
        let hwnd = CreateWindowExW(
            0,
            class_name.as_ptr(),
            title.as_ptr(),
            WS_OVERLAPPEDWINDOW,
            0,
            0,
            0,
            0,
            null_mut(),
            null_mut(),
            hinstance,
            null_mut(),
        );
        if hwnd.is_null() {
            return Err("Failed to create tray host window".to_string());
        }

        let icon = create_tray_icon()?;
        let mut state = Box::new(TrayState {
            icon,
            copy_hotkey: None,
            save_hotkey: None,
            pending_mode: CaptureMode::QuickCopy,
            overlay_hwnd: null_mut(),
            taskbar_created_msg,
        });

        state.register_initial_hotkeys(hwnd);
        state.add_tray_icon(hwnd);

        let startup_msg = format!(
            "复制截图: {} | 保存 PNG: {}\n框选松开即完成，右键托盘可切换快捷键或打开截图目录。",
            state.copy_hk_label(),
            state.save_hk_label()
        );
        state.show_balloon(hwnd, "RustSnip 已启动", &startup_msg);

        let state_ptr = Box::into_raw(state);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, state_ptr as isize);

        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        Ok(())
    }
}

unsafe extern "system" fn tray_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let state_ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut TrayState };
    if state_ptr.is_null() {
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    }
    let state = unsafe { &mut *state_ptr };

    if state.taskbar_created_msg != 0 && msg == state.taskbar_created_msg {
        unsafe { state.add_tray_icon(hwnd) };
        return 0;
    }

    match msg {
        WM_HOTKEY => {
            match wparam as i32 {
                HOTKEY_COPY_ID => state.start_capture(hwnd, CaptureMode::QuickCopy),
                HOTKEY_SAVE_ID => state.start_capture(hwnd, CaptureMode::QuickSave),
                _ => {}
            }
            0
        }
        WM_TIMER => {
            if wparam == TIMER_PENDING_CAPTURE {
                unsafe { KillTimer(hwnd, TIMER_PENDING_CAPTURE) };
                let mode = state.pending_mode;
                state.start_capture(hwnd, mode);
            }
            0
        }
        WM_TRAY_ICON => {
            let event = (lparam & 0xFFFF) as u32;
            match event {
                WM_LBUTTONUP => unsafe {
                    state.schedule_capture(hwnd, CaptureMode::QuickCopy, 100);
                },
                WM_RBUTTONUP | WM_CONTEXTMENU => unsafe {
                    state.show_context_menu(hwnd);
                },
                _ => {}
            }
            0
        }
        WM_OVERLAY_CLOSED => {
            state.overlay_hwnd = null_mut();
            if lparam != 0 {
                let outcome = unsafe { Box::from_raw(lparam as *mut OverlayOutcome) };
                match *outcome {
                    OverlayOutcome::CopiedImage { width, height } => unsafe {
                        state.show_balloon(
                            hwnd,
                            "已复制到剪贴板",
                            &format!("截图尺寸 {} × {} px，可直接 Ctrl+V 粘贴。", width, height),
                        );
                    },
                    OverlayOutcome::SavedFile {
                        path,
                        width,
                        height,
                    } => unsafe {
                        let name = path
                            .file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_else(|| path.to_string_lossy().into_owned());
                        let folder = path
                            .parent()
                            .map(|p| p.to_string_lossy().into_owned())
                            .unwrap_or_default();
                        state.show_balloon(
                            hwnd,
                            "截图已保存",
                            &format!("{} ({} × {} px)\n{}", name, width, height, folder),
                        );
                    },
                    OverlayOutcome::CopiedColor { hex } => unsafe {
                        state.show_balloon(
                            hwnd,
                            "已复制像素色值",
                            &format!("色值 {} 已复制到剪贴板。", hex),
                        );
                    },
                    OverlayOutcome::Cancelled => {}
                }
            }
            0
        }
        WM_DESTROY => {
            unsafe {
                if state.copy_hotkey.is_some() {
                    UnregisterHotKey(hwnd, HOTKEY_COPY_ID);
                }
                if state.save_hotkey.is_some() {
                    UnregisterHotKey(hwnd, HOTKEY_SAVE_ID);
                }
                state.remove_tray_icon(hwnd);
                PostQuitMessage(0);
            }
            0
        }
        WM_NCDESTROY => {
            unsafe {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                let boxed = Box::from_raw(state_ptr);
                if !boxed.icon.is_null() {
                    DestroyIcon(boxed.icon);
                }
            }
            0
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

fn show_help_dialog(owner: HWND, copy_hk: &str, save_hk: &str) {
    let save_dir = default_save_dir();
    let text = format!(
        "RustSnip 原生 Windows 截图工具\n\n\
         • 截图并复制（蓝框）：{copy_hk} — 框选松开鼠标立即复制到剪贴板\n\
         • 截图并保存（绿框）：{save_hk} — 框选松开鼠标立即静默保存 PNG\n\
         • 默认保存目录：{}\n\
         • 全屏一键捕获：进入截图模式后按 Ctrl+A 立刻执行当前模式\n\
         • 自由框选模式：右键托盘 →「自由框选」，支持 8 点缩放、方向键微调及另存为 JPG\n\
         • 屏幕取色：拖拽前按 C 复制鼠标处 #HEX 色值\n\
         • 取消截图：按 Esc 或单击右键退出",
        save_dir.display()
    );
    let w_text = to_wide(&text);
    let w_title = to_wide("RustSnip 使用说明");
    unsafe {
        MessageBoxW(
            owner,
            w_text.as_ptr(),
            w_title.as_ptr(),
            MB_OK | MB_ICONINFORMATION,
        );
    }
}
