# Annotations a STEP file draws

How the requirements a STEP file holds as data are read is in [step-pmi.md](step-pmi.md). This page is about the ones it draws.

Most programs also write each annotation as a drawing: lines and filled triangles that look like the frame. Some files have only the drawing. SolidCraft never brings a drawing in as a tolerance, and never reads a value from its lines. With `pmi: true` the reply's `pmi.drawings` counts them: `drawn`, how many of those are `without_data`, and `place_only` for annotations the file gives a place but no drawing. Without `pmi`, an import only says so, in one warning, for a file whose saved views list the drawings beside the model's own shapes.

`annotation.graphics.list` says what each one is: its name, the kind the file gives it, the saved views that show it, the faces it points to, its plane, its size in mm, and the datum, dimension or tolerance record it draws, if the file has one. It reads the STEP text the design keeps, so it also works on designs imported earlier. An import from another format keeps no STEP text and has no drawings to list.

| Read | Not read yet, each named in `not_read` |
|---|---|
| `DRAUGHTING_CALLOUT`, and an annotation occurrence outside one that a view, a plane or a link holds (AP203 files too) | |
| `TESSELLATED_CURVE_SET`, `TRIANGULATED_SURFACE_SET`, `COMPLEX_TRIANGULATED_SURFACE_SET`, in sets placed by `REPOSITIONED_TESSELLATED_ITEM` | other tessellated items |
| `POLYLINE`, `CIRCLE`, `ELLIPSE` | trimmed curves, splines and other curves |
| `DRAUGHTING_MODEL_ITEM_ASSOCIATION` to a shape aspect, datum, dimension or tolerance | |

Limits for each file: 10,000 drawings, 1,000,000 points, 2,000,000 triangles, 32 sets inside each other and names of 1,000 characters. A drawing over a limit, with a wrong index or with a set that holds itself is left out and named; the part and the other drawings still come in.
