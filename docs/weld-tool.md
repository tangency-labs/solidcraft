# Weld graphics

Open **WELDMENTS → CREATE → Weld**, next to Frame Member. The floating panel edits
local settings. **OK** saves one graphic and closes the panel; **New weld bead**
saves it and keeps the settings for the next number. **Cancel** or Esc discards
the current form. Undo removes the last saved graphic.

Welds are saved separately from timeline features and bodies. A weld whose picks
place it builds its bead after every feature, display only, for the Welds folder:
`W1 bead` (or the weld's label followed by `bead`; a weld built as several bodies
adds `(2)`, `(3)`…), in a bronze colour. A bead is not a body: it is not listed
under Bodies, does not count in mass properties and is not exported. Most welds
need no real body. Beads become bodies only through `weld.to_bodies`, which adds an
ordinary body for each bead. The welds stay, but their own beads are not drawn while the new
bodies are there, and the new bodies do not follow the welds or their parts. A weld that does not build when the design is opened, or
that never built in this session, has no bead; `weld.status` says why. A weld that
built earlier in the session and then stops building (its part or face is gone, or
the size does not fit) keeps its last good shape: the bead it last built stays in
the Welds folder, `weld.status` marks it `last_good_shape: true`, and the folder
shows the bead in the theme's error colour, the app's one error red in both themes.
The keeping lasts only for the session: nothing new is saved. A weld is built again
only when its settings or the parts its picks name change.

A configuration can suppress welds too: `config.configure {"welds": [id, ...]}` (or
`config.column {"weld": id}`) adds a column `suppress_weld:W1` (the weld's label when it has one),
and each row's `true` or `false` turns that weld off or on when the row is activated. Deleting
the weld removes its column.

Every weld type and groove shape has a symbol, built from the same settings as the bead.
A tack weld has the basic symbol, with `tack` in its tail.

A weld needs a place: the faces or edges it joins in `picks`, or sketch curves in `path`
(a floating weld). `weld.create` refuses a weld with neither.

Programmatic creation runs directly. This fillet runs along one edge of the part `Stem`,
where it stands on another part:

```json
{"weld_type":"fillet","size":{"a":"3 mm"},"face":"convex","field_weld":true,
 "picks":{"line":[{"body":"Stem","index":11,"edge":[4,50,0]}]}}
```

Pass that object to `weld.create`, with a part, an edge index and a point on that edge from
your own design. It returns `{"id":42,"number":"W1"}` (the identity varies), and `notes`
when the builder has something to say about the bead. `weld.delete` takes `{"id":42}`; both
commands are undoable. They never open the form.

The input and output schemas are published through `engine.describe`.
The panel previews plain numeric sizes; the engine builds the supported symbol
from evaluated settings after resolving size expressions on save.
The stable type ids, in order, are `fillet`, `butt`, `edge`, `plug`, `spot`,
`seam`, `stud`, `surfacing`, and `tack`. Save only the chosen type's sizes:

| Type | Size keys |
| --- | --- |
| fillet | a or z, or z1 and z2; h; Advanced: s (deep throat), h2 |
| butt | h, s (omit s for full penetration); t (plate thickness, on a sketch path only); a or z (the added fillet) |
| edge | w, h, s |
| seam | w; Advanced: l |
| plug | h (how far a convex face stands out, or a concave one dips); Advanced: e |
| spot | d; in a row along an edge: o (distance in from the edge) with e or n |
| stud | d; Advanced: e |
| surfacing | t; Advanced: w |
| tack | pitch: l, e; count: l, n; points: l |

With `size` left out, `weld.create` takes the type's own default size. An edge weld needs none:
its cap then spans the edges it joins.
Values are length expressions, stored in millimetres. A size that names a parameter follows it.
`n` is a unitless whole number, not a length: at most 100000 for tacks, and 1 to 10000 for a row of spots.
Sizes must be within the annotation record's 0.000001–100000 mm bounds.

`picks` groups are `line`, `groove`, `point`, `hole`, `ring`, `area`, `start` (one face at the
end of the joint a fillet's intermittent lengths start from) and `backing` (one face, for the
backing strips that `weld.create` refuses). Each entry is either `{"point":[x,y,z]}`, or
`{"edge":[x,y,z],"body":"Body1","index":0}` (use `face` for a face).
Coordinates also accept `{"x":0,"y":0,"z":0}`. A bare
`{"body":"Body1","index":0}` pair means a face in
groove/area/backing groups and an edge in the other groups. References must
identify existing exact topology. A face or edge pick is saved with its persistent name, so
the weld finds it again after its part changes; `weld.status` says when it cannot. A
`{"point":[x,y,z]}` pick names no part and stays at its coordinates.
The `symbol` is a validated `solidcraft_feature_weld::symbol_drawing::Weld`; left out, it is
built from the weld's settings.
Butt keeps face, side and process even when penetration `s` is empty.
A weld on both sides may give its other side a weld of its own in `other_side` (type, groove,
penetration, face and sizes; ISO 2553:2019 4.4.3 and 5.4.2): each side is built on its own, and
where the parts cannot take the other side the arrow side is built with a notice saying why.
`weld.create` refuses `other_side` without `both_sides`. Along a sketch (`path`) no weld is
built on an other side of its own, so `weld.create` refuses `other_side` there, and `both_sides`
for a fillet, butt, edge, tack or surfacing weld. A groove `x`, `k`, `uu` or `jj` there is built from both faces, so it
takes `both_sides`.

**Preferences → Design → Weld symbol standard** selects `iso2553_2019_a`
(default), `iso2553_2019_b` or `aws_a2_4_2020`. JIS, GB and GOST are listed
as unavailable. A design can have a standard of its own (`weld.standard`, which
sets, clears or reads it): the panel starts on it instead of the preference, a
new weld takes it when it names none and is refused when it names another, and
setting or changing it rewrites every existing weld's `symbol_standard` in one
undo step — one standard per design keeps a drawing from mixing ISO's system A
and B, which ISO 2553:2019 (4.7.2.1, Table 5) marks differently, so a mixed
drawing misreads. Switching to AWS, which calls a fillet out by its leg, sizes
a fillet given by its throat `a` by the equal leg that keeps that throat at the
joint's own angle and with its own face (an a5 fillet becomes a 7.1 leg at a right
angle, a 10 leg at 120°), so its bead stays the same; a new fillet in an AWS design
is sized so too. A weld whose joints meet at different angles, where no one leg
keeps the throat, refuses the switch, named. Every weld switches or none
does: a weld whose symbol still has no form under the new standard (a deep
penetration fillet under AWS) refuses the switch, named. Clearing is allowed only in a design with no welds; new welds
then fall back to the preference. The preference itself reinterprets nothing: each new graphic
saves `symbol_standard` when it is made. The panel uses the same
convention: ISO A puts the identification line above for arrow side and below
for other side. All conventions keep the arrow leader. The symbol and shared
action bar remain pinned below the scrolling form. **New weld bead** is a framed
icon-and-label button at the left, using the existing weld bead icon; **Cancel**
and **OK** form the normal pair on the right. At narrow widths the left label
truncates without overlapping the pair. The button retains the `dialog:apply`
automation target and its tooltip; saving a bead keeps the tool open.

Butt `groove` is `square`, `v`, `bevel`, `u`, `j`, `y`, `hy`, `x`, `k`, `uu`, `jj`,
`flare_bevel` or `flare_v`. With `groove` left out, `weld.create` reads the shape from the
picked plates where it can, and takes `v` otherwise. `penetration` is `full` (default, omit
`s`) or `partial` (requires `s`). `root` is `as_welded` (default), `melt_through` or
`backing_run`; the last two add a root bead. `weld.create` refuses the backing strips
`backing_permanent` and `backing_removable`, because strips are not modelled. The symbol
shows a backing run on the side away from the groove; it does not show melt-through or the
cap height. `root_gap` is optional, non-negative millimetres, and is built between butt plates
only. `add_fillet` (default false) adds a fillet over the groove of a T joint, sized by `a` or
`z`; the symbol does not show it.

Fillet equal-leg hints follow the plain numeric value: z = a × √2 or a = z / √2.
Unequal legs use their own `z1` and `z2` fields. Deep throat `s` maps to the
supported ISO deep-penetration callout. AWS draws leg sizes, equal or unequal, but not yet
an intermittent weld with a number of lengths. A throat is converted only in a design whose own
standard is AWS (above).

Tack `tack_mode` is `pitch` (default), `count` or `points`. Its sketch and size
fields follow the mode. Each tack is a bead of its own. Clicking a sketch
dimension focuses its field and scrolls that field into view. The sketches are
schematic: dimensions change their drawn lengths, and repeated elements are
capped at six in the illustration. Intermittent lengths have their own fields, separate from
tack length, pitch and count. The panel offers end shapes for fillet and edge welds only.

Symbols do not show these yet: melt-through, a plug's sizes, the lengths of a staggered weld,
and, under AWS, a row of spots as one symbol. `penetration_shown` draws the depth `s` of a
fillet or an edge weld with its bead, or a butt weld's penetration; other welds refuse it.

`process` is optional ISO 4063 text: 1–3 ASCII digits (`"135"`, group `"13"`),
an optional variant (`"131-D"`), several joined by `+` for a hybrid (`"522+15"`); it is
always used as the supported symbol's tail. The panel filters processes by type and derives
display texture from the number; texture is not saved. Process defaults are
135, 135, 141, 135, 21, 22, 78, 135, 135 in the type order above.

Choices are saved as names: `side` is `arrow` or `other`; `ends` is `square`,
`tapered` or `rounded`; `spot_look` is `marks`, `ball`, `marks_ball`, `marks_pin`,
`pin` or `dent` (a resistance seam reads `ball` as its nugget alone, `marks_ball`
as its marks and nugget, anything else as its marks); `nugget_depth`, a seam's only,
is the fraction of each sheet its nugget reaches into, over 0 and under 1, half when
left out. The nugget is built only for a resistance seam through two flat sheets: on
curved sheets `ball` and `marks_ball` are refused (pick `marks` there), and a fusion
seam keeps `nugget_depth` but does not draw it; `reference_plane` is `sketch`; `face` is
`standard` (no finish given, so the symbol shows no contour), `flat`, `convex` or
`concave`. Butt and plug open flat; the others open convex.
`field_weld` is a mark on the symbol. `all_around` also builds a fillet's bead round the whole
joint; on most other types it is only a mark. It turns on by itself when a bead along a joint
closes on itself, unless the user keeps it off. Both are set in the panel's symbol editor. Tack is a type.

`density` (kg/m³) and `overlap` (mm) are optional and empty by default. `density` is saved
only: it changes no mass yet. `overlap` is how far a surfacing layer's
rows, or blended toes, lap over; other welds refuse it. Optional `spans` contains
`count` (integer 1–10000), `length_mm` and `pitch_mm` (positive finite dimensions,
accepting length expressions). Pitch is centre to centre. A weld laid in two or more lengths
writes them into its symbol, one side or both; a single length, staggered lengths and an
all-around weld do not.
Use the Pattern tool to repeat spot welds.

Manufacturing data, all optional and saved only when set: `position` (ISO 6947
main position `PA`–`PK`), `quality` (`ISO 5817`, `ISO 10042`, `ISO 13919-1` or
`ISO 13919-2` with level `B`, `C` or `D`, e.g. `"ISO 5817-C"`), `wps`, `ndt`
(`methods`: `VT`, `PT`, `MT`, `UT`, `RT` to an extent in per cent above 0 and at
most 100, plus a `note`), `tail_text`, `filler` (designation) and `treatment`
(`preheat`, `pwht` for post-weld heat treatment, both in your own words, and
`low_hydrogen: true`; at least one of them). Texts are one plain line (WPS and
pre-heat 64, filler and post-weld heat treatment 128, tail text and NDT note 256
bytes).

A design can carry an execution class to EN 1090-2 for its welds as one
weldment: `weld.execution_class` with `class` (`EXC1` to `EXC4`) sets it,
`clear: true` removes it, and without either it is read. Only the class name is
saved; the app derives no requirements from it.

A design can save the order its welds are made in: `weld.sequence` with `order`
(weld identities, first made first) sets it, `[]` or `clear: true` removes it,
and without either it is read as `[{step, id, weld}]`. Welds left out have no
place in it, and a deleted weld leaves it.

`weld.edit` sets or clears these fields (`process`, `position`, `quality`,
`wps`, `filler`, `tail_text`, `ndt`) on several welds at once: `ids`, then `set`
(a null removes a field) and `clear` (field names). Every weld is checked as
`weld.create` checks it, and they all change or none does, in one undo step. A
symbol built from a weld's settings follows them; one given its own stays.

Welds are numbered W1, W2, … in creation order. A weld may carry a `label`
(at most 16 bytes, unique, never `W<number>`) shown in place of its number;
renumbering gives W1…Wn in creation order and keeps labels.

`weld.export` writes the saved welds as a QA list, as `{"format":"json"}` (the default) or
`{"format":"csv"}`. With a `path` it writes the file and takes the format from the ending
(`.csv`, `.json`) when `format` is left out; without one the text comes back in the reply. It
reads the records, and for an intermittent weld the lengths laid on its joint: nothing is changed,
and a weld that does not build is listed like any other. Welds come in number order. `ids`,
`numbers`, `process`, `weld_type` and `statuses` narrow the list (a weld must pass every filter
given). `"bom": true` puts a UTF-8 byte order
mark before a CSV for Excel; the default is none.

The JSON is `{"format":"solidcraft.weld_qa","version":1,"units":…,"welds":[…]}`, one object a
weld with its `sides` nested. Every key is always there; a value the record does not hold is
`null`, never `0`. The CSV has one row per side under fixed English column names (units in the
name, `.` as the decimal mark), every field quoted, a missing value an empty field, and text a
spreadsheet would run as a formula written with a leading `'`. Both rows of a two-sided weld
carry the same `id`, and `side_count` says how many rows the weld has.

- `joint_length_mm` is a value of the weld, repeated on each of its CSV rows: count it once per
  `id`. No record holds it yet, so it is `null` / empty in this version.
- `deposited_length_mm` is the length an intermittent weld lays on its joint, for each side: its
  elements added up as they are built, without the ones left out, with the lengths set on their
  own, and without what the joint's end or From/To cuts off; it is not the travel summed over
  passes. In the CSV it is that row's side. In the JSON the weld's value is the sum of its
  sides when every side's length is known. It is `null` / empty where the length is not known: for
  a weld that does not build, is suppressed or was converted to bodies, for one another part runs
  through, and for a continuous weld, which may cover only part of its joint. `spans` still says
  what such a weld asks for.
- `passes` is the saved passes per layer (JSON list, CSV `1;2;3`), with `layer_count` and
  `pass_total`; all three are `null` / empty for a weld with no pass layout.
- `status` and `status_reason` are `null` / empty unless `"with_status": true` or `statuses` is
  given. Then each listed weld is found again on its parts and built on a copy of the design, as
  `weld.status` does, which takes longer: `status` is weld.status's `status` (`built`,
  `no_longer_fits`, `lost`, `ambiguous`, `failed`, `suppressed`, `converted`) and `status_reason` its `why`.
  `statuses: ["built"]` lists only the welds that build. Nothing is saved.
- `execution_class` is reserved and always `null` / empty: no record holds an execution class.
- Each side has its own type and sizes: `weld_type` and `size` of each of the JSON's `sides`, the
  size columns and the last column, `side_weld_type`, of its CSV row. The weld's own `weld_type` is
  the arrow side's. `spans` is the row as saved, the same for both sides.

Joint finding (`weld_joints::find_joints`) is part of picking: for two placed parts it
returns where a weld can run between them, from planar faces and straight edges:
inside corners (an edge of one part on a face of the other: T, corner and lap joints)
and flush joints (an edge of each side by side, the faces beside them flush: butt and
edge joints), each with its faces, its straight run and the signed gap at the run's
ends (negative where the parts overlap). It proposes no weld type. The default reach is
5 mm. Curved faces and edges are not searched yet. Two plates set edge to edge give two
joints along their common line, the inside and the outside corner, each once. With more
than two parts picked, `weld_joints::find_joints_among` cuts each run where another of
the picked parts stands on it (a plate standing in a wall's corner, a gusset), so no run
goes through a third part.

`weld.import_points` reads resistance spot-weld points from a CSV file (`path`) or CSV text
(`text`) and saves one spot weld (process 21) a row. The file has a header row; columns are
found by name, in any order: `x_mm`, `y_mm`, `z_mm`, `diameter_mm`, and optionally
`external_id`, `top_sheet` and `sheets` (names separated by `;`). Numbers are plain
millimetres in the design's coordinates. `coordinates` is required and is `top_face`: each
point lies on the outer face of its top sheet, within the builder's placement tolerance.
Nothing is assumed, moved, merged or skipped: a missing diameter, a point on no face or on
several, a point on two bodies with no `top_sheet`, and a named sheet the spot's line does not
meet are errors that name the row. Every sheet under the spot, named or found, is saved in
`area`, so the builder builds that whole stack or refuses the row. A row at the place of
another row or of a spot the design has (within `duplicate_distance`, 0.05 mm unless given, on
the same sheets) is refused, and so is an `external_id` that is in the file twice or already on
a point of the design. The id is saved on the spot's point as its `source`, with the `system`
the command is given; the same id may be there once per system. Every row is built once before
anything is saved: one failing row imports nothing and the error lists every failing row;
with `"partial": true` the rows that fit are imported and the reply lists the others. Either
way the import is one undo step.
