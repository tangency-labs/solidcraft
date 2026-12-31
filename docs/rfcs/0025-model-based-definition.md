# RFC 0025: Model-based definition: GD&T, toleranced dimensions, weld symbols and bend notes on the 3D model

| | |
|---|---|
| Status | Draft, adopted in principle (§12: the recommended answers stand) |
| Started | 2026-12-06 |
| Apps | SolidCraft (`crates/doc`, `crates/sketch`, `crates/geom`, `crates/engine`, `crates/ui-egui`, `crates/kernel` STEP writer, `crates/cadmpeg`) |
| Discussion | [#18275](https://github.com/tangency-labs/solidcraft/issues/18275), model annotations |
| Related | [#7257](https://github.com/tangency-labs/solidcraft/issues/7257) and [#7362](https://github.com/tangency-labs/solidcraft/pull/7362) (the GD&T records), [#860](https://github.com/tangency-labs/solidcraft/issues/860) W28 (the drawing plan), [#26104](https://github.com/tangency-labs/solidcraft/pull/26104) (drawing GD&T on the sheet), [#27127](https://github.com/tangency-labs/solidcraft/pull/27127) (3D Notes tool), [#1631](https://github.com/tangency-labs/solidcraft/issues/1631) (notes), [#15132](https://github.com/tangency-labs/solidcraft/issues/15132) (welds epic), [#7259](https://github.com/tangency-labs/solidcraft/issues/7259) and [#21761](https://github.com/tangency-labs/solidcraft/pull/21761) (weld symbol records and strokes), RFC 0021 (cadmpeg boundary), `docs/design/drawing-ui` (drawing UI spec) |

Read against `origin/main` at `272362afec` (2026-12-06 12:36 ET); the weld and bend sections at `489d1f4198` (13:35 ET).
Every "today" statement cites the file it comes from.

## 1. Summary

You can put tolerances on the 3D model: datum features, feature control frames and toleranced dimensions. They are
attached to faces and edges by persistent name and drawn on **annotation planes** in the model view. Drawings show
the same annotations, and STEP AP242 carries them as semantic PMI, both ways.

There is one set of records and no second dimension system:

- **A 3D dimension is a sketch dimension.** It is the same `solidcraft_sketch::Constraint`, the same
  `dim_layout`/`dim_view` drawing code, the same in-place editing (`sketch.dimension_text`) and the same tolerance
  fields. It is a driven (reference) dimension, in a sketch that lies on an annotation plane and holds only projected
  model geometry.
- **A 3D frame or datum is a GD&T record.** It uses #7362's `gdt::Frame` and `DatumIdentifier`, and #26104 edits
  them with the same panel, rules and paper geometry.
- **An annotation plane is a sketch in model space.** This is the owner's "drawings are projected sketches" rule
  turned around: a drawing view is a projected sketch on white paper, and an annotation plane is a projected sketch
  left in the 3D view.
- **A weld symbol is the weld's own record, and a bend note is the bend's own data** (owner, 12-06 about 13:30 ET:
  "how about welds too?"). They are **driven** annotations. Each one reads its content from the weld or the bend, the
  way a driven dimension reads its value, and changes when the source changes. The annotation keeps only where it
  shows.

Annotations sit in a new **Annotations** folder in the Browser on each component, beside Joints. The folder shows
only when the component has annotations. The existing 3D Notes move into it too.

## 2. Goal and scope

**v1 (slice S1)**
- Author datum features, feature control frames (FCFs) and toleranced dimensions on the 3D model.
- Each one references faces and edges by persistent name. Each is saved, is one undo step, works over CLI and MCP,
  and is listed by one read command.

**Later, in this RFC (S1W, then S2 to S5)**
- S1W: weld symbols and bend notes as driven annotations in 3D and on drawings, with manual weld symbols only for
  welds that aren't modelled.
- S2: drawings reuse the model's annotations.
- S3: AP242 semantic PMI export.
- S4: AP242 semantic PMI import.
- S5: validation against the geometry. For example: does the datum feature exist, does a size dimension measure a
  feature of size, and does a frame's grammar fit what it controls.

**Later, in other work, built on this base**
- Surface finish (the `geom::surface_texture` records exist), datum targets and composite frames.

**Out**
- Inspection and CMM: measurement plans, results, and comparing a scan against the tolerances.
- Tolerance stack-up analysis.
- Graphical (presentation-only) PMI export. Semantic PMI comes first. S3 may add presentation later.

## 3. What exists today

| Piece | Where | What it gives us |
|---|---|---|
| Sketch dimensions | `crates/sketch/src/model.rs` (`Constraint`: `id`, `kind`, `param`, `driven`, `text`) | Dimension kinds, driven (reference) dimensions, text placement. **No tolerance field yet** |
| Sketch dimension drawing and editing | `crates/ui-egui/src/dim_view.rs`, `browser::dims_overlay` | Finished sketches already show their dimensions in the model view (Show Dimensions), and a double-click there edits them in place |
| Tolerances | `crates/doc/src/tolerance.rs` (`Tolerance`, `DimensionValue`, `DimensionText`, fits), `drawing/dimension.rs` (`DimensionTolerance`: ±, limits, ISO 286 fit) | Validation and text runs for ±, deviations, limits and fit codes. Only **drawing** dimensions save one today |
| Model references | `drawing/dimension.rs` (`ModelEdge`, `ModelFace`, `ModelPoint`, `Status`: Ok, Ambiguous, Suppressed, Failed, Lost) and sketch links (`crates/sketch/src/link.rs`, `LinkSource::ViewEdge`) | Persistent face and edge names with the body, origin feature and occurrence path. A lost reference is flagged and never moved |
| Projection | `crates/doc/src/project.rs` | Projects model edges and faces onto a sketch plane, found again by name on every recompute |
| Non-timeline sketches | `Drawing.sketches` (`SheetSketch` = id + owner + `solidcraft_sketch::Sketch`), `docs/drawing-sheet-sketches.md` | Precedent for a sketch that is not a timeline feature |
| GD&T records | `crates/geom/src/gdt.rs` (#7362): `Frame`, `Zone`, `DatumReference`, `DatumIdentifier`, `Standard` (ISO 1101:2017 / ISO 5459:2024, ASME Y14.5-2018) | Validated grammar, text transcription and symbol geometry |
| Drawing GD&T | `crates/doc/src/drawing/gdt.rs`, `engine/src/cmd/drawing_gdt.rs`, `ui-egui/src/drawing_workspace/gdt.rs` (#26104) | `Controls` (Edge, Face outline, size Dimension), the pick, place and panel flow, searchable comboboxes, and findings instead of refusals |
| Drawing dimensions from the model | `drawing/dimension.rs` `ModelDimension::Sketch { sketch, constraint }`, `drawing.dimension.from_model` | A drawing already shows a sketch's dimension by reference |
| 3D Notes | `crates/doc/src/notes.rs` (`Note`: `id`, world `anchor`, `text`, `hidden`), `ui-egui/src/model_notes.rs`, `note.add/update/delete/list` (#27127) | A screen-facing callout. Notes are design-wide, with no component, no Browser row, and a hidden note comes back only through undo |
| Weld records | `crates/feature-weld/src/weld.rs`: `WeldRecord { id, number, label, settings, symbol }` and `WeldSettings` (type, sizes, spans, all-around, field weld, ISO 4063 process, `symbol_standard`: `iso2553_2019_a`, `iso2553_2019_b` or `aws_a2_4_2020`, ...). `WeldSettings::symbol()` builds the symbol record from the settings | Everything a weld symbol says is already known. The settings the symbol subset can't show stay in the record, and no symbol is made up for them |
| Weld symbol record and strokes | `crates/feature-weld/src/symbol_drawing.rs` (KazW, #21761: `Weld`, `WeldSide`, `Kind`, `Size`, semantic `Side`, `Convention` as a rendering choice), `symbol_mark.rs`, `weld_symbol.rs`. These are the "weld marks" moved out of solidcore | The one weld symbol record and its paper strokes |
| Weld symbols on screen | `ui-egui/src/weld_symbol_paint.rs` (paper → plane → screen mapping), `ui-egui/src/weld_panel/symbol.rs` (the weld's symbol editor) | One renderer and one editor. FCFs on a plane reuse the same mapping. Drawings have **no** weld symbol placement record yet: placed symbols (#13063) are generic |
| Drafting profiles | `crates/doc/src/drafting_profile.rs`: built-ins `iso_129_1`, `iso_decimal_point`, `asme_y14_5` | The existing ISO/ASME choice, which also picks the weld symbol convention (4.6) |
| Sheet-metal bends | `crates/doc/src/sheet.rs`: `BendInfo { angle_deg, radius, up, allowance, length, start, end }`, and the sheet rule's `AngleDisplay` (bend or included angle) that the DXF bend notes use; `sheet.bend_table`; flat pattern views draw bend lines (`engine/src/drawing_view.rs`, `bend_dashes_mm`) | Everything a bend note says is already known |
| AP242 PMI in cadmpeg | `cadmpeg-ir` 0.6.12 `pmi.rs` (`PmiAnnotation`, `PmiTarget`, `PmiDefinition`: Datum, DatumSystem, DatumTarget, GeometricTolerance, Dimension, Presentation); `cadmpeg-codec-step` `reader/pmi.rs` and `export.rs` (`emit_pmi`) | The PMI arena #18275 refers to. It reads and writes semantic PMI |
| STEP writer | `crates/kernel-solidcore/src/step_out.rs` | Our AP242 writer. It keeps the `ADVANCED_FACE` ids for each body and face, so PMI can point at them |
| PMI test corpus | `solidcore/scripts/fetch-nist-pmi-corpus.sh` | The NIST CTC and FTC files that tholutz counted on #18275 |

## 4. Data model

### 4.1 Where annotations live

Annotations belong to a **component**, like that component's features and bodies. Each record carries `component`
(0 is the design's root), the way features do. In a linked design, a `.scprt` part's annotations live in that
part's file and travel with it. An assembly shows them through each placement, with references reached through the
occurrence `path` that `ModelEdge` and `ModelFace` already carry. An annotation made at assembly level, for example
a position of a pin in one part to a datum on another, lives on the assembly's component and uses paths.

A new `crates/doc/src/annotations.rs` holds the design's list:

```rust
/// Document.annotations
pub struct Annotations {
    /// ISO or ASME for each component that has chosen one (0 = root). One choice per component,
    /// as a drawing has one (`Drawing::gdt_standard`).
    pub standards: BTreeMap<u64, gdt::Standard>,
    pub planes: Vec<AnnotationPlane>,
}

pub struct AnnotationPlane {
    pub id: u64,
    pub component: u64,
    /// "Front", "Top", "Bore section"... renamed with the shared Browser rename.
    pub name: String,
    /// What the plane is: see 4.2.
    pub on: PlaneSource,
    /// The plane's reading direction (its sketch +Y), so text is never upside down.
    pub up: Vec3,
    /// THE SAME sketch type every sketch uses. It holds links (projected model geometry) and
    /// driven dimensions, nothing drawn by hand in v1.
    pub sketch: solidcraft_sketch::Sketch,
    pub frames: Vec<ModelFrame>,
    pub datums: Vec<ModelDatum>,
    pub hidden: bool,
}
```

Notes join the same folder. `Note` gains `component: u64` (missing means 0). Its anchor gains an optional link
(4.4), as the owner proposed on #18275. A note stays a note: plain text and screen-facing. It is **not** turned into
a GD&T kind. The owner's 12-04 comment proposed typed note kinds. This RFC takes the 12-06 direction instead:
dimensions are sketch dimensions and frames are GD&T records, so the note record stays small.

### 4.2 Annotation planes

An annotation plane is the plane that plane-bound annotations are read on. ISO 16792 and ASME Y14.41 use the same
idea. A plane is defined by one of these:

| `PlaneSource` | Follows | Typical use |
|---|---|---|
| `Named(PlaneRef)`: an origin plane (XY, XZ, YZ) or a construction plane, by name, with an optional offset | the plane | Front, Top, Right; a plane through a hole's axis |
| `Face { face: ModelFace, offset }`: a planar face by persistent name | the face. If the face is lost, the plane is lost (4.5) | Annotating a flange from its own mating face |
| `View { normal, up, origin }`: a direction in the component's frame, taken from the view when the plane was made (a standard view, a Named View, or the current camera snapped to the nearest standard direction) | the component | A quick "annotate what I see" plane |

When you start an annotation tool with no plane active, the tool uses the visible plane whose normal is closest to
the view direction, within 15°. If there is none, it makes one for the nearest standard view (Front, Top, Right and
so on) as part of the same command, so the first datum on a new part needs no setup.

**Decision: planes are Browser items, not timeline features.**
- An annotation never changes geometry. A timeline entry would cost a rebuild step and clutter History.
- This matches what the owner said on #18275: "never timeline features".
- Planes evaluate **after** the component's timeline, against what the view shows, as welds and drawing views do.
  Rolled back past a referenced face, an annotation reads `Suppressed`, not lost.
- Evaluation is lazy. A hidden plane costs nothing on rebuild, open or save: it is projected only when shown,
  listed, checked or exported. Annotations never add to feature time. A shown plane's projection is timed in S1's
  tests per plane, the way features are.

### 4.3 Dimensions are sketch dimensions

- An annotation plane's `sketch` is a `solidcraft_sketch::Sketch` placed on the plane. Its curves are links that
  project the picked model edges and faces (`sketch.project`, resolved by `doc::project`, found again by persistent
  name). Its dimensions are `Constraint`s with `driven: true`. They measure and never drive.
- **`Constraint` gains `tolerance: Option<DimensionTolerance>`.** `DimensionTolerance` (±, limits, fit) moves from
  `crates/doc/src/drawing/dimension.rs` down to `crates/sketch`, or to a small crate both depend on, so that sketch
  and drawing use one type. The drawing `Dimension.tolerance` keeps the same serde shape, so old drawings read
  unchanged.
- This applies to **every** sketch dimension, not only annotation planes. A driving dimension in an ordinary sketch
  can also carry a tolerance, and a drawing that brings it in (`ModelDimension::Sketch`) shows that tolerance.
  "Typed once" holds for ordinary sketches as well.
- `Role` (normal, auxiliary in parentheses, exact or basic in a box), `Indicator` (Ø, R, □, SØ, SR) and the count
  (`4×`) come from `tolerance.rs`'s `DimensionValue`, which the drawing already formats. A sketch constraint keeps
  what isn't implied by its kind: `role` and `count`. `basic` (exact) is how a frame's true-position dimensions are
  marked.
- `dim_view` learns to draw tolerance runs (stacked deviations, limits, fit code) from `DimensionText`. That code
  already exists for drawings. Sketches, drawings and 3D then draw tolerances one way.
- There is no `annotation.dimension.*` command family. The existing `sketch.dimension`, `sketch.dimension_text` and
  `sketch.delete` commands act on a plane's sketch by its id. Annotation plane ids share the sketch id space, so a
  plane's sketch is a sketch to every sketch command.

### 4.4 Frames and datums are the GD&T records

The drawing's `FeatureFrame` and `DatumFeature` (`crates/doc/src/drawing/gdt.rs`) are split into a **content** part
and a **host** part:

- **Content** (shared and unchanged): `characteristic`, `zone`, `datums` for a frame; `letters` for a datum. It is
  validated by `geom::gdt` with the host's standard and the pick's `Feature` (surface or derived feature of size),
  exactly as #26104 does.
- **Host, drawing** (unchanged): `view`, `controls: Controls`, `at` in paper mm.
- **Host, model**: `controls: ModelControls`, `at: Vec2` in the plane's mm.

```rust
pub enum ModelControls {
    /// A surface: the leader ends on the face at `at` (a point on it, kept as the reference's point).
    Face { face: ModelFace, at: Vec3 },
    /// An edge (or a face seen edge-on): the leader ends `along` it, as drawing Controls::Edge.
    Edge { edge: ModelEdge, along: Option<f64> },
    /// A size dimension on the same plane: its feature of size. No leader of its own.
    Dimension { constraint: String },
}
```

`ModelFace`, `ModelEdge` and `Status` are the drawing's types, moved from `drawing/dimension.rs` to a shared
`doc::model_ref` module, which drawings re-export. AlexanderMech's `Anchor` proposal on #18275 maps onto this:
Edge, Face and Corner become `ModelControls`, and `Weld` stays on the weld record.

**Datum letters** are unique within a component. A frame's datum references resolve against the component's datums,
plus the datums of any component it reaches by path. A letter no datum has is a finding (S5), never a refusal, as on
drawings today.

### 4.5 One set of records, three places

| Record | 3D | Sketch | Drawing |
|---|---|---|---|
| Toleranced dimension | on its annotation plane | in any sketch, with its tolerance | `from_model` by reference (S2) |
| FCF / datum | on its plane, with a leader to the face or edge | no (the GD&T lives on the plane) | brought in by reference (S2), with the placement per drawing |
| Note | screen-facing callout | no | no (drawing notes stay drawing notes) |
| Weld symbol | driven from the weld record, on the plane that sees the joint, or facing the screen | no | the same record by reference (S1W), placed per drawing |
| Bend note | driven from the bend, on the plane that sees it as an arc | no | on flat pattern views along the bend line, and on folded views by reference (S1W) |

### 4.6 Driven annotations: weld symbols and bend notes

Welds and bends already know everything their callouts say, so their callouts are **driven**:

- The content is read from the source on every evaluation, the way a driven dimension reads its value.
- The annotation record keeps only **where** it shows: a plane, an offset and a place along the source.
- Editing the content edits the source. A double-click opens the weld's own editor, or the sheet-metal feature that
  made the bend. Nothing is typed twice, and the callout can't disagree with the part.

**Weld symbols**

- **Source.** The weld record made by the weld features on main: fillet, butt and groove, tack, plug, stud, seam,
  spot, surfacing and the rest (`WeldRecord` in `crates/feature-weld/src/weld.rs`). The content is `WeldRecord.symbol` when
  the weld's symbol editor set one. Otherwise it is `WeldSettings::symbol()`, which already builds the
  `feature_weld::symbol_drawing::Weld`: type, throat or leg size, intermittent spans, all-around, field weld, and a
  tail with the ISO 4063 process or "tack".
- **Settings the symbol subset can't show** (unequal legs, for example) stay in the record. The symbol shows what it
  can and the list says what it left out. Nothing is made up.
- **The renderer and editor are the existing ones.** KazW's `symbol_drawing::Weld::draw` and `weld_symbol_paint`
  (#21761), as KazW and AlexanderMech agreed on #18275. These are the weld marks moved out of solidcore into
  `crates/feature-weld`, so this reuses them where they now live and adds no second weld symbol record.
- **Who builds what** (owner, 12-06): this RFC's slices build the annotation base and the weld symbol's display:
  the 3D symbol, its row in the Annotations folder, the plane, and drawings bringing it in. AlexanderMech keeps the
  weld features themselves: the joints, the geometry, `WeldRecord` and `WeldSettings`, and the weld's `Placement`.
  The display only reads them.
- **Placement** is AlexanderMech's first weld-symbol PR as planned on #18275 (12-05):
  - The weld record holds a small `Placement`: the elbow's offset from the joint in the part's frame, and the
    arrow's share along the run.
  - The symbol faces the screen by default, and its show/hide is the weld's visibility.
  - This RFC adds `plane: Option<u64>`. When a visible annotation plane sees the joint (the joint's run lies in the
    plane within 15°), the symbol lies on that plane, so a drawing view looking the same way shows it the same.
- **Arrow side and other side** are worked out per view from where the arrow lands, using the record's semantic
  `Side`, which is already independent of page position. This is one function in `feature-weld` used by 3D and
  drawings, which answers AlexanderMech's question 2 on #18275.
- **Weld numbers:** the label shows `W<n>` or the weld's own label, as the weld table numbers it.
- **Manual weld symbols** are only for welds that aren't modelled, which is AlexanderMech's question 6:
  - `ManualWeldSymbol { id, component, plane, controls: ModelControls, at, symbol: symbol_drawing::Weld }`.
  - It is the same symbol record and the same symbol editor, with a face or edge reference in place of a weld.
  - **Model This Weld** later turns one into a weld feature with those settings, and the manual symbol goes.

**The symbol standard is chosen through the drafting profile, with no new switch.**

- **On a drawing,** the drafting profile picks the convention. An ISO profile (`iso_129_1`, `iso_decimal_point`)
  draws ISO 2553, and the `asme_y14_5` profile draws AWS A2.4. `symbol_drawing::Convention` is already a rendering
  choice that never changes what the weld means.
- **In 3D,** the component's annotation standard (ISO or ASME, the same choice its GD&T uses, 4.1) picks it the same
  way.
- **ISO 2553 system A or B:** a weld whose `symbol_standard` is `iso2553_2019_b` draws system B wherever the
  standard is ISO, and any other weld draws system A.
- **A mismatch** between a weld's family (which also picks its tolerance tables in `weld_tolerance`) and the
  profile's is a check finding. It is never refused and never changed silently.

**Bend notes**

- **Source:** the sheet-metal bend's `BendInfo` (`crates/doc/src/sheet.rs`): direction (`up`), `angle_deg` and
  `radius`. The sheet rule's `angle_display` says whether the angle reads as the bend angle or the included angle.
- **Text:** for example "UP 90° R2" or "DOWN 45° R1.5". It comes from one function shared by the DXF bend notes, 3D
  and drawings, so all three read the same.
- **Reference:** the bend's inner face by persistent name, not the bend table's index. A note follows its bend
  through edits. If the bend goes, the note is kept and marked lost (✕).
- **In 3D,** the note sits on the annotation plane that sees the bend as an arc (the plane's normal is along the bend
  axis, within 15°). Otherwise it faces the screen, with a leader to the bend face.
- **On flat pattern views,** which already draw the bend lines, the note runs along the bend line, as the DXF does.
- **Record:** `BendNote { id, component, face: ModelFace, plane: Option<u64>, at, hidden }`. It holds only the
  placement.
- **Bend notes are off until you ask for them.** **Bend Notes** on a sheet-metal body adds one note per bend, as one
  undo step. Deleting a bend note removes its placement and nothing else.

## 5. Behaviour

### 5.1 Rebuilds: split, merge, delete

Annotations follow the naming rules in `docs/book/src/dev/naming.md`, the same way sketch links and drawing
dimensions do:

- **Split face:** the reference takes the piece nearest its stored point and says it was split. The pick is shown,
  never taken silently.
- **Merged face:** the reference resolves to the face it merged into (aliases), and says so.
- **Deleted face or edge:** the annotation is **kept**. Its status is `Lost` with up to `MAX_CANDIDATES` leads,
  offered and never taken. It is drawn at its last good place with the lost state symbol (✕, decision D26). The
  Annotations folder and the plane show the warning mark that History rows use. Nothing is dropped, and nothing jumps
  to other geometry.
- **A lost link on an annotation plane does not fail the plane.** In an ordinary sketch, a lost projection fails the
  sketch (`DocError::LostProjections`). On an annotation plane, only the dimensions on that link are marked lost and
  the rest still show. This uses `Model::failed_sketch_shown`'s marking, without the failure.
- **Plane lost** (its face or named plane is gone): the plane keeps its last placement, is marked lost, and its
  annotations still show there. **Repair Plane** offers the candidate faces.
- **Ambiguous:** listed with candidates, as drawing dimensions are today. **Repair** is the shared command.

### 5.2 Show, hide and filter

- **Annotations folder** (owner, 12-06):
  - One folder on each component, beside Joints, Bodies and Sketches.
  - It shows only when that component has at least one annotation or note, the way other empty folders stay hidden.
  - Inside are the planes. Each plane holds its dimensions, frames and datums. After the planes come the groups
    **Weld Symbols**, **Bend Notes** and **Notes**.
  - A group shows only when it has something in it. Weld symbol rows point at their welds: a weld's row and its
    symbol's row are the same object, so selecting one selects the other.
  - Every row gets the usual eye. The folder eye shows or hides all of them.
  - Selecting a row highlights the annotation and the faces it references. Selecting a face highlights its
    annotations.
  - Rename, Delete and the context menu are the shared Browser controls (`browser.visibility`, the shared rename and
    delete), with no new patterns.
  - This fixes today's Notes gap: a hidden note gets a row with an eye, so it no longer needs undo to come back.
- **Filter by type:** the folder's context menu has Show or Hide **Dimensions**, **Frames**, **Datums**, **Weld
  Symbols**, **Bend Notes** and **Notes**. Each item runs `browser.visibility` on that set, so it is a command and one undo step. The Browser
  search finds annotations by name, value or datum letter (for example "Ø0.1" or "A").
- **Default visibility:**
  - The folder eye starts on for annotations you author. You just made them, so they should show.
  - Planes brought in by an AP242 import start hidden, because a file can carry dozens.
  - Weld symbols show by default, as AlexanderMech's weld-symbol plan already decided. Bend notes appear only after
    **Bend Notes** is run.
  - While an annotation tool is active, the active plane shows even if its eye is off, as the owner's lean on
    #18275 had it. When the tool ends, the eye decides again.
- **Chrome rule:** a plane's name label is drawn in the view only when more than one plane is visible (the shared
  `needs_disambiguation` check).

### 5.3 Rendering

- **Dimensions** draw with `dim_view` and `dim_layout` on the plane, exactly as a finished sketch's shown dimensions
  draw today, plus the tolerance runs.
- **Frames and datums** draw with #7362's paper geometry (`geom::gdt::geometry`), through a paper-to-plane-to-screen
  mapping like `weld_symbol_paint`'s.
  - A leader ends with a dot on a face, or an arrowhead on an edge or on a face seen edge-on.
  - A datum triangle sits on the face, or on the dimension line for a feature of size.
- **Readable from any side:** text lies in its plane but never reads mirrored or upside down. Seen from behind, the
  plane's text flips about `up`.
- **Constant size:** text stays screen-sized by default, like Notes callouts, so it reads at any zoom.
- **Edge-on fade:** a plane's annotations fade as the plane turns edge-on, and are gone within 10° of edge-on.
- **On top:** annotations draw on top of the parts, as Notes and weld symbols do. An annotation whose face is hidden
  behind the part draws dimmed.
- **Notes** keep the 3D Notes style: a screen-facing callout. A note with a linked anchor follows its face.
- **State** uses shapes, never colour alone (D26): Ok ✓, Ambiguous ⚠, Lost ✕.

### 5.4 Places apart from each other (#44981)

- **Nothing moves by itself.** `annotation.arrange` gives the annotations of a plane, of a saved view or of a list
  new places, in this order:
  1. no box covers another box, a leader's end or a dimension line;
  2. boxes stand outside the part where there is room;
  3. leaders are short and don't cross;
  4. the size, the frames and the datum feature of one feature stand in one stack;
  5. rows and columns are evenly spaced.
- **For which view:** text keeps its size on screen, so whether two boxes overlap depends on how the plane is looked
  at. A plane is arranged for itself seen square on, with the part and the annotations around it fitted to a window of
  640 by 400 points; in a larger window its texts take up less of the view. A saved view is arranged for its camera in a
  window 640 points high, from where on its texts grow with the window: together for all planes it shows, clear of the
  panels as far as there is room, and for up to three other saved views that show them. The window shows a saved view in
  the projection it is set to, so it is arranged for both, parallel and perspective; where there isn't room for both, the
  one it was saved in counts. The reply names each other view in which some overlap.
- **The same design gets the same places**, in the window and in a script, and wherever the annotations were before:
  nothing in it is random, and a second run changes nothing.
- **No room:** the reply lists what still overlaps. Nothing is hidden or made smaller.
- **Pinned** (`annotation.pin`): the annotation stays where it is, and the others go around it. The pin is saved
  with the plane's sketch, not in the frame's or datum's record: it says nothing about a tolerance.
- **A new frame or datum feature** without a place gets a free one beside its feature. In the window it is one that
  can be seen in the view as it is.
- **After a change of the part** `annotation.check` lists what overlaps on a plane that is shown under `advisories`,
  with `annotation.arrange` as the fix. That is no finding: nothing in the design is wrong.
- The geometry (free places, leaders that cross, stacks) is `cad_geom::label_layout` and `cad_geom::label_value`;
  SolidCraft only says what is drawn where.

## 6. Authoring UX

Everything is a command. Tools are thin. **Programmatic calls never open dialogs**: a script, MCP call or CLI
`run` passes every field, and a missing one is an error, never a prompt.

### 6.1 Commands

| Command | Does |
|---|---|
| `annotation.plane.add { component?, name?, on, up? }` → `{ plane }` | Makes a plane. `on` is `{plane: "XY"}`, `{face: <name>}` or `{view: "front"}` or `{normal, up}` |
| `annotation.plane.edit` / `.delete` / `.list` | Changes, deletes (with everything on it, one undo step) or lists planes |
| `sketch.project { sketch: <plane>, ... }` | **Existing.** Brings a face's or edge's projection onto the plane |
| `sketch.dimension { sketch: <plane>, ..., tolerance? }` | **Existing**, with a new optional `tolerance`. On a plane it is always driven |
| `sketch.dimension_text` / `sketch.delete` | **Existing.** Edit in place, delete |
| `sketch.dimension_tolerance { sketch, constraint, tolerance }` (null clears it) | New, for any sketch. Sets or clears a tolerance without retyping the value |
| `annotation.frame.add` / `.edit` / `.delete` / `.inspect` | Same parameters and schema as `drawing.gdt.frame.*`, with `plane` in place of `view` and `controls` as `ModelControls` |
| `annotation.datum.add` / `.edit` / `.delete` / `.inspect` | Same, mirroring `drawing.gdt.datum.*` |
| `annotation.standard { component, standard }` | ISO or ASME for a component |
| `annotation.choices` | As `drawing.gdt.choices`: the options a pick allows, with the reason each one is refused |
| `annotation.list { component?, plane?, kind? }` | The read API jubaumann23 and tholutz asked for. Each item comes with its kind, value, tolerance, modifiers, datum references, the persistent face and edge names (as `model.faces` gives them) and its status |
| `annotation.arrange { plane or view or items, dry_run? }` | Gives annotations places where none covers another (§5.4). Lists each with its old and new place, and what still overlaps |
| `annotation.pin { items, pinned? }` | Pinned annotations stay where they are when the others are arranged |
| `annotation.move_to_model { drawing, frame or datum }` | S2: turns a #26104 drawing frame or datum into a model one |
| `note.*` | **Existing.** Adds `component` and an optional linked anchor |
| `weld.*` | **Existing.** Changing a weld changes its symbol. The placement command comes with AlexanderMech's weld-symbol PR (proposed name `weld.symbol.place { weld, plane?, offset?, along? }`) |
| `annotation.weld_symbol.add` / `.edit` / `.delete` | Manual weld symbols only: `{ plane, controls, at, symbol }`, where `symbol` uses the weld symbol record's own schema |
| `annotation.bend_notes.add { body, plane? }` | One note per bend of a sheet-metal body, as one undo step. `annotation.bend_note.edit { id, plane?, at? }` and `.delete` move or remove one |
| `annotation.list` | Also returns `weld_symbol` items (weld id and number, the symbol's fields, the joint's face names) and `bend_note` items (direction, angle as shown, radius, the bend face's name), each with its status |

A whole MBD part can then be written by an agent in one `run` file, with no UI.

### 6.2 Tools

The tools use the shared controls: the shared keymap, picking, selection, Esc, Delete, undo, tool lifecycle and the
sketch dimension interaction.

- **Annotation Plane:** pick a plane, a planar face or a standard view chip. It makes the plane and makes it active.
- **Dimension (on the active annotation plane):** this is the sketch **Dimension** tool (D). Hovering a face or edge
  previews its projected value. A click projects what it needs (`sketch.project`) and places a driven dimension
  (`sketch.dimension`). Double-click edits it in place, and the tolerance fields are in the same in-place editor that
  drawing dimensions use. Faces parallel to the plane cannot be measured on it. The tool then says "this plane sees
  these faces flat: pick a plane that sees them edge-on" and offers to make one. It never guesses.
- **Datum Feature** and **Feature Control Frame:** the #26104 flow and panel, unchanged: pick, place, then fill in.
  The pick is a face or edge in 3D, or a size dimension on the plane. Once the pick is made, the annotation is
  offered at a free place beside it, which OK or a click on that place takes; a click elsewhere puts it there. The
  panel is the same code, and the same searchable comboboxes with symbols and greyed-out reasons. OK and Apply run
  `annotation.*.add` or `.edit`.
- **Selection:**
  - A click selects.
  - A double-click edits in place: a value for a dimension, the panel for a frame or datum.
  - **Arrange Annotations**, in the menu of an annotation plane and a saved view (**Arrange This Annotation** on a
    frame, a datum feature or a dimension), shows the new places in the view, turned to the saved view when it is
    arranged for one. OK takes them, one undo step. **Pin in Place** is in the menus of the annotations.
  - Dragging moves the text or the frame on its plane, through `sketch.dimension_text` or `annotation.*.edit` with
    `at`.
  - Delete deletes.
- **Weld symbols** need no tool. Making a weld makes its symbol. Dragging the symbol moves its placement, and a
  double-click opens the weld's symbol editor (`weld_panel/symbol.rs`). **Weld Symbol** (manual) uses the same
  editor with a face or edge pick, for welds that aren't modelled.
- **Bend Notes** is a context-menu item on a sheet-metal body and on the Annotations folder. Dragging a note moves it,
  and a double-click edits the flange or bend feature that made it.
- **Where the buttons go:** an **Annotate** group on the Inspect tab next to Measure, holding Annotation Plane,
  Dimension, Datum Feature, Feature Control Frame and Add Note. This adds a ribbon group, so it goes to Nate for UI
  review before S1c lands. The existing Add Note stays where it is.

## 7. Drawings reuse the annotations (S2)

- A drawing view brings in a plane's annotations when the plane faces the view: the plane's normal is parallel to the
  view direction within 1°, as for a standard view. **Model Annotations** (beside Model Dimensions, D21) brings them
  in. A new view on a part that has annotations offers it.
- **Dimensions:** they are already projected-sketch geometry on both sides. A drawing view is the sketch Project of
  the model on its plane, and the annotation plane's dimension measures the same named edges. The drawing adds a
  `Dimension` with `from_model: ModelDimension::Annotation { plane, constraint }`, which is one new variant beside
  `Sketch`. The drawing keeps only where the dimension sits. The value and tolerance stay the model's.
- **Frames and datums:** the drawing's `FeatureFrame` and `DatumFeature` gain `from_model: Option<ModelGdt>`. When
  it is set, the content is read from the model and the drawing keeps only `view` and `at`. Their `Controls` are
  derived from `ModelControls` through the view's projection, using the view edge names the drawing already uses.
- **Editing from a drawing edits the model** (the owner's lean on #18275, Q1). Only the placement is per drawing.
  There are no overrides.
- **Drawing-only GD&T** from #26104 stays and works unchanged. **Move to model** promotes one explicitly. Nothing
  migrates by itself.
- **Datum letters on a sheet** resolve against the drawing's datums plus the model datums its views bring in. A
  clash is a check finding.
- **Weld symbols (S1W):**
  - A drawing view brings in the symbols of the welds it shows, by reference: `from_model: ModelWeld { weld }`, which
    is drawing-side placement only.
  - The convention comes from the drawing's drafting profile, and the arrow side and other side are worked out for
    that view.
  - Editing the symbol on the sheet edits the weld (agreed on #18275, Q1). The drawing keeps only where it sits.
- **Bend notes (S1W):** flat pattern views place a note along each bend line from the same bend text. Folded views
  bring in the model's bend notes by reference, as with weld symbols.
- **Workspaces stay independent:** model edits mark views out of date and never lock anything.

## 8. AP242 semantic PMI (S3 export, S4 import)

### 8.1 Mapping

| SolidCraft | AP242 (semantic) |
|---|---|
| Driven sketch dimension measuring one feature (Ø, R, length of one feature of size, SØ, SR) | `DIMENSIONAL_SIZE` on the face's `SHAPE_ASPECT` (or `DIMENSIONAL_SIZE_WITH_DATUM_FEATURE` when that feature is also a datum), with `name` = diameter, radius and so on |
| Driven sketch dimension between two features | `DIMENSIONAL_LOCATION` (or `DIRECTED_DIMENSIONAL_LOCATION` when it is measured from one side) between the two shape aspects |
| Angle | `ANGULAR_LOCATION` / `ANGULAR_SIZE` |
| ± and deviations | `PLUS_MINUS_TOLERANCE` with `TOLERANCE_VALUE` |
| Limits | `PLUS_MINUS_TOLERANCE` written as deviations from the nominal. Showing them as limits is a presentation choice, kept as a qualifier where the recommended practice allows |
| Fit code | `LIMITS_AND_FITS` |
| `Role::Exact` (basic, theoretically exact) | dimension without tolerance, with the basic qualifier |
| `Role::Auxiliary` | dimension with the reference qualifier |
| Datum feature (letter) | `DATUM_FEATURE` on the face's shape aspect + `DATUM` with `identification` |
| Frame's datum references (A, B, C, each with a material modifier) | `DATUM_SYSTEM` with `DATUM_REFERENCE_COMPARTMENT`s in precedence order and `DATUM_REFERENCE_MODIFIER_WITH_VALUE` / material modifiers |
| FCF characteristic | the matching `*_TOLERANCE` entity (`POSITION_TOLERANCE`, `FLATNESS_TOLERANCE`, ...) |
| Zone value and shape (width, Ø, SØ) | `GEOMETRIC_TOLERANCE.magnitude` + `TOLERANCE_ZONE_FORM` |
| Ⓜ / Ⓛ on the zone | `GEOMETRIC_TOLERANCE_WITH_MODIFIERS` |
| Projected height | `PROJECTED_ZONE_DEFINITION` |
| Face and edge reference | `SHAPE_ASPECT` → `GEOMETRIC_ITEM_SPECIFIC_USAGE` → the `ADVANCED_FACE` or `EDGE_CURVE` that `step_out.rs` writes |
| Plane | no semantic equivalent. Written as the annotation plane of the presentation once presentation is added, and ignored by semantic readers |

The mapping lines up with cadmpeg's `PmiDefinition` one to one, except for presentation. This is the shape S4
imports from and the shape the round-trip test compares.

### 8.2 Export (S3)

- **The writer is ours** (`crates/kernel-solidcore/src/step_out.rs`), as RFC 0021 says ("STEP is ours"). The PMI has to point
  at the very `ADVANCED_FACE` and `EDGE_CURVE` instances our writer emits, and `step_out.rs` already keeps those ids
  for each body and face.
- It is opt-in at first: `pmi: true` on `file.export_step` and a checkbox in the Export panel. It becomes the
  default once the NIST round trip passes. Changing the default goes to the owner.
- It carries the #26405 provenance stamp when that is asked for.

### 8.3 Import (S4) through the cadmpeg PMI arena

- cadmpeg already reads AP242 semantic PMI into its arena (`cadmpeg-ir` `pmi.rs`, `cadmpeg-codec-step`
  `reader/pmi.rs`).
- S4 adds a **PMI-only side read** behind RFC 0021's boundary. `crates/cadmpeg` decodes the PMI and returns it as our
  own types (`Imported.pmi`, with no cadmpeg type in its API). The geometry still comes from our reader.
- **The join key:** the STEP instance number of each `ADVANCED_FACE` and `EDGE_CURVE`, which both readers see. cadmpeg
  ids are `step:<scope>:<kind>#<key>`. S4's first test proves the key maps to our `face:<k>` names on the NIST files
  before anything else is built.
- **Where the records go:**
  - Each PMI annotation lands on an annotation plane made from the file's presentation plane when there is one, or
    on a `View` plane per main direction otherwise.
  - Dimensions become driven sketch dimensions on projected references.
  - Frames and datums become `ModelFrame` and `ModelDatum`.
- **What doesn't fit** our grammar (see 8.4) is kept as an **imported PMI item**: read-only, listed, shown with its
  text, written back unchanged on export, and flagged "not editable here". It is never dropped silently.
- **If RFC 0021 step 5 lands first** and cadmpeg's STEP codec leaves the build, `solidcore-step` fills the same
  `Imported.pmi`, and nothing above `crates/cadmpeg` changes. See §12, question 3.

### 8.4 What cannot round-trip

- **Outside #7362's subset:**
  - composite and multi-row frames;
  - common datums (A–B) and datum targets;
  - more than three datum references;
  - zone modifiers such as unequally disposed profile (UZ), free state, tangent plane, statistical, and
    all-around or all-over;
  - ASME concentricity and symmetry (refused under Y14.5-2018).

  These import as read-only imported items, and export only what was imported, unchanged.
- **Dimensions between things a plane can't see**, such as two faces both parallel to every imported plane, import
  as read-only items until you place them on a plane.
- **Presentation:** leader routing, text position, font and colour are ours on export and theirs on import. Only the
  semantics round-trip.
- **Sketch-only dimensions** on construction geometry or sketch points that aren't model faces or edges have no
  shape aspect. They are not exported, and the export report lists them.
- **Notes** export as text presentation only, or not at all, in S3. AP242 notes are not semantic.
- **Per-occurrence PMI** in assemblies: semantic PMI attaches to a part's own faces. Assembly-level frames that
  reference faces through occurrences export to the part when every reference is in one part. Otherwise they are
  listed as not written.

### 8.5 Welds and bends in AP242: the mapping is weak

- **What we found:**
  - cadmpeg's PMI arena (`cadmpeg-ir` 0.6.12) has no weld kind, and neither does its STEP reader.
  - The NIST PMI test files have no welds.
  - We found no CAx-IF recommended practice or round-trip test files for semantic weld PMI to verify an exporter
    against.
- **So the proposal is:**
  - Welds keep going out as bodies in the Welds folder, as the STEP export writes them today. S3 writes no semantic
    weld PMI.
  - When graphical (presentation) PMI export is added, weld symbols can go out as presentation attached to the joint
    edges, so a viewer shows them. Nothing would read them back as welds.
  - Welds are not read from STEP on import.
  - §12, question 5.
- **Bend notes are not PMI.** A sheet-metal bend is geometry plus the bend table, and the DXF and drawings carry the
  notes. AP242 export writes no bend notes.

### 8.6 Verification

The NIST CTC and FTC corpus (`fetch-nist-pmi-corpus.sh`) is the test. For each file:

1. import it;
2. export it;
3. import it again;
4. compare counts, values, datum references and attachments with the source.

tholutz's table on #18275 is the expected starting count. A file whose second import differs fails the test and
names what moved.

## 9. File format

- **One pending-format file per change** in `crates/doc/src/format/pending/`:
  - `annotation-planes.rs`: `Document.annotations`;
  - `sketch-dimension-tolerance.rs`: `Constraint.tolerance`, `role` and `count`;
  - `note-component-and-link.rs`: `Note.component` and the linked anchor;
  - S1W `weld-symbol-plane.rs`: the `plane` on the weld symbol's placement. The placement itself comes with
    AlexanderMech's PR and its own format file;
  - S1W `manual-weld-symbols.rs` and `bend-notes.rs`;
  - S1W `drawing-model-welds-bends.rs`: drawing-side `ModelWeld` and bend note references;
  - S2 `drawing-model-annotations.rs`: `from_model` on drawing frames, datums and `ModelDimension::Annotation`;
  - S4 `imported-pmi.rs`;
  - `pinned-annotation-places.rs`: `pinned_places` on an annotation plane's sketch (§5.4).
- **Older designs** have none of these and open exactly as before. There is no rewrite step: a missing `component`
  is 0, and a missing `tolerance` is none.
- **The last release opening a newer design** warns about the newer format, opens what it can and keeps the rest
  (never-gate-opening-files):
  - the design opens with its geometry;
  - unknown `annotations` are kept as unknown data and written back on save, never lost silently;
  - a sketch dimension's unknown `tolerance` is kept the same way.
- **No base64:** everything is plain JSON records, and imported PMI text is text.
- **Drawings** (`.scdwg` and drawings in `.sc`) carry only `from_model` references and placements, so they stay
  small. A linked part's annotations stay in the `.scprt`.

## 10. Slices

Each slice is a stacked PR into `main`, with tests in the area test files (`notes_tests.rs`, `drawing_gdt_tests.rs`,
`sketch_*_tests.rs` and so on), not new files for each bug.

| Slice | PRs | Demo |
|---|---|---|
| **S1a** records and commands | `doc::model_ref` move; `DimensionTolerance` to sketch; `Annotations` and planes; `ModelFrame`/`ModelDatum`; `annotation.*` and the `sketch.dimension` tolerance; `annotation.list`; three format files | A `run` file builds a plate with datum A (bottom face), B and C, a Ø10 ±0.05 hole dimension and a position frame Ø0.1 Ⓜ \| A \| B \| C. `annotation.list` returns them with face names. Save, reopen and undo each step |
| **S1b** display and Browser | Annotations folder (shown only when used), eye on each row, type filter, notes in the folder, plane rendering (dims, frames, leaders, fade, flip, constant size), lost and ambiguous marks | The S1a plate in the app. Hide the frames, show them again, hide a note and show it from its row. Cut a slot that splits datum B's face (says "split"), then delete the hole (position frame ✕ Lost, kept) |
| **S1c** tools | Annotation Plane tool, Dimension on the active plane, Datum Feature and FCF tools (the #26104 panel), in-place editing, the Annotate group (Nate review) | The same plate authored by hand in under two minutes, as a 1280×720 recording |
| **S1W-a** weld symbols | The 3D symbol display read from `WeldRecord` (here), AlexanderMech's `Placement` on the weld record (his PR), listed in the Annotations folder; placement on a plane; arrow side and other side per view; convention from the component standard and the drafting profile; manual weld symbols; drawing views bring in weld symbols by reference | A welded frame. Change a fillet weld's throat from 4 to 5: the 3D symbol and the drawing symbol both read a5. Switch the drawing's profile from ISO 129-1 to ASME Y14.5: the sheet draws AWS A2.4. Delete a plate: the weld's symbol is kept and marked ✕ |
| **S1W-b** bend notes | `BendNote`; one bend text function shared with the DXF bend notes; 3D display; flat pattern views; folded views by reference | A sheet-metal bracket. Bend Notes shows "UP 90° R2" in 3D and on the flat pattern view. Change the flange to 80°: both read 80°. The DXF bend notes are byte for byte the same as before |
| **S2** drawing reuse | `ModelDimension::Annotation`, `from_model` on frames and datums, Model Annotations command, Move to model | Make drawing → Standard views: the front view shows the model's dimensions and frames. Edit the tolerance on the sheet and the 3D view changes |
| **S3** AP242 export | PMI writer in `step_out.rs`, `pmi: true`, export report | The plate exported. The NIST round-trip harness reads our file back with identical semantics |
| **S4** AP242 import | `crates/cadmpeg` PMI side read, join key, planes from the file, imported read-only items | `nist_ctc_01` imported: 6 geometric tolerances, 3 datums and the ± dimensions listed and shown on their faces; import-export-import matches |
| **S5** validation | Findings in the shared check: a datum letter with no datum, a frame whose grammar its pick refuses, a size dimension on a non-size feature, a datum feature not on the part, the same letter twice, a referenced face lost | Break each rule on the plate. Each one is listed with its fix and nothing is refused |

- S1 is the owner's v1.
- S1W comes after S1a and S1b, alongside S2. Its drawing half uses the same `from_model` route S2 adds. S1W-a is
  aligned with AlexanderMech on #18275: the display is built here on the annotation base, and the weld features,
  the weld record and its `Placement` stay his. The S1a types are what he asked to build on.
- S2 and S3 can run in parallel after S1a.
- S4 needs S1a and the join-key test.
- S5 needs S1a.

## 11. Costs and risks

- **Moving shared types** (`DimensionTolerance`, `ModelFace`/`ModelEdge`/`Status`) touches the drawing code. Serde
  shapes stay byte for byte the same, and the drawing format tests are the guard.
- **Sketch evaluation off the timeline.** `doc::project` must resolve links for a sketch that isn't a feature.
  Drawing view sketches (`LinkSource::ViewEdge`) and sheet sketches already do, and S1a reuses that path.
- **Readability in 3D** needs care: text flipping, fading and on-top drawing. S1b ships with a UI card and before and
  after screenshots.
- **Standards compliance.** #7362's geometry is marked provisional. MBD output must say the same until the symbols are
  checked against the standards.
- **The cadmpeg PMI read** is a temporary dependency on a codec RFC 0021 plans to remove (§12, question 3).
- **Weld work is already moving.** AlexanderMech's weld features and his `Placement` PR are planned against the
  weld record. S1W-a reads his types and never adds a second weld record: a pointer to this RFC and S1a went to him
  on #18275.
- **The weld symbol subset** (#21761) is a bounded basic subset. Welds whose settings fall outside it show a partial
  symbol plus a note of what is missing, never a wrong one.

## 12. Open questions, decided

The owner read this RFC on 12-06 and kept every recommended answer below. They stand as decisions.

1. **Where do annotations live? Is the Annotations folder per component or per design, and are annotation planes
   timeline features or Browser items?**
   **Decided: per component, with planes as Browser items in that folder.** Annotations travel with linked
   `.scprt` parts, and a part's datums mean that part. Assembly-level annotations go in the assembly component's
   folder. Planes are evaluated after the timeline and only when shown, so they never add feature time and never
   clutter History.
2. **Should every sketch dimension get the tolerance field, in ordinary sketches too, with drawings showing the
   source's tolerance and no per-drawing override?**
   **Decided: yes.** That is "the same exact stuff as a sketch uses". A tolerance is typed once and shows
   everywhere.
3. **Which reader handles AP242 PMI import, given RFC 0021 ("STEP ours", cadmpeg's STEP codec leaves the build)?**
   **Decided:** import through cadmpeg's existing PMI arena now, as a PMI-only side read behind `crates/cadmpeg`
   that returns our types, joined to our faces by STEP instance number. Export is written by our own writer. When
   0021 step 5 lands, `solidcore-step` fills the same struct.
4. **What do annotations show by default in 3D?**
   **Decided:** authored annotations and weld symbols show (the folder eye starts on). Imported PMI planes start
   hidden. Bend notes appear only after Bend Notes is run. The eye state is saved per row.
5. **AP242 has no weld mapping we can verify: what do welds export as?**
   **Decided:** welds stay bodies in the Welds folder, as today, with no semantic weld PMI and no weld import from
   STEP. Weld symbols can go out later as graphical PMI on the joint edges, once presentation export exists. Semantic
   weld PMI waits until there is a recommended practice and test files to check it against.
