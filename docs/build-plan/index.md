# vmsitter: the build plan

**Goal: a working MVP on a real box, as fast as possible.** Happy path first, almost no tests.

This page is for the leader agent and for every thread it starts. Background: [the plan](https://github.com/ianwijma/vmsitter/blob/develop/docs/index.md) and [the decisions](https://github.com/ianwijma/vmsitter/blob/develop/docs/decisions.md).

![Six waves. Wave 1: skeleton and CI, test machine. Wave 2: prepare the host, Ubuntu VM, control the VM, release and update, break it by hand. Wave 3: comes back by itself, stats, snapshots and wipe. Wave 4: vms inside the VM. Wave 5: full run. Wave 6: real box, devbox in Proxmox.](waves.svg)

## 1. All threads

| # | Thread | Needs | Status | Works when |
|---|---|---|---|---|
| 1 | Skeleton and CI | Nothing | Merged | `vms` shows the help on Alpine, CI is green |
| 2 | Test machine | Nothing | Merged | One command gives an Alpine machine you can log in to |
| 3 | Prepare the host | 1, 2 | Merged | The VM's disk is ready and the service runs |
| 4 | Ubuntu VM | 1, 2 | Merged | `vms ssh` gets you into Ubuntu |
| 5 | Control the VM | 1, 2 | Merged | Start, stop, restart, status and screen work |
| 6 | Release and update | 1, 2 | Merged | An old version updates to a new one, and back |
| 7 | Break it by hand | 2 | Merged | We know what still works with a stuck disk |
| 8 | Comes back by itself | 3, 4, 5, 7 | Merged | Kill the VM, and it returns with evidence |
| 9 | Stats | 3, 4 | Merged | You see now and the last hour |
| 10 | Snapshots and wipe | 3, 4, 5 | Merged | Break the VM, restore it, it works again |
| 11 | `vms` inside the VM | 9, 10 | Merged | An agent in the VM makes a snapshot |
| 12 | Full run | 6, 8, 11 | Merged | An agent installs everything with only the skill |
| 13 | Real box | 12 and the owner | Waits: the ISO goes first | **The MVP runs on real hardware** |
| 14 | Devbox in Proxmox | 12 and the owner | The VM is asked for | A devbox guards its own work VM |

- **The "Needs" column is the rule, the waves are only the picture.** A thread may start as soon as everything it needs is on `develop`. So 9 does not have to wait for 5, 6 or 7.
- **Only direct needs are listed.** Thread 12 needs 6, 8 and 11, and through those every other thread.
- **The longest chain is six threads:** 1 and 2, then 4, 10, 11, 12, 13. Help that chain first when something has to wait.

## 2. For the leader

1. **Start** every thread whose needs are met. Use its own worktree, from `origin/develop`. First message: "Do thread N from `docs/build-plan/index.md`. Read sections 3 and 4 first."
2. **At most five threads at once.** Each test machine takes 4 GB of memory. Check what is free before you start one.
3. **Keep the Status column up to date:** Open, Busy, In review, Merged, Stuck. Only the leader edits this page.
4. **Do the wave checks** (section 6) on a fresh test machine. If one fails, send it to the thread that owns the files.
5. **Stuck twice on the same thing?** Choose a simpler way, or give it to another agent. Do not let it try forever.
6. **Ask the owner only** about new design choices, a change of a decision, and threads 13 and 14.
7. **Only the leader makes releases**, with the release form (D66, changed on 2027-01-02). Other threads never do.

## 3. Rules for every thread

1. **Happy path first.** Make it work once, for real, on the test machine. Put the output in the pull request.
2. **No tests, except two:** picking the wrong disk (thread 3) and deleting the wrong snapshot (thread 10). Those mistakes destroy data.
3. **Never run vmsitter on the machine you work on.** `setup`, `wipe`, and every LVM or libvirt command belong in the test machine only.
4. **Only change your own files** (section 5). Small additions to `Cargo.toml` and `src/cli.rs` are fine for everyone. Need something changed in section 4? Ask the leader.
5. **Choose the simplest way.** No extra options, no cleaning up of other code. Write down what you left out.
6. **Everything that can hang gets a time limit:** use the `run` function from thread 1 for every outside program.
7. **No C code in the building blocks.** The fixed (musl) build has no C compiler here. Download with `wget`, not with a library.
8. **The repository is public.** No names of private machines, addresses or keys.

**Done means merged:**

1. Open a pull request to `develop`.
2. CI is green.
3. The newest GPT Sol reviews it. Is Sol not available? Then Sonnet, with the same instructions.
4. Fix only what is major: the intended case goes wrong, or a real bug that users will hit. Three rounds at most, then ask the leader.
5. Merge it yourself. Stop your test machine and delete build output.
6. Report in five lines: what works, what you left out, what the next thread must know.

## 4. Agreements

Every thread can rely on these, also when the other thread is not finished yet.

| What | Agreement |
|---|---|
| Program | `/usr/local/bin/vmsitter`, with the short name `vms` next to it |
| Settings | `/etc/vmsitter/settings.toml`: host name, VM name, disk, SSH keys, memory |
| Names | The host keeps its name, for example `otter`. The VM gets `otter-vm`. Setup can change both |
| Key from host to VM | `/etc/vmsitter/vm_key`. Setup makes it, and its public half goes into the VM next to the owner's keys |
| Saved state | `/var/lib/vmsitter/`: `stopped`, `disabled`, `crashes/<number>/`, `stats/` |
| Live state | `/run/vmsitter/`: `lock`, `stats.json`, `attention/` |
| Needs attention | One small text file per subject in `attention/`, with one line for people, for example `guard` or `pool`. Whoever writes it also removes it. `vms status` shows them all |
| Where downloads come from | GitHub Releases, or the address in `VMSITTER_DOWNLOAD`. So everything can be tried without publishing |
| Disk | Volume group `vmsitter`, pool `pool`, VM disk `vm`, snapshots `snap-<number>` |
| VM name in libvirt | `vmsitter`, always. The name on the network is a setting |
| Label of the VM | The virtual hardware has the product name `vmsitter VM` |
| One thing at a time | Everything that changes the VM takes `lock` first. The guard waits for it too |
| Service | `vmsitter service` runs four jobs, each in its own thread: guard, stats, daily snapshot, requests from the VM |

**How `vms` knows where it is.** It reads the product name of the machine. `vmsitter VM` means: inside the VM. The host sets that label, so nobody inside the VM can change it. Only checking "am I in a VM?" would be wrong, because a devbox in Proxmox is a VM too. Inside, only `snapshot` and `stats` work. `setup` refuses there.

**Shortcut for the MVP.** Commands do their work directly, with the lock. The separate disk worker and the gate without rights from the architecture come after the MVP.

**The commands**

| Command | Does | Thread |
|---|---|---|
| `vms` | Shows the help | 1 |
| `vms check` | What is missing on this machine | 3 |
| `vms setup` | The whole install. Shows the plan, asks, then does it. `--yes` for agents | 3, 4 |
| `vms ssh` | Log in to the VM, over the direct line | 4 |
| `vms status` | Running, healthy, addresses, what needs attention | 5 |
| `vms start`, `stop`, `restart` | The VM. After `stop` it stays off until `start` | 5 |
| `vms screen` | Saves a picture of the VM's screen | 5 |
| `vms disable`, `enable` | vmsitter leaves the VM alone until you enable it again. The VM keeps running | 5 |
| `vms update`, `rollback` | New version, or back to the old one | 6 |
| `vms crashes [number]` | Past crashes, and the evidence for one | 8 |
| `vms stats [--csv]` | Now and the last hour | 9 |
| `vms snapshots` | The list | 10 |
| `vms snapshot [reason]` | Make one | 10 |
| `vms restore <number>`, `delete <number>` | One snapshot | 10 |
| `vms wipe` | Shows what you would lose, and a code. Changes nothing | 10 |
| `vms wipe --confirm <code>` | Wipes the VM and makes it again. The code works for 5 minutes | 10 |

## 5. The briefs

### Thread 1: skeleton and CI

- **Needs:** nothing.
- **Files:** `Cargo.toml`, `src/main.rs`, `src/cli.rs`, `src/settings.rs`, `src/run.rs`, `src/role.rs`, `src/lock.rs`, `src/service.rs`, `packaging/vmsitter.initd`, `.github/workflows/ci.yml`.
- **Build:**
  - One Rust program. It builds as a single fixed file (musl) that runs on Alpine and Ubuntu.
  - All commands from section 4 exist. Each calls one function in its own file and says "not built yet". Create those empty files too, with the names from the briefs below, so later threads only fill them in.
  - `setup` calls three functions in a row: prepare the host, prepare the disk, make the VM. A part that is not built yet says so and does **not** fail, so thread 3 can finish without thread 4.
  - Settings, `run` (outside program with a time limit), `role` (host or inside the VM), and `lock`.
  - The service with its four jobs. Each job is an empty function in the file of its own thread: `guard.rs`, `stats.rs`, `snapshots.rs`, `gate.rs`.
  - The start file for the service on Alpine (OpenRC).
  - CI on every pull request: format, lint, fixed build. Keep the built file, so people can download it.
- **Done when:** `vms` shows the help on Alpine, and CI is green.
- **Leave out:** starting the service on Ubuntu (systemd).

### Thread 2: test machine

- **Needs:** nothing.
- **Files:** `tests/machine/`.
- **Build:** one script with `up`, `ssh`, `copy`, `down`.
  - `up` starts an Alpine machine in QEMU: 4 GB memory, its own disk, and an empty second disk of 80 GB that only takes the space it uses. The first time it installs Alpine, later it starts from a saved copy.
  - `up --practice` also installs libvirt and a tiny VM called `vmsitter`, with the guest agent. Threads 5 and 7 use it before the Ubuntu VM exists.
  - Every worktree gets its own ports and folder, so several can run at once. Downloads are shared.
- **Done when:** after the first time, `up` gives a machine you can log in to within a minute.
- **Learned from the memory test:**
  - Alpine can start from the network files with `ssh_key=<address>` on the start line. Then `setup-disk -m sys` installs it.
  - Start with `psi=1`, otherwise the stall stats are missing.
  - Keep disks out of `/tmp`. That is memory, both on Alpine and here.
  - Check that a download is complete. The file with kernel modules is 328 MB.
  - For a VM inside with its own address, QEMU's built-in network gives it `10.0.2.16`. Forward a second port to that.

### Thread 3: prepare the host

- **Needs:** 1 (program), 2 (to try it).
- **Files:** `src/check.rs`, `src/setup.rs`, `src/disk.rs`.
- **Build:**
  - `vms check`: virtualization, memory, empty disk space, network cable, SSH keys. For each: fine, or what to do. Below 8 GB of memory it only warns, below 3 GB it stops. The test machine has 4 GB.
  - `vms setup`, first part: ask for the names and the disk, show the plan, ask for a yes. With `--yes` and a full settings file it asks nothing.
  - Install QEMU, libvirt and LVM. Make the pool: 64 KB blocks, 5% spare, the rest for the VM. Create `vm` and the key for the VM. Switch on the service.
  - Add `psi=1` to the start line of the host, otherwise Alpine gives no stall stats. It works after the next restart. Say so, but do not restart.
  - The VM sees its full size right away, but only uses what it fills. It grows until the pool is full.
- **Test:** a disk that is in use, or not empty, is refused.
- **Done when:** on a fresh test machine, `vms setup --yes` ends with a `vm` disk and a running service.
- **Learned:** making the pool can fail the first time on Alpine with "manual repair required". Wait for the disk's name and try again.
- **Leave out:** Ubuntu as host, going on after a power failure.

### Thread 4: Ubuntu VM

- **Needs:** 1 (program), 2 (to try it). Not 3: make the `vm` disk by hand on the test machine.
- **Files:** `src/create.rs`, `src/ssh.rs`, `guest/`.
- **Build:**
  - First install what this part needs itself, also when `setup` runs on a fresh host: `qemu-img`, an SSH client, a maker for the cloud-init disk, and the kernel modules for the direct line and macvtap, also after a restart.
  - Download the Ubuntu 26.04 server cloud image (about 850 MB), check its checksum, put it on the `vm` disk.
  - Give it its name, the owner's keys and the host's key at first start (cloud-init).
  - The libvirt VM: own address on the network card (macvtap), direct line (vsock), guest agent, screen, log of the console, and the label from section 4.
  - Memory: everything, minus 1 GB, or minus 2 GB above 64 GB.
  - The script in `guest/`: guest agent, SSH over the direct line, TRIM.
  - `vms ssh` over the direct line. Setup waits until the VM answers, then shows both addresses.
- **Done when:** `vms ssh` gets you into Ubuntu, and so does normal SSH to its own address.
- **Watch out:** Alpine has no built-in SSH over vsock. Use a small pass-through in our own program, or `socat`.
- **Leave out:** your own ISO, other systems, and the virtual watchdog. Nothing in the MVP uses it, and on its own it could reset the VM before the evidence is saved.

### Thread 5: control the VM

- **Needs:** 1 (program), 2 (the practice VM).
- **Files:** `src/control.rs`, `src/status.rs`, `src/screen.rs`.
- **Build:** `start`, `stop`, `restart`, `status`, `screen`, `enable`, `disable`. `stop` writes `stopped`, `start` removes it. `disable` writes `disabled`, `enable` removes it. `status` says it clearly when vmsitter is disabled, and shows everything in `attention/`, and `stats.json` if it is there.
- **Done when:** every command works once on the practice VM.
- **Leave out:** typing on the screen.

### Thread 6: release and update

- **Needs:** 1 (program and CI), 2 (to try it).
- **Files:** `install.sh`, `src/update.rs`, `.github/workflows/release.yml`.
- **Build:**
  - A version number (tag) builds the program and makes a **draft** release with checksums.
  - `install.sh`: one line that puts the program and the short name `vms` in place. Nothing more.
  - `vms update`: download, check the checksum, put it next to the old one, switch, restart the service. Not healthy within 60 seconds? Then back by itself. `vms rollback` does that by hand.
  - Healthy means: the service runs and gets an answer from libvirt.
  - Both use `VMSITTER_DOWNLOAD` if it is set.
- **Done when:** on the test machine an old version updates to a new one from a local web server, a broken one goes back, and a running VM does not notice.
- **Leave out:** signatures. They must be there before anyone else installs it.

### Thread 7: break it by hand

- **Needs:** 2 (the practice VM). No code.
- **Files:** `docs/plan/measurements.md`.
- **Find out, in this order.** Merge after the first two, because thread 8 waits for them. The rest may follow later.
  - Disk of the VM completely stuck: do SSH, libvirt and stopping QEMU still work?
  - libvirt stuck: can we stop and start the VM without it?
  - 30 minutes of full CPU, memory, disk and network, with 1 GB for the host: does SSH keep answering within 2 seconds?
  - Speed of a VM inside a VM, for the devbox in Proxmox: the same build and disk test on this machine and in a VM on it.
- **Done when:** the page has the numbers, and a yes or no on libvirt.
- **If it is a no:** tell the leader right away. Threads 4, 5, 8 and 10 then need a change.

### Thread 8: comes back by itself

- **Needs:** 3 (running service), 4 (real VM), 5 (`stopped` and `disabled`), 7 (what works when something is stuck).
- **Files:** `src/guard.rs`, `src/crashes.rs`.
- **Build:**
  - VM off or QEMU gone: start it again, unless `stopped` or `disabled` is there.
  - Guest agent and SSH both silent for 10 minutes: save evidence, then reset. The time is a setting, so you can test with one minute.
  - First through libvirt, and stop QEMU directly if that does not answer in 30 seconds.
  - Evidence: reason, last console messages, picture of the screen, and `stats.json` if it is there. Keep the last 20.
  - Three tries in an hour, then stop trying and write it to `attention/guard`.
- **Done when:** shut down from the inside, killed, and frozen: it comes back all three times, and `vms crashes` shows why.
- **Leave out:** restarting the whole machine, a guess at the cause.

### Thread 9: stats

- **Needs:** 3 (running service), 4 (guest agent in Ubuntu).
- **Files:** `src/stats.rs`.
- **Build:** every 5 seconds CPU, memory, disk, **network in and out**, and stall. The last hour in memory, one line per minute on disk for 30 days. The biggest programs in the VM every 30 seconds. Write the newest values to `stats.json`. `vms stats` and `--csv`.
- **Done when:** you load the VM and see it in `vms stats`.
- **Watch out:** memory stall has to come from inside the VM. A missing value is empty, never zero.

### Thread 10: snapshots and wipe

- **Needs:** 3 (pool), 4 (making the VM again after a wipe), 5 (stop and start).
- **Files:** `src/snapshots.rs`, `src/wipe.rs`.
- **Build:**
  - Two snapshots in total, a new one replaces the oldest. One every day at 03:00. Numbers are never used again.
  - `restore` stops the VM, puts the whole disk back and starts it. The snapshot itself stays.
  - The same job checks the pool every 5 seconds. 90% full: delete the oldest. 95%: delete the other one. Still filling up: pause the VM. Each time, write it to `attention/pool`.
  - `vms wipe` with a code, as in section 4.
- **Test:** only the snapshot you name is deleted or replaced, never `vm` itself.
- **Done when:** make a snapshot, delete Ubuntu's system files, restore, and it starts again. Wipe gives a fresh Ubuntu with the same names and keys.

### Thread 11: `vms` inside the VM

- **Needs:** 9 (stats), 10 (snapshots).
- **Files:** `src/gate.rs`, `src/inside.rs`, and for putting our program in the VM also `src/create.rs` and `guest/`. Thread 4 is finished by then.
- **Build:** setup puts the same program in the VM. Inside, `vms snapshot [reason]` and `vms stats` ask the host over the direct line. The host accepts only those two, with a maximum size. An agent may replace both snapshots.
- **Done when:** an agent in the VM makes a snapshot and sees its own stats, and `vms setup` refuses there.

### Thread 12: full run

- **Needs:** 6, 8 and 11, and through those everything before.
- **Files:** `skill/SKILL.md`.
- **Do:** write the skill for agents. Then a fresh agent gets only the skill and a settings file, on a fresh test machine. Nothing is published yet, so the downloads come from a local web server (`VMSITTER_DOWNLOAD`):
  - install, log in, break the VM, see the crash
  - snapshot, restore, wipe
  - update and go back
- Fix what goes wrong, in whichever file it is. At this point no other thread is changing code.
- **Done when:** it all works in one go, without help. Then prepare 0.1 as a draft release.

### Thread 13: real box

- **Needs:** 12, **and the owner:** which box, that its disk may be wiped, and 0.1 published.
- **Do:** install Alpine on 32 GB, install vmsitter, let an agent work in the VM.
- **Done when:** the VM comes back after a crash and after pulling the plug. **That is the MVP.**

### Thread 14: devbox in Proxmox

- **Needs:** 12, **and the owner:** 0.1 published, and a new VM in Proxmox. That VM goes through the owner's own infrastructure, never directly.
- **The new VM needs:** CPU type `host`, a second empty disk, and no MAC filter in Proxmox's firewall for its network card. Otherwise the VM inside gets no network.
- **Do:** the same install as thread 13. Nothing is installed on Proxmox itself.
- **Done when:** the work VM has its own address, comes back after a crash, and its speed is next to the numbers from thread 7.

## 6. Wave checks

The leader does these on a fresh test machine, with what is on `develop`.

| After | Check |
|---|---|
| Wave 2 (3, 4 and 5) | `vms setup --yes`, `vms status`, `vms ssh`. This is the first time 3 and 4 run together. On the test machine setup asks for one restart: then `reboot` and `vms setup --yes` again |
| Wave 3 (8, 9 and 10) | Shut the VM down from the inside: it returns. Restore a snapshot: the guard does not get in the way |
| Wave 4 (11) | An agent in the VM asks for two snapshots: both are replaced, and the VM keeps running |

## 7. After the MVP

**Next is the ISO, release 0.2.** It has its own page with briefs: [the build plan for the ISO](https://github.com/ianwijma/vmsitter/blob/develop/docs/build-plan-iso/index.md), threads 20 to 28.

The others have no briefs yet. First see how the MVP does.

| # | Thread | Needs | Decide first |
|---|---|---|---|
| 15 | Emergency login, virtual watchdog, and restarting the whole machine | 7, 8 | Questions 20 and 27 |
| 16 | Signed updates, before anyone else installs it | 6 and the owner (keys) | |
| 17 | Ubuntu as host, and removing vmsitter again | 12 | |
| 18 | Graphics cards (0.3) | 28 | |
| 19 | Our own ISO (0.2) | | Now threads 20 to 28, on [its own page](https://github.com/ianwijma/vmsitter/blob/develop/docs/build-plan-iso/index.md) |

**Seen during the MVP, small, for later:**

| What | Seen in |
|---|---|
| Under full load 1 in 40 logins to the host takes longer than 2 seconds. Try giving the host priority over the VM | 7 |
| The pool was not checked for over a minute, because `lvs` hung while the test machine froze | 7 |
| Making the pool or the VM's disk sometimes fails on a busy machine. Setup tries again and shows the error. The cause is not known; seen once: "manual repair required" | 3, 11 |
| After a kernel panic the VM is only reset after 10 minutes of silence. The console already shows the panic | 8, 12 |
| The service log has no times | 12 |
| `vms ssh` and `vms status` show raw errors when the VM is dead | 12 |
| How the guard counts silence while something holds the lock was only tried in a container | 8 |
| With `vms disable` on, an old "cannot pause" warning stays until `vms enable` | 10 |
| The README says there is nothing to install yet. Change it when a version is published | 12 |
