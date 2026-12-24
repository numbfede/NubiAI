//! Raw RGBA frames of a short tour: `cargo run --release --example film | ffmpeg -f rawvideo -pix_fmt rgba -s 1200x1000 -r 60 -i - film.mp4`
use nubi::{config::Config, strings, ui::{canvas::*, field::Key, glass::Backdrop, island::*, text::Text}};
use std::io::Write;
#[path = "look.rs"]
#[allow(dead_code)]
mod look;
fn main() {
    strings::set_italian(true);
    let (w, h, k) = (1200usize, 1000usize, 2.0f32);
    // a colourful wallpaper with a white page over it, sliding slowly so the glass has something to bend
    let wall = look::wallpaper(w, h, 0);
    let page = look::wallpaper(w * 2, h, 1);
    let mut isl = Island::new(Config::default());
    (isl.has_key, isl.has_claude) = (true, true);
    let (mut c, mut t) = (Canvas::new(w, h, k), Text::new());
    let mut out = std::io::stdout().lock();
    let s = |x: &str| x.to_string();
    let write = "apri Spotify e metti i Queen";
    for f in 0..60 * 19 {
        let at = |sec: f32| f == (sec * 60.0) as usize;
        if at(1.2) { isl.input(In::Move(W / 2.0, EDGE)); }
        if at(2.8) { isl.input(In::Down); isl.input(In::Up); }
        if at(3.4) { isl.input(In::Leave); }
        for (i, ch) in write.chars().enumerate() { if at(4.0 + i as f32 * 0.055) { isl.input(In::Char(ch)); } }
        if at(5.9) { isl.input(In::Key(Key::Enter, false, false)); }
        if at(6.6) { isl.show(View::Busy { text: s("Apro Spotify"), acting: true }); }
        if at(7.9) { isl.show(View::Busy { text: s("Clicco «Queen: Greatest Hits»"), acting: true }); }
        if at(9.4) { isl.show_for(View::Note { text: s("Fatto! Ho messo il Greatest Hits dei Queen."), ok: true }, 2.4); }
        if at(12.4) { isl.show(View::Listen { held: true }); }
        if at(14.2) { isl.show(View::Confirm { text: s("Posso cliccare «Invia»? (Posta)") }); }
        if at(16.2) { isl.show(View::Settings); }
        if at(18.2) { isl.input(In::Key(Key::Esc, false, false)); }
        let sec = f as f32 / 60.0;
        isl.level = 0.05 + 0.05 * (sec * 7.0).sin() * (sec * 3.1).cos();
        let off = (w as f32 * (0.62 + 0.38 * (sec * 0.35).cos())) as usize;
        let mut bg = wall.clone();
        for y in 60..h { for x in off.min(w)..w { bg[y * w + x] = page[y * 2 * w + x - off]; } }
        let back = Backdrop::new(w, h, 0, 0, bg.clone(), 12.0 * k);
        c.clear();
        isl.frame(1.0 / 60.0, &back, &mut c, &mut t);
        for (b, f) in bg.iter_mut().zip(&c.px) { for i in 0..3 { b[i] = (f[i] as u32 + b[i] as u32 * (255 - f[3] as u32) / 255).min(255) as u8; } }
        out.write_all(bg.as_flattened()).unwrap();
    }
}
