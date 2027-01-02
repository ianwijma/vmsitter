//! Ubuntu Desktop: get its official ISO, and let Ubuntu's own installer put it
//! on the disk of the VM.
//!
//! The installer runs in a temporary VM, never in `vmsitter` itself. Only when it
//! has said that it is done does setup define the real VM. So an install that was
//! cut off never looks like a finished VM.

use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use base64::Engine as _;
use serde_json::{Value, json};

use crate::progress;
use crate::run::run;
use crate::settings::Settings;

const RELEASES: &str = "https://releases.ubuntu.com/26.04";
/// Ubuntu's public key that signs the list of checksums.
const SIGNING_KEY: &str = include_str!("../guest/ubuntu-cdimage.asc");
const FINISH_SCRIPT: &str = include_str!("../guest/finish.sh");
pub const IMAGES: &str = "/var/lib/vmsitter/images";
/// What the ISO needs on the host, in KiB, with room to spare.
pub const ROOM_KIB: u64 = 7 * 1024 * 1024;

/// The temporary VM in which Ubuntu's installer runs.
const INSTALLER: &str = "vmsitter-install";
const WORK: &str = "/var/lib/vmsitter/installer";
/// What the installer printed, kept to see why it failed.
const LOG: &str = "/var/log/vmsitter-install.log";
/// Printed by our answers at the end. Written in two parts there, so that a log
/// of the command itself does not count.
const DONE: &str = "vmsitter: installed";
const FAILED: &str = "vmsitter: failed";

const SHORT: Duration = Duration::from_secs(60);
const LONG: Duration = Duration::from_secs(20 * 60);
/// A download or an install may take long, but not stand still this long.
const DOWNLOAD_STALL: Duration = Duration::from_secs(5 * 60);
const INSTALL_STALL: Duration = Duration::from_secs(20 * 60);

// --- The ISO ---

/// The ISO on this host, checked. Only when there is none it is downloaded, so
/// a wipe needs no download.
pub fn iso() -> Result<String> {
    fs::create_dir_all(IMAGES).with_context(|| format!("cannot make {IMAGES}"))?;
    if let Some(iso) = stored()? {
        return Ok(iso);
    }
    // A download that fills the disk would hurt the host.
    crate::check::room_for_iso()?;
    download()
}

/// How much room the ISO still needs, in KiB. Nothing when it is here.
pub fn room_needed_kib() -> u64 {
    let mut have = 0;
    for entry in fs::read_dir(IMAGES).into_iter().flatten().flatten() {
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        if version(&name).is_some() && entry.path().with_extension("iso.sha256").exists() {
            return 0;
        }
        if name.strip_suffix(".part").and_then(version).is_some() {
            have = entry.metadata().map_or(0, |data| data.len() / 1024);
        }
    }
    ROOM_KIB.saturating_sub(have)
}

/// The newest ISO we have whose checksum still fits.
fn stored() -> Result<Option<String>> {
    let mut found: Vec<(Vec<u32>, String)> = fs::read_dir(IMAGES)
        .with_context(|| format!("cannot read {IMAGES}"))?
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            Some((version(&name)?, name))
        })
        .collect();
    found.sort();
    while let Some((_, name)) = found.pop() {
        let iso = format!("{IMAGES}/{name}");
        let wanted = fs::read_to_string(format!("{iso}.sha256")).unwrap_or_default();
        if wanted.is_empty() {
            continue;
        }
        progress::set("Checking the Ubuntu ISO");
        if checksum(&iso)? == wanted.trim() {
            return Ok(Some(iso));
        }
        println!("{iso} is damaged, so it is downloaded again.");
        fs::remove_file(&iso).with_context(|| format!("cannot remove {iso}"))?;
    }
    Ok(None)
}

/// `[26, 4, 1]` for `ubuntu-26.04.1-desktop-amd64.iso`. Nothing else counts.
fn version(name: &str) -> Option<Vec<u32>> {
    let version = name
        .strip_prefix("ubuntu-")?
        .strip_suffix("-desktop-amd64.iso")?;
    let parts: Vec<u32> = version
        .split('.')
        .map(|part| part.parse().ok())
        .collect::<Option<_>>()?;
    parts.starts_with(&[26, 4]).then_some(parts)
}

/// The newest desktop ISO in a `SHA256SUMS`: its name and checksum.
fn newest(sums: &str) -> Option<(String, String)> {
    sums.lines()
        .filter_map(|line| {
            let (sum, name) = line.split_once(' ')?;
            let name = name.trim_start_matches([' ', '*']);
            let fine = sum.len() == 64 && sum.bytes().all(|byte| byte.is_ascii_hexdigit());
            Some((version(name).filter(|_| fine)?, name, sum))
        })
        .max()
        .map(|(_, name, sum)| (name.to_string(), sum.to_string()))
}

/// Downloads Ubuntu's list of checksums, and checks that Ubuntu signed it.
fn signed_sums() -> Result<String> {
    let sums = format!("{IMAGES}/SHA256SUMS");
    let signature = format!("{sums}.gpg");
    for (file, name) in [(&sums, "SHA256SUMS"), (&signature, "SHA256SUMS.gpg")] {
        let url = format!("{RELEASES}/{name}");
        run("wget", &["-q", "-T", "60", "-O", file, &url], SHORT * 2)
            .with_context(|| format!("cannot download {url}"))?;
    }
    let armored: String = SIGNING_KEY
        .lines()
        .skip_while(|line| !line.is_empty())
        .take_while(|line| !line.starts_with('=') && !line.starts_with('-'))
        .collect();
    let key = base64::engine::general_purpose::STANDARD
        .decode(armored)
        .context("our copy of Ubuntu's key is damaged")?;
    let keyring = format!("{IMAGES}/ubuntu.gpg");
    fs::write(&keyring, key).with_context(|| format!("cannot write {keyring}"))?;
    run("gpgv", &["--keyring", &keyring, &signature, &sums], SHORT)
        .context("Ubuntu's signature on the list of checksums does not fit")?;
    fs::read_to_string(&sums).with_context(|| format!("cannot read {sums}"))
}

fn download() -> Result<String> {
    progress::set("Looking for the newest Ubuntu");
    let (name, wanted) =
        newest(&signed_sums()?).context("no Ubuntu 26.04 Desktop in Ubuntu's list")?;
    let url = format!("{RELEASES}/{name}");
    let iso = format!("{IMAGES}/{name}");
    let part = format!("{iso}.part");
    remove_other_parts(&part);

    let total = length(&url);
    if !fetched(&part, total, &wanted)? {
        fetch(&url, &part, total)?;
        progress::set("Checking the Ubuntu ISO");
        if checksum(&part)? != wanted {
            fs::remove_file(&part)?;
            bail!("the Ubuntu download is damaged (wrong checksum). Run setup again");
        }
    }
    // On the disk before the name says it is whole, also if the power fails: a
    // lost checksum would mean downloading it all again.
    let sum = format!("{iso}.sha256");
    fs::write(&sum, format!("{wanted}\n")).with_context(|| format!("cannot write {sum}"))?;
    for file in [&sum, &part] {
        File::open(file)
            .and_then(|file| file.sync_all())
            .with_context(|| format!("cannot write {file} to the disk"))?;
    }
    fs::rename(&part, &iso).with_context(|| format!("cannot make {iso}"))?;
    File::open(IMAGES)
        .and_then(|folder| folder.sync_all())
        .with_context(|| format!("cannot write {IMAGES} to the disk"))?;
    Ok(iso)
}

/// Whether an earlier try got all of it. A part that is too large or wrong is
/// removed.
fn fetched(part: &str, total: Option<u64>, wanted: &str) -> Result<bool> {
    let size = size(part);
    if size == 0 || total.is_some_and(|total| size < total) {
        return Ok(false);
    }
    if checksum(part)? == wanted {
        return Ok(true);
    }
    if total.is_some() {
        fs::remove_file(part).with_context(|| format!("cannot remove {part}"))?;
    }
    Ok(false)
}

/// A part of an older version only takes room.
fn remove_other_parts(keep: &str) {
    for entry in fs::read_dir(IMAGES).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.extension().is_some_and(|end| end == "part") && path != Path::new(keep) {
            let _ = fs::remove_file(path);
        }
    }
}

/// How large the file is, when the server says.
fn length(url: &str) -> Option<u64> {
    let headers = run(
        "sh",
        &["-c", "wget --spider -S -T 60 \"$1\" 2>&1", "sh", url],
        SHORT * 2,
    )
    .ok()?;
    content_length(&headers)
}

/// The last one counts: a redirect has its own.
fn content_length(headers: &str) -> Option<u64> {
    headers
        .lines()
        .filter_map(|line| {
            let (name, value) = line.trim().split_once(':')?;
            name.eq_ignore_ascii_case("content-length")
                .then(|| value.trim().parse().ok())?
        })
        .next_back()
}

/// Downloads into `part`, going on where it stopped, as long as it gets further.
fn fetch(url: &str, part: &str, total: Option<u64>) -> Result<()> {
    println!("Downloading Ubuntu 26.04 Desktop (about 6 GB)...");
    let mut failures = 0;
    let mut told = 0;
    loop {
        let before = size(part);
        let mut child = Command::new("wget")
            .args(["-q", "-c", "-T", "60", "-O", part, url])
            .stdin(Stdio::null())
            .spawn()
            .context("cannot start wget")?;
        let mut last = (before, Instant::now());
        let status = loop {
            if let Some(status) = child.try_wait()? {
                break Some(status);
            }
            thread::sleep(Duration::from_secs(2));
            let now = size(part);
            if now != last.0 {
                last = (now, Instant::now());
            } else if last.1.elapsed() >= DOWNLOAD_STALL {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
            match total.filter(|total| *total > 0) {
                Some(total) => {
                    let percent = (now * 100 / total).min(100);
                    progress::set(&format!("Downloading Ubuntu, {percent}%"));
                    if percent >= told + 10 {
                        told = percent / 10 * 10;
                        println!("  {told}%");
                    }
                }
                None => progress::set(&format!("Downloading Ubuntu, {} MB", now / (1024 * 1024))),
            }
        };
        if status.is_some_and(|status| status.success()) {
            return Ok(());
        }
        if size(part) > before {
            failures = 0;
        } else {
            failures += 1;
        }
        if failures >= 5 {
            bail!(
                "the download of Ubuntu does not get further. Check the internet and the room \
                 on this machine, then run `vms setup` again: it goes on where it stopped"
            );
        }
        println!("The download stopped. Going on...");
        thread::sleep(Duration::from_secs(10));
    }
}

fn size(file: &str) -> u64 {
    fs::metadata(file).map_or(0, |data| data.len())
}

fn checksum(file: &str) -> Result<String> {
    let output = run("sha256sum", &[file], LONG)?;
    Ok(output.split_whitespace().next().unwrap_or("").to_string())
}

/// The installer gets its SSH server from Ubuntu's archive. Asked before
/// anything is lost.
pub fn archive_answers() -> Result<()> {
    let url = "http://archive.ubuntu.com/ubuntu/dists/resolute/Release";
    run("wget", &["-q", "--spider", "-T", "30", url], SHORT)
        .context("cannot reach Ubuntu's archive, which the install needs. Check the internet")?;
    Ok(())
}

// --- The installer ---

/// What the installer has to know.
pub struct Machine<'a> {
    pub settings: &'a Settings,
    pub name: &'a str,
    /// The network card of the host.
    pub card: &'a str,
    pub mac: &'a str,
    pub memory_mb: u64,
    pub disk: &'a str,
    pub host_key: &'a str,
}

/// Stops an installer that is left from a setup that was cut off. It writes to
/// the disk of the VM, so nothing else may touch that while it runs.
pub fn stop_installer() -> Result<()> {
    if !exists()? {
        return Ok(());
    }
    println!("An install that was cut off is still running. Stopping it...");
    let destroyed = virsh(&["destroy", INSTALLER]);
    if exists()? {
        destroyed?;
        bail!("the installer of Ubuntu does not stop. Restart this machine and run `vms setup`");
    }
    Ok(())
}

fn exists() -> Result<bool> {
    Ok(virsh(&["list", "--all", "--name"])?
        .lines()
        .any(|name| name.trim() == INSTALLER))
}

/// Installs Ubuntu from `iso` on the disk. Returns when the installer has
/// switched itself off and said that it worked.
pub fn install(iso: &str, machine: &Machine) -> Result<()> {
    let _ = fs::remove_dir_all(WORK);
    fs::create_dir_all(WORK).with_context(|| format!("cannot make {WORK}"))?;
    let seed = format!("{WORK}/seed.iso");
    make_seed(machine, &seed)?;
    for name in ["vmlinuz", "initrd"] {
        run(
            "xorriso",
            &[
                "-osirrox",
                "on",
                "-indev",
                iso,
                "-extract",
                &format!("/casper/{name}"),
                &format!("{WORK}/{name}"),
            ],
            LONG,
        )?;
    }

    let xml = format!("{WORK}/vm.xml");
    fs::write(&xml, domain(machine, iso, &seed)?).with_context(|| format!("cannot write {xml}"))?;
    let _ = fs::remove_file(LOG);
    let _progress = progress::step("Installing Ubuntu, this takes 10 to 40 minutes");
    // Not defined: it is gone when it switches off.
    virsh(&["create", &xml])?;
    let watched = watch();
    let log = tail(LOG);
    if watched.is_err() || !log.contains(DONE) {
        let _ = stop_installer();
    }
    watched?;
    if log.contains(FAILED) || !log.contains(DONE) {
        bail!("Ubuntu's installer did not finish. See {LOG}. `vms setup` tries again");
    }
    let _ = fs::remove_dir_all(WORK);
    Ok(())
}

/// Waits until the installer is gone. It is stuck when it writes nothing to the
/// disk or the console for long.
fn watch() -> Result<()> {
    let start = Instant::now();
    let mut last = (0, Instant::now());
    let mut gone = 0;
    loop {
        thread::sleep(Duration::from_secs(10));
        progress::set(&format!(
            "Installing Ubuntu, {} min",
            start.elapsed().as_secs() / 60
        ));
        match exists() {
            // Twice, so one odd answer does not count.
            Ok(false) => {
                gone += 1;
                if gone >= 2 {
                    return Ok(());
                }
                continue;
            }
            Ok(true) => gone = 0,
            // libvirt does not answer: the time below still counts.
            Err(_) => {}
        }
        let written = virsh(&["domblkstat", INSTALLER, "vda"])
            .ok()
            .and_then(|stats| {
                stats.lines().find_map(|line| {
                    line.split_once("wr_bytes ")
                        .and_then(|(_, bytes)| bytes.trim().parse::<u64>().ok())
                })
            })
            .unwrap_or(0);
        let activity = written + size(LOG);
        if activity != last.0 {
            last = (activity, Instant::now());
        } else if last.1.elapsed() >= INSTALL_STALL {
            bail!(
                "Ubuntu's installer has done nothing for {} minutes. See {LOG}, or run \
                 `vms setup` to try again",
                INSTALL_STALL.as_secs() / 60
            );
        }
    }
}

/// The end of the log, which can be long.
fn tail(file: &str) -> String {
    let mut end = Vec::new();
    if let Ok(mut file) = File::open(file) {
        let length = file.metadata().map_or(0, |data| data.len());
        let _ = file.seek(SeekFrom::Start(length.saturating_sub(64 * 1024)));
        let _ = file.read_to_end(&mut end);
    }
    String::from_utf8_lossy(&end).into_owned()
}

/// The small DVD with the answers. Ubuntu's installer finds it by its name.
fn make_seed(machine: &Machine, seed: &str) -> Result<()> {
    let folder = format!("{WORK}/seed");
    fs::create_dir_all(&folder).with_context(|| format!("cannot make {folder}"))?;
    let keys = machine.settings.ssh_keys.join("\n");
    let user_data = format!("#cloud-config\n{}\n", answers(machine)?);
    // A new id makes cloud-init treat this as a first start.
    let id = std::time::UNIX_EPOCH.elapsed()?.as_secs();
    let meta_data = json!({
        "instance-id": format!("vmsitter-{id}"),
        "local-hostname": machine.name,
    });
    for (name, text) in [
        ("user-data", user_data),
        ("meta-data", format!("{meta_data}\n")),
        ("finish.sh", FINISH_SCRIPT.to_string()),
        ("host_key", format!("{}\n", machine.host_key)),
        ("owner_keys", format!("{keys}\n")),
    ] {
        fs::write(format!("{folder}/{name}"), text)
            .with_context(|| format!("cannot write {folder}/{name}"))?;
    }
    run(
        "xorriso",
        &[
            "-as", "mkisofs", "-quiet", "-output", seed, "-volid", "cidata", "-joliet", "-rock",
            &folder,
        ],
        SHORT,
    )?;
    Ok(())
}

/// Fails on a setting that the installer cannot take.
pub fn check(machine: &Machine) -> Result<()> {
    answers(machine).map(drop)
}

/// The answers for Ubuntu's installer. Built as JSON, which is also YAML, so no
/// name or setting can break out of its place.
fn answers(machine: &Machine) -> Result<Value> {
    let settings = machine.settings;
    let time_zone = match settings.time_zone.as_deref() {
        // Ubuntu's own `geoip` answer stays on UTC with our apt settings.
        None | Some("") => found_time_zone().unwrap_or_else(|| "Etc/UTC".to_string()),
        Some(zone) => {
            crate::installer::check_time_zone(zone)?;
            zone.to_string()
        }
    };
    let mut answers = json!({
        "version": 1,
        "interactive-sections": [],
        "source": { "id": "ubuntu-desktop" },
        "locale": "en_US.UTF-8",
        "keyboard": { "layout": "us" },
        "timezone": time_zone,
        "identity": {
            "hostname": machine.name,
            "username": "agent",
            "realname": "Agent",
            // No password fits this, so there is none.
            "password": "!",
        },
        "packages": ["openssh-server", "qemu-guest-agent"],
        "storage": { "layout": { "name": "direct" } },
        "apt": { "geoip": false, "fallback": "offline-install" },
        "codecs": { "install": false },
        "drivers": { "install": false },
        "late-commands": [
            "mkdir -p /tmp/seed",
            "mount -o ro /dev/disk/by-label/cidata /tmp/seed",
            "cp /tmp/seed/finish.sh /tmp/seed/host_key /tmp/seed/owner_keys /target/var/tmp/",
            "curtin in-target -- sh /var/tmp/finish.sh",
            "printf 'vmsitter: %s\\n' installed >/dev/ttyS0",
        ],
        "error-commands": ["printf 'vmsitter: %s\\n' failed >/dev/ttyS0", "poweroff"],
        "shutdown": "poweroff",
    });
    if let Some(network) = network(settings, machine.mac)? {
        answers["network"] = network;
    }
    Ok(json!({ "autoinstall": answers }))
}

/// A fixed address for the VM. None means automatic.
fn network(settings: &Settings, mac: &str) -> Result<Option<Value>> {
    let set = |value: &Option<String>| value.clone().filter(|text| !text.is_empty());
    let Some(mut address) = set(&settings.vm_address) else {
        return Ok(None);
    };
    if !address.contains('/') {
        address.push_str("/24");
    }
    crate::installer::address(&address).context("vm_address")?;
    let gateway = match set(&settings.gateway) {
        Some(gateway) => gateway,
        None => default_gateway().context("vm_address is set, so set gateway too")?,
    };
    crate::installer::plain_address(&gateway).context("gateway")?;
    let dns = match set(&settings.dns) {
        Some(dns) => {
            crate::installer::plain_address(&dns).context("dns")?;
            dns
        }
        None => gateway.clone(),
    };
    Ok(Some(json!({
        "version": 2,
        "ethernets": { "vm": {
            "match": { "macaddress": mac },
            "addresses": [address],
            "routes": [{ "to": "default", "via": gateway }],
            "nameservers": { "addresses": [dns] },
        }},
    })))
}

/// Where the machine is, as Ubuntu sees it from the internet.
pub fn found_time_zone() -> Option<String> {
    let url = "https://geoip.ubuntu.com/lookup";
    let answer = run("wget", &["-q", "-T", "15", "-O", "-", url], SHORT).ok()?;
    let zone = answer
        .split_once("<TimeZone>")?
        .1
        .split_once("</TimeZone>")?
        .0;
    crate::installer::check_time_zone(zone).ok()?;
    Some(zone.to_string())
}

/// The gateway of the host.
fn default_gateway() -> Option<String> {
    let routes = fs::read_to_string("/proc/net/route").ok()?;
    routes.lines().find_map(|line| {
        let mut fields = line.split_whitespace().skip(1);
        if fields.next()? != "00000000" {
            return None;
        }
        // Written as the CPU holds it: the first number is the lowest byte.
        let gateway = u32::from_str_radix(fields.next()?, 16).ok()?;
        Some(std::net::Ipv4Addr::from(gateway.to_le_bytes()).to_string())
    })
}

/// The temporary VM: Ubuntu's ISO and our answers as DVDs, started from the
/// kernel on that ISO.
fn domain(machine: &Machine, iso: &str, seed: &str) -> Result<String> {
    let cpus = thread::available_parallelism()?;
    let Machine {
        card,
        mac,
        memory_mb,
        disk,
        ..
    } = machine;
    // `autoinstall` before `---`: without it Ubuntu asks for a yes first, and
    // what comes after it ends up in the installed system.
    Ok(format!(
        "<domain type='kvm'>
  <name>{INSTALLER}</name>
  <memory unit='MiB'>{memory_mb}</memory>
  <vcpu>{cpus}</vcpu>
  <os>
    <type arch='x86_64' machine='q35'>hvm</type>
    <kernel>{WORK}/vmlinuz</kernel>
    <initrd>{WORK}/initrd</initrd>
    <cmdline>autoinstall fsck.mode=skip console=tty1 console=ttyS0 ---</cmdline>
  </os>
  <features><acpi/><apic/></features>
  <cpu mode='host-passthrough'/>
  <on_poweroff>destroy</on_poweroff>
  <on_reboot>destroy</on_reboot>
  <on_crash>destroy</on_crash>
  <devices>
    <disk type='block' device='disk'>
      <driver name='qemu' type='raw' cache='none' discard='unmap'/>
      <source dev='{disk}'/>
      <target dev='vda' bus='virtio'/>
    </disk>
    <disk type='file' device='cdrom'>
      <driver name='qemu' type='raw'/>
      <source file='{iso}'/>
      <target dev='sda' bus='sata'/>
      <readonly/>
    </disk>
    <disk type='file' device='cdrom'>
      <driver name='qemu' type='raw'/>
      <source file='{seed}'/>
      <target dev='sdb' bus='sata'/>
      <readonly/>
    </disk>
    <interface type='direct'>
      <mac address='{mac}'/>
      <source dev='{card}' mode='bridge'/>
      <model type='virtio'/>
    </interface>
    <serial type='pty'>
      <log file='{LOG}' append='off'/>
    </serial>
    <console type='pty'/>
    <graphics type='vnc' listen='127.0.0.1'/>
    <video><model type='virtio'/></video>
    <memballoon model='none'/>
    <rng model='virtio'><backend model='random'>/dev/urandom</backend></rng>
  </devices>
</domain>
"
    ))
}

fn virsh(args: &[&str]) -> Result<String> {
    crate::control::virsh(args, Duration::from_secs(120))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn takes_the_newest_desktop_iso() {
        let sum = "a".repeat(64);
        let sums = format!(
            "{sum} *ubuntu-26.04.1-desktop-amd64.iso\n\
             {sum} *ubuntu-26.04.10-live-server-amd64.iso\n\
             {sum} *ubuntu-26.04-desktop-amd64.iso\n\
             {sum} *ubuntu-27.04-desktop-amd64.iso\n\
             {sum} *ubuntu-26.04.2-desktop-amd64.iso/../x\n"
        );
        let (name, _) = newest(&sums).unwrap();
        assert_eq!(name, "ubuntu-26.04.1-desktop-amd64.iso");
    }

    #[test]
    fn reads_the_last_length() {
        let headers = "  Content-Length: 5\n  HTTP/1.1 200 OK\n  content-length: 6482409472\n";
        assert_eq!(content_length(headers), Some(6_482_409_472));
    }

    #[test]
    fn a_name_cannot_leave_its_place() {
        // A time zone, so that the test needs no internet.
        let settings = Settings {
            time_zone: Some("Etc/UTC".to_string()),
            ..Settings::default()
        };
        let machine = Machine {
            settings: &settings,
            name: "x\", \"late-commands\": [\"evil\"], \"a\": \"\n- y",
            card: "eth0",
            mac: "52:76:6d:00:00:01",
            memory_mb: 4096,
            disk: "/dev/x",
            host_key: "",
        };
        let answers = answers(&machine).unwrap();
        assert_eq!(answers["autoinstall"]["identity"]["hostname"], machine.name);
        assert_eq!(
            answers["autoinstall"]["late-commands"]
                .as_array()
                .unwrap()
                .len(),
            5
        );
        assert!(!answers.to_string().contains('\n'));
    }
}
