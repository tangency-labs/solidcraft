# Crash reports

When the desktop app crashes or hits an internal error, it writes a crash report on this
computer. Each report holds enough to reproduce and fix the problem: in most cases the design
and the exact commands that trigger it. Reports are never sent anywhere. To share one, use
**Report…** in Help ▸ Crash Reports…, which opens a GitHub issue draft. Nothing is shared
until you review and submit it, and the design is not part of the draft.

To send a report:

1. Review the title, report text and screenshot in SolidCraft, then click **Open GitHub issue form**
   (**Open GitHub** in narrow windows). SolidCraft copies the report text to your clipboard and opens
   GitHub. Short reports are also filled in through the URL. For a longer report the GitHub draft holds
   your own answers and a note; select all of its text and paste the full report over it.
2. Attach the screenshot if you want to share it: use **Copy screenshot** and paste it into
   GitHub, or use **Save screenshot…** and upload the PNG. Screenshots are not attached automatically.
3. Click **Submit new issue** on GitHub to publish the report. Opening the draft alone does not send it.

### Submission and fallback behavior

The same reviewed report dialog is used by **Report a bug**, command errors and crash reports.
Desktop and web builds submit through GitHub in the browser; the dialog has no direct submission
API and needs no GitHub token in SolidCraft. It explains this beside the public-report/account notice.
Sign in with a GitHub account to publish the report.

**Copy report** and **Open GitHub issue form** remain available without credentials or a connection.
Copying works even before the required description is filled in; opening GitHub with an empty
description instead focuses that field and explains what is missing. Neither action closes the draft.
On narrow windows the footer uses **Open GitHub** and **Copy report**; close the draft with the header's
close button. The two export actions must remain visible at high UI zoom.

If offline, a browser launch is blocked, or GitHub cannot be reached, the dialog tells the user to
copy the report and keep the text to submit later. Opening GitHub requests a clipboard copy even for
short reports. SolidCraft cannot confirm browser launch, clipboard delivery or submission; the draft
stays editable for retrying. Copying or opening a report does not modify the design or its undo history.

## Starting again after a crash

When the app dies outright while you work (a crash inside a graphics driver, say), it starts
again at once into the designs that were open, with a one-line note such as "SolidCraft
restarted after a graphics driver crash; nothing was lost". Unsaved designs come back from their
recovery copies, which the desktop app writes after every change: on a worker thread, one write
at a time and at most every 200 ms, starting a frame after the change. So a copy can lag the
latest changes by about one write; after a failed write, copies wait 30 seconds before trying
again. The note says "nothing was lost" only when no copy was behind and the crashed session's
journal shows no change after its copy; otherwise it says changes may be missing. It also names a
command that was running and didn't finish.

- On Windows and Linux the normal launch is a small watchdog process that runs the app and
  waits. A crash (a crash signal, a Windows exception code, a Rust panic's exit code) starts it
  again. A quit, closing the window, `kill`, Task Manager's End task or a shutdown ends the
  watchdog too, with the app's exit code; a stop signal sent to the watchdog goes on to the app.
  A crash while the app is closing starts nothing again. On macOS the app itself starts a helper, so files from
  Finder still reach it; the helper starts the app again when its crash handler recorded a crash.
- A second crash within 10 minutes starts again on the software renderer (unless the crash was
  known to be outside the graphics). A third starts normally instead: the Recover unsaved design?
  window offers the designs and Crash Reports opens. After that it stops. A restart that crashes
  before its designs are back hands them on to the next one.
- `SOLIDCRAFT_WATCHDOG=0` turns this off. A launch with the control channel (`--control` or
  `SOLIDCRAFT_CONTROL_PORT`) runs without it, so scripts and agents see the crash;
  `SOLIDCRAFT_WATCHDOG=1` keeps it on there too.
- An unclean-exit report includes the process exit code or signal when available. Windows and
  Linux get it from the watchdog. On macOS the report can include a signal recorded by the
  native crash handler. The report text shows the value, and `report.json` stores it in
  `exit_status` as `{"code": 1}` or `{"signal": 9}`, for example.

## Where they are

`<data dir>/solidcraft/crashes/`, next to the recovery folder:

| System | Folder |
|---|---|
| Linux | `~/.local/share/solidcraft/crashes` (or `$XDG_DATA_HOME/solidcraft/crashes`) |
| Windows | `%LOCALAPPDATA%\SolidCraft\crashes` |
| macOS | `~/Library/Application Support/SolidCraft/crashes` |

An organization can turn crash reports off with the `AllowCrashReports` policy
([managed deployment](book/src/guide/managed-deployment.md)): SolidCraft then writes none, and
reports written before stay in the folder until deleted.

`SOLIDCRAFT_CRASH_DIR` overrides the folder. `solidcraft --crash-log` and
`solidcraft-cli crashes dir` print it.

## For agents

All of these read the same folder:

| From | List | One report | Delete |
|---|---|---|---|
| Engine command (MCP `execute`, control channel, scripts) | `diagnostics.crash_reports {limit?}` | `diagnostics.crash_report {id}` | `diagnostics.crash_reports.clear {id?}` |
| MCP tool | `crash_reports {limit?}` | `crash_reports {id}` | — |
| CLI | `solidcraft-cli crashes [list [--json]]` | `solidcraft-cli crashes show <id>` | `solidcraft-cli crashes clear [<id>]` |
| Control channel (UI) | `ui.help {"item": "crashes"}` opens the window | | |

**Reproduce:** `solidcraft-cli crashes replay <id>` opens the report's design, runs its
commands, and reports whether the same internal error happens again (same place and message).
A design that ran on a geometry kernel of its own is replayed on that kernel, from the one it had
before the first command; a build without it says so and replays nothing.
Without the CLI, run `solidcraft-cli run <report>/replay.json --in <report>/design.sc`.
A fixed crash turns into a regression test with the same two files.

**Check that reporting works:** with `SOLIDCRAFT_CRASH_TEST=1` set for the app, the command
`diagnostics.crash_test` has these modes:
- `panic`: an internal error in a command
- `kernel`: an internal error inside the geometry kernel
- `worker`: an internal error on a Rayon worker inside the geometry kernel (caught; reported with the command, recovered)
- `worker_raw`: an internal error on a Rayon worker outside the kernel guard (caught as a command panic)
- `abort`: the app ends at once, and the report appears at the next start. On macOS the
  signal handler catches it, so the report names SIGABRT and the frames that called `abort()`.

A panic on a Rayon worker during a command is held and reported with that command when it
ends. Two limits: only Rayon pool threads are held, so a panic on a plain thread
(`solidcraft-each`, `solidcraft-interference`, `plan-mesh`) is written at once from the
journal, not with the design the command started from; and the count of open commands is
process-wide, so a worker panic from unrelated background work while a command is open is
reported with the next command that ends.

## What a report holds

A folder `crashes/<YYYYMMDD-HHMMSS>-<signature>/`:

- `report.json` (`"format": "solidcraft-crash/1"`):
  - `kind`: one of
    - `command_panic`: a command hit an internal error; it was caught and the design was left unchanged
    - `kernel_panic_recovered`: the third-party geometry kernel panicked and was caught. This is harmless on the desktop, but it would crash the web build. A panic on a Rayon worker during a command is recorded this way, with that command and design, when the worker was inside the kernel guard or the command fails with a kernel error.
    - `panic`: an internal error outside any command. A Rayon worker panic while no command is running is still this kind, written at once.
    - `unclean_exit`: a previous session ended without recording a clean exit. It is detected at the next start, which may be days later. Possible causes include an abort, a stack overflow, a segfault, a crash inside a graphics driver, a power loss, a system shutdown, or the process being forcibly stopped (SIGKILL, or a second stop signal). On Linux and macOS, once the window has opened, the first SIGTERM (what a shutdown or restart sends), SIGHUP or Ctrl+C in a terminal closes the app as a forced quit does, keeping unsaved designs for recovery, and the session ends cleanly if the close finishes before the system stops the process. A macOS logout's quit event is not handled this way yet. This kind alone does not identify the cause. When the app died while starting up, the message and `location` name the startup step (see below). On Windows and macOS, a captured native crash also says the exception or signal, the module it happened in and the offset into it.
    - `device_lost`: the graphics device was lost after the window opened (the driver stopped responding or was reset, or the GPU went away). The app closes and starts again by itself; the run that lost the device writes this report first, with the driver's reason in `message`, so the next start opens Crash Reports with it as it does after a crash. The same reason again is counted.
  - `message`, `location` (file:line), `thread`
  - `run`: `{pid, start}` of the run the report is about. The app's log starts with the same run on its first line (`SolidCraft log of process <pid>, started <start>`), so Report… attaches the end of that run's own log, even several starts later: each start keeps the last 5 runs' logs (`solidcraft.previous.log`, `solidcraft.previous.2.log` … `.5.log`, the older ones within 8 MB together).
  - `backtrace`: frames `symbol (file:line)`, without the panic machinery, std internals or the user's home folder. The symbol comes from the package's symbol index on macOS, Linux and FreeBSD (see the end of this page; Windows has none yet); the line from line tables, when the build keeps them.
  - `app` (version, commit, build date), `system` (OS, architecture, renderer and GPU), `session.uptime_s`
  - `command`: the command that crashed, with its parameters
  - `recent_commands`: up to 32, with ok or error
  - `base`: what the replay starts from (the design before the command, an autosave, a saved file or a new design)
  - `kernel`: the geometry kernel the design ran on; `base_kernel`: the one it had at the `base`, when a command since then, such as opening a design, put it on another
  - `count`: how many matching reports have been recorded; repeats update the existing report.
  - `first_seen`, `last_seen`: UTC timestamps when the report was first and most recently recorded. For `unclean_exit`, these are detection times at a later launch, not the exact times the sessions ended. The session start in `message` may be much earlier; the report does not imply a failure in the currently open design.
  - `notes`: what is missing and why, for example a design too large to copy
  - `startup_phase`: `{step, ms}` when the app died before it was up: the step it was in
    (`window`, `graphics instance`, `window surface`, `adapter request`, `adapter chosen`,
    `device creation`, `egui renderer (shader compile)`, `surface configure`, `app setup`,
    `first frame (present)`, which shows the window with its starting page, then the setup run
    behind that page: `viewport pipelines (shader compile)`, `design`, `recovery`, `first frame`)
    and how many milliseconds after launch it began. `system.environment` names the renderer (backend, GPU,
    driver) as soon as the adapter is picked, so it is there even when the device never started.
    A ticket filed from such a report describes this run's GPU, driver and graphics API in its
    system info, not those of the start that sends it (often safe mode on the software renderer),
    which it names under `reported_from`.
  - `window_stuck`: `{in, ms}` when the window was stuck in one frame as the run ended: what it
    was doing (the agent request running, or the step of the frame it was in) and how many
    milliseconds the frame had run when that was written. A window closed while it showed "Not
    Responding" ends this way; its message says so too.
  - After a graphics failure (`device_lost`, a death in one of the graphics steps above, or a native
    crash in a graphics driver), the Crash Reports window that opens at the next start also offers
    to start with another graphics API (Direct3D 12 on Windows, OpenGL on Linux; nothing on macOS,
    which has Metal alone). It saves the choice as Preferences › Graphics does and restarts.
  - `native` (Windows and macOS): what the native crash handler caught: `code`, `name`,
    `address` (of the faulting instruction), `module`, `offset` (into the module), `detail` (for
    an access violation or a segfault, the address read or written) and `thread`. The `backtrace`
    then shows the same in two lines.
    - On macOS, where a signal handler catches SIGSEGV, SIGBUS, SIGILL, SIGFPE, SIGTRAP and SIGABRT,
      `code` and `signal` are the signal's name (`SIGSEGV`), `name` says it in words (`segmentation
      fault`, or `stack overflow` when the fault is just below the thread's stack), and it adds
      `si_code`, `thread_name`, `pid` and `frames`: up to 24 `module+offset symbol+offset` lines
      walked up the frame pointers from the faulting instruction, which the `backtrace` lists too.
      There SolidCraft's own frames get their function names from the symbol index, when the start
      that writes the report is the same version, commit and architecture as the run that crashed;
      `frames` keeps what the handler wrote.
      The process still ends with the signal, so macOS also writes its own crash report, with every
      thread's stack: `~/Library/Logs/DiagnosticReports/solidcraft-<date>.ips` (Console ▸ Crash
      Reports), whose `pid` is the one in `native`.
- `design.sc`: the design the replay starts from
- `replay.json`: `{"commands": [{command, params}, …]}`
- `minidump.dmp` (Windows, native crashes; on macOS, see the system's own report above): the threads' stacks and the loaded modules at the
  crash, for WinDbg or Visual Studio. It holds stack memory only, not the design, but it stays
  on this computer like the rest of the report; share it only on request.

A crash that ends the process without any exception (a fail-fast, which is how an abort ends on
Windows) still gets the startup step. Windows can also keep its own dumps of every crash: set
`DumpFolder` under `HKLM\SOFTWARE\Microsoft\Windows\Windows Error Reporting\LocalDumps`.

## How it stays cheap and small

- **Before a crash:** the app keeps a journal of the top-level commands run on the design on
  screen (`crashes/sessions/*.jsonl`, at most 512 KB). Each command adds two small writes,
  with no flush to disk. Each autosave restarts the journal from the autosaved design.
  A clean exit deletes it. The journal file
  is locked while its app runs, so at the next start, a journal nobody holds belongs to an
  app that died.
- **A frame that does not end:** a small thread wakes twice a second. When the frame the window
  is in has run 3 seconds, it writes one line into the journal (`{"stuck": "<what>", "ms": <ms>}`)
  and the same into the app's log, then a second line when that frame ends (`{"stuck": null,
  "ms": <ms>}`). A normal frame only stores when it began and the names of its steps.
- **During work on a copy:** previews and other commands on copies keep a separate record while
  a command runs. The report uses the command on the design on screen first. Otherwise, when
  the journal could still record that command, it looks for the most recently recorded command
  on a copy. A native crash record that names a thread narrows the search to that thread.
  The command was active when the process stopped. The local replay holds the copy's parameters
  when its starting design is known and the work did not use undo or redo. Dropped work on a copy
  stays out of recovery.
- **After an update:** a journal of another version whose app had started up, was between
  commands and left no native crash record is only logged, not reported: an update or an
  installer closing the app ends it that way. A journal that stopped recording at its size
  limit is still reported.
- **A panic** captures its backtrace only the first time its signature is seen. The
  signature is the place plus the message, with numbers ignored. For a run that ended without a
  clean exit it also names the geometry kernel, where that is not solidcore alone.
- **Limits:**
  - at most 5 new reports per run
  - 20 reports
  - 50 MB in total
  - 90 days
  - a design over 10 MB is not copied; the report notes that

  When over a limit, recovered kernel panics are deleted before real crashes, and the oldest first.
- **Where it's off:** the CLI, tests and the web build never install the hook. There,
  commands pay only a check of one atomic flag.

Release builds keep line tables (`debug = "line-tables-only"`), so backtraces name the file
and line. Stripping a binary (`strip`) removes them, and the function names too. The macOS, Linux
and FreeBSD packages ship stripped, so their package scripts build without line tables
(`CARGO_PROFILE_RELEASE_DEBUG=false`); Windows keeps them for `solidcraft.pdb`.

The shipped app is stripped: on macOS its symbol table was 104 MB of each architecture inside
SolidCraft.app, and on Linux and FreeBSD the packages strip it too. Those packages carry a symbol
index instead, written at packaging time by `cargo xtask symbols` from the unstripped
executable (about 6 MB per architecture). The crash reporter names the frames
from it (`crates/engine/src/crash_symbols.rs`); a development build, or any build without the
index, names them from the running binary's own symbol table. A stripped binary without its index
may have none of those names left: such a report names no frame (macOS prints
`__mh_execute_header`).

| Package | The index |
|---|---|
| macOS `SolidCraft.app` | `Contents/Resources/SolidCraft-<arch>.sym.gz` |
| Linux deb, rpm, tar, AppImage | `usr/lib/solidcraft/SolidCraft.sym.gz` |
| FreeBSD tar | `share/solidcraft/SolidCraft.sym.gz` next to `bin/` |

Windows packages carry no index yet, so a Windows report names no frame; a follow-up can read the
names from the `solidcraft.pdb` the release already publishes.
