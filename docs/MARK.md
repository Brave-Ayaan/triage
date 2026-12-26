# Triage Mark

`K` on the Benchmark tab, or `triage mark [--quick | --full] [--json]`. Everything stays on your PC. There is no online list
to compare with.

## The score

1. Each test gives **points = 1000 × result ÷ reference**. For latency, where less is better, it is
   1000 × reference ÷ result.
2. Each of the four groups (processor, memory, drive, graphics) gets the **geometric mean** of its tests. For the processor, the
   tests on one thread count half together, and all cores the other half.
3. **Triage Mark is the geometric mean of the four groups.** Each group counts the same, however many tests it has.

So 1000 is a mid-range PC of 2024, and 2000 is a PC that is twice as fast in everything.

A test without a result is left out and listed with the reason. A whole group can be missing, for example graphics without
Direct3D 12. The score then stands for the other groups, and is not compared with runs that have it.

| Test | Reference | From |
|---|---|---|
| Path tracer, 1 thread | 35 Mrays/s | A |
| Path tracer, all cores | 250 Mrays/s | A |
| Compress | 250 MB/s | A |
| Decompress | 520 MB/s | A |
| Only the fast cores | not in the score | |
| Only the slow cores | not in the score | |
| Memory read | 65 GB/s | B |
| Memory write | 26 GB/s | B |
| Memory copy | 21 GB/s | B |
| Memory latency | 100 ns | estimate |
| Read in order, 1 | 4200 MB/s | C |
| Read in order, 32 | 5200 MB/s | C |
| Write in order, 1 | 4800 MB/s | C |
| Write in order, 32 | 5000 MB/s | C |
| Random read, 1 | 60 MB/s | C |
| Random read, 32 | 800 MB/s | estimate |
| Random write, 1 | 200 MB/s | C |
| Random write, 32 | 800 MB/s | estimate |
| Graphics calculation | 15000 GFLOPS | D |
| Graphics memory | 260 GB/s | D |

### Where the references come from

The reference PC has a Core i5-14400F or Ryzen 5 7600, two sticks of DDR5, a WD Black SN770 and a GeForce RTX 4060. Triage did
not run on such a PC. Published results of these parts were turned into Triage's units:

- **A, processor.** In Cinebench 2024 the i5-14400F gets [105 on one core and 927 on
  all](https://nanoreview.net/en/cpu/intel-core-i5-14400f), and the Ryzen 5 7600 [95 and
  840](https://www.cpu-monkey.com/en/benchmark-amd_ryzen_5_7600-cinebench_2024_single_core). Triage measured a faster processor,
  and the results went down by the ratio of its published points to these.
- **B, memory.** AIDA64 reads [58 GB/s on the Ryzen 5 7600 and 76 GB/s on the
  i5-14400F](https://www.hwcooling.net/wp-content/uploads/2024/08/amd-ryzen-5-9600x-g302.html); the reference is in between. Triage
  writes and copies the way normal programs do, which is slower than AIDA64's way, so these two follow from the read speed and
  the ratio Triage measured.
- **C, drive.** CrystalDiskMark on the SN770, [one request at a
  time](https://ssd-tester.com/western_digital_sn770_1tb.html) and [several](https://lanoc.org/review/storage/wd-black-sn770-1tb?showall=1).
- **D, graphics.** The [RTX 4060's](https://www.tomshardware.com/reviews/nvidia-geforce-rtx-4060-review-asus-dual) 15.1 TFLOPS and 272 GB/s,
  of which a real card reaches about 95% in the memory test.

The parts marked "estimate" have no published result that measures the same thing. Expect the whole score to be right within
10% or so, not to the point. Comparing two runs on one PC does not depend on the references at all.

## What the tests do, and how each one is checked

A fast wrong answer is worth nothing. Every test calculates something whose result is known; a test with a wrong result gets
no number and says so.

- **Path tracer:** draws one small fixed picture again and again. It uses only arithmetic that every processor rounds the same
  way, so each picture must have the same checksum. "All cores" lets every thread draw its own pictures. On processors with two
  kinds of cores it also runs on each kind alone, with one thread kept on each core.
- **Compress, decompress:** a small built-in LZ77 algorithm on 1 MB of made-up text and tables, on one thread. The packed and
  the unpacked bytes must have their fixed checksums. MB count the unpacked size.
- **Memory:** up to 16 threads go through two blocks of 512 MB in total each. The sum of what was read, and the content after
  writing and copying, must match. A copied byte counts once.
- **Latency:** jumps through one random round trip over all cache lines of a block, from 4 KB to 128 MB (quick) or 256 MB (full).
  After whole round trips it must be back at the start. In the chart every step up is a cache that got too small. The score uses
  the largest block.
- **Drive:** a temporary file of 256 MB (quick) or 1 GB (full), past Windows' cache, with 1 or 32 requests at once. In order means
  blocks of 1 MB, random means blocks of 4 KB. Every sector read must be the right one, and at the end the whole file is
  compared. A run writes at most five times the size of the file. The drive needs four times that size free.
- **Graphics:** Direct3D 12 compute shaders on the fastest graphics card, called directly. One multiplies and adds FP32 numbers,
  the other reads 256 MB of graphics memory. The numbers are chosen so that every card must give exactly the same result.

Every test repeats and keeps its best round. The drive's rounds share the 1 GB, and before each round of writing it rests
for a moment: many drives take a few GB quickly and then nearly stop until their fast cache is empty. So the score says how fast a
drive can be, as other benchmarks do, and not how fast it stays when you copy a hundred GB.

## When two runs can be compared

Each run notes the power source, power plan and mode, the graphics card, and temperatures at the start and at the hottest
moment. Triage calls two runs **not comparable** when one was quick and the other full, on another power source, plan or mode,
with another graphics card, with other tests missing, with start temperatures more than 20 °C apart, or after the tests
themselves changed. Such runs stay out of the history chart.

Changes below a limit count as noise: 3% for processor and graphics, 5% for memory, 6% for latency and 15% for the drive. These
limits follow the ones measured for the quick benchmark ([PERF.md](../PERF.md)).

## Safety

It stops on any key or click, close to a temperature limit (97 °C for the PC, 90 °C for the graphics card, 78 °C for the drive,
where the PC shows them), on battery below 20%, when the power source changes, and when the PC goes to sleep. A run that ended early saves nothing.
Windows deletes the temporary file as soon as Triage lets go of it, also after a crash; what a power cut leaves behind goes with
the next run. The graphics card gets work in pieces of about 15 ms, far below the 2 seconds after which Windows would reset
the driver.

## Built in

The shaders ([mark.hlsl](../src/win/mark.hlsl)) are compiled while Triage is built, with the compiler that is part of Windows,
and the exe carries the result.
