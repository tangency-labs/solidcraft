# RFC 0029: Part interfaces, a part says what the parts it goes into need, and its holes follow it

| | |
|---|---|
| Status | Draft, open for comment |
| Started | 2026-12-10 |
| Apps | SolidCraft |
| Discussion | [#30021](https://github.com/tangency-labs/solidcraft/issues/30021) |
| Related | [RFC 0001](0001-craft-bridge.md) (a board's holes and keep-outs in `board.json`), [#24231](https://github.com/tangency-labs/solidcraft/issues/24231) (a PCB plugin), [#19159](https://github.com/tangency-labs/solidcraft/issues/19159) (typed ports on parts), [#2072](https://github.com/tangency-labs/solidcraft/issues/2072) (fill hole stacks with fasteners), [#2071](https://github.com/tangency-labs/solidcraft/issues/2071) (fastener families from a library file), [#2070](https://github.com/tangency-labs/solidcraft/issues/2070) (find hole stacks), [#6257](https://github.com/tangency-labs/solidcraft/issues/6257) (move bodies by joint origins) |

When a part goes into an assembly, the parts around it need something for it. A screw needs a
tapped hole and a recess for its head. A dowel pin needs a reamed hole in each part it locates. A
bearing needs a bore and a shoulder. A gear that turns needs a pocket with clearance around it, and
nothing else may sit there. A circuit board needs tapped holes in the enclosure's standoffs under its
mounting holes, openings in the enclosure wall for its connectors, and room under the lid for its tallest
parts. Today that knowledge is in the designer's head: they place the part,
then sketch and drill each hole by hand in each part, and when the part moves or a size changes,
the holes stay behind.

This RFC lets a part carry that knowledge. An **interface** is a frame on the part and the
**imprints** it asks of the parts it is placed against. Placing the interface against target bodies
drills the imprints into them as ordinary Hole features, and keeps them following the part.

**One idea runs through every section: the part knows, the receiving design keeps the result.** The
interface belongs to the part and travels with it into every design that uses it. What it makes in
a receiving design are plain Hole features, so that design's geometry builds from them on its own.

## Decisions

Proposed here, open for comment until the RFC is accepted.

1. **An interface is data on a part** (a component): a frame and a list of imprints. A part may have
   several, by name (section 1).
2. **The frame is a point and an axis, or a joint origin.** A joint origin's frame is reused, not
   copied, so an interface follows the part's own geometry (section 1).
3. **An imprint is a hole the design knows as one.** Its size is the Hole feature's own parameters
   (diameter, thread, clearance fit, counterbore, countersink, depth), and its kind says what it is
   for: hole, seat, sink or keep-out (section 2).
4. **Placing makes one row and ordinary holes.** The row records the occurrence, the interface and
   the bodies each imprint goes into; the holes after it are Hole features (section 3).
5. **The holes follow the part.** When the part moves, or a value its interface is made of changes,
   the row makes its holes again where they now belong, keeping their ids, in the same undo step
   (section 4).
6. **A keep-out is checked, never cut.** It is room no other part may take, reported like an
   interference (section 5).
7. **Interfaces sit beside Insert Part, they don't replace it.** Insert Part seats catalog hardware
   into holes that exist; an interface makes the holes a part needs. How the two meet is an open
   question (section 8).

## 1. The interface

| | |
|---|---|
| Owner | A component. A linked part's interfaces come from its design file, with the values the link builds it with, so a part defined once brings its interfaces into every assembly that links it. |
| Name | Unique on its part: `Mount`, `Shaft end`. |
| Frame | A point and an axis in the part's coordinates, as expressions of the design's parameters, or the name of one of the part's joint origins. |
| Imprints | The list in section 2. |
| Default depth | Optional: how deep a placing command sets the frame into the body the part goes into, unless told otherwise (a screw's head flush, half a pin's length). |

This is close to a typed port (#19159) and to Onshape's mate connectors: a named frame owned by the
part, plus data, that travels with it. Ports say how two parts **connect**; an interface says what a
part **needs from** the parts it goes into. Both can share the frame, so a port and an interface on
the same end of a part don't disagree about where that end is.

## 2. Imprints

| Kind | Means | Made as |
|---|---|---|
| `hole` | A hole the part goes through or into: clearance, tapped, reamed. | A Hole feature |
| `seat` | A hole with the recess a head or a shoulder sits in. | A Hole feature (counterbore, countersink) |
| `sink` | A pocket that leaves room around the part: a turning wheel's room. | A Hole feature cut exactly between its start and end |
| `keep-out` | Room no other part may take. | Nothing: checked (section 5) |

Each imprint has a name, where it starts along the frame's axis (a length expression, default 0),
optionally where it ends (it then cuts exactly from its start to its end, whatever faces the targets
have there), whether it goes against the axis, and the Hole feature's parameters for its size:
`diameter`, `thread`, `clearance` with `fit`, `head`, counterbore and countersink sizes, `depth` (none:
through). Strings may be expressions of the part's parameters, so a part made in sizes carries its
holes in the same sizes.

Using the Hole feature's own parameters means what an interface makes is a hole the design knows as
a hole, with its thread and recess, not a cut of the same shape.

## 3. Placing

`interface.place {part, interface, targets}` puts one placed part's interface against target bodies:
the same bodies for every imprint, or bodies per imprint (a screw's clearance hole in the cover, its
tapped hole in the base). It adds an **Imprint** row at the history marker and drills each imprint
into its bodies as Hole features after the row.

| | |
|---|---|
| The row | The occurrence, the interface by name, the bodies per imprint, the holes it made, and the values they were made with. One new file in `crates/doc/src/format/pending/`. |
| The holes | Ordinary Hole features: they build with or without the row. A SolidCraft from before this RFC builds the holes too, but shows the Imprint row it doesn't know as an unknown feature with an error, as it does any newer row. |
| Edit | The row's dialog changes the part, the interface or the targets; the holes are made again in place. |
| Suppress | Suppressing the row suppresses its holes, and only with it. |
| Refused | An imprint whose axis meets no material of its target is refused with a message naming it, instead of cutting a sliver. |

## 4. Following the part

After any edit, each Imprint row works out what its holes would be made with now: where the part
is, and the values of its interface (a parameter of the part, a size of the receiving design). Where
that differs from what they were made with, the row makes them again, in the same undo step,
keeping the holes' ids, so a chamfer or a pattern of a hole keeps its reference. A row that can't
(the target is gone, the axis now misses it) keeps its holes as they were and says why.

So moving the part, driving it by a joint, or changing a parameter its interface uses moves and
resizes its holes, as a sketch-driven hole would follow its sketch point.

## 5. Keep-outs

`interface.check {part?}` lists the bodies of other parts that take room a keep-out keeps, with the
volume of each clash. A keep-out is a cylinder its diameter wide along the frame's axis, from its
start to its end when it has one, else `depth` long from its start (along the axis, or against it
with `against`). An `end` wins over a `depth`; a keep-out with neither is refused when the interface
is defined, as its room would have no length. It is never cut: a keep-out is a promise about room,
not a shape. It belongs
next to Interference, and the same report could show both.

## 6. What this does not do

- **Non-round imprints** (slots, rectangular pockets, a connector's opening in a wall): they need a
  frame with a reference direction across the axis. A later step on the same frame, and the first
  one a board needs: its mounting holes and keep-outs fit this RFC, its connector openings don't yet.
- **Inserting the part:** an interface places holes for a part that is already placed. Inserting
  and placing together is section 8's question.
- **Drawing keep-outs in the view**, and a keep-out shape other than a cylinder.
- **Following during a rebuild that isn't an edit:** in the prototype, holes are made again after
  edits only, never inside a rebuild.

## 7. How other CAD does this

The idea is not new; what is new here is putting it on the part's frame, sized with Hole's own
parameters, with keep-outs beside it.

| Tool | What it has | Compared with this RFC |
|---|---|---|
| SOLIDWORKS | [Smart Components](https://help.solidworks.com/2022/English/SolidWorks/sldworks/c_Smart_Components.htm): a part carries associated cuts, holes and Hole Wizard holes, which are built into the part it is placed against and follow it when its mates change. | The closest. Smart Components affect one component per placement; an interface sends each imprint to its own bodies (a screw's clearance hole in the cover, its tapped hole in the base). No keep-outs. |
| SOLIDWORKS | [Hole Series](https://help.solidworks.com/2025/English/SolidWorks/Sldworks/c_Hole_Series_Folder.htm): one assembly feature drills a stack of holes through several parts (first, middle, last), stored in each part. | The hole is defined in the assembly, not carried by a part. |
| Autodesk Inventor | [Bolted Connection](https://help.autodesk.com/cloudhelp/2025/ENU/Inventor-Help/files/GUID-6E1D4624-B605-4AB1-9DBA-E981495B4933.htm): places a bolt, washers and nut from the content library and cuts the holes for them. | Fastener-specific, like Insert Part plus cutting; ordinary parts carry nothing. |
| PTC Creo | [Component interfaces](https://support.ptc.com/help/creo/creo_pma/r9.0/usascii/assembly/asm/To_Define_Component_Interfaces.html) store placement constraints in a part; [automatic UDFs](https://support.ptc.com/help/creo/creo_pma/r7.0/usascii/advanced_framework/About_AFX_Automatic_UDFs.html) cut the holes a component needs in the parts it attaches to. | The two halves of this RFC, in two features. |
| Onshape | [Mate connectors](https://cad.onshape.com/help/Content/PartStudio/mate_connector.htm) owned by a part travel with it into every assembly. | The frame half only: placing, no cutting. #19159's ports are the same direction. |
| ECAD / MCAD exchange | Board, holes and [keep-out regions](https://blogs.sw.siemens.com/electronic-systems-design/2025/11/17/closing-the-loop-ecad-mcad-collaboration/) passed between the PCB tool and the enclosure (IDX). | Keep-outs as data a board carries, as section 5 has them. |

## 8. Open questions

1. **Insert Part and interfaces.** Insert Part (`parts.insert`, Insert Fastener, `parts.seats`)
   seats catalog parts into holes that exist and never cuts. An interface drills for a part that is
   placed. Possible ways to meet: catalog parts ship interfaces, so Insert Part on a flat face cuts
   what the part needs; Insert Part takes any component with an interface; or the two stay separate
   commands with one dialog. Fill hole stacks (#2072) could then also fill holes an interface made.
2. **Ports and interfaces** (#19159): one frame type with two kinds of data, or two features that
   point at the same joint origin.
3. **Where the holes live:** ordinary features after the row (as proposed, and as the prototype
   does), or steps kept inside the row and replayed, as RFC 0002's plugin-feature amendment (#29663)
   proposes for plugin rows. One answer for both would be simpler.

## Prototype

A working prototype is on a fork branch: `interface.define`, `interface.place`, `interface.check`,
the Imprint row, Define Interface and Place Interface dialogs, and following after edits. Tried in
the app: exact volumes for placing, moving the part, changing a parameter, editing the interface,
undo and redo, saving and reopening, deleting the row, a keep-out clash, and a part held by a
flipped rigid joint on a parameter-driven sketch point. It is a prototype to learn from, not a
pull request; the work after this RFC is accepted would be tracked in issues.
