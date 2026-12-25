#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod core;
mod d2d;
mod dialogs;
mod main_win;
mod note_win;
mod win32;

use std::path::PathBuf;
use std::rc::Rc;

use windows::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, GetMessageW, TranslateMessage, MSG,
};

use crate::core::storage::StateStorage;
use crate::d2d::D2dShared;
use crate::main_win::create_main_window;

fn default_data_dir() -> PathBuf {
    let local = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    local.join("YijianTodo")
}

fn main() {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }

    let mut data_dir = default_data_dir();
    let mut open_note = false;
    let args: Vec<String> = std::env::args().collect();
    let mut i = 1;
    while i < args.len() {
        if args[i] == "--data-dir" && i + 1 < args.len() {
            data_dir = PathBuf::from(&args[i + 1]);
            i += 2;
        } else if args[i] == "--open-note" {
            open_note = true;
            i += 1;
        } else {
            i += 1;
        }
    }

    let Some(_instance) = win32::SingleInstance::acquire() else {
        win32::activate_existing(open_note);
        return;
    };

    let d2d = Rc::new(D2dShared::init().expect("Direct2D/DirectWrite init"));
    let storage = StateStorage::new(data_dir);
    let _hwnd = create_main_window(d2d, storage, open_note);

    let mut msg = MSG::default();
    unsafe {
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}
