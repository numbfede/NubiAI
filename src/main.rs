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
    for m in ["small", "large-v3-turbo"] {
        let r = w.load(m, &|_| {});
        for (k, hint) in [("plain", "NUBI".to_string()), ("hint", nubi::voice::hint(true, false)), ("music", nubi::voice::hint(true, true))] {
            let t = std::time::Instant::now();
            out += &format!("{m}/{k}: {:?} {} ms\n", r.clone().and_then(|_| w.hear(m, &audio, &hint)), t.elapsed().as_millis());
        }
    }
    let _ = std::fs::write(format!("{wav}.txt"), out);
}

#[cfg(not(windows))]
fn main() {
    eprintln!("NUBI only runs on Windows 10 and 11. `cargo run --example states` draws the interface anywhere.");
}
