//! The whole engine against a pretend desktop, a pretend Claude and a pretend NVIDIA server.
use nubi::actions::{parse, Action, Do, Lines};
use nubi::agent::{Desktop, Handle, Hooks};
use nubi::apps::{self, Win};
use nubi::brain::{Brains, Claude, Stop, ThinkFilter, FIRST_WORD};
use nubi::config::Config;
use nubi::router::{open_first, route, times};
use nubi::safety::{judge, Place, Verdict};
use nubi::screen::{pick, redact, Element, Screen};
use nubi::voice::*;
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

type Did = Arc<Mutex<Vec<String>>>;

struct Desk {
    did: Did,
    hwnd: isize,
    pos: (i32, i32),
    held: Arc<AtomicBool>,
    els: Vec<Element>,
    wins: Vec<Win>,
    pinned: isize,
    /// after the first click another window comes up: because of the click, or because the user went there
    then: Option<(isize, bool)>,
    under: bool,
    typed: String,
    playing: Option<(String, String, bool)>,
}

fn el(role: &'static str, name: &str, y: i32) -> Element {
    Element { role, name: name.into(), rect: (0, y, 80, y + 20), ..Default::default() }
}

impl Desktop for Desk {
    fn windows(&mut self) -> Vec<Win> { self.wins.clone() }
    fn pin(&mut self, w: isize) { self.pinned = w }
    fn in_front(&mut self) -> (isize, bool) { (self.hwnd, self.under) }
    fn song(&mut self, _: &str) -> Option<(String, String, bool)> { self.playing.clone() }
    fn arrived(&mut self, _: &str, before: isize, _: Duration) -> Option<isize> { (self.hwnd != before).then_some(self.hwnd) }
    fn media(&mut self, act: &str, app: &str, n: u32) -> Result<String, String> { self.did.lock().unwrap().push(format!("media {act} {app} {n}")); Ok("Now playing X.".into()) }
    fn snapshot(&mut self) -> Screen {
        let (hwnd, proc, title) = self.context();
        Screen { title, proc, hwnd, elements: pick(self.els.clone()).0, ..Default::default() }
    }
    fn context(&mut self) -> (isize, String, String) {
        let h = if self.pinned != 0 { self.pinned } else { self.hwnd };
        self.wins.iter().find(|w| w.hwnd == h).map_or((h, "notepad.exe".into(), "Notes".into()), |w| (h, w.proc.clone(), w.title.clone()))
    }
    fn focused(&mut self) -> (String, String, bool) { ("Edit".into(), "Name".into(), false) }
    fn picture(&mut self) -> Result<Vec<u8>, String> { Ok(b"jpg".to_vec()) }
    fn forget_picture(&mut self) {}
    fn from_picture(&self, x: i32, y: i32) -> Result<(i32, i32), String> { Ok((x, y)) }
    fn label_at(&mut self, _: i32, _: i32) -> (String, String) { Default::default() }
    fn live_point(&mut self, e: &Element) -> Result<(i32, i32), String> { Ok(e.center()) }
    fn cursor(&self) -> (i32, i32) { self.pos }
    fn modifiers_down(&self) -> bool { self.held.load(Ordering::Relaxed) }
    fn ours_at(&self, _: i32, _: i32) -> bool { false }
    fn activate(&mut self, _: isize) -> bool { true }
    fn move_to(&mut self, x: i32, y: i32) { self.pos = (x, y) }
    fn click(&mut self, x: i32, y: i32, _: bool, _: bool) -> Result<(), String> { 
        self.pos = (x, y);
        self.did.lock().unwrap().push(format!("click {x},{y}"));
        if let Some((w, user)) = self.then.take() {
            (self.hwnd, self.under) = (w, user);
            if user { self.pos = (900, 900) }
        }
        Ok(())
    }
    fn type_text(&mut self, s: &str, _: bool, _: &Stop) -> Result<(), String> { self.typed = s.into(); self.did.lock().unwrap().push(format!("type {s}")); Ok(()) }
    fn key(&mut self, k: &str, _: u32) -> Result<(), String> { 
        self.did.lock().unwrap().push(format!("key {k}"));
        if k == "enter" && self.typed.contains("supreme") { self.playing = Some(("SIRI".into(), "thasup".into(), true)); }
        Ok(())
    }
    fn scroll(&mut self, up: bool, _: u32) -> Result<(), String> { self.did.lock().unwrap().push(format!("scroll {up}")); Ok(()) }
    fn open(&mut self, w: &str) -> Result<(), String> { self.did.lock().unwrap().push(format!("open {w}")); self.hwnd += 1; Ok(()) }
    fn focus(&mut self, _: &str) -> Result<(), String> { self.hwnd = 77; Ok(()) }
}

#[derive(Default)]
struct Ui { yes: bool, asked: Mutex<Vec<String>>, end: Mutex<Option<(String, bool)>>, lost: AtomicBool }
impl Hooks for Ui {
    fn state(&self, _: &str, _: bool) {}
    fn pointer(&self, _: i32, _: i32, _: &str, _: Option<(i32, i32, i32, i32)>) {}
    fn pointer_hide(&self) {}
    fn step_aside(&self) {}
    fn confirm(&self, t: &str, _: &Stop) -> bool { self.asked.lock().unwrap().push(t.into()); self.yes }
    fn ask(&self, _: &str, _: &Stop) -> String { "blue".into() }
    fn finished(&self, t: &str, ok: bool, _: bool) { *self.end.lock().unwrap() = Some((t.into(), ok)); }
    fn needs_brain(&self) { self.lost.store(true, Ordering::Relaxed); }
}

/// Text to stream back, an HTTP status, or silence.
enum Reply { Say(String), Status(u16), Silence(u64) }
struct Server { url: String, got: Arc<Mutex<Vec<(String, Value)>>> }
fn nvidia(replies: Vec<Reply>) -> Server {
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://127.0.0.1:{}/v1", l.local_addr().unwrap().port());
    let got: Arc<Mutex<Vec<(String, Value)>>> = Default::default();
    let (g, q) = (got.clone(), Arc::new(Mutex::new(replies.into_iter())));
    std::thread::spawn(move || for s in l.incoming() {
        let (g, q, mut s) = (g.clone(), q.clone(), s.unwrap());
        std::thread::spawn(move || {
            let mut r = BufReader::new(s.try_clone().unwrap());
            loop {
                let (mut len, mut auth, mut line) = (0, String::new(), String::new());
                loop {
                    line.clear();
                    if r.read_line(&mut line).unwrap_or(0) == 0 { return; }
                    let low = line.to_lowercase();
                    if let Some(v) = low.strip_prefix("content-length:") { len = v.trim().parse().unwrap(); }
                    if low.starts_with("authorization:") { auth = line[14..].trim().into(); }
                    if line.trim().is_empty() { break; }
                }
                let mut body = vec![0; len];
                r.read_exact(&mut body).unwrap();
                g.lock().unwrap().push((auth, serde_json::from_slice(&body).unwrap()));
                let reply = q.lock().unwrap().next().expect("an unexpected request");
                match reply {
                    Reply::Status(c) => { let b = "Function 'x': Not found for account 'y'"; write!(s, "HTTP/1.1 {c} X\r\nContent-Length: {}\r\n\r\n{b}", b.len()).unwrap() }
                    Reply::Silence(ms) => { std::thread::sleep(Duration::from_millis(ms)); return; }
                    Reply::Say(t) => {
                        let mut b = String::new();
                        for c in t.chars().collect::<Vec<_>>().chunks(5) { b += &format!("data: {}\n\n", json!({"choices": [{"delta": {"content": c.iter().collect::<String>()}}]})); }
                        b += "data: {\"choices\": []}\n\ndata: [DONE]\n\n";
                        write!(s, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{b}", b.len()).unwrap();
                    }
                }
            }
        });
    });
    Server { url, got }
}
fn say(v: &[Value]) -> Reply { Reply::Say(lines(v)) }
fn lines(v: &[Value]) -> String { v.iter().map(Value::to_string).collect::<Vec<_>>().join("\n") }

static ONE: Mutex<()> = Mutex::new(());
struct Run { took: Duration, did: Vec<String>, end: Option<(String, bool)>, asked: Vec<String>, claude: Vec<String>, lost: bool, _one: MutexGuard<'static, ()> }
#[derive(Default)]
struct Setup { claude: Option<Vec<String>>, key: bool, yes: bool, request: Option<&'static str>, els: Option<Vec<Element>>, held_ms: u64, stop_ms: u64, wins: Vec<Win>, then: Option<(isize, bool)> }

fn go(setup: Setup, cfg: Config) -> Run {
    let one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let dir = std::env::temp_dir().join(format!("nubi-test-{}-{:?}", std::process::id(), Instant::now()).replace([' ', '{', '}', ':', ','], ""));
    std::fs::create_dir_all(&dir).unwrap();
    let log = dir.join("log");
    std::env::set_var("APPDATA", &dir);
    std::env::set_var("FAKE_LOG", &log);
    std::env::set_var("FAKE_TURNS", json!(setup.claude.clone().unwrap_or_default()).to_string());
    std::env::set_var("PATH", "/usr/bin:/bin:/usr/local/bin"); // no real claude
    let fake = vec!["python3".to_string(), concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fake_claude.py").to_string()];
    let fake = vec![which(&fake[0]), fake[1].clone()];
    let mut els = vec![el("Button", "New", 0), el("Button", "Delete", 30), el("Button", "Next", 60), el("Button", "Help", 90), el("Edit", "Name", 200), el("Edit", "Password", 240)];
    els[5].password = true;
    let did = Did::default();
    let held = Arc::new(AtomicBool::new(setup.held_ms > 0));
    let desk = Desk { did: did.clone(), hwnd: 10, pos: (0, 0), held: held.clone(), els: setup.els.unwrap_or(els), wins: setup.wins.clone(), pinned: 0, then: setup.then, under: false, typed: String::new(), playing: Some(("Innuendo".into(), "Queen".into(), true)) };
    let ui = Arc::new(Ui { yes: setup.yes, ..Default::default() });
    let brains = Brains::new(Arc::new(Mutex::new(cfg)), Arc::new(Mutex::new(if setup.key { "nvapi-test".into() } else { String::new() })), setup.claude.map(|_| fake));
    let h = Handle::start(brains, ui.clone(), move || Ok(desk));
    h.submit(setup.request.unwrap_or("please do it"), false);
    let start = Instant::now();
    while ui.end.lock().unwrap().is_none() && !ui.lost.load(Ordering::Relaxed) {
        assert!(start.elapsed() < Duration::from_secs(20), "no answer");
        std::thread::sleep(Duration::from_millis(5));
        if setup.held_ms > 0 && start.elapsed().as_millis() as u64 > setup.held_ms && held.swap(false, Ordering::Relaxed) {
            assert!(did.lock().unwrap().is_empty(), "acted while Ctrl was held");
        }
        if setup.stop_ms > 0 && start.elapsed().as_millis() as u64 > setup.stop_ms { h.stop(); }
    }
    let took = start.elapsed();
    drop(h);
    let claude = std::fs::read_to_string(&log).unwrap_or_default().lines().map(String::from).collect();
    let _ = std::fs::remove_dir_all(dir);
    let r = Run { took, did: did.lock().unwrap().clone(), end: ui.end.lock().unwrap().clone(), asked: ui.asked.lock().unwrap().clone(), claude, lost: ui.lost.load(Ordering::Relaxed), _one: one };
    r
}
fn which(n: &str) -> String { std::env::split_paths("/usr/local/bin:/usr/bin").map(|d| d.join(n)).find(|p| p.exists()).unwrap().to_string_lossy().into() }
fn claude(turns: &[&[Value]]) -> Setup { Setup { claude: Some(turns.iter().map(|t| lines(t)).collect()), ..Default::default() } }
/// The last words without the "Done!" that says something was done.
fn said(r: &Run) -> String {
    let (t, ok) = r.end.clone().unwrap();
    assert!(ok, "{t}");
    ["Done!", "All done!"].iter().find_map(|h| t.strip_prefix(h)).unwrap_or_else(|| panic!("doesn't say it is done: {t}")).trim().to_string()
}
fn done(s: &str) -> Value { json!({"do": "done", "text": s}) }
fn click(i: i64) -> Value { json!({"do": "click", "id": i}) }
fn cfg() -> Config { Config::default() }
fn fast(s: &Server) -> Config { Config { fast_url: s.url.clone(), ..cfg() } }

#[test]
fn clicks_types_and_finishes() {
    let r = go(claude(&[&[click(1), json!({"do": "type", "id": 5, "text": "Ada"}), json!({"do": "look"})], &[done("Created.")]]), cfg());
    assert_eq!(r.did, ["click 40,10", "click 40,210", "type Ada"]);
    assert_eq!(said(&r), "Created.");
    assert!(r.claude.len() == 2 && r.claude[0].contains("please do it") && r.claude[0].contains("[1] Button"));
}
#[test]
fn risky_click_needs_a_yes() {
    let t: &[&[Value]] = &[&[click(2), click(1)], &[done("ok")]];
    let r = go(claude(t), cfg());
    assert!(r.did.is_empty() && r.asked.len() == 1 && r.claude[1].contains("said no"));
    drop(r);
    assert_eq!(go(Setup { yes: true, ..claude(&[&[click(2), click(1)], &[done("ok")]]) }, cfg()).did, ["click 40,40", "click 40,10"]);
}
#[test]
fn a_password_is_never_typed() {
    let r = go(Setup { yes: true, ..claude(&[&[json!({"do": "type", "id": 6, "text": "hunter2"})], &[done("you do it")]]) }, cfg());
    assert!(r.did.is_empty() && r.claude[1].contains("refused"));
}
#[test]
fn blind_click_asks_and_a_sparse_app_gets_a_picture() {
    let r = go(Setup { els: Some(vec![el("Text", "hi", 0)]), ..claude(&[&[json!({"do": "click", "x": 5, "y": 6})], &[done("k")]]) }, cfg());
    assert!(r.asked.len() == 1 && r.claude[0].contains("image/jpeg"));
}
#[test]
fn old_ids_die_with_their_window() {
    let r = go(claude(&[&[json!({"do": "open", "text": "Spotify"}), click(1)], &[done("k")]]), cfg());
    assert!(r.did == ["open Spotify"] && r.claude[1].contains("another window"));
}
#[test]
fn questions_go_back_to_the_model() {
    assert!(go(claude(&[&[json!({"do": "ask", "text": "colour?"})], &[done("k")]]), cfg()).claude[1].contains("USER ANSWERED: blue"));
}
#[test]
fn stop_works_midway() {
    let r = go(Setup { stop_ms: 1200, ..claude(&[&[json!({"do": "wait", "ms": 9000}), click(1)]]) }, cfg());
    assert!(r.did.is_empty(), "it still did {:?}", r.did);
    assert_eq!(r.end.unwrap().0, "Stopped.");
    assert!(r.took < Duration::from_secs(3), "{:?}", r.took); // only the request, not the wait for the other tests
}
#[test]
fn waits_while_ctrl_is_held() {
    assert_eq!(go(Setup { held_ms: 900, ..claude(&[&[click(1)], &[done("k")]]) }, cfg()).did.len(), 1);
}
#[test]
fn login_error_is_explained() {
    let r = go(Setup { claude: Some(vec!["ERROR Not logged in · Please run /login".into()]), ..Default::default() }, cfg());
    let (t, ok) = r.end.unwrap();
    assert!(!ok && t.contains("sign in"));
}
#[test]
fn no_brain_shows_where_to_fix_it() {
    let r = go(Setup { request: Some("apri spotify e abbassa la luminosità"), ..Default::default() }, cfg());
    assert!(r.lost && r.did.is_empty());
}
#[test]
fn quick_commands_need_no_brain() {
    let r = go(Setup { request: Some("Apri Spotify."), ..Default::default() }, cfg());
    assert!(r.did == ["open spotify"] && r.end.unwrap().1);
}
#[test]
fn fast_brain_works_alone_and_hides_its_thoughts() {
    let s = nvidia(vec![say(&[json!({"do": "click", "id": 1, "name": "New"})]), Reply::Say(format!("<think>{}\n</think>{}", json!({"do": "key", "keys": "a"}), done("ok")))]);
    let r = go(Setup { key: true, ..claude(&[]) }, fast(&s));
    assert!(r.did == ["click 40,10"] && said(&r) == "ok" && r.claude.is_empty());
    let g = s.got.lock().unwrap();
    assert!(g[1].0 == "Bearer nvapi-test" && g[1].1["chat_template_kwargs"]["enable_thinking"] == false);
    let u: Vec<_> = g[1].1["messages"].as_array().unwrap().iter().filter(|m| m["role"] == "user").map(|m| m["content"].as_str().unwrap()).collect();
    assert!(u[0].contains("old screen removed") && u[1].contains("WINDOW"));
}
#[test]
fn wrong_number_right_name() {
    let s = nvidia(vec![say(&[json!({"do": "click", "id": 4, "name": "Next"})]), say(&[done("ok")])]);
    assert_eq!(go(Setup { key: true, ..Default::default() }, fast(&s)).did, ["click 40,70"]);
}
#[test]
fn done_too_early_is_checked_unless_the_number_is_there() {
    let s = nvidia(vec![say(&[click(1), done("Created!")]), say(&[done("Really")])]);
    assert_eq!(said(&go(Setup { key: true, ..Default::default() }, fast(&s))), "Really");
    let s = nvidia(vec![say(&[json!({"do": "type", "text": "x"}), done("It's 1042")])]);
    let mut e: Vec<_> = (0..4).map(|i| el("Button", ["a", "b", "c", "d"][i as usize], i * 30)).collect();
    e.push(el("Text", "Display is 1,042", 300));
    assert!(go(Setup { key: true, els: Some(e), ..Default::default() }, fast(&s)).end.unwrap().1);
    assert_eq!(s.got.lock().unwrap().len(), 1);
}
#[test]
fn stuck_hands_over_with_progress() {
    let s = nvidia(vec![say(&[click(1), click(99)]), say(&[click(99)])]);
    let r = go(Setup { key: true, ..claude(&[&[done("by Claude")]]) }, fast(&s));
    assert!(said(&r) == "by Claude" && r.claude[0].contains("ALREADY DONE: click") && r.claude[0].contains("please do it"));
}
#[test]
fn limit_hands_over_or_explains() {
    let s = nvidia(vec![Reply::Status(429)]);
    assert_eq!(go(Setup { key: true, ..claude(&[&[done("by Claude")]]) }, fast(&s)).end.unwrap().0, "by Claude");
    let s = nvidia(vec![Reply::Status(429)]);
    let r = go(Setup { key: true, ..Default::default() }, Config { brain: "fast".into(), ..fast(&s) });
    assert!(r.end.unwrap().0.contains("too many requests"));
}
#[test]
fn a_no_never_moves_to_another_brain() {
    let d = || say(&[json!({"do": "click", "id": 2, "name": "Delete"})]);
    let s = nvidia(vec![d(), d(), d(), say(&[done("Left it alone")])]);
    let r = go(Setup { key: true, ..claude(&[]) }, fast(&s));
    assert!(r.did.is_empty() && r.end.unwrap().0 == "Left it alone" && r.claude.is_empty());
}
#[test]
fn a_silent_model_is_replaced_and_unknown_switches_dropped() {
    let s = nvidia(vec![Reply::Silence(3000), Reply::Status(400), say(&[done("ok")])]);
    *FIRST_WORD.lock().unwrap() = Duration::from_millis(1500);
    let r = go(Setup { key: true, ..Default::default() }, fast(&s));
    let g = s.got.lock().unwrap();
    assert!(r.end.unwrap().0 == "ok" && g[0].1["model"] != g[1].1["model"] && g[2].1.get("chat_template_kwargs").is_none());
}
#[test]
fn apps_open_before_anyone_thinks() {
    let s = nvidia(vec![say(&[done("ok")])]);
    let r = go(Setup { key: true, request: Some("Apri Spotify e abbassa la luminosità"), ..Default::default() }, fast(&s));
    assert!(r.did == ["open spotify"] && s.got.lock().unwrap()[0].1.to_string().contains("ALREADY DONE: opened spotify"));
}
#[test]
fn the_key_never_travels_unencrypted() {
    let r = go(Setup { key: true, ..Default::default() }, Config { fast_url: "http://example.com/v1".into(), ..cfg() });
    assert!(!r.end.unwrap().1);
}
#[test]
fn claude_gets_no_tools() {
    let a = Claude::args(&cfg(), "p");
    let i = a.iter().position(|x| x == "--tools").unwrap();
    assert!(a[i + 1].is_empty() && a.contains(&"--strict-mcp-config".to_string()));
}
fn win(hwnd: isize, app: &str, proc: &str, title: &str, monitor: usize) -> Win { Win { hwnd, app: app.into(), proc: proc.into(), title: title.into(), monitor, minimized: false } }
fn desk() -> Vec<Win> {
    vec![win(10, "Google Chrome", "chrome.exe", "Spotify – Web Player - Google Chrome", 1), win(20, "Discord", "Discord.exe", "#generale - Discord", 1), win(30, "Spotify", "Spotify.exe", "Queen - Innuendo", 2),
        win(40, "Blocco note", "Notepad.exe", "appunti - Blocco note", 2), win(50, "Visual Studio Code", "Code.exe", "main.rs - nubi", 2)]
}
#[test]
fn a_song_is_skipped_once_without_a_brain() {
    let r = go(Setup { request: Some("NUBI, manda avanti la canzone da Spotify"), wins: desk(), ..Default::default() }, cfg());
    assert!(r.did == ["media next spotify 1"] && said(&r) == "Now playing X.");
}
#[test]
fn a_model_that_insists_skips_only_once() {
    let next = || say(&[json!({"do": "media", "act": "next"}), json!({"do": "look"})]);
    let s = nvidia(vec![next(), next(), say(&[json!({"do": "key", "keys": "nexttrack"}), json!({"do": "look"})])]);
    let r = go(Setup { key: true, ..claude(&[&[click(3)], &[done("k")]]) }, fast(&s));
    assert_eq!(r.did, ["media next  1", "click 40,70"]); // "Next" in Notepad is another matter
    // Spotify's own button is the same thing
    let s = nvidia(vec![say(&[json!({"do": "click", "id": 3}), json!({"do": "look"})]), say(&[json!({"do": "media", "act": "next"}), json!({"do": "look"})]), say(&[done("ok")])]);
    drop(r);
    let r = go(Setup { key: true, request: Some("la prossima su spotify, dai"), wins: desk(), ..Default::default() }, fast(&s));
    assert_eq!(r.did, ["click 40,70"]);
}
#[test]
fn a_song_is_found_and_played_without_a_brain() {
    let r = go(Setup { request: Some("riproduci siri di das supreme"), wins: desk(), ..Default::default() }, cfg());
    assert_eq!(r.did, ["open Spotify", "key ctrl+k", "key ctrl+a", "type siri das supreme", "key enter"]);
    let (t, ok) = r.end.unwrap();
    assert!(ok && t.contains("Now playing «SIRI» by thasup"), "{t}");
}
#[test]
fn a_song_that_never_starts_is_not_called_done() {
    let s = nvidia(vec![say(&[done("Spotify didn't start it")])]);
    let r = go(Setup { key: true, request: Some("riproduci qualcosa di sconosciuto su spotify"), wins: desk(), ..Default::default() }, fast(&s));
    assert_eq!(r.did.iter().filter(|d| *d == "key enter").count(), 2);
    assert!(s.got.lock().unwrap()[0].1.to_string().contains("nothing started playing"));
}
#[test]
fn asking_for_songs() {
    let m = |s: &str| route(s).filter(|a| a.keys == "song").map(|a| a.name);
    for (s, q) in [("riproduci siri di tha supreme", "siri tha supreme"), ("Riproduci SIRI di DAS Supreme.", "siri das supreme"), ("apri spotify e metti i queen", "i queen"), ("metti blinding lights su spotify", "blinding lights"), ("fammi sentire una canzone di salmo", "una canzone salmo"),
        ("cerca salmo su spotify", "salmo"), ("play despacito on spotify", "despacito"), ("puoi riprodurre 90min di salmo", "90min salmo"), ("nubi metti la canzone m12ano", "m12ano")] {
        assert_eq!(m(s).as_deref(), Some(q), "{s}");
    }
    for s in ["metti il volume al 50", "metti in pausa", "riproduci il video", "riproduci la musica", "cerca lo-fi su youtube", "riproduci lofi su youtube", "metti i queen", "cerca un gatto", "riproduci siri e alza il volume", "metti a schermo intero"] {
        assert_eq!(m(s), None, "{s}");
    }
    assert!(apps::sounds_like("siri das supreme", "SIRI (feat. Lazza)", "tha Supreme") && apps::sounds_like("siri das supreme", "SIRI", "thasup") && apps::sounds_like("siri das supreme", "SIRI (feat. Lazza)", "thasup") && !apps::sounds_like("siri das supreme", "Innuendo", "Queen"));
}
#[test]
fn a_slow_model_gets_competition() {
    let s = nvidia(vec![Reply::Silence(9000), say(&[done("ok")])]);
    let r = go(Setup { key: true, ..Default::default() }, fast(&s));
    assert!(r.end.unwrap().0 == "ok" && r.took < Duration::from_secs(5), "{:?}", r.took);
}
#[test]
fn done_then_all_over_again_ends_there() {
    let s = nvidia(vec![say(&[click(1), done("Created!")]), say(&[click(1), done("Created!")])]);
    let r = go(Setup { key: true, ..Default::default() }, fast(&s));
    assert!(r.did.len() == 1 && said(&r) == "Created!");
    assert!(s.got.lock().unwrap()[1].1.to_string().contains("nothing visible changed"));
}
#[test]
fn a_text_is_never_typed_twice_even_with_only_a_picture() {
    let t = || say(&[json!({"do": "type", "text": "milk"}), done("Written.")]);
    let s = nvidia(vec![t(), t()]);
    let r = go(Setup { key: true, els: Some(vec![]), ..Default::default() }, fast(&s));
    assert!(r.did == ["type milk"] && said(&r) == "Written.");
}
#[test]
fn three_times_means_three() {
    let turn = || say(&[click(1), json!({"do": "look"})]);
    let s = nvidia(vec![turn(), turn(), turn(), turn(), say(&[done("ok")])]);
    assert_eq!(go(Setup { key: true, request: Some("clicca New tre volte"), ..Default::default() }, fast(&s)).did.len(), 3);
}
#[test]
fn works_in_the_app_the_request_names_on_any_screen() {
    let r = go(Setup { request: Some("crea una playlist su spotify"), wins: desk(), ..claude(&[&[done("k")]]) }, cfg());
    assert!(r.claude[0].contains("The request names Spotify") && r.claude[0].contains("WINDOW \\\"Queen - Innuendo\\\" (Spotify.exe)"), "{}", r.claude[0]);
}
#[test]
fn stays_there_when_the_user_goes_elsewhere_but_follows_its_own_clicks() {
    let go = |user| go(Setup { request: Some("fai una cosa su spotify"), wins: desk(), then: Some((20, user)), ..claude(&[&[click(1), json!({"do": "look"})], &[done("k")]]) }, cfg()).claude[1].clone();
    assert!(go(true).contains("(Spotify.exe)"));
    assert!(go(false).contains("(Discord.exe)"));
}
#[test]
fn old_requests_are_marked_as_handled() {
    let c = nubi::brain::PROMPT;
    assert!(c.contains("don't redo earlier requests") && c.contains("SINCE YOUR STEPS"));
}
#[test]
fn finding_windows_and_players() {
    let d = desk();
    let w = |s: &str| apps::window(s, &d, true).map(|i| d[i].hwnd);
    for (s, h) in [("Spotify", 30), ("spotify: \"Queen - Innuendo\"", 30), ("chrome", 10), ("innuendo", 30), ("notepad", 40), ("vscode", 50), ("generale", 20)] { assert_eq!(w(s), Some(h), "{s}"); }
    assert_eq!((w("whatsapp"), apps::window("innuendo", &d, false)), (None, None));
    let n = |s: &str| apps::named(s, &d).map(|i| d[i].hwnd);
    for (s, h) in [("manda avanti la canzone da spotify", Some(30)), ("scrivi ciao su Discord", Some(20)), ("scrivi il code review", None), ("scrivi latte nel blocco note", Some(40)), ("che ore sono?", None), ("copia da discord e incolla nel blocco note", Some(20)), ("leggi cosa c'è su chrome", Some(10))] {
        assert_eq!(n(s), h, "{s}");
    }
    let site = [win(1, "Google Chrome", "chrome.exe", "lofi - YouTube - Google Chrome", 0)];
    assert_eq!(apps::named("metti a schermo intero il video su youtube", &site), Some(0));
    assert_eq!(d[2].line(), "Spotify \"Queen - Innuendo\" (screen 2)");
    let inst: Vec<String> = ["WhatsApp", "Word", "Foto"].map(String::from).to_vec();
    assert_eq!(apps::mentioned("scrivi a luca su whatsapp che arrivo", &inst), Some(0));
    assert_eq!(apps::mentioned("che foto è questa", &inst), None);
    let ids: Vec<String> = ["308046B0AF4A39CB", "SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify", "MSEdge"].map(String::from).to_vec();
    assert_eq!((apps::player("spotify", &ids), apps::player("youtube", &ids), apps::player("vlc", &ids)), (Some(1), Some(0), None));
    assert_eq!((apps::player_name(&ids[1]), apps::player_name("Spotify.exe")), ("Spotify".into(), "Spotify".into()));
}
#[test]
fn many_ways_to_skip_a_song() {
    let m = |s: &str| route(s).filter(|a| a.kind == Do::Media).map(|a| format!("{} {} {}", a.keys, a.text, a.amount));
    for s in ["manda avanti la canzone da spotify", "Manda avanti la canzone su Spotify.", "nubi manda avanti la canzone di spotify", "puoi mandare avanti la canzone da spotify?", "salta questa canzone su spotify", "metti la prossima canzone su spotify", "prossima canzone spotify", "vai alla prossima su spotify", "cambia canzone su spotify", "skip this song on spotify", "canzone successiva su spotify"] {
        assert_eq!(m(s).as_deref(), Some("next spotify 1"), "{s}");
    }
    for (s, a) in [("salta la canzone", "next  1"), ("prossima canzone", "next  1"), ("next song", "next  1"), ("manda avanti di due canzoni", "next  2"), ("salta 3 canzoni su spotify", "next spotify 3"), ("torna alla canzone di prima", "previous  1"), ("canzone precedente", "previous  1"),
        ("metti in pausa", "pause  1"), ("pausa", "pause  1"), ("metti in pausa spotify", "pause spotify 1"), ("ferma la musica", "pause  1"), ("metti la musica in pausa", "pause  1"), ("riprendi la musica", "play  1"), ("play", "play  1"), ("ricomincia la canzone", "restart  1")] {
        assert_eq!(m(s).as_deref(), Some(a), "{s}");
    }
    for s in ["vai avanti", "manda avanti il video di 10 secondi", "salta", "metti bohemian rhapsody", "cambia lo sfondo", "ferma il download", "manda avanti la mail a luca", "vai alla pagina successiva", "torna indietro", "stop"] {
        assert_eq!(m(s), None, "{s}");
    }
    assert_eq!((times("clicca due volte su salva"), times("salta la canzone"), times("elimina tutte le righe"), times("press it 5 times")), (2, 1, 30, 5));
}
#[test]
fn clocks_are_not_changes() {
    let s = |t: &str, n: &str| Screen { hwnd: 1, title: "Spotify".into(), elements: vec![el("Text", t, 0), el("Text", n, 9)], ..Default::default() };
    assert_eq!(s("1:23", "A").since(&s("1:22", "A")), "");
    assert!(s("0:01", "B").since(&s("3:22", "A")).contains("\"B\""));
}
#[test]
fn routing() {
    let o = |s: &str| route(s).map(|a| a.text);
    assert_eq!(o("apri youtube.com").unwrap(), "https://youtube.com");
    assert_eq!(o("open the calculator please").unwrap(), "calculator");
    assert_eq!(o("cerca lo-fi & jazz su youtube").unwrap(), "https://www.youtube.com/results?search_query=lo-fi+%26+jazz");
    assert_eq!(route("NUBI, scorri giù").unwrap().kind, Do::Scroll);
    for s in ["apri spotify e abbassa la luce", "apri il file della tesi", "scrivi a Luca che arrivo", "cerca un gatto e apri il primo video su youtube"] {
        assert!(route(s).is_none(), "{s}");
    }
    for (s, a) in [("apri spotify e metti i queen", Some("spotify")), ("Open Calculator and add 12 and 30", Some("calculator")), ("NUBI, apri il blocco note, scrivi ciao", Some("blocco note")), ("apri spotify", None), ("scrivi ciao e apri spotify", None)] {
        assert_eq!(open_first(s).as_deref(), a, "{s}");
    }
}
#[test]
fn safety_rules() {
    let p = Place::default();
    let key = |k: &str| Action::key(k, 1);
    let c = Action { id: Some(1), ..Action::new(Do::Click) };
    let b = |l| Place { label: l, role: "Button", ..p };
    let refused = |v| matches!(v, Verdict::Refuse(_));
    assert_eq!(judge(&key("enter"), &Place { proc: "WhatsApp.exe", ..p }, false), Verdict::Confirm);
    assert_eq!(judge(&key("enter"), &Place { proc: "notepad.exe", title: "a", ..p }, false), Verdict::Allow);
    assert_eq!(judge(&Action { text: "dir".into(), ..Action::new(Do::Type) }, &Place { proc: "powershell.exe", ..p }, false), Verdict::Confirm);
    for s in ["file:///c:/x.exe", "javascript:alert(1)", " JavaScript:x"] { assert!(refused(judge(&Action::open(s), &p, false)), "{s}"); }
    for s in ["Paga ora", "Non salvare", "Delete", "Don't save", "Elimina"] { assert_eq!(judge(&c, &b(s), false), Verdict::Confirm, "{s}"); }
    assert_eq!(judge(&c, &b("Impostazioni"), false), Verdict::Allow);
    assert_eq!(judge(&c, &b("Impostazioni"), true), Verdict::Confirm);
    assert_eq!(judge(&Action { risky: true, ..c.clone() }, &b("Avanti"), false), Verdict::Confirm);
    assert_eq!(judge(&key("shift+delete"), &p, false), Verdict::Confirm);
    assert_eq!(judge(&Action::new(Do::Scroll), &p, true), Verdict::Allow);
}
#[test]
fn parsing() {
    let mut l = Lines::default();
    assert!(l.feed("{\"do\":\"lo").is_empty());
    assert_eq!(l.feed("ok\"}\n{\"do\""), ["{\"do\":\"look\"}"]);
    assert_eq!(l.flush().unwrap(), "{\"do\"");
    assert!(parse("```json").unwrap().is_none());
    assert_eq!(parse(r#"{"do":"key","keys":"Ctrl + S"}"#).unwrap().unwrap().keys, "ctrl+s");
    for s in [r#"{"do":"rm"}"#, r#"{"do":"click"}"#, r#"{"do":"click","id":"a"}"#, "{oops"] { assert!(parse(s).is_err(), "{s}"); }
    let mut f = ThinkFilter::default();
    let s: String = ["a<th", "ink>b", "c</thi", "nk>d<", "è"].iter().map(|c| f.feed(c)).collect();
    assert_eq!(s + &f.flush(), "ad<è");
}
#[test]
fn config_survives_garbage() {
    let c = Config::parse(r#"{"scale": 9, "accent": 3, "model": "opus", "brain": "never", "junk": 1}"#);
    assert_eq!((c.scale, c.accent, c.model.as_str(), c.brain.as_str()), (1.8, cfg().accent, "opus", "auto"));
    assert_eq!(Config::parse("not json"), cfg());
}
#[test]
fn secrets_stay_home() {
    let s = redact("card 4111 1111 1111 1111 key nvapi-abcdefghijklmnop phone 0332 123456 id 1234567890123");
    assert!(!s.contains("4111") && !s.contains("abcdef") && s.contains("0332 123456"));
}
#[test]
fn hears_its_name() {
    for (t, c) in [("NUBI, apri Spotify.", Some("apri Spotify.")), ("Ehi Nubi apri la posta", Some("apri la posta")), ("Nuby?", Some("")), ("Newbie, open it", Some("open it")), ("che nuvole oggi", None), ("le nubi sono basse", None), ("nubile", None)] {
        assert_eq!(after_wake(t).as_deref(), c, "{t}");
    }
    let mut w = Wake::default();
    let s = |x: &'static str| move || x.to_string();
    assert_eq!(w.hear(s("the tv is on"), || panic!()), None);
    assert_eq!(w.hear(s("nubi"), s("NUBI?")), Some(Heard::Name));
    assert_eq!(w.hear(|| panic!(), s("scorri giù")), Some(Heard::Command("scorri giù".into())));
    assert_eq!(w.hear(s("scorri su"), || panic!()), None);
}
#[test]
fn finds_speech_in_a_noisy_room() {
    let mut seed = 1u32;
    let mut noise = |sec: f32, v: f32| (0..(RATE as f32 * sec) as usize).map(|_| { seed ^= seed << 13; seed ^= seed >> 17; seed ^= seed << 5; (seed as f32 / u32::MAX as f32 - 0.5) * 3.4 * v }).collect::<Vec<f32>>();
    let all = [noise(2.0, 0.003), noise(1.2, 0.08), noise(1.0, 0.003), noise(0.1, 0.1), noise(1.0, 0.003)].concat();
    let mut b = Bursts::new(0.65);
    let out: Vec<f32> = all.chunks_exact(BLOCK).filter_map(|x| b.feed(x)).map(|v| v.len() as f32 / RATE as f32).collect();
    assert!(out.len() == 1 && out[0] > 1.2 && out[0] < 2.5, "{out:?}"); // the cough is ignored
    let mut b = Bursts::new(0.65);
    assert!(noise(60.0, 0.03).chunks_exact(BLOCK).filter(|x| b.feed(x).is_some()).count() <= 5); // a fan stops counting as speech
}
#[test]
fn mends_what_the_speech_model_bends() {
    // all of these came out of the real model
    for (a, b) in [("Mettila canzone blinding lights di The Weeknd", "metti la canzone blinding lights di The Weeknd"), ("Metilla canzone x", "metti la canzone x"), ("mette in pausa la musica", "metti in pausa la musica"), ("metta in pausa la musica.", "metti in pausa la musica."), ("metin pausa la musica", "metti in pausa la musica"),
        ("api il blocco notte e scrivi latte", "apri il blocco note e scrivi latte"), ("riproduce siri di tha Supreme", "riproduci siri di tha Supreme"), ("riproducisire di tha Supreme", "riproduci sire di tha Supreme"), ("apri discord scrivia Marco", "apri discord scrivi a Marco"),
        ("apri Spotify", "apri Spotify"), ("riproduci Siri di tha Supreme", "riproduci Siri di tha Supreme"), ("metti la sveglia", "metti la sveglia"),
        ("ti produci siri di tassupri", "riproduci siri di tassupri"), ("i producissili di Tassuprim", "riproduci ssili di Tassuprim"), ("le produci 90 di Salmo", "riproduci 90 di Salmo"), ("asce il volume.", "alza il volume."), ("riproduci il video", "riproduci il video"), ("Prassima canzone.", "prossima canzone."), ("app Spotify Meti Queen", "apri Spotify Meti Queen"), ("apri Spotify, meti i Queen", "apri Spotify, metti i Queen"),
        ("salva il file", "salva il file"), ("carica la pagina", "carica la pagina"), ("scrivi a Luca e porta il pane", "scrivi a Luca e porta il pane"), ("open Discord", "open Discord"), ("che ore sono", "che ore sono")] {
        assert_eq!(tidy(a), b);
    }
    assert_eq!(merge("riproduci Siri di Tassupri.", "riproduci silly di tha Supreme."), "riproduci Siri di tha Supreme.");
    assert_eq!(merge("fammi sentire il rockstar di sfera e basta.", "fammi sentire il rockstar di Sfera Ebbasta."), "fammi sentire il rockstar di Sfera Ebbasta.");
    assert_eq!(merge("riproduci qualcosa", "Artisti: Salmo, Queen, Drake, Lazza, Blanco, Mahmood, Geolier"), "riproduci qualcosa");
    assert_eq!(command("Menubi manda avanti la canzone da Spotify.").as_deref(), Some("manda avanti la canzone da Spotify."));
    assert_eq!(command("Numbi mette in pausa la musica.").as_deref(), Some("metti in pausa la musica."));
    assert_eq!(command("Domani piove"), None);
    assert_eq!(once("Nubi, metti in pausa. Nubi, metti in pausa. Nubi, metti in pausa."), "Nubi, metti in pausa.");
    assert_eq!(once("NUBI apri spotify nubi apri spotify"), "NUBI apri spotify");
    assert_eq!(once("scrivi ciao ciao"), "scrivi ciao ciao");
    assert_eq!(route(&tidy("riproduci Siri di tha Supreme.")).unwrap().name, "siri tha supreme");
}
#[test]
fn knows_what_to_expect() {
    let mut w = Wake::default();
    assert_eq!(w.hear(|| "Nubi apri spotify".into(), || "Nuvi, apri Spotify".into()), Some(Heard::Command("apri Spotify".into())));
    assert_eq!(w.hear(|| "nubi apri".into(), || "Il cane dorme".into()), None);
    assert!(about_music("riproduci Siri di das Supreme") && !about_music("apri Discord"));
    assert!(hint(true, true).contains("tha Supreme") && hint(true, false).starts_with("NUBI"));
}
#[test]
fn resamples_without_changing_the_pitch() {
    let mut r = Resampler::new(48_000);
    let mut out = vec![];
    let sine: Vec<f32> = (0..48_000).map(|i| (i as f32 * 440.0 * std::f32::consts::TAU / 48_000.0).sin()).collect();
    for c in sine.chunks(441) { r.feed(c, &mut out); }
    assert!((out.len() as i32 - 16_000).abs() < 25);
    let crossings = out.windows(2).filter(|w| w[0] < 0.0 && w[1] >= 0.0).count();
    assert!((438..=441).contains(&crossings), "{crossings}");
    // 11 kHz can't exist at 16 kHz: it must vanish, not come back as 5 kHz
    let (mut r, mut out) = (Resampler::new(48_000), vec![]);
    r.feed(&(0..48_000).map(|i| (i as f32 * 11_000.0 * std::f32::consts::TAU / 48_000.0).sin()).collect::<Vec<_>>(), &mut out);
    assert!(level(&out[200..15_000]) < 0.01, "{}", level(&out[200..15_000]));
    let (mut r, mut out) = (Resampler::new(44_100), vec![]);
    r.feed(&(0..44_100).map(|i| (i as f32 * 6_000.0 * std::f32::consts::TAU / 44_100.0).sin()).collect::<Vec<_>>(), &mut out);
    assert!(level(&out[200..15_000]) > 0.65, "{}", level(&out[200..15_000]));
}

#[test]
fn an_account_without_models_is_told_apart_from_a_bad_key() {
    use nubi::brain::{try_key, BrainError};
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let t = |r: Vec<Reply>| { let s = nvidia(r); try_key(&fast(&s), "nvapi-test") };
    assert_eq!(t(vec![Reply::Status(404), Reply::Status(404)]).unwrap_err(), BrainError::Account);
    assert_eq!(t(vec![Reply::Status(401)]).unwrap_err(), BrainError::Key);
    assert_eq!(t(vec![Reply::Status(403), Reply::Status(403)]).unwrap_err(), BrainError::Key);
    assert!(matches!(t(vec![Reply::Status(404), Reply::Status(503)]).unwrap_err(), BrainError::Down(_)));
    assert!(t(vec![Reply::Status(403), say(&[done("ciao")])]).is_ok()); // one closed model isn't a bad key
}

#[test]
fn updates_are_checked_before_anything_else() {
    use nubi::update::*;
    use sha2::{Digest, Sha256};
    assert_eq!((version("v0.4.10"), version("1.2"), version("1.2.3-beta"), version("x")), (Some((0, 4, 10)), None, None, None));
    assert!(version("0.10.0") > version("0.9.9"));
    let src = Source::github();
    let exe = b"MZ pretend program";
    let sha: String = Sha256::digest(exe).iter().map(|b| format!("{b:02x}")).collect();
    let good = json!({"tag_name": "v9.0.0", "body": "## Novità\n- **Vetro** più bello", "assets": [{"name": "NUBI.exe", "size": exe.len(), "digest": format!("sha256:{sha}"),
        "browser_download_url": format!("https://github.com/{REPO}/releases/download/v9.0.0/NUBI.exe")}]});
    let r = parse(&good, &src).unwrap();
    assert_eq!((r.version, r.notes.as_str()), ((9, 0, 0), "Novità"));
    assert!(verify(&r, exe).is_ok() && verify(&r, b"MZ pretend progran").is_err() && verify(&r, b"MZ").is_err());
    let not_a_program = Release { size: 2, sha256: Sha256::digest(b"hi").iter().map(|b| format!("{b:02x}")).collect(), ..r };
    assert!(verify(&not_a_program, b"hi").is_err());
    for (path, bad) in [("/assets/0/browser_download_url", json!("https://github.com/someone/else/releases/download/v9.0.0/NUBI.exe")), ("/assets/0/digest", Value::Null), ("/assets/0/digest", json!("sha256:zz")),
        ("/assets/0/size", json!(9_999_999_999u64)), ("/tag_name", json!("latest")), ("/assets/0/name", json!("other.exe"))] {
        let mut v = good.clone();
        *v.pointer_mut(path).unwrap() = bad;
        assert!(parse(&v, &src).is_none(), "{path}");
    }
    let mut v = good.clone();
    v["prerelease"] = true.into();
    assert!(parse(&v, &src).is_none());
}
