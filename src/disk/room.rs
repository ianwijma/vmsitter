//! A part of a disk for the VM: an empty partition, or free room next to Alpine.
//!
//! Free room is only the space behind the last partition, on the disk that Alpine
//! runs from. Making a partition there must leave every other entry as it was.

use std::fmt::{self, Display, Formatter};
use std::fs::{self, File};
use std::path::Path;

use anyhow::{Context, Result, bail};

use super::table::{Entry, Kind, Table};
use super::{Disk, EDGE, SHORT, SMALLEST, System, all_zeros, file_name, is_blank};
use crate::run::{run, run_with_input};

/// The table of a disk as it was before we added a partition.
const BEFORE: &str = "/var/lib/vmsitter/partitions-before.txt";
/// A fixed name: it stays when the disks get other names at the next start.
pub(super) const BY_UUID: &str = "/dev/disk/by-partuuid/";
/// Partitions start and end on a whole MiB.
const ALIGN: u64 = 1024 * 1024;
const MBR_LVM: &str = "8e";
const GPT_LVM: &str = "e6d6d379-f507-44c2-a23c-238f2a3df928";

/// What setup can put the VM's disk on.
pub enum Choice {
    /// A whole, empty disk.
    Disk(Disk),
    /// An empty partition, and its fixed name.
    Partition(Disk, String),
    /// Free space at the end of the disk that Alpine is on.
    Room(Room),
}

/// For people.
impl Display for Choice {
    fn fmt(&self, f: &mut Formatter) -> fmt::Result {
        match self {
            Choice::Disk(disk) => write!(f, "empty disk {disk}"),
            Choice::Partition(part, _) => write!(f, "empty partition {part}"),
            Choice::Room(room) => write!(f, "{room}"),
        }
    }
}

/// Free space behind the last partition.
pub struct Room {
    /// The whole disk, with the path that was asked for.
    pub disk: Disk,
    name: String,
    /// The table as it was when we looked.
    table: Table,
    /// In sectors of the disk.
    start: u64,
    sectors: u64,
}

impl Room {
    pub fn size(&self) -> u64 {
        self.sectors * self.table.sector
    }

    /// What `sfdisk --append` reads.
    fn line(&self) -> String {
        let kind = match self.table.kind {
            Kind::Mbr => format!("type={MBR_LVM}"),
            Kind::Gpt => format!("type={GPT_LVM}, name=vmsitter"),
        };
        format!("start={}, size={}, {kind}\n", self.start, self.sectors)
    }
}

impl Display for Room {
    fn fmt(&self, f: &mut Formatter) -> fmt::Result {
        let gb = self.size() / 1_000_000_000;
        write!(
            f,
            "{gb} GB free on {}, next to Alpine, which stays",
            self.disk
        )
    }
}

/// A new partition.
pub struct Made {
    /// `/dev/sda3`, or nothing when the kernel only sees it after a restart.
    pub path: Option<String>,
    pub fixed: String,
}

impl System {
    /// What setup can do with `path`. Otherwise why not.
    pub fn choose(&self, path: &str) -> Result<Choice> {
        if let Some(uuid) = path.strip_prefix(BY_UUID) {
            let name = self.find_partition(uuid)?;
            let part = self.empty_partition(&self.dev.join(&name).to_string_lossy(), &name)?;
            return Ok(Choice::Partition(part, path.to_string()));
        }
        let real = fs::canonicalize(path).with_context(|| format!("there is no disk {path}"))?;
        let name = file_name(&real);
        let folder = self.sys.join(&name);
        if folder.join("partition").exists() {
            let part = self.empty_partition(path, &name)?;
            let fixed = self.fixed_name(&name).unwrap_or_else(|| path.to_string());
            return Ok(Choice::Partition(part, fixed));
        }
        if folder.exists() && self.has_alpine(&name)? {
            return Ok(Choice::Room(self.room(path, &name)?));
        }
        Ok(Choice::Disk(self.refusal(path)?))
    }

    /// Everything setup could use: empty disks first, then empty partitions, then
    /// room next to Alpine. And why Alpine's own disk has no room, when it has none.
    pub fn choices(&self) -> Result<(Vec<Choice>, Option<String>)> {
        let mut choices: Vec<Choice> = self.empty_disks()?.into_iter().map(Choice::Disk).collect();
        let mut rooms = Vec::new();
        let mut why = None;
        for name in self.whole_disks()? {
            for part in self.partitions(&name)? {
                let path = self.dev.join(&part).to_string_lossy().into_owned();
                if let Ok(choice @ Choice::Partition(..)) = self.choose(&path) {
                    choices.push(choice);
                }
            }
            if self.has_alpine(&name)? {
                let path = self.dev.join(&name).to_string_lossy().into_owned();
                match self.room(&path, &name) {
                    Ok(room) => rooms.push(Choice::Room(room)),
                    Err(error) => why = Some(format!("{error:#}")),
                }
            }
        }
        choices.extend(rooms);
        Ok((choices, why))
    }

    fn whole_disks(&self) -> Result<Vec<String>> {
        let mut names = Vec::new();
        for entry in fs::read_dir(&self.sys).context("cannot list the disks")? {
            let name = entry?.file_name().to_string_lossy().into_owned();
            let folder = self.sys.join(&name);
            if !folder.join("partition").exists()
                && folder.join("device").exists()
                && !name.starts_with("sr")
            {
                names.push(name);
            }
        }
        names.sort();
        Ok(names)
    }

    fn partitions(&self, disk: &str) -> Result<Vec<String>> {
        let folder = self.sys.join(disk);
        let mut parts = Vec::new();
        for entry in fs::read_dir(&folder).with_context(|| format!("cannot look at {disk}"))? {
            let entry = entry?;
            if entry.path().join("partition").exists() {
                parts.push(entry.file_name().to_string_lossy().into_owned());
            }
        }
        parts.sort();
        Ok(parts)
    }

    fn holders(&self, name: &str) -> Result<Vec<String>> {
        let folder = self.sys.join(name).join("holders");
        let entries = fs::read_dir(&folder)
            .with_context(|| format!("cannot look at {}", folder.display()))?;
        let mut holders = Vec::new();
        for entry in entries {
            holders.push(entry?.file_name().to_string_lossy().into_owned());
        }
        Ok(holders)
    }

    /// Whether `/` is on this disk or partition, also through LVM or encryption.
    fn has_root(&self, name: &str, depth: u32) -> Result<bool> {
        if self.mounted_all(name)?.iter().any(|place| place == "/") {
            return Ok(true);
        }
        if depth == 0 {
            return Ok(false);
        }
        for holder in self.holders(name)? {
            if self.has_root(&holder, depth - 1)? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn has_alpine(&self, disk: &str) -> Result<bool> {
        for part in self.partitions(disk)? {
            if self.has_root(&part, 4)? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Fails when something uses `name` as a whole.
    fn unused(&self, path: &str, name: &str) -> Result<()> {
        if let Some(place) = self.mounted(name)? {
            bail!("{path} is in use: {name} is mounted on {place}");
        }
        if self.is_swap(name) {
            bail!("{path} is in use: {name} is swap");
        }
        if let Some(holder) = self.holders(name)?.first() {
            bail!("{path} is in use: {holder} (LVM, RAID or encryption) is on top of {name}");
        }
        Ok(())
    }

    /// A real disk that can be written to.
    fn writable_disk(&self, path: &str, name: &str) -> Result<()> {
        if !self.sys.join(name).join("device").exists() || name.starts_with("sr") {
            bail!("{path} is not on a real disk");
        }
        if self.number(name, "ro")? != 0 {
            bail!("{path} is read-only");
        }
        Ok(())
    }

    /// The disk that the partition `name` is on.
    fn disk_of(&self, name: &str) -> Result<String> {
        let folder = fs::canonicalize(self.sys.join(name))
            .with_context(|| format!("cannot look at {name}"))?;
        Ok(folder.parent().map(file_name).unwrap_or_default())
    }

    /// The partition `name`, if it is empty and unused.
    fn empty_partition(&self, path: &str, name: &str) -> Result<Disk> {
        let disk = self.disk_of(name)?;
        self.writable_disk(path, &disk)?;
        self.unused(path, &disk)?;
        self.unused(path, name)?;
        if self.number(name, "ro")? != 0 {
            bail!("{path} is read-only");
        }
        let size = self.number(name, "size")? * 512;
        if size < SMALLEST {
            bail!(
                "{path} is too small: {} GB, at least {} GB is needed",
                size / 1_000_000_000,
                SMALLEST / 1_000_000_000
            );
        }
        let device = self.dev.join(name);
        if !is_blank(&device, size).with_context(|| format!("cannot use {path}"))? {
            bail!(
                "{path} is not empty: it holds a file system, LVM, RAID, swap or other data, \
                 maybe of an older system.\nSetup never empties anything. If nothing on it is \
                 needed, fill its first and last MiB with zeros yourself, or choose another one"
            );
        }
        Ok(Disk {
            path: device.to_string_lossy().into_owned(),
            size,
            model: self.describe(&disk).model,
        })
    }

    fn table(&self, disk: &str) -> Result<Table> {
        let sector = self.number(disk, "queue/logical_block_size").unwrap_or(512);
        // The size in /sys is always in parts of 512 bytes.
        let sectors = self.number(disk, "size")? * 512 / sector.max(1);
        Table::read(&self.dev.join(disk), sector, sectors)
    }

    /// The fixed name of the partition `name`, if its table tells it.
    pub(super) fn fixed_name(&self, name: &str) -> Option<String> {
        // Only a partition has one.
        if !self.sys.join(name).join("partition").exists() {
            return None;
        }
        let table = self.table(&self.disk_of(name).ok()?).ok()?;
        let start = self.number(name, "start").ok()? * 512;
        let entry = table
            .entries
            .iter()
            .find(|entry| entry.start * table.sector == start)?;
        Some(format!("{BY_UUID}{}", entry.uuid))
    }

    /// The kernel's name of the partition with this UUID. Read from the tables, as
    /// the links in `/dev/disk` can be old or missing.
    pub(super) fn find_partition(&self, uuid: &str) -> Result<String> {
        let mut found = Vec::new();
        for disk in self.whole_disks()? {
            let Ok(table) = self.table(&disk) else {
                continue;
            };
            for entry in &table.entries {
                if entry.uuid.eq_ignore_ascii_case(uuid) {
                    found.push((disk.clone(), entry.start * table.sector));
                }
            }
        }
        let [(disk, start)] = &found[..] else {
            if found.is_empty() {
                bail!("there is no partition {BY_UUID}{uuid}");
            }
            bail!("more than one partition is named {BY_UUID}{uuid}: copied disks?");
        };
        for part in self.partitions(disk)? {
            if self.number(&part, "start")? * 512 == *start {
                return Ok(part);
            }
        }
        bail!("the kernel does not see {BY_UUID}{uuid} yet. Restart this machine first")
    }

    /// Fails unless the kernel sees the same partitions as the table on the disk.
    fn kernel_agrees(&self, disk: &str, table: &Table) -> Result<()> {
        let mut seen = Vec::new();
        for part in self.partitions(disk)? {
            seen.push((
                self.number(&part, "partition")?,
                self.number(&part, "start")? * 512,
                self.number(&part, "size")? * 512,
            ));
        }
        let mut written: Vec<(u64, u64, u64)> = table
            .entries
            .iter()
            .map(|entry| {
                (
                    entry.number.into(),
                    entry.start * table.sector,
                    entry.sectors * table.sector,
                )
            })
            .collect();
        seen.sort();
        written.sort();
        if seen != written {
            bail!(
                "the partition table of {disk} is not the one the kernel uses. Restart this \
                 machine first"
            );
        }
        Ok(())
    }

    /// The free room at the end of `name`, which Alpine runs from.
    fn room(&self, path: &str, name: &str) -> Result<Room> {
        self.writable_disk(path, name)?;
        self.unused(path, name)?;
        let table = self
            .table(name)
            .with_context(|| format!("cannot use the free room on {path}"))?;
        if table.entries.iter().any(Table::is_extended) {
            bail!(
                "{path} has an extended partition. Setup does not add partitions to such a \
                 disk. {BY_HAND}"
            );
        }
        if table.entries.iter().any(Table::is_windows_dynamic) {
            bail!("{path} is a Windows dynamic disk. Setup does not touch it");
        }
        self.kernel_agrees(name, &table)?;
        // Before the size is counted: writing would move the end of the table.
        if table.backup_astray {
            bail!(
                "the partition table of {path} does not reach the end of the disk, which has \
                 grown or was copied from a smaller one. Move its end first, which leaves the \
                 partitions as they are: `sfdisk --no-reread --no-tell-kernel --relocate \
                 gpt-bak-std {path}`"
            );
        }

        let align = ALIGN / table.sector;
        let end_of_last = table
            .entries
            .iter()
            .map(|entry| entry.start + entry.sectors)
            .max()
            .unwrap_or(table.usable.0);
        let start = end_of_last.next_multiple_of(align);
        // An MBR counts sectors in 32 bits: 2 TB with sectors of 512 bytes.
        let limit = match table.kind {
            Kind::Mbr => table.usable.1.min(u64::from(u32::MAX) + 1),
            Kind::Gpt => table.usable.1,
        };
        let sectors = (limit - limit % align).saturating_sub(start);

        if sectors * table.sector < SMALLEST {
            let mut why = format!(
                "{path} has no room: {} GB is free behind the last partition, at least {} GB \
                 is needed. Free space between partitions is not used",
                sectors * table.sector / 1_000_000_000,
                SMALLEST / 1_000_000_000
            );
            let disk = self.number(name, "size")? * 512;
            if table.kind == Kind::Mbr && disk > limit * table.sector {
                why += ". An MBR cannot reach further than 2 TB";
            }
            for part in self.partitions(name)? {
                let part_path = self.dev.join(&part).to_string_lossy().into_owned();
                if self.empty_partition(&part_path, &part).is_ok() {
                    why += &format!(". {part_path} is empty: name it as the disk to use it");
                }
            }
            bail!(why);
        }
        if table.entries.len() >= table.slots as usize {
            bail!(
                "{path} has no place for another partition: all {} are used. {BY_HAND}",
                table.slots
            );
        }

        let bytes = (start * table.sector, sectors * table.sector);
        if !free_is_blank(&self.dev.join(name), bytes.0, bytes.1)
            .with_context(|| format!("cannot use {path}"))?
        {
            bail!(
                "the free space on {path} holds what is left of an older system.\nSetup never \
                 empties anything. {BY_HAND}"
            );
        }
        let disk = Disk {
            path: path.to_string(),
            ..self.describe(name)
        };
        Ok(Room {
            disk,
            name: name.to_string(),
            table,
            start,
            sectors,
        })
    }

    /// Makes a partition of `room`. `write` adds the line to the table of the disk,
    /// and `tell` tells the kernel about the partition with that number.
    pub fn add_partition(
        &self,
        room: &Room,
        write: impl FnOnce(&Path, &str) -> Result<()>,
        tell: impl FnOnce(&Path, u32),
    ) -> Result<Made> {
        let path = &room.disk.path;
        // Again, right before writing: it can have changed while we asked.
        let now = self.room(path, &room.name)?;
        if now.table != room.table || now.start != room.start || now.sectors != room.sectors {
            bail!("the partitions of {path} changed since the plan. Nothing was changed");
        }

        let device = self.dev.join(&room.name);
        let written = write(&device, &room.line());
        let after = self.table(&room.name).with_context(|| {
            format!(
                "cannot read the table of {path} after writing it. Go no further: look at it \
                 before this machine restarts"
            )
        })?;
        if after == room.table {
            written.with_context(|| format!("no partition was made on {path}"))?;
            bail!("no partition was made on {path}. Nothing was changed");
        }
        let new = |entry: &&Entry| !room.table.entries.iter().any(|old| old == *entry);
        let added: Vec<&Entry> = after.entries.iter().filter(new).collect();
        let kind = match room.table.kind {
            Kind::Mbr => MBR_LVM,
            Kind::Gpt => GPT_LVM,
        };
        let expected = match added[..] {
            [entry]
                if entry.start == room.start
                    && entry.sectors == room.sectors
                    && entry.kind == kind
                    && room.table.only_added(&after, entry.number) =>
            {
                entry
            }
            _ => bail!(
                "the partition table of {path} is not as expected after adding a partition. \
                 Setup goes no further. Compare it with the table from before (`sfdisk -d \
                 {path}`) before this machine restarts"
            ),
        };

        tell(&device, expected.number);
        let start = expected.start * after.sector;
        let size = expected.sectors * after.sector;
        let mut found = None;
        for part in self.partitions(&room.name)? {
            if self.number(&part, "start")? * 512 == start
                && self.number(&part, "size")? * 512 == size
            {
                found = Some(self.dev.join(&part).to_string_lossy().into_owned());
            }
        }
        Ok(Made {
            path: found,
            fixed: format!("{BY_UUID}{}", expected.uuid),
        })
    }
}

/// What the owner can do when setup will not make the partition.
const BY_HAND: &str = "Make the partition yourself, and name it as the disk (`disk = \
                       \"/dev/...\"`). It has to be empty";

/// Whether the start and the end of the free space are all zeros. Not opened for
/// ourselves alone, as `is_blank` does: Alpine is mounted from this disk.
fn free_is_blank(disk: &Path, start: u64, size: u64) -> Result<bool> {
    let mut file = File::open(disk).context("cannot open it (are you root?)")?;
    Ok(all_zeros(&mut file, start)? && all_zeros(&mut file, start + size - EDGE)?)
}

#[cfg(test)]
#[path = "room_tests.rs"]
mod tests;

/// Makes the partition for real, with `sfdisk`.
pub fn make_partition(room: &Room) -> Result<Made> {
    println!("Making a partition for the VM on {}...", room.disk.path);
    System::read()?.add_partition(room, write_line, tell_kernel)
}

/// Adds `line` to the table of `disk`. Saves the table as it was first.
fn write_line(disk: &Path, line: &str) -> Result<()> {
    let disk = disk.to_string_lossy();
    let before = run("sfdisk", &["--dump", &disk], SHORT)?;
    fs::create_dir_all("/var/lib/vmsitter").context("cannot make /var/lib/vmsitter")?;
    fs::write(BEFORE, before).with_context(|| format!("cannot write {BEFORE}"))?;
    println!("The partition table as it was is saved in {BEFORE}.");
    // `--no-reread`: the disk is in use, Alpine runs from it. `--no-tell-kernel`:
    // sfdisk would ask to read the whole table again, which a disk in use refuses.
    // Never `--force`, and nothing is wiped.
    let arguments = [
        "--append",
        "--no-reread",
        "--no-tell-kernel",
        "--wipe",
        "never",
        "--wipe-partitions",
        "never",
        &disk,
    ];
    run_with_input("sfdisk", &arguments, line, SHORT)?;
    Ok(())
}

/// Tells the kernel about one new partition. When that fails it sees it after a
/// restart, which the caller asks for.
fn tell_kernel(disk: &Path, number: u32) {
    let number = number.to_string();
    let disk = disk.to_string_lossy();
    if let Err(error) = run("partx", &["--add", "--nr", &number, &disk], SHORT) {
        println!("The kernel does not see the new partition yet: {error:#}");
    }
}
