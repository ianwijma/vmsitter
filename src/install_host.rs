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
//!
//! The order matters: the signs, then every check that can fail without writing, then
//! a last look at the disk, and only then the first write. Only the chosen disk is
//! written to.

mod host;
mod network;

use std::fs::{self, OpenOptions};
use std::io::{Seek, SeekFrom, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::Path;
use std::thread;
use std::time::Duration;

use anyhow::{Context, Result, bail};

use crate::check::{self, Level};
use crate::disk::{Choice, Disk, System};
use crate::run::{run, run_with_input};
use crate::settings::Settings;
use crate::{desktop, installer};

const START_WORD: &str = "vmsitter.iso=1";
const MARK: &str = "/etc/vmsitter-iso";

/// Where the disk of the new host is mounted.
const TARGET: &str = "/run/vmsitter/target";
const LOG: &str = "/run/vmsitter/install.log";
/// Ours, so that `setup-disk` does not get the stick's own `/etc`.
const OVERLAY: &str = "/run/vmsitter/overlay.tar.gz";
/// Holds a `modinfo` that says nothing, for `setup-disk`.
const STUB: &str = "/run/vmsitter/stub";
const PACKAGES: &str = include_str!("../image/packages-host");

/// The label of the host's file system, which the stick's menu looks for. Only there
/// once the install is whole.
const LABEL: &str = "vmsitter-host";
/// The label while we install.
pub const UNFINISHED: &str = "vmsitter-new";
/// Labels of our own stick. A disk with one of them is never written to.
const STICK_LABELS: [&str; 2] = ["VMSITTER_ISO", "VMSITTER"];

const MIB: u64 = 1024 * 1024;
/// The start part of the disk, in MiB.
const START_MIB: u64 = 512;

const SHORT: Duration = Duration::from_secs(60);
const LONG: Duration = Duration::from_secs(30 * 60);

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

/// What tells one disk from another. Taken when the disk is offered, and again right
/// before the first write.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Seen {
    /// The kernel's name, such as `sda`.
    name: String,
    size: u64,
    model: String,
    /// The names in `/dev/disk/by-id/`, which hold the serial number.
    ids: Vec<String>,
    /// Goes up whenever a disk is plugged in.
    plugged: String,
}

impl Seen {
    pub fn of(path: &str) -> Seen {
        let real = fs::canonicalize(path).unwrap_or_else(|_| path.into());
        let name = real.file_name().unwrap_or_default().to_string_lossy();
        let sys = Path::new("/sys/class/block").join(name.as_ref());
        let read = |file: &str| {
            let text = fs::read_to_string(sys.join(file)).unwrap_or_default();
            text.trim().to_string()
        };
        let mut ids: Vec<String> = fs::read_dir("/dev/disk/by-id")
            .into_iter()
            .flatten()
            .flatten()
            .filter(|entry| fs::canonicalize(entry.path()).is_ok_and(|to| to == real))
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        ids.sort();
        Seen {
            name: name.into_owned(),
            size: read("size").parse::<u64>().unwrap_or(0) * 512,
            model: read("device/model"),
            ids,
            plugged: read("diskseq"),
        }
    }

    /// Why `now` is not the disk that was chosen, if it is not.
    fn changed(&self, now: &Seen) -> Option<&'static str> {
        if self.name.is_empty() || self.size == 0 {
            Some("it was not looked at when it was chosen")
        } else if self.name != now.name {
            Some("it has another name")
        } else if self.size != now.size {
            Some("it has another size")
        } else if self.model != now.model || self.ids != now.ids {
            Some("it has another model or serial number")
        } else if self.plugged != now.plugged {
            Some("it was unplugged, or another one was plugged in")
        } else {
            None
        }
    }
}

/// Everything that is decided before the first write.
struct Plan {
    /// `/dev/sda`
    disk: String,
    /// `sda`
    name: String,
    uefi: bool,
    size: u64,
    host_gb: u64,
    host: host::Host,
}

/// Erases `disk` and installs the host on it, with these settings.
///
/// Every value in the settings has been checked by the installer. `seen` is what the
/// disk was when it was chosen. `password` is the one for logging in with the
/// keyboard. Without one, that login is off.
pub fn install_host(
    settings: &Settings,
    disk: &Disk,
    seen: &Seen,
    password: Option<&str>,
) -> Result<()> {
    // First, before anything that writes.
    check_from_iso()?;

    let plan = checks(settings, disk, password)?;
    last_look(&plan, seen)?;

    // From here on the disk is written to.
    write(&plan).with_context(|| {
        format!(
            "the install stopped. {} is already erased, or partly. No other disk was \
             touched. Start the installer again to start over",
            plan.disk
        )
    })?;
    println!("\nThe host is installed on {}.", plan.disk);
    Ok(())
}

/// Every check that can fail. Writes to no disk.
fn checks(settings: &Settings, disk: &Disk, password: Option<&str>) -> Result<Plan> {
    println!("\nChecking this machine. Nothing is written yet...");
    for item in [check::virtualization()?, check::memory()?] {
        if matches!(item.level, Level::Stop) {
            bail!("{}. Nothing was changed", item.text);
        }
    }
    let host_gb = settings.host_disk_gb.context("no space was chosen")?;
    if !installer::spaces(disk.size)
        .iter()
        .any(|&(gb, _)| gb == host_gb)
    {
        bail!(
            "{} is too small for {host_gb} GB for the host. Nothing was changed",
            disk.path
        );
    }
    if settings.ssh_keys.is_empty() {
        bail!("no SSH keys: nobody could log in. Nothing was changed");
    }
    let uefi = Path::new("/sys/firmware/efi").is_dir();
    for file in [
        "/usr/local/bin/vmsitter",
        "/media/iso/apks/main/x86_64/APKINDEX.tar.gz",
        "/media/iso/apks/community/x86_64/APKINDEX.tar.gz",
        "/usr/share/syslinux/mbr.bin",
        "/usr/share/syslinux/gptmbr.bin",
    ] {
        if !Path::new(file).is_file() {
            bail!("the stick is not whole: {file} is missing. Nothing was changed");
        }
    }

    // `vms setup` takes a volume group of ours wherever it finds one. On another disk
    // than this one, the new host would write to that disk at its first start.
    let chosen = disk.path.rsplit('/').next().unwrap_or_default();
    let mut own = vec![disk.path.clone()];
    own.extend(
        partitions(chosen)?
            .iter()
            .map(|part| format!("/dev/{}", part.name)),
    );
    let groups = run("vgs", &["--noheadings", "-o", "vg_name,pv_name"], SHORT)
        .context("cannot look for an older VM. Nothing was changed")?;
    if let Some(other) = other_vm(&groups, &own) {
        bail!(
            "{other} holds a VM of vmsitter, and it is not on {}. The new host would use \
             that one. Take that disk out and try again. Nothing was changed",
            disk.path
        );
    }

    let cards = network::check(settings)?;
    let time_zone = match settings.time_zone.as_deref() {
        Some(zone) if !zone.is_empty() => zone.to_string(),
        _ => desktop::found_time_zone().unwrap_or_else(|| "Etc/UTC".to_string()),
    };
    installer::check_time_zone(&time_zone)?;

    let path = fs::canonicalize(&disk.path)
        .with_context(|| format!("{} is gone. Nothing was changed", disk.path))?
        .to_string_lossy()
        .into_owned();
    let name = path.rsplit('/').next().unwrap_or_default().to_string();
    Ok(Plan {
        disk: path,
        name,
        uefi,
        size: disk.size,
        host_gb,
        host: host::Host::new(settings, cards, time_zone, password)?,
    })
}

/// A disk or partition outside `own` with a volume group `vmsitter` on it.
fn other_vm(groups: &str, own: &[String]) -> Option<String> {
    groups.lines().find_map(|line| {
        let mut words = line.split_whitespace();
        let (group, place) = (words.next()?, words.next()?);
        (group == "vmsitter" && !own.iter().any(|mine| mine == place)).then(|| place.to_string())
    })
}

/// Whether another disk has the serial number of this one. Then a fixed name in
/// `/dev/disk/by-id/` can point to either of them.
pub fn shares_serial(path: &str) -> bool {
    let serial = |device: &str| {
        let name = format!("--name={device}");
        run("udevadm", &["info", "--query=property", &name], SHORT)
            .ok()?
            .lines()
            .find_map(|line| line.strip_prefix("ID_SERIAL=").map(String::from))
    };
    let Some(wanted) = serial(path) else {
        return false;
    };
    let disks = fs::read_dir("/sys/class/block").into_iter().flatten();
    disks
        .flatten()
        .filter(|entry| entry.path().join("device").exists())
        .filter(|entry| !entry.path().join("partition").exists())
        .filter(|entry| {
            serial(&format!("/dev/{}", entry.file_name().to_string_lossy())).as_ref()
                == Some(&wanted)
        })
        .count()
        > 1
}

/// Right before the first write: still the disk that was chosen, and nothing uses it.
fn last_look(plan: &Plan, seen: &Seen) -> Result<()> {
    let _ = run("udevadm", &["settle"], SHORT);
    let disk = &plan.disk;
    if let Some(why) = seen.changed(&Seen::of(disk)) {
        bail!("{disk} is not the disk that was chosen: {why}. Nothing was changed");
    }
    let system = System::read()?;
    let sys = Path::new("/sys/class/block");
    if fs::read_to_string(sys.join(&plan.name).join("ro")).map_or(true, |ro| ro.trim() != "0") {
        bail!("{disk} is read-only. Nothing was changed");
    }
    let mut names = vec![plan.name.clone()];
    names.extend(partitions(&plan.name)?.into_iter().map(|part| part.name));
    for name in names {
        let holders = fs::read_dir(sys.join(&name).join("holders"))
            .with_context(|| format!("cannot look at {name}. Nothing was changed"))?
            .next()
            .is_some();
        if system.mounted(&name)?.is_some() || system.is_swap(&name) || holders {
            bail!("{disk} is in use: {name}. Nothing was changed");
        }
        // It fails for a part without anything it knows.
        let found = run("blkid", &[&format!("/dev/{name}")], SHORT).unwrap_or_default();
        if is_stick(&found) {
            bail!("{disk} is a vmsitter stick. Nothing was changed");
        }
    }
    Ok(())
}

/// Whether what `blkid` found belongs to our own stick.
pub fn is_stick(found: &str) -> bool {
    STICK_LABELS
        .iter()
        .any(|label| found.contains(&format!("LABEL=\"{label}\"")))
}

struct Part {
    number: u64,
    /// The kernel's name, such as `sda3` or `nvme0n1p3`.
    name: String,
    size: u64,
}

/// The partitions of one disk, as the kernel has them. Never of another one.
fn partitions(disk: &str) -> Result<Vec<Part>> {
    let folder = Path::new("/sys/class/block").join(disk);
    let mut parts = Vec::new();
    for entry in fs::read_dir(&folder).with_context(|| format!("cannot look at {disk}"))? {
        let path = entry?.path();
        let number = |file: &str| {
            fs::read_to_string(path.join(file))
                .ok()
                .and_then(|text| text.trim().parse::<u64>().ok())
        };
        if let Some(partition) = number("partition") {
            parts.push(Part {
                number: partition,
                name: path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned(),
                size: number("size").unwrap_or(0) * 512,
            });
        }
    }
    parts.sort_by_key(|part| part.number);
    Ok(parts)
}

/// The partition table, as `sfdisk` reads it, and the file with the start code for
/// an old BIOS.
fn table(uefi: bool, size: u64, host_gb: u64) -> (String, Option<&'static str>) {
    let host = host_gb * 1_000_000_000 / MIB;
    if uefi {
        let table = format!(
            "label: gpt\nsize={START_MIB}MiB, type=uefi\nsize={host}MiB, type=linux\ntype=lvm\n"
        );
        (table, None)
    } else if size > u64::from(u32::MAX) * 512 {
        // An MBR cannot reach past 2 TB, so a GPT, which old BIOS starts too.
        let table = format!(
            "label: gpt\nsize={START_MIB}MiB, type=linux, attrs=\"LegacyBIOSBootable\"\n\
             size={host}MiB, type=linux\ntype=lvm\n"
        );
        (table, Some("/usr/share/syslinux/gptmbr.bin"))
    } else {
        let table = format!(
            "label: dos\nsize={START_MIB}MiB, type=83, bootable\nsize={host}MiB, type=83\ntype=8e\n"
        );
        (table, Some("/usr/share/syslinux/mbr.bin"))
    }
}

/// The host's packages, without the start loader of the other kind of firmware.
fn packages(uefi: bool) -> Vec<&'static str> {
    let others: &[&str] = if uefi {
        &["syslinux", "grub-bios"]
    } else {
        &["grub", "grub-bios", "grub-efi", "efibootmgr"]
    };
    PACKAGES
        .lines()
        .flat_map(|line| line.split('#').next().unwrap_or("").split_whitespace())
        .filter(|name| !others.contains(name))
        .collect()
}

/// Writes zeros over the first and the last MiB: partition tables, file systems,
/// LVM, RAID and swap have their marks there.
fn empty_edges(device: &str) -> Result<()> {
    let mut file = OpenOptions::new()
        .write(true)
        .open(device)
        .with_context(|| format!("cannot open {device}"))?;
    let size = file.seek(SeekFrom::End(0))?;
    let zeros = vec![0; size.min(MIB) as usize];
    for at in [0, size.saturating_sub(MIB)] {
        file.seek(SeekFrom::Start(at))?;
        file.write_all(&zeros)
            .with_context(|| format!("cannot write to {device}"))?;
    }
    file.sync_all()
        .with_context(|| format!("cannot write to {device}"))
}

/// Takes the signatures off and empties the edges. Only of the chosen disk and its
/// partitions.
fn erase(device: &str) -> Result<()> {
    run("wipefs", &["-a", "-q", device], SHORT)?;
    empty_edges(device)
}

/// Runs a shell script with its output in the log, and shows its end when it fails.
fn logged(what: &str, script: &str, args: &[&str]) -> Result<()> {
    let script = format!("{{ {script}; }} </dev/null >>{LOG} 2>&1");
    let mut all = vec!["-c", script.as_str(), "sh"];
    all.extend_from_slice(args);
    run("sh", &all, LONG).with_context(|| {
        let log = fs::read_to_string(LOG).unwrap_or_default();
        let lines: Vec<&str> = log.lines().collect();
        let end = lines[lines.len().saturating_sub(8)..].join("\n");
        format!("{what} failed. The end of {LOG}:\n{end}")
    })?;
    Ok(())
}

/// Unmounts again, also after an error.
struct Mounted(Vec<String>);

impl Mounted {
    fn mount(&mut self, args: &[&str], on: String) -> Result<()> {
        fs::create_dir_all(&on).with_context(|| format!("cannot make {on}"))?;
        let mut all = args.to_vec();
        all.push(&on);
        run("mount", &all, SHORT)?;
        self.0.push(on);
        Ok(())
    }

    fn done(&mut self) -> Result<()> {
        while let Some(place) = self.0.last() {
            let mut tries = 0;
            while let Err(error) = run("umount", &[place], SHORT) {
                tries += 1;
                if tries == 10 {
                    return Err(error);
                }
                thread::sleep(Duration::from_secs(1));
            }
            self.0.pop();
        }
        Ok(())
    }
}

impl Drop for Mounted {
    fn drop(&mut self) {
        for place in self.0.iter().rev() {
            let _ = run("umount", &["-l", place], SHORT);
        }
    }
}

/// Where the install is: on the screen, and on a serial line if there is one, for a
/// machine without a screen and for `image/test-host.py`. A port that does not answer
/// must not hold us up.
fn step(text: &str) {
    println!("{text}");
    // Linux's `O_NONBLOCK` and `O_NOCTTY`.
    if let Ok(mut port) = OpenOptions::new()
        .write(true)
        .custom_flags(0o4000 | 0o400)
        .open("/dev/ttyS0")
    {
        let _ = writeln!(port, "vmsitter installer: {text}\r");
    }
}

/// The first write is in here. Nothing calls it but [`install_host`].
fn write(plan: &Plan) -> Result<()> {
    let disk = plan.disk.as_str();
    fs::create_dir_all("/run/vmsitter").context("cannot make /run/vmsitter")?;

    step(&format!("\n1/5  Erasing {disk} and splitting it..."));
    // The partitions first, so that the label of an old host is gone right away.
    for part in partitions(&plan.name)? {
        // An extended partition only holds other ones.
        if part.size >= MIB {
            erase(&format!("/dev/{}", part.name))?;
        }
    }
    erase(disk)?;
    let (table, start_code) = table(plan.uefi, plan.size, plan.host_gb);
    run_with_input(
        "sfdisk",
        &[
            "-q",
            "--wipe",
            "always",
            "--wipe-partitions",
            "always",
            disk,
        ],
        &table,
        SHORT,
    )?;
    run("udevadm", &["settle"], SHORT)?;
    let parts = partitions(&plan.name)?;
    let numbers: Vec<u64> = parts.iter().map(|part| part.number).collect();
    if numbers != [1, 2, 3] {
        bail!("{disk} does not have the three partitions that were just made");
    }
    let [start, root, vm] = [0, 1, 2].map(|index: usize| format!("/dev/{}", parts[index].name));
    for part in [&start, &root, &vm] {
        erase(part)?;
    }

    step("2/5  Installing Alpine...");
    for module in ["ext4", "vfat", "nls_cp437", "nls_iso8859-1", "nls_utf8"] {
        let _ = run("modprobe", &[module], SHORT);
    }
    if plan.uefi {
        run("mkfs.vfat", &["-F", "32", &start], LONG)?;
    } else {
        run("mkfs.ext4", &["-q", "-F", &start], LONG)?;
    }
    run("mkfs.ext4", &["-q", "-F", "-L", UNFINISHED, &root], LONG)?;

    let mut mounted = Mounted(Vec::new());
    mounted.mount(&["-t", "ext4", &root], TARGET.to_string())?;
    if plan.uefi {
        mounted.mount(&["-t", "vfat", &start], format!("{TARGET}/boot/efi"))?;
    } else {
        mounted.mount(&["-t", "ext4", &start], format!("{TARGET}/boot"))?;
    }
    setup_disk()?;
    // `setup-disk` copies `nomodeset` from the stick's start line. A normal host
    // drives its own screen, with the firmware from our list.
    let config = if plan.uefi {
        format!("{TARGET}/etc/default/grub")
    } else {
        format!("{TARGET}/etc/update-extlinux.conf")
    };
    let text = fs::read_to_string(&config).with_context(|| format!("cannot read {config}"))?;
    fs::write(&config, text.replace("nomodeset ", ""))
        .with_context(|| format!("cannot write {config}"))?;
    if let Some(file) = start_code {
        let code = fs::read(file).with_context(|| format!("cannot read {file}"))?;
        let mut device = OpenOptions::new()
            .write(true)
            .open(disk)
            .with_context(|| format!("cannot open {disk}"))?;
        // Only the code: the table comes after it.
        device.write_all(&code[..code.len().min(440)])?;
        device.sync_all()?;
    }

    step("3/5  Installing the packages for the VM...");
    mounted.mount(&["--bind", "/dev"], format!("{TARGET}/dev"))?;
    mounted.mount(&["-t", "proc", "proc"], format!("{TARGET}/proc"))?;
    let mut args = vec![TARGET];
    args.extend(packages(plan.uefi));
    logged(
        "apk",
        "target=$1; shift; apk --root \"$target\" --repositories-file /etc/apk/repositories \
         --no-cache add \"$@\"",
        &args,
    )?;
    // The start menu of the host, without `nomodeset`.
    let menu = if plan.uefi {
        "chroot \"$1\" grub-mkconfig -o /boot/grub/grub.cfg"
    } else {
        "chroot \"$1\" update-extlinux"
    };
    logged("making the start menu", menu, &[TARGET])?;

    step("4/5  Putting in vmsitter, your settings and your keys...");
    // What `vms setup` will be told, and whether it takes the third partition.
    let _ = run("udevadm", &["settle"], SHORT);
    let fixed = match System::read()?.choose(&vm)? {
        Choice::Partition(_, fixed) => fixed,
        _ => bail!("{vm} is not a partition that `vms setup` takes"),
    };
    plan.host.write(Path::new(TARGET), &fixed)?;

    step("5/5  Finishing...");
    mounted.done()?;
    // Only now is there a host for the stick's menu to start.
    run("e2label", &[&root, LABEL], SHORT)?;
    run("sync", &[], LONG)?;
    Ok(())
}

/// Alpine's own installer, on the mounted disk, with the packages of the stick.
fn setup_disk() -> Result<()> {
    // It picks firmware for this machine with `modinfo`, and not all of that is on
    // the stick. Our list of packages has the firmware.
    fs::create_dir_all(STUB).with_context(|| format!("cannot make {STUB}"))?;
    let modinfo = format!("{STUB}/modinfo");
    fs::write(&modinfo, "#!/bin/sh\n").with_context(|| format!("cannot write {modinfo}"))?;
    fs::set_permissions(&modinfo, fs::Permissions::from_mode(0o755))?;
    // `psi=1` gives the stall stats from the first start.
    logged(
        "setup-disk",
        "mkdir -p /run/vmsitter/overlay/etc && \
         tar -C /run/vmsitter/overlay -czf \"$2\" etc && \
         PATH=\"$3:$PATH\" KERNELOPTS='quiet psi=1' setup-disk -m sys -o \"$2\" \"$1\"",
        &[TARGET, OVERLAY, STUB],
    )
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
        let refused =
            install_host(&Settings::default(), &disk, &Seen::default(), None).unwrap_err();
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

    #[test]
    fn a_disk_that_changed_is_not_the_chosen_one() {
        let seen = Seen {
            name: "sda".into(),
            size: 1000,
            model: "Rocket".into(),
            ids: vec!["ata-Rocket_1".into()],
            plugged: "3".into(),
        };
        assert_eq!(seen.changed(&seen.clone()), None);
        let others = [
            Seen {
                name: "sdb".into(),
                ..seen.clone()
            },
            Seen {
                size: 2000,
                ..seen.clone()
            },
            Seen {
                ids: vec!["ata-Rocket_2".into()],
                ..seen.clone()
            },
            Seen {
                plugged: "4".into(),
                ..seen.clone()
            },
            Seen::default(),
        ];
        for other in others {
            assert!(seen.changed(&other).is_some(), "{other:?}");
        }
        assert!(Seen::default().changed(&Seen::default()).is_some());
    }

    #[test]
    fn a_vm_on_another_disk_is_seen() {
        let own = ["/dev/sdb".to_string(), "/dev/sdb3".to_string()];
        assert_eq!(
            other_vm("  vmsitter /dev/sdb3\n  data /dev/sda1\n", &own),
            None
        );
        assert_eq!(
            other_vm("  vmsitter /dev/sda\n", &own).as_deref(),
            Some("/dev/sda")
        );
    }

    #[test]
    fn our_stick_is_known() {
        assert!(is_stick(
            "/dev/sda: LABEL=\"VMSITTER_ISO\" TYPE=\"iso9660\""
        ));
        assert!(is_stick("/dev/sda2: LABEL=\"VMSITTER\" TYPE=\"vfat\""));
        assert!(!is_stick(
            "/dev/sda2: LABEL=\"vmsitter-host\" TYPE=\"ext4\""
        ));
    }

    #[test]
    fn the_table_fits_the_firmware_and_the_size() {
        let (uefi, code) = table(true, 500_000_000_000, 32);
        assert!(uefi.starts_with("label: gpt") && code.is_none());
        assert!(uefi.contains("size=30517MiB"), "{uefi}");
        let (bios, code) = table(false, 500_000_000_000, 32);
        assert!(bios.starts_with("label: dos") && code.is_some_and(|c| c.ends_with("/mbr.bin")));
        let (large, code) = table(false, 3_000_000_000_000, 32);
        assert!(large.starts_with("label: gpt") && code.is_some_and(|c| c.ends_with("gptmbr.bin")));
    }

    #[test]
    fn the_packages_have_one_start_loader() {
        let bios = packages(false);
        assert!(bios.contains(&"syslinux") && !bios.contains(&"grub"));
        let uefi = packages(true);
        assert!(uefi.contains(&"grub-efi") && !uefi.contains(&"syslinux"));
        assert!(uefi.contains(&"linux-lts") && !uefi.iter().any(|name| name.contains('#')));
    }
}
