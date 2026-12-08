//! One picture handed to the model: packed 8-bit RGB, row by row, no padding.

#[derive(Clone, Debug, PartialEq)]
pub struct Frame {
    pub width: u32,
    pub height: u32,
    pub rgb: Vec<u8>,
}

impl Frame {
    /// A frame from packed RGB bytes. The length must be width * height * 3.
    pub fn new(width: u32, height: u32, rgb: Vec<u8>) -> Result<Frame, String> {
        if width == 0 || height == 0 {
            return Err("a picture needs a width and a height above zero".into());
        }
        let want = width as usize * height as usize * 3;
        if rgb.len() != want {
            return Err(format!("a {width}x{height} picture needs {want} bytes of RGB, not {}", rgb.len()));
        }
        Ok(Frame { width, height, rgb })
    }

    /// A frame from packed RGBA or BGRA bytes (what screen capture gives), dropping the alpha.
    pub fn from_four(width: u32, height: u32, px: &[u8], bgra: bool) -> Result<Frame, String> {
        let want = width as usize * height as usize * 4;
        if px.len() != want {
            return Err(format!("a {width}x{height} picture needs {want} bytes of four-channel colour, not {}", px.len()));
        }
        let mut rgb = Vec::with_capacity(want / 4 * 3);
        for p in px.chunks_exact(4) {
            if bgra {
                rgb.extend_from_slice(&[p[2], p[1], p[0]]);
            } else {
                rgb.extend_from_slice(&p[..3]);
            }
        }
        Frame::new(width, height, rgb)
    }

    /// A smaller copy whose longer side is at most `max_side`, by averaging boxes of pixels. The model reads a 512 px
    /// picture, so a 4K screen can be shrunk before it crosses the pipe. Returns a clone when it already fits.
    pub fn shrink_to(&self, max_side: u32) -> Frame {
        let long = self.width.max(self.height);
        if max_side == 0 || long <= max_side {
            return self.clone();
        }
        let w = ((self.width as u64 * max_side as u64) / long as u64).max(1) as u32;
        let h = ((self.height as u64 * max_side as u64) / long as u64).max(1) as u32;
        let mut out = Vec::with_capacity(w as usize * h as usize * 3);
        for y in 0..h {
            let y0 = (y as u64 * self.height as u64 / h as u64) as u32;
            let y1 = (((y + 1) as u64 * self.height as u64 / h as u64) as u32).max(y0 + 1);
            for x in 0..w {
                let x0 = (x as u64 * self.width as u64 / w as u64) as u32;
                let x1 = (((x + 1) as u64 * self.width as u64 / w as u64) as u32).max(x0 + 1);
                let mut sum = [0u64; 3];
                for yy in y0..y1 {
                    let row = (yy as usize * self.width as usize) * 3;
                    for xx in x0..x1 {
                        let i = row + xx as usize * 3;
                        sum[0] += self.rgb[i] as u64;
                        sum[1] += self.rgb[i + 1] as u64;
                        sum[2] += self.rgb[i + 2] as u64;
                    }
                }
                let n = ((y1 - y0) * (x1 - x0)) as u64;
                out.extend_from_slice(&[(sum[0] / n) as u8, (sum[1] / n) as u8, (sum[2] / n) as u8]);
            }
        }
        Frame { width: w, height: h, rgb: out }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_frame_checks_its_length() {
        assert!(Frame::new(2, 2, vec![0; 12]).is_ok());
        assert!(Frame::new(2, 2, vec![0; 11]).is_err());
        assert!(Frame::new(0, 2, vec![]).is_err());
    }

    #[test]
    fn four_channel_pictures_drop_alpha_and_swap_bgra() {
        let f = Frame::from_four(1, 1, &[10, 20, 30, 255], true).unwrap();
        assert_eq!(f.rgb, vec![30, 20, 10]);
        let f = Frame::from_four(1, 1, &[10, 20, 30, 255], false).unwrap();
        assert_eq!(f.rgb, vec![10, 20, 30]);
    }

    #[test]
    fn shrinking_averages_and_keeps_the_shape() {
        // 4x2: left half black, right half white
        let mut rgb = Vec::new();
        for _ in 0..2 {
            for x in 0..4 {
                let v = if x < 2 { 0 } else { 200 };
                rgb.extend_from_slice(&[v, v, v]);
            }
        }
        let f = Frame::new(4, 2, rgb).unwrap();
        let s = f.shrink_to(2);
        assert_eq!((s.width, s.height), (2, 1));
        assert_eq!(s.rgb, vec![0, 0, 0, 200, 200, 200]);
        assert_eq!(f.shrink_to(10), f);
    }
}
