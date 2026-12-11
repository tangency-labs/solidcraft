# Opening through an installed converter

The desktop app can offer **Convert with <name>** when Open encounters an
extension it cannot read. Converting runs on the file worker, with progress and
Cancel in the existing file-operation controls. The result opens in a new tab as
an unsaved design. Warnings and losses appear in the import status and command
log. Save As keeps the result. The browser cannot start local programs.

In Preferences > General > Installed converters, add the absolute executable
path, a display name and its comma-separated input extensions. Choosing a program
there approves it. Remove the entry to revoke approval. Alternatively, install a
manifest and approve the offer on first use. Discovery alone never grants consent.
A changed name, program, argument vector or extension list needs fresh approval.
Converters are ordinary trusted local programs with the user's permissions;
they are not sandboxed plugins. No service or network protocol is involved.

## Manifest

A UTF-8 JSON file with the following fields declares an installed converter:

```json
{
  "name": "Local converter",
  "program": "/absolute/path/to/executable",
  "args": [],
  "extensions": ["unknowncad"]
}
```

`program` must be an absolute path to an executable file, not an application
bundle launcher. Arguments are literal strings, never shell text or templates.
Extensions are case-insensitive ASCII letters and digits, without a leading dot.
The manifest cannot grant approval or nominate an output path.

Manifest folders (direct JSON children only):

| System | Per user | System-wide |
| --- | --- | --- |
| Linux and other Unix | `$XDG_DATA_HOME/solidcraft/converters`, falling back to `~/.local/share/solidcraft/converters` | `/usr/local/share/solidcraft/converters`, `/usr/share/solidcraft/converters` |
| macOS | `~/Library/Application Support/SolidCraft/converters` | `/Library/Application Support/SolidCraft/converters` |
| Windows | `%APPDATA%/SolidCraft/converters` | `%PROGRAMDATA%/SolidCraft/converters` |

Discovery examines at most 16 directories and 128 directory entries per folder;
it returns at most 128 manifests plus the user choices within that bound. A
manifest is at most 64 KiB, has at most 32 arguments of 1,024 bytes each, a name
of at most 80 bytes and at most 32 extensions of 32 bytes each. Invalid manifests
are ignored. Duplicate display names claiming the same input are refused by the
open command as ambiguous. Preferences retain at most 24 approved invocations.

## Process contract

SolidCraft starts the executable directly, without a shell:

```text
<program> <args...> --input <absolute-input> --output <private-dir>/design.sc --report <private-dir>/report.json
```

The working directory is a fresh, application-owned temporary folder (private
permissions on Unix). Standard input and standard output are disconnected.
The converter must finish with exit code zero and create a readable regular
`design.sc` at exactly the requested output path. It must be a self-contained
SolidCraft design. Linked bodies are not loaded from external designs. Input,
program, output and report paths must be absolute UTF-8 paths without parent
traversal or symlinks, including symlinked ancestors. The temporary folder is
removed after the ordinary design reader finishes, on success or failure.

The optional report is UTF-8 JSON, at most 64 KiB:

```json
{"warnings": ["Some metadata was omitted"], "losses": ["No feature history"]}
```

Only these two optional fields are accepted; together they hold at most 128
strings. Both lists are reported to the person opening the file. A malformed,
oversized or unsafe report is an error. The report cannot redirect the output.

The fixed time limit is 120 seconds. Timeout and Cancel kill and reap the direct
child process. Converters must perform their work in that process and must not
leave background children. The last 8 KiB of stderr is retained in memory, with
a bounded drain after exit. Nonzero exit, timeout, cancellation, invalid paths,
missing or unreadable output and invalid reports have distinct typed failures.

## Commands and approval

`file.converters {}` lists manifest discoveries and user-chosen converters.
`file.open_with_converter {"path":"/absolute/input.unknowncad","converter":"Local converter"}`
requires the exact invocation to be present in the application's approved
preferences. It never opens a dialog, accepts an executable path as consent, or
adds an approval. The result is `{ "opened": true, "warnings": [...] }`.

The application persists exact approved records in `approved_converters`, using
the same preferences store as other user-chosen external programs. Approval is
for the invocation, not just a display name. Installing a manifest cannot
silently change an approved invocation. External programs may access the user's
files, so approve only programs you trust.
