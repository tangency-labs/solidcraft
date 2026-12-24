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
or helical solid. There is one interleaved stroke per start of the thread, a pitch apart along
the axis, and each rises the starts times the pitch in a turn: the thread's own lead and slope,
however long the thread is. In a scene with too many turns for that (below) the strokes are
further apart, and the lead and the slope grow with the distance. A thread of both hands draws
two families of strokes, so twice as many.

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

**Every thread is marked, however many a design has.** The strokes are a pitch apart up to
16,384 turns of thread in the design (a turn of a "both hands" thread counts twice). With more,
every second turn is drawn on all threads alike, then every third, and so on. One thread draws
at most 4,096 turns (two metres at a pitch of half a millimetre). The count includes hidden
thread metadata and nothing of the view, so hiding a part, moving the camera or dragging a part
moves no stroke. A last limit of 2,097,152 segments a scene guards the memory; at the turns
above no ordinary mesh comes near it.

The limits come from measurements (2026-12-21, #36120). At Normal display quality a turn is
about 32 segments, one a facet. 512,000 segments add 1.6 ms to a frame on a GTX 1650, about
3 µs a thousand, and 16 MB to the scene. Before, the limits were 32 strokes a thread and
500,000 inspection steps a scene, and each thread went through all the triangles of its body: on
a plate with 100 tapped holes the steps ran out after 14.

A body's strokes take one pass over its triangles (`cad_geom::helix_hatch::hatch_mesh`). Each
face's surface is asked for once, its threads are found in an index by where their axes lie, and
each of its triangles is hatched for those threads only. The two triangles of a flat facet share
one segment a stroke.

Strokes have a fixed subpixel output width, like the existing edge renderer; very small holes
may still require zooming in. A body too small on screen for its edges to be drawn (under two
pixels) has no strokes either. A face must remain an analytic cylinder, coaxial with the stored
thread and of its radius. Removed/replaced or unsupported surfaces are not marked. The viewport
caches the scene across ordinary camera moves. This is not a thread inspection or dimension
tool. There is no separate major-diameter entry circle. Physically modeled threads continue
to display their actual geometry and do not receive this cosmetic hatch.

The evaluated metadata records the target cylinder's actual radius and placed body name.
This prevents marking a later enlarged bore and keeps copied/rotated occurrences associated
with their own walls. It adds no saved feature field. Where round the wall a stroke starts can
change after arbitrary rotations because its seed direction uses world axes; the hand does not.

The marking is an original Rust construction using SolidCraft's existing line and material
conventions. It introduces no artwork, texture assets or dependencies.
