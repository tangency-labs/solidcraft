<!-- SPDX-License-Identifier: Apache-2.0 -->

# Mesh reduction: what the input may hold

Mesh reduction (`solidcore-faceted`, `mesh_reduce.rs`) works on a closed mesh: every edge is used by
exactly two triangles, once in each direction. This page records the input shapes it repairs before
it starts, and why.

## 1. A zero-area triangle that seals a split edge

A mesh may split one triangle's edge at a point without splitting the neighbour across it. The
neighbour then has one long edge where the other side has two short ones, and the mesh is closed
only because a zero-area triangle lies along that edge and pairs all three. Dropping the zero-area
triangles leaves those three edge uses without a partner, and reduction used to refuse such a mesh
("removing zero-area triangles would expose a boundary edge").

Reduction still drops the zero-area triangles first, so every mesh that reduced that way keeps its
result. Only when dropping them would expose a sealed edge does it cut the neighbour at the split
point instead. With a–b the split edge, m the point on it, (a, m, c) and (m, b, c) the two halves,
(a, b, m) the zero-area triangle and (b, a, d) the neighbour, the neighbour becomes (a, d, m) and
(d, b, m). Because m lies on a–b, the two pieces cover exactly the neighbour's area, so the mesh
keeps its shape, its volume and its triangle count, and every edge is again used once each way. Any
other zero-area triangle is still dropped, and two zero-area triangles that seal only each other's
long edge are still refused.

![The bottom face of a cube around the split edge a–b, before and after. Before: (a, m, c) uses a to m and (m, b, c) uses m to b, while the neighbour (b, a, d) uses b to a; the zero-area triangle (a, b, m) is the only partner of all three, using m to a, b to m and a to b. After: (b, a, d) is cut into (a, d, m) and (d, b, m); (a, d, m) uses m to a and (d, b, m) uses b to m, and the new edge is used d to m by one piece and m to d by the other.](mesh-reduce/sliver-edge-uses.svg)

*Figure 1. The edge uses along a–b. Left, the zero-area triangle (drawn widened) is the only partner
of three uses, so dropping it opens the mesh. Right, the neighbour is cut at m: each use along a–b
has a partner in one of the two pieces, and the new edge d–m is used once each way.*
