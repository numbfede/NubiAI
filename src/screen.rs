//! What NUBI knows about the screen, independent of Windows.
use crate::actions::shorten;
use regex::Regex;
use std::collections::HashSet;
use std::sync::LazyLock;

const INTERACTIVE: [&str; 15] = ["Button", "CheckBox", "ComboBox", "Edit", "Hyperlink", "ListItem", "MenuItem", "RadioButton", "Slider", "Spinner",
    "TabItem", "TreeItem", "DataItem", "SplitButton", "Document"];
const MAX_ITEMS: usize = 260;

#[derive(Clone, Debug, Default)]
pub struct Element {
    pub role: &'static str,
    pub name: String,
    /// left, top, right, bottom in physical pixels
    pub rect: (i32, i32, i32, i32),
    pub value: String,
    pub password: bool,
    pub disabled: bool,
    pub focused: bool,
    pub state: &'static str,
    /// index into whatever the desktop keeps for this element
    pub native: usize,
}

impl Element {
    pub fn center(&self) -> (i32, i32) {
        ((self.rect.0 + self.rect.2) / 2, (self.rect.1 + self.rect.3) / 2)
    }
    fn active(&self) -> bool {
        INTERACTIVE.contains(&self.role)
    }
}

#[derive(Clone, Debug, Default)]
pub struct Screen {
    pub title: String,
    pub proc: String,
    pub hwnd: isize,
    pub elements: Vec<Element>, // element n is shown to the model as n + 1
    /// what people call the app, and which screen it is on (0 = there is only one)
    pub app: String,
    pub monitor: usize,
    pub windows: Vec<String>,
    /// what is playing, one line for each player
    pub playing: Vec<String>,
    pub truncated: bool,
}

/// Keep the useful elements; drop text that only repeats the control next to it.
pub fn pick(items: Vec<Element>) -> (Vec<Element>, bool) {
    let names: HashSet<String> = items.iter().filter(|e| e.active() && !e.name.is_empty()).map(|e| e.name.clone()).collect();
    let mut seen = HashSet::new();
    let kept: Vec<Element> = items.into_iter().filter(|e| {
        let (l, t, r, b) = e.rect;
        r - l >= 2 && b - t >= 2
            && (e.active() || (!e.name.trim().is_empty() && !names.contains(&e.name)))
            && seen.insert((e.role, e.name.clone(), e.rect))
    }).collect();
    if kept.len() <= MAX_ITEMS {
        return (kept, false);
    }
    let must = kept.iter().filter(|e| e.active() || e.focused).count().min(MAX_ITEMS);
    let (mut a, mut b) = (must, MAX_ITEMS - must);
    let out = kept.into_iter().filter(|e| {
        let room = if e.active() || e.focused { &mut a } else { &mut b };
        let ok = *room > 0;
        *room = room.saturating_sub(1);
        ok
    }).collect();
    (out, true)
}

impl Screen {
    pub fn sparse(&self) -> bool {
        self.elements.iter().filter(|e| e.active()).count() < 4
    }

    /// The item with that number. Small models mix numbers up, so a name that disagrees wins if it's unique.
    pub fn find(&self, id: Option<i64>, name: &str) -> Option<&Element> {
        let e = id.and_then(|i| usize::try_from(i - 1).ok()).and_then(|i| self.elements.get(i));
        let want = plain(name);
        if want.is_empty() || e.is_some_and(|e| plain(&e.name) == want || plain(&shorten(&e.name, 110)) == want) {
            return e;
        }
        let same: Vec<_> = self.elements.iter().filter(|x| plain(&x.name) == want).collect();
        let active: Vec<_> = same.iter().copied().filter(|x| x.active()).collect();
        match if active.is_empty() { same } else { active }.as_slice() {
            [one] => Some(one),
            _ => None,
        }
    }

    /// Whether every number in the text is on the screen (and there is at least one).
    pub fn shows(&self, text: &str) -> bool {
        let digits = |s: &str| NUMBER.find_iter(s).map(|m| m.as_str().chars().filter(char::is_ascii_digit).collect::<String>()).collect::<HashSet<_>>();
        let seen: HashSet<_> = self.elements.iter().flat_map(|e| digits(&format!("{} {}", e.name, e.value))).collect();
        let want = digits(text);
        !want.is_empty() && want.is_subset(&seen)
    }

    /// What is on the screen, without the things that change by themselves (clocks, progress of a song).
    pub fn print(&self) -> Vec<String> {
        let mut v = vec![CLOCK.replace_all(&self.title, "").into_owned()];
        v.extend(self.elements.iter().map(|e| CLOCK.replace_all(&format!("{} {:?} {:?} {} {}", e.role, e.name, shorten(&e.value, 160), e.state, if e.disabled { "disabled" } else { "" }), "").trim_end().to_string()));
        v
    }
    /// What the last steps did, in words.
    pub fn since(&self, old: &Screen) -> String {
        if self.hwnd != old.hwnd {
            return format!("the window is now {:?} ({})", shorten(&self.title, 80), if self.app.is_empty() { &self.proc } else { &self.app });
        }
        let (a, b) = (old.print(), self.print());
        let (sa, sb): (HashSet<_>, HashSet<_>) = (a.iter().skip(1).collect(), b.iter().skip(1).collect());
        let mut out = vec![];
        if a[0] != b[0] {
            out.push(format!("the title is now {:?}", shorten(&self.title, 80)));
        }
        for (what, list, other) in [("new", &b, &sa), ("gone", &a, &sb)] {
            let v: Vec<_> = list.iter().skip(1).filter(|x| !other.contains(x)).collect();
            if !v.is_empty() {
                let more = if v.len() > 6 { format!(" and {} more", v.len() - 6) } else { String::new() };
                out.push(format!("{what}: {}{more}", v.iter().take(6).map(|s| shorten(s, 70)).collect::<Vec<_>>().join(", ")));
            }
        }
        if self.playing != old.playing {
            out.push("the player changed, see PLAYERS".into());
        }
        redact(&out.join("; "))
    }

    pub fn describe(&self) -> String {
        let mut out = vec![format!("WINDOW {:?} ({}{}{})", shorten(&self.title, 100), if self.app.is_empty() { String::new() } else { format!("{}, ", self.app) }, self.proc,
            if self.monitor > 0 { format!(", screen {}", self.monitor) } else { String::new() })];
        for (i, e) in self.elements.iter().enumerate() {
            let mut line = format!("[{}] {} {:?}", i + 1, e.role, shorten(&e.name, 110));
            if e.password {
                line += " PASSWORD";
            } else if !e.value.is_empty() && e.value != e.name {
                line += &format!(" = {:?}", shorten(&e.value, 160));
            }
            for (on, s) in [(!e.state.is_empty(), e.state), (e.disabled, "disabled"), (e.focused, "FOCUSED")] {
                if on {
                    line += " ";
                    line += s;
                }
            }
            out.push(line);
        }
        if self.truncated {
            out.push("(more items exist: scroll, or look with image)".into());
        }
        if self.sparse() {
            out.push("(this app exposes few controls; use the picture with x and y)".into());
        }
        if !self.windows.is_empty() {
            out.push(format!("OTHER WINDOWS: {}", self.windows.iter().take(12).map(|w| shorten(w, 90)).collect::<Vec<_>>().join(" | ")));
        }
        if !self.playing.is_empty() {
            out.push(format!("PLAYERS: {}", self.playing.join(" | ")));
        }
        redact(&out.join("\n"))
    }
}

static CLOCK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"-?\b\d{1,3}:\d\d(?::\d\d)?\b").unwrap());
static NUMBER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\d[\d.,]*\d|\d").unwrap());
static SECRET: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b(?:nvapi-|sk-|ghp_|gho_|github_pat_|xox[abp]-|AKIA|AIza)[\w-]{12,}").unwrap());
static CARD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b\d(?:[ -]?\d){12,18}\b").unwrap());

fn plain(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase()
}

/// Keys and card numbers stay on this PC.
pub fn redact(text: &str) -> String {
    let text = SECRET.replace_all(text, "[secret]");
    CARD.replace_all(&text, |m: &regex::Captures| {
        let sum: u32 = m[0].chars().rev().filter_map(|c| c.to_digit(10)).enumerate().map(|(i, d)| if i % 2 == 1 { d * 2 / 10 + d * 2 % 10 } else { d }).sum();
        if sum % 10 == 0 { "[card]".to_string() } else { m[0].to_string() }
    }).into_owned()
}
