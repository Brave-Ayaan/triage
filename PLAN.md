# Triage: build plan

One binary crate. Everything that touches Windows is behind plain data or a small trait, so every
check, fix and rule can be tested without touching a real system.

## Data flow

```
win/* (thin unsafe wrappers) -> core::collect -> Snapshot (plain data, serde)
                             -> core::sampler -> Sample x60 -> Snapshot.watch
Snapshot + Config -> Check::run (pure) -> Finding { severity, text, evidence, Fix }
Fix::OneClick(changes) -> core::fix (preview, apply, undo) -> System trait (real or mock)
CleanRule::find(ctx) -> items -> core::delete (the only code that removes or moves files)
Everything applied -> changes.jsonl -> undo
```

## Modules

| Path | Role |
|---|---|
| `src/core/model.rs` | `Check` trait, `Finding`, `Fix`, areas, health score |
| `src/core/snapshot.rs` | all facts about the PC as plain data, each `Reading` ok / needs admin / not available |
| `src/core/collect.rs`, `sampler.rs`, `scan.rs` | fill a snapshot; 1 s sampler; scan with progress, pause and cancel |
| `src/core/settings.rs` | `Setting`, `Value`, `System` trait, `RealSystem`, `MockSystem` |
| `src/core/fix.rs`, `changes.rs` | one generic apply/undo engine, the changes log |
| `src/core/ops.rs` | carries out what was approved, for the app and the command line alike |
| `src/core/diskmap.rs` | adds up a drive by kind of file and folder |
| `src/core/delete.rs` | the audited deletion module: guard, quarantine, restore, purge |
| `src/core/elevate.rs` | plan file, launch through UAC, validation, helper |
| `src/core/config.rs`, `paths.rs` | layered TOML config, portable mode |
| `src/core/bottleneck.rs` | what limits a game, second by second |
| `src/core/bench.rs`, `history.rs`, `report.rs`, `online.rs` | benchmark, history, exports, user-started network checks |
| `src/win/*` | registry, PDH, processes, displays, power, services, tasks, event log, storage, NVML |
| `src/checks/<area>/<check>.rs` | one file per check |
| `src/cleaner/<category>/<rule>.rs` | one file per cleaner rule |
| `src/tui/*` | event loop, state, theme, pixel art, animations, one file per screen |
| `src/cli/` | the plain command line |
| `personal/` | optional, gitignored; included by `build.rs` with `cfg(personal)` |

`build.rs` scans `checks/` and `cleaner/` and generates the `mod` lines, and each file registers itself
with `inventory`. Adding a check is adding a file.

## Decisions

- **Fixes are data.** A one-click fix is a list of `Change { setting, new value }`. The engine reads the
  old value, writes the new one and logs both. Undo writes the old value back. So one engine, one undo,
  and one test loop covers every fix.
- **Cleaned files move to an undo area** on the same drive (a rename, so it is instant and exact).
  Space comes back when the undo area is emptied: after 7 days, or on demand. The UI says so.
- **Handles, not paths.** Moves open the file itself (never through a link), check its real location,
  and rename through that handle, so a swapped folder cannot redirect them.
- **The elevated helper trusts nothing.** It checks token, owner, age and the parent process, only
  accepts settings on a fixed allowlist, re-runs cleaner rules itself, and keeps its undo area in an
  admin-only folder.
- **Effects are in-house** instead of tachyonfx: four small functions on the ratatui buffer
  (reveal, open, dim, glide) are all it needs.
- **Little WMI.** SMBIOS, PDH, the registry and device IOCTLs give the same facts faster. Only the process detective and the
  survey of an investigation ask it, for command lines, names of addresses and subscriptions, which have no simpler function.
- **Few dependencies:** ratatui, crossterm, windows, serde, serde_json, toml, inventory.

## Screens

Mockups are 120x36 (12 is 80x24). Row 1 status strip, row 2 tabs, last row footer, content between.
Below 100 columns: short tab names, no computer name, no mascot, no side column. Every screen draws
into a ratatui buffer from `App` state only, so snapshots at 80x24, 120x36 and 200x50 are plain tests.

Animations no longer follow the storyboard's 83 ms ticks, which looked choppy. Everything that moves is a function of
time with an eased end, drawn up to 60 times a second (Settings: 15 to 120), and nothing is drawn while nothing moves.
A key or click ends every movement at once.

The message line shows, in this order: what the user just caused, the running job, the hovered item, a problem, the
selected item, the summary. The spec puts problems first. This order answers a key press sooner.
Anything the user did not cause stays for some seconds before the next text.

`f` fixes the finding that is open, or everything safe. There is no multi-select in the list, because the preview lets
you untick each step.

## Checks

The first plan. `CHECKS.md` is written from the code and lists every check and rule there is now.

- **CPU:** background_hogs, power_mode, throttling, interrupts, efficiency_mode, pending_update
- **GPU:** app_preference, refresh_rate, background_gpu, throttle_reasons, gpu_scheduling, game_mode, game_dvr, driver_age
- **Memory:** rated_speed, dual_channel, usage, growth, pressure, page_file, boosters
- **Storage:** free_space, trim, ssd_health, windows_on_hdd, disk_hogs, cleanable
- **Thermals and power:** temperatures, sustained_heat, battery_refresh, battery_wear, charge_rate, vendor_modes
- **Startup and boot:** boot_time, startup_items, fast_startup, preinstalled, unused_apps
- **Network:** link_speed, dns_speed [online], latency [online], adapter_power, bandwidth_hogs
- **Windows settings:** animations, transparency, background_apps, search_indexing, storage_sense,
  advertising_id, tailored_experiences, suggested_content, launch_tracking, language_list

## Cleaner rules

- **Windows:** temp_files, windows_temp, crash_dumps, system_dumps, thumbnail_cache, delivery_optimization, error_reports, component_store, recycle_bin
- **Apps:** chromium_cache, firefox_cache, chat_apps, spotify, teams, steam_shaders, gpu_shaders
- **Developer:** rust_target, node_modules, python_venv, pycache, java_build, cmake_build, gradle_cache, npm_cache, pnpm_cache, pip_cache, cargo_cache, nuget_cache, go_cache
- **Downloads:** installers, archives, large_files
- **Duplicates:** same_content
- **Leftovers:** appdata, program_files

## Never

Registry cleaning, RAM boosters, TCP optimizers, driver installs, weakening security, background
processes, network use without [online] being started by the user.
