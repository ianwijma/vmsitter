//! The volume group, the pool and the VM's disk.
//!
//! The pool only goes on an empty disk or partition. Next to Alpine, on the same
//! disk, `room.rs` can make such a partition in the free space, and nothing else of
//! that disk is touched. Our own finished volume group is recognised and left as it is.

mod half;
mod room;
mod table;

use std::fmt::{self, Display, Formatter};
use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Read, Seek, SeekFrom};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::Duration;

use anyhow::{Context, Result, bail};

use crate::run::run;

pub use half::clear_half_made;
pub use room::{Choice, make_partition};

const GROUP: &str = "vmsitter";
/// There while we make the pool, with the disk's name in it.
const MAKING: &str = "/var/lib/vmsitter/making-pool";
/// Smaller disks are too small for a VM with its snapshots.
const SMALLEST: u64 = 64_000_000_000;
/// How much of the start and of the end of an empty disk we look at.
const EDGE: u64 = 1024 * 1024;
/// Linux's `O_EXCL`: on a disk, opening fails while anything else holds it.
const EXCLUSIVE: i32 = 0o200;
const SHORT: Duration = Duration::from_secs(60);
const LONG: Duration = Duration::from_secs(10 * 60);

/// What the kernel says about the disks of this machine.
pub struct System {
    /// `/sys/class/block`
    sys: PathBuf,
    /// `/dev`
    dev: PathBuf,
    mountinfo: String,
    swaps: String,
}

/// A disk that setup may use.
pub struct Disk {
    pub path: String,
    pub size: u64,
    pub model: String,
}

/// For people: `/dev/sdb (1000 GB, Samsung SSD)`.
impl Display for Disk {
    fn fmt(&self, f: &mut Formatter) -> fmt::Result {
        write!(f, "{} ({} GB", self.path, self.size / 1_000_000_000)?;
        if !self.model.is_empty() {
            write!(f, ", {}", self.model)?;
        }
        write!(f, ")")
    }
}

impl System {
    pub fn read() -> Result<Self> {
        Ok(Self {
            sys: "/sys/class/block".into(),
            dev: "/dev".into(),
            mountinfo: fs::read_to_string("/proc/self/mountinfo")
                .context("cannot read what is mounted")?,
            swaps: fs::read_to_string("/proc/swaps").context("cannot read what is swap")?,
        })
    }

    /// Every disk that is empty and large enough.
    pub fn empty_disks(&self) -> Result<Vec<Disk>> {
        let mut names = Vec::new();
        for entry in fs::read_dir(&self.sys).context("cannot list the disks")? {
            names.push(entry?.file_name().to_string_lossy().into_owned());
        }
        names.sort();
        let mut disks = Vec::new();
        for name in names {
            let path = self.dev.join(&name);
            if self.refusal(&path.to_string_lossy()).is_ok() {
                disks.push(self.describe(&name));
            }
        }
        Ok(disks)
    }

    /// The disk at `path`, if setup may write to it. Otherwise why not.
    pub fn refusal(&self, path: &str) -> Result<Disk> {
        let real = fs::canonicalize(path).with_context(|| format!("there is no disk {path}"))?;
        let name = file_name(&real);
        let folder = self.sys.join(&name);
        if !folder.exists() {
            bail!("{path} is not a disk");
        }
        if folder.join("partition").exists() {
            bail!("{path} is a partition. Only a whole, empty disk can be used");
        }
        // Loop, RAM, RAID, LVM and other made-up disks have no device behind them.
        if !folder.join("device").exists() || name.starts_with("sr") {
            bail!("{path} is not a real disk");
        }

        let mut parts = vec![name.clone()];
        for entry in fs::read_dir(&folder).with_context(|| format!("cannot look at {path}"))? {
            let entry = entry?;
            if entry.path().join("partition").exists() {
                parts.push(entry.file_name().to_string_lossy().into_owned());
            }
        }
        for part in &parts {
            if let Some(place) = self.mounted(part)? {
                let system = if place == "/" {
                    ", the system disk"
                } else {
                    ""
                };
                bail!("{path} is in use: {part} is mounted on {place}{system}");
            }
            if self.is_swap(part) {
                bail!("{path} is in use: {part} is swap");
            }
            let holders = self.sys.join(part).join("holders");
            let mut holders = fs::read_dir(&holders)
                .with_context(|| format!("cannot look at {}", holders.display()))?;
            if let Some(holder) = holders.next() {
                let holder = holder?.file_name().to_string_lossy().into_owned();
                bail!("{path} is in use: {holder} (LVM, RAID or encryption) is on top of {part}");
            }
        }
        if parts.len() > 1 {
            bail!("{path} is not empty: it has partitions");
        }
        if self.number(&name, "ro")? != 0 {
            bail!("{path} is read-only");
        }
        let disk = self.describe(&name);
        if disk.size < SMALLEST {
            bail!(
                "{path} is too small: {} GB, at least {} GB is needed",
                disk.size / 1_000_000_000,
                SMALLEST / 1_000_000_000
            );
        }
        if !is_blank(&real, disk.size).with_context(|| format!("cannot use {path}"))? {
            bail!(
                "{path} is not empty: it holds a partition table, a file system, LVM, RAID, \
                 swap or other data.\nSetup never empties a disk. Choose another one"
            );
        }
        Ok(Disk {
            path: path.to_string(),
            ..disk
        })
    }

    pub fn describe(&self, name: &str) -> Disk {
        let sectors = self.number(name, "size").unwrap_or(0);
        let model = fs::read_to_string(self.sys.join(name).join("device/model"));
        Disk {
            path: self.dev.join(name).to_string_lossy().into_owned(),
            size: sectors * 512,
            model: model.unwrap_or_default().trim().to_string(),
        }
    }

    fn number(&self, name: &str, file: &str) -> Result<u64> {
        let path = self.sys.join(name).join(file);
        let text =
            fs::read_to_string(&path).with_context(|| format!("cannot read {}", path.display()))?;
        text.trim()
            .parse()
            .with_context(|| format!("{} is not a number", path.display()))
    }

    /// Where this disk or partition is mounted, if it is.
    pub fn mounted(&self, name: &str) -> Result<Option<String>> {
        Ok(self.mounted_all(name)?.into_iter().next())
    }

    /// Every place it is mounted on.
    fn mounted_all(&self, name: &str) -> Result<Vec<String>> {
        let number = fs::read_to_string(self.sys.join(name).join("dev"))
            .with_context(|| format!("cannot read the number of {name}"))?;
        let places = self.mountinfo.lines().filter_map(|line| {
            let (mount, filesystem) = line.split_once(" - ")?;
            let mut mount = mount.split_whitespace().skip(2);
            let found = mount.next()?;
            let place = mount.nth(1)?;
            // Some file systems, such as btrfs, show another number than the disk's.
            let source = filesystem.split_whitespace().nth(1)?;
            let same =
                found == number.trim() || (source.starts_with('/') && self.name_of(source) == name);
            same.then(|| place.to_string())
        });
        Ok(places.collect())
    }

    pub fn is_swap(&self, name: &str) -> bool {
        self.swaps
            .lines()
            .skip(1)
            .filter_map(|line| line.split_whitespace().next())
            .any(|swap| self.name_of(swap) == name)
    }

    /// The kernel's name for a path such as `/dev/disk/by-id/...`.
    fn name_of(&self, path: &str) -> String {
        let real = fs::canonicalize(path).unwrap_or_else(|_| path.into());
        file_name(&real)
    }
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// Whether the start and the end of the disk are all zeros. Every partition
/// table, file system, LVM, RAID and swap signature is in one of the two.
pub fn is_blank(disk: &Path, size: u64) -> Result<bool> {
    let mut file = match OpenOptions::new()
        .read(true)
        .custom_flags(EXCLUSIVE)
        .open(disk)
    {
        Ok(file) => file,
        Err(error) if error.kind() == ErrorKind::ResourceBusy => {
            bail!("something else is using it")
        }
        Err(error) => return Err(error).context("cannot open it (are you root?)"),
    };
    Ok(all_zeros(&mut file, 0)? && all_zeros(&mut file, size.saturating_sub(EDGE))?)
}

fn all_zeros(file: &mut File, from: u64) -> Result<bool> {
    let mut bytes = Vec::new();
    file.seek(SeekFrom::Start(from)).context("cannot read it")?;
    file.take(EDGE)
        .read_to_end(&mut bytes)
        .context("cannot read it")?;
    Ok(bytes.iter().all(|&byte| byte == 0))
}

/// The disk that holds our finished volume group, if there is one. Fails when
/// there is a `vmsitter` volume group that is not finished, or when making it was
/// cut off before there was one.
pub fn existing() -> Result<Option<String>> {
    if !["/sbin/vgs", "/usr/sbin/vgs"]
        .iter()
        .any(|program| Path::new(program).exists())
    {
        return Ok(None);
    }
    let groups = run("vgs", &["--noheadings", "-o", "vg_name,pv_name"], SHORT)?;
    let disks: Vec<&str> = groups
        .lines()
        .filter_map(|line| {
            let mut words = line.split_whitespace();
            (words.next()? == GROUP).then(|| words.next())?
        })
        .collect();
    // Only there when we were making the pool. Without it we never say how to
    // empty a disk: what is on it may not be ours.
    let making = fs::read_to_string(MAKING).ok();
    let disk = match disks[..] {
        [] => {
            if let Some(disk) = making.as_deref().and_then(|text| text.lines().next())
                && is_without_group(disk)?
            {
                bail!(
                    "making the pool on {disk} was cut off.\n{}",
                    start_over(disk)
                );
            }
            return Ok(None);
        }
        [disk] => disk.to_string(),
        _ => bail!(
            "there is more than one disk in a volume group named {GROUP}: {}. \
             Nothing was changed",
            disks.join(", ")
        ),
    };

    let volumes = run(
        "lvs",
        &[
            "--noheadings",
            "--separator",
            ",",
            "-o",
            "lv_name,segtype,pool_lv",
            GROUP,
        ],
        SHORT,
    )?;
    let volumes: Vec<Vec<&str>> = volumes
        .lines()
        .map(|line| line.trim().split(',').collect())
        .collect();
    let has = |wanted: [&str; 3]| volumes.iter().any(|volume| volume[..] == wanted);
    if has(["pool", "thin-pool", ""]) && has(["vm", "thin", "pool"]) {
        return Ok(Some(disk));
    }
    if making.is_none() {
        bail!(
            "there is a volume group {GROUP} on {disk} without the pool and the disk of \
             a VM. Setup did not make it, so it does not touch it"
        );
    }

    let others: Vec<&str> = volumes
        .iter()
        .filter_map(|volume| volume.first().copied())
        // `lvol0` and such are LVM's own, left when making the pool is cut off.
        .filter(|name| !["pool", "vm", ""].contains(name) && !name.starts_with("lvol"))
        .collect();
    if !others.is_empty() {
        bail!(
            "the volume group {GROUP} on {disk} is not complete, but holds {}. Setup does \
             not touch it",
            others.join(", ")
        );
    }
    bail!(
        "the volume group {GROUP} on {disk} is not finished.\n{}",
        start_over(&disk)
    )
}

/// Whether LVM knows this disk, but it is in no volume group, so it holds nothing.
fn is_without_group(disk: &str) -> Result<bool> {
    let all = run(
        "pvs",
        &["--noheadings", "--separator", ",", "-o", "pv_name,vg_name"],
        SHORT,
    )?;
    Ok(all.lines().any(|line| {
        line.trim()
            .split_once(',')
            .is_some_and(|(name, group)| name == disk && group.is_empty())
    }))
}

/// What to do when making the pool was cut off. The lines can be pasted as they
/// are, and `pvs` stops `dd` on a disk that is not LVM's.
fn start_over(disk: &str) -> String {
    format!(
        "The VM was never on it, so there is nothing to keep. To start over:\n  \
         vgremove -y {GROUP}    # \"not found\" is fine\n  \
         pvs {disk} && dd if=/dev/zero of={disk} bs=1M count=1\n  \
         vms setup\n\
         Restarted since you saw this? Run `vms setup` again first: disk names can change."
    )
}

/// Makes the volume group, the pool and the disk `vm`, unless they are there.
/// The caller holds the lock.
pub fn prepare(disk: &str) -> Result<()> {
    if let Some(found) = existing()? {
        half::forget()?;
        // Off after some restarts.
        run("vgchange", &["-q", "-ay", GROUP], LONG)?;
        println!("The disk of the VM is already there, on {found}. It is left as it is.");
        return Ok(());
    }
    // Again, right before writing: the disk can have changed while we asked.
    let system = System::read()?;
    let disk = match system.choose(disk)? {
        Choice::Disk(found) | Choice::Partition(found, _) => found.path,
        // Setup makes the partition before it comes here.
        Choice::Room(_) => bail!("{disk} has no partition for the VM. Nothing was changed"),
    };

    println!("Making the pool and the disk of the VM on {disk}...");
    // The real name, as LVM shows it.
    let disk = fs::canonicalize(&disk)
        .with_context(|| format!("there is no disk {disk}"))?
        .to_string_lossy()
        .into_owned();
    fs::create_dir_all("/var/lib/vmsitter").context("cannot make /var/lib/vmsitter")?;
    // Before the first LVM command: what a cut leaves can be told apart by this.
    let name = file_name(Path::new(&disk));
    let mark = half::Mark {
        disk: disk.clone(),
        fixed: system.fixed_name(&name).unwrap_or_default(),
        number: half::new_number()?,
        sectors: system.number(&name, "size")?,
        clearing: false,
    };
    mark.write()?;
    // Never forced: these refuse by themselves when they find a signature.
    run(
        "pvcreate",
        &["-q", "--uuid", &mark.number, "--norestorefile", &disk],
        LONG,
    )?;
    make(&disk).with_context(|| format!("the pool is not finished.\n{}", start_over(&disk)))?;
    half::forget()
}

fn make(disk: &str) -> Result<()> {
    run("vgcreate", &["-q", GROUP, disk], LONG)?;

    // 64 KB blocks, 2 GB to keep track of them, 5% spare.
    let pool = [
        "-q",
        "--type",
        "thin-pool",
        "--chunksize",
        "64k",
        "--poolmetadatasize",
        "2g",
        "--extents",
        "95%FREE",
        "--name",
        "pool",
        GROUP,
    ];
    make_volume("vmsitter/pool", "thin-pool", &pool)?;

    // The VM sees all of the pool, and only uses what it fills.
    let size = run(
        "lvs",
        &[
            "--noheadings",
            "--units",
            "b",
            "--nosuffix",
            "-o",
            "lv_size",
            "vmsitter/pool",
        ],
        SHORT,
    )?;
    let size = format!("{}b", size.trim());
    let vm = [
        "-q",
        "--virtualsize",
        &size,
        "--thin",
        "--name",
        "vm",
        "vmsitter/pool",
    ];
    make_volume("vmsitter/vm", "thin", &vm)
}

/// Makes the volume `name`, which is of this `kind`. Only for the group that `make`
/// made a moment ago: what is half made is deleted, and nothing can be on it yet.
///
/// On Alpine this can fail with "manual repair required" or "failed to activate",
/// because the name of the new disk is not there yet. More so on a busy machine.
fn make_volume(name: &str, kind: &str, lvcreate: &[&str]) -> Result<()> {
    let mut tries = 1;
    while let Err(error) = run("lvcreate", lvcreate, LONG) {
        if tries == 5 {
            return Err(error);
        }
        tries += 1;
        println!("Making {name} did not work yet: {error:#}\nTrying again...");
        thread::sleep(Duration::from_secs(5));
        // Often it is there, and only has to be switched on.
        if run("vgchange", &["-q", "-ay", GROUP], LONG).is_ok() && is_on(name, kind) {
            break;
        }
        let _ = run("lvremove", &["-q", "-y", name], LONG);
    }
    Ok(())
}

fn is_on(name: &str, kind: &str) -> bool {
    run(
        "lvs",
        &[
            "--noheadings",
            "--separator",
            ",",
            "-o",
            "segtype,lv_active",
            name,
        ],
        SHORT,
    )
    .is_ok_and(|answer| answer.trim() == format!("{kind},active"))
}

#[cfg(test)]
pub(super) mod tests {
    use std::io::Write;
    use std::os::unix::fs::symlink;

    use super::*;

    /// A made-up machine with one disk, `sda`, whose "device" is a sparse file.
    pub(crate) struct Fake {
        folder: PathBuf,
        pub(crate) system: System,
    }

    impl Fake {
        pub(crate) fn new(name: &str) -> Self {
            let folder =
                std::env::temp_dir().join(format!("vmsitter-disk-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&folder);
            let sys = folder.join("sys");
            let dev = folder.join("dev");
            fs::create_dir_all(&dev).unwrap();
            fs::create_dir_all(sys.join("sda/holders")).unwrap();
            fs::create_dir_all(sys.join("sda/device")).unwrap();
            let size = 80_000_000_000u64;
            File::create(dev.join("sda"))
                .unwrap()
                .set_len(size)
                .unwrap();
            fs::write(sys.join("sda/size"), format!("{}\n", size / 512)).unwrap();
            fs::write(sys.join("sda/ro"), "0\n").unwrap();
            fs::write(sys.join("sda/dev"), "8:0\n").unwrap();
            let system = System {
                sys,
                dev,
                mountinfo: String::new(),
                swaps: "Filename Type Size Used Priority\n".into(),
            };
            Self { folder, system }
        }

        fn refusal(&self) -> String {
            let path = self.system.dev.join("sda");
            match self.system.refusal(&path.to_string_lossy()) {
                Ok(_) => String::new(),
                Err(error) => format!("{error:#}"),
            }
        }

        fn partition(&self) {
            let part = self.system.sys.join("sda/sda1");
            fs::create_dir_all(part.join("holders")).unwrap();
            fs::write(part.join("partition"), "1\n").unwrap();
            fs::write(part.join("dev"), "8:1\n").unwrap();
            symlink(&part, self.system.sys.join("sda1")).unwrap();
            File::create(self.system.dev.join("sda1")).unwrap();
        }

        pub(crate) fn write_at(&self, at: u64) {
            let path = self.system.dev.join("sda");
            let mut file = OpenOptions::new().write(true).open(path).unwrap();
            file.seek(SeekFrom::Start(at)).unwrap();
            file.write_all(b"data").unwrap();
        }
    }

    impl Drop for Fake {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.folder);
        }
    }

    #[test]
    fn an_empty_disk_is_taken() {
        let fake = Fake::new("empty");
        assert_eq!(fake.refusal(), "");
        assert_eq!(fake.system.empty_disks().unwrap().len(), 1);
    }

    #[test]
    fn a_disk_with_data_is_refused() {
        for (name, at) in [("start", 1080), ("end", 80_000_000_000 - 4096)] {
            let fake = Fake::new(name);
            fake.write_at(at);
            assert!(fake.refusal().contains("not empty"), "{name}");
            assert!(fake.system.empty_disks().unwrap().is_empty());
        }
    }

    #[test]
    fn a_disk_in_use_is_refused() {
        let mut fake = Fake::new("mounted");
        fake.system.mountinfo = "22 1 8:0 / /data rw - ext4 /dev/none rw\n".into();
        assert!(fake.refusal().contains("mounted on /data"));

        let mut fake = Fake::new("system");
        fake.partition();
        fake.system.mountinfo = "22 1 8:1 / / rw - ext4 /dev/none rw\n".into();
        assert!(fake.refusal().contains("system disk"));

        // btrfs: another number, found by the name.
        let mut fake = Fake::new("btrfs");
        let source = fake.system.dev.join("sda");
        fake.system.mountinfo = format!("22 1 0:30 / /b rw - btrfs {} rw\n", source.display());
        assert!(fake.refusal().contains("mounted on /b"));

        let mut fake = Fake::new("swap");
        let source = fake.system.dev.join("sda");
        fake.system.swaps += &format!("{} partition 1 0 -2\n", source.display());
        assert!(fake.refusal().contains("is swap"));

        let fake = Fake::new("holder");
        fs::create_dir(fake.system.sys.join("sda/holders/dm-0")).unwrap();
        assert!(fake.refusal().contains("dm-0"));
    }

    #[test]
    fn only_a_whole_real_disk_is_taken() {
        let fake = Fake::new("partitions");
        fake.partition();
        assert!(fake.refusal().contains("has partitions"));
        let part = fake.system.dev.join("sda1");
        let error = fake.system.refusal(&part.to_string_lossy()).err().unwrap();
        assert!(error.to_string().contains("is a partition"));

        let fake = Fake::new("made-up");
        fs::remove_dir(fake.system.sys.join("sda/device")).unwrap();
        assert!(fake.refusal().contains("not a real disk"));

        let fake = Fake::new("small");
        fs::write(fake.system.sys.join("sda/size"), "2048\n").unwrap();
        assert!(fake.refusal().contains("too small"));

        let fake = Fake::new("read-only");
        fs::write(fake.system.sys.join("sda/ro"), "1\n").unwrap();
        assert!(fake.refusal().contains("read-only"));
    }
}
