use std::cell::RefCell;
use std::rc::Rc;

use windows::core::HSTRING;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Direct2D::ID2D1HwndRenderTarget;
use windows::Win32::Graphics::Dwm::DwmSetWindowAttribute;
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreateSolidBrush, DeleteObject, EndPaint, InvalidateRect, SetBkColor,
    SetTextColor, HBRUSH, HDC, HFONT, PAINTSTRUCT,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{EnableWindow, GetFocus, GetKeyState, SetFocus, VK_CONTROL};
use windows::Win32::UI::WindowsAndMessaging::{
    CallWindowProcW, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW,
    GetClientRect, GetMessageW, GetWindowLongPtrW, GetWindowRect, GetWindowTextLengthW,
    GetWindowTextW, IsDialogMessageW, PostMessageW, PostQuitMessage, RegisterClassW, SendMessageW,
    SetForegroundWindow, SetWindowLongPtrW, SetWindowPos, SetWindowTextW, ShowWindow,
    TranslateMessage, CS_HREDRAW, CS_VREDRAW, ES_AUTOHSCROLL, ES_PASSWORD, GWLP_USERDATA,
    GWLP_WNDPROC, MSG, SWP_NOZORDER, SW_SHOW, WINDOW_STYLE, WM_CHAR, WM_CLOSE, WM_CTLCOLOREDIT,
    WM_ERASEBKGND, WM_KEYDOWN, WM_LBUTTONDOWN, WM_MOUSEMOVE, WM_NCDESTROY, WM_NULL,
    WM_PAINT, WM_PASTE, WM_SETFONT, WM_SIZE, WM_SYSKEYDOWN, WNDCLASSW, WS_CAPTION, WS_CHILD,
    WS_CLIPCHILDREN, WS_POPUP, WS_SYSMENU, WS_TABSTOP, WS_VISIBLE,
};

use crate::core::ai_client::AiClient;
use crate::core::storage::AppState;
use crate::core::strings::t;
use crate::core::task_store::TaskStore;
use crate::d2d::{dpi_scale, BrushSet, D2dShared, DipRect, Palette};
use crate::win32::{
    adjust_window_size_for_client, create_ui_font, format_shortcut_from_vk, parse_shortcut,
    round_window, work_area_for_hwnd,
};

const EM_SETSEL: u32 = 0x00B1;
const EM_SETLIMITTEXT: u32 = 0x00C5;
const EM_SETPASSWORDCHAR: u32 = 0x00CC;

#[derive(Debug, Clone)]
pub enum SettingsOutcome {
    Cancelled,
    Saved {
        language: String,
        compact: bool,
        dark: bool,
        close_to_tray: bool,
        note_shortcut: String,
    },
    OpenAiConfig,
    ImportTasks,
}

#[derive(Debug, Clone)]
pub struct AiConfigOutcome {
    pub url: String,
    pub model: String,
    pub key: String,
    pub remember_key: bool,
}

fn ensure_dialog_class() -> HSTRING {
    static ONCE: std::sync::Mutex<bool> = std::sync::Mutex::new(false);
    let name = HSTRING::from("YijianDialogClass");
    let mut done = ONCE.lock().unwrap();
    if !*done {
        let wc = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(dialog_wnd_proc),
            lpszClassName: windows::core::PCWSTR(name.as_ptr()),
            ..Default::default()
        };
        unsafe {
            let _ = RegisterClassW(&wc);
        }
        *done = true;
    }
    name
}

struct DlgHit {
    rect: DipRect,
    id: usize,
}

struct DlgState {
    d2d: Rc<D2dShared>,
    rt: Option<ID2D1HwndRenderTarget>,
    brushes: Option<BrushSet>,
    palette: Palette,
    card_brush: HBRUSH,
    font: HFONT,
    hits: Vec<DlgHit>,
    hovered: Option<usize>,
    closed: bool,
    on_paint: Box<
        dyn FnMut(
            &ID2D1HwndRenderTarget,
            &D2dShared,
            &BrushSet,
            f32,
            f32,
            Option<usize>,
            &mut Vec<DlgHit>,
        ),
    >,
    on_click: Box<dyn FnMut(HWND, usize)>,
}

impl Drop for DlgState {
    fn drop(&mut self) {
        unsafe {
            if !self.card_brush.0.is_null() {
                let _ = DeleteObject(self.card_brush);
            }
            if !self.font.0.is_null() {
                let _ = DeleteObject(self.font);
            }
        }
    }
}

fn close_modal(dlg: HWND, s: &mut DlgState) {
    s.closed = true;
    unsafe {
        let _ = PostMessageW(dlg, WM_NULL, WPARAM(0), LPARAM(0));
    }
}

unsafe extern "system" fn dialog_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut DlgState;
    if !ptr.is_null() {
        let s = &mut *ptr;
        match msg {
            WM_ERASEBKGND => return LRESULT(1),
            WM_SIZE => {
                if let Some(ref rt) = s.rt {
                    let w = (lparam.0 & 0xFFFF) as u32;
                    let h = ((lparam.0 >> 16) & 0xFFFF) as u32;
                    let _ = rt.Resize(&windows::Win32::Graphics::Direct2D::Common::D2D_SIZE_U {
                        width: w.max(1),
                        height: h.max(1),
                    });
                }
                let _ = InvalidateRect(hwnd, None, false);
                return LRESULT(0);
            }
            WM_CTLCOLOREDIT => {
                let hdc = HDC(wparam.0 as _);
                SetTextColor(hdc, s.palette.fg.colorref());
                SetBkColor(hdc, s.palette.card.colorref());
                return LRESULT(s.card_brush.0 as _);
            }
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let _ = BeginPaint(hwnd, &mut ps);
                let mut rc = RECT::default();
                let _ = GetClientRect(hwnd, &mut rc);
                let scale = dpi_scale(hwnd);
                let cw = (rc.right - rc.left) as f32 / scale;
                let ch = (rc.bottom - rc.top) as f32 / scale;
                if s.rt.is_none() {
                    s.rt = s.d2d.create_target(hwnd, rc).ok();
                    s.brushes = s
                        .rt
                        .as_ref()
                        .and_then(|rt| BrushSet::new(rt, s.palette).ok());
                }
                if let (Some(rt), Some(brushes)) = (s.rt.clone(), s.brushes.clone()) {
                    s.hits.clear();
                    rt.BeginDraw();
                    rt.Clear(Some(&s.palette.bg.d2d(1.0)));
                    (s.on_paint)(&rt, &s.d2d, &brushes, cw, ch, s.hovered, &mut s.hits);
                    if rt.EndDraw(None, None).is_err() {
                        s.rt = None;
                        s.brushes = None;
                    }
                }
                let _ = EndPaint(hwnd, &ps);
                return LRESULT(0);
            }
            WM_MOUSEMOVE => {
                let scale = dpi_scale(hwnd);
                let px = ((lparam.0 & 0xFFFF) as i16 as f32) / scale;
                let py = (((lparam.0 >> 16) & 0xFFFF) as i16 as f32) / scale;
                let hit = s
                    .hits
                    .iter()
                    .rev()
                    .find(|h| h.rect.contains(px, py))
                    .map(|h| h.id);
                if hit != s.hovered {
                    s.hovered = hit;
                    let _ = InvalidateRect(hwnd, None, false);
                }
                return LRESULT(0);
            }
            WM_LBUTTONDOWN => {
                let scale = dpi_scale(hwnd);
                let px = ((lparam.0 & 0xFFFF) as i16 as f32) / scale;
                let py = (((lparam.0 >> 16) & 0xFFFF) as i16 as f32) / scale;
                if let Some(id) = s
                    .hits
                    .iter()
                    .rev()
                    .find(|h| h.rect.contains(px, py))
                    .map(|h| h.id)
                {
                    (s.on_click)(hwnd, id);
                    let _ = InvalidateRect(hwnd, None, false);
                } else {
                    let _ = SetFocus(hwnd);
                }
                return LRESULT(0);
            }
            WM_CLOSE => {
                close_modal(hwnd, s);
                return LRESULT(0);
            }
            _ => {}
        }
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

fn get_ctrl_text(hwnd: HWND) -> String {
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

fn mk_edit(
    parent: HWND,
    text: &str,
    style: u32,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    s: f32,
    font: HFONT,
) -> HWND {
    let cls = HSTRING::from("EDIT");
    let t = HSTRING::from(text);
    unsafe {
        let hwnd = CreateWindowExW(
            Default::default(),
            &cls,
            &t,
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | WINDOW_STYLE(style),
            ((x + 6.0) * s).round() as i32,
            ((y + 5.0) * s).round() as i32,
            ((w - 12.0).max(20.0) * s).round() as i32,
            ((h - 10.0).max(16.0) * s).round() as i32,
            parent,
            None,
            None,
            None,
        )
        .unwrap();
        let _ = SendMessageW(hwnd, WM_SETFONT, WPARAM(font.0 as _), LPARAM(1));
        hwnd
    }
}

fn draw_edit_frame(rt: &ID2D1HwndRenderTarget, b: &BrushSet, r: DipRect) {
    unsafe {
        rt.FillRoundedRectangle(&r.rounded(7.0), &b.card);
        rt.DrawRoundedRectangle(&r.rounded(7.0), &b.line, 1.0, None);
    }
}

fn draw_button(
    rt: &ID2D1HwndRenderTarget,
    d2d: &D2dShared,
    b: &BrushSet,
    r: DipRect,
    label: &str,
    accent_style: bool,
    hovered: bool,
    id: usize,
    hits: &mut Vec<DlgHit>,
) {
    let bg = if accent_style || hovered {
        &b.soft
    } else {
        &b.card
    };
    let line = if accent_style { &b.accent_soft } else { &b.line };
    let txt = if accent_style {
        &b.accent
    } else if hovered {
        &b.fg_hover
    } else {
        &b.fg
    };
    unsafe {
        rt.FillRoundedRectangle(&r.rounded(7.0), bg);
        rt.DrawRoundedRectangle(&r.rounded(7.0), line, 1.0, None);
    }
    d2d.draw_text_layout(rt, &d2d.fmt_13, label, r, txt, false, true, true, None);
    hits.push(DlgHit { rect: r, id });
}

fn draw_checkbox(
    rt: &ID2D1HwndRenderTarget,
    d2d: &D2dShared,
    b: &BrushSet,
    x: f32,
    y: f32,
    w: f32,
    label: &str,
    checked: bool,
    hovered: bool,
    id: usize,
    hits: &mut Vec<DlgHit>,
) {
    let r = DipRect::new(x, y, w, 24.0);
    let box_r = DipRect::new(x, y + 4.0, 16.0, 16.0);
    unsafe {
        if checked {
            rt.FillRoundedRectangle(&box_r.rounded(4.0), &b.accent);
            d2d.draw_text_layout(rt, &d2d.fmt_10, "✓", box_r, &b.bg, false, true, true, None);
        } else {
            if hovered {
                rt.FillRoundedRectangle(&box_r.rounded(4.0), &b.soft);
            }
            rt.DrawRoundedRectangle(
                &box_r.rounded(4.0),
                if hovered { &b.accent } else { &b.muted },
                1.2,
                None,
            );
        }
    }
    d2d.draw_text_layout(
        rt,
        &d2d.fmt_13,
        label,
        DipRect::new(x + 24.0, y, w - 24.0, 24.0),
        &b.fg,
        false,
        false,
        true,
        None,
    );
    hits.push(DlgHit { rect: r, id });
}

fn draw_radio(
    rt: &ID2D1HwndRenderTarget,
    d2d: &D2dShared,
    b: &BrushSet,
    x: f32,
    y: f32,
    w: f32,
    label: &str,
    selected: bool,
    hovered: bool,
    id: usize,
    hits: &mut Vec<DlgHit>,
) {
    let r = DipRect::new(x, y, w, 24.0);
    let ell = windows::Win32::Graphics::Direct2D::D2D1_ELLIPSE {
        point: windows::Win32::Graphics::Direct2D::Common::D2D_POINT_2F {
            x: x + 8.0,
            y: y + 12.0,
        },
        radiusX: 7.0,
        radiusY: 7.0,
    };
    unsafe {
        rt.DrawEllipse(
            &ell,
            if selected || hovered {
                &b.accent
            } else {
                &b.muted
            },
            1.4,
            None,
        );
        if selected {
            let inner = windows::Win32::Graphics::Direct2D::D2D1_ELLIPSE {
                point: ell.point,
                radiusX: 3.8,
                radiusY: 3.8,
            };
            rt.FillEllipse(&inner, &b.accent);
        }
    }
    d2d.draw_text_layout(
        rt,
        &d2d.fmt_13,
        label,
        DipRect::new(x + 24.0, y, w - 24.0, 24.0),
        &b.fg,
        false,
        false,
        true,
        None,
    );
    hits.push(DlgHit { rect: r, id });
}

fn run_modal(
    owner: HWND,
    title: &str,
    client_dip_w: f32,
    client_dip_h: f32,
    dark: bool,
    palette: Palette,
    d2d: Rc<D2dShared>,
    enter_id: Option<usize>,
    shortcut_hwnd_slot: Option<Rc<RefCell<Option<HWND>>>>,
    build: impl FnOnce(
        HWND,
        f32,
        HFONT,
    ) -> (
        Box<
            dyn FnMut(
                &ID2D1HwndRenderTarget,
                &D2dShared,
                &BrushSet,
                f32,
                f32,
                Option<usize>,
                &mut Vec<DlgHit>,
            ),
        >,
        Box<dyn FnMut(HWND, usize)>,
    ),
) {
    let cls = ensure_dialog_class();
    let style = WS_POPUP | WS_CAPTION | WS_SYSMENU | WS_CLIPCHILDREN;
    let ex_style = Default::default();
    let title_h = HSTRING::from(title);

    let hwnd = unsafe {
        CreateWindowExW(
            ex_style,
            &cls,
            &title_h,
            style,
            100,
            100,
            400,
            300,
            owner,
            None,
            None,
            None,
        )
    }
    .expect("dialog window");

    let scale = dpi_scale(hwnd);
    let (win_w, win_h) = adjust_window_size_for_client(
        hwnd,
        style,
        ex_style,
        (client_dip_w * scale).round() as i32,
        (client_dip_h * scale).round() as i32,
    );
    let mut orc = RECT::default();
    let _ = unsafe { GetWindowRect(owner, &mut orc) };
    let wa = work_area_for_hwnd(owner);
    let mut x = orc.left + ((orc.right - orc.left) - win_w) / 2;
    let mut y = orc.top + ((orc.bottom - orc.top) - win_h) / 2;
    x = x.clamp(wa.left, (wa.right - win_w).max(wa.left));
    y = y.clamp(wa.top, (wa.bottom - win_h).max(wa.top));
    unsafe {
        let _ = SetWindowPos(hwnd, None, x, y, win_w, win_h, SWP_NOZORDER);
    }

    round_window(hwnd);
    let dark_flag: i32 = if dark { 1 } else { 0 };
    unsafe {
        let _ = DwmSetWindowAttribute(
            hwnd,
            windows::Win32::Graphics::Dwm::DWMWINDOWATTRIBUTE(20),
            &dark_flag as *const i32 as *const _,
            4,
        );
    }

    let font = create_ui_font(hwnd, 13.0);
    let (on_paint, on_click) = build(hwnd, scale, font);
    let mut state = Box::new(DlgState {
        d2d,
        rt: None,
        brushes: None,
        palette,
        card_brush: unsafe { CreateSolidBrush(palette.card.colorref()) },
        font,
        hits: Vec::new(),
        hovered: None,
        closed: false,
        on_paint,
        on_click,
    });

    unsafe {
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, &mut *state as *mut DlgState as isize);
        let _ = EnableWindow(owner, false);
        let _ = ShowWindow(hwnd, SW_SHOW);
    }

    let mut msg = MSG::default();
    unsafe {
        while !state.closed {
            let ret = GetMessageW(&mut msg, None, 0, 0);
            if ret.0 <= 0 {
                if ret.0 == 0 {
                    PostQuitMessage(msg.wParam.0 as i32);
                }
                break;
            }

            if msg.message == WM_KEYDOWN {
                let focused = GetFocus();
                let is_shortcut_focused = shortcut_hwnd_slot
                    .as_ref()
                    .and_then(|slot| *slot.borrow())
                    .map(|sh| sh == focused)
                    .unwrap_or(false);

                // Ctrl+A in any EDIT control
                if !is_shortcut_focused
                    && msg.wParam.0 == b'A' as usize
                    && GetKeyState(VK_CONTROL.0 as i32) < 0
                    && !focused.0.is_null()
                {
                    let _ = SendMessageW(focused, EM_SETSEL, WPARAM(0), LPARAM(-1));
                    continue;
                }

                if msg.wParam.0 == 0x1B {
                    if is_shortcut_focused {
                        let _ = SetFocus(hwnd);
                        continue;
                    }
                    state.closed = true;
                    break;
                }

                if msg.wParam.0 == 0x0D && !is_shortcut_focused {
                    if let Some(eid) = enter_id {
                        (state.on_click)(hwnd, eid);
                        let _ = InvalidateRect(hwnd, None, false);
                        continue;
                    }
                }

                if msg.wParam.0 == 0x09 && IsDialogMessageW(hwnd, &msg).as_bool() {
                    continue;
                }
            }

            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
        let _ = EnableWindow(owner, true);
        let _ = DestroyWindow(hwnd);
        let _ = SetForegroundWindow(owner);
    }
}

pub fn show_edit_task_dialog(
    owner: HWND,
    title: &str,
    initial: &str,
    dark: bool,
    palette: Palette,
    d2d: Rc<D2dShared>,
) -> Option<String> {
    let result = Rc::new(RefCell::new(None));
    let res_cb = Rc::clone(&result);
    let err_msg = Rc::new(RefCell::new(String::new()));
    let err_paint = Rc::clone(&err_msg);
    let title_owned = title.to_string();

    run_modal(
        owner,
        title,
        360.0,
        162.0,
        dark,
        palette,
        d2d,
        Some(1),
        None,
        |hwnd, s, font| {
            let edit_rect = DipRect::new(20.0, 50.0, 320.0, 32.0);
            let edit = mk_edit(
                hwnd,
                initial,
                ES_AUTOHSCROLL as u32,
                edit_rect.x,
                edit_rect.y,
                edit_rect.w,
                edit_rect.h,
                s,
                font,
            );
            unsafe {
                let _ = SendMessageW(edit, EM_SETLIMITTEXT, WPARAM(200), LPARAM(0));
                let _ = SetFocus(edit);
                let _ = SendMessageW(edit, EM_SETSEL, WPARAM(0), LPARAM(-1));
            }
            let paint = Box::new(
                move |rt: &ID2D1HwndRenderTarget,
                      d2d: &D2dShared,
                      b: &BrushSet,
                      cw: f32,
                      _ch: f32,
                      hov: Option<usize>,
                      hits: &mut Vec<DlgHit>| {
                    d2d.draw_text_layout(
                        rt,
                        &d2d.fmt_17,
                        &title_owned,
                        DipRect::new(20.0, 14.0, cw - 40.0, 26.0),
                        &b.fg,
                        false,
                        false,
                        true,
                        None,
                    );
                    draw_edit_frame(rt, b, edit_rect);
                    let err = err_paint.borrow();
                    if !err.is_empty() {
                        d2d.draw_text_layout(
                            rt,
                            &d2d.fmt_11,
                            &err,
                            DipRect::new(20.0, 88.0, cw - 40.0, 18.0),
                            &b.danger,
                            false,
                            false,
                            true,
                            None,
                        );
                    }
                    draw_button(
                        rt,
                        d2d,
                        b,
                        DipRect::new(cw - 188.0, 114.0, 76.0, 32.0),
                        &t("取消"),
                        false,
                        hov == Some(2),
                        2,
                        hits,
                    );
                    draw_button(
                        rt,
                        d2d,
                        b,
                        DipRect::new(cw - 100.0, 114.0, 80.0, 32.0),
                        &t("保存"),
                        true,
                        hov == Some(1),
                        1,
                        hits,
                    );
                },
            );
            let click = Box::new(move |dlg: HWND, id: usize| {
                if id == 1 {
                    let txt = get_ctrl_text(edit);
                    match TaskStore::normalize_title(&txt) {
                        Ok(valid) => {
                            *res_cb.borrow_mut() = Some(valid);
                            let ptr = unsafe { GetWindowLongPtrW(dlg, GWLP_USERDATA) } as *mut DlgState;
                            if !ptr.is_null() {
                                unsafe { close_modal(dlg, &mut *ptr) };
                            }
                        }
                        Err(e) => {
                            *err_msg.borrow_mut() = e;
                        }
                    }
                } else if id == 2 {
                    let ptr = unsafe { GetWindowLongPtrW(dlg, GWLP_USERDATA) } as *mut DlgState;
                    if !ptr.is_null() {
                        unsafe { close_modal(dlg, &mut *ptr) };
                    }
                }
            });
            (paint, click)
        },
    );
    let out = result.borrow().clone();
    out
}

struct ShortcutEditData {
    prev_proc: isize,
}

unsafe extern "system" fn shortcut_edit_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut ShortcutEditData;
    if !ptr.is_null() {
        let data = &*ptr;
        if msg == WM_CHAR || msg == WM_PASTE {
            return LRESULT(0);
        }
        if msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN {
            let vk = wparam.0 as u32;
            if vk == 0x09 {
                // Allow Tab to leave the field via IsDialogMessage or pass through
            } else if vk == 0x1B {
                return LRESULT(0);
            } else if let Some(formatted) = format_shortcut_from_vk(vk) {
                let w = HSTRING::from(formatted);
                let _ = SetWindowTextW(hwnd, &w);
                return LRESULT(0);
            } else {
                return LRESULT(0);
            }
        }
        let prev = data.prev_proc;
        if msg == WM_NCDESTROY {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            drop(Box::from_raw(ptr));
        }
        let proc: unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT =
            std::mem::transmute(prev);
        return CallWindowProcW(Some(proc), hwnd, msg, wparam, lparam);
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

pub fn show_settings_dialog(
    owner: HWND,
    state: &AppState,
    palette: Palette,
    d2d: Rc<D2dShared>,
    on_export: impl Fn(HWND) + 'static,
) -> SettingsOutcome {
    let outcome = Rc::new(RefCell::new(SettingsOutcome::Cancelled));
    let out_cb = Rc::clone(&outcome);

    let lang_en = Rc::new(RefCell::new(state.language == "en-US"));
    let compact = Rc::new(RefCell::new(state.compact));
    let dark = Rc::new(RefCell::new(state.dark));
    let tray = Rc::new(RefCell::new(state.close_to_tray));
    let init_sc = if state.note_shortcut.trim().is_empty() {
        "F2".to_string()
    } else {
        state.note_shortcut.clone()
    };

    let (le_p, cmp_p, drk_p, tr_p) = (
        Rc::clone(&lang_en),
        Rc::clone(&compact),
        Rc::clone(&dark),
        Rc::clone(&tray),
    );
    let sc_slot = Rc::new(RefCell::new(None));
    let sc_slot_cb = Rc::clone(&sc_slot);

    run_modal(
        owner,
        &t("设置 · 一件 Todo"),
        416.0,
        462.0,
        state.dark,
        palette,
        d2d,
        None,
        Some(sc_slot_cb),
        |hwnd, s, font| {
            let sc_rect = DipRect::new(22.0, 274.0, 372.0, 32.0);
            let sc_edit = mk_edit(
                hwnd,
                &init_sc,
                ES_AUTOHSCROLL as u32,
                sc_rect.x,
                sc_rect.y,
                sc_rect.w,
                sc_rect.h,
                s,
                font,
            );
            *sc_slot.borrow_mut() = Some(sc_edit);
            unsafe {
                let prev = SetWindowLongPtrW(
                    sc_edit,
                    GWLP_WNDPROC,
                    shortcut_edit_proc as *const () as isize,
                );
                let data = Box::into_raw(Box::new(ShortcutEditData { prev_proc: prev }));
                SetWindowLongPtrW(sc_edit, GWLP_USERDATA, data as isize);
            }

            let paint = Box::new(
                move |rt: &ID2D1HwndRenderTarget,
                      d2d: &D2dShared,
                      b: &BrushSet,
                      cw: f32,
                      _ch: f32,
                      hov: Option<usize>,
                      hits: &mut Vec<DlgHit>| {
                    d2d.draw_text_layout(
                        rt,
                        &d2d.fmt_17,
                        &t("偏好设置"),
                        DipRect::new(22.0, 14.0, cw - 44.0, 26.0),
                        &b.fg,
                        false,
                        false,
                        true,
                        None,
                    );
                    d2d.draw_text_layout(
                        rt,
                        &d2d.fmt_11,
                        &t("界面语言 / Language"),
                        DipRect::new(22.0, 48.0, cw - 44.0, 18.0),
                        &b.muted,
                        false,
                        false,
                        true,
                        None,
                    );

                    draw_radio(
                        rt,
                        d2d,
                        b,
                        22.0,
                        70.0,
                        110.0,
                        "简体中文",
                        !*le_p.borrow(),
                        hov == Some(101),
                        101,
                        hits,
                    );
                    draw_radio(
                        rt,
                        d2d,
                        b,
                        140.0,
                        70.0,
                        110.0,
                        "English",
                        *le_p.borrow(),
                        hov == Some(102),
                        102,
                        hits,
                    );

                    draw_checkbox(
                        rt,
                        d2d,
                        b,
                        22.0,
                        104.0,
                        cw - 44.0,
                        &t("紧凑布局"),
                        *cmp_p.borrow(),
                        hov == Some(103),
                        103,
                        hits,
                    );
                    draw_checkbox(
                        rt,
                        d2d,
                        b,
                        22.0,
                        134.0,
                        cw - 44.0,
                        &t("深色主题"),
                        *drk_p.borrow(),
                        hov == Some(104),
                        104,
                        hits,
                    );

                    d2d.draw_text_layout(
                        rt,
                        &d2d.fmt_11,
                        &t("点击右上角 × 时"),
                        DipRect::new(22.0, 170.0, cw - 44.0, 18.0),
                        &b.muted,
                        false,
                        false,
                        true,
                        None,
                    );
                    draw_radio(
                        rt,
                        d2d,
                        b,
                        22.0,
                        192.0,
                        cw - 44.0,
                        &t("退出程序"),
                        !*tr_p.borrow(),
                        hov == Some(105),
                        105,
                        hits,
                    );
                    draw_radio(
                        rt,
                        d2d,
                        b,
                        22.0,
                        218.0,
                        cw - 44.0,
                        &t("最小化到托盘"),
                        *tr_p.borrow(),
                        hov == Some(106),
                        106,
                        hits,
                    );

                    d2d.draw_text_layout(
                        rt,
                        &d2d.fmt_11,
                        &t("打开便签快捷键"),
                        DipRect::new(22.0, 252.0, cw - 44.0, 18.0),
                        &b.muted,
                        false,
                        false,
                        true,
                        None,
                    );
                    draw_edit_frame(rt, b, sc_rect);

                    draw_button(
                        rt,
                        d2d,
                        b,
                        DipRect::new(22.0, 322.0, 120.0, 32.0),
                        &t("AI 配置"),
                        true,
                        hov == Some(4),
                        4,
                        hits,
                    );
                    draw_button(
                        rt,
                        d2d,
                        b,
                        DipRect::new(22.0, 366.0, 120.0, 32.0),
                        &t("导出任务"),
                        false,
                        hov == Some(5),
                        5,
                        hits,
                    );
                    draw_button(
                        rt,
                        d2d,
                        b,
                        DipRect::new(152.0, 366.0, 120.0, 32.0),
                        &t("导入任务"),
                        false,
                        hov == Some(6),
                        6,
                        hits,
                    );

                    draw_button(
                        rt,
                        d2d,
                        b,
                        DipRect::new(22.0, 412.0, 130.0, 32.0),
                        &t("恢复默认设置"),
                        false,
                        hov == Some(3),
                        3,
                        hits,
                    );
                    draw_button(
                        rt,
                        d2d,
                        b,
                        DipRect::new(cw - 108.0, 412.0, 86.0, 32.0),
                        &t("保存"),
                        true,
                        hov == Some(1),
                        1,
                        hits,
                    );
                },
            );

            let click = Box::new(move |dlg: HWND, id: usize| match id {
                101 => *lang_en.borrow_mut() = false,
                102 => *lang_en.borrow_mut() = true,
                103 => {
                    let v = *compact.borrow();
                    *compact.borrow_mut() = !v;
                }
                104 => {
                    let v = *dark.borrow();
                    *dark.borrow_mut() = !v;
                }
                105 => *tray.borrow_mut() = false,
                106 => *tray.borrow_mut() = true,
                4 => {
                    *out_cb.borrow_mut() = SettingsOutcome::OpenAiConfig;
                    let ptr = unsafe { GetWindowLongPtrW(dlg, GWLP_USERDATA) } as *mut DlgState;
                    if !ptr.is_null() {
                        unsafe { close_modal(dlg, &mut *ptr) };
                    }
                }
                5 => {
                    on_export(dlg);
                }
                6 => {
                    *out_cb.borrow_mut() = SettingsOutcome::ImportTasks;
                    let ptr = unsafe { GetWindowLongPtrW(dlg, GWLP_USERDATA) } as *mut DlgState;
                    if !ptr.is_null() {
                        unsafe { close_modal(dlg, &mut *ptr) };
                    }
                }
                3 => {
                    *lang_en.borrow_mut() = false;
                    *compact.borrow_mut() = false;
                    *dark.borrow_mut() = false;
                    *tray.borrow_mut() = false;
                    let f2 = HSTRING::from("F2");
                    unsafe {
                        let _ = SetWindowTextW(sc_edit, &f2);
                    }
                }
                1 => {
                    let sc_raw = get_ctrl_text(sc_edit);
                    let sc = if parse_shortcut(&sc_raw).is_some() {
                        sc_raw.trim().to_string()
                    } else {
                        "F2".to_string()
                    };
                    *out_cb.borrow_mut() = SettingsOutcome::Saved {
                        language: if *lang_en.borrow() {
                            "en-US".to_string()
                        } else {
                            "zh-CN".to_string()
                        },
                        compact: *compact.borrow(),
                        dark: *dark.borrow(),
                        close_to_tray: *tray.borrow(),
                        note_shortcut: sc,
                    };
                    let ptr = unsafe { GetWindowLongPtrW(dlg, GWLP_USERDATA) } as *mut DlgState;
                    if !ptr.is_null() {
                        unsafe { close_modal(dlg, &mut *ptr) };
                    }
                }
                _ => {}
            });

            (paint, click)
        },
    );

    let res = outcome.borrow().clone();
    res
}

pub fn show_ai_config_dialog(
    owner: HWND,
    state: &AppState,
    current_key: &str,
    palette: Palette,
    d2d: Rc<D2dShared>,
) -> Option<AiConfigOutcome> {
    let result = Rc::new(RefCell::new(None));
    let res_cb = Rc::clone(&result);
    let show_key = Rc::new(RefCell::new(false));
    let remember_key = Rc::new(RefCell::new(state.remember_key));
    let err_msg = Rc::new(RefCell::new(String::new()));
    let (sk_p, rk_p, err_paint) = (
        Rc::clone(&show_key),
        Rc::clone(&remember_key),
        Rc::clone(&err_msg),
    );

    run_modal(
        owner,
        &t("AI 配置"),
        416.0,
        420.0,
        state.dark,
        palette,
        d2d,
        Some(1),
        None,
        |hwnd, s, font| {
            let url_rect = DipRect::new(22.0, 68.0, 372.0, 32.0);
            let model_rect = DipRect::new(22.0, 130.0, 372.0, 32.0);
            let key_rect = DipRect::new(22.0, 192.0, 372.0, 32.0);
            let url_edit = mk_edit(
                hwnd,
                &state.ai_url,
                ES_AUTOHSCROLL as u32,
                url_rect.x,
                url_rect.y,
                url_rect.w,
                url_rect.h,
                s,
                font,
            );
            let model_edit = mk_edit(
                hwnd,
                &state.ai_model,
                ES_AUTOHSCROLL as u32,
                model_rect.x,
                model_rect.y,
                model_rect.w,
                model_rect.h,
                s,
                font,
            );
            let key_edit = mk_edit(
                hwnd,
                current_key,
                (ES_PASSWORD | ES_AUTOHSCROLL) as u32,
                key_rect.x,
                key_rect.y,
                key_rect.w,
                key_rect.h,
                s,
                font,
            );
            unsafe {
                let _ = SetFocus(url_edit);
                let _ = SendMessageW(url_edit, EM_SETSEL, WPARAM(0), LPARAM(-1));
            }

            let paint = Box::new(
                move |rt: &ID2D1HwndRenderTarget,
                      d2d: &D2dShared,
                      b: &BrushSet,
                      cw: f32,
                      _ch: f32,
                      hov: Option<usize>,
                      hits: &mut Vec<DlgHit>| {
                    d2d.draw_text_layout(
                        rt,
                        &d2d.fmt_17,
                        &t("AI 配置"),
                        DipRect::new(22.0, 14.0, cw - 44.0, 26.0),
                        &b.fg,
                        false,
                        false,
                        true,
                        None,
                    );
                    d2d.draw_text_layout(
                        rt,
                        &d2d.fmt_11,
                        &t("接口 URL"),
                        DipRect::new(22.0, 46.0, cw - 44.0, 18.0),
                        &b.muted,
                        false,
                        false,
                        true,
                        None,
                    );
                    draw_edit_frame(rt, b, url_rect);

                    d2d.draw_text_layout(
                        rt,
                        &d2d.fmt_11,
                        &t("模型名称"),
                        DipRect::new(22.0, 108.0, cw - 44.0, 18.0),
                        &b.muted,
                        false,
                        false,
                        true,
                        None,
                    );
                    draw_edit_frame(rt, b, model_rect);

                    d2d.draw_text_layout(
                        rt,
                        &d2d.fmt_11,
                        &t("API Key（本地模型可留空）"),
                        DipRect::new(22.0, 170.0, cw - 44.0, 18.0),
                        &b.muted,
                        false,
                        false,
                        true,
                        None,
                    );
                    draw_edit_frame(rt, b, key_rect);

                    draw_checkbox(
                        rt,
                        d2d,
                        b,
                        22.0,
                        232.0,
                        cw - 44.0,
                        &t("显示 Key"),
                        *sk_p.borrow(),
                        hov == Some(101),
                        101,
                        hits,
                    );
                    draw_checkbox(
                        rt,
                        d2d,
                        b,
                        22.0,
                        260.0,
                        cw - 44.0,
                        &t("在此设备记住 Key（Windows 加密）"),
                        *rk_p.borrow(),
                        hov == Some(102),
                        102,
                        hits,
                    );

                    d2d.draw_text_layout(
                        rt,
                        &d2d.fmt_10,
                        &t("默认只在本次运行中使用 Key。对话时仅发送当前任务及对话内容；诗库保留在本地。"),
                        DipRect::new(22.0, 292.0, cw - 44.0, 36.0),
                        &b.muted,
                        false,
                        false,
                        false,
                        None,
                    );

                    let err = err_paint.borrow();
                    if !err.is_empty() {
                        d2d.draw_text_layout(
                            rt,
                            &d2d.fmt_11,
                            &err,
                            DipRect::new(22.0, 332.0, cw - 44.0, 32.0),
                            &b.danger,
                            false,
                            false,
                            false,
                            None,
                        );
                    }

                    draw_button(
                        rt,
                        d2d,
                        b,
                        DipRect::new(22.0, 370.0, 126.0, 32.0),
                        &t("恢复默认连接"),
                        false,
                        hov == Some(3),
                        3,
                        hits,
                    );
                    draw_button(
                        rt,
                        d2d,
                        b,
                        DipRect::new(cw - 188.0, 370.0, 76.0, 32.0),
                        &t("取消"),
                        false,
                        hov == Some(2),
                        2,
                        hits,
                    );
                    draw_button(
                        rt,
                        d2d,
                        b,
                        DipRect::new(cw - 102.0, 370.0, 80.0, 32.0),
                        &t("保存"),
                        true,
                        hov == Some(1),
                        1,
                        hits,
                    );
                },
            );

            let click = Box::new(move |dlg: HWND, id: usize| match id {
                101 => {
                    let next = !*show_key.borrow();
                    *show_key.borrow_mut() = next;
                    unsafe {
                        let _ = SendMessageW(
                            key_edit,
                            EM_SETPASSWORDCHAR,
                            WPARAM(if next { 0 } else { '*' as usize }),
                            LPARAM(0),
                        );
                        let _ = InvalidateRect(key_edit, None, true);
                    }
                }
                102 => {
                    let v = *remember_key.borrow();
                    *remember_key.borrow_mut() = !v;
                }
                3 => {
                    let def_url = HSTRING::from("https://api.openai.com/v1");
                    let empty = HSTRING::from("");
                    unsafe {
                        let _ = SetWindowTextW(url_edit, &def_url);
                        let _ = SetWindowTextW(model_edit, &empty);
                        let _ = SetWindowTextW(key_edit, &empty);
                    }
                    *remember_key.borrow_mut() = false;
                    *err_msg.borrow_mut() = String::new();
                }
                2 => {
                    let ptr = unsafe { GetWindowLongPtrW(dlg, GWLP_USERDATA) } as *mut DlgState;
                    if !ptr.is_null() {
                        unsafe { close_modal(dlg, &mut *ptr) };
                    }
                }
                1 => {
                    let u = get_ctrl_text(url_edit);
                    let m = get_ctrl_text(model_edit);
                    let k = get_ctrl_text(key_edit);
                    if let Err(err) = AiClient::endpoint(&u) {
                        *err_msg.borrow_mut() = err;
                        return;
                    }
                    if k.contains('\r') || k.contains('\n') {
                        *err_msg.borrow_mut() = t("Key 中不能含有换行。");
                        return;
                    }
                    *res_cb.borrow_mut() = Some(AiConfigOutcome {
                        url: u.trim().to_string(),
                        model: m.trim().to_string(),
                        key: k,
                        remember_key: *remember_key.borrow(),
                    });
                    let ptr = unsafe { GetWindowLongPtrW(dlg, GWLP_USERDATA) } as *mut DlgState;
                    if !ptr.is_null() {
                        unsafe { close_modal(dlg, &mut *ptr) };
                    }
                }
                _ => {}
            });

            (paint, click)
        },
    );
    let out = result.borrow().clone();
    out
}
