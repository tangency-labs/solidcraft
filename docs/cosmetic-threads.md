# Cosmetic thread display

Cosmetic markings are **always shown** in the viewport. There is no setting for them: the
**Preferences > Graphics > Cosmetic thread markings** checkbox was removed on 2026-12-14.
Preferences saved by an older version with `cosmetic_threads` still load and the key is
dropped; a `ui.prefs` request that still sends it is accepted, the key ignored (listed in the
reply's `ignored`) and the rest of the request applied. The markings are not a document
property or a geometry feature.

Tapped Hole and non-modeled Thread features now mark the threaded cylindrical wall with
original helical strokes that turn the way the thread does: a right-hand thread's strokes rise
as they turn anticlockwise seen from the end its axis points to, as a modelled right-hand thread
is cut, and a left-hand thread's turn the other way. A thread of both hands shows both, crossing.
So a thread reads as its own hand from every side, on a shaft and in a bore alike, and a body
mirrored with its thread (whose hand the mirror turns) shows the other hand. Plain holes remain
smooth. Both internal and external threads use the evaluated thread metadata, including partial
length and occurrence placement. This is schematic hatching, not a manufactured thread profile
or helical solid. There is one interleaved stroke per start of the thread, a band spacing apart
along the axis, and each rises the starts times the band spacing in a turn. Where the band
spacing is the pitch, that is the thread's own lead and slope. Where the density limit below
widens the band spacing, the lead and the slope grow with it. A thread of both hands draws two
families of strokes, so twice as many.

The strokes lie on the same triangles as the displayed surface, follow display refinement,
use the existing edge color and depth-tested line renderer, and are clipped by section planes.
Selection and hover still use the original faces and their normal highlight passes. No
geometry, volume, physical material, design format, or mesh-export data changes.

The shaded desktop/web viewport and its GPU/CPU model snapshots (`ui.render`)
draw the markings with the same generator. Ordinary headless engine scene helpers leave markings
off; callers can explicitly request them through `scene_with_thread_markings`, as
`solidcraft-cli snapshot --threads` and `threads: true` in a headless MCP `screenshot` do. In the app,
`threads: false` leaves them out of one `ui.render`. The marking needs no texture
file, compute shader or new graphics capability.
The wireframe viewport omits the marking. Transparent or faded bodies omit it because the
ordinary depth-tested line pass cannot represent their visibility correctly.

Pitch determines spacing until a bounded schematic density is reached (up to 32 bands).
Large threaded assemblies reduce the density target, down to four bands, before the hard
scene limits apply so repeated parts share the marking budget. Short regions may show fewer
bands. The count includes hidden thread metadata, so hiding parts does not increase density.
Strokes have a fixed subpixel output width, like the existing edge renderer; very small holes
may still require zooming in. A face must remain an analytic cylinder, coaxial with the stored
thread and within its diameter range. Removed/replaced or unsupported surfaces are not marked.
One shared scene budget bounds successful and unsuccessful work (500,000 inspection units,
65,536 strokes; 32,768 per body). Lazy face classification also charges face traversal. The
viewport caches the scene across ordinary camera moves; LOD refinement rebuilds it with a fresh
bounded budget. Very large models can therefore omit later markings. This is not a thread inspection or dimension
tool. There is no separate major-diameter entry circle. Physically modeled threads continue
to display their actual geometry and do not receive this cosmetic hatch.

The evaluated metadata records the target cylinder's actual radius and placed body name.
This prevents marking a later enlarged bore and keeps copied/rotated occurrences associated
with their own walls. It adds no saved feature field. Where round the wall a stroke starts can
change after arbitrary rotations because its seed direction uses world axes; the hand does not.

The marking is an original Rust construction using SolidCraft's existing line and material
conventions. It introduces no artwork, texture assets or dependencies.
