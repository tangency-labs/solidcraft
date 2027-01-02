# Weld design rules

The agreed behaviour for welds, for anyone adding weld work under the weld epic
(#24180). How to use the tool today: [weld-tool.md](weld-tool.md). The saved
symbol record: [weld-symbols.md](weld-symbols.md). Where this page and the app
differ, the app has not caught up yet; ask on #24180 before building the other way.

## Where the code lives
- Nothing named "weld" goes in the kernel (`solidcore/`); it holds generic
  primitives only. Weld geometry goes through `solidcore-ops`.
- Weld records, settings and defaults live in `crates/doc` (`weld*.rs`). Bead
  geometry is built in `crates/feature-weld`. Apps compute no geometry
  (`cargo xtask app-geometry`).
- One entry point builds every type: saved record → that type's builder →
  bodies + notices, or a refusal naming the size that fits (#26919, #15130).
- RFC 0023: welds are the first always-on kind of the manufacturing-intent
  layer. Settings and fit checks stay in `crates/doc`; the weld record is
  wrapped, not migrated.

## General
- A weld never changes the part, not even its topology.
- Welds are not timeline features. Today each bead builds as a body after every
  feature ([weld-tool.md](weld-tool.md)). The agreed direction is display only
  by default, with "Convert welds to bodies" putting them in a Welds folder (a
  sub-folder per type, plus Tack) as one timeline feature after the welds. Those
  bodies are rebuilt from the records and never saved.
- Welds always live in an assembly or weldment (made automatically), floating
  welds too.
- Scope: only the weld types in the standards. Not planned: sheet-metal weld
  features, blending the bead into the part, glue or sealant beads, welds on
  mesh bodies, plastics welding.
- Every type takes its place from the selection: along a path (edge, sketched
  line, projected curve) or at a point (vertex, sketch point). "Seam only" and
  "bead along a line" are not types.
- Types: Fillet, Butt/groove, Edge, Plug/slot, Spot, Seam, Stud, Surfacing,
  Tack, plus a separate Weld process field.
- Simple tool, options for experts: one Weld tool → side panel → optional
  Define weld overlay (tabs: ISO 2553 system A by default, ISO system B,
  AWS A2.4, JIS Z 3021, GB/T 324, GOST) → ▸ Advanced. Bead and symbol are one
  record; a symbol on its own is allowed.
- One welding standard per document. Arrow side / other side is a real flip
  with the meaning the standard gives it.

## Fit, tolerance and notices
- Within the weld tolerance, treat the joint as perfect. Beyond it, build with
  a notice where a sensible weld exists. Refuse only when none exists, and name
  the fix (a size that fits, the gap, the offset).
- Weld tolerance is set per type and per kind of deviation (gap, overlap, tilt,
  drift) from the standards (ISO 9692-1, ISO 5817, ISO 13920, AWS D1.1,
  resistance-welding fit-up). Every value cites its clause and is user-editable.
- Fillet angle notices never stop the build. Every fillet gets a strength
  notice outside 60–120° (EN 1993-1-8:2005 4.3.2.1, EN 1993-1-8:2024 6.3.2.1). A T joint welded from one side
  also gets a preparation notice outside 70–100° (ISO 9692-1); corner joints stay
  at 60–120°. A web whose foot ends inside the base face is a T; at the base's
  edge, a corner.
- Welds across a gap are allowed, with a notice past the standard's silent band.
  Fillet refusal point: AWS D1.1 7.21.1 maximum root opening; ISO 5817 row 3.2
  past level D.
- Imported bodies: a flat face stored as B-spline gets the fillet once proved
  flat. A picked chain with a gap beyond tolerance gets separate beads and a
  notice naming the gap.

## Parts, sheets and moving welds
- Welds work on solid and sheet bodies (sheets: inside the angle by default,
  with a flip) and on more than two bodies.
- Sheets: the kernel takes one ordered face pair per joint, bead in the angle
  under 180°; SolidCraft maps the picks, the default side and the flip.
- Welds follow moving parts: moves, turns, joints, motion, sub-assemblies,
  drags. Every type has a move/turn test. A joint that drives welded parts
  apart gives a broken status with a notice, never a bead left behind.
- Welded parts are rigid for the solver; a conflicting joint gets a notice.
- Lost welds are counted and flagged in the BOM and exports, with their own
  "no longer fits" status carrying the size that would fit. Welds are hidden in
  exploded views.
- Rollback: a weld added while rolled back stores its faces by name and builds
  at the end of the timeline, like annotations. A later feature that changes a
  picked face is followed; one that removes it makes the weld Lost.
- Floating welds (on sketches and construction geometry, sketch plane by
  default): every path corner builds (outside wrapped, inside joined, 3D
  corners carried round in one body; a U-turn is split with a notice). Default
  side is left of the path plus the sketch normal, with two flips; leg angle 90°.
  Splines are refused until their arc fit is proved.
- Arc fitting for welds has no piece cap (DXF export and sheet-metal outlines
  keep theirs). Proofs are on by default where they stay within the +5 % speed
  budget; where too slow, the sampled check is the default and the proof sits
  behind Certify Geometry (#25225).

## Fillet
- Legs are measured as a leg gauge does (chord); unequal legs z1, z2. The size
  opens as throat a (last used, else 3 mm). Throat → legs from the angle between
  the faces.
- Ends square, tapered or rounded; spans with gaps.
- Corners: 2 beads wrap round, 3+ meet at a sharp point, an inside corner below
  90° is cut at the other wall, crossing beads merge within one weld. With spans
  or shaped ends a corner forms only where both spans reach the vertex. Walls
  leaning out: the corner adapts, with a notice.
- Weld face: "no finish given" (the default), flat, convex, concave. Convex
  height / concave depth is a size h (last used, else 1 mm), with a notice past
  the standard's limit. A concave bead never dips below the base material and is
  built only on flat faces and the outside of tubes, cones and balls.
- A T of sheets with only the edge picked uses the first flange's corner; Other
  side takes the other flange. Two picked faces always decide.
- Intermittent fillet: the first length starts at the joint's start, the row
  follows at the exact pitch p, any leftover at the far end (lengths past the
  end are cut, with a notice). The start is the record's own saved path start,
  never the kernel's edge direction. One run per joint, flowing over corners.
- Root-gap fillet: root left open, bead face across the gap's mouth.

## Groove / butt
- One generic build fills whatever groove was modelled. Default flat;
  s measured from the lower plate's surface; concave below the surface only as
  an expert option with a warning. No groove modelled → seam line + flat mark.
- Picking the two plates' top faces welds the groove between them, in any order.
- Section changing along the joint: a jump, or a steady change between flat
  walls, builds with a notice; other changes are refused, listing the constant
  stretches. A wall drifting along the joint: fill on the real walls, with a
  notice past the drift tolerance.
- Square butt with plates not level → one seam mark following both surfaces.
  Flare-V / flare-bevel flush, the line touching both rounds.
- Curved grooves: tubes off one axis beyond tolerance are refused, naming the
  offset, tilt and fix. Curved T joint: the app orders the picks.
- Seam mark default: width = plate thickness t (5 mm when t > 10 mm), 0.2 mm high.
- Flush tab in a slot: both welds offered. A: square butt filling the clearance
  through the plate. B: edge-weld cap on top only. Either runs round all four
  slot edges. A tab sticking out gets a fillet ring; the slot is not filled.

## Spot, seam, projection, fusion
- Spot size from a user setting (proposed 5√t); default look: surface marks;
  six looks. Any number of stacked sheets (fewer than two refused); ball looks
  only for two sheets. Spots use the normal pattern tool.
- Curved sheets: every refusal suggests a size that works. Sheets not quite
  touching: marks on the real measured faces; overlaps build with a notice;
  faces tilted beyond tolerance get tilted marks and a notice.
- Placing: one click on the top sheet is enough (sheets below found); a pale
  spot follows the cursor, each click places one, the panel stays open until OK.
  "Place by sketch…" works with sketch points; picking one point of a sketch
  picks all its lone points, each with an untick; spots follow the sketch.
- Resistance seam: straight and line/arc chains; round band ends; sharp corners
  with a notice. Penetration looks as the spot's; nugget depth into each sheet
  default 50 % (AWS D8.1M:2021 5.2.2: over 20 % into each sheet).
- Projection: a dimple on the picked face; size from ISO 8167:2021 Annex A
  group B; round, elongated and ring projections. On curved sheets the dish
  height is measured along the projection line.
- Fusion spot/seam on lapped sheets: cap + fusion zone, tapered for laser/EB,
  straight for arc; default depth half the lower sheet; root on the lower face
  only when melted through.

## Plug / slot, edge, surfacing, stud, tack
- Plug/slot: flush by default; convex, concave and partial as options. Picking
  the hole face alone is enough. A gap below the holed plate is not filled
  (notice). Non-straight hole walls are filled by their walls. Dome spherical on
  round holes, elliptical otherwise.
- Edge: cap h = W/4 until typed; flush = 0.2 mm mark; flanged butt/corner is the
  Edge type.
- Surfacing: thickness last used, else 3 mm; row width else 10 mm; overlap else 50 %.
- Stud: convex rounded collar, size from ISO 13918's UD table by foot diameter.
- Tack is its own type: length + pitch, count + length, or picked points; a dome
  in the corner, round section r, length 2.25 r.
- Passes: real round beads stacked in the joint, cap proud, shown by their
  seams; saved as passes per layer.

## Panel, symbol and display
- The panel shows only the fields the chosen type uses. The type is detected
  from the selection; picks may be edges, faces, vertices or sketch points in
  any order. A weld that can't be built isn't added.
- The weld symbol matters most: big and live in the panel's pinned bottom row.
  Field weld only in the symbol editor; all-around added automatically.
- Weld process field, ISO 4063, always on the tail; the tool offers only
  possible type/process combinations.
- 3D symbol: follows the record, never the view. The arrow touches the joint on
  the record's arrow side; drawn on top of the parts; draggable, saved as an
  offset from the joint (arrow mid-run by default, slidable along the run);
  shown by default, each or all can be hidden.
- ISO system A: the dashed line is always below (ISO 2553:2019 4.7.1 A); the side
  shows by which line the symbol sits on (Table 5 note 1). No preference for the
  old layout (#27526).
- Process looks are only a texture on the bead (shading + colour), never a shape
  change, scaled with weld size, in weld-blue shades. Settings: "Show process
  texture". Users may colour beads freely.
- The Browser's Welds folder lists every weld; eyes hide or show beads;
  double-click opens the panel; a click on a bead selects its weld.
- Welds in a section's cut-away are hidden (bead clipped, cut face weld blue).

## Weld data
- Process may save ISO 4063 hybrids (522+15) and variant letters (131-D).
- Quality level ISO 5817 / 10042 / 13919 (B/C/D), empty by default. NDT:
  VT/PT/MT/UT/RT with extent % and a note. Filler is designation text.
- Weld metal mass = volume × density, no efficiency factor.
- Weld table grouped by type, all editable; Renumber W1..Wn or free labels; a
  sub-assembly prefix is its BOM item number (1.2-W3).
- Welds copy onto other joints and with copied parts. STEP export as
  Welds / type / W1…, each weld its own body.

## Later and not planned
- Later, separate from the basic tool: procedure suggestions (always "suggested,
  confirm"), inspection colouring by tolerance band and a design-rule checker,
  joint-prep pre-inspection, galvanising vent warning, sequence planner.
- Not planned: strength check, cost/time estimate, torch access check,
  robot/CAM export.
