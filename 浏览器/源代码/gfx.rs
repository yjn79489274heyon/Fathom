//! Self-drawn graphics backend for the Fathom browser.
//!
//! This module owns the whole rendering stack: a raw RGBA framebuffer, a
//! software rasteriser for rectangles, rounded corners and lines, a
//! CoreGraphics bitmap context used only to host CoreText glyph drawing, the
//! PPM frame writer used by tests, and a minimal Cocoa window that displays
//! the buffer. There is no HTML, CSS, JavaScript or WebView anywhere.
//!
//! Only system frameworks are used (AppKit, Foundation, CoreGraphics,
//! CoreText); the crate stays dependency-free.

#![allow(non_snake_case, non_upper_case_globals, dead_code)]

use std::ffi::{c_char, c_void, CStr, CString};

type Id = *mut c_void;
type Sel = *mut c_void;

#[repr(C)]
#[derive(Clone, Copy)]
struct CGPoint {
    x: f64,
    y: f64,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct CGSize {
    width: f64,
    height: f64,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct CGRect {
    origin: CGPoint,
    size: CGSize,
}

impl CGRect {
    fn new(x: f64, y: f64, w: f64, h: f64) -> Self {
        Self {
            origin: CGPoint { x, y },
            size: CGSize { width: w, height: h },
        }
    }
}

#[link(name = "AppKit", kind = "framework")]
extern "C" {}
#[link(name = "Foundation", kind = "framework")]
extern "C" {}
#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {}
#[link(name = "CoreText", kind = "framework")]
extern "C" {}

extern "C" {
    fn objc_getClass(name: *const c_char) -> Id;
    fn sel_registerName(name: *const c_char) -> Sel;
    fn objc_msgSend();

    fn CFStringCreateWithBytes(
        alloc: *const c_void,
        bytes: *const u8,
        len: isize,
        enc: u32,
        external: bool,
    ) -> *const c_void;
    fn CFDictionaryCreate(
        alloc: *const c_void,
        keys: *const *const c_void,
        values: *const *const c_void,
        n: isize,
        kcb: *const c_void,
        vcb: *const c_void,
    ) -> *const c_void;
    fn CFAttributedStringCreate(
        alloc: *const c_void,
        s: *const c_void,
        attrs: *const c_void,
    ) -> *const c_void;
    fn CFRelease(cf: *const c_void);

    fn CTFontCreateWithName(name: *const c_void, size: f64, matrix: *const c_void) -> *const c_void;
    fn CTFontGetAscent(font: *const c_void) -> f64;
    fn CTLineCreateWithAttributedString(s: *const c_void) -> *const c_void;
    fn CTLineDraw(line: *const c_void, ctx: *mut c_void);
    fn CTLineGetTypographicBounds(line: *const c_void, a: *mut f64, d: *mut f64, l: *mut f64)
        -> f64;

    fn CGColorSpaceCreateDeviceRGB() -> *mut c_void;
    fn CGBitmapContextCreate(
        data: *mut c_void,
        w: usize,
        h: usize,
        bpc: usize,
        bpr: usize,
        space: *mut c_void,
        info: u32,
    ) -> *mut c_void;
    fn CGContextSetTextPosition(ctx: *mut c_void, x: f64, y: f64);
    fn CGContextSaveGState(ctx: *mut c_void);
    fn CGContextRestoreGState(ctx: *mut c_void);
    fn CGContextClipToRect(ctx: *mut c_void, r: CGRect);
    fn CGImageCreate(
        w: usize,
        h: usize,
        bpc: usize,
        bpp: usize,
        bpr: usize,
        space: *mut c_void,
        info: u32,
        provider: *mut c_void,
        decode: *const f64,
        intent: u32,
        props: *const c_void,
    ) -> *mut c_void;
    fn CGDataProviderCreateWithData(
        info: *mut c_void,
        data: *const c_void,
        size: usize,
        release: *const c_void,
    ) -> *mut c_void;
    fn CGColorCreateGenericRGB(r: f64, g: f64, b: f64, a: f64) -> *mut c_void;

    static kCTFontAttributeName: *const c_void;
    static kCTForegroundColorAttributeName: *const c_void;
    static kCFTypeDictionaryKeyCallBacks: c_void;
    static kCFTypeDictionaryValueCallBacks: c_void;
    static kCFRunLoopDefaultMode: *const c_void;
}

unsafe fn cls(name: &str) -> Id {
    let c = CString::new(name).unwrap();
    objc_getClass(c.as_ptr())
}

unsafe fn sel(name: &str) -> Sel {
    let c = CString::new(name).unwrap();
    sel_registerName(c.as_ptr())
}

unsafe fn nsstring(s: &str) -> Id {
    let c = CString::new(s).unwrap();
    let alloc: extern "C" fn(Id, Sel) -> Id = std::mem::transmute(objc_msgSend as *const ());
    let init: extern "C" fn(Id, Sel, *const c_char) -> Id = std::mem::transmute(objc_msgSend as *const ());
    let object = alloc(cls("NSString"), sel("alloc"));
    init(object, sel("initWithUTF8String:"), c.as_ptr())
}

macro_rules! m0 {
    ($o:expr, $s:literal) => {{
        let f: unsafe extern "C" fn(Id, Sel) -> Id = std::mem::transmute(objc_msgSend as *const ());
        f($o, sel($s))
    }};
}
macro_rules! boolcall {
    ($o:expr, $s:literal, $a:expr) => {{
        let f: unsafe extern "C" fn(Id, Sel, bool) = std::mem::transmute(objc_msgSend as *const ());
        f($o, sel($s), $a)
    }};
}
macro_rules! voidid {
    ($o:expr, $s:literal, $a:expr) => {{
        let f: unsafe extern "C" fn(Id, Sel, Id) = std::mem::transmute(objc_msgSend as *const ());
        f($o, sel($s), $a)
    }};
}
macro_rules! voidnil {
    ($o:expr, $s:literal) => {{
        let f: unsafe extern "C" fn(Id, Sel, Id) = std::mem::transmute(objc_msgSend as *const ());
        f($o, sel($s), std::ptr::null_mut())
    }};
}
macro_rules! idcall {
    ($o:expr, $s:literal) => {{
        let f: unsafe extern "C" fn(Id, Sel) -> Id = std::mem::transmute(objc_msgSend as *const ());
        f($o, sel($s))
    }};
}
macro_rules! u64call {
    ($o:expr, $s:literal) => {{
        let f: unsafe extern "C" fn(Id, Sel) -> u64 = std::mem::transmute(objc_msgSend as *const ());
        f($o, sel($s))
    }};
}
macro_rules! bool0 {
    ($o:expr, $s:literal) => {{
        let f: unsafe extern "C" fn(Id, Sel) -> bool =
            std::mem::transmute(objc_msgSend as *const ());
        f($o, sel($s))
    }};
}

fn cfstring(s: &str) -> *const c_void {
    unsafe { CFStringCreateWithBytes(std::ptr::null(), s.as_ptr(), s.len() as isize, 0x0800_0100, false) }
}

/// Physical keyboard input forwarded to the browser loop.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Char(char),
    Enter,
    Backspace,
    Escape,
    Quit,
    Tab,
    /// Reload the interface document from disk (Ctrl-R).
    Reload,
}

/// A software RGBA canvas. Every pixel is written by this crate.
pub struct Canvas {
    pub w: usize,
    pub h: usize,
    buf: Vec<u8>,
    ctx: *mut c_void,
    space: *mut c_void,
    /// Current clip rectangle in device pixels: (x0, y0, x1, y1).
    clip: (usize, usize, usize, usize),
    depth: usize,
}

impl Canvas {
    pub fn new(w: usize, h: usize) -> Self {
        unsafe {
            let space = CGColorSpaceCreateDeviceRGB();
            let mut buf = vec![0u8; w * h * 4];
            let info = 1u32 | (4u32 << 12);
            let ctx = CGBitmapContextCreate(
                buf.as_mut_ptr() as *mut c_void,
                w,
                h,
                8,
                w * 4,
                space,
                info,
            );
            Canvas {
                w,
                h,
                buf,
                ctx,
                space,
                clip: (0, 0, w, h),
                depth: 0,
            }
        }
    }

    /// Restrict all further drawing to `(x, y, w, h)` until `pop_clip`.
    pub fn push_clip(&mut self, x: f64, y: f64, w: f64, h: f64) {
        self.depth += 1;
        let x0 = x.floor().max(0.0) as usize;
        let y0 = y.floor().max(0.0) as usize;
        let x1 = ((x + w).ceil().max(0.0) as usize).min(self.w);
        let y1 = ((y + h).ceil().max(0.0) as usize).min(self.h);
        self.clip = (x0, y0, x1.max(x0), y1.max(y0));
        unsafe {
            CGContextSaveGState(self.ctx);
            let rect = CGRect::new(x0 as f64, self.h as f64 - y1 as f64, (x1 - x0) as f64, (y1 - y0) as f64);
            CGContextClipToRect(self.ctx, rect);
        }
    }

    pub fn pop_clip(&mut self) {
        if self.depth == 0 {
            return;
        }
        self.depth -= 1;
        self.clip = (0, 0, self.w, self.h);
        unsafe {
            CGContextRestoreGState(self.ctx);
        }
    }

    /// Write one pixel into the RGBA buffer with source-over alpha blending.
    fn blend(&mut self, px: usize, py: usize, colour: (f64, f64, f64), alpha: f64) {
        let (cx0, cy0, cx1, cy1) = self.clip;
        if px >= self.w || py >= self.h || alpha <= 0.0 || px < cx0 || py < cy0 || px >= cx1 || py >= cy1 {
            return;
        }
        let idx = (py * self.w + px) * 4;
        let a = alpha.min(1.0);
        if a >= 0.999 {
            self.buf[idx] = (colour.0.clamp(0.0, 1.0) * 255.0).round() as u8;
            self.buf[idx + 1] = (colour.1.clamp(0.0, 1.0) * 255.0).round() as u8;
            self.buf[idx + 2] = (colour.2.clamp(0.0, 1.0) * 255.0).round() as u8;
            self.buf[idx + 3] = 255;
            return;
        }
        let channels = [colour.0, colour.1, colour.2];
        for (offset, channel) in channels.iter().enumerate() {
            let old = self.buf[idx + offset] as f64;
            let new = old * (1.0 - a) + channel.clamp(0.0, 1.0) * 255.0 * a;
            self.buf[idx + offset] = new.round().clamp(0.0, 255.0) as u8;
        }
        self.buf[idx + 3] = 255;
    }

    fn put(&mut self, px: usize, py: usize, colour: (f64, f64, f64)) {
        self.blend(px, py, colour, 1.0);
    }

    /// Rasterise an axis-aligned rectangle directly into the framebuffer.
    pub fn fill(&mut self, x: f64, y: f64, w: f64, h: f64, c: (f64, f64, f64)) {
        let x0 = x.floor().max(0.0) as usize;
        let y0 = y.floor().max(0.0) as usize;
        let x1 = ((x + w).ceil().max(0.0) as usize).min(self.w);
        let y1 = ((y + h).ceil().max(0.0) as usize).min(self.h);
        for py in y0..y1 {
            for px in x0..x1 {
                self.put(px, py, c);
            }
        }
    }

    /// One-pixel rectangle outline, drawn with four software lines.
    pub fn stroke(&mut self, x: f64, y: f64, w: f64, h: f64, c: (f64, f64, f64)) {
        self.line(x, y, x + w - 1.0, y, c);
        self.line(x, y + h - 1.0, x + w - 1.0, y + h - 1.0, c);
        self.line(x, y, x, y + h - 1.0, c);
        self.line(x + w - 1.0, y, x + w - 1.0, y + h - 1.0, c);
    }

    /// Bresenham line with one-pixel width.
    pub fn line(&mut self, xa: f64, ya: f64, xb: f64, yb: f64, c: (f64, f64, f64)) {
        let mut x0 = xa.round() as isize;
        let mut y0 = ya.round() as isize;
        let x1 = xb.round() as isize;
        let y1 = yb.round() as isize;
        let dx = (x1 - x0).abs();
        let sx = if x0 < x1 { 1 } else { -1 };
        let dy = -(y1 - y0).abs();
        let sy = if y0 < y1 { 1 } else { -1 };
        let mut error = dx + dy;
        loop {
            if x0 >= 0 && y0 >= 0 {
                self.put(x0 as usize, y0 as usize, c);
            }
            if x0 == x1 && y0 == y1 {
                break;
            }
            let doubled = 2 * error;
            if doubled >= dy {
                error += dy;
                x0 += sx;
            }
            if doubled <= dx {
                error += dx;
                y0 += sy;
            }
        }
    }

    /// Rounded rectangle with 4x4 supersampled edges, filled and/or stroked
    /// entirely by this module.  No CoreGraphics path is involved.
    pub fn rounded(
        &mut self,
        x: f64,
        y: f64,
        w: f64,
        h: f64,
        r: f64,
        fill: Option<(f64, f64, f64)>,
        stroke: Option<(f64, f64, f64)>,
    ) {
        if w <= 0.0 || h <= 0.0 {
            return;
        }
        let radius = r.min(w / 2.0).min(h / 2.0).max(0.0);
        let x0 = x.floor().max(0.0) as usize;
        let y0 = y.floor().max(0.0) as usize;
        let x1 = ((x + w).ceil().max(0.0) as usize).min(self.w);
        let y1 = ((y + h).ceil().max(0.0) as usize).min(self.h);
        let samples = 4.0;
        let step = 1.0 / samples;
        for py in y0..y1 {
            for px in x0..x1 {
                let mut outer = 0.0;
                let mut inner = 0.0;
                for sy in 0..4 {
                    for sx in 0..4 {
                        let fx = px as f64 + (sx as f64 + 0.5) * step;
                        let fy = py as f64 + (sy as f64 + 0.5) * step;
                        if inside_rounded(fx, fy, x, y, w, h, radius) {
                            outer += 1.0;
                        }
                        if w > 2.0
                            && h > 2.0
                            && inside_rounded(
                                fx,
                                fy,
                                x + 1.0,
                                y + 1.0,
                                w - 2.0,
                                h - 2.0,
                                (radius - 1.0).max(0.0),
                            )
                        {
                            inner += 1.0;
                        }
                    }
                }
                let outer = outer / 16.0;
                let inner = inner / 16.0;
                if let Some(colour) = fill {
                    self.blend(px, py, colour, outer);
                }
                if let Some(colour) = stroke {
                    self.blend(px, py, colour, (outer - inner).max(0.0));
                }
            }
        }
    }

    pub fn text(&mut self, x: f64, y: f64, size: f64, c: (f64, f64, f64), s: &str) {
        self.text_font(x, y, size, c, s, "Menlo");
    }

    pub fn text_bold(&mut self, x: f64, y: f64, size: f64, c: (f64, f64, f64), s: &str) {
        self.text_font(x, y, size, c, s, "Menlo-Bold");
    }

    fn text_font(&mut self, x: f64, y: f64, size: f64, c: (f64, f64, f64), s: &str, family: &str) {
        if s.is_empty() {
            return;
        }
        let shaped;
        let s = if starts_rtl(s) {
            shaped = format!("\u{200F}{s}");
            shaped.as_str()
        } else {
            s
        };
        unsafe {
            let font = CTFontCreateWithName(cfstring(family), size, std::ptr::null());
            let color = CGColorCreateGenericRGB(c.0, c.1, c.2, 1.0);
            let keys = [kCTFontAttributeName, kCTForegroundColorAttributeName];
            let vals = [font as *const c_void, color as *const c_void];
            let dict = CFDictionaryCreate(
                std::ptr::null(),
                keys.as_ptr(),
                vals.as_ptr(),
                2,
                &kCFTypeDictionaryKeyCallBacks as *const c_void,
                &kCFTypeDictionaryValueCallBacks as *const c_void,
            );
            let cs = cfstring(s);
            let astr = CFAttributedStringCreate(std::ptr::null(), cs, dict);
            let line = CTLineCreateWithAttributedString(astr);
            let ascent = CTFontGetAscent(font);
            CGContextSetTextPosition(self.ctx, x, self.h as f64 - (y + ascent));
            CTLineDraw(line, self.ctx);
            CFRelease(line);
            CFRelease(astr);
            CFRelease(cs);
            CFRelease(dict);
            CFRelease(color);
            CFRelease(font as *const c_void);
        }
    }

    pub fn text_width(&self, size: f64, s: &str) -> f64 {
        if s.is_empty() {
            return 0.0;
        }
        unsafe {
            let font = CTFontCreateWithName(cfstring("Menlo"), size, std::ptr::null());
            let color = CGColorCreateGenericRGB(1.0, 1.0, 1.0, 1.0);
            let keys = [kCTFontAttributeName, kCTForegroundColorAttributeName];
            let vals = [font as *const c_void, color as *const c_void];
            let dict = CFDictionaryCreate(
                std::ptr::null(),
                keys.as_ptr(),
                vals.as_ptr(),
                2,
                &kCFTypeDictionaryKeyCallBacks as *const c_void,
                &kCFTypeDictionaryValueCallBacks as *const c_void,
            );
            let cs = cfstring(s);
            let astr = CFAttributedStringCreate(std::ptr::null(), cs, dict);
            let line = CTLineCreateWithAttributedString(astr);
            let width = CTLineGetTypographicBounds(line, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut());
            CFRelease(line);
            CFRelease(astr);
            CFRelease(cs);
            CFRelease(dict);
            CFRelease(color);
            CFRelease(font as *const c_void);
            width
        }
    }

    /// Draw text clipped to `max_width` by dropping whole characters.
    pub fn text_fit(&mut self, x: f64, y: f64, size: f64, c: (f64, f64, f64), s: &str, max_width: f64) {
        if max_width <= 0.0 {
            return;
        }
        let mut text = s;
        if self.text_width(size, text) > max_width {
            let mut cut = text.len();
            while cut > 0 {
                cut -= 1;
                while !text.is_char_boundary(cut) {
                    cut -= 1;
                }
                if self.text_width(size, &text[..cut]) <= max_width {
                    text = &text[..cut];
                    break;
                }
            }
        }
        self.text(x, y, size, c, text);
    }

    pub fn write_ppm(&self, path: &str) -> std::io::Result<()> {
        let mut out = format!("P6\n{} {}\n255\n", self.w, self.h).into_bytes();
        out.reserve(self.w * self.h * 3);
        for px in self.buf.chunks(4) {
            out.extend_from_slice(&px[0..3]);
        }
        std::fs::write(path, out)
    }

    fn nsimage(&self) -> Id {
        unsafe {
            let info = 1u32 | (4u32 << 12);
            let provider = CGDataProviderCreateWithData(
                std::ptr::null_mut(),
                self.buf.as_ptr() as *const c_void,
                self.buf.len(),
                std::ptr::null(),
            );
            let cg = CGImageCreate(
                self.w,
                self.h,
                8,
                32,
                self.w * 4,
                self.space,
                info,
                provider,
                std::ptr::null(),
                0,
                std::ptr::null(),
            );
            let img = m0!(cls("NSImage"), "alloc");
            let f: unsafe extern "C" fn(Id, Sel, *mut c_void, CGSize) -> Id =
                std::mem::transmute(objc_msgSend as *const ());
            let size = CGSize { width: self.w as f64, height: self.h as f64 };
            let image = f(img, sel("initWithCGImage:size:"), cg, size);
            let _ = provider;
            image
        }
    }
}

/// Point-in-rounded-rectangle test used by the software rasteriser.
fn inside_rounded(px: f64, py: f64, x: f64, y: f64, w: f64, h: f64, r: f64) -> bool {
    if px < x || py < y || px > x + w || py > y + h {
        return false;
    }
    let cx = px.clamp(x + r, x + w - r);
    let cy = py.clamp(y + r, y + h - r);
    let dx = px - cx;
    let dy = py - cy;
    dx * dx + dy * dy <= r * r
}

fn starts_rtl(text: &str) -> bool {
    for ch in text.chars() {
        if ch.is_ascii_alphabetic() {
            return false;
        }
        let code = ch as u32;
        if (0x0590..=0x08FF).contains(&code) || (0xFB1D..=0xFDFF).contains(&code) || (0xFE70..=0xFEFF).contains(&code) {
            return true;
        }
        if ch.is_alphanumeric() {
            return false;
        }
    }
    false
}

fn decode_key(ev: Id) -> Option<Key> {
    unsafe {
        let code = u64call!(ev, "keyCode");
        let flags = u64call!(ev, "modifierFlags");
        let command = flags & (1 << 20) != 0;
        match code {
            36 | 76 => return Some(Key::Enter),
            51 | 117 => return Some(Key::Backspace),
            53 => return Some(Key::Escape),
            48 => return Some(Key::Tab),
            _ => {}
        }
        let ptr = idcall!(ev, "UTF8String");
        if ptr.is_null() {
            return None;
        }
        let text = CStr::from_ptr(ptr as *const c_char).to_string_lossy();
        if command && text.eq_ignore_ascii_case("q") {
            return Some(Key::Quit);
        }
        if command && text.eq_ignore_ascii_case("r") {
            return Some(Key::Reload);
        }
        let mut chars = text.chars();
        match (chars.next(), chars.next()) {
            (Some(ch), None) => Some(Key::Char(ch)),
            _ => None,
        }
    }
}

/// Open a self-drawn window and run the browser loop.
pub fn run_window<F>(title: &str, w: usize, h: usize, mut draw: F) -> i32
where
    F: FnMut(&mut Canvas, Option<Key>) -> bool,
{
    let mut canvas = Canvas::new(w, h);
    if !draw(&mut canvas, None) {
        return 0;
    }
    unsafe {
        let app = m0!(cls("NSApplication"), "sharedApplication");
        let policy: unsafe extern "C" fn(Id, Sel, i64) -> bool =
            std::mem::transmute(objc_msgSend as *const ());
        policy(app, sel("setActivationPolicy:"), 0);

        let alloc = m0!(cls("NSWindow"), "alloc");
        let rect = CGRect::new(80.0, 80.0, w as f64, h as f64);
        let init: unsafe extern "C" fn(Id, Sel, CGRect, u64, u64, bool) -> Id =
            std::mem::transmute(objc_msgSend as *const ());
        let win = init(alloc, sel("initWithContentRect:styleMask:backing:defer:"), rect, 7, 2, false);
        voidid!(win, "setTitle:", nsstring(title));

        let iv = m0!(cls("NSImageView"), "alloc");
        let init_frame: unsafe extern "C" fn(Id, Sel, CGRect) -> Id =
            std::mem::transmute(objc_msgSend as *const ());
        let iv = init_frame(iv, sel("initWithFrame:"), rect);
        voidid!(win, "setContentView:", iv);
        voidnil!(win, "makeKeyAndOrderFront:");
        boolcall!(app, "activateIgnoringOtherApps:", true);

        let mut image = canvas.nsimage();
        voidid!(iv, "setImage:", image);

        let mut running = true;
        while running {
            let pool = m0!(cls("NSAutoreleasePool"), "alloc");
            let pool = m0!(pool, "init");
            let event = {
                let g: unsafe extern "C" fn(Id, Sel, u64, Id, Id, bool) -> Id =
                    std::mem::transmute(objc_msgSend as *const ());
                let date = m0!(cls("NSDate"), "distantPast");
                g(
                    app,
                    sel("nextEventMatchingMask:untilDate:inMode:dequeue:"),
                    u64::MAX,
                    date,
                    kCFRunLoopDefaultMode as Id,
                    true,
                )
            };
            if event.is_null() {
                std::thread::sleep(std::time::Duration::from_millis(6));
            } else {
                let ty = u64call!(event, "type");
                if ty == 10 {
                    if let Some(key) = decode_key(event) {
                        let keep = draw(&mut canvas, Some(key));
                        let next = canvas.nsimage();
                        voidid!(iv, "setImage:", next);
                        let rel: unsafe extern "C" fn(Id, Sel) = std::mem::transmute(objc_msgSend as *const ());
                        rel(image, sel("release"));
                        image = next;
                        voidnil!(win, "displayIfNeeded");
                        if !keep {
                            running = false;
                        }
                    }
                } else {
                    voidid!(app, "sendEvent:", event);
                }
                let visible = bool0!(win, "isVisible");
                if !visible {
                    running = false;
                }
            }
            let drain: unsafe extern "C" fn(Id, Sel) = std::mem::transmute(objc_msgSend as *const ());
            drain(pool, sel("drain"));
        }
        let rel: unsafe extern "C" fn(Id, Sel) = std::mem::transmute(objc_msgSend as *const ());
        rel(image, sel("release"));
    }
    0
}
