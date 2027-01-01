# Compatibility with earlier names

SolidCraft was first called SolveCraft. That name is gone: there is no `solvecraft-cli`, no
`SOLVECRAFT_*` variable, no `.solvecraft` file association and no pre-rename settings-folder
copy. What stays is what an existing design or install still needs:

- Designs saved by any earlier release open, whatever their file name, because opening goes by
  the file's contents (section 2).
- The `.solidcraft` extension (saved before designs moved to `.sc`) is still a design extension
  (section 1).
- The app-ID move in the packages (`ai.storyteller.solidcraft` to `io.tangencylabs.solidcraft`,
  [Linux app ID](#linux-app-id)).

`git grep -i solvecraft` should list only: the content tags in section 2, the tests that pin that
a file under the old name opens by contents, this file, and changelog / release notes. When you
add or remove a shim, update this file in the same PR.

## 1. `.solidcraft` design files

New designs are saved as `.sc`. Files saved before that as `.solidcraft` still open everywhere.
One constant names the extension new designs get, `DESIGN_EXT` (`sc`), and one list names every
extension a design may have, `DESIGN_EXTS` (`sc`, then `LEGACY_DESIGN_EXTS`: `solidcraft`); code
uses those, never its own string.

| Path in | Where |
|---|---|
| Extension → design format | `crates/io/src/lib.rs` (`DESIGN_EXTS`, `is_design_ext`, `is_design_path`, format detection) |
| Open dialog filters (desktop and browser) | `crates/io/src/formats.rs` (the design row lists every entry of `DESIGN_EXTS`), shown by `apps/solidcraft/src/lib.rs` (`services`) |
| Drag-drop, recent files, `doc.open`, MCP `open`, CLI `eval`/`run`, Insert/Link/Relink design | go through the same format detection in `solidcraft_io` (`is_design_container_path` for links) |
| Browser file picker | `apps/solidcraft-web/src/disk.rs` (`open_options`, `opens_design`) |
| Windows | `assets/platforms/windows/solidcraft.wxs`: `.sc` is the design ProgId's extension; `.solidcraft` points at the same ProgId and is in `SupportedTypes` |
| macOS | `assets/platforms/macos/Info.plist.in`: `sc` and `solidcraft` in the design document type and its `io.tangencylabs.solidcraft.design` UTI |
| Linux / FreeBSD / Flatpak / Snap | `assets/platforms/linux/io.tangencylabs.solidcraft.mime.xml`: `*.sc` and `*.solidcraft` globs under `application/x-solidcraft`; the `.desktop` file names that type |

Opening a `.solidcraft` file and pressing **Save** writes that same file: nothing is renamed behind
the user's back. **Save As** (and every new design, autosave, crash report and component
extracted to its own design) offers `.sc`, and leaves the old file as it was.

Recent-files entries that point at an older file keep working: they are plain paths and
open through the same detection. Autosaves and crash reports that earlier releases wrote
(`<id>.solidcraft`, `design.solidcraft`) are still listed and recovered
(`solidcraft_engine::recovery`, `solidcraft_engine::crash::read`), and the browser app still
recovers `recovery.solidcraft` from its storage. The designs in
`apps/solidcraft-cli/tests/corpus` keep their `.solidcraft` names on purpose: they are files saved
by earlier releases. Tests: `crates/io` (`Format::from_name`, `is_design_path`, the import filter
groups), `saving_an_opened_legacy_design_keeps_its_name` (engine),
`autosave_from_a_legacy_folder_is_listed_and_loads`, `autosaves_are_written_as_sc` and
`a_report_from_an_earlier_release_still_finds_its_design`.

## 2. Old files open by contents

A design saved under the name SolveCraft, with the `.solvecraft` extension, is not associated
with the app any more, but it opens like any other design: the loader looks at the file's
contents (the ZIP signature of a container, else JSON), not at its extension, so opening it by
path, dragging it in, or `doc.open` / MCP `open` / `solidcraft-cli eval` all work. The container
format is the same as `.sc`. Tests: `legacy_extension_and_format_tag_still_open` (CLI,
`run_results.rs`, a JSON and a container under `.solvecraft`) and
`legacy_design_files_open_by_contents` (MCP `open`).

Designs record their format as `"format": "solidcraft/N"`. Files saved by builds up to 0.5 say
`"format": "solvecraft/N"`; `crates/doc/src/format.rs` (`version_of`) reads both prefixes and
upgrades them as usual (the file is re-tagged `solidcraft/N` when saved). Not
backward-compatible: builds up to 0.5 don't know the new tag and refuse files saved by later
builds. Test: `version_of` accepts both prefixes; legacy-tagged designs load and are re-tagged on
save. The container marker `solvecraft-container/1` of the #303 draft is accepted the same way
(`crates/io/src/design.rs`; test `draft_container_marker_remains_readable`).

## 3. Environment variables and folders

Every runtime variable is read through one helper, `solidcraft_geom::env` (`var`, `var_os`):
`SOLIDCRAFT_<NAME>` only. The shell entry points read `SOLIDCRAFT_*` only too
(`packaging/linux/AppRun`, `packaging/env.sh`).

Settings and recovery use the SolidCraft name:

| | Linux | macOS | Windows |
|---|---|---|---|
| Preferences, graphics settings | `~/.local/share/solidcraft` | `~/Library/Application Support/SolidCraft` | `%APPDATA%\SolidCraft\data` |
| Recovery (autosave) | `…/solidcraft/recovery` | `…/SolidCraft/recovery` | `%LOCALAPPDATA%\SolidCraft\recovery` |

Folders of releases before the rename are not read or copied. In the Flatpak sandbox these folders
live under `~/.var/app/<app id>/data`; for data kept under the app IDs of earlier releases, see
[Linux app ID](#linux-app-id). The copy helper is `solidcraft_io::adopt_legacy_dir`, used for
those (`adopt_legacy_settings`, `solidcraft_engine::recovery::default_dir`). Tests: `legacy_dir`
(copy once, never overwrite, old folder intact), `first_launch_adopts_the_previous_release_settings`,
`autosave_from_a_legacy_folder_is_listed_and_loads`, `recovery_dirs_are_named_per_platform`,
`stored_prefs_come_from_the_current_key_only`.

## 4. CLI and MCP

The CLI is `solidcraft-cli`; there is no forwarding binary under the old name. MCP
`serverInfo.name` is `solidcraft`, and clients set up with:

```sh
claude mcp add solidcraft -- solidcraft-cli mcp
```

Resources are listed as `solidcraft://design` and `solidcraft://commands`.

## Package IDs

| Package | Decision | Why |
|---|---|---|
| Flatpak app ID / Linux desktop ID | changed in 0.42 from `ai.storyteller.solidcraft` to `io.tangencylabs.solidcraft` | The project's own reverse-DNS domain. The `.desktop`, metainfo and MIME file names, the icon name, and the Wayland `app_id` / X11 class follow it. Existing installs are moved over; see [Linux app ID](#linux-app-id). |
| macOS bundle ID | changed to `ai.storyteller.solidcraft`, then to `io.tangencylabs.solidcraft`; the CLI's signing identifier is `io.tangencylabs.solidcraft.cli` (was `ai.storyteller.solidcraft-cli`) | No updater depends on it; the app is drag-installed and replaces the old `SolidCraft.app`. Settings live in folders named after the product, not the bundle ID, so they stay. macOS ties privacy permissions (such as access to Documents or Downloads) to the bundle ID, so it asks for them once more after the update. |
| MSI `UpgradeCode` | **kept** (also through the `io.tangencylabs` move; the Windows build sets no AppUserModelID and its ProgIDs `Solidcraft.Design` / `Solidcraft.Model` don't carry the app ID, so nothing there changes) | So the new MSI upgrades the old install in place. Product name is SolidCraft; the default folder becomes `Program Files\SolidCraft` (the major upgrade removes the old folder). A custom install folder isn't remembered across this one upgrade. |

## Linux app ID

Releases before the move to Tangency Labs used `ai.storyteller.solidcraft`; releases since use `io.tangencylabs.solidcraft` everywhere (Flatpak,
deb, rpm, AppImage, Snap, FreeBSD, Nix, and the macOS bundle). The settings and autosave folders
(`solidcraft` / `SolidCraft`) are named after the product, not the app ID, so outside the Flatpak
sandbox they don't move. The shims cover the earlier ID:

| Shim | Where | What it does |
|---|---|---|
| End-of-life rebase in the Flatpak repository | `packaging/flatpak-site.sh` | Each release's Pages deploy keeps the old `app/ai.storyteller.solidcraft/<arch>/stable` ref (mirrored from the previous deploy) and marks each with `flatpak build-commit-from --end-of-life-rebase=<old id>=io.tangencylabs.solidcraft` (once the repository has the new ref). `flatpak update` then says the old app is end-of-life and offers to replace it with the new one; accepting installs `io.tangencylabs.solidcraft`, uninstalls the old app, and Flatpak moves `~/.var/app/<old id>` to the new id's folder (leaving a symlink at the old path) on the first launch, so settings and autosaves come along unchanged. |
| AppStream `<replaces>` / `<provides>` | `assets/platforms/linux/io.tangencylabs.solidcraft.metainfo.xml.in` | Software centres treat the new id as the successor of `ai.storyteller.solidcraft` and of its `.desktop` ids. |
| `X-Flatpak-RenamedFrom` | `assets/platforms/linux/io.tangencylabs.solidcraft.desktop` (both old `.desktop` ids) | Desktops that honour it (GNOME Shell) keep favourites and pinned launchers pointing at the renamed entry. |
| Read-only access to the old Flatpak data folders | `--filesystem=~/.var/app/ai.storyteller.solidcraft:ro` in `packaging/linux/flatpak/io.tangencylabs.solidcraft.bundle.yml`; `solidcraft_io::legacy_flatpak_paths` (`PREVIOUS_APP_IDS`, newest first), used by `adopt_legacy_settings` and `recovery::default_dir` | When the new app was installed next to an old one (for example from a `.flatpak` bundle, which has no update feed) instead of through the rebase, its first launch copies settings and autosaves from the newest old app's folder that exists, as in section 3. The old folders are not changed. |
| Old AppImage menu entries | `packaging/linux/AppRun` | An AppImage's first run removes the `ai.storyteller.solidcraft.desktop` entry and icons that an earlier AppImage installed in `~/.local/share` (only entries it wrote itself), so the menu doesn't show the app twice. Test: `packaging/tests/apprun_test.py`. |

deb and rpm need no shim: the package (`solidcraft`) is unchanged, and an upgrade removes the old
`/usr/share/applications/ai.storyteller.*.desktop`, metainfo, MIME and icon files
because the new version doesn't ship them; the post-install script refreshes the desktop, MIME
and icon caches, so no stale menu entry is left. The Snap is unaffected apart from its
`common-id`: snapd names its menu entry after the snap.

Flatpak installed from a downloaded `.flatpak` bundle (no update feed): install the new bundle,
launch it once (settings and autosaves are copied), then
`flatpak uninstall --user ai.storyteller.solidcraft`.

**Removal:** keep the end-of-life refs in the Flatpak repository for at least six months after
the release that moved to `io.tangencylabs.solidcraft` and at least two minor releases; removing
them strands any install that hasn't run `flatpak update` since. The read-only filesystem grants
and `legacy_flatpak_paths` can go at the same time. `<replaces>`, `<provides>` and `X-Flatpak-RenamedFrom` are harmless and can stay.
Tests: `flatpak_twins_map_our_sandbox_data_to_the_old_app_ids`,
`first_launch_adopts_the_previous_release_settings`.

## Flatpak remotes added from the former website address

The feed has moved twice: from the old address, then from `bherbruck.github.io/solidcraft`
when the project moved to `docs.solidcraft.io` (#1920). A remote added from either address no
longer finds updates. Point it at the current one:
`flatpak remote-modify --user --url=https://docs.solidcraft.io/flatpak/repo/ solidcraft`
(use your remote's name), then `flatpak update --user`.

## Split pieces in designs saved before format 14

Builds before format 14 named the pieces a cut splits a body into in the old kernel's shell
order, and the design's later features name the piece they work on by that name (`Body1`,
`Body1 (1)`). SMLib orders pieces otherwise. Such a feature (`shell_piece_order` in the file)
names its pieces so its later features find them: each name goes to the piece the points those
features picked lie on. A name no later feature uses keeps SMLib's order. Designs saved since
format 14 name pieces after their faces and are not affected.

## Edge references after the kernel swap

Designs saved before the SMLib kernel replay their timeline on the new kernel. A face, edge or
vertex reference that no longer finds what it named is reported on its feature ("no longer
exists as it was picked; reselect it"). It is never picked again silently. The new kernel names
some faces differently. A fillet or chamfer edge reference is found at its saved pick point in
two such cases, and only where that point decides exactly one edge:

- One of the edge's two faces is gone, but its feature still made faces of the body (renamed,
  not removed). The edge is the one of the remaining face that the pick lies on, clear of its
  ends (#14959).
- A face is named after the faces around it (`F44:top#[F43:side:l7]`) and that neighbour list
  changed (the face still has one, a different one), so the name finds that face only by its
  stem or finds several faces. For example,
  joining one extrude over another's footprint names the walls it joins differently, and it can
  leave two faces of that stem. The candidates are the edges between faces answering to the
  name's two faces, at least one of them by a neighbour list that is not its own. The edge is
  the one candidate whose exact curve passes through the saved point, within the pick tolerance.
  If no candidate passes through the point, or several do, the reference asks to be picked again.
  A named face that was split into pieces is not renamed: an edge that split with it still asks.

Tests: `a_join_that_makes_the_body_bigger_leaves_round_walls_it_never_touched_alone`,
`a_chamfer_saved_under_a_top_faces_old_neighbours_is_found_at_its_pick`,
`a_chamfer_whose_old_name_and_pick_fit_two_edges_asks_again` (`crates/engine/tests/unit/face_name_tests.rs`).

Numbered round faces (#16602): 0.30.1 split a cylinder's or cone's round side into numbered pieces
(`F1:side#2`) and built a round tool's wall in several pieces (`F4:bore:side:1`, now
`F4:bore:side:0`), so a thread saved then names a face that is whole now. A cosmetic or modelled
thread finds the whole face when it is the only face of that stem, is a cylinder or cone, and the
saved pick lies on it (exact geometry, not the mesh). A pick off the face, or a stem that still has
several faces, asks to be picked again. The recovery applies to threads only: any other feature
(a projection, a shell, a hole, a plane) saved under such a piece would take in material the old
piece never covered, so it asks to be picked again, as does a flat numbered face unless its original
construction feature made it. Tests:
`a_thread_saved_under_a_numbered_side_piece_of_a_cylinder_is_found_at_its_pick`,
`a_modelled_thread_saved_under_a_numbered_bore_wall_is_found_at_its_pick`,
`a_shell_saved_under_a_numbered_side_piece_of_a_cylinder_still_asks_to_reselect`
(`crates/engine/tests/unit/face_name_tests.rs`).

Numbered pieces (#16535): 0.30.1 split a round face into numbered pieces (`F302:side#1`), and a
design saved then can still name a fillet or chamfer edge that way, though the kernel now builds
the face whole. The edge is found when the name without its piece numbers names exactly one edge
whose faces are each whole, and the saved pick lies on that edge. A pick on another edge, or a
face still in several pieces, asks to be picked again. Test:
`a_chamfer_saved_under_numbered_side_pieces_of_a_peg_is_found_at_its_pick`
(`crates/engine/tests/unit/face_name_tests.rs`).

Pieces of a folded panel's cap (#21300): where a Fold parts a sheet metal panel into pieces that
the faces around them do not tell apart (a round base flange's, whose rims are all one circle's),
releases up to 0.50.0 numbered the pieces of each cap by where they lie (`F2:top#1`, `F2:top#2`),
not exactly, and a sketch on them was refused. They are now named by the fold and its part
(`F2:top#[F30:fold:stay]`, the part the fold left; `F2:top#[F30:fold:1]`, the first part it
folded), exactly, and a sketch attaches to them. Each piece keeps its number by place as its former
name: a reference a design saved under such a number finds the same piece. A piece the faces around
it tell apart (`F2:bottom#[F2:side:r3]`) is named as before. Tests:
`every_flat_face_of_a_folded_round_sheet_takes_an_attached_sketch`,
`a_reference_saved_under_a_numbered_piece_of_a_folded_round_cap_finds_that_piece`
(`crates/engine/src/cmd/sheet_tests.rs`).

Numbered sheet faces with neighbours (#18807): releases up to 0.44.1 named a sheet feature's
faces by number, and a face told apart by the faces around it (a hole on a face that earlier holes
had cut) was saved with them, `F2:face:0#[F4:face:4,F4:face:5]`. A sheet feature now names its
faces after what made each, and the neighbours' numbers name no face. Such a reference finds the
face of that sheet feature its saved point lies on, as a plain `F2:face:0` does; a point on no
face of that feature, or on two, asks to be picked again. Test:
`holes_saved_on_a_sheets_numbered_face_with_its_neighbours_open_on_that_face`
(`crates/engine/tests/unit/cmd/sheet_upgrade_tests.rs`).

Tie numbers (#22230): faces that nothing else tells apart share a name and are numbered by where
they lie (`F44:top#1`, `F44:top#2`: both caps of an extrude with a start offset), and builds have
numbered them differently (0.47.0 and 0.49.1 swap the caps of some outlines). A fillet or chamfer
whose stored edge name finds an edge its saved pick does not lie on takes the edge the pick lies on
instead (exact curve, clear of its ends), when that edge's name differs from the stored one only in
such numbers, and only while the body's box is still the one the edge was picked on and no Move,
Align, or pattern or mirror of that body comes before the fillet in the timeline: a pick is not updated
when an edit moves the body, and could then lie on the other cap's edge (half a turn about the
box's centre keeps the box). A pick on the
named edge, or on an edge named otherwise, keeps the edge the name finds. Where only one of the
faces told apart by the number meets the edge's other face, the stored name finds no edge at all
(#22418: 0.43.0 saved a round on a flange's `bottom#1|…~1` edge, the cap that is `bottom#2` now):
the pick decides there too, under the same conditions, and without them the fillet asks for the
edge again. Other references to such
a face or edge (a sketch on a cap, a projection, a later feature on the round's faces) still follow
the number. Test:
`a_round_saved_on_a_start_offset_caps_edge_stays_on_the_edge_it_was_picked_on` and
`a_round_saved_with_the_other_caps_number_finds_its_edge_at_its_pick`
(`crates/engine/tests/unit/naming_history_tests.rs`).

Surface Loft walls numbered before #22436 (#22855): a loft with one tangent end numbered its one
wall (`F3:face:0`); it now names it after its section curve. A face saved as face 0 of a feature
that numbers no face now is found as the one wall that feature makes, when the saved pick lies on
it; a wall split into pieces at its section's joins counts as one wall, and the piece under the
pick is taken. Several walls, or another number, ask to be picked again. A tangent plane on that
wall keeps the side the wall faced when it was saved (from the first section to the next, crossed
with the first section's direction), which is not always the side it faces now; where that can't be
read any more (on a body sewn together with other faces, for one), the plane says so. Tests:
`what_stands_on_a_tangent_plane_saved_by_0_50_0_stays_on_its_side_of_the_loft_wall`,
`what_stands_on_a_plane_through_a_point_of_the_saved_loft_wall_stays_on_its_side`
(`crates/engine/src/tests/surface_loft_tangent_ends_saved.rs`),
`plane_tangent_keeps_a_tangent_loft_wall_saved_by_number` (`crates/engine/tests/unit/construct_tests.rs`).

Which way tie numbers count (#38805): builds up to 0.75 chose the axis at every rebuild, the one the
faces spread furthest along, so a changed dimension could swap `#2` and `#3`. The feature that
numbered the faces now keeps the direction (`piece_axes` in the file) for each such name in a
feature's picked faces and edges, planes, construction references, sketch links and Align frames. A
design saved before has none: it is read from the numbers the faces have as the design opens, so
nothing moves then, and later changes keep the numbers. A design an earlier build had already
swapped opens as it was saved. Test:
`numbered_pieces_keep_their_numbers_when_a_dimension_changes`
(`crates/engine/tests/unit/naming_history_tests.rs`).

Faces a shell and a hole left without a name (#3438): up to 0.80 the flat wall a Shell raises on an
edge of its opening beside a round, and the flat face over a hole that reaches in under a wall
beside it, were named after the face they lay on or by their number (`F4:face:3`). They now have
names of their own, `F4:blend(…)` and `F5:roof` or `F5:far_roof`. Each face still answers to the
name it had, and so does a face beside them that was told apart from its like by the old name, so a
saved reference finds its face. The old name also stood in the names of what later features made
of the face: a chamfer or a round on it, the pieces a split or a cut left of it. Where a body has
such a face, its names are worked out a second time as those versions did, and a saved reference is
compared with both; one that could mean two faces is refused as before. Tests:
`the_wall_at_a_rounds_end_and_the_face_over_a_hole_answer_to_the_names_older_designs_hold`,
`a_sketch_on_the_chamfer_of_a_wall_at_a_rounds_end_opens_as_an_older_design_saved_it`
(`crates/engine/src/cmd/sketch_face_tests.rs`) and
`what_is_made_of_a_shells_end_wall_answers_to_the_names_designs_saved`
(`crates/doc/src/history_names_tests.rs`).

Round edge numbers (#14479): where a fillet or chamfer rounded one of several edges between the
same two faces (`F2:side:c1|F2:side:l1~2`), 0.30.1 wrote an edge of that round in the older form,
with the round's edge number at the end (`F2:top|F3:blend:F2:side:c1|F2:side:l1~2`). That form
reads a trailing number as the whole edge's, so such a name finds no edge as read. A fillet, a
chamfer or a Sketch Project link then reads the number as the round's edge, and takes the one
edge between the other face and a face answering to that round whose curve the saved pick lies
on. A blend of several edges between the same two faces names each of its faces after all of
them, so the pick, not the number, tells those faces apart. A pick on an edge between other faces
asks to be picked again, and so do other references (holes, joints, construction geometry) with
such a name. Test:
`a_chamfer_saved_on_a_rounds_edge_with_its_number_at_the_end_is_found_at_its_pick`
(`crates/engine/tests/unit/face_name_tests.rs`).
