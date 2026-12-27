# Checks and cleaner rules

This file is generated from the code by `cargo test`. Set `TRIAGE_UPDATE=1` to write it again.

**70 checks** in 9 areas and **35 cleaner rules**. Reading never changes anything. Every fix shows its
old and new value first, except in watcher rules you set to "fix". All of them are written to the changes log and
can be undone with `u` or `triage undo`. The deep benchmark, Triage Mark, is described in [docs/MARK.md](docs/MARK.md).

## Bottleneck finder

`B` in the app, or `triage bottleneck`. Not part of a scan: it runs for a minute when you start it, best while a
game runs, and only reads. Each second it compares the load of the graphics card, the busiest core, the clocks,
the graphics memory and NVIDIA's own reasons for a lower speed, and names what was the limit most of the time.
The limits it uses are Triage's own rules of thumb. The busiest core is an estimate: Windows only says where
it prefers to run a thread. It does not measure frame times, and never says how many frames a change brings.
[Source](https://github.com/NVIDIA/go-nvml/blob/main/gen/nvml/nvml.h)

## Investigation

`I` in the app, or `triage investigate`. Not part of a scan: it watches every program for 1, 2 or 5 minutes, or until you
stop it, ranks what wastes work, and follows it to its cause. It knows no program by name: it finds what a program does,
then looks for the number, script line or function that explains it. It only reads. No fix happens without a preview.

**What it measures.** Several times a second: processor time, wakeups, memory, handles, threads, drive, network
connections and graphics of every process, from
[NtQuerySystemInformation](https://learn.microsoft.com/en-us/windows/win32/api/winternl/nf-winternl-ntquerysysteminformation)
and Windows' performance counters. Once: whether Windows
[slows a program down to save power](https://learn.microsoft.com/en-us/windows/win32/api/processthreadsapi/ns-processthreadsapi-process_power_throttling_state),
[tasks that repeat](https://learn.microsoft.com/en-us/windows/win32/taskschd/repetitionpattern), services, WMI
subscriptions, open sound streams, power requests and the
[system timer](https://learn.microsoft.com/en-us/windows/win32/api/timeapi/nf-timeapi-timebeginperiod).
A steady rhythm is found by comparing the activity with itself, shifted in time.

**How it finds the cause.** Each step only counts as far as the evidence goes:

| It leads to | How | Needs |
|---|---|---|
| process and thread | measured | |
| a line of a settings file | the files the program uses are read (YAML, JSON, TOML, INI, XML, properties, Lua, CSS). A number whose name is about time, and which in ms, s or Hz equals the measured rhythm, is a match | |
| a line of a script | the script on the command line is searched for waits and timers with the measured time | |
| a function | [samples of the processor](https://learn.microsoft.com/en-us/windows/win32/etw/sampledprofile) and [who woke whom](https://learn.microsoft.com/en-us/windows/win32/etw/cswitch), with their [call stacks](https://learn.microsoft.com/en-us/windows/win32/etw/stackwalk-event) | deep trace |
| a file and line of code | debug information on this PC: [PDB files](https://learn.microsoft.com/en-us/windows/win32/api/dbghelp/nf-dbghelp-symgetlinefromaddrw64), DWARF inside the exe, and [portable PDBs](https://github.com/dotnet/runtime/blob/main/docs/design/specs/PortablePdb-Metadata.md) with the [method names](https://learn.microsoft.com/en-us/dotnet/framework/performance/method-etw-events) of .NET | deep trace, or a thread that starts there |
| which file was read or written | [file events](https://learn.microsoft.com/en-us/windows/win32/etw/fileio-readwrite) | deep trace |

Without debug information it stops at the module and offset, and says so.

**How sure it is.** *certain*: measured or read all the way, such as a function from call stacks, or a number that fits
exactly in a file the program was seen to read. *likely*: a close fit, but nobody saw the file being read. *possible*: one
of several things that would explain it.

**The deep trace** asks for an administrator once. It records Windows' own events into two files of at most 512 and 128 MB,
keeps the newest, reads them after the recording, and deletes them. Stopping or closing Triage ends it at once.

**[online]**, off unless you tick it: names of functions in Windows' own modules come from
[Microsoft's symbol server](https://learn.microsoft.com/en-us/windows-hardware/drivers/debugger/microsoft-public-symbols).
It is told the file name and build number of a module that came from Microsoft, never anything from inside a file. The names
are kept in Triage's own data folder. One investigation downloads at most 600 MB.

**What it can change.** One number in one line of a settings file, and only in a plain-text settings file inside your user
folder that no program has open for writing. Undo writes the old line back, byte for byte. It never touches programs,
scripts, source code, password files or folders with credentials. Tasks and programs that start with Windows are switched
the way the Startup screen does it. Power throttling is only given back where Triage took it away.

Watts are estimates: the measured power, split by the share of the work. A rewritten file counts with its whole size.

## The watcher

`W` in the app, or `triage watch`. Off until you turn it on. These are the rules it looks at, every 10 seconds, or
every 30 on battery. The limits are Triage's own. Rules marked "can fix" may put a setting back by themselves once
you set them to "fix"; all others only tell.

- **Refresh rate drops** (can fix): plugged in, and a screen runs below the rate you or your scene chose
- **Power mode or plan changes** (can fix): it is no longer what you, your scene or Triage set last
- **A scene comes undone** (can fix): another program changed a setting of the scene that is on
- **A game on the slow graphics** (can fix): a game from your list draws on the built-in graphics of a PC with two chips
- **An exempt program is slowed**: a program you exempted from power throttling runs in efficiency mode. Only tells: the fix needs an administrator
- **The processor is held back**: busy, plugged in, and firmware keeps the processor below full speed for 3 minutes, where Windows says so
- **High temperature** (can fix): 3 minutes at 90 °C (PC), 85 °C (graphics card) or 78 °C (drive). A fix lowers the power mode until it is cool
- **A busy background program**: a program that is not in front keeps the processor busy for the time set in Settings
- **A program that keeps growing**: memory (by 300 MB and 30%) or handles (by 3000 and half) of a program rise for an hour without coming back
- **A drive is nearly full**: the same limits as the Free space check
- **Something new at startup**: a program, service or task that starts with Windows was added
- **Display driver crash**: Windows wrote down that the display driver stopped (event 4101)
- **Battery drain while idle**: over 3% an hour asleep, or over 15% an hour while nobody uses the PC and no film runs (our own limits)
- **Graphics memory runs over**: a listed game filled the card's memory and borrows from the PC
- **A pinned finding is back**: a finding of Investigate you pinned costs as much as it did then

## Health score

100, minus 15 for every problem and 8 for everything worth fixing, never below 0. Tips do not count.

## CPU

### Background CPU hogs

`background_hogs` · full scan only

Programs that kept the processor busy during the watch while you were not using them.

- **Why it matters:** Work you did not ask for takes processor time from what you are doing, and costs battery and fan noise.
- **Fix and undo:** Guided: wait for it to finish, restart it, or stop it from starting with Windows.
- **Source:** <https://learn.microsoft.com/windows-server/administration/performance-tuning/>

### Background CPU tax

`background_tax` · full scan only

How much of the processor went to programs that have no window and that you did not start, sorted by what they are for. The desktop itself, idle time and Triage do not count. The kind comes from the program's name, so it can be wrong for programs Triage does not know.

- **Why it matters:** Many small helpers together cost speed, battery and fan noise, although none of them stands out alone.
- **Fix and undo:** Guided: where each kind can be switched off. Security programs are only explained, never changed.
- **Source:** <https://learn.microsoft.com/windows/win32/perfctrs/about-performance-counters>

### Fast and slow cores

`core_types` · full scan only

On processors with fast (P) and slow (E) cores: where the programs you use ran. Windows only tells which core it prefers for each thread, so this is an estimate.

- **Why it matters:** A heavy program on the slow cores takes longer, although the fast ones are free.
- **Fix and undo:** One click: tells Windows not to slow this program down to save power. Windows mostly does that on battery, so when plugged in it may change nothing. Undo gives the choice back to Windows.
- **Source:** <https://learn.microsoft.com/windows/win32/procthread/quality-of-service>

### Efficiency mode

`efficiency_mode` · full scan only

Programs Windows runs in efficiency mode (slower, on the small cores).

- **Why it matters:** It saves power for background work, but makes a program you care about slow.
- **Fix and undo:** One click: tells Windows never to slow this program down to save power (powercfg /powerthrottling). Undo gives the choice back to Windows. It does not help when the program asked for efficiency mode itself, or Task Manager set it. When the program is still slow afterwards, the steps for that follow.
- **Source:** <https://learn.microsoft.com/windows/win32/procthread/quality-of-service>

### Driver interrupts

`interrupts` · full scan only

How much processor time goes to hardware interrupts and drivers. Windows only names the driver in a recorded trace.

- **Why it matters:** A misbehaving driver interrupts everything else, which shows up as stutter and crackling sound.
- **Fix and undo:** Guided: newer drivers, unplugging devices, or a trace that names the driver.
- **Source:** <https://learn.microsoft.com/windows-hardware/test/wpt/cpu-analysis>

### Pending restart

`pending_update`

Whether Windows waits for a restart to finish installing.

- **Why it matters:** Until then the update is not active, and Windows cannot install some others. Over long uptimes small memory leaks add up.
- **Fix and undo:** Guided: restart the PC.
- **Source:** <https://learn.microsoft.com/windows/deployment/update/how-windows-update-works>

### Power plan and mode

`power_mode`

The Windows power plan and power mode for the current power source.

- **Why it matters:** In a power-saving mode the processor speeds up less readily, even when the PC is plugged in.
- **Fix and undo:** One click: switches to Balanced. Undo puts the old plan or mode back.
- **Source:** <https://support.microsoft.com/windows/change-the-power-mode-for-your-windows-pc-c2aff038-22c9-f46d-5ca0-78696fdf2de8>

### Hidden processor settings

`processor_settings`

Settings of the active power plan that Windows does not show: boost mode, highest and lowest speed, highest clock, cores that stay awake, and the energy preference, for mains and battery.

- **Why it matters:** Without boost, or with a highest speed below 100%, the processor never reaches the speed you paid for. Tuning programs and old guides like to change these and leave them behind.
- **Fix and undo:** One click: allows boost and full speed again while plugged in. Undo puts the exact old numbers back. On battery nothing is changed.
- **Source:** <https://learn.microsoft.com/windows-hardware/customize/power-settings/options-for-perf-state-engine-perfboostmode>

### Throttle detective

`throttling` · full scan only

Whether the processor was held below its normal speed while it worked, for how long, and why. Where the reason comes from: a limit is Windows' "% Performance Limit" counter below 97% on any processor. It counts as heat when a Windows thermal zone names heat as its reason (bit 1) or the PC reports 90 °C or more, and as power when the zone names current (bit 2). A limit without heat also counts as power: that part is an estimate, because Microsoft does not say what the bits of "Performance Limit Flags" mean, so Triage shows them as they are. A power saving plan or mode, or a hidden Windows limit, is named first. Event 37 in the System log shows limits set by the PC's firmware.

- **Why it matters:** A chip that is too hot or short of power slows itself down, so heavy work takes longer.
- **Fix and undo:** Guided: cooling, charger, or the Windows setting that causes it.
- **Source:** <https://learn.microsoft.com/windows-hardware/design/device-experiences/thermal-policy>

### Timer hogs

`timer_hogs` · full scan only

Whether a program made the system timer tick faster than normal during the watch. Everybody may read the speed. Which program asked is only in Windows' energy report, which needs administrator rights and 10 seconds, so Triage makes it when you press A.

- **Why it matters:** A fast timer wakes the processor up to 2,000 times a second instead of 64, so it rests less and the battery empties faster. Video, sound and games need it while they run.
- **Fix and undo:** nothing to change, for your information only
- **Source:** <https://learn.microsoft.com/windows-hardware/design/device-experiences/powercfg-command-line-options>

## GPU

### Graphics card per app

`app_preference`

Which graphics chip demanding programs use, on PCs that have two.

- **Why it matters:** A game usually runs several times slower on the small built-in graphics than on the dedicated card.
- **Fix and undo:** One click: tells Windows to use the high-performance card for the program. Undo restores the old choice.
- **Source:** <https://support.microsoft.com/windows/system-display-settings-in-windows-37f0e05e-98a9-474c-317a-e85422daa8bb>

### Background graphics use

`background_gpu` · full scan only

Programs without a window that used the graphics card during the watch: overlays, wallpapers, recorders.

- **Why it matters:** They take graphics power from games. On a laptop they can also keep the dedicated card awake, which costs battery.
- **Fix and undo:** Guided: close the program or turn off its overlay.
- **Source:** <https://devblogs.microsoft.com/directx/gpus-in-the-task-manager/>

### Graphics driver age

`driver_age`

How old each graphics driver is.

- **Why it matters:** New drivers fix crashes and often make new games faster. Old ones are rarely a problem for everything else.
- **Fix and undo:** Guided: opens the maker's official download page.
- **Source:** <https://learn.microsoft.com/windows-hardware/drivers/dashboard/understanding-windows-update-automatic-and-optional-rules-for-driver-distribution>

### Display driver crashes

`driver_crashes`

How often the display driver stopped responding (event 4101), or caused a blue screen, in the last 30 days, before and after the driver was last changed.

- **Why it matters:** Each time the picture freezes for a few seconds, and games and drawing programs can close.
- **Fix and undo:** Guided: the usual causes, and the card maker's driver page. Triage never installs drivers.
- **Source:** <https://learn.microsoft.com/windows-hardware/drivers/display/timeout-detection-and-recovery>

### Background game recording

`game_dvr`

Whether Windows keeps recording your games in the background, so you can save the last minutes.

- **Why it matters:** While you play, it costs graphics power and writes to the drive all the time.
- **Fix and undo:** One click: turns background recording off. Undo turns it on again.
- **Source:** <https://support.microsoft.com/windows/record-game-clips-on-your-windows-device-2f477001-54d4-1276-9144-b0416a307f3c>

### Game Mode

`game_mode`

Windows gives the game in front priority and holds back updates while you play.

- **Why it matters:** With it off, background work can cause stutter during games.
- **Fix and undo:** One click, optional. Undo puts the old value back.
- **Source:** <https://support.xbox.com/help/games-apps/game-setup-and-play/use-game-mode-gaming-on-pc>

### GPU scheduling

`gpu_scheduling`

Hardware-accelerated GPU scheduling, a Windows option that lets a processor on the card plan its own work.

- **Why it matters:** It can lower delay a little and is required for NVIDIA's frame generation. Some older drivers are more stable without it.
- **Fix and undo:** One click, optional. Needs admin and a restart. Undo restores the old value.
- **Source:** <https://devblogs.microsoft.com/directx/hardware-accelerated-gpu-scheduling/>

### Game overlays

`overlays`

Running programs that can draw over games: chat, launchers, recorders and tuning tools. Triage sees that a program runs, not whether its overlay is switched on, and it can only measure the program itself, not what the overlay costs inside a game.

- **Why it matters:** Most overlays hook into the game's picture. Several at once can cost frames, cause stutter or crash games.
- **Fix and undo:** One click: turns off Windows' own game captures (Game DVR). Undo puts it back. Others are guided.
- **Source:** <https://support.microsoft.com/windows/record-game-clips-on-your-windows-device-2f477001-54d4-1276-9144-b0416a307f3c>

### PCI Express link

`pcie_link` · full scan only

Whether the graphics card and NVMe drives use the full speed and all lanes of their connection. Only judged while the device works, because an idle link slows down on purpose. NVIDIA's driver reports the link as it is now. For NVMe drives Windows gives the link it saw when the drive started, and with several drives none is judged. Other graphics cards are not judged: many have a bridge of their own that hides the slot.

- **Why it matters:** On fewer or slower lanes, new pictures, textures and files take longer to arrive.
- **Fix and undo:** Guided: seat the card or drive again, or set the slot in the firmware. On laptops the wiring is fixed.
- **Source:** <https://learn.microsoft.com/windows-hardware/drivers/ddi/ntddk/ns-ntddk-_pci_express_link_capabilities_register>

### Display refresh rate

`refresh_rate`

Whether each display runs at the highest refresh rate it supports.

- **Why it matters:** Below its highest rate a display redraws less often than it could, so motion and scrolling look less smooth.
- **Fix and undo:** One click: switches to the highest rate at the current resolution. Undo switches back.
- **Source:** <https://support.microsoft.com/windows/change-the-refresh-rate-on-your-monitor-in-windows-c8ea729e-0678-015c-c415-f806f04aae5a>

### Stuck graphics clocks

`stuck_clocks` · full scan only

Whether the graphics card stayed slow while it worked, or never rested because an idle program keeps memory on it. NVIDIA's driver reports a performance state from 0 (fastest) to 15. For other cards the clock speed decides, compared with the highest one the driver names.

- **Why it matters:** A card stuck in a slow state wastes the speed you paid for. One that never rests wastes battery and makes heat.
- **Fix and undo:** Guided: power mode, the PC maker's mode, or the program that keeps the card awake.
- **Source:** <https://github.com/NVIDIA/go-nvml/blob/main/gen/nvml/nvml.h>

### Graphics throttling

`throttle_reasons` · full scan only

Why an NVIDIA card held its speed back while it was working, as reported by its driver.

- **Why it matters:** Heat or a weak power supply makes the card run slower than it can.
- **Fix and undo:** Guided: cooling, charger and power cables.
- **Source:** <https://github.com/NVIDIA/go-nvml/blob/main/gen/nvml/nvml.h>

### Graphics memory

`vram_pressure` · full scan only

Whether the memory of the graphics card was full, so programs had to use the PC's slower memory instead.

- **Why it matters:** What does not fit travels over the PCI Express link again and again. That is a common cause of stutter.
- **Fix and undo:** Guided: lower texture settings, or close what else uses the card.
- **Source:** <https://learn.microsoft.com/windows/win32/direct3d12/residency>

## MEMORY

### Why RAM boosters don't help

`boosters`

Apps that promise to "free" memory push programs' data out of it.

- **Why it matters:** The number looks better for a moment, then programs need the data again and some of it has to be read back from the drive, which often makes the PC slower. Windows already uses free memory as a cache and gives it back the instant a program needs it.
- **Fix and undo:** nothing to change, for your information only
- **Source:** <https://learn.microsoft.com/windows/win32/memory/working-set>

### Dual channel

`dual_channel`

Whether the memory sticks can work as a pair, from the slots they are in.

- **Why it matters:** Two sticks can move twice as much data at once as one. It matters most with built-in graphics.
- **Fix and undo:** Guided: add or move a memory stick.
- **Source:** <https://learn.microsoft.com/windows/win32/cimwin32prov/win32-physicalmemory>

### Memory growth

`growth` · full scan only

Programs whose memory kept growing during the watch.

- **Why it matters:** A program that never gives memory back (a leak) fills it up over hours, until everything slows down.
- **Fix and undo:** Guided: restart the program and look for an update.
- **Source:** <https://learn.microsoft.com/windows/win32/win7appqual/preventing-memory-leaks-in-windows-applications>

### Page file

`page_file`

The file Windows uses when memory is full: whether it exists, and which drive it is on.

- **Why it matters:** Without one, programs crash when memory runs out. On a hard drive, it is very slow.
- **Fix and undo:** Guided: the Windows setting that manages it automatically.
- **Source:** <https://learn.microsoft.com/troubleshoot/windows-client/performance/introduction-to-the-page-file>

### Memory pressure

`pressure`

Whether programs ask for more memory than the PC has.

- **Why it matters:** When memory runs out, Windows moves data to the drive and back, which is hundreds of times slower.
- **Fix and undo:** Guided: close what is not needed, or add memory.
- **Source:** <https://learn.microsoft.com/troubleshoot/windows-client/performance/introduction-to-the-page-file>

### RAM speed

`rated_speed`

Whether the memory runs at the speed it is rated for.

- **Why it matters:** Memory-heavy work (compiling, games, big browsers) waits on RAM. Typical gain at the rated speed: 5-10%. (estimate)
- **Fix and undo:** Guided: a BIOS setting called XMP or EXPO.
- **Source:** <https://learn.microsoft.com/windows/win32/cimwin32prov/win32-physicalmemory>

### What uses memory

`usage`

The programs that hold the most memory.

- **Why it matters:** Used memory is not bad in itself. It only slows the PC down when there is none left.
- **Fix and undo:** nothing to change, for your information only
- **Source:** <https://learn.microsoft.com/windows/win32/memory/working-set>

## STORAGE

### Files that can go

`cleanable`

Temporary files, caches and leftovers the Cleaner found.

- **Why it matters:** They do not slow a PC down by themselves, but on a full drive the space matters.
- **Fix and undo:** Guided: opens the Cleaner, which shows everything first.
- **Source:** <https://support.microsoft.com/windows/free-up-drive-space-in-windows-85529ccb-c365-490d-b548-831022bc9b32>

### Background disk use

`disk_hogs` · full scan only

Programs without a window that read or wrote a lot during the watch, and how busy the drive was.

- **Why it matters:** Everything else has to wait for the drive, most of all on hard drives.
- **Fix and undo:** Guided: let it finish, restart it, or pause its sync.
- **Source:** <https://learn.microsoft.com/windows-server/administration/performance-tuning/>

### Free space

`free_space`

How full each drive is.

- **Why it matters:** SSDs need free space to write quickly, and Windows needs some for updates and the page file.
- **Fix and undo:** Guided: clean up, move large files, uninstall what you no longer use.
- **Source:** <https://support.microsoft.com/windows/free-up-drive-space-in-windows-85529ccb-c365-490d-b548-831022bc9b32>

### Drive health

`ssd_health`

Wear and warnings reported by the drive itself.

- **Why it matters:** A worn drive gets slow, and a failing one loses your files.
- **Fix and undo:** Guided: back up, then replace the drive.
- **Source:** <https://nvmexpress.org/specifications/>

### TRIM

`trim`

Whether Windows tells the SSD which blocks are free.

- **Why it matters:** Without TRIM an SSD gets slower the more you write.
- **Fix and undo:** Guided: the command that turns it back on.
- **Source:** <https://learn.microsoft.com/windows-server/administration/windows-commands/fsutil-behavior>

### Windows on a hard drive

`windows_on_hdd`

Whether Windows itself is on an SSD.

- **Why it matters:** A hard drive has moving parts and is many times slower for the small reads Windows does all day.
- **Fix and undo:** Guided: moving Windows to an SSD.
- **Source:** <https://learn.microsoft.com/windows-server/storage/storage-spaces/understand-the-cache>

## THERMALS & POWER

### Display on battery

`battery_refresh`

The refresh rate while running on battery.

- **Why it matters:** A lower rate saves power; a higher one looks smoother. Neither is wrong.
- **Fix and undo:** One click, optional: switches to the highest rate. Undo switches back.
- **Source:** <https://support.microsoft.com/windows/change-the-refresh-rate-on-your-monitor-in-windows-c8ea729e-0678-015c-c415-f806f04aae5a>

### Charging

`charge_rate`

Whether the battery really charges while plugged in, and how fast.

- **Why it matters:** A charger that is too weak drains the battery under load and makes the laptop slow itself down.
- **Fix and undo:** Guided: the right charger.
- **Source:** <https://learn.microsoft.com/windows/win32/power/battery-status-str>

### Dust detector

`dust`

Compares how hot the PC gets during the benchmark with your first runs. The work is the same every time, and only runs with the same power source, power mode and starting temperature count.

- **Why it matters:** Dust in the vents, dried thermal paste or a weak fan come slowly, so nobody notices. The PC gets hotter and slower at the same work.
- **Fix and undo:** Guided: how to clean the vents and fans.
- **Source:** <https://www.intel.com/content/www/us/en/support/articles/000005791.html>

### Sustained heat

`sustained_heat` · full scan only

Whether the PC stayed hot for a good part of the watch. The CPU throttling check looks at speed limits.

- **Why it matters:** Short peaks are normal. Staying hot means the cooling cannot keep up.
- **Fix and undo:** Guided: air vents, fans and dust.
- **Source:** <https://learn.microsoft.com/windows-hardware/drivers/kernel/passive-and-active-cooling-modes>

### Temperatures

`temperatures`

The temperatures that drives, the graphics card and the PC's own sensor report.

- **Why it matters:** Hot parts slow themselves down and wear out sooner.
- **Fix and undo:** Guided: air vents, fans and dust.
- **Source:** <https://learn.microsoft.com/windows-hardware/design/device-experiences/design-guide>

### PC maker's performance modes

`vendor_modes`

Many laptops have their own quiet, balanced and performance modes, besides the Windows one.

- **Why it matters:** The maker's mode decides how much power and fan speed the laptop allows, which can matter more than the Windows setting.
- **Fix and undo:** Guided: the PC maker's own app.
- **Source:** <https://support.microsoft.com/windows/change-the-power-mode-for-your-windows-pc-c2aff038-22c9-f46d-5ca0-78696fdf2de8>

## STARTUP & BOOT

### Boot time

`boot_time`

How long the last start took until the desktop appeared, from Windows' own boot log.

- **Why it matters:** Slow drivers and services add to the time you wait for the desktop. Startup programs keep the PC busy after that.
- **Fix and undo:** Guided: turn off startup programs you do not need.
- **Source:** <https://learn.microsoft.com/archive/blogs/markrenoden/windows-enterprise-client-boot-and-logon-optimization-part-10-boot-phase-post>

### Fast Startup

`fast_startup`

Shut down saves part of Windows to the drive, so the next start is quicker.

- **Why it matters:** It helps on hard drives. On SSDs the gain is usually small, and because Windows never fully restarts, it can keep driver problems alive and block dual-boot drives.
- **Fix and undo:** One click, optional. Undo puts the old value back.
- **Source:** <https://learn.microsoft.com/troubleshoot/windows-client/setup-upgrade-and-drivers/updates-not-install-with-fast-startup>

### Preinstalled apps

`preinstalled`

Trials and extras that often come with a new PC, found by their names.

- **Why it matters:** Many start with Windows and show ads for paid versions.
- **Fix and undo:** Guided: opens Windows' list of installed apps. Triage never uninstalls anything itself.
- **Source:** <https://support.microsoft.com/windows/uninstall-or-remove-apps-and-programs-in-windows-4b55f974-2cc6-2d2b-d092-5905080eaf98>

### Startup programs

`startup_items`

Programs that start with Windows, and what each one cost at the last start.

- **Why it matters:** They compete for the processor and drive just when you want to begin working, and many stay in memory all day.
- **Fix and undo:** One click, optional: turns off the slowest ones. Undo turns them on again. Nothing is uninstalled.
- **Source:** <https://support.microsoft.com/windows/configure-startup-applications-in-windows-115a420a-0bff-4a6f-90e0-1934c844e473>

### Unused apps

`unused_apps`

Large apps that were not started from the Start menu, the taskbar or the desktop for half a year.

- **Why it matters:** They take space, and some keep updaters running.
- **Fix and undo:** Guided: opens Windows' list of installed apps. Triage never uninstalls anything itself.
- **Source:** <https://support.microsoft.com/windows/uninstall-or-remove-apps-and-programs-in-windows-4b55f974-2cc6-2d2b-d092-5905080eaf98>

## NETWORK

### Network adapter power saving

`adapter_power`

Whether Windows may switch the network adapter off to save power.

- **Why it matters:** It is the default and usually fine. On some PCs it causes short drop-outs or extra delay.
- **Fix and undo:** One click, optional: keeps the adapter on. Needs admin and a restart. Undo restores the old value.
- **Source:** <https://learn.microsoft.com/troubleshoot/windows-client/networking/power-management-on-network-adapter>

### Background downloads

`bandwidth_hogs` · full scan only

Programs without a window that moved a lot of data over the network during the watch.

- **Why it matters:** They take bandwidth from calls, games and downloads.
- **Fix and undo:** Guided: pause its sync, or let it finish.
- **Source:** <https://learn.microsoft.com/windows/win32/api/iphlpapi/nf-iphlpapi-getextendedtcptable>

### DNS speed

`dns_speed` · [online]: uses the network, only when you start it

How fast names such as example.com turn into addresses, with your DNS server and well-known public ones.

- **Why it matters:** Every new site starts with a DNS lookup. It affects how quickly pages begin to load, not download speed.
- **Fix and undo:** One click, optional: switches this adapter to the fastest server. Needs admin. Undo puts the old servers back.
- **Source:** <https://learn.microsoft.com/windows/win32/api/netioapi/nf-netioapi-setinterfacednssettings>

### Connection delay

`latency` · [online]: uses the network, only when you start it

How long a round trip to a well-known server takes, and how steady it is.

- **Why it matters:** High or jumpy delay is what makes calls and games lag, even on a fast line.
- **Fix and undo:** Guided: how to tell whether it is the Wi-Fi, the router or the provider.
- **Source:** <https://www.itu.int/rec/T-REC-G.114>

### Link speed

`link_speed`

The speed the network adapter agreed on with the router.

- **Why it matters:** A damaged or old cable can make a fast adapter fall back to 100 Mbit/s.
- **Fix and undo:** Guided: another cable or port.
- **Source:** <https://learn.microsoft.com/windows/win32/api/netioapi/ns-netioapi-mib_if_row2>

## WINDOWS SETTINGS

### Advertising ID

`advertising_id`

A number Windows gives you, so apps can show ads based on what you do.

- **Why it matters:** It does not slow the PC down. It is a privacy choice.
- **Fix and undo:** One click, optional. Undo puts the old value back.
- **Source:** <https://support.microsoft.com/windows/general-privacy-settings-in-windows-7c7f6a09-cebd-5589-c376-7f505e5bf65a>

### Animation effects

`animations`

Fades and slides inside windows, menus and the Settings app.

- **Why it matters:** They cost almost no speed on a normal PC, but without them things appear at once.
- **Fix and undo:** One click, optional. Undo puts the old value back.
- **Source:** <https://support.microsoft.com/windows/make-windows-easier-to-see-c97c2b0d-cadb-93f0-5fd1-59ccfe19345d>

### Background apps

`background_apps`

Whether apps from the Store may run while you are not using them.

- **Why it matters:** Each one takes a little memory and battery.
- **Fix and undo:** One click, optional (Windows 10). On Windows 11 it is set per app, so it is guided.
- **Source:** <https://support.microsoft.com/windows/windows-background-apps-and-your-privacy-83f2de44-d2d9-2b29-4649-2afe0913360a>

### Feedback requests

`feedback_requests`

Windows sometimes asks what you think of it.

- **Why it matters:** It does not slow the PC down. It is one interruption less.
- **Fix and undo:** One click, optional. Undo puts the old value back.
- **Source:** <https://learn.microsoft.com/windows/privacy/manage-connections-from-windows-operating-system-components-to-microsoft-services>

### Inking and typing personalization

`inking_typing`

Windows collects words you type and write to build a dictionary of your own.

- **Why it matters:** It does not slow the PC down. It is a privacy choice.
- **Fix and undo:** One click, optional. Undo puts the old value back.
- **Source:** <https://learn.microsoft.com/windows/privacy/manage-connections-from-windows-operating-system-components-to-microsoft-services>

### Websites see your languages

`language_list`

Lets websites read your language list to show local content.

- **Why it matters:** It does not slow the PC down. It is a privacy choice.
- **Fix and undo:** One click, optional. Undo puts the old value back.
- **Source:** <https://learn.microsoft.com/windows/privacy/manage-connections-from-windows-operating-system-components-to-microsoft-services>

### App launch tracking

`launch_tracking`

Windows remembers which apps you open, to improve Start and search.

- **Why it matters:** It does not slow the PC down. It is a privacy choice.
- **Fix and undo:** One click, optional. Undo puts the old value back.
- **Source:** <https://learn.microsoft.com/windows/privacy/manage-connections-from-windows-operating-system-components-to-microsoft-services>

### Online speech recognition

`online_speech`

Sends your voice to Microsoft when you dictate or talk to apps that use it.

- **Why it matters:** It does not slow the PC down. It is a privacy choice.
- **Fix and undo:** One click, optional. Undo puts the old value back.
- **Source:** <https://learn.microsoft.com/windows/privacy/manage-connections-from-windows-operating-system-components-to-microsoft-services>

### Search indexing

`search_indexing`

How much of the PC Windows search keeps an index of.

- **Why it matters:** "Enhanced" indexes every file on the PC, which keeps the drive and processor busy after big changes.
- **Fix and undo:** Guided: Windows search settings.
- **Source:** <https://support.microsoft.com/windows/search-indexing-in-windows-da061c83-af6b-095c-0f7a-4dfecda4d15a>

### Storage Sense

`storage_sense`

Windows' own cleaner: removes temporary files, and after a while old Recycle Bin items, when the drive gets full.

- **Why it matters:** It keeps the drive from filling up without you thinking about it.
- **Fix and undo:** One click, optional. Undo puts the old value back.
- **Source:** <https://support.microsoft.com/windows/manage-drive-space-with-storage-sense-654f6ada-7bfc-45e5-966b-e24aded96ad5>

### Suggestions and tips

`suggested_content`

Suggested apps in Start on Windows 10, and tips and offers in Windows and its settings.

- **Why it matters:** Fewer interruptions. It does not make the PC faster.
- **Fix and undo:** One click, optional. Undo puts the old value back.
- **Source:** <https://learn.microsoft.com/windows/privacy/manage-connections-from-windows-operating-system-components-to-microsoft-services>

### Tailored experiences

`tailored_experiences`

Lets Microsoft use diagnostic data for personal tips and ads.

- **Why it matters:** It does not slow the PC down. It is a privacy choice.
- **Fix and undo:** One click, optional. Undo puts the old value back.
- **Source:** <https://support.microsoft.com/windows/diagnostics-feedback-and-privacy-in-windows-28808a2b-a31b-dd73-dcd3-4559a5199319>

### Transparency effects

`transparency`

See-through taskbar, menus and window edges.

- **Why it matters:** The graphics chip has to blur what is behind them. You are most likely to notice it on weak built-in graphics or on battery.
- **Fix and undo:** One click, optional. Undo puts the old value back.
- **Source:** <https://support.microsoft.com/windows/make-windows-easier-to-see-c97c2b0d-cadb-93f0-5fd1-59ccfe19345d>

## BATTERY & SLEEP

### What used the battery

`battery_apps`

How much of a full charge each app used in the last 24 hours, from the energy log Windows keeps. Windows estimates these numbers.

- **Why it matters:** One busy app can cost hours of battery life, even while you do not look at it.
- **Fix and undo:** Guided: close the app, or keep it from running in the background.
- **Source:** <https://devblogs.microsoft.com/sustainable-software/measuring-your-application-power-and-carbon-impact-part-1/>

### Battery wear

`battery_wear`

How much charge the battery still holds compared with when it was new.

- **Why it matters:** A worn battery lasts less long, and some laptops may slow down when it cannot deliver enough power.
- **Fix and undo:** Guided: a replacement battery, and a charge limit that slows the wear.
- **Source:** <https://learn.microsoft.com/windows-hardware/design/device-experiences/powercfg-command-line-options>

### Woken at night

`night_wakes`

How often the PC woke up between 22:00 and 7:00 without a person, and what woke it, from Windows' event log. A device counts only when the PC went back to sleep within 10 minutes.

- **Why it matters:** Every wake-up costs power and can start the fans. In a bag the PC also gets warm.
- **Fix and undo:** Guided: open the sleep timeline (Z), which names every wake-up and can switch off what causes it.
- **Source:** <https://learn.microsoft.com/windows-hardware/design/device-experiences/powercfg-command-line-options>

### Devices that wake the PC

`wake_devices`

Which devices Windows allows to wake the PC, and how often each did in the last week probably for nothing: the PC slept again within 10 minutes.

- **Why it matters:** A network adapter or a mouse on a shaky table can wake the PC again and again, and every time costs power.
- **Fix and undo:** One click: a device that woke the PC for nothing at least 3 times in a week may no longer do that. The timeline (Z) offers the same for every device.
- **Source:** <https://learn.microsoft.com/windows/win32/api/powrprof/nf-powrprof-devicepowersetdevicestate>

### Wake timers on battery

`wake_timers`

Whether scheduled tasks may wake the PC while it runs on battery.

- **Why it matters:** Updates and maintenance can wake a laptop at night or in a bag, and use its battery there.
- **Fix and undo:** One click: timers no longer wake the PC on battery. Plugged in, nothing changes.
- **Source:** <https://learn.microsoft.com/windows-hardware/customize/power-settings/sleep-settings-automatically-wake-for-tasks>

# Cleaner rules

**Safe** files come back by themselves when they are needed, and are ticked for you. **Check first** files are
never ticked for you. Files older than the undo time (7 days by default) leave the undo area for good.

## WINDOWS

### Crash dumps

`crash_dumps` · safe

Memory copies saved when a program crashed.

- **What happens:** Only developers need them to find out why a program crashed.
- **Undo:** moved to the undo area, so it can be put back
- **Source:** <https://learn.microsoft.com/windows/win32/wer/collecting-user-mode-dumps>

### Delivery Optimization files

`delivery_optimization` · safe · needs administrator rights

Update files Windows keeps to share with other PCs.

- **What happens:** Windows downloads them again if it needs them. Windows' own command does the work, so there is no undo.
- **Undo:** none: Windows' own cleanup is permanent, and Windows downloads the files again if needed
- **Source:** <https://learn.microsoft.com/windows/deployment/do/waas-delivery-optimization-reference>

### Error reports

`error_reports` · safe

Reports about crashes that Windows collected to send to Microsoft.

- **What happens:** Nothing breaks. Reports that were not sent yet are lost.
- **Undo:** moved to the undo area, so it can be put back
- **Source:** <https://learn.microsoft.com/windows/win32/wer/windows-error-reporting>

### System crash dumps

`system_dumps` · safe · needs administrator rights

Memory copies saved when Windows itself crashed (blue screens).

- **What happens:** Only needed to investigate a blue screen. Keep them if you are doing that now.
- **Undo:** moved to the undo area, so it can be put back
- **Source:** <https://learn.microsoft.com/troubleshoot/windows-server/performance/memory-dump-file-options>

### Temp files

`temp_files` · safe

Files programs left in your temp folder.

- **What happens:** Nothing breaks: programs make new ones when they need them. Files from the last day are left alone.
- **Undo:** moved to the undo area, so it can be put back
- **Source:** <https://support.microsoft.com/windows/free-up-drive-space-in-windows-85529ccb-c365-490d-b548-831022bc9b32>

### Thumbnail and icon caches

`thumbnail_cache` · safe

Small preview pictures Explorer saved.

- **What happens:** Explorer makes them again, so folders with pictures open a little slower the first time. Files in use are skipped.
- **Undo:** moved to the undo area, so it can be put back
- **Source:** <https://support.microsoft.com/windows/free-up-drive-space-in-windows-85529ccb-c365-490d-b548-831022bc9b32>

### Windows temp files

`windows_temp` · safe · needs administrator rights

Files Windows and installers left in the system's temp folder.

- **What happens:** Nothing breaks. Files from the last day are left alone.
- **Undo:** moved to the undo area, so it can be put back
- **Source:** <https://support.microsoft.com/windows/free-up-drive-space-in-windows-85529ccb-c365-490d-b548-831022bc9b32>

### Old Windows Update files

`component_store` · check first · needs administrator rights

Older versions of Windows files that a newer update already replaced.

- **What happens:** Windows removes them now instead of after 30 days. Its own tool (DISM) does the work. It takes a few minutes and has no undo.
- **Undo:** none: Windows' own component cleanup is permanent
- **Source:** <https://learn.microsoft.com/windows-hardware/manufacture/desktop/clean-up-the-winsxs-folder>

### Recycle Bin

`recycle_bin` · check first

Files you deleted that can still be brought back.

- **What happens:** They are gone for good. There is no undo.
- **Undo:** none: emptying the Recycle Bin is permanent
- **Source:** <https://learn.microsoft.com/windows/win32/api/shellapi/nf-shellapi-shemptyrecyclebinw>

## APPS

### Chat app caches

`chat_apps` · safe

Pictures and code cached by Discord, Slack, Signal, Element and similar apps.

- **What happens:** The app downloads them again. Messages and sign-ins are never touched. Close the app first: while it is open, its cache is skipped.
- **Undo:** moved to the undo area, so it can be put back
- **Source:** <https://www.electronjs.org/docs/latest/api/session>

### Browser caches

`chromium_cache` · safe

Copies of web pages and pictures kept by Chrome, Edge and other Chromium browsers.

- **What happens:** Sites load a little slower the first time. History, cookies, passwords and tabs are never touched. Close the browser first: while it is open, its cache is skipped.
- **Undo:** moved to the undo area, so it can be put back
- **Source:** <https://chromium.googlesource.com/chromium/src/+/HEAD/docs/user_data_dir.md>

### Firefox cache

`firefox_cache` · safe

Copies of web pages and pictures kept by Firefox and its relatives.

- **What happens:** Sites load a little slower the first time. History, cookies and passwords are never touched. Close the browser first: while it is open, its cache is skipped.
- **Undo:** moved to the undo area, so it can be put back
- **Source:** <https://support.mozilla.org/kb/how-clear-firefox-cache>

### Spotify cache

`spotify` · safe

Songs and pictures Spotify stored to play them faster.

- **What happens:** They stream again. Playlists stay. Songs you downloaded for offline use are kept in another folder, which is not touched. Close the app first: while it is open, its cache is skipped.
- **Undo:** moved to the undo area, so it can be put back
- **Source:** <https://support.spotify.com/article/storage-information/>

### Teams cache

`teams` · safe

Files cached by Microsoft Teams.

- **What happens:** Teams starts slower once. Chats and files are kept on the server. Close the app first: while it is open, its cache is skipped.
- **Undo:** moved to the undo area, so it can be put back
- **Source:** <https://learn.microsoft.com/troubleshoot/microsoftteams/teams-administration/clear-teams-cache>

### Graphics shader caches

`gpu_shaders` · check first

Graphics code prepared by the NVIDIA, AMD and Windows drivers.

- **What happens:** Games may stutter for a while until it is built again. Clearing it can fix graphics glitches after a driver update.
- **Undo:** moved to the undo area, so it can be put back
- **Source:** <https://microsoft.github.io/DirectX-Specs/d3d/ShaderCache.html>

### Steam shader cache

`steam_shaders` · check first

Graphics code Steam prepared so games start and run smoothly.

- **What happens:** Games may stutter for a while until it is built again. Only worth it when you need the space.
- **Undo:** moved to the undo area, so it can be put back
- **Source:** <https://help.steampowered.com/faqs/view/2AF3-7F8E-3D6B-9F1D>

## DEVELOPER

### cargo registry cache

`cargo_cache` · safe

Rust packages cargo downloaded before.

- **What happens:** Packages are downloaded again when a project needs them.
- **Undo:** moved to the undo area, so it can be put back
- **Source:** <https://doc.rust-lang.org/cargo/guide/cargo-home.html>

### Go build and module cache

`go_cache` · safe

Go packages and build results.

- **What happens:** Packages are downloaded again when a project needs them. The next build takes longer.
- **Undo:** moved to the undo area, so it can be put back
- **Source:** <https://pkg.go.dev/cmd/go#hdr-Build_and_test_caching>

### Gradle and Maven build folders

`java_build` · safe

Build output of Java and Android projects you have not touched for a while.

- **What happens:** The next build of that project takes longer.
- **Undo:** moved to the undo area, so it can be put back
- **Source:** <https://docs.gradle.org/current/userguide/base_plugin.html>

### node_modules

`node_modules` · safe

Packages of JavaScript projects you have not touched for a while.

- **What happens:** Run npm install (or your package manager) again before working on that project.
- **Undo:** moved to the undo area, so it can be put back
- **Source:** <https://docs.npmjs.com/cli/commands/npm-ci>

### npm cache

`npm_cache` · safe

Packages npm downloaded before.

- **What happens:** Packages are downloaded again when a project needs them.
- **Undo:** moved to the undo area, so it can be put back
- **Source:** <https://docs.npmjs.com/cli/commands/npm-cache>

### NuGet cache

`nuget_cache` · safe

.NET packages downloaded before.

- **What happens:** Packages are downloaded again when a project needs them.
- **Undo:** moved to the undo area, so it can be put back
- **Source:** <https://learn.microsoft.com/nuget/consume-packages/managing-the-global-packages-and-cache-folders>

### pip cache

`pip_cache` · safe

Python packages pip downloaded before.

- **What happens:** Packages are downloaded again when a project needs them.
- **Undo:** moved to the undo area, so it can be put back
- **Source:** <https://pip.pypa.io/en/stable/topics/caching/>

### Python __pycache__

`pycache` · safe

Compiled copies of Python files.

- **What happens:** Python makes them again when the program runs.
- **Undo:** moved to the undo area, so it can be put back
- **Source:** <https://docs.python.org/3/tutorial/modules.html>

### Rust target\

`rust_target` · safe

Build output of Rust projects you have not touched for a while.

- **What happens:** The next build of that project takes longer, and programs you built there are gone until then. Source code is never touched.
- **Undo:** moved to the undo area, so it can be put back
- **Source:** <https://doc.rust-lang.org/cargo/commands/cargo-clean.html>

### CMake build folders

`cmake_build` · check first

Build output of C and C++ projects you have not touched for a while.

- **What happens:** The project is configured and built again. Options you typed for that build are lost.
- **Undo:** moved to the undo area, so it can be put back
- **Source:** <https://cmake.org/cmake/help/latest/manual/cmake.1.html>

### Gradle and Maven caches

`gradle_cache` · check first

Java packages downloaded before.

- **What happens:** Packages are downloaded again when a project needs them. Anything you installed yourself with mvn install is not on any server, so check that first.
- **Undo:** moved to the undo area, so it can be put back
- **Source:** <https://docs.gradle.org/current/userguide/directory_layout.html>

### pnpm store

`pnpm_cache` · check first

Packages pnpm keeps in one place for all projects.

- **What happens:** pnpm downloads packages again. Tools installed with pnpm add -g, and projects that use the global store directly, stop working until you reinstall them.
- **Undo:** moved to the undo area, so it can be put back
- **Source:** <https://pnpm.io/cli/store>

### Python virtual environments

`python_venv` · check first

Python environments you have not touched for a while, of projects and of tools such as pipx.

- **What happens:** You have to create it again and reinstall its packages. Check that the project has a requirements file.
- **Undo:** moved to the undo area, so it can be put back
- **Source:** <https://docs.python.org/3/library/venv.html>

## DOWNLOADS

### Old archives

`archives` · check first

Zip and other archives in Downloads, older than a month.

- **What happens:** Check that you unpacked what you need. They are often extracted already.
- **Undo:** moved to the undo area, so it can be put back
- **Source:** <https://support.microsoft.com/windows/free-up-drive-space-in-windows-85529ccb-c365-490d-b548-831022bc9b32>

### Old installers

`installers` · check first

Setup files and other programs in Downloads, older than a month.

- **What happens:** You would have to download them again. A program you run straight from Downloads would be gone.
- **Undo:** moved to the undo area, so it can be put back
- **Source:** <https://support.microsoft.com/windows/free-up-drive-space-in-windows-85529ccb-c365-490d-b548-831022bc9b32>

### Large files

`large_files` · check first

Files over 1 GB in your own folders, not changed for half a year. OneDrive is left out.

- **What happens:** These are your own files. Look at each one before ticking it.
- **Undo:** moved to the undo area, so it can be put back
- **Source:** <https://support.microsoft.com/windows/free-up-drive-space-in-windows-85529ccb-c365-490d-b548-831022bc9b32>

## DUPLICATES

### Files with the same content

`same_content` · check first

Copies of the same file (over 1 MB) in your own folders. One copy is kept and not listed: the one that looks oldest. Programs, projects and OneDrive are left out.

- **What happens:** One copy always stays. Make sure you do not need the file in both places.
- **Undo:** moved to the undo area, so it can be put back
- **Source:** <https://support.microsoft.com/windows/free-up-drive-space-in-windows-85529ccb-c365-490d-b548-831022bc9b32>

## APP LEFTOVERS

### App data without an app

`appdata` · check first

Folders in AppData whose app is no longer installed, untouched for half a year.

- **What happens:** The folder may hold saved games, messages, wallets or keys, not only settings. Triage guesses from names, so check each folder.
- **Undo:** moved to the undo area, so it can be put back
- **Source:** <https://learn.microsoft.com/windows/apps/design/app-settings/store-and-retrieve-app-data>

### Program folders without an app

`program_files` · check first · needs administrator rights

Folders in Program Files that no installed app claims, untouched for half a year.

- **What happens:** If it is a portable program you copied there yourself, it is gone. Triage guesses from names, so check each folder.
- **Undo:** moved to the undo area, so it can be put back
- **Source:** <https://learn.microsoft.com/windows/win32/msi/uninstall-registry-key>
