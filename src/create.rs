//! Make the VM.

use std::fs::{self, File};
use std::io::Read;
use std::path::Path;
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use serde_json::json;

use crate::run::run;
use crate::settings::Settings;
use crate::{gate, ssh};

const IMAGE_URL: &str = "https://cloud-images.ubuntu.com/releases/26.04/release";
const IMAGE_NAME: &str = "ubuntu-26.04-server-cloudimg-amd64.img";
const STATE: &str = "/var/lib/vmsitter";
const IMAGES: &str = "/var/lib/vmsitter/images";
const SEED: &str = "/var/lib/vmsitter/seed.iso";
const XML: &str = "/var/lib/vmsitter/vm.xml";
pub const DISK: &str = "/dev/vmsitter/vm";
/// There while we write a new VM to the disk.
pub const CREATING: &str = "/var/lib/vmsitter/creating";
const CONSOLE_LOG: &str = "/var/log/vmsitter-console.log";
const GUEST_SCRIPT: &str = include_str!("../guest/setup.sh");

const SHORT: Duration = Duration::from_secs(30);
const LONG: Duration = Duration::from_secs(30 * 60);
/// The first start installs packages, which can be slow.
const FIRST_START: Duration = Duration::from_secs(30 * 60);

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
    show_addresses()
}

/// What this part needs on the host, also after a restart.
fn prepare_host() -> Result<()> {
    run(
        "apk",
        &[
            "add",
            "-q",
            "qemu-img",
            "openssh-client-default",
            "openssh-keygen",
            "socat",
            "xorriso",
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
    if settings.ssh_keys.is_empty() {
        bail!("no SSH keys in the settings: you could not log in to the VM");
    }
    let card = network_card()?;
    let memory = match settings.memory_mb {
        Some(memory) => memory,
        None => default_memory()?,
    };

    // A lost libvirt definition must never erase a VM. With the marker, we were
    // the ones writing to the disk, and an interrupted setup goes on.
    if !Path::new(CREATING).exists() && !is_blank(DISK)? {
        bail!(
            "{DISK} holds data, but libvirt does not know the VM. Nothing was changed.\n\
             To really start over and lose everything on it: `blkdiscard -f {DISK}`, then `vms setup`"
        );
    }

    // Everything that can fail comes before the disk is emptied.
    fs::create_dir_all(IMAGES).with_context(|| format!("cannot make {IMAGES}"))?;
    make_seed(settings, &make_key()?)?;
    let image = download_image()?;

    println!("Writing Ubuntu to the disk of the VM...");
    // Empty all of it, so nothing of an earlier VM stays behind.
    fs::write(CREATING, "").with_context(|| format!("cannot write {CREATING}"))?;
    run("blkdiscard", &[DISK], LONG)?;
    run(
        "qemu-img",
        &[
            "convert",
            "-n",
            "--target-is-zero",
            "-O",
            "raw",
            &image,
            DISK,
        ],
        LONG,
    )?;

    fs::write(XML, domain(&card, memory)?).with_context(|| format!("cannot write {XML}"))?;
    virsh(&["define", XML])?;
    fs::remove_file(CREATING).with_context(|| format!("cannot remove {CREATING}"))?;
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
fn make_key() -> Result<String> {
    if !Path::new(ssh::KEY).exists() {
        fs::create_dir_all("/etc/vmsitter").context("cannot make /etc/vmsitter")?;
        run(
            "ssh-keygen",
            &[
                "-q",
                "-t",
                "ed25519",
                "-N",
                "",
                "-C",
                "vmsitter",
                "-f",
                ssh::KEY,
            ],
            SHORT,
        )?;
    }
    Ok(run("ssh-keygen", &["-y", "-f", ssh::KEY], SHORT)?
        .trim()
        .to_string())
}

/// The small disk from which cloud-init reads the name, the keys and our script.
fn make_seed(settings: &Settings, host_key: &str) -> Result<()> {
    let name = match &settings.vm_name {
        Some(name) => name.clone(),
        None => {
            let host = fs::read_to_string("/proc/sys/kernel/hostname")?;
            format!("{}-vm", host.trim())
        }
    };
    let mut keys = settings.ssh_keys.clone();
    keys.push(host_key.to_string());

    // JSON is also YAML, and needs no escaping by hand.
    let user_data = json!({
        "hostname": name,
        "disable_root": false,
        "ssh_authorized_keys": keys,
        "write_files": [{
            "path": "/usr/local/sbin/vmsitter-guest-setup",
            "permissions": "0755",
            "content": GUEST_SCRIPT,
        }],
        "runcmd": [["/usr/local/sbin/vmsitter-guest-setup"]],
    });
    // A new id makes cloud-init treat a new disk as a first start.
    let id = std::time::UNIX_EPOCH.elapsed()?.as_secs();
    let meta_data = json!({ "instance-id": format!("vmsitter-{id}"), "local-hostname": name });

    let user_file = format!("{STATE}/user-data");
    let meta_file = format!("{STATE}/meta-data");
    fs::write(&user_file, format!("#cloud-config\n{user_data}\n"))?;
    fs::write(&meta_file, format!("{meta_data}\n"))?;
    run(
        "xorriso",
        &[
            "-as", "mkisofs", "-quiet", "-output", SEED, "-volid", "cidata", "-joliet", "-rock",
            &user_file, &meta_file,
        ],
        SHORT,
    )?;
    Ok(())
}

/// Downloads the Ubuntu image, unless the one we have is still the newest.
pub fn download_image() -> Result<String> {
    let sums = run(
        "wget",
        &[
            "-q",
            "-T",
            "60",
            "-O",
            "-",
            &format!("{IMAGE_URL}/SHA256SUMS"),
        ],
        Duration::from_secs(120),
    )?;
    let wanted = sums
        .lines()
        .find_map(|line| {
            let (sum, name) = line.split_once(' ')?;
            (name.trim_start_matches([' ', '*']) == IMAGE_NAME).then_some(sum)
        })
        .with_context(|| format!("no checksum for {IMAGE_NAME}"))?;

    let image = format!("{IMAGES}/{IMAGE_NAME}");
    if Path::new(&image).exists() && checksum(&image)? == wanted {
        return Ok(image);
    }

    println!("Downloading Ubuntu 26.04 (about 850 MB)...");
    let part = format!("{image}.part");
    run(
        "wget",
        &[
            "-q",
            // Goes on where an earlier try stopped.
            "-c",
            "-T",
            "60",
            "-O",
            &part,
            &format!("{IMAGE_URL}/{IMAGE_NAME}"),
        ],
        LONG,
    )?;
    if checksum(&part)? != wanted {
        fs::remove_file(&part)?;
        bail!("the Ubuntu download is damaged (wrong checksum). Run setup again");
    }
    fs::rename(&part, &image)?;
    Ok(image)
}

fn checksum(file: &str) -> Result<String> {
    let output = run("sha256sum", &[file], LONG)?;
    Ok(output.split_whitespace().next().unwrap_or("").to_string())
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

fn domain(card: &str, memory: u64) -> Result<String> {
    // The same on every wipe, so the VM keeps its address. Differs per host, and
    // from the host's own: in a VM that one often starts with 52:54:00 too.
    let address = format!("/sys/class/net/{card}/address");
    let address = fs::read_to_string(&address).with_context(|| format!("cannot read {address}"))?;
    let tail = address
        .trim()
        .get(9..)
        .context("the network card has no MAC address")?;
    let mac = format!("52:76:6d:{tail}");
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
    <disk type='file' device='cdrom'>
      <driver name='qemu' type='raw'/>
      <source file='{SEED}'/>
      <target dev='sda' bus='sata'/>
      <readonly/>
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
    <video><model type='vga'/></video>
    <memballoon model='none'/>
    <rng model='virtio'><backend model='random'>/dev/urandom</backend></rng>
  </devices>
</domain>
"
    ))
}

fn wait_until_it_answers() -> Result<()> {
    println!("Waiting for the VM. The first start takes a few minutes...");
    let start = Instant::now();
    let left = || FIRST_START.saturating_sub(start.elapsed());

    while let Err(error) = ssh::in_vm("true", SHORT) {
        if left().is_zero() {
            return Err(error)
                .with_context(|| format!("the VM does not answer. See {CONSOLE_LOG}"));
        }
        thread::sleep(Duration::from_secs(5));
    }
    // Ends with an error when the first start had one.
    if let Err(error) = ssh::in_vm("cloud-init status --wait --long", left()) {
        println!("The first start of the VM reported a problem: {error:#}");
    }
    let ping = || {
        let ping = r#"{"execute":"guest-ping"}"#;
        virsh(&["qemu-agent-command", "vmsitter", ping])
    };
    if ping().is_err() {
        // The first start could not install it, for example without internet.
        println!("No guest agent. Running the script in the VM again...");
        if let Err(error) = ssh::in_vm("/usr/local/sbin/vmsitter-guest-setup", LONG) {
            println!("The script failed: {error:#}");
        }
        thread::sleep(Duration::from_secs(5));
        ping().context(
            "the guest agent is not there. Has the VM no internet? \
             Some switches and providers allow only one machine per port",
        )?;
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
    println!("Log in with `vms ssh`, or over SSH as root or ubuntu.");
    Ok(())
}

fn virsh(args: &[&str]) -> Result<String> {
    let mut all = vec!["-c", "qemu:///system"];
    all.extend_from_slice(args);
    run("virsh", &all, Duration::from_secs(120))
}
