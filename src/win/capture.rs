//! What is behind the glass, refreshed on its own thread so the animation never waits for it.
use super::window::Dib;
use super::{class, h, pid, rect, windows};
use crate::ui::glass::Backdrop;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Storage::Xps::{PrintWindow, PRINT_WINDOW_FLAGS};
use windows::Win32::UI::WindowsAndMessaging::*;

#[derive(Clone, Copy, PartialEq, Default)]
pub enum Way {
    #[default]
    Nothing,
    /// copy the screen: our window is excluded from captures
    Screen,
    /// ask the windows underneath to draw themselves: our window stays visible in recordings
    Beneath,
}

#[derive(Clone, Copy, PartialEq, Default)]
pub struct Want {
    pub way: Way,
    /// screen rectangle, and where it sits in the canvas
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub cx: i32,
    pub cy: i32,
    pub blur: f32,
    pub every_ms: u64,
    pub island: isize,
}

#[derive(Default)]
pub struct Shared {
    want: Mutex<Want>,
    poke: Condvar,
    pub out: Mutex<Option<Arc<Backdrop>>>,
    quit: AtomicBool,
    pub took_us: std::sync::atomic::AtomicU32,
}

impl Shared {
    pub fn want(&self, w: Want) {
        let mut cur = self.want.lock().unwrap();
        // tiny changes of the area aren't worth waking up for
        let moved = (cur.way, cur.x, cur.y, cur.w, cur.h) != (w.way, w.x, w.y, w.w, w.h) || w.every_ms < cur.every_ms;
        *cur = w;
        if moved {
            self.poke.notify_one();
        }
    }
    pub fn quit(&self) {
        self.quit.store(true, Ordering::Relaxed);
        self.poke.notify_one();
    }
}

pub fn start(ready: impl Fn() + Send + 'static) -> Arc<Shared> {
    let s = Arc::new(Shared::default());
    let me = s.clone();
    std::thread::spawn(move || {
        let (mut last, mut last_want) = (vec![], Want::default());
        let mut dib: Option<Dib> = None;
        while !me.quit.load(Ordering::Relaxed) {
            let want = *me.want.lock().unwrap();
            let t = Instant::now();
            if want.way != Way::Nothing && want.w > 0 && want.h > 0 {
                if dib.as_ref().is_none_or(|d| (d.w, d.h) != (want.w, want.h)) {
                    dib = Dib::new(want.w, want.h);
                }
                if let Some(d) = &mut dib {
                    match want.way {
                        Way::Screen => screen(d, &want),
                        _ => beneath(d, &want),
                    }
                    let px = d.rgba();
                    let same = px == last && (want.x, want.y, want.cx, want.cy) == (last_want.x, last_want.y, last_want.cx, last_want.cy);
                    if !same {
                        let b = Backdrop::new(want.w as usize, want.h as usize, want.cx, want.cy, px.clone(), want.blur);
                        *me.out.lock().unwrap() = Some(Arc::new(b));
                        (last, last_want) = (px, want);
                        ready();
                    }
                }
                me.took_us.store(t.elapsed().as_micros() as u32, Ordering::Relaxed);
            }
            let rest = Duration::from_millis(want.every_ms.max(8)).saturating_sub(t.elapsed()).max(Duration::from_millis(4));
            let g = me.want.lock().unwrap();
            let _ = me.poke.wait_timeout(g, rest);
        }
    });
    s
}

fn screen(d: &mut Dib, w: &Want) {
    unsafe {
        let dc = GetDC(None);
        let _ = BitBlt(d.dc, 0, 0, w.w, w.h, Some(dc), w.x, w.y, SRCCOPY);
        ReleaseDC(None, dc);
    }
}

fn beneath(d: &mut Dib, w: &Want) {
    let me = std::process::id();
    let area = RECT { left: w.x, top: w.y, right: w.x + w.w, bottom: w.y + w.h };
    let mut stack = vec![];
    for win in windows() {
        let r = rect(win);
        let mut cloaked = 0u32;
        let _ = unsafe { DwmGetWindowAttribute(win, DWMWA_CLOAKED, &mut cloaked as *mut _ as *mut _, 4) };
        let apart = r.left >= area.right || r.right <= area.left || r.top >= area.bottom || r.bottom <= area.top;
        if win == h(w.island) || pid(win) == me || cloaked != 0 || apart {
            continue;
        }
        let ex = unsafe { GetWindowLongPtrW(win, GWL_EXSTYLE) } as u32;
        if ex & WS_EX_TRANSPARENT.0 != 0 {
            continue; // somebody else's overlay
        }
        stack.push((win, r));
        let covers = r.left <= area.left && r.top <= area.top && r.right >= area.right && r.bottom >= area.bottom;
        if (covers && ex & WS_EX_LAYERED.0 == 0) || class(win) == "Progman" || stack.len() == 5 {
            break;
        }
    }
    d.pixels().fill(0xFF20_2024);
    for (win, r) in stack.into_iter().rev() {
        let (ww, hh) = (r.right - r.left, r.bottom - r.top);
        if let Some(t) = Dib::new(ww.min(8000), hh.min(8000)) {
            unsafe {
                if [2, 0].iter().any(|f| PrintWindow(win, t.dc, PRINT_WINDOW_FLAGS(*f)).as_bool()) {
                    let _ = BitBlt(d.dc, r.left - area.left, r.top - area.top, ww, hh, Some(t.dc), 0, 0, SRCCOPY);
                }
            }
        }
    }
}
