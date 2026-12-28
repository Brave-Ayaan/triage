# Changelog

## Unreleased

- Widgets, the auto-tuner and the folder press have tabs of their own at the top: `D`, `P` and `F`, or a click. Esc leads
  back to the tab before.
- The widgets tab shows examples of all the widgets you chose, side by side.
- Fixed: widgets flickered while they were dragged. Every step of the mouse also changed the order of the windows.

## 0.4.0

- Auto-tuner (`P`): tries the power mode, the processor's boost and its energy preference one by one, measures speed, heat
  and power against your settings in turns, and shows live curves. All settings go back at the end, and only what won twice
  is offered. Goals: fastest, balanced, or cool and quiet. No overclocking and no voltages.
- Folder press (`F`): finds big folders you have not used for a month, estimates what compressing them frees, and
  compresses the ones you choose with the compression Windows has for programs. They work as before, and undo unpacks them.
- Once a week, while it is open, Triage looks for such folders and asks. Settings turns that off. It learns what you use
  from file dates, from what Windows remembers, and from the programs it sees running. All of that stays on your PC.
- Fixed: files compressed this way counted as empty on the disk map.

## 0.3.0

- The widget on the desktop became fifteen: processor, graphics, RAM, graphics memory, cores, heat, disk, storage, network,
  power, busiest programs, what the watcher looks for, alerts, a clock, and Medi. Each has its own switch, look, size,
  colour and background.
- `D` opens a menu for them, with an example of each. `triage widget list` and `triage widget cpu off` do the same.
- Medi is half as large, stands alone and only blinks now and then. "Lively" brings his moves back, "still" stops him.
- They cost about a twentieth of the processor time of the old widget: only what is shown gets read, only what changed gets
  drawn, and covered widgets rest.
- Dragged widgets line up with each other and with the edge of the screen. They can be locked, and put back in order.
- Fixed: a new setting could damage a settings file with Windows line endings, such as one saved by Notepad.

## 0.2.1

- Switching a startup app on or off shows at once, and the next one can follow immediately. Before, the list waited up to
  half a minute for a battery report that some PCs refuse. Fixes, undo and scans no longer wait for that report either.
- The window draws a whole screen in about half the time, and Medi in two thirds, which slow PCs notice most.
- Keys no longer pile up while a picture is drawn, so lists stop when you let go of the key.
- Opening a link or file, and ending a program with many processes, no longer stops the picture.

## 0.2.0

- Triage has a window of its own, with an icon: open it from the Start menu, with a double-click on the exe, or with
  `triage window`. Everything is the same as in the terminal, where `triage` still opens it. Notifications and Medi on
  the desktop open the window too.
- The window looks like an old monitor: pixel letters, phosphor glow, scanlines, round corners, and a picture that opens
  from a line of light and closes to a dot. Set "Its own window" to clean for smooth letters. Reduced motion skips the
  switching on and off.
- In the window, text is sharp at every size: `ctrl` with `+`, `-`, `0` or the wheel changes it. `F11` is full screen.
  It opens where you left it. Medi is drawn in four times the detail, and CRT mode has darker scanlines.
- Pictures behind an open window, such as Medi, no longer lose half of their pixels.

## 0.1.5

- Medi can live on your desktop, between the wallpaper and your windows: load, temperatures, the busiest programs and the
  latest alert. Switch him on and off with `D`, with `triage widget` or in Settings, or hide him with a right-click. Drag
  him anywhere. He runs apart from the watcher, stands still behind full-screen programs, and replaces the icon next to
  the clock.

## 0.1.4

- The watcher warns about heat on PCs where Windows shows no processor temperature, as on most laptops: it also reads the
  graphics card (while it works) and the drive. The message names the hot part and the program that uses most.
- Messages about heat and a throttled processor come during games and full-screen programs too. All others still wait.
- New: set "High temperature" to fix, and the watcher lowers the power mode until the PC is cool, then puts it back.
- `triage watch status`, `triage lag` and the watcher's window (`W`) show temperatures and the 8 programs that use most:
  processor, graphics and memory. The icon next to the clock shows the first of them.
- `triage lag` said "the watcher does not answer" on battery.

## 0.1.3

- `triage update` gets the new version from Scoop. It stops the watcher for the update and starts it again with the same rules.
- Triage Mark: 1000 is now worked out from published results of real mid-range parts of 2024, and `docs/MARK.md` names them. Scores
  change, and older runs are recalculated. Comparing two runs gives the same as before.
- ARM: knows Snapdragon processors and Adreno graphics.

## 0.1.2

- With administrator rights, Triage reads Windows' battery and sleep reports in the background as soon as it opens. A
  scan uses them, also those of the last hour from before Triage was closed. A fix or a benchmark never waits for them.
- A scan says "Prepping and gathering data" instead of standing still at 3%, and lists every step as it happens: what it
  read, what came out of it, how long it took, and what was skipped and why.
- The time left counts the seconds of the watch. It could say 10 seconds when a minute was left.
- Triage Mark was too low for many PCs, and older runs are not compared with new ones:
  - the drive test counted the moments in which a drive empties its cache; now it keeps its best round, as the others do;
  - the time Triage needs to make and check a block no longer counts as the drive's;
  - all cores together count as much as the three tests on one thread;
  - "Only the slow cores" ran on 4 of them, because Windows let the others sleep. Every thread now has its own core.
- During the watch, the robot names the program that uses the processor most.

## 0.1.1

- A full scan with administrator rights could stay at 0% while Windows wrote its battery and sleep reports. It now says
  what it waits for, and no report may take longer than 30 seconds.
- `esc` stops a scan at once, also while the panel at the top is open. It only closed the panel before.
- Stopping a test no longer closes Triage: a key that stays down, or is pressed again, counts once. A second click on
  "esc" does not press the button that takes its place.
- A terminal that fails for a moment no longer ends Triage.
- An answer of the administrator helper could get lost when the helper ended right after it.
- The watcher says so when it is set to "tell me and fix" but every rule still only tells.

## 0.1.0

First version: scan with a 60-second watch, report card, one-click and guided fixes with undo, cleaner with an undo
area, benchmark with before and after, startup, hardware, history and settings screens, HTML and Markdown reports,
and a command line for all of it.

Added since the first build: a Disk screen that sorts the whole drive by kind, every processor core on the Dashboard, a
top line that opens to show what Triage is doing, more themes and look settings, smooth animations, one question for
administrator rights at the start, an offer to check again instead of checks by themselves, and X-RAY: the live PC drawn
as an open laptop, with cores, watts, graphics engines, a map of the memory, connections and moving dots on the traces.

New checks for the processor: why it is held back, apps in efficiency mode, fast and slow cores, the cost of background
programs, hidden processor settings, and programs that speed up the system timer.

New for graphics: a bottleneck finder that says what limits a game (`B`, or `triage bottleneck`), and checks for PCI
Express links, stuck clocks, full graphics memory, driver crashes and overlays.

Smoother and livelier pictures: graphs flow to each new reading, the highlight slides between rows, a light sweeps over a
new tab, X-RAY moves 30 times a second with glowing trails and a fan that really turns, bars shine while something runs,
and the score counts up after a scan. *Reduce motion* in Settings switches all of it off.

The Clean screen explains the selected line: what it is, what happens when it goes, whether that can be undone, and what
takes the most space in it. The map of the drive is only on the Disk screen now (`0`).

A second review of everything since the first one: 75 findings, all fixed. The two that mattered most: a
file in overlapping folders could be offered as its own duplicate, and a refused power exemption counted as done.

What changed since it was fast? Save a healthy baseline in Settings, and `v` (or `triage baseline diff`) lists every change
since: startup programs, services, tasks, drivers, apps, settings, free space, boot time, background work and the benchmark.

Dust detector: every benchmark now notes temperatures and clocks under load. After a few weeks a check compares them with
the first runs under the same conditions, and says when the PC gets hotter or slower at the same work.

Process detective: `i` on an app (or `triage what NAME`) tells who started it and why it runs, whether its signature is
valid, what it used in the last minute, its open files and connections, and how to stop it for good.

Where did my space go? Every scan notes the sizes of large folders. `x` on the Disk screen shows what grew since last week.

Electricity cost: type your price per kWh in Settings. X-RAY's power part shows what the PC and each app cost, and
History the cost of every day. On battery the whole PC is measured; plugged in, a part is an estimate and says so.

Heat map: `h` on X-RAY colours every part by its temperature. Processor, graphics card, drive and battery can have a
sensor Windows reads; everything else stays grey and says n/a.

3D view: `x` on X-RAY shows the open laptop as a model you can turn, with the same live loads, fan and dots.

Stress lab (key `T`): loads the processor, memory, drive or graphics card for 1, 5 or 15 minutes, checks every result,
and stops on any key, near a temperature limit, on a low battery or when Windows gets slow.

Explain my PC (key `L`): a tour over the X-RAY board with your own parts and numbers. Every stop has something to try,
and the board shows when it worked.

Investigate (key `I`, or `triage investigate`): watches every program for a few minutes, ranks what wastes work by its
cost, and follows it to the settings line, script line, function or task behind it, with the evidence and how sure it is.
The number in a settings file can be changed after a preview and put back exactly, and *measure again* shows what it did.

Scenes (key `M`, or `triage scene NAME`): settings that change together. Game, Battery and Quiet are ready to use and to
edit in config.toml, and any setup can be saved as a new one. Leaving a scene puts everything back in one step.

A third review, of the baseline, the dust detector, the process detective, costs, the heat map, the stress lab, the tour, the
investigation and the scenes: 57 findings, all worked through. The
ones that mattered most: reading an open file's position could move it in the program that owns the file, a rate of 1 was
offered as 5, a scene could stay on for good after a change by hand, and a stress test that checked nothing said that
everything was right. The stress lab now also keeps the PC awake and says when it went to sleep, and the JSON of `what`,
`changes` and `baseline diff` leaves out names unless `--keep-names` is given.

Free memory (key `R`): asks the apps you tick to close, never forces them, and measures what that really freed.

Monitor (key `m`): a full-screen live view like a hospital's patient monitor, with alarms. Scenes moved from `m` to `M`.

Custom layouts (key `e` on the Dashboard and X-RAY, or `triage layout NAME`): move, resize, add and remove panels with the
mouse or the keys. Default, Minimal and Gamer are included, and your own are readable files in the `layouts` folder.

Battery and sleep (key `Z`): what used the battery, what woke the PC and how the battery ages, with switches for wake timers
and devices.

Triage Mark (`K` on the Benchmark tab, or `triage mark`): a deep benchmark of processor, memory, drive and Direct3D 12
graphics. Every test checks its own result, runs in another state of the PC are marked as not comparable, and nothing leaves the PC.

The watcher (key `W`, or `triage watch on`): the only part that runs in the background, and off until you turn it on. It
tells you when something slows the PC down, fixes four safe things by itself if you allow it, and `triage lag` explains the last 30 s.

A fourth review, of the watcher, Triage Mark, battery and sleep, the space history, free memory, the 3D view, the monitor and
the layouts: 53 findings, 49 of them fixed and 4 small ones left. The ones that mattered most: an unchanged cache was blamed for
new growth, a refresh rate that Windows takes back became the wanted one, and the 3D model could not be dragged any more.
