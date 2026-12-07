# Backlog: analysis and manufacturing after associative tolerance stacks

Status: phases 2–5 are pending. This file records future work; it does not start it.
The current sprint delivers phase 1 only. Phases 2–5 belong to later sprints.
Read-only audits and API inspection do not count as completed validation.
No tests for the future phases have been completed in this sprint.

Keep the phases in the order below. Each phase needs its own focused branch,
implementation, measured validation and commit. Preserve existing local work.
Before opening a pull request, check for an equivalent issue, claim or pull request,
including drafts. Build on existing work rather than opening a competing proposal.
Run the applicable tests and `cargo xtask ci` before pushing. Push only to
`stefanofante/solidcraft`; open a draft pull request against
`tangency-labs/solidcraft:main`. Record the commit, commands actually run, results,
remaining limitations and pull request link. A blocked or untested phase remains
pending; preserve its work and report the exact missing artifact or GitHub refusal.

## Phase 2: static and modal FEM through FieldCraft

Status: pending; implementation and end-to-end validation have not started.

Add the official [FieldCraft repository](https://github.com/tangency-labs/fieldcraft)
as a Git submodule, with `external/fieldcraft` as the proposed location. Adding the
submodule is a required phase deliverable; fetching and building it must remain
optional for the base SolidCraft build. Keep FieldCraft as an external application
controlled through MCP. Do not merge repositories or introduce an internal FEM
workspace into SolidCraft. Use `solidcraft-exchange` as the design boundary,
including material properties and persistent face names.

Start with one solid part, an engineering material, loads and constraints attached
to named faces. Open an actual SolidCraft `.sc` design in FieldCraft rather than
substituting a standalone mesh fixture for the integration test. Change the part's
geometry and verify that the same face associations follow the shape update.
Missing, ambiguous or unverified references must produce explicit diagnostics and
must not silently attach a load or constraint to another face.

Build `fieldcraft-cli` and record the FieldCraft revision and exchange versions used.
The audited revision `0ffe1ac7fb926af814aaa7255b660565e3deb421` is a candidate whose
runtime compatibility remains unverified, not a validated pin.
Resolve the version mismatch involving `v0.51.2` before claiming compatibility with
the current SolidCraft design format. Pin a FieldCraft commit only after the actual
`.sc` open, static and modal tests pass at that revision.

Acceptance evidence:

- Measure displacement against a documented analytical benchmark and report the
  expected value, measured value and mesh-convergence error.
- Check force and moment equilibrium through the reported support reactions.
- Check natural frequencies against a documented benchmark, including units,
  constraints, material density and the treatment of rigid-body modes.
- Repeat after a geometry change and exercise a lost face reference.
- Run the MCP workflow through the built CLI and retain reproducible input and
  result records. Source inspection alone does not establish solver correctness.

## Phase 3: motion loads transferred to FEM

Status: pending; depends on the validated FieldCraft workflow in phase 2.

Transfer the outputs of `motion.load_case` without mixing instants or coordinate
systems. Forces and moments for one FEM load case must come from the same output
sample. Do not combine independent force peaks, moment peaks or component envelopes
into a load case that never occurred.

The source contract uses N for forces, N·m for moments, seconds for time and mm for
points. Vectors and points use the moving part's local frame, while exchange
snapshot geometry uses the design's world frame. Record the selected occurrence,
sample time, frame transform and source model revision. Transform geometry, loads,
constraints and moment reference points consistently at that time.

Preserve the coupling between each force, its moment and its reference point.
Moving the reference point requires the corresponding force lever-arm contribution
to the moment, with lever arms converted from mm to metres for N·m. Never rotate
or translate a moment independently of its force and reference point.

Acceptance evidence:

- Test unit conversion, frame rotation, translated reference points and coincident
  timestamps with independently derived wrench results.
- Validate a bracket in a mechanism: compare the transferred loads with the motion
  result at one named instant, then check FEM reactions and displacement.
- Preserve and report `balance.complete` and source warnings. Missing interfaces,
  joint-stop loads or indeterminate rigid cuts must remain visible limitations.
- Reject mismatched model revisions, missing face associations and incompatible
  frames rather than silently using stale loads.

The current source contract is [Part load cases from a simulated motion](motion-load-case.md).

## Phase 4: injection moulding checks

Status: pending; initial scope is thickness, draft angles and undercuts.

Use exact geometry for all engineering decisions. Begin with a numerical inspection
report and explicit named-face assignments to the positive or negative mould half.
Report local draft evidence separately from global release or visibility coverage.
A favourable normal direction, or a finite set of clear rays, does not prove that
a complete face can leave the mould without obstruction.

Reuse certified kernel normal-angle intervals where available. An interval crossing
a decision threshold means uncertainty; it does not prove that normals occur on
both sides of that threshold. State unsupported surfaces and incomplete coverage
explicitly. Do not present spline, curved-face or orientation-only results as a
complete undercut clearance.

Existing opposite-parallel-planar-face wall measurements may provide thickness
evidence. Label that coverage precisely; no reported thin wall is not proof of a
universal minimum wall thickness. Milling-specific exceptions, including treating
the stock underside as reachable, do not establish mould release.

Acceptance evidence:

- Analytic planar draft and thickness cases, including zero draft and back-facing
  faces assigned to a specific mould half.
- Threshold uncertainty, obstructed release, unsupported geometry and incomplete
  global coverage.
- Recomputed results after a parameter edit, and explicit lost-reference diagnostics.

Filling, shrinkage, cooling and warpage are later developments. They are outside
the initial thickness, draft and undercut scope and need their own validated
material, process and solver assumptions.

## Phase 5: associative CAM

Status: pending; start with drilling and 2.5-axis contours and pockets.

Store machining references by persistent geometry names and track the source model
revision. After a geometry edit, regenerate the affected toolpaths or mark them
stale. A lost, split, merged, ambiguous or unverified reference must stop the
affected operation with a useful diagnostic. Do not post a stale or unresolved
operation.

CamCraft already exposes SolidCraft source face names and follows some operation
face and patch picks during a model update. Its followed picks require review
before posting. Preserve that review gate. Do not assume that setup frames,
fixtures, slot parameters or detected drilling coordinates share the same automatic
association behavior; verify each supported operation explicitly.

Use the existing Manufacture discussion and contracts rather than creating a
competing workspace or RFC. [RFC 0020 in pull request #23738](https://github.com/tangency-labs/solidcraft/pull/23738)
already covers a Manufacture workspace, host change tracking, staleness and
background regeneration. Coordinate with that work and its setup-data dependencies
before changing the host architecture. The public CamCraft repository is
[NeoTech/Camcraft](https://github.com/NeoTech/Camcraft).

Acceptance evidence:

- Drill a named hole, machine a contour and clear a pocket with documented tools,
  stock, fixtures, work coordinates and machining limits.
- Change hole size or position, contour dimensions and pocket depth; verify the
  resulting regenerated paths against independently derived geometry.
- Remove a referenced feature and verify explicit failure, stale status and posting
  refusal. Check undo, redo and reopen behavior.
- Exercise cutter, shank and holder collisions against the part, stock and fixtures.
  Retain the verifier's findings and the corresponding posting-gate result.
- Demonstrate the complete SolidCraft-to-CamCraft update workflow. Existing API
  names and inspected tests are starting points, not proof that this integration
  has passed.

## Existing Windows CI blockers

The full `cargo xtask ci --base upstream/main` run stops in the standalone
`craft-plugin-wasm` test
`native::tests::folder_reads_confine_paths_resolve_case_and_share_the_import_budgets`.
At `crates/craft-plugin-wasm/src/native/tests.rs:2655`, temporary-directory cleanup
fails with Windows error 32: a file is still in use. The failure reproduces when
the test runs alone. That crate was not changed by the tolerance-stack sprint.

Resolve the lifetime of the retained file or directory handles before treating a
future full Windows CI run as green. Preserve the test's confinement assertions
and inputs; do not skip it or weaken its expectations.

`cargo xtask fast --base upstream/main -p solidcraft-engine --no-tests` also stops
in the workspace's test-target Clippy check on unchanged files:

- `crates/engine/src/boolean_regression_tests.rs:908`: unused `OUTPUT_KEPT`.
- `crates/ui-egui/src/save_job.rs:290`: unused `crate::tr` import.
- `crates/ui-egui/src/edit_in_place.rs:393`: unused `fake_refresh`.

The production-library Clippy check for `solidcraft-engine` passes. These broader
test-target failures must be resolved separately before claiming a full green gate.
