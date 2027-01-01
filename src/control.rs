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
use crate::{guard, snapshots};

/// The name of the VM in libvirt.
pub const VM: &str = "vmsitter";
/// There after `vms stop`: the VM stays off.
pub const STOPPED: &str = "/var/lib/vmsitter/stopped";
/// There after `vms disable`: vmsitter leaves the VM alone.
pub const DISABLED: &str = "/var/lib/vmsitter/disabled";

/// libvirt's own note of the process that is the VM.
const QEMU_PID: &str = "/run/libvirt/qemu/vmsitter.pid";
const LIBVIRTD_PID: &str = "/run/libvirtd.pid";

/// How long the VM gets to shut down by itself.
const SHUTDOWN_WAIT: Duration = Duration::from_secs(120);
/// How long switching it off may take.
const OFF_WAIT: Duration = Duration::from_secs(10);
const SHORT: Duration = Duration::from_secs(10);
const LONG: Duration = Duration::from_secs(30);

pub fn start() -> Result<()> {
    let _lock = lock()?;
    // A restore that was cut off leaves no disk to start from until this is done.
    snapshots::clean_up()?;
    remove(STOPPED)?;
    // A person asks for it: the guard gets its three tries back.
    guard::forget_tries();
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
    snapshots::clean_up()?;
    // No `stopped` in between: when this is cut off, the guard should start the VM.
    remove(STOPPED)?;
    guard::forget_tries();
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
    let process = qemu()?;
    if let Qemu::Stuck(pid) = process {
        bail!("{}", stuck(pid));
    }
    match state()?.as_str() {
        // A second QEMU on the same disk would destroy it.
        "shut off" if process != Qemu::Gone => {
            bail!("libvirt says the VM is off, but its process (QEMU) still runs")
        }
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
    // Nothing helps until the disk is back.
    if let Qemu::Stuck(pid) = qemu()? {
        bail!("{}", stuck(pid));
    }
    let state = state();
    match state.as_deref() {
        Ok("shut off") if gone() => return Ok(()),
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
    switch_off()
}

/// Switches the VM off without asking it: through libvirt, and if that cannot, by
/// killing QEMU. The caller holds the lock.
pub fn switch_off() -> Result<()> {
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
    wait(within, || {
        state().is_ok_and(|state| state == "shut off") && gone()
    })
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

/// The VM's process.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Qemu {
    Gone,
    Running(u32),
    /// Killed, but some of it still waits for the disk. It ends when the disk comes back.
    Stuck(u32),
}

/// Whether QEMU is gone, stuck or running, going by libvirt's note of its number.
pub fn qemu() -> Result<Qemu> {
    let text = match fs::read_to_string(QEMU_PID) {
        Ok(text) => text,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Qemu::Gone),
        Err(error) => return Err(error).with_context(|| format!("cannot read {QEMU_PID}")),
    };
    let pid = text
        .trim()
        .parse()
        .with_context(|| format!("{QEMU_PID} holds no process number"))?;
    Ok(process(pid))
}

fn gone() -> bool {
    qemu().is_ok_and(|process| process == Qemu::Gone)
}

pub fn stuck(pid: u32) -> String {
    format!(
        "the VM's process {pid} was killed but hangs on the disk. It ends when the disk comes back"
    )
}

fn process(pid: u32) -> Qemu {
    let Some((name, state)) = name_and_state(pid) else {
        return Qemu::Gone;
    };
    // An old number may belong to another program by now. The command line tells.
    let command = fs::read(format!("/proc/{pid}/cmdline")).unwrap_or_default();
    if !command.is_empty() {
        return if String::from_utf8_lossy(&command).contains(&format!("guest={VM},")) {
            Qemu::Running(pid)
        } else {
            Qemu::Gone
        };
    }
    // A process that is ending has none, so then the name has to do.
    if !name.starts_with("qemu") {
        return Qemu::Gone;
    }
    // A zombie with more threads than one: those still wait for the disk.
    if state == 'Z' {
        let threads = fs::read_dir(format!("/proc/{pid}/task")).map_or(0, Iterator::count);
        return if threads > 1 {
            Qemu::Stuck(pid)
        } else {
            Qemu::Gone
        };
    }
    // Still ending: not gone yet.
    Qemu::Running(pid)
}

/// The name and the state letter from `/proc/<pid>/stat`: `12 (a name) S ...`.
fn name_and_state(pid: u32) -> Option<(String, char)> {
    let stat = fs::read(format!("/proc/{pid}/stat")).ok()?;
    let stat = String::from_utf8_lossy(&stat);
    let (_, rest) = stat.split_once('(')?;
    let (name, rest) = rest.rsplit_once(") ")?;
    Some((name.to_owned(), rest.chars().next()?))
}

/// For when libvirt itself is stuck.
fn kill_qemu() -> Result<()> {
    let pid = match qemu()? {
        Qemu::Gone => return Ok(()),
        Qemu::Stuck(pid) => bail!("{}", stuck(pid)),
        Qemu::Running(pid) => pid,
    };
    // Be sure it is the VM: an ending process has no command line to tell.
    let command = fs::read(format!("/proc/{pid}/cmdline")).unwrap_or_default();
    if !String::from_utf8_lossy(&command).contains(&format!("guest={VM},")) {
        bail!("cannot tell that process {pid} is the VM");
    }
    run("kill", &["-9", &pid.to_string()], SHORT)?;
    if !wait(OFF_WAIT, || process(pid) == Qemu::Gone) {
        bail!("process {pid} does not die, it may be stuck on the disk");
    }
    Ok(())
}

/// For a libvirt that does not answer: kills a stuck libvirtd and restarts its
/// service. A running VM does not notice. The caller holds the lock.
pub fn repair_libvirt() -> Result<()> {
    let pid = fs::read_to_string(LIBVIRTD_PID)
        .ok()
        .and_then(|text| text.trim().parse::<u32>().ok());
    // Only libvirtd: an old number may belong to another program by now.
    let is_libvirtd =
        |pid| name_and_state(pid).is_some_and(|(name, state)| name == "libvirtd" && state != 'Z');
    if let Some(pid) = pid.filter(|pid| is_libvirtd(*pid)) {
        run("kill", &["-9", &pid.to_string()], SHORT)?;
        wait(OFF_WAIT, || !is_libvirtd(pid));
    }
    let restart = run("rc-service", &["libvirtd", "restart"], LONG);
    // The answer counts, not what the restart said. The new one needs a moment.
    let answers = || virsh(&["list", "--name"], SHORT);
    if !wait(SHORT, || answers().is_ok())
        && let Err(error) = answers()
    {
        restart.context("cannot restart libvirtd")?;
        return Err(error).context("libvirt still does not answer");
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
