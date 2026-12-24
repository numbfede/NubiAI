//! Puts the pieces together: one interface thread, and everything else talking to it through a queue.
use super::audio::{Ears, Event as Sound, Tell};
use super::capture::{self, Want, Way};
use super::desktop::{self, bring, cursor, launch, WindowsDesktop, APPS, OWN_ESC, SHOWN_ISLAND};
use super::speak::Mouth;
use super::update;
use super::window::{register, Surface, CLASS};
use super::{load_key, log, pw, save_key, wide};
use crate::actions::shorten;
use crate::agent::{Handle, Hooks};
use crate::brain::{find_claude, try_key, Brains, Session, Stop};
use crate::config::Config;
use crate::strings::{set_italian, tr};
use crate::ui::canvas::{Canvas, Col, Rect};
use crate::ui::field::Key;
use crate::ui::glass::Backdrop;
use crate::ui::island::{In, Island, Out, Pace, View, EDGE, H, W};
use crate::ui::mascot::{self, Mood, Pose};
use crate::ui::pointer;
use crate::ui::text::Text;
use crate::update::{show, Release};
use regex::Regex;
use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Condvar, LazyLock, Mutex};
use std::time::{Duration, Instant};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Globalization::*;
use windows::Win32::Graphics::Dwm::DwmFlush;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::DataExchange::*;
use windows::Win32::System::Memory::*;
use windows::Win32::System::SystemInformation::GetTickCount64;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

const WAKE: u32 = WM_APP + 1;
const TRAY: u32 = WM_APP + 2;
const OPEN: u32 = WM_APP + 3;

static YES: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^(sì|si|ok|okay|va bene|vai|certo|procedi|confermo|fallo|yes|yeah|sure|go ahead|do it)[ .!,]*$").unwrap());
static NO: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\b(no|non|fermo|fermati|stop|annulla|cancel|don't)\b").unwrap());
static HALT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^(stop|ferma(ti)?|basta)[ .!]*$").unwrap());

enum Ev {
    State(String, bool),
    Pointer(i32, i32, String, Option<(i32, i32, i32, i32)>),
    PointerHide,
    Aside,
    Confirm(String),
    Ask(String),
    Finished(String, bool, bool),
    NeedsBrain,
    Sound(Sound),
    TalkKey(bool),
    Stop,
    Fonts(Box<Text>),
    Report(String),
    KeyChecked(Result<Duration, crate::brain::BrainError>),
    /// the result of a check, and whether the user asked for it
    Update(Result<Option<Release>, String>, bool),
}

/// Wakes the interface thread after putting something in its queue.
#[derive(Clone)]
struct Post {
    tx: Sender<Ev>,
    thread: u32,
}
impl Post {
    fn send(&self, e: Ev) {
        let _ = self.tx.send(e);
        self.poke();
    }
    fn poke(&self) {
        let _ = unsafe { PostThreadMessageW(self.thread, WAKE, WPARAM(0), LPARAM(0)) };
    }
}

#[derive(Default)]
struct Answer {
    slot: Mutex<Option<Result<bool, String>>>,
    bell: Condvar,
}
impl Answer {
    fn give(&self, a: Result<bool, String>) {
        *self.slot.lock().unwrap() = Some(a);
        self.bell.notify_all();
    }
    fn wait(&self, stop: &Stop) -> Option<Result<bool, String>> {
        let mut g = self.slot.lock().unwrap();
        loop {
            if stop.load(Ordering::Relaxed) {
                return None;
            }
            if let Some(a) = g.take() {
                return Some(a);
            }
            g = self.bell.wait_timeout(g, Duration::from_millis(80)).unwrap().0;
        }
    }
    fn clear(&self) {
        *self.slot.lock().unwrap() = None;
    }
}

struct Bridge {
    post: Mutex<Post>,
    answer: Arc<Answer>,
}
impl Bridge {
    fn send(&self, e: Ev) {
        self.post.lock().unwrap().send(e);
    }
}
impl Hooks for Bridge {
    fn state(&self, t: &str, acting: bool) {
        self.send(Ev::State(t.into(), acting));
    }
    fn pointer(&self, x: i32, y: i32, l: &str, r: Option<(i32, i32, i32, i32)>) {
        self.send(Ev::Pointer(x, y, l.into(), r));
    }
    fn pointer_hide(&self) {
        self.send(Ev::PointerHide);
    }
    fn step_aside(&self) {
        self.send(Ev::Aside);
    }
    fn confirm(&self, t: &str, stop: &Stop) -> bool {
        self.answer.clear();
        self.send(Ev::Confirm(t.into()));
        matches!(self.answer.wait(stop), Some(Ok(true)))
    }
    fn ask(&self, t: &str, stop: &Stop) -> String {
        self.answer.clear();
        self.send(Ev::Ask(t.into()));
        match self.answer.wait(stop) { Some(Err(s)) => s, _ => String::new() }
    }
    fn finished(&self, t: &str, ok: bool, voice: bool) {
        self.send(Ev::Finished(t.into(), ok, voice));
    }
    fn needs_brain(&self) {
        self.send(Ev::NeedsBrain);
    }
}

// ------------------------------------------------------------------ messages

thread_local! {
    static INBOX: RefCell<Vec<Msg>> = const { RefCell::new(vec![]) };
}
#[derive(Clone, Copy)]
enum Msg {
    In(Kind),
    Move(f32, f32),
    Display,
    Menu,
    TrayClick,
    Open,
}
#[derive(Clone, Copy)]
enum Kind {
    Down,
    Up,
    Char(char),
    Key(u16),
}

unsafe extern "system" fn wndproc(hwnd: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let push = |x| INBOX.with(|i| i.borrow_mut().push(x));
    let xy = || ((lp.0 & 0xFFFF) as i16 as f32, (lp.0 >> 16 & 0xFFFF) as i16 as f32);
    match m {
        WM_MOUSEMOVE => { let (x, y) = xy(); push(Msg::Move(x, y)) }
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
            let (x, y) = xy();
            SetCapture(hwnd);
            push(Msg::Move(x, y));
            push(Msg::In(Kind::Down))
        }
        WM_LBUTTONUP => {
            let _ = ReleaseCapture();
            push(Msg::In(Kind::Up))
        }
        WM_RBUTTONUP => push(Msg::Menu),
        WM_CHAR => {
            thread_local!(static HIGH: std::cell::Cell<u16> = const { std::cell::Cell::new(0) });
            let u = wp.0 as u16;
            if (0xD800..0xDC00).contains(&u) {
                HIGH.set(u); // first half of an emoji
            } else if let Some(Ok(c)) = char::decode_utf16([HIGH.take(), u].into_iter().filter(|v| *v != 0)).next() {
                if !c.is_control() {
                    push(Msg::In(Kind::Char(c)));
                }
            }
        }
        WM_KEYDOWN => push(Msg::In(Kind::Key(wp.0 as u16))),
        WM_DISPLAYCHANGE | WM_DPICHANGED | WM_SETTINGCHANGE => push(Msg::Display),
        WM_SETCURSOR => {
            let c = LoadCursorW(None, IDC_ARROW).unwrap_or_default();
            SetCursor(Some(c));
            return LRESULT(1);
        }
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        TRAY => match lp.0 as u32 & 0xFFFF {
            WM_LBUTTONUP => push(Msg::TrayClick),
            WM_RBUTTONUP | WM_CONTEXTMENU => push(Msg::Menu),
            _ => {}
        },
        OPEN | WM_HOTKEY => push(Msg::Open),
        _ => return DefWindowProcW(hwnd, m, wp, lp),
    }
    LRESULT(0)
}

// ------------------------------------------------------------------ NUBI's own cursor

struct Arrow {
    face: Surface,
    ring: Surface,
    from: (f32, f32),
    to: (f32, f32),
    at: (f32, f32),
    start: Instant,
    label: String,
    rect: Option<(i32, i32, i32, i32)>,
    on: bool,
    settled: bool,
}

impl Arrow {
    fn new() -> windows::core::Result<Arrow> {
        Ok(Arrow { face: Surface::layered(CLASS, 60, 60)?, ring: Surface::layered(CLASS, 60, 60)?, from: (0.0, 0.0), to: (0.0, 0.0), at: (0.0, 0.0), start: Instant::now(), label: String::new(), rect: None, on: false, settled: true })
    }
    fn go(&mut self, x: i32, y: i32, label: String, rect: Option<(i32, i32, i32, i32)>, home: (f32, f32)) {
        self.from = if self.on { self.at } else { home };
        self.to = (x as f32, y as f32);
        (self.start, self.label, self.rect, self.on, self.settled) = (Instant::now(), label, rect, true, false);
        self.ring.hide();
    }
    fn hide(&mut self) {
        if self.on {
            self.face.hide();
            self.ring.hide();
        }
        self.on = false;
    }
    fn frame(&mut self, t: &mut Text, cfg: &Config) -> windows::core::Result<()> {
        if !self.on || self.settled {
            return Ok(());
        }
        let (accent, accent2) = (Col::hex(&cfg.accent), Col::hex(&cfg.accent2));
        let secs = self.start.elapsed().as_secs_f32();
        let u = if cfg.motion == 0.0 { 1.0 } else { (secs / 0.22).min(1.0) };
        let e = 1.0 - (1.0 - u).powi(3);
        let lift = -46.0 * 4.0 * u * (1.0 - u) * cfg.motion;
        self.at = (self.from.0 + (self.to.0 - self.from.0) * e, self.from.1 + (self.to.1 - self.from.1) * e + lift);
        let (mon, dpi) = monitor(POINT { x: self.to.0 as i32, y: self.to.1 as i32 });
        let k = dpi * cfg.scale.min(1.3);
        let press = if u >= 1.0 { (1.0 - (secs - 0.22) / 0.30).clamp(0.0, 1.0) } else { 0.0 };
        let (lw, lh) = pointer::size(t, &self.label);
        let flip = self.to.0 + lw * k > mon.right as f32;
        let (pw_, ph) = ((lw * k).ceil() as i32, (lh * k).ceil() as i32);
        self.face.resize(pw_, ph)?;
        let mut c = Canvas::new(pw_ as usize, ph as usize, k);
        pointer::draw(&mut c, t, lw, &self.label, flip, press, accent, accent2);
        let tip = pointer::tip(lw, flip);
        self.face.present(&c, (self.at.0 - tip.0 * k) as i32, (self.at.1 - tip.1 * k) as i32)?;
        if let Some(r) = self.rect.filter(|r| u >= 1.0 && r.2 - r.0 < 1600 && r.3 - r.1 < 900) {
            let pad = (12.0 * k) as i32;
            let (rw, rh) = (r.2 - r.0 + 2 * pad, r.3 - r.1 + 2 * pad);
            self.ring.resize(rw, rh)?;
            let mut c = Canvas::new(rw as usize, rh as usize, k);
            pointer::ring(&mut c, rw as f32 / k, rh as f32 / k, ((secs - 0.22) / 0.12).clamp(0.0, 1.0), accent, accent2);
            self.ring.present(&c, r.0 - pad, r.1 - pad)?;
        }
        self.settled = u >= 1.0 && press == 0.0;
        Ok(())
    }
}

/// Work area and scale of the monitor around a point.
fn monitor(p: POINT) -> (RECT, f32) {
    unsafe {
        let m = MonitorFromPoint(p, MONITOR_DEFAULTTONEAREST);
        let mut i = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(m, &mut i);
        let (mut x, mut y) = (96, 96);
        let _ = GetDpiForMonitor(m, MDT_EFFECTIVE_DPI, &mut x, &mut y);
        (i.rcWork, x as f32 / 96.0)
    }
}

fn icon(cfg: &Config) -> HICON {
    let n = 64;
    let mut c = Canvas::new(n, n, 1.0);
    mascot::draw(&mut c, Rect::new(-5.0, -6.0, 74.0, 74.0), &Pose { mood: Mood::Idle, time: 1.0, since: 9.0, look: (0.0, 0.0), level: 0.0, motion: 0.0, sway: 0.0 }, Col::hex(&cfg.cloud), Col::hex(&cfg.hat), Col::hex(&cfg.accent2));
    let bytes: Vec<u8> = c.px.iter().flat_map(|p| {
        let a = p[3].max(1) as u32; // icons want straight alpha
        let u = |v: u8| (v as u32 * 255 / a).min(255) as u8;
        [u(p[2]), u(p[1]), u(p[0]), p[3]]
    }).collect();
    unsafe { CreateIcon(None, n as i32, n as i32, 1, 32, vec![0xFFu8; n * n / 8].as_ptr(), bytes.as_ptr()).unwrap_or_default() }
}

fn tray(hwnd: HWND, cfg: &Config, what: NOTIFY_ICON_MESSAGE) {
    let mut d = NOTIFYICONDATAW { cbSize: size_of::<NOTIFYICONDATAW>() as u32, hWnd: hwnd, uID: 1, uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP, uCallbackMessage: TRAY, hIcon: icon(cfg), ..Default::default() };
    d.szTip[..4].copy_from_slice(&"NUBI".encode_utf16().collect::<Vec<_>>());
    unsafe {
        let _ = Shell_NotifyIconW(what, &d);
        let _ = DestroyIcon(d.hIcon);
    }
}

fn clipboard() -> String {
    unsafe {
        if OpenClipboard(None).is_err() {
            return String::new();
        }
        let s = GetClipboardData(13).ok().map(|g| {
            let g = HGLOBAL(g.0);
            let p = GlobalLock(g) as *const u16;
            let s = if p.is_null() { String::new() } else { PCWSTR(p).to_string().unwrap_or_default() };
            let _ = GlobalUnlock(g);
            s
        });
        let _ = CloseClipboard();
        s.unwrap_or_default()
    }
}
fn copy(s: &str) {
    let v = wide(s);
    unsafe {
        if OpenClipboard(None).is_err() {
            return;
        }
        let _ = EmptyClipboard();
        if let Ok(g) = GlobalAlloc(GMEM_MOVEABLE, v.len() * 2) {
            let p = GlobalLock(g) as *mut u16;
            std::ptr::copy_nonoverlapping(v.as_ptr(), p, v.len());
            let _ = GlobalUnlock(g);
            let _ = SetClipboardData(13, Some(HANDLE(g.0)));
        }
        let _ = CloseClipboard();
    }
}

fn system_language() -> String {
    let id = unsafe { GetUserDefaultUILanguage() };
    let mut b = [0u16; 16];
    let n = unsafe { LCIDToLocaleName(id as u32, Some(&mut b), 0) };
    let s = String::from_utf16_lossy(&b[..(n.max(1) - 1) as usize]);
    s.split('-').next().filter(|s| s.len() == 2).unwrap_or("en").to_string()
}

// ------------------------------------------------------------------ the app

struct App {
    cfg: Arc<Mutex<Config>>,
    key: Arc<Mutex<String>>,
    island: Island,
    surf: Surface,
    canvas: Canvas,
    text: Text,
    can_hide: bool,
    composed: bool,
    capture: Arc<capture::Shared>,
    arrow: Arrow,
    agent: Handle,
    answer: Arc<Answer>,
    ears: Ears,
    mouth: Mouth,
    post: Post,
    k: f32,
    origin: (i32, i32),
    work: RECT,
    anchor: (f32, f32), // screen pixels
    grab: Option<((i32, i32), (f32, f32))>,
    return_to: HWND,
    aside: Option<Instant>,
    away: bool, // a full-screen game or film is running
    held: bool,
    recording: bool,
    see_through: Option<bool>,
    focused: Option<Instant>,
    drawn: Instant,
    worst_ms: f32,
    failures: u32,
    hub: HWND,
    /// a checked new version, waiting for a quiet moment
    fresh: Option<Release>,
    looking: bool,
    next_look: Instant,
    touched: Instant,
    newborn: bool,
    quit: bool,
}

impl App {
    fn relayout(&mut self) -> windows::core::Result<()> {
        let cfg = self.cfg.lock().unwrap().clone();
        let p = POINT { x: self.anchor.0 as i32, y: self.anchor.1 as i32 };
        let (work, dpi) = monitor(p);
        self.work = work;
        let k = dpi * cfg.scale;
        let (cw, ch) = ((W * k).ceil() as i32, (H * k).ceil() as i32);
        self.surf.resize(cw, ch)?;
        if (self.canvas.w, self.canvas.h) != (cw as usize, ch as usize) {
            self.canvas = Canvas::new(cw as usize, ch as usize, k);
        }
        self.canvas.k = k;
        self.k = k;
        // keep the resting drop inside the screen
        let (mx, top, low) = (46.0 * k, 46.0 * k, 34.0 * k);
        self.anchor.0 = self.anchor.0.clamp(work.left as f32 + mx, (work.right as f32 - mx).max(work.left as f32 + mx));
        self.anchor.1 = self.anchor.1.clamp(work.top as f32 + top, (work.bottom as f32 - low).max(work.top as f32 + top));
        self.place();
        Ok(())
    }
    fn place(&mut self) {
        let up = self.anchor.1 > (self.work.top + self.work.bottom) as f32 / 2.0;
        self.island.upward = up;
        let ay = if up { H - EDGE } else { EDGE };
        self.island.anchor = (W / 2.0, ay);
        self.origin = ((self.anchor.0 - W / 2.0 * self.k).round() as i32, (self.anchor.1 - ay * self.k).round() as i32);
        let l = |v: i32, o: i32| (v - o) as f32 / self.k;
        let (x, y) = (l(self.work.left, self.origin.0), l(self.work.top, self.origin.1));
        self.island.visible = Rect::new(x, y, l(self.work.right, self.origin.0) - x, l(self.work.bottom, self.origin.1) - y);
    }
    fn from_config(&mut self) {
        let at = self.cfg.lock().unwrap().at;
        let w = self.work;
        self.anchor = (w.left as f32 + at.0 * (w.right - w.left) as f32, w.top as f32 + at.1 * (w.bottom - w.top) as f32);
    }

    fn setup_voice(&self) {
        let c = self.cfg.lock().unwrap().clone();
        let language = if c.language == "auto" { system_language() } else { c.language };
        let _ = self.ears.tx.send(Tell::Setup { hands_free: c.hands_free, model: c.voice_model, language });
    }
    fn exclude(&mut self) {
        let recordable = self.cfg.lock().unwrap().recordable;
        self.can_hide = self.surf.exclude(!recordable) && !recordable;
        SHOWN_ISLAND.store(if self.can_hide { 0 } else { self.surf.hwnd.0 as isize }, Ordering::Relaxed);
        self.see_through = None;
    }

    fn talk(&mut self, held: bool) {
        self.mouth.hush();
        self.recording = true;
        if !matches!(self.island.view, View::Confirm { .. } | View::Question { .. }) {
            self.island.show(View::Listen { held });
        }
        let _ = self.ears.tx.send(Tell::Start { auto: !held });
    }
    fn halt(&mut self) {
        self.agent.stop();
        self.mouth.hush();
        if self.recording {
            self.recording = false;
            let _ = self.ears.tx.send(Tell::Cancel);
        }
        if !self.agent.busy.load(Ordering::Relaxed) && !matches!(self.island.view, View::Settings) {
            self.island.show(View::Idle);
        }
    }
    fn note(&mut self, text: &str, ok: bool) {
        let secs = (2.2 + text.chars().count() as f32 * 0.065).clamp(2.6, 16.0);
        self.island.show_for(View::Note { text: text.into(), ok }, secs);
    }
    fn busy(&mut self, text: &str, acting: bool) {
        self.island.show(View::Busy { text: text.into(), acting });
    }

    fn heard(&mut self, s: String) {
        let s = s.trim().to_string();
        match &self.island.view {
            // Anything that isn't a clear yes or no leaves the question open.
            View::Confirm { .. } => {
                if YES.is_match(&s) {
                    self.reply(Ok(true));
                } else if NO.is_match(&s) {
                    self.reply(Ok(false));
                }
            }
            View::Question { .. } => self.reply(Err(s)),
            _ if HALT.is_match(&s) => self.halt(),
            _ => {
                let s = crate::voice::tidy(&s);
                self.busy(&format!("«{}»", shorten(&s, 48)), false);
                self.agent.submit(&s, true);
            }
        }
    }
    fn reply(&mut self, r: Result<bool, String>) {
        self.busy(tr("Ci penso", "Thinking"), false);
        self.answer.give(r);
    }

    fn event(&mut self, e: Ev) {
        let quiet = matches!(self.island.view, View::Listen { .. } | View::Type | View::Settings);
        match e {
            Ev::State(t, a) => if !quiet { self.busy(&t, a) },
            Ev::Pointer(x, y, l, r) => {
                let home = self.anchor;
                self.arrow.go(x, y, l, r, home);
            }
            Ev::PointerHide => self.arrow.hide(),
            Ev::Aside => {
                self.surf.hide();
                self.aside = Some(Instant::now() + Duration::from_millis(450));
            }
            Ev::Confirm(t) => self.island.show(View::Confirm { text: t }),
            Ev::Ask(t) => self.island.show(View::Question { text: t }),
            Ev::Finished(t, ok, voice) => if !quiet {
                self.note(&t, ok);
                if voice && ok && self.cfg.lock().unwrap().speak {
                    self.mouth.say(&t);
                }
            },
            Ev::NeedsBrain => {
                self.mouth.hush();
                self.island.show_brain_settings();
            }
            Ev::TalkKey(true) if !self.held => {
                self.held = true;
                self.talk(true);
            }
            Ev::TalkKey(false) if self.held => {
                self.held = false;
                let _ = self.ears.tx.send(Tell::Finish);
            }
            Ev::TalkKey(_) => {}
            Ev::Stop => self.halt(),
            Ev::Sound(s) => self.sound(s),
            Ev::Fonts(t) => self.text = *t,
            Ev::Update(r, asked) => {
                self.looking = false;
                match r {
                    Ok(Some(r)) if asked => self.become_new(r),
                    Ok(Some(r)) => self.fresh = Some(r),
                    Ok(None) if asked => self.note(&format!("{} {}", tr("Sono già all'ultima versione, la", "I'm already the latest version,"), env!("CARGO_PKG_VERSION")), true),
                    Ok(None) => {}
                    Err(e) => {
                        log(&format!("update: {e}"));
                        self.next_look = Instant::now() + Duration::from_secs(3600);
                        if asked {
                            self.note(tr("Non riesco ad aggiornarmi adesso. Riprova più tardi.", "I can't update right now. Try again later."), false);
                        }
                    }
                }
            }
            Ev::KeyChecked(r) => {
                self.island.key_check = Some(Some(match r {
                    Ok(t) => Ok(format!("{} {:.1} s", tr("Funziona, risponde in", "It works, answers in"), t.as_secs_f32())),
                    Err(e) => Err(e.text()),
                }));
            }
            Ev::Report(s) => {
                log(&s);
                copy(&s);
                self.note(tr("Diagnosi copiata: ora puoi incollarla.", "Report copied: you can paste it now."), true);
            }
        }
    }
    fn sound(&mut self, s: Sound) {
        let mine = matches!(self.island.view, View::Listen { .. } | View::Idle | View::Note { .. }) || self.recording;
        match s {
            Sound::Name => if !matches!(self.island.view, View::Confirm { .. } | View::Question { .. } | View::Type | View::Settings) {
                self.island.show_for(View::Listen { held: true }, 7.5);
            },
            Sound::Working => if matches!(self.island.view, View::Listen { .. }) { self.busy(tr("Un attimo", "One moment"), false) },
            Sound::Loading(t) => if !matches!(self.island.view, View::Type | View::Settings) { self.busy(&t, false) },
            Sound::Text(t) => {
                self.recording = false;
                self.heard(t);
            }
            Sound::Called(t) => if !matches!(self.island.view, View::Type | View::Settings) { self.heard(t) },
            Sound::Nothing => {
                let asked = self.recording;
                self.recording = false;
                if matches!(self.island.view, View::Listen { .. } | View::Busy { .. }) && !self.agent.busy.load(Ordering::Relaxed) {
                    if asked { self.note(tr("Non ho sentito niente, riprova.", "I didn't catch that, try again."), false) } else { self.island.show(View::Idle) }
                }
            }
            Sound::Error(e) => {
                self.recording = false;
                log(&e);
                if mine || !self.agent.busy.load(Ordering::Relaxed) {
                    self.note(&shorten(&e, 200), false);
                }
            }
        }
    }

    fn output(&mut self, o: Out) {
        match o {
            Out::Submit(s) => {
                self.focus_back();
                self.agent.submit(&s, false);
            }
            Out::Talk => {
                self.focus_back();
                self.talk(false)
            }
            Out::TalkEnd => { let _ = self.ears.tx.send(Tell::Finish); }
            Out::TalkCancel => { let _ = self.ears.tx.send(Tell::Cancel); }
            Out::Stop => self.halt(),
            Out::Answer(b) => self.reply(Ok(b)),
            Out::Reply(s) => {
                self.focus_back();
                self.reply(Err(s))
            }
            Out::Changed(done) => {
                let new = self.island.cfg.clone();
                let old = std::mem::replace(&mut *self.cfg.lock().unwrap(), new.clone());
                if done {
                    if let Err(e) = new.save() {
                        log(&format!("settings: {e}"));
                    }
                }
                if old.scale != new.scale {
                    let _ = self.relayout();
                }
                if old.recordable != new.recordable {
                    self.exclude();
                }
                if (old.hands_free, &old.voice_model, &old.language) != (new.hands_free, &new.voice_model, &new.language) {
                    self.setup_voice();
                }
                if done {
                    tray(self.surf.hwnd, &new, NIM_MODIFY);
                }
            }
            Out::SaveKey(k) => {
                if save_key(&k) {
                    *self.key.lock().unwrap() = k.clone();
                    self.island.has_key = true;
                    self.island.key_check = Some(None);
                    let (c, p) = (self.cfg.lock().unwrap().clone(), self.post.clone());
                    std::thread::spawn(move || p.send(Ev::KeyChecked(try_key(&c, &k))));
                } else {
                    self.note(tr("Windows non mi ha lasciato salvare la chiave.", "Windows didn't let me save the key."), false);
                }
            }
            Out::OpenUrl(u) => { let _ = launch(u); }
            Out::Copy(s) => copy(&s),
            Out::Drag(..) => {
                let now = cursor();
                let (from, anchor) = *self.grab.get_or_insert((now, self.anchor));
                self.anchor = (anchor.0 + (now.0 - from.0) as f32, anchor.1 + (now.1 - from.1) as f32);
                let _ = self.relayout();
            }
            Out::DragEnd => {
                self.grab = None;
                let w = self.work;
                let mut x = (self.anchor.0 - w.left as f32) / (w.right - w.left).max(1) as f32;
                if (x - 0.5).abs() < 0.03 {
                    x = 0.5; // it likes the middle
                    self.anchor.0 = (w.left + w.right) as f32 / 2.0;
                    self.place();
                }
                let at = (x, (self.anchor.1 - w.top as f32) / (w.bottom - w.top).max(1) as f32);
                self.island.cfg.at = at;
                self.cfg.lock().unwrap().at = at;
                let _ = self.island.cfg.save();
            }
            Out::Focus(true) => {
                let f = unsafe { GetForegroundWindow() };
                if f != self.surf.hwnd {
                    self.return_to = f;
                }
                bring(self.surf.hwnd);
                let _ = unsafe { SetFocus(Some(self.surf.hwnd)) };
            }
            Out::Focus(false) => self.focus_back(),
            Out::Quit => self.quit = true,
        }
    }
    fn focus_back(&mut self) {
        if unsafe { GetForegroundWindow() } == self.surf.hwnd && unsafe { IsWindow(Some(self.return_to)) }.as_bool() {
            bring(self.return_to);
        }
    }

    fn menu(&mut self) {
        unsafe {
            let Ok(m) = CreatePopupMenu() else { return };
            for (id, s) in [(1, tr("Scrivi a NUBI", "Type to NUBI")), (2, tr("Impostazioni", "Settings")), (5, tr("Cerca aggiornamenti", "Check for updates")), (3, tr("Copia diagnosi", "Copy diagnostics")), (4, tr("Esci", "Quit"))] {
                let t = wide(s);
                let _ = AppendMenuW(m, MF_STRING, id, pw(&t));
            }
            let _ = SetForegroundWindow(self.surf.hwnd); // or the menu won't close by itself
            let (x, y) = cursor();
            let r = TrackPopupMenu(m, TPM_RETURNCMD | TPM_NONOTIFY, x, y, None, self.surf.hwnd, None);
            let _ = DestroyMenu(m);
            match r.0 {
                1 => self.island.show(View::Type),
                2 => self.island.show(View::Settings),
                3 => self.report(),
                4 => self.quit = true,
                5 => {
                    self.busy(tr("Cerco aggiornamenti", "Looking for updates"), false);
                    self.look_for_update(true);
                }
                _ => {}
            }
        }
    }

    fn look_for_update(&mut self, asked: bool) {
        if std::mem::replace(&mut self.looking, true) {
            return;
        }
        // a version that failed before gets another chance only when asked for
        let skip = if asked { String::new() } else { self.island.cfg.skip_update.clone() };
        let p = self.post.clone();
        std::thread::spawn(move || p.send(Ev::Update(update::fetch(&skip), asked)));
    }
    fn updates(&mut self) {
        let now = Instant::now();
        if self.fresh.is_none() && self.island.cfg.auto_update && now > self.next_look {
            self.next_look = now + Duration::from_secs(6 * 3600);
            self.look_for_update(false);
        }
        // never in the middle of something
        let quiet = self.island.view == View::Idle && !self.recording && !self.agent.busy.load(Ordering::Relaxed) && self.touched.elapsed() > Duration::from_secs(15);
        if quiet && self.island.cfg.auto_update {
            if let Some(r) = self.fresh.take() {
                self.become_new(r);
            }
        }
    }
    fn become_new(&mut self, r: Release) {
        let _ = self.island.cfg.save();
        let _ = unsafe { UnregisterHotKey(Some(self.hub), 1) }; // the new one needs it
        if update::swap(&r) {
            self.quit = true;
            return;
        }
        let _ = unsafe { RegisterHotKey(Some(self.hub), 1, MOD_CONTROL | MOD_ALT | MOD_NOREPEAT, VK_SPACE.0 as u32).or_else(|_| RegisterHotKey(Some(self.hub), 1, MOD_CONTROL | MOD_SHIFT | MOD_NOREPEAT, VK_SPACE.0 as u32)) };
        self.island.cfg.skip_update = show(r.version);
        *self.cfg.lock().unwrap() = self.island.cfg.clone();
        let _ = self.island.cfg.save();
        self.note(&format!("{} {} {}", tr("La versione", "Version"), show(r.version), tr("non parte su questo PC: resto quella di prima.", "doesn't start on this PC: I'm staying as I was.")), false);
    }

    /// What works on this PC, for the clipboard. No personal data, no key.
    fn report(&mut self) {
        let c = self.cfg.lock().unwrap().clone();
        let (key, post) = (self.key.lock().unwrap().clone(), self.post.clone());
        let mut s = format!("NUBI {}\nWindow: {}, scale {:.2}\nGlass: {}, capture {:.1} ms, slowest frame {:.1} ms\nApps found: {}\nUpdates: {}\n", env!("CARGO_PKG_VERSION"),
            if self.composed { "DirectComposition" } else { "layered" }, self.k, if c.recordable { "windows beneath" } else if self.can_hide { "live screen" } else { "exclusion refused, windows beneath" },
            self.capture.took_us.load(Ordering::Relaxed) as f32 / 1000.0, self.worst_ms, APPS.load(Ordering::Relaxed),
            if !c.auto_update { "off".into() } else if c.skip_update.is_empty() { "on".to_string() } else { format!("on, {} didn't start", c.skip_update) });
        let steps = crate::agent::TRACE.lock().unwrap().clone();
        self.busy(tr("Controllo tutto", "Checking everything"), false);
        std::thread::spawn(move || {
            let t = Instant::now();
            s += &match WindowsDesktop::new().map(|mut d| crate::agent::Desktop::snapshot(&mut d)) {
                Ok(x) => format!("Screen reading: {}{} items in {} ({} ms)\n", if x.elements.is_empty() { "FAIL " } else { "" }, x.elements.len(), x.proc, t.elapsed().as_millis()),
                Err(e) => format!("Screen reading: FAIL {e}\n"),
            };
            use cpal::traits::{DeviceTrait, HostTrait};
            s += &match cpal::default_host().default_input_device().map(|d| d.default_input_config()) {
                Some(Ok(c)) => format!("Microphone: {} Hz, {} channels, {:?}\n", c.sample_rate().0, c.channels(), c.sample_format()),
                Some(Err(e)) => format!("Microphone: FAIL {e}\n"),
                None => "Microphone: FAIL none found\n".into(),
            };
            s += &format!("Screens: {}\n", unsafe { GetSystemMetrics(SM_CMONITORS) });
            s += &format!("Latest request:\n{}\n", steps.iter().map(|x| format!("  {x}")).collect::<Vec<_>>().join("\n"));
            let models = std::fs::read_dir(crate::config::data_dir().join("models")).map(|d| d.flatten().map(|f| f.file_name().to_string_lossy().into_owned()).collect::<Vec<_>>().join(", ")).unwrap_or_default();
            s += &format!("Speech models: {}\n", if models.is_empty() { "none yet" } else { &models });
            let stop = Stop::default();
            let ask = |b: &mut dyn Session| -> Result<String, String> {
                let t = Instant::now();
                b.send("No screen this time. Answer with done and the text \"ciao\".", None).map_err(|e| e.text())?;
                let (mut all, mut first) = (String::new(), None);
                while let Some(p) = b.next(&stop).map_err(|e| e.text())? {
                    first.get_or_insert(t.elapsed().as_millis());
                    all += &p;
                }
                if all.contains("done") { Ok(format!("OK, first word after {} ms", first.unwrap_or(0))) } else { Err(shorten(&all, 120)) }
            };
            let show = |r: Result<String, String>| r.unwrap_or_else(|e| format!("FAIL {e}"));
            s += &format!("NVIDIA: {}\n", if key.is_empty() { "no key".into() } else {
                show(try_key(&c, &key).map(|t| format!("OK, first word after {} ms", t.as_millis())).map_err(|e| format!("{e:?}")))
            });
            s += &format!("Claude: {}\n", if find_claude().is_none() { "not installed".into() } else {
                show(crate::brain::Claude::start(&c, None).map_err(|e| e.text()).and_then(|mut b| ask(&mut b)))
            });
            post.send(Ev::Report(s));
        });
    }

    fn message(&mut self, m: Msg) {
        match m {
            Msg::Move(x, y) => self.island.input(In::Move(x / self.k, y / self.k)),
            Msg::In(Kind::Down) => {
                self.grab = Some((cursor(), self.anchor));
                self.island.input(In::Down);
            }
            Msg::In(Kind::Up) => self.island.input(In::Up),
            Msg::In(Kind::Char(c)) => self.island.input(In::Char(c)),
            Msg::In(Kind::Key(v)) => {
                let (ctrl, shift) = (desktop::down(0x11), desktop::down(0x10));
                let k = match v {
                    0x25 => Key::Left, 0x27 => Key::Right, 0x24 => Key::Home, 0x23 => Key::End, 0x08 => Key::Back, 0x2E => Key::Delete, 0x0D => Key::Enter,
                    0x1B => Key::Esc, 0x26 => Key::Up, 0x28 => Key::Down, 0x09 => Key::Tab,
                    0x41 if ctrl => return self.island.input(In::SelectAll),
                    0x43 if ctrl => return self.island.input(In::Copy(false)),
                    0x58 if ctrl => return self.island.input(In::Copy(true)),
                    0x56 if ctrl => return self.island.input(In::Paste(clipboard())),
                    _ => return,
                };
                self.island.input(In::Key(k, ctrl, shift));
            }
            Msg::Display => {
                let _ = self.relayout();
            }
            Msg::Menu => self.menu(),
            Msg::TrayClick | Msg::Open => if !matches!(self.island.view, View::Confirm { .. } | View::Question { .. }) { self.island.show(View::Type) },
        }
    }

    fn draw(&mut self) -> windows::core::Result<()> {
        let dt = self.drawn.elapsed().as_secs_f32();
        self.drawn = Instant::now();
        let back = self.capture.out.lock().unwrap().clone().unwrap_or_default();
        self.canvas.clear();
        self.island.level = f32::from_bits(self.ears.level.load(Ordering::Relaxed));
        let c = cursor();
        let face = (self.origin.0 as f32 + W / 2.0 * self.k, self.anchor.1);
        self.island.look = (((c.0 as f32 - face.0) / 700.0).clamp(-1.0, 1.0), ((c.1 as f32 - face.1) / 500.0).clamp(-1.0, 1.0));
        let t = Instant::now();
        let out = self.island.frame(dt, &back, &mut self.canvas, &mut self.text);
        self.worst_ms = (self.worst_ms * 0.995).max(t.elapsed().as_secs_f32() * 1000.0);
        self.surf.present(&self.canvas, self.origin.0, self.origin.1)?;
        for o in out {
            self.output(o);
        }
        // ask for the part of the screen the glass needs
        let e = self.island.extent();
        let q = |v: f32| (v * self.k).round() as i32;
        // steps of 64 pixels: the picture isn't resized at every frame of an animation
        let (x0, y0) = (q(e.x).div_euclid(64) * 64, q(e.y).div_euclid(64) * 64);
        let (x1, y1) = ((q(e.right()) + 63).div_euclid(64) * 64, (q(e.bottom()) + 63).div_euclid(64) * 64);
        let live = self.island.pace() == Pace::Full;
        let way = if self.can_hide { Way::Screen } else { Way::Beneath };
        self.capture.want(Want {
            way, x: self.origin.0 + x0, y: self.origin.1 + y0, w: x1 - x0, h: y1 - y0, cx: x0, cy: y0, blur: 12.0 * self.k,
            every_ms: match (way, live) { (Way::Screen, true) => 33, (Way::Screen, _) => 110, (_, true) => 90, _ => 350 }, island: self.surf.hwnd.0 as isize,
        });
        Ok(())
    }

    fn run(mut self, rx: Receiver<Ev>) -> windows::core::Result<()> {
        let mut last_check = Instant::now();
        let mut last_back: Option<Arc<Backdrop>> = None;
        while !self.quit {
            unsafe {
                let mut m = MSG::default();
                while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() {
                    if m.message == WM_QUIT {
                        self.quit = true;
                    }
                    let _ = TranslateMessage(&m);
                    DispatchMessageW(&m);
                }
            }
            let mut fresh = false;
            for m in INBOX.with(|i| std::mem::take(&mut *i.borrow_mut())) {
                self.message(m);
                self.touched = Instant::now();
                fresh = true;
            }
            while let Ok(e) = rx.try_recv() {
                self.event(e);
                fresh = true;
            }
            // clicking elsewhere puts the box away, once it has really had the keyboard for a moment
            if self.island.view == View::Type {
                let f = unsafe { GetForegroundWindow() };
                if f == self.surf.hwnd {
                    self.focused.get_or_insert_with(Instant::now);
                } else if self.focused.is_some_and(|t| t.elapsed() > Duration::from_millis(500)) && !f.is_invalid() {
                    self.island.show(View::Idle);
                    fresh = true;
                }
            } else {
                self.focused = None;
            }
            // clicks go through wherever there is no glass
            let c = cursor();
            let local = ((c.0 - self.origin.0) as f32 / self.k, (c.1 - self.origin.1) as f32 / self.k);
            let over = self.island.hit(local.0, local.1);
            if self.see_through != Some(!over) {
                self.surf.see_through(!over);
                self.see_through = Some(!over);
                self.island.input(if over { In::Move(local.0, local.1) } else { In::Leave });
                fresh = true;
            }
            if last_check.elapsed() > Duration::from_millis(1500) {
                last_check = Instant::now();
                self.updates();
                if !self.away {
                    self.surf.raise();
                }
                let full = unsafe { SHQueryUserNotificationState() }.is_ok_and(|s| s == QUNS_RUNNING_D3D_FULL_SCREEN || s == QUNS_BUSY);
                let away = full && self.island.view == View::Idle;
                if away != self.away {
                    self.away = away;
                    if away { self.surf.hide() }
                    fresh = true;
                }
            }
            let back = self.capture.out.lock().unwrap().clone();
            let new_back = match (&back, &last_back) { (Some(a), Some(b)) => !Arc::ptr_eq(a, b), (a, b) => a.is_some() != b.is_some() };
            let every = match self.island.pace() { Pace::Full => 6, Pace::Calm => 45, Pace::Slow => 240 };
            let hidden = self.away || self.aside.is_some_and(|t| t > Instant::now());
            if !hidden && (fresh || new_back || self.drawn.elapsed().as_millis() >= every) {
                self.aside = None;
                last_back = back;
                match self.draw() {
                    Ok(()) => {
                        self.failures = 0;
                        if std::mem::take(&mut self.newborn) {
                            update::ready();
                        }
                    }
                    Err(e) => {
                        // the graphics driver was reset or updated: start the window again
                        self.failures += 1;
                        log(&format!("drawing: {e}"));
                        if self.failures > 6 {
                            return Err(e);
                        }
                        std::thread::sleep(Duration::from_millis(300));
                        tray(self.surf.hwnd, &self.island.cfg, NIM_DELETE);
                        (self.surf, self.composed) = Surface::island(10, 10, self.failures > 3)?;
                        self.exclude();
                        self.relayout()?;
                        tray(self.surf.hwnd, &self.island.cfg, NIM_ADD);
                    }
                }
            }
            self.arrow.frame(&mut self.text, &self.island.cfg)?;
            let live = !hidden && (self.island.pace() == Pace::Full || (self.arrow.on && !self.arrow.settled));
            if live {
                let t = Instant::now();
                let _ = unsafe { DwmFlush() };
                // where the compositor doesn't pace us, do it ourselves
                std::thread::sleep(Duration::from_millis(5).saturating_sub(t.elapsed()));
            } else {
                unsafe { MsgWaitForMultipleObjectsEx(None, 40, QS_ALLINPUT, MWMO_INPUTAVAILABLE) };
            }
        }
        tray(self.surf.hwnd, &self.island.cfg, NIM_DELETE);
        self.surf.hide();
        self.arrow.hide();
        self.capture.quit();
        self.mouth.hush();
        Ok(())
    }
}

/// The talk key and Esc Esc, by looking at the keyboard state: no hooks, nothing recorded.
fn watch_keys(cfg: Arc<Mutex<Config>>, post: Post, quit: Arc<AtomicBool>) {
    let (mut since, mut talking, mut esc_was, mut last_esc) = (None::<Instant>, false, false, None::<Instant>);
    let mut talk = 0xA3;
    let mut n = 0u32;
    while !quit.load(Ordering::Relaxed) {
        std::thread::sleep(Duration::from_millis(12));
        if n % 40 == 0 {
            talk = desktop::vk(&cfg.lock().unwrap().talk_key).unwrap_or(0xA3);
        }
        n = n.wrapping_add(1);
        if desktop::down(talk) {
            let s = *since.get_or_insert_with(Instant::now);
            if !talking && s.elapsed() > Duration::from_millis(170) {
                talking = true;
                post.send(Ev::TalkKey(true));
            }
        } else {
            since = None;
            if std::mem::take(&mut talking) {
                post.send(Ev::TalkKey(false));
            }
        }
        let esc = desktop::down(0x1B);
        let own = unsafe { GetTickCount64() }.saturating_sub(OWN_ESC.load(Ordering::Relaxed)) < 400;
        if esc && !esc_was && !own {
            if last_esc.is_some_and(|t| t.elapsed() < Duration::from_millis(500)) {
                post.send(Ev::Stop);
            }
            last_esc = Some(Instant::now());
        }
        esc_was = esc;
    }
}

pub fn run() -> windows::core::Result<()> {
    // started by the version it replaces, which is still running and waiting for a sign
    let updated = std::env::args().any(|a| a == "--updated");
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _one = CreateMutexW(None, true, w!("Local\\NUBI-one"));
        if GetLastError() == ERROR_ALREADY_EXISTS && !updated {
            // already running: just open the box
            if let Ok(old) = FindWindowExW(None, None, w!("NubiHub"), None) {
                let _ = AllowSetForegroundWindow(ASFW_ANY);
                let _ = PostMessageW(Some(old), OPEN, WPARAM(0), LPARAM(0));
            }
            return Ok(());
        }
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }
    std::panic::set_hook(Box::new(|p| log(&format!("panic: {p}"))));
    let config = Config::load();
    let lang = if config.language == "auto" { system_language() } else { config.language.clone() };
    set_italian(lang == "it");
    if let Some(i) = std::env::args().position(|a| a == "--look") {
        use crate::agent::Desktop;
        let app = std::env::args().skip(i + 1).collect::<Vec<_>>().join(" ");
        let out = WindowsDesktop::new().map(|mut d| match d.focus(&app) {
            Ok(()) => { let s = d.snapshot(); format!("{} items\n{}", s.elements.len(), s.describe()) }
            Err(e) => format!("FAIL {e}"),
        });
        let _ = std::fs::write(crate::config::data_dir().join("look.txt"), out.unwrap_or_else(|e| e));
        return Ok(());
    }
    if let Some(i) = std::env::args().position(|a| a == "--ask") {
        ask(&std::env::args().skip(i + 1).collect::<Vec<_>>().join(" "));
        return Ok(());
    }
    if let Some(i) = std::env::args().position(|a| a == "--check") {
        check(&std::env::args().skip(i + 1).collect::<Vec<_>>().join(" "));
        return Ok(());
    }
    register(CLASS, Some(wndproc));
    register("NubiHub", Some(wndproc));
    let hub = super::window::create("NubiHub", WINDOW_EX_STYLE(0))?;
    // the Claude app uses Ctrl+Alt+Space too: then Ctrl+Shift+Space does it
    let hot = unsafe { RegisterHotKey(Some(hub), 1, MOD_CONTROL | MOD_ALT | MOD_NOREPEAT, VK_SPACE.0 as u32).or_else(|_| RegisterHotKey(Some(hub), 1, MOD_CONTROL | MOD_SHIFT | MOD_NOREPEAT, VK_SPACE.0 as u32)) };

    let (tx, rx) = channel();
    let post = Post { tx, thread: unsafe { GetCurrentThreadId() } };
    let cfg = Arc::new(Mutex::new(config.clone()));
    let key = Arc::new(Mutex::new(load_key()));
    let answer = Arc::new(Answer::default());
    let bridge = Arc::new(Bridge { post: Mutex::new(post.clone()), answer: answer.clone() });
    let agent = Handle::start(Brains::new(cfg.clone(), key.clone(), None), bridge, WindowsDesktop::new);
    let mouth = Mouth::new();
    let p = post.clone();
    let ears = Ears::start(mouth.speaking.clone(), move |e| p.send(Ev::Sound(e)));
    let p = post.clone();
    let shared = capture::start(move || p.poke());
    let quit = Arc::new(AtomicBool::new(false));
    let (c, p, q) = (cfg.clone(), post.clone(), quit.clone());
    std::thread::spawn(move || watch_keys(c, p, q));
    let p = post.clone();
    std::thread::spawn(move || p.send(Ev::Fonts(Box::new(Text::with_system()))));

    let (work, _) = monitor(POINT::default());
    let (surf, composed) = Surface::island(10, 10, std::env::args().any(|a| a == "--simple"))?;
    let mut island = Island::new(config.clone());
    island.has_key = !key.lock().unwrap().is_empty();
    island.has_claude = find_claude().is_some();
    let mut app = App {
        cfg, key, island, surf, canvas: Canvas::new(1, 1, 1.0), text: Text::new(), can_hide: false, composed, capture: shared, arrow: Arrow::new()?, agent, answer, ears, mouth, post,
        k: 1.0, origin: (0, 0), work, anchor: (0.0, 0.0), grab: None, return_to: HWND::default(), aside: None, away: false, held: false, recording: false,
        see_through: None, focused: None, drawn: Instant::now(), worst_ms: 0.0, failures: 0, hub, fresh: None, looking: false, next_look: Instant::now() + Duration::from_secs(20), touched: Instant::now(), newborn: updated, quit: false,
    };
    app.exclude();
    app.from_config();
    app.relayout()?;
    app.setup_voice();
    tray(app.surf.hwnd, &config, NIM_ADD);
    log(&format!("start {} composed={composed} live_glass={} hotkey={} scale={}", env!("CARGO_PKG_VERSION"), app.can_hide, hot.is_ok(), app.k));
    let news = update::arrived();
    if let Some((v, notes)) = news.filter(|_| config.welcomed) {
        app.note(format!("{} {v}. {notes}", tr("Mi sono aggiornato alla", "I've updated to")).trim_end(), true);
    }
    if !config.welcomed {
        app.island.cfg.welcomed = true;
        app.cfg.lock().unwrap().welcomed = true;
        let _ = app.island.cfg.save();
        let hello = if app.island.has_key || app.island.has_claude {
            tr("Ciao, sono NUBI! Chiamami per nome, tieni premuto Ctrl destro o clicca su di me.", "Hi, I'm NUBI! Say my name, hold Right Ctrl or click me.")
        } else {
            tr("Ciao, sono NUBI! Per iniziare mi serve un cervello: apri le impostazioni qui accanto.", "Hi, I'm NUBI! I need a brain to start: open the settings next to me.")
        };
        app.island.show_for(View::Note { text: hello.into(), ok: true }, 9.0);
    }
    if let Ok(v) = std::env::var("NUBI_SHOW") {
        demo(&mut app, &v);
    }
    let r = app.run(rx);
    quit.store(true, Ordering::Relaxed);
    let _ = unsafe { DestroyWindow(hub) };
    if let Err(e) = &r {
        log(&format!("stopped: {e}"));
    }
    r
}

/// `NUBI.exe --ask manda avanti la canzone`: one request without the interface; every state goes to ask.txt with its time.
/// Steps that need a yes are refused. The tests on a real Windows use it.
fn ask(request: &str) {
    struct Quiet(Instant, Mutex<Vec<String>>, AtomicBool);
    impl Quiet {
        fn add(&self, s: String) {
            self.1.lock().unwrap().push(format!("{:5.1} {s}", self.0.elapsed().as_secs_f32()));
        }
    }
    impl Hooks for Quiet {
        fn state(&self, t: &str, acting: bool) { self.add(format!("{} {t}", if acting { "acting" } else { "state " })) }
        fn pointer(&self, _: i32, _: i32, _: &str, _: Option<(i32, i32, i32, i32)>) {}
        fn pointer_hide(&self) {}
        fn step_aside(&self) {}
        fn confirm(&self, t: &str, _: &Stop) -> bool { self.add(format!("confirm {t}")); false }
        fn ask(&self, t: &str, _: &Stop) -> String { self.add(format!("asks   {t}")); String::new() }
        fn finished(&self, t: &str, ok: bool, _: bool) { self.add(format!("{} {t}", if ok { "OK" } else { "FAILED" })); self.2.store(true, Ordering::Relaxed) }
        fn needs_brain(&self) { self.add("FAILED no brain".into()); self.2.store(true, Ordering::Relaxed) }
    }
    let ui = Arc::new(Quiet(Instant::now(), Mutex::default(), AtomicBool::new(false)));
    let cfg = Arc::new(Mutex::new(Config::load()));
    let agent = Handle::start(Brains::new(cfg, Arc::new(Mutex::new(load_key())), None), ui.clone(), WindowsDesktop::new);
    agent.submit(&crate::voice::tidy(request), false);
    let start = Instant::now();
    while !ui.2.load(Ordering::Relaxed) && start.elapsed() < Duration::from_secs(120) {
        std::thread::sleep(Duration::from_millis(20));
    }
    let mut out = ui.1.lock().unwrap().clone();
    out.extend(crate::agent::TRACE.lock().unwrap().iter().map(|t| format!("   step {t}")));
    let _ = std::fs::write(crate::config::data_dir().join("ask.txt"), out.join("\n"));
}

/// `NUBI.exe --check scrivi nel blocco note`: finds the app, types a word in it, and writes what it saw to check.txt.
/// Runs on a real Windows before every release.
fn check(request: &str) {
    use crate::agent::Desktop;
    let mut out = vec![];
    match WindowsDesktop::new() {
        Err(e) => out.push(format!("FAIL {e}")),
        Ok(mut d) => {
            let all = d.windows();
            out.extend(all.iter().map(|w| format!("window: {} [{}]", w.line(), w.proc)));
            match crate::apps::named(request, &all) {
                None => out.push("named: none".into()),
                Some(i) => {
                    let w = all[i].hwnd;
                    d.pin(w);
                    out.push(format!("named: {}, in front: {}", all[i].line(), d.activate(w) && d.in_front().0 == w));
                    let before = d.snapshot();
                    out.push(format!("items: {}", before.elements.len()));
                    let typed = d.type_text("ciao", false, &Stop::default());
                    std::thread::sleep(Duration::from_millis(600));
                    let after = d.snapshot();
                    out.push(format!("typed: {typed:?}, since: {}", after.since(&before)));
                    let (x, y) = (40, 40);
                    d.move_to(x, y);
                    out.push(format!("mouse: {}", d.cursor() == (x, y)));
                }
            }
            out.push(format!("player: {:?}", d.media("next", "Spotify", 1)));
        }
    }
    let _ = std::fs::write(crate::config::data_dir().join("check.txt"), out.join("\n"));
}

/// For screenshots: start in a given state.
fn demo(app: &mut App, v: &str) {
    let s = String::from;
    app.island.show(match v {
        "type" => View::Type,
        "settings" => View::Settings,
        "busy" => View::Busy { text: s("Clicco «Nuova playlist»"), acting: true },
        "confirm" => View::Confirm { text: s("Posso cliccare «Invia»? (Posta)") },
        "point" => {
            app.arrow.go(700, 420, s("La risoluzione si cambia da qui"), Some((640, 400, 780, 440)), app.anchor);
            View::Busy { text: s("Ti faccio vedere"), acting: true }
        }
        _ => View::Idle,
    });
}
