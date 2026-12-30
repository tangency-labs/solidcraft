# Review markups

Mark what needs changing on a design, leave a note and pictures, and hand the set to a person or an agent: "open the design, read the markups and do as they say". The one who works through them changes the design with the usual commands, then closes each markup as done or not done, with a reason. A markup's note, thread and anchor never enter the design: it names one or more faces, edges or vertices, a body, a feature or a component and owns none of them, so writing them changes neither the design file nor its undo history. Its pictures are the one exception: their bytes are entries of the design, the way a canvas's image is.

## The set

- Beside the design: `bracket.sc` has `bracket.sc.markups.json`, and its lock in `bracket.sc.markups/`. Every command takes `set` to use another file (its name ends with `.markups.json`); a design with no file yet needs one.
- The file is plain JSON, written without indents, readable without the app: `format`, `next_id` and `markups`. A markup has an `id` (never used again) and a `guid`, a `status` (`open`, `resolved`, `rejected`), its `thread`, its `anchor`, the `view` it was marked from (the orbit camera's target, yaw, pitch, distance and field of view), its `images`, `by` (who made it: the reviewer), `made` and `changed` (Unix seconds), and while closed, its `outcome` (`by`, `reason`, `at`).
- The thread is what was said, oldest first: the note is its first message, then each reply. Closing with a reason puts the reason in the thread too. A message from anyone but the markup's maker is at most 280 characters; a longer one is refused whole, never cut, with an error that says the limit, its length and how far over it is. The maker writes up to 4,000. Only the maker changes the note; anyone may reply, pin it again, close it or reopen it.
- On desktop, every write is one step under a lock on `<set folder>/lock`: read the file as it stands, change it, check the whole set, write it whole (beside it, flushed, then renamed into its place). Two writers, the window and an agent, never lose each other's changes, and a killed writer leaves the last whole file.
- The reader accepts formats 1–4. Multiple targets and vertices require at least format 2. Geometry hints and pin history require at least format 3. A saved circular arc or sampled edge outline requires format 4. Older builds refuse the whole set when the format exceeds their version. Keep a copy if you work with an older build. A set with a higher number, made by a newer SolidCraft, is refused with a message and left as it is. A key the format does not know is refused too, since a write puts the set back whole and would drop it.
- Limits: 2,000 markups, 200 messages a thread, 200 target changes per markup, 8 pictures a markup, 16 MiB a picture, 1 GiB of pictures a set. A picture is a PNG or a JPEG by its first bytes.
- Pictures: `markup.image` puts a picture's bytes in the design as an entry of its own, `markups/<guid>.png` or `.jpg` in the design container (never Base64 text), one undo step, like inserting a canvas, and the set names the entry. They are saved with the design: until it is saved, and after an undo past attaching one, the set names a picture the design does not hold (`markup.list` says `in_design: false`, and the card leaves its square empty). A plain `.json` design can't hold them and refuses to save until it is saved as a container.
- In the standalone browser app, the review stays in browser storage. Save an uploaded design first. For a file on the computer, reopen it from **Recent** in the same browser profile. Picking the file again can give it a new file handle and a separate review. The browser never saves comments through the design file handle. Browser designs whose names start with `disk-` use an extra dash in the review name to keep them separate from disk handles.
- Standalone pages use Web Locks to compare the saved review with the version they opened or last saved. If another page saved first, the stale page keeps its edits in memory and offers an `unsaved-*.markups.json` download. Check the download before reloading and reconcile the two files manually. Without Web Locks, the browser offers the same download instead of overwriting storage.
- In an [editing embed](browser-api.md#keeping-review-comments-with-a-design), the host can load and save the same review file on a server. The review travels separately from the design.

## What a markup is on

`markup.add` takes one of the anchors below. With no explicit anchor it uses the supplied `view`, then the current selection.

To mark several places together, pass `targets` to `markup.add` or `markup.edit`. Give 1–500 distinct solid face, edge or vertex picks in `select.set` item format. The first pick places the pin. Editing the text alone keeps the whole group. A new anchor or target list replaces the whole group.

For geometry, `markup.list` reports each target's `anchor`, `found` and, when available, a current `item` for `select.set`. Check every target before acting on a comment. The top-level `anchor` and `found` describe only the first pick.

| Given | Anchor | Kept |
|---|---|---|
| `face` (+ `body`, `at`) | the face | the body, the feature that made it, the face's lasting name (as `model.faces` lists it), the point marked, the active configuration |
| `edge` (+ `body`, `at`) | the edge | the same, with the edge's name (as `model.edges` lists it) |
| `body` + `at` | the face of the body the point lies on | as `face` |
| `body` | the body | the body, the feature that made it |
| `at` | the face of any body the point lies on, else the point | as `face`, or the point |
| `feature` | a feature of the timeline | its id and name |
| `occurrence` | a placed component | its occurrence path and name |
| `view` | the view itself | |

Which face a point lies on is decided with exact geometry, the B-rep's own faces, never the display mesh; so is where a face is now.

## Where it stands now

`markup.list` says of each anchor where it stands in the model now (`found`):

- `anchored`: it is there, and the point marked still lies on it.
- `moved` means the target moved from the marked position. `at` is the nearest point of it now, `was` where it was and `moved_by` how far apart they are. A face made taller by a rebuild keeps its markup.
- `hidden`: it is not in the model now, but the features that make it are still in the design: the history marker is before one of them, one is suppressed, or another configuration is active than the one it was marked in. `why` says which. Rolling forward, unsuppressing or switching back shows it again.
- `gone`: what made it was deleted or replaced; `why` says what it was, in words that name no id.
- `uncertain` means the saved pick has no unique match. It carries `was` and `why`. There is no selectable `item`. Other verified picks in the group remain available.
- `unchecked`: it could not be measured.

A body renamed since is found again by the feature that made it, and a face or an edge by its name among that feature's bodies, or where it was marked once its body is joined into another. A body another feature made, given a deleted body's name, does not take over its markups.

[Kept measurements](kept-measurements.md) find their faces, edges and bodies with the same code.

On a regenerated import, a face number can refer to a different hole. SolidCraft looks for a unique match within the identified body. It checks the saved point and available geometry (plane normal, cone, circle, arc or line). For a resized cylindrical wall it checks axis, wall side, trimmed centre and area divided by radius. For a full cylindrical wall, the current radius can differ by up to 25% from the saved one. A resized partial wall may need reattachment. Older face and edge picks without geometry require the saved name and a point still on the target. Keep the same coordinate system when replacing the model.

## Pin history

Review a changed target with `markup.list`. To reattach it, verify the replacement picks on the current model, then call `markup.edit` with the markup's `guid` in `markup`, the complete `targets` array, `by`, and its `target_revision` in `if_target_revision`. An optional `reason` of up to 280 characters explains the change. If another writer has already moved the pin, the revision check refuses the edit. Read the markup again and check the new targets.

Each explicit change to the saved anchors adds one entry to `history`, oldest first. Each entry holds `previous` (the old anchors), `by`, `at` (Unix seconds) and any `reason`. The replacement is the next entry's `previous`, or the current saved anchors for the latest change. A model rebuild, reply, status change or view edit leaves the target revision alone. Moving a pin keeps the thread, pictures and status.

Open **Pin history** on the card to inspect the latest change. Use the arrows for earlier changes. The overlay uses the recorded 3D positions. Orange rings mark previous picks and green dots mark replacements. For equal-sized groups, dotted connectors indicate mutually nearest points when the match is unique. They are a visual aid. The solid model underneath stays current. Choose **Exit pin history** or press **Esc** to return to the usual pins. Opening and closing the overlay leaves the camera, selection and design unchanged.

Dotted outlines show the old edges even when the model has changed. Straight edges, full circles and circular arcs use their saved geometry. For other curves, such as ellipses and splines, SolidCraft saves a preview of up to 64 points per edge, rounded to 0.001 mm. These points are only for drawing. Matching and selection use the original unrounded pick and any geometry hints. Faces and edges without a saved outline still show the pick marker.

By default, `markup.list` leaves the preview points out of both current targets and history. Pass `{"include_samples":true}` to get the `samples` arrays.

## Commands

| Command | Does |
|---|---|
| `markup.list` | the set, each markup with its thread, anchor, `found`, view, pictures and outcome; `status` keeps one status |
| `markup.add` | a new open markup with its note (`text`), on what the call names |
| `markup.edit` | changes the note (its maker only), pins it again, or changes its view |
| `markup.reply` | adds a message to the thread |
| `markup.image` | attaches a picture from a PNG or JPEG `file` (its bytes go in the design) or takes one off (`remove`) |
| `markup.resolve`, `markup.reject` | close an open markup as done or not done, with a `reason` |
| `markup.reopen` | opens a closed one again, with an optional `reason` |
| `markup.delete` | takes a markup away, and its pictures out of the design |

A markup is named by its number or its guid (`markup`). `by` says who writes; without it, `agent`. Each has input and output schemas (`engine.describe`). They need no window and open no dialog, so they run the same from a script on the design (`solidcraft-cli run review.json --in bracket.sc`), MCP and the control channel:

```json
{"commands": [
  {"command": "markup.list", "params": {"status": "open"}},
  {"command": "markup.resolve", "params": {"markup": 3, "reason": "Wall now 4 mm"}}
]}
```

## In the window

**Review** (`view.review`, on the Inspect tab) shows the Review list and the pins; it is off until you turn it on. The window reads and writes the set only through the commands above and reads it again whenever the file changes, so a markup an agent adds or closes shows within a moment. Each pin stands where its markup is on the model and is coloured by where it stands: open, gone, done, rejected, or hidden here. The filter in the list decides which pins show, and the eye hides them all.

- In a saved design, select faces, edges or vertices. Right-click one of them and choose **Add review comment**. The card keeps the original picks while you select other geometry. **Use current selection** replaces them. Ctrl+Enter adds the note and Esc cancels.
- Hover over a row to preview its targets. Click to keep them highlighted. **Select** selects the available targets. If a reference is missing or marked **Check pin location**, select the complete replacement group and choose **Replace all targets**.
- **Mark this** (or M while Review is on) puts a new markup on the face, edge or corner under the pointer; the card that opens takes the note and adds it. Esc or Cancel leaves nothing behind. With Review off, M stays Move/Copy.
- Clicking a pin or a row opens its card: the thread, a reply, **Go there** (back to the view it was marked from), **Select**, pictures (**Screenshot** of the view, **Attach** a PNG or JPEG), and Resolve, Reject or Reopen with a reason.
- A markup on no point (the view, a feature or a component) is a row in the list only.
- A design that is not saved yet has no set: Mark this waits for a file.

## Tests

`crates/io/src/markups_tests.rs` tests the file: a frozen format 1 set, a newer one refused and kept, unknown keys refused, the one check, two writers at once and pictures. `crates/engine/src/cmd/markups_tests.rs` tests the commands: a round trip that leaves the design and its undo history alone, anchors from a call, the selection and the view, a rebuild that keeps a face's markup and says where it moved, a face hidden by the history marker, a suppression and a configuration and gone once deleted, the reply limit, pictures in the design and their undo step, two sessions writing at once, and hostile values in every key. `crates/ui-egui/src/review_pins_tests.rs` tests the window: M on a face and the card adding it without touching the design, Esc and Cancel, a pin click that selects nothing under it, reply, resolve and reopen from the card with an agent's write showing, the filter and the eye, a pin behind the history marker, M with Review off and with no file, a screenshot cut to the view, and no re-listing while nothing changes.
