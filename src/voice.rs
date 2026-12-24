//! Finding speech, and the name "NUBI", in a stream of audio. Nothing here touches a microphone.
use regex::Regex;
use std::collections::VecDeque;
use std::sync::LazyLock;

pub const RATE: usize = 16_000;
pub const BLOCK: usize = 800; // 50 ms

// What Whisper writes when somebody says "NUBI".
static WAKE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?is)^\W*(?:(?:ehi|ei|hey|ok|okay|ciao)\W+)?(?:n[uo]{1,2}b{1,2}(?:i|y|ie|e)|new ?b(?:ie|y)|mubi)\b[\s,.!?:;…-]*(.*)$").unwrap()
});

/// The command after the wake word ("" if there is only the name), or None without it.
pub fn after_wake(text: &str) -> Option<String> {
    WAKE.captures(text.trim()).map(|m| m[1].trim().to_string())
}

/// "Nuvi, apri..." once the quick model is already sure that it was the name.
fn after_almost(text: &str) -> Option<String> {
    let t = text.trim();
    let (first, rest) = t.split_once(|c: char| !c.is_alphanumeric()).unwrap_or((t, ""));
    let w = first.to_lowercase();
    let n = w.chars().count();
    let same = w.chars().zip("nubi".chars()).filter(|(a, b)| a == b).count();
    (((3..=6).contains(&n) && same >= 2) || (n <= 8 && w.contains("nubi"))).then(|| rest.trim_start_matches(|c: char| !c.is_alphanumeric()).trim().to_string())
}

pub fn level(a: &[f32]) -> f32 {
    if a.is_empty() { 0.0 } else { (a.iter().map(|v| v * v).sum::<f32>() / a.len() as f32).sqrt() }
}

/// Cuts audio into stretches of speech, following the room's noise.
pub struct Bursts {
    noise: f32,
    quiet_blocks: usize,
    pre: VecDeque<Vec<f32>>,
    now: Vec<f32>,
    quiet: usize,
    loud: usize,
    count: usize,
}

const LONGEST: usize = 14 * RATE / BLOCK;

impl Bursts {
    pub fn new(silence: f32) -> Self {
        Bursts { noise: 0.004, quiet_blocks: (silence * RATE as f32 / BLOCK as f32) as usize, pre: VecDeque::new(), now: vec![], quiet: 0, loud: 0, count: 0 }
    }
    pub fn reset(&mut self) {
        self.pre.clear();
        self.now.clear();
        (self.quiet, self.loud, self.count) = (0, 0, 0);
    }
    pub fn speaking(&self) -> bool {
        self.loud >= 5
    }
    pub fn feed(&mut self, block: &[f32]) -> Option<Vec<f32>> {
        let v = level(block);
        let speech = v > (self.noise * 2.8).max(0.006);
        if self.count == 0 {
            if !speech {
                self.noise += (v - self.noise) * 0.05;
                self.pre.push_back(block.to_vec());
                if self.pre.len() > 8 {
                    self.pre.pop_front();
                }
                return None;
            }
            self.now = self.pre.drain(..).flatten().collect();
        }
        self.now.extend_from_slice(block);
        self.count += 1;
        self.loud += speech as usize;
        self.quiet = if speech { 0 } else { self.quiet + 1 };
        let full = self.count >= LONGEST;
        if self.quiet < self.quiet_blocks && !full {
            return None;
        }
        let out = (self.loud >= 5).then(|| std::mem::take(&mut self.now)); // clicks and coughs are shorter
        if full {
            self.noise += (v - self.noise) * 0.6; // steady noise, like a fan: get used to it
        }
        self.reset();
        out
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Heard {
    /// just "NUBI?": now it listens for the request
    Name,
    Command(String),
}

/// Decides what a stretch of speech means. `quick` is a small model, `good` the precise one.
#[derive(Default)]
pub struct Wake {
    armed: bool,
}

impl Wake {
    pub fn armed(&self) -> bool {
        self.armed
    }
    pub fn disarm(&mut self) {
        self.armed = false;
    }
    pub fn hear(&mut self, quick: impl FnOnce() -> String, good: impl FnOnce() -> String) -> Option<Heard> {
        if std::mem::take(&mut self.armed) {
            let s = good();
            return (!s.is_empty()).then(|| Heard::Command(after_wake(&s).unwrap_or(s)));
        }
        after_wake(&quick())?;
        let good = good();
        // the precise model has the last word, but it may spell the name in its own way
        let cmd = after_wake(&good).or_else(|| after_almost(&good))?;
        if cmd.is_empty() {
            self.armed = true;
            return Some(Heard::Name);
        }
        Some(Heard::Command(cmd))
    }
}

/// Any microphone rate to 16 kHz, with a proper filter: whatever is above 8 kHz would otherwise fold back into the
/// speech, right where "s", "f" and "t" live.
pub struct Resampler {
    step: f64,
    pos: f64,
    taps: usize,
    /// one row of weights for each fraction of a sample
    table: Vec<f32>,
    hist: Vec<f32>,
}
const PHASES: usize = 128;

impl Resampler {
    pub fn new(from: u32) -> Self {
        let step = from as f64 / RATE as f64;
        let cut = 0.94 / step.max(1.0); // of half the input rate
        let half = (20.0 * step.max(1.0)).ceil() as usize;
        let taps = half * 2;
        let mut table = Vec::with_capacity(PHASES * taps);
        for p in 0..PHASES {
            let f = p as f64 / PHASES as f64;
            let row: Vec<f64> = (0..taps).map(|i| {
                let x = i as f64 - (half as f64 - 1.0) - f;
                let a = std::f64::consts::PI * x * cut;
                let sinc = if x.abs() < 1e-9 { 1.0 } else { a.sin() / a };
                let w = (std::f64::consts::PI * x / (2.0 * half as f64)).cos().max(0.0);
                sinc * w * w
            }).collect();
            let sum: f64 = row.iter().sum();
            table.extend(row.iter().map(|v| (v / sum) as f32));
        }
        Resampler { step, pos: 0.0, taps, table, hist: vec![0.0; half - 1] }
    }
    pub fn feed(&mut self, input: &[f32], out: &mut Vec<f32>) {
        self.hist.extend_from_slice(input);
        while self.pos as usize + self.taps <= self.hist.len() {
            let i = self.pos as usize;
            let row = ((self.pos - i as f64) * PHASES as f64) as usize * self.taps;
            out.push(self.hist[i..i + self.taps].iter().zip(&self.table[row..row + self.taps]).map(|(a, b)| a * b).sum());
            self.pos += self.step;
        }
        let used = (self.pos as usize).min(self.hist.len());
        self.hist.drain(..used);
        self.pos -= used as f64;
    }
}

// ------------------------------------------------------------------ words worth expecting

/// Names of open apps and artists that were played on this PC. They only help the speech model spell them right.
pub static HINTS: std::sync::Mutex<(Vec<String>, Vec<String>)> = std::sync::Mutex::new((vec![], vec![]));

/// A request about music deserves a second listen with artists in mind.
pub fn about_music(s: &str) -> bool {
    static M: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\b(?:\w{0,3}produ\w*|suona\w*|ascolta\w*|sentire|canzon\w*|brano|album|playlist|spotif\w*|spotyf\w*|play|song|music\w*)\b").unwrap());
    M.is_match(s)
}

/// What the speech model should have in mind: the way requests sound, and the names in them.
pub fn hint(italian: bool, music: bool) -> String {
    let h = HINTS.lock().unwrap();
    let join = |v: &[String], n: usize| v.iter().take(n).cloned().collect::<Vec<_>>().join(", ");
    if music {
        let known = if italian { "tha Supreme, Salmo, Sfera Ebbasta, Marracash, Geolier, Lazza, Blanco, Mahmood, Pinguini Tattici Nucleari, Queen, The Weeknd, Drake, Travis Scott, Eminem" } else {
            "The Weeknd, Queen, Drake, Taylor Swift, Travis Scott, Eminem, Kendrick Lamar, Billie Eilish, Arctic Monkeys" };
        let own = join(&h.1, 25);
        return if italian { format!("NUBI, riproduci una canzone su Spotify. Artisti: {own}{}{known}.", if own.is_empty() { "" } else { ", " }) } else {
            format!("NUBI, play a song on Spotify. Artists: {own}{}{known}.", if own.is_empty() { "" } else { ", " }) };
    }
    let apps = join(&h.0, 10);
    let apps = if apps.is_empty() { "Spotify, Discord, YouTube, WhatsApp".into() } else { apps };
    if italian { format!("NUBI, apri Spotify. NUBI, riproduci una canzone. NUBI, alza il volume. NUBI, metti in pausa. App: {apps}.") } else { format!("NUBI, open Spotify. NUBI, play a song. NUBI, turn the volume up. NUBI, pause. Apps: {apps}.") }
}

/// Two listens of the same request: the plain one is better at titles, the one with artists in mind at artists.
pub fn merge(first: &str, music: &str) -> String {
    if !about_music(music) || music.len() * 2 < first.len() || music.len() > first.len() * 2 {
        return first.into(); // with a list of names in mind it can also drift away
    }
    let cut = |s: &str| [" di ", " dei ", " degli ", " by "].iter().filter_map(|d| s.to_lowercase().rfind(d).map(|i| (i, d.len()))).max();
    // lowercase can change lengths in some alphabets: then leave it alone
    match (cut(first), cut(music)) {
        (Some((a, _)), Some((b, _))) if first.is_char_boundary(a) && music.is_char_boundary(b) => format!("{}{}", &first[..a], &music[b..]),
        _ => music.into(),
    }
}

/// The speech model sometimes says the same sentence twice.
pub fn once(s: &str) -> String {
    let s = s.trim();
    let parts: Vec<&str> = s.split_inclusive(['.', '!', '?']).map(str::trim).filter(|p| !p.is_empty()).collect();
    let bare = |p: &str| p.trim_matches(|c: char| !c.is_alphanumeric()).to_lowercase();
    if parts.len() > 1 && parts.iter().all(|p| bare(p) == bare(parts[0])) {
        return parts[0].into();
    }
    // without punctuation: "nubi apri spotify nubi apri spotify"
    let w: Vec<&str> = s.split_whitespace().collect();
    for n in (2..=w.len() / 2).filter(|n| w.len() % n == 0) {
        if w.chunks(n).all(|c| c.iter().map(|x| bare(x)).eq(w[..n].iter().map(|x| bare(x)))) {
            return w[..n].join(" ");
        }
    }
    s.into()
}

/// Italian commands the speech model likes to glue together or bend: "mettila canzone", "mette in pausa", "api il blocco notte".
pub fn tidy(s: &str) -> String {
    static R: LazyLock<Vec<(Regex, &'static str)>> = LazyLock::new(|| {
        [(r"(?i)^met+il+a (canzone|musica|traccia)\b", "metti la $1"), (r"(?i)^met+(?:i|e|a|in|i in|e in|a in) pau[sz]a\b", "metti in pausa"), (r"(?i)^(?:api|apr[eo]|avri|abri|atri|atre) (il|la|lo|i|le|l'|\p{Lu})", "apri $1"),
            (r"(?i)^(?:\p{L}{1,3} ?)?produc[ie]{1,2} ", "riproduci "), (r"(?i)^(?:\p{L}{1,3} ?)?produc[ie](\p{L}{3,}) ", "riproduci $1 "), (r"(?i)^(?:al[sz]a|al[sz]o|as[cs][ea]|a?r?azza) il volume\b", "alza il volume"), (r"(?i)\bcanzone di primo\b", "canzone di prima"), (r"(?i)^app? (\p{Lu})", "apri $1"), (r"(?i)^riproduc[ie](\p{L}{3,}) ", "riproduci $1 "), (r"(?i)\bscrivia ", "scrivi a "), (r"(?i)\bscrive a ", "scrivi a "), (r"(?i)\bblocco ?not+e\b", "blocco note"),
            (r"(?i)^manda(?:r| a)?vanti\b", "manda avanti"), (r"(?i)\bspot+[iy]f[iy]\b", "Spotify")]
            .map(|(a, b)| (Regex::new(a).unwrap(), b)).into()
    });
    let mut s = s.trim().to_string();
    for (r, to) in R.iter() {
        s = r.replace(&s, *to).into_owned();
    }
    verbs(&s)
}

/// "Prassima canzone", "apri Spotify, meti i Queen": a verb that is one letter off, where a verb is expected.
fn verbs(s: &str) -> String {
    const WANTED: [&str; 15] = ["apri", "riproduci", "metti", "manda", "salta", "alza", "abbassa", "cerca", "scrivi", "chiudi", "prossima", "ferma", "torna", "riprendi", "fammi"];
    // words that are fine as they are, and too close to one of the above
    const FINE: [&str; 21] = ["salva", "porta", "forma", "firma", "conta", "crea", "copia", "alta", "alzo", "cerco", "metto", "manca", "banda", "terna", "torno", "april", "cerchi", "carica", "leggi", "aria", "alba"];
    let one_off = |a: &str, b: &str| {
        let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
        let head = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
        let tail = a.iter().rev().zip(b.iter().rev()).take_while(|(x, y)| x == y).count();
        a.len().abs_diff(b.len()) <= 1 && head + tail + 1 >= a.len().max(b.len())
    };
    let mut start = true;
    s.split(' ').map(|w| {
        let bare = w.trim_matches(|c: char| !c.is_alphanumeric());
        let low = bare.to_lowercase();
        let fix = (start && low.chars().count() >= 4 && !WANTED.contains(&low.as_str()) && !FINE.contains(&low.as_str())).then(|| WANTED.iter().find(|v| one_off(&low, v))).flatten();
        start = w.ends_with(',') || matches!(low.as_str(), "e" | "poi");
        match fix { Some(v) => w.replace(bare, v), None => w.to_string() }
    }).collect::<Vec<_>>().join(" ")
}

/// The request in what was heard after the name, mended; None when the name isn't there.
pub fn command(heard: &str) -> Option<String> {
    after_wake(heard).or_else(|| after_almost(heard)).map(|c| tidy(&c))
}
