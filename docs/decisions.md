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
