//! A mesh body of a Mesh Import feature can save a `placement`: a rotation and move that puts its
//! triangles where the body stands, the triangles being those of the body it is a copy of. A
//! design linked as one component keeps each placed copy of a mesh body of its design this way,
//! so the copies name the same triangles and the design file holds them once (#24539). An older
//! design has no placements, and each copy holds triangles of its own, where it stands, as before.
//! The last release opens a design that has them with its notice that a newer SolidCraft saved it,
//! shows every copy where the body it copies stands, and puts the placements back when it saves.
