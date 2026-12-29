---
name: solidcraft-layers
description: "Use when deciding whether code goes in SolidCraft or in solidcore (the vendored kernel in solidcore/), and in which solidcore crate: geometry, a modelling workflow, kernel work, or a review comment about the layer split."
---

# Where code goes: SolidCraft or solidcore

Short form of `solidcore/docs/layers.md`. Every job lives in one layer; two implementations of one job are a bug.
These are today's rules. What is planned once the scx kernel can be used here: `docs/where-code-goes.md`.

## Decide
0. **All geometry maths is solidcore's, from every SolidCraft crate** (feature crates, sketch, geom and math too). A `crates/feature-*` crate keeps choices (parameters, tables, which edges, call order); its geometry (cam profile, flat pattern) is solidcore's. Hiding maths from `app-geometry` is the same violation.
1. **Does it compute geometry?** Anything computed from coordinates (a point, length, angle, curve, solve, fit, mesh, STEP parse), even one dot product or square root.
   - Plain numbers or `cad-values` types: the open maths crates `solidcore-numerics`/`-geom`/`-nurbs` (today `cad-geom`/`cad-nurbs`), callable from any crate.
   - Reads a body, its curves or surfaces: a kernel operation with tests, through `kernel-api`.
2. **Is it a workflow recipe of kernel calls?** It picks entities, parameters and defaults, sequences kernel calls, compares what they return with tolerances and reports. Then it is `solidcore/crates/solidcore-ops`. Ops computes no geometric quantity of its own: when it needs one the kernel lacks, add a kernel primitive and call it.
3. **Is it state, selection, commands, settings, history or UI?** Then it is SolidCraft (`crates/`, `apps/`), which computes no geometry.

## What SolidCraft may use
- Any crate: `cad-values`, `cad-mesh`, the open maths crates. The adapter (`crates/kernel-solidcore`, `crates/smlib`): any solidcore crate. Modelling: `kernel-api` and the router. `cargo xtask layers` enforces it: the public API is xtask/solidcore-public.txt, and the exemption lists (xtask/solidcore-seam.txt, kernel-adapter.txt, solidcore-paths.txt) only shrink. It also keeps solidcore/ self-contained (no `solidcraft-*` dependency; CI builds solidcore/ alone).
- Before writing STEP, meshing, intersections or frames, look for solidcore's: a second implementation is flagged.

## Lists that only shrink
- `xtask/mesh-decisions/`: model decisions made from a mesh, one file each (`cargo xtask mesh-decisions`).
- `xtask/app-geometry.txt`: functions in the app crates that compute geometry (`cargo xtask app-geometry`). A new one fails CI; when you move one into `solidcore/`, delete its line.
- `solidcore/scripts/ci/panic-sites.tsv`: panic-prone calls in solidcore (SolidCore checks in CI).

## Working in solidcore/
- Follow `solidcore/AGENTS.md` and the reference doc for the area (`solidcore/docs/`). A change there needs a code owner's review (`.github/CODEOWNERS`) and runs SolidCore checks (its tests, kernel rig, clippy, fmt, panic sites) in `.github/workflows/ci.yml`; its goldens run nightly (`.github/workflows/solidcore-nightly.yml`).
- New kernel cases go in `solidcore/crates/solidcore/tests/kernel_cases/`, never in SolidCraft (`cargo xtask lists`).
- Kernel work goes here, feature math does not (CONTRIBUTING.md). Big multi-step work goes as stacked PRs into `main`.
- Issues and claims for solidcore are in this repository, like any other change (`.agents/skills/solidcraft-contributing/SKILL.md`): the vendored tree is mirrored to tangency-labs/solidcore by `.github/workflows/solidcore-mirror.yml`, so pull requests are not opened there.
