# RFC 0020: Manufacture workspace — CAM that follows design edits

| | |
|---|---|
| Status | Draft, open for comment |
| Discussion | the pull request that adds this file, then an issue per phase |
| Revises | RFC 0001 (2026-11-07), for CAM only; its PCBCraft parts are unchanged |
| Builds on | RFC 0002 (plugins), RFC 0015 (plugin panels, workspaces), RFC 0023 (manufacturing intent and setups, #24834) |
| Apps | SolidCraft (host), CamCraft and other `craft:plugin` CAM plugins |
| Proposer | BT-USA |

Nothing here is built. The full proposal, with derivations, acceptance tests and sources, is in [0020-manufacture-workspace/full-proposal.md](0020-manufacture-workspace/full-proposal.md).

## 1. Goal

Design a part, switch the workspace dropdown to **Manufacture**, and program CAM directly on the live design, with no export or import. After every design edit SolidCraft says at once which setups and operations the edit affected and why. Regeneration is one command and runs in the background. A reference that is lost, merged, or split in a way that changes its meaning stops its item with **needs attention** and an explanation. Nothing is guessed.

The case that matters most: one base model in one design, carried across multiple CAM setups—roughing, wire EDM cut-off, and finishing in a fixture. Each step works on the in-process body the step before it published, and every link is versioned together.

**Out of scope:** 3D-printing build preparation, slicing, nesting, support generation and distortion compensation. Printing stays with external slicers through Send to App (RFC 0018); any future build hand-off or additive build preparation belongs in a separate RFC.

## 2. Ownership

| Owner | Owns |
|---|---|
| SolidCraft | Manufacture workspace shell (with panels keyed by a setup's process kind), setups and their process settings (from RFC 0023), change-set events, persistent references, staleness detection, background regeneration, the plugin seam, save-format hooks, API versioning, manufacturing variants, process plans and releases |
| CamCraft (and other CAM plugins) | Stock, tools, operations, toolpaths, simulation, post-processing within a setup |

CAM plugins depend on SolidCraft's public API only. SolidCraft depends on no CAM plugin. Plugins run as `craft:plugin` workbench components (RFC 0015) under *Manufacture*.

Setups come from RFC 0023 (#24834): each setup is a process with its settings, holds manufacturing intent attached to faces, and applies it on an export copy. This RFC builds the Manufacture workspace shell, and RFC 0023's setups panel (the setups list, process settings and export from a setup) registers into it beside the CAM panels. Until the shell exists, RFC 0023's setup tools stay in the Design workspace. Process plans refer to a setup by its id; this RFC asks RFC 0023 for an id that stays the same when the setup is renamed.

## 3. What the user sees

Every derived item (operation, toolpath, post output) has one host-computed status: **Up to date**, **Stale** (with the reasons: which face, region, parameter or upstream step changed, after which feature edit), **Needs attention**, **Regenerating**, **Failed** or **Never generated**. Status is a word plus a theme role, never colour alone. Commands: `manufacture.regenerate {items | setup | scope: "stale"}`, `manufacture.status`, `manufacture.wait`, `manufacture.cancel`, `ref.repick`, `manufacture.release`, `manufacture.trace`, `plan.add_step`, `plan.move_step`, `plan.set_input`. All have schemas; programmatic calls never open dialogs.

## 4. Host API

**References.** `GeoRef {body, kind, name, arity: one|pieces, pin}` using SolidCraft's history names. Outcomes: `exact`, `pieces`, `merged`, `unverified`, `missing`. Anything but `exact` (or `pieces` where the item accepts pieces) is needs attention. Never retargeted.

**Change sets.** After every commit, undo or redo: features, parameters and faces (`{name, digest}`) that changed. Gated by the timeline's existing fingerprints, so unchanged bodies cost nothing.

**Staleness.** A regenerate job runs in a deterministic-only sandbox where clock, random, network and host-filesystem capabilities are denied even if the plugin holds them for interactive commands; its only inputs are its arguments and recorded host calls. The host records what it read into a **footprint**: references and their resolved face names (never whole-face digests in regional stamps), the regions of exact geometry read with SHA-256 *region digests* of the faces meeting them, parameters, metadata, the plugin's own storage paths, and upstream items (`{item, result_stamp, result_digest}`). An item is up to date only when its own footprint matches the current design **and** every upstream item it read is itself up to date at the recorded `result_stamp` (checked transitively). A region digest leaves out trim loops whose influence bound misses the region, so a hole drilled far from a pocket does not make the pocket stale. After an edit, an R-tree of footprint regions finds the candidates; the work scales with the edit, not the design. Change-set events are only a speed-up: correctness never depends on their delivery. Backstops: a full check on open and on demand, an export gate that recomputes every stamp and its transitive upstream chain before writing, and a CI property test that regenerates every "up to date" item after random edits and requires byte-identical output.

**Background regeneration.** One job per item, on a design snapshot, in dependency order, off the window thread (web workers in the browser). A finished result is adopted against the *current* design: up to date if edits since missed its footprint and all upstream producers remain up to date, stale otherwise. Results are derived caches, not undo steps; earlier results are kept by stamp, so undo restores "Up to date" with no job.

**Plugin seam.** Four additive capabilities: `geometry@0.1` (exact, recorded reads: face info, region faces, sections, batch distance and ray queries, record bytes), `derived@0.1` (items, status, regenerate entry, published result bodies), `change-set@0.1` (an event), `manufacture@0.1` (process contribution to the workspace). No kernel type crosses the seam. Host UI gaps raised by existing CAM plugin authors (3D viewport overlays #19617/#20039, runtime form choices #23373, selection-gated toolbar buttons #27001) sit alongside this work on the RFC 0015 layer.

**Save format.** Plugin data and caches use RFC 0015 storage. New pending files: `manufacture-derived-items.rs` (`manufacture/derived.json`), `manufacturing-variants.rs`, `manufacture-process-plan.rs` (`manufacture/plan.json`, holding both the process plan and releases), `design-source-id.rs`.

**Versioning.** Semver; `@since`/`@deprecated` gates; the manufacturing capabilities reach 1.0 only after two independent CAM plugins ship against them.

**`.craftx`.** Stays the path for standalone CamCraft, agents and CI, gaining face and loop digests and an optional plugin-data part. A small app-agnostic crate, `craft-changeset`, computes the same change sets offline.

## 5. Manufacturing variants and the process plan

A variant is a short shop-side timeline evaluated after the design on a copy: fill holes, add material (machining allowance), stock and fixtures. Its faces get history names; it follows every design edit. Each CNC or wire EDM setup can publish an **in-process body** (its stock minus what its verified path removes), and the next setup takes that body as its stock, so multi-setup flows (roughing, wire EDM cut-off, fixture finishing) stay linked with no export. The ordered steps form a host-owned **process plan** saved in `manufacture/plan.json`; a final check compares the last in-process body with the base model and reports remaining stock per face. Staleness flows down the chain through footprints and upstream stamps. `manufacture.release` records an immutable chain (design revision plus every item's stamp) in `manufacture/plan.json`; every posted program carries the design id, revision and stamp, and `manufacture.trace` maps a stamp back.

## 6. Licences

SolidCraft MIT OR Apache-2.0 (brand assets separate); CamCraft Apache-2.0. No GPL/LGPL/AGPL anywhere; standards cited, never copied.

## 7. Governance

Host API changes are RFCs here, with a consumers table (reviewers from shipped CAM plugin consumers) and a 10-day final comment period. Each project otherwise keeps its own process. Contract tests run in both directions from vendored, pinned components.

## 8. Phases

| Phase | Delivers | Owner |
|---|---|---|
| 0 | This RFC accepted here and in CamCraft's decision records | Both maintainers |
| 1 | References, change sets, footprints, transitive staleness (headless) | SolidCraft |
| 2 | Background regeneration, workspace shell, capabilities, export gate | SolidCraft |
| 3 | CamCraft plugin, 2.5D on exact reads | CamCraft |
| 4 | Manufacturing variants | SolidCraft |
| 5 | Multi-setup process plan, in-process bodies, wire EDM cut-off, fixture finishing, releases | SolidCraft, CamCraft |
| 6 | `.craftx` offline staleness; browser hand-off | SolidCraft, CamCraft |

Every phase has acceptance tests with closed-form expected values, for example: a Ø6 hole whose bounds end 0.5 mm outside a pocket's region leaves the pocket up to date, and one that overlaps by 0.5 mm makes it stale; a pocket finish pass with 5 mm corners and a Ø6 tool is 80 + 4π mm long.

## 9. Open questions

1. Manufacture as a host workspace beside Design, Drawing and Render, with plugins as its processes?
2. Region digests from the start, or whole-face digests first?
3. `geometry@0.1` as an interface, or plain engine commands recorded the same way?
4. CamCraft: an ECS-free plugin crate over its existing generator crates? SolidCraft references as the primary pick identity?
5. Should 1.0 wait for two independent CAM plugins (for example CamCraft plus a second plugin such as Carvepath) to ship against the manufacturing capabilities?
