# Surface tools: shared jobs and names

Status: draft for discussion. Checked against main at `2ad2afeedf` on 2026-12-22.

The rules for changing a surface tool are in `.agents/skills/solidcraft-surfaces/SKILL.md`. This page holds what they refer to: the work the tools share, the names their parameters use, and what isn't settled yet.

## Why

The [Surfacing milestone](https://github.com/tangency-labs/solidcraft/milestone/16) and #772 say which surface tools to build, and in what order. This page is about how those tools fit together, so that each new one behaves like the rest.

There are about thirty `surface.*` commands, from many contributors. Several of the rules write down what reviews already ask for: a surface that builds today keeps building, saved designs are tested, and edits keep what the window doesn't show.

The rest is about new tools fitting the ones we have. Two examples of what goes wrong between tools:

- Surface Match keeps the face it rebuilds and drops the sheet's other faces without a warning (#36287). It used to lose holes and notches the same way (#34058, fixed in #34649), and a cut at a kept corner still goes (#36211 is open).
- `tolerance` is a sewing gap in Stitch, a fitting error in Morph and a movement limit in Fair. Each is reasonable alone, but a script can't carry a value from one to the next.

This isn't a rewrite, and it doesn't hold up open PRs. Existing tools change when someone works on them for another reason, or in small PRs of their own.

## The shared jobs

Most surface tools are choices around five jobs. Start from these.

| Job | Where it is | Good to know |
|---|---|---|
| Extend a surface past its edge | `Surface::extended_by_distance`, `extended_sides` and `continued` in solidcore-kernel; for a whole tool, `crates/kernel-solidcore/src/surface_extend.rs` | A single flat face has its own exact path. Tools choose different kinds of continuation, some on purpose. |
| Trim or split a sheet | `solidcore_ops::split` and `solidcore_ops::trim` | A face used as a tool runs on past its edges; a body cuts only where it is. |
| Offset | the staged construction and the older executive, both in solidcore-offset | The older path goes once the new stages land: see `solidcore/docs/offset-and-shell.md`. |
| Join sheets | `solidcore_ops::stitch` | Check that the edges you meant to join did join. Counting edges can mislead when a stitch splits one. |
| Match a neighbour's tangent or curvature | `crates/kernel-solidcore/src/bridge.rs` for blends between edges, `crates/kernel-solidcore/src/fill.rs` for patches | Patches use different maths on purpose. Lofts blend their ends in `solidcore/crates/solidcore-kernel/src/sweep/section_blend.rs`. |

## T-spline surfaces

A T-spline Surface (`surface.tspline`, #32745) is built from its own control points, so making and shaping one uses none of the five jobs. Its maths is reached through the kernel interface (`TSplines` in kernel-api). The result is an ordinary sheet, so every other surface tool should take it.

The jobs matter again where a T-spline meets a model. JesperWe has described plans on #32924 to attach a side to edges at touch, tangent or curvature, and to fill a hole or replace a face. See question 6.

## Names

New parameters use these. Released names stay as they are, so scripts keep working.

| Meaning | Name | Notes |
|---|---|---|
| Picked edges, faces | `edges`, `faces` | points on them |
| How smoothly surfaces meet | `continuity` | `g0` to `g4` |
| Allowed error or gap | `tolerance` | the help says which: sewing gap, fitting error or movement |
| Follow smoothly joined faces or edges | `chain` | |
| What happens where neighbours meet | `corners` | the help lists the words |
| Leave a closed result a surface | `stays_surface` | followed on every path through the command |
| Keep the input body | `keep_original` | |

## Sizes that vary (proposed)

This is for new distances, thicknesses and angles. Fillet keeps its own form.

- One value: `5` or `"L/2"`.
- One per pick, in the order of the picks: `[5, 10]`.
- One that changes evenly between two points, in place of a value: `{"from": [0,0,0], "start": 1, "to": [20,0,0], "end": 3}`. The size is `start` at `from` and `end` at `to`. On an edge `to` is left out: it is the edge's other end.

Three open PRs use these forms: #35565 (a list), #36286 (both) and #36280 (the even change). None has merged, so the form can still change. See the first question.

## Toward Class-A

The Surfacing milestone's goal is to "model free-form and class-A surfaces". Class-A means surfaces judged by their reflections and by how clean their control points are, not only by whether they fit. #772 covers the tools up to checking continuity; this section is about what comes after. Main already has a base for it: continuity up to G4 in some tools, zebra, curvature combs and maps, a continuity check (`inspect.continuity`), Rebuild Surface with a proven bound, and faces made from an exact control net.

The rules above keep tools consistent, but Class-A needs more from them:

- **Light surfaces.** A person can choose the degree and spans. A tool that needs more to hold its tolerance says so instead of adding them quietly.
- **Measured continuity.** Asking for `g2` isn't proof of it. The reply gives the gap, angle and curvature difference that were reached.
- **Several edges at once.** Matching one side shouldn't spoil the side matched before it. This needs one solve over all the picked sides.
- **Edits that hold.** Moving a control point keeps the continuity set at the edges, and the faces built on it follow.
- **Quick feedback.** Shaping by eye needs a preview that keeps up with the drag.

Only the first two are asked of new commands today (rule 10). The other three each need a design of their own.

## Open questions

1. **The form for a size that varies.** Fillet's `start` is a point, while here it is a size, which is easy to mix up. The form also holds only two values. The open variable Chamfer (#23595) follows Fillet: `start` is a point, with `end_distance` and `mid`. New surface tools could do the same, though that form describes one edge at a time. Or the form could be a list of places, such as `[{"at": [0,0,0], "size": 1}, {"at": [20,0,0], "size": 3}]`. Where only one of several picks varies, that list would sit inside the per-pick list. This should be settled before those PRs merge.
2. **Moving an edge inward.** Inset Surface (#36052) insets a whole outline, and Surface Extend with a negative distance (#35663) moves only the picked edges. Should they share the code that finds the new edge, and should both be commands?
3. **Default continuity.** Patch and Loft start at `g0`, Blend at `g1` and Match at `g2`. Is each one intended?
4. **Smooth chains.** Fillet follows them by default and Surface Offset doesn't. What should a new surface tool do?
5. **A pick on an edge two faces share.** Rebuild Surface refuses it, and Offset takes one of the faces. Should new tools refuse?
6. **T-splines that meet a model.** Attaching a side and filling a hole do work that Match and Patch also do. Which parts should be shared, such as reading the neighbour's tangent and curvature or measuring the gap, and when should someone pick one tool over the other?
7. **Class-A.** Is the section above the right direction, and which part should come first?
8. **Who decides.** Weld design decisions have one owner (#24180). Do surfaces need the same, and who?
