//! Windows without its animations for a moment. It slides from one virtual desktop to the next only while they are on, and that
//! slide takes everything along that is on the screen. Nothing about this is saved, so a new session has them again.
//!
//! Before they go off a note is written. As long as it exists they are ours to switch on again: when that moment is over, by the
//! guard process, or on the next start.
use crate::util::data_dir;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use windows::core::BOOL;
use windows::Win32::UI::WindowsAndMessaging::*;

/// Whether they are off because of us.
static PAUSED: AtomicBool = AtomicBool::new(false);

fn note() -> PathBuf {
    data_dir().join("animations.txt")
}
fn on() -> bool {
    let mut on = BOOL(1);
    let _ = unsafe { SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, Some(&mut on as *mut _ as _), Default::default()) };
    on.as_bool()
}
/// Neither saved nor told to anybody: whoever looks in the meantime sees it, and nobody else has to do anything.
fn switch(on: bool) -> bool {
    unsafe { SystemParametersInfoW(SPI_SETCLIENTAREAANIMATION, 0, Some(on as usize as *mut _), Default::default()) }.is_ok()
}

/// Whether whoever uses this PC wants them.
pub fn wanted() -> bool {
    on() || PAUSED.load(Relaxed)
}
/// Whether another virtual desktop is there at once, without a slide.
pub fn quiet() -> bool {
    !on()
}
/// Off with them, until `resume`. Somebody who has none keeps none.
pub fn pause() {
    if PAUSED.load(Relaxed) || !on() || std::fs::write(note(), "1").is_err() {
        return;
    }
    if switch(false) {
        PAUSED.store(true, Relaxed);
    } else {
        let _ = std::fs::remove_file(note());
    }
}
pub fn resume() {
    if PAUSED.swap(false, Relaxed) {
        restore();
    }
}
/// Put them back if somebody left them off. Safe to call at any time, from any process.
pub fn restore() {
    put_back(&note(), || switch(true));
}
fn put_back(note: &Path, switch: impl FnOnce() -> bool) {
    // Without the note it was not us. If it cannot be done now, the note stays for whoever tries next.
    if note.exists() && switch() {
        let _ = std::fs::remove_file(note);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_we_have_switched_off_comes_back() {
        let note = std::env::temp_dir().join(format!("smooth-calm-{}.txt", std::process::id()));
        let _ = std::fs::remove_file(&note);
        put_back(&note, || panic!("they were off before us"));
        std::fs::write(&note, "1").unwrap();
        put_back(&note, || false);
        assert!(note.exists(), "for the next one who tries");
        let mut done = 0;
        for _ in 0..2 {
            put_back(&note, || {
                done += 1;
                true
            });
        }
        assert!(done == 1 && !note.exists());
    }
}
