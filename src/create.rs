//! Make the VM: Ubuntu Desktop, put on its disk by Ubuntu's own installer.

use std::fs::{self, File};
use std::io::Read;
use std::path::Path;
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};

use crate::run::run;
use crate::settings::Settings;
use crate::{desktop, gate, progress, setup, ssh};

const STATE: &str = "/var/lib/vmsitter";
const XML: &str = "/var/lib/vmsitter/vm.xml";
pub const DISK: &str = "/dev/vmsitter/vm";
/// There while we write a new VM to the disk.
pub const CREATING: &str = "/var/lib/vmsitter/creating";
const CONSOLE_LOG: &str = "/var/log/vmsitter-console.log";
/// Less than this and Ubuntu Desktop does not install and run well, in MiB.
pub const MIN_MEMORY: u64 = 2700;

const SHORT: Duration = Duration::from_secs(30);
const LONG: Duration = Duration::from_secs(30 * 60);
/// A start of the installed Ubuntu.
const FIRST_START: Duration = Duration::from_secs(15 * 60);

/// Makes the VM, starts it and waits until it answers.
///
/// A VM that is already there is left alone, disk and all. To make it again,
/// undefine it and empty the disk first, as `vms wipe` does: a disk with data is
/// refused, unless an earlier run was interrupted while writing it. The caller
/// holds the lock.
pub fn make_vm(settings: &Settings) -> Result<()> {
    prepare_host()?;
    if virsh(&["list", "--all", "--name"])?
        .lines()
        .any(|name| name.trim() == "vmsitter")
    {
        println!("The VM is already there. Its disk is left alone.");
        // It is only made once its disk is written. A run cut off right after that
        // can leave the marker, and the guard leaves the VM alone while it is there.
        let _ = fs::remove_file(CREATING);
    } else {
        create(settings)?;
    }

    if ["stopped", "disabled"]
        .iter()
        .any(|file| Path::new(STATE).join(file).exists())
    {
        println!("The VM was stopped or disabled, so it is not started.");
        return Ok(());
    }
    if virsh(&["domstate", "vmsitter"])?.trim() == "shut off" {
        virsh(&["start", "vmsitter"])?;
    }
    wait_until_it_answers()?;
    // So `vms` works in there right away. The service keeps it current from then on.
    if let Err(error) = gate::install() {
        println!("`vms` is not in the VM yet, the service tries again: {error:#}");
    }
    // The tools for the VM go here: it runs, and setup still holds the lock.
    show_addresses()
}

/// Whether there is a whole VM: it has a definition and no half written disk.
pub fn is_made() -> bool {
    Path::new(XML).exists() && !Path::new(CREATING).exists()
}

/// Everything that can fail before a new VM is made, without touching a disk:
/// the host's packages, the settings and the Ubuntu ISO. A wipe asks this
/// before anything is lost.
pub fn ready(settings: &Settings) -> Result<()> {
    prepare_host()?;
    plan(settings)?;
    desktop::archive_answers()?;
    desktop::iso()?;
    Ok(())
}

/// What the new VM gets. Fails on a setting that cannot work.
struct Plan {
    name: String,
    card: String,
    mac: String,
    memory: u64,
}

fn plan(settings: &Settings) -> Result<Plan> {
    if settings.ssh_keys.is_empty() {
        bail!("no SSH keys in the settings: you could not log in to the VM");
    }
    // One key on each line of `authorized_keys`.
    if settings
        .ssh_keys
        .iter()
        .any(|key| key.chars().any(char::is_control))
    {
        bail!("an SSH key in the settings has more than one line");
    }
    let name = match &settings.vm_name {
        Some(name) => name.clone(),
        None => {
            let host = fs::read_to_string("/proc/sys/kernel/hostname")?;
            format!("{}-vm", host.trim())
        }
    };
    if !setup::is_name(&name) {
        bail!("`{name}` is not a usable name for the VM: letters, numbers and `-`, at most 63");
    }
    let memory = match settings.memory_mb {
        Some(memory) => memory,
        None => default_memory()?,
    };
    if memory < MIN_MEMORY {
        bail!("{memory} MB of memory is too little for Ubuntu Desktop: {MIN_MEMORY} MB is needed");
    }
    let card = network_card()?;
    let mac = mac(&card)?;
    let plan = Plan {
        name,
        card,
        mac,
        memory,
    };
    desktop::check(&desktop_machine(settings, &plan, ""))?;
    Ok(plan)
}

fn desktop_machine<'a>(
    settings: &'a Settings,
    plan: &'a Plan,
    host_key: &'a str,
) -> desktop::Machine<'a> {
    desktop::Machine {
        settings,
        name: &plan.name,
        card: &plan.card,
        mac: &plan.mac,
        memory_mb: plan.memory,
        disk: DISK,
        host_key,
    }
}

/// What this part needs on the host, also after a restart.
fn prepare_host() -> Result<()> {
    run(
        "apk",
        &[
            "add",
            "-q",
            "qemu-img",
            // The screen of a desktop.
            "qemu-hw-display-virtio-vga",
            "openssh-client-default",
            "openssh-keygen",
            "socat",
            "xorriso",
            // To check Ubuntu's signature.
            "gpgv",
        ],
        LONG,
    )?;

    let modules = ["tun", "macvlan", "macvtap", "vhost_net", "vhost_vsock"];
    fs::create_dir_all("/etc/modules-load.d")?;
    fs::write(
        "/etc/modules-load.d/vmsitter.conf",
        format!("{}\n", modules.join("\n")),
    )
    .context("cannot write /etc/modules-load.d/vmsitter.conf")?;
    for module in modules {
        if let Err(error) = run("modprobe", &[module], SHORT) {
            let kernel = fs::read_to_string("/proc/sys/kernel/osrelease")?;
            if module == "vhost_vsock" && kernel.trim().ends_with("-virt") {
                return change_kernel();
            }
            return Err(error);
        }
    }
    Ok(())
}

/// Alpine picks its small `virt` kernel when it is installed in a VM, such as a
/// devbox. That one cannot do the direct line, the normal `lts` kernel can.
fn change_kernel() -> Result<()> {
    println!("This kernel cannot do the direct line to the VM. Installing Alpine's normal one...");
    // A VM needs no firmware, and the full set is large.
    run(
        "apk",
        &["add", "-q", "linux-lts", "linux-firmware-none"],
        LONG,
    )?;

    const BOOT: &str = "/etc/update-extlinux.conf";
    let Ok(config) = fs::read_to_string(BOOT) else {
        start_lts_with_grub()?;
        return Err(RestartNeeded("The new kernel starts after a restart.").into());
    };
    let config: String = config
        .lines()
        .map(|line| {
            let line = if line.starts_with("default=") {
                "default=lts"
            } else {
                line
            };
            format!("{line}\n")
        })
        .collect();
    fs::write(BOOT, config).with_context(|| format!("cannot write {BOOT}"))?;
    run("update-extlinux", &[], LONG)?;
    Err(RestartNeeded("The new kernel starts after a restart.").into())
}

/// A machine with UEFI starts with GRUB, which keeps `virt` as its first choice.
fn start_lts_with_grub() -> Result<()> {
    const DEFAULTS: &str = "/etc/default/grub";
    const TOP: &str = "GRUB_TOP_LEVEL=";
    let Ok(config) = fs::read_to_string(DEFAULTS) else {
        bail!("make linux-lts the kernel that starts, restart, and run `vms setup` again");
    };
    let mut lines: Vec<&str> = config
        .lines()
        .filter(|line| !line.starts_with(TOP))
        .collect();
    lines.push("GRUB_TOP_LEVEL=\"/boot/vmlinuz-lts\"");
    fs::write(DEFAULTS, lines.join("\n") + "\n")
        .with_context(|| format!("cannot write {DEFAULTS}"))?;
    run("grub-mkconfig", &["-o", "/boot/grub/grub.cfg"], LONG)?;
    Ok(())
}

/// Not a failure: setup did its part, and goes on after a restart. `main` shows it
/// as that, with its own exit code. It holds what the restart is for.
#[derive(Debug)]
pub struct RestartNeeded(pub &'static str);

impl RestartNeeded {
    pub const EXIT_CODE: u8 = 3;
}

impl std::fmt::Display for RestartNeeded {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(
            f,
            "RESTART NEEDED, nothing failed. {}\n\
             Restart this machine now (`reboot`), then run `vms setup` again \
             (agents: `vms setup --yes`).",
            self.0
        )
    }
}

impl std::error::Error for RestartNeeded {}

fn create(settings: &Settings) -> Result<()> {
    let plan = plan(settings)?;

    // A lost libvirt definition must never erase a VM. With the marker, we were
    // the ones writing to the disk, and an interrupted setup goes on.
    if !Path::new(CREATING).exists() && !is_blank(DISK)? {
        bail!(
            "{DISK} holds data, but libvirt does not know the VM. Nothing was changed.\n\
             To really start over and lose everything on it: `blkdiscard -f {DISK}`, then `vms setup`"
        );
    }

    // Everything that can fail comes before the disk is emptied.
    let host_key = make_key()?;
    desktop::archive_answers()?;
    let iso = desktop::iso()?;
    desktop::stop_installer()?;

    // Empty all of it, so nothing of an earlier VM stays behind.
    fs::write(CREATING, "").with_context(|| format!("cannot write {CREATING}"))?;
    let _ = fs::remove_file(ssh::DESKTOP);
    run("blkdiscard", &["-f", DISK], LONG)?;
    desktop::install(&iso, &desktop_machine(settings, &plan, &host_key))?;

    // Only now: a VM that is defined has a whole system on its disk.
    fs::write(ssh::DESKTOP, "").with_context(|| format!("cannot write {}", ssh::DESKTOP))?;
    fs::write(XML, domain(&plan)?).with_context(|| format!("cannot write {XML}"))?;
    virsh(&["define", XML])?;
    fs::remove_file(CREATING).with_context(|| format!("cannot remove {CREATING}"))?;
    // What an earlier version kept for Ubuntu Server. No VM uses it any more.
    for old in [
        "images/ubuntu-26.04-server-cloudimg-amd64.img",
        "seed.iso",
        "user-data",
        "meta-data",
    ] {
        let _ = fs::remove_file(Path::new(STATE).join(old));
    }
    Ok(())
}

/// Whether the start of the disk is all zeros, as on a new or emptied one.
fn is_blank(disk: &str) -> Result<bool> {
    let mut start = Vec::new();
    File::open(disk)
        .and_then(|file| file.take(1024 * 1024).read_to_end(&mut start))
        .with_context(|| format!("cannot read {disk}"))?;
    Ok(start.iter().all(|&byte| byte == 0))
}

/// The key from the host to the VM. Returns the public half.
///
/// A power cut can leave half a key. Such a one is made again: this only runs before
/// a VM is made, so no VM has it yet.
fn make_key() -> Result<String> {
    make_key_at(Path::new(ssh::KEY))
}

fn make_key_at(key: &Path) -> Result<String> {
    let file = key.to_string_lossy();
    let public = || run("ssh-keygen", &["-y", "-P", "", "-f", &file], SHORT);
    if let Ok(found) = public() {
        return Ok(found.trim().to_string());
    }
    let folder = key.parent().context("the key has no folder")?;
    let half = format!("{file}.pub");
    fs::create_dir_all(folder).with_context(|| format!("cannot make {}", folder.display()))?;
    for old in [key, Path::new(&half)] {
        match fs::remove_file(old) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                return Err(error).with_context(|| format!("cannot remove {}", old.display()));
            }
            _ => {}
        }
    }
    run(
        "ssh-keygen",
        &[
            "-q", "-t", "ed25519", "-N", "", "-C", "vmsitter", "-f", &file,
        ],
        SHORT,
    )?;
    // On the disk before anything relies on it.
    for written in [key, Path::new(&half), folder] {
        File::open(written)
            .and_then(|written| written.sync_all())
            .with_context(|| format!("cannot write {} to the disk", written.display()))?;
    }
    Ok(public()?.trim().to_string())
}

/// The network card with the default route. The VM gets its own address on it.
fn network_card() -> Result<String> {
    fs::read_to_string("/proc/net/route")?
        .lines()
        .find_map(|line| {
            let mut fields = line.split_whitespace();
            let card = fields.next()?;
            (fields.next()? == "00000000").then(|| card.to_string())
        })
        .context("no network: there is no default route")
}

/// Everything, minus 1 GB, or minus 2 GB above 64 GB.
fn default_memory() -> Result<u64> {
    let total = fs::read_to_string("/proc/meminfo")?
        .lines()
        .find_map(|line| line.strip_prefix("MemTotal:"))
        .and_then(|value| value.split_whitespace().next()?.parse::<u64>().ok())
        .context("cannot read the memory size")?
        / 1024;
    let host = if total > 64 * 1024 { 2048 } else { 1024 };
    Ok(total.saturating_sub(host))
}

/// The VM's MAC address. The same on every wipe, so the VM keeps its address.
/// Differs per host, and from the host's own: in a VM that one often starts with
/// 52:54:00 too.
fn mac(card: &str) -> Result<String> {
    let address = format!("/sys/class/net/{card}/address");
    let address = fs::read_to_string(&address).with_context(|| format!("cannot read {address}"))?;
    let tail = address
        .trim()
        .get(9..)
        .context("the network card has no MAC address")?;
    Ok(format!("52:76:6d:{tail}"))
}

fn domain(plan: &Plan) -> Result<String> {
    let Plan {
        card, mac, memory, ..
    } = plan;
    let cpus = thread::available_parallelism()?;
    let product = crate::role::VM_PRODUCT_NAME;
    let cid = ssh::CID;

    Ok(format!(
        "<domain type='kvm'>
  <name>vmsitter</name>
  <memory unit='MiB'>{memory}</memory>
  <vcpu>{cpus}</vcpu>
  <sysinfo type='smbios'>
    <system><entry name='product'>{product}</entry></system>
  </sysinfo>
  <os>
    <type arch='x86_64' machine='q35'>hvm</type>
    <boot dev='hd'/>
    <smbios mode='sysinfo'/>
  </os>
  <features><acpi/><apic/></features>
  <cpu mode='host-passthrough'/>
  <devices>
    <disk type='block' device='disk'>
      <driver name='qemu' type='raw' cache='none' discard='unmap'/>
      <source dev='{DISK}'/>
      <target dev='vda' bus='virtio'/>
    </disk>
    <interface type='direct'>
      <mac address='{mac}'/>
      <source dev='{card}' mode='bridge'/>
      <model type='virtio'/>
    </interface>
    <vsock model='virtio'>
      <cid auto='no' address='{cid}'/>
    </vsock>
    <serial type='pty'>
      <log file='{CONSOLE_LOG}' append='on'/>
    </serial>
    <console type='pty'/>
    <channel type='unix'>
      <target type='virtio' name='org.qemu.guest_agent.0'/>
    </channel>
    <graphics type='vnc' listen='127.0.0.1'/>
    <video><model type='virtio'/></video>
    <memballoon model='none'/>
    <rng model='virtio'><backend model='random'>/dev/urandom</backend></rng>
  </devices>
</domain>
"
    ))
}

fn wait_until_it_answers() -> Result<()> {
    let _progress = progress::step("Waiting for the VM, this takes a few minutes");
    let start = Instant::now();
    let left = || FIRST_START.saturating_sub(start.elapsed());

    while let Err(error) = ssh::in_vm("true", SHORT) {
        if left().is_zero() {
            return Err(error)
                .with_context(|| format!("the VM does not answer. See {CONSOLE_LOG}"));
        }
        thread::sleep(Duration::from_secs(5));
    }
    // Ends with an error when the first start had one. Only 1 is that: 2 is a
    // warning, and the Desktop has those.
    let first_start = "! command -v cloud-init >/dev/null || \
                       { cloud-init status --wait --long >/dev/null; [ $? != 1 ]; }";
    if let Err(error) = ssh::in_vm(first_start, left()) {
        println!("The first start of the VM reported a problem: {error:#}");
    }
    let ping = || {
        let ping = r#"{"execute":"guest-ping"}"#;
        virsh(&["qemu-agent-command", "vmsitter", ping])
    };
    // SSH can be there a moment before the guest agent is.
    let until = Instant::now() + Duration::from_secs(60);
    let mut answer = ping();
    while answer.is_err() && Instant::now() < until {
        thread::sleep(Duration::from_secs(5));
        answer = ping();
    }
    if answer.is_err() {
        // A VM with Ubuntu Server from an earlier version installs it with this
        // script, and could not, for example without internet.
        println!("No guest agent. Trying the first start's script in the VM again...");
        if let Err(error) = ssh::in_vm("/usr/local/sbin/vmsitter-guest-setup", LONG) {
            println!("That failed: {error:#}");
        }
        thread::sleep(Duration::from_secs(5));
        ping().context("the guest agent is not there. Look at the VM with `vms screen`")?;
    }
    println!("The VM answers after {}s.", start.elapsed().as_secs());
    Ok(())
}

fn show_addresses() -> Result<()> {
    let card = network_card()?;
    let host = run("ip", &["-4", "-o", "addr", "show", "dev", &card], SHORT)?;
    let host = host
        .split_whitespace()
        .skip_while(|word| *word != "inet")
        .nth(1)
        .and_then(|address| address.split('/').next());

    let cards = virsh(&["domiflist", "vmsitter"])?;
    let mac = cards
        .lines()
        .find(|line| line.contains("direct"))
        .and_then(|line| line.split_whitespace().last())
        .context("the VM has no network card")?;
    let guest = virsh(&["domifaddr", "vmsitter", "--source", "agent"])?;
    let guest = guest.lines().find_map(|line| {
        let fields: Vec<&str> = line.split_whitespace().collect();
        match fields[..] {
            [_, found, "ipv4", address] if found == mac => address.split('/').next(),
            _ => None,
        }
    });

    println!("Host: {}", host.unwrap_or("no address"));
    println!("VM:   {}", guest.unwrap_or("no address yet"));
    println!(
        "Log in with `vms ssh`, or over SSH as {}.",
        if Path::new(ssh::DESKTOP).exists() {
            "`agent`"
        } else {
            "root or ubuntu"
        }
    );
    Ok(())
}

fn virsh(args: &[&str]) -> Result<String> {
    let mut all = vec!["-c", "qemu:///system"];
    all.extend_from_slice(args);
    run("virsh", &all, Duration::from_secs(120))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn half_a_key_is_made_again() {
        let folder = std::env::temp_dir().join(format!("vmsitter-key-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        let key = folder.join("vm_key");
        let first = make_key_at(&key).unwrap();
        // A whole key stays.
        assert_eq!(make_key_at(&key).unwrap(), first);
        // What a power cut leaves.
        for left in ["", "-----BEGIN OPENSSH PRIVATE KEY-----\nb3Blbn"] {
            fs::write(&key, left).unwrap();
            let next = make_key_at(&key).unwrap();
            assert!(next.starts_with("ssh-ed25519 ") && next != first);
        }
        fs::remove_dir_all(&folder).unwrap();
    }
}
