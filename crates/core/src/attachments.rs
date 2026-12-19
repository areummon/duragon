//! Image attachments: content-addressed, immutable files at `<data root>/attachments/<sha256>.<ext>`. A note holds
//! only the hash, so revisions, trash and copies of a note keep working without knowing about files. Nothing is
//! garbage collected: a stored image stays until the user deletes the data directory.
use std::io::Cursor;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use image::metadata::Orientation;
use image::{ImageDecoder, ImageFormat, ImageReader, Limits};
use sha2::{Digest, Sha256};

/// The largest file accepted.
pub const MAX_BYTES: usize = 20 * 1024 * 1024;
/// The largest picture accepted, in pixels (decoding one allocates width x height x 4 bytes).
pub const MAX_PIXELS: u64 = 50_000_000;

/// What a note stores about an image: enough to find the file and lay the block out before it loads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImageRef {
    pub id: String,
    pub ext: &'static str,
    pub w: u32,
    pub h: u32,
}

fn ext_of(f: ImageFormat) -> Option<&'static str> {
    Some(match f {
        ImageFormat::Png => "png",
        ImageFormat::Jpeg => "jpg",
        ImageFormat::WebP => "webp",
        ImageFormat::Gif => "gif",
        _ => return None,
    })
}

pub fn dir(root: &Path) -> PathBuf {
    root.join("attachments")
}

/// Where the file for `id` and `ext` lives (it may not exist, for a note copied from another machine). `None` when
/// `id` is not a lowercase sha-256 hex digest or `ext` is not one we store: a note's attrs are untrusted, and
/// nothing else may name a path outside the attachments folder.
pub fn path(root: &Path, id: &str, ext: &str) -> Option<PathBuf> {
    let hash = id.len() == 64 && id.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
    if !hash || !["png", "jpg", "webp", "gif"].contains(&ext) {
        return None;
    }
    Some(dir(root).join(format!("{id}.{ext}")))
}

/// Whether a stored picture is shown turned a quarter, so its width and height swap.
pub fn swaps_axes(o: Orientation) -> bool {
    matches!(o, Orientation::Rotate90 | Orientation::Rotate270 | Orientation::Rotate90FlipH | Orientation::Rotate270FlipH)
}

/// Reads a picked file for `store`, refusing one over `MAX_BYTES` before reading it into memory.
pub fn read_file(path: &Path) -> Result<Vec<u8>> {
    use std::io::Read;
    let too_big = || anyhow::anyhow!("that image is larger than {} MB", MAX_BYTES / 1024 / 1024);
    let file = std::fs::File::open(path).context("could not read that file")?;
    if file.metadata().context("could not read that file")?.len() > MAX_BYTES as u64 {
        return Err(too_big());
    }
    let mut bytes = Vec::new();
    file.take(MAX_BYTES as u64 + 1).read_to_end(&mut bytes).context("could not read that file")?;
    if bytes.len() > MAX_BYTES {
        return Err(too_big());
    }
    Ok(bytes)
}

/// Stores `bytes` as an attachment. Rejects a file that is too large, not a png, jpeg, webp or gif (svg included),
/// or too many pixels. Storing the same bytes again returns the same ref and writes nothing, unless the file on disk
/// is the wrong length (a torn write), which is replaced. The size is the one the picture is shown at, after its
/// EXIF orientation.
pub fn store(root: &Path, bytes: &[u8]) -> Result<ImageRef> {
    if bytes.len() > MAX_BYTES {
        bail!("that image is larger than {} MB", MAX_BYTES / 1024 / 1024);
    }
    let mut reader = ImageReader::new(Cursor::new(bytes)).with_guessed_format().context("could not read the image")?;
    let format = reader.format().context("that file is not a supported image")?;
    let Some(ext) = ext_of(format) else { bail!("that image format is not supported (use png, jpeg, webp or gif)") };
    let mut limits = Limits::default();
    limits.max_alloc = Some(512 * 1024 * 1024);
    reader.limits(limits);
    let mut decoder = reader.into_decoder().context("could not read the image size")?;
    let (mut w, mut h) = decoder.dimensions();
    if swaps_axes(decoder.orientation().unwrap_or(Orientation::NoTransforms)) {
        std::mem::swap(&mut w, &mut h);
    }
    if w == 0 || h == 0 || u64::from(w) * u64::from(h) > MAX_PIXELS {
        bail!("that image is too large ({w}x{h}; the limit is {} megapixels)", MAX_PIXELS / 1_000_000);
    }
    let id: String = Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect();
    let target = path(root, &id, ext).context("could not name the image file")?;
    let intact = std::fs::metadata(&target).is_ok_and(|m| m.len() == bytes.len() as u64);
    if !intact {
        write_durably(&dir(root), &target, &id, bytes)?;
    }
    Ok(ImageRef { id, ext, w, h })
}

/// Writes `bytes` to a temp file, flushes it to disk, renames it over `target`, then flushes the folder, so a crash
/// leaves either no file or the whole one. The temp file is removed if any step fails.
pub(crate) fn write_durably(folder: &Path, target: &Path, id: &str, bytes: &[u8]) -> Result<()> {
    use std::io::Write;
    std::fs::create_dir_all(folder).context("could not create the attachments folder")?;
    let tmp = folder.join(format!("{id}.{}.tmp", uuid::Uuid::new_v4().simple()));
    let written = (|| -> std::io::Result<()> {
        let mut file = std::fs::File::create(&tmp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        std::fs::rename(&tmp, target)
    })();
    if let Err(e) = written {
        let _ = std::fs::remove_file(&tmp);
        return Err(e).context("could not save the image");
    }
    if let Ok(d) = std::fs::File::open(folder) {
        let _ = d.sync_all();
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{DynamicImage, ImageBuffer, Luma, Rgb};

    fn encode(w: u32, h: u32, format: ImageFormat) -> Vec<u8> {
        let img = DynamicImage::ImageRgb8(ImageBuffer::from_pixel(w, h, Rgb([200u8, 40, 40])));
        let mut out = Cursor::new(Vec::new());
        img.write_to(&mut out, format).unwrap();
        out.into_inner()
    }

    #[test]
    fn stores_each_supported_format_under_its_hash_with_dimensions() {
        let root = tempfile::tempdir().unwrap();
        for (format, ext) in [(ImageFormat::Png, "png"), (ImageFormat::Jpeg, "jpg"), (ImageFormat::Gif, "gif"), (ImageFormat::WebP, "webp")] {
            let bytes = encode(7, 5, format);
            let r = store(root.path(), &bytes).unwrap();
            assert_eq!((r.ext, r.w, r.h), (ext, 7, 5));
            assert_eq!(r.id.len(), 64);
            assert_eq!(std::fs::read(path(root.path(), &r.id, r.ext).unwrap()).unwrap(), bytes);
        }
    }

    #[test]
    fn storing_the_same_bytes_twice_is_one_file_and_the_same_ref() {
        let root = tempfile::tempdir().unwrap();
        let bytes = encode(4, 4, ImageFormat::Png);
        let a = store(root.path(), &bytes).unwrap();
        let b = store(root.path(), &bytes).unwrap();
        assert_eq!(a, b);
        assert_eq!(std::fs::read_dir(dir(root.path())).unwrap().count(), 1, "no tmp file is left behind");
    }

    #[test]
    fn different_bytes_get_different_ids() {
        let root = tempfile::tempdir().unwrap();
        let a = store(root.path(), &encode(4, 4, ImageFormat::Png)).unwrap();
        let b = store(root.path(), &encode(5, 4, ImageFormat::Png)).unwrap();
        assert_ne!(a.id, b.id);
    }

    #[test]
    fn rejects_what_is_not_a_supported_image() {
        let root = tempfile::tempdir().unwrap();
        let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"></svg>"#;
        assert!(store(root.path(), svg).is_err());
        assert!(store(root.path(), b"hello, not an image").is_err());
        assert!(store(root.path(), b"").is_err());
        assert!(store(root.path(), &encode(4, 4, ImageFormat::Bmp)).is_err(), "bmp is outside v1");
        assert!(!dir(root.path()).exists(), "a rejected file leaves nothing behind");
    }

    #[test]
    fn rejects_a_file_over_the_size_cap() {
        let root = tempfile::tempdir().unwrap();
        let mut bytes = encode(4, 4, ImageFormat::Png);
        bytes.resize(MAX_BYTES + 1, 0);
        let e = store(root.path(), &bytes).unwrap_err().to_string();
        assert!(e.contains("larger"), "{e}");
    }


    #[test]
    fn read_file_refuses_an_oversized_file_without_loading_it() {
        let root = tempfile::tempdir().unwrap();
        let p = root.path().join("big.png");
        std::fs::File::create(&p).unwrap().set_len(MAX_BYTES as u64 + 1).unwrap();
        let e = read_file(&p).unwrap_err().to_string();
        assert!(e.contains("larger"), "{e}");
        let small = root.path().join("small.png");
        std::fs::write(&small, b"abc").unwrap();
        assert_eq!(read_file(&small).unwrap(), b"abc");
        assert!(read_file(&root.path().join("gone.png")).is_err());
    }
    #[test]
    fn rejects_a_picture_over_the_pixel_cap() {
        let root = tempfile::tempdir().unwrap();
        let img = DynamicImage::ImageLuma8(ImageBuffer::from_pixel(8000, 7000, Luma([7u8])));
        let mut out = Cursor::new(Vec::new());
        img.write_to(&mut out, ImageFormat::Png).unwrap();
        let e = store(root.path(), &out.into_inner()).unwrap_err().to_string();
        assert!(e.contains("too large"), "{e}");
    }

    #[test]
    fn a_truncated_file_under_the_same_hash_is_rewritten_on_the_next_store() {
        let root = tempfile::tempdir().unwrap();
        let bytes = encode(9, 9, ImageFormat::Png);
        let r = store(root.path(), &bytes).unwrap();
        let file = path(root.path(), &r.id, r.ext).unwrap();
        std::fs::write(&file, &bytes[..bytes.len() / 2]).unwrap();
        store(root.path(), &bytes).unwrap();
        assert_eq!(std::fs::read(&file).unwrap(), bytes);
    }

    #[test]
    fn a_failed_write_leaves_no_tmp_file() {
        let root = tempfile::tempdir().unwrap();
        let bytes = encode(3, 3, ImageFormat::Png);
        let r = store(root.path(), &bytes).unwrap();
        let file = path(root.path(), &r.id, r.ext).unwrap();
        std::fs::remove_file(&file).unwrap();
        std::fs::create_dir(&file).unwrap();
        std::fs::write(file.join("blocker"), b"x").unwrap();
        assert!(store(root.path(), &bytes).is_err(), "the rename onto a directory fails");
        let leftovers: Vec<_> = std::fs::read_dir(dir(root.path())).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(leftovers.len(), 1, "{leftovers:?}");
    }

    #[test]
    fn path_refuses_ids_and_extensions_that_could_leave_the_attachments_folder() {
        let root = Path::new("/data");
        let good = "a".repeat(64);
        assert!(path(root, &good, "png").is_some());
        for ext in ["jpg", "webp", "gif"] {
            assert!(path(root, &good, ext).is_some());
        }
        assert!(path(root, "../x", "png").is_none());
        assert!(path(root, "/etc/passwd", "png").is_none());
        assert!(path(root, &"A".repeat(64), "png").is_none(), "uppercase is not a hash we write");
        assert!(path(root, &"a".repeat(63), "png").is_none());
        assert!(path(root, &good, "svg").is_none());
        assert!(path(root, &good, "png/../../x").is_none());
    }

    /// A jpeg with an EXIF orientation tag spliced in after the SOI marker.
    fn jpeg_with_orientation(w: u32, h: u32, orientation: u16) -> Vec<u8> {
        let plain = encode(w, h, ImageFormat::Jpeg);
        let mut tiff = b"MM\0\x2a\0\0\0\x08".to_vec();
        tiff.extend([0, 1, 0x01, 0x12, 0, 3, 0, 0, 0, 1]);
        tiff.extend(orientation.to_be_bytes());
        tiff.extend([0, 0, 0, 0, 0, 0]);
        let mut seg = b"Exif\0\0".to_vec();
        seg.extend(tiff);
        let mut out = vec![0xFF, 0xD8, 0xFF, 0xE1];
        out.extend(((seg.len() + 2) as u16).to_be_bytes());
        out.extend(seg);
        out.extend(&plain[2..]);
        out
    }

    #[test]
    fn a_rotated_jpeg_reports_the_size_it_is_shown_at() {
        let root = tempfile::tempdir().unwrap();
        let upright = store(root.path(), &jpeg_with_orientation(8, 4, 1)).unwrap();
        assert_eq!((upright.w, upright.h), (8, 4));
        let turned = store(root.path(), &jpeg_with_orientation(8, 4, 6)).unwrap();
        assert_eq!((turned.w, turned.h), (4, 8));
    }
}
