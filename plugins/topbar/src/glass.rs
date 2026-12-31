// RustShell: modified from WinRust (https://github.com/Lemxy/WinRust). Changes: see CHANGES.md. Copyright (c) 2026 lijinjie2022 for these changes.
//! The bars' glass: a frame is composed with its own alpha so that the background can be see-through while everything
//! drawn on it — icons, labels, pills, the running dots — stays at full strength. The drawing code is untouched: it paints
//! the background first, `mark()` keeps a copy of that, the rest goes on top, and `submit()` gives the pixels their alpha by
//! comparing the finished frame with the bare background (a pixel the drawing never touched keeps the background, and only
//! that is transparent).
use super::*;

/// How far apart a pixel has to be from the background to count as content (0-255, per channel). Below it the alpha ramps
/// up, which keeps the anti-aliased edge of a glyph or a rounded pill smooth instead of a hard step.
const EDGE: i32 = 32;

pub(crate) struct Frame {
    w: i32,
    h: i32,
    pub(crate) dc: HDC, // the sheet to paint the frame on; alpha comes from `submit`
    bmp: HBITMAP,
    at: *mut u32,
    bare: HDC, // the same size, holding the background only: what the finished frame is compared against
    bare_bmp: HBITMAP,
    bare_at: *mut u32,
    // letters: what each pixel looked like before a glyph was drawn on it (and whether one was). A glyph is not content in
    // its own right — it rides on whatever it sits on, so on the plate it fades with the plate and on a hover tile it stays
    // solid, and its anti-aliased edge never shows up as a pale rim around dark strokes.
    ink: Vec<u32>,
    has_ink: Vec<u8>,
}

impl Drop for Frame {
    fn drop(&mut self) {
        unsafe {
            for dc in [self.dc, self.bare] {
                DeleteDC(dc);
            }
            for bmp in [self.bmp, self.bare_bmp] {
                DeleteObject(bmp as HGDIOBJ);
            }
        }
    }
}

thread_local! {
    // one per size: the primary bar and the ones on the other monitors are painted on the same thread and differ in width
    static FRAMES: RefCell<Vec<Box<Frame>>> = const { RefCell::new(Vec::new()) };
    // the frame being painted right now: `text` asks for it so a letter can be told apart from an icon
    static CUR: Cell<*mut Frame> = const { Cell::new(null_mut()) };
}

/// The frame the bar is painting into at this moment, or null outside a paint.
pub(crate) fn current() -> *mut Frame {
    CUR.get()
}

/// A letter's box and the pixels that were under it before it was drawn.
pub(crate) struct Glyphs {
    x0: i32,
    y0: i32,
    x1: i32,
    y1: i32,
    px: Vec<u32>,
}

/// Remembers what is under a string before it is drawn. Only for the sheet being composed: text drawn into any other DC the
/// bar keeps (a cached layer, a menu window) is left alone. Null when there is nothing to watch.
pub(crate) unsafe fn glyphs_begin(f: &Frame, dc: HDC, w: &[u16], r: &RECT, flags: u32) -> Option<Glyphs> {
    if f.dc != dc || w.len() <= 1 {
        return None;
    }
    // A lone private-use character is an icon drawn as a font glyph — the search glass, a speaker, a battery: it stands on the
    // plate like any other icon. Only words ride on it.
    if w.len() == 2 && (0xE000..=0xF8FF).contains(&(w[0] as u32)) {
        return None;
    }
    let mut sz: SIZE = zeroed();
    let n = (w.len() - 1) as i32;
    let (tw, th) = if GetTextExtentPoint32W(dc, w.as_ptr(), n, &mut sz) != 0 && sz.cx > 0 && sz.cy > 0 {
        (sz.cx, sz.cy)
    } else {
        (r.right - r.left, r.bottom - r.top)
    };
    let x = if flags & DT_CENTER != 0 {
        r.left + (r.right - r.left - tw) / 2
    } else if flags & DT_RIGHT != 0 {
        r.right - tw
    } else {
        r.left
    };
    let y = r.top + (r.bottom - r.top - th) / 2; // DT_VCENTER
    let (x0, y0) = ((x - 2).max(0), (y - 2).max(0));
    let (x1, y1) = ((x + tw + 3).min(f.w), (y + th + 3).min(f.h));
    if x1 <= x0 || y1 <= y0 {
        return None;
    }
    let mut px = Vec::with_capacity(((x1 - x0) * (y1 - y0)) as usize);
    for yy in y0..y1 {
        for xx in x0..x1 {
            px.push(*f.at.add((yy * f.w + xx) as usize));
        }
    }
    Some(Glyphs { x0, y0, x1, y1, px })
}

/// Notes which pixels the string actually changed, and what was under each of them.
pub(crate) unsafe fn glyphs_end(f: &mut Frame, g: Glyphs) {
    let mut i = 0;
    for yy in g.y0..g.y1 {
        for xx in g.x0..g.x1 {
            let p = (yy * f.w + xx) as usize;
            if *f.at.add(p) != g.px[i] {
                *f.ink.get_unchecked_mut(p) = g.px[i];
                *f.has_ink.get_unchecked_mut(p) = 1;
            }
            i += 1;
        }
    }
}

/// A 32-bit top-down DIB section, the DC it is selected into, and the raw pixels: the format UpdateLayeredWindow reads.
unsafe fn sheet(w: i32, h: i32) -> Option<(HDC, HBITMAP, *mut u32)> {
    let mut bi: BITMAPINFO = zeroed();
    bi.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
    bi.bmiHeader.biWidth = w;
    bi.bmiHeader.biHeight = -h; // top-down: row 0 is the top of the bar
    bi.bmiHeader.biPlanes = 1;
    bi.bmiHeader.biBitCount = 32;
    bi.bmiHeader.biCompression = BI_RGB;
    let mut bits: *mut std::ffi::c_void = null_mut();
    let bmp = CreateDIBSection(null_mut(), &bi, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
    if bmp.is_null() || bits.is_null() {
        return None;
    }
    let dc = CreateCompatibleDC(null_mut());
    if dc.is_null() {
        DeleteObject(bmp as HGDIOBJ);
        return None;
    }
    SelectObject(dc, bmp as HGDIOBJ);
    Some((dc, bmp, bits as *mut u32))
}

/// The sheets for a bar this size, cleared. Null when GDI would not give them: the bar is then painted the old way, opaque,
/// straight to the window.
pub(crate) unsafe fn frame(w: i32, h: i32) -> *mut Frame {
    let (w, h) = (w.max(1), h.max(1));
    FRAMES.with(|list| {
        let mut hold = list.borrow_mut();
        if let Some(i) = hold.iter().position(|f| f.w == w && f.h == h) {
            let f = &mut *hold[i];
            std::ptr::write_bytes(f.at, 0, (w * h) as usize);
            f.has_ink.fill(0);
            CUR.set(f as *mut Frame);
            return f as *mut Frame;
        }
        let (fg, bare) = match (sheet(w, h), sheet(w, h)) {
            (Some(a), Some(b)) => (a, b),
            (a, b) => {
                let mut made = Vec::new();
                made.extend(a);
                made.extend(b);
                for (dc, bmp, _) in made {
                    DeleteDC(dc);
                    DeleteObject(bmp as HGDIOBJ);
                }
                return null_mut();
            }
        };
        if hold.len() >= 4 {
            hold.remove(0); // the layouts that are gone (a monitor unplugged)
        }
        let n = (w * h) as usize;
        hold.push(Box::new(Frame {
            w,
            h,
            dc: fg.0,
            bmp: fg.1,
            at: fg.2,
            bare: bare.0,
            bare_bmp: bare.1,
            bare_at: bare.2,
            ink: vec![0; n],
            has_ink: vec![0; n],
        }));
        let i = hold.len() - 1;
        let f = &mut *hold[i];
        std::ptr::write_bytes(f.at, 0, (w * h) as usize);
        CUR.set(f as *mut Frame);
        f as *mut Frame
    })
}

/// Keeps the background that is on the sheet now: everything drawn after this counts as content and stays opaque.
pub(crate) unsafe fn mark(f: &Frame) {
    BitBlt(f.bare, 0, 0, f.w, f.h, f.dc, 0, 0, SRCCOPY);
}

/// How strong a pixel ends up: the plate at the strength Settings asks for (顶栏不透明度), anything the drawing put on top of
/// it at full strength, with `EDGE` as a soft ramp so an anti-aliased edge stays smooth instead of stepping.
fn weight(glass: u32, c: u32, b: u32) -> u32 {
    let mut d = 0i32;
    for sh in [16u32, 8, 0] {
        d = d.max((((c >> sh) & 0xff) as i32 - ((b >> sh) & 0xff) as i32).abs());
    }
    glass + (255 - glass) * (d.min(EDGE) as u32) / EDGE as u32
}

// The 炫彩 underlay itself (the rainbow's colour at a point of a plate) lives in the shared style module: the desktop's boxes
// lay the very same rainbow under their title bars, and one copy of the colour stops keeps the two from drifting apart.
use i18n::style::{aurora_at, aurora_mix};

/// Gives the frame its alpha and hands it to the window manager in one call: the background at the strength Settings asks for
/// (顶栏不透明度), every pixel drawn over it at full strength, and letters at the strength of whatever they sit on. With the
/// slider at 100 % the frame is opaque, as it always was. With a 炫彩 look on, the plate itself carries a rainbow underlay that
/// the frosted glass behind it turns into a soft glow; the alpha is untouched, so the bar stays see-through.
/// How much of the plate a pixel in one of the lozenge's semicircular ends keeps: 1 in the middle of the cap, fading to 0 at
/// its rim, so the curve stays smooth instead of stepping (a bar's shape is its alpha).
fn cap_cover(x: i32, y: i32, w: i32, h: i32) -> f32 {
    let r = h as f32 / 2.0;
    let cx = if (x as f32) < r { r } else { w as f32 - r };
    let dx = x as f32 + 0.5 - cx;
    let dy = y as f32 + 0.5 - r;
    (r - (dx * dx + dy * dy).sqrt() + 0.5).clamp(0.0, 1.0)
}

pub(crate) unsafe fn submit(hwnd: HWND, f: &Frame) {
    CUR.set(null_mut());
    let glass = (255 * i18n::style::bar_opacity() as u32 / 100).min(255);
    // the 炫彩 underlay belongs to the macOS shape with a dark palette: any other look carries it off, whatever the switch says
    let under = if i18n::style::dark_macos() { i18n::style::aurora() } else { 0 };
    let dark = i18n::style::palette_dark();
    // the macOS bar is a lozenge: both of its ends are semicircles of half the bar's height, and the plate keeps nothing outside
    // them — the layered window is shaped by its own alpha, so the ends come out round and antialiased without the window being
    // moved, resized or given a region. Side bars and the other looks keep the plain rectangle they always had.
    let caps = style().mac_like() && f.w > f.h;
    let cap = if caps { f.h as f32 / 2.0 } else { 0.0 };
    let n = (f.w * f.h) as usize;
    let mut out = Vec::with_capacity(n); // the frame is written back once it is composed: the diff reads the same pixels
    for i in 0..n {
        let mut c = *f.at.add(i);
        let b = *f.bare_at.add(i);
        let ink = *f.has_ink.get_unchecked(i) != 0;
        let mut a = if ink { weight(glass, *f.ink.get_unchecked(i), b) } else { weight(glass, c, b) };
        let (x, y) = ((i as i32) % f.w, (i as i32) / f.w);
        // only the plate takes the underlay: a pixel the drawing left as background is the plate, at exactly the asked alpha
        if under > 0 && !ink && a == glass {
            c = aurora_mix(c, aurora_at(x, y, f.w, f.h), under, dark);
        }
        if caps && ((x as f32) < cap || (x as f32) >= f.w as f32 - cap) {
            let k = cap_cover(x, y, f.w, f.h);
            if k <= 0.0 {
                out.push(0); // past the cap: no plate here at all
                continue;
            }
            a = (a as f32 * k) as u32;
        }
        let p = |sh: u32| (((c >> sh) & 0xff) * a / 255) << sh;
        out.push((a << 24) | p(16) | p(8) | p(0));
    }
    std::ptr::copy_nonoverlapping(out.as_ptr(), f.at, n);
    let mut wr: RECT = zeroed();
    GetWindowRect(hwnd, &mut wr);
    let screen = GetDC(null_mut());
    let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA as u8 };
    let at = POINT { x: wr.left, y: wr.top };
    let size = SIZE { cx: f.w, cy: f.h };
    let src = POINT { x: 0, y: 0 };
    UpdateLayeredWindow(hwnd, screen, &at, &size, f.dc, &src, 0, &blend, ULW_ALPHA);
    ReleaseDC(null_mut(), screen);
    crate::blur::follow(hwnd); // the pane that blurs what is behind this frame, kept under it
}
