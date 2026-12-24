use std::sync::atomic::{AtomicBool, Ordering};

static ITALIAN: AtomicBool = AtomicBool::new(false);

pub fn set_italian(on: bool) {
    ITALIAN.store(on, Ordering::Relaxed);
}
pub fn italian() -> bool {
    ITALIAN.load(Ordering::Relaxed)
}
/// The Italian or the English wording, whichever Windows speaks.
pub fn tr<'a>(it: &'a str, en: &'a str) -> &'a str {
    if italian() { it } else { en }
}
