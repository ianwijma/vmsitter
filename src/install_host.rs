//! Puts the host on the disk, after the installer's last step.
//!
//! This is the only part of the installer that writes to a disk, and it only does so
//! on a machine that was started from our ISO. Such a machine has two signs, and
//! both are needed:
//!
//! - the word `vmsitter.iso=1` on the kernel's start line
//! - the file `/etc/vmsitter-iso` in the start system
//!
//! The ISO puts them there. The host that we install gets neither.

use std::fs;
use std::path::Path;

use anyhow::{Result, bail};

use crate::disk::Disk;
use crate::settings::Settings;

const START_WORD: &str = "vmsitter.iso=1";
const MARK: &str = "/etc/vmsitter-iso";

/// Fails unless this machine was started from our ISO.
pub fn check_from_iso() -> Result<()> {
    let start_line = fs::read_to_string("/proc/cmdline").unwrap_or_default();
    if !is_from_iso(&start_line, Path::new(MARK)) {
        bail!(
            "this machine was not started from the vmsitter stick, so nothing is written \
             to a disk. To look at the steps, use `vmsitter install --try`"
        );
    }
    Ok(())
}

fn is_from_iso(start_line: &str, mark: &Path) -> bool {
    start_line.split_whitespace().any(|word| word == START_WORD) && mark.is_file()
}

/// Erases `disk` and installs the host on it, with these settings.
///
/// Every value in the settings has been checked by the installer. `password` is the
/// one for logging in with the keyboard. Without one, that login is off.
pub fn install_host(_settings: &Settings, _disk: &Disk, _password: Option<&str>) -> Result<()> {
    // First, before anything that writes.
    check_from_iso()?;
    bail!("installing the host is not built yet. Nothing was changed")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_is_written_unless_started_from_the_iso() {
        // There is no such disk, so this stays harmless if the check ever goes.
        let disk = Disk {
            path: "/dev/vmsitter-test".into(),
            size: 0,
            model: String::new(),
        };
        let refused = install_host(&Settings::default(), &disk, None).unwrap_err();
        assert!(
            refused.to_string().contains("not started from"),
            "{refused}"
        );

        // One sign is not enough.
        let here = Path::new("/proc/self/status");
        let missing = Path::new("/nonexistent/vmsitter-iso");
        assert!(is_from_iso("quiet vmsitter.iso=1", here));
        assert!(!is_from_iso("quiet vmsitter.iso=1", missing));
        assert!(!is_from_iso("quiet vmsitter.iso=10", here));
    }
}
