//! Everything that talks to Windows.
pub mod app;
pub mod audio;
pub mod capture;
pub mod desktop;
pub mod media;
pub mod speak;
pub mod update;
pub mod window;

use std::io::Write;
use windows::core::PCWSTR;
use windows::Win32::Foundation::*;
use windows::Win32::Security::Cryptography::*;
use windows::Win32::UI::WindowsAndMessaging::*;

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}
pub fn pw(v: &[u16]) -> PCWSTR {
    PCWSTR(v.as_ptr())
}
pub fn h(hwnd: isize) -> HWND {
    HWND(hwnd as *mut _)
}

/// Errors and diagnostics only, never what the user asked for.
pub fn log(s: &str) {
    let path = crate::config::data_dir().join("nubi.log");
    if std::fs::metadata(&path).is_ok_and(|m| m.len() > 400_000) {
        let _ = std::fs::rename(&path, path.with_extension("old.log"));
    }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        let _ = writeln!(f, "{t} {s}");
    }
}

fn text_of(f: impl Fn(&mut [u16]) -> i32) -> String {
    let mut b = [0u16; 512];
    let n = f(&mut b).max(0) as usize;
    String::from_utf16_lossy(&b[..n.min(512)])
}
pub fn title(w: HWND) -> String {
    text_of(|b| unsafe { GetWindowTextW(w, b) })
}
pub fn class(w: HWND) -> String {
    text_of(|b| unsafe { GetClassNameW(w, b) })
}
pub fn pid(w: HWND) -> u32 {
    let mut p = 0;
    unsafe { GetWindowThreadProcessId(w, Some(&mut p)) };
    p
}
pub fn rect(w: HWND) -> RECT {
    let mut r = RECT::default();
    let _ = unsafe { GetWindowRect(w, &mut r) };
    r
}
/// Visible top-level windows, front to back.
pub fn windows() -> Vec<HWND> {
    unsafe extern "system" fn add(w: HWND, l: LPARAM) -> windows::core::BOOL {
        if IsWindowVisible(w).as_bool() {
            (*(l.0 as *mut Vec<HWND>)).push(w);
        }
        true.into()
    }
    let mut v: Vec<HWND> = vec![];
    let _ = unsafe { EnumWindows(Some(add), LPARAM(&mut v as *mut _ as isize)) };
    v
}

// The NVIDIA key, encrypted by Windows for this user (same file as NUBI 0.2).
fn protect(data: &[u8], lock: bool) -> Option<Vec<u8>> {
    let src = CRYPT_INTEGER_BLOB { cbData: data.len() as u32, pbData: data.as_ptr() as *mut u8 };
    let mut dst = CRYPT_INTEGER_BLOB::default();
    unsafe {
        if lock { CryptProtectData(&src, PCWSTR::null(), None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut dst).ok()? } else { CryptUnprotectData(&src, None, None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut dst).ok()? }
        let v = std::slice::from_raw_parts(dst.pbData, dst.cbData as usize).to_vec();
        LocalFree(Some(HLOCAL(dst.pbData as *mut _)));
        Some(v)
    }
}
pub fn save_key(k: &str) -> bool {
    protect(k.as_bytes(), true).is_some_and(|v| std::fs::write(crate::config::data_dir().join("nvidia.key"), v).is_ok())
}
pub fn load_key() -> String {
    if let Some(k) = std::env::var("NVIDIA_API_KEY").ok().filter(|k| !k.trim().is_empty()) {
        return k.trim().into();
    }
    std::fs::read(crate::config::data_dir().join("nvidia.key")).ok().and_then(|b| protect(&b, false)).and_then(|b| String::from_utf8(b).ok()).unwrap_or_default()
}
