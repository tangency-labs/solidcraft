# Persistent naming

A fillet stores the edges it rounds, a sketch the face it sits on, a shell the faces it opens.
If those were face and edge *indices*, an upstream edit that adds a face would move the fillet
to another edge. SolidCraft stores **names**, and finds them again every time the timeline
evaluates.

## Why names follow the kernel's history

Names used to be worked out from geometry: sample points of each new face were looked up on the
faces of the feature's input, and the majority won; pieces of a split face were numbered by where
their centres lay. That guess is right most of the time, and wrong exactly when it matters: after
an upstream edit that splits, merges, mirrors or shrinks a face, points can land on a neighbour,
centres can swap order, and a fillet or a sketch quietly re-attaches to a different face. Nothing
tells the user, which is the worst thing a CAD tool can do.

The kernel now reports, for every operation, what each face and edge of its result came from
(`crates/kernel-solidcore/src/history.rs`: a face's origins and how it changed, an edge's origin edge or
the faces whose meeting made it). Names follow that history, so they are exact and deterministic,
and when a reference can no longer be found exactly the feature says so instead of guessing.

## How a body's faces are named

`crates/doc/src/lineage.rs` composes the histories of the kernel operations a feature runs (a
tool built from a sketch, cut from each target, the cut body split into lumps) into one
**lineage** over operands that can be named:

| Operand | Its faces are named |
|---|---|
| a body of the model before the feature | as they were |
| a moved copy of one (pattern, mirror) | `<name>@F<feature>.<instance>` |
| the cavity side of a shell grown outward | `F<feature>:inner(<name>)` |
| a body the feature built | by role: `F<feature>:side:<sketch curve>`, `start`/`top`/`bottom`/`end` caps, `+x`… box sides, `side` for a sphere’s surface, `face:<k>` imported faces and the faces of a Patch or a Boundary Surface by their place, `link:<digest>` faces of a linked design (see below) |
| a copied tool of a patterned feature | `F<feature>:<role>@F<pattern>.<instance>` |

`crates/doc/src/history_names.rs` names each face of the result from its origins: a kept or
trimmed face keeps its origin's name, a fillet or chamfer face is `F<feature>:blend(<edge>)` of the
edge it replaces, a shell's inner wall `F<feature>:inner(<face>)`. A side's sketch curve is the
curve the profile segment lies on exactly; nothing is sampled.

- **Pieces.** Faces that end up with one name are pieces of one face, and are told apart by the
  faces around them that the others lack: `F2:top#[F2:side:l4,F4:side:l4]` is the piece of the
  block's top bounded by its left wall and the slot's left wall. That survives the slot moving,
  growing or shrinking. Pieces nothing around them tells apart are numbered (`#1`, `#2`): by what
  they came from when that differs (the two halves of a circle's wall), else by where they lie,
  along the axis they spread furthest along, and then unverified. Once a feature refers to such a
  piece (a picked face or edge, a plane or construction reference, a sketch link, an Align frame),
  the feature that numbered it keeps that direction (`piece_axes`, with the way three flat faces of
  the body pointed, so it turns with the body), and the numbers stay when a dimension makes another
  axis the longest. The axis is chosen anew where the body has no two flat faces that are not
  parallel, where the numbers follow no single axis, and where all of those faces turned but not
  together. A shell's inner wall over a piece of a face that an earlier feature split names that
  piece inside its parentheses (`F3:inner(F2:top#[F4:side:l1])`), and is a piece of the wall over
  the whole face (`F3:inner(F2:top)`), as a piece of the wall split after the shell
  (`F3:inner(F2:top)#[F5:side:l1]`) is.
- **Merged faces.** A face made of several (a join flush with the body) takes the name of the face
  they are all pieces of, else the target's; it answers to the others' names too (aliases).
- **Pushed faces.** `solid.press_pull` of a flat face, or an Extrude from a face that joins or cuts the
  face's own body and starts on the face, buries or removes that face and leaves the extrude's far
  cap where the push took it. The cap keeps its own name (`F4:top`) and also answers to the pushed
  face's name (`F1:+x`) and to what that face answered to, as synonyms: a reference to the pushed
  face finds it moved, as after Offset Face. Only when the cap is one whole face of the result and
  no other face has the name or is another piece of the pushed face; an extrude with a start offset, to two sides, as a new body or as a
  thin wall pushes no face.
- **Edges** are named by the faces they separate, `<face A>|<face B>`, `~k` when several edges run
  between the same two faces (numbered by where they lie; a reference by such a number is
  reported when only geometry confirms it).
- **Lumps.** When a cut leaves a body in pieces, the whole is named first, so pieces of one face in
  different bodies are told apart, and the bodies (`Bar`, `Bar (1)`) are assigned in the order of
  their least face name, not the kernel's shell order (which an upstream edit can swap; see
  [Older designs](#older-designs)). A cut made since #29302 that first splits a single body gives
  the body's name to its largest piece, and keeps it on that piece afterwards (`name_kept_by`); a
  cut that first splits several bodies keeps the order of their faces. The cut knows that piece by
  the least face it made on it and, since #43524, also by the least face of the body that only that
  piece holds (a bar's end): the cut's faces are named after the curves of its profile, so after its
  outline is drawn anew only that face of the body still tells the piece. A Split Body made
  since #39553 gives the name to its largest piece in the same way, unless `keep_name_at` picks another or a whole
  solid cuts, whose inside keeps the name. A copy of a cut, a join or a split carries the record, with
  the ids and face names of the copied features. A cut or a join pasted without the feature that made
  the body chooses the largest piece anew.
- **Pieces of an Unstitch.** An Unstitch of a whole body makes a body of every face. Each piece has the
  name kept for its face (`Feature::pieces_by_face`, #46046), so it stays the same piece when a feature
  before the Unstitch is switched off, added or moved. The list keeps the pieces whose face is gone: they
  have their names when it is back, and until then a step on one says that the face it was made from is
  gone, cut into several or part of another. A face of its own that is not in the list gets a name no
  piece had. Faces that have only a number are counted among themselves, as every piece was before. The
  session stores the list with an edit, never when a design opens; a list that does not give the pieces
  the names stored in `body_names` was saved by a version that counts them, and is dropped.

Names are worked out lazily, on first request, and shared by a body's clones.

### Linked designs

A linked design (Insert Design) comes in as STEP text, which keeps no names: its faces would be
named by their place in the file (`face:<k>`), and adding a hole to the part can give that place to
another face. So when the link is made or updated, each face is matched to the face of the part it
was written from (the same geometry, so a point well inside one lies on the other) and the Import
feature keeps that face's name in the part (`Feature::link_faces`). The face is named
`F<import>:link:<digest>`, a digest of that name (which may hold anything: the part's feature
numbers and `@`, `|` mean something else in the assembly), and a piece keeps its qualifier with the
faces around it named the same way. A joint or other reference on a linked face therefore stays on
it across Update Links exactly as it would inside the part, and says so when the part no longer has
the face. Every linked face still answers to `face:<k>`, so references made before keep finding
their face by place; Update Links warns about joints that do.

A face the part names otherwise, though it is the same face in the same place (a feature of the
part deleted and made again as it was names its faces after its new number), is found under its new
name. For a name the design uses that no face of the body has or answers to any more, Update Links
looks on the same body for the one face that lies on the same surface, is bounded by the same edges
and covers a point inside the old face, facing the same way there (a face whose box does not meet
the old face's, or on another kind of surface, is turned away first); when there is exactly one,
and the body had no face of its name before, the design's features, named selections, drawings
and welds that name the old face take the new name (`Document::follow_renamed_linked_faces`). In a feature,
only what a copy of it would remap as a face or edge name changes, never a name a person gave a
feature, a body or anything else. A face that moved, grew, shrank or was split is not the same
face: what names it still says it is lost. Joints and sketches on a linked
face are found again by their own picks, on the same surface at the point picked; a sketch's
projection of the face it sits on takes the name its attachment then has.

A linked STEP file has no such names, so its faces stay `F<import>:face:<k>`. A new version of the
file may list the same faces in another order, so Update Links matches the faces of the two versions
by their exact geometry (one plane, cylinder or cone within the same edges; else one surface, and a
point inside one face lies on the other) and the Import
feature keeps the number each face goes by (`Feature::link_face_numbers`): `<k>` is the face's place
in the file only until the order changes. The numbers are saved with the digest of the file and are
ignored beside any other. A hollow that a surface model lists before the solid round it is named
`F<import>:within:<k>`; as the next version may list it elsewhere, each face of a body with kept
numbers answers to both forms. A body the new file renames is known by the faces it shares with the old
one, or by being the only one left. A face that is new gets a number no face had. A wall that
moved is found by its place, if the face there is new too, of the same kind and faces the same way,
or by being the only new face where one old face is not found;
the reply of Update Links names the features and joints on it. So it does for a face that no longer
borders one it bordered and that is still there, unless a new face (a round) lies between the two, and
for a feature on an edge whose two faces are still there but share no edge any more. Where the kernel can't measure the
faces of a body, they go by their place, and the reply names all that is on them. A face that is gone leaves its
features without it: they fail, and the reply says so.

### Where there is no history

A body made by an operation that does not report history yet (some kernel paths return none; see
the kernel's handoff lists, and the doc features that do not compose it yet: sheet metal, plastic
and most surface features, emboss, rib, replace face, the faceted thread cut), or a face whose role
is not known exactly (a loft's sides, a coil's or pipe's generated profile, a hole's tool), is
named the old way, from geometry, and its names are marked **unverified** (`model.faces` reports
`exact: false`). A reference that resolves through an unverified name while its stored point no
longer lies on the face says so: `face ... was found by geometry, not exact history; check it`.
The feature on which a solid loses its history says so too, on its own row in the timeline
(`note_history_lost` in `crates/doc/src/eval.rs`); surface bodies are left out, as most surface
features never report one.
Where the feature's history names its other faces, such a face is named after the faces it lies
on of the bodies the feature made it from (the body it changes, its targets and tools, also
those its history does not hold: a body a Split Body cuts with or a Solid Sweep carries, and the
plates of a Tab Slot), never
after another body that stands in the same place: a body built the same way as another there
would take that body's names, and lose the references on them when that body is deleted. Builds
before named it after any body it lay on, so it also answers to the name it had then while that
body is there (`FaceInfo::lent`), and so do a blend of one of its edges and a shell's inner wall
over it, written with that name: a reference a design saved then holds still finds its face.
A Boundary Surface through a curve network saved before it named its face from history
(`Feature::network_face_history`) still names it from geometry: after the face of another body it
lies on, where it lies on one, as later features' stored names mean. A Stitch from a design saved
before #40540 (format 105 or older) is marked `Feature::geometry_face_names` as the design is read
and names its faces from geometry, preserving the spatial tie order of multi-profile patches and
positional `F<stitch>:face:<k>` names; Stitches in format 107 and newer stay unmarked and keep
exact face history.

## How a reference finds its face again

`crates/doc/src/name_lookup.rs`, in order:

1. the face with that name, or with that name as one of its own (a face made from several roles, a
   pushed face);
2. the one piece that is left of it, or the named piece, which the faces listed in its name still
   bound;
3. where the very face is on several bodies (a body and its copies), the one the reference's point
   lies on;
4. for a sphere face numbered in an older boolean result, the one side of that sphere under the
   saved point. The same rule applies to an old edge or vertex pick that names that face.
   A missing or ambiguous pick leaves the reference unresolved.
5. nothing: the feature fails and asks for the face to be picked again (`DocError::Reselect`).

A face that was split into several pieces on one body finds nothing: the reference's point doesn't
choose between them. The exception is a feature saved before a pattern's or mirror's copy could split
a face (`Feature::plain_face_names`): its name still means the one piece the point lies on. A face
that was merged into another finds nothing either, as the other has the name only as an alias; when
the two part again, the reference finds its face.

An edge name is found as the edge between the two faces it names, each found as above: when
exactly one edge runs between them it is that edge, even after a split of one of its faces. Where
one of the faces is gone, or has other faces around it now, the rest of the name and the
reference's point can still find the edge (`renamed_edge`, `resuffixed_edge`). Otherwise the
feature asks for it again.

Some features can follow a change that this refuses:

- **Fillet, Chamfer and Dogbone.** An edge that was split is all its pieces, when they join end to
  end in one chain and no other edge runs between the two faces (`recover_split_edge`). A numbered
  name (`~k`) is not followed so, and a closed chain only while the point lies on it, or when its
  walls are the [new pieces of a projected edge](#walls-made-from-a-projected-edge). Where the
  two faces are still there but no longer meet, the nearest straight edge that runs the same way,
  between one of them and another face of the same feature, takes the edge's place, if it is within
  a quarter of the body's size (`successor_edge`). An edge whose maker is suppressed is skipped
  while the feature has others. The feature warns of each.
- **Offset Faces** that picked every piece of a split face keeps the face's own name, and follows
  it to whatever pieces it has (`whole_split_face_points`).
- **Delete Face** takes the one face its point lies on, with a note (`deleted_face_at_point`).
- **A sketch attached to a face by its history name** takes every piece of the face while they lie in
  one plane, or the face it was merged into (`lineage_face_indices`; see `docs/face-attachments.md`).
- **A sketch without an attachment** whose face has another name now stays where it is, with a note,
  when its point still lies on a flat face in exactly the same plane (`face_plane`).

A face that only says where a surface lies (an extrude's From or To, a hole's start) may be split
without a word: the piece under the point stands for it (`locate_level_face_on_body`). Names that
older versions saved differently have recoveries of their own (`recover_…`), each with its own
conditions.

A sketch's link to a projected edge (`sketch.project {ref: {edge: [x, y, z]}}`, and Intersect and
Include 3D Geometry of an edge) keeps the edge's name beside its point. The link is that edge
wherever a change takes it. An edge along faces a join merged from two features' coplanar faces is
named after the first feature's faces. When an edit parts the faces again (a taper on one of
them), the name finds the first feature's piece of the edge, and the link keeps it. Where the
link's point lies on the other feature's piece then, the sketch says that the edge is no longer
where it was picked and names the edge the point lies on. A projected face, and the face a
sketch or a plane is placed on, do the same.

When no edge has the name any more, or the edge was split into several pieces, the link is lost and
keeps its last geometry, as it does for a face: it does not take whichever edge is nearest now. Two
cases of Project differ. Where the pieces of a split edge still project to one curve, the link keeps
that curve (`resolve_split_edge`). Where the edge now lies inside a face its feature builds whole, the
link is lost but the sketch still builds, with a warning (`edge_inside_whole_face`). Otherwise the sketch
fails, naming every such link by its source and curves (`DocError::LostProjections`), never by
the persistent name. `Model::failed_sketch_shown` builds it with those links marked lost, for
its editor, Redefine Sketch Plane's check that they are its only failure and the viewport; no
feature builds from it. A link saved without a name, by a build that kept only the point, is
found by the edge nearest its point, as it always was, and takes that edge's name when its
sketch is next edited.

A Sweep, Surface Sweep or Pipe along the edges of a body (`path_body`, `path_edges`) keeps the name
of each edge in the feature's `edge_names`, as a blend does, and finds the edge by it
(`name_lookup::locate_projected_edge`) before it reads the point: an edge an earlier feature moved by
more than a pick reaches is still the edge the path follows (#35212). A name that finds no edge
leaves the point to find it, and a path saved without names reads its points as it always did.

Features pasted together (`timeline.paste`) keep the names of their face and edge picks where the
copy has those faces: on a body the pasted features made on their own, every face of it named
after them alone (`named_on_copied_bodies`, read as they are copied). Each name is pointed at the
copies (`copied_topology`), so the copy follows its own face through a later change, as its
original follows its. A pick on a body something left behind made or changed keeps no name: the
copy finds it by its point, where the paste put it. A cylinder Emboss, which finds its face by name
alone, keeps its name in any case.

A command that takes a face as a point can be given a name `model.faces` lists instead
(`face.delete`, `solid.shell`, `solid.draft`, `solid.offset_face`, `solid.transform_face`, `solid.split_face`, the `faces`
of `solid.replace_face`, the `face` of `sheet.convert`). It is found with the same lookup
(`naming::locate_one`: the face with that name, or the one face answering to it, on the given
body or any body; a name that finds several faces is refused). The command takes a point on that
face (`naming::named_face_point`: the incentre of the face's roomiest triangle, moved onto the
surface of a plane, cylinder, cone, sphere or torus), which the feature stores like a picked one,
with the name it then gets as before. Nothing new is stored in the design. `model.faces` lists
that point for every face.

### Walls made from a projected edge

A sketch curve holds at most 500 points, so a long projected edge (the outline a round leaves on a
face) is held in pieces, cut where the points run out. When the edge moves, its pieces are laid out
anew under ids of their own, as many as before or not. The sketch then records which curves took the
place of which (`Sketch::earlier_curves`; all pieces of an edge carry its exact name in the link's
`curve_edges`). A side built from a new curve keeps the names it would have had from the ones that
are gone as earlier names (`FaceInfo::earlier`), and so do the rounds on it and the inside of a shell
along it. The new ids stay the names, so a reference saved after the move is found as well.

- One side that took the place alone is the face the earlier name named.
- One of several is a piece of it: an edge saved on such a side is all the edges they have now, and
  a single one left is reported as found by geometry.
- A fillet or chamfer without its tangent chain is on the picked piece alone, which no new piece is:
  it asks for its edge again.

Lofted sides, and pieces of a face told apart by such a side (`F2:top#[F6:side:s1]`), keep no earlier
names, and one of several edges along such a side (`F6:side:s1|F6:top~1`) is not found by one.

### Profiles picked by their curves

A profile picked by a point or an index is stored by the curve ids of its outer loop
(`ProfileSel::Curves`), so it follows dimension and parameter edits exactly. Editing the outline
itself can leave no profile bounded by exactly those curves; the feature then falls back to the
best match and warns, instead of failing and taking its body and everything after it along
(`profile_refs::fallback_loop`):

1. all the stored curves are still there and still close a loop on their own, but another curve
   now cuts the region: the pieces inside that loop that touch it, which together are the region
   that was picked (islands inside stay holes);
2. otherwise the profile whose outer loop shares the most of the stored curves, at least half of
   them (a side deleted and drawn again, a notch trimmed in); a tie goes to the one with the
   fewest curves the loop did not have, and a tie left after that is an error, as is a loop
   that matches nothing.

A line, arc or circle listed twice (the pieces a circle was cut into when the pick was saved) is
one curve to a pick, so a line that ends on a circle and gives it more arcs changes nothing; the
outputs of an analytic offset take step 1 only, never step 2 (#9368). Loops of free-form offset
curves, loops with a free curve and an analytic offset's output, and graph-span multisets of free
curves keep their exact meaning. The one exception is a multiset whose other spans all still match
one profile exactly and that lost only free curves it named once, which are still drawn (not
offset outputs) with an end on that profile's loop: a hairline spline piece the profile search no
longer puts in the loop (#25597). It falls back to that profile, with a note. A pick of a region
with a free curve (a conic, an ellipse, a spline) and no offset output is saved with one curve ID
per span only where the span counts are what tells the region from another bounded by the same
curves; else it names each curve once, so a parameter that changes how many spans a free curve is
flattened into keeps the pick, and the pick falls back as a loop of lines, arcs and circles does. A pick saved span by span whose curves
each make one stretch of its loop, three curves or more, is still found after such a change: by
the order of those curves round the loop, when exactly one profile has that order (also a loop
with an offset's output, which only older versions saved span by span). The region
across a free curve, bounded by the same curves the other way round, never stands for it. Any
other free-curve pick saved span by span (as older versions saved them) keeps its exact meaning:
after such a change it is an error until the profile is picked again. Commands still check a pick with the exact rule, so a curve list that names no profile is
refused when given.
A sketch on such an extrude's cap falls back the same way: its certificate names the loop, and
the cap of the same solid extrude at the same end, from the same sketch and on the same body,
that shares the most (at least half) of its curves stands for it, unless the exact cap is still
on another body (`Document::anchored_face_indices`).

When a face moves off its reference's point, most features take a point of the face near the old
one. A hole placed by a position on a face is the exception: its position is a place, not a pick.
The hole follows its face along its own axis, so it
moves with the face when the face moves, and when the face no longer reaches the position it stays
where it was placed and the feature says so, instead of sliding to the face's edge and drilling
half a hole there. (Holes at sketch points follow their sketch.)

## Older designs

Designs saved before format 14 stored names worked out from geometry, and a few of them name a
face that history names differently (a tube's outer wall was named after the sketch curve nearest
its centre, its inner circle). Migrating such a design marks those names (`?F2:top#2`), and a
marked name finds no face or edge: the feature that uses it fails and asks for its reference to be
picked again, which stores the exact name. Only Delete Face can go on without that, with the one face
its saved point lies on.

Their features also keep naming the pieces they split a body into in the kernel's shell order
(`Feature::shell_piece_order`, set by the migration): the body names stored after them (fillet and
chamfer bodies, targets, participants, materials, appearances, joints) mean the pieces in that
order. Features added later name their pieces after their faces.

## Not done yet

- Certificates (`FaceSource`, the strict attachment identities behind sketches on faces and
  configured face styles) still travel only where the kernel's planar-source mapping keeps them;
  carrying them through `History::face_sources` would let a certified attachment follow a face a
  later join reshapes, which today is refused on purpose.
- Operations without history, listed above, keep the unverified geometric names.
