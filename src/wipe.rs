//! `vms wipe`: shows what would be lost and a code. With the code it wipes.
//!
//! The order matters when it is cut off. Until the VM's definition is gone, nothing
//! is lost, or only snapshots. After that, `vms wipe` does it again. From the mark
//! `creating` on, the wipe is decided and `vms setup` finishes it.

use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::time::Duration;

use anyhow::{Context, Result, bail};

use crate::control::{self, VM};
use crate::lock::lock;
use crate::run::run;
use crate::settings::Settings;
use crate::{create, desktop, snapshots};

/// The code, until it is used. Its age is the file's.
const CODE: &str = "/run/vmsitter/wipe-code";
const VALID: Duration = Duration::from_secs(5 * 60);
const SHORT: Duration = Duration::from_secs(30);
const LONG: Duration = Duration::from_secs(10 * 60);

pub fn wipe(confirm: Option<&str>) -> Result<()> {
    match confirm {
        None => offer(),
        Some(code) => confirmed(code),
    }
}

/// Changes nothing.
fn offer() -> Result<()> {
    println!("A wipe deletes, for good:");
    println!("  - everything on the disk of the VM");
    let lines = snapshots::lines()?;
    if lines.is_empty() {
        println!("  - no snapshots, there are none");
    }
    for line in lines {
        println!("  - snapshot {line}");
    }
    println!("Then a fresh Ubuntu Desktop is made, with the same names and keys.");
    println!("Its login is `agent`. It takes 10 to 40 minutes.");

    let mut random = [0; 3];
    File::open("/dev/urandom")
        .and_then(|mut file| file.read_exact(&mut random))
        .context("cannot read /dev/urandom")?;
    let code: String = random.iter().map(|byte| format!("{byte:02x}")).collect();
    fs::create_dir_all("/run/vmsitter").context("cannot make /run/vmsitter")?;
    remove_code()?;
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(CODE)
        .and_then(|mut file| file.write_all(code.as_bytes()))
        .with_context(|| format!("cannot write {CODE}"))?;
    println!("\nNothing has changed. To do it, within 5 minutes:\n  vms wipe --confirm {code}");
    Ok(())
}

fn confirmed(code: &str) -> Result<()> {
    let _lock = lock()?;
    let age = fs::metadata(CODE)
        .and_then(|file| file.modified())
        .ok()
        .and_then(|made| made.elapsed().ok());
    let wanted = fs::read_to_string(CODE).unwrap_or_default();
    if wanted.is_empty() || wanted != code || age.is_none_or(|age| age > VALID) {
        bail!(
            "this code is wrong, used or older than 5 minutes. Nothing was changed. \
             Run `vms wipe` for a new one"
        );
    }
    // Once only, also when what follows fails.
    remove_code()?;

    // Everything that can fail comes before the first thing is lost.
    let settings = Settings::load()?;
    println!("Checking what the new VM needs...");
    create::ready(&settings).context("nothing was changed")?;
    // Left from a setup that was cut off, it would write to the disk we empty.
    desktop::stop_installer().context("nothing was changed")?;
    snapshots::clean_up()?;

    let defined = control::virsh(&["list", "--all", "--name"], SHORT)
        .context("nothing was changed")?
        .lines()
        .any(|name| name.trim() == VM);
    if defined {
        control::power_off()?;
        control::virsh(&["undefine", VM, "--managed-save"], SHORT)?;
    }
    println!("Wiping...");
    snapshots::delete_all()?;
    fs::write(create::CREATING, "")
        .with_context(|| format!("cannot write {}", create::CREATING))?;
    run("blkdiscard", &["-f", create::DISK], LONG)?;

    create::make_vm(&settings).context("the old VM is wiped. `vms setup` makes the new one")
}

fn remove_code() -> Result<()> {
    match fs::remove_file(CODE) {
        Err(error) if error.kind() != ErrorKind::NotFound => {
            Err(error).with_context(|| format!("cannot remove {CODE}"))
        }
        _ => Ok(()),
    }
}
