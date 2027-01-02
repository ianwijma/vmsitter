//! One thing at a time: everything that changes the VM takes this lock first.

use std::fs::{self, File, TryLockError};

use anyhow::{Context, Result};

const FOLDER: &str = "/run/vmsitter";
const PATH: &str = "/run/vmsitter/lock";

/// Held until it is dropped.
#[must_use]
pub struct Lock {
    _file: File,
}

fn open() -> Result<File> {
    fs::create_dir_all(FOLDER).with_context(|| format!("cannot make {FOLDER}"))?;
    File::options()
        .create(true)
        .append(true)
        .open(PATH)
        .with_context(|| format!("cannot open {PATH}"))
}

/// The lock if it is free now. `None` means something else is changing the VM.
pub fn try_lock() -> Result<Option<Lock>> {
    let file = open()?;
    match file.try_lock() {
        Ok(()) => Ok(Some(Lock { _file: file })),
        Err(TryLockError::WouldBlock) => Ok(None),
        Err(TryLockError::Error(error)) => {
            Err(error).with_context(|| format!("cannot lock {PATH}"))
        }
    }
}

/// Waits for the lock.
///
/// Take it once, in the function of the command or job. Taking it again while
/// holding it hangs forever, also within one program.
pub fn lock() -> Result<Lock> {
    let file = open()?;
    match file.try_lock() {
        Ok(()) => {}
        Err(TryLockError::WouldBlock) => {
            eprintln!("vms: waiting for another change to the VM to finish");
            file.lock().with_context(|| format!("cannot lock {PATH}"))?;
        }
        Err(TryLockError::Error(error)) => {
            return Err(error).with_context(|| format!("cannot lock {PATH}"));
        }
    }
    crate::progress::clear();
    Ok(Lock { _file: file })
}
