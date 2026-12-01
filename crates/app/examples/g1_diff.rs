//! Image analysis for the G1 evidence.
//!   g1_diff bbox A.png B.png          bounding box of the pixels that differ
//!   g1_diff fade OLD.png NEW.png MID.png ALPHA   mean abs error of MID against ALPHA*OLD+(1-ALPHA)*NEW
fn load(p: &str) -> image::RgbaImage {
    image::open(p).unwrap().to_rgba8()
}
fn main() {
    let a: Vec<String> = std::env::args().collect();
    match a[1].as_str() {
        "bbox" => {
            let (x, y) = (load(&a[2]), load(&a[3]));
            let (mut x0, mut y0, mut x1, mut y1) = (u32::MAX, u32::MAX, 0, 0);
            for (px, py, p) in x.enumerate_pixels() {
                let q = y.get_pixel(px, py);
                if (0..3).any(|c| p.0[c].abs_diff(q.0[c]) > 8) {
                    x0 = x0.min(px);
                    y0 = y0.min(py);
                    x1 = x1.max(px);
                    y1 = y1.max(py);
                }
            }
            if x1 < x0 {
                println!("diff bbox empty (images identical)");
                return;
            }
            println!("diff bbox x {x0}..={x1} y {y0}..={y1} (w {}, h {})", x1 + 1 - x0, y1 + 1 - y0);
        }
        "fade" => {
            let (old, new, mid) = (load(&a[2]), load(&a[3]), load(&a[4]));
            let alpha: f32 = a[5].parse().unwrap();
            let (mut sum, mut max, mut n) = (0f64, 0u8, 0f64);
            for ((o, nw), m) in old.pixels().zip(new.pixels()).zip(mid.pixels()) {
                for c in 0..3 {
                    let r = (o.0[c] as f32 * alpha + nw.0[c] as f32 * (1.0 - alpha)).round() as u8;
                    let d = r.abs_diff(m.0[c]);
                    sum += d as f64;
                    max = max.max(d);
                    n += 1.0;
                }
            }
            println!("alpha {alpha:.3}: mean abs err {:.3}/255, max {max}", sum / n);
        }
        _ => panic!("usage"),
    }
}
