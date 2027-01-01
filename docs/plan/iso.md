# The ISO (0.2)

Back to [the plan](../index.md). Who builds it: [threads 20 to 28](../build-plan-iso/index.md).

**USB stick in, six short steps, and the machine does the rest.** You end with a host, and a VM with the full Ubuntu Desktop.

![1: put the ISO on a stick and your keys in the folder. 2: start the machine and answer the steps. 3: it installs Alpine and vmsitter and restarts. 4: the host downloads Ubuntu and installs it. 5: the screen shows both addresses.](../diagrams/iso.svg)

| Part | How long | Needs internet |
|---|---|---|
| Your six steps | 1 minute | No |
| Host: Alpine and vmsitter | About 3 minutes (estimate) | Only to check that it is there |
| Download Ubuntu Desktop, 6 GB | 9 minutes at 100 Mbit, 1 minute at 1 Gbit | Yes |
| Install Ubuntu | 10 to 15 minutes (measured) | No |
| Your tools | A few minutes (estimate) | Yes |

You can log in to the host as soon as the second part is done.

## 1. The stick

- **One ISO for everyone**, about 400 MB (estimate). It fits on GitHub Releases, where a file can be 2 GB.
- **Put it on a stick** with balenaEtcher, Raspberry Pi Imager, `dd`, or Rufus in "DD" mode.
- **After that the stick shows up as a drive called `VMSITTER`:**

| On the drive | What you do with it |
|---|---|
| `ssh-keys/` | Drop in your public keys: `.pub` files or an `authorized_keys` file. More than one is fine |
| `settings.toml` | Optional. Answers every question in advance, for an install without a keyboard |
| `README.txt` | Says the same as this page, in five lines |

- **A private key in the folder?** The installer refuses it and says so.
- **No passwords or other secrets on the stick.** The settings file has no place for them.
- The installer also looks for an `ssh-keys` folder on other USB drives. So tools like Ventoy, which keep the ISO as a file, work too.

## 2. The steps

Plain text in the console, one question at a time, each with an answer filled in.

![The space step with 24, 32 or 64 GB for the host, the tools step with a list of twelve tools, and the last step with a summary and the button "Erase and install".](../diagrams/iso-installer.svg)

| Step | Filled in | Shown |
|---|---|---|
| Name | `vmsitter`. The VM gets the same name with `-vm` | Always |
| Network | Automatic. Or two fixed addresses: one for the host, one for the VM | Always |
| Disk | The only disk | Only with more than one |
| Space | 32 GB for the host. Or 24 or 64 GB. The VM gets the rest | Always |
| SSH keys | The ones from the stick | Only if there are none. Then you type your GitHub name |
| Password | Empty: no login with the keyboard | Always |
| Tools | See section 4 | Always |
| Check | Everything once more, and **what will be erased** | Always |

**The space step**, on a disk of 1 TB. The numbers change with your disk:

| The host keeps | The VM gets | For |
|---|---|---|
| 24 GB | 926 GB | A small disk |
| **32 GB** | **918 GB** | Most machines |
| 64 GB | 886 GB | Room for extra images and logs on the host |

- 5% of the disk stays free as a spare, as decided earlier. That is already taken off.
- The host needs about 10 GB (estimate): Alpine, the Ubuntu ISO of 6.5 GB, stats and evidence.
- You cannot change it later without installing again.

**Nothing is written to a disk before you choose "Erase and install".** Before that, the installer checks virtualization, memory, disk size, the network cable and the internet.

**Without a keyboard:** the installer only starts by itself if `settings.toml` has `unattended = true`, and names the disk. If that disk is not empty, `erase = true` must be there too.

**Not asked, only in the settings file:** time zone (found through the internet), keyboard layout (US), and memory for the VM.

**Later, with graphics cards (0.3):** one more step if the machine has only one card. Does the monitor show the host or the VM?

## 3. What it does

**From the stick**

1. Splits the disk: a small start part, the space you chose for the host, the rest for the VM.
2. Installs a normal Alpine with the packages on the stick. They are the versions we tested.
3. Puts in vmsitter, your settings and your keys. SSH takes keys only.
4. Restarts.

**From the disk, at the first start**

5. Runs `vms setup --yes`, the same command as without the ISO.
6. Downloads the official Ubuntu Desktop ISO and checks it.
7. Ubuntu's own installer runs inside the VM, without questions.
8. Installs your tools in the VM.

The screen of the host shows which step it is at. If the power fails, it goes on where it was.

**Is the stick still in?** The start menu of the stick looks for a host on the disk. If there is one, it starts that after 10 seconds. Installing again is a choice in that menu.

## 4. The VM

**The full Ubuntu Desktop, unchanged.** Its own desktop, its own login manager, its own updates. We only change settings.

| Setting | Why |
|---|---|
| Login name `agent`, the same on every machine | Scripts and agents never have to guess |
| Straight to the desktop | A login screen stops an agent |
| `sudo` without a password, also in windows | The VM belongs to the agent |
| Never locks, never sleeps, no welcome window | Nobody is there to click |
| The password store is open | Otherwise Chrome asks for a password |
| Browser sandboxes work, more files can be watched | Ubuntu blocks or limits these. An idea from T3OS |
| A note for agents | Claude Code and Codex read by themselves: this is your own VM, install what is missing, `vms snapshot` makes a snapshot. Also from T3OS |

**Tools you can tick**

| On | Off |
|---|---|
| T3 Code | Chromium |
| Claude Code | Docker |
| Codex | VS Code |
| Git and GitHub CLI | OpenCode |
| Small tools: ripgrep, fd, jq, fzf, tmux, btop | C compiler and make |
| Google Chrome | |
| Tailscale, you log in afterwards | |

- They come from their makers at the first start, so they are new, and we do not pass on other people's programs.
- **One tool fails?** The rest goes on. `vms status` says which one.
- Node, Python, Rust and Go are not in the list. The note tells agents to install what they need.

**Desktop everywhere.** Also without our ISO, `vms setup` makes this VM. The MVP still uses Ubuntu Server.

**A wipe** uses the Ubuntu ISO that is kept on the host (6.5 GB). It takes 10 to 15 minutes and needs no download. The tools do need internet.

## 5. The screen of the host

The normal login screen of the console, with everything you need above it.

![The login screen: names, addresses and SSH commands of the host and the VM, the state, bars for CPU, memory and disk, the snapshots, and below that "otter login".](../diagrams/iso-login.svg)

- New numbers every minute. Not while you are typing.
- **No password chosen?** Then it says "Login with the keyboard is off. Use SSH."
- During the install it shows the step, for example "Downloading Ubuntu, 42%".
- Something wrong? The notes line says what, the same as `vms status`.

## 6. Releases

| When | What happens |
|---|---|
| Every release | The ISO is built, installed on a test machine, and added to the draft release. You publish |
| Every week | A new ISO with the newest Alpine packages, the same test, and a check for known security holes. Nothing new? Then it stops there. Otherwise it waits for your approval |

- **A weekly ISO is an extra file on the newest release**, with the date in its name. It is not a release of its own: `vms update` and `install.sh` follow "the newest release" and would then find no program.
- **The weekly ISO helps new machines only.** Existing hosts get fixes with Alpine's own updates.

## 7. What we tested, and what not

By hand on 2027-01-02, in a test VM with 6 GB of memory and 4 cores, without internet.

| Tested | Result |
|---|---|
| The official Ubuntu Desktop 26.04.1 installs without a click | Yes, twice: in 10 and in 15 minutes, on a machine that was busy with other work |
| From start to desktop | About 23 seconds |
| No login, `sudo` without a password, password store open | Yes |
| SSH and the guest agent, which are not on Ubuntu's ISO | Work, if we supply six small packages (2 MB) |
| A folder on the stick that you can write to | Works on Linux |
| Alpine packages for the host | 244 MB, without the firmware for network and graphics cards |

**Not tested yet:** the drive on Windows and Mac, starting on real hardware, old and new BIOS, the direct line between the host and Ubuntu Desktop, and the whole chain in one go.

## 8. What can go wrong

| Situation | What happens |
|---|---|
| No internet | The installer says so before anything is erased |
| No SSH keys | It asks for your GitHub name. Without keys it does not install |
| Download of Ubuntu stops | The host works already and tries again. The screen shows it |
| Ubuntu brings out a new version and removes the old file | We look up the newest 26.04 in Ubuntu's own list, never a fixed name |
| Virtualization is off in the BIOS | The installer stops and says what to look for |
| Secure Boot is on | The stick does not start. It must be off for now |
| Wi-Fi only | Not supported. A cable is needed |
| Lost all keys, and no password | Start from the stick and choose the rescue entry |

## 9. Why not

| Idea | Why not |
|---|---|
| Ubuntu on our ISO | 6 GB is too large for GitHub, and it is old after a few weeks. Downloading it is simpler |
| Our own ready-made Ubuntu | Canonical does not allow publishing a changed Ubuntu under its name |
| The screens of T3OS | It replaces Ubuntu's desktop with a light one, a separate screen per agent. We want the normal desktop |
| A host that runs from memory | More work and a second kind of host. [Issue 5](https://github.com/ianwijma/vmsitter/issues/5) looks at it later |
| Setup in a browser | [Issue 8](https://github.com/ianwijma/vmsitter/issues/8), later |
| Seeing the desktop from your own computer | Not now. `vms screen` gives a picture |
| Repairing a host and keeping its VM | Useful, but after the first version |

## Sources

- [Canonical's rules for passing on Ubuntu](https://canonical.com/legal/intellectual-property-policy): unchanged is fine, changed needs permission
- [GitHub's limits for releases](https://docs.github.com/en/repositories/releasing-projects-on-github/about-releases): under 2 GB per file, no limit on downloads
- [Ubuntu's automatic install](https://canonical-subiquity.readthedocs-hosted.com/en/latest/reference/autoinstall-reference.html), also for the Desktop
- [xorriso](https://www.gnu.org/software/xorriso/man_1_xorriso.html): `-append_partition` makes the writable drive
- [T3OS](https://github.com/pingdotgg/t3os): the note for agents and the limits
