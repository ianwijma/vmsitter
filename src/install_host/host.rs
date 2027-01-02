//! The files of the new host: a normal Alpine host, as `setup-alpine` leaves it, with
//! our program. Everything is written under the mounted disk it is given. Nothing is
//! copied from the system of the stick but our program.

use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::Path;
use std::time::Duration;

use anyhow::{Context, Result, bail};

use super::network::Cards;
use crate::run::{run, run_with_input};
use crate::settings::Settings;

const FIRST_SERVICE: &str = include_str!("../../image/host/vmsitter-first.initd");
const FIRST_SCRIPT: &str = include_str!("../../image/host/vmsitter-first");
const SHORT: Duration = Duration::from_secs(60);

/// The services of a normal Alpine install, and our first start.
const SERVICES: [(&str, &[&str]); 4] = [
    ("sysinit", &["devfs", "dmesg", "mdev", "hwdrivers"]),
    (
        "boot",
        &[
            "fsck",
            "root",
            "localmount",
            "hwclock",
            "modules",
            "sysctl",
            "hostname",
            "bootmisc",
            "syslog",
            "seedrng",
            "networking",
        ],
    ),
    (
        "default",
        &["acpid", "chronyd", "crond", "sshd", "vmsitter-first"],
    ),
    ("shutdown", &["mount-ro", "killprocs", "savecache"]),
];
/// The card with the fixed address gets this name at every start. `eth0` and `eth1`
/// can be other cards than on the stick.
const LAN: &str = "lan0";
const LAN_SERVICE: &str = include_str!("../../image/host/vmsitter-lan.initd");
/// Without these the host is of no use.
const NEEDED: [&str; 4] = ["mdev", "networking", "sshd", "vmsitter-first"];

pub struct Host {
    settings: Settings,
    name: String,
    cards: Vec<String>,
    time_zone: String,
    password: Option<String>,
    branch: String,
}

impl Host {
    pub fn new(
        settings: &Settings,
        cards: Cards,
        time_zone: String,
        password: Option<&str>,
    ) -> Result<Self> {
        let release =
            fs::read_to_string("/etc/alpine-release").context("cannot read the Alpine release")?;
        Ok(Self {
            name: settings.host_name.clone().context("no name was chosen")?,
            settings: settings.clone(),
            cards: cards.0,
            time_zone,
            password: password.map(String::from),
            branch: branch(&release)?,
        })
    }

    /// `disk` is the third partition, by its fixed name.
    pub fn write(&self, target: &Path, disk: &str) -> Result<()> {
        let at = |path: &str| target.join(path.trim_start_matches('/'));

        let program = at("/usr/local/bin/vmsitter");
        copy(Path::new("/usr/local/bin/vmsitter"), &program, 0o755)?;
        link(Path::new("vmsitter"), &at("/usr/local/bin/vms"))?;

        let mut settings = self.settings.clone();
        settings.disk = Some(disk.to_string());
        folder(&at("/etc/vmsitter"), 0o755)?;
        write(
            &at("/etc/vmsitter/settings.toml"),
            &toml::to_string(&settings)?,
            0o600,
        )?;

        folder(&at("/root/.ssh"), 0o700)?;
        write(
            &at("/root/.ssh/authorized_keys"),
            &format!("{}\n", self.settings.ssh_keys.join("\n")),
            0o600,
        )?;

        // The first value counts, so ours go in front.
        let sshd = at("/etc/ssh/sshd_config");
        let config = read(&sshd)?;
        write(&sshd, &keys_only(&config), 0o644)?;

        self.password(target)?;

        // Alpine's own says to run `setup-alpine`, which would erase this host.
        write(
            &at("/etc/motd"),
            "This host runs vmsitter. `vms status` shows how it is, `vms ssh` logs in to the VM.\n",
            0o644,
        )?;
        write(&at("/etc/hostname"), &format!("{}\n", self.name), 0o644)?;
        write(&at("/etc/hosts"), &hosts(&self.name), 0o644)?;
        write(
            &at("/etc/network/interfaces"),
            &interfaces(&self.settings, &self.cards),
            0o644,
        )?;
        if let Some(gateway) = set(&self.settings.host_address).and(set(&self.settings.gateway)) {
            let card = self.cards.first().context("no network card")?;
            let address = format!("/sys/class/net/{card}/address");
            let mac = read(Path::new(&address))?;
            folder(&at("/etc/conf.d"), 0o755)?;
            write(
                &at("/etc/conf.d/vmsitter-lan"),
                &format!("mac=\"{}\"\n", mac.trim()),
                0o644,
            )?;
            write(&at("/etc/init.d/vmsitter-lan"), LAN_SERVICE, 0o755)?;
            folder(&at("/etc/runlevels/boot"), 0o755)?;
            link(
                Path::new("/etc/init.d/vmsitter-lan"),
                &at("/etc/runlevels/boot/vmsitter-lan"),
            )?;
            let dns = set(&self.settings.dns).unwrap_or(gateway);
            write(
                &at("/etc/resolv.conf"),
                &format!("nameserver {dns}\n"),
                0o644,
            )?;
        }
        if at("/usr/share/zoneinfo").join(&self.time_zone).is_file() {
            let localtime = at("/etc/localtime");
            let _ = fs::remove_file(&localtime);
            link(
                &Path::new("/usr/share/zoneinfo").join(&self.time_zone),
                &localtime,
            )?;
            write(
                &at("/etc/timezone"),
                &format!("{}\n", self.time_zone),
                0o644,
            )?;
        }
        // The internet, for later updates. The install itself came from the stick.
        let mirror = format!("https://dl-cdn.alpinelinux.org/alpine/{}", self.branch);
        write(
            &at("/etc/apk/repositories"),
            &format!("{mirror}/main\n{mirror}/community\n"),
            0o644,
        )?;

        write(&at("/etc/init.d/vmsitter-first"), FIRST_SERVICE, 0o755)?;
        folder(&at("/usr/local/sbin"), 0o755)?;
        write(&at("/usr/local/sbin/vmsitter-first"), FIRST_SCRIPT, 0o755)?;

        for (level, services) in SERVICES {
            let runlevel = at("/etc/runlevels").join(level);
            folder(&runlevel, 0o755)?;
            for service in services {
                if !at("/etc/init.d").join(service).exists() {
                    if NEEDED.contains(service) {
                        bail!("the new host has no service {service}");
                    }
                    continue;
                }
                let entry = runlevel.join(service);
                if fs::symlink_metadata(&entry).is_err() {
                    link(&Path::new("/etc/init.d").join(service), &entry)?;
                }
            }
        }
        Ok(())
    }

    /// Root's password for the keyboard, or none. It goes in over a pipe, so it is in
    /// no process list and no log.
    fn password(&self, target: &Path) -> Result<()> {
        let target_text = target.to_string_lossy();
        match &self.password {
            Some(password) => {
                run_with_input(
                    "chroot",
                    &[&target_text, "chpasswd", "-c", "sha512"],
                    &format!("root:{password}\n"),
                    SHORT,
                )
                .context("cannot set the password")?;
            }
            None => {
                let shadow = target.join("etc/shadow");
                let text = read(&shadow)?;
                write(&shadow, &no_password(&text)?, 0o640)?;
                run(
                    "chroot",
                    &[&target_text, "chgrp", "shadow", "/etc/shadow"],
                    SHORT,
                )?;
            }
        }
        Ok(())
    }
}

fn set(value: &Option<String>) -> Option<&str> {
    value.as_deref().filter(|value| !value.is_empty())
}

/// `3.25.1` gives `v3.25`.
fn branch(release: &str) -> Result<String> {
    let mut parts = release.trim().split('.');
    match (parts.next(), parts.next()) {
        (Some(major), Some(minor)) if !major.is_empty() && !minor.is_empty() => {
            Ok(format!("v{major}.{minor}"))
        }
        _ => bail!("`{}` is not a release of Alpine", release.trim()),
    }
}

/// SSH takes keys only.
fn keys_only(config: &str) -> String {
    format!(
        "# vmsitter: keys only. The password is for the keyboard.\n\
         PasswordAuthentication no\n\
         KbdInteractiveAuthentication no\n\
         PermitRootLogin prohibit-password\n\n{config}"
    )
}

/// `*`: no password fits, and SSH keys still do. With `!` SSH would refuse those too.
fn no_password(shadow: &str) -> Result<String> {
    let mut found = false;
    let lines: Vec<String> = shadow
        .lines()
        .map(|line| match line.strip_prefix("root:") {
            Some(rest) => {
                found = true;
                let after = rest.split_once(':').map_or("", |(_, after)| after);
                format!("root:*:{after}")
            }
            None => line.to_string(),
        })
        .collect();
    if !found {
        bail!("the new host has no user root");
    }
    Ok(lines.join("\n") + "\n")
}

fn hosts(name: &str) -> String {
    format!(
        "127.0.0.1\t{name} localhost localhost.localdomain\n\
         ::1\t\t{name} localhost localhost.localdomain\n"
    )
}

/// Automatic on every wired card, or the fixed address on the one with the cable.
fn interfaces(settings: &Settings, cards: &[String]) -> String {
    let mut text = String::from("auto lo\niface lo inet loopback\n");
    match (set(&settings.host_address), set(&settings.gateway)) {
        (Some(address), Some(gateway)) => {
            text += &format!(
                "\nauto {LAN}\niface {LAN} inet static\n\taddress {address}\n\t\
                 gateway {gateway}\n"
            );
        }
        _ => {
            for card in cards {
                text += &format!("\nauto {card}\niface {card} inet dhcp\n");
            }
        }
    }
    text
}

fn read(path: &Path) -> Result<String> {
    fs::read_to_string(path).with_context(|| format!("cannot read {}", path.display()))
}

fn mode(path: &Path, mode: u32) -> Result<()> {
    fs::set_permissions(path, fs::Permissions::from_mode(mode))
        .with_context(|| format!("cannot change {}", path.display()))
}

fn folder(path: &Path, permissions: u32) -> Result<()> {
    fs::create_dir_all(path).with_context(|| format!("cannot make {}", path.display()))?;
    mode(path, permissions)
}

fn write(path: &Path, text: &str, permissions: u32) -> Result<()> {
    fs::write(path, text).with_context(|| format!("cannot write {}", path.display()))?;
    mode(path, permissions)
}

fn copy(from: &Path, to: &Path, permissions: u32) -> Result<()> {
    if let Some(parent) = to.parent() {
        fs::create_dir_all(parent).with_context(|| format!("cannot make {}", parent.display()))?;
    }
    fs::copy(from, to).with_context(|| format!("cannot copy {}", from.display()))?;
    mode(to, permissions)
}

fn link(to: &Path, at: &Path) -> Result<()> {
    symlink(to, at).with_context(|| format!("cannot link {}", at.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_host_takes_keys_only() {
        assert_eq!(branch("3.25.1\n").unwrap(), "v3.25");
        assert!(keys_only("x\n").starts_with("# vmsitter"));
        let shadow = no_password("root:!:1:0:::::\nbin:!::0:::::\n").unwrap();
        assert_eq!(shadow, "root:*:1:0:::::\nbin:!::0:::::\n");
        assert!(no_password("bin:!::0:::::\n").is_err());
    }

    #[test]
    fn a_fixed_address_goes_on_the_card_with_the_cable() {
        let cards = vec!["eth1".to_string(), "eth0".to_string()];
        let automatic = interfaces(&Settings::default(), &cards);
        assert!(automatic.contains("eth0 inet dhcp") && automatic.contains("eth1 inet dhcp"));
        let settings = Settings {
            host_address: Some("192.0.2.10/24".into()),
            gateway: Some("192.0.2.1".into()),
            ..Settings::default()
        };
        let fixed = interfaces(&settings, &cards);
        assert!(fixed.contains("lan0 inet static") && !fixed.contains("eth"));
    }
}
