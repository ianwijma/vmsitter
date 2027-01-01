# Open questions

Nothing here is decided. Confirmed answers move to [decisions.md](decisions.md). All questions except 20 and 27 are answered there.

None of these block the MVP or the ISO. The threads in "Needed before" are in the [build plan](build-plan/index.md).

## Open

None.

## To be confirmed

| # | Question | Proposal | Why | Needed before |
|---|---|---|---|---|
| 20 | How do you get in if the host's own disk is stuck? | The tool keeps a small emergency login in memory | A normal Linux needs its disk to let you log in. This closes that gap on any Linux, also after our ISO. | Thread 15 |
| 27 | May the host restart the whole machine if nothing else helps? | Yes on a machine of its own. Off by default on a Linux you also use for other things | There, a restart would also stop your other work. | Thread 15 |