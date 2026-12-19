//! Pixels for image blocks. A note stores only an image's hash and size; the file lives in the data directory's
//! `attachments/` folder. Decoding happens off the main thread, and the result is downscaled so a 40 MP photo costs
//! about what a screen-sized one does. A bounded cache of those rasters is shared by every editor, the way the math
//! cache is, and drops the oldest when it grows past its budget.
use std::collections::HashMap;
use std::path::Path;
use std::io::Read;
use std::sync::{Arc, Condvar, LazyLock, Mutex};
use std::time::{Duration, Instant};

use image::ImageDecoder;
use gpui_kit::{RenderImage, Window};
use smallvec::smallvec;

/// The longest edge kept, in pixels: about twice a wide editor column, so HiDPI stays sharp.
pub const MAX_EDGE: u32 = 1800;

const MAX_BYTES: usize = 192 << 20;

/// How long a missing file stays "missing" before a redraw tries it again (a restore may have brought it back).
const MISSING_RETRY: Duration = Duration::from_secs(5);

#[derive(Clone)]
pub enum Pic {
    Loading,
    Ready(Arc<RenderImage>),
    Missing,
}

struct Entry {
    pic: Pic,
    bytes: usize,
    used: u64,
    since: Instant,
}

#[derive(Default)]
struct Cache {
    entries: HashMap<Arc<str>, Entry>,
    tick: u64,
    bytes: usize,
    /// Evicted rasters not yet dropped from the sprite atlas, which only a window can do.
    evicted: Vec<Arc<RenderImage>>,
}

static CACHE: LazyLock<Mutex<Cache>> = LazyLock::new(|| Mutex::new(Cache::default()));

fn cache() -> std::sync::MutexGuard<'static, Cache> {
    CACHE.lock().unwrap_or_else(|e| e.into_inner())
}

/// The state of `id`'s pixels. `None` means nothing has asked for them yet: the caller marks them `Loading` through
/// `begin` and starts a load.
pub fn lookup(id: &str) -> Option<Pic> {
    let mut c = cache();
    c.tick += 1;
    let tick = c.tick;
    let e = c.entries.get_mut(id)?;
    if matches!(e.pic, Pic::Missing) && e.since.elapsed() > MISSING_RETRY {
        c.entries.remove(id);
        return None;
    }
    e.used = tick;
    Some(e.pic.clone())
}

/// Marks `id` as loading. `false` when another caller already did.
pub fn begin(id: &Arc<str>) -> bool {
    let mut c = cache();
    if c.entries.contains_key(id) {
        return false;
    }
    c.tick += 1;
    let used = c.tick;
    c.entries.insert(id.clone(), Entry { pic: Pic::Loading, bytes: 0, used, since: Instant::now() });
    true
}

/// Records the outcome of a load.
pub fn finish(id: &Arc<str>, loaded: Option<Arc<RenderImage>>) {
    let mut c = cache();
    let (pic, bytes) = match loaded {
        Some(img) => {
            let b = raster_bytes(&img);
            (Pic::Ready(img), b)
        }
        None => (Pic::Missing, 0),
    };
    c.tick += 1;
    let used = c.tick;
    if let Some(old) = c.entries.insert(id.clone(), Entry { pic, bytes, used, since: Instant::now() }) {
        c.bytes -= old.bytes;
    }
    c.bytes += bytes;
    while c.bytes > MAX_BYTES && c.entries.len() > 1 {
        let Some(oldest) = c.entries.iter().filter(|(k, e)| *k != id && matches!(e.pic, Pic::Ready(_))).min_by_key(|(_, e)| e.used).map(|(k, _)| k.clone()) else { break };
        if let Some(e) = c.entries.remove(&oldest) {
            c.bytes -= e.bytes;
            if let Pic::Ready(img) = e.pic {
                c.evicted.push(img);
            }
        }
    }
}

fn raster_bytes(img: &RenderImage) -> usize {
    let s = img.size(0);
    s.width.0 as usize * s.height.0 as usize * 4
}

/// Removes the rasters the cache evicted from `window`'s sprite atlas, which keeps a tile per image until told to drop it.
pub fn release_evicted_images(window: &mut Window) {
    let evicted = std::mem::take(&mut cache().evicted);
    for image in evicted {
        let _ = window.drop_image(image);
    }
}

/// How many full-resolution decodes run at once. Each holds the whole file and its raster, so a note that opens with
/// a dozen photos would otherwise spike memory by a dozen times that.
const DECODE_SLOTS: usize = 2;

static DECODING: LazyLock<(Mutex<usize>, Condvar)> = LazyLock::new(|| (Mutex::new(0), Condvar::new()));

/// Runs `f` once fewer than `DECODE_SLOTS` other callers are inside.
fn in_decode_slot<T>(f: impl FnOnce() -> T) -> T {
    let (running, freed) = &*DECODING;
    let mut n = running.lock().unwrap_or_else(|e| e.into_inner());
    while *n >= DECODE_SLOTS {
        n = freed.wait(n).unwrap_or_else(|e| e.into_inner());
    }
    *n += 1;
    drop(n);
    let out = f();
    *running.lock().unwrap_or_else(|e| e.into_inner()) -= 1;
    freed.notify_one();
    out
}

/// Reads and decodes the file, turned upright by its EXIF orientation and downscaled to `MAX_EDGE`. `None` when the
/// file is gone, is over the attachment size cap, or is not a readable image. Blocking: call it off the main thread.
pub fn load(path: &Path) -> Option<Arc<RenderImage>> {
    let cap = duragon_core::attachments::MAX_BYTES as u64;
    let file = std::fs::File::open(path).ok()?;
    if file.metadata().ok()?.len() > cap {
        return None;
    }
    let mut bytes = Vec::new();
    file.take(cap + 1).read_to_end(&mut bytes).ok()?;
    if bytes.len() as u64 > cap {
        return None;
    }
    in_decode_slot(|| {
        let mut decoder = image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format().ok()?.into_decoder().ok()?;
        let orientation = decoder.orientation().unwrap_or(image::metadata::Orientation::NoTransforms);
        let mut img = image::DynamicImage::from_decoder(decoder).ok()?;
        img.apply_orientation(orientation);
        if img.width().max(img.height()) > MAX_EDGE {
            img = img.resize(MAX_EDGE, MAX_EDGE, image::imageops::FilterType::Triangle);
        }
        let mut rgba = img.into_rgba8();
        for px in rgba.pixels_mut() {
            px.0.swap(0, 2);
        }
        Some(Arc::new(RenderImage::new(smallvec![image::Frame::new(rgba)])))
    })
}

/// The tallest an image block is laid out: a tall screenshot would otherwise push everything below it off screen.
pub const MAX_HEIGHT: f32 = 640.0;

/// The size an image block is laid out at: its own pixels, shrunk to the column and to `MAX_HEIGHT` with its aspect
/// ratio kept, never enlarged. A stored size of 0 (hand-edited note) falls back to a 4:3 box so layout never divides
/// by zero.
pub fn display_size(w: u32, h: u32, column: f32) -> (f32, f32) {
    let (w, h) = if w == 0 || h == 0 { (320.0, 240.0) } else { (w as f32, h as f32) };
    let scale = (column / w).min(MAX_HEIGHT / h).min(1.0);
    (w * scale, h * scale)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_size_shrinks_to_the_column_and_never_enlarges() {
        assert_eq!(display_size(400, 200, 800.0), (400.0, 200.0));
        assert_eq!(display_size(1600, 800, 800.0), (800.0, 400.0));
        let (w, h) = display_size(0, 0, 800.0);
        assert!(w > 0.0 && h > 0.0);
    }

    #[test]
    fn a_tall_image_is_capped_in_height_with_its_aspect_ratio_kept() {
        let (w, h) = display_size(600, 2000, 800.0);
        assert_eq!(h, MAX_HEIGHT);
        assert!((w / h - 0.3).abs() < 1e-4, "{w}x{h}");
        let (w, h) = display_size(600, 2000, 100.0);
        assert!(w <= 100.0 && (w / h - 0.3).abs() < 1e-4, "narrow column still wins: {w}x{h}");
        assert_eq!(display_size(300, 640, 800.0), (300.0, 640.0));
    }

    #[test]
    fn load_downscales_a_big_picture_and_reports_a_missing_file() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("a.png");
        image::RgbImage::from_pixel(MAX_EDGE * 2, 40, image::Rgb([9, 9, 9])).save(&p).unwrap();
        let img = load(&p).expect("loads");
        let s = img.size(0);
        assert_eq!(s.width.0 as u32, MAX_EDGE);
        assert!(load(&dir.path().join("gone.png")).is_none());
    }

    #[test]
    fn load_turns_a_rotated_jpeg_upright() {
        let dir = tempfile::tempdir().unwrap();
        let plain = {
            let mut out = std::io::Cursor::new(Vec::new());
            image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(8, 4, image::Rgb([9, 9, 9]))).write_to(&mut out, image::ImageFormat::Jpeg).unwrap();
            out.into_inner()
        };
        let mut seg = b"Exif\0\0MM\0\x2a\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0\x06\0\0\0\0\0\0".to_vec();
        let mut bytes = vec![0xFF, 0xD8, 0xFF, 0xE1];
        bytes.extend(((seg.len() + 2) as u16).to_be_bytes());
        bytes.append(&mut seg);
        bytes.extend(&plain[2..]);
        let p = dir.path().join("r.jpg");
        std::fs::write(&p, bytes).unwrap();
        let s = load(&p).expect("loads").size(0);
        assert_eq!((s.width.0, s.height.0), (4, 8));
    }

    #[test]
    fn load_refuses_a_file_over_the_attachment_cap_without_reading_it() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("huge.png");
        std::fs::File::create(&p).unwrap().set_len(duragon_core::attachments::MAX_BYTES as u64 + 1).unwrap();
        assert!(load(&p).is_none());
    }

    #[test]
    fn at_most_two_decodes_run_at_once() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let (now, peak) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
        let threads: Vec<_> = (0..8)
            .map(|_| {
                let (now, peak) = (now.clone(), peak.clone());
                std::thread::spawn(move || {
                    in_decode_slot(|| {
                        let inside = now.fetch_add(1, Ordering::SeqCst) + 1;
                        peak.fetch_max(inside, Ordering::SeqCst);
                        std::thread::sleep(Duration::from_millis(20));
                        now.fetch_sub(1, Ordering::SeqCst);
                    })
                })
            })
            .collect();
        threads.into_iter().for_each(|t| t.join().unwrap());
        assert_eq!(peak.load(Ordering::SeqCst), DECODE_SLOTS);
    }
}
