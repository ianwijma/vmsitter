# vmsitter: the build plan for the ISO

**Goal: release 0.2. USB stick in, six steps, and the machine does the rest.**

This page is for the leader agent and for every thread it starts. It comes after the [build plan of the MVP](https://github.com/ianwijma/vmsitter/blob/develop/docs/build-plan/index.md), which has threads 1 to 19. Background: [what the ISO becomes](https://github.com/ianwijma/vmsitter/blob/develop/docs/plan/iso.md) and [the decisions](https://github.com/ianwijma/vmsitter/blob/develop/docs/decisions.md), D47 to D65.

![Four waves. Wave 1, next to the MVP: room next to Alpine, the stick, the installer steps, the login screen. Wave 2, after thread 12: Ubuntu Desktop and the host install. Wave 3: the tools, and the release. Wave 4: the real box.](waves.svg)

## 1. All threads

| # | Thread | Needs | Status | Works when |
|---|---|---|---|---|
| 20 | Room next to Alpine | 3 | Merged | `vms setup` uses the empty part of a disk that Alpine is on |
| 21 | The stick | 3, 6 | Merged | The ISO starts, and finds a key that you put on the stick |
| 22 | The installer steps | 3 | Merged | You walk through the steps, and the right settings come out |
| 23 | Ubuntu Desktop | 12 | Merged | The VM starts straight to the desktop |
| 24 | Install the host | 12, 20, 21, 22 | Busy: last tests | From the stick to a working `vms status` |
| 25 | Tools and the note for agents | 23 | Open | Claude Code starts in the VM and knows where it is |
| 26 | The login screen | 5, 9 | Open | A monitor on the host shows both addresses |
| 27 | The release form, with the ISO | 23, 24 | Open, next | One press on "Run workflow" gives a release with a tested ISO |
| 28 | Real box | 20 to 27 and the owner | Open | **An empty PC becomes a devbox from one stick** |
| 29 | The weekly ISO | 27 | Open | The weekly run stops by itself when nothing changed |

- **The "Needs" column is the rule, the waves are only the picture.** A thread may start as soon as everything it needs is on `develop`.
- **Only direct needs are listed.** 12 is the full run of the MVP, and needs nearly everything before it.
- **The longest chain is four threads:** 21 or 22, then 24, 27, 28. Help that chain first when something has to wait.

## 2. For the leader

1. **Work as in the build plan of the MVP**, sections 2 and 3: the same way to start, review and merge, and the same rules for every thread. First message: "Do thread N from `docs/build-plan-iso/index.md`. Read section 3 there, and sections 3 and 4 of `docs/build-plan/index.md` first."
2. **The MVP goes first.** These threads only use a machine that no MVP thread is waiting for.
3. **Only on the machine with KVM, one thread at a time.** The owner sees all work on the ISO as risky. So nothing of threads 20 to 28 runs on another machine, also not the screens. Exceptions: the temporary machine for the tests, and the builds on GitHub in 27. **Changed on 2027-01-02:** that machine crashed while three test machines ran on it. The owner moved all remaining tests to the temporary machine. Code and builds stay where they were. One test machine at a time.
4. **Nothing starts before the owner's snapshot of that machine is made.** Then finish 22, and go on with 20, 21, 23, 24, 27, 25, 26, 29. 27 comes before 25 and 26 since 2027-01-02: the owner wants test versions from GitHub to try on real hardware. Does the real box have one disk? Then 20 goes first.
5. **Thread 13 needs 20 too, if its box has one disk.** Setup now only takes a whole, empty disk.
6. **Keep the Status column up to date:** Open, Busy, In review, Merged, Stuck. Only the leader edits this page.
7. **Do the wave checks** in section 5 on a fresh test machine.
8. **Ask the owner only** about new design choices, a change of a decision, the stick on Windows or Mac (21), and thread 28.
9. **Only the leader starts the release form** (D66, changed on 2027-01-02), for test versions and for real releases, and tells the owner right after. Always a dry run first. Test version: the leader's own check passed. Real release: thread 28 is done too. Other threads only do dry runs. A weekly ISO still waits for the owner (D65).

## 3. Extra agreements

**Hard rule from the owner: no machine may be wiped while we build this.**

- Run the installer, `vms setup`, `vms wipe` and every disk command only inside a QEMU test machine whose disks are image files. Never directly on the machine you work on, and never on another real machine over SSH. Only `vmsitter install --try` may run outside a test machine, because it writes nothing.
- Never give a real disk (`/dev/sd*`, `/dev/nvme*`) to QEMU or Docker, and never use `docker run --privileged`, `--device` or `-v /dev`.
- Not sure which machine a command runs on? Stop and ask.
- Never write the ISO to a real USB stick. The owner does that.
- On a real box only the owner starts the installer and confirms the erase (threads 13 and 28).
- All work on the ISO belongs on the one machine that the leader names, never on a desktop that people use.
- Keep the SSH keys of the machine you work on away from every test. Use a throwaway key per test machine, no SSH agent, no `ssh -A`, and never mount `~/.ssh`. Do not log in to another real machine.
- **Guard in the program (22 and 24):** `vmsitter install` refuses to write to a disk unless the machine was started from our ISO. The function that writes checks it, and there is a test for the refusal.
- The ISO that we publish never has `unattended` or `erase` switched on (21 and 27).
- **The temporary machine for the full test (24 and wave 2):** the leader asks for it when 24 gets close. It counts as a test machine only if it was made for this test, is empty, and has nothing else attached. Check its name and its disks before the installer starts. It is removed after the test.

**Pictures of every install (wish of the owner):** a full test install gives a screenshot of every key moment, from the stick's menu to the desktop. The test script takes them by itself, numbered in order, in one folder per run outside the repository. It also looks at the screen every 2 to 3 seconds from power-on, and keeps each picture that really changed in `all/`, so that no short screen is missed. No personal data or password in them. The owner gets to see them. This counts for 24, 25, 27, 28 and the wave checks.

The agreements below come on top of section 4 in the build plan of the MVP.

| What | Agreement |
|---|---|
| Name of the drive on the stick | `VMSITTER`, with `ssh-keys/`, `settings.toml` and `README.txt` |
| Recipe of the ISO | `image/build.sh`, runs in Docker. Ends with one file in `dist/` |
| The two signs of our ISO | The word `vmsitter.iso=1` on the kernel's start line, and the file `/etc/vmsitter-iso` in the start system. 21 puts both there, `src/install_host.rs` checks both. The installed host gets neither (24) |
| Settings on the stick | The same file as `/etc/vmsitter/settings.toml`, plus `unattended` and `erase`. Those two are not copied to the host |
| New settings | `tools` (a list of names), `host_disk_gb` (24, 32 or 64), `time_zone`, `host_address`, `vm_address`, `gateway`, `dns`. Empty addresses mean automatic |
| Names of the tools | `t3-code`, `claude-code`, `codex`, `git`, `small-tools`, `chrome`, `tailscale`, `chromium`, `docker`, `vs-code`, `opencode`, `c-compiler` |
| Layout of the disk | 1: start part. 2: host, 24, 32 or 64 GB, label `vmsitter-host`. 3: empty, for the VM |
| User in the VM | `agent`, with number 1000 |
| Where setup is | One line in `/run/vmsitter/progress`, for example `Downloading Ubuntu, 42%`. Setup writes it, the login screen shows it |
| The Ubuntu ISO | `/var/lib/vmsitter/images/`. It stays there for a wipe |

## 4. The briefs

### Thread 20: room next to Alpine

- **Needs:** 3.
- **Files:** `src/disk.rs`, `src/check.rs`.
- **Build:** setup also accepts an empty partition, and it finds free space behind the last partition and makes one there. On GPT and on MBR: Alpine's `setup-disk` makes MBR. Everything else on the disk stays as it is.
- **Also:** a one-disk option for `tests/machine/machine.sh`, and the steps to install Alpine on a part of a disk in `skill/SKILL.md`. A normal install gives Alpine the whole disk, so that takes partitions made by hand and `setup-disk -m sys <mounted folder>`. Thread 13 needs those steps.
- **Test:** this can destroy data, so it gets tests, like thread 3. A partition with something on it, a mounted one, and a disk without free space are refused.
- **Done when:** a test machine with Alpine on 32 GB of a 120 GB disk, and no second disk, ends with a working `vms setup --yes`.

### Thread 21: the stick

- **Needs:** 3 (which packages), 6 (our program as one file).
- **Files:** `image/`.
- **Build:**
  - `image/build.sh` makes the ISO in Docker: Alpine's kernel and start system, the packages for the host as a local package source, and our program.
  - It starts on old BIOS and on UEFI. Secure Boot is left out.
  - The writable drive is a FAT partition behind the ISO: `xorriso ... -partition_offset 16 -append_partition 2 0x0c drive.img`. Tried by hand: a file you add later can be read, and the ISO stays good.
  - After the start it reads the keys and settings, and starts `vmsitter install` on the screen. Until thread 22 is there, it shows what it found.
  - Start menu: install, start the host from the disk, rescue. If a partition with the label `vmsitter-host` exists, starting that one is the default, after 10 seconds.
- **Done when:** it starts in QEMU as a USB drive, on BIOS and UEFI, and shows a key that was added after the ISO was written.
- **Watch out:**
  - Use `linux-lts` with the firmware for network and graphics cards only. All firmware together is very large.
  - The start system needs the links in `/dev/disk/by-id/`, because names such as `/dev/sda` can change between two starts (seen in 22).
  - Keep the stick mounted while the installer runs. Otherwise it is offered as a disk to install on.
  - Look for `ssh-keys` on other USB partitions too, for Ventoy. Only keys: `settings.toml` counts from our own stick alone.
  - The packages for the host are the lists in `setup.rs` and `create.rs`, plus `sfdisk`, `partx`, `agetty`, CPU microcode, boot loaders and the firmware. Without firmware that was 244 MB.
- **The owner tries it** on Windows or a Mac: does the drive show up?

### Thread 22: the installer steps

- **Needs:** 3 (settings, list of disks).
- **Files:** `src/installer.rs`, and its own part of `src/settings.rs`.
- **Build:** `vmsitter install`: the steps from [the plan](https://github.com/ianwijma/vmsitter/blob/develop/docs/plan/iso.md), in the console, like the picture there. At the end it gives the settings and the disk to one function, `install_host`, which thread 24 fills in.
  - `--try` walks through everything and only prints the result. So you can build it in any terminal.
  - Space: three choices for the host, 24, 32 or 64 GB, with what the VM gets next to each. The VM's number is the real one, after the 5% spare. A choice that leaves the VM less than 64 GB is not offered.
  - Keys: `.pub` files and `authorized_keys`. A private key is refused. Without keys: a GitHub name, from `github.com/<name>.keys`.
  - `unattended = true` skips the steps, but only with `disk`, and with `erase = true` if that disk is not empty.
- **Test:** `unattended` with a disk that is not empty and without `erase = true` is refused.
- **Done when:** the steps give the right settings, and "Back" works everywhere.
- **Watch out:** the Linux console knows 16 colours and few characters. Try it on the real console of a test machine, not only over SSH.

### Thread 23: Ubuntu Desktop

- **Needs:** 12, because it changes the same files as the MVP.
- **Files:** `src/create.rs`, `guest/`.
- **Start from** [`proof/user-data`](https://github.com/ianwijma/vmsitter/blob/develop/docs/build-plan-iso/proof/user-data) and [`proof/finish.sh`](https://github.com/ianwijma/vmsitter/blob/develop/docs/build-plan-iso/proof/finish.sh). They were tested as they are. Delete the folder when they are in the code.
- **Build:**
  - Download the newest `ubuntu-26.04*-desktop-amd64.iso`, found in `SHA256SUMS` on `releases.ubuntu.com/26.04`. Keep it for a wipe. Room for it is part of the check.
  - Start the VM once from the kernel and initrd on that ISO (`/casper/vmlinuz` and `/casper/initrd`), with `autoinstall` on the start line, the ISO as a DVD, and a second DVD named `cidata` with our answers. It switches itself off when it is done. Then start it from its disk.
  - `vms setup` makes this VM everywhere. Ubuntu Server goes out of the code.
  - Name, keys, time zone and fixed address come from the settings.
  - Write each step to the progress file from section 3.
  - Keys: the owner's keys go to `agent`, and `vms ssh` logs in as `agent`. The host's own key goes to `root` too: the host itself logs in as root, for example to put `vms` in the VM. The proof only gave keys to `agent`.
  - Ubuntu's installer runs in a temporary VM, not in the defined `vmsitter`. Hold the lock and keep the mark `creating`. Define the real VM, without DVDs, only after the installer has switched itself off. Otherwise an install that was cut off looks like a finished VM.
  - What `guest/setup.sh` does moves into the finish script: fewer log lines from the guest agent, and `fstrim.timer`. That script runs in a chroot: enable services there, do not start them.
  - A time limit on "no progress" instead of a total one, because 6 GB can take longer than 30 minutes. Progress comes from the size of the `.part` file.
  - A VM that is there already stays as it is. It becomes a desktop at the next wipe.
  - `vms wipe` takes the same road.
  - Memory becomes an option of `tests/machine/machine.sh`. Measure the real minimum for `vms check`. Update `skill/SKILL.md`.
- **Done when:** `vms setup --yes` ends at a desktop without a click, `vms screen` shows it, `vms ssh` works, and a wipe gives the same again without the 6 GB download.
- **Learned from the test:**
  - Without `autoinstall` on the start line Ubuntu asks for a yes before it erases.
  - Without `id: ubuntu-desktop` you get the small desktop.
  - SSH and the guest agent are not on the ISO. Supply `openssh-server`, `openssh-sftp-server`, `openssh-client`, `qemu-guest-agent`, `ubuntu-virt` and `ubuntu-helper-virt-hwe`. Setup has internet, so try `packages: [openssh-server, qemu-guest-agent]` in the answers first. That is simpler, but was not tested.
  - For the first 2 minutes nothing is written to the disk and the screen does not change. Two installs took 611 and 884 seconds, without internet.
  - The test used `virtio-vga` and old BIOS, plain QEMU without libvirt. The code has `vga`.
  - Waiting until the VM answers is made for the cloud image (`cloud-init status --wait` and our guest script). Not tested on the Desktop.
  - The installer can take 90 seconds to switch itself off at the end. That is normal.
  - The welcome window has two services. Mask both.
  - The password store says it is locked until an app uses it. It then opens without a question.
  - The picture of the screen can be old during the first half minute.
  - The VM had 6 GB. Give the test machine at least 8 GB.
- **Try this first:** SSH over the direct line (vsock). That part was not tested with Ubuntu Desktop.

### Thread 24: install the host

- **Needs:** 12, 20 (the third partition), 21 (the stick), 22 (the steps).
- **Files:** `src/install_host.rs`, `image/`.
- **Build:**
  - Check first: virtualization, memory, disk size, network cable, internet. Nothing is written before that.
  - Split the disk, install Alpine from the stick's own packages with `setup-disk -m sys` on a mounted folder, put in our program, the settings and the keys.
  - Install `linux-lts` and put `psi=1` in the start line right away, so the first `vms setup --yes` needs no restart. If it still ends with exit code 3 (restart needed): restart once and go on.
  - **The right disk:** `unattended` with `erase = true` only accepts a fixed name from `/dev/disk/by-id/`. It refuses `/dev/sda` and the like, because those can point to another disk after a restart. Right before writing, check again that the disk is the chosen one (name, size, serial number) and not in use. Both get a test.
  - **Nothing of the stick's own system goes to the host** (21): not `/etc/vmsitter-iso`, `/etc/inittab` or `/etc/lvm/lvmlocal.conf`. `setup-disk` may copy them from the running system.
  - The host's packages come from `/media/iso/apks/{main,community}`, the list is `image/packages-host`. Check that the links in `/dev/disk/by-partuuid/` exist on the installed host: `eudev` is not in that list.
  - The stick's menu finds the host by the label `vmsitter-host` on its root, and starts it from partition 1: the disk's MBR on BIOS, `/EFI/alpine/grubx64.efi` or `/EFI/BOOT/BOOTX64.EFI` on GPT with UEFI.
  - `unattended` refuses a disk that already has a `vmsitter-host`, so a stick that stays in the machine never installs over it again.
  - In the settings of the host, `disk` is partition 3, by its name in `/dev/disk/by-partuuid/`. The whole disk is not enough, because there is no free room left on it (20).
  - Empty the start and the end of partition 3, because setup refuses leftovers of an old system. Only after "Erase and install", and only on the chosen disk.
  - The host's network: automatic, or the fixed address from the settings.
  - SSH with keys only. The password is for the keyboard only. None chosen? Then root's password is locked.
  - Restart. At the first start a service runs `vms setup --yes` until it has worked once.
  - Alpine's package source is set to the internet for later updates.
  - From 23: setup makes a desktop now. It needs 4 GB of memory, 7 GB of room on the host and the internet, and takes 30 to 60 minutes in a test machine. `machine.sh` has `--memory` for that. Where it is, is in `/run/vmsitter/progress`.
- **Test:** only the chosen disk is touched.
- **Done when:** an empty test machine with one disk goes from the stick to `vms status` "running", without a keyboard. The plug pulled during the download: it goes on by itself.

### Thread 25: tools and the note for agents

- **Needs:** 23. The names are in section 3, so it does not have to wait for 22.
- **Files:** `guest/tools.sh`, `guest/AGENTS.md`, `guest/limits.sh`, and one call in `src/create.rs`.
- **Build:**
  - The tools are installed inside setup, while it holds the lock. So the first daily snapshot has them.
  - Each tool is a small function with its official way to install. One retry. A failed tool does not stop the others, and goes into `attention/tools`.
  - The note goes to `/etc/claude-code/CLAUDE.md`, and for Codex into `/etc/codex/managed_config.toml`. At most 15 lines.
  - The limits: `kernel.apparmor_restrict_unprivileged_userns = 0`, more `fs.inotify` watches, more open files, and `/tmp` on the disk.
  - From 23: the call goes at the comment in `create::make_vm`. Ubuntu's pop-up "178 updates available" still shows over the desktop: switch it off in `guest/finish.sh`, with a picture. And `docs/plan/iso.md` still says that a wipe takes 10 to 15 minutes, and the program says 10 to 40. On a busy test machine it took 54, so make both "10 to 60 minutes".
- **Done when:** all twelve tools install, Chrome starts with its sandbox, and Claude Code knows without being told that it may use `sudo`.
- **Watch out:** if you copy code from T3OS, keep its MIT licence text with it.

### Thread 26: the login screen

- **Needs:** 5 (status), 9 (`stats.json`).
- **Files:** `src/console.rs`, `packaging/`, and one job in `src/service.rs`.
- **Build:** once a minute the service writes the text from the picture to `/run/vmsitter/issue`. `agetty` shows it on the first console with `--issue-file`, and `agetty --reload` refreshes it. That leaves it alone while somebody is typing. No password? Then no login line, but the sentence about SSH.
- **Done when:** a picture of the test machine's screen shows it, and a new address shows up within a minute.
- **Watch out:** Alpine's own login program cannot do this. Install the `agetty` package. Text from the VM, such as its name, must not be able to send control characters to the screen.

### Thread 27: the release form, with the ISO

- **Needs:** 23, 24.
- **Files:** `.github/workflows/release.yml`, `ci.yml` (so a release can call it), a small script for the next version with a test, `docs/releasing.md`.
- **The form is the one of the owner's other projects.** Look at `release.yml` in `ianwijma/clickered` (files in a release), `ianwijma/virtual-assistant` (Rust: version in `Cargo.toml` and `Cargo.lock`) and `ianwijma/games` (the plan summary). Same names, same order, same defaults:

  | Field | Choices | Default |
  |---|---|---|
  | `version_bump` | patch, minor, major | patch |
  | `release_type` | prerelease, release | prerelease |
  | `dry_run` | yes, no | yes |

  No field for the name of a prerelease: it is always `rc` (the owner's choice, as in `virtual-assistant`).

- **Build:** the form replaces the start by tag. Steps:
  1. Plan: work out the version (0.1.0 + minor + prerelease = `0.2.0-rc.0`, again = `rc.1`, then release = `0.2.0`), write the summary, stop on blockers. Only from `develop`, only by the owner's account.
  2. The checks of CI, and the program and the ISO built with the new version in them.
  3. Test that ISO: from the stick to a running service, in a test machine on GitHub. Ubuntu Desktop is tested in a separate job, straight on GitHub's machine, because a VM in a VM in a VM may not start there.
  4. All green: commit the version, push it with the tag in one go.
  5. Publish **the same files that were tested**: the program, `install.sh`, the ISO, its list of packages, `SHA256SUMS`. A prerelease is marked as one, a release becomes the latest. No draft: starting the form is the approval.
  - A dry run does 1 to 3, pushes nothing, and keeps the files as artifacts for a few days.
  - The notes start with how to put the ISO on a stick, and that **the installer erases the disk you choose**. A prerelease says it is a test version.
- **Done when:** a dry run from the form is green and gives an ISO that starts. The leader then makes `0.2.0-rc.0`.
- **Watch out:** `install.sh` and `vms update` take the latest release, so they never see a prerelease. Until 0.2.0 is out, a newer test version means a new stick, or the file by hand. `docs/releasing.md` says so. The file on GitHub must stay under 2 GB.

### Thread 29: the weekly ISO

- **Needs:** 27.
- **Files:** `.github/workflows/iso.yml`.
- **Build:** every week, with the newest Alpine packages. The list of packages is the same as last time? Stop. Otherwise test it, check the list for known security holes, and wait for the owner's approval. Then add it to the newest release as `vmsitter-<version>-<date>.iso`.
- **Done when:** the weekly run stops by itself when nothing changed.
- **Watch out:** never make a weekly release of its own. `install.sh` and `vms update` take the newest release, and would find no program there.

### Thread 28: real box

- **Needs:** 20 to 27, **and the owner:** a PC that may be erased, and a stick.
- **Before that:** the owner tries test versions (`0.2.0-rc.N`) on real hardware as soon as 27 makes them. What goes wrong there is fixed before this thread.
- **Do:** add the stick and its settings file to `skill/SKILL.md`. Then the owner writes the stick, installs, connects a monitor, and lets an agent work in the VM.
- **Done when:** it works without help from us. Then the leader releases 0.2.0.

## 5. Wave checks

The leader does these on a fresh test machine, with what is on `develop`.

| After | Check |
|---|---|
| Wave 1 (20, 21, 22 and 26) | Start the ISO with a key on the stick and walk through the steps. Nothing is erased yet. `vms setup --yes` works on a machine with one disk |
| Wave 2 (23 and 24) | From the stick to the Ubuntu desktop in one go, on a machine with one empty disk. Then `vms wipe`, and the desktop is back without the 6 GB download |
| Wave 3 (25 and 27) | Install with every tool ticked, from the ISO that GitHub built |

## 6. After 0.2

| What | Where |
|---|---|
| Graphics cards, 0.3. The installer then asks what the monitor shows if there is only one card | Thread 18 in the build plan of the MVP |
| Signatures, before anyone else installs it. Also for the ISO | Thread 16 there |
| A host that runs from memory | [Issue 5](https://github.com/ianwijma/vmsitter/issues/5) |
| Setup in a browser | [Issue 8](https://github.com/ianwijma/vmsitter/issues/8) |
| The Ubuntu ISO on the stick, so an install does not download 6 GB. Asked for by the owner. The drive `VMSITTER` is too small for it (64 MB), and FAT32 holds no file above 4 GB. Our download cannot include it: GitHub allows 2 GB per file. So the first install puts it there (the owner's idea): the host downloads it as now, and copies it to the stick while Ubuntu installs, in a new partition in the empty part of the stick. The next install checks it against Ubuntu's signed checksum and copies it to the host, where `desktop::iso` already uses an ISO that is there. Without one, or with a damaged one, it downloads as now. Setup does not say it is done before the stick is done too (the owner's rule): written, flushed and checked. If Ubuntu is ready first, the screen and `vms status` say so, with how far the copy is and "leave the stick in". A stick that is too small, pulled out early, or stuck never fails the install: setup then ends with a note that Ubuntu is not on the stick, and a half copy is never used. To settle: a choice in the installer, because it writes to a second drive, and proof that it only ever writes to our own stick | No thread yet |
