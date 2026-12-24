//! Eyes and hands: UI Automation to read, SendInput to act.
use super::window::Dib;
use super::{class, h, media, pid, pw, rect, title, wide, windows};
use crate::agent::Desktop;
use crate::apps::{Win, BROWSERS};
use crate::brain::Stop;
use crate::screen::{pick, Element, Screen};
use std::collections::HashMap;
use std::sync::atomic::{AtomicIsize, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use windows::core::{Interface, PWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::Threading::*;
use windows::Win32::System::Variant::{VARIANT, VT_BSTR};
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

/// When NUBI itself last pressed Esc, so its own key doesn't count as "stop".
pub static OWN_ESC: AtomicU64 = AtomicU64::new(0);
/// The island's window while it is allowed to appear in captures.
pub static SHOWN_ISLAND: AtomicIsize = AtomicIsize::new(0);
pub static APPS: AtomicU32 = AtomicU32::new(0);

const SCHEMES: [&str; 4] = ["https://", "http://", "ms-settings:", "spotify:search:"];
const SHELL: [&str; 4] = ["Progman", "WorkerW", "Shell_TrayWnd", "Shell_SecondaryTrayWnd"];

pub fn cursor() -> (i32, i32) {
    let mut p = POINT::default();
    let _ = unsafe { GetCursorPos(&mut p) };
    (p.x, p.y)
}
pub fn down(vk: u16) -> bool {
    unsafe { GetAsyncKeyState(vk as i32) as u16 & 0x8000 != 0 }
}
pub fn vk(name: &str) -> Option<u16> {
    Some(match name {
        "ctrl" | "control" => 0x11, "shift" => 0x10, "alt" => 0x12, "win" => 0x5B, "enter" | "return" => 0x0D, "esc" | "escape" => 0x1B, "tab" => 9,
        "space" => 0x20, "backspace" => 8, "delete" | "del" => 0x2E, "insert" => 0x2D, "home" => 0x24, "end" => 0x23, "pageup" => 0x21, "pagedown" => 0x22,
        "left" => 0x25, "up" => 0x26, "right" => 0x27, "down" => 0x28, "volumemute" => 0xAD, "volumedown" => 0xAE, "volumeup" => 0xAF, "nexttrack" => 0xB0,
        "prevtrack" => 0xB1, "playpause" => 0xB3, "plus" => 0xBB, "minus" => 0xBD, "printscreen" => 0x2C,
        "right ctrl" => 0xA3, "right alt" => 0xA5, "right shift" => 0xA1, "caps lock" => 0x14,
        _ => {
            if let Some(n) = name.strip_prefix('f').and_then(|n| n.parse::<u16>().ok()).filter(|n| (1..=24).contains(n)) {
                return Some(0x6F + n);
            }
            let mut c = name.encode_utf16();
            let (one, None) = (c.next()?, c.next()) else { return None };
            let k = unsafe { VkKeyScanW(one) };
            return (k != -1).then_some(k as u16 & 0xFF);
        }
    })
}
fn extended(v: u16) -> bool {
    matches!(v, 0x21..=0x28 | 0x2D | 0x2E | 0x5B | 0xAD..=0xB3)
}
fn send(v: &[INPUT]) -> Result<(), String> {
    let n = unsafe { SendInput(v, size_of::<INPUT>() as i32) };
    if n as usize == v.len() { Ok(()) } else { Err("Windows blocked the input; the app may be running as administrator".into()) }
}
fn mouse(flags: MOUSE_EVENT_FLAGS, data: i32) -> INPUT {
    INPUT { r#type: INPUT_MOUSE, Anonymous: INPUT_0 { mi: MOUSEINPUT { mouseData: data as u32, dwFlags: flags, ..Default::default() } } }
}
fn key(v: u16, up: bool) -> INPUT {
    let f = if up { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) } | if extended(v) { KEYEVENTF_EXTENDEDKEY } else { KEYBD_EVENT_FLAGS(0) };
    INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: VIRTUAL_KEY(v), dwFlags: f, ..Default::default() } } }
}
fn unicode(u: u16, up: bool) -> INPUT {
    let f = KEYEVENTF_UNICODE | if up { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) };
    INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wScan: u, dwFlags: f, ..Default::default() } } }
}

fn path_of(w: HWND) -> String {
    unsafe {
        let Ok(p) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid(w)) else { return String::new() };
        let (mut b, mut n) = ([0u16; 1024], 1024u32);
        let ok = QueryFullProcessImageNameW(p, PROCESS_NAME_WIN32, PWSTR(b.as_mut_ptr()), &mut n).is_ok();
        let _ = CloseHandle(p);
        String::from_utf16_lossy(&b[..if ok { n as usize } else { 0 }])
    }
}
fn stem(path: &str) -> String {
    path.rsplit('\\').next().filter(|s| !s.is_empty()).unwrap_or("?").to_string()
}
pub fn proc_name(w: HWND) -> String {
    stem(&path_of(w))
}

/// The name a program gives itself: "Spotify", "Google Chrome", "Visual Studio Code".
fn description(path: &str) -> Option<String> {
    let p = wide(path);
    unsafe {
        let n = GetFileVersionInfoSizeW(pw(&p), None);
        if n == 0 {
            return None;
        }
        let mut b = vec![0u8; n as usize];
        GetFileVersionInfoW(pw(&p), None, n, b.as_mut_ptr() as *mut _).ok()?;
        let query = |what: &str| {
            let (w, mut at, mut len) = (wide(what), std::ptr::null_mut(), 0u32);
            (VerQueryValueW(b.as_ptr() as *const _, pw(&w), &mut at, &mut len).as_bool() && len > 0 && !at.is_null()).then_some((at, len))
        };
        let (at, len) = query("\\VarFileInfo\\Translation")?;
        if len < 4 {
            return None;
        }
        let lang = std::ptr::read_unaligned(at as *const [u16; 2]);
        let (at, len) = query(&format!("\\StringFileInfo\\{:04x}{:04x}\\FileDescription", lang[0], lang[1]))?;
        let s = String::from_utf16_lossy(std::slice::from_raw_parts(at as *const u16, len as usize));
        Some(s.trim_end_matches('\0').trim().to_string()).filter(|s| !s.is_empty())
    }
}

/// Spotify, Discord and other Chromium apps only describe their page once an assistive tool has asked the page itself,
/// which is a window inside the window.
fn wake_page(w: HWND) -> Vec<HWND> {
    unsafe extern "system" fn add(w: HWND, l: LPARAM) -> windows::core::BOOL {
        if class(w).starts_with("Chrome_RenderWidgetHostHWND") {
            (*(l.0 as *mut Vec<HWND>)).push(w);
        }
        true.into()
    }
    let mut pages: Vec<HWND> = vec![];
    let _ = unsafe { EnumChildWindows(Some(w), Some(add), LPARAM(&mut pages as *mut _ as isize)) };
    for p in &pages {
        let mut raw = std::ptr::null_mut();
        unsafe {
            if AccessibleObjectFromWindow(*p, OBJID_CLIENT.0 as u32, &IAccessible::IID, &mut raw).is_ok() && !raw.is_null() {
                let page = IAccessible::from_raw(raw);
                let me = VARIANT::from(0i32);
                let _ = (page.get_accName(&me), page.get_accRole(&me), page.accChildCount());
            }
        }
    }
    pages
}

/// The screens, left to right.
fn monitors() -> Vec<HMONITOR> {
    unsafe extern "system" fn add(m: HMONITOR, _: HDC, _: *mut RECT, l: LPARAM) -> windows::core::BOOL {
        (*(l.0 as *mut Vec<HMONITOR>)).push(m);
        true.into()
    }
    let mut v: Vec<HMONITOR> = vec![];
    let _ = unsafe { EnumDisplayMonitors(None, None, Some(add), LPARAM(&mut v as *mut _ as isize)) };
    v.sort_by_key(|m| {
        let mut i = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = unsafe { GetMonitorInfoW(*m, &mut i) };
        (i.rcMonitor.left, i.rcMonitor.top)
    });
    v
}

pub fn bring(w: HWND) -> bool {
    unsafe {
        if w.is_invalid() || GetForegroundWindow() == w {
            return !w.is_invalid();
        }
        if IsIconic(w).as_bool() {
            let _ = ShowWindow(w, SW_RESTORE);
        }
        let there = |tries| (0..tries).any(|i| {
            if i > 0 {
                std::thread::sleep(Duration::from_millis(15));
            }
            GetForegroundWindow() == w
        });
        // Windows only lets the program that got the latest input change the front window, so there are a few ways to ask.
        let _ = SetForegroundWindow(w);
        if there(4) {
            return true;
        }
        let _ = send(&[mouse(MOUSE_EVENT_FLAGS(0), 0)]); // an empty mouse event counts as input
        let _ = SetForegroundWindow(w);
        if there(6) {
            return true;
        }
        let (me, other) = (GetCurrentThreadId(), GetWindowThreadProcessId(GetForegroundWindow(), None));
        let joined = other != 0 && other != me && AttachThreadInput(me, other, true).as_bool();
        let _ = BringWindowToTop(w);
        let _ = SetForegroundWindow(w);
        if joined {
            let _ = AttachThreadInput(me, other, false);
        }
        if there(6) {
            return true;
        }
        let _ = send(&[key(0x12, false), key(0x12, true)]);
        let _ = SetForegroundWindow(w);
        there(20)
    }
}

type Apps = Arc<Mutex<Option<Vec<(String, String)>>>>;

/// Everything in the Start menu: (name, id to launch it with).
fn list_apps() -> windows::core::Result<Vec<(String, String)>> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let path = wide("shell:AppsFolder");
        let folder: IShellItem = SHCreateItemFromParsingName(pw(&path), None)?;
        let all: IEnumShellItems = folder.BindToHandler(None, &BHID_EnumItems)?;
        let mut out = vec![];
        loop {
            let mut one = [None];
            if all.Next(&mut one, None).is_err() {
                break;
            }
            let Some(i) = one[0].take() else { break };
            let get = |k| i.GetDisplayName(k).ok().map(|p| { let s = p.to_string().unwrap_or_default(); CoTaskMemFree(Some(p.0 as *const _)); s });
            if let (Some(n), Some(id)) = (get(SIGDN_NORMALDISPLAY), get(SIGDN_PARENTRELATIVEPARSING)) {
                out.push((n, id));
            }
        }
        Ok(out)
    }
}

pub struct WindowsDesktop {
    /// None when Windows won't give it: NUBI then works from pictures
    uia: Option<(IUIAutomation, IUIAutomationCacheRequest, IUIAutomationCondition)>,
    last: HWND,
    /// the window NUBI works in during a request
    pinned: HWND,
    names: HashMap<String, String>,
    /// browser-like windows that stayed silent even after a second look
    silent: Vec<isize>,
    hinted: std::time::Instant,
    shot: Option<(i32, i32, f32)>,
    native: Vec<IUIAutomationElement>,
    apps: Apps,
}

fn role(t: UIA_CONTROLTYPE_ID) -> Option<&'static str> {
    Some(match t.0 {
        50000 => "Button", 50002 => "CheckBox", 50003 => "ComboBox", 50004 => "Edit", 50005 => "Hyperlink", 50006 => "Image", 50007 => "ListItem",
        50011 => "MenuItem", 50013 => "RadioButton", 50015 => "Slider", 50016 => "Spinner", 50019 => "TabItem", 50020 => "Text", 50024 => "TreeItem",
        50029 => "DataItem", 50030 => "Document", 50031 => "SplitButton",
        _ => return None,
    })
}

impl WindowsDesktop {
    pub fn new() -> Result<Self, String> {
        let make = || -> windows::core::Result<(IUIAutomation, IUIAutomationCacheRequest, IUIAutomationCondition)> {
            unsafe {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
                let uia: IUIAutomation = CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER).or_else(|_| CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER))?;
                if let Ok(u2) = uia.cast::<IUIAutomation2>() {
                    // a frozen app must not freeze NUBI
                    let _ = u2.SetConnectionTimeout(1500);
                    let _ = u2.SetTransactionTimeout(4000);
                }
                let cache = uia.CreateCacheRequest()?;
                for p in [UIA_ControlTypePropertyId, UIA_NamePropertyId, UIA_HasKeyboardFocusPropertyId, UIA_IsEnabledPropertyId, UIA_HelpTextPropertyId, UIA_IsPasswordPropertyId,
                    UIA_BoundingRectanglePropertyId, UIA_ValueValuePropertyId, UIA_SelectionItemIsSelectedPropertyId, UIA_ToggleToggleStatePropertyId] {
                    let _ = cache.AddProperty(p);
                }
                let _ = cache.AddProperty(UIA_IsOffscreenPropertyId);
                // Only what is visible. If that filter isn't available, everything, filtered later.
                let cond = uia.CreatePropertyCondition(UIA_IsOffscreenPropertyId, &VARIANT::from(false)).and_then(|shown| uia.CreateAndCondition(&uia.ControlViewCondition()?, &shown))
                    .or_else(|_| uia.ControlViewCondition()).or_else(|_| uia.CreateTrueCondition())?;
                Ok((uia, cache, cond))
            }
        };
        let uia = make().inspect_err(|e| super::log(&format!("UI Automation: {e}"))).ok();
        let apps = Apps::default();
        let a = apps.clone();
        std::thread::spawn(move || {
            let v = list_apps().unwrap_or_default();
            APPS.store(v.len() as u32, Ordering::Relaxed);
            *a.lock().unwrap() = Some(v);
        });
        Ok(WindowsDesktop { uia, last: HWND::default(), pinned: HWND::default(), names: HashMap::new(), silent: vec![], hinted: std::time::Instant::now() - Duration::from_secs(9), shot: None, native: vec![], apps })
    }

    /// The window to work in: the pinned one or a dialog of it, else the one in front.
    fn front(&mut self) -> HWND {
        let p = self.pinned;
        if !p.is_invalid() && unsafe { IsWindow(Some(p)).as_bool() && IsWindowVisible(p).as_bool() } {
            let w = unsafe { GetForegroundWindow() };
            let dialog = !w.is_invalid() && w != p && pid(w) != std::process::id() && unsafe { GetAncestor(w, GA_ROOTOWNER) } == p && !title(w).is_empty();
            return if dialog { w } else { p };
        }
        self.really_front()
    }
    /// The real window in front, even while the user types into NUBI's own box.
    fn really_front(&mut self) -> HWND {
        let w = unsafe { GetForegroundWindow() };
        if !w.is_invalid() && pid(w) != std::process::id() {
            let c = class(w);
            // the taskbar gets the focus by accident, for example after a click on NUBI's icon
            if !c.starts_with("Shell_") && !title(w).is_empty() {
                if !SHELL.contains(&c.as_str()) {
                    self.last = w;
                }
                return w;
            }
        }
        if unsafe { IsWindow(Some(self.last)) }.as_bool() { self.last } else { self.app_windows().first().copied().unwrap_or_default() }
    }

    fn app_windows(&self) -> Vec<HWND> {
        windows().into_iter().filter(|w| {
            let r = rect(*w);
            // a minimized window keeps only a tiny rectangle, far off the screen
            pid(*w) != std::process::id() && (unsafe { IsIconic(*w) }.as_bool() || (r.right - r.left > 60 && r.bottom - r.top > 40)) && !title(*w).is_empty() && !SHELL.contains(&class(*w).as_str())
        }).collect()
    }

    /// What people call the program behind a window.
    fn app_name(&mut self, w: HWND) -> (String, String) {
        let path = path_of(w);
        let proc = stem(&path);
        if proc.eq_ignore_ascii_case("ApplicationFrameHost.exe") {
            return (title(w), proc); // Store apps all share one process; their title is their name
        }
        let name = self.names.entry(path.clone()).or_insert_with(|| description(&path).unwrap_or_else(|| proc.trim_end_matches(".exe").to_string())).clone();
        (name, proc)
    }
    fn win(&mut self, w: HWND, screens: &[HMONITOR]) -> Win {
        let (app, proc) = self.app_name(w);
        let m = unsafe { MonitorFromWindow(w, MONITOR_DEFAULTTONEAREST) };
        let monitor = if screens.len() > 1 { screens.iter().position(|s| *s == m).map_or(0, |i| i + 1) } else { 0 };
        Win { hwnd: w.0 as isize, app, proc, title: title(w), monitor, minimized: unsafe { IsIconic(w) }.as_bool() }
    }

    /// Everything readable in a window and its open menus.
    fn read(&mut self, w: HWND, pages: &[HWND]) -> Vec<Element> {
        self.native.clear();
        // menus and drop-downs are separate windows
        let mut roots: Vec<HWND> = windows().into_iter().filter(|x| {
            let c = class(*x).to_lowercase();
            *x != w && (c == "#32768" || (pid(*x) == pid(w) && ["popup", "menu", "dropdown", "combolbox"].iter().any(|s| c.contains(s))))
        }).take(3).collect();
        roots.push(w);
        roots.extend(pages);
        let mut items = vec![];
        for r in roots {
            let Some((uia, cache, cond)) = &self.uia else { break };
            let found = unsafe { uia.ElementFromHandle(r).and_then(|e| e.FindAllBuildCache(TreeScope_Descendants, cond, cache)) };
            let Ok(all) = found else { continue }; // closed, or not answering: the picture takes over
            for i in 0..unsafe { all.Length() }.unwrap_or(0).min(4000) {
                if let Some(e) = unsafe { all.GetElement(i) }.ok().and_then(|e| self.element(e)) {
                    items.push(e);
                }
            }
        }
        items
    }

    fn element(&mut self, e: IUIAutomationElement) -> Option<Element> {
        unsafe {
            let role = role(e.CachedControlType().ok()?)?;
            let r = e.CachedBoundingRectangle().ok()?;
            if e.CachedIsOffscreen().is_ok_and(|b| b.as_bool()) {
                return None;
            }
            let password = e.CachedIsPassword().is_ok_and(|b| b.as_bool());
            let prop = |p| e.GetCachedPropertyValue(p).ok();
            let text = |v: Option<VARIANT>| v.filter(|v| v.Anonymous.Anonymous.vt == VT_BSTR).map(|v| v.Anonymous.Anonymous.Anonymous.bstrVal.to_string()).unwrap_or_default();
            let mut name = e.CachedName().map(|s| s.to_string()).unwrap_or_default();
            if name.is_empty() {
                name = text(prop(UIA_HelpTextPropertyId));
            }
            let state = match role {
                "CheckBox" | "Button" if prop(UIA_ToggleToggleStatePropertyId).and_then(|v| i32::try_from(&v).ok()) == Some(1) => "on",
                "RadioButton" | "TabItem" | "ListItem" | "TreeItem" if prop(UIA_SelectionItemIsSelectedPropertyId).and_then(|v| bool::try_from(&v).ok()) == Some(true) => "selected",
                _ => "",
            };
            let el = Element {
                role, name, rect: (r.left, r.top, r.right, r.bottom), value: if password { String::new() } else { text(prop(UIA_ValueValuePropertyId)) }, password,
                disabled: e.CachedIsEnabled().is_ok_and(|b| !b.as_bool()), focused: e.CachedHasKeyboardFocus().is_ok_and(|b| b.as_bool()), state, native: self.native.len(),
            };
            self.native.push(e);
            Some(el)
        }
    }

    fn named(&self, e: Option<IUIAutomationElement>) -> (String, String, bool) {
        let Some(e) = e else { return Default::default() };
        unsafe {
            (e.CurrentControlType().ok().and_then(role).unwrap_or("").into(), e.CurrentName().map(|s| s.to_string()).unwrap_or_default(), e.CurrentIsPassword().is_ok_and(|b| b.as_bool()))
        }
    }
}

impl Desktop for WindowsDesktop {
    fn track(&mut self) {
        self.front();
        if self.hinted.elapsed() > Duration::from_secs(12) {
            self.hinted = std::time::Instant::now();
            let screens = [];
            let mut apps: Vec<String> = self.app_windows().into_iter().take(12).map(|w| self.win(w, &screens).app).collect();
            apps.sort();
            apps.dedup();
            crate::voice::HINTS.lock().unwrap().0 = apps;
            media::learn_artists();
        }
    }

    fn snapshot(&mut self) -> Screen {
        let w = self.front();
        if w.is_invalid() {
            return Screen { title: "Desktop".into(), proc: "explorer.exe".into(), ..Default::default() };
        }
        bring(w);
        let id = w.0 as isize;
        let (mut elements, mut truncated) = pick(self.read(w, &[]));
        // Spotify, Discord, browsers: the first question only wakes their accessibility up
        if self.uia.is_some() && class(w).starts_with("Chrome_") && !self.silent.contains(&id) {
            for _ in 0..3 {
                if elements.len() >= 12 {
                    break;
                }
                let pages = wake_page(w);
                std::thread::sleep(Duration::from_millis(350));
                (elements, truncated) = pick(self.read(w, &pages));
            }
            if elements.len() < 12 {
                self.silent.push(id);
            }
        }
        let screens = monitors();
        let me = self.win(w, &screens);
        let others = self.app_windows().into_iter().filter(|x| *x != w).take(12).collect::<Vec<_>>().into_iter().map(|x| self.win(x, &screens).line()).collect();
        Screen { title: me.title, proc: me.proc, app: me.app, monitor: me.monitor, hwnd: id, elements, windows: others, playing: media::playing(), truncated }
    }

    fn windows(&mut self) -> Vec<Win> {
        let screens = monitors();
        self.app_windows().into_iter().map(|w| self.win(w, &screens)).collect()
    }
    fn installed(&mut self) -> Vec<String> {
        self.apps.lock().unwrap().iter().flatten().map(|a| a.0.clone()).collect()
    }
    fn pin(&mut self, w: isize) {
        self.pinned = h(w);
        if w != 0 {
            self.last = h(w);
        }
    }
    fn in_front(&mut self) -> (isize, bool) {
        let w = unsafe { GetForegroundWindow() };
        if w.is_invalid() || pid(w) == std::process::id() || SHELL.contains(&class(w).as_str()) || title(w).is_empty() {
            return (0, false);
        }
        let (x, y) = cursor();
        (w.0 as isize, unsafe { GetAncestor(WindowFromPoint(POINT { x, y }), GA_ROOT) } == w)
    }
    fn arrived(&mut self, what: &str, before: isize, waited: Duration) -> Option<isize> {
        let front = self.in_front().0;
        let low = what.trim().to_lowercase();
        if SCHEMES.iter().any(|p| low.starts_with(p)) || (crate::apps::site(what).is_some() && self.windows().iter().all(|w| crate::apps::window(what, std::slice::from_ref(w), false).is_none())) {
            // a page: the browser comes forward, or already was there
            let all = self.windows();
            let browser = |w: &&Win| BROWSERS.contains(&w.proc.to_lowercase().as_str());
            if front != 0 && front != before {
                return Some(front);
            }
            return (waited.as_millis() > 1400).then(|| all.iter().find(|w| if low.starts_with("http") || !low.contains(':') { browser(w) } else if low.starts_with("spotify") { w.proc.eq_ignore_ascii_case("spotify.exe") } else { w.hwnd == front }).map(|w| w.hwnd)).flatten();
        }
        let all = self.windows();
        match crate::apps::window(what, &all, false) {
            Some(i) => Some(all[i].hwnd),
            // an app whose window is called something else entirely
            None if waited.as_millis() > 1500 && front != 0 && front != before => Some(front),
            None => None,
        }
    }
    fn lands(&mut self, x: i32, y: i32) -> bool {
        let w = unsafe { WindowFromPoint(POINT { x, y }) };
        let root = unsafe { GetAncestor(w, GA_ROOT) };
        let mine = self.front();
        if root.is_invalid() || root == mine || pid(root) == pid(mine) {
            return true;
        }
        let c = class(root).to_lowercase();
        c == "#32768" || c.contains("popup") || c.contains("menu") || unsafe { GetAncestor(root, GA_ROOTOWNER) } == mine
    }
    fn song(&mut self, app: &str) -> Option<(String, String, bool)> {
        media::song_of(app)
    }
    fn media(&mut self, act: &str, app: &str, times: u32) -> Result<String, String> {
        match media::control(act, app, times) {
            Ok(s) => Ok(s),
            Err(media::Trouble::Said(s)) => Err(s),
            Err(media::Trouble::Missing) => {
                let k = match act { "next" => "nexttrack", "previous" => "prevtrack", "restart" => return Err("this Windows can't do that".into()), _ => "playpause" };
                self.key(k, times)?;
                Ok(String::new())
            }
        }
    }

    fn context(&mut self) -> (isize, String, String) {
        let w = self.front();
        if w.is_invalid() { Default::default() } else { (w.0 as isize, proc_name(w), title(w)) }
    }
    fn focused(&mut self) -> (String, String, bool) {
        self.named(self.uia.as_ref().and_then(|u| unsafe { u.0.GetFocusedElement() }.ok()))
    }
    fn label_at(&mut self, x: i32, y: i32) -> (String, String) {
        let (r, n, _) = self.named(self.uia.as_ref().and_then(|u| unsafe { u.0.ElementFromPoint(POINT { x, y }) }.ok()));
        (r, n)
    }

    fn picture(&mut self) -> Result<Vec<u8>, String> {
        let front = self.front();
        if !bring(front) {
            return Err("the window couldn't be brought to the front".into());
        }
        let r = rect(front);
        let (w, hh) = (r.right - r.left, r.bottom - r.top);
        if w < 2 || hh < 2 {
            return Err("there is no window to look at".into());
        }
        let shown = SHOWN_ISLAND.load(Ordering::Relaxed);
        if shown != 0 {
            let _ = unsafe { ShowWindow(h(shown), SW_HIDE) }; // keep NUBI out of its own picture
            std::thread::sleep(Duration::from_millis(60));
        }
        let mut d = Dib::new(w, hh).ok_or("couldn't take a picture")?;
        unsafe {
            let dc = GetDC(None);
            let _ = BitBlt(d.dc, 0, 0, w, hh, Some(dc), r.left, r.top, SRCCOPY | CAPTUREBLT);
            ReleaseDC(None, dc);
        }
        if shown != 0 {
            let _ = unsafe { ShowWindow(h(shown), SW_SHOWNOACTIVATE) };
        }
        let k = (1280.0 / w.max(hh) as f32).min(1.0);
        let (sw, sh) = ((w as f32 * k) as usize, (hh as f32 * k) as usize);
        let px = d.pixels();
        let mut rgb = Vec::with_capacity(sw * sh * 3);
        for y in 0..sh {
            let (y0, y1) = ((y as f32 / k) as usize, (((y + 1) as f32 / k) as usize).min(hh as usize));
            for x in 0..sw {
                let (x0, x1) = ((x as f32 / k) as usize, (((x + 1) as f32 / k) as usize).min(w as usize));
                let (mut s, mut n) = ([0u32; 3], 0);
                for yy in y0..y1.max(y0 + 1) {
                    for p in &px[yy * w as usize + x0..yy * w as usize + x1.max(x0 + 1)] {
                        (s[0], s[1], s[2], n) = (s[0] + (p >> 16 & 255), s[1] + (p >> 8 & 255), s[2] + (p & 255), n + 1);
                    }
                }
                rgb.extend(s.map(|v| (v / n.max(1)) as u8));
            }
        }
        self.shot = Some((r.left, r.top, k));
        let mut out = vec![];
        jpeg_encoder::Encoder::new(&mut out, 75).encode(&rgb, sw as u16, sh as u16, jpeg_encoder::ColorType::Rgb).map_err(|e| e.to_string())?;
        Ok(out)
    }
    fn forget_picture(&mut self) {
        self.shot = None;
    }
    fn from_picture(&self, x: i32, y: i32) -> Result<(i32, i32), String> {
        let (l, t, k) = self.shot.ok_or("x and y only work after a look with a picture")?;
        Ok((l + (x as f32 / k).round() as i32, t + (y as f32 / k).round() as i32))
    }
    fn live_point(&mut self, e: &Element) -> Result<(i32, i32), String> {
        let el = self.native.get(e.native).ok_or("that item is gone; the screen changed")?;
        let r = unsafe { el.CurrentBoundingRectangle() }.map_err(|_| "that item is gone; the screen changed")?;
        if r.right - r.left < 2 || r.bottom - r.top < 2 {
            return Err("that item isn't visible any more".into());
        }
        Ok(((r.left + r.right) / 2, (r.top + r.bottom) / 2))
    }

    fn cursor(&self) -> (i32, i32) {
        cursor()
    }
    fn modifiers_down(&self) -> bool {
        [0x10, 0x11, 0x12, 0x5B, 0x5C].into_iter().any(down)
    }
    fn ours_at(&self, x: i32, y: i32) -> bool {
        let w = unsafe { WindowFromPoint(POINT { x, y }) };
        !w.is_invalid() && pid(w) == std::process::id()
    }
    fn activate(&mut self, w: isize) -> bool {
        bring(h(w))
    }
    fn move_to(&mut self, x: i32, y: i32) {
        // between screens with a different scale, the first try can land somewhere else
        for _ in 0..3 {
            let _ = unsafe { SetCursorPos(x, y) };
            if cursor() == (x, y) {
                return;
            }
        }
        let m = |i| unsafe { GetSystemMetrics(i) };
        let (l, t, w, hh) = (m(SM_XVIRTUALSCREEN), m(SM_YVIRTUALSCREEN), m(SM_CXVIRTUALSCREEN).max(1), m(SM_CYVIRTUALSCREEN).max(1));
        let to = |v: i32, o: i32, n: i32| (((v - o) as i64 * 65536 + n as i64 / 2) / n as i64) as i32;
        let mut i = mouse(MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK, 0);
        (i.Anonymous.mi.dx, i.Anonymous.mi.dy) = (to(x, l, w), to(y, t, hh));
        let _ = send(&[i]);
    }
    fn click(&mut self, x: i32, y: i32, right: bool, double: bool) -> Result<(), String> {
        self.move_to(x, y);
        std::thread::sleep(Duration::from_millis(25));
        let (d, u) = if right { (MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP) } else { (MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP) };
        for _ in 0..if double { 2 } else { 1 } {
            send(&[mouse(d, 0), mouse(u, 0)])?;
            std::thread::sleep(Duration::from_millis(35));
        }
        Ok(())
    }
    fn type_text(&mut self, s: &str, soft: bool, stop: &Stop) -> Result<(), String> {
        let start = unsafe { GetForegroundWindow() };
        for (i, line) in s.replace("\r\n", "\n").split('\n').enumerate() {
            if i > 0 {
                self.key(if soft { "shift+enter" } else { "enter" }, 1)?;
            }
            for part in line.encode_utf16().collect::<Vec<_>>().chunks(16) {
                if stop.load(Ordering::Relaxed) {
                    return Ok(());
                }
                let now = unsafe { GetForegroundWindow() };
                if now != start && pid(now) != pid(start) {
                    return Err("another window came to the front while typing; the text is incomplete".into());
                }
                send(&part.iter().flat_map(|u| [unicode(*u, false), unicode(*u, true)]).collect::<Vec<_>>())?;
                std::thread::sleep(Duration::from_millis(6));
            }
        }
        Ok(())
    }
    fn key(&mut self, combo: &str, times: u32) -> Result<(), String> {
        let codes = combo.split('+').map(|p| vk(if p.is_empty() { "plus" } else { p }).ok_or(format!("unknown key {p:?}"))).collect::<Result<Vec<_>, _>>()?;
        if codes.contains(&0x1B) {
            OWN_ESC.store(unsafe { windows::Win32::System::SystemInformation::GetTickCount64() }, Ordering::Relaxed);
        }
        for _ in 0..times {
            send(&codes.iter().map(|c| key(*c, false)).chain(codes.iter().rev().map(|c| key(*c, true))).collect::<Vec<_>>())?;
            std::thread::sleep(Duration::from_millis(20));
        }
        Ok(())
    }
    fn scroll(&mut self, up: bool, amount: u32) -> Result<(), String> {
        for _ in 0..amount {
            send(&[mouse(MOUSEEVENTF_WHEEL, if up { 120 } else { -120 })])?;
            std::thread::sleep(Duration::from_millis(18));
        }
        Ok(())
    }

    fn open(&mut self, what: &str) -> Result<(), String> {
        let what = what.trim();
        let low = what.to_lowercase();
        if SCHEMES.iter().any(|p| low.starts_with(p)) {
            return launch(&if low.starts_with("spotify:") { what.replace(' ', "%20") } else { what.to_string() });
        }
        // already open, maybe on another screen: go there instead of starting a second one
        let all = self.windows();
        if let Some(i) = crate::apps::window(what, &all, false) {
            if bring(h(all[i].hwnd)) {
                return Ok(());
            }
        }
        for _ in 0..80 {
            if self.apps.lock().unwrap().is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let apps = self.apps.lock().unwrap().clone().unwrap_or_default();
        let names: Vec<String> = apps.iter().map(|a| a.0.clone()).collect();
        match (crate::apps::find(what, &names), crate::apps::site(what)) {
            (Some(i), _) => launch(&format!("shell:AppsFolder\\{}", apps[i].1)),
            (None, Some(url)) => launch(url),
            _ => Err(format!("no installed app called {what:?}")),
        }
    }
    fn focus(&mut self, text: &str) -> Result<(), String> {
        let all = self.windows();
        match crate::apps::window(text, &all, true).map(|i| h(all[i].hwnd)) {
            Some(w) if bring(w) => {
                self.pin(w.0 as isize);
                Ok(())
            }
            Some(w) => Err(format!("Windows didn't let me bring {:?} to the front", title(w))),
            None => Err(format!("no open window matches {text:?}")),
        }
    }
}

pub fn launch(what: &str) -> Result<(), String> {
    let (o, f) = (wide("open"), wide(what));
    let r = unsafe { ShellExecuteW(None, pw(&o), pw(&f), None, None, SW_SHOWNORMAL) };
    if r.0 as usize > 32 { Ok(()) } else { Err(format!("Windows couldn't open {what:?}")) }
}
