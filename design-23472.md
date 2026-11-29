# Design: projection display and picking as the default (#23472)

Status: **design only** — no production code in this phase. This file is untracked and is
never committed (repo rule: no plan documents in the diff).

Issue: [#23472 "Projection display and picking: make it the default and remove the
session-only checkbox"](https://github.com/tangency-labs/solidcraft/issues/23472),
claimed through draft PR [#23512](https://github.com/tangency-labs/solidcraft/pull/23512).

All file:line references were verified on `upstream/main` `01ce850acf` (this worktree's
base). Experiments ran against the desktop binary built from `14cab608a8` (2026-11-27)
with the shared `CARGO_TARGET_DIR`; scripts and raw output are under
`target/sketch-crosspick/` (`probe2.py`, `probe3.py`, `probe4.py` and their logs —
outside the repository's tracked files; probe2 is the lead's, probe3 and probe4 are
this design's).

---

## 0. Summary of the proposal

Make the enhanced projection workflow the only behaviour and delete the
`app.ui.project_link_tools` flag, its checkbox, its control-channel key and its locale
strings. The six behaviours the flag bundles become the default in one change; the two
behaviours that genuinely change command defaults (delete-keeps-link,
strict-occurrence refusals) remain available to explicit command callers as they are
today, because the engine already takes them as per-call parameters and never reads UI
state. The legacy pick path is deleted, not kept behind an option: it is the only place
left in the codebase that feeds a foreign sketch's bare curve id into a command, and
that path silently constrains the wrong geometry whenever ids collide (reproduced
end-to-end, §2.8). One PR, `Changes a default: yes` in the owner-approved form (§4a).
The questions this change raised are decided on the evidence — including a survey of
how mature CADs handle each one (§7, Appendix B) — and §7 records those decisions;
the one remaining ask is the owner's sign-off on the defaults change itself.

---

## 1. The problem from first principles

A parametric sketch is a closed world. Its solver constrains the geometry that belongs
to it: the curves and points the sketch itself owns. Everything else in view — another
sketch's curves, a body's edges and vertices, the origin axes — is not part of that
world. It can still take part in a constraint, but only by first becoming sketch
geometry: a *projected reference*, a linked copy that follows its source and is fixed
where the source puts it. Most mature sketchers scope selection this way:

- Onshape (a foreign sketch's geometry must be pulled in with **Use**) and Fusion
  (direct cross-sketch picks are refused; references are projected) scope a sketch's
  usable geometry to the active sketch plus projectable model edges, and show
  references separately in the browser.
- FreeCAD's sketcher has the same split as an explicit feature ("external geometry"):
  a foreign edge enters the sketch only as an external reference line, drawn in its
  own style and listed separately.
- SolidWorks is the differing precedent: it permits direct cross-sketch relations,
  creating dangling external references — a known source of confusion and exactly the
  failure mode SolidCraft's engine refuses. This design treats that as the rejected
  alternative, not a model to follow.

Under that model three things follow, and they are the whole of this design:

1. **A click on foreign geometry must resolve to the active sketch or to a projection
   of what was clicked — never to a same-named entity of the active sketch.** The
   enforcement boundary is mis-resolution *into the active sketch's entities*: if the
   id that reaches the command can denote an entity of the active sketch other than
   the one meant, the pick is lying, and that is what the legacy path does (§2.8).
   This design enforces the principle for foreign **curves**; foreign sketch *points*
   are not hit-testable for tools today (`pick()` returns the active sketch's points
   only, §2.6) and stay with the #12897 follow-up. One neighbouring case is a
   *priority decision* rather than a mis-resolution: a click near an origin axis can
   resolve to the active sketch's own `x`/`y` (or its linked construction line) even
   when a foreign curve is nearer under the cursor. That resolves inside the active
   sketch's world — no lying id — but it is not what was clicked, and its cost (the
   near-axis shadow) is accepted by decision in §7-Q8, on the survey evidence that
   no comparable system makes its axes unreachable.
2. **References must be visible as references.** A projected point drawn in the same
   colour as a fully-constrained point hides the single most important fact about it —
   that its position is borrowed and can be *lost* when its source changes.
3. **Reference lifecycle (delete, break, update, freeze) is part of the same model.**
   Deleting part of a reference should not silently unhook the rest; the user asked to
   remove a member, not the relationship.

SolidCraft's engine already implements this model: `sketch.project` creates links,
commands accept model-edge/vertex references and project them internally
(`tools.rs:610-620`, #6348), and constraint commands resolve curve ids strictly inside
the active sketch (`crates/engine/src/cmd/sketch.rs:1191-1203`). Note *where* the
becoming happens, because it is the seam this design inherits: for model edges,
vertices and origin axes the reference becomes sketch geometry **inside the command**
(one undo step); for another sketch's curve the enhanced path runs `sketch.project`
**as a separate command first** and then the constraint (two undo steps — §7-Q5). The
gap the issue points at is that the UI's *pick* path for other sketches' curves still
speaks the pre-model language (bare ids), and the model's display and lifecycle
vocabulary (colours, rows, grouped menu actions, preserve-on-delete) is hidden behind
one session-only checkbox in the Project tool's panel. One fact frames the whole
decision: **no click-through reference workflow exists in the constraint or Dimension
tools in either mode today.** (The Project *dialog* projects a foreign sketch's curve
in both modes — the flag gates only its strict/path policy inputs,
`dialogs_sketch_tests.rs:1152-1192` — so the explicit flow works everywhere already.)
In the tools, a foreign-curve click under the legacy path refuses (probe2 case A) or
silently constrains the wrong curve (probe3 case A, §2.8); no tool capability is lost
by removing the flag. The design below is grounded in the model above, not in the
flag's history — the history (§3) is used only to understand what the team was
protecting.

---

## 2. What the flag changes today — complete inventory

The flag is `app.ui.project_link_tools` (`crates/ui-egui/src/lib.rs:537-539`), default
`false` (`lib.rs:580`), a field of the session-only `UiState`. It is never persisted:
the preferences snapshot in `crates/ui-egui/src/prefs.rs:1757-1766` deliberately omits
it. Everything below was verified on current main.

### 2.1 Display

| # | Behaviour | Evidence |
|---|---|---|
| D1 | Projected points drawn in `sketch_projected`, lost points in `sketch_lost` (red) when on; off keeps the determined/free point colours. | `viewport.rs:11576-11582` — `p.link…filter(|_| app.ui.project_link_tools)`. Lost **curves** are always drawn lost regardless of the flag (`crates/engine/src/view.rs:747`), so on-mode merely extends an existing display rule to points. |
| D2 | Browser rows for a sketch's projections (source, placement, status, eye, menu) when on; none when off. | `sketch_link_tree.rs:24-26` (`has_links`), `:74-77` (`entries` returns empty when off). Row rendering and actions are flag-independent once entries exist. |
| D3 | Timeline: a sketch's row becomes foldable when it holds listed links (as patterns already do). The plan cache is keyed on the flag. | `timeline_left/plan.rs:190` (`has_patterns`), `:36`/`:51` (`PlanKey.project_link_tools`); browser cache likewise `browser_cache.rs:105,127,162`. |

### 2.2 Menus

| # | Behaviour | Evidence |
|---|---|---|
| M1 | Break Link: on = the old-position entry is suppressed and a grouped "Break Link"/"Break Link (whole projection)" appears inside the Projection section; off = Break Link keeps its old menu position. | `context_menu.rs:2090-2093`, `:2147-2154`. |
| M2 | Fix/Unfix: on = disabled when the whole selection is projected geometry (its link already fixes it); off = always offered (the command then refuses with its note, `tools.rs:1379-1385`). | `context_menu.rs:2217-2224`. |

### 2.3 Picking (constraint and Dimension tools)

| # | Behaviour | Evidence |
|---|---|---|
| P1 | Entity resolution for `Kind::Pick` tools. **On:** active sketch's entity → origin axis → model edge/vertex (both modes, #6348) → foreign curve/vertex/edge **projected** via `project_pick`. **Off:** first sketch point/curve hit of **any** sketch taken as a **bare id** → origin axis → model edge/vertex; foreign curves are never projected. | `tools.rs:587-603` (the two branches), `:610-623` (model refs then flag-gated `project_pick`), `active_entity` `:1326-1333`, `project_pick` `:1338-1356`. |
| P2 | Dimension tool: another sketch's curve joins the dimension as its projection while nothing is typed; off = never. (Model edges/vertices and origin axes join ungated in both modes, #7912 — see §2.6.) | `tools.rs:722-732` (`joins = app.ui.project_link_tools && …`); the ungated model/axis join is `:693-709`. |
| P3 | Status feedback "Projected the curve/edge/vertex into the sketch" after an auto-projection. | `project_pick`, `tools.rs:1352-1354`; strings `sketch.projected_*` in `assets/locales/en.json:6126-6128`. |

Hit *priority* itself (points → active sketch's curves → projected and other sketches'
curves → body vertices → edges → origin axes → surfaces → far axes #11123) is
flag-independent (`viewport.rs:5482,5554,5770,5803,5848,5913`). The flag only changes
how the pick handler consumes the list. Symmetry's third pick takes only the sketch's
own `x`/`y` axis (`axis_pick`, `tools.rs:1241-1252`), in both modes.

### 2.4 Command-policy translation (the engine stays flag-blind)

`app.run` — the single programmatic entry every UI action and every control-channel
`engine.execute` funnels through (`control.rs:235` → `app.run`, `lib.rs:1869`) — calls
`projection_policy` (`lib.rs:1889`, `sketch_tools.rs:1623-1639`); dialog preview/apply
calls it too (`dialogs.rs:7205`):

| # | Behaviour | Evidence |
|---|---|---|
| C1 | `sketch.project` / `sketch.intersect` / `sketch.include_3d` get `strict_occurrence_references: true` (default false in the engine: ambiguous sketch sources and other placements of the receiving component keep ordinary links) and the displayed copy's `path`. | `sketch_tools.rs:1626-1633`, `projection_paths` `:1641+`; engine `crates/engine/src/cmd/sketch_project.rs:26`, `:935-938`, refusals `:385,390,421,426,441`. |
| C2 | `sketch.delete` / `selection.delete` get `preserve_projection_link: true` (default false in the engine: the remainder of a partially deleted projection breaks off into normal geometry; true keeps identifiable members linked). | `sketch_tools.rs:1634-1638`; `delete.rs:133-136` (Delete request), `sketch_tools.rs:1410` (glyph deletion); engine `crates/engine/src/cmd/sketch.rs:403`, `:5462-5465`, `crates/engine/src/cmd/delete.rs:351`. |

An explicit caller's value always wins (`entry().or_insert`). Because these are per-call
parameters, **saved designs never record the flag**; a design edited with the flag on
stores the *result* (link placement, omitted source edges — the format work that landed
with #2523), which any release reads the same way.

Consequence worth naming: the policy injection applies to *programmatic* callers routed
through the desktop app (control channel, MCP), not only to interactive clicks. Scripts
that pass explicit values are unaffected; scripts that omit them get the strict/
preserving defaults once the flag is on by default. The standalone engine library keeps
its documented defaults.

### 2.5 Infrastructure surfaces

- The checkbox itself: `dialogs_dense.rs:626-630`, publishing the scenario handle
  `project:link-tools`; label/help strings `ui.project_link_tools` /
  `ui.project_link_tools_note`.
- Control channel: `ui.set {"projectLinkTools": bool}` (generic `UiState`
  serialization, `control.rs:1272+`); malformed values are refused
  (`dialogs_sketch_tests.rs:1209`). The key is not documented in
  `docs/control-protocol.md`.
- Locale: the two strings live in **12 git-tracked files** — 11 catalogs (`en`, `ar`,
  `cs`, `de`, `fi`, `he`, `ja`, `ka`, `ko`, `vi`, `zh`; of 39, the others fall back
  to English) **plus `assets/locales/pending/russian-interface.json:1179-1180`**,
  which carries both. The pending file matters: after a merge, main's Generated files
  workflow runs `cargo xtask fold-pending` (`xtask/src/pending.rs`), which folds
  pending keys into their catalogs and deletes the file — leaving the keys there
  resurrects them into `ru.json` as orphans, and no gate catches it (`cargo xtask
  i18n` checks missing keys, never orphaned ones). Removal must edit all 12 files.
  (This corrects the internal task brief's "every catalog" note; the GitHub issue
  itself makes no locale claims — its table is about behaviour.)
- Documentation: `docs/book/src/guide/sketching.md` describes the option in four
  places (lines ~318, ~348, ~360, ~378).
- Flag reads, counted honestly: **19 runtime reads across 9 files** — `tools.rs` (3:
  :589, :623, :724), `context_menu.rs` (3: :2091, :2148, :2224), `sketch_tools.rs`
  (4: :1410, :1628, :1630, :1637), `sketch_link_tree.rs` (2: :25, :75),
  `timeline_left/plan.rs` (2: :51, :190), `browser_cache.rs` (2: :127, :162),
  `delete.rs` (1: :135), `viewport.rs` (1: :11578), `dialogs_dense.rs` (1: :628;
  :630 is the note string, not a read) — plus two cache/plan **struct field
  declarations** (`plan.rs:36`, `browser_cache.rs:105`) and `lib.rs`'s field
  definition and default (:539, :580), which are not reads. This confirms and
  completes the internal task brief's consumer list; the issue itself lists
  behaviours, not files.

### 2.6 What the flag does **not** change (negative inventory)

- Viewport hit ordering and Select Other.
- Model edge/vertex direct constraining and dimensioning (#6348, #7912) — both modes.
- Axis references for Coincident/Collinear/Tangent (projected axis reference,
  `axis_operand`) — both modes; only the *reachability* of the axis differs (§2.3 P1).
- Engine command defaults — always the legacy values unless explicit params say
  otherwise.
- Saved designs and the file format — nothing records the flag.
- The Fix tool's hint text (identical both modes, `symmetry_pick_tests.rs:252-259`).
- Foreign sketch **points**: never offered to constraint tools at all — `pick()`
  returns the active sketch's points only (`viewport.rs:5113-5117`), and
  `project_pick` has no `SketchPoint` arm. So the bare-id hazard of P1-off is
  curve-only.

### 2.7 The issue's six claims, checked

| Issue claim | Verdict |
|---|---|
| Projected/lost point colours; display-only, matches how lost curves are already drawn | **Confirmed** (D1; `view.rs:747` is unconditional). |
| Browser and timeline rows; display-only | **Confirmed** (D2, D3). Rows run existing commands; nothing behavioural hides behind them. |
| Right-click grouping + Fix hidden on projected geometry | **Confirmed** (M1, M2). "Fix on geometry its link already fixes is behaviour nobody would choose" — with the flag off the menu offers Fix and the command refuses with a note; on-mode merely moves the refusal into the menu's enabled state. |
| Clicking another sketch's curve in a constraint or Dimension tool projects it | **Confirmed** (P1, P2; reproduced in the app, §2.8 and probe2 case D). |
| Deleting part of a projection keeps the rest linked | **Confirmed** (C2). A real command-default change; `Break Link` remains the explicit way to free geometry, and ambiguous remainders still break off (engine decides identifiability). |
| A pick inside another copy of the part being sketched is refused; a repeated sketch source needs a specific copy | **Confirmed** (C1). The refusal messages exist (`sketch_project.rs:385-441`); the old acceptance could silently bind the wrong copy — the model-level twin of the bare-id collision. |
| "Design results don't change for existing designs" | **Confirmed with one nuance**: designs don't record the flag, but a design *edited* under the new defaults stores different link data (preserved members) than the legacy path would have — which is the intended change, and old designs reopen and rebuild unchanged. |

The issue missed: the control-channel key (§2.5), the policy injection reaching
programmatic callers (§2.4), the plan/browser cache keys (D3), the status strings (P3),
the four documentation sections, and the fact that the checkbox label/handle are
scenario/test surfaces.

### 2.8 The legacy path's own defect — reproduced

The legacy branch (`tools.rs:596-602`) takes the first `SketchCurve` hit of any sketch
as a bare id. Curve ids restart per sketch (`l1`, `l2`, …), so a foreign curve's id
usually *also exists* in the active sketch. The engine resolves ids in the active
sketch only (`sketch.rs:1191-1203`). Two outcomes:

- The active sketch has no such id → the command refuses: `unknown sketch curve 'l1'
  (x and y name the sketch's own axes)` (probe2, pre-check; `sketch.rs:1202`).
- The active sketch **has** the same id → the command constrains **the active sketch's
  same-id curve — a curve the user never clicked — and succeeds silently**.

The second outcome was pinned at pick level by
`symmetry_pick_tests.rs:219-249` ("Both sketches contain c1") but never run to
completion. I reproduced it end-to-end (`target/sketch-crosspick/probe3.py`, log
`probe3.log`): sketch A owns `l1` at y = −8; the active sketch B owns its own `l1` at
y = 15; with the flag off (today's default), Symmetry's third pick clicks (6, −8) —
squarely on A's `l1`:

- Result: constraint `k1 {symmetric, p, q, l: B's own l1}` applied with **no error, no
  projection, no link**; `q` jumped from (−12, −3) to (10, 25) — mirrored about the
  y = 15 line the user never clicked (`collision-state-1.json`).
- Same clicks with the flag on: A's `l1` is projected into B (`l2`, link `j1`) and the
  constraint ties to that projection; `q` at (10, −21), mirrored about y = −8 — the
  line actually clicked (`collision-state-2.json`).

So the legacy path is not "the old behaviour users rely on"; it is a latent
wrong-result bug that fires exactly when the user does what the issue asks to support.
The codebase already treats cross-sketch bare ids as solved everywhere else: dialog and
selection picks qualify a foreign curve with its sketch (`curve_pick`,
`selection.rs:311-314`, #3726), and I verified the selection route is safe — an idle
click on a foreign curve selects it as an *External sketch curve*, and a constraint
started from that selection does nothing (`probe4.py`, `probe4.log`: "External sketch
curve l1", sketch B unchanged). `tools.rs:596-602` is the one remaining unqualified
path. #12897 describes this defect in its own words ("the constraint ties to the curve
of the edited sketch that has the same id, not to the one you clicked").

---

## 3. History: why the option is session-only

All commits below are on `upstream/main` (PR #2523, merged 2026-11-25 as `e365ff48a1`).

1. **`53db4625e0` (Nov 19) — the feature.** Everything behind a *persisted preference*
   `projection_workflow_ui` in Preferences › Sketch. The commit message states the
   containment strategy explicitly: "Keep projection display, picking, browser and
   history rows opt-in. Preserve main's partial-delete and ambiguous-reference
   defaults. Add explicit `preserve_projection_link` and `strict_occurrence_references`
   inputs, routed by the opt-in UI with the actual picked path. **The engine reads
   command inputs only.**"
2. **`e2b4f9859b` (Nov 21) — lost point colours made unconditional.** Responding to a
   review request (the same complaint as #5048/#23472: a lost projected point is
   indistinguishable from a healthy one), projected/lost point colours were turned on
   always, while the legacy pick order was kept when the preference was off.
3. **Maintainer review (bherbruck, PR #2523):** "we're not adding Preferences rows, so
   `projection_workflow_ui` needs to go from Preferences › Sketch. Please make the
   projection-link management (Break Link and Fix on projections) and
   occurrence-aware picking **either always on, if old designs and existing menus
   behave the same, or an option in the Project tool's own options panel**."
4. **`66e3539d6c` (Nov 24) — moved into Project, session-only.** The preference, its
   rows, strings and prefs tests were deleted; the same default-off workflow became a
   session-only tool-panel option ("the option is never exported or restored as a
   saved preference"). The regression
   `project_link_tools_are_a_session_option_in_the_project_panel`
   (`dialogs_sketch_tests.rs:1195-1231`) pins: default off, checkbox toggles it, the
   removed preference cannot enable it, exports exclude it, the choice lasts the
   session.
5. **`f1dc9aa821` (Nov 24, 14 minutes later) — the colours re-gated.** The
   unconditional colours from step 2 were put back behind the option: "Preserve main's
   determined/free point colours when Project's session option is off."

**Why session-only, therefore:** not a technical constraint but the least-committal
container available at each fork in the road. The maintainer's first-listed choice
("always on") was conditional on old designs *and existing menus behaving the same*.
Old designs are unaffected (per-call parameters), but menus, picking and delete
semantics do change — so the author took the second-listed choice, a tool option. And
because the maintainer had just removed the preference (no new Preferences rows), and
because the author wanted "Changes a default: no" to hold for the merge (it did — the
maintainer confirmed it), the option was made session-only and never persisted: no
preference row, no saved state, no format surface — the smallest possible commitment,
easy to flip or remove later. Step 5 shows the same logic applied to display: once the
whole workflow was one opt-in, its display vocabulary had to be opt-in too, or the
option would have been incoherent (rows and grouped menus off, but reference colours
on).

**What the team was protecting:** (i) the two genuine command-default changes
(delete-keeps-link, strict occurrence refusals) becoming defaults; (ii) the changed
pick order; (iii) review cost — the defaults rules require maintainer agreement for a
`yes`. Notably, nobody defended the legacy cross-sketch pick as *correct*; #12897
(open, unclaimed) calls it a bug, and the merged PR kept it only as "main's original
ID routing and hit order".

**Does the hold-back still stand on current main?** The merge was three days ago;
nothing has changed since. The old-designs condition is satisfied and was satisfied
then. What has changed is the framing: the issue now asks the maintainer to make the
`yes` decision explicitly, with the collision hazard reproduced as evidence that the
legacy pick path is not a behaviour to preserve but a defect to remove. The one
argument that still has force is (iii): a defaults change needs maintainer agreement —
which is exactly what §7 asks for. Session-only-vs-persisted is moot once the option
is removed entirely.

---

## 4. The decision space

### 4a. Flip the default only (keep an opt-out) vs remove the checkbox

**Recommendation: remove the checkbox and the flag entirely.** The mature-CAD survey
confirms this (§7-Q1, Appendix B): in Fusion, the Project/Include family is the only
way foreign geometry enters a sketch, and its two projection preferences gate only
unasked-for automation — never the semantics of a deliberate click.

- The preferences skill: "Don't add a preference to keep a disputed or broken
  behaviour around, or to paper over a problem. Fix the problem." and the PR template:
  "Don't add a setting to keep old behaviour nobody would choose." The legacy *pick*
  path is broken (§2.8) — nobody would choose a pick that can silently constrain the
  wrong curve. Keeping it as an opt-out would preserve a wrong-result bug one checkbox
  away, and it is the part of the flag the issue's title names ("picking").
- The legacy *policy* behaviours (delete breaks remainder, lenient occurrences) are
  not broken, but their escape hatch already exists where the repo wants it: explicit
  command parameters (§2.4 C1/C2), which scripts and power callers can pass today and
  which the engine documents. A UI checkbox is the wrong escape hatch for those — it
  re-bundles six behaviours (the issue's central complaint) and resets every session.
- Reconciling with the Changes-a-default rule (CONTRIBUTING.md:518, PR template): the
  rule's template form is "yes — <what>, old behaviour kept behind preference <name>",
  which does not fit — there is no preference, and the old behaviour of the two policy
  items is kept not behind a setting but behind the commands' explicit parameters, the
  same channel #2523 built for exactly this purpose. The repo's own check
  (`parseDefaults`, `scripts/pr-checks/pr-checks.js:51-80`) sanctions exactly this
  case: a `yes` whose detail ends "approved by the owner", gated on the
  maintainer-applied `owner-approved` label. The precedented wording (added by #20247;
  used with an explicit-command-parameter escape hatch in #20464, also #21641, #20489,
  #21971) is:

  Changes a default: yes — projection display and picking, Delete keeping a partially deleted projection linked, and strict occurrence references are on by default; `strict_occurrence_references: false` and `preserve_projection_link: false` give the old result; approved by the owner

  (one physical line in the PR body — `parseDefaults` matches the value on the
  `Changes a default:` line only).

  This parses as the owner form (verified against `parseDefaults`; the backticked
  parameters survive because defaults parsing keeps inline code). Do **not** instead
  write "old behaviour kept behind preference `preserve_projection_link`": that
  letter-passes the preference form but is dishonest — a command parameter is not a
  preference — and gaming the check is worse than using its sanctioned branch. The
  maintainer's agreement is then expressed mechanically by the `owner-approved`
  label. The pick-path change is a bug fix (the template: "Fixing janky or
  unintended behaviour is a bug fix, so `no`") and the display items are `no` by the
  same list, but one PR needs one line; the owner form covers the whole change
  honestly. If maintainers prefer the letter of the preference form, the fallback is
  the issue's two-step split (below), where step 1 is `no` and step 2 is `yes` with
  the owner form.
- One more fact that decides 4a outright, stated in §1: **no click-through reference
  workflow exists in the constraint or Dimension tools in either mode** (the Project
  dialog works in both modes). Under legacy, a foreign-curve click refuses (probe2 A)
  or silently constrains the wrong curve (probe3 A). Removing the flag removes no
  tool capability; the only thing it removes is a wrong-result failure mode.

**Single PR or the issue's two-step split?** The issue offers: (1) display/menu rows
(`Changes a default: no`), (2) picking + delete + occurrence (`yes`, old behaviour
gone). The split makes each defaults line accurate and lands the uncontroversial half
early. Its costs: the checkbox must survive step 1 with a now-false label ("display"
would no longer be behind it) or be renamed (churning locale strings twice), and the
test migration is split across two PRs with interlocking fixtures (the appearance test
drives the flag for colours; the link-tree fixture sets it for rows). I recommend
**one PR** — one topic, one issue, one atomic default, one test migration — with the
two-step split held as the fallback if reviewers ask for smaller steps. The PR should
be organized in reviewable commits (display, menus, picking, policy, strings+docs,
tests) so the split can still be extracted during review if wanted.

### 4b. Keep the six behaviours bundled or unbundle them

**Recommendation: keep them bundled as one default state; do not add per-behaviour
options.**

The six behaviours are not six features; they are one model (§1) seen from six angles:
what a reference looks like (D1, D2, D3), how its menu reads (M1, M2), how it is
picked (P1-P3) and how it lives and dies (C1, C2). Unbundling options would be the
"disputed behaviour behind a setting" the preferences skill rejects, and six
checkboxes in Project is the reductio. The risks genuinely differ per behaviour, but
the right place for the differences is the review of this design, not user-facing
switches:

- D1-D3, M1-M2: display/menu only; reversible; no design impact.
- **P1-P3: the highest-risk group.** P1 replaces the pick pipeline itself; if it ever
  regresses it can silently constrain wrong geometry — the very bug class it fixes —
  which is why §5 turns the collision fixture into a completion-level regression and
  makes the click-flow UI scenario a required deliverable, not an option. Within
  the group, the residual behaviours are bounded: clicks near foreign geometry now
  create projections (a visible side effect; see the undo note below), and a click on
  a foreign curve lying on or near an origin axis resolves to the axis (§7-Q8
  analyses this mirror-image regression class in full and, on the survey evidence,
  accepts it).
- C2: medium — Delete now preserves the remainder. `Break Link` (and ambiguous
  break-off) remain the explicit path to free geometry.
- C1: medium — new refusals where the old path could bind the wrong copy; explicit
  `path` or `strict_occurrence_references: false` answers each.

Known wrinkle to document rather than fix here: a foreign-curve pick runs
`sketch.project` as its own command and then the constraint command, so the click
leaves **two undo entries**. One undo removes only the constraint and leaves an
orphaned projection plus its link row; the second removes the projection (that
two-step shape *is* §7-Q5). This is the behaviour that shipped in #2523 and the issue
author tested it without complaint; collapsing the two steps means teaching constraint
commands to accept `{sketch, curve}` refs and project internally — a larger engine
change I would not bundle into a defaults flip (§7-Q5).

### 4c. Keep or delete the legacy pick path in `tools.rs`

**Recommendation: delete it — physically, in the PR's first commit.**

The `else` branch at `tools.rs:596-602` is the collision hazard. It does not become
unreachable by flipping the default alone: the checkbox and the `ui.set
projectLinkTools` key can still set the flag false, so as long as they exist the
branch stays reachable. It dies by deletion, at commit 1 (§6), together with the flag
gate on `project_pick` and the Dimension join. Deleting it:

- removes the only unqualified foreign-id path (§2.8);
- lets `active_entity` / `axis_pick` / `project_pick` become the single pick
  pipeline (the branch collapses to the current enhanced order);
- deletes the dual-path structure the tests have to mirror (§5).

One honest-failure fix belongs in the same commit: `project_pick` runs
`app.run("sketch.project", …).ok()?` (`tools.rs:1346`) and drops the error, so when
the reference is already projected the tool path is a **silent no-op** — the click
does nothing and says nothing. The dialog paths already surface that refusal as
guidance (`already_linked`, `dialogs.rs:4569-4573`). Surface the same error on the
tool path (set the status from the `Err` before returning `None` — a one-line change)
so every refusal of a pick explains itself. This fits the same theme as deleting the
legacy branch: a pick may refuse, but it must never silently do nothing or silently
do the wrong thing.

If — contrary to 4a — maintainers keep any legacy opt-out, then that path **must** at
minimum stop taking foreign hits as bare ids: filter `Hit::SketchCurve`/`SketchPoint`
to the active sketch in the legacy branch too, so the opt-out refuses foreign picks
instead of mis-resolving them (a three-line change; the refusal then matches the
pre-projection era's honest failure mode). An opt-out that keeps the collision is not
shippable given §2.8. This is a conditional recommendation: with the checkbox removed
it is moot.

### 4d. Does the bare-id collision need its own fix regardless?

**Recommendation: no separate engine fix; the fix is the deletion in 4c, plus a
regression test that would fail if the bare-id path came back.**

- The engine's id resolution (`sketch.rs:1191-1203`) is correct engine semantics: a
  script naming `l1` means the active sketch's `l1`. The defect was the UI feeding a
  foreign curve's id as though it were the active sketch's. That input path is what
  4c deletes.
- The selection path is already safe (§2.8, probe4) and needs nothing.
- The regression test: keep the both-sketchs-own-`c1` fixture from
  `symmetry_pick_tests.rs:219` and run the pick **to completion**, asserting the
  constraint lands on the projection of the clicked curve (and a link exists) — the
  in-repo form of probe3. That test fails if anyone reintroduces bare-id foreign
  picks.

#12897 is thereby **partially addressed, not closed**: this change implements its
curve half (project-on-constraint, plus the collision complaint). Its remaining asks
— foreign sketch *points* (not even hit-testable for tools today, §2.6), the *one
undo step* form (§7-Q5), and *reuse of an existing projection* (partly improved by
the §4c error-surfacing; full reuse means resolving to the existing link) — should be
owned by a follow-up issue spun off from this PR so the work is not lost. §6 files
that follow-up after merge. [Review round 3 added one more to that list: a foreign
**construction** curve currently projects as model geometry — `project_pick` passes
no construction param, while the Project dialog has a Construction option — so
construction-ness is lost on the pick path. Held out of this PR deliberately.]

---

## 5. Test migration plan

Sixteen existing tests touch the flag. File-by-file, what each becomes:

**`symmetry_pick_tests.rs`**
1. `another_sketchs_curve_uses_legacy_picks_or_the_enhanced_projection_workflow`
   (:219) — the legacy branch asserts removed behaviour (bare-id picks, no
   projection). Becomes enhanced-only, renamed (e.g.
   `another_sketchs_curve_is_projected_even_when_ids_collide`), keeps the deliberate
   c1/c1 fixture, and — strengthened per 4d — runs the command to completion and
   asserts the constraint targets the projection (link exists; wrong-curve outcome
   impossible). This is the collision regression.
2. `fix_keeps_the_generic_constraint_hint_with_projection_ui_off_or_on` (:252) — the
   hint is identical in both modes; drop the loop, keep the assertion once.

**`dimension_create_ui_tests.rs`**
3. `dimensioning_another_sketchs_curve_requires_the_projection_ui_option` (:73) —
   inverts: dimensioning another sketch's curve now projects it with no option.
   Rename accordingly (e.g. `…projects_it`); keep the link + dimension assertions
   from the on-branch.

**`dialogs_sketch_tests.rs`**
4. `projection_dialog_preview_and_apply_keep_explicit_policy_and_displayed_copy`
   (:1151) — drop the `enhanced` loop; the UI now always injects strict + path.
   [Erratum, fixed after review: this test has no explicit-policy loop — the
   `None`/`Some(false)`/`Some(true)` matrix lives in item 8's test
   (`projection_inputs_take_the_strict_default_and_explicit_inputs_win`), where it
   survives intact and still proves explicit inputs win.]
5. `project_link_tools_are_a_session_option_in_the_project_panel` (:1196) — **deleted**
   with the checkbox. Replace with a small hostile-input regression in the same file:
   after removal, `ui.set {"projectLinkTools": …}` returns **ok but does nothing** —
   the generic `UiState` deserialization silently ignores the unknown key, so today's
   malformed-value refusal becomes a silent ok; the test must pin that outcome
   explicitly (both a boolean and a malformed value), plus: no `project:link-tools`
   handle is published, and preferences exports still never contain the key. Keep the
   removed-preference guard (`ui.prefs {"projection_workflow_ui": true}` refused) —
   it still documents that no preference can appear behind this behaviour.

**`viewport_appearance_tests.rs`**
6. `projected_and_lost_point_colours_require_the_project_option` (:650) — inverts:
   projected/lost point colours with no option, for live and lost links (keep the
   theme-import technique and the `lost` loop); assert the determined/free colours no
   longer appear for linked points. Rename (e.g.
   `projected_and_lost_point_colours_need_no_option`).

**`context_menu.rs`**
7. `projected_geometry_context_menu_breaks_its_link_and_allows_trim` (:4779) — drop
   the `enhanced` loop, then resolve the off-branch's **three mode-conditional
   assertions** to the on-form; they are not identical today: the Break Link label
   becomes "Break Link (whole projection)" (`:4817` — the off-branch asserted the
   plain "Break Link"), its position moves into the Projection section after Move
   (`:4821` — the off-branch asserted the *old-position* entry, before Move), and
   Fix/Unfix becomes disabled on the projected selection (`:4822` — the off-branch
   asserted it enabled). The mode-independent assertions (exactly one Break Link,
   the four link commands enabled, the action frees the edge, Trim then cuts it —
   #10417) carry over unchanged.

**`sketch_link_tree.rs`** (fixture `harness(enhanced)` at :159 loses its parameter)
8. `projection_compatibility_inputs_follow_the_project_option_and_explicit_inputs_win`
   (:181) — drop the `enhanced` loop, keep the explicit-inputs matrix.
9. `partial_projection_delete_keeps_the_ui_choice_through_confirmation_and_reopen`
   (:229) — the UI now always requests preservation; keep the confirmation and
   reopen assertions with `preserve_projection_link == true`, drop the
   mid-confirmation flag-toggle case.
10. `direct_ui_delete_honours_explicit_preservation_in_both_project_option_modes`
    (:260) — becomes: explicit `false`/`true` params still win over the injected
    default (the entry().or_insert contract), single mode.
11. `projection_rows_and_folds_require_the_project_option_in_browser_and_history`
    (:282, `harness(false)`) — inverts: rows and folds present with no option.
    Rename (e.g. `projection_rows_and_folds_show_in_browser_and_history`).
12. `projection_display_option_does_not_change_the_constraint_command_policy`
    (:329) — the substance (constraint commands get no injected policy) survives;
    drop the loop and the name's "option".
13-16. `projections_are_listed_under_their_sketch_with_their_placement`,
    `the_eye_hides_a_projection_without_touching_the_sketch`,
    `a_lost_source_is_marked_and_the_menu_manages_the_projection`,
    `a_lost_projection_is_repaired_by_picking_its_new_source` — already `harness(true)`;
    mechanical fixture change only.

**New tests** (all in the existing area files, per the tests skill):
- The collision regression (item 1, strengthened).
- Point colours without an option (item 6, inverted).
- `ui.set projectLinkTools` is ok-but-inert (item 5's replacement, asserting the
  post-removal outcome explicitly).
- One browser/timeline row presence test without the flag (item 11's inversion
  covers it).
- **Required, not optional:** a UI scenario in `crates/ui-egui/tests/scenarios/`
  exercising the cross-sketch click flow — constrain a point to another sketch's
  curve, see the projection created, undo twice and see both gone (the orphaned
  projection after one undo is part of the assertion, matching §4b/Q5). P1 is the
  highest-risk behaviour (§4b); the harness tests cover the pick logic, and the
  scenario covers the ribbon/tool flow a user actually drives. It lands with
  commit 1 (§6), whose behaviour it pins.

No engine tests change: the engine's defaults and both parameters' semantics are
untouched.

---

## 6. Rollout and validation plan

**Implementation order (one PR, commits in this sequence):**

1. **Pick path and policy together.** Physically delete the legacy branch in
   `tools.rs` (P1), keep the enhanced order as the only order; drop the flag gate on
   `project_pick` (P1) and the Dimension `joins` (P2); surface the already-projected
   refusal in `project_pick` (§4c's honest-failure fix); and in the same commit make
   `projection_policy`, `delete.rs` and `delete_glyph` inject the enhanced values
   (`true`) unconditionally (C1, C2). These must land together: after the pick gate
   drops but before the injection flips, `project_pick`'s internal
   `app.run("sketch.project")` would run with `strict_occurrence_references: false`
   and no `path` — click-projection without the strict-occurrence protection that
   today's flag-on mode provides, an intermediate state that exists in no shipped
   mode and is exactly the wrong-copy hazard class C1 exists to prevent. The
   engine's own parameter defaults stay at their documented legacy values — the
   injection moves, not the engine — so scripts passing explicit values and the
   standalone engine are untouched, and the parameters remain the escape hatch
   (§7-Q4). Migration items 1, 3, 4, 8-10, and the required UI scenario (§5), which
   depends on this commit's behaviour and asserts its two-undo shape.
2. Display + menus: colours (D1), rows (D2, D3), menu grouping and Fix state (M1,
   M2), cache keys. Items 6, 7, 11-16.
3. Remove the flag: `lib.rs` field/default/doc, `dialogs_dense.rs` checkbox row +
   handle, `ui.set` key disappears with the field, locale strings from all **12**
   files (11 catalogs + `pending/russian-interface.json:1179-1180` — §2.5),
   sketching.md sections rewritten to describe the behaviour (not the option).
   Item 5 + its replacement, and item 2 (the Fix-hint test's loop is dropped here;
   the assertion compiles unchanged through commit 2).
4. Tests per §5 as each commit lands (a failing test lands with its fix; the tests
   skill's placement rules apply — existing files only).

**Push cadence (claim-keeping):** the draft PR must receive pushes at least daily —
a draft with no pushes for 72 hours may be taken over, and the claim lapses after 14
days without pushes; progress comments do not stop that clock. Plan incremental
pushes as the review rounds validate each commit above, rather than one push at the
end. (`cargo xtask fast` per commit keeps each push cheap; `cargo xtask ci` before
the first push and after locale/doc edits.)

**Gates:** `cargo xtask fast` before each commit; `cargo xtask ci` before pushing
(includes `cargo xtask lists` for the catalog sort after string removal, and the
i18n/constructor/locale audits); `cargo xtask i18n` after the catalog edits — and a
manual grep that both keys are gone from **all 12** files, since no gate catches
orphaned keys (§2.5). Check load before building on the shared machine and build
with `nice`. Nothing in this change touches `solidcore/` or `crates/smlib/`, so no
kernel `Test change:` line.

**PR body must state the new programmatic defaults explicitly** (§7-Q4): commands
routed through the desktop app now get `strict_occurrence_references: true` and
`preserve_projection_link: true` unless they pass explicit values; the standalone
engine is unchanged.

**Evidence for the PR** (own screenshots, per the contributing skill — this is a
visible UI change):
- Before/after at 1280×720 of the Project panel (checkbox gone) plus the small-window
  check for the panel layout change.
- Before/after of the picking behaviour, from the probe2/probe3/probe4 setups —
  ideally re-run on the PR head so the "after" is the real change, not the flag-on
  state: (a) covered-axis third pick (probe2 A/C — a constructed case, not the issue
  reporter's; #23472 never mentions axes): before = refusal, after = axis wins; (b)
  off-axis foreign line (probe2 D / probe3 B): before = refusal or silent wrong
  constraint, after = projection + correct constraint; (c) the collision case
  (probe3 A): before = q mirrored about the never-clicked y = 15 line, after = about
  the clicked y = −8 line. The state dumps (`collision-state-*.json`) go in the PR
  body as the measured values; screenshots of the two collision outcomes side by side
  make the wrongness visible.
- Lost-point colour: one screenshot of a lost projection before (healthy colour) and
  after (red), the #5048 case.

**Rollout:** single merge to `main` behind maintainer `approved-for-ci` per the usual
flow, with the `owner-approved` label carrying the defaults agreement (§4a). No
format migration, no preference migration, no version gate: old designs reopen
identically; the only observable differences are the ones catalogued in §2.

**Post-merge:** watch #23472 (and the PR thread) for reports of unintended
projections or unexpected Delete/occurrence behaviour in the first days; file the
#12897 follow-up issue (one-step projection, reuse of an existing projection,
foreign sketch points — §4d) so the remaining asks have an owner; keep an eye on the
fold-pending run to confirm the ru keys did not resurrect. The change is cleanly
reversible: nothing persists the flag, designs record results rather than modes, and
a revert of the PR restores the status quo ante for every user.

---

## 7. Decision record and the one remaining ask

The questions this design raised are now decided — on the reproduced evidence
(§2.8), the repo's own rules, and a survey of how mature CADs handle each case
(Appendix B), with the issue owner's authorization to settle on that evidence
rather than leave open asks. They are recorded below for traceability. The repo's
own gate still applies: a defaults change needs the owner's agreement on the PR.

### The one ask

**Owner sign-off on the defaults change.** The PR carries `Changes a default: yes`
in the owner form (§4a) — *yes — <what>; `strict_occurrence_references: false` and
`preserve_projection_link: false` give the old result; approved by the owner* — with
the full evidence package: the collision reproduction (§2.8), this decision record
and the mature-CAD survey (Appendix B). Agreement is expressed by the
maintainer-applied `owner-approved` label (precedents #20464, #21641, #20489,
#21971; form added by #20247; the letter-passing "kept behind preference" variant
was rejected as dishonest — a command parameter is not a preference). Scope caveat,
named so nobody is surprised: the label's description reads "Owner reviewed a
sensitive-path change (kernel, CI, build scripts, deps)" and precedent #20464 was a
kernel change, while this PR is pure UI; #20247 — the owner's own statement of
purpose — supports the form for any approved default without a preference. If a
maintainer reads the label blurb as a mismatch, or prefers smaller steps, the
fallback is the two-step split (§4a), whose `yes` half is smaller and can carry the
question again.

### For the record (no sign-off needed)

**New programmatic defaults.** With the flag gone, every `sketch.project` /
`sketch.intersect` / `sketch.include_3d` / `sketch.delete` / `selection.delete`
routed through the desktop app (control channel, MCP) gets
`strict_occurrence_references: true` and `preserve_projection_link: true` unless it
passes explicit values (§2.4). Scripts that omitted them and relied on lenient
acceptance will now see the strict refusals; the standalone engine and explicit
params are unaffected. There is no cheap interactive-only scoping (the single
`app.run` funnel covers `project_pick`'s internal projection too; scoping it would
recreate the two-world split and leave MCP callers the programmatic twin of the
collision). The PR body states this explicitly.

### Decision record

- **Q1 — Remove the checkbox, no UI escape hatch. DECIDED: remove.** The legacy
  pick path is a wrong-result bug (§2.8; #12897's own description), not a behaviour
  to preserve; the two policy behaviours keep their explicit-parameter escape
  hatch. The survey confirms the model (Appendix B): Fusion's official
  Project/Include documentation describes the tool family as bringing geometry
  "from outside a sketch into an active sketch" — projection is the only entry
  path. Fusion does ship two projection preferences ("Auto project edges on
  reference", "Auto project geometry on active sketch planes"), but they gate only
  *implicit* automation — whether Fusion projects geometry for you unasked; with
  them off, the explicit reference path stays correct. No surveyed system ships a
  switch that makes pick semantics incorrect again. The disanalogy with our
  checkbox is the point: Fusion's preferences gate a convenience that happens
  without the user asking; our checkbox gated the semantics of a *deliberate*
  click on a foreign curve (plus display, menus and delete) — and its "off" state
  was not an honest refusal but the collision. Honest caveat: had this checkbox
  been merely an "auto-project on reference" convenience, keeping it as a
  persisted preference would be the Fusion-like pattern; it never was that (the
  issue's bundling complaint).
- **Q2 — The `Changes a default:` line. RESOLVED (round 1): the owner form.** See
  the ask above; `parseDefaults` (`scripts/pr-checks/pr-checks.js:51-80`) accepts
  the form once the label is applied.
- **Q3 — One PR or two. DECIDED: one PR.** No CAD relevance; the repo rules leave
  step size to reviewer preference. One PR means one sign-off, one atomic default
  and one test migration, with the commits still extractable into the issue's
  two-step split during review if a maintainer prefers smaller steps (§4a).
- **Q4 — Programmatic defaults. DECIDED: uniform injection; recorded above.** The
  survey's API evidence: Fusion's ecosystem drives the same projection semantics
  programmatically (the third-party fusion-mcp `sketch_project` tool wraps the
  identical Project semantics); no surveyed CAD API offers a mode in which
  references silently mis-bind. Uniform injection with an explicit-parameter
  override is "the API mirrors the UI semantics"; an interactive-only scope would
  leave MCP callers the programmatic twin of the collision.
- **Q5 — Undo shape of a foreign-curve pick. DECIDED: keep two steps** (a separate
  `sketch.project`, then the constraint), with the one-step form deferred to the
  #12897 follow-up (§4d). The survey shows each of our two paths already matches
  the respective best practice: in Fusion a foreign sketch's curve enters only via
  an explicit Project/Intersect — a separate user action before constraining
  (naturally two steps) — while model edges are auto-projected on reference, a
  long-standing community complaint ("Why does Fusion 360 project so much
  geometry?"), where the same thread's answer names the inline alternative:
  SolidWorks stores the edge reference without creating projection entities
  ("such as Solidworks works"). SolidCraft's model-edge path is one step
  (SolidWorks-style internal projection, #6348); its foreign-curve path is two
  steps (Fusion-style explicit projection). A single undo leaves an orphaned
  projection and its link row — visible and individually undoable; worth knowing
  when triaging reports.
- **Q6 — #12897. RESOLVED (round 2): do not close; partially addressed.** This PR
  implements its curve half (project-on-constraint and the collision complaint);
  its other asks — foreign sketch points (not hit-testable for tools today,
  §2.6), the one-step form (Q5) and reuse of an existing projection — go to the
  follow-up issue §6 files after merge.
- **Q7 — The `projectLinkTools` control key. DECIDED: remove.** No CAD relevance
  (our own protocol). The key is undocumented, its only users are the tests being
  migrated (round-2 verified), and the write key is ok-but-inert after removal
  (serde ignores unknown fields; §5 item 5 pins it). The read side goes with it:
  the same `UiState` serialization puts `projectLinkTools` in `ui.get` /
  `ui.inspect` reply payloads today, and the field's removal removes it there too.
- **Q8 — The axis shadow. DECIDED: accept the residue; no distance-aware
  tiebreak.** The analysis stands as previously recorded: for every axis-taking
  tool (Symmetry's third pick, Coincident, Collinear, Tangent) the enhanced order
  hoists `Hit::Axis` above foreign curves and model edges (`tools.rs:589-595` then
  `:621-623`; axis reach 5 px at `viewport.rs:5811`, foreign curves 6 px at
  `:5523`), so a click on a foreign curve on or near an origin axis resolves to
  the axis; there is no Select-Other escape while a tool runs
  (`select_other.rs:527-531`) and the Project-tool-first flow is the remaining
  escape. Under legacy the same click refused (probe2 A) or constrained the wrong
  curve (probe3 A); a foreign curve exactly on the axis is geometrically
  equivalent for every axis-taking tool; the residue is confined to near-axis
  clicks on non-collinear foreign curves within the 5 px reach (amplified to the
  view-crossing axis only for users who enabled `origin_axes_across_view`, #11123,
  off by default). The survey settles the choice (Appendix B): **Fusion cannot
  constrain to axes at all** — Autodesk's official article says "axes or planes
  are not able to be referenced to in constraints", and the solved community
  thread explains why: "the sketch axis in fusion are just visual, not real
  geometry. You'll just have to create a construction line yourself." SolidWorks
  does support axis relations ("between sketch entities and planes, axes, edges,
  or vertices") but is also the direct-cross-sketch outlier (§1). The
  axis-vs-foreign-curve conflict is the product of SolidCraft's *unique*
  capability combination — constraints may reference axes *and* foreign curves
  project on click; Fusion has neither capability, so the conflict cannot arise
  there. Axis priority preserves exactly the property Fusion guarantees by not
  having the feature: **the axis is always reachable.** A distance-aware tiebreak
  would make the axis sometimes unreachable — unmatched in the surveyed systems,
  and a re-creation of the original complaint class (Fusion's answer to an
  unreachable axis is "create a construction line yourself"). The escape for
  wanting the near-axis foreign curve — Project-tool-first — is precisely
  Fusion's only native path; and SolidCraft's axis constraints auto-create the
  linked construction line, strictly stronger than Fusion's manual workaround.
  Framing note: the covered-axis case is probe2's constructed scenario, not the
  issue reporter's complaint — #23472 never mentions axes. The remaining Q8
  residuals are accepted as before: unintended projections near foreign geometry
  (bounded by hit priority: the active sketch's own curves win by tier and a 2 px
  bonus), Delete preserving projection remainders (Break Link for free geometry;
  ambiguous remainder still breaks off), and the already-projected re-pick message
  (§4c) without hidden-copy selection (full reuse is the #12897 follow-up).

**The issue's three general policy suggestions**, raised "so the next feature doesn't
end up the same way", answered for the PR:

1. *A tool-panel option remembers its value across sessions by default* —
   **answered for this case by deletion**: no option remains to persist. As a
   general rule it touches where persisted state lives (the preference settings
   table, which the maintainer had just ruled against extending in #2523's review);
   **deferred to the maintainers**, not decided by this PR.
2. *A tool-panel option only affects that tool while it's in use* — this flag is the
   case study for the rule (it changed the viewport, Browser, menus, Delete and
   other tools from a Project-panel checkbox); **answered here by removal**.
   Generalizing the rule into the skills is a policy change **for the maintainers**.
3. *Before adding an option, check whether the change is a default at all* —
   **answered here**: §2.7 and §4a classify every behaviour under exactly that list
   and find most of the bundle needed no option. The check itself is already the
   preferences skill's text; this PR is evidence for following it, not a change to
   it.

Smaller notes for reviewers: the lost-point colour change removes the
determined/free reading for projected points, which is information-free for them
(a linked point is always fixed by its source); locale string removal touches 12
files including `pending/russian-interface.json` (sorted lists, `cargo xtask lists
--fix`, and the §6 manual orphan grep); `docs/book` sketching guide needs its four
option paragraphs rewritten.

---

## Appendix A: experiment evidence

All under `target/sketch-crosspick/` (untracked), desktop binary `target/ci/solidcraft`
(built from `14cab608a8`), isolated settings/control/recovery dirs, free port with the
picker socket closed before the app binds (probe2's pattern).

**Base note:** the experiments ran on `14cab608a8` while the citations reference
`upstream/main` `01ce850acf`. The two were diffed: `tools.rs` changed only in hunks
outside the pick branches and pick helpers (struct fields at :101/:133, methods at
:187/:198, snap at :266, `run_shape` at :940); `viewport.rs`'s changes in the pick
region are the body-BVH optimization (cached `BodyTree` candidate queries for face
and edge body iteration, conservatively widened then exactly re-checked, with indices
in ascending order so tie-breaking matches the linear scan it replaced); the
point-colour region (viewport.rs:11569-11602) has no hunk. Nothing the evidence
relies on — hit kinds, hit order, pick consumption, the flag's readers — differs
between the two bases.

- `probe2.py` / `probe2.log` (lead, 2026-11-28) — four-case Symmetry experiment:
  (a) legacy, covered X axis → picks foreign `l1`, command refuses `unknown sketch
  curve 'l1' (x and y name the sketch's own axes)`; (b) legacy, clear Y axis → works,
  ±100 mm linked construction line on the axis; (c) enhanced, covered X axis → the
  axis wins, constraint applies; (d) enhanced, off-axis foreign line → auto-projected
  (link `j1`), constraint applies to the projection.
- `probe3.py` / `probe3.log` / `collision-state-{0,1,2}.json` (this design, 2026-11-28)
  — the collision: legacy third pick on A's `l1` (y = −8) silently constrains
  symmetry about B's own `l1` (y = 15): `q` (−12,−3) → (10,25), no link, no error.
  Enhanced, same clicks: A's line projected (`l2`, link `j1`), `q` → (10,−21). The
  screenshots `11-legacy-collision.png` / `12-enhanced-collision.png` (1280×720) were
  captured; the state dumps above are the measured values cited in §2.8.
- `probe4.py` / `probe4.log` / `selection-state-{0,1}.json` (this design) — the
  selection path is safe: idle click on a foreign curve selects "External sketch
  curve l1"; a constraint started from that selection runs nothing; the active
  sketch is unchanged.

---

## Appendix B: the mature-CAD survey (round 3)

How the systems §1 compares against handle each decided question. Everything in
quotation marks is a direct quote from the cited page; unquoted entries are
inference from the cited material. Sources are public documentation and forums
only, per the ground rules. Fetch-verification notes follow the table.

| Question | Fusion 360 | Onshape | SolidWorks | FreeCAD |
|---|---|---|---|---|
| Q1 — how foreign geometry enters a sketch; what options exist | Project/Include family is the only entry path: the docs describe bringing geometry "from outside a sketch into an active sketch". Two preferences ("Auto project edges on reference", "Auto project geometry on active sketch planes") gate only implicit, unasked-for automation. | The **Use** tool: "Project (or convert) an edge, edges, and silhouette edges of a part or sketch onto the active sketch plane"; "All used edges update when the underlying geometry changes." An explicit tool, not an option. | Direct cross-sketch relations are allowed — the dangling-external-reference outlier §1 names as the rejected precedent. | External geometry: a foreign edge enters only as a reference line, its own style, listed separately. |
| Q4 — API semantics | The third-party fusion-mcp `sketch_project` tool wraps the same Project semantics for programmatic callers; no mode where references silently mis-bind. | Public API mirrors UI semantics (inferred; not load-bearing for the decision). | Same (inferred; not load-bearing). | — (not load-bearing). |
| Q5 — undo shape | A foreign sketch's curve enters only via explicit Project/Intersect — a separate action before constraining. Model edges are auto-projected on reference, a long-standing complaint ("Why does Fusion 360 project so much geometry?"); the thread's answer names the inline alternative: "such as Solidworks works". | Use is one explicit action before constraining; no auto-project-on-constrain observed in the docs. | Model-edge references stored inline, no projection entities (per the Fusion thread's comparison). | External geometry is an explicit tool. |
| Q8 — constraining to axes | Not possible: "axes or planes are not able to be referenced to in constraints" (official article); "the sketch axis in fusion are just visual, not real geometry. You'll just have to create a construction line yourself." (solved thread). | No axis-constraint capability found in the docs (inferred from their absence; not load-bearing). | Supported: relations "between sketch entities and planes, axes, edges, or vertices". | Not load-bearing for this decision. |

Sources:

- Fusion, Project/Include (official docs):
  https://help.autodesk.com/view/fusion360/ENU/?guid=SKT-SKETCH-CREATE-PROJECT-INCLUDE
- Fusion, auto-project preferences (forum):
  https://forums.autodesk.com/t5/fusion-design-validate-document/auto-project-preferences/td-p/6836409
- Fusion, "Why does Fusion 360 project so much geometry?" (forum):
  https://forums.autodesk.com/t5/fusion-design-validate-document/why-does-fusion-360-project-so-much-geometry/td-p/12659382
- Autodesk, "Unable to create a sketch constraint to an axis or plane in Autodesk
  Fusion" (official support article):
  https://www.autodesk.com/support/technical/article/caas/sfdcarticles/sfdcarticles/Unable-to-create-a-sketch-constraint-to-an-axis-in-Fusion-360.html
- Fusion, axis-for-symmetry thread (forum, solved):
  https://forums.autodesk.com/t5/fusion-design-validate-document/using-coorddinate-axis-for-symmetry-constraint/m-p/11109606
- SolidWorks, Geometric Relations (official help, 2018):
  https://help.solidworks.com/2018/English/SolidWorks/sldworks/c_Geometric_Relations.htm
- Onshape, Use tool (official docs):
  https://cad.onshape.com/help/Content/Sketch/use.htm
- fusion-mcp, `sketch_project` (third-party MCP server):
  https://glama.ai/mcp/servers/hellstein-dev/fusion360-mcp/tools/sketch_project

Fetch-verification notes: the Onshape Use quote was independently re-fetched for
this revision and matches verbatim (including "All used edges update when the
underlying geometry changes"). Autodesk's sites (the axis article and both forum
threads) return HTTP 403 to direct fetching; their quotes come from the lead's
research and public search snippets, and the load-bearing axis claim is
corroborated by two independent sources (the official article and the solved
thread). The Fusion Project/Include docs page renders via JavaScript and returned
an empty shell on refetch; its quote is from the lead's fetch of the rendered
page. FreeCAD's external-geometry behaviour is cited from its documented feature
(§1) and was not re-surveyed per question; it is not load-bearing for Q4/Q5/Q8.

---

## Implementation notes (not part of the reviewed design)

**Plan B contingency (recorded per the lead's instruction; NOT implemented).** If the
maintainer declines the defaults change: keep the workflow behind the option but persist
it (session-only → persisted preference, default off, `Changes a default: no`), keep
display/menus/picking gated on it, and in the legacy branch filter foreign hits to the
active sketch (honest refusal — §4c's conditional change) plus keep the
already-projected error surfacing. The bug fixes (collision filter, error surfacing)
land under ANY decision. Rework cost: commit 1's pick-pipeline restructuring and most
test infrastructure carry over; the flag deletion in commit 3 becomes persistence
wiring instead.

**Commit 1 learnings (2026-11-28):**
- Seven Project/Intersect dialog tests beyond §5 item 4 also assert the exact command
  JSON the dialog builds; the policy injection adds `strict_occurrence_references: true`
  and the displayed `path` (empty for root-level sources), so all seven needed
  expectation updates. They were not in the §5 inventory because they never read the
  flag — they assert the dialog output the policy change alters.
- The UI scenario's first click must stay clear of the navigator gizmo at the screen
  corner: a click on B's line end at the initial camera landed on it and silently
  turned the view. Re-aiming the camera (target [25,20,0], distance 200) keeps every
  click central. Camera moves also need `{"frames": n}` before clicking.
- `cargo xtask fmt`/`ci` cannot run in this worktree: it lives under the main
  checkout's `target/`, and cargo skips `target/` when resolving the vendored
  occt-capi package's workspace, so the fmt step's `cargo metadata` fails. Proven
  pre-existing (identical failure with the change stashed); the changed files pass
  `rustfmt --check` directly with the repo's edition and config.

**The ci worktree (reproducibility).** The full `cargo xtask ci`/`fmt` cannot run in the
dev worktree: it lives under the main checkout's `target/`, and cargo's upward
workspace search skips `target/`, so the vendored `occt-capi` package (workspace-
`exclude`d) resolves against the outer main repo and fails. A detached scratch
worktree at `.claude/worktrees/23512-ci` (gitignored) still fails for the same reason
— any path under the main repo does. The working accommodation, applied ONLY in that
scratch checkout and never committed: append an empty `[workspace]` table to its
`vendor/occt-capi/Cargo.toml` after each checkout (`git restore` it first — a
carried-over modification plus a fresh append makes a duplicate key). After that,
`cargo xtask fmt` and the full `cargo xtask ci` run normally there, with their own
target directory.

**Commit 3 learnings (2026-11-29):** a 13TH file carried the locale keys —
`assets/locales/pending/french-translation-followup.json`, merged from main after the
design's inventory (the design's fold-pending resurrection concern, live: leaving it
would have pushed the dead keys into `fr.json`). All 13 cleaned; `cargo xtask i18n`
green; the orphan grep is clean.

**Review round 3 outcomes (2026-11-29, three-direction review, all
approve-with-changes; revisions applied):**
- Live test confirmation: 8566 green, only the 3 known environmental failures. The
  dev-profile debug_assert failures were traced to a pre-existing vendored-egui
  TexturesDelta artifact (epaint textures.rs:337), not this change.
- Applied (test-only): the removed-preference guard restored in
  `project_link_tools_control_key_is_gone` (the dead `load_prefs` lines deleted); a
  new axis-over-foreign-curve priority pin (`the_axis_wins_a_click_it_shares_with_a_
  foreign_curve` — the §7-Q8 residue now has its in-repo regression test); a new
  already-projected re-pick refusal test (`repicking_an_already_projected_curve_
  says_why`, via `sketch.options {"show_projected": false}`); the collision test now
  pins the `sketch.projected_curve` status; a model-edge-over-foreign test
  (`a_model_edge_wins_a_click_it_shares_with_a_foreign_curve` — its first draft put
  the shared click ON the Y axis and the axis rightly won: the fixture lesson is
  that every click in these tests must be checked against both axes); a
  parallel-plane foreign-curve test; and one control-channel literal
  (`engine.execute` with omitted params) in the policy test, covering the
  control.rs routing hop.
- Held: foreign construction curves via pick (recorded in the §4d follow-up list
  above).
- Noted, deliberately unchanged: `delete_glyph`'s now-redundant explicit
  `preserve_projection_link: true` literal (kept for clarity); the `has_patterns`
  naming gap (it now also covers links — pre-existing name, out of scope).
- Commit-shape accounting: commit 1 is +241/−233 including the +22-line scenario;
  the production code nets −46 lines across the PR.
- Mechanics: the pick-path tests were amended into commit 1 and the guard into
  commit 3 via two fixups + `git rebase -i --autosquash` from the merge commit; the
  rebased tree was verified byte-identical to the gated pre-rebase state, so the
  gate results carry over. Force-pushed the draft (normal for a draft).

**The fold-pending prediction materialized (2026-11-29).** Upstream's Generated files
workflow folded the pending translation files into the catalogs while this PR was
open; the maintainer's merge (`3aeab23ccd`) resolved it exactly as §2.5 warned —
by carrying our key removals into the folded `fr.json` and `ru.json` (zero
`ui.project_link_tools` matches in both; the 13th file,
`pending/french-translation-followup.json`, is gone with the fold). No action was
needed from us; the orphan-grep discipline caught the file class before it could
resurrect.
