Cut a sharp outside corner off a solid with one flat face: the corner where three straight edges meet is taken away by the plane through the points you set along those edges, and a flat triangle takes its place.

#### Before you start

- You need a solid body with a convex corner where exactly three straight edges meet, like the corner of a block. The three faces around it must be flat.
- Vertex Chamfer has no dialog of its own yet. Run it from a script, the command line or an assistant, giving a point at each corner to cut. A point away from every corner is refused.
- To bevel a whole edge instead of one corner, use Chamfer.

#### Options

| Value | Meaning | Example or reason to choose it |
| --- | --- | --- |
| Vertices | A point at each corner to cut. Several corners can be cut in one feature. | The four top corners of a block. |
| Distance | How far along each edge from the corner the cut passes. With only this value, the cut is the same on all three edges. | 2 mm for a small, even corner break. |
| Distance 2 and Distance 3 | Unequal cuts. Distance goes along the edge leaving the corner most along X, Distance 2 along the one of the other two most along Y, and Distance 3 along the last, most along Z. Each one left out takes Distance. | 1 mm along X, 2 mm along Y and 3 mm along Z for a corner cut longer down the side than across the top. |
| Body | The body the corners are on. Left out, the body nearest the first point is used. | Name it when two bodies touch at the corner. |

#### Try it: cut the top corners of a block

1. Make a 40 mm × 30 mm × 10 mm block with one corner at the origin.
2. Run Vertex Chamfer with the corner at (40, 30, 10) and Distance 4 mm.
3. The corner is replaced by a flat triangle with sides through the points 4 mm along each edge. The block loses 4 × 4 × 4 / 6 ≈ 10.7 mm³.
4. To cut all four top corners, give the four points (0, 0, 10), (40, 0, 10), (0, 30, 10) and (40, 30, 10) in one feature.
5. To change its distance, update it in the parameters (or run `timeline.edit` from a script or assistant). Distance 1 mm, Distance 2 2 mm and Distance 3 3 mm on the same corner give a cut 1 mm along X, 2 mm along Y and 3 mm along Z, and take away 1 × 2 × 3 / 6 = 1 mm³.

#### Tips and common mistakes

- **Do** cut every corner of one size in a single Vertex Chamfer. It's one feature to change when the size changes.
- **Don't** pick a concave (inside) corner: the cut would take material from around the corner, not only the corner, so it is refused.
- **Don't** pick a corner with a curved edge or a curved face beside it, or one where more or fewer than three edges meet. Use Fillet or Chamfer on its edges instead.
- **Don't** set a distance as long as the edge it runs along, or longer: the cut must end before the edge's other end.
- **Don't** cut two corners at the ends of one edge with distances that reach each other along it: the two cuts would overlap, so they are refused. Make the distances smaller, so that together they stay shorter than the edge.
- **Do** pick the corners again when a size changes. The corners are kept as points, not as the edges that meet there: when a change of size moves a corner, run Vertex Chamfer again with the new points (or update `vertices` via `timeline.edit`), or the feature is refused with "no vertex at" that point.
- Each refusal names its reason and leaves the body as it was.

#### See also

{{#command solid.chamfer}} bevels a whole edge instead of one corner. {{#command solid.fillet}} rounds edges, including corners where three rounded edges meet.
