//! Reading the game's screen: a picture of the screen and the text on it, through Windows' own text reader
//! (Windows.Media.Ocr). Everything stays on this computer.
//!
//! Chosen by a test on the owner's HUD pictures (2026-12-08, on the owner's gaming computer): Windows OCR read
//! every target name (4 of 4) and 4 of 5 target distances in 0.14 s a picture; PaddleOCR read all 5 distances but took
//! 34 s. The one Windows OCR missed was the small distance inside the target box, so [`System::read_closer`] reads that
//! part again at twice the size.
//!
//! The whole screen is read each time, never a fixed spot: the MFDs move with head and eye tracking and camera shake.
//! The capture is the screen as Windows shows it (GDI), which covers the game in borderless or windowed mode.

/// One line of text and where it is, in screen pixels.
#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub text: String,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

/// Reads the text on screen. The app's is [`System`]; tests pass a fake.
pub trait Screen: Send + 'static {
    /// Every line of text on the screen now.
    fn read(&mut self) -> Result<Vec<Line>, String>;
    /// The lines in an area, read at twice the size (small text).
    fn read_closer(&mut self, x: f32, y: f32, w: f32, h: f32) -> Result<Vec<Line>, String>;
}

pub const UNAVAILABLE: &str = "Reading the screen works on Windows only, like the game.";

/// The screen through Windows OCR. Opens nothing until the first read.
#[derive(Default)]
pub struct System {
    #[cfg(windows)]
    ocr: Option<sys::Ocr>,
    #[cfg(windows)]
    last: Option<Px>,
}

/// A picture as rows of blue, green, red, alpha bytes.
#[derive(Clone, Debug, PartialEq)]
pub struct Px {
    pub w: u32,
    pub h: u32,
    pub bgra: Vec<u8>,
}

impl Px {
    /// A piece of the picture, clamped to its edges.
    pub fn crop(&self, x: u32, y: u32, w: u32, h: u32) -> Px {
        let (x, y) = (x.min(self.w), y.min(self.h));
        let (w, h) = (w.min(self.w - x), h.min(self.h - y));
        let mut bgra = Vec::with_capacity((w * h * 4) as usize);
        for row in y..y + h {
            let start = ((row * self.w + x) * 4) as usize;
            bgra.extend_from_slice(&self.bgra[start..start + (w * 4) as usize]);
        }
        Px { w, h, bgra }
    }

    /// Twice the size, each pixel made four (keeps edges sharp for the reader).
    pub fn double(&self) -> Px {
        let (w, h) = (self.w * 2, self.h * 2);
        let mut bgra = Vec::with_capacity((w * h * 4) as usize);
        for row in 0..self.h {
            let start = (row * self.w * 4) as usize;
            let src = &self.bgra[start..start + (self.w * 4) as usize];
            let mut line = Vec::with_capacity((w * 4) as usize);
            for p in src.chunks_exact(4) { line.extend_from_slice(p); line.extend_from_slice(p); }
            bgra.extend_from_slice(&line);
            bgra.extend_from_slice(&line);
        }
        Px { w, h, bgra }
    }
}

/// Pieces no larger than `max` on a side, overlapping by `overlap` so no line is cut in two everywhere: (x, y, w, h).
pub fn tiles(w: u32, h: u32, max: u32, overlap: u32) -> Vec<(u32, u32, u32, u32)> {
    let max = max.max(overlap * 2 + 1);
    let spans = |len: u32| -> Vec<(u32, u32)> {
        if len <= max { return vec![(0, len)]; }
        let step = max - overlap;
        let mut v = Vec::new();
        let mut at = 0;
        loop {
            let end = (at + max).min(len);
            v.push((at, end - at));
            if end == len { break; }
            at += step;
        }
        v
    };
    let mut out = Vec::new();
    for (y, th) in spans(h) {
        for (x, tw) in spans(w) { out.push((x, y, tw, th)); }
    }
    out
}

/// Lines read from overlapping pieces, with the copies in the overlaps taken out.
pub fn merge(lines: Vec<Line>) -> Vec<Line> {
    let mut out: Vec<Line> = Vec::new();
    for l in lines {
        let dup = out.iter().any(|o| o.text == l.text && (o.x - l.x).abs() < o.h.max(4.0) && (o.y - l.y).abs() < o.h.max(4.0));
        if !dup { out.push(l); }
    }
    out
}

#[cfg(windows)]
impl Screen for System {
    fn read(&mut self) -> Result<Vec<Line>, String> {
        if self.ocr.is_none() { self.ocr = Some(sys::Ocr::new()?); }
        let px = sys::capture()?;
        let ocr = self.ocr.as_ref().expect("set above");
        let mut lines = Vec::new();
        for (x, y, w, h) in tiles(px.w, px.h, ocr.max, 96) {
            let piece = px.crop(x, y, w, h);
            for mut l in ocr.read(&piece)? { l.x += x as f32; l.y += y as f32; lines.push(l); }
        }
        self.last = Some(px);
        Ok(merge(lines))
    }

    fn read_closer(&mut self, x: f32, y: f32, w: f32, h: f32) -> Result<Vec<Line>, String> {
        let (Some(px), Some(ocr)) = (&self.last, &self.ocr) else { return Ok(Vec::new()) };
        let (cx, cy) = (x.max(0.0) as u32, y.max(0.0) as u32);
        let piece = px.crop(cx, cy, w.max(1.0) as u32, h.max(1.0) as u32);
        let piece = if piece.w * 2 <= ocr.max && piece.h * 2 <= ocr.max { piece.double() } else { piece };
        let scale = if piece.w > w as u32 + 1 { 0.5 } else { 1.0 };
        Ok(ocr.read(&piece)?.into_iter().map(|l| Line { x: cx as f32 + l.x * scale, y: cy as f32 + l.y * scale, w: l.w * scale, h: l.h * scale, ..l }).collect())
    }
}

#[cfg(not(windows))]
impl Screen for System {
    fn read(&mut self) -> Result<Vec<Line>, String> { Err(UNAVAILABLE.into()) }
    fn read_closer(&mut self, _x: f32, _y: f32, _w: f32, _h: f32) -> Result<Vec<Line>, String> { Err(UNAVAILABLE.into()) }
}

#[cfg(windows)]
mod sys {
    use super::{Line, Px};
    use windows::Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap};
    use windows::Media::Ocr::OcrEngine;
    use windows::Security::Cryptography::CryptographicBuffer;
    use windows::Win32::Graphics::Gdi::*;
    use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CXSCREEN, SM_CYSCREEN};

    /// The main screen as Windows shows it.
    pub fn capture() -> Result<Px, String> {
        // SAFETY: plain GDI calls on handles made and freed here, into a buffer sized for the bitmap.
        unsafe {
            let (w, h) = (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN));
            if w <= 0 || h <= 0 { return Err("Windows reported no screen.".into()); }
            let screen = GetDC(None);
            let mem = CreateCompatibleDC(Some(screen));
            let bmp = CreateCompatibleBitmap(screen, w, h);
            let old = SelectObject(mem, bmp.into());
            let copied = BitBlt(mem, 0, 0, w, h, Some(screen), 0, 0, SRCCOPY).is_ok();
            let mut info = BITMAPINFO::default();
            info.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
            info.bmiHeader.biWidth = w;
            info.bmiHeader.biHeight = -h;
            info.bmiHeader.biPlanes = 1;
            info.bmiHeader.biBitCount = 32;
            info.bmiHeader.biCompression = BI_RGB.0;
            let mut buf = vec![0u8; (w as usize) * (h as usize) * 4];
            let rows = GetDIBits(mem, bmp, 0, h as u32, Some(buf.as_mut_ptr().cast()), &mut info, DIB_RGB_COLORS);
            SelectObject(mem, old);
            let _ = DeleteObject(bmp.into());
            let _ = DeleteDC(mem);
            ReleaseDC(None, screen);
            if !copied || rows == 0 { return Err("The screen couldn't be read.".into()); }
            for p in buf.chunks_exact_mut(4) { p[3] = 255; }
            Ok(Px { w: w as u32, h: h as u32, bgra: buf })
        }
    }

    pub struct Ocr {
        engine: OcrEngine,
        pub max: u32,
    }

    impl Ocr {
        pub fn new() -> Result<Ocr, String> {
            let engine = OcrEngine::TryCreateFromUserProfileLanguages()
                .map_err(|_| "Windows' text reader isn't set up. Add a language with text recognition in Windows Settings, Language.".to_string())?;
            let max = OcrEngine::MaxImageDimension().unwrap_or(2600);
            Ok(Ocr { engine, max })
        }

        pub fn read(&self, px: &Px) -> Result<Vec<Line>, String> {
            let e = |e: windows::core::Error| format!("Windows' text reader failed ({}).", e.message());
            let buf = CryptographicBuffer::CreateFromByteArray(&px.bgra).map_err(e)?;
            let bmp = SoftwareBitmap::CreateCopyFromBuffer(&buf, BitmapPixelFormat::Bgra8, px.w as i32, px.h as i32).map_err(e)?;
            let res = self.engine.RecognizeAsync(&bmp).map_err(e)?.join().map_err(e)?;
            let mut out = Vec::new();
            for line in res.Lines().map_err(e)? {
                let text = line.Text().map_err(e)?.to_string();
                let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, 0f32, 0f32);
                for word in line.Words().map_err(e)? {
                    let r = word.BoundingRect().map_err(e)?;
                    x0 = x0.min(r.X);
                    y0 = y0.min(r.Y);
                    x1 = x1.max(r.X + r.Width);
                    y1 = y1.max(r.Y + r.Height);
                }
                if x0 <= x1 { out.push(Line { text, x: x0, y: y0, w: x1 - x0, h: y1 - y0 }); }
            }
            Ok(out)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_4k_screen_is_read_in_overlapping_pieces() {
        let t = tiles(3840, 2160, 2600, 96);
        assert_eq!(t, vec![(0, 0, 2600, 2160), (2504, 0, 1336, 2160)]);
        assert_eq!(tiles(1920, 1080, 2600, 96), vec![(0, 0, 1920, 1080)]);
        let line = |t: &str, x: f32| Line { text: t.into(), x, y: 10.0, w: 50.0, h: 12.0 };
        assert_eq!(merge(vec![line("CUTLASS", 2550.0), line("CUTLASS", 2552.0), line("CUTLASS", 100.0)]).len(), 2);
    }

    #[test]
    fn crops_and_doubles_keep_the_pixels() {
        let px = Px { w: 3, h: 2, bgra: (0..24).collect() };
        let c = px.crop(1, 1, 5, 5);
        assert_eq!((c.w, c.h), (2, 1));
        assert_eq!(c.bgra, (16..24).collect::<Vec<u8>>());
        let d = c.double();
        assert_eq!((d.w, d.h), (4, 2));
        assert_eq!(&d.bgra[..8], &[16, 17, 18, 19, 16, 17, 18, 19]);
        assert_eq!(d.bgra[..16], d.bgra[16..]);
    }
}
