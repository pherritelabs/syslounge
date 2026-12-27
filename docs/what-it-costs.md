# What SysLounge costs

Watching takes some work too. These are the limits for `syslounge watch`, which takes one reading a second:

- Under 2% of one processor thread in normal use, and under 5% while the PC is busy. For our test, busy starts when more than an eighth of all threads are at work.
- Under 60 MB of memory, always.

We measured this on one PC, with 28 threads and two graphics cards, for 85 seconds each time. To keep it busy, we ran up to 24 endless loops at the lowest priority (nice 19):

| Threads at work in total | Share of one thread | Memory |
|---|---|---|
| 1.6 to 1.7 (three runs) | 1.68 to 1.75% | 27 MB |
| 2.6 | 1.78% | 27 MB |
| 3.6 | 1.62% | 27 MB |
| 5.5 | 2.09% | 27 MB |
| 5.8 | 1.94% | 27 MB |
| 7.0 | 2.43% | 27 MB |
| 9.0 | 2.88% | 27 MB |
| 16.1 | 3.10% | 27 MB |
| 22.1 | 3.35% | 27 MB |
| 25.7 | 3.77% | 27 MB |

**Other runs with 24 loops cost more than the table shows:** 3.91%, 4.15% and 4.44%. So with about 26 threads at work, it was between 3.77 and 4.44%.

**The upper limit is not always met.** We measured a later version for 80 seconds each time. While another program kept 77 to 79% of the PC busy, it took 3.24%, 4.44% and 5.20%. With 8% of the PC busy, it took 1.71 to 1.85%.

In 13 shorter runs of 20 seconds, with little else at work, it was between 1.60 and 2.00%. So the lower limit is met, but only just. If Linux keeps the program on one of the processor's slower, efficient threads, it goes over: 2.43% in one run where we forced that. Left alone on a quiet PC, it was there 0 to 1% of the time.

**The version after that costs less.** It leaves out the kernel's own threads and looks at connections every four seconds. We ran it beside the one before, at the same time: 1.31% instead of 1.67% with 7% of the PC busy (50 seconds), and 2.30% instead of 3.25% with 87% busy (30 seconds). Reading the logs of Codex, OpenCode and Hermes too made no measurable difference in processor time, but it takes 31 MB of memory instead of 27.

The program does the same work in every row. It takes longer on a busy PC, probably because the fast parts of the processor are taken or shared. Other PCs will give other figures. To measure yours, run:

```sh
cargo test --release --test limits -- --nocapture
```

## The open page

**The room in your browser costs much more than the program does.** The figures above are for the program alone. We measured the page in Firefox on the same PC, with a window of 2519 by 1251 pixels on a 60 Hz screen and an RTX 4060, for 7 seconds each time:

| The room | Pictures a second | Firefox's main process, share of one thread | Firefox's share of the graphics card |
|---|---|---|---|
| Nothing moves | 20 | 57% | about 25% |
| A robot walks, or you turn the view | 33 | 87% | about 43% |

Firefox uses a second process for the page, which is not in the table. The desktop has more to do as well while the room is on screen. The share of the graphics card changes a lot from one moment to the next, so take it as a rough figure.

Most of the cost is showing the picture, so it grows with the size of the window. **A smaller window costs less, and a tab in the background draws nothing.** The page runs on a MacBook with Intel graphics too, but we have not measured its cost there, nor in other browsers or on AMD graphics.
