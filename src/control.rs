//! Start, stop and leave the VM alone.
//!
//! `stopped` and `disabled` tell the guard to keep its hands off. It must look at them
//! and at the VM while it holds the lock, otherwise it can act between two steps here.

use std::fs::{self, File};
use std::io::ErrorKind;
use std::path::Path;
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};

use crate::lock::lock;
use crate::run::run;

/// The name of the VM in libvirt.
pub const VM: &str = "vmsitter";
/// There after `vms stop`: the VM stays off.
pub const STOPPED: &str = "/var/lib/vmsitter/stopped";
/// There after `vms disable`: vmsitter leaves the VM alone.
pub const DISABLED: &str = "/var/lib/vmsitter/disabled";

/// libvirt's own note of the process that is the VM.
const QEMU_PID: &str = "/run/libvirt/qemu/vmsitter.pid";

/// How long the VM gets to shut down by itself.
const SHUTDOWN_WAIT: Duration = Duration::from_secs(120);
/// How long switching it off may take.
const OFF_WAIT: Duration = Duration::from_secs(10);
const SHORT: Duration = Duration::from_secs(10);
const LONG: Duration = Duration::from_secs(30);

pub fn start() -> Result<()> {
    let _lock = lock()?;
    remove(STOPPED)?;
    power_on()
}

pub fn stop() -> Result<()> {
    let _lock = lock()?;
    // Before the VM goes off, otherwise the guard starts it again.
    write(STOPPED)?;
    power_off()?;
    println!("The VM is off. It stays off until `vms start`.");
    Ok(())
}

pub fn restart() -> Result<()> {
    let _lock = lock()?;
    // No `stopped` in between: when this is cut off, the guard should start the VM.
    remove(STOPPED)?;
    power_off()?;
    power_on()
}

pub fn disable() -> Result<()> {
    let _lock = lock()?;
    write(DISABLED)?;
    println!("Disabled. vmsitter leaves the VM alone until `vms enable`.");
    Ok(())
}

pub fn enable() -> Result<()> {
    let _lock = lock()?;
    remove(DISABLED)?;
    println!("Enabled. vmsitter looks after the VM again.");
    Ok(())
}

/// Runs `virsh` on the system's libvirt.
pub fn virsh(args: &[&str], limit: Duration) -> Result<String> {
    let mut all = vec!["-c", "qemu:///system"];
    all.extend_from_slice(args);
    run("virsh", &all, limit)
}

/// What libvirt calls the state, for example `running`, `paused` or `shut off`.
pub fn state() -> Result<String> {
    Ok(virsh(&["domstate", VM], SHORT)?.trim().to_owned())
}

/// The caller holds the lock.
pub fn power_on() -> Result<()> {
    match state()?.as_str() {
        "running" => println!("The VM already runs."),
        "paused" => {
            virsh(&["resume", VM], LONG)?;
            println!("The VM was paused, and runs again.");
        }
        _ => {
            println!("Starting the VM...");
            virsh(&["start", VM], Duration::from_secs(60))?;
            println!("The VM is started. It still has to boot.");
        }
    }
    Ok(())
}

/// Ends with the VM off: asks it to shut down, then switches it off.
/// The caller holds the lock.
pub fn power_off() -> Result<()> {
    let state = state();
    match state.as_deref() {
        Ok("shut off") => return Ok(()),
        // It cannot hear us.
        Ok("paused") => println!("The VM is paused, so it cannot shut down by itself."),
        _ => {
            println!("Asking the VM to shut down...");
            match ask_to_shut_down() {
                Ok(()) => {
                    println!(
                        "Waiting for the VM to shut down, at most {} seconds...",
                        SHUTDOWN_WAIT.as_secs()
                    );
                    if goes_off(SHUTDOWN_WAIT) {
                        return Ok(());
                    }
                }
                Err(error) => println!("Could not ask: {error:#}"),
            }
        }
    }

    println!("Switching the VM off...");
    let problem = match virsh(&["destroy", VM], LONG) {
        Ok(_) if goes_off(OFF_WAIT) => return Ok(()),
        Ok(_) => anyhow!("the VM is still on"),
        // It can have gone off on its own in the meantime.
        Err(_) if goes_off(Duration::ZERO) => return Ok(()),
        Err(error) => error,
    };
    println!("libvirt could not do it: {problem:#}");
    println!("Stopping the VM's process (QEMU)...");
    kill_qemu().with_context(|| format!("cannot switch the VM off: {problem:#}"))
}

/// Through the guest agent if it has one, and with the power button if that fails.
fn ask_to_shut_down() -> Result<()> {
    if virsh(&["shutdown", VM], LONG).is_err() {
        virsh(&["shutdown", VM, "--mode", "acpi"], SHORT)?;
    }
    Ok(())
}

fn goes_off(within: Duration) -> bool {
    wait(within, || state().is_ok_and(|state| state == "shut off"))
}

fn wait(within: Duration, mut done: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + within;
    loop {
        if done() {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        thread::sleep(Duration::from_secs(1));
    }
}

/// For when libvirt itself is stuck.
fn kill_qemu() -> Result<()> {
    let pid: u32 = fs::read_to_string(QEMU_PID)
        .with_context(|| format!("cannot read {QEMU_PID}"))?
        .trim()
        .parse()
        .with_context(|| format!("{QEMU_PID} holds no process number"))?;
    // An old number may belong to another program by now.
    let command = fs::read(format!("/proc/{pid}/cmdline")).unwrap_or_default();
    if !String::from_utf8_lossy(&command).contains(&format!("guest={VM},")) {
        bail!("process {pid} is not the VM");
    }
    run("kill", &["-9", &pid.to_string()], SHORT)?;
    // Gone, or only waiting for its parent to notice (an empty command line).
    let gone =
        || fs::read(format!("/proc/{pid}/cmdline")).map_or(true, |command| command.is_empty());
    if !wait(OFF_WAIT, gone) {
        bail!("process {pid} does not die, it may be stuck on the disk");
    }
    Ok(())
}

/// An empty file, on the disk before we go on.
fn write(path: &str) -> Result<()> {
    let folder = Path::new(path).parent().context("no folder")?;
    fs::create_dir_all(folder).with_context(|| format!("cannot make {}", folder.display()))?;
    File::create(path)
        .and_then(|file| file.sync_all())
        .and_then(|()| File::open(folder)?.sync_all())
        .with_context(|| format!("cannot write {path}"))
}

fn remove(path: &str) -> Result<()> {
    match fs::remove_file(path) {
        Err(error) if error.kind() != ErrorKind::NotFound => {
            Err(error).with_context(|| format!("cannot remove {path}"))
        }
        _ => Ok(()),
    }
}
