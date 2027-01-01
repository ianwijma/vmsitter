# Install

Back to [the plan](../index.md).

## 1. Three ways in

| Way | For whom | The host is | From |
|---|---|---|---|
| **A. A machine of its own** (our advice) | A devbox for agents | Alpine, installed by you | 0.1 (MVP) |
| **B. Your current Linux** | A PC you already use | Your own Ubuntu-based system or Alpine | 0.1, next to your desktop. 0.2, taken over completely |
| **C. Our ISO** | Several machines, or no Linux knowledge | Made by us | 0.3 |

After A, B or C you end up with the same thing: the same tool, the same VM.

**The MVP is for way A on an empty box.** B and C come later.

**Way A also works inside a VM,** for example a devbox in Proxmox. The devbox is then the thin host, and the work VM runs inside it. Nothing is installed on Proxmox. The devbox needs:

- CPU type `host`, otherwise it cannot run a VM itself.
- A second, empty disk.
- No MAC filter in Proxmox's firewall for its network card. Otherwise the VM inside [gets no network](https://forum.proxmox.com/threads/mac-filtering-causing-issues-inside-virtual-machines-nesting.93822/).

We still have to measure how much speed that costs.

**The promise differs**

| | A and C | B |
|---|---|---|
| The VM cannot take down the host | Yes | Yes |
| Other software cannot take down the host | Yes, there is none | No |
| Still reachable with a stuck disk | A: emergency login. C: fully | Emergency login |

## 2. Before you start

| You need | Why | If not |
|---|---|---|
| A 64-bit Intel or AMD PC | That is all we test | Setup stops |
| Virtualization switched on in the BIOS | Otherwise there is no VM | Setup says what to look for |
| At least 8 GB memory, 16 GB is better | The host keeps 1 to 4 GB | Setup warns, and stops below 3 GB |
| An empty disk, or an empty part of one, at least 64 GB | The VM lives there. It grows while it is used | Setup stops |
| A network cable | Most Wi-Fi refuses a second machine behind one card | Setup stops |
| One or more SSH keys | The only way to log in | Setup stops |
| **A copy of your files elsewhere** | vmsitter makes no backups | |

The minimum sizes are estimates until step 0.

## 3. Way A, step by step

1. **Install Alpine** on 32 GB. Leave the rest of the disk empty.
2. **Install the tool** with one line. It only puts the program in place.
3. **Check.** The tool looks at the machine and says what is missing, and how to fix it.
4. **Settings.** Fill in the settings file, or let your agent do it.
5. **Plan.** The tool shows exactly what it is going to do and which disk it will use. Nothing has changed yet.
6. **Go.** It does the work and ends with two addresses: the host and the VM.

Way B is the same from point 2.

**What "Go" does**

![1: install QEMU and libvirt. 2: prepare the VM disk. 3: fetch Ubuntu and check it. 4: make the VM with your SSH keys. 5: run the VM script. 6: check that the host and the VM both answer.](../diagrams/install.svg)

Every step can run again without harm. If the power fails halfway, you start it again and it continues.

## 4. Settings

One file. `vms setup` asks for what is missing. Everything has a default, except the disk and the keys.

| Setting | Default |
|---|---|
| Name of the host | The name it already has, for example `otter` |
| Name of the VM | The host's name with `-vm`, for example `otter-vm` |
| Disk or free space for the VM | None. You have to choose |
| SSH keys, more than one | None. At least one |
| Size of the VM disk | All of the space you chose |
| Memory for the VM | Everything, minus 1 GB (own machine), 2 GB (own machine with more than 64 GB) or 4 GB (current Linux) |
| CPU cores | All, the host goes first |
| What is in the VM | Ready-made Ubuntu |
| Time of the daily snapshot | 03:00 |
| May the host restart the whole machine? (question 27) | Yes on its own machine, no on a current Linux |

## 5. Setup by an agent

Everything an agent needs is there by design:

- **No questions along the way.** A complete settings file means no questions at all.
- **Clear answers.** If something is missing, the tool says what, why, and what to do next.
- **Look first, then do.** "Check" and "plan" change nothing, so an agent can show you the plan.
- **A skill** explains the whole route to the agent.

## 6. The VM side

The ready-made Ubuntu runs this script by itself at first start. For your own ISO, you run it yourself inside the VM.

| The script sets up | Why |
|---|---|
| QEMU guest agent | The host can ask how things are |
| SSH over the direct line | The host gets in, even if the VM's network is broken |
| Virtual watchdog | Shows that the VM is alive. Ubuntu blocks it by default |
| Messages to the host at start and crash | Evidence |
| Reporting deleted files (TRIM) | Gives space back for snapshots |
| Our helper (from step 4) | Snapshot and stats requests |

- **Ubuntu first.** On another system the script stops and says so. More systems later.
- **Without the script the VM works too**, but the host then sees less. It says which parts are missing.
- **For graphics (0.2)** the ready-made Ubuntu probably needs its full kernel. The small cloud kernel left out the AMD driver in earlier versions.

**Your own ISO:** the VM starts from it and you see its screen through the host. Keys and the VM script are then up to you. They can also be built into your ISO.

## 7. Way B: your current Linux

| | Next to your desktop (0.1) | Taken over completely (0.2) |
|---|---|---|
| Your desktop | Keeps working | Switched off |
| Graphics card | Stays with the host | Goes to the VM |
| Memory and disk | You choose how much | Almost everything |
| Back to how it was | Remove the tool | Start menu entry "without vmsitter" |

Extra checks here:

- **Disk encryption:** the machine waits for your password at every start. It then cannot come back by itself. The tool warns about this.
- **Sleep mode** stops the VM. The tool asks to switch it off.
- **Other VMs:** we only touch our own VM, never yours.
- **Your system updates** stay yours. We never change them.

## 8. Way C: our ISO (0.3)

You make your own ISO on your own computer (question 22):

![vmsitter combines the official ISO with your settings and SSH keys. You put your ISO on a USB stick, the machine installs itself, and your agent logs in.](../diagrams/own-iso.svg)

**When does it install without asking?** Only if all of this is true:

- There is exactly one internal disk, or your settings name the disk.
- The disk is empty, or your settings say it may be wiped.
- vmsitter is not on it yet.

Otherwise it waits. Because your keys are already in it, **your agent can log in to the installer and answer there**. A page in the browser could be added on top later (question 24).

**Good to know**

- **USB stick still in?** The installer sees that it is already done and starts from the disk. Otherwise it would wipe the machine again at every restart.
- **Is vmsitter already on it?** Then it offers to repair the host and keep the VM.
- **Finding the machine:** it shows its address on the screen and announces its name on the network.
- **Secrets:** anyone with your ISO can read what is in it. SSH keys of the public kind are fine, passwords are not.
- **Secure Boot** must be off in the first version.

## 9. Removing it (Z)

1. The tool shows what it will remove.
2. You choose: keep the VM disk, save it as a file, or wipe it.
3. Everything it changed on the host goes back.

On a machine of its own, you can also just install something else over it.

## 10. What can go wrong

| Situation | What happens |
|---|---|
| Wrong disk chosen | The plan shows name, size and contents. A disk in use is refused |
| Power fails during setup | Run it again, it continues |
| No internet | Setup stops before the disk is touched. You can supply the Ubuntu image yourself |
| Download is damaged | The checksum does not match, so it is fetched again |
| No address from the router | Setup says so. The host can still reach the VM over the direct line |
| VM does not start the first time | You get the evidence, and can try again without starting over |
| VM has no internet, host does | Often a switch or cloud provider that allows one machine per port. Setup names this as the likely cause |
| vmsitter is already installed | Setup changes nothing and shows the status |
| Lost all SSH keys | Screen and keyboard on the host. On the ISO: the rescue entry in the start menu |
| Rented server in a data centre | Not supported in 0.1. Those networks often refuse the VM's own address |
