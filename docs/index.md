# vmsitter: the plan

**An agent may break its own VM, but never lock you out of the machine.**

Status: planning. Nothing is built or tested yet.

## How it works

![Your agents work in a big VM. A thin host on the same machine restarts the VM if it breaks. You can always log in to the host.](diagrams/how-it-works.svg)

You, or an agent you trust, can log in to both. If the VM is broken, the host still lets you in.

How it works inside, and why Rust: [Architecture](plan/architecture.md).

## From A to Z

| | Phase | What happens | Plan |
|---|---|---|---|
| A | We build | Write the tool, test it in a VM | [Build and release](plan/build-and-release.md) |
| B | We release | One signed program per version, later also an ISO | [Build and release](plan/build-and-release.md) |
| C | You prepare | Check the machine, save your files, collect SSH keys | [Install](plan/install.md) |
| D | You install | One settings file, one command. An agent can do it | [Install](plan/install.md) |
| E | First start | The host makes an Ubuntu VM that is ready to use | [Install](plan/install.md) |
| F | Daily use | Agents work in the VM, you look at stats and snapshots | [Daily use](plan/daily-use.md) |
| G | It goes wrong | The host saves evidence and restarts the VM | [Daily use](plan/daily-use.md) |
| H | You update | One command, with a way back | [Updates](plan/updates.md) |
| Z | You stop | Remove it, and keep or wipe the VM | [Install](plan/install.md) |

## Order of work

**Who builds what, and in which order:** [Build plan](build-plan/index.md) for the MVP, and [Build plan: ISO](build-plan-iso/index.md) for what comes after.

| Step | Result | Release |
|---|---|---|
| 0 | Proof by hand: a full VM does not lock up the host | |
| 1 | One command gives you an Ubuntu VM | |
| 2 | The VM comes back by itself, with evidence | |
| 3 | Stats, snapshots and full reset | |
| 4 | The VM can ask its host for things | |
| 5 | Releases and updates | **0.1, the MVP** |
| 6 | [Our ISO](plan/iso.md): a stick that installs everything, with Ubuntu Desktop in the VM | 0.2 |
| 7 | Graphics cards, and taking over an existing machine | 0.3 |

Details and tests per step: [Roadmap](plan/roadmap.md).

## Three rules for every choice

1. **The host never waits.** Not for the disk, not for libvirt, not for the VM. Everything has a time limit.
2. **One way to do things.** One VM, one disk, one way to store it, one program.
3. **Always a way back.** Setup, updates and restores can be undone or started again.

## What is certain and what is not

- **Decided** by the owner: [Decisions](decisions.md)
- **Still a proposal:** [Open questions](open-questions.md). In the plans these carry their number, like (question 20).
- Sizes and times are estimates until step 0 has measured them. Only the host's memory has had a first test.
