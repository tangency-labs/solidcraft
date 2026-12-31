# OpenSCAD export

**File → Export → OpenSCAD…** writes a design as `.scad` code: its parameters as variables and one
module for each step that shapes a body, so that the design can be read, changed and shared as
code. Lengths are in millimetres, angles in degrees.

- **Commands:** `file.export {"path": "bracket.scad"}`; `bodies` and `visible_only` choose what is
  written. A chosen body comes with the parameters it reads; the whole design with all of them
- **MCP:** the `export` tool with `format: "scad"`

## What becomes code

| Step | Written as |
|---|---|
| Box, Cylinder, Cone, Sphere, Torus | `cube`, `cylinder`, `sphere`, `rotate_extrude` |
| Extrude (distance, two sides, symmetric, Through All) | `linear_extrude` of circles, squares and polygons; a circle alone is a `cylinder`, with a taper a cone |
| Revolve | `rotate_extrude` |
| Hole (plain, drilled, counterbore, countersink) | the cylinders and cones it takes away |
| Join, Cut, Intersect, Combine | `union`, `difference`, `intersection` |
| Rectangular and circular patterns | a `for` loop with the pattern's count and spacing |
| Mirror, Move, placed components | `translate`, `rotate`, `multmatrix` |

Dimensions keep their expressions (`width / 2 - wall`). A sketch on a plane offset by an expression
stands at that expression, so a boss on top of a plate stays on it when the plate's thickness
changes. A sketch on a face of the model stands at the height it has now.

OpenSCAD has no sketch constraints, so the export finds out what the sketch's length dimensions do:
it solves the sketch again with each of them changed. In an extruded profile of straight lines and
whole circles, corners and centres that move by the dimension, or by whole halves of it, are written
with it (`square([d1, d2])`). Everything else stays a number at the value it has now: a corner an
angle places, a dimension whose parameter also sets an angle, a point or a pattern of the sketch, or
another dimension that corners do not go straight with, an outline with arcs or splines, a sketch with free corners or with geometry projected
from the model, and the profile of a revolve. A circle with a radius or
diameter dimension keeps the dimension. A dimension whose expression OpenSCAD cannot work out
(`sinh(n) * wall`, a point's coordinate) is written as the number it has now, and does not follow its
parameters.

A hole placed by expressions is drilled at them. Its depth counts from the face it enters, so along the
hole the place follows only what the body follows too, such as the thickness of a plate; moved off the
face by a variable of its own, the hole stays on the face, as it does in the design. A hole that is
slanted to the axes follows all of its place, so its variables have to keep it on the face. One at the
points of a sketch, or placed off edges of the model, is drilled where it is now.

An extrusion with a taper that goes both ways from its sketch is drawn from facets, also where its
second side is nought now and set by a parameter: the design tapers each side from the sketch.

Through All goes through the bodies as large as they are now, also when a changed variable moves its
sketch plane away from them. Where a changed variable makes a body itself longer than that, give the
cut a distance that follows the variable. Where one side goes through all and the first one ends at a
distance, a variable may turn that distance below nought: both sides turn round, as in the design. Any
other distance of an extrusion has to keep its sign.

A pattern of features or joined bodies is one loop, so its count follows its parameter too, except where
the copies are centred on the original: those go to both sides by turns and keep their count. A pattern
that makes bodies writes each of them as a body of its own: their places follow the spacing or the
angle, but there are as many as when the file was written. A step that changes nothing in the design,
such as a pattern with a count of 1, is not written.

A box placed by its corner, a cylinder, a cone or an extrusion that cuts is written 0.01 mm longer on
each side where the cut comes out of the body, as a hole is. A cone goes on along its slope there.
Otherwise the two faces lie in one plane, and OpenSCAD's preview (F5) flickers there. A box placed by
its center and a revolve end where they are, so there the preview can still flicker; the rendered part
(F6) is right.

The floor of a pocket stays where it is. Which sides the cut comes out of is decided for the values
the design has now: where a changed variable makes a floor of such a side, that floor lies 0.01 mm
deeper than in the design.

Components stand where the view shows them, also after a move that is not captured yet.

## What doesn't

A sheet body has no inside, so it is left out, and the reply names it. OpenSCAD has no word for a fillet, a chamfer, a shell, a loft, a sweep, a modelled thread or an
imported body. Each such step is written as the body's facets (a `polyhedron`), and so is any step
whose code would not give the same shape: before a step is written, its code is compared with the
body at points on both sides of its faces and spread through its box. The reply and the messages
name each step written that way. The facets don't follow the parameters. `facets = false;` at the
top of the file leaves those steps out, and the rest of the design follows its variables again.
