//! Swapping the program while it runs. Windows lets a running exe be renamed, so the old one steps aside,
//! the new one starts, and only when it says "ready" does the old one leave. Otherwise everything goes back.
use super::log;
use crate::config::data_dir;
use crate::update::{check, current, download, show, version, Release, Source};
use std::os::windows::io::AsRawHandle;
use std::path::PathBuf;
use std::process::{Child, Command};
use std::time::Duration;
use windows::core::w;
use windows::Win32::Foundation::*;
use windows::Win32::System::Threading::*;

fn paths() -> std::io::Result<(PathBuf, PathBuf, PathBuf)> {
    let me = std::env::current_exe()?;
    Ok((me.clone(), me.with_extension("new"), me.with_extension("old")))
}

/// Looks for a newer version and puts it next to the program, checked. `Ok(None)`: nothing to do.
pub fn fetch(skip: &str) -> Result<Option<Release>, String> {
    let Some(r) = check(&Source::here(), current())? else { return Ok(None) };
    if version(skip) == Some(r.version) {
        return Ok(None);
    }
    let (_, new, _) = paths().map_err(|e| e.to_string())?;
    let bytes = download(&r)?;
    std::fs::write(&new, bytes).map_err(|e| format!("{}: {e}", new.display()))?;
    log(&format!("update {} downloaded", show(r.version)));
    Ok(Some(r))
}

/// Puts the new version in place and starts it. True: it works, and this one can leave.
pub fn swap(r: &Release) -> bool {
    let Ok((me, new, old)) = paths() else { return false };
    let _ = std::fs::remove_file(&old);
    if let Err(e) = std::fs::rename(&me, &old) {
        log(&format!("update: can't step aside: {e}"));
        return false;
    }
    if let Err(e) = std::fs::rename(&new, &me) {
        log(&format!("update: can't put the new version in place: {e}"));
        let _ = std::fs::rename(&old, &me);
        return false;
    }
    let _ = std::fs::write(data_dir().join("updated.txt"), format!("{}\n{}", show(r.version), r.notes));
    let bell = unsafe { CreateEventW(None, true, false, w!("Local\\NUBI-ready")) };
    let child = Command::new(&me).args(std::env::args().skip(1).filter(|a| a != "--updated")).arg("--updated").spawn();
    let good = match (&bell, child) {
        (Ok(b), Ok(mut c)) => wait(*b, &mut c),
        (_, Err(e)) => {
            log(&format!("update: {e}"));
            false
        }
        _ => false,
    };
    if let Ok(b) = bell {
        let _ = unsafe { CloseHandle(b) };
    }
    if !good {
        log(&format!("update {} didn't start: back to {}", show(r.version), show(current())));
        let _ = std::fs::remove_file(data_dir().join("updated.txt"));
        for _ in 0..20 {
            // a program that has just ended can stay locked for a moment
            if std::fs::remove_file(&me).is_ok() {
                break;
            }
            std::thread::sleep(Duration::from_millis(150));
        }
        if let Err(e) = std::fs::rename(&old, &me) {
            log(&format!("update: couldn't go back: {e}"));
        }
    }
    good
}

fn wait(bell: HANDLE, c: &mut Child) -> bool {
    let r = unsafe { WaitForMultipleObjects(&[bell, HANDLE(c.as_raw_handle())], false, 25_000) };
    if r == WAIT_OBJECT_0 {
        return true;
    }
    let _ = c.kill();
    let _ = c.wait();
    false
}

/// The new version is on screen.
pub fn ready() {
    unsafe {
        if let Ok(b) = OpenEventW(EVENT_MODIFY_STATE, false, w!("Local\\NUBI-ready")) {
            let _ = SetEvent(b);
            let _ = CloseHandle(b);
        }
    }
}

/// After an update: which version this is, and what's new. Leftovers are cleaned up in the background.
pub fn arrived() -> Option<(String, String)> {
    if let Ok((_, new, old)) = paths() {
        std::thread::spawn(move || {
            let _ = std::fs::remove_file(new);
            for _ in 0..40 {
                if !old.exists() || std::fs::remove_file(&old).is_ok() {
                    return;
                }
                std::thread::sleep(Duration::from_millis(500));
            }
        });
    }
    let f = data_dir().join("updated.txt");
    let s = std::fs::read_to_string(&f).ok()?;
    let _ = std::fs::remove_file(f);
    let (v, notes) = s.split_once('\n').unwrap_or((&s, ""));
    (v == env!("CARGO_PKG_VERSION")).then(|| (v.to_string(), notes.to_string()))
}
