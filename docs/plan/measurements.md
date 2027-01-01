# Measurements: breaking it by hand

Back to [the plan](../index.md). This is thread 7 of the [build plan](../build-plan/index.md).

## The answers

| Question | Answer |
|---|---|
| VM's disk stuck: does the host stay usable? | **Yes** |
| VM's disk stuck: can QEMU be stopped? | **No.** It ends when the disk comes back |
| libvirt stuck: can we stop the VM without it? | **Yes**, by killing QEMU |
| libvirt stuck: can we start the VM without it? | **No.** But we can repair libvirt without touching a running VM |

**Measured on the test machine:** Alpine, libvirt 12.9.0, a tiny Alpine VM inside a VM, with the same disk settings as the real VM. "Stuck" is `dmsetup suspend`: reads and writes wait and never fail. Most rounds ran once for each disk. A real broken disk can behave differently.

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

## Not measured yet

- 30 minutes of full CPU, memory, disk and network, with 1 GB for the host.
- Speed of a VM inside a VM.
