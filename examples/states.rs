//! Renders every state of the island over a few backgrounds: `cargo run --example states -- out.png`
use nubi::{config::Config, strings, ui::{canvas::*, glass::Backdrop, island::*, text::Text}};
#[path = "look.rs"]
#[allow(dead_code)]
mod look;
fn main() {
    strings::set_italian(true);
    let k = 1.5f32;
    let (cw, ch) = ((W * k) as usize, (H * k) as usize);
    let s = |x: &str| x.to_string();
    let args: Vec<String> = std::env::args().collect();
    let sets: Vec<(View, usize, f32, Option<(f32, f32)>)> = match args.get(2).map(String::as_str) {
        Some("settings") => (0..3).flat_map(|t| [(View::Settings, t, 1.2, Some((0.0, t as f32)))]).collect(),
        _ => vec![
            (View::Idle, 0, 1.0, None), (View::Idle, 1, 1.0, Some((W / 2.0, EDGE))), (View::Listen { held: false }, 2, 1.0, None),
            (View::Type, 1, 1.2, None), (View::Type, 0, 1.2, None), (View::Type, 2, 1.2, None),
            (View::Busy { text: s("Ci penso"), acting: false }, 0, 1.0, None), (View::Busy { text: s("Clicco «Nuova playlist»"), acting: true }, 1, 1.0, None), (View::Busy { text: s("Apro Spotify"), acting: true }, 2, 0.13, None),
            (View::Confirm { text: s("Vuoi che clicchi «Invia»? È la mail per il professore.") }, 1, 1.0, None), (View::Question { text: s("A quale Luca scrivo, Rossi o Bianchi?") }, 2, 1.0, None), (View::Note { text: s("Fatto! La playlist è pronta, con i tre brani di ieri sera."), ok: true }, 0, 0.45, None),
        ],
    };
    let cols = 3;
    let crop = if args.get(2).is_some() { ch } else { 330 };
    let (w, h) = (cw * cols, crop * sets.len().div_ceil(cols));
    let mut out = vec![[0u8; 4]; w * h];
    let mut text = Text::new();
    for (n, (view, wall, secs, mouse)) in sets.into_iter().enumerate() {
        let bg = look::wallpaper(cw, ch, wall);
        let back = Backdrop::new(cw, ch, 0, 0, bg.clone(), 12.0 * k);
        let mut isl = Island::new(Config::default());
        isl.has_key = wall == 1;
        isl.has_claude = wall != 2;
        let mut c = Canvas::new(cw, ch, k);
        let mut worst = std::time::Duration::ZERO;
        let mut run = |isl: &mut Island, secs: f32, c: &mut Canvas| for _ in 0..(secs * 60.0) as usize { c.clear(); isl.level = 0.07; let t = std::time::Instant::now(); isl.frame(1.0 / 60.0, &back, c, &mut text); worst = worst.max(t.elapsed()); };
        run(&mut isl, 1.0, &mut c);
        isl.show(view.clone());
        if let (Some((x, y)), false) = (mouse, view == View::Settings) { isl.input(In::Move(x, y)); }
        run(&mut isl, secs, &mut c);
        if let (Some((_, t)), View::Settings) = (mouse, &view) {
            isl.input(In::Move(W / 2.0 - 60.0 + t * 90.0, EDGE + 9.0)); isl.input(In::Down); isl.input(In::Up);
            run(&mut isl, 0.8, &mut c); isl.input(In::Leave); run(&mut isl, 0.4, &mut c);
        }
        if view == View::Type && wall == 2 { for ch in "apri".chars() { isl.input(In::Char(ch)); } run(&mut isl, 0.8, &mut c); }
        println!("{n} worst frame {worst:?}");
        let (ox, oy) = ((n % cols) * cw, (n / cols) * crop);
        for y in 0..crop { for x in 0..cw {
            let (b, f) = (bg[y * cw + x], c.px[y * cw + x]);
            let o = &mut out[(oy + y) * w + ox + x];
            for i in 0..3 { o[i] = (f[i] as u32 + b[i] as u32 * (255 - f[3] as u32) / 255).min(255) as u8; }
            o[3] = 255;
        } }
    }
    look::save(args.get(1).map_or("/tmp/states.png", |s| s), w, h, &out);
}
