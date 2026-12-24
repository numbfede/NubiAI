//! Rules in code, not in the prompt: the model can't talk its way around these.
//! They lower the risk, they don't remove it: an app can hide a dangerous button behind an innocent label.
use crate::actions::{Action, Do};
use regex::Regex;
use std::sync::LazyLock;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Verdict {
    Allow,
    Confirm,
    Refuse(&'static str),
}

static RISKY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(?i)\b(?:send|submit|post|publish|share|reply|tweet|delete|remove|erase|discard|trash|empty|format|wipe|reset|",
        r"uninstall|install|pay|buy|purchase|order|checkout|check out|subscribe|unsubscribe|transfer|donate|",
        r"confirm|accept|agree|authorize|authorise|allow|approve|sign out|log out|shut down|restart|",
        r"don.?t save|close without saving|merge|deploy|push|run|execute|disable|turn off|overwrite|replace all|",
        r"invia|inviare|manda|spedisci|pubblica|condividi|rispondi|elimina|cancella|rimuovi|svuota|formatta|",
        r"reimposta|ripristina|disinstalla|installa|paga|acquista|compra|ordina|abbonati|disdici|trasferisci|dona|",
        r"bonifico|conferma|accetta|accetto|autorizza|consenti|approva|esci|disconnetti|arresta|riavvia|spegni|",
        r"non salvare|esegui|disattiva|sovrascrivi|sostituisci tutto|sostituisci)\b"
    )).unwrap()
});
static CHAT_TITLE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)whatsapp|messenger|telegram|discord|gmail|outlook|slack|teams|instagram|reddit|linkedin|facebook|\bx\b|chatgpt|claude").unwrap()
});
static SCHEME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^[a-z][a-z0-9+.\-]+:").unwrap());

const TERMINALS: [&str; 14] = ["cmd.exe", "powershell.exe", "pwsh.exe", "windowsterminal.exe", "wt.exe", "conhost.exe", "openconsole.exe", "mintty.exe",
    "bash.exe", "wsl.exe", "regedit.exe", "powershell_ise.exe", "alacritty.exe", "wezterm-gui.exe"];
const CHAT: [&str; 11] = ["whatsapp.exe", "whatsapp.root.exe", "discord.exe", "telegram.exe", "slack.exe", "teams.exe", "ms-teams.exe", "signal.exe",
    "outlook.exe", "olk.exe", "thunderbird.exe"];
const SAFE_KEYS: [&str; 36] = ["ctrl+c", "ctrl+a", "ctrl+f", "ctrl+l", "ctrl+t", "ctrl+z", "ctrl+y", "ctrl+home", "ctrl+end", "ctrl+tab", "ctrl+n",
    "ctrl+v", "ctrl+x", "ctrl+s", "ctrl+b", "ctrl+i", "ctrl+u", "ctrl+p", "alt+left", "alt+right", "win+d", "win+e", "f5", "esc", "escape", "tab",
    "shift+tab", "up", "down", "left", "right", "home", "end", "pageup", "pagedown", "space"];

#[derive(Default, Clone, Copy)]
pub struct Place<'a> {
    pub label: &'a str,
    pub role: &'a str,
    pub password: bool,
    pub proc: &'a str,
    pub title: &'a str,
}

pub fn is_chat(proc: &str, title: &str) -> bool {
    CHAT.contains(&proc.to_lowercase().as_str()) || CHAT_TITLE.is_match(title)
}

pub fn judge(a: &Action, p: &Place, always_ask: bool) -> Verdict {
    use Verdict::*;
    if p.password && matches!(a.kind, Do::Type | Do::Key) {
        return Refuse("password field: the user must type it");
    }
    if a.kind == Do::Open {
        let t = a.text.trim().to_lowercase();
        if SCHEME.is_match(&t) && !["https://", "http://", "ms-settings:", "spotify:search:"].iter().any(|s| t.starts_with(s)) {
            return Refuse("only web addresses, ms-settings: and installed apps can be opened");
        }
    }
    if !a.changes() {
        return Allow;
    }
    if always_ask || a.risky {
        return Confirm;
    }
    let esc = matches!(a.keys.as_str(), "esc" | "escape");
    if TERMINALS.contains(&p.proc.to_lowercase().as_str()) && matches!(a.kind, Do::Type | Do::Key) && !esc {
        return Confirm;
    }
    let ask = |b: bool| if b { Confirm } else { Allow };
    match a.kind {
        // a click on a picture with nothing readable under it
        Do::Click if p.label.is_empty() && a.id.is_none() => Confirm,
        // Long labels are content (a mail subject, a file name), not a command.
        Do::Click => ask(!["Text", "ListItem", "DataItem", "TreeItem", "Edit", "Document"].contains(&p.role) && p.label.chars().count() < 80 && RISKY.is_match(p.label)),
        Do::Type => ask(a.text.contains('\n') && is_chat(p.proc, p.title)),
        Do::Key if a.keys == "enter" => ask(is_chat(p.proc, p.title) || RISKY.is_match(p.label)),
        Do::Key => ask(!SAFE_KEYS.contains(&a.keys.as_str()) && a.keys != "backspace"),
        _ => Allow,
    }
}
