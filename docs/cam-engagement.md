# Engagement analysis for milling

How much of the cutter is in material while it cuts, measured from a toolpath that was made by
the ordinary offset operations. This is what `cam.engagement` reports; it is an analysis and it
never changes a toolpath. The honest label for a toolpath that has been through it is
**engagement-checked**, not adaptive: nothing here holds the engagement constant.

## What is measured

At a point of a cutting move the tool is a disc of the tool's radius `R`. Its **engaged arc** is
the part of the rim that is still in material:

- inside the operation's area — the region its profiles enclose, with holes as islands; and
- not swept by the tool's own earlier cutting at the same depth, where a point is swept when it
  lies within `R` of an earlier cutting move.

The arc is measured, not sampled. Along the rim the answer can only change where the rim meets
the area's boundary or the edge of the swept area, so those crossings are worked out exactly —
line/circle and circle/circle intersections, including where a swept edge touches the rim
tangentially — the rim is cut there, and every stretch between two crossings is tested at its
middle and at its quarter points. If those three do not agree the stretch is split and each half
is settled the same way, down to a width of 1e-7 rad. The split stops when the samples agree, not
when the predicate is proved uniform: a cusp finer than the probes can be missed, and that reads
low, never high. A stretch is never charged whole on the strength of a single sample. That
matters at a reflex corner, where a swept arc's outer edge ends inside the rim's angular range:
the rim touches it, and the crossing has to be a crossing, or half the stretch would be charged
as engaged when its own predicate says only part of it is.
Lines and arcs stay exact; a spline boundary is followed within 0.01 mm.

The largest arc **along** a move is found by sampling the move every `step` millimetres. On a
straight pass beside a straight wall the arc does not vary along the move; at a corner the
largest found is within one step of the true one.

Two figures are derived from the arc:

| Figure | Formula | Reads as |
| --- | --- | --- |
| Radial depth | `R(1 − cos arc)`, a full diameter for an arc over half a turn | the depth of cut a straight wall would need to engage this much. Two parallel passes a stepover `s` apart read back `s`, so the number is the stepover wherever a stepover is what sets the load. |
| Chip thickness | `feed / (rpm · flutes) · sin(arc/2)` | the thickest chip a tooth takes there, when the operation has a spindle speed |

Moves are reported as `cut` (one depth), `plunge` (straight down, no travel in XY) or `ramp`
(descending while it travels, measured at the depth it reaches). A plunge in virgin material
reads a full turn: that is the entry the offset operations make, and the reason entry is worth
looking at.

## The material model, and what it does not cover

Material is the area the operation's own profiles enclose. That is right for a **pocket**, for a
**contour inside its profiles** and for **facing**, which cuts the rectangle round them, so
`cam.engagement` measures those three.

It refuses, with a message, a **contour outside its profiles** and a **drill**: both cut
material on the other side of the profiles, or bore a hole the whole diameter wide, and neither
is modelled here. It also does not know about stock outside the profiles, about
`stock_to_leave` (it treats the wall as the boundary), about undercuts, or about anything that
is not 2.5D.

## Identities the tests pin

- A straight pass `h` inside a straight wall: `π/2 + asin(h/R)`.
- Two parallel passes a stepover `s` apart: `acos(1 − s/R)` — a radius apart is 90°, a diameter
  apart is 180° — and the radial depth reads back `s`.
- A pass over ground an earlier pass cleared: 0.
- A plunge into virgin material: 2π.
- A 40 × 30 pocket: the passes through its middle run a full slot, so the report is over the
  2 rad limit that test passes — the command's default limit is π/2 — and says how many moves
  are.

## Where this is going

The order of work, and the gate before any name changes — the phases in full, with the module
plan, the algorithm, the guards and the order of work, are in
[the adaptive clearing plan](cam-adaptive-plan.md):

1. **Now — engagement analysis** (this). Offset toolpaths, measured afterwards.
2. Engagement-limited offset spacing: spacing from the `acos(1 − ae/R)` relation for walls, loop
   or turn treatment where a corner would over-engage, climb-only ordering.
3. Adaptive clearing proper: stepping to a measured engagement against the swept state, with
   entry in pre-cleared ground and links kept in cleared ground. It may be called adaptive
   clearing only once these hold on a test corpus: the largest sampled arc is within the limit
   plus a tolerance, no sampled point of the path gouges (every centre stays in the area offset
   inward by the radius and the allowance), the area left is reported as rest material, the path
   is continuous with every link either in air or in cleared ground, the output is the same for
   the same input, and the feed never exceeds the machine's.
4. Rest machining against the reported leftover, and smoothing.

Nothing in step 1 counts towards steps 2 and 3 except the measurement itself, which is what they
will be judged by.
