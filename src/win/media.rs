//! Talks to Spotify, browsers and any other player through Windows' own media controls: no window, no mouse, any screen.
use crate::apps::{player, player_name};
use crate::strings::tr;
use std::sync::mpsc::channel;
use std::time::{Duration, Instant};
use windows::Media::Control::{GlobalSystemMediaTransportControlsSession as Session, GlobalSystemMediaTransportControlsSessionManager as Manager, GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status};
use windows::Win32::System::Com::*;

pub enum Trouble {
    /// this Windows has no media controls: the keyboard's media keys are left
    Missing,
    Said(String),
}
impl From<windows::core::Error> for Trouble {
    fn from(e: windows::core::Error) -> Self {
        Trouble::Said(e.message())
    }
}

/// A player that hangs must not hang NUBI.
fn within<T: Send + 'static>(limit: Duration, f: impl FnOnce() -> T + Send + 'static) -> Option<T> {
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let _ = tx.send(f());
    });
    rx.recv_timeout(limit).ok()
}

fn manager() -> Result<Manager, Trouble> {
    Manager::RequestAsync().and_then(|m| m.get()).map_err(|_| Trouble::Missing)
}
fn all(m: &Manager) -> Vec<(String, Session)> {
    let Ok(v) = m.GetSessions() else { return vec![] };
    (0..v.Size().unwrap_or(0)).filter_map(|i| v.GetAt(i).ok()).map(|s| (s.SourceAppUserModelId().map(|x| x.to_string()).unwrap_or_default(), s)).collect()
}
fn song(s: &Session) -> (String, String) {
    let Ok(p) = s.TryGetMediaPropertiesAsync().and_then(|p| p.get()) else { return Default::default() };
    (p.Title().map(|t| t.to_string()).unwrap_or_default(), p.Artist().map(|t| t.to_string()).unwrap_or_default())
}
fn status(s: &Session) -> Option<Status> {
    s.GetPlaybackInfo().and_then(|i| i.PlaybackStatus()).ok()
}

/// One line for each player, for the model.
pub fn playing() -> Vec<String> {
    within(Duration::from_millis(700), || {
        let Ok(m) = manager() else { return vec![] };
        all(&m).iter().take(4).map(|(id, s)| {
            let (title, artist) = song(s);
            let state = if status(s) == Some(Status::Playing) { "playing" } else { "paused" };
            format!("{} {state} {:?}{}", player_name(id), crate::actions::shorten(&title, 60), if artist.is_empty() { String::new() } else { format!(" by {}", crate::actions::shorten(&artist, 40)) })
        }).collect()
    }).unwrap_or_default()
}

/// Artists played on this PC, so the speech model can spell them. The list stays in %APPDATA%\\NUBI\\artists.txt.
pub fn learn_artists() {
    std::thread::spawn(|| {
        let path = crate::config::data_dir().join("artists.txt");
        let mut known: Vec<String> = std::fs::read_to_string(&path).unwrap_or_default().lines().map(String::from).collect();
        let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let Ok(m) = manager() else { return };
        let before = known.clone();
        for (id, s) in all(&m) {
            // a browser's "artist" is usually the name of a channel
            if ["chrome", "edge", "firefox", "308046b0", "opera", "brave", "vivaldi"].iter().any(|b| id.to_lowercase().contains(b)) {
                continue;
            }
            for a in song(&s).1.split(&[',', ';'][..]).map(str::trim).filter(|a| (2..40).contains(&a.chars().count())) {
                known.retain(|k| k != a);
                known.insert(0, a.into());
            }
        }
        known.truncate(40);
        if known != before {
            let _ = std::fs::write(&path, known.join("\n"));
        }
        crate::voice::HINTS.lock().unwrap().1 = known;
    });
}

/// (title, artist, playing) of one player.
pub fn song_of(app: &str) -> Option<(String, String, bool)> {
    let app = app.to_string();
    within(Duration::from_millis(900), move || {
        let v = all(&manager().ok()?);
        let ids: Vec<String> = v.iter().map(|x| x.0.clone()).collect();
        let s = &v[player(&app, &ids)?].1;
        let (t, a) = song(s);
        Some((t, a, status(s) == Some(Status::Playing)))
    }).flatten()
}

fn sentence((title, artist): &(String, String)) -> String {
    let t = crate::actions::shorten(title, 60);
    if title.is_empty() { tr("Fatto!", "Done!").into() } else if artist.is_empty() { format!("{} «{t}».", tr("Ora c'è", "Now playing")) } else {
        format!("{} «{t}» {} {}.", tr("Ora c'è", "Now playing"), tr("di", "by"), crate::actions::shorten(artist, 40))
    }
}

/// Waits for the song to become another one.
fn changed(s: &Session, old: &(String, String), limit: u64) -> Option<(String, String)> {
    let start = Instant::now();
    while start.elapsed() < Duration::from_millis(limit) {
        std::thread::sleep(Duration::from_millis(80));
        let now = song(s);
        if now != *old && !now.0.is_empty() {
            return Some(now);
        }
    }
    None
}

pub fn control(act: &str, app: &str, times: u32) -> Result<String, Trouble> {
    let (act, app) = (act.to_string(), app.to_string());
    within(Duration::from_millis(5000 + 1800 * times as u64), move || {
        let m = manager()?;
        let v = all(&m);
        let ids: Vec<String> = v.iter().map(|x| x.0.clone()).collect();
        let found = if app.is_empty() {
            v.iter().position(|x| status(&x.1) == Some(Status::Playing)).or_else(|| {
                let now = m.GetCurrentSession().ok()?.SourceAppUserModelId().ok()?.to_string();
                ids.iter().position(|i| *i == now)
            }).or(if v.is_empty() { None } else { Some(0) })
        } else {
            player(&app, &ids)
        };
        let Some(i) = found else {
            return Err(Trouble::Said(if app.is_empty() { "no player is open".into() } else { format!("{app} isn't playing anything right now; open it and press play there") }));
        };
        let s = &v[i].1;
        let ok = |r: windows::core::Result<bool>| -> Result<(), Trouble> {
            if r? { Ok(()) } else { Err(Trouble::Said("the player refused".into())) }
        };
        let mut now = song(s);
        match act.as_str() {
            "next" => for _ in 0..times {
                ok(s.TrySkipNextAsync().and_then(|a| a.get()))?;
                now = changed(s, &now, 2500).unwrap_or(now);
            },
            "previous" => for _ in 0..times {
                ok(s.TrySkipPreviousAsync().and_then(|a| a.get()))?;
                now = match changed(s, &now, 1100) {
                    Some(n) => n,
                    // well into a song, "previous" only starts it over: a second one really goes back
                    None => {
                        ok(s.TrySkipPreviousAsync().and_then(|a| a.get()))?;
                        changed(s, &now, 1800).unwrap_or(now)
                    }
                };
            },
            "play" => ok(s.TryPlayAsync().and_then(|a| a.get()))?,
            "pause" => {
                ok(s.TryPauseAsync().and_then(|a| a.get()))?;
                return Ok(tr("In pausa.", "Paused.").into());
            }
            "restart" => {
                ok(s.TryChangePlaybackPositionAsync(0).and_then(|a| a.get()))?;
                let _ = ok(s.TryPlayAsync().and_then(|a| a.get()));
            }
            _ => {
                let was = status(s) == Some(Status::Playing);
                ok(s.TryTogglePlayPauseAsync().and_then(|a| a.get()))?;
                if was {
                    return Ok(tr("In pausa.", "Paused.").into());
                }
            }
        }
        Ok(sentence(&now))
    }).unwrap_or(Err(Trouble::Said("the player isn't answering".into())))
}
