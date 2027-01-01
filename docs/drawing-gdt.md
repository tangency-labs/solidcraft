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
- Zero to three ordered datum compartments, each one datum or a common datum. Form controls take no datums;
  orientation, runout, concentricity and symmetry require one to three. Position
  and profiles can be datum-free. Datum-free position is accepted and returns
  `DatumFreePositionNeedsPatternContext` for the later drawing checker, following
  the plan's instruction not to reject all datum-free position specifications.
- Datum identifiers are one or two uppercase ASCII letters excluding I, O and Q.
  This is a conservative supported alphabet, not a claim that ISO excludes all
  three letters. A frame cannot repeat an identifier.
- A common datum (`A-B`) is two to four datum features that act together in one
  compartment. The first is the reference itself, the others are its `common`
  list in the order they are written; each has its own material modifier. It is
  another request than A and then B, and lists, checks and STEP keep the two
  apart. A frame without a common datum is saved as before.

Every text/layout boundary revalidates the record, including deserialized input.
Unknown serde fields and enum variants are errors. Encoded-input callers must
still bound bytes and nesting before deserialization. Validation does not establish
that cited datums exist, are unique within the part, are size features when a
material modifier requires that, or constrain the intended degrees of freedom.
Those checks need a document/model context absent from this foundation slice.

## Which model frames share datums

`annotation.datum_system.list` reads the existing model frames across annotation planes.
Omit `component` to list all components or pass `0` for the root. Each entry in `systems`
gives the component, its ordered `datums` and the IDs of all `frames` that use them.

For example, two tolerances relative to A then B share one entry even when their values
differ. B then A is a different entry, as is A then B with a maximum material modifier on B.
A frame without datum references uses no system.

Each reference preserves its letters and material modifier. A unique match in the frame's
component gives `status: "resolved"` and the datum feature ID in `datum`. If a letter has
no match or several matches, the frame appears separately in `unresolved` with the affected
references marked `missing` or `ambiguous`. Other references keep their IDs.
This checks the saved links only. Use `annotation.datum.inspect` to check the geometry.
The list is derived on each call and saves no new records.

## PMI from the function of faces

You say what a face is for, and SolidCraft works out which annotations that function
calls for. It never guesses the function from the shape, and it never makes up a value.

1. Give each functional face its function with `annotation.role.set`: `support`,
   `centring`, `locating_pin`, `sliding_guide`, `press_fit`, `stop`, `seal`, `thread`,
   `bearing_seat`, `keyway`, `retaining_groove` or `free`. The two halves of a bore are
   one function. When you pick one half, the reply names the other in `compatible`,
   and `with_compatible` takes it along.
   `mates_with` names the face of the other part it works with. Where two parts touch, a
   point is on both, so give such a face as `{"body", "index"}`. New `faces` for a saved
   function move it there and keep its fit, load and budget.
2. `annotation.suggest` replies with a datum order and a list of suggestions. It changes
   nothing. Give functions you have not saved yet in `draft`.
3. `annotation.suggest.accept` makes the suggestions you name in `accept`, as one undo step.

In the app, open **PMI from Faces** from the Datum Feature or Feature Control Frame panel,
from a face's right-click menu or from the command search.

**Units.** The panel takes and shows lengths in the unit of the design. `value_mm`, `budget_mm` and
`point` of the commands are always mm. A length inside a sentence of a reply has its unit.

**The datum order.** Each datum has the number of movements it holds, out of six, and
what stays free after it. A plate that lies on a face and sits on two bores gives 3, 2 and 1.
Without the second bore's function the reply says that the plate still turns about the first.
Two bearing seats on one axis make one common datum, such as `A-B`. `alternatives` lists other
orders, `ambiguities` says where two faces are equally good, and `order` sets your own.

**The state of a suggestion.** `ready` needs nothing more. `needs_value` waits for a tolerance.
`present` is on the model already. `conflict` means the model says something else; that
annotation stays as it is. `not_available` says why, with another way.

**Open values.** A suggestion lists what is missing in `open`. A fit comes only from the
function's own `fit`. `source` says whether a value is `chosen`, `required`, or what a
`supplier` can hold.

**Accepting a part.** `issues` lists what stands in the way of each suggestion you name,
with `remedies`. A position that needs datum C is held back when you leave C out. You can
take C again (`restore`), name another datum of the model that holds as much (`bind`) or leave
the position out (`omit`). Its datums are never shortened for you. The same goes for datum
letters that another feature got in the meantime, and for a size that was added by hand.
With an issue that blocks, `accept` changes nothing and replies `applied: false`.

A design saves the functions, the choices made for them and which annotations came from
them. It saves no suggestions, so drawings and STEP files only hold what was accepted.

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
introduced. Tangent-plane/free-state modifiers, unequal profiles,
auxiliary plane indicators and ISO 5459:2024's advanced datum operators also await
separate validated grammar. Unknown variants fail rather than being approximated.
