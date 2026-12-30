# Browser command API

After the browser app starts, `window.solidcraft` controls the design open in that tab.
Calls use the same command ids, parameters, control handlers and undo history as the desktop
control channel. No separate engine or server is started.

| Call | Result |
|---|---|
| `solidcraft.request(method, params?)` | Any [control method](control-protocol.md), such as `ui.inspect`, `document.inspect` or `engine.batch` |
| `solidcraft.execute(command, params?)` | Run an engine command without opening its interactive dialog |
| `solidcraft.commands()` | Discover commands, their parameters and current enablement |
| `solidcraft.inspect(params?)` | Inspect the active document, optionally with `{measure: true}` |
| `solidcraft.buttons()` | The mouse buttons the app holds now, as a pointer event's `buttons` bitmask (1 primary, 2 secondary, 4 middle); returns at once, not a promise |

Every call but `buttons()` returns a promise. It resolves to the control reply's `result`, or rejects with an
`Error`. Omitted or `null` parameters become `{}`. Parameters must be JSON serializable and
at most 16 MiB of JSON. At most 256 requests may be pending; excess requests reject without
running. Requests run on the UI thread between frames. A hidden or suspended tab can delay
completion; keep it active while driving the app. A reload ends the session and its pending work.

In the browser's developer console, on an empty design:

```js
await solidcraft.commands();
await solidcraft.request("ui.home", {open: false});
await solidcraft.execute("solid.box", {
  length: 30, width: 20, height: 10, body_name: "Browser API box"
});
await solidcraft.inspect({measure: true});
await solidcraft.execute("edit.undo");
await solidcraft.execute("edit.redo");
await solidcraft.request("ui.inspect");
```

An agent with JavaScript evaluation access to this tab can make the same calls. The API does
not register WebMCP tools or expose a network listener. Scripts executing in the page can use
the API with the page's browser permissions. File paths refer to the browser's virtual file
system, not arbitrary files on the user's computer. Native-only operations remain subject to
the browser host's limitations; this API does not grant desktop filesystem or window access.

Call `file.save` and `file.save_as` with standalone `solidcraft.execute` requests. For a file in
browser storage or on the computer, the promise settles after the host finishes writing.
Explicit virtual paths such as `/upload/` stay in memory for the current page. The files the app
keeps for itself in browser storage (`/opfs/recovery.sc` and the kept copies of unsaved designs)
are refused as a place to save or export to.

## A host page that keeps the designs

`?embed=editor` runs the app as an editing embed: the ribbon, browser, timeline and properties,
without the application bar or start page, and with nothing kept in the browser. A page that
frames it from the same origin reaches this API as `frame.contentWindow.solidcraft`, keeps the
designs itself and moves them with three [control methods](control-protocol.md):

```js
const app = frame.contentWindow.solidcraft;
const kept = await app.request("document.export"); // {document_id, name, revision, dirty, format: "json", text}
// ...the page stores kept.text, and says so:
await app.request("document.saved", {document: kept.document_id, revision: kept.revision});
// ...and later puts it back, timeline and parameters as saved:
await app.request("document.import", {text: kept.text, name: "Bracket"});
```

While several designs are open and the one shown has unsaved changes, `document.import` is not run
unless it names that design in `document`: it would drop those changes. `file.new` and `doc.recover`
are not run over unsaved changes at all: save the design first, or close it with `document.close` and
`discard: true`.

The 16 MiB limit on parameters applies to `document.import`'s `text`. A design that links other
design files keeps those links as paths; the files themselves are not in `text`.

### Keeping review comments with a design

An editing embed can also use the host's `.sc.markups.json` [review file](review-markups.md).
Once the design has opened, load its review separately. For a new set use
`{"format":1,"next_id":1,"markups":[]}`. The host chooses the file using the design it opened.

```js
const {document_id} = await app.request("document.revision");
const loaded = await app.request("review.import", {document_id, text});
// On a "solidcraft-review-changed" event from frame.contentWindow:
const review = await app.request("review.export", {document: document_id});
// ...write review.text to the host, then acknowledge that exact version:
await app.request("review.saved", {
  document: document_id, document_id: review.document_id, revision: review.revision
});
```

Keep the document ID with the file you opened. Passing it as `document` lets a save
finish in the original tab if the user switches tabs. The `document_id` and `revision`
from the export must still match that tab's review. Import only into the active tab.

The event covers background tabs too. It carries no review data and may cover several
edits together. On each event, export the reviews for the documents the host manages
and save the ones marked `dirty`. Serialize writes and use the host's own file version
(for example an HTTP ETag) to detect other writers. The review revision belongs to this
editor session only. If a newer edit arrives during a write, the acknowledgement fails.
Export again and save the newer version. On a conflict keep the local edits available.
To refresh a clean review, pass its last known `revision` to `review.import` with the new text.
The editor refuses to replace unsaved changes or an unfinished comment. A pending review
also blocks closing the tab or restoring a checkpoint from a different design until
the host acknowledges the save. The editor requests the browser's leave-page warning
while a review is pending in any tab. Browsers can suppress that warning, so the host
should save on the change event. An explicit
`document.close` with `discard: true` drops the pending changes.

The browser limits a request to 16 MiB. The editor checks the review as an escaped JSON
string and reserves 512 bytes for the other fields. It refuses an oversized edit before
changing the review, so the saved text can be imported again.

Review edits leave the design's revision and undo history alone. Saving the design does
not save the review. Adding pictures or deleting a comment with pictures is unavailable here because the design holds their bytes.

## Verify a browser build

Build the app with `trunk build` in `apps/solidcraft-web`, then run from the repository root:

```sh
cargo xtask web-api-test --site dist/web
```

The test starts a local server and headless Chrome, discovers commands, creates a box in the
live document, checks undo and redo, and verifies error handling and the pending-request limit.
It also checks that Ctrl+Tab and Ctrl+Shift+Tab are left to the browser, which switches tabs with them.
It checks that the app's mouse buttons follow the browser's after chords (two buttons held
at once), a drag let go outside the window, a release the page never heard of and the window losing focus,
and that the focus moving inside the page (to a text field's hidden input and back) lets go of none.
Last, in a tab of its own, it makes the drawing milestone's test plate and its drawing by commands
(`examples/acceptance/drawing_m2.json`) and exports the sheet as SVG and PNG. It then starts the app
again with the design put back (`document.export`, `document.import`): the drawing reads and exports the same.
Set `CHROME` to a Chrome or Chromium executable if it is not installed in a usual location.

For a short startup check, use `cargo xtask web-api-test --smoke --site dist/web`.
It starts a separate headless Chrome with a fresh profile and reports early JavaScript or wasm errors.
It creates a synthetic 30 × 20 × 10 mm box, saves it, opens the saved design and checks its
6000 mm³ volume. It then changes the camera three times and requires different frames through
`ui.screenshot`, whose request tokens identify frames painted after each camera command.
Each run uses a free local server port; it never controls an existing browser.
The smoke runs in the WebAssembly job in the merge queue, for a group that touches the web app or
what it builds from, and nightly; pull requests skip it so their CI stays fast. The full API and offline tests still run in Pages.
