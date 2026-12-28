<div align="center">

<img src="docs/boot.svg" alt="TRIAGE, the honest PC doctor. An old monitor starts up: reading hardware, ok. Telemetry, not installed. Snake oil, not found." width="100%">

**Your PC is slow. Triage finds out why, tells you in plain words,<br>fixes what's safe, and proves whether it helped.**

![Windows: 10 and 11](https://img.shields.io/badge/Windows-10%20%7C%2011-DF8CA3?style=flat-square&labelColor=18181B)
![one exe: 7 MB](https://img.shields.io/badge/one%20exe-7%20MB-DF8CA3?style=flat-square&labelColor=18181B)
![telemetry: none](https://img.shields.io/badge/telemetry-none-8DBF9A?style=flat-square&labelColor=18181B)
![fixes: with undo](https://img.shields.io/badge/fixes-with%20undo-8DBF9A?style=flat-square&labelColor=18181B)
[![License: MIT](https://img.shields.io/badge/license-MIT-71717A?style=flat-square&labelColor=18181B)](LICENSE)
[![CI](../../actions/workflows/ci.yml/badge.svg)](../../actions/workflows/ci.yml)

[**INSTALL**](#-install) · [**DOWNLOAD**](../../releases/latest) · [FEATURES](#-features) · [KEYS](#-keys) · [WATCHER](#-the-watcher) · [THEMES](#-pick-your-phosphor) · [CHECKS](#-everything-it-checks) · [PRIVACY](#-privacy)

</div>

```powershell
scoop install https://github.com/Brave-Ayaan/triage/releases/latest/download/triage.json
triage
```

Press `s` to scan. It changes nothing. No [Scoop](https://scoop.sh)? [Get the exe](#-install) instead.
Prefer a window? Open **Triage** from the Start menu.

<img src="docs/screens/dashboard.svg" alt="The Dashboard" width="100%">

## ░▒▓ WHY

Remember when a program was one file, opened at once, and did what it said? Triage is one of those.

Most "PC optimizers" sell you a scary number and a big green button. Triage shows its evidence, says how sure it is, and measures again after the fix.

| | Typical cleaner | **TRIAGE** |
|---|:---:|:---:|
| Explains *why* something is slow, with sources | no | **YES** |
| Shows exactly what will change before it does | sometimes | **YES** |
| Undo for settings and cleaned files ([exceptions](#-undo)) | no | **YES** |
| Measures before **and** after | no | **YES** |
| "RAM boosters" and registry cleaning | yes | **NEVER** |
| Runs in the background | always | only if you turn the watcher on |
| Telemetry, account, upsells | often | **NONE** |
| Size | hundreds of MB | **one 7 MB exe** |

## ░▒▓ FEATURES

<table>
<tr>
<td width="50%" valign="top">

### X-RAY

Your PC as an x-ray of an open laptop. Every core, the graphics engines, heat pipes, fan, RAM, SSD and Wi-Fi show what they do **right now**. Dots run along the traces at the real data rate. Press `h` for a heat map, `x` for **3D**.

</td>
<td width="50%"><img src="docs/screens/xray.svg" alt="X-RAY"></td>
</tr>
<tr>
<td width="50%"><img src="docs/screens/report-card.svg" alt="Report card"></td>
<td width="50%" valign="top">

### DOCTOR

Reads settings and hardware, watches the PC for 60 seconds and **changes nothing**. Then it hands you a report card: one grade per area, and findings in plain words with evidence and a source.

</td>
</tr>
<tr>
<td width="50%" valign="top">

### INVESTIGATE

Follows wasted work to its **exact cause**: the line in a settings file, the line of a script, the function, the scheduled task. Change the value after a preview, measure again, or undo.

</td>
<td width="50%"><img src="docs/screens/investigate-result.svg" alt="Investigate"></td>
</tr>
<tr>
<td width="50%"><img src="docs/screens/bottleneck.svg" alt="Bottleneck finder"></td>
<td width="50%" valign="top">

### BOTTLENECK

Start it, switch to your game, play for a minute. It tells you second by second whether the **GPU, CPU, heat, power, video memory or a frame limit** sets the pace.

</td>
</tr>
<tr>
<td width="50%" valign="top">

### CLEANER

Temp files, caches, developer junk, old installers, duplicates. Every item says what it is and what happens if it goes. It all moves to an **undo area for 7 days**.

</td>
<td width="50%"><img src="docs/screens/cleaner.svg" alt="Cleaner"></td>
</tr>
<tr>
<td width="50%"><img src="docs/screens/monitor.svg" alt="Monitor mode"></td>
<td width="50%" valign="top">

### MONITOR

Press `m` and your PC is a patient on a hospital monitor. The CPU is the pulse, the GPU the breath, and alarms go off when something crosses its limit.

</td>
</tr>
<tr>
<td width="50%" valign="top">

### TRIAGE MARK

A benchmark for every part: path tracer, compression, a map of the caches, the drive, **Direct3D 12**. Every result is checked, not just timed, and your high scores are kept.

</td>
<td width="50%"><img src="docs/screens/mark.svg" alt="Triage Mark"></td>
</tr>
<tr>
<td width="50%"><img src="docs/screens/battery-sleep.svg" alt="Battery and sleep"></td>
<td width="50%" valign="top">

### BATTERY & SLEEP

A day or a week of battery, coloured by the apps that used it. Every sleep with what woke the PC, and when the battery will be worn to 80%.

</td>
</tr>
<tr>
<td width="50%" valign="top">

### AUTO-TUNER

Open the TUNER tab (`P`), turn the dial, and Triage tunes *your* PC by experiment: it tries a processor setting, measures speed, heat and watts against yours, and keeps only what wins twice. Normal Windows settings, no overclocking. It ends with *"11 °C cooler, 2% faster"*, or with *"nothing helped, so nothing was changed"*.

</td>
<td width="50%"><img src="docs/screens/tune-result.svg" alt="Auto-tuner"></td>
</tr>
<tr>
<td width="50%"><img src="docs/screens/press.svg" alt="Folder press"></td>
<td width="50%" valign="top">

### FOLDER PRESS

Triage notices which big folders you barely touch and asks to squeeze them. They wait on the FOLDERS tab (`F`). Games and programs still run from there, only smaller, thanks to the compression built into Windows. Undo unpacks them.

</td>
</tr>
</table>

<details>
<summary><b>[+] MORE</b></summary>

| | |
|---|---|
| **Process detective** (`i`) | who started a program and why it runs, its signature, files, connections, and how to stop it for good |
| **Honest "free up RAM"** (`R`) | asks apps to close the way their X button does, so they can ask to save, then shows what was really freed |
| **Scenes** (`M`) | Game, Battery, Quiet or your own: settings that change together after a preview, and go back in one step |
| **Stress lab** (`T`) | load on purpose, with every result checked; stops itself near a temperature limit |
| **Explain my PC** (`L`) | a tour of your own hardware in plain words |
| **Electricity cost** | what the PC and each app cost per hour, day and month |
| **Where did my space go?** | which folders grew since last week, as a map of the changes |
| **Healthy baseline** | `triage baseline save` now, `triage baseline diff` when it feels slow |
| **Dust detector** | notices when the PC runs hotter than it used to at the same load |
| **Custom layouts** (`e`) | drag and resize panels, add widgets, save layouts |
| **Themes** | 30 of them, or [write your own](#-pick-your-phosphor) |

<p align="center">
<img src="docs/screens/xray-3d.svg" width="49%" alt="3D X-RAY">
<img src="docs/screens/heatmap.svg" width="49%" alt="Heat map">
</p>
<p align="center">
<img src="docs/screens/detective.svg" width="49%" alt="Process detective">
<img src="docs/screens/space.svg" width="49%" alt="Where did my space go">
</p>

</details>

<sub>All screenshots are drawn by the test suite from made-up data.</sub>

## ░▒▓ HOW IT WORKS

```text
 ┌────────┐    ┌─────────────┐    ┌──────────┐    ┌─────────┐    ┌───────┐    ┌───────────────┐
 │  SCAN  │ ─► │ REPORT CARD │ ─► │ FINDINGS │ ─► │ PREVIEW │ ─► │ APPLY │ ─► │ MEASURE AGAIN │
 └────────┘    └─────────────┘    └──────────┘    └─────────┘    └───┬───┘    └───────────────┘
  read, then    a health score     evidence        every change      │
  watch 60 s                       and a source    before it is      └─► UNDO, any time
                                                   made
```

Some findings Triage can fix for you, some come with steps you do yourself, and some it only explains. Every fix goes through this same path. Cleaned files go to an undo area first, every setting change records the old value, and `U` lists everything Triage has ever changed.

## ░▒▓ TINY AND FAST

```text
EXE SIZE                ██████████████░░░░░░  7.0 MB    limit 10 MB
START TO FIRST FRAME    ███████████████░░░░░  ~110 ms   limit 150 ms
MEMORY, DASHBOARD       ██████████░░░░░░░░░░  9.8 MB    limit 20 MB
CPU, X-RAY ANIMATING    ████░░░░░░░░░░░░░░░░  0.18 %    limit 1 %
WATCHER CPU, 10 MIN     █░░░░░░░░░░░░░░░░░░░  0.006 %   limit 0.1 %
WATCHER MEMORY          ██████████████████░░  5.3 MB    limit 6 MB
```

<sub>Shorter is better. Measured in a terminal on a 24-core laptop with Windows 11. Details and method in <a href="PERF.md">PERF.md</a>.</sub>

## ░▒▓ INSTALL

**With [Scoop](https://scoop.sh)**

```powershell
scoop install https://github.com/Brave-Ayaan/triage/releases/latest/download/triage.json
```

Then open **Triage** from the Start menu, or run `triage` in a terminal. To update, close Triage and run:

```powershell
triage update
```

It runs `scoop update triage` in a new window, which checks the checksum. If the watcher is on, it stops for the update and starts again with the same rules.

> [!NOTE]
> Version 0.1.2 and older don't know that command yet. Once, run `triage watch off`, `scoop update triage` and `triage watch on` instead (with `--fix` if you had that).

**By hand**

1. Download `triage-x86_64.exe` (or `triage-aarch64.exe` for ARM) from [**Releases**](../../releases/latest).
2. Double-click it, or run it in a terminal. It's one file with no installer.

> [!NOTE]
> The exe is **not signed**, so SmartScreen may warn about it. Compare its checksum with `SHA256SUMS.txt` first:
> ```powershell
> Get-FileHash .\triage-x86_64.exe -Algorithm SHA256
> ```

**From source**, with [Rust](https://rustup.rs) 1.89 or newer (MSVC toolchain, the Windows default)

```powershell
cargo build --release
.\target\release\triage.exe
```

> [!TIP]
> An empty file named `portable` next to the exe keeps settings and data in that folder. Yes, it fits on a USB stick.

## ░▒▓ WINDOW OR TERMINAL

The same app, the same keys, two places to run it. The window is an old monitor: pixel letters, phosphor glow, scanlines and round corners, and it switches on and off like one. Prefer a new one? Set *Its own window* to **clean** in Settings (`9`).

<img src="docs/window.png" alt="X-RAY in Triage's own window" width="100%">

| | **Its own window** | **Your terminal** |
|---|---|---|
| Open | Start menu, double-click, or `triage window` | `triage` |
| Letters | <kbd>ctrl</kbd> with <kbd>+</kbd> <kbd>-</kbd> <kbd>0</kbd> or the wheel | what your terminal uses |
| Full screen | <kbd>F11</kbd> | what your terminal does |
| Medi | in four times the detail | made of characters |
| CRT mode | darker scanlines | every second row |

## ░▒▓ KEYS

| Key | Does | Key | Does |
|:---:|---|:---:|---|
| <kbd>1</kbd>–<kbd>9</kbd>, <kbd>0</kbd> | switch screens | <kbd>s</kbd> | scan |
| <kbd>?</kbd> | every key | <kbd>I</kbd> | investigate |
| <kbd>B</kbd> | bottleneck finder | <kbd>m</kbd> | monitor mode |
| <kbd>M</kbd> | scenes | <kbd>R</kbd> | free up memory |
| <kbd>P</kbd> | auto-tuner | <kbd>F</kbd> | folder press |
| <kbd>T</kbd> | stress lab | <kbd>L</kbd> | explain my PC |
| <kbd>W</kbd> | watcher | <kbd>e</kbd> | edit layout |
| <kbd>h</kbd> / <kbd>x</kbd> | heat map / 2D or 3D (on X-RAY) | <kbd>u</kbd> / <kbd>U</kbd> | undo last / all changes |

The mouse works too.

<details>
<summary><b>[+] COMMAND LINE</b></summary>

```text
triage scan --quick --json
triage clean developer --older-than 90d      only shows what can go; --yes moves it
triage undo --last
triage bottleneck --seconds 60               play while it measures
triage investigate --app myapp               what it does all the time, down to the file and line
triage mark --quick --json                   the deep benchmark
triage what chrome                           why a program runs, what it does, how to stop it
triage baseline save | diff                  remember a fast PC, compare later
triage report --html report.html
triage scene game --yes | off
triage watch on | off | status
triage widget [NAME] [on | off]              widgets on your desktop, all or one
triage lag                                   what happened in the last 30 seconds
triage window                                open the app in its own window
triage --help
```

Exit codes: `0` fine · `1` something worth fixing · `2` wrong command · `3` failed · `4` not confirmed.

</details>

## ░▒▓ PICK YOUR PHOSPHOR

30 themes. `amber` and `matrix` are the two monitors you remember. `cyberpunk` and `vaporwave` are the ones you wanted. Turn on **CRT mode** for scanlines. It is all in Settings (`9`), and a small file makes a theme of your own.

<img src="docs/screens/themes.svg" alt="The list of themes" width="100%">

## ░▒▓ THE WATCHER

The part of Triage that watches in the background, and it's **off until you turn it on**.

- **Every rule** is *off*, *tell me* or *fix*. All of them only tell until you say otherwise.
- **It only fixes** what is safe and goes back: refresh rate, power mode, your scene, a game's graphics card. When the PC stays very hot, it can lower the power mode until it is cool.
- **Right now:** `W` or `triage watch status` shows temperatures and the 8 programs that use most, with processor, graphics and memory.
- **It never** closes programs, deletes or edits files, or does anything that needs administrator rights, whatever the settings say.
- **During games** it stays quiet: at most 3 notifications in 10 minutes, and none while something is fullscreen, except about heat.
- **Light:** 5.3 MB and 0.006% CPU. `triage watch off` removes it completely.

## ░▒▓ WIDGETS ON YOUR DESKTOP

Fifteen small cards on your wallpaper, below your windows. **Off until you turn them on**, each with a switch of its own.

<img src="docs/screens/widgets-cpu.svg" alt="The widgets tab: a switch for each widget, its options and an example" width="100%">

| | |
|---|---|
| **The PC** | CPU, GPU, RAM, GPU memory, cores, heat, disk, storage, network, power |
| **What goes on** | busiest programs, what the watcher looks for, latest alerts, clock |
| **Medi** | small, and calm: he blinks now and then. Or lively, or still |

- **Choose:** on the WIDGETS tab (`D`). Look (graph, bar, number, list), size, colour and background, for all of them or for one.
- **On the desktop:** drag to move, and they line up with each other. Double-click opens Triage, right-click has the options.
- **Command line:** `triage widget`, `triage widget list`, `triage widget cpu off`.
- **Light:** 8 MB and at most 0.5% of one processor core for the first six on the test PC, less while windows cover them. They rest while something is fullscreen, and slow down on battery.
- They wear your theme, and start at sign-in while the watcher is on.

## ░▒▓ WHAT IT NEVER DOES

> [!IMPORTANT]
> - No registry "cleaning", no RAM boosters, no "optimising" without a documented effect
> - Never turns off or weakens Windows security, and never installs drivers
> - No service, no telemetry, no account
> - Never changes anything before showing you exactly what, and asking (except watcher rules *you* set to *fix*)

## ░▒▓ PRIVACY

Everything stays on your PC, also the list of program folders you use, which the folder press keeps for a year. Triage uses the network only for the two checks marked **[online]**, when you start them (DNS speed and connection delay), and an investigation can ask Microsoft's symbol server for function names, only when you tick that. Reports leave out the computer name, user name, serial numbers and addresses unless you ask for them.

## ░▒▓ UNDO

- **Settings:** the old value is saved before every change. `u` undoes the last fix, `U` lists every change ever made.
- **Files:** cleaned files move to an undo area on the same drive for 7 days.
- **Compressed folders:** undo unpacks them, if the drive has room for that. Without Triage they keep working, and `compact /u /s /exe` unpacks them too.
- **Can't be undone:** emptying the Recycle Bin, and Windows' own cleanup of old updates and Delivery Optimization files. The preview says so.

## ░▒▓ REMOVE IT

`triage uninstall`, or Settings → *Remove everything*. It deletes the settings, the data, the undo areas, the reminder task and the watcher. Then run `scoop uninstall triage`, or delete the exe.

## ░▒▓ EVERYTHING IT CHECKS

Details, reasons and sources are in [CHECKS.md](CHECKS.md). What Triage Mark measures is in [docs/MARK.md](docs/MARK.md).

<details>
<summary><b>[+] ALL CHECKS AND CLEANER RULES</b></summary>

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

</details>

**Left out on purpose**

- **Diagnostic data and activity history** have no documented switch for one user, only company policies. Those make
  Settings say that an organisation manages your PC. You find both in Settings, Privacy & security.

## ░▒▓ HONEST LIMITS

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

## ░▒▓ CONTRIBUTING

New checks are welcome. Each needs a primary source and tests; see [CONTRIBUTING.md](CONTRIBUTING.md). The license is [MIT](LICENSE).

<div align="center">

`C:\> made with Rust and ratatui. it is now safe to turn off your optimizer.`

</div>
