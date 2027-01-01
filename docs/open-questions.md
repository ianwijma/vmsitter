# Open questions

Nothing here is decided. Confirmed answers move to [decisions.md](decisions.md). Questions 1 to 16 and 25 are answered there.

The steps in "Needed before" are in the [roadmap](plan/roadmap.md).

## Open

| # | Question | Needed before |
|---|---|---|
| 23 | What are the CLI commands? This gets its own design round. The list of what it must be able to do is in [daily use](plan/daily-use.md). | Step 1 |
| 24 | Do we want setup through a browser as well? An agent could use it too. | The ISO |

## To be confirmed

| # | Question | Proposal | Why | Needed before |
|---|---|---|---|---|
| 17 | How do the host and the VM talk? | Host to VM: QEMU's standard guest agent, plus SSH over a direct line (vsock). VM to host: a small helper of our own over that same line. | Works without a network and without keys in the VM. Ubuntu 26.04 already has most of it. | Step 1 |
| 18 | Where does the VM live if the current Linux uses the whole disk? | In the MVP you need a free disk, partition or free LVM space. One big file comes later. | One way of storing the VM is much less to build and test. | Step 1 |
| 19 | How does the VM get its network? | Its own address, directly on the network card (macvtap) | Changes nothing in the host's network settings. The VM and its own host cannot reach each other over the network, which is what we want. | Step 1 |
| 20 | How do you get in if the host's own disk is stuck, without our ISO? | The tool keeps a small emergency login in memory | A normal Linux needs its disk to let you log in. This closes that gap on any Linux. | Step 2 |
| 21 | How is the ISO built? | One file with Alpine, QEMU and our tool, running from memory | Updates with a way back come almost for free, and the ISO is the same file. | The ISO |
| 22 | How do you make your own ISO? | Our tool takes the official ISO and adds your settings and keys | Takes seconds and needs no build tools. The signed system inside stays untouched. | The ISO |
| 26 | May an agent inside the VM replace both snapshots? | No, at most one of the two | Otherwise two requests in a row remove every good snapshot. | Step 3 |
| 27 | May the host restart the whole machine if nothing else helps? | Yes on a machine of its own. Off by default on a Linux you also use for other things | There, a restart would also stop your other work. | Step 2 |
