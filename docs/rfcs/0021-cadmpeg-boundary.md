# RFC 0021: cadmpeg behind one boundary, STEP ours

| | |
|---|---|
| Status | Draft, open for comment |
| Started | 2026-11-30 |
| Apps | SolidCraft, and every crate that depends on SolidCraft's libraries |
| Discussion | the pull request that adds this file |

## 1. Summary

cadmpeg reads and writes the formats we do not own (FreeCAD, Rhino, OpenUSD, IGES). It should sit behind one
boundary that speaks only our types, so that removing cadmpeg means deleting two crates and a feature, and nothing
else changes. STEP is ours: `solidcore-step` reads and writes it, and cadmpeg's STEP codec leaves the build.

The rule: **only `solidcore-cadir` and `crates/cadmpeg` name a cadmpeg crate.** Everything else, the kernel
interface included, uses B-rep records and our own structs.

## 2. Today (main at 41d0a70242, cited from the code)

cadmpeg 0.6.12 is pinned from crates.io (`=0.6.12`, workspace `Cargo.toml`): 11 crates, about 680,000 lines of
source, built into every native and browser build. Around it we have about 19,000 lines (`solidcore-cadir` and
`crates/io/src/native_cad*`). It reaches:

- **The kernel interface.** `crates/kernel-api/src/exchange.rs` defines `Exchange::read_cadir(&CadIr)` and
  `write_cadir(&mut Model, ..)` on cadmpeg's own types; `crates/kernel` routes them
  (`route/exchange.rs`, `backend/exchange.rs`). Both crates depend on `cadmpeg-ir`, so every crate that depends on
  `solidcraft-kernel` builds cadmpeg.
- **io.** `crates/io` depends on `cadmpeg-core`, `-ir` and `-registry` (which brings every codec) and calls them in
  12 files: import (`native_cad.rs`), export (`cadir_out.rs`, `cadir_physics.rs`, `cadir_textures.rs`,
  `export.rs`, `usd.rs`) and the check of a file's validation properties against the bodies (`validation.rs`),
  which runs only on cadmpeg's records route; a STEP file read by our own reader is not checked.
- **STEP, twice.**
  - FreeCAD and Rhino import by default goes file → CADIR → cadmpeg's STEP writer → STEP text → our STEP reader
    (`native_cad_to_step`); the direct route, CADIR → records through `solidcore-cadir`, is behind
    "Import with cadmpeg", off by default.
  - STEP files can be read by cadmpeg (`cadmpeg_step_records`, `StepReader::Cadmpeg`, `reader: cadmpeg` on
    `file.insert_step`) and written by it ("Export STEP and IGES with cadmpeg", the MCP export `writer`).
  - `solidcore-step` and `solidcore-record` carry cases for how cadmpeg writes STEP (an edge whose curve has no
    interval, repeated periodic points, the product reference form).
- **Meshes.** OpenUSD export hands cadmpeg SolidCraft's display mesh, and cadmpeg's USD writer meshes every
  curved face again with `cadmpeg-tessellate` for the B-rep it writes.
- **Commands and settings.** `reader`/`writer` options name cadmpeg in commands, the MCP schema and two
  Preferences switches.

Saved designs are not affected: an import keeps STEP text or our own records, never CADIR.

## 3. Proposal

```
 STEP ─────────────────────► solidcore-step (read and write) ─────► B-rep records ──► kernel
                                                                       ▲      │
 FreeCAD · Rhino · OpenUSD · IGES                                      │      │
        │                                                              │      ▼
        ▼                                                              │   crates/io
 crates/cadmpeg ── decode/encode (cadmpeg-registry) ──► solidcore-cadir ┘   (our types only)
   Imported / ExportModel (our structs)            (CADIR ⇄ records)
```

### 3.1 STEP is ours

- Remove `cadmpeg_step_records`, `StepReader::Cadmpeg`, the `reader: cadmpeg` option of `file.insert_step`, the
  MCP export `writer: cadmpeg` and the STEP half of "Export STEP and IGES with cadmpeg". IGES export keeps cadmpeg
  (we have no IGES writer), with no switch.
- Turn off `cadmpeg-registry`'s `step` feature; `cadmpeg-codec-step` (about 86,000 lines) leaves the build.
- The STEP validation properties (stated volume, area and centre) are checked today only when cadmpeg reads the
  STEP file. Reading them in `solidcore-step` would give every STEP import that check; it is a follow-up, not a
  condition of this RFC. The Y-up offer for STEP files already reads the header our reader keeps.
- Review the cadmpeg cases in `solidcore-step` and `solidcore-record`: keep a case that is a legal STEP form
  another producer writes, documented as that form; remove the rest.
- A design saved with `reader: "cadmpeg"` on a STEP import or component reads with our reader (one file in
  `crates/doc/src/format/pending/`). STEP text already in designs, FreeCAD imports restated as STEP included,
  opens as before.

### 3.2 Two crates hold cadmpeg

- **`solidcore-cadir`** (in solidcore, as now): CADIR ⇄ B-rep records, through `solidcore-step`'s assembly stage.
  It depends on `cadmpeg-ir` only, and its callers are `crates/cadmpeg` alone (the `solidcore-public.txt` line
  changes from `crates/kernel` to `crates/cadmpeg`). solidcore never carries file codecs.
- **`crates/cadmpeg`** (new, SolidCraft): calls the registry to decode and encode, `solidcore-cadir` to convert,
  and maps CADIR's product structure, looks, layers, physics and textures to and from our own structs. Its
  public API names no cadmpeg type:

```rust
pub enum Format { FreeCad, Rhino, Usd, Iges }
pub fn formats() -> &'static [FormatInfo];          // extensions, read, write
pub fn detect(bytes: &[u8]) -> Option<Format>;
pub fn import(bytes: &[u8], format: Format, options: &ImportOptions) -> Result<Imported, ExchangeError>;
pub fn export(model: &ExportModel, format: Format, options: &ExportOptions) -> Result<Exported, ExchangeError>;
```

  `Imported` holds parts (records, names, colours), the tree with placements, mesh-only bodies, layers, warnings
  and the bodies refused with their reasons. `ExportModel` holds components, placements, bodies (a record, the
  display mesh, the look), physics and textures. The CADIR halves of `cadir_out.rs`, `cadir_physics.rs`,
  `cadir_textures.rs` and the import tracing in `native_cad.rs` move here; `crates/io` keeps building an
  `ExportModel` from the design and reading an `Imported` into features.
- Every non-STEP import goes CADIR → records directly. The STEP-text route for FreeCAD and Rhino is removed, after
  both routes are run over the import corpus and every file whose records differ is fixed in `solidcore-cadir`.

### 3.3 No leaks

- `kernel-api`'s `Exchange` keeps `step_string` and `step_brep_with_forms` (ours) and loses `read_cadir` and
  `write_cadir`; `crates/kernel` and `crates/kernel-api` drop `cadmpeg-ir`.
- `crates/io` depends on `crates/cadmpeg` behind a feature `cadmpeg`, **off by default**. Library crates
  (`engine`, `doc` and the rest) depend on io without it and only pass the feature through. The shipped apps (the
  desktop app, `solidcraft-cli`, the web app) turn it on. Cargo unifies features, so a default-on feature would
  come back through any crate that asks for io's defaults; opt-in is what keeps it out of crates that depend on
  SolidCraft's libraries.
- With the feature off, FreeCAD, Rhino, OpenUSD and IGES leave the format lists, and everything else builds and
  works.

### 3.4 Enforced

- `cargo xtask layers`: a `cadmpeg-*` dependency is allowed in `solidcore/crates/solidcore-cadir/Cargo.toml` and
  `crates/cadmpeg/Cargo.toml` only, with an allowlist of today's other uses that only shrinks.
- CI builds `solidcraft-io`, `-kernel` and `-doc` with no features and checks with `cargo tree` that no
  `cadmpeg-*` crate is in the build.
- `docs/layers.md`: "cadmpeg is a codec library behind `crates/cadmpeg` and `solidcore-cadir`; STEP is
  `solidcore-step`'s."

### 3.5 Keeping in step with cadmpeg

The pin stays exact, in the two crates. A version bump touches only them and passes their tests:

- `solidcore-cadir`: the kernel cases' records written to CADIR and read back are the records written (procedural
  surfaces as their nets, as documented in its crate docs).
- `crates/cadmpeg`: one file per format read to known records, and each writer's output read back.

## 4. Order

Each step is one pull request and lands on its own:

1. The layers check with its allowlist, so nothing new crosses while the rest lands.
2. `crates/cadmpeg` with the API in our types; the CADIR mapping moves in from `crates/io`.
3. `crates/io` calls it; `kernel-api` and `kernel` drop `read_cadir`, `write_cadir` and `cadmpeg-ir`.
4. The corpus comparison, then every non-STEP import on the direct route; the STEP-text route removed.
5. STEP out of cadmpeg: the options, settings and MCP writer removed, the registry's `step` feature off, the
   legacy format file, the review of the STEP cases.
6. The `cadmpeg` feature, opt-in, and the CI build without it; the allowlist emptied.

## 5. Costs and risks

- **Step 4 can change imports.** The direct route is newer than the STEP-text route; some FreeCAD or Rhino files
  may import differently until `solidcore-cadir` matches. The corpus comparison before the switch is the guard.
- **Face names of linked parts.** A design keeps the STEP text a FreeCAD or Rhino file was restated as, so it
  opens as before; but a linked part read again from its file (an update or relink) comes through the direct
  route, and its faces may be named differently, which breaks features that pick them. The comparison in step 4
  covers names as well as geometry (the naming corpus, `apps/solidcraft-cli/tests/naming_corpus.rs`), and a part
  whose names change is fixed before the switch.
- **The validation-property check** leaves with cadmpeg's STEP route until `solidcore-step` reads those
  properties; only imports that chose "Import with cadmpeg" have it today.
- **IGES and USD stay cadmpeg's.** A defect in those codecs waits for an upstream release or a `[patch]`;
  we do not vendor cadmpeg.
- **USD still carries cadmpeg's second mesh** of curved faces. Writing our mesh in its place needs the USD writer
  to take triangles we supply; that is a question for cadmpeg upstream, outside this RFC.

## 6. Not in scope

Which formats SolidCraft offers, and any change to `solidcore-step` beyond what moves out of cadmpeg.
