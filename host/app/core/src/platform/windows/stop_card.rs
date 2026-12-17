//! The hotkey's "End the stream?" card: a compact card in the top-right corner of the streamed
//! display, never centred, so the middle of the game stays clear. It replaces Windows' message
//! box, which opened in the middle of the TV's picture.
//!
//! Its own small window, drawn with GDI by the Host itself (not the webview), so it opens at
//! once and costs nothing while hidden: topmost, no taskbar entry, takes the keyboard. Sized
//! from the display's height (at 1920 × 1080: 640 px wide, title 40 px, body and buttons 30 px,
//! nothing under 24 px), inside the overscan-safe margin (96 × 56 px at 1920 × 1080). Focus
//! starts on Keep streaming; Esc keeps streaming, Enter or Space presses the focused button,
//! Tab and the arrows move between the two, the mouse works too. It closes on its own after
//! the given time with Keep streaming. Owner-approved board, 2026-11-08.

use ::windows::core::PCWSTR;
use ::windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use ::windows::Win32::Graphics::Dwm::{
    DwmSetWindowAttribute, DWMWA_BORDER_COLOR, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
};
use ::windows::Win32::Graphics::Gdi::*;
use ::windows::Win32::System::LibraryLoader::GetModuleHandleW;
use ::windows::Win32::UI::Input::KeyboardAndMouse::{
    SetFocus, VK_ESCAPE, VK_LEFT, VK_RETURN, VK_RIGHT, VK_SPACE, VK_TAB,
};
use ::windows::Win32::UI::WindowsAndMessaging::*;
use std::cell::RefCell;
use std::time::{Duration, Instant};

/// The window class; [`close`] finds an open card by it.
const CLASS: &str = "PyrovisionStopCard";
const TIMER_ID: usize = 1;

/// The card's words (the caller's constants, where the wording lint reads them).
pub struct Text {
    pub brand: &'static str,
    pub title: &'static str,
    pub body: &'static str,
    pub keep: &'static str,
    pub end: &'static str,
    /// "Closes in {secs} s".
    pub closes_in: &'static str,
    /// The line under the buttons, before and after the keys drawn as key caps.
    pub again_before: &'static str,
    pub again_after: &'static str,
    pub keys: &'static [&'static str],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer {
    Keep,
    End,
}

// Colours (ui-guidelines tokens)
const PANEL: u32 = 0x211A25;
const EDGE: u32 = 0x3A2F40;
const EDGE_HOVER: u32 = 0x5A4A63;
const RAISED: u32 = 0x2A2130;
const SINK: u32 = 0x0F0B11;
const TEXT: u32 = 0xFFF7FB;
const TEXT_SOFT: u32 = 0xC9BECC;
const TEXT_MUTED: u32 = 0xB8ADBB;
const PEACH: u32 = 0xFFB38A;
const BUBBLEGUM: u32 = 0xFF8FC7;
const CHARCOAL: u32 = 0x17121A;

/// #RRGGBB to GDI's 0x00BBGGRR.
fn rgb(c: u32) -> COLORREF {
    COLORREF(((c & 0xFF) << 16) | (c & 0xFF00) | ((c >> 16) & 0xFF))
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

struct Fonts {
    small: HFONT,
    small_bold: HFONT,
    title: HFONT,
    body: HFONT,
    button: HFONT,
}

impl Fonts {
    fn new(s: f32) -> Fonts {
        let face: Vec<u16> = "Segoe UI".encode_utf16().chain([0]).collect();
        let make = |px: f32, weight: i32| unsafe {
            CreateFontW(
                -(px * s).round() as i32,
                0,
                0,
                0,
                weight,
                0,
                0,
                0,
                DEFAULT_CHARSET,
                OUT_DEFAULT_PRECIS,
                CLIP_DEFAULT_PRECIS,
                CLEARTYPE_QUALITY,
                0,
                PCWSTR(face.as_ptr()),
            )
        };
        Fonts {
            small: make(24.0, 400),
            small_bold: make(22.0, FW_SEMIBOLD.0 as i32),
            title: make(40.0, FW_SEMIBOLD.0 as i32),
            body: make(30.0, 400),
            button: make(30.0, FW_SEMIBOLD.0 as i32),
        }
    }

    fn delete(&self) {
        for f in [
            self.small,
            self.small_bold,
            self.title,
            self.body,
            self.button,
        ] {
            // SAFETY: fonts this card made and no DC holds any more
            unsafe {
                let _ = DeleteObject(f.into());
            }
        }
    }
}

/// Where everything goes, in client pixels.
struct Layout {
    w: i32,
    h: i32,
    mark: RECT,
    header: RECT,
    title: RECT,
    body: RECT,
    keep: RECT,
    end: RECT,
    again: RECT,
    bar: RECT,
}

struct Card {
    text: Text,
    s: f32,
    fonts: Fonts,
    layout: Layout,
    start: Instant,
    total: Duration,
    /// 0: Keep streaming, 1: End stream.
    focus: usize,
    hover: Option<usize>,
    answer: Answer,
}

thread_local! {
    static CARD: RefCell<Option<Card>> = const { RefCell::new(None) };
}

fn text_size(hdc: HDC, font: HFONT, s: &str) -> SIZE {
    let mut size = SIZE::default();
    // SAFETY: a DC and a font this card made; the string outlives the call
    unsafe {
        let old = SelectObject(hdc, font.into());
        let _ = GetTextExtentPoint32W(hdc, &wide(s), &mut size);
        SelectObject(hdc, old);
    }
    size
}

/// Lay the card out for a display `scale` × 1080 px tall, measuring with `hdc`.
fn layout(hdc: HDC, text: &Text, fonts: &Fonts, s: f32) -> Layout {
    let px = |v: f32| (v * s).round() as i32;
    let w = px(640.0);
    let pad = px(32.0);
    let mut y = px(26.0);
    let mark = RECT {
        left: pad,
        top: y,
        right: pad + px(32.0),
        bottom: y + px(32.0),
    };
    let header = RECT {
        left: pad + px(42.0),
        top: y,
        right: w - pad,
        bottom: y + px(32.0),
    };
    y += px(32.0) + px(12.0);
    let title = RECT {
        left: pad,
        top: y,
        right: w - pad,
        bottom: y + px(52.0),
    };
    y += px(52.0) + px(6.0);
    let mut body = RECT {
        left: pad,
        top: y,
        right: w - pad,
        bottom: y,
    };
    // SAFETY: a DC and a font this card made; the buffer outlives the call
    unsafe {
        let old = SelectObject(hdc, fonts.body.into());
        let mut t = wide(text.body);
        DrawTextW(
            hdc,
            &mut t,
            &mut body,
            DT_WORDBREAK | DT_CALCRECT | DT_NOPREFIX,
        );
        SelectObject(hdc, old);
    }
    body.right = w - pad;
    y = body.bottom + px(22.0);
    let bh = px(64.0);
    let bw = |label: &str| text_size(hdc, fonts.button, label).cx + px(56.0);
    let end = RECT {
        left: w - pad - bw(text.end),
        top: y,
        right: w - pad,
        bottom: y + bh,
    };
    let keep = RECT {
        left: end.left - px(16.0) - bw(text.keep),
        top: y,
        right: end.left - px(16.0),
        bottom: y + bh,
    };
    y += bh + px(18.0);
    let again = RECT {
        left: pad,
        top: y,
        right: w - pad,
        bottom: y + px(36.0),
    };
    y += px(36.0) + px(16.0);
    let bar = RECT {
        left: pad,
        top: y,
        right: w - pad,
        bottom: y + px(6.0),
    };
    y += px(6.0) + px(24.0);
    Layout {
        w,
        h: y,
        mark,
        header,
        title,
        body,
        keep,
        end,
        again,
        bar,
    }
}

/// Fill a rounded rectangle, with an edge in `edge` (`None`: no edge).
fn round_rect(hdc: HDC, r: &RECT, radius: i32, fill: Option<u32>, edge: Option<(u32, i32)>) {
    // SAFETY: GDI objects made and deleted here, selected only while drawing
    unsafe {
        let brush = fill.map(|c| CreateSolidBrush(rgb(c)));
        let pen = edge.map(|(c, w)| CreatePen(PS_SOLID, w.max(1), rgb(c)));
        let old_b = SelectObject(hdc, brush.map_or(GetStockObject(NULL_BRUSH), |b| b.into()));
        let old_p = SelectObject(hdc, pen.map_or(GetStockObject(NULL_PEN), |p| p.into()));
        let _ = RoundRect(hdc, r.left, r.top, r.right, r.bottom, radius, radius);
        SelectObject(hdc, old_b);
        SelectObject(hdc, old_p);
        if let Some(b) = brush {
            let _ = DeleteObject(b.into());
        }
        if let Some(p) = pen {
            let _ = DeleteObject(p.into());
        }
    }
}

/// Peach to bubblegum, left to right, clipped to a rounded rectangle.
fn gradient(hdc: HDC, r: &RECT, radius: i32) {
    let c = |v: u32, shift: u32| (((v >> shift) & 0xFF) as u16) << 8;
    let vx = [
        TRIVERTEX {
            x: r.left,
            y: r.top,
            Red: c(PEACH, 16),
            Green: c(PEACH, 8),
            Blue: c(PEACH, 0),
            Alpha: 0,
        },
        TRIVERTEX {
            x: r.right,
            y: r.bottom,
            Red: c(BUBBLEGUM, 16),
            Green: c(BUBBLEGUM, 8),
            Blue: c(BUBBLEGUM, 0),
            Alpha: 0,
        },
    ];
    let mesh = GRADIENT_RECT {
        UpperLeft: 0,
        LowerRight: 1,
    };
    // SAFETY: the region and the vertices outlive the calls; the clip is reset after
    unsafe {
        let rgn = CreateRoundRectRgn(r.left, r.top, r.right + 1, r.bottom + 1, radius, radius);
        SelectClipRgn(hdc, Some(rgn));
        let _ = GradientFill(
            hdc,
            &vx,
            &mesh as *const _ as *const _,
            1,
            GRADIENT_FILL_RECT_H,
        );
        SelectClipRgn(hdc, None);
        let _ = DeleteObject(rgn.into());
    }
}

fn draw_text(hdc: HDC, font: HFONT, colour: u32, s: &str, r: &RECT, fmt: DRAW_TEXT_FORMAT) {
    let mut r = *r;
    // SAFETY: a DC and a font this card made; the buffer outlives the call
    unsafe {
        let old = SelectObject(hdc, font.into());
        SetTextColor(hdc, rgb(colour));
        let mut t = wide(s);
        DrawTextW(hdc, &mut t, &mut r, fmt | DT_NOPREFIX);
        SelectObject(hdc, old);
    }
}

/// The mark: the flame with its goggle lens (dom.ts `MARK`, a 34-unit view box), in `r`.
fn mark(hdc: HDC, r: &RECT) {
    let k = (r.right - r.left) as f32 / 34.0;
    let p = |x: f32, y: f32| POINT {
        x: r.left + (x * k).round() as i32,
        y: r.top + (y * k).round() as i32,
    };
    // M17 3 c2 5 8 8 8 15 a8 8 0 0 1 -16 0 c0 -4 2 -6 3 -8 1 3 2 4 3 4 0 -4 -1 -7 2 -11z
    let flame = [
        p(17.0, 3.0),
        p(19.0, 8.0),
        p(25.0, 11.0),
        p(25.0, 18.0),
        p(25.0, 22.4),
        p(21.4, 26.0),
        p(17.0, 26.0),
        p(12.6, 26.0),
        p(9.0, 22.4),
        p(9.0, 18.0),
        p(9.0, 14.0),
        p(11.0, 12.0),
        p(12.0, 10.0),
        p(13.0, 13.0),
        p(14.0, 14.0),
        p(15.0, 14.0),
        p(15.0, 10.0),
        p(14.0, 7.0),
        p(17.0, 3.0),
    ];
    // SAFETY: pens made and deleted here
    unsafe {
        let pink = CreatePen(PS_SOLID, (2.6 * k).round().max(1.0) as i32, rgb(BUBBLEGUM));
        let peach = CreatePen(PS_SOLID, (2.4 * k).round().max(1.0) as i32, rgb(PEACH));
        let old_b = SelectObject(hdc, GetStockObject(NULL_BRUSH));
        let old_p = SelectObject(hdc, pink.into());
        let _ = PolyBezier(hdc, &flame);
        SelectObject(hdc, peach.into());
        let (a, b) = (p(12.8, 16.1), p(21.2, 22.9));
        let _ = Ellipse(hdc, a.x, a.y, b.x, b.y);
        SelectObject(hdc, old_b);
        SelectObject(hdc, old_p);
        let _ = DeleteObject(pink.into());
        let _ = DeleteObject(peach.into());
    }
}

fn paint(hdc: HDC, c: &Card) {
    let l = &c.layout;
    let px = |v: f32| (v * c.s).round() as i32;
    let all = RECT {
        left: 0,
        top: 0,
        right: l.w,
        bottom: l.h,
    };
    // SAFETY: drawing on the card's own memory DC
    unsafe {
        let bg = CreateSolidBrush(rgb(PANEL));
        FillRect(hdc, &all, bg);
        let _ = DeleteObject(bg.into());
        SetBkMode(hdc, TRANSPARENT);
    }
    // The edge (DWM draws its own on Windows 11; this one is for Windows 10's square corners)
    round_rect(
        hdc,
        &RECT {
            right: l.w,
            bottom: l.h,
            ..all
        },
        0,
        None,
        Some((EDGE, 1)),
    );
    mark(hdc, &l.mark);
    let left = c.total.saturating_sub(c.start.elapsed());
    let secs = left.as_secs_f32().ceil() as u32;
    draw_text(
        hdc,
        c.fonts.small,
        TEXT_MUTED,
        c.text.brand,
        &l.header,
        DT_SINGLELINE | DT_VCENTER,
    );
    draw_text(
        hdc,
        c.fonts.small,
        TEXT_MUTED,
        &c.text.closes_in.replace("{secs}", &secs.to_string()),
        &l.header,
        DT_SINGLELINE | DT_VCENTER | DT_RIGHT,
    );
    draw_text(
        hdc,
        c.fonts.title,
        TEXT,
        c.text.title,
        &l.title,
        DT_SINGLELINE | DT_VCENTER,
    );
    draw_text(
        hdc,
        c.fonts.body,
        TEXT_SOFT,
        c.text.body,
        &l.body,
        DT_WORDBREAK,
    );
    // Buttons: Keep streaming plain, End stream primary; focus is a bubblegum ring
    let radius = px(20.0);
    let keep_edge = if c.hover == Some(0) { EDGE_HOVER } else { EDGE };
    round_rect(
        hdc,
        &l.keep,
        radius,
        Some(if c.hover == Some(0) { RAISED } else { PANEL }),
        Some((keep_edge, px(1.5))),
    );
    draw_text(
        hdc,
        c.fonts.button,
        TEXT,
        c.text.keep,
        &l.keep,
        DT_SINGLELINE | DT_VCENTER | DT_CENTER,
    );
    gradient(hdc, &l.end, radius);
    draw_text(
        hdc,
        c.fonts.button,
        CHARCOAL,
        c.text.end,
        &l.end,
        DT_SINGLELINE | DT_VCENTER | DT_CENTER,
    );
    let f = if c.focus == 0 { l.keep } else { l.end };
    let o = px(5.0);
    let ring = RECT {
        left: f.left - o,
        top: f.top - o,
        right: f.right + o,
        bottom: f.bottom + o,
    };
    round_rect(hdc, &ring, radius + 2 * o, None, Some((BUBBLEGUM, px(3.0))));
    // "Or press [Ctrl] [Alt] [Shift] [Home] again", the keys as key caps
    let mut x = l.again.left;
    let from = |x: i32| RECT { left: x, ..l.again };
    let before = text_size_any(hdc, c.fonts.small, c.text.again_before);
    draw_text(
        hdc,
        c.fonts.small,
        TEXT_MUTED,
        c.text.again_before,
        &from(x),
        DT_SINGLELINE | DT_VCENTER,
    );
    x += before + px(10.0);
    for k in c.text.keys {
        let kw = text_size_any(hdc, c.fonts.small_bold, k) + px(16.0);
        let cap = RECT {
            left: x,
            top: l.again.top + px(2.0),
            right: x + kw,
            bottom: l.again.bottom - px(2.0),
        };
        round_rect(
            hdc,
            &cap,
            px(12.0),
            Some(RAISED),
            Some((EDGE_HOVER, px(1.5))),
        );
        draw_text(
            hdc,
            c.fonts.small_bold,
            TEXT,
            k,
            &cap,
            DT_SINGLELINE | DT_VCENTER | DT_CENTER,
        );
        x += kw + px(8.0);
    }
    draw_text(
        hdc,
        c.fonts.small,
        TEXT_MUTED,
        c.text.again_after,
        &from(x),
        DT_SINGLELINE | DT_VCENTER,
    );
    // How long is left
    round_rect(hdc, &l.bar, l.bar.bottom - l.bar.top, Some(SINK), None);
    let frac = left.as_secs_f32() / c.total.as_secs_f32().max(0.001);
    let done = RECT {
        right: l.bar.left + ((l.bar.right - l.bar.left) as f32 * frac).round() as i32,
        ..l.bar
    };
    if done.right > done.left {
        round_rect(hdc, &done, l.bar.bottom - l.bar.top, Some(PEACH), None);
    }
}

fn text_size_any(hdc: HDC, font: HFONT, s: &str) -> i32 {
    text_size(hdc, font, s).cx
}

fn hit(l: &Layout, lparam: LPARAM) -> Option<usize> {
    let x = (lparam.0 & 0xFFFF) as i16 as i32;
    let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
    let inside = |r: &RECT| x >= r.left && x < r.right && y >= r.top && y < r.bottom;
    if inside(&l.keep) {
        Some(0)
    } else if inside(&l.end) {
        Some(1)
    } else {
        None
    }
}

/// Close with this answer (the window goes, the message loop ends).
fn finish(hwnd: HWND, answer: Answer) {
    CARD.with(|c| {
        if let Some(c) = c.borrow_mut().as_mut() {
            c.answer = answer;
        }
    });
    // SAFETY: our own window, on its own thread
    unsafe {
        let _ = DestroyWindow(hwnd);
    }
}

extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    // SAFETY: called by Windows on the card's thread with this window's messages
    unsafe {
        match msg {
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let hdc = BeginPaint(hwnd, &mut ps);
                CARD.with(|c| {
                    if let Some(c) = c.borrow().as_ref() {
                        let (w, h) = (c.layout.w, c.layout.h);
                        let mem = CreateCompatibleDC(Some(hdc));
                        let bmp = CreateCompatibleBitmap(hdc, w, h);
                        let old = SelectObject(mem, bmp.into());
                        paint(mem, c);
                        let _ = BitBlt(hdc, 0, 0, w, h, Some(mem), 0, 0, SRCCOPY);
                        SelectObject(mem, old);
                        let _ = DeleteObject(bmp.into());
                        let _ = DeleteDC(mem);
                    }
                });
                let _ = EndPaint(hwnd, &ps);
                LRESULT(0)
            }
            WM_ERASEBKGND => LRESULT(1),
            WM_TIMER => {
                let over = CARD.with(|c| {
                    c.borrow()
                        .as_ref()
                        .is_none_or(|c| c.start.elapsed() >= c.total)
                });
                if over {
                    finish(hwnd, Answer::Keep);
                } else {
                    let _ = InvalidateRect(Some(hwnd), None, false);
                }
                LRESULT(0)
            }
            WM_KEYDOWN => {
                let key = wparam.0 as u16;
                if key == VK_ESCAPE.0 {
                    finish(hwnd, Answer::Keep);
                } else if key == VK_RETURN.0 || key == VK_SPACE.0 {
                    let focus = CARD.with(|c| c.borrow().as_ref().map_or(0, |c| c.focus));
                    finish(
                        hwnd,
                        if focus == 1 {
                            Answer::End
                        } else {
                            Answer::Keep
                        },
                    );
                } else if key == VK_TAB.0 || key == VK_LEFT.0 || key == VK_RIGHT.0 {
                    CARD.with(|c| {
                        if let Some(c) = c.borrow_mut().as_mut() {
                            c.focus = 1 - c.focus;
                        }
                    });
                    let _ = InvalidateRect(Some(hwnd), None, false);
                }
                LRESULT(0)
            }
            WM_MOUSEMOVE => {
                let changed = CARD.with(|c| {
                    let mut b = c.borrow_mut();
                    let Some(c) = b.as_mut() else { return false };
                    let h = hit(&c.layout, lparam);
                    let changed = h != c.hover;
                    c.hover = h;
                    changed
                });
                if changed {
                    let _ = InvalidateRect(Some(hwnd), None, false);
                }
                LRESULT(0)
            }
            WM_LBUTTONUP => {
                match CARD.with(|c| c.borrow().as_ref().and_then(|c| hit(&c.layout, lparam))) {
                    Some(0) => finish(hwnd, Answer::Keep),
                    Some(_) => finish(hwnd, Answer::End),
                    None => {}
                }
                LRESULT(0)
            }
            // The second press of the hotkey ([`close`]): it ends the stream itself
            WM_CLOSE => {
                finish(hwnd, Answer::Keep);
                LRESULT(0)
            }
            WM_DESTROY => {
                let _ = KillTimer(Some(hwnd), TIMER_ID);
                PostQuitMessage(0);
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }
}

/// Show the card in the top-right corner of `monitor` (physical pixels) for `total`, and
/// wait for the answer. Runs its own message loop: call it on a thread of its own.
pub fn show(text: Text, monitor: RECT, total: Duration) -> Answer {
    let mon_h = (monitor.bottom - monitor.top).max(1) as f32;
    let s = (mon_h / 1080.0).clamp(0.6, 4.0);
    let class: Vec<u16> = CLASS.encode_utf16().chain([0]).collect();
    // SAFETY: plain Win32 window creation on this thread; every string outlives its call
    unsafe {
        let instance = GetModuleHandleW(None).map(|m| m.into()).unwrap_or_default();
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_DROPSHADOW,
            lpfnWndProc: Some(wndproc),
            hInstance: instance,
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            lpszClassName: PCWSTR(class.as_ptr()),
            ..Default::default()
        };
        // A second card reuses the class (registering again fails, harmlessly)
        RegisterClassExW(&wc);
        let fonts = Fonts::new(s);
        let screen = GetDC(None);
        let l = layout(screen, &text, &fonts, s);
        ReleaseDC(None, screen);
        let x = monitor.right - (96.0 * s).round() as i32 - l.w;
        let y = monitor.top + (56.0 * s).round() as i32;
        let title: Vec<u16> = text.title.encode_utf16().chain([0]).collect();
        let (w, h) = (l.w, l.h);
        CARD.with(|c| {
            *c.borrow_mut() = Some(Card {
                text,
                s,
                fonts,
                layout: l,
                start: Instant::now(),
                total,
                focus: 0,
                hover: None,
                answer: Answer::Keep,
            })
        });
        let hwnd = match CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            PCWSTR(class.as_ptr()),
            PCWSTR(title.as_ptr()),
            WS_POPUP,
            x,
            y,
            w,
            h,
            None,
            None,
            Some(instance),
            None,
        ) {
            Ok(h) => h,
            Err(e) => {
                crate::hlog!("pyrovision: the stop card couldn't open: {e}");
                if let Some(c) = CARD.with(|c| c.borrow_mut().take()) {
                    c.fonts.delete();
                }
                return Answer::Keep;
            }
        };
        // Windows 11: rounded corners and an edge in the panel's colour
        let corner = DWMWCP_ROUND;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            &corner as *const _ as *const _,
            std::mem::size_of_val(&corner) as u32,
        );
        let edge = rgb(EDGE);
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_BORDER_COLOR,
            &edge as *const _ as *const _,
            std::mem::size_of_val(&edge) as u32,
        );
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
        let _ = SetFocus(Some(hwnd));
        SetTimer(Some(hwnd), TIMER_ID, 100, None);
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    CARD.with(|c| c.borrow_mut().take())
        .map(|c| {
            c.fonts.delete();
            c.answer
        })
        .unwrap_or(Answer::Keep)
}

/// Close an open card as Keep streaming (the hotkey's second press ends the stream itself).
pub fn close() {
    let class: Vec<u16> = CLASS.encode_utf16().chain([0]).collect();
    // SAFETY: the class name outlives the call
    unsafe {
        if let Ok(h) = FindWindowW(PCWSTR(class.as_ptr()), PCWSTR::null()) {
            let _ = PostMessageW(Some(h), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
    }
}
