# Measurements: breaking it by hand

Back to [the plan](../index.md). This is thread 7 of the [build plan](../build-plan/index.md).

## The answers

| Question | Answer |
|---|---|
| VM's disk stuck: does the host stay usable? | **Yes** |
| VM's disk stuck: can QEMU be stopped? | **No.** It ends when the disk comes back |
| libvirt stuck: can we stop the VM without it? | **Yes**, by killing QEMU |
| libvirt stuck: can we start the VM without it? | **No.** But we can repair libvirt without touching a running VM |
| VM under full load: does SSH to the host answer within 2 s? | **Mostly, not always.** 13 of 552 logins took longer, the worst 6.4 s. None failed |
| Devbox in Proxmox: how much slower is a VM inside the devbox? | Build: **hardly at all**. Disk reads: **a third to two thirds** slower. [Details](#4-speed-of-a-vm-inside-a-vm) |

**Sections 1 and 2 were measured on the test machine:** Alpine, libvirt 12.9.0, a tiny Alpine VM inside a VM, with the same disk settings as the real VM. "Stuck" is `dmsetup suspend`: reads and writes wait and never fail. Most rounds ran once for each disk. A real broken disk can behave differently.

## 1. The VM's disk is stuck

The VM was writing. `vm` means only its disk was suspended, `pool` means the whole thin pool.

### What still answers

| What | `vm` stuck | `pool` stuck |
|---|---|---|
| New SSH to the host | 0.3 to 1.0 s | 0.2 to 0.3 s |
| Host: write 100 MB, `sync`, start a program | works | works |
| `lvs`, `dmsetup status` | 0.2 s | 0.1 s |
| `vms status` | 0.5 s, says **healthy** | 0.2 s, says **healthy** |
| `virsh list`, `domstate`, guest agent ping | under 0.3 s | under 0.3 s |
| `virsh screenshot` | 0.5 s | 0.2 s |
| SSH into the VM | works | no answer in 10 s |

**A stuck disk does not look like a dead VM.** The guest agent keeps answering.

### Trying to end the VM

| Action | Result, the same for `vm` and `pool` |
|---|---|
| `virsh reset` | No answer in 60 s. After this the screenshot and the guest agent stop answering too |
| `virsh destroy` | Fails after 41 s: "Device or resource busy" |
| SIGTERM to QEMU | Nothing happens in 30 s |
| SIGKILL to QEMU | Only the main thread ends (zombie). The others stay in state **D** |
| `virsh start` after that | Refused: "Domain is already active". No second QEMU appears |
| `vms stop` | Fails after 191 s, and holds the lock all that time |

After a SIGKILL, `virsh domstate` still said `running`. After a `destroy` or SIGTERM it said `in shutdown`.

### When the disk comes back

| Before | After `dmsetup resume` |
|---|---|
| Nothing done | The same VM goes on, no restart |
| Any destroy or kill | QEMU ends by itself, the VM is `shut off` |
| Then `virsh start` | Works every time: 5 s to start, 16 to 45 s until the guest agent answers |

## 2. libvirt is stuck

`libvirtd` on SIGSTOP.

| What | Result |
|---|---|
| `vms status` | Answers in 10 s: "no answer from libvirt" |
| `virsh start`, `vms start` | Fail. Nothing starts later either, when libvirt goes on |
| `vms stop`, VM running | Ends QEMU by its pid file after about 90 s (check of thread 5) |
| `rc-service libvirtd restart` | **Fails**: "1 process refused to stop" |
| `kill -9` libvirtd, then `rc-service libvirtd restart` | Works in 0.1 s. Same QEMU, the guest did not restart |
| `virsh destroy` and `start` after that | Work |

A killed `libvirtd` (not only stuck) also leaves the VM running.

**Repair with the disk stuck too** (QEMU already killed, still in state D): safe. The new `libvirtd` keeps the pid file, still says `running`, and refuses `virsh start`. No second QEMU. When the disk came back the VM went `shut off` and started fine.

## For thread 8

### Fix first: "QEMU is really gone"

With libvirt stuck **and** the disk stuck, `vms stop` said "The VM is off" (exit 0) while 10 threads of QEMU were still in state D. `kill_qemu` in `src/control.rs` takes an empty `/proc/<pid>/cmdline` as gone, and a zombie main thread has one.

| `/proc/<pid>` | Means |
|---|---|
| Does not exist | Gone |
| State `Z` in `stat` (after the last `)`), and `task/` has one entry | Gone |
| State `Z`, and `task/` has more entries | **Killed, but stuck on the disk** |

Check that the process is the VM (`guest=vmsitter,` in `cmdline`) **before** the kill. A zombie has no `cmdline`, so today it gets "process is not the VM".

### The steps, in this order

Take the lock. Do nothing if `stopped` or `disabled` is there.

| # | Step | Time limit | If it fails |
|---|---|---|---|
| 1 | `virsh domstate` | 10 s | Step 2 |
| 2 | Repair libvirt: `kill -9` the pid in `/run/libvirtd.pid` (check that it is libvirtd), `rc-service libvirtd restart`, `domstate` again | 10 s, 30 s, 10 s | Write `attention/guard` |
| 3 | Is QEMU killed but stuck (table above)? | | Write `attention/guard`, do not start, do not count a try. Look again later |
| 4 | VM `shut off`: `virsh start` | 60 s | Write `attention/guard` |
| 5 | Running but silent for 10 minutes: save the evidence **first** | 10 s per `virsh` call | Go on without the missing part |
| 6 | `virsh reset` | 30 s | Step 7 |
| 7 | `virsh destroy` | 30 s | Step 8 |
| 8 | SIGKILL QEMU, wait until really gone | 10 s | Step 3 |
| 9 | `virsh start` | 60 s | Write `attention/guard` |

- **Every `virsh start` is a try** (steps 4 and 9), also when it works. After three in an hour: stop, and write `attention/guard`.
- **Do not trust `running` alone.** Check the process too (step 3).
- **Evidence before reset.** A hung reset blocks the screenshot.
- **A stuck disk rarely reaches step 5,** because the guest agent still answers. When the disk comes back, the VM simply goes on.
- `paused` is not `shut off`: leave it alone.

## For thread 10: a full pool

- `lvs` and `dmsetup status` answered while the disk or pool was suspended. Making or deleting a snapshot then was **not measured**: give it a time limit.
- Pausing the VM goes through libvirt. If libvirt does not answer, repair it first (step 2).
- A pool that is really full was **not measured**. `dmsetup suspend` is a different thing.

## 3. Full load for 30 minutes

A real Ubuntu 26.04 VM made by `vms setup`, on a test machine with 4 GB and 4 CPUs. The VM had 2.7 GB, so the host kept 1 GB. The test machine is a VM on a 24-CPU computer, which is itself a VM. So the host here is already one level deep.

### Was it really loaded?

| What | Load | In `vms stats`, over 31 minutes |
|---|---|---|
| CPU | `stress-ng`, 4 workers | 88 to 99 % every minute |
| Memory | `stress-ng`, 2 × 1 GB | 2.5 of 2.7 GB used most of the time |
| Disk | `fio`, random 4 KiB and sequential 1 MiB, no cache | 47 GiB read, 47 GiB written |
| Network | SSH streams both ways, from outside the VM | in 24 to 36 MiB/s, out 28 to 44 MiB/s |

### SSH to the host

A new login every few seconds.

| Login from | Logins | Typical | 95 % | Worst | Over 2 s | Failed |
|---|---|---|---|---|---|---|
| Outside, no load (before) | 25 | 0.14 s | | 0.15 s | 0 | 0 |
| Outside, full load | 552 | 0.16 s | 1.13 s | 6.4 s | **13** | 0 |
| The host itself, full load | 336 | 0.16 s | 0.34 s | 6.0 s | **4** | 0 |

The login from the host itself does not use the virtual network, so the slow ones are not only the network's fault. We did not look for the cause.

### The host

| What | Result |
|---|---|
| `vms status` every minute | 31 of 31: running, healthy. Slowest 3.9 s |
| Lowest free memory | 585 MB available (175 MB unused) |
| Memory stall | 0 |
| CPU stall, `some`, 10 s average | typical 21 %, worst 44 % |
| Disk stall, 10 s average | `some`: typical 88 %, worst 99 %. `full`: worst 5 % |
| The guard | Did nothing, which is right: same QEMU all the time, no crash saved, nothing in `attention/` |

The computer under the test machine was also used by others: load 6 to 16 on 24 CPUs, including this test.

## 4. Speed of a VM inside a VM

The same compiler and `fio` files at every level, all with Ubuntu 26.04 programs, 4 CPUs.

| Level | What | Memory | Disk |
|---|---|---|---|
| A | The computer, itself a VM, held to 4 CPUs | 46 GB | Its own file system |
| B | The test machine, a VM on A. `vms` VM off. A `chroot` with the files of C | 4 GB | A file on A |
| C | The Ubuntu VM inside B | 2.7 GB | `vms` thin disk, inside a file on A |

Three rounds, A, B and C in turn, never two at once. The computer was busy with other work: load 7 to 25 on 24 CPUs. B and C do not use the cache of A for their disks (`cache=none`).

### Build vmsitter (release, from scratch)

| | A | B | C | C compared to B |
|---|---|---|---|---|
| Busy computer, middle of 3 | 18.8 s | 19.6 s | 30.6 s | 1.6× as long |
| Quieter computer (load about 4), once | 15.8 s | 15.5 s | 25.4 s | 1.6× as long |

### Disk, without the cache

Middle of 3 runs of 20 s, with the lowest and highest.

| Test | A | B | C |
|---|---|---|---|
| Sequential read, MiB/s | 5950 (4930 to 6320) | 3910 (3740 to 4500) | 1750 (1710 to 1790) |
| Sequential write, MiB/s | 7560 (5110 to 8050) | 144 (19 to 154) | 253 (173 to 1410) |
| Random read 4 KiB, 32 at once, per second | 112 000 (107 000 to 114 000) | 45 900 (500 to 53 700) | 6500 (6200 to 7300) |
| Random write 4 KiB, 32 at once, per second | 6400 (5900 to 94 000) | 5000 (1100 to 24 600) | 1400 (690 to 1600) |
| Random read 4 KiB, one at a time, per second | 22 300 (20 900 to 23 200) | 7300 (6700 to 9200) | 1030 (830 to 1060) |
| Random write 4 KiB, one at a time, per second | 4400 (3800 to 6400) | 2600 (1800 to 3400) | 800 (670 to 900) |

**Writes swing a lot**, on A too. Trust the reads more than the writes.

### For a devbox in Proxmox

| In this test | In Proxmox |
|---|---|
| A | The devbox itself |
| B | The work VM inside the devbox |
| C | One level deeper than the plan needs |

- **Build:** from A to B it cost almost nothing. One level further it took 1.6× as long. We expect a devbox's work VM to be like the first step.
- **Disk:** from A to B, reads already lost a third to two thirds. Sequential writes were far slower. Small writes were too uneven to say how much.
- **Not the same setup:** Proxmox normally gives a VM a block disk, not a file, and the work VM also goes through the `vms` thin disk. Thread 14 has to measure the real thing.

### Seen during the disk test

| What | Note |
|---|---|
| The test machine (B) stopped answering SSH for up to a few minutes | While `fio` ran in B or C |
| Its kernel reported a stuck CPU 3 times (`rcu` stall, soft lockup) | A virtual CPU did not run for over 20 s. Cause not known |
| The service log said `lvs took longer than 60s` | **For thread 10:** the pool was not checked for over a minute |

None of this showed up in the 30 minutes of section 3.
