//! `vms check`: what this machine needs, and what to do when it is not there.
//! It changes nothing.

use std::fs;
use std::path::Path;

use anyhow::{Context, Result, bail};

use crate::disk::{self, System};
use crate::run::run;
use crate::settings::Settings;
use crate::{create, desktop};

pub enum Level {
    Fine,
    Warn,
    /// Setup cannot go on.
    Stop,
}

pub struct Item {
    pub level: Level,
    pub text: String,
}

fn item(level: Level, text: impl Into<String>) -> Item {
    Item {
        level,
        text: text.into(),
    }
}

pub fn check() -> Result<()> {
    if !is_root() {
        bail!("run `vms check` as root, otherwise it cannot look at the disks");
    }
    let settings = Settings::load()?;
    let mut items = machine()?;
    items.push(disk_space()?);
    items.push(ssh_keys(&settings));
    show(&items);
    if items.iter().any(|item| matches!(item.level, Level::Stop)) {
        bail!("this machine is not ready yet");
    }
    Ok(())
}

pub fn show(items: &[Item]) {
    for item in items {
        let mark = match item.level {
            Level::Fine => "ok  ",
            Level::Warn => "warn",
            Level::Stop => "STOP",
        };
        println!("{mark}  {}", item.text);
    }
}

pub fn is_root() -> bool {
    // "Uid:" holds the real and then the effective user.
    fs::read_to_string("/proc/self/status").is_ok_and(|status| {
        status
            .lines()
            .find_map(|line| line.strip_prefix("Uid:"))
            .and_then(|ids| ids.split_whitespace().nth(1))
            == Some("0")
    })
}

/// The checks of the machine itself, which settings cannot change.
pub fn machine() -> Result<Vec<Item>> {
    let mut memory = memory()?;
    let mut room = room()?;
    // A VM that is there is left alone, so setup makes and downloads nothing. A
    // wipe checks both again before it deletes anything.
    if create::is_made() {
        for item in [&mut memory, &mut room] {
            if matches!(item.level, Level::Stop) {
                item.level = Level::Warn;
            }
        }
    }
    Ok(vec![virtualization()?, memory, network()?, room])
}

/// Fails when there is no room to download the ISO.
pub fn room_for_iso() -> Result<()> {
    let room = room()?;
    if matches!(room.level, Level::Stop) {
        bail!(room.text);
    }
    Ok(())
}

/// The host keeps the ISO of Ubuntu Desktop, also for a wipe.
fn room() -> Result<Item> {
    let needed = desktop::room_needed_kib();
    if needed == 0 {
        return Ok(item(Level::Fine, "the ISO of Ubuntu Desktop is here"));
    }
    // `/var/lib/vmsitter` may not be there yet.
    let df = run(
        "df",
        &["-Pk", "/var/lib"],
        std::time::Duration::from_secs(30),
    )?;
    let free: u64 = df
        .lines()
        .nth(1)
        .and_then(|line| line.split_whitespace().nth(3)?.parse().ok())
        .context("cannot read how much room /var/lib has")?;
    let gb = |kib: u64| kib as f64 / (1024.0 * 1024.0);
    Ok(if free < needed {
        item(
            Level::Stop,
            format!(
                "{:.1} GB free on this machine, and the ISO of Ubuntu Desktop needs {:.1} GB",
                gb(free),
                gb(needed)
            ),
        )
    } else {
        item(
            Level::Fine,
            format!("{:.1} GB free for the ISO of Ubuntu Desktop", gb(free)),
        )
    })
}

/// Also asked by the installer on the stick, before it erases.
pub fn virtualization() -> Result<Item> {
    let cpu = fs::read_to_string("/proc/cpuinfo").context("cannot read /proc/cpuinfo")?;
    let can = cpu
        .lines()
        .filter(|line| line.starts_with("flags"))
        .any(|line| line.split_whitespace().any(|f| f == "vmx" || f == "svm"));
    Ok(if can {
        item(Level::Fine, "virtualization is on")
    } else {
        item(
            Level::Stop,
            "no virtualization. Switch on VT-x or AMD-V in the BIOS. In Proxmox: set the \
             CPU type to `host`",
        )
    })
}

pub fn memory() -> Result<Item> {
    let meminfo = fs::read_to_string("/proc/meminfo").context("cannot read /proc/meminfo")?;
    let mib = meminfo
        .lines()
        .find_map(|line| line.strip_prefix("MemTotal:"))
        .and_then(|value| value.split_whitespace().next()?.parse::<u64>().ok())
        .context("cannot read the memory size")?
        / 1024;
    let gb = mib as f64 / 1024.0;
    // A machine sold as 8 GB shows a bit less: the firmware keeps some.
    // The VM gets all but 1 GB.
    Ok(if mib < create::MIN_MEMORY + 1024 {
        item(
            Level::Stop,
            format!("{gb:.1} GB of memory. At least 4 GB is needed for Ubuntu Desktop"),
        )
    } else if mib < 7500 {
        item(
            Level::Warn,
            format!("{gb:.1} GB of memory. It works, but 8 GB or more is better"),
        )
    } else {
        item(Level::Fine, format!("{gb:.1} GB of memory"))
    })
}

/// The VM gets its own address on the network card, which Wi-Fi refuses.
fn network() -> Result<Item> {
    let routes = fs::read_to_string("/proc/net/route").context("cannot read the routes")?;
    let card = routes.lines().find_map(|line| {
        let mut fields = line.split_whitespace();
        let card = fields.next()?;
        (fields.next()? == "00000000").then_some(card)
    });
    let Some(card) = card else {
        return Ok(item(
            Level::Stop,
            "no network. Plug in a network cable and set up the network",
        ));
    };
    let folder = Path::new("/sys/class/net").join(card);
    Ok(
        if folder.join("wireless").exists() || folder.join("phy80211").exists() {
            item(
                Level::Stop,
                format!("{card} is Wi-Fi. Plug in a network cable and use that"),
            )
        } else {
            item(Level::Fine, format!("network cable: {card}"))
        },
    )
}

fn disk_space() -> Result<Item> {
    match disk::existing() {
        Ok(None) => {}
        Ok(Some(disk)) => {
            return Ok(item(
                Level::Fine,
                format!("the disk of the VM is already there, on {disk}"),
            ));
        }
        // A pool that is not finished: one more line, not the end of the check.
        Err(error) => return Ok(item(Level::Stop, format!("{error:#}"))),
    }
    let (choices, why) = System::read()?.choices()?;
    Ok(if choices.is_empty() {
        let mut text = String::from(
            "no empty disk or partition of at least 64 GB, and no room next to Alpine. Add a \
             disk. What has anything on it is never used",
        );
        if let Some(why) = why {
            text += &format!("\n      {why}");
        }
        item(Level::Stop, text)
    } else {
        let list: Vec<String> = choices.iter().map(ToString::to_string).collect();
        item(Level::Fine, format!("for the VM: {}", list.join("; ")))
    })
}

fn ssh_keys(settings: &Settings) -> Item {
    match settings.ssh_keys.len() {
        0 => item(
            Level::Warn,
            "no SSH keys in the settings. `vms setup` asks for them. With --yes, add \
             ssh_keys = [\"ssh-ed25519 ...\"] to /etc/vmsitter/settings.toml",
        ),
        count => item(Level::Fine, format!("SSH keys in the settings: {count}")),
    }
}
