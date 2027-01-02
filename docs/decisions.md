# Decisions

Confirmed by the owner. Append only: a changed decision gets a new row that names the old one.

Questions that are still open: [open-questions.md](open-questions.md).

## Before the plan (2027-01-01)

| # | Decision | Written into |
|---|---|---|
| D1 | One machine runs one thin host and one big VM. No small VMs per agent. | [index](index.md) |
| D2 | If the agent breaks something, only the VM goes down. The host stays reachable and brings the VM back. | [index](index.md) |
| D3 | The VM gets as much of the machine as possible and behaves like a full machine. | [architecture](plan/architecture.md) |
| D4 | vmsitter is a tool for any Linux. We also provide our own ISO. We do not maintain a Linux distro. | [install](plan/install.md) |
| D5 | An agent does anything inside its own VM. It cannot log in to any host or control another VM. | [architecture](plan/architecture.md) |
| D6 | From inside the VM an agent may only ask for a snapshot and for its own stats. | [daily use](plan/daily-use.md) |
| D7 | A VM that shuts itself down is started again. | [daily use](plan/daily-use.md) |
| D8 | Graphics cards go to the VM, both full-size and built-in. For the timing, see D23. | [roadmap](plan/roadmap.md) |
| D9 | One VM disk. Snapshots only use space the VM does not use. The VM always wins, the oldest snapshot goes first. | [architecture](plan/architecture.md) |
| D10 | Daily snapshots, at most two days back. | [daily use](plan/daily-use.md) |
| D11 | A full reset wipes the whole VM and sets it up again. Only from the host. | [daily use](plan/daily-use.md) |
| D12 | Backups are not part of vmsitter. | [daily use](plan/daily-use.md) |
| D13 | Stats: CPU, memory, network, disk, and CPU, disk and memory stall, with history. If the disk is stuck, history is skipped and the tool keeps running. | [daily use](plan/daily-use.md) |
| D14 | One CLI for people and agents, over SSH. Short, readable plain text. CSV for scripts. | [daily use](plan/daily-use.md) |
| D15 | The CLI commands so far are only examples. They are designed with the owner before they are built. | [daily use](plan/daily-use.md) |

## Planning round 1 (2027-01-01)

| # | Decision | Written into |
|---|---|---|
| D16 | The tool is written in Rust. | [architecture](plan/architecture.md) |
| D17 | The VM runs through libvirt first, for the fastest MVP. We move to QEMU directly only if libvirt turns out to be a blocker. | [architecture](plan/architecture.md) |
| D18 | For the MVP people install Linux (Alpine) themselves and then our tool. Our ISO comes after the MVP. | [install](plan/install.md), [roadmap](plan/roadmap.md) |
| D19 | No licence for now. | [build and release](plan/build-and-release.md) |
| D20 | For the ISO, you make your own on your own machine with a tool we provide. It has your SSH keys (more than one) in it, so an agent can log in right after the install. Setup can be done by an agent. | [install](plan/install.md) |
| D21 | After install the VM has a ready-made Ubuntu that can talk with the host. Your own ISO is possible. An install script sets up the VM side: Ubuntu first, other systems later. | [install](plan/install.md) |
| D22 | The tool can be installed on a Linux that is already in use. Our advice is a machine of its own. | [install](plan/install.md) |
| D23 | Graphics card passthrough is not in the MVP. It comes right after. | [roadmap](plan/roadmap.md) |
| D24 | Disk: 32 GB for the host, the rest for the VM and its snapshots, minus 5% spare. | [architecture](plan/architecture.md) |
| D25 | You or an agent starts an update. Automatic updates come later. | [updates](plan/updates.md) |
| D26 | Once the ISO exists: a new one for every release, and a weekly check for security fixes. | [build and release](plan/build-and-release.md) |
| D27 | Host and VM must be able to talk to each other, with a small helper in the VM. How exactly still has to be explored (question 17). | [architecture](plan/architecture.md) |
| D28 | A VM that cannot be reached for 10 minutes counts as dead and is reset. First the host saves as much evidence as possible. | [daily use](plan/daily-use.md) |
| D29 | Two snapshots in total. Your own count too. | [daily use](plan/daily-use.md) |
| D30 | The keys that can log in to the host can also log in to the VM. | [daily use](plan/daily-use.md) |
| D31 | Test in a test VM first, then on a mini PC. | [roadmap](plan/roadmap.md) |

## After round 1 (2027-01-01)

| # | Decision | Written into |
|---|---|---|
| D32 | The project is called vmsitter, in lowercase. It was called Agent OS before. Only the name changed in the rows above. | All plans and the README |
| D33 | On a machine of its own, the host keeps 1 GB of memory, or 2 GB if the machine has more than 64 GB. The VM gets the rest. | [architecture](plan/architecture.md), [install](plan/install.md) |

## Build plan round (2027-01-01)

| # | Decision | Written into |
|---|---|---|
| D34 | Happy path first, as fast as possible. Tests only where a mistake destroys data. Step 0 no longer comes before all code, it runs next to it. | [build plan](build-plan/index.md), [roadmap](plan/roadmap.md) |
| D35 | A leader agent runs the build and starts the threads. Each thread merges itself once CI is green and the review finds nothing major. GPT Sol reviews, or Sonnet if Sol is not available. | [build plan](build-plan/index.md) |
| D36 | Short commands without groups. Without anything behind it, the command shows the help. This is the design round from D15 and question 23. | [daily use](plan/daily-use.md), [build plan](build-plan/index.md) |
| D37 | You type `vms`, on the host and inside the VM. The project stays vmsitter. `vms` knows where it is from a label that the host puts in the VM's virtual hardware. | [architecture](plan/architecture.md) |
| D38 | `vms disable` makes vmsitter leave the VM alone, until `vms enable`. It does not switch itself on again. | [daily use](plan/daily-use.md) |
| D39 | `vms wipe` changes nothing and gives a code. Only `vms wipe --confirm <code>` wipes. | [daily use](plan/daily-use.md) |
| D40 | Host and VM talk over the direct line (vsock), plus QEMU's guest agent. Answers question 17 and completes D27. | [architecture](plan/architecture.md) |
| D41 | The MVP is for an empty box. The VM's disk grows while it is used, up to everything except the 32 GB and the spare from D24. Answers question 18. | [install](plan/install.md) |
| D42 | The host and the VM each have their own address on the network (macvtap). They do not have to reach each other. The host counts the VM's network traffic. Answers question 19. | [architecture](plan/architecture.md) |
| D43 | An agent inside the VM may replace both snapshots. Answers question 26. | [daily use](plan/daily-use.md) |
| D44 | You choose the names during setup. By default the host keeps its name and the VM gets the same name with `-vm`: `otter` and `otter-vm`. | [install](plan/install.md) |
| D45 | vmsitter also runs on a host that is a VM itself, such as a devbox in Proxmox. Nothing is installed on Proxmox. | [install](plan/install.md) |
| D46 | The MVP is done when it runs on a real box. Adds to D31. | [build plan](build-plan/index.md), [roadmap](plan/roadmap.md) |

## ISO round (2027-01-02)

| # | Decision | Written into |
|---|---|---|
| D47 | The ISO comes before graphics cards: ISO in 0.2, graphics in 0.3. Changes the order from D23. | [roadmap](plan/roadmap.md) |
| D48 | One ISO for everyone. On the stick is a folder `ssh-keys` where you drop your keys. Replaces D20 and answers question 22. | [ISO](plan/iso.md) |
| D49 | The ISO installs a normal Alpine on the disk, the same host as in the MVP. Running from memory is looked at later, in [issue 5](https://github.com/ianwijma/vmsitter/issues/5). Answers question 21. | [ISO](plan/iso.md), [updates](plan/updates.md) |
| D50 | The order is: host, vmsitter, Ubuntu. After you press "Erase and install" it asks nothing more. A settings file on the stick can press it for you. | [ISO](plan/iso.md) |
| D51 | The installer asks step by step, in the console, with a check of everything at the end. | [ISO](plan/iso.md) |
| D52 | The host keeps 24, 32 or 64 GB of the disk. You choose in the installer, 32 GB is filled in. The VM gets the rest. Extends D24. | [ISO](plan/iso.md), [architecture](plan/architecture.md) |
| D53 | The VM has the full Ubuntu Desktop, with or without our ISO. Ubuntu Server is only used until that works. Completes D21. | [ISO](plan/iso.md), [install](plan/install.md) |
| D54 | Ubuntu's own desktop and login manager, not the light one of T3OS. The VM starts straight to the desktop, never locks, and `sudo` needs no password. | [ISO](plan/iso.md) |
| D55 | The official Ubuntu Desktop is downloaded during the install. It is not on our ISO, so the ISO fits on GitHub Releases. | [ISO](plan/iso.md), [build and release](plan/build-and-release.md) |
| D56 | The login name in the VM is `agent`. On the host it is `root`. | [ISO](plan/iso.md) |
| D57 | You tick the tools for the VM in the installer. On: T3 Code, Claude Code, Codex, Git and GitHub CLI, small tools, Google Chrome, Tailscale. Off: Chromium, Docker, VS Code, OpenCode, C compiler and make. Languages are installed when needed. | [ISO](plan/iso.md) |
| D58 | From T3OS we take the note for agents and the higher limits. | [ISO](plan/iso.md) |
| D59 | A monitor on the host shows the normal login screen of the console, with addresses, stats and state above it. | [ISO](plan/iso.md) |
| D60 | Login with the keyboard on the host only works if you choose a password in the installer. SSH takes keys only. | [ISO](plan/iso.md) |
| D61 | Once graphics cards work, the installer asks what the monitor shows if there is only one card. Completes D8. | [ISO](plan/iso.md), [roadmap](plan/roadmap.md) |
| D62 | The ISO is built for every release and every week. Confirms D26. | [ISO](plan/iso.md), [build and release](plan/build-and-release.md) |
| D63 | Seeing the VM's desktop from your own computer comes later. | [ISO](plan/iso.md) |
| D64 | Setup through a browser comes later, in [issue 8](https://github.com/ianwijma/vmsitter/issues/8). Answers question 24. | [ISO](plan/iso.md) |
| D65 | A weekly ISO only goes online after the owner approves it. Answers question 28. | [ISO](plan/iso.md), [build and release](plan/build-and-release.md) |
| D66 | A release is made with the form of the owner's other projects: version bump, release type, dry run. A prerelease is always called `rc`. The leader agent starts it, for test versions and real releases. | [build and release](plan/build-and-release.md) |
