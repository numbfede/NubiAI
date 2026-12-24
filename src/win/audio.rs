//! Microphone and Whisper. Audio is transcribed on this PC and never leaves it.
use crate::strings::tr;
use crate::voice::{about_music, hint, level, merge, once, Bursts, Heard, Resampler, Wake, BLOCK, RATE};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};
use whisper_rs::{FullParams, SamplingStrategy, WhisperContext, WhisperContextParameters, WhisperState};

#[derive(Clone, Debug)]
pub enum Tell {
    /// `auto`: stop by itself when the user goes quiet
    Start { auto: bool },
    Finish,
    Cancel,
    Setup { hands_free: bool, model: String, language: String },
}

#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    Name,
    Text(String),
    Called(String),
    Working,
    Loading(String),
    Nothing,
    Error(String),
}

pub struct Ears {
    pub tx: Sender<Tell>,
    pub level: Arc<AtomicU32>,
}

impl Ears {
    pub fn start(deaf: Arc<AtomicBool>, out: impl Fn(Event) + Send + 'static) -> Ears {
        let (tx, rx) = channel();
        let lv = Arc::new(AtomicU32::new(0));
        let l = lv.clone();
        std::thread::Builder::new().name("ears".into()).spawn(move || Listener::new(rx, l, deaf, Box::new(out)).run()).unwrap();
        Ears { tx, level: lv }
    }
}

/// (file, megabytes) in huggingface.co/ggerganov/whisper.cpp
fn file(model: &str) -> (&'static str, u32) {
    match model {
        "tiny" => ("ggml-tiny-q5_1.bin", 31),
        "base" => ("ggml-base-q5_1.bin", 57),
        "large-v3-turbo" => ("ggml-large-v3-turbo-q5_0.bin", 547),
        _ => ("ggml-small-q5_1.bin", 181),
    }
}

fn good(p: &PathBuf) -> bool {
    let mut b = [0u8; 4];
    std::fs::File::open(p).and_then(|mut f| f.read_exact(&mut b)).is_ok() && &b == b"lmgg"
}

fn fetch(model: &str, tell: &dyn Fn(Event)) -> Result<PathBuf, String> {
    let (name, _) = file(model);
    let dir = crate::config::data_dir().join("models");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let path = dir.join(name);
    if good(&path) {
        return Ok(path);
    }
    let url = format!("https://huggingface.co/ggerganov/whisper.cpp/resolve/main/{name}");
    let http = ureq::AgentBuilder::new().timeout_connect(Duration::from_secs(10)).timeout_read(Duration::from_secs(30)).build();
    let r = http.get(&url).call().or_else(|e| match crate::brain::system_tls() { Some(h) => h.get(&url).call(), None => Err(e) }).map_err(|e| {
        super::log(&format!("download: {e}"));
        tr("non riesco a scaricare il modello vocale, controlla la connessione", "I can't download the speech model, check your connection").to_string()
    })?;
    let total: u64 = r.header("Content-Length").and_then(|s| s.parse().ok()).unwrap_or(0);
    let part = path.with_extension("part");
    let mut f = std::fs::File::create(&part).map_err(|e| e.to_string())?;
    let (mut body, mut buf, mut got, mut said) = (r.into_reader(), vec![0u8; 1 << 16], 0u64, Instant::now() - Duration::from_secs(9));
    loop {
        let n = body.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        f.write_all(&buf[..n]).map_err(|e| e.to_string())?;
        got += n as u64;
        if said.elapsed() > Duration::from_millis(400) {
            said = Instant::now();
            let pc = got * 100 / total.max(1);
            tell(Event::Loading(format!("{} {pc}%", tr("Imparo ad ascoltare, solo questa volta:", "Learning to listen, just this once:"))));
        }
    }
    drop(f);
    if (total > 0 && got != total) || !good(&part) {
        let _ = std::fs::remove_file(&part);
        return Err(tr("il download si è interrotto", "the download was cut short").into());
    }
    std::fs::rename(&part, &path).map_err(|e| e.to_string())?;
    Ok(path)
}

pub struct Whisper {
    loaded: HashMap<String, WhisperState>, // each keeps its model alive
    pub language: String,
}

impl Whisper {
    pub fn new(language: &str) -> Self {
        whisper_rs::install_logging_hooks(); // whisper.cpp is chatty
        Whisper { loaded: HashMap::new(), language: language.into() }
    }
    pub fn load(&mut self, model: &str, tell: &dyn Fn(Event)) -> Result<(), String> {
        if self.loaded.contains_key(model) {
            return Ok(());
        }
        #[cfg(target_arch = "x86_64")]
        if !std::is_x86_feature_detected!("avx2") || !std::is_x86_feature_detected!("fma") {
            return Err(tr("questo processore è troppo vecchio per il riconoscimento vocale", "this processor is too old for speech recognition").into());
        }
        let path = fetch(model, tell)?;
        let c = WhisperContext::new_with_params(&path, WhisperContextParameters::default()).and_then(|c| c.create_state()).map_err(|e| e.to_string())?;
        self.loaded.retain(|k, _| k == "tiny"); // one precise model at a time is enough
        self.loaded.insert(model.into(), c);
        Ok(())
    }
    /// `hint`: names and phrases to expect.
    pub fn hear(&mut self, model: &str, audio: &[f32], hint: &str) -> Result<String, String> {
        let st = self.loaded.get_mut(model).ok_or("model not loaded")?;
        let mut p = FullParams::new(if model == "tiny" { SamplingStrategy::Greedy { best_of: 1 } } else { SamplingStrategy::BeamSearch { beam_size: 5, patience: -1.0 } });
        let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
        p.set_n_threads((threads / 2).clamp(2, 8) as i32);
        p.set_language(Some(&self.language));
        p.set_initial_prompt(hint);
        p.set_no_context(true);
        p.set_no_timestamps(true);
        p.set_single_segment(true);
        p.set_suppress_blank(true);
        p.set_suppress_nst(true);
        p.set_temperature_inc(0.0);
        p.set_print_progress(false);
        p.set_print_realtime(false);
        p.set_print_special(false);
        p.set_print_timestamps(false);
        // Whisper normally thinks about 30 seconds of sound even for a 2-second request.
        let seconds = audio.len() as f32 / RATE as f32;
        // Too short a window costs accuracy, so the precise models get some room.
        let room = if model == "tiny" { 128 } else { 256 };
        p.set_audio_ctx(((seconds * 50.0) as i32 + room).clamp(384, 1500));
        // it refuses clips shorter than a second
        let mut clip = audio.to_vec();
        clip.resize(clip.len().max(RATE + RATE / 5), 0.0);
        st.full(p, &clip).map_err(|e| e.to_string())?;
        let mut s = String::new();
        for seg in st.as_iter() {
            if seg.no_speech_probability() < 0.6 {
                s += &seg.to_str_lossy().map_err(|e| e.to_string())?;
            }
        }
        // sounds come back as [music] or (applause)
        let s = once(&s);
        Ok(if s.starts_with(['[', '(', '*', '♪']) { String::new() } else { s })
    }

    /// A whole request: requests about music get a second listen, with artists in mind.
    pub fn request(&mut self, model: &str, audio: &[f32]) -> Result<String, String> {
        let it = self.language == "it";
        let first = self.hear(model, audio, &hint(it, false))?;
        // "pausa" or "next song" need no names: only looking for a song is worth a second listen
        let known = crate::router::route(&crate::voice::command(&first).unwrap_or_else(|| crate::voice::tidy(&first)));
        if !about_music(&first) || known.is_some_and(|a| a.keys != "song") {
            return Ok(first);
        }
        let second = self.hear(model, audio, &hint(it, true))?;
        Ok(merge(&first, &second))
    }
}

enum Mode {
    Wait,
    /// `ending`: the key was released; the last syllable is still on its way
    Record { auto: bool, since: Instant, ending: Option<Instant> },
}

struct Listener {
    rx: Receiver<Tell>,
    level: Arc<AtomicU32>,
    deaf: Arc<AtomicBool>,
    out: Box<dyn Fn(Event) + Send>,
    whisper: Whisper,
    model: String,
    hands_free: bool,
    mode: Mode,
    clip: Vec<f32>,
    /// the last moments before anybody asked: people start talking while they press the key
    ring: std::collections::VecDeque<f32>,
    bursts: Bursts,
    wake: Wake,
    armed_at: Instant,
    broken: Option<Instant>,
}

impl Listener {
    fn new(rx: Receiver<Tell>, level: Arc<AtomicU32>, deaf: Arc<AtomicBool>, out: Box<dyn Fn(Event) + Send>) -> Self {
        Listener { rx, level, deaf, out, whisper: Whisper::new("en"), model: "small".into(), hands_free: false, mode: Mode::Wait, clip: vec![], ring: Default::default(), bursts: Bursts::new(0.85), wake: Wake::default(), armed_at: Instant::now(), broken: None }
    }

    fn microphone(tx: Sender<Vec<f32>>) -> Result<(cpal::Stream, Resampler), String> {
        let dev = cpal::default_host().default_input_device().ok_or(tr("nessun microfono trovato", "no microphone found"))?;
        let cfg = dev.default_input_config().map_err(|e| e.to_string())?;
        let ch = cfg.channels().max(1) as usize;
        let bad = |e| super::log(&format!("microphone: {e}"));
        let mix = move |v: Vec<f32>| { let _ = tx.send(v.chunks(ch).map(|c| c.iter().sum::<f32>() / ch as f32).collect()); };
        let sc: cpal::StreamConfig = cfg.config();
        let s = match cfg.sample_format() {
            cpal::SampleFormat::F32 => dev.build_input_stream(&sc, move |d: &[f32], _: &_| mix(d.to_vec()), bad, None),
            cpal::SampleFormat::I16 => dev.build_input_stream(&sc, move |d: &[i16], _: &_| mix(d.iter().map(|v| *v as f32 / 32768.0).collect()), bad, None),
            cpal::SampleFormat::I32 => dev.build_input_stream(&sc, move |d: &[i32], _: &_| mix(d.iter().map(|v| *v as f32 / 2147483648.0).collect()), bad, None),
            f => return Err(format!("unsupported microphone format {f:?}")),
        }.map_err(|e| e.to_string())?;
        s.play().map_err(|e| e.to_string())?;
        Ok((s, Resampler::new(cfg.sample_rate().0)))
    }

    fn run(mut self) {
        let mut mic: Option<(cpal::Stream, Resampler, Receiver<Vec<f32>>)> = None;
        let mut raw: Vec<f32> = vec![];
        loop {
            // ---- orders
            loop {
                let t = if mic.is_some() { self.rx.try_recv().map_err(|e| matches!(e, std::sync::mpsc::TryRecvError::Disconnected)) } else {
                    self.rx.recv_timeout(Duration::from_millis(300)).map_err(|e| e == RecvTimeoutError::Disconnected)
                };
                match t {
                    Ok(t) => self.obey(t),
                    Err(true) => return,
                    Err(false) => break,
                }
                if mic.is_none() && self.wants_mic() {
                    break;
                }
            }
            // ---- the microphone is only open when something needs it
            if self.wants_mic() && mic.is_none() {
                let (tx, rx) = channel();
                match Self::microphone(tx) {
                    Ok((s, r)) => {
                        mic = Some((s, r, rx));
                        self.broken = None;
                    }
                    Err(e) => {
                        if !matches!(self.mode, Mode::Wait) || self.broken.is_none() {
                            (self.out)(Event::Error(format!("{} {e}", tr("Non riesco a usare il microfono:", "I can't use the microphone:"))));
                        }
                        self.mode = Mode::Wait;
                        self.broken = Some(Instant::now());
                    }
                }
            } else if !self.wants_mic() && mic.is_some() {
                mic = None;
                raw.clear();
                self.level.store(0, Ordering::Relaxed);
            }
            let Some((_, res, rx)) = &mut mic else { continue };
            if let Ok(v) = rx.recv_timeout(Duration::from_millis(40)) {
                res.feed(&v, &mut raw);
            }
            while raw.len() >= BLOCK {
                let b: Vec<f32> = raw.drain(..BLOCK).collect();
                self.block(&b);
            }
        }
    }

    fn wants_mic(&self) -> bool {
        let retry = self.broken.is_none_or(|t| t.elapsed() > Duration::from_secs(20));
        !matches!(self.mode, Mode::Wait) || (self.hands_free && retry)
    }

    fn obey(&mut self, t: Tell) {
        match t {
            Tell::Setup { hands_free, model, language } => {
                self.whisper.language = language;
                self.model = model;
                if hands_free && !self.hands_free {
                    if let Err(e) = self.whisper.load("tiny", &|_| {}) {
                        super::log(&format!("wake word: {e}"));
                        self.hands_free = false;
                        return (self.out)(Event::Error(format!("{} {e}", tr("Per ora non sento «NUBI»:", "I can't hear \"NUBI\" for now:"))));
                    }
                }
                self.hands_free = hands_free;
                self.bursts.reset();
            }
            Tell::Start { auto } => {
                self.clip = self.ring.drain(..).collect();
                self.bursts.reset();
                self.wake.disarm();
                self.broken = None;
                self.mode = Mode::Record { auto, since: Instant::now(), ending: None };
            }
            Tell::Finish if matches!(self.mode, Mode::Record { .. }) => {
                if let Mode::Record { ending, .. } = &mut self.mode {
                    *ending = Some(Instant::now());
                }
            }
            _ => {
                self.mode = Mode::Wait;
                self.clip.clear();
            }
        }
    }

    fn precise(&mut self, audio: &[f32]) -> String {
        let model = self.model.clone();
        if let Err(e) = self.whisper.load(&model, &self.out) {
            super::log(&format!("speech model: {e}"));
            (self.out)(Event::Error(format!("{} {e}", tr("Riconoscimento vocale non disponibile:", "Speech recognition isn't available:"))));
            return String::new();
        }
        self.whisper.request(&model, audio).unwrap_or_else(|e| {
            super::log(&format!("whisper: {e}"));
            String::new()
        })
    }

    fn finish(&mut self) {
        self.mode = Mode::Wait;
        self.level.store(0, Ordering::Relaxed);
        let clip = std::mem::take(&mut self.clip);
        self.bursts.reset();
        let peak = clip.iter().fold(0f32, |m, v| m.max(v.abs()));
        if clip.len() < RATE / 3 || peak < 0.004 {
            return (self.out)(Event::Nothing);
        }
        (self.out)(Event::Working);
        let s = self.precise(&clip);
        (self.out)(if s.is_empty() { Event::Nothing } else { Event::Text(s) });
    }

    fn block(&mut self, b: &[f32]) {
        match self.mode {
            Mode::Record { auto, since, ending } => {
                self.level.store(level(b).to_bits(), Ordering::Relaxed);
                self.clip.extend_from_slice(b);
                let quiet = self.bursts.feed(b).is_some();
                if auto && (quiet || (since.elapsed() > Duration::from_secs(7) && !self.bursts.speaking())) || since.elapsed() > Duration::from_secs(60) || ending.is_some_and(|t| t.elapsed() > Duration::from_millis(280)) {
                    self.finish();
                }
            }
            Mode::Wait if self.hands_free => {
                self.ring.extend(b);
                let extra = self.ring.len().saturating_sub(RATE * 2 / 5);
                self.ring.drain(..extra);
                if self.deaf.load(Ordering::Relaxed) {
                    return self.bursts.reset(); // NUBI is speaking
                }
                if self.wake.armed() {
                    self.level.store(level(b).to_bits(), Ordering::Relaxed);
                    if self.armed_at.elapsed() > Duration::from_secs(7) && !self.bursts.speaking() {
                        self.wake.disarm();
                        (self.out)(Event::Nothing);
                    }
                }
                let Some(audio) = self.bursts.feed(b) else { return };
                let mut wake = std::mem::take(&mut self.wake);
                let quick = if wake.armed() { String::new() } else { self.whisper.hear("tiny", &audio, "NUBI").unwrap_or_default() };
                let heard = wake.hear(|| quick, || self.precise(&audio));
                self.wake = wake;
                match heard {
                    Some(Heard::Name) => {
                        self.armed_at = Instant::now();
                        (self.out)(Event::Name);
                    }
                    Some(Heard::Command(c)) => (self.out)(Event::Called(c)),
                    None => {}
                }
            }
            Mode::Wait => {}
        }
    }
}
