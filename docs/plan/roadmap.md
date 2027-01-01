# Roadmap

Back to [the plan](../index.md).

Each step ends with something that works and a test that proves it. We only go on once that test passes.

![Steps 0 to 7: proof by hand, one command gives a VM, the VM comes back by itself, look and undo, the VM can ask its host, first release 0.1, graphics cards 0.2, our ISO 0.3.](../diagrams/roadmap.svg)

## Step 0: proof by hand

No code. In a test VM: Alpine, libvirt and an Ubuntu VM, set up by hand.

| Test | Passes if |
|---|---|
| The VM uses all its memory | The host answers within 2 seconds |
| 30 minutes of full CPU, memory, disk **and network** | The same, the whole time |
| The VM's disk is stuck completely | We know what still works: SSH, libvirt, stopping QEMU |
| libvirt is stuck | We can still stop the VM |

**Result:** a page of measurements, and a yes or no to libvirt. Also the host's memory use over 30 minutes. The [first short measurement](architecture.md) is done: 1 GB is enough.

**If it fails:** we change the design, not the test.

## Step 1: one command gives you a VM

- First: design the CLI together (question 23), and confirm questions 17, 18 and 19.
- Check, plan, go. On Alpine and Ubuntu.
- Ready-made Ubuntu with your keys, and the VM script.
- Status, start, stop, log in, screen.

**Done when:** an agent with only the skill and a settings file gets a working VM on an empty test machine.

## Step 2: the VM comes back by itself

- First: confirm questions 20 and 27.
- Restart after a shutdown, crash, freeze, or 10 minutes without an answer.
- Evidence for every crash.
- Emergency login in memory.

**Done when:** we break the VM in ten different ways and it comes back every time, with the right likely cause.

**From here it is already useful to you.** The rest makes it complete.

## Step 3: look and undo

- First: confirm question 26.
- Stats with history and CSV.
- Two snapshots, restore, full reset.
- Snapshots make way when the disk fills up.

**Done when:** filling the disk at full speed never damages the VM. After a week of real work, we also know how many days of undo are left.

## Step 4: the VM can ask its host

- The helper in the VM: make a snapshot, see its own stats.

**Done when:** an agent can use both, and random junk messages do nothing.

**If the MVP takes too long, this step moves to after 0.1.** Everything else also works without it.

## Step 5: release 0.1, the MVP

- Install script, signed releases, update with a way back.
- First install on a real mini PC.

**Done when:** the mini PC runs real work for two weeks without you losing access to it.

## Step 6: graphics, 0.2

- Graphics card to the VM, full-size and built-in.
- If the card does not come back: restart the machine. Still not? Then start without the card and warn.
- Take over an existing desktop Linux completely, with a way back in the start menu.

**Done when:** a game test that used to crash the whole machine now only takes down the VM.

## Step 7: our ISO, 0.3

- First: confirm questions 21, 22 and 24.
- The host as one file, running from memory.
- Make your own ISO with your keys.
- Updates of the whole host, with a way back.

**Done when:** USB stick in, machine on, and your agent logs in without anyone touching a keyboard.

## Later, in no fixed order

| Idea | Why not now |
|---|---|
| Move your old system into the VM | Useful for existing devboxes, but many kinds of systems |
| The VM in one big file | For a Linux without a free disk |
| VM script for other systems | After Ubuntu |
| Several disks, each with or without snapshots | One disk is enough to start with |
| Automatic updates | Only once the way back has proven itself |
| Web page | The CLI comes first |
| Save and move the VM to another machine | |
| Secure Boot | Needs our own keys in the BIOS |
| Wi-Fi without a cable | The VM then has no address of its own |

## Before telling others about it

- Choose a licence.
- Have someone else install it, with only the documentation.
