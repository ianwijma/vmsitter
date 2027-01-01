# Daily use

Back to [the plan](../index.md).

## 1. Who can do what

| | You or a trusted agent, on the host | Agent inside the VM |
|---|---|---|
| Work in the VM | Yes | Yes, anything |
| Log in to the host | Yes | **No** |
| See stats | Yes | Its own |
| Make a snapshot | Yes | Ask for one |
| Restore, reset, full reset | Yes | **No** |
| Update vmsitter | Yes | **No** |

- The same SSH keys work on the host and the VM.
- You log in to the VM directly. If its network is broken, you go through the host.
- You see the VM's screen from power-on, also through the host.

## 2. The commands

| Command | Does |
|---|---|
| `vms` | Shows the help |
| `vms check` | What is missing on this machine |
| `vms setup` | The whole install, once per machine. Shows the plan first |
| `vms status` | Is it running, is it healthy, what needs attention? |
| `vms ssh` | Log in to the VM, also if its network is broken |
| `vms start`, `stop`, `restart` | The VM. After `stop` it stays off until `start` |
| `vms screen` | A picture of the VM's screen |
| `vms crashes [number]` | Past crashes, and the evidence for one |
| `vms stats [--csv]` | Now and the last hour |
| `vms snapshots` | The list |
| `vms snapshot [reason]` | Make one |
| `vms restore <number>`, `delete <number>` | One snapshot |
| `vms disable`, `enable` | vmsitter leaves the VM alone until you enable it again. The VM keeps running |
| `vms wipe` | Full reset, see section 7 |
| `vms update`, `rollback` | New version, or back to the old one |

**Inside the VM** only `vms snapshot` and `vms stats` work.

**Rules for the output:** say what happened, say what you can do next, keep it short. Plain text for everyone.

## 3. When is the VM dead?

| What the host sees | Meaning | What it does |
|---|---|---|
| The VM shut itself down | Normal | Starts it again |
| QEMU is gone | Crashed | Starts it again right away |
| The kernel in the VM reports a crash | Crashed | Saves evidence, resets |
| Watchdog silent for 3 minutes | Frozen | Saves evidence, resets |
| Watchdog fine, but no answer from the guest agent *and* SSH for **10 minutes** | Locked up | Saves evidence, resets |
| One of the two still answers | Busy, or half broken | Warns only |
| The VM answers the host, but not the network | The VM's network is broken | Warns only. A reset often does not help, and you can get in through the host |
| Just started | Starting up | Waits 10 minutes before judging |
| You used `vms stop` | You want it off | Leaves it off until `vms start` |
| You used `vms disable` | You are working on it | Does nothing until `vms enable`. The status shows it |

A VM without our script has no watchdog or guest agent. The host then only sees "running" or "gone", and says so.

## 4. Evidence

Saved *before* the reset, in 30 seconds at most. What is not ready by then is skipped.

| What | Tells you |
|---|---|
| Stats of the last hour | What was filling up |
| **The biggest programs in the VM, every 30 seconds** | *Who* was filling it up |
| Last messages of the VM | For example "out of memory" |
| Picture of the screen | What it was showing |
| Which checks failed, and when | Why the host stepped in |
| System log of the crash, fetched after the restart | What the VM itself noticed |

- **All of this is collected in memory along the way**, because a frozen VM cannot answer any more.
- The last 20 crashes are kept.
- **A full copy of the VM's memory** is possible for deep research, but is off by default. It is as large as the memory and can contain passwords.
- If the disk is stuck, the evidence stays in the host's memory and is saved later. If the machine has to restart, that part is lost.

Each crash gets a likely cause in plain words, for example "memory full, then disk busy". Always with the numbers next to it, because it is a guess.

## 5. Stats

- Every 5 seconds, the last hour in memory.
- Every minute on disk, for 30 days. About 10 MB (estimate).
- CPU, memory, network, disk, and how long the VM waited for CPU, disk and memory.
- No data is shown as empty, never as zero.

## 6. Snapshots

- **Two in total.** One is made every day. Your own count too.
- A new one takes the place of the oldest.
- An agent inside the VM may replace both. So two requests in a row remove every older snapshot.
- Each has a number that is never used again, a time and a short reason.
- Restoring puts back the **whole** VM. Everything after it is gone.
- When the disk gets full, snapshots disappear by themselves. The VM always goes first.

**Two days of undo is a goal, not a promise.** A busy devbox writes hundreds of GB a day. Step 3 measures what remains.

**Not a backup:** snapshots are on the same disk. Broken disk, everything gone.

## 7. Full reset

1. `vms wipe`, only from the host. It shows what you would lose, and a code. Nothing has changed yet.
2. `vms wipe --confirm <code>`, within 5 minutes.
3. The image is checked first. If it is damaged, nothing is wiped.
4. The VM and its snapshots are wiped.
5. The VM is set up again as on the first day, with the same names and keys.

The code stops accidents, such as an old command from the history. It does not stop an agent on the host that really wants to wipe.

With Ubuntu Server (0.1) that takes a few minutes. With Ubuntu Desktop (0.2) 10 to 15 minutes, without a new download. With your own ISO, its installer runs again.

## 8. What can go wrong

| Situation | What happens |
|---|---|
| VM crashes over and over | Three tries in an hour, then stop and warn. Restoring a snapshot is suggested |
| The agent breaks the VM's start-up | It never answers, so after three tries you get the same advice |
| The agent removes our script | The host sees less and says so. Running it again repairs it |
| The VM disk is full from the inside | The VM stays reachable through the host. Snapshots do not help here |
| Snapshot during heavy disk use | May take longer. The VM is paused very briefly |
| Snapshot of a running database | Like pulling the plug at that moment. We ask the VM to write everything first, for 10 seconds at most |
| Restore during work | The VM is stopped first. The current state is not kept, and the tool says so |
| Clock in the VM is wrong after a pause | The guest agent sets it right |
| The host's disk breaks | New disk, install again. vmsitter has no backup |
| Power failure | The machine starts again and so does the VM, if the BIOS is set to do so. The check looks at this where it can |
| You stopped the VM yourself | It stays off until you start it |
