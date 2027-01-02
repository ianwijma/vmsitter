//! `vms setup`: prepare the host, prepare the disk, make the VM.
//!
//! Every step can run again: what is there already is left as it is.

use std::fs;
use std::io::{self, BufRead, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::time::Duration;

use anyhow::{Context, Result, bail};

use crate::check::{self, Level};
use crate::disk::{Choice, System};
use crate::run::run;
use crate::settings::{self, Settings};
use crate::{create, disk, lock};

const PROGRAM: &str = "/usr/local/bin/vmsitter";
const START_FILE: &str = "/etc/init.d/vmsitter";
const START_FILE_TEXT: &str = include_str!("../packaging/vmsitter.initd");
const REPOSITORIES: &str = "/etc/apk/repositories";
const PACKAGES: [&str; 11] = [
    // To make a partition in free space next to Alpine.
    "sfdisk",
    "partx",
    "qemu-system-x86_64",
    "qemu-img",
    "libvirt",
    "libvirt-daemon",
    "libvirt-client",
    "libvirt-qemu",
    "lvm2",
    "device-mapper-dmeventd",
    "thin-provisioning-tools",
];

const SHORT: Duration = Duration::from_secs(60);
const LONG: Duration = Duration::from_secs(20 * 60);

pub fn setup(yes: bool) -> Result<()> {
    if !check::is_root() {
        bail!("run `vms setup` as root");
    }
    if !Path::new("/etc/alpine-release").exists() {
        bail!("only Alpine can be the host for now");
    }
    if !Path::new(PROGRAM).exists() {
        bail!("{PROGRAM} is missing: the service runs it. Install with install.sh first");
    }
    let items = check::machine()?;
    check::show(&items);
    if items.iter().any(|item| matches!(item.level, Level::Stop)) {
        bail!("this machine is not ready. Nothing was changed");
    }

    // A power cut while the pool was made: our own is cleared, and made again.
    disk::clear_half_made(Settings::load()?.disk.as_deref())?;

    // The questions come before the lock, which others wait for.
    let old = Settings::load()?;
    let mut settings = Settings::load()?;
    let (choice, host_name) = plan(&mut settings, yes)?;

    // Held until the end, also while making the VM.
    let _lock = lock::lock()?;
    if toml::to_string(&old)? != toml::to_string(&settings)? {
        settings.save()?;
        println!("Saved the settings in {}.", settings::PATH);
    }
    prepare_host(&host_name)?;
    let disk = match choice {
        Target::There(disk) => disk,
        Target::New(Choice::Disk(disk) | Choice::Partition(disk, _)) => disk.path,
        Target::New(Choice::Room(room)) => {
            let made = disk::make_partition(&room)?;
            // From here on the new partition is the disk of the VM.
            settings.disk = Some(made.fixed);
            settings.save()?;
            match made.path {
                Some(path) => path,
                None => {
                    // One restart for both.
                    stall_stats()?;
                    return Err(create::RestartNeeded(
                        "The new partition is there after a restart.",
                    )
                    .into());
                }
            }
        }
    };
    disk::prepare(&disk)?;
    start_service()?;
    let psi = stall_stats()?;
    let made = create::make_vm(&settings);
    // Also after an error. Not when a restart is asked for anyway.
    let restarts = matches!(&made, Err(error) if error.is::<create::RestartNeeded>());
    if let Some(note) = psi.filter(|_| !restarts) {
        println!("{note}");
    }
    made
}

/// Where the VM's disk goes.
enum Target {
    /// Our volume group is on this disk already.
    There(String),
    New(Choice),
}

/// Asks for what is not known, shows what will happen and asks for a yes.
/// Fills in the settings and returns the disk and the name of the host.
fn plan(settings: &mut Settings, yes: bool) -> Result<(Target, String)> {
    let current = fs::read_to_string("/etc/hostname")
        .context("cannot read /etc/hostname")?
        .trim()
        .to_string();
    let mut host_name = settings.host_name.clone().unwrap_or(current.clone());
    if !yes {
        host_name = ask_name("Name of this machine", &host_name)?;
        // Only kept when it was chosen, so that a later rename is not undone.
        if host_name != current || settings.host_name.is_some() {
            settings.host_name = Some(host_name.clone());
        }
    }
    let mut vm_name = settings
        .vm_name
        .clone()
        .unwrap_or_else(|| format!("{host_name}-vm"));
    if !yes {
        vm_name = ask_name("Name of the VM", &vm_name)?;
    }
    for name in [&host_name, &vm_name] {
        if !is_name(name) {
            bail!("`{name}` is not a usable name: letters, numbers and `-`, at most 63");
        }
    }
    settings.vm_name = Some(vm_name.clone());

    let target = match disk::existing()? {
        // Never a question: nothing on it changes.
        Some(found) => Target::There(found),
        None => {
            let choice = choose_disk(settings, yes)?;
            settings.disk = Some(match &choice {
                Choice::Disk(disk) => disk.path.clone(),
                // By its fixed name: `/dev/sda3` can be another one after a restart.
                Choice::Partition(_, fixed) => fixed.clone(),
                Choice::Room(room) => room.disk.path.clone(),
            });
            Target::New(choice)
        }
    };

    if settings.ssh_keys.is_empty() {
        if yes {
            bail!(
                "no SSH keys. Add ssh_keys = [\"ssh-ed25519 ...\"] to {}",
                settings::PATH
            );
        }
        settings.ssh_keys = ask_keys()?;
    }
    for key in &settings.ssh_keys {
        if !is_key(key) {
            bail!("this is not a public SSH key: {key}");
        }
    }

    println!("\nThe plan:");
    if host_name == current {
        println!("  Machine:  {host_name}");
    } else {
        println!("  Machine:  {host_name} (renamed from {current})");
    }
    println!("  VM:       {vm_name}, Ubuntu Desktop");
    match &target {
        Target::There(disk) => {
            println!("  Disk:     the VM's disk on {disk} is already there and is kept");
        }
        Target::New(Choice::Disk(disk)) => {
            println!("  Disk:     {disk} becomes the VM's disk (it is empty)");
        }
        Target::New(Choice::Partition(part, _)) => {
            println!("  Disk:     the partition {part} becomes the VM's disk (it is empty).");
            println!("            The rest of that disk stays as it is");
        }
        Target::New(Choice::Room(room)) => {
            println!("  Disk:     {}. Alpine is on it and stays.", room.disk);
            println!(
                "            A new partition of {} GB, in the free space at its end,",
                room.size() / 1_000_000_000
            );
            println!("            becomes the VM's disk. The other partitions stay as they are");
        }
    }
    println!("  SSH keys: {}", settings.ssh_keys.len());
    println!("  Install:  QEMU, libvirt, LVM and the vmsitter service\n");
    if !yes {
        let answer = ask("Go on? (yes/no)", "no")?;
        if !["y", "yes"].contains(&answer.to_lowercase().as_str()) {
            bail!("nothing was changed");
        }
    }
    Ok((target, host_name))
}

fn choose_disk(settings: &Settings, yes: bool) -> Result<Choice> {
    let system = System::read()?;
    let from_settings = settings.disk.clone().unwrap_or_default();
    if yes {
        if from_settings.is_empty() {
            bail!("no disk. Add disk = \"/dev/...\" to {}", settings::PATH);
        }
        return system.choose(&from_settings);
    }

    let (choices, why) = system.choices()?;
    if choices.is_empty() {
        let why = why.map(|why| format!("\n{why}")).unwrap_or_default();
        bail!(
            "no empty disk or partition of at least 64 GB, and no room next to Alpine. \
             Nothing was changed{why}"
        );
    }
    println!("What the VM can go on:");
    for choice in &choices {
        println!("  {choice}");
    }
    // An empty disk wins over room next to Alpine.
    let mut default = from_settings;
    if default.is_empty()
        && choices.len() > 1
        && let Choice::Disk(disk) = &choices[0]
    {
        default = disk.path.clone();
    }
    loop {
        let path = ask("Disk for the VM (`/dev/...`)", &default)?;
        if path.is_empty() {
            continue;
        }
        match system.choose(&path) {
            Ok(choice) => return Ok(choice),
            Err(error) => println!("{error:#}"),
        }
    }
}

fn ask_keys() -> Result<Vec<String>> {
    let found: Vec<String> = fs::read_to_string("/root/.ssh/authorized_keys")
        .unwrap_or_default()
        .lines()
        .map(str::trim)
        .filter(|line| is_key(line))
        .map(String::from)
        .collect();
    if !found.is_empty() {
        println!("Keys that can log in to this machine now:");
        for key in &found {
            println!("  {key}");
        }
        let answer = ask("Use these for the VM? (yes/no)", "yes")?;
        if ["y", "yes"].contains(&answer.to_lowercase().as_str()) {
            return Ok(found);
        }
    }
    println!("Paste your public SSH keys, one per line. An empty line ends.");
    let mut keys = Vec::new();
    loop {
        let key = ask("Key", "")?;
        if key.is_empty() && !keys.is_empty() {
            return Ok(keys);
        }
        if is_key(&key) {
            keys.push(key);
        } else {
            println!("That is not a public SSH key. It starts with, for example, ssh-ed25519");
        }
    }
}

fn is_key(key: &str) -> bool {
    let mut words = key.split_whitespace();
    let kind = words.next().unwrap_or("");
    ["ssh-", "ecdsa-", "sk-"]
        .iter()
        .any(|start| kind.starts_with(start))
        && words.next().is_some()
}

pub fn is_name(name: &str) -> bool {
    (1..=63).contains(&name.len())
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        && !name.starts_with('-')
        && !name.ends_with('-')
}

fn ask_name(question: &str, default: &str) -> Result<String> {
    loop {
        let name = ask(question, default)?;
        if is_name(&name) {
            return Ok(name);
        }
        println!("Use letters, numbers and `-`, at most 63");
    }
}

/// One question. An empty answer gives the default.
fn ask(question: &str, default: &str) -> Result<String> {
    if default.is_empty() {
        print!("{question}: ");
    } else {
        print!("{question} [{default}]: ");
    }
    io::stdout().flush()?;
    let mut answer = String::new();
    if io::stdin().lock().read_line(&mut answer)? == 0 {
        bail!(
            "no answer. Without a person, use `vms setup --yes` with a full {}",
            settings::PATH
        );
    }
    let answer = answer.trim();
    Ok(if answer.is_empty() { default } else { answer }.to_string())
}

fn prepare_host(host_name: &str) -> Result<()> {
    if fs::read_to_string("/etc/hostname")?.trim() != host_name {
        run("setup-hostname", &[host_name], SHORT)?;
        run("hostname", &[host_name], SHORT)?;
    }

    println!("Installing QEMU, libvirt and LVM...");
    add_community()?;
    run("apk", &["update", "-q"], LONG)?;
    let mut install = vec!["add", "-q"];
    install.extend(PACKAGES);
    run("apk", &install, LONG)?;

    if !Path::new("/dev/kvm").exists() {
        // The one that does not fit this CPU fails, so the file is what counts.
        let _ = run("modprobe", &["kvm_intel"], SHORT);
        let _ = run("modprobe", &["kvm_amd"], SHORT);
        if !Path::new("/dev/kvm").exists() {
            bail!("/dev/kvm is missing. Switch on VT-x or AMD-V in the BIOS");
        }
    }

    // `lvm` switches the pool on at boot.
    run("rc-update", &["-q", "add", "lvm", "boot"], SHORT)?;
    run("rc-update", &["-q", "add", "libvirtd", "default"], SHORT)?;
    run("rc-service", &["-q", "libvirtd", "start"], SHORT)?;
    Ok(())
}

/// libvirt and QEMU are in Alpine's community list, which is not always on.
fn add_community() -> Result<()> {
    let text =
        fs::read_to_string(REPOSITORIES).with_context(|| format!("cannot read {REPOSITORIES}"))?;
    let lines = || {
        text.lines()
            .map(str::trim)
            .filter(|line| !line.starts_with('#'))
    };
    if lines().any(|line| line.ends_with("/community")) {
        return Ok(());
    }
    let community = lines()
        .find_map(|line| line.strip_suffix("/main"))
        .with_context(|| format!("add Alpine's community list to {REPOSITORIES}"))?;
    let text = format!("{}\n{community}/community\n", text.trim_end());
    fs::write(REPOSITORIES, text).with_context(|| format!("cannot write {REPOSITORIES}"))
}

fn start_service() -> Result<()> {
    println!("Switching on the vmsitter service...");
    fs::create_dir_all("/var/lib/vmsitter").context("cannot make /var/lib/vmsitter")?;
    fs::write(START_FILE, START_FILE_TEXT).with_context(|| format!("cannot write {START_FILE}"))?;
    fs::set_permissions(START_FILE, fs::Permissions::from_mode(0o755))
        .with_context(|| format!("cannot change {START_FILE}"))?;
    run("rc-update", &["-q", "add", "vmsitter", "default"], SHORT)?;
    run("rc-service", &["-q", "vmsitter", "restart"], SHORT)?;
    Ok(())
}

/// Alpine has the stall stats off. Switches them on for the next start, and
/// returns what to tell when they are not on yet.
fn stall_stats() -> Result<Option<String>> {
    let running = fs::read_to_string("/proc/cmdline").context("cannot read /proc/cmdline")?;
    if running.split_whitespace().any(|word| word == "psi=1") {
        return Ok(None);
    }
    // extlinux starts a machine with a BIOS, GRUB one with UEFI.
    let extlinux = add_psi("/etc/update-extlinux.conf", "default_kernel_opts=")?;
    if extlinux {
        run("update-extlinux", &[], LONG)?;
    }
    let grub = add_psi("/etc/default/grub", "GRUB_CMDLINE_LINUX_DEFAULT=")?;
    if grub {
        run("grub-mkconfig", &["-o", "/boot/grub/grub.cfg"], LONG)?;
    }
    Ok(Some(if extlinux || grub {
        "The stall stats work after the next restart of this machine. Restart when it suits you."
            .to_string()
    } else {
        "For the stall stats, add psi=1 to the start line of this machine and restart it."
            .to_string()
    }))
}

/// Adds `psi=1` inside the quotes of `key="..."`. False when there is no such line.
fn add_psi(file: &str, key: &str) -> Result<bool> {
    let Ok(text) = fs::read_to_string(file) else {
        return Ok(false);
    };
    let start = format!("{key}\"");
    let mut found = false;
    let lines: Vec<String> = text
        .lines()
        .map(|line| match line.strip_prefix(&start) {
            Some(rest) => {
                found = true;
                if rest.contains("psi=1") {
                    line.to_string()
                } else {
                    format!("{start}psi=1 {rest}")
                }
            }
            None => line.to_string(),
        })
        .collect();
    if found {
        fs::write(file, lines.join("\n") + "\n").with_context(|| format!("cannot write {file}"))?;
    }
    Ok(found)
}
