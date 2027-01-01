# GD&T records and original symbols (W28a, #7257)

> **Provisional drafting geometry — standards compliance outstanding.** Missing
> construction details use educated original approximations. Characteristic shapes,
> circled modifiers, lettering, ASME diameter and ASME frame/label conventions must
> be checked and changed where necessary against the applicable current standards
> before this output is described as compliant or used as compliant manufacturing
> annotation. Passing tests establishes the supported behavior and geometry
> invariants, not normative conformity.

`solidcraft_geom::gdt` supplies single-row feature-control frames and boxed datum
identifiers as data, text transcriptions and local vector geometry. It depends
only on the existing geometry, serde and error types, with no UI, operating-system
API, font or new dependency. It can be used on wasm.

A caller explicitly selects `iso1101_2017_iso5459_2024` or `asme_y14_5_2018`.
These select the ISO 1101:2017 / ISO 5459:2024 pair or ASME Y14.5-2018 (R2024).
The family and edition travel with each record; conversion is never automatic.

## Supported grammar

- ISO's fourteen characteristics; ASME's twelve, rejecting concentricity and
  symmetry under the supported 2018 edition.
- One tolerance compartment: width, diameter or spherical diameter, a value in
  millimetres, optional maximum/least material modifier and optional projected
  height. No arbitrary symbol strings or mutually conflicting material modifiers.
- A text beside the tolerance value (`tolerance_text`, on a drawing's frames), such as
  `TBD`: up to 24 characters the lettering has, right after the number. It is words,
  not grammar: nothing here reads it, and the rest of the frame is checked as before. It
  can't start with a digit, a point or a dash, which would read as part of the number.
- A surface or derived feature of size is explicitly recorded. Roundness,
  cylindricity, profiles and runout control surfaces in this subset. Position,
  concentricity/coaxiality and symmetry control derived size features here.
  On a drawing, a size dimension is a derived feature of size, and so is the axis
  of a whole round hole or boss that a position or concentricity frame is picked
  by (a rim or its wall: cylinder faces joined along edges, bounded only by
  circles square to their axis at two levels, as `like_features` finds them).
  The frame's leader then ends on that rim or outline, as a surface's would: the
  record, not the leader, says it is the axis. This is a provisional drafting
  convention, like the rest of this subset. A frame whose hole or boss is no
  longer whole keeps its box without a leader and needs attention; a rim that a
  later change splits into pieces is ambiguous until it is picked again.
- A feature of size given by its diameter is recorded as such. Runout on it controls
  the surface of revolution the diameter measures, with the rules it has on any
  surface; every other characteristic controls its derived feature. On a drawing it is
  a cylinder's or a circular edge's diameter dimension: the frame then only sits by
  the dimension. Runout has no derived feature to control here, which leaves one
  reading; whether each family places the frame there is not verified. A radius, a
  length, a sphere's or a cone's size and a flat pattern's cut-out take no runout, and
  neither does a model annotation's size dimension yet.
- Width is supported for surfaces; diameter for derived straightness, orientation,
  position and ISO concentricity/coaxiality; spherical diameter only for position.
  Flatness and symmetry use width. The supported ISO concentricity/coaxiality
  indication uses diameter. These are subset restrictions, not a complete account
  of every standard's toleranced-feature and zone combination.
- Maximum/least material on the tolerance requires a derived size feature and
  straightness, flatness, orientation or position. ISO means material requirement;
  ASME means material condition. On datum references, ASME means material boundary;
  ISO retains material-requirement semantics (whose evaluation is ISO 2692 work).
  An omitted modifier retains the selected family's default. No circled S is used.
- Positive tolerance/height values range from 1e-9 to 10000 mm. Zero tolerance is
  supported at maximum material only. These bounds limit resources and text size;
  they are not normative limits. Negative zero transcribes as zero.
- An in-frame projected height is supported for ASME position with a width or
  diameter zone. ISO's external projected-height dimension is not treated as an
  ASME in-frame height: this field is rejected under ISO. ISO projected zones
  await the dimension/attachment work.
- Zero to three ordered, single-datum references. Form controls take no datums;
  orientation, runout, concentricity and symmetry require one to three. Position
  and profiles can be datum-free. Datum-free position is accepted and returns
  `DatumFreePositionNeedsPatternContext` for the later drawing checker, following
  the plan's instruction not to reject all datum-free position specifications.
- Datum identifiers are one or two uppercase ASCII letters excluding I, O and Q.
  This is a conservative supported alphabet, not a claim that ISO excludes all
  three letters. Ordered references cannot repeat an
  identifier. Common/multiple-feature datums
  such as A-B require a future structured grammar and are rejected here.

Every text/layout boundary revalidates the record, including deserialized input.
Unknown serde fields and enum variants are errors. Encoded-input callers must
still bound bytes and nesting before deserialization. Validation does not establish
that cited datums exist, are unique within the part, are size features when a
material modifier requires that, or constrain the intended degrees of freedom.
Those checks need a document/model context absent from this foundation slice.

## Finding missing checks in a first report

Use `annotation.check.audit` when you have a checklist and a first report for
one **model annotation plane**. Prepare the complete list of expected checks
independently, including rules the checker has never implemented. The usual
`annotation.check` reply lists problems and omits successes. It cannot supply
either the checklist or positive evidence that a check ran.

For example, the shop expects a comparison of two bore sizes, an exception
on the second size only and a check of the position frame's datum. Replace the
example plane, dimension, frame and datum IDs with ones from `annotation.list`.
The shop rule names and evidence below illustrate the input format.

```json
{
  "catalog": {
    "scope": {"document":"Plate rev A","plane":7,"catalog_version":"shop-1","edition":"iso1101_2017_iso5459_2024"},
    "obligations": [
      {"key":{"rule":"size_pair","target":{"dimension":"k1"}}, "dependencies":[{"dimension":"k2"}],
       "source":"internal_advice","basis":"Compare the two size limits","applicability":"applicable"},
      {"key":{"rule":"local_exception","target":{"dimension":"k2"}},
       "source":"internal_advice","basis":"Shop exception on bore two","applicability":"applicable"},
      {"key":{"rule":"datum_scope","target":{"frame":9}}, "dependencies":[{"datum":8}],
       "source":"internal_advice","basis":"Check the common datum","applicability":"applicable"}
    ]
  },
  "report": {
    "scope": {"document":"Plate rev A","plane":7,"catalog_version":"shop-1","edition":"iso1101_2017_iso5459_2024"},
    "checks": [
      {"key":{"rule":"datum_scope","target":{"frame":9}},"implementation":"v1","outcome":"passed","evidence":"A found"},
      {"key":{"rule":"size_pair","target":{"dimension":"k1"}},"implementation":"v1","outcome":"passed","evidence":"Both sizes 11.95 to 12.05"}
    ]
  }
}
```

With those targets present, the result has three applicable obligations,
two evaluated, zero violations and one `missing_check` for `local_exception`
on `k2`. This means the report supplied no check for that key. Look in
`unmapped` for reported checks outside the catalog. Row order is immaterial.
The key is the rule and its typed target within the plane.

- Both inputs must name the same document revision, plane, catalog version
  and edition. The caller maintains the revision identifiers and must pair
  them with the correct open design. The command checks the plane and its
  effective edition (`iso1101_2017_iso5459_2024` or `asme_y14_5_2018`).
  If changing units changes an automatic standard, the previous edition
  is refused. `explicit_standard` identifies a component override.
- `declared` includes every obligation. Only `"applicable"` enters `applicable`.
  Use `{"uncertain":"reason"}` for unresolved applicability and
  `{"not_applicable":"reason"}` for an exclusion. A check on an excluded
  target contradicts the catalog. Empty catalogs and duplicate keys are refused.
- Only `passed` and `finding` count as evaluated. A finding adds a violation.
  A checker can also report `missing_geometry` or `uncertain` with evidence.
  Missing or lost targets and dependencies appear in `unavailable` and block
  evaluation even if a check says it passed. Limit each input to 4096 rows
  and each obligation to 32 dependencies.
- The catalog author supplies the basis and labels its source as
  `normative_requirement`, `exchange_recommendation` or `internal_advice`.
  An optional `review` names the `implementation`, `positive_test` and
  `negative_test`. The output marks `review_matches` false for absent or
  mismatched review evidence. An optional `waiver` records `accepted_by`
  and `reason` on that obligation without affecting counts.

The command neither verifies the supplied evidence nor certifies the catalog
as a complete standard. Keep both inputs separately from the design. Reuse
them only for the same revision. The audit makes no edits.

## Which tolerances fit a model pick

The grammar above doesn't know what a frame is on. For model annotations, five rules
do: they read the picked face, edge or dimension and the datum features off the exact
model (`crates/engine/src/cmd/annotation_rules.rs`). `annotation.choices` with `plane`
and `controls` gives a type that doesn't fit its `rule` and `why_not`, and
`annotation.check` lists a frame that doesn't by the same name and reason. Nothing is
refused: `annotation.frame.add` still takes every frame the grammar allows.

| Rule | A frame breaks it when |
|---|---|
| `shape_mismatch` | a form tolerance is on a shape it isn't the form of: roundness or cylindricity on a flat face, flatness on a hole's wall or a diameter, flatness or cylindricity on a straight edge, which belongs to two faces |
| `self_datum` | it names its own feature as a datum. Two dimensions are of one feature when they measure the same wall, the same round edge or the same two flat faces, on one plane or on two; two holes of one size on one axis are two features |
| `angle_mismatch` | it is parallelism and its deciding datum isn't at 0° to its feature, or perpendicularity and that one isn't at 90° (within 0.01°). The first datum the frame names that gives a direction decides, so `[A, B]` and `[B, A]` can differ; a sphere gives none. Without `datums`, `annotation.choices` looks for any datum at the angle. Angularity is never listed |
| `no_datum_axis` | it is a runout and none of its datums gives an axis: a cylinder, a cone, a torus, a round edge or a diameter whose axis the model has |
| `zone_shape` | it has a diameter zone on the distance between two flat faces, which has a middle plane and no axis |

A rule lists a mismatch only when the model proves it. Otherwise the answer is
`unchecked`, with the reason: a free-form face may be a cylinder's exact spline form, a
cone has no one direction, a ball's outline has a diameter and no one axis, a datum may
not be found. Each rule also names the standards it is used for, today ISO and ASME. In a
standard it doesn't name, it answers `unchecked` too, so another family can be added rule
by rule. The five follow from the shapes alone and quote no clause of a standard.

`annotation.check` also names a plane on a face as `turned_part` when a version before the plane's sketch kept where
its part stood (`plane_placement`) saved it on a part standing turned. Its dimensions can measure wrong
lengths. They are not changed: make the plane and its dimensions again.

Not covered yet: a datum on a hole's wall and a frame on the same hole's diameter
dimension are told apart by what was picked, so `self_datum` doesn't list that pair.

## Comparing checker runs on one design

Run `annotation.check` with `{"coverage": true}` and keep the returned `coverage`
object. Repeat on the same saved design with the next checker. Pass those two
objects as `before` and `after` to `annotation.check.compare`. It reads neither
the current model nor external files. Omitting `coverage` leaves the usual reply
unchanged. Neither report certifies a design or contains supplier inspection results.

Format 1 records a SHA-256 design fingerprint, the component scope,
the standard and edition per component, the checker version and a revision per
rule. For an unchanged saved design, `design_sha256` is the SHA-256 of the
file bytes read at open or written at the last save. Opening the same file in
a newer version can upgrade the document in memory without changing this hash.
Re-saving it can change the bytes, so use the same file for both runs.

With unsaved changes, pending moves or no file digest, `unsaved:` precedes
the SHA-256 of the checked design JSON and any uncaptured placements. Two
such reports can be compared only within one checker version. To compare
versions, capture or revert pending moves, save once and check that file in
both versions. A mix of saved and unsaved fingerprints, a different fingerprint,
scope, standard, edition or an unsupported format gives reasons in
`incompatible` and no comparisons.

Each row names the record, its parent plane or sketch where present, its target,
the component's full occurrence path and the rule. A face or edge is identified
by a digest of its saved reference. A component check applies to each of its
active placements, including repeated instances in subassemblies. The root path
is empty unless the assembly annotation picks a child occurrence. A report over
100,000 rows is refused. Use the same `component` filter
in both runs for a smaller report.

For example, the same bore can be checked at paths `[1,4]` and `[2,4]`. If
`shape_mismatch` changes from `"evaluated"` to
`{"unchecked":"insufficient geometry information"}` only at `[2,4]`, both runs
can have zero findings. The comparison returns one entry in `lost_coverage`
with that path and reason.

- `lost_coverage` includes checks previously evaluated (with or without a finding)
  that are now unchecked, not applicable or absent.
- `newly_evaluated` requires an earlier explicit unchecked or not applicable row.
- `changed_findings` compares two evaluated outcomes, including a finding that
  appeared, changed or went away.
- `unknown` includes rows with no earlier evidence. A missing row is null.
  Rules missing from both reports cannot be detected by comparing runs.

Rule revisions may differ. Row order is immaterial.
Duplicate keys are refused.

## Flatness checks on the model

For flatness on a face, `annotation.frame.add` and `annotation.frame.edit` take
`filters` on the requirement. Each entry names its owner, the controlled feature
or the tolerance. The native subset accepts one Gaussian declaration per owner.
For example, the following condition has a cut-off of 0.8 mm.

```json
{"filters":[{"owner":"tolerance","kind":"gaussian","parameters":[{"um":800}]}]}
```

The first parameter is a positive length in mm or µm (`mm` or `um`). Further
parameters keep their order and may also be positive integer counts (`count`).
There are at most eight parameters. A count never equals a length. An empty
list removes the conditions. A frame without a filter has no implied cut-off.
When changing the controlled face, explicitly replace or clear any feature
filter. A tolerance filter belongs to the frame and follows it.

Supply points already filtered and aligned, and declare the filters used in
`applied_filters` on `annotation.zone.check`. The point checker does no
filtering. It compares each owner's parameters in order after converting
lengths to mm. The two owners can be supplied in either order.
A missing or different declaration makes the verdict undecided with reason
`filter_mismatch`. The command remains read-only.

`annotation.zone.save_check` takes the same inputs for a flatness frame at
its own placement. It saves a decided result with its face, standard, cut-off,
tolerance, point count, uncertainty and width. A frame holds up to 100 checks.
`annotation.frame.inspect` and `annotation.list` return them in `record.checks`.
In the same order, `inspection.checks` says `matches_requirement` or
`historical`. This compares the requirement only. It does not certify the
part or remeasure it after a geometry change. A camera or leader move leaves
the requirement unchanged. Undo restores the previous definition.

STEP export reports a filtered frame in `not_written` so that an unfiltered
tolerance cannot stand in for it. Filter exchange and surface texture are
separate from these native checks.

## Geometry and text

`Frame::compartments` returns reading-order cells. `Frame::text` joins them with
` | `, for example `⌖ | ⌀0.1Ⓜ | A | B | C`. This is a transcription, not a
parseable interchange format. Values retain their shortest round-trip decimal
form in millimetres, without precision rounding or locale substitution.
`DatumIdentifier::text` returns `[A]` for A.

`layout(style, format_number)` returns paper `Item` strokes/fills, size and compartment bounds, in
millimetres from the frame's local lower-left corner. It formats the tolerance value and optional
projected height with the caller-provided `format_number: impl Fn(f64) -> Result<(String, f64)>`,
applying the drawing's precision, decimal marker (`.` or `,`) and digit grouping (U+202F). Positive values
rounding to zero are rejected, while explicitly zero tolerance at maximum material is retained.
Formatted numeric text is capped at 128 UTF-8 bytes as a resource limit.
It does not create a paper scene group or choose a layer. Existing writers can consume these primitives once
the sheet annotation layer groups and places them. No view scale enters the API.
`Frame::formatted_compartments(format_number)` provides the formatted cells before layout.
A datum layout is its boxed label only; its connecting line and triangle belong
to the deferred leader/attachment layer.

All geometry is original code: lines, analytic circular arcs and filled runout
arrowheads, plus a small original single-stroke alphabet for values, decimal point,
comma, narrow space (U+202F), datum letters and the text beside a tolerance (which also
has a space and `- / ( ) *`). Characteristic and modifier Unicode characters are transcriptions only;
no font glyph is used to draw a symbol. No standard's figures, fonts, text or
commercial CAD assets/code were copied.

Lettering height h is 1.8–20 mm, stroke width h/10, frame height 2h, first cell
square, following cells content-sized with horizontal ink clearance of at least
max(2h/10,0.7 mm). Padding additionally allows for the frame's half stroke width
and the lettering's worst permitted miter extension, so the clearance applies to
visible ink rather than centre lines.
A single-letter datum label is square. Bounds describe stroke centre lines;
painted ink extends h/20 outside the outer frame. The frame/nominal-height/line-width
ratios, square first compartment and horizontal clearance were checked in part
against ISO 7083:2021. This does not verify the painted height or construction of
the original alphabet. The custom 1.8 mm height is a supported layout policy,
outside the recommended sizes used for this frame layout.

The ISO diameter prefix was also checked in part against ISO 7083:2021. With
d=h/10, the circle's centre-line diameter is 6d and the diagonal spans 3d
horizontally and 9d vertically. Analytic filled circles of radius d/2 give its
round ends without changing paper's butt-cap stroke contract. Its painted width
is 7d and height is 10d. These are mathematical proportions used in original code;
no standard artwork is extracted or shipped. The ASME diameter construction stays
separate and provisional pending review, rather than inheriting ISO proportions.
At h=3.5 mm, the example `⌀0.1Ⓜ` compartment is 17.5 mm wide under ISO and 18.2 mm
in the provisional ASME layout; the five-cell ISO example is 40.25 × 7 mm.

## Provisional proportions and replacement points

Unverified details are intentional temporary approximations, not completed
standards work. They retain recognizable characteristic forms, consistent stroke
weight and bounded geometry. They are original code; no standard artwork, fonts
or CAD assets were copied.

| Detail requiring review/correction | Adjustment point | Verification still needed |
| --- | --- | --- |
| All fourteen characteristic constructions (twelve under ASME) | `crates/geom/src/gdt/geometry/provisional.rs`, `Pen::characteristic`, one named match arm per characteristic | Current ISO 7083 characteristic grids; ASME Y14.5 construction requirements |
| Circled M/L/P dimensions and placement | Same module, `MODIFIER_*` constants | Family-specific circle, internal-letter and spacing proportions |
| ASME diameter prefix | Same module, `ASME_DIAMETER_*` constants | ASME Y14.5/Y14.2 construction requirements |
| Original alphabet, decimal mark, comma, narrow space, widths and inter-character advance | Same module, `Pen::letter`, `LETTER_WIDTH_H`, `DECIMAL_WIDTH_H`, `NARROW_SPACE_WIDTH_H`, `CHARACTER_GAP_H` | ISO 3098 lettering construction/spacing and ASME Y14.2 requirements |
| ASME frame/boxed-label proportions; current ISO boxed-label conventions | `crates/geom/src/gdt/geometry.rs`, `frame`, `datum`, `inset`, `Pen::stroke` | ASME Y14.5/Y14.2 and ISO 5459:2024 label dimensions |

All construction coordinates and metrics in the provisional module are normalized
to h. Change coordinates and their width/advance metrics together. Characteristic
and lettering guesses currently share a construction between the families; branch
on `self.standard` there when verified ISO and ASME rules differ. No persisted
record, semantic validation, paper schema or UI change is needed to replace these
proportions. Keep unsupported semantic combinations rejected rather than guessing
new grammar.

`geometry.rs` keeps the independently checked ISO diameter grid separate; do not
replace it with the ASME approximation. Its frame ratios and clearance have the
ISO 7083 checks described above, while reuse for ASME remains provisional.
The current ISO 5459 datum indicator's connecting line and triangle remain deferred;
the boxed label alone is not a complete datum feature indicator.

The original alphabet has not been verified against ISO 3098. In particular,
the current alphabet uses h as its centre-line height and a 0.2h
centre-line gap. ISO 3098-1 distinguishes painted height/spacing from centre-line
height/spacing (h1=h-d, a1=a+d). Alphabet geometry and advances therefore need
correction or verification together; the current preview must not be presented as
verified Type B lettering. The 1.8 mm height is included among ISO 3098-1's Type B
sizes, despite being outside the recommended heights used for this frame layout.

ISO 2692:2021 supports material requirements on derived linear features of
size, including coaxiality/symmetry cases beyond this implementation's conservative
subset. Existing restrictions deliberately remain narrower; actual datum/feature
eligibility, material evaluation and degrees of freedom need model context.

After replacing provisional details, rerun geometry/clearance/scaling and hostile
input tests, inspect output from actual Rust primitives, and run the required full
CI. A green test suite by itself cannot certify the new proportions. Drafting
review remains outstanding before claiming graphical standards conformity or
manufacturing completeness.

## Boundaries

Issue #7257 defines this below-UI foundation. ISO 1101:2017, ISO 5459:2024,
ISO 7083:2021 and ASME Y14.5-2018 (R2024) remain distinct; the provisional
details above are not a complete verification against any of them.

No sheet placement, leader, view/dimension attachment, datum target, composite or
stacked frame, model evaluation, document persistence or UI/engine command is
introduced. Tangent-plane/free-state modifiers, unequal profiles, common datums,
auxiliary plane indicators and ISO 5459:2024's advanced datum operators also await
separate validated grammar. Unknown variants fail rather than being approximated.

## What is asked of a hole or a face

`annotation.query` answers "what must this hole meet?" with each dimension, tolerance and
datum feature once. Ask by a point on the model or a saved face or edge name (`on`), by the
step that made it (`feature`), or by component, annotation plane, kind or state. Several
conditions narrow the result. It reads the design and changes nothing. A name that doesn't say
which step made a face, as on a body that 400 steps made one after another, counts for the step that made the
body, and so does the end of a dimension on the outline of a whole body, which names no face or
edge. On a body's section a dimension is on the faces cut there, as a hole's diameter on its wall.

Asking for a hole's wall or its rim asks for the whole hole: its size on the rim, the
tolerances on that size and on the wall, and every datum those name. A datum that comes in
only because a tolerance names it says so in `through`. A flat face gives what is on that face
and the distances from it to another flat face, such as a wall's thickness or a step's depth, not
the holes that open in it. A distance to a hole's centre is on the hole, also when the plane shows
the whole face the hole opens in. Of a part placed more than once, ask for one placement with
`path`: what is saved in the part is on each of them, and what an assembly's plane has on one is on
that one only, also when the part was copied later or the face or edge is gone.

Each entry has an `id` that lasts:

| `id` | Is |
|---|---|
| `frame/7` | tolerance 7 |
| `datum/5` | datum feature 5 |
| `dimension/4/k1` | dimension `k1` on annotation plane 4 |

It is made of the ids the design already saves. It stays the same when steps move, a body or
datum letter gets another name, or the design is saved and opened, and a deleted one isn't given
again. It holds inside one design.

An entry whose face or edge is gone stays in the answer, with its `status` and the findings
of `annotation.check`. `suppressed` means that a suppressed or rolled back step made it, so it
comes back with the step, and `lost` that the model no longer has it. A size on one edge then keeps
the number it was saved with. A dimension between two places gives no number while either is gone,
and `notes` says so: the design may since have saved one end where it is now and the other where it
was. Two places on one face that was projected whole are saved together, so that number stays.
Where a later step cut the face or edge in pieces, asking for any piece finds what was saved on
the whole.

The numbers are millimetres or degrees whatever the design's unit, and `text` is what the window
shows. A dimension's `upper` and `lower` are worked out from its tolerance, but not yet for a fit
code such as H7. A dimension with a quantity (`4×`) is one entry, and the design saves only the
one feature it measures. A flatness with filter conditions lists them in `filters`, as its frame does.
Dimensions of ordinary sketches are not in the answer yet: `annotation.list` has them. `standard` is a name and where it comes from, so another family of
standards fits the same reply.

## Which tolerance holds: the general tolerance of a component

A component can have one general tolerance, for what has none of its own (#36553). It is saved in
the design under `annotations.general` and set with `annotation.general.set`, or in the app with
**General Tolerance…** in the menu of the Annotations folder, of an annotation plane or of a
dimension on it, or by its name in the command search.

```json
{
  "command": "annotation.general.set",
  "params": {
    "component": 0,
    "sizes": {"unit": "mm", "angle_deg": 1, "ranges": [
      {"up_to": 6, "deviation": 0.1}, {"up_to": 30, "deviation": 0.2}, {"deviation": 0.3}
    ]},
    "applies_to": ["sizes", "distances", "angles"],
    "surface": {"tolerance_mm": 0.3, "datums": [{"letters": "A"}, {"letters": "B"}], "except": [[80, 20, 15]]},
    "text": "company standard 4711"
  }
}
```

A field that is left out stays as it is. `null` takes away `standard`, `sizes`, `surface` or `text`;
`applies_to` goes with the table. A face in `except` that is on the list already can be given by the names the
design has it with, as `{"body": "Box", "name": "…"}`, and so stays on it while the model doesn't have it.
`path` reads the table from a CSV file instead: `up_to_mm,deviation_mm` or `up_to_in,deviation_in` in the
first line, one range in each line after it, the last without an end, and `angle_deg,1` for angles. With
`dry_run` the reply says what would change and nothing does. `annotation.general.clear` takes it away and
`annotation.general.inspect` lists what each dimension and face takes. SolidCraft has no tables of any
standard and reads no values out of a text: `ISO 2768-mK` stays words.

What holds is worked out each time it is asked for and never saved, by these rules:

- A dimension's own tolerance always goes first.
- A theoretically exact or an auxiliary dimension never takes a general one.
- The range is found by the dimension's value now, in the table's unit. A value at the end of a
  range is in that range.
- `sizes` are the sizes of one feature, such as a hole's diameter or the width between two faces
  that look away from or at each other. `distances` are all other lengths, such as a step or the way from an edge to a
  hole's centre. When the model doesn't tell which one a length is, it takes neither, and the
  reply says that.
- The general surface profile holds for each face of the component that has no surface profile of its own and
  isn't in `except`. Any other tolerance on the face stands beside it. So does a surface profile that an
  assembly gives one placement of the part, since the general one is the part's: the reply has it in
  `on_one_placement`. When a datum it names is missing, the reply names the datum and the faces.
- With `standard` set to `iso2768_2026` or `iso22081_2021` a table can't be for distances, since those
  editions are only for sizes. The reply of a change to them names the dimensions that lose their
  tolerance. Whether they are for a radius or for any angle isn't checked, and the reply says so in
  `unchecked`.

`annotation.list` gives `effective` for a dimension of a component with a general tolerance, `annotation.query` with
`include_general`, and `annotation.check` lists each dimension that takes none. `effective` has the
tolerance, its limits, where it is from (`from`), why (`reason`) and other tolerances of the same feature that say
something else (`conflicts`).

A drawing shows the general tolerance of the component its sheet documents in the title block's cell for
general tolerances, in place of the tolerances of a built-in template's note. The table is in its own unit,
and the surface profile in millimetres, which it says on a drawing in another unit. What that note says beside
its tolerances ("Break sharp edges 0.2 mm.", or where an assembly's part tolerances are) stays on a line under
it, and so does all that a person wrote in the cell or its template. Where the two say different things, the
person decides: `under_general` of `drawing.inspect` is that part, which a double-click on the cell edits. A
drawing of a component without a general tolerance is as it was. A sheet dimension's `effective` says which
tolerance holds for it; a chain, a baseline or ordinate set and a dimension on a flat pattern don't have it
yet.

A STEP export doesn't write the general tolerance, and its reply says so ([STEP PMI](formats/step-pmi.md)).
