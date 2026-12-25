# Performance

Measured on a 2025 gaming laptop (24-core Intel Core Ultra 9, 32 GB DDR5, NVMe SSD, Windows 11), plugged in, with the
release build (`lto`, one codegen unit, `opt-level = 3`, `panic = "abort"`, stripped).

| What | Goal | Measured |
|---|---|---|
| Size of the exe | under 10 MB | 3.8 MB |
| Start to the first frame, including the terminal | under 150 ms | 39-53 ms (up to 0.8 s the first time) |
| Memory on the Dashboard (private working set, as in Task Manager) | under 20 MB | 8.3-9.3 MB |
| CPU on X-RAY, dots and fan moving | under 1% | 0.17% of all cores; paused 0% |
| CPU on the Dashboard, one reading a second | under 1% | 0.21% of all cores while Medi moves and the graphs flow, 0.1% once he sleeps after a minute |
| CPU on a still screen | 0% | not measurable in 15 s |
| Output to the terminal on X-RAY | | about 130 KB a second, at 30 pictures a second |
| Output to the terminal on the Dashboard | | about 57 KB a second while Medi moves, 7 KB once he sleeps |
| CPU of the bottleneck finder | under 1% | 0.03% of all cores on the command line, 0.13% with its screen |
| Quick scan | | 0.2-0.9 s (up to a few seconds the first time) |
| Full scan | about 2 min | 65-90 s, 60 of them watching |
| Benchmark | 1-2 min | 40 s |

The first start after a download can take up to a second, while Defender looks at the new file.

Counting DLLs shared with other programs, the working set is about 25 MB. A full scan and the bottleneck finder also load NVIDIA's own library
for its throttle reasons. The library does not give its 20 MB back, so after a scan on an NVIDIA PC Triage uses about
30 MB until it is closed. The Dashboard uses Windows' own sensors to avoid that.

## Investigation

| What | Measured |
|---|---|
| CPU while it watches about 300 processes | 0.2% of all cores with its screen, 0.14-0.34% on the command line. Every report states its own number |
| Looks at every process | 7 to 10 a second; fewer when the PC is busy |
| Working out the answer, after 60-90 s of watching | about 2 s, without the deep trace |
| Memory while it runs and while the result is kept | about 33 MB |
| Largest recording of the deep trace | 512 MB for Windows' own events and 128 MB for programs. The newest are kept, the files are deleted after reading |

The deep trace needs an administrator. Its size limits are fixed in the code and tested with a small recording of
Triage's own events. Its own load and its reading time on a whole PC have not been measured yet.

## Drawing

ratatui draws into a buffer and sends only the cells that changed. Time for one whole frame, without the terminal:

| Window | Dashboard | Doctor | Cleaner |
|---|---|---|---|
| 80 x 24 | 0.15 ms | 0.16 ms | 1.04 ms |
| 120 x 36 | 0.30 ms | 0.22 ms | 1.04 ms |
| 200 x 50 | 0.48 ms | 0.39 ms | 1.29 ms |

At 60 pictures a second there are 16 ms for each, so drawing takes under 10% of it. Measure it again with
`cargo test --release frame_time -- --ignored --nocapture`.

## Noise of the benchmark

Five runs in a row with nothing changed. The benchmark calls a difference real only above the limit.

| Part | Largest difference | Limit |
|---|---|---|
| CPU single-thread | 0.8% | 2% |
| CPU multi-thread | 1.4% | 2% |
| Memory bandwidth | 1.3% | 2% |
| Memory latency | 4.8% | 6% |
| Disk read | 11.3% | 15% |
| Disk write | 2.9% | 15% |
| Disk random read | 11.0% | 15% |
| Disk random write | 3.1% | 15% |
| GPU (light) | 0.8% | 2% |
