//! The job that brings the VM back.
//!
//! It watches without the lock. To act it takes the lock, looks again, and only then
//! does something. When the lock is taken, someone else is changing the VM (setup,
//! stop, restore, wipe), so it leaves the VM alone and counts silence from then.

use std::fs;
use std::io::ErrorKind;
use std::path::Path;
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};

use crate::control::{self, DISABLED, Qemu, STOPPED, VM};
use crate::settings::Settings;
use crate::{crashes, create, lock, snapshots, ssh};

/// What `vms status` shows when the guard cannot help.
const NOTE: &str = "/run/vmsitter/attention/guard";
/// When each try was, in seconds since this machine started. `/run` is empty again
/// after a restart of the machine, but not after one of our service.
const TRIES: &str = "/run/vmsitter/tries";
/// There once the VM has run since this machine started. Until then, starting it is
/// not a crash.
const SEEN: &str = "/run/vmsitter/seen-running";
const STATS: &str = "/run/vmsitter/stats.json";

const EVERY: Duration = Duration::from_secs(10);
const MOST_TRIES: usize = 3;
const WINDOW: u64 = 3600;
/// Between two tries, so that one short problem does not use up all three.
const BETWEEN_TRIES: Duration = Duration::from_secs(60);
const BETWEEN_REPAIRS: Duration = Duration::from_secs(5 * 60);
/// Minutes, when the settings do not say.
const SILENT_MINUTES: u64 = 10;
/// A VM that was just started or reset gets at least this long to answer, whatever
/// the settings say: booting can be slow, for example after a stuck disk.
const BOOT: Duration = Duration::from_secs(5 * 60);

/// A change to the VM that takes this long, such as setup or a restore.
const LONG_JOB: Duration = Duration::from_secs(60);

const SHORT: Duration = Duration::from_secs(10);
const RESET: Duration = Duration::from_secs(30);
const START: Duration = Duration::from_secs(60);

/// What there is to see.
enum Sight {
    /// `stopped` or `disabled`.
    HandsOff,
    /// Not made yet, or being made.
    NoVm,
    LibvirtSilent,
    Stuck(u32),
    /// With what libvirt says about why.
    Off(String),
    Paused,
    /// Running, or anything else that is not off.
    On(Option<u32>),
}

struct Guard {
    /// When the VM last answered or was started, as far as we know.
    alive: Instant,
    /// Started or reset, and not answered since.
    booting: bool,
    process: Option<u32>,
    /// `stats.json` from when the VM last answered.
    stats: Option<String>,
    tried: Option<Instant>,
    repaired: Option<Instant>,
    /// Since when libvirt has not answered.
    libvirt_silent: Option<Instant>,
    /// Since when the lock has been taken, in every round.
    locked: Option<Instant>,
}

pub fn run() {
    let mut guard = Guard {
        alive: Instant::now(),
        booting: false,
        process: None,
        stats: None,
        tried: None,
        repaired: None,
        libvirt_silent: None,
        locked: None,
    };
    loop {
        // Also before the first round: after a restart of the machine libvirt may
        // still be getting ready.
        thread::sleep(EVERY);
        if let Err(error) = guard.round() {
            eprintln!("guard: {error:#}");
        }
    }
}

/// For `vms start`.
pub fn forget_tries() {
    let _ = fs::remove_file(TRIES);
}

impl Guard {
    fn round(&mut self) -> Result<()> {
        // Setup, stop, restore and wipe hold the lock all the way. Not ours to
        // touch, and silence counts from when they are done. A lock held shorter
        // is a small job, such as a thaw that hangs: that says nothing about the VM.
        if lock::try_lock()?.is_none() {
            if self.locked.get_or_insert_with(Instant::now).elapsed() >= LONG_JOB {
                self.alive = Instant::now();
            }
            return Ok(());
        }
        self.locked = None;
        let sight = look()?;
        if !matches!(sight, Sight::LibvirtSilent) {
            self.libvirt_silent = None;
        }
        match sight {
            Sight::HandsOff => {
                self.alive = Instant::now();
                clear()?;
            }
            Sight::NoVm | Sight::Paused => self.alive = Instant::now(),
            Sight::LibvirtSilent => {
                self.alive = Instant::now();
                self.repair()?;
            }
            Sight::Stuck(pid) => {
                self.alive = Instant::now();
                note(&control::stuck(pid))?;
            }
            Sight::Off(why) => {
                self.alive = Instant::now();
                self.start(&why)?;
            }
            Sight::On(process) => {
                // A new process means it was just started.
                if process != self.process {
                    self.process = process;
                    self.started();
                }
                fs::write(SEEN, "").with_context(|| format!("cannot write {SEEN}"))?;
                if answers() {
                    self.alive = Instant::now();
                    self.booting = false;
                    self.stats = fs::read_to_string(STATS).ok();
                    clear()?;
                } else if self.alive.elapsed() >= self.limit() {
                    self.reset()?;
                }
            }
        }
        Ok(())
    }

    /// The VM was just started or reset.
    fn started(&mut self) {
        self.alive = Instant::now();
        self.booting = true;
    }

    /// How long it may be silent now.
    fn limit(&self) -> Duration {
        if self.booting {
            silent_limit().max(BOOT)
        } else {
            silent_limit()
        }
    }

    fn repair(&mut self) -> Result<()> {
        // One missed answer is not yet stuck.
        let since = *self.libvirt_silent.get_or_insert_with(Instant::now);
        if since.elapsed() < EVERY {
            return Ok(());
        }
        if self
            .repaired
            .is_some_and(|at| at.elapsed() < BETWEEN_REPAIRS)
        {
            return Ok(());
        }
        let Some(_lock) = lock::try_lock()? else {
            return Ok(());
        };
        if !matches!(look()?, Sight::LibvirtSilent) {
            return Ok(());
        }
        eprintln!("guard: libvirt does not answer. Restarting it...");
        self.repaired = Some(Instant::now());
        if let Err(error) = control::repair_libvirt() {
            note(&format!("libvirt does not answer: {error:#}"))?;
        }
        Ok(())
    }

    /// The VM is off and should not be.
    fn start(&mut self, why: &str) -> Result<()> {
        if self.tried.is_some_and(|at| at.elapsed() < BETWEEN_TRIES) {
            return Ok(());
        }
        let Some(_lock) = lock::try_lock()? else {
            return Ok(());
        };
        if !matches!(look()?, Sight::Off(_)) {
            return Ok(());
        }
        if control::qemu()? != Qemu::Gone {
            return note("libvirt says the VM is off, but its process (QEMU) still runs");
        }
        if !may_try()? {
            return give_up();
        }
        if !disk_ready()? {
            return Ok(());
        }
        // The first start after a restart of this machine is no crash.
        if Path::new(SEEN).exists() {
            self.save(&format!(
                "The VM was off ({why}): shut down from the inside, or its process ended"
            ));
        }
        self.count_try()?;
        eprintln!("guard: the VM is off ({why}). Starting it...");
        self.power_on()
    }

    /// The VM has been silent for too long.
    fn reset(&mut self) -> Result<()> {
        let Some(_lock) = lock::try_lock()? else {
            return Ok(());
        };
        if !matches!(look()?, Sight::On(_)) || answers() {
            self.alive = Instant::now();
            return Ok(());
        }
        if !may_try()? {
            return give_up();
        }
        let minutes = self.limit().as_secs() / 60;
        // First: a reset that hangs also blocks the picture of the screen.
        self.save(&format!(
            "The guest agent and SSH were both silent for {minutes} min"
        ));
        self.count_try()?;
        self.started();
        eprintln!("guard: the VM is silent. Resetting it...");
        match control::virsh(&["reset", VM], RESET) {
            Ok(_) => return Ok(()),
            Err(error) => eprintln!("guard: reset failed, switching it off: {error:#}"),
        }
        if let Err(error) = control::switch_off() {
            return note(&format!(
                "the VM is silent and cannot be stopped: {error:#}"
            ));
        }
        if !disk_ready()? {
            return Ok(());
        }
        self.power_on()
    }

    /// The one place that starts the VM. The caller holds the lock and saw it off.
    fn power_on(&mut self) -> Result<()> {
        self.started();
        match control::virsh(&["start", VM], START) {
            Ok(_) => {
                fs::write(SEEN, "").with_context(|| format!("cannot write {SEEN}"))?;
                Ok(())
            }
            Err(error) => note(&format!("the VM does not start: {error:#}")),
        }
    }

    /// Evidence is nice to have: without it the VM still has to come back.
    fn save(&self, reason: &str) {
        match crashes::save(reason, self.stats.as_deref()) {
            Ok(number) => eprintln!("guard: saved the evidence as crash {number}"),
            Err(error) => eprintln!("guard: cannot save the evidence: {error:#}"),
        }
    }

    /// Fails when it cannot be written: without a count there could be no end.
    fn count_try(&mut self) -> Result<()> {
        self.tried = Some(Instant::now());
        let mut tries = recent_tries()?;
        tries.push(uptime()?);
        let text: String = tries.iter().map(|time| format!("{time}\n")).collect();
        fs::write(TRIES, text).with_context(|| format!("cannot write {TRIES}"))
    }
}

/// Finishes or undoes a restore that was cut off. Without that the VM must not
/// start. The caller holds the lock.
fn disk_ready() -> Result<bool> {
    match snapshots::clean_up() {
        Ok(()) => Ok(true),
        Err(error) => {
            note(&format!(
                "the VM is not started, its disk is not ready: {error:#}"
            ))?;
            Ok(false)
        }
    }
}

fn look() -> Result<Sight> {
    if Path::new(STOPPED).exists() || Path::new(DISABLED).exists() {
        return Ok(Sight::HandsOff);
    }
    // Half a system on the disk: never start that.
    if Path::new(create::CREATING).exists() {
        return Ok(Sight::NoVm);
    }
    let said = match control::virsh(&["domstate", VM, "--reason"], SHORT) {
        Ok(said) => said,
        Err(error) => {
            // No answer, or no such VM?
            return match control::virsh(&["list", "--all", "--name"], SHORT) {
                Ok(names) if !names.lines().any(|name| name.trim() == VM) => Ok(Sight::NoVm),
                Ok(_) => Err(error),
                Err(_) => Ok(Sight::LibvirtSilent),
            };
        }
    };
    let process = control::qemu()?;
    if let Qemu::Stuck(pid) = process {
        return Ok(Sight::Stuck(pid));
    }
    // `running (booted)`
    let said = said.trim();
    let (state, why) = said.split_once(" (").unwrap_or((said, ""));
    Ok(match state {
        "shut off" => Sight::Off(why.trim_end_matches(')').to_owned()),
        // Thread 10 pauses it when the pool is full.
        "paused" => Sight::Paused,
        _ => Sight::On(match process {
            Qemu::Running(pid) => Some(pid),
            _ => None,
        }),
    })
}

/// The guest agent or SSH. SSH is only asked when the agent is silent.
fn answers() -> bool {
    let ping = r#"{"execute":"guest-ping"}"#;
    control::virsh(&["qemu-agent-command", VM, ping, "--timeout", "5"], SHORT).is_ok()
        || ssh::answers()
}

fn silent_limit() -> Duration {
    let minutes = Settings::load()
        .ok()
        .and_then(|settings| settings.silent_minutes)
        .unwrap_or(SILENT_MINUTES);
    Duration::from_secs(minutes.clamp(1, 24 * 60) * 60)
}

fn uptime() -> Result<u64> {
    fs::read_to_string("/proc/uptime")?
        .split(['.', ' '])
        .next()
        .and_then(|seconds| seconds.parse().ok())
        .context("cannot read /proc/uptime")
}

/// The tries of the last hour.
fn recent_tries() -> Result<Vec<u64>> {
    let text = match fs::read_to_string(TRIES) {
        Ok(text) => text,
        Err(error) if error.kind() == ErrorKind::NotFound => String::new(),
        Err(error) => return Err(error).with_context(|| format!("cannot read {TRIES}")),
    };
    let now = uptime()?;
    Ok(text
        .lines()
        .filter_map(|line| line.parse().ok())
        .filter(|time| now.saturating_sub(*time) < WINDOW)
        .collect())
}

fn may_try() -> Result<bool> {
    Ok(recent_tries()?.len() < MOST_TRIES)
}

fn give_up() -> Result<()> {
    note(&format!(
        "gave up after {MOST_TRIES} tries in an hour. See `vms crashes`. \
         `vms start` tries now, otherwise it tries again when the oldest try is an hour old"
    ))
}

/// One line for people. Only says so in the log when it is new.
fn note(text: &str) -> Result<()> {
    let text = format!("{}\n", text.replace(['\n', '\r'], " "));
    if fs::read_to_string(NOTE).is_ok_and(|old| old == text) {
        return Ok(());
    }
    eprint!("guard: {text}");
    let folder = Path::new(NOTE).parent().context("no folder")?;
    fs::create_dir_all(folder).with_context(|| format!("cannot make {}", folder.display()))?;
    fs::write(NOTE, text).with_context(|| format!("cannot write {NOTE}"))
}

/// The problem is over.
fn clear() -> Result<()> {
    match fs::remove_file(NOTE) {
        Err(error) if error.kind() != ErrorKind::NotFound => {
            Err(error).with_context(|| format!("cannot remove {NOTE}"))
        }
        _ => Ok(()),
    }
}
