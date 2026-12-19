//! What a paste or a drop means for images: which text names a local picture, which html carries one, and when a
//! clipboard that offers both a picture and text should paste the picture. Pure, so it is tested without a window.
use std::path::{Path, PathBuf};

/// The file extensions a note can store (`attachments::store` decides by content; this only screens obvious non-images
/// before any file is read).
pub fn is_image_path(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| ["png", "jpg", "jpeg", "webp", "gif"].iter().any(|ok| e.eq_ignore_ascii_case(ok)))
}

fn percent_decode(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            let hex = s.get(i + 1..i + 3)?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// `file:///a%20b.png` or `file://localhost/a.png` to a path. Other hosts and other schemes are not local files.
fn file_uri_path(uri: &str) -> Option<PathBuf> {
    let rest = uri.strip_prefix("file://")?;
    let rest = rest.strip_prefix("localhost").unwrap_or(rest);
    if !rest.starts_with('/') {
        return None;
    }
    percent_decode(rest).map(PathBuf::from)
}

/// One line of pasted text as a local path: an absolute path or a `file:` URI.
fn line_path(line: &str) -> Option<PathBuf> {
    if line.starts_with("file:") {
        file_uri_path(line)
    } else if line.starts_with('/') {
        Some(PathBuf::from(line))
    } else {
        None
    }
}

/// The picture files a pasted text names, when every line (a `text/uri-list` comment line aside) is an existing image
/// file. A single such path, or the list a file manager copies, becomes images; anything else stays text.
pub fn image_files_in_text(text: &str) -> Option<Vec<PathBuf>> {
    let mut found = Vec::new();
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
        let path = line_path(line)?;
        if !is_image_path(&path) || !path.is_file() {
            return None;
        }
        found.push(path);
    }
    (!found.is_empty()).then_some(found)
}

/// Whether text that came with a copied picture only points at it (its path or its address), so the picture is what
/// the user meant. Plain words, or several lines, are the user's text and win over the picture.
pub fn text_points_at_image(text: &str) -> bool {
    let t = text.trim();
    if t.is_empty() {
        return true;
    }
    if t.contains(char::is_whitespace) {
        return false;
    }
    let target = if t.starts_with("http://") || t.starts_with("https://") {
        t.split(['?', '#']).next().unwrap_or(t)
    } else if line_path(t).is_some() {
        t
    } else {
        return false;
    };
    is_image_path(Path::new(target))
}

/// Splits `<img src="file:...">` tags out of pasted html. Returns the html without those tags and the local picture
/// files they named, in order. Remote (`http`, `https`, `data`) sources are left in place and are never fetched.
pub fn split_local_images(html: &str) -> (String, Vec<PathBuf>) {
    let mut kept = String::with_capacity(html.len());
    let mut files = Vec::new();
    let lower = html.to_ascii_lowercase();
    let mut at = 0;
    while let Some(rel) = lower[at..].find("<img") {
        let start = at + rel;
        let boundary = lower.as_bytes().get(start + 4).is_none_or(|c| c.is_ascii_whitespace() || *c == b'/' || *c == b'>');
        let Some(end) = lower[start..].find('>').map(|e| start + e + 1).filter(|_| boundary) else {
            kept.push_str(&html[at..start + 4]);
            at = start + 4;
            continue;
        };
        kept.push_str(&html[at..start]);
        let tag = &html[start..end];
        match attr_value(tag, "src").and_then(|src| file_uri_path(&decode_amp(&src))) {
            Some(path) if is_image_path(&path) && path.is_file() => files.push(path),
            _ => kept.push_str(tag),
        }
        at = end;
    }
    kept.push_str(&html[at..]);
    (kept, files)
}

fn decode_amp(s: &str) -> String {
    s.replace("&amp;", "&")
}

fn attr_value(tag: &str, name: &str) -> Option<String> {
    let lower = tag.to_ascii_lowercase();
    let mut from = 0;
    while let Some(rel) = lower[from..].find(name) {
        let at = from + rel;
        from = at + name.len();
        let before_ok = at > 0 && lower.as_bytes()[at - 1].is_ascii_whitespace();
        let rest = tag[at + name.len()..].trim_start();
        let Some(rest) = rest.strip_prefix('=').filter(|_| before_ok) else { continue };
        let rest = rest.trim_start();
        return Some(match rest.chars().next()? {
            q @ ('"' | '\'') => rest[1..].split(q).next()?.to_string(),
            _ => rest.split(|c: char| c.is_whitespace() || c == '>').next()?.to_string(),
        });
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(dir: &Path, name: &str) -> PathBuf {
        let p = dir.join(name);
        std::fs::write(&p, b"x").unwrap();
        p
    }

    #[test]
    fn a_path_or_a_uri_list_of_existing_images_is_images_and_anything_else_is_text() {
        let d = tempfile::tempdir().unwrap();
        let a = png(d.path(), "a b.png");
        let b = png(d.path(), "b.JPG");
        let uri_a = format!("file://{}", a.display().to_string().replace(' ', "%20"));
        assert_eq!(image_files_in_text(&a.display().to_string()), Some(vec![a.clone()]));
        assert_eq!(image_files_in_text(&format!("# copied\r\n{uri_a}\r\nfile://{}\r\n", b.display())), Some(vec![a.clone(), b]));
        assert_eq!(image_files_in_text(&format!("{uri_a}\nnot a path")), None);
        assert_eq!(image_files_in_text("/nonexistent/x.png"), None);
        assert_eq!(image_files_in_text(&png(d.path(), "n.txt").display().to_string()), None);
        assert_eq!(image_files_in_text("file://other-host/a.png"), None);
    }

    #[test]
    fn text_that_only_points_at_the_picture_yields_to_it() {
        assert!(text_points_at_image(""));
        assert!(text_points_at_image("https://example.com/cat.png?w=200"));
        assert!(text_points_at_image("/home/a/cat.webp"));
        assert!(text_points_at_image("file:///home/a/cat.gif"));
        assert!(!text_points_at_image("a caption for the cat"));
        assert!(!text_points_at_image("https://example.com/article"));
        assert!(!text_points_at_image("/home/a/notes.txt"));
        assert!(!text_points_at_image("/home/a/a.png\n/home/a/b.png"));
    }

    #[test]
    fn only_file_sources_leave_the_html_and_remote_ones_stay_for_their_alt_text() {
        let d = tempfile::tempdir().unwrap();
        let a = png(d.path(), "a.png");
        let html = format!(
            "<p>hi <IMG alt='x' src=\"file://{}\"> <img src=\"https://e.com/r.png\" alt=\"remote\"> <imgx></p>",
            a.display()
        );
        let (kept, files) = split_local_images(&html);
        assert_eq!(files, vec![a]);
        assert_eq!(kept, "<p>hi  <img src=\"https://e.com/r.png\" alt=\"remote\"> <imgx></p>");
    }
}
