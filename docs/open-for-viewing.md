# Opening a design for viewing

A design file keeps the evaluated model beside the timeline (`docs/design-container.md`): every
body of every step, each different shape once. Opening a design decodes all of them and keeps them
in memory, because an edit may need any.

`doc.open` with `for_viewing: true` decodes each shape once to check it and then keeps only its
stored bytes. On the Home page it is Open for Viewing in the menu of a recent design. Nothing opens
this way unless asked for.

## What is in memory

- The timeline, components, placements, names and sketches, as in any open design.
- For each shape its stored bytes and its counts (faces, edges, vertices, tolerance).
- The display of each shape shown, made from the stored bytes the first time it is drawn. The
  decoded geometry is let go afterwards. Placements of a part share one display, as always.

## What loads a part

Whatever reads a body's exact geometry loads that body, once, and it stays loaded: a measurement, a
section, an interference check, a projection, a joint, a feature that works on it. The bytes are
the ones a full open decodes, so faces, edges, their names and every number are the same. No
reference is ever taken from a display triangle.

`document.load_geometry` loads components (with what is placed inside them), bodies or everything
ahead of an edit. It also loads the bodies that the features of those parts read, and names them in
`dependencies`. In the window it is Load for Editing in a component's menu in the Browser.

`document.release_geometry` goes back to viewing: Back to Viewing in the menu of the top row. The
model is stored in memory as a save would write it, unsaved changes included, and taken back as an
open would take it. The design, the selection, the section, the camera and the undo steps stay. A
model that can't be stored (a body that does not come back as itself) stays loaded, and the error
says why.

`document.geometry` counts the shapes that are loaded and those that are not.

## When a design opens in full

A file without a model this version can take is evaluated, and so is held in full: one saved
without its model, by another version, or signed. The reply's `warnings` says so. Saving the design
once, or going back to viewing, helps.
