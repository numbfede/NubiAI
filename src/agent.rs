//! The loop: look, let the model write steps, check each one, do it, look again.
use crate::actions::{parse, shorten, Action, Do, Lines};
use crate::apps::{self, Win};
use crate::brain::{BrainError, Brains, Session, Stop};
use crate::config::Config;
use crate::safety::{self, Place, Verdict};
use crate::screen::{Element, Screen};
use crate::strings::tr;
use crate::router;
use regex::Regex;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

const USER_IDLE: Duration = Duration::from_millis(1200);
/// Steps of the last request, for "Copy diagnostics" only: kept in memory, never written to disk, without typed text.
pub static TRACE: Mutex<Vec<String>> = Mutex::new(vec![]);

static PLAYER_BUTTON: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^(?:avanti|indietro|successiv|precedent|prossim|riproduci|pausa|play|pause|next|previous|skip|salta|shuffle|repeat|ripeti)").unwrap());
static BIG_PLAY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^(?:play|riproduci)\b").unwrap());
static NEXT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^(?:avanti|successiv|prossim|next|skip|salta)").unwrap());
static PREVIOUS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^(?:indietro|precedent|previous)").unwrap());
static PLAYER_APP: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^(?:spotify|vlc|itunes|applemusic|tidal|deezer|foobar2000|wmplayer|microsoft\.media\.player|amazon music)\.exe$").unwrap());

/// Eyes and hands. Used from one thread only.
pub trait Desktop {
    fn track(&mut self) {}
    fn snapshot(&mut self) -> Screen;
    /// (window, process, title) NUBI is working in: the pinned one, or the one in front
    fn context(&mut self) -> (isize, String, String);
    /// (role, name, is it a password field)
    fn focused(&mut self) -> (String, String, bool);
    fn picture(&mut self) -> Result<Vec<u8>, String>;
    fn forget_picture(&mut self);
    fn from_picture(&self, x: i32, y: i32) -> Result<(i32, i32), String>;
    fn label_at(&mut self, x: i32, y: i32) -> (String, String);
    fn live_point(&mut self, e: &Element) -> Result<(i32, i32), String>;
    fn cursor(&self) -> (i32, i32);
    fn modifiers_down(&self) -> bool;
    fn ours_at(&self, x: i32, y: i32) -> bool;
    fn activate(&mut self, hwnd: isize) -> bool;
    fn move_to(&mut self, x: i32, y: i32);
    fn click(&mut self, x: i32, y: i32, right: bool, double: bool) -> Result<(), String>;
    fn type_text(&mut self, s: &str, soft_newline: bool, stop: &Stop) -> Result<(), String>;
    fn key(&mut self, combo: &str, times: u32) -> Result<(), String>;
    fn scroll(&mut self, up: bool, amount: u32) -> Result<(), String>;
    fn open(&mut self, what: &str) -> Result<(), String>;
    fn focus(&mut self, title: &str) -> Result<(), String>;
    /// Open windows, front to back.
    fn windows(&mut self) -> Vec<Win> {
        vec![]
    }
    fn installed(&mut self) -> Vec<String> {
        vec![]
    }
    /// Work in this window until told otherwise, whatever the user has in front. 0 lets go.
    fn pin(&mut self, _hwnd: isize) {}
    /// The window that really is in front, and whether the mouse is over it.
    fn in_front(&mut self) -> (isize, bool) {
        (self.context().0, false)
    }
    /// The window of something that was just opened, once it is there.
    fn arrived(&mut self, _what: &str, before: isize, _waited: Duration) -> Option<isize> {
        let now = self.context().0;
        (now != before).then_some(now)
    }
    /// Whether a click there would land in the window NUBI is working in.
    fn lands(&mut self, _x: i32, _y: i32) -> bool {
        true
    }
    /// Controls a player without touching its window; returns what plays now.
    fn media(&mut self, _act: &str, _app: &str, _times: u32) -> Result<String, String> {
        Err("no player".into())
    }
    /// (title, artist, playing) of a player
    fn song(&mut self, _app: &str) -> Option<(String, String, bool)> {
        None
    }
}

/// What the interface provides. Called from the agent's thread.
pub trait Hooks: Send + Sync {
    fn state(&self, text: &str, acting: bool);
    fn pointer(&self, x: i32, y: i32, label: &str, rect: Option<(i32, i32, i32, i32)>);
    fn pointer_hide(&self);
    fn step_aside(&self);
    fn confirm(&self, text: &str, stop: &Stop) -> bool;
    fn ask(&self, text: &str, stop: &Stop) -> String;
    fn finished(&self, text: &str, ok: bool, by_voice: bool);
    /// nothing can think yet: show where to fix it
    fn needs_brain(&self) {}
}

enum End {
    Stopped,
    /// The step didn't work; the reason goes back to the model.
    Failed(String),
    /// It was done already; doing it again would do harm.
    Again(String),
    /// The user or a safety rule said no. That isn't a reason to try with another brain.
    Refused(String),
}

enum Talk {
    Stopped,
    Stuck,
    Brain(BrainError),
}

impl From<String> for End {
    fn from(s: String) -> End {
        End::Failed(s)
    }
}

pub struct Handle {
    tx: Sender<Option<(String, bool)>>,
    pub stop: Stop,
    pub busy: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Handle {
    pub fn start<D: Desktop + 'static>(brains: Brains, ui: Arc<dyn Hooks>, desk: impl FnOnce() -> Result<D, String> + Send + 'static) -> Handle {
        let (tx, rx) = channel::<Option<(String, bool)>>();
        let (stop, busy): (Stop, Arc<AtomicBool>) = Default::default();
        let (s, b) = (stop.clone(), busy.clone());
        let thread = std::thread::spawn(move || {
            let desk = match desk() {
                Ok(d) => d,
                Err(e) => return ui.finished(&BrainError::Failed(e).text(), false, false),
            };
            let cfg = brains.cfg.clone();
            let mut a = Agent { cfg, desk, ui, brains, stop: s, screen: Screen::default(), history: vec![], mouse: None, tried: HashMap::new(), turn: 0, times: 1, before: 0, seen: (0, 0), told: None };
            a.brains.warm();
            loop {
                let mut job = match rx.recv_timeout(Duration::from_millis(150)) {
                    Ok(Some(j)) => j,
                    Err(RecvTimeoutError::Timeout) => {
                        a.desk.track();
                        continue;
                    }
                    _ => return,
                };
                while let Ok(newer) = rx.try_recv() {
                    // only the newest request counts
                    match newer { Some(j) => job = j, None => return }
                }
                a.stop.store(false, Ordering::Relaxed);
                b.store(true, Ordering::Relaxed);
                a.job(&job.0, job.1);
                b.store(false, Ordering::Relaxed);
                a.brains.warm();
            }
        });
        Handle { tx, stop, busy, thread: Some(thread) }
    }
    pub fn submit(&self, text: &str, by_voice: bool) {
        self.stop.store(true, Ordering::Relaxed); // a new request replaces the current one
        let _ = self.tx.send(Some((text.into(), by_voice)));
    }
    pub fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        self.stop();
        let _ = self.tx.send(None);
        if let Some(t) = self.thread.take() {
            let start = Instant::now();
            while !t.is_finished() && start.elapsed() < Duration::from_secs(3) {
                std::thread::sleep(Duration::from_millis(10));
            }
        }
    }
}

struct Agent<D: Desktop> {
    cfg: Arc<Mutex<Config>>,
    desk: D,
    ui: Arc<dyn Hooks>,
    brains: Brains,
    stop: Stop,
    screen: Screen,
    history: Vec<(String, String, Instant)>,
    mouse: Option<(i32, i32)>,
    /// what was done in this request: how often, in which turn, and how the screen looked before
    tried: HashMap<String, (u32, usize, Vec<String>)>,
    turn: usize,
    /// how many times the user asked for it
    times: u32,
    /// the window in front before the latest step, and where the mouse was
    before: isize,
    seen: (i32, i32),
    /// what a player said after the latest media step
    told: Option<String>,
}

impl<D: Desktop> Agent<D> {
    fn sleep(&self, ms: u64) -> Result<(), End> {
        let end = Instant::now() + Duration::from_millis(ms);
        loop {
            if self.stop.load(Ordering::Relaxed) {
                return Err(End::Stopped);
            }
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Ok(());
            }
            std::thread::sleep(left.min(Duration::from_millis(10)));
        }
    }

    fn job(&mut self, text: &str, by_voice: bool) {
        self.mouse = None;
        self.tried.clear();
        (self.turn, self.times, self.before, self.seen, self.told) = (0, router::times(text), 0, self.desk.cursor(), None);
        TRACE.lock().unwrap().clear();
        self.desk.pin(0);
        let result = self.run(text);
        self.desk.pin(0);
        let did = !self.tried.is_empty();
        let (answer, ok) = match result {
            Ok(s) => (if did { finished(&s) } else { s }, true),
            Err(Talk::Stopped) => (tr("Fermo.", "Stopped.").to_string(), true),
            Err(Talk::Stuck) => (tr("Non riesco ad andare avanti. Prova a dirmelo in un altro modo.", "I can't get any further. Try telling me another way.").to_string(), false),
            Err(Talk::Brain(e)) => {
                if matches!(e, BrainError::NoBrain | BrainError::Key) {
                    self.ui.pointer_hide();
                    self.ui.needs_brain();
                    return;
                }
                crate::log(&format!("brain: {e:?}"));
                let more = if matches!(e, BrainError::Down(_) | BrainError::Limit | BrainError::Account) && self.cfg.lock().unwrap().brain == "fast" && crate::brain::find_claude().is_some() {
                    tr(" Se scegli Auto in Impostazioni, Cervello, subentra Claude.", " With Auto in Settings, Brain, Claude steps in.")
                } else { "" };
                let text = if let BrainError::Down(_) = e { tr("NVIDIA non risponde: riprova tra poco.", "NVIDIA isn't answering: try again in a moment.").to_string() } else { shorten(&e.text(), 240) };
                (text + more, false)
            }
        };
        self.history.push((text.into(), answer.clone(), Instant::now()));
        if self.history.len() > 4 {
            self.history.remove(0);
        }
        self.ui.pointer_hide();
        self.ui.finished(&answer, ok, by_voice);
    }

    fn run(&mut self, text: &str) -> Result<String, Talk> {
        let nobody = Place::default();
        let mut quick = None;
        if let Some(a) = router::route(text) {
            self.announce(&a, "");
            match self.perform(&a, None, &nobody, true) {
                Ok(()) => return Ok(finished(&self.told.take().unwrap_or_default())),
                Err(End::Stopped) => return Err(Talk::Stopped),
                Err(End::Failed(w)) => quick = Some(w), // the quick way failed: let a model try
                Err(_) => {}
            }
        }
        let mut head = String::new();
        // an old request must not be taken for the current one
        self.history.retain(|h| h.2.elapsed() < Duration::from_secs(300));
        if !self.history.is_empty() {
            head += "EARLIER REQUESTS (already handled, never redo them; only to understand words like \"it\" or \"again\"):\n";
            for (q, a, _) in &self.history {
                head += &format!("- {} -> {}\n", shorten(q, 200), shorten(a, 200));
            }
            head += "\n";
        }
        head += &format!("USER REQUEST: {text}\n\n");
        // Fail before touching anything if there is no brain at all.
        let mut session = self.brains.take(false).map_err(Talk::Brain)?;
        let mut done: Vec<String> = vec![]; // what has worked so far, for whoever takes over
        if let Some(app) = router::open_first(text) {
            let a = Action::open(&app);
            self.announce(&a, "");
            match self.perform(&a, None, &nobody, true) {
                Ok(()) => done.push(format!("opened {app}")),
                Err(End::Stopped) => return Err(Talk::Stopped),
                Err(_) => {}
            }
        }
        if done.is_empty() {
            head += &self.find_app(text);
        }
        if let Some(w) = quick {
            head += &format!("TRIED: the direct way didn't work ({w}).\n\n");
        }
        let first = self.converse(session.as_mut(), &head, &mut done);
        match first {
            Err(Talk::Brain(_) | Talk::Stuck) if self.brains.can_escalate(session.fast()) => {
                drop(session);
                self.ui.state(tr("Questa la passo a Claude", "Handing this one to Claude"), false);
                let mut claude = self.brains.take(true).map_err(Talk::Brain)?;
                self.converse(claude.as_mut(), &head, &mut done)
            }
            r => r,
        }
    }

    /// Goes to the app the request names before anyone looks, whatever screen it is on.
    fn find_app(&mut self, text: &str) -> String {
        let all = self.desk.windows();
        if let Some(i) = apps::named(text, &all) {
            let w = &all[i];
            self.desk.pin(w.hwnd);
            self.desk.activate(w.hwnd);
            trace(format!("the request names {}", w.line()));
            return format!("The request names {}: that is the WINDOW below.\n\n", if w.app.is_empty() { &w.proc } else { &w.app });
        }
        let installed = self.desk.installed();
        if let Some(i) = apps::mentioned(text, &installed) {
            return format!("The request names {:?}, which is installed but not open: open it first if you need it.\n\n", installed[i]);
        }
        // nothing named: stay with the window the user has in front
        let (front, _, _) = self.desk.context();
        self.desk.pin(front);
        String::new()
    }

    /// A step may have brought another window up; the user may have too. Only the first is a reason to move.
    fn follow(&mut self) {
        let (front, under_mouse) = self.desk.in_front();
        let now = self.desk.cursor();
        let moved = (now.0 - self.seen.0).abs() + (now.1 - self.seen.1).abs() > 6;
        if front != 0 && front != self.before && !(moved && under_mouse) {
            self.desk.pin(front);
        }
        self.seen = now;
    }

    /// The same step twice is almost always a mistake: a skipped song gets skipped again, a text is typed twice.
    fn guard(&mut self, a: &Action, proc: &str) -> Result<String, End> {
        const FREE: [&str; 13] = ["tab", "shift+tab", "up", "down", "left", "right", "pageup", "pagedown", "backspace", "delete", "volumeup", "volumedown", "space"];
        if !a.changes() || (a.kind == Do::Key && FREE.contains(&a.keys.as_str())) {
            return Ok(String::new());
        }
        let media = a.kind == Do::Media;
        let shortcut = match a.keys.as_str() { "ctrl+right" => "media next", "ctrl+left" => "media previous", _ => "" };
        let player = media || (PLAYER_APP.is_match(proc) && (!shortcut.is_empty() || (a.kind == Do::Click && PLAYER_BUTTON.is_match(&a.name))));
        // the player's own buttons count as the same thing
        let what = if media { format!("media {} {}", a.keys, a.name).trim_end().to_string() } else if player && !shortcut.is_empty() { shortcut.into() } else if player && NEXT.is_match(&a.name) { "media next".into() } else if player && PREVIOUS.is_match(&a.name) { "media previous".into() } else {
            format!("{} {}", log(a), self.screen.hwnd)
        };
        let Some((times, turn, print)) = self.tried.get(&what) else { return Ok(what) };
        // With only a picture there is no telling what changed: once, then. Enter means different things at different moments.
        let blind = self.screen.sparse() && a.keys != "enter";
        let same = blind || *print == self.screen.print();
        let once = same || (a.kind == Do::Type && !a.replace);
        let too_many = if player { *times >= self.times } else {
            *turn != self.turn && self.times < 30 && *times >= self.times.max(if once { 1 } else { 4 })
        };
        if !too_many {
            return Ok(what);
        }
        Err(End::Again(if once && !player { "you already did exactly this. Don't repeat it: if it worked say done, otherwise try something different or explain with done" } else {
            "you already did this, and the user asked for it once. It worked: say done"
        }.into()))
    }

    fn converse(&mut self, session: &mut dyn Session, head: &str, done: &mut Vec<String>) -> Result<String, Talk> {
        let mut head = head.to_string();
        let mut notes: Vec<String> = vec![];
        if !done.is_empty() {
            notes.push(format!("ALREADY DONE: {}", done[done.len().saturating_sub(12)..].join("; ")));
        }
        let hand_over = self.brains.can_escalate(session.fast());
        let (mut want_image, mut failures, mut idle) = (false, 0, 0);
        let request = head.rfind("USER REQUEST: ").map(|i| shorten(head[i + 14..].split("\n\n").next().unwrap_or(""), 300)).unwrap_or_default();
        let mut claimed: Option<String> = None; // a "done" that still had to be checked
        let mut moved = false; // whether the last turn did anything
        let turns = self.cfg.lock().unwrap().max_turns;
        let stopped = |_| Talk::Stopped;
        for _ in 0..turns {
            self.ui.state(tr("Guardo lo schermo", "Looking at the screen"), false);
            self.turn += 1;
            if moved {
                self.follow();
            }
            let old = std::mem::replace(&mut self.screen, Screen::default());
            self.screen = self.desk.snapshot();
            if moved {
                let news = self.screen.since(&old);
                notes.push(format!("SINCE YOUR STEPS: {}.", if news.is_empty() && self.screen.sparse() { "they ran; the picture shows the result, compare it with the request" } else if news.is_empty() { "nothing visible changed. They ran, so don't just repeat them" } else { &news }));
            }
            self.desk.forget_picture();
            let mut jpeg = None;
            if want_image || self.screen.sparse() {
                match self.desk.picture() {
                    Ok(j) => jpeg = Some(j),
                    Err(e) => notes.push(format!("No picture: {e}")),
                }
            }
            let mut msg = std::mem::take(&mut head);
            if !notes.is_empty() {
                msg += &(notes.join("\n") + "\n\n");
                notes.clear();
            }
            msg += &format!("SCREEN NOW:\n{}", self.screen.describe());
            if self.turn > 1 {
                msg += &format!("\n\nTHE REQUEST, again: {request}"); // small models lose track of it
            }
            want_image = false;
            self.ui.state(tr("Ci penso", "Thinking"), false);

            session.send(&msg, jpeg).map_err(Talk::Brain)?;
            let (mut buf, mut over, mut acted, mut steps) = (Lines::default(), false, false, 0);
            let mut sure = true; // every step confirmed itself
            let mut outcome: Option<Action> = None;
            let asked = Instant::now();
            loop {
                let piece = session.next(&self.stop).map_err(Talk::Brain)?;
                if piece.as_ref().is_some_and(|p| p.is_empty()) {
                    // say what is going on instead of leaving the last step on show
                    if asked.elapsed() > Duration::from_secs(4) {
                        self.ui.state(&format!("{} ({} s)", tr("NVIDIA è lenta, aspetto", "NVIDIA is slow, waiting"), asked.elapsed().as_secs()), false);
                    }
                    continue;
                }
                let last = piece.is_none();
                let lines = match &piece { Some(p) => buf.feed(p), None => buf.flush().into_iter().collect() };
                for line in lines {
                    if self.stop.load(Ordering::Relaxed) {
                        return Err(Talk::Stopped);
                    }
                    if over {
                        continue; // read the rest of the turn without acting on it
                    }
                    let mut a = match parse(&line) {
                        Ok(None) => continue,
                        Ok(Some(a)) => a,
                        Err(e) => {
                            failures += 1;
                            over = true;
                            notes.push(format!("STEP FAILED {}: {e}. Later steps of that turn were skipped.", shorten(&line, 200)));
                            continue;
                        }
                    };
                    steps += 1;
                    match a.kind {
                        Do::Done | Do::Ask => {
                            outcome = Some(a);
                            over = true;
                        }
                        Do::Look => {
                            want_image = a.image;
                            over = true;
                        }
                        _ => match self.step(&mut a) {
                            Ok(()) => if a.changes() {
                                acted = true;
                                done.push(log(&a));
                                match self.told.take() {
                                    Some(t) => {
                                        done.push(t.clone());
                                        notes.push(format!("The media step worked. {t}"));
                                    }
                                    None => sure = false,
                                }
                            },
                            Err(End::Stopped) => return Err(Talk::Stopped),
                            // it said done, then wanted to do it all over again: it was done
                            Err(End::Again(_)) if claimed.is_some() => return Ok(claimed.unwrap_or_default()),
                            Err(e) => {
                                trace(format!("  not done: {}", match &e { End::Again(w) | End::Refused(w) | End::Failed(w) => w.as_str(), _ => "" }));
                                let why = match e {
                                    End::Refused(w) => {
                                        done.push(format!("NOT done, {w}: {}", log(&a)));
                                        w
                                    }
                                    End::Failed(w) | End::Again(w) => {
                                        failures += 1;
                                        w
                                    }
                                    End::Stopped => String::new(),
                                };
                                notes.push(format!("STEP FAILED {}: {why}. Later steps of that turn were skipped.", shorten(&line, 200)));
                                over = true;
                            }
                        },
                    }
                }
                if last || (over && session.cut()) {
                    break;
                }
            }
            self.sleep(0).map_err(stopped)?;
            match outcome {
                Some(a) if a.kind == Do::Done => {
                    let text = if a.text.is_empty() { tr("Fatto!", "Done!").to_string() } else { a.text };
                    if !acted || (sure && notes.iter().all(|n| !n.starts_with("STEP FAILED"))) {
                        return Ok(text);
                    }
                    // Said "done" before seeing the result: believe it only if the screen agrees.
                    self.sleep(350).map_err(stopped)?;
                    let failed = notes.iter().any(|n| n.starts_with("STEP FAILED"));
                    self.follow();
                    let now = self.desk.snapshot();
                    // every extra round costs seconds: a screen that changed after the steps is proof enough
                    if now.shows(&text) || (!failed && !now.since(&self.screen).is_empty()) {
                        return Ok(text);
                    }
                    notes.push("You said done right after acting. Check below: if it worked, say done again and do nothing else.".into());
                    claimed = Some(text);
                }
                Some(a) => {
                    let answer = self.ui.ask(&a.text, &self.stop);
                    self.sleep(0).map_err(stopped)?;
                    notes.push(format!("USER ANSWERED: {}", if answer.is_empty() { "(no answer)" } else { &answer }));
                    done.push(format!("asked {:?}, user answered {answer:?}", a.text));
                }
                None => {}
            }
            moved = acted;
            idle = if steps > 0 { 0 } else { idle + 1 };
            if failures >= if hand_over { 2 } else { 6 } || idle >= 2 {
                return Err(Talk::Stuck);
            }
            self.sleep(350).map_err(stopped)?;
        }
        Err(Talk::Stuck)
    }

    fn announce(&self, a: &Action, label: &str) {
        let name = shorten(if label.is_empty() { &a.text } else { label }, 36);
        let s = match a.kind {
            Do::Open => format!("{} {}", tr("Apro", "Opening"), shorten(&a.text, 36)),
            Do::Click if name.is_empty() => tr("Clicco qui", "Clicking here").into(),
            Do::Click => format!("{} «{name}»", tr("Clicco", "Clicking")),
            Do::Type => format!("{} «{}»", tr("Scrivo", "Typing"), shorten(&a.text, 32)),
            Do::Key => format!("{} {}", tr("Premo", "Pressing"), a.keys),
            Do::Scroll => tr("Scorro", "Scrolling").into(),
            Do::Focus => format!("{} {name}", tr("Vado su", "Switching to")),
            Do::Media if a.keys == "song" => format!("{} «{}»", tr("Cerco", "Looking for"), shorten(&a.name, 32)),
            Do::Media => media_name(&a.keys).into(),
            Do::Say => shorten(&a.text, 60),
            _ => return,
        };
        self.ui.state(&s, true);
    }

    fn step(&mut self, a: &mut Action) -> Result<(), End> {
        let el = if a.kind != Do::Media && (a.id.is_some() || !a.name.is_empty()) {
            let Some(e) = self.screen.find(a.id, &a.name).cloned() else {
                return Err(End::Failed(format!("no single item matches id {:?} and name {:?} on the latest screen", a.id, a.name)));
            };
            a.name = e.name.clone();
            Some(e)
        } else {
            None
        };
        let (hwnd, proc, title) = self.desk.context();
        // ids and pictures belong to the window they came from; keys may also go to its dialogs
        let strict = matches!(a.kind, Do::Click | Do::Point | Do::Scroll) || el.is_some() || a.kind == Do::Type;
        if matches!(a.kind, Do::Click | Do::Type | Do::Point | Do::Key | Do::Scroll) && !global(&a.keys) && hwnd != self.screen.hwnd && (strict || proc != self.screen.proc) {
            return Err(End::Failed("this is another window than the one you saw; look first".into()));
        }
        let (role, label, password) = match (&el, a.kind) {
            (Some(e), _) => (e.role.to_string(), e.name.clone(), e.password),
            (None, Do::Type | Do::Key) => self.desk.focused(),
            (None, Do::Click) => {
                let (x, y) = a.at.ok_or_else(|| String::from("nothing to click"))?;
                let (x, y) = self.desk.from_picture(x, y)?;
                let (r, l) = self.desk.label_at(x, y);
                (r, l, false)
            }
            _ => Default::default(),
        };
        self.announce(a, if a.kind == Do::Click { &label } else { "" });
        let mark = self.guard(a, &proc)?;
        let place = Place { label: &label, role: &role, password, proc: &proc, title: &title };
        let always = self.cfg.lock().unwrap().always_ask;
        match safety::judge(a, &place, always) {
            Verdict::Allow => {}
            Verdict::Refuse(why) => return Err(End::Refused(format!("refused: {why}"))),
            Verdict::Confirm => {
                if !self.ui.confirm(&question(a, &label, &title), &self.stop) {
                    self.sleep(0)?;
                    return Err(End::Refused("the user said no to this step".into()));
                }
                self.sleep(0)?;
                self.desk.activate(hwnd); // answering may have moved the focus to NUBI
                self.mouse = None;
                self.announce(a, if a.kind == Do::Click { &label } else { "" });
            }
        }
        let print = self.screen.print();
        trace(format!("{} in {}", if a.kind == Do::Type { "type (text not kept)".into() } else { log(a) }, if proc.is_empty() { "?" } else { &proc }));
        self.perform(a, el.as_ref(), &place, false)?;
        if !mark.is_empty() {
            let t = self.tried.entry(mark).or_insert((0, self.turn, print.clone()));
            *t = (t.0 + if a.kind == Do::Media { a.amount } else { 1 }, self.turn, print);
        }
        Ok(())
    }

    /// If the user grabs the mouse, NUBI lets go until they are done.
    fn wait_for_user(&mut self) -> Result<(), End> {
        while self.desk.modifiers_down() {
            self.sleep(30)?; // a held Ctrl would turn a click into a Ctrl+click
        }
        let now = self.desk.cursor();
        let Some(old) = self.mouse else {
            self.mouse = Some(now);
            return Ok(());
        };
        if (now.0 - old.0).abs() + (now.1 - old.1).abs() <= 6 {
            return Ok(());
        }
        self.ui.state(tr("Hai preso il mouse: aspetto", "You have the mouse: waiting"), false);
        let (mut at, mut still) = (now, Instant::now());
        while still.elapsed() < USER_IDLE {
            self.sleep(40)?;
            let n = self.desk.cursor();
            if n != at {
                (at, still) = (n, Instant::now());
            }
        }
        self.mouse = Some(at);
        Ok(()) // NUBI stays in its own window, even if the user went to another one
    }

    fn target(&mut self, a: &Action, el: Option<&Element>) -> Result<(i32, i32), End> {
        match (el, a.at) {
            (Some(e), _) => Ok(self.desk.live_point(e)?),
            (None, Some((x, y))) => Ok(self.desk.from_picture(x, y)?),
            _ => Err(End::Failed("no target".into())),
        }
    }
    fn fly(&self, at: (i32, i32), label: &str, el: Option<&Element>) -> Result<(), End> {
        self.ui.pointer(at.0, at.1, label, el.map(|e| e.rect));
        let still = self.cfg.lock().unwrap().motion == 0.0;
        self.sleep(if still { 40 } else { 230 })
    }
    fn press(&mut self, at: (i32, i32), right: bool, double: bool) -> Result<(), End> {
        if self.desk.ours_at(at.0, at.1) {
            self.ui.step_aside();
            self.sleep(90)?;
        }
        if !self.desk.lands(at.0, at.1) {
            return Err(End::Failed("another window covers that spot; look again".into()));
        }
        self.sleep(0)?;
        self.desk.click(at.0, at.1, right, double)?;
        self.mouse = Some(self.desk.cursor());
        self.seen = at; // anywhere else, and the user moved it
        Ok(())
    }

    /// Spotify's own quick search: Ctrl+K, the words, Enter. Then the player itself says whether it worked.
    fn play_song(&mut self, what: &str) -> Result<(), End> {
        const APP: &str = "Spotify";
        let was = self.desk.song(APP);
        if let Some((title, artist, true)) = &was {
            if apps::sounds_like(what, title, artist) {
                self.told = Some(format!("{} «{title}» {} {artist}.", tr("Sta già suonando", "Already playing"), tr("di", "by")));
                return Ok(());
            }
        }
        let open = self.desk.windows();
        let running = apps::window(APP, &open, false).is_some();
        self.perform(&Action::open(APP), None, &Place::default(), true)?;
        self.sleep(if running { 250 } else { 4500 })?; // a fresh Spotify needs a moment before it listens
        let all = self.desk.windows();
        let Some(w) = apps::window(APP, &all, false).map(|i| all[i].hwnd) else {
            return Err(End::Failed("Spotify didn't open".into()));
        };
        self.desk.pin(w);
        self.wait_for_user()?;
        if !self.desk.activate(w) {
            return Err(End::Failed("couldn't bring Spotify to the front".into()));
        }
        self.announce(&Action::song(what), "");
        self.desk.key("ctrl+k", 1)?;
        self.sleep(600)?;
        self.desk.key("ctrl+a", 1)?;
        self.desk.type_text(what, false, &self.stop)?;
        self.sleep(1500)?; // the results come from the internet
        let mut now = was.clone();
        for wait in [4000, 3000] {
            self.desk.key("enter", 1)?;
            let start = Instant::now();
            while start.elapsed() < Duration::from_millis(wait) {
                self.sleep(150)?;
                now = self.desk.song(APP);
                let other = |a: &Option<(String, String, bool)>| a.as_ref().map(|x| (x.0.clone(), x.1.clone()));
                let new = now.as_ref().is_some_and(|n| n.2 && !n.0.is_empty()) && (other(&now) != other(&was) || was.as_ref().is_some_and(|w| !w.2));
                if new {
                    let (title, artist, _) = now.unwrap_or_default();
                    let intro = if apps::sounds_like(what, &title, &artist) { tr("Ora suona", "Now playing") } else { tr("Non sono sicuro che sia quella: ora suona", "Not sure it's the one: now playing") };
                    self.told = Some(format!("{intro} «{}» {} {}.", shorten(&title, 60), tr("di", "by"), shorten(&artist, 40)));
                    trace(format!("song: found {}", if apps::sounds_like(what, &title, &artist) { "a match" } else { "something else" }));
                    return Ok(());
                }
            }
        }
        // an artist or a playlist: its page is open now, with one big button
        self.screen = self.desk.snapshot();
        let button = self.screen.elements.iter().filter(|e| e.role == "Button" && BIG_PLAY.is_match(&e.name)).min_by_key(|e| e.rect.1).cloned();
        if let Some(b) = button {
            trace("song: pressing the page's play button".into());
            let at = self.target(&Action::new(Do::Click), Some(&b))?;
            self.fly(at, "", Some(&b))?;
            self.press(at, false, false)?;
            for _ in 0..20 {
                self.sleep(150)?;
                now = self.desk.song(APP);
                if let Some((title, artist, true)) = &now {
                    if now != was {
                        self.told = Some(format!("{} «{}» {} {}.", tr("Ora suona", "Now playing"), shorten(title, 60), tr("di", "by"), shorten(artist, 40)));
                        return Ok(());
                    }
                }
            }
        }
        trace(format!("song: nothing started, {} items readable, player {}", self.screen.elements.len(), if now.is_some() { "found" } else { "missing" }));
        Err(End::Failed(format!("Spotify is open on what it found for {what:?}, but nothing started playing")))
    }

    fn perform(&mut self, a: &Action, el: Option<&Element>, p: &Place, trusted: bool) -> Result<(), End> {
        // players and volume need neither the mouse nor the front window
        let hands_off = a.kind == Do::Media || (a.kind == Do::Key && global(&a.keys));
        if !hands_off && !matches!(a.kind, Do::Say | Do::Wait | Do::Point) {
            self.wait_for_user()?;
        }
        let front = self.desk.context().0;
        if !hands_off && matches!(a.kind, Do::Click | Do::Type | Do::Key | Do::Scroll) && front != 0 && !self.desk.activate(front) && !trusted {
            return Err(End::Failed("couldn't bring the window to the front".into()));
        }
        self.before = self.desk.in_front().0;
        match a.kind {
            Do::Click => {
                let at = self.target(a, el)?;
                self.fly(at, "", el)?;
                self.press(at, a.right, a.double)?;
                self.sleep(110)?;
            }
            Do::Point => {
                let at = self.target(a, el)?;
                self.fly(at, &a.text, el)?;
                self.sleep((1800 + a.text.chars().count() as u64 * 45).min(6000))?;
            }
            Do::Type => {
                if el.is_some() {
                    let at = self.target(a, el)?;
                    self.fly(at, "", el)?;
                    self.press(at, false, false)?;
                    self.sleep(80)?;
                    if self.desk.focused().2 {
                        return Err(End::Refused("refused: password field, the user must type it".into()));
                    }
                }
                if a.replace {
                    self.desk.key("ctrl+a", 1)?;
                }
                self.desk.type_text(&a.text, safety::is_chat(p.proc, p.title), &self.stop)?;
                self.sleep(0)?;
            }
            Do::Key => {
                self.desk.key(&a.keys, if a.keys.starts_with("volume") { a.amount.min(10) } else { 1 })?;
                self.sleep(50)?;
            }
            Do::Scroll => {
                if el.is_some() {
                    let at = self.target(a, el)?;
                    self.fly(at, "", None)?;
                    self.desk.move_to(at.0, at.1);
                    self.mouse = Some(self.desk.cursor());
                }
                self.desk.scroll(a.up, a.amount)?;
            }
            Do::Open => {
                self.desk.pin(0);
                self.desk.open(&a.text)?;
                let start = Instant::now();
                while start.elapsed() < Duration::from_secs(8) {
                    self.sleep(100)?;
                    if let Some(w) = self.desk.arrived(&a.text, front, start.elapsed()) {
                        self.desk.pin(w);
                        self.desk.activate(w);
                        break;
                    }
                }
                self.before = self.desk.in_front().0;
                self.seen = self.desk.cursor();
            }
            Do::Media if a.keys == "song" => self.play_song(&a.name)?,
            Do::Media => self.told = Some(self.desk.media(&a.keys, &a.text, a.amount)?),
            Do::Focus => {
                self.desk.focus(&a.text)?;
                self.before = self.desk.in_front().0;
            }
            Do::Wait => self.sleep(a.ms)?,
            _ => {}
        }
        Ok(())
    }
}

/// Something was done, so the last word says so.
fn finished(text: &str) -> String {
    static AGAIN: AtomicBool = AtomicBool::new(false);
    let t = text.trim();
    let low = t.to_lowercase();
    let hello = if AGAIN.fetch_xor(true, Ordering::Relaxed) { tr("Ecco fatto!", "All done!") } else { tr("Fatto!", "Done!") };
    // it already says so, or it says that something went wrong
    if ["fatt", "ecco", "done", "all done", "finit", "non ", "sta già", "already", "i can't", "i couldn't"].iter().any(|s| low.starts_with(s)) { t.into() } else { format!("{hello} {t}").trim_end().into() }
}

fn trace(s: String) {
    let mut t = TRACE.lock().unwrap();
    if t.len() < 60 {
        t.push(shorten(&s, 140));
    }
}

/// Keys that Windows handles itself, wherever the focus is.
fn global(keys: &str) -> bool {
    keys.starts_with("volume") || keys.starts_with("win+") || keys == "printscreen"
}

fn media_name(act: &str) -> &'static str {
    match act {
        "song" => tr("Faccio partire la canzone", "Playing the song"),
        "next" => tr("Vado avanti", "Skipping ahead"),
        "previous" => tr("Torno indietro", "Going back"),
        "pause" => tr("Metto in pausa", "Pausing"),
        "restart" => tr("Riparto dall'inizio", "Starting over"),
        _ => tr("Faccio partire", "Playing"),
    }
}

fn log(a: &Action) -> String {
    if a.kind == Do::Media {
        return format!("media {} {} {}", a.keys, a.name, a.text).split_whitespace().collect::<Vec<_>>().join(" ");
    }
    let what = [&a.name, &a.text, &a.keys].into_iter().find(|s| !s.is_empty()).cloned().unwrap_or_else(|| format!("{:?}", a.at));
    format!("{:?} {:?}", a.kind, shorten(&what, 80)).to_lowercase()
}

fn question(a: &Action, label: &str, title: &str) -> String {
    let here = if title.is_empty() { String::new() } else { format!(" ({})", shorten(title, 40)) };
    let what = match a.kind {
        Do::Click if label.is_empty() => tr("Posso cliccare nel punto indicato?", "Can I click on this spot?").to_string(),
        Do::Click => format!("{} «{}»?", tr("Posso cliccare", "Can I click"), shorten(label, 60)),
        Do::Type => format!("{} «{}»?", tr("Posso scrivere", "Can I type"), shorten(&a.text, 140)),
        Do::Media => format!("{}: {}?", tr("Posso farlo", "Can I do this"), media_name(&a.keys).to_lowercase()),
        Do::Key => format!("{} {}?", tr("Posso premere", "Can I press"), a.keys),
        _ => format!("{} {}?", tr("Posso aprire", "Can I open"), shorten(&a.text, 80)),
    };
    what + &here
}
