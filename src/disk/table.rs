//! Reads a partition table, MBR or GPT. It never writes.
//!
//! It keeps every byte of every entry, so that a table can be compared with what it
//! was before. A table it does not fully understand is refused.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use anyhow::{Context, Result, bail};

/// Where the entries start in the first sector. In front of it is start code.
const MBR_ENTRIES: usize = 446;
const MBR_ENTRY: usize = 16;
/// The MBR entry that only says "this disk has a GPT".
const PROTECTIVE: u8 = 0xee;
const EXTENDED: [u8; 3] = [0x05, 0x0f, 0x85];
/// Windows' own volume manager, which keeps its notes at the end of the disk.
const WINDOWS_DYNAMIC: u8 = 0x42;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Kind {
    Mbr,
    Gpt,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    /// As in `/dev/sda3`.
    pub number: u32,
    /// In sectors of the disk, as `sectors`.
    pub start: u64,
    pub sectors: u64,
    /// `83` on MBR, a GUID on GPT.
    pub kind: String,
    /// What Linux shows in `/dev/disk/by-partuuid`.
    pub uuid: String,
    raw: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Table {
    pub kind: Kind,
    /// Bytes in a sector.
    pub sector: u64,
    /// The first sector of the disk.
    first_sector: Vec<u8>,
    /// GPT: the name of the disk.
    disk_id: Vec<u8>,
    /// The first sector a partition may use, and the one after the last.
    pub usable: (u64, u64),
    /// GPT: its second copy is not at the end of the disk, as after the disk grew.
    /// `sfdisk` would move it, and the usable part with it, on the next write.
    pub backup_astray: bool,
    /// How many partitions the table has room for.
    pub slots: u32,
    pub entries: Vec<Entry>,
}

impl Table {
    /// The table of `disk`, which has `sectors` sectors of `sector` bytes.
    pub fn read(disk: &Path, sector: u64, sectors: u64) -> Result<Self> {
        if !(512..=4096).contains(&sector) || !sector.is_power_of_two() {
            bail!("a sector of {sector} bytes is not something setup knows");
        }
        let mut file = File::open(disk).context("cannot open it (are you root?)")?;
        let first = read_at(&mut file, 0, sector)?;
        if first[510..512] != [0x55, 0xaa] {
            bail!("it has no partition table that setup knows (MBR or GPT)");
        }
        let slots: Vec<&[u8]> = first[MBR_ENTRIES..510].chunks(MBR_ENTRY).collect();
        let table = if slots.iter().any(|slot| slot[4] == PROTECTIVE) {
            let others = slots
                .iter()
                .filter(|slot| slot.iter().any(|&byte| byte != 0))
                .count();
            if others != 1 {
                bail!("it has a mix of an MBR and a GPT table (\"hybrid MBR\")");
            }
            gpt(&mut file, first, sector, sectors)?
        } else {
            mbr(first, sector, sectors)?
        };
        table.check()?;
        Ok(table)
    }

    /// No partition outside the usable part, and no two on top of each other.
    fn check(&self) -> Result<()> {
        let mut used: Vec<(u64, u64)> = Vec::new();
        for entry in &self.entries {
            let end = entry.start.checked_add(entry.sectors);
            let Some(end) = end.filter(|&end| {
                entry.sectors > 0 && entry.start >= self.usable.0 && end <= self.usable.1
            }) else {
                bail!("partition {} reaches outside the disk", entry.number);
            };
            if used
                .iter()
                .any(|&(from, to)| entry.start < to && from < end)
            {
                bail!("partition {} lies on top of another one", entry.number);
            }
            used.push((entry.start, end));
        }
        Ok(())
    }

    /// Whether `after` is this table with only the partition `number` added: every
    /// other entry byte for byte the same, and the start code too.
    pub fn only_added(&self, after: &Table, number: u32) -> bool {
        let mut expected = self.first_sector.clone();
        let mut found = after.first_sector.clone();
        match self.kind {
            // The new entry is the one thing that may differ.
            Kind::Mbr => {
                if !(1..=4).contains(&number) {
                    return false;
                }
                let at = MBR_ENTRIES + (number as usize - 1) * MBR_ENTRY;
                if expected[at..at + MBR_ENTRY].iter().any(|&byte| byte != 0) {
                    return false;
                }
                expected[at..at + MBR_ENTRY].copy_from_slice(&found[at..at + MBR_ENTRY]);
            }
            // The protective entry says nothing about the partitions.
            Kind::Gpt => {
                expected.truncate(MBR_ENTRIES);
                found.truncate(MBR_ENTRIES);
            }
        }
        let others: Vec<&Entry> = after
            .entries
            .iter()
            .filter(|entry| entry.number != number)
            .collect();
        expected == found
            && self.kind == after.kind
            && self.sector == after.sector
            && self.disk_id == after.disk_id
            && self.usable == after.usable
            && self.slots == after.slots
            && after.entries.len() == self.entries.len() + 1
            && self.entries.iter().collect::<Vec<_>>() == others
    }

    pub fn is_extended(entry: &Entry) -> bool {
        EXTENDED
            .iter()
            .any(|kind| entry.kind == format!("{kind:02x}"))
    }

    pub fn is_windows_dynamic(entry: &Entry) -> bool {
        entry.kind == format!("{WINDOWS_DYNAMIC:02x}")
    }
}

fn read_at(file: &mut File, from: u64, length: u64) -> Result<Vec<u8>> {
    let mut bytes = vec![0; length as usize];
    file.seek(SeekFrom::Start(from)).context("cannot read it")?;
    file.read_exact(&mut bytes).context("cannot read it")?;
    Ok(bytes)
}

fn number32(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
}

fn number64(bytes: &[u8], at: usize) -> u64 {
    u64::from(number32(bytes, at)) | u64::from(number32(bytes, at + 4)) << 32
}

fn mbr(first: Vec<u8>, sector: u64, sectors: u64) -> Result<Table> {
    let disk = number32(&first, 440);
    let mut entries = Vec::new();
    for (index, slot) in first[MBR_ENTRIES..510].chunks(MBR_ENTRY).enumerate() {
        if slot.iter().all(|&byte| byte == 0) {
            continue;
        }
        // A file system without partitions also ends its first sector with 55 AA.
        let (kind, start, count) = (slot[4], number32(slot, 8), number32(slot, 12));
        if ![0, 0x80].contains(&slot[0]) || kind == 0 || start == 0 || count == 0 {
            bail!("its partition table is damaged, or is not one");
        }
        let number = index as u32 + 1;
        entries.push(Entry {
            number,
            start: start.into(),
            sectors: count.into(),
            kind: format!("{kind:02x}"),
            uuid: format!("{disk:08x}-{number:02x}"),
            raw: slot.to_vec(),
        });
    }
    Ok(Table {
        kind: Kind::Mbr,
        sector,
        first_sector: first,
        disk_id: Vec::new(),
        usable: (1, sectors),
        backup_astray: false,
        slots: 4,
        entries,
    })
}

fn gpt(file: &mut File, first: Vec<u8>, sector: u64, sectors: u64) -> Result<Table> {
    const DAMAGED: &str = "its GPT table is damaged. `sfdisk --verify` says more";
    let header = read_at(file, sector, sector)?;
    let size = number32(&header, 12) as usize;
    if &header[..8] != b"EFI PART" || !(92..=header.len()).contains(&size) {
        bail!(DAMAGED);
    }
    let mut unsigned = header[..size].to_vec();
    unsigned[16..20].fill(0);
    if crc32(&unsigned) != number32(&header, 16) || number64(&header, 24) != 1 {
        bail!(DAMAGED);
    }

    let (from, last) = (number64(&header, 40), number64(&header, 48));
    let (at, slots, each) = (
        number64(&header, 72),
        number32(&header, 80),
        number32(&header, 84) as usize,
    );
    if last >= sectors || from > last || slots > 1024 || !(128..=4096).contains(&each) || at >= from
    {
        bail!(DAMAGED);
    }
    let all = read_at(file, at * sector, u64::from(slots) * each as u64)?;
    if crc32(&all) != number32(&header, 88) {
        bail!(DAMAGED);
    }

    let mut entries = Vec::new();
    for (index, raw) in all.chunks(each).enumerate() {
        if raw[..16].iter().all(|&byte| byte == 0) {
            continue;
        }
        let (start, end) = (number64(raw, 32), number64(raw, 40));
        if end < start || end >= sectors {
            bail!(DAMAGED);
        }
        entries.push(Entry {
            number: index as u32 + 1,
            start,
            sectors: end - start + 1,
            kind: guid(&raw[..16]),
            uuid: guid(&raw[16..32]),
            raw: raw.to_vec(),
        });
    }
    Ok(Table {
        kind: Kind::Gpt,
        sector,
        first_sector: first,
        disk_id: header[56..72].to_vec(),
        usable: (from, last + 1),
        // Where the header says its copy is.
        backup_astray: number64(&header, 32) != sectors - 1,
        slots,
        entries,
    })
}

/// The first three parts of a GUID are stored back to front.
fn guid(bytes: &[u8]) -> String {
    let hex = |order: &[usize]| -> String {
        order
            .iter()
            .map(|&at| format!("{:02x}", bytes[at]))
            .collect()
    };
    format!(
        "{}-{}-{}-{}-{}",
        hex(&[3, 2, 1, 0]),
        hex(&[5, 4]),
        hex(&[7, 6]),
        hex(&[8, 9]),
        hex(&[10, 11, 12, 13, 14, 15])
    )
}

/// The checksum that GPT uses.
pub fn crc32(bytes: &[u8]) -> u32 {
    !bytes.iter().fold(!0u32, |crc, &byte| {
        (0..8).fold(crc ^ u32::from(byte), |crc, _| {
            (crc >> 1) ^ (0xedb8_8320 & 0u32.wrapping_sub(crc & 1))
        })
    })
}
