//! Instant commands that never need a model.
use crate::actions::{Action, Do};
use regex::Regex;
use std::sync::LazyLock;

fn re(s: &str) -> Regex {
    Regex::new(s).unwrap()
}
static HELLO: LazyLock<Regex> = LazyLock::new(|| re(r"^(?:ehi |hey |ok )?nubi,? "));
static PLEASE: LazyLock<Regex> = LazyLock::new(|| re(r",? (?:per favore|please|grazie)$"));
static SEARCH: LazyLock<Regex> = LazyLock::new(|| re(r"^(?:cerca|search(?: for)?) (.+) (?:su|on) (youtube|google|github|wikipedia)$"));
static MORE: LazyLock<Regex> = LazyLock::new(|| re(r" (?:e poi|e|and|then) (?:apri|clicca|metti|scrivi|open|click|play|write)\b"));
static OPEN: LazyLock<Regex> = LazyLock::new(|| re(r"^(?:apri|avvia|lancia|vai su|open|launch|go to) (?:il |la |lo |l'|the )?(.+)$"));
static LONG: LazyLock<Regex> = LazyLock::new(|| re(r",| (?:e|ed|poi|and|then|su|in|on|con|with|del|della|di) "));
static SITE: LazyLock<Regex> = LazyLock::new(|| re(r"^(?:https?://)?[\w-]+(?:\.[\w-]+)+(?:/\S*)?$"));
static FIRST: LazyLock<Regex> = LazyLock::new(|| re(r"^(?:apri|avvia|lancia|open|launch|start) (?:il |la |lo |i |gli |le |l'|the )?([^,]{2,40}?)(?:, | (?:e|ed|poi|and|then) )"));
static FIXED: LazyLock<Vec<(Regex, Action)>> = LazyLock::new(|| {
    let scroll = |up| Action { up, amount: 6, ..Action::new(Do::Scroll) };
    vec![
        (re(r"^(?:(?:scorri|vai) (?:giù|in basso)|scroll down)$"), scroll(false)),
        (re(r"^(?:(?:scorri|vai) (?:su|in alto)|scroll up)$"), scroll(true)),
        (re(r"^(?:(?:alza|aumenta) (?:il )?volume|volume up)$"), Action::key("volumeup", 5)),
        (re(r"^(?:(?:abbassa|diminuisci) (?:il )?volume|volume down)$"), Action::key("volumedown", 5)),
        (re(r"^(?:(?:togli|disattiva|riattiva) (?:l')?audio|muto|(?:un)?mute)$"), Action::key("volumemute", 1)),
        (re(r"^(?:mostra (?:il )?desktop|show (?:the )?desktop)$"), Action::key("win+d", 1)),
    ]
});

// Music and video. S is the thing, T what comes before the app's name.
const S: &str = r"(?:(?:la |il |lo |alla |al |a |questa |questo |sta |the |this )?(?:canzone|canzoni|traccia|tracce|brano|brani|pezzo|pezzi|musica|video|song|songs|track|tracks|music))";
static PLAYER: LazyLock<Regex> = LazyLock::new(|| re(concat!(r"^(.*?),? (?:da |su |di |in |con |on |from |in |using )?(?:l'app |il |the )?",
    r"(spotify|youtube music|youtube|vlc|itunes|apple music|amazon music|tidal|deezer|soundcloud|media player|twitch|netflix|chrome|edge|firefox|opera|brave|browser)$")));
static ASIDE: LazyLock<Regex> = LazyLock::new(|| re(r"^(?:(?:puoi|potresti|riesci a|devi|mi|dai|ora|adesso|allora|can you|could you|now|please|per favore),? )+"));
static MEDIA: LazyLock<Vec<(Regex, &'static str)>> = LazyLock::new(|| {
    let m = |s: &str| re(&format!("^(?:{})$", s.replace('§', S)));
    vec![
        (m(r"(?:manda|mandami|mandare|vai|andare|vada|porta) avanti(?: di (?P<n>\w+))?(?P<s> §)?|(?:salta|saltare|skippa|skippare|skip|cambia|cambiare)(?: (?P<n2>\w+))??(?P<s2> §)?"), "next"),
        (m(r"(?:(?:vai|passa|metti|mettimi|andare|passare|mettere|go to|play) )?(?:(?:al|alla|la|il|the) )?(?:prossim[ao]|successiv[ao]|next)(?P<s> §)?|(?:(?:vai|passa|metti) )?(?P<s2>§) (?:successiv[ao]|dopo)"), "next"),
        (m(r"(?:manda|mandare|torna|tornare|vai|andare) indietro(?: di (?P<n>\w+))?(?P<s> §)?|(?:(?:vai|torna|rimetti|metti|tornare|rimettere|go back to|play) )?(?:(?:al|alla|la|il|the) )?(?:precedente|previous)(?P<s2> §)?|(?:(?:vai|torna|rimetti|metti) )?(?P<s3>§) (?:precedente|(?:di )?prima)"), "previous"),
        (m(r"(?:metti in pausa|mettere in pausa|ferma|fermare|stoppa|stoppare|interrompi|pausa|pause|stop)(?P<s> §)?|metti (?P<s2>§) in pausa"), "pause"),
        (m(r"(?:riprendi|riprendere|fai ripartire|fai partire|riavvia|continua|resume|play|unpause)(?P<s> §)?"), "play"),
        (m(r"(?:ricomincia|fai ricominciare|rimetti da capo|restart)(?P<s> §)?|(?:rimetti|fai ripartire|metti) (?P<s2>§) (?:da capo|dall'inizio)"), "restart"),
    ]
});

fn number(s: &str) -> Option<u32> {
    let words = ["", "un", "due", "tre", "quattro", "cinque", "sei", "sette", "otto", "nove", "dieci"];
    let english = ["", "one", "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten"];
    s.parse().ok().or_else(|| words.iter().chain(&english).position(|w| !w.is_empty() && (*w == s || (s == "una" && *w == "un"))).map(|i| (i % 11) as u32))
}

/// How many times the user wants something done. Once, unless they say otherwise.
pub fn times(text: &str) -> u32 {
    static MANY: LazyLock<Regex> = LazyLock::new(|| re(r"\b(?:ogni|tutt[ieo]|finch[eéè]|fino a|sempre|continua a|every|each|all|until|keep)\b"));
    static COUNT: LazyLock<Regex> = LazyLock::new(|| re(r"\b(\w+) (?:volt[ae]|canzoni|tracce|brani|pezzi|video|times|songs|tracks|clic|click|clicks|pagin[ae]|pages)\b"));
    static TWICE: LazyLock<Regex> = LazyLock::new(|| re(r"\btwice\b"));
    let s = clean(text);
    if MANY.is_match(&s) {
        return 30;
    }
    COUNT.captures_iter(&s).filter_map(|c| number(&c[1])).max().unwrap_or(if TWICE.is_match(&s) { 2 } else { 1 }).clamp(1, 30)
}

/// "manda avanti la canzone da spotify" and the many other ways to say it.
fn media(s: &str) -> Option<Action> {
    let s = ASIDE.replace(s, "").into_owned();
    let (what, app) = PLAYER.captures(&s).map_or((s.clone(), String::new()), |c| (c[1].to_string(), c[2].to_string()));
    for (r, act) in MEDIA.iter() {
        let Some(c) = r.captures(&what) else { continue };
        let thing = ["s", "s2", "s3"].iter().any(|n| c.name(n).is_some());
        // "vai avanti" alone may be about anything; "pausa" and "play" can't
        if !thing && app.is_empty() && !["pausa", "metti in pausa", "pause", "play", "resume"].contains(&what.as_str()) {
            return None;
        }
        let n = match c.name("n").or(c.name("n2")) { Some(n) => number(n.as_str())?, None => 1 };
        return Some(Action::media(act, &app, n.clamp(1, 20)));
    }
    None
}

fn clean(text: &str) -> String {
    let s = text.to_lowercase().split_whitespace().collect::<Vec<_>>().join(" ");
    let s = s.trim_matches([' ', '.', '!', '?']).to_string();
    HELLO.replace(&s, "").into_owned()
}

fn encode(s: &str) -> String {
    s.bytes().map(|b| match b {
        b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'_' | b'.' => (b as char).to_string(),
        b' ' => "+".into(),
        _ => format!("%{b:02X}"),
    }).collect()
}

/// The app in "open Spotify and play something": it can start before anyone thinks.
pub fn open_first(text: &str) -> Option<String> {
    let s = clean(text);
    let app = FIRST.captures(&s)?[1].to_string();
    (app.split(' ').count() <= 3).then_some(app)
}

pub fn route(text: &str) -> Option<Action> {
    let s = PLEASE.replace(&clean(text), "").into_owned();
    if let Some((_, a)) = FIXED.iter().find(|(r, _)| r.is_match(&s)) {
        return Some(a.clone());
    }
    if let Some(a) = media(&s) {
        return Some(a);
    }
    if let Some(m) = SEARCH.captures(&s) {
        if !MORE.is_match(&m[1]) {
            let base = match &m[2] {
                "youtube" => "https://www.youtube.com/results?search_query=",
                "google" => "https://www.google.com/search?q=",
                "github" => "https://github.com/search?q=",
                _ => "https://it.wikipedia.org/w/index.php?search=",
            };
            return Some(Action::open(&format!("{base}{}", encode(&m[1]))));
        }
    }
    let m = OPEN.captures(&s)?;
    let what = &m[1];
    if what.split(' ').count() > 4 || LONG.is_match(what) {
        return None;
    }
    let site = SITE.is_match(what) && !what.starts_with("http");
    Some(Action::open(&if site { format!("https://{what}") } else { what.to_string() }))
}
