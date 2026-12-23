# Coverage plan

**Goal** • A design authored in SolidCraft can be expressed and edited in SolidScript, and a file-based agent has a documented route to every relevant operation. Preserve geometry, constraints, manufacturing intent and the subsequent editing behavior. Cover the whole product, including tasks that are not sensible on file open.

## Baseline

The [generated feature inventory at 23e72b50](https://github.com/tangency-labs/solidcraft/blob/23e72b50a562c69228123eafaea2d781e7899b59/docs/features.md) lists 1,004 distinct command IDs across 55 namespaces. Of these, 45 are marked planned. The 959 other entries still need per-command verification. These numbers measure the inventory, not implemented language coverage. Some commands affect the editor only, some require many language constructs and some compose into a single feature.

| Area | Namespaces | Unmarked | Planned | Target behavior |
|---|---|---:|---:|---|
| Sketches, construction and dimensions | `sketch` `construct` `expr` `parameters` | 199 | 0 | Create and constrain 2D and 3D geometry, drive dimensions and inspect errors. |
| Bodies and surface operations | `solid` `surface` `body` `face` | 74 | 0 | Features, booleans, blends, lofts, surfacing and local edits retain native references. |
| Specialized manufacturing | `sheet` `plastic` `frame` `weld` `pulley` `shaft_spline` `parts` | 49 | 0 | Fabrication rules, sheet development, structural members and supplier components. |
| Assemblies and mechanisms | `component` `assembly` `joint` `contact` `occurrence` `motion` `explode` | 92 | 0 | Links, instances, transforms, mates, contact and motion studies with BOM outputs. |
| Configurations and history | `config` `timeline` `edit` | 40 | 0 | Configuration choices, feature suppression and revision-checked session edits including undo. |
| Inspection and analysis | `inspect` `model` | 34 | 0 | Measurements, interference, sweep scope, geometry comparison and diagnostics. |
| Drawings and annotations | `drawing` `note` | 98 | 45 | Views, dimensions, callouts, projection and associative regeneration. |
| Files, references and workspace state | `file` `doc` `document` `storage` `library` | 52 | 0 | Read granted assets, retain links, stage writes only under explicit actions. |
| Mesh, scan and reference geometry | `mesh` `pointcloud` `scan` `canvas` | 18 | 0 | Units, alignment, representation, provenance and disallowed approximations. |
| Materials, presentation and view | `appearance` `material` `render` `view` | 142 | 0 | Persist authored definitions. Explicit view changes and render outputs use host commands. |
| Interactive selections and panels | `browser` `select` `selection` `layout` `panel` `tab` `ui` `window` | 96 | 0 | Map meaningful actions to explicit session commands, expose semantic alternatives for pointer-only gestures. |
| Extensions, forms and system | `form` `plugin` `engine` `settings` `diagnostics` | 65 | 0 | Inspect capabilities, run approved workflows and maintain installation and settings boundaries. |
| **Total** | **55 namespaces** | **959** | **45** | **No native parity claimed yet** |

The lab test `command_inventory_fits_static_paths` reads the command table and parses each ID as a dotted call. This checks spelling only. Calling an operation still requires a descriptor, an allowed context and validated arguments.

To reproduce, read the command tables in `docs/features.md` at that revision, count the distinct IDs in the second column, and split on the first dot. Classify a row as planned only when its first cell marks it planned. For release checks use the actual built registry and its schemas. The document snapshot can lag or omit capabilities. Detect missing or duplicate IDs, record additions, retain retired names for migration and report every unresolved item.

## How to prove support

Generate a row for each ID, including the profile, command and schema version, disposition, signature, return type, required permissions, target capability, one successful test, one rejection test and a replay or effect test. Default to `unmapped`. A row can have multiple dispositions for separate aspects of one operation.

| Disposition | Examples to investigate | Required evidence |
|---|---|---|
| Persistent feature or data | `solid.box`, `solid.hole`, `sketch.constraint.coincident` | Source, native history, source write-back and cold replay agree. |
| Pure inspection | `inspect.measure`, `inspect.clearance` | Typed return, tolerances, evidence origin and no mutation. |
| Project or session action | `timeline.add`, `component.activate` | Documented headless equivalent or explicit user-state precondition and undo policy. |
| Explicit job | File conversion, packaging, export, rendering, analysis | Plan, granted outputs, cancellation, deterministic inputs and result provenance. |
| UI or administration | `browser.collapse_all`, `settings.profile.apply` | Equivalent session action or documented reason for interactive scope. Cannot be invoked by a model. |
| Planned or unsupported | Missing operation, missing backend, unsupported export | Precise refusal, retained source and a tracked implementation or migration decision. |

Reporting must distinguish parsed, resolved, built, editable, replayed and verified. A raw string command escape or opaque native JSON payload cannot earn coverage. If short syntax is missing, use a typed extended form with the same catalog and identity requirements. No arbitrary registry calls from an opened file. For a full release, reconcile every ID, every native document variant and every persistent property. An unsupported modeling behavior or lossy conversion remains a gap even when all commands have rows.

## Beyond a command inventory

Track these independent workflows with executable fixtures. They cover behavior spread across operators, app features, agents, external engines and manufacturing tools. Each row is a target, including those that require new backends. Document a negative test for every stated guarantee. A label in a format or a field in a file alone does not implement a solver.

| Workflow | Acceptance example |
|---|---|
| Reusable, parametric designs | Change a count, alter a formula, resize a nested component, compare dependency changes and repeat after reopening. |
| Supplied geometry | Import STEP assemblies, mesh, DXF or SVG with units and transforms. Replace one occurrence, preserve the original and identify representational losses on export. |
| Reverse engineering | Survey an imported body, build an editable candidate, compare both directions under a stated tolerance, perturb parameters and retain the best valid revision. |
| Advanced surfaces and fields | Trim, blend and thicken surfaces, create bounded lattices and sculpted forms, join or cut mixed representations with explicit approximation reports. |
| References and revisions | Pick a face from a view, resolve to its owner, annotate it, suppress a feature, compare versions and detect a stale concurrent edit. |
| Functional assemblies | Define mating frames and motion limits, solve linkages and gears, simulate contact, verify fits and check permitted overlap across a declared motion domain. |
| Verification and studies | Save loads, boundary conditions and materials, run a structural or dynamic study, distinguish estimated, sampled and bounded results, then invalidate stale evidence after edits. |
| Demonstrations and environments | Package saved viewpoints, staged actions, interaction controls, scenes, articulated skeletons, terrain, instrumentation and machine cycles. Separate illustrations from measured results. |
| Physical domains | Model optical paths, lighting, circuits, wiring, magnetic interaction, flexure, airflow, liquids and soft materials through explicit domain profiles. Validate each with a documented reference case and declared solver capability. |
| Fabrication | Check print orientation, wall thickness, fit, process tolerances and bed limits. Produce cut patterns, folds, sewing templates, wiring instructions, stock operations, CAM toolpaths and material lists. |
| Purchasing and assembly | Produce a BOM, vendor identifiers, fasteners, exploded views and ordered assembly instructions. Require explicit action for any external purchase or device operation. |
| Delivery | Report omitted bodies and accuracy by format, validate STEP and print outputs, capture comparison images, preserve per-output revisions and prevent unintended device commands. |
| Collaboration | Allow file edits from agents and humans, independent component work against Interspace contracts, linked review notes, diff, merge, rollback and recovery from interrupted saves. |

Presentation, domain solvers and physical execution have separate responsibilities. A pass on a single part test cannot verify an entire machine or establish suitability for real use. A missing domain adapter must return a capability error. A result without adequate evidence is indeterminate.
