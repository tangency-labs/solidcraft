# Hub data sources

The Hub panel (`crates/ui-egui/src/hub.rs`) lists **projects**. Each project reads one **data
source**: today a folder on this computer or a share; later the Workshop, Git, S3, a NAS or any other
storage. This page explains how to add a new kind of source.

## The pieces

| File | What it holds |
|---|---|
| `hub/source/mod.rs` | The `Source` and `SourceType` traits, `Caps`, `SourceError`, `Fetched`, `Field`, and the `TYPES` list |
| `hub/source/folder.rs` | A folder on disk or a share (read and write) |
| `hub/source/context.rs` | `SourceContext`: the host services a source may use (HTTP, keychain) |
| `hub/tree.rs` | `Tree` and `Node`: what a source gives back when it reads a project |
| `hub/config.rs` | `ProjectConfig` and `SyncMode`, as the preferences keep them |
| `hub/settings.rs` | The settings window, built from each type's `fields()` |

## Adding a source type

1. Add a file in `crates/ui-egui/src/hub/source/`, for example `git.rs`.
2. Implement `SourceType` on a unit struct:
   - `id()`: a stable id that is kept in the preferences (`"git"`). Never change it later.
   - `label()` and `icon()`: what the settings window shows. The icon must be a kit icon.
   - `fields()`: the settings a project needs (`Field { key, label, kind, required }`).
     - `FieldKind::Folder` gets a Browse button.
     - `FieldKind::Text` is a plain text field.
     - `FieldKind::Secret` (a token or password) is kept in the system keychain under
       `hub:<project id>:<key>`, never in the preferences.
   - `available()`: whether this build can use the source. For example, the folder source is
     `false` in the browser build.
   - `offered()` (default `true`): whether the settings window's Source list offers it for a new
     project. A source added another way (for example from a link in the browser) says `false`.
   - `default_name(settings)`: the name a new project takes from its settings.
   - `create(settings, context)`: checks the settings and returns the `Arc<dyn Source>`. It must
     not read the disk or the network. Read errors belong in `scan`.
3. Implement `Source`:
   - `caps()`: what the source can do. The panel hides or greys out everything else.
     - `write`: new folders, rename, move, copy, delete, Add, and being the target of a copy from
       another project.
     - `versions`: off everywhere for now. See "Versioning" below.
     - `sync_remote`: the panel shows the sync marks (to send, to receive).
     - `uses` and `drawings`: the Uses and Drawings tabs of the details card.
   - `scan()`: read the whole project and return a `Tree`. Each `Node` has a `location`: your own
     key for the item (a relative path, an object key, an id). The panel hands it back to every
     other call.
   - `fetch(location)`: make a file ready to open or insert. Return `Fetched::Local(path)` with a
     file on this computer, downloading it to a cache first if needed.
   - The write calls (`create_folder`, `rename`, `move_to`, `copy`, `delete`, `write_file`) all
     default to `SourceError::ReadOnly`, so a read-only source implements none of them.
   - `exists(folder, name)` defaults to `false`. A writable source **must** implement it: the copy
     summary uses it to find the files already there and offer Rename, Replace or Reuse. Left at
     the default, a copy only finds the conflict when `write_file` refuses it, half way through.
4. Add one row to `TYPES` in `source/mod.rs`.
5. Put new strings in `assets/locales/pending/<slug>.json`.

## Rules

- **Reading and writing run on a worker thread.** `scan`, `fetch` and the write calls run off the
  window thread, so blocking I/O is fine inside them. `caps()` and `local_root()` are called while
  the panel is drawn: they must answer at once from what the source already holds, never from the
  disk or the network. In the browser build there are no threads and the work runs where it is
  asked for, so a source for that build keeps its work short. A source must be `Send + Sync`.
- **Locations are hostile input.** They come back from the panel, but a broken preferences file or
  a future command can send anything. Refuse absolute paths, `..` and anything else that would
  leave the project.
- **Never panic.** Return `SourceError`. The panel also catches panics from workers, but it then
  only says that the read failed.
- **Never block the user.** `scan` should stop at sensible limits (the folder source caps the number
  of entries and the depth, and skips files that are too large to read).
- **Test with a fake.** `hub/tests.rs` has an in-memory `Memory` source that drives the panel. A new
  source type tests its own calls against temporary folders or recorded answers, with no network.

## Synchronisation

Each project is synchronised either **manually**, with the header's button, or **automatically**
every 15 s, 30 s, 1 min, 5 min, 15 min or 1 h. The hub has a global mode, and a project can
override it (`ProjectConfig::sync`). Synchronising calls `scan()` again. A source that has more to
do (send local changes, pull remote ones) does it there.

## Versioning (not connected yet)

How designs are versioned is still being decided, so **no source keeps versions**. The panel shows
the version UI disabled:

- the Versions tab says versions are not available yet;
- the "Create new version" menu item is off.

When the decision is made, versioning plugs in here:

- `Caps::versions` turns the UI on for that source.
- `Node::versions` (a list of `tree::Version`) is filled by `scan()`.
- `Source` would gain calls such as `new_version(location, note)` and `restore(location, number)`.
- `Node::sync` and `Caps::sync_remote` already drive the sync marks.

## Wanted

- **Git** (a repository, with commits as versions).
- **S3-compatible** object storage.
- **NAS / WebDAV / SMB** beyond what the folder source already reaches through the OS.
