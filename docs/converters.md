# Opening through an installed converter

The desktop app can open another CAD format through a trusted local program.
Converters declare the input extensions they read; SolidCraft has no built-in
list of converter-specific extensions. The same opening policy serves File >
Open, window and tab drops, command-line files, existing OS Open With handoff,
and Recent files. Open's combined supported-file filter includes declared
extensions. An unsupported file explains how to add a converter in Preferences.

An approved converter offers **Convert with <name>**. A discovered converter
without current approval offers approval first. Conversion uses the existing
file worker, progress and Cancel controls. Results open as new unsaved designs.
Losses appear in a warning dialog, including for partial conversions. Save As
keeps the converted design; opening that saved `.sc` does not run the converter.
Reopening the original through Recent runs conversion again. The browser cannot
start local programs and explains that the desktop app is required.

## Discovery and approval

A UTF-8 JSON manifest declares the program and the extensions it reads:

```json
{
  "name": "Local converter",
  "version": "1.0",
  "program": "/absolute/path/to/executable",
  "args": [],
  "extensions": ["fakecad"]
}
```

For example, a converter for another CAD format installs its own manifest.
No converter is bundled or selected by SolidCraft. `program` is an absolute path
to an executable file, not an app bundle launcher. Arguments are literal strings,
not shell commands or templates. Extensions are case-insensitive ASCII letters
and digits without leading dots. The manifest cannot nominate an output path.

| System | Per user | System-wide |
| --- | --- | --- |
| Linux and other Unix | `$XDG_DATA_HOME/solidcraft/converters`, falling back to `~/.local/share/solidcraft/converters` | `/usr/local/share/solidcraft/converters`, `/usr/share/solidcraft/converters` |
| macOS | `~/Library/Application Support/SolidCraft/converters` | `/Library/Application Support/SolidCraft/converters` |
| Windows | `%APPDATA%/SolidCraft/converters` | `%PROGRAMDATA%/SolidCraft/converters` |

Preferences > General > Installed converters also accepts a custom program path.
**Read declaration and approve** reads the adjacent declaration at the program
path with its final extension replaced by `.converter.json`. That declaration
must name the chosen program and supply its extensions; users do not have to
copy an extension list into SolidCraft. No version query is executed.

Approval records the path, declared version, arguments and extensions, together
with executable size, modification time and a SHA-256 hash. Reading and hashing
happen on a background worker. Each launch rechecks those bytes. A different file
at the same path needs approval again, even with the same size and modification
time. A manifest version change also needs approval again. Missing legacy
identities do not count as approval. Manifest-supplied identities are discarded.
Preferences shows the version and recorded hash; removing an entry revokes it.
Approvals use the ordinary `approved_converters` preference store.

Discovery reads at most 16 directories and 128 entries per directory, returning
at most 128 records. Each JSON manifest is at most 64 KiB, with at most 32 literal
arguments of 1,024 bytes each, an 80-byte name, a 128-byte version and at most 32
extensions of 32 bytes each. Invalid manifests are ignored. At most 24 preference
records are supplied to commands. An updated manifest supersedes the old
preferred declaration for the same program, without granting approval.

## Process and report contract

SolidCraft runs a separate process directly, without a shell:

```text
<program> <args...> --input <absolute-input> --output <private-dir>/design.sc --report <private-dir>/report.json
```

The working directory is fresh and owned by SolidCraft, with private permissions
on Unix. Standard input and output are disconnected. The converter writes a
self-contained, readable regular SolidCraft design at exactly `design.sc`.
Input, program, output and report paths must be absolute UTF-8 paths without
parent traversal or symlinks, including symlinked ancestors. The native design
reader is confined to the output directory and does not read external linked
bodies. The directory is removed after reading, on success or failure.
Converters should publish output atomically so cancellation leaves no partial
file. These are trusted local programs, with the user's permissions, not
sandboxed plugins. Filesystem checks do not defend against a trusted local
process racing path changes.

| Exit code | Meaning |
| --- | --- |
| 0 | Success; output is required. A missing output is a clear failure. |
| 2 | Partial success; output and a versioned report with nonempty losses are required. |
| Other, or signal | Failure; no design opens. |

The report is UTF-8 JSON, at most 64 KiB:

```json
{
  "format": "solidcraft.converter-report/1",
  "warnings": ["Some metadata was omitted"],
  "losses": ["No feature history"]
}
```

`format` is required when a report is present. Unknown formats or versions refuse
the result with a clear error. `warnings` and `losses` are optional arrays, together
limited to 128 strings. A report cannot redirect the output. Losses always appear
prominently, even if the converter exits zero. A malformed or unsafe report is
an error. Exit zero may omit the report; partial success may not.

The fixed time limit is 120 seconds. Timeout and Cancel kill and reap the direct
child. Converters must do their work in that process and leave no background
children. The last 8 KiB of stderr is retained in memory, with a bounded drain
after exit. Failed exit, timeout, cancellation, missing or unreadable output,
unsafe paths and invalid reports have typed failures. A version query is not
part of this contract; adding one later must never run an unapproved program.

## Commands

`file.converters {}` lists discoveries and custom preference records.
`file.open_with_converter {"path":"/absolute/part.fakecad","converter":"Local converter"}`
requires current approval and returns `opened`, `partial`, `warnings` and `losses`.
`doc.open` uses the same extension-first policy. Commands never show a dialog,
accept command parameters as consent, or create an approval. An unknown extension
explains the converter requirement and where to add a converter.

OS file associations, installers and desktop-file changes are a separate,
opt-in packaging follow-up; this feature only handles files already handed to
SolidCraft.
