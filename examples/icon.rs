//! Writes assets/nubi.ico from the same drawing code as the app.
use nubi::ui::{canvas::*, mascot::*};
fn main() {
    let sizes = [16usize, 24, 32, 48, 64, 128, 256];
    let pngs: Vec<Vec<u8>> = sizes.iter().map(|&n| {
        let over = if n < 64 { 4 } else { 1 };
        let big = n * over;
        let mut c = Canvas::new(big, big, 1.0);
        let s = big as f32;
        draw(&mut c, Rect::new(-0.07 * s, -0.085 * s, 1.14 * s, 1.14 * s), &Pose { mood: Mood::Idle, time: 1.0, since: 9.0, look: (0.0, 0.0), level: 0.0, motion: 0.0, sway: 0.0 }, Col::hex("#a06bff"), Col::hex("#1a1224"), Col::hex("#e05cff"));
        let mut px = vec![];
        for y in 0..n { for x in 0..n {
            let mut a = [0u32; 4];
            for j in 0..over { for i in 0..over { for ch in 0..4 { a[ch] += c.px[(y * over + j) * big + x * over + i][ch] as u32; } } }
            let al = a[3].max(1);
            px.extend([0, 1, 2].map(|i| (a[i] * 255 / al).min(255) as u8));
            px.push((a[3] / (over * over) as u32) as u8);
        } }
        let mut v = vec![];
        let mut e = png::Encoder::new(&mut v, n as u32, n as u32);
        e.set_color(png::ColorType::Rgba);
        e.write_header().unwrap().write_image_data(&px).unwrap();
        v
    }).collect();
    let mut ico = vec![0, 0, 1, 0, sizes.len() as u8, 0];
    let mut at = 6 + 16 * sizes.len();
    for (n, p) in sizes.iter().zip(&pngs) {
        ico.extend([*n as u8, *n as u8, 0, 0, 1, 0, 32, 0]);
        ico.extend((p.len() as u32).to_le_bytes());
        ico.extend((at as u32).to_le_bytes());
        at += p.len();
    }
    pngs.iter().for_each(|p| ico.extend(p));
    std::fs::write("assets/nubi.ico", ico).unwrap();
}
