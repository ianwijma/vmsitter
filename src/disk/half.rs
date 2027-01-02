//! A cut in the middle of making the pool, such as a power cut, and starting it over
//! by itself: on a host from the stick nobody is there to do it.
//!
//! Before the first LVM command a mark is written and synced: which partition we
//! make the pool on, and the number we give it there. Only what has that number, on
//! that partition, and never held a VM, is cleared. Anything else is refused as
//! before. A whole disk is never cleared.

use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Read, Seek, SeekFrom, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

use anyhow::{Context, Result};

use super::room::BY_UUID;
use super::{EXCLUSIVE, GROUP, LONG, MAKING, SHORT, System, is_blank};
use crate::run::run;
use crate::{create, lock};

const MIB: u64 = 1024 * 1024;

/// What the mark says.
#[derive(Debug, PartialEq)]
pub(super) struct Mark {
    /// `/dev/sda3`, as it was called then. [`super::existing`] looks at it.
    pub disk: String,
    /// `/dev/disk/by-partuuid/...`. Empty for a whole disk, which is never cleared.
    pub fixed: String,
    /// The number of the LVM physical volume we make there.
    pub number: String,
    /// How large the partition was.
    pub sectors: u64,
    /// We are emptying it. A cut during that is finished at the next start.
    pub clearing: bool,
}

impl Mark {
    fn text(&self) -> String {
        format!(
            "{}\n{}\n{}\n{}\n{}",
            self.disk,
            self.fixed,
            self.number,
            self.sectors,
            if self.clearing { "clearing\n" } else { "" }
        )
    }

    fn parse(text: &str) -> Option<Self> {
        let mut lines = text.lines();
        Some(Self {
            disk: lines.next()?.to_string(),
            fixed: lines.next()?.to_string(),
            number: lines.next()?.to_string(),
            sectors: lines.next()?.parse().ok()?,
            clearing: lines.next() == Some("clearing"),
        })
    }

    /// On the disk of the host before this returns.
    pub fn write(&self) -> Result<()> {
        let new = format!("{MAKING}.new");
        let mut file = File::create(&new).with_context(|| format!("cannot write {new}"))?;
        file.write_all(self.text().as_bytes())
            .and_then(|()| file.sync_all())
            .with_context(|| format!("cannot write {new}"))?;
        fs::rename(&new, MAKING).with_context(|| format!("cannot write {MAKING}"))?;
        sync_folder()
    }
}

fn sync_folder() -> Result<()> {
    let folder = Path::new(MAKING).parent().unwrap_or(Path::new("/"));
    File::open(folder)
        .and_then(|folder| folder.sync_all())
        .with_context(|| format!("cannot sync {}", folder.display()))
}

/// Removes the mark, for good: a VM comes on the pool next.
pub(super) fn forget() -> Result<()> {
    match fs::remove_file(MAKING) {
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error).with_context(|| format!("cannot remove {MAKING}")),
        Ok(()) => sync_folder(),
    }
}

/// A new number for a physical volume, as LVM writes them.
pub(super) fn new_number() -> Result<String> {
    let random = fs::read_to_string("/proc/sys/kernel/random/uuid")
        .context("cannot make a number for the pool")?;
    Ok(as_lvm(&random))
}

fn as_lvm(random: &str) -> String {
    let mut digits = random.chars().filter(char::is_ascii_alphanumeric);
    [6, 4, 4, 4, 4, 4, 6]
        .map(|length| digits.by_ref().take(length).collect::<String>())
        .join("-")
}

/// What is on the marked partition now.
struct Found {
    sectors: u64,
    /// `/dev/sda3`
    device: String,
    /// The number and the volume group of the physical volume there, if there is one.
    volume: Option<(String, String)>,
    /// Every disk of the volume group `vmsitter`.
    group_on: Vec<String>,
    /// Name and bytes of every volume in that group.
    volumes: Vec<(String, u64)>,
    /// Only while clearing: the number in LVM's label, read from the partition.
    label: Option<String>,
    /// Only while clearing: something is on top of the partition, such as encryption.
    held: bool,
}

/// LVM's own leftovers of making the pool are at most as large as the notes of the
/// pool. A larger `lvol0` is one that somebody made.
const LEFTOVER: u64 = 3_000_000_000;

/// Whether `found` is our own unfinished pool, and nothing else.
fn is_ours(mark: &Mark, wanted: &str, found: &Found) -> bool {
    if mark.fixed.is_empty() || mark.fixed != wanted || mark.sectors != found.sectors {
        return false;
    }
    if mark.clearing {
        // Half emptied by us. LVM's label goes last, so until then our number is there.
        // Accepted: it also stays when somebody adds this volume to a group by hand.
        let number = mark.number.replace('-', "");
        return !found.held && found.label.as_deref() == Some(number.as_str());
    }
    let Some((number, group)) = &found.volume else {
        return false;
    };
    mark.number == *number
        && (group.is_empty() || group == GROUP)
        && found.group_on.iter().all(|disk| *disk == found.device)
        // Only what making the pool makes before the VM's disk. With `vm` there the
        // pool is whole, and that one is kept.
        && found.volumes.iter().all(|(name, size)| {
            name == "pool" || (name.starts_with("lvol") && *size <= LEFTOVER)
        })
}

fn words(line: &str) -> Vec<String> {
    line.trim().split(',').map(String::from).collect()
}

/// The number in the label of LVM's physical volume, which is in one of the first
/// four sectors. `start` is the start of the partition.
fn label_number(start: &[u8]) -> Option<String> {
    let (sectors, _) = start.as_chunks::<512>();
    sectors.iter().take(4).find_map(|sector| {
        if !sector.starts_with(b"LABELONE") {
            return None;
        }
        let at = u32::from_le_bytes(sector[20..24].try_into().ok()?) as usize;
        let number = sector.get(at..at.checked_add(32)?)?;
        String::from_utf8(number.to_vec()).ok()
    })
}

/// Reads only what is on the partition itself. LVM is not asked: it may not make
/// sense of a half emptied one.
fn look_while_clearing(system: &System, name: &str) -> Result<Found> {
    let device = system.dev.join(name).to_string_lossy().into_owned();
    let mut start = vec![0; 2048];
    File::open(&device)
        .and_then(|mut file| file.read_exact(&mut start))
        .with_context(|| format!("cannot read {device}"))?;
    let holders = system.sys.join(name).join("holders");
    let held = fs::read_dir(&holders)
        .with_context(|| format!("cannot look at {}", holders.display()))?
        .next()
        .is_some();
    Ok(Found {
        sectors: system.number(name, "size")?,
        device,
        volume: None,
        group_on: Vec::new(),
        volumes: Vec::new(),
        label: label_number(&start),
        held,
    })
}

fn look(system: &System, name: &str) -> Result<Found> {
    let device = system.dev.join(name).to_string_lossy().into_owned();
    let all = run(
        "pvs",
        &[
            "--noheadings",
            "--separator",
            ",",
            "-o",
            "pv_name,pv_uuid,vg_name",
        ],
        SHORT,
    )?;
    let all: Vec<Vec<String>> = all.lines().map(words).collect();
    let volume = all.iter().find_map(|line| match &line[..] {
        [at, number, group] if *at == device => Some((number.clone(), group.clone())),
        _ => None,
    });
    let group_on: Vec<String> = all
        .iter()
        .filter(|line| line.get(2).is_some_and(|group| group == GROUP))
        .map(|line| line[0].clone())
        .collect();
    let mut volumes = Vec::new();
    if !group_on.is_empty() {
        let list = run(
            "lvs",
            &[
                "--noheadings",
                "--separator",
                ",",
                "--units",
                "b",
                "--nosuffix",
                "-o",
                "lv_name,lv_size",
                GROUP,
            ],
            SHORT,
        )?;
        for line in list.lines() {
            match &words(line)[..] {
                // A size that cannot be read counts as somebody's.
                [name, size] => volumes.push((name.clone(), size.parse().unwrap_or(u64::MAX))),
                _ => volumes.push((line.to_string(), u64::MAX)),
            }
        }
    }
    Ok(Found {
        sectors: system.number(name, "size")?,
        device,
        volume,
        group_on,
        volumes,
        label: None,
        held: false,
    })
}

/// Zeros over the start and the end of our own unfinished pool. LVM's label, in the
/// first 4 KiB, goes last and in one write: a cut leaves our number there, or an
/// empty partition. Fails while something else uses the partition.
fn empty(device: &str) -> Result<()> {
    let mut file = OpenOptions::new()
        .write(true)
        .custom_flags(EXCLUSIVE)
        .open(device)
        .with_context(|| format!("cannot open {device}"))?;
    let size = file.seek(SeekFrom::End(0))?;
    for parts in [&[(size - MIB, size), (4096, MIB)][..], &[(0, 4096)]] {
        for &(from, to) in parts {
            file.seek(SeekFrom::Start(from))?;
            file.write_all(&vec![0; (to - from) as usize])
                .with_context(|| format!("cannot write to {device}"))?;
        }
        file.sync_all()
            .with_context(|| format!("cannot write to {device}"))?;
    }
    Ok(())
}

/// Clears our own pool when making it was cut off, so that setup can make it again.
/// `wanted` is the disk in the settings. Does nothing in every other case: setup
/// then says what it finds.
pub fn clear_half_made(wanted: Option<&str>) -> Result<()> {
    let Some(mark) = fs::read_to_string(MAKING)
        .ok()
        .and_then(|text| Mark::parse(&text))
    else {
        return Ok(());
    };
    let Some(uuid) = mark.fixed.strip_prefix(BY_UUID) else {
        return Ok(());
    };
    // A VM was made, or is being made: then nothing is cleared.
    if wanted != Some(mark.fixed.as_str())
        || create::is_made()
        || Path::new(create::CREATING).exists()
        || !["/sbin/pvs", "/usr/sbin/pvs"]
            .iter()
            .any(|program| Path::new(program).exists())
    {
        return Ok(());
    }
    let _lock = lock::lock()?;
    let system = System::read()?;
    let Ok(name) = system.find_partition(uuid) else {
        return Ok(());
    };
    if system.mounted(&name)?.is_some() || system.is_swap(&name) {
        return Ok(());
    }
    let found = if mark.clearing {
        look_while_clearing(&system, &name)?
    } else {
        look(&system, &name)?
    };
    if !is_ours(&mark, wanted.unwrap_or_default(), &found) {
        return Ok(());
    }
    let device = found.device;
    println!("Making the pool on {device} was cut off, and no VM was ever on it. Starting over...");
    if !found.group_on.is_empty() {
        run("vgremove", &["-q", "-y", "-ff", GROUP], LONG)?;
    }
    Mark {
        clearing: true,
        ..mark
    }
    .write()?;
    empty(&device)?;
    if !is_blank(Path::new(&device), found.sectors * 512)? {
        anyhow::bail!("{device} could not be emptied");
    }
    forget()
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIXED: &str = "/dev/disk/by-partuuid/0000-test";

    fn mark() -> Mark {
        Mark {
            disk: "/dev/vmsitter-test3".into(),
            fixed: FIXED.into(),
            number: "ours".into(),
            sectors: 1000,
            clearing: false,
        }
    }

    fn found(volumes: &[(&str, u64)]) -> Found {
        Found {
            sectors: 1000,
            device: "/dev/vmsitter-test3".into(),
            volume: Some(("ours".into(), GROUP.into())),
            group_on: vec!["/dev/vmsitter-test3".into()],
            volumes: volumes.iter().map(|&(n, s)| (n.into(), s)).collect(),
            label: None,
            held: false,
        }
    }

    #[test]
    fn only_our_own_unfinished_pool_is_cleared() {
        let pool = ("pool", 100_000_000_000);
        let vm = ("vm", 100_000_000_000);
        assert!(is_ours(&mark(), FIXED, &found(&[])));
        assert!(is_ours(&mark(), FIXED, &found(&[("lvol0", 2 << 30)])));
        assert!(is_ours(&mark(), FIXED, &found(&[pool])));
        let mut no_group = found(&[]);
        no_group.volume = Some(("ours".into(), String::new()));
        no_group.group_on.clear();
        assert!(is_ours(&mark(), FIXED, &no_group));

        // A whole pool is kept, and anybody else's volume too.
        assert!(!is_ours(&mark(), FIXED, &found(&[pool, vm])));
        assert!(!is_ours(&mark(), FIXED, &found(&[vm])));
        assert!(!is_ours(&mark(), FIXED, &found(&[("data", 1000)])));
        assert!(!is_ours(
            &mark(),
            FIXED,
            &found(&[("lvol0", 100_000_000_000)])
        ));

        // Half emptied by us: only with our number still in the label, and nothing
        // on top.
        let clearing = Mark {
            clearing: true,
            ..mark()
        };
        let mut half = found(&[]);
        half.volume = None;
        half.group_on.clear();
        half.label = Some("ours".into());
        assert!(!is_ours(&mark(), FIXED, &half));
        assert!(is_ours(&clearing, FIXED, &half));
        half.held = true;
        assert!(!is_ours(&clearing, FIXED, &half));
        half.held = false;
        half.label = Some("theirs".into());
        assert!(!is_ours(&clearing, FIXED, &half));
        half.label = None;
        assert!(!is_ours(&clearing, FIXED, &half));

        let refused = |change: fn(&mut Found)| {
            let mut other = found(&[]);
            change(&mut other);
            assert!(!is_ours(&mark(), FIXED, &other));
        };
        refused(|f| f.volume = None);
        refused(|f| f.volume = Some(("theirs".into(), GROUP.into())));
        refused(|f| f.volume = Some(("ours".into(), "data".into())));
        refused(|f| f.group_on.push("/dev/vmsitter-other".into()));
        refused(|f| f.sectors = 999);
        assert!(!is_ours(
            &mark(),
            "/dev/disk/by-partuuid/other",
            &found(&[])
        ));
        let whole = Mark {
            fixed: String::new(),
            ..mark()
        };
        assert!(!is_ours(&whole, "", &found(&[])));
    }

    #[test]
    fn the_number_is_read_from_the_label() {
        let mut start = vec![0; 2048];
        assert_eq!(label_number(&start), None);
        // As LVM writes it: in the second sector, the number 32 bytes in.
        start[512..520].copy_from_slice(b"LABELONE");
        start[532..536].copy_from_slice(&32u32.to_le_bytes());
        start[544..576].copy_from_slice(b"0123456789abcdef0123456789abcdef");
        assert_eq!(
            label_number(&start).as_deref(),
            Some("0123456789abcdef0123456789abcdef")
        );
        start[532..536].copy_from_slice(&u32::MAX.to_le_bytes());
        assert_eq!(label_number(&start), None);
    }

    #[test]
    fn the_mark_is_read_back() {
        assert_eq!(Mark::parse(&mark().text()), Some(mark()));
        // Without a partition, and what an older version wrote.
        assert_eq!(Mark::parse("/dev/sdb"), None);
        let number = as_lvm("0b3c6a1e-9d2f-4c8a-b1e7-5f0a2d4c6e8b\n");
        assert_eq!(number, "0b3c6a-1e9d-2f4c-8ab1-e75f-0a2d-4c6e8b");
    }
}
