//! Pictures for the Files page: fetched from the brain and decoded on worker threads, never on the drawing thread,
//! then kept as textures. Also the preparation of a picture before it goes on the References shelf.
use egui::{ColorImage, Context, TextureHandle, TextureOptions};
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader};
use std::collections::HashMap;
use std::io::Cursor;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// The longest side of a picture sent to the shelf, as Bob's window kept it.
pub const LONG_SIDE: u32 = 2048;
/// The shelf refuses anything larger.
pub const MAX_BYTES: usize = 15_000_000;
/// Thumbnails in lists and grids, in pixels (drawn at up to 2 pixels a point).
pub const THUMB: u32 = 320;
/// The preview pane.
pub const PREVIEW: u32 = 1600;

/// Decodes PNG, JPEG or WebP bytes, turned the way the camera's orientation note says (phone photos are stored on
/// their side with a note that only viewers read).
pub fn decode(bytes: &[u8]) -> Result<DynamicImage, String> {
    let reader = ImageReader::new(Cursor::new(bytes)).with_guessed_format().map_err(|_| "The picture can't be read.".to_string())?;
    let mut dec = reader.into_decoder().map_err(|_| "This picture format isn't supported.".to_string())?;
    let turn = dec.orientation().unwrap_or(image::metadata::Orientation::NoTransforms);
    let mut img = DynamicImage::from_decoder(dec).map_err(|_| "The picture is damaged and can't be shown.".to_string())?;
    img.apply_orientation(turn);
    Ok(img)
}

/// A picture as an egui image, shrunk to fit `max` pixels on its long side.
pub fn to_color_image(img: &DynamicImage, max: u32) -> ColorImage {
    let img = if img.width() > max || img.height() > max { img.thumbnail(max, max) } else { img.clone() };
    let rgba = img.to_rgba8();
    ColorImage::from_rgba_unmultiplied([rgba.width() as usize, rgba.height() as usize], rgba.as_raw())
}

/// A picture ready for the shelf: upright, at most 2048 pixels on the long side, and with the camera's hidden details
/// (such as where it was taken) removed. JPEGs are always written again for that reason; a PNG or WebP that is already
/// upright and small enough is sent as it is. Returns the bytes and their content type.
pub fn prepare(bytes: &[u8]) -> Result<(Vec<u8>, &'static str), String> {
    if bytes.is_empty() { return Err("The file is empty. Choose another picture.".into()); }
    let format = image::guess_format(bytes).map_err(|_| "Only PNG, JPEG and WebP pictures can be added. Choose a picture in one of those formats.".to_string())?;
    let jpeg = match format {
        ImageFormat::Jpeg => true,
        ImageFormat::Png | ImageFormat::WebP => false,
        _ => return Err("Only PNG, JPEG and WebP pictures can be added. Choose a picture in one of those formats.".into()),
    };
    let reader = ImageReader::with_format(Cursor::new(bytes), format);
    let mut dec = reader.into_decoder().map_err(|_| "The picture can't be read.".to_string())?;
    let turn = dec.orientation().unwrap_or(image::metadata::Orientation::NoTransforms);
    let (w, h) = dec.dimensions();
    let upright = turn == image::metadata::Orientation::NoTransforms;
    if !jpeg && upright && w.max(h) <= LONG_SIDE {
        let ct = if format == ImageFormat::Png { "image/png" } else { "image/webp" };
        return if bytes.len() > MAX_BYTES { Err("The picture is larger than 15 MB. Choose a smaller picture.".into()) } else { Ok((bytes.to_vec(), ct)) };
    }
    let mut img = DynamicImage::from_decoder(dec).map_err(|_| "The picture is damaged and can't be added.".to_string())?;
    img.apply_orientation(turn);
    if img.width().max(img.height()) > LONG_SIDE { img = img.resize(LONG_SIDE, LONG_SIDE, image::imageops::FilterType::Lanczos3); }
    let mut out = Vec::new();
    let ct = if jpeg {
        let rgb = img.to_rgb8();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 92).encode_image(&rgb).map_err(|e| e.to_string())?;
        "image/jpeg"
    } else {
        img.write_to(&mut Cursor::new(&mut out), ImageFormat::Png).map_err(|e| e.to_string())?;
        "image/png"
    };
    if out.len() > MAX_BYTES { return Err("The picture is larger than 15 MB. Choose a smaller picture.".into()); }
    Ok((out, ct))
}

// ---------- Network ----------

fn agent() -> ureq::Agent {
    // A time limit on connecting only, never on the whole request.
    ureq::Agent::config_builder().timeout_connect(Some(Duration::from_secs(5))).http_status_as_error(false).build().into()
}

const UNREACHABLE: &str = "Can't reach the brain. Check that it is running.";

/// GET raw bytes (at most 64 MB). Err carries the HTTP status as "404" etc. for a refusal.
pub fn get_bytes(base: &str, path: &str) -> Result<Vec<u8>, String> {
    let mut r = agent().get(&format!("{}{}", base, path)).call().map_err(|_| UNREACHABLE.to_string())?;
    let status = r.status().as_u16();
    let b = r.body_mut().with_config().limit(64 * 1024 * 1024).read_to_vec().map_err(|e| e.to_string())?;
    if (200..300).contains(&status) { Ok(b) } else { Err(status.to_string()) }
}

/// POST raw bytes with the brain's header; the JSON answer, or the brain's error text.
pub fn post_bytes(base: &str, path: &str, content_type: &str, bytes: &[u8]) -> Result<serde_json::Value, String> {
    let mut r = agent().post(&format!("{}{}", base, path)).header("x-bob", "1").header("content-type", content_type).send(bytes)
        .map_err(|_| UNREACHABLE.to_string())?;
    let ok = r.status().is_success();
    let v: serde_json::Value = serde_json::from_str(&r.body_mut().read_to_string().unwrap_or_default()).unwrap_or_default();
    if ok { Ok(v) } else { Err(v.get("error").and_then(|e| e.as_str()).unwrap_or("The brain refused the picture.").to_string()) }
}

/// Percent-encodes a query value.
pub fn enc(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{:02X}", b) }).collect()
}

// ---------- The picture cache ----------

/// Where a picture comes from: tried in order until one gives a picture.
#[derive(Clone, Debug)]
pub struct Job { pub key: String, pub urls: Vec<String>, pub max: u32 }

pub enum Pic { Loading, Ready(TextureHandle), Failed }

/// Pictures by key, fetched by three worker threads. The workers end when the page (and with it the sender) goes.
pub struct Pics {
    base: String,
    jobs: Option<Sender<Job>>,
    done: Receiver<(String, Result<ColorImage, String>)>,
    done_tx: Sender<(String, Result<ColorImage, String>)>,
    map: HashMap<String, Pic>,
}

impl Pics {
    pub fn new(base: &str) -> Self {
        let (done_tx, done) = channel();
        Pics { base: base.to_string(), jobs: None, done, done_tx, map: HashMap::new() }
    }

    fn start(&mut self, wake: Arc<dyn Fn() + Send + Sync>) -> Sender<Job> {
        let (tx, rx) = channel::<Job>();
        let rx = Arc::new(Mutex::new(rx));
        for _ in 0..3 {
            let (rx, done, base, wake) = (rx.clone(), self.done_tx.clone(), self.base.clone(), wake.clone());
            std::thread::spawn(move || loop {
                let job = match rx.lock() { Ok(r) => match r.recv() { Ok(j) => j, Err(_) => return }, Err(_) => return };
                let mut out = Err("no source".to_string());
                for u in &job.urls {
                    out = get_bytes(&base, u).and_then(|b| decode(&b)).map(|img| to_color_image(&img, job.max));
                    if out.is_ok() { break; }
                }
                if done.send((job.key, out)).is_err() { return; }
                wake();
            });
        }
        self.jobs = Some(tx.clone());
        tx
    }

    /// The picture for `key`, asking for it the first time. None while it loads or when it can't be had.
    pub fn get(&mut self, key: &str, urls: impl FnOnce() -> Vec<String>, max: u32, wake: impl Fn() -> Arc<dyn Fn() + Send + Sync>) -> Option<&TextureHandle> {
        if !self.map.contains_key(key) {
            let tx = match &self.jobs { Some(t) => t.clone(), None => self.start(wake()) };
            self.map.insert(key.to_string(), Pic::Loading);
            let _ = tx.send(Job { key: key.to_string(), urls: urls(), max });
        }
        match self.map.get(key) { Some(Pic::Ready(t)) => Some(t), _ => None }
    }

    pub fn failed(&self, key: &str) -> bool { matches!(self.map.get(key), Some(Pic::Failed)) }
    pub fn loading(&self) -> usize { self.map.values().filter(|p| matches!(p, Pic::Loading)).count() }

    /// Turns finished pictures into textures (on the drawing thread, once a frame).
    pub fn pump(&mut self, ctx: &Context) {
        while let Ok((key, r)) = self.done.try_recv() {
            let pic = match r { Ok(img) => Pic::Ready(ctx.load_texture(format!("files-{}", key), img, TextureOptions::LINEAR)), Err(_) => Pic::Failed };
            self.map.insert(key, pic);
        }
    }

    /// Forget pictures whose key starts with `prefix` (a reference changed), so they are fetched again.
    pub fn forget(&mut self, prefix: &str) { self.map.retain(|k, _| !k.starts_with(prefix)); }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageEncoder, RgbImage};

    fn jpeg(w: u32, h: u32) -> Vec<u8> {
        let img = RgbImage::from_fn(w, h, |x, _| if x < w / 2 { image::Rgb([255, 0, 0]) } else { image::Rgb([0, 0, 255]) });
        let mut out = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 90).encode_image(&img).unwrap();
        out
    }

    fn png(w: u32, h: u32) -> Vec<u8> {
        let img = RgbImage::from_pixel(w, h, image::Rgb([10, 200, 30]));
        let mut out = Vec::new();
        image::codecs::png::PngEncoder::new(&mut out).write_image(img.as_raw(), w, h, image::ExtendedColorType::Rgb8).unwrap();
        out
    }

    /// A JPEG with an EXIF note that says "turn 90 degrees clockwise to show" (orientation 6), as phones write them.
    fn sideways_jpeg(w: u32, h: u32) -> Vec<u8> {
        let j = jpeg(w, h);
        let mut exif = b"Exif\0\0MM\0\x2a\0\0\0\x08".to_vec();
        exif.extend_from_slice(&[0, 1, 0x01, 0x12, 0, 3, 0, 0, 0, 1, 0, 6, 0, 0, 0, 0, 0, 0]);
        let len = (exif.len() + 2) as u16;
        let mut out = vec![0xFF, 0xD8, 0xFF, 0xE1, (len >> 8) as u8, len as u8];
        out.extend_from_slice(&exif);
        out.extend_from_slice(&j[2..]);
        out
    }

    #[test]
    fn a_small_upright_png_goes_as_it_is() {
        let p = png(40, 20);
        let (out, ct) = prepare(&p).unwrap();
        assert_eq!(ct, "image/png");
        assert_eq!(out, p);
    }

    #[test]
    fn a_large_jpeg_is_shrunk_and_written_again() {
        let (out, ct) = prepare(&jpeg(3000, 1000)).unwrap();
        assert_eq!(ct, "image/jpeg");
        let img = decode(&out).unwrap();
        assert_eq!((img.width(), img.height()), (2048, 683));
    }

    #[test]
    fn a_phone_photo_on_its_side_is_turned_upright() {
        let s = sideways_jpeg(40, 20);
        // Shown upright, the 40 x 20 photo is 20 x 40, both in previews and in what goes to the shelf.
        let shown = decode(&s).unwrap();
        assert_eq!((shown.width(), shown.height()), (20, 40));
        let (out, ct) = prepare(&s).unwrap();
        assert_eq!(ct, "image/jpeg");
        let sent = decode(&out).unwrap();
        assert_eq!((sent.width(), sent.height()), (20, 40));
        // The camera's note is gone, so nothing turns it a second time.
        assert!(!out.windows(4).any(|w| w == b"Exif"));
    }

    #[test]
    fn other_files_are_refused_in_plain_words() {
        assert!(prepare(b"GIF89a....").unwrap_err().starts_with("Only PNG, JPEG and WebP"));
        assert!(prepare(b"").unwrap_err().starts_with("The file is empty"));
        assert!(decode(b"not a picture").is_err());
    }

    #[test]
    fn thumbnails_keep_their_shape() {
        let img = decode(&png(1000, 500)).unwrap();
        let c = to_color_image(&img, THUMB);
        assert_eq!(c.size, [320, 160]);
        let c = to_color_image(&decode(&png(30, 10)).unwrap(), THUMB);
        assert_eq!(c.size, [30, 10]);
    }

    #[test]
    fn query_values_are_escaped() { assert_eq!(enc("C:\\a b/é.png"), "C%3A%5Ca%20b%2F%C3%A9.png"); }
}
