//! The drop of glass NUBI lives in. Everything grows out of it and goes back into it.
use super::canvas::{Canvas, Col, Rect};
use super::field::{Field, Key};
use super::glass::{self, Backdrop, Blob, Material};
use super::icons::{self, Icon};
use super::mascot::{self, Mood, Pose};
use super::spring::Spring;
use super::text::{Face, Text};
use crate::config::Config;
use crate::strings::tr;
use std::collections::HashMap;

pub const W: f32 = 600.0;
pub const H: f32 = 560.0;
/// Room above the drop when NUBI is at the top of the screen (and below it when at the bottom).
pub const EDGE: f32 = 64.0;

#[derive(Clone, PartialEq, Debug)]
pub enum View {
    Idle,
    Type,
    /// `held`: the talk key is down, so there is nothing to click
    Listen { held: bool },
    Busy { text: String, acting: bool },
    Confirm { text: String },
    Question { text: String },
    Note { text: String, ok: bool },
    Settings,
}

#[derive(Clone, PartialEq, Debug)]
pub enum In {
    Move(f32, f32),
    Leave,
    Down,
    Up,
    Char(char),
    Key(Key, bool, bool),
    Paste(String),
    SelectAll,
    Copy(bool),
}

#[derive(Clone, PartialEq, Debug)]
pub enum Out {
    Submit(String),
    Talk,
    TalkEnd,
    TalkCancel,
    Stop,
    Answer(bool),
    Reply(String),
    /// settings changed; true when the change is finished and worth saving
    Changed(bool),
    SaveKey(String),
    OpenUrl(&'static str),
    Copy(String),
    Drag(f32, f32),
    DragEnd,
    Focus(bool),
    Quit,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Pace {
    /// every display frame
    Full,
    /// breathing and blinking
    Calm,
    /// asleep
    Slow,
}

struct Drop {
    icon: Icon,
    x: Spring,
    y: Spring,
    r: Spring,
}

#[derive(Clone, Copy, PartialEq)]
enum Tab {
    Look,
    Brain,
    Voice,
}

pub struct Island {
    pub cfg: Config,
    pub view: View,
    pub level: f32,
    pub has_key: bool,
    pub has_claude: bool,
    /// how the last check of the key went: None while checking
    pub key_check: Option<Option<Result<String, String>>>,
    /// part of the canvas that is on screen
    pub visible: Rect,
    /// centre of the resting drop
    pub anchor: (f32, f32),
    pub upward: bool,
    pub history: Vec<String>,
    /// where the user is looking, for NUBI's eyes; -1..1
    pub look: (f32, f32),

    time: f32,
    view_since: f32,
    idle_since: f32,
    hide_at: f32,
    main: [Spring; 5], // cx, cy, w, h, corner
    drops: Vec<Drop>,
    light: Spring,
    glow: Spring,
    sway: Spring,
    face_x: Spring,
    face_y: Spring,
    face_s: Spring,
    levels: [f32; 3],
    field: Field,
    key_field: Field,
    in_key: bool,
    pick: usize,
    tab: Tab,
    part: usize,
    mouse: Option<(f32, f32)>,
    down: bool,
    pressed: bool,
    released: bool,
    press_at: (f32, f32),
    dragging: bool,
    hover_since: f32,
    hover: bool,
    left_at: f32,
    active: u32,
    anim: HashMap<u32, Spring>,
    out: Vec<Out>,
    blobs: Vec<Blob>,
    /// the last glass drawn, reused while nothing about it changes
    glass: (Vec<f32>, Vec<[u8; 4]>),
    moving: bool,
    mood: Mood,
    mood_since: f32,
}

const GAP: f32 = 12.0;
const DROP: f32 = 23.0;

pub const THEMES: [(&str, &str, &str); 5] = [
    ("#9b5cff", "#e05cff", "#a06bff"), // violet, then the other accents of numbfede.com
    ("#ffab2e", "#ff6a3d", "#ffb84d"),
    ("#22c98a", "#7be05a", "#3fd39c"),
    ("#22b8e6", "#5b7bff", "#46c2ee"),
    ("#f0385f", "#ff7a5c", "#f7557a"),
];

/// What a frame needs from outside, and helpers for small controls.
struct Ui<'a> {
    c: &'a mut Canvas,
    t: &'a mut Text,
    ink: Col,
    accent: Col,
    accent2: Col,
    light: f32,
    mouse: Option<(f32, f32)>,
    down: bool,
    pressed: bool,
    released: bool,
    press_at: (f32, f32),
    active: &'a mut u32,
    anim: &'a mut HashMap<u32, Spring>,
    dt: f32,
    moving: bool,
}

impl Ui<'_> {
    fn hot(&self, r: &Rect) -> bool {
        self.mouse.is_some_and(|m| r.has(m))
    }
    fn click(&self, r: &Rect) -> bool {
        self.released && self.hot(r) && r.has(self.press_at)
    }
    fn ease(&mut self, id: u32, goal: f32, speed: f32) -> f32 {
        let s = self.anim.entry(id).or_insert_with(|| Spring::at(goal));
        s.goal = goal;
        s.step(self.dt, speed, 0.9);
        self.moving |= s.moving(0.01);
        s.x
    }
    fn say(&mut self, s: &str, x: f32, y: f32, size: f32, face: Face, a: f32) {
        self.t.draw(self.c, s, x, y, size, face, self.ink.a(a), f32::INFINITY);
    }
    fn center(&mut self, s: &str, r: &Rect, size: f32, face: Face, col: Col) {
        let w = self.t.width(s, size, face);
        self.t.draw(self.c, s, r.cx() - w / 2.0, r.cy(), size, face, col, f32::INFINITY);
    }
    /// Text that stays readable on any colour the user picks.
    fn on(col: Col) -> Col {
        if col.luma() > 0.58 { Col::hex("#140b1f") } else { Col::WHITE }
    }
    fn button(&mut self, id: u32, r: Rect, s: &str, primary: bool) -> bool {
        let h = self.hot(&r);
        let glow = self.ease(id, if h { 1.0 } else { 0.0 }, 500.0);
        let press = self.ease(id + 1, if h && self.down { 1.0 } else { 0.0 }, 900.0);
        let q = r.grow(-1.2 * press);
        let (fill, ink) = if primary { (self.accent.mix(Col::WHITE, 0.10 * glow), Self::on(self.accent)) } else { (self.ink.a(0.10 + 0.08 * glow), self.ink) };
        self.c.rrect(q, q.h / 2.0, fill);
        if primary {
            self.c.outline(q, q.h / 2.0, 1.0, Col::WHITE.a(0.22));
        }
        self.center(s, &r, 14.0, Face::Bold, ink);
        self.click(&r)
    }
    fn toggle(&mut self, id: u32, x: f32, y: f32, w: f32, s: &str, v: &mut bool) -> bool {
        let row = Rect::new(x, y - 18.0, w, 36.0);
        self.say(s, x, y, 14.0, Face::Medium, 0.92);
        let on = self.ease(id, if *v { 1.0 } else { 0.0 }, 420.0);
        let r = Rect::new(x + w - 46.0, y - 13.0, 46.0, 26.0);
        let off = self.ink.a(0.16);
        self.c.rrect(r, 13.0, Col([off.0[0], off.0[1], off.0[2], off.0[3]]).mix(self.accent, on.clamp(0.0, 1.0)));
        // the knob is a small drop: it stretches while it moves
        let stretch = (on * (1.0 - on)).max(0.0) * 14.0;
        let kx = r.x + 13.0 + 20.0 * on;
        let k = Rect::centered(kx, y, 21.0 + stretch, 21.0 - stretch * 0.25);
        self.c.glow(kx, y + 1.5, 15.0, Col::BLACK.a(0.35));
        self.c.rrect(k, k.h / 2.0, Col::WHITE);
        if self.click(&row) {
            *v = !*v;
            return true;
        }
        false
    }
    /// Returns (changed, finished).
    #[allow(clippy::too_many_arguments)]
    fn slider(&mut self, id: u32, x: f32, y: f32, w: f32, s: &str, v: &mut f32, lo: f32, hi: f32, paint: Option<&dyn Fn(f32) -> Col>) -> (bool, bool) {
        const LABEL: f32 = 104.0;
        self.say(s, x, y, 14.0, Face::Medium, 0.92);
        let track = Rect::new(x + LABEL, y - 3.0, w - LABEL, 6.0);
        let grab = Rect::new(track.x - 10.0, y - 16.0, track.w + 20.0, 32.0);
        if self.pressed && self.hot(&grab) {
            *self.active = id;
        }
        let mine = *self.active == id;
        let mut changed = false;
        if let (true, Some(m)) = (mine, self.mouse) {
            let n = lo + (hi - lo) * ((m.0 - track.x) / track.w).clamp(0.0, 1.0);
            changed = (n - *v).abs() > 1e-4;
            *v = n;
        }
        let done = mine && self.released;
        if done {
            *self.active = 0;
        }
        let q = ((*v - lo) / (hi - lo)).clamp(0.0, 1.0);
        let kx = track.x + track.w * q;
        if let Some(f) = paint {
            let t2 = track.grow(1.5);
            self.c.shape(t2, |px, py| (super::canvas::sd_rrect(px, py, &t2, t2.h / 2.0), f(((px - track.x) / track.w).clamp(0.0, 1.0))));
        } else {
            self.c.rrect(track, 3.0, self.ink.a(0.16));
            self.c.rrect(Rect::new(track.x, track.y, (kx - track.x).max(6.0), 6.0), 3.0, self.accent);
        }
        let hot = self.hot(&grab) || mine;
        let big = self.ease(id, if mine { 1.0 } else if hot { 0.45 } else { 0.0 }, 520.0);
        let k = Rect::centered(kx, y, 20.0 + 8.0 * big, 20.0 + 2.0 * big);
        self.c.glow(kx, y + 2.0, 16.0, Col::BLACK.a(0.38));
        self.c.rrect(k, k.h / 2.0, Col::WHITE);
        if let Some(f) = paint {
            self.c.circle(kx, y, 6.0, f(q));
        }
        (changed, done)
    }
    fn segments(&mut self, id: u32, r: Rect, names: &[&str], v: &mut usize) -> bool {
        self.c.rrect(r, r.h / 2.0, self.ink.a(0.10));
        let w = r.w / names.len() as f32;
        let at = self.ease(id, *v as f32, 380.0);
        let k = Rect::new(r.x + w * at, r.y, w, r.h).grow(-3.0);
        self.c.glow(k.cx(), k.cy() + 3.0, k.w * 0.6, Col::BLACK.a(0.10));
        self.c.rrect(k, k.h / 2.0, if self.light > 0.5 { Col::WHITE } else { Col::WHITE.a(0.20) });
        let mut changed = false;
        for (i, n) in names.iter().enumerate() {
            let s = Rect::new(r.x + w * i as f32, r.y, w, r.h);
            let a = if i == *v { 1.0 } else if self.hot(&s) { 0.85 } else { 0.62 };
            let size = if self.t.width(n, 13.5, Face::Bold) > w - 12.0 { 12.0 } else { 13.5 };
            self.center(n, &s, size, if i == *v { Face::Bold } else { Face::Medium }, self.ink.a(a));
            if self.click(&s) && i != *v {
                *v = i;
                changed = true;
            }
        }
        changed
    }
    #[allow(clippy::too_many_arguments)]
    fn field(&mut self, f: &mut Field, r: Rect, hint: &str, size: f32, focus: bool, time: f32, secret: bool) -> bool {
        let shown = if secret { "•".repeat(f.text.chars().count()) } else { f.text.clone() };
        // byte positions differ when the text is masked
        let real = |i: usize| if secret { f.text.char_indices().nth(i / 3).map_or(f.text.len(), |c| c.0) } else { i };
        let fake = |i: usize| if secret { f.text[..i].chars().count() * 3 } else { i };
        let stops = self.t.stops(&shown, size, Face::Medium);
        let x_of = |b: usize| stops.iter().rev().find(|s| s.0 <= b).map_or(0.0, |s| s.1);
        let caret = x_of(fake(f.cur));
        f.scroll = f.scroll.min(caret).max(caret - r.w + 4.0).max(0.0);
        let left = r.x - f.scroll;
        let area = r.grow(8.0);
        let mut took = false;
        if let Some(m) = self.mouse {
            if self.pressed && area.has(m) {
                *self.active = 9000 + secret as u32;
                took = true;
            }
            if *self.active == 9000 + secret as u32 {
                let i = stops.iter().min_by(|a, b| (left + a.1 - m.0).abs().total_cmp(&(left + b.1 - m.0).abs())).map_or(0, |s| s.0);
                f.cur = real(i);
                if self.pressed {
                    f.sel = f.cur;
                }
                if self.released {
                    *self.active = 0;
                }
            }
        }
        let old = self.c.clip.replace(Rect::new(r.x - 1.0, r.y, r.w + 3.0, r.h));
        let (a, b) = f.range();
        if focus && a != b {
            let (xa, xb) = (left + x_of(fake(a)), left + x_of(fake(b)));
            self.c.rrect(Rect::new(xa, r.cy() - size * 0.72, xb - xa, size * 1.44), 4.0, self.accent.a(0.45));
        }
        if shown.is_empty() {
            self.t.draw(self.c, hint, r.x + 3.0, r.cy(), size, Face::Medium, self.ink.a(0.5), f32::INFINITY);
        } else {
            self.t.draw(self.c, &shown, left, r.cy(), size, Face::Medium, self.ink, f32::INFINITY);
        }
        if focus {
            let blink = 0.5 + 0.5 * (time * 5.2).cos();
            self.c.rrect(Rect::new(left + x_of(fake(f.cur)) - 1.0, r.cy() - size * 0.66, 2.0, size * 1.32), 1.0, self.accent.mix(self.ink, 0.25).a(0.25 + 0.75 * blink));
        }
        self.c.clip = old;
        took
    }
}

impl Island {
    pub fn new(cfg: Config) -> Self {
        let s = Spring::at;
        Island {
            cfg, view: View::Idle, level: 0.0, has_key: false, has_claude: false, key_check: None,
            visible: Rect::new(0.0, 0.0, W, H), anchor: (W / 2.0, EDGE), upward: false, history: vec![], look: (0.0, 0.0),
            time: 0.0, view_since: 0.0, idle_since: 0.0, hide_at: f32::INFINITY,
            main: [s(W / 2.0), s(EDGE), s(10.0), s(10.0), s(26.0)], drops: vec![],
            light: s(0.0), glow: s(0.0), sway: s(0.0), face_x: s(W / 2.0), face_y: s(EDGE), face_s: s(20.0), levels: [0.0; 3],
            field: Field::default(), key_field: Field::default(), in_key: false, pick: usize::MAX, tab: Tab::Look, part: 0,
            mouse: None, down: false, pressed: false, released: false, press_at: (-1.0, -1.0), dragging: false,
            hover_since: 0.0, hover: false, left_at: -9.0, active: 0, anim: HashMap::new(), out: vec![], blobs: vec![], glass: Default::default(), moving: true,
            mood: Mood::Idle, mood_since: 0.0,
        }
    }

    pub fn show(&mut self, v: View) {
        self.show_for(v, f32::INFINITY);
    }
    pub fn show_for(&mut self, v: View, seconds: f32) {
        let same = std::mem::discriminant(&v) == std::mem::discriminant(&self.view);
        if v == self.view {
            return;
        }
        let typed = |v: &View| matches!(v, View::Type | View::Question { .. } | View::Settings);
        if typed(&v) != typed(&self.view) {
            self.out.push(Out::Focus(typed(&v)));
        }
        if !same {
            self.view_since = self.time;
            self.anim.clear();
            self.active = 0;
            if matches!(v, View::Type | View::Question { .. }) {
                self.field = Field::default();
                self.pick = usize::MAX;
            }
            self.in_key = false;
        }
        self.idle_since = self.time;
        self.view = v;
        self.hide_at = self.time + seconds;
        self.moving = true;
    }
    /// Straight to the page where a missing brain can be fixed.
    pub fn show_brain_settings(&mut self) {
        self.show(View::Settings);
        self.tab = Tab::Brain;
    }
    pub fn typing(&self) -> bool {
        matches!(self.view, View::Type | View::Question { .. } | View::Settings)
    }
    pub fn hit(&self, x: f32, y: f32) -> bool {
        self.dragging || self.active != 0 || glass::inside(&self.blobs, x, y)
            || Rect::centered(self.face_x.x, self.face_y.x, self.face_s.x * 0.8, self.face_s.x * 0.9).has((x, y))
    }
    /// The part of the canvas that can contain anything visible.
    pub fn extent(&self) -> Rect {
        let first = Rect::centered(self.face_x.x, self.face_y.x, self.face_s.x * 1.2, self.face_s.x * 1.4);
        self.blobs.iter().fold(first, |a, b| a.union(&b.r)).grow(34.0)
    }

    pub fn pace(&self) -> Pace {
        let live = matches!(self.view, View::Listen { .. } | View::Busy { .. });
        if self.moving || live || self.dragging || self.active != 0 || (self.hover && self.time - self.hover_since < 0.6) {
            Pace::Full
        } else if !self.typing() && !self.hover && (self.mood == Mood::Sleeping || self.cfg.motion == 0.0) {
            Pace::Slow
        } else {
            Pace::Calm
        }
    }

    pub fn input(&mut self, e: In) {
        self.idle_since = self.time;
        self.moving = true;
        match e {
            In::Move(x, y) => {
                self.mouse = Some((x, y));
                let far = (x - self.press_at.0).abs() + (y - self.press_at.1).abs() > 6.0;
                if self.down && far && !self.dragging && self.active == 0 && !self.typing() && self.on_main(self.press_at) {
                    self.dragging = true;
                }
                if self.dragging {
                    self.out.push(Out::Drag(x - self.press_at.0, y - self.press_at.1));
                }
            }
            In::Leave => self.mouse = None,
            In::Down => {
                self.down = true;
                self.pressed = true;
                self.press_at = self.mouse.unwrap_or((-1.0, -1.0));
            }
            In::Up => {
                self.down = false;
                if self.dragging {
                    self.dragging = false;
                    self.out.push(Out::DragEnd);
                } else {
                    self.released = true;
                }
            }
            In::Char(ch) => {
                if let Some(f) = self.focused() {
                    f.insert(&ch.to_string());
                    self.pick = usize::MAX;
                }
            }
            In::Paste(s) => {
                if let Some(f) = self.focused() {
                    f.insert(s.trim());
                }
            }
            In::SelectAll => {
                if let Some(f) = self.focused() {
                    f.all();
                }
            }
            In::Copy(cut) => {
                let secret = self.in_key;
                if let Some(f) = self.focused() {
                    let s = f.selected().to_string();
                    if !s.is_empty() && !secret {
                        if cut {
                            f.insert("");
                        }
                        self.out.push(Out::Copy(s));
                    }
                }
            }
            In::Key(k, ctrl, shift) => self.key(k, ctrl, shift),
        }
    }
    fn on_main(&self, p: (f32, f32)) -> bool {
        Rect::centered(self.main[0].x, self.main[1].x, self.main[2].x, self.main[3].x).grow(6.0).has(p)
    }
    fn focused(&mut self) -> Option<&mut Field> {
        match self.view {
            View::Type | View::Question { .. } => Some(&mut self.field),
            View::Settings if self.in_key => Some(&mut self.key_field),
            _ => None,
        }
    }
    fn key(&mut self, k: Key, ctrl: bool, shift: bool) {
        match (k, &self.view) {
            (Key::Esc, View::Type | View::Settings) => self.close(),
            (Key::Enter, View::Settings) => self.save_key(),
            (Key::Enter, View::Type | View::Question { .. }) => {
                if let Some(s) = self.ideas().get(self.pick) {
                    self.field.set(s);
                }
                self.send();
            }
            (Key::Down | Key::Up, View::Type) => {
                let n = self.ideas().len();
                if n > 0 {
                    self.pick = match (k, self.pick) {
                        (Key::Down, p) if p >= n => 0,
                        (Key::Down, p) => (p + 1) % n,
                        (_, p) if p == 0 || p >= n => n - 1,
                        (_, p) => p - 1,
                    };
                }
            }
            _ => {
                if let Some(f) = self.focused() {
                    f.key(k, ctrl, shift);
                }
            }
        }
    }
    fn close(&mut self) {
        if self.view == View::Settings {
            self.save_key();
            self.out.push(Out::Changed(true));
        }
        self.show(View::Idle);
    }
    fn save_key(&mut self) {
        let k = self.key_field.text.trim().to_string();
        if !k.is_empty() {
            self.out.push(Out::SaveKey(k));
            self.key_field = Field::default();
        }
        self.in_key = false;
    }
    fn send(&mut self) {
        let s = self.field.text.trim().to_string();
        if s.is_empty() {
            return;
        }
        if matches!(self.view, View::Question { .. }) {
            self.out.push(Out::Reply(s));
        } else {
            self.history.retain(|h| *h != s);
            self.history.insert(0, s.clone());
            self.history.truncate(20);
            self.out.push(Out::Submit(s));
        }
        self.show(View::Busy { text: tr("Ci penso", "Thinking").into(), acting: false });
    }

    /// Recent requests first, then examples, so nobody faces an empty box.
    fn ideas(&self) -> Vec<String> {
        if self.view != View::Type {
            return vec![];
        }
        let typed = self.field.text.trim().to_lowercase();
        let ex = [
            tr("Apri Spotify e metti qualcosa di tranquillo", "Open Spotify and play something calm"),
            tr("Dove cambio la risoluzione dello schermo?", "Where do I change the screen resolution?"),
            tr("Attiva il tema scuro", "Turn on dark mode"),
        ];
        let all = self.history.iter().cloned().chain(ex.iter().map(|s| s.to_string()));
        let mut v: Vec<String> = vec![];
        for s in all {
            let low = s.to_lowercase();
            if v.len() < 3 && !v.contains(&s) && (typed.is_empty() || (low.contains(&typed) && low != typed)) {
                v.push(s);
            }
        }
        v
    }

    fn mood(&self) -> Mood {
        match &self.view {
            View::Idle if self.time - self.idle_since > 45.0 => Mood::Sleeping,
            View::Listen { .. } | View::Type => Mood::Listening,
            View::Busy { acting: true, .. } => Mood::Acting,
            View::Busy { .. } => Mood::Thinking,
            View::Confirm { .. } | View::Question { .. } => Mood::Asking,
            View::Note { ok, .. } => if *ok { Mood::Happy } else { Mood::Sad },
            _ => Mood::Idle,
        }
    }

    pub fn frame(&mut self, dt: f32, back: &Backdrop, c: &mut Canvas, t: &mut Text) -> Vec<Out> {
        let dt = dt.clamp(0.0, 0.1);
        self.time += dt;
        if self.time > self.hide_at && !self.hover {
            self.show(View::Idle);
        }
        let motion = self.cfg.motion;

        // ---- hover, with a little patience on the way out
        let over = self.mouse.is_some_and(|(x, y)| self.hit(x, y));
        if over && !self.hover {
            self.hover = true;
            self.hover_since = self.time;
        }
        if over {
            self.left_at = self.time;
        } else if self.hover && self.time - self.left_at > 0.35 {
            self.hover = false;
        }
        let open = self.hover && !self.dragging && self.time - self.hover_since > 0.06;

        // ---- goals
        let ideas = self.ideas();
        let (mut w, mut h, mut rad) = (66.0, 50.0, 25.0);
        let mut icons: Vec<Icon> = vec![];
        let body = 15.0;
        match &self.view {
            View::Idle if open => {
                (w, h, rad) = (76.0 + t.width(tr("Chiedimi qualcosa", "Ask me anything"), body, Face::Medium) + 24.0, 54.0, 27.0);
                icons = vec![Icon::Mic, Icon::Sliders];
            }
            View::Idle => {}
            View::Type => {
                h = 56.0 + if ideas.is_empty() { 0.0 } else { ideas.len() as f32 * 36.0 + 12.0 };
                (w, rad) = (420.0, 28.0);
                icons = vec![if self.field.text.trim().is_empty() { Icon::Mic } else { Icon::Send }];
            }
            View::Listen { held } => {
                (w, h, rad) = (252.0, 56.0, 28.0);
                if !held {
                    icons = vec![Icon::Check];
                }
            }
            View::Busy { text, .. } => {
                (w, h, rad) = ((78.0 + t.width(text, body, Face::Medium).min(300.0) + 26.0).max(170.0), 56.0, 28.0);
                icons = vec![Icon::Stop];
            }
            View::Confirm { text } | View::Question { text } | View::Note { text, .. } => {
                let wide = if matches!(self.view, View::Note { .. }) { 330.0 } else { 300.0 };
                let (tw, n) = t.measure(text, body, Face::Medium, wide);
                let n = n.clamp(1, 8) as f32;
                w = 78.0 + tw + 26.0;
                h = 36.0 + n * body * 1.36;
                match self.view {
                    View::Confirm { .. } => (w, h) = (w.max(330.0), h + 48.0),
                    View::Question { .. } => {
                        (w, h) = (w.max(400.0), h + 46.0);
                        if !self.field.text.trim().is_empty() {
                            icons = vec![Icon::Send];
                        }
                    }
                    _ => {}
                }
                rad = 28.0;
            }
            View::Settings => {
                (w, h, rad) = (396.0, match self.tab { Tab::Look => 472.0, Tab::Brain => 368.0, Tab::Voice => 372.0 }, 34.0);
                icons = vec![Icon::Close];
            }
        }

        // The whole group is centred on the anchor, then pushed back inside the screen.
        let tail = icons.len() as f32 * (DROP * 2.0 + GAP);
        let v = self.visible;
        let left = (self.anchor.0 - (w + tail) / 2.0).min(v.right() - 12.0 - w - tail).max(v.x + 12.0);
        let rest = 25.0;
        let y = if self.upward { self.anchor.1 + rest - h / 2.0 } else { self.anchor.1 - rest + h / 2.0 };
        let y = y.min(v.bottom() - 10.0 - h / 2.0).max(v.y + 16.0 + h / 2.0);
        let goals = [left + w / 2.0, y, w, h, rad];
        let first = self.time < 0.2 && self.main[2].x <= 10.0;
        self.moving = false;
        for (i, g) in goals.into_iter().enumerate() {
            let s = &mut self.main[i];
            s.goal = g;
            if motion == 0.0 || (first && i < 2) {
                s.snap();
            }
            // growing is quick and a touch bouncy; the corner follows without bounce
            s.step(dt, if i < 2 { 230.0 } else { 260.0 }, if i == 4 { 1.0 } else { 0.74 });
            self.moving |= s.moving(0.08);
        }
        let main = Rect::centered(self.main[0].x, self.main[1].x, self.main[2].x.max(20.0), self.main[3].x.max(20.0));

        // ---- satellite drops: born inside the main one, they stretch out and let go
        let drop_y = match self.view {
            View::Settings => main.y + 34.0,
            View::Type if !ideas.is_empty() => if self.upward { main.bottom() - 28.0 } else { main.y + 28.0 },
            View::Question { .. } => main.bottom() - 30.0,
            _ => main.cy(),
        };
        while self.drops.len() < icons.len() {
            let (x, y) = (Spring::at(main.right() - 26.0), Spring::at(drop_y));
            self.drops.push(Drop { icon: Icon::Mic, x, y, r: Spring::at(8.0) });
        }
        for (i, d) in self.drops.iter_mut().enumerate() {
            let on = i < icons.len();
            if on {
                d.icon = icons[i];
            }
            d.x.goal = if on { left + w + GAP + DROP + i as f32 * (2.0 * DROP + GAP) } else { main.right() - 26.0 };
            d.y.goal = drop_y;
            d.r.goal = if on { DROP } else { 6.0 };
            if motion == 0.0 {
                d.x.snap();
                d.r.snap();
            }
            d.y.x = drop_y;
            d.x.step(dt, 210.0 - 40.0 * i as f32, 0.72);
            d.r.step(dt, 260.0, 0.8);
            self.moving |= d.x.moving(0.1) || d.r.moving(0.1);
        }
        let n = icons.len();
        let gone = main.right() - 18.0;
        while self.drops.len() > n && self.drops.last().is_some_and(|d| d.x.x < gone) {
            self.drops.pop();
        }

        // ---- glass
        self.blobs.clear();
        self.blobs.push(Blob { r: main, rad: self.main[4].x });
        for d in &self.drops {
            let over = self.mouse.is_some_and(|m| (m.0 - d.x.x).hypot(m.1 - d.y.x) < DROP + 2.0);
            let r = d.r.x + if over && !self.down { 1.6 } else { 0.0 };
            self.blobs.push(Blob { r: Rect::centered(d.x.x, d.y.x, r * 2.0, r * 2.0), rad: r });
        }
        let k = c.k;
        let lum = back.luma_in(main.x * k, main.y * k, main.right() * k, main.bottom() * k);
        // hysteresis: the glass doesn't flicker between light and dark over a grey page
        if lum > 0.62 { self.light.goal = 1.0 } else if lum < 0.48 { self.light.goal = 0.0 }
        if first { self.light.snap() }
        self.light.step(dt, 70.0, 1.0);
        self.glow.goal = match self.view { View::Busy { .. } => 1.0, View::Listen { .. } => 0.8, _ => 0.0 };
        self.glow.step(dt, 60.0, 1.0);
        self.moving |= self.light.moving(0.01) || self.glow.moving(0.01);
        let light = self.light.x.clamp(0.0, 1.0);
        let (accent, accent2) = (Col::hex(&self.cfg.accent), Col::hex(&self.cfg.accent2));
        let material = Material { light, frost: self.cfg.frost.max(((main.h - 80.0) / 120.0).clamp(0.0, 0.75)), accent, accent2, glow: self.glow.x, time: self.time * motion.max(0.3) };
        let lit = material.glow > 0.003;
        let mut look = vec![back.id as f32, (back.id >> 20) as f32, material.light, material.frost, c.w as f32, k];
        look.extend(accent.0);
        // a twentieth of a pixel can't be seen
        look.extend(self.blobs.iter().flat_map(|b| [b.r.x, b.r.y, b.r.w, b.r.h, b.rad]).map(|v| (v * k * 20.0).round()));
        if !lit && look == self.glass.0 && self.glass.1.len() == c.px.len() {
            c.px.copy_from_slice(&self.glass.1);
        } else {
            glass::draw(c, &self.blobs, back, &material);
            self.glass.0.clear();
            if !lit && !self.moving {
                self.glass = (look, c.px.clone());
            }
        }

        // ---- contents fade in just after the glass starts to open
        let ink = Col::hex("#f7f3ff").mix(Col::hex("#1b1226"), light);
        let mood = self.mood();
        if mood != self.mood {
            self.mood = mood;
            self.mood_since = self.time;
        }
        let age = self.time - self.view_since;
        let shown = if self.view == View::Idle && !open { 0.0 } else { super::canvas::smooth(0.12, 0.30, if self.view == View::Idle { self.time - self.hover_since } else { age }) };
        self.moving |= shown > 0.0 && shown < 1.0;
        let mut ui = Ui {
            c, t, ink, accent, accent2, light, mouse: self.mouse, down: self.down, pressed: self.pressed, released: self.released,
            press_at: self.press_at, active: &mut self.active, anim: &mut self.anim, dt, moving: false,
        };
        ui.c.alpha = shown;
        ui.c.clip = Some(main.grow(-1.0));
        let tx = main.x + 78.0;
        let row_y = if self.upward && matches!(self.view, View::Type) { main.bottom() - 28.0 } else { main.y + 28.0 };
        let mut then: Option<Act> = None;
        match self.view.clone() {
            View::Idle => {
                if shown > 0.0 {
                    ui.say(tr("Chiedimi qualcosa", "Ask me anything"), tx, main.cy(), body, Face::Medium, 0.72);
                }
                if ui.click(&main) {
                    then = Some(Act::View(View::Type));
                }
            }
            View::Type => {
                ui.field(&mut self.field, Rect::new(tx, row_y - 16.0, main.right() - tx - 22.0, 32.0), tr("Cosa devo fare?", "What should I do?"), 16.0, true, self.time, false);
                let list = if self.upward { main.y + 8.0 } else { main.y + 56.0 };
                for (i, s) in ideas.iter().enumerate() {
                    let r = Rect::new(main.x + 10.0, list + i as f32 * 36.0, main.w - 20.0, 34.0);
                    let on = ui.hot(&r) || self.pick == i;
                    let a = ui.ease(100 + i as u32, if on { 1.0 } else { 0.0 }, 700.0);
                    ui.c.rrect(r, 17.0, ui.ink.a(0.10 * a));
                    let s2 = ui.t.fit(s, 14.0, Face::Medium, r.w - 36.0);
                    ui.say(&s2, r.x + 18.0, r.cy(), 14.0, Face::Medium, 0.62 + 0.38 * a);
                    if ui.click(&r) {
                        then = Some(Act::Send(s.clone()));
                    }
                }
            }
            View::Listen { .. } => {
                for (i, l) in self.levels.iter_mut().enumerate() {
                    *l += ((self.level * 9.0).min(1.0) - *l) * (dt * [16.0, 9.0, 5.0][i]).min(1.0);
                }
                let r = Rect::new(tx - 2.0, main.y + 6.0, main.right() - tx - 22.0, main.h - 12.0);
                wave(ui.c, r, &self.levels, self.time, accent, accent2, ink);
            }
            View::Busy { text, .. } => {
                let s = ui.t.fit(&text, body, Face::Medium, main.right() - tx - 18.0);
                // a light passes through the words while NUBI works
                let (x0, span, tm) = (tx, 260.0, self.time);
                ui.t.draw_with(ui.c, &s, tx, main.cy(), body, Face::Medium, f32::INFINITY, 1, |x| {
                    let p = ((x - x0) / span - (tm * 0.75).fract() * 1.9 + 0.45).abs();
                    ink.a(0.62 + 0.38 * (1.0 - p * 3.2).max(0.0))
                });
            }
            View::Note { text, .. } | View::Confirm { text } | View::Question { text } => {
                let wide = if matches!(self.view, View::Note { .. }) { 330.0 } else { 300.0 };
                ui.t.draw_with(ui.c, &text, tx, main.y + 18.0 + body * 0.68, body, Face::Medium, wide, 8, |_| ink);
                if matches!(self.view, View::Confirm { .. }) {
                    let (bw, by) = (112.0, main.bottom() - 50.0);
                    if ui.button(200, Rect::new(main.right() - 16.0 - bw, by, bw, 36.0), tr("Sì, fallo", "Yes, do it"), true) {
                        then = Some(Act::Out(Out::Answer(true)));
                    }
                    if ui.button(210, Rect::new(main.right() - 26.0 - 2.0 * bw, by, bw, 36.0), "No", false) {
                        then = Some(Act::Out(Out::Answer(false)));
                    }
                } else if matches!(self.view, View::Question { .. }) {
                    let r = Rect::new(tx, main.bottom() - 48.0, main.right() - tx - 18.0, 34.0);
                    ui.c.rrect(r, 17.0, ui.ink.a(0.10));
                    ui.field(&mut self.field, Rect::new(r.x + 14.0, r.y, r.w - 28.0, r.h), tr("Rispondi…", "Answer…"), 15.0, true, self.time, false);
                } else if ui.click(&main) {
                    then = Some(Act::View(View::Idle));
                }
            }
            View::Settings => then = settings(&mut ui, main, &mut self.cfg, &mut self.tab, &mut self.part, &mut self.key_field, &mut self.in_key, self.has_key, self.has_claude, &self.key_check, self.time, &mut self.out),
        }
        ui.c.clip = None;

        // ---- icons on the drops
        for (i, d) in self.drops.iter().enumerate() {
            ui.c.alpha = super::canvas::smooth(12.0, DROP - 1.0, d.r.x) * if i < n { 1.0 } else { 0.4 };
            let hit = Rect::centered(d.x.x, d.y.x, DROP * 2.0 + 4.0, DROP * 2.0 + 4.0);
            let go = matches!(d.icon, Icon::Send | Icon::Check);
            if go {
                ui.c.circle(d.x.x, d.y.x, d.r.x - 4.0, accent);
            }
            let col = if go { Ui::on(accent) } else { ui.ink.a(if ui.hot(&hit) { 1.0 } else { 0.86 }) };
            icons::draw(ui.c, d.icon, d.x.x, d.y.x, 21.0, col);
            // a drop still on its way out can't steal a click meant for NUBI
            if i < n && (d.x.goal - d.x.x).abs() < 9.0 && ui.click(&hit) {
                then = Some(match d.icon {
                    Icon::Mic => Act::Out(Out::Talk),
                    Icon::Sliders => Act::View(View::Settings),
                    Icon::Close => Act::Close,
                    Icon::Send => Act::Send(self.field.text.clone()),
                    Icon::Check => Act::Out(Out::TalkEnd),
                    _ => Act::Out(Out::Stop),
                });
            }
        }
        ui.c.alpha = 1.0;
        self.moving |= ui.moving;

        // ---- NUBI
        let small = self.view == View::Idle && !open;
        let (fs, fx) = if small { (66.0, 0.5 * main.w) } else { (70.0, 41.0) };
        let fy = if small { main.cy() - 7.0 } else if self.view == View::Type { row_y - 8.0 } else { main.y + main.h.min(58.0) / 2.0 - 8.0 };
        self.face_s.goal = fs;
        self.face_x.goal = main.x + fx;
        self.face_y.goal = fy;
        self.sway.goal = (self.main[0].v / 900.0).clamp(-1.0, 1.0);
        for (s, stiff, damp) in [(&mut self.face_s, 300.0, 0.8), (&mut self.face_x, 420.0, 0.8), (&mut self.face_y, 420.0, 0.85), (&mut self.sway, 160.0, 0.35)] {
            if motion == 0.0 || (first && stiff > 200.0) {
                s.snap();
            }
            s.step(dt, stiff, damp);
            self.moving |= s.moving(0.03);
        }
        let since = self.time - self.mood_since;
        self.moving |= mood == Mood::Happy && since < 1.7;
        let look = match (self.mouse, &self.view) {
            (Some(m), _) => ((m.0 - self.face_x.x) / 160.0, (m.1 - self.face_y.x) / 90.0),
            (_, View::Type | View::Question { .. }) => (0.8, 0.2),
            _ => self.look,
        };
        let s = self.face_s.x;
        mascot::draw(ui.c, Rect::new(self.face_x.x - s / 2.0, self.face_y.x - s / 2.0, s, s), &Pose {
            mood, time: self.time, since, look, level: if matches!(self.view, View::Listen { .. }) { self.level } else { 0.0 }, motion, sway: self.sway.x,
        }, Col::hex(&self.cfg.cloud), Col::hex(&self.cfg.hat), accent2);

        self.pressed = false;
        self.released = false;
        match then {
            Some(Act::View(v)) => self.show(v),
            Some(Act::Close) => self.close(),
            Some(Act::Out(o)) => self.out.push(o),
            Some(Act::Send(s)) => {
                self.field.set(&s);
                self.send();
            }
            None => {}
        }
        std::mem::take(&mut self.out)
    }
}

enum Act {
    View(View),
    Out(Out),
    Send(String),
    Close,
}

/// Three ribbons that follow the voice.
fn wave(c: &mut Canvas, r: Rect, levels: &[f32; 3], time: f32, a: Col, b: Col, ink: Col) {
    for (i, l) in levels.iter().enumerate().rev() {
        let (f, sp, col, w) = [(3.1, 7.0, ink, 2.4), (2.3, -5.2, a, 2.8), (1.7, 3.9, b, 2.8)][i];
        let amp = (0.05 + 0.95 * l) * r.h * [0.36, 0.42, 0.46][i];
        c.shape(r, |x, y| {
            let u = (x - r.x) / r.w;
            let env = (u * std::f32::consts::PI).sin().max(0.0).powf(1.5);
            let ph = u * f * std::f32::consts::TAU + time * sp;
            let yy = r.cy() + ph.sin() * amp * env;
            // divide by the slope so the ribbon keeps its width
            let slope = ph.cos() * amp * env * f * std::f32::consts::TAU / r.w;
            let d = (y - yy).abs() / (1.0 + slope * slope).sqrt() - w / 2.0 * (0.35 + 0.65 * env);
            (d, col.a([0.95, 0.9, 0.8][i] * (0.15 + 0.85 * env)))
        });
    }
}

#[allow(clippy::too_many_arguments)]
fn settings(ui: &mut Ui, m: Rect, cfg: &mut Config, tab: &mut Tab, part: &mut usize, key: &mut Field, in_key: &mut bool, has_key: bool, has_claude: bool, check: &Option<Option<Result<String, String>>>, time: f32, out: &mut Vec<Out>) -> Option<Act> {
    let (x, w) = (m.x + 24.0, m.w - 48.0);
    let mut ti = *tab as usize;
    if ui.segments(300, Rect::new(m.x + 82.0, m.y + 15.0, m.w - 100.0, 38.0), &[tr("Aspetto", "Look"), tr("Cervello", "Brain"), tr("Voce", "Voice")], &mut ti) {
        *tab = [Tab::Look, Tab::Brain, Tab::Voice][ti];
        *in_key = false;
        ui.anim.retain(|k, _| *k == 300);
    }
    let mut y = m.y + 92.0;
    let (mut live, mut done) = (false, false);
    let mut act = None;
    match *tab {
        Tab::Look => {
            for (i, (a, b, cl)) in THEMES.iter().enumerate() {
                let (cx, on) = (x + 22.0 + i as f32 * (w - 44.0) / 4.0, cfg.accent == *a && cfg.cloud == *cl);
                let r = Rect::centered(cx, y, 44.0, 44.0);
                let hot = ui.hot(&r);
                let g = ui.ease(400 + i as u32, if on { 1.0 } else if hot { 0.5 } else { 0.0 }, 480.0);
                ui.c.outline(r.grow(2.0 * g), 26.0, 2.2, ui.ink.a(0.85 * g));
                let (c1, c2) = (Col::hex(cl), Col::hex(b));
                let q = r.grow(-4.0);
                ui.c.shape(q, |px, py| (super::canvas::sd_rrect(px, py, &q, 20.0), c1.mix(Col::WHITE, 0.18 * (1.0 - (py - q.y) / q.h)).mix(c2, ((px + py - q.x - q.y) / (q.w + q.h)).powi(2) * 0.9)));
                if ui.click(&r) {
                    (cfg.accent, cfg.accent2, cfg.cloud) = (a.to_string(), b.to_string(), cl.to_string());
                    (live, done) = (true, true);
                }
            }
            y += 50.0;
            ui.segments(430, Rect::new(x, y - 17.0, w, 34.0), &[tr("Tutto", "All"), tr("Nuvola", "Cloud"), tr("Cappello", "Hat"), tr("Luce", "Light")], part);
            y += 44.0;
            let cur = Col::hex(match *part { 1 => &cfg.cloud, 2 => &cfg.hat, 3 => &cfg.accent2, _ => &cfg.accent });
            let (mut hue, sat, mut lit) = cur.to_hsl();
            let vivid = sat.max(if *part == 2 { 0.35 } else { 0.85 });
            let (c1, d1) = ui.slider(440, x, y, w, tr("Colore", "Colour"), &mut hue, 0.0, 0.999, Some(&|q| Col::hsl(q, 0.9, 0.62)));
            y += 40.0;
            let (c2, d2) = ui.slider(441, x, y, w, tr("Luminosità", "Brightness"), &mut lit, 0.06, 0.9, Some(&|q| Col::hsl(hue, vivid, 0.06 + 0.84 * q)));
            if c1 || c2 {
                let h = |c: Col| c.to_hex();
                let col = Col::hsl(hue, vivid, lit);
                match *part {
                    1 => cfg.cloud = h(col),
                    2 => cfg.hat = h(col),
                    3 => cfg.accent2 = h(col),
                    _ => {
                        cfg.accent = h(col);
                        cfg.accent2 = h(Col::hsl((hue + 0.10).fract(), vivid, (lit + 0.02).min(0.9)));
                        cfg.cloud = h(Col::hsl(hue, vivid, (lit + 0.04).min(0.92)));
                    }
                }
            }
            y += 40.0;
            let (c3, d3) = ui.slider(442, x, y, w, tr("Vetro", "Glass"), &mut cfg.frost, 0.0, 1.0, None);
            y += 40.0;
            let (c4, d4) = ui.slider(443, x, y, w, tr("Dimensione", "Size"), &mut cfg.scale, 0.75, 1.8, None);
            y += 40.0;
            let (c5, d5) = ui.slider(444, x, y, w, tr("Movimento", "Motion"), &mut cfg.motion, 0.0, 1.5, None);
            y += 42.0;
            // the size changes when the slider is let go: resizing under the finger would be unusable
            live |= c1 || c2 || c3 || c5 || (c4 && d4);
            done |= d1 || d2 || d3 || d4 || d5;
            if ui.toggle(450, x, y, w, tr("Visibile nelle registrazioni", "Visible in recordings"), &mut cfg.recordable) {
                (live, done) = (true, true);
            }
            y += 40.0;
            if ui.toggle(460, x, y, w, tr("Aggiornamenti automatici", "Automatic updates"), &mut cfg.auto_update) {
                (live, done) = (true, true);
            }
        }
        Tab::Brain => {
            const B: [&str; 3] = ["auto", "fast", "claude"];
            let mut i = B.iter().position(|b| *b == cfg.brain).unwrap_or(0);
            if ui.segments(500, Rect::new(x, y - 19.0, w, 38.0), &["Auto", "NVIDIA", "Claude"], &mut i) {
                cfg.brain = B[i].into();
                (live, done) = (true, true);
            }
            y += 42.0;
            let about = [
                tr("Veloce e gratis con NVIDIA. Se si blocca, passa a Claude.", "Fast and free with NVIDIA. Claude takes over if it gets stuck."),
                tr("Solo NVIDIA: gratis, ma meno preciso sui compiti lunghi.", "NVIDIA only: free, but less precise on long tasks."),
                tr("Solo Claude: più preciso, usa il tuo abbonamento.", "Claude only: more precise, uses your subscription."),
            ][i];
            let bad = match check { Some(Some(Err(e))) => Some(e.as_str()), _ => None };
            ui.t.draw_with(ui.c, bad.unwrap_or(about), x, y, 13.0, Face::Medium, w, 2, |_| if bad.is_some() { ui.ink } else { ui.ink.a(0.68) });
            y += 54.0;
            ui.say(tr("Chiave NVIDIA", "NVIDIA key"), x, y, 14.0, Face::Medium, 0.92);
            let link = tr("Ottienila gratis", "Get one free");
            let lw = ui.t.width(link, 13.0, Face::Bold);
            let lr = Rect::new(x + w - lw - 6.0, y - 12.0, lw + 10.0, 24.0);
            let col = ui.accent.mix(ui.ink, if ui.hot(&lr) { 0.65 } else { 0.35 });
            ui.t.draw(ui.c, link, x + w - lw, y, 13.0, Face::Bold, col, f32::INFINITY);
            if ui.click(&lr) {
                out.push(Out::OpenUrl("https://build.nvidia.com"));
            }
            y += 34.0;
            let r = Rect::new(x, y - 18.0, w, 38.0);
            ui.c.rrect(r, 19.0, ui.ink.a(0.10));
            if *in_key {
                ui.c.outline(r, 19.0, 1.5, ui.accent.a(0.9));
            }
            let hint = match check {
                Some(None) => tr("Controllo la chiave…", "Checking the key…"),
                Some(Some(Ok(s))) => s,
                Some(Some(Err(_))) => tr("Non funziona ancora: leggi qui sopra", "Not working yet: see above"),
                None => if has_key { tr("Salvata. Incolla qui per cambiarla", "Saved. Paste here to replace it") } else { "nvapi-…" },
            };
            let room = if has_key && key.text.is_empty() { 58.0 } else { 32.0 };
            if ui.field(key, Rect::new(r.x + 16.0, r.y, r.w - room, r.h), hint, 14.0, *in_key, time, true) {
                *in_key = true;
            } else if ui.pressed && *in_key && !ui.hot(&r) {
                *in_key = false;
            }
            if has_key && key.text.is_empty() && !matches!(check, Some(None)) {
                icons::draw(ui.c, if bad.is_some() { Icon::Alert } else { Icon::Check }, r.right() - 22.0, r.cy(), 18.0, ui.accent.mix(ui.ink, 0.2));
            }
            if !key.text.is_empty() {
                let b = Rect::new(r.right() - 84.0, r.y + 4.0, 80.0, 30.0);
                if ui.button(520, b, tr("Salva", "Save"), true) {
                    out.push(Out::SaveKey(key.text.trim().to_string()));
                    *key = Field::default();
                    *in_key = false;
                }
            }
            y += 50.0;
            const M: [&str; 3] = ["haiku", "sonnet", "opus"];
            let mut i = M.iter().position(|b| *b == cfg.model).unwrap_or(1);
            ui.say("Claude", x, y, 14.0, Face::Medium, 0.92);
            if has_claude {
                if ui.segments(530, Rect::new(x + 104.0, y - 17.0, w - 104.0, 34.0), &["Haiku", "Sonnet", "Opus"], &mut i) {
                    cfg.model = M[i].into();
                    (live, done) = (true, true);
                }
            } else {
                let s = tr("Installa Claude Code", "Install Claude Code");
                let lw = ui.t.width(s, 13.0, Face::Bold);
                let lr = Rect::new(x + w - lw - 6.0, y - 12.0, lw + 10.0, 24.0);
                let col = ui.accent.mix(ui.ink, if ui.hot(&lr) { 0.65 } else { 0.35 });
                ui.t.draw(ui.c, s, x + w - lw, y, 13.0, Face::Bold, col, f32::INFINITY);
                if ui.click(&lr) {
                    out.push(Out::OpenUrl("https://code.claude.com"));
                }
            }
            y += 46.0;
            if ui.toggle(540, x, y, w, tr("Chiedi prima di ogni azione", "Ask before every action"), &mut cfg.always_ask) {
                (live, done) = (true, true);
            }
        }
        Tab::Voice => {
            if ui.toggle(600, x, y, w, tr("Rispondo quando dici «NUBI»", "I answer when you say \"NUBI\""), &mut cfg.hands_free) {
                (live, done) = (true, true);
            }
            y += 42.0;
            if ui.toggle(610, x, y, w, tr("Rispondo anche a voce", "I speak my answers"), &mut cfg.speak) {
                (live, done) = (true, true);
            }
            y += 46.0;
            ui.say(tr("Tieni premuto per parlare", "Hold to talk"), x, y, 14.0, Face::Medium, 0.92);
            y += 34.0;
            const K: [&str; 4] = ["right ctrl", "right shift", "f8", "f9"];
            let mut i = K.iter().position(|b| *b == cfg.talk_key).unwrap_or(0);
            if ui.segments(620, Rect::new(x, y - 17.0, w, 34.0), &[tr("Ctrl destro", "Right Ctrl"), tr("Maiusc destro", "Right Shift"), "F8", "F9"], &mut i) {
                cfg.talk_key = K[i].into();
                (live, done) = (true, true);
            }
            y += 46.0;
            ui.say(tr("Riconoscimento vocale", "Speech recognition"), x, y, 14.0, Face::Medium, 0.92);
            y += 34.0;
            const V: [&str; 3] = ["base", "small", "large-v3-turbo"];
            let mut i = V.iter().position(|b| *b == cfg.voice_model).unwrap_or(1);
            if ui.segments(630, Rect::new(x, y - 17.0, w, 34.0), &[tr("Leggero", "Light"), tr("Preciso", "Precise"), tr("Massimo", "Best")], &mut i) {
                cfg.voice_model = V[i].into();
                (live, done) = (true, true);
            }
            y += 42.0;
            let q = tr("Esci da NUBI", "Quit NUBI");
            let qw = ui.t.width(q, 13.0, Face::Bold);
            ui.say(concat!("NUBI ", env!("CARGO_PKG_VERSION")), x, y, 13.0, Face::Medium, 0.5);
            let r = Rect::new(x + w - qw - 12.0, y - 14.0, qw + 24.0, 28.0);
            let a = if ui.hot(&r) { 1.0 } else { 0.6 };
            ui.center(q, &r, 13.0, Face::Bold, ui.ink.a(a));
            if ui.click(&r) {
                act = Some(Act::Out(Out::Quit));
            }
        }
    }
    if live || done {
        out.push(Out::Changed(done));
    }
    let _ = ui.accent2;
    act
}
