# Roadmap

Back to [the plan](../index.md).

**Steps 0 to 5 are the MVP.** The [build plan](../build-plan/index.md) splits them into threads that run at the same time. There we go for the happy path first. The "Done when" tests below are the full version, and come after the MVP.

![Steps 0 to 7: proof by hand, one command gives a VM, the VM comes back by itself, look and undo, the VM can ask its host, first release 0.1, our ISO 0.2, graphics cards 0.3.](../diagrams/roadmap.svg)

## Step 0: proof by hand

No code. It runs next to the building, as thread 7. In a test VM: Alpine, libvirt and a VM inside, set up by hand.

| Test | Passes if |
|---|---|
| The VM uses all its memory | The host answers within 2 seconds |
| 30 minutes of full CPU, memory, disk **and network** | The same, the whole time |
| The VM's disk is stuck completely | We know what still works: SSH, libvirt, stopping QEMU |
| libvirt is stuck | We can still stop the VM |

**Result:** a page of measurements, and a yes or no to libvirt. Also the host's memory use over 30 minutes. The [first short measurement](architecture.md) is done: 1 GB is enough.

**If it fails:** we change the design, not the test.

## Step 1: one command gives you a VM

- Check, plan, go. On Alpine first, Ubuntu after the MVP.
- Ready-made Ubuntu with your keys, and the VM script.
- Status, start, stop, log in, screen.

**Done when:** an agent with only the skill and a settings file gets a working VM on an empty test machine.

## Step 2: the VM comes back by itself

- Restart after a shutdown, crash, freeze, or 10 minutes without an answer.
- Evidence for every crash.
- After the MVP: emergency login in memory, and restarting the whole machine (questions 20 and 27).

**Done when:** we break the VM in ten different ways and it comes back every time, with the right likely cause.

**From here it is already useful to you.** The rest makes it complete.

## Step 3: look and undo

- Stats with history and CSV.
- Two snapshots, restore, full reset.
- Snapshots make way when the disk fills up.

**Done when:** filling the disk at full speed never damages the VM. After a week of real work, we also know how many days of undo are left.

## Step 4: the VM can ask its host

- The helper in the VM: make a snapshot, see its own stats.

**Done when:** an agent can use both, and random junk messages do nothing.

**If the MVP takes too long, this step moves to after 0.1.** Everything else also works without it.

## Step 5: release 0.1, the MVP

- Install script, releases, update with a way back. Signatures follow before anyone else installs it.
- First install on a real box, and one on a devbox in Proxmox.

**The MVP is there** once it runs on the real box. **Done when:** that box does real work for two weeks without you losing access to it.

## Step 6: our ISO, 0.2

- One ISO for everyone, with a folder on the stick for your SSH keys.
- Six short steps, and then it installs the host, vmsitter and Ubuntu by itself.
- The VM becomes the full Ubuntu Desktop, with the tools you tick.
- A monitor on the host shows the addresses, the state and the stats.

Details: [The ISO](iso.md). Who builds it: [threads 20 to 28](../build-plan-iso/index.md).

**Done when:** an empty PC becomes a devbox from one stick. With a settings file on it, nobody touches a keyboard.

## Step 7: graphics, 0.3

- Graphics card to the VM, full-size and built-in.
- Only one card? Then the installer asks what the monitor shows: the host or the VM.
- If the card does not come back: restart the machine. Still not? Then start without the card and warn.
- Take over an existing desktop Linux completely, with a way back in the start menu.

**Done when:** a game test that used to crash the whole machine now only takes down the VM.

## Later, in no fixed order

| Idea | Why not now |
|---|---|
| Move your old system into the VM | Useful for existing devboxes, but many kinds of systems |
| The VM in one big file | For a Linux without a free disk |
| VM script for other systems | After Ubuntu |
| Several disks, each with or without snapshots | One disk is enough to start with |
| Automatic updates | Only once the way back has proven itself |
| Web page | The CLI comes first |
| Setup in a browser | [Issue 8](https://github.com/ianwijma/vmsitter/issues/8) |
| A host that runs from memory | First find out if it is worth it: [issue 5](https://github.com/ianwijma/vmsitter/issues/5) |
| See and use the VM's desktop from your own computer | `vms screen` gives a picture for now |
| Save and move the VM to another machine | |
| Secure Boot | Needs our own keys in the BIOS |
| Wi-Fi without a cable | The VM then has no address of its own |

## Before telling others about it

- Choose a licence.
- Have someone else install it, with only the documentation.
