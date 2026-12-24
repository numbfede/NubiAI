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
        let cmd = after_wake(&good())?; // the precise model has the last word
        if cmd.is_empty() {
            self.armed = true;
            return Some(Heard::Name);
        }
        Some(Heard::Command(cmd))
    }
}

/// Any microphone rate to 16 kHz.
pub struct Resampler {
    step: f64,
    pos: f64,
    last: f32,
    low: f32,
    k: f32,
}

impl Resampler {
    pub fn new(from: u32) -> Self {
        let step = from as f64 / RATE as f64;
        Resampler { step, pos: 0.0, last: 0.0, low: 0.0, k: if step > 1.0 { (1.6 / step as f32).min(1.0) } else { 1.0 } }
    }
    pub fn feed(&mut self, input: &[f32], out: &mut Vec<f32>) {
        for &v in input {
            self.low += (v - self.low) * self.k; // gentle low-pass against aliasing
            while self.pos < 1.0 {
                out.push(self.last + (self.low - self.last) * self.pos as f32);
                self.pos += self.step;
            }
            self.pos -= 1.0;
            self.last = self.low;
        }
    }
}
