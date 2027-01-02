# Surface tools: how they fit together

Status: draft for discussion. Checked against main at `2ad2afeedf` on 2026-12-22; stopping at a body, `to` and `keep` at `e8ca966c1b`.

The [Surfacing milestone](https://github.com/tangency-labs/solidcraft/milestone/16) and #772 say which surface tools to build, and in what order. This page is about how those tools fit together, so that each new one behaves like the rest. The rules themselves are in `.agents/skills/solidcraft-surfaces/SKILL.md`; this page gives the reasons, the shared code, the names and the defaults.

Everything here is a recommendation with its reason. bherbruck has agreed to 1, 2 and 7, and to 3 for fills (#36297, 2026-12-22). 8 is still to be decided, and so are the agent rules. If you disagree, please argue with the reason. Released names and defaults stay as they are, no existing tool has to be rewritten, and open PRs aren't held up.

## Why

There are about thirty `surface.*` commands, from many contributors. Most work well alone, but they don't always behave like one toolset. Surface Match, for example, rebuilds one face and drops the sheet's other faces without a warning (#36287), and `tolerance` is a sewing gap in Stitch, a fitting error in Morph and a movement limit in Fair.

## Why each rule

| Rule | Reason |
|---|---|
| 1. What builds keeps building | A saved design that stops building costs its owner more than a better method gives. Reviews already ask for it (#35202, #35842). |
| 2. Saved designs are tested | Tests on new designs can't show that an old one moved. The release's CLI makes one without a window: `solidcraft-cli run script.json --save old.sc`. Keep it in `crates/engine/src/tests/fixtures/` with the version in its name. |
| 3. Nothing lost that wasn't asked for | A missing hole is easy to overlook until the part is made. Dropping the side that isn't kept is what Trim and To Next are for, so that needs no warning. |
| 4. Editing keeps what the window doesn't show | A window often has one box where a script gave several values (#35565). Editing an Extend made up to a face used to show Distance and keep the face out of sight, until #19452. |
| 5. Errors say what to do | "Status 1001" gives the user nothing to try next. |
| 6. Bodies are used where they are shown | In a moved component, where a body is stored and where it is shown differ (#31349, #31489). |
| 7. Name a copy | A bug fixed in one copy stays in the other. |
| 8. Name the nearest tool | Whether Surface from Net and T-spline Surface overlap came up only when both already had PRs (#32924). |
| 9. Use the shared code | A fix there reaches every tool that calls it. |
| 10. State the accuracy | The next tool, and the person, can't see an error that nobody reports. A plain trim, split or extrude fits nothing and matches no neighbour, so it has nothing to measure. Extend in `tangent` or `curvature` mode does have a join to measure. |
| 11. Makes a body, changes one, or edits a feature | Later features find faces by name, so the names must survive a change. |
| 12. Use the names, defaults and forms | Someone who knows one tool can guess the next. |
| 13. Test the shapes it takes | These are the shapes where surface tools have failed before. An option on a tested command needs only the ones it changes. One curved sheet is the least, because flat ones hide errors: three sheets trimmed as a list with Extend on can leave a corner on a curved base a few hundredths of a millimetre open (#37041). Refusing valid input because nobody tried it helps no one, so say in the PR that it is untested. |

## The shared code

| Job | Call | Not when |
|---|---|---|
| Extend | `crates/kernel-solidcore/src/surface_extend.rs` for a sheet, `Surface::extended_by_distance` for a bare surface | the surface is a cutting tool: the split already extends it |
| Trim or split | `solidcore_ops::split` for a tool on one surface, `solidcore_ops::trim` for a body or curves | the target is a solid: use a boolean |
| Stop at a body | `solidcore_ops::stop`: `stop_at_bodies` for walls, `stop_extension` for a sheet that was extended, `extrude_to_next` for a solid. Surface Extrude To Next, Extend up to a body and Extrude To Next use them, through `crates/kernel-solidcore/src/surface_trim.rs`. | the target is one picked face, whose surface is extended: use `trim_keep` in the same file, as Surface Extrude To Object does |
| Offset | the staged construction in solidcore-offset; the older executive goes once it is replaced (`solidcore/docs/offset-and-shell.md`) | offsetting a curve along a face: use the geodesic offset |
| Join | `solidcore_ops::stitch`, then check that each edge you meant to join did join. Counting edges can mislead when a stitch splits one (#32972). | |
| Match a neighbour | `crates/kernel-solidcore/src/bridge.rs` between edges, `crates/kernel-solidcore/src/fill.rs` for patches | |

## Default continuity

**Recommendation: a tool starts at the lowest level that does its job.** Agreed for fills, which start at `g0`.

| What the tool does | Starts at | Today |
|---|---|---|
| Fills or skins from curves or edges | `g0` | Patch, Loft, Boundary Surface from a curve network |
| Joins two sides | `g1` | Blend, Boundary Surface from a loop of sketch curves |
| Reshapes a surface to meet another | `g2` | Match |

`g3` and `g4` are always asked for. If the level can't be reached, refuse and name the level that works, or build with a warning that gives what was reached. Never give less without saying so.

- **Why `g0` to fill:** there may be no neighbour to be tangent to, and higher levels fail more often. A flat Patch is an exact plane at `g0`; above it, Patch takes a different route that stops at 16 edges and refuses an edge between two faces.
- **Why `g1` to join:** a smooth join is what the tool is for. A higher level can copy a jump in curvature from the faces beside it, though we have reasoned that and not measured it.
- **Why `g2` to match:** the person is already improving a join.
- **Other programs:** Alias starts its N-sided surface at position, and Alias Square and Creo's Boundary Blend start with no constraint. We found no stated default for blending or matching, and couldn't confirm NX's defaults, so `g1` and `g2` are our judgement.
- **The case against:** `g0` leaves a crease nobody asked for. We think reporting the measured continuity (rule 10) answers that better than a default that fails more often.
- **Another view:** JesperWe starts new fills tangent wherever there is a face to meet, and at `g0` where there is only a curve. That gives a better first result if it nearly always builds.
- **What would change our minds:** real patches rebuilt at `g1`, nearly all of them building, with flat ones still planes.

No released default changes. Patch, Loft and curve networks leave `g0` out of the saved file, so a missing level there must go on meaning `g0`.

## Names

For new parameters. Released names stay, so scripts keep working.

| Meaning | Name | Why |
|---|---|---|
| Picked edges, faces | `edges`, `faces` | most tools already use them |
| How smoothly surfaces meet | `continuity` | `g0` to `g4`, one word or one per side. Match says `order` and Extend says `mode` today. |
| Gap that may be sewn shut | `gap_tolerance` | `inspect.continuity` already says `gap_tolerance_mm`; one word with three meanings can't be reused safely, so new tools split `tolerance` |
| Distance from the ideal shape, or from the face it stands in for | `fit_tolerance` | as above. Rebuild Surface's and Morph's `tolerance` is this one. |
| How far a shape that is meant to change may move | `max_movement` | as above. Fair's `tolerance` is this one. |
| Follow smoothly joined faces or edges | `chain` | Surface Offset has it |
| What happens where neighbours meet | `corners` | `extended`, `mitre`, `round` or `apart` |
| Fullness | `crown` | Patch, Boundary and Loft have it; Blend says `bulge` |
| Leave a closed result a surface | `stays_surface` | followed on every path through the command (#36288) |
| Keep the input body | `keep_original` | |
| Where it ends: a picked face, point, plane or body | `to`, with `to_offset` to go past it, and `to_next` for the first body in the way | Extrude, Revolve, Hole and Surface Extrude say `to`, and their windows say To Object. Extend and Thread say `up_to`, and keep it. Blend's `to` is something else: its second side. |
| Which pieces stay | `keep`, and `keep_with` for the other bodies | Surface Trim has both: points on the pieces to keep |

Extend shouldn't also accept `to`. Its `up_to` takes other forms (`{body, point}`, `"bounds"`, `"each_other"`) than `to` does in Surface Extrude (`[x, y, z]`), so a script couldn't carry over anyway, and one parameter would have two names.

## Other recommendations

**1. A size that varies along an edge: a list of places.** `{"sizes": [{"at": [0,0,0], "size": 1}, {"at": [20,0,0], "size": 3}]}`. The size changes evenly between the places. A plain list, `[5, 10]`, still means one value per pick, and an entry in it can be one of these objects.
- *Why:* it takes any number of places, and works on edges and faces.
- *Against:* it is a second form beside Fillet's `start`, `radius2` and `mid`, which the variable Chamfer (#23595) follows. Both of those should stay as they are.
- *What would change it:* wanting one form for solids and surfaces. Then new tools should use Fillet's.
- *Agreed*, with Fillet's and Chamfer's form staying as it is. The drafts #36286 and #36280 are changing to it. #35565 uses only the plain list.

**2. Moving an edge inward: share the code, keep both commands.** Inset Surface (#36052) moves a whole outline; Surface Extend with a negative distance (#35663) moves picked edges and trims their neighbours. Both measure along the surface.
- *Against:* two ways to shrink a sheet. If Inset gains picked edges, one command is enough.
- *Agreed.*

**3. Default continuity:** see above.

**4. Smooth chains: on for edges, off for faces.** Fillet and Chamfer follow edges by default; Shell and Offset don't follow faces. An edge that gets split later stays covered, while a face chain on a rounded part can take the whole skin.
- *Against:* a script can get more edges than it picked, so scripts should give `chain` and the reply says what was followed.

**5. A pick on an edge that two faces share: take one only for a reason, and say which.** If the tool has a sensible basis to choose, it takes that face, reports it and lets the person switch. With no basis to choose, it refuses, as `one_face_at` does, and says to pick inside one face. The order of the faces is not a basis.
- *Against:* the automatic choice can be wrong, which is why the reply has to name it.

**6. T-splines that meet a model: share everything around the surface, and keep each tool's way of shaping it.** T-spline Surface (`surface.tspline`, #32745) is built from its own control points, and its result is an ordinary sheet that every other tool should take. JesperWe has attaching to edges, filling openings and replacing faces working on a branch, and proposed this split in #36297:

| Building block | Responsible for | Layer | Used by |
|---|---|---|---|
| Neighbour | position, tangent and curvature of the face beside an edge, and which face that is | kernel | Patch, Blend, Match, Loft ends, T-spline attach, fill and replace |
| Edge matching | making a side meet that neighbour, exactly where possible, including at a shared corner | kernel | T-splines, perhaps Match |
| Opening | which loop is the rim, which are holes, where the corners are | kernel | T-spline fill, and Patch if it takes holes |
| Layout | dividing an opening into four-sided regions | `solidcore-nurbs` | Patch, Repair, T-spline fill and replace |
| Fairing | smoothness measures and their solvers | `solidcore-nurbs` | Fair, Patch, T-spline starting shapes |
| Distance to an old face | how far a new surface strays, sampled or proven | kernel | Rebuild Surface, T-spline replace |
| Edge splitting | cutting an edge exactly, keeping its curve and history | solidcore-ops | fill, Stitch, Match, Extend |
| Sewing with history | joining the result into a body, keeping names, saying what didn't join | solidcore-ops | fill, replace, Blend, Match, Extend |
| Continuity report | gap, angle and curvature difference, measured one way | kernel, reported by solidcore-ops | every tool, and rule 10 |

- *Why the shaping stays separate:* Patch finds the best surface for you, a T-spline must leave your control points alone, and Blend and Loft build from sections. One solver for all of them would be worse at each.
- *When to use which:* Patch to close a hole you won't touch again, or for `g3` and `g4`. A T-spline to shape the result by hand. Match when you already have a surface and want one edge to meet another.
- *Against:* moving a tool onto a shared block can change its results, so each move is its own PR under rules 1 and 2.

**7. Class-A:** see below. The order is agreed, with measured continuity first.

**8. Who decides: one named owner, as welds have (#24180).** The maintainer names the owner, this page is the record, and kernel changes still go through the solidcore owners.
- *Against:* one person can become a bottleneck. The maintainer may prefer to decide.
- *Not decided yet.*

## Toward Class-A

The milestone's goal is to "model free-form and class-A surfaces". Class-A surfaces are judged by their reflections and by how clean their control points are, not only by whether they fit.

Starting limits. A company often sets its own, so they should be easy to change.

| Measure | Limit | Where it comes from |
|---|---|---|
| Gap | 0.001 mm | the tight end of the 0.01 to 0.001 mm that Alias describes, and `inspect.continuity`'s default |
| Angle | 0.05° | Patch and Match use it; Alias says under 0.1° normally isn't visible. `inspect.continuity` allows 1° unless told otherwise, which is too loose here. |
| Curvature | within 0.5% of the larger | what Match needs before it calls a seam `g2` |
| Degree | at most 7, normally 5 for `g2` | the degrees Alias uses |
| Spans | one each way on main surfaces; say so above four | Alias favours single-span surfaces; four is our guess |

#772 ends with checking continuity. From there, in this order:

1. **Measured continuity** in every reply. Each later step needs it to show that it worked.
2. **Light surfaces.** A person can choose the degree and spans, starting with Blend and Match, and a tool that needs more says so.
3. **Several edges at once** in Match, so that fixing one side doesn't spoil another.
4. **Edits that hold.** Moving a control point keeps the continuity at the edges. This builds on the solver from step 3.
5. **Quick feedback** while dragging, once the solvers have settled.

*Against this order:* people feel a slow preview first. If Match is already too slow to drag, step 5 should move up.

Steps 2 to 5 each need a design of their own.

Sources: Alias on [N-sided surfaces](https://help.autodesk.com/cloudhelp/2015/ENU/Alias-Reference/files/SurfacesBoundarysurfacesNsided.htm), [Square](https://help.autodesk.com/cloudhelp/2023/ENU/Alias-Tool-Palette-Reference/files/Surfaces-palette/GUID-936A7573-BFAC-4FE6-A07B-A537802742BA.html), [blend degrees](https://help.autodesk.com/cloudhelp/2014/ENU/Alias/files/SurfacesMultiSurfaceblendFreeformblend.htm), [Class-A](https://help.autodesk.com/cloudhelp/2024/ENU/Alias-Getting-Started/files/theory-builders/GUID-64611955-D2CC-44F2-98F0-D4F1FE931D8B.html) and [tolerances](https://help.autodesk.com/cloudhelp/2019/ENU/Alias-Tutorials/files/GUID-2FCE06EB-8EF7-4507-92F7-82A73A0DF378.htm); Creo on [boundary conditions](https://support.ptc.com/help/creo/creo_pma/r9.0/usascii/surfacing/surface/About_Defining_Boundary_Conditions.html).
