//! Image attachments: content-addressed, immutable files at `<data root>/attachments/<sha256>.<ext>`. A note holds
//! only the hash, so revisions, trash and copies of a note keep working without knowing about files. Nothing is
//! garbage collected: a stored image stays until the user deletes the data directory.
use std::io::Cursor;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use image::{ImageFormat, ImageReader, Limits};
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

/// Where the file for `id` and `ext` lives (it may not exist, for a note copied from another machine).
pub fn path(root: &Path, id: &str, ext: &str) -> PathBuf {
    dir(root).join(format!("{id}.{ext}"))
}

/// Stores `bytes` as an attachment. Rejects a file that is too large, not a png, jpeg, webp or gif (svg included),
/// or too many pixels. Storing the same bytes again returns the same ref and writes nothing.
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
    let (w, h) = reader.into_dimensions().context("could not read the image size")?;
    if w == 0 || h == 0 || u64::from(w) * u64::from(h) > MAX_PIXELS {
        bail!("that image is too large ({w}x{h}; the limit is {} megapixels)", MAX_PIXELS / 1_000_000);
    }
    let id: String = Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect();
    let target = path(root, &id, ext);
    if !target.exists() {
        std::fs::create_dir_all(dir(root)).context("could not create the attachments folder")?;
        let tmp = dir(root).join(format!("{id}.{}.tmp", uuid::Uuid::new_v4().simple()));
        std::fs::write(&tmp, bytes).context("could not save the image")?;
        std::fs::rename(&tmp, &target).context("could not save the image")?;
    }
    Ok(ImageRef { id, ext, w, h })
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
            assert_eq!(std::fs::read(path(root.path(), &r.id, r.ext)).unwrap(), bytes);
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
    fn rejects_a_picture_over_the_pixel_cap() {
        let root = tempfile::tempdir().unwrap();
        let img = DynamicImage::ImageLuma8(ImageBuffer::from_pixel(8000, 7000, Luma([7u8])));
        let mut out = Cursor::new(Vec::new());
        img.write_to(&mut out, ImageFormat::Png).unwrap();
        let e = store(root.path(), &out.into_inner()).unwrap_err().to_string();
        assert!(e.contains("too large"), "{e}");
    }
}
