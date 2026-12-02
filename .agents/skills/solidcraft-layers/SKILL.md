---
name: solidcraft-layers
description: "Use when deciding whether code goes in SolidCraft or in solidcore (the vendored kernel in solidcore/), and in which solidcore crate: geometry, a modelling workflow, kernel work, or a review comment about the layer split."
---

# Where code goes: SolidCraft or solidcore

The authority is `solidcore/docs/layers.md`; this is its short form. Every job lives in exactly one layer, and two implementations of one job are a bug.

## Decide
0. **Kernel or feature?** Would any CAD app need it? Feature math (cam profile, flat pattern, shaft spline teeth) goes in a `crates/feature-*` crate: plain values from `cad-values`, shared maths from `crates/math` (no maths module of its own), the kernel only through `kernel-api` (which `solidcore-ops` implements), never a `solidcore*` crate. It is not added to solidcore or as a `kernel-api` family; a general operation the interface lacks is added as a `kernel-api`/`solidcore-ops` pair, after telling a maintainer. B-spline/NURBS curves, surfaces and sketch spline fits are kernel. Steps 1-3: kernel work.
1. **Does it compute geometry?** Anything computed from coordinates: a point, vector, length, angle, curvature, curve or surface, a solve, an intersection, a fit, a mesh, a STEP parse. Then it is a kernel primitive in `solidcore/crates/solidcore`, with its own tests. Dot and cross products, normalising, square roots or trigonometry on coordinates count, however small.
2. **Is it a workflow recipe of kernel calls?** It picks entities, parameters and defaults, sequences kernel calls, compares what they return with tolerances and reports. Then it is `solidcore/crates/solidcore-ops`. Ops computes no geometric quantity of its own: when it needs one the kernel lacks, add a kernel primitive and call it.
3. **Is it state, selection, commands, settings, history or UI?** Then it is SolidCraft (`crates/`, `apps/`), which computes no geometry.

## What SolidCraft may use
- `solidcore-ops` (modelling), `solidcore-tess` (display meshes, polylines) and `solidcore-record` (geometry as data). `cargo xtask layers` (#13498) enforces the seam: the public API is xtask/solidcore-public.txt, old direct uses are xtask/solidcore-seam.txt (only shrinks), and xtask/solidcore-paths.txt caps each crate's paths into solidcore internals (#15031; `cargo xtask layers --paths <crate>` lists them). It also keeps solidcore/ self-contained (no manifest path out, no `solidcraft-*` dependency; CI builds solidcore/ alone).
- Before writing STEP, meshing, surface intersection, tangent chains or frames, look for solidcore's: a second implementation is flagged.

## Lists that only shrink
- `xtask/mesh-decisions/`: model decisions made from a mesh, one file each (`cargo xtask mesh-decisions`).
- `xtask/app-geometry.txt`: functions in the app crates that compute geometry (`cargo xtask app-geometry`). A new one fails CI; when you move one into `solidcore/`, delete its line.
- `solidcore/scripts/ci/panic-sites.tsv`: panic-prone calls in solidcore (SolidCore checks in CI).

## Working in solidcore/
- Follow `solidcore/AGENTS.md` and the reference doc for the area (`solidcore/docs/`). A change there needs a code owner's review (`.github/CODEOWNERS`) and runs SolidCore checks (its tests, goldens, kernel rig, clippy, fmt, panic sites) in `.github/workflows/ci.yml`.
- New kernel cases go in `solidcore/crates/solidcore/tests/kernel_cases/`, never in SolidCraft (`cargo xtask lists`).
- Kernel work goes here, feature math does not: CONTRIBUTING.md, "Kernel work goes in solidcore/". Kernel PRs target `main`; big multi-step work goes as stacked PRs into `main`.
- Issues and claims for solidcore are in this repository, like any other change (`.agents/skills/solidcraft-contributing/SKILL.md`): the vendored tree is mirrored to tangency-labs/solidcore by `.github/workflows/solidcore-mirror.yml`, so pull requests are not opened there.
