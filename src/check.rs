//! `vms check`: what this machine needs, and what to do when it is not there.
//! It changes nothing.

use std::fs;
use std::path::Path;

use anyhow::{Context, Result, bail};

use crate::disk::{self, System};
use crate::settings::Settings;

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
    Ok(vec![virtualization()?, memory()?, network()?])
}

fn virtualization() -> Result<Item> {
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

fn memory() -> Result<Item> {
    let meminfo = fs::read_to_string("/proc/meminfo").context("cannot read /proc/meminfo")?;
    let mib = meminfo
        .lines()
        .find_map(|line| line.strip_prefix("MemTotal:"))
        .and_then(|value| value.split_whitespace().next()?.parse::<u64>().ok())
        .context("cannot read the memory size")?
        / 1024;
    let gb = mib as f64 / 1024.0;
    // A machine sold as 8 GB shows a bit less: the firmware keeps some.
    Ok(if mib < 2800 {
        item(
            Level::Stop,
            format!("{gb:.1} GB of memory. At least 3 GB is needed"),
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
