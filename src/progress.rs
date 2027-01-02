//! One line in `/run/vmsitter/progress` that says what setup is doing, for `vms
//! status` and the screen of the host.

use std::fs;

use crate::lock;

const PATH: &str = "/run/vmsitter/progress";

/// Removes the line when setup is done with it.
pub struct Progress;

impl Drop for Progress {
    fn drop(&mut self) {
        clear();
    }
}

/// Also by whoever takes the lock next: a setup that was killed leaves its line.
pub fn clear() {
    let _ = fs::remove_file(PATH);
}

/// For the log of setup and for the file. Call only while holding the lock.
pub fn step(text: &str) -> Progress {
    println!("{text}...");
    set(text);
    Progress
}

/// Only the file, for a number that changes often. It is nice to have, so a
/// failure is not one of setup.
pub fn set(text: &str) {
    // Whole at once: a reader must never see half a line.
    let new = format!("{PATH}.new");
    if fs::write(&new, format!("{text}\n")).is_ok() {
        let _ = fs::rename(new, PATH);
    }
}

/// The line, while something still holds the lock. A setup that was killed
/// leaves its line behind, and that one is no longer true.
pub fn read() -> Option<String> {
    let line = fs::read_to_string(PATH).ok()?;
    matches!(lock::try_lock(), Ok(None)).then(|| line.trim().to_string())
}
