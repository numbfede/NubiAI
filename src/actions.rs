//! The tiny language the model uses to drive the PC: one JSON object per line.
use serde_json::Value;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Do {
    Click,
    Type,
    Key,
    Scroll,
    Open,
    Focus,
    /// next, previous, play, pause, toggle or restart (in `keys`), for the player in `text`
    Media,
    Wait,
    Point,
    Say,
    Ask,
    Look,
    Done,
}

#[derive(Clone, Debug)]
pub struct Action {
    pub kind: Do,
    pub id: Option<i64>,
    pub name: String,
    pub at: Option<(i32, i32)>,
    pub text: String,
    pub keys: String,
    pub right: bool,
    pub double: bool,
    pub replace: bool,
    pub up: bool,
    pub amount: u32,
    pub ms: u64,
    pub image: bool,
    pub risky: bool,
}

impl Action {
    pub fn new(kind: Do) -> Self {
        Action { kind, id: None, name: String::new(), at: None, text: String::new(), keys: String::new(), right: false, double: false, replace: false, up: false, amount: 3, ms: 500, image: false, risky: false }
    }
    pub fn open(what: &str) -> Self {
        Action { text: what.into(), ..Action::new(Do::Open) }
    }
    pub fn key(keys: &str, times: u32) -> Self {
        Action { keys: keys.into(), amount: times, ..Action::new(Do::Key) }
    }
    pub fn media(act: &str, app: &str, times: u32) -> Self {
        Action { keys: act.into(), text: app.into(), amount: times, ..Action::new(Do::Media) }
    }
    /// Finds something on Spotify and plays it.
    pub fn song(what: &str) -> Self {
        Action { name: what.into(), ..Action::media("song", "Spotify", 1) }
    }
    pub fn changes(&self) -> bool {
        matches!(self.kind, Do::Click | Do::Type | Do::Key | Do::Open | Do::Media)
    }
}

/// `Ok(None)` for lines that aren't actions, `Err` for broken ones.
pub fn parse(line: &str) -> Result<Option<Action>, String> {
    let line = line.trim().trim_end_matches(',');
    if !line.starts_with('{') {
        return Ok(None);
    }
    let v: Value = serde_json::from_str(line).map_err(|e| format!("invalid JSON: {e}"))?;
    let name = v["do"].as_str().unwrap_or("");
    let kind = match name {
        "click" => Do::Click, "type" => Do::Type, "key" => Do::Key, "scroll" => Do::Scroll, "open" => Do::Open, "focus" => Do::Focus, "media" => Do::Media,
        "wait" => Do::Wait, "point" => Do::Point, "say" => Do::Say, "ask" => Do::Ask, "look" => Do::Look, "done" => Do::Done,
        _ => return Err(format!("unknown action {name:?}")),
    };
    let int = |k: &str| match &v[k] {
        Value::Null => Ok(None),
        Value::Number(n) => Ok(n.as_f64().map(|f| f as i64)),
        _ => Err(format!("{k} must be a number")),
    };
    let s = |k: &str| match &v[k] { Value::String(s) => s.clone(), Value::Number(n) => n.to_string(), _ => String::new() };
    let mut a = Action::new(kind);
    a.id = int("id")?;
    a.name = s("name");
    a.at = int("x")?.zip(int("y")?).map(|(x, y)| (x as i32, y as i32));
    a.text = s("text");
    a.keys = s("keys").to_lowercase().replace(' ', "");
    a.right = v["button"] == "right";
    a.double = v["double"] == true;
    a.replace = v["replace"] == true;
    a.image = v["image"] == true;
    a.risky = v["risky"] == true;
    a.up = v["dir"] == "up";
    a.amount = int("amount")?.unwrap_or(3).clamp(1, 30) as u32;
    a.ms = int("ms")?.unwrap_or(500).clamp(0, 10_000) as u64;
    // the player's keys, whatever way they are asked for
    let media = match (kind, a.keys.as_str()) { (Do::Key, "nexttrack") => "next", (Do::Key, "prevtrack") => "previous", (Do::Key, "playpause") => "toggle", _ => "" };
    if !media.is_empty() {
        return Ok(Some(Action::media(media, "", 1)));
    }
    if kind == Do::Media {
        let act = match s("act").to_lowercase().as_str() { "song" | "search" => {
                let q = [s("song"), s("query"), s("text")].into_iter().find(|q| !q.is_empty()).ok_or("song needs \"song\": what to play")?;
                return Ok(Some(Action::song(&q)));
            }
            "next" | "skip" => "next", "previous" | "prev" | "back" => "previous", "play" | "resume" => "play", "pause" | "stop" => "pause",
            "toggle" | "playpause" => "toggle", "restart" => "restart", x => return Err(format!("unknown act {x:?} for media")) };
        let app = if a.text.is_empty() { s("app") } else { a.text };
        return Ok(Some(Action::media(act, &app, int("times")?.unwrap_or(1).clamp(1, 20) as u32)));
    }
    let target = a.id.is_some() || !a.name.is_empty() || a.at.is_some();
    match kind {
        Do::Click | Do::Point if !target => Err(format!("{name} needs an id, a name, or x and y")),
        Do::Key if a.keys.is_empty() => Err("key needs keys".into()),
        Do::Open | Do::Focus | Do::Type | Do::Ask if a.text.is_empty() => Err(format!("{name} needs text")),
        _ => Ok(Some(a)),
    }
}

/// Streamed text to whole lines, so steps run while the model is still writing.
#[derive(Default)]
pub struct Lines(String);

impl Lines {
    pub fn feed(&mut self, chunk: &str) -> Vec<String> {
        self.0.push_str(chunk);
        let mut out = vec![];
        while let Some(i) = self.0.find('\n') {
            let rest = self.0.split_off(i + 1);
            let line = std::mem::replace(&mut self.0, rest);
            if !line.trim().is_empty() {
                out.push(line.trim_end().to_string());
            }
        }
        // the last line often comes without its end: once it is a whole object, don't wait for more
        let rest = self.0.trim();
        if rest.starts_with('{') && rest.ends_with('}') && serde_json::from_str::<Value>(rest).is_ok() {
            out.push(rest.to_string());
            self.0.clear();
        }
        out
    }
    pub fn flush(&mut self) -> Option<String> {
        Some(std::mem::take(&mut self.0)).filter(|s| !s.trim().is_empty())
    }
}

pub fn shorten(s: &str, n: usize) -> String {
    let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if s.chars().count() <= n { s } else { s.chars().take(n - 1).collect::<String>() + "…" }
}
