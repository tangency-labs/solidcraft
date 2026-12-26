# Annotations a STEP file draws

How the requirements a STEP file holds as data are read is in [step-pmi.md](step-pmi.md). This page is about the ones it draws.

Most programs also write each annotation as a drawing: lines and filled triangles that look like the frame. Some files have only the drawing. SolidCraft never brings a drawing in as a tolerance, and never reads a value from its lines. With `pmi: true` the reply's `pmi.drawings` counts them: `drawn`, how many of those are `without_data`, and `place_only` for annotations the file gives a place but no drawing. Without `pmi`, an import only says so, in one warning, for a file whose saved views list the drawings beside the model's own shapes.

`annotation.graphics.list` says what each one is: its name, the kind the file gives it, the saved views that show it, the faces it points to, its plane, its size in mm, and the datum, dimension or tolerance record it draws, if the file has one. It reads the STEP text the design keeps, so it also works on designs imported earlier. An import from another format keeps no STEP text and has no drawings to list.

## Showing them on the model

The Browser lists the drawings in the Annotations folder of the component the file came into: one row for each file, under it one for each saved view of the file, then those in no view. The eye of a file, a view or a drawing shows or hides it. Drawings start hidden. Showing them changes nothing in the design: there is no undo step, nothing is saved, and they are hidden again when the design is opened. The eye of the Annotations folder hides them with everything else in it.

A drawing has the size and the place the file gives it, and stands on its part: on every placement of the part in an assembly, moved and turned with it, and hidden with it. After Split Body it stands on the piece that has the face it points to, or else on the first one shown. A drawing of the assembly itself stands once, where the file has it, however often the assembly places the part it points to. A click on its row lights the faces it points to and draws it in the selection's colour. The faces are not selected, so Delete and the tools do not act on them.

A row without an eye cannot be shown. Its tooltip says why: the file gives the annotation only a place, or a file of several parts does not say which one it belongs to.

`annotation.graphics.visibility` does the same from a script: `visible`, and optionally `feature` (one import) with `view` (a saved view of the file) or `items` (the drawings' entity numbers, as `annotation.graphics.list` gives them). Without `feature` it shows or hides all drawings of all files.

The lines of a file are read when the first of its drawings is shown, beside the window. No more than 2,000,000 pieces of line and triangles are shown at once, counted at every place; past that the rest stay out, and the window says so.

## What is read

| Read | Not read yet, each named in `not_read` |
|---|---|
| `DRAUGHTING_CALLOUT`, and an annotation occurrence outside one that a view, a plane or a link holds (AP203 files too) | |
| `TESSELLATED_CURVE_SET`, `TRIANGULATED_SURFACE_SET`, `COMPLEX_TRIANGULATED_SURFACE_SET`, in sets placed by `REPOSITIONED_TESSELLATED_ITEM` | other tessellated items |
| `POLYLINE`, `CIRCLE`, `ELLIPSE` | trimmed curves, splines and other curves |
| `DRAUGHTING_MODEL_ITEM_ASSOCIATION` to a shape aspect, datum, dimension or tolerance | |

Limits for each file, each said in `not_read`:

- 10,000 drawings. The rest is not read, and one line says how many the file has.
- 1,000,000 points, 2,000,000 straight pieces of line and 2,000,000 triangles in all drawings together, and 32 sets inside each other. A drawing that passes one of these is left out and named; later ones that fit still come in.
- Names of 1,000 characters. A longer name is cut, and the drawing comes in.
- The work of reading: about 20,000,000 list entries. From the drawing that passes it on, all are left out; one line names that drawing and says how many follow it.
- 1,000 lines in `not_read`. One more line says how many are missing.

A drawing with a wrong index or with a set that holds itself is left out and named. The part always comes in.
