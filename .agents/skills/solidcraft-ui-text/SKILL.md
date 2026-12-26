---
name: solidcraft-ui-text
description: "Use when adding or changing any user-visible text in SolidCraft: a label, tooltip, message, command label or a new language. Covers message catalogs, sorted lists, locales, UK English, signs and terminology."
---

# UI text and translations

Translations are embedded, for offline use. Long form: `docs/localization.md`.

## Adding a message
1. Add the id and English text in a new pending file (below); edit a catalog (`assets/locales/*.json`) only to change an existing message. Keep the id when you change wording.
2. Read it with `tr!("ui.saved", path = &path)`, placeholders by name, or `tr!(app, ..)` for the app's language; the compiler checks id and names. A run-time id uses `tr_by_id`. Translate whole sentences with punctuation, so arguments can be reordered. Avoid `app.tr_label` (for old tables).
3. Command labels live under `cmd.<command id>`; `cargo xtask i18n --add-missing` writes the ones that are missing into `en.json`.
4. Add the UK spelling to `assets/locales/en-GB.json` when the US spelling differs (Centre, Colour, Licence, ...). That file holds only the differing messages.
5. New labels need `en`, `ar`, `he`, `ja`, `vi`, `zh`, `de` and `ko`. The complete catalogs (`ar`, `he`, `ja`, `vi`, `zh`) require every English key; others fall back to English. `cargo xtask i18n` reports gaps; tests reject gaps in complete catalogs.
6. Run `cargo xtask lists --fix` before committing, then `cargo xtask i18n`.

## Sorted catalogs
Catalogs have one message per line, sorted by unique id; `cargo xtask lists` checks it, also in CI. PRs that change neighbouring messages collide: rebase and run `--fix` again.

## Signs
Text shows the sign itself (`−` `×` `±` `°` `⌀` `…` `mm²`), in Rust code too: [Signs](../../../docs/localization.md#signs). `cargo xtask lists` refuses `...`, `+/-`, `mm2` or `-5` in catalogs and pending files.

## Pending locale files
New strings go in a new `assets/locales/pending/<slug>.json` (lowercase, dashes, named after the change). It maps a locale code to `{"message id": "text"}`: English and what you can translate; the rest falls back to English. An id already in the locale's catalog or another pending file fails the build. Do not sort or fold these files: the app and the checks read them too. `cargo xtask fold-pending` runs on `main`, never in a PR. New ATTRIBUTION.md rows go in a new `attribution/pending/<slug>.md`, never into the table. See each folder's README.

## Other sorted lists
- Languages (`crates/ui-egui/src/i18n.rs`): one per line, English first, then by id (tested). A new one: a catalog and a registration there.
- `mod` lines: one per line, in the sorted group they belong to.
- `docs/features.md` and `THIRD-PARTY-LICENSES.txt` are generated on `main` after each merge: never edit or regenerate them in a PR.

## Wording
Use the terms in the glossary (`docs/book/src/reference/glossary.md`); words with several meanings (Construction, Flat, Round, Normal, Gap, Clearance) have one catalogue entry per meaning. A new idea adds its glossary term. Command labels are Title Case, other text sentence case. Tests also require tabs, panels, menu labels and command labels to be in `en.json`.
