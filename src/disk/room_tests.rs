//! A made-up machine with Alpine on the first 34 GB of a 120 GB disk, with a real
//! MBR or GPT table in a sparse file.

use std::cell::Cell;
use std::fs::{self, File, OpenOptions};
use std::io::{Seek, SeekFrom, Write};
use std::os::unix::fs::symlink;
use std::path::Path;

use super::super::table::crc32;
use super::super::tests::Fake;
use super::*;

const DISK: u64 = 120_000_000_000;
const BOOT: (u64, u64) = (2048, 614_400);
const ROOT: (u64, u64) = (616_448, 65_011_712);
/// Where the free room starts.
const FREE: u64 = ROOT.0 + ROOT.1;

/// (number, start, sectors, MBR type)
type Part = (u32, u64, u64, u8);

const ALPINE: [Part; 2] = [(1, BOOT.0, BOOT.1, 0x83), (2, ROOT.0, ROOT.1, 0x83)];

fn write(disk: &Path, at: u64, bytes: &[u8]) {
    let mut file = OpenOptions::new().write(true).open(disk).unwrap();
    file.seek(SeekFrom::Start(at)).unwrap();
    file.write_all(bytes).unwrap();
}

/// An MBR with these entries. The start code is not zero, to see that it stays.
fn write_mbr(disk: &Path, parts: &[Part]) {
    let mut sector = [0u8; 512];
    sector[..4].copy_from_slice(b"boot");
    sector[440..444].copy_from_slice(&0x1234_abcdu32.to_le_bytes());
    for &(number, start, sectors, kind) in parts {
        let slot = &mut sector[446 + (number as usize - 1) * 16..][..16];
        slot[4] = kind;
        slot[8..12].copy_from_slice(&(start as u32).to_le_bytes());
        slot[12..16].copy_from_slice(&(sectors as u32).to_le_bytes());
    }
    sector[510..].copy_from_slice(&[0x55, 0xaa]);
    write(disk, 0, &sector);
}

fn write_gpt(disk: &Path, parts: &[Part], last: u64) {
    let mut first = [0u8; 512];
    first[..4].copy_from_slice(b"boot");
    first[446 + 4] = 0xee;
    first[446 + 8] = 1;
    first[446 + 12..446 + 16].fill(0xff);
    first[510..].copy_from_slice(&[0x55, 0xaa]);
    write(disk, 0, &first);

    let mut entries = vec![0u8; 128 * 128];
    for &(number, start, sectors, kind) in parts {
        let entry = &mut entries[(number as usize - 1) * 128..][..128];
        // Any type: only ours is looked at.
        entry[..16].fill(kind);
        if kind == 0x8e {
            entry[..16].copy_from_slice(&[
                0x79, 0xd3, 0xd6, 0xe6, 0x07, 0xf5, 0xc2, 0x44, 0xa2, 0x3c, 0x23, 0x8f, 0x2a, 0x3d,
                0xf9, 0x28,
            ]);
        }
        entry[16..32].fill(number as u8);
        entry[32..40].copy_from_slice(&start.to_le_bytes());
        entry[40..48].copy_from_slice(&(start + sectors - 1).to_le_bytes());
    }
    write(disk, 1024, &entries);

    let mut header = [0u8; 92];
    header[..8].copy_from_slice(b"EFI PART");
    header[12] = 92;
    header[24] = 1;
    header[32..40].copy_from_slice(&(DISK / 512 - 1).to_le_bytes());
    header[40..48].copy_from_slice(&2048u64.to_le_bytes());
    header[48..56].copy_from_slice(&last.to_le_bytes());
    header[72] = 2;
    header[80] = 128;
    header[84] = 128;
    header[88..92].copy_from_slice(&crc32(&entries).to_le_bytes());
    let sum = crc32(&header);
    header[16..20].copy_from_slice(&sum.to_le_bytes());
    write(disk, 512, &header);
}

const LAST: u64 = DISK / 512 - 34;

/// What the kernel shows of one partition, and its "device".
fn kernel_part(fake: &Fake, (number, start, sectors, _): Part) {
    let name = format!("sda{number}");
    let part = fake.system.sys.join("sda").join(&name);
    fs::create_dir_all(part.join("holders")).unwrap();
    fs::write(part.join("partition"), format!("{number}\n")).unwrap();
    fs::write(part.join("start"), format!("{start}\n")).unwrap();
    fs::write(part.join("size"), format!("{sectors}\n")).unwrap();
    fs::write(part.join("ro"), "0\n").unwrap();
    fs::write(part.join("dev"), format!("8:{number}\n")).unwrap();
    symlink(&part, fake.system.sys.join(&name)).unwrap();
    File::create(fake.system.dev.join(&name))
        .unwrap()
        .set_len(sectors * 512)
        .unwrap();
}

/// `parts` on the disk, in its table and in the kernel. Alpine's `/` is `sda2`.
fn machine(name: &str, kind: Kind, parts: &[Part]) -> Fake {
    let mut fake = Fake::new(name);
    let disk = fake.system.dev.join("sda");
    File::options()
        .write(true)
        .open(&disk)
        .unwrap()
        .set_len(DISK)
        .unwrap();
    fs::write(
        fake.system.sys.join("sda/size"),
        format!("{}\n", DISK / 512),
    )
    .unwrap();
    match kind {
        Kind::Mbr => write_mbr(&disk, parts),
        Kind::Gpt => write_gpt(&disk, parts, LAST),
    }
    for &part in parts {
        kernel_part(&fake, part);
    }
    fake.system.mountinfo = "22 1 8:2 / / rw - ext4 /dev/none rw\n".into();
    fake
}

fn path(fake: &Fake, name: &str) -> String {
    fake.system.dev.join(name).to_string_lossy().into_owned()
}

fn refusal(fake: &Fake, name: &str) -> String {
    match fake.system.choose(&path(fake, name)) {
        Ok(_) => String::new(),
        Err(error) => format!("{error:#}"),
    }
}

fn room(fake: &Fake) -> Room {
    match fake.system.choose(&path(fake, "sda")) {
        Ok(Choice::Room(room)) => room,
        Ok(other) => panic!("not room: {other}"),
        Err(error) => panic!("{error:#}"),
    }
}

/// What `sfdisk` would do: adds an entry, here as `number`, with this table after.
fn add(fake: &Fake, room: &Room, after: &[Part], tell: bool) -> Result<Made> {
    let kind = room.table.kind;
    fake.system.add_partition(
        room,
        |disk, _| {
            match kind {
                Kind::Mbr => write_mbr(disk, after),
                Kind::Gpt => write_gpt(disk, after, LAST),
            }
            Ok(())
        },
        |_, number| {
            if tell {
                let part = after.iter().find(|part| part.0 == number).unwrap();
                kernel_part(fake, *part);
            }
        },
    )
}

#[test]
fn room_behind_alpine_is_found_and_a_partition_added() {
    for (kind, uuid) in [
        (Kind::Mbr, "1234abcd-03"),
        (Kind::Gpt, "03030303-0303-0303-0303-030303030303"),
    ] {
        let fake = machine(&format!("room-{kind:?}"), kind, &ALPINE);
        let room = room(&fake);
        assert_eq!(room.start, FREE);
        assert!(room.size() >= SMALLEST);
        assert_eq!(fake.system.choices().unwrap().0.len(), 1);

        let mut after = ALPINE.to_vec();
        after.push((3, room.start, room.sectors, 0x8e));
        let made = add(&fake, &room, &after, true).unwrap();
        assert_eq!(made.path, Some(path(&fake, "sda3")));
        assert_eq!(made.fixed, format!("{BY_UUID}{uuid}"));

        // Its fixed name finds it, and it is taken as it is.
        let Ok(Choice::Partition(part, fixed)) = fake.system.choose(&made.fixed) else {
            panic!("{}", refusal(&fake, "sda3"));
        };
        assert_eq!((part.path, fixed), (path(&fake, "sda3"), made.fixed));
    }
}

#[test]
fn a_restart_is_asked_when_the_kernel_does_not_see_the_partition() {
    let fake = machine("unseen", Kind::Mbr, &ALPINE);
    let room = room(&fake);
    let mut after = ALPINE.to_vec();
    after.push((3, room.start, room.sectors, 0x8e));
    let made = add(&fake, &room, &after, false).unwrap();
    assert!(made.path.is_none());
    let error = fake.system.choose(&made.fixed).err().unwrap();
    assert!(error.to_string().contains("Restart"), "{error}");
}

#[test]
fn another_entry_that_changed_stops_setup() {
    for kind in [Kind::Mbr, Kind::Gpt] {
        let fake = machine(&format!("damage-{kind:?}"), kind, &ALPINE);
        let room = room(&fake);
        // Alpine's root is one sector shorter afterwards.
        let after = [
            ALPINE[0],
            (2, ROOT.0, ROOT.1 - 1, 0x83),
            (3, room.start, room.sectors, 0x8e),
        ];
        let error = add(&fake, &room, &after, true).err().unwrap().to_string();
        assert!(error.contains("not as expected"), "{error}");
    }

    // Also the start code in front of the table.
    let fake = machine("start-code", Kind::Mbr, &ALPINE);
    let room = room(&fake);
    let result = fake.system.add_partition(
        &room,
        |disk, _| {
            let mut after = ALPINE.to_vec();
            after.push((3, room.start, room.sectors, 0x8e));
            write_mbr(disk, &after);
            write(disk, 0, b"else");
            Ok(())
        },
        |_, _| {},
    );
    assert!(
        result
            .err()
            .unwrap()
            .to_string()
            .contains("not as expected")
    );
}

#[test]
fn a_table_that_changed_in_between_is_not_written_to() {
    let fake = machine("changed", Kind::Mbr, &ALPINE);
    let room = room(&fake);
    // Someone else adds a small partition while setup waits for the yes.
    let other = (3, room.start, 2048, 0x83);
    write_mbr(&fake.system.dev.join("sda"), &[ALPINE[0], ALPINE[1], other]);
    kernel_part(&fake, other);

    let written = Cell::new(false);
    let result = fake.system.add_partition(
        &room,
        |_, _| {
            written.set(true);
            Ok(())
        },
        |_, _| {},
    );
    assert!(result.err().unwrap().to_string().contains("changed"));
    assert!(!written.get());
}

#[test]
fn a_failed_write_changes_nothing() {
    let fake = machine("failed", Kind::Gpt, &ALPINE);
    let room = room(&fake);
    let result = fake
        .system
        .add_partition(&room, |_, _| bail!("sfdisk said no"), |_, _| {});
    let error = format!("{:#}", result.err().unwrap());
    assert!(error.contains("sfdisk said no"), "{error}");
}

#[test]
fn only_an_empty_and_unused_partition_is_taken() {
    // Alpine, and a third partition that fills the rest.
    let parts = [ALPINE[0], ALPINE[1], (3, FREE, DISK / 512 - FREE, 0x83)];
    let mut fake = machine("part", Kind::Mbr, &parts);
    assert_eq!(refusal(&fake, "sda3"), "");
    // The whole disk has no room then, and names the empty partition.
    let whole = refusal(&fake, "sda");
    assert!(
        whole.contains("has no room") && whole.contains("sda3 is empty"),
        "{whole}"
    );

    assert!(refusal(&fake, "sda2").contains("mounted on /"));
    assert!(refusal(&fake, "sda1").contains("too small"));

    let disk = fake.system.dev.join("sda3");
    write(&disk, 1080, b"data");
    assert!(refusal(&fake, "sda3").contains("not empty"));
    write(&disk, 1080, &[0; 4]);

    fake.system.mountinfo += "23 1 8:3 / /data rw - ext4 /dev/none rw\n";
    assert!(refusal(&fake, "sda3").contains("mounted on /data"));
    fake.system.mountinfo = "22 1 8:2 / / rw - ext4 /dev/none rw\n".into();

    fake.system.swaps += &format!("{} partition 1 0 -2\n", path(&fake, "sda3"));
    assert!(refusal(&fake, "sda3").contains("is swap"));
    fake.system.swaps = "Filename Type Size Used Priority\n".into();

    // LVM, RAID or encryption holds it.
    fs::create_dir(fake.system.sys.join("sda3/holders/dm-0")).unwrap();
    assert!(refusal(&fake, "sda3").contains("dm-0"));
}

#[test]
fn alpine_on_lvm_still_counts() {
    let mut fake = machine("lvm-root", Kind::Mbr, &ALPINE);
    fake.system.mountinfo = "22 1 253:0 / / rw - ext4 /dev/none rw\n".into();
    let dm = fake.system.sys.join("dm-0");
    fs::create_dir_all(dm.join("holders")).unwrap();
    fs::write(dm.join("dev"), "253:0\n").unwrap();
    fs::create_dir(fake.system.sys.join("sda2/holders/dm-0")).unwrap();
    assert_eq!(room(&fake).start, FREE);
}

#[test]
fn room_is_only_used_when_it_is_safe() {
    // Too little at the end, much in the middle.
    let end = (3, DISK / 512 - 4096, 2048, 0x83);
    let fake = machine("middle", Kind::Mbr, &[ALPINE[0], ALPINE[1], end]);
    assert!(refusal(&fake, "sda").contains("between partitions is not used"));

    let mut parts = ALPINE.to_vec();
    parts.push((3, FREE, 2048, 0x83));
    parts.push((4, FREE + 2048, 2048, 0x83));
    let fake = machine("four", Kind::Mbr, &parts);
    assert!(refusal(&fake, "sda").contains("all 4 are used"));

    let extended = [ALPINE[0], ALPINE[1], (3, FREE, 2048, 0x05)];
    let fake = machine("extended", Kind::Mbr, &extended);
    assert!(refusal(&fake, "sda").contains("extended partition"));

    let dynamic = [ALPINE[0], (2, ROOT.0, ROOT.1, 0x42)];
    let fake = machine("dynamic", Kind::Mbr, &dynamic);
    assert!(refusal(&fake, "sda").contains("Windows"));

    // Left of an older system, at the start and at the end of the free room.
    // The room ends on a whole MiB, just before the end of the disk.
    let end = DISK / (1 << 20) * (1 << 20);
    for (name, at) in [("old-start", FREE * 512 + 1080), ("old-end", end - 4096)] {
        let fake = machine(name, Kind::Mbr, &ALPINE);
        fake.write_at(at);
        assert!(refusal(&fake, "sda").contains("older system"), "{name}");
    }

    // The kernel still has a partition that is not in the table any more.
    let fake = machine("stale", Kind::Mbr, &ALPINE);
    kernel_part(&fake, (3, FREE, 2048, 0x83));
    assert!(refusal(&fake, "sda").contains("Restart"));

    // Not the disk that Alpine is on.
    let mut fake = machine("other-disk", Kind::Mbr, &ALPINE);
    fake.system.mountinfo = String::new();
    assert!(refusal(&fake, "sda").contains("has partitions"));

    // A disk that grew after its GPT was made.
    let fake = machine("grown", Kind::Gpt, &ALPINE);
    let file = File::options()
        .write(true)
        .open(fake.system.dev.join("sda"));
    file.unwrap().set_len(2 * DISK).unwrap();
    let sectors = format!("{}\n", 2 * DISK / 512);
    fs::write(fake.system.sys.join("sda/size"), sectors).unwrap();
    assert!(refusal(&fake, "sda").contains("--relocate"));

    // A hybrid MBR, and a damaged GPT.
    let fake = machine("hybrid", Kind::Gpt, &ALPINE);
    write(&fake.system.dev.join("sda"), 446 + 16 + 4, &[0x83]);
    assert!(refusal(&fake, "sda").contains("hybrid"));
    let fake = machine("damaged", Kind::Gpt, &ALPINE);
    write(&fake.system.dev.join("sda"), 1024 + 33, &[1]);
    assert!(refusal(&fake, "sda").contains("damaged"));
}

#[test]
fn an_mbr_does_not_reach_past_2_tb() {
    let disk = 4_000_000_000_000u64;
    let fake = machine("2tb", Kind::Mbr, &ALPINE);
    let file = File::options()
        .write(true)
        .open(fake.system.dev.join("sda"));
    file.unwrap().set_len(disk).unwrap();
    fs::write(
        fake.system.sys.join("sda/size"),
        format!("{}\n", disk / 512),
    )
    .unwrap();
    let room = room(&fake);
    assert!(room.start + room.sectors <= 1 << 32);
    assert!(room.sectors <= u64::from(u32::MAX));
}
