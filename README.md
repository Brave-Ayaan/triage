# Triage

**An honest PC doctor for Windows 10 and 11, in your terminal.** It finds what really slows a computer down, explains it
in plain words, fixes what is safe to fix with undo, and measures before and after so you see what helped.

![The dashboard](docs/screens/dashboard.svg)

| | |
|---|---|
| ![Report card](docs/screens/report-card.svg) | ![A finding](docs/screens/findings.svg) |
| ![Fix preview](docs/screens/fix-preview.svg) | ![Cleaner](docs/screens/cleaner.svg) |
| ![Startup](docs/screens/startup.svg) | ![Benchmark](docs/screens/benchmark.svg) |

*Drawn from made-up data by the tests. Recording: [PLACEHOLDER].*

## What it never does

- No registry cleaning, no RAM boosters, no "optimising" without a documented effect
- Never turns off or weakens Windows security, never installs drivers
- No service, no telemetry, no account. Nothing runs in the background, except the watcher after you turn it on
- Never changes anything before showing you exactly what, and asking. The one exception is up to you: rules of the watcher
  that you set to *fix*

## Install

Download `triage-x86_64.exe` (or `triage-aarch64.exe` for ARM) from the releases page and run it in a terminal, best in
Windows Terminal. It is one file with no installer.

The exe is **not signed**, so SmartScreen may warn about it. Compare its checksum with `SHA256SUMS.txt` first:

```powershell
Get-FileHash .\triage-x86_64.exe -Algorithm SHA256
```

Or build it from source with [Rust](https://rustup.rs): `cargo build --release`. Use the MSVC toolchain, the default on
Windows: only it can stop the exe from loading a DLL that somebody planted next to it.

An empty file named `portable` next to the exe keeps settings and data in that folder.

## Use

Run `triage`. Press `s` to scan, `1` to `9` and `0` to switch screens, `?` for every key. The mouse works too.

When it opens, Triage asks Windows for administrator rights once, so nothing interrupts you later. You can say no, or
switch the question off in Settings. When the last check is a week old, it offers a new one. It never starts one itself.

- **Dashboard:** every processor core, graphics, memory, disk and network, and what each app uses
- **X-RAY:** the PC as an x-ray of an open laptop. Every part shows what it does right now, dots on the traces follow the
  real data and watts, and a selected app lights the parts it uses. Needs a window of 110 × 32; smaller ones get a list
- **Your own layout (key `e` on the Dashboard or X-RAY):** drag panels by their title, drag their other edges to resize
  them, add or remove panels, and save it under a name. *Default*, *Minimal* and *Gamer* are included; Settings or
  `triage layout gamer` switches. In a small window the panels stack in order
- **Monitor (key `m`):** the PC like a patient in a hospital, over the whole window: the processor's load as a pulse, the
  graphics chip's as a breath, large numbers for memory, temperature, watts and fan, and an alarm when one passes its limit
- **Scenes (key `M`):** Game, Battery, Quiet or your own: settings that change together after a preview, and go back in one
  step. For scripts: `triage scene game --yes` and `triage scene off`
- **Explain my PC (key `L`):** a tour of the parts in plain words, with your own hardware and something to try at each stop
- **Stress lab (key `T`):** load on purpose, with every result checked. Finds heat problems and unstable parts, and stops
  itself close to a temperature limit. Where a PC shows no temperature, it says n/a and the part's own protection remains
- **Heat map (`h` on X-RAY):** every part in the colour of its temperature. Parts without a sensor stay grey
- **3D view (`3` on X-RAY):** the same live laptop as a model. Drag or use the arrows to turn it, `+` `-` zoom, `r` resets,
  `a` lets it turn by itself, page up and down pick an app. `3` or esc goes back; for the Doctor press `1`, then `3`
- **Electricity cost:** what the PC and each app cost per hour, day and month on X-RAY's power part, and per day in
  History. Measured at the battery, or from the processor's and card's own meters plus a labelled estimate
- **Process detective (key `i` on an app):** who started a program and why it runs, its signature, command line, open
  files and connections, and the switch that keeps it from starting again
- **Free memory (key `R` on the Dashboard or X-RAY):** the apps that use the most memory. You tick some, and Triage asks
  each to close the way its X does, so it can ask you to save. Then it shows what that really freed. No boosting
- **Bottleneck finder (key `B`):** start it, switch to your game, and play for a minute. It says whether the graphics
  card, the processor, heat, power, graphics memory or a frame limit sets the pace, second by second
- **Investigate (key `I`):** watches everything that runs for a few minutes and follows what wastes work to its cause: the
  line in a settings file, the line of a script, the function, the task. Change the number after a preview, measure again,
  undo it. A finding can beat on the X-RAY board at its real rate
- **Battery and sleep (key `Z`):** the battery level of a day or a week, coloured by the apps that used it, every sleep
  with what woke the PC, and an estimate of when the battery falls to 80%. What wakes it for nothing can be switched off,
  with undo. Which apps used the battery, Windows only tells an administrator, so that is read when you press `A`

- **Triage Mark (key `K` on the Benchmark tab, or `triage mark`):** the deep benchmark, about 30 seconds or 3 minutes. Path
  tracer, compression, memory with a map of the caches, drive, and Direct3D 12 graphics. Every result is checked, not only
  timed. The score and its formula are in [docs/MARK.md](docs/MARK.md)
- **Disk (key `0`):** every folder on the drive, sorted into games, photos, work, developer files and more
- **Where did my space go? (`x` on Disk):** which folders grew, shrank, are new or only moved since last week, and how much
  nobody can explain. A map of the changes, the free space over time, and the way to the Cleaner's rule or to Explorer

- **Watcher (key `W`):** off until you turn it on. Then it starts when you sign in and tells you when a screen loses its
  refresh rate, the power mode changes, a program keeps the processor busy or grows, a drive fills up, or something new
  starts with Windows. More below
- **Top line:** click it or press `w` to see what Triage is doing and what it did
- **Settings:** themes, accent colours, borders, graph styles, Medi's shell, and what the Dashboard shows.
  Your own themes go into the `themes` folder next to the settings file

A full scan reads settings and hardware, then watches the PC for 60 seconds. It changes nothing. After a scan in the app, Triage
adds up the folders of the built-in drives, at most once an hour and not on battery, so that it can tell later what grew.
The same exe works in scripts:

```
triage scan --quick --json
triage clean developer --older-than 90d      only shows what can go; --yes moves it
triage undo --last
triage bottleneck --seconds 60               play while it measures
triage investigate --app myapp               what it does all the time, down to the file and line
triage mark --quick --json                   the deep benchmark, for scripts
triage what chrome                           why a program runs, what it does, how to stop it
triage baseline save                         remember how the PC is set up while it is fast
triage baseline diff                         everything that changed since, most likely causes first
triage report --html report.html
triage watch on                              tell me when something slows this PC down
triage lag                                   what happened in the last 30 seconds
triage --help
```

Triage runs as a normal user. A few checks and fixes need administrator rights; Windows then asks for that one step.

## The watcher

The only part of Triage that runs in the background. It is off, and stays off, until you turn it on in Settings or with
`triage watch on`. Then Windows starts the same exe at every sign-in, without a window, as you and without administrator
rights. `triage watch off` ends it and removes the task, the notification entry and the links.

Every rule is *off*, *tell me* or *fix*. All of them only tell until you say otherwise. Four may fix by themselves: the
refresh rate, the power mode, a scene you switched on, and the graphics chip of a game from your list. Each such change is
listed as "by the watcher" and can be undone. It never closes programs, deletes files, edits files, or changes anything
that needs an administrator, whatever the settings file says.

It is quiet while a game or a full-screen program runs, and shows at most three notifications in ten minutes. *Fix* in a
notification opens Triage with a preview first. It keeps one minute of readings in memory; `triage lag` asks for them.
`triage watch try` runs it in the terminal without setting anything up.

A pause holds everything back: what is still wrong afterwards is told then. A rate or mode you choose yourself counts as
the right one after half a minute, or as soon as you press *Ignore*.

## Undo

- **Settings:** the old value is saved before a change. `u` undoes the last fix, `U` lists every change ever made.
- **Files:** cleaned files move to an undo area on the same drive for 7 days. The space is free after that, or when you
  empty the area yourself.
- **Cannot be undone:** emptying the Recycle Bin and Windows' own cleanup of old updates and Delivery Optimization
  files. The preview says so.

## Privacy

Everything stays on your PC. The names and sizes of large folders are kept in Triage's data folder to show what grew; they
are in no report, and *Remove everything* deletes them. Triage uses the network only for the two checks marked
**[online]**, when you start them: they ask your DNS server, Cloudflare, Google and Quad9 for five well-known names, and
open ten empty connections to Cloudflare (1.1.1.1) to measure the delay. An investigation can also ask Microsoft's symbol
server for names of functions, only when you tick that; it sends file names and build numbers of modules. Reports leave
out the computer name, user name, serial numbers and addresses unless you ask for them.

## Remove it

`triage uninstall`, or Settings, *Remove everything*. It tells you when cleaned files can still be restored, then asks,
and deletes the settings (`%USERPROFILE%\.config\triage`), the data (`%LOCALAPPDATA%\Triage`), the undo areas, the
reminder task, and the watcher with its task, links and notification entry. In portable mode these are the folders
`triage-config` and `triage-data` next to the exe. Then delete the exe.

## What it checks and cleans

Details, reasons and sources are in [CHECKS.md](CHECKS.md), and what Triage Mark measures is in
[docs/MARK.md](docs/MARK.md). Speed and size are in [PERF.md](PERF.md).

<!-- list -->
| Checks | |
|---|---|
| **CPU** | Background CPU hogs · Background CPU tax · Fast and slow cores · Efficiency mode · Driver interrupts · Pending restart · Power plan and mode · Hidden processor settings · Throttle detective · Timer hogs |
| **GPU** | Graphics card per app · Background graphics use · Graphics driver age · Display driver crashes · Background game recording · Game Mode · GPU scheduling · Game overlays · PCI Express link · Display refresh rate · Stuck graphics clocks · Graphics throttling · Graphics memory |
| **MEMORY** | Why RAM boosters don't help · Dual channel · Memory growth · Page file · Memory pressure · RAM speed · What uses memory |
| **STORAGE** | Files that can go · Background disk use · Free space · Drive health · TRIM · Windows on a hard drive |
| **THERMALS & POWER** | Display on battery · Charging · Dust detector · Sustained heat · Temperatures · PC maker's performance modes |
| **STARTUP & BOOT** | Boot time · Fast Startup · Preinstalled apps · Startup programs · Unused apps |
| **NETWORK** | Network adapter power saving · Background downloads · DNS speed · Connection delay · Link speed |
| **WINDOWS SETTINGS** | Advertising ID · Animation effects · Background apps · Feedback requests · Inking and typing personalization · Websites see your languages · App launch tracking · Online speech recognition · Search indexing · Storage Sense · Suggestions and tips · Tailored experiences · Transparency effects |
| **BATTERY & SLEEP** | What used the battery · Battery wear · Woken at night · Devices that wake the PC · Wake timers on battery |
| **Cleaner** |  |
| **WINDOWS** | Crash dumps · Delivery Optimization files · Error reports · System crash dumps · Temp files · Thumbnail and icon caches · Windows temp files · Old Windows Update files · Recycle Bin |
| **APPS** | Chat app caches · Browser caches · Firefox cache · Spotify cache · Teams cache · Graphics shader caches · Steam shader cache |
| **DEVELOPER** | cargo registry cache · Go build and module cache · Gradle and Maven build folders · node\_modules · npm cache · NuGet cache · pip cache · Python \_\_pycache\_\_ · Rust target\ · CMake build folders · Gradle and Maven caches · pnpm store · Python virtual environments |
| **DOWNLOADS** | Old archives · Old installers · Large files |
| **DUPLICATES** | Files with the same content |
| **APP LEFTOVERS** | App data without an app · Program folders without an app |
<!-- end -->

## Left out on purpose

- **Diagnostic data and activity history** have no documented switch for one user, only company policies. Those make
  Settings say that an organisation manages your PC. You find both in Settings, Privacy & security.

## Limits

- Temperatures come from what Windows offers without a driver. Many PCs offer little.
- Windows shows boot times only to administrators.
- Frame times need administrator rights too, so the bottleneck finder does not measure them.
- Only NVIDIA drivers say why a card runs slower. For others Triage goes by clocks, temperature and power.
- An investigation names a line of code only where debug information is on this PC, and without administrator rights it
  cannot prove which file a program read. It says *possible*, *likely* or *certain* for each cause.
- Network use per app is an estimate, because Windows does not give the exact number to normal programs.
- Windows notes the battery level only when something changes, such as the charger or sleep. Triage draws a line between two
  notes, and a faint one where they are far apart. Energy by app is Windows' own estimate.
- No Wi-Fi band or signal check: Windows counts reading them as using your location, and Triage never does that.
- The power mode slider has no documented Windows function for programs; Triage uses the one Windows itself uses.

## License

[MIT](LICENSE). See [CONTRIBUTING.md](CONTRIBUTING.md) to add a check.
