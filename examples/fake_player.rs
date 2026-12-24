//! A pretend Spotify for tests on a real Windows: real media controls, a Ctrl+K search that needs a moment, and a log.
//! Rename it to Spotify.exe. It writes what happens to %TEMP%\player.txt.
#![cfg_attr(windows, windows_subsystem = "windows")]
#[cfg(not(windows))]
fn main() {}

#[cfg(windows)]
fn main() -> windows::core::Result<()> {
    player::run()
}

#[cfg(windows)]
mod player {
    use std::cell::RefCell;
    use std::io::Write;
    use std::time::{Duration, Instant};
    use windows::core::{factory, w, HSTRING};
    use windows::Foundation::TypedEventHandler;
    use windows::Media::*;
    use windows::Win32::Foundation::*;
    use windows::Win32::System::Com::*;
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::System::WinRT::ISystemMediaTransportControlsInterop;
    use windows::Win32::UI::Input::KeyboardAndMouse::*;
    use windows::Win32::UI::WindowsAndMessaging::*;

    const SONGS: [(&str, &str); 3] = [("Innuendo", "Queen"), ("Bohemian Rhapsody", "Queen"), ("Radio Ga Ga", "Queen")];
    struct Me {
        media: Option<SystemMediaTransportControls>,
        at: usize,
        song: (String, String),
        playing: bool,
        box_open: bool,
        text: String,
        typed: Instant,
    }
    thread_local! {
        static ME: RefCell<Me> = RefCell::new(Me { media: None, at: 0, song: (SONGS[0].0.into(), SONGS[0].1.into()), playing: true, box_open: false, text: String::new(), typed: Instant::now() });
    }
    fn log(s: &str) {
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(std::env::temp_dir().join("player.txt")) {
            let _ = writeln!(f, "{s}");
        }
    }
    fn show(w: HWND, m: &Me) {
        if let Some(c) = &m.media {
            let go = || -> windows::core::Result<()> {
                let d = c.DisplayUpdater()?;
                d.SetType(MediaPlaybackType::Music)?;
                d.MusicProperties()?.SetTitle(&HSTRING::from(&m.song.0))?;
                d.MusicProperties()?.SetArtist(&HSTRING::from(&m.song.1))?;
                d.Update()?;
                c.SetPlaybackStatus(if m.playing { MediaPlaybackStatus::Playing } else { MediaPlaybackStatus::Paused })
            };
            if let Err(e) = go() { log(&format!("media: {e}")) }
        }
        let title = if m.playing { format!("{} - {}", m.song.1, m.song.0) } else { "Spotify Premium".into() };
        let _ = unsafe { SetWindowTextW(w, &HSTRING::from(title)) };
        log(&format!("{} {} - {}", if m.playing { "PLAYING" } else { "PAUSED" }, m.song.0, m.song.1));
    }
    unsafe extern "system" fn wndproc(w: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        match msg {
            WM_APP => ME.with(|m| {
                let mut m = m.borrow_mut();
                let b = SystemMediaTransportControlsButton(wp.0 as i32);
                log(&format!("button {}", b.0));
                match b {
                    SystemMediaTransportControlsButton::Next => m.at += 1,
                    SystemMediaTransportControlsButton::Previous => m.at += SONGS.len() - 1,
                    SystemMediaTransportControlsButton::Play => m.playing = true,
                    SystemMediaTransportControlsButton::Pause => m.playing = false,
                    _ => return,
                }
                if matches!(b, SystemMediaTransportControlsButton::Next | SystemMediaTransportControlsButton::Previous) {
                    let s = SONGS[m.at % SONGS.len()];
                    m.song = (s.0.into(), s.1.into());
                    m.playing = true;
                }
                show(w, &m);
            }),
            WM_KEYDOWN => ME.with(|m| {
                let mut m = m.borrow_mut();
                let ctrl = GetKeyState(VK_CONTROL.0 as i32) < 0;
                if ctrl && wp.0 == 'K' as usize {
                    (m.box_open, m.typed) = (true, Instant::now());
                    m.text.clear();
                    log("search opened");
                } else if ctrl && wp.0 == 'A' as usize {
                    m.text.clear();
                } else if wp.0 == VK_RETURN.0 as usize && m.box_open {
                    if m.typed.elapsed() < Duration::from_millis(900) {
                        return log("enter too early: no results yet");
                    }
                    log(&format!("search {}", m.text));
                    m.box_open = false;
                    if m.text.contains("supreme") {
                        (m.song, m.playing) = (("SIRI (feat. Lazza)".into(), "thasup".into()), true);
                        show(w, &m);
                    }
                }
            }),
            WM_CHAR => ME.with(|m| {
                let mut m = m.borrow_mut();
                if let Some(c) = char::from_u32(wp.0 as u32).filter(|c| !c.is_control()) {
                    if m.box_open { m.text.push(c); m.typed = Instant::now() } else { log(&format!("stray character {c}")) }
                }
            }),
            WM_DESTROY => PostQuitMessage(0),
            _ => return DefWindowProcW(w, msg, wp, lp),
        }
        LRESULT(0)
    }
    pub fn run() -> windows::core::Result<()> {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let inst = GetModuleHandleW(None)?;
            RegisterClassExW(&WNDCLASSEXW { cbSize: size_of::<WNDCLASSEXW>() as u32, lpfnWndProc: Some(wndproc), hInstance: inst.into(), lpszClassName: w!("Chrome_WidgetWin_1"), ..Default::default() });
            let hwnd = CreateWindowExW(WINDOW_EX_STYLE(0), w!("Chrome_WidgetWin_1"), w!("Spotify"), WS_OVERLAPPEDWINDOW | WS_VISIBLE, 60, 60, 700, 450, None, None, Some(inst.into()), None)?;
            let c: SystemMediaTransportControls = factory::<SystemMediaTransportControls, ISystemMediaTransportControlsInterop>()?.GetForWindow(hwnd)?;
            for r in [c.SetIsEnabled(true), c.SetIsPlayEnabled(true), c.SetIsPauseEnabled(true), c.SetIsNextEnabled(true), c.SetIsPreviousEnabled(true)] { r?; }
            let h = hwnd.0 as isize;
            c.ButtonPressed(&TypedEventHandler::new(move |_, a: windows::core::Ref<SystemMediaTransportControlsButtonPressedEventArgs>| {
                if let Some(a) = a.as_ref() { let _ = PostMessageW(Some(HWND(h as *mut _)), WM_APP, WPARAM(a.Button()?.0 as usize), LPARAM(0)); }
                Ok(())
            }))?;
            ME.with(|m| { let mut m = m.borrow_mut(); m.media = Some(c); show(hwnd, &m) });
            let mut msg = MSG::default();
            while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            Ok(())
        }
    }
}
