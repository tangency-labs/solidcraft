# Welding-symbol records (W30b, #7259)

`solidcraft_feature_weld::symbol_drawing` provides manual welding requirements, semantic text and
original local symbol geometry. It needs no weldment, bead, model or active document. This
foundation stays below the UI: no commands, sheet placement, leaders, view attachment or saved drawing schema.
It does not implement the model-side weldment work in #4003 or symbol families #7257/#7258.

## Contract

`Weld` has independent optional `arrow_side` and `other_side` records, all-round and field
marks, and an optional single-line tail. Each `WeldSide` has a kind, an optional typed size,
nominal length, optional intermittent centre-to-centre pitch and element count, and a contour.
Every weld type and groove shape has its elementary sign.

Fillet sizes distinguish leg, nominal throat and deep-penetration throat. A deep-penetration
size stores **both** `total_mm` and `nominal_mm`, with total greater than nominal. Butt
penetration is a different size kind. Values are never converted between size meanings.
The straight-face contour is `Contour::Flush`: ISO calls it flush, while AWS distinguishes
flat fillet faces from flush groove faces. Convex and concave faces are separate choices.
No finishing operation, grinding allowance or surface-roughness requirement is inferred.

`draw_tail_lines` draws the tail's items (`WeldSettings::tail_items`) below one another, centred on
the reference line: with a `/` after each but the last in ISO (ISO 2553:2019 4.8, Figure 6 a), with
none in AWS (A2.4:2012 Figures 28 and 30). A weld or design asks for it by `tail_lines` in its look.
On the model one symbol has arrows to several welds, or to each spot of one, by `weld.symbol.place {id, with}`: only
where their symbols are the same (ISO 2553:2019 4.6.2, A2.4:2012 6.6). One that is changed later has its own again.
On the model the arrow line is straight, or has one bend by `jogged` in the look. A bend on a groove points at the
plate cut alone (ISO 2553:2019 4.6.3, A2.4:2012 6.4.1), so any other groove keeps a straight line. The arrowhead is
closed and filled (ISO 2553:2019 4.6.1) and no choice: A2.4 shows the same one in its figures.

The tail is author-supplied text, including any WPS/process/quality references; it is not a
validated ISO 4063 or ISO 5817 catalogue. A tail-only note supports details elsewhere without
inventing an elementary weld requirement. Missing dimensions are not autofilled. Callers
must account for standard interpretations of omitted dimensions: for example, a butt symbol
without a penetration dimension normally specifies full penetration unless other information
governs it; a missing length normally means the joint length. This record does not resolve
external notes or WPS references.

A groove side with a butt penetration size may also hold `groove_depth_mm`, how deep the groove is
cut into the plates: the depth of groove, also called depth of bevel. It is accepted on V, bevel, U
and J grooves (broad root or not), not on square or flare ones, and never without the weld size,
which may be more or less. It is given with the symbol: one built from a weld's settings has none,
and a weld replaced with a symbol built again (Edit Weld) keeps it on the same groove.

Dimensions are finite mm in `1e-6..=100000`. Intermittent fillets require element length and
a centre pitch exceeding it by at least `1e-6 mm`. An optional count is 2 to 65535 and never
allocates repeated geometry. Each side has its own length, pitch and count, or none where it is
continuous beside an intermittent one. Staggered lengths are marked `staggered` on both sides: ISO
has its "Z" across the line between `n×length` and `(gap)` (ISO 2553:2019 5.3.2.3, Table 6 No. 2.6),
AWS offsets the two signs (A2.4:2012 8.4.4, 13.7.4, Figure 33 (C)). All-round intermittent notes and
intermittent butt welds are unsupported. These bounds
are implementation limits, not universal manufacturing rules. Tails contain nonblank text of
at most 512 UTF-8 bytes. Ordinary spaces are allowed, and controls, line separators,
nonbreaking spaces and bidi overrides/isolates are rejected.

Call `validate()` after serde deserialization or editing. Encoded-input boundaries must also
cap bytes and nesting before parsing; validation cannot undo parsing allocations. Unknown
fields and variants are refused, including within the paired deep-throat size. Every text
and geometry entry point validates again, including records constructed directly in Rust.

`text()` gives a semantic summary with sides, size meanings, both deep-throat values, full
stored numeric precision and units, explicitly named pitch, contours, marks and quoted tail
text. One-sided elements are intermittent; matching elements on both sides form a chain.
The summary is not a standards callout, parser format, localized UI label or compliance claim.

## Drawing and convention choices

`draw(convention, style, format_number, measure)` requires an explicit edition/system. Changing it never
modifies the semantic record. No drawing-wide default or silent standard conversion is added.
All that differs between the standards is a row of `STANDARDS` in
`crates/feature-weld/src/symbol_standard.rs`; a name that has no row there is an error.

JIS Z 3021:2016 is ISO 2553's system B with its own writing: a fillet's leg bare, a throat after `a`,
unequal legs the smaller first (5.5.1), a groove weld's depth in brackets (5.4.1; bare it would be the
groove's, 6.5), lengths `L(n)-P` and spots `(n)-P` centre to centre (5.3.2, 5.8), staggered signs shifted
with no "Z" (Table 5 No. 1.5 and 2.6), and a letter past the contour sign for the finishing (Table 3 No. 14
to 17: `WeldSettings::finishing`, put in by `Drawing::finish`). What it has no sign or rule for (a broad
root face, a stake weld's size, a hole welded shut, inches) is not made up: `WeldSettings::standard_told`
says so, in the panel and in the notes of `weld.create` and `weld.status`.

GB/T 324-2008 is laid out as ISO 2553's system A, its signs in the proportions of GB/T 12212-2012 (`Drawn`): the
reference lines and the arrow 0.7 as wide as the signs, the dashed line 0.3 of the lettering's height away. A fillet
has its leg bare and nothing else (a throat is written as its leg); no size has a letter, for GB's `H` is a groove's
depth and its `h` the height of the cap, not ISO's `h` and `s`. Lengths are `n×l(e)`, spots `n×(e)`. The root gap
stands outside the sign after the angle, as `b2`. A backing strip has `M` or `MR` from the weld's root, and a weld with
`three_sides` a bracket after the elbow: `WeldSettings::convention` puts both in the `Convention`, so ask it there and
not by the name alone. Studs, stake welds, an unlettered backing strip and unequal legs have no sign and are errors to
draw; a plug's depth of filling, a surfacing layer's thickness and a fillet's penetration are left off. All of it is told.

| Convention | Arrow side | Other side | Supported dimension labels |
|---|---|---|---|
| `Iso2553_2019A` | Continuous line | Dashed identification line, explicitly above or below | Fillet `z` or `a`; paired deep throat `s8 a5`; numeric butt penetration; length or intermittent `n×length (gap)` / `length (gap)` |
| `Iso2553_2019B` | Below the single line | Above the single line | Same ISO size and spacing meanings |
| `AwsA2_4_2020` | Below the single line | Above the single line | Fillet leg without prefix; groove weld size in parentheses, `(16)`, with the groove depth left of it, `10(16)`; length or uncounted intermittent `length-pitch` |

Unequal legs are `z₁6 z₂8` in ISO and `6 × 8` in AWS (ISO 2553:2019 5.5.1; A2.4:2012 8.2.2). A plug gives its
hole where the parts meet, `d20` or a slot's `c12`, in AWS `Ø 20` and `12`, with the depth of filling inside its
sign (5.6, 5.7; 9.2, 9.4, 10.2) and a single slot's length, end to end, to its right (5.3.1; 10.3). Spots, studs and round plugs in a row are `n (e)`, `e` centre to centre (5.6,
5.8, 5.11); AWS writes the pitch of studs and plugs beside the sign and their number, as a seam's or a slot's,
in brackets outside it (9.5, 9.6, 12.5, 14.3, 14.4). An edge weld gives its thickness, never its width (5.10; 13.2).

### GOST 2.312-72: a text on the shelf

`Gost2_312_72` has another layout (`Layout::Text`): no sign per weld kind, no dashed line and no tail, but one line of
text on the shelf of the leader, in the order of its Fig. 5: `ГОСТ 14806-80-Т3-РИНп-◺6-50Z100`. The
number of the joint's standard and the weld's code are typed (`joint_standard`, `weld_code`; the process code goes after the
code). `WeldSettings::written`, asked between `shown` and `draw` whatever the standard is, puts them in and is an error
that names what is missing: a GOST shelf left bare means another kind of weld (2.3), so nothing is drawn without them.
The model adds a fillet's leg (a throat is written as its leg), a spot's diameter, a resistance seam's width, the
lengths of an intermittent weld and the pitch, in mm in an inch design too. The document does not say what its pitch is
measured from; here it is centre to centre, which is told. A size worked out is rounded to a tenth of a mm in an inch design
too. All else about a weld is in its code and is not written; the sizes left out are named in the notes.

The text stands above the shelf for the arrow side and below it for the other side (2.4), once for a weld on both sides.
The knee has the circle (3 to 5 mm; on intermittent welds too) and the site sign; behind the text stand "reinforcement
taken off" (a flat face with `finishing` set, on grooves and spots only: a flat face alone is no order, ISO 2553:2019 Table
3, note b) and "smooth transition" (toes blended), on each side its own. The
leader ends in half an arrowhead (1.1). A weld marked as on three sides of a part has the sign of an open line, a bracket
behind the text (p. 8). Two fillets that differ from side to side, unequal legs, stud, surfacing and tack welds, plugs in
a row and a hole welded shut have no form there and are errors.

ISO A's two reference lines have equal extents. Identical double-sided welds omit the dashed
line and put the symbols opposite one another on the continuous line. Tail-only ISO A notes
also omit the dashed line. Asymmetric side meaning follows line identity even when the dashed
line moves below. Fillet vertical strokes stay left; text is never mirrored or turned sideways.

ISO spacing in parentheses is the **clear gap**, calculated as stored centre pitch minus
length. For three 50 mm elements at 100 mm centre pitch the label is `3×50 (50)`; without a
count it is `50 (50)`, applying along the joint length. The AWS label is `50-100`.
Counted AWS fillet callouts and AWS throat/deep-throat callouts explicitly
reject; they are not silently converted. An unsupported rendering still has semantic text.
Both ISO systems write a groove's penetration alone and leave a groove depth out of the
drawing; `text()` always names it.

`Drawing` contains `paper::Item` strokes/fills and semantic `Text` runs with measured widths,
lettering heights and left-aligned baselines. Coordinates are local paper mm, x right/y up.
The elbow is `(0,0)` and the tail junction is `(reference_length_mm,0)`. No arrow is drawn.
The all-round circle and filled field flag are at the elbow; the fork and tail are opposite.
A later leader must use these junctions, terminating at the all-round circle boundary to keep
its interior hollow. A fragment alone is not a complete welding symbol on a sheet.
Later sheet composition must declare the system and engineering units (mm).

A side of a groove weld may carry a `fillet` over it, by its leg or throat: its sign stands clear
of the groove's, past it (ISO 2553:2019 Table 2 No. 4, AWS A2.4:2012 6.5), its size to its left, and the side's
contour is then the fillet's. GOST's text has its leg behind the weld's code (GOST 2.312-72 2.2, Fig. 5).

`draw_operations(operations, …, away, …)` draws several reference lines up one arrow line, each as
`draw_tail_lines` draws it, the first operation nearest the arrowhead (ISO 2553:2019 4.7.3, AWS
A2.4:2012 6.7.1), a lettering height of clear paper between their ink. `Weld::operations` gives
them: where the standard says so (`Rules::back_run`, AWS's: A2.4:2012 7.7.2, 7.7.3) a groove
weld with a back or backing weld takes a line for each, every other note one line.

`format_number(value_mm)` supplies the drawing profile's decimal marker and precision for every
size, length, pitch and derived ISO gap. It returns the formatted text and rounded value in mm;
the caller must ensure those agree. Positive values that round to zero and non-finite rounded
values are rejected. The rounded AWS pitch must exceed the rounded element length, and the
rounded ISO total throat must exceed the rounded nominal throat. Text is bounded to 128 bytes
and limited to digits and decimal/grouping separators. The callback must round derived gaps to the drawing precision to avoid binary
floating-point artifacts. The diagnostic `text()` remains independent and retains precision.

Use the same font and cap height for `measure(text, height_mm)` and for the returned text.
The caller must detect unsupported glyphs and escape text in its output format. No lettering
font, glyph substitution or guessed character-width table is supplied. Widths must be finite,
positive and at most 1000 mm. Lettering height is `1..=20 mm`, line width `0.01..=height/4`.
These caps bound work and coordinates even with hostile metrics; view scale never alters them.
The identification line uses one paper-scene patterned stroke: 12 line widths per dash and
3 per gap, with the phase chosen for equal end dashes. These proportions remain provisional.
The paper-scene tests use `ObjectKind::TitleBlock`; real sheet placement needs an annotation
object kind so the symbol is assigned to the correct output layer.

Geometry is constructed independently from lines, circular arcs and a triangular region.
Fillet outlines are closed independently of gaps in ISO A's dashed identification line.
At the default 3.5 mm lettering height, the AWS SI reference profile uses a 5×5 mm fillet,
6 mm square-groove strokes spaced 3 mm apart, and a V 10 mm wide by 5 mm high. Its all-round
circle is 4.5 mm in diameter, field flag has a 6 mm staff and 5×3 mm triangle, tail arms have
5 mm horizontal/vertical components, and curved contours have 7.5 mm radius and chord.
All scale together with lettering height. ISO uses consistent original local ratios, including
a 60-degree V glyph; AWS's reference V glyph is 90 degrees. Neither stores a preparation angle.
Contours follow the fillet face or span the butt opening and keep ink clear at maximum width.
Text clearance and reference length grow from actual metrics instead of fixed character counts.
No source artwork, fonts, paths, text or file assets are copied or redistributed; no dependency
is added.

## Standards references and limits

The issue and linked drawings research/W30 plan establish this backend scope. The following
edition-specific rules were reviewed for the supported subset:

- ISO 2553:2019, 4.3 and 4.4/Table 1: systems and elementary shapes; 4.5/Table 3: contours,
  all-round and field marks; 4.7.1A and 4.7.2.1: reference lines and side placement; 4.8: tail;
  5.2, 5.4 and 5.5/Table 6: numeric butt sizes and paired deep/nominal fillet throats;
  5.3.2: clear spacing, optional counts and chain arrangements. Annex C's alternative
  intermittent methods are not selected automatically by choosing system B.
- AWS A2.4:2020, 4.1–4.5/Figures 4.1–4.2: basic and supplementary symbols; 6.1: sides;
  6.9–6.13: field/all-round marks, tail and contours; 6.16: drawing symbols; Clause 8: fillet
  dimensions. Annex C supplies the SI reference profile used here.
- Groove depth left of the groove weld size: Althouse, Turnquist, Bowditch, *Modern Welding*, 12th
  edition (2020), Figs. 3-21, 3-30 and 3-31, which letter the two S(E). The public Foreword of AWS
  A2.4:2012 says that edition letters them D(S), with the same meaning, and prefers "depth of
  groove" to "depth of bevel". The clauses themselves were not checked for this.

AWS Annex C is **informative reference guidance**, not a claim of mandatory fixed dimensions.
Default AWS geometry follows its reference proportions; explicit height changes preserve
those ratios. ISO tables establish shapes and orientation without dimensioning this module's
local height/spacing profile. ISO glyph sizes, identification-line offset/pattern and layout
clearance remain explicit original choices; no unverified normative ratios are asserted.
Font qualification, complete sheet composition and application-specific drafting acceptance
remain caller/reviewer responsibilities. This is not certification to every ISO/AWS clause.

Further work includes additional weld kinds, compound/multiple-reference symbols, finish methods, validated process
catalogues and alternative intermittent notations. Edition identifiers do not imply those
features are implemented. Unsupported cases return errors rather than partial drawings.

Tests use analytic coordinates, actual-width layout, semantic assertions, dimension/serde
boundaries, hostile text/style/metrics, line identity, equal reference extents, symmetric ISO A,
side swapping, paired throat dimensions, contour direction/ink clearance, field-flag area,
AWS reference proportions and paper-scene validation. They establish implemented behavior,
not standards certification.
