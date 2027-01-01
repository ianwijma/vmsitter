//! Snapshots, and the job in the service that makes them and watches the pool.
//!
//! There are two locks. The main one (`lock()`) is for everything that changes the
//! VM. A command can hold it for minutes while it waits for libvirt, so the pool
//! check does not use it. It uses the small one here, which is only held around
//! LVM commands. Take the main one first.
//!
//! Volumes: `vm`, `snap-<number>`, and during a restore `vm-new` and `vm-old`.
//! Every `lvremove` goes through `remove`, and `vm` can never pass it.

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{ErrorKind, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant, UNIX_EPOCH};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

use crate::control::{self, DISABLED, STOPPED, VM};
use crate::lock::lock;
use crate::run::run;

const GROUP: &str = "vmsitter";
const STATE: &str = "/var/lib/vmsitter/snapshots.json";
const SMALL_LOCK: &str = "/run/vmsitter/snapshots.lock";
/// There while the file systems in the VM may be frozen.
const FROZEN: &str = "/run/vmsitter/frozen";
const ATTENTION: &str = "/run/vmsitter/attention";
/// Made by `create.rs`: the VM's definition, and the mark that its disk is half written.
const DEFINITION: &str = "/var/lib/vmsitter/vm.xml";
const CREATING: &str = "/var/lib/vmsitter/creating";

const KEEP: usize = 2;
/// Percent of the pool: from here on a second snapshot is deleted.
const FULL: f64 = 90.0;
/// Percent of the pool: from here on the last one is deleted too.
const VERY_FULL: f64 = 95.0;
/// The host's local time.
const DAILY_HOUR: u32 = 3;

const EVERY: Duration = Duration::from_secs(5);
const LVM: Duration = Duration::from_secs(60);
const SHORT: Duration = Duration::from_secs(10);
const THAW: Duration = Duration::from_secs(30);
/// A full pool holds writes for 60 seconds, and pausing waits for them.
const PAUSE_LIMIT: Duration = Duration::from_secs(90);

/// Set by the pool check, done by the other thread: pausing needs libvirt.
static PAUSE: AtomicBool = AtomicBool::new(false);

// --- What may be deleted ---

/// The number in `snap-<number>`. Only exactly that form is a snapshot.
fn number(name: &str) -> Option<u64> {
    let digits = name.strip_prefix("snap-")?;
    let number: u64 = digits.parse().ok()?;
    (number.to_string() == digits).then_some(number)
}

/// The snapshots among the volumes, the oldest first.
fn snapshots(volumes: &[String]) -> Vec<(u64, &str)> {
    let mut found: Vec<(u64, &str)> = volumes
        .iter()
        .filter_map(|name| Some((number(name)?, name.as_str())))
        .collect();
    found.sort();
    found
}

/// What a new snapshot replaces: all but the newest two.
fn replaced(volumes: &[String]) -> Vec<&str> {
    let all = snapshots(volumes);
    let extra = all.len().saturating_sub(KEEP);
    all.into_iter().take(extra).map(|(_, name)| name).collect()
}

/// What the pool check deletes now, if anything.
fn to_free(volumes: &[String], percent: f64) -> Option<&str> {
    let all = snapshots(volumes);
    let wanted = (percent >= FULL && all.len() >= 2) || percent >= VERY_FULL;
    wanted.then(|| all.first().map(|(_, name)| *name)).flatten()
}

/// Whether `lvremove` may be used on this volume. The rest of a restore only
/// goes while `vm` is there.
fn removable(name: &str, volumes: &[String]) -> bool {
    number(name).is_some() || (["vm-new", "vm-old"].contains(&name) && has(volumes, "vm"))
}

#[derive(Debug, PartialEq)]
enum Step {
    Rename(&'static str, &'static str),
    Remove(&'static str),
}

/// What puts things right after a restore that was cut off.
fn repair(volumes: &[String]) -> Vec<Step> {
    let new = has(volumes, "vm-new");
    let old = has(volumes, "vm-old");
    let mut steps = Vec::new();
    if has(volumes, "vm") {
        if new {
            steps.push(Step::Remove("vm-new"));
        }
        if old {
            steps.push(Step::Remove("vm-old"));
        }
    } else if new {
        // It is a whole copy of the snapshot, so the restore can be finished.
        steps.push(Step::Rename("vm-new", "vm"));
        if old {
            steps.push(Step::Remove("vm-old"));
        }
    } else if old {
        steps.push(Step::Rename("vm-old", "vm"));
    }
    steps
}

fn has(volumes: &[String], name: &str) -> bool {
    volumes.iter().any(|volume| volume == name)
}

// --- LVM ---

fn small_lock() -> Result<File> {
    fs::create_dir_all("/run/vmsitter").context("cannot make /run/vmsitter")?;
    let file = File::options()
        .create(true)
        .append(true)
        .open(SMALL_LOCK)
        .with_context(|| format!("cannot open {SMALL_LOCK}"))?;
    file.lock()
        .with_context(|| format!("cannot lock {SMALL_LOCK}"))?;
    Ok(file)
}

fn volumes() -> Result<Vec<String>> {
    let names = run("lvs", &["--noheadings", "-o", "lv_name", GROUP], LVM)?;
    Ok(names.split_whitespace().map(String::from).collect())
}

/// The only place that removes a volume. The caller holds the small lock.
fn remove(name: &str) -> Result<()> {
    // Looked at again, right before it goes.
    if !removable(name, &volumes()?) {
        bail!("refusing to delete the volume {name}");
    }
    run("lvremove", &["-q", "-y", &format!("{GROUP}/{name}")], LVM)?;
    if let Some(number) = number(name) {
        let mut state = State::load()?;
        state.snapshots.remove(&number);
        state.save()?;
    }
    Ok(())
}

fn rename(from: &str, to: &str) -> Result<()> {
    run("lvrename", &["-q", GROUP, from, to], LVM)?;
    Ok(())
}

fn activate(name: &str) -> Result<()> {
    run(
        "lvchange",
        &["-q", "-ay", "-K", &format!("{GROUP}/{name}")],
        LVM,
    )?;
    Ok(())
}

/// How full the pool is: its data or its bookkeeping, whichever is fuller.
fn pool_percent() -> Result<f64> {
    let line = run(
        "lvs",
        &[
            "--noheadings",
            "--separator",
            ",",
            "-o",
            "data_percent,metadata_percent",
            "vmsitter/pool",
        ],
        LVM,
    )?;
    line.trim()
        .split(',')
        .map(|value| value.trim().parse::<f64>())
        .try_fold(0.0, |most, value| value.map(|value| f64::max(most, value)))
        .with_context(|| format!("cannot tell how full the pool is from `{}`", line.trim()))
}

/// Finishes or undoes a restore that was cut off. The caller holds the lock.
pub fn clean_up() -> Result<()> {
    let _small = small_lock()?;
    let steps = repair(&volumes()?);
    for step in &steps {
        match step {
            Step::Rename(from, to) => {
                println!("A restore was cut off. Renaming {from} to {to}...");
                rename(from, to)?;
                activate(to)?;
            }
            Step::Remove(name) => remove(name)?,
        }
    }
    Ok(())
}

// --- What we remember ---

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct State {
    /// The highest number ever used. It is never used again.
    last: u64,
    /// The day of the last daily snapshot, as `2027-01-31`.
    daily: String,
    snapshots: BTreeMap<u64, Entry>,
}

#[derive(Serialize, Deserialize)]
struct Entry {
    /// Seconds since 1970.
    time: u64,
    reason: String,
}

impl State {
    fn load() -> Result<Self> {
        match fs::read_to_string(STATE) {
            Ok(text) => {
                serde_json::from_str(&text).with_context(|| format!("{STATE} is not valid"))
            }
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(error).with_context(|| format!("cannot read {STATE}")),
        }
    }

    /// Either the old or the new file is there, also after a power cut.
    fn save(&self) -> Result<()> {
        let new = format!("{STATE}.new");
        let folder = Path::new(STATE).parent().context("no folder")?;
        let write = || -> Result<()> {
            fs::create_dir_all(folder)?;
            let mut file = File::create(&new)?;
            file.write_all(&serde_json::to_vec(self)?)?;
            file.sync_all()?;
            fs::rename(&new, STATE)?;
            File::open(folder)?.sync_all()?;
            Ok(())
        };
        write().with_context(|| format!("cannot write {STATE}"))
    }
}

// --- The commands ---

pub fn list() -> Result<()> {
    let lines = lines()?;
    if lines.is_empty() {
        println!("No snapshots. Make one with `vms snapshot`.");
        return Ok(());
    }
    for line in lines {
        println!("{line}");
    }
    println!("Put one back with `vms restore <number>`.");
    Ok(())
}

/// One line for each snapshot, the oldest first.
pub fn lines() -> Result<Vec<String>> {
    let volumes = volumes()?;
    let state = State::load()?;
    snapshots(&volumes)
        .into_iter()
        .map(|(number, _)| {
            Ok(match state.snapshots.get(&number) {
                Some(entry) => {
                    let time = format!("@{}", entry.time);
                    let time = run("date", &["-d", &time, "+%Y-%m-%d %H:%M"], SHORT)?;
                    format!("{number}  {}  {}", time.trim(), entry.reason)
                }
                None => format!("{number}  time unknown"),
            })
        })
        .collect()
}

pub fn create(reason: Option<&str>) -> Result<()> {
    let _lock = lock()?;
    clean_up()?;
    make(reason.unwrap_or("by hand"))
}

/// Makes a snapshot, then deletes what it replaces. The caller holds the lock.
fn make(reason: &str) -> Result<()> {
    if Path::new(CREATING).exists() || !Path::new(DEFINITION).exists() {
        bail!("the VM is not set up (completely), so there is nothing to keep. Run `vms setup`");
    }
    // It can come from an agent, and is printed in terminals.
    let reason: String = reason
        .chars()
        .filter(|c| !c.is_control())
        .take(80)
        .collect();

    let number = {
        let _small = small_lock()?;
        let percent = pool_percent()?;
        if percent >= VERY_FULL {
            bail!(
                "the pool is {percent:.0}% full, so a snapshot would be deleted right away. \
                 Nothing was changed. Free space in the VM first (delete files, then `fstrim -a`)"
            );
        }
        let volumes = volumes()?;
        let mut state = State::load()?;
        let highest = snapshots(&volumes).last().map_or(0, |(number, _)| *number);
        let number = state.last.max(highest) + 1;
        // Saved first: a number that was tried is used up.
        state.last = number;
        state.save()?;
        number
    };

    let name = format!("snap-{number}");
    let (made, how) = frozen(|| {
        let _small = small_lock()?;
        let origin = format!("{GROUP}/vm");
        run("lvcreate", &["-q", "-s", "-pr", "-n", &name, &origin], LVM)?;
        let mut state = State::load()?;
        state.snapshots.insert(
            number,
            Entry {
                time: UNIX_EPOCH.elapsed()?.as_secs(),
                reason,
            },
        );
        state.save()
    });
    made.context("no snapshot was made. The older ones are still there")?;
    println!("Made snapshot {number}. {how}");

    // Only now that the new one is there.
    let _small = small_lock()?;
    for old in replaced(&volumes()?) {
        remove(old)?;
        // The number, as `vms snapshots` shows it.
        println!(
            "It replaces snapshot {}, which is deleted.",
            old.trim_start_matches("snap-")
        );
    }
    if pool_percent()? < FULL {
        forget("pool")?;
    }
    Ok(())
}

/// Runs `work` while the file systems in the VM are at rest, if the guest agent
/// can do that. Also returns which of the two it was.
fn frozen(work: impl FnOnce() -> Result<()>) -> (Result<()>, &'static str) {
    const AS_IS: &str = "The VM's files were NOT frozen first (no answer from the guest agent), \
                         so it is like pulling the plug at that moment.";
    match control::state().as_deref() {
        Ok("running") => {}
        Ok("shut off") => return (work(), "The VM was off, so its disk was at rest."),
        _ => return (work(), AS_IS),
    }
    let ping = r#"{"execute":"guest-ping"}"#;
    if control::virsh(&["qemu-agent-command", VM, ping, "--timeout", "5"], SHORT).is_err() {
        return (work(), AS_IS);
    }
    // Noted first: when we are cut off here, the service thaws.
    if fs::write(FROZEN, "").is_err() {
        return (work(), AS_IS);
    }
    let froze = control::virsh(&["domfsfreeze", VM], SHORT);
    let how = match froze {
        Ok(_) => "The VM wrote everything to its disk first (frozen, then thawed).",
        Err(error) => {
            println!("Could not freeze: {error:#}");
            AS_IS
        }
    };
    let done = work();
    // Also after a failed freeze: it can still happen later.
    if let Err(error) = thaw() {
        println!("Could not thaw the VM yet, the service keeps trying: {error:#}");
    }
    (done, how)
}

fn thaw() -> Result<()> {
    // A VM that is off has nothing frozen.
    if control::state()? != "shut off" {
        control::virsh(&["domfsthaw", VM], THAW)?;
    }
    fs::remove_file(FROZEN).with_context(|| format!("cannot remove {FROZEN}"))
}

pub fn restore(number: u64) -> Result<()> {
    let _lock = lock()?;
    clean_up()?;
    let name = format!("snap-{number}");
    let was_running = control::state()? != "shut off";

    // Beside the old disk, and before the VM is stopped: nothing is lost if this
    // fails. From here on the restore does not need the snapshot any more.
    {
        let _small = small_lock()?;
        if !has(&volumes()?, &name) {
            bail!("there is no snapshot {number}. `vms snapshots` shows them");
        }
        let origin = format!("{GROUP}/{name}");
        run(
            "lvcreate",
            &["-q", "-s", "-prw", "-kn", "-n", "vm-new", &origin],
            LVM,
        )?;
        activate("vm-new")?;
    }

    println!("Putting snapshot {number} back. What the VM has now is not kept.");
    control::power_off()?;
    // A saved memory image would not fit the old disk.
    let saved = control::virsh(&["dominfo", VM], SHORT)?
        .lines()
        .any(|line| line.starts_with("Managed save:") && line.ends_with("yes"));
    if saved {
        control::virsh(&["managedsave-remove", VM], SHORT)?;
    }
    {
        let _small = small_lock()?;
        // Cut off between these two, `clean_up` finishes the job.
        rename("vm", "vm-old")?;
        rename("vm-new", "vm")?;
        activate("vm")?;
        remove("vm-old")?;
    }
    println!("The disk is back as it was. The snapshot is still there.");

    if Path::new(STOPPED).exists() {
        println!("The VM stays off, because of `vms stop`. Start it with `vms start`.");
        Ok(())
    } else if Path::new(DISABLED).exists() && !was_running {
        println!("vmsitter is disabled and the VM was off, so it stays off.");
        Ok(())
    } else {
        control::power_on()
    }
}

pub fn delete(number: u64) -> Result<()> {
    let _lock = lock()?;
    let _small = small_lock()?;
    let name = format!("snap-{number}");
    if !has(&volumes()?, &name) {
        bail!("there is no snapshot {number}. `vms snapshots` shows them");
    }
    remove(&name)?;
    println!("Deleted snapshot {number}.");
    Ok(())
}

/// For a wipe, which holds the lock.
pub fn delete_all() -> Result<()> {
    let _small = small_lock()?;
    for (_, name) in snapshots(&volumes()?) {
        remove(name)?;
    }
    forget("pool")?;
    forget("snapshot")
}

// --- The job in the service ---

/// The pool check, every 5 seconds. Everything that needs libvirt or the main
/// lock runs in a second thread, so this one never waits for those.
pub fn daily() {
    thread::spawn(chores);
    let mut before = 0.0;
    let mut problem = String::new();
    loop {
        match check_pool(before) {
            Ok(percent) => {
                before = percent;
                problem.clear();
            }
            Err(error) => report(&mut problem, "pool check", &error),
        }
        thread::sleep(EVERY);
    }
}

fn check_pool(before: f64) -> Result<f64> {
    let _small = small_lock()?;
    let percent = pool_percent()?;
    let volumes = volumes()?;
    if let Some(name) = to_free(&volumes, percent) {
        remove(name)?;
        warn(
            "pool",
            &format!("Deleted {name}: the disk pool was {percent:.0}% full."),
        )?;
    } else if percent >= VERY_FULL && percent > before {
        // Only while it rises: after `vms start` it must be possible to free space.
        PAUSE.store(true, Ordering::Relaxed);
    } else {
        // What was deleted or paused stays readable, until it is over.
        let said = read("pool");
        if percent >= FULL {
            if said.is_none_or(|text| text.starts_with("The disk pool is")) {
                warn(
                    "pool",
                    &format!("The disk pool is {percent:.0}% full. Delete files in the VM."),
                )?;
            }
        } else if said.is_some_and(|text| !text.starts_with("Deleted")) {
            forget("pool")?;
        }
    }
    Ok(percent)
}

fn chores() {
    let mut problem = String::new();
    let mut failed: Option<Instant> = None;
    let mut untidy: Option<Instant> = None;
    loop {
        if PAUSE.swap(false, Ordering::Relaxed)
            && let Err(error) = pause()
        {
            let text = format!("Cannot pause the VM, and the disk pool is almost full: {error:#}");
            let _ = warn("pool", &text);
            // Again in 5 seconds: a full pool stops rising.
            PAUSE.store(true, Ordering::Relaxed);
        }
        // It takes the main lock, so a failure is not tried again at once: the
        // guard has to get a turn.
        if untidy.is_none_or(|at| at.elapsed() > Duration::from_secs(60))
            && let Err(error) = tidy()
        {
            untidy = Some(Instant::now());
            report(&mut problem, "tidying up", &error);
        }
        if failed.is_none_or(|at| at.elapsed() > Duration::from_secs(10 * 60)) {
            match daily_snapshot() {
                Ok(()) => failed = None,
                Err(error) => {
                    failed = Some(Instant::now());
                    let _ = warn("snapshot", &format!("No daily snapshot: {error:#}"));
                }
            }
        }
        thread::sleep(EVERY);
    }
}

fn pause() -> Result<()> {
    let _lock = lock()?;
    // `vms disable`: hands off.
    if Path::new(DISABLED).exists() {
        bail!("vmsitter is disabled");
    }
    if pool_percent()? < VERY_FULL {
        return Ok(());
    }
    match control::state()?.as_str() {
        "running" => {
            control::virsh(&["suspend", VM], PAUSE_LIMIT)?;
        }
        // Also when it stopped by itself, because a write failed.
        "paused" => {}
        _ => return Ok(()),
    }
    warn(
        "pool",
        "Paused the VM: the disk pool is almost full and no snapshot is left. `vms start` lets \
         it go on, then delete files in it and run `fstrim -a`. Pauses again at once? \
         `lvextend -l +100%FREE vmsitter/pool` gives the pool its spare room.",
    )
}

/// What a command that was cut off left behind.
fn tidy() -> Result<()> {
    let left = !repair(&volumes()?).is_empty();
    if !left && !Path::new(FROZEN).exists() {
        return Ok(());
    }
    // Waits until the command that is busy with it is done.
    let _lock = lock()?;
    clean_up()?;
    if Path::new(FROZEN).exists() {
        thaw()?;
    }
    Ok(())
}

fn daily_snapshot() -> Result<()> {
    let now = run("date", &["+%Y-%m-%d %H"], SHORT)?;
    let (today, hour) = now.trim().split_once(' ').context("`date` is odd")?;
    if hour.parse::<u32>()? < DAILY_HOUR || State::load()?.daily == today {
        return Ok(());
    }
    // Disabled, or not set up yet: look again later.
    if Path::new(DISABLED).exists()
        || Path::new(CREATING).exists()
        || !Path::new(DEFINITION).exists()
    {
        return Ok(());
    }

    let _lock = lock()?;
    clean_up()?;
    make("daily")?;
    forget("snapshot")?;
    let _small = small_lock()?;
    let mut state = State::load()?;
    state.daily = today.to_string();
    state.save()
}

/// Prints a problem once, not every 5 seconds.
fn report(last: &mut String, what: &str, error: &anyhow::Error) {
    let text = format!("{error:#}");
    if *last != text {
        eprintln!("vms: {what}: {text}");
        *last = text;
    }
}

fn warn(subject: &str, text: &str) -> Result<()> {
    fs::create_dir_all(ATTENTION).with_context(|| format!("cannot make {ATTENTION}"))?;
    let path = format!("{ATTENTION}/{subject}");
    fs::write(&path, format!("{text}\n")).with_context(|| format!("cannot write {path}"))
}

fn read(subject: &str) -> Option<String> {
    fs::read_to_string(format!("{ATTENTION}/{subject}")).ok()
}

fn forget(subject: &str) -> Result<()> {
    match fs::remove_file(format!("{ATTENTION}/{subject}")) {
        Err(error) if error.kind() != ErrorKind::NotFound => {
            Err(error).with_context(|| format!("cannot remove {ATTENTION}/{subject}"))
        }
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn volumes(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| name.to_string()).collect()
    }

    #[test]
    fn only_a_snapshot_is_replaced_the_oldest_first() {
        let all = volumes(&["pool", "vm", "snap-10", "snap-9", "snap-2", "lvol0_pmspare"]);
        assert_eq!(replaced(&all), ["snap-2"]);
        assert!(replaced(&volumes(&["pool", "vm", "snap-1", "snap-2"])).is_empty());
    }

    #[test]
    fn a_full_pool_costs_one_snapshot_at_a_time() {
        let two = volumes(&["pool", "vm", "snap-4", "snap-3"]);
        assert_eq!(to_free(&two, 89.9), None);
        assert_eq!(to_free(&two, 90.0), Some("snap-3"));
        let one = volumes(&["pool", "vm", "snap-4"]);
        assert_eq!(to_free(&one, 94.9), None);
        assert_eq!(to_free(&one, 95.0), Some("snap-4"));
        assert_eq!(to_free(&volumes(&["pool", "vm"]), 100.0), None);
    }

    #[test]
    fn vm_and_other_volumes_are_never_removed() {
        let all = volumes(&["pool", "vm", "snap-1"]);
        for name in [
            "vm",
            "pool",
            "snap-",
            "snap-1x",
            "snap-+1",
            "snap-01",
            "vmsitter/vm",
            "",
        ] {
            assert!(!removable(name, &all), "{name}");
        }
        assert!(removable("snap-1", &all));
        assert!(removable("vm-old", &all));
        // Without `vm`, the rest of a restore is all there is.
        let halfway = volumes(&["pool", "vm-old", "vm-new"]);
        assert!(!removable("vm-old", &halfway));
        assert!(!removable("vm-new", &halfway));
    }

    #[test]
    fn a_restore_that_was_cut_off_is_put_right() {
        use Step::{Remove, Rename};
        assert_eq!(repair(&volumes(&["vm"])), []);
        assert_eq!(repair(&volumes(&["vm", "vm-new"])), [Remove("vm-new")]);
        assert_eq!(
            repair(&volumes(&["vm-old", "vm-new"])),
            [Rename("vm-new", "vm"), Remove("vm-old")]
        );
        assert_eq!(repair(&volumes(&["vm", "vm-old"])), [Remove("vm-old")]);
        assert_eq!(repair(&volumes(&["vm-old"])), [Rename("vm-old", "vm")]);
    }
}
