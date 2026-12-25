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
