//! Pixels for image blocks. A note stores only an image's hash and size; the file lives in the data directory's
//! `attachments/` folder. Decoding happens off the main thread, and the result is downscaled so a 40 MP photo costs
//! about what a screen-sized one does. A bounded cache of those rasters is shared by every editor, the way the math
//! cache is, and drops the oldest when it grows past its budget.
use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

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

/// Reads and decodes the file, downscaled to `MAX_EDGE`. `None` when the file is gone or is not a readable image.
/// Blocking: call it off the main thread.
pub fn load(path: &Path) -> Option<Arc<RenderImage>> {
    let bytes = std::fs::read(path).ok()?;
    let mut img = image::load_from_memory(&bytes).ok()?;
    if img.width().max(img.height()) > MAX_EDGE {
        img = img.resize(MAX_EDGE, MAX_EDGE, image::imageops::FilterType::Triangle);
    }
    let mut rgba = img.into_rgba8();
    for px in rgba.pixels_mut() {
        px.0.swap(0, 2);
    }
    Some(Arc::new(RenderImage::new(smallvec![image::Frame::new(rgba)])))
}

/// The size an image block is laid out at: its own pixels, shrunk to the column, never enlarged. A stored size of 0
/// (hand-edited note) falls back to a 4:3 box so layout never divides by zero.
pub fn display_size(w: u32, h: u32, column: f32) -> (f32, f32) {
    let (w, h) = if w == 0 || h == 0 { (320.0, 240.0) } else { (w as f32, h as f32) };
    let scale = (column / w).min(1.0);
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
    fn load_downscales_a_big_picture_and_reports_a_missing_file() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("a.png");
        image::RgbImage::from_pixel(MAX_EDGE * 2, 40, image::Rgb([9, 9, 9])).save(&p).unwrap();
        let img = load(&p).expect("loads");
        let s = img.size(0);
        assert_eq!(s.width.0 as u32, MAX_EDGE);
        assert!(load(&dir.path().join("gone.png")).is_none());
    }
}
