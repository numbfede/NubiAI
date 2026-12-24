#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)]
fn main() {
    if let Some(wav) = std::env::args().skip_while(|a| a != "--transcribe").nth(1) {
        return transcribe(&wav);
    }
    if let Err(e) = nubi::win::app::run() {
        nubi::win::log(&format!("couldn't start: {e}"));
    }
}

/// `NUBI.exe --transcribe file.wav` (16 kHz, mono, 16 bit): checks the speech engine without a microphone.
#[cfg(windows)]
fn transcribe(wav: &str) {
    use nubi::win::audio::Whisper;
    let bytes = std::fs::read(wav).unwrap_or_default();
    let audio: Vec<f32> = bytes.get(44..).unwrap_or_default().chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.0).collect();
    let mut w = Whisper::new("it");
    let mut out = String::new();
    let r = w.load("small", &|_| {});
    let t = std::time::Instant::now();
    let heard = r.and_then(|_| w.request("small", &audio));
    let ms = t.elapsed().as_millis();
    let command = heard.as_deref().ok().and_then(nubi::voice::after_wake).map(|c| nubi::voice::tidy(&c));
    let quick = command.as_deref().and_then(nubi::router::route).map(|a| format!("{:?} {} {}", a.kind, a.keys, if a.name.is_empty() { a.text } else { a.name }));
    out += &format!("heard   {heard:?} ({ms} ms)\ncommand {command:?}\nquick   {quick:?}\n");
    let _ = std::fs::write(format!("{wav}.txt"), out);
}

#[cfg(not(windows))]
fn main() {
    eprintln!("NUBI only runs on Windows 10 and 11. `cargo run --example states` draws the interface anywhere.");
}
