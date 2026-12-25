# The sheet metal plan: #6748, the way it was asked for

**This plan delivers [#6748](https://github.com/tangency-labs/solidcraft/issues/6748) as it is written.
All sheet metal work follows it. Nothing less counts as done.**

> **The folded sheet is the master.** It is one 3D surface made of panels, and its faces, edges and corners
> hold the attributes. **The solid is each panel thickened from that surface. The flat pattern is that
> surface unrolled.** Both are derived, neither is stored, and neither is ever built from the other.

#6748 was agreed on 2026-11-13. #9245 was merged as its delivery on 2026-11-18, and it isn't: its solid is
"sewn from the pieces of its flat pattern". So #6748 is still open and main is still flat-first. This page is
how it gets done.

### Settled

These are not open questions, in an issue, a review or an agent's plan.

1. **The solid is never made from the flat.** Not from its pieces, its outline or its coordinates, and not
   from "the same pieces carried into space". Not for simple parts, not for speed, not for now.
2. **A part doesn't need a flat to exist.** If it can't unfold, it builds, and a warning says it has no flat.
   Only the flat pattern, the DXF and the bend table are refused.
3. **The masters are faces and edges in space.** You can look at them, pick them and measure them. A list of 2D
   outlines, each with a surface type beside it, is not a surface, whatever the code calls it. Main's
   `SurfaceSheet` and `sheet_surface_fold.rs` have "surface" in their names and are the flat-first builder.
4. **A panel can have any shape.** Free-form panels are not a later phase, a special case or "non-blocking".
   They come first, because they are the parts a flat-first engine can't make.
5. **No shape gets a route of its own.** A plane, a tube, a cone, a sphere and a free-form panel go through the
   same lines.
6. **Work done on the flat has to be meant for the flat.** Reading a finished flat is always fine: a DXF,
   nesting, a bend table. Making a shape there is an exception, and the change that does it shows all three of
   these:
   - **The number is measured on the blank.** The change names a part where the same work in 3D gives a different
     shape, with both worked out by hand, and the flat one is what the user asked for. If no part tells the two
     apart, the work is done in 3D.
   - **The result goes back onto the masters,** to the bend, corner, edge or panel it belongs to. A shape drawn on
     the flat gets there by the one routine step 31 makes. Nothing stays behind in the flat.
   - **It changes only its own shape.** It never places, measures, names or refuses anything else on the 3D part.

   "The 3D way isn't built yet", "it's simpler on the flat" and "main does it this way" are not reasons. "What
   belongs on the flat" has examples.

**The test for any change:** delete the flat's code. Does the folded solid still build, the same? If it
doesn't, the change isn't this plan. (A shape drawn on the flat is on the masters by then, so it passes too.)
From step 54 on, CI asks it: the solid's builder can't depend on the
flat's crate, and eight parts have to pass (see "3D first"). "Surface-first" in a title, a description or an agent's report
proves nothing. A part that builds does.

**If anything disagrees with this section, this section and #6748 win.** That goes for the rest of this page,
an issue, a comment, a review and the code on main. Fix the other one. A change that breaks one of the six
isn't merged with a note to fix it later.

### Every promise in #6748, and the step that keeps it

#6748 closes when every row here is done and h0witzer has opened the parts.

| #6748 says | Step |
|---|---|
| The folded sheet is stored as one 3D surface made of panels, which holds the attributes | 55 |
| Where two panels meet there is one sharp edge, and it carries a bend, a rip or a closure | 55; the closures are the whole and partial lap, 27 |
| The solid is each panel thickened from that surface, set back at its sharps and cut by its attributes, plus each bend's zone | 56, 57, 58 |
| The flat pattern is the development of the neutral surface | 60 |
| Neither view is stored | 59, 47 |
| Bends, rips, reliefs and closures are derived every time, never drawn | 57 |
| Planes, rolled walls, cones, lofted transitions and free-form panels | 56, 60 |
| The material lies outside, inside or centered on the faces picked, in Convert as in the flanges | 62 |
| Any sharp can be switched between bend, rip and closure after creation, whichever feature made its panels | 61 |
| Corners between flanges of separate features close like any other | 57, 27 |
| A ring closes with one rip | 56. The user picks the rip. Until then the part is closed and has no flat |
| A bend whose radius changes along its length is a cone | 63 |
| Convert takes any body of one even thickness, STEP parts with curved walls too | 56, 28, 64 |
| Holes, pockets, bores, perforations and labels become attributes of their panels | 58; 2, 13 to 16, 38 and 39 |
| Attributes keep their place on the folded part when a value changes, and the flat adapts | 58 |
| Cuts are made square to the panel instead of refused | 58, 37 |
| Solid features are read back: a through fillet, a flush tab, two sheets combined along an edge | 37, 45. Tabs and through fillets are on main |
| Mirror and Pattern act on the 3D surface | 46 |
| An operation works in either view and writes to the masters | 31, 60 |
| Planes, bends, rolls and cones keep exact flats. The same masters always give the same flat | 60 |
| Commands keep their parameters. Sketches, holes, assembly joints and tags on a sheet are found after the switch | 59 |

h0witzer has ruled on #6748 since. That is the only way it changes, and this is all of it:

- **Added:** a panel curved two ways gets a flat too, flattened as well as it can be, with its stretch stated. A
  flat that runs over itself gets a note. Walls of one body that touch or run through each other are refused.
- **Narrowed:** #6748 kept any pocket as an attribute. Now a cut that stops inside the thickness is cut through,
  unless it is an engraving or a counterbore made on purpose, or comes after Secondary Operations.
- **Changed:** a ring isn't ripped by itself. The user picks the rip, and until then it has no flat.

#6748 leaves bends along a curved edge, such as a flange on the rim of a rolled wall, for later, and so does this
plan. That edge can be a rip or a closure.

### What else is on this page

Written 2026-12-17, checked against upstream main at `033a332f90` on 2026-12-21, and put in this order on
2026-12-24. It says what #9245 built instead and what keeps that from happening again. It lists the fifteen
sheet metal feature kinds main has and what each one does to a sheet, and where they repeat each other, let an
index decide what something is, store things for an export, or build one body out of many parts. Then it sets
out the one kind that replaces them, and the small changes that get there. Read it with
[`sheet-metal-naming.md`](sheet-metal-naming.md) (names come from history, never from an index) and
[`persistent-naming-proposal.md`](persistent-naming-proposal.md) (#7990).

## Why one kind of sheet

Between 2026-11-19 and 2026-12-21, 174 pull requests with "sheet metal" in the title merged, from 42
authors, with no shared plan. Each fixed the route its author was looking at. Main now has fifteen
feature kinds that do the same work in different ways, with exceptions stacked on exceptions. Some of
that is from the rewrite itself (#9245). More patches on top make it worse. This plan takes it down to
one kind, and the patches go with it.

A sheet metal part should come out the same however it was made: whichever tool made each panel,
and whatever order the features ran in. Main can't promise that, because each route repeats the
sheet's work in its own way, so a fix made in one route misses the others. A channel's web that
loses 1.707 mm when returns are added (#19758) has to be fixed for every way the channel can be made:
from a sketch, built out from a side wall, or converted from a box (#34161). #34134 does that by
reading the corner from its shape, not from the tool that made it.

The clearest case is one L bracket made five ways: 50 × 30 mm outside, 2 mm thick, 100 mm wide,
inside radius 3, under a rule with radius 2 and K 0.44 (0.69.0 nightly 20261221.230):

| Made with | What main makes of the corner | Flat length |
|---|---|---|
| Contour, a sharp corner, `radius` 3 | a bend, R3 | 76.095 mm |
| Base, then Flange with `radius` 3 | a bend, R3 | 76.095 mm |
| Contour, the corner drawn as an R3 arc | a roll, no bend in the bend table | 76.283 mm |
| Convert, from a solid with the R3 corner | a bend, R2 | 76.524 mm |
| Recognize, from the same solid | a bend, R2 | 76.524 mm |

One part, three flats. Steps 43 and 28 end this: a round is bent at the rule's radius by every
route, so this one is 76.524 mm. Only a radius the user types for a bend makes it anything else.

The aim is exactly one set of sheet master functions that everything builds on: panels, edges with
their attributes, the rule, and one update. A tool only turns its inputs into surfaces and
attributes. A fix to a corner, a cut or a name then lands once and reaches every route, and a new
tool is only its inputs.

## 3D first

The masters are real surfaces in space. The solid is built from them, and so is the flat. Neither is ever
built from the other.

Main doesn't do this. Its builder lays every panel out flat and folds the flat into the body, so a part
with no flat can't exist. #6748 asked for the opposite and #9245 was meant to deliver it. It didn't (see
"What #9245 was asked for, and what it built" below). This plan had the same hole: every one of steps 1 to
53 could land and the solid would still come out of the flat. Steps 54 to 60 are the engine, and they come
first.

That is also where the fifteen routes come from. When the flat comes first, every shape its formula can't
take needs a fix of its own. A closed tube has no flat, so Convert slits it, for tubes alone and without a
word. Main's sheet code asks whether a panel is a plane, a cylinder or a cone in 113 places, and answers
"not supported yet" in 72. A thousand more fixes like those still don't reach a free-form panel.

### What #9245 was asked for, and what it built

#6748 is the spec. The second column is #9245 as merged on 2026-11-18 (d7f06c5c77a8), measured on 0.45.0,
the first release with it, and again on 0.70.0. Where one number is given, both versions give it.

| #6748 asked for | #9245 built | |
|---|---|---|
| "Store the folded sheet as one 3D surface made of panels" | No surface body. A panel is a 2D outline and a surface type, plane, cylinder or cone. A panel added by a later feature has no place in space: it "lies where its joints fold it" | No |
| "The folded solid is each panel thickened from the stored surface" | "its solid, sewn from the pieces of its flat pattern", says the first sentence of `sheet_surface_fold.rs`. Nothing is thickened | No |
| The solid and the flat both derived, "neither is stored" | The flat's outline is saved with the sheet (`regions`: "the flat material, in the sheet's flat") | No |
| Five lists in flat coordinates become attributes of their panels | Two did (holes, bores). Three stayed in the flat (pockets, labels, perforations), and a fourth was added: a cut across a joint is "drawn in the flat chart" | 2 of 5 |
| Curved panels: rolls, cones, lofts, and free-form faces that unroll, worked out numerically | Rolls and cones. No lofts. A wall drawn as a spline, which unrolls, is refused: "a body with no face that is a plane, a cylinder or a cone" | 2 of 4 |
| A face with no flat: "the flat pattern, DXF and bend table refuse it" | The body is refused: a sphere or a ring doesn't convert at all. A closed tube, R30 and 2 mm, 100 long, is slit without a word: 36,249.1 mm³ for 36,442.5 | No |
| Any sharp "can be switched between bend, rip and closure after creation" | None of its commands does it. Corner Join came later, for closing | No |
| "Every other shared edge becomes a rip" | A 1 mm rip against a curved wall leaves 0.39 to 0.85 mm with the metal inside, 0.98 to 1.00 with it outside | Wrong size |
| "Cuts normalized instead of refused" | On 0.45.0 a 4 mm round hole over a bend's edge fails with an internal error (1001). 0.70.0 cuts that one, and fails the same way on a hole 20° off square through a bend, which 0.45.0 cut | In part |
| Attributes keep their place on the folded part when a value changes | True of flanges, hems and corners. Perforation moves up to 9.8 mm when K goes from 0.25 to 0.5 (0.70.0) | In part |

Two walls that run through each other were in no spec. Both versions build them and count the 400 mm³ they
share twice.

What it did deliver: the old hinge tree is gone, rolls, cones, rings and bends at virtual sharps work, and
Convert reads exact faces instead of a mesh. That is a better flat-first model. It isn't a surface-first one.

**Why it failed**

1. **The gate was the old flat.** Step 2 of #6748 had to reproduce "today's flat pattern within 1e-6 mm for
   every sheet test", and #9245 then took main's own sheet tests as its spec. An engine that builds from the
   flat passes that best of all. No test held a part that such an engine can't make.
2. **"The flat refuses it" became "the sheet refuses it".** The sign-off on #6748 asked for a face that can't
   be developed to be refused. From then on a part needed a flat to exist.
3. **The hard part was called non-blocking.** Free-form panels went to #15743. They were the one thing that
   would have shown that the solid came out of the flat.
4. **It was too big to read.** 36,761 lines added and 17,090 removed in 199 files, in one merge. The check
   that would have run both models side by side was dropped, because the old one was already deleted.
5. **Everyone checked the words.** #9245 has 56 comments and reviews. They cover the flat's math, features
   missing next to main, names and failing tests. None asks what the solid is built from, though the file
   that builds it says so in its first sentence. #9245's own description, written with agents, said the
   folded body and the flat are "both built from" the surfaces. The body wasn't.

### What keeps it from happening again

Nine things.

1. **The goal is parts, not words.** Eight checks, written before any of the work, each with its expected
   number worked out by hand. All eight fail on main. They go into the test suite failing, on the list CI
   keeps of tests that fail today (`tests/KNOWN_FAILING_TESTS`).
2. **The hardest part is first.** A panel curved two ways has no exact flat, so an engine that goes through
   the flat can't build one, whatever its author says about it. #9245 started with planes, cylinders and
   cones, which all have a formula for their flat, and never got past them.
3. **The compiler says no.** The masters, the solid's builder and the flat are three crates. The solid's
   builder doesn't depend on the flat, and `cargo xtask layers` fails the build if that changes. Calling
   the flat from the solid is then an error, not a matter for review. The kernel can flatten curves too, so
   the same check lists every kernel call the masters and the solid's builder may make.
4. **No shape gets a route of its own.** The solid's builder is handed surfaces it can offset, trim and sew,
   and is never told what kind they are. If its source asks "is this a cylinder?", `cargo xtask layers`
   fails, so a fix for tubes alone can't land there. A plane, a tube, a sphere and a pumpkin slice go through the same lines. A shape
   that fails is fixed for every shape, in the routine they share, or it is refused and stays on the list.
   Fast routes for planes, tubes and cones may come after step 59, for speed only: the shared routine already
   builds the shape, a test shows both give the same solid, and taking the fast route out changes nothing but
   the time.
5. **Done means the check passes and the old code is gone,** in the same change. Merged is not done. A step
   that leaves the folding builder in place for later is not finished.
6. **It can be seen.** The masters are shown in the app, each edge with its attribute, so anyone can look at
   them on a part without reading code. After steps 56, 60 and 59 the work stops until h0witzer has opened
   the parts and said it goes on.
7. **The tools move before the switch.** Building the solid from the masters isn't enough while a Flange still
   writes a 2D outline and the masters are worked out from that. Steps 22 to 28 come before step 59. A tool
   counts as moved only when the surface it makes is the panel, in space, and it writes no outline of its own
   (see "When a tool has moved").
8. **Someone who didn't write it checks.** Every sheet metal change, whoever made it, gets a review that asks one
   thing: flat first or surface first (see "Flat first or surface first"). The reviewer has the code, not the
   author's word for it.
9. **The code gets smaller.** One set of master functions takes far less code than fifteen routes, so a count
   that doesn't drop means new code is going in beside the old instead of replacing it. Sheet metal was 12,055
   lines the day before #9245 merged and is 34,857 on main (1ec9d702dd), leaving out tests, comments and blank
   lines. About 18,600 of those are in files written around outlines and folding. Every step gives its count
   before and after. A tool that moves deletes its old route in the same change. Step 59 can't land without a
   big drop, and the number it has to get down to goes here once three tools have moved, going by what those
   three saved.

The checks' expected numbers change only in a change that does nothing else and that h0witzer has agreed to.

| | Check | Main today (0.70.0) |
|---|---|---|
| 1 | Two panels cut from spheres, sharing a curved edge that is ripped: two solids of the volume worked out by hand, no flat, the warning. The same with two free-form lofted panels, which no formula describes | Refused: "a body with no face that is a plane, a cylinder or a cone" |
| 2 | A closed tube, R30 outside, 2 mm, 100 mm long: 36,442.5 mm³, with the warning. Slit by the user, it unfolds | A slit nobody asked for, 36,249.1 mm³, no message |
| 3 | K-factor changed from 0.25 to 0.5: no panel, bend, cut or corner of the 3D part moves. Perforation doesn't move on the panel it is anchored to, and past a bend it moves by the change in that bend's length: 0.785 mm for 90°, 2 mm thick. (Fold and Jog bend a blank of a drawn size, so there the part does move) | Perforation holes move up to 9.8 mm |
| 4 | A 1 mm rip between a flat and a curved wall, five radii and angles: 1 mm where the metal is closest | Down to 0.39 mm |
| 5 | Two walls that run through each other: refused, naming both | Built, no message |
| 6 | Two flanges in a slot too narrow for their flat: built, with the note. One of them ripped off, the note goes | Built, no message |
| 7 | The masters read back from a built part: every panel a surface with its own place in space, every shared edge once, with its attribute | A panel a later feature adds has no place of its own: it "lies where its joints fold it" |
| 8 | Every sheet part of the kernel rig that has a volume worked out by hand and doesn't ask for its flat (36 of them), built with the flat failing at every call: every volume the same | None can build |

## The rule

Sheet metal is surfaces, edges with attributes, and rules (#6748).

- A **panel** is a surface in space, of any shape, with an outline on it.
- An **edge** where two panels meet is one edge, of any shape, that both share. It carries an
  attribute: a **bend** (angle, radius, K-factor, reliefs at its ends), a **seam** (the panels run on
  into each other) or a **rip** (cut open, with a lap or a gap).
- The **rule** gives the thickness, bend radius, K-factor, reliefs and gaps.
- The **gap** is the closest distance between the metal of two panels. It is exactly the rule's gap, or
  the corner's own, at any angle and whichever feature made the panels.

Panels and edges are the **masters**: one surface body, whose faces are the panels and whose edges,
faces and corners hold the attributes. Every operation edits the masters and builds again. The solid is
built from the masters by offsetting, trimming and sewing them in space; the flat, by unrolling them.
Each face of the solid is linked to its face in the flat, both ways. Nothing reads the built body back as
state.

Main has records of the masters, not the surfaces, in `crates/feature-sheet-metal/src/data.rs`:

- `Sheet`: thickness, K-factor, `panels`, `joints`, `corners`, `cuts`.
- `Panel`: a key (`name`), a `Surface` (plane, cylinder or cone) and a `Region2` outline in its
  chart.
- `Joint`: the two panels' anchors and a `JointKind`: `Bend` (angle, radius, side,
  `Datum::Sharp` or `Datum::Tangent`, zone ends, reliefs, its own K-factor if it has one), `Seam`
  or `Rip` (with its lap).

That is short of the masters in four ways. A panel can only be a surface whose flat has a formula. A joint
is a straight line, kept once on each panel. A panel that a later feature adds has no place in space. And a
cut across a bend is drawn in the flat.

There is one builder, and it is the one that goes. Every sheet feature ends in `rebuild_surface_sheet`
(`crates/doc/src/eval_more.rs`), which calls `SurfaceSheet::build`: develop the masters, lay out
the flat, fold the solid. The one exception is a converted sheet's first body, built by
`SurfaceSheet::converted` from the conversion's own development. Both end in the same fold
(`sheet_surface_fold::solid`).

What is not one is everything in front of the builder.

## What main has

`FeatureKind` (`crates/doc/src/document.rs`) has fifteen sheet kinds; `FeatureKind::is_sheet`
lists them. Each has its own branch in `sheet_eval` (`crates/doc/src/eval_more.rs`), and most have
their own file of `SurfaceSheet` methods (`sheet_surface_features.rs`, `sheet_surface_fold.rs`,
`sheet_surface_jog.rs`, `sheet_surface_tab.rs`, `sheet_surface_bead.rs`,
`sheet_surface_perforation.rs`, `sheet_surface_profile.rs`).

| Kind | Command | Fields | What it does |
|---|---|---|---|
| `SheetBase` | `sheet.flange` (no `type`, or `type: base`) | 4 | new sheet: one plane panel per closed profile |
| `SheetContour` | `sheet.flange` with `curves` | 9 | new sheet: an open chain pushed out, one panel per piece |
| `SheetConvert` | `sheet.convert` with faces picked | 8 | new sheet: the picked faces and the faces bends join to them |
| `SheetSurfaceConvert` | `sheet.convert` with no faces picked | 7 | new sheet: every face of a body but the skipped ones |
| `SheetRecognize` | `sheet.recognize` | 5 | new sheet: one side of a thin solid |
| `SheetFlange` | `sheet.flange` with `edges` | 20 | plane panels on edges, joined by bends |
| `SheetPath` | `sheet.path_flange` | 5 | a chain of plane panels on one edge |
| `SheetHem` | `sheet.hem` | 5 | a plane panel on an edge, bent back 180° |
| `SheetFold` | `sheet.fold` | 11 | a panel split along a line, one side bent |
| `SheetJog` | `sheet.jog` | 13 | a panel split along two lines, bent and bent back |
| `SheetTab` | `sheet.tab` | 3 | material added to a panel's outline |
| `SheetPerforate` | `sheet.perforate` | 8 | a grid of holes, kept beside the masters |
| `SheetBead` | `sheet.bead` | 13 | formed ribs, kept beside the masters |
| `SheetCornerJoin` | `sheet.corner_join` | 1 + the corner's | how two bends meet at a corner |
| `SheetUnfold` | `sheet.unfold`, `sheet.refold` | 3 | the sheet laid flat, or folded again |

## Each route

### Routes that make a sheet

**`SheetBase`** takes the chosen closed profiles of a sketch and merges them. Each region becomes
one sheet (`SurfaceSheet::base`): one `Surface::Plane` panel keyed `F<feature>`, its surface the
sketch plane moved one thickness along its normal, the material below it. The sketch's lines are
kept in `sketch_curves`, so the panel's rims are named after them. `flip` mirrors the plane, so the
thickness grows the other way. It then goes through `SurfaceSheet::made`, then `build`.

**`SheetContour`** takes an open chain of sketch lines and arcs, puts it in chain order and reads it
exactly (`contour_profile`). `SurfaceSheet::contour` refuses a closed or self-crossing chain. It
pushes each piece out along the sketch normal by `distance` (both ways with `symmetric`). A line
becomes a plane panel, an arc a roll that keeps its radius, and any other curve is refused. That
includes a tangent arc between two lines, which the command describes as "a bend of its own radius"
(#34077). Where two pieces meet tangent, the sheet runs on across a seam. Anywhere else it bends at
the rule's radius (or `radius`), the corner being the bend's virtual sharp. `orientation` (`side1`,
`center`, `side2`) says how deep in the material the drawn chain lies (0, half the thickness, the
thickness), and the surfaces move off it by that much. `reverse` mirrors the sketch, putting the
width on the other side. It then goes through `SurfaceSheet::made`, then `build`, as `SheetBase`
does.

**`SheetConvert`, `SheetSurfaceConvert` and `SheetRecognize`** are one routine,
`convert_to_sheet`, with a different `SheetFaces` mode:

- `Picked` (`SheetConvert`): the picked faces, and every face a picked bend joins to them.
- `AllBut` (`SheetSurfaceConvert`): every face of the body, a solid's or a surface body's, but
  the skipped ones.
- `Sheet { face, skip }` (`SheetRecognize`): one side of a body that is sheet metal already, the
  side of the picked face or of the largest face. Every face of that side has its other side one
  thickness behind it. A body of more than one thickness is refused.

All three share the rest. Picked sharp edges become bends, other sharp edges are ripped, and
cylinders and cones become rolls. Convert reads a cylinder between two planes whose inside radius
is under about five thicknesses as a bend of the rule's radius (`ROLL_FROM`), whatever radius it was
modelled at, and so does Recognize (#35290, #12641). Contour doesn't use `ROLL_FROM` at all. All three
also close corners by a rule of their own: they call `close_corners_on` with `open_in`, which
branches in five places that a flange's corners don't take. Convert also takes
engravings from faces picked for them, a material `direction` and `keep_body`. The thickness is
always the rule's. One command writes two of these kinds: `sheet.convert` writes `SheetConvert`
when faces are picked and `SheetSurfaceConvert` when they are not.

### Routes that add panels on an edge

**`SheetFlange`** is the largest route: about 400 lines of `sheet_eval`, plus `flanges_on` (about
350 more) and its helpers in `sheet_surface_features.rs`. In order:

1. It finds the sheet with a free edge at the first pick (`surface_sheet_at`). Failing that, it
   takes one with a curved edge there (`surface_flange_sheet`), only so it can refuse segments on
   a curved edge by name.
2. With a `profile` sketch, one closed profile on the flange's plane gives the flange's outline,
   height and stretch of the edge (`profile_flange_on`). `corners`, `offset`, set-backs,
   extensions and `height_from` are refused with it.
3. It refuses a sheet that is laid flat. Then, for each pick, it moves a cut across a joint into the
   panel's outline (`take_cuts_into_panel_at`), and puts it back when the flanges are made
   (`give_back_cuts`). This is a stopgap (#34082) until step 38.
4. It reads a height and angle for each edge (each `FlangeEdge` may carry its own), the radius,
   `height_from` (`outer`, `inner`, `tangent`), `offset`, a set-back and an extension at each end
   (dropped at an end where two of the feature's edges meet), and `segments`, which tile an edge
   in runs with their own height, angle and side.
5. It keeps its own corner relief in `corner_reliefs` with the feature's place in the timeline
   (where two features' reliefs meet, the later one is cut), its own bend relief shape in
   `bend_reliefs`, and its own K-factor or bend allowance on each new bend.
6. It slits inside corners first (`slit_inside_corners`), so flanges on two edges of an inside
   corner don't run into each other when laid flat.
7. On each edge, `flanges_on` calls `add_panel` once per run. That makes a rectangular plane panel
   `height` past the bend, joined to the edge's panel by a `Bend` placed by `position`
   (`inside`, `outside`, `middle`, `material_outside`, `tangent`).
8. When every edge has its panel, it closes the corners (`close_flange_corners`, warning of
   outside corners left open). Then it slants open sides (`slant_open_sides`), keeps the new panels
   clear of their neighbours (`clear_of_neighbours`), keys them (`tag_panels`) and names the
   profile's holes. Where two runs of a split edge ask for a relief between them (#29748), a notch
   is pushed onto `Sheet.cuts` and a tear goes into `junction_tears`.
9. With `corners`, it builds the body halfway through the feature so it can look the corners'
   source edges up by name, then applies each `CornerJoinParams`. That is what `SheetCornerJoin`
   does as a feature of its own.
10. It builds.

**`SheetPath`** takes sketch lines (arcs are refused) drawn across an edge, in chain order. It
refuses a sheet laid flat and reads a radius. `add_path_flange` calls `add_flange_on` once per
line, each on the far edge of the one before: the line's length is the flange's height, and the
turn between two lines is the next bend. Panels past the first are keyed by their line
(`PanelMade::Chain`).

**`SheetHem`** refuses a sheet laid flat and takes the rule's hem gap (or `gap`). On each edge, it
first takes off what `Sheet.cuts` took of the edge (`edge_left_by_cuts`, a reader of that side
list), and stops short of a bend across the edge (#29606). `add_hem_on` then calls the same
`add_panel` that `SheetFlange` uses, with a `Bend` of 180°, `Datum::Tangent` and an inside radius
of half the gap.

### Routes that split a panel

**`SheetFold`** takes a line on a flat panel: a sketch line, or two points (`surface_fold_sheet`).
It refuses a sheet laid flat and reads the angle and radius. `stays` is the side that stays put,
decided once when the fold is made. `position` (`centerline`, `start`, `end`, `mould`) places the
bend zone relative to the line. `add_fold` cuts the panel in two along the line and takes the zone
from the panel's own material, so the flat stays as drawn. It then bends the other side, and every
panel joined beyond it, by `angle`. Planning the fold's outline (`plan_fold_outline`) is the longest
function in `sheet_surface_features.rs`, about 810 lines. The fold also records where it ran
(`fold_runs`), so Pattern and Mirror can replay it (#25429). Its panels are keyed
`PanelMade::Fold { from, place }`.

**`SheetJog`** takes its line the same way and refuses a sheet laid flat. It carries a `JogStep`:
`offset`, `measure` (`outside`, `inside`, `faces`), angle, radius, `position` (`start`, `middle`,
`end`) and `flip`. `add_jog` is `add_fold` twice: bend, run straight for a short wall, bend back,
so the far side lies `offset` from where it was.

### Routes that change material or attributes

**`SheetTab`** takes the closed profiles of a sketch on a flat face of a sheet, or in a plane level
with one. `add_tab` unites them with that panel's outline (`planar_regions_boolean`), through the
thickness. Exactly one sheet must take the tab. It does not check whether the sheet is laid flat.

**`SheetPerforate`** does not edit the masters. It pushes a `SheetPerforation` into
`perforations`: diameter, pitch, margin, square or staggered, and an outline (sketch profiles
mapped onto the panels). `annotate` (the default) puts the holes in the flat, its DXF and the
measured mass only. It doesn't build again. `model` cuts them into the solid and builds.
`perforation_joints` stores how many joints the sheet had when the field was made. The field keeps
clear of bends whose joint index is lower than that count, and later bends run through it. With no
`body` named, the field goes on the newest sheet. It does not check whether the sheet is laid flat.

**`SheetBead`** takes straight sketch lines on planar panels (trapezoid beads only). It refuses a
sheet laid flat and finds the one sheet the first line lies on. For each line it pushes a
`SurfaceBead` (panel, ends in the chart, side, depth, width, flank angle or crown width, base and
crown radii, end ramp) into `beads`, after checking it against the margins. The build presses the
beads in.

**`SheetCornerJoin`** finds the one sheet whose bends match the corner's source edges, by name.
`CornerJoinParams::apply` then sets how the two bends meet (kind, overlap, gap). Since #27890 the
kinds are `butt`, `miter`, `partial_overlap` and `full_overlap`. These are the same parameters as
`SheetFlange`'s `corners`. It does not check whether the sheet is laid flat.

### A route that changes state

**`SheetUnfold`** flips `unfolded` and, given a point, sets `flat` to the panel there. The build
then makes the flat body. Six later routes refuse a sheet laid flat (Flange, Path, Hem, Fold, Jog,
Bead). Three don't (Tab, Perforate, CornerJoin), and nothing says why.

### Features that are not sheet kinds but write into a sheet

Each of these writes into a list of its own on `SurfaceSheet`:

- Cuts by any body through a sheet (`sheet_surface_cuts.rs`, `onto_panels`) write panel outlines,
  `Sheet.cuts`, `recesses`, `countersinks`, `loose` and `holes`. #20684, and the change after it,
  move more of this into the panels.
- Holes with press-in hardware write `hardware`.
- Bores drilled along a panel (#560) write `bores`.
- Text cut through a sheet writes `labels`.
- A scale the sheet can't follow writes `scaled`.
- A fillet or a join into a bend writes `altered_by`. Flat exports are then refused until a sheet
  feature builds the body again.
- Pattern, Mirror and Move copy a sheet onto a new body (`copy_sheet`). A Move in place moves the
  body and leaves the sheet where it was, so the next cut puts the body back (#24453).
- A Pattern or Mirror of a Fold folds again through a routine of its own (`replay_sheet_fold`). No
  other sheet feature can be patterned or mirrored (#31935, #36078).
- An Extrude joined flush with a panel, through its thickness, is read back as a tab would be. A
  Combine of two sheets, or a Mirror with `combine`, is not: it writes `altered_by`, and the flat is
  refused (#4720, #32967).

So more than fifteen routes write into a sheet.

## Why it is overcomplicated

### 1. The same edit under different names

| One edit | Kinds that make it | Where they meet |
|---|---|---|
| A plane panel on an edge, joined by a bend | Flange, Path, Hem | `add_panel` |
| A panel split on a line, one side bent | Fold, Jog | `add_fold` (Jog calls it twice) |
| A new sheet from a sketch | Base, Contour | `SurfaceSheet::made` |
| A new sheet from a body's faces | Convert, SurfaceConvert, Recognize | `convert_to_sheet` |
| How two bends meet at a corner | CornerJoin, Flange's `corners` | `CornerJoinParams::apply` |

Fifteen kinds make five edits, plus Tab, Perforate, Bead and Unfold.

### 2. Every route repeats the same steps, each its own way

Each branch of `sheet_eval` does the same five things:

1. **Find the sheet.** There are six ways: `surface_sheet_at`, `surface_flange_sheet`,
   `surface_fold_sheet`, `surface_sheet_for`, a loop over every sheet (Tab, Bead, CornerJoin), or
   the newest sheet (Perforate). Only the loop refuses a pick that two sheets fit. The others take
   the first or the last in the list.
2. **Read the rule and a radius of its own.** Contour, Flange, Path, Fold, Jog and Bead (base and
   crown) each read a radius override in their own code. Hem takes a gap and halves it.
3. **Refuse a sheet laid flat.** Six do; three don't.
4. **Key the new panels.** `tag_panels` has two `PanelsBy` modes; the constructors and
   `tag_panels` between them write six `PanelMade` recipes.
5. **Build.** Ten branches call `rebuild_surface_sheet`. The five that make a sheet build in
   their constructors, and Perforate's `annotate` mode doesn't build.

### 3. One question, six vocabularies

Where does the bend sit relative to what you drew?

| Kind | Field | Words |
|---|---|---|
| Flange | `position` | `inside`, `outside`, `middle`, `material_outside`, `tangent` |
| Flange | `height_from` | `outer` (none), `inner`, `tangent` |
| Fold | `position` | `centerline`, `start`, `end`, `mould` |
| Jog | `position` | `start`, `middle`, `end` |
| Jog | `measure` | `outside`, `inside`, `faces` |
| Contour | `orientation` | `side1`, `center`, `side2` |

That is 21 words in six fields, for three questions:

- Which face of the material is the drawn geometry?
- Which line of the bend lies on it?
- Where is a length measured from?

The masters answer with the surface itself and one `Datum` (`Sharp` or `Tangent`).

### 4. A wrapper six times the size of the masters

`Sheet` has six fields. `SurfaceSheet` (`sheet_surface_convert.rs`) wraps it in 40:

- **9 are the sheet:** `body`, `rule`, `sheet`, `places`, `flat`, `unfolded`, `thickness`,
  `k_factor`, `reliefs`.
- **10 are build output kept as state:** `regions`, `bends`, `rolls`, `roll_lines`, `slits`,
  `torn`, `notes`, `pockets`, `frames`, `parts`.
- **19 are side lists** that features append to and the build reads one by one: `corner_reliefs`,
  `bend_reliefs`, `junctions`, `junction_tears`, `kept_ends`, `recesses`, `countersinks`, `loose`,
  `bores`, `labels`, `perforations`, `perforation_joints`, `hardware`, `holes`, `beads`,
  `sketch_curves`, `converted_boundaries`, `converted_rips`, `recipes`. `Sheet.cuts` and
  `Sheet.corners` sit inside the masters, too.
- **2 are escape hatches:** `altered_by`, `scaled`.

Each side list is a feature writing next to the masters instead of into them, and the build reading
it back. Some of them (`recipes`, `sketch_curves`, `converted_*`) are history that names need, but
they belong on the panel or edge they describe, not in lists beside them.

### 5. Indexes and order decide what things are

The plan for names says an index or an order never decides a name or which piece keeps an identity.
Most panel keys follow it: `tag_panels` keys a flange's panel by the rim it stands on
(`F15/F12/side.l2`), never by its place. These don't:

- **A converted sheet's history still points at faces and edges by index.** Its panels are keyed by
  face name since #34323 (step 18), but `PanelMade::Converted` and `RimEdge::Converted` hold places
  in the body's face and edge lists. Step 21 moves them.
- **Corner reliefs go by timeline order.** Where two features' corner reliefs meet, the later
  feature's is cut (`corner_reliefs` stores the feature's place in the timeline). Reorder the two
  features and the other relief is cut.
- **A perforation field counts joints.** It keeps clear of bends whose joint index is below the
  joint count when it was made (`perforation_joints`). That is right only while joints are
  numbered in timeline order.
- **With no body named, a sheet's place in the list decides.** Perforate takes the newest sheet,
  Unfold the last that fits, and Fold, Jog and the edge tools the first that fits.
- **Side lists hold panels and joints by index:** `corner_reliefs`, `bend_reliefs`, `junctions`,
  `junction_tears`, `kept_ends`, `torn`, `converted_rips`, `Sheet.cuts`, `Sheet.corners`. These are
  pointers, not names. They hold only because nothing removes a panel or a joint once a sheet
  exists: a panel a cut takes away keeps its record, its joints and its place (`Left::Apart` in
  `sheet_surface_cuts.rs`).

### 6. Commands pick a kind from their parameters

`sheet.flange` writes `SheetBase`, `SheetContour` or `SheetFlange` depending on whether `edges` or
`curves` is given. `sheet.convert` writes `SheetConvert` or `SheetSurfaceConvert` depending on
whether faces are picked. The kind is not something the user chose.

### 7. Size

- `sheet_eval`: about 930 lines, of which the Flange branch is about 400.
- `sheet_surface_features.rs`: 7,589 lines. `flanges_on` is about 350, `plan_fold_outline` about
  810.
- `sheet_surface.rs` and the eleven `sheet_surface_*.rs` files beside it (the separate test file
  aside): about 24,400 lines, inline tests included.

### 8. State kept for an export

Exports should only read the masters and the views built from them. On main, five things are
stored, anchored or decided for the DXF instead:

- **Perforation lives in the flat, not in the model.** `SheetPerforate`'s doc says it is "stored
  like a cosmetic thread: the holes go to the flat pattern, the DXF and the measured volume, not
  into the B-rep". Its outline is kept in flat coordinates, and its grid starts from the flat's
  lower-left corner, or from the corner of its outline's box (`perforation_grid`, `sheet.rs`). The
  flat places the holes, not the panel they sit on. A mirrored copy needs a flag of its own
  (`from_right`) to run the grid from the other edge. `model` mode cuts only holes "on a flat
  panel clear of every bend's zone"; the rest stay in the flat pattern and the mass. No mode puts a
  hole in a bend in the 3D body.
- **Hardware is a diff of the flat.** `sheet_hardware::marks` compares the flat's holes before and
  after the Hole feature and stores each new circle, in flat coordinates, as
  "what the flat pattern lists and the DXF notes beside each hole". It is not an attribute of the
  hole on its panel.
- **Letters are kept for a layer.** `labels` holds the letters of text cut through the sheet, in
  the flat, "so its DXF can put them on their own layer".
- **Pockets are recesses copied into the flat.** `pockets` keeps each recess as a flat region and
  depth range, which `FlatDrawing::dxf` (`crates/engine/src/cmd/sheet.rs`) writes to its
  `POCKET_TOP`, `POCKET_BOTTOM` and `POCKET_INTERNAL` layers.
- **The rule carries a DXF setting.** `angle_display` in `SheetRule` says "how the bend angles of
  its parts read in the DXF bend notes". It is a drawing choice inside the material rule.

Each of these makes the export the place where the geometry is true, and the 3D body a view that
may lack it.

### 9. One body for many parts

A sheet comes out as one body however many parts it makes. `SurfaceSheet` names one `body`, and the
fold (`sheet_surface_fold::solid`) builds every piece of the flat into that one body. The
development already knows the parts: `Development::pieces` are "the panels that bends and seams
hold together", and a rip holds nothing together. A converted enclosure ripped at every edge is a
dozen plates on the laser and one body in the model, and its flat lays the plates out side by
side, left to right. That is a composite, not the parts the process makes.

A cut that splits the sheet gives the same composite. `left` (`sheet_surface_cuts.rs`) keeps one
piece as the panel: the piece that holds its joints, or the largest where none does (#31750 breaks
a tie by the lowest left edge in the chart). The other pieces go into `loose`. They are drawn in
the body, the flat and the DXF, but they have no edges a later feature can build on. Where the
pieces each hold joints, the panel stays whole and the cut goes into `Sheet.cuts`
(`Left::Apart`). The module says it outright: "A cut that leaves the sheet in several pieces says
nothing of it." All of this came in with #9245. A panel's place in a list decides which piece keeps
its identity, which 5 rules out.

Solid bodies already work this way. Since #11658, a cut that leaves a body in pieces makes each
piece its own body ("Body1", "Body1 (1)"), named from its faces' history (`order_lumps` in
`lineage.rs`).

## One kind of sheet

### The sheet

A sheet is its masters and its rule, and nothing else:

- **Panels:** a surface, an outline in its chart, and what made it (its recipe, for names).
- **Edges:** where panels meet, each with its attribute: a bend (angle, radius, datum, K-factor,
  the reliefs at its ends, and a bend style), a seam or a rip (lap or gap). **Corners:** where
  bends meet, and how they meet. A closed corner is always a rip, and there are three kinds, because
  only three make different metal once every edge is cut square to the sheet:
  - **Rip**, the default: both panels are cut back the same distance from the edge they share, whatever
    their shapes, until the gap is left between them, so their ends face each other. The
    gap is the rule's unless the corner has its own. It runs only as far as both panels reach:
    nothing past the end of the shorter flange changes (#34161).
  - **Whole lap**: one panel covers the other's whole thickness.
  - **Partial lap**: one panel covers part of the other's thickness. It is refused on a seam that
    runs to tangent (a circle-to-square's), where its cut back would grow without limit.

  In the masters these are `Lap::Miter` and `Lap::Overlap`, as now. Main's `miter` is the rip; it was
  called `butt` until #27890, which made `butt` a lap of 0 mm. The change that brings the commands to
  these three kinds lands by itself, not as a step here.
- **Material:** holes and cut-outs in the outline (every cut, shadowed through), countersinks and
  counterbores made on purpose (tool bodies anchored to panel faces), perforation patterns, forms.
  "Material" below says what each is.

Build output is never state (step 47). Each side list moves onto what it describes. Reliefs go onto
their bend, and so does how each of its ends is held: butted against the next run of a split edge,
torn from it, or kept where a set-back put it. Cuts and holes go into the outline (#20684, #34206
and step 38), perforation onto its panel or bend and beads onto their panel. Countersinks,
counterbores and bores into a rim, from features made for them, become tool bodies (step 39).
Recesses and countersinks read from a cut's shape go. Hardware and letters go onto their hole.
Recipes and sketch lines go onto their panel, and converted boundaries and rips onto their edges.

Folded or flat is not state either. See "Two views, and exports that only read".

**One body per part.** The masters are one sheet. The build makes one body for each part: a set of
panels that bends and seams hold together. A rip stays an edge between two of the sheet's panels,
with its lap or gap, but it joins no material. The panels on either side of a rip are in different
bodies unless bends or seams join them some other way. Rip a bend and one body becomes two; turn a
rip into a bend and two become one. A cut that splits a panel leaves two panels, each named from
history (the panel it came from, and the cut). Neither keeps the old panel's place. If the two
pieces are no longer joined, they are two bodies. Bodies get their names the way the pieces of any
cut do (#11658), and a later feature that picked what was split gets every piece (#7990).
`loose`, `Left::Apart` and the tie #31750 breaks all go. Split Body parts a sheet the same way
(#33859): its cut is shadowed square, and both pieces stay sheet metal.

Each part has a placement of its own. The masters stay where they are, and a Move or Align places
the part's body, folded and flat. A feature on a moved part is read back through that placement, so a
move is never undone (#24453).

**A sheet is its own context, and adding metal is what joins.** An additive operation (a flange, a
tab, a hem, a path, a joined extrude) joins its metal to the sheet it works on. If its join also takes
in another sheet, the new metal connects the two and they become one sheet. Combine does the same with
no new metal. Which sheets a join takes in is part of the feature, as Extrude's `targets` are now.

Nothing else makes two sheets one: not a shared rule, not faces that touch, not one feature that picks
an edge on each. The rule's gap is there because a sheet has to unfold: metal that bridged a rip would
hold the blank closed. So the gap, the rips and the corners belong to panels of one sheet. Two sheets
that nothing has joined owe each other nothing, wherever they stand: neither is cut back for the other,
and no corner is closed between them. Once joined they are one sheet, and all of it applies.

Panels of one sheet that only a rip joins are separate bodies but still one sheet, so they keep their
gap.

**The gap is the gap.** It is measured metal to metal, where two panels come closest, and it is what a
weld is set up for. All three corner kinds keep it exactly at any angle. Edges are cut square to the
sheet, so away from that closest line the opening can be wider, never narrower. A flange that ends
beside a panel with no corner between them keeps the same gap. Main doesn't do that: there
`clear_of_neighbours` keeps `|n_q - n_p| * gap / 2` from the panel's face, which is 0.707 of the gap at a
square corner, so that the flange ends flush with the wall it stands on. Step 57 fixes it.

**A gap is never 0.** Metal of one sheet never touches itself in 3D, and 0.01 mm is the smallest gap a rule
or a corner can have. This isn't a preference. Walls that touch have no space between them to say where one
ends and the next begins, so every later feature on them is built on something that can fail. A closed hem
keeps its hem gap for the same reason.

**Two walls near each other are one question, asked in one place:** how close does this metal come to that
metal? It is asked in space, of the walls themselves, panels and bends of any shape. The edge between them says
what happens:

| Between the two walls | What happens |
|---|---|
| A bend or a seam | Nothing. They run on into each other |
| A rip | Both are cut back the same distance until the gap is left, only as far as both reach |
| A lap | The corner says which one gives way |
| No shared edge, and one ends beside the other | The one that ends there keeps the gap |
| They touch, or run through each other | Refused, naming both walls and where |

No tool has a clearance, a setback or a crossing check of its own.

### What builds, what warns and what is refused

A sheet is a real part in 3D first. Whether it can be cut flat is a second question, and its answer
never decides whether the part exists.

| The part | What happens |
|---|---|
| Can't be laid flat | It builds, with a warning that it has no flat. A later feature (a rip, a cut, a split) can make it unfold, and the warning goes |
| Lies flat, but its flat runs over itself | It builds, with a note that says where the flat overlaps |
| Has walls that touch or run through each other | The feature is refused, and the message names both walls and where |
| Overlaps another body | Allowed, as for any two bodies. Only walls of one body are checked against each other |

The first two are real parts that need one more step before they can be cut. The third is not a part:
one sheet can't be in one place twice. Built anyway, its solid passes through itself, its volume counts
the shared metal twice, and later features fail on it. Main builds it and says nothing: a 100 x 40 mm
plate of 2 mm with a 60 mm wall bent 135 degrees in from each long edge weighs in at 26,113 mm³, 400 mm³
more than its metal, and a slot cut through the crossing is refused with "an operand self-intersects"
(0.70.0).

Nothing is changed in 3D to make a flat possible, either. Main's Convert and Recognize cut a slit as wide
as the rule's gap down a closed tube, and give no message (0.70.0). The tube stays closed, with the
warning, until the user rips it.

### The feature

There is one `FeatureKind::Sheet`, with three parts, each optional:

1. **Surfaces:** new panels, from one of three sources, each made by the app's own surface
   functions and stitched into the masters (see "Where the surfaces come from").
   - A **sketch**. A closed region gives a plane. An open chain gives each piece pushed out
     along a straight run: a line a plane, an arc a bend or a roll (see "Bend or roll, read once"),
     and a free-form curve a free-form panel (step 56). #15743 is about its flat, not about whether it
     builds.
   - An **edge** of the sheet, with a profile pushed along it: one line at an angle and length,
     or a sketch chain.
   - A **body**: its faces as they are (Convert, picked or all but the skipped ones), or one side
     of a thin solid (Recognize). A lofted wall is the app's own surface loft, taken this way.
2. **Edges:** attributes to set. The edges new surfaces make take the rule's defaults: a sharp
   corner bends, a tangent join is a seam, and every other edge is free or ripped. Any edge can be
   given another attribute. A line drawn across a panel splits the panel there first, and that is
   a fold.
3. **Material:** edits on panels and bends. Add material (a tab, or a body joined flush with a panel
   through its thickness, which main already reads as one), remove it (a cut, shadowed
   through, or a perforation pattern) or press it (a bead). A countersink or counterbore comes only
   from a feature made for it.

One branch does what fifteen do now. It finds the sheet one way, reads the rule once, keys new
panels by recipe and builds once. Laid flat is only a view, so no route has to refuse a sheet laid
flat.

"Finds the sheet one way" means: the body named, or else the one sheet the picks lie on. A pick that
fits two sheets is refused and asks for the body. A sheet's place in the list never decides.

**Features that copy or join sheets work on the masters too.** Pattern and Mirror of a sheet
feature run that feature again on the masters, by one routine for every tool. An additive operation
whose join takes in a second sheet, a Combine of two sheets, and a Mirror with `combine` all stitch the
second sheet's masters into the first, by one routine: coplanar panels that meet become one panel, and
where other edges coincide, the join makes them one edge, with the joint the user picks, or a rip. The
sheets must have one rule. Sheets
of different gauges can't be joined and stay sheet metal, and the message says so.

### Bend or roll, read once

One function decides what a round between two flat panels is, for every source: a sketch's arc, a
converted face, a recognized one. A cylinder tangent to a flat panel on each side, with an inside
radius under `ROLL_FROM` thicknesses (about five), is a **bend** at the two panels' virtual sharp.
Any other cylinder or cone is a **roll**, and keeps its radius. So a corner is in the bend table,
unfolds by the rule's K and gets its reliefs whichever tool made it.

The bend takes the **rule's radius** by default, whatever radius the round was drawn or modeled at,
and the step's result says so. The rule is the shop's tooling, and a radius is never read from a sketch
or a modeled body (#6748, #34077, #35290). A user who wants another radius types it: each bend has an
optional radius of its own, kept on that bend. Left empty, the bend follows the rule, and changes when
the rule does.

### Material

All of it is real geometry in the folded 3D body, the body the user sees and measures, and in the
flat view built beside it. Nothing waits for an export to exist.

**Cuts are shadowed through.** Every cut by a body is read against the sheet in its 3D folded
state and shadowed: everything whose fiber through the thickness meets what the cut takes comes
out, through the sheet and square to the panel (`sheet_surface_shadow` on main). Whatever would
interfere with the sheet in 3D is removed. A sheet is cut on a laser, a punch or a waterjet, through
and square, so a hole at a slant, a blind pocket or a cone becomes a through cut in the outline.
Holes and cut-outs go anywhere on a panel, inside a bend's zone too. A hole in a bend is drawn on
the master under the bend, in that panel's chart, and the bend's map carries it into the bend,
folded and flat. #20684 does this for a cut made through a bend; the change after it moves the rest
of `Sheet.cuts` into the panels. A tab adds to the outline the same way.

**A cut that is not through and square is only ever a deliberate feature.** Countersinks and
counterbores are done after the laser, at a drill or a press, never by the laser. They come only
from a feature made for them, such as a Hole whose type is countersunk or counterbored, never from
the shape of a general cut. A hole drilled into a panel's rim (#560) is the same. Main's Hole
already says which faces are its seat: it builds the countersink and counterbore tools with
`lineage::part_tool` under the roles `csink` and `cbore`, or `far_csink` and `far_cbore` on the exit
side, so their faces reach the central naming engine with those roles. The sheet keeps a seat only
where the faces a cut made carry such a role, and shadows every other face. Each seat is kept as
Onshape does: the sheet stores the feature's tool body, anchored to a panel face (the panel's key,
which side, a point in the panel's developed chart and a direction there). The build places the tool
at its anchor in the folded body, and at the same chart point on the same face in the flat body, and
cuts it from both. It is stored once and placed twice, and neither placement is copied from the
other.

**Every tool cuts the same way, and finishing comes after Secondary Operations.** On a live
sheet, whatever cuts into the body is shadowed through, whichever tool made the cut: a Fillet or
Chamfer on a panel's top or bottom edge, a Split at a slant, a bevel left by any boolean. There is
no per-tool refusal and no per-tool exception beyond the deliberate seats above. Shops unfold 3D
models on the assumption that every wall is a normal cut with nothing interrupting the faces, and
their unfolding software refuses a part that breaks it, or picks the wrong line and cuts in the
wrong place. The shadow shows that in the viewport instead. Edge breaks, weld-prep bevels,
tapping and other work done after the blank is cut and formed are still worth modelling. To keep
them, the user adds Secondary Operations first: an explicit feature that ends the sheet model of
that body. After it, those features stay on the body as on any solid, and the flat is the one from
before it, which never carries them. The name says what comes after it, not that the part is
done: a feature read as "done" gets added everywhere, and cuts placed after it go missing from the
blank. So it warns twice. A cut after it that goes through the blank says it isn't in the flat
pattern, because it is done after forming, and that it is cut in the blank if moved before
Secondary Operations. And Secondary Operations that nothing after it needs says so. It replaces
`altered_by`, which today ends a sheet without being asked when a fillet or a join reaches a bend.
A join that the masters can hold needs no Secondary Operations: a body flush with a panel through its
thickness is a tab, and a second sheet it joins is stitched in.

Main does it the other way round. Its cut routine reads no roles. It keeps a recess from any cut
that stops inside the thickness on a floor parallel to the panel, and a countersink from any cone
square to a flat panel (`sheet_surface_cuts.rs`), whatever feature made them. Each build copies
the recesses into the flat as `pockets`, and the DXF writes those to its pocket layers. No laser or
waterjet cuts a pocket. The recess came in with our own surface-first change (`057ef5f822`,
landed in #9245), the countersink with #22051's fix (`42b868e298`). Under this rule those cuts are
shadowed through, and `recesses`, `countersinks`, `bores` and `pockets` go. The one blind cut a
laser makes is an engraving or etched mark. Where one is wanted it is a deliberate feature too, as
Convert's engravings already are: the user picks those faces (`engrave`).

Recognize is the one source that brings recesses and seats without a role. It reads a finished sheet
metal body, often from another system, so what the body has is what was meant: its recesses are kept
as engravings and its countersinks as seats, as main does. The rule above is for cuts made into a
live sheet.

**Perforation.** A pattern of holes, cut into the folded body, through bends too, so it shows in
3D and is measured, and cut into the flat view the same way. Its origin is anchored to a panel
face in 3D (panel key, side, a chart point and a direction), never to the flat's corner. From there it
is walked out over the masters: across the panel, then through each bend by that bend's own length, so
it runs on unbroken there as it does on the blank. The solid needs no flat for it. Holes on the panel it
is anchored to never move when a bend changes. Holes past a bend move by the change in that bend's
length and no more, as they do in the shop. One pattern record covers three uses:

- **Stock:** the whole sheet, bought perforated, with no laser work. The pattern runs straight
  through every bend, as a press brake bends perforated stock. The holes are in the body and the
  flat. The pattern says it is stock, so an export knows these holes are not cut.
- **Field:** holes inside a region, on one panel or across several, lasered. Whether a field keeps
  clear of bend zones is a setting on the field (a margin from bends, or none), not the order the
  bends were made in. That replaces `perforation_joints`.
- **Perforated bend style:** an attribute of a bend. Holes or slots in its zone, laid out by that
  bend's radius, thickness, K-factor and angle, so they move with the bend. This is the lasered
  bend style, and RFC #19721's stitch, wave and slot bends belong here. A living hinge is the same
  idea on a roll, through the development module.

There is no annotate mode. A panel with tens of thousands of holes is a speed problem, and speed
work goes into the real build, not into leaving the holes out of the model.

**Forms.** Beads and other pressed forms are in the folded body only. The flat view leaves the
blank flat where a form sits, as main does today. Forms are not developed until a much later
change, if ever. An export that marks a form reads it from its panel.

**Attributes of holes.** Press-in hardware is an attribute of its hole, keyed by the feature that
cut the hole, as the plan for names keys anything a feature makes. It follows the hole through
later edits and copies, and goes only with the hole. Text cut through the sheet is holes with a
letter attribute. Flat lists and exports read these attributes. Nothing is found by comparing
flats, or copied into flat coordinates.

### Two views, and exports that only read

Every build makes two bodies for each part: the **folded** body and, beside it, the **flat**
body (Onshape's simultaneous flat). Both come from the masters: the folded body in space, the flat body by
unrolling them. A part whose masters don't unroll has a folded body and no flat one. The flat body is the
unrolled panels given their thickness, with the same holes, perforation, countersinks and counterbores cut
into it. Both are real bodies from the one build, not a second geometry, and
neither is read back as state.

- A feature can be drawn in either view. A sketch on the flat body maps back onto the masters
  through the development (a flat point to a panel and a point in its chart). The masters change
  and both views build again.
- People unfold to edit the flat directly. With the flat view always there, they can edit it at
  any time without unfolding. Unfold and refold stay for anyone who wants to work that way, but
  only as a choice of view: between them, the part shows the flat view, and new features are drawn
  on it. Those features still edit the masters, so every route works between them, and no route
  has to ask whether a sheet is laid flat. Which panel the flat keeps in place is a setting of the
  flat view. Designs saved with an unfold open as they are.

Exports read the views and the masters, and store nothing:

- The DXF reads the flat view: outline, holes, perforation (stock holes marked as not cut),
  countersinks and counterbores, bend lines, forms, and the hardware and letter attributes of
  holes. Export settings decide its layers, notes and labels from those.
- So `labels`, `pockets` and the flat circles in `hardware` are deleted, not moved. The export
  finds letters, hardware holes, countersinks and counterbores on the flat view, by their
  attributes and the features that made them.
- `angle_display` moves out of the rule into the drawing and export settings. The rule is the
  material.

### The fifteen, as one

| Today | Surfaces | Edges | Material |
|---|---|---|---|
| Base | sketch, closed region | | |
| Contour | sketch, open chain, run = `distance` | drawn rounds and sharp corners bend | |
| Convert | body, picked faces and those bends join | modeled rounds and picked sharp edges bend | engravings |
| SurfaceConvert | body, all faces but skipped ones | modeled rounds and picked sharp edges bend | engravings |
| Recognize | body, one side of a thin solid | modeled rounds and picked sharp edges bend | the body's own recesses, as engravings |
| Flange | edge, a line at `angle`, `height` long; set-backs and extensions are its run along the edge | bend at the edge (radius, K-factor, reliefs) | the profile's holes |
| Path | edge, a sketch chain | bends at its corners | |
| Hem | edge, a line back at 180°, `length` long | bend at the edge, `Datum::Tangent`, radius half the hem gap | |
| Fold | | a line across a panel: bend by `angle` | |
| Jog | | two lines across a panel: bend, bend back | |
| Tab | | | add |
| Perforate | | a perforated bend style | remove, in a pattern: stock or a field, through bends, in the 3D body |
| Bead | | | press, along lines, in the folded body only |
| CornerJoin | | how two bends meet | |
| Unfold | none: kept only as a choice of which view later features are drawn in | | |

Unfold isn't one of the families that move into `Sheet`. `SheetUnfold` stays a kind of its own until
step 32 makes it a choice of view.

The six placement vocabularies become three shared answers, one word list each:

- which side the material lies on;
- which line of the bend lies on what you drew: its sharp, either tangent line, or its middle;
- where a length is measured from.

### Names

This fits the plan of record. Panels keep recipe keys, never indexes. The six `PanelMade` recipes
become four, one per source:

- a sketch curve (today's `Sketch`, `Contour` and `Chain`);
- a rim (`Bend`);
- a split line (`Fold`);
- a face of a body (`Converted`), keyed by the face's name from the central engine, not its
  index.

Side lists that point at panels and joints by index go away with the lists. What they say moves
onto the panel or edge.

### Where the surfaces come from

The tools keep their inputs. Contour takes a sketch, Flange and Hem an edge, Path an edge and a
sketch chain, Convert a body. What changes is what runs behind them, the same for every tool:

1. The tool turns its inputs into surfaces with the app's own surface functions: Patch for a
   closed region, Extrude for an open chain or a profile on an edge. These are the functions
   `surface.patch` and `surface.extrude` run. The sheet has no sweep of its own.
2. The surfaces are stitched into the masters of the sheet the tool works on, as panels. A tool that
   starts a sheet stitches into empty masters, whatever other sheets are nearby. Each edge where a new
   panel meets its sheet takes its attribute from the rule (a sharp corner bends, a tangent join is a
   seam, any other edge is free), unless the tool sets another.
3. The one sheet update builds the sheet.

Convert is step 2 alone: a body's faces stitched in. Every other tool is step 1, then step 2. A tool
that places its surface by the rule (where a flange stands against its edge) works out where its
profile goes before step 1; the surface functions don't need to know the rule.

On main, none of the sheet tools calls the app's surface functions. `SurfaceSheet::contour` builds
its panels from the profile's segments itself, and Flange, Path and Hem build theirs through
`add_panel` and its helpers. That duplication goes. Step 2 also lets a surface join a sheet that
already exists, which main's Convert can't do: it always makes a new sheet.

#### When a tool has moved

A tool has moved when the surface it makes **is** the panel. Calling Extrude and then reading its face back as
an outline doesn't count: the outline is still what's kept, and it has no place in space.

- The panel is a face of the masters, where the tool put it, with its edges and their attributes. Nothing
  folds, unrolls or lays out anything to find where it goes.
- The tool writes no 2D outline and no anchor. A sketch is still drawn in its plane, and becomes a surface in
  space before it reaches the sheet.
- A new panel is trimmed, set back or joined by working on faces and edges in space, the same way for a plane, a
  cone and a free-form wall.
- Its old route is deleted in the same change, with every helper nothing else calls any more.
- `cargo xtask layers` keeps the list of tools that have moved. In their code it refuses the older records and
  the flat by name (`Panel`, `Anchor`, `Region2` as a panel's outline, `add_panel`, `develop`). A tool joins
  the list in the change that moves it, and step 59 can't land until every tool is on it.

### Convert, Thicken and Recognize: one window

The three ways to make a sheet from a body are one toolbar button and one window, with a switch between
them at the top (#38759). The person says which one it is, because the shape can't: a 100 x 100 x 20
block may be a 20 mm plate or a box of six panels.

| Mode | Makes the sheet from | Its boxes |
|---|---|---|
| **Convert** | the whole body, less the skipped faces | Body, Bend Edges, Skip Faces, Engrave Faces |
| **Thicken** | only the faces picked, and the faces their bend edges join | Faces, Bend Edges, Engrave Faces |
| **Recognize** | a body that is sheet metal already | Body, Skip Faces, and Bend Edges where the body has sharp edges |

- **Each mode shows only its own boxes** and one short line on what it does. A body box never stands
  beside a box for the faces to use, and a box that can do nothing isn't shown.
- **A mode never changes by itself.** Convert may say that a body is sheet metal already, but it never
  makes a Recognize feature. The person can switch, also when editing a feature, and the title follows.
- **Recognize starts on the active rule.** The body's own sizes are used only when the person picks "New
  rule from this body". A value typed in one box never overrides the choice shown in another.
- **An edit finds its picks on the bodies they were saved on**, so a body that touches one never takes
  them.

Step 28 moves the features behind the window onto the one kind. The window stays as it is.

## Order of work

This is a series of small changes, not one. Most of it is open for anyone to take. Sheet metal work
outside these steps stops, except as the next section says.

### Fixes while this lands

- **Every sheet metal pull request names its step.** If no step fits, add one here first. The only
  others are the bugs listed at the end of this page as ones no step fixes.
- **Bug fixes still land,** on code a step removes too: people are using it today. The change says which step
  deletes it, and its test stays, so what replaces that code has to pass it. New features and refactors
  don't go onto code a step removes.
- **Crashes and lost data are fixed now,** in the routine every tool shares, not in one tool's route.

### Rules for every change

- **One behavior.** Either nothing changes result (a refactor: the tests pass as they are, and no
  salt is needed), or one thing users can see changes. A visible change comes with a test that
  fails before it, and a saved-design test with a salt; #20684 shows the pattern.
- **Small.** About the size of #20684 (under 500 lines added, tests included).
- **No flags and no aliases.** A format change upgrades saved designs on open, in the same change.
- **A plain description.** Start with what the user sees and a number before and after, then name
  the step below.
- **Lines before and after.** The description gives how many lines of sheet metal code there were before the
  change and after it, leaving out tests, comments and blank lines.
- **No stacks.** Land one change before opening the next that touches the same files.
- **The rules above.** Nothing is kept for an export. No index or order decides what something is.
  No sheet-only copy of a routine the app already has.

### Flat first or surface first

Every sheet metal change gets this review before it's merged, by someone, or an agent, who didn't write it and
who goes by the code, not by the description. Agents working on #9245 each reported that nothing was flat first
any more, and it wasn't so. The question for every changed block: if each panel were already a face in space,
with its attributes on its edges, would this block still be needed?

- **It's flat first** if the laid-out flat, or a 2D outline whose place comes from folding, decides anything about
  the 3D part: its shape, a position, a gap, a name, a refusal.
- **It's flat first** if it handles one shape its own way where a rule on surfaces would need no branch.
- **It's flat first** if it makes a shape on the flat and doesn't show all three parts of rule 6.
- **It's surface first** if it makes, trims, joins or measures faces and edges in space, and the attribute sits
  on them.
- **It's neither** if it only reads the user's input, a modeled body or a finished flat, or touches names,
  saving, text or the window.

The review quotes the lines it goes by. A new feature, or a step of this plan, that is flat first is made again
on the masters, by the step it belongs to. A bug fix can still land on the folding builder until step 59: people
are using it today. It says that step 59 deletes it, and its case goes into the test suite, so the masters have
to pass it too. h0witzer's own changes that are flat first are drafts, and are made again on the masters.

### What belongs on the flat

Rule 6 at the top is the test. "It's meant for the flat" is a claim, and the change has to prove it.

| The work | Where | Why |
|---|---|---|
| A notch that marks a bend for the brake (#31368) | Flat, kept on the bend | The operator lines it up on the blank |
| A corner relief or a bend relief | Flat, kept on the corner or the bend | Its size is the one the laser cuts |
| A corner break on a free-form panel | Flat, kept on the corner | Its radius is the one the laser cuts. A fillet made in 3D is a different shape there |
| A cut drawn on the flat (#37796) | Flat, kept on the panels and bends under it | The user drew and measured it there |
| The gap between two flanges | 3D | It is measured metal to metal |
| A hole through a folded bend | 3D | It is the tool's shadow on the bend |
| Whether two walls fit beside each other | 3D | A flat that runs over itself is only a note |

`cargo xtask layers` keeps the list of features that may carry a shape from the flat onto the masters, each with
the part that proves it, and fails for one that isn't on it. The check can't tell whether a proof is honest, so a
line is added to the list only with h0witzer's yes.

### Taking a step

A step marked **taken** has an owner. Every other step has an issue, linked at its number. Take
one the way `CONTRIBUTING.md` says: open a draft PR titled `<summary> (#N)` with the issue's
number, or comment `/claim` on the issue first. The claim bot records it, and a claim lapses if no
draft PR follows. Within a track, take the steps in order unless one says what it needs. Tracks
touch different files and can go side by side. Steps 38 to 51 were added on 2026-12-21. They keep the
numbers they were given, so the issues already linked stay right, and each sits in the track it
belongs to. Steps 52 and 53 came the same day, and 54 to 66 on 2026-12-24. None of these has an issue yet.

**The engine comes first.** Steps 54 to 58, then 60, 31 and 59, in that order. Until step 56 passes its checks,
no other step starts.
Open changes are reviewed first (see "Flat first or surface first"). Those that aren't flat first still
land, and so do bug fixes. After step 56 the one kind (22 to 28) goes on beside 57 and 58, and all of it
lands before step 59. Names and exports go on beside the engine too. Steps that would write more into the
folding builder (5, 6, 7, 30, 33, 34, 37 and 38) wait for step 59 and are written for the new one, and so do
61 to 64.

**What the rest waits on.** Step 58 cuts the masters in space, and #34206, which moves cuts into flat outlines,
is made again there. That unlocks the cuts (5, 13, 38). Step 36 is open as #37193 and doesn't need it. It comes before
3 and 4, so nobody loses a pocket before there is a way to keep it, and 4 unlocks 37. Step 22 unlocks
the one kind (23 to 27, 45), and nothing blocks it since step 18 merged. Steps 43 and
53 wait on nothing.

### The engine

- **54.** The checks and the wall. The eight checks above go in, failing, each with main's number beside its own.
    The three crates are made, with the rule in `xtask/src/layers.rs` that the solid's builder can't depend on
    the flat. Nothing changes result.
- **55.** The masters as one surface body. Each panel is a face in space and each shared edge is one edge, with the
    attributes on faces, edges and corners, named from history (#7990). A view in the app shows them. Check 7.
- **56.** The solid from the masters, for the parts main can't make: free-form panels, curved rips and closed tubes.
    The gap is measured metal to metal, which replaces the formula that takes both panels as flat at the edge.
    This is the step most likely to fail. The kernel already sews two free-form surfaces along a curved edge
    and thickens them, but refuses the cut that would leave the gap between them, so the gap needs its own
    routine. Checks 1, 2 and 4. **Stop and look.**
- **57.** Bends, seams, corners and reliefs, built in space on the masters. One routine asks how close two walls of a
    sheet come (see "Two walls near each other"), and `clear_of_neighbours`, the setbacks each flange works out
    and the trimming in the corner joins go. It includes step 49. Walls that touch or run through each other are refused.
    Check 5. Test cases: #33302, #34134, #34416, #34872, #35402, #35521, #36749, #37042, #37377, #37783, #38424,
    #38678 and #39230.
- **58.** Cuts and perforation, made on the masters in space: across bends, on curved walls and at a slant. A cut is
    the tool's shadow on the panels and bends where they stand. Check 3.
- **60.** The flat from the masters, with the link both ways. The warning, and the note where a flat overlaps itself.
    Planes, bends, rolls and cones unroll exactly. The same masters give the same flat every time.
    A panel curved two ways is flattened as well as it can be, with its stretch stated (#29493). It comes before
    the switch, so on every part in the test suite it is compared with the flat main lays out, and each
    difference is listed with its reason. Check 6.
    **Stop and look:** a pumpkin of free-form panels, in 3D and as cut files.
- **31.** [#34201][34201] Drawing on the flat maps back onto the masters. One routine carries a shape on the flat onto
    the panels and bends under it: exactly on planes, bends, rolls and cones, and by the flat's own map on a
    panel curved two ways. A cut drawn on a sheet laid flat becomes a cut in those surfaces, and the folded part
    and the flat are both built from them. The list of features that may call it goes into `cargo xtask layers`
    (see "What belongs on the flat"). Test cases: #35389, #37796, #38070 and #38074. Needs 60.
- **59.** The switch. Needs 22 to 28, so that every tool writes its own surfaces and nothing works the masters out
    from the older outlines any more. Needs 60 and 31 too: today's flat is laid out from those outlines, so
    without them no sheet would have a flat or a DXF, and a saved cut drawn on the flat couldn't be built.
    Every sheet is built from its masters, and the folding builder is
    deleted in the same change, with the outlines and the code that made masters from them: no flag, no
    fallback. Every part in the test suite is compared with what main built, and each difference is listed
    with its reason. A saved design with a hole on a sheet's face, a sketch on a flange, an assembly joint
    on a flange's edge and a tag finds all four. The line count is down to the number set under "What keeps it
    from happening again". Check 8. **Stop and look.**

Two builders exist only from step 56 to step 59, and the new one takes only parts main refuses or slits. The new
flat goes with it: until step 59, a sheet main can build keeps the flat main lays out.

**What #6748 still asks for after that.** Each needs step 59.

- **61.** Any edge between two panels can be switched between a bend, a seam, a rip and a lap at any time, whichever
    feature made the panels. Turning a bend into a rip parts the body there, and turning a rip into a bend
    joins it. Needs 33 as well.
- **62.** Convert and Thicken put the material outside, inside or centered on the faces picked, as Contour already
    does. Centered moves the faces by half the thickness once, in the feature, and stores that real side.
- **63.** A bend can have one radius at each end. Its zone is the cone tangent to both panels, and it unrolls exactly.
- **64.** Recognize reads any body of one even thickness, free-form walls too. Convert and Thicken take those walls
    from step 56.

### Cuts (`sheet_surface_cuts.rs`)

- **1.** **Merged as #20684.** A hole or notch drawn under a bend is cut on through the bend.
- **2.** **Taken, made again in step 58.** A 3D cut across a sharp bend moves off `Sheet.cuts`. #34206 puts it into the
   panels' outlines, which is flat first, so step 58 cuts the masters in space instead. What it leaves on
   `Sheet.cuts` is steps 34 and 38.
- **3.** **Taken.** A countersink cut into a sheet is kept only where its faces carry a countersunk Hole's
   `csink` or `far_csink` role. Any other cone is shadowed through. Recognize still keeps the
   countersinks of the body it reads. Needs 2 and 36.
- **4.** **Taken.** A cut that stops inside the thickness is shadowed through, unless its faces carry a
   counterbored Hole's `cbore` or `far_cbore` role. Any other recess comes only from Convert's picked
   engravings or from the body Recognize reads. Saved designs whose cuts made a recess rebuild with
   the shadow and say so, and that Secondary Operations placed before the cut keeps it as it was.
   Needs 2 and 36.

- **38.** The last writers of `Sheet.cuts`: cuts made on the flat (by step 31's routine), cuts that reach a roll, a
    tab or a hem's zone, a cut that opens a bend onto a panel, and the notch between two runs of a split edge
    (#29748). Each goes onto the masters. `take_cuts_into_panel_at` and `give_back_cuts`
    (#34082) go. Only the cut that parts a panel is left, for step 34. Needs 2 and 31.
- **39.** Seats as tool bodies. Countersinks, counterbores and bores into a rim are stored as the Hole's
    tool, anchored to a panel face, and cut from the folded and the flat body. `countersinks` and
    `bores` go. Nothing changes result. Needs 3, 4 and 13.
- **52.** **Merged as #34687.** A cut takes only what it cut. Where a cut across a bend ends flush with the next panel's face, the
    two faces merge, and main reads the whole panel as cut and deletes it (#34075). The shadow counts
    only faces the body didn't have before the cut, as `coplanar_flat_panel_wall` does for a cut in one
    panel. The tests are a 40 mm wall and a 6 mm lip. A whole panel is lost, so this is fixed now. Open
    as #34687.

### Perforation (`sheet_surface_perforation.rs`, `sheet.rs`)

- **5.** [#34177][34177] Holes in bend zones, in the 3D body, carried by the bend's map. Needs 2.
- **6.** [#34178][34178] Speed only: a large field built into the body fast enough to always be there, with a
   timing test. Nothing changes result.
- **7.** [#34179][34179] The annotate mode goes; every field is in the body. Saved annotate fields
   upgrade. `scaled` goes with it: it only scales holes that aren't in the body. Needs 5 and 6.
- **8.** [#34180][34180] The pattern anchored on a panel face instead of the flat's corner; `from_right`
   goes. The upgrade sets each saved field's anchor where the old corner put it, so no saved hole
   moves.
- **9.** [#34181][34181] Clearance from bends is a setting on the field, not the order the bends were made
   in; `perforation_joints` goes. The upgrade lists the bends each saved field kept clear of.
- **10.** [#34182][34182] Stock perforation: the whole sheet, marked as not cut for exports. Needs 7 and 8.
- **11.** [#34183][34183] The perforated bend style, once RFC #19721 settles. Needs 5 and 7.

### Exports read only (`bend_notes.rs`, `crates/engine/src/cmd/sheet.rs`)

- **12.** [#34184][34184] `angle_display` moves out of the rule into the drawing and export settings, with a
    format upgrade.
- **13.** [#34185][34185] Each hole in a panel's outline remembers the feature and role that cut it. Nothing
    changes result. Needs 2; the holes step 38 moves later get their record then.
- **14.** [#34186][34186] Press-in hardware is read from its hole; the comparison of flats in
    `sheet_hardware::marks` goes. Needs 13.
- **15.** [#34187][34187] Letters are read from their holes; `labels` goes. Needs 13.
- **16.** [#34188][34188] The DXF's pocket layers are read from engravings, countersinks and counterbores;
    `pockets` goes. Needs 4.

### One front and names (`eval_more.rs`)

- **17.** [#34189][34189] One front that every `sheet_eval` branch calls: find the sheet, read the rule, key
    new panels, build. Nothing changes result; two or three changes, by group of branches. **Taken;
    the first is open as #34827.** Where routes disagree today, this step keeps it: step 41 fixes how
    a sheet is found, and step 32 a sheet laid flat.
- **18.** **Merged as #34323.** Converted panels keyed by face name, not index, with an upgrade tested from
    a saved file.
- **19.** [#34190][34190] Reliefs onto their bends: `corner_reliefs` and `bend_reliefs`. Nothing changes
    result. **Taken, draft #35103**, after #34827.
- **20.** [#34191][34191] Beads onto their panels. Nothing changes result. **Taken, draft #35078**, after
    #34827.
- **21.** [#34192][34192] The naming history (`recipes`, `sketch_curves`, `converted_boundaries`,
    `converted_rips`) onto the panels and edges it describes, with the face and edge indexes in
    `PanelMade::Converted` and `RimEdge::Converted`. Nothing changes result.

- **40.** How a bend's end is held goes onto that end of the bend: `junctions`, `junction_tears` and
    `kept_ends`. Nothing changes result. Needs 19.
- **41.** One way to find the sheet: the body named, or else the one sheet the picks lie on. Two that fit are
    refused, asking for the body. Perforate no longer takes the newest sheet, Unfold the last, or Fold
    the first, and a pick on one body's edge never lands on another's (#24409). Needs 17.
- **42.** One relief for each corner. A corner is where two bends meet, and it has one relief: the rule's,
    unless the corner is given its own. Today each flange carries a corner relief for both its ends, so
    one corner can hold two, and the later feature's is cut. The relief moves from the bends to the
    corner, keyed by its two joints, and is set there like the corner's lap and gap. Saved designs keep
    the relief that is cut today. Needs 19.

### Same part, same result (`sheet_surface_features.rs`, tests)

- **49.** **Part of step 57.** The gap is the gap. A flange that ends beside a panel keeps exactly the gap, metal to metal,
    from it. On a square tray with a gap of 1 mm, a return on one wall is 0.707 mm from the next
    wall today and 1 mm after, so it ends 0.293 mm short of its own wall's end. The test measures the
    folded metal on trays of 4 to 16 sides and on walls that lean. Saved designs rebuild and say so.
- **51.** **Merged as #36388.** One test builds the same part by every route and compares the volume and the flat. It starts with
    the corners that agree today: two walls of one height as one Flange, as two in either order, as a
    Contour and a Flange, by Convert and by Recognize; and two walls of different heights by the Flange
    and Contour routes. The L bracket joins it with step 43, and the channel with returns with #34134
    and #34161. Nothing changes result.
- **53.** A contour is one chain however its curves are picked. Main starts from the first curve picked that
    has a free end, so an L of a 10 mm leg, an R5 arc and a 20 mm leg has its metal on one side of the
    line or the other by pick order. The chain runs from the free end drawn first (`pair_chain_walk` in
    #35077). No field keeps the old order: a saved flange that comes out differently says so.

### One kind (`document.rs`, `eval_more.rs`)

- **22.** **Taken, the example.** `FeatureKind::Sheet`, the stitch into the masters, and Contour moved
    onto them, making its surfaces with the app's Extrude. Every other family follows this change's
    shape. Needs 18, which is merged. This step doesn't change how an arc is read; step 43 does.
- **23.** [#34193][34193] Base, on the app's Patch.
- **24.** [#34194][34194] The edge tools: Flange, Path, Hem. A flange drawn with leaning sides (#37436) is a face whose
    sides lean from the edge it shares with its neighbor. The end of the bend moves along the bend in step with
    its angle: a curve on the bend's own surface, which no K-factor changes.
- **25.** [#34195][34195] The split lines: Fold, Jog.
- **26.** [#34196][34196] Material: Tab, Perforate, Bead. Perforate after 7 and 8.
- **27.** [#34197][34197] Corner joins, with the corner's lap and gap kept on its rip. A flange standing on a
    joined flange then reads that gap, not the rule's (#34234), and two lips can be joined (#34532). The cutting
    back is step 57's routine.
    After #34134 and #35402, which change the same corner code.
- **28.** [#34198][34198] The body sources: Convert, SurfaceConvert, Recognize. Needs 43 as well, so that they
    move onto the shared reading of a round. Their one window stays.
- **29.** [#34199][34199] The six placement vocabularies into three questions. Needs 22, 24 and 25.

Steps 23 to 28 each need 22, move one family into `Sheet` with an upgrade on open, and delete that
family's own panel building. All of them land before step 59, and each is done only when its tools have moved,
as "When a tool has moved" says.

- **43.** Bend or roll, read once. Contour, Convert and Recognize call one function, so a drawn tangent arc
    is a bend at the rule's radius (#34077), with a note when that isn't the radius it was drawn at. The
    test is the L bracket in "Why": every route gives one flat. The help text "An arc is a bend of its
    own radius" goes. **Taken.** Contour comes first, reading an arc by Convert's own `ROLL_FROM`, and
    needs nothing. Moving all three onto the one function follows it.
- **44.** Converted sheets close their corners by the rule every flange uses, and `open_in` goes. A
    shallow-angle mitre that cuts a converted bend back too far (#35576) is a test case. Needs 28 and
    #34134.
- **45.** Joining two sheets on one rule stitches their masters and keeps the flat pattern: an additive
    operation whose join takes in a second sheet, Combine, and a Mirror with `combine` (#4720, #32967).
    One routine for all three. Replaces #32969, which waits for it. Needs 22, and each additive tool
    once 24 or 26 has moved it.
- **46.** Pattern and Mirror work on the surfaces in space, so a copied Flange (#31935, #36750), Tab (#36078) or any
    other sheet feature falls out of that, with no code for one tool. `replay_sheet_fold` goes. Needs 24, 25
    and 26.
- **48.** Convert keeps the holes and slots in a modelled bend (#9644), drawn on the masters under the bend.
    Needs 1 and 28.
- **65.** Pulling a side of a panel outward extends that panel's surface in space, for a panel of any shape (#33866).
    Needs 22.
- **66.** Bend markers: a notch at each end of a bend, for lining it up in the brake (#31368). It is an attribute of
    the bend, as a relief is, and is cut on the blank there. Needs 19 and 31.

### The flat view (later)

Step 31, drawing on the flat, is with the engine, after step 60.

- **30.** [#34200][34200] The flat body built beside the folded one, to look at: one for each part. Needs 33.
- **32.** [#34202][34202] Unfold becomes a choice of view; no route refuses a sheet laid flat.

### Parts (`sheet_surface.rs`, `sheet_surface_fold.rs`, `sheet_surface_cuts.rs`)

- **33.** [#34204][34204] One body per part. The build makes a body for each set of panels that bends and seams join,
    each with its own flat, so panels joined only by rips are separate bodies. A saved sheet of
    several parts opens as several bodies and says so. Each part has its own placement, so moving one
    moves its body and not the masters (#24453; #35272 fixes the one-body case now). Needs 41, since
    every route finds a sheet by its one body's name.
    Then, as a second change, Thicken takes faces of any bodies and Convert any number of bodies, in one
    feature on one rule. Faces that share an edge are one sheet. Faces that share none, as those of two
    bodies, are separate sheets even where they touch, each its own body with its own flat. Main refuses
    faces of two bodies, and gives two faces of one block that share no edge one body and one flat. Each
    pick keeps the body it is on, so the format changes and saved designs upgrade on open.
- **34.** [#34205][34205] A cut that splits a panel leaves two panels named from history. `loose`,
    `Left::Apart` and `Sheet.cuts` go, and a sheet that a cut leaves in pieces is several bodies. Split
    Body does the same (#33859). Needs 33 and 38.
- **35.** [#34667][34667] **Dropped.** It would have made two sheets one because their edges happen to coincide.
    Sheets drawn separately stay separate (see "A sheet is its own context"). To close a corner between
    them, join them first (step 45). #27890 merged without its cross-body corner path, so main has
    nothing to remove.
- **36.** [#35112][35112] Secondary Operations: an explicit feature ends a body's sheet model.
    Features after it stay on the body, and the flat is taken from before it. It warns when a cut
    after it goes through the blank (not in the flat pattern) and when nothing after it needs it.
    `altered_by` stays until step 50.
- **37.** [#35113][35113] The shadow's refusals go. The shadow is already the whole region of fibers that
    meet what a cut took, from both faces and every fold inside the thickness. It still refuses a
    leaning cut that reaches the sheet's outline (a formed tube coped into a plate's edge), walls
    that don't run from face to face (a rounded or chamfered face edge, a drill point), and walls
    whose shapes overlap in the flat. Each is shadowed through instead, tested on a tube at a slant,
    a ball and a torus. Needs 4. **Taken, draft #35537.** #34546 has already merged a boundary closure
    of its own, for cuts across a bend that reach the outline; this step leaves one, not two.
- **50.** `altered_by` goes. A cut by any tool into a live sheet is shadowed through (step 37), a join the
    masters can hold is stitched in (step 45) or read as a tab, and anything else that would change a
    live sheet's body outside a sheet feature is refused with "add Secondary Operations first". Needs
    36, 37 and 45.
- **47.** The build output leaves `SurfaceSheet`: `regions`, `bends`, `rolls`, `roll_lines`, `slits`, `torn`,
    `notes`, `pockets`, `frames` and `parts`, and the second copies of `thickness` and `k_factor`. The
    build returns them beside the body. Nothing changes result. Last, once 14, 16 and 32 have taken
    away what reads them as state.

Each step leaves every sheet that builds today building the same, except where the step says
otherwise and tests it.

### Where each side list goes

Every field of `SurfaceSheet` that isn't the sheet has a step that removes it:

| Fields | Step |
|---|---|
| `corner_reliefs`, `bend_reliefs` | 19 |
| `junctions`, `junction_tears`, `kept_ends` | 40 |
| `beads` | 20 |
| `recipes`, `sketch_curves`, `converted_boundaries`, `converted_rips` | 21 |
| `holes` | 13, onto the holes themselves |
| `recesses` | 4, 39: engravings on their panel, counterbores as tools |
| `countersinks`, `bores` | 39 |
| `hardware`, `labels` | 14, 15 |
| `perforations`, `perforation_joints`, `scaled` | 26, 9, 7 |
| `loose`, `Sheet.cuts` | 34, after 2 and 38 |
| `altered_by` | 50 |
| `unfolded`, `flat` | 32: settings of the flat view |
| the ten build outputs | 47 (`pockets` in 16) |

### Open reports about routes that disagree

| Report | Step |
|---|---|
| #34077, #35290, #12641: a round is a roll, or the rule's radius, by route | 43 |
| #19758, #34161: a return shortens the web | #34134, then #35402 |
| #34234, #34532: a second flange ignores or refuses the corner's join | 27 |
| #35576: a converted mitre cuts back too far | 44 |
| A return beside a wall keeps less than the gap, or more, by angle | 57 |
| #9644: Convert drops a slot in a bend | 48 |
| #24409: a pick lands on another body | 41 |
| #24453: a cut undoes a move | #35272, then 33 |
| #4720, #32967: joined or mirrored sheets lose the flat | 45 |
| #31935, #36078: a sheet feature can't be patterned | 46 |
| #29665, #30583, #35234, #36003: a fillet or chamfer on a sheet is refused | 37, or 36 to keep it on the body |

These are bugs inside one route, and no step fixes them: Recognize's reading of a body (#35291, #35292,
#35293, each with an open PR), and flanges that build where they shouldn't (#28156, #28885, #34690,
#34762, #34871). Fix them now, in one check that every flange tool calls, so step 24 keeps it.

#34869 is not one of them. A corner is a rip unless the user picks a lap, and Corner Join closes that
corner to the rule's gap today. No tool picks a lap by itself.

[34177]: https://github.com/tangency-labs/solidcraft/issues/34177
[34178]: https://github.com/tangency-labs/solidcraft/issues/34178
[34179]: https://github.com/tangency-labs/solidcraft/issues/34179
[34180]: https://github.com/tangency-labs/solidcraft/issues/34180
[34181]: https://github.com/tangency-labs/solidcraft/issues/34181
[34182]: https://github.com/tangency-labs/solidcraft/issues/34182
[34183]: https://github.com/tangency-labs/solidcraft/issues/34183
[34184]: https://github.com/tangency-labs/solidcraft/issues/34184
[34185]: https://github.com/tangency-labs/solidcraft/issues/34185
[34186]: https://github.com/tangency-labs/solidcraft/issues/34186
[34187]: https://github.com/tangency-labs/solidcraft/issues/34187
[34188]: https://github.com/tangency-labs/solidcraft/issues/34188
[34189]: https://github.com/tangency-labs/solidcraft/issues/34189
[34190]: https://github.com/tangency-labs/solidcraft/issues/34190
[34191]: https://github.com/tangency-labs/solidcraft/issues/34191
[34192]: https://github.com/tangency-labs/solidcraft/issues/34192
[34193]: https://github.com/tangency-labs/solidcraft/issues/34193
[34194]: https://github.com/tangency-labs/solidcraft/issues/34194
[34195]: https://github.com/tangency-labs/solidcraft/issues/34195
[34196]: https://github.com/tangency-labs/solidcraft/issues/34196
[34197]: https://github.com/tangency-labs/solidcraft/issues/34197
[34198]: https://github.com/tangency-labs/solidcraft/issues/34198
[34199]: https://github.com/tangency-labs/solidcraft/issues/34199
[34200]: https://github.com/tangency-labs/solidcraft/issues/34200
[34201]: https://github.com/tangency-labs/solidcraft/issues/34201
[34202]: https://github.com/tangency-labs/solidcraft/issues/34202
[34204]: https://github.com/tangency-labs/solidcraft/issues/34204
[34205]: https://github.com/tangency-labs/solidcraft/issues/34205
[34667]: https://github.com/tangency-labs/solidcraft/issues/34667
[35112]: https://github.com/tangency-labs/solidcraft/issues/35112
[35113]: https://github.com/tangency-labs/solidcraft/issues/35113
