use std::fs;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Instant;

use chrono::{Datelike, Local};
use serde_json::Value;
use windows::core::HSTRING;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Direct2D::ID2D1HwndRenderTarget;
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreateSolidBrush, DeleteObject, EndPaint, InvalidateRect, ScreenToClient,
    SetBkColor, SetTextColor, HBRUSH, HDC, HFONT, PAINTSTRUCT,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, ReleaseCapture, SetCapture, SetFocus, VK_CONTROL, VK_MENU, VK_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallWindowProcW, CreateWindowExW, DefWindowProcW, DestroyWindow, GetClientRect, GetCursorPos,
    GetWindowLongPtrW, GetWindowRect, GetWindowTextLengthW, GetWindowTextW, IsZoomed, KillTimer,
    LoadCursorW, MessageBoxW, MoveWindow, PostMessageW, PostQuitMessage, RegisterClassW,
    SendMessageW, SetCursor, SetTimer, SetWindowLongPtrW, SetWindowPos, SetWindowTextW,
    ShowWindow, CS_DBLCLKS, CS_HREDRAW, CS_VREDRAW, ES_AUTOVSCROLL, ES_MULTILINE, ES_WANTRETURN,
    GWLP_USERDATA, GWLP_WNDPROC, HTBOTTOM, HTBOTTOMLEFT, HTBOTTOMRIGHT, HTCAPTION, HTCLIENT,
    HTLEFT, HTRIGHT, HTTOP, HTTOPLEFT, HTTOPRIGHT, IDC_ARROW, IDC_HAND, IDC_IBEAM, IDC_SIZEALL,
    MB_ICONWARNING, MB_OK, MB_OKCANCEL, MB_YESNO, MINMAXINFO, SWP_NOZORDER, SW_HIDE, SW_MAXIMIZE,
    SW_MINIMIZE, SW_RESTORE, SW_SHOW, WM_CHAR, WM_CLOSE, WM_CONTEXTMENU, WM_CTLCOLOREDIT,
    WM_DESTROY, WM_ERASEBKGND, WM_GETMINMAXINFO, WM_HOTKEY, WM_KEYDOWN, WM_LBUTTONDBLCLK,
    WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NCCALCSIZE, WM_NCHITTEST,
    WM_NCLBUTTONDOWN, WM_PAINT, WM_RBUTTONUP, WM_SETFONT, WM_SIZE, WM_SYSKEYDOWN, WM_TIMER,
    WNDCLASSW, WS_CHILD, WS_CLIPCHILDREN, WS_EX_APPWINDOW, WS_MAXIMIZEBOX, WS_MINIMIZEBOX,
    WS_POPUP, WS_SYSMENU, WS_THICKFRAME, WS_VSCROLL,
};

use crate::core::ai_client::{AiClient, AiConfig, AiOperation, AiTurn, CancelToken};
use crate::core::storage::{resolve_asset_path, AppState, PoemCatalog, StateStorage};
use crate::core::strings::{f1, f2, language, set_language, t};
use crate::core::task_store::{TaskDropMode, TaskSnapshot, TaskStore, TodoTask};
use crate::d2d::{
    dpi_scale, draw_scrollbar, draw_tooltip, level_index, utf16_slice, BrushSet, D2dShared,
    DipRect, Palette,
};
use crate::dialogs::{
    show_ai_config_dialog, show_edit_task_dialog, show_settings_dialog, SettingsOutcome,
};
use crate::note_win::{
    create_note_window, update_note_theme, WM_APP_NOTE_CLOSED, WM_APP_OPEN_NOTE_FROM_NOTE,
};
use crate::win32::{
    activate_msg, clipboard_has_text, copy_text_to_clipboard, create_ui_font,
    handle_themed_menu_msg, matches_shortcut_vk, open_file_dialog, open_note_msg,
    primary_work_area, read_secret, round_window, save_file_dialog, save_secret, show_and_restore,
    show_themed_popup_menu, taskbar_created_msg, unregister_global_hotkey, update_global_hotkey,
    virtual_screen_rect, work_area_for_hwnd, MenuEntry, TrayIcon, CMD_TRAY_EXIT, CMD_TRAY_RESTORE,
    HOTKEY_ID, WM_TRAY_CALLBACK,
};

const TIMER_SAVE: usize = 1;
const TIMER_AUTOSCROLL: usize = 2;
const TIMER_TOOLTIP: usize = 3;
const WM_APP_STORE_CHANGED: u32 = 0x8000 + 201;
const WM_APP_AI_EVENT: u32 = 0x8000 + 202;

const EM_GETSEL: u32 = 0x00B0;
const EM_SETSEL: u32 = 0x00B1;
const EM_SETLIMITTEXT: u32 = 0x00C5;
const WM_CUT: u32 = 0x0300;
const WM_COPY: u32 = 0x0301;
const WM_PASTE_MSG: u32 = 0x0302;

enum AiAsyncMsg {
    Progress(usize),
    Finished(Result<AiTurn, String>),
}

enum ChatEntry {
    Bubble {
        text: String,
        is_user: bool,
    },
    UndoCard {
        summary: String,
        before: TaskSnapshot,
        revision: i64,
        can_undo: bool,
        status: Option<String>,
    },
}

#[derive(Clone, PartialEq, Eq)]
enum Hit {
    HeaderDrag,
    BtnNewNote,
    BtnSettings,
    BtnMin,
    BtnClose,
    PoemText,
    BtnRefreshPoem,
    BtnToggleAi,
    BtnUndoTask,
    BtnShowCompleted,
    BtnAddTask,
    TaskDrag(String),
    TaskCheck(String),
    TaskTitle(String, bool, bool), // id, has_children, collapsed
    TaskArrow(String, bool),       // id, collapsed
    TaskMore(String),
    ChatNew,
    ChatCfg,
    ChatClose,
    ChatWelcome,
    ChatSuggest(usize),
    ChatUndo(usize),
    ChatBubble(usize),
    ChatSend,
}

#[derive(Clone, PartialEq, Eq)]
enum SelectTarget {
    Poem,
    Welcome,
    Bubble(usize),
}

struct SelectableRegion {
    target: SelectTarget,
    rect: DipRect,
    text: String,
    is_poem: bool,
}

struct ActiveSelection {
    target: SelectTarget,
    anchor: u32,
    caret: u32,
}

impl ActiveSelection {
    fn range(&self) -> (u32, u32) {
        (self.anchor.min(self.caret), self.anchor.max(self.caret))
    }

    fn has_range(&self) -> bool {
        self.anchor != self.caret
    }
}

struct TaskCardRect {
    id: String,
    rect: DipRect,
}

enum ScrollDrag {
    Task(f32),
    Chat(f32),
}

pub struct MainWindowState {
    hwnd: HWND,
    d2d: Rc<D2dShared>,
    rt: Option<ID2D1HwndRenderTarget>,
    brushes: Option<BrushSet>,
    storage: StateStorage,
    state: AppState,
    store: TaskStore,
    ai: Arc<Mutex<AiClient>>,
    api_key: String,
    palette: Palette,
    card_brush: HBRUSH,
    poem_catalog: Option<PoemCatalog>,
    poem_text: String,

    status_key: String,
    status_raw: Option<String>,
    status_is_error: bool,
    tray: Option<TrayIcon>,
    exit_requested: bool,
    capturing_shortcut: bool,

    // Task list scroll & drag
    task_scroll: f32,
    task_content_h: f32,
    task_view_rect: DipRect,
    task_sb_thumb: Option<DipRect>,
    task_sb_hovered: bool,
    card_rects: Vec<TaskCardRect>,
    drag_id: Option<String>,
    drag_title: String,
    drag_origin: (f32, f32),
    dragging: bool,
    drop_target: Option<(String, TaskDropMode)>,
    last_pointer: (f32, f32),

    // AI panel
    ai_open: bool,
    chat_entries: Vec<ChatEntry>,
    chat_scroll: f32,
    chat_content_h: f32,
    chat_view_rect: DipRect,
    chat_sb_thumb: Option<DipRect>,
    chat_sb_hovered: bool,
    scroll_chat_to_end: bool,
    composer_hwnd: HWND,
    composer_frame: DipRect,
    composer_font: HFONT,
    prev_composer_proc: isize,
    swallow_return_char: bool,
    ai_busy: bool,
    ai_cancel: Option<Arc<CancelToken>>,
    ai_queue: Arc<Mutex<Vec<AiAsyncMsg>>>,

    // Scrollbar drag & text selection
    scroll_drag: Option<ScrollDrag>,
    selectables: Vec<SelectableRegion>,
    selection: Option<ActiveSelection>,
    selecting_drag: bool,

    // Notes
    open_notes: Vec<HWND>,
    last_note_opened: Option<Instant>,

    // Hit testing & tooltips
    hits: Vec<(DipRect, Hit)>,
    hovered: Option<Hit>,
    tooltip_hit: Option<Hit>,
}

impl Drop for MainWindowState {
    fn drop(&mut self) {
        unsafe {
            if !self.card_brush.0.is_null() {
                let _ = DeleteObject(self.card_brush);
            }
            if !self.composer_font.0.is_null() {
                let _ = DeleteObject(self.composer_font);
            }
        }
    }
}

pub fn create_main_window(
    d2d: Rc<D2dShared>,
    mut storage: StateStorage,
    open_note_on_start: bool,
) -> HWND {
    let cls = HSTRING::from("YijianMainWindowClass");
    let wc = WNDCLASSW {
        style: CS_HREDRAW | CS_VREDRAW | CS_DBLCLKS,
        lpfnWndProc: Some(main_wnd_proc),
        lpszClassName: windows::core::PCWSTR(cls.as_ptr()),
        ..Default::default()
    };
    unsafe {
        let _ = RegisterClassW(&wc);
    }

    let mut state = storage.load();
    set_language(&state.language);
    let palette = Palette::for_dark(state.dark);
    let api_key = if state.remember_key {
        read_secret(&storage.directory)
    } else {
        String::new()
    };
    let store = TaskStore::new(Some(state.tasks.clone()))
        .unwrap_or_else(|_| TaskStore::new(None).unwrap());

    let poem_catalog =
        resolve_asset_path("poem-lines.txt").and_then(|p| PoemCatalog::open(&p).ok());
    let poem_text = if let Some(ref cat) = poem_catalog {
        let (idx, txt) = cat.pick(state.previous_poem);
        state.previous_poem = idx;
        txt.replace('，', "，\n")
    } else {
        "行到水穷处，\n坐看云起时。".to_string()
    };

    let title = HSTRING::from(t("一件 Todo"));
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_APPWINDOW,
            &cls,
            &title,
            WS_POPUP
                | WS_SYSMENU
                | WS_THICKFRAME
                | WS_MINIMIZEBOX
                | WS_MAXIMIZEBOX
                | WS_CLIPCHILDREN,
            100,
            100,
            420,
            780,
            None,
            None,
            None,
            None,
        )
    }
    .expect("main window");

    let scale = dpi_scale(hwnd);
    let wa = primary_work_area();
    let max_h_dip = ((wa.bottom - wa.top) as f32 / scale).max(560.0);
    let height_dip = if state.height.is_finite() {
        (state.height as f32).clamp(560.0, max_h_dip)
    } else {
        780.0_f32.min(max_h_dip)
    };
    let px_w = (420.0 * scale).round() as i32;
    let px_h = (height_dip * scale).round() as i32;
    let (px_x, px_y) = if state.left.is_finite() && state.top.is_finite() {
        let vs = virtual_screen_rect();
        let max_x = (vs.right - px_w).max(vs.left);
        let max_y = (vs.bottom - px_h).max(vs.top);
        (
            (state.left.round() as i32).clamp(vs.left, max_x),
            (state.top.round() as i32).clamp(vs.top, max_y),
        )
    } else {
        (
            wa.left + ((wa.right - wa.left) - px_w) / 2,
            wa.top + ((wa.bottom - wa.top) - px_h) / 2,
        )
    };
    unsafe {
        let _ = SetWindowPos(hwnd, None, px_x, px_y, px_w, px_h, SWP_NOZORDER);
    }
    round_window(hwnd);

    let comp_font = create_ui_font(hwnd, 13.0);
    let edit_cls = HSTRING::from("EDIT");
    let empty = HSTRING::from("");
    let composer_hwnd = unsafe {
        CreateWindowExW(
            Default::default(),
            &edit_cls,
            &empty,
            WS_CHILD
                | WS_VSCROLL
                | windows::Win32::UI::WindowsAndMessaging::WINDOW_STYLE(
                    (ES_MULTILINE | ES_AUTOVSCROLL | ES_WANTRETURN) as u32,
                ),
            0,
            0,
            100,
            60,
            hwnd,
            None,
            None,
            None,
        )
    }
    .expect("composer edit");
    unsafe {
        let _ = SendMessageW(composer_hwnd, WM_SETFONT, WPARAM(comp_font.0 as _), LPARAM(1));
        let _ = SendMessageW(composer_hwnd, EM_SETLIMITTEXT, WPARAM(12_000), LPARAM(0));
    }
    let prev_composer_proc = unsafe {
        SetWindowLongPtrW(
            composer_hwnd,
            GWLP_WNDPROC,
            composer_edit_proc as *const () as isize,
        )
    };

    let hwnd_raw = hwnd.0 as isize;
    store.subscribe(move || unsafe {
        let _ = PostMessageW(
            HWND(hwnd_raw as _),
            WM_APP_STORE_CHANGED,
            WPARAM(0),
            LPARAM(0),
        );
    });

    let tray = TrayIcon::new(hwnd);
    update_global_hotkey(hwnd, &state.note_shortcut);
    let _ = activate_msg();
    let _ = open_note_msg();
    let _ = taskbar_created_msg();

    let status_raw = storage.load_warning.map(t);
    let status_is_error = status_raw.is_some();

    let mut win_state = Box::new(MainWindowState {
        hwnd,
        d2d,
        rt: None,
        brushes: None,
        storage,
        state,
        store,
        ai: Arc::new(Mutex::new(AiClient::new())),
        api_key,
        palette,
        card_brush: unsafe { CreateSolidBrush(palette.card.colorref()) },
        poem_catalog,
        poem_text,
        status_key: "所有改变，都会被好好记下".to_string(),
        status_raw,
        status_is_error,
        tray: Some(tray),
        exit_requested: false,
        capturing_shortcut: false,
        task_scroll: 0.0,
        task_content_h: 0.0,
        task_view_rect: DipRect::default(),
        task_sb_thumb: None,
        task_sb_hovered: false,
        card_rects: Vec::new(),
        drag_id: None,
        drag_title: String::new(),
        drag_origin: (0.0, 0.0),
        dragging: false,
        drop_target: None,
        last_pointer: (0.0, 0.0),
        ai_open: false,
        chat_entries: Vec::new(),
        chat_scroll: 0.0,
        chat_content_h: 0.0,
        chat_view_rect: DipRect::default(),
        chat_sb_thumb: None,
        chat_sb_hovered: false,
        scroll_chat_to_end: false,
        composer_hwnd,
        composer_frame: DipRect::default(),
        composer_font: comp_font,
        prev_composer_proc,
        swallow_return_char: false,
        ai_busy: false,
        ai_cancel: None,
        ai_queue: Arc::new(Mutex::new(Vec::new())),
        scroll_drag: None,
        selectables: Vec::new(),
        selection: None,
        selecting_drag: false,
        open_notes: Vec::new(),
        last_note_opened: None,
        hits: Vec::new(),
        hovered: None,
        tooltip_hit: None,
    });

    let ptr = &mut *win_state as *mut MainWindowState;
    unsafe {
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, ptr as isize);
        SetWindowLongPtrW(composer_hwnd, GWLP_USERDATA, ptr as isize);
    }
    std::mem::forget(win_state);

    unsafe {
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = InvalidateRect(hwnd, None, false);
        let _ = SetTimer(hwnd, TIMER_SAVE, 350, None);
        if open_note_on_start {
            let _ = PostMessageW(
                hwnd,
                WM_APP_OPEN_NOTE_FROM_NOTE,
                WPARAM(0),
                LPARAM(0),
            );
        }
    }
    hwnd
}

fn queue_save(s: &mut MainWindowState) {
    s.status_raw = None;
    s.status_is_error = false;
    s.status_key = "正在保存…".to_string();
    unsafe {
        let _ = SetTimer(s.hwnd, TIMER_SAVE, 350, None);
        let _ = InvalidateRect(s.hwnd, None, false);
    }
}

fn save_now(s: &mut MainWindowState) -> bool {
    unsafe {
        let _ = KillTimer(s.hwnd, TIMER_SAVE);
    }
    s.state.tasks = s.store.snapshot().tasks;
    let mut rc = RECT::default();
    unsafe {
        if !IsZoomed(s.hwnd).as_bool() && GetWindowRect(s.hwnd, &mut rc).is_ok() {
            s.state.left = rc.left as f64;
            s.state.top = rc.top as f64;
            let scale = dpi_scale(s.hwnd);
            s.state.height = ((rc.bottom - rc.top) as f64) / scale as f64;
        }
    }
    match s.storage.save(&s.state) {
        Ok(_) => {
            s.status_raw = None;
            s.status_is_error = false;
            s.status_key = "已保存在此设备".to_string();
            unsafe {
                let _ = InvalidateRect(s.hwnd, None, false);
            }
            true
        }
        Err(e) => {
            s.status_raw = Some(format!("{}{}", t("保存失败："), e));
            s.status_is_error = true;
            unsafe {
                let _ = InvalidateRect(s.hwnd, None, false);
            }
            false
        }
    }
}

fn open_new_note(s: &mut MainWindowState) {
    if s.capturing_shortcut {
        return;
    }
    if let Some(prev) = s.last_note_opened {
        if prev.elapsed().as_millis() < 220 {
            return;
        }
    }
    s.last_note_opened = Some(Instant::now());
    let mut rc = RECT::default();
    let _ = unsafe { GetWindowRect(s.hwnd, &mut rc) };
    let offset = ((s.open_notes.len() % 6) as i32) * 26;
    let left = rc.left + 60 + offset;
    let top = rc.top + 60 + offset;
    let note = create_note_window(s.hwnd, s.d2d.clone(), s.palette, left, top);
    s.open_notes.push(note);
}

fn toggle_ai(s: &mut MainWindowState, open: bool) {
    s.ai_open = open;
    let scale = dpi_scale(s.hwnd);
    unsafe {
        if !IsZoomed(s.hwnd).as_bool() {
            let mut rc = RECT::default();
            let _ = GetWindowRect(s.hwnd, &mut rc);
            let wa = work_area_for_hwnd(s.hwnd);
            let wa_w = (wa.right - wa.left).max(400);
            let target_dip = if open { 850.0 } else { 420.0 };
            let new_w = ((target_dip * scale).round() as i32).min(wa_w);
            let cur_h = rc.bottom - rc.top;
            let mut new_x = rc.left;
            if open && new_x + new_w > wa.right {
                new_x = (wa.right - new_w).max(wa.left);
            }
            let _ = SetWindowPos(s.hwnd, None, new_x, rc.top, new_w, cur_h, SWP_NOZORDER);
        }
        let _ = ShowWindow(s.composer_hwnd, if open { SW_SHOW } else { SW_HIDE });
        if open {
            layout_composer(s);
            let _ = SetFocus(s.composer_hwnd);
        }
        let _ = InvalidateRect(s.hwnd, None, false);
    }
}

fn layout_composer(s: &mut MainWindowState) {
    if !s.ai_open {
        return;
    }
    let mut rc = RECT::default();
    let _ = unsafe { GetClientRect(s.hwnd, &mut rc) };
    let scale = dpi_scale(s.hwnd);
    let cw = (rc.right - rc.left) as f32 / scale;
    let ch = (rc.bottom - rc.top) as f32 / scale;
    let left_w = (cw - 411.0).max(370.0);
    let chat_x = left_w + 1.0;
    let frame = DipRect::new(
        chat_x + 20.0,
        ch - 138.0,
        (cw - chat_x - 40.0).max(120.0),
        78.0,
    );
    s.composer_frame = frame;
    unsafe {
        let _ = MoveWindow(
            s.composer_hwnd,
            ((frame.x + 8.0) * scale).round() as i32,
            ((frame.y + 6.0) * scale).round() as i32,
            ((frame.w - 16.0).max(60.0) * scale).round() as i32,
            ((frame.h - 12.0).max(40.0) * scale).round() as i32,
            true,
        );
    }
}

fn formatted_date() -> String {
    let now = Local::now();
    if language() == "en-US" {
        now.format("%B %-d  %A").to_string()
    } else {
        let wd = match now.weekday() {
            chrono::Weekday::Mon => "星期一",
            chrono::Weekday::Tue => "星期二",
            chrono::Weekday::Wed => "星期三",
            chrono::Weekday::Thu => "星期四",
            chrono::Weekday::Fri => "星期五",
            chrono::Weekday::Sat => "星期六",
            chrono::Weekday::Sun => "星期日",
        };
        format!("{}月{}日  {}", now.month(), now.day(), wd)
    }
}

fn get_composer_text(hwnd: HWND) -> String {
    unsafe {
        let len = GetWindowTextLengthW(hwnd);
        if len <= 0 {
            return String::new();
        }
        let mut buf = vec![0u16; (len + 1) as usize];
        let copied = GetWindowTextW(hwnd, &mut buf);
        String::from_utf16_lossy(&buf[..copied as usize])
    }
}

fn send_ai_message(s: &mut MainWindowState) {
    if s.ai_busy {
        return;
    }
    let raw = get_composer_text(s.composer_hwnd);
    let prompt = raw.trim().to_string();
    if prompt.is_empty() {
        return;
    }
    if let Err(e) = AiClient::endpoint(&s.state.ai_url) {
        s.chat_entries.push(ChatEntry::Bubble {
            text: e,
            is_user: false,
        });
        s.scroll_chat_to_end = true;
        unsafe {
            let _ = InvalidateRect(s.hwnd, None, false);
        }
        return;
    }
    if s.state.ai_model.trim().is_empty() {
        s.chat_entries.push(ChatEntry::Bubble {
            text: t("请先在 AI 配置中填写模型名称，再发送消息。"),
            is_user: false,
        });
        s.scroll_chat_to_end = true;
        unsafe {
            let _ = InvalidateRect(s.hwnd, None, false);
        }
        return;
    }

    let empty = HSTRING::from("");
    unsafe {
        let _ = SetWindowTextW(s.composer_hwnd, &empty);
    }
    s.chat_entries.push(ChatEntry::Bubble {
        text: prompt.clone(),
        is_user: true,
    });
    s.chat_entries.push(ChatEntry::Bubble {
        text: t("正在想一想…"),
        is_user: false,
    });
    s.scroll_chat_to_end = true;
    s.ai_busy = true;

    let cancel = Arc::new(CancelToken::new());
    s.ai_cancel = Some(Arc::clone(&cancel));

    let ai = Arc::clone(&s.ai);
    let store = s.store.clone();
    let config = AiConfig {
        url: s.state.ai_url.clone(),
        model: s.state.ai_model.clone(),
        key: s.api_key.clone(),
        language: s.state.language.clone(),
    };
    let queue = Arc::clone(&s.ai_queue);
    let hwnd_raw = s.hwnd.0 as isize;

    thread::spawn(move || {
        let count = Mutex::new(0usize);
        let on_op = |_op: AiOperation| {
            let n = {
                let mut g = count.lock().unwrap();
                *g += 1;
                *g
            };
            queue.lock().unwrap().push(AiAsyncMsg::Progress(n));
            unsafe {
                let _ = PostMessageW(
                    HWND(hwnd_raw as _),
                    WM_APP_AI_EVENT,
                    WPARAM(0),
                    LPARAM(0),
                );
            }
        };

        let res = {
            let mut client = ai.lock().unwrap();
            client.run(&prompt, &config, &store, &on_op, &cancel)
        };
        queue.lock().unwrap().push(AiAsyncMsg::Finished(res));
        unsafe {
            let _ = PostMessageW(
                HWND(hwnd_raw as _),
                WM_APP_AI_EVENT,
                WPARAM(0),
                LPARAM(0),
            );
        }
    });

    unsafe {
        let _ = InvalidateRect(s.hwnd, None, false);
    }
}

fn export_tasks_with_owner(owner: HWND, store: &TaskStore) {
    let def_name = format!("一件Todo-{}.json", Local::now().format("%Y%m%d"));
    let Some(path) = save_file_dialog(
        owner,
        &t("导出任务"),
        &t("JSON 任务文件"),
        "json",
        &def_name,
    ) else {
        return;
    };
    if let Ok(json) = serde_json::to_string_pretty(&store.snapshot()) {
        if let Err(e) = fs::write(path, json) {
            let msg = HSTRING::from(e.to_string());
            let cap = HSTRING::from(t("导出任务"));
            unsafe {
                MessageBoxW(owner, &msg, &cap, MB_OK);
            }
        }
    }
}

fn import_tasks(s: &mut MainWindowState) {
    let Some(path) = open_file_dialog(s.hwnd, &t("导入任务"), &t("JSON 任务文件"), "json")
    else {
        return;
    };
    let res: Result<Vec<TodoTask>, String> = (|| {
        let meta = fs::metadata(&path).map_err(|e| e.to_string())?;
        if meta.len() > 8 * 1024 * 1024 {
            return Err(t("文件超过 8 MB。"));
        }
        let raw = fs::read_to_string(&path).map_err(|e| e.to_string())?;
        let val: Value = serde_json::from_str(&raw).map_err(|e| e.to_string())?;
        let arr = if val.is_array() {
            val
        } else {
            val.get("tasks")
                .cloned()
                .ok_or_else(|| t("没有任务数据。"))?
        };
        let tasks: Vec<TodoTask> = serde_json::from_value(arr).map_err(|e| e.to_string())?;
        TaskStore::validate(&tasks)?;
        Ok(tasks)
    })();

    match res {
        Ok(tasks) => {
            let msg = HSTRING::from(t("用导入文件替换当前任务？"));
            let cap = HSTRING::from(t("导入任务"));
            let ok = unsafe { MessageBoxW(s.hwnd, &msg, &cap, MB_OKCANCEL) };
            if ok.0 == 1 {
                let before = s.store.snapshot();
                let snap = TaskSnapshot {
                    revision: 0,
                    tasks,
                };
                if s.store.restore(&snap, before.revision).unwrap_or(false) {
                    if let Ok(mut c) = s.ai.try_lock() {
                        c.clear();
                    }
                    let after_rev = s.store.snapshot().revision;
                    if !s.ai_open {
                        toggle_ai(s, true);
                    }
                    s.chat_entries.push(ChatEntry::UndoCard {
                        summary: t("已导入任务"),
                        before,
                        revision: after_rev,
                        can_undo: true,
                        status: None,
                    });
                    s.scroll_chat_to_end = true;
                }
            }
        }
        Err(e) => {
            let msg = HSTRING::from(e);
            let cap = HSTRING::from(t("导入失败"));
            unsafe {
                MessageBoxW(s.hwnd, &msg, &cap, MB_OK);
            }
        }
    }
}

fn open_settings(s: &mut MainWindowState) {
    s.capturing_shortcut = true;
    unregister_global_hotkey(s.hwnd);
    let store_clone = s.store.clone();
    let outcome = show_settings_dialog(
        s.hwnd,
        &s.state,
        s.palette,
        s.d2d.clone(),
        move |dlg| {
            export_tasks_with_owner(dlg, &store_clone);
        },
    );
    s.capturing_shortcut = false;
    update_global_hotkey(s.hwnd, &s.state.note_shortcut);

    match outcome {
        SettingsOutcome::Cancelled => {}
        SettingsOutcome::OpenAiConfig => open_ai_config(s),
        SettingsOutcome::ImportTasks => import_tasks(s),
        SettingsOutcome::Saved {
            language,
            compact,
            dark,
            close_to_tray,
            note_shortcut,
        } => {
            s.state.language = language.clone();
            s.state.compact = compact;
            s.state.dark = dark;
            s.state.close_to_tray = close_to_tray;
            s.state.note_shortcut = note_shortcut;
            set_language(&language);
            s.palette = Palette::for_dark(dark);
            s.brushes = s
                .rt
                .as_ref()
                .and_then(|rt| BrushSet::new(rt, s.palette).ok());
            unsafe {
                if !s.card_brush.0.is_null() {
                    let _ = DeleteObject(s.card_brush);
                }
                s.card_brush = CreateSolidBrush(s.palette.card.colorref());
                let title = HSTRING::from(t("一件 Todo"));
                let _ = SetWindowTextW(s.hwnd, &title);
                let _ = InvalidateRect(s.composer_hwnd, None, true);
            }
            for &nh in &s.open_notes {
                update_note_theme(nh, s.palette);
            }
            update_global_hotkey(s.hwnd, &s.state.note_shortcut);
            if let Some(ref tray) = s.tray {
                tray.update_language();
            }
            queue_save(s);
        }
    }
}

fn open_ai_config(s: &mut MainWindowState) {
    if let Some(out) = show_ai_config_dialog(s.hwnd, &s.state, &s.api_key, s.palette, s.d2d.clone())
    {
        if let Err(e) = save_secret(&s.storage.directory, &out.key, out.remember_key) {
            let msg = HSTRING::from(e);
            let cap = HSTRING::from(t("AI 配置"));
            unsafe {
                MessageBoxW(s.hwnd, &msg, &cap, MB_OK);
            }
            return;
        }
        s.state.ai_url = out.url;
        s.state.ai_model = out.model;
        s.state.remember_key = out.remember_key;
        s.api_key = out.key;
        queue_save(s);
    }
}

fn open_edit_task(s: &mut MainWindowState, id: Option<&str>, parent: Option<&str>) {
    let current = id.and_then(|tid| s.store.snapshot().tasks.into_iter().find(|x| x.id == tid));
    let dlg_title = t(if id.is_some() {
        "修改任务"
    } else if parent.is_some() {
        "创建子任务"
    } else {
        "添加任务"
    });
    let init_val = current.as_ref().map(|x| x.title.as_str()).unwrap_or("");
    if let Some(new_title) =
        show_edit_task_dialog(s.hwnd, &dlg_title, init_val, s.state.dark, s.palette, s.d2d.clone())
    {
        let res = if let Some(tid) = id {
            s.store.update(tid, Some(&new_title), None, false)
        } else {
            s.store.create(&new_title, parent).map(|_| ())
        };
        if let Err(e) = res {
            s.status_raw = Some(e);
            s.status_is_error = true;
        }
    }
}

fn show_task_menu(s: &mut MainWindowState, id: &str) {
    let Some(item) = s.store.snapshot().tasks.into_iter().find(|t| t.id == id) else {
        return;
    };
    let mut entries = vec![MenuEntry::Item {
        id: 1,
        icon: "＋".to_string(),
        label: t("创建子任务"),
        destructive: false,
        disabled: false,
    }];
    if !item.done {
        entries.push(MenuEntry::Item {
            id: 2,
            icon: "✓".to_string(),
            label: t("标记任务为已完成"),
            destructive: false,
            disabled: false,
        });
    }
    entries.push(MenuEntry::Item {
        id: 3,
        icon: "✎".to_string(),
        label: t("修改任务"),
        destructive: false,
        disabled: false,
    });
    entries.push(MenuEntry::Item {
        id: 4,
        icon: "⧉".to_string(),
        label: t("复制任务文字"),
        destructive: false,
        disabled: false,
    });
    entries.push(MenuEntry::Separator);
    entries.push(MenuEntry::Item {
        id: 5,
        icon: "×".to_string(),
        label: t("删除任务"),
        destructive: true,
        disabled: false,
    });

    let mut pt = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut pt);
    }
    let cmd = show_themed_popup_menu(s.hwnd, s.palette, pt.x, pt.y, false, entries);
    match cmd {
        Some(1) => open_edit_task(s, None, Some(id)),
        Some(2) => {
            let _ = s.store.complete(id, true);
        }
        Some(3) => open_edit_task(s, Some(id), None),
        Some(4) => copy_text_to_clipboard(s.hwnd, &item.title),
        Some(5) => {
            let _ = s.store.remove(id);
        }
        _ => {}
    }
}

fn selected_text_for(s: &MainWindowState, target: &SelectTarget) -> Option<(u32, u32)> {
    let sel = s.selection.as_ref()?;
    if &sel.target == target && sel.has_range() {
        Some(sel.range())
    } else {
        None
    }
}

fn copy_active_selection(s: &MainWindowState) -> bool {
    let Some(ref sel) = s.selection else {
        return false;
    };
    if !sel.has_range() {
        return false;
    }
    let Some(region) = s.selectables.iter().find(|r| r.target == sel.target) else {
        return false;
    };
    let sub = utf16_slice(&region.text, sel.anchor, sel.caret);
    if sub.is_empty() {
        return false;
    }
    copy_text_to_clipboard(s.hwnd, &sub);
    true
}

fn main_tooltip_text(hit: &Hit) -> Option<String> {
    match hit {
        Hit::BtnNewNote => Some(t("新建便签")),
        Hit::BtnSettings => Some(t("设置")),
        Hit::BtnMin => Some(t("最小化")),
        Hit::BtnClose => Some(t("关闭")),
        Hit::BtnRefreshPoem => Some(t("换一句诗")),
        Hit::BtnToggleAi => Some(t("与 AI 对话")),
        Hit::BtnUndoTask => Some(t("撤销重命名或删除")),
        Hit::BtnShowCompleted => Some(t("显示已完成")),
        Hit::BtnAddTask => Some(t("添加任务")),
        Hit::TaskDrag(_) => Some(t("拖动调整顺序，或拖到其他任务上设为子任务")),
        Hit::TaskCheck(_) => Some(t("标记完成")),
        Hit::TaskTitle(_, has_children, collapsed) => Some(t(if *has_children {
            if *collapsed {
                "点击展开子任务"
            } else {
                "点击收起子任务"
            }
        } else {
            "双击修改，右键管理任务"
        })),
        Hit::TaskArrow(_, collapsed) => Some(t(if *collapsed {
            "点击展开子任务"
        } else {
            "点击收起子任务"
        })),
        Hit::TaskMore(_) => Some(t("任务菜单")),
        Hit::ChatNew => Some(t("新对话")),
        Hit::ChatCfg => Some(t("AI 配置")),
        Hit::ChatClose => Some(t("收起 AI 对话")),
        Hit::ChatSend => Some(t("发送消息")),
        Hit::HeaderDrag | Hit::PoemText | Hit::ChatWelcome | Hit::ChatSuggest(_)
        | Hit::ChatUndo(_) | Hit::ChatBubble(_) => None,
    }
}

fn paint_main(s: &mut MainWindowState) {
    let mut rc = RECT::default();
    unsafe {
        let _ = GetClientRect(s.hwnd, &mut rc);
    }
    let scale = dpi_scale(s.hwnd);
    let cw = (rc.right - rc.left) as f32 / scale;
    let ch = (rc.bottom - rc.top) as f32 / scale;

    if s.rt.is_none() {
        s.rt = s.d2d.create_target(s.hwnd, rc).ok();
        s.brushes = s
            .rt
            .as_ref()
            .and_then(|rt| BrushSet::new(rt, s.palette).ok());
    }
    let (Some(rt), Some(b)) = (s.rt.clone(), s.brushes.clone()) else {
        return;
    };

    s.hits.clear();
    s.card_rects.clear();
    s.selectables.clear();
    let p = s.palette;
    let left_w = if s.ai_open { (cw - 411.0).max(370.0) } else { cw };
    let mut tip_anchor: Option<(DipRect, Hit)> = None;
    let mut reg_hit = |hits: &mut Vec<(DipRect, Hit)>, hovered: &Option<Hit>, tooltip_hit: &Option<Hit>, r: DipRect, hit: Hit| {
        if tooltip_hit.as_ref() == Some(&hit) && tip_anchor.is_none() {
            tip_anchor = Some((r, hit.clone()));
        }
        let _ = hovered;
        hits.push((r, hit));
    };

    unsafe {
        rt.BeginDraw();
        rt.Clear(Some(&p.bg.d2d(1.0)));

        // Outer window border
        rt.DrawRoundedRectangle(
            &DipRect::new(0.5, 0.5, cw - 1.0, ch - 1.0).rounded(12.0),
            &b.line,
            1.0,
            None,
        );

        // Header drag region
        s.hits
            .push((DipRect::new(0.0, 0.0, left_w, 55.0), Hit::HeaderDrag));

        // Top bar brand
        let mark = DipRect::new(22.0, 17.0, 30.0, 30.0);
        rt.FillRoundedRectangle(&mark.rounded(8.0), &b.accent);
        s.d2d.draw_text_layout(
            &rt,
            &s.d2d.fmt_icon_20,
            "✓",
            mark,
            &b.bg,
            false,
            true,
            true,
            None,
        );
        let brand_lbl = t("一件");
        let (bw, _) = s.d2d.measure_text(&s.d2d.fmt_17, &brand_lbl, 100.0, None);
        s.d2d.draw_text_layout(
            &rt,
            &s.d2d.fmt_17,
            &brand_lbl,
            DipRect::new(62.0, 17.0, bw + 6.0, 30.0),
            &b.fg,
            false,
            false,
            true,
            None,
        );
        s.d2d.draw_text_layout(
            &rt,
            &s.d2d.fmt_10,
            "TODO",
            DipRect::new(62.0 + bw + 9.0, 18.0, 50.0, 30.0),
            &b.muted,
            false,
            false,
            true,
            None,
        );

        // Top bar buttons
        let hdr_btns = [
            (Hit::BtnClose, "✕"),
            (Hit::BtnMin, "—"),
            (Hit::BtnSettings, "⚙"),
            (Hit::BtnNewNote, "✍"),
        ];
        let mut bx = left_w - 42.0;
        for (hit, icon) in hdr_btns {
            let r = DipRect::new(bx, 18.0, 28.0, 28.0);
            if s.hovered.as_ref() == Some(&hit) {
                rt.FillRoundedRectangle(&r.rounded(7.0), &b.soft);
            }
            s.d2d.draw_text_layout(
                &rt,
                &s.d2d.fmt_icon_15,
                icon,
                r,
                &b.fg,
                false,
                true,
                true,
                None,
            );
            reg_hit(&mut s.hits, &s.hovered, &s.tooltip_hit, r, hit);
            bx -= 30.0;
        }

        // Hero section
        let date_str = formatted_date();
        s.d2d.draw_text_layout(
            &rt,
            &s.d2d.fmt_11,
            &date_str,
            DipRect::new(28.0, 78.0, left_w - 56.0, 18.0),
            &b.muted,
            false,
            false,
            true,
            None,
        );

        let poem_w = (left_w - 92.0).max(120.0);
        let (_, poem_h) = s
            .d2d
            .measure_text(&s.d2d.fmt_poem, &s.poem_text, poem_w, Some(35.0));
        let poem_h = poem_h.max(66.0);
        let poem_rect = DipRect::new(28.0, 108.0, poem_w, poem_h);
        s.d2d.draw_selectable_text(
            &rt,
            &s.d2d.fmt_poem,
            &s.poem_text,
            poem_rect,
            &b.fg,
            &b.sel_bg,
            selected_text_for(s, &SelectTarget::Poem),
            Some(35.0),
        );
        s.selectables.push(SelectableRegion {
            target: SelectTarget::Poem,
            rect: poem_rect,
            text: s.poem_text.clone(),
            is_poem: true,
        });
        s.hits.push((poem_rect, Hit::PoemText));

        // Poem refresh button "↻"
        let ref_rect = DipRect::new(
            left_w - 53.0,
            108.0 + (poem_h - 28.0) * 0.5,
            28.0,
            28.0,
        );
        if s.hovered.as_ref() == Some(&Hit::BtnRefreshPoem) {
            rt.FillRoundedRectangle(&ref_rect.rounded(7.0), &b.soft);
        }
        s.d2d.draw_text_layout(
            &rt,
            &s.d2d.fmt_icon_15,
            "↻",
            ref_rect,
            &b.muted,
            false,
            true,
            true,
            None,
        );
        reg_hit(
            &mut s.hits,
            &s.hovered,
            &s.tooltip_hit,
            ref_rect,
            Hit::BtnRefreshPoem,
        );

        // AI companion toggle button
        let ai_y = 108.0 + poem_h + 12.0;
        let ai_lbl = t("✧  与 AI 对话");
        let (ai_tw, _) = s.d2d.measure_text(&s.d2d.fmt_13, &ai_lbl, 240.0, None);
        let ai_btn = DipRect::new(28.0, ai_y, ai_tw + 26.0, 32.0);
        rt.FillRoundedRectangle(&ai_btn.rounded(7.0), &b.soft);
        if s.hovered.as_ref() == Some(&Hit::BtnToggleAi) {
            rt.DrawRoundedRectangle(&ai_btn.rounded(7.0), &b.accent_soft, 1.0, None);
        }
        s.d2d.draw_text_layout(
            &rt,
            &s.d2d.fmt_13,
            &ai_lbl,
            ai_btn,
            &b.accent,
            false,
            true,
            true,
            None,
        );
        reg_hit(
            &mut s.hits,
            &s.hovered,
            &s.tooltip_hit,
            ai_btn,
            Hit::BtnToggleAi,
        );

        // Summary section
        let sum_y = ai_y + 52.0;
        let snap = s.store.snapshot();
        let done_count = snap.tasks.iter().filter(|x| x.done).count();
        let total_count = snap.tasks.len();
        let rem = total_count.saturating_sub(done_count);

        let heading = t("我的任务");
        let (hw, _) = s.d2d.measure_text(&s.d2d.fmt_16, &heading, 180.0, None);
        s.d2d.draw_text_layout(
            &rt,
            &s.d2d.fmt_16,
            &heading,
            DipRect::new(28.0, sum_y, hw + 4.0, 26.0),
            &b.fg,
            false,
            false,
            true,
            None,
        );
        let rem_str = rem.to_string();
        let (rw, _) = s.d2d.measure_text(&s.d2d.fmt_11, &rem_str, 50.0, None);
        s.d2d.draw_text_layout(
            &rt,
            &s.d2d.fmt_11,
            &rem_str,
            DipRect::new(28.0 + hw + 9.0, sum_y, rw + 6.0, 26.0),
            &b.muted,
            false,
            false,
            true,
            None,
        );

        let can_undo = s.store.can_undo();
        let undo_r = DipRect::new(28.0 + hw + 9.0 + rw + 8.0, sum_y - 1.0, 28.0, 28.0);
        if can_undo {
            rt.FillRoundedRectangle(&undo_r.rounded(7.0), &b.soft);
            if s.hovered.as_ref() == Some(&Hit::BtnUndoTask) {
                rt.DrawRoundedRectangle(&undo_r.rounded(7.0), &b.accent_soft, 1.0, None);
            }
        }
        s.d2d.draw_text_layout(
            &rt,
            &s.d2d.fmt_icon_18,
            "↶",
            undo_r,
            if can_undo { &b.accent } else { &b.muted },
            false,
            true,
            true,
            None,
        );
        if can_undo {
            reg_hit(
                &mut s.hits,
                &s.hovered,
                &s.tooltip_hit,
                undo_r,
                Hit::BtnUndoTask,
            );
        }

        // "显示已完成" pill toggle on right (matches ControlStyles.xaml CompletedFilter)
        let sc_txt = t("显示已完成");
        let (sc_tw, _) = s.d2d.measure_text(&s.d2d.fmt_11, &sc_txt, 140.0, None);
        let pill_w = sc_tw + 36.0;
        let sc_r = DipRect::new(left_w - 27.0 - pill_w, sum_y - 1.0, pill_w, 26.0);
        let sc_hov = s.hovered.as_ref() == Some(&Hit::BtnShowCompleted);
        if s.state.show_completed {
            rt.FillRoundedRectangle(&sc_r.rounded(12.0), &b.soft);
        }
        rt.DrawRoundedRectangle(
            &sc_r.rounded(12.0),
            if sc_hov { &b.accent } else { &b.line },
            1.0,
            None,
        );
        s.d2d.draw_text_layout(
            &rt,
            &s.d2d.fmt_10,
            "✓",
            DipRect::new(sc_r.x + 8.0, sc_r.y, 14.0, sc_r.h),
            if s.state.show_completed {
                &b.accent
            } else {
                &b.muted
            },
            false,
            true,
            true,
            None,
        );
        s.d2d.draw_text_layout(
            &rt,
            &s.d2d.fmt_11,
            &sc_txt,
            DipRect::new(sc_r.x + 24.0, sc_r.y, sc_tw + 4.0, sc_r.h),
            if s.state.show_completed {
                &b.accent
            } else {
                &b.muted
            },
            false,
            false,
            true,
            None,
        );
        reg_hit(
            &mut s.hits,
            &s.hovered,
            &s.tooltip_hit,
            sc_r,
            Hit::BtnShowCompleted,
        );

        // Progress text & bar
        let prog_y = sum_y + 34.0;
        let prog_str = f2("已完成 {0} / {1} 件事", done_count, total_count);
        s.d2d.draw_text_layout(
            &rt,
            &s.d2d.fmt_11,
            &prog_str,
            DipRect::new(28.0, prog_y, left_w - 56.0, 18.0),
            &b.muted,
            false,
            false,
            true,
            None,
        );
        let bar_y = prog_y + 24.0;
        let bar_r = DipRect::new(28.0, bar_y, left_w - 56.0, 3.0);
        rt.FillRoundedRectangle(&bar_r.rounded(1.5), &b.line);
        if total_count > 0 && done_count > 0 {
            let fill_w = bar_r.w * (done_count as f32 / total_count as f32);
            rt.FillRoundedRectangle(
                &DipRect::new(bar_r.x, bar_r.y, fill_w, 3.0).rounded(1.5),
                &b.accent,
            );
        }

        // Task list area
        let list_top = bar_y + 16.0;
        let footer_h = 98.0;
        let list_h = (ch - footer_h - list_top).max(60.0);
        let list_rect = DipRect::new(0.0, list_top, left_w, list_h);
        s.task_view_rect = list_rect;

        let rows = s.store.visible(s.state.show_completed);
        if rows.is_empty() {
            s.task_content_h = 0.0;
            s.task_scroll = 0.0;
            s.task_sb_thumb = None;
            s.d2d.draw_text_layout(
                &rt,
                &s.d2d.fmt_13,
                &t("给今天留一点方向\n点击下方 ＋，添加一件事"),
                list_rect,
                &b.muted,
                false,
                true,
                true,
                Some(27.0),
            );
        } else {
            let pad_v = if s.state.compact { 5.0 } else { 11.0 };
            let mut row_heights = Vec::with_capacity(rows.len());
            let mut total_h = 0.0f32;
            for row in &rows {
                let indent = 12.0 + (row.depth.min(10) as f32) * 18.0;
                let card_w = (left_w - indent - 14.0).max(120.0);
                let title_w = (card_w - 118.0).max(40.0);
                let (_, th) =
                    s.d2d
                        .measure_text(&s.d2d.fmt_13, &row.task.title, title_w, Some(22.0));
                let content_h = th.max(28.0);
                let card_h = content_h + pad_v * 2.0;
                row_heights.push((indent, card_w, title_w, content_h, card_h));
                total_h += card_h + 6.0;
            }
            s.task_content_h = total_h.max(0.0);
            let max_scroll = (s.task_content_h - list_h).max(0.0);
            s.task_scroll = s.task_scroll.clamp(0.0, max_scroll);

            rt.PushAxisAlignedClip(
                &list_rect.d2d(),
                windows::Win32::Graphics::Direct2D::D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
            );
            let mut y = list_top - s.task_scroll;

            for (row, (indent, card_w, title_w, content_h, card_h)) in
                rows.iter().zip(row_heights.into_iter())
            {
                let task = &row.task;
                let card_r = DipRect::new(indent, y + 3.0, card_w, card_h);

                s.card_rects.push(TaskCardRect {
                    id: task.id.clone(),
                    rect: card_r,
                });

                let drop_mode = s
                    .drop_target
                    .as_ref()
                    .filter(|(tid, _)| tid == &task.id)
                    .map(|(_, m)| *m);
                let is_inside = drop_mode == Some(TaskDropMode::Inside);
                let is_dragged_source = s.dragging && s.drag_id.as_deref() == Some(&task.id);

                if card_r.y + card_r.h >= list_top - 10.0
                    && card_r.y <= list_top + list_h + 10.0
                {
                    let lvl = &b.levels[level_index(row.depth)];
                    let bg_brush = if is_inside { &b.drop_bright } else { &lvl.card };
                    rt.FillRoundedRectangle(&card_r.rounded(10.0), bg_brush);
                    rt.DrawRoundedRectangle(
                        &card_r.rounded(10.0),
                        if is_inside { &b.accent } else { &lvl.border },
                        if is_inside { 2.0 } else { 1.0 },
                        None,
                    );

                    let cy = card_r.y + pad_v;
                    let text_b = if task.done || is_dragged_source {
                        &b.fg_dim
                    } else {
                        &b.fg
                    };
                    let icon_b = &b.muted;

                    // 1. Drag handle "⠿"
                    let drag_r =
                        DipRect::new(card_r.x + 5.0, cy + (content_h - 28.0) * 0.5, 23.0, 28.0);
                    let drag_hit = Hit::TaskDrag(task.id.clone());
                    if s.hovered.as_ref() == Some(&drag_hit) {
                        rt.FillRoundedRectangle(&drag_r.rounded(5.0), &b.soft);
                    }
                    s.d2d.draw_text_layout(
                        &rt,
                        &s.d2d.fmt_13,
                        "⠿",
                        drag_r,
                        icon_b,
                        false,
                        true,
                        true,
                        None,
                    );
                    reg_hit(&mut s.hits, &s.hovered, &s.tooltip_hit, drag_r, drag_hit);

                    // 2. CheckBox
                    let chk_r =
                        DipRect::new(card_r.x + 30.0, cy + (content_h - 28.0) * 0.5, 24.0, 28.0);
                    let chk_hit = Hit::TaskCheck(task.id.clone());
                    let chk_hov = s.hovered.as_ref() == Some(&chk_hit);
                    let box_r = DipRect::new(chk_r.x + 4.0, chk_r.y + 6.0, 16.0, 16.0);
                    if task.done {
                        rt.FillRoundedRectangle(&box_r.rounded(4.0), &b.accent);
                        s.d2d.draw_text_layout(
                            &rt,
                            &s.d2d.fmt_10,
                            "✓",
                            box_r,
                            &b.bg,
                            false,
                            true,
                            true,
                            None,
                        );
                    } else {
                        if chk_hov {
                            rt.FillRoundedRectangle(&box_r.rounded(4.0), &b.soft);
                        }
                        rt.DrawRoundedRectangle(
                            &box_r.rounded(4.0),
                            if chk_hov { &b.accent } else { &b.muted },
                            1.2,
                            None,
                        );
                    }
                    reg_hit(&mut s.hits, &s.hovered, &s.tooltip_hit, chk_r, chk_hit);

                    // 3. Title
                    let title_r = DipRect::new(card_r.x + 56.0, cy, title_w, content_h);
                    s.d2d.draw_text_layout(
                        &rt,
                        &s.d2d.fmt_13,
                        &task.title,
                        title_r,
                        text_b,
                        task.done,
                        false,
                        true,
                        Some(22.0),
                    );
                    reg_hit(
                        &mut s.hits,
                        &s.hovered,
                        &s.tooltip_hit,
                        title_r,
                        Hit::TaskTitle(task.id.clone(), row.has_children, task.collapsed),
                    );

                    // 4. Arrow
                    let arrow_r = DipRect::new(
                        card_r.x + card_r.w - 57.0,
                        cy + (content_h - 28.0) * 0.5,
                        22.0,
                        28.0,
                    );
                    if row.has_children {
                        let arrow_hit = Hit::TaskArrow(task.id.clone(), task.collapsed);
                        if s.hovered.as_ref() == Some(&arrow_hit) {
                            rt.FillRoundedRectangle(&arrow_r.rounded(5.0), &b.soft);
                        }
                        let arrow_ch = if task.collapsed { "▸" } else { "▾" };
                        s.d2d.draw_text_layout(
                            &rt,
                            &s.d2d.fmt_13,
                            arrow_ch,
                            arrow_r,
                            icon_b,
                            false,
                            true,
                            true,
                            None,
                        );
                        reg_hit(&mut s.hits, &s.hovered, &s.tooltip_hit, arrow_r, arrow_hit);
                    }

                    // 5. More "⋯"
                    let more_r = DipRect::new(
                        card_r.x + card_r.w - 34.0,
                        cy + (content_h - 28.0) * 0.5,
                        22.0,
                        28.0,
                    );
                    let more_hit = Hit::TaskMore(task.id.clone());
                    if s.hovered.as_ref() == Some(&more_hit) {
                        rt.FillRoundedRectangle(&more_r.rounded(5.0), &b.soft);
                    }
                    s.d2d.draw_text_layout(
                        &rt,
                        &s.d2d.fmt_13,
                        "⋯",
                        more_r,
                        icon_b,
                        false,
                        true,
                        true,
                        None,
                    );
                    reg_hit(&mut s.hits, &s.hovered, &s.tooltip_hit, more_r, more_hit);

                    // 6. Same-level right-side color marker
                    let marker_h = (card_r.h - 14.0).clamp(14.0, 28.0);
                    let marker_r = DipRect::new(
                        card_r.x + card_r.w - 9.0,
                        card_r.y + (card_r.h - marker_h) * 0.5,
                        4.0,
                        marker_h,
                    );
                    rt.FillRoundedRectangle(&marker_r.rounded(2.0), &lvl.marker);

                    // Drop preview overlays
                    if is_inside {
                        let badge_txt = format!("↳ {}", t("设为子任务"));
                        let (bw, _) =
                            s.d2d
                                .measure_text(&s.d2d.fmt_10_bold, &badge_txt, 140.0, None);
                        let badge_r = DipRect::new(
                            card_r.x + card_r.w - bw - 75.0,
                            card_r.y + (card_r.h - 20.0) * 0.5,
                            bw + 14.0,
                            20.0,
                        );
                        rt.FillRoundedRectangle(&badge_r.rounded(6.0), &b.soft);
                        rt.DrawRoundedRectangle(&badge_r.rounded(6.0), &b.accent, 1.0, None);
                        s.d2d.draw_text_layout(
                            &rt,
                            &s.d2d.fmt_10_bold,
                            &badge_txt,
                            badge_r,
                            &b.accent,
                            false,
                            true,
                            true,
                            None,
                        );
                    } else if let Some(mode @ (TaskDropMode::Before | TaskDropMode::After)) =
                        drop_mode
                    {
                        let ly = if mode == TaskDropMode::Before {
                            card_r.y
                        } else {
                            card_r.y + card_r.h
                        };
                        rt.FillEllipse(
                            &windows::Win32::Graphics::Direct2D::D2D1_ELLIPSE {
                                point: windows::Win32::Graphics::Direct2D::Common::D2D_POINT_2F {
                                    x: card_r.x + 3.5,
                                    y: ly,
                                },
                                radiusX: 3.5,
                                radiusY: 3.5,
                            },
                            &b.accent,
                        );
                        rt.FillRoundedRectangle(
                            &DipRect::new(card_r.x + 3.0, ly - 1.5, card_r.w - 5.0, 3.0)
                                .rounded(1.5),
                            &b.accent,
                        );
                    }
                }

                y += card_h + 6.0;
            }
            rt.PopAxisAlignedClip();

            // Floating drag preview card following the pointer
            if s.dragging && !s.drag_title.is_empty() {
                let (px, py) = s.last_pointer;
                let preview_w = (left_w - 60.0).clamp(160.0, 300.0);
                let preview_r = DipRect::new(
                    (px - 24.0).clamp(10.0, left_w - preview_w - 10.0),
                    (py - 18.0).clamp(list_top, ch - footer_h - 36.0),
                    preview_w,
                    36.0,
                );
                rt.FillRoundedRectangle(&preview_r.rounded(10.0), &b.card_drag);
                rt.DrawRoundedRectangle(&preview_r.rounded(10.0), &b.accent, 1.5, None);
                s.d2d.draw_text_layout(
                    &rt,
                    &s.d2d.fmt_13,
                    &s.drag_title,
                    DipRect::new(preview_r.x + 12.0, preview_r.y, preview_r.w - 24.0, 36.0),
                    &b.fg,
                    false,
                    false,
                    true,
                    None,
                );
            }

            let is_task_sb_drag = matches!(s.scroll_drag, Some(ScrollDrag::Task(_)));
            s.task_sb_thumb = draw_scrollbar(
                &rt,
                &b,
                list_rect,
                s.task_content_h,
                s.task_scroll,
                s.task_sb_hovered,
                is_task_sb_drag,
            );
        }

        // Bottom add task button + status
        let add_r = DipRect::new(27.0, ch - 82.0, left_w - 54.0, 44.0);
        rt.FillRoundedRectangle(&add_r.rounded(8.0), &b.soft);
        if s.hovered.as_ref() == Some(&Hit::BtnAddTask) {
            rt.DrawRoundedRectangle(&add_r.rounded(8.0), &b.accent_soft, 1.0, None);
        }
        s.d2d.draw_text_layout(
            &rt,
            &s.d2d.fmt_14,
            &t("＋   添加任务"),
            add_r,
            &b.accent,
            false,
            true,
            true,
            None,
        );
        reg_hit(
            &mut s.hits,
            &s.hovered,
            &s.tooltip_hit,
            add_r,
            Hit::BtnAddTask,
        );

        let status_str = s.status_raw.clone().unwrap_or_else(|| t(&s.status_key));
        s.d2d.draw_text_layout(
            &rt,
            &s.d2d.fmt_10,
            &status_str,
            DipRect::new(12.0, ch - 30.0, left_w - 24.0, 18.0),
            if s.status_is_error {
                &b.danger
            } else {
                &b.muted
            },
            false,
            true,
            true,
            None,
        );

        // AI Chat side panel
        if s.ai_open {
            let div_x = left_w;
            rt.FillRectangle(&DipRect::new(div_x, 0.0, 1.0, ch).d2d(), &b.line);
            let chat_x = div_x + 1.0;

            s.d2d.draw_text_layout(
                &rt,
                &s.d2d.fmt_17,
                &t("任务伙伴"),
                DipRect::new(chat_x + 23.0, 18.0, 180.0, 24.0),
                &b.fg,
                false,
                false,
                true,
                None,
            );
            s.d2d.draw_text_layout(
                &rt,
                &s.d2d.fmt_10,
                &t("一起把事情理清楚"),
                DipRect::new(chat_x + 23.0, 44.0, 200.0, 16.0),
                &b.muted,
                false,
                false,
                true,
                None,
            );

            let chat_btns = [
                (Hit::ChatClose, "›"),
                (Hit::ChatCfg, "⚙"),
                (Hit::ChatNew, "↺"),
            ];
            let mut cbx = cw - 42.0;
            for (hit, icon) in chat_btns {
                let r = DipRect::new(cbx, 20.0, 28.0, 28.0);
                if s.hovered.as_ref() == Some(&hit) {
                    rt.FillRoundedRectangle(&r.rounded(7.0), &b.soft);
                }
                s.d2d.draw_text_layout(
                    &rt,
                    &s.d2d.fmt_icon_15,
                    icon,
                    r,
                    &b.fg,
                    false,
                    true,
                    true,
                    None,
                );
                reg_hit(&mut s.hits, &s.hovered, &s.tooltip_hit, r, hit);
                cbx -= 30.0;
            }

            let chat_top = 70.0;
            let chat_bottom = ch - 144.0;
            let chat_view = DipRect::new(
                chat_x,
                chat_top,
                (cw - chat_x).max(80.0),
                (chat_bottom - chat_top).max(60.0),
            );
            s.chat_view_rect = chat_view;

            let inner_w = (chat_view.w - 38.0).max(120.0);
            // Compute total chat height first so we can auto-scroll to end and clamp scroll
            let mut measured_h = 6.0f32;
            if s.chat_entries.is_empty() {
                let intro = t("AI 可以陪你聊聊，也可以帮你拆解、调整任务。你要求修改时，结果会直接出现在左侧清单中。");
                let (_, ih) =
                    s.d2d
                        .measure_text(&s.d2d.fmt_13, &intro, inner_w - 42.0, Some(23.0));
                measured_h += ih + 20.0 + 12.0;
                for sug in [
                    "帮我看看今天的任务安排",
                    "把一个大任务拆成容易开始的小步骤",
                ] {
                    let st = t(sug);
                    let (_, sh) = s.d2d.measure_text(&s.d2d.fmt_13, &st, inner_w - 28.0, None);
                    measured_h += sh + 14.0 + 6.0;
                }
            } else {
                for entry in &s.chat_entries {
                    match entry {
                        ChatEntry::Bubble { text, is_user } => {
                            let lm = if *is_user { 32.0 } else { 0.0 };
                            let rm = if *is_user { 0.0 } else { 16.0 };
                            let bw = (inner_w - lm - rm).max(80.0);
                            let (_, bh) =
                                s.d2d
                                    .measure_text(&s.d2d.fmt_13, text, bw - 26.0, Some(23.0));
                            measured_h += bh + 20.0 + 10.0;
                        }
                        ChatEntry::UndoCard {
                            summary,
                            can_undo,
                            ..
                        } => {
                            let (_, sh) =
                                s.d2d
                                    .measure_text(&s.d2d.fmt_11, summary, inner_w - 12.0, None);
                            measured_h += sh + 4.0 + if *can_undo { 36.0 } else { 26.0 };
                        }
                    }
                }
            }
            s.chat_content_h = measured_h.max(0.0);
            let max_chat_scroll = (s.chat_content_h - chat_view.h).max(0.0);
            if s.scroll_chat_to_end {
                s.chat_scroll = max_chat_scroll;
                s.scroll_chat_to_end = false;
            } else {
                s.chat_scroll = s.chat_scroll.clamp(0.0, max_chat_scroll);
            }

            rt.PushAxisAlignedClip(
                &chat_view.d2d(),
                windows::Win32::Graphics::Direct2D::D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
            );
            let mut cy = chat_top + 6.0 - s.chat_scroll;

            if s.chat_entries.is_empty() {
                let intro = t("AI 可以陪你聊聊，也可以帮你拆解、调整任务。你要求修改时，结果会直接出现在左侧清单中。");
                let (_, ih) =
                    s.d2d
                        .measure_text(&s.d2d.fmt_13, &intro, inner_w - 42.0, Some(23.0));
                let card_r = DipRect::new(chat_x + 19.0, cy, inner_w - 16.0, ih + 20.0);
                let text_r = DipRect::new(card_r.x + 13.0, card_r.y + 10.0, card_r.w - 26.0, ih);
                rt.FillRoundedRectangle(&card_r.rounded(12.0), &b.card);
                s.d2d.draw_selectable_text(
                    &rt,
                    &s.d2d.fmt_13,
                    &intro,
                    text_r,
                    &b.fg,
                    &b.sel_bg,
                    selected_text_for(s, &SelectTarget::Welcome),
                    Some(23.0),
                );
                s.selectables.push(SelectableRegion {
                    target: SelectTarget::Welcome,
                    rect: text_r,
                    text: intro,
                    is_poem: false,
                });
                s.hits.push((card_r, Hit::ChatWelcome));
                cy += card_r.h + 12.0;

                for (idx, sug) in [
                    "帮我看看今天的任务安排",
                    "把一个大任务拆成容易开始的小步骤",
                ]
                .iter()
                .enumerate()
                {
                    let st = t(sug);
                    let (sw, sh) = s.d2d.measure_text(&s.d2d.fmt_13, &st, inner_w - 28.0, None);
                    let sr = DipRect::new(chat_x + 19.0, cy, (sw + 24.0).min(inner_w), sh + 14.0);
                    rt.FillRoundedRectangle(&sr.rounded(8.0), &b.soft);
                    if s.hovered.as_ref() == Some(&Hit::ChatSuggest(idx)) {
                        rt.DrawRoundedRectangle(&sr.rounded(8.0), &b.accent_soft, 1.0, None);
                    }
                    s.d2d.draw_text_layout(
                        &rt,
                        &s.d2d.fmt_13,
                        &st,
                        DipRect::new(sr.x + 12.0, sr.y + 7.0, sr.w - 24.0, sh),
                        &b.fg,
                        false,
                        false,
                        true,
                        None,
                    );
                    s.hits.push((sr, Hit::ChatSuggest(idx)));
                    cy += sr.h + 6.0;
                }
            } else {
                for (idx, entry) in s.chat_entries.iter().enumerate() {
                    match entry {
                        ChatEntry::Bubble { text, is_user } => {
                            let lm = if *is_user { 32.0 } else { 0.0 };
                            let rm = if *is_user { 0.0 } else { 16.0 };
                            let bw = (inner_w - lm - rm).max(80.0);
                            let (_, bh) =
                                s.d2d
                                    .measure_text(&s.d2d.fmt_13, text, bw - 26.0, Some(23.0));
                            let br = DipRect::new(chat_x + 19.0 + lm, cy, bw, bh + 20.0);
                            let text_r =
                                DipRect::new(br.x + 13.0, br.y + 10.0, bw - 26.0, bh);
                            if br.y + br.h > chat_top - 10.0 && br.y < chat_bottom + 10.0 {
                                rt.FillRoundedRectangle(
                                    &br.rounded(12.0),
                                    if *is_user { &b.soft } else { &b.card },
                                );
                                s.d2d.draw_selectable_text(
                                    &rt,
                                    &s.d2d.fmt_13,
                                    text,
                                    text_r,
                                    &b.fg,
                                    &b.sel_bg,
                                    selected_text_for(s, &SelectTarget::Bubble(idx)),
                                    Some(23.0),
                                );
                                s.selectables.push(SelectableRegion {
                                    target: SelectTarget::Bubble(idx),
                                    rect: text_r,
                                    text: text.clone(),
                                    is_poem: false,
                                });
                                s.hits.push((br, Hit::ChatBubble(idx)));
                            }
                            cy += br.h + 10.0;
                        }
                        ChatEntry::UndoCard {
                            summary,
                            can_undo,
                            status,
                            ..
                        } => {
                            let (_, sh) =
                                s.d2d
                                    .measure_text(&s.d2d.fmt_11, summary, inner_w - 12.0, None);
                            s.d2d.draw_text_layout(
                                &rt,
                                &s.d2d.fmt_11,
                                summary,
                                DipRect::new(chat_x + 19.0, cy, inner_w - 12.0, sh),
                                &b.accent,
                                false,
                                false,
                                false,
                                None,
                            );
                            cy += sh + 4.0;
                            if *can_undo {
                                let lbl = status
                                    .as_deref()
                                    .map(t)
                                    .unwrap_or_else(|| t("撤销这次修改"));
                                let (uw, _) =
                                    s.d2d.measure_text(&s.d2d.fmt_11, &lbl, 240.0, None);
                                let ur = DipRect::new(chat_x + 19.0, cy, uw + 18.0, 26.0);
                                rt.FillRoundedRectangle(&ur.rounded(6.0), &b.soft);
                                if status.is_none()
                                    && s.hovered.as_ref() == Some(&Hit::ChatUndo(idx))
                                {
                                    rt.DrawRoundedRectangle(
                                        &ur.rounded(6.0),
                                        &b.accent_soft,
                                        1.0,
                                        None,
                                    );
                                }
                                s.d2d.draw_text_layout(
                                    &rt,
                                    &s.d2d.fmt_11,
                                    &lbl,
                                    ur,
                                    if status.is_none() { &b.fg } else { &b.muted },
                                    false,
                                    true,
                                    true,
                                    None,
                                );
                                if status.is_none() {
                                    s.hits.push((ur, Hit::ChatUndo(idx)));
                                }
                                cy += 36.0;
                            } else {
                                s.d2d.draw_text_layout(
                                    &rt,
                                    &s.d2d.fmt_10,
                                    &t("清单已有其他修改，本轮不提供整体撤销"),
                                    DipRect::new(chat_x + 19.0, cy, inner_w - 12.0, 18.0),
                                    &b.muted,
                                    false,
                                    false,
                                    true,
                                    None,
                                );
                                cy += 26.0;
                            }
                        }
                    }
                }
            }
            rt.PopAxisAlignedClip();

            let is_chat_sb_drag = matches!(s.scroll_drag, Some(ScrollDrag::Chat(_)));
            s.chat_sb_thumb = draw_scrollbar(
                &rt,
                &b,
                chat_view,
                s.chat_content_h,
                s.chat_scroll,
                s.chat_sb_hovered,
                is_chat_sb_drag,
            );

            // Composer rounded card border
            if s.composer_frame.w > 0.0 && s.composer_frame.h > 0.0 {
                rt.FillRoundedRectangle(&s.composer_frame.rounded(8.0), &b.card);
                rt.DrawRoundedRectangle(&s.composer_frame.rounded(8.0), &b.line, 1.0, None);
            }

            // Composer footer
            s.d2d.draw_text_layout(
                &rt,
                &s.d2d.fmt_10,
                &t("Enter 发送 · Shift+Enter 换行"),
                DipRect::new(chat_x + 20.0, ch - 46.0, 230.0, 28.0),
                &b.muted,
                false,
                false,
                true,
                None,
            );
            let send_lbl = t(if s.ai_busy { "停止 □" } else { "发送 ↑" });
            let (sw, _) = s.d2d.measure_text(&s.d2d.fmt_13, &send_lbl, 120.0, None);
            let send_r = DipRect::new(cw - 20.0 - (sw + 24.0), ch - 48.0, sw + 24.0, 30.0);
            rt.FillRoundedRectangle(&send_r.rounded(7.0), &b.soft);
            if s.hovered.as_ref() == Some(&Hit::ChatSend) {
                rt.DrawRoundedRectangle(&send_r.rounded(7.0), &b.accent_soft, 1.0, None);
            }
            s.d2d.draw_text_layout(
                &rt,
                &s.d2d.fmt_13,
                &send_lbl,
                send_r,
                &b.accent,
                false,
                true,
                true,
                None,
            );
            reg_hit(
                &mut s.hits,
                &s.hovered,
                &s.tooltip_hit,
                send_r,
                Hit::ChatSend,
            );
        }

        if let Some((anchor, hit)) = tip_anchor {
            if let Some(tip) = main_tooltip_text(&hit) {
                draw_tooltip(&rt, &s.d2d, &b, anchor, &tip, cw, ch);
            }
        }

        if rt.EndDraw(None, None).is_err() {
            s.rt = None;
            s.brushes = None;
        }
    }
}

fn show_composer_context_menu(s: &mut MainWindowState) {
    let mut start: u32 = 0;
    let mut end: u32 = 0;
    unsafe {
        let _ = SendMessageW(
            s.composer_hwnd,
            EM_GETSEL,
            WPARAM(&mut start as *mut u32 as usize),
            LPARAM(&mut end as *mut u32 as isize),
        );
    }
    let has_sel = end > start;
    let has_text = unsafe { GetWindowTextLengthW(s.composer_hwnd) } > 0;
    let mut pt = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut pt);
    }

    let cmd = show_themed_popup_menu(
        s.hwnd,
        s.palette,
        pt.x,
        pt.y,
        false,
        vec![
            MenuEntry::Item {
                id: 1,
                icon: "✂".to_string(),
                label: t("剪切"),
                destructive: false,
                disabled: !has_sel,
            },
            MenuEntry::Item {
                id: 2,
                icon: "⧉".to_string(),
                label: t("复制"),
                destructive: false,
                disabled: !has_sel,
            },
            MenuEntry::Item {
                id: 3,
                icon: "📋".to_string(),
                label: t("粘贴"),
                destructive: false,
                disabled: !clipboard_has_text(),
            },
            MenuEntry::Separator,
            MenuEntry::Item {
                id: 4,
                icon: "≡".to_string(),
                label: t("全选"),
                destructive: false,
                disabled: !has_text,
            },
        ],
    );
    unsafe {
        match cmd {
            Some(1) => {
                let _ = SendMessageW(s.composer_hwnd, WM_CUT, WPARAM(0), LPARAM(0));
            }
            Some(2) => {
                let _ = SendMessageW(s.composer_hwnd, WM_COPY, WPARAM(0), LPARAM(0));
            }
            Some(3) => {
                let _ = SendMessageW(s.composer_hwnd, WM_PASTE_MSG, WPARAM(0), LPARAM(0));
            }
            Some(4) => {
                let _ = SendMessageW(s.composer_hwnd, EM_SETSEL, WPARAM(0), LPARAM(-1));
            }
            _ => {}
        }
    }
}

fn show_selectable_context_menu(s: &mut MainWindowState, target: SelectTarget) {
    let Some(region) = s.selectables.iter().find(|r| r.target == target) else {
        return;
    };
    let full_text = region.text.clone();
    let sel_text = selected_text_for(s, &target)
        .map(|(a, b)| utf16_slice(&full_text, a, b))
        .unwrap_or_default();
    let mut pt = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut pt);
    }

    let cmd = show_themed_popup_menu(
        s.hwnd,
        s.palette,
        pt.x,
        pt.y,
        false,
        vec![
            MenuEntry::Item {
                id: 1,
                icon: "⧉".to_string(),
                label: t("复制"),
                destructive: false,
                disabled: sel_text.is_empty(),
            },
            MenuEntry::Item {
                id: 2,
                icon: "≡".to_string(),
                label: t("全选"),
                destructive: false,
                disabled: full_text.is_empty(),
            },
            MenuEntry::Item {
                id: 3,
                icon: "⧉".to_string(),
                label: t("复制全部文字"),
                destructive: false,
                disabled: full_text.is_empty(),
            },
        ],
    );
    match cmd {
        Some(1) => copy_text_to_clipboard(s.hwnd, &sel_text),
        Some(2) => {
            let len = full_text.encode_utf16().count() as u32;
            s.selection = Some(ActiveSelection {
                target,
                anchor: 0,
                caret: len,
            });
            unsafe {
                let _ = InvalidateRect(s.hwnd, None, false);
            }
        }
        Some(3) => copy_text_to_clipboard(s.hwnd, &full_text),
        _ => {}
    }
}

fn update_drop_target_at_pointer(s: &mut MainWindowState, did: &str) {
    let (px, py) = s.last_pointer;
    let mut next_drop = None;
    if s.task_view_rect.contains(px, py) {
        for cr in &s.card_rects {
            if cr.rect.contains(px, py) {
                let m = TaskStore::resolve_drop_mode(py - cr.rect.y, cr.rect.h);
                if s.store.can_drop(did, &cr.id, m) {
                    next_drop = Some((cr.id.clone(), m));
                }
                break;
            }
        }
    }
    s.drop_target = next_drop;
}

unsafe extern "system" fn composer_edit_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut MainWindowState;
    if !ptr.is_null() {
        let s = &mut *ptr;
        if msg == WM_CONTEXTMENU {
            show_composer_context_menu(s);
            return LRESULT(0);
        }
        if msg == WM_CHAR && s.swallow_return_char {
            let ch = wparam.0 as u32;
            if ch == 0x0D || ch == 0x0A {
                s.swallow_return_char = false;
                return LRESULT(0);
            }
            s.swallow_return_char = false;
        }
        if msg == WM_KEYDOWN {
            let ctrl = GetKeyState(VK_CONTROL.0 as i32) < 0;
            let shift = GetKeyState(VK_SHIFT.0 as i32) < 0;
            let alt = GetKeyState(VK_MENU.0 as i32) < 0;
            if ctrl && wparam.0 == b'A' as usize {
                let _ = SendMessageW(hwnd, EM_SETSEL, WPARAM(0), LPARAM(-1));
                return LRESULT(0);
            }
            if wparam.0 == 0x0D && !shift && !alt {
                s.swallow_return_char = true;
                send_ai_message(s);
                return LRESULT(0);
            }
        }
        let proc: unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT =
            std::mem::transmute(s.prev_composer_proc);
        return CallWindowProcW(Some(proc), hwnd, msg, wparam, lparam);
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

unsafe extern "system" fn main_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if let Some(res) = handle_themed_menu_msg(msg, lparam) {
        return res;
    }

    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut MainWindowState;
    if ptr.is_null() {
        if msg == WM_NCCALCSIZE && wparam.0 != 0 {
            return LRESULT(0);
        }
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    let s = &mut *ptr;

    if msg == activate_msg() {
        show_and_restore(hwnd);
        return LRESULT(0);
    } else if msg == open_note_msg() || msg == WM_APP_OPEN_NOTE_FROM_NOTE {
        open_new_note(s);
        return LRESULT(0);
    } else if msg == taskbar_created_msg() {
        if let Some(ref mut tray) = s.tray {
            tray.add();
        }
        return LRESULT(0);
    }

    match msg {
        WM_NCCALCSIZE if wparam.0 != 0 => LRESULT(0),
        WM_ERASEBKGND => LRESULT(1),
        WM_GETMINMAXINFO => {
            let mmi = &mut *(lparam.0 as *mut MINMAXINFO);
            let scale = dpi_scale(hwnd);
            let wa = work_area_for_hwnd(hwnd);
            mmi.ptMaxPosition.x = wa.left;
            mmi.ptMaxPosition.y = wa.top;
            mmi.ptMaxSize.x = wa.right - wa.left;
            mmi.ptMaxSize.y = wa.bottom - wa.top;
            mmi.ptMinTrackSize.x =
                ((if s.ai_open { 790.0 } else { 380.0 }) * scale).round() as i32;
            mmi.ptMinTrackSize.y = (560.0 * scale).round() as i32;
            LRESULT(0)
        }
        WM_NCHITTEST => {
            if IsZoomed(hwnd).as_bool() {
                return LRESULT(HTCLIENT as isize);
            }
            let mut pt = POINT {
                x: (lparam.0 & 0xFFFF) as i16 as i32,
                y: ((lparam.0 >> 16) & 0xFFFF) as i16 as i32,
            };
            let _ = ScreenToClient(hwnd, &mut pt);
            let mut rc = RECT::default();
            let _ = GetClientRect(hwnd, &mut rc);
            let b = (6.0 * dpi_scale(hwnd)).round() as i32;
            let ht = match (
                pt.x < b,
                pt.x >= rc.right - b,
                pt.y < b,
                pt.y >= rc.bottom - b,
            ) {
                (true, _, true, _) => HTTOPLEFT,
                (_, true, true, _) => HTTOPRIGHT,
                (true, _, _, true) => HTBOTTOMLEFT,
                (_, true, _, true) => HTBOTTOMRIGHT,
                (true, _, _, _) => HTLEFT,
                (_, true, _, _) => HTRIGHT,
                (_, _, true, _) => HTTOP,
                (_, _, _, true) => HTBOTTOM,
                _ => HTCLIENT,
            };
            LRESULT(ht as isize)
        }
        WM_SIZE => {
            if let Some(ref rt) = s.rt {
                let w = (lparam.0 & 0xFFFF) as u32;
                let h = ((lparam.0 >> 16) & 0xFFFF) as u32;
                let _ = rt.Resize(&windows::Win32::Graphics::Direct2D::Common::D2D_SIZE_U {
                    width: w.max(1),
                    height: h.max(1),
                });
            }
            layout_composer(s);
            let _ = InvalidateRect(hwnd, None, false);
            LRESULT(0)
        }
        WM_CTLCOLOREDIT => {
            let hdc = HDC(wparam.0 as _);
            SetTextColor(hdc, s.palette.fg.colorref());
            SetBkColor(hdc, s.palette.card.colorref());
            LRESULT(s.card_brush.0 as _)
        }
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let _ = BeginPaint(hwnd, &mut ps);
            paint_main(s);
            let _ = EndPaint(hwnd, &ps);
            LRESULT(0)
        }
        WM_KEYDOWN | WM_SYSKEYDOWN => {
            let vk = wparam.0 as u32;
            if vk == 0x1B {
                if s.dragging || s.drag_id.is_some() {
                    s.drag_id = None;
                    s.dragging = false;
                    s.drop_target = None;
                    let _ = KillTimer(hwnd, TIMER_AUTOSCROLL);
                    let _ = ReleaseCapture();
                    let _ = InvalidateRect(hwnd, None, false);
                    return LRESULT(0);
                }
                if s.selection.take().is_some() {
                    let _ = InvalidateRect(hwnd, None, false);
                    return LRESULT(0);
                }
            }
            if GetKeyState(VK_CONTROL.0 as i32) < 0 && vk == b'C' as u32 {
                if copy_active_selection(s) {
                    return LRESULT(0);
                }
            }
            if !s.capturing_shortcut && matches_shortcut_vk(&s.state.note_shortcut, vk) {
                open_new_note(s);
                return LRESULT(0);
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_HOTKEY => {
            if wparam.0 as i32 == HOTKEY_ID && !s.capturing_shortcut {
                open_new_note(s);
            }
            LRESULT(0)
        }
        WM_TRAY_CALLBACK => {
            let action = (lparam.0 as usize) & 0xFFFF;
            if action == 0x202 || action == 0x203 {
                show_and_restore(hwnd);
            } else if action == 0x205 || action == 0x7B {
                if let Some(ref tray) = s.tray {
                    if let Some(cmd) = tray.show_menu(s.palette) {
                        if cmd == CMD_TRAY_RESTORE {
                            show_and_restore(hwnd);
                        } else if cmd == CMD_TRAY_EXIT {
                            s.exit_requested = true;
                            let _ = PostMessageW(hwnd, WM_CLOSE, WPARAM(0), LPARAM(0));
                        }
                    }
                }
            }
            LRESULT(0)
        }
        WM_APP_STORE_CHANGED => {
            queue_save(s);
            LRESULT(0)
        }
        WM_APP_AI_EVENT => {
            let msgs: Vec<AiAsyncMsg> = s.ai_queue.lock().unwrap().drain(..).collect();
            for m in msgs {
                match m {
                    AiAsyncMsg::Progress(n) => {
                        if let Some(ChatEntry::Bubble {
                            text,
                            is_user: false,
                        }) = s.chat_entries.last_mut()
                        {
                            *text = f1("正在整理任务… 已执行 {0} 项操作", n);
                        }
                        s.scroll_chat_to_end = true;
                    }
                    AiAsyncMsg::Finished(res) => {
                        s.ai_busy = false;
                        s.ai_cancel = None;
                        match res {
                            Ok(turn) => {
                                if let Some(ChatEntry::Bubble {
                                    text,
                                    is_user: false,
                                }) = s.chat_entries.last_mut()
                                {
                                    *text = turn.error.unwrap_or(turn.text);
                                }
                                if !turn.operations.is_empty() {
                                    if !s.ai_open {
                                        toggle_ai(s, true);
                                    }
                                    let summary = turn
                                        .operations
                                        .iter()
                                        .map(|o| format!("✓ {}", o.detail))
                                        .collect::<Vec<_>>()
                                        .join("\n");
                                    s.chat_entries.push(ChatEntry::UndoCard {
                                        summary,
                                        before: turn.before,
                                        revision: turn.after_revision,
                                        can_undo: turn.can_undo,
                                        status: None,
                                    });
                                }
                            }
                            Err(e) => {
                                if let Some(ChatEntry::Bubble {
                                    text,
                                    is_user: false,
                                }) = s.chat_entries.last_mut()
                                {
                                    *text = e;
                                }
                            }
                        }
                        while s.chat_entries.len() > 100 {
                            s.chat_entries.remove(0);
                        }
                        s.scroll_chat_to_end = true;
                        if s.ai_open {
                            let _ = SetFocus(s.composer_hwnd);
                        }
                    }
                }
            }
            let _ = InvalidateRect(hwnd, None, false);
            LRESULT(0)
        }
        WM_APP_NOTE_CLOSED => {
            let nh = wparam.0 as isize;
            s.open_notes.retain(|h| h.0 as isize != nh);
            LRESULT(0)
        }
        WM_TIMER => {
            if wparam.0 == TIMER_SAVE {
                save_now(s);
            } else if wparam.0 == TIMER_AUTOSCROLL && s.dragging {
                let (_, py) = s.last_pointer;
                let max_scroll = (s.task_content_h - s.task_view_rect.h).max(0.0);
                if py < s.task_view_rect.y + 28.0 {
                    s.task_scroll = (s.task_scroll - 16.0).clamp(0.0, max_scroll);
                    if let Some(did) = s.drag_id.clone() {
                        update_drop_target_at_pointer(s, &did);
                    }
                    let _ = InvalidateRect(hwnd, None, false);
                } else if py > s.task_view_rect.y + s.task_view_rect.h - 28.0 {
                    s.task_scroll = (s.task_scroll + 16.0).clamp(0.0, max_scroll);
                    if let Some(did) = s.drag_id.clone() {
                        update_drop_target_at_pointer(s, &did);
                    }
                    let _ = InvalidateRect(hwnd, None, false);
                }
            } else if wparam.0 == TIMER_TOOLTIP {
                let _ = KillTimer(hwnd, TIMER_TOOLTIP);
                s.tooltip_hit = s.hovered.clone();
                let _ = InvalidateRect(hwnd, None, false);
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let scale = dpi_scale(hwnd);
            let px = ((lparam.0 & 0xFFFF) as i16 as f32) / scale;
            let py = (((lparam.0 >> 16) & 0xFFFF) as i16 as f32) / scale;
            s.last_pointer = (px, py);

            if let Some(ref sd) = s.scroll_drag {
                match *sd {
                    ScrollDrag::Task(offset) => {
                        let track_h = (s.task_view_rect.h - 8.0).max(1.0);
                        let thumb_h = s.task_sb_thumb.map(|t| t.h).unwrap_or(26.0);
                        let span = (track_h - thumb_h).max(1.0);
                        let frac = ((py - (s.task_view_rect.y + 4.0) - offset) / span)
                            .clamp(0.0, 1.0);
                        let max_s = (s.task_content_h - s.task_view_rect.h).max(0.0);
                        s.task_scroll = frac * max_s;
                    }
                    ScrollDrag::Chat(offset) => {
                        let track_h = (s.chat_view_rect.h - 8.0).max(1.0);
                        let thumb_h = s.chat_sb_thumb.map(|t| t.h).unwrap_or(26.0);
                        let span = (track_h - thumb_h).max(1.0);
                        let frac = ((py - (s.chat_view_rect.y + 4.0) - offset) / span)
                            .clamp(0.0, 1.0);
                        let max_s = (s.chat_content_h - s.chat_view_rect.h).max(0.0);
                        s.chat_scroll = frac * max_s;
                    }
                }
                let _ = InvalidateRect(hwnd, None, false);
                return LRESULT(0);
            }

            if s.selecting_drag {
                if let Some(ref mut sel) = s.selection {
                    if let Some(region) = s.selectables.iter().find(|r| r.target == sel.target) {
                        let fmt = if region.is_poem {
                            &s.d2d.fmt_poem
                        } else {
                            &s.d2d.fmt_13
                        };
                        let lh = if region.is_poem { Some(35.0) } else { Some(23.0) };
                        sel.caret = s
                            .d2d
                            .hit_test_text_pos(fmt, &region.text, region.rect, px, py, lh);
                        let _ = InvalidateRect(hwnd, None, false);
                    }
                }
                if let Ok(cur) = LoadCursorW(None, IDC_IBEAM) {
                    SetCursor(cur);
                }
                return LRESULT(0);
            }

            if let Some(did) = s.drag_id.clone() {
                if !s.dragging
                    && ((px - s.drag_origin.0).abs() >= 6.0
                        || (py - s.drag_origin.1).abs() >= 6.0)
                {
                    s.dragging = true;
                    let _ = SetTimer(hwnd, TIMER_AUTOSCROLL, 30, None);
                }
                if s.dragging {
                    update_drop_target_at_pointer(s, &did);
                    let _ = InvalidateRect(hwnd, None, false);
                    return LRESULT(0);
                }
            }

            let t_hov = s.task_sb_thumb.map(|t| t.contains(px, py)).unwrap_or(false);
            let c_hov = s.chat_sb_thumb.map(|t| t.contains(px, py)).unwrap_or(false);
            let hit = s
                .hits
                .iter()
                .rev()
                .find(|(r, _)| r.contains(px, py))
                .map(|(_, h)| h.clone());
            let cursor_id = match hit {
                Some(Hit::TaskDrag(_)) => IDC_SIZEALL,
                Some(Hit::PoemText) | Some(Hit::ChatWelcome) | Some(Hit::ChatBubble(_)) => {
                    IDC_IBEAM
                }
                Some(Hit::HeaderDrag) | None => IDC_ARROW,
                _ => IDC_HAND,
            };
            if let Ok(cur) = LoadCursorW(None, cursor_id) {
                SetCursor(cur);
            }
            if hit != s.hovered || t_hov != s.task_sb_hovered || c_hov != s.chat_sb_hovered {
                s.hovered = hit.clone();
                s.task_sb_hovered = t_hov;
                s.chat_sb_hovered = c_hov;
                s.tooltip_hit = None;
                let _ = KillTimer(hwnd, TIMER_TOOLTIP);
                if hit.as_ref().and_then(main_tooltip_text).is_some() {
                    let _ = SetTimer(hwnd, TIMER_TOOLTIP, 450, None);
                }
                let _ = InvalidateRect(hwnd, None, false);
            }
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let scale = dpi_scale(hwnd);
            let px = ((lparam.0 & 0xFFFF) as i16 as f32) / scale;
            let py = (((lparam.0 >> 16) & 0xFFFF) as i16 as f32) / scale;
            s.tooltip_hit = None;
            let _ = KillTimer(hwnd, TIMER_TOOLTIP);
            let _ = SetFocus(hwnd);

            if let Some(thumb) = s.task_sb_thumb {
                if thumb.contains(px, py) {
                    s.scroll_drag = Some(ScrollDrag::Task(py - thumb.y));
                    SetCapture(hwnd);
                    let _ = InvalidateRect(hwnd, None, false);
                    return LRESULT(0);
                }
            }
            if let Some(thumb) = s.chat_sb_thumb {
                if thumb.contains(px, py) {
                    s.scroll_drag = Some(ScrollDrag::Chat(py - thumb.y));
                    SetCapture(hwnd);
                    let _ = InvalidateRect(hwnd, None, false);
                    return LRESULT(0);
                }
            }

            let hit = s
                .hits
                .iter()
                .rev()
                .find(|(r, _)| r.contains(px, py))
                .map(|(_, h)| h.clone());

            let is_selectable = matches!(
                hit,
                Some(Hit::PoemText) | Some(Hit::ChatWelcome) | Some(Hit::ChatBubble(_))
            );
            if !is_selectable && s.selection.take().is_some() {
                let _ = InvalidateRect(hwnd, None, false);
            }

            match hit {
                Some(Hit::BtnClose) => {
                    let _ = PostMessageW(hwnd, WM_CLOSE, WPARAM(0), LPARAM(0));
                }
                Some(Hit::BtnMin) => {
                    let _ = ShowWindow(hwnd, SW_MINIMIZE);
                }
                Some(Hit::BtnSettings) => open_settings(s),
                Some(Hit::BtnNewNote) => open_new_note(s),
                Some(Hit::PoemText) => {
                    if let Some(reg) = s.selectables.iter().find(|r| r.target == SelectTarget::Poem)
                    {
                        let pos = s.d2d.hit_test_text_pos(
                            &s.d2d.fmt_poem,
                            &reg.text,
                            reg.rect,
                            px,
                            py,
                            Some(35.0),
                        );
                        s.selection = Some(ActiveSelection {
                            target: SelectTarget::Poem,
                            anchor: pos,
                            caret: pos,
                        });
                        s.selecting_drag = true;
                        SetCapture(hwnd);
                        let _ = InvalidateRect(hwnd, None, false);
                    }
                }
                Some(Hit::ChatWelcome) => {
                    if let Some(reg) = s
                        .selectables
                        .iter()
                        .find(|r| r.target == SelectTarget::Welcome)
                    {
                        let pos = s.d2d.hit_test_text_pos(
                            &s.d2d.fmt_13,
                            &reg.text,
                            reg.rect,
                            px,
                            py,
                            Some(23.0),
                        );
                        s.selection = Some(ActiveSelection {
                            target: SelectTarget::Welcome,
                            anchor: pos,
                            caret: pos,
                        });
                        s.selecting_drag = true;
                        SetCapture(hwnd);
                        let _ = InvalidateRect(hwnd, None, false);
                    }
                }
                Some(Hit::ChatBubble(idx)) => {
                    let target = SelectTarget::Bubble(idx);
                    if let Some(reg) = s.selectables.iter().find(|r| r.target == target) {
                        let pos = s.d2d.hit_test_text_pos(
                            &s.d2d.fmt_13,
                            &reg.text,
                            reg.rect,
                            px,
                            py,
                            Some(23.0),
                        );
                        s.selection = Some(ActiveSelection {
                            target,
                            anchor: pos,
                            caret: pos,
                        });
                        s.selecting_drag = true;
                        SetCapture(hwnd);
                        let _ = InvalidateRect(hwnd, None, false);
                    }
                }
                Some(Hit::BtnRefreshPoem) => {
                    if let Some(ref cat) = s.poem_catalog {
                        let (idx, txt) = cat.pick(s.state.previous_poem);
                        s.state.previous_poem = idx;
                        s.poem_text = txt.replace('，', "，\n");
                    }
                    queue_save(s);
                }
                Some(Hit::BtnToggleAi) => toggle_ai(s, !s.ai_open),
                Some(Hit::BtnUndoTask) => match s.store.undo() {
                    Ok(true) => {
                        if let Ok(mut c) = s.ai.try_lock() {
                            c.clear();
                        }
                    }
                    Ok(false) => {}
                    Err(e) => {
                        s.status_raw = Some(e);
                        s.status_is_error = true;
                        let _ = InvalidateRect(hwnd, None, false);
                    }
                },
                Some(Hit::BtnShowCompleted) => {
                    s.state.show_completed = !s.state.show_completed;
                    queue_save(s);
                }
                Some(Hit::BtnAddTask) => open_edit_task(s, None, None),
                Some(Hit::TaskDrag(id)) => {
                    let found = s
                        .store
                        .snapshot()
                        .tasks
                        .into_iter()
                        .find(|t| t.id == id);
                    if let Some(task) = found {
                        if !task.done {
                            s.drag_id = Some(id);
                            s.drag_title = task.title;
                            s.drag_origin = (px, py);
                            s.dragging = false;
                            SetCapture(hwnd);
                        }
                    }
                }
                Some(Hit::TaskCheck(id)) => {
                    if let Some(t) = s.store.snapshot().tasks.iter().find(|x| x.id == id) {
                        let _ = s.store.complete(&id, !t.done);
                    }
                }
                Some(Hit::TaskTitle(id, has_children, collapsed)) => {
                    if has_children {
                        let _ = s.store.collapse(&id, !collapsed);
                    }
                }
                Some(Hit::TaskArrow(id, collapsed)) => {
                    let _ = s.store.collapse(&id, !collapsed);
                }
                Some(Hit::TaskMore(id)) => show_task_menu(s, &id),
                Some(Hit::ChatClose) => toggle_ai(s, false),
                Some(Hit::ChatCfg) => open_ai_config(s),
                Some(Hit::ChatNew) => {
                    if !s.ai_busy {
                        if let Ok(mut c) = s.ai.try_lock() {
                            c.clear();
                        }
                        s.chat_entries.clear();
                        s.chat_scroll = 0.0;
                        let _ = InvalidateRect(hwnd, None, false);
                    }
                }
                Some(Hit::ChatSuggest(idx)) => {
                    let sug = if idx == 0 {
                        t("帮我看看今天的任务安排")
                    } else {
                        t("把一个大任务拆成容易开始的小步骤")
                    };
                    let w = HSTRING::from(sug);
                    let _ = SetWindowTextW(s.composer_hwnd, &w);
                    let _ = SetFocus(s.composer_hwnd);
                }
                Some(Hit::ChatUndo(idx)) => {
                    let mut restored = false;
                    if let Some(ChatEntry::UndoCard {
                        before,
                        revision,
                        status,
                        ..
                    }) = s.chat_entries.get_mut(idx)
                    {
                        if s.store.restore(before, *revision).unwrap_or(false) {
                            *status = Some("已撤销".to_string());
                            restored = true;
                        } else {
                            *status = Some("后续已有修改，无法撤销此轮".to_string());
                        }
                    }
                    if restored {
                        if let Ok(mut c) = s.ai.try_lock() {
                            c.clear();
                        }
                    }
                    let _ = InvalidateRect(hwnd, None, false);
                }
                Some(Hit::ChatSend) => {
                    if s.ai_busy {
                        if let Some(ref cancel) = s.ai_cancel {
                            cancel.cancel();
                        }
                    } else {
                        send_ai_message(s);
                    }
                }
                Some(Hit::HeaderDrag) | None => {
                    let _ = ReleaseCapture();
                    let _ = SendMessageW(
                        hwnd,
                        WM_NCLBUTTONDOWN,
                        WPARAM(HTCAPTION as usize),
                        LPARAM(0),
                    );
                }
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            if s.scroll_drag.take().is_some() {
                let _ = ReleaseCapture();
                let _ = InvalidateRect(hwnd, None, false);
            }
            if s.selecting_drag {
                s.selecting_drag = false;
                let _ = ReleaseCapture();
            }
            if let Some(id) = s.drag_id.take() {
                let was_dragging = s.dragging;
                let drop = s.drop_target.take();
                s.dragging = false;
                s.drag_title.clear();
                let _ = KillTimer(hwnd, TIMER_AUTOSCROLL);
                let _ = ReleaseCapture();
                if was_dragging {
                    if let Some((target_id, mode)) = drop {
                        if let Err(e) = s.store.drop_move(&id, &target_id, mode) {
                            s.status_raw = Some(e);
                            s.status_is_error = true;
                        }
                    }
                }
                let _ = InvalidateRect(hwnd, None, false);
            }
            LRESULT(0)
        }
        WM_LBUTTONDBLCLK => {
            let scale = dpi_scale(hwnd);
            let px = ((lparam.0 & 0xFFFF) as i16 as f32) / scale;
            let py = (((lparam.0 >> 16) & 0xFFFF) as i16 as f32) / scale;
            let hit = s
                .hits
                .iter()
                .rev()
                .find(|(r, _)| r.contains(px, py))
                .map(|(_, h)| h.clone());
            match hit {
                Some(Hit::TaskTitle(id, _, _)) => open_edit_task(s, Some(&id), None),
                Some(Hit::PoemText) => {
                    if let Some(reg) = s.selectables.iter().find(|r| r.target == SelectTarget::Poem)
                    {
                        let len = reg.text.encode_utf16().count() as u32;
                        s.selection = Some(ActiveSelection {
                            target: SelectTarget::Poem,
                            anchor: 0,
                            caret: len,
                        });
                        let _ = InvalidateRect(hwnd, None, false);
                    }
                }
                Some(Hit::ChatWelcome) => {
                    if let Some(reg) = s
                        .selectables
                        .iter()
                        .find(|r| r.target == SelectTarget::Welcome)
                    {
                        let len = reg.text.encode_utf16().count() as u32;
                        s.selection = Some(ActiveSelection {
                            target: SelectTarget::Welcome,
                            anchor: 0,
                            caret: len,
                        });
                        let _ = InvalidateRect(hwnd, None, false);
                    }
                }
                Some(Hit::ChatBubble(idx)) => {
                    let target = SelectTarget::Bubble(idx);
                    if let Some(reg) = s.selectables.iter().find(|r| r.target == target) {
                        let len = reg.text.encode_utf16().count() as u32;
                        s.selection = Some(ActiveSelection {
                            target,
                            anchor: 0,
                            caret: len,
                        });
                        let _ = InvalidateRect(hwnd, None, false);
                    }
                }
                Some(Hit::HeaderDrag) => {
                    let _ = ShowWindow(
                        hwnd,
                        if IsZoomed(hwnd).as_bool() {
                            SW_RESTORE
                        } else {
                            SW_MAXIMIZE
                        },
                    );
                }
                _ => {}
            }
            LRESULT(0)
        }
        WM_RBUTTONUP => {
            let scale = dpi_scale(hwnd);
            let px = ((lparam.0 & 0xFFFF) as i16 as f32) / scale;
            let py = (((lparam.0 >> 16) & 0xFFFF) as i16 as f32) / scale;
            if s.task_view_rect.contains(px, py) {
                for cr in &s.card_rects {
                    if cr.rect.contains(px, py) {
                        let id = cr.id.clone();
                        show_task_menu(s, &id);
                        return LRESULT(0);
                    }
                }
            }
            let hit = s
                .hits
                .iter()
                .rev()
                .find(|(r, _)| r.contains(px, py))
                .map(|(_, h)| h.clone());
            match hit {
                Some(Hit::PoemText) => show_selectable_context_menu(s, SelectTarget::Poem),
                Some(Hit::ChatWelcome) => show_selectable_context_menu(s, SelectTarget::Welcome),
                Some(Hit::ChatBubble(idx)) => {
                    show_selectable_context_menu(s, SelectTarget::Bubble(idx))
                }
                _ => {}
            }
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            let delta = ((wparam.0 >> 16) as i16) as f32 / 120.0;
            let mut pt = POINT {
                x: (lparam.0 & 0xFFFF) as i16 as i32,
                y: ((lparam.0 >> 16) & 0xFFFF) as i16 as i32,
            };
            let _ = ScreenToClient(hwnd, &mut pt);
            let scale = dpi_scale(hwnd);
            let px = pt.x as f32 / scale;
            let py = pt.y as f32 / scale;
            if s.ai_open && s.chat_view_rect.contains(px, py) {
                let max_s = (s.chat_content_h - s.chat_view_rect.h).max(0.0);
                s.chat_scroll = (s.chat_scroll - delta * 42.0).clamp(0.0, max_s);
                let _ = InvalidateRect(hwnd, None, false);
            } else {
                let max_s = (s.task_content_h - s.task_view_rect.h).max(0.0);
                s.task_scroll = (s.task_scroll - delta * 42.0).clamp(0.0, max_s);
                let _ = InvalidateRect(hwnd, None, false);
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            let saved = save_now(s);
            if !saved {
                let msg = HSTRING::from(t("任务未能保存。仍然退出？"));
                let cap = HSTRING::from(t("保存失败"));
                if MessageBoxW(hwnd, &msg, &cap, MB_YESNO | MB_ICONWARNING).0 != 6 {
                    s.exit_requested = false;
                    return LRESULT(0);
                }
            }
            if s.state.close_to_tray
                && !s.exit_requested
                && s.tray.as_ref().map(|t| t.available).unwrap_or(false)
            {
                let _ = ShowWindow(hwnd, SW_HIDE);
                return LRESULT(0);
            }
            if let Some(ref cancel) = s.ai_cancel {
                cancel.cancel();
            }
            for &nh in &s.open_notes.clone() {
                let _ = DestroyWindow(nh);
            }
            let _ = DestroyWindow(hwnd);
            LRESULT(0)
        }
        WM_DESTROY => {
            let _ = KillTimer(hwnd, TIMER_SAVE);
            let _ = KillTimer(hwnd, TIMER_AUTOSCROLL);
            let _ = KillTimer(hwnd, TIMER_TOOLTIP);
            unregister_global_hotkey(hwnd);
            s.tray.take();
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            drop(Box::from_raw(ptr));
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}
