# Open questions

Nothing here is decided. Confirmed answers move to [decisions.md](decisions.md). Questions 1 to 19, 23, 25 and 26 are answered there.

None of these block the MVP. The threads in "Needed before" are in the [build plan](build-plan/index.md).

## Open

| # | Question | Needed before |
|---|---|---|
| 24 | Do we want setup through a browser as well? An agent could use it too. | The ISO (thread 19) |

## To be confirmed

| # | Question | Proposal | Why | Needed before |
|---|---|---|---|---|
| 20 | How do you get in if the host's own disk is stuck, without our ISO? | The tool keeps a small emergency login in memory | A normal Linux needs its disk to let you log in. This closes that gap on any Linux. | Thread 15 |
| 21 | How is the ISO built? | One file with Alpine, QEMU and our tool, running from memory | Updates with a way back come almost for free, and the ISO is the same file. | Thread 19 |
| 22 | How do you make your own ISO? | Our tool takes the official ISO and adds your settings and keys | Takes seconds and needs no build tools. The signed system inside stays untouched. | Thread 19 |
| 27 | May the host restart the whole machine if nothing else helps? | Yes on a machine of its own. Off by default on a Linux you also use for other things | There, a restart would also stop your other work. | Thread 15 |
