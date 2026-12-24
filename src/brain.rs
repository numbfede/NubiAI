//! The two brains behind one interface: Claude Code (the user's plan) and a fast model over HTTP.
use crate::config::{data_dir, Config};
use crate::strings::tr;
use base64::Engine;
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const PROMPT: &str = include_str!("prompt.txt");
const FAST_EXTRA: &str = r#"
Always add "name" (copied from the list) next to "id" when you click or type into something.
Example. Request: add 2 and 3. Screen: Calculator.
{"do":"type","text":"2+3="}
{"do":"look"}
Next screen shows "Display is 5":
{"do":"done","text":"2 + 3 = 5"}
Example. Request: write "milk" in Notepad. WINDOW is Discord, OTHER WINDOWS has Notepad (screen 2).
{"do":"focus","text":"Notepad"}
{"do":"look"}
Next WINDOW is Notepad:
{"do":"type","text":"milk"}
{"do":"look"}
Example. Request: skip this song.
{"do":"media","act":"next"}
{"do":"done","text":"Skipped"}
"#;

#[derive(Clone, Debug, PartialEq)]
pub enum BrainError {
    NoBrain,
    NoClaude,
    Login,
    Died(String),
    Failed(String),
    Key,
    Limit,
    /// the key is fine, but NVIDIA hasn't opened its models to this account
    Account,
    Down(String),
}

impl BrainError {
    pub fn text(&self) -> String {
        use BrainError::*;
        match self {
            NoBrain => tr("Mi serve un cervello: aggiungi la chiave NVIDIA gratuita, oppure installa Claude Code.", "I need a brain: add a free NVIDIA key, or install Claude Code.").into(),
            NoClaude => tr("Non trovo Claude Code. Installalo, apri un terminale, scrivi «claude» e accedi.", "I can't find Claude Code. Install it, open a terminal, run \"claude\" and sign in.").into(),
            Login => tr("Claude Code non ha fatto l'accesso: apri un terminale, scrivi «claude» e accedi.", "Claude Code isn't signed in: open a terminal, run \"claude\" and sign in.").into(),
            Died(e) => format!("{} {e}", tr("Claude Code si è chiuso.", "Claude Code quit.")),
            Failed(e) => format!("{} {e}", tr("Qualcosa è andato storto.", "Something went wrong.")),
            Key => tr("La chiave NVIDIA manca o non è valida: controllala nelle impostazioni.", "The NVIDIA key is missing or not valid: check it in settings.").into(),
            Account => tr("La chiave è giusta, ma NVIDIA non ha ancora abilitato i modelli per il tuo account.", "The key is right, but NVIDIA hasn't enabled its models for your account yet.").into(),
            Limit => tr("NVIDIA dice che ho fatto troppe richieste: riprova tra un minuto.", "NVIDIA says I've made too many requests: try again in a minute.").into(),
            Down(e) => format!("{} {e}", tr("NVIDIA non risponde.", "NVIDIA isn't answering.")),
        }
    }
}

pub type Stop = Arc<AtomicBool>;

pub trait Session: Send {
    fn fast(&self) -> bool;
    fn send(&mut self, text: &str, jpeg: Option<Vec<u8>>) -> Result<(), BrainError>;
    /// The next piece of text; `None` when the turn is over (or was stopped). An empty piece means "still waiting".
    fn next(&mut self, stop: &Stop) -> Result<Option<String>, BrainError>;
    fn alive(&mut self) -> bool {
        true
    }
    /// The turn is complete: don't wait for the rest. False when the rest has to be read anyway.
    fn cut(&mut self) -> bool {
        false
    }
}

// ------------------------------------------------------------------ Claude

pub fn find_claude() -> Option<PathBuf> {
    let names: &[&str] = if cfg!(windows) { &["claude.exe", "claude.cmd"] } else { &["claude"] };
    let mut dirs: Vec<PathBuf> = std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect()).unwrap_or_default();
    if let Some(h) = std::env::var_os("USERPROFILE") {
        dirs.push(PathBuf::from(h).join(".local").join("bin"));
    }
    if let Some(a) = std::env::var_os("APPDATA") {
        dirs.push(PathBuf::from(a).join("npm"));
    }
    dirs.iter().flat_map(|d| names.iter().map(move |n| d.join(n))).find(|p| p.is_file())
}

enum Msg {
    Text(String),
    End,
    Error(String),
    Status(u16, String),
    Exit,
}

pub struct Claude {
    child: Child,
    rx: Receiver<Msg>,
    err: Arc<Mutex<Vec<String>>>,
}

impl Claude {
    pub fn args(cfg: &Config, prompt: &str) -> Vec<String> {
        // Claude Code's own tools are all off: it can only propose steps, and NUBI checks each one.
        ["-p", "--input-format", "stream-json", "--output-format", "stream-json", "--verbose", "--include-partial-messages", "--tools", "",
            "--strict-mcp-config", "--setting-sources", "", "--disable-slash-commands", "--no-session-persistence", "--system-prompt-file", prompt,
            "--model", &cfg.model, "--effort", &cfg.effort].map(String::from).to_vec()
    }
    pub fn start(cfg: &Config, command: Option<&[String]>) -> Result<Claude, BrainError> {
        let (exe, before): (PathBuf, &[String]) = match command {
            Some(c) => (PathBuf::from(&c[0]), &c[1..]),
            None => (find_claude().ok_or(BrainError::NoClaude)?, &[]),
        };
        let dir = data_dir().join("work"); // an empty folder: no project files get picked up
        let _ = std::fs::create_dir_all(&dir);
        let prompt = data_dir().join("prompt.txt");
        std::fs::write(&prompt, PROMPT).map_err(|e| BrainError::Died(e.to_string()))?;
        let mut cmd = Command::new(exe);
        cmd.args(before).args(Self::args(cfg, &prompt.to_string_lossy())).current_dir(dir).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        if !cfg.use_api_key {
            // otherwise a stray key would be billed instead of the plan
            cmd.env_remove("ANTHROPIC_API_KEY").env_remove("ANTHROPIC_AUTH_TOKEN");
        }
        #[cfg(windows)]
        std::os::windows::process::CommandExt::creation_flags(&mut cmd, 0x0800_0000); // no console window
        let mut child = cmd.spawn().map_err(|e| BrainError::Died(e.to_string()))?;
        let (tx, rx) = channel();
        let out = child.stdout.take().unwrap();
        std::thread::spawn(move || {
            for line in BufReader::new(out).lines().map_while(Result::ok) {
                let Ok(v) = serde_json::from_str::<Value>(&line) else { continue };
                let msg = match v["type"].as_str() {
                    Some("stream_event") if v["event"]["delta"]["type"] == "text_delta" => Msg::Text(v["event"]["delta"]["text"].as_str().unwrap_or("").into()),
                    Some("result") if v["is_error"] == true => Msg::Error(v["result"].as_str().unwrap_or("").into()),
                    Some("result") => Msg::End,
                    _ => continue,
                };
                if tx.send(msg).is_err() {
                    return;
                }
            }
            let _ = tx.send(Msg::Exit);
        });
        let err = Arc::new(Mutex::new(vec![]));
        let (e2, stderr) = (err.clone(), child.stderr.take().unwrap());
        std::thread::spawn(move || {
            for line in BufReader::new(stderr).lines().map_while(Result::ok).filter(|l| !l.trim().is_empty()) {
                let mut v = e2.lock().unwrap();
                v.push(line);
                if v.len() > 4 {
                    v.remove(0);
                }
            }
        });
        Ok(Claude { child, rx, err })
    }
    fn died(&self) -> BrainError {
        BrainError::Died(self.err.lock().unwrap().join(" "))
    }
}

impl Session for Claude {
    fn fast(&self) -> bool {
        false
    }
    fn send(&mut self, text: &str, jpeg: Option<Vec<u8>>) -> Result<(), BrainError> {
        let mut content = vec![];
        if let Some(j) = jpeg {
            content.push(json!({"type": "image", "source": {"type": "base64", "media_type": "image/jpeg", "data": base64::engine::general_purpose::STANDARD.encode(j)}}));
        }
        content.push(json!({"type": "text", "text": text}));
        let line = json!({"type": "user", "message": {"role": "user", "content": content}}).to_string() + "\n";
        let pipe = self.child.stdin.as_mut().unwrap();
        if pipe.write_all(line.as_bytes()).and_then(|_| pipe.flush()).is_err() {
            return Err(self.died());
        }
        Ok(())
    }
    fn next(&mut self, stop: &Stop) -> Result<Option<String>, BrainError> {
        while !stop.load(Ordering::Relaxed) {
            match self.rx.recv_timeout(Duration::from_millis(40)) {
                Ok(Msg::Text(t)) => return Ok(Some(t)),
                Ok(Msg::End) => return Ok(None),
                Ok(Msg::Error(e)) => {
                    let low = e.to_lowercase();
                    let login = ["/login", "not logged in", "authenticat"].iter().any(|s| low.contains(s));
                    return Err(if login { BrainError::Login } else { BrainError::Failed(e) });
                }
                Err(RecvTimeoutError::Timeout) => {}
                _ => return Err(self.died()),
            }
        }
        Ok(None)
    }
    fn alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }
}

impl Drop for Claude {
    fn drop(&mut self) {
        #[cfg(windows)]
        {
            // claude.cmd would leave a child process behind
            let mut k = Command::new("taskkill");
            k.args(["/T", "/F", "/PID", &self.child.id().to_string()]).stdout(Stdio::null()).stderr(Stdio::null());
            std::os::windows::process::CommandExt::creation_flags(&mut k, 0x0800_0000);
            let _ = k.status();
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

// ------------------------------------------------------------------ the fast one

/// Drops `<think>...</think>`, even when a tag is split between two chunks.
#[derive(Default)]
pub struct ThinkFilter {
    buf: String,
    inside: bool,
}

impl ThinkFilter {
    pub fn feed(&mut self, chunk: &str) -> String {
        self.buf.push_str(chunk);
        let mut out = String::new();
        loop {
            let tag = if self.inside { "</think>" } else { "<think>" };
            if let Some(i) = self.buf.find(tag) {
                if !self.inside {
                    out.push_str(&self.buf[..i]);
                }
                self.buf.drain(..i + tag.len());
                self.inside = !self.inside;
                continue;
            }
            let keep = (1..tag.len()).rev().find(|n| self.buf.ends_with(&tag[..*n])).unwrap_or(0);
            let head: String = self.buf.drain(..self.buf.len() - keep).collect();
            if !self.inside {
                out.push_str(&head);
            }
            return out;
        }
    }
    pub fn flush(&mut self) -> String {
        let rest = std::mem::take(&mut self.buf);
        if self.inside { String::new() } else { rest }
    }
}

pub static FIRST_WORD: Mutex<Duration> = Mutex::new(Duration::from_secs(14));
/// Free models go silent without warning: after this long, another one gets the same question, and the first to answer wins.
const PATIENCE: Duration = Duration::from_millis(2500);
/// A model that stops in the middle of its answer.
const PAUSE: Duration = Duration::from_secs(5);

struct Racer {
    model: String,
    asked: Instant,
    off: Arc<AtomicBool>,
}

pub struct Fast {
    key: String,
    url: String,
    cfg: Config,
    messages: Vec<Value>,
    http: ureq::Agent,
    slow: Arc<Mutex<Vec<(String, Instant)>>>,
    /// not asked yet, best first
    models: Vec<String>,
    racers: Vec<Racer>,
    /// the one that is answering
    winner: Option<String>,
    /// shared between requests: who answered last
    best: Arc<Mutex<Option<(String, Instant)>>>,
    tx: Sender<(String, Msg)>,
    rx: Receiver<(String, Msg)>,
    open: bool,
    asked: Instant,
    latest: Instant,
    ticked: Instant,
    said: String,
    /// why each model said no
    refusals: Vec<BrainError>,
    think: ThinkFilter,
}

impl Fast {
    pub fn new(cfg: &Config, key: &str, http: ureq::Agent, slow: Arc<Mutex<Vec<(String, Instant)>>>, best: Arc<Mutex<Option<(String, Instant)>>>) -> Result<Fast, BrainError> {
        if key.is_empty() {
            return Err(BrainError::Key);
        }
        let base = cfg.fast_url.trim_end_matches('/');
        if !base.starts_with("https://") && !base.starts_with("http://127.0.0.1") && !base.starts_with("http://localhost") {
            return Err(BrainError::Down("the address must use https".into()));
        }
        let (tx, rx) = channel();
        let now = Instant::now();
        Ok(Fast {
            key: key.into(), url: format!("{base}/chat/completions"), cfg: cfg.clone(), messages: vec![json!({"role": "system", "content": format!("{PROMPT}{FAST_EXTRA}")})],
            http, slow, models: vec![], racers: vec![], winner: None, best, tx, rx, open: false, asked: now, latest: now, ticked: now, said: String::new(), refusals: vec![], think: ThinkFilter::default(),
        })
    }
    /// Asks the next model, without giving up on the ones already asked.
    fn post(&mut self) {
        let model = self.models.remove(0);
        let body = json!({"model": model, "messages": self.messages, "max_tokens": 700, "temperature": 0.1, "stream": true, "chat_template_kwargs": {"enable_thinking": false}});
        let (http, url, key, tx) = (self.http.clone(), self.url.clone(), self.key.clone(), self.tx.clone());
        let off = Arc::new(AtomicBool::new(false));
        let (m, o) = (model.clone(), off.clone());
        std::thread::spawn(move || read(http, &url, &key, body, |msg| { let _ = tx.send((m.clone(), msg)); }, &o));
        self.latest = Instant::now();
        self.racers.push(Racer { model, asked: Instant::now(), off });
    }
    /// This model is out; the others go on, and the next one gets a chance.
    fn out(&mut self, model: &str, why: BrainError) -> Result<(), BrainError> {
        crate::log(&format!("{model}: {why:?}"));
        self.racers.retain(|r| if r.model == model { r.off.store(true, Ordering::Relaxed); false } else { true });
        let rest = if why == BrainError::Limit { 20 } else { 180 };
        self.refusals.push(why);
        self.slow.lock().unwrap().push((model.into(), Instant::now() + Duration::from_secs(rest)));
        if self.winner.is_none() && !self.models.is_empty() {
            self.post();
            return Ok(());
        }
        if self.winner.is_none() && !self.racers.is_empty() {
            return Ok(());
        }
        self.close();
        // the most useful reason, not just the last one
        let all = std::mem::take(&mut self.refusals);
        let same = |e: &BrainError| all.iter().all(|x| x == e);
        Err(if same(&BrainError::Account) || same(&BrainError::Key) { all[0].clone() } else {
            all.iter().find(|e| matches!(e, BrainError::Down(_))).or(all.first()).cloned().unwrap_or(BrainError::Key)
        })
    }
    /// Hangs up on everybody.
    fn close(&mut self) {
        for r in self.racers.drain(..) {
            r.off.store(true, Ordering::Relaxed);
        }
        let (tx, rx) = channel(); // whatever they still say goes nowhere
        (self.tx, self.rx, self.open) = (tx, rx, false);
    }
    fn finish(&mut self) {
        let said = std::mem::take(&mut self.said);
        self.messages.push(json!({"role": "assistant", "content": if said.is_empty() { "(stopped)" } else { &said }}));
        self.close();
    }
}

/// Windows' own TLS, which trusts what the PC trusts: antivirus programs and offices that inspect HTTPS need it.
#[cfg(windows)]
pub fn system_tls() -> Option<ureq::Agent> {
    let tls = native_tls::TlsConnector::new().ok()?;
    Some(ureq::AgentBuilder::new().tls_connector(Arc::new(tls)).timeout_connect(Duration::from_secs(8)).timeout_read(Duration::from_secs(40)).build())
}
#[cfg(not(windows))]
pub fn system_tls() -> Option<ureq::Agent> {
    None
}

/// Tries a key right away: how long the first word took, or what is wrong.
pub fn try_key(cfg: &Config, key: &str) -> Result<Duration, BrainError> {
    let http = ureq::AgentBuilder::new().timeout_connect(Duration::from_secs(6)).timeout_read(Duration::from_secs(40)).build();
    let mut s = Fast::new(cfg, key, http, Default::default(), Default::default())?;
    let (stop, t) = (Stop::default(), Instant::now());
    s.send("No screen this time. Answer with done and the text \"ciao\".", None)?;
    let mut first = None;
    while let Some(p) = s.next(&stop)? {
        if !p.is_empty() {
            first.get_or_insert(t.elapsed());
        }
    }
    first.ok_or(BrainError::Down("empty answer".into()))
}

fn read(mut http: ureq::Agent, url: &str, key: &str, mut body: Value, tx: impl Fn(Msg), off: &AtomicBool) {
    let mut switched = false;
    for attempt in 0..3 {
        let r = http.post(url).set("Authorization", &format!("Bearer {key}")).set("Accept", "text/event-stream").send_json(&body);
        match r {
            Ok(r) => {
                for line in BufReader::new(r.into_reader()).lines() {
                    if off.load(Ordering::Relaxed) {
                        return; // somebody else was faster, or the user stopped: this closes the connection
                    }
                    let Ok(line) = line else { return tx(Msg::Exit) };
                    let Some(data) = line.trim().strip_prefix("data:") else { continue };
                    if data.trim() == "[DONE]" {
                        break;
                    }
                    let Ok(v) = serde_json::from_str::<Value>(data) else { continue };
                    if let Some(t) = v["choices"][0]["delta"]["content"].as_str().filter(|t| !t.is_empty()) {
                        tx(Msg::Text(t.into()));
                    }
                }
                return tx(Msg::End);
            }
            // not every model knows the no-thinking switch
            Err(ureq::Error::Status(400 | 422, _)) if attempt < 2 && body.get("chat_template_kwargs").is_some() => {
                body.as_object_mut().unwrap().remove("chat_template_kwargs");
            }
            Err(ureq::Error::Status(code, r)) => {
                let mut s = String::new();
                let _ = r.into_reader().take(300).read_to_string(&mut s);
                return tx(Msg::Status(code, s.replace(key, "***")));
            }
            Err(e) if !switched && system_tls().is_some() => {
                crate::log(&format!("trying Windows' own TLS after: {}", e.to_string().replace(key, "***")));
                (http, switched) = (system_tls().unwrap(), true);
            }
            Err(e) => {
                return tx(Msg::Error(e.to_string().replace(key, "***")));
            }
        }
    }
}

impl Session for Fast {
    fn fast(&self) -> bool {
        true
    }
    fn send(&mut self, text: &str, jpeg: Option<Vec<u8>>) -> Result<(), BrainError> {
        for m in self.messages.iter_mut().skip(1).filter(|m| m["role"] == "user") {
            // old screens only confuse a small model
            let old = m["content"][0]["text"].as_str().or(m["content"].as_str()).unwrap_or("");
            let cut = old.find("SCREEN NOW:").map_or(old.to_string(), |i| format!("{}(old screen removed)", &old[..i]));
            m["content"] = cut.into();
        }
        let picture = jpeg.is_some();
        let content = match jpeg {
            Some(j) => json!([{"type": "text", "text": text}, {"type": "image_url", "image_url": {"url": format!("data:image/jpeg;base64,{}", base64::engine::general_purpose::STANDARD.encode(j))}}]),
            None => text.into(),
        };
        self.messages.push(json!({"role": "user", "content": content}));
        let c = &self.cfg;
        let mut all = vec![c.fast_model.clone(), if picture { c.fast_vision.clone() } else { c.fast_backup.clone() }];
        if c.fast_url.contains("nvidia.com") {
            // accounts differ in what they may use, and free models come and go
            all.extend(["nvidia/nemotron-3.5-super-vl-120b-a12b", "nvidia/nemotron-3-nano-omni-30b-a3b-reasoning"].map(String::from));
            let mut seen = vec![];
            all.retain(|m| { let new = !seen.contains(m); seen.push(m.clone()); new });
        }
        self.refusals.clear();
        let slow = self.slow.lock().unwrap().iter().filter(|s| s.1 > Instant::now()).map(|s| s.0.clone()).collect::<Vec<_>>();
        let awake: Vec<_> = all.iter().filter(|m| !m.is_empty() && !slow.contains(m)).cloned().collect();
        self.models = if awake.is_empty() { all } else { awake };
        // whoever answered a moment ago is the best bet
        if let Some((m, _)) = self.best.lock().unwrap().as_ref().filter(|b| b.1.elapsed() < Duration::from_secs(600)) {
            if let Some(i) = self.models.iter().position(|x| x == m) {
                self.models[..=i].rotate_right(1);
            }
        }
        self.said.clear();
        (self.open, self.winner, self.think) = (true, None, ThinkFilter::default());
        let now = Instant::now();
        (self.asked, self.latest, self.ticked) = (now, now, now);
        self.post();
        Ok(())
    }
    fn next(&mut self, stop: &Stop) -> Result<Option<String>, BrainError> {
        while !stop.load(Ordering::Relaxed) {
            if !self.open {
                return Ok(None);
            }
            let Ok((m, msg)) = self.rx.recv_timeout(Duration::from_millis(30)) else {
                let limit = *FIRST_WORD.lock().unwrap();
                if self.winner.is_some() {
                    if self.latest.elapsed() > PAUSE {
                        crate::log("the answer stopped halfway: using what is there");
                        let rest = self.think.flush();
                        self.said.push_str(&rest);
                        self.finish();
                        return Ok(Some(rest).filter(|r| !r.is_empty()));
                    }
                } else if let Some(r) = self.racers.iter().find(|r| r.asked.elapsed() > limit).map(|r| r.model.clone()) {
                    self.out(&r, BrainError::Down(format!("silent for {} s", limit.as_secs())))?;
                } else if !self.models.is_empty() && self.racers.len() < 3 && self.latest.elapsed() > PATIENCE {
                    self.post();
                } else if self.ticked.elapsed() > Duration::from_secs(1) {
                    self.ticked = Instant::now();
                    return Ok(Some(String::new()));
                }
                continue;
            };
            if self.winner.as_ref().is_some_and(|w| *w != m) || !self.racers.iter().any(|r| r.model == m) {
                continue; // too late
            }
            match msg {
                Msg::Text(t) => {
                    self.latest = Instant::now();
                    if self.winner.is_none() {
                        crate::log(&format!("{m}: first word after {:.1} s", self.asked.elapsed().as_secs_f32()));
                        self.racers.retain(|r| if r.model == m { true } else { r.off.store(true, Ordering::Relaxed); false });
                        *self.best.lock().unwrap() = Some((m.clone(), Instant::now()));
                        self.winner = Some(m);
                    }
                    let t = self.think.feed(&t);
                    if !t.is_empty() {
                        self.said.push_str(&t);
                        return Ok(Some(t));
                    }
                }
                Msg::End => {
                    let rest = self.think.flush();
                    self.said.push_str(&rest);
                    self.finish();
                    return Ok(Some(rest).filter(|r| !r.is_empty()));
                }
                Msg::Status(401, _) => return Err(BrainError::Key),
                // 403 can be the key, or only this model still waiting to be activated
                Msg::Status(403, _) => self.out(&m, BrainError::Key)?,
                Msg::Status(404, s) if s.to_lowercase().contains("account") => self.out(&m, BrainError::Account)?,
                Msg::Status(429, _) if self.racers.len() < 2 => return Err(BrainError::Limit),
                Msg::Status(429, _) => self.out(&m, BrainError::Limit)?,
                Msg::Status(c, s) => self.out(&m, BrainError::Down(format!("HTTP {c} {s}")))?,
                Msg::Error(e) => self.out(&m, BrainError::Down(e))?,
                _ => self.out(&m, BrainError::Down("the connection closed".into()))?,
            }
        }
        self.finish();
        Ok(None)
    }
    fn cut(&mut self) -> bool {
        if self.open {
            self.finish();
        }
        true
    }
}

impl Drop for Fast {
    fn drop(&mut self) {
        self.close();
    }
}

// ------------------------------------------------------------------ choosing

/// Picks the brain, and keeps a Claude ready so nobody waits for it to start.
pub struct Brains {
    pub cfg: Arc<Mutex<Config>>,
    pub key: Arc<Mutex<String>>,
    command: Option<Vec<String>>,
    ready: Option<(Claude, String)>,
    http: ureq::Agent,
    slow: Arc<Mutex<Vec<(String, Instant)>>>,
    best: Arc<Mutex<Option<(String, Instant)>>>,
}

impl Brains {
    pub fn new(cfg: Arc<Mutex<Config>>, key: Arc<Mutex<String>>, command: Option<Vec<String>>) -> Self {
        // one agent for everything: connections, and their TLS handshakes, get reused
        let http = ureq::AgentBuilder::new().timeout_connect(Duration::from_secs(6)).timeout_read(Duration::from_secs(40)).build();
        Brains { cfg, key, command, ready: None, http, slow: Arc::default(), best: Arc::default() }
    }
    fn now(&self) -> Config {
        self.cfg.lock().unwrap().clone()
    }
    fn has_claude(&self) -> bool {
        self.now().brain != "fast" && (self.command.is_some() || find_claude().is_some())
    }
    pub fn can_escalate(&self, fast: bool) -> bool {
        fast && self.now().brain == "auto" && self.has_claude()
    }
    pub fn warm(&mut self) {
        if !self.has_claude() {
            self.ready = None;
            return;
        }
        let c = self.now();
        let stale = match &mut self.ready { Some((s, m)) => *m != c.model || !s.alive(), None => true };
        if stale {
            self.ready = Claude::start(&c, self.command.as_deref()).ok().map(|s| (s, c.model));
        }
    }
    pub fn take(&mut self, claude: bool) -> Result<Box<dyn Session>, BrainError> {
        let c = self.now();
        let key = self.key.lock().unwrap().clone();
        if !claude {
            if c.brain != "claude" && !key.is_empty() {
                return Ok(Box::new(Fast::new(&c, &key, self.http.clone(), self.slow.clone(), self.best.clone())?));
            }
            if c.brain == "fast" {
                return Err(BrainError::Key);
            }
            if !self.has_claude() {
                return Err(if c.brain == "claude" { BrainError::NoClaude } else { BrainError::NoBrain });
            }
        }
        if let Some((mut s, m)) = self.ready.take() {
            if m == c.model && s.alive() {
                return Ok(Box::new(s));
            }
        }
        Ok(Box::new(Claude::start(&c, self.command.as_deref())?))
    }
}
