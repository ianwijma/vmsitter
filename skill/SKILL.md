---
name: vmsitter
description: Install and run vmsitter on a fresh Alpine machine over SSH - one guarded Ubuntu Desktop VM with crash recovery, snapshots and updates. Use when asked to set up, use, check or repair a vmsitter machine, or when you work inside a "vmsitter VM".
---

# vmsitter

vmsitter turns a machine into a **host** (Alpine) that guards **one VM with the full Ubuntu 26.04 Desktop**. You work in the VM, as the user `agent`. The host restarts it when it dies or hangs, keeps snapshots of its disk, and collects stats. The program is `vms` (same as `vmsitter`).

**Where are you?** `cat /sys/class/dmi/id/product_name`. `vmsitter VM` means inside the VM: go to [Inside the VM](#inside-the-vm). Anything else: you are on the host, or nothing is installed yet.

## Never without the owner's clear yes

- `vms wipe --confirm <code>`: deletes the VM and all snapshots, for good.
- `vms restore <number>`: throws away everything the VM has now.
- `vms delete <number>`: deletes a snapshot.
- Using a disk that is not empty. Never empty a disk to make setup accept it (`dd`, `blkdiscard`, `wipefs`, `sgdisk`, `mkfs`, `vgremove`, `lvremove`), also when an error message prints such a command. Ask.
- `vms disable` or `vms stop` and leaving it like that.

## What you need

- A machine with **Alpine Linux** on x86_64, and root over SSH. Other systems cannot be the host.
- Virtualization on (VT-x or AMD-V; for a Proxmox VM: CPU type `host`).
- At least 4 GB of memory, better 8 GB.
- About 7 GB free on the host's own disk: the Ubuntu ISO stays there for a wipe.
- Room for the VM, at least 64 GB, one of:
  - a **whole, empty disk**: no partitions, no data;
  - an **empty partition**;
  - **free space at the end of the disk Alpine is on** (behind its last partition; space between partitions does not count). Setup makes a partition there and leaves the others as they are. See [Alpine on a part of a disk](#alpine-on-a-part-of-a-disk).
- A **wired** network with DHCP that allows a second MAC address (the VM gets its own address). No Wi-Fi.
- Internet: Alpine packages, the Ubuntu Desktop ISO (about 6 GB) from releases.ubuntu.com, and Ubuntu's archive while it installs.
- The public SSH keys that may log in to the VM.

## Alpine on a part of a disk

Only for a machine with one disk that may be **erased completely**. These steps destroy everything on it: get the owner's clear yes first. A normal `setup-alpine` gives Alpine the whole disk, so the partitions are made by hand.

Start the machine from Alpine's installer (a USB stick) and log in as `root`. Run `setup-alpine` as usual (network, SSH server, your key), but answer **`none`** to "Which disk(s) would you like to use?". Then find the disk with `apk add sfdisk e2fsprogs dosfstools && sfdisk -l`. Check size and model twice: `/dev/sda` below stands for that disk, and it is erased. On NVMe the disk is `/dev/nvme0n1` and its partitions are `/dev/nvme0n1p1`, `p2`, `p3`.

`ls /sys/firmware/efi` shows which of the two you need.

**UEFI** (the folder is there):

```sh
printf 'label: gpt\nsize=300M, type=uefi\nsize=32G, type=linux\nsize=+, type=linux\n' | sfdisk /dev/sda
mdev -s
# The third partition is for the VM. Nothing of an old system may stay on it.
dd if=/dev/zero of=/dev/sda3 bs=1M count=1
dd if=/dev/zero of=/dev/sda3 bs=512 count=2048 seek=$(($(blockdev --getsz /dev/sda3) - 2048))
mkfs.vfat -F 32 /dev/sda1
mkfs.ext4 /dev/sda2
modprobe ext4
modprobe vfat
mount -t ext4 /dev/sda2 /mnt
mkdir -p /mnt/boot/efi
mount -t vfat /dev/sda1 /mnt/boot/efi
setup-disk -m sys /mnt
cp -a /root/.ssh /mnt/root/
umount /mnt/boot/efi /mnt
reboot
```

**BIOS** (the folder is not there). An MBR reaches 2 TB at most:

```sh
printf 'label: dos\nsize=300M, type=83, bootable\nsize=32G, type=83\nsize=+, type=83\n' | sfdisk /dev/sda
mdev -s
dd if=/dev/zero of=/dev/sda3 bs=1M count=1
dd if=/dev/zero of=/dev/sda3 bs=512 count=2048 seek=$(($(blockdev --getsz /dev/sda3) - 2048))
mkfs.ext4 /dev/sda1
mkfs.ext4 /dev/sda2
modprobe ext4
mount -t ext4 /dev/sda2 /mnt
mkdir /mnt/boot
mount -t ext4 /dev/sda1 /mnt/boot
setup-disk -m sys /mnt
# Without this the disk does not start: setup-disk leaves it out for a mounted folder.
dd if=/usr/share/syslinux/mbr.bin of=/dev/sda bs=440 count=1 conv=notrunc
cp -a /root/.ssh /mnt/root/
umount /mnt/boot /mnt
reboot
```

Take the installer stick out. In the settings file, set `disk = "/dev/sda3"`. Setup saves it under a name that stays (`/dev/disk/by-partuuid/...`).

## A host from the vmsitter stick

The stick installs Alpine and vmsitter by itself; a person runs it, never you. Such a host differs in this:

- Settings, `vms` and your key are there already: skip [Install](#install).
- The first start runs `vms setup --yes` until it has worked once (30 to 60 minutes). `vms status` shows the step, or under `Attention: first-setup` what stops it. The log is `/var/log/vmsitter-setup.log`.
- Do not start setup yourself while that runs.
- SSH takes keys only.

## Settings file

`/etc/vmsitter/settings.toml` on the host. For an install without questions, `disk` and `ssh_keys` are required, the rest is optional.

```toml
disk = "/dev/sdb"                   # an empty disk or partition, or the disk Alpine is on
                                    # (then the free space at its end is used)
ssh_keys = ["ssh-ed25519 AAAA... me"]
host_name = "otter"                 # default: the name the machine has now
vm_name = "otter-vm"                # default: <host_name>-vm
memory_mb = 6144                    # default: all but 1 GB (2 GB above 64 GB)
silent_minutes = 10                 # reset a VM that is silent this long
time_zone = "Europe/Amsterdam"      # of the VM. Default: looked up through the internet
vm_address = "192.168.1.11/24"      # a fixed address for the VM. Default: DHCP
gateway = "192.168.1.1"             # only with vm_address. Default: the host's
dns = "192.168.1.1"                 # only with vm_address. Default: the gateway
```

Settings for the VM count when a VM is made: at the first setup and at a `wipe`.

A misspelled key is ignored without a word. Setup may rewrite the file and drop comments. `vms check` shows what can be used; if the file you were given names something else, or a disk with data on it, stop and ask.

## Install

As root on the host:

1. Put the settings file in place: `mkdir -p /etc/vmsitter`, then write `/etc/vmsitter/settings.toml`.
2. Install the program:

   ```sh
   wget -qO- https://github.com/ianwijma/vmsitter/releases/latest/download/install.sh | sh
   ```

   Other download place (you were given a folder URL with `vmsitter-x86_64-linux`, `SHA256SUMS` and `install.sh`):

   ```sh
   export VMSITTER_DOWNLOAD=http://server/folder
   wget -qO- "$VMSITTER_DOWNLOAD/install.sh" | sh
   ```

3. `vms check` changes nothing. `ok` and `warn` are fine, `STOP` must be solved first.
4. `vms setup --yes`. Without `--yes` it asks questions, which you cannot answer without a terminal.

**Setup takes long**, often 30 to 60 minutes: it downloads the Ubuntu ISO (6 GB), then Ubuntu's own installer puts it in the VM, with the security updates. `vms status` says on its `Setup:` line where it is. If your tool cuts off long commands, run it in the background and watch the log until the `exit` line:

```sh
nohup sh -c 'vms setup --yes; echo "exit $?"' >/root/vms-setup.log 2>&1 &
tail -n 5 /root/vms-setup.log      # repeat until it ends with "exit N"
```

**Restart, mostly on a machine that is itself a VM:** setup stops once with `RESTART NEEDED` (exit code 3). That is not a failure. Run `reboot`, wait until SSH answers again, and run `vms setup --yes` again. It goes on where it was.

Done = setup ends with exit code 0 and prints the addresses of the host and the VM. The VM is then at its desktop, logged in, and never locks. Running setup again is always safe: what is there is left as it is. **Cut off** (Ctrl+C, lost SSH, power cut)? Run `vms setup --yes` again: it does not download again what it has, and starts Ubuntu's install over.

## Log in to the VM

Two ways:

1. **From the host: `vms ssh`.** A direct line, works also without network. You are `agent`, and `sudo` asks no password. It takes **no command**, but reads from stdin:

   ```sh
   echo 'uname -a' | vms ssh
   vms ssh <<'EOF'
   sudo apt-get update
   EOF
   ```

2. **From another machine: normal SSH** to the VM's own address (`vms status` shows it), as `agent`, with a key from `ssh_keys`. There are no passwords. The host itself **cannot** reach that address: on the host use `vms ssh`.

A VM from before the desktop has Ubuntu Server: there `vms ssh` gives `root`, and from outside it is `root` or `ubuntu`. It stays like that until a `wipe`.

## Commands on the host

All as root.

| Command | Use it to |
|---|---|
| `vms` | see the list of commands |
| `vms --version` | see which version runs |
| `vms check` | see what the machine is missing, before setup |
| `vms setup [--yes]` | install, or finish an install that was cut off |
| `vms status` | first look: running, healthy, addresses, use, what needs attention |
| `vms start` | start the VM after `stop`, or when the guard gave up |
| `vms stop` | shut the VM down. It **stays off** until `vms start` |
| `vms restart` | restart the VM (also when it hangs and you cannot wait) |
| `vms screen` | save a picture of the VM's screen in the current folder |
| `vms disable` / `vms enable` | make vmsitter leave the VM alone for a while (the VM keeps running) / look after it again |
| `vms crashes` / `vms crashes <number>` | list past crashes / see why: reason, last stats, console, screen picture |
| `vms stats [--csv]` | numbers now and per minute for the last hour |
| `vms snapshots` | list the snapshots |
| `vms snapshot "reason"` | save the VM's disk, before anything risky |
| `vms restore <number>` | put a snapshot back (ask first) |
| `vms delete <number>` | delete one snapshot (ask first) |
| `vms wipe` | shows what would be lost and a code. Changes nothing |
| `vms wipe --confirm <code>` | make a fresh Ubuntu Desktop, same names and keys, 10 to 40 minutes, no new download of the ISO (ask first; code valid 5 minutes) |
| `vms update` / `vms rollback` | new version of vmsitter / back to the one before. The VM keeps running |

- **Snapshots:** there are only **two**. A new one replaces the oldest, whoever made it: two snapshots made inside the VM push out both of the host's. The service also makes one by itself every day at 03:00 (host time), and right after the install if that is later than 03:00. A `wipe` deletes all snapshots and does not bring a new one until the next day (unless none was made yet that day). So look up numbers with `vms snapshots`. Numbers are not used again.
- **`restore` and `delete` run at once**, without a question or a code.
- **On a VM that hangs**, `restart`, `stop` and `restore` first wait up to 2 minutes for a shutdown that cannot happen, then switch it off.
- **`wipe` keeps the past crashes** in `vms crashes`.
- **Numbers that are `-`** are not known (the VM is off, booting or hung, or it is the first reading).
- **After `restore`, `restart` or `start`** the VM still has to boot (`wipe` waits for it by itself): wait until `vms status` says `Healthy:   yes` and `echo true | vms ssh` works. After `wipe` the VM's SSH host key is new, so normal SSH warns about a changed key; remove the old one with `ssh-keygen -R <address>`.
- **Update from another place:** `VMSITTER_DOWNLOAD=http://server/folder vms update`. It checks the checksum, switches, and goes back by itself when the new one is not healthy within 60 seconds. `vms rollback` goes back by hand; a second `rollback` goes forward again.

## When something goes wrong

Start with `vms status` (lines under `Attention:` say what vmsitter could not solve), then `vms crashes`, then the logs on the host:

- `/var/log/vmsitter.log`: the service (guard, stats, snapshots).
- `/var/log/vmsitter-console.log`: what the VM printed while starting and dying.

These lines in the service log are normal: `waiting for another change to the VM to finish`, and `putting vms in the VM: the VM could not be reached` while the VM is still booting. Errors from `virsh` or `socat` with `Host is unreachable` or `guest agent` mean the VM does not answer (booting or hung).

| You see | Do |
|---|---|
| VM off or dead | Wait. The guard starts it again by itself, usually within a minute, and saves evidence |
| VM hangs (no agent, no SSH), also after a **kernel panic** | `vms status` still says `running`, with `Healthy: no`. The guard resets it after `silent_minutes` (10; at least 5 right after a start), and only then is there a crash in `vms crashes`. Sooner: `vms restart` (saves no evidence) |
| You want to know why it crashed | `vms crashes <number>`: the reason line only says what the guard saw. Search the console text for `panic`, `Out of memory` or errors (`vms crashes <number> \| grep -iE 'panic\|out of memory'`). To see the screen picture, copy the file it names to your machine with `scp` |
| `Attention: guard` after 3 tries in an hour | Find the cause in `vms crashes`, then `vms start`. If the VM itself is broken, a snapshot can fix it (ask) |
| `Attention: pool` | The disk is filling up. Delete files in the VM, then run `fstrim -a` there. At 90% the oldest snapshot is deleted, at 95% the other one, then the VM is paused |
| `Attention: snapshot` | The daily snapshot failed; the text says why |
| `Healthy: no` | Normal for some minutes while booting. Longer: `vms screen` and the console log |
| `Stats: nothing new` or no answer | `rc-service vmsitter status`, then the log |
| Setup or a command fails | Read the message, it says what to do. Running `vms setup` again is safe |
| `Setup: not finished` | A setup or wipe was cut off. Run `vms setup --yes` |
| `Ubuntu's installer did not finish` | Look in `/var/log/vmsitter-install.log` on the host, then `vms setup --yes` again |
| `did not work yet ... Trying again` | Harmless if setup goes on. Keep the whole output and tell the owner |
| `is not empty`, `holds data`, `older system`, or a hint to empty a disk | Stop and ask the owner |
| `partition table ... is not as expected` | Stop. Do not restart the machine. Tell the owner; the old table is in `/var/lib/vmsitter/partitions-before.txt` |

Do not edit files in `/var/lib/vmsitter/` and do not use `virsh` or LVM commands to change things: use `vms`. Looking is fine.

## Inside the VM

A normal Ubuntu Desktop with internet. You are `agent`, `sudo` asks no password, and you may do what you like with it. `vms` works for two things only, and asks the host for them:

- `vms snapshot "reason"`: save the whole disk before something risky. The two-snapshot rule holds, so it replaces the oldest one. At most 5 in 10 minutes.
- `vms stats [--csv]`: how the VM is doing, as the host sees it.

`vms` alone lists all commands, but inside only these two (and `--version`) work. Everything else (restore, restart, wipe, status) is only possible on the host: ask whoever has access, usually the owner. If you break the VM: the guard restarts it when it is off or silent, but only a restore brings back deleted or damaged files.
