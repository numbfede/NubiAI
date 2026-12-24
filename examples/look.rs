use nubi::ui::{canvas::*, glass::*, icons::{self, Icon}, mascot::{self, Mood, Pose}, text::{Face, Text}};
pub fn wallpaper(w: usize, h: usize, kind: usize) -> Vec<[u8; 4]> {
    (0..w * h).map(|i| {
        let (x, y) = ((i % w) as f32 / w as f32, (i / w) as f32 / h as f32);
        let c = match kind {
            0 => { let a = ((x * 5.0 + (y * 6.0).sin()).sin() + 1.0) / 2.0; let b = ((y * 7.0 - x * 3.0).cos() + 1.0) / 2.0; [40.0 + 190.0 * a, 40.0 + 90.0 * b, 120.0 + 120.0 * (1.0 - a)] }
            1 => { let line = ((y * h as f32) % 22.0) < 9.0 && ((x * w as f32 + ((y * h as f32) as i32 / 22) as f32 * 37.0) % 90.0) < 66.0; if line { [60.0, 62.0, 70.0] } else { [250.0, 250.0, 252.0] } }
            _ => { let line = ((y * h as f32) % 22.0) < 8.0 && ((x * w as f32 + ((y * h as f32) as i32 / 22) as f32 * 53.0) % 120.0) < 80.0; if line { [120.0, 200.0, 160.0] } else { [22.0, 24.0, 32.0] } }
        };
        [c[0] as u8, c[1] as u8, c[2] as u8, 255]
    }).collect()
}
pub fn save(path: &str, w: usize, h: usize, px: &[[u8; 4]]) {
    let mut e = png::Encoder::new(std::fs::File::create(path).unwrap(), w as u32, h as u32);
    e.set_color(png::ColorType::Rgba);
    e.write_header().unwrap().write_image_data(px.as_flattened()).unwrap();
}
fn main() {
    let (w, h, k) = (1200usize, 900usize, 2.0f32);
    let mut out = vec![[0u8; 4]; w * h];
    let mut text = Text::new();
    for n in 0..3 {
        let (sh, yo) = (h / 3, n * h / 3);
        let wall = wallpaper(w, sh, n);
        let t = std::time::Instant::now();
        let back = Backdrop::new(w, sh, 0, 0, wall.clone(), 14.0);
        let t1 = t.elapsed();
        let mut c = Canvas::new(w, sh, k);
        let light = if back.luma > 0.55 { 1.0 } else { 0.0 };
        let m = Material { light, frost: 0.45, accent: Col::hex("#9b5cff"), accent2: Col::hex("#e05cff"), glow: if n == 0 { 1.0 } else { 0.0 }, time: 0.6 };
        let blobs = [Blob { r: Rect::new(30.0, 50.0, 330.0, 60.0), rad: 30.0 }, Blob { r: Rect::centered(388.0 + n as f32 * 9.0, 80.0, 48.0, 48.0), rad: 24.0 }, Blob { r: Rect::new(480.0, 30.0, 100.0, 100.0), rad: 26.0 }];
        let t = std::time::Instant::now();
        draw(&mut c, &blobs, &back, &m);
        println!("backdrop {t1:?} glass {:?}", t.elapsed());
        let ink = if light > 0.5 { Col::hex("#17101f") } else { Col::WHITE };
        text.draw(&mut c, "Clicco «Nuova playlist»", 108.0, 80.0, 15.0, Face::Medium, ink, f32::INFINITY);
        icons::draw(&mut c, [Icon::Close, Icon::Mic, Icon::Sliders][n], 388.0 + n as f32 * 9.0, 80.0, 20.0, ink);
        let t = std::time::Instant::now();
        let moods = [Mood::Acting, Mood::Listening, Mood::Thinking];
        let pose = |mood, i: usize| Pose { mood, time: 1.2 + i as f32 * 0.31, since: 0.3 + i as f32 * 0.4, look: (0.4, 0.2), level: 0.02, motion: 1.0, sway: 0.0 };
        mascot::draw(&mut c, Rect::new(24.0, 28.0, 80.0, 80.0), &pose(moods[n], n), Col::hex("#a06bff"), Col::hex("#1a1224"), Col::hex("#e05cff"));
        println!("mascot {:?}", t.elapsed());
        let moods2 = [Mood::Happy, Mood::Sad, Mood::Sleeping];
        mascot::draw(&mut c, Rect::new(470.0, 10.0, 125.0, 125.0), &pose(moods2[n], n), Col::hex("#a06bff"), Col::hex("#1a1224"), Col::hex("#e05cff"));
        for i in 0..w * sh {
            let (b, f) = (wall[i], c.px[i]);
            let a = 255 - f[3] as u32;
            for ch in 0..3 { out[yo * w + i][ch] = (f[ch] as u32 + b[ch] as u32 * a / 255).min(255) as u8; }
            out[yo * w + i][3] = 255;
        }
    }
    save("/tmp/look.png", w, h, &out);
}
