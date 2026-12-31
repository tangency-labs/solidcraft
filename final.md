# What changed
- `apps/solidcraft-web/src/reopen.rs` (new): the notes of links being opened, as plain Rust.
- `apps/solidcraft-web/src/linked.rs`: notes the link before the download, removes the note 5 s after the design is shown or when opening fails or is cancelled; draws the embed's message and button.
- `apps/solidcraft-web/src/main.rs`: a page that finds the note for its link starts on the Start page. Tests are in its existing test module.
- `crates/ui-egui/src/home.rs`: the Start page's message and Try again, with a test.
- Texts (en, ar, de, he, ja, ko, vi, zh), attribution row, one sentence in the install reference.
- Saved results don't change: no result note.

# Unproven
- Nothing was compiled or tested: the build queue refuses SolidCraft jobs. `linked.rs` and the start code build only for wasm, so the native tests don't compile them; CI's WebAssembly job does.
- Not tried in a browser or on a phone, and no screenshots. That a phone's browser keeps the tab's storage when it ends the page is assumed.
- The web app has no path that opens a recovered design by itself (it always asks), so only `?open=` is covered.

# What shows it
No CLI script shows it: it is browser behaviour. Unit tests: `cargo test -p solidcraft-web --bin solidcraft-web link` and `cargo test -p solidcraft-ui-egui --lib a_design_link_that_ended_the_page`.
By hand: open `?open=<link>`, and reload within 5 s of the design appearing. The Start page asks. Press Try again, wait over 5 s, reload: the design opens by itself. Repeat with `&embed`.
