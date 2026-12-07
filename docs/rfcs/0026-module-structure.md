# RFC 0026: Module structure: smaller files, visible dependencies, shared code in the right layer

| | |
|---|---|
| Status | Draft, open for comment |
| Started | 2026-12-07 |
| Apps | SolidCraft (`crates/`); not `solidcore/`, which has its own RFCs (0003, #25068) |
| Discussion | the pull request that adds this file, then one issue per step |
| Related | #27595 (the measurements), #27594 (file-path comparison in the wrong layer), #15031 (kernel coupling), #25068 (solidcore crates) |

This RFC proposes how to clean up the structure inside SolidCraft's largest crates a little at a time,
without stopping feature work. It asks maintainers and contributors to agree on the measures, the limits
and the order before anyone splits a file. Nothing here is built yet.

## 1. Summary

The crate layering is enforced and is improving (`cargo xtask layers`, the kernel-coupling ratchets).
Inside the crates the picture is mixed. Most files are small and import little. A few dozen files have become
hubs: thousands of lines long, importing a large part of their crate, and doing several jobs.

The proposal has three parts:

1. **Measure and ratchet.** A shrink-only list, like `xtask/kernel-coupling.txt`, records each large
   file's size and imports. A PR may not make a listed file bigger, and a new file may not pass the limits.
2. **Split by job, one file per PR.** No behaviour change, no changed numbers, files moved whole where
   possible so `git blame` survives.
3. **Push shared helpers down.** When a split finds code that a lower crate also needs, the code moves down
   a layer. It is not copied.

## 2. Why now

**The hubs.** Measured on `main` at bb9874de54. Lines are non-blank, non-comment lines with every
`#[cfg(test)]` item removed; imported items are top-level `use` names, each name in braces counted once
(details in #27595):

- 2,979 files. The median file has 145 lines of code.
- 68 files are over 2,000 lines, and 10 are over 5,000. The longest are `doc/src/eval.rs` (23,832),
  `ui-egui/src/viewport.rs` (11,300) and `ui-egui/src/dialogs.rs` (11,007).
- 167 files import more than 30 items. `engine/src/cmd/sketch.rs` imports 152.
- Some files name other modules by full path inline instead of with `use`. `ui-egui/src/viewport.rs` uses
  452 distinct inline `crate::` paths and `dialogs.rs` 359. Those dependencies don't show in the import list
  at all.

**How code is written here.** In September to December 2026, 59% of the non-merge commits on `main` carry
an AI agent's trailer, almost all of them Claude Code. Unmarked commits may be agent-written too, so this is a
lower bound. In the month to 2026-12-07, 6,999 pull requests merged.

Agents, and people in a hurry, put code where they are pointed. They reuse a helper when they can find it and
reach it. When the helper lives in a layer they cannot depend on, they write it again. #27583 was one case:
the Start page's recent designs compared file paths as plain text, while a Windows-aware comparison already
existed in another module of the same crate. #27594 lists more copies in `engine` and `io`, which cannot
reach the helper because it lives in the user interface crate.

At this rate a structural problem grows by hundreds of commits a week. A ratchet that stops growth costs little
and helps at once. A big rewrite would conflict with everything in the merge queue.

## 3. Principles

These restate familiar design rules (often called SOLID) in terms that a check or a reviewer can apply.

1. **One job per module.** A module's doc comment says what it does in one sentence. A second "and"
   suggests a second module.
2. **Dependencies point down.** Inside a crate, as between crates, a lower module never names a higher one.
   The user interface calls the engine; the engine never calls the user interface.
3. **Dependencies are visible.** A module states what it uses in its `use` lines. Long inline
   `crate::a::b::c` paths hide coupling from the reader and from any check.
4. **Shared code lives once, at the lowest layer that needs it.** If a lower crate needs a helper, the
   helper moves down. A copy is a defect.
5. **Seams are narrow.** Where one area talks to another, it goes through a small, named surface: a trait,
   a command, a facade module that only re-exports. It doesn't reach into the other area's internals.

## 4. Measures

For each `.rs` file outside test folders, with every item under `#[cfg(test)]` removed (a `syn` parse, so a
test-only helper near the top of a file does not hide the rest of it):

| Measure | How it is counted | Proposed limit |
|---|---|---|
| Lines | Non-blank, non-comment lines | 2,000 |
| Imported items | Names brought in by top-level `use`, each name in braces counted once, plus distinct `crate::module` paths written inline | 40 |
| Exempt | Facade modules that only re-export (`pub use`), generated files, data tables | none |

The limits are a starting point for discussion (§9). With them, 68 files (about 2%) are over the line limit
and 188 over the import limit today, which keeps the list short enough to work through.

## 5. The ratchet

A new `cargo xtask module-size`, in the style of the existing `xtask/kernel-coupling.txt`:

- `xtask/module-size.txt` lists every file over a limit today, with its line count and imported items.
- A PR fails the check if a listed file grows on either measure, or if an unlisted file passes a limit.
- A PR that shrinks a listed file updates its row, and the check tells the author how to do that. The file
  only shrinks.
- `cargo xtask ci` runs the check when Rust files change.

A file that must grow for a real reason (a new command in a command family, say) can be split first, or a
maintainer can raise its row in the same PR with a one-line reason.

## 6. Catching problems when a PR is opened

Cleaning up old code helps only if new PRs don't add the same problems back. Four checks, from the most
certain to the least. The certain ones fail CI; the heuristic ones only comment, so they never block a correct PR.

| Check | What it catches | How | On a hit |
|---|---|---|---|
| Size ratchet (§5) | A hub file that grows; a new file past the limits | `cargo xtask module-size`, counting lines and imports with `syn` as the other xtask checks do | Fails CI |
| Module layering | A lower module that names a higher one inside a crate (for example an `engine` model module that uses a command module) | Write down the module order for `ui-egui` and `engine`, as `docs/layers.md` does for crates; extend `cargo xtask layers` to read each module's `use crate::…` lines and inline paths | Fails CI, with a shrink-only list for today's exceptions |
| Known helpers | Code that redoes a job a shared helper already does, for example comparing file paths with `==` instead of the `io::vfs` helper (#27594) | A short table of "use this helper, not this pattern" rules, checked with `syn` on the changed files, with an allow list | Fails CI for the listed patterns only |
| Near-duplicate code | A new function that repeats an existing one | `cargo xtask clones` on the changed files: normalise each new or changed function's tokens (names and literals blanked), hash short runs of tokens, and compare with every function in the workspace. Report pairs above a similarity threshold, with both locations | Posts a comment; doesn't fail |

Two softer measures support them:

- **Review instructions.** A CodeRabbit path instruction for `crates/**`: for each new helper function,
  look for an existing function that does the same job, and flag a copy or a helper placed above the layer
  that needs it.
- **Agent instructions.** A line in `.agents/skills/` (open question 4): search for an existing helper
  before writing one; if it can't be reached from where you are, move it down a layer instead of copying it.

None of these catches every case. The size ratchet and the layering check are exact and cheap, so they come
first (step 1). The clone check needs tuning on real PRs before anyone relies on it, so it starts by only
commenting.

## 7. The plan, step by step

Each step is its own issue, so several people can work at once. Steps 0–2 come first; the splits in step 3
can run in any order after them.

| Step | What | Size |
|---|---|---|
| 0 | Agree on this RFC: the measures, the limits, the exemptions, the order | discussion |
| 1 | `cargo xtask module-size` and its list, recording today's numbers. No code moves. | one PR |
| 1b | Module order for `ui-egui` and `engine`, checked by `cargo xtask layers`, with a shrink-only exception list | one PR, after a short discussion of the order |
| 1c | `cargo xtask clones`, commenting only; tune its threshold on a month of PRs | one PR, then tuning |
| 2 | Move the file-path comparison into `io::vfs` and switch `engine` and `io` to it (#27594). This is a small first case of "push shared code down". | one or two PRs |
| 3a | `ui-egui`: replace long inline `crate::` paths with `use` lines in `viewport.rs`, `dialogs.rs`, `toolbar.rs`, `context_menu.rs`, `documents.rs`. No moves, only visibility. | one PR per file |
| 3b | `ui-egui/dialogs.rs` and `dialogs_assembly.rs`: one module per dialog; `viewport.rs`: drawing, picking and input apart | one PR per dialog or area |
| 3c | `engine/cmd/features.rs`, `cmd/sketch.rs`, `cmd/sketch_modify.rs`, `cmd/file.rs`: one module per command family | one PR per family |
| 3d | Files that import over 100 items (`engine/cmd/sketch.rs`, `cmd/features.rs` and others): find why; a facade or a narrower seam may be the fix rather than a split | investigation, then PRs |
| 3e | `doc/eval.rs` (23,832 lines) and `doc/document.rs`: separate evaluation stages, the data model, and lookup and editing helpers. These are the largest and most central files, so they go last and need a short design note on their own issue first. | design note, then PRs |

### Rules for every split PR

- One file, or one group of closely related files, per PR.
- No behaviour change. Tests, goldens and the wasm build stay as they are; no number moves.
- Move code whole where possible, so git detects the rename and `git blame` survives. Don't reformat lines
  you didn't move.
- Update `xtask/module-size.txt` in the same PR.
- The PR title names the file and says "no behaviour change".

## 8. Non-goals

- No rewrite and no new architecture. The crate layout stays; this is about the inside of the crates.
- No style rules beyond the measures above.
- No work in `solidcore/`; RFC 0003 and #25068 cover it.
- No deadline. The ratchet stops things getting worse from day one; the splits happen as people have time.

## 9. Open questions

1. **Limits.** Are 2,000 lines and 40 imported items right? Should test files have a limit too?
2. **Inline paths.** Should inline `crate::a::b` paths count as imports, as proposed, or have a separate,
   lower limit?
3. **Module-level layering.** Should the order of modules inside `ui-egui` and `engine` be written down and
   checked, as `docs/layers.md` does for crates? That would catch an engine module that reaches up into a
   command module.
4. **Agents.** Should the agent skills (`.agents/skills/`) say "search for an existing helper before writing
   one, and move it down if you can't reach it"? The ratchet catches size, not copies.
5. **Order.** Is the order in §7 right? Maintainers know which files cause the most merge conflicts today.
   Those may be the best to split first.

## 10. Who does what

Anyone may take a step once its issue exists; the claim rules in CONTRIBUTING.md apply. The author of this
RFC offers to do step 1 (the size check and its list) and step 2 (#27594). The splits in step 3 are open: each is a
good, bounded task for someone who knows that area.
