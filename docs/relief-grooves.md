# Relief grooves

A relief groove is a small groove turned into a shaft where it meets a shoulder. A grinding wheel or
a turning tool runs out into it, so the shaft's round face and the shoulder's face can both be
finished right up to the corner. The Relief Groove feature (`relief_groove.insert`) cuts one at a
picked shoulder edge, from a standard size. SolidCraft keeps the sizes in one finite table,
`crates/doc/src/relief_groove_sizes.rs`; the section's geometry is solidcore's,
`solidcore/crates/cad-geom/src/relief_groove.rs`. This page says where the numbers come from, how
they are read and how the groove is built. Internal units are millimetres.

## Sources and editions

- **ISO 18388:2016**, *Technical product documentation (TPD) — Relief grooves — Types and
  dimensioning*, confirmed at its 2021 review. It gives forms E, F, G and H, their sizes (table 1)
  and the least chamfer of the mating part (table 3). The table holds its numbers, typed from the
  printed standard. No CAD product's library is used.
- **DIN EN ISO 18388:2020** is the same standard in Germany. It replaced **DIN 509:2006**, which is
  withdrawn. Drawings still often name these grooves after DIN 509, so a groove's designation can
  start with either name (`designation`: `din_509`, the default, or `iso_18388`). The feature saves
  the standard with its edition, `iso_18388_2016`, whichever name the designation uses.
- **DIN 509:2022** gives the tolerances of these grooves. They are left out: the feature builds the
  nominal sizes.

## How a size is read

- Forms E and F share their sizes. Form F adds a recess in the shoulder's face, `t2` deep. Forms G
  and H, the shapes of turning inserts, have sizes of their own.
- The table has two columns: shafts under a normal stress concentration (`load: normal`), and
  shafts under higher fatigue loads (`load: fatigue`), which take larger radii.
- Each size is for the shafts **over** its first diameter and **up to and including** its second.
  An 18 mm shaft takes the 0.4 x 0.2 groove, and a shaft a hair over 18 mm the 0.8 x 0.3 one. A
  diameter between two rows is never interpolated.
- The largest size of each column has no upper diameter: the standard writes "over 80 mm" (normal
  loads) and "over 125 mm" (higher fatigue loads).
- Where two sizes are for one diameter, the size with a **series 1** radius is taken: the standard
  prefers it. The series 1 radii are 0.4, 0.8, 1.2, 1.6, 2.5 and 4 mm; the series 2 radii are
  0.2, 0.6 and 1 mm. Under normal loads, shafts over 1.6 mm and up to 3 mm have only a series 2
  size.
- A size is called by its radius and depth: `0.8x0.3`. The name can be written `0.8 x 0.3`,
  `0,8 x 0,3`, `0.8×0.3`, with the form's letter before it (`F 0.8 x 0.3`), or as a whole
  designation (`DIN 509 - F 0.8 x 0.3`).
- With no size named (`size: auto`), the feature takes the size of the shaft's diameter in the
  column asked for, and takes it again at every rebuild. A size named stays. Where the diameter is
  not one the named size is for, the groove is still cut, and its warning names the size for that
  diameter. A series 2 size named is cut with a warning that names the series 1 size.
- Any of `radius`, `depth`, `width` (E, F) and `face_depth` (F, G, H) may be given instead of the
  size's. With all of them given, no size is taken: that is how a groove is cut on a diameter the
  table has no size for. A groove whose numbers are not a size of the table has no designation.

## Table 1: sizes

Forms E and F (r, t1, f; g and t2 for F):

| Load | Series | Over (mm) | Up to (mm) | r | t1 | f | g | t2 |
|---|---|---|---|---|---|---|---|---|
| normal | 2 | 1.6 | 3 | 0.2 | 0.1 | 1 | 0.9 | 0.1 |
| normal | 1 | 3 | 18 | 0.4 | 0.2 | 2 | 1.1 | 0.1 |
| normal | 2 | 10 | 18 | 0.6 | 0.2 | 2 | 1.4 | 0.1 |
| normal | 2 | 18 | 80 | 0.6 | 0.3 | 2.5 | 2.1 | 0.2 |
| normal | 1 | 18 | 80 | 0.8 | 0.3 | 2.5 | 2.3 | 0.2 |
| normal | 2 | 80 | — | 1 | 0.4 | 4 | 3.2 | 0.3 |
| normal | 1 | 80 | — | 1.2 | 0.4 | 4 | 3.4 | 0.3 |
| fatigue | 2 | 18 | 50 | 1 | 0.2 | 2.5 | 1.8 | 0.1 |
| fatigue | 1 | 18 | 50 | 1.2 | 0.2 | 2.5 | 2 | 0.1 |
| fatigue | 1 | 50 | 80 | 1.6 | 0.3 | 4 | 3.1 | 0.2 |
| fatigue | 1 | 80 | 125 | 2.5 | 0.4 | 5 | 4.8 | 0.3 |
| fatigue | 1 | 125 | — | 4 | 0.5 | 7 | 6.4 | 0.3 |

Forms G and H (series 1):

| Form | Load | Over (mm) | Up to (mm) | r | t1 | t2 | f | g |
|---|---|---|---|---|---|---|---|---|
| G | normal | 3 | 18 | 0.4 | 0.2 | 0.2 | 0.9 | 1.1 |
| H | normal | 18 | 80 | 0.8 | 0.3 | 0.05 | 2 | 1.1 |
| H | fatigue | 18 | 50 | 1.2 | 0.3 | 0.05 | 2.4 | 1.5 |

## Table 3: the least chamfer of the mating hub

The hub that sits against the shoulder needs a chamfer (or a counterbore) of at least `a`, as the
groove's round may stand above the shaft there:

| r x t1 | E | F | G | H |
|---|---|---|---|---|
| 0.2 x 0.1 | 0.2 | 0 | | |
| 0.4 x 0.2 | 0.3 | 0 | 0 | |
| 0.6 x 0.2 | 0.5 | 0.15 | | |
| 0.6 x 0.3 | 0.4 | 0 | | |
| 0.8 x 0.3 | 0.6 | 0.05 | | 0.35 |
| 1 x 0.2 | 0.9 | 0.45 | | |
| 1 x 0.4 | 0.7 | 0 | | |
| 1.2 x 0.2 | 1.1 | 0.6 | | |
| 1.2 x 0.3 | | | | 0.65 |
| 1.2 x 0.4 | 0.9 | 0.1 | | |
| 1.6 x 0.3 | 1.4 | 0.6 | | |
| 2.5 x 0.4 | 2.2 | 1 | | |
| 4 x 0.5 | 3.6 | 2.1 | | |

## The section

A point of the section is `[x, y]`: `x` its distance from the shaft's axis, `y` its distance along
the axis from the shoulder's face, positive along the shaft's round face. The shaft's diameter is
`d = 2R`.

| Form | Runout, to the axis | Flank, to the shoulder's face | Given | What it comes to |
|---|---|---|---|---|
| E | 15° | none: the round meets the shoulder's face square | r, t1, f | the round meets the face r − t1 above d |
| F | 15° | 8°, its deepest point t2 into the shoulder | r, t1, f, t2 | g |
| G | 17.5° | 17.5° (an included angle of 55°) | r, t1, t2 | f, g |
| H | 15° | 15° (an included angle of 60°) | r, t1, t2 | f, g |

- Forms E and F: the runout leaves the round face `f` from the shoulder's face and runs down to a
  flat floor `t1` under it. The round of radius `r` is tangent to the floor, and to the shoulder's
  face (E) or to the flank (F).
- Forms G and H have no floor: the runout and the flank are joined by the round, whose lowest point
  is `t1` under the round face and whose deepest point is `t2` into the shoulder.

The feature cuts the groove with a sharp corner first: the section's runout, floor and flank, closed
through the air over the round face, turned once about the axis. Then the kernel's fillet rounds
that corner with the radius `r`. The round is then tangent to both faces exactly where the standard
draws it. Where the round rises above the shaft on the shoulder's face (form E always, some F sizes,
form H), it is material the shaft did not have there; the fillet of the concave corner adds it, as
the standard's drawing has it. That rise is in the reply (`rise`), with table 3's chamfer
(`mating_chamfer`), and a warning says the hub needs it.

The edge is found again by its lasting name, as a fillet's edges are, so the groove follows the shaft
when a parameter changes its diameter or a feature before it changes.

The feature refuses, saying what to change: an edge that is not the whole circle where the outside
of a shaft meets the flat face of its shoulder, square to its axis (a bore, a cone, a round, a face
that leans, the shaft's end); a diameter the table has no size for, with a number it lacks not given;
a shoulder lower than the groove reaches on its face; a groove wider than the shaft's round face; a
groove whose floor would open the bore of a hollow shaft; a number that is not a length.

## The numbers check each other

The table's columns are not independent, and the section's shape ties them together. The tests check
every row:

- Form F: the face height `g` the shape comes to from `r`, `t2`, the 8° flank and the round tangent to
  both is the table's to 0.05 mm (the table gives `g` for information, rounded).
- Form E: with `r` at its upper tolerance (+0.1 mm), the round meets the shoulder's face exactly table
  3's chamfer above the shaft: `a = r − t1 + 0.1`.
- Forms F, G and H: the rise with `r` +0.1 mm is table 3's chamfer, rounded up to the next 0.05 mm.
- Forms G and H: the width `f` and the face height `g` the insert's shape comes to are the table's to
  0.05 mm.

## Left out

- The tolerances of DIN 509:2022 and the machining allowances of the standard's table 2: the feature
  builds the nominal groove.
- Relief grooves in bores, and the thread run-outs of DIN 76.
- The designation as a note on a drawing, which reads the feature's numbers; it comes with the
  drawings work.
- The groove's notch effect, for a shaft's strength check.

## Notes

- The largest sizes have no upper diameter: the table takes "over 80 mm" and "over 125 mm" as the
  standard writes them.
- Forms G and H are built from `r`, `t1` and `t2` and the insert's angles; their `f` and `g` are what
  that shape comes to, which agrees with the table's to 0.05 mm.
