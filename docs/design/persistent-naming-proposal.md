# Persistent naming: what a second implementation suggests

Status: the plan of record for persistent naming (#7990). Related: #4341, #5198, #5308, #5857,
#5858, #5860, #5861, #23, #43476.

This note comes from building persistent naming for Form Studio, a T-spline modeling tool with its
own feature timeline, rollback marker, suppression, and editing of earlier features. Its kernel is
a control mesh, not a B-rep, so its entities are the vertices, edges and faces of a cage. A
feature's picks still have to survive the same upstream edits SolidCraft's do.

Form Studio is LGPL-2.1. Rule 2 of CONTRIBUTING.md says not to read it, so this note links none of
its code and contains none of it. What follows is method and measured results, written by the
code's author and offered under MIT OR Apache-2.0. No commercial CAD was driven or read for that part.
The rule below came later, and changes 1 and 3 to 6 were revised to match it. What changes 1 to 5 say
SolidCraft does today was brought up to date on 2026-12-31 (see the end).

## What SolidCraft already gets right

The hard parts are done. Names follow the history each kernel operation reports (#136), not
sampled geometry. Faces are named by their role in the feature that made them (`F2:side:l4`).
Pieces are told apart by the faces around them, a merged face keeps its old names, and a feature
asks again when a reference is gone, merged or split, instead of guessing. Form Studio follows the
same naming rules.

The failures still open sit in three places: what happens when a name is gone, how a name is
written down, and where an ordinal comes from. One rule sits under all of it. Six changes follow,
the most harmful failure first.

## The rule: what was picked is the identity

A tool that makes one thing per pick names everything it makes by that pick (#43476). The pick's
number in the list is never part of a name.

- **The pick goes into the name.** The picked point, line, outline, edge or face stands in front of
  the role: `F3:point:b:bore:side:0`. Hole does this since #21485 with `with_part_prefix`
  (`crates/doc/src/lineage.rs`), and any tool that loops over picks can call it.
- **It's needed where a step can't see its source.** The side of an extrude already carries its
  sketch curve, and a fillet its edge. A step that builds a tool body of its own carries nothing
  unless it's told: the body of a hole, a tab, an emboss.
- **With nothing picked, the name comes from the definition.** A grid copy is its column and row,
  so a new row leaves every other copy's name alone, and the design saves no history of the grid.
- **A clicked spot isn't a name.** Its coordinates say where the cursor was, not what was picked. How
  a tool places something by a click is a question of its own (#43548) and isn't settled here.
- **A choice is saved once.** A side or a direction is stored with the feature and never worked out
  again from the result.
- **If a name finds nothing, or several where one is needed, the app says so and asks.**

Tried in 0.76.0: something is built on the middle one of three, then one edit is made.

| Tool | Name | After the edit |
|---|---|---|
| Hole, first point deleted | `F3:point:b:bore` | the chamfer stays on b |
| Tab, first outline deleted | `F4:face:8` | the flange moves to the last tab, no message |
| Rectangular Pattern, a row added | `F1:+z@F2.5` | the round moves from row 3 to row 2, no message (#39109) |

## 1. When a name is gone, fall back by lineage, never by geometry alone

SolidCraft follows most of this rule now. A feature whose stored name finds nothing, or several
pieces, stops and asks for the reference again (`DocError::Reselect`, since #11351), but for the cases
below and in change 5. A sketch's link
to a projected edge whose name is gone "keeps its last geometry ... it does not take whichever edge
is nearest now" (`docs/book/src/dev/naming.md`).

When this note was written, a blend whose edge name was gone took the edge at the picked point, or
the body with the nearest edge. That put a fillet on an edge of an unrelated body (#4341: suppress
Extrude1, or move Sketch1 500 mm, and Chamfer1 landed on Body2). A named edge no longer does that:
`named_body` (`crates/doc/src/eval.rs`) doesn't choose a body by distance, and
`suppressing_or_deleting_target_body_never_jumps_blend_to_another_body` tests it.

Where an edge lies still decides for a blend, mainly in three cases:

- **Both faces are there, but no longer meet.** It takes the nearest straight edge that runs the same
  way, between one of them and another face of the same feature, within a quarter of the body's size
  (`successor_edge` in `crates/doc/src/name_lookup.rs`). The feature warns.
- **One face is gone, from a feature still on the body.** It takes the edge under the stored point, if
  that edge bounds the other face (`renamed_edge`). The feature says nothing.
- **The edge was saved without a name.** Its point finds it (`resolve_edges` in `eval.rs`). On a known
  body, a clearly nearest edge up to a quarter of the body's diagonal away will do, with a warning.

Names that older versions wrote differently have recoveries of their own (`recover_…` in
`name_lookup.rs`), and many of those use the point too.

Two parts of the steps below are missing. There is no lineage step (step 3), and one lost named edge
stops the whole blend, where step 4 lets its other picks apply.

A stored reference resolves with the first of these four steps that finds something:

1. **Exact.** The entity with that name.
2. **Pieces.** The name is gone because an earlier feature split the entity. The result is every
   live piece its history leads to, including pieces that were split again (see change 5).
3. **Lineage.** Nothing was split from it, but its maker rebuilt it differently, for example
   a subdivision changed from 2 × 2 to 3 × 3. A candidate must come from the same feature and
   have the same role and share an origin with the stored reference. Exactly one candidate is taken,
   and the feature says so. Several are a question for the user. (Form Studio scores the candidates
   and breaks ties by distance. SolidCraft should do neither.)
4. **Lost.** No candidate. The pick resolves to nothing, the feature says so, and its other picks
   still apply. A feature with every pick lost is in error, and the document passes through it
   unchanged.

What step 3 leaves out matters most: no entity made by another feature can stand in, however close
it is. In SolidCraft terms, a stored reference keeps one level of what its name was made from
(feature, the pick, role, the names of its origins). After the name is lost, the lookup searches the
rebuilt faces that feature made. It doesn't search space. Change 3 describes where that recipe is
kept.

The stored point is for the click itself, and for showing the user where a lost pick was. It never
finds an entity, also not as a tie-break. The one exception is a reference saved without a name: its
point finds it once, when the design is opened (see "Designs that are already saved"). Freezing a lost
reference at its last geometry, as sketches already do, is fine, because nothing new gets picked.

**Measured in Form Studio,** before names existed, when picks were raw indices (2026-10-05, 3
scripted histories, 18 features):

| Test | Result |
|---|---|
| Replay from the start | byte-identical to every recorded state |
| Edit earlier features' numbers, topology unchanged | all 33 later features on the same entities |
| Insert a subdivision upstream | of 60 later features: 0 kept exactly, 19 kept by position, 25 refused, 16 ran on a different entity with no error |

The 16 silent wrong results came from indices that now pointed at other entities. An index, like a
picked point, records where something was, not what it was. After names were built, six rebuild
tests pin the rules down. All six pass today:

- An unchanged rebuild finds every pick exactly.
- A subdivision inserted before a move of the face it splits: the move takes every piece.
- A feature inserted elsewhere leaves every later name unchanged.
- Deleting the feature that made a picked face leaves the later feature in error, with the
  document passing through it.
- A subdivision changed from 2 × 2 to 3 × 3: a move of its corner piece moves the new corner piece.
- A loop inserted before a crease of the edge it cuts: both halves are creased.

We have not re-run the 60-feature insert test since names were built.

## 2. A suppressed maker is not a lost reference

When the feature that made a referenced face or edge is suppressed, or sits past the rollback
marker, the reference isn't lost. It is waiting. Form Studio reads the maker from the feature id
in the stored recipe:

- **Maker suppressed.** The pick stays on the dependent feature and is shown as suppressed. That
  feature is not in error, and nothing is re-pointed. Unsuppress the maker and the pick resolves
  exactly again.
- **Maker deleted.** The pick is shown as missing. The user can clear missing references or pick
  again.

Neither case falls back to geometry. SolidCraft names already start with their maker (`F2:...`),
so it can tell these cases apart with no new data.

Fillet, Chamfer and Dogbone do this now (`suppressed_edge_makers` in `crates/doc/src/eval.rs`): they
skip the picks whose maker is suppressed, with a warning, and find them again when it is back. That
was #4341's first repro (suppress Extrude1). One thing differs from the rule: a fillet or chamfer
with no other pick left is in error ("nothing to blend: `Extrude1` is suppressed"). So is a Dogbone
with no corner left to relieve, or whose own body is missing because its maker is suppressed; there it
only says that the body is unknown. Features that keep the names of faces don't tell the two cases
apart yet, and ask for the face again.

## 3. Store a name as data, and keep the text for people

The text form had two problems: where a nested name's suffix belongs (#5857), and an id that
contains `|` (#5858). Both are closed. A name inside a name is written in parentheses now
(`F5:blend(A|B)`), as #5861 planned. One hazard is left for names saved in the older form
(`F5:blend:A|B`), read from source and not run. There, `later_suffixes`
(`crates/doc/src/persistent_name/parser.rs`) decides which face a piece qualifier belongs to by
comparing feature numbers (`*f > feature`). Feature
numbers follow creation order (`Document::next_id`), and `timeline.reorder` moves a feature
without renumbering it. After a reorder, the same text can therefore be read the other way.

Form Studio never parses a name. This would take two steps here, each useful on its own:

1. **Save `FaceName` and `EdgeName` as structured values, not text.** `persistent_name.rs`
   already reads names into a tree; the design file would keep that tree instead of a string. A
   tree has no ambiguous suffix (#5857), a curve id is a field and can hold `|` (#5858), and no
   rule has to compare feature numbers. #5861's migration then happens once: read old text with
   today's rules and write the tree. The parenthesized text becomes the display form for
   `model.faces`, MCP and messages. A command given that text looks it up in the live model, and
   nothing parses text back into an identity.
2. **Make every name one level deep.** In Form Studio, each entity's name is a fixed-length token
   derived from a one-level recipe: feature, kind, role, origins (the tokens of its parents) and an
   ordinal. In SolidCraft the pick takes the ordinal's place. The recipe stays in the body's name
   table while the entity lives. A stored reference keeps the token, the recipe and the picked
   point. Depth lives in the table: a piece of a piece of a blend is a chain of one-level records.
   A stored reference is then the same size however deep its history is. Today it isn't: since #5860
   a piece's name no longer repeats the qualifiers of the pieces before it, but the name of a blend
   still holds the whole names of both faces beside the edge it rounds. The recipe is also the data
   change 1's lineage step needs.

Form Studio uses a 53-bit hash and redraws on a collision within a mesh. A Rust version needs a
hash whose output is fixed across platforms and releases (not `std`'s `DefaultHasher`), and 64
bits or more.

## 4. No ordinals

In #5198 the same design named a face `F3:bottom#1` on one kernel and `F3:bottom#2` on the other,
so the reference picked the other cap: the `#k` that breaks a remaining tie followed the kernel's face
order. Since #3902 it follows where the pieces lie (`qualify_at` in
`crates/doc/src/history_names.rs`), and only features saved before then keep the kernel's order
(`kernel_piece_order`). Since #38805 the direction the numbers run in is kept once a feature refers to
such a piece (`piece_axes`), so a changed dimension no longer turns it. A place still isn't an identity:
pieces that change places along that direction change numbers. Nor is counting in the feature's own
order enough: when an earlier one goes away, the number moves to the next. Three rules replace it:

- **No two faces of one feature share a pick, a role and origins.** When two do, the role table is
  too coarse. An extrude's two caps are `start` and `end`, whichever way it points.
- **Pieces are told apart by what bounds them.** The two halves of a wall cut by a slot are the one
  beside this neighbor and the one beside that neighbor.
- **A seam isn't a boundary.** Where the kernel splits a closed curve's wall at a seam, the user sees
  one face, so its pieces share one name and a pick takes them all.

Two pieces that still can't be told apart are a question for the user, never a number.

This note first asked for a gate that builds each design in the naming tests on both kernels and
compares every name. The switch it was written for (#3992, #4012) is done, and that old kernel is gone.
The move to scx (#42580) needs such a comparison again.

## 5. A split pick resolves to all its pieces

When a named face or edge was split, SolidCraft mostly asks for it again. The stored point doesn't
choose between the pieces of one face (`locate_in` in `crates/doc/src/name_lookup.rs`), with two
exceptions. A face that only says where a surface lies, such as an extrude's From or To or a hole's
start, goes on with the piece at the point, or the nearest one when the pieces lie in one plane
(`locate_level_face_on_body`). So does a name some older designs saved, with the piece the point lies
on (`Feature::plain_face_names`). Three kinds of
reference take every piece already: a blend's, when the pieces of its edge join end to end in one
chain (`recover_split_edge`); an Offset Faces list that picked every piece of the face
(`whole_split_face_points`); and an attached sketch's, while the pieces lie in one plane
(`lineage_face_indices` in `crates/doc/src/config_certificates.rs`). Form Studio always takes every
piece. The user picked the whole entity, and after a split the whole entity is its pieces:

- A fillet on an edge that an upstream slot now interrupts should round both remaining runs. Today it
  asks, because the runs don't join.
- A shell that opened a face should open both halves. Today it asks.

A consumer that needs exactly one entity, such as a sketch plane or a joint, asks which piece, and
saves that piece's name.

This changes what some saved designs rebuild to, so it raises the `Changes a default` question
(see Questions below).

## 6. A body's identity is what made it, not its name or its place

In #5308, references to a body use its display name. The name should be a label, and the identity
should follow the rule above:

- **A body is its feature and what it was made from:** the outline of an extrude, the source body and
  the place in the pattern of a copy, the solid's own name in an imported file. It's never the body's
  place in the feature's list.
- **A body changed in place keeps its identity,** as after a cut, a join or a fillet.
- **Every piece of a split body is the original, and has an identity of its own.** A step made on the
  whole takes every piece (change 5). A step made on one piece keeps that piece.
- **If that doesn't settle it, the app asks.**

A piece's identity is saved with the step that split the body:

- **What it holds:** the whole body it came from, the split, and the original's faces that only this
  piece still has. Another piece coming or going doesn't change that.
- **Where faces can't tell two pieces apart,** as with the halves of a ball, it's the side of the
  cutting face. That side is saved with the piece, and turning the cut round carries it along.
- **Name, color and material** start as the whole's. Changed on a piece, they belong to that piece. The
  whole keeps its own, so undoing or suppressing the split brings it back as it was.
- **When the split no longer divides the body,** a step made on a piece takes the whole, and says so.
- **A place that takes only one body,** such as a part in another design, asks once when its body has
  been split, and saves the piece chosen.

A short number can stand for the identity in files and messages. It's saved beside what it stands for
and never given out again, also not after an undo.

Tried in 0.76.0: one Extrude of three outlines makes three bodies, and the middle one is painted.
After the first outline is deleted, the paint is on the last body, with no message, because `Body2`
means the second in the list.

Splits in 0.76.0 go wrong in both ways, also with no message:

| Edit | What happens |
|---|---|
| A block is moved, then a split is added before the move | one half moves, the other stays behind |
| The small half is called Finger, then the cutting plane is turned round | the big half is called Finger |
| Three legs are cut off a comb, `Body1 (2)` is moved, then the leg that is `Body1 (1)` is deleted | the leg that was `Body1 (3)` moves |

The legs are numbered by their line ids, so where the outline was started decides which leg is `(1)`. The
last row holds in all six orders.

A cut or a split gives the name to the largest piece the first time (#29302, #39553). That's a fair
label for the browser. It can't be the identity: later steps then follow the label to one piece.

## Measuring it

Classify every reference resolution the engine performs: exact, merged, pieces, lineage,
geometry only, or lost. "Geometry only" is the class that can be silently wrong. Count it in the
naming tests (`crates/engine/tests/unit/naming_history_tests.rs`, from #23) and in the action-matrix
corpus, and ratchet it down to zero for references that have a name. The count changes no
behavior, so it can land first and show what each later change buys.

Two more tests hold the rule. No tool gives a face only a number (`face:<k>`). And in every tool that
takes several picks, build on the second, remove the first, and check that nothing moved.

## Designs that are already saved

New names are for new steps. A saved design opens with the result it was saved with, and keeps it until
something in it is edited. When it's opened, each old reference is looked up once in the old way, on
the unchanged design, and what it finds is saved under its new name. After that the old way isn't used
again.

- **A pick saved without a name (step 3).** Its point finds it that once, as today, and it takes the
  name of what was found. If that name is lost later, the app asks.
- **Names such as `F4:face:8` and `F1:+z@F2.5` (step 5).** They're read as written that once, then
  saved as the pick they came from. No tool writes them any more.
- **Bodies saved by their display name, such as `Body2` (step 6).** The body with that name in the
  opened design is the one meant, and its identity is saved. A step that acts on the largest piece of
  a split body stays on that piece. Only a step made or picked again on the whole takes every piece.
- **A step that is suppressed or rolled back** can't be looked up yet. It keeps its old reference until
  it's built again, and is looked up then.

## Order of work

Each step is a small PR on one topic:

1. Classify and count resolutions. No behavior change.
2. Suppressed versus missing (change 2). Done for blends; open for face references.
3. Lineage fallback for blend edges, then for face references (change 1). Named blend edges no longer
   jump to another body (#4341), but the lineage step itself is open.
4. Structured names (change 3). #5861's step 2, the parentheses, came first.
5. The pick in every tool's names, and no ordinals (the rule and change 4; #43476, #39109, #5198).
6. Body identity, and a pick on something that was split taking every piece (changes 5 and 6; #5308;
   question 3). It can start before the others, with the face names there are.

Steps 3 to 6 save something new in a design, or read a saved name in a new way, so each adds a file
under `crates/doc/src/format/pending/`. Steps 3, 5 and 6 change what a saved design rebuilds to after
an edit, not what it opens with.

## Questions for maintainers

1. A named reference that is lost already stops its feature. Should the cases where a blend still finds
   an edge by where it lies (change 1) stop too? In a saved design that can only happen after an edit.
2. Settled: should names be saved as structured values before #5861's step 2, or instead of it? Step 2
   came first.
3. Should a split pick resolve to all its pieces by default?

## Background

- J. Kripac, "A mechanism for persistently naming topological entities in history-based
  parametric solid models", *Computer-Aided Design* 29(2), 1997.
- V. Capoyleas, X. Chen, C. M. Hoffmann, "Generic naming in generative, constraint-based design",
  *Computer-Aided Design* 28(1), 1996.
- D. Marcheix, G. Pierra, "A survey of the persistent naming problem", *Proceedings of the
  Seventh ACM Symposium on Solid Modeling and Applications*, 2002.

## What was read and what was run

SolidCraft was read at 49c0faa (2026-10-28 UTC). It was not built or run, so the mechanisms given for
#4341 and for reordering come from reading the source. Form Studio's six rebuild tests were run on
2026-10-27 and all pass. The insert measurement is from 2026-10-05, before names existed.

The rule was added and changes 1 and 3 to 6 revised to match on 2026-12-28 (#43476). What is marked
"Tried in 0.76.0" was run in that release, and the comb also on `main` at aff350f.

What changes 1 to 5 say SolidCraft does today was brought up to date on 2026-12-31, from the source
and its tests at 61f7bf0e9a9. Nothing was built or run for that.
