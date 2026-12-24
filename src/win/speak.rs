//! The voice already built into Windows.
use super::{pw, wide};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::time::Duration;
use windows::Win32::Media::Speech::*;
use windows::Win32::System::Com::*;

pub struct Mouth {
    tx: Sender<String>,
    pub speaking: Arc<AtomicBool>,
}

impl Mouth {
    pub fn new() -> Mouth {
        let (tx, rx) = channel::<String>();
        let speaking = Arc::new(AtomicBool::new(false));
        let s = speaking.clone();
        std::thread::spawn(move || unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let voice: ISpVoice = match CoCreateInstance(&SpVoice, None, CLSCTX_ALL) {
                Ok(v) => v,
                Err(e) => return super::log(&format!("no voice: {e}")),
            };
            loop {
                match rx.recv_timeout(Duration::from_millis(100)) {
                    Ok(text) => {
                        let t = wide(&text);
                        s.store(!text.is_empty(), Ordering::Relaxed);
                        let _ = voice.Speak(pw(&t), (SPF_ASYNC.0 | SPF_PURGEBEFORESPEAK.0 | SPF_IS_NOT_XML.0) as u32, None);
                    }
                    Err(RecvTimeoutError::Timeout) => {
                        if s.load(Ordering::Relaxed) && voice.WaitUntilDone(1).is_ok() {
                            let mut st = SPVOICESTATUS::default();
                            if voice.GetStatus(&mut st, std::ptr::null_mut()).is_ok() && st.dwRunningState != SPRS_IS_SPEAKING.0 as u32 {
                                std::thread::sleep(Duration::from_millis(250)); // the room's echo
                                s.store(false, Ordering::Relaxed);
                            }
                        }
                    }
                    _ => return,
                }
            }
        });
        Mouth { tx, speaking }
    }
    pub fn say(&self, s: &str) {
        self.speaking.store(true, Ordering::Relaxed);
        let _ = self.tx.send(s.into());
    }
    pub fn hush(&self) {
        if self.speaking.swap(false, Ordering::Relaxed) {
            let _ = self.tx.send(String::new());
        }
    }
}
