//! Finding the installed app somebody means.
use regex::Regex;

const ALIASES: [(&str, &str); 10] = [("blocco note", "notepad"), ("calcolatrice", "calculator"), ("impostazioni", "settings"), ("esplora file", "file explorer"),
    ("notepad", "blocco note"), ("calculator", "calcolatrice"), ("settings", "impostazioni"), ("file explorer", "esplora file"),
    ("vscode", "visual studio code"), ("vs code", "visual studio code")];
const SITES: [(&str, &str); 10] = [("youtube", "https://www.youtube.com"), ("gmail", "https://mail.google.com"), ("github", "https://github.com"),
    ("google", "https://www.google.com"), ("reddit", "https://www.reddit.com"), ("twitch", "https://www.twitch.tv"), ("instagram", "https://www.instagram.com"),
    ("netflix", "https://www.netflix.com"), ("wikipedia", "https://www.wikipedia.org"), ("vercel", "https://vercel.com")];

pub fn site(what: &str) -> Option<&'static str> {
    SITES.iter().find(|s| s.0 == what.to_lowercase()).map(|s| s.1)
}

fn distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.chars().enumerate() {
        let mut diag = std::mem::replace(&mut row[0], i + 1);
        for (j, cb) in b.iter().enumerate() {
            let sub = diag + (ca != *cb) as usize;
            diag = row[j + 1];
            row[j + 1] = sub.min(diag + 1).min(row[j] + 1);
        }
    }
    row[b.len()]
}

pub fn find(what: &str, names: &[String]) -> Option<usize> {
    let what = what.trim().to_lowercase();
    if what.is_empty() {
        return None;
    }
    let low: Vec<String> = names.iter().map(|n| n.to_lowercase()).collect();
    let alias = ALIASES.iter().find(|a| a.0 == what).map(|a| a.1.to_string());
    for q in [Some(what.clone()), alias].into_iter().flatten() {
        let word = Regex::new(&format!(r"\b{}\b", regex::escape(&q))).ok()?;
        let shortest = |ok: &dyn Fn(&String) -> bool| (0..low.len()).filter(|i| ok(&low[*i])).min_by_key(|i| low[*i].len());
        if let Some(i) = low.iter().position(|n| *n == q).or_else(|| shortest(&|n| n.starts_with(&q))).or_else(|| shortest(&|n| word.is_match(n))) {
            return Some(i);
        }
    }
    let len = what.chars().count();
    (0..low.len()).map(|i| (distance(&what, &low[i]), i)).min().filter(|(d, _)| len > 3 && *d <= len / 5 + 1).map(|(_, i)| i)
}

/// An open window, as people think of it.
#[derive(Clone, Debug, Default)]
pub struct Win {
    pub hwnd: isize,
    pub app: String,
    pub proc: String,
    pub title: String,
    /// 0 when there is only one screen
    pub monitor: usize,
    pub minimized: bool,
}

pub const BROWSERS: [&str; 8] = ["chrome.exe", "msedge.exe", "firefox.exe", "opera.exe", "brave.exe", "vivaldi.exe", "arc.exe", "zen.exe"];
// names that are also ordinary words
const COMMON: [&str; 12] = ["code", "app", "host", "java", "javaw", "explorer", "python", "update", "applicationframehost", "electron", "windows", "microsoft"];

impl Win {
    /// "Spotify "Queen - Innuendo" (screen 2)": while it plays, Spotify's title doesn't say Spotify.
    pub fn line(&self) -> String {
        let mut v = vec![];
        if self.monitor > 0 {
            v.push(format!("screen {}", self.monitor));
        }
        if self.minimized {
            v.push("minimized".into());
        }
        let app = if self.app.is_empty() { &self.proc } else { &self.app };
        let title = if self.title == *app { String::new() } else { format!(" {:?}", crate::actions::shorten(&self.title, 50)) };
        format!("{app}{title}{}", if v.is_empty() { String::new() } else { format!(" ({})", v.join(", ")) })
    }
    fn names(&self) -> Vec<String> {
        let app = self.app.to_lowercase();
        let stem = self.proc.to_lowercase().trim_end_matches(".exe").to_string();
        let mut v = vec![app.clone()];
        v.extend(["microsoft ", "google ", "mozilla ", "adobe ", "windows "].iter().filter_map(|p| app.strip_prefix(p)).map(String::from));
        if stem != "applicationframehost" {
            v.push(stem);
        }
        let more: Vec<String> = ALIASES.iter().filter(|a| v.iter().any(|n| n == a.0)).map(|a| a.1.into()).chain(ALIASES.iter().filter(|a| v.iter().any(|n| n == a.1)).map(|a| a.0.into())).collect();
        v.extend(more);
        v.retain(|n| !n.is_empty());
        v
    }
}

fn has_word(text: &str, word: &str) -> Option<usize> {
    Regex::new(&format!(r"(?:^|[^\p{{L}}\d]){}(?:$|[^\p{{L}}\d])", regex::escape(word))).ok()?.find(text).map(|m| m.start())
}

/// The window somebody means. The app counts more than the title: a web page about Spotify isn't Spotify.
pub fn window(want: &str, all: &[Win], titles: bool) -> Option<usize> {
    let want = want.trim().to_lowercase();
    let want = want.split_once([':', '"']).map_or(want.as_str(), |(app, _)| if all.iter().any(|w| w.names().contains(&app.trim().to_string())) { app.trim() } else { &want }).to_string();
    if want.is_empty() {
        return None;
    }
    let score = |w: &Win| {
        let (names, title) = (w.names(), w.title.to_lowercase());
        if names.contains(&want) { return Some(0) }
        if names.iter().any(|n| has_word(n, &want).is_some()) { return Some(1) }
        if !titles { return None }
        if title == want || title.rsplit([' ', '-', '–', '—', '|']).next() == Some(want.as_str()) { return Some(2) }
        if has_word(&title, &want).is_some() { return Some(3) }
        title.contains(&want).then_some(4)
    };
    all.iter().enumerate().filter_map(|(i, w)| score(w).map(|s| (s, i))).min().map(|(_, i)| i)
}

/// The open window a request names ("... on Spotify"), whatever screen it is on.
pub fn named(request: &str, all: &[Win]) -> Option<usize> {
    let text = request.to_lowercase();
    let app = all.iter().enumerate().filter_map(|(i, w)| {
        w.names().iter().filter(|n| n.chars().count() >= 3 && !COMMON.contains(&n.as_str())).filter_map(|n| has_word(&text, n)).min().map(|at| (at, i))
    }).min();
    // a web app: the browser that shows it
    let site = || SITES.iter().filter_map(|s| has_word(&text, s.0).map(|at| (at, s.0))).min().and_then(|(at, s)| {
        all.iter().position(|w| BROWSERS.contains(&w.proc.to_lowercase().as_str()) && has_word(&w.title.to_lowercase(), s).is_some()).map(|i| (at, i))
    });
    app.or_else(site).map(|(_, i)| i)
}

/// An installed app the request names after "su", "in", "con", "on"...
pub fn mentioned(request: &str, installed: &[String]) -> Option<usize> {
    let text = request.to_lowercase();
    (0..installed.len()).filter(|i| {
        let n = installed[*i].to_lowercase();
        n.chars().count() >= 4 && !COMMON.contains(&n.as_str())
            && Regex::new(&format!(r"(?:^|\s)(?:su|sul|in|da|dal|con|on|from|with|using|usa|use|apri|open) (?:il |la |lo |l'|the )?{}(?:$|[^\p{{L}}\d])", regex::escape(&n))).is_ok_and(|r| r.is_match(&text))
    }).max_by_key(|i| installed[*i].len())
}

/// Whether a song is the one asked for, give or take what a microphone makes of it ("das supreme", "thasup").
pub fn sounds_like(want: &str, title: &str, artist: &str) -> bool {
    let words = |s: &str| s.to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|w| w.chars().count() > 2 || (!w.is_empty() && w.chars().all(|c| c.is_ascii_digit()))).filter(|w| !["the", "una", "del", "dei", "feat", "con"].contains(w)).map(String::from).collect::<Vec<_>>();
    let have = words(&format!("{title} {artist}"));
    let want = words(want);
    let near = |a: &String| have.iter().any(|b| a == b || (a.chars().count() > 3 && (distance(a, b) <= a.chars().count() / 4 || b.contains(a.as_str()) || (b.chars().count() > 3 && a.contains(b.as_str())))));
    let plain_title = words(title.split(['(', '[', '-']).next().unwrap_or(title));
    let whole_title = !plain_title.is_empty() && plain_title.iter().all(|t| want.iter().any(|w| w == t || (t.chars().count() > 3 && distance(w, t) <= t.chars().count() / 4)));
    !want.is_empty() && (whole_title || want.iter().filter(|w| near(w)).count() * 2 >= want.len())
}

/// Which player somebody means, from the ids Windows gives them ("Spotify.exe", "SpotifyAB.SpotifyMusic_zpd...!Spotify", "MSEdge").
pub fn player(want: &str, ids: &[String]) -> Option<usize> {
    let want = want.trim().to_lowercase();
    let low: Vec<String> = ids.iter().map(|i| i.to_lowercase()).collect();
    let browser = |i: &String| ["chrome", "msedge", "firefox", "308046b0af4a39cb", "opera", "brave", "vivaldi", "arc", "zen"].iter().any(|b| i.contains(b));
    let short = want.replace("microsoft ", "").replace("google ", "").replace(' ', "");
    if short.is_empty() {
        return None;
    }
    low.iter().position(|i| i.contains(&short) || (short == "firefox" && i.contains("308046b0af4a39cb")))
        .or_else(|| if site(&want).is_some() || ["browser", "soundcloud", "youtube music"].contains(&want.as_str()) { low.iter().position(browser) } else { None })
}
/// "Spotify" out of any of those ids.
pub fn player_name(id: &str) -> String {
    if id.contains("308046B0AF4A39CB") {
        return "Firefox".into();
    }
    let s = id.rsplit(['!', '\\']).next().unwrap_or(id);
    let s = if s == "App" { id.split(['_', '!']).next().unwrap_or(id).rsplit('.').next().unwrap_or(id) } else { s };
    s.trim_end_matches(".exe").trim_end_matches(".EXE").to_string()
}
