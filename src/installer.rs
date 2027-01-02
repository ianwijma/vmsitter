//! `vmsitter install`, started by the stick: what is on the stick, which disks there
//! are, the checks of every answer, and installing without questions. The steps with
//! the questions are in `installer/screens.rs`.
//!
//! Nothing here writes to a disk. That is `install_host`'s job.

mod screens;

use std::fs::{self, File};
use std::io::{ErrorKind, IsTerminal, Read};
use std::net::Ipv4Addr;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use base64::{Engine, engine::general_purpose::STANDARD};

use crate::disk::{self, Disk, System};
use crate::install_host::{self, Seen, check_from_iso, install_host};
use crate::run::run;
use crate::settings::Settings;

const GB: u64 = 1_000_000_000;
/// Room for the start part of the disk, in front of the host.
const START_PART: u64 = GB;
/// The VM needs at least this much.
const SMALLEST_VM: u64 = 64 * GB;
/// What the host can keep, in GB.
const SPACES: [(u64, &str); 3] = [(24, "slim"), (32, "normal"), (64, "roomy")];
const NORMAL_SPACE: u64 = 32;
const DEFAULT_NAME: &str = "vmsitter";
/// Nothing we read from the stick is larger.
const LARGEST_FILE: u64 = 64 * 1024;
const SHORT: Duration = Duration::from_secs(30);
/// The mark of a host on a disk, in what `blkid` says.
const HOST_LABEL: &str = "LABEL=\"vmsitter-host\"";
/// What a disk holds, when it has a host, and when installing one was cut off.
const A_HOST: &str = "with vmsitter";
const UNFINISHED_INSTALL: &str = "with an install of vmsitter that did not finish";

struct Tool {
    name: &'static str,
    label: &'static str,
    on: bool,
}

const fn tool(name: &'static str, label: &'static str, on: bool) -> Tool {
    Tool { name, label, on }
}

const TOOLS: [Tool; 12] = [
    tool("t3-code", "T3 Code", true),
    tool("claude-code", "Claude Code", true),
    tool("codex", "Codex", true),
    tool("git", "Git and GitHub CLI", true),
    tool("small-tools", "Small tools", true),
    tool("chrome", "Google Chrome", true),
    tool("tailscale", "Tailscale", true),
    tool("chromium", "Chromium", false),
    tool("docker", "Docker", false),
    tool("vs-code", "VS Code", false),
    tool("opencode", "OpenCode", false),
    tool("c-compiler", "C compiler and make", false),
];

/// What we found on the stick, and on other USB drives.
struct Stick {
    settings: Settings,
    /// Public keys, checked, from `ssh-keys/` and from `settings.toml`.
    keys: Vec<String>,
    /// What the owner has to know, such as a private key on the stick.
    warnings: Vec<String>,
}

/// A disk the host can be installed on.
struct Target {
    disk: Disk,
    /// For people: `with Windows`, `empty`, ...
    holds: String,
    empty: bool,
    /// What it was when it was offered. The write checks it is still that disk.
    seen: Seen,
}

#[derive(Clone, Copy, PartialEq)]
enum KeysFrom {
    Stick,
    Github,
    Typed,
}

/// The answers to the steps. Filled in from the stick, changed on the screen.
struct Answers {
    host_name: String,
    /// Only when the settings name the VM. Otherwise it follows the host's name.
    vm_name: Option<String>,
    fixed: bool,
    host_address: String,
    vm_address: String,
    gateway: String,
    dns: String,
    /// Which of the disks.
    disk: usize,
    host_gb: u64,
    keys: Vec<String>,
    keys_from: KeysFrom,
    /// The GitHub name or the key that was typed.
    typed_keys: String,
    password: String,
    tools: [bool; TOOLS.len()],
}

pub fn install(only_try: bool, folders: &[PathBuf]) -> Result<()> {
    // `install_host` checks this again. Here it saves someone six steps for nothing.
    if !only_try {
        check_from_iso()?;
    }
    let stick = read_stick(folders)?;
    let targets = targets(only_try)?;
    let answers = if stick.settings.unattended {
        for warning in &stick.warnings {
            println!("warn  {warning}");
        }
        unattended(&stick, &targets)?
    } else {
        if !std::io::stdin().is_terminal() || !std::io::stdout().is_terminal() {
            bail!("the steps need a screen and a keyboard. Without them, use `unattended`");
        }
        screens::walk(&stick, &targets)?
    };

    let target = &targets[answers.disk];
    let settings = answers.settings(&stick, &target.disk);
    let password = Some(answers.password.as_str()).filter(|password| !password.is_empty());
    if only_try {
        println!("Only a try: nothing was changed. This would be installed.\n");
        println!("Disk:     {}, {}", describe(&target.disk), target.holds);
        println!(
            "Password: {}\n",
            if password.is_some() { "chosen" } else { "none" }
        );
        print!("{}", toml::to_string(&settings)?);
        return Ok(());
    }
    install_host(&settings, &target.disk, &target.seen, password)
}

// The stick.

fn read_stick(folders: &[PathBuf]) -> Result<Stick> {
    let mut settings = Settings::default();
    let mut keys = Vec::new();
    let mut warnings = Vec::new();
    // Only from the first folder, which is our stick. A file on another drive must
    // never name a disk to erase.
    if let Some(folder) = folders.first() {
        let path = folder.join("settings.toml");
        if let Some(text) = read_small(&path)? {
            settings = toml::from_str(&text)
                .with_context(|| format!("{} is not valid", path.display()))?;
        }
    }
    for folder in folders {
        read_keys(&folder.join("ssh-keys"), &mut keys, &mut warnings)?;
    }
    for key in &settings.ssh_keys {
        match public_key(key) {
            Ok(key) => add_key(&mut keys, key),
            Err(why) => warnings.push(format!("A key in settings.toml is not used: {why}.")),
        }
    }
    Ok(Stick {
        settings,
        keys,
        warnings,
    })
}

/// The text of a file, or nothing when there is no such file.
fn read_small(path: &Path) -> Result<Option<String>> {
    let file = match File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(error) => {
            return Err(error).with_context(|| format!("cannot read {}", path.display()));
        }
    };
    let mut bytes = Vec::new();
    file.take(LARGEST_FILE)
        .read_to_end(&mut bytes)
        .with_context(|| format!("cannot read {}", path.display()))?;
    let text = String::from_utf8_lossy(&bytes);
    // Notepad puts a mark in front.
    Ok(Some(text.trim_start_matches('\u{feff}').to_string()))
}

/// Takes the keys of `.pub` and `authorized_keys` files. Every file is looked at
/// for a private key, as those mostly have no ending.
fn read_keys(folder: &Path, keys: &mut Vec<String>, warnings: &mut Vec<String>) -> Result<()> {
    let entries = match fs::read_dir(folder) {
        Ok(entries) => entries,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(()),
        Err(error) => {
            return Err(error).with_context(|| format!("cannot look in {}", folder.display()));
        }
    };
    let mut files = Vec::new();
    for entry in entries {
        files.push(entry?.path());
    }
    files.sort();
    for path in files {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        // A Mac leaves `._name` files next to the real ones.
        if name.starts_with('.') || !path.is_file() {
            continue;
        }
        let Some(text) = read_small(&path)? else {
            continue;
        };
        let name = clean(&name);
        if is_private_key(&text) {
            warnings.push(format!(
                "{name} is a private key. It is not used. Take it off the stick."
            ));
            continue;
        }
        if !name.ends_with(".pub") && name != "authorized_keys" {
            continue;
        }
        for (number, line) in text.lines().enumerate() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            match public_key(line) {
                Ok(key) => add_key(keys, key),
                Err(why) => {
                    warnings.push(format!("{name}, line {}: {why}.", number + 1));
                }
            }
        }
    }
    Ok(())
}

fn is_private_key(text: &str) -> bool {
    text.contains("PRIVATE KEY") || text.contains("Private-Lines:")
}

/// The line of a public SSH key, made safe to show and to save. Otherwise why not.
fn public_key(line: &str) -> Result<String, &'static str> {
    const KINDS: [&str; 7] = [
        "ssh-ed25519",
        "ssh-rsa",
        "ecdsa-sha2-nistp256",
        "ecdsa-sha2-nistp384",
        "ecdsa-sha2-nistp521",
        "sk-ssh-ed25519@openssh.com",
        "sk-ecdsa-sha2-nistp256@openssh.com",
    ];
    if is_private_key(line) {
        return Err("that is a private key. Use the public one, from the .pub file");
    }
    let mut words = line.split_whitespace();
    let kind = words.next().unwrap_or("");
    if !KINDS.contains(&kind) {
        return Err("not a public SSH key. It starts with, for example, ssh-ed25519");
    }
    let blob = words.next().unwrap_or("");
    // Inside, the key names its kind again: four bytes of length, then the name.
    let mut start = (kind.len() as u32).to_be_bytes().to_vec();
    start.extend(kind.bytes());
    let whole = STANDARD
        .decode(blob)
        .is_ok_and(|bytes| bytes.len() > start.len() + 16 && bytes.starts_with(&start));
    if !whole {
        return Err("the key is damaged or not complete");
    }
    let comment: String = clean(&words.collect::<Vec<_>>().join(" "))
        .chars()
        .take(64)
        .collect();
    Ok(format!("{kind} {blob} {comment}").trim_end().to_string())
}

/// Adds the key, unless it is there. The comment does not count.
fn add_key(keys: &mut Vec<String>, key: String) {
    let blob = |key: &str| key.split(' ').nth(1).map(String::from);
    if !keys.iter().any(|old| blob(old) == blob(&key)) {
        keys.push(key);
    }
}

/// What to call a key: its comment, or else its kind.
fn key_name(key: &str) -> String {
    let mut words = key.splitn(3, ' ');
    let kind = words.next().unwrap_or("");
    words.nth(1).unwrap_or(kind).to_string()
}

/// Text from a file or a disk, without anything that could steer the screen.
fn clean(text: &str) -> String {
    text.chars()
        .map(|c| {
            if c == ' ' || c.is_ascii_graphic() {
                c
            } else {
                '?'
            }
        })
        .collect()
}

/// The keys of this GitHub account.
fn github_keys(name: &str) -> Result<Vec<String>> {
    check_github_name(name)?;
    let address = format!("https://github.com/{name}.keys");
    let text = run("wget", &["-q", "-T", "20", "-O", "-", &address], SHORT).map_err(|error| {
        let error = format!("{error:#}");
        // BusyBox names the answer of the server, GNU wget only ends with 8.
        if error.contains("404") || error.contains("exit status: 8") {
            anyhow::anyhow!("GitHub has no user {name}")
        } else {
            anyhow::anyhow!("Cannot reach GitHub. Is there a cable, and internet?")
        }
    })?;
    let mut keys = Vec::new();
    for line in text.lines() {
        if let Ok(key) = public_key(line) {
            add_key(&mut keys, key);
        }
    }
    if keys.is_empty() {
        bail!("{name} has no SSH keys on GitHub");
    }
    Ok(keys)
}

/// Only what GitHub allows, so the name cannot change the address we ask.
fn check_github_name(name: &str) -> Result<()> {
    let fine = (1..=39).contains(&name.len())
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        && !name.starts_with('-')
        && !name.ends_with('-');
    if !fine {
        bail!("not a GitHub name: letters, numbers and `-`, at most 39");
    }
    Ok(())
}

// The disks.

/// Every disk the host fits on. A disk with something on it counts too. One that is
/// in use, such as the stick itself, only counts with `--try`: nothing is written.
fn targets(only_try: bool) -> Result<Vec<Target>> {
    let system = System::read()?;
    let mut names = Vec::new();
    for entry in fs::read_dir("/sys/class/block").context("cannot list the disks")? {
        names.push(entry?.file_name().to_string_lossy().into_owned());
    }
    names.sort();

    let mut targets = Vec::new();
    let mut others = Vec::new();
    for name in names {
        let folder = Path::new("/sys/class/block").join(&name);
        // Loop, RAM, RAID, LVM and other made-up disks have no device behind them.
        if folder.join("partition").exists()
            || !folder.join("device").exists()
            || name.starts_with("sr")
            || name.starts_with("fd")
            || fs::read_to_string(folder.join("ro")).is_ok_and(|ro| ro.trim() != "0")
        {
            continue;
        }
        let mut disk = system.describe(&name);
        disk.model = clean(&disk.model);

        let mut parts = Vec::new();
        for entry in
            fs::read_dir(&folder).with_context(|| format!("cannot look at {}", disk.path))?
        {
            let entry = entry?;
            if entry.path().join("partition").exists() {
                parts.push(entry.file_name().to_string_lossy().into_owned());
            }
        }
        parts.sort();

        let mut in_use = false;
        for part in std::iter::once(&name).chain(&parts) {
            let holders = Path::new("/sys/class/block").join(part).join("holders");
            in_use |= system.mounted(part)?.is_some()
                || system.is_swap(part)
                || fs::read_dir(holders).is_ok_and(|mut holders| holders.next().is_some());
        }
        if in_use && !only_try {
            others.push(format!("{} is in use", disk.path));
            continue;
        }
        // Our own stick, or another one. Never a disk to install on.
        if !only_try && install_host::is_stick(&found(&name, &parts)) {
            others.push(format!("{} is a vmsitter stick", disk.path));
            continue;
        }
        if spaces(disk.size).is_empty() {
            others.push(format!("{} is too small", describe(&disk)));
            continue;
        }

        // When we cannot tell, it is not empty.
        let empty = !in_use
            && parts.is_empty()
            && disk::is_blank(Path::new(&disk.path), disk.size).unwrap_or(false);
        let holds = if empty {
            "empty".to_string()
        } else {
            holds(&name, &parts)
        };
        let seen = Seen::of(&disk.path);
        targets.push(Target {
            disk,
            holds,
            empty,
            seen,
        });
    }

    if targets.is_empty() {
        let mut why = String::from("there is no disk to install on. It needs about 100 GB or more");
        for other in others {
            why += &format!("\n  {other}");
        }
        bail!("{why}");
    }
    Ok(targets)
}

/// What `blkid` finds on a disk and its partitions.
fn found(name: &str, parts: &[String]) -> String {
    let mut found = String::new();
    for part in std::iter::once(&name.to_string()).chain(parts) {
        // It fails for a part without anything it knows.
        found += &run("blkid", &[&format!("/dev/{part}")], SHORT).unwrap_or_default();
    }
    found
}

/// What is on a disk that is not empty, as far as `blkid` can tell.
fn holds(name: &str, parts: &[String]) -> String {
    let found = found(name, parts);
    let has = |kind: &str| found.contains(&format!("TYPE=\"{kind}"));
    let windows = has("ntfs") || has("BitLocker");
    let linux = ["ext", "btrfs", "xfs", "LVM2", "crypto_LUKS", "linux_raid"]
        .into_iter()
        .any(has);
    let system = if found.contains(HOST_LABEL) {
        "vmsitter"
    } else if found.contains(install_host::UNFINISHED) {
        return UNFINISHED_INSTALL.to_string();
    } else {
        match (windows, linux) {
            (true, true) => "Windows and Linux",
            (true, false) => "Windows",
            (false, true) => "Linux",
            (false, false) if parts.is_empty() => "data",
            (false, false) if parts.len() == 1 => "1 partition",
            (false, false) => return format!("with {} partitions", parts.len()),
        }
    };
    format!("with {system}")
}

/// `1 TB`, `500 GB`.
fn size(bytes: u64) -> String {
    if bytes < 1000 * GB {
        return format!("{} GB", bytes / GB);
    }
    let tenths = bytes / (100 * GB);
    match tenths % 10 {
        0 => format!("{} TB", tenths / 10),
        rest => format!("{}.{rest} TB", tenths / 10),
    }
}

/// `Samsung SSD 990, 1 TB, /dev/nvme0n1`.
fn describe(disk: &Disk) -> String {
    let model = if disk.model.is_empty() {
        "Disk"
    } else {
        &disk.model
    };
    format!("{model}, {}, {}", size(disk.size), disk.path)
}

/// What the VM gets: all that is left after the host, less the 5% spare.
fn vm_bytes(disk: u64, host_gb: u64) -> u64 {
    disk.saturating_sub(host_gb * GB + START_PART) / 100 * 95
}

/// The choices that leave enough for the VM.
pub fn spaces(disk: u64) -> Vec<(u64, &'static str)> {
    SPACES
        .into_iter()
        .filter(|&(gb, _)| vm_bytes(disk, gb) >= SMALLEST_VM)
        .collect()
}

// The checks of the answers.

fn check_name(name: &str) -> Result<()> {
    let fine = (1..=63).contains(&name.len())
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        && !name.starts_with('-')
        && !name.ends_with('-');
    if !fine {
        bail!("`{name}` is not a usable name: letters, numbers and `-`, at most 63");
    }
    Ok(())
}

/// `192.168.1.10/24`. Gives the address and the mask of its network.
pub fn address(text: &str) -> Result<(Ipv4Addr, u32)> {
    let parsed = text.split_once('/').and_then(|(address, bits)| {
        let bits: u32 = bits.parse().ok().filter(|bits| (8..=30).contains(bits))?;
        Some((address.parse::<Ipv4Addr>().ok()?, u32::MAX << (32 - bits)))
    });
    let Some((ip, mask)) = parsed else {
        bail!("`{text}` is not an address such as 192.168.1.10/24");
    };
    let rest = u32::from(ip) & !mask;
    if rest == 0 || rest == !mask || !usable(ip) {
        bail!("{text} cannot be the address of a machine");
    }
    Ok((ip, mask))
}

fn usable(ip: Ipv4Addr) -> bool {
    !(ip.is_unspecified() || ip.is_loopback() || ip.is_multicast() || ip.is_broadcast())
}

pub fn plain_address(text: &str) -> Result<Ipv4Addr> {
    match text.parse::<Ipv4Addr>() {
        Ok(ip) if usable(ip) => Ok(ip),
        _ => bail!("`{text}` is not an address such as 192.168.1.1"),
    }
}

fn check_network(host: &str, vm: &str, gateway: &str, dns: &str) -> Result<()> {
    let (host, mask) = address(host).context("host")?;
    let (vm, vm_mask) = address(vm).context("VM")?;
    let gateway = plain_address(gateway).context("gateway")?;
    plain_address(dns).context("DNS")?;
    let network = |ip: Ipv4Addr| u32::from(ip) & mask;
    if mask != vm_mask || network(host) != network(vm) {
        bail!("the host and the VM have to be in the same network");
    }
    if network(gateway) != network(host) {
        bail!("the gateway {gateway} is not in the network of the host");
    }
    if host == vm || host == gateway || vm == gateway {
        bail!("the host, the VM and the gateway each need their own address");
    }
    Ok(())
}

fn check_password(password: &str) -> Result<()> {
    if password.len() > 128 || !password.chars().all(|c| c == ' ' || c.is_ascii_graphic()) {
        bail!("use at most 128 letters, numbers and signs of a US keyboard");
    }
    Ok(())
}

/// It becomes part of a path on the host.
pub fn check_time_zone(zone: &str) -> Result<()> {
    let fine = zone.len() <= 64
        && zone.split('/').all(|part| {
            part.starts_with(|c: char| c.is_ascii_alphabetic())
                && part
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || "_+-".contains(c))
        });
    if !fine {
        bail!(
            "`{}` is not a time zone such as Europe/Amsterdam",
            clean(zone)
        );
    }
    Ok(())
}

impl Answers {
    /// Filled in from the settings, with the defaults for the rest. Fails on a
    /// value in the settings that no step on the screen can repair.
    fn new(stick: &Stick, targets: &[Target]) -> Result<Self> {
        let settings = &stick.settings;
        if let Some(zone) = &settings.time_zone
            && !zone.is_empty()
        {
            check_time_zone(zone)?;
        }
        // The VM's name has no step of its own.
        let vm_name = settings.vm_name.clone().filter(|name| !name.is_empty());
        if let Some(name) = &vm_name {
            check_name(&clean(name))?;
        }
        // Shown on the screen before they are checked, so made safe here.
        let text = |value: &Option<String>| clean(value.as_deref().unwrap_or("").trim());
        let host_address = text(&settings.host_address);
        let vm_address = text(&settings.vm_address);
        let tools = match &settings.tools {
            None => TOOLS.map(|tool| tool.on),
            Some(names) => {
                if let Some(unknown) = names
                    .iter()
                    .find(|name| !TOOLS.iter().any(|tool| tool.name == *name))
                {
                    bail!("there is no tool `{}`", clean(unknown));
                }
                TOOLS.map(|tool| names.iter().any(|name| name == tool.name))
            }
        };
        let disk = settings
            .disk
            .as_deref()
            .and_then(|wanted| find_disk(targets, wanted))
            .or_else(|| targets.iter().position(|target| target.empty))
            .unwrap_or(0);
        Ok(Self {
            host_name: clean(settings.host_name.as_deref().unwrap_or(DEFAULT_NAME)),
            vm_name,
            fixed: !host_address.is_empty() || !vm_address.is_empty(),
            host_address,
            vm_address,
            gateway: text(&settings.gateway),
            dns: text(&settings.dns),
            disk,
            host_gb: settings.host_disk_gb.unwrap_or(NORMAL_SPACE),
            keys: stick.keys.clone(),
            keys_from: KeysFrom::Stick,
            typed_keys: String::new(),
            password: String::new(),
            tools,
        })
    }

    fn vm_name(&self) -> String {
        self.vm_name
            .clone()
            .unwrap_or_else(|| format!("{}-vm", self.host_name))
    }

    fn check_names(&self) -> Result<()> {
        let vm = self.vm_name();
        check_name(&self.host_name)?;
        check_name(&vm)?;
        if self.host_name.eq_ignore_ascii_case(&vm) {
            bail!("the host and the VM need different names");
        }
        Ok(())
    }

    /// The settings for the host. Only with checked answers.
    fn settings(&self, stick: &Stick, disk: &Disk) -> Settings {
        let fixed = |value: &String| self.fixed.then(|| value.clone());
        let tools = TOOLS.iter().zip(self.tools).filter(|(_, on)| *on);
        Settings {
            host_name: Some(self.host_name.clone()),
            vm_name: Some(self.vm_name()),
            disk: Some(disk.path.clone()),
            ssh_keys: self.keys.clone(),
            host_disk_gb: Some(self.host_gb),
            tools: Some(tools.map(|(tool, _)| tool.name.to_string()).collect()),
            host_address: fixed(&self.host_address),
            vm_address: fixed(&self.vm_address),
            gateway: fixed(&self.gateway),
            dns: fixed(&self.dns),
            time_zone: stick
                .settings
                .time_zone
                .clone()
                .filter(|zone| !zone.is_empty()),
            unattended: false,
            erase: false,
            ..stick.settings.clone()
        }
    }
}

/// The disk that the settings name, also by a path such as `/dev/disk/by-id/...`.
fn find_disk(targets: &[Target], wanted: &str) -> Option<usize> {
    let real = |path: &str| fs::canonicalize(path).unwrap_or_else(|_| path.into());
    let wanted = real(wanted);
    targets
        .iter()
        .position(|target| real(&target.disk.path) == wanted)
}

/// `unattended = true`: no questions, so everything has to be right.
fn unattended(stick: &Stick, targets: &[Target]) -> Result<Answers> {
    let settings = &stick.settings;
    let Some(wanted) = settings.disk.as_deref().filter(|disk| !disk.is_empty()) else {
        bail!("unattended needs the disk: add disk = \"/dev/...\" to settings.toml");
    };
    // Names such as `/dev/sda` can point to another disk after a restart.
    if !wanted.starts_with("/dev/disk/by-id/") {
        bail!(
            "unattended: name the disk by its fixed name, /dev/disk/by-id/..., not `{}`. \
             Nothing was changed",
            clean(wanted)
        );
    }
    let Some(found) = find_disk(targets, wanted) else {
        let list: Vec<String> = targets.iter().map(|t| describe(&t.disk)).collect();
        bail!(
            "unattended: `{}` is not a disk to install on. There is: {}",
            clean(wanted),
            list.join("; ")
        );
    };
    let target = &targets[found];
    // Also with `erase`: a stick that stays in the machine never installs again.
    if target.holds == A_HOST {
        bail!(
            "unattended: {} has a vmsitter host on it already. Nothing was changed. To \
             install again, take `unattended` out of settings.toml and answer the steps",
            describe(&target.disk)
        );
    }
    if install_host::shares_serial(&target.disk.path) {
        bail!(
            "unattended: another disk has the serial number of {}, so its fixed name can \
             point to either. Nothing was changed. Answer the steps instead",
            describe(&target.disk)
        );
    }
    if !target.empty && !settings.erase {
        bail!(
            "unattended: {} is not empty ({}). Nothing was changed. To erase it, add \
             erase = true to settings.toml",
            describe(&target.disk),
            target.holds
        );
    }

    let mut answers = Answers::new(stick, targets)?;
    answers.check_names()?;
    if answers.fixed {
        if answers.dns.is_empty() {
            answers.dns = answers.gateway.clone();
        }
        check_network(
            &answers.host_address,
            &answers.vm_address,
            &answers.gateway,
            &answers.dns,
        )?;
    }
    if !spaces(target.disk.size)
        .iter()
        .any(|&(gb, _)| gb == answers.host_gb)
    {
        bail!("host_disk_gb has to be 24, 32 or 64, and leave 64 GB for the VM");
    }
    if answers.keys.is_empty() {
        bail!("unattended needs SSH keys: put them in ssh-keys/ on the stick");
    }
    Ok(answers)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_only_come_from_the_stick() {
        let folder = std::env::temp_dir().join(format!("vmsitter-stick-{}", std::process::id()));
        let (stick, other) = (folder.join("stick"), folder.join("other"));
        fs::create_dir_all(&stick).unwrap();
        fs::create_dir_all(&other).unwrap();
        fs::write(other.join("settings.toml"), "erase = true\n").unwrap();
        let read = read_stick(&[stick, other]);
        fs::remove_dir_all(&folder).unwrap();
        assert!(!read.unwrap().settings.erase);
    }

    #[test]
    fn unattended_does_not_erase_without_erase() {
        let targets = [Target {
            disk: Disk {
                path: "/dev/disk/by-id/vmsitter-test".into(),
                size: 1000 * GB,
                model: String::new(),
            },
            holds: "with Windows".into(),
            empty: false,
            seen: Seen::default(),
        }];
        let mut stick = stick_for("/dev/disk/by-id/vmsitter-test");
        let refused = unattended(&stick, &targets).err().unwrap().to_string();
        assert!(refused.contains("is not empty"), "{refused}");

        stick.settings.erase = true;
        assert!(unattended(&stick, &targets).is_ok());
    }

    fn stick_for(disk: &str) -> Stick {
        Stick {
            settings: Settings {
                unattended: true,
                disk: Some(disk.into()),
                ..Settings::default()
            },
            keys: vec!["ssh-ed25519 AAAA test".into()],
            warnings: Vec::new(),
        }
    }

    #[test]
    fn unattended_takes_a_fixed_name_and_never_a_host() {
        let mut targets = [Target {
            disk: Disk {
                path: "/dev/disk/by-id/vmsitter-test".into(),
                size: 1000 * GB,
                model: String::new(),
            },
            holds: "empty".into(),
            empty: true,
            seen: Seen::default(),
        }];
        let stick = stick_for("/dev/sda");
        let refused = unattended(&stick, &targets).err().unwrap().to_string();
        assert!(refused.contains("fixed name"), "{refused}");

        targets[0].holds = A_HOST.into();
        targets[0].empty = false;
        let mut stick = stick_for("/dev/disk/by-id/vmsitter-test");
        stick.settings.erase = true;
        let refused = unattended(&stick, &targets).err().unwrap().to_string();
        assert!(refused.contains("already"), "{refused}");
    }
}
