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

**The wall is shaded as grooves under the strokes** (#15912), so a thread reads as one on a part
of any colour. A picture of one groove, 64 x 1 pixels, repeats once a stroke distance on the
wall's own triangles: dark on the flank that faces down, light on the one that faces up. It is
drawn as a weld bead's texture is, so the face shader knows nothing of threads. The light is part
of the picture: it doesn't follow the camera, and the outline of the wall stays straight. The
picture is made in `solidcraft-viewport-gpu` (`view/thread_texture.rs`), its triangles by
`cad_geom::helix_hatch::cover_mesh`. The colours of an analysis get no grooves, and the CPU
rasterizer draws only the strokes.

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
above no ordinary mesh comes near it. The grooves have a limit of their own, 524,288 triangles a
scene, for about as much memory: a thread past it has only its strokes.

The limits come from measurements (2026-12-21, #36120). At Normal display quality a turn is
about 32 segments, one a facet. 512,000 segments add 1.6 ms to a frame on a GTX 1650, about
3 µs a thousand, and 16 MB to the scene. Before, the limits were 32 strokes a thread and
500,000 inspection steps a scene, and each thread went through all the triangles of its body: on
a plate with 100 tapped holes the steps ran out after 14.

A body's strokes take one pass over its triangles (`cad_geom::helix_hatch::hatch_mesh`). Each
face's surface is asked for once, its threads are found in an index by where their axes lie, and
each of its triangles is hatched for those threads only. The two triangles of a flat facet share
one segment a stroke.

Strokes are 0.85 pixels wide at every zoom, like the existing edge renderer's lines; very small
holes may still require zooming in. **They fade as they get small on the screen**, so a thread seen
from far away neither turns its shaft black nor switches off all at once (#40707). The line shader
(`hatch_fade` in `viewport.wgsl`) does this each frame, so zooming builds no scene again:

- By the distance between the strokes: in full from 4 pixels, then in proportion down to nothing
  at 0. Together they then cover about a fifth of the wall at any distance. A thread of both hands
  counts as half as far apart, and a scene drawn at every second turn as twice as far.
- By the diameter of the thread: in full from 10 pixels, down to nothing at 2. A body under two
  pixels on screen, whose edges aren't drawn, has no strokes either, and by then none shows.

The values were chosen by eye (2026-12-25), on shafts of M3 to M30, 64 studs of M3 x 100 and a plate
with 100 tapped holes. Full strength from 3 pixels left too much black. From 6 or 8 a shaft looks
brighter, but one has to zoom in to see that it has a thread. With the strokes gone at 0.5 pixels
apart instead of 0, a far thread looks like a plain shaft; the faint moiré left without that helps to
recognise it.

Only the 3D view fades the strokes. A `ui.render` picture draws them in full at every size.

The grooves fade in both, by their distance on the screen: in full from 4 pixels, gone at 1. Black
and white even out on one grey only, so a far groove would otherwise tint its part.

A face must remain an analytic cylinder, coaxial with the stored thread and of its radius. Removed/replaced or unsupported surfaces are not marked. The viewport
caches the scene across ordinary camera moves. This is not a thread inspection or dimension
tool. There is no separate major-diameter entry circle. Physically modeled threads continue
to display their actual geometry and do not receive this cosmetic hatch.

The evaluated metadata records the target cylinder's actual radius and placed body name.
This prevents marking a later enlarged bore and keeps copied/rotated occurrences associated
with their own walls. It adds no saved feature field. Where round the wall a stroke starts can
change after arbitrary rotations because its seed direction uses world axes; the hand does not.

The marking is an original Rust construction using SolidCraft's existing line and material
conventions. The picture of a groove is computed, so it introduces no artwork, texture assets or
dependencies.
