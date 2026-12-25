# Performance

Measured on a 2025 gaming laptop (24-core Intel Core Ultra 9, 32 GB DDR5, NVMe SSD, Windows 11), plugged in, with the
release build (`lto`, one codegen unit, `opt-level = 3`, `panic = "abort"`, stripped).

| What | Goal | Measured |
|---|---|---|
| Size of the exe | under 10 MB | 5.8 MB |
| Start to the first frame, including the terminal | under 150 ms | 53-56 ms (up to 1 s the first time) |
| Memory on the Dashboard (private working set, as in Task Manager) | under 20 MB | 8.3 MB |
| CPU on X-RAY, dots and fan moving | under 1% | 0.16% of all cores, 0.19% during the tour, 0.13% as a heat map; paused 0% |
| CPU on the Dashboard, one reading a second | under 1% | 0.14% of all cores |
| CPU on a still screen (Startup, History) | 0% | not measurable in 10 s |
| CPU on the Clean screen | | 1-2.5% of all cores while it adds up sizes, 0% after that |
| Output to the terminal on X-RAY | | about 140 KB a second (190 KB during the tour), at 30 pictures a second |
| Output to the terminal on the Dashboard | | about 62 KB a second |
| CPU of the bottleneck finder | under 1% | 0.12% of all cores, on the command line and with its screen |
| Quick scan | | 0.6-0.7 s (up to a few seconds the first time) |
| Full scan | about 2 min | 67 s, 60 of them watching. 0.34% of all cores |
| Benchmark | 1-2 min | 40 s |

The first start after a download can take up to a second, while Defender looks at the new file.

Counting DLLs shared with other programs, the working set is about 25 MB. A full scan and the bottleneck finder also load NVIDIA's own library
for its throttle reasons. The library does not give its 20 MB back, so after a scan on an NVIDIA PC Triage uses about
30-34 MB until it is closed. X-RAY loads it too. The Dashboard uses Windows' own sensors to avoid that.

A game and other programs ran during these measurements. The time of the benchmark and its noise
below are from an earlier build, because they need a quiet PC. The stress lab uses the whole PC on purpose, so it has no
number here.

## Investigation

| What | Measured |
|---|---|
| CPU while it watches about 300 processes | 0.2-0.3% of all cores with its screen, 0.14-0.34% on the command line. Every report states its own number |
| Looks at every process | 7 to 10 a second; fewer when the PC is busy |
| Working out the answer, after 60-90 s of watching | about 2 s, without the deep trace |
| CPU and output while a finding beats on the board | 0.21%, 136 KB a second |
| Memory while it runs and while the result is kept | about 32 MB |
| Largest recording of the deep trace | 512 MB for Windows' own events and 128 MB for programs. The newest are kept, the files are deleted after reading |

The deep trace needs an administrator. One run of 60 seconds with 330 processes gave:

| What | Measured |
|---|---|
| CPU of Triage while it watches, with the deep trace | 0.4% of all cores |
| Processor time of the administrator's helper, recording and reading | 6 s |
| Events read | 2.6 million, none lost |
| Reading the recording | 7 s |
| Working out the whole answer after the recording | 17 s |
| Most memory | 364 MB for Triage and 159 MB for the helper, counting shared DLLs |
| Time the recording still covered at the end | 37 of 60 s. A busy PC fills the file sooner, and the newest events are kept |

## Free memory (`R`)

Debug build, measured while other builds ran. Nothing of this runs before `R` is pressed or after the window closes.

| What | Measured |
|---|---|
| Making the list, in the background | 1.0 s. A program that does not answer about its open files is given up after 1 s |
| One look at which apps still run, 4 times a second for 10 s, then once a second | 4 ms |

## Monitor

Processor time of `triage.exe` over 30 s in a hidden console window, measured while other builds ran.

| What | Goal | Measured |
|---|---|---|
| CPU at 120 x 36 | as the Dashboard | 0.10-0.11% of all cores (Dashboard 0.13%, X-RAY 0.17% in the same way) |
| CPU at 200 x 50 | under 1% | 0.06-0.11% of all cores |
| CPU with *reduce motion*, one step a second | | 0.05% of all cores |

The traces move 20 times a second, and once a second while the window is in the background. The monitor takes the same
readings as X-RAY, so on an NVIDIA PC it loads the library of the card too.

## Where did my space go?

Measured while other builds ran:

| What | Measured |
|---|---|
| Added to a scan | nothing in the app: the folders are added up after it, in the background, at most once an hour. `triage scan` prints its result first and then does the same, 2 minutes at most. The Disk screen uses the same reading |
| Adding up the drive (up to 8 threads) and saving both results | 3-7 s |
| One snapshot, folders of 100 MB and more | 8-16 KB. At most 40 are kept for a drive |
| Comparing two snapshots | 9-10 ms. Reading 40 from the file adds about 3 ms |
| Finding the cleaner rules for the folders that grew, once | 6 s, up to 50 s the first time on a busy PC. The answer is there before |

Measure it again with `cargo test --release space_on_a_real_drive -- --ignored --nocapture`.

## Battery and sleep

Measured while other builds ran. The data of the screen is read when it opens, after a change to a setting, and once per scan. Nothing is read in between.

| What | Measured |
|---|---|
| Reading a week of events, the last wake-up and all devices | 1-5 s in the background, about 1.4 s of it for the devices |
| Energy log, battery report and sleep study, as administrator | n/a, not measured yet |

## Drawing

ratatui draws into a buffer and sends only the cells that changed. Time for one whole frame, without the terminal:

| Window | Dashboard | Doctor | Cleaner |
|---|---|---|---|
| 80 x 24 | 0.08 ms | 0.11 ms | 1.04 ms |
| 120 x 36 | 0.29 ms | 0.19 ms | 1.54 ms |
| 200 x 50 | 0.43 ms | 0.29 ms | 1.69 ms |

At 60 pictures a second there are 16 ms for each, so drawing takes under 11% of it. Measure it again with
`cargo test --release frame_time -- --ignored --nocapture`.

## Layouts

One frame of the Dashboard, measured while other builds ran. Compare the columns with each other, not with the table above.

| Window | Default | Gamer |
|---|---|---|
| 80 x 24 | 0.11 ms | 0.13 ms |
| 120 x 36 | 0.27 ms | 0.23 ms |
| 200 x 50 | 0.49 ms | 0.45 ms |

A layout with an X-RAY part, power or cost on the Dashboard also takes X-RAY's readings there, only while it is visible.
On an NVIDIA PC that loads NVIDIA's library. The processor use of that was not measured by itself.

## 3D view of X-RAY

One new picture while the model turns, with finding what changed and writing it for the terminal. Measured while other builds
ran, with the same command as above. The view draws at most 12 pictures a second, and none when neither the camera nor
the data changed.

| Window | One picture | At 12 a second | Output for each picture |
|---|---|---|---|
| 80 x 24 | 0.40 ms | 0.5% of one core | 5 KB |
| 120 x 36 | 0.63 ms | 0.8% of one core | 13 KB |
| 200 x 50 | 1.02 ms | 1.2% of one core, 0.05% of all 24 | 32 KB |

These are calculated from the time of a picture. The sampler and the terminal itself come on top. Without a change of the
camera or the data (paused, or with reduced motion between two readings) no picture is drawn.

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

## Triage Mark

Measured while eight other builds ran on the same PC, so this shows that it works and how long it takes, not how fast the PC is.
It uses the whole PC on purpose, and nothing at all when it is not running.

| What | Measured |
|---|---|
| Quick run, start to end | 36 s |
| Full run, start to end | 153 s |
| Written to the drive, at most | 1.25 GB quick, 5 GB full |
| From a key press to the end of the program, in the middle of the drive tests | 0.7 s |
| Most work the graphics card gets at once | about 15 ms |

Its limits for noise follow those of the benchmark above. They were not measured for these tests on a quiet PC.
