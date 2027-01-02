# Build and release

Back to [the plan](../index.md). This is our own side: what happens before anyone installs anything.

## 1. What is in the repository

| Folder | Holds | From |
|---|---|---|
| `docs` | This plan, decisions, questions | Now |
| `build-plan`, in `docs` | Who builds what, in which order | Now |
| `src` | The tool, in Rust: host, CLI and helper | Step 1 |
| `guest` | The script for the VM | Step 1 |
| `tests` | Tests that start a real host with a VM in it | Step 1 |
| `skill` | The explanation for agents | Step 1 |
| `image` | The recipe for our ISO | Step 6 |

The repository is public. No names of private machines, addresses or keys in it.

**No licence yet** (decided). Until there is one, others may look but have no clear right to use or change it. Choose one before you invite people.

## 2. From change to release

![For every change: change the code, quick checks, real test, merge. For every release: pick a version number, build and sign, test the files we ship, and you press publish.](../diagrams/build.svg)

- **Nothing goes out by itself.** Somebody starts the release form on GitHub: version bump, release type, dry run. You let the leader agent do that (D66), and it tells you right after. In the picture, "you press publish" is now that form.
- **Test versions** such as `0.2.0-rc.0` are marked as prerelease. `install.sh` and `vms update` never take those.
- **We test the files we ship**, not a second build of them.

## 3. The real test

**From after the MVP.** Until then CI only checks format, lint and build, another agent reviews each change, and everything is tried once by hand. See the [build plan](../build-plan/index.md).

A test machine in a VM, with its own VM inside.

| Test | Every change | Before a release |
|---|---|---|
| Setup on Alpine and Ubuntu | Yes | Yes |
| VM killed, frozen, shut down: does it come back? | Yes | Yes |
| Memory, CPU, disk and network full: does SSH answer within 2 seconds? | 5 minutes | 30 minutes |
| Snapshot, restore, full reset | Yes | Yes |
| Update from the previous version, and a broken update that goes back | | Yes |
| Power off at a random moment during setup or update | | Yes |
| From the USB stick to a working host | | Yes, from 0.2 |
| On a real mini PC: graphics, hardware watchdog | | Yes, from 0.3 |

GitHub's free machines for public repositories can run VMs, but GitHub does not officially support it. If that stops, we run these tests on a machine of our own. **Never for changes from strangers**, because their code would then run on that machine.

## 4. What is in a release

| File | From |
|---|---|
| The tool, for Intel and AMD | 0.1 |
| Install script | 0.1 |
| List of checksums, with our signature | 0.1 |
| Short description: what is new, and does anything need attention? | 0.1 |
| The [ISO](iso.md) | 0.2 |

GitHub allows files up to 2 GB, without a limit on downloads. Our ISO is about 400 MB (estimate), because Ubuntu is not in it.

**Version numbers:** 0.1, 0.2 and so on. Fixes get 0.1.1. From 1.0 we promise not to break existing settings and commands.

## 5. Signing

- Every release gets a signature. The public key is in the tool itself.
- **Two keys from the start:** one in use, one in reserve, kept offline. If the first one leaks, we switch with one release and nobody has to install again.
- The key in use can only be reached by the release step, and only after you approve it.
- The first install has no tool yet that can check. That one relies on GitHub and the checksum.

## 6. ISO (from 0.2)

One recipe puts Alpine's own packages, QEMU and our tool into one ISO. It installs a normal Alpine from those packages. What it does on the machine: [The ISO](iso.md).

- **That is not our own distro.** We choose packages and do not change them.
- **Ubuntu is not in it.** The machine downloads the official one from Ubuntu. We may not publish a changed Ubuntu under its name.
- **Every week a new build** with the newest Alpine packages, the same tests, and a check for known security holes. Did nothing change? Then it stops there. Otherwise it is an extra file on the newest release, after your approval.
- **Keep everything we built.** Alpine removes old packages, so an old release cannot always be built again.
- **Alpine versions** are supported for about two years. Moving to the next one is a normal release.

## 7. What can go wrong

| Situation | What we do |
|---|---|
| A published version is bad | Withdraw it: the tool no longer offers it. Fix it with a *higher* number, never replace the file |
| Signing key leaked | Release with the reserve key, block the old one |
| GitHub is down | Nothing breaks. Installed machines just do not see updates |
| Ubuntu image changes or disappears | We name one exact version with its checksum per release |
| Alpine has a broken package | The tests catch it. We keep the previous version |
| A test sometimes fails | Fix it or remove it. Never "just run it again" |
| Somebody sneaks in bad code | Every change is reviewed, and building blocks are pinned to exact versions |
