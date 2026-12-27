# Export the curves of sketches

STEP and IGES files hold the bodies of a design. To send a path, a rim line or a cable route that is
only a sketch as well, open **File > Export > CAD & 2D > STEP options** or **IGES options**, check
**Sketch curves** and save. The curves of every visible sketch are then in the file. The checkbox
starts off for each export, and the usual **STEP** and **IGES** commands write the bodies alone.

To send one sketch without the bodies, right-click it in the **Browser** and choose
**Export STEP or IGES…**. The file extension picks the format.

In a script, pass `sketch_curves` to `file.export`, or to `file.export_step` for STEP:

```json
{"command": "file.export", "params": {"path": "rim.step", "sketch_curves": ["Rim line"]}}
```

- `true` writes every sketch the view shows. With `bodies`, only the sketches placed with those
  bodies. Naming every body is the whole design, so every sketch shown is written then. With
  `visible_only` it is every sketch shown too, also one whose body is hidden.
- A name, or a list of names and ids, writes those sketches, also when they are hidden. A single id
  goes in a list too: `[5]`.
- A design with no bodies exports with it.
- `"sketch_curves_only": true` in `file.export` leaves the bodies out.
- `false`, an empty list or no `sketch_curves` leaves the file as it is without curves.

`writer: "cadmpeg"` and the other formats refuse it.

## What is written

Lines, arcs, circles, ellipses and splines are written exactly, in both 2D and 3D sketches.
Construction curves, centre lines and points are left out. A curve that a sketch knows by its points
alone, such as some linked model edges, is written as a spline through those points. The reply's
`warnings` then name the sketch and the curve, and say how far the spline can be from the curve as
drawn.

A sketch with nothing to write is a warning beside bodies or other sketches. If it was asked for by
name, or if the file would then hold nothing, the export stops and writes no file.

## How a reader finds a sketch again

Each sketch is one named set. Its name is the sketch's, and each curve has the id it has in the
sketch, such as `l3`. A curve that is several pieces in the file has its id on each of them.

| | STEP | IGES |
|---|---|---|
| Set | `GEOMETRIC_CURVE_SET` | group (402 form 7) with a name property (406 form 15) |
| Line | `TRIMMED_CURVE` on a `LINE` | 110 |
| Arc | `TRIMMED_CURVE` on a `CIRCLE` | 100 with a transformation (124) |
| Circle | `CIRCLE` | 100 that ends where it starts |
| Ellipse, or a part of one | `ELLIPSE`, `TRIMMED_CURVE` on one | 104 form 1 |
| Spline | `B_SPLINE_CURVE_WITH_KNOTS`, rational if it has weights | 126 |

In STEP the sets of a product are in one `GEOMETRICALLY_BOUNDED_WIREFRAME_SHAPE_REPRESENTATION`, which
a `SHAPE_REPRESENTATION_RELATIONSHIP` links to the product's own `SHAPE_REPRESENTATION`. A STEP
assembly has a component's sketches once, in the component's product and coordinates, so they are at
each of its placements. If a sketch is hidden at only some of them, a warning says that the file has
it there too. The same goes for 3D curves of an older design that stay where they are when the
component moves: with the component placed more than once, the assembly has them at each placement,
and a warning says so. `"structure": "products"` writes them once.

A STEP file of chosen bodies, with `bodies` or with `visible_only` and a body hidden, keeps the
components too. There a sketch is only at the placements it is written at: beside the chosen bodies,
or at every placement of its component if it was asked for by name. Placements of one component that
hold other bodies or other curves are parts of their own, with the component's name. A 3D curve that
stays where it is when the component moves is at one placement only. If the file has no curves of the
sketch there, a warning says that the curve is left out.

A flat STEP file and an IGES file have no component tree. They hold a set for each placement, in the
coordinates of the whole design. The set at a component's first placement has the sketch's name, and
each other one also names its occurrence: `Rim line (Rim:2)`.

IGES names hold ASCII characters only: any other character is written as `_`, as in the names of
bodies. A number is added when another body or sketch already has that name in the file, and the
reply's warnings give the old and the new name.
