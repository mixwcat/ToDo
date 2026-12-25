use std::cell::RefCell;
use std::collections::HashSet;
use std::ffi::OsStr;
use std::fs;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::ptr::null;
use std::sync::OnceLock;
use std::thread;
use std::time::Duration;

use base64::Engine;
use regex::Regex;
use windows::core::{HSTRING, PCWSTR, PWSTR};
use windows::Win32::Foundation::{
    GetLastError, LocalFree, ERROR_ALREADY_EXISTS, HANDLE, HGLOBAL, HLOCAL, HWND, LPARAM, LRESULT,
    POINT, RECT, WPARAM,
};
use windows::Win32::Graphics::Dwm::DwmSetWindowAttribute;
use windows::Win32::Graphics::Gdi::{
    CreateFontW, CreateSolidBrush, DeleteObject, DrawTextW, FillRect, GetMonitorInfoW,
    MonitorFromWindow, SelectObject, SetBkMode, SetTextColor, DT_LEFT, DT_SINGLELINE, DT_VCENTER,
    HFONT, MONITORINFO, MONITOR_DEFAULTTONEAREST, TRANSPARENT,
};
use windows::Win32::Graphics::Imaging::{
    GUID_ContainerFormatPng, GUID_WICPixelFormat32bppBGRA, WICBitmapDitherTypeNone,
    WICBitmapEncoderNoCache, WICBitmapPaletteTypeMedianCut, WICDecodeMetadataCacheOnLoad,
};
use windows::Win32::Security::Cryptography::{
    CryptProtectData, CryptUnprotectData, CRYPT_INTEGER_BLOB,
};
use windows::Win32::System::Com::StructuredStorage::{
    CreateStreamOnHGlobal, GetHGlobalFromStream,
};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, IsClipboardFormatAvailable, OpenClipboard,
    RegisterClipboardFormatW, SetClipboardData,
};
use windows::Win32::System::Memory::{
    GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE,
};
use windows::Win32::System::Ole::{CF_DIB, CF_HDROP, CF_UNICODETEXT};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::Controls::Dialogs::{
    GetOpenFileNameW, GetSaveFileNameW, OFN_FILEMUSTEXIST, OFN_NOCHANGEDIR, OFN_OVERWRITEPROMPT,
    OFN_PATHMUSTEXIST, OPENFILENAMEW,
};
use windows::Win32::UI::Controls::{DRAWITEMSTRUCT, MEASUREITEMSTRUCT, ODS_DISABLED, ODS_SELECTED};
use windows::Win32::UI::HiDpi::{AdjustWindowRectExForDpi, GetDpiForWindow};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, RegisterHotKey, UnregisterHotKey, HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL,
    MOD_NOREPEAT, MOD_SHIFT, MOD_WIN, VK_CONTROL, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT,
};
use windows::Win32::UI::Shell::{
    DragQueryFileW, ShellExecuteW, Shell_NotifyIconW, HDROP, NIF_ICON, NIF_MESSAGE, NIF_TIP,
    NIM_ADD, NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, DestroyIcon, DestroyMenu, FindWindowW, GetCursorPos,
    GetSystemMetrics, LoadImageW, PostMessageW, RegisterWindowMessageW, SetForegroundWindow,
    ShowWindow, SystemParametersInfoW, TrackPopupMenu, HICON, IMAGE_ICON, LR_LOADFROMFILE,
    MF_DISABLED, MF_GRAYED, MF_OWNERDRAW, MF_SEPARATOR, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN,
    SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, SPI_GETWORKAREA, SW_RESTORE, SW_SHOW,
    SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, TPM_BOTTOMALIGN, TPM_LEFTALIGN, TPM_RETURNCMD,
    TPM_TOPALIGN, WINDOW_EX_STYLE, WINDOW_STYLE, WM_DRAWITEM, WM_MEASUREITEM,
};

use crate::core::storage::resolve_asset_path;
use crate::core::strings::t;
use crate::d2d::{dpi_scale, D2dShared, Palette};

pub const HOTKEY_ID: i32 = 0x2F02;
pub const WM_TRAY_CALLBACK: u32 = 0x8000 + 42;
pub const CMD_TRAY_RESTORE: usize = 1001;
pub const CMD_TRAY_EXIT: usize = 1002;

pub fn to_wide(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(Some(0)).collect()
}

pub struct SingleInstance {
    _handle: HANDLE,
}

impl SingleInstance {
    pub fn acquire() -> Option<Self> {
        let user = std::env::var("USERNAME").unwrap_or_else(|_| "user".into());
        let name = HSTRING::from(format!("Local\\YijianTodo-{user}"));
        let handle = unsafe { CreateMutexW(None, true, &name) }.ok()?;
        if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
            return None;
        }
        Some(Self { _handle: handle })
    }
}

pub fn activate_msg() -> u32 {
    static MSG: OnceLock<u32> = OnceLock::new();
    *MSG.get_or_init(|| {
        let s = HSTRING::from("YijianTodo.Activate.v1");
        unsafe { RegisterWindowMessageW(&s) }
    })
}

pub fn open_note_msg() -> u32 {
    static MSG: OnceLock<u32> = OnceLock::new();
    *MSG.get_or_init(|| {
        let s = HSTRING::from("YijianTodo.OpenNote.v1");
        unsafe { RegisterWindowMessageW(&s) }
    })
}

pub fn taskbar_created_msg() -> u32 {
    static MSG: OnceLock<u32> = OnceLock::new();
    *MSG.get_or_init(|| {
        let s = HSTRING::from("TaskbarCreated");
        unsafe { RegisterWindowMessageW(&s) }
    })
}

pub fn activate_existing(open_note: bool) {
    for title in ["一件 Todo", "Yijian Todo"] {
        let w = HSTRING::from(title);
        if let Ok(hwnd) = unsafe { FindWindowW(None, &w) } {
            if !hwnd.0.is_null() {
                let msg = if open_note {
                    open_note_msg()
                } else {
                    activate_msg()
                };
                unsafe {
                    let _ = PostMessageW(hwnd, msg, WPARAM(0), LPARAM(0));
                }
                return;
            }
        }
    }
}

pub fn round_window(hwnd: HWND) {
    if hwnd.0.is_null() {
        return;
    }
    let preference: i32 = 2; // DWMWCP_ROUND
    unsafe {
        let _ = DwmSetWindowAttribute(
            hwnd,
            windows::Win32::Graphics::Dwm::DWMWINDOWATTRIBUTE(33),
            &preference as *const i32 as *const _,
            std::mem::size_of::<i32>() as u32,
        );
    }
}

pub fn work_area_for_hwnd(hwnd: HWND) -> RECT {
    let mut mi = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    unsafe {
        let mon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        if GetMonitorInfoW(mon, &mut mi).as_bool() {
            return mi.rcWork;
        }
    }
    primary_work_area()
}

pub fn primary_work_area() -> RECT {
    let mut rc = RECT {
        left: 0,
        top: 0,
        right: 1920,
        bottom: 1040,
    };
    unsafe {
        let _ = SystemParametersInfoW(
            SPI_GETWORKAREA,
            0,
            Some(&mut rc as *mut RECT as *mut _),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        );
    }
    rc
}

pub fn virtual_screen_rect() -> RECT {
    unsafe {
        let x = GetSystemMetrics(SM_XVIRTUALSCREEN);
        let y = GetSystemMetrics(SM_YVIRTUALSCREEN);
        let w = GetSystemMetrics(SM_CXVIRTUALSCREEN);
        let h = GetSystemMetrics(SM_CYVIRTUALSCREEN);
        if w > 0 && h > 0 {
            RECT {
                left: x,
                top: y,
                right: x + w,
                bottom: y + h,
            }
        } else {
            primary_work_area()
        }
    }
}

pub fn adjust_window_size_for_client(
    hwnd: HWND,
    style: WINDOW_STYLE,
    ex_style: WINDOW_EX_STYLE,
    client_w: i32,
    client_h: i32,
) -> (i32, i32) {
    let mut rc = RECT {
        left: 0,
        top: 0,
        right: client_w,
        bottom: client_h,
    };
    let dpi = unsafe {
        let d = GetDpiForWindow(hwnd);
        if d == 0 { 96 } else { d }
    };
    unsafe {
        let _ = AdjustWindowRectExForDpi(&mut rc, style, false, ex_style, dpi);
    }
    (rc.right - rc.left, rc.bottom - rc.top)
}

pub fn show_and_restore(hwnd: HWND) {
    if hwnd.0.is_null() {
        return;
    }
    unsafe {
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = ShowWindow(hwnd, SW_RESTORE);
        let _ = SetForegroundWindow(hwnd);
    }
}

pub fn open_path_in_shell(path: &Path) -> Result<(), String> {
    let op = HSTRING::from("open");
    let file = HSTRING::from(path.to_string_lossy().as_ref());
    let res = unsafe { ShellExecuteW(None, &op, &file, None, None, SW_SHOW) };
    if (res.0 as isize) <= 32 {
        return Err(format!("ShellExecuteW failed ({:?})", res.0));
    }
    Ok(())
}

pub fn create_ui_font(hwnd: HWND, dip_size: f32) -> HFONT {
    let px = -(dip_size * dpi_scale(hwnd)).round() as i32;
    let face = HSTRING::from("Microsoft YaHei UI");
    unsafe {
        CreateFontW(
            px,
            0,
            0,
            0,
            400,
            0,
            0,
            0,
            1,
            0,
            0,
            5,
            0,
            &face,
        )
    }
}

pub fn copy_text_to_clipboard(hwnd: HWND, text: &str) {
    let wide = to_wide(text);
    let byte_len = wide.len() * 2;
    unsafe {
        if OpenClipboard(hwnd).is_err() {
            return;
        }
        let _ = EmptyClipboard();
        if let Ok(hmem) = GlobalAlloc(GMEM_MOVEABLE, byte_len) {
            let ptr = GlobalLock(hmem);
            if !ptr.is_null() {
                std::ptr::copy_nonoverlapping(wide.as_ptr(), ptr as *mut u16, wide.len());
                let _ = GlobalUnlock(hmem);
                let _ = SetClipboardData(CF_UNICODETEXT.0 as u32, HANDLE(hmem.0));
            }
        }
        let _ = CloseClipboard();
    }
}

pub fn clipboard_has_text() -> bool {
    unsafe { IsClipboardFormatAvailable(CF_UNICODETEXT.0 as u32).is_ok() }
}

// --- Themed Owner-Drawn Popup Menu ---

#[derive(Clone)]
pub enum MenuEntry {
    Separator,
    Item {
        id: usize,
        icon: String,
        label: String,
        destructive: bool,
        disabled: bool,
    },
}

struct ActiveMenuCtx {
    palette: Palette,
    scale: f32,
    font: HFONT,
    entries: Vec<MenuEntry>,
}

thread_local! {
    static ACTIVE_MENU: RefCell<Option<ActiveMenuCtx>> = const { RefCell::new(None) };
}

pub fn show_themed_popup_menu(
    hwnd: HWND,
    palette: Palette,
    x: i32,
    y: i32,
    bottom_align: bool,
    entries: Vec<MenuEntry>,
) -> Option<usize> {
    let scale = dpi_scale(hwnd);
    let font = create_ui_font(hwnd, 12.0);

    struct Guard {
        font: HFONT,
    }
    impl Drop for Guard {
        fn drop(&mut self) {
            ACTIVE_MENU.with(|c| *c.borrow_mut() = None);
            unsafe {
                if !self.font.0.is_null() {
                    let _ = DeleteObject(self.font);
                }
            }
        }
    }
    let _guard = Guard { font };

    ACTIVE_MENU.with(|c| {
        *c.borrow_mut() = Some(ActiveMenuCtx {
            palette,
            scale,
            font,
            entries: entries.clone(),
        });
    });

    unsafe {
        let menu = CreatePopupMenu().ok()?;
        for (idx, entry) in entries.iter().enumerate() {
            match entry {
                MenuEntry::Separator => {
                    let _ = AppendMenuW(menu, MF_SEPARATOR | MF_OWNERDRAW, 0, windows::core::PCWSTR(idx as *const u16));
                }
                MenuEntry::Item { id, disabled, .. } => {
                    let mut flags = MF_OWNERDRAW;
                    if *disabled {
                        flags |= MF_DISABLED | MF_GRAYED;
                    }
                    let _ = AppendMenuW(menu, flags, *id, windows::core::PCWSTR(idx as *const u16));
                }
            }
        }
        let _ = SetForegroundWindow(hwnd);
        let align = if bottom_align {
            TPM_LEFTALIGN | TPM_BOTTOMALIGN | TPM_RETURNCMD
        } else {
            TPM_LEFTALIGN | TPM_TOPALIGN | TPM_RETURNCMD
        };
        let cmd = TrackPopupMenu(menu, align, x, y, 0, hwnd, None);
        let _ = DestroyMenu(menu);
        if cmd.0 != 0 {
            Some(cmd.0 as usize)
        } else {
            None
        }
    }
}

pub fn handle_themed_menu_msg(msg: u32, lparam: LPARAM) -> Option<LRESULT> {
    if msg != WM_MEASUREITEM && msg != WM_DRAWITEM {
        return None;
    }
    ACTIVE_MENU.with(|cell| {
        let borrow = cell.borrow();
        let ctx = borrow.as_ref()?;
        unsafe {
            if msg == WM_MEASUREITEM {
                let mis = &mut *(lparam.0 as *mut MEASUREITEMSTRUCT);
                let idx = mis.itemData;
                let entry = ctx.entries.get(idx)?;
                match entry {
                    MenuEntry::Separator => {
                        mis.itemWidth = (180.0 * ctx.scale).round() as u32;
                        mis.itemHeight = (9.0 * ctx.scale).round() as u32;
                    }
                    MenuEntry::Item { label, .. } => {
                        let est = ((label.chars().count() as f32) * 14.0 + 64.0)
                            .clamp(178.0, 280.0);
                        mis.itemWidth = (est * ctx.scale).round() as u32;
                        mis.itemHeight = (34.0 * ctx.scale).round() as u32;
                    }
                }
                return Some(LRESULT(1));
            }

            if msg == WM_DRAWITEM {
                let dis = &*(lparam.0 as *const DRAWITEMSTRUCT);
                let idx = dis.itemData;
                let entry = ctx.entries.get(idx)?;
                let hdc = dis.hDC;
                let rc = dis.rcItem;

                let bg_brush = CreateSolidBrush(ctx.palette.card.colorref());
                FillRect(hdc, &rc, bg_brush);
                let _ = DeleteObject(bg_brush);

                match entry {
                    MenuEntry::Separator => {
                        let line_brush = CreateSolidBrush(ctx.palette.line.colorref());
                        let mid = (rc.top + rc.bottom) / 2;
                        let line_rc = RECT {
                            left: rc.left + (10.0 * ctx.scale).round() as i32,
                            top: mid,
                            right: rc.right - (10.0 * ctx.scale).round() as i32,
                            bottom: mid + 1,
                        };
                        FillRect(hdc, &line_rc, line_brush);
                        let _ = DeleteObject(line_brush);
                    }
                    MenuEntry::Item {
                        icon,
                        label,
                        destructive,
                        disabled,
                        ..
                    } => {
                        let selected = (dis.itemState.0 & ODS_SELECTED.0) != 0
                            && (dis.itemState.0 & ODS_DISABLED.0) == 0
                            && !*disabled;
                        if selected {
                            let pad = (4.0 * ctx.scale).round() as i32;
                            let hl_rc = RECT {
                                left: rc.left + pad,
                                top: rc.top + (2.0 * ctx.scale).round() as i32,
                                right: rc.right - pad,
                                bottom: rc.bottom - (2.0 * ctx.scale).round() as i32,
                            };
                            let soft_brush = CreateSolidBrush(ctx.palette.soft.colorref());
                            FillRect(hdc, &hl_rc, soft_brush);
                            let _ = DeleteObject(soft_brush);
                        }

                        let color = if *disabled {
                            ctx.palette.muted
                        } else if *destructive {
                            ctx.palette.danger
                        } else if selected {
                            ctx.palette.accent
                        } else {
                            ctx.palette.fg
                        };
                        SetBkMode(hdc, TRANSPARENT);
                        SetTextColor(hdc, color.colorref());
                        let old_font = SelectObject(hdc, ctx.font);

                        let mut icon_rc = RECT {
                            left: rc.left + (12.0 * ctx.scale).round() as i32,
                            top: rc.top,
                            right: rc.left + (36.0 * ctx.scale).round() as i32,
                            bottom: rc.bottom,
                        };
                        let mut icon_w = to_wide(icon);
                        DrawTextW(hdc, &mut icon_w, &mut icon_rc, DT_LEFT | DT_VCENTER | DT_SINGLELINE);

                        let mut lbl_rc = RECT {
                            left: rc.left + (36.0 * ctx.scale).round() as i32,
                            top: rc.top,
                            right: rc.right - (12.0 * ctx.scale).round() as i32,
                            bottom: rc.bottom,
                        };
                        let mut lbl_w = to_wide(label);
                        DrawTextW(hdc, &mut lbl_w, &mut lbl_rc, DT_LEFT | DT_VCENTER | DT_SINGLELINE);

                        SelectObject(hdc, old_font);
                    }
                }
                return Some(LRESULT(1));
            }
            None
        }
    })
}

// --- Native File Dialogs ---

pub fn save_file_dialog(
    hwnd: HWND,
    title: &str,
    filter_desc: &str,
    ext: &str,
    default_name: &str,
) -> Option<PathBuf> {
    let mut filter = Vec::new();
    filter.extend(OsStr::new(filter_desc).encode_wide());
    filter.push(0);
    filter.extend(OsStr::new(&format!("*.{ext}")).encode_wide());
    filter.push(0);
    filter.push(0);

    let mut file_buf = vec![0u16; 1024];
    for (dst, src) in file_buf
        .iter_mut()
        .zip(OsStr::new(default_name).encode_wide())
    {
        *dst = src;
    }
    let title_w = to_wide(title);
    let ext_w = to_wide(ext);

    let mut ofn = OPENFILENAMEW {
        lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: hwnd,
        lpstrFilter: PCWSTR(filter.as_ptr()),
        lpstrFile: PWSTR(file_buf.as_mut_ptr()),
        nMaxFile: file_buf.len() as u32,
        lpstrTitle: PCWSTR(title_w.as_ptr()),
        lpstrDefExt: PCWSTR(ext_w.as_ptr()),
        Flags: OFN_OVERWRITEPROMPT | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR,
        ..Default::default()
    };

    if unsafe { GetSaveFileNameW(&mut ofn) }.as_bool() {
        let len = file_buf.iter().position(|&c| c == 0).unwrap_or(file_buf.len());
        Some(PathBuf::from(String::from_utf16_lossy(&file_buf[..len])))
    } else {
        None
    }
}

pub fn open_file_dialog(hwnd: HWND, title: &str, filter_desc: &str, ext: &str) -> Option<PathBuf> {
    let mut filter = Vec::new();
    filter.extend(OsStr::new(filter_desc).encode_wide());
    filter.push(0);
    filter.extend(OsStr::new(&format!("*.{ext}")).encode_wide());
    filter.push(0);
    filter.push(0);

    let mut file_buf = vec![0u16; 1024];
    let title_w = to_wide(title);

    let mut ofn = OPENFILENAMEW {
        lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: hwnd,
        lpstrFilter: PCWSTR(filter.as_ptr()),
        lpstrFile: PWSTR(file_buf.as_mut_ptr()),
        nMaxFile: file_buf.len() as u32,
        lpstrTitle: PCWSTR(title_w.as_ptr()),
        Flags: OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR,
        ..Default::default()
    };

    if unsafe { GetOpenFileNameW(&mut ofn) }.as_bool() {
        let len = file_buf.iter().position(|&c| c == 0).unwrap_or(file_buf.len());
        Some(PathBuf::from(String::from_utf16_lossy(&file_buf[..len])))
    } else {
        None
    }
}

// --- DPAPI SecretStore ---

fn dpapi_transform(bytes: &[u8], protect: bool) -> Result<Vec<u8>, String> {
    let mut input_buf = bytes.to_vec();
    let input = CRYPT_INTEGER_BLOB {
        cbData: input_buf.len() as u32,
        pbData: input_buf.as_mut_ptr(),
    };
    let mut output = CRYPT_INTEGER_BLOB::default();
    let desc = HSTRING::from("一件 Todo API Key");
    let res = unsafe {
        if protect {
            CryptProtectData(&input, &desc, None, None, None, 1, &mut output)
        } else {
            CryptUnprotectData(&input, None, None, None, None, 1, &mut output)
        }
    };
    for b in &mut input_buf {
        *b = 0;
    }
    if res.is_err() {
        return Err(t("无法访问 Windows 加密存储。"));
    }
    let out_bytes =
        unsafe { std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec() };
    unsafe {
        if !output.pbData.is_null() {
            let _ = LocalFree(hlocal_from(output.pbData as _));
        }
    }
    Ok(out_bytes)
}

fn hlocal_from(p: *mut core::ffi::c_void) -> HLOCAL {
    HLOCAL(p)
}

pub fn read_secret(root: &Path) -> String {
    let path = root.join("key.dpapi");
    let Ok(bytes) = fs::read(path) else {
        return String::new();
    };
    match dpapi_transform(&bytes, false) {
        Ok(plain) => String::from_utf8(plain).unwrap_or_default(),
        Err(_) => String::new(),
    }
}

pub fn save_secret(root: &Path, key: &str, remember: bool) -> Result<(), String> {
    fs::create_dir_all(root).map_err(|e| e.to_string())?;
    let path = root.join("key.dpapi");
    if remember && !key.is_empty() {
        let encrypted = dpapi_transform(key.as_bytes(), true)?;
        let temp = root.join("key.dpapi.tmp");
        fs::write(&temp, encrypted).map_err(|e| e.to_string())?;
        fs::rename(&temp, &path).map_err(|e| e.to_string())?;
    } else if path.exists() {
        let _ = fs::remove_file(&path);
    }
    Ok(())
}

// --- Global Hotkey ---

pub fn parse_shortcut(text: &str) -> Option<(HOT_KEY_MODIFIERS, u32)> {
    let s = if text.trim().is_empty() {
        "F2"
    } else {
        text.trim()
    };
    let mut mods = MOD_NOREPEAT;
    let mut vk: Option<u32> = None;
    for part in s.split('+').map(|p| p.trim()).filter(|p| !p.is_empty()) {
        match part.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => mods |= MOD_CONTROL,
            "alt" => mods |= MOD_ALT,
            "shift" => mods |= MOD_SHIFT,
            "win" | "meta" | "windows" => mods |= MOD_WIN,
            "`" | "oem3" => vk = Some(0xC0),
            "-" | "oemminus" => vk = Some(0xBD),
            "=" | "oemplus" => vk = Some(0xBB),
            "[" | "oemopenbrackets" => vk = Some(0xDB),
            "]" | "oemclosebrackets" => vk = Some(0xDD),
            "\\" | "oem5" => vk = Some(0xDC),
            ";" | "oem1" => vk = Some(0xBA),
            "'" | "oem7" => vk = Some(0xDE),
            "," | "oemcomma" => vk = Some(0xBC),
            "." | "oemperiod" => vk = Some(0xBE),
            "/" | "oem2" => vk = Some(0xBF),
            "space" => vk = Some(0x20),
            "enter" | "return" => vk = Some(0x0D),
            "tab" => vk = Some(0x09),
            "back" | "backspace" => vk = Some(0x08),
            "insert" => vk = Some(0x2D),
            "delete" => vk = Some(0x2E),
            "home" => vk = Some(0x24),
            "end" => vk = Some(0x23),
            "pageup" | "prior" => vk = Some(0x21),
            "pagedown" | "next" => vk = Some(0x22),
            "up" => vk = Some(0x26),
            "down" => vk = Some(0x28),
            "left" => vk = Some(0x25),
            "right" => vk = Some(0x27),
            other => {
                if let Some(rest) = other.strip_prefix('f') {
                    if let Ok(n) = rest.parse::<u32>() {
                        if (1..=24).contains(&n) {
                            vk = Some(0x6F + n);
                        }
                    }
                } else if other.len() == 1 {
                    let ch = other.as_bytes()[0];
                    if ch.is_ascii_alphanumeric() {
                        vk = Some(ch.to_ascii_uppercase() as u32);
                    }
                }
            }
        }
    }
    vk.map(|v| (mods, v))
}

pub fn update_global_hotkey(hwnd: HWND, shortcut: &str) {
    if hwnd.0.is_null() {
        return;
    }
    unsafe {
        let _ = UnregisterHotKey(hwnd, HOTKEY_ID);
    }
    if let Some((mods, vk)) = parse_shortcut(shortcut) {
        unsafe {
            let _ = RegisterHotKey(hwnd, HOTKEY_ID, mods, vk);
        }
    }
}

pub fn unregister_global_hotkey(hwnd: HWND) {
    if !hwnd.0.is_null() {
        unsafe {
            let _ = UnregisterHotKey(hwnd, HOTKEY_ID);
        }
    }
}

pub fn current_modifiers_mask() -> u32 {
    let mut m = 0u32;
    unsafe {
        if GetKeyState(VK_CONTROL.0 as i32) < 0 {
            m |= 1;
        }
        if GetKeyState(VK_MENU.0 as i32) < 0 {
            m |= 2;
        }
        if GetKeyState(VK_SHIFT.0 as i32) < 0 {
            m |= 4;
        }
        if GetKeyState(VK_LWIN.0 as i32) < 0 || GetKeyState(VK_RWIN.0 as i32) < 0 {
            m |= 8;
        }
    }
    m
}

pub fn matches_shortcut_vk(shortcut: &str, vk: u32) -> bool {
    let Some((mods, target_vk)) = parse_shortcut(shortcut) else {
        return vk == 0x71 && current_modifiers_mask() == 0;
    };
    if vk != target_vk {
        return false;
    }
    let mut expected = 0u32;
    if (mods & MOD_CONTROL) != HOT_KEY_MODIFIERS(0) {
        expected |= 1;
    }
    if (mods & MOD_ALT) != HOT_KEY_MODIFIERS(0) {
        expected |= 2;
    }
    if (mods & MOD_SHIFT) != HOT_KEY_MODIFIERS(0) {
        expected |= 4;
    }
    if (mods & MOD_WIN) != HOT_KEY_MODIFIERS(0) {
        expected |= 8;
    }
    current_modifiers_mask() == expected
}

pub fn format_shortcut_from_vk(vk: u32) -> Option<String> {
    if matches!(
        vk as u16,
        0 | 0x10 | 0x11 | 0x12 | 0x5B | 0x5C | 0xA0..=0xA5 | 0x1B | 0x09 | 0xE5
    ) {
        return None;
    }
    let key_name = match vk {
        0xC0 => "`".to_string(),
        0xBD => "-".to_string(),
        0xBB => "=".to_string(),
        0xDB => "[".to_string(),
        0xDD => "]".to_string(),
        0xDC => "\\".to_string(),
        0xBA => ";".to_string(),
        0xDE => "'".to_string(),
        0xBC => ",".to_string(),
        0xBE => ".".to_string(),
        0xBF => "/".to_string(),
        0x08 => "Backspace".to_string(),
        0x20 => "Space".to_string(),
        0x0D => "Enter".to_string(),
        0x2D => "Insert".to_string(),
        0x2E => "Delete".to_string(),
        0x24 => "Home".to_string(),
        0x23 => "End".to_string(),
        0x21 => "PageUp".to_string(),
        0x22 => "PageDown".to_string(),
        0x26 => "Up".to_string(),
        0x28 => "Down".to_string(),
        0x25 => "Left".to_string(),
        0x27 => "Right".to_string(),
        0x70..=0x87 => format!("F{}", vk - 0x6F),
        0x30..=0x39 | 0x41..=0x5A => (vk as u8 as char).to_string(),
        _ => return None,
    };
    let mut parts = Vec::new();
    let m = current_modifiers_mask();
    if (m & 1) != 0 {
        parts.push("Ctrl".to_string());
    }
    if (m & 2) != 0 {
        parts.push("Alt".to_string());
    }
    if (m & 4) != 0 {
        parts.push("Shift".to_string());
    }
    if (m & 8) != 0 {
        parts.push("Win".to_string());
    }
    parts.push(key_name);
    Some(parts.join("+"))
}

// --- Tray Icon ---

pub struct TrayIcon {
    hwnd: HWND,
    icon: HICON,
    pub available: bool,
}

impl TrayIcon {
    pub fn new(hwnd: HWND) -> Self {
        let icon = resolve_asset_path("app.ico")
            .and_then(|p| {
                let w = HSTRING::from(p.to_string_lossy().as_ref());
                unsafe { LoadImageW(None, &w, IMAGE_ICON, 32, 32, LR_LOADFROMFILE) }
                    .ok()
                    .map(|h| HICON(h.0))
            })
            .unwrap_or_default();
        let mut tray = Self {
            hwnd,
            icon,
            available: false,
        };
        tray.add();
        tray
    }

    fn make_data(&self) -> NOTIFYICONDATAW {
        let mut data = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.hwnd,
            uID: 1,
            uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
            uCallbackMessage: WM_TRAY_CALLBACK,
            hIcon: self.icon,
            ..Default::default()
        };
        let tip = t("一件 Todo · 点击打开，右键查看菜单");
        for (dst, src) in data
            .szTip
            .iter_mut()
            .zip(OsStr::new(&tip).encode_wide().take(127))
        {
            *dst = src;
        }
        data
    }

    pub fn add(&mut self) {
        if self.icon.0.is_null() {
            return;
        }
        let data = self.make_data();
        self.available = unsafe { Shell_NotifyIconW(NIM_ADD, &data) }.as_bool();
    }

    pub fn update_language(&self) {
        if !self.available {
            return;
        }
        let data = self.make_data();
        unsafe {
            let _ = Shell_NotifyIconW(NIM_MODIFY, &data);
        }
    }

    pub fn show_menu(&self, palette: Palette) -> Option<usize> {
        let mut pt = POINT::default();
        unsafe {
            let _ = GetCursorPos(&mut pt);
        }
        show_themed_popup_menu(
            self.hwnd,
            palette,
            pt.x,
            pt.y,
            true,
            vec![
                MenuEntry::Item {
                    id: CMD_TRAY_RESTORE,
                    icon: "↗".to_string(),
                    label: t("打开一件 Todo"),
                    destructive: false,
                    disabled: false,
                },
                MenuEntry::Separator,
                MenuEntry::Item {
                    id: CMD_TRAY_EXIT,
                    icon: "×".to_string(),
                    label: t("退出程序"),
                    destructive: true,
                    disabled: false,
                },
            ],
        )
    }
}

impl Drop for TrayIcon {
    fn drop(&mut self) {
        if self.available {
            let data = self.make_data();
            unsafe {
                let _ = Shell_NotifyIconW(NIM_DELETE, &data);
            }
            self.available = false;
        }
        if !self.icon.0.is_null() {
            unsafe {
                let _ = DestroyIcon(self.icon);
            }
            self.icon = HICON::default();
        }
    }
}

// --- Clipboard Image Extraction (WIC-backed, zero extra crate) ---

pub enum ClipboardImageResult {
    Found(Vec<(Vec<u8>, String)>),
    Empty,
}

fn is_image_ext(path: &Path) -> bool {
    matches!(
        path.extension()
            .and_then(|e| e.to_str())
            .map(|s| s.to_ascii_lowercase())
            .as_deref(),
        Some("png" | "jpg" | "jpeg" | "bmp" | "gif" | "webp")
    )
}

pub fn read_clipboard_images(d2d: &D2dShared) -> Result<ClipboardImageResult, String> {
    let mut opened = false;
    for _ in 0..3 {
        if unsafe { OpenClipboard(None) }.is_ok() {
            opened = true;
            break;
        }
        thread::sleep(Duration::from_millis(25));
    }
    if !opened {
        return Ok(ClipboardImageResult::Empty);
    }
    struct Guard;
    impl Drop for Guard {
        fn drop(&mut self) {
            unsafe {
                let _ = CloseClipboard();
            }
        }
    }
    let _guard = Guard;

    // 1. CF_HDROP
    if unsafe { IsClipboardFormatAvailable(CF_HDROP.0 as u32) }.is_ok() {
        if let Ok(hdrop) = unsafe { GetClipboardData(CF_HDROP.0 as u32) } {
            let hd = HDROP(hdrop.0);
            let count = unsafe { DragQueryFileW(hd, u32::MAX, None) };
            let mut seen = HashSet::new();
            let mut items = Vec::new();
            for i in 0..count {
                let len = unsafe { DragQueryFileW(hd, i, None) };
                if len == 0 {
                    continue;
                }
                let mut buf = vec![0u16; (len + 1) as usize];
                unsafe { DragQueryFileW(hd, i, Some(&mut buf)) };
                let path = PathBuf::from(String::from_utf16_lossy(&buf[..len as usize]));
                if path.exists() && is_image_ext(&path) {
                    let key = path.to_string_lossy().to_ascii_lowercase();
                    if seen.insert(key) {
                        if let Ok(bytes) = fs::read(&path) {
                            let ext = path
                                .extension()
                                .and_then(|e| e.to_str())
                                .map(|s| format!(".{}", s.to_ascii_lowercase()))
                                .unwrap_or_else(|| ".png".to_string());
                            items.push((bytes, ext));
                        }
                    }
                }
            }
            if !items.is_empty() {
                return Ok(ClipboardImageResult::Found(items));
            }
        }
    }

    // 2. Registered encoded formats
    for (fmt_name, ext) in [
        ("PNG", ".png"),
        ("image/png", ".png"),
        ("JFIF", ".jpg"),
        ("JPG", ".jpg"),
        ("JPEG", ".jpg"),
        ("image/jpeg", ".jpg"),
        ("GIF", ".gif"),
        ("image/gif", ".gif"),
        ("image/bmp", ".bmp"),
        ("image/webp", ".webp"),
    ] {
        let w = HSTRING::from(fmt_name);
        let fmt_id = unsafe { RegisterClipboardFormatW(&w) };
        if fmt_id != 0 && unsafe { IsClipboardFormatAvailable(fmt_id) }.is_ok() {
            if let Some(bytes) = read_hglobal_bytes(fmt_id) {
                if d2d.is_valid_image(&bytes) {
                    return Ok(ClipboardImageResult::Found(vec![(bytes, ext.to_string())]));
                }
            }
        }
    }

    // 3. CF_DIB -> BMP -> WIC PNG
    if unsafe { IsClipboardFormatAvailable(CF_DIB.0 as u32) }.is_ok() {
        if let Some(dib) = read_hglobal_bytes(CF_DIB.0 as u32) {
            if let Some(bmp_bytes) = dib_to_bmp(&dib) {
                if let Some(png_bytes) = transcode_to_png(d2d, &bmp_bytes) {
                    return Ok(ClipboardImageResult::Found(vec![(
                        png_bytes,
                        ".png".to_string(),
                    )]));
                }
            }
        }
    }

    // 4. HTML Format
    let html_fmt = {
        let w = HSTRING::from("HTML Format");
        unsafe { RegisterClipboardFormatW(&w) }
    };
    if html_fmt != 0 && unsafe { IsClipboardFormatAvailable(html_fmt) }.is_ok() {
        if let Some(bytes) = read_hglobal_bytes(html_fmt) {
            let html = String::from_utf8_lossy(&bytes);
            if let Some(found) = extract_image_from_html(d2d, &html) {
                return Ok(ClipboardImageResult::Found(vec![found]));
            }
        }
    }

    // 5. CF_UNICODETEXT local path
    if unsafe { IsClipboardFormatAvailable(CF_UNICODETEXT.0 as u32) }.is_ok() {
        if let Some(text) = read_clipboard_unicode_text() {
            if let Some(path) = resolve_image_file_from_text(&text) {
                if let Ok(bytes) = fs::read(&path) {
                    let ext = path
                        .extension()
                        .and_then(|e| e.to_str())
                        .map(|s| format!(".{}", s.to_ascii_lowercase()))
                        .unwrap_or_else(|| ".png".to_string());
                    return Ok(ClipboardImageResult::Found(vec![(bytes, ext)]));
                }
            }
        }
    }

    Ok(ClipboardImageResult::Empty)
}

fn read_hglobal_bytes(fmt: u32) -> Option<Vec<u8>> {
    let h = unsafe { GetClipboardData(fmt) }.ok()?;
    let hg = HGLOBAL(h.0);
    let size = unsafe { GlobalSize(hg) };
    if size == 0 {
        return None;
    }
    let ptr = unsafe { GlobalLock(hg) };
    if ptr.is_null() {
        return None;
    }
    let bytes = unsafe { std::slice::from_raw_parts(ptr as *const u8, size).to_vec() };
    unsafe {
        let _ = GlobalUnlock(hg);
    }
    Some(bytes)
}

fn read_clipboard_unicode_text() -> Option<String> {
    let h = unsafe { GetClipboardData(CF_UNICODETEXT.0 as u32) }.ok()?;
    let hg = HGLOBAL(h.0);
    let size = unsafe { GlobalSize(hg) };
    if size < 2 {
        return None;
    }
    let ptr = unsafe { GlobalLock(hg) };
    if ptr.is_null() {
        return None;
    }
    let u16s = unsafe { std::slice::from_raw_parts(ptr as *const u16, size / 2) };
    let end = u16s.iter().position(|&c| c == 0).unwrap_or(u16s.len());
    let text = String::from_utf16_lossy(&u16s[..end]);
    unsafe {
        let _ = GlobalUnlock(hg);
    }
    Some(text)
}

fn dib_to_bmp(dib: &[u8]) -> Option<Vec<u8>> {
    if dib.len() < 40 {
        return None;
    }
    let header_size = i32::from_le_bytes(dib[0..4].try_into().ok()?);
    if header_size < 40 || header_size as usize > dib.len() {
        return None;
    }
    let bpp = i16::from_le_bytes(dib[14..16].try_into().ok()?);
    let compression = i32::from_le_bytes(dib[16..20].try_into().ok()?);
    let clr_used = i32::from_le_bytes(dib[32..36].try_into().ok()?);

    let color_table_size = if header_size == 40 && (compression == 3 || compression == 6) {
        if compression == 6 { 16 } else { 12 }
    } else if bpp > 0 && bpp <= 8 {
        let colors = if clr_used > 0 { clr_used } else { 1 << bpp };
        colors * 4
    } else {
        0
    };

    let pixel_offset = 14 + header_size + color_table_size;
    let file_size = 14 + dib.len() as i32;
    let mut bmp = Vec::with_capacity(file_size as usize);
    bmp.extend_from_slice(b"BM");
    bmp.extend_from_slice(&file_size.to_le_bytes());
    bmp.extend_from_slice(&0i32.to_le_bytes());
    bmp.extend_from_slice(&pixel_offset.to_le_bytes());
    bmp.extend_from_slice(dib);
    Some(bmp)
}

fn transcode_to_png(d2d: &D2dShared, bmp_bytes: &[u8]) -> Option<Vec<u8>> {
    unsafe {
        let in_stream = d2d.wic.CreateStream().ok()?;
        in_stream.InitializeFromMemory(bmp_bytes).ok()?;
        let decoder = d2d
            .wic
            .CreateDecoderFromStream(&in_stream, null(), WICDecodeMetadataCacheOnLoad)
            .ok()?;
        let frame = decoder.GetFrame(0).ok()?;
        let conv = d2d.wic.CreateFormatConverter().ok()?;
        conv.Initialize(
            &frame,
            &GUID_WICPixelFormat32bppBGRA,
            WICBitmapDitherTypeNone,
            None,
            0.0,
            WICBitmapPaletteTypeMedianCut,
        )
        .ok()?;

        let out_hmem = GlobalAlloc(GMEM_MOVEABLE, 0).ok()?;
        let out_stream = CreateStreamOnHGlobal(out_hmem, true).ok()?;
        let encoder = d2d
            .wic
            .CreateEncoder(&GUID_ContainerFormatPng, null())
            .ok()?;
        encoder.Initialize(&out_stream, WICBitmapEncoderNoCache).ok()?;
        let mut enc_frame = None;
        let mut props = None;
        encoder.CreateNewFrame(&mut enc_frame, &mut props).ok()?;
        let enc_frame = enc_frame?;
        enc_frame.Initialize(None).ok()?;
        enc_frame.WriteSource(&conv, null()).ok()?;
        enc_frame.Commit().ok()?;
        encoder.Commit().ok()?;

        let actual_hmem = GetHGlobalFromStream(&out_stream).ok()?;
        let size = GlobalSize(actual_hmem);
        let ptr = GlobalLock(actual_hmem);
        if ptr.is_null() {
            return None;
        }
        let png = std::slice::from_raw_parts(ptr as *const u8, size).to_vec();
        let _ = GlobalUnlock(actual_hmem);
        Some(png)
    }
}

fn extract_image_from_html(d2d: &D2dShared, html: &str) -> Option<(Vec<u8>, String)> {
    let re = Regex::new(r#"(?i)<img\b[^>]*?\bsrc\s*=\s*["']([^"']+)["']"#).ok()?;
    let caps = re.captures(html)?;
    let src = caps.get(1)?.as_str().trim();
    if src.to_ascii_lowercase().starts_with("data:image/") {
        if let Some(comma) = src.find(',') {
            let meta = &src[..comma].to_ascii_lowercase();
            if meta.contains(";base64") {
                let bytes = base64::engine::general_purpose::STANDARD
                    .decode(src[comma + 1..].trim())
                    .ok()?;
                if d2d.is_valid_image(&bytes) {
                    let ext = if meta.contains("jpeg") || meta.contains("jpg") {
                        ".jpg"
                    } else if meta.contains("gif") {
                        ".gif"
                    } else if meta.contains("webp") {
                        ".webp"
                    } else {
                        ".png"
                    };
                    return Some((bytes, ext.to_string()));
                }
            }
        }
    }
    if let Some(path) = resolve_image_file_from_text(src) {
        if let Ok(bytes) = fs::read(&path) {
            let ext = path
                .extension()
                .and_then(|e| e.to_str())
                .map(|s| format!(".{}", s.to_ascii_lowercase()))
                .unwrap_or_else(|| ".png".to_string());
            return Some((bytes, ext));
        }
    }
    None
}

fn resolve_image_file_from_text(raw: &str) -> Option<PathBuf> {
    let mut candidate = raw.trim().trim_matches(|c| c == '"' || c == '\'');
    if let Some(first_line) = candidate.lines().find(|l| !l.trim().is_empty()) {
        candidate = first_line.trim().trim_matches(|c| c == '"' || c == '\'');
    }
    let path = if candidate.to_ascii_lowercase().starts_with("file://") {
        url::Url::parse(candidate).ok()?.to_file_path().ok()?
    } else {
        PathBuf::from(candidate)
    };
    if path.is_absolute() && path.exists() && is_image_ext(&path) {
        Some(path)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shortcut_parsing() {
        assert!(parse_shortcut("F2").is_some());
        assert!(parse_shortcut("Ctrl+Shift+N").is_some());
        assert!(parse_shortcut("Alt+`").is_some());
        assert!(parse_shortcut("Ctrl+").is_none());
    }
}
