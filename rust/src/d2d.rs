use windows::core::{Interface, HSTRING};
use windows::Win32::Foundation::{COLORREF, HWND, RECT};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_PIXEL_FORMAT, D2D_POINT_2F, D2D_RECT_F,
    D2D_SIZE_U,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1Bitmap, ID2D1Factory, ID2D1HwndRenderTarget, ID2D1RenderTarget,
    ID2D1SolidColorBrush, D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
    D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_HWND_RENDER_TARGET_PROPERTIES,
    D2D1_PRESENT_OPTIONS_NONE, D2D1_RENDER_TARGET_PROPERTIES, D2D1_RENDER_TARGET_TYPE_SOFTWARE,
    D2D1_ROUNDED_RECT,
};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, IDWriteTextFormat, IDWriteTextLayout,
    DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL,
    DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_HIT_TEST_METRICS,
    DWRITE_LINE_SPACING_METHOD_UNIFORM, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    DWRITE_PARAGRAPH_ALIGNMENT_NEAR, DWRITE_TEXT_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_METRICS, DWRITE_TEXT_RANGE,
    DWRITE_WORD_WRAPPING_WRAP,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Imaging::D2D::IWICImagingFactory2;
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone,
    WICBitmapPaletteTypeMedianCut, WICDecodeMetadataCacheOnLoad,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED,
};
use windows::Win32::UI::HiDpi::GetDpiForWindow;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rgb {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl Rgb {
    pub const fn hex(v: u32) -> Self {
        Self {
            r: ((v >> 16) & 0xFF) as u8,
            g: ((v >> 8) & 0xFF) as u8,
            b: (v & 0xFF) as u8,
        }
    }

    pub fn d2d(self, a: f32) -> D2D1_COLOR_F {
        D2D1_COLOR_F {
            r: self.r as f32 / 255.0,
            g: self.g as f32 / 255.0,
            b: self.b as f32 / 255.0,
            a,
        }
    }

    pub fn colorref(self) -> COLORREF {
        COLORREF((self.r as u32) | ((self.g as u32) << 8) | ((self.b as u32) << 16))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LevelPalette {
    pub card: Rgb,
    pub border: Rgb,
    pub marker: Rgb,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Palette {
    pub dark: bool,
    pub bg: Rgb,
    pub card: Rgb,
    pub fg: Rgb,
    pub muted: Rgb,
    pub line: Rgb,
    pub accent: Rgb,
    pub soft: Rgb,
    pub danger: Rgb,
    pub drop_bright: Rgb,
    pub levels: [LevelPalette; 5],
}

impl Palette {
    pub fn for_dark(dark: bool) -> Self {
        if dark {
            let card = Rgb::hex(0x29322c);
            let line = Rgb::hex(0x3a463e);
            let accent = Rgb::hex(0xa1c6a7);
            Self {
                dark: true,
                bg: Rgb::hex(0x1e2421),
                card,
                fg: Rgb::hex(0xf0f3ef),
                muted: Rgb::hex(0xb3beb5),
                line,
                accent,
                soft: Rgb::hex(0x303e34),
                danger: Rgb::hex(0xd99b8f),
                drop_bright: Rgb::hex(0x43574a),
                levels: [
                    LevelPalette { card, border: line, marker: accent },
                    LevelPalette { card: Rgb::hex(0x243236), border: Rgb::hex(0x354d54), marker: Rgb::hex(0x70b9c9) },
                    LevelPalette { card: Rgb::hex(0x332e23), border: Rgb::hex(0x4f4634), marker: Rgb::hex(0xd9a862) },
                    LevelPalette { card: Rgb::hex(0x2d2a36), border: Rgb::hex(0x464057), marker: Rgb::hex(0xad99cf) },
                    LevelPalette { card: Rgb::hex(0x362928), border: Rgb::hex(0x543d3b), marker: Rgb::hex(0xd68c82) },
                ],
            }
        } else {
            let card = Rgb::hex(0xffffff);
            let line = Rgb::hex(0xe5ebe3);
            let accent = Rgb::hex(0x4f765c);
            Self {
                dark: false,
                bg: Rgb::hex(0xfbfcf9),
                card,
                fg: Rgb::hex(0x28382d),
                muted: Rgb::hex(0x8a978d),
                line,
                accent,
                soft: Rgb::hex(0xedf3e9),
                danger: Rgb::hex(0xad645a),
                drop_bright: Rgb::hex(0xe4efe7),
                levels: [
                    LevelPalette { card, border: line, marker: accent },
                    LevelPalette { card: Rgb::hex(0xf1f6f8), border: Rgb::hex(0xcfe0e5), marker: Rgb::hex(0x3e7d8c) },
                    LevelPalette { card: Rgb::hex(0xfaf5eb), border: Rgb::hex(0xe7d9bf), marker: Rgb::hex(0xb57d3c) },
                    LevelPalette { card: Rgb::hex(0xf4f2f9), border: Rgb::hex(0xdcd5ea), marker: Rgb::hex(0x79629e) },
                    LevelPalette { card: Rgb::hex(0xfbf2f0), border: Rgb::hex(0xead3ce), marker: Rgb::hex(0xb36358) },
                ],
            }
        }
    }
}

pub fn level_index(depth: usize) -> usize {
    if depth == 0 {
        0
    } else {
        1 + (depth - 1) % 4
    }
}

#[derive(Clone)]
pub struct LevelBrush {
    pub card: ID2D1SolidColorBrush,
    pub border: ID2D1SolidColorBrush,
    pub marker: ID2D1SolidColorBrush,
}

#[derive(Clone)]
pub struct BrushSet {
    pub bg: ID2D1SolidColorBrush,
    pub card: ID2D1SolidColorBrush,
    pub card_drag: ID2D1SolidColorBrush,
    pub fg: ID2D1SolidColorBrush,
    pub fg_dim: ID2D1SolidColorBrush,
    pub fg_hover: ID2D1SolidColorBrush,
    pub muted: ID2D1SolidColorBrush,
    pub muted_thumb: ID2D1SolidColorBrush,
    pub muted_thumb_hover: ID2D1SolidColorBrush,
    pub line: ID2D1SolidColorBrush,
    pub accent: ID2D1SolidColorBrush,
    pub accent_soft: ID2D1SolidColorBrush,
    pub sel_bg: ID2D1SolidColorBrush,
    pub soft: ID2D1SolidColorBrush,
    pub danger: ID2D1SolidColorBrush,
    pub drop_bright: ID2D1SolidColorBrush,
    pub levels: [LevelBrush; 5],
}

impl BrushSet {
    pub fn new(rt: &ID2D1HwndRenderTarget, p: Palette) -> windows::core::Result<Self> {
        let mk_lvl = |lp: LevelPalette| -> windows::core::Result<LevelBrush> {
            Ok(LevelBrush {
                card: brush(rt, lp.card, 1.0)?,
                border: brush(rt, lp.border, 1.0)?,
                marker: brush(rt, lp.marker, 1.0)?,
            })
        };
        Ok(Self {
            bg: brush(rt, p.bg, 1.0)?,
            card: brush(rt, p.card, 1.0)?,
            card_drag: brush(rt, p.card, 0.92)?,
            fg: brush(rt, p.fg, 1.0)?,
            fg_dim: brush(rt, p.fg, 0.60)?,
            fg_hover: brush(rt, p.fg, 0.72)?,
            muted: brush(rt, p.muted, 1.0)?,
            muted_thumb: brush(rt, p.muted, 0.35)?,
            muted_thumb_hover: brush(rt, p.muted, 0.70)?,
            line: brush(rt, p.line, 1.0)?,
            accent: brush(rt, p.accent, 1.0)?,
            accent_soft: brush(rt, p.accent, 0.40)?,
            sel_bg: brush(rt, p.accent, 0.30)?,
            soft: brush(rt, p.soft, 1.0)?,
            danger: brush(rt, p.danger, 1.0)?,
            drop_bright: brush(rt, p.drop_bright, 1.0)?,
            levels: [
                mk_lvl(p.levels[0])?,
                mk_lvl(p.levels[1])?,
                mk_lvl(p.levels[2])?,
                mk_lvl(p.levels[3])?,
                mk_lvl(p.levels[4])?,
            ],
        })
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct DipRect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl DipRect {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    pub fn contains(self, px: f32, py: f32) -> bool {
        px >= self.x && px <= self.x + self.w && py >= self.y && py <= self.y + self.h
    }

    pub fn d2d(self) -> D2D_RECT_F {
        D2D_RECT_F {
            left: self.x,
            top: self.y,
            right: self.x + self.w,
            bottom: self.y + self.h,
        }
    }

    pub fn rounded(self, radius: f32) -> D2D1_ROUNDED_RECT {
        D2D1_ROUNDED_RECT {
            rect: self.d2d(),
            radiusX: radius,
            radiusY: radius,
        }
    }
}

pub fn dpi_scale(hwnd: HWND) -> f32 {
    let dpi = unsafe { GetDpiForWindow(hwnd) };
    if dpi == 0 {
        1.0
    } else {
        dpi as f32 / 96.0
    }
}

pub struct D2dShared {
    pub d2d: ID2D1Factory,
    pub dwrite: IDWriteFactory,
    pub wic: IWICImagingFactory2,
    pub fmt_10: IDWriteTextFormat,
    pub fmt_10_bold: IDWriteTextFormat,
    pub fmt_11: IDWriteTextFormat,
    pub fmt_13: IDWriteTextFormat,
    pub fmt_14: IDWriteTextFormat,
    pub fmt_16: IDWriteTextFormat,
    pub fmt_17: IDWriteTextFormat,
    pub fmt_poem: IDWriteTextFormat,
    pub fmt_icon_15: IDWriteTextFormat,
    pub fmt_icon_18: IDWriteTextFormat,
    pub fmt_icon_20: IDWriteTextFormat,
}

impl D2dShared {
    pub fn init() -> windows::core::Result<Self> {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let d2d: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let dwrite: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let wic: IWICImagingFactory2 =
                CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;

            let mk = |family: &str, size: f32, bold: bool| -> windows::core::Result<IDWriteTextFormat> {
                let fam = HSTRING::from(family);
                let loc = HSTRING::from("zh-CN");
                let fmt = dwrite.CreateTextFormat(
                    &fam,
                    None,
                    if bold {
                        DWRITE_FONT_WEIGHT_SEMI_BOLD
                    } else {
                        DWRITE_FONT_WEIGHT_NORMAL
                    },
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    size,
                    &loc,
                )?;
                fmt.SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP)?;
                Ok(fmt)
            };

            let fmt_poem = mk("KaiTi", 23.0, false)?;
            fmt_poem.SetLineSpacing(DWRITE_LINE_SPACING_METHOD_UNIFORM, 35.0, 27.0)?;

            Ok(Self {
                fmt_10: mk("Microsoft YaHei UI", 10.0, false)?,
                fmt_10_bold: mk("Microsoft YaHei UI", 10.0, true)?,
                fmt_11: mk("Microsoft YaHei UI", 11.0, false)?,
                fmt_13: mk("Microsoft YaHei UI", 13.0, false)?,
                fmt_14: mk("Microsoft YaHei UI", 14.0, false)?,
                fmt_16: mk("Microsoft YaHei UI", 16.0, false)?,
                fmt_17: mk("Microsoft YaHei UI", 17.0, false)?,
                fmt_poem,
                fmt_icon_15: mk("Segoe UI Symbol", 15.0, false)?,
                fmt_icon_18: mk("Segoe UI Symbol", 18.0, false)?,
                fmt_icon_20: mk("Segoe UI Symbol", 20.0, false)?,
                d2d,
                dwrite,
                wic,
            })
        }
    }

    pub fn create_target(
        &self,
        hwnd: HWND,
        rc: RECT,
    ) -> windows::core::Result<ID2D1HwndRenderTarget> {
        let width = (rc.right - rc.left).max(1) as u32;
        let height = (rc.bottom - rc.top).max(1) as u32;
        let rt_props = D2D1_RENDER_TARGET_PROPERTIES {
            r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            ..Default::default()
        };
        let hwnd_props = D2D1_HWND_RENDER_TARGET_PROPERTIES {
            hwnd,
            pixelSize: D2D_SIZE_U { width, height },
            presentOptions: D2D1_PRESENT_OPTIONS_NONE,
        };
        unsafe { self.d2d.CreateHwndRenderTarget(&rt_props, &hwnd_props) }
    }

    pub fn create_layout(
        &self,
        fmt: &IDWriteTextFormat,
        text: &str,
        max_w: f32,
        max_h: f32,
        strikethrough: bool,
        center_h: bool,
        center_v: bool,
        line_h: Option<f32>,
    ) -> Option<(IDWriteTextLayout, f32, f32)> {
        let wtext: Vec<u16> = text.encode_utf16().collect();
        unsafe {
            let layout: IDWriteTextLayout = self
                .dwrite
                .CreateTextLayout(&wtext, fmt, max_w.max(10.0), max_h.max(10.0))
                .ok()?;
            if let Some(lh) = line_h {
                let _ = layout.SetLineSpacing(DWRITE_LINE_SPACING_METHOD_UNIFORM, lh, lh * 0.78);
            }
            let _ = layout.SetTextAlignment(if center_h {
                DWRITE_TEXT_ALIGNMENT_CENTER
            } else {
                DWRITE_TEXT_ALIGNMENT_LEADING
            });
            let _ = layout.SetParagraphAlignment(if center_v {
                DWRITE_PARAGRAPH_ALIGNMENT_CENTER
            } else {
                DWRITE_PARAGRAPH_ALIGNMENT_NEAR
            });
            if strikethrough && !wtext.is_empty() {
                let _ = layout.SetStrikethrough(
                    true,
                    DWRITE_TEXT_RANGE {
                        startPosition: 0,
                        length: wtext.len() as u32,
                    },
                );
            }
            let mut m = DWRITE_TEXT_METRICS::default();
            if layout.GetMetrics(&mut m).is_ok() {
                Some((layout, m.widthIncludingTrailingWhitespace, m.height))
            } else {
                Some((layout, 0.0, 20.0))
            }
        }
    }

    pub fn measure_text(
        &self,
        fmt: &IDWriteTextFormat,
        text: &str,
        max_w: f32,
        line_h: Option<f32>,
    ) -> (f32, f32) {
        if text.is_empty() {
            return (0.0, line_h.unwrap_or(20.0));
        }
        self.create_layout(fmt, text, max_w, 10_000.0, false, false, false, line_h)
            .map(|(_, w, h)| (w, h))
            .unwrap_or((0.0, 20.0))
    }

    pub fn draw_text_layout(
        &self,
        rt: &ID2D1HwndRenderTarget,
        fmt: &IDWriteTextFormat,
        text: &str,
        rect: DipRect,
        brush: &ID2D1SolidColorBrush,
        strikethrough: bool,
        center_h: bool,
        center_v: bool,
        line_h: Option<f32>,
    ) {
        if text.is_empty() || rect.w <= 1.0 || rect.h <= 1.0 {
            return;
        }
        if let Some((layout, _, _)) = self.create_layout(
            fmt,
            text,
            rect.w,
            rect.h,
            strikethrough,
            center_h,
            center_v,
            line_h,
        ) {
            unsafe {
                rt.DrawTextLayout(
                    D2D_POINT_2F {
                        x: rect.x,
                        y: rect.y,
                    },
                    &layout,
                    brush,
                    D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
                );
            }
        }
    }

    pub fn draw_selectable_text(
        &self,
        rt: &ID2D1HwndRenderTarget,
        fmt: &IDWriteTextFormat,
        text: &str,
        rect: DipRect,
        brush: &ID2D1SolidColorBrush,
        sel_brush: &ID2D1SolidColorBrush,
        selection: Option<(u32, u32)>,
        line_h: Option<f32>,
    ) {
        if text.is_empty() || rect.w <= 1.0 || rect.h <= 1.0 {
            return;
        }
        let Some((layout, _, _)) =
            self.create_layout(fmt, text, rect.w, rect.h, false, false, false, line_h)
        else {
            return;
        };
        unsafe {
            if let Some((a, b)) = selection {
                let start = a.min(b);
                let end = a.max(b);
                if end > start {
                    let mut count = 0u32;
                    let _ = layout.HitTestTextRange(start, end - start, rect.x, rect.y, None, &mut count);
                    if count > 0 {
                        let mut metrics = vec![DWRITE_HIT_TEST_METRICS::default(); count as usize];
                        if layout
                            .HitTestTextRange(
                                start,
                                end - start,
                                rect.x,
                                rect.y,
                                Some(&mut metrics),
                                &mut count,
                            )
                            .is_ok()
                        {
                            for m in metrics.iter().take(count as usize) {
                                let sr = DipRect::new(m.left, m.top, m.width.max(2.0), m.height);
                                rt.FillRectangle(&sr.d2d(), sel_brush);
                            }
                        }
                    }
                }
            }
            rt.DrawTextLayout(
                D2D_POINT_2F {
                    x: rect.x,
                    y: rect.y,
                },
                &layout,
                brush,
                D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
            );
        }
    }

    pub fn hit_test_text_pos(
        &self,
        fmt: &IDWriteTextFormat,
        text: &str,
        rect: DipRect,
        px: f32,
        py: f32,
        line_h: Option<f32>,
    ) -> u32 {
        let Some((layout, _, _)) =
            self.create_layout(fmt, text, rect.w, rect.h, false, false, false, line_h)
        else {
            return 0;
        };
        let mut is_trailing = windows::Win32::Foundation::BOOL(0);
        let mut is_inside = windows::Win32::Foundation::BOOL(0);
        let mut metrics = DWRITE_HIT_TEST_METRICS::default();
        unsafe {
            if layout
                .HitTestPoint(
                    px - rect.x,
                    py - rect.y,
                    &mut is_trailing,
                    &mut is_inside,
                    &mut metrics,
                )
                .is_ok()
            {
                let base = metrics.textPosition;
                if is_trailing.as_bool() {
                    base + metrics.length
                } else {
                    base
                }
            } else {
                0
            }
        }
    }

    pub fn decode_bitmap(
        &self,
        rt: &ID2D1HwndRenderTarget,
        bytes: &[u8],
    ) -> windows::core::Result<(ID2D1Bitmap, u32, u32)> {
        unsafe {
            let stream = self.wic.CreateStream()?;
            stream.InitializeFromMemory(bytes)?;
            let decoder = self.wic.CreateDecoderFromStream(
                &stream,
                std::ptr::null(),
                WICDecodeMetadataCacheOnLoad,
            )?;
            let frame = decoder.GetFrame(0)?;
            let mut w = 0u32;
            let mut h = 0u32;
            frame.GetSize(&mut w, &mut h)?;
            let conv = self.wic.CreateFormatConverter()?;
            conv.Initialize(
                &frame,
                &GUID_WICPixelFormat32bppPBGRA,
                WICBitmapDitherTypeNone,
                None,
                0.0,
                WICBitmapPaletteTypeMedianCut,
            )?;
            let bmp = rt.CreateBitmapFromWicBitmap(&conv, None)?;
            Ok((bmp, w, h))
        }
    }

    pub fn is_valid_image(&self, bytes: &[u8]) -> bool {
        unsafe {
            let Ok(stream) = self.wic.CreateStream() else {
                return false;
            };
            if stream.InitializeFromMemory(bytes).is_err() {
                return false;
            }
            let Ok(decoder) = self.wic.CreateDecoderFromStream(
                &stream,
                std::ptr::null(),
                WICDecodeMetadataCacheOnLoad,
            ) else {
                return false;
            };
            let Ok(frame) = decoder.GetFrame(0) else {
                return false;
            };
            let (mut w, mut h) = (0u32, 0u32);
            frame.GetSize(&mut w, &mut h).is_ok() && w > 0 && h > 0
        }
    }
}

pub fn utf16_slice(text: &str, a: u32, b: u32) -> String {
    let start = a.min(b) as usize;
    let end = a.max(b) as usize;
    let units: Vec<u16> = text.encode_utf16().collect();
    let s = start.min(units.len());
    let e = end.min(units.len());
    if e <= s {
        return String::new();
    }
    String::from_utf16_lossy(&units[s..e])
}

pub fn draw_scrollbar(
    rt: &ID2D1HwndRenderTarget,
    brushes: &BrushSet,
    view: DipRect,
    content_h: f32,
    scroll_y: f32,
    hovered: bool,
    dragging: bool,
) -> Option<DipRect> {
    if content_h <= view.h + 1.0 || view.h <= 20.0 {
        return None;
    }
    let track_h = view.h - 8.0;
    let ratio = (view.h / content_h).clamp(0.05, 1.0);
    let thumb_h = (track_h * ratio).max(26.0).min(track_h);
    let max_scroll = (content_h - view.h).max(1.0);
    let scroll_frac = (scroll_y / max_scroll).clamp(0.0, 1.0);
    let thumb_y = view.y + 4.0 + (track_h - thumb_h) * scroll_frac;
    let thumb_r = DipRect::new(view.x + view.w - 8.0, thumb_y, 5.0, thumb_h);
    let b = if dragging {
        &brushes.accent
    } else if hovered {
        &brushes.muted_thumb_hover
    } else {
        &brushes.muted_thumb
    };
    unsafe {
        rt.FillRoundedRectangle(&thumb_r.rounded(2.5), b);
    }
    Some(DipRect::new(view.x + view.w - 12.0, thumb_y, 12.0, thumb_h))
}

pub fn draw_tooltip(
    rt: &ID2D1HwndRenderTarget,
    d2d: &D2dShared,
    brushes: &BrushSet,
    anchor: DipRect,
    text: &str,
    cw: f32,
    ch: f32,
) {
    if text.is_empty() {
        return;
    }
    let (tw, th) = d2d.measure_text(&d2d.fmt_11, text, 240.0, None);
    let box_w = (tw + 16.0).min(cw - 16.0).max(32.0);
    let box_h = th + 10.0;
    let mut x = anchor.x + (anchor.w - box_w) * 0.5;
    x = x.clamp(8.0, (cw - box_w - 8.0).max(8.0));
    let mut y = anchor.y + anchor.h + 6.0;
    if y + box_h > ch - 8.0 {
        y = (anchor.y - box_h - 6.0).max(8.0);
    }
    let r = DipRect::new(x, y, box_w, box_h);
    unsafe {
        rt.FillRoundedRectangle(&r.rounded(6.0), &brushes.card);
        rt.DrawRoundedRectangle(&r.rounded(6.0), &brushes.line, 1.0, None);
    }
    d2d.draw_text_layout(
        rt,
        &d2d.fmt_11,
        text,
        DipRect::new(r.x + 8.0, r.y + 5.0, r.w - 16.0, th),
        &brushes.fg,
        false,
        false,
        true,
        None,
    );
}

pub fn brush(
    rt: &ID2D1HwndRenderTarget,
    rgb: Rgb,
    alpha: f32,
) -> windows::core::Result<ID2D1SolidColorBrush> {
    let base: ID2D1RenderTarget = rt.cast()?;
    unsafe { base.CreateSolidColorBrush(&rgb.d2d(alpha), None) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn level_index_keeps_top_level_distinct_and_cycles_subtasks() {
        assert_eq!(level_index(0), 0);
        assert_eq!(level_index(1), 1);
        assert_eq!(level_index(2), 2);
        assert_eq!(level_index(3), 3);
        assert_eq!(level_index(4), 4);
        assert_eq!(level_index(5), 1);
        assert_eq!(level_index(6), 2);
    }
}
