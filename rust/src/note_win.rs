use std::fs;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Mutex;
use std::time::Instant;

use chrono::Local;
use uuid::Uuid;
use windows::core::HSTRING;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Direct2D::{
    ID2D1Bitmap, ID2D1HwndRenderTarget, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreateSolidBrush, DeleteObject, EndPaint, InvalidateRect, ScreenToClient,
    SetBkColor, SetTextColor, HBRUSH, HDC, HFONT, PAINTSTRUCT,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, ReleaseCapture, SetCapture, SetFocus, VK_CONTROL, VK_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallWindowProcW, CreateWindowExW, DefWindowProcW, DestroyWindow, GetClientRect, GetCursorPos,
    GetWindowLongPtrW, GetWindowTextLengthW, GetWindowTextW, KillTimer, LoadCursorW, MoveWindow,
    PostMessageW, RegisterClassW, SendMessageW, SetCursor, SetForegroundWindow, SetTimer,
    SetWindowLongPtrW, SetWindowTextW, ShowWindow, CS_DBLCLKS, CS_HREDRAW, CS_VREDRAW,
    ES_AUTOVSCROLL, ES_MULTILINE, ES_WANTRETURN, GWLP_USERDATA, GWLP_WNDPROC, HTBOTTOM,
    HTBOTTOMLEFT, HTBOTTOMRIGHT, HTCAPTION, HTCLIENT, HTLEFT, HTRIGHT, HTTOP, HTTOPLEFT,
    HTTOPRIGHT, IDC_ARROW, IDC_HAND, MINMAXINFO, SW_SHOW, WM_CLOSE, WM_CONTEXTMENU,
    WM_CTLCOLOREDIT, WM_DESTROY, WM_ERASEBKGND, WM_GETMINMAXINFO, WM_KEYDOWN, WM_LBUTTONDBLCLK,
    WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NCCALCSIZE, WM_NCHITTEST,
    WM_NCLBUTTONDOWN, WM_PAINT, WM_PASTE, WM_RBUTTONUP, WM_SETFONT, WM_SIZE, WM_TIMER, WNDCLASSW,
    WS_CHILD, WS_CLIPCHILDREN, WS_EX_TOOLWINDOW, WS_POPUP, WS_THICKFRAME, WS_VISIBLE, WS_VSCROLL,
};

use crate::core::strings::{f1, t};
use crate::d2d::{
    dpi_scale, draw_scrollbar, draw_tooltip, BrushSet, D2dShared, DipRect, Palette,
};
use crate::win32::{
    clipboard_has_text, create_ui_font, handle_themed_menu_msg, open_path_in_shell,
    read_clipboard_images, round_window, save_file_dialog, show_themed_popup_menu,
    ClipboardImageResult, MenuEntry,
};

const EM_GETSEL: u32 = 0x00B0;
const EM_SETSEL: u32 = 0x00B1;
const EM_SETLIMITTEXT: u32 = 0x00C5;
const WM_CUT: u32 = 0x0300;
const WM_COPY: u32 = 0x0301;
const WM_PASTE_MSG: u32 = 0x0302;
const TIMER_TOOLTIP: usize = 10;

pub const WM_APP_OPEN_NOTE_FROM_NOTE: u32 = 0x8000 + 101;
pub const WM_APP_NOTE_CLOSED: u32 = 0x8000 + 102;

struct PastedImage {
    bytes: Vec<u8>,
    extension: String,
    bitmap: Option<(ID2D1Bitmap, u32, u32)>,
    temp_preview_path: Option<PathBuf>,
}

impl Drop for PastedImage {
    fn drop(&mut self) {
        if let Some(ref p) = self.temp_preview_path {
            let _ = fs::remove_file(p);
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum NoteHit {
    HeaderDrag,
    BtnNew,
    BtnPaste,
    BtnSave,
    BtnClose,
    Image(usize),
}

struct NoteState {
    hwnd: HWND,
    owner: HWND,
    d2d: Rc<D2dShared>,
    rt: Option<ID2D1HwndRenderTarget>,
    brushes: Option<BrushSet>,
    palette: Palette,
    card_brush: HBRUSH,
    edit_hwnd: HWND,
    edit_font: HFONT,
    edit_frame: DipRect,
    images: Vec<PastedImage>,
    notice: Option<String>,
    scroll_y: f32,
    content_h: f32,
    img_view_rect: DipRect,
    sb_thumb: Option<DipRect>,
    sb_hovered: bool,
    sb_dragging: bool,
    sb_drag_offset: f32,
    hits: Vec<(DipRect, NoteHit)>,
    hovered: Option<NoteHit>,
    tooltip_hit: Option<NoteHit>,
    last_paste: Option<Instant>,
    prev_edit_proc: isize,
}

impl Drop for NoteState {
    fn drop(&mut self) {
        unsafe {
            if !self.card_brush.0.is_null() {
                let _ = DeleteObject(self.card_brush);
            }
            if !self.edit_font.0.is_null() {
                let _ = DeleteObject(self.edit_font);
            }
        }
    }
}

static NOTE_CLASS_ONCE: Mutex<bool> = Mutex::new(false);

fn ensure_note_class() -> HSTRING {
    let name = HSTRING::from("YijianNoteWindowClass");
    let mut done = NOTE_CLASS_ONCE.lock().unwrap();
    if !*done {
        let wc = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW | CS_DBLCLKS,
            lpfnWndProc: Some(note_wnd_proc),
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

pub fn create_note_window(
    owner: HWND,
    d2d: Rc<D2dShared>,
    palette: Palette,
    left_px: i32,
    top_px: i32,
) -> HWND {
    let cls = ensure_note_class();
    let scale = dpi_scale(owner);
    let w = (320.0 * scale).round() as i32;
    let h = (340.0 * scale).round() as i32;
    let title = HSTRING::from(t("小便签"));

    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_TOOLWINDOW,
            &cls,
            &title,
            WS_POPUP | WS_THICKFRAME | WS_CLIPCHILDREN,
            left_px,
            top_px,
            w,
            h,
            owner,
            None,
            None,
            None,
        )
    }
    .expect("note window");

    round_window(hwnd);

    let font = create_ui_font(hwnd, 13.0);
    let edit_cls = HSTRING::from("EDIT");
    let empty = HSTRING::from("");
    let edit_hwnd = unsafe {
        CreateWindowExW(
            Default::default(),
            &edit_cls,
            &empty,
            WS_CHILD
                | WS_VISIBLE
                | WS_VSCROLL
                | windows::Win32::UI::WindowsAndMessaging::WINDOW_STYLE(
                    (ES_MULTILINE | ES_AUTOVSCROLL | ES_WANTRETURN) as u32,
                ),
            0,
            0,
            100,
            100,
            hwnd,
            None,
            None,
            None,
        )
    }
    .expect("note edit");

    unsafe {
        let _ = SendMessageW(edit_hwnd, WM_SETFONT, WPARAM(font.0 as _), LPARAM(1));
        let _ = SendMessageW(edit_hwnd, EM_SETLIMITTEXT, WPARAM(20_000), LPARAM(0));
    }

    let prev_edit_proc = unsafe {
        SetWindowLongPtrW(
            edit_hwnd,
            GWLP_WNDPROC,
            note_edit_proc as *const () as isize,
        )
    };

    let mut state = Box::new(NoteState {
        hwnd,
        owner,
        d2d,
        rt: None,
        brushes: None,
        palette,
        card_brush: unsafe { CreateSolidBrush(palette.card.colorref()) },
        edit_hwnd,
        edit_font: font,
        edit_frame: DipRect::default(),
        images: Vec::new(),
        notice: None,
        scroll_y: 0.0,
        content_h: 0.0,
        img_view_rect: DipRect::default(),
        sb_thumb: None,
        sb_hovered: false,
        sb_dragging: false,
        sb_drag_offset: 0.0,
        hits: Vec::new(),
        hovered: None,
        tooltip_hit: None,
        last_paste: None,
        prev_edit_proc,
    });

    let ptr = &mut *state as *mut NoteState;
    unsafe {
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, ptr as isize);
        SetWindowLongPtrW(edit_hwnd, GWLP_USERDATA, ptr as isize);
    }
    std::mem::forget(state);

    layout_note_edit(hwnd);
    unsafe {
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
        let _ = SetFocus(edit_hwnd);
    }
    hwnd
}

pub fn update_note_theme(hwnd: HWND, palette: Palette) {
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut NoteState;
    if ptr.is_null() {
        return;
    }
    unsafe {
        let s = &mut *ptr;
        s.palette = palette;
        s.brushes = s
            .rt
            .as_ref()
            .and_then(|rt| BrushSet::new(rt, palette).ok());
        if !s.card_brush.0.is_null() {
            let _ = DeleteObject(s.card_brush);
        }
        s.card_brush = CreateSolidBrush(palette.card.colorref());
        let title = HSTRING::from(t("小便签"));
        let _ = SetWindowTextW(hwnd, &title);
        let _ = InvalidateRect(hwnd, None, false);
        let _ = InvalidateRect(s.edit_hwnd, None, true);
    }
}

fn layout_note_edit(hwnd: HWND) {
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut NoteState;
    if ptr.is_null() {
        return;
    }
    unsafe {
        let s = &mut *ptr;
        let mut rc = RECT::default();
        let _ = GetClientRect(hwnd, &mut rc);
        let scale = dpi_scale(hwnd);
        let cw = (rc.right - rc.left) as f32 / scale;
        let ch = (rc.bottom - rc.top) as f32 / scale;
        let has_imgs = !s.images.is_empty();
        let edit_h = if has_imgs {
            (ch * 0.36).clamp(90.0, 150.0)
        } else {
            (ch - 62.0).max(90.0)
        };
        let frame = DipRect::new(14.0, 46.0, (cw - 28.0).max(60.0), edit_h);
        s.edit_frame = frame;
        let _ = MoveWindow(
            s.edit_hwnd,
            ((frame.x + 8.0) * scale).round() as i32,
            ((frame.y + 6.0) * scale).round() as i32,
            ((frame.w - 16.0).max(40.0) * scale).round() as i32,
            ((frame.h - 12.0).max(40.0) * scale).round() as i32,
            true,
        );
    }
}

fn get_edit_text(edit: HWND) -> String {
    unsafe {
        let len = GetWindowTextLengthW(edit);
        if len <= 0 {
            return String::new();
        }
        let mut buf = vec![0u16; (len + 1) as usize];
        let copied = GetWindowTextW(edit, &mut buf);
        String::from_utf16_lossy(&buf[..copied as usize])
    }
}

fn try_paste_image(s: &mut NoteState, report_when_empty: bool) -> bool {
    if let Some(prev) = s.last_paste {
        if prev.elapsed().as_millis() < 180 {
            return true;
        }
    }
    match read_clipboard_images(&s.d2d) {
        Ok(ClipboardImageResult::Found(items)) => {
            for (bytes, ext) in items {
                s.images.push(PastedImage {
                    bytes,
                    extension: ext,
                    bitmap: None,
                    temp_preview_path: None,
                });
            }
            s.notice = None;
            s.last_paste = Some(Instant::now());
            layout_note_edit(s.hwnd);
            unsafe {
                let _ = InvalidateRect(s.hwnd, None, false);
            }
            true
        }
        Ok(ClipboardImageResult::Empty) => {
            if report_when_empty {
                s.notice = Some(t("剪贴板中没有可用的图片。"));
                unsafe {
                    let _ = InvalidateRect(s.hwnd, None, false);
                }
            }
            false
        }
        Err(e) => {
            s.notice = Some(e);
            unsafe {
                let _ = InvalidateRect(s.hwnd, None, false);
            }
            false
        }
    }
}

fn save_note_as(s: &mut NoteState) {
    let text = get_edit_text(s.edit_hwnd);
    if text.trim().is_empty() && s.images.is_empty() {
        s.notice = Some(t("便签内容为空。"));
        unsafe {
            let _ = InvalidateRect(s.hwnd, None, false);
        }
        return;
    }
    let def_name = format!("note-{}.md", Local::now().format("%Y%m%d-%H%M%S"));
    let Some(path) = save_file_dialog(
        s.hwnd,
        &t("另存为"),
        &t("Markdown 文件"),
        "md",
        &def_name,
    ) else {
        return;
    };

    let dir = path
        .parent()
        .map(|p| p.to_path_buf())
        .unwrap_or_else(|| PathBuf::from("."));
    let mut base = path
        .file_stem()
        .and_then(|x| x.to_str())
        .unwrap_or("note")
        .to_string();
    if base.trim().is_empty() {
        base = "note".to_string();
    }

    let mut sb = String::new();
    let trimmed = text.trim_end();
    if !trimmed.is_empty() {
        sb.push_str(trimmed);
    }
    if !s.images.is_empty() {
        if !sb.is_empty() {
            sb.push_str("\n\n");
        }
        let count = s.images.len();
        for (i, img) in s.images.iter().enumerate() {
            let idx = i + 1;
            let img_name = if count == 1 {
                format!("{base}{}", img.extension)
            } else {
                format!("{base}-{idx}{}", img.extension)
            };
            let img_path = dir.join(&img_name);
            if let Err(e) = fs::write(&img_path, &img.bytes) {
                s.notice = Some(e.to_string());
                unsafe {
                    let _ = InvalidateRect(s.hwnd, None, false);
                }
                return;
            }
            let target = if img_name.contains([' ', '(', ')']) {
                format!("<{img_name}>")
            } else {
                img_name
            };
            if i > 0 {
                sb.push_str("\n\n");
            }
            sb.push_str(&format!("![image {idx}]({target})"));
        }
    }
    sb.push('\n');

    match fs::write(&path, sb.as_bytes()) {
        Ok(_) => {
            let fname = path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("note.md");
            s.notice = Some(f1("已保存：{0}", fname));
        }
        Err(e) => s.notice = Some(e.to_string()),
    }
    unsafe {
        let _ = InvalidateRect(s.hwnd, None, false);
    }
}

fn open_image(s: &mut NoteState, idx: usize) {
    let Some(img) = s.images.get_mut(idx) else {
        return;
    };
    let needs = img
        .temp_preview_path
        .as_ref()
        .map(|p| !p.exists())
        .unwrap_or(true);
    if needs {
        let temp_dir = std::env::temp_dir().join("YijianTodo-Preview");
        if let Err(e) = fs::create_dir_all(&temp_dir) {
            s.notice = Some(format!("{}{}", t("无法打开图片："), e));
            return;
        }
        let fname = format!(
            "preview-{}-{}{}",
            Local::now().format("%Y%m%d-%H%M%S-%3f"),
            &Uuid::new_v4().simple().to_string()[..6],
            img.extension
        );
        let p = temp_dir.join(fname);
        if let Err(e) = fs::write(&p, &img.bytes) {
            s.notice = Some(format!("{}{}", t("无法打开图片："), e));
            return;
        }
        img.temp_preview_path = Some(p);
    }
    if let Some(ref p) = img.temp_preview_path {
        if let Err(e) = open_path_in_shell(p) {
            s.notice = Some(format!("{}{}", t("无法打开图片："), e));
        }
    }
}

fn note_tooltip_text(hit: NoteHit) -> Option<String> {
    match hit {
        NoteHit::BtnNew => Some(t("新建便签")),
        NoteHit::BtnPaste => Some(t("粘贴图片")),
        NoteHit::BtnSave => Some(t("另存为")),
        NoteHit::BtnClose => Some(t("关闭便签")),
        NoteHit::Image(_) => Some(t("双击使用系统图片查看器打开")),
        NoteHit::HeaderDrag => None,
    }
}

fn paint_note(s: &mut NoteState) {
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

    for img in &mut s.images {
        if img.bitmap.is_none() {
            if let Ok(decoded) = s.d2d.decode_bitmap(&rt, &img.bytes) {
                img.bitmap = Some(decoded);
            }
        }
    }

    s.hits.clear();
    let p = s.palette;

    unsafe {
        rt.BeginDraw();
        rt.Clear(Some(&p.bg.d2d(1.0)));

        // Outer border
        rt.DrawRoundedRectangle(
            &DipRect::new(0.5, 0.5, cw - 1.0, ch - 1.0).rounded(12.0),
            &b.line,
            1.0,
            None,
        );

        // Header drag region
        s.hits.push((DipRect::new(0.0, 0.0, cw, 44.0), NoteHit::HeaderDrag));

        // Badge + Title
        let badge = DipRect::new(14.0, 11.0, 22.0, 22.0);
        rt.FillRoundedRectangle(&badge.rounded(6.0), &b.accent);
        s.d2d
            .draw_text_layout(&rt, &s.d2d.fmt_13, "✎", badge, &b.bg, false, true, true, None);
        s.d2d.draw_text_layout(
            &rt,
            &s.d2d.fmt_14,
            &t("小便签"),
            DipRect::new(44.0, 10.0, 130.0, 24.0),
            &b.fg,
            false,
            false,
            true,
            None,
        );

        // Toolbar buttons
        let btns = [
            (NoteHit::BtnClose, "✕"),
            (NoteHit::BtnSave, "💾"),
            (NoteHit::BtnPaste, "🖼"),
            (NoteHit::BtnNew, "＋"),
        ];
        let mut bx = cw - 36.0;
        let mut tip_anchor: Option<(DipRect, NoteHit)> = None;
        for (hit, icon) in btns {
            let r = DipRect::new(bx, 9.0, 26.0, 26.0);
            if s.hovered == Some(hit) {
                rt.FillRoundedRectangle(&r.rounded(6.0), &b.soft);
            }
            if s.tooltip_hit == Some(hit) {
                tip_anchor = Some((r, hit));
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
            s.hits.push((r, hit));
            bx -= 28.0;
        }

        // Rounded card frame around the multiline EDIT control
        if s.edit_frame.w > 0.0 && s.edit_frame.h > 0.0 {
            rt.FillRoundedRectangle(&s.edit_frame.rounded(8.0), &b.card);
            rt.DrawRoundedRectangle(&s.edit_frame.rounded(8.0), &b.line, 1.0, None);
        }

        // Images area below EDIT
        let edit_bottom = s.edit_frame.y + s.edit_frame.h;
        let footer_h = if s.notice.is_some() || !s.images.is_empty() {
            24.0
        } else {
            10.0
        };
        let img_area_top = edit_bottom + 10.0;
        let img_area_bottom = ch - footer_h;
        let view_h = (img_area_bottom - img_area_top).max(0.0);
        let img_view = DipRect::new(14.0, img_area_top, (cw - 28.0).max(40.0), view_h);
        s.img_view_rect = img_view;

        if !s.images.is_empty() && view_h > 10.0 {
            // Measure total content height first to clamp scroll_y accurately
            let avail_w = (cw - 44.0).max(40.0);
            let mut total_h = 0.0f32;
            for img in &s.images {
                if let Some((_, pw, ph)) = img.bitmap {
                    let aspect = (pw as f32) / (ph.max(1) as f32);
                    let dw = avail_w;
                    let dh = (dw / aspect.max(0.01)).min(220.0);
                    total_h += dh + 12.0 + 8.0;
                }
            }
            s.content_h = total_h.max(0.0);
            let max_scroll = (s.content_h - view_h).max(0.0);
            s.scroll_y = s.scroll_y.clamp(0.0, max_scroll);

            rt.PushAxisAlignedClip(
                &img_view.d2d(),
                windows::Win32::Graphics::Direct2D::D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
            );
            let mut y = img_area_top - s.scroll_y;
            for (idx, img) in s.images.iter().enumerate() {
                if let Some((ref bmp, pw, ph)) = img.bitmap {
                    let aspect = (pw as f32) / (ph.max(1) as f32);
                    let mut dw = avail_w;
                    let mut dh = dw / aspect.max(0.01);
                    if dh > 220.0 {
                        dh = 220.0;
                        dw = dh * aspect;
                    }
                    let card_r = DipRect::new(14.0, y, (cw - 32.0).max(40.0), dh + 12.0);
                    if card_r.y + card_r.h > img_area_top - 4.0 && card_r.y < img_area_bottom + 4.0
                    {
                        rt.FillRoundedRectangle(&card_r.rounded(8.0), &b.card);
                        rt.DrawRoundedRectangle(
                            &card_r.rounded(8.0),
                            if s.hovered == Some(NoteHit::Image(idx)) {
                                &b.accent
                            } else {
                                &b.line
                            },
                            1.0,
                            None,
                        );
                        let img_r = DipRect::new(
                            card_r.x + (card_r.w - dw) * 0.5,
                            card_r.y + 6.0,
                            dw,
                            dh,
                        );
                        rt.DrawBitmap(
                            bmp,
                            Some(&img_r.d2d()),
                            1.0,
                            D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                            None,
                        );
                        let hit_r = DipRect::new(
                            card_r.x,
                            card_r.y.max(img_area_top),
                            card_r.w,
                            (card_r.y + card_r.h).min(img_area_bottom) - card_r.y.max(img_area_top),
                        );
                        if hit_r.h > 0.0 {
                            if s.tooltip_hit == Some(NoteHit::Image(idx)) {
                                tip_anchor = Some((hit_r, NoteHit::Image(idx)));
                            }
                            s.hits.push((hit_r, NoteHit::Image(idx)));
                        }
                    }
                    y += card_r.h + 8.0;
                }
            }
            rt.PopAxisAlignedClip();

            s.sb_thumb = draw_scrollbar(
                &rt,
                &b,
                DipRect::new(cw - 14.0, img_area_top, 12.0, view_h),
                s.content_h,
                s.scroll_y,
                s.sb_hovered,
                s.sb_dragging,
            );
        } else {
            s.content_h = 0.0;
            s.scroll_y = 0.0;
            s.sb_thumb = None;
        }

        // Bottom hint / notice
        let msg = if let Some(ref n) = s.notice {
            Some(n.clone())
        } else if !s.images.is_empty() {
            Some(t("双击使用系统图片查看器打开"))
        } else {
            None
        };
        if let Some(txt) = msg {
            s.d2d.draw_text_layout(
                &rt,
                &s.d2d.fmt_10,
                &txt,
                DipRect::new(14.0, ch - 22.0, cw - 28.0, 18.0),
                &b.muted,
                false,
                false,
                true,
                None,
            );
        }

        if let Some((anchor, hit)) = tip_anchor {
            if let Some(tip) = note_tooltip_text(hit) {
                draw_tooltip(&rt, &s.d2d, &b, anchor, &tip, cw, ch);
            }
        }

        if rt.EndDraw(None, None).is_err() {
            s.rt = None;
            s.brushes = None;
            for img in &mut s.images {
                img.bitmap = None;
            }
        }
    }
}

fn show_editor_context_menu(s: &mut NoteState) {
    let mut start: u32 = 0;
    let mut end: u32 = 0;
    unsafe {
        let _ = SendMessageW(
            s.edit_hwnd,
            EM_GETSEL,
            WPARAM(&mut start as *mut u32 as usize),
            LPARAM(&mut end as *mut u32 as isize),
        );
    }
    let has_sel = end > start;
    let has_text = unsafe { GetWindowTextLengthW(s.edit_hwnd) } > 0;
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
                disabled: false,
            },
            MenuEntry::Item {
                id: 4,
                icon: "🖼".to_string(),
                label: t("粘贴图片"),
                destructive: false,
                disabled: false,
            },
            MenuEntry::Separator,
            MenuEntry::Item {
                id: 5,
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
                let _ = SendMessageW(s.edit_hwnd, WM_CUT, WPARAM(0), LPARAM(0));
            }
            Some(2) => {
                let _ = SendMessageW(s.edit_hwnd, WM_COPY, WPARAM(0), LPARAM(0));
            }
            Some(3) => {
                if !try_paste_image(s, false) && clipboard_has_text() {
                    let _ = SendMessageW(s.edit_hwnd, WM_PASTE_MSG, WPARAM(0), LPARAM(0));
                }
            }
            Some(4) => {
                try_paste_image(s, true);
            }
            Some(5) => {
                let _ = SendMessageW(s.edit_hwnd, EM_SETSEL, WPARAM(0), LPARAM(-1));
            }
            _ => {}
        }
    }
}

unsafe extern "system" fn note_edit_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut NoteState;
    if !ptr.is_null() {
        let s = &mut *ptr;
        if msg == WM_PASTE {
            if try_paste_image(s, false) {
                return LRESULT(0);
            }
        } else if msg == WM_CONTEXTMENU {
            show_editor_context_menu(s);
            return LRESULT(0);
        } else if msg == WM_KEYDOWN {
            let ctrl = GetKeyState(VK_CONTROL.0 as i32) < 0;
            let shift = GetKeyState(VK_SHIFT.0 as i32) < 0;
            let vk = wparam.0 as u32;
            if ctrl && vk == b'A' as u32 {
                let _ = SendMessageW(hwnd, EM_SETSEL, WPARAM(0), LPARAM(-1));
                return LRESULT(0);
            }
            if ctrl && vk == b'S' as u32 {
                save_note_as(s);
                return LRESULT(0);
            }
            if (ctrl && vk == b'V' as u32) || (shift && vk == 0x2D) {
                if try_paste_image(s, false) {
                    return LRESULT(0);
                }
            }
        }
        let proc: unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT =
            std::mem::transmute(s.prev_edit_proc);
        return CallWindowProcW(Some(proc), hwnd, msg, wparam, lparam);
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

unsafe extern "system" fn note_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if let Some(res) = handle_themed_menu_msg(msg, lparam) {
        return res;
    }

    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut NoteState;
    if ptr.is_null() {
        if msg == WM_NCCALCSIZE && wparam.0 != 0 {
            return LRESULT(0);
        }
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    let s = &mut *ptr;

    match msg {
        WM_NCCALCSIZE if wparam.0 != 0 => LRESULT(0),
        WM_ERASEBKGND => LRESULT(1),
        WM_GETMINMAXINFO => {
            let mmi = &mut *(lparam.0 as *mut MINMAXINFO);
            let scale = dpi_scale(hwnd);
            mmi.ptMinTrackSize.x = (220.0 * scale).round() as i32;
            mmi.ptMinTrackSize.y = (220.0 * scale).round() as i32;
            LRESULT(0)
        }
        WM_NCHITTEST => {
            let mut pt = POINT {
                x: (lparam.0 & 0xFFFF) as i16 as i32,
                y: ((lparam.0 >> 16) & 0xFFFF) as i16 as i32,
            };
            let _ = ScreenToClient(hwnd, &mut pt);
            let mut rc = RECT::default();
            let _ = GetClientRect(hwnd, &mut rc);
            let b = (6.0 * dpi_scale(hwnd)).round() as i32;
            let left = pt.x < b;
            let right = pt.x >= rc.right - b;
            let top = pt.y < b;
            let bottom = pt.y >= rc.bottom - b;
            let ht = match (left, right, top, bottom) {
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
            layout_note_edit(hwnd);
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
            paint_note(s);
            let _ = EndPaint(hwnd, &ps);
            LRESULT(0)
        }
        WM_TIMER => {
            if wparam.0 == TIMER_TOOLTIP {
                let _ = KillTimer(hwnd, TIMER_TOOLTIP);
                s.tooltip_hit = s.hovered;
                let _ = InvalidateRect(hwnd, None, false);
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let scale = dpi_scale(hwnd);
            let px = ((lparam.0 & 0xFFFF) as i16 as f32) / scale;
            let py = (((lparam.0 >> 16) & 0xFFFF) as i16 as f32) / scale;

            if s.sb_dragging {
                let track_h = (s.img_view_rect.h - 8.0).max(1.0);
                let thumb_h = s.sb_thumb.map(|t| t.h).unwrap_or(26.0);
                let span = (track_h - thumb_h).max(1.0);
                let frac = ((py - (s.img_view_rect.y + 4.0) - s.sb_drag_offset) / span)
                    .clamp(0.0, 1.0);
                let max_scroll = (s.content_h - s.img_view_rect.h).max(0.0);
                s.scroll_y = frac * max_scroll;
                let _ = InvalidateRect(hwnd, None, false);
                return LRESULT(0);
            }

            let sb_hov = s.sb_thumb.map(|t| t.contains(px, py)).unwrap_or(false);
            let hit = s
                .hits
                .iter()
                .rev()
                .find(|(r, _)| r.contains(px, py))
                .map(|(_, h)| *h);
            let cursor_id = match hit {
                Some(NoteHit::HeaderDrag) | None => IDC_ARROW,
                _ => IDC_HAND,
            };
            if let Ok(cur) = LoadCursorW(None, cursor_id) {
                SetCursor(cur);
            }
            if hit != s.hovered || sb_hov != s.sb_hovered {
                s.hovered = hit;
                s.sb_hovered = sb_hov;
                s.tooltip_hit = None;
                let _ = KillTimer(hwnd, TIMER_TOOLTIP);
                if hit.and_then(note_tooltip_text).is_some() {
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

            if let Some(thumb) = s.sb_thumb {
                if thumb.contains(px, py) {
                    s.sb_dragging = true;
                    s.sb_drag_offset = py - thumb.y;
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
                .map(|(_, h)| *h);
            match hit {
                Some(NoteHit::BtnClose) => {
                    let _ = PostMessageW(hwnd, WM_CLOSE, WPARAM(0), LPARAM(0));
                }
                Some(NoteHit::BtnNew) => {
                    let _ = PostMessageW(
                        s.owner,
                        WM_APP_OPEN_NOTE_FROM_NOTE,
                        WPARAM(0),
                        LPARAM(0),
                    );
                }
                Some(NoteHit::BtnPaste) => {
                    try_paste_image(s, true);
                }
                Some(NoteHit::BtnSave) => {
                    save_note_as(s);
                }
                Some(NoteHit::HeaderDrag) | None => {
                    let _ = ReleaseCapture();
                    let _ = SendMessageW(
                        hwnd,
                        WM_NCLBUTTONDOWN,
                        WPARAM(HTCAPTION as usize),
                        LPARAM(0),
                    );
                }
                Some(NoteHit::Image(_)) => {}
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            if s.sb_dragging {
                s.sb_dragging = false;
                let _ = ReleaseCapture();
                let _ = InvalidateRect(hwnd, None, false);
            }
            LRESULT(0)
        }
        WM_LBUTTONDBLCLK => {
            let scale = dpi_scale(hwnd);
            let px = ((lparam.0 & 0xFFFF) as i16 as f32) / scale;
            let py = (((lparam.0 >> 16) & 0xFFFF) as i16 as f32) / scale;
            if let Some(NoteHit::Image(idx)) = s
                .hits
                .iter()
                .rev()
                .find(|(r, _)| r.contains(px, py))
                .map(|(_, h)| *h)
            {
                open_image(s, idx);
            }
            LRESULT(0)
        }
        WM_RBUTTONUP => {
            let scale = dpi_scale(hwnd);
            let px = ((lparam.0 & 0xFFFF) as i16 as f32) / scale;
            let py = (((lparam.0 >> 16) & 0xFFFF) as i16 as f32) / scale;
            if let Some(NoteHit::Image(idx)) = s
                .hits
                .iter()
                .rev()
                .find(|(r, _)| r.contains(px, py))
                .map(|(_, h)| *h)
            {
                let mut pt = POINT::default();
                let _ = GetCursorPos(&mut pt);
                if let Some(cmd) = show_themed_popup_menu(
                    hwnd,
                    s.palette,
                    pt.x,
                    pt.y,
                    false,
                    vec![
                        MenuEntry::Item {
                            id: 1,
                            icon: "↗".to_string(),
                            label: t("打开图片"),
                            destructive: false,
                            disabled: false,
                        },
                        MenuEntry::Item {
                            id: 2,
                            icon: "×".to_string(),
                            label: t("删除图片"),
                            destructive: true,
                            disabled: false,
                        },
                    ],
                ) {
                    if cmd == 1 {
                        open_image(s, idx);
                    } else if cmd == 2 && idx < s.images.len() {
                        s.images.remove(idx);
                        layout_note_edit(hwnd);
                        let _ = InvalidateRect(hwnd, None, false);
                    }
                }
            }
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            let delta = ((wparam.0 >> 16) as i16) as f32 / 120.0;
            let max_scroll = (s.content_h - s.img_view_rect.h).max(0.0);
            s.scroll_y = (s.scroll_y - delta * 36.0).clamp(0.0, max_scroll);
            let _ = InvalidateRect(hwnd, None, false);
            LRESULT(0)
        }
        WM_CLOSE => {
            let _ = DestroyWindow(hwnd);
            LRESULT(0)
        }
        WM_DESTROY => {
            let _ = KillTimer(hwnd, TIMER_TOOLTIP);
            let _ = PostMessageW(
                s.owner,
                WM_APP_NOTE_CLOSED,
                WPARAM(hwnd.0 as usize),
                LPARAM(0),
            );
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            drop(Box::from_raw(ptr));
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}
