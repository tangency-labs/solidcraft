# eval.form: the box of a face that goes once round starts at its seam

`extent_raw` (`crates/solidcore/src/eval/form.rs`) measures a face's parameter box over its
boundary. A face that goes once round a periodic direction has a box one period wide. Where an
edge's end lies within its tolerance of the seam but a hair before it, the boundary measures a
hair more than a period, and the box was cut to the period that starts at the boundary's low end.
The reader turns the face's frame to the box's start, so the form's seam was put that hair beside
the seam edge, and the check failed the face on "Face Near missing Seam" (near misses start at
1e-9 mm).

![Two rows over an axis from 0 to one turn. Thick upright lines at 0 and at one turn are the
seam edge's two uses. A long thin bar is the lower rim, which starts a little left of 0 and ends
a little left of one turn. A pale band is the face's box. Top row, before: the band starts at a
dashed line left of 0, where the rim starts, and ends left of one turn. Bottom row, after: the
band starts at 0 and ends at one turn.](eval.form--5727-box-of-a-face-once-round-starts-at-its-seam.svg)

*Figure 1. Look at where the pale band starts: at the rim's start in the top row, on the seam
edge in the bottom row.*

- **Now:** a box wider than a period starts at the lower use of the loop's seam (an edge the loop
  runs along both ways, the uses a period apart), or, in a loop with no seam, at the lower of two
  edges along one parameter line each that lie a period apart to the module's turn rounding.
- **Measured:** the part of tangency-labs/solidcraft#5727 fails 8 tests of the check on main
  5b721a92e8 and 1 with the change (a cusp on the file's own curve, another cause).
- **Read:** no published treatment of this case was found. The rule follows from
  `docs/import-assembly.md` (step 4) and `docs/validity-and-tolerances.md` (§6).
- **Test:** `a_whole_turns_box_is_the_turn_from_its_seam_whichever_side_its_edges_end`.
- **Open:** the same cylinder still fails on its rim's own form where the rim starts a hair off a
  quarter line (tangency-labs/solidcraft#22886).
