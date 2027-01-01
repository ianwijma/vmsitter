# Updates

Back to [the plan](../index.md).

## 1. Five things that need updates

| What | Who does it | Does the VM stop? | From |
|---|---|---|---|
| **The vmsitter tool** | You or an agent, one command | No | 0.1 |
| **The helper in the VM** | Together with the tool | No | 0.1 |
| **The host's Linux**, also after our ISO | You, as on any Linux | Only if the machine restarts | 0.1 |
| **A host that runs from memory** | One command, automatic later | Yes, a few minutes | Perhaps, see section 3 |
| **Ubuntu in the VM** | The VM itself | Only if it restarts | Always |

In the MVP, **you keep the host's Linux up to date**. QEMU and the kernel get security fixes too, so do not leave it for months. The status shows how long ago it was.

## 2. Updating the tool (0.1)

![Fetch the new version, check the signature, put it next to the old one, switch over while the VM keeps running. Healthy within 60 seconds? Then done. If not, back to the old one, with the reason.](../diagrams/update-tool.svg)

- **Healthy means:** the tool runs, sees the VM, and answers over the CLI.
- **Two guards:** the old version watches the new one. If that guard is gone too, for example after a power failure, the start script goes back after three failed starts.
- **While the tool restarts** nobody watches the VM for a few seconds. That is fine.

## 3. Perhaps later: a host that runs from memory

**Not decided.** Our ISO installs a normal Alpine, which you update as in section 1. [Issue 5](https://github.com/ianwijma/vmsitter/issues/5) looks at whether the idea below is worth it.

The whole host is then one file. The new file goes next to the old one:

| Disk part | Size | Holds |
|---|---|---|
| Boot | 4 GB | Current system, previous system, room for a new one |
| Settings | 2 GB | Settings, keys, stats, evidence |
| Images | 26 GB | Ubuntu or your own ISO |

![Fetch and check the new file, put it next to the old one, shut the VM down neatly, restart with the new one as a trial. Healthy within 10 minutes? Then it stays. If not, or if it hangs, the old one comes back by itself.](../diagrams/update-iso.svg)

- **Going back by itself** is a standard trick of the start menu (systemd-boot): each new file gets a few tries, and only our tool can mark it as good.
- **Healthy means:** network, SSH and disk work, and the VM starts.
- **Was the VM already broken before the update?** Then it does not count, otherwise every update would be rejected.
- **Settings are only converted after the trial.** So the old system can always still read them.
- **Size (estimate):** 200 to 300 MB per file. Alpine's kernel with all drivers is the largest part, at about 150 MB.

## 4. Automatic later

Only when the way back has proven itself on real machines. Then:

- Fetching and checking happens by itself. Installing happens in a time window you choose.
- **Agents often work at night**, so a quiet night is no safe assumption. The window is off until you set it.
- With several machines: one first, the rest a day later if that one is fine.

## 5. Agreements between versions

| Rule | Why |
|---|---|
| A new version can read the settings of every older version | You can skip versions |
| The previous version can still read the settings | Going back always works |
| Host and helper understand each other with one version difference | The VM can be older after restoring a snapshot |
| The VM keeps its virtual hardware until a full reset | Otherwise network names and licences inside the VM can change |

## 6. What can go wrong

| Situation | What happens |
|---|---|
| Download stops halfway | Start again. The running version is untouched |
| Power fails while writing | The running file is never overwritten, so it starts normally |
| Not enough room | It says so beforehand. The previous version is only removed once the current one is good |
| Clock is wrong | Fetching may fail. The signature check does not depend on the time |
| New version works, but has a mistake | Go back by hand with one command |
| The host does not start any more | Start from the USB stick and choose the rescue entry |
| Somebody offers an old version with a known leak | Older versions are refused, unless you ask for one |
| QEMU is updated while the VM runs | The VM keeps using the old one until its next restart. The status says so |
| Update while the VM is being reset or restored | Waits, or refuses with the reason |
| libvirt's new version behaves differently | Part of our tests on each supported Linux |
| Our signing key leaks | See [build and release](build-and-release.md) |
