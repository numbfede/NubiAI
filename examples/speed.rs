//! How long the glass takes to draw: `cargo run --release --example speed`
use nubi::ui::{canvas::*, glass::*, mascot::{Mood, Pose}};
fn main() {
    let k = 1.5;
    let (w, h) = (900usize, 840usize);
    let px: Vec<[u8; 4]> = (0..w * h).map(|i| [(i % 251) as u8, (i / w % 253) as u8, 90, 255]).collect();
    let t = std::time::Instant::now();
    let b = Backdrop::new(w, h, 0, 0, px, 18.0);
    println!("backdrop {:?}", t.elapsed());
    let m = Material { light: 0.0, frost: 0.5, accent: Col::hex("#9b5cff"), accent2: Col::hex("#e05cff"), glow: 0.0, time: 0.0 };
    for (name, r) in [("drop", Rect::new(270.0, 40.0, 66.0, 50.0)), ("pill", Rect::new(150.0, 40.0, 260.0, 56.0)), ("settings", Rect::new(80.0, 40.0, 396.0, 432.0))] {
        let mut c = Canvas::new(w, h, k);
        let t = std::time::Instant::now();
        for _ in 0..20 { draw(&mut c, &[Blob { r, rad: 28.0 }, Blob { r: Rect::centered(r.right() + 35.0, r.y + 28.0, 46.0, 46.0), rad: 23.0 }], &b, &m); }
        println!("{name} {:?}", t.elapsed() / 20);
    }
    let mut c = Canvas::new(w, h, k);
    let t = std::time::Instant::now();
    for _ in 0..20 { nubi::ui::mascot::draw(&mut c, Rect::new(90.0, 40.0, 70.0, 70.0), &Pose { mood: Mood::Acting, time: 1.0, since: 1.0, look: (0.0, 0.0), level: 0.0, motion: 1.0, sway: 0.0 }, m.accent, m.accent, m.accent2); }
    println!("mascot {:?}", t.elapsed() / 20);
}
