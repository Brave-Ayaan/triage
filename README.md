<div align="center">

<img src="docs/screens/splash.svg" alt="Triage" width="720">

# Triage

### The honest PC doctor for your terminal

**Finds what really slows Windows down, explains it in plain words, fixes what's safe with undo,<br>and measures before and after so you can see what helped.**

[![Windows 10 | 11](https://img.shields.io/badge/Windows-10%20%7C%2011-27272A?style=for-the-badge&logo=windows&logoColor=E5E7EB)](#-install)
[![Rust 1.89+](https://img.shields.io/badge/Rust-1.89%2B-27272A?style=for-the-badge&logo=rust&logoColor=DF8CA3)](https://rustup.rs)
[![MIT](https://img.shields.io/badge/license-MIT-27272A?style=for-the-badge&labelColor=18181B)](LICENSE)
[![CI](../../actions/workflows/ci.yml/badge.svg)](../../actions/workflows/ci.yml)

![one exe](https://img.shields.io/badge/one%20exe-7%20MB-3F3F46?style=flat-square)
![memory](https://img.shields.io/badge/memory-~10%20MB-3F3F46?style=flat-square)
![start](https://img.shields.io/badge/opens%20in-~110%20ms-3F3F46?style=flat-square)
![telemetry](https://img.shields.io/badge/telemetry-none-8DBF9A?style=flat-square)
![offline](https://img.shields.io/badge/works-offline-8DBF9A?style=flat-square)
![undo](https://img.shields.io/badge/fixes-with%20undo-DF8CA3?style=flat-square)

[**Install**](#-install) · [Download](../../releases/latest) · [Features](#-features) · [How it works](#-how-it-works) · [Keys](#%EF%B8%8F-keys) · [Watcher](#-the-watcher) · [Checks](#-everything-it-checks) · [Privacy](#-privacy)

<img src="docs/screens/dashboard.svg" alt="The Dashboard" width="100%">

</div>

```powershell
scoop install https://github.com/Brave-Ayaan/triage/releases/latest/download/triage.json
triage
```

Press `s` to scan. It changes nothing. No [Scoop](https://scoop.sh)? [Download the exe](#-install) instead.

---

## 🩺 Why Triage?

Most "PC optimizers" sell you a scary number and a big green button. Triage does the opposite: it shows its evidence, says how sure it is, and proves whether a fix helped.

| | Typical cleaner | **Triage** |
|---|:---:|:---:|
| Explains *why* something is slow, with sources | ❌ | ✅ |
| Shows exactly what will change before changing it | ⚠️ | ✅ |
| Undo for settings and cleaned files ([exceptions](#%EF%B8%8F-undo)) | ❌ | ✅ |
| Measures before **and** after | ❌ | ✅ |
| "RAM boosters" and registry cleaning | ✅ 😬 | ❌ never |
| Runs in the background | always | only if you turn the watcher on |
| Telemetry, account, upsells | often | none |
| Size | hundreds of MB | **one 7 MB exe** |

---

## ✨ Features

<table>
<tr>
<td width="50%" valign="top">

### 🔬 X-RAY
The PC drawn as an x-ray of an open laptop. Every core, the GPU's engines, VRAM, heat pipes, the fan, RAM, SSD and Wi-Fi show what they're doing **right now**. Dots on the traces move at the real data rate and watts, and a selected app lights up the parts it uses. Press `h` for a heat map, or `x` for **3D**.

</td>
<td width="50%"><img src="docs/screens/xray.svg" alt="X-RAY"></td>
</tr>
<tr>
<td><img src="docs/screens/report-card.svg" alt="Report card"></td>
<td valign="top">

### 📋 Doctor
A full scan reads settings and hardware, then watches the PC for 60 seconds. It **changes nothing**. You get a report card with a health score, one tile per area, and findings in plain words, each with evidence, a source and how much it matters.

</td>
</tr>
<tr>
<td valign="top">

### 🧭 Investigate
Watches everything that runs and follows wasted work to its **exact cause**: the line in a settings file, the line of a script, the function, the scheduled task. Change the value after a preview, measure again, or undo.

</td>
<td><img src="docs/screens/investigate-result.svg" alt="Investigate"></td>
</tr>
<tr>
<td><img src="docs/screens/bottleneck.svg" alt="Bottleneck finder"></td>
<td valign="top">

### 🎮 Bottleneck finder
Start it, switch to your game and play for a minute. It tells you, second by second, whether the **GPU, CPU, heat, power, video memory or a frame limit** is setting the pace.

</td>
</tr>
<tr>
<td valign="top">

### 🧹 Cleaner
Temp files, caches, developer junk (`target\`, `node_modules`, package caches), old installers and duplicates. Every item says what it is and what happens if it goes. Everything moves to an **undo area for 7 days**.

</td>
<td><img src="docs/screens/cleaner.svg" alt="Cleaner"></td>
</tr>
<tr>
<td><img src="docs/screens/monitor.svg" alt="Monitor mode"></td>
<td valign="top">

### 💓 Monitor mode
Press `m` for the whole PC as a hospital patient monitor: the CPU as a pulse, the GPU as a breath, big readouts for memory, temperature, watts and fan, and alarms when something crosses its limit.

</td>
</tr>
<tr>
<td valign="top">

### 🏁 Triage Mark
A deep benchmark: CPU path tracer, compression, memory with a map of the caches, the drive, and **Direct3D 12** compute. Every result is checked, not just timed, and your scores are kept over time.

</td>
<td><img src="docs/screens/mark.svg" alt="Triage Mark"></td>
</tr>
<tr>
<td><img src="docs/screens/battery-sleep.svg" alt="Battery and sleep"></td>
<td valign="top">

### 🔋 Battery & sleep
A day or a week of battery, coloured by the apps that used it, every sleep with what woke the PC, and an estimate of when the battery wears to 80%.

</td>
</tr>
</table>

<details>
<summary><b>…and more</b> (click to expand)</summary>

| | |
|---|---|
| 🕵️ **Process detective** (`i`) | who started a program and why it runs, its signature, files, connections, and how to stop it for good |
| 🧠 **Honest "free up RAM"** (`R`) | asks apps to close the way their X button does, so they can ask to save, then shows what was really freed |
| 🎬 **Scenes** (`M`) | Game, Battery, Quiet or your own: settings that change together after a preview, and go back in one step |
| 🧪 **Stress lab** (`T`) | load on purpose, with every result checked; stops itself near a temperature limit |
| 💡 **Explain my PC** (`L`) | a tour of your own hardware in plain words |
| 💸 **Electricity cost** | what the PC and each app cost per hour, day and month |
| 💾 **Where did my space go?** | which folders grew since last week, as a map of the changes |
| 📏 **Healthy baseline** | `triage baseline save` now, `triage baseline diff` when it feels slow |
| 🌡️ **Dust detector** | notices when the PC runs hotter than it used to at the same load |
| 🧩 **Custom layouts** (`e`) | drag and resize panels, add widgets, save layouts |
| 🎨 **Themes** | zinc, light, your terminal's colours, or your own |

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

---

## 🔁 How it works

```mermaid
flowchart LR
    A([🔍 Scan<br/>read + watch 60 s]) --> B[📋 Report card<br/>health score]
    B --> C[🩺 Findings<br/>evidence + source]
    C --> D{Fix?}
    D -->|one-click| E[👀 Preview<br/>every change]
    D -->|guided| G[📝 Steps you do]
    D -->|info| H[💬 Just explained]
    E --> F[✅ Apply]
    F --> I[📈 Measure again]
    F -.->|any time| J[↩️ Undo]
```

Every fix goes through the **same** preview → apply → undo engine. Cleaned files go to an undo area first, and every setting change records the old value. `U` lists everything Triage has ever changed.

---

## ⚡ Tiny and fast

```mermaid
xychart-beta
    title "Measured vs. goal (lower is better)"
    x-axis ["Exe size (MB)", "Memory on Dashboard (MB)", "Watcher memory (MB)"]
    y-axis "MB" 0 --> 22
    bar [10, 20, 6]
    bar [7.0, 9.8, 4.5]
```

| | Goal | Measured |
|---|---|---|
| 📦 Size of the exe | under 10 MB | **7.0 MB** |
| 🚀 Start to first frame | under 150 ms | **~110 ms** |
| 🧠 Memory on the Dashboard | under 20 MB | **9.8 MB** |
| 🔬 CPU on X-RAY, animating | under 1% | **0.18%** |
| 👁️ Watcher, over 10 minutes | under 0.1% CPU · 6 MB | **0.006% · 4.5 MB** |

<sub>Measured on a 24-core laptop with Windows 11. Details and method in <a href="PERF.md">PERF.md</a>.</sub>

---

## 📥 Install

With [Scoop](https://scoop.sh):

```powershell
scoop install https://github.com/Brave-Ayaan/triage/releases/latest/download/triage.json
```

Then run `triage`, best in Windows Terminal.

To update, close Triage and run:

```powershell
triage update
```

It runs `scoop update triage` in a new window, which checks the checksum. If the watcher is on, it stops for the update and
starts again with the same rules. From version 0.1.2 or older, run `triage watch off`, `scoop update triage` and `triage watch on` once instead (with `--fix` if you had that).

**Or by hand:**

1. Download `triage-x86_64.exe` (or `triage-aarch64.exe` for ARM) from [**Releases**](../../releases/latest).
2. Run it in a terminal (Windows Terminal is best). It's one file with no installer.

> [!NOTE]
> The exe is **not signed**, so SmartScreen may warn about it. Compare its checksum with `SHA256SUMS.txt` first:
> ```powershell
> Get-FileHash .\triage-x86_64.exe -Algorithm SHA256
> ```

**Build from source** with [Rust](https://rustup.rs) (MSVC toolchain, the Windows default):

```powershell
cargo build --release
.\target\release\triage.exe
```

> [!TIP]
> An empty file named `portable` next to the exe keeps settings and data in that folder.

---

## ⌨️ Keys

| Key | Does | Key | Does |
|:---:|---|:---:|---|
| `1`–`9`, `0` | switch screens | `s` | scan |
| `?` | every key | `I` | investigate |
| `B` | bottleneck finder | `m` | monitor mode |
| `M` | scenes | `R` | free up memory |
| `T` | stress lab | `L` | explain my PC |
| `W` | watcher | `e` | edit layout |
| `h` / `x` | heat map / 2D or 3D (on X-RAY) | `u` / `U` | undo last / all changes |

The mouse works too.

<details>
<summary><b>Command line</b></summary>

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
triage lag                                   what happened in the last 30 seconds
triage --help
```

Exit codes: `0` fine · `1` something worth fixing · `2` wrong command · `3` failed · `4` not confirmed.

</details>

---

## 👁️ The watcher

The **only** part of Triage that runs in the background, and it's **off until you turn it on**.

```mermaid
stateDiagram-v2
    direction LR
    [*] --> Off
    Off --> TellMe: triage watch on
    TellMe --> Fix: you allow it per rule
    Fix --> TellMe
    TellMe --> Off: triage watch off
    note right of Fix
        only safe, reversible fixes:
        refresh rate · power mode ·
        your scene · a game's GPU
    end note
```

- **Every rule** is *off*, *tell me* or *fix*. All of them only tell until you say otherwise.
- **It never** closes programs, deletes or edits files, or does anything that needs administrator rights, whatever the settings say.
- **During games** it stays quiet: at most 3 notifications in 10 minutes, and none while something is fullscreen.
- **Light:** 4.5 MB and 0.006% CPU. `triage watch off` removes it completely.

---

## 🛡️ What it never does

> [!IMPORTANT]
> - No registry "cleaning", no RAM boosters, no "optimising" without a documented effect
> - Never turns off or weakens Windows security, and never installs drivers
> - No service, no telemetry, no account
> - Never changes anything before showing you exactly what, and asking (except watcher rules *you* set to *fix*)

## 🔒 Privacy

Everything stays on your PC. Triage uses the network only for the two checks marked **[online]**, when you start them (DNS speed and connection delay), and an investigation can ask Microsoft's symbol server for function names, only when you tick that. Reports leave out the computer name, user name, serial numbers and addresses unless you ask for them.

## ↩️ Undo

- **Settings:** the old value is saved before every change. `u` undoes the last fix, `U` lists every change ever made.
- **Files:** cleaned files move to an undo area on the same drive for 7 days.
- **Can't be undone:** emptying the Recycle Bin, and Windows' own cleanup of old updates and Delivery Optimization files. The preview says so.

## 🗑️ Remove it

`triage uninstall`, or Settings → *Remove everything*. It deletes the settings, the data, the undo areas, the reminder task and the watcher. Then run `scoop uninstall triage`, or delete the exe.

---

## 📚 Everything it checks

Details, reasons and sources are in [CHECKS.md](CHECKS.md). What Triage Mark measures is in [docs/MARK.md](docs/MARK.md).

<details>
<summary><b>Full list of checks and cleaner rules</b></summary>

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

### Left out on purpose

- **Diagnostic data and activity history** have no documented switch for one user, only company policies. Those make
  Settings say that an organisation manages your PC. You find both in Settings, Privacy & security.

---

## ⚠️ Honest limits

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

---

## 🤝 Contributing

New checks are welcome. Each needs a primary source and tests; see [CONTRIBUTING.md](CONTRIBUTING.md).

## 📄 License

[MIT](LICENSE)

<div align="center">
<sub>Built with Rust and <a href="https://ratatui.rs">ratatui</a>. Made with care, not with telemetry.</sub>
</div>
