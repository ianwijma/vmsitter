# Architecture

Back to [the plan](../index.md).

## 1. Language: Rust

| | Hangs or pauses | Finds mistakes before it runs | One file for every Linux | Speed of building |
|---|---|---|---|---|
| **Rust** | No pauses | Most | Yes | Slower |
| **Go** | Very short pauses | Some | Yes | Fast |
| **Zig** | No pauses | Few | Yes | Still changing (0.17, no 1.0 yet) |
| **TypeScript, Python** | Pauses | Few | Needs a large runtime | Fastest |

**Why Rust fits this project**

- The core is one big "what state is the VM in, and what now?" decision. Rust refuses to build if we forget a case.
- It keeps running when memory is tight, because it only uses what we give it.
- It reads messages from a VM we do not trust. Rust rules out a whole group of security bugs there.
- Agents will write much of the code. A strict compiler is a free first reviewer.

**What it costs:** slower builds and a steeper start. Go would also work. Speed is not a reason: this tool does very little.

**The language is not the big risk.** How Linux behaves with a stuck disk or a stuck graphics card is. That is why step 0 comes before any code.

**How we use it**

- One program with several roles: host service, CLI and helper in the VM.
- Built without outside libraries (static, musl), so the same file runs on Alpine and Ubuntu.
- Simple threads with time limits, no async framework. There are only a handful of things to do at once.
- The core may not crash on an error: no `unwrap`, and no unsafe code outside one small, checked part.

## 2. Running the VM: libvirt first

| | libvirt | QEMU directly | Cloud Hypervisor |
|---|---|---|---|
| Time to MVP | Shortest | Longer | Longer |
| Screen from power-on | Yes | Yes | Not found in its docs |
| Own ISO | Yes | Yes | Not found in its docs |
| Graphics card | Does much for us | We do it ourselves | Possible |
| Can get stuck | Yes, one stuck VM can block it | Less | Less |

Decided: libvirt first. It is the right choice for a fast MVP, with three protections:

1. **Never wait for it.** We call libvirt's own command (`virsh`) as a separate process with a time limit. This also keeps our program a single file.
2. **A way around it.** If libvirt does not answer, the host stops the QEMU process itself.
3. **One small place in the code** knows about libvirt, so replacing it later stays cheap.

**We switch to QEMU directly if:** libvirt gets stuck in the step 0 or step 2 tests in a way we cannot work around, or it needs the disk to answer.

## 3. The parts

![The core on the host decides and never waits. The CLI gives it commands. It tells the disk worker and libvirt what to do. The emergency login and the gate bring requests to it. The helper in the VM asks the gate.](../diagrams/parts.svg)

| Part | Job | May it hang? | Rights |
|---|---|---|---|
| Core | Watches the VM, decides, keeps the last hour of stats | **Never.** Locked in memory, does not touch the disk | Root |
| Disk worker | Snapshots, history, images | Yes. The core carries on without it | Root |
| Gate | Reads requests from the VM | Yes, can be restarted | None |
| Emergency login | SSH and CLI from memory (question 20) | No | Root, keys only |
| CLI | Talks to the core | Yes, with a time limit | Whoever logs in |
| Helper | Lives in the VM, see section 7 | Yes | In the VM only |

A separate disk worker is needed because Linux cannot cancel a stuck write. Whoever does the write hangs, so that must not be the core.

**The MVP is simpler than this.** Commands do their work directly, and the separate disk worker, the gate without rights and the emergency login come later. See the [build plan](../build-plan/index.md).

## 4. How the host stays reachable

| VM uses up all... | Protection |
|---|---|
| CPU | The host goes first. Setting: keep one core for the host |
| Memory | The VM gets a fixed amount and can never take more. No swap for the VM's memory |
| Disk speed | The core and the emergency login do not need the disk. The VM's writes skip the host's memory (`cache=none`), so they cannot pile up |
| Disk space | The VM disk is never larger than the space there is. Snapshots go first |
| Network | The host's own traffic goes first. **New: this was missing in the earlier tests** |

**Memory for the host**

| Machine | The host keeps |
|---|---|
| Its own, up to 64 GB | 1 GB |
| Its own, more than 64 GB | 2 GB |
| Your current Linux, with a desktop | 4 GB (estimate) |

First measurement (2027-01-01): Alpine 3.25 with libvirt in a 6 GB test VM, and a VM inside it with memory, CPU, disk and network fully in use for 40 seconds.

| The host keeps | Least memory free | Result |
|---|---|---|
| **1 GB** | 507 MB | Every new SSH login within 1 second. Snapshot and a large download went fine |
| 768 MB | 223 MB | The same |
| 512 MB | 95 MB | The same, but no room for surprises |
| 384 MB | About 55 MB | The host answers, but the VM does not get through its start-up |

- **More memory in the machine costs the host a little:** about 2 MB per GB. Calculated from tests with 6 and 10 GB, so 128 GB costs about 270 MB.
- **Not in this test:** our own tool and emergency login, a graphics card, real hardware, and 30 minutes at full load. Step 0 and the later steps measure those.
- **Our ISO (0.2) needs the same,** because it installs the same Alpine. A host that runs from memory would need its own measurement.

## 5. When the VM does not come back

![The VM is dead. 1: save evidence, 30 seconds at most. 2: reset through libvirt. 3: stop QEMU directly. 4: restart the whole machine. As soon as one step works, the VM runs again.](../diagrams/restart.svg)

- **If the host itself hangs,** nobody is left to do these steps. A hardware watchdog then restarts the machine.
- **Correction to the earlier plan:** with a fully stuck disk, QEMU often cannot be stopped at all. Only a restart of the machine helps then. The host does that straight through the kernel, without waiting for the disk.
- **No endless loop:** after three failed tries within an hour, the host stops trying, stays reachable and warns.
- On a Linux you also use for other things, restarting the machine is off by default (question 27). You then get a warning instead.

## 6. Storage

Layout on a 1 TB disk:

| Part | Size | Holds |
|---|---|---|
| Host | 32 GB | Linux, settings, stats, VM images |
| Spare | 5% | Repairs, and room for growth of the snapshot administration |
| VM and snapshots | 918 GB | One LVM thin pool |

**With our ISO you choose what the host keeps:** 24, 32 or 64 GB. The VM then gets 926, 918 or 886 GB.

- **Settings, stats and images live apart from the VM pool**, so a full VM cannot block them.
- **Small blocks (64 KB), chosen at creation.** After a snapshot, the first write to a block copies the whole block. Large blocks make snapshots grow much faster. This cannot be changed later.
- **2 GB for the snapshot administration.** 918 GB in 64 KB blocks needs about 0.7 GB. If this runs out, the VM disk stops working and needs a repair, so we take plenty.
- **Free space comes back** only if the VM reports deleted files (TRIM). The VM script switches that on.
- **Making the pool can fail on Alpine.** In our test LVM said "manual repair required" on a brand new pool, and it worked on the second try. Probably LVM looks before Alpine has made the disk's name. Setup must wait and try again.

**When space runs low**

| Pool use | Action |
|---|---|
| 80% | Warn |
| 90% | Delete the oldest snapshot |
| 95% | Delete the other one |
| Still filling | Pause the VM before its disk gives errors |

Linux holds writes for 60 seconds when the pool is full, then gives errors that can damage the VM's files. A fast SSD fills the last 10% in about half a minute, so the core checks every 5 seconds.

## 7. How the host and the VM talk

| Way | Direction | Good | Less good |
|---|---|---|---|
| **QEMU guest agent** | Host to VM | Standard, libvirt knows it, in Ubuntu's packages | Host asks, VM cannot |
| **SSH over vsock** | Host to VM | Works when the VM's network is broken. Automatic in Ubuntu 26.04 | Newer systems only |
| **Our helper over vsock** | VM to host | No network, no keys | We build it |
| Virtual watchdog | VM to host | Shows that the VM is really alive, even without the agent | Ubuntu switches it off by default |
| Normal network | Both | Known | The VM could then reach the host. We do not want that |

**Decided:** the first three. The watchdog follows after the MVP. The normal network is not used for this.

**The helper is the same `vms` program.** It knows where it is from the product name of the machine. The host gives the VM's virtual hardware the name `vmsitter VM`, and nobody inside the VM can change that. Only asking "am I in a VM?" would be wrong, because the host can be a VM too, such as a devbox in Proxmox.

**What the helper may ask:** "make a snapshot" and "give me my stats". Nothing else. Messages have a fixed shape and a maximum size, and the VM can ask only a few times per hour.

## 8. Network

- The VM gets its own address on your network, directly on the network card (macvtap).
- So you see two machines on your network: the host and the VM. No port forwarding.
- The host counts what goes in and out of the VM.
- The host's network settings do not change, so setup cannot cut you off.
- The VM and its own host cannot reach each other over the network. They use the direct line from section 7.
- **Wired only in the MVP.** Most Wi-Fi networks refuse a second machine behind one card.

## 9. Stats

| Stat | Where it comes from |
|---|---|
| CPU, disk, network | The Linux kernel on the host |
| Memory use, memory stall | From inside the VM, through the guest agent |
| CPU and disk stall | The kernel on the host |

Three traps we found:

1. **Memory stall seen from the host says nothing**, because the VM has a fixed amount of memory. It must come from inside the VM.
2. **Disk stall can show a false alarm.** Since QEMU 10.2, an idle VM can look almost 100% stalled. We compare it with the real disk activity.
3. **Alpine has stall stats switched off.** It needs the start option `psi=1`.

## 10. Security

| Danger | Protection |
|---|---|
| Agent logs in to the host | No host keys in the VM, no network path to its own host, login with keys only |
| Agent reaches *another* host over the network | Keys only. Setting: only allow certain addresses |
| Agent sends harmful messages to the host | The gate has no rights and knows two requests |
| Agent pushes out the good snapshots | None, this is accepted. An agent inside the VM may replace both |
| Agent breaks out of the VM | QEMU runs as an ordinary user with few rights. Security updates matter most here |
| Fake update | Every release is signed. The tool refuses anything else |
| Changed graphics card firmware (from 0.3) | Cannot be fully prevented. A full reset does not clean it |

vmsitter protects the host from accidents first. It is not a prison for an attacker.

## 11. What could sink this

| Risk | How we find out |
|---|---|
| The host still slows down with a full disk | Step 0 |
| libvirt gets stuck together with the VM | Step 0 and 2 |
| Snapshots grow so fast that two days is not possible | Step 3, measure for a week |
| Deleting a snapshot is too slow on a busy disk | Step 3 |
| A graphics card does not come back after a reset | Step 6, per machine |

## Sources

- Rust building blocks: [rustix](https://crates.io/crates/rustix), [vsock](https://crates.io/crates/vsock), [minisign-verify](https://crates.io/crates/minisign-verify)
- [Zig downloads](https://ziglang.org/download/): 0.17.1 is the newest release
- Incus and Proxmox run QEMU without libvirt: [comparison](https://victor.alphabravo.io/blog/kvm-qemu-libvirt-who-does-what/), [Incus 6.5](https://linuxcontainers.org/incus/news/2024_09_06_23_36.html)
- One stuck VM can block libvirt: [1337073](https://bugzilla.redhat.com/show_bug.cgi?id=1337073), [853839](https://bugzilla.redhat.com/show_bug.cgi?id=853839) (older reports)
- [Cloud Hypervisor README](https://github.com/cloud-hypervisor/cloud-hypervisor)
- [Kernel docs on thin pools](https://docs.kernel.org/admin-guide/device-mapper/thin-provisioning.html), and the `lvmthin` manual
- False disk stall: [Proxmox patch](https://lore.proxmox.com/pve-devel/525c4dad-6d04-41f0-8a21-9302b0c6baa4@proxmox.com/T/), [Incus issue](https://github.com/zabbly/incus/issues/134)
- [SSH over vsock in systemd](https://www.freedesktop.org/software/systemd/man/latest/systemd-ssh-generator.html)
- [macvtap: guest cannot reach host](https://docs.redhat.com/en/documentation/red_hat_enterprise_linux/6/html/virtualization_host_configuration_and_guest_installation_guide/app_macvtap)

Not from a source, but from general knowledge and still to be tested: QEMU that cannot be stopped with a stuck disk, and macvtap over Wi-Fi.
