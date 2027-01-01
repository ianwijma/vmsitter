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

## 2. What the CLI must be able to do

**These are needs, not commands.** We design the commands together first (question 23).

| Need | In |
|---|---|
| Check the machine, show the plan, set up | Step 1 |
| See at a glance: is it running, is it healthy, what needs attention? | Step 1 |
| Start, stop and restart the VM | Step 1 |
| Get into the VM, see its screen, type on it | Step 1 |
| See past crashes and the evidence for each | Step 2 |
| Pause the automatic restart, for maintenance | Step 2 |
| Stats: short, over time, and as CSV | Step 3 |
| Snapshots: list, make, restore, delete | Step 3 |
| Full reset, change the image or ISO | Step 3 |
| Update, and go back | Step 5 |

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
| You paused it | Maintenance | Does nothing |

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
- An agent inside the VM can hold at most one of the two (question 26), so a good one always remains.
- Each has a number that is never used again, a time and a short reason.
- Restoring puts back the **whole** VM. Everything after it is gone.
- When the disk gets full, snapshots disappear by themselves. The VM always goes first.

**Two days of undo is a goal, not a promise.** A busy devbox writes hundreds of GB a day. Step 3 measures what remains.

**Not a backup:** snapshots are on the same disk. Broken disk, everything gone.

## 7. Full reset

1. Only from the host, with an extra confirmation.
2. The image is checked first. If it is damaged, nothing is wiped.
3. The VM and its snapshots are wiped.
4. The VM is set up again as on the first day, with your keys.

With the ready-made Ubuntu that takes minutes. With your own ISO, its installer runs again.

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
